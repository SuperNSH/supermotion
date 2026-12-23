use std::sync::Arc;

use glam::{Mat4, Vec2, Vec3, Vec4};
use supermotion_3d::{
    Assets, Environment, Image, Light, LightKind, Material, ModelPart, Object, Result, Scene, SdfColor, SdfColorZone,
    SdfNode, SdfOptions, Texture, ToneMapping, TwistAxis, parse_scene, render, sdf_to_mesh,
};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src} in this test")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src} in this test")))
    }
}

const CAMERA: &str = r#""camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100}"#;

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let offset = ((y * image.width + x) * 4) as usize;
    [image.rgba[offset], image.rgba[offset + 1], image.rgba[offset + 2], image.rgba[offset + 3]]
}

fn sdf_scene(node: &SdfNode, resolution: u32, emissive_from_color: f32) -> Result<Scene> {
    let mesh = Arc::new(sdf_to_mesh(node, SdfOptions { resolution, bounds: None })?);
    let mut material = Material::default();
    material.color = Vec4::ONE;
    material.roughness = 0.14;
    material.clearcoat = 1.0;
    material.clearcoat_roughness = 0.04;
    material.emissive_from_color = emissive_from_color;

    let mut scene = Scene::default();
    scene.environment = Environment::Studio;
    scene.env_intensity = 0.35;
    scene.tone_mapping = ToneMapping::Neutral;
    scene.antialias = 2;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.0, 4.6);
    scene.camera.target = Vec3::ZERO;
    scene.camera.fov_y_degrees = 38.0;

    let mut key = Light::default();
    key.kind = LightKind::Directional;
    key.position = Vec3::new(2.0, 3.0, 4.0);
    key.intensity = 1.6;
    let mut amb = Light::default();
    amb.kind = LightKind::Ambient;
    amb.intensity = 0.12;
    scene.lights = vec![key, amb];
    scene.objects = vec![Object::Mesh { mesh, matrix: Mat4::IDENTITY, material }];
    Ok(scene)
}

#[test]
fn primitives_and_modifiers_extract_valid_meshes() -> Result<()> {
    let cases: Vec<(&str, SdfNode)> = vec![
        ("sphere", SdfNode::Sphere { radius: 0.9, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.2, 0.2))) }),
        ("box", SdfNode::Box { size: Vec3::new(1.2, 0.9, 0.7), radius: 0.12, color: None }),
        ("capsule", SdfNode::Capsule { from: Vec3::new(-0.5, -0.4, 0.0), to: Vec3::new(0.5, 0.4, 0.0), radius: 0.25, color: None }),
        ("torus", SdfNode::Torus { major: 0.75, minor: 0.22, color: None }),
        ("cylinder", SdfNode::Cylinder { radius: 0.55, height: 1.1, bevel: 0.08, color: None }),
        ("ellipsoid", SdfNode::Ellipsoid { radii: Vec3::new(0.9, 0.55, 0.45), color: None }),
        (
            "extrudePolygon",
            SdfNode::ExtrudePolygon {
                points: vec![
                    Vec2::new(-0.8, -0.8),
                    Vec2::new(0.8, -0.8),
                    Vec2::new(0.8, 0.8),
                    Vec2::new(-0.8, 0.8),
                ],
                holes: vec![vec![
                    Vec2::new(-0.35, -0.35),
                    Vec2::new(0.35, -0.35),
                    Vec2::new(0.35, 0.35),
                    Vec2::new(-0.35, 0.35),
                ]],
                depth: 0.36,
                bevel: 0.06,
                dome: 0.08,
                color: Some(SdfColor::Linear {
                    from: Vec3::new(-1.0, 0.0, 0.0),
                    to: Vec3::new(1.0, 0.0, 0.0),
                    stops: vec![(0.0, Vec3::new(1.0, 0.0, 0.0)), (1.0, Vec3::new(0.0, 0.4, 1.0))],
                }),
            },
        ),
        (
            "extrudeSvg",
            SdfNode::ExtrudeSvg {
                path: "M 0 -100 C 22 -50 50 -22 100 0 C 50 22 22 50 0 100 C -22 50 -50 22 -100 0 C -50 -22 -22 -50 0 -100 Z".to_owned(),
                depth: 0.2,
                bevel: 0.08,
                dome: 0.2,
                scale: 0.95,
                normalize: true,
                color: Some(SdfColor::Zones {
                    base: Vec3::new(0.1, 0.4, 1.0),
                    zones: vec![SdfColorZone {
                        position: Vec3::new(0.0, 0.9, 0.0),
                        radius: 0.6,
                        color: Vec3::new(1.0, 0.2, 0.3),
                        sharpness: 1.8,
                    }],
                }),
            },
        ),
        (
            "transform_twist_round_subtract",
            SdfNode::Subtract {
                base: Box::new(SdfNode::Round {
                    radius: 0.06,
                    child: Box::new(SdfNode::Twist {
                        axis: TwistAxis::Y,
                        angle: 0.4,
                        child: Box::new(SdfNode::Transform {
                            translate: Vec3::new(0.0, 0.05, 0.0),
                            rotate: Vec3::new(10.0, 20.0, 5.0),
                            scale: Vec3::new(1.0, 1.0, 0.8),
                            child: Box::new(SdfNode::Box { size: Vec3::splat(1.1), radius: 0.1, color: None }),
                            color: None,
                        }),
                        color: None,
                    }),
                    color: None,
                }),
                cut: Box::new(SdfNode::Cylinder { radius: 0.28, height: 2.0, bevel: 0.02, color: None }),
                smooth: 0.04,
                color: None,
            },
        ),
    ];

    for (name, node) in cases {
        let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 28, bounds: None })?;
        assert!(mesh.triangle_count() > 100, "{name} produced too few triangles: {}", mesh.triangle_count());
        assert_eq!(mesh.positions.len(), mesh.normals.len(), "{name} normals mismatch");
        assert_eq!(mesh.positions.len(), mesh.colors.len(), "{name} colors mismatch");
        assert!(mesh.normals.iter().all(|n| n.is_finite() && (n.length() - 1.0).abs() < 1e-2), "{name} invalid normal");
    }
    Ok(())
}

