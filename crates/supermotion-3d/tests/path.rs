use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use supermotion_3d::{
    Bloom, Dof, EnvMap, Environment, Image, Light, LightKind, Material, Mesh, Object, Output, PathTrace, PostFx,
    Result, Scene, Texture, ToneMapping, Window, primitive, render, render_window, srgb_to_linear,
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
    settings.denoise = false;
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
    let cases: [(&str, Change); 10] = [
        ("matcap", |_, material| {
            material.matcap = supermotion_3d::Texture::from_srgb_rgba8(1, 1, &[255; 4]).ok().map(Arc::new);
        }),
        ("toonSteps", |_, material| material.toon_steps = 3),
        ("wireframe", |_, material| material.wireframe = true),
        ("shadowCatcher", |_, material| material.shadow_catcher = Some(0.5)),
        ("fog", |scene, _| scene.fog = Some(supermotion_3d::Fog::Exp2 { density: 0.1, color: Vec3::ONE })),
        ("ssao", |scene, _| scene.ssao = Some(Default::default())),
        ("godRays", |scene, _| {
            scene.background = Some(Vec4::ONE);
            scene.god_rays = Some(Default::default());
        }),
        ("triplanar", |_, material| material.triplanar = Some(1.0)),
        ("blades", |scene, _| {
            let mut dof = Dof::default();
            dof.blades = 6;
            scene.dof = Some(dof);
        }),
        ("squeeze", |scene, _| {
            let mut dof = Dof::default();
            dof.squeeze = 2.0;
            scene.dof = Some(dof);
        }),
    ];
    for (name, change) in cases {
        let mut scene = traced(Vec::new(), 1, 1);
        let mut material = Material::default();
        change(&mut scene, &mut material);
        scene.objects = vec![object(primitive("box", &[1.0, 1.0, 1.0])?, Mat4::IDENTITY, material)];
        let error = render(&scene, 8, 8, 1).expect_err(name).to_string();
        assert!(error.contains("path mode") && error.contains(name), "{name}: {error}");
    }
    let line = Object::Line {
        points: vec![Vec3::ZERO, Vec3::X],
        width: 0.1,
        color: Vec4::ONE,
        matrix: Mat4::IDENTITY,
        closed: false,
        dash_size: 0.0,
        gap_size: 0.0,
        dash_scale: 1.0,
        dash_offset: 0.0,
        colors: Vec::new(),
    };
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

fn emitter(color: Vec3) -> Material {
    let mut material = lambert(0.0);
    material.emissive = color;
    material
}

fn glass(thickness: f32) -> Material {
    let mut material = Material::default();
    material.roughness = 0.0;
    material.transmission = 1.0;
    material.thickness = thickness;
    material
}

fn plane(size: f32, matrix: Mat4, material: Material) -> Result<Object> {
    Ok(object(primitive("plane", &[size, size])?, matrix, material))
}

fn light(kind: LightKind, position: Vec3, intensity: f32) -> Light {
    let mut light = Light::default();
    light.kind = kind;
    light.position = position;
    light.intensity = intensity;
    light
}

fn rgb(image: &Image, x: u32, y: u32) -> Vec3 {
    let [r, g, b, _] = pixel(image, x, y).map(|channel| srgb_to_linear(f32::from(channel) / 255.0));
    Vec3::new(r, g, b)
}

#[test]
fn a_red_wall_tints_the_white_floor_beside_it() -> Result<()> {
    let mut red = lambert(0.8);
    red.color = Vec4::new(0.8, 0.0, 0.0, 1.0);
    let floor = plane(8.0, Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2), lambert(0.8))?;
    let wall = plane(
        4.0,
        Mat4::from_translation(Vec3::new(-1.0, 2.0, 0.0)) * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2),
        red,
    )?;
    let tint = |bounces: u32| -> Result<Vec3> {
        let mut scene = traced(vec![floor.clone(), wall.clone()], 256, bounces);
        scene.lights = vec![light(LightKind::Directional, Vec3::new(2.0, 3.0, 0.0), 2.0)];
        scene.camera.position = Vec3::new(1.0, 5.0, 3.0);
        scene.camera.target = Vec3::new(-0.6, 0.0, 0.0);
        Ok(rgb(&render(&scene, 33, 33, 4)?, 16, 16))
    };
    let (direct, bounced) = (tint(1)?, tint(3)?);
    assert!(direct.x > 0.2 && (direct.x - direct.y).abs() < 0.01, "one bounce sees only the light: {direct}");
    assert!(bounced.x > bounced.y + 0.05, "the wall colours the floor: {bounced}");
    Ok(())
}

