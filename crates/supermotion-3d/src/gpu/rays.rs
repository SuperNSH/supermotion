use super::{RADIANCE, TONE_BYTES};
use crate::rays::{Beam, GLOW_RADIUS};

pub(super) const RAYS_BYTES: usize = 32;

pub(super) fn uniform(beam: Beam) -> [u8; RAYS_BYTES] {
    let words = [
        beam.light.x.to_bits(),
        beam.light.y.to_bits(),
        beam.strength.to_bits(),
        beam.decay.to_bits(),
        beam.samples,
        GLOW_RADIUS.to_bits(),
        0,
        0,
    ];
    let mut out = [0u8; RAYS_BYTES];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    out
}

#[derive(Default)]
pub(super) struct RayState {
    tone_buffer: Option<wgpu::Buffer>,
    rays_buffer: Option<wgpu::Buffer>,
    march_group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    add_group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
}

pub(super) struct RayPasses {
    layout: wgpu::BindGroupLayout,
    add_layout: wgpu::BindGroupLayout,
    march: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
    use_immediates: bool,
}

impl RayPasses {
    pub(super) fn new(
        device: &wgpu::Device,
        env_layout: &wgpu::BindGroupLayout,
        max_immediate_size: u32,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Self {
        let use_immediates = max_immediate_size >= RAYS_BYTES as u32;
        let source = if use_immediates {
            let rays_src = include_str!("rays.wgsl").replacen(
                "@group(0) @binding(4) var<uniform> rays: Rays;",
                "var<immediate> rays: Rays;",
                1,
            );
            std::borrow::Cow::Owned(format!("{}{rays_src}", include_str!("tone.wgsl")))
        } else {
            std::borrow::Cow::Borrowed(concat!(include_str!("tone.wgsl"), include_str!("rays.wgsl")))
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d god rays"),
            source: wgpu::ShaderSource::Wgsl(source),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let buffer = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let group_layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("supermotion-3d god rays"),
                entries,
            })
        };
        let layout = if use_immediates {
            group_layout(&[entry(0, buffer), entry(1, texture)])
        } else {
            group_layout(&[entry(0, buffer), entry(1, texture), entry(4, buffer)])
        };
        let add_layout = group_layout(&[entry(5, texture)]);
        let pipeline = |groups: &[Option<&wgpu::BindGroupLayout>], entry_point, blend, immediate_size| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("supermotion-3d god rays"),
                bind_group_layouts: groups,
                immediate_size,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("supermotion-3d god rays"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: RADIANCE,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache,
            })
        };
        let over = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let march = pipeline(
            &[Some(&layout), Some(env_layout)],
            "fs_rays",
            None,
            if use_immediates { RAYS_BYTES as u32 } else { 0 },
        );
        let add = pipeline(&[Some(&add_layout)], "fs_rays_add", Some(over), 0);
        Self { layout, add_layout, march, add, use_immediates }
    }

    pub(super) fn encode(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        state: &mut RayState,
        (tone, rays): &([u8; TONE_BYTES], [u8; RAYS_BYTES]),
        env: &wgpu::BindGroup,
        radiance: &wgpu::TextureView,
        beams: &wgpu::TextureView,
    ) {
        let tone_buffer = state
            .tone_buffer
            .get_or_insert_with(|| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("supermotion-3d god rays tone"),
                    size: TONE_BYTES as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .clone();
        queue.write_buffer(&tone_buffer, 0, tone);
        let rays_buffer = (!self.use_immediates).then(|| {
            let buffer = state
                .rays_buffer
                .get_or_insert_with(|| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("supermotion-3d god rays"),
                        size: RAYS_BYTES as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .clone();
            queue.write_buffer(&buffer, 0, rays);
            buffer
        });
        let group = |layout, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d god rays"),
                layout,
                entries,
            })
        };
        let march = match &state.march_group {
            Some((held, cached)) if held == radiance => cached.clone(),
            _ => {
                let built = if let Some(rays_buffer) = &rays_buffer {
                    group(
                        &self.layout,
                        &[
                            wgpu::BindGroupEntry { binding: 0, resource: tone_buffer.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                            wgpu::BindGroupEntry { binding: 4, resource: rays_buffer.as_entire_binding() },
                        ],
                    )
                } else {
                    group(
                        &self.layout,
                        &[
                            wgpu::BindGroupEntry { binding: 0, resource: tone_buffer.as_entire_binding() },
                            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(radiance) },
                        ],
                    )
                };
                state.march_group = Some((radiance.clone(), built.clone()));
                built
            }
        };
        let add = match &state.add_group {
            Some((held, cached)) if held == beams => cached.clone(),
            _ => {
                let built = group(
                    &self.add_layout,
                    &[wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(beams) }],
                );
                state.add_group = Some((beams.clone(), built.clone()));
                built
            }
        };
        let passes = [
            (beams, &self.march, &march, Some(env), wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), true),
            (radiance, &self.add, &add, None, wgpu::LoadOp::Load, false),
        ];
        for (view, pipeline, group, env, load, is_march) in passes {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("supermotion-3d god rays"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            if is_march && self.use_immediates {
                pass.set_immediates(0, rays);
            }
            pass.set_bind_group(0, group, &[]);
            if let Some(env) = env {
                pass.set_bind_group(1, env, &[]);
            }
            pass.draw(0..3, 0..1);
        }
    }
}
