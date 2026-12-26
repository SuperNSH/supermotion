use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::error::{Error, Result};
use crate::path::Lens;
use crate::path::bvh::Bvh;
use crate::refraction::attenuation_ratio;
use crate::scene::{AlphaMode, Environment, Light, LightKind, Material, PathTrace, Scene, rect_area_basis};
use crate::world::World;

const ENV_NONE: u32 = 0;
const ENV_STUDIO: u32 = 1;
const ENV_SUNSET: u32 = 2;
const ENV_NIGHT: u32 = 3;

const LIGHT_SUN: u32 = 0;
const LIGHT_POINT: u32 = 1;
const LIGHT_SPOT: u32 = 2;
const LIGHT_RECT: u32 = 3;

const ALPHA_OPAQUE: u32 = 0;
const ALPHA_MASK: u32 = 1;
const ALPHA_BLEND: u32 = 2;

const MAT_FLAG_DOUBLE_SIDED: u32 = 1;
const MAT_FLAG_UNLIT: u32 = 2;
const MAT_FLAG_HAS_CLIP: u32 = 4;
const MAT_FLAG_SOLID: u32 = 8;

const WORKGROUP: u32 = 8;
const STORAGE_BUFFERS: u32 = 8;
// why: Windows TDR resets the GPU if a single compute submission runs past roughly 2 s.
const MAX_SAMPLES_PER_SUBMIT: u32 = 16;
const MAX_ROWS_PER_SUBMIT: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct GpuPathParams {
    pub width: u32,
    pub height: u32,
    pub row_offset: u32,
    pub row_count: u32,
    pub start_sample: u32,
    pub sample_count: u32,
    pub bounces: u32,
    pub seed: u32,
    pub light_count: u32,
    pub hemisphere_count: u32,
    pub env_kind: u32,
    pub has_background: u32,
    pub env_intensity: f32,
    pub env_cos: f32,
    pub env_sin: f32,
    pub ortho: u32,
    pub eye: [f32; 4],
    pub forward: [f32; 4],
    pub right: [f32; 4],
    pub up: [f32; 4],
    pub spread_near_far: [f32; 4],
    pub focus_radius_aperture: [f32; 4],
    pub background: [f32; 4],
    pub ambient: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBvhNode {
    low: [f32; 3],
    first: u32,
    high: [f32; 3],
    count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuBvhTri {
    a: [f32; 3],
    tri_idx: u32,
    b: [f32; 3],
    pad0: u32,
    c: [f32; 3],
    pad1: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuFace {
    v0: u32,
    v1: u32,
    v2: u32,
    material: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuVertex {
    position: [f32; 4],
    normal: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuMaterial {
    color: [f32; 4],
    emissive: [f32; 4],
    specular_color: [f32; 4],
    attenuation_color: [f32; 4],
    sheen_color: [f32; 4],
    clip_plane: [f32; 4],
    pbr0: [f32; 4],
    pbr1: [f32; 4],
    coat_sheen: [f32; 4],
    flags_alpha: [u32; 4],
    alpha_cutoff: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuLight {
    position: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    radiance: [f32; 4],
    params: [f32; 4],
    cone_distance: [f32; 4],
    kind_shadow: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuHemisphere {
    up: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
}

pub(crate) fn device_supports(device: &wgpu::Device) -> bool {
    let limits = device.limits();
    limits.max_storage_buffers_per_shader_stage >= STORAGE_BUFFERS
        && limits.max_compute_invocations_per_workgroup >= WORKGROUP * WORKGROUP
        && limits.max_compute_workgroup_size_x >= WORKGROUP
        && limits.max_compute_workgroup_size_y >= WORKGROUP
        && limits.max_storage_buffer_binding_size >= 16
}

pub(crate) fn frame_fits(device: &wgpu::Device, (width, height): (u32, u32)) -> bool {
    let Some(bytes) = u64::from(width).checked_mul(u64::from(height)).and_then(|n| n.checked_mul(16)) else {
        return false;
    };
    bytes <= device.limits().max_storage_buffer_binding_size
}

pub(crate) fn can_trace(scene: &Scene, materials: &[Material], settings: PathTrace) -> bool {
    if settings.denoise || settings.caustics {
        return false;
    }
    if scene.env_map.is_some() || !scene.gobos.is_empty() {
        return false;
    }
    if scene.background_environment {
        return false;
    }
    for material in materials {
        if material.texture.is_some()
            || material.normal_map.is_some()
            || material.roughness_map.is_some()
            || material.emissive_map.is_some()
            || material.ao_map.is_some()
            || material.surface_maps.is_some()
        {
            return false;
        }
    }
    true
}

fn env_kind(env: Environment) -> u32 {
    match env {
        Environment::None => ENV_NONE,
        Environment::Studio => ENV_STUDIO,
        Environment::Sunset => ENV_SUNSET,
        Environment::Night => ENV_NIGHT,
    }
}

fn pack_material(material: &Material) -> GpuMaterial {
    let mut flags = 0u32;
    if material.double_sided {
        flags |= MAT_FLAG_DOUBLE_SIDED;
    }
    if material.unlit {
        flags |= MAT_FLAG_UNLIT;
    }
    if material.clip_plane.is_some() {
        flags |= MAT_FLAG_HAS_CLIP;
    }
    if material.transmission > 0.0 && material.thickness > 0.0 {
        flags |= MAT_FLAG_SOLID;
    }
    let (alpha_mode, alpha_cutoff) = match material.alpha_mode {
        AlphaMode::Opaque => (ALPHA_OPAQUE, 0.0),
        AlphaMode::Mask { cutoff } => (ALPHA_MASK, cutoff),
        AlphaMode::Auto | AlphaMode::Blend => (ALPHA_BLEND, 0.0),
    };
    let ratio = attenuation_ratio(material.attenuation_distance);
    GpuMaterial {
        color: material.color.to_array(),
        emissive: material.emissive.extend(material.emissive_from_color).to_array(),
        specular_color: material.specular_color.extend(0.0).to_array(),
        attenuation_color: material.attenuation_color.extend(ratio).to_array(),
        sheen_color: material.sheen_color.extend(0.0).to_array(),
        clip_plane: material.clip_plane.unwrap_or(Vec4::ZERO).to_array(),
        pbr0: [material.metalness, material.roughness, material.specular, material.ior],
        pbr1: [material.transmission, 0.0, 0.0, 0.0],
        coat_sheen: [material.clearcoat, material.clearcoat_roughness, material.sheen, material.sheen_roughness],
        flags_alpha: [flags, alpha_mode, 0, 0],
        alpha_cutoff: [alpha_cutoff, 0.0, 0.0, 0.0],
    }
}

fn pack_lights(lights: &[Light]) -> Result<(Vec<GpuLight>, Vec<GpuHemisphere>, Vec3)> {
    let mut gpu_lights = Vec::new();
    let mut hemispheres = Vec::new();
    let mut ambient = Vec3::ZERO;
    for light in lights {
        let radiance = light.color * light.intensity;
        let cast = u32::from(light.cast_shadow);
        match light.kind {
            LightKind::Ambient => ambient += radiance,
            LightKind::Hemisphere { ground_color } => {
                let up = (light.position - light.target).normalize_or(Vec3::Y);
                hemispheres.push(GpuHemisphere {
                    up: up.extend(0.0).to_array(),
                    sky: radiance.extend(0.0).to_array(),
                    ground: (ground_color * light.intensity).extend(0.0).to_array(),
                });
            }
            LightKind::Directional => {
                let to_light = (light.position - light.target).normalize_or(Vec3::Y);
                gpu_lights.push(GpuLight {
                    position: [0.0; 4],
                    forward: to_light.extend(0.0).to_array(),
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [0.0; 4],
                    kind_shadow: [LIGHT_SUN, cast, 0, 0],
                });
            }
            LightKind::Point => {
                let (dist, has_dist) = light.distance.map_or((0.0, 0.0), |d| (d, 1.0));
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: [0.0; 4],
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [0.0, 0.0, dist, has_dist],
                    kind_shadow: [LIGHT_POINT, cast, 0, 0],
                });
            }
            LightKind::Spot { cone_degrees } => {
                let (cos_outer, cos_inner) = light.cone_cosines(cone_degrees);
                let axis = (light.target - light.position).normalize_or(Vec3::NEG_Y);
                let (dist, has_dist) = light.distance.map_or((0.0, 0.0), |d| (d, 1.0));
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: axis.extend(0.0).to_array(),
                    right: [0.0; 4],
                    up: [0.0; 4],
                    radiance: radiance.extend(0.0).to_array(),
                    params: [0.0; 4],
                    cone_distance: [cos_outer, cos_inner, dist, has_dist],
                    kind_shadow: [LIGHT_SPOT, cast, 0, 0],
                });
            }
            LightKind::RectArea { .. } => {
                let (right, up, forward, half_width, half_height) = rect_area_basis(light)?;
                gpu_lights.push(GpuLight {
                    position: light.position.extend(0.0).to_array(),
                    forward: forward.extend(0.0).to_array(),
                    right: right.extend(0.0).to_array(),
                    up: up.extend(0.0).to_array(),
                    radiance: radiance.extend(0.0).to_array(),
                    params: [half_width, half_height, 0.0, 0.0],
                    cone_distance: [0.0; 4],
                    kind_shadow: [LIGHT_RECT, cast, 0, 0],
                });
            }
        }
    }
    Ok((gpu_lights, hemispheres, ambient))
}

fn storage_buffer<T: Pod + Zeroable>(device: &wgpu::Device, label: &str, items: &[T]) -> wgpu::Buffer {
    let sentinel = [T::zeroed()];
    let slice = if items.is_empty() { &sentinel } else { items };
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents: bytemuck::cast_slice(slice),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

pub(crate) struct GpuPathTracer {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl GpuPathTracer {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("supermotion-3d path tracer"),
            source: wgpu::ShaderSource::Wgsl(include_str!("path.wgsl").into()),
        });
        let storage_entry = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("supermotion-3d path tracer"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage_entry(1, true),
                storage_entry(2, true),
                storage_entry(3, true),
                storage_entry(4, true),
                storage_entry(5, true),
                storage_entry(6, true),
                storage_entry(7, true),
                storage_entry(8, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("supermotion-3d path tracer"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("supermotion-3d path tracer"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_trace"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { layout, pipeline }
    }

    pub(crate) fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world: &World,
        materials: &[Material],
        scene: &Scene,
        lens: &Lens,
        (width, height): (u32, u32),
        settings: PathTrace,
    ) -> Result<Vec<[f32; 4]>> {
        let faces: Vec<GpuFace> = world
            .parts
            .iter()
            .flat_map(|part| {
                world.corners[part.corners.clone()].iter().map(|&[v0, v1, v2]| GpuFace {
                    v0,
                    v1,
                    v2,
                    material: part.material,
                })
            })
            .collect();
        let bvh = Bvh::new(
            faces
                .iter()
                .map(|face| {
                    [
                        world.positions[face.v0 as usize],
                        world.positions[face.v1 as usize],
                        world.positions[face.v2 as usize],
                    ]
                })
                .collect(),
        );
        let bvh_nodes: Vec<GpuBvhNode> = bvh
            .nodes()
            .iter()
            .map(|node| GpuBvhNode {
                low: node.low.to_array(),
                first: node.first,
                high: node.high.to_array(),
                count: node.count,
            })
            .collect();
        let bvh_tris: Vec<GpuBvhTri> = bvh
            .triangles()
            .iter()
            .map(|tri| GpuBvhTri {
                a: tri.a.to_array(),
                tri_idx: tri.id,
                b: (tri.a + tri.ab).to_array(),
                pad0: 0,
                c: (tri.a + tri.ac).to_array(),
                pad1: 0,
            })
            .collect();
        let vertices: Vec<GpuVertex> = (0..world.positions.len() as u32)
            .map(|index| {
                let v = world.vertex(index);
                GpuVertex {
                    position: v.world.extend(0.0).to_array(),
                    normal: v.normal.extend(0.0).to_array(),
                    color: v.color.to_array(),
                }
            })
            .collect();
        let gpu_materials: Vec<GpuMaterial> = materials.iter().map(pack_material).collect();
        let (gpu_lights, hemispheres, ambient) = pack_lights(&scene.lights)?;

        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| Error::new("Scene3D: path trace frame size overflow"))?;
        let accum_bytes = (pixel_count * std::mem::size_of::<[f32; 4]>()) as u64;
        let accum = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d path accum"),
            size: accum_bytes.max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d path readback"),
            size: accum_bytes.max(16),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let params_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("supermotion-3d path params"),
            size: std::mem::size_of::<GpuPathParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let nodes_buf = storage_buffer(device, "supermotion-3d path bvh nodes", &bvh_nodes);
        let tris_buf = storage_buffer(device, "supermotion-3d path bvh tris", &bvh_tris);
        let faces_buf = storage_buffer(device, "supermotion-3d path faces", &faces);
        let verts_buf = storage_buffer(device, "supermotion-3d path vertices", &vertices);
        let mats_buf = storage_buffer(device, "supermotion-3d path materials", &gpu_materials);
        let lights_buf = storage_buffer(device, "supermotion-3d path lights", &gpu_lights);
        let hemi_buf = storage_buffer(device, "supermotion-3d path hemispheres", &hemispheres);

        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("supermotion-3d path tracer"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: nodes_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: tris_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: faces_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: verts_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: mats_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: lights_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: hemi_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 8, resource: accum.as_entire_binding() },
            ],
        });

        let (has_bg, bg) = match scene.background {
            Some(color) => (1u32, (color.truncate() * color.w).extend(color.w).to_array()),
            None => (0u32, [0.0; 4]),
        };

        let mut start_sample = 0u32;
        while start_sample < settings.samples {
            let sample_count = (settings.samples - start_sample).min(MAX_SAMPLES_PER_SUBMIT);
            let mut row_offset = 0u32;
            while row_offset < height {
                let row_count = (height - row_offset).min(MAX_ROWS_PER_SUBMIT);
                let params = GpuPathParams {
                    width,
                    height,
                    row_offset,
                    row_count,
                    start_sample,
                    sample_count,
                    bounces: settings.bounces,
                    seed: settings.seed,
                    light_count: gpu_lights.len() as u32,
                    hemisphere_count: hemispheres.len() as u32,
                    env_kind: env_kind(scene.environment),
                    has_background: has_bg,
                    env_intensity: scene.env_intensity.max(0.0),
                    env_cos: scene.env_rotation.cos(),
                    env_sin: scene.env_rotation.sin(),
                    ortho: u32::from(lens.ortho),
                    eye: lens.eye.extend(0.0).to_array(),
                    forward: lens.forward.extend(0.0).to_array(),
                    right: lens.right.extend(0.0).to_array(),
                    up: lens.up.extend(0.0).to_array(),
                    spread_near_far: [lens.spread.x, lens.spread.y, lens.near, lens.far],
                    focus_radius_aperture: [lens.focus, lens.radius, lens.aperture, 0.0],
                    background: bg,
                    ambient: ambient.extend(0.0).to_array(),
                };
                queue.write_buffer(&params_buf, 0, bytemuck::bytes_of(&params));
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("supermotion-3d path tracer"),
                });
                {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("supermotion-3d path tracer"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.dispatch_workgroups(width.div_ceil(WORKGROUP), row_count.div_ceil(WORKGROUP), 1);
                }
                queue.submit([encoder.finish()]);
                row_offset += row_count;
            }
            start_sample += sample_count;
        }

        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("supermotion-3d path copy") });
        encoder.copy_buffer_to_buffer(&accum, 0, &readback, 0, accum_bytes);
        let submission = queue.submit([encoder.finish()]);
        let slice = readback.slice(..accum_bytes);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |status| {
            let _ = sender.send(status);
        });
        device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map_err(|error| Error::new(format!("Scene3D: path trace readback poll failed: {error}")))?;
        receiver
            .recv()
            .map_err(|_| Error::new("Scene3D: path trace readback channel closed"))?
            .map_err(|error| Error::new(format!("Scene3D: path trace readback failed: {error}")))?;
        let data = slice
            .get_mapped_range()
            .map_err(|error| Error::new(format!("Scene3D: path trace readback map failed: {error}")))?;
        let raw: &[[f32; 4]] = bytemuck::cast_slice(&data);
        let weight = 1.0 / settings.samples as f32;
        let out = raw.iter().map(|pixel| pixel.map(|channel| channel * weight)).collect();
        drop(data);
        readback.unmap();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::path::Random;

    fn u64_add_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        let lo = a[0].wrapping_add(b[0]);
        let carry = u32::from(lo < a[0]);
        [lo, a[1].wrapping_add(b[1]).wrapping_add(carry)]
    }

    fn u64_xor_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        [a[0] ^ b[0], a[1] ^ b[1]]
    }

    fn u64_shr_limbs(a: [u32; 2], shift: u32) -> [u32; 2] {
        if shift == 0 {
            return a;
        }
        if shift >= 32 {
            return [a[1] >> (shift - 32), 0];
        }
        [(a[0] >> shift) | (a[1] << (32 - shift)), a[1] >> shift]
    }

    fn mul32_wide_limbs(a: u32, b: u32) -> [u32; 2] {
        let a0 = a & 0xffff;
        let a1 = a >> 16;
        let b0 = b & 0xffff;
        let b1 = b >> 16;
        let p00 = a0.wrapping_mul(b0);
        let p01 = a0.wrapping_mul(b1);
        let p10 = a1.wrapping_mul(b0);
        let p11 = a1.wrapping_mul(b1);
        let mid = (p00 >> 16).wrapping_add(p01 & 0xffff).wrapping_add(p10 & 0xffff);
        let lo = (p00 & 0xffff) | (mid << 16);
        let hi = p11.wrapping_add(p01 >> 16).wrapping_add(p10 >> 16).wrapping_add(mid >> 16);
        [lo, hi]
    }

    fn u64_mul_limbs(a: [u32; 2], b: [u32; 2]) -> [u32; 2] {
        let p = mul32_wide_limbs(a[0], b[0]);
        let hi = p[1].wrapping_add(a[0].wrapping_mul(b[1])).wrapping_add(a[1].wrapping_mul(b[0]));
        [p[0], hi]
    }

    fn wgsl_mix(value: [u32; 2]) -> [u32; 2] {
        let m1 = [0x1CE4_E5B9, 0xBF58_476D];
        let m2 = [0x1331_11EB, 0x94D0_49BB];
        let v = u64_mul_limbs(u64_xor_limbs(value, u64_shr_limbs(value, 30)), m1);
        let v = u64_mul_limbs(u64_xor_limbs(v, u64_shr_limbs(v, 27)), m2);
        u64_xor_limbs(v, u64_shr_limbs(v, 31))
    }

    fn wgsl_rng_new(seed: u32, pixel: u32, sample: u32) -> [u32; 2] {
        let s = wgsl_mix([seed, 0]);
        wgsl_mix(u64_xor_limbs(s, [sample, pixel]))
    }

    fn wgsl_rng_next(state: &mut [u32; 2]) -> f32 {
        *state = u64_add_limbs(*state, [0x7F4A_7C15, 0x9E37_79B9]);
        let mixed = wgsl_mix(*state);
        (mixed[1] >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    #[test]
    fn wgsl_u32_pair_rng_matches_cpu_u64_rng() {
        for seed in [0u32, 7, 42, u32::MAX] {
            for pixel in [0u32, 13, 1920 * 540 + 960] {
                for sample in [0u32, 1, 63] {
                    let mut cpu = Random::new(seed, pixel, sample);
                    let mut gpu = wgsl_rng_new(seed, pixel, sample);
                    for step in 0..32 {
                        assert_eq!(
                            wgsl_rng_next(&mut gpu).to_bits(),
                            cpu.next().to_bits(),
                            "seed={seed} pixel={pixel} sample={sample} step={step}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn gpu_path_struct_sizes_match_wgsl_layout() {
        assert_eq!(std::mem::size_of::<GpuPathParams>(), 192);
        assert_eq!(std::mem::size_of::<GpuBvhNode>(), 32);
        assert_eq!(std::mem::size_of::<GpuBvhTri>(), 48);
        assert_eq!(std::mem::size_of::<GpuFace>(), 16);
        assert_eq!(std::mem::size_of::<GpuVertex>(), 48);
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 176);
        assert_eq!(std::mem::size_of::<GpuLight>(), 128);
        assert_eq!(std::mem::size_of::<GpuHemisphere>(), 48);
    }

    #[test]
    fn can_trace_rejects_unsupported_features() {
        let scene = Scene::default();
        let plain = [Material::default()];
        let base = PathTrace::default();
        assert!(can_trace(&scene, &plain, base));
        assert!(!can_trace(&scene, &plain, PathTrace { denoise: true, ..base }));
        assert!(!can_trace(&scene, &plain, PathTrace { caustics: true, ..base }));
        let bg_env = Scene { background_environment: true, ..Scene::default() };
        assert!(!can_trace(&bg_env, &plain, base));
    }
}
