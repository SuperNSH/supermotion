#![cfg(feature = "gpu")]

#[path = "support/graphics_card.rs"]
mod graphics_card;
#[path = "support/projection.rs"]
mod projection;

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};
use graphics_card::device;
use supermotion_3d::gpu::{GpuImage, GpuRenderer, render_gpu};
use supermotion_3d::{
    AlphaMode, Blending, Bloom, Dof, EnvMap, Environment, Fog, FontBook, GodRays, Image, Instance, LensBend, Light,
    LightKind, Material, Mesh, Object, Output, PathTrace, PostFx, Result, Scene, ShaderMaterial, Ssao, SurfaceMap,
    Text3DOptions, Texture, TextureFilter, TextureWrap, ToneMapping, lathe_mesh, parse_scene, primitive, render,
    render_scenes, srgb_color, text_mesh,
};

fn mesh(geometry: &str, args: &[f32], matrix: Mat4, material: Material) -> Result<Object> {
    Ok(Object::Mesh { mesh: Arc::new(primitive(geometry, args)?), matrix, material })
}

fn material(color: Vec4, metalness: f32, roughness: f32) -> Material {
    let mut material = Material::default();
    material.color = color;
    material.metalness = metalness;
    material.roughness = roughness;
    material
}

fn light(kind: LightKind, position: Vec3, intensity: f32, color: Vec3) -> Light {
    let mut light = Light::default();
    light.kind = kind;
    light.position = position;
    light.intensity = intensity;
    light.color = color;
    light
}

fn pbr_scene(antialias: u32) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.shadows = true;
    scene.antialias = antialias;
    scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
    scene.camera.position = Vec3::new(0.4, 1.2, 4.6);
    scene.camera.target = Vec3::new(0.0, -0.1, 0.0);
    scene.lights = vec![
        light(LightKind::Directional, Vec3::new(2.0, 4.0, 3.0), 2.2, Vec3::ONE),
        light(LightKind::Point, Vec3::new(-1.6, 1.2, 1.4), 3.0, Vec3::new(1.0, 0.6, 0.3)),
        light(LightKind::Spot { cone_degrees: 28.0 }, Vec3::new(0.0, 3.0, 1.0), 6.0, Vec3::new(0.4, 0.7, 1.0)),
        light(LightKind::Ambient, Vec3::ZERO, 0.08, Vec3::ONE),
    ];
    let mut glass = material(Vec4::new(0.3, 0.8, 1.0, 0.45), 0.0, 0.1);
    glass.alpha_mode = AlphaMode::Blend;
    let mut wire = material(Vec4::new(1.0, 0.9, 0.2, 1.0), 0.0, 0.5);
    wire.wireframe = true;
    let mut faceted = material(Vec4::new(0.9, 0.3, 0.6, 1.0), 0.2, 0.6);
    faceted.flat_shading = true;
    let mut fonts = FontBook::new();
    fonts.register_bytes(include_bytes!("../../nsh-render/fonts/Inter-Bold.ttf").as_slice())?;
    let mut options = Text3DOptions::default();
    options.size = 0.6;
    options.depth = 0.15;
    let text = text_mesh("GPU", &options, &fonts)?;
    scene.objects = vec![
        mesh(
            "sphere",
            &[0.6],
            Mat4::from_translation(Vec3::new(-0.9, 0.0, 0.0)),
            material(Vec4::new(0.95, 0.2, 0.15, 1.0), 0.0, 0.35),
        )?,
        mesh(
            "torus",
            &[0.5, 0.18],
            Mat4::from_translation(Vec3::new(0.9, 0.05, -0.2)),
            material(Vec4::new(0.95, 0.8, 0.4, 1.0), 1.0, 0.25),
        )?,
        mesh(
            "box",
            &[0.5, 0.5, 0.5],
            Mat4::from_translation(Vec3::new(0.2, -0.3, 0.9)) * Mat4::from_rotation_y(0.6),
            faceted,
        )?,
        mesh(
            "box",
            &[5.0, 0.1, 5.0],
            Mat4::from_translation(Vec3::new(0.0, -0.65, 0.0)),
            material(Vec4::new(0.8, 0.8, 0.82, 1.0), 0.0, 0.8),
        )?,
        mesh("sphere", &[0.35], Mat4::from_translation(Vec3::new(0.15, 0.25, 1.4)), glass)?,
        mesh("box", &[0.6, 0.6, 0.6], Mat4::from_translation(Vec3::new(1.4, -0.3, 1.0)), wire)?,
        Object::Mesh {
            mesh: Arc::new(text),
            matrix: Mat4::from_translation(Vec3::new(-0.6, 0.75, -0.6)),
            material: material(Vec4::new(0.2, 0.9, 0.5, 1.0), 0.0, 0.4),
        },
        Object::Line {
            points: vec![Vec3::new(-1.8, -0.5, 1.2), Vec3::new(-1.0, -0.2, 1.6), Vec3::new(-0.4, -0.5, 2.0)],
            width: 0.05,
            color: Vec4::new(1.0, 0.4, 0.9, 1.0),
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: Vec::new(),
        },
    ];
    Ok(scene)
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let squared: f64 = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
    let mse = squared / a.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

fn ssim(a: &[u8], b: &[u8], width: usize, height: usize) -> f64 {
    let luma = |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let (mut total, mut windows) = (0.0, 0.0);
    for wy in (0..height.saturating_sub(7)).step_by(8) {
        for wx in (0..width.saturating_sub(7)).step_by(8) {
            let at = |i: usize| ((wy + i / 8) * width + wx + i % 8) * 4;
            let xs: Vec<f64> = (0..64).map(|i| luma(&a[at(i)..at(i) + 3])).collect();
            let ys: Vec<f64> = (0..64).map(|i| luma(&b[at(i)..at(i) + 3])).collect();
            let (mx, my) = (xs.iter().sum::<f64>() / 64.0, ys.iter().sum::<f64>() / 64.0);
            let vx = xs.iter().map(|x| (x - mx).powi(2)).sum::<f64>() / 63.0;
            let vy = ys.iter().map(|y| (y - my).powi(2)).sum::<f64>() / 63.0;
            let cov = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / 63.0;
            total += ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2));
            windows += 1.0;
        }
    }
    total / windows
}

fn gpu_image(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, width: u32, height: u32) -> Image {
    render_gpu(device, queue, scene, width, height).expect("a GPU render").read(device, queue).expect("a readback")
}

#[test]
fn the_gpu_renderer_matches_the_cpu_renderer_on_a_pbr_scene_with_shadows_and_text() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    for antialias in [1, 2, 4] {
        let scene = pbr_scene(antialias)?;
        let cpu = render(&scene, 320, 240, 4)?;
        let gpu = gpu_image(&device, &queue, &scene, 320, 240);
        assert_eq!((gpu.width, gpu.height), (320, 240));
        let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 320, 240));
        eprintln!("antialias {antialias}: {db:.2} dB, SSIM {similar:.5}");
        let (least_db, least_ssim) = if antialias == 1 { (50.0, 0.999) } else { (37.0, 0.99) };
        assert!(db >= least_db && similar >= least_ssim, "antialias {antialias}: {db:.2} dB, SSIM {similar:.5}");
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_paints_the_same_bytes_from_any_number_of_threads() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let scene = Arc::new(pbr_scene(2)?);
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let paint = |renderer: &GpuRenderer, scene: &Scene| {
        let image = renderer.encode_and_submit(scene, 200, 150).expect("encodes");
        blake3::hash(&image.read(&device, &queue).expect("a readback").rgba)
    };
    let one = paint(&renderer, &scene);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (renderer, scene) = (renderer.clone(), scene.clone());
                let paint = &paint;
                scope.spawn(move || paint(&renderer, &scene))
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().expect("a thread")).collect()
    });
    assert!(hashes.iter().all(|hash| *hash == one), "four threads paint the bytes one does");
    Ok(())
}

#[test]
fn a_shadow_darkens_the_floor_under_the_sphere_on_the_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.antialias = 1;
    scene.camera.position = Vec3::new(0.0, 4.0, 0.01);
    scene.camera.target = Vec3::ZERO;
    scene.lights = vec![light(LightKind::Directional, Vec3::new(3.0, 5.0, 0.0), 2.0, Vec3::ONE)];
    scene.objects = vec![
        mesh("sphere", &[0.5], Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)), material(Vec4::ONE, 0.0, 0.9))?,
        mesh("box", &[6.0, 0.1, 6.0], Mat4::IDENTITY, material(Vec4::ONE, 0.0, 0.9))?,
    ];
    scene.shadows = false;
    let lit = gpu_image(&device, &queue, &scene, 96, 96);
    scene.shadows = true;
    let shadowed = gpu_image(&device, &queue, &scene, 96, 96);
    let darkest = lit.rgba.iter().zip(&shadowed.rgba).map(|(a, b)| i32::from(*a) - i32::from(*b)).max().unwrap_or(0);
    assert!(darkest >= 60, "the sphere's shadow darkens the floor by {darkest}");
    let cpu = render(&scene, 96, 96, 2)?;
    assert!(psnr(&cpu.rgba, &shadowed.rgba) >= 34.0, "the GPU shadow matches the CPU's");
    Ok(())
}

#[path = "support/look_scene.rs"]
#[allow(dead_code)]
mod look;

#[test]
fn the_gpu_renderer_matches_the_cpu_on_fog_bloom_tone_mapping_and_a_shadow_catcher() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let scene = look::look_scene()?;
    let cpu = render(&scene, 240, 180, 4)?;
    let gpu = gpu_image(&device, &queue, &scene, 240, 180);
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
    eprintln!("look: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 37.0 && similar >= 0.99, "look: {db:.2} dB, SSIM {similar:.5}");
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let paint = |renderer: &GpuRenderer| {
        blake3::hash(
            &renderer
                .encode_and_submit(&scene, 160, 120)
                .expect("encodes")
                .read(&device, &queue)
                .expect("a readback")
                .rgba,
        )
    };
    let one = paint(&renderer);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let renderer = renderer.clone();
                let paint = &paint;
                scope.spawn(move || paint(&renderer))
            })
            .collect();
        handles.into_iter().map(|handle| handle.join().expect("a thread")).collect()
    });
    assert!(hashes.iter().all(|hash| *hash == one), "four threads paint the bytes one does");
    Ok(())
}

fn side_output_scene() -> Result<Scene> {
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(1.5, 1.5, 4.5);
    scene.antialias = 2;
    let turned = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.6)) * Mat4::from_rotation_y(0.5);
    scene.objects = vec![
        mesh("box", &[1.0, 1.0, 1.0], turned, Material::default())?,
        mesh("sphere", &[1.0, 32.0, 16.0], Mat4::from_translation(Vec3::new(-0.5, 0.0, -1.0)), Material::default())?,
        Object::Line {
            points: vec![Vec3::new(-2.0, 1.3, 0.0), Vec3::new(2.0, 1.3, 0.0)],
            width: 0.2,
            color: Vec4::ONE,
            matrix: Mat4::IDENTITY,
            closed: false,
            dash_size: 0.0,
            gap_size: 0.0,
            dash_scale: 1.0,
            dash_offset: 0.0,
            colors: Vec::new(),
        },
        Object::Sprite {
            position: Vec3::new(1.2, -0.8, 0.5),
            size: Vec2::splat(0.8),
            center: Vec2::splat(0.5),
            rotation: 0.3,
            color: Vec4::ONE,
            size_attenuation: true,
            blending: Blending::Normal,
            depth_test: true,
            texture: None,
            matrix: Mat4::IDENTITY,
            axis_lock_y: false,
            soft: 0.0,
        },
    ];
    scene.object_ids = vec![1, 2, 3, 4];
    Ok(scene)
}

#[test]
fn named_outputs_of_one_draw_are_the_pictures_the_gpu_draws_alone() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let outputs = [
        Output::Normal,
        Output::Depth { near: 2.0, far: 9.0 },
        Output::Matte { ids: vec![1] },
        Output::Matte { ids: vec![2, 3] },
        Output::Matte { ids: vec![4] },
        Output::ObjectId,
    ];
    let renderer = GpuRenderer::new(&device, &queue)?;
    let read = |image: &GpuImage| image.read(&device, &queue).map(|image| image.rgba);
    let bend = LensBend::Radial { k1: -0.2, k2: 0.0 };
    for (antialias, lens, frames) in [(1, None, 1), (2, None, 1), (4, None, 1), (2, Some(bend), 1), (2, None, 3)] {
        let mut scene = side_output_scene()?;
        (scene.antialias, scene.lens) = (antialias, lens);
        let label = format!("antialias {antialias}, lens {lens:?}, {frames} frames");
        let draw = |scene: &Scene| renderer.encode_and_submit_scenes(&vec![scene; frames], 160, 120);
        let picture = read(&draw(&scene)?)?;
        let mut named = scene.clone();
        named.outputs = outputs.iter().enumerate().map(|(at, output)| (format!("o{at}"), output.clone())).collect();
        let drawn = renderer.encode_and_submit_outputs(&vec![&named; frames], 160, 120)?;
        assert_eq!(drawn.len(), 1 + outputs.len(), "{label}");
        assert!(read(&drawn[0])? == picture, "{label}: the picture itself");
        for (output, image) in outputs.iter().zip(&drawn[1..]) {
            scene.output = output.clone();
            let (alone, shared) = (read(&draw(&scene)?)?, read(image)?);
            if *output == Output::ObjectId {
                assert!(shared == alone, "{label}: ids are exact");
            }
            let db = psnr(&shared, &alone);
            assert!(db >= 50.0, "{label}: {output:?} is {db:.2} dB from the picture drawn alone");
        }
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_every_side_output() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let outputs =
        [Output::Depth { near: 2.0, far: 9.0 }, Output::Normal, Output::ObjectId, Output::Matte { ids: vec![2] }];
    let mut scene = side_output_scene()?;
    for (output, antialias) in outputs.iter().flat_map(|output| [(output, 1), (output, 2)]) {
        scene.output = output.clone();
        scene.antialias = antialias;
        let cpu = render(&scene, 160, 120, 0)?;
        let gpu = gpu_image(&device, &queue, &scene, 160, 120);
        let off = cpu
            .rgba
            .chunks(4)
            .zip(gpu.rgba.chunks(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 1))
            .count();
        let similar = ssim(&cpu.rgba, &gpu.rgba, 160, 120);
        eprintln!("{output:?} antialias {antialias}: {off} pixels off, SSIM {similar:.5}");
        assert!(similar >= 0.98, "{output:?} antialias {antialias}: SSIM {similar:.5}");
        if antialias == 1 || *output == Output::ObjectId {
            assert!(off <= 20, "{output:?} antialias {antialias}: {off} pixels differ");
        }
        let renderer = GpuRenderer::new(&device, &queue)?;
        let blurred = renderer.encode_and_submit_scenes(&[&scene, &scene, &scene], 160, 120)?.read(&device, &queue)?;
        assert!(psnr(&blurred.rgba, &gpu.rgba) >= 48.0, "{output:?}: motion blur of a still scene changes it");
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_hands_back_the_cpu_traced_picture_of_a_path_scene() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let traced = |mut scene: Scene| {
        scene.lights.retain(|light| !matches!(light.kind, LightKind::Ambient));
        scene.objects.retain(|object| matches!(object, Object::Mesh { material, .. } if !material.wireframe));
        let mut settings = PathTrace::default();
        (settings.samples, settings.bounces) = (2, 2);
        scene.path = Some(settings);
        scene
    };
    let (one, two) = (traced(pbr_scene(1)?), traced(pbr_scene(1)?));
    let read = |image| renderer.read_image(&image).map(|image| image.rgba);
    assert!(read(renderer.encode_and_submit(&one, 96, 72)?)? == render(&one, 96, 72, 4)?.rgba);
    let mut moved = two;
    moved.camera.position.x += 0.5;
    let blurred = read(renderer.encode_and_submit_scenes(&[&one, &moved], 96, 72)?)?;
    assert!(blurred == render_scenes(&[&one, &moved], 96, 72, 4)?.rgba);
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_agx_highlights() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = look::look_scene()?;
    scene.tone_mapping = supermotion_3d::ToneMapping::AgX;
    scene.exposure = 6.0;
    let cpu = render(&scene, 240, 180, 4)?;
    let gpu = gpu_image(&device, &queue, &scene, 240, 180);
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
    eprintln!("agx: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 37.0 && similar >= 0.99, "agx: {db:.2} dB, SSIM {similar:.5}");
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_triplanar_maps() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let turned = Mat4::from_rotation_y(0.6) * Mat4::from_rotation_x(0.4);
    let mut scene = parse_scene(&projection::triplanar_box(0.0), &mut projection::Stock)?;
    let lit = scene.objects.clone();
    for object in lit {
        let Object::Mesh { mesh, mut material, .. } = object else { continue };
        material.unlit = false;
        material.roughness_map = material.texture.clone();
        material.triplanar = Some(1.3);
        scene.objects = vec![Object::Mesh { mesh, matrix: turned, material }];
    }
    scene.lights = vec![light(LightKind::Directional, Vec3::new(2.0, 4.0, 5.0), 2.0, Vec3::ONE)];
    let cpu = render(&scene, 240, 180, 4)?;
    let gpu = gpu_image(&device, &queue, &scene, 240, 180);
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
    eprintln!("triplanar: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 37.0 && similar >= 0.99, "triplanar: {db:.2} dB, SSIM {similar:.5}");
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_light_maps() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    for (name, json) in [("stripes", projection::striped_floor()), ("caustics", projection::caustics(0.7))] {
        let scene = parse_scene(&json, &mut projection::Stock)?;
        let cpu = render(&scene, 240, 180, 4)?;
        let gpu = gpu_image(&device, &queue, &scene, 240, 180);
        let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
        eprintln!("{name}: {db:.2} dB, SSIM {similar:.5}");
        assert!(db >= 37.0 && similar >= 0.99, "{name}: {db:.2} dB, SSIM {similar:.5}");
    }
    Ok(())
}

#[test]
fn the_gpu_shadow_catcher_is_dark_in_shadow_and_clear_where_lit() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = look::look_scene()?;
    scene.camera.position = Vec3::new(0.0, 4.0, 0.01);
    scene.fog = None;
    scene.bloom = None;
    scene.environment = Environment::None;
    scene.background = None;
    scene.objects.truncate(2);
    let image = gpu_image(&device, &queue, &scene, 96, 96);
    let at = |x: u32, y: u32| image.rgba[((y * 96 + x) * 4) as usize..][..4].to_vec();
    assert!(at(20, 48)[3] > 150 && at(20, 48)[0] < 10, "the shadow is dark: {:?}", at(20, 48));
    assert_eq!(at(90, 48)[3], 0, "the lit catcher is clear");
    Ok(())
}

#[test]
fn extreme_hdr_emissive_bloom_stays_bright_without_f16_nan_corruption() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    for tone in [supermotion_3d::ToneMapping::Aces, supermotion_3d::ToneMapping::Neutral] {
        for emissive_val in [10_000.0, 100_000.0] {
            let mut scene = Scene::default();
            scene.environment = Environment::None;
            scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
            scene.tone_mapping = tone;
            scene.exposure = 10.0;
            let mut bloom = supermotion_3d::Bloom::default();
            bloom.threshold = 1.0;
            bloom.intensity = 0.8;
            bloom.radius = 0.08;
            scene.bloom = Some(bloom);
            scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
            scene.camera.target = Vec3::ZERO;
            let mut emissive = Material::default();
            emissive.color = Vec4::new(0.0, 0.0, 0.0, 1.0);
            emissive.emissive = Vec3::splat(emissive_val);
            scene.objects = vec![mesh("sphere", &[0.5], Mat4::IDENTITY, emissive)?];
            let image = gpu_image(&device, &queue, &scene, 96, 96);
            let at = |x: u32, y: u32| &image.rgba[((y * 96 + x) * 4) as usize..][..4];
            let center = at(48, 48);
            let halo = at(64, 48);
            assert!(
                center[0] >= 250 && center[1] >= 250 && center[2] >= 250,
                "center should clamp white for {tone:?} emissive={emissive_val}: {center:?}"
            );
            assert!(
                halo[0] >= 200 && halo[1] >= 200 && halo[2] >= 200,
                "bloom halo should stay bright for {tone:?} emissive={emissive_val}: {halo:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn unlit_multi_maps_uv_repeat_and_vertex_colors_match_cpu_on_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.env_intensity = 0.6;
    scene.antialias = 2;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = Some(Vec4::new(0.04, 0.05, 0.08, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.6, 4.2);
    scene.camera.target = Vec3::ZERO;
    scene.lights = vec![
        light(LightKind::Directional, Vec3::new(2.0, 3.0, 2.5), 2.2, Vec3::ONE),
        light(
            LightKind::Hemisphere { ground_color: srgb_color(0.25, 0.12, 0.08) },
            Vec3::Y,
            0.7,
            srgb_color(0.5, 0.75, 1.0),
        ),
    ];

    let checker =
        Texture::from_srgb_rgba8(2, 2, &[240, 60, 60, 255, 60, 240, 120, 255, 60, 120, 240, 255, 240, 220, 60, 255])?
            .with_repeat(glam::Vec2::new(2.0, 3.0));
    let emissive = Texture::from_srgb_rgba8(2, 2, &[0, 0, 0, 255, 180, 90, 20, 255, 20, 140, 220, 255, 0, 0, 0, 255])?
        .with_repeat(glam::Vec2::new(2.0, 2.0));
    let normal = Texture::from_linear_rgba8(
        2,
        2,
        &[180, 128, 220, 255, 80, 128, 220, 255, 128, 180, 220, 255, 128, 80, 220, 255],
    )?;
    let metal_rough =
        Texture::from_linear_rgba8(2, 2, &[0, 60, 230, 255, 0, 220, 20, 255, 0, 140, 180, 255, 0, 90, 80, 255])?;
    let ao = Texture::from_linear_rgba8(
        2,
        2,
        &[255, 255, 255, 255, 90, 90, 90, 255, 140, 140, 140, 255, 220, 220, 220, 255],
    )?;

    let mut pbr_maps = Material::default();
    pbr_maps.metalness = 1.0;
    pbr_maps.roughness = 1.0;
    pbr_maps.emissive = Vec3::splat(0.5);
    pbr_maps.texture = Some(Arc::new(checker));
    pbr_maps.emissive_map = Some(Arc::new(emissive));
    pbr_maps.normal_map = Some(Arc::new(normal));
    pbr_maps.roughness_map = Some(Arc::new(metal_rough));
    pbr_maps.metalness_from_roughness = true;
    pbr_maps.ao_map = Some(Arc::new(ao));

    let mut unlit = Material::default();
    unlit.color = srgb_color(0.2, 0.8, 0.4).extend(1.0);
    unlit.unlit = true;

    let lathe_profile = [glam::Vec2::new(0.2, -0.5), glam::Vec2::new(0.5, 0.0), glam::Vec2::new(0.25, 0.5)];
    let lathe_colors = [
        srgb_color(1.0, 0.2, 0.2).extend(1.0),
        srgb_color(0.2, 1.0, 0.3).extend(1.0),
        srgb_color(0.2, 0.4, 1.0).extend(1.0),
    ];
    let lathe = lathe_mesh(&lathe_profile, 24, 0.0, std::f32::consts::TAU, Some(&lathe_colors))?;

    let mut custom = Mesh::default();
    custom.positions = vec![Vec3::new(-0.4, -0.35, 0.0), Vec3::new(0.4, -0.35, 0.0), Vec3::new(0.0, 0.45, 0.0)];
    custom.normals = vec![Vec3::Z; 3];
    custom.uvs = vec![glam::Vec2::ZERO, glam::Vec2::X, glam::Vec2::new(0.5, 1.0)];
    custom.colors = vec![
        srgb_color(1.0, 0.1, 0.1).extend(1.0),
        srgb_color(0.1, 1.0, 0.1).extend(1.0),
        srgb_color(0.1, 0.2, 1.0).extend(1.0),
    ];
    custom.indices = vec![0, 1, 2];

    scene.objects = vec![
        mesh("plane", &[1.3, 1.3], Mat4::from_translation(Vec3::new(-1.15, 0.0, 0.0)), pbr_maps)?,
        mesh("box", &[0.7, 0.7, 0.7], Mat4::from_translation(Vec3::new(0.0, 0.55, 0.0)), unlit)?,
        Object::Mesh {
            mesh: Arc::new(lathe),
            matrix: Mat4::from_translation(Vec3::new(1.15, 0.0, 0.0)),
            material: material(Vec4::ONE, 0.1, 0.45),
        },
        Object::Mesh {
            mesh: Arc::new(custom),
            matrix: Mat4::from_translation(Vec3::new(0.0, -0.55, 0.2)),
            material: material(Vec4::ONE, 0.0, 0.6),
        },
    ];

    let cpu = render(&scene, 240, 180, 4)?;
    let cpu1 = render(&scene, 240, 180, 1)?;
    assert_eq!(cpu.rgba, cpu1.rgba, "CPU 1T == 4T");
    let gpu = gpu_image(&device, &queue, &scene, 240, 180);
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
    eprintln!("cinema maps/unlit/hemi/vcolor: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 36.0 && similar >= 0.99, "cinema parity: {db:.2} dB, SSIM {similar:.5}");

    let unlit_px = &gpu.rgba[((50 * 240 + 120) * 4) as usize..][..4];
    assert!(
        (i32::from(unlit_px[0]) - 51).abs() <= 2
            && (i32::from(unlit_px[1]) - 204).abs() <= 2
            && (i32::from(unlit_px[2]) - 102).abs() <= 2,
        "unlit box renders exact linear sRGB color unaffected by lights: {unlit_px:?}"
    );
    Ok(())
}

#[test]
fn instanced_additive_and_shadow_tuning_match_cpu_and_stay_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.env_intensity = 0.0;
    scene.shadows = true;
    scene.antialias = 2;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = Some(Vec4::new(0.05, 0.05, 0.07, 1.0));
    scene.camera.position = Vec3::new(0.0, 2.4, 4.4);
    scene.camera.target = Vec3::new(0.0, 0.1, 0.0);
    let mut sun = light(LightKind::Directional, Vec3::new(2.2, 4.0, 1.8), 1.8, Vec3::ONE);
    sun.shadow_map_size = Some(512);
    sun.shadow_softness = 2.0;
    sun.shadow_strength = 0.65;
    sun.shadow_bounds = Some(4.0);
    scene.lights = vec![sun, light(LightKind::Ambient, Vec3::ZERO, 0.15, Vec3::ONE)];

    let cube = Arc::new(primitive("box", &[0.45, 0.45, 0.45])?);
    let instances = vec![
        Instance {
            matrix: Mat4::from_translation(Vec3::new(-0.9, 0.45, 0.0)),
            color: srgb_color(0.95, 0.25, 0.2).extend(1.0),
            attrs: Vec4::ZERO,
        },
        Instance {
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.45, 0.0)) * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
            color: srgb_color(0.2, 0.9, 0.35).extend(1.0),
            attrs: Vec4::ZERO,
        },
        Instance {
            matrix: Mat4::from_translation(Vec3::new(0.9, 0.45, 0.0)),
            color: srgb_color(0.25, 0.45, 0.98).extend(1.0),
            attrs: Vec4::ZERO,
        },
    ];

    let mut glow_mat = Material::default();
    glow_mat.color = srgb_color(0.4, 0.3, 0.1).extend(0.6);
    glow_mat.unlit = true;
    glow_mat.blending = Blending::Additive;
    glow_mat.cast_shadow = false;
    glow_mat.receive_shadow = false;

    let glow_instances = vec![
        Instance { matrix: Mat4::from_translation(Vec3::new(-0.2, 0.5, 0.55)), color: Vec4::ONE, attrs: Vec4::ZERO },
        Instance { matrix: Mat4::from_translation(Vec3::new(0.2, 0.5, 0.55)), color: Vec4::ONE, attrs: Vec4::ZERO },
    ];

    scene.objects = vec![
        mesh(
            "box",
            &[6.0, 0.1, 6.0],
            Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)),
            material(Vec4::splat(0.75), 0.0, 0.85),
        )?,
        Object::InstancedMesh {
            mesh: cube,
            matrix: Mat4::IDENTITY,
            material: material(Vec4::ONE, 0.1, 0.5),
            instances,
        },
        Object::InstancedMesh {
            mesh: Arc::new(primitive("sphere", &[0.32])?),
            matrix: Mat4::IDENTITY,
            material: glow_mat.clone(),
            instances: glow_instances,
        },
        mesh("plane", &[0.8, 0.8], Mat4::from_translation(Vec3::new(0.0, 0.5, 0.7)), glow_mat)?,
    ];

    let cpu1 = render(&scene, 200, 150, 1)?;
    let cpu4 = render(&scene, 200, 150, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "instanced + additive + shadow tuning CPU 1T == 4T");
    let gpu = gpu_image(&device, &queue, &scene, 200, 150);
    let (db, similar) = (psnr(&cpu4.rgba, &gpu.rgba), ssim(&cpu4.rgba, &gpu.rgba, 200, 150));
    eprintln!("instanced/additive/shadow-tuning: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 35.0 && similar >= 0.99, "instanced parity: {db:.2} dB, SSIM {similar:.5}");

    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let scene = Arc::new(scene);
    let one = blake3::hash(&renderer.encode_and_submit(&scene, 160, 120)?.read(&device, &queue)?.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (r, s) = (renderer.clone(), scene.clone());
                let (d, q) = (&device, &queue);
                scope.spawn(move || blake3::hash(&r.encode_and_submit(&s, 160, 120).unwrap().read(d, q).unwrap().rgba))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == one), "GPU 1T == 4T deterministic");
    Ok(())
}

#[test]
fn env_intensity_scales_environment_ibl_on_cpu_and_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make = |intensity: f32| -> Result<Scene> {
        let mut scene = Scene::default();
        scene.environment = Environment::Studio;
        scene.env_intensity = intensity;
        scene.antialias = 1;
        scene.tone_mapping = ToneMapping::Linear;
        scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
        scene.camera.position = Vec3::new(0.0, 0.0, 3.0);
        scene.camera.target = Vec3::ZERO;
        scene.objects = vec![mesh("sphere", &[0.8], Mat4::IDENTITY, material(Vec4::splat(0.6), 0.2, 0.5))?];
        Ok(scene)
    };
    let zero_cpu = render(&make(0.0)?, 64, 64, 1)?;
    let zero_gpu = gpu_image(&device, &queue, &make(0.0)?, 64, 64);
    let one_gpu = gpu_image(&device, &queue, &make(1.0)?, 64, 64);
    let two_gpu = gpu_image(&device, &queue, &make(2.0)?, 64, 64);
    let center = |img: &Image| img.rgba[((32 * 64 + 32) * 4) as usize];
    assert_eq!(center(&zero_cpu), 0, "envIntensity 0 produces dark sphere on CPU");
    assert_eq!(center(&zero_gpu), 0, "envIntensity 0 produces dark sphere on GPU");
    assert!(center(&one_gpu) > 40, "envIntensity 1 illuminates sphere: {}", center(&one_gpu));
    assert!(center(&two_gpu) > center(&one_gpu) + 20, "envIntensity 2 is brighter than 1");
    Ok(())
}

