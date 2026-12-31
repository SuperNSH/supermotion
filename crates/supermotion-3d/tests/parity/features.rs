use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};
use supermotion_3d::{
    AlphaMode, Dof, Environment, Fog, Instance, Light, LightKind, Material, Mesh, Object, PostFx, Result, Scene, Ssao,
    StencilFunc, StencilOp, StencilState, Texture, TextureFilter, TextureWrap, ToneMapping, primitive, render,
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
fn both_renderers_take_128_lights_and_reject_the_next_one_alike() -> Result<()> {
    let build = |count: usize| -> Result<Scene> {
        let mut scene = above_scene(vec![floor()?]);
        scene.lights = vec![light(LightKind::Directional, Vec3::Y, 0.0125); count];
        scene.lights.extend(vec![light(LightKind::Ambient, Vec3::Y, 0.01); 3]);
        Ok(scene)
    };
    assert_alike(&both(&build(128)?, SIZE)?, "128 lights", 48.0);
    let mut errors = vec![render(&build(129)?, 8, 8, 1).expect_err("the CPU rejects 129 lights").to_string()];
    if let Some(gpu) = gpu() {
        errors.push(gpu.paint(&build(129)?, (8, 8)).expect_err("the GPU rejects 129 lights").to_string());
    }
    for error in &errors {
        assert!(error.contains("up to 128 lights") && error.contains("129"), "{error}");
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

#[test]
fn the_128th_light_reaches_the_picture_on_both_renderers() -> Result<()> {
    let build = |last: f32| -> Result<Scene> {
        let mut scene = above_scene(vec![floor()?]);
        scene.lights = vec![light(LightKind::Directional, Vec3::Y, 0.0); 127];
        scene.lights.push(light(LightKind::Directional, Vec3::Y, last));
        Ok(scene)
    };
    let (dark, lit) = (both(&build(0.0)?, SIZE)?, both(&build(1.0)?, SIZE)?);
    for ((name, dark), (_, lit)) in dark.iter().zip(&lit) {
        assert!(pixel(dark, 60, 60)[0] == 0 && pixel(lit, 60, 60)[0] > 100, "{name}: the last light counts");
    }
    assert_alike(&lit, "the last of 128 lights", 48.0);
    Ok(())
}

fn in_group(mut object: Object, light_mask: u128) -> Object {
    if let Object::Mesh { material, .. } = &mut object {
        material.set_light_mask(light_mask);
    }
    object
}

#[test]
fn equal_meshes_in_different_light_groups_keep_their_own_lights() -> Result<()> {
    let ball = |x: f32| mesh("sphere", &[0.6], Mat4::from_translation(Vec3::new(x, 0.8, 0.0)), Material::default());
    let build = |masks: [u128; 2]| -> Result<Scene> {
        let [left, right] = masks;
        let mut scene = front_scene(vec![floor()?, in_group(ball(-1.0)?, left), in_group(ball(1.0)?, right)]);
        scene.camera.position = Vec3::new(0.0, 1.4, 6.0);
        scene.camera.target = Vec3::new(0.0, 0.6, 0.0);
        scene.camera.ortho_height = Some(4.0);
        scene.lights = vec![
            light(LightKind::Ambient, Vec3::Y, 0.1),
            light(LightKind::Hemisphere { ground_color: Vec3::splat(0.2) }, Vec3::Y, 0.1),
            light(LightKind::Point, Vec3::new(0.0, 0.4, 1.5), 12.0),
        ];
        Ok(scene)
    };
    let (without_sky, without_lamp) = (!1, !2);
    let everywhere = both(&build([u128::MAX; 2])?, SIZE)?;
    let split = both(&build([without_lamp, without_sky])?, SIZE)?;
    let swapped = both(&build([without_sky, without_lamp])?, SIZE)?;
    for (index, (name, all)) in everywhere.iter().enumerate() {
        let red = |image: &supermotion_3d::Image, x: u32| pixel(image, x, 54)[0];
        let (split, swapped) = (&split[index].1, &swapped[index].1);
        assert!(red(all, 30) > 100 && red(all, 90) > 100, "{name}: the lamp lights both balls");
        assert!(red(split, 30) + 40 < red(split, 90), "{name}: the left ball skips the lamp");
        assert!(red(swapped, 90) + 40 < red(swapped, 30), "{name}: the right ball skips the lamp");
        assert_eq!(pixel(split, 60, 85), pixel(all, 60, 85), "{name}: the floor keeps every light");
    }
    assert_alike(&split, "light groups", 45.0);
    assert_alike(&swapped, "light groups swapped", 45.0);
    Ok(())
}

#[test]
fn every_clip_plane_cuts_the_shadow_alike_on_both_renderers() -> Result<()> {
    let build = |clip_plane: Option<Vec4>, clip_planes: &[Vec4]| -> Result<Scene> {
        let mut material = unlit(Vec4::new(1.0, 0.0, 0.0, 1.0));
        material.clip_plane = clip_plane;
        material.set_clip_planes(clip_planes.to_vec());
        let block = mesh("box", &[1.0, 1.6, 1.0], Mat4::from_translation(Vec3::new(0.0, 0.8, 0.0)), material)?;
        let mut scene = above_scene(vec![floor()?, block]);
        scene.shadows = true;
        scene.lights =
            vec![light(LightKind::Directional, Vec3::new(3.0, 3.0, 0.0), 2.0), light(LightKind::Ambient, Vec3::Y, 0.1)];
        Ok(scene)
    };
    let top = Vec4::new(0.0, -1.0, 0.0, 0.5);
    let sides = [Vec4::X, Vec4::NEG_X, Vec4::Z].map(|side| side + Vec4::W);
    let whole = both(&build(None, &[])?, SIZE)?;
    let cuts = [
        ("clipPlane", build(Some(top), &[])?),
        ("clipPlanes", build(None, &[top])?),
        ("the last of four clipPlanes", build(None, &[sides[0], sides[1], sides[2], top])?),
        ("the last of five planes", build(Some(sides[0]), &[sides[1], sides[2], sides[2], top])?),
    ];
    let (inside, beyond) = ((44, 60), (36, 60));
    for (name, image) in &whole {
        assert!(pixel(image, beyond.0, beyond.1)[0] < 120, "{name}: the whole block shades the floor");
    }
    assert_alike(&whole, "whole block", 34.0);
    for (what, scene) in &cuts {
        let images = both(scene, SIZE)?;
        for (name, image) in &images {
            assert!(pixel(image, inside.0, inside.1)[0] < 120, "{name} {what}: the lower half still shades");
            assert!(pixel(image, beyond.0, beyond.1)[0] > 160, "{name} {what}: the cut half does not");
        }
        assert_alike(&images, what, 34.0);
    }
    Ok(())
}

fn stencilled(mut material: Material, func: StencilFunc, pass_op: StencilOp) -> Material {
    material.set_stencil(Some(StencilState { func, ref_value: 1, pass_op, ..StencilState::default() }));
    material
}

fn window_scene() -> Result<Scene> {
    let opening = stencilled(unlit(Vec4::new(0.1, 0.1, 0.3, 1.0)), StencilFunc::Always, StencilOp::Replace);
    let mut behind = stencilled(unlit(Vec4::new(0.9, 0.5, 0.1, 1.0)), StencilFunc::Equal, StencilOp::Keep);
    behind.set_render_order(1);
    let mut scene = front_scene(vec![
        mesh("plane", &[1.0, 1.0], Mat4::from_translation(Vec3::new(0.0, 0.2, -0.4)), opening)?,
        mesh("box", &[2.4, 0.5, 0.2], Mat4::from_translation(Vec3::new(0.0, 0.2, 0.2)), behind)?,
        floor_at(-0.8)?,
    ]);
    scene.camera.position = Vec3::new(0.0, 1.0, 5.0);
    scene.camera.ortho_height = Some(3.0);
    scene.lights = vec![light(LightKind::Ambient, Vec3::Y, 0.6)];
    Ok(scene)
}

fn floor_at(y: f32) -> Result<Object> {
    mesh("box", &[6.0, 0.1, 6.0], Mat4::from_translation(Vec3::new(0.0, y, 0.0)), Material::default())
}

fn assert_window(images: &[(&str, supermotion_3d::Image)], what: &str) {
    for (name, image) in images {
        let orange = |x: u32| {
            let [red, _, blue, _] = pixel(image, x, 60);
            red > 150 && blue < 120
        };
        assert!((40..80).any(orange), "{name} {what}: the bar shows inside the window");
        assert!(!(8..28).any(orange), "{name} {what}: the bar is cut off outside it");
    }
}

#[test]
fn a_stencil_draws_beside_effects_that_read_the_depth() -> Result<()> {
    let plain = window_scene()?;
    let images = both(&plain, SIZE)?;
    assert_window(&images, "stencil");
    assert_alike(&images, "stencil", 40.0);

    let mut dof = Dof::default();
    dof.focus_distance = 5.0;
    dof.aperture = 0.2;
    let mut blurred = window_scene()?;
    blurred.dof = Some(dof);
    let mut occluded = window_scene()?;
    occluded.ssao = Some(Ssao::default());
    for (what, scene) in [("stencil with dof", blurred), ("stencil with ssao", occluded)] {
        let mut open = scene.clone();
        for object in &mut open.objects {
            if let Object::Mesh { material, .. } = object {
                material.set_stencil(None);
            }
        }
        let before = gpu().map(|gpu| gpu.paint(&open, SIZE)).transpose()?;
        let images = both(&scene, SIZE)?;
        assert_window(&images, what);
        assert_alike(&images, what, 40.0);
        let after = gpu().map(|gpu| gpu.paint(&open, SIZE)).transpose()?;
        assert!(before == after, "{what}: a frame without a stencil is the same after one with it");
        let mut smooth = scene;
        smooth.antialias = 4;
        assert_window(&both(&smooth, SIZE)?, what);
    }
    Ok(())
}

#[test]
fn a_mirror_shows_what_a_stencil_lets_through() -> Result<()> {
    let mut scene = window_scene()?;
    scene.objects.pop();
    scene.objects.push(Object::Reflector {
        width: 6.0,
        depth: 6.0,
        matrix: Mat4::from_translation(Vec3::new(0.0, -0.4, 0.0)),
        color: Vec3::ONE,
        reflectivity: 0.9,
        fresnel: 0.0,
        roughness: 0.0,
    });
    let images = both(&scene, SIZE)?;
    assert_window(&images, "stencil with a mirror");
    assert_alike(&images, "stencil with a mirror", 40.0);
    Ok(())
}

#[test]
fn the_outline_is_the_same_line_on_both_renderers() -> Result<()> {
    let build = |thickness: f32| -> Result<Scene> {
        let block = mesh("box", &[0.9, 0.9, 0.9], Mat4::from_rotation_y(0.6), unlit(Vec4::new(0.8, 0.8, 0.2, 1.0)))?;
        let mut scene = front_scene(vec![block]);
        let mut post = PostFx::default();
        post.outline_thickness = thickness;
        post.outline_color = Vec3::new(1.0, 0.0, 0.0);
        scene.post = Some(post);
        Ok(scene)
    };
    for thickness in [1.0, 2.5] {
        let images = both(&build(thickness)?, SIZE)?;
        for (name, image) in &images {
            let line = image.rgba.as_chunks::<4>().0.iter().filter(|p| p[0] > 180 && p[1] < 60).count();
            assert!(line > 100, "{name}: a red line surrounds the block, {line} pixels");
        }
        assert_alike(&images, "outline", 40.0);
    }
    Ok(())
}

#[test]
fn render_order_outranks_distance_between_see_through_meshes_on_both_renderers() -> Result<()> {
    let sheet = |z: f32, color: Vec4, order: i32| -> Result<Object> {
        let mut material = unlit(color);
        material.alpha_mode = AlphaMode::Blend;
        material.set_render_order(order);
        mesh("plane", &[1.2, 1.2], Mat4::from_translation(Vec3::new(0.0, 0.0, z)), material)
    };
    let red = Vec4::new(1.0, 0.0, 0.0, 0.8);
    let blue = Vec4::new(0.0, 0.0, 1.0, 0.8);
    for (near_order, far_order, near_on_top) in [(0, 0, true), (0, 1, false), (-1, 0, false), (1, 0, true)] {
        for near_first in [true, false] {
            let mut objects = vec![sheet(0.5, red, near_order)?, sheet(-0.5, blue, far_order)?];
            if !near_first {
                objects.reverse();
            }
            let what = format!("near {near_order}, far {far_order}, near listed first {near_first}");
            let images = both(&front_scene(objects), SIZE)?;
            for (name, image) in &images {
                let [red, _, blue, _] = pixel(image, 60, 60);
                assert_eq!(red > blue, near_on_top, "{name} {what}: red {red}, blue {blue}");
            }
            assert_alike(&images, &what, 40.0);
        }
    }
    Ok(())
}