#[test]
fn extrude_polygon_preserves_hole_and_pillow_dome() -> Result<()> {
    let node = SdfNode::ExtrudePolygon {
        points: vec![Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)],
        holes: vec![vec![Vec2::new(-0.4, -0.4), Vec2::new(0.4, -0.4), Vec2::new(0.4, 0.4), Vec2::new(-0.4, 0.4)]],
        depth: 0.3,
        bevel: 0.06,
        dome: 0.14,
        color: None,
    };
    let mesh = sdf_to_mesh(&node, SdfOptions { resolution: 40, bounds: None })?;
    let max_z = mesh.positions.iter().map(|p| p.z).fold(0.0f32, f32::max);
    assert!(max_z > 0.20, "dome should push z above half-depth 0.15, got {max_z}");
    let inside_hole = mesh.positions.iter().filter(|p| p.x.abs() < 0.22 && p.y.abs() < 0.22).count();
    assert_eq!(inside_hole, 0, "inner polygon hole must stay empty");
    Ok(())
}

#[test]
fn immiscible_union_bridges_geometry_without_muddying_colors() -> Result<()> {
    let left = SdfNode::Transform {
        translate: Vec3::new(-0.48, 0.0, 0.0),
        rotate: Vec3::ZERO,
        scale: Vec3::ONE,
        child: Box::new(SdfNode::Sphere { radius: 0.56, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.0, 0.0))) }),
        color: None,
    };
    let right = SdfNode::Transform {
        translate: Vec3::new(0.48, 0.0, 0.0),
        rotate: Vec3::ZERO,
        scale: Vec3::ONE,
        child: Box::new(SdfNode::Sphere { radius: 0.56, color: Some(SdfColor::Solid(Vec3::new(0.0, 1.0, 0.0))) }),
        color: None,
    };
    let merged = SdfNode::Union { children: vec![left, right], smooth: 0.22, color_blend: 0.004, color: None };
    let mesh = sdf_to_mesh(&merged, SdfOptions { resolution: 40, bounds: None })?;
    let neck_verts = mesh.positions.iter().filter(|p| p.x.abs() < 0.08 && p.y.abs() < 0.35).count();
    assert!(neck_verts > 0, "smooth union should build a bridge across the seam");
    let left_pure =
        mesh.positions.iter().zip(&mesh.colors).filter(|(p, _)| p.x < -0.1).all(|(_, c)| c.x > 0.85 && c.y < 0.05);
    let right_pure =
        mesh.positions.iter().zip(&mesh.colors).filter(|(p, _)| p.x > 0.1).all(|(_, c)| c.y > 0.85 && c.x < 0.05);
    assert!(left_pure && right_pure, "immiscible lobes must preserve pure colors up to the seam");
    Ok(())
}

