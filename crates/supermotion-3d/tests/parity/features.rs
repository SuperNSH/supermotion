use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};
use supermotion_3d::{
    AlphaMode, Environment, Fog, Instance, Light, LightKind, Material, Mesh, Object, PostFx, Result, Scene, Texture,
    TextureFilter, TextureWrap, ToneMapping, primitive, render,
};

use crate::support::{assert_alike, both, gpu, pixel, psnr};

const SIZE: (u32, u32) = (120, 120);
const WHITE: Vec4 = Vec4::ONE;

fn front_scene(objects: Vec<Object>) -> Scene {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    scene.camera.target = Vec3::ZERO;
    scene.camera.ortho_height = Some(2.0);
    scene.objects = objects;
    scene
}

fn above_scene(objects: Vec<Object>) -> Scene {
    let mut scene = front_scene(objects);
    scene.camera.position = Vec3::new(0.0, 6.0, 0.01);
    scene.camera.ortho_height = Some(6.0);
    scene
}

fn unlit(color: Vec4) -> Material {
    let mut material = Material::default();
    material.color = color;
    material.unlit = true;
    material
}

fn mesh(geometry: &str, args: &[f32], matrix: Mat4, material: Material) -> Result<Object> {
    Ok(Object::Mesh { mesh: Arc::new(primitive(geometry, args)?), matrix, material })
}

fn floor() -> Result<Object> {
    mesh("box", &[6.0, 0.1, 6.0], Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)), Material::default())
}

fn light(kind: LightKind, position: Vec3, intensity: f32) -> Light {
    let mut light = Light::default();
    light.kind = kind;
    light.position = position;
    light.intensity = intensity;
    light
}

fn red_blue() -> Result<Texture> {
    Texture::from_srgb_rgba8(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255])
}

#[test]
fn wrap_and_filter_modes_paint_the_same_tiles_on_both_renderers() -> Result<()> {
    let wraps = [
        (TextureWrap::Repeat, [true, false]),
        (TextureWrap::ClampToEdge, [false, false]),
        (TextureWrap::MirroredRepeat, [false, true]),
    ];
    for (wrap, red_past_one) in wraps {
        for filter in [TextureFilter::Linear, TextureFilter::Nearest] {
            let mut material = unlit(WHITE);
            let texture = red_blue()?.with_repeat(Vec2::new(2.0, 1.0)).with_sampler(wrap, wrap, filter);
            material.texture = Some(Arc::new(texture));
            let images = both(&front_scene(vec![mesh("plane", &[2.0, 2.0], Mat4::IDENTITY, material)?]), SIZE)?;
            for (name, image) in &images {
                for (x, red) in [(75, red_past_one[0]), (105, red_past_one[1])] {
                    let seen = pixel(image, x, 60);
                    assert_eq!(seen[0] > 240 && seen[2] < 60, red, "{name} {wrap:?} {filter:?} at {x}: {seen:?}");
                }
                let seam = pixel(image, 26, 60);
                let blends = seam[0] > 100 && seam[2] > 100;
                assert_eq!(blends, filter == TextureFilter::Linear, "{name} {filter:?} seam {seam:?}");
            }
            assert_alike(&images, &format!("{wrap:?} {filter:?}"), 48.0);
        }
    }
    Ok(())
}

#[test]
fn alpha_modes_cut_blend_or_ignore_texture_alpha_on_both_renderers() -> Result<()> {
    let texture = Texture::from_srgb_rgba8(2, 1, &[255, 0, 0, 102, 255, 0, 0, 153])?.with_sampler(
        TextureWrap::ClampToEdge,
        TextureWrap::ClampToEdge,
        TextureFilter::Nearest,
    );
    let texture = Arc::new(texture);
    let blended = [[170, 203], [203, 170]];
    let cases = [
        (AlphaMode::Opaque, [[255, 0], [255, 0]]),
        (AlphaMode::Mask { cutoff: 0.5 }, [[0, 255], [255, 0]]),
        (AlphaMode::Blend, blended),
        (AlphaMode::Auto, blended),
    ];
    for (mode, expected) in cases {
        let mut material = unlit(WHITE);
        material.texture = Some(texture.clone());
        material.alpha_mode = mode;
        let back = Mat4::from_translation(Vec3::new(0.0, 0.0, -1.0));
        let images = both(
            &front_scene(vec![
                mesh("plane", &[2.0, 2.0], back, unlit(Vec4::new(0.0, 1.0, 0.0, 1.0)))?,
                mesh("plane", &[2.0, 2.0], Mat4::IDENTITY, material)?,
            ]),
            SIZE,
        )?;
        for (name, image) in &images {
            for (x, [red, green]) in [(30, expected[0]), (90, expected[1])] {
                assert_eq!(pixel(image, x, 60), [red, green, 0, 255], "{name} {mode:?} at {x}");
            }
        }
        assert_alike(&images, &format!("{mode:?}"), 48.0);
    }
    Ok(())
}

