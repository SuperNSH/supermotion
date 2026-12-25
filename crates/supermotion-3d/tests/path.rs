use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use supermotion_3d::{
    Dof, EnvMap, Environment, Image, Light, Material, Mesh, Object, Output, PathTrace, Result, Scene, ToneMapping,
    primitive, render, srgb_to_linear,
};

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * image.width + x) * 4) as usize;
    [image.rgba[offset], image.rgba[offset + 1], image.rgba[offset + 2], image.rgba[offset + 3]]
}

fn linear(image: &Image, x: u32, y: u32) -> f32 {
    srgb_to_linear(f32::from(pixel(image, x, y)[0]) / 255.0)
}

fn lambert(albedo: f32) -> Material {
    let mut material = Material::default();
    material.color = Vec4::new(albedo, albedo, albedo, 1.0);
    material.roughness = 1.0;
    material.specular = 0.0;
    material
}

fn object(mesh: Mesh, matrix: Mat4, material: Material) -> Object {
    Object::Mesh { mesh: Arc::new(mesh), matrix, material }
}

fn traced(objects: Vec<Object>, samples: u32, bounces: u32) -> Scene {
    let mut settings = PathTrace::default();
    settings.samples = samples;
    settings.bounces = bounces;
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.objects = objects;
    scene.path = Some(settings);
    scene
}

fn under_sky(mut scene: Scene, texels: Vec<Vec3>, width: u32, height: u32) -> Result<Scene> {
    scene.environment = Environment::Studio;
    scene.env_map = Some(Arc::new(EnvMap::from_texels(width, height, texels)?));
    Ok(scene)
}

fn closed_box(bounces: u32) -> Result<Scene> {
    let mut walls = lambert(0.5);
    walls.double_sided = true;
    walls.emissive = Vec3::splat(0.2);
    let mut scene = traced(vec![object(primitive("box", &[4.0, 4.0, 4.0])?, Mat4::IDENTITY, walls)], 8, bounces);
    scene.camera.position = Vec3::new(0.3, 0.2, 1.0);
    Ok(scene)
}

#[test]
fn a_closed_white_box_converges_to_the_grey_of_its_bounce_series() -> Result<()> {
    for (bounces, series) in [(1, 1.5), (2, 1.75), (16, 2.0)] {
        let image = render(&closed_box(bounces)?, 32, 32, 2)?;
        for (x, y) in [(16, 16), (0, 0), (31, 31), (5, 27)] {
            let got = linear(&image, x, y);
            assert!((got - 0.2 * series).abs() < 0.006, "{bounces} bounces at {x},{y}: {got}");
            assert_eq!(pixel(&image, x, y)[3], 255);
        }
    }
    Ok(())
}

fn noisy_scene() -> Result<Scene> {
    let mut metal = Material::default();
    metal.color = Vec4::new(0.9, 0.6, 0.2, 1.0);
    metal.metalness = 1.0;
    metal.roughness = 0.3;
    let objects = vec![
        object(primitive("sphere", &[0.8])?, Mat4::IDENTITY, metal),
        object(
            primitive("plane", &[6.0, 6.0])?,
            Mat4::from_translation(Vec3::NEG_Y) * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            Material::default(),
        ),
    ];
    let mut scene = traced(objects, 4, 3);
    scene.environment = Environment::Sunset;
    Ok(scene)
}

#[test]
fn the_grain_is_the_same_for_any_worker_count_and_changes_with_the_seed() -> Result<()> {
    let mut scene = noisy_scene()?;
    let one = render(&scene, 70, 50, 1)?;
    assert_eq!(one, render(&scene, 70, 50, 4)?);
    assert_eq!(one, render(&scene, 70, 50, 1)?);
    if let Some(settings) = &mut scene.path {
        settings.seed = 1;
    }
    assert_ne!(one, render(&scene, 70, 50, 4)?);
    Ok(())
}

#[test]
fn a_white_surface_under_a_white_sky_is_as_bright_as_the_sky() -> Result<()> {
    let sphere = object(primitive("sphere", &[1.0])?, Mat4::IDENTITY, lambert(1.0));
    let scene = under_sky(traced(vec![sphere], 64, 2), vec![Vec3::splat(0.5); 8], 4, 2)?;
    let image = render(&scene, 33, 33, 4)?;
    let got = linear(&image, 16, 16);
    assert!((got - 0.5).abs() < 0.01, "{got}");
    assert_eq!(pixel(&image, 0, 0)[3], 0, "a ray that leaves the camera and hits nothing stays transparent");
    Ok(())
}

#[test]
fn a_mirror_metal_shows_the_part_of_the_sky_it_faces() -> Result<()> {
    let mut mirror = Material::default();
    mirror.metalness = 1.0;
    mirror.roughness = 0.0;
    let plane = object(primitive("plane", &[4.0, 4.0])?, Mat4::from_rotation_x(-0.6), mirror);
    let mut texels = vec![Vec3::splat(0.8); 32 * 8];
    texels.extend(vec![Vec3::ZERO; 32 * 8]);
    let scene = under_sky(traced(vec![plane], 32, 1), texels.clone(), 32, 16)?;
    let up = linear(&render(&scene, 17, 17, 1)?, 8, 8);
    let mut down = scene;
    down.objects = vec![match down.objects.remove(0) {
        Object::Mesh { mesh, material, .. } => Object::Mesh { mesh, matrix: Mat4::from_rotation_x(0.6), material },
        other => other,
    }];
    let down = linear(&render(&down, 17, 17, 1)?, 8, 8);
    assert!(
        up > 0.7 && down < 0.05,
        "a mirror tipped up shows the bright sky, tipped down the dark ground: {up} {down}"
    );
    Ok(())
}

