#[cfg(any(target_os = "linux", test))]
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock, atomic::AtomicU8};

use crate::gpu_context::{QueueSync, SharedGpuContext};

const WORKGROUP_X: u32 = 16;
const WORKGROUP_Y: u32 = 4;
pub(crate) const BLOCK_WIDTH: u32 = 8;
const MAX_CACHED_GROUPS: usize = 16;

struct Converter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

#[cfg(any(target_os = "macos", test))]
struct BiplanarConverter {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

#[cfg(any(target_os = "linux", test))]
pub(crate) struct ExternalYuv {
    frame: wgpu::Buffer,
    params: (u32, u32, u32),
}

pub(crate) struct YuvBuffers {
    size: (u32, u32),
    planar: Option<bool>,
    planes: wgpu::Buffer,
    readback: [wgpu::Buffer; 2],
    map_state: [Arc<AtomicU8>; 2],
    slot: usize,
    frame: wgpu::Buffer,
    groups: Vec<(wgpu::Texture, wgpu::BindGroup)>,
}

impl YuvBuffers {
    fn group(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &wgpu::Texture,
    ) -> &wgpu::BindGroup {
        if let Some(index) = self.groups.iter().position(|(cached, _)| cached == texture) {
            return &self.groups[index].1;
        }
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nsh yuv"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: self.planes.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: self.frame.as_entire_binding() },
            ],
        });
        if self.groups.len() >= MAX_CACHED_GROUPS {
            self.groups.remove(0);
        }
        self.groups.push((texture.clone(), group));
        &self.groups.last().expect("group inserted").1
    }
}

pub(crate) fn fits(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width.is_multiple_of(BLOCK_WIDTH) && height.is_multiple_of(2)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn fits_biplanar(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width.is_multiple_of(2) && height.is_multiple_of(2)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn biplanar_supported(adapter: &wgpu::Adapter) -> bool {
    if !adapter.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES) {
        return false;
    }
    let y = adapter.get_texture_format_features(wgpu::TextureFormat::R8Unorm).flags;
    let uv = adapter.get_texture_format_features(wgpu::TextureFormat::Rg8Unorm).flags;
    y.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
        && uv.contains(wgpu::TextureFormatFeatureFlags::STORAGE_WRITE_ONLY)
}

fn shader_module(device: &wgpu::Device) -> &'static wgpu::ShaderModule {
    static MODULE: OnceLock<wgpu::ShaderModule> = OnceLock::new();
    MODULE.get_or_init(|| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("nsh yuv"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gpu_yuv.wgsl").into()),
        })
    })
}

fn converter(shared: &SharedGpuContext) -> &'static Converter {
    static CONVERTER: OnceLock<Converter> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        let device = shared.device();
        let module = shader_module(device);
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh yuv"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh yuv"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh yuv"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        Converter { pipeline, layout }
    })
}

#[cfg(any(target_os = "macos", test))]
fn biplanar_converter(shared: &SharedGpuContext) -> &'static BiplanarConverter {
    static CONVERTER: OnceLock<BiplanarConverter> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        let device = shared.device();
        let module = shader_module(device);
        let entry = |binding: u32, ty: wgpu::BindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let storage = |format: wgpu::TextureFormat| wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("nsh yuv biplanar"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(3, storage(wgpu::TextureFormat::R8Unorm)),
                entry(4, storage(wgpu::TextureFormat::Rg8Unorm)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("nsh yuv biplanar"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("nsh yuv biplanar"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("main_biplanar"),
            compilation_options: Default::default(),
            cache: shared.wgpu_pipeline_cache(),
        });
        shared.save_wgpu_pipeline_cache();
        BiplanarConverter { pipeline, layout }
    })
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn encode_biplanar(
    shared: &SharedGpuContext,
    encoder: &mut wgpu::CommandEncoder,
    src: &wgpu::Texture,
    plane_y: &wgpu::Texture,
    plane_uv: &wgpu::Texture,
) -> Result<(), String> {
    if !biplanar_supported(shared.adapter()) {
        return Err("the GPU adapter does not support r8unorm/rg8unorm storage writes".into());
    }
    let (width, height) = (src.width(), src.height());
    if !fits_biplanar(width, height) {
        return Err(format!("a {width}x{height} frame needs even non-zero dimensions for biplanar 4:2:0"));
    }
    if plane_y.format() != wgpu::TextureFormat::R8Unorm || (plane_y.width(), plane_y.height()) != (width, height) {
        return Err(format!("plane_y must be r8unorm {width}x{height}"));
    }
    let (uv_w, uv_h) = (width / 2, height / 2);
    if plane_uv.format() != wgpu::TextureFormat::Rg8Unorm || (plane_uv.width(), plane_uv.height()) != (uv_w, uv_h) {
        return Err(format!("plane_uv must be rg8unorm {uv_w}x{uv_h}"));
    }
    let device = shared.device();
    let converter = biplanar_converter(shared);
    let src_view = src.create_view(&Default::default());
    let y_view = plane_y.create_view(&Default::default());
    let uv_view = plane_uv.create_view(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nsh yuv biplanar"),
        layout: &converter.layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&src_view) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&y_view) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&uv_view) },
        ],
    });
    let mut pass = encoder
        .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv biplanar"), timestamp_writes: None });
    pass.set_pipeline(&converter.pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(uv_w.div_ceil(WORKGROUP_X), uv_h.div_ceil(WORKGROUP_Y), 1);
    Ok(())
}

