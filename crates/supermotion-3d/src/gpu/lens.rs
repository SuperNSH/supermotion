use std::borrow::Cow;
use std::sync::{Mutex, PoisonError};

use glam::Vec2;
use rustc_hash::FxHashMap;

use super::OUTPUT;
use crate::error::Result;
use crate::lens::Bent;
use crate::scene::{LensBend, Output, Scene};

const LENS_BYTES: usize = 48;
const MAX_CACHED_WIDES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct LensKey {
    kind: u8,
    p0: u32,
    p1: u32,
    width: u32,
    height: u32,
    fov_bits: u32,
    ortho: bool,
    nearest: bool,
}

impl LensKey {
    fn new(scene: &Scene, bend: LensBend, (width, height): (u32, u32)) -> Self {
        let (kind, p0, p1) = match bend {
            LensBend::Radial { k1, k2 } => (0, k1.to_bits(), k2.to_bits()),
            LensBend::Panini { amount } => (1, amount.to_bits(), 0),
        };
        Self {
            kind,
            p0,
            p1,
            width,
            height,
            fov_bits: scene.camera.fov_y_degrees.to_bits(),
            ortho: scene.camera.ortho_height.is_some(),
            nearest: scene.output == Output::ObjectId,
        }
    }
}

fn uniform(scene: &Scene, bend: LensBend, wide: (u32, u32), (width, height): (u32, u32)) -> [u8; LENS_BYTES] {
    let half = Vec2::new(width as f32, height as f32) * 0.5;
    let reach = half - 0.5;
    let middle = Vec2::new(wide.0 as f32, wide.1 as f32) * 0.5 - 0.5;
    let focal = half.y / (scene.camera.fov_y_degrees.to_radians() * 0.5).tan();
    let corner_squared = half.length_squared();
    let (kind, p0, p1) = match bend {
        LensBend::Radial { k1, k2 } => (0u32, k1, k2),
        LensBend::Panini { amount } => (1u32, amount, 0.0),
    };
    let nearest = u32::from(scene.output == Output::ObjectId);
    let words = [
        reach.x.to_bits(),
        reach.y.to_bits(),
        middle.x.to_bits(),
        middle.y.to_bits(),
        p0.to_bits(),
        p1.to_bits(),
        focal.to_bits(),
        corner_squared.to_bits(),
        kind,
        nearest,
        0,
        0,
    ];
    let mut out = [0u8; LENS_BYTES];
    for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    out
}

#[derive(Default)]
pub(super) struct LensState {
    buffer: Option<wgpu::Buffer>,
}

pub(super) struct LensPass {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    use_immediates: bool,
    wides: Mutex<FxHashMap<LensKey, (u32, u32)>>,
}

impl LensPass {
    pub(super) fn new(device: &wgpu::Device, max_immediate_size: u32, cache: Option<&wgpu::PipelineCache>) -> Self {
        let use_immediates = max_immediate_size >= LENS_BYTES as u32;
        let source = if use_immediates {
            Cow::Owned(include_str!("lens.wgsl").replacen(
                "@group(0) @binding(1) var<uniform> lens: Lens;",
                "var<immediate> lens: Lens;",
                1,
            ))
        } else {
            Cow::Borrowed(include_str!("lens.wgsl"))
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d lens"),
            source: wgpu::ShaderSource::Wgsl(source),
        });
        let texture = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let buffer = wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let entries: &[wgpu::BindGroupLayoutEntry] = if use_immediates { &[texture] } else { &[texture, buffer] };
        let layout = device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("supermotion-3d lens"), entries });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d lens"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: if use_immediates { LENS_BYTES as u32 } else { 0 },
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("supermotion-3d lens"),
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
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(OUTPUT.into())],
            }),
            multiview_mask: None,
            cache,
        });
        Self { layout, pipeline, use_immediates, wides: Mutex::new(FxHashMap::default()) }
    }

    pub(super) fn wide_for(&self, scene: &Scene, bend: LensBend, size: (u32, u32)) -> Result<(u32, u32)> {
        let key = LensKey::new(scene, bend, size);
        if let Some(&wide) = self.wides.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return Ok(wide);
        }
        let wide = Bent::new(scene, bend, size)?.wide;
        let mut wides = self.wides.lock().unwrap_or_else(PoisonError::into_inner);
        if wides.len() >= MAX_CACHED_WIDES && !wides.contains_key(&key) {
            wides.clear();
        }
        wides.insert(key, wide);
        Ok(wide)
    }

    pub(super) fn encode(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        state: &mut LensState,
        scene: &Scene,
        bend: LensBend,
        wide: (u32, u32),
        size: (u32, u32),
        picture: &wgpu::Texture,
        target: &wgpu::TextureView,
    ) {
        let bytes = uniform(scene, bend, wide, size);
        let picture = picture.create_view(&Default::default());
        let group = if self.use_immediates {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d lens"),
                layout: &self.layout,
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&picture) }],
            })
        } else {
            let buffer = state
                .buffer
                .get_or_insert_with(|| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("supermotion-3d lens"),
                        size: LENS_BYTES as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .clone();
            queue.write_buffer(&buffer, 0, &bytes);
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("supermotion-3d lens"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&picture) },
                    wgpu::BindGroupEntry { binding: 1, resource: buffer.as_entire_binding() },
                ],
            })
        };
        let mut pass = super::fullscreen_pass(encoder, "supermotion-3d lens", target);
        pass.set_pipeline(&self.pipeline);
        if self.use_immediates {
            pass.set_immediates(0, &bytes);
        }
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
