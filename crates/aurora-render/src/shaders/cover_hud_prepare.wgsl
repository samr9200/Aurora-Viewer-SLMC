// GPU-resident per-target summaries and posed selection-mask draw list.
struct HudSummary {
    probes: atomic<u32>, blocked: atomic<u32>, count_sum: atomic<u32>,
    thickness_sum: atomic<u32>, reliable: atomic<u32>, flags: atomic<u32>,
    depth_blocked: atomic<u32>, nearest_key: atomic<u32>,
}
struct HudBounds { x_min_inverse: atomic<u32>, y_min_inverse: atomic<u32>, x_max: atomic<u32>, y_max: atomic<u32> }
@group(0) @binding(17) var<storage, read_write> hud_summaries: array<HudSummary>;
@group(0) @binding(18) var<storage, read_write> hud_mask_commands: array<u32>;
@group(0) @binding(19) var<storage, read_write> hud_mask_count: atomic<u32>;
@group(0) @binding(20) var<storage, read_write> hud_bounds_command: array<atomic<u32>>;
@group(0) @binding(21) var<storage, read_write> hud_obstacle_commands: array<u32>;
@group(0) @binding(22) var<storage, read_write> hud_obstacle_count: atomic<u32>;
@group(0) @binding(23) var<storage, read_write> hud_screen_bounds: array<HudBounds>;
@group(0) @binding(24) var hud_avatar_ids: texture_2d<u32>;
@group(0) @binding(25) var<storage, read_write> hud_front_objects: array<atomic<u32>>;

// Packed hit depths use centimetres in the high half of the inverse key.
// All objects in this initial 75 cm front layer can contribute to the grid.
const FRONT_BAND_CM: u32 = 75u;

@compute @workgroup_size(64)
fn summarize_hud(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i=gid.x;
    if i>=sample_count() { return; }
    let ray=cover_ray_data.rays[i];
    let target_id=ray.info.w;
    if ray.info.x!=1u || target_id>=cover.sizes.z { return; }
    let result=cover_results[i];
    let max_depth=cover.settings.x*1000.0;
    if (result.flags&COVER_OVERFLOW)!=0u || (result.count!=0u && (max_depth<=0.0 || f32(result.thickness)>max_depth)) { return; }
    atomicAdd(&hud_summaries[target_id].probes,1u);
    atomicAdd(&hud_summaries[target_id].blocked,u32(result.count!=0u));
    atomicAdd(&hud_summaries[target_id].depth_blocked,u32((ray.info.z&COVER_DEPTH_BLOCKED)!=0u));
    atomicAdd(&hud_summaries[target_id].count_sum,result.count);
    // The resolver only includes complete intervals, even when another
    // crossing on the same ray could not be paired.
    atomicAdd(&hud_summaries[target_id].thickness_sum,u32(max(0,result.thickness)));
    if (result.flags&COVER_AMBIGUOUS)==0u {
        atomicAdd(&hud_summaries[target_id].reliable,1u);
    }
    atomicOr(&hud_summaries[target_id].flags,result.flags);
    atomicMax(&hud_summaries[target_id].nearest_key,result.nearest_key);
}

// The focused avatar's confirmed probes already have depth-ordered hits per
// object. Mark all first surfaces in the same front layer for its grid.
@compute @workgroup_size(64)
fn mark_hud_front_objects(@builtin(global_invocation_id) gid:vec3<u32>) {
    let i=gid.x;
    let focus=atomicLoad(&hud_bounds_command[4]);
    let nearest=atomicLoad(&hud_bounds_command[5]);
    if nearest==0u || i>=sample_count() { return; }
    let ray=cover_ray_data.rays[i];
    if ray.info.x!=1u || ray.info.w!=focus { return; }
    let result=cover_results[i];
    if (result.flags&COVER_OVERFLOW)!=0u || result.count==0u || cover.settings.x<=0.0 || f32(result.thickness)>cover.settings.x*1000.0 { return; }
    if result.nearest_key==nearest { atomicMin(&hud_bounds_command[6],i); }
    let front_cm=(0xffffffffu-nearest)>>16u;
    let count=min(atomicLoad(&cover_hit_counts[i]),COVER_HITS);
    let base=i*COVER_HITS;
    var previous=0xffffffffu;
    for (var j=0u;j<count;j++) {
        let hit=cover_crossings[base+j];
        if hit.x==previous { continue; }
        previous=hit.x;
        let depth_cm=min(((hit.y&COVER_DEPTH_MASK)+5u)/10u,65534u);
        if hit.x<cover.sizes.z && depth_cm<=front_cm+FRONT_BAND_CM {
            let key=0xffffffffu-((depth_cm<<16u)|hit.x);
            atomicMax(&hud_front_objects[hit.x],key);
        }
    }
}

