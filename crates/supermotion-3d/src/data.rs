use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::raster::{SideSample, WVertex};
use crate::render::{
    Image, camera_basis, check_material, line_material, line_quads, point_quads, points_material, reflector_plane,
    reflector_quad, sprite_material, sprite_quad,
};
use crate::scene::{AlphaMode, Camera, Material, Mesh, Object, Output, Scene};

const IGNORED_BELOW: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DataShade {
    rows: [Vec4; 3],
    from_normal: bool,
}

impl DataShade {
    pub(crate) fn color(&self, world: Vec3, normal: Vec3) -> Vec3 {
        let point = if self.from_normal { normal } else { world }.extend(1.0);
        Vec3::new(self.rows[0].dot(point), self.rows[1].dot(point), self.rows[2].dot(point))
            .clamp(Vec3::ZERO, Vec3::ONE)
    }

    fn new(camera: &Camera, output: &Output, id: u8) -> Self {
        let (forward, right, up) = camera_basis(camera);
        let flat = |value: f32| Self { rows: [Vec4::new(0.0, 0.0, 0.0, value); 3], from_normal: false };
        match output {
            Output::Color => flat(0.0),
            Output::Depth { near, far } => {
                let scale = 1.0 / (far - near);
                let row = (forward * scale).extend(-(camera.position.dot(forward) + near) * scale);
                Self { rows: [row; 3], from_normal: false }
            }
            Output::Normal => {
                Self { rows: [right, up, -forward].map(|axis| (axis * 0.5).extend(0.5)), from_normal: true }
            }
            Output::ObjectId => flat(f32::from(id) / 255.0),
            Output::Matte { ids } => flat(f32::from(u8::from(ids.contains(&id)))),
        }
    }

    #[cfg(feature = "gpu")]
    fn shader(&self, disc: bool, cutoff: f32) -> crate::scene::ShaderMaterial {
        static SOURCE: std::sync::OnceLock<Arc<str>> = std::sync::OnceLock::new();
        let source = SOURCE.get_or_init(|| Arc::from(WGSL)).clone();
        let mut shader = crate::scene::ShaderMaterial::new(source);
        shader.uniforms[..3].copy_from_slice(&self.rows);
        let flag = |on: bool| f32::from(u8::from(on));
        shader.uniforms[3] = Vec4::new(flag(self.from_normal), flag(disc), cutoff, 0.0);
        shader
    }
}

#[cfg(feature = "gpu")]
pub(crate) const MAX_SIDE_TARGETS: usize = (crate::scene::MAX_SHADER_UNIFORMS - 1) / 3;

#[cfg(feature = "gpu")]
fn joined_shader(shades: &[DataShade], disc: bool, cutoff: f32) -> crate::scene::ShaderMaterial {
    static SOURCE: std::sync::OnceLock<Arc<str>> = std::sync::OnceLock::new();
    let source = SOURCE.get_or_init(|| Arc::from(JOINED_WGSL)).clone();
    let mut shader = crate::scene::ShaderMaterial::new(source);
    let mut from_normal = 0u8;
    for (index, shade) in shades.iter().enumerate() {
        shader.uniforms[index * 3..index * 3 + 3].copy_from_slice(&shade.rows);
        from_normal |= u8::from(shade.from_normal) << index;
    }
    let count = shades.len() as u8;
    shader.uniforms[MAX_SIDE_TARGETS * 3] =
        Vec4::new(f32::from(from_normal), f32::from(u8::from(disc)), cutoff, f32::from(count));
    shader.side_targets = count;
    shader
}

#[cfg(feature = "gpu")]
const JOINED_WGSL: &str = "var<private> sides: array<vec4f, 5>;

fn shade_custom(input: CustomInput) -> vec4f {
    let flags = params.u[15];
    var alpha = input.color.w * sample_map(input.uv).w;
    if flags.y != 0.0 {
        let edge = clamp((0.5 - length(input.uv - vec2f(0.5))) / (0.5 - 0.32), 0.0, 1.0);
        alpha *= edge * edge * (3.0 - 2.0 * edge);
    }
    if alpha < flags.z {
        discard;
    }
    for (var i = 0u; i < u32(flags.w); i = i + 1u) {
        let from_normal = ((u32(flags.x) >> i) & 1u) != 0u;
        let point = vec4f(select(input.world, input.normal, from_normal), 1.0);
        let row = 3u * i;
        let value = vec3f(dot(params.u[row], point), dot(params.u[row + 1u], point), dot(params.u[row + 2u], point));
        sides[i] = vec4f(clamp(value, vec3f(0.0), vec3f(1.0)), 1.0);
    }
    return sides[0];
}
";