#[test]
fn instanced_auto_per_instance_alpha_and_additive_over_translucent_match_cpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.antialias = 1;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = Some(Vec4::new(0.1, 0.2, 0.8, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    scene.camera.target = Vec3::ZERO;
    scene.lights = vec![light(LightKind::Ambient, Vec3::ZERO, 1.0, Vec3::ONE)];

    let mut auto_mat = Material::default();
    auto_mat.color = Vec4::ONE;
    auto_mat.unlit = true;
    auto_mat.alpha_mode = AlphaMode::Auto;

    let mut glass_mat = Material::default();
    glass_mat.color = srgb_color(0.1, 0.85, 0.2).extend(0.5);
    glass_mat.unlit = true;
    glass_mat.alpha_mode = AlphaMode::Blend;

    let mut add_mat = Material::default();
    add_mat.color = srgb_color(0.8, 0.2, 0.1).extend(0.6);
    add_mat.unlit = true;
    add_mat.blending = Blending::Additive;

    scene.objects = vec![
        mesh("plane", &[1.6, 1.6], Mat4::from_translation(Vec3::new(0.7, 0.0, 0.0)), glass_mat)?,
        Object::InstancedMesh {
            mesh: Arc::new(primitive("plane", &[1.2, 1.2])?),
            matrix: Mat4::IDENTITY,
            material: auto_mat,
            instances: vec![Instance {
                matrix: Mat4::from_translation(Vec3::new(-0.8, 0.0, 0.3)),
                color: srgb_color(1.0, 0.1, 0.1).extend(0.4),
                attrs: Vec4::ZERO,
            }],
        },
        Object::InstancedMesh {
            mesh: Arc::new(primitive("plane", &[0.9, 0.9])?),
            matrix: Mat4::IDENTITY,
            material: add_mat,
            instances: vec![
                Instance {
                    matrix: Mat4::from_translation(Vec3::new(0.5, 0.0, -0.4)),
                    color: Vec4::ONE,
                    attrs: Vec4::ZERO,
                },
                Instance {
                    matrix: Mat4::from_translation(Vec3::new(0.9, 0.0, 0.4)),
                    color: Vec4::ONE,
                    attrs: Vec4::ZERO,
                },
            ],
        },
    ];

    let cpu = render(&scene, 160, 120, 2)?;
    let gpu = gpu_image(&device, &queue, &scene, 160, 120);
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 160, 120));
    eprintln!("instanced alpha + additive order: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 40.0 && similar >= 0.995, "instanced alpha/additive parity: {db:.2} dB, SSIM {similar:.5}");

    let left_px = &gpu.rgba[((60 * 160 + 48) * 4) as usize..][..4];
    assert!(
        left_px[2] > 100 && left_px[0] > 100,
        "per-instance alpha=0.4 blends red over blue background instead of overwriting: {left_px:?}"
    );
    Ok(())
}

const RED: Vec4 = Vec4::new(1.0, 0.0, 0.0, 1.0);
const BLUE: Vec4 = Vec4::new(0.0, 0.0, 1.0, 1.0);

fn multi_shadow_scene(point_casts: bool) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.shadows = true;
    scene.antialias = 2;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = Some(Vec4::new(0.1, 0.12, 0.16, 1.0));
    scene.camera.position = Vec3::new(3.0, 4.0, 5.0);
    scene.camera.target = Vec3::new(0.0, 0.4, 0.0);
    let mut second_sun = light(LightKind::Directional, Vec3::new(-4.0, 5.0, -2.0), 1.2, srgb_color(1.0, 0.9, 0.7));
    second_sun.shadow_map_size = Some(512);
    second_sun.shadow_softness = 1.5;
    second_sun.shadow_strength = 0.7;
    let mut spot =
        light(LightKind::Spot { cone_degrees: 32.0 }, Vec3::new(1.5, 4.0, 0.5), 40.0, srgb_color(0.6, 0.8, 1.0));
    spot.target = Vec3::new(0.0, 0.0, 0.0);
    spot.shadow_map_size = Some(256);
    let mut point = light(LightKind::Point, Vec3::new(0.0, 1.6, 1.0), 10.0, srgb_color(1.0, 0.6, 0.3));
    point.cast_shadow = point_casts;
    point.shadow_softness = 2.0;
    scene.lights = vec![
        light(LightKind::Directional, Vec3::new(3.0, 5.0, 0.0), 1.4, Vec3::ONE),
        second_sun,
        spot,
        point,
        light(LightKind::Ambient, Vec3::ZERO, 0.15, Vec3::ONE),
    ];
    let mut catcher = Material::default();
    catcher.shadow_catcher = Some(0.7);
    catcher.cast_shadow = false;
    scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[10.0, 10.0])?),
            matrix: Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            material: catcher,
        },
        mesh("box", &[0.4, 1.6, 0.4], Mat4::from_translation(Vec3::new(0.0, 0.8, 0.0)), material(Vec4::ONE, 0.0, 0.6))?,
        Object::InstancedMesh {
            mesh: Arc::new(primitive("box", &[0.6, 0.6, 0.6])?),
            matrix: Mat4::IDENTITY,
            material: material(Vec4::ONE, 0.1, 0.5),
            instances: vec![
                Instance { matrix: Mat4::from_translation(Vec3::new(1.6, 0.3, 0.0)), color: RED, attrs: Vec4::ZERO },
                Instance {
                    matrix: Mat4::from_translation(Vec3::new(-1.6, 0.3, 0.0))
                        * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
                    color: BLUE,
                    attrs: Vec4::ZERO,
                },
            ],
        },
        mesh("torus", &[0.5, 0.18], Mat4::from_translation(Vec3::new(0.2, 0.18, 1.6)), material(Vec4::ONE, 1.0, 0.3))?,
    ];
    Ok(scene)
}

#[test]
fn every_light_kind_casts_shadows_on_the_gpu_like_the_cpu_and_stays_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let scene = Arc::new(multi_shadow_scene(true)?);
    let cpu_one = render(&scene, 200, 150, 1)?;
    let cpu_four = render(&scene, 200, 150, 4)?;
    assert_eq!(cpu_one.rgba, cpu_four.rgba, "multi-light shadows CPU 1T == 4T");
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let gpu = renderer.encode_and_submit(&scene, 200, 150)?.read(&device, &queue)?;
    let (db, similar) = (psnr(&cpu_four.rgba, &gpu.rgba), ssim(&cpu_four.rgba, &gpu.rgba, 200, 150));
    eprintln!("multi-light shadows: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 34.0 && similar >= 0.99, "multi-light shadows GPU vs CPU: {db:.2} dB, SSIM {similar:.5}");
    let paint = |renderer: &GpuRenderer| {
        blake3::hash(
            &renderer.encode_and_submit(&scene, 160, 120).expect("encodes").read(&device, &queue).expect("read").rgba,
        )
    };
    let one = paint(&renderer);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let renderer = renderer.clone();
                let paint = &paint;
                scope.spawn(move || paint(&renderer))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|handle| handle.join().expect("a thread"))
            .collect()
    });
    assert!(hashes.iter().all(|hash| *hash == one), "multi-light shadows GPU 1T == 4T");
    let opted_out = Arc::new(multi_shadow_scene(false)?);
    let gpu_opted_out = renderer.encode_and_submit(&opted_out, 200, 150)?.read(&device, &queue)?;
    assert_ne!(gpu.rgba, gpu_opted_out.rgba, "the point light's shadow is on the GPU");
    let cpu_opted_out = render(&opted_out, 200, 150, 2)?;
    let db = psnr(&cpu_opted_out.rgba, &gpu_opted_out.rgba);
    assert!(db >= 34.0, "opting the point light out matches the CPU: {db:.2} dB");
    Ok(())
}

#[test]
fn a_point_lights_shadow_is_solid_where_two_cube_faces_meet() -> Result<()> {
    const SIDE: u32 = 192;
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.shadows = true;
    scene.antialias = 1;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 7.0, 0.01);
    scene.camera.target = Vec3::ZERO;
    let mut lamp = light(LightKind::Point, Vec3::new(0.0, 2.0, -2.0), 40.0, Vec3::ONE);
    lamp.shadow_map_size = Some(256);
    let white = material(Vec4::ONE, 0.0, 1.0);
    let slab = Mat4::from_translation(Vec3::new(0.0, 1.5, -1.5));
    scene.objects = vec![
        mesh("box", &[12.0, 0.1, 12.0], Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)), white.clone())?,
        mesh("box", &[1.0, 0.1, 1.0], slab, white)?,
    ];
    let view = glam::camera::rh::view::look_at_mat4(scene.camera.position, scene.camera.target, Vec3::Y);
    let camera =
        glam::camera::rh::proj::directx::perspective(scene.camera.fov_y_degrees.to_radians(), 1.0, 0.1, 100.0) * view;
    let brightest_across_the_seam = |image: &Image| {
        let steps = (0..120).flat_map(|z| (0..120).map(move |x| (x as f32 / 50.0 - 1.2, z as f32 / 100.0 - 0.6)));
        steps
            .map(|(x, z)| {
                let at = camera.project_point3(Vec3::new(x, 0.0, z)) * Vec3::new(0.5, -0.5, 1.0) + 0.5;
                pixel_at(image, (at.x * SIDE as f32) as usize, (at.y * SIDE as f32) as usize)[0]
            })
            .max()
    };
    for softness in [1.0, 3.0] {
        lamp.shadow_softness = softness;
        scene.lights = vec![lamp];
        let cpu = render(&scene, SIDE, SIDE, 2)?;
        assert_eq!(brightest_across_the_seam(&cpu), Some(0), "CPU, softness {softness}");
        let Some((device, queue)) = device() else {
            return Ok(());
        };
        let gpu = gpu_image(&device, &queue, &scene, SIDE, SIDE);
        assert_eq!(brightest_across_the_seam(&gpu), Some(0), "GPU, softness {softness}");
    }
    Ok(())
}

#[test]
fn instanced_shadow_catcher_expands_shadow_bounds_on_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.shadows = true;
    scene.antialias = 1;
    scene.tone_mapping = ToneMapping::Linear;
    scene.background = None;
    scene.camera.position = Vec3::new(0.0, 7.0, 0.01);
    scene.camera.target = Vec3::ZERO;
    scene.lights = vec![light(LightKind::Directional, Vec3::new(6.0, 1.5, 0.0), 2.0, Vec3::ONE)];
    let mut catcher = Material::default();
    catcher.shadow_catcher = Some(0.8);
    catcher.cast_shadow = false;
    scene.objects = vec![
        mesh("sphere", &[0.4], Mat4::from_translation(Vec3::new(1.5, 0.8, 0.0)), material(Vec4::ONE, 0.0, 0.9))?,
        Object::InstancedMesh {
            mesh: Arc::new(primitive("plane", &[10.0, 10.0])?),
            matrix: Mat4::IDENTITY,
            material: catcher,
            instances: vec![Instance {
                matrix: Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                color: Vec4::ONE,
                attrs: Vec4::ZERO,
            }],
        },
    ];
    let cpu = render(&scene, 96, 96, 2)?;
    let gpu = gpu_image(&device, &queue, &scene, 96, 96);
    let db = psnr(&cpu.rgba, &gpu.rgba);
    assert!(db >= 35.0, "instanced shadow catcher matches CPU: {db:.2} dB");
    let shadow_hits = gpu.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 120 && p[0] < 10).count();
    assert!(shadow_hits > 10, "instanced catcher draws cast shadow at shallow angle: {shadow_hits}");
    Ok(())
}