#[test]
fn a_matte_surface_under_each_light_matches_the_rasteriser() -> Result<()> {
    let cone = LightKind::Spot { cone_degrees: 40.0 };
    let rect = LightKind::RectArea { width: 2.0, height: 1.0 };
    for (kind, intensity) in [(LightKind::Directional, 1.5), (LightKind::Point, 6.0), (cone, 6.0), (rect, 2.0)] {
        let mut scene = traced(vec![plane(6.0, Mat4::IDENTITY, lambert(0.8))?], 512, 1);
        scene.lights = vec![light(kind, Vec3::new(0.5, 0.5, 2.0), intensity)];
        let path = linear(&render(&scene, 17, 17, 4)?, 8, 8);
        scene.path = None;
        scene.antialias = 1;
        let raster = linear(&render(&scene, 17, 17, 1)?, 8, 8);
        assert!(raster > 0.05 && (path - raster).abs() < 0.012, "{kind:?}: path {path}, raster {raster}");
    }
    Ok(())
}

#[test]
fn a_spot_throws_its_picture_as_it_does_for_the_rasteriser() -> Result<()> {
    let halves = [255, 0, 0, 255, 0, 0, 255, 255];
    let mut scene = traced(vec![plane(6.0, Mat4::IDENTITY, lambert(0.8))?], 256, 1);
    let mut spot = light(LightKind::Spot { cone_degrees: 60.0 }, Vec3::new(0.0, 0.0, 2.0), 6.0);
    spot.gobo = Some(0);
    scene.lights = vec![spot];
    scene.gobos = vec![Arc::new(Texture::from_srgb_rgba8(2, 1, &halves)?)];
    let path = render(&scene, 33, 33, 4)?;
    scene.path = None;
    let raster = render(&scene, 33, 33, 1)?;
    for x in [13, 19] {
        let (path, raster) = (rgb(&path, x, 16), rgb(&raster, x, 16));
        assert!(raster.max_element() > 0.05 && (path - raster).abs().max_element() < 0.02, "{x}: {path} {raster}");
    }
    assert!(rgb(&path, 13, 16).distance(rgb(&path, 19, 16)) > 0.05);
    Ok(())
}

#[test]
fn anything_shadows_a_light_unless_it_casts_none() -> Result<()> {
    let floor = plane(6.0, Mat4::IDENTITY, lambert(0.8))?;
    let blocker = plane(1.0, Mat4::from_translation(Vec3::new(1.0, 0.0, 1.0)), lambert(0.8))?;
    for kind in [LightKind::Directional, LightKind::Point, LightKind::RectArea { width: 0.2, height: 0.2 }] {
        let mut scene = traced(vec![floor.clone(), blocker.clone()], 16, 1);
        let intensity = match kind {
            LightKind::Directional => 2.0,
            LightKind::Point => 40.0,
            _ => 640.0,
        };
        scene.lights = vec![light(kind, Vec3::new(2.0, 0.0, 2.0), intensity)];
        let shadowed = linear(&render(&scene, 17, 17, 1)?, 8, 8);
        scene.lights[0].cast_shadow = false;
        let lit = linear(&render(&scene, 17, 17, 1)?, 8, 8);
        assert!(shadowed < 0.01 && lit > 0.1, "{kind:?}: {shadowed} {lit}");
    }
    Ok(())
}

#[test]
fn ambient_and_hemisphere_light_fills_only_what_sees_the_open_sky() -> Result<()> {
    let open = |kind: LightKind| -> Result<f32> {
        let mut scene = traced(vec![plane(6.0, Mat4::IDENTITY, lambert(0.5))?], 64, 2);
        scene.lights = vec![light(kind, Vec3::Z, 0.4)];
        Ok(linear(&render(&scene, 9, 9, 1)?, 4, 4))
    };
    assert!((open(LightKind::Ambient)? - 0.2).abs() < 0.006);
    let hemisphere = open(LightKind::Hemisphere { ground_color: Vec3::ZERO })?;
    assert!((hemisphere - 0.2 * 5.0 / 6.0).abs() < 0.01, "cosine weighted over the sky half: {hemisphere}");
    let mut boxed = closed_box(1)?;
    let plain = render(&boxed, 16, 16, 1)?;
    boxed.lights = vec![light(LightKind::Ambient, Vec3::Z, 1.0)];
    assert_eq!(plain, render(&boxed, 16, 16, 1)?);
    Ok(())
}

#[test]
fn a_mirror_shows_the_rect_light_that_the_camera_does_not() -> Result<()> {
    let mut mirror = Material::default();
    mirror.color = Vec4::ONE;
    mirror.metalness = 1.0;
    mirror.roughness = 0.0;
    let mut scene = traced(vec![plane(4.0, Mat4::IDENTITY, mirror)?], 64, 1);
    scene.lights = vec![light(LightKind::RectArea { width: 8.0, height: 8.0 }, Vec3::new(0.0, 0.0, 9.0), 0.5)];
    let seen = linear(&render(&scene, 17, 17, 1)?, 8, 8);
    assert!((seen - 0.5).abs() < 0.03, "a mirror shows the light's own brightness: {seen}");
    scene.objects.clear();
    assert_eq!(pixel(&render(&scene, 17, 17, 1)?, 8, 8), [0; 4]);
    Ok(())
}