#[test]
fn a_mask_and_a_single_sided_back_face_let_the_view_through() -> Result<()> {
    let glow = |emissive: Vec3| {
        let mut material = lambert(0.0);
        material.emissive = emissive;
        material
    };
    let wall = object(primitive("plane", &[6.0, 6.0])?, Mat4::IDENTITY, glow(Vec3::X));
    let near = Mat4::from_translation(Vec3::Z);
    let mut cut = glow(Vec3::Y);
    cut.color.w = 0.25;
    cut.alpha_mode = supermotion_3d::AlphaMode::Mask { cutoff: 0.5 };
    let turned = near * Mat4::from_rotation_y(std::f32::consts::PI);
    for front in [
        object(primitive("plane", &[6.0, 6.0])?, near, cut),
        object(primitive("plane", &[6.0, 6.0])?, turned, glow(Vec3::Y)),
    ] {
        let image = render(&traced(vec![wall.clone(), front], 4, 1), 9, 9, 1)?;
        assert_eq!(pixel(&image, 4, 4), [255, 0, 0, 255]);
    }
    Ok(())
}

#[test]
fn a_lens_blurs_what_is_out_of_focus_and_keeps_the_focus_plane_sharp() -> Result<()> {
    let mut glow = lambert(0.0);
    glow.emissive = Vec3::ONE;
    let half = object(primitive("plane", &[2.0, 4.0])?, Mat4::from_translation(Vec3::NEG_X), glow);
    let edge = |focus: f32| -> Result<usize> {
        let mut scene = traced(vec![half.clone()], 64, 1);
        let mut dof = Dof::default();
        dof.focus_distance = focus;
        dof.aperture = 1.0;
        dof.max_blur = 0.1;
        scene.dof = Some(dof);
        let image = render(&scene, 64, 64, 4)?;
        Ok((0..64).filter(|&x| (8..248).contains(&pixel(&image, x, 32)[3])).count())
    };
    let (sharp, soft) = (edge(5.0)?, edge(2.5)?);
    assert!(sharp <= 2 && soft >= 6, "sharp {sharp}, soft {soft}");
    Ok(())
}

#[test]
fn path_mode_names_what_it_cannot_draw() -> Result<()> {
    type Change = fn(&mut Scene, &mut Material);
    let cases: [(&str, Change); 8] = [
        ("matcap", |_, material| {
            material.matcap = supermotion_3d::Texture::from_srgb_rgba8(1, 1, &[255; 4]).ok().map(Arc::new);
        }),
        ("toonSteps", |_, material| material.toon_steps = 3),
        ("wireframe", |_, material| material.wireframe = true),
        ("shadowCatcher", |_, material| material.shadow_catcher = Some(0.5)),
        ("transmission", |_, material| material.transmission = 1.0),
        ("fog", |scene, _| scene.fog = Some(supermotion_3d::Fog::Exp2 { density: 0.1, color: Vec3::ONE })),
        ("ssao", |scene, _| scene.ssao = Some(Default::default())),
        ("Light", |scene, _| scene.lights = vec![Light::default()]),
    ];
    for (name, change) in cases {
        let mut scene = traced(Vec::new(), 1, 1);
        let mut material = Material::default();
        change(&mut scene, &mut material);
        scene.objects = vec![object(primitive("box", &[1.0, 1.0, 1.0])?, Mat4::IDENTITY, material)];
        let error = render(&scene, 8, 8, 1).expect_err(name).to_string();
        assert!(error.contains("path mode") && error.contains(name), "{name}: {error}");
    }
    let line = Object::Line { points: vec![Vec3::ZERO, Vec3::X], width: 0.1, color: Vec4::ONE, matrix: Mat4::IDENTITY };
    let error = render(&traced(vec![line], 1, 1), 8, 8, 1).expect_err("line").to_string();
    assert!(error.contains("Line3D"), "{error}");
    for (samples, bounces, name) in [(0, 1, "samples"), (4097, 1, "samples"), (1, 0, "bounces"), (1, 17, "bounces")] {
        let error = render(&traced(Vec::new(), samples, bounces), 8, 8, 1).expect_err(name).to_string();
        assert!(error.contains(name), "{error}");
    }
    Ok(())
}

#[test]
fn a_data_output_is_the_same_with_and_without_path_mode() -> Result<()> {
    let mut scene = noisy_scene()?;
    scene.output = Output::Normal;
    let traced = render(&scene, 32, 32, 2)?;
    scene.path = None;
    assert_eq!(traced, render(&scene, 32, 32, 2)?);
    Ok(())
}
