#![cfg(feature = "gpu")]

#[path = "support/graphics_card.rs"]
mod graphics_card;

use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use graphics_card::device;
use supermotion_3d::gpu::GpuRenderer;
use supermotion_3d::{
    AlphaMode, Blending, Bloom, Environment, Fog, Image, Instance, Light, LightKind, MAX_SHADER_BYTES, Material,
    Object, Result, Scene, ShaderMaterial, ShaderUniformKind, Texture, ToneMapping, primitive, render,
};

fn base_scene() -> Scene {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.0, 4.0);
    scene.camera.target = Vec3::ZERO;
    scene.camera.fov_y_degrees = 45.0;
    scene
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2], image.rgba[i + 3]]
}

fn mat_with(shader: ShaderMaterial) -> Material {
    let mut m = Material::default();
    m.shader = Some(Box::new(shader));
    m
}

fn unlit_mat(color: Vec4) -> Material {
    let mut m = Material::default();
    m.color = color;
    m.unlit = true;
    m
}

fn named_shader(wgsl: &str, time: f32, layout: Vec<(&str, ShaderUniformKind)>, values: &[Vec4]) -> ShaderMaterial {
    let mut shader = ShaderMaterial::new(wgsl);
    shader.time = time;
    shader.uniform_layout = layout.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    for (i, val) in values.iter().enumerate() {
        shader.uniforms[i] = *val;
    }
    shader
}

#[test]
fn animated_uniforms_change_output_without_recompiling_pipeline() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let wgsl = r#"
fn shade_custom(input: CustomInput) -> vec4f {
    let wave = 0.5 + 0.5 * sin(input.uv.x * params.u.freq + input.time * params.u.speed);
    return vec4f(params.u.tint.xyz * wave, 1.0);
}
"#;
    let layout = vec![
        ("freq", ShaderUniformKind::Float),
        ("speed", ShaderUniformKind::Float),
        ("tint", ShaderUniformKind::Vec4),
    ];
    let frame_at = |t: f32, tint: Vec4| -> Result<Image> {
        let mut scene = base_scene();
        let shader = named_shader(
            wgsl,
            t,
            layout.clone(),
            &[Vec4::new(12.0, 0.0, 0.0, 0.0), Vec4::new(3.0, 0.0, 0.0, 0.0), tint],
        );
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.5, 2.5])?),
            matrix: Mat4::IDENTITY,
            material: mat_with(shader),
        });
        renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)
    };
    let a = frame_at(0.0, Vec4::new(0.2, 0.8, 1.0, 1.0))?;
    assert_eq!(renderer.custom_pipeline_stats(), (1, 1));
    let b = frame_at(1.0, Vec4::new(0.2, 0.8, 1.0, 1.0))?;
    let c = frame_at(1.0, Vec4::new(1.0, 0.3, 0.1, 1.0))?;
    assert_eq!(renderer.custom_pipeline_stats(), (1, 1), "animated uniforms reuse compiled pipeline");
    assert_ne!(a.rgba, b.rgba, "time uniform animates output");
    assert_ne!(b.rgba, c.rgba, "color uniform animates output");
    Ok(())
}

