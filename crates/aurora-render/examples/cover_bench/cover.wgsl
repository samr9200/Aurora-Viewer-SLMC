struct Object { lo: vec4<f32>, hi: vec4<f32>, }
struct Node { lo: vec4<f32>, hi: vec4<f32>, links: vec4<u32>, }
struct Triangle { a: vec4<f32>, b: vec4<f32>, c: vec4<f32>, }
struct Params { side: u32, objects: u32, pad: vec2<u32>, }
struct Result { count: atomic<i32>, thickness_mm: atomic<i32>, }
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> objects: array<Object>;
@group(0) @binding(2) var<storage, read> nodes: array<Node>;
@group(0) @binding(3) var<storage, read> triangles: array<Triangle>;
@group(0) @binding(4) var<storage, read_write> results: array<Result>;
@group(0) @binding(6) var<storage, read_write> seen: array<atomic<u32>>;

// A distinct object may cover several disjoint intervals. This bitset is
// local to each sample and shared across its fragments/candidate hits.
fn mark(i: u32, object: u32) -> i32 {
    let word = i * ((params.objects + 31u) / 32u) + object / 32u;
    let bit = 1u << (object % 32u);
    return select(0, 1, (atomicOr(&seen[word], bit) & bit) == 0u);
}

fn point(i: u32) -> vec2<f32> {
    return (vec2<f32>(f32(i % params.side), f32(i / params.side)) + 0.5) * (2.0 / f32(params.side)) - 1.0;
}
fn inside(p: vec2<f32>, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    return all(p >= lo.xy) && all(p <= hi.xy);
}
fn save(i: u32, count: i32, thickness: i32) {
    atomicStore(&results[i].count, count);
    atomicStore(&results[i].thickness_mm, thickness);
}
@compute @workgroup_size(64)
fn bounds(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= params.side * params.side { return; }
    let p = point(i);
    var count = 0i;
    var thickness = 0i;
    for (var j = 0u; j < params.objects; j++) {
        let o = objects[j];
        if inside(p, o.lo.xyz, o.hi.xyz) {
            count += 1;
            thickness += i32(round(1000.0 * (o.hi.z - o.lo.z)));
        }
    }
    save(i, count, thickness);
}
@compute @workgroup_size(64)
fn bounds_bvh(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= params.side * params.side { return; }
    let p = point(i);
    var count = 0i;
    var thickness = 0i;
    var stack: array<u32, 32>;
    stack[0] = 0u;
    var top = 1u;
    while top > 0u {
        top -= 1u;
        let n = nodes[stack[top]];
        if !inside(p, n.lo.xyz, n.hi.xyz) { continue; }
        if n.links.y > 0u {
            for (var j = n.links.z; j < n.links.z + n.links.w; j++) {
                let o = objects[j];
                if inside(p, o.lo.xyz, o.hi.xyz) {
                    count += 1;
                    thickness += i32(round(1000.0 * (o.hi.z - o.lo.z)));
                }
            }
        } else {
            stack[top] = n.links.x;
            stack[top + 1u] = n.links.z;
            top += 2u;
        }
    }
    save(i, count, thickness);
}
fn cross2(a: vec2<f32>, b: vec2<f32>) -> f32 {
    return a.x * b.y - a.y * b.x;
}
// Signed crossing for parallel +Z sample rays, with the same closed,
// consistently wound triangle fixtures used by the raster and RT paths.
fn crossing(p: vec2<f32>, tri: Triangle) -> vec2<i32> {
    let a = tri.a.xyz;
    let b = tri.b.xyz - a;
    let c = tri.c.xyz - a;
    let denom = cross2(b.xy, c.xy);
    if abs(denom) < 1e-9 { return vec2<i32>(0); }
    let q = p - a.xy;
    let u = cross2(q, c.xy) / denom;
    let v = cross2(b.xy, q) / denom;
    if u < 0.0 || v < 0.0 || u + v > 1.0 { return vec2<i32>(0); }
    let depth = i32(round(1000.0 * (a.z + u * b.z + v * c.z)));
    return select(vec2<i32>(1, -depth), vec2<i32>(0, depth), denom > 0.0);
}
@compute @workgroup_size(64)
fn bvh(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= params.side * params.side { return; }
    let p = point(i);
    var sum = vec2<i32>(0);
    var stack: array<u32, 32>;
    stack[0] = 0u;
    var top = 1u;
    while top > 0u {
        top -= 1u;
        let n = nodes[stack[top]];
        if !inside(p, n.lo.xyz, n.hi.xyz) { continue; }
        if n.links.y > 0u {
            for (var j = n.links.x; j < n.links.x + n.links.y; j++) {
                let tri = triangles[j];
                let hit = crossing(p, tri);
                if hit.x != 0 { sum.x += mark(i, u32(tri.a.w)); }
                sum.y += hit.y;
            }
        } else {
            stack[top] = n.links.x;
            stack[top + 1u] = n.links.z;
            top += 2u;
        }
    }
    save(i, sum.x, sum.y);
}
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) sign: i32,
    @location(1) depth: f32,
    @location(2) @interpolate(flat) object: u32,
}
@vertex
fn vs_raster(@builtin(vertex_index) index: u32) -> VertexOut {
    let tri = triangles[index / 3u];
    let p = select(select(tri.a, tri.b, index % 3u == 1u), tri.c, index % 3u == 2u);
    let d = cross2(tri.b.xy - tri.a.xy, tri.c.xy - tri.a.xy);
    return VertexOut(vec4<f32>(p.x, -p.y, p.z / 100.0, 1.0), select(-1, 1, d > 0.0), p.z, u32(tri.a.w));
}
@fragment
fn fs_raster(in: VertexOut) -> @location(0) vec4<f32> {
    let px = vec2<u32>(in.position.xy);
    let stride = max(params.pad.x, 1u);
    // Odd multiples preserve the exact sample ray at the centre pixel.
    if any(px % stride != vec2<u32>(stride / 2u)) { discard; }
    let sample = px / stride;
    let i = sample.y * params.side + sample.x;
    if in.sign < 0 { atomicAdd(&results[i].count, mark(i, in.object)); }
    atomicAdd(&results[i].thickness_mm, in.sign * i32(round(in.depth * 1000.0)));
    return vec4<f32>(0.0);
}


