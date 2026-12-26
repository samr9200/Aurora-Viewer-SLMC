// Shared by the raster and ray-query experiment. The latter supplies the
// ordinary rt_common.wgsl record/geometry readers.
struct CoverParams {
    vp: mat4x4<f32>,
    inverse_vp: mat4x4<f32>,
    camera: vec4<f32>,
    // side, record count, object count, sample capacity
    sizes: vec4<u32>,
    // triangle capacity, dynamic TLAS present, sampling mode, own avatar ID + 1 (HUD)
    options: vec4<u32>,
    display_vp: mat4x4<f32>,
    display_inverse_vp: mat4x4<f32>,
    display_camera: vec4<f32>,
    // Full hatch depth (m), silhouette fade depth (m), HUD opacity, grid follows avatar hue.
    settings: vec4<f32>,
    avatar_color: vec4<f32>,
    obstacle_color: vec4<f32>,
    hud: vec4<u32>,
}
struct CoverObject {
    sphere: vec4<f32>,
    flags: u32, avatar: u32, state: u32, anchor: u32,
    boxes: u32, box_count: u32, binds: u32, arrive: u32,
}
struct CoverRay {
    direction_limit: vec4<f32>,
    // Active, avatar sample/link, depth flags, avatar object ID.
    // In list modes y packs cell (16..25), next index+1 (3..15), ordinal+1 (0..2).
    info: vec4<u32>,
}
struct CoverRayData {
    count: atomic<u32>, pad: array<u32,3>,
    heads: array<atomic<u32>,1024>,
    rays: array<CoverRay>,
}
// Hit depth is quantized to millimetres. Keep a near-coincident tolerance
// smaller than a practical wall; ambiguous groups are reported, not treated
// as long solid intervals. Each sample has a bounded, independent hit list.
const COVER_HITS: u32 = 128u;
const COVER_ENTRY: u32 = 0x80000000u;
// The 300 m detection range fits in 20 millimetre depth bits. Store the
// absolute incidence cosine in the next 11 bits without growing the hit list.
const COVER_DEPTH_MASK: u32 = 0x000fffffu;
const COVER_INCIDENCE_SHIFT: u32 = 20u;
const COVER_INCIDENCE_MAX: u32 = 2047u;
const COVER_AMBIGUOUS: u32 = 1u;
const COVER_OVERFLOW: u32 = 2u;
const COVER_COINCIDENT: u32 = 4u;
const COVER_UNPAIRED: u32 = 8u;
const COVER_DEPTH_BLOCKED: u32 = 1u;
const COVER_DEPTH_CLEAR: u32 = 2u;
const COVER_NO_COLLISION: u32 = 2048u;
const COVER_PHYSICS_UNKNOWN: u32 = 4096u;

struct CoverResult {
    count: u32, thickness: i32, crossings: u32, flags: u32, nearest_key: u32,
    visual_thickness: i32,
}
struct AvatarCandidate {
    sphere: vec4<f32>,
    id: u32, pad: array<u32, 3>,
}
struct AvatarList {
    count: atomic<u32>, attempts: atomic<u32>, queries: atomic<u32>, pad: u32,
    entries: array<AvatarCandidate>,
}
struct DirectProbe {
    direction_limit: vec4<f32>,
    pixel: vec2<u32>,
    cell: u32,
    valid: u32,
}
@group(0) @binding(0) var<uniform> cover: CoverParams;
@group(0) @binding(1) var<storage, read> cover_objects: array<CoverObject>;
@group(0) @binding(2) var<storage, read_write> cover_ray_data: CoverRayData;
@group(0) @binding(3) var<storage, read_write> cover_hit_counts: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> cover_results: array<CoverResult>;
@group(0) @binding(5) var cover_depth: texture_depth_2d;
@group(0) @binding(12) var<storage, read_write> cover_avatars: AvatarList;
@group(0) @binding(13) var<storage, read_write> cover_crossings: array<vec2<u32>>;
@group(0) @binding(14) var<storage, read_write> cover_object_candidates: array<u32>;
@group(0) @binding(15) var<storage, read_write> cover_direct_keys: array<atomic<u32>>;
@group(0) @binding(16) var<storage, read_write> cover_occupied: array<atomic<u32>>;