#[test]
fn depth_occlusion_clip_plane_fog_bloom_and_additive_blending() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let solid_wgsl = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(params.u[0].xyz, params.u[0].w); }";

    let mut depth_scene = base_scene();
    let mut ambient = Light::default();
    ambient.kind = LightKind::Ambient;
    ambient.intensity = 1.0;
    depth_scene.lights.push(ambient);
    let mut shader = ShaderMaterial::new(solid_wgsl);
    shader.uniforms[0] = Vec4::new(0.0, 1.0, 0.0, 1.0);
    depth_scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.0, 2.0])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5)),
            material: mat_with(shader),
        },
        Object::Mesh {
            mesh: Arc::new(primitive("box", &[0.8, 0.8, 0.4])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5)),
            material: unlit_mat(Vec4::new(1.0, 0.0, 0.0, 1.0)),
        },
    ];
    let depth_img = renderer.encode_and_submit(&depth_scene, 64, 64)?.read(&device, &queue)?;
    let center = pixel(&depth_img, 32, 32);
    let side = pixel(&depth_img, 18, 32);
    assert!(center[0] > 200 && center[1] < 20, "nearer PBR box occludes shader plane: {center:?}");
    assert!(side[1] > 200 && side[0] < 20, "shader plane visible beside box: {side:?}");

    let mut clip_scene = base_scene();
    let mut clip_shader = ShaderMaterial::new(solid_wgsl);
    clip_shader.uniforms[0] = Vec4::new(0.0, 1.0, 1.0, 1.0);
    let mut clip_mat = mat_with(clip_shader);
    clip_mat.clip_plane = Some(Vec4::new(1.0, 0.0, 0.0, 0.0));
    clip_scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[2.4, 2.4])?),
        matrix: Mat4::IDENTITY,
        material: clip_mat,
    });
    let clip_img = renderer.encode_and_submit(&clip_scene, 64, 64)?.read(&device, &queue)?;
    assert!(pixel(&clip_img, 16, 32)[1] < 10, "left half discarded by clipPlane");
    assert!(pixel(&clip_img, 48, 32)[1] > 200, "right half kept by clipPlane");

    let mut fog_scene = base_scene();
    fog_scene.fog = Some(Fog::Linear { near: 2.0, far: 6.0, color: Vec3::new(1.0, 1.0, 1.0) });
    let mut fog_shader = ShaderMaterial::new(solid_wgsl);
    fog_shader.uniforms[0] = Vec4::new(0.0, 0.0, 0.0, 1.0);
    fog_scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[3.0, 3.0])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(fog_shader),
    });
    let fog_img = renderer.encode_and_submit(&fog_scene, 64, 64)?.read(&device, &queue)?;
    let fogged = pixel(&fog_img, 32, 32);
    assert!(fogged[0] > 100 && fogged[1] > 100 && fogged[2] > 100, "fog blends shader plane: {fogged:?}");

    let mut bloom_scene = base_scene();
    let mut bloom = Bloom::default();
    bloom.threshold = 1.0;
    bloom.intensity = 0.8;
    bloom.radius = 0.08;
    bloom_scene.bloom = Some(bloom);
    let mut bright_shader = ShaderMaterial::new(solid_wgsl);
    bright_shader.uniforms[0] = Vec4::new(4.0, 0.0, 0.0, 1.0);
    bloom_scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[0.6, 0.6])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(bright_shader),
    });
    let bloom_img = renderer.encode_and_submit(&bloom_scene, 96, 96)?.read(&device, &queue)?;
    let halo = pixel(&bloom_img, 62, 48);
    assert!(halo[0] > 10, "HDR shader output blooms onto nearby dark pixels: {halo:?}");

    let mut add_scene = base_scene();
    let mut add_shader = ShaderMaterial::new(solid_wgsl);
    add_shader.uniforms[0] = Vec4::new(0.0, 0.6, 0.0, 1.0);
    let mut add_mat = mat_with(add_shader);
    add_mat.blending = Blending::Additive;
    add_scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.5, 2.5])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5)),
            material: unlit_mat(Vec4::new(0.5, 0.0, 0.0, 1.0)),
        },
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[1.5, 1.5])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.2)),
            material: add_mat,
        },
    ];
    let add_img = renderer.encode_and_submit(&add_scene, 64, 64)?.read(&device, &queue)?;
    let summed = pixel(&add_img, 32, 32);
    assert!(summed[0] > 100 && summed[1] > 120, "additive shader sums RGB over background mesh: {summed:?}");
    Ok(())
}

#[test]
fn transparent_discard_double_sided_sample_map_and_instancing() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let tex = Arc::new(Texture::from_srgb_rgba8(2, 1, &[255, 0, 0, 255, 0, 0, 255, 255])?);
    let wgsl = r#"
