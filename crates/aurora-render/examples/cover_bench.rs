//! Isolated GPU cover-query microbenchmark. The closed prism fixtures have
//! known geometry; samples use parallel rays on a small orthographic grid.
use std::{collections::HashMap, time::Instant};

use aurora_mesh::vertex::Vertex;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Bounds {
    lo: [f32; 4],
    hi: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Node {
    bounds: Bounds,
    meta: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Triangle {
    positions: [[f32; 4]; 3],
}

struct Fixture {
    bounds: Bounds,
    footprint: Vec<[f32; 2]>,
    triangles: Vec<Triangle>,
    intervals: Vec<(f32, f32)>,
}

fn triangle(a: [f32; 2], b: [f32; 2], c: [f32; 2], z: [f32; 3]) -> Triangle {
    Triangle {
        positions: [[a[0], a[1], z[0], 0.0], [b[0], b[1], z[1], 0.0], [c[0], c[1], z[2], 0.0]],
    }
}

fn fixtures(count: usize) -> Vec<Fixture> {
    let mut state = 123456789u32;
    let mut random = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    (0..count)
        .map(|i| {
            let x = random() * 1.9 - 0.95;
            let y = random() * 1.9 - 0.95;
            let w = 0.04 + random() * 0.22;
            let h = 0.04 + random() * 0.22;
            let z = 1.0 + random() * 80.0;
            let thickness = 0.1 + random() * 3.0;
            let mut footprint = vec![[x, y], [x + w, y], [x + w, y + h]];
            if i % 2 == 0 {
                footprint.push([x, y + h]);
            }
            // Some objects have disconnected components along the same ray.
            // They must count once, while empty space contributes no thickness.
            let mut intervals = vec![(z, z + thickness)];
            if i % 4 == 0 {
                intervals.push((z + thickness + 0.5, z + 2.0 * thickness + 0.5));
            }
            let mut tris = Vec::new();
            for &(z, end) in &intervals {
                for j in 1..footprint.len() - 1 {
                    tris.push(triangle(footprint[0], footprint[j + 1], footprint[j], [z; 3]));
                    tris.push(triangle(footprint[0], footprint[j], footprint[j + 1], [end; 3]));
                }
                for j in 0..footprint.len() {
                    let a = footprint[j];
                    let b = footprint[(j + 1) % footprint.len()];
                    tris.push(triangle(a, b, b, [z, z, end]));
                    tris.push(triangle(a, b, a, [z, end, end]));
                }
            }
            for tri in &mut tris {
                tri.positions[0][3] = i as f32;
            }
            Fixture {
                bounds: Bounds {
                    lo: [x, y, z, 0.0],
                    hi: [x + w, y + h, intervals.last().unwrap().1, 0.0],
                },
                footprint,
                triangles: tris,
                intervals,
            }
        })
        .collect()
}

fn build_tree(fixtures: &mut [Fixture], nodes: &mut Vec<Node>, triangles: &mut Vec<Triangle>, objects: &mut Vec<Bounds>) -> u32 {
    let mut lo = [f32::INFINITY; 4];
    let mut hi = [f32::NEG_INFINITY; 4];
    for object in fixtures.iter() {
        for axis in 0..3 {
            lo[axis] = lo[axis].min(object.bounds.lo[axis]);
            hi[axis] = hi[axis].max(object.bounds.hi[axis]);
        }
    }
    lo[3] = 0.0;
    hi[3] = 0.0;
    let index = nodes.len();
    nodes.push(Node {
        bounds: Bounds { lo, hi },
        meta: [0; 4],
    });
    if fixtures.len() <= 4 {
        let first = triangles.len();
        let first_object = objects.len();
        for object in fixtures.iter() {
            triangles.extend_from_slice(&object.triangles);
            objects.push(object.bounds);
        }
        nodes[index].meta = [
            first as u32,
            (triangles.len() - first) as u32,
            first_object as u32,
            fixtures.len() as u32,
        ];
    } else {
        // These queries are parallel to Z, so partition the screen plane.
        let axis = usize::from(hi[1] - lo[1] > hi[0] - lo[0]);
        fixtures.sort_unstable_by(|a, b| (a.bounds.lo[axis] + a.bounds.hi[axis]).total_cmp(&(b.bounds.lo[axis] + b.bounds.hi[axis])));
        let middle = fixtures.len() / 2;
        let (left, right) = fixtures.split_at_mut(middle);
        let l = build_tree(left, nodes, triangles, objects);
        let r = build_tree(right, nodes, triangles, objects);
        nodes[index].meta = [l, 0, r, 0];
    }
    index as u32
}

fn reference(fixtures: &[Fixture], side: u32) -> Vec<[i32; 2]> {
    (0..side * side)
        .map(|i| {
            let x = (i % side) as f32 + 0.5;
            let y = (i / side) as f32 + 0.5;
            let p = [x * 2.0 / side as f32 - 1.0, y * 2.0 / side as f32 - 1.0];
            let mut result = [0, 0];
            for f in fixtures {
                if (0..f.footprint.len()).all(|j| {
                    let a = f.footprint[j];
                    let b = f.footprint[(j + 1) % f.footprint.len()];
                    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= 0.0
                }) {
                    result[0] += 1;
                    result[1] += f
                        .intervals
                        .iter()
                        .map(|&(lo, hi)| (hi * 1000.0).round() as i32 - (lo * 1000.0).round() as i32)
                        .sum::<i32>();
                }
            }
            result
        })
        .collect()
}

// The indexed variant uploads the same fixture as Aurora's 24-byte
// vertices and u16 indices, with a primitive-to-object identity table.
struct IndexedMesh {
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
    objects: Vec<u32>,
}

fn indexed_mesh(triangles: &[Triangle]) -> IndexedMesh {
    let mut mesh = IndexedMesh {
        vertices: Vec::new(),
        indices: Vec::new(),
        objects: Vec::new(),
    };
    let mut slots = HashMap::new();
    for tri in triangles {
        mesh.objects.push(tri.positions[0][3] as u32);
        for p in tri.positions {
            let position = [p[0], p[1], p[2]];
            let slot = *slots.entry(position.map(f32::to_bits)).or_insert_with(|| {
                let slot = u16::try_from(mesh.vertices.len()).expect("fixture must fit the u16 geometry arena");
                mesh.vertices.push(Vertex {
                    pos: position,
                    ..Default::default()
                });
                slot
            });
            mesh.indices.push(slot);
        }
    }
    mesh
}

fn buffer<T: Pod>(device: &wgpu::Device, data: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cover benchmark"),
        contents: bytemuck::cast_slice(data),
        usage,
    })
}

