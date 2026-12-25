use std::sync::Arc;

use glam::Vec3;
use supermotion_3d::{Assets, Mesh, ModelPart, Object, Result, Scene, Texture, parse_scene, render};

struct Red;

impl Assets for Red {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(Arc::new(Texture::from_srgb_rgba8(2, 2, &[255, 0, 0, 255].repeat(4))?))
    }
}

fn scene(geometry: &str, decals: &str) -> Result<Scene> {
    let json = format!(
        r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","toneMapping":"linear","antialias":1,"lights":[{{"type":"ambient","intensity":1}}],"objects":[{{"kind":"mesh","component":"Mesh",{geometry},"material":{{"color":[0.2,0.2,0.2,1]}},"decals":{decals}}}]}}"#
    );
    parse_scene(&json, &mut Red)
}

fn decal(position: [f32; 3], size: [f32; 3]) -> String {
    let [x, y, z] = position;
    format!(r#"{{"map":"red.png","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,{x},{y},{z},1],"size":{size:?}}}"#)
}

fn cut(scene: &Scene) -> Vec<Arc<Mesh>> {
    let meshes = scene.objects.iter().skip(1).filter_map(|object| match object {
        Object::Mesh { mesh, .. } => Some(mesh.clone()),
        _ => None,
    });
    meshes.collect()
}

const PLANE: &str = r#""geometry":"plane","args":[2,2]"#;

#[test]
fn a_decal_paints_only_inside_its_box() -> Result<()> {
    let plain = render(&scene(PLANE, "[]")?, 64, 64, 1)?;
    let stuck = scene(PLANE, &format!("[{}]", decal([0.3, 0.2, 0.0], [0.6, 0.4, 0.2])))?;
    let painted = render(&stuck, 64, 64, 1)?;
    assert_eq!(painted.rgba, render(&stuck, 64, 64, 4)?.rgba);
    let meshes = cut(&stuck);
    assert_eq!(meshes.len(), 1);
    for (position, uv) in meshes[0].positions.iter().zip(&meshes[0].uvs) {
        assert!((position.x - 0.3).abs() <= 0.30001 && (position.y - 0.2).abs() <= 0.20001, "{position}");
        assert!(position.z > 0.0 && position.z < 0.002, "just above the surface: {position}");
        let expected = [(position.x - 0.3) / 0.6 + 0.5, 0.5 - (position.y - 0.2) / 0.4];
        assert!((uv.x - expected[0]).abs() < 1e-5 && (uv.y - expected[1]).abs() < 1e-5, "{uv} at {position}");
    }
    let pixel = |image: &supermotion_3d::Image, x: f32, y: f32| {
        let scale = 32.0 / (4.0 * 22.5f32.to_radians().tan());
        let at = ((32.0 - y * scale) as usize * 64 + (32.0 + x * scale) as usize) * 4;
        [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]]
    };
    let inside = pixel(&painted, 0.3, 0.2);
    assert!(inside[0] > 200 && inside[1] < 10, "{inside:?}");
    for (x, y) in [(-0.3, 0.2), (0.3, -0.3), (0.8, 0.2), (0.3, 0.6)] {
        assert_eq!(pixel(&painted, x, y), pixel(&plain, x, y), "outside the box at {x},{y}");
    }
    Ok(())
}

#[test]
fn a_decal_leaves_faces_that_look_away_from_it_alone() -> Result<()> {
    let thin = r#""geometry":"box","args":[1,1,0.1]"#;
    let stuck = scene(thin, &format!("[{}]", decal([0.0, 0.0, 0.0], [0.5, 0.5, 1.0])))?;
    let meshes = cut(&stuck);
    assert!(!meshes[0].positions.is_empty());
    for (position, normal) in meshes[0].positions.iter().zip(&meshes[0].normals) {
        assert!(position.z > 0.05 && normal.distance(Vec3::Z) < 1e-5, "{position} {normal}");
    }
    Ok(())
}

#[test]
fn a_turned_decal_box_reaches_a_side_face() -> Result<()> {
    let cube = r#""geometry":"box","args":[1,1,1]"#;
    let side = r#"[{"map":"red.png","matrix":[0,0,-1,0,0,1,0,0,1,0,0,0,0.5,0,0,1],"size":[0.4,0.4,0.2]}]"#;
    let meshes = cut(&scene(cube, side)?);
    assert!(meshes[0].positions.iter().all(|position| position.x > 0.5 && position.z.abs() <= 0.20001));
    Ok(())
}

#[test]
fn instance_colours_tint_the_mesh_but_not_its_decal() -> Result<()> {
    let geometry = r#""geometry":"box","args":[1,1,1],"instances":{"matrices":[[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],[1,0,0,0,0,1,0,0,0,0,1,0,2,0,0,1]],"colors":[[1,1,1,1],[0,1,0,0.5]]}"#;
    let stuck = scene(geometry, &format!("[{}]", decal([0.0, 0.0, 0.5], [0.5, 0.5, 0.5])))?;
    let colours: Vec<Vec<[f32; 4]>> = stuck
        .objects
        .iter()
        .filter_map(|object| match object {
            Object::InstancedMesh { instances, .. } => {
                Some(instances.iter().map(|instance| instance.color.to_array()).collect())
            }
            _ => None,
        })
        .collect();
    assert_eq!(colours.len(), 2);
    assert_eq!(colours[0][1][..3], [0.0, 1.0, 0.0], "the mesh keeps its tint");
    assert_eq!(colours[1], [[1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 0.5]], "the decal keeps only the fade");
    Ok(())
}

#[test]
fn a_box_that_misses_adds_nothing_and_seventeen_decals_are_refused() -> Result<()> {
    let far = scene(PLANE, &format!("[{}]", decal([9.0, 0.0, 0.0], [0.5, 0.5, 0.5])))?;
    assert_eq!(far.objects.len(), 1);
    let many = vec![decal([0.0; 3], [0.5; 3]); 17].join(",");
    let message = scene(PLANE, &format!("[{many}]")).err().map(|error| error.message().to_owned()).unwrap_or_default();
    assert!(message.contains("decals takes at most 16, not 17"), "{message}");
    Ok(())
}