fn tinted_box(alpha: impl Fn(Vec3) -> f32) -> Result<Mesh> {
    let mut mesh = primitive("box", &[1.0, 1.0, 1.0])?;
    mesh.colors = mesh.positions.iter().map(|at| Vec4::new(1.0, 0.3, 0.2, alpha(*at))).collect();
    Ok(mesh)
}

#[test]
fn vertex_alpha_blends_without_a_shadow_or_hidden_faces_on_both_renderers() -> Result<()> {
    let turned =
        Mat4::from_translation(Vec3::new(0.0, 0.8, 0.0)) * Mat4::from_euler(glam::EulerRot::XYZ, 0.5, 0.6, 0.0);
    let ramp = tinted_box(|at| if at.x > 0.0 { 1.0 } else { 0.3 })?;
    let glass = tinted_box(|_| 0.4)?;
    for (what, shape) in [("ramp", ramp), ("glass", glass)] {
        let mut material = Material::default();
        material.double_sided = true;
        let mut scene = above_scene(vec![floor()?, Object::Mesh { mesh: Arc::new(shape), matrix: turned, material }]);
        scene.camera.position = Vec3::new(0.0, 4.0, 4.0);
        scene.camera.ortho_height = Some(4.0);
        scene.shadows = true;
        scene.lights = vec![light(LightKind::Directional, Vec3::new(3.0, 5.0, 1.0), 2.0)];
        assert_alike(&both(&scene, SIZE)?, what, 40.0);
    }
    Ok(())
}

#[test]
fn line_segments_taper_alike_and_stay_separate_on_both_renderers() -> Result<()> {
    let mut scene = front_scene(vec![Object::LineSegments {
        segments: vec![
            [Vec3::new(-0.6, -0.4, 2.8), Vec3::new(0.7, 0.3, -6.0)],
            [Vec3::new(-0.9, 0.5, 0.0), Vec3::new(-0.2, 0.9, 0.0)],
            [Vec3::new(0.3, -0.8, 0.0), Vec3::new(0.3, -0.8, 0.0)],
        ],
        width: 0.3,
        color: WHITE,
        matrix: Mat4::IDENTITY,
        dash_size: 0.0,
        gap_size: 0.0,
        dash_scale: 1.0,
        dash_offset: 0.0,
        colors: Vec::new(),
    }]);
    scene.camera.ortho_height = None;
    let images = both(&scene, SIZE)?;
    for (name, image) in &images {
        assert!(pixel(image, 60, 59)[0] > 200, "{name}: the first segment crosses the middle");
        assert_eq!(pixel(image, 100, 100), [0, 0, 0, 255], "{name}: nothing joins the segments");
    }
    assert_alike(&images, "line segments", 45.0);
    Ok(())
}