fn read<T: Pod>(device: &wgpu::Device, buffer: &wgpu::Buffer) -> Vec<T> {
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("benchmark readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("benchmark completion");
    let data = buffer.get_mapped_range(..).expect("mapped benchmark buffer");
    let result = bytemuck::cast_slice(&data).to_vec();
    drop(data);
    buffer.unmap();
    result
}

struct RayScene {
    _vertices: wgpu::Buffer,
    _blas: wgpu::Blas,
    tlas: wgpu::Tlas,
}

fn build_rt(device: &wgpu::Device, queue: &wgpu::Queue, triangles: &[Triangle]) -> RayScene {
    let vertices: Vec<[f32; 3]> = triangles.iter().flat_map(|t| t.positions.map(|p| [p[0], p[1], p[2]])).collect();
    let vertex_buffer = buffer(device, &vertices, wgpu::BufferUsages::BLAS_INPUT);
    let size = wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: vertices.len() as u32,
        index_format: None,
        index_count: None,
        flags: wgpu::AccelerationStructureGeometryFlags::NO_DUPLICATE_ANY_HIT_INVOCATION,
    };
    let flags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE;
    let update_mode = wgpu::AccelerationStructureUpdateMode::Build;
    let blas = device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("cover BLAS"),
            flags,
            update_mode,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    );
    let mut tlas = device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("cover TLAS"),
        max_instances: 1,
        flags,
        update_mode,
    });
    tlas[0] = Some(
        wgpu::TlasInstance::new(&blas, [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0], 0, 255)
            .with_flags(wgpu::TlasInstanceFlags::TRIANGLE_FACING_CULL_DISABLE),
    );
    let entry = wgpu::BlasBuildEntry {
        blas: &blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
            size: &size,
            vertex_buffer: &vertex_buffer,
            first_vertex: 0,
            vertex_stride: 12,
            index_buffer: None,
            first_index: None,
            transform_buffer: None,
            transform_buffer_offset: None,
        }]),
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.build_acceleration_structures([&entry], [&tlas]);
    queue.submit([encoder.finish()]);
    device.poll(wgpu::PollType::wait_indefinitely()).expect("RT build");
    RayScene {
        _vertices: vertex_buffer,
        _blas: blas,
        tlas,
    }
}

