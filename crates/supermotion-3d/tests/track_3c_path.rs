#[cfg(feature = "gpu")]
mod gpu_path_tests {
    use std::sync::{Arc, OnceLock};

    use glam::{Mat4, Vec2, Vec3, Vec4};
    use supermotion_3d::gpu::{GpuRenderer, PathFallbackReason, create_instance};
    use supermotion_3d::{
        Assets, Blending, EnvMap, Environment, Fog, Light, LightKind, Material, ModelPart, Object, PathTrace, Result,
        Scene, Texture, TextureFilter, TextureWrap, ToneMapping, parse_scene, primitive, render,
    };

    fn compute_device() -> Option<(wgpu::Device, wgpu::Queue)> {
        static SHARED: OnceLock<Option<(wgpu::Device, wgpu::Queue)>> = OnceLock::new();
        SHARED
            .get_or_init(|| {
                let instance = create_instance();
                let found = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()));
                let required = cfg!(target_os = "macos")
                    || std::env::var_os("NSH_REQUIRE_GPU").is_some_and(|value| !value.is_empty());
                assert!(found.is_ok() || !required, "no GPU adapter found: {found:?}");
                let adapter = found.ok()?;
                let features = adapter.features();
                let mut required_features = wgpu::Features::empty();
                let experimental_features = if features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
                    required_features |= wgpu::Features::EXPERIMENTAL_RAY_QUERY;
                    // SAFETY: opting into experimental ray query only when the adapter supports it.
                    unsafe { wgpu::ExperimentalFeatures::enabled() }
                } else {
                    wgpu::ExperimentalFeatures::disabled()
                };
                let descriptor = wgpu::DeviceDescriptor {
                    required_features,
                    required_limits: adapter.limits(),
                    experimental_features,
                    ..Default::default()
                };
                Some(pollster::block_on(adapter.request_device(&descriptor)).expect("compute device"))
            })
            .clone()
    }

    struct NoAssets;

    impl Assets for NoAssets {
        fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
            Err(supermotion_3d::Error::new(format!("unexpected model {src}")))
        }

        fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
            Err(supermotion_3d::Error::new(format!("unexpected texture {src}")))
        }
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a
            .iter()
            .zip(b)
            .map(|(&x, &y)| {
                let d = f64::from(x) - f64::from(y);
                d * d
            })
            .sum::<f64>()
            / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    }

    fn mean_rgba(rgba: &[u8]) -> [usize; 4] {
        [0, 1, 2, 3].map(|channel| {
            rgba.iter().skip(channel).step_by(4).map(|&value| usize::from(value)).sum::<usize>() * 4 / rgba.len()
        })
    }

    fn ssim(a: &[u8], b: &[u8]) -> f64 {
        let n = a.len() as f64;
        let mean_a = a.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
        let mean_b = b.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
        let (mut var_a, mut var_b, mut cov) = (0.0, 0.0, 0.0);
        for (&x, &y) in a.iter().zip(b) {
            let da = f64::from(x) - mean_a;
            let db = f64::from(y) - mean_b;
            var_a += da * da;
            var_b += db * db;
            cov += da * db;
        }
        var_a /= n;
        var_b /= n;
        cov /= n;
        let c1 = (0.01 * 255.0f64).powi(2);
        let c2 = (0.03 * 255.0f64).powi(2);
        ((2.0 * mean_a * mean_b + c1) * (2.0 * cov + c2))
            / ((mean_a * mean_a + mean_b * mean_b + c1) * (var_a + var_b + c2))
    }

    fn checker_srgb_tex() -> Arc<Texture> {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16 {
            for x in 0..16 {
                let even = ((x / 4) + (y / 4)) % 2 == 0;
                if even {
                    rgba.extend_from_slice(&[220, 60, 40, 255]);
                } else {
                    rgba.extend_from_slice(&[40, 150, 230, 255]);
                }
            }
        }
        Arc::new(Texture::from_srgb_rgba8(16, 16, &rgba).expect("base tex").with_sampler(
            TextureWrap::Repeat,
            TextureWrap::Repeat,
            TextureFilter::Linear,
        ))
    }

    fn normal_tex() -> Arc<Texture> {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16 {
            for x in 0..16 {
                let nx = if x < 8 { 168u8 } else { 88u8 };
                let ny = if y < 8 { 168u8 } else { 88u8 };
                rgba.extend_from_slice(&[nx, ny, 240, 255]);
            }
        }
        Arc::new(Texture::from_linear_rgba8(16, 16, &rgba).expect("normal tex"))
    }

    fn roughness_tex() -> Arc<Texture> {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16 {
            for x in 0..16 {
                let rough = if (x + y) % 2 == 0 { 40u8 } else { 220u8 };
                let metal = if x < 8 { 230u8 } else { 20u8 };
                rgba.extend_from_slice(&[255, rough, metal, 255]);
            }
        }
        Arc::new(Texture::from_linear_rgba8(16, 16, &rgba).expect("roughness tex"))
    }

    fn emissive_tex() -> Arc<Texture> {
        let mut rgba = Vec::with_capacity(8 * 8 * 4);
        for y in 0..8 {
            for x in 0..8 {
                let glow = if (2..6).contains(&x) && (2..6).contains(&y) { 240u8 } else { 0u8 };
                rgba.extend_from_slice(&[glow, glow / 2, 10, 255]);
            }
        }
        Arc::new(Texture::from_srgb_rgba8(8, 8, &rgba).expect("emissive tex"))
    }

    fn make_env_map() -> Arc<EnvMap> {
        let (w, h) = (32u32, 16u32);
        let mut texels = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let v = (y as f32 + 0.5) / h as f32;
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let sky = Vec3::new(0.2 + 0.6 * u, 0.35 + 0.5 * (1.0 - v), 0.7 * (1.0 - v) + 0.1);
                texels.push(sky);
            }
        }
        Arc::new(EnvMap::from_texels(w, h, texels).expect("env map"))
    }

    fn path_trace(samples: u32, bounces: u32, seed: u32, denoise: bool) -> PathTrace {
        let mut path = PathTrace::default();
        path.samples = samples;
        path.bounces = bounces;
        path.seed = seed;
        path.denoise = denoise;
        path
    }

    fn gpu_render(
        renderer: &GpuRenderer,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let img = renderer.encode_and_submit(scene, w, h).expect("gpu render");
        let fallback = renderer.take_path_fallback();
        if device.adapter_info().backend == wgpu::Backend::Dx12 {
            assert_eq!(fallback, Some(PathFallbackReason::DirectX12));
        } else {
            assert!(
                matches!(fallback, None | Some(PathFallbackReason::RayQueryFallback)),
                "unexpected fallback to CPU path tracer: {fallback:?}"
            );
        }
        img.read(device, queue).expect("readback").rgba
    }

    #[test]
    fn gpu_path_pbr_textures_match_cpu_reference() {
        let Some((device, queue)) = compute_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");

        let mut pbr_mat = Material::default();
        pbr_mat.texture = Some(checker_srgb_tex());
        pbr_mat.normal_map = Some(normal_tex());
        pbr_mat.normal_scale = 0.9;
        pbr_mat.roughness_map = Some(roughness_tex());
        pbr_mat.metalness_from_roughness = true;
        pbr_mat.metalness = 0.8;
        pbr_mat.roughness = 0.7;
        pbr_mat.emissive = Vec3::new(0.8, 0.6, 0.3);
        pbr_mat.emissive_map = Some(emissive_tex());
        pbr_mat.double_sided = true;

        let mut dir_light = Light::default();
        dir_light.kind = LightKind::Directional;
        dir_light.position = Vec3::new(2.0, 4.0, 3.0);
        dir_light.intensity = 2.8;

        let mut floor_mat = Material::default();
        floor_mat.color = Vec4::new(0.7, 0.7, 0.72, 1.0);
        floor_mat.roughness = 0.8;

        let mut scene = Scene::default();
        scene.environment = Environment::Studio;
        scene.tone_mapping = ToneMapping::Aces;
        scene.background = Some(Vec4::new(0.02, 0.03, 0.05, 1.0));
        scene.path = Some(path_trace(16, 3, 9, false));
        scene.lights = vec![dir_light];
        scene.objects = vec![
            Object::Mesh {
                mesh: Arc::new(primitive("box", &[1.4, 1.4, 1.4]).expect("box")),
                matrix: Mat4::from_rotation_y(0.45),
                material: pbr_mat,
            },
            Object::Mesh {
                mesh: Arc::new(primitive("box", &[6.0, 0.1, 6.0]).expect("floor")),
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.9, 0.0)),
                material: floor_mat,
            },
        ];
        scene.camera.position = Vec3::new(0.0, 1.3, 3.8);
        scene.camera.target = Vec3::ZERO;

        let cpu = render(&scene, 96, 72, 4).expect("cpu");
        let gpu_a = gpu_render(&renderer, &device, &queue, &scene, 96, 72);
        let gpu_b = gpu_render(&renderer, &device, &queue, &scene, 96, 72);
        assert_eq!(gpu_a, gpu_b, "textured GPU path trace must be deterministic");
        let db = psnr(&cpu.rgba, &gpu_a);
        let sim = ssim(&cpu.rgba, &gpu_a);
        let means = [mean_rgba(&cpu.rgba), mean_rgba(&gpu_a)];
        assert!(db >= 40.0, "PBR textured path parity too low: {db:.2} dB, mean RGBA on CPU and GPU {means:?}");
        assert!(sim >= 0.995, "PBR textured path SSIM too low: {sim:.5}");
    }

    #[test]
    fn gpu_path_env_map_and_sky_sun_disc_match_cpu_reference() {
        let Some((device, queue)) = compute_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");

        let mut mirror = Material::default();
        mirror.color = Vec4::ONE;
        mirror.metalness = 1.0;
        mirror.roughness = 0.04;
        mirror.double_sided = true;

        let mut env_scene = Scene::default();
        env_scene.environment = Environment::Studio;
        env_scene.env_map = Some(make_env_map());
        env_scene.background_environment = true;
        env_scene.env_intensity = 1.2;
        env_scene.env_rotation = 0.35;
        env_scene.tone_mapping = ToneMapping::Aces;
        env_scene.path = Some(path_trace(12, 2, 5, false));
        env_scene.objects = vec![Object::Mesh {
            mesh: Arc::new(primitive("sphere", &[0.85]).expect("sphere")),
            matrix: Mat4::IDENTITY,
            material: mirror,
        }];
        env_scene.camera.position = Vec3::new(0.0, 0.2, 3.2);
        env_scene.camera.target = Vec3::ZERO;

        let cpu_env = render(&env_scene, 96, 72, 4).expect("cpu env");
        let gpu_env = gpu_render(&renderer, &device, &queue, &env_scene, 96, 72);
        let db_env = psnr(&cpu_env.rgba, &gpu_env);
        let sim_env = ssim(&cpu_env.rgba, &gpu_env);
        let means = [mean_rgba(&cpu_env.rgba), mean_rgba(&gpu_env)];
        assert!(db_env >= 40.0, "env_map path parity too low: {db_env:.2} dB, mean RGBA on CPU and GPU {means:?}");
        assert!(sim_env >= 0.995, "env_map path SSIM too low: {sim_env:.5}");

        let sky_json = r#"{
            "camera": { "position": [0, 0.2, 3.5], "target": [0, 0.4, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
            "environment": { "sky": { "sunElevation": 18, "sunAzimuth": 180, "turbidity": 2.5 } },
            "background": "environment",
            "toneMapping": "aces",
            "quality": { "mode": "path", "samples": 8, "bounces": 2, "seed": 7, "denoise": false },
            "objects": [{
                "kind": "mesh",
                "geometry": "sphere",
                "args": [0.65],
                "matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,-0.4,0,1],
                "material": { "color": [1, 1, 1, 1], "metalness": 1.0, "roughness": 0.04 }
            }]
        }"#;
        let sky_scene = parse_scene(sky_json, &mut NoAssets).expect("sky scene");
        let cpu_sky = render(&sky_scene, 128, 96, 4).expect("cpu sky");
        let gpu_sky_a = gpu_render(&renderer, &device, &queue, &sky_scene, 128, 96);
        let gpu_sky_b = gpu_render(&renderer, &device, &queue, &sky_scene, 128, 96);
        assert_eq!(gpu_sky_a, gpu_sky_b, "analytic sky sun disc GPU path trace must be deterministic");
        let db_sky = psnr(&cpu_sky.rgba, &gpu_sky_a);
        let sim_sky = ssim(&cpu_sky.rgba, &gpu_sky_a);
        assert!(db_sky >= 40.0, "sky sun disc path parity too low: {db_sky:.2} dB");
        assert!(sim_sky >= 0.995, "sky sun disc path SSIM too low: {sim_sky:.5}");
    }

    #[test]
    fn gpu_path_denoiser_reduces_noise_and_matches_reference() {
        let Some((device, queue)) = compute_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");

        let mut area_light = Light::default();
        area_light.kind = LightKind::RectArea { width: 2.0, height: 1.5 };
        area_light.position = Vec3::new(1.5, 3.0, 2.0);
        area_light.target = Vec3::ZERO;
        area_light.intensity = 3.5;

        let mut floor_mat = Material::default();
        floor_mat.color = Vec4::new(0.75, 0.75, 0.75, 1.0);
        floor_mat.roughness = 0.9;

        let mut sphere_mat = Material::default();
        sphere_mat.color = Vec4::new(0.85, 0.3, 0.2, 1.0);
        sphere_mat.roughness = 0.45;

        let mut base_scene = Scene::default();
        base_scene.environment = Environment::Studio;
        base_scene.tone_mapping = ToneMapping::Aces;
        base_scene.background = Some(Vec4::new(0.03, 0.04, 0.06, 1.0));
        base_scene.path = Some(path_trace(4, 3, 19, true));
        base_scene.lights = vec![area_light];
        base_scene.objects = vec![
            Object::Mesh {
                mesh: Arc::new(primitive("box", &[6.0, 0.1, 6.0]).expect("floor")),
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.6, 0.0)),
                material: floor_mat,
            },
            Object::Mesh {
                mesh: Arc::new(primitive("sphere", &[0.65]).expect("sphere")),
                matrix: Mat4::from_translation(Vec3::new(0.0, 0.1, 0.0)),
                material: sphere_mat,
            },
        ];
        base_scene.camera.position = Vec3::new(0.0, 1.6, 4.0);
        base_scene.camera.target = Vec3::new(0.0, 0.1, 0.0);

        let gpu_denoised_a = gpu_render(&renderer, &device, &queue, &base_scene, 96, 72);
        let gpu_denoised_b = gpu_render(&renderer, &device, &queue, &base_scene, 96, 72);
        assert_eq!(gpu_denoised_a, gpu_denoised_b, "GPU denoiser must be deterministic");

        let cpu_denoised = render(&base_scene, 96, 72, 4).expect("cpu denoised");
        let db = psnr(&cpu_denoised.rgba, &gpu_denoised_a);
        let sim = ssim(&cpu_denoised.rgba, &gpu_denoised_a);
        let means = [mean_rgba(&cpu_denoised.rgba), mean_rgba(&gpu_denoised_a)];
        assert!(db >= 35.0, "denoised GPU/CPU parity too low: {db:.2} dB, mean RGBA on CPU and GPU {means:?}");
        assert!(sim >= 0.985, "denoised GPU/CPU SSIM too low: {sim:.5}");

        let mut noisy_scene = base_scene.clone();
        noisy_scene.path = Some(path_trace(4, 3, 19, false));
        let gpu_noisy = gpu_render(&renderer, &device, &queue, &noisy_scene, 96, 72);

        let mut ref_scene = base_scene;
        ref_scene.path = Some(path_trace(64, 3, 19, false));
        let cpu_ref = render(&ref_scene, 96, 72, 4).expect("cpu 64spp ref");
        assert!(
            psnr(&cpu_ref.rgba, &gpu_denoised_a) > psnr(&cpu_ref.rgba, &gpu_noisy),
            "denoised 4spp should be closer to 64spp reference than noisy 4spp"
        );
    }

    #[test]
    fn gpu_path_supports_fog_lines_and_sprites_deterministically() {
        let Some((device, queue)) = compute_device() else {
            return;
        };
        let renderer = GpuRenderer::new(&device, &queue).expect("renderer");

        let sprite_tex = Arc::new(
            Texture::from_srgb_rgba8(2, 2, &[255, 60, 60, 255, 60, 255, 60, 255, 60, 60, 255, 255, 255, 255, 60, 255])
                .expect("sprite tex")
                .with_sampler(TextureWrap::ClampToEdge, TextureWrap::ClampToEdge, TextureFilter::Nearest),
        );

        let mut dir_light = Light::default();
        dir_light.kind = LightKind::Directional;
        dir_light.position = Vec3::new(2.0, 4.0, 3.0);
        dir_light.intensity = 2.0;

        let mut floor_mat = Material::default();
        floor_mat.color = Vec4::new(0.3, 0.3, 0.35, 1.0);
        floor_mat.roughness = 0.8;

        let mut scene = Scene::default();
        scene.environment = Environment::Studio;
        scene.tone_mapping = ToneMapping::Aces;
        scene.background = Some(Vec4::new(0.05, 0.08, 0.12, 1.0));
        scene.fog = Some(Fog::Exp2 { density: 0.18, color: Vec3::new(0.4, 0.5, 0.65) });
        scene.path = Some(path_trace(16, 2, 3, false));
        scene.lights = vec![dir_light];
        scene.objects = vec![
            Object::Mesh {
                mesh: Arc::new(primitive("box", &[6.0, 0.1, 6.0]).expect("floor")),
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.7, 0.0)),
                material: floor_mat,
            },
            Object::Line {
                points: vec![Vec3::new(-1.2, 0.2, 0.0), Vec3::new(1.2, 0.6, 0.0)],
                width: 0.12,
                color: Vec4::new(1.0, 0.85, 0.2, 1.0),
                matrix: Mat4::IDENTITY,
                closed: false,
                dash_size: 0.0,
                gap_size: 0.0,
                dash_scale: 1.0,
                dash_offset: 0.0,
                colors: Vec::new(),
            },
            Object::Sprite {
                position: Vec3::new(0.0, 0.1, 0.5),
                size: Vec2::new(0.8, 0.8),
                center: Vec2::splat(0.5),
                rotation: 0.0,
                color: Vec4::ONE,
                size_attenuation: true,
                blending: Blending::Normal,
                depth_test: true,
                texture: Some(sprite_tex),
                matrix: Mat4::IDENTITY,
                axis_lock_y: false,
                soft: 0.0,
            },
        ];
        scene.camera.position = Vec3::new(0.0, 0.8, 3.6);
        scene.camera.target = Vec3::new(0.0, 0.0, 0.0);

        // why: the CPU takes over path tracing on DX12, and it traces no fog.
        if device.adapter_info().backend == wgpu::Backend::Dx12 {
            let Err(refused) = renderer.encode_and_submit(&scene, 96, 72) else { panic!("fog is refused") };
            assert!(refused.message().contains("path mode does not draw fog"), "{}", refused.message());
            return;
        }

        let gpu_a = gpu_render(&renderer, &device, &queue, &scene, 96, 72);
        let gpu_b = gpu_render(&renderer, &device, &queue, &scene, 96, 72);
        assert_eq!(gpu_a, gpu_b, "fog+line+sprite GPU path trace must be deterministic");

        let mut no_fog = scene.clone();
        no_fog.fog = None;
        let gpu_no_fog = gpu_render(&renderer, &device, &queue, &no_fog, 96, 72);
        let mean = mean_rgba(&gpu_a);
        // why: GitHub's Windows runner goes silent on the 250 KB line assert_ne prints for two equal pictures.
        assert!(gpu_a != gpu_no_fog, "volumetric fog must affect GPU path traced output, mean RGBA {mean:?}");

        let mut raster_scene = scene;
        raster_scene.path = None;
        let cpu_raster = render(&raster_scene, 96, 72, 4).expect("cpu raster");
        let sim = ssim(&cpu_raster.rgba, &gpu_a);
        assert!(sim >= 0.90, "fog+line+sprite GPU path vs raster SSIM too low: {sim:.5}");

        let mut seed_changed = no_fog.clone();
        seed_changed.path = Some(path_trace(16, 2, 4, false));
        let other_seed = gpu_render(&renderer, &device, &queue, &seed_changed, 96, 72);
        assert!(gpu_no_fog != other_seed, "the seed must affect GPU path traced output");
    }
}
