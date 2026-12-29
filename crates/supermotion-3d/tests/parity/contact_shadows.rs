use std::sync::Arc;

use glam::{EulerRot, Mat4, Vec3, Vec4};
use supermotion_3d::{
    Environment, Fog, Instance, Material, MotionBlur, Object, Result, Scene, ShaderMaterial, ToneMapping, primitive,
    render, render_scenes,
};

use crate::support::{assert_alike, both, gpu, pixel, psnr};

const SIZE: (u32, u32) = (120, 120);
const FLOOR: u8 = 255;

fn unlit(color: Vec4) -> Material {
    let mut material = Material::default();
    material.color = color;
    material.unlit = true;
    material
}

fn mesh(geometry: &str, args: &[f32], at: Vec3) -> Result<Object> {
    Ok(Object::Mesh {
        mesh: Arc::new(primitive(geometry, args)?),
        matrix: Mat4::from_translation(at),
        material: unlit(Vec4::new(1.0, 0.0, 0.0, 1.0)),
    })
}

fn contact(blur: f32) -> Object {
    Object::ContactShadows {
        width: 4.0,
        depth: 4.0,
        matrix: Mat4::from_translation(Vec3::new(0.0, 0.002, 0.0)),
        height: 2.0,
        blur,
        opacity: 0.8,
        color: Vec3::ZERO,
    }
}

/// A white floor seen from straight above, 30 pixels to the unit, with the casters out of the camera's sight.
fn floor_scene(mut objects: Vec<Object>) -> Result<Scene> {
    let mut floor = mesh("box", &[4.0, 0.1, 4.0], Vec3::new(0.0, -0.05, 0.0))?;
    if let Object::Mesh { material, .. } = &mut floor {
        *material = unlit(Vec4::ONE);
    }
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.0, 0.0, 0.0, 1.0));
    scene.camera.position = Vec3::new(0.0, 6.0, 0.0);
    scene.camera.target = Vec3::ZERO;
    scene.camera.up = Vec3::NEG_Z;
    scene.camera.ortho_height = Some(4.0);
    scene.camera.near = 5.9;
    objects.push(floor);
    scene.objects = objects;
    Ok(scene)
}

fn red_at(image: &supermotion_3d::Image, x: f32, z: f32) -> u8 {
    pixel(image, ((x + 2.0) * 30.0) as u32, ((z + 2.0) * 30.0) as u32)[0]
}

#[test]
fn the_shadow_follows_the_shape_and_place_of_what_stands_on_the_floor() -> Result<()> {
    let torus = Object::Mesh {
        mesh: Arc::new(primitive("torus", &[1.0, 0.2])?),
        matrix: Mat4::from_translation(Vec3::new(0.0, 0.2, 0.0)),
        material: unlit(Vec4::ONE),
    };
    let images = both(&floor_scene(vec![torus, contact(0.2)])?, SIZE)?;
    for (name, image) in &images {
        assert!(red_at(image, 1.0, 0.0) < 170, "{name}: dark under the tube");
        assert!(red_at(image, 0.0, 0.0) > 245, "{name}: light in the hole");
    }
    assert_alike(&images, "torus", 48.0);
    for x in [-1.0, 1.0] {
        let scene = floor_scene(vec![mesh("box", &[0.8, 0.8, 0.8], Vec3::new(x, 0.4, 0.0))?, contact(0.3)])?;
        let images = both(&scene, SIZE)?;
        for (name, image) in &images {
            assert!(red_at(image, x, 0.0) < 150, "{name}: dark at {x}");
            assert_eq!(red_at(image, -x, 0.0), FLOOR, "{name}: clear at {}", -x);
        }
        assert_alike(&images, "box", 48.0);
    }
    Ok(())
}

#[test]
fn lifting_a_caster_fades_its_shadow_until_none_is_left_at_the_height() -> Result<()> {
    let mut last = [0u8; 2];
    for bottom in [0.0, 0.5, 1.0, 1.5, 2.0, 3.0] {
        let scene = floor_scene(vec![mesh("box", &[1.0, 0.2, 1.0], Vec3::new(0.0, bottom + 0.1, 0.0))?, contact(0.2)])?;
        for (index, (name, image)) in both(&scene, SIZE)?.iter().enumerate() {
            let seen = red_at(image, 0.0, 0.0);
            assert!(seen > last[index] || seen == FLOOR, "{name}: {seen} at {bottom} after {}", last[index]);
            assert_eq!(seen == FLOOR, bottom >= 2.0, "{name}: {seen} at {bottom}");
            last[index] = seen;
        }
    }
    Ok(())
}

