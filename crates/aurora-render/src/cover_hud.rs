//! Local cover visualization. Reuses the renderer's posed selection-ID
//! pipeline and the rez hologram's world-space grid function.
use super::{MAX_OBJECTS, bounded, buffer, pipeline};
use crate::packet::SceneGpu;
use crate::types::{ActiveTargetColor, ShadowCaster};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use std::time::Instant;

pub(super) const SUMMARY_BYTES: u64 = 40;
const MASK_DRAWS: u32 = 65536;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TerrainChunk {
    sphere: [f32; 4],
    draw: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Identity {
    color: [f32; 4],
    id: [u32; 4],
}

struct MaskTargets {
    size: wgpu::Extent3d,
    ids: wgpu::TextureView,
    depth: wgpu::TextureView,
    obstacle_ids: wgpu::TextureView,
    obstacle_depth: wgpu::TextureView,
}

pub(super) struct Hud {
    pub(super) summarize: wgpu::ComputePipeline,
    pub(super) gather: wgpu::ComputePipeline,
    pub(super) finish: wgpu::ComputePipeline,
    pub(super) gather_obstacle: wgpu::ComputePipeline,
    pub(super) mark_front_objects: wgpu::ComputePipeline,
    pub(super) measure_terrain: wgpu::ComputePipeline,
    pub(super) gather_terrain: wgpu::ComputePipeline,
    pub(super) terrain_chunks: wgpu::Buffer,
    pub(super) terrain_samples: wgpu::Buffer,
    pub(super) history: wgpu::Buffer,
    pub(super) identity_colors: wgpu::Buffer,
    last_frame: Option<(u64, Instant)>,
    cached_terrain: Vec<TerrainChunk>,
    terrain_capacity: usize,
    measure_bounds: wgpu::ComputePipeline,
    pub(super) summaries: wgpu::Buffer,
    pub(super) mask_commands: wgpu::Buffer,
    pub(super) mask_count: wgpu::Buffer,
    pub(super) bounds_command: wgpu::Buffer,
    pub(super) obstacle_commands: wgpu::Buffer,
    pub(super) obstacle_count: wgpu::Buffer,
    pub(super) front_objects: wgpu::Buffer,
    cached_colors: Vec<ActiveTargetColor>,
    screen_bounds: wgpu::Buffer,
    pub(super) indirect_count: bool,
    targets: Option<MaskTargets>,
    composite: Option<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
}

impl Hud {
    pub(super) fn new(device: &wgpu::Device, shader: &wgpu::ShaderModule) -> Option<Self> {
        let storage = wgpu::BufferUsages::STORAGE;
        let indirect = storage | wgpu::BufferUsages::INDIRECT;
        let commands = indirect | wgpu::BufferUsages::COPY_DST;
        Some(Self {
            summarize: pipeline(device, shader, "summarize_hud"),
            gather: pipeline(device, shader, "gather_hud_mask"),
            finish: pipeline(device, shader, "finish_hud_bounds"),
            gather_obstacle: pipeline(device, shader, "gather_hud_obstacle"),
            mark_front_objects: pipeline(device, shader, "mark_hud_front_objects"),
            measure_terrain: pipeline(device, shader, "measure_terrain"),
            gather_terrain: pipeline(device, shader, "gather_terrain_mask"),
            terrain_chunks: buffer(device, size_of::<TerrainChunk>() as u64, storage | wgpu::BufferUsages::COPY_DST),
            terrain_samples: buffer(device, u64::from(super::MAX_SAMPLES) * 8, storage),
            history: buffer(device, u64::from(MAX_OBJECTS) * 32, storage),
            last_frame: None,
            cached_terrain: Vec::new(),
            terrain_capacity: 1,
            measure_bounds: pipeline(device, shader, "measure_hud_bounds"),
            summaries: buffer(
                device,
                u64::from(MAX_OBJECTS) * SUMMARY_BYTES,
                storage | wgpu::BufferUsages::COPY_DST,
            ),
            mask_commands: buffer(device, u64::from(MASK_DRAWS) * 20, commands),
            mask_count: buffer(device, 4, indirect | wgpu::BufferUsages::COPY_DST),
            bounds_command: buffer(device, 36, indirect),
            obstacle_commands: buffer(device, u64::from(MASK_DRAWS) * 20, commands),
            obstacle_count: buffer(device, 4, indirect | wgpu::BufferUsages::COPY_DST),
            front_objects: buffer(device, u64::from(MAX_OBJECTS) * 4, storage | wgpu::BufferUsages::COPY_DST),
            identity_colors: buffer(device, u64::from(MAX_OBJECTS) * size_of::<Identity>() as u64, storage | wgpu::BufferUsages::COPY_DST),
            cached_colors: Vec::new(),
            screen_bounds: buffer(device, u64::from(MAX_OBJECTS) * 16, storage | wgpu::BufferUsages::COPY_DST),
            indirect_count: device.features().contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT),
            targets: None,
            composite: None,
        })
    }

    /// The viewer resolves identities using its resident and faction data.
    /// Upload a slot-indexed palette when that compact identity list changes.
    pub(super) fn update_colors(&mut self, queue: &wgpu::Queue, entries: &[ActiveTargetColor]) {
        if self.cached_colors == entries {
            return;
        }
        let extent = entries
            .iter()
            .chain(&self.cached_colors)
            .filter(|entry| entry.slot < MAX_OBJECTS)
            .map(|entry| entry.slot + 1)
            .max()
            .unwrap_or(0);
        if extent != 0 {
            let mut palette = vec![Identity::zeroed(); extent as usize];
            for entry in entries.iter().filter(|entry| entry.slot < extent) {
                palette[entry.slot as usize] = Identity { color: entry.color, id: entry.id };
            }
            queue.write_buffer(&self.identity_colors, 0, bytemuck::cast_slice(&palette));
        }
        self.cached_colors.clear();
        self.cached_colors.extend_from_slice(entries);
    }

    /// Frame-rate independent smoothing: about 95% of a step in 150 ms.
    /// Reset the history after a gap in active targeting.
    pub(super) fn smoothing(&mut self, frame: u64, now: Instant) -> f32 {
        let alpha = self.last_frame.filter(|(last, at)| frame == last.wrapping_add(1) && now.duration_since(*at).as_secs_f32() < 0.5)
            .map_or(1.0, |(_, at)| 1.0 - (-now.duration_since(at).as_secs_f32() / 0.05).exp());
        self.last_frame = Some((frame, now));
        alpha
    }

    /// Only draw descriptors are uploaded. The heightfield vertices stay in
    /// the production terrain arena and both cover backends read them there.
    pub(super) fn update_terrain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, terrain: &[ShadowCaster], camera: Vec3) -> u32 {
        self.cached_terrain.clear();
        self.cached_terrain.extend(terrain.iter()
            .filter(|chunk| camera.distance(chunk.center) - chunk.radius < crate::ACTIVE_TARGETING_RANGE && chunk.cmd.base_vertex >= 0)
            .map(|chunk| TerrainChunk {
                sphere: chunk.center.extend(chunk.radius).to_array(),
                draw: [chunk.cmd.index_count, chunk.cmd.first_index, chunk.cmd.base_vertex as u32, chunk.cmd.record],
            }));
        if self.cached_terrain.len() > self.terrain_capacity {
            self.terrain_capacity = self.cached_terrain.len().next_power_of_two();
            self.terrain_chunks = buffer(device, (self.terrain_capacity * size_of::<TerrainChunk>()) as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        }
        if !self.cached_terrain.is_empty() {
            queue.write_buffer(&self.terrain_chunks, 0, bytemuck::cast_slice(&self.cached_terrain));
        }
        self.cached_terrain.len() as u32
    }

    fn prepare(&mut self, device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat) {
        if self.targets.as_ref().is_none_or(|targets| targets.size != size) {
            let texture = |label, format| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            self.targets = Some(MaskTargets {
                size,
                ids: texture("cover avatar IDs", wgpu::TextureFormat::R32Uint),
                depth: texture("cover avatar depth", crate::renderer::DEPTH_FORMAT),
                obstacle_ids: texture("nearest obstacle IDs", wgpu::TextureFormat::R32Uint),
                obstacle_depth: texture("nearest obstacle depth", crate::renderer::DEPTH_FORMAT),
            });
            log::info!("cover HUD: posed mask at {}x{}", size.width, size.height);
        }
        if self.composite.as_ref().is_none_or(|(previous, _)| *previous != format) {
            let pipeline = composite_pipeline(device, format);
            self.composite = Some((format, pipeline));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &SceneGpu,
        depth: &wgpu::TextureView,
        output: &wgpu::TextureView,
        frame_group: &wgpu::BindGroup,
        record_group: &wgpu::BindGroup,
        mask_pipeline: &wgpu::RenderPipeline,
        obstacle_pipeline: &wgpu::RenderPipeline,
        uniform: &wgpu::Buffer,
        avatars: &wgpu::Buffer,
        rays: &wgpu::Buffer,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        self.prepare(device, depth.texture().size(), output.texture().format());
        let targets = self.targets.as_ref().unwrap();
        let pipeline = &self.composite.as_ref().unwrap().1;
        let masks = [
            (
                "cover posed avatar mask",
                &targets.ids,
                &targets.depth,
                mask_pipeline,
                &self.mask_commands,
                &self.mask_count,
                0,
            ),
            (
                "cover closest solid mask",
                &targets.obstacle_ids,
                &targets.obstacle_depth,
                obstacle_pipeline,
                &self.obstacle_commands,
                &self.obstacle_count,
                self.cached_terrain.len() as u32,
            ),
        ];
        for (label, ids, depth, mask, commands, count, terrain_draws) in masks {
            let draw_limit = (scene.face_count.min(scene.record_slots) as u32).saturating_add(terrain_draws).min(MASK_DRAWS);
            // Both masks resolve their own depth. The obstacle's ID and depth
            // deliberately ignore visual alpha and foreground phantom prims.
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ids,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(mask);
            pass.set_bind_group(0, frame_group, &[]);
            pass.set_bind_group(1, record_group, &[]);
            pass.set_bind_group(2, &scene.textures, &[]);
            pass.set_vertex_buffer(0, scene.vertices.slice(..));
            pass.set_vertex_buffer(1, scene.skin.slice(..));
            pass.set_index_buffer(scene.indices.slice(..), wgpu::IndexFormat::Uint16);
            if self.indirect_count {
                pass.multi_draw_indexed_indirect_count(commands, 0, count, 0, draw_limit);
            } else {
                pass.multi_draw_indexed_indirect(commands, 0, draw_limit);
            }
        }
        encoder.clear_buffer(
            &self.screen_bounds,
            0,
            Some(scene.object_count.min(MAX_OBJECTS as usize) as u64 * 16),
        );
        let bounds = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cover avatar screen bounds"),
            layout: &self.measure_bounds.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: bounded(device, &scene.objects),
                },
                wgpu::BindGroupEntry {
                    binding: 23,
                    resource: self.screen_bounds.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 24,
                    resource: wgpu::BindingResource::TextureView(&targets.ids),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.measure_bounds);
            pass.set_bind_group(0, &bounds, &[]);
            pass.dispatch_workgroups(targets.size.width.div_ceil(8), targets.size.height.div_ceil(8), 1);
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cover HUD surfaces"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: bounded(device, &scene.objects),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: avatars.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.summaries.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&targets.ids),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&targets.depth),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: self.bounds_command.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: self.screen_bounds.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&targets.obstacle_ids),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&targets.obstacle_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: self.identity_colors.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: self.front_objects.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 13,
                    resource: rays.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cover HUD composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: timestamps,
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw_indirect(&self.bounds_command, 0);
    }
}

/// Shared by the live cover HUD and the isolated preferences stage.
pub(crate) fn composite_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cover HUD grid"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{}", crate::SURFACE_GRID_WGSL, include_str!("shaders/cover_hud.wgsl")).into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cover HUD grid"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_cover_hud"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_cover_hud"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[("OUTPUT_SRGB", if format.is_srgb() { 1.0 } else { 0.0 })],
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::COLOR,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