fn sample_ndc(i: u32) -> vec2<f32> {
    let side = cover.sizes.x;
    let uv = (vec2<f32>(f32(i % side), f32(i / side)) + 0.5) / f32(side);
    return vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
}
fn world_at(ndc: vec2<f32>, z: f32) -> vec3<f32> {
    let h = cover.inverse_vp * vec4<f32>(ndc, z, 1.0);
    return h.xyz / h.w;
}
fn sphere_in_view(sphere: vec4<f32>) -> bool {
    let vp = cover.vp;
    let r0 = vec4<f32>(vp[0].x, vp[1].x, vp[2].x, vp[3].x);
    let r1 = vec4<f32>(vp[0].y, vp[1].y, vp[2].y, vp[3].y);
    let r3 = vec4<f32>(vp[0].w, vp[1].w, vp[2].w, vp[3].w);
    let planes = array<vec4<f32>,4>(r3+r0,r3-r0,r3+r1,r3-r1);
    for (var i=0u; i<4u; i++) {
        let p=planes[i];
        if dot(p,vec4<f32>(sphere.xyz,1.0)) < -sphere.w*length(p.xyz) { return false; }
    }
    return true;
}
fn near_sphere(dir: vec3<f32>, sphere: vec4<f32>) -> f32 {
    let delta = sphere.xyz - cover.camera.xyz;
    let along = dot(delta,dir);
    let r2 = sphere.w*sphere.w;
    let d2 = dot(delta,delta)-along*along;
    if d2 >= r2 { return -1.0; }
    return along-sqrt(max(0.0,r2-d2));
}
fn ndc_pixel(ndc: vec2<f32>, size: vec2<u32>) -> vec2<u32> {
    return min(vec2<u32>(clamp(ndc*vec2<f32>(0.5,-0.5)+0.5,vec2<f32>(0.0),vec2<f32>(1.0))*vec2<f32>(size)),size-1u);
}
fn pixel_ndc(pixel: vec2<u32>, size: vec2<u32>) -> vec2<f32> {
    return (vec2<f32>(pixel)+0.5)/vec2<f32>(size)*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0);
}
fn probe_direct(sphere: vec4<f32>, sample_id: u32) -> DirectProbe {
    // Five rays through the view-facing disc of the sphere, aligned to
    // actual depth texel centres. A coarse screen cell is their raster atlas.
    let right = normalize(vec3<f32>(cover.vp[0].x,cover.vp[1].x,cover.vp[2].x));
    let up = normalize(vec3<f32>(cover.vp[0].y,cover.vp[1].y,cover.vp[2].y));
    let offsets = array<vec2<f32>,5>(vec2<f32>(0,0),vec2<f32>(-0.5,0),vec2<f32>(0.5,0),vec2<f32>(0,0.5),vec2<f32>(0,-0.5));
    let offset = offsets[sample_id];
    let p = sphere.xyz + (right*offset.x+up*offset.y)*sphere.w;
    let clip = cover.vp*vec4<f32>(p,1.0);
    var invalid = DirectProbe(vec4<f32>(0.0),vec2<u32>(0),0u,0u);
    if clip.w <= 0.001 || any(abs(clip.xy/clip.w)>=vec2<f32>(1.0)) { return invalid; }
    let size = textureDimensions(cover_depth);
    let pixel = ndc_pixel(clip.xy/clip.w,size);
    let ndc = pixel_ndc(pixel,size);
    let dir = normalize(world_at(ndc,0.5)-cover.camera.xyz);
    let limit = near_sphere(dir,sphere);
    if limit <= 0.1 || limit >= cover.camera.w { return invalid; }
    let grid = ndc_pixel(ndc,vec2<u32>(cover.sizes.x));
    return DirectProbe(vec4<f32>(dir,limit),pixel,grid.y*cover.sizes.x+grid.x,1u);
}
fn sample_count() -> u32 {
    if cover.options.z>=4u { return min(atomicLoad(&cover_ray_data.count),cover.sizes.w); }
    return cover.sizes.x*cover.sizes.x;
}
fn emit_list_probe(probe:DirectProbe, avatar_id:u32, ordinal:u32) {
    let at=atomicAdd(&cover_ray_data.count,1u);
    if at>=cover.sizes.w { return; }
    let state=classify_depth(probe.direction_limit,probe.pixel,true);
    let query_state=select(1u,2u,cover.options.z==4u && (state&COVER_DEPTH_CLEAR)!=0u);
    var link=0u;
    if query_state==1u {
        link=atomicExchange(&cover_ray_data.heads[probe.cell],at+1u);
        note_query(probe.cell);
    }
    let sample=(probe.cell<<16u)|(link<<3u)|(ordinal+1u);
    cover_ray_data.rays[at]=CoverRay(probe.direction_limit,vec4<u32>(query_state,sample,state,avatar_id));
}
@compute @workgroup_size(64)
fn compact_avatars(@builtin(global_invocation_id) gid: vec3<u32>) {
    let j = gid.x;
    if j >= cover.sizes.z { return; }
    let o = cover_objects[j];
    let target_distance=distance(o.sphere.xyz,cover.camera.xyz);
    let visible = (o.flags & 1u) != 0u && (o.flags & (8u|128u|512u)) == 0u &&
        target_distance-o.sphere.w < cover.camera.w && sphere_in_view(o.sphere);
    let rigid = visible && (o.flags & (2u|4u|32u|1024u|COVER_NO_COLLISION)) == 0u;
    // Evaluate the world-object broad phase once instead of for every face.
    cover_object_candidates[j] = u32(rigid);
    if !visible || (o.flags & 3u) != 3u || o.anchor != 0u { return; }
    if cover.options.w!=0u && (target_distance>=cover.camera.w || j==cover.options.w-1u || o.avatar==cover.options.w-1u || (o.state&4u)!=0u) { return; }
    let at = atomicAdd(&cover_avatars.count,1u);
    if at < arrayLength(&cover_avatars.entries) {
        cover_avatars.entries[at] = AvatarCandidate(o.sphere,j,array<u32,3>(0u,0u,0u));
    }
    if cover.options.z >= 2u {
        for (var k=0u; k<5u; k++) {
            let probe = probe_direct(o.sphere,k);
            if probe.valid == 0u { continue; }
            if cover.options.z>=4u {
                emit_list_probe(probe,j,k);
                continue;
            }
            atomicAdd(&cover_avatars.attempts,1u);
            // Stable nearest winner for a cell. Distance in centimetres, then
            // object slot and sample ordinal. 40m fits the remaining 13 bits.
            let priority = (u32(round(probe.direction_limit.w*100.0))<<19u)|(j<<3u)|k;
            atomicMax(&cover_direct_keys[probe.cell],0xffffffffu-priority);
        }
    }
}
fn classify_depth(ray: vec4<f32>,pixel:vec2<u32>, exact_pixel:bool) -> u32 {
    let z=textureLoad(cover_depth,vec2<i32>(pixel),0);
    if z <= 0.0 { return 0u; }
    let ndc=pixel_ndc(pixel,textureDimensions(cover_depth));
    let p=world_at(ndc,z);
    let d=distance(p,cover.camera.xyz);
    if d < ray.w-0.02 { return COVER_DEPTH_BLOCKED; }
    // Skip only a direct ray at the exact depth texel centre when a known
    // opaque surface lies safely beyond its endpoint. Grid rays retain the
    // baseline policy because their screen sample and depth texel differ.
    if exact_pixel && d > ray.w+0.05 { return COVER_DEPTH_CLEAR; }
    return 0u;
}
fn note_query(i:u32) {
    atomicAdd(&cover_avatars.queries,1u);
    atomicOr(&cover_occupied[i/cover.sizes.x],1u<<(i%cover.sizes.x));
}
@compute @workgroup_size(64)
fn prepare_rays(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i=gid.x;
    if i>=cover.sizes.x*cover.sizes.x { return; }
    if cover.options.z>=2u {
        let key=atomicLoad(&cover_direct_keys[i]);
        if key==0u {
            cover_ray_data.rays[i]=CoverRay(vec4<f32>(0.0),vec4<u32>(0));
            return;
        }
        let packed=0xffffffffu-key;
        let avatar_id=(packed>>3u)&65535u;
        let probe=probe_direct(cover_objects[avatar_id].sphere,packed&7u);
        if probe.valid==0u || probe.cell!=i {
            cover_ray_data.rays[i]=CoverRay(vec4<f32>(0.0),vec4<u32>(0));
            return;
        }
        let state=classify_depth(probe.direction_limit,probe.pixel,true);
        // x=2 retains the selected sample for accuracy diagnostics, but
        // neither backend traverses geometry for it.
        let query_state=select(1u,2u,cover.options.z==2u && (state&COVER_DEPTH_CLEAR)!=0u);
        cover_ray_data.rays[i]=CoverRay(probe.direction_limit,vec4<u32>(query_state,1u,state,avatar_id));
        if query_state==1u { note_query(i); }
        return;
    }
    let ndc=sample_ndc(i);
    let dir=normalize(world_at(ndc,0.5)-cover.camera.xyz);
    var limit=cover.camera.w;
    var avatar_id=0xffffffffu;
    let count=min(atomicLoad(&cover_avatars.count),arrayLength(&cover_avatars.entries));
    for (var j=0u;j<count;j++) {
        let avatar=cover_avatars.entries[j];
        let t=near_sphere(dir,avatar.sphere);
        if t>0.1 && (t<limit || (t==limit && avatar.id<avatar_id)) {
            limit=t;
            avatar_id=avatar.id;
        }
    }
    let ray=vec4<f32>(dir,limit);
    let pixel=ndc_pixel(ndc,textureDimensions(cover_depth));
    let state=classify_depth(ray,pixel,false);
    let avatar=avatar_id!=0xffffffffu;
    let query_state=select(0u,1u,cover.options.z==0u||avatar);
    cover_ray_data.rays[i]=CoverRay(ray,vec4<u32>(query_state,u32(avatar),state,avatar_id));
    if query_state==1u { note_query(i); }
}