#[test]
fn clip_plane_matches_cpu_and_casts_no_ghost_shadow_and_is_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.shadows = true;
    scene.antialias = 2;
    scene.background = Some(Vec4::new(0.05, 0.08, 0.14, 1.0));
    scene.camera.position = Vec3::new(0.0, 1.6, 4.2);
    scene.camera.target = Vec3::new(0.0, -0.2, 0.0);
    scene.lights = vec![
        light(LightKind::Directional, Vec3::new(3.0, 5.0, 3.0), 2.2, Vec3::ONE),
        light(LightKind::Ambient, Vec3::ZERO, 0.15, Vec3::ONE),
    ];

    let mut cut_sphere = material(Vec4::new(0.95, 0.25, 0.2, 1.0), 0.1, 0.35);
    cut_sphere.double_sided = true;
    cut_sphere.clip_plane = Some(Vec4::new(0.0, -1.0, 0.0, 0.0));

    let mut glass_cut = material(Vec4::new(0.3, 0.85, 0.95, 0.5), 0.0, 0.15);
    glass_cut.alpha_mode = AlphaMode::Blend;
    glass_cut.double_sided = true;
    glass_cut.clip_plane = Some(Vec4::new(-1.0, 0.0, 0.0, 0.0));

    let mut clipped_caster = material(Vec4::new(0.9, 0.8, 0.2, 1.0), 0.0, 0.5);
    clipped_caster.clip_plane = Some(Vec4::new(0.0, -1.0, 0.0, 0.1));

    let floor = material(Vec4::new(0.85, 0.85, 0.85, 1.0), 0.0, 0.85);

    scene.objects = vec![
        mesh("sphere", &[0.75], Mat4::from_translation(Vec3::new(-0.9, 0.0, 0.0)), cut_sphere)?,
        mesh("box", &[0.8, 1.2, 0.8], Mat4::from_translation(Vec3::new(1.1, 0.8, 0.0)), clipped_caster)?,
        mesh("sphere", &[0.5], Mat4::from_translation(Vec3::new(0.1, 0.2, 1.0)), glass_cut)?,
        mesh("box", &[6.0, 0.1, 6.0], Mat4::from_translation(Vec3::new(0.0, -0.85, 0.0)), floor)?,
    ];

    let cpu_1 = render(&scene, 160, 120, 1)?;
    let cpu_4 = render(&scene, 160, 120, 4)?;
    assert_eq!(cpu_1.rgba, cpu_4.rgba, "CPU clipPlane is deterministic 1T == 4T");

    let gpu = gpu_image(&device, &queue, &scene, 160, 120);
    let bg = &gpu.rgba[0..4];
    let clipped_top = &gpu.rgba[((42 * 160 + 48) * 4) as usize..][..4];
    assert_eq!(clipped_top, bg, "upper half y > 0 of clipped sphere shows background on GPU");
    let (db, similar) = (psnr(&cpu_1.rgba, &gpu.rgba), ssim(&cpu_1.rgba, &gpu.rgba, 160, 120));
    eprintln!("clipPlane GPU vs CPU: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 36.0 && similar >= 0.99, "clipPlane GPU matches CPU: {db:.2} dB, SSIM {similar:.5}");

    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let scene_arc = Arc::new(scene);
    let (dev, q) = (&device, &queue);
    let g1 = blake3::hash(&renderer.encode_and_submit(&scene_arc, 160, 120)?.read(dev, q)?.rgba);
    let g4: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (r, s) = (renderer.clone(), scene_arc.clone());
                scope.spawn(move || {
                    blake3::hash(&r.encode_and_submit(&s, 160, 120).expect("ok").read(dev, q).expect("ok").rgba)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("thread")).collect()
    });
    assert!(g4.iter().all(|h| *h == g1), "GPU clipPlane is deterministic 1T == 4T");

    let mut shadow_scene = Scene::default();
    shadow_scene.environment = Environment::None;
    shadow_scene.tone_mapping = ToneMapping::Linear;
    shadow_scene.shadows = true;
    shadow_scene.antialias = 1;
    shadow_scene.camera.position = Vec3::new(0.0, 5.0, 0.01);
    shadow_scene.camera.target = Vec3::ZERO;
    shadow_scene.lights = vec![
        light(LightKind::Directional, Vec3::new(0.0, 5.0, 5.0), 2.0, Vec3::ONE),
        light(LightKind::Ambient, Vec3::ZERO, 0.2, Vec3::ONE),
    ];
    let mut catcher = Material::default();
    catcher.shadow_catcher = Some(0.9);
    catcher.cast_shadow = false;
    let mut box_mat = material(Vec4::new(1.0, 0.0, 0.0, 1.0), 0.0, 0.5);
    box_mat.clip_plane = Some(Vec4::new(0.0, -1.0, 0.0, 0.4));
    shadow_scene.objects = vec![
        mesh("box", &[0.8, 2.0, 0.8], Mat4::from_translation(Vec3::new(0.0, 1.5, 0.0)), box_mat)?,
        mesh("plane", &[10.0, 10.0], Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2), catcher)?,
    ];
    let gpu_shadow = gpu_image(&device, &queue, &shadow_scene, 64, 64);
    let ghost_hits = gpu_shadow.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 20).count();
    assert_eq!(ghost_hits, 0, "clipped box casts no ghost shadow on GPU: {ghost_hits}");
    Ok(())
}

#[test]
fn texture_uv_offset_and_rotation_match_cpu_gpu_determinism_and_identity() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make_scene = |mat: Material| -> Result<Scene> {
        let mut scene = Scene::default();
        scene.environment = Environment::None;
        scene.antialias = 1;
        scene.tone_mapping = ToneMapping::Linear;
        scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
        scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
        scene.camera.target = Vec3::ZERO;
        scene.camera.ortho_height = Some(2.0);
        scene.lights = vec![
            light(LightKind::Directional, Vec3::new(1.5, 2.0, 3.0), 2.0, Vec3::ONE),
            light(LightKind::Ambient, Vec3::ZERO, 0.3, Vec3::ONE),
        ];
        scene.objects = vec![mesh("plane", &[2.0, 2.0], Mat4::IDENTITY, mat)?];
        Ok(scene)
    };

    let quad = Texture::from_srgb_rgba8(2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255])?
        .with_sampler(
            supermotion_3d::TextureWrap::Repeat,
            supermotion_3d::TextureWrap::Repeat,
            supermotion_3d::TextureFilter::Nearest,
        );

    let mut base_mat = Material::default();
    base_mat.unlit = true;
    base_mat.texture = Some(Arc::new(quad.clone().with_repeat(glam::Vec2::new(2.0, 3.0))));
    let base_scene = make_scene(base_mat.clone())?;
    let base_cpu = render(&base_scene, 120, 120, 1)?;
    let base_gpu = gpu_image(&device, &queue, &base_scene, 120, 120);

    let mut explicit_id_mat = Material::default();
    explicit_id_mat.unlit = true;
    explicit_id_mat.texture = Some(Arc::new(
        quad.clone().with_repeat(glam::Vec2::new(2.0, 3.0)).with_offset(glam::Vec2::ZERO).with_rotation(0.0),
    ));
    let id_scene = make_scene(explicit_id_mat)?;
    assert_eq!(render(&id_scene, 120, 120, 1)?.rgba, base_cpu.rgba, "CPU default identity bit-identical");
    assert_eq!(
        gpu_image(&device, &queue, &id_scene, 120, 120).rgba,
        base_gpu.rgba,
        "GPU default identity bit-identical"
    );

    let mut offset_mat = Material::default();
    offset_mat.unlit = true;
    offset_mat.texture = Some(Arc::new(quad.clone().with_offset(glam::Vec2::new(0.5, 0.0))));
    let offset_scene = make_scene(offset_mat)?;
    let offset_cpu = render(&offset_scene, 120, 120, 1)?;
    let offset_gpu = gpu_image(&device, &queue, &offset_scene, 120, 120);
    let px = |img: &[u8], x: usize, y: usize| -> [u8; 4] {
        let i = (y * 120 + x) * 4;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    assert!(
        px(&offset_cpu.rgba, 30, 90)[1] > 200 && px(&offset_cpu.rgba, 30, 90)[0] < 30,
        "CPU offset bottom-left green: {:?}",
        px(&offset_cpu.rgba, 30, 90)
    );
    assert!(
        px(&offset_cpu.rgba, 90, 90)[0] > 200 && px(&offset_cpu.rgba, 90, 90)[1] < 30,
        "CPU offset bottom-right red: {:?}",
        px(&offset_cpu.rgba, 90, 90)
    );
    assert!(
        px(&offset_gpu.rgba, 30, 90)[1] > 200 && px(&offset_gpu.rgba, 30, 90)[0] < 30,
        "GPU offset bottom-left green: {:?}",
        px(&offset_gpu.rgba, 30, 90)
    );
    assert!(
        px(&offset_gpu.rgba, 90, 90)[0] > 200 && px(&offset_gpu.rgba, 90, 90)[1] < 30,
        "GPU offset bottom-right red: {:?}",
        px(&offset_gpu.rgba, 90, 90)
    );

    let mut rot_mat = Material::default();
    rot_mat.unlit = true;
    rot_mat.texture = Some(Arc::new(quad.clone().with_rotation(std::f32::consts::FRAC_PI_2)));
    let rot_scene = make_scene(rot_mat)?;
    let rot_cpu = render(&rot_scene, 120, 120, 1)?;
    let rot_gpu = gpu_image(&device, &queue, &rot_scene, 120, 120);
    for (label, img) in [("CPU", &rot_cpu.rgba), ("GPU", &rot_gpu.rgba)] {
        assert!(
            px(img, 30, 90)[1] > 200 && px(img, 30, 90)[0] < 30,
            "{label} rot bottom-left green: {:?}",
            px(img, 30, 90)
        );
        assert!(
            px(img, 90, 90)[0] > 200 && px(img, 90, 90)[1] > 200,
            "{label} rot bottom-right yellow: {:?}",
            px(img, 90, 90)
        );
        assert!(px(img, 30, 30)[0] > 200 && px(img, 30, 30)[1] < 30, "{label} rot top-left red: {:?}", px(img, 30, 30));
        assert!(
            px(img, 90, 30)[2] > 200 && px(img, 90, 30)[0] < 30,
            "{label} rot top-right blue: {:?}",
            px(img, 90, 30)
        );
    }

    let xform = |t: Texture| -> Arc<Texture> {
        Arc::new(t.with_repeat(glam::Vec2::new(2.0, 2.5)).with_offset(glam::Vec2::new(0.15, -0.35)).with_rotation(0.55))
    };
    let mut pbr_mat = Material::default();
    pbr_mat.metalness = 1.0;
    pbr_mat.roughness = 1.0;
    pbr_mat.emissive = Vec3::splat(0.3);
    pbr_mat.texture = Some(xform(quad));
    pbr_mat.emissive_map = Some(xform(Texture::from_srgb_rgba8(
        2,
        2,
        &[0, 0, 0, 255, 180, 90, 20, 255, 20, 140, 220, 255, 0, 0, 0, 255],
    )?));
    pbr_mat.normal_map = Some(xform(Texture::from_linear_rgba8(
        2,
        2,
        &[180, 128, 220, 255, 80, 128, 220, 255, 128, 180, 220, 255, 128, 80, 220, 255],
    )?));
    pbr_mat.roughness_map = Some(xform(Texture::from_linear_rgba8(
        2,
        2,
        &[0, 60, 230, 255, 0, 220, 20, 255, 0, 140, 180, 255, 0, 90, 80, 255],
    )?));
    pbr_mat.metalness_from_roughness = true;
    pbr_mat.ao_map = Some(xform(Texture::from_linear_rgba8(
        2,
        2,
        &[255, 255, 255, 255, 90, 90, 90, 255, 140, 140, 140, 255, 220, 220, 220, 255],
    )?));
    let pbr_scene = make_scene(pbr_mat)?;
    let cpu1 = render(&pbr_scene, 160, 120, 1)?;
    let cpu4 = render(&pbr_scene, 160, 120, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "CPU 1T == 4T");
    let gpu1 = gpu_image(&device, &queue, &pbr_scene, 160, 120);
    let gpu2 = gpu_image(&device, &queue, &pbr_scene, 160, 120);
    assert_eq!(gpu1.rgba, gpu2.rgba, "GPU deterministic across runs");
    let (db, similar) = (psnr(&cpu1.rgba, &gpu1.rgba), ssim(&cpu1.rgba, &gpu1.rgba, 160, 120));
    eprintln!("uv transform all-5-maps parity: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 40.0 && similar >= 0.995, "UV transform parity: {db:.2} dB, SSIM {similar:.5}");

    let mut bad_mat = Material::default();
    bad_mat.unlit = true;
    bad_mat.texture =
        Some(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255, 0, 0, 255])?.with_offset(glam::Vec2::new(f32::NAN, 0.0))));
    let bad_scene = make_scene(bad_mat)?;
    assert!(render(&bad_scene, 32, 32, 1).is_err(), "CPU rejects non-finite UV offset");
    assert!(render_gpu(&device, &queue, &bad_scene, 32, 32).is_err(), "GPU rejects non-finite UV offset");
    Ok(())
}

#[test]
fn ssao_matches_cpu_and_is_deterministic_on_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make_scene = |antialias: u32, ortho: bool, ssao: Option<Ssao>| -> Result<Scene> {
        let mut scene = Scene::default();
        scene.environment = Environment::None;
        scene.shadows = false;
        scene.antialias = antialias;
        scene.tone_mapping = ToneMapping::Linear;
        scene.background = Some(Vec4::new(0.05, 0.05, 0.08, 1.0));
        scene.camera.position = Vec3::new(0.0, 1.8, 3.8);
        scene.camera.target = Vec3::new(0.0, 0.3, 0.0);
        if ortho {
            scene.camera.ortho_height = Some(4.0);
        }
        scene.lights = vec![
            light(LightKind::Ambient, Vec3::ZERO, 0.75, Vec3::ONE),
            light(LightKind::Directional, Vec3::new(2.0, 5.0, 4.0), 0.5, Vec3::ONE),
        ];
        let mat = material(Vec4::new(0.85, 0.85, 0.85, 1.0), 0.0, 0.9);
        scene.objects = vec![
            mesh("box", &[6.0, 0.1, 6.0], Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)), mat.clone())?,
            mesh("box", &[1.2, 1.2, 1.2], Mat4::from_translation(Vec3::new(0.0, 0.6, 0.0)), mat)?,
        ];
        scene.ssao = ssao;
        Ok(scene)
    };

    let ssao_cfg = |radius: f32, intensity: f32, bias: f32| {
        let mut s = Ssao::default();
        s.radius = radius;
        s.intensity = intensity;
        s.bias = bias;
        s
    };

    let base_gpu = gpu_image(&device, &queue, &make_scene(2, false, None)?, 160, 160);
    let zero_gpu = gpu_image(&device, &queue, &make_scene(2, false, Some(ssao_cfg(0.5, 0.0, 0.025)))?, 160, 160);
    assert_eq!(base_gpu.rgba, zero_gpu.rgba, "GPU intensity 0 matches baseline bit-identically");

    let ssao = Some(ssao_cfg(0.6, 1.4, 0.025));
    for antialias in [1, 2, 4] {
        let scene = make_scene(antialias, false, ssao)?;
        let cpu = render(&scene, 160, 160, 4)?;
        let gpu = gpu_image(&device, &queue, &scene, 160, 160);
        let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 160, 160));
        eprintln!("ssao aa={antialias}: {db:.2} dB, SSIM {similar:.5}");
        let min_ssim = if antialias == 4 { 0.988 } else { 0.99 };
        assert!(db >= 38.0 && similar >= min_ssim, "ssao aa={antialias}: {db:.2} dB, SSIM {similar:.5}");
    }

    let ortho_scene = make_scene(2, true, ssao)?;
    let ortho_cpu = render(&ortho_scene, 160, 160, 4)?;
    let ortho_gpu = gpu_image(&device, &queue, &ortho_scene, 160, 160);
    let (db, similar) = (psnr(&ortho_cpu.rgba, &ortho_gpu.rgba), ssim(&ortho_cpu.rgba, &ortho_gpu.rgba, 160, 160));
    eprintln!("ssao ortho: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 38.0 && similar >= 0.99, "ssao ortho: {db:.2} dB, SSIM {similar:.5}");

    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let scene = Arc::new(make_scene(2, false, ssao)?);
    let paint = |renderer: &GpuRenderer, scene: &Scene| {
        blake3::hash(
            &renderer.encode_and_submit(scene, 160, 160).expect("encodes").read(&device, &queue).expect("read").rgba,
        )
    };
    let one = paint(&renderer, &scene);
    let hashes: Vec<_> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, scene) = (renderer.clone(), scene.clone());
                let paint = &paint;
                scope.spawn(move || paint(&renderer, &scene))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == one), "GPU SSAO 1T == 4T");

    let bad = make_scene(1, false, Some(ssao_cfg(-1.0, 1.0, 0.025)))?;
    let err = render_gpu(&device, &queue, &bad, 32, 32).expect_err("GPU rejects invalid ssao").to_string();
    assert!(err.contains("Scene3D") && err.contains("ssao"), "{err}");
    Ok(())
}

#[test]
fn points_cloud_matches_cpu_and_is_deterministic_across_modes() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let tex = Arc::new(
        Texture::from_srgb_rgba8(2, 2, &[255, 60, 60, 255, 60, 255, 60, 255, 60, 60, 255, 255, 255, 255, 60, 200])?
            .with_sampler(TextureWrap::ClampToEdge, TextureWrap::ClampToEdge, TextureFilter::Linear),
    );
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 2;
    scene.background = Some(Vec4::new(0.02, 0.03, 0.06, 1.0));
    scene.lights = vec![light(LightKind::Ambient, Vec3::ZERO, 1.0, Vec3::ONE)];
    scene.objects = vec![
        mesh(
            "box",
            &[0.8, 0.8, 0.8],
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            material(Vec4::new(0.2, 0.3, 0.7, 1.0), 0.0, 0.6),
        )?,
        Object::Points {
            positions: vec![
                Vec3::new(-0.9, 0.3, 1.2),
                Vec3::new(-0.2, 0.0, -1.2),
                Vec3::new(0.1, 0.1, 1.1),
                Vec3::new(0.8, -0.3, 0.4),
            ],
            tails: Vec::new(),
            colors: vec![
                Vec4::new(1.0, 0.2, 0.1, 0.9),
                Vec4::new(0.1, 1.0, 0.2, 1.0),
                Vec4::new(1.0, 0.9, 0.2, 0.75),
                Vec4::new(0.2, 0.7, 1.0, 0.85),
            ],
            sizes: vec![0.45, 0.6, 0.55, 0.5],
            size: 0.3,
            color: Vec4::ONE,
            size_attenuation: true,
            blending: Blending::Normal,
            texture: None,
            matrix: Mat4::from_rotation_y(0.15),
            shader: None,
            attributes: Vec::new(),
            soft: 0.0,
        },
        Object::Points {
            positions: vec![Vec3::new(0.0, -0.5, 1.3), Vec3::new(0.1, -0.45, 1.35)],
            tails: Vec::new(),
            colors: vec![Vec4::new(0.6, 0.2, 0.05, 1.0), Vec4::new(0.2, 0.5, 0.8, 1.0)],
            sizes: Vec::new(),
            size: 0.45,
            color: Vec4::ONE,
            size_attenuation: true,
            blending: Blending::Additive,
            texture: None,
            matrix: Mat4::IDENTITY,
            shader: None,
            attributes: Vec::new(),
            soft: 0.0,
        },
        Object::Points {
            positions: vec![Vec3::new(-0.9, -0.55, 0.6)],
            tails: Vec::new(),
            colors: Vec::new(),
            sizes: Vec::new(),
            size: 0.5,
            color: Vec4::ONE,
            size_attenuation: true,
            blending: Blending::Normal,
            texture: Some(tex),
            matrix: Mat4::IDENTITY,
            shader: None,
            attributes: Vec::new(),
            soft: 0.0,
        },
        Object::Points {
            positions: vec![Vec3::new(1.0, 0.55, -1.0)],
            tails: Vec::new(),
            colors: Vec::new(),
            sizes: Vec::new(),
            size: 18.0,
            color: Vec4::new(0.9, 0.2, 0.8, 1.0),
            size_attenuation: false,
            blending: Blending::Normal,
            texture: None,
            matrix: Mat4::IDENTITY,
            shader: None,
            attributes: Vec::new(),
            soft: 0.0,
        },
    ];

    let cpu1 = render(&scene, 192, 144, 1)?;
    let cpu4 = render(&scene, 192, 144, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "CPU points 1T == 4T");
    let gpu1 = gpu_image(&device, &queue, &scene, 192, 144);
    let gpu2 = gpu_image(&device, &queue, &scene, 192, 144);
    assert_eq!(gpu1.rgba, gpu2.rgba, "GPU points deterministic");
    let (db, similar) = (psnr(&cpu1.rgba, &gpu1.rgba), ssim(&cpu1.rgba, &gpu1.rgba, 192, 144));
    eprintln!("points cloud parity: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 38.0 && similar >= 0.995, "points parity: {db:.2} dB, SSIM {similar:.5}");

    let mut ortho_scene = scene.clone();
    ortho_scene.camera.ortho_height = Some(3.0);
    let ortho_cpu = render(&ortho_scene, 160, 120, 1)?;
    let ortho_gpu = gpu_image(&device, &queue, &ortho_scene, 160, 120);
    let (odb, osimilar) = (psnr(&ortho_cpu.rgba, &ortho_gpu.rgba), ssim(&ortho_cpu.rgba, &ortho_gpu.rgba, 160, 120));
    eprintln!("points ortho parity: {odb:.2} dB, SSIM {osimilar:.5}");
    assert!(odb >= 38.0 && osimilar >= 0.995, "points ortho parity: {odb:.2} dB, SSIM {osimilar:.5}");

    let mut bad = Scene::default();
    bad.objects = vec![Object::Points {
        positions: vec![Vec3::ZERO],
        tails: Vec::new(),
        colors: vec![Vec4::ONE, Vec4::ONE],
        sizes: Vec::new(),
        size: 0.1,
        color: Vec4::ONE,
        size_attenuation: true,
        blending: Blending::Normal,
        texture: None,
        matrix: Mat4::IDENTITY,
        shader: None,
        attributes: Vec::new(),
        soft: 0.0,
    }];
    let err = render_gpu(&device, &queue, &bad, 32, 32).expect_err("GPU rejects invalid points");
    assert!(err.message().contains("Points3D"), "GPU error names Points3D: {}", err.message());
    Ok(())
}

