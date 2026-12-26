//! GPU cover measurement for active targeting. Collision-exempt prims are
//! filtered independently of visible material alpha. The optional offline
//! experiment reads back results solely for profiling.
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::{
    gpu_cull::CullFace,
    packet::SceneGpu,
    types::{ActiveTargetColor, ActiveTargeting, DrawRecord, Vertex},
};

#[path = "cover_hud.rs"]
mod hud;
pub(crate) use hud::composite_pipeline;

const GRID_SIDE: u32 = 16;
const DIRECT_SIDE: u32 = 32;
const MAX_SAMPLES: u32 = 4096;
const RAY_HEADER_BYTES: u64 = 16 + (DIRECT_SIDE * DIRECT_SIDE) as u64 * 4;
const CROSSINGS: u64 = 128;
const AVATAR_HEADER_BYTES: u64 = 8;
const TRIANGLES: u32 = 1 << 20;
const MAX_OBJECTS: u32 = 65536;
const QUERY_BYTES: u64 = 96;
const RAYS_BYTES: u64 = MAX_SAMPLES as u64 * 32;
const RESULTS_BYTES: u64 = MAX_SAMPLES as u64 * size_of::<ResultSample>() as u64;
const AVATAR_OFFSET: u64 = QUERY_BYTES + 4;
const RAYS_OFFSET: u64 = AVATAR_OFFSET + AVATAR_HEADER_BYTES;
const RASTER_OFFSET: u64 = RAYS_OFFSET + RAYS_BYTES;
const RT_OFFSET: u64 = RASTER_OFFSET + RESULTS_BYTES;
const READ_BYTES: u64 = RT_OFFSET + RESULTS_BYTES;

pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("AURORA_DEMO").is_some() && std::env::var_os("AURORA_COVER_BENCH").is_some())
}

pub(crate) struct RayScene<'a> {
    pub static_level: &'a wgpu::Tlas,
    pub dynamic_level: Option<&'a wgpu::Tlas>,
    pub posed_records: &'a wgpu::Buffer,
    pub merged_records: &'a wgpu::Buffer,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct Params {
    pub(crate) vp: [[f32; 4]; 4],
    pub(crate) inverse_vp: [[f32; 4]; 4],
    pub(crate) camera: [f32; 4],
    pub(crate) sizes: [u32; 4],
    pub(crate) options: [u32; 4],
    pub(crate) display_vp: [[f32; 4]; 4],
    pub(crate) display_inverse_vp: [[f32; 4]; 4],
    pub(crate) display_camera: [f32; 4],
    pub(crate) settings: [f32; 4],
    pub(crate) avatar_color: [f32; 4],
    pub(crate) obstacle_color: [f32; 4],
    /// Show grid, smoothing alpha bits, frame number, terrain chunk count.
    pub(crate) hud: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ResultSample {
    count: u32,
    thickness: i32,
    crossings: u32,
    flags: u32,
    nearest_key: u32,
    visual_thickness: i32,
}

struct FrameInfo {
    frame: u64,
    has_rt: bool,
    has_hud: bool,
    records: u32,
    objects: u32,
    samples: u32,
    cpu_ms: f64,
}

pub(crate) struct Experiment {
    compact: wgpu::ComputePipeline,
    prepare: wgpu::ComputePipeline,
    reconcile: wgpu::ComputePipeline,
    refine: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    gather_supplement: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    raster: wgpu::RenderPipeline,
    trace: Option<wgpu::ComputePipeline>,
    uniform: wgpu::Buffer,
    rays: wgpu::Buffer,
    hit_counts: wgpu::Buffer,
    crossings: wgpu::Buffer,
    avatars: wgpu::Buffer,
    object_candidates: wgpu::Buffer,
    direct_keys: wgpu::Buffer,
    occupied: wgpu::Buffer,
    raster_results: wgpu::Buffer,
    trace_results: wgpu::Buffer,
    triangle_work: wgpu::Buffer,
    count: wgpu::Buffer,
    indirect: wgpu::Buffer,
    target: wgpu::TextureView,
    queries: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    pending: Option<FrameInfo>,
    period_ns: f32,
    mode: u32,
    side: u32,
    benchmark: bool,
    hud: Option<hud::Hud>,
    hud_ready: bool,
}

fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cover experiment"),
        size,
        usage,
        mapped_at_creation: false,
    })
}

fn pipeline(device: &wgpu::Device, shader: &wgpu::ShaderModule, name: &str) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(name),
        layout: None,
        module: shader,
        entry_point: Some(name),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn raster_source() -> String {
    format!(
        "const CULL_FACE_WORDS: u32 = {}u;\nconst RECORD_VEC4S: u32 = {}u;\nconst VERTEX_WORDS: u32 = {}u;\n{}\n{}\n{}\n{}",
        size_of::<CullFace>() / 4,
        size_of::<DrawRecord>() / 16,
        size_of::<Vertex>() / 4,
        include_str!("shaders/cover_live_shared.wgsl"),
        include_str!("shaders/cover_live_raster.wgsl"),
        include_str!("shaders/cover_terrain.wgsl"),
        include_str!("shaders/cover_hud_prepare.wgsl")
    )
}

fn rt_source() -> String {
    crate::rt_shadows::source(&[
        include_str!("shaders/cover_live_shared.wgsl"),
        include_str!("shaders/cover_live_rt.wgsl"),
    ])
}