#[test]
fn glass_behind_glass_still_shows_the_wall() -> Result<()> {
    let wall = plane(8.0, Mat4::IDENTITY, emitter(Vec3::X))?;
    let mut green = glass(0.0);
    green.color = Vec4::new(0.5, 1.0, 1.0, 1.0);
    let at = |z: f32| Mat4::from_translation(Vec3::Z * z);
    let scene = traced(vec![wall, plane(3.0, at(1.0), glass(0.0))?, plane(3.0, at(2.0), green)?], 512, 1);
    let seen = rgb(&render(&scene, 9, 9, 4)?, 4, 4);
    let through = (1.0 - 0.0769_f32).powi(2) * 0.5;
    assert!((seen.x - through).abs() < 0.03 && seen.y < 0.01, "two panes and one tint: {seen}");
    Ok(())
}

#[test]
fn thin_glass_over_nothing_stays_see_through() -> Result<()> {
    let image = render(&traced(vec![plane(3.0, Mat4::IDENTITY, glass(0.0))?], 256, 2), 9, 9, 1)?;
    let alpha = pixel(&image, 4, 4)[3];
    assert!((10..40).contains(&alpha), "only the reflection covers: {alpha}");
    Ok(())
}

#[test]
fn frosted_thin_glass_over_nothing_stays_see_through_under_a_sky() -> Result<()> {
    for roughness in [0.0, 0.5] {
        let mut pane = glass(0.0);
        pane.roughness = roughness;
        let scene = under_sky(traced(vec![plane(3.0, Mat4::IDENTITY, pane)?], 256, 2), vec![Vec3::ONE; 8], 4, 2)?;
        let alpha = pixel(&render(&scene, 9, 9, 1)?, 4, 4)[3];
        assert!((10..40).contains(&alpha), "roughness {roughness}: only the reflection covers: {alpha}");
    }
    Ok(())
}

#[test]
fn solid_glass_over_nothing_stays_see_through_under_a_sky() -> Result<()> {
    for shape in [primitive("sphere", &[1.0])?, primitive("box", &[2.0, 2.0, 0.4])?] {
        let body = object(shape, Mat4::IDENTITY, glass(1.0));
        let scene = under_sky(traced(vec![body], 256, 2), vec![Vec3::ONE; 8], 4, 2)?;
        let alpha = pixel(&render(&scene, 17, 17, 4)?, 8, 8)[3];
        assert!((4..40).contains(&alpha), "only the reflection covers: {alpha}");
    }
    Ok(())
}

#[test]
fn a_solid_glass_ball_turns_the_view_behind_it_around() -> Result<()> {
    let half = |x: f32, color: Vec3| plane(4.0, Mat4::from_translation(Vec3::new(x, 0.0, -3.0)), emitter(color));
    let ball = object(primitive("sphere", &[1.0])?, Mat4::IDENTITY, glass(2.0));
    let scene = traced(vec![half(-2.0, Vec3::X)?, half(2.0, Vec3::Y)?, ball], 64, 1);
    let image = render(&scene, 65, 65, 4)?;
    let (left, right) = (rgb(&image, 27, 32), rgb(&image, 37, 32));
    assert!(left.y > left.x + 0.3 && right.x > right.y + 0.3, "left {left}, right {right}");
    Ok(())
}

#[test]
fn thick_glass_takes_its_colour_from_the_distance_inside_it() -> Result<()> {
    let mut tinted = glass(2.0);
    tinted.attenuation_color = Vec3::new(1.0, 0.25, 0.25);
    tinted.attenuation_distance = 2.0;
    let slab = object(primitive("box", &[3.0, 3.0, 2.0])?, Mat4::IDENTITY, tinted);
    let wall = plane(8.0, Mat4::from_translation(Vec3::NEG_Z * 2.0), emitter(Vec3::ONE))?;
    let seen = rgb(&render(&traced(vec![wall, slab], 1024, 1), 9, 9, 4)?, 4, 4);
    assert!((seen.x - 0.92).abs() < 0.04 && (seen.y - 0.23).abs() < 0.03, "{seen}");
    Ok(())
}

#[test]
fn a_tinted_pane_colours_the_light_that_passes_through_it() -> Result<()> {
    let floor = plane(6.0, Mat4::IDENTITY, lambert(0.8))?;
    let mut red = glass(0.0);
    red.color = Vec4::new(1.0, 0.1, 0.1, 1.0);
    let pane = plane(1.0, Mat4::from_translation(Vec3::new(1.0, 0.0, 1.0)), red)?;
    let mut scene = traced(vec![floor, pane], 16, 1);
    scene.lights = vec![light(LightKind::Directional, Vec3::new(2.0, 0.0, 2.0), 2.0)];
    let seen = rgb(&render(&scene, 17, 17, 1)?, 8, 8);
    assert!(seen.x > 0.2 && seen.y < seen.x * 0.2, "{seen}");
    Ok(())
}

#[test]
fn lights_and_glass_give_the_same_bytes_for_any_worker_count() -> Result<()> {
    let mut scene = noisy_scene()?;
    scene.lights = vec![
        light(LightKind::RectArea { width: 2.0, height: 2.0 }, Vec3::new(1.0, 3.0, 2.0), 2.0),
        light(LightKind::Point, Vec3::new(-2.0, 2.0, 1.0), 4.0),
    ];
    scene.objects.push(object(primitive("sphere", &[0.4])?, Mat4::from_translation(Vec3::Z * 1.5), glass(0.8)));
    assert_eq!(render(&scene, 70, 50, 1)?, render(&scene, 70, 50, 4)?);
    Ok(())
}

