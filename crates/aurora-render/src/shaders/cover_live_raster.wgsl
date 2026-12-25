// Non-ray-query scene reader. Layout mirrors production records and culling
// tables; the Rust experiment prefixes sizes from the actual Rust types.
struct CullFace { index_count: u32, first_index: u32, base_vertex: i32, object: u32, bits: u32 }
@group(1) @binding(0) var<storage, read> records: array<vec4<u32>>;
@group(1) @binding(3) var<storage, read> vertices: array<u32>;
@group(1) @binding(5) var<storage, read> indices: array<u32>;
@group(1) @binding(6) var<storage, read> cull_faces: array<u32>;
fn cull_face(record: u32) -> CullFace {
    let at = record * CULL_FACE_WORDS;
    return CullFace(cull_faces[at], cull_faces[at+1u], bitcast<i32>(cull_faces[at+2u]), cull_faces[at+3u], cull_faces[at+4u]);
}
fn record_vec(record: u32, part: u32) -> vec4<u32> { return records[record * RECORD_VEC4S + part]; }
fn record_model(record: u32) -> mat4x4<f32> {
    return mat4x4<f32>(bitcast<vec4<f32>>(record_vec(record,0u)), bitcast<vec4<f32>>(record_vec(record,1u)),
        bitcast<vec4<f32>>(record_vec(record,2u)), bitcast<vec4<f32>>(record_vec(record,3u)));
}
fn index_at(i: u32) -> u32 {
    let word = indices[i / 2u]; return (word >> (16u * (i % 2u))) & 65535u;
}
fn vertex_pos(v: u32) -> vec3<f32> {
    let at = v * VERTEX_WORDS;
    return bitcast<vec3<f32>>(vec3<u32>(vertices[at], vertices[at+1u], vertices[at+2u]));
}
@group(0) @binding(6) var<storage, read_write> work_triangles: array<vec2<u32>>;
@group(0) @binding(11) var<storage, read> raster_triangles: array<vec2<u32>>;
@group(0) @binding(7) var<storage, read_write> work_count: atomic<u32>;
@group(0) @binding(8) var<storage, read_write> work_draw: array<u32>;

