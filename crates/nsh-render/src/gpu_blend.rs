use std::sync::{Arc, OnceLock, atomic::AtomicU8};

use crate::{
    blend::{LINEAR_TO_SRGB, SRGB_TO_LINEAR},
    gpu_context::{QueueSync, SharedGpuContext},
};

pub(crate) const BATCH: usize = 16;
const WORKGROUP_X: u32 = 16;
const WORKGROUP_Y: u32 = 4;
const CLEAR: u32 = 1;
const TO_PIXELS: u32 = 2;
#[cfg(any(target_os = "macos", target_os = "linux", test))]
const TO_TARGET: u32 = 4;
const TO_YUV: u32 = 8;
const YUV_PLANAR: u32 = 16;
const PARAMS_BYTES: u64 = 96;
const DUMMY_BYTES: u64 = 16;
const MAX_CACHED_GROUPS: usize = 8;

struct Pipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    srgb_to_linear: wgpu::Buffer,
    linear_to_srgb: wgpu::Buffer,
}

pub(crate) struct BlendBuffers {
    size: (u32, u32),
    sums: wgpu::Buffer,
    sums_full: bool,
    pixels: wgpu::Buffer,
    readback: [wgpu::Buffer; 2],
    pixels_full: bool,
    yuv: wgpu::Buffer,
    yuv_readback: [wgpu::Buffer; 2],
    yuv_full: bool,
    map_state: [Arc<AtomicU8>; 2],
    slot: usize,
    last_slot: usize,
    params: wgpu::Buffer,
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(crate) target: wgpu::Texture,
    target_view: wgpu::TextureView,
    groups: Vec<(Vec<wgpu::Texture>, wgpu::BindGroup)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resolve {
    Pixels,
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    Target,
    Yuv {
        planar: bool,
    },
}

pub(crate) struct Batch<'a> {
    pub(crate) frames: &'a [wgpu::Texture],
    pub(crate) weights: &'a [u32],
    pub(crate) total: u32,
    pub(crate) first: bool,
    pub(crate) resolve: Option<Resolve>,
}

fn srgb_to_linear_words() -> Vec<u32> {
    SRGB_TO_LINEAR.iter().map(|&level| u32::from(level)).collect()
}

fn linear_to_srgb_words() -> Vec<u32> {
    LINEAR_TO_SRGB.as_chunks::<4>().0.iter().map(|bytes| u32::from_le_bytes(*bytes)).collect()
}

fn pipeline(shared: &SharedGpuContext) -> &'static Pipeline {
    static PIPELINE: OnceLock<Pipeline> = OnceLock::new();
    PIPELINE.get_or_init(|| {
        let built = build_pipeline(shared.device(), shared.queue(), shared.wgpu_pipeline_cache());
        shared.save_wgpu_pipeline_cache();
        built
    })
}

fn build_pipeline(device: &wgpu::Device, queue: &wgpu::Queue, cache: Option<&wgpu::PipelineCache>) -> Pipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nsh blend"),
        source: wgpu::ShaderSource::Wgsl(include_str!("gpu_blend.wgsl").into()),
    });
    let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let storage = |read_only| wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let uniform = || wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    let mut entries: Vec<_> = (0..BATCH as u32)
        .map(|binding| {
            entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        })
        .collect();
    entries.extend([
        entry(16, storage(false)),
        entry(17, uniform()),
        entry(18, uniform()),
        entry(19, storage(true)),
        entry(20, storage(false)),
        entry(
            21,
            wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: wgpu::TextureFormat::Rgba8Unorm,
                view_dimension: wgpu::TextureViewDimension::D2,
            },
        ),
        entry(22, storage(false)),
    ]);
    let layout = device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("nsh blend"), entries: &entries });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nsh blend"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("nsh blend"),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache,
    });
    // why: wgpu's create_buffer_init panics when the device is lost, and a queue write does not.
    let table = |label, words: &[u32], usage| {
        let bytes: &[u8] = bytemuck::cast_slice(words);
        let buffer = make_buffer(device, label, bytes.len() as u64, usage | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&buffer, 0, bytes);
        buffer
    };
    let srgb_to_linear = table("nsh blend srgb_to_linear", &srgb_to_linear_words(), wgpu::BufferUsages::UNIFORM);
    let linear_to_srgb = table("nsh blend linear_to_srgb", &linear_to_srgb_words(), wgpu::BufferUsages::STORAGE);
    Pipeline { pipeline, layout, srgb_to_linear, linear_to_srgb }
}

