use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};

use crate::error::{Error, Result};
use crate::raster::WVertex;
use crate::render::{
    Image, camera_basis, check_material, line_material, line_quads, point_quads, points_material, reflector_plane,
    reflector_quad, sprite_material, sprite_quad,
};
use crate::scene::{AlphaMode, Material, Mesh, Object, Output, Scene};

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

    fn new(scene: &Scene, id: u8) -> Self {
        let (forward, right, up) = camera_basis(&scene.camera);
        let flat = |value: f32| Self { rows: [Vec4::new(0.0, 0.0, 0.0, value); 3], from_normal: false };
        match &scene.output {
            Output::Color => flat(0.0),
            Output::Depth { near, far } => {
                let scale = 1.0 / (far - near);
                let row = (forward * scale).extend(-(scene.camera.position.dot(forward) + near) * scale);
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
        antialias: if scene.output == Output::ObjectId { 1 } else { scene.antialias },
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
        output: scene.output.clone(),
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
        let data = DataShade::new(scene, scene.object_ids.get(index).copied().unwrap_or(0));
        let surface = |material: &Material| surface(material, data, gpu);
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
    Ok(Some(out))
}

fn surface(material: &Material, data: DataShade, gpu: bool) -> Result<Material> {
    let cutoff = match material.alpha_mode {
        AlphaMode::Opaque => 0.0,
        AlphaMode::Mask { cutoff } => cutoff,
        AlphaMode::Auto | AlphaMode::Blend => IGNORED_BELOW,
    };
    let clear = material.shadow_catcher.is_some();
    let mut flat = Material {
        color: if clear { Vec4::ZERO } else { material.color },
        texture: material.texture.clone(),
        triplanar: material.triplanar,
        double_sided: material.double_sided,
        flat_shading: material.flat_shading,
        wireframe: material.wireframe,
        clip_plane: material.clip_plane,
        point_disc: material.point_disc,
        alpha_mode: AlphaMode::Mask { cutoff: if clear { IGNORED_BELOW } else { cutoff } },
        unlit: true,
        ..Material::default()
    };
    flat.set_data(Some(Box::new(data)));
    if let Some(shader) = &material.shader {
        if !gpu {
            return Err(shader.cpu_error());
        }
        if shader.vertex_wgsl.is_some() {
            return Err(Error::new("Scene3D: output cannot follow a shaderMaterial that has vertexWgsl"));
        }
    }
    #[cfg(feature = "gpu")]
    let flat = Material {
        shader: gpu.then(|| Box::new(data.shader(flat.point_disc, if clear { IGNORED_BELOW } else { cutoff }))),
        ..flat
    };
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