// A projected object AABB is a conservative screen rectangle containing
// the sphere. For sparse direct rays, keep only objects overlapping queried
// cells. Near-plane crossings retain the object rather than risk clipping it.
@compute @workgroup_size(64)
fn refine_objects(@builtin(global_invocation_id) gid:vec3<u32>) {
    let j=gid.x;
    if j>=cover.sizes.z || cover_object_candidates[j]==0u { return; }
    let sphere=cover_objects[j].sphere;
    var lo=vec2<f32>(1.0);
    var hi=vec2<f32>(-1.0);
    for (var k=0u;k<8u;k++) {
        let corner=vec3<f32>(f32(k&1u),f32((k>>1u)&1u),f32((k>>2u)&1u))*2.0-1.0;
        let clip=cover.vp*vec4<f32>(sphere.xyz+corner*sphere.w,1.0);
        if clip.w<=0.001 { return; }
        let ndc=clip.xy/clip.w;
        lo=min(lo,ndc);
        hi=max(hi,ndc);
    }
    let pad=vec2<f32>(2.0/f32(cover.sizes.x));
    let top_left=ndc_pixel(vec2<f32>(lo.x,hi.y)+vec2<f32>(-pad.x,pad.y),vec2<u32>(cover.sizes.x));
    let bottom_right=ndc_pixel(vec2<f32>(hi.x,lo.y)+vec2<f32>(pad.x,-pad.y),vec2<u32>(cover.sizes.x));
    let horizontal=(0xffffffffu<<top_left.x)&(0xffffffffu>>(31u-bottom_right.x));
    for (var row=top_left.y;row<=bottom_right.y;row++) {
        if (atomicLoad(&cover_occupied[row])&horizontal)!=0u { return; }
    }
    cover_object_candidates[j]=0u;
}
fn gather_face(record:u32,supplement:bool) {
    if atomicLoad(&cover_avatars.queries)==0u || !eligible_face(record) { return; }
    if supplement && !needs_raster_supplement(record) { return; }
    let face = cull_face(record);
    if cover_object_candidates[face.object]==0u { return; }
    // Shared arena safety. CullFace geometry ranges are owned by the scene.
    if face.base_vertex < 0 || face.first_index > arrayLength(&indices)*2u ||
       face.index_count > arrayLength(&indices)*2u-face.first_index { return; }
    let n = face.index_count / 3u;
    let start = atomicAdd(&work_count, n);
    let end = min(start+n, cover.options.x);
    for (var j = start; j < end; j++) {
        work_triangles[j] = vec2<u32>(record, j-start);
    }
}
@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    gather_face(gid.x,false);
}
@compute @workgroup_size(64)
fn gather_supplement(@builtin(global_invocation_id) gid: vec3<u32>) {
    gather_face(gid.x,true);
}
@compute @workgroup_size(1)
fn finish_gather() {
    work_draw[0] = min(atomicLoad(&work_count), cover.options.x) * 6u;
    work_draw[1] = 1u;
    work_draw[2] = 0u;
    work_draw[3] = 0u;
}
struct CoverVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) record_primitive: vec2<u32>,
}
@vertex
fn vs_cover(@builtin(vertex_index) index: u32) -> CoverVertex {
    let item = raster_triangles[index / 6u];
    let tri = triangle_at(item.x, item.y);
    let a = cover.vp * vec4<f32>(tri.a,1.0);
    let b = cover.vp * vec4<f32>(tri.b,1.0);
    let c = cover.vp * vec4<f32>(tri.c,1.0);
    var lo = vec2<f32>(-1.0);
    var hi = vec2<f32>(1.0);
    if min(a.w,min(b.w,c.w)) > 0.001 {
        let pa = a.xy/a.w;
        let pb = b.xy/b.w;
        let pc = c.xy/c.w;
        let pad = vec2<f32>(2.0 / f32(cover.sizes.x));
        lo = clamp(min(pa,min(pb,pc))-pad,vec2<f32>(-1),vec2<f32>(1));
        hi = clamp(max(pa,max(pb,pc))+pad,vec2<f32>(-1),vec2<f32>(1));
    } else if max(a.w,max(b.w,c.w)) <= 0.001 {
        lo = vec2<f32>(2.0); hi = lo;
    }
    let corners = array<vec2<f32>,6>(vec2<f32>(0,0),vec2<f32>(1,0),vec2<f32>(1,1),
        vec2<f32>(0,0),vec2<f32>(1,1),vec2<f32>(0,1));
    return CoverVertex(vec4<f32>(mix(lo,hi,corners[index%6u]),0.5,1.0),item);
}
@fragment
fn fs_cover(in: CoverVertex) -> @location(0) vec4<f32> {
    let cell = u32(in.clip.y)*cover.sizes.x + u32(in.clip.x);
    if cover.options.z>=4u {
        var link=atomicLoad(&cover_ray_data.heads[cell]);
        if link!=0u {
            let tri=triangle_at(in.record_primitive.x,in.record_primitive.y);
            while link!=0u {
                let i=link-1u;
                let ray=cover_ray_data.rays[i];
                cover_hit(i,in.record_primitive.x,tri,exact_intersection(ray,tri));
                link=(ray.info.y>>3u)&8191u;
            }
        }
        return vec4<f32>(0.0);
    }
    let i=cell;
    let ray = cover_ray_data.rays[i];
    if ray.info.x == 1u {
        let tri = triangle_at(in.record_primitive.x,in.record_primitive.y);
        let t = exact_intersection(ray,tri);
        cover_hit(i,in.record_primitive.x,tri,t);
    }
    return vec4<f32>(0.0);
}