fn buffers<'a>(device: &wgpu::Device, held: &'a mut Option<YuvBuffers>, size: (u32, u32)) -> &'a mut YuvBuffers {
    if held.as_ref().is_none_or(|buffers| buffers.size != size) {
        let bytes = u64::from(size.0) * u64::from(size.1) * 3 / 2;
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes,
                usage,
                mapped_at_creation: false,
            })
        };
        *held = Some(YuvBuffers {
            size,
            planar: None,
            planes: buffer("nsh yuv planes", wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC),
            readback: [
                buffer("nsh yuv readback 0", wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
                buffer("nsh yuv readback 1", wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            ],
            map_state: [
                Arc::new(AtomicU8::new(crate::gpu_lane::MAP_PENDING)),
                Arc::new(AtomicU8::new(crate::gpu_lane::MAP_PENDING)),
            ],
            slot: 0,
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("nsh yuv frame"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            groups: Vec::new(),
        });
    }
    held.as_mut().expect("the buffers were just made")
}

pub(crate) fn convert(
    shared: &SharedGpuContext,
    held: &mut Option<YuvBuffers>,
    texture: &wgpu::Texture,
    planar: bool,
    waits: &mut Vec<QueueSync>,
    out: &mut [u8],
) -> Result<(), String> {
    let (width, height) = (texture.width(), texture.height());
    let (device, queue) = (shared.device(), shared.queue());
    if !fits(width, height) || out.len() as u64 != u64::from(width) * u64::from(height) * 3 / 2 {
        return Err(format!("a {width}x{height} frame does not fit a {} byte 4:2:0 buffer", out.len()));
    }
    let converter = converter(shared);
    let buffers = buffers(device, held, (width, height));
    let slot = buffers.slot;
    buffers.slot = (slot + 1) % 2;
    if buffers.planar != Some(planar) {
        let words = [width, height, u32::from(planar), 0];
        queue.write_buffer(&buffers.frame, 0, bytemuck::cast_slice(&words));
        buffers.planar = Some(planar);
    }
    let group = buffers.group(device, &converter.layout, texture);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv") });
    {
        let mut pass =
            encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv"), timestamp_writes: None });
        pass.set_pipeline(&converter.pipeline);
        pass.set_bind_group(0, group, &[]);
        let blocks = (width / BLOCK_WIDTH, height / 2);
        pass.dispatch_workgroups(blocks.0.div_ceil(WORKGROUP_X), blocks.1.div_ceil(WORKGROUP_Y), 1);
    }
    encoder.copy_buffer_to_buffer(&buffers.planes, 0, &buffers.readback[slot], 0, None);
    let (submission, _) = shared.submit_wgpu(encoder.finish(), waits, false);
    let read = crate::gpu_lane::read_mapped(
        device,
        &buffers.readback[slot],
        &buffers.map_state[slot],
        submission,
        "the YUV frame",
        out,
    );
    // why: a failed read can leave the readback mapped, and the next frame's copy into a mapped buffer is invalid.
    if read.is_err() {
        *held = None;
    } else {
        buffers.readback[slot].unmap();
    }
    read
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn encode_to_external_nv12(
    shared: &SharedGpuContext,
    held: &mut Option<ExternalYuv>,
    texture: &wgpu::Texture,
    dst: &wgpu::Buffer,
    pitch: u32,
    waits: &mut Vec<QueueSync>,
) -> Result<(wgpu::SubmissionIndex, Arc<AtomicBool>), String> {
    let (width, height) = (texture.width(), texture.height());
    if !fits(width, height) || pitch < width || !pitch.is_multiple_of(BLOCK_WIDTH) {
        return Err(format!("a {width}x{height} frame with pitch {pitch} does not fit external NV12"));
    }
    let required = u64::from(pitch) * u64::from(height) * 3 / 2;
    if dst.size() < required {
        return Err(format!("external NV12 buffer is {} bytes, need at least {required}", dst.size()));
    }
    let (device, queue) = (shared.device(), shared.queue());
    let converter = converter(shared);
    let state = held.get_or_insert_with(|| ExternalYuv {
        frame: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nsh yuv ext frame"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        params: (0, 0, 0),
    });
    if state.params != (width, height, pitch) {
        let words = [width, height, 0, pitch];
        queue.write_buffer(&state.frame, 0, bytemuck::cast_slice(&words));
        state.params = (width, height, pitch);
    }
    let view = texture.create_view(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("nsh yuv ext"),
        layout: &converter.layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 1, resource: dst.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: state.frame.as_entire_binding() },
        ],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("nsh yuv ext") });
    {
        let mut pass = encoder
            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("nsh yuv ext"), timestamp_writes: None });
        pass.set_pipeline(&converter.pipeline);
        pass.set_bind_group(0, &group, &[]);
        let blocks = (width / BLOCK_WIDTH, height / 2);
        pass.dispatch_workgroups(blocks.0.div_ceil(WORKGROUP_X), blocks.1.div_ceil(WORKGROUP_Y), 1);
    }
    let done = Arc::new(AtomicBool::new(false));
    let submission = shared.submit_wgpu_tracked(encoder.finish(), waits, Arc::clone(&done));
    Ok((submission, done))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::gpu::SHARED_TEXTURE_USAGES;

    #[test]
    fn cached_bind_group_reuses_entry_and_matches_cpu_yuv_for_planar_and_nv12() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[((x * 17) & 255) as u8, ((y * 31) & 255) as u8, ((x + y) * 9) as u8, 255]);
            }
        }
        let tex = shared.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv test"),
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
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let mut held = None;
        let len = (width * height * 3 / 2) as usize;
        let (mut planar_a, mut planar_b, mut nv12) = (vec![0u8; len], vec![0u8; len], vec![0u8; len]);
        convert(shared, &mut held, &tex, true, &mut Vec::new(), &mut planar_a).expect("planar 1");
        convert(shared, &mut held, &tex, true, &mut Vec::new(), &mut planar_b).expect("planar 2");
        assert_eq!(planar_a, planar_b);
        assert_eq!(held.as_ref().expect("buffers").groups.len(), 1, "reused texture reuses cached bind group");
        convert(shared, &mut held, &tex, false, &mut Vec::new(), &mut nv12).expect("nv12");
        assert_eq!(held.as_ref().expect("buffers").groups.len(), 1);
        let y_len = (width * height) as usize;
        let uv_len = y_len / 4;
        assert_eq!(&planar_a[..y_len], &nv12[..y_len]);
        for i in 0..uv_len {
            assert_eq!(planar_a[y_len + i], nv12[y_len + i * 2]);
            assert_eq!(planar_a[y_len + uv_len + i], nv12[y_len + i * 2 + 1]);
        }
        let luma = |r: i32, g: i32, b: i32| (16 + ((187 * r + 629 * g + 63 * b + 512) >> 10)) as u8;
        for y in 0..height as usize {
            for x in 0..width as usize {
                let p = &rgba[(y * width as usize + x) * 4..];
                assert_eq!(planar_a[y * width as usize + x], luma(p[0] as i32, p[1] as i32, p[2] as i32));
            }
        }
    }

    #[test]
    fn biplanar_output_matches_packed_nv12_bit_for_bit() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        if !biplanar_supported(shared.adapter()) {
            return;
        }
        let _queue = shared.lock_queue();
        let (width, height) = (16u32, 8u32);
        let (uv_w, uv_h) = (width / 2, height / 2);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[((x * 17) & 255) as u8, ((y * 31) & 255) as u8, ((x + y) * 9) as u8, 255]);
            }
        }
        let device = shared.device();
        let queue = shared.queue();
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("yuv biplanar src"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: SHARED_TEXTURE_USAGES,
            view_formats: &[],
        });
        queue.write_texture(
            tex.as_image_copy(),
            &rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        let mut held = None;
        let mut packed = vec![0u8; (width * height * 3 / 2) as usize];
        convert(shared, &mut held, &tex, false, &mut Vec::new(), &mut packed).expect("packed nv12");

        let make_plane = |label, format, w, h| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let plane_y = make_plane("plane y", wgpu::TextureFormat::R8Unorm, width, height);
        let plane_uv = make_plane("plane uv", wgpu::TextureFormat::Rg8Unorm, uv_w, uv_h);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let y_padded = width.div_ceil(align) * align;
        let uv_padded = (uv_w * 2).div_ceil(align) * align;
        let y_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("y readback"),
            size: u64::from(y_padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let uv_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uv readback"),
            size: u64::from(uv_padded * uv_h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("biplanar") });
        encode_biplanar(shared, &mut encoder, &tex, &plane_y, &plane_uv).expect("encode biplanar");
        encoder.copy_texture_to_buffer(
            plane_y.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &y_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(y_padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        encoder.copy_texture_to_buffer(
            plane_uv.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &uv_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(uv_padded),
                    rows_per_image: Some(uv_h),
                },
            },
            wgpu::Extent3d { width: uv_w, height: uv_h, depth_or_array_layers: 1 },
        );
        let submission = queue.submit([encoder.finish()]);
        let (y_tx, y_rx) = mpsc::channel();
        let (uv_tx, uv_rx) = mpsc::channel();
        y_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = y_tx.send(r);
        });
        uv_buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = uv_tx.send(r);
        });
        device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None }).expect("poll");
        y_rx.recv().unwrap().unwrap();
        uv_rx.recv().unwrap().unwrap();
        let y_data = y_buf.slice(..).get_mapped_range().unwrap();
        let uv_data = uv_buf.slice(..).get_mapped_range().unwrap();
        let y_len = (width * height) as usize;
        for row in 0..height as usize {
            let expected = &packed[row * width as usize..(row + 1) * width as usize];
            let actual = &y_data[row * y_padded as usize..row * y_padded as usize + width as usize];
            assert_eq!(actual, expected, "Y mismatch at row {row}");
        }
        for row in 0..uv_h as usize {
            let expected = &packed[y_len + row * width as usize..y_len + (row + 1) * width as usize];
            let actual = &uv_data[row * uv_padded as usize..row * uv_padded as usize + width as usize];
            assert_eq!(actual, expected, "UV mismatch at row {row}");
        }
    }

    #[test]
    fn external_nv12_pitch_matches_packed_nv12_bit_for_bit_and_preserves_padding() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let device = shared.device();
        let queue = shared.queue();
        let mut ext_held = None;
        for (width, height, pitch) in [(16u32, 8u32, 256u32), (24u32, 10u32, 256u32)] {
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                for x in 0..width {
                    rgba.extend_from_slice(&[
                        ((x * 23 + y * 5) & 255) as u8,
                        ((y * 41 + x * 3) & 255) as u8,
                        ((x * 11 + y * 19) & 255) as u8,
                        255,
                    ]);
                }
            }
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("yuv ext src"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: SHARED_TEXTURE_USAGES,
                view_formats: &[],
            });
            queue.write_texture(
                tex.as_image_copy(),
                &rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: Some(height) },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            );
            let mut packed_held = None;
            let mut packed = vec![0u8; (width * height * 3 / 2) as usize];
            convert(shared, &mut packed_held, &tex, false, &mut Vec::new(), &mut packed).expect("packed nv12");

            let ext_bytes = (u64::from(pitch) * u64::from(height) * 3 / 2) as usize;
            let dst = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yuv ext dst"),
                size: ext_bytes as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let sentinel = vec![0xA5u8; ext_bytes];
            queue.write_buffer(&dst, 0, &sentinel);

            let (sub, done) =
                encode_to_external_nv12(shared, &mut ext_held, &tex, &dst, pitch, &mut Vec::new()).expect("ext nv12");
            shared.wait_submission(sub).expect("wait submission");

            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("yuv ext readback"),
                size: ext_bytes as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("yuv ext readback") });
            encoder.copy_buffer_to_buffer(&dst, 0, &readback, 0, None);
            let copy_sub = queue.submit([encoder.finish()]);
            let (tx, rx) = mpsc::channel();
            readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            shared.wait_submission(copy_sub).expect("wait readback");
            assert!(done.load(std::sync::atomic::Ordering::Acquire));
            rx.recv().unwrap().unwrap();
            let actual = readback.slice(..).get_mapped_range().unwrap();

            let w = width as usize;
            let h = height as usize;
            let p = pitch as usize;
            let y_len = w * h;
            let ext_y_len = p * h;
            for row in 0..h {
                assert_eq!(&actual[row * p..row * p + w], &packed[row * w..(row + 1) * w], "Y row {row}");
                assert!(actual[row * p + w..(row + 1) * p].iter().all(|&b| b == 0xA5), "Y padding row {row}");
            }
            for row in 0..h / 2 {
                let ext_start = ext_y_len + row * p;
                let packed_start = y_len + row * w;
                assert_eq!(&actual[ext_start..ext_start + w], &packed[packed_start..packed_start + w], "UV row {row}");
                assert!(actual[ext_start + w..ext_start + p].iter().all(|&b| b == 0xA5), "UV padding row {row}");
            }
        }
    }
}
