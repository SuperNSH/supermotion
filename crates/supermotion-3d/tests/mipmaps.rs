#[path = "support/graphics_card.rs"]
mod graphics_card;

use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};
use supermotion_3d::gpu::GpuRenderer;
use supermotion_3d::{
    Assets, Environment, Error, Image, Light, LightKind, Material, Mesh, ModelPart, Object, Result, Scene, Texture,
    TextureFilter, TextureWrap, parse_scene, render,
};

struct OneTextureAssets(Arc<Texture>);

impl Assets for OneTextureAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(Arc::clone(&self.0))
    }
}

fn checker_texture(size: u32, cell: u32, repeat: Vec2) -> Texture {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let light = ((x / cell) + (y / cell)) % 2 == 0;
            let v = if light { 235u8 } else { 20u8 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    Texture::from_srgb_rgba8(size, size, &rgba)
        .expect("checker texture")
        .with_sampler(TextureWrap::Repeat, TextureWrap::Repeat, TextureFilter::Linear)
        .with_repeat(repeat)
}

fn floor_mesh() -> Mesh {
    let mut mesh = Mesh::default();
    mesh.positions = vec![
        Vec3::new(-100.0, 0.0, -100.0),
        Vec3::new(-100.0, 0.0, 2.0),
        Vec3::new(100.0, 0.0, 2.0),
        Vec3::new(100.0, 0.0, -100.0),
    ];
    mesh.normals = vec![Vec3::Y; 4];
    mesh.uvs = vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0)];
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh
}

fn floor_scene(texture: Arc<Texture>, dx: f32, unlit: bool) -> Scene {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.background = Some(Vec4::new(0.05, 0.08, 0.12, 1.0));
    scene.camera.position = Vec3::new(dx, 1.5, 4.0);
    scene.camera.target = Vec3::new(dx, 0.0, -16.0);
    scene.camera.fov_y_degrees = 45.0;
    scene.camera.near = 0.2;
    scene.camera.far = 160.0;
    if !unlit {
        let mut ambient = Light::default();
        ambient.kind = LightKind::Ambient;
        ambient.intensity = 0.4;
        ambient.color = Vec3::ONE;
        let mut directional = Light::default();
        directional.kind = LightKind::Directional;
        directional.position = Vec3::new(4.0, 10.0, 5.0);
        directional.intensity = 2.0;
        directional.color = Vec3::ONE;
        scene.lights = vec![ambient, directional];
    }
    let mut material = Material::default();
    material.color = Vec4::ONE;
    material.texture = Some(texture);
    material.unlit = unlit;
    material.roughness = 0.9;
    material.metalness = 0.0;
    scene.objects = vec![Object::Mesh { mesh: Arc::new(floor_mesh()), matrix: Mat4::IDENTITY, material }];
    scene
}

fn far_band_change(frames: &[Image], y0: u32, y1: u32) -> f64 {
    let mut total = 0.0f64;
    let mut samples = 0u64;
    for pair in frames.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        for y in y0..y1 {
            for x in 0..a.width {
                let i = ((y * a.width + x) * 4) as usize;
                for c in 0..3 {
                    total += (i32::from(a.rgba[i + c]) - i32::from(b.rgba[i + c])).abs() as f64;
                    samples += 1;
                }
            }
        }
    }
    total / samples as f64
}

fn psnr(a: &Image, b: &Image) -> f64 {
    let squared: f64 = a.rgba.iter().zip(&b.rgba).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
    let mse = squared / a.rgba.len() as f64;
    if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
}

fn gpu_context() -> Option<(wgpu::Device, wgpu::Queue, GpuRenderer)> {
    let (device, queue) = graphics_card::device()?;
    let renderer = GpuRenderer::new(&device, &queue).expect("gpu renderer");
    Some((device, queue, renderer))
}

