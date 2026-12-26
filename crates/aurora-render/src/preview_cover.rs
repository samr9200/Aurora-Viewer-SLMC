//! Small, deterministic scene inputs for the production cover HUD compositor.
//! The stage provides the real posed avatar and wall geometry; only the
//! thickness and range measurements are simulated.
use super::{GpuPart, Model, Pipelines, VERTEX_LAYOUT};
use crate::cover_live::{Params, composite_pipeline};
use glam::{Mat4, Vec3, Vec4};

#[derive(Clone, Copy, PartialEq)]
pub struct TrackingPreview {
    pub avatar_bounds: [Vec3; 2],
    /// The last part of the preview model is the optional plywood obstacle.
    pub obstacle_part: Option<usize>,
    pub obstacle_center: Vec3,
    pub meters_per_unit: f32,
    pub thickness: f32,
    pub distance: f32,
    pub hatch_depth: f32,
    pub fade_depth: f32,
    pub intensity: f32,
    pub avatar_color: [f32; 4],
    pub grid_color: [f32; 4],
    pub show_grid: bool,
}

pub(super) struct CoverPipelines {
    mask: wgpu::RenderPipeline,
    pub(super) composite: wgpu::RenderPipeline,
}

impl CoverPipelines {
    pub(super) fn new(device: &wgpu::Device, pipelines: &Pipelines) -> Self {
        let mask = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Tracking preview mask"),
            layout: Some(&pipelines.plain_layout),
            vertex: wgpu::VertexState {
                module: &pipelines.shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(VERTEX_LAYOUT)],
            },
            fragment: Some(wgpu::FragmentState {
                module: &pipelines.shader,
                entry_point: Some("fs_cover_mask"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::R32Uint,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            mask,
            composite: composite_pipeline(device, wgpu::TextureFormat::Rgba8Unorm),
        }
    }
}

pub(super) struct CoverTarget {
    pub(super) avatar_ids: wgpu::TextureView,
    pub(super) avatar_depth: wgpu::TextureView,
    pub(super) obstacle_ids: wgpu::TextureView,
    pub(super) obstacle_depth: wgpu::TextureView,
    // Exactly the 2 scene objects, 1 target and 1 representative ray used by
    // this stage, rather than allocating the full-scale live HUD's tables.
    buffers: Vec<wgpu::Buffer>,
    group: wgpu::BindGroup,
}

impl CoverTarget {
    pub(super) fn new(device: &wgpu::Device, composite: &wgpu::RenderPipeline, size: [u32; 2]) -> Self {
        let texture = |format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("Tracking preview mask"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let avatar_ids = texture(wgpu::TextureFormat::R32Uint);
        let avatar_depth = texture(wgpu::TextureFormat::Depth32Float);
        let obstacle_ids = texture(wgpu::TextureFormat::R32Uint);
        let obstacle_depth = texture(wgpu::TextureFormat::Depth32Float);
        let lengths = [std::mem::size_of::<Params>(), 96, 48, 40, 36, 16, 32, 8, 4144];
        let buffers: Vec<_> = lengths
            .into_iter()
            .enumerate()
            .map(|(i, size)| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Tracking preview HUD inputs"),
                    size: size as u64,
                    usage: wgpu::BufferUsages::COPY_DST
                        | if i == 0 {
                            wgpu::BufferUsages::UNIFORM
                        } else {
                            wgpu::BufferUsages::STORAGE
                        },
                    mapped_at_creation: false,
                })
            })
            .collect();
        let b = |binding, i: usize| wgpu::BindGroupEntry {
            binding,
            resource: buffers[i].as_entire_binding(),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Tracking preview HUD compositor"),
            layout: &composite.get_bind_group_layout(0),
            entries: &[
                b(0, 0),
                b(1, 1),
                b(2, 2),
                b(3, 3),
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&obstacle_depth),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&avatar_ids),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&avatar_depth),
                },
                b(7, 4),
                b(8, 5),
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&obstacle_ids),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::TextureView(&obstacle_depth),
                },
                b(11, 6),
                b(12, 7),
                b(13, 8),
            ],
        });
        Self {
            avatar_ids,
            avatar_depth,
            obstacle_ids,
            obstacle_depth,
            buffers,
            group,
        }
    }

    pub(super) fn bounds_buffer(&self) -> &wgpu::Buffer {
        &self.buffers[5]
    }

    /// Controlled thickness/range inputs shared by the asset and resident scene previews.
    pub(super) fn prepare(
        &self,
        queue: &wgpu::Queue,
        settings: TrackingPreview,
        projection: Mat4,
        eye: Vec3,
        size: [u32; 2],
        bounds_from_mask: bool,
    ) {
        let meters = settings.meters_per_unit.max(0.01);
        let reverse = Mat4::from_cols(Vec4::X, Vec4::Y, -Vec4::Z, Vec4::W + Vec4::Z);
        let vp = reverse * projection * Mat4::from_scale(Vec3::splat(1.0 / meters));
        let camera = eye * meters;
        let anchor = settings.obstacle_center * meters;
        let delta = anchor - camera;
        let cm = (delta.length() * 100.0).round().clamp(0.0, 65534.0) as u32;
        let obstructed = settings.obstacle_part.is_some() && settings.thickness > 0.0;
        let key = if obstructed { u32::MAX - ((cm << 16) | 1) } else { 0 };
        let params = Params {
            vp: vp.to_cols_array_2d(),
            inverse_vp: vp.inverse().to_cols_array_2d(),
            camera: camera.extend(crate::ACTIVE_TARGETING_RANGE).to_array(),
            sizes: [size[0], 0, 2, 1],
            options: [0, 0, 0, 0],
            display_vp: vp.to_cols_array_2d(),
            display_inverse_vp: vp.inverse().to_cols_array_2d(),
            display_camera: camera.extend(settings.distance).to_array(),
            settings: [settings.hatch_depth, settings.fade_depth, settings.intensity, 0.0],
            avatar_color: settings.avatar_color,
            obstacle_color: settings.grid_color,
            hud: [u32::from(settings.show_grid), 1.0f32.to_bits(), 0, 0],
        };
        queue.write_buffer(&self.buffers[0], 0, bytemuck::bytes_of(&params));
        let mut objects = [0u32; 24];
        objects[5] = 0;
        objects[17] = u32::MAX;
        let mut poses = [0u32; 12];
        poses[0] = 1;
        poses[7] = meters.to_bits();
        let blocked = if obstructed { 3u32 } else { 0 };
        let summary = [
            5,
            blocked,
            blocked,
            (settings.thickness * 1000.0 * blocked as f32).round() as u32,
            5,
            0,
            blocked,
            key,
            settings.thickness.to_bits(),
            0,
        ];
        let command = [6, 1, 0, 0, 0, key, 0, 0, 0];
        let mut lo = glam::Vec2::splat(1.0);
        let mut hi = glam::Vec2::splat(-1.0);
        for k in 0..8 {
            let p = Vec3::new(
                settings.avatar_bounds[k & 1].x,
                settings.avatar_bounds[(k >> 1) & 1].y,
                settings.avatar_bounds[(k >> 2) & 1].z,
            );
            let clip = projection * p.extend(1.0);
            if clip.w > 0.001 {
                let ndc = clip.truncate() / clip.w;
                lo = lo.min(ndc.truncate());
                hi = hi.max(ndc.truncate());
            }
        }
        let pixel = |v: f32, n: u32| (v.clamp(0.0, 1.0) * n as f32).round() as u32;
        let bounds = if bounds_from_mask {
            [0; 4]
        } else {
            [
                u32::MAX - pixel(lo.x * 0.5 + 0.5, size[0]),
                u32::MAX - pixel(0.5 - hi.y * 0.5, size[1]),
                pixel(hi.x * 0.5 + 0.5, size[0]),
                pixel(0.5 - lo.y * 0.5, size[1]),
            ]
        };
        for (index, words) in [
            (1, &objects[..]),
            (2, &poses[..]),
            (3, &summary[..]),
            (4, &command[..]),
            (5, &bounds[..]),
            (6, &[0u32; 8][..]),
            (7, &[0u32, key][..]),
        ] {
            queue.write_buffer(&self.buffers[index], 0, bytemuck::cast_slice(words));
        }
        let dir = delta.normalize_or_zero();
        let ray = [
            dir.x.to_bits(),
            dir.y.to_bits(),
            dir.z.to_bits(),
            delta.length().to_bits(),
            0,
            0,
            0,
            0,
        ];
        queue.write_buffer(&self.buffers[8], 4112, bytemuck::cast_slice(&ray));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &CoverPipelines,
        parts: &[GpuPart],
        model: &Model,
        surface: &wgpu::TextureView,
        settings: TrackingPreview,
        projection: Mat4,
        eye: Vec3,
        size: [u32; 2],
    ) {
        self.prepare(queue, settings, projection, eye, size, false);

        for (wall, ids, depth) in [
            (false, &self.avatar_ids, &self.avatar_depth),
            (true, &self.obstacle_ids, &self.obstacle_depth),
        ] {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Tracking preview geometry mask"),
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
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.mask);
            for part in parts
                .iter()
                .filter(|p| (settings.obstacle_part == Some(p.source)) == wall && model.parts[p.source].guide.is_none())
            {
                pass.set_bind_group(0, &part.group, &[]);
                pass.set_vertex_buffer(0, part.vertices.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.count, 0, 0..1);
            }
        }
        self.composite(encoder, &pipelines.composite, surface);
    }

    pub(super) fn composite(&self, encoder: &mut wgpu::CommandEncoder, pipeline: &wgpu::RenderPipeline, surface: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Tracking preview HUD compositor"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: surface,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..6, 0..1);
    }
}