struct Harness<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    params: wgpu::Buffer,
    bounds: wgpu::Buffer,
    nodes: wgpu::Buffer,
    triangles: wgpu::Buffer,
    output: wgpu::Buffer,
    output_read: wgpu::Buffer,
    seen: wgpu::Buffer,
    arena_vertices: wgpu::Buffer,
    arena_indices: wgpu::Buffer,
    triangle_objects: wgpu::Buffer,
    color: wgpu::TextureView,
    color_dense: wgpu::TextureView,
    object_count: u32,
    side: u32,
    vertex_count: u32,
    timestamps: bool,
    encoder_timestamps: bool,
}
enum Pass {
    Compute(wgpu::ComputePipeline, wgpu::BindGroup, bool),
    Raster(wgpu::RenderPipeline, wgpu::BindGroup, u32, bool),
}

impl Harness<'_> {
    fn binding(&self, index: u32) -> wgpu::BindGroupEntry<'_> {
        let buffer = match index {
            0 => &self.params,
            1 => &self.bounds,
            2 => &self.nodes,
            3 => &self.triangles,
            4 => &self.output,
            6 => &self.seen,
            7 => &self.arena_vertices,
            8 => &self.arena_indices,
            9 => &self.triangle_objects,
            _ => unreachable!(),
        };
        wgpu::BindGroupEntry {
            binding: index,
            resource: buffer.as_entire_binding(),
        }
    }

    fn compute(&self, shader: &wgpu::ShaderModule, name: &str, bindings: &[u32], rt: Option<&RayScene>) -> Pass {
        let pipeline = self.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(name),
            layout: None,
            module: shader,
            entry_point: Some(name),
            compilation_options: Default::default(),
            cache: None,
        });
        let mut entries: Vec<_> = bindings.iter().map(|&i| self.binding(i)).collect();
        if let Some(rt) = rt {
            entries.push(wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::AccelerationStructure(&rt.tlas),
            });
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(name),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Pass::Compute(pipeline, group, bindings.contains(&6))
    }

    fn raster(&self, shader: &wgpu::ShaderModule, stride: u32, exact: bool, indexed: bool) -> Pass {
        let pipeline = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sparse raster"),
            layout: None,
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(if indexed {
                    "vs_raster_indexed"
                } else if exact {
                    "vs_raster_exact"
                } else {
                    "vs_raster"
                }),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(if indexed {
                    "fs_raster_indexed"
                } else if exact {
                    "fs_raster_exact"
                } else {
                    "fs_raster"
                }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bindings: &[u32] = if indexed { &[0, 4, 6, 7, 8, 9] } else { &[0, 3, 4, 6] };
        let entries: Vec<_> = bindings.iter().map(|&i| self.binding(i)).collect();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("raster"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Pass::Raster(pipeline, group, stride, exact)
    }

    fn encode(&self, encoder: &mut wgpu::CommandEncoder, pass: &Pass, query: Option<(&wgpu::QuerySet, u32)>) {
        if self.encoder_timestamps
            && let Some((set, index)) = query
        {
            encoder.write_timestamp(set, index);
        }
        let pass_query = if self.encoder_timestamps { None } else { query };
        match pass {
            Pass::Compute(pipeline, group, dedup) => {
                if *dedup {
                    encoder.clear_buffer(&self.seen, 0, None);
                }
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: None,
                    timestamp_writes: pass_query.map(|(query_set, i)| wgpu::ComputePassTimestampWrites {
                        query_set,
                        beginning_of_pass_write_index: Some(i),
                        end_of_pass_write_index: Some(i + 1),
                    }),
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups((self.side * self.side).div_ceil(64), 1, 1);
            }
            Pass::Raster(pipeline, group, stride, exact) => {
                encoder.clear_buffer(&self.output, 0, None);
                encoder.clear_buffer(&self.seen, 0, None);
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: if *stride == 1 { &self.color } else { &self.color_dense },
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Discard,
                        },
                    })],
                    timestamp_writes: pass_query.map(|(query_set, i)| wgpu::RenderPassTimestampWrites {
                        query_set,
                        beginning_of_pass_write_index: Some(i),
                        end_of_pass_write_index: Some(i + 1),
                    }),
                    ..Default::default()
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..self.vertex_count * if *exact { 2 } else { 1 }, 0..1);
            }
        }
        if self.encoder_timestamps
            && let Some((set, index)) = query
        {
            encoder.write_timestamp(set, index + 1);
        }
    }

    fn measure(&self, pass: &Pass, name: &str, expected: &[[i32; 2]], repeats: u32) {
        let stride = match pass {
            Pass::Raster(_, _, stride, _) => *stride,
            Pass::Compute(..) => 1,
        };
        self.queue
            .write_buffer(&self.params, 0, bytemuck::cast_slice(&[self.side, self.object_count, stride, 0]));
        let mut warm = self.device.create_command_encoder(&Default::default());
        self.encode(&mut warm, pass, None);
        self.queue.submit([warm.finish()]);
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("warmup");
        let query = self.timestamps.then(|| {
            self.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("cover timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: repeats * 2,
            })
        });
        let query_bytes = u64::from(repeats) * 16;
        let resolve = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: query_bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let query_read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: query_bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let started = Instant::now();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        for i in 0..repeats {
            self.encode(&mut encoder, pass, query.as_ref().map(|q| (q, i * 2)));
        }
        if let Some(q) = &query {
            encoder.resolve_query_set(q, 0..repeats * 2, &resolve, 0);
            encoder.copy_buffer_to_buffer(&resolve, 0, &query_read, 0, query_bytes);
        }
        encoder.copy_buffer_to_buffer(&self.output, 0, &self.output_read, 0, self.output.size());
        self.queue.submit([encoder.finish()]);
        let cpu_ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(repeats);
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("measurement");
        let wall_ms = started.elapsed().as_secs_f64() * 1000.0 / f64::from(repeats);
        let values: Vec<[i32; 2]> = read(self.device, &self.output_read);
        assert_eq!(values.len(), expected.len(), "benchmark result count");
        let wrong = values.iter().zip(expected).filter(|(a, b)| a[0] != b[0]).count();
        let mae = values
            .iter()
            .zip(expected)
            .map(|(a, b)| f64::from((a[1] - b[1]).abs()))
            .sum::<f64>()
            / expected.len() as f64;
        let gpu_ms = if query.is_some() {
            let times: Vec<u64> = read(self.device, &query_read);
            let period = f64::from(self.queue.get_timestamp_period());
            let mut durations: Vec<f64> = times
                .as_chunks::<2>()
                .0
                .iter()
                .map(|t| t[1].saturating_sub(t[0]) as f64 * period / 1e6)
                .collect();
            durations.sort_by(f64::total_cmp);
            format!(
                "{:.4},{:.4}",
                durations[durations.len() / 2],
                durations[(durations.len() * 95 / 100).min(durations.len() - 1)]
            )
        } else {
            "NA,NA".to_owned()
        };
        println!("{name},{gpu_ms},{cpu_ms:.4},{wall_ms:.4},{wrong},{mae:.3}");
        // For closed, consistently wound fixtures, exact triangle methods
        // must count every distinct object and remain within quantization
        // tolerance even when several intervals belong to one object.
        if matches!(name, "raster_exact" | "raster_indexed" | "software_bvh" | "hardware_rt") {
            assert_eq!(wrong, 0, "{name}: distinct object count mismatch");
            assert!(
                values.iter().zip(expected).all(|(a, b)| (a[1] - b[1]).abs() <= (2 * b[0]).max(2)),
                "{name}: thickness outside millimetre quantization tolerance"
            );
        }
    }
}