#[test]
fn glass_over_a_solid_background_shows_the_background() -> Result<()> {
    let behind = Vec3::new(0.8, 0.6, 0.1);
    let over = |thing: Object| -> Result<Image> {
        let mut scene = traced(vec![thing], 512, 2);
        scene.background = Some(behind.extend(1.0));
        render(&scene, 17, 17, 4)
    };
    let mut tinted = glass(0.0);
    tinted.color = Vec4::new(0.5, 1.0, 1.0, 1.0);
    let pane = over(plane(1.0, Mat4::IDENTITY, tinted)?)?;
    let through = behind * Vec3::new(0.5, 1.0, 1.0) * (1.0 - 0.0769);
    assert!(rgb(&pane, 8, 8).distance(through) < 0.03, "a tinted pane: {}", rgb(&pane, 8, 8));
    assert!(rgb(&pane, 0, 0).distance(behind) < 0.01);
    let ball = over(object(primitive("sphere", &[1.0])?, Mat4::IDENTITY, glass(2.0)))?;
    assert!(rgb(&ball, 8, 8).distance(behind * 0.96) < 0.03, "a solid ball: {}", rgb(&ball, 8, 8));
    assert_eq!((pixel(&pane, 8, 8)[3], pixel(&ball, 8, 8)[3]), (255, 255));
    Ok(())
}

#[test]
fn glass_over_an_environment_backdrop_turns_with_the_backdrop() -> Result<()> {
    let row: Vec<Vec3> = (0..32).map(|x| if x < 16 { Vec3::X } else { Vec3::Y }).collect();
    let mut scene = under_sky(traced(Vec::new(), 256, 2), row.repeat(16), 32, 16)?;
    scene.background_environment = true;
    for turn in [0.0, std::f32::consts::PI] {
        scene.background_rotation = Some(turn);
        scene.objects.clear();
        let bare = rgb(&render(&scene, 17, 17, 4)?, 4, 8);
        scene.objects = vec![object(primitive("box", &[3.0, 3.0, 0.2])?, Mat4::IDENTITY, glass(0.2))];
        let paned = rgb(&render(&scene, 17, 17, 4)?, 4, 8);
        assert!(paned.distance(bare * 0.92) < 0.12, "turned {turn}: {paned} through glass, {bare} beside");
    }
    Ok(())
}

#[test]
fn a_lens_never_blurs_further_than_max_blur() -> Result<()> {
    let mut glow = lambert(0.0);
    glow.emissive = Vec3::ONE;
    let partly = |focus: f32, depth: f32| -> Result<usize> {
        let half = plane_at(5.0 - depth, glow.clone())?;
        let mut scene = traced(vec![half], 256, 1);
        let mut dof = Dof::default();
        (dof.focus_distance, dof.aperture, dof.max_blur) = (focus, 10.0, 0.05);
        scene.dof = Some(dof);
        let image = render(&scene, 64, 64, 4)?;
        Ok((0..64).filter(|&x| (8..248).contains(&pixel(&image, x, 32)[3])).count())
    };
    for (focus, depth) in [(6.0, 3.0), (6.0, 5.0), (2.0, 5.0)] {
        let soft = partly(focus, depth)?;
        assert!((3..=8).contains(&soft), "focus {focus}, edge at depth {depth}: {soft} soft pixels for a 3.2 px cap");
    }
    Ok(())
}

fn plane_at(z: f32, material: Material) -> Result<Object> {
    let depth = 5.0 - z;
    plane(depth, Mat4::from_translation(Vec3::new(-depth * 0.5, 0.0, z)), material)
}

fn noisy_room(samples: u32) -> Result<Scene> {
    let floor = plane(8.0, Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2), lambert(0.8))?;
    let mut red = lambert(0.8);
    red.color = Vec4::new(0.8, 0.1, 0.1, 1.0);
    let ball = object(primitive("sphere", &[0.7])?, Mat4::from_translation(Vec3::Y * 0.7), red);
    let lamp = object(primitive("sphere", &[0.5])?, Mat4::from_translation(Vec3::new(2.0, 1.5, 1.0)), {
        let mut glow = emitter(Vec3::splat(6.0));
        glow.double_sided = true;
        glow
    });
    let mut scene = traced(vec![floor, ball, lamp], samples, 3);
    scene.camera.position = Vec3::new(0.0, 3.0, 5.0);
    scene.camera.target = Vec3::new(0.0, 0.3, 0.0);
    Ok(scene)
}

fn error_against(image: &Image, reference: &Image) -> f32 {
    let total: f32 = image.rgba.iter().zip(&reference.rgba).map(|(&a, &b)| (f32::from(a) - f32::from(b)).powi(2)).sum();
    (total / image.rgba.len() as f32).sqrt()
}