#[test]
fn rect_area_light_matches_aspect_ratio_clearcoat_front_only_and_cpu_gpu_parity() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make_rect_scene =
        |kind: LightKind, position: Vec3, target: Vec3, intensity: f32, roughness: f32| -> Result<Scene> {
            let mut scene = Scene::default();
            scene.environment = Environment::None;
            scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
            scene.antialias = 1;
            scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
            scene.camera.target = Vec3::ZERO;
            let mut area = light(kind, position, intensity, Vec3::ONE);
            area.target = target;
            scene.lights = vec![area];
            let mut coat = material(Vec4::new(0.2, 0.65, 0.95, 1.0), 0.0, 0.72);
            coat.clearcoat = 1.0;
            coat.clearcoat_roughness = 0.06;
            scene.objects = vec![
                mesh(
                    "sphere",
                    &[1.05],
                    Mat4::from_translation(Vec3::new(-0.55, 0.0, 0.0)),
                    material(Vec4::ONE, 1.0, roughness),
                )?,
                mesh("sphere", &[0.75], Mat4::from_translation(Vec3::new(0.95, 0.0, 0.0)), coat)?,
            ];
            Ok(scene)
        };

    let wide_scene = make_rect_scene(
        LightKind::RectArea { width: 4.0, height: 0.4 },
        Vec3::new(0.0, 0.0, 3.0),
        Vec3::ZERO,
        2.0,
        0.12,
    )?;
    let tall_scene = make_rect_scene(
        LightKind::RectArea { width: 0.4, height: 4.0 },
        Vec3::new(0.0, 0.0, 3.0),
        Vec3::ZERO,
        2.0,
        0.12,
    )?;
    let point_scene = make_rect_scene(LightKind::Point, Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO, 2.0, 0.12)?;
    let rough_scene = make_rect_scene(
        LightKind::RectArea { width: 4.0, height: 0.4 },
        Vec3::new(0.0, 0.0, 3.0),
        Vec3::ZERO,
        2.0,
        0.75,
    )?;
    let overhead_scene = make_rect_scene(
        LightKind::RectArea { width: 3.0, height: 1.0 },
        Vec3::new(0.0, 3.5, 0.0),
        Vec3::ZERO,
        2.5,
        0.15,
    )?;

    let (w, h) = (240u32, 180u32);
    let wide_cpu1 = render(&wide_scene, w, h, 1)?;
    let wide_cpu4 = render(&wide_scene, w, h, 4)?;
    assert_eq!(wide_cpu1.rgba, wide_cpu4.rgba, "wide rectArea CPU 1T == 4T");
    let wide_gpu1 = gpu_image(&device, &queue, &wide_scene, w, h);
    let wide_gpu2 = gpu_image(&device, &queue, &wide_scene, w, h);
    assert_eq!(wide_gpu1.rgba, wide_gpu2.rgba, "wide rectArea GPU deterministic");
    let (wide_psnr, wide_ssim) =
        (psnr(&wide_cpu1.rgba, &wide_gpu1.rgba), ssim(&wide_cpu1.rgba, &wide_gpu1.rgba, w as usize, h as usize));
    eprintln!("rectArea wide parity: {wide_psnr:.2} dB, SSIM {wide_ssim:.5}");
    assert!(wide_psnr >= 40.0 && wide_ssim >= 0.995, "wide parity: {wide_psnr:.2} dB, SSIM {wide_ssim:.5}");

    let tall_cpu = render(&tall_scene, w, h, 1)?;
    let tall_gpu = gpu_image(&device, &queue, &tall_scene, w, h);
    let (tall_psnr, tall_ssim) =
        (psnr(&tall_cpu.rgba, &tall_gpu.rgba), ssim(&tall_cpu.rgba, &tall_gpu.rgba, w as usize, h as usize));
    eprintln!("rectArea tall parity: {tall_psnr:.2} dB, SSIM {tall_ssim:.5}");
    assert!(tall_psnr >= 40.0 && tall_ssim >= 0.995, "tall parity: {tall_psnr:.2} dB, SSIM {tall_ssim:.5}");

    let point_cpu = render(&point_scene, w, h, 1)?;
    let highlight_stats = |rgba: &[u8]| -> (usize, usize, usize) {
        let mut min_x = usize::MAX;
        let mut max_x = 0usize;
        let mut min_y = usize::MAX;
        let mut max_y = 0usize;
        let mut count = 0usize;
        for y in 20..160 {
            for x in 10..135 {
                let off = (y * w as usize + x) * 4;
                if rgba[off] > 160 && rgba[off + 1] > 160 && rgba[off + 2] > 160 {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                    count += 1;
                }
            }
        }
        (max_x.saturating_sub(min_x), max_y.saturating_sub(min_y), count)
    };
    let (wide_dx, wide_dy, wide_n) = highlight_stats(&wide_cpu1.rgba);
    let (tall_dx, tall_dy, tall_n) = highlight_stats(&tall_cpu.rgba);
    let (_, _, point_n) = highlight_stats(&point_cpu.rgba);
    assert!(wide_dx > wide_dy * 2, "wide rectArea highlight aspect ratio: ({wide_dx}, {wide_dy})");
    assert!(tall_dy > tall_dx * 2, "tall rectArea highlight aspect ratio: ({tall_dx}, {tall_dy})");
    assert!(
        wide_n > point_n * 3 && tall_n > point_n * 3,
        "rectArea highlights much broader than point: wide={wide_n}, tall={tall_n}, point={point_n}"
    );

    let rough_cpu = render(&rough_scene, w, h, 1)?;
    let rough_gpu = gpu_image(&device, &queue, &rough_scene, w, h);
    let (rough_psnr, rough_ssim) =
        (psnr(&rough_cpu.rgba, &rough_gpu.rgba), ssim(&rough_cpu.rgba, &rough_gpu.rgba, w as usize, h as usize));
    eprintln!("rectArea rough parity: {rough_psnr:.2} dB, SSIM {rough_ssim:.5}");
    assert!(rough_psnr >= 40.0 && rough_ssim >= 0.995, "rough parity: {rough_psnr:.2} dB, SSIM {rough_ssim:.5}");

    let over_cpu = render(&overhead_scene, w, h, 1)?;
    let over_gpu = gpu_image(&device, &queue, &overhead_scene, w, h);
    let (over_psnr, over_ssim) =
        (psnr(&over_cpu.rgba, &over_gpu.rgba), ssim(&over_cpu.rgba, &over_gpu.rgba, w as usize, h as usize));
    eprintln!("rectArea overhead parity: {over_psnr:.2} dB, SSIM {over_ssim:.5}");
    assert!(over_psnr >= 40.0 && over_ssim >= 0.995, "overhead parity: {over_psnr:.2} dB, SSIM {over_ssim:.5}");

    let back_scene = make_rect_scene(
        LightKind::RectArea { width: 4.0, height: 4.0 },
        Vec3::new(0.0, 0.0, 2.0),
        Vec3::new(0.0, 0.0, 5.0),
        5.0,
        0.3,
    )?;
    let back_cpu = render(&back_scene, 96, 72, 1)?;
    let back_gpu = gpu_image(&device, &queue, &back_scene, 96, 72);
    assert!(back_cpu.rgba.as_chunks::<4>().0.iter().all(|p| p == &[0, 0, 0, 255]), "CPU back side dark");
    assert!(back_gpu.rgba.as_chunks::<4>().0.iter().all(|p| p == &[0, 0, 0, 255]), "GPU back side dark");

    for (kind, pos, tgt) in [
        (LightKind::RectArea { width: 0.0, height: 1.0 }, Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO),
        (LightKind::RectArea { width: 1.0, height: -0.5 }, Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO),
        (LightKind::RectArea { width: f32::NAN, height: 1.0 }, Vec3::new(0.0, 0.0, 3.0), Vec3::ZERO),
        (LightKind::RectArea { width: 2.0, height: 2.0 }, Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 3.0)),
    ] {
        let bad = make_rect_scene(kind, pos, tgt, 1.0, 0.2)?;
        let cpu_err = render(&bad, 32, 32, 1).expect_err("CPU rejects invalid rectArea").to_string();
        let gpu_err = render_gpu(&device, &queue, &bad, 32, 32).expect_err("GPU rejects invalid rectArea").to_string();
        assert!(cpu_err.contains("Light"), "{cpu_err}");
        assert!(gpu_err.contains("Light"), "{gpu_err}");
    }

    let baseline_a = render(&pbr_scene(2)?, 160, 120, 1)?;
    let baseline_b = render(&pbr_scene(2)?, 160, 120, 4)?;
    assert_eq!(baseline_a.rgba, baseline_b.rgba, "baseline lighting stays deterministic");
    Ok(())
}

#[test]
fn dof_matches_cpu_across_antialias_ortho_bloom_and_reuses_lane_cleanly() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make_dof_scene = |antialias: u32,
                          ortho_height: Option<f32>,
                          dof: Option<Dof>,
                          bloom: Option<Bloom>|
     -> Result<Scene> {
        let mut scene = Scene::default();
        scene.environment = Environment::None;
        scene.tone_mapping = ToneMapping::Linear;
        scene.antialias = antialias;
        scene.camera.position = Vec3::new(0.0, 0.0, 6.0);
        scene.camera.target = Vec3::ZERO;
        scene.camera.near = 0.5;
        scene.camera.far = 30.0;
        scene.camera.ortho_height = ortho_height;
        scene.background = Some(Vec4::new(0.04, 0.05, 0.08, 1.0));
        scene.lights = vec![light(LightKind::Ambient, Vec3::ZERO, 1.0, Vec3::ONE)];
        let (near_size, near_x, far_size, far_x) =
            if ortho_height.is_some() { (1.0, -1.2, 1.0, 1.2) } else { (0.9, -0.8, 3.6, 3.2) };
        let mut near_mat = material(Vec4::new(1.0, 0.25, 0.2, 1.0), 0.0, 1.0);
        near_mat.unlit = true;
        let mut far_mat = material(Vec4::new(0.2, 0.7, 1.0, 1.0), 0.0, 1.0);
        far_mat.unlit = true;
        scene.objects = vec![
            mesh("box", &[near_size, near_size, 0.2], Mat4::from_translation(Vec3::new(near_x, 0.0, 3.0)), near_mat)?,
            mesh("box", &[far_size, far_size, 0.2], Mat4::from_translation(Vec3::new(far_x, 0.0, -6.0)), far_mat)?,
        ];
        scene.dof = dof;
        scene.bloom = bloom;
        Ok(scene)
    };

    let make_dof_const = |focus_distance: f32, aperture: f32, max_blur: f32| {
        let mut d = Dof::default();
        d.focus_distance = focus_distance;
        d.aperture = aperture;
        d.max_blur = max_blur;
        d
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let near_dof = make_dof_const(2.9, 0.9, 0.05);
    let far_dof = make_dof_const(11.9, 0.9, 0.05);

    for antialias in [1, 2, 4] {
        for dof in [near_dof, far_dof] {
            let scene = make_dof_scene(antialias, None, Some(dof), None)?;
            let cpu = render(&scene, 240, 180, 4)?;
            let gpu = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;
            let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
            eprintln!("dof aa={antialias} focus={}: {db:.2} dB, SSIM {similar:.5}", dof.focus_distance);
            assert!(
                db >= 40.0 && similar >= 0.99,
                "dof aa={antialias} focus={} parity: {db:.2} dB, SSIM {similar:.5}",
                dof.focus_distance
            );
        }
    }

    let ortho_scene = make_dof_scene(2, Some(4.0), Some(near_dof), None)?;
    let ortho_cpu = render(&ortho_scene, 240, 180, 2)?;
    let ortho_gpu = renderer.encode_and_submit(&ortho_scene, 240, 180)?.read(&device, &queue)?;
    let (ortho_db, ortho_ssim) =
        (psnr(&ortho_cpu.rgba, &ortho_gpu.rgba), ssim(&ortho_cpu.rgba, &ortho_gpu.rgba, 240, 180));
    eprintln!("dof ortho parity: {ortho_db:.2} dB, SSIM {ortho_ssim:.5}");
    assert!(ortho_db >= 40.0 && ortho_ssim >= 0.99, "ortho dof parity: {ortho_db:.2} dB, SSIM {ortho_ssim:.5}");

    let mut bloom = Bloom::default();
    bloom.threshold = 0.8;
    bloom.intensity = 0.6;
    bloom.radius = 0.03;
    let mut bloom_scene = make_dof_scene(2, None, Some(near_dof), Some(bloom))?;
    bloom_scene.background = None;
    let mut emissive_mat = Material::default();
    emissive_mat.color = Vec4::new(0.0, 0.0, 0.0, 1.0);
    emissive_mat.roughness = 1.0;
    emissive_mat.emissive = Vec3::new(4.0, 2.5, 0.5);
    bloom_scene.objects.push(mesh("sphere", &[0.5], Mat4::from_translation(Vec3::new(1.5, 0.4, -4.0)), emissive_mat)?);
    let bloom_cpu = render(&bloom_scene, 240, 180, 4)?;
    let bloom_gpu = renderer.encode_and_submit(&bloom_scene, 240, 180)?.read(&device, &queue)?;
    let premul = |rgba: &[u8]| -> Vec<u8> {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = f32::from(p[3]) / 255.0;
                [
                    (f32::from(p[0]) * a).round() as u8,
                    (f32::from(p[1]) * a).round() as u8,
                    (f32::from(p[2]) * a).round() as u8,
                    p[3],
                ]
            })
            .collect()
    };
    let (bloom_db, bloom_ssim) = (
        psnr(&premul(&bloom_cpu.rgba), &premul(&bloom_gpu.rgba)),
        ssim(&premul(&bloom_cpu.rgba), &premul(&bloom_gpu.rgba), 240, 180),
    );
    eprintln!("dof + bloom (bg=None, premul) parity: {bloom_db:.2} dB, SSIM {bloom_ssim:.5}");
    assert!(bloom_db >= 37.0 && bloom_ssim >= 0.99, "dof+bloom parity: {bloom_db:.2} dB, SSIM {bloom_ssim:.5}");

    let mut bloom_bg_scene = bloom_scene.clone();
    bloom_bg_scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
    let bg_cpu = render(&bloom_bg_scene, 240, 180, 4)?;
    let bg_gpu = renderer.encode_and_submit(&bloom_bg_scene, 240, 180)?.read(&device, &queue)?;
    let (bg_db, bg_ssim) = (psnr(&bg_cpu.rgba, &bg_gpu.rgba), ssim(&bg_cpu.rgba, &bg_gpu.rgba, 240, 180));
    eprintln!("dof + bloom (solid bg) parity: {bg_db:.2} dB, SSIM {bg_ssim:.5}");
    assert!(bg_db >= 37.0 && bg_ssim >= 0.99, "dof+bloom solid bg parity: {bg_db:.2} dB, SSIM {bg_ssim:.5}");

    let off = make_dof_scene(2, None, None, None)?;
    let zero = make_dof_scene(2, None, Some(make_dof_const(2.9, 0.0, 0.05)), None)?;
    let off_img = renderer.encode_and_submit(&off, 120, 90)?.read(&device, &queue)?;
    let zero_img = renderer.encode_and_submit(&zero, 120, 90)?.read(&device, &queue)?;
    assert_eq!(off_img.rgba, zero_img.rgba, "GPU aperture 0 matches None bit-identically");

    let on = Arc::new(make_dof_scene(2, None, Some(near_dof), None)?);
    let on_a = renderer.encode_and_submit(&on, 120, 90)?.read(&device, &queue)?;
    let _off_mid = renderer.encode_and_submit(&off, 120, 90)?.read(&device, &queue)?;
    let on_b = renderer.encode_and_submit(&on, 120, 90)?.read(&device, &queue)?;
    assert_eq!(on_a.rgba, on_b.rgba, "toggling dof off and back on reuses lane cleanly");

    let paint_hash = |renderer: &GpuRenderer, scene: &Scene| {
        blake3::hash(
            &renderer.encode_and_submit(scene, 120, 90).expect("encodes").read(&device, &queue).expect("read").rgba,
        )
    };
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (renderer, on) = (renderer.clone(), on.clone());
                let paint_hash = &paint_hash;
                scope.spawn(move || paint_hash(&renderer, &on))
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("thread")).collect()
    });
    let expected_hash = blake3::hash(&on_a.rgba);
    assert!(hashes.iter().all(|h| *h == expected_hash), "GPU DoF 1T == 4T deterministic");

    let invalid = make_dof_scene(1, None, Some(make_dof_const(-1.0, 0.05, 0.02)), None)?;
    let err = renderer.encode_and_submit(&invalid, 32, 32).expect_err("GPU rejects invalid dof");
    assert!(err.message().contains("dof") && err.message().contains("Scene3D"), "{}", err.message());
    Ok(())
}

fn card_before_a_wall(focus_distance: f32, look: impl Fn(&mut Material)) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 2;
    scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    scene.background = Some(Vec4::new(0.1, 0.3, 0.6, 1.0));
    scene.lights = vec![light(LightKind::Ambient, Vec3::ZERO, 1.0, Vec3::ONE)];
    let mut dof = Dof::default();
    dof.focus_distance = focus_distance;
    dof.aperture = 2.0;
    dof.max_blur = 0.04;
    scene.dof = Some(dof);
    let mut wall = material(Vec4::new(1.0, 0.6, 0.2, 1.0), 0.0, 1.0);
    wall.texture = Some(Arc::new(stripes()?));
    let mut card = material(Vec4::ONE, 0.0, 1.0);
    card.texture = wall.texture.clone();
    look(&mut card);
    scene.objects = vec![
        mesh("plane", &[8.0, 4.0], Mat4::from_translation(Vec3::new(0.0, 0.0, -4.0)), wall)?,
        mesh("plane", &[1.8, 1.8], Mat4::IDENTITY, card)?,
    ];
    Ok(scene)
}

fn pixels_apart(a: &Image, b: &Image) -> usize {
    let apart = |(a, b): (&[u8], &[u8])| a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 16);
    a.rgba.chunks(4).zip(b.rgba.chunks(4)).filter(|pair| apart(*pair)).count()
}

fn custom_look(card: &mut Material, surface: bool, transparent: bool) {
    let alpha = if transparent { "0.999" } else { "1.0" };
    let mut shader = if surface {
        ShaderMaterial::surface(format!(
            "fn surface(input: CustomInput, s: Surface) -> Surface {{ var out = s; out.alpha = {alpha}; return out; }}"
        ))
    } else {
        ShaderMaterial::new(format!(
            "fn shade_custom(input: CustomInput) -> vec4f {{ return vec4f(sample_map(input.uv).xyz, {alpha}); }}"
        ))
    };
    shader.transparent = transparent;
    card.shader = Some(Box::new(shader));
}

#[test]
fn a_see_through_surface_is_focused_by_its_own_distance_and_not_by_what_is_behind_it() -> Result<()> {
    let device = device();
    let renderer = device.as_ref().map(|(device, queue)| GpuRenderer::new(device, queue)).transpose()?;
    let frames = |scene: &Scene, on_cpu: bool| -> Result<Vec<(&str, Image)>> {
        let mut frames = Vec::new();
        if on_cpu {
            let image = render(scene, 240, 180, 1)?;
            assert_eq!(image.rgba, render(scene, 240, 180, 4)?.rgba);
            frames.push(("CPU", image));
        }
        if let (Some((device, queue)), Some(renderer)) = (&device, &renderer) {
            frames.push(("GPU", renderer.encode_and_submit(scene, 240, 180)?.read(device, queue)?));
        }
        Ok(frames)
    };
    let compare = |what: &str, seen: &Scene, expected: &Scene, on_cpu: bool| -> Result<()> {
        for ((renderer, seen), (_, expected)) in frames(seen, on_cpu)?.iter().zip(&frames(expected, on_cpu)?) {
            let apart = pixels_apart(seen, expected);
            // why: Mesa's software driver filters a texture apart by one edge pixel in a solid and a blended draw.
            assert!(apart <= 2, "{renderer}, {what}: {apart} pixels apart");
        }
        Ok(())
    };
    for focus in [5.0, 9.0] {
        for ortho_height in [None, Some(4.0)] {
            let scene = |look: &dyn Fn(&mut Material)| -> Result<Scene> {
                let mut scene = card_before_a_wall(focus, look)?;
                scene.camera.ortho_height = ortho_height;
                Ok(scene)
            };
            let what = |name: &str| format!("{name}, focused at {focus}, ortho {ortho_height:?}");
            let solid = scene(&|_| {})?;
            compare(&what("opacity"), &scene(&|card| card.color.w = 0.999)?, &solid, true)?;
            compare(&what("glass"), &scene(&|card| card.transmission = 0.002)?, &solid, true)?;
            let mut gone = solid.clone();
            gone.objects.pop();
            compare(&what("nearly gone"), &scene(&|card| card.color.w = 0.001)?, &gone, true)?;
            for (name, surface) in [("shaderMaterial", false), ("surfaceMaterial", true)] {
                let shaded = scene(&|card| custom_look(card, surface, true))?;
                let opaque = scene(&|card| custom_look(card, surface, false))?;
                compare(&what(name), &shaded, &opaque, false)?;
            }
        }
    }
    Ok(())
}

#[test]
fn layers_of_glass_sprites_dots_and_caught_shadows_blur_alike_on_both_renderers() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let mut first = None;
    for antialias in [2, 1, 4] {
        for focus in [5.0, 3.0, 9.0] {
            let mut scene = card_before_a_wall(focus, |card| card.color.w = 0.6)?;
            scene.antialias = antialias;
            scene.shadows = true;
            scene.lights.push(light(LightKind::Directional, Vec3::new(1.0, 4.0, 3.0), 1.5, Vec3::ONE));
            let mut glass = material(Vec4::new(0.7, 1.0, 0.8, 1.0), 0.0, 0.1);
            glass.transmission = 0.8;
            glass.thickness = 0.3;
            let mut catcher = Material::default();
            catcher.shadow_catcher = Some(0.7);
            let place = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z));
            scene.objects.push(mesh("sphere", &[0.5], place(-0.9, 0.0, 1.5), glass)?);
            scene.objects.push(mesh("box", &[6.0, 0.1, 6.0], place(0.0, -1.1, 0.0), catcher)?);
            for (z, blending, depth_test) in [(2.0, Blending::Normal, false), (0.5, Blending::Additive, true)] {
                scene.objects.push(Object::Sprite {
                    position: Vec3::new(0.8, 0.6 - z * 0.2, z),
                    size: Vec2::splat(0.5),
                    center: Vec2::splat(0.5),
                    rotation: 0.4,
                    color: Vec4::new(1.0, 0.2, 0.3, 0.8),
                    size_attenuation: true,
                    blending,
                    depth_test,
                    texture: None,
                    matrix: Mat4::IDENTITY,
                    axis_lock_y: false,
                    soft: 0.0,
                });
            }
            scene.objects.push(Object::Points {
                positions: vec![Vec3::new(1.0, -0.6, 1.0), Vec3::new(1.4, -0.4, -1.0)],
                tails: Vec::new(),
                colors: Vec::new(),
                sizes: Vec::new(),
                size: 0.4,
                color: Vec4::new(0.9, 0.9, 0.1, 1.0),
                size_attenuation: true,
                blending: Blending::Normal,
                texture: None,
                matrix: Mat4::IDENTITY,
                shader: None,
                attributes: Vec::new(),
                soft: 0.0,
            });
            let cpu = render(&scene, 240, 180, 4)?;
            let gpu = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;
            let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
            eprintln!("layers aa={antialias} focus={focus}: {db:.2} dB, SSIM {similar:.5}");
            assert!(db >= 35.0 && similar >= 0.98, "aa={antialias} focus={focus}: {db:.2} dB, SSIM {similar:.5}");
            first.get_or_insert((scene, gpu));
        }
    }
    let (scene, gpu) = first.expect("a first frame");
    let again = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;
    assert_eq!(again.rgba, gpu.rgba, "the first frame again, after frames of other sizes");
    Ok(())
}

