use super::mesh::{Mesh, Vertex};
use super::wave_vol::VolumeData;
use slint::{wgpu_30::wgpu::*, Image};
use util::DeviceExt;

const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth24Plus;
const DEPTH_1X: TextureFormat = TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;

pub(super) struct DrawInput<'a> {
    pub mesh: &'a Mesh,
    pub horiz_map: &'a Image,
    pub vert_map: &'a Image,
    /// 0 = no floor/side wall overlay, 1 = floor overlay, 2 = side wall X-slice overlay, 3 = side wall Y-slice overlay.
    pub surface_map_mode: f32,
    pub volume: Option<(&'a VolumeData, f32)>,
    pub dark: bool,
    pub dpi: f32,
}

struct Targets {
    size: Extent3d,
    color: TextureView,
    depth: TextureView,
    depth_1x: TextureView,
    resolve: TextureView,
    image: Image,
}

impl Targets {
    fn new(device: &Device, size: Extent3d) -> Self {
        let texture = |format, sample_count, usage| {
            device.create_texture(&TextureDescriptor {
                label: Some("Room viewport"),
                size,
                mip_level_count: 1,
                sample_count,
                dimension: TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let draw = TextureUsages::RENDER_ATTACHMENT;
        let target = texture(COLOR, 1, draw | TextureUsages::TEXTURE_BINDING);
        let depth_1x = texture(DEPTH_1X, 1, draw | TextureUsages::TEXTURE_BINDING);
        Self {
            size,
            color: texture(COLOR, SAMPLES, draw).create_view(&Default::default()),
            depth: texture(DEPTH, SAMPLES, draw).create_view(&Default::default()),
            depth_1x: depth_1x.create_view(&Default::default()),
            resolve: target.create_view(&Default::default()),
            image: Image::try_from(target).expect("RGBA8 room render target"),
        }
    }
}

pub(super) struct Renderer {
    pipeline: RenderPipeline,
    slice_pipeline: RenderPipeline,
    depth_pipeline: RenderPipeline,
    volume_pipeline: RenderPipeline,
    vertices: Buffer,
    slice_vertices: Buffer,
    uniforms: Buffer,
    vol_uniforms: Buffer,
    sampler: Sampler,
    horiz_map: Texture,
    vert_map: Texture,
    last_horiz: Image,
    last_vert: Image,
    bindings: BindGroup,
    volume_tex: Texture,
    volume_dims: (u32, u32, u32),
    last_vol_id: u64,
    vol_bindings: Option<BindGroup>,
    targets: Option<Targets>,
}

fn vertex_buffer(device: &Device, label: &str, bytes: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some(label),
        size: bytes.max(256).next_power_of_two(),
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn map_texture(device: &Device, label: &str, width: u32, height: u32) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some(label),
        size: Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: COLOR,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn volume_texture(device: &Device, width: u32, height: u32, depth: u32) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("3D wave volume"),
        size: Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: depth.max(1) },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D3,
        format: COLOR,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn room_bindings(
    device: &Device,
    pipeline: &RenderPipeline,
    uniforms: &Buffer,
    horiz_map: &Texture,
    vert_map: &Texture,
    sampler: &Sampler,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("Room materials"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&horiz_map.create_view(&Default::default())),
            },
            BindGroupEntry { binding: 2, resource: BindingResource::Sampler(sampler) },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::TextureView(&vert_map.create_view(&Default::default())),
            },
        ],
    })
}

fn volume_bindings(
    device: &Device,
    pipeline: &RenderPipeline,
    uniforms: &Buffer,
    volume_tex: &Texture,
    sampler: &Sampler,
    depth_1x: &TextureView,
) -> BindGroup {
    device.create_bind_group(&BindGroupDescriptor {
        label: Some("3D wave volume bindings"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&volume_tex.create_view(&Default::default())),
            },
            BindGroupEntry { binding: 2, resource: BindingResource::Sampler(sampler) },
            BindGroupEntry { binding: 3, resource: BindingResource::TextureView(depth_1x) },
        ],
    })
}

const VERTEX_ATTRS: [VertexAttribute; 3] = vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];
const DEPTH_VERTEX_ATTRS: [VertexAttribute; 2] = [
    VertexAttribute { format: VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    VertexAttribute { format: VertexFormat::Float32x3, offset: 24, shader_location: 2 },
];

fn vertex_layout() -> VertexBufferLayout<'static> {
    VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRS,
    }
}

fn depth_vertex_layout() -> VertexBufferLayout<'static> {
    VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: VertexStepMode::Vertex,
        attributes: &DEPTH_VERTEX_ATTRS,
    }
}