#[test]
fn denoise_brings_a_grainy_frame_closer_to_the_converged_one() -> Result<()> {
    let reference = render(&noisy_room(1024)?, 64, 48, 8)?;
    let mut scene = noisy_room(16)?;
    let grainy = render(&scene, 64, 48, 4)?;
    if let Some(settings) = &mut scene.path {
        settings.denoise = true;
    }
    let smooth = render(&scene, 64, 48, 4)?;
    assert_eq!(smooth, render(&scene, 64, 48, 1)?);
    let (before, after) = (error_against(&grainy, &reference), error_against(&smooth, &reference));
    assert!(after < before * 0.7, "grain {before}, denoised {after}");
    Ok(())
}

fn mean_and_spread(image: &Image, channel: usize) -> (f32, f32) {
    let (side, inner) = (image.width as usize, image.width as usize / 4..image.width as usize * 3 / 4);
    let values: Vec<f32> = inner
        .clone()
        .flat_map(|y| inner.clone().map(move |x| (y * side + x) * 4 + channel))
        .map(|at| f32::from(image.rgba[at]))
        .collect();
    let mean = values.iter().sum::<f32>() / values.len() as f32;
    (mean, (values.iter().map(|value| (value - mean).powi(2)).sum::<f32>() / values.len() as f32).sqrt())
}

#[test]
fn denoise_smooths_what_the_view_passes_through() -> Result<()> {
    let faded = |opacity: f32| {
        let mut material = lambert(0.8);
        material.color.w = opacity;
        material
    };
    let mut frosted = glass(0.0);
    frosted.roughness = 0.5;
    let mut milky = glass(0.0);
    milky.transmission = 0.7;
    let cases =
        [("half", faded(0.5)), ("faint", faded(0.05)), ("clear", glass(0.0)), ("frosted", frosted), ("milky", milky)];
    for (name, material) in cases {
        for background in [None, Some(Vec4::new(0.05, 0.1, 0.4, 1.0))] {
            let square = plane(8.0, Mat4::IDENTITY, material.clone())?;
            let mut scene = under_sky(traced(vec![square], 32, 2), vec![Vec3::splat(0.8); 8], 4, 2)?;
            scene.background = background;
            let grainy = render(&scene, 64, 64, 4)?;
            if let Some(settings) = &mut scene.path {
                settings.denoise = true;
            }
            let smooth = render(&scene, 64, 64, 4)?;
            assert_eq!(smooth, render(&scene, 64, 64, 1)?);
            let channel = if background.is_some() { 0 } else { 3 };
            let ((mean, before), (kept, after)) =
                (mean_and_spread(&grainy, channel), mean_and_spread(&smooth, channel));
            let what = format!("{name} over {background:?}: spread {before} to {after}, mean {mean} to {kept}");
            assert!(before > 3.0 && after < before * 0.2, "{what}");
            assert!((mean - kept).abs() < 3.0, "{what}");
        }
    }
    Ok(())
}

#[test]
fn denoise_smooths_frosted_glass_and_keeps_the_backdrop_sharp_behind_clear_glass() -> Result<()> {
    let row: Vec<Vec3> = (0..256).map(|x| if x % 8 < 4 { Vec3::splat(0.1) } else { Vec3::splat(0.6) }).collect();
    let (_, grainy) = mean_and_spread(&behind_glass(&row, 0.5, false)?, 0);
    let (_, smooth) = mean_and_spread(&behind_glass(&row, 0.5, true)?, 0);
    assert!(grainy > 8.0 && smooth < grainy * 0.3, "frosted: {grainy} to {smooth}");
    let (_, stripes) = mean_and_spread(&behind_glass(&row, 0.0, false)?, 0);
    let (_, kept) = mean_and_spread(&behind_glass(&row, 0.0, true)?, 0);
    assert!(stripes > 30.0 && kept > stripes * 0.95, "clear: {stripes} to {kept}");
    Ok(())
}

fn behind_glass(row: &[Vec3], roughness: f32, denoise: bool) -> Result<Image> {
    let mut pane = glass(0.0);
    pane.roughness = roughness;
    let pane = plane(8.0, Mat4::IDENTITY, pane)?;
    let mut scene = under_sky(traced(vec![pane], 32, 2), row.repeat(128), row.len() as u32, 128)?;
    scene.background_environment = true;
    if let Some(settings) = &mut scene.path {
        settings.denoise = denoise;
    }
    render(&scene, 64, 64, 4)
}

#[test]
fn denoise_leaves_the_edge_of_a_solid_shape_over_nothing_alone() -> Result<()> {
    let square = plane(2.0, Mat4::from_rotation_z(0.3), lambert(0.8))?;
    let mut scene = under_sky(traced(vec![square], 32, 2), vec![Vec3::ONE; 8], 4, 2)?;
    let plain = render(&scene, 64, 64, 4)?;
    if let Some(settings) = &mut scene.path {
        settings.denoise = true;
    }
    let denoised = render(&scene, 64, 64, 4)?;
    let edge = plain.rgba.iter().skip(3).step_by(4).filter(|&&alpha| alpha > 0 && alpha < 255).count();
    assert!(edge > 50, "the edge crosses pixels: {edge}");
    for (index, (a, b)) in plain.rgba.as_chunks::<4>().0.iter().zip(denoised.rgba.as_chunks::<4>().0).enumerate() {
        assert_eq!(a[3], b[3], "coverage at {index}");
        assert!(b[3] == 0 || a[0].abs_diff(b[0]) < 24, "light at {index}: {a:?} {b:?}");
    }
    Ok(())
}