impl Experiment {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, want_hud: bool) -> Option<Self> {
        if device.limits().max_storage_buffers_per_shader_stage < 7 {
            log::warn!("cover renderer: device lacks storage bindings");
            return None;
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cover raster experiment"),
            source: wgpu::ShaderSource::Wgsl(raster_source().into()),
        });
        let raster = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cover raster experiment"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_cover"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_cover"),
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
        let trace = (device.features().contains(crate::rt_shadows::FEATURES) && device.limits().max_storage_buffers_per_shader_stage >= 10)
            .then(|| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("cover query experiment"),
                    source: wgpu::ShaderSource::Wgsl(rt_source().into()),
                });
                pipeline(device, &module, "trace_cover")
            });
        // The old uniform grid remains an apples-to-apples control. Direct
        // mode uses a finer atlas whose selected pixels carry exact rays.
        let benchmark = enabled()
            && device
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS | wgpu::Features::TIMESTAMP_QUERY);
        let hud = want_hud.then(|| hud::Hud::new(device, &shader)).flatten();
        let mode = if hud.is_some() {
            5
        } else {
            match std::env::var("AURORA_COVER_BENCH").as_deref() {
                Ok("avatars") => 1,
                Ok("direct") => 2,
                Ok("direct-check") => 3,
                Ok("list") => 4,
                Ok("list-check") => 5,
                _ => 0,
            }
        };
        let side = if mode >= 2 { DIRECT_SIDE } else { GRID_SIDE };
        let target = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cover sample grid"),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let storage = wgpu::BufferUsages::STORAGE;
        let copy_in = wgpu::BufferUsages::COPY_DST;
        let copy_out = wgpu::BufferUsages::COPY_SRC;
        log::info!(
            "cover experiment: {}x{} sample grid, candidate capacity {}, ray query pipeline {}",
            side,
            side,
            TRIANGLES,
            trace.is_some()
        );
        Some(Self {
            compact: pipeline(device, &shader, "compact_avatars"),
            prepare: pipeline(device, &shader, "prepare_rays"),
            reconcile: pipeline(device, &shader, "resolve_cover"),
            refine: pipeline(device, &shader, "refine_objects"),
            gather: pipeline(device, &shader, "gather"),
            gather_supplement: pipeline(device, &shader, "gather_supplement"),
            finish: pipeline(device, &shader, "finish_gather"),
            raster,
            trace,
            uniform: buffer(device, size_of::<Params>() as u64, wgpu::BufferUsages::UNIFORM | copy_in),
            rays: buffer(device, RAY_HEADER_BYTES + RAYS_BYTES, storage | copy_in | copy_out),
            hit_counts: buffer(device, u64::from(MAX_SAMPLES) * 4, storage | copy_in),
            crossings: buffer(device, u64::from(MAX_SAMPLES) * CROSSINGS * 8, storage),
            avatars: buffer(device, 16 + u64::from(MAX_OBJECTS) * 32, storage | copy_in | copy_out),
            object_candidates: buffer(device, u64::from(MAX_OBJECTS) * 4, storage),
            direct_keys: buffer(device, u64::from(DIRECT_SIDE * DIRECT_SIDE) * 4, storage | copy_in),
            occupied: buffer(device, u64::from(DIRECT_SIDE) * 4, storage | copy_in),
            raster_results: buffer(device, RESULTS_BYTES, storage | copy_in | copy_out),
            trace_results: buffer(device, RESULTS_BYTES, storage | copy_in | copy_out),
            triangle_work: buffer(device, u64::from(TRIANGLES) * 8, storage),
            count: buffer(device, 4, storage | copy_in | copy_out),
            indirect: buffer(device, 16, storage | wgpu::BufferUsages::INDIRECT),
            target,
            queries: benchmark.then(|| {
                device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("cover timing"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 12,
                })
            }),
            resolve: buffer(device, QUERY_BYTES, wgpu::BufferUsages::QUERY_RESOLVE | copy_out),
            readback: buffer(
                device,
                crate::readback::readback_size(READ_BYTES),
                wgpu::BufferUsages::MAP_READ | copy_in,
            ),
            state: Arc::new(AtomicU8::new(0)),
            pending: None,
            period_ns: queue.get_timestamp_period(),
            mode,
            side,
            benchmark,
            hud,
            hud_ready: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn group0(
        &self,
        device: &wgpu::Device,
        layout: wgpu::BindGroupLayout,
        indices: &[u32],
        scene: &SceneGpu,
        depth: &wgpu::TextureView,
        rt: Option<&RayScene<'_>>,
        results: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let entries: Vec<_> = indices
            .iter()
            .map(|&binding| {
                let resource = match binding {
                    0 => self.uniform.as_entire_binding(),
                    1 => bounded(device, &scene.objects),
                    2 => self.rays.as_entire_binding(),
                    3 => self.hit_counts.as_entire_binding(),
                    4 => results.as_entire_binding(),
                    5 => wgpu::BindingResource::TextureView(depth),
                    6 | 11 => self.triangle_work.as_entire_binding(),
                    7 => self.count.as_entire_binding(),
                    8 => self.indirect.as_entire_binding(),
                    9 => wgpu::BindingResource::AccelerationStructure(rt.unwrap().static_level),
                    10 => wgpu::BindingResource::AccelerationStructure(rt.unwrap().dynamic_level.unwrap_or(rt.unwrap().static_level)),
                    12 => self.avatars.as_entire_binding(),
                    13 => self.crossings.as_entire_binding(),
                    14 => self.object_candidates.as_entire_binding(),
                    15 => self.direct_keys.as_entire_binding(),
                    16 => self.occupied.as_entire_binding(),
                    17 => self.hud.as_ref().unwrap().summaries.as_entire_binding(),
                    18 => self.hud.as_ref().unwrap().mask_commands.as_entire_binding(),
                    19 => self.hud.as_ref().unwrap().mask_count.as_entire_binding(),
                    20 => self.hud.as_ref().unwrap().bounds_command.as_entire_binding(),
                    21 => self.hud.as_ref().unwrap().obstacle_commands.as_entire_binding(),
                    22 => self.hud.as_ref().unwrap().obstacle_count.as_entire_binding(),
                    25 => self.hud.as_ref().unwrap().front_objects.as_entire_binding(),
                    26 => self.hud.as_ref().unwrap().terrain_chunks.as_entire_binding(),
                    27 => self.hud.as_ref().unwrap().terrain_samples.as_entire_binding(),
                    28 => self.hud.as_ref().unwrap().history.as_entire_binding(),
                    29 => self.hud.as_ref().unwrap().identity_colors.as_entire_binding(),
                    _ => unreachable!(),
                };
                wgpu::BindGroupEntry { binding, resource }
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cover data"),
            layout: &layout,
            entries: &entries,
        })
    }

    fn group1(
        device: &wgpu::Device,
        layout: wgpu::BindGroupLayout,
        indices: &[u32],
        scene: &SceneGpu,
        rt: Option<&RayScene<'_>>,
    ) -> wgpu::BindGroup {
        let entries: Vec<_> = indices
            .iter()
            .map(|&binding| {
                let buffer = match binding {
                    0 => &scene.records,
                    3 => &scene.vertices,
                    5 => &scene.indices,
                    6 => &scene.faces,
                    7 => rt.unwrap().posed_records,
                    8 => rt.unwrap().merged_records,
                    _ => unreachable!(),
                };
                wgpu::BindGroupEntry {
                    binding,
                    resource: bounded(device, buffer),
                }
            })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cover scene"),
            layout: &layout,
            entries: &entries,
        })
    }

    fn harvest(&mut self) {
        match self.state.load(Ordering::Acquire) {
            1 => {
                // The previous frame has been submitted by the render loop.
                self.state.store(2, Ordering::Release);
                let state = self.state.clone();
                self.readback.map_async(wgpu::MapMode::Read, .., move |result| {
                    state.store(if result.is_ok() { 3 } else { 4 }, Ordering::Release);
                });
            }
            3 => {
                if let (Some(info), Ok(data)) = (self.pending.take(), self.readback.get_mapped_range(..)) {
                    let timing: &[u64] = bytemuck::cast_slice(&data[..QUERY_BYTES as usize]);
                    let elapsed = |i: usize| timing[i + 1].saturating_sub(timing[i]) as f64 * f64::from(self.period_ns) / 1e6;
                    let candidates = u32::from_le_bytes(data[QUERY_BYTES as usize..AVATAR_OFFSET as usize].try_into().unwrap());
                    let rays: &[[u32; 8]] = bytemuck::cast_slice(&data[RAYS_OFFSET as usize..RASTER_OFFSET as usize]);
                    let raster: &[ResultSample] = bytemuck::cast_slice(&data[RASTER_OFFSET as usize..RT_OFFSET as usize]);
                    let trace: &[ResultSample] = bytemuck::cast_slice(&data[RT_OFFSET as usize..READ_BYTES as usize]);
                    let avatar_candidates =
                        u32::from_le_bytes(data[AVATAR_OFFSET as usize..AVATAR_OFFSET as usize + 4].try_into().unwrap());
                    let direct_attempts = u32::from_le_bytes(data[AVATAR_OFFSET as usize + 4..RAYS_OFFSET as usize].try_into().unwrap());
                    let mut active = 0u32;
                    let mut queried = 0u32;
                    let mut avatars = 0;
                    let mut blocked = 0u32;
                    let mut skipped = 0u32;
                    let mut clear_hits = 0u32;
                    let mut hits = 0u32;
                    let mut mismatches = 0u32;
                    let mut crossings_mismatch = 0u32;
                    let mut flags_mismatch = 0u32;
                    let mut thickness_error = 0u64;
                    let mut reliable_error = 0u64;
                    let mut reliable_pairs = 0u32;
                    let mut ambiguous = 0u32;
                    let mut rt_ambiguous = 0u32;
                    let mut hit_overflow = 0u32;
                    let mut worst_error = 0u64;
                    let mut worst_ray = 0usize;
                    let mut probe_masks = vec![0u8; info.objects as usize];
                    let mut cell_loads = [0u32; (DIRECT_SIDE * DIRECT_SIDE) as usize];
                    let mut selected_targets = 0u32;
                    let mut sample_duplicates = 0u32;
                    let read_samples = if self.mode >= 4 {
                        direct_attempts.min(info.samples)
                    } else {
                        info.samples
                    };
                    for (i, ray) in rays.iter().take(read_samples as usize).enumerate() {
                        if ray[4] == 0 {
                            continue;
                        }
                        active += 1;
                        avatars += u32::from(ray[5] != 0);
                        if ray[5] != 0 && ray[7] < info.objects {
                            let mask = &mut probe_masks[ray[7] as usize];
                            selected_targets += u32::from(*mask == 0);
                            if self.mode >= 4 {
                                let ordinal = ray[5] & 7;
                                let bit = 1u8 << ordinal;
                                sample_duplicates += u32::from(*mask & bit != 0);
                                *mask |= bit;
                                cell_loads[(ray[5] >> 16) as usize] += 1;
                            } else {
                                *mask = 1;
                            }
                        }
                        blocked += u32::from(ray[6] & 1 != 0);
                        if ray[4] == 2 {
                            skipped += 1;
                            continue;
                        }
                        queried += 1;
                        hits += u32::from(raster[i].count != 0);
                        clear_hits += u32::from(ray[6] & 2 != 0 && (raster[i].count != 0 || (info.has_rt && trace[i].count != 0)));
                        ambiguous += u32::from(raster[i].flags & 1 != 0);
                        hit_overflow += u32::from(raster[i].flags & 2 != 0 || (info.has_rt && trace[i].flags & 2 != 0));
                        if info.has_rt {
                            rt_ambiguous += u32::from(trace[i].flags & 1 != 0);
                            mismatches += u32::from(raster[i].count != trace[i].count);
                            crossings_mismatch += u32::from(raster[i].crossings != trace[i].crossings);
                            flags_mismatch += u32::from(raster[i].flags != trace[i].flags);
                            let error = i64::from(raster[i].thickness).abs_diff(i64::from(trace[i].thickness));
                            thickness_error += error;
                            if (raster[i].flags | trace[i].flags) & 1 == 0 {
                                reliable_pairs += 1;
                                reliable_error += error;
                            }
                            if error > worst_error {
                                worst_error = error;
                                worst_ray = i;
                            }
                        }
                    }
                    let mae = thickness_error as f64 / f64::from(queried.max(1));
                    let reliable_mae = reliable_error as f64 / f64::from(reliable_pairs.max(1));
                    let sample_overflow = if self.mode >= 4 {
                        direct_attempts.saturating_sub(info.samples)
                    } else {
                        0
                    };
                    let sample_cells = cell_loads.iter().filter(|&&load| load != 0).count();
                    let max_cell_load = cell_loads.iter().max().copied().unwrap_or(0);
                    log::info!(
                        "cover bench frame={} records={} objects={} candidates={} overflow={} rays={} queried={} avatars={} avatar_candidates={} direct_attempts={} selected_targets={} sample_overflow={} sample_duplicates={} sample_cells={} max_cell_load={} depth_blocked={} depth_skipped={} clear_hits={} raster_hits={} ambiguous={} rt_ambiguous={} hit_overflow={} prep_ms={:.4} gather_ms={:.4} raster_ms={:.4} rt={} rt_ms={:.4} hud={} hud_prepare_ms={:.4} hud_draw_ms={:.4} cpu_ms={:.4} count_diff={} crossing_diff={} flags_diff={} thickness_mae_mm={:.3} reliable_pairs={} reliable_mae_mm={:.3} worst_diff_mm={} worst_ray={} worst_raster_crossings={} worst_rt_crossings={} worst_raster_flags={} worst_rt_flags={}",
                        info.frame,
                        info.records,
                        info.objects,
                        candidates,
                        candidates.saturating_sub(TRIANGLES),
                        active,
                        queried,
                        avatars,
                        avatar_candidates,
                        direct_attempts,
                        selected_targets,
                        sample_overflow,
                        sample_duplicates,
                        sample_cells,
                        max_cell_load,
                        blocked,
                        skipped,
                        clear_hits,
                        hits,
                        ambiguous,
                        rt_ambiguous,
                        hit_overflow,
                        elapsed(0),
                        elapsed(2),
                        elapsed(4),
                        info.has_rt,
                        elapsed(6),
                        info.has_hud,
                        if info.has_hud { elapsed(8) } else { 0.0 },
                        if info.has_hud { elapsed(10) } else { 0.0 },
                        info.cpu_ms,
                        mismatches,
                        crossings_mismatch,
                        flags_mismatch,
                        mae,
                        reliable_pairs,
                        reliable_mae,
                        worst_error,
                        worst_ray,
                        raster[worst_ray].crossings,
                        trace[worst_ray].crossings,
                        raster[worst_ray].flags,
                        trace[worst_ray].flags
                    );
                }
                self.readback.unmap();
                self.state.store(0, Ordering::Release);
            }
            4 => {
                self.pending = None;
                self.state.store(0, Ordering::Release);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene: &SceneGpu,
        depth: &wgpu::TextureView,
        vp: Mat4,
        camera: Vec3,
        frame: u64,
        rt: Option<RayScene<'_>>,
        targeting: Option<ActiveTargeting>,
        target_colors: &[ActiveTargetColor],
        terrain: &[crate::types::ShadowCaster],
    ) {
        self.hud_ready = false;
        self.harvest();
        let hud_active = self.hud.is_some() && targeting.is_some();
        let measure = self.benchmark && frame >= 120 && frame.is_multiple_of(15) && self.state.load(Ordering::Acquire) == 0;
        if (!measure && !hud_active) || scene.object_count == 0 {
            return;
        }
        let start = Instant::now();
        let max = device.limits().max_storage_buffer_binding_size;
        let objects = scene
            .object_count
            .min(MAX_OBJECTS as usize)
            .min((max / size_of::<crate::gpu_cull::CullObject>() as u64) as usize) as u32;
        let records = scene
            .face_count
            .min(scene.record_slots)
            .min((max / size_of::<CullFace>() as u64) as usize)
            .min((max / size_of::<DrawRecord>() as u64) as usize) as u32;
        if objects == 0 || records == 0 || scene.vertices.size() > max || scene.indices.size() > max {
            log::warn!("cover experiment: scene exceeds bound geometry range");
            return;
        }
        let rt = rt.filter(|_| self.trace.is_some());
        let samples = if self.mode >= 4 { MAX_SAMPLES } else { self.side * self.side };
        let (smoothing, terrain_count) = if hud_active {
            let hud = self.hud.as_mut().unwrap();
            (hud.smoothing(frame, start), hud.update_terrain(device, queue, terrain, camera))
        } else {
            (1.0, 0)
        };
        let params = Params {
            vp: vp.to_cols_array_2d(),
            inverse_vp: vp.inverse().to_cols_array_2d(),
            camera: camera.extend(if targeting.is_some() { crate::ACTIVE_TARGETING_RANGE } else { 40.0 }).to_array(),
            sizes: [self.side, records, objects, samples],
            options: [
                TRIANGLES,
                u32::from(rt.as_ref().is_some_and(|r| r.dynamic_level.is_some())),
                self.mode,
                if hud_active {
                    targeting.unwrap().own_avatar.saturating_add(1)
                } else {
                    0
                },
            ],
            display_vp: vp.to_cols_array_2d(),
            display_inverse_vp: vp.inverse().to_cols_array_2d(),
            display_camera: camera.extend(0.0).to_array(),
            settings: [
                targeting.map_or(1.0, |target| target.hatch_depth),
                targeting.map_or(4.0, |target| target.fade_depth),
                targeting.map_or(1.0, |target| target.intensity),
                if targeting.is_some_and(|target| target.match_grid) {
                    1.0
                } else {
                    0.0
                },
            ],
            avatar_color: targeting.map_or([0.04, 0.8, 0.65, 1.0], |target| target.avatar_color),
            obstacle_color: targeting.map_or([1.0, 0.30, 0.02, 1.0], |target| target.obstacle_color),
            hud: [u32::from(targeting.is_some_and(|t| t.show_grid)), smoothing.to_bits(), frame as u32, terrain_count],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&params));
        let groups = samples.div_ceil(64);
        let compact = self.group0(
            device,
            self.compact.get_bind_group_layout(0),
            &[0, 1, 2, 5, 12, 14, 15, 16],
            scene,
            depth,
            None,
            &self.raster_results,
        );
        let prep = self.group0(
            device,
            self.prepare.get_bind_group_layout(0),
            &[0, 1, 2, 5, 12, 15, 16],
            scene,
            depth,
            None,
            &self.raster_results,
        );
        let stamp = |encoder: &mut wgpu::CommandEncoder, index| {
            if measure {
                encoder.write_timestamp(self.queries.as_ref().unwrap(), index);
            }
        };
        stamp(encoder, 0);
        encoder.clear_buffer(&self.avatars, 0, Some(12));
        encoder.clear_buffer(&self.occupied, 0, Some(u64::from(self.side) * 4));
        if self.mode >= 4 {
            encoder.clear_buffer(&self.rays, 0, Some(RAY_HEADER_BYTES));
        } else if self.mode >= 2 {
            encoder.clear_buffer(&self.direct_keys, 0, Some(u64::from(samples) * 4));
        }
        dispatch(encoder, &self.compact, &compact, None, objects.div_ceil(64));
        if self.mode < 4 {
            dispatch(encoder, &self.prepare, &prep, None, groups);
        }
        stamp(encoder, 1);
        // Rasterize every eligible face for the conventional backend. With
        // resident RT, reuse the same pass for only invisible/blended faces
        // that are not guaranteed to be in the lighting acceleration scene.
        let raster_hits = |encoder: &mut wgpu::CommandEncoder, supplement: bool, refine_candidates: bool| {
            let gather_pipeline = if supplement { &self.gather_supplement } else { &self.gather };
            let gather = self.group0(
                device,
                gather_pipeline.get_bind_group_layout(0),
                &[0, 6, 7, 12, 14],
                scene,
                depth,
                None,
                &self.raster_results,
            );
            let gather_scene = Self::group1(device, gather_pipeline.get_bind_group_layout(1), &[0, 5, 6], scene, None);
            let finish = self.group0(
                device,
                self.finish.get_bind_group_layout(0),
                &[0, 7, 8],
                scene,
                depth,
                None,
                &self.raster_results,
            );
            if !supplement {
                stamp(encoder, 2);
            }
            encoder.clear_buffer(&self.count, 0, None);
            if self.mode >= 2 && refine_candidates {
                let refine = self.group0(
                    device,
                    self.refine.get_bind_group_layout(0),
                    &[0, 1, 14, 16],
                    scene,
                    depth,
                    None,
                    &self.raster_results,
                );
                dispatch(encoder, &self.refine, &refine, None, objects.div_ceil(64));
            }
            dispatch(encoder, gather_pipeline, &gather, Some(&gather_scene), records.div_ceil(64));
            dispatch(encoder, &self.finish, &finish, None, 1);
            if !supplement {
                stamp(encoder, 3);
            }
            let raster = self.group0(
                device,
                self.raster.get_bind_group_layout(0),
                &[0, 2, 3, 11, 13],
                scene,
                depth,
                None,
                &self.raster_results,
            );
            let raster_scene = Self::group1(device, self.raster.get_bind_group_layout(1), &[0, 3, 5, 6], scene, None);
            if !supplement {
                stamp(encoder, 4);
            }
            encoder.clear_buffer(&self.hit_counts, 0, Some(u64::from(samples) * 4));
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("cover indexed raster"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Discard,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.raster);
                pass.set_bind_group(0, &raster, &[]);
                pass.set_bind_group(1, &raster_scene, &[]);
                pass.draw_indirect(&self.indirect, 0);
            }
        };
        let full_raster = rt.is_none() || measure;
        if full_raster {
            raster_hits(encoder, false, true);
            let reconcile_raster = self.group0(
                device,
                self.reconcile.get_bind_group_layout(0),
                &[0, 2, 3, 4, 13],
                scene,
                depth,
                None,
                &self.raster_results,
            );
            dispatch(encoder, &self.reconcile, &reconcile_raster, None, groups);
            stamp(encoder, 5);
            if measure {
                encoder.copy_buffer_to_buffer(&self.count, 0, &self.readback, QUERY_BYTES, 4);
            }
        }
        stamp(encoder, 6);
        if let (Some(rt), Some(trace)) = (&rt, &self.trace) {
            raster_hits(encoder, true, !full_raster);
            let group = self.group0(
                device,
                trace.get_bind_group_layout(0),
                &[0, 1, 2, 3, 9, 10, 13],
                scene,
                depth,
                Some(rt),
                &self.trace_results,
            );
            let scene_group = Self::group1(device, trace.get_bind_group_layout(1), &[0, 3, 5, 6, 7, 8], scene, Some(rt));
            dispatch(encoder, trace, &group, Some(&scene_group), groups);
            let reconcile_rt = self.group0(
                device,
                self.reconcile.get_bind_group_layout(0),
                &[0, 2, 3, 4, 13],
                scene,
                depth,
                None,
                &self.trace_results,
            );
            dispatch(encoder, &self.reconcile, &reconcile_rt, None, groups);
        }
        stamp(encoder, 7);
        if hud_active {
            stamp(encoder, 8);
            self.hud.as_mut().unwrap().update_colors(queue, target_colors);
            let hud = self.hud.as_ref().unwrap();
            let results = if rt.is_some() { &self.trace_results } else { &self.raster_results };
            encoder.clear_buffer(&hud.summaries, 0, Some(u64::from(objects) * hud::SUMMARY_BYTES));
            encoder.clear_buffer(&hud.mask_count, 0, None);
            encoder.clear_buffer(&hud.obstacle_count, 0, None);
            encoder.clear_buffer(&hud.front_objects, 0, Some(u64::from(objects) * 4));
            if !hud.indirect_count {
                encoder.clear_buffer(&hud.mask_commands, 0, None);
                encoder.clear_buffer(&hud.obstacle_commands, 0, None);
            }
            let terrain_group = self.group0(device, hud.measure_terrain.get_bind_group_layout(0), &[0, 2, 26, 27], scene, depth, None, results);
            let terrain_scene = Self::group1(device, hud.measure_terrain.get_bind_group_layout(1), &[0, 3], scene, None);
            dispatch(encoder, &hud.measure_terrain, &terrain_group, Some(&terrain_scene), groups);
            let summarize = self.group0(
                device,
                hud.summarize.get_bind_group_layout(0),
                &[0, 2, 4, 17, 27],
                scene,
                depth,
                None,
                results,
            );
            dispatch(encoder, &hud.summarize, &summarize, None, groups);
            let gather = self.group0(
                device,
                hud.gather.get_bind_group_layout(0),
                &[0, 1, 17, 18, 19],
                scene,
                depth,
                None,
                results,
            );
            let gather_scene = Self::group1(device, hud.gather.get_bind_group_layout(1), &[5, 6], scene, None);
            dispatch(encoder, &hud.gather, &gather, Some(&gather_scene), records.div_ceil(64));
            let finish = self.group0(
                device,
                hud.finish.get_bind_group_layout(0),
                &[0, 2, 7, 12, 17, 20, 28, 29],
                scene,
                depth,
                None,
                results,
            );
            dispatch(encoder, &hud.finish, &finish, None, 1);
            let mark_front = self.group0(
                device,
                hud.mark_front_objects.get_bind_group_layout(0),
                &[0, 2, 3, 4, 13, 20, 25, 27],
                scene,
                depth,
                None,
                results,
            );
            dispatch(encoder, &hud.mark_front_objects, &mark_front, None, groups);
            let gather_obstacle = self.group0(
                device,
                hud.gather_obstacle.get_bind_group_layout(0),
                &[0, 1, 21, 22, 25],
                scene,
                depth,
                None,
                results,
            );
            let obstacle_scene = Self::group1(device, hud.gather_obstacle.get_bind_group_layout(1), &[0, 5, 6], scene, None);
            dispatch(
                encoder,
                &hud.gather_obstacle,
                &gather_obstacle,
                Some(&obstacle_scene),
                records.div_ceil(64),
            );
            if terrain_count != 0 {
                let terrain_mask = self.group0(device, hud.gather_terrain.get_bind_group_layout(0), &[0, 1, 20, 21, 22, 26], scene, depth, None, results);
                dispatch(encoder, &hud.gather_terrain, &terrain_mask, None, terrain_count.div_ceil(64));
            }
            stamp(encoder, 9);
            self.hud_ready = true;
        }
        if !measure {
            return;
        }
        if !hud_active {
            encoder.resolve_query_set(self.queries.as_ref().unwrap(), 0..8, &self.resolve, 0);
            encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, 64);
        }
        encoder.copy_buffer_to_buffer(&self.avatars, 0, &self.readback, AVATAR_OFFSET, AVATAR_HEADER_BYTES);
        if self.mode >= 4 {
            encoder.copy_buffer_to_buffer(&self.rays, 0, &self.readback, AVATAR_OFFSET + 4, 4);
        }
        encoder.copy_buffer_to_buffer(&self.rays, RAY_HEADER_BYTES, &self.readback, RAYS_OFFSET, RAYS_BYTES);
        encoder.copy_buffer_to_buffer(&self.raster_results, 0, &self.readback, RASTER_OFFSET, RESULTS_BYTES);
        encoder.copy_buffer_to_buffer(&self.trace_results, 0, &self.readback, RT_OFFSET, RESULTS_BYTES);
        self.pending = Some(FrameInfo {
            frame,
            has_rt: rt.is_some(),
            has_hud: hud_active,
            records,
            objects,
            samples,
            cpu_ms: start.elapsed().as_secs_f64() * 1000.0,
        });
        self.state.store(1, Ordering::Release);
    }

    pub(crate) fn draws_hud(&self) -> bool {
        self.hud_ready
    }

    pub(crate) fn has_hud(&self) -> bool {
        self.hud.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_hud(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &SceneGpu,
        depth: &wgpu::TextureView,
        output: &wgpu::TextureView,
        frame_group: &wgpu::BindGroup,
        records_group: &wgpu::BindGroup,
        mask_pipeline: &wgpu::RenderPipeline,
        obstacle_pipeline: &wgpu::RenderPipeline,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> bool {
        if self.hud_ready
            && let Some(hud) = &mut self.hud
        {
            let timed = self.state.load(Ordering::Acquire) == 1 && self.pending.as_ref().is_some_and(|info| info.has_hud);
            if timed {
                encoder.write_timestamp(self.queries.as_ref().unwrap(), 10);
            }
            hud.render(
                device,
                encoder,
                scene,
                depth,
                output,
                frame_group,
                records_group,
                mask_pipeline,
                obstacle_pipeline,
                &self.uniform,
                &self.avatars,
                &self.rays,
                timestamps,
            );
            if timed {
                encoder.write_timestamp(self.queries.as_ref().unwrap(), 11);
                encoder.resolve_query_set(self.queries.as_ref().unwrap(), 0..12, &self.resolve, 0);
                encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.readback, 0, QUERY_BYTES);
            }
            return true;
        }
        false
    }
}