fn make_buffer(device: &wgpu::Device, label: &str, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes, usage, mapped_at_creation: false })
}

fn buffers<'a>(
    device: &wgpu::Device,
    held: &'a mut Option<BlendBuffers>,
    size: (u32, u32),
    need_sums: bool,
    need_pixels: bool,
    need_yuv: bool,
) -> &'a mut BlendBuffers {
    let pixels = u64::from(size.0) * u64::from(size.1);
    let yuv_bytes = pixels * 3 / 2;
    if held.as_ref().is_none_or(|buffers| buffers.size != size) {
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("nsh blend target"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        *held = Some(BlendBuffers {
            size,
            sums: make_buffer(
                device,
                "nsh blend sums",
                if need_sums { pixels * 16 } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE,
            ),
            sums_full: need_sums,
            pixels: make_buffer(
                device,
                "nsh blend pixels",
                if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: [
                make_buffer(
                    device,
                    "nsh blend readback 0",
                    if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
                make_buffer(
                    device,
                    "nsh blend readback 1",
                    if need_pixels { pixels * 4 } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
            ],
            pixels_full: need_pixels,
            yuv: make_buffer(
                device,
                "nsh blend yuv",
                if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ),
            yuv_readback: [
                make_buffer(
                    device,
                    "nsh blend yuv readback 0",
                    if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
                make_buffer(
                    device,
                    "nsh blend yuv readback 1",
                    if need_yuv { yuv_bytes } else { DUMMY_BYTES },
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
            ],
            yuv_full: need_yuv,
            map_state: [
                Arc::new(AtomicU8::new(crate::gpu_lane::MAP_PENDING)),
                Arc::new(AtomicU8::new(crate::gpu_lane::MAP_PENDING)),
            ],
            slot: 0,
            last_slot: 0,
            params: make_buffer(
                device,
                "nsh blend params",
                PARAMS_BYTES,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            #[cfg(any(target_os = "macos", target_os = "linux", test))]
            target,
            target_view,
            groups: Vec::new(),
        });
    }
    let buffers = held.as_mut().expect("the buffers were just made");
    if need_sums && !buffers.sums_full {
        buffers.sums = make_buffer(device, "nsh blend sums", pixels * 16, wgpu::BufferUsages::STORAGE);
        buffers.sums_full = true;
        buffers.groups.clear();
    }
    if need_pixels && !buffers.pixels_full {
        buffers.pixels = make_buffer(
            device,
            "nsh blend pixels",
            pixels * 4,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        buffers.readback = [
            make_buffer(
                device,
                "nsh blend readback 0",
                pixels * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            make_buffer(
                device,
                "nsh blend readback 1",
                pixels * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
        ];
        buffers.pixels_full = true;
        buffers.groups.clear();
    }
    if need_yuv && !buffers.yuv_full {
        buffers.yuv =
            make_buffer(device, "nsh blend yuv", yuv_bytes, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        buffers.yuv_readback = [
            make_buffer(
                device,
                "nsh blend yuv readback 0",
                yuv_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            make_buffer(
                device,
                "nsh blend yuv readback 1",
                yuv_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
        ];
        buffers.yuv_full = true;
        buffers.groups.clear();
    }
    buffers
}

impl BlendBuffers {
    fn group(&mut self, device: &wgpu::Device, pipeline: &Pipeline, frames: &[wgpu::Texture]) -> &wgpu::BindGroup {
        if let Some(index) = self.groups.iter().position(|(cached, _)| cached.as_slice() == frames) {
            return &self.groups[index].1;
        }
        let views: Vec<_> =
            (0..BATCH).map(|index| frames[index.min(frames.len() - 1)].create_view(&Default::default())).collect();
        let mut entries: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(binding, view)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: wgpu::BindingResource::TextureView(view),
            })
            .collect();
        entries.extend([
            wgpu::BindGroupEntry { binding: 16, resource: self.sums.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 17, resource: self.params.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 18, resource: pipeline.srgb_to_linear.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 19, resource: pipeline.linear_to_srgb.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 20, resource: self.pixels.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 21, resource: wgpu::BindingResource::TextureView(&self.target_view) },
            wgpu::BindGroupEntry { binding: 22, resource: self.yuv.as_entire_binding() },
        ]);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh blend"),
            layout: &pipeline.layout,
            entries: &entries,
        });
        if self.groups.len() >= MAX_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push((frames.to_vec(), group));
        &self.groups.last().expect("group inserted").1
    }
}

pub(crate) fn blend(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    batch: &Batch<'_>,
    waits: &mut Vec<QueueSync>,
) -> Result<(Option<wgpu::SubmissionIndex>, Option<QueueSync>), String> {
    let Some(first) = batch.frames.first() else {
        return Err("a blend batch has no frames".to_owned());
    };
    if batch.frames.len() > BATCH || batch.weights.len() != batch.frames.len() || batch.total == 0 {
        return Err(format!("a blend batch of {} frames does not fit", batch.frames.len()));
    }
    let (width, height) = (first.width(), first.height());
    let (device, queue) = (shared.device(), shared.queue());
    let pipeline = pipeline(shared);
    let need_sums = !batch.first || batch.resolve.is_none();
    let need_pixels = batch.resolve == Some(Resolve::Pixels);
    let need_yuv = matches!(batch.resolve, Some(Resolve::Yuv { .. }));
    if need_yuv && !crate::gpu_yuv::fits(width, height) {
        return Err(format!("a {width}x{height} blend does not fit a 4:2:0 buffer"));
    }
    let buffers = buffers(device, held, (width, height), need_sums, need_pixels, need_yuv);
    let flags = (u32::from(batch.first) * CLEAR)
        | match batch.resolve {
            Some(Resolve::Pixels) => TO_PIXELS,
            #[cfg(any(target_os = "macos", target_os = "linux", test))]
            Some(Resolve::Target) => TO_TARGET,
            Some(Resolve::Yuv { planar: true }) => TO_YUV | YUV_PLANAR,
            Some(Resolve::Yuv { planar: false }) => TO_YUV,
            None => 0,
        };
    let mut words = [0u32; PARAMS_BYTES as usize / 4];
    words[..5].copy_from_slice(&[width, height, batch.frames.len() as u32, flags, batch.total]);
    words[8..8 + batch.weights.len()].copy_from_slice(batch.weights);
    queue.write_buffer(&buffers.params, 0, bytemuck::cast_slice(&words));
    let group = buffers.group(device, pipeline, batch.frames);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh blend") });
    {
        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh blend"), timestamp_writes: None });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(width.div_ceil(WORKGROUP_X), height.div_ceil(WORKGROUP_Y), 1);
    }
    if need_pixels || need_yuv {
        let slot = buffers.slot;
        buffers.last_slot = slot;
        buffers.slot = (slot + 1) % 2;
        if need_pixels {
            encoder.copy_buffer_to_buffer(&buffers.pixels, 0, &buffers.readback[slot], 0, None);
        }
        if need_yuv {
            encoder.copy_buffer_to_buffer(&buffers.yuv, 0, &buffers.yuv_readback[slot], 0, None);
        }
    }
    let (submission, signal) = shared.submit_wgpu(encoder.finish(), waits, batch.resolve.is_none());
    Ok((batch.resolve.map(|_| submission), signal))
}

pub(crate) fn read_pixels(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    read_buffer(shared, held, false, submission, out)
}

pub(crate) fn read_yuv(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    read_buffer(shared, held, true, submission, out)
}

fn read_buffer(
    shared: &SharedGpuContext,
    held: &mut Option<BlendBuffers>,
    yuv: bool,
    submission: wgpu::SubmissionIndex,
    out: &mut [u8],
) -> Result<(), String> {
    let Some(buffers) = held.as_ref() else {
        return Err("no blend was resolved".to_owned());
    };
    let slot = buffers.last_slot;
    let readback = if yuv { &buffers.yuv_readback[slot] } else { &buffers.readback[slot] };
    if out.len() as u64 != readback.size() {
        return Err(format!("a {}x{} blend does not fit {} bytes", buffers.size.0, buffers.size.1, out.len()));
    }
    let read = crate::gpu_lane::read_mapped(
        shared.device(),
        readback,
        &buffers.map_state[slot],
        submission,
        "the blended frame",
        out,
    );
    // why: a failed read can leave the readback mapped, and the next frame's copy into a mapped buffer is invalid.
    if read.is_err() {
        *held = None;
    } else {
        readback.unmap();
    }
    read
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{blend, gpu::SHARED_TEXTURE_USAGES};

    #[test]
    fn a_lost_device_does_not_panic_the_pipeline_build() {
        let Ok((_, device, queue)) =
            crate::gpu::open_device(crate::gpu::NO_ADAPTER, |adapter| wgpu::DeviceDescriptor {
                required_limits: crate::gpu::device_limits(adapter.limits()),
                ..Default::default()
            })
        else {
            return;
        };
        device.on_uncaptured_error(std::sync::Arc::new(|_| {}));
        device.destroy();
        build_pipeline(&device, &queue, None);
    }

    fn premul_texel(r: u8, g: u8, b: u8, a: u8) -> [u8; 4] {
        let scale = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        [scale(r), scale(g), scale(b), a]
    }

    fn cpu_from_premul(frames: &[Vec<u8>], weights: &[u32], total: u32) -> Vec<u8> {
        let len = frames[0].len();
        let mut sums = vec![0u32; len];
        for (frame, &weight) in frames.iter().zip(weights) {
            let mut straight = vec![0u8; len];
            for (src, dst) in frame.as_chunks::<4>().0.iter().zip(straight.as_chunks_mut::<4>().0.iter_mut()) {
                let a = u32::from(src[3]);
                for c in 0..3 {
                    dst[c] = (u32::from(src[c]) * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
                }
                dst[3] = src[3];
            }
            blend::accumulate(&straight, weight, &mut sums, false);
        }
        let mut out = vec![0u8; len];
        blend::resolve(&sums, total, &mut out);
        out
    }

    fn upload_frame(shared: &SharedGpuContext, width: u32, height: u32, rgba: &[u8]) -> wgpu::Texture {
        let tex = shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("blend test"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        shared.queue().write_texture(
            tex.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        tex
    }

    #[test]
    fn a_16_frame_batch_blends_in_one_dispatch_matching_cpu_for_opaque_and_translucent_pixels() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        assert_eq!(BATCH, 16);
        let (width, height) = (16u32, 8u32);
        let mut raw_frames = Vec::new();
        let mut textures = Vec::new();
        let weights: Vec<u32> = (1..=16).map(|i| (i % 4) + 1).collect();
        let total: u32 = weights.iter().sum();
        for f in 0..16u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = match (x + y + f) % 5 {
                        0 => 0,
                        1 | 2 => 255,
                        3 => 128,
                        _ => ((x * 19 + f * 13) & 255) as u8,
                    };
                    let r = ((x * 17 + f * 29) & 255) as u8;
                    let g = ((y * 31 + f * 11) & 255) as u8;
                    let b = (((x + y) * 23 + f * 7) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
            raw_frames.push(rgba);
        }
        let expected = cpu_from_premul(&raw_frames, &weights, total);
        let mut held = None;
        let batch = Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Pixels) };
        let sub = super::blend(shared, &mut held, &batch, &mut Vec::new()).expect("blend 1").0.expect("submission");
        let mut out_a = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub, &mut out_a).expect("read 1");
        assert_eq!(out_a, expected);

        let sub2 = super::blend(shared, &mut held, &batch, &mut Vec::new()).expect("blend 2").0.expect("submission");
        let mut out_b = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub2, &mut out_b).expect("read 2");
        assert_eq!(out_b, expected);
    }

    #[test]
    fn multi_batch_over_16_frames_matches_cpu_blend() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let count = 20usize;
        let weights: Vec<u32> = (0..count).map(|i| (i as u32 % 3) + 1).collect();
        let total: u32 = weights.iter().sum();
        let mut raw_frames = Vec::new();
        let mut textures = Vec::new();
        for f in 0..count as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + f) % 3 == 0 { 255 } else { ((y * 37 + f * 17) & 255) as u8 };
                    let r = ((x * 23 + f * 13) & 255) as u8;
                    let g = ((y * 19 + f * 7) & 255) as u8;
                    let b = (((x + y) * 11 + f * 31) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
            raw_frames.push(rgba);
        }
        let expected = cpu_from_premul(&raw_frames, &weights, total);
        let mut held = None;
        let first = Batch { frames: &textures[..BATCH], weights: &weights[..BATCH], total, first: true, resolve: None };
        let (_, sig) = super::blend(shared, &mut held, &first, &mut Vec::new()).expect("batch 1");
        if let Some(sig) = sig {
            let _ = shared.device().poll(wgpu::PollType::wait_indefinitely());
            shared.destroy_sync(sig);
        }
        let second = Batch {
            frames: &textures[BATCH..],
            weights: &weights[BATCH..],
            total,
            first: false,
            resolve: Some(Resolve::Pixels),
        };
        let sub = super::blend(shared, &mut held, &second, &mut Vec::new()).expect("batch 2").0.expect("submission");
        let mut out = vec![0u8; (width * height * 4) as usize];
        read_pixels(shared, &mut held, sub, &mut out).expect("read");
        assert_eq!(out, expected);
    }

    #[test]
    fn fused_yuv_matches_separate_target_blend_and_yuv_pass_for_partial_workgroups() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (24u32, 10u32);
        let weights = [1u32, 2, 3, 2];
        let total: u32 = weights.iter().sum();
        let mut textures = Vec::new();
        for f in 0..weights.len() as u32 {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    let a = if (x + y + f).is_multiple_of(3) { 255 } else { ((x * 29 + y * 13 + f * 7) & 255) as u8 };
                    let r = ((x * 17 + f * 23) & 255) as u8;
                    let g = ((y * 31 + f * 11) & 255) as u8;
                    let b = (((x + y) * 19 + f * 5) & 255) as u8;
                    rgba.extend_from_slice(&premul_texel(r, g, b, a));
                }
            }
            textures.push(upload_frame(shared, width, height, &rgba));
        }
        let mut held = None;
        let mut yuv_held = None;
        let len = (width * height * 3 / 2) as usize;
        for planar in [false, true] {
            let target_batch =
                Batch { frames: &textures, weights: &weights, total, first: true, resolve: Some(Resolve::Target) };
            super::blend(shared, &mut held, &target_batch, &mut Vec::new()).expect("target blend");
            let target = held.as_ref().expect("buffers").target.clone();
            let mut expected = vec![0u8; len];
            crate::gpu_yuv::convert(shared, &mut yuv_held, &target, planar, &mut Vec::new(), &mut expected)
                .expect("yuv pass");

            let fused_batch = Batch {
                frames: &textures,
                weights: &weights,
                total,
                first: true,
                resolve: Some(Resolve::Yuv { planar }),
            };
            let sub = super::blend(shared, &mut held, &fused_batch, &mut Vec::new())
                .expect("fused blend")
                .0
                .expect("submission");
            let mut fused = vec![0u8; len];
            read_yuv(shared, &mut held, sub, &mut fused).expect("read fused yuv");
            assert_eq!(fused, expected, "planar={planar}");
        }
    }
}
