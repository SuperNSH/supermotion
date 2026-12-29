use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use supermotion_3d::{
    Environment, Instance, Light, LightKind, Material, Object, Result, Scene, ShaderMaterial, ToneMapping, primitive,
};

use crate::support::{Gpu, gpu, pixel, psnr};

const SIZE: (u32, u32) = (128, 96);
const PAINT: &str = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(0.1, 0.9, 0.2, 0.8); }";
const NORMALS: &str = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(input.normal * 0.5 + 0.5, 1.0); }";
const MOVE: &str = r#"
fn displace_vertex(input: VertexInput) -> VertexOutput {
  return VertexOutput(input.position + params.u[0].xyz, input.normal);
}
"#;

fn scene(objects: Vec<Object>) -> Scene {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 3.0, 6.0);
    scene.camera.target = Vec3::ZERO;
    scene.objects = objects;
    scene
}

fn shaded(fragment: &str, offset: Option<Vec3>, transparent: bool) -> Material {
    let mut shader = ShaderMaterial::new(fragment);
    shader.transparent = transparent;
    if let Some(offset) = offset {
        shader.vertex_wgsl = Some(Arc::from(MOVE));
        shader.uniforms[0] = offset.extend(0.0);
    }
    let mut material = Material::default();
    material.shader = Some(Box::new(shader));
    material
}

fn mesh(geometry: &str, args: &[f32], matrix: Mat4, material: Material) -> Result<Object> {
    Ok(Object::Mesh { mesh: Arc::new(primitive(geometry, args)?), matrix, material })
}

fn white_floor() -> Result<Object> {
    mesh("box", &[8.0, 0.1, 8.0], Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0)), Material::default())
}

fn assert_moves(gpu: &Gpu, displaced: &Scene, moved: &Scene, what: &str, least_db: f64) -> Result<()> {
    let displaced = gpu.paint_one_and_four(displaced, SIZE)?;
    let moved = gpu.paint(moved, SIZE)?;
    let db = psnr(&displaced, &moved);
    eprintln!("{what}: {db:.2} dB");
    assert!(db >= least_db, "{what}: a displaced mesh must look like a moved one, {db:.2} dB");
    Ok(())
}

#[test]
fn vertex_wgsl_moves_the_rendered_mesh_and_its_normals() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let tilt = r#"
fn lift(x: f32) -> f32 { return x * params.u.amount; }
fn displace_vertex(input: VertexInput) -> VertexOutput {
  let up = vec3f(0.0, lift(1.0), 0.0);
  return VertexOutput(input.position + up, vec3f(1.0, 0.0, 0.0));
}
"#;
    let mut shader = ShaderMaterial::new(NORMALS);
    shader.vertex_wgsl = Some(Arc::from(tilt));
    shader.uniforms[0] = Vec4::new(1.2, 0.0, 0.0, 0.0);
    shader.uniform_layout = vec![("amount".to_owned(), supermotion_3d::ShaderUniformKind::Float)];
    let mut material = Material::default();
    material.shader = Some(Box::new(shader));
    let mut scene = scene(vec![mesh("plane", &[1.0, 1.0], Mat4::IDENTITY, material)?]);
    scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    let image = gpu.paint_one_and_four(&scene, (96, 96))?;
    assert_eq!(pixel(&image, 48, 48), [0, 0, 0, 255], "the mesh left the centre");
    let above = pixel(&image, 48, 13);
    assert!(above[0] > 250 && above[1].abs_diff(188) < 4, "the displaced normal reaches the shader: {above:?}");
    Ok(())
}

#[test]
fn a_displaced_mesh_casts_the_shadow_of_its_displaced_shape_from_every_light() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let offset = Vec3::new(1.2, 0.3, 0.0);
    let kinds = [LightKind::Directional, LightKind::Spot { cone_degrees: 40.0 }, LightKind::Point];
    for kind in kinds {
        for clip in [None, Some(Vec4::new(0.0, 0.0, 1.0, 0.0))] {
            let build = |shift: Option<Vec3>, matrix: Mat4| -> Result<Scene> {
                let mut material = shaded(PAINT, shift, false);
                material.clip_plane = clip;
                let mut scene = scene(vec![white_floor()?, mesh("box", &[0.8, 0.8, 0.8], matrix, material)?]);
                scene.shadows = true;
                let mut light = Light::default();
                light.kind = kind;
                light.position = Vec3::new(-1.5, 5.0, 0.5);
                light.intensity = if kind == LightKind::Directional { 2.0 } else { 30.0 };
                light.shadow_bounds = (kind == LightKind::Directional).then_some(5.0);
                scene.lights = vec![light];
                Ok(scene)
            };
            let displaced = build(Some(offset), Mat4::IDENTITY)?;
            let moved = build(None, Mat4::from_translation(offset))?;
            assert_moves(gpu, &displaced, &moved, &format!("{kind:?} clipped {}", clip.is_some()), 38.0)?;
            let stale = build(None, Mat4::IDENTITY)?;
            let differs = psnr(&gpu.paint(&stale, SIZE)?, &gpu.paint(&displaced, SIZE)?);
            assert!(differs < 30.0, "{kind:?}: the reference must move the shadow, {differs:.2} dB");
        }
    }
    Ok(())
}