#[test]
fn blur_softens_opacity_scales_and_color_tints_the_shadow() -> Result<()> {
    let build = |change: &dyn Fn(&mut f32, &mut f32, &mut Vec3)| -> Result<Scene> {
        let mut plane = contact(0.0);
        if let Object::ContactShadows { blur, opacity, color, .. } = &mut plane {
            change(blur, opacity, color);
        }
        floor_scene(vec![mesh("box", &[1.0, 1.0, 1.0], Vec3::new(0.0, 0.5, 0.0))?, plane])
    };
    let sharp = both(&build(&|_, _, _| {})?, SIZE)?;
    let soft = both(&build(&|blur, _, _| *blur = 1.0)?, SIZE)?;
    let wide = both(&build(&|blur, _, _| *blur = 6.0)?, SIZE)?;
    let faint = both(&build(&|_, opacity, _| *opacity = 0.2)?, SIZE)?;
    let blue = both(&build(&|_, _, color| *color = Vec3::Z)?, SIZE)?;
    let none = both(&build(&|_, opacity, _| *opacity = 0.0)?, SIZE)?;
    for index in 0..sharp.len() {
        let name = sharp[index].0;
        assert_eq!(red_at(&sharp[index].1, 0.7, 0.0), FLOOR, "{name}: a zero blur keeps the edge");
        assert!(red_at(&soft[index].1, 0.7, 0.0) < 245, "{name}: blur spreads past the edge");
        assert!(red_at(&faint[index].1, 0.0, 0.0) > red_at(&sharp[index].1, 0.0, 0.0) + 80, "{name}: opacity");
        let [red, _, tint, _] = pixel(&blue[index].1, 60, 60);
        assert!(red < 150 && tint == 255, "{name}: a blue shadow, {red} {tint}");
        assert_eq!(red_at(&none[index].1, 0.0, 0.0), FLOOR, "{name}: no opacity, no shadow");
    }
    assert_alike(&sharp, "sharp", 34.0);
    assert_alike(&soft, "soft", 48.0);
    assert_alike(&wide, "wide", 48.0);
    Ok(())
}

#[test]
fn a_sunk_caster_is_dark_and_the_ground_itself_casts_nothing() -> Result<()> {
    let sunk = floor_scene(vec![mesh("sphere", &[0.6], Vec3::new(0.0, 0.1, 0.0))?, contact(0.1)])?;
    for (name, image) in both(&sunk, SIZE)? {
        assert!(red_at(&image, 0.0, 0.0) < 130, "{name}: full contact where the sphere meets the floor");
        assert_eq!(red_at(&image, 1.5, 1.5), FLOOR, "{name}: the floor box casts nothing");
    }
    let tiles = |second: f32| -> Result<Scene> {
        floor_scene(vec![
            Object::InstancedMesh {
                mesh: Arc::new(primitive("box", &[1.0, 0.2, 1.0])?),
                matrix: Mat4::IDENTITY,
                material: unlit(Vec4::ONE),
                instances: [(-1.0, -0.11), (0.0, second), (1.0, 0.5)]
                    .map(|(x, y)| Instance {
                        attrs: Vec4::ZERO,
                        matrix: Mat4::from_translation(Vec3::new(x, y, 0.0)),
                        color: Vec4::ONE,
                    })
                    .to_vec(),
            },
            contact(0.1),
        ])
    };
    let images = both(&tiles(0.1)?, SIZE)?;
    for (name, image) in &images {
        assert_eq!(red_at(image, -1.0, 0.0), FLOOR, "{name}: a tile under the plane");
        assert!(red_at(image, 0.0, 0.0) < red_at(image, 1.0, 0.0), "{name}: the lower tile is darker");
        assert!(red_at(image, 1.0, 0.0) < 240, "{name}: the raised tile casts");
    }
    assert_alike(&images, "tiles", 44.0);
    Ok(())
}