#[cfg(feature = "gpu")]
const WGSL: &str = "fn shade_custom(input: CustomInput) -> vec4f {
    let flags = params.u[3];
    var alpha = input.color.w * sample_map(input.uv).w;
    if flags.y != 0.0 {
        let edge = clamp((0.5 - length(input.uv - vec2f(0.5))) / (0.5 - 0.32), 0.0, 1.0);
        alpha *= edge * edge * (3.0 - 2.0 * edge);
    }
    if alpha < flags.z {
        discard;
    }
    let point = vec4f(select(input.world, input.normal, flags.x != 0.0), 1.0);
    let value = vec3f(dot(params.u[0], point), dot(params.u[1], point), dot(params.u[2], point));
    return vec4f(clamp(value, vec3f(0.0), vec3f(1.0)), 1.0);
}
";

pub(crate) fn data_scene(scene: &Scene, height: u32, gpu: bool) -> Result<Option<Scene>> {
    if scene.output == Output::Color {
        return Ok(None);
    }
    scene.output.check()?;
    flat_scene(scene, std::slice::from_ref(&scene.output), height, gpu).map(Some)
}

#[cfg(feature = "gpu")]
pub(crate) fn joined_scene(scene: &Scene, outputs: &[Output], height: u32) -> Result<Scene> {
    flat_scene(scene, outputs, height, true)
}

fn flat_scene(scene: &Scene, outputs: &[Output], height: u32, gpu: bool) -> Result<Scene> {
    let mut out = Scene {
        camera: scene.camera,
        layout_height: scene.layout_height,
        background: None,
        environment: scene.environment,
        env_map: None,
        background_environment: false,
        env_intensity: scene.env_intensity,
        env_rotation: scene.env_rotation,
        background_rotation: scene.background_rotation,
        background_blurriness: scene.background_blurriness,
        lights: Vec::new(),
        gobos: scene.gobos.clone(),
        shadows: false,
        antialias: samples(&outputs[0], scene.antialias),
        objects: Vec::with_capacity(scene.objects.len()),
        tone_mapping: scene.tone_mapping,
        exposure: 1.0,
        fog: None,
        bloom: None,
        ssao: None,
        dof: None,
        god_rays: None,
        lens: scene.lens,
        post: None,
        motion_blur: None,
        output: outputs[0].clone(),
        outputs: Vec::new(),
        object_ids: Vec::new(),
        path: scene.path,
        output_color_space: scene.output_color_space,
        shadow_map_type: scene.shadow_map_type,
        clip_planes: scene.clip_planes.clone(),
        light_probe_sh: None,
        light_probe_intensity: 1.0,
    };
    let camera = scene.camera;
    let layout_height = scene.layout_height.unwrap_or(height as f32);
    for (index, object) in scene.objects.iter().enumerate() {
        check_material(object)?;
        let id = object_id(scene, index);
        let shades: Vec<DataShade> = outputs.iter().map(|output| DataShade::new(&scene.camera, output, id)).collect();
        let surface = |material: &Material| surface(material, &shades, gpu);
        match object {
            Object::Mesh { mesh, matrix, material } => {
                let material = surface(material)?;
                out.objects.push(Object::Mesh { mesh: mesh.clone(), matrix: *matrix, material });
            }
            Object::InstancedMesh { mesh, matrix, material, instances } => out.objects.push(Object::InstancedMesh {
                mesh: mesh.clone(),
                matrix: *matrix,
                material: surface(material)?,
                instances: instances.clone(),
            }),
            Object::Line { color, .. } | Object::LineSegments { color, .. } => {
                let mut corners = Vec::new();
                line_quads(object, camera.position, |triangle| corners.extend(triangle));
                out.objects.extend(flat_mesh(corners, surface(&line_material(*color))?));
            }
            Object::Points {
                positions,
                colors,
                sizes,
                size,
                color,
                size_attenuation,
                blending,
                texture,
                matrix,
                shader,
                tails,
                ..
            } => {
                if let Some(shader) = shader {
                    return Err(shader.cpu_error());
                }
                let mut corners = Vec::new();
                point_quads(
                    &camera,
                    layout_height,
                    positions,
                    tails,
                    colors,
                    sizes,
                    *size,
                    *size_attenuation,
                    matrix,
                    |triangle, _| corners.extend(triangle),
                );
                out.objects.extend(flat_mesh(corners, surface(&points_material(*color, *blending, texture, 0.0))?));
            }
            Object::Sprite {
                position,
                size,
                center,
                rotation,
                color,
                size_attenuation,
                blending,
                depth_test,
                texture,
                matrix,
                axis_lock_y,
                ..
            } => {
                let mut corners = Vec::new();
                sprite_quad(
                    &camera,
                    layout_height,
                    *position,
                    *size,
                    *center,
                    *rotation,
                    *size_attenuation,
                    *axis_lock_y,
                    matrix,
                    |triangle, _| corners.extend(triangle),
                );
                let material = sprite_material(*color, *blending, *depth_test, texture, 0.0);
                out.objects.extend(flat_mesh(corners, surface(&material)?));
            }
            Object::Reflector { width, depth, matrix, reflectivity, .. } => {
                let (origin, normal, _) = reflector_plane(matrix);
                if *reflectivity > 0.0 && normal.dot(camera.position - origin) > 0.0 {
                    let corners = reflector_quad(*width, *depth, matrix, normal).concat();
                    out.objects.extend(flat_mesh(corners, surface(&Material::default())?));
                }
            }
            Object::ContactShadows { .. } | Object::Volume(_) => {}
        }
    }
    Ok(out)
}