fn validate_shader(name: &str, source: &str) {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(source)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .unwrap_or_else(|error| panic!("{name}: {}", error.emit_to_string(source)));
}

fn live_sources() -> (String, String) {
    let shared = include_str!("../src/shaders/cover_live_shared.wgsl");
    let raster = include_str!("../src/shaders/cover_live_raster.wgsl");
    let hud = include_str!("../src/shaders/cover_hud_prepare.wgsl");
    let rt = include_str!("../src/shaders/cover_live_rt.wgsl");
    let common = include_str!("../src/shaders/rt_common.wgsl");
    let words = size_of::<aurora_render::gpu_cull::CullFace>() / 4;
    let records = size_of::<aurora_render::DrawRecord>() / 16;
    let vertices = size_of::<aurora_mesh::vertex::Vertex>() / 4;
    (
        format!(
            "const CULL_FACE_WORDS:u32={words}u;\nconst RECORD_VEC4S:u32={records}u;\nconst VERTEX_WORDS:u32={vertices}u;\n{shared}\n{raster}\n{hud}"
        ),
        format!(
            "enable wgpu_ray_query;\nenable wgpu_binding_array;\nconst SHADOW_CULL:u32=32u;\nconst EMITTER_SPHERE:bool=false;\nconst CULL_FACE_WORDS:u32={words}u;\n{common}\n{shared}\n{rt}"
        ),
    )
}