fn bounded<'a>(device: &wgpu::Device, buffer: &'a wgpu::Buffer) -> wgpu::BindingResource<'a> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
        buffer,
        offset: 0,
        size: wgpu::BufferSize::new(buffer.size().min(device.limits().max_storage_buffer_binding_size)),
    })
}

fn dispatch(
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    data: &wgpu::BindGroup,
    scene: Option<&wgpu::BindGroup>,
    groups: u32,
) {
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, data, &[]);
    if let Some(scene) = scene {
        pass.set_bind_group(1, scene, &[]);
    }
    pass.dispatch_workgroups(groups, 1, 1);
}

#[cfg(test)]
mod tests {
    #[test]
    fn cover_gpu_measures_terrain_and_prim_visual_depth() {
        use super::*;
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        if adapter.limits().max_storage_buffers_per_shader_stage < 7 {
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        })).expect("terrain GPU");
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain cover smoke"),
            source: wgpu::ShaderSource::Wgsl(raster_source().into()),
        });
        let pipeline = pipeline(&device, &shader, "measure_terrain");
        let make = |name, bytes: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(name), contents: bytes, usage,
        });
        let mut params = Params::zeroed();
        params.camera = [0.5, 0.5, 2.0, 300.0];
        params.sizes[3] = 5;
        params.settings[1] = 4.0;
        params.options[2] = 5;
        params.hud[3] = 1;
        let uniform = make("params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM);
        let mut rays = vec![0u32; (RAY_HEADER_BYTES / 4) as usize];
        rays[0] = 5;
        for dir in [[0.0f32, 0.0, -1.0, 3.0], [0.0, 0.0, -1.0, 1.0], [1.0, 0.0, 0.0, 10.0], [0.6, 0.0, -0.8, 5.0], [0.9967949, 0.0, -0.08, 30.0]] {
            rays.extend(dir.map(f32::to_bits));
            rays.extend([1, 0, 0, 0]);
        }
        let rays = make("rays", bytemuck::cast_slice(&rays), wgpu::BufferUsages::STORAGE);
        let mut chunk = [0u32; 8];
        chunk[..4].copy_from_slice(&[16.0f32, 16.0, 0.0, 23.0].map(f32::to_bits));
        chunk[4] = 6144;
        let terrain = make("terrain", bytemuck::cast_slice(&chunk), wgpu::BufferUsages::STORAGE);
        let vertices: Vec<_> = (0..33).flat_map(|y| (0..33).map(move |x| Vertex::new([x as f32, y as f32, 0.0], [0.0, 0.0, 1.0], [0.0; 2]))).collect();
        let vertices = make("vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::STORAGE);
        let record = make("record", bytemuck::bytes_of(&DrawRecord::default()), wgpu::BufferUsages::STORAGE);
        let samples = buffer(&device, 40, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let readback = buffer(&device, 40, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let group = |index, bindings: &[(u32, &wgpu::Buffer)]| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None, layout: &pipeline.get_bind_group_layout(index),
            entries: &bindings.iter().map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: *binding, resource: buffer.as_entire_binding(),
            }).collect::<Vec<_>>(),
        });
        let first = group(0, &[(0, &uniform), (2, &rays), (26, &terrain), (27, &samples)]);
        let second = group(1, &[(0, &record), (3, &vertices)]);
        let mut encoder = device.create_command_encoder(&Default::default());
        dispatch(&mut encoder, &pipeline, &first, Some(&second), 1);
        encoder.copy_buffer_to_buffer(&samples, 0, &readback, 0, 40);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("terrain readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("terrain GPU readback");
        let mapped = readback.get_mapped_range(..).expect("mapped terrain samples");
        let values: &[u32] = bytemuck::cast_slice(&mapped);
        // A shallow grazing ray penetrates only 40 cm, despite five
        // metres of travel in the ground. It must remain in the hatch stage.
        assert_eq!(values, &[1000, u32::MAX - ((200 << 16) | 65535), 0, 0, 0, 0, 2000, u32::MAX - ((250 << 16) | 65535), 400, u32::MAX - ((2500 << 16) | 65535)]);
        drop(mapped);
        check_prim_depth(&device, &queue, &shader);
    }

    fn check_prim_depth(device: &wgpu::Device, queue: &wgpu::Queue, shader: &wgpu::ShaderModule) {
        use super::*;
        use wgpu::util::DeviceExt;
        let resolve = pipeline(device, shader, "resolve_cover");
        let summarize = pipeline(device, shader, "summarize_hud");
        let make = |name, bytes: &[u8], usage| device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(name), contents: bytes, usage,
        });
        let storage = wgpu::BufferUsages::STORAGE;
        let mut params = Params::zeroed();
        params.sizes = [32, 0, 1, 4];
        params.options[2] = 5;
        params.settings[1] = 4.0;
        let uniform = make("resolve params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM);
        let mut rays = vec![0u32; (RAY_HEADER_BYTES / 4) as usize];
        rays[0] = 4;
        for _ in 0..4 {
            rays.extend([0, 0, 0, 0, 1, 0, 0, 0]);
        }
        let rays = make("resolve rays", bytemuck::cast_slice(&rays), storage);
        let counts = make("resolve counts", bytemuck::cast_slice(&[2u32, 2, 2, 129]), storage);
        let mut crossings = vec![[0u32; 2]; 4 * CROSSINGS as usize];
        for (i, (length, incidence)) in [(400u32, 2047u32), (3200, 256), (10000, 2047)].into_iter().enumerate() {
            let at = i * CROSSINGS as usize;
            crossings[at] = [0, 1000 | (incidence << 20) | 0x80000000];
            crossings[at + 1] = [0, (1000 + length) | (incidence << 20)];
        }
        let crossings = make("resolve crossings", bytemuck::cast_slice(&crossings), storage);
        let result_bytes = (4 * size_of::<ResultSample>()) as u64;
        let results = buffer(device, result_bytes, storage | wgpu::BufferUsages::COPY_SRC);
        let terrain = buffer(device, 32, storage);
        let summaries = buffer(device, hud::SUMMARY_BYTES, storage | wgpu::BufferUsages::COPY_SRC);
        let readback = buffer(device, result_bytes + hud::SUMMARY_BYTES, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let group = |pipeline: &wgpu::ComputePipeline, bindings: &[(u32, &wgpu::Buffer)]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None, layout: &pipeline.get_bind_group_layout(0),
                entries: &bindings.iter().map(|(binding, buffer)| wgpu::BindGroupEntry {
                    binding: *binding, resource: buffer.as_entire_binding(),
                }).collect::<Vec<_>>(),
            })
        };
        let resolve_group = group(&resolve, &[(0, &uniform), (2, &rays), (3, &counts), (4, &results), (13, &crossings)]);
        let summary_group = group(&summarize, &[(0, &uniform), (2, &rays), (4, &results), (17, &summaries), (27, &terrain)]);
        let mut encoder = device.create_command_encoder(&Default::default());
        dispatch(&mut encoder, &resolve, &resolve_group, None, 1);
        dispatch(&mut encoder, &summarize, &summary_group, None, 1);
        encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, result_bytes);
        encoder.copy_buffer_to_buffer(&summaries, 0, &readback, result_bytes, hud::SUMMARY_BYTES);
        queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |r| r.expect("cover readback"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("cover GPU");
        let mapped = readback.get_mapped_range(..).expect("mapped cover results");
        let results: &[ResultSample] = bytemuck::cast_slice(&mapped[..result_bytes as usize]);
        assert_eq!((results[0].thickness, results[0].visual_thickness), (400, 400));
        assert_eq!((results[1].thickness, results[1].visual_thickness), (3200, 400));
        assert_eq!((results[2].thickness, results[2].visual_thickness), (10000, 10000));
        let summary: &[u32] = bytemuck::cast_slice(&mapped[result_bytes as usize..]);
        // The long ray contributes at most the fade threshold, and the
        // overflow ray is not interpreted as confirmed deep cover.
        assert_eq!((summary[0], summary[1], summary[3], summary[4], summary[6]), (4, 4, 4800, 3, 3));
    }

    #[test]
    fn cover_live_shader_validation() {
        for source in [super::raster_source(), super::rt_source()] {
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        }
    }
}
