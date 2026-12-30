use std::sync::OnceLock;

use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

use super::{RADIANCE, extent};
use crate::noise::{self, TABLE_SIDE};
use crate::volume::{DEFAULT_FIRE_GLOW, MAX_FIRE_COLORS, Marched, Rays, VolumeKind};

pub(super) const VOLUME_BYTES: usize = 304;

pub(super) fn uniform(rays: &Rays, volume: &Marched) -> [u8; VOLUME_BYTES] {
    let flag = if rays.ortho { 1.0 } else { 0.0 };
    let kind = match volume.kind {
        VolumeKind::Cloud => 0u32,
        VolumeKind::Smoke => 1,
        VolumeKind::Fire => 2,
    };
    let vectors = [
        rays.eye.extend(flag),
        rays.forward.extend(rays.near),
        rays.right.extend(rays.far),
        rays.up.extend(0.0),
        volume.stretch.extend(volume.density),
        volume.offset.extend(volume.time),
        volume.to_light.extend(0.0),
        volume.light.extend(0.0),
        volume.ambient.extend(0.0),
    ];
    let floats = Mat4::to_cols_array(&volume.inverse).into_iter().chain(vectors.iter().flat_map(|v| v.to_array()));
    let (count, stops, brightness) =
        volume.ramp.map_or((0, [Vec3::ZERO; MAX_FIRE_COLORS], volume.glow / DEFAULT_FIRE_GLOW), |ramp| {
            (ramp.count(), ramp.stops(), volume.glow)
        });
    let colors = std::iter::once(volume.albedo.extend(brightness)).chain(stops.map(|stop| stop.extend(0.0)));
    let words = floats
        .map(f32::to_bits)
        .chain([kind, volume.steps, count, 0])
        .chain(colors.flat_map(|color| color.to_array()).map(f32::to_bits));
    let mut out = [0u8; VOLUME_BYTES];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    out
}

#[derive(Default)]
pub(super) struct VolumeState {
    buffer: Option<(wgpu::Buffer, u64)>,
    group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    staging: Vec<u8>,
}

pub(super) struct VolumePass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    noise: OnceLock<wgpu::TextureView>,
    stride: u64,
}

impl VolumePass {
    pub(super) fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(1);
        let stride = (VOLUME_BYTES as u64).next_multiple_of(alignment);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d volume"),
            source: wgpu::ShaderSource::Wgsl(include_str!("volume.wgsl").into()),
        });
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let texture = |sample_type, view_dimension| wgpu::BindingType::Texture {
            sample_type,
            view_dimension,
            multisampled: false,
        };
        let buffer = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: wgpu::BufferSize::new(VOLUME_BYTES as u64),
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d volume"),
            entries: &[
                entry(0, buffer),
                entry(1, texture(wgpu::TextureSampleType::Depth, wgpu::TextureViewDimension::D2)),
                entry(2, texture(wgpu::TextureSampleType::Float { filterable: false }, wgpu::TextureViewDimension::D3)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d volume"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("supermotion-3d volume"),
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
                entry_point: Some("fs_volume"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: RADIANCE,
                    blend: Some(over),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache,
        });
        Self { layout, pipeline, noise: OnceLock::new(), stride }
    }

    fn noise(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> &wgpu::TextureView {
        self.noise.get_or_init(|| {
            let side = TABLE_SIDE as u32;
            let size = wgpu::Extent3d { depth_or_array_layers: side, ..extent(side, side) };
            device
                .create_texture_with_data(
                    queue,
                    &wgpu::TextureDescriptor {
                        label: Some("supermotion-3d noise"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D3,
                        format: wgpu::TextureFormat::R32Float,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    },
                    wgpu::util::TextureDataOrder::LayerMajor,
                    bytemuck::cast_slice(noise::table()),
                )
                .create_view(&Default::default())
        })
    }

    pub(super) fn encode(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        state: &mut VolumeState,
        volumes: &[[u8; VOLUME_BYTES]],
        depth: &wgpu::TextureView,
        radiance: &wgpu::TextureView,
    ) {
        if volumes.is_empty() {
            return;
        }
        let noise = self.noise(device, queue);
        let stride = self.stride as usize;
        let needed = volumes.len() as u64 * self.stride;
        if state.buffer.as_ref().is_none_or(|(_, cap)| *cap < needed) {
            let cap = needed.checked_next_power_of_two().unwrap_or(needed).max(self.stride);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("supermotion-3d volume"),
                size: cap,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            state.buffer = Some((buffer, cap));
            state.group = None;
        }
        let buffer = state.buffer.as_ref().expect("volume buffer allocated").0.clone();
        let total_bytes = needed as usize;
        state.staging.resize(total_bytes, 0);
        for (index, contents) in volumes.iter().enumerate() {
            let start = index * stride;
            state.staging[start..start + VOLUME_BYTES].copy_from_slice(contents);
        }
        queue.write_buffer(&buffer, 0, &state.staging[..total_bytes]);
        let group = match &state.group {
            Some((held, cached)) if held == depth => cached.clone(),
            _ => {
                let built = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("supermotion-3d volume"),
                    layout: &self.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &buffer,
                                offset: 0,
                                size: wgpu::BufferSize::new(VOLUME_BYTES as u64),
                            }),
                        },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(depth) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(noise) },
                    ],
                });
                state.group = Some((depth.clone(), built.clone()));
                built
            }
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("supermotion-3d volume"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: radiance,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        for index in 0..volumes.len() {
            let offset = (index as u64 * self.stride) as u32;
            pass.set_bind_group(0, &group, &[offset]);
            pass.draw(0..3, 0..1);
        }
    }
}