fn shade_custom(input: CustomInput) -> vec4f {
    if input.uv.y < 0.25 {
        discard;
    }
    let m = sample_map(input.uv);
    return vec4f(m.xyz * input.color.xyz, 0.5);
}
"#;
    let mut shader = ShaderMaterial::new(wgsl);
    shader.transparent = true;
    let mut overlay = mat_with(shader);
    overlay.double_sided = true;
    overlay.texture = Some(tex);
    let mut scene = base_scene();
    scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.5, 2.5])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5)),
            material: unlit_mat(Vec4::new(0.0, 1.0, 0.0, 1.0)),
        },
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.0, 2.0])?),
            matrix: Mat4::from_rotation_y(std::f32::consts::PI),
            material: overlay,
        },
    ];
    let img = renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)?;
    let top_mid = pixel(&img, 32, 24);
    let discarded = pixel(&img, 32, 46);
    assert!(top_mid[0] > 20 || top_mid[2] > 20, "double-sided transparent shader samples map: {top_mid:?}");
    assert!(top_mid[1] > 80, "background shows through alpha 0.5: {top_mid:?}");
    assert!(
        discarded[1] > 220 && discarded[0] < 10 && discarded[2] < 10,
        "discarded region shows green: {discarded:?}"
    );

    let inst_wgsl = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(input.color.xyz, 1.0); }";
    let mut inst_scene = base_scene();
    inst_scene.objects.push(Object::InstancedMesh {
        mesh: Arc::new(primitive("box", &[0.5, 0.5, 0.5])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(ShaderMaterial::new(inst_wgsl)),
        instances: vec![
            Instance {
                matrix: Mat4::from_translation(Vec3::new(-0.9, 0.0, 0.0)),
                color: Vec4::new(1.0, 0.0, 0.0, 1.0),
                attrs: Vec4::ZERO,
            },
            Instance {
                matrix: Mat4::from_translation(Vec3::new(0.9, 0.0, 0.0)),
                color: Vec4::new(0.0, 0.0, 1.0, 1.0),
                attrs: Vec4::ZERO,
            },
        ],
    });
    let inst_img = renderer.encode_and_submit(&inst_scene, 64, 64)?.read(&device, &queue)?;
    assert!(pixel(&inst_img, 14, 32)[0] > 200, "left instance is red");
    assert!(pixel(&inst_img, 50, 32)[2] > 200, "right instance is blue");

    let mut refl_scene = base_scene();
    refl_scene.camera.position = Vec3::new(0.0, 1.4, 4.5);
    refl_scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("box", &[0.8, 0.8, 0.8])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.9, 0.0)),
            material: mat_with(ShaderMaterial::new(
                "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0, 0.1, 0.8, 1.0); }",
            )),
        },
        Object::Reflector {
            width: 8.0,
            depth: 8.0,
            matrix: Mat4::IDENTITY,
            color: Vec3::ONE,
            reflectivity: 1.0,
            fresnel: 0.0,
            roughness: 0.0,
        },
    ];
    let refl_img = renderer.encode_and_submit(&refl_scene, 64, 64)?.read(&device, &queue)?;
    let reflected_px = pixel(&refl_img, 32, 46);
    assert!(reflected_px[0] > 180 && reflected_px[2] > 140, "reflector mirrors custom shader mesh: {reflected_px:?}");

    struct NoAssets;
    impl supermotion_3d::Assets for NoAssets {
        fn texture(&mut self, _: &str) -> Result<Arc<Texture>> {
            Err(supermotion_3d::Error::new("none"))
        }
        fn model(&mut self, _: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
            Err(supermotion_3d::Error::new("none"))
        }
    }
    let json = r#"{
        "camera":{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},
        "objects":[{"kind":"mesh","geometry":"plane","args":[1,1],"material":{"shader":{
            "wgsl":"fn shade_custom(input: CustomInput) -> vec4f { return vec4f(params.u.tint.xyz, 1.0); }",
            "time":0.5,
            "transparent":true,
            "uniforms":{"tint":{"color":[0.2,0.8,1.0,1.0]},"freq":12,"pair":[1,2],"dir":[0,1,0]}
        }}}]
    }"#;
    let parsed = supermotion_3d::parse_scene(json, &mut NoAssets)?;
    let Object::Mesh { material, .. } = &parsed.objects[0] else { panic!("expected mesh") };
    let parsed_shader = material.shader.as_ref().expect("parsed shader");
    assert_eq!(parsed_shader.time, 0.5);
    assert!(parsed_shader.transparent);
    assert_eq!(parsed_shader.uniform_layout.len(), 4);
    Ok(())
}

#[test]
fn invalid_shaders_fail_cleanly_without_poisoning_device() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let bad_sources = [
        "",
        "fn helper() -> f32 { return 1.0; }",
        "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0, 0.0, ); }",
        "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0, 0.0, 0.0); }",
        "@group(3) @binding(0) var<uniform> bad: vec4f; fn shade_custom(input: CustomInput) -> vec4f { return bad; }",
        "@vertex fn extra() -> @builtin(position) vec4f { return vec4f(0.0); } fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }",
        "enable f16; fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }",
    ];
    for source in bad_sources {
        let mut scene = base_scene();
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[1.0, 1.0])?),
            matrix: Mat4::IDENTITY,
            material: mat_with(ShaderMaterial::new(source)),
        });
        let err = renderer.encode_and_submit(&scene, 32, 32).expect_err("bad shader must fail");
        let msg = err.message().to_ascii_lowercase();
        assert!(msg.contains("shader"), "error must name shader: {err}");
    }

    let mut oversize = ShaderMaterial::new(format!(
        "fn shade_custom(input: CustomInput) -> vec4f {{ /* {} */ return vec4f(1.0); }}",
        "x".repeat(MAX_SHADER_BYTES + 1)
    ));
    assert!(oversize.check().expect_err("oversize shader").message().contains("shader"));
    oversize.wgsl = Arc::from("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }");
    oversize.time = f32::NAN;
    assert!(oversize.check().expect_err("NaN time").message().contains("shader"));
    oversize.time = 0.0;
    oversize.uniform_layout = vec![("fn".to_owned(), ShaderUniformKind::Float)];
    assert!(oversize.check().expect_err("reserved uniform name").message().contains("shader"));

    let mut ok_scene = base_scene();
    ok_scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[2.0, 2.0])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(ShaderMaterial::new(
            "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(0.1, 0.9, 0.2, 1.0); }",
        )),
    });
    let img = renderer.encode_and_submit(&ok_scene, 32, 32)?.read(&device, &queue)?;
    assert!(pixel(&img, 16, 16)[1] > 200, "device remains healthy after failed shader compiles");
    Ok(())
}