#[test]
fn a_mesh_displaced_far_from_its_rest_shape_is_not_culled() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let home = Vec3::new(400.0, 0.0, 0.0);
    let build = |shift: Option<Vec3>, matrix: Mat4| -> Result<Scene> {
        Ok(scene(vec![mesh("box", &[1.0, 1.0, 1.0], matrix, shaded(PAINT, shift, false))?]))
    };
    let displaced = build(Some(-home), Mat4::from_translation(home))?;
    assert_moves(gpu, &displaced, &build(None, Mat4::IDENTITY)?, "culling", 45.0)
}

#[test]
fn a_reflector_mirrors_the_displaced_mesh() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let build = |shift: Option<Vec3>, x: f32| -> Result<Scene> {
        let matrix = Mat4::from_translation(Vec3::new(x, 0.8, 0.0));
        Ok(scene(vec![
            mesh("box", &[0.8, 0.8, 0.8], matrix, shaded(PAINT, shift, false))?,
            Object::Reflector {
                width: 8.0,
                depth: 8.0,
                matrix: Mat4::IDENTITY,
                color: Vec3::ONE,
                reflectivity: 1.0,
                fresnel: 0.0,
                roughness: 0.0,
            },
        ]))
    };
    let displaced = build(Some(Vec3::new(-300.0, 0.0, 0.0)), 300.0)?;
    assert_moves(gpu, &displaced, &build(None, 0.0)?, "reflector", 45.0)
}

#[test]
fn a_transparent_mesh_displaces_in_its_own_space() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let offset = Vec3::new(0.0, 0.9, 0.0);
    let turned = Mat4::from_rotation_z(1.2) * Mat4::from_scale(Vec3::new(1.0, 0.6, 1.0));
    let mirrored = turned * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    for (matrix, flat, double_sided) in
        [(turned, false, false), (turned, true, true), (mirrored, false, false), (mirrored, true, false)]
    {
        let build = |shift: Option<Vec3>, matrix: Mat4| -> Result<Scene> {
            let mut material = shaded(NORMALS, shift, true);
            material.flat_shading = flat;
            material.double_sided = double_sided;
            Ok(scene(vec![mesh("box", &[1.0, 1.0, 1.0], matrix, material)?]))
        };
        let displaced = build(Some(offset), matrix)?;
        let moved = build(None, matrix * Mat4::from_translation(offset))?;
        assert_moves(gpu, &displaced, &moved, &format!("transparent flat {flat}"), 45.0)?;
    }
    Ok(())
}

#[test]
fn instances_displace_in_their_own_space_and_cast_displaced_shadows() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let offset = Vec3::new(0.0, 0.7, 0.0);
    for transparent in [false, true] {
        let build = |shift: Option<Vec3>, local: Mat4| -> Result<Scene> {
            let place = |x: f32, turn: f32| Instance {
                attrs: Vec4::ZERO,
                matrix: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)) * Mat4::from_rotation_z(turn) * local,
                color: Vec4::ONE,
            };
            let mut scene = scene(vec![
                white_floor()?,
                Object::InstancedMesh {
                    mesh: Arc::new(primitive("box", &[0.6, 0.6, 0.6])?),
                    matrix: Mat4::IDENTITY,
                    material: shaded(NORMALS, shift, transparent),
                    instances: vec![place(-1.0, 0.8), place(1.0, -0.4)],
                },
            ]);
            scene.shadows = true;
            let mut light = Light::default();
            light.shadow_bounds = Some(5.0);
            scene.lights = vec![light];
            Ok(scene)
        };
        let displaced = build(Some(offset), Mat4::IDENTITY)?;
        let moved = build(None, Mat4::from_translation(offset))?;
        assert_moves(gpu, &displaced, &moved, &format!("instances transparent {transparent}"), 38.0)?;
    }
    Ok(())
}

#[test]
fn each_source_is_checked_for_its_own_entry_point_and_for_name_clashes() {
    let error = |vertex: &str, fragment: &str| {
        let mut shader = ShaderMaterial::new(fragment);
        shader.vertex_wgsl = Some(Arc::from(vertex));
        shader.check().expect_err("must fail").message().to_owned()
    };
    assert!(error(PAINT, PAINT).contains("vertexWgsl must define fn displace_vertex"));
    assert!(error(MOVE, MOVE).contains("wgsl must define fn shade_custom"));
    let helper = "fn wave(x: f32) -> f32 { return x; }";
    let clash = error(&format!("{helper}{MOVE}"), &format!("{helper}{PAINT}"));
    assert!(clash.contains("both") && clash.contains("\"wave\""), "{clash}");
    let taken = error(&format!("var<private> params: f32;{MOVE}"), PAINT);
    assert!(taken.contains("vertexWgsl") && taken.contains("\"params\""), "{taken}");
    let taken = error(MOVE, &format!("struct VertexInput {{ a: f32 }}{PAINT}"));
    assert!(taken.contains("\"VertexInput\""), "{taken}");
    let taken = error(&format!("const nsh_x = 1.0;{MOVE}"), PAINT);
    assert!(taken.contains("\"nsh_x\""), "{taken}");

    let mut fine =
        ShaderMaterial::new("fn shade_custom(input: CustomInput) -> vec4f { let wave = 1.0; return vec4f(wave); }");
    fine.vertex_wgsl = Some(Arc::from(format!("{helper}{MOVE}")));
    assert!(fine.check().is_ok(), "a local variable is not a clash");
}
