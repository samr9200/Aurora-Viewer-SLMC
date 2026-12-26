// GPU-resident per-target summaries and posed selection-mask draw list.
struct HudSummary {
    probes: atomic<u32>, blocked: atomic<u32>, count_sum: atomic<u32>,
    thickness_sum: atomic<u32>, measured_probes: atomic<u32>, flags: atomic<u32>,
    measured_blocked: atomic<u32>, nearest_key: atomic<u32>,
    filtered_depth: atomic<u32>, terrain_key: atomic<u32>,
}
struct HudHistory {
    id: vec4<u32>,
    depth: f32,
    frame: u32,
    pad: vec2<u32>,
}
struct HudIdentity { color: vec4<f32>, id: vec4<u32> }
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
@group(0) @binding(28) var<storage, read_write> hud_history: array<HudHistory>;
@group(0) @binding(29) var<storage, read> hud_identities: array<HudIdentity>;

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
    let terrain=terrain_samples[i];
    // A deep or saturated ray still contributes to the target indicator.
    // Its silhouette can fade out, while the brackets remain available.
    let overflow=(result.flags&COVER_OVERFLOW)!=0u;
    let blocked=result.count!=0u || terrain.nearest_key!=0u || overflow;
    atomicAdd(&hud_summaries[target_id].probes,1u);
    atomicAdd(&hud_summaries[target_id].blocked,u32(blocked));
    atomicAdd(&hud_summaries[target_id].count_sum,result.count+u32(terrain.nearest_key!=0u));
    // Clamp each sample before averaging. One grazing or exceptionally
    // thick ray must not erase the information from the other valid rays.
    // Overflow is missing evidence, not a measured thick obstruction.
    if !overflow {
        atomicAdd(&hud_summaries[target_id].measured_probes,1u);
        atomicAdd(&hud_summaries[target_id].measured_blocked,u32(blocked));
        let thickness=u32(max(0,result.visual_thickness))+terrain.thickness;
        let depth=min(thickness,u32(cover.settings.y*1000.0));
        atomicAdd(&hud_summaries[target_id].thickness_sum,depth);
    }
    atomicOr(&hud_summaries[target_id].flags,result.flags);
    atomicMax(&hud_summaries[target_id].terrain_key,terrain.nearest_key);
    if !overflow {
        atomicMax(&hud_summaries[target_id].nearest_key,result.nearest_key);
    }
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
    let terrain=terrain_samples[i];
    if terrain.nearest_key==nearest || ((result.flags&COVER_OVERFLOW)==0u && result.nearest_key==nearest) {
        atomicMin(&hud_bounds_command[6],i);
    }
    if (result.flags&COVER_OVERFLOW)!=0u || result.count==0u { return; }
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
    if distance(avatar.sphere.xyz,cover.camera.xyz)>=cover.camera.w { return; }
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
    // A saturated allocation has incomplete depth measurements. Retain
    // the exposed pose and fade the previous covered pose toward brackets.
    let saturated=atomicLoad(&cover_ray_data.count)>cover.sizes.w || atomicLoad(&work_count)>cover.options.x;
    let count=min(atomicLoad(&cover_avatars.count),arrayLength(&cover_avatars.entries));
    atomicStore(&hud_bounds_command[7],u32(saturated));
    atomicStore(&hud_bounds_command[8],0u);
    atomicStore(&hud_bounds_command[1],count);
    atomicStore(&hud_bounds_command[2],0u);
    atomicStore(&hud_bounds_command[3],0u);
    // Prefer a centered avatar, using distance as a tie breaker when several
    // bounds overlap. Keep every target's measurements and secondary indicator.
    var focus=0xffffffffu;
    var best=1e10;
    for (var i=0u;i<count;i++) {
        let avatar=cover_avatars.entries[i];
        let id=avatar.id;
        if atomicLoad(&hud_summaries[id].probes)!=0u {
            let blocked=atomicLoad(&hud_summaries[id].measured_blocked);
            let measured=f32(atomicLoad(&hud_summaries[id].thickness_sum))/(1000.0*max(1.0,f32(blocked)));
            let trustworthy=!saturated&&atomicLoad(&hud_summaries[id].measured_probes)!=0u;
            let depth=select(cover.settings.y,min(measured,cover.settings.y),trustworthy);
            let identity=hud_identities[id].id;
            let previous=hud_history[id];
            let valid=any(identity!=vec4<u32>(0)) && all(previous.id==identity) && previous.frame+1u==cover.hud.z;
            let filtered=select(depth,mix(previous.depth,depth,bitcast<f32>(cover.hud.y)),valid);
            atomicStore(&hud_summaries[id].filtered_depth,bitcast<u32>(filtered));
            hud_history[id]=HudHistory(identity,filtered,cover.hud.z,vec2<u32>(0));
        }
        let clip=cover.display_vp*vec4<f32>(avatar.sphere.xyz,1.0);
        if clip.w<=0.001 { continue; }
        let screen=clip.xy/clip.w;
        let target_distance=distance(avatar.sphere.xyz,cover.camera.xyz);
        let score=dot(screen,screen)+0.025*target_distance/cover.camera.w;
        if score<best || (score==best && avatar.id<focus) {
            best=score; focus=avatar.id;
        }
    }
    atomicStore(&hud_bounds_command[4],focus);
    atomicStore(&hud_bounds_command[5],0u);
    atomicStore(&hud_bounds_command[6],0xffffffffu);
    // The focused collision mask also distinguishes exposed pixels and
    // alpha-textured cover at longer range; the compositor draws the grid
    // itself only within its shorter, fixed projection range.
    if focus!=0xffffffffu && !saturated {
        let terrain=atomicLoad(&hud_summaries[focus].terrain_key);
        atomicStore(&hud_bounds_command[5],max(atomicLoad(&hud_summaries[focus].nearest_key),terrain));
        atomicStore(&hud_bounds_command[8],terrain);
    }
}

// Reuse the existing terrain draws in the private collision mask only when
// the focused target has a confirmed terrain obstruction.
@compute @workgroup_size(64)
fn gather_terrain_mask(@builtin(global_invocation_id) gid:vec3<u32>) {
    if gid.x>=cover.hud.w || atomicLoad(&hud_bounds_command[8])==0u { return; }
    let chunk=terrain_chunks[gid.x];
    if !sphere_in_view(chunk.sphere) { return; }
    let focus=atomicLoad(&hud_bounds_command[4]);
    if focus>=cover.sizes.z { return; }
    let target_sphere=cover_objects[focus].sphere;
    let line=target_sphere.xyz-cover.camera.xyz;
    let along=clamp(dot(chunk.sphere.xyz-cover.camera.xyz,line)/max(dot(line,line),0.001),0.0,1.0);
    let closest=cover.camera.xyz+line*along;
    if distance(chunk.sphere.xyz,closest)>chunk.sphere.w+target_sphere.w+2.0 { return; }
    let at=atomicAdd(&hud_obstacle_count,1u)*5u;
    if at+4u>=arrayLength(&hud_obstacle_commands) { return; }
    hud_obstacle_commands[at]=chunk.draw.x;
    hud_obstacle_commands[at+1u]=1u;
    hud_obstacle_commands[at+2u]=chunk.draw.y;
    hud_obstacle_commands[at+3u]=chunk.draw.z;
    hud_obstacle_commands[at+4u]=chunk.draw.w;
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
