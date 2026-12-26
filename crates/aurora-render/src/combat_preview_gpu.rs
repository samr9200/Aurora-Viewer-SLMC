//! A preference-stage picture of the resident scene. No mesh or image is
//! decoded or uploaded here: the draw commands are from this frame's scene.
use super::{StageCamera, View, cover::CoverTarget};
use crate::{packet::SceneGpu, renderer, types::DrawCmd};
use glam::{Mat4, Vec3, Vec4};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub struct AvatarFace {
    pub draw: DrawCmd,
    pub blended: bool,
}

#[derive(Clone)]
pub struct Avatar {
    pub faces: Arc<[AvatarFace]>,
    /// The render-space root and its local, normalized preview frame.
    pub origin: Vec3,
    pub to_stage: Mat4,
    /// The animation/snapshot clock, advanced by the viewer at its own rate.
    pub revision: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Wall {
    pub min: Vec3,
    pub max: Vec3,
    pub texture: Option<u32>,
}

struct Region {
    id: egui::Id,
    avatar: Avatar,
    view: View,
    wall: Option<Wall>,
}

pub fn paint(ui: &egui::Ui, id: egui::Id, avatar: Avatar, view: View, rect: egui::Rect, wall: Option<Wall>) {
    if ui.is_rect_visible(rect) {
        ui.painter().add(egui::Shape::Callback(egui::PaintCallback {
            rect,
            callback: Arc::new(Region { id, avatar, view, wall }),
        }));
    }
}

pub(crate) fn is(callback: &egui::PaintCallback) -> bool {
    callback.callback.downcast_ref::<Region>().is_some()
}

/// Frame-owned scene resources, exactly the same ones bound for the world.
pub(crate) struct Shared<'a> {
    pub scene: &'a SceneGpu,
    pub records: &'a wgpu::BindGroup,
    pub records_layout: &'a wgpu::BindGroupLayout,
    pub textures_layout: &'a wgpu::BindGroupLayout,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    vp: [[f32; 4]; 4],
    to_stage: [[f32; 4]; 4],
    origin: [f32; 4],
    eye: [f32; 4],
    background: [f32; 4],
    floor: [f32; 4],
    wall_min: [f32; 4],
    wall_max: [f32; 4],
    options: [u32; 4],
}

fn shader_source(features: wgpu::Features) -> String {
    let mut source = renderer::scene_shader_source(features, crate::shader_paths::ShaderPaths::NONE);
    source.push('\n');
    source.push_str(include_str!("shaders/combat_preview_gpu.wgsl"));
    source
}

fn shader_module(source: &str) -> Result<naga::Module, String> {
    let mut module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    // Keep only the preview vertex/fragment functions and their dependencies.
    // No second world backend, nor its other hundreds of entry points.
    module
        .entry_points
        .retain(|entry| entry.name.contains("combat_avatar") || entry.name.contains("combat_wall") || entry.name.contains("combat_floor"));
    naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("{e:?}"))?;
    Ok(module)
}

struct Pipelines {
    uniforms: wgpu::BindGroupLayout,
    opaque: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    floor: wgpu::RenderPipeline,
    wall: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
    wall_mask: wgpu::RenderPipeline,
    bounds: wgpu::ComputePipeline,
    composite: wgpu::RenderPipeline,
}
impl Pipelines {
    fn new(device: &wgpu::Device, shared: &Shared<'_>) -> Result<Self, String> {
        let module = shader_module(&shader_source(device.features()))?;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("resident avatar preview"),
            source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
        });
        let uniforms = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("combat preview camera"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 90,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(std::mem::size_of::<Uniform>() as u64),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("resident avatar preview"),
            bind_group_layouts: &[Some(&uniforms), Some(shared.records_layout), Some(shared.textures_layout)],
            immediate_size: 0,
        });
        let mesh = [Some(renderer::vertex_layout()), Some(renderer::skin_layout())];
        let pipe = |vertex: &str, fragment: &str, geometry: bool, mask: bool, blended: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: if geometry { &mesh } else { &[] },
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: if mask {
                            wgpu::TextureFormat::R32Uint
                        } else {
                            wgpu::TextureFormat::Rgba8Unorm
                        },
                        blend: blended.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(!blended),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let bounds_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("combat preview bounds"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/combat_preview_bounds.wgsl").into()),
        });
        let bounds = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("combat preview bounds"),
            layout: None,
            module: &bounds_shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            opaque: pipe("vs_combat_avatar", "fs_combat_avatar", true, false, false),
            blend: pipe("vs_combat_avatar", "fs_combat_avatar", true, false, true),
            floor: pipe("vs_combat_floor", "fs_combat_floor", false, false, false),
            wall: pipe("vs_combat_wall", "fs_combat_wall", false, false, false),
            mask: pipe("vs_combat_avatar", "fs_combat_avatar_mask", true, true, false),
            wall_mask: pipe("vs_combat_wall", "fs_combat_wall_mask", false, true, false),
            bounds,
            composite: crate::cover_live::composite_pipeline(device, wgpu::TextureFormat::Rgba8Unorm),
            uniforms,
        })
    }
}

