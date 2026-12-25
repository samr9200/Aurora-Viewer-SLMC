// Reduce exactly the visible silhouette's pixel bounds on the GPU. The
// production HUD reads the same inverse-min/max format as cover_hud_prepare.
struct Bounds { lo_x: atomic<u32>, lo_y: atomic<u32>, hi_x: atomic<u32>, hi_y: atomic<u32> }
@group(0) @binding(0) var avatar_ids: texture_2d<u32>;
@group(0) @binding(1) var<storage, read_write> bounds: Bounds;
@compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) at: vec3<u32>) {
    if any(at.xy >= textureDimensions(avatar_ids)) || textureLoad(avatar_ids, vec2<i32>(at.xy), 0).r == 0u { return; }
    atomicMax(&bounds.lo_x, 0xffffffffu - at.x);
    atomicMax(&bounds.lo_y, 0xffffffffu - at.y);
    atomicMax(&bounds.hi_x, at.x + 1u);
    atomicMax(&bounds.hi_y, at.y + 1u);
}