#[test]
fn morph_changes_topology_from_solid_box_to_torus_with_open_hole() -> Result<()> {
    let solid_box =
        SdfNode::Box { size: Vec3::splat(1.2), radius: 0.15, color: Some(SdfColor::Solid(Vec3::new(1.0, 0.2, 0.2))) };
    let torus = SdfNode::Torus { major: 0.72, minor: 0.22, color: Some(SdfColor::Solid(Vec3::new(0.1, 0.6, 1.0))) };

    let start = sdf_to_mesh(
        &SdfNode::Morph {
            from: Box::new(solid_box.clone()),
            to: Box::new(torus.clone()),
            t: 0.0,
            bulge: 0.5,
            color_blend: 0.1,
            color: None,
        },
        SdfOptions { resolution: 36, bounds: None },
    )?;
    let mid = sdf_to_mesh(
        &SdfNode::Morph {
            from: Box::new(solid_box.clone()),
            to: Box::new(torus.clone()),
            t: 0.5,
            bulge: 0.5,
            color_blend: 0.1,
            color: None,
        },
        SdfOptions { resolution: 36, bounds: None },
    )?;
    let end = sdf_to_mesh(
        &SdfNode::Morph {
            from: Box::new(solid_box),
            to: Box::new(torus),
            t: 1.0,
            bulge: 0.5,
            color_blend: 0.1,
            color: None,
        },
        SdfOptions { resolution: 36, bounds: None },
    )?;

    assert!(start.positions.iter().any(|p| p.x.abs() < 0.2 && p.y.abs() < 0.2), "t=0 covers the center");
    assert!(mid.triangle_count() > 300, "t=0.5 forms a continuous liquid bridge");
    assert!(!end.positions.iter().any(|p| p.x.abs() < 0.25 && p.y.abs() < 0.25), "t=1 opens the torus center hole");
    Ok(())
}

#[test]
fn validation_errors_name_sdf3d_and_material() {
    let bad_op = format!(
        r#"{{{CAMERA},"environment":"none","objects":[{{"kind":"sdf","component":"Sdf3D","node":{{"op":"blob"}},"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}}]}}"#
    );
    let err = parse_scene(&bad_op, &mut NoAssets).err().map(|e| e.message().to_owned()).unwrap_or_default();
    assert!(err.contains("Sdf3D"), "unknown op error must name Sdf3D: {err}");

    let bad_res = format!(
        r#"{{{CAMERA},"environment":"none","objects":[{{"kind":"sdf","component":"Sdf3D","resolution":4,"node":{{"op":"sphere","radius":1}},"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}}]}}"#
    );
    let err = parse_scene(&bad_res, &mut NoAssets).err().map(|e| e.message().to_owned()).unwrap_or_default();
    assert!(err.contains("Sdf3D"), "out-of-range resolution must name Sdf3D: {err}");

    let bad_emissive = format!(
        r#"{{{CAMERA},"environment":"none","objects":[{{"kind":"sdf","component":"Sdf3D","node":{{"op":"sphere","radius":1}},"material":{{"emissiveFromColor":-0.2}},"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}}]}}"#
    );
    let err = parse_scene(&bad_emissive, &mut NoAssets).err().map(|e| e.message().to_owned()).unwrap_or_default();
    assert!(
        err.contains("material") && err.contains("emissiveFromColor"),
        "negative emissiveFromColor must name material and emissiveFromColor: {err}"
    );
}