struct Target {
    size: [u32; 2],
    texture: egui::TextureId,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    cover: Option<CoverTarget>,
    bounds_group: Option<wgpu::BindGroup>,
    last: Option<(u64, View, Option<Wall>)>,
    touched: Instant,
    drawn_at: Option<Instant>,
}
impl Target {
    fn new(device: &wgpu::Device, egui: &mut egui_wgpu::Renderer, pipelines: &Pipelines, size: [u32; 2]) -> Self {
        let texture = |format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("resident avatar preview"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = texture(
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = texture(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("combat preview uniform"),
            size: std::mem::size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("combat preview uniform"),
            layout: &pipelines.uniforms,
            entries: &[wgpu::BindGroupEntry {
                binding: 90,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            size,
            texture: egui.register_native_texture(device, &color, wgpu::FilterMode::Linear),
            color,
            depth,
            uniform,
            group,
            cover: None,
            bounds_group: None,
            last: None,
            touched: Instant::now(),
            drawn_at: None,
        }
    }

    fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &Pipelines,
        shared: &Shared<'_>,
        region: &Region,
    ) {
        let state = (region.avatar.revision, region.view, region.wall);
        if self.last == Some(state) || self.drawn_at.is_some_and(|at| at.elapsed() < Duration::from_millis(16)) {
            return;
        }
        let Some(StageCamera {
            eye,
            target,
            fov_y,
            floor_travel,
        }) = region.view.camera_override
        else {
            return;
        };
        let aspect = self.size[0] as f32 / self.size[1] as f32;
        let projection = glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.01, 100.0)
            * glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Z);
        let reverse = Mat4::from_cols(Vec4::X, Vec4::Y, -Vec4::Z, Vec4::W + Vec4::Z);
        let vp = reverse * projection;
        let wall = region.wall;
        let floor = region.view.studio.and_then(|s| s.floor);
        let data = Uniform {
            vp: vp.to_cols_array_2d(),
            to_stage: region.avatar.to_stage.to_cols_array_2d(),
            origin: region.avatar.origin.extend(1.0).to_array(),
            eye: eye.extend(1.0).to_array(),
            background: region.view.background,
            floor: [floor.unwrap_or(0.0), floor_travel.unwrap_or(0.0), 0.0, 0.0],
            wall_min: wall.map_or(Vec3::ZERO, |w| w.min).extend(0.0).to_array(),
            wall_max: wall.map_or(Vec3::ZERO, |w| w.max).extend(0.0).to_array(),
            options: [
                wall.and_then(|w| w.texture).unwrap_or(0),
                u32::from(wall.and_then(|w| w.texture).is_some()),
                0,
                0,
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&data));
        let guard = |d: &DrawCmd| {
            d.record < shared.scene.record_slots as u32
                && d.first_index as u64 + d.index_count as u64 <= shared.scene.indices.size() / 2
                && d.index_count > 0
        };
        let draw_faces = |pass: &mut wgpu::RenderPass<'_>, blended: Option<bool>| {
            pass.set_vertex_buffer(0, shared.scene.vertices.slice(..));
            pass.set_vertex_buffer(1, shared.scene.skin.slice(..));
            pass.set_index_buffer(shared.scene.indices.slice(..), wgpu::IndexFormat::Uint16);
            for face in region
                .avatar
                .faces
                .iter()
                .filter(|f| blended.is_none_or(|b| f.blended == b) && guard(&f.draw))
            {
                let d = face.draw;
                pass.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, d.record..d.record + 1);
            }
        };
        let bind = |pass: &mut wgpu::RenderPass<'_>| {
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(1, shared.records, &[]);
            pass.set_bind_group(2, &shared.scene.textures, &[]);
        };
        {
            let bg = region.view.background;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("resident avatar color"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: bg[0] as f64,
                            g: bg[1] as f64,
                            b: bg[2] as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            bind(&mut pass);
            if floor.is_some() {
                pass.set_pipeline(&pipelines.floor);
                pass.draw(0..6, 0..1);
            }
            if wall.is_some() {
                pass.set_pipeline(&pipelines.wall);
                pass.draw(0..36, 0..1);
            }
            pass.set_pipeline(&pipelines.opaque);
            draw_faces(&mut pass, Some(false));
            pass.set_pipeline(&pipelines.blend);
            draw_faces(&mut pass, Some(true));
        }
        if let Some(tracking) = region.view.tracking {
            if self.cover.is_none() {
                let cover = CoverTarget::new(device, &pipelines.composite, self.size);
                self.bounds_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("combat preview GPU bounds"),
                    layout: &pipelines.bounds.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&cover.avatar_ids),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: cover.bounds_buffer().as_entire_binding(),
                        },
                    ],
                }));
                self.cover = Some(cover);
            }
            let cover = self.cover.as_ref().unwrap();
            cover.prepare(queue, tracking, projection, eye, self.size, true);
            for (obstacle, ids, depth) in [
                (false, &cover.avatar_ids, &cover.avatar_depth),
                (true, &cover.obstacle_ids, &cover.obstacle_depth),
            ] {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("resident avatar mask"),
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
                bind(&mut pass);
                if obstacle {
                    if wall.is_some() {
                        pass.set_pipeline(&pipelines.wall_mask);
                        pass.draw(0..36, 0..1);
                    }
                } else {
                    pass.set_pipeline(&pipelines.mask);
                    draw_faces(&mut pass, None);
                }
            }
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipelines.bounds);
                pass.set_bind_group(0, self.bounds_group.as_ref().unwrap(), &[]);
                pass.dispatch_workgroups(self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1);
            }
            cover.composite(encoder, &pipelines.composite, &self.color);
        }
        self.last = Some(state);
        self.drawn_at = Some(Instant::now());
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    pipelines: Option<Pipelines>,
    failed: bool,
    targets: HashMap<egui::Id, Target>,
}
impl Cache {
    /// Render or resolve UI callbacks against the scene that this frame owns.
    pub(crate) fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        egui: &mut egui_wgpu::Renderer,
        primitives: &mut [egui::ClippedPrimitive],
        scale: f32,
        shared: Option<&Shared<'_>>,
    ) {
        let now = Instant::now();
        for primitive in primitives {
            let egui::epaint::Primitive::Callback(callback) = &primitive.primitive else {
                continue;
            };
            let Some(region) = callback.callback.downcast_ref::<Region>() else {
                continue;
            };
            let rect = callback.rect;
            if let Some(shared) = shared.filter(|_| primitive.clip_rect.intersects(rect)) {
                if self.pipelines.is_none() && !self.failed {
                    match Pipelines::new(device, shared) {
                        Ok(pipelines) => self.pipelines = Some(pipelines),
                        Err(error) => {
                            log::error!("resident avatar preview: {error}");
                            self.failed = true;
                        }
                    }
                }
                if let Some(pipelines) = &self.pipelines {
                    // Static previews refresh at four Hz; render them at higher
                    // resolution and downsample with the existing GPU texture filter.
                    let (quality, limit) = if region.view.compact { (1.0, 640.0) } else { (2.0, 1152.0) };
                    let size = super::target_size(rect.size(), (scale * quality).min(limit / rect.width().max(rect.height()).max(1.0)));
                    if self.targets.get(&region.id).is_none_or(|t| t.size != size) {
                        if let Some(old) = self.targets.remove(&region.id) {
                            egui.free_texture(&old.texture);
                        }
                        self.targets.insert(region.id, Target::new(device, egui, pipelines, size));
                    }
                    let target = self.targets.get_mut(&region.id).unwrap();
                    target.touched = now;
                    target.draw(device, queue, encoder, pipelines, shared, region);
                }
            }
            if let Some(target) = self.targets.get_mut(&region.id) {
                target.touched = now;
                let mut mesh = egui::Mesh::with_texture(target.texture);
                mesh.add_rect_with_uv(
                    rect,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                primitive.primitive = egui::epaint::Primitive::Mesh(mesh);
            } else {
                primitive.primitive = egui::epaint::Primitive::Mesh(egui::Mesh::default());
                primitive.clip_rect = egui::Rect::NOTHING;
            }
        }
    }
    pub(crate) fn prune(&mut self, egui: &mut egui_wgpu::Renderer) {
        // A delayed outside-window frame can still refer to its picture.
        self.targets.retain(|_, target| {
            let keep = target.touched.elapsed() < Duration::from_secs(4);
            if !keep {
                egui.free_texture(&target.texture);
            }
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resident_avatar_shader_is_valid() {
        shader_module(&shader_source(wgpu::Features::empty())).expect("resident avatar shader");
        let module = naga::front::wgsl::parse_str(include_str!("shaders/combat_preview_bounds.wgsl")).expect("bounds shader");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .expect("bounds shader validates");
    }

    #[test]
    fn resident_avatar_renders_shared_geometry_and_tracking_masks() {
        use wgpu::util::DeviceExt;
        let _gpu = crate::test_gpu::lock();
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
            return;
        };
        let features =
            wgpu::Features::TEXTURE_BINDING_ARRAY | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
        if !adapter.features().contains(features) {
            eprintln!("no scene texture arrays: skipped");
            return;
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features | (adapter.features() & wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("GPU device");
        let mut writes = crate::writes::GpuWrites::default();
        let textures = crate::textures::TextureTable::new(&device, &mut writes, 256, 64, 1);
        writes.replay(&mut crate::writes::QueueSink(&queue));
        let make = |name, bytes: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(name),
                contents: bytes,
                usage,
            })
        };
        let storage = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("preview smoke storage"),
            size: 4096,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let rec = crate::types::DrawRecord {
            flags: [crate::types::flags::DOUBLE_SIDED, 0, 0, 0],
            ..Default::default()
        };
        let records = make("record", bytemuck::bytes_of(&rec), wgpu::BufferUsages::STORAGE);
        let vertices = [
            crate::types::Vertex::new([0.0, -0.4, -0.8], [1.0, 0.0, 0.0], [0.0, 0.0]),
            crate::types::Vertex::new([0.0, 0.4, -0.8], [1.0, 0.0, 0.0], [1.0, 0.0]),
            crate::types::Vertex::new([0.0, 0.0, 0.8], [1.0, 0.0, 0.0], [0.5, 1.0]),
        ];
        let vertex_buffer = make("resident vertices", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX);
        let skin_buffer = make(
            "resident skin",
            bytemuck::cast_slice(
                &[crate::types::SkinVertex {
                    joints: [0; 4],
                    weights: [0; 4],
                }; 3],
            ),
            wgpu::BufferUsages::VERTEX,
        );
        let index_buffer = make("resident indices", bytemuck::cast_slice(&[0u16, 1, 2]), wgpu::BufferUsages::INDEX);
        let products = crate::skin_products::Products::new(&device);
        let scene = SceneGpu {
            records,
            palettes: storage.clone(),
            dry_avatars: true,
            skin_binds: storage.clone(),
            skin_products: products.frame(),
            prev_models: storage.clone(),
            prev_palettes: storage.clone(),
            records_key: (0, 0),
            faces: storage.clone(),
            face_count: 1,
            objects: storage.clone(),
            object_count: 1,
            joint_boxes: storage.clone(),
            record_slots: 1,
            textures: textures.bind_group.clone(),
            vertices: vertex_buffer,
            skin: skin_buffer,
            indices: index_buffer,
        };
        let entries: Vec<_> = (0..7)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: match binding {
                    0 => wgpu::ShaderStages::VERTEX_FRAGMENT,
                    6 => wgpu::ShaderStages::FRAGMENT,
                    _ => wgpu::ShaderStages::VERTEX,
                },
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene record layout"),
            entries: &entries,
        });
        let records = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene records"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene.records.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: storage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: storage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: storage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: storage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: scene.skin_products.vertex_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: storage.as_entire_binding(),
                },
            ],
        });
        let shared = Shared {
            scene: &scene,
            records: &records,
            records_layout: &layout,
            textures_layout: &textures.layout,
        };
        let pipelines = Pipelines::new(&device, &shared).expect("preview pipelines");
        let mut egui = egui_wgpu::Renderer::new(&device, wgpu::TextureFormat::Rgba8UnormSrgb, Default::default());
        let mut target = Target::new(&device, &mut egui, &pipelines, [128, 128]);
        let region = Region {
            id: egui::Id::new("shared smoke"),
            avatar: Avatar {
                faces: vec![AvatarFace {
                    draw: DrawCmd {
                        index_count: 3,
                        first_index: 0,
                        base_vertex: 0,
                        record: 0,
                        bounds: [0.0; 4],
                    },
                    blended: false,
                }]
                .into(),
                origin: Vec3::ZERO,
                to_stage: Mat4::IDENTITY,
                revision: 1,
            },
            view: View {
                camera_override: Some(StageCamera {
                    eye: Vec3::X * 3.0,
                    target: Vec3::ZERO,
                    fov_y: 0.75,
                    floor_travel: None,
                }),
                tracking: Some(super::super::TrackingPreview {
                    avatar_bounds: [Vec3::new(0.0, -0.4, -0.8), Vec3::new(0.0, 0.4, 0.8)],
                    obstacle_part: Some(0),
                    obstacle_center: Vec3::new(0.5, 0.0, -0.4),
                    meters_per_unit: 1.0,
                    thickness: 1.0,
                    distance: 10.0,
                    hatch_depth: 1.0,
                    fade_depth: 4.0,
                    intensity: 1.0,
                    avatar_color: [1.0, 0.0, 0.0, 1.0],
                    grid_color: [0.0, 1.0, 0.0, 1.0],
                    show_grid: true,
                }),
                ..Default::default()
            },
            wall: Some(Wall {
                min: Vec3::new(0.4, -1.0, -0.8),
                max: Vec3::new(0.5, 1.0, 0.0),
                texture: None,
            }),
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        target.draw(&device, &queue, &mut encoder, &pipelines, &shared, &region);
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).expect("preview GPU work");
    }
}