fn test_live_crossings(source: &str) {
    // Exercise the actual production-experiment resolver on the GPU with
    // independently specified intervals, including edge duplicates, open
    // faces, multiple objects, inside/outside transitions and overflow.
    const SIDE: usize = 4;
    const CAP: usize = 128;
    const ENTRY: u32 = 0x8000_0000;
    let enter = |object, t| [object, t | ENTRY];
    let exit = |object, t| [object, t];
    let mut overflow = Vec::new();
    for _ in 0..CAP / 2 {
        overflow.extend([enter(11, 1000), exit(11, 2000)]);
    }
    overflow.push(enter(12, 3500));
    let fixtures = [
        (vec![enter(1, 1000), exit(1, 2000)], [1, 1000, 2, 0]),
        (vec![exit(1, 2001), enter(1, 1001), exit(1, 2000), enter(1, 1000)], [1, 1000, 2, 0]),
        (vec![exit(2, 4000), enter(1, 1000), enter(2, 2000), exit(1, 5000)], [2, 6000, 4, 0]),
        (vec![enter(1, 1000), exit(1, 2000), enter(1, 3000), exit(1, 4000)], [1, 2000, 4, 0]),
        (vec![enter(1, 1000)], [1, 0, 1, 9]),
        (vec![exit(1, 1000)], [1, 0, 1, 9]),
        (vec![enter(1, 1000), exit(1, 1001)], [1, 0, 0, 5]),
        (vec![enter(1, 1000), enter(1, 2000), exit(1, 3000), exit(1, 4000)], [1, 3000, 4, 0]),
        (vec![enter(1, 1000), enter(1, 1002), exit(1, 1004)], [1, 4, 2, 0]),
        (overflow, [1, 1000, 2, 3]),
        (vec![enter(1, 1000), exit(1, 2000), enter(1, 3000)], [1, 1000, 3, 9]),
        (vec![enter(65535, 38000), exit(65535, 39123)], [1, 1123, 2, 0]),
        (vec![exit(2, 100), enter(1, 1000), exit(1, 1800)], [2, 800, 3, 9]),
        (vec![enter(1, 1000), exit(1, 2000), enter(1, 2000), exit(1, 3000)], [1, 2000, 2, 5]),
        (vec![enter(1, 1000), enter(2, 1000), exit(1, 2000), exit(2, 2000)], [2, 2000, 4, 0]),
        (vec![], [0, 0, 0, 0]),
    ];
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("GPU adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("live crossing fixture"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("resolve cover fixtures"),
        layout: None,
        module: &shader,
        entry_point: Some("resolve_cover"),
        compilation_options: Default::default(),
        cache: None,
    });
    let mut params = [0u32; 92];
    params[36] = SIDE as u32;
    let uniform = buffer(&device, &params, wgpu::BufferUsages::UNIFORM);
    let counts: Vec<u32> = fixtures.iter().map(|(hits, _)| hits.len() as u32).collect();
    let counts = buffer(&device, &counts, wgpu::BufferUsages::STORAGE);
    let mut crossings = vec![[0u32; 2]; SIDE * SIDE * CAP];
    for (i, (hits, _)) in fixtures.iter().enumerate() {
        let n = hits.len().min(CAP);
        crossings[i * CAP..i * CAP + n].copy_from_slice(&hits[..n]);
    }
    let crossings = buffer(&device, &crossings, wgpu::BufferUsages::STORAGE);
    let results = buffer(
        &device,
        &[[0u32; 5]; SIDE * SIDE],
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fixture readback"),
        size: results.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let ray_data = buffer(&device, &vec![0u32; 1028 + SIDE * SIDE * 8], wgpu::BufferUsages::STORAGE);
    let entries =
        [(0, &uniform), (2, &ray_data), (3, &counts), (4, &results), (13, &crossings)].map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("fixture inputs"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, results.size());
    queue.submit([encoder.finish()]);
    let got: Vec<[u32; 5]> = read(&device, &readback);
    for (i, ((hits, expected), result)) in fixtures.iter().zip(&got).enumerate() {
        assert_eq!(&result[..4], expected, "live crossing fixture {i}");
        let nearest_key = hits
            .iter()
            .take(CAP)
            .map(|hit| {
                let depth = ((hit[1] & !ENTRY) + 5) / 10;
                u32::MAX - ((depth << 16) | hit[0])
            })
            .max()
            .unwrap_or(0);
        assert_eq!(result[4], nearest_key, "nearest obstacle fixture {i}");
    }
    println!(
        "All {} live crossing fixtures passed on {}.",
        fixtures.len(),
        adapter.get_info().name
    );
}

