// Composited after tone mapping using the same posed ID mask as selection.
// The surface grid is the rez effect's anti-aliased world-space grid.
struct CoverParams {
    vp: mat4x4<f32>, inverse_vp: mat4x4<f32>, camera: vec4<f32>,
    sizes: vec4<u32>, options: vec4<u32>,
    display_vp: mat4x4<f32>, display_inverse_vp: mat4x4<f32>, display_camera: vec4<f32>,
    settings: vec4<f32>,
    avatar_color: vec4<f32>, obstacle_color: vec4<f32>,
    hud: vec4<u32>,
}
struct CoverObject {
    sphere: vec4<f32>, flags: u32, avatar: u32, state: u32, anchor: u32,
    boxes: u32, box_count: u32, binds: u32, arrive: u32,
}
struct AvatarCandidate { sphere: vec4<f32>, id: u32, pad: array<u32,3> }
struct Avatars { count: u32, attempts: u32, queries: u32, pad: u32, entries: array<AvatarCandidate> }
struct HudSummary {
    probes: u32, blocked: u32, count_sum: u32, thickness_sum: u32,
    measured_probes: u32, flags: u32, measured_blocked: u32, nearest_key: u32,
    filtered_depth: u32, terrain_key: u32,
}
struct HudIdentity { color: vec4<f32>, id: vec4<u32> }
struct HudBounds { x_min_inverse: u32, y_min_inverse: u32, x_max: u32, y_max: u32 }
struct CoverRay { direction_limit: vec4<f32>, info: vec4<u32> }
struct CoverRayData { count: u32, pad: array<u32,3>, heads: array<u32,1024>, rays: array<CoverRay> }
@group(0) @binding(0) var<uniform> cover: CoverParams;
@group(0) @binding(1) var<storage, read> objects: array<CoverObject>;
@group(0) @binding(2) var<storage, read> avatars: Avatars;
@group(0) @binding(3) var<storage, read> summaries: array<HudSummary>;
@group(0) @binding(4) var world_depth: texture_depth_2d;
@group(0) @binding(5) var avatar_ids: texture_2d<u32>;
@group(0) @binding(6) var avatar_depth: texture_depth_2d;
@group(0) @binding(7) var<storage, read> bounds_command: array<u32>;
@group(0) @binding(8) var<storage, read> screen_bounds: array<HudBounds>;
@group(0) @binding(9) var obstacle_ids: texture_2d<u32>;
@group(0) @binding(10) var obstacle_depth: texture_depth_2d;
@group(0) @binding(11) var<storage, read> identity_colors: array<HudIdentity>;
@group(0) @binding(12) var<storage, read> front_objects: array<u32>;
@group(0) @binding(13) var<storage, read> rays: CoverRayData;
// Match the front layer selected by cover_hud_prepare.wgsl.
const FRONT_BAND_CM: f32 = 75.0;
const GRID_MIN_RADIUS: f32 = 1.0;
const GRID_MAX_RADIUS: f32 = 2.0;
override OUTPUT_SRGB: bool = true;

struct HudVertex {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) local: vec2<f32>,
    @location(2) @interpolate(flat) avatar: u32,
    @location(3) @interpolate(flat) grid_volume: vec4<f32>,
    @location(4) @interpolate(flat) target_distance: f32,
}