#[test]
fn custom_pipeline_cache_is_bounded() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    for i in 0..70u32 {
        let mut scene = base_scene();
        let wgsl = format!(
            "fn shade_custom(input: CustomInput) -> vec4f {{ return vec4f({:.4}, 0.2, 0.4, 1.0); }}",
            i as f32 / 70.0
        );
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[1.0, 1.0])?),
            matrix: Mat4::IDENTITY,
            material: mat_with(ShaderMaterial::new(wgsl)),
        });
        let _ = renderer.encode_and_submit(&scene, 16, 16)?;
    }
    let (cached, compiles) = renderer.custom_pipeline_stats();
    assert_eq!(cached, 64, "custom pipeline cache stays capped at 64");
    assert_eq!(compiles, 70);
    Ok(())
}

#[test]
fn cpu_renderer_rejects_shader_material_with_actionable_error() -> Result<()> {
    let mut scene = base_scene();
    scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[1.0, 1.0])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(ShaderMaterial::new("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }")),
    });
    let err = render(&scene, 32, 32, 1).expect_err("CPU renderer cannot execute WGSL");
    let msg = err.message();
    assert!(msg.contains("shader") && msg.contains("--renderer gpu"), "unexpected error: {msg}");
    Ok(())
}

#[test]
fn gpu_shader_material_is_deterministic_across_threads() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = Arc::new(GpuRenderer::new(&device, &queue)?);
    let wgsl = r#"
