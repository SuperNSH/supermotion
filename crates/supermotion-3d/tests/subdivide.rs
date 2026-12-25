use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use glam::{Mat4, Vec3};
use serde_json::json;
use supermotion_3d::{
    Assets, Mesh, ModelAsset, ModelPart, Object, Posing, Result, Scene, Texture, load_gltf_asset, parse_scene,
};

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

struct Card(Mesh);

impl Assets for Card {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Ok(Arc::new(vec![ModelPart { mesh: Arc::new(self.0.clone()), ..ModelPart::default() }]))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Files.texture("")
    }
}

fn card(cells: u32, sides: usize, copies: bool) -> Mesh {
    let points = cells + 1;
    let mut mesh = Mesh::default();
    for _ in 0..if copies { sides } else { 1 } {
        for at in 0..points * points {
            let [x, y] = [at % points, at / points].map(|step| step as f32 / cells as f32 - 0.5);
            mesh.positions.push(Vec3::new(x, y, 0.0));
            mesh.normals.push(Vec3::Z);
        }
    }
    for side in 0..sides as u32 {
        let base = if copies { side * points * points } else { 0 };
        for cell in 0..cells * cells {
            let a = base + cell % cells + cell / cells * points;
            let mut ring = [a, a + 1, a + 1 + points, a + points];
            if side == 1 {
                ring.reverse();
            }
            let [a, b, c, d] = ring;
            mesh.indices.extend([a, b, c, a, c, d]);
        }
    }
    mesh
}

#[test]
fn a_two_sided_card_keeps_its_size_and_both_faces() -> Result<()> {
    let extent = |mesh: &Mesh| mesh.positions.iter().fold(0.0f32, |most, at| most.max(at.x.abs()));
    for (cells, copies) in [(1, false), (1, true), (3, false), (3, true)] {
        let object = format!(r#"{{{HEAD},"objects":[{{"kind":"model","src":"card.glb","subdivide":2}}]}}"#);
        let one = parse_scene(&object, &mut Card(card(cells, 1, copies)))?;
        let two = parse_scene(&object, &mut Card(card(cells, 2, copies)))?;
        let (one, two) = (mesh_of(&one, 0), mesh_of(&two, 0));
        two.check()?;
        assert!((extent(two) - extent(one)).abs() < 1e-6, "{cells} {copies}: {} is not {}", extent(two), extent(one));
        let facing = |sign: f32| {
            two.indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|triangle| {
                    let [a, b, c] = triangle.map(|corner| two.positions[corner as usize]);
                    (b - a).cross(c - a).z * sign > 0.0
                        && triangle.iter().all(|&corner| two.normals[corner as usize].z * sign > 0.99)
                })
                .count()
        };
        assert_eq!([facing(1.0), facing(-1.0)], [one.triangle_count(); 2], "{cells} {copies}");
    }
    Ok(())
}

fn lips(gap: f32, travel: f32) -> ModelAsset {
    let low = [[0.0, -1.0], [1.0, -1.0], [1.0, -gap], [0.0, -gap]];
    let high = [[0.0, gap], [1.0, gap], [1.0, 1.0], [0.0, 1.0]];
    let moved = [0.0, 0.0, travel, travel, -travel, -travel, 0.0, 0.0];
    let mut bytes: Vec<u8> = Vec::new();
    let mut put = |values: [f32; 3]| bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    low.iter().chain(&high).for_each(|&[x, y]| put([x, y, 0.0]));
    moved.iter().for_each(|&y| put([0.0, y, 0.0]));
    let indices = [0u8, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7];
    bytes.extend(indices);
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let view = |offset: usize, length: usize| json!({"buffer": 0, "byteOffset": offset, "byteLength": length});
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 2, "targets": [{"POSITION": 1}]}]}],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len()}],
        "bufferViews": [view(0, 96), view(96, 96), view(192, 12)],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3", "min": [0, -1, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 8, "type": "VEC3", "min": [0, -1, 0], "max": [0, 1, 0]},
            {"bufferView": 2, "componentType": 5121, "count": 12, "type": "SCALAR"},
        ],
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the lips")
}

fn smoothed_lips(model: ModelAsset, weight: f32) -> Result<Vec<Vec3>> {
    let parts = model.pose(&Posing { morphs: &[("0".to_owned(), weight)], ..Posing::default() })?;
    let object = format!(r#"{{{HEAD},"objects":[{{"kind":"model","src":"lips.glb","subdivide":3}}]}}"#);
    struct Posed(Vec<ModelPart>);
    impl Assets for Posed {
        fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
            Ok(Arc::new(self.0.clone()))
        }

        fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
            Files.texture("")
        }
    }
    Ok(mesh_of(&parse_scene(&object, &mut Posed(parts))?, 0).positions.clone())
}

#[test]
fn a_smoothed_surface_does_not_pop_when_a_morph_brings_points_together() -> Result<()> {
    for (gap, travel, near, far) in [(0.3, 0.3, 0.999, 1.0), (0.0, -0.3, 0.001, 0.0)] {
        let near = smoothed_lips(lips(gap, travel), near)?;
        let far = smoothed_lips(lips(gap, travel), far)?;
        assert_eq!(near.len(), far.len());
        let moved = near.iter().zip(&far).fold(0.0f32, |most, (a, b)| most.max(a.distance(*b)));
        assert!(moved < 0.01, "gap {gap}: the surface jumps {moved}");
    }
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