@vertex
fn vs_cover_hud(@builtin(vertex_index) vertex:u32,@builtin(instance_index) instance:u32) -> HudVertex {
    let candidate=avatars.entries[instance];
    let sphere=candidate.sphere;
    let id=candidate.id;
    // The preference stage keeps the avatar large while demonstrating the
    // configured distance fade. Live scenes supply zero for this override.
    let target_distance=select(distance(sphere.xyz,cover.camera.xyz),cover.display_camera.w,cover.display_camera.w>0.0);
    let corners=array<vec2<f32>,6>(vec2<f32>(0,0),vec2<f32>(1,0),vec2<f32>(1,1),
        vec2<f32>(0,0),vec2<f32>(1,1),vec2<f32>(0,1));
    let local=corners[vertex];
    var lo=vec2<f32>(1.0);
    var hi=vec2<f32>(-1.0);
    let size=vec2<f32>(textureDimensions(avatar_ids));
    let bounds=screen_bounds[id];
    if bounds.x_max!=0u && bounds.y_max!=0u {
        let min_px=vec2<f32>(f32(0xffffffffu-bounds.x_min_inverse),f32(0xffffffffu-bounds.y_min_inverse));
        let max_px=vec2<f32>(f32(bounds.x_max),f32(bounds.y_max));
        lo=vec2<f32>(min_px.x/size.x*2.0-1.0,1.0-max_px.y/size.y*2.0);
        hi=vec2<f32>(max_px.x/size.x*2.0-1.0,1.0-min_px.y/size.y*2.0);
    } else {
        // Impostors and fully overlapping avatar masks use a conservative
        // upright body rectangle rather than the projected bounding cube.
        let vp=cover.display_vp;
        let right=normalize(vec3<f32>(vp[0].x,vp[1].x,vp[2].x));
        let up=normalize(vec3<f32>(vp[0].y,vp[1].y,vp[2].y));
        for (var k=0u;k<4u;k++) {
            let corner=vec2<f32>(f32(k&1u),f32((k>>1u)&1u))*2.0-1.0;
            let p=sphere.xyz+(right*corner.x*0.45+up*corner.y*0.95)*sphere.w;
            let clip=vp*vec4<f32>(p,1.0);
            if clip.w<=0.001 { return HudVertex(vec4<f32>(2,2,0,1),vec2<f32>(0),local,id,vec4<f32>(0),target_distance); }
            lo=min(lo,clip.xy/clip.w);
            hi=max(hi,clip.xy/clip.w);
        }
    }
    let pad=vec2<f32>(4.0)/size*2.0;
    lo-=pad;
    hi+=pad;
    let span=max(hi-lo,pad);
    let focused=bounds_command[4]==id;
    var draw_lo=lo-pad;
    var draw_hi=hi+pad;
    var volume=vec4<f32>(0);
    if cover.hud.x!=0u&&focused&&bounds_command[5]!=0u&&bounds_command[6]<cover.sizes.w {
        // Project a bounded world-space region at the measured front depth.
        // Avatar brackets retain their independently measured screen bounds.
        let depth=f32((0xffffffffu-bounds_command[5])>>16u)*0.01;
        let grid_limit=min(75.0,cover.camera.w);
        if target_distance<grid_limit && depth<grid_limit {
            let center=cover.camera.xyz+rays.rays[bounds_command[6]].direction_limit.xyz*depth;
            let radius=clamp(sphere.w*1.35,GRID_MIN_RADIUS,GRID_MAX_RADIUS);
            volume=vec4<f32>(center,radius);
            for (var k=0u;k<8u;k++) {
                let corner=vec3<f32>(f32(k&1u),f32((k>>1u)&1u),f32((k>>2u)&1u))*2.0-1.0;
                let clip=cover.display_vp*vec4<f32>(center+corner*radius,1.0);
                if clip.w<=0.001 {
                    draw_lo=vec2<f32>(-1.0);
                    draw_hi=vec2<f32>(1.0);
                    break;
                }
                draw_lo=min(draw_lo,clip.xy/clip.w);
                draw_hi=max(draw_hi,clip.xy/clip.w);
            }
        }
    }
    let ndc=mix(clamp(draw_lo,vec2<f32>(-1.0),vec2<f32>(1.0)),clamp(draw_hi,vec2<f32>(-1.0),vec2<f32>(1.0)),local);
    return HudVertex(vec4<f32>(ndc,0,1),ndc*vec2<f32>(0.5,-0.5)+0.5,(ndc-lo)/span,id,volume,target_distance);
}

fn world_at(uv:vec2<f32>,z:f32)->vec3<f32> {
    let h=cover.display_inverse_vp*vec4<f32>(uv*vec2<f32>(2,-2)+vec2<f32>(-1,1),max(z,1e-6),1);
    return h.xyz/h.w;
}
fn pixel_at(uv:vec2<f32>,size:vec2<u32>)->vec2<i32> {
    return clamp(vec2<i32>(uv*vec2<f32>(size)),vec2<i32>(0),vec2<i32>(size)-1);
}
fn target_at(pixel:vec2<i32>)->u32 {
    let size=vec2<i32>(textureDimensions(avatar_ids));
    let id=textureLoad(avatar_ids,clamp(pixel,vec2<i32>(0),size-1),0).r;
    if id==0u || id>cover.sizes.z { return 0xffffffffu; }
    return objects[id-1u].avatar;
}
fn target_depth_at(pixel:vec2<i32>)->f32 {
    return textureLoad(avatar_depth,clamp(pixel,vec2<i32>(0),vec2<i32>(textureDimensions(avatar_depth))-1),0);
}
fn to_output(col:vec3<f32>)->vec3<f32> {
    if OUTPUT_SRGB { return col; }
    return select(12.92*col,1.055*pow(max(col,vec3<f32>(0)),vec3<f32>(1.0/2.4))-0.055,col>vec3<f32>(0.0031308));
}

