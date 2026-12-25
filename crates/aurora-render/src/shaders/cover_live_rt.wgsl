@group(0) @binding(9) var cover_static: acceleration_structure;
@group(0) @binding(10) var cover_dynamic: acceleration_structure;
@compute @workgroup_size(64)
fn trace_cover(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= sample_count() { return; }
    let sample_ray = cover_ray_data.rays[i];
    if sample_ray.info.x != 1u { return; }
    let ray = RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, SOLID, 0.001, sample_ray.direction_limit.w,
        cover.camera.xyz, sample_ray.direction_limit.xyz);
    var rq: ray_query;
    // Do not confirm the candidate: visit all intersected surfaces.
    rayQueryInitialize(&rq, cover_static, ray);
    while rayQueryProceed(&rq) {
        let candidate = rayQueryGetCandidateIntersection(&rq);
        if candidate.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            let hit = hit_of(false,candidate.instance_custom_data,candidate.geometry_index,candidate.primitive_index);
            if eligible(hit.record) && !needs_raster_supplement(hit.record) {
                let tri=triangle_at(hit.record,hit.primitive);
                // Canonicalize the depth with the same triangle intersection
                // used by the raster path where possible.
                let t=exact_intersection(sample_ray,tri);
                cover_hit(i,hit.record,tri,select(candidate.t,t,t>0.0));
            }
        }
    }
    if cover.options.y != 0u {
        rayQueryInitialize(&rq, cover_dynamic, ray);
        while rayQueryProceed(&rq) {
            let candidate = rayQueryGetCandidateIntersection(&rq);
            if candidate.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
                let hit = hit_of(true,candidate.instance_custom_data,candidate.geometry_index,candidate.primitive_index);
                if eligible(hit.record) && !needs_raster_supplement(hit.record) {
                    let tri=triangle_at(hit.record,hit.primitive);
                // Canonicalize the depth with the same triangle intersection
                // used by the raster path where possible.
                let t=exact_intersection(sample_ray,tri);
                cover_hit(i,hit.record,tri,select(candidate.t,t,t>0.0));
                }
            }
        }
    }
}