fn eligible_face(record:u32) -> bool {
    if record>=cover.sizes.y { return false; }
    let face=cull_face(record);
    let face_pass=face.bits&7u;
    // The collision flag, not the material's render pass, decides whether a
    // prim obstructs. Keep resident invisible, masked and blended geometry.
    if face.object>=cover.sizes.z || face_pass>5u || face.index_count<3u { return false; }
    return (record_vec(record,9u).x&(64u|128u|4096u|16384u|32768u))==0u;
}
fn eligible(record:u32) -> bool {
    if !eligible_face(record) { return false; }
    let flags=cover_objects[cull_face(record).object].flags;
    return (flags&1u)!=0u && (flags&(2u|4u|8u|32u|128u|512u|1024u|COVER_NO_COLLISION))==0u;
}
// Hidden and blended faces may be absent from the lighting acceleration
// structures. Rasterize these separately when resident RT handles opaque and
// masked faces, so neither backend depends on texture alpha for collision.
fn needs_raster_supplement(record:u32)->bool {
    let face_pass=cull_face(record).bits&7u;
    return face_pass==0u || face_pass==5u;
}
struct CoverTriangle { a: vec3<f32>, b: vec3<f32>, c: vec3<f32> }
fn triangle_at(record: u32, primitive: u32) -> CoverTriangle {
    let face = cull_face(record);
    let first = face.first_index + primitive * 3u;
    let model = record_model(record);
    let a = u32(face.base_vertex + i32(index_at(first)));
    let b = u32(face.base_vertex + i32(index_at(first + 1u)));
    let c = u32(face.base_vertex + i32(index_at(first + 2u)));
    return CoverTriangle((model * vec4<f32>(vertex_pos(a), 1.0)).xyz,
        (model * vec4<f32>(vertex_pos(b), 1.0)).xyz,
        (model * vec4<f32>(vertex_pos(c), 1.0)).xyz);
}
fn cover_hit(i:u32,record:u32,tri:CoverTriangle,t:f32) {
    let ray=cover_ray_data.rays[i];
    if ray.info.x!=1u || !(t>0.001 && t<ray.direction_limit.w) { return; }
    let object=cull_face(record).object;
    let model=record_model(record);
    let orientation=dot(cross(model[0].xyz,model[1].xyz),model[2].xyz);
    let normal=cross(tri.b-tri.a,tri.c-tri.a);
    let facing=dot(normal,ray.direction_limit.xyz);
    let entry=select((facing < 0.0), (facing > 0.0), (orientation < 0.0));
    let depth=min(u32(round(t*1000.0)),COVER_DEPTH_MASK);
    let incidence=u32(round(clamp(abs(facing)/max(length(normal),1e-12),0.0,1.0)*f32(COVER_INCIDENCE_MAX)));
    let slot=atomicAdd(&cover_hit_counts[i],1u);
    if slot<COVER_HITS {
        cover_crossings[i*COVER_HITS+slot]=vec2<u32>(object,depth|(incidence<<COVER_INCIDENCE_SHIFT)|select(0u,COVER_ENTRY,entry));
    }
}

