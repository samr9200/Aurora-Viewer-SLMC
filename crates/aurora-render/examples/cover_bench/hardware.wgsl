@group(0) @binding(5) var scene: acceleration_structure;
@compute @workgroup_size(64)
fn hardware(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= params.side * params.side { return; }
    let p = point(i);
    var rq: ray_query;
    rayQueryInitialize(&rq, scene, RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, 255u, 0.0, 100.0, vec3<f32>(p, 0.0), vec3<f32>(0.0, 0.0, 1.0)));
    var sum = vec2<i32>(0);
    while rayQueryProceed(&rq) {
        let hit = rayQueryGetCandidateIntersection(&rq);
        if hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            let tri = triangles[hit.primitive_index];
            let sign = cross2(tri.b.xy - tri.a.xy, tri.c.xy - tri.a.xy);
            let depth = i32(round(hit.t * 1000.0));
            if sign > 0.0 {
                sum.y += depth;
            } else {
                sum.x += mark(i, u32(tri.a.w));
                sum.y -= depth;
            }
        }
    }
    save(i, sum.x, sum.y);
}