pub(crate) fn samples(output: &Output, antialias: u32) -> u32 {
    if *output == Output::ObjectId { 1 } else { antialias }
}

pub(crate) fn object_id(scene: &Scene, index: usize) -> u8 {
    scene.object_ids.get(index).copied().unwrap_or(0)
}

pub(crate) struct SideSurface {
    pub(crate) material: Material,
    pub(crate) id: u8,
    pub(crate) order: u32,
    pub(crate) loose_normals: bool,
}

impl SideSurface {
    pub(crate) fn new(material: &Material, id: u8, order: usize, loose_normals: bool) -> Self {
        Self { material: silhouette(material), id, order: order as u32, loose_normals }
    }
}

pub(crate) struct SideOutput {
    pub(crate) samples: u32,
    shades: Vec<DataShade>,
}

impl SideOutput {
    pub(crate) fn new(camera: &Camera, antialias: u32, output: &Output) -> Self {
        Self {
            samples: samples(output, antialias),
            shades: (0..=u8::MAX).map(|id| DataShade::new(camera, output, id)).collect(),
        }
    }

    pub(crate) fn color(&self, sample: &SideSample) -> [f32; 4] {
        if !sample.covered {
            return [0.0; 4];
        }
        self.shades[usize::from(sample.id)].color(sample.world, sample.normal).extend(1.0).to_array()
    }
}

fn silhouette(material: &Material) -> Material {
    let clear = material.shadow_catcher.is_some();
    let cutoff = match material.alpha_mode {
        _ if clear => IGNORED_BELOW,
        AlphaMode::Opaque => 0.0,
        AlphaMode::Mask { cutoff } => cutoff,
        AlphaMode::Auto | AlphaMode::Blend => IGNORED_BELOW,
    };
    Material {
        color: if clear { Vec4::ZERO } else { material.color },
        texture: material.texture.clone(),
        triplanar: material.triplanar,
        double_sided: material.double_sided,
        flat_shading: material.flat_shading,
        wireframe: material.wireframe,
        clip_plane: material.clip_plane,
        point_disc: material.point_disc,
        alpha_mode: AlphaMode::Mask { cutoff },
        unlit: true,
        ..Material::default()
    }
}

fn surface(material: &Material, shades: &[DataShade], gpu: bool) -> Result<Material> {
    let mut flat = silhouette(material);
    flat.set_data(Some(Box::new(shades[0])));
    if let Some(shader) = &material.shader {
        if !gpu {
            return Err(shader.cpu_error());
        }
        if shader.vertex_wgsl.is_some() {
            return Err(Error::new("Scene3D: output cannot follow a shaderMaterial that has vertexWgsl"));
        }
    }
    #[cfg(feature = "gpu")]
    if gpu && let AlphaMode::Mask { cutoff } = flat.alpha_mode {
        let shader = match shades {
            [shade] => shade.shader(flat.point_disc, cutoff),
            shades => joined_shader(shades, flat.point_disc, cutoff),
        };
        flat.shader = Some(Box::new(shader));
    }
    Ok(flat)
}

fn flat_mesh(corners: Vec<WVertex>, material: Material) -> Option<Object> {
    (!corners.is_empty()).then(|| {
        let mesh = Mesh {
            positions: corners.iter().map(|corner| corner.world).collect(),
            normals: corners.iter().map(|corner| corner.normal).collect(),
            uvs: corners.iter().map(|corner| corner.uv).collect(),
            colors: corners.iter().map(|corner| corner.color).collect(),
            indices: (0..corners.len() as u32).collect(),
            ..Mesh::default()
        };
        Object::Mesh { mesh: Arc::new(mesh), matrix: Mat4::IDENTITY, material }
    })
}

pub(crate) fn encode(radiance: &[[f32; 4]], (width, height): (u32, u32), output: &Output) -> Image {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut rgba = Vec::with_capacity(radiance.len() * 4);
    for &[red, green, blue, alpha] in radiance {
        let pixel = match output {
            Output::Depth { .. } => {
                let value = byte(red + (1.0 - alpha));
                [value, value, value, 255]
            }
            Output::Matte { .. } => [255, 255, 255, byte(red)],
            Output::Normal if alpha > 0.0 => [byte(red / alpha), byte(green / alpha), byte(blue / alpha), byte(alpha)],
            Output::Normal => [0; 4],
            Output::Color | Output::ObjectId => [byte(red), byte(green), byte(blue), 255],
        };
        rgba.extend(pixel);
    }
    Image { width, height, rgba }
}