// The front layer gets a shared ID and private depth mask. The ordinary
// world depth can belong to unrelated or phantom geometry.
@compute @workgroup_size(64)
fn gather_hud_obstacle(@builtin(global_invocation_id) gid: vec3<u32>) {
    let record=gid.x;
    if record>=cover.sizes.y || !eligible(record) { return; }
    let face=cull_face(record);
    if (cover_objects[face.object].flags&COVER_PHYSICS_UNKNOWN)!=0u || atomicLoad(&hud_front_objects[face.object])==0u || face.base_vertex<0 || face.first_index>arrayLength(&indices)*2u ||
        face.index_count>arrayLength(&indices)*2u-face.first_index { return; }
    let at=atomicAdd(&hud_obstacle_count,1u)*5u;
    if at+4u>=arrayLength(&hud_obstacle_commands) { return; }
    hud_obstacle_commands[at]=face.index_count;
    hud_obstacle_commands[at+1u]=1u;
    hud_obstacle_commands[at+2u]=face.first_index;
    hud_obstacle_commands[at+3u]=bitcast<u32>(face.base_vertex);
    hud_obstacle_commands[at+4u]=record;
}

@compute @workgroup_size(64)
fn gather_hud_mask(@builtin(global_invocation_id) gid: vec3<u32>) {
    let record=gid.x;
    if record>=cover.sizes.y { return; }
    let face=cull_face(record);
    let face_pass=face.bits&7u;
    if face.object>=cover.sizes.z || face_pass==0u || face_pass>4u || face.index_count<3u { return; }
    let object=cover_objects[face.object];
    if (object.flags&1u)==0u || (object.flags&(8u|128u|512u))!=0u || object.avatar>=cover.sizes.z { return; }
    let avatar=cover_objects[object.avatar];
    // Use loaded, normally drawn posed geometry. Impostors still get bounds
    // indicators, without drawing their unavailable high-detail meshes.
    if (avatar.state&1u)==0u || (avatar.state&4u)!=0u || ((avatar.state&2u)!=0u && (object.flags&2u)==0u) || atomicLoad(&hud_summaries[object.avatar].probes)==0u { return; }
    if distance(avatar.sphere.xyz,cover.camera.xyz)>=min(150.0,cover.camera.w) { return; }
    if face.base_vertex<0 || face.first_index>arrayLength(&indices)*2u || face.index_count>arrayLength(&indices)*2u-face.first_index { return; }
    let at=atomicAdd(&hud_mask_count,1u)*5u;
    if at+4u>=arrayLength(&hud_mask_commands) { return; }
    hud_mask_commands[at]=face.index_count;
    hud_mask_commands[at+1u]=1u;
    hud_mask_commands[at+2u]=face.first_index;
    hud_mask_commands[at+3u]=bitcast<u32>(face.base_vertex);
    hud_mask_commands[at+4u]=record;
}

@compute @workgroup_size(1)
fn finish_hud_bounds() {
    atomicStore(&hud_bounds_command[0],6u);
    // A saturated sample allocation has incomplete target coverage.
    let count=select(min(atomicLoad(&cover_avatars.count),arrayLength(&cover_avatars.entries)),0u,
        atomicLoad(&cover_ray_data.count)>cover.sizes.w || atomicLoad(&work_count)>cover.options.x);
    atomicStore(&hud_bounds_command[1],count);
    atomicStore(&hud_bounds_command[2],0u);
    atomicStore(&hud_bounds_command[3],0u);
    // Prefer a centered avatar, using distance as a tie breaker when several
    // bounds overlap. Keep every target's measurements and secondary indicator.
    var focus=0xffffffffu;
    var best=1e10;
    var focus_distance=1e10;
    for (var i=0u;i<count;i++) {
        let avatar=cover_avatars.entries[i];
        if atomicLoad(&hud_summaries[avatar.id].probes)==0u { continue; }
        let clip=cover.display_vp*vec4<f32>(avatar.sphere.xyz,1.0);
        if clip.w<=0.001 { continue; }
        let screen=clip.xy/clip.w;
        let target_distance=distance(avatar.sphere.xyz,cover.camera.xyz);
        let score=dot(screen,screen)+0.001*target_distance;
        if score<best || (score==best && avatar.id<focus) {
            best=score; focus=avatar.id; focus_distance=target_distance;
        }
    }
    atomicStore(&hud_bounds_command[4],focus);
    atomicStore(&hud_bounds_command[5],0u);
    atomicStore(&hud_bounds_command[6],0xffffffffu);
    let grid_limit=min(75.0,cover.camera.w);
    if focus!=0xffffffffu && focus_distance<grid_limit {
        let key=atomicLoad(&hud_summaries[focus].nearest_key);
        let first_depth=f32((0xffffffffu-key)>>16u)*0.01;
        if key!=0u && first_depth<grid_limit { atomicStore(&hud_bounds_command[5],key); }
    }
}

// Exact screen rectangle from the rendered avatar ID mask, including the
// parts hidden by world geometry. Only covered pixels perform atomics.
@compute @workgroup_size(8,8)
fn measure_hud_bounds(@builtin(global_invocation_id) gid: vec3<u32>) {
    let size=textureDimensions(hud_avatar_ids);
    if any(gid.xy>=size) { return; }
    let id=textureLoad(hud_avatar_ids,vec2<i32>(gid.xy),0).r;
    if id==0u || id>cover.sizes.z { return; }
    let avatar=cover_objects[id-1u].avatar;
    if avatar>=cover.sizes.z { return; }
    atomicMax(&hud_screen_bounds[avatar].x_min_inverse,0xffffffffu-gid.x);
    atomicMax(&hud_screen_bounds[avatar].y_min_inverse,0xffffffffu-gid.y);
    atomicMax(&hud_screen_bounds[avatar].x_max,gid.x+1u);
    atomicMax(&hud_screen_bounds[avatar].y_max,gid.y+1u);
}