#[test]
fn bad_lines_fail_alike_and_an_empty_line_draws_nothing() -> Result<()> {
    let line = |width: f32, x: f32| Object::Line {
        points: vec![Vec3::new(x, 0.0, 0.0), Vec3::ONE],
        width,
        color: WHITE,
        matrix: Mat4::IDENTITY,
        closed: false,
        dash_size: 0.0,
        gap_size: 0.0,
        dash_scale: 1.0,
        dash_offset: 0.0,
        colors: Vec::new(),
    };
    let segments = |width: f32, x: f32| Object::LineSegments {
        segments: vec![[Vec3::new(x, 0.0, 0.0), Vec3::ONE]],
        width,
        color: WHITE,
        matrix: Mat4::IDENTITY,
        dash_size: 0.0,
        gap_size: 0.0,
        dash_scale: 1.0,
        dash_offset: 0.0,
        colors: Vec::new(),
    };
    for (object, name, word) in [
        (line(0.0, 0.0), "Line3D", "width"),
        (line(0.1, f32::NAN), "Line3D", "finite"),
        (segments(-1.0, 0.0), "LineSegments3D", "width"),
        (segments(0.1, f32::INFINITY), "LineSegments3D", "finite"),
    ] {
        let scene = front_scene(vec![object]);
        let mut errors = vec![render(&scene, 8, 8, 1).expect_err("the CPU rejects it").to_string()];
        if let Some(gpu) = gpu() {
            errors.push(gpu.paint(&scene, (8, 8)).expect_err("the GPU rejects it").to_string());
        }
        for error in errors {
            assert!(error.contains(name) && error.contains(word), "{error}");
        }
    }
    let empty = Object::Line {
        points: Vec::new(),
        width: 0.1,
        closed: false,
        dash_size: 0.0,
        gap_size: 0.0,
        dash_scale: 1.0,
        dash_offset: 0.0,
        colors: Vec::new(),
        color: WHITE,
        matrix: Mat4::IDENTITY,
    };
    for (name, image) in both(&front_scene(vec![empty]), (8, 8))? {
        assert_eq!(pixel(&image, 4, 4), [0, 0, 0, 255], "{name}");
    }
    Ok(())
}

fn spot_floor(penumbra: Option<f32>) -> Result<Scene> {
    let mut lamp = light(LightKind::Spot { cone_degrees: 20.0 }, Vec3::new(0.0, 5.0, 0.0), 40.0);
    lamp.target = Vec3::ZERO;
    lamp.penumbra = penumbra;
    let mut scene = above_scene(vec![floor()?]);
    scene.lights = vec![lamp];
    Ok(scene)
}

#[test]
fn a_zero_penumbra_is_a_hard_edge_and_an_absent_one_keeps_a_fifth_of_the_cone_soft() -> Result<()> {
    let grey =
        |image: &supermotion_3d::Image| (0..SIZE.0).filter(|&x| (20..120).contains(&pixel(image, x, 60)[0])).count();
    let hard = both(&spot_floor(Some(0.0))?, SIZE)?;
    let nearly = both(&spot_floor(Some(0.01))?, SIZE)?;
    let absent = both(&spot_floor(None)?, SIZE)?;
    let fifth = both(&spot_floor(Some(0.2))?, SIZE)?;
    for index in 0..hard.len() {
        let name = hard[index].0;
        assert!(pixel(&hard[index].1, 60, 60)[0] > 150, "{name}: the cone is lit");
        assert!(grey(&hard[index].1) <= 2, "{name}: a zero penumbra has no soft band");
        assert!(grey(&absent[index].1) >= 4, "{name}: an absent penumbra is soft");
        let db = psnr(&hard[index].1, &nearly[index].1);
        assert!(db > 30.0, "{name}: 0 and 0.01 look alike, {db:.2} dB");
        assert!(absent[index].1.rgba == fifth[index].1.rgba, "{name}: absent means 0.2");
    }
    assert_alike(&hard, "hard spot", 40.0);
    assert_alike(&absent, "default spot", 48.0);
    Ok(())
}

#[test]
fn a_light_distance_fades_the_floor_to_black_at_its_reach_on_both_renderers() -> Result<()> {
    for kind in [LightKind::Point, LightKind::Spot { cone_degrees: 80.0 }] {
        let build = |distance: Option<f32>| -> Result<Scene> {
            let mut lamp = light(kind, Vec3::new(0.0, 1.0, 0.0), 6.0);
            lamp.distance = distance;
            let mut scene = above_scene(vec![floor()?]);
            scene.lights = vec![lamp];
            Ok(scene)
        };
        let reach = both(&build(Some(2.0))?, SIZE)?;
        let endless = both(&build(None)?, SIZE)?;
        for ((name, near), (_, far)) in reach.iter().zip(&endless) {
            assert!(pixel(near, 60, 60)[0] > 120, "{name}: lit under the lamp");
            assert_eq!(pixel(near, 100, 60)[0], 0, "{name}: dark past the reach");
            assert!(pixel(far, 100, 60)[0] > 20, "{name}: no distance never ends");
        }
        assert_alike(&reach, &format!("{kind:?} distance"), 48.0);
    }
    Ok(())
}

