use std::sync::Arc;

use glam::{Vec3, Vec4};
use supermotion_3d::{
    Assets, Material, Mesh, ModelPart, Object, Result, Scene, Texture, parse_scene, render, srgb_color,
};

struct NoAssets;

impl Assets for NoAssets {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }
}

fn scene(water: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,3,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"studio","antialias":1,"objects":[{{"kind":"water","component":"Water3D","material":{{"color":[0.02,0.2,0.3,1],"roughness":0.1}},{water}}}]}}"#
    );
    parse_scene(&json, &mut NoAssets)
}

fn water(fields: &str) -> Result<(Arc<Mesh>, Material)> {
    match scene(fields)?.objects.pop() {
        Some(Object::Mesh { mesh, material, .. }) => Ok((mesh, material)),
        _ => Err(supermotion_3d::Error::new("water is not a mesh")),
    }
}

fn refused(fields: &str) -> String {
    scene(fields).err().map(|error| error.message().to_owned()).unwrap_or_default()
}

#[test]
fn a_single_wave_moves_each_vertex_to_the_gerstner_height_and_drift() -> Result<()> {
    let time = 0.7_f64;
    let (mesh, _) =
        water(r#""size":[8,6],"segments":16,"waves":1,"height":0.3,"wavelength":4,"direction":0,"seed":9,"time":0.7"#)?;
    assert_eq!(mesh.positions.len(), 17 * 17);
    let number = std::f64::consts::TAU / 4.0;
    let speed = (9.81 * number).sqrt();
    for (index, position) in mesh.positions.iter().enumerate() {
        let (row, column) = (index / 17, index % 17);
        let rest_x = -4.0 + 8.0 * column as f64 / 16.0;
        let rest_z = 3.0 - 6.0 * row as f64 / 16.0;
        let angle = number * rest_x - speed * time;
        let expected = Vec3::new((rest_x - 0.3 * angle.sin()) as f32, (0.3 * angle.cos()) as f32, rest_z as f32);
        assert!(position.distance(expected) < 1e-5, "vertex {index}: {position} is not {expected}");
        assert!(mesh.normals[index].y > 0.5, "vertex {index} faces {}", mesh.normals[index]);
    }
    let [a, b, c] = [mesh.indices[0], mesh.indices[1], mesh.indices[2]].map(|i| mesh.positions[i as usize]);
    assert!((b - a).cross(c - a).y > 0.0, "the front faces up");
    Ok(())
}

#[test]
fn normals_follow_the_surface_of_a_many_wave_sea() -> Result<()> {
    let (mesh, _) = water(r#""size":[4,4],"segments":200,"waves":6,"height":0.15,"wavelength":3,"time":1.5"#)?;
    let at = |row: usize, column: usize| mesh.positions[row * 201 + column];
    for (row, column) in [(50, 50), (100, 130), (160, 20)] {
        let along = at(row, column + 1) - at(row, column - 1);
        let across = at(row + 1, column) - at(row - 1, column);
        let measured = along.cross(across).normalize();
        let stored = mesh.normals[row * 201 + column];
        assert!(measured.dot(stored) > 0.999, "{row},{column}: {stored} against {measured}");
    }
    assert!(mesh.positions.iter().all(|position| position.y.abs() <= 0.15 + 1e-5));
    Ok(())
}

#[test]
fn foam_whitens_only_the_crests_and_zero_foam_adds_no_white() -> Result<()> {
    let sea = r#""size":[12,12],"segments":96,"waves":8,"height":0.3,"wavelength":4,"time":2"#;
    let (mesh, material) = water(sea)?;
    let colour = Vec4::new(0.0, 0.0, 0.0, 1.0) + (srgb_color(0.02, 0.2, 0.3)).extend(0.0);
    assert!(mesh.colors.is_empty());
    assert!(material.color.distance(colour) < 1e-5, "{}", material.color);
    let (foamy, white) = water(&format!(r#"{sea},"foam":0.4"#))?;
    assert_eq!(white.color, Vec4::ONE);
    let mut crests = 0;
    for (position, vertex) in foamy.positions.iter().zip(&foamy.colors) {
        if position.y <= 0.0 {
            assert!(vertex.distance(colour) < 1e-5, "a trough is white: {vertex}");
        }
        crests += usize::from(vertex.x > 0.5);
    }
    assert!(crests > 0 && crests < foamy.positions.len() / 4, "{crests} foam vertices");
    Ok(())
}

#[test]
fn foam_fades_in_from_nothing() -> Result<()> {
    let sea = r#""size":[20,20],"segments":96,"height":0.4,"time":2"#;
    let whitest = |foam: f32| -> Result<f32> {
        let (mesh, _) = water(&format!(r#"{sea},"foam":{foam}"#))?;
        let colour = srgb_color(0.02, 0.2, 0.3);
        Ok(mesh.colors.iter().map(|vertex| vertex.truncate().distance(colour)).fold(0.0, f32::max))
    };
    let faint = whitest(0.001)?;
    assert!(faint < 0.01, "foam 0.001 already shows {faint}");
    assert!(whitest(0.4)? > 1.0, "foam 0.4 has white crests");
    Ok(())
}

#[test]
fn the_seed_and_the_time_change_the_sea_and_the_worker_count_does_not() -> Result<()> {
    let sea = |seed: u32, time: f32| {
        format!(r#""size":[8,8],"segments":64,"height":0.4,"foam":0.6,"seed":{seed},"time":{time}"#)
    };
    let built = |fields: String| water(&fields).map(|(mesh, _)| mesh.positions.clone());
    assert_eq!(built(sea(1, 0.5))?, built(sea(1, 0.5))?);
    assert_ne!(built(sea(1, 0.5))?, built(sea(2, 0.5))?);
    assert_ne!(built(sea(1, 0.5))?, built(sea(1, 0.6))?);
    let picture = scene(&sea(1, 0.5))?;
    assert!(render(&picture, 96, 64, 1)?.rgba == render(&picture, 96, 64, 4)?.rgba);
    Ok(())
}

#[test]
fn water_refuses_values_it_cannot_draw() {
    for (fields, message) in [
        (r#""segments":7"#, "segments must be a whole number from 8 to 400"),
        (r#""segments":401"#, "segments must be a whole number from 8 to 400"),
        (r#""waves":0"#, "waves must be a whole number from 1 to 32"),
        (r#""size":[0,4]"#, "size must be above 0"),
        (r#""height":-1"#, "height must be 0 or more"),
        (r#""wavelength":0"#, "wavelength must be above 0"),
        (r#""foam":2"#, "foam must be from 0 to 1"),
        (r#""seed":1.5"#, "seed must be a whole number"),
    ] {
        let error = refused(fields);
        assert!(error.contains("Water3D") && error.contains(message), "{fields}: {error}");
    }
}