#[test]
fn denoise_keeps_a_noise_free_picture_on_a_surface() -> Result<()> {
    let checks: Vec<u8> = [255u8, 255, 255, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255].to_vec();
    let mut picture = Material::default();
    picture.color = Vec4::new(0.0, 0.0, 0.0, 1.0);
    picture.specular = 0.0;
    picture.emissive = Vec3::ONE;
    let mut nearest = Texture::from_srgb_rgba8(2, 2, &checks)?;
    nearest.filter = supermotion_3d::TextureFilter::Nearest;
    picture.emissive_map = Some(Arc::new(nearest));
    let mut scene = traced(vec![plane(3.0, Mat4::IDENTITY, picture)?], 16, 1);
    let plain = render(&scene, 48, 48, 4)?;
    if let Some(settings) = &mut scene.path {
        settings.denoise = true;
    }
    let denoised = render(&scene, 48, 48, 4)?;
    for (x, y) in [(20, 20), (28, 20), (23, 24), (25, 24)] {
        assert_eq!(pixel(&denoised, x, y), pixel(&plain, x, y), "at {x},{y}");
    }
    Ok(())
}

fn against_the_rasteriser(material: Material, lamp: Vec3) -> Result<(f32, f32)> {
    let mut scene = traced(vec![plane(6.0, Mat4::IDENTITY, material)?], 512, 1);
    scene.lights = vec![light(LightKind::Directional, lamp, 2.0)];
    let path = linear(&render(&scene, 17, 17, 4)?, 8, 8);
    scene.path = None;
    scene.antialias = 1;
    Ok((path, linear(&render(&scene, 17, 17, 1)?, 8, 8)))
}

#[test]
fn clearcoat_and_sheen_match_the_rasteriser_under_a_lamp() -> Result<()> {
    let base = lambert(0.05);
    let mut coated = base.clone();
    coated.clearcoat = 1.0;
    coated.clearcoat_roughness = 0.3;
    let mut velvet = base.clone();
    velvet.sheen = 1.0;
    velvet.sheen_roughness = 0.8;
    let (mirrored, grazing) = (Vec3::new(0.3, 0.0, 2.0), Vec3::new(2.0, 0.0, 0.5));
    for (name, material, lamp) in [("clearcoat", coated, mirrored), ("sheen", velvet, grazing)] {
        let bare = against_the_rasteriser(base.clone(), lamp)?.0;
        let (path, raster) = against_the_rasteriser(material, lamp)?;
        assert!(path > bare + 0.01, "{name} adds light: {path} over {bare}");
        assert!((path - raster).abs() < 0.015, "{name}: path {path}, raster {raster}");
    }
    Ok(())
}

#[test]
fn a_clearcoat_mirrors_the_sky_over_a_black_base() -> Result<()> {
    let mut coated = lambert(0.0);
    coated.clearcoat = 1.0;
    coated.clearcoat_roughness = 0.04;
    let scene = under_sky(traced(vec![plane(4.0, Mat4::IDENTITY, coated)?], 512, 1), vec![Vec3::ONE; 8], 4, 2)?;
    let got = linear(&render(&scene, 9, 9, 4)?, 4, 4);
    assert!((got - 0.04).abs() < 0.008, "{got}");
    Ok(())
}

#[test]
fn rough_glass_blurs_what_is_behind_it() -> Result<()> {
    let half = |x: f32, color: Vec3| plane(4.0, Mat4::from_translation(Vec3::new(x, 0.0, -2.0)), emitter(color));
    let seen = |roughness: f32, thickness: f32| -> Result<Image> {
        let mut pane = glass(thickness);
        pane.roughness = roughness;
        let body = if thickness > 0.0 {
            object(primitive("box", &[3.0, 3.0, thickness])?, Mat4::IDENTITY, pane)
        } else {
            plane(3.0, Mat4::IDENTITY, pane)?
        };
        render(&traced(vec![half(-2.0, Vec3::X)?, half(2.0, Vec3::Y)?, body], 256, 1), 33, 33, 4)
    };
    for thickness in [0.0, 0.2] {
        let (smooth, rough) = (seen(0.0, thickness)?, seen(0.5, thickness)?);
        assert!(rgb(&smooth, 14, 16).y < 0.02, "{}", rgb(&smooth, 14, 16));
        assert!(rgb(&rough, 14, 16).y > 0.1, "{}", rgb(&rough, 14, 16));
        assert_eq!(smooth, seen(0.05, thickness)?);
    }
    Ok(())
}