fn shade_custom(input: CustomInput) -> vec4f {
    let stripe = 0.5 + 0.5 * sin(input.uv.y * 18.0 + input.time * 4.0);
    let rim = pow(1.0 - clamp(dot(input.normal, input.view_dir), 0.0, 1.0), 2.0);
    return vec4f(mix(vec3f(0.1, 0.4, 0.9), vec3f(0.2, 1.0, 0.8), stripe) + vec3f(rim * 0.5), 1.0);
}
"#;
    let mut shader = ShaderMaterial::new(wgsl);
    shader.time = 1.25;
    let mut scene = base_scene();
    scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("sphere", &[0.9])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(shader),
    });
    let scene = Arc::new(scene);
    let one = blake3::hash(&renderer.encode_and_submit(&scene, 96, 96)?.read(&device, &queue)?.rgba);
    let hashes: Vec<blake3::Hash> = std::thread::scope(|scope| {
        (0..4)
            .map(|_| {
                let (renderer, scene, device, queue) = (renderer.clone(), scene.clone(), &device, &queue);
                scope.spawn(move || {
                    blake3::hash(
                        &renderer
                            .encode_and_submit(&scene, 96, 96)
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
    assert!(hashes.iter().all(|h| *h == one), "GPU shader material 1T == 4T");
    Ok(())
}

fn lit_floor_under_a_box(material: Material) -> Result<Scene> {
    let mut scene = base_scene();
    scene.shadows = true;
    scene.camera.position = Vec3::new(0.0, 4.0, 4.0);
    let mut sun = Light::default();
    sun.kind = LightKind::Directional;
    sun.position = Vec3::new(0.0, 6.0, 0.0);
    sun.intensity = 2.0;
    sun.cast_shadow = true;
    let mut fill = Light::default();
    fill.kind = LightKind::Ambient;
    fill.intensity = 0.2;
    scene.lights = vec![sun, fill];
    scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[6.0, 6.0])?),
            matrix: Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            material,
        },
        Object::Mesh {
            mesh: Arc::new(primitive("box", &[1.0, 0.2, 1.0])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            material: Material::default(),
        },
    ];
    Ok(scene)
}

fn surface_of(body: &str) -> Material {
    mat_with(ShaderMaterial::surface(format!(
        "fn surface(input: CustomInput, s: Surface) -> Surface {{ var out = s; {body} return out; }}"
    )))
}

#[test]
fn a_surface_hook_changes_the_albedo_and_stays_lit_and_shadowed() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let scene = lit_floor_under_a_box(surface_of("out.albedo = vec3f(1.0, 0.0, 0.0);"))?;
    let image = renderer.encode_and_submit(&scene, 96, 96)?.read(&device, &queue)?;
    let shadowed = pixel(&image, 48, 52);
    let lit = pixel(&image, 16, 52);
    assert!(lit[0] > 80 && lit[1] < 40, "the lit floor is red: {lit:?}");
    assert!(shadowed[0] + 40 < lit[0], "the box still shadows the floor: {shadowed:?} against {lit:?}");
    Ok(())
}

#[test]
fn an_identity_surface_hook_draws_the_plain_material() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let mut plain = Material::default();
    plain.color = Vec4::new(0.7, 0.4, 0.2, 1.0);
    plain.roughness = 0.35;
    plain.metalness = 0.3;
    let mut hooked = plain.clone();
    hooked.shader = surface_of("").shader;
    let draw = |material: Material| -> Result<Image> {
        let mut scene = lit_floor_under_a_box(material)?;
        scene.environment = Environment::Studio;
        renderer.encode_and_submit(&scene, 96, 96)?.read(&device, &queue)
    };
    let (a, b) = (draw(plain)?, draw(hooked)?);
    let most = a.rgba.iter().zip(&b.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(most <= 1, "an identity hook changes a channel by {most}");
    Ok(())
}

#[test]
fn a_surface_hook_alpha_cuts_holes_and_its_uniforms_and_time_arrive() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let mut shader = ShaderMaterial::surface(
        "fn surface(input: CustomInput, s: Surface) -> Surface {
            var out = s;
            out.emissive = params.u.tint.xyz * input.time;
            out.albedo = vec3f(0.0);
            if input.uv.x < 0.5 { out.alpha = 0.0; }
            return out;
        }",
    );
    shader.time = 1.0;
    shader.uniform_layout = vec![("tint".to_owned(), ShaderUniformKind::Vec4)];
    shader.uniforms[0] = Vec4::new(0.0, 1.0, 0.0, 1.0);
    let mut scene = base_scene();
    scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[2.0, 2.0])?),
        matrix: Mat4::IDENTITY,
        material: mat_with(shader),
    });
    let image = renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)?;
    assert_eq!(pixel(&image, 22, 32), [0, 0, 0, 255], "the left half is cut away");
    assert!(pixel(&image, 42, 32)[1] > 200, "the right half glows green: {:?}", pixel(&image, 42, 32));
    Ok(())
}

#[test]
fn a_surface_hook_fails_cleanly_on_the_cpu_and_beside_things_it_cannot_follow() -> Result<()> {
    let mut scene = base_scene();
    scene.objects.push(Object::Mesh {
        mesh: Arc::new(primitive("plane", &[2.0, 2.0])?),
        matrix: Mat4::IDENTITY,
        material: surface_of(""),
    });
    let error = render(&scene, 32, 32, 1).expect_err("the CPU cannot run WGSL").to_string();
    assert!(error.contains("surfaceMaterial requires the GPU renderer (--renderer gpu)"), "{error}");
    for (change, name) in [
        ((|m: &mut Material| m.unlit = true) as fn(&mut Material), "unlit"),
        (|m| m.wireframe = true, "wireframe"),
        (|m| m.transmission = 0.5, "transmission"),
        (|m| m.shadow_catcher = Some(0.5), "shadowCatcher"),
    ] {
        let mut material = surface_of("");
        change(&mut material);
        let error = material.check().expect_err(name).to_string();
        assert!(error.contains(&format!("surfaceMaterial cannot be combined with {name}")), "{error}");
    }
    let error = mat_with(ShaderMaterial::surface("fn other() {}")).check().expect_err("no surface").to_string();
    assert!(error.contains("fn surface(input: CustomInput, s: Surface) -> Surface"), "{error}");
    Ok(())
}