fn precedes(a:vec2<u32>,b:vec2<u32>) -> bool {
    if a.x!=b.x { return a.x<b.x; }
    let da=a.y&COVER_DEPTH_MASK;
    let db=b.y&COVER_DEPTH_MASK;
    return da<db || (da==db && a.y<b.y);
}

// The raster pass and RT traversal both write the same undeduplicated
// crossings. Each sample is independent and sorted by object then depth.
// Coincident triangles with the same orientation are one surface; opposing
// crossings at the same depth cancel and carry an uncertainty flag.
@compute @workgroup_size(64)
fn resolve_cover(@builtin(global_invocation_id) gid:vec3<u32>) {
    let i=gid.x;
    if i>=sample_count() { return; }
    let raw=atomicLoad(&cover_hit_counts[i]);
    let count=min(raw,COVER_HITS);
    let base=i*COVER_HITS;
    // Insertion sort touches only populated slots. Real samples typically
    // contain very few hits. No per-object bitset or depth peeling.
    for (var j=1u;j<count;j++) {
        let key=cover_crossings[base+j];
        var k=j;
        while k>0u && precedes(key,cover_crossings[base+k-1u]) {
            cover_crossings[base+k]=cover_crossings[base+k-1u];
            k-=1u;
        }
        cover_crossings[base+k]=key;
    }
    var result=CoverResult(0u,0,0u,select(0u,COVER_AMBIGUOUS|COVER_OVERFLOW,raw>COVER_HITS),0u,0);
    var j=0u;
    while j<count {
        let object=cover_crossings[base+j].x;
        let nearest_depth=cover_crossings[base+j].y&COVER_DEPTH_MASK;
        let key=0xffffffffu-((min((nearest_depth+5u)/10u,65534u)<<16u)|object);
        result.nearest_key=max(result.nearest_key,key);
        result.count+=1u;
        var winding=0i;
        var start=0u;
        var entry_incidence=0u;
        while j<count && cover_crossings[base+j].x==object {
            let depth=cover_crossings[base+j].y&COVER_DEPTH_MASK;
            var front=false;
            var back=false;
            var front_incidence=0u;
            var back_incidence=0u;
            // Anchor tolerance to the earliest depth, so near hits cannot
            // transitively merge a thicker interval.
            while j<count && cover_crossings[base+j].x==object &&
                (cover_crossings[base+j].y&COVER_DEPTH_MASK)<=depth+2u {
                let packed=cover_crossings[base+j].y;
                let entry=(packed&COVER_ENTRY)!=0u;
                let incidence=(packed>>COVER_INCIDENCE_SHIFT)&COVER_INCIDENCE_MAX;
                front=front||entry;
                back=back||!entry;
                if entry { front_incidence=max(front_incidence,incidence); }
                else { back_incidence=max(back_incidence,incidence); }
                j+=1u;
            }
            if front && back {
                result.flags|=COVER_AMBIGUOUS|COVER_COINCIDENT;
                continue;
            }
            result.crossings+=1u;
            if front {
                if winding==0 {
                    start=depth;
                    entry_incidence=front_incidence;
                }
                winding+=1;
            } else if winding>0 {
                winding-=1;
                if winding==0 {
                    let length_mm=depth-start;
                    result.thickness+=i32(length_mm);
                    // Use the nearer-normal thickness of the paired
                    // surfaces for the visual cue. A thin slab remains
                    // thin even when the camera grazes along it.
                    let incidence=max(1u,min(entry_incidence,back_incidence));
                    result.visual_thickness+=i32(round(f32(length_mm)*f32(incidence)/f32(COVER_INCIDENCE_MAX)));
                }
            } else {
                // A camera inside a solid and an open/backwards face are
                // indistinguishable without geometry beyond the ray segment.
                result.flags|=COVER_AMBIGUOUS|COVER_UNPAIRED;
            }
        }
        if winding!=0 {
            // Width of an unclosed interval is unknown. Keep only confirmed
            // intervals, and mark uncertainty rather than extending to target.
            result.flags|=COVER_AMBIGUOUS|COVER_UNPAIRED;
        }
    }
    cover_results[i]=result;
}
fn exact_intersection(ray: CoverRay, tri: CoverTriangle) -> f32 {
    let dir = ray.direction_limit.xyz;
    let edge1 = tri.b - tri.a;
    let edge2 = tri.c - tri.a;
    let p = cross(dir, edge2);
    let det = dot(edge1, p);
    if abs(det) < 1e-8 { return -1.0; }
    let inv = 1.0 / det;
    let delta = cover.camera.xyz - tri.a;
    let u = dot(delta, p) * inv;
    let q = cross(delta, edge1);
    let v = dot(dir, q) * inv;
    if u < -0.000001 || v < -0.000001 || u + v > 1.000001 { return -1.0; }
    return dot(edge2, q) * inv;
}