fn grid_at(p:vec3<f32>)->f32 {
    let fw=fwidth(p);
    let cross_n=cross(dpdx(p),dpdy(p));
    let normal=cross_n/max(1e-8,length(cross_n));
    return max(surface_grid_lines(p,normal,0.25,fw),0.25*surface_grid_scan(p.z,0.0625,fw.z));
}

@fragment
fn fs_cover_hud(in:HudVertex)->@location(0) vec4<f32> {
    let summary=summaries[in.avatar];
    let focused=bounds_command[4]==in.avatar;
    let thickness=bitcast<f32>(summary.filtered_depth);
    let identity=identity_colors[in.avatar].color;
    let avatar_tint=select(cover.avatar_color.rgb,identity.rgb,identity.a>0.0);
    let obstacle_tint=select(cover.obstacle_color.rgb,avatar_tint,cover.settings.w>0.5);
    let z=textureLoad(world_depth,pixel_at(in.uv,textureDimensions(world_depth)),0);
    let local_pixel=max(fwidth(in.local),vec2<f32>(1e-5));
    let pixel=pixel_at(in.uv,textureDimensions(avatar_ids));
    let collision_raw=textureLoad(obstacle_ids,pixel_at(in.uv,textureDimensions(obstacle_ids)),0).r;
    let collision_id=collision_raw&0x7fffffffu;
    let collision_alpha=(collision_raw&0x80000000u)!=0u;
    let collision_z=textureLoad(obstacle_depth,pixel_at(in.uv,textureDimensions(obstacle_depth)),0);
    let avatar_z=target_depth_at(pixel);
    // World coordinates on the measured collision surface and avatar pose,
    // even where either is behind an opaque visual phantom. Derivatives
    // are taken before the divergent visibility checks.
    let collision_world=world_at(in.uv,collision_z);
    var collision_grid=0.0;
    if cover.hud.x!=0u { collision_grid=grid_at(collision_world); }
    let center=target_at(pixel);
    let here=center==in.avatar;
    var neighbor=false;
    var other=false;
    var edge_depth=select(0.0,avatar_z,here);
    let offsets=array<vec2<i32>,4>(vec2<i32>(-1,0),vec2<i32>(1,0),vec2<i32>(0,-1),vec2<i32>(0,1));
    for (var i=0u;i<4u;i++) {
        let np=pixel+offsets[i];
        let matching=target_at(np)==in.avatar;
        neighbor=neighbor||matching;
        other=other||!matching;
        if matching { edge_depth=max(edge_depth,target_depth_at(np)); }
    }
    let own_edge=(here&&other)||(!here&&neighbor);
    let pose_distance=distance(world_at(in.uv,edge_depth),cover.display_camera.xyz);
    let edge_visible=edge_depth>0.0&&(z<=0.0||pose_distance<=distance(world_at(in.uv,z),cover.display_camera.xyz)+0.06);
    let terrain_collision=collision_id==0x7fffffffu;
    let selected_collision=focused&&collision_id!=0u&&(collision_id<=cover.sizes.z||terrain_collision)&&collision_z>0.0;
    // Compare metric distances: a fixed reverse-Z epsilon would become
    // several metres wide at the far end of the targeting range.
    let physically_hidden=selected_collision&&edge_depth>0.0&&distance(collision_world,cover.display_camera.xyz)+0.04<pose_distance;
    let obstacle=selected_collision&&in.grid_volume.w>0.0&&summary.blocked!=0u&&(!here||physically_hidden);
    let border=min(in.local,vec2<f32>(1)-in.local)/local_pixel;
    let extent=1.0/local_pixel;
    let corner_length=min(vec2<f32>(select(9.0,15.0,focused)),extent*0.28);
    let stroke=clamp(min(extent.x,extent.y)*0.10,0.7,1.7);
    // Each arm occupies at most 28% of its side. Keep a visible gap
    // between opposing corners even when the projected avatar is tiny.
    let arm_x=(1.0-smoothstep(stroke-0.4,stroke+0.4,border.y))*(1.0-smoothstep(corner_length.x-0.4,corner_length.x+0.4,border.x));
    let arm_y=(1.0-smoothstep(stroke-0.4,stroke+0.4,border.x))*(1.0-smoothstep(corner_length.y-0.4,corner_length.y+0.4,border.y));
    let corner=max(arm_x,arm_y)*smoothstep(-0.8,0.2,min(border.x,border.y));
    // Near avatars occupy more pixels and need less highlight to read as
    // strongly as distant ones. Only the final 20 m of the fixed range
    // fade out the indicator.
    let range_fade=1.0-smoothstep(cover.camera.w-20.0,cover.camera.w,in.target_distance);
    let distance_gain=0.45+0.30*smoothstep(10.0,50.0,in.target_distance)+0.25*smoothstep(50.0,100.0,in.target_distance);
    let distance_opacity=distance_gain*range_fade;
    let grid_limit=min(75.0,cover.camera.w);
    let grid_distance_opacity=1.0-smoothstep(grid_limit*(2.0/3.0),grid_limit,max(in.target_distance,distance(collision_world,cover.camera.xyz)));
    let grid_radius=max(in.grid_volume.w,0.001);
    let grid_fade=1.0-smoothstep(grid_radius*0.60,grid_radius,distance(collision_world,in.grid_volume.xyz));

    // The mask is anchored to the projected avatar rather than world
    // geometry. Screen-space antialiasing keeps small distant hatches
    // from shimmering or collapsing into a solid color.
    let hatch_period=clamp(min(extent.y*0.14,extent.x*0.32),8.0,24.0);
    let hatch_position=(in.local-vec2<f32>(0.5))/local_pixel;
    let hatch_phase=(hatch_position.x-hatch_position.y)*0.7071068/hatch_period;
    let hatch_aa=clamp(fwidth(hatch_phase)*0.5,0.01,0.24);
    let hatch_depth=max(0.1,cover.settings.x);
    let fade_depth=max(hatch_depth+0.1,cover.settings.y);
    // Begin with a legible gap, introducing it through alpha rather than
    // shrinking it to a subpixel line. Widen it to half the period at the
    // full hatch depth. The gap is always at least three screen pixels.
    let progress=smoothstep(0.0,hatch_depth,thickness);
    let min_gap=max(0.20,3.0/hatch_period);
    let gap_fraction=mix(min_gap,0.50,progress);
    let half_band=(1.0-gap_fraction)*0.5;
    let hatch=1.0-smoothstep(half_band-hatch_aa,half_band+hatch_aa,abs(fract(hatch_phase+0.5)-0.5));
    let introduction=smoothstep(0.0,min(0.25,hatch_depth*0.25),thickness);
    let remaining_fade=1.0-smoothstep(hatch_depth,fade_depth,thickness);
    let occluded_mask=mix(1.0,hatch,introduction)*remaining_fade;
    let outline_mask=mix(1.0,max(hatch,0.45),introduction)*remaining_fade;

    // Visible body pixels keep their highlight even when other rays are
    // deeply covered or incomplete. The private mask can see backfaces
    // rejected by the main depth pass when the camera crosses a wall;
    // only alpha/invisible physical faces override confirmed visibility.
    let blocks_visible=physically_hidden&&collision_alpha;
    let visible_exposed=edge_visible&&!blocks_visible&&
        (focused||summary.blocked<summary.probes||bounds_command[7]!=0u);
    let exposed=(summary.blocked==0u&&thickness<0.001) || visible_exposed;
    let pose_mask=select(occluded_mask,1.0,exposed);
    let edge_mask=select(outline_mask,1.0,exposed);
    let pose_known=summary.probes!=0u;
    var grid_alpha=0.0;
    if cover.hud.x!=0u && obstacle {
        var key=0u;
        if terrain_collision {
            key=bounds_command[8];
        } else {
            key=front_objects[collision_id-1u];
        }
        if key!=0u && bounds_command[5]!=0u {
            var cm=f32((0xffffffffu-key)>>16u);
            if terrain_collision { cm=distance(collision_world,cover.camera.xyz)*100.0; }
            let front_cm=f32((0xffffffffu-bounds_command[5])>>16u);
            let band_fade=1.0-smoothstep(FRONT_BAND_CM*0.8,FRONT_BAND_CM,cm-front_cm);
            grid_alpha=band_fade*grid_fade*grid_distance_opacity*remaining_fade*distance_gain*(0.045+0.55*collision_grid);
        }
    }
    var avatar_alpha=0.0;
    if pose_known {
        if own_edge {
            avatar_alpha=max(avatar_alpha,select(0.80,0.95,focused)*edge_mask*distance_opacity);
        }
        if here {
            // Keep the avatar fill clean so the hatch pattern alone conveys depth.
            avatar_alpha=max(avatar_alpha,select(0.28,0.42,focused)*pose_mask*distance_opacity);
        }
    }
    // Depth never dims or removes the bounding brackets.
    avatar_alpha=max(avatar_alpha,corner*select(0.72,0.95,focused)*distance_opacity);
    let exposed_grid=grid_alpha*(1.0-avatar_alpha);
    let alpha=avatar_alpha+exposed_grid;
    let tint=(avatar_tint*avatar_alpha+obstacle_tint*exposed_grid)/max(1e-6,alpha);
    return vec4<f32>(to_output(tint),alpha*cover.settings.z);
}