fn test_live_sample_lists(source: &str) {
    // All 64 invocations contend for the same cell, with five ordinals per
    // avatar. Exercise the real list insertion, including a saturated buffer.
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).expect("GPU adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).expect("GPU device");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("overlapping avatar probes"),
        source: wgpu::ShaderSource::Wgsl(format!("{source}\n@compute @workgroup_size(64) fn test_lists(@builtin(global_invocation_id) id:vec3<u32>) {{ emit_list_probe(DirectProbe(vec4<f32>(0,0,1,12),vec2<u32>(0),17u,1u),id.x/5u,id.x%5u); }}").into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("overlapping avatar probes"),
        layout: None,
        module: &module,
        entry_point: Some("test_lists"),
        compilation_options: Default::default(),
        cache: None,
    });
    let depth = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("list fixture depth"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    for capacity in [64usize, 32] {
        let mut params = [0u32; 92];
        params[36] = 32;
        params[39] = capacity as u32;
        params[42] = 5;
        let uniform = buffer(&device, &params, wgpu::BufferUsages::UNIFORM);
        let rays = buffer(
            &device,
            &vec![0u32; 1028 + capacity * 8],
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let avatars = buffer(&device, &[0u32; 12], wgpu::BufferUsages::STORAGE);
        let occupied = buffer(&device, &[0u32; 32], wgpu::BufferUsages::STORAGE);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("list fixture readback"),
            size: rays.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("list fixture"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: rays.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&depth),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: avatars.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 16,
                    resource: occupied.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        }));
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&rays, 0, &readback, 0, rays.size());
        queue.submit([encoder.finish()]);
        let got: Vec<u32> = read(&device, &readback);
        assert_eq!(got[0], 64);
        let mut link = got[4 + 17];
        let mut visited = std::collections::HashSet::new();
        let mut identities = std::collections::HashSet::new();
        while link != 0 {
            let index = (link - 1) as usize;
            assert!(index < capacity && visited.insert(index));
            let at = 1028 + index * 8;
            assert_eq!(got[at + 4], 1);
            let packed = got[at + 5];
            assert_eq!(packed >> 16, 17);
            assert!(identities.insert((got[at + 7], packed & 7)));
            link = (packed >> 3) & 8191;
        }
        assert_eq!(visited.len(), capacity);
    }
    println!("Overlapping sample lists preserved 64/64 probes; saturated capacity retained 32/64 with an explicit attempted count.");
}

