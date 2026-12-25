// Surface-conforming grid shared by the rez hologram and cover visualization.
// The caller evaluates world-position derivatives before divergent flow.
fn surface_grid_lines(p: vec3<f32>, n: vec3<f32>, step: f32, position_width: vec3<f32>) -> f32 {
    let fw = max(position_width / step, vec3<f32>(1e-5));
    let q = abs(fract(p / step - 0.5) - 0.5);
    let l = vec3<f32>(1.0) - smoothstep(fw * 0.5, fw * 1.5, q);
    let along = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.75), vec3<f32>(0.95), abs(n));
    let dense = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.12), vec3<f32>(0.35), fw);
    let w = l * along * dense;
    return max(w.x, max(w.y, w.z));
}

fn surface_grid_scan(z: f32, step: f32, position_width: f32) -> f32 {
    let fw = max(position_width / step, 1e-5);
    let q = abs(fract(z / step - 0.5) - 0.5);
    return (1.0 - smoothstep(fw * 0.5, fw * 1.5, q)) * (1.0 - smoothstep(0.12, 0.35, fw));
}