fn over_floor(body: Object, caustics: bool) -> Result<Scene> {
    let floor = plane(8.0, Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2), lambert(0.5))?;
    let mut scene = traced(vec![floor, body], 64, 1);
    scene.lights = vec![light(LightKind::Directional, Vec3::Y, 1.0)];
    scene.camera.position = Vec3::new(0.0, 1.2, 6.0);
    scene.camera.target = Vec3::ZERO;
    if let Some(settings) = &mut scene.path {
        settings.caustics = caustics;
    }
    Ok(scene)
}

#[test]
fn a_glass_ball_focuses_the_light_under_it() -> Result<()> {
    let ball = || -> Result<Object> {
        Ok(object(primitive("sphere", &[1.0])?, Mat4::from_translation(Vec3::Y * 1.6), glass(2.0)))
    };
    let open = linear(&render(&over_floor(ball()?, false)?, 33, 33, 4)?, 2, 28);
    let flat = linear(&render(&over_floor(ball()?, false)?, 33, 33, 4)?, 16, 16);
    let scene = over_floor(ball()?, true)?;
    let image = render(&scene, 33, 33, 4)?;
    assert_eq!(image, render(&scene, 33, 33, 1)?);
    let focused = linear(&image, 16, 16);
    assert!(flat < open * 1.05 && focused > open * 2.0, "open {open}, straight {flat}, focused {focused}");
    Ok(())
}

#[test]
fn a_glass_ball_still_focuses_light_that_crosses_a_thin_pane_first() -> Result<()> {
    let ball = object(primitive("sphere", &[1.0])?, Mat4::from_translation(Vec3::Y * 1.6), glass(2.0));
    let dim = || -> Result<Scene> {
        let mut scene = over_floor(ball.clone(), true)?;
        scene.lights[0].intensity = 0.2;
        Ok(scene)
    };
    let bare = linear(&render(&dim()?, 33, 33, 4)?, 16, 16);
    let flat = Mat4::from_translation(Vec3::Y * 3.2) * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    for roughness in [0.0, 0.5] {
        let mut pane = glass(0.0);
        pane.roughness = roughness;
        let mut scene = dim()?;
        scene.objects.push(plane(3.0, flat, pane)?);
        let paned = linear(&render(&scene, 33, 33, 4)?, 16, 16);
        assert!((paned - bare * 0.92).abs() < bare * 0.15, "roughness {roughness}: bare {bare}, under a pane {paned}");
    }
    Ok(())
}

#[test]
fn a_flat_slab_passes_the_same_light_with_and_without_caustics() -> Result<()> {
    let slab = || -> Result<Object> {
        let off_centre = Mat4::from_translation(Vec3::new(5.0, 3.0, 5.0));
        Ok(object(primitive("box", &[14.0, 0.2, 14.0])?, off_centre, glass(0.2)))
    };
    for kind in [LightKind::Directional, LightKind::Point, LightKind::RectArea { width: 0.5, height: 0.5 }] {
        let seen = |caustics: bool| -> Result<f32> {
            let mut scene = over_floor(slab()?, caustics)?;
            let intensity = match kind {
                LightKind::Directional => 1.0,
                LightKind::Point => 20.0,
                _ => 60.0,
            };
            scene.lights = vec![light(kind, Vec3::new(0.0, 4.0, 0.0), intensity)];
            if let LightKind::RectArea { .. } = kind {
                scene.lights[0].target = Vec3::ZERO;
            }
            if let Some(settings) = &mut scene.path {
                settings.samples = 256;
            }
            Ok(linear(&render(&scene, 17, 17, 4)?, 8, 8))
        };
        let (straight, traced) = (seen(false)?, seen(true)?);
        assert!(straight > 0.1 && (traced - straight).abs() < straight * 0.1, "{kind:?}: {straight} {traced}");
    }
    Ok(())
}

#[test]
fn glass_cut_into_touching_pieces_passes_the_same_caustic_light_as_one_piece() -> Result<()> {
    let slab = |x: [f32; 2], z: [f32; 2]| -> Result<Object> {
        let at = Vec3::new((x[0] + x[1]) * 0.5, 2.0, (z[0] + z[1]) * 0.5);
        let size = [x[1] - x[0], 0.1, z[1] - z[0]];
        Ok(object(primitive("box", &size)?, Mat4::from_translation(at), glass(0.1)))
    };
    let cuts: Vec<f32> =
        (0..8).flat_map(|cut| [cut as f32 * 0.5 - 2.0, cut as f32 * 0.5 - 1.92]).chain([2.0]).collect();
    let mut pieces = Vec::new();
    for x in cuts.windows(2) {
        for z in cuts.windows(2) {
            pieces.push(slab([x[0], x[1]], [z[0], z[1]])?);
        }
    }
    let lit = |body: Vec<Object>| -> Result<(f32, f32)> {
        let mut scene = over_floor(slab([-2.0, 2.0], [-2.0, 2.0])?, true)?;
        scene.objects.pop();
        scene.objects.extend(body);
        scene.camera.position = Vec3::new(0.0, 1.5, 0.01);
        scene.camera.fov_y_degrees = 60.0;
        let image = render(&scene, 64, 64, 4)?;
        assert_eq!(image, render(&scene, 64, 64, 1)?);
        Ok(mean_and_spread(&image, 0))
    };
    let ((whole, even), (cut, blotched)) = (lit(vec![slab([-2.0, 2.0], [-2.0, 2.0])?])?, lit(pieces)?);
    let what = format!("whole {whole} spread {even}, cut {cut} spread {blotched}");
    assert!((whole - cut).abs() < whole * 0.1 && blotched < even * 2.0, "{what}");
    Ok(())
}