#[test]
fn only_solid_casters_that_cast_shadows_count() -> Result<()> {
    for change in [
        (|material: &mut Material| material.cast_shadow = false) as fn(&mut Material),
        |material| material.color.w = 0.0,
        |material| material.clip_plane = Some(Vec4::new(1.0, 0.0, 0.0, -9.0)),
    ] {
        let mut block = mesh("box", &[1.0, 1.0, 1.0], Vec3::new(0.0, 0.5, 0.0))?;
        if let Object::Mesh { material, .. } = &mut block {
            change(material);
        }
        for (name, image) in both(&floor_scene(vec![block, contact(0.2)])?, SIZE)? {
            assert_eq!(red_at(&image, 0.9, 0.0), FLOOR, "{name}");
            assert_eq!(red_at(&image, 0.52, 0.0), FLOOR, "{name}");
        }
    }
    Ok(())
}

#[test]
fn a_tilted_scene_with_fog_glass_and_a_second_plane_looks_alike_on_both_renderers() -> Result<()> {
    let tilt = Mat4::from_euler(EulerRot::XYZ, 0.2, 0.4, -0.3);
    let mut glass = Material::default();
    glass.transmission = 0.9;
    let mut far = contact(0.5);
    let mut near = contact(0.4);
    for (plane, x) in [(&mut far, -1.5), (&mut near, 1.5)] {
        if let Object::ContactShadows { matrix, width, .. } = plane {
            *width = 2.5;
            *matrix = tilt * Mat4::from_translation(Vec3::new(x, 0.002, 0.0));
        }
    }
    let ground = Object::Mesh {
        mesh: Arc::new(primitive("box", &[6.0, 0.1, 4.0])?),
        matrix: tilt * Mat4::from_translation(Vec3::new(0.0, -0.05, 0.0)),
        material: unlit(Vec4::ONE),
    };
    let solid = |x: f32| -> Result<Object> {
        Ok(Object::Mesh {
            mesh: Arc::new(primitive("box", &[0.8, 0.8, 0.8])?),
            matrix: tilt * Mat4::from_translation(Vec3::new(x, 0.4, 0.0)),
            material: unlit(Vec4::new(0.9, 0.4, 0.1, 1.0)),
        })
    };
    let pane = Object::Mesh {
        mesh: Arc::new(primitive("box", &[2.0, 1.0, 0.1])?),
        matrix: tilt * Mat4::from_translation(Vec3::new(1.5, 0.6, 1.2)),
        material: glass,
    };
    let build = |planes: Vec<Object>| -> Result<Scene> {
        let mut scene = floor_scene(Vec::new())?;
        scene.objects = vec![ground.clone(), solid(-1.5)?, solid(1.5)?, pane.clone()];
        scene.objects.extend(planes);
        scene.antialias = 4;
        scene.camera.position = Vec3::new(0.0, 3.0, 6.0);
        scene.camera.up = Vec3::Y;
        scene.camera.near = 0.1;
        scene.camera.ortho_height = None;
        scene.fog = Some(Fog::Linear { near: 4.0, far: 12.0, color: Vec3::new(0.2, 0.3, 0.6) });
        Ok(scene)
    };
    let with = both(&build(vec![far, near])?, (200, 150))?;
    let without = both(&build(Vec::new())?, (200, 150))?;
    for ((name, dark), (_, light)) in with.iter().zip(&without) {
        let shaded = dark.rgba.iter().zip(&light.rgba).filter(|(dark, light)| light.abs_diff(**dark) > 12).count();
        assert!(shaded > 400, "{name}: the planes show, {shaded} channels");
    }
    assert_alike(&without, "tilted without planes", 36.0);
    assert_alike(&with, "tilted", 36.0);
    let mut below = build(vec![contact(0.4)])?;
    below.objects.clear();
    below.objects.extend([solid(0.0)?, contact(0.4)]);
    below.camera.position = Vec3::new(0.0, -4.0, 3.0);
    let mut bare = below.clone();
    bare.objects.truncate(1);
    for ((name, plane), (_, none)) in both(&below, SIZE)?.iter().zip(&both(&bare, SIZE)?) {
        assert!(plane.rgba == none.rgba, "{name}: the plane is not seen from underneath");
    }
    Ok(())
}