#[test]
fn far_checkerboard_floor_does_not_sparkle_on_cpu_and_gpu() -> Result<()> {
    let size = (256, 144);
    let mipped = Arc::new(checker_texture(64, 4, Vec2::new(60.0, 30.0)));
    let unmipped = Arc::new(checker_texture(64, 4, Vec2::new(60.0, 30.0)).with_mipmaps(false));
    assert!(mipped.use_mipmaps());
    assert_eq!(mipped.effective_anisotropy(), 8);
    assert!(!unmipped.use_mipmaps());
    assert_eq!(unmipped.effective_anisotropy(), 1);

    let cpu_mipped: Vec<Image> = (0..6)
        .map(|f| render(&floor_scene(Arc::clone(&mipped), f as f32 * 0.13, true), size.0, size.1, 4))
        .collect::<Result<_>>()?;
    let cpu_unmipped: Vec<Image> = (0..6)
        .map(|f| render(&floor_scene(Arc::clone(&unmipped), f as f32 * 0.13, true), size.0, size.1, 4))
        .collect::<Result<_>>()?;

    let cpu_change = far_band_change(&cpu_mipped, 66, 76);
    let cpu_raw_change = far_band_change(&cpu_unmipped, 66, 76);
    assert!(cpu_change < 6.0, "CPU far band sparkle too high: {cpu_change:.2} (unmipped {cpu_raw_change:.2})");
    assert!(
        cpu_raw_change > cpu_change * 2.0 && cpu_raw_change > 10.0,
        "expected unmipped floor to sparkle more than mipped: mipped={cpu_change:.2} unmipped={cpu_raw_change:.2}"
    );

    if let Some((device, queue, renderer)) = gpu_context() {
        let gpu_mipped: Vec<Image> = (0..6)
            .map(|f| {
                renderer
                    .encode_and_submit(&floor_scene(Arc::clone(&mipped), f as f32 * 0.13, true), size.0, size.1)?
                    .read(&device, &queue)
            })
            .collect::<Result<_>>()?;
        let gpu_unmipped: Vec<Image> = (0..6)
            .map(|f| {
                renderer
                    .encode_and_submit(&floor_scene(Arc::clone(&unmipped), f as f32 * 0.13, true), size.0, size.1)?
                    .read(&device, &queue)
            })
            .collect::<Result<_>>()?;
        let gpu_change = far_band_change(&gpu_mipped, 66, 76);
        let gpu_raw_change = far_band_change(&gpu_unmipped, 66, 76);
        assert!(gpu_change < 6.0, "GPU far band sparkle too high: {gpu_change:.2} (unmipped {gpu_raw_change:.2})");
        assert!(
            gpu_raw_change > gpu_change * 2.0 && gpu_raw_change > 10.0,
            "expected GPU unmipped floor to sparkle more than mipped: mipped={gpu_change:.2} unmipped={gpu_raw_change:.2}"
        );
    }
    Ok(())
}

#[test]
fn mipmap_floor_cpu_and_gpu_match_above_40_db() -> Result<()> {
    let size = (256, 144);
    let tex = Arc::new(checker_texture(64, 4, Vec2::new(60.0, 30.0)));
    let scene = floor_scene(tex, 0.0, true);
    let cpu1 = render(&scene, size.0, size.1, 1)?;
    let cpu4 = render(&scene, size.0, size.1, 4)?;
    assert_eq!(cpu1.rgba, cpu4.rgba, "CPU 1 worker and 4 workers must be bit-identical");

    if let Some((device, queue, renderer)) = gpu_context() {
        let gpu = renderer.encode_and_submit(&scene, size.0, size.1)?.read(&device, &queue)?;
        let db = psnr(&cpu1, &gpu);
        assert!(db >= 40.0, "CPU vs GPU mipmapped floor PSNR too low: {db:.2} dB");
    }
    Ok(())
}