#[test]
fn caustics_change_nothing_without_solid_glass() -> Result<()> {
    let mut scene = noisy_scene()?;
    scene.lights = vec![light(LightKind::Point, Vec3::new(-2.0, 2.0, 1.0), 4.0)];
    scene.objects.push(plane(1.0, Mat4::from_translation(Vec3::Z * 1.5), glass(0.0))?);
    let plain = render(&scene, 40, 30, 2)?;
    if let Some(settings) = &mut scene.path {
        settings.caustics = true;
    }
    assert_eq!(plain, render(&scene, 40, 30, 2)?);
    Ok(())
}

#[test]
fn a_window_gives_the_pixels_of_the_whole_picture_and_leaves_the_rest_empty() -> Result<()> {
    let (width, height) = (400, 300);
    let window = Window { x: 180, y: 130, width: 40, height: 30 };
    type Look = fn(&mut Scene);
    let looks: [(&str, Look); 4] = [
        ("plain", |_| {}),
        ("denoise", |scene| scene.path.as_mut().expect("a path").denoise = true),
        ("denoise and glow", |scene| {
            scene.path.as_mut().expect("a path").denoise = true;
            scene.bloom = Some(Bloom::default());
            let mut post = PostFx::default();
            (post.halation, post.chromatic_aberration, post.grain) = (0.8, 0.02, 0.05);
            scene.post = Some(post);
        }),
        ("dof", |scene| scene.dof = Some(Dof::default())),
    ];
    for (name, look) in looks {
        let mut scene = noisy_room(2)?;
        look(&mut scene);
        let whole = render(&scene, width, height, 4)?;
        let part = render_window(&[&scene], (width, height), Some(window), 3)?;
        for y in window.y..window.y + window.height {
            for x in window.x..window.x + window.width {
                assert_eq!(pixel(&part, x, y), pixel(&whole, x, y), "{name} at {x}, {y}");
            }
        }
        assert_eq!(pixel(&whole, 200, 290)[3], 255, "{name}: the floor reaches the bottom edge");
        assert_eq!(pixel(&part, 200, 290), [0; 4], "{name}: nothing is traced there");
    }
    Ok(())
}

#[test]
fn a_masked_light_skips_the_surface_and_its_lamp_still_shows_where_it_reaches() -> Result<()> {
    let masked = |mut material: Material, mask: u128| {
        material.set_light_mask(mask);
        material
    };
    let brightness = |kind: LightKind, material: Material, distance: f32, intensity: f32| -> Result<f32> {
        let mut scene = traced(vec![plane(4.0, Mat4::IDENTITY, material)?], 64, 1);
        scene.lights = vec![light(kind, Vec3::new(0.0, 0.0, distance), intensity)];
        let image = render(&scene, 17, 17, 1)?;
        assert_eq!(image, render(&scene, 17, 17, 4)?);
        Ok(linear(&image, 8, 8))
    };
    let panel = LightKind::RectArea { width: 2.0, height: 2.0 };
    for kind in [LightKind::Directional, LightKind::Point, panel, LightKind::Hemisphere { ground_color: Vec3::ONE }] {
        let reached = brightness(kind, lambert(0.8), 3.0, 4.0)?;
        let skipped = brightness(kind, masked(lambert(0.8), !1), 3.0, 4.0)?;
        assert!(reached > 0.05 && skipped == 0.0, "{kind:?}: {reached} {skipped}");
    }
    let mut mirror = Material::default();
    mirror.color = Vec4::ONE;
    mirror.metalness = 1.0;
    mirror.roughness = 0.0;
    let wall = LightKind::RectArea { width: 8.0, height: 8.0 };
    let shown = brightness(wall, masked(mirror.clone(), !2), 9.0, 0.5)?;
    assert!((shown - 0.5).abs() < 0.03, "a mirror that the lamp reaches shows it: {shown}");
    assert_eq!(brightness(wall, masked(mirror, !1), 9.0, 0.5)?, 0.0);
    Ok(())
}

#[test]
fn caustics_refuse_a_masked_light() -> Result<()> {
    let mut material = lambert(0.8);
    material.set_light_mask(!1);
    let mut scene = traced(vec![plane(4.0, Mat4::IDENTITY, material)?], 1, 1);
    scene.lights = vec![light(LightKind::Point, Vec3::Z * 3.0, 4.0)];
    render(&scene, 8, 8, 1)?;
    if let Some(settings) = &mut scene.path {
        settings.caustics = true;
    }
    let error = render(&scene, 8, 8, 1).expect_err("caustics with a masked light");
    assert_eq!(error.message(), "Scene3D: caustics does not support a Light with only or except");
    Ok(())
}
