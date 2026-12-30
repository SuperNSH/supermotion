use std::sync::Arc;

use glam::{Mat4, Vec3, Vec4};
use supermotion_3d::{Bloom, Dof, Environment, Material, Object, Result, Scene, ToneMapping, primitive, render_scenes};

use crate::support::{assert_alike, both, gpu};

fn sparks(shift: f32) -> Result<Scene> {
    let mut scene = Scene::default();
    scene.environment = Environment::None;
    scene.tone_mapping = ToneMapping::Linear;
    scene.antialias = 1;
    scene.background = Some(Vec4::new(0.01, 0.01, 0.02, 1.0));
    scene.camera.position = Vec3::new(0.0, 0.0, 5.0);
    scene.camera.target = Vec3::ZERO;
    scene.objects = [(-0.7, 0.6, 0.0), (0.4, -0.3, -1.0), (0.1, 0.9, -4.0)]
        .into_iter()
        .map(|(x, y, z)| {
            let mut material = Material::default();
            material.color = Vec4::new(0.0, 0.0, 0.0, 1.0);
            material.emissive = Vec3::new(9.0, 5.0, 2.0);
            Ok(Object::Mesh {
                mesh: Arc::new(primitive("box", &[0.08, 0.08, 0.08])?),
                matrix: Mat4::from_translation(Vec3::new(x + shift, y, z)),
                material,
            })
        })
        .collect::<Result<_>>()?;
    Ok(scene)
}

fn glowing(radius: f32, shift: f32) -> Result<Scene> {
    let mut bloom = Bloom::default();
    bloom.radius = radius;
    let mut scene = sparks(shift)?;
    scene.bloom = Some(bloom);
    Ok(scene)
}

#[test]
fn both_renderers_spread_the_same_glow() -> Result<()> {
    for height in [1080, 1081] {
        for radius in [0.02, 0.06, 0.12, 0.3] {
            let images = both(&glowing(radius, 0.0)?, (640, height))?;
            assert_alike(&images, &format!("bloom radius {radius} at height {height}"), 48.0);
        }
    }
    for antialias in [2, 4] {
        for radius in [0.02, 0.12] {
            let mut scene = glowing(radius, 0.0)?;
            scene.antialias = antialias;
            let images = both(&scene, (640, 1080))?;
            assert_alike(&images, &format!("bloom radius {radius} at antialias {antialias}"), 48.0);
        }
    }
    Ok(())
}

#[test]
fn both_renderers_spread_the_same_glow_over_a_moving_light() -> Result<()> {
    let Some(gpu) = gpu() else { return Ok(()) };
    let size = (640, 541);
    for radius in [0.02, 0.12] {
        let scenes = [glowing(radius, -0.05)?, glowing(radius, 0.05)?];
        let moments: Vec<&Scene> = scenes.iter().collect();
        let cpu = render_scenes(&moments, size.0, size.1, 4)?;
        let card = gpu.renderer.encode_and_submit_scenes(&moments, size.0, size.1)?.read(&gpu.device, &gpu.queue)?;
        assert_alike(&[("cpu", cpu), ("gpu", card)], &format!("moving bloom radius {radius}"), 48.0);
    }
    Ok(())
}

#[test]
fn both_renderers_take_the_same_dof_samples() -> Result<()> {
    for samples in [16, 32, 64, 128] {
        for blades in [0, 6] {
            let mut dof = Dof::default();
            dof.focus_distance = 5.0;
            dof.aperture = 1.5;
            dof.max_blur = 0.05;
            dof.samples = samples;
            dof.blades = blades;
            let mut scene = sparks(0.0)?;
            scene.dof = Some(dof);
            let images = both(&scene, (320, 240))?;
            assert_alike(&images, &format!("dof with {samples} samples and {blades} blades"), 48.0);
        }
    }
    Ok(())
}
