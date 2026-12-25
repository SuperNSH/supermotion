use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Vec3};
use supermotion_3d::{Assets, Mesh, ModelPart, Object, Result, Scene, Texture, parse_scene};

const HEAD: &str = r#""camera":{"position":[0,0,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio""#;

struct Files;

impl Assets for Files {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        let mesh = Arc::new(supermotion_3d::primitive("box", &[1.0, 1.0, 1.0])?);
        let part = ModelPart { mesh, matrix: Mat4::from_translation(Vec3::X), ..ModelPart::default() };
        Ok(Arc::new(vec![part.clone(), part]))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Ok(Arc::new(Texture::from_srgb_rgba8(1, 1, &[255; 4])?))
    }
}

fn scene(object: &str) -> Result<Scene> {
    parse_scene(&format!(r#"{{{HEAD},"objects":[{{{object}}}]}}"#), &mut Files)
}

fn mesh_of(scene: &Scene, at: usize) -> &Mesh {
    match &scene.objects[at] {
        Object::Mesh { mesh, .. } | Object::InstancedMesh { mesh, .. } => mesh,
        _ => panic!("a mesh"),
    }
}

fn shape(geometry: &str, levels: u32) -> Result<Scene> {
    scene(&format!(r#""kind":"mesh","geometry":"{geometry}","subdivide":{levels}"#))
}

fn edges(mesh: &Mesh) -> HashMap<([u32; 3], [u32; 3]), usize> {
    let key = |corner: u32| mesh.positions[corner as usize].to_array().map(|value| (value + 0.0).to_bits());
    let mut edges = HashMap::new();
    for triangle in mesh.indices.as_chunks::<3>().0 {
        for side in 0..3 {
            *edges.entry((key(triangle[side]), key(triangle[(side + 1) % 3]))).or_insert(0) += 1;
        }
    }
    edges
}

#[test]
fn a_subdivided_cube_stays_closed_with_four_times_the_triangles_each_level() -> Result<()> {
    for levels in 0..=4 {
        let held = shape("box", levels)?;
        let mesh = mesh_of(&held, 0);
        mesh.check()?;
        assert_eq!(mesh.triangle_count(), 12 * 4usize.pow(levels), "level {levels}");
        let edges = edges(mesh);
        for (&(from, to), &count) in &edges {
            assert!(count == 1 && edges.get(&(to, from)) == Some(&1), "level {levels} is open or folded");
        }
        let volume: f32 = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|corner| mesh.positions[corner as usize]);
                a.dot(b.cross(c)) / 6.0
            })
            .sum();
        let out = mesh.positions.iter().zip(&mesh.normals).all(|(position, normal)| position.dot(*normal) > 0.0);
        assert!(volume > 0.0 && volume <= 1.0 && out, "level {levels} is inside out: {volume}");
        assert!(mesh.positions.iter().all(|position| position.abs().max_element() <= 0.5));
        if levels > 0 {
            assert!(volume < 0.9, "level {levels} rounds the corners: {volume}");
        }
    }
    Ok(())
}

#[test]
fn an_open_edge_follows_only_the_rim_and_keeps_its_texture() -> Result<()> {
    let held = shape("plane", 2)?;
    let mesh = mesh_of(&held, 0);
    let rim: Vec<usize> = (0..mesh.positions.len()).filter(|&at| mesh.uvs[at].x == 0.0).collect();
    assert_eq!(rim.len(), 5);
    assert!(rim.iter().any(|&at| (mesh.positions[at] - Vec3::new(-0.46875, 0.0, 0.0)).length() < 1e-6));
    assert!(mesh.positions.iter().all(|at| at.z == 0.0 && at.x.abs() <= 0.5 && at.y.abs() <= 0.5));
    Ok(())
}

#[test]
fn every_part_of_a_model_is_subdivided_and_decals_still_fit() -> Result<()> {
    let held = scene(
        r#""kind":"model","src":"two.glb","subdivide":1,"decals":[{"map":"x.png","position":[0,0,0.5],"size":[2,2,0.4]}]"#,
    )?;
    assert_eq!(mesh_of(&held, 0).triangle_count(), 48);
    assert_eq!(mesh_of(&held, 1).triangle_count(), 48);
    assert!(held.objects.len() > 2, "the decal is cut from the smoothed surface");
    Ok(())
}

#[test]
fn a_bad_subdivide_says_what_is_wrong() {
    let fail = |object: &str| scene(object).expect_err("fails").message().to_owned();
    for bad in ["5", "1.5", "-1"] {
        assert_eq!(
            fail(&format!(r#""kind":"mesh","geometry":"box","subdivide":{bad}"#)),
            format!("Mesh: subdivide must be a whole number from 0 to 4, not {bad}")
        );
    }
    assert_eq!(
        fail(r#""kind":"mesh","geometry":"torus","subdivide":4"#),
        "Mesh: subdivide 4 would make 3932160 triangles; the limit is 500000"
    );
    assert_eq!(fail(r#""kind":"ring","subdivide":1"#), "Mesh: subdivide works on a Mesh only");
}