#[test]
fn post_matches_cpu_with_high_parity_and_reuses_lane_cleanly() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let make_post_const = |vignette: f32, ca: f32, saturation: f32, contrast: f32, grain: f32, seed: u32| {
        let mut p = PostFx::default();
        p.vignette = vignette;
        p.chromatic_aberration = ca;
        p.saturation = saturation;
        p.contrast = contrast;
        p.grain = grain;
        p.grain_seed = seed;
        p
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let cases = [
        ("vignette", make_post_const(0.75, 0.0, 1.0, 1.0, 0.0, 0)),
        ("chromatic_aberration", make_post_const(0.0, 0.035, 1.0, 1.0, 0.0, 0)),
        ("saturation_zero", make_post_const(0.0, 0.0, 0.0, 1.0, 0.0, 0)),
        ("contrast_high", make_post_const(0.0, 0.0, 1.0, 1.8, 0.0, 0)),
        ("grain", make_post_const(0.0, 0.0, 1.0, 1.0, 0.12, 42)),
        ("combined", make_post_const(0.55, 0.025, 1.35, 1.25, 0.06, 17)),
    ];
    for (label, post) in cases {
        let mut scene1 = pbr_scene(1)?;
        scene1.post = Some(post.clone());
        let cpu1 = render(&scene1, 200, 150, 4)?;
        let gpu1 = renderer.encode_and_submit(&scene1, 200, 150)?.read(&device, &queue)?;
        let (db1, ssim1) = (psnr(&cpu1.rgba, &gpu1.rgba), ssim(&cpu1.rgba, &gpu1.rgba, 200, 150));
        eprintln!("post {label} (aa=1) parity: {db1:.2} dB, SSIM {ssim1:.5}");
        assert!(db1 >= 45.0 && ssim1 >= 0.99, "post {label} (aa=1) parity: {db1:.2} dB, SSIM {ssim1:.5}");

        let mut scene2 = pbr_scene(2)?;
        scene2.post = Some(post);
        let cpu2 = render(&scene2, 200, 150, 4)?;
        let gpu2 = renderer.encode_and_submit(&scene2, 200, 150)?.read(&device, &queue)?;
        let (db2, ssim2) = (psnr(&cpu2.rgba, &gpu2.rgba), ssim(&cpu2.rgba, &gpu2.rgba, 200, 150));
        eprintln!("post {label} (aa=2) parity: {db2:.2} dB, SSIM {ssim2:.5}");
        assert!(db2 >= 33.0 && ssim2 >= 0.99, "post {label} (aa=2) parity: {db2:.2} dB, SSIM {ssim2:.5}");
    }

    let mut mono_scene = Scene::default();
    mono_scene.environment = Environment::None;
    mono_scene.tone_mapping = ToneMapping::Linear;
    mono_scene.antialias = 1;
    let mut orange = material(Vec4::new(0.95, 0.4, 0.1, 1.0), 0.0, 1.0);
    orange.unlit = true;
    mono_scene.objects = vec![mesh("plane", &[10.0, 10.0], Mat4::IDENTITY, orange)?];
    mono_scene.post = Some(make_post_const(0.0, 0.0, 0.0, 1.0, 0.0, 0));
    let mono_gpu = renderer.encode_and_submit(&mono_scene, 64, 64)?.read(&device, &queue)?;
    for px in mono_gpu.rgba.as_chunks::<4>().0 {
        assert!(px[0] == px[1] && px[1] == px[2], "GPU saturation=0 yields monochrome R==G==B: {px:?}");
    }

    let base_scene = pbr_scene(2)?;
    let mut default_scene = pbr_scene(2)?;
    default_scene.post = Some(PostFx::default());
    let base_gpu = renderer.encode_and_submit(&base_scene, 120, 90)?.read(&device, &queue)?;
    let default_gpu = renderer.encode_and_submit(&default_scene, 120, 90)?.read(&device, &queue)?;
    assert_eq!(base_gpu.rgba, default_gpu.rgba, "GPU PostFx::default() matches None bit-identically");

    let mut on_scene = pbr_scene(2)?;
    on_scene.post = Some(make_post_const(0.5, 0.02, 1.2, 1.3, 0.08, 9));
    let on = Arc::new(on_scene);
    let on_a = renderer.encode_and_submit(&on, 120, 90)?.read(&device, &queue)?;
    let _off_mid = renderer.encode_and_submit(&base_scene, 120, 90)?.read(&device, &queue)?;
    let on_b = renderer.encode_and_submit(&on, 120, 90)?.read(&device, &queue)?;
    assert_eq!(on_a.rgba, on_b.rgba, "toggling post off and back on reuses lane cleanly");

    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (renderer, on, device, queue) = (renderer.clone(), on.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&on, 120, 90)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("thread")).collect()
    });
    let expected_hash = blake3::hash(&on_a.rgba);
    assert!(hashes.iter().all(|h| *h == expected_hash), "GPU post 1T == 4T deterministic");

    let mut invalid = pbr_scene(1)?;
    invalid.post = Some(make_post_const(1.5, 0.0, 1.0, 1.0, 0.0, 0));
    let err = renderer.encode_and_submit(&invalid, 32, 32).expect_err("GPU rejects invalid post");
    assert!(err.message().contains("post") && err.message().contains("Scene3D"), "{}", err.message());
    Ok(())
}

#[test]
fn sprites_match_cpu_and_are_deterministic_across_modes() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let tex = Arc::new(
        Texture::from_srgb_rgba8(2, 2, &[255, 60, 60, 255, 60, 255, 60, 255, 60, 60, 255, 255, 255, 255, 60, 200])?
            .with_sampler(TextureWrap::ClampToEdge, TextureWrap::ClampToEdge, TextureFilter::Linear),
    );
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.02, 0.03, 0.06, 1.0));
    scene.camera.position = Vec3::new(1.5, 1.0, 4.5);
    scene.camera.target = Vec3::ZERO;
    scene.lights = vec![light(LightKind::Ambient, Vec3::ZERO, 1.0, Vec3::ONE)];
    scene.objects = vec![
        mesh(
            "box",
            &[0.9, 0.9, 0.9],
            Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
            material(Vec4::new(0.2, 0.3, 0.7, 1.0), 0.0, 0.6),
        )?,
        Object::Sprite {
            position: Vec3::new(-0.35, 0.0, -1.2),
            size: glam::Vec2::new(0.6, 0.6),
            center: glam::Vec2::splat(0.5),
            rotation: 0.0,
            color: Vec4::new(1.0, 0.2, 0.1, 1.0),
            size_attenuation: true,
            blending: Blending::Normal,
            depth_test: true,
            texture: None,
            matrix: Mat4::IDENTITY,
            axis_lock_y: false,
            soft: 0.0,
        },
        Object::Sprite {
            position: Vec3::new(0.35, 0.0, -1.2),
            size: glam::Vec2::new(0.8, 0.5),
            center: glam::Vec2::splat(0.5),
            rotation: 0.6,
            color: Vec4::new(1.0, 1.0, 1.0, 0.9),
            size_attenuation: true,
            blending: Blending::Normal,
            depth_test: false,
            texture: Some(tex.clone()),
            matrix: Mat4::IDENTITY,
            axis_lock_y: false,
            soft: 0.0,
        },
        Object::Sprite {
            position: Vec3::new(-1.0, -0.4, 0.5),
            size: glam::Vec2::new(0.7, 0.4),
            center: glam::Vec2::ZERO,
            rotation: 0.3,
            color: Vec4::new(0.9, 0.6, 0.2, 0.85),
            size_attenuation: true,
            blending: Blending::Normal,
            depth_test: true,
            texture: Some(tex),
            matrix: Mat4::from_rotation_y(0.25),
            axis_lock_y: false,
            soft: 0.0,
        },
        Object::Sprite {
            position: Vec3::new(0.0, -0.5, 1.2),
            size: glam::Vec2::new(0.6, 0.6),
            center: glam::Vec2::splat(0.5),
            rotation: 0.0,
            color: Vec4::new(0.4, 0.2, 0.05, 1.0),
            size_attenuation: true,
            blending: Blending::Additive,
            depth_test: true,
            texture: None,
            matrix: Mat4::IDENTITY,
            axis_lock_y: false,
            soft: 0.0,
        },
        Object::Sprite {
            position: Vec3::new(1.1, 0.5, -0.8),
            size: glam::Vec2::new(22.0, 12.0),
            center: glam::Vec2::splat(0.5),
            rotation: -0.4,
            color: Vec4::new(0.9, 0.2, 0.8, 1.0),
            size_attenuation: false,
            blending: Blending::Normal,
            depth_test: true,
            texture: None,
            matrix: Mat4::IDENTITY,
            axis_lock_y: false,
            soft: 0.0,
        },
    ];

    let cpu1 = render(&scene, 192, 144, 1)?;
    let cpu4 = render(&scene, 192, 144, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "CPU sprites 1T == 4T");
    let gpu1 = gpu_image(&device, &queue, &scene, 192, 144);
    let gpu2 = gpu_image(&device, &queue, &scene, 192, 144);
    assert_eq!(gpu1.rgba, gpu2.rgba, "GPU sprites deterministic");
    let (db, similar) = (psnr(&cpu1.rgba, &gpu1.rgba), ssim(&cpu1.rgba, &gpu1.rgba, 192, 144));
    eprintln!("sprites parity: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 40.0 && similar >= 0.995, "sprites parity: {db:.2} dB, SSIM {similar:.5}");

    let mut ortho_scene = scene.clone();
    ortho_scene.camera.ortho_height = Some(3.2);
    let ortho_cpu = render(&ortho_scene, 160, 120, 1)?;
    let ortho_gpu = gpu_image(&device, &queue, &ortho_scene, 160, 120);
    let (odb, osimilar) = (psnr(&ortho_cpu.rgba, &ortho_gpu.rgba), ssim(&ortho_cpu.rgba, &ortho_gpu.rgba, 160, 120));
    eprintln!("sprites ortho parity: {odb:.2} dB, SSIM {osimilar:.5}");
    assert!(odb >= 40.0 && osimilar >= 0.995, "sprites ortho parity: {odb:.2} dB, SSIM {osimilar:.5}");

    let mut bad = Scene::default();
    bad.objects = vec![Object::Sprite {
        position: Vec3::ZERO,
        size: glam::Vec2::new(0.0, 1.0),
        center: glam::Vec2::splat(0.5),
        rotation: 0.0,
        color: Vec4::ONE,
        size_attenuation: true,
        blending: Blending::Normal,
        depth_test: true,
        texture: None,
        matrix: Mat4::IDENTITY,
        axis_lock_y: false,
        soft: 0.0,
    }];
    let err = render_gpu(&device, &queue, &bad, 32, 32).expect_err("GPU rejects invalid sprite");
    assert!(err.message().contains("Sprite3D"), "GPU error names Sprite3D: {}", err.message());
    Ok(())
}

#[test]
fn sheen_and_toon_match_cpu_and_stay_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let make_scene = |objects: Vec<Object>, env: Environment| -> Scene {
        let mut scene = Scene::default();
        scene.environment = env;
        scene.tone_mapping = ToneMapping::Aces;
        scene.antialias = 2;
        scene.camera.position = Vec3::new(0.0, 0.4, 4.4);
        scene.camera.target = Vec3::ZERO;
        scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
        scene.lights = vec![
            light(LightKind::Directional, Vec3::new(2.0, 3.5, 4.0), 2.2, Vec3::ONE),
            light(LightKind::Ambient, Vec3::ZERO, 0.25, Vec3::ONE),
        ];
        scene.objects = objects;
        scene
    };

    let mut velvet = material(srgb_color(0.18, 0.20, 0.28).extend(1.0), 0.0, 0.75);
    velvet.sheen = 1.0;
    velvet.sheen_color = srgb_color(1.0, 0.4, 0.8);
    velvet.sheen_roughness = 0.4;

    let mut velvet_coat = velvet.clone();
    velvet_coat.clearcoat = 0.7;
    velvet_coat.clearcoat_roughness = 0.1;

    let mut toon_matte = material(srgb_color(0.85, 0.85, 0.83).extend(1.0), 0.0, 0.85);
    toon_matte.toon_steps = 3;

    let mut toon_glossy = material(srgb_color(0.2, 0.55, 0.95).extend(1.0), 0.1, 0.2);
    toon_glossy.toon_steps = 4;
    toon_glossy.clearcoat = 0.8;
    toon_glossy.clearcoat_roughness = 0.08;
    toon_glossy.emissive = Vec3::new(0.04, 0.02, 0.0);

    for (label, mat, env) in [
        ("velvet_studio", velvet.clone(), Environment::Studio),
        ("velvet_clearcoat", velvet_coat, Environment::Studio),
        ("toon_matte", toon_matte.clone(), Environment::None),
        ("toon_glossy_combo", toon_glossy, Environment::Studio),
    ] {
        let scene = make_scene(vec![mesh("sphere", &[0.95], Mat4::IDENTITY, mat)?], env);
        let cpu = render(&scene, 192, 192, 4)?;
        let gpu = renderer.encode_and_submit(&scene, 192, 192)?.read(&device, &queue)?;
        let (db, sim) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 192, 192));
        eprintln!("{label} GPU vs CPU: {db:.2} dB, SSIM {sim:.5}");
        assert!(db >= 45.0 && sim >= 0.99, "{label} parity: {db:.2} dB, SSIM {sim:.5}");
    }

    let base_mat = material(srgb_color(0.4, 0.5, 0.6).extend(1.0), 0.0, 0.6);
    let mut explicit_zero = base_mat.clone();
    explicit_zero.sheen = 0.0;
    explicit_zero.sheen_color = srgb_color(1.0, 0.4, 0.8);
    explicit_zero.sheen_roughness = 0.4;
    explicit_zero.toon_steps = 0;
    let base_gpu = renderer
        .encode_and_submit(
            &make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, base_mat.clone())?], Environment::Studio),
            120,
            120,
        )?
        .read(&device, &queue)?;
    let zero_gpu = renderer
        .encode_and_submit(
            &make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, explicit_zero)?], Environment::Studio),
            120,
            120,
        )?
        .read(&device, &queue)?;
    assert_eq!(base_gpu.rgba, zero_gpu.rgba, "GPU sheen=0 toonSteps=0 matches baseline bit-identically");

    let mut diff_toon = base_mat.clone();
    diff_toon.toon_steps = 3;
    let mut diff_sheen = base_mat.clone();
    diff_sheen.sheen = 1.0;
    diff_sheen.sheen_color = srgb_color(1.0, 0.4, 0.8);
    let mut diff_sheen_rough = diff_sheen.clone();
    diff_sheen_rough.sheen_roughness = 0.9;
    let cache_scene = make_scene(
        vec![
            mesh("sphere", &[0.45], Mat4::from_translation(Vec3::new(-1.1, 0.0, 0.0)), base_mat)?,
            mesh("sphere", &[0.45], Mat4::from_translation(Vec3::new(-0.35, 0.0, 0.0)), diff_toon)?,
            mesh("sphere", &[0.45], Mat4::from_translation(Vec3::new(0.4, 0.0, 0.0)), diff_sheen)?,
            mesh("sphere", &[0.45], Mat4::from_translation(Vec3::new(1.15, 0.0, 0.0)), diff_sheen_rough)?,
        ],
        Environment::None,
    );
    let cache_cpu = render(&cache_scene, 240, 120, 2)?;
    let cache_gpu = renderer.encode_and_submit(&cache_scene, 240, 120)?.read(&device, &queue)?;
    let cache_db = psnr(&cache_cpu.rgba, &cache_gpu.rgba);
    assert!(cache_db >= 45.0, "distinct sheen/toon materials never merge in draw cache: {cache_db:.2} dB");
    let velvet_gpu = renderer
        .encode_and_submit(
            &make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, velvet.clone())?], Environment::Studio),
            120,
            120,
        )?
        .read(&device, &queue)?;
    assert_ne!(base_gpu.rgba, velvet_gpu.rgba, "GPU velvet differs from baseline");

    let shared = Arc::new(make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, velvet)?], Environment::Studio));
    let first = renderer.encode_and_submit(&shared, 128, 128)?.read(&device, &queue)?;
    let expected = blake3::hash(&first.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, shared, device, queue) = (renderer.clone(), shared.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&shared, 128, 128)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == expected), "GPU sheen 1T == 4T deterministic");

    for mutate in [
        (|m: &mut Material| m.sheen = 2.0) as fn(&mut Material),
        |m| m.sheen_roughness = -0.1,
        |m| m.toon_steps = 1,
        |m| m.toon_steps = 99,
    ] {
        let mut bad = Material::default();
        mutate(&mut bad);
        let bad_scene = make_scene(vec![mesh("sphere", &[0.5], Mat4::IDENTITY, bad)?], Environment::None);
        assert!(renderer.encode_and_submit(&bad_scene, 32, 32).is_err(), "GPU rejects invalid sheen/toon");
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_height_fog_and_is_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut wall_mat = Material::default();
    wall_mat.color = Vec4::new(0.0, 0.0, 0.0, 1.0);
    wall_mat.emissive = srgb_color(0.07, 0.2, 0.8);
    wall_mat.roughness = 1.0;

    let mut base_scene = Scene::default();
    base_scene.environment = Environment::None;
    base_scene.tone_mapping = ToneMapping::Linear;
    base_scene.antialias = 1;
    base_scene.background = Some(Vec4::new(0.01, 0.01, 0.02, 1.0));
    base_scene.camera.position = Vec3::new(0.0, 3.0, 10.0);
    base_scene.camera.target = Vec3::new(0.0, 3.0, 0.0);
    base_scene.objects = vec![
        mesh("box", &[2.2, 8.0, 0.6], Mat4::from_translation(Vec3::new(0.0, 3.5, 0.0)), wall_mat.clone())?,
        mesh(
            "plane",
            &[16.0, 16.0],
            Mat4::from_translation(Vec3::new(0.0, -0.5, 0.0)) * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            wall_mat,
        )?,
    ];

    let mut fog_scene = base_scene.clone();
    fog_scene.fog = Some(Fog::Height { density: 0.45, base_y: 0.0, falloff: 1.2, color: srgb_color(1.0, 0.13, 0.13) });

    let cpu = render(&fog_scene, 240, 180, 1)?;
    let cpu_4t = render(&fog_scene, 240, 180, 4)?;
    assert_eq!(cpu.rgba, cpu_4t.rgba, "CPU height fog is 1T == 4T");

    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let gpu = renderer.encode_and_submit(&fog_scene, 240, 180)?.read(&device, &queue)?;
    let db = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("height fog CPU/GPU parity: {db:.2} dB");
    assert!(db >= 50.0, "height fog CPU/GPU parity {db:.2} dB < 50 dB");

    let mut zero_scene = base_scene.clone();
    zero_scene.fog = Some(Fog::Height { density: 0.0, base_y: 0.0, falloff: 1.2, color: srgb_color(1.0, 0.13, 0.13) });
    let off_gpu = renderer.encode_and_submit(&base_scene, 120, 90)?.read(&device, &queue)?;
    let zero_gpu = renderer.encode_and_submit(&zero_scene, 120, 90)?.read(&device, &queue)?;
    assert_eq!(off_gpu.rgba, zero_gpu.rgba, "GPU height fog density=0 matches None bit-identically");

    let shared_scene = Arc::new(fog_scene);
    let paint_hash = |renderer: &GpuRenderer, scene: &Scene| {
        blake3::hash(
            &renderer.encode_and_submit(scene, 120, 90).expect("encodes").read(&device, &queue).expect("read").rgba,
        )
    };
    let one_hash = paint_hash(&renderer, &shared_scene);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (renderer, scene) = (renderer.clone(), shared_scene.clone());
                let paint_hash = &paint_hash;
                scope.spawn(move || paint_hash(&renderer, &scene))
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("thread")).collect()
    });
    assert!(hashes.iter().all(|h| *h == one_hash), "GPU height fog 1T == 4T deterministic");

    let mut invalid = base_scene;
    invalid.fog = Some(Fog::Height { density: 0.4, base_y: 0.0, falloff: 0.0, color: Vec3::ONE });
    let err = renderer.encode_and_submit(&invalid, 32, 32).expect_err("GPU rejects invalid height fog");
    assert!(err.message().contains("fog") && err.message().contains("Scene3D"), "{}", err.message());
    Ok(())
}