fn main() {
    let validate_live = std::env::args().any(|arg| arg == "--validate-live");
    let test_live = std::env::args().any(|arg| arg == "--test-live-crossings");
    if validate_live || test_live {
        let (raster, rt) = live_sources();
        validate_shader("live raster", &raster);
        validate_shader("live RT", &rt);
        validate_shader(
            "cover HUD",
            &format!(
                "{}\n{}",
                include_str!("../src/shaders/surface_grid.wgsl"),
                include_str!("../src/shaders/cover_hud.wgsl")
            ),
        );
        println!("Live raster and RT shader modules parsed and validated.");
        if test_live {
            test_live_crossings(&raster);
            test_live_sample_lists(&raster);
        }
        return;
    }
    let source = include_str!("cover_bench/cover.wgsl");
    let rt_source = format!("enable wgpu_ray_query;\n{source}\n{}", include_str!("cover_bench/hardware.wgsl"));
    validate_shader("cover fallback", source);
    validate_shader("cover hardware", &rt_source);
    if std::env::args().any(|arg| arg == "--validate-only") {
        println!("Both shader modules parsed and validated.");
        return;
    }
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .expect("GPU adapter");
    let info = adapter.get_info();
    let available = adapter.features();
    let rt_enabled = available.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) && !std::env::args().any(|a| a == "--no-rt");
    let timestamps = available.contains(wgpu::Features::TIMESTAMP_QUERY);
    let mut features = available & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let encoder_timestamps = timestamps && features.contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let mut limits = wgpu::Limits::default();
    if rt_enabled {
        features |= wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        limits = limits.using_minimum_supported_acceleration_structure_values();
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: features,
        required_limits: limits,
        // SAFETY: this local benchmark uses experimental ray queries only on a device that advertises them.
        experimental_features: if rt_enabled {
            unsafe { wgpu::ExperimentalFeatures::enabled() }
        } else {
            Default::default()
        },
        ..Default::default()
    }))
    .expect("GPU device");
    println!(
        "adapter={:?} {} ({}), timestamps={timestamps}, timestamps_include_clears={encoder_timestamps}, ray_query={rt_enabled}",
        info.backend, info.name, info.driver_info
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cover fallback"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let rt_shader = rt_enabled.then(|| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cover hardware"),
            source: wgpu::ShaderSource::Wgsl(rt_source.into()),
        })
    });
    let storage = wgpu::BufferUsages::STORAGE;
    for count in [64, 512, 4096] {
        let mut scene = fixtures(count);
        let mut objects = Vec::new();
        let mut nodes = Vec::new();
        let mut triangles = Vec::new();
        let start = Instant::now();
        build_tree(&mut scene, &mut nodes, &mut triangles, &mut objects);
        let cpu_build_ms = start.elapsed().as_secs_f64() * 1000.0;
        let indexed = indexed_mesh(&triangles);
        let rt_scene = rt_enabled.then(|| {
            let start = Instant::now();
            let rt = build_rt(&device, &queue, &triangles);
            println!("objects={count}, RT build wall ms={:.3}", start.elapsed().as_secs_f64() * 1000.0);
            rt
        });
        for side in [8u32, 16, 32] {
            let bytes = u64::from(side * side) * 8;
            let color = |stride| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some("cover raster"),
                        size: wgpu::Extent3d {
                            width: side * stride,
                            height: side * stride,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            let h = Harness {
                device: &device,
                queue: &queue,
                params: buffer(
                    &device,
                    &[side, count as u32, 1, 0],
                    wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                ),
                bounds: buffer(&device, &objects, storage),
                nodes: buffer(&device, &nodes, storage),
                triangles: buffer(&device, &triangles, storage),
                output: device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes,
                    usage: storage | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                output_read: device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                seen: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cover object bitsets"),
                    size: u64::from(side * side) * (count as u64).div_ceil(32) * 4,
                    usage: storage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                arena_vertices: buffer(&device, &indexed.vertices, storage),
                arena_indices: buffer(&device, &indexed.indices, storage),
                triangle_objects: buffer(&device, &indexed.objects, storage),
                color: color(1),
                color_dense: color(5),
                object_count: count as u32,
                side,
                vertex_count: triangles.len() as u32 * 3,
                timestamps,
                encoder_timestamps,
            };
            let expected = reference(&scene, side);
            println!(
                "objects={count},triangles={},samples={},bvh_build_cpu_ms={cpu_build_ms:.3},bounds_bytes={},bvh_bytes={},triangle_bytes={},dedup_bytes={},indexed_geometry_bytes={}",
                triangles.len(),
                side * side,
                h.bounds.size(),
                h.nodes.size(),
                h.triangles.size(),
                h.seen.size(),
                h.arena_vertices.size() + h.arena_indices.size() + h.triangle_objects.size()
            );
            println!(
                "approach,gpu_p50_ms,gpu_p95_ms,cpu_encode_submit_ms,batched_wall_ms,count_mismatch_samples,mean_abs_thickness_error_mm"
            );
            h.measure(&h.compute(&shader, "bounds", &[0, 1, 4], None), "bounds", &expected, 40);
            h.measure(&h.compute(&shader, "bounds_bvh", &[0, 1, 2, 4], None), "bounds_bvh", &expected, 40);
            h.measure(&h.raster(&shader, 1, false, false), "raster", &expected, 40);
            h.measure(&h.raster(&shader, 5, false, false), "raster_5x", &expected, 40);
            h.measure(&h.raster(&shader, 1, true, false), "raster_exact", &expected, 40);
            h.measure(&h.raster(&shader, 1, true, true), "raster_indexed", &expected, 40);
            h.measure(&h.compute(&shader, "bvh", &[0, 2, 3, 4, 6], None), "software_bvh", &expected, 40);
            if let (Some(shader), Some(rt)) = (&rt_shader, &rt_scene) {
                h.measure(
                    &h.compute(shader, "hardware", &[0, 3, 4, 6], Some(rt)),
                    "hardware_rt",
                    &expected,
                    40,
                );
            }
        }
    }
}