#[test]
fn a_large_shadow_bias_lets_a_low_caster_lose_its_shadow_on_both_renderers() -> Result<()> {
    let build = |bias: Option<f32>| -> Result<Scene> {
        let mut sun = light(LightKind::Directional, Vec3::new(3.0, 5.0, 0.0), 2.0);
        sun.shadow_bias = bias;
        let block = Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
        let mut scene = above_scene(vec![floor()?, mesh("box", &[1.0, 1.0, 1.0], block, Material::default())?]);
        scene.shadows = true;
        scene.lights = vec![sun];
        Ok(scene)
    };
    let default = both(&build(None)?, SIZE)?;
    let biased = both(&build(Some(0.5))?, SIZE)?;
    for ((name, dark), (_, lit)) in default.iter().zip(&biased) {
        assert!(pixel(dark, 46, 60)[0] < 20, "{name}: the block shades the floor");
        assert!(pixel(lit, 46, 60)[0] > 120, "{name}: the bias removes that shadow");
    }
    assert_alike(&default, "default bias", 34.0);
    assert_alike(&biased, "large bias", 34.0);
    Ok(())
}

#[test]
fn halation_adds_the_same_red_halo_on_both_renderers() -> Result<()> {
    let build = |halation: f32| -> Result<Scene> {
        let mut scene = front_scene(vec![mesh("plane", &[0.5, 0.5], Mat4::from_rotation_z(0.3), unlit(WHITE))?]);
        let mut post = PostFx::default();
        post.halation = halation;
        post.halation_threshold = 0.6;
        scene.post = Some(post);
        Ok(scene)
    };
    for size in [(120, 120), (400, 300)] {
        let images = both(&build(0.9)?, size)?;
        for (name, image) in &images {
            let haloed = image.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 15 && p[2] < 8).count();
            assert!(haloed > 50, "{name}: a red rim surrounds the square, {haloed} pixels");
        }
        for pair in images.windows(2) {
            let worst = pair[0].1.rgba.iter().zip(&pair[1].1.rgba).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(worst <= Some(1), "halation differs by {worst:?} levels at {size:?}");
        }
    }
    Ok(())
}

#[test]
fn both_renderers_take_32_lights_and_reject_the_next_one_alike() -> Result<()> {
    let build = |count: usize| -> Result<Scene> {
        let mut scene = above_scene(vec![floor()?]);
        scene.lights = vec![light(LightKind::Directional, Vec3::Y, 0.05); count];
        scene.lights.extend(vec![light(LightKind::Ambient, Vec3::Y, 0.01); 3]);
        Ok(scene)
    };
    assert_alike(&both(&build(32)?, SIZE)?, "32 lights", 48.0);
    let mut errors = vec![render(&build(33)?, 8, 8, 1).expect_err("the CPU rejects 33 lights").to_string()];
    if let Some(gpu) = gpu() {
        errors.push(gpu.paint(&build(33)?, (8, 8)).expect_err("the GPU rejects 33 lights").to_string());
    }
    for error in &errors {
        assert!(error.contains("up to 32 lights") && error.contains("33"), "{error}");
        assert_eq!(*error, errors[0]);
    }
    Ok(())
}

#[test]
fn glass_fogs_by_height_alike_on_both_renderers() -> Result<()> {
    let mut glass = Material::default();
    glass.transmission = 0.6;
    glass.color = Vec4::new(0.2, 0.3, 0.9, 1.0);
    let mut scene = front_scene(vec![mesh("box", &[1.2, 1.8, 0.2], Mat4::IDENTITY, glass)?]);
    scene.camera.ortho_height = None;
    scene.lights = vec![light(LightKind::Ambient, Vec3::Y, 0.4)];
    scene.fog = Some(Fog::Height { density: 0.4, base_y: -1.0, falloff: 3.0, color: Vec3::new(1.0, 0.4, 0.1) });
    let images = both(&scene, SIZE)?;
    for (name, image) in &images {
        let (top, bottom) = (u32::from(pixel(image, 60, 40)[0]), u32::from(pixel(image, 60, 85)[0]));
        assert!(bottom > top + 40, "{name}: the fog lies low, {top} above and {bottom} below");
    }
    assert_alike(&images, "glass in height fog", 40.0);
    Ok(())
}