impl Renderer {
    pub fn new(device: &Device) -> Self {
        let room_mod = device.create_shader_module(include_wgsl!("room.wgsl"));
        let vol_mod = device.create_shader_module(include_wgsl!("volume.wgsl"));

        let room_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Room layout"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 3,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let room_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Room pipeline layout"),
            bind_group_layouts: &[Some(&room_bgl)],
            immediate_size: 0,
        });

        let make_room_pipeline = |label, depth_write| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&room_pl),
                vertex: VertexState {
                    module: &room_mod,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(vertex_layout())],
                },
                primitive: PrimitiveState::default(),
                depth_stencil: Some(DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(depth_write),
                    depth_compare: Some(CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: MultisampleState { count: SAMPLES, ..Default::default() },
                fragment: Some(FragmentState {
                    module: &room_mod,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState {
                        format: COLOR,
                        blend: Some(BlendState::ALPHA_BLENDING),
                        write_mask: ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let pipeline = make_room_pipeline("SweepSpot room", true);
        let slice_pipeline = make_room_pipeline("SweepSpot cutting planes", false);

        let depth_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("SweepSpot 1x depth"),
            layout: Some(&room_pl),
            vertex: VertexState {
                module: &room_mod,
                entry_point: Some("vs_depth"),
                compilation_options: Default::default(),
                buffers: &[Some(depth_vertex_layout())],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: Some(DepthStencilState {
                format: DEPTH_1X,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: MultisampleState::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });

        let volume_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("SweepSpot 3D wave volume"),
            layout: None,
            vertex: VertexState {
                module: &vol_mod,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &vol_mod,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format: COLOR,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let uniforms = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("Room camera"),
            contents: &[0; 80],
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        });
        let vol_uniforms = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("Volume uniforms"),
            contents: &[0; 96],
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            ..Default::default()
        });
        let horiz_map = map_texture(device, "Horizontal map", 1, 1);
        let vert_map = map_texture(device, "Vertical map", 1, 1);
        let bindings = room_bindings(device, &pipeline, &uniforms, &horiz_map, &vert_map, &sampler);
        let volume_tex = volume_texture(device, 1, 1, 1);

        Self {
            pipeline,
            slice_pipeline,
            depth_pipeline,
            volume_pipeline,
            vertices: vertex_buffer(device, "Room mesh", 65536),
            slice_vertices: vertex_buffer(device, "Cutting planes mesh", 4096),
            uniforms,
            vol_uniforms,
            sampler,
            horiz_map,
            vert_map,
            last_horiz: Image::default(),
            last_vert: Image::default(),
            bindings,
            volume_tex,
            volume_dims: (1, 1, 1),
            last_vol_id: 0,
            vol_bindings: None,
            targets: None,
        }
    }

    /// Release MSAA/depth/resolve GPU textures while keeping compiled shader pipelines resident.
    pub(super) fn release_targets(&mut self) {
        self.targets = None;
    }

    fn upload_2d(
        device: &Device,
        queue: &Queue,
        tex: &mut Texture,
        last: &mut Image,
        image: &Image,
        label: &str,
    ) -> bool {
        if *image == *last {
            return false;
        }
        *last = image.clone();
        let Some(pixels) = image.to_rgba8() else {
            return false;
        };
        let (width, height) = (pixels.width(), pixels.height());
        if width == 0 || height == 0 {
            return false;
        }
        let mut recreated = false;
        if tex.width() != width || tex.height() != height {
            *tex = map_texture(device, label, width, height);
            recreated = true;
        }
        queue.write_texture(
            tex.as_image_copy(),
            pixels.as_bytes(),
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            tex.size(),
        );
        recreated
    }

    fn upload_volume(&mut self, device: &Device, queue: &Queue, data: &VolumeData) -> bool {
        if data.id == self.last_vol_id {
            return false;
        }
        self.last_vol_id = data.id;
        let (w, h, d) = data.dims;
        if w == 0 || h == 0 || d == 0 {
            return false;
        }
        let mut recreated = false;
        if self.volume_dims != data.dims {
            self.volume_tex = volume_texture(device, w, h, d);
            self.volume_dims = data.dims;
            recreated = true;
        }
        queue.write_texture(
            self.volume_tex.as_image_copy(),
            &data.rgba8,
            TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            self.volume_tex.size(),
        );
        recreated
    }

    pub fn draw(&mut self, device: &Device, queue: &Queue, input: DrawInput<'_>) -> Image {
        let r1 = Self::upload_2d(
            device,
            queue,
            &mut self.horiz_map,
            &mut self.last_horiz,
            input.horiz_map,
            "Horizontal map",
        );
        let r2 =
            Self::upload_2d(device, queue, &mut self.vert_map, &mut self.last_vert, input.vert_map, "Vertical map");
        if r1 || r2 {
            self.bindings =
                room_bindings(device, &self.pipeline, &self.uniforms, &self.horiz_map, &self.vert_map, &self.sampler);
        }

        let mesh = input.mesh;
        let size = mesh.projection.size;
        let scale = input
            .dpi
            .min(2560. / size.max_element())
            .min(device.limits().max_texture_dimension_2d as f32 / size.max_element());
        let dims = (size * scale).round().as_uvec2();
        let extent = Extent3d { width: dims.x.max(1), height: dims.y.max(1), depth_or_array_layers: 1 };
        let mut targets_recreated = false;
        if self.targets.as_ref().is_none_or(|t| t.size != extent) {
            self.targets = Some(Targets::new(device, extent));
            self.vol_bindings = None;
            targets_recreated = true;
        }

        let mut vol_recreated = false;
        if let Some((vol_data, _)) = input.volume {
            vol_recreated = self.upload_volume(device, queue, vol_data);
        }
        if (targets_recreated || vol_recreated || self.vol_bindings.is_none()) && input.volume.is_some() {
            let targets = self.targets.as_ref().unwrap();
            self.vol_bindings = Some(volume_bindings(
                device,
                &self.volume_pipeline,
                &self.vol_uniforms,
                &self.volume_tex,
                &self.sampler,
                &targets.depth_1x,
            ));
        }

        let targets = self.targets.as_ref().unwrap();

        let mut data = [0f32; 20];
        data[..16].copy_from_slice(&mesh.projection.matrix.to_cols_array());
        data[16] = mesh.room.width as f32;
        data[17] = mesh.room.length as f32;
        data[18] = input.surface_map_mode;
        data[19] = mesh.room.max_height() as f32;
        queue.write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&data));

        let bytes = bytemuck::cast_slice(&mesh.vertices);
        if self.vertices.size() < bytes.len() as u64 {
            self.vertices = vertex_buffer(device, "Room mesh", bytes.len() as u64);
        }
        queue.write_buffer(&self.vertices, 0, bytes);

        if !mesh.slices.is_empty() {
            let sbytes = bytemuck::cast_slice(&mesh.slices);
            if self.slice_vertices.size() < sbytes.len() as u64 {
                self.slice_vertices = vertex_buffer(device, "Cutting planes mesh", sbytes.len() as u64);
            }
            queue.write_buffer(&self.slice_vertices, 0, sbytes);
        }

        if let Some((_, phase)) = input.volume {
            let inv = mesh.projection.matrix.inverse();
            let mut vdata = [0f32; 24];
            vdata[..16].copy_from_slice(&inv.to_cols_array());
            vdata[16] = mesh.room.width as f32;
            vdata[17] = mesh.room.length as f32;
            vdata[18] = mesh.room.max_height() as f32;
            vdata[19] = phase;
            vdata[20] = extent.width as f32;
            vdata[21] = extent.height as f32;
            vdata[22] = if input.dark { 1.0 } else { 0.0 };
            queue.write_buffer(&self.vol_uniforms, 0, bytemuck::cast_slice(&vdata));
        }

        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("Room cutaway"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &targets.color,
                    depth_slice: None,
                    resolve_target: Some(&targets.resolve),
                    ops: Operations { load: LoadOp::Clear(Color::TRANSPARENT), store: StoreOp::Discard },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &targets.depth,
                    depth_ops: Some(Operations { load: LoadOp::Clear(1.), store: StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..mesh.vertices.len() as u32, 0..1);

            if !mesh.slices.is_empty() {
                pass.set_pipeline(&self.slice_pipeline);
                pass.set_bind_group(0, &self.bindings, &[]);
                pass.set_vertex_buffer(0, self.slice_vertices.slice(..));
                pass.draw(0..mesh.slices.len() as u32, 0..1);
            }
        }

        if input.volume.is_some() {
            {
                let mut dpass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("Room 1x depth"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                        view: &targets.depth_1x,
                        depth_ops: Some(Operations { load: LoadOp::Clear(1.), store: StoreOp::Store }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                dpass.set_pipeline(&self.depth_pipeline);
                dpass.set_bind_group(0, &self.bindings, &[]);
                dpass.set_vertex_buffer(0, self.vertices.slice(..));
                dpass.draw(0..mesh.vertices.len() as u32, 0..1);
            }
            if let Some(vbind) = &self.vol_bindings {
                let mut vpass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("3D wave volume"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &targets.resolve,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations { load: LoadOp::Load, store: StoreOp::Store },
                    })],
                    depth_stencil_attachment: None,
                    ..Default::default()
                });
                vpass.set_pipeline(&self.volume_pipeline);
                vpass.set_bind_group(0, vbind, &[]);
                vpass.draw(0..3, 0..1);
            }
        }

        queue.submit([encoder.finish()]);
        targets.image.clone()
    }
}
