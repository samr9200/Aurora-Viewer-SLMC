// Terrain chunks use the same 33 x 33 resident position grid as the scene
// mesh (32 one-metre cells, split southwest to northeast). Trace each
// occupied ray through its crossed cells instead of rasterizing all land.
struct TerrainChunk {
    sphere: vec4<f32>,
    draw: vec4<u32>,
}
struct TerrainSample {
    thickness: u32,
    nearest_key: u32,
}
@group(0) @binding(26) var<storage, read> terrain_chunks: array<TerrainChunk>;
@group(0) @binding(27) var<storage, read_write> terrain_samples: array<TerrainSample>;

const TERRAIN_CELLS: f32 = 32.0;
const TERRAIN_ID: u32 = 0xffffu;

fn terrain_slab(o:f32,d:f32,lo:f32,hi:f32)->vec2<f32> {
    // Half-open chunk ownership on a stationary axis, including seams.
    if abs(d)<1e-7 {
        return select(vec2<f32>(1.0,0.0),vec2<f32>(-1e6,1e6),o>=lo&&o<hi);
    }
    let a=(lo-o)/d;
    let b=(hi-o)/d;
    return vec2<f32>(min(a,b),max(a,b));
}

fn terrain_height(h:vec4<f32>,p:vec2<f32>)->f32 {
    let uv=clamp(p,vec2<f32>(0.0),vec2<f32>(1.0));
    let lower=h.x+(h.y-h.x)*uv.x+(h.w-h.y)*uv.y;
    let upper=h.x+(h.w-h.z)*uv.x+(h.z-h.x)*uv.y;
    return select(upper,lower,uv.y<=uv.x);
}

// Within one triangle the height difference is linear along a ray. Return
// the solid length and the first solid position, even for a ray underground.
fn terrain_interval(a:f32,b:f32,da:f32,db:f32)->vec2<f32> {
    if da<=0.0 && db<=0.0 { return vec2<f32>(0.0,1e6); }
    if da>=0.0 && db>=0.0 { return vec2<f32>(b-a,a); }
    let t=mix(a,b,clamp(da/(da-db),0.0,1.0));
    return select(vec2<f32>(b-t,t),vec2<f32>(t-a,a),da>0.0);
}