#[test]
fn motion_blur_smears_the_shadow_of_a_moving_caster_alike_on_both_renderers() -> Result<()> {
    let frames: Vec<Scene> = (0..5)
        .map(|step| {
            let x = -0.8 + 0.4 * step as f32;
            let mut scene = floor_scene(vec![mesh("box", &[0.4, 0.4, 0.4], Vec3::new(x, 0.2, 0.0))?, contact(0.1)])?;
            scene.motion_blur = Some(MotionBlur::default());
            Ok(scene)
        })
        .collect::<Result<_>>()?;
    let scenes: Vec<&Scene> = frames.iter().collect();
    let one = render_scenes(&scenes, SIZE.0, SIZE.1, 1)?;
    assert!(one.rgba == render_scenes(&scenes, SIZE.0, SIZE.1, 4)?.rgba, "four CPU workers paint the same bytes");
    let mut images = vec![("cpu", one)];
    if let Some(gpu) = gpu() {
        let image = gpu.renderer.encode_and_submit_scenes(&scenes, SIZE.0, SIZE.1)?.read(&gpu.device, &gpu.queue)?;
        images.push(("gpu", image));
    }
    for (name, image) in &images {
        for x in [-0.8, 0.0, 0.8] {
            assert!((150..252).contains(&red_at(image, x, 0.0)), "{name}: a light smear at {x}");
        }
    }
    assert_alike(&images, "motion blur", 44.0);
    Ok(())
}

#[test]
fn a_displaced_mesh_leaves_the_contact_shadow_of_its_displaced_shape() -> Result<()> {
    let Some(gpu) = gpu() else {
        return Ok(());
    };
    let build = |vertex: Option<&str>, x: f32| -> Result<Scene> {
        let mut shader = ShaderMaterial::new("fn shade_custom(input: CustomInput) -> vec4f { return vec4f(1.0); }");
        shader.vertex_wgsl = vertex.map(Into::into);
        let mut block = mesh("box", &[0.8, 0.8, 0.8], Vec3::new(x, 0.4, 0.0))?;
        if let Object::Mesh { material, .. } = &mut block {
            material.shader = Some(Box::new(shader));
        }
        floor_scene(vec![block, contact(0.2)])
    };
    let shift = "fn displace_vertex(input: VertexInput) -> VertexOutput {
        return VertexOutput(input.position + vec3f(0.5, 0.0, 0.0), input.normal);
    }";
    let displaced = gpu.paint_one_and_four(&build(Some(shift), 0.0)?, SIZE)?;
    let moved = gpu.paint(&build(None, 0.5)?, SIZE)?;
    let rest = gpu.paint(&build(None, 0.0)?, SIZE)?;
    assert!(psnr(&displaced, &moved) > 50.0, "the shadow moves with the vertices");
    assert!(psnr(&displaced, &rest) < 30.0, "the shadow is not the rest shape's");
    Ok(())
}

#[test]
fn bad_values_fail_alike_and_name_the_component() -> Result<()> {
    type Change = fn(&mut Object);
    let set: [(&str, Change); 6] = [
        ("width", |plane| {
            if let Object::ContactShadows { width, .. } = plane {
                *width = 0.0
            }
        }),
        ("depth", |plane| {
            if let Object::ContactShadows { depth, .. } = plane {
                *depth = f32::NAN
            }
        }),
        ("height", |plane| {
            if let Object::ContactShadows { height, .. } = plane {
                *height = -1.0
            }
        }),
        ("blur", |plane| {
            if let Object::ContactShadows { blur, .. } = plane {
                *blur = -0.1
            }
        }),
        ("opacity", |plane| {
            if let Object::ContactShadows { opacity, .. } = plane {
                *opacity = 1.5
            }
        }),
        ("color", |plane| {
            if let Object::ContactShadows { color, .. } = plane {
                *color = Vec3::splat(-1.0)
            }
        }),
    ];
    for (field, change) in set {
        let mut plane = contact(0.4);
        change(&mut plane);
        let scene = floor_scene(vec![plane])?;
        let mut errors = vec![render(&scene, 8, 8, 1).expect_err("the CPU rejects it").to_string()];
        if let Some(gpu) = gpu() {
            errors.push(gpu.paint(&scene, (8, 8)).expect_err("the GPU rejects it").to_string());
        }
        for error in errors {
            assert!(error.contains("ContactShadows3D") && error.contains(field), "{error}");
        }
    }
    Ok(())
}