#[test]
fn edges_json_renders_with_cpu_gpu_parity_and_determinism() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    struct EmptyAssets;
    impl supermotion_3d::Assets for EmptyAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
            Err(supermotion_3d::Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(supermotion_3d::Error::new(format!("no texture {src}")))
        }
    }
    let json = r#"{
        "camera":{"position":[2.4,1.8,3.2],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100},
        "background":[0.02,0.03,0.05,1],
        "environment":"none",
        "toneMapping":"linear",
        "antialias":2,
        "objects":[
            {"kind":"mesh","geometry":"box","args":[1.2,1.2,1.2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-0.9,0,0,1],"material":{"color":[0.05,0.07,0.1,1],"unlit":true}},
            {"kind":"edges","geometry":"box","args":[1.2,1.2,1.2],"threshold":15,"color":[1,1,1,1],"width":0.03,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-0.9,0,0,1]},
            {"kind":"mesh","geometry":"cylinder","args":[0.5,1.2],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.9,0,0,1],"material":{"color":[0.05,0.07,0.1,1],"unlit":true}},
            {"kind":"edges","geometry":"cylinder","args":[0.5,1.2],"threshold":15,"color":[0.2,0.8,1,0.75],"width":0.025,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.9,0,0,1]}
        ]
    }"#;
    let mut base_json = serde_json::from_str::<serde_json::Value>(json).expect("json");
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    for (aa, min_db) in [(1u32, 45.0), (4u32, 40.0)] {
        base_json["antialias"] = serde_json::json!(aa);
        let scene = Arc::new(supermotion_3d::parse_scene(&base_json.to_string(), &mut EmptyAssets)?);
        let cpu1 = render(&scene, 240, 180, 1)?;
        let cpu4 = render(&scene, 240, 180, 4)?;
        assert_eq!(cpu1.rgba, cpu4.rgba, "edges aa={aa} CPU 1T == 4T");
        let gpu = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;
        let (db, similar) = (psnr(&cpu1.rgba, &gpu.rgba), ssim(&cpu1.rgba, &gpu.rgba, 240, 180));
        eprintln!("edges aa={aa} CPU vs GPU: {db:.2} dB, SSIM {similar:.5}");
        assert!(db >= min_db && similar >= 0.99, "edges aa={aa} parity: {db:.2} dB, SSIM {similar:.5}");
    }
    base_json["antialias"] = serde_json::json!(4);
    let scene = Arc::new(supermotion_3d::parse_scene(&base_json.to_string(), &mut EmptyAssets)?);
    let gpu = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;

    let gpu_hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let (renderer, scene) = (renderer.clone(), scene.clone());
                let (device, queue) = (&device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&scene, 240, 180)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("thread")).collect()
    });
    let expected = blake3::hash(&gpu.rgba);
    assert!(gpu_hashes.iter().all(|h| *h == expected), "edges GPU 1T == 4T deterministic");
    Ok(())
}

fn pixel_at(image: &Image, x: usize, y: usize) -> [u8; 4] {
    let offset = (y * image.width as usize + x) * 4;
    image.rgba[offset..offset + 4].try_into().expect("pixel")
}

fn stripes() -> Result<Texture> {
    let mut texels = Vec::new();
    for _ in 0..8 {
        for x in 0..64 {
            let value = if (x / 8) % 2 == 0 { 255 } else { 0 };
            texels.extend_from_slice(&[value, value, value, 255]);
        }
    }
    Ok(Texture::from_srgb_rgba8(64, 8, &texels)?.with_sampler(
        TextureWrap::ClampToEdge,
        TextureWrap::ClampToEdge,
        TextureFilter::Linear,
    ))
}

fn glass_scene(antialias: u32, roughness: f32, backdrop: Option<Vec4>, sky: bool) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.antialias = antialias;
    scene.background = backdrop;
    scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    let mut striped = material(Vec4::ONE, 0.0, 0.5);
    striped.unlit = true;
    striped.texture = Some(Arc::new(stripes()?));
    let mut glass = material(Vec4::new(0.6, 1.0, 0.8, 1.0), 0.0, roughness);
    glass.transmission = 1.0;
    glass.ior = 1.5;
    glass.thickness = 0.4;
    glass.attenuation_color = Vec3::new(0.3, 1.0, 0.6);
    glass.attenuation_distance = 0.8;
    glass.clearcoat = 0.5;
    let mut red = material(Vec4::new(1.0, 0.0, 0.0, 0.5), 0.0, 0.5);
    red.unlit = true;
    scene.objects = vec![
        mesh("plane", &[8.0, 6.0], Mat4::from_translation(Vec3::new(0.0, 0.0, -2.0)), striped)?,
        mesh("sphere", &[0.9], Mat4::IDENTITY, glass)?,
        mesh("plane", &[0.3, 0.3], Mat4::from_translation(Vec3::new(0.0, 0.0, 1.3)), red)?,
    ];
    if sky {
        let mut texels = vec![Vec3::splat(0.05); 8 * 4];
        texels[2] = Vec3::new(30.0, 20.0, 10.0);
        texels[9] = Vec3::new(2.0, 6.0, 1.0);
        scene.env_map = Some(Arc::new(supermotion_3d::EnvMap::from_texels(8, 4, texels)?));
        scene.background_environment = true;
        scene.background = None;
    }
    Ok(scene)
}

#[test]
fn refractive_glass_matches_the_cpu_and_repeats_bit_identically_at_every_antialias() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    for antialias in [1, 2, 4] {
        for (roughness, backdrop, sky) in [
            (0.0, None, false),
            (0.0, Some(Vec4::new(0.1, 0.2, 0.9, 1.0)), false),
            (0.5, None, false),
            (0.2, None, true),
        ] {
            let scene = glass_scene(antialias, roughness, backdrop, sky)?;
            let cpu = render(&scene, 320, 240, 4)?;
            let first = renderer.encode_and_submit(&scene, 320, 240).expect("encodes").read(&device, &queue)?;
            let again = renderer.encode_and_submit(&scene, 320, 240).expect("encodes").read(&device, &queue)?;
            assert_eq!(first.rgba, again.rgba, "antialias {antialias}: a repeated GPU frame is bit-identical");
            let (db, similar) = (psnr(&cpu.rgba, &first.rgba), ssim(&cpu.rgba, &first.rgba, 320, 240));
            eprintln!("glass antialias {antialias} roughness {roughness}: {db:.2} dB, SSIM {similar:.5}");
            let (least_db, least_ssim) = if antialias == 1 { (45.0, 0.995) } else { (34.0, 0.99) };
            assert!(
                db >= least_db && similar >= least_ssim,
                "antialias {antialias} roughness {roughness} backdrop {backdrop:?} sky {sky}: {db:.2} dB, SSIM {similar:.5}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_refractive_gpu_frame_refracts_blurs_and_tints_like_the_cpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let frame = |scene: &Scene| {
        renderer.encode_and_submit(scene, 160, 120).expect("encodes").read(&device, &queue).expect("read")
    };
    let clear = frame(&glass_scene(1, 0.0, None, false)?);
    let mut flat = glass_scene(1, 0.0, None, false)?;
    if let Object::Mesh { material, .. } = &mut flat.objects[1] {
        material.ior = 1.0;
    }
    let unseen = frame(&flat);
    let (mut moved, mut visible, mut greys) = (0, 0, 0);
    let frosted = frame(&glass_scene(1, 0.5, None, false)?);
    for y in 40..80 {
        for x in 50..110 {
            let (a, b) = (pixel_at(&clear, x, y), pixel_at(&unseen, x, y));
            moved += usize::from(a[..3] != b[..3]);
            visible += usize::from(a[3] == 255);
            let p = pixel_at(&frosted, x, y);
            greys += usize::from(p[0] != 0 && p[0] != 255);
        }
    }
    assert!(moved > 2400 / 8, "ior 1.5 displaces the stripes on the GPU: {moved}");
    assert_eq!(visible, 2400, "clear glass over an opaque backdrop stays fully visible");
    assert!(greys > 2400 / 2, "roughness 0.5 frosts the refracted stripes: {greys}");
    let mut white = glass_scene(1, 0.0, Some(Vec4::ONE), false)?;
    white.tone_mapping = ToneMapping::Linear;
    white.objects.remove(0);
    white.objects.pop();
    let tinted = frame(&white);
    let c = pixel_at(&tinted, 80, 60);
    assert!(c[1] > c[2] && c[2] > c[0] && c[3] == 255, "the volume tints the white backdrop: {c:?}");
    Ok(())
}

fn gpu_wing_luma(image: &Image, horizontal: bool) -> f64 {
    let cx = image.width / 2;
    let cy = image.height / 2;
    let mut sum = 0.0;
    let mut count = 0usize;
    for d in 18u32..=34 {
        for sign in [-1i32, 1i32] {
            let (x, y) = if horizontal {
                ((cx as i32 + sign * d as i32) as u32, cy)
            } else {
                (cx, (cy as i32 + sign * d as i32) as u32)
            };
            let idx = ((y * image.width + x) * 4) as usize;
            sum += 0.299 * f64::from(image.rgba[idx])
                + 0.587 * f64::from(image.rgba[idx + 1])
                + 0.114 * f64::from(image.rgba[idx + 2]);
            count += 1;
        }
    }
    sum / count as f64
}

#[test]
fn anisotropy_matches_cpu_and_stays_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let make_scene = |objects: Vec<Object>, lights: Vec<Light>, env: Environment, tone: ToneMapping| -> Scene {
        let mut scene = Scene::default();
        scene.environment = env;
        scene.tone_mapping = tone;
        scene.antialias = 1;
        scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
        scene.camera.target = Vec3::ZERO;
        scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
        scene.lights = lights;
        scene.objects = objects;
        scene
    };

    let sun_front = vec![light(LightKind::Directional, Vec3::new(0.0, 0.0, 4.0), 2.5, Vec3::ONE)];
    let mut brushed_0 = material(srgb_color(0.85, 0.86, 0.88).extend(1.0), 1.0, 0.25);
    brushed_0.anisotropy = 0.85;
    brushed_0.anisotropy_rotation = 0.0;

    let mut brushed_90 = brushed_0.clone();
    brushed_90.anisotropy_rotation = std::f32::consts::FRAC_PI_2;

    let mut brushed_coat = brushed_0.clone();
    brushed_coat.clearcoat = 0.8;
    brushed_coat.clearcoat_roughness = 0.08;

    let mut brushed_sheen = brushed_0.clone();
    brushed_sheen.metalness = 0.4;
    brushed_sheen.sheen = 0.7;
    brushed_sheen.sheen_color = srgb_color(1.0, 0.45, 0.8);

    let mut rect_light = Light::default();
    rect_light.kind = LightKind::RectArea { width: 2.2, height: 0.7 };
    rect_light.color = Vec3::ONE;
    rect_light.intensity = 3.0;
    rect_light.position = Vec3::new(0.0, 1.2, 3.2);
    rect_light.target = Vec3::ZERO;
    let rect_lights = vec![rect_light];
    let point_spot_lights = vec![
        light(LightKind::Point, Vec3::new(1.5, 2.0, 3.0), 18.0, Vec3::new(1.0, 0.9, 0.8)),
        light(LightKind::Spot { cone_degrees: 35.0 }, Vec3::new(-1.5, 2.2, 3.0), 20.0, Vec3::new(0.8, 0.9, 1.0)),
    ];

    for (label, objs, lights, env, tone) in [
        (
            "aniso_rot0",
            vec![mesh("sphere", &[1.0], Mat4::IDENTITY, brushed_0.clone())?],
            sun_front.clone(),
            Environment::None,
            ToneMapping::Linear,
        ),
        (
            "aniso_rot90",
            vec![mesh("sphere", &[1.0], Mat4::IDENTITY, brushed_90.clone())?],
            sun_front.clone(),
            Environment::None,
            ToneMapping::Linear,
        ),
        (
            "aniso_clearcoat_studio",
            vec![mesh("sphere", &[0.95], Mat4::IDENTITY, brushed_coat)?],
            sun_front.clone(),
            Environment::Studio,
            ToneMapping::Aces,
        ),
        (
            "aniso_sheen_studio",
            vec![mesh("sphere", &[0.95], Mat4::IDENTITY, brushed_sheen)?],
            sun_front.clone(),
            Environment::Studio,
            ToneMapping::Aces,
        ),
        (
            "aniso_rect_area",
            vec![mesh("plane", &[2.8, 2.8], Mat4::IDENTITY, brushed_0.clone())?],
            rect_lights,
            Environment::None,
            ToneMapping::Aces,
        ),
        (
            "aniso_floor_point_spot",
            vec![mesh(
                "plane",
                &[4.0, 4.0],
                Mat4::from_translation(Vec3::new(0.0, -0.7, 0.0)) * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                brushed_0.clone(),
            )?],
            point_spot_lights,
            Environment::None,
            ToneMapping::Aces,
        ),
    ] {
        let scene = make_scene(objs, lights, env, tone);
        let cpu = render(&scene, 160, 160, 1)?;
        let gpu = renderer.encode_and_submit(&scene, 160, 160)?.read(&device, &queue)?;
        let (db, sim) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 160, 160));
        eprintln!("{label} GPU vs CPU: {db:.2} dB, SSIM {sim:.5}");
        assert!(db >= 45.0 && sim >= 0.99, "{label} parity: {db:.2} dB, SSIM {sim:.5}");
        if label == "aniso_rot0" {
            let (h, v) = (gpu_wing_luma(&gpu, true), gpu_wing_luma(&gpu, false));
            assert!(h > v + 40.0, "GPU rot=0 stretches horizontally: h={h:.2} v={v:.2}");
        } else if label == "aniso_rot90" {
            let (h, v) = (gpu_wing_luma(&gpu, true), gpu_wing_luma(&gpu, false));
            assert!(v > h + 40.0, "GPU rot=pi/2 stretches vertically: h={h:.2} v={v:.2}");
        }
    }

    let base_mat = material(srgb_color(0.85, 0.86, 0.88).extend(1.0), 1.0, 0.25);
    let mut explicit_zero = base_mat.clone();
    explicit_zero.anisotropy = 0.0;
    explicit_zero.anisotropy_rotation = 1.23;
    let base_gpu = renderer
        .encode_and_submit(
            &make_scene(
                vec![mesh("sphere", &[0.95], Mat4::IDENTITY, base_mat.clone())?],
                sun_front.clone(),
                Environment::Studio,
                ToneMapping::Aces,
            ),
            120,
            120,
        )?
        .read(&device, &queue)?;
    let zero_gpu = renderer
        .encode_and_submit(
            &make_scene(
                vec![mesh("sphere", &[0.95], Mat4::IDENTITY, explicit_zero)?],
                sun_front.clone(),
                Environment::Studio,
                ToneMapping::Aces,
            ),
            120,
            120,
        )?
        .read(&device, &queue)?;
    assert_eq!(base_gpu.rgba, zero_gpu.rgba, "GPU anisotropy=0 matches baseline bit-identically");

    let mut brushed_45 = brushed_0.clone();
    brushed_45.anisotropy_rotation = std::f32::consts::FRAC_PI_4;
    let cache_scene = make_scene(
        vec![
            mesh("sphere", &[0.42], Mat4::from_translation(Vec3::new(-1.05, 0.0, 0.0)), base_mat)?,
            mesh("sphere", &[0.42], Mat4::from_translation(Vec3::new(-0.35, 0.0, 0.0)), brushed_0.clone())?,
            mesh("sphere", &[0.42], Mat4::from_translation(Vec3::new(0.35, 0.0, 0.0)), brushed_90)?,
            mesh("sphere", &[0.42], Mat4::from_translation(Vec3::new(1.05, 0.0, 0.0)), brushed_45)?,
        ],
        sun_front.clone(),
        Environment::None,
        ToneMapping::Aces,
    );
    let cache_cpu = render(&cache_scene, 240, 120, 1)?;
    let cache_gpu = renderer.encode_and_submit(&cache_scene, 240, 120)?.read(&device, &queue)?;
    let cache_db = psnr(&cache_cpu.rgba, &cache_gpu.rgba);
    assert!(cache_db >= 45.0, "distinct anisotropy materials never merge in draw cache: {cache_db:.2} dB");

    let shared = Arc::new(make_scene(
        vec![mesh("sphere", &[0.95], Mat4::IDENTITY, brushed_0)?],
        sun_front.clone(),
        Environment::Studio,
        ToneMapping::Aces,
    ));
    let first = renderer.encode_and_submit(&shared, 128, 128)?.read(&device, &queue)?;
    let expected = blake3::hash(&first.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, shared, device, queue) = (renderer.clone(), shared.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&shared, 128, 128)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == expected), "GPU anisotropy 1T == 4T deterministic");

    for (mutate, needle) in [
        ((|m: &mut Material| m.anisotropy = 1.5) as fn(&mut Material), "anisotropy"),
        (|m| m.anisotropy = -0.1, "anisotropy"),
        (|m| m.anisotropy = f32::NAN, "anisotropy"),
        (|m| m.anisotropy_rotation = f32::INFINITY, "anisotropyRotation"),
    ] {
        let mut bad = Material::default();
        mutate(&mut bad);
        let bad_scene = make_scene(
            vec![mesh("sphere", &[0.5], Mat4::IDENTITY, bad)?],
            sun_front.clone(),
            Environment::None,
            ToneMapping::Aces,
        );
        let msg =
            renderer.encode_and_submit(&bad_scene, 32, 32).expect_err("GPU rejects invalid anisotropy").to_string();
        assert!(msg.contains(needle), "expected {needle} in {msg}");
    }
    Ok(())
}

#[test]
fn iridescence_matches_cpu_and_is_deterministic_on_gpu() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let make_scene = |objects: Vec<Object>, env: Environment| -> Scene {
        let mut scene = Scene::default();
        scene.environment = env;
        scene.tone_mapping = ToneMapping::Aces;
        scene.antialias = 4;
        scene.camera.position = Vec3::new(0.0, 0.2, 4.4);
        scene.camera.target = Vec3::ZERO;
        scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
        scene.lights = vec![
            light(LightKind::Directional, Vec3::new(0.4, 0.6, 4.0), 1.8, Vec3::ONE),
            light(LightKind::Ambient, Vec3::ZERO, 0.15, Vec3::ONE),
        ];
        scene.objects = objects;
        scene
    };

    let mut metal_400 = material(srgb_color(0.82, 0.82, 0.82).extend(1.0), 1.0, 0.16);
    metal_400.iridescence = 1.0;
    metal_400.iridescence_ior = 1.3;
    metal_400.iridescence_thickness = 400.0;

    let mut bubble = material(srgb_color(0.95, 0.97, 1.0).extend(0.35), 0.0, 0.06);
    bubble.iridescence = 1.0;
    bubble.iridescence_ior = 1.3;
    bubble.iridescence_thickness = 480.0;

    let mut metal_coat = metal_400.clone();
    metal_coat.clearcoat = 0.7;
    metal_coat.clearcoat_roughness = 0.08;

    let mut sheen_irid = material(srgb_color(0.6, 0.62, 0.68).extend(1.0), 0.8, 0.25);
    sheen_irid.iridescence = 0.85;
    sheen_irid.iridescence_ior = 1.5;
    sheen_irid.iridescence_thickness = 320.0;
    sheen_irid.sheen = 0.5;
    sheen_irid.sheen_color = srgb_color(1.0, 0.7, 0.9);

    let mut toon_irid = material(srgb_color(0.75, 0.78, 0.85).extend(1.0), 0.8, 0.2);
    toon_irid.toon_steps = 4;
    toon_irid.iridescence = 1.0;
    toon_irid.iridescence_ior = 1.3;
    toon_irid.iridescence_thickness = 400.0;

    for (label, mat, env) in [
        ("irid_metal_400", metal_400.clone(), Environment::Studio),
        ("irid_bubble", bubble, Environment::Studio),
        ("irid_clearcoat", metal_coat, Environment::Studio),
        ("irid_sheen", sheen_irid, Environment::Studio),
        ("irid_toon", toon_irid, Environment::Studio),
    ] {
        let scene = make_scene(vec![mesh("sphere", &[0.95], Mat4::IDENTITY, mat)?], env);
        let cpu = render(&scene, 192, 192, 4)?;
        let gpu = renderer.encode_and_submit(&scene, 192, 192)?.read(&device, &queue)?;
        let (db, sim) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 192, 192));
        eprintln!("{label} GPU vs CPU: {db:.2} dB, SSIM {sim:.5}");
        assert!(db >= 45.0 && sim >= 0.99, "{label} parity: {db:.2} dB, SSIM {sim:.5}");
    }

    let base_mat = material(srgb_color(0.82, 0.82, 0.82).extend(1.0), 1.0, 0.16);
    let mut explicit_zero = base_mat.clone();
    explicit_zero.iridescence = 0.0;
    explicit_zero.iridescence_ior = 1.8;
    explicit_zero.iridescence_thickness = 520.0;
    let base_gpu = renderer
        .encode_and_submit(
            &make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, base_mat.clone())?], Environment::Studio),
            120,
            120,
        )?
        .read(&device, &queue)?;
    let zero_gpu = renderer
        .encode_and_submit(
            &make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, explicit_zero)?], Environment::Studio),
            120,
            120,
        )?
        .read(&device, &queue)?;
    assert_eq!(base_gpu.rgba, zero_gpu.rgba, "GPU iridescence=0 matches baseline bit-identically");

    let mut irid_200 = metal_400.clone();
    irid_200.iridescence_thickness = 200.0;
    let mut irid_ior_2 = metal_400.clone();
    irid_ior_2.iridescence_ior = 2.0;
    let cache_scene = make_scene(
        vec![
            mesh("sphere", &[0.32], Mat4::from_translation(Vec3::new(-1.1, 0.0, 0.0)), base_mat)?,
            mesh("sphere", &[0.32], Mat4::from_translation(Vec3::new(-0.37, 0.0, 0.0)), metal_400.clone())?,
            mesh("sphere", &[0.32], Mat4::from_translation(Vec3::new(0.37, 0.0, 0.0)), irid_200)?,
            mesh("sphere", &[0.32], Mat4::from_translation(Vec3::new(1.1, 0.0, 0.0)), irid_ior_2)?,
        ],
        Environment::Studio,
    );
    let cache_cpu = render(&cache_scene, 240, 120, 4)?;
    let cache_gpu = renderer.encode_and_submit(&cache_scene, 240, 120)?.read(&device, &queue)?;
    let cache_db = psnr(&cache_cpu.rgba, &cache_gpu.rgba);
    eprintln!("irid_cache GPU vs CPU: {cache_db:.2} dB");
    assert!(cache_db >= 45.0, "distinct iridescence materials never merge in draw cache: {cache_db:.2} dB");

    let shared = Arc::new(make_scene(vec![mesh("sphere", &[0.9], Mat4::IDENTITY, metal_400)?], Environment::Studio));
    let first = renderer.encode_and_submit(&shared, 128, 128)?.read(&device, &queue)?;
    let expected = blake3::hash(&first.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, shared, device, queue) = (renderer.clone(), shared.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&shared, 128, 128)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == expected), "GPU iridescence 1T == 4T deterministic");

    for mutate in [
        (|m: &mut Material| m.iridescence = 2.0) as fn(&mut Material),
        |m| m.iridescence_ior = 0.5,
        |m| m.iridescence_thickness = -10.0,
    ] {
        let mut bad = Material::default();
        mutate(&mut bad);
        let bad_scene = make_scene(vec![mesh("sphere", &[0.5], Mat4::IDENTITY, bad)?], Environment::None);
        assert!(renderer.encode_and_submit(&bad_scene, 32, 32).is_err(), "GPU rejects invalid iridescence");
    }
    Ok(())
}

