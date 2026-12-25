use std::sync::Arc;

use base64::Engine as _;
use glam::{Mat4, Vec2, Vec3, Vec4};
use serde_json::{Value, json};
use supermotion_3d::bake::{Bake, BakeData, TrackData, Values, encode};
use supermotion_3d::{
    Assets, Mesh, ModelAsset, ModelPart, Object, Result, Scene, Texture, load_gltf_asset, parse_scene, render,
};

const HEAD: &str = r#""camera":{"position":[0,0,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio""#;

struct Files;

fn quad() -> Mesh {
    let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)];
    let mut mesh = Mesh::default();
    mesh.positions = corners.map(|(x, y)| Vec3::new(x, y, 0.0)).to_vec();
    mesh.normals = vec![Vec3::Z; 4];
    mesh.uvs = corners.map(|(x, y)| Vec2::new(x + 0.5, 0.5 - y)).to_vec();
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    mesh
}

fn arm() -> ModelAsset {
    let mut bytes: Vec<u8> = Vec::new();
    for point in [Vec3::X * 2.0, Vec3::X, Vec3::ZERO] {
        bytes.extend(point.to_array().iter().flat_map(|value| value.to_le_bytes()));
    }
    bytes.extend([2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    for _ in 0..3 {
        bytes.extend([1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()));
    }
    for bone in 0..3 {
        let inverse = Mat4::from_translation(Vec3::X * -(bone as f32)).to_cols_array();
        bytes.extend(inverse.iter().flat_map(|value| value.to_le_bytes()));
    }
    for point in [Vec3::Z, Vec3::Z, Vec3::Z] {
        bytes.extend(point.to_array().iter().flat_map(|value| value.to_le_bytes()));
    }
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let view = |offset: usize, length: usize| json!({"buffer": 0, "byteOffset": offset, "byteLength": length});
    let accessor = |view: usize, component: u32, count: usize, kind: &str| json!({"bufferView": view, "componentType": component, "count": count, "type": kind});
    let ranged = |mut held: Value, min: [f32; 3], max: [f32; 3]| {
        held["min"] = json!(min);
        held["max"] = json!(max);
        held
    };
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 3]}],
        "nodes": [
            {"name": "Shoulder", "children": [1]},
            {"name": "Elbow", "translation": [1, 0, 0], "children": [2]},
            {"name": "Hand", "translation": [1, 0, 0]},
            {"mesh": 0, "skin": 0},
        ],
        "skins": [{"joints": [0, 1, 2], "inverseBindMatrices": 3}],
        "materials": [{"name": "Paint"}],
        "meshes": [{
            "extras": {"targetNames": ["Lift"]},
            "primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}, "targets": [{"POSITION": 4}], "material": 0}],
        }],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len()}],
        "bufferViews": [view(0, 36), view(36, 12), view(48, 48), view(96, 192), view(288, 36)],
        "accessors": [
            ranged(accessor(0, 5126, 3, "VEC3"), [0.0; 3], [2.0, 0.0, 0.0]),
            accessor(1, 5121, 3, "VEC4"),
            accessor(2, 5126, 3, "VEC4"),
            accessor(3, 5126, 3, "MAT4"),
            ranged(accessor(4, 5126, 3, "VEC3"), [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
        ],
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the arm")
}

impl Assets for Files {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        let part =
            ModelPart { mesh: Arc::new(quad()), matrix: Mat4::from_translation(Vec3::X), ..ModelPart::default() };
        Ok(Arc::new(vec![part]))
    }

    fn model_asset(&mut self, src: &str) -> Result<Option<Arc<ModelAsset>>> {
        Ok((src == "arm.glb").then(|| Arc::new(arm())))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        let texels = [[0, 0, 0, 255], [255, 255, 255, 255], [255, 255, 255, 255], [0, 0, 0, 255]].concat();
        Ok(Arc::new(Texture::from_srgb_rgba8(2, 2, &texels)?))
    }

    fn bake(&mut self, _key: &str) -> Result<Arc<Bake>> {
        let data = BakeData {
            kind: "lines".to_owned(),
            frames: 1,
            fps: 30.0,
            tracks: vec![TrackData {
                name: "blocks".to_owned(),
                items: 1,
                values: Values::Pose(vec![-1.0, -0.5, 0.0, 0.0, 0.0, 0.0, 1.0]),
                names: Vec::new(),
                scale: None,
                start: None,
            }],
            events: Vec::new(),
            event_kinds: Vec::new(),
            event_names: Vec::new(),
        };
        Ok(Arc::new(Bake::decode(encode(&data)?)?))
    }
}