#[test]
fn nearest_filtered_sprite_stays_level_zero_and_deterministic() -> Result<()> {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u32 {
        for x in 0..16u32 {
            let color = match (x % 2, y % 2) {
                (0, 0) => [255, 0, 0, 255],
                (1, 0) => [0, 255, 0, 255],
                (0, 1) => [0, 0, 255, 255],
                _ => [255, 255, 0, 255],
            };
            rgba.extend_from_slice(&color);
        }
    }
    let default_nearest = Arc::new(Texture::from_srgb_rgba8(16, 16, &rgba)?.with_sampler(
        TextureWrap::ClampToEdge,
        TextureWrap::ClampToEdge,
        TextureFilter::Nearest,
    ));
    let explicit_off = Arc::new((*default_nearest).clone().with_mipmaps(false));
    assert!(!default_nearest.use_mipmaps());
    assert_eq!(default_nearest.effective_anisotropy(), 1);
    assert!(!explicit_off.use_mipmaps());
    assert_eq!(explicit_off.effective_anisotropy(), 1);

    let mut quad = Mesh::default();
    quad.positions = vec![
        Vec3::new(-1.0, -1.0, 0.0),
        Vec3::new(1.0, -1.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(-1.0, 1.0, 0.0),
    ];
    quad.normals = vec![Vec3::Z; 4];
    quad.uvs = vec![Vec2::new(0.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 0.0)];
    quad.indices = vec![0, 1, 2, 0, 2, 3];
    let quad = Arc::new(quad);
    let make_scene = |tex: Arc<Texture>| {
        let mut scene = Scene::default();
        scene.environment = Environment::None;
        scene.background = Some(Vec4::ZERO);
        scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
        scene.camera.target = Vec3::ZERO;
        let mut material = Material::default();
        material.color = Vec4::ONE;
        material.texture = Some(tex);
        material.unlit = true;
        scene.objects = vec![Object::Mesh { mesh: Arc::clone(&quad), matrix: Mat4::IDENTITY, material }];
        scene
    };

    let s_default = make_scene(default_nearest);
    let s_off = make_scene(explicit_off);
    let c1 = render(&s_default, 32, 32, 1)?;
    let c4 = render(&s_default, 32, 32, 4)?;
    let c_off = render(&s_off, 32, 32, 1)?;
    assert_eq!(c1.rgba, c4.rgba, "nearest sprite CPU 1 vs 4 workers must match");
    assert_eq!(c1.rgba, c_off.rgba, "nearest sprite default matches mipmaps=false byte for byte");

    if let Some((device, queue, renderer)) = gpu_context() {
        let g_default = renderer.encode_and_submit(&s_default, 32, 32)?.read(&device, &queue)?;
        let g_off = renderer.encode_and_submit(&s_off, 32, 32)?.read(&device, &queue)?;
        assert_eq!(g_default.rgba, g_off.rgba, "nearest sprite GPU default matches mipmaps=false byte for byte");
    }
    Ok(())
}

#[test]
fn json_parses_mipmaps_and_max_anisotropy_and_rejects_invalid_values() -> Result<()> {
    let base = Arc::new(checker_texture(4, 2, Vec2::ONE));
    let mut assets = OneTextureAssets(base);
    let scene_json = |tex_spec: &str| {
        format!(
            r#"{{
                "camera": {{"position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100}},
                "objects": [{{"kind": "mesh", "component": "Mesh", "geometry": "sphere", "args": [1.0], "matrix": [1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1], "material": {{"color": [1, 1, 1], "map": {tex_spec}}}}}]
            }}"#
        )
    };
    let parsed = parse_scene(&scene_json(r#"{"src":"checker","mipmaps":false,"maxAnisotropy":4}"#), &mut assets)?;
    let Object::Mesh { material, .. } = &parsed.objects[0] else {
        panic!("expected mesh object");
    };
    let tex = material.texture.as_ref().expect("texture");
    assert_eq!(tex.mipmaps, Some(false));
    assert!(!tex.use_mipmaps());
    assert_eq!(tex.anisotropy, 4);
    assert_eq!(tex.effective_anisotropy(), 1);

    let fallback = parse_scene(&scene_json(r#"{"src":"checker","anisotropy":2}"#), &mut assets)?;
    let Object::Mesh { material, .. } = &fallback.objects[0] else {
        panic!("expected mesh object");
    };
    let tex = material.texture.as_ref().expect("texture");
    assert_eq!(tex.anisotropy, 2);
    assert_eq!(tex.effective_anisotropy(), 2);

    for bad in [
        r#"{"src":"checker","maxAnisotropy":0}"#,
        r#"{"src":"checker","maxAnisotropy":17}"#,
        r#"{"src":"checker","mipmaps":"yes"}"#,
    ] {
        assert!(parse_scene(&scene_json(bad), &mut assets).is_err(), "expected error for {bad}");
    }
    Ok(())
}