#[test]
fn a_reflector_shows_the_underside_of_a_transparent_mesh_on_both_renderers() -> Result<()> {
    let sheet = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let mirror = Object::Reflector {
        width: 6.0,
        depth: 6.0,
        matrix: Mat4::IDENTITY,
        color: Vec3::ONE,
        reflectivity: 1.0,
        fresnel: 0.0,
        roughness: 0.0,
    };
    let red = unlit(Vec4::new(1.0, 0.0, 0.0, 0.8));
    let mut scene = front_scene(vec![mesh("plane", &[1.5, 1.5], sheet, red)?, mirror]);
    scene.camera.position = Vec3::new(0.0, 2.0, 4.0);
    scene.camera.ortho_height = None;
    let images = both(&scene, SIZE)?;
    for (name, image) in &images {
        let red = image.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 180).count();
        assert!(red > 200, "{name}: the mirror sees the sheet from below, {red} pixels");
    }
    assert_alike(&images, "underside", 38.0);
    Ok(())
}

#[test]
fn a_transparent_quad_shows_no_seam_where_its_triangles_meet() -> Result<()> {
    let scene = front_scene(vec![mesh("plane", &[2.0, 2.0], Mat4::IDENTITY, unlit(Vec4::new(1.0, 0.0, 0.0, 0.5)))?]);
    for (name, image) in both(&scene, SIZE)? {
        let inside = pixel(&image, 60, 30);
        for i in 1..SIZE.0 - 1 {
            assert_eq!(pixel(&image, i, i), inside, "{name}: ({i}, {i})");
            assert_eq!(pixel(&image, i, SIZE.1 - 1 - i), inside, "{name}: ({i}, {})", SIZE.1 - 1 - i);
        }
    }
    Ok(())
}

#[test]
fn a_checker_floor_is_filtered_alike_at_every_antialias_setting() -> Result<()> {
    let texels: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let level = if (i % 64 / 32 + i / 64 / 32) % 2 == 0 { 230 } else { 30 };
            [level, level, level, 255]
        })
        .collect();
    for antialias in [1, 2, 4] {
        for filter in [TextureFilter::Linear, TextureFilter::Nearest] {
            let mut material = unlit(WHITE);
            let texture = Texture::from_srgb_rgba8(64, 64, &texels)?.with_repeat(Vec2::splat(8.0)).with_sampler(
                TextureWrap::Repeat,
                TextureWrap::Repeat,
                filter,
            );
            material.texture = Some(Arc::new(texture));
            let flat = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            let mut scene = front_scene(vec![mesh("plane", &[20.0, 20.0], flat, material)?]);
            scene.antialias = antialias;
            scene.camera.position = Vec3::new(0.0, 1.2, 5.0);
            scene.camera.target = Vec3::new(0.0, 0.2, 0.0);
            scene.camera.ortho_height = None;
            assert_alike(&both(&scene, (320, 180))?, &format!("checker {filter:?} at antialias {antialias}"), 35.0);
        }
    }
    Ok(())
}

#[test]
fn a_translucent_instance_leaves_the_shadows_of_the_solid_ones_alone() -> Result<()> {
    let mut scene = above_scene(vec![
        floor()?,
        Object::InstancedMesh {
            mesh: Arc::new(primitive("box", &[0.8, 0.8, 0.8])?),
            matrix: Mat4::IDENTITY,
            material: Material::default(),
            instances: [(-1.2, 1.0), (1.2, 0.4)]
                .map(|(x, alpha)| Instance {
                    attrs: Vec4::ZERO,
                    matrix: Mat4::from_translation(Vec3::new(x, 0.4, 0.0)),
                    color: Vec4::new(1.0, 0.4, 0.2, alpha),
                })
                .to_vec(),
        },
    ]);
    scene.shadows = true;
    scene.lights = vec![light(LightKind::Directional, Vec3::new(3.0, 5.0, 0.0), 2.0)];
    let images = both(&scene, SIZE)?;
    for (name, image) in &images {
        assert!(pixel(image, 25, 60)[0] < 20, "{name}: the solid box shades the floor");
        assert!(pixel(image, 73, 60)[0] > 120, "{name}: the translucent one does not");
    }
    assert_alike(&images, "mixed instances", 36.0);
    Ok(())
}