#[test]
fn a_surface_hook_follows_instances_and_reflections() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let draw = |material: Material| -> Result<Image> {
        let mut scene = base_scene();
        scene.environment = Environment::Studio;
        scene.camera.position = Vec3::new(0.0, 2.0, 4.0);
        scene.objects = vec![
            Object::InstancedMesh {
                mesh: Arc::new(primitive("sphere", &[0.4])?),
                matrix: Mat4::IDENTITY,
                material,
                instances: [-0.8, 0.8]
                    .map(|x| Instance {
                        matrix: Mat4::from_translation(Vec3::new(x, 0.3, 0.0)),
                        color: Vec4::ONE,
                        attrs: Vec4::ZERO,
                    })
                    .into(),
            },
            Object::Reflector {
                width: 5.0,
                depth: 5.0,
                matrix: Mat4::from_translation(Vec3::new(0.0, -0.3, 0.0)),
                color: Vec3::ONE,
                reflectivity: 0.8,
                fresnel: 0.0,
                roughness: 0.0,
            },
        ];
        renderer.encode_and_submit(&scene, 96, 96)?.read(&device, &queue)
    };
    let plain = draw(Material::default())?;
    let hooked = draw(surface_of(""))?;
    let red = draw(surface_of("out.albedo = vec3f(1.0, 0.0, 0.0);"))?;
    let most = plain.rgba.iter().zip(&hooked.rgba).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(most <= 1, "an identity hook changes a channel by {most}");
    let reddened = red
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(plain.rgba.as_chunks::<4>().0)
        .skip(96 * 60)
        .filter(|(a, b)| a != b)
        .count();
    assert!(reddened > 100, "the reflections are hooked too: {reddened} pixels");
    Ok(())
}

struct StubAssets {
    last_canvas: Option<(String, u32, u32, bool)>,
}

impl supermotion_3d::Assets for StubAssets {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<supermotion_3d::ModelPart>>> {
        Err(supermotion_3d::Error::new("unused"))
    }
    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Texture::from_linear_rgba8(1, 1, &[255, 255, 255, 255]).map(Arc::new)
    }
    fn canvas_texture(&mut self, name: &str, width: u32, height: u32, linear: bool) -> Result<Arc<Texture>> {
        self.last_canvas = Some((name.to_owned(), width, height, linear));
        if linear {
            Texture::from_linear_rgba8(width, height, &vec![128; (width * height * 4) as usize]).map(Arc::new)
        } else {
            Texture::from_srgb_rgba8(width, height, &vec![128; (width * height * 4) as usize]).map(Arc::new)
        }
    }
}

#[test]
fn canvas_texture_parses_with_linear_default_and_color_override() -> Result<()> {
    let mut assets = StubAssets { last_canvas: None };
    let json = r#"{
        "camera": { "position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
        "objects": [{
            "kind": "mesh",
            "geometry": "plane",
            "args": [2, 2],
            "material": {
                "shader": {
                    "wgsl": "fn shade_custom(input: CustomInput) -> vec4f { return sample_data(input.uv); }",
                    "maps": {
                        "data": { "canvas": "sim", "width": 4, "height": 4 }
                    }
                }
            }
        }]
    }"#;
    let scene = supermotion_3d::parse_scene(json, &mut assets)?;
    assert_eq!(assets.last_canvas, Some(("sim".to_owned(), 4, 4, true)));
    let Object::Mesh { material, .. } = &scene.objects[0] else { panic!("expected mesh") };
    assert!(material.shader.as_ref().unwrap().maps[0].1.linear);

    let json_color = r#"{
        "camera": { "position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
        "objects": [{
            "kind": "mesh",
            "geometry": "plane",
            "args": [2, 2],
            "material": {
                "shader": {
                    "wgsl": "fn shade_custom(input: CustomInput) -> vec4f { return sample_albedo2(input.uv); }",
                    "maps": {
                        "albedo2": { "canvas": "paint", "width": 4, "height": 4, "color": true }
                    }
                }
            }
        }]
    }"#;
    let scene_color = supermotion_3d::parse_scene(json_color, &mut assets)?;
    assert_eq!(assets.last_canvas, Some(("paint".to_owned(), 4, 4, false)));
    let Object::Mesh { material, .. } = &scene_color.objects[0] else { panic!("expected mesh") };
    assert!(!material.shader.as_ref().unwrap().maps[0].1.linear);
    Ok(())
}

#[test]
fn multi_map_sampling_load_and_pipeline_reuse() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let tex_r = Arc::new(Texture::from_linear_rgba8(1, 1, &[255, 0, 0, 255])?);
    let tex_g = Arc::new(Texture::from_linear_rgba8(1, 1, &[0, 255, 0, 255])?);
    let tex_b = Arc::new(Texture::from_linear_rgba8(1, 1, &[0, 0, 255, 255])?);
    let tex_w = Arc::new(Texture::from_linear_rgba8(2, 1, &[255, 255, 0, 255, 0, 255, 255, 255])?);
    let wgsl = r#"