#[test]
fn sdf3d_cpu_is_deterministic_across_thread_counts_and_emissive_from_color_boosts_luminance() -> Result<()> {
    let node = SdfNode::Union {
        children: vec![
            SdfNode::Transform {
                translate: Vec3::new(-0.42, 0.0, 0.0),
                rotate: Vec3::ZERO,
                scale: Vec3::ONE,
                child: Box::new(SdfNode::Sphere {
                    radius: 0.65,
                    color: Some(SdfColor::Solid(Vec3::new(0.95, 0.15, 0.25))),
                }),
                color: None,
            },
            SdfNode::Transform {
                translate: Vec3::new(0.42, 0.0, 0.0),
                rotate: Vec3::ZERO,
                scale: Vec3::ONE,
                child: Box::new(SdfNode::Sphere {
                    radius: 0.65,
                    color: Some(SdfColor::Solid(Vec3::new(0.1, 0.5, 1.0))),
                }),
                color: None,
            },
        ],
        smooth: 0.14,
        color_blend: 0.008,
        color: None,
    };

    let base_scene = sdf_scene(&node, 36, 0.0)?;
    let one = render(&base_scene, 96, 96, 1)?;
    let four = render(&base_scene, 96, 96, 4)?;
    assert_eq!(one.rgba, four.rgba, "1T and 4T CPU renders must be bit-identical");

    let glow_scene = sdf_scene(&node, 36, 0.55)?;
    let lit = render(&glow_scene, 96, 96, 2)?;
    let luma = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    let base_l = luma(pixel(&one, 36, 48));
    let glow_l = luma(pixel(&lit, 36, 48));
    assert!(glow_l > base_l + 30, "emissiveFromColor should raise local luminance: base={base_l}, glow={glow_l}");
    assert!(pixel(&lit, 36, 48)[0] > pixel(&lit, 36, 48)[2], "left lobe stays red");
    assert!(pixel(&lit, 60, 48)[2] > pixel(&lit, 60, 48)[0], "right lobe stays blue");
    Ok(())
}

#[cfg(feature = "gpu")]
#[test]
fn sdf3d_and_emissive_from_color_match_between_cpu_and_gpu() -> Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY | wgpu::Backends::GL,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        if cfg!(target_os = "macos") {
            panic!("a Mac has a Metal adapter");
        }
        return Ok(());
    };
    let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
    let (device, queue) = pollster::block_on(
        adapter.request_device(&wgpu::DeviceDescriptor { required_limits: limits, ..Default::default() }),
    )
    .expect("opens GPU device");

    let node = SdfNode::Union {
        children: vec![
            SdfNode::Transform {
                translate: Vec3::new(-0.38, 0.0, 0.0),
                rotate: Vec3::ZERO,
                scale: Vec3::ONE,
                child: Box::new(SdfNode::Sphere {
                    radius: 0.62,
                    color: Some(SdfColor::Solid(Vec3::new(0.95, 0.2, 0.2))),
                }),
                color: None,
            },
            SdfNode::Transform {
                translate: Vec3::new(0.38, 0.0, 0.0),
                rotate: Vec3::ZERO,
                scale: Vec3::ONE,
                child: Box::new(SdfNode::Sphere {
                    radius: 0.62,
                    color: Some(SdfColor::Solid(Vec3::new(0.1, 0.55, 1.0))),
                }),
                color: None,
            },
        ],
        smooth: 0.12,
        color_blend: 0.008,
        color: None,
    };

    let base_scene = sdf_scene(&node, 36, 0.0)?;
    let glow_scene = sdf_scene(&node, 36, 0.55)?;
    let cpu_base = render(&base_scene, 96, 96, 2)?;
    let gpu_base = supermotion_3d::gpu::render_gpu(&device, &queue, &base_scene, 96, 96)?.read(&device, &queue)?;
    let cpu_glow = render(&glow_scene, 96, 96, 2)?;
    let gpu_glow = supermotion_3d::gpu::render_gpu(&device, &queue, &glow_scene, 96, 96)?.read(&device, &queue)?;

    let psnr = |a: &Image, b: &Image| -> f64 {
        let sq: f64 = a.rgba.iter().zip(&b.rgba).map(|(x, y)| f64::from(x.abs_diff(*y)).powi(2)).sum();
        10.0 * (255.0_f64.powi(2) * a.rgba.len() as f64 / sq.max(1.0)).log10()
    };
    let p_base = psnr(&cpu_base, &gpu_base);
    let p_glow = psnr(&cpu_glow, &gpu_glow);
    assert!(p_base > 35.0, "CPU vs GPU SDF baseline PSNR too low: {p_base:.1} dB");
    assert!(p_glow > 35.0, "CPU vs GPU SDF emissiveFromColor PSNR too low: {p_glow:.1} dB");

    for &(x, y) in &[(36, 48), (60, 48)] {
        let c = pixel(&cpu_glow, x, y);
        let g = pixel(&gpu_glow, x, y);
        assert!(
            (0..4).all(|ch| c[ch].abs_diff(g[ch]) <= 3),
            "CPU vs GPU interior emissiveFromColor pixel ({x},{y}) differs: cpu={c:?} gpu={g:?}"
        );
    }

    let luma = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    assert!(
        luma(pixel(&gpu_glow, 36, 48)) > luma(pixel(&gpu_base, 36, 48)) + 30,
        "GPU emissiveFromColor must raise local vertex-colored luminance"
    );
    Ok(())
}
