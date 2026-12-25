// A small avatar-only pass over the world's resident meshes and materials.
// Source records, joint palettes, texture pages and skinning are the same as
// the world. Only the preview camera, floor and sample obstacle are local.
struct CombatPreviewUniform {
    vp: mat4x4<f32>,
    to_stage: mat4x4<f32>,
    origin: vec4<f32>,
    eye: vec4<f32>,
    background: vec4<f32>,
    floor: vec4<f32>,
    wall_min: vec4<f32>,
    wall_max: vec4<f32>,
    options: vec4<u32>,
}
@group(0) @binding(90) var<uniform> combat_preview: CombatPreviewUniform;

struct CombatAvatarOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) record: u32,
}
@vertex fn vs_combat_avatar(in: VsIn) -> CombatAvatarOut {
    var rec = records[in.instance];
    // Direct palette skinning is independent of the world's culling and its
    // prepared skin products (which are allowed to omit hidden preview copies).
    rec.identity.z = 0u;
    let model = combat_preview.to_stage * placed_model(rec, in, combat_preview.origin.xyz, false);
    let morph = lip_delta(rec, in);
    let p = model * vec4<f32>(in.pos + morph[0], 1.0);
    var clip = combat_preview.vp * p;
    let rank = (rec.flags.w >> LAYER_RANK_SHIFT) & LAYER_RANK_MAX;
    clip.z *= 1.0 + f32(rank) * LAYER_DEPTH_STEP;
    let n = cofactor(model) * vertex_normal(rec, in, morph[1]);
    return CombatAvatarOut(clip, p.xyz, n, face_st(in, rec), in.instance);
}

fn combat_alpha(rec: DrawRecord, sampled: f32) -> f32 {
    return select(sampled, 1.0, (rec.flags.x & FLAG_EMISSIVE_MASK) != 0u) * rec.base_color.a;
}
fn combat_light(n: vec3<f32>, at: vec3<f32>) -> f32 {
    let v = normalize(combat_preview.eye.xyz - at);
    let side = normalize(cross(vec3<f32>(0.0, 0.0, 1.0), v));
    let key = normalize(v + vec3<f32>(0.0, 0.0, 0.8) - side * 0.5);
    return 0.44 + 0.65 * max(dot(n, key), 0.0) + 0.14 * max(dot(n, -v), 0.0);
}
@fragment fn fs_combat_avatar(in: CombatAvatarOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let rec = records[in.record];
    let uv = te_uv(in.uv, rec);
    let tex = sample_tex_unbiased(rec.tex.x, uv);
    let alpha = combat_alpha(rec, tex.a);
    let flags = rec.flags.x;
    let linear = select(srgb_to_linear(tex.rgb * rec.base_color.rgb), srgb_to_linear(tex.rgb) * rec.base_color.rgb, (flags & FLAG_PBR) != 0u);
    let n = normalize(in.normal) * select(-1.0, 1.0, front);
    let light = select(combat_light(n, in.at), 1.0, (flags & FLAG_FULLBRIGHT) != 0u);
    let emissive_uv = select(uv, pbr_uv(in.uv, rec.spec_color, rec.legacy.z), (flags & FLAG_PBR) != 0u);
    let emissive = rec.emissive.rgb * srgb_to_linear(sample_tex_unbiased(rec.tex.w, emissive_uv).rgb);
    if (!front && (flags & FLAG_DOUBLE_SIDED) == 0u && (flags & FLAG_ALPHA_BLEND) == 0u) { discard; }
    if ((flags & FLAG_ALPHA_MASK) != 0u && alpha < rec.params.w) { discard; }
    return vec4<f32>(ll_linear_to_srgb(clamp(linear * light + emissive, vec3<f32>(0.0), vec3<f32>(1.0))), select(1.0, alpha, (flags & FLAG_ALPHA_BLEND) != 0u));
}
@fragment fn fs_combat_avatar_mask(in: CombatAvatarOut, @builtin(front_facing) front: bool) -> @location(0) u32 {
    let rec = records[in.record];
    let a = combat_alpha(rec, sample_tex_unbiased(rec.tex.x, te_uv(in.uv, rec)).a);
    let f = rec.flags.x;
    if (!front && (f & FLAG_DOUBLE_SIDED) == 0u && (f & FLAG_ALPHA_BLEND) == 0u) { discard; }
    if ((f & FLAG_ALPHA_MASK) != 0u && a < rec.params.w) { discard; }
    if ((f & FLAG_ALPHA_BLEND) != 0u && a < 0.4) { discard; }
    return 1u;
}
struct CombatSurface {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec3<f32>,
}
fn combat_quad(i: u32) -> vec2<f32> {
    return array<vec2<f32>,6>(vec2(0.0,0.0),vec2(1.0,0.0),vec2(1.0,1.0),vec2(0.0,0.0),vec2(1.0,1.0),vec2(0.0,1.0))[i];
}
@vertex fn vs_combat_floor(@builtin(vertex_index) i: u32) -> CombatSurface {
    let uv = combat_quad(i);
    let p = vec3((uv * 2.0 - 1.0) * 35.0, combat_preview.floor.x);
    return CombatSurface(combat_preview.vp * vec4(p, 1.0), p, uv, vec3(0.0,0.0,1.0));
}
@fragment fn fs_combat_floor(in: CombatSurface) -> @location(0) vec4<f32> {
    let uv = (in.at.xy + vec2(combat_preview.floor.y, 0.0)) * 2.0;
    let cell = abs(fract(uv - 0.5) - 0.5) / max(fwidth(uv), vec2(0.0001));
    let grid = 1.0 - smoothstep(0.0, 1.1, min(cell.x, cell.y));
    let fade = 1.0 - smoothstep(3.0, 12.0, length(in.at.xy));
    let base = combat_preview.background.rgb;
    return vec4(mix(base, base * 0.72 + vec3(0.05 + grid * 0.13), fade), 1.0);
}
@vertex fn vs_combat_wall(@builtin(vertex_index) i: u32) -> CombatSurface {
    let face = i / 6u;
    let axis = face / 2u;
    let side = face % 2u;
    let a = (axis + 1u) % 3u;
    let b = (axis + 2u) % 3u;
    let uv = combat_quad(i % 6u);
    let lo = combat_preview.wall_min.xyz;
    let hi = combat_preview.wall_max.xyz;
    var p = lo;
    p[axis] = select(lo[axis], hi[axis], side != 0u);
    p[a] = mix(lo[a], hi[a], uv.x);
    p[b] = mix(lo[b], hi[b], uv.y);
    var n = vec3(0.0);
    n[axis] = select(-1.0, 1.0, side != 0u);
    return CombatSurface(combat_preview.vp * vec4(p, 1.0), p, uv, n);
}
@fragment fn fs_combat_wall(in: CombatSurface) -> @location(0) vec4<f32> {
    let tex = sample_tex_unbiased(combat_preview.options.x, vec2(in.uv.x, 1.0-in.uv.y));
    let base = select(vec3(0.56, 0.36, 0.18), tex.rgb, combat_preview.options.y != 0u);
    return vec4(ll_linear_to_srgb(srgb_to_linear(base) * combat_light(in.normal, in.at)), 1.0);
}
@fragment fn fs_combat_wall_mask() -> @location(0) u32 { return 2u; }