fn trace_terrain_chunk(chunk:TerrainChunk,ray:vec4<f32>)->vec3<f32> {
    let lo=chunk.sphere.xy-vec2<f32>(TERRAIN_CELLS*0.5);
    let hi=lo+vec2<f32>(TERRAIN_CELLS);
    let origin=cover.camera.xyz;
    let dx=terrain_slab(origin.x,ray.x,lo.x,hi.x);
    let dy=terrain_slab(origin.y,ray.y,lo.y,hi.y);
    var t=max(0.0,max(dx.x,dy.x));
    let end=min(ray.w,min(dx.y,dy.y));
    if end<=t { return vec3<f32>(0.0,1e6,0.0); }
    let za=origin.z+ray.z*t;
    let zb=origin.z+ray.z*end;
    // Recover the vertical extent from the chunk's 32 x 32 m bounding
    // sphere. A small rounding margin protects near-flat patches.
    let half=TERRAIN_CELLS*0.5;
    let vertical_radius=sqrt(max(0.0,chunk.sphere.w*chunk.sphere.w-2.0*half*half))+0.02;
    let min_height=chunk.sphere.z-vertical_radius;
    let max_height=chunk.sphere.z+vertical_radius;
    if min(za,zb)>=max_height { return vec3<f32>(0.0,1e6,0.0); }
    // Already deep enough to reach the full fade threshold, even using
    // the lowest possible height. Avoid walking cells for those rays.
    if max(za,zb)<min_height && min_height-min(za,zb)>=max(0.1,cover.settings.y) {
        return vec3<f32>(end-t,t,min_height-min(za,zb));
    }
    let base=chunk.draw.z;
    if base>=arrayLength(&vertices)/VERTEX_WORDS || arrayLength(&vertices)/VERTEX_WORDS-base<1089u {
        return vec3<f32>(0.0,1e6,0.0);
    }
    let offset=record_model(chunk.draw.w)[3].z;
    let p=clamp(origin.xy+ray.xy*t-lo,vec2<f32>(0.0),vec2<f32>(TERRAIN_CELLS));
    let rounded=select(floor(p),ceil(p)-1.0,ray.xy<vec2<f32>(0.0));
    var cell=vec2<i32>(clamp(rounded,vec2<f32>(0.0),vec2<f32>(TERRAIN_CELLS-1.0)));
    let step=vec2<i32>(select(vec2<f32>(-1.0),vec2<f32>(1.0),ray.xy>=vec2<f32>(0.0)));
    var solid=0.0;
    var first=1e6;
    var penetration=0.0;
    // A straight ray crosses at most 64 cell boundaries in this chunk.
    for(var i=0u;i<65u;i++) {
        if t>=end || any(cell<vec2<i32>(0)) || any(cell>=vec2<i32>(32)) { break; }
        let cell_origin=lo+vec2<f32>(cell);
        let boundary=cell_origin+select(vec2<f32>(0.0),vec2<f32>(1.0),ray.xy>=vec2<f32>(0.0));
        var tx=1e6;
        var ty=1e6;
        if abs(ray.x)>=1e-7 { tx=(boundary.x-origin.x)/ray.x; }
        if abs(ray.y)>=1e-7 { ty=(boundary.y-origin.y)/ray.y; }
        let next=max(t,min(end,min(tx,ty)));
        if next>t {
            let at=base+u32(cell.y)*33u+u32(cell.x);
            let h=vec4<f32>(vertex_pos(at).z,vertex_pos(at+1u).z,vertex_pos(at+33u).z,vertex_pos(at+34u).z)+offset;
            let pa=origin+ray.xyz*t;
            let pb=origin+ray.xyz*next;
            let a=pa.xy-cell_origin;
            let b=pb.xy-cell_origin;
            let da=terrain_height(h,a)-pa.z;
            let db=terrain_height(h,b)-pb.z;
            penetration=max(penetration,max(da,db));
            let diagonal_a=a.x-a.y;
            let diagonal_b=b.x-b.y;
            var hit=terrain_interval(t,next,da,db);
            if diagonal_a*diagonal_b<0.0 {
                let u=diagonal_a/(diagonal_a-diagonal_b);
                let middle=mix(t,next,u);
                let pm=origin+ray.xyz*middle;
                let dm=terrain_height(h,pm.xy-cell_origin)-pm.z;
                penetration=max(penetration,dm);
                let first_part=terrain_interval(t,middle,da,dm);
                let second_part=terrain_interval(middle,next,dm,db);
                hit=vec2<f32>(first_part.x+second_part.x,min(first_part.y,second_part.y));
            }
            solid+=hit.x;
            first=min(first,hit.y);
        }
        t=next;
        if tx<=ty { cell.x+=step.x; }
        if ty<=tx { cell.y+=step.y; }
    }
    return vec3<f32>(solid,first,penetration);
}

@compute @workgroup_size(64)
fn measure_terrain(@builtin(global_invocation_id) gid:vec3<u32>) {
    let i=gid.x;
    if i>=sample_count() { return; }
    let ray=cover_ray_data.rays[i];
    var solid=0.0;
    var first=1e6;
    var penetration=0.0;
    if ray.info.x==1u {
        for(var j=0u;j<cover.hud.w;j++) {
            let hit=trace_terrain_chunk(terrain_chunks[j],ray.direction_limit);
            solid+=hit.x;
            first=min(first,hit.y);
            penetration=max(penetration,hit.z);
        }
    }
    // Terrain is an open heightfield; a grazing ray can travel many
    // metres just beneath its surface. Use the maximum vertical depth
    // below the land, bounded by the actual solid ray length, as the
    // land's contribution to the shared cover fade.
    let mm=u32(round(min(solid,penetration)*1000.0));
    var key=0u;
    if mm>0u {
        key=0xffffffffu-((min(u32(round(first*100.0)),65534u)<<16u)|TERRAIN_ID);
    }
    terrain_samples[i]=TerrainSample(mm,key);
}