fn scene(object: &str) -> Result<Scene> {
    parse_scene(&format!(r#"{{{HEAD},"objects":[{{{object}}}]}}"#), &mut Files)
}

fn placed(x: f32, y: f32) -> String {
    format!("{:?}", Mat4::from_translation(Vec3::new(x, y, 0.0)).to_cols_array())
}

fn corners(scene: &Scene) -> Vec<Vec3> {
    match &scene.objects[0] {
        Object::Mesh { mesh, matrix, .. } => mesh.positions.iter().map(|&at| matrix.transform_point3(at)).collect(),
        _ => panic!("a mesh"),
    }
}

#[test]
fn reach_and_look_at_solve_where_a_baked_pose_puts_the_model() -> Result<()> {
    for solve in [
        r#""reach":[{"end":"Hand","target":[0,0.5,0],"weight":1}]"#,
        r#""lookAt":[{"node":"Shoulder","target":[0,2,0],"weight":1}]"#,
    ] {
        let model = format!(r#""kind":"model","src":"arm.glb",{solve}"#);
        let baked = scene(&format!(r#"{model},"baked":{{"key":"k","track":"blocks","item":0,"at":0}}"#))?;
        let written = scene(&format!(r#"{model},"matrix":{}"#, placed(-1.0, -0.5)))?;
        for (found, expected) in corners(&baked).into_iter().zip(corners(&written)) {
            assert!(found.distance(expected) < 1e-4, "{solve}: {found} is not {expected}");
        }
    }
    Ok(())
}

#[test]
fn reach_morph_weights_and_material_overrides_all_apply() -> Result<()> {
    let reaching = r#""kind":"model","src":"arm.glb","reach":[{"end":"Hand","target":[1,1,0],"weight":1}]"#;
    let posed = scene(&format!(
        r#"{reaching},"morphWeights":{{"Lift":0.5}},"materialOverrides":{{"Paint":{{"color":[1,0,0,1]}}}}"#
    ))?;
    for (lifted, flat) in corners(&posed).into_iter().zip(corners(&scene(reaching)?)) {
        assert!((lifted.distance(flat) - 0.5).abs() < 1e-4, "{lifted} is half a unit from {flat}");
    }
    assert!(corners(&scene(reaching)?)[0].distance(Vec3::new(1.0, 1.0, 0.0)) < 1e-4, "the hand reaches");
    let Object::Mesh { material, .. } = &posed.objects[0] else { panic!("a mesh") };
    assert_eq!(material.color, Vec4::new(1.0, 0.0, 0.0, 1.0));
    Ok(())
}

#[test]
fn a_decal_on_an_instanced_model_stays_on_the_part_it_was_laid_on() -> Result<()> {
    let turned = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let stuck = scene(&format!(
        r#""kind":"model","src":"card.glb","instances":{{"matrices":[{:?}]}},"decals":[{{"map":"a.png","matrix":{},"size":[0.4,0.4,0.2]}}]"#,
        turned.to_cols_array(),
        placed(1.0, 0.0),
    ))?;
    let centres: Vec<Vec3> = stuck
        .objects
        .iter()
        .map(|object| match object {
            Object::InstancedMesh { mesh, matrix, instances, .. } => {
                let points = mesh.positions.iter().copied();
                let (low, high) = points.fold((Vec3::MAX, Vec3::MIN), |(low, high), at| (low.min(at), high.max(at)));
                (*matrix * instances[0].matrix).transform_point3((low + high) / 2.0)
            }
            _ => panic!("instanced"),
        })
        .collect();
    assert_eq!(centres.len(), 2);
    assert!(centres[0].truncate().distance(centres[1].truncate()) < 1e-4, "{centres:?}");
    Ok(())
}

#[test]
fn decals_on_a_shape_that_cannot_hold_them_are_refused() {
    let decals = r#""decals":[{"map":"a.png","size":[1,1,1]}]"#;
    let shaded = r##""material":{"shader":{"wgsl":"fn shade_custom(i: CustomInput) -> vec4f { return vec4f(1.0); }","vertexWgsl":"fn displace_vertex(input: VertexInput) -> VertexOutput { return VertexOutput(input.position, input.normal); }"}}"##;
    for (object, expected) in [
        (format!(r#""kind":"water","component":"Water3D",{decals}"#), "Water3D: decals work on a Mesh only"),
        (format!(r#""kind":"mesh","geometry":"box",{shaded},{decals}"#), "a shaderMaterial that has vertexWgsl"),
    ] {
        let error = scene(&object).map(|_| ()).expect_err(&object);
        assert!(error.message().contains(expected), "{}", error.message());
    }
}

#[test]
fn the_normal_output_leaves_bump_maps_out() -> Result<()> {
    let quad = |material: &str| {
        let object = format!(r#"{{"kind":"mesh","geometry":"plane","args":[2,2],"material":{{{material}}}}}"#);
        parse_scene(&format!(r#"{{{HEAD},"output":"normal","objects":[{object}]}}"#), &mut Files)
    };
    let bumped = render(&quad(r#""bumpMap":"a.png","bumpScale":4"#)?, 64, 64, 1)?;
    assert_eq!(bumped.rgba, render(&quad("")?, 64, 64, 1)?.rgba);
    Ok(())
}

#[test]
fn triplanar_with_a_bump_map_needs_uvs_for_the_bumps() -> Result<()> {
    let material = |extra: &str| format!(r#""material":{{"projection":"triplanar","map":"a.png"{extra}}}"#);
    let bumps = r#","bumpMap":"a.png","bumpScale":4"#;
    let positions = r#""kind":"custom","component":"CustomMesh3D","positions":[[-1,-1,0],[1,-1,0],[0,1,0]]"#;
    for map in [bumps, r#","normalMap":"a.png""#] {
        let error = scene(&format!("{positions},{}", material(map))).map(|_| ()).expect_err(map);
        assert!(error.message().contains("CustomMesh3D: material bumpMap and normalMap follow UVs"), "{error:?}");
    }
    let unwrapped = format!(r#"{positions},"uvs":[[0,0],[1,0],[0.5,1]]"#);
    let smooth = render(&scene(&format!("{unwrapped},{}", material("")))?, 64, 64, 1)?;
    let bumped = render(&scene(&format!("{unwrapped},{}", material(bumps)))?, 64, 64, 1)?;
    assert_ne!(smooth.rgba, bumped.rgba);
    let model = scene(&format!(r#""kind":"model","src":"arm.glb","morphWeights":{{"Lift":0}},{}"#, material(bumps)));
    assert!(model.map(|_| ()).expect_err("a model without UVs").message().contains("follow UVs"));
    Ok(())
}