// Rasterization is only the broad phase. Pad each projected triangle's
// rectangle by one sample pixel, then evaluate the exact sample in WGSL.
// This avoids losing edge samples to fixed-point raster coverage rules.
struct ExactVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) triangle_index: u32,
}
fn triangle_rectangle(index: u32, tri: Triangle) -> ExactVertex {
    let a = tri.a.xy;
    let b = tri.b.xy;
    let c = tri.c.xy;
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(0, 0), vec2<f32>(1, 0), vec2<f32>(1, 1),
        vec2<f32>(0, 0), vec2<f32>(1, 1), vec2<f32>(0, 1));
    let pad = vec2<f32>(2.0 / f32(params.side));
    let p = mix(min(a, min(b, c)) - pad, max(a, max(b, c)) + pad, corners[index % 6u]);
    return ExactVertex(vec4<f32>(p.x, -p.y, 0.5, 1.0), index / 6u);
}
@vertex
fn vs_raster_exact(@builtin(vertex_index) index: u32) -> ExactVertex {
    return triangle_rectangle(index, triangles[index / 6u]);
}
fn exact_fragment(in: ExactVertex, tri: Triangle) -> vec4<f32> {
    let i = u32(in.position.y) * params.side + u32(in.position.x);
    let hit = crossing(point(i), tri);
    if hit.x != 0 {
        atomicAdd(&results[i].count, mark(i, u32(tri.a.w)));
    }
    if hit.y != 0 {
        atomicAdd(&results[i].thickness_mm, hit.y);
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_raster_exact(in: ExactVertex) -> @location(0) vec4<f32> {
    return exact_fragment(in, triangles[in.triangle_index]);
}

// Match Aurora's production 24-byte Vertex and packed u16 index buffers.
@group(0) @binding(7) var<storage, read> arena_vertices: array<u32>;
@group(0) @binding(8) var<storage, read> arena_indices: array<u32>;
@group(0) @binding(9) var<storage, read> triangle_objects: array<u32>;
fn indexed_position(index: u32) -> vec3<f32> {
    let packed = arena_indices[index / 2u];
    let vertex = ((packed >> (16u * (index % 2u))) & 65535u) * 6u;
    return bitcast<vec3<f32>>(vec3<u32>(arena_vertices[vertex], arena_vertices[vertex + 1u], arena_vertices[vertex + 2u]));
}
fn indexed_triangle(index: u32) -> Triangle {
    let base = index * 3u;
    return Triangle(
        vec4<f32>(indexed_position(base), f32(triangle_objects[index])),
        vec4<f32>(indexed_position(base + 1u), 0.0),
        vec4<f32>(indexed_position(base + 2u), 0.0));
}
@vertex
fn vs_raster_indexed(@builtin(vertex_index) index: u32) -> ExactVertex {
    return triangle_rectangle(index, indexed_triangle(index / 6u));
}
@fragment
fn fs_raster_indexed(in: ExactVertex) -> @location(0) vec4<f32> {
    return exact_fragment(in, indexed_triangle(in.triangle_index));
}