#[test]
fn reflector_matches_cpu_orientation_clip_roughness_fresnel_and_determinism() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let unlit = |c: Vec3| {
        let mut m = Material::default();
        m.unlit = true;
        m.color = c.extend(1.0);
        m
    };
    let build = |reflectivity: f32, fresnel: f32, roughness: f32, sky: bool| -> Result<Scene> {
        let mut scene = Scene::default();
        scene.camera.position = Vec3::new(0.0, 1.6, 5.5);
        scene.camera.target = Vec3::ZERO;
        scene.camera.fov_y_degrees = 45.0;
        scene.environment = Environment::None;
        scene.tone_mapping = ToneMapping::Linear;
        scene.antialias = 1;
        scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
        scene.objects = vec![
            mesh("box", &[0.8, 0.6, 0.8], Mat4::from_translation(Vec3::new(-0.9, 1.4, 0.0)), unlit(Vec3::X))?,
            mesh("box", &[0.8, 0.6, 0.8], Mat4::from_translation(Vec3::new(-0.9, 0.4, 0.0)), unlit(Vec3::Z))?,
            mesh("box", &[0.8, 1.2, 0.8], Mat4::from_translation(Vec3::new(0.9, 0.7, 0.0)), unlit(Vec3::Y))?,
            mesh(
                "box",
                &[0.8, 0.6, 0.8],
                Mat4::from_translation(Vec3::new(0.0, -0.8, 0.0)),
                unlit(Vec3::new(1.0, 1.0, 0.0)),
            )?,
            Object::Reflector {
                width: 8.0,
                depth: 8.0,
                matrix: Mat4::IDENTITY,
                color: Vec3::ONE,
                reflectivity,
                fresnel,
                roughness,
            },
        ];
        if sky {
            let mut texels = vec![Vec3::new(0.05, 0.08, 0.15); 8 * 4];
            texels[2] = Vec3::new(0.9, 0.4, 0.2);
            texels[10] = Vec3::new(0.2, 0.8, 0.5);
            scene.env_map = Some(Arc::new(supermotion_3d::EnvMap::from_texels(8, 4, texels)?));
            scene.background_environment = true;
            scene.background = None;
        }
        Ok(scene)
    };
    let project_px = |cam: &supermotion_3d::Camera, size: (u32, u32), p: Vec3| {
        let view = glam::camera::rh::view::look_at_mat4(cam.position, cam.target, cam.up);
        let proj = cam.projection(size.0 as f32 / size.1 as f32);
        let clip = proj * view * p.extend(1.0);
        ((clip.x / clip.w * 0.5 + 0.5) * size.0 as f32, (0.5 - clip.y / clip.w * 0.5) * size.1 as f32)
    };
    let size = (160u32, 120u32);
    for (reflectivity, fresnel, roughness, sky) in
        [(1.0, 0.0, 0.0, false), (0.8, 0.5, 0.5, false), (0.7, 0.5, 0.0, true)]
    {
        let s = build(reflectivity, fresnel, roughness, sky)?;
        let cpu = render(&s, size.0, size.1, 4)?;
        let gpu = renderer.encode_and_submit(&s, size.0, size.1)?.read(&device, &queue)?;
        let db = psnr(&cpu.rgba, &gpu.rgba);
        let similar = ssim(&cpu.rgba, &gpu.rgba, size.0 as usize, size.1 as usize);
        eprintln!("reflector r={reflectivity} f={fresnel} rough={roughness} sky={sky}: {db:.2} dB, SSIM {similar:.5}");
        assert!(db >= 40.0 && similar >= 0.99, "reflector GPU vs CPU: {db:.2} dB, SSIM {similar:.5}");
        if reflectivity == 1.0 {
            let (rx, ry) = project_px(&s.camera, size, Vec3::new(-0.9, -1.4, 0.0));
            let (bx, by) = project_px(&s.camera, size, Vec3::new(-0.9, -0.4, 0.0));
            let (gx, gy) = project_px(&s.camera, size, Vec3::new(0.9, -0.7, 0.0));
            let (yx, yy) = project_px(&s.camera, size, Vec3::new(0.0, -0.8, 0.0));
            let red = pixel_at(&gpu, rx as usize, ry as usize);
            let blue = pixel_at(&gpu, bx as usize, by as usize);
            let green = pixel_at(&gpu, gx as usize, gy as usize);
            let under = pixel_at(&gpu, yx as usize, yy as usize);
            assert!(red[0] > 200 && red[1] < 30 && red[2] < 30, "GPU red reflection: {red:?}");
            assert!(blue[2] > 200 && blue[0] < 30 && blue[1] < 30, "GPU blue reflection: {blue:?}");
            assert!(green[1] > 200 && green[0] < 30 && green[2] < 30, "GPU green reflection: {green:?}");
            assert!(under[0] < 20 && under[1] < 20 && under[2] < 20, "GPU clips below plane: {under:?}");
        }
    }

    let mut base_no_ref = build(0.0, 0.5, 0.0, false)?;
    let zero_ref = renderer.encode_and_submit(&base_no_ref, size.0, size.1)?.read(&device, &queue)?;
    base_no_ref.objects.pop();
    let plain = renderer.encode_and_submit(&base_no_ref, size.0, size.1)?.read(&device, &queue)?;
    assert_eq!(zero_ref.rgba, plain.rgba, "GPU reflectivity=0 matches baseline bit-identically");

    let renderer = Arc::new(renderer);
    let shared = Arc::new(build(0.7, 0.5, 0.3, false)?);
    let expected = blake3::hash(&renderer.encode_and_submit(&shared, size.0, size.1)?.read(&device, &queue)?.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, shared, device, queue) = (renderer.clone(), shared.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&shared, size.0, size.1)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == expected), "GPU reflector 1T == 4T deterministic");
    Ok(())
}

#[test]
fn motion_blur_matches_cpu_with_bloom_ssao_dof_post_sky_and_is_deterministic() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let size = (160u32, 120u32);
    assert!(
        renderer.encode_and_submit_scenes(&[], size.0, size.1).err().is_some_and(|e| e.message().contains("Scene3D"))
    );

    let box_mesh = Arc::new(primitive("box", &[0.55, 0.55, 0.55])?);
    let floor_mesh = Arc::new(primitive("plane", &[12.0, 12.0])?);
    let env_map = Arc::new(supermotion_3d::EnvMap::from_radiance(include_bytes!(
        "../../supermotion/tests/fixtures/three/studio.hdr"
    ))?);

    let make_scene = |t: f32, antialias: u32, with_sky: bool, with_fx: bool| {
        let mut mat = Material::default();
        mat.color = Vec4::new(0.2, 0.3, 0.5, 1.0);
        mat.emissive = Vec3::new(3.0, 1.2, 0.3);
        let mut floor_mat = Material::default();
        floor_mat.color = Vec4::new(0.08, 0.1, 0.14, 1.0);
        floor_mat.roughness = 0.7;
        let angle = t * 0.5;
        let mut scene = Scene::default();
        scene.antialias = antialias;
        scene.camera.position = Vec3::new(angle.sin() * 4.5, 1.0, angle.cos() * 4.5);
        scene.camera.target = Vec3::ZERO;
        scene.camera.fov_y_degrees = 42.0;
        if with_sky {
            scene.env_map = Some(env_map.clone());
            scene.background_environment = true;
            scene.background = None;
        } else {
            scene.environment = Environment::Studio;
            scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
        }
        if with_fx {
            scene.bloom = Some(Bloom::default());
            scene.ssao = Some(Ssao::default());
            scene.dof = Some(Dof::default());
            let mut post = PostFx::default();
            post.vignette = 0.25;
            post.contrast = 1.1;
            scene.post = Some(post);
        }
        scene.lights = vec![light(LightKind::Directional, Vec3::new(3.0, 5.0, 4.0), 2.2, Vec3::ONE)];
        scene.objects = vec![
            Object::Mesh {
                mesh: floor_mesh.clone(),
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.6, 0.0))
                    * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                material: floor_mat,
            },
            Object::Mesh {
                mesh: box_mesh.clone(),
                matrix: Mat4::from_translation(Vec3::new(t * 1.6, 0.0, 0.0)) * Mat4::from_rotation_y(t * 0.9),
                material: mat,
            },
        ];
        scene
    };

    let single = make_scene(0.0, 2, false, false);
    let gpu_direct = renderer.encode_and_submit(&single, size.0, size.1)?.read(&device, &queue)?;
    let gpu_one = renderer.encode_and_submit_scenes(&[&single], size.0, size.1)?.read(&device, &queue)?;
    assert_eq!(gpu_direct.rgba, gpu_one.rgba, "single-scene encode_and_submit_scenes is bit-identical");

    for (label, antialias, with_sky, with_fx) in
        [("plain-aa2", 2, false, false), ("sky-aa1", 1, true, false), ("fullfx-aa4", 4, false, true)]
    {
        let scenes: Vec<Scene> = (0..4)
            .map(|i| {
                let offset = ((i as f32 + 0.5) / 4.0 - 0.5) * 0.75;
                make_scene(offset, antialias, with_sky, with_fx)
            })
            .collect();
        let refs: Vec<&Scene> = scenes.iter().collect();
        let cpu = supermotion_3d::render_scenes(&refs, size.0, size.1, 4)?;
        let gpu = renderer.encode_and_submit_scenes(&refs, size.0, size.1)?.read(&device, &queue)?;
        let db = psnr(&cpu.rgba, &gpu.rgba);
        eprintln!("motionBlur {label}: {db:.2} dB");
        assert!(db >= 40.0, "motionBlur {label} GPU vs CPU: {db:.2} dB");
    }

    let s: Vec<Scene> = (0..4).map(|i| make_scene(((i as f32 + 0.5) / 4.0 - 0.5) * 0.5, 2, false, true)).collect();
    let refs: Vec<&Scene> = s.iter().collect();
    let expected = blake3::hash(&renderer.encode_and_submit_scenes(&refs, size.0, size.1)?.read(&device, &queue)?.rgba);
    let renderer = Arc::new(renderer);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, refs, device, queue) = (renderer.clone(), &refs, &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit_scenes(refs, size.0, size.1)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(hashes.iter().all(|h| *h == expected), "GPU motionBlur 1T == 4T deterministic");
    Ok(())
}

#[test]
fn pcss_soft_shadows_match_cpu_and_zero_matches_baseline() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let make_scene = |kind: LightKind, pos: Vec3, intensity: f32, shadow_radius: f32, occ_y: f32| -> Result<Scene> {
        let mut s = Scene::default();
        s.environment = Environment::None;
        s.tone_mapping = ToneMapping::Linear;
        s.shadows = true;
        s.antialias = 1;
        s.background = Some(Vec4::new(0.02, 0.02, 0.03, 1.0));
        s.camera.position = Vec3::new(0.0, 5.2, 4.2);
        s.camera.target = Vec3::new(0.0, 0.0, 0.0);
        let mut l = light(kind, pos, intensity, Vec3::ONE);
        l.shadow_map_size = Some(512);
        l.shadow_radius = shadow_radius;
        l.shadow_bounds = Some(4.5);
        s.lights = vec![l, light(LightKind::Ambient, Vec3::ZERO, 0.12, Vec3::ONE)];
        s.objects = vec![
            mesh(
                "plane",
                &[12.0, 12.0],
                Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                material(Vec4::new(0.85, 0.85, 0.85, 1.0), 0.0, 0.9),
            )?,
            mesh(
                "box",
                &[1.4, 0.16, 1.4],
                Mat4::from_translation(Vec3::new(0.0, occ_y, 0.0)),
                material(Vec4::new(0.75, 0.35, 0.25, 1.0), 0.0, 0.6),
            )?,
        ];
        Ok(s)
    };

    let base_dir = make_scene(LightKind::Directional, Vec3::new(0.4, 6.0, 0.4), 1.6, 0.0, 1.5)?;
    let zero_gpu = renderer.encode_and_submit(&base_dir, 192, 144)?.read(&device, &queue)?;
    let mut omitted = base_dir.clone();
    omitted.lights[0].shadow_radius = 0.0;
    let omitted_gpu = renderer.encode_and_submit(&omitted, 192, 144)?.read(&device, &queue)?;
    assert_eq!(zero_gpu.rgba, omitted_gpu.rgba, "GPU shadowRadius 0 matches omitted bit-identically");

    for (label, kind, pos, intensity, radius, occ_y) in [
        ("directional_near", LightKind::Directional, Vec3::new(0.5, 6.0, 0.4), 1.6, 0.14, 0.15),
        ("directional_far", LightKind::Directional, Vec3::new(0.5, 6.0, 0.4), 1.6, 0.14, 2.0),
        ("spot_far", LightKind::Spot { cone_degrees: 35.0 }, Vec3::new(0.5, 5.0, 0.4), 45.0, 0.22, 1.8),
        ("point_far", LightKind::Point, Vec3::new(0.5, 4.5, 0.4), 38.0, 0.22, 1.6),
    ] {
        let s = make_scene(kind, pos, intensity, radius, occ_y)?;
        let cpu = render(&s, 192, 144, 4)?;
        let gpu = renderer.encode_and_submit(&s, 192, 144)?.read(&device, &queue)?;
        let db = psnr(&cpu.rgba, &gpu.rgba);
        eprintln!("pcss {label} parity: {db:.2} dB");
        assert!(db >= 40.0, "pcss {label} GPU matches CPU: {db:.2} dB");
    }

    let mut multi = make_scene(LightKind::Directional, Vec3::new(2.0, 6.0, 1.0), 1.2, 0.12, 1.4)?;
    let mut spot = light(LightKind::Spot { cone_degrees: 35.0 }, Vec3::new(-2.0, 5.0, 0.5), 35.0, Vec3::ONE);
    spot.shadow_map_size = Some(512);
    spot.shadow_radius = 0.2;
    let mut point = light(LightKind::Point, Vec3::new(0.0, 4.0, -2.0), 28.0, Vec3::ONE);
    point.shadow_map_size = Some(256);
    point.shadow_radius = 0.18;
    multi.lights.push(spot);
    multi.lights.push(point);
    let multi = Arc::new(multi);
    let cpu1 = render(&multi, 160, 120, 1)?;
    let cpu4 = render(&multi, 160, 120, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "PCSS multi-light CPU 1T == 4T");
    let gpu_ref = renderer.encode_and_submit(&multi, 160, 120)?.read(&device, &queue)?;
    let multi_db = psnr(&cpu1.rgba, &gpu_ref.rgba);
    eprintln!("pcss multi-light parity: {multi_db:.2} dB");
    assert!(multi_db >= 40.0, "pcss multi-light GPU matches CPU: {multi_db:.2} dB");
    let gpu_hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, multi, device, queue) = (renderer.clone(), multi.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&multi, 160, 120)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    let expected = blake3::hash(&gpu_ref.rgba);
    assert!(gpu_hashes.iter().all(|h| *h == expected), "PCSS multi-light GPU 1T == 4T");
    Ok(())
}

#[test]
fn post_cube_lut_matches_cpu_with_intensity_and_determinism() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let swap = Arc::new(supermotion_3d::Lut3D::parse(
        "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n1 0 0\n1 0 1\n0 1 0\n0 1 1\n1 1 0\n1 1 1\n",
    )?);
    let invert = Arc::new(supermotion_3d::Lut3D::parse(
        "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n",
    )?);
    let warm = Arc::new(supermotion_3d::Lut3D::parse(
        "DOMAIN_MIN 0.1 0.1 0.1\nDOMAIN_MAX 0.9 0.9 0.9\nLUT_3D_SIZE 2\n0.08 0.02 0.0\n1.0 0.1 0.0\n0.1 0.92 0.0\n1.0 0.98 0.08\n0.08 0.05 0.72\n1.0 0.14 0.72\n0.1 0.92 0.75\n1.0 0.98 0.85\n",
    )?);

    let base_scene = pbr_scene(1)?;
    let base_cpu = render(&base_scene, 160, 120, 4)?;
    let base_gpu = renderer.encode_and_submit(&base_scene, 160, 120)?.read(&device, &queue)?;
    eprintln!("post lut pbr_scene baseline parity: {:.2} dB", psnr(&base_cpu.rgba, &base_gpu.rgba));
    let mut zero_scene = pbr_scene(1)?;
    let mut zero_post = PostFx::default();
    zero_post.lut = Some(invert.clone());
    zero_post.lut_intensity = 0.0;
    zero_scene.post = Some(zero_post);
    let zero_gpu = renderer.encode_and_submit(&zero_scene, 160, 120)?.read(&device, &queue)?;
    assert_eq!(base_gpu.rgba, zero_gpu.rgba, "GPU lutIntensity 0 matches baseline bit-identically");

    let mut chart_scene = Scene::default();
    chart_scene.environment = Environment::None;
    chart_scene.tone_mapping = ToneMapping::Linear;
    chart_scene.antialias = 1;
    let mut chart_rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u8 {
        for x in 0..16u8 {
            chart_rgba.extend_from_slice(&[x * 17, y * 17, x.wrapping_mul(7) ^ y.wrapping_mul(13), 255]);
        }
    }
    let chart_tex = Arc::new(Texture::from_srgb_rgba8(16, 16, &chart_rgba)?);
    let mut chart_mat = material(Vec4::ONE, 0.0, 1.0);
    chart_mat.unlit = true;
    chart_mat.texture = Some(chart_tex);
    chart_scene.objects = vec![mesh("plane", &[10.0, 10.0], Mat4::IDENTITY, chart_mat)?];

    for (label, lut, intensity) in [
        ("warm_full", warm.clone(), 1.0),
        ("warm_half", warm.clone(), 0.5),
        ("invert_full", invert.clone(), 1.0),
        ("swap_full", swap.clone(), 1.0),
    ] {
        let mut s = chart_scene.clone();
        let mut post = PostFx::default();
        post.lut = Some(lut.clone());
        post.lut_intensity = intensity;
        s.post = Some(post.clone());
        let cpu = render(&s, 160, 120, 4)?;
        let gpu = renderer.encode_and_submit(&s, 160, 120)?.read(&device, &queue)?;
        let db = psnr(&cpu.rgba, &gpu.rgba);
        eprintln!("post lut {label} chart parity: {db:.2} dB");
        assert!(db >= 50.0, "post lut {label} chart GPU matches CPU: {db:.2} dB");

        let mut pbr = pbr_scene(1)?;
        pbr.post = Some(post);
        let pcpu = render(&pbr, 160, 120, 4)?;
        let pgpu = renderer.encode_and_submit(&pbr, 160, 120)?.read(&device, &queue)?;
        let pdb = psnr(&pcpu.rgba, &pgpu.rgba);
        eprintln!("post lut {label} pbr parity: {pdb:.2} dB");
        assert!(pdb >= 45.0, "post lut {label} pbr GPU matches CPU: {pdb:.2} dB");
    }

    let mut flat = Scene::default();
    flat.environment = Environment::None;
    flat.tone_mapping = ToneMapping::Linear;
    flat.antialias = 1;
    let mut swatch = material(Vec4::new(0.25, 0.55, 0.85, 1.0), 0.0, 1.0);
    swatch.unlit = true;
    flat.objects = vec![mesh("plane", &[10.0, 10.0], Mat4::IDENTITY, swatch)?];
    let base_flat = renderer.encode_and_submit(&flat, 64, 64)?.read(&device, &queue)?;
    let mut half_post = PostFx::default();
    half_post.lut = Some(swap.clone());
    half_post.lut_intensity = 0.5;
    flat.post = Some(half_post);
    let half_flat = renderer.encode_and_submit(&flat, 64, 64)?.read(&device, &queue)?;
    let mut full_post = PostFx::default();
    full_post.lut = Some(swap);
    full_post.lut_intensity = 1.0;
    flat.post = Some(full_post);
    let full_flat = renderer.encode_and_submit(&flat, 64, 64)?.read(&device, &queue)?;
    let expect = |a: u8, b: u8| ((f32::from(a) + f32::from(b)) * 0.5).round() as u8;
    for ch in 0..3 {
        assert!(
            half_flat.rgba[ch].abs_diff(expect(base_flat.rgba[ch], full_flat.rgba[ch])) <= 1,
            "GPU lutIntensity 0.5 blends halfway on channel {ch}: base={} half={} full={}",
            base_flat.rgba[ch],
            half_flat.rgba[ch],
            full_flat.rgba[ch]
        );
    }

    let mut graded = pbr_scene(1)?;
    let mut post = PostFx::default();
    post.lut = Some(warm);
    post.lut_intensity = 0.8;
    graded.post = Some(post);
    let graded = Arc::new(graded);
    let cpu1 = render(&graded, 160, 120, 1)?;
    let cpu4 = render(&graded, 160, 120, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "LUT CPU 1T == 4T");
    let expected = blake3::hash(&renderer.encode_and_submit(&graded, 160, 120)?.read(&device, &queue)?.rgba);
    let gpu_hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, graded, device, queue) = (renderer.clone(), graded.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&graded, 160, 120)
                            .expect("encodes")
                            .read(device, queue)
                            .expect("read")
                            .rgba,
                    )
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().expect("thread"))
            .collect()
    });
    assert!(gpu_hashes.iter().all(|h| *h == expected), "LUT GPU 1T == 4T");
    Ok(())
}