fn shade_custom(input: CustomInput) -> vec4f {
    if input.uv.x < 0.5 && input.uv.y < 0.5 { return vec4f(sample_a(input.uv).xyz, 1.0); }
    if input.uv.x >= 0.5 && input.uv.y < 0.5 { return vec4f(sample_b(input.uv).xyz, 1.0); }
    if input.uv.x < 0.5 && input.uv.y >= 0.5 { return vec4f(sample_c(input.uv).xyz, 1.0); }
    let cell = select(vec2i(0, 0), vec2i(1, 0), input.uv.x >= 0.75);
    return vec4f(load_d(cell).xyz, 1.0);
}
"#;
    let render_with = |a: Arc<Texture>| -> Result<Image> {
        let mut scene = base_scene();
        let mut shader = ShaderMaterial::new(wgsl);
        shader.maps = vec![
            ("a".to_owned(), a),
            ("b".to_owned(), tex_g.clone()),
            ("c".to_owned(), tex_b.clone()),
            ("d".to_owned(), tex_w.clone()),
        ];
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[3.0, 3.0])?),
            matrix: Mat4::IDENTITY,
            material: mat_with(shader),
        });
        renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)
    };
    let img1 = render_with(tex_r)?;
    let (compiles1, _) = renderer.custom_pipeline_stats();
    let img2 = render_with(tex_g.clone())?;
    let (compiles2, _) = renderer.custom_pipeline_stats();
    assert_eq!(compiles1, compiles2, "swapping map textures reuses compiled pipeline");
    assert!(pixel(&img1, 16, 48)[0] > 200 && pixel(&img1, 16, 48)[1] < 20);
    assert!(pixel(&img2, 16, 48)[1] > 200 && pixel(&img2, 16, 48)[0] < 20);
    assert!(pixel(&img1, 48, 48)[1] > 200);
    assert!(pixel(&img1, 16, 16)[2] > 200);
    assert!(pixel(&img1, 40, 16)[0] > 200 && pixel(&img1, 40, 16)[1] > 200 && pixel(&img1, 40, 16)[2] < 20);
    assert!(pixel(&img1, 56, 16)[1] > 200 && pixel(&img1, 56, 16)[2] > 200 && pixel(&img1, 56, 16)[0] < 20);

    let mut bad_vs = ShaderMaterial::new("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }");
    bad_vs.maps.push(("data".to_owned(), tex_g));
    bad_vs.vertex_wgsl = Some(Arc::from(
        "fn displace_vertex(input: VertexInput) -> VertexOutput { let _x = sample_data(input.uv); return VertexOutput(input.position, input.normal); }",
    ));
    let err = bad_vs.check().expect_err("vertex shader cannot sample maps");
    assert!(err.message().contains("sample_data"), "unexpected error: {}", err.message());
    Ok(())
}

#[test]
fn multiply_blending_renders_darker_on_cpu_and_gpu_and_refused_by_path() -> Result<()> {
    let mut scene = base_scene();
    let mut bg = unlit_mat(Vec4::new(0.8, 0.8, 0.8, 1.0));
    bg.double_sided = true;
    let mut mul = unlit_mat(Vec4::new(0.5, 0.25, 1.0, 1.0));
    mul.blending = Blending::Multiply;
    mul.double_sided = true;
    scene.objects = vec![
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[3.0, 3.0])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, -0.5)),
            material: bg,
        },
        Object::Mesh {
            mesh: Arc::new(primitive("plane", &[1.5, 1.5])?),
            matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.2)),
            material: mul,
        },
    ];
    let cpu = render(&scene, 64, 64, 1)?;
    let cpu_mid = pixel(&cpu, 32, 32);
    let cpu_bg = pixel(&cpu, 8, 8);
    assert!(cpu_mid[0] < cpu_bg[0] && cpu_mid[1] < cpu_mid[0], "CPU multiply darkens: {cpu_mid:?} vs {cpu_bg:?}");

    if let Some((device, queue)) = device() {
        let renderer = GpuRenderer::new(&device, &queue)?;
        let gpu = renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)?;
        let gpu_mid = pixel(&gpu, 32, 32);
        let gpu_bg = pixel(&gpu, 8, 8);
        assert!(gpu_mid[0] < gpu_bg[0] && gpu_mid[1] < gpu_mid[0], "GPU multiply darkens: {gpu_mid:?} vs {gpu_bg:?}");
    }

    let mut path_scene = scene;
    path_scene.path = Some(supermotion_3d::PathTrace::default());
    let err = render(&path_scene, 16, 16, 1).expect_err("path mode rejects multiply blending");
    assert!(err.message().contains("multiply blending"), "unexpected error: {}", err.message());
    Ok(())
}