fn skin_parity(device: &wgpu::Device, queue: &wgpu::Queue, what: &str, scene: &Scene) -> Result<()> {
    let cpu = render(scene, 160, 120, 0)?;
    assert_eq!(cpu.rgba, render(scene, 160, 120, 1)?.rgba);
    let gpu = gpu_image(device, queue, scene, 160, 120);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 160, 120);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("{what}: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98, "{what}: SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_subsurface() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut wax = material(Vec4::new(0.9, 0.8, 0.7, 1.0), 0.0, 0.6);
    wax.subsurface = 1.0;
    wax.subsurface_color = Vec3::new(1.0, 0.4, 0.2);
    wax.thickness = 0.1;
    let mut coated = wax.clone();
    coated.clearcoat = 1.0;
    let thickness: Vec<u8> = (0..16u32 * 16).flat_map(|at| [0, (at % 16) as u8 * 16, 0, 255]).collect();
    let mut mapped = wax.clone();
    mapped.thickness = 1.0;
    mapped.set_surface_map(SurfaceMap::Thickness, Some(Arc::new(Texture::from_linear_rgba8(16, 16, &thickness)?)));
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 0.5, 5.0);
    scene.environment = Environment::None;
    scene.antialias = 1;
    let mut sun = Light::default();
    sun.kind = LightKind::Directional;
    sun.position = Vec3::new(3.0, 1.0, -2.0);
    sun.intensity = 2.0;
    let mut lamp = Light::default();
    lamp.kind = LightKind::Point;
    lamp.position = Vec3::new(-1.5, 0.5, -1.5);
    lamp.intensity = 4.0;
    let mut panel = Light::default();
    panel.kind = LightKind::RectArea { width: 2.0, height: 1.0 };
    panel.position = Vec3::new(0.0, 2.0, -2.0);
    panel.intensity = 3.0;
    scene.lights = vec![sun, lamp, panel];
    let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
    scene.objects = vec![
        mesh("sphere", &[0.6, 48.0, 24.0], at(-1.4), wax)?,
        mesh("sphere", &[0.6, 48.0, 24.0], at(0.0), coated)?,
        mesh("plane", &[1.2, 1.2], at(1.4), mapped)?,
    ];
    skin_parity(&device, &queue, "subsurface", &scene)
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_fur() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let json = r#"{"camera":{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","lights":[{"type":"directional","color":[1,1,1],"intensity":2,"position":[2,3,2],"target":[0,0,0]}],"objects":[{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.7,48,24],"material":{"color":[0.8,0.45,0.2,1],"roughness":0.8},"fur":{"length":0.2,"density":32,"seed":3}}]}"#;
    let mut scene = parse_scene(json, &mut projection::Stock)?;
    scene.antialias = 1;
    skin_parity(&device, &queue, "fur", &scene)
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_a_matcap() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let ball: Vec<u8> =
        (0..64u32 * 64).flat_map(|at| [((at % 64) * 4) as u8, ((at / 64) * 4) as u8, 96, 255]).collect();
    let mut painted = material(Vec4::new(1.0, 0.9, 0.8, 1.0), 0.0, 0.5);
    painted.matcap = Some(Arc::new(Texture::from_srgb_rgba8(64, 64, &ball)?));
    let mut glassy = painted.clone();
    glassy.color.w = 0.5;
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(1.5, 1.5, 4.5);
    scene.fog = Some(Fog::Linear { near: 3.0, far: 9.0, color: Vec3::new(0.2, 0.2, 0.3) });
    scene.objects = vec![
        mesh("torus", &[0.8, 0.3, 32.0, 64.0], Mat4::from_rotation_x(0.5), painted)?,
        mesh("sphere", &[0.4, 32.0, 16.0], Mat4::from_translation(Vec3::new(0.6, 0.3, 1.2)), glassy)?,
    ];
    scene.antialias = 1;
    let cpu = render(&scene, 160, 120, 0)?;
    assert_eq!(cpu.rgba, render(&scene, 160, 120, 1)?.rgba);
    let gpu = gpu_image(&device, &queue, &scene, 160, 120);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 160, 120);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("matcap: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98 && closeness >= 40.0, "SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

#[test]
fn a_gpu_matcap_looks_the_same_anywhere_in_an_orthographic_frame() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let ball: Vec<u8> =
        (0..64u32 * 64).flat_map(|at| [((at % 64) * 4) as u8, ((at / 64) * 4) as u8, 96, 255]).collect();
    let mut painted = material(Vec4::ONE, 0.0, 0.5);
    painted.matcap = Some(Arc::new(Texture::from_srgb_rgba8(64, 64, &ball)?));
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    scene.camera.target = Vec3::ZERO;
    scene.camera.ortho_height = Some(4.0);
    let mut at = |x: f32| -> Result<Image> {
        scene.objects =
            vec![mesh("sphere", &[0.5, 64.0, 32.0], Mat4::from_translation(Vec3::new(x, 0.0, 0.0)), painted.clone())?];
        Ok(gpu_image(&device, &queue, &scene, 64, 64))
    };
    let (centred, moved) = (at(0.0)?, at(-1.25)?);
    for y in 26..38 {
        for x in 26..38 {
            let (here, there) = (pixel_at(&centred, x, y), pixel_at(&moved, x - 20, y));
            assert!(
                here.iter().zip(there).all(|(a, b)| a.abs_diff(b) <= 2),
                "at {x},{y} the centred ball is {here:?} and the moved one {there:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_under_a_physical_sky_with_panels() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let width = 256u32;
    let height = 128u32;
    let texels: Vec<Vec3> = (0..width * height)
        .map(|at| Vec3::splat(0.05) + Vec3::new(0.3, 0.5, 0.9) * (1.0 - (at / width) as f32 / height as f32))
        .collect();
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 1.0, 4.0);
    scene.antialias = 1;
    scene.background_environment = true;
    scene.env_map = Some(Arc::new(EnvMap::from_texels(width, height, texels)?));
    let plain = render(&scene, 160, 120, 0)?;
    scene.env_map = parsed_environment(
        r#"{"base":{"sky":{"sunElevation":8,"sunAzimuth":30}},"panels":[{"direction":[-1,0.6,0.8],"width":40,"height":15,"color":[1,0.8,0.6],"intensity":4}]}"#,
    )?;
    scene.objects = vec![
        mesh("sphere", &[0.8, 48.0, 24.0], Mat4::IDENTITY, material(Vec4::ONE, 1.0, 0.15))?,
        mesh(
            "box",
            &[5.0, 0.1, 5.0],
            Mat4::from_translation(Vec3::new(0.0, -0.9, 0.0)),
            material(Vec4::splat(0.8), 0.0, 0.8),
        )?,
    ];
    let cpu = render(&scene, 160, 120, 0)?;
    assert!(cpu.rgba != plain.rgba);
    assert_eq!(cpu.rgba, render(&scene, 160, 120, 1)?.rgba);
    let gpu = gpu_image(&device, &queue, &scene, 160, 120);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 160, 120);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("sky and panels: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98 && closeness >= 40.0, "SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

fn parsed_environment(environment: &str) -> Result<Option<Arc<EnvMap>>> {
    struct NoAssets;
    impl supermotion_3d::Assets for NoAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
            Err(supermotion_3d::Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(supermotion_3d::Error::new(format!("no texture {src}")))
        }
    }
    let json = format!(
        r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100}},"environment":{environment},"objects":[]}}"#
    );
    Ok(supermotion_3d::parse_scene(&json, &mut NoAssets)?.env_map)
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_area_light_shadows() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut panel = light(LightKind::RectArea { width: 2.5, height: 1.5 }, Vec3::new(1.0, 3.5, 1.0), 3.0, Vec3::ONE);
    let mut scene = Scene::default();
    scene.camera.position = Vec3::new(0.0, 3.0, 5.0);
    scene.antialias = 1;
    scene.shadows = true;
    scene.objects = vec![
        mesh("sphere", &[0.6, 48.0, 24.0], Mat4::IDENTITY, material(Vec4::new(0.9, 0.3, 0.2, 1.0), 0.0, 0.4))?,
        mesh(
            "box",
            &[6.0, 0.1, 6.0],
            Mat4::from_translation(Vec3::new(0.0, -0.9, 0.0)),
            material(Vec4::splat(0.8), 0.0, 0.8),
        )?,
    ];
    for shadow_radius in [0.0, 0.1] {
        panel.shadow_radius = shadow_radius;
        panel.shadow_samples = 0;
        scene.lights = vec![panel];
        let unshadowed = render(&scene, 160, 120, 0)?;
        panel.shadow_samples = 8;
        scene.lights = vec![panel];
        let cpu = render(&scene, 160, 120, 0)?;
        assert!(cpu.rgba != unshadowed.rgba);
        let gpu = gpu_image(&device, &queue, &scene, 160, 120);
        let similar = ssim(&cpu.rgba, &gpu.rgba, 160, 120);
        let closeness = psnr(&cpu.rgba, &gpu.rgba);
        eprintln!("area shadows, radius {shadow_radius}: SSIM {similar:.5}, {closeness:.1} dB");
        assert!(similar >= 0.98 && closeness >= 40.0, "SSIM {similar:.5}, {closeness:.1} dB");
    }
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_water() -> Result<()> {
    struct NoFiles;
    impl supermotion_3d::Assets for NoFiles {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
            Err(supermotion_3d::Error::new(format!("no model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(supermotion_3d::Error::new(format!("no texture {src}")))
        }
    }
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let scene = supermotion_3d::parse_scene(
        r#"{"camera":{"position":[0,2.5,7],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},
        "environment":"studio","antialias":4,
        "lights":[{"type":"directional","color":[1,1,1],"intensity":1.5,"position":[3,5,2],"target":[0,0,0]}],
        "objects":[{"kind":"water","component":"Water3D","size":[12,12],"segments":96,"height":0.35,"wavelength":4,
        "foam":0.5,"seed":3,"time":1.2,"material":{"color":[0.02,0.2,0.3,1],"roughness":0.15}}]}"#,
        &mut NoFiles,
    )?;
    let cpu = render(&scene, 240, 160, 1)?;
    assert_eq!(cpu.rgba, render(&scene, 240, 160, 4)?.rgba);
    let gpu = gpu_image(&device, &queue, &scene, 240, 160);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 240, 160);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("water: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98 && closeness >= 35.0, "SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_a_bump_map() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let dimples: Vec<u8> = (0..64u32 * 64)
        .flat_map(|at| {
            let wave = |step: u32| (step as f32 * std::f32::consts::TAU / 16.0).sin();
            let height = (127.5 + 127.0 * wave(at % 64) * wave(at / 64)) as u8;
            [height, height, height, 255]
        })
        .collect();
    let heights = Texture::from_linear_rgba8(64, 64, &dimples)?;
    let scene = supermotion_3d::parse_scene(
        r#"{"camera":{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},
        "environment":"studio","antialias":4,
        "lights":[{"type":"directional","color":[1,1,1],"intensity":1.5,"position":[3,2,2],"target":[0,0,0]}],
        "objects":[{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[1],
        "material":{"roughness":0.4,"bumpMap":"dimples.png","bumpScale":6}}]}"#,
        &mut OneTexture(Arc::new(heights)),
    )?;
    let cpu = render(&scene, 200, 160, 1)?;
    assert_eq!(cpu.rgba, render(&scene, 200, 160, 4)?.rgba);
    let gpu = gpu_image(&device, &queue, &scene, 200, 160);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 200, 160);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("bump: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98 && closeness >= 35.0, "SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

struct OneTexture(Arc<Texture>);

impl supermotion_3d::Assets for OneTexture {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(self.0.clone())
    }
}

#[test]
fn the_gpu_renderer_matches_the_cpu_on_a_decal() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let checks: Vec<u8> = (0..64u32 * 64)
        .flat_map(|at| if (at % 64 / 16 + at / 64 / 16).is_multiple_of(2) { [230, 30, 60, 255] } else { [240; 4] })
        .collect();
    let map = Texture::from_srgb_rgba8(64, 64, &checks)?;
    let scene = supermotion_3d::parse_scene(
        r#"{"camera":{"position":[0,0,3],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},
        "environment":"studio","antialias":4,"shadows":true,
        "lights":[{"type":"directional","color":[1,1,1],"intensity":1.5,"position":[3,2,2],"target":[0,0,0]}],
        "objects":[{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[1],"material":{"roughness":0.4},
        "decals":[{"map":"checks.png","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,1,1],"size":[1.2,1,1]}]}]}"#,
        &mut OneTexture(Arc::new(map)),
    )?;
    let cpu = render(&scene, 200, 160, 1)?;
    assert_eq!(cpu.rgba, render(&scene, 200, 160, 4)?.rgba);
    let gpu = gpu_image(&device, &queue, &scene, 200, 160);
    let similar = ssim(&cpu.rgba, &gpu.rgba, 200, 160);
    let closeness = psnr(&cpu.rgba, &gpu.rgba);
    eprintln!("decal: SSIM {similar:.5}, {closeness:.1} dB");
    assert!(similar >= 0.98 && closeness >= 35.0, "SSIM {similar:.5}, {closeness:.1} dB");
    Ok(())
}

#[test]
fn a_decal_stays_on_top_of_a_mesh_that_fades_on_both_renderers() -> Result<()> {
    let scene = parse_scene(
        r#"{"camera":{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},
        "environment":"none","toneMapping":"linear","antialias":4,"lights":[{"type":"ambient","intensity":1}],
        "objects":[{"kind":"mesh","component":"Mesh","geometry":"box","args":[2,2,2],
        "material":{"color":[0.2,0.2,0.2,1],"opacity":0.5},
        "decals":[{"map":"red.png","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.68,0.2,1,1],"size":[0.4,0.4,1]}]}]}"#,
        &mut OneTexture(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255, 0, 0, 255])?)),
    )?;
    let mut images = vec![render(&scene, 240, 180, 4)?];
    if let Some((device, queue)) = device() {
        images.push(gpu_image(&device, &queue, &scene, 240, 180));
    }
    for (renderer, image) in ["CPU", "GPU"].iter().zip(&images) {
        let [red, green, _, alpha] = pixel_at(image, 169, 75);
        assert!(alpha.abs_diff(191) <= 2 && red > 170 && green < 35, "{renderer}: {red},{green}, alpha {alpha}");
    }
    parity(&scene, "a decal that fades")
}

fn pixel_sized(width: f32, camera: &str, fields: &str) -> Result<Scene> {
    let place = r#""objectId":255,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]"#;
    let json = format!(
        r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100{camera}}},
        "layoutHeight":180,"environment":"none","toneMapping":"linear","antialias":1,{fields}"lights":[],"objects":[
        {{"kind":"sprite","component":"Sprite3D","size":[{width},40],"sizeAttenuation":false,{place}}},
        {{"kind":"points","component":"Points3D","positions":[[0,1,0]],"size":36,"sizeAttenuation":false,{place}}}]}}"#
    );
    parse_scene(&json, &mut OneTexture(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255; 4])?)))
}

#[test]
fn pixel_sized_sprites_and_points_keep_their_share_of_the_picture_at_any_output_size() -> Result<()> {
    let device = device();
    let filled = |image: &Image| {
        let drawn = image.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[0] > 100 && pixel[3] > 100).count();
        drawn as f32 / (image.width * image.height) as f32
    };
    for (what, camera, fields) in [
        ("perspective", "", ""),
        ("orthographic", r#","orthoHeight":4"#, ""),
        ("equirect", r#","projection":"equirect""#, ""),
        ("lens", "", r#""lens":{"type":"radial","k1":0.3},"#),
        ("object id", "", r#""output":"objectId","#),
    ] {
        let scene = pixel_sized(90.0, camera, fields)?;
        let share = filled(&render(&scene, 360, 180, 4)?);
        assert!((0.04..0.085).contains(&share), "{what}: {share} at its layout size");
        for height in [90, 180, 360] {
            let mut images = vec![render(&scene, height * 2, height, 4)?];
            if let Some((device, queue)) = &device {
                images.push(gpu_image(device, queue, &scene, height * 2, height));
            }
            for image in &images {
                let got = filled(image);
                assert!((got - share).abs() < 0.004, "{what} at height {height}: {got} of the picture, not {share}");
            }
        }
        let mut unmeasured = scene.clone();
        unmeasured.layout_height = None;
        assert_eq!(render(&scene, 360, 180, 2)?.rgba, render(&unmeasured, 360, 180, 2)?.rgba, "{what} at scale 1");
    }
    Ok(())
}

fn parity(scene: &Scene, what: &str) -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let cpu = render(scene, 240, 180, 4)?;
    let gpu = renderer.encode_and_submit(scene, 240, 180)?.read(&device, &queue)?;
    let (db, similar) = (psnr(&cpu.rgba, &gpu.rgba), ssim(&cpu.rgba, &gpu.rgba, 240, 180));
    eprintln!("{what}: {db:.2} dB, SSIM {similar:.5}");
    assert!(db >= 35.0 && similar >= 0.98, "{what} parity: {db:.2} dB, SSIM {similar:.5}");
    Ok(())
}

fn beams_scene(antialias: u32) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.antialias = antialias;
    scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    scene.background = Some(Vec4::new(0.2, 0.25, 0.3, 1.0));
    let mut black = material(Vec4::new(0.0, 0.0, 0.0, 1.0), 0.0, 1.0);
    black.unlit = true;
    scene.objects = vec![mesh("box", &[0.6, 1.4, 0.1], Mat4::from_translation(Vec3::new(0.6, 0.0, 0.0)), black)?];
    let mut rays = GodRays::default();
    rays.position = Vec3::new(-1.0, 1.0, -20.0);
    rays.intensity = 8.0;
    scene.god_rays = Some(rays);
    Ok(scene)
}

#[test]
fn god_rays_match_the_cpu_over_a_colour_and_over_a_sky() -> Result<()> {
    for antialias in [1, 2] {
        parity(&beams_scene(antialias)?, "god rays over a colour")?;
    }
    let mut sky = beams_scene(2)?;
    sky.background = None;
    let texels = [[Vec3::new(1.5, 1.2, 0.9); 4], [Vec3::new(0.1, 0.1, 0.2); 4]].concat();
    let map = supermotion_3d::EnvMap::from_texels(4, 2, texels)?;
    sky.env_map = Some(Arc::new(map));
    sky.background_environment = true;
    parity(&sky, "god rays over a sky")
}

#[test]
fn shaped_bokeh_matches_the_cpu() -> Result<()> {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    scene.background = Some(Vec4::new(0.02, 0.02, 0.03, 1.0));
    let mut white = material(Vec4::new(1.0, 0.9, 0.6, 1.0), 0.0, 1.0);
    white.unlit = true;
    scene.objects = vec![mesh("sphere", &[0.4], Mat4::IDENTITY, white)?];
    let mut dof = Dof::default();
    dof.focus_distance = 1.0;
    dof.aperture = 4.0;
    dof.max_blur = 0.08;
    dof.blades = 5;
    dof.blade_rotation = 0.4;
    dof.squeeze = 1.6;
    scene.dof = Some(dof);
    let mut round = scene.clone();
    if let Some(dof) = &mut round.dof {
        dof.blades = 0;
        dof.squeeze = 1.0;
    }
    if let Some((device, queue)) = device() {
        let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
        let shaped = renderer.encode_and_submit(&scene, 240, 180)?.read(&device, &queue)?;
        let plain = renderer.encode_and_submit(&round, 240, 180)?.read(&device, &queue)?;
        assert_ne!(shaped.rgba, plain.rgba, "the blades reach the shader");
    }
    parity(&scene, "shaped bokeh")
}

#[test]
fn an_output_refuses_a_shader_by_the_name_the_user_wrote() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let mut shader =
        supermotion_3d::ShaderMaterial::new("fn shade_custom(i: CustomInput) -> vec4f { return vec4f(1.0); }");
    shader.vertex_wgsl = Some(
        "fn displace_vertex(input: VertexInput) -> VertexOutput { return VertexOutput(input.position, input.normal); }"
            .into(),
    );
    let mut shaded = Material::default();
    shaded.shader = Some(Box::new(shader));
    let mut scene = Scene::default();
    scene.objects = vec![mesh("box", &[1.0, 1.0, 1.0], Mat4::IDENTITY, shaded)?];
    scene.output = Output::Normal;
    let renderer = GpuRenderer::new(&device, &queue)?;
    let error = renderer.encode_and_submit(&scene, 8, 8).map(|_| ()).expect_err("an output");
    assert!(error.message().contains("a shaderMaterial that has vertexWgsl"), "{}", error.message());
    Ok(())
}

#[test]
fn the_gpu_renderer_bends_the_picture_as_the_cpu_does() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    for (lens, post) in [
        (LensBend::Radial { k1: 0.3, k2: 0.0 }, true),
        (LensBend::Radial { k1: -0.12, k2: 0.0 }, false),
        (LensBend::Panini { amount: 0.8 }, false),
    ] {
        let mut scene = pbr_scene(1)?;
        scene.lens = Some(lens);
        scene.post = post.then(|| {
            let mut post = PostFx::default();
            post.vignette = 0.5;
            post
        });
        let cpu = render(&scene, 320, 240, 4)?;
        let gpu = gpu_image(&device, &queue, &scene, 320, 240);
        assert_eq!((gpu.width, gpu.height), (320, 240));
        let similar = ssim(&cpu.rgba, &gpu.rgba, 320, 240);
        assert!(similar >= 0.995, "{lens:?}: SSIM {similar:.5}");
        assert_eq!(gpu.rgba, gpu_image(&device, &queue, &scene, 320, 240).rgba);
    }
    Ok(())
}