#[test]
fn points_custom_shader_and_attributes_work_on_gpu_and_error_on_cpu() -> Result<()> {
    let wgsl = r#"
fn shade_point(input: PointInput) -> vec4f {
    let d = length(input.local);
    if d > 1.0 { return vec4f(0.0); }
    return vec4f(input.heat, 1.0 - input.heat, 0.2, 1.0);
}
"#;
    let shader = ShaderMaterial::new(wgsl);
    let mut scene = base_scene();
    scene.objects.push(Object::Points {
        positions: vec![Vec3::new(-0.8, 0.0, 0.0), Vec3::new(0.8, 0.0, 0.0)],
        tails: Vec::new(),
        colors: Vec::new(),
        sizes: Vec::new(),
        size: 0.9,
        color: Vec4::ONE,
        size_attenuation: true,
        blending: Blending::Normal,
        texture: None,
        matrix: Mat4::IDENTITY,
        shader: Some(Box::new(shader)),
        attributes: vec![("heat".to_owned(), vec![1.0, 0.0])],
        soft: 0.0,
    });
    let cpu_err = render(&scene, 64, 64, 1).expect_err("points shader requires GPU");
    assert!(cpu_err.message().contains("GPU"), "unexpected CPU error: {}", cpu_err.message());

    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let img = renderer.encode_and_submit(&scene, 96, 64)?.read(&device, &queue)?;
    let left = pixel(&img, 32, 32);
    let right = pixel(&img, 64, 32);
    assert!(left[0] > left[1] && right[1] > right[0], "point attribute heat drives color: {left:?} vs {right:?}");

    let mut bad_assets = StubAssets { last_canvas: None };
    let bad_json = r#"{
        "camera": { "position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
        "objects": [{
            "kind": "points",
            "positions": [[0, 0, 0], [1, 0, 0]],
            "attributes": { "heat": [1.0] }
        }]
    }"#;
    let err = supermotion_3d::parse_scene(bad_json, &mut bad_assets).expect_err("mismatched attribute length fails");
    assert!(err.message().contains("Points3D"), "unexpected error: {}", err.message());
    Ok(())
}

#[test]
fn a_custom_shader_is_cut_by_the_planes_of_the_scene() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let wgsl = "fn shade_custom(input: CustomInput) -> vec4f { return vec4f(0.0, 1.0, 0.0, 1.0); }";
    for count in [0, 1, 128] {
        let mut scene = base_scene();
        let mut lamp = Light::default();
        lamp.kind = LightKind::Point;
        lamp.position = Vec3::splat(-9.0);
        scene.lights = vec![lamp; count];
        scene.clip_planes = vec![Vec4::new(1.0, 0.0, 0.0, 0.0), Vec4::new(0.0, 1.0, 0.0, 0.0)];
        scene.objects.push(Object::Mesh {
            mesh: Arc::new(primitive("plane", &[2.5, 2.5])?),
            matrix: Mat4::IDENTITY,
            material: mat_with(ShaderMaterial::new(wgsl)),
        });
        let image = renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)?;
        let kept = [(16, 16), (48, 16), (16, 48), (48, 48)].map(|(x, y)| pixel(&image, x, y)[1] > 200);
        assert_eq!(kept, [false, true, false, false], "{count} lights");
    }
    Ok(())
}

#[test]
fn render_order_outranks_distance_between_custom_shaders() -> Result<()> {
    let Some((device, queue)) = device() else {
        return Ok(());
    };
    let renderer = GpuRenderer::new(&device, &queue)?;
    let wgsl = "fn shade_custom(input: CustomInput) -> vec4f { return params.u[0]; }";
    let sheet = |z: f32, color: Vec4, order: i32| -> Result<Object> {
        let mut material = mat_with(named_shader(wgsl, 0.0, vec![], &[color]));
        material.alpha_mode = AlphaMode::Blend;
        material.set_render_order(order);
        let mesh = Arc::new(primitive("plane", &[2.0, 2.0])?);
        Ok(Object::Mesh { mesh, matrix: Mat4::from_translation(Vec3::new(0.0, 0.0, z)), material })
    };
    for (far_order, near_on_top) in [(0, true), (1, false)] {
        let mut scene = base_scene();
        scene.objects =
            vec![sheet(0.5, Vec4::new(1.0, 0.0, 0.0, 0.8), 0)?, sheet(-0.5, Vec4::new(0.0, 0.0, 1.0, 0.8), far_order)?];
        let image = renderer.encode_and_submit(&scene, 64, 64)?.read(&device, &queue)?;
        let [red, _, blue, _] = pixel(&image, 32, 32);
        assert_eq!(red > blue, near_on_top, "far renderOrder {far_order}: red {red}, blue {blue}");
    }
    Ok(())
}
