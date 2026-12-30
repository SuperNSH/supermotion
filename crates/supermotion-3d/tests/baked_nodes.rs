use std::sync::Arc;

use glam::{Quat, Vec3};
use supermotion_3d::bake::{Bake, BakeData, TrackData, Values, encode};
use supermotion_3d::{
    Assets, ModelAsset, ModelPart, NodeLocal, Object, Posing, Result, Texture, load_model_asset_with, parse_scene,
};

struct Held {
    model: Arc<ModelAsset>,
    bake: Arc<Bake>,
}

impl Assets for Held {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        self.model.evaluate(None, 0.0, false).map(Arc::new)
    }

    fn model_asset(&mut self, _src: &str) -> Result<Option<Arc<ModelAsset>>> {
        Ok(Some(self.model.clone()))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }

    fn bake(&mut self, _key: &str) -> Result<Arc<Bake>> {
        Ok(self.bake.clone())
    }
}

fn model() -> ModelAsset {
    let cube = include_str!("fixtures/cube.gltf");
    let named = cube.replacen(r#""mesh": 0"#, r#""mesh": 0, "name": "Box", "scale": [2, 2, 2]"#, 1);
    let asset =
        load_model_asset_with(named.as_bytes(), &mut |name| Err(supermotion_3d::Error::new(format!("no file {name}"))));
    asset.expect("the model loads")
}

fn held(names: &[&str]) -> Held {
    let track = |name: &str, names: Vec<String>| TrackData {
        name: name.to_owned(),
        items: 1,
        values: Values::Pose(vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
        names,
        scale: None,
        start: None,
    };
    let data = BakeData {
        kind: "springs".to_owned(),
        frames: 2,
        fps: 30.0,
        tracks: vec![
            track("nodes", names.iter().map(|name| (*name).to_owned()).collect()),
            track("unnamed", Vec::new()),
        ],
        events: Vec::new(),
        event_kinds: Vec::new(),
        event_names: Vec::new(),
    };
    let bake = Bake::decode(encode(&data).expect("encodes")).expect("decodes");
    Held { model: Arc::new(model()), bake: Arc::new(bake) }
}

fn placed(names: &[&str], nodes: &str) -> Result<Vec3> {
    let object = format!(r#"{{"kind":"model","src":"box.gltf","nodes":{nodes}}}"#);
    let camera = r#""camera":{"position":[0,0,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}"#;
    let scene = parse_scene(&format!(r#"{{{camera},"objects":[{object}]}}"#), &mut held(names))?;
    match scene.objects.first() {
        Some(Object::Mesh { matrix, .. }) => Ok(matrix.transform_point3(Vec3::ZERO)),
        _ => panic!("the model draws one mesh"),
    }
}

#[test]
fn a_baked_node_is_placed_in_its_parent_and_keeps_its_scale() {
    let asset = model();
    let baked = [NodeLocal { name: "Box".to_owned(), position: Vec3::Y, rotation: Quat::from_rotation_z(1.0) }];
    let poses = asset.node_poses(&Posing { baked: &baked, ..Posing::default() }).expect("poses");
    let node = asset.node_order().iter().copied().find(|&node| asset.node_name(node) == Some("Box")).expect("a node");
    let (scale, turn, at) = poses.local[node].to_scale_rotation_translation();
    assert!(scale.abs_diff_eq(Vec3::splat(2.0), 1e-5), "{scale}");
    assert!(turn.angle_between(Quat::from_rotation_z(1.0)) < 1e-3);
    assert_eq!(at, Vec3::Y);
}

#[test]
fn a_model_reads_its_nodes_from_a_bake_between_two_frames() {
    let at = placed(&["Box"], r#"{"key":"k","track":"nodes","at":0.5}"#).expect("parses");
    assert!(at.abs_diff_eq(Vec3::X * 2.0, 1e-5), "{at}");
}

#[test]
fn nodes_that_cannot_be_read_say_why() {
    for (names, nodes, why) in [
        (["Hat"], r#"{"key":"k","track":"nodes","at":0}"#, r#"model nodes: the model has no node "Hat""#),
        (["Box"], r#"{"key":"k","track":"gone","at":0}"#, r#"the bake has no track "gone""#),
        (["Box"], r#"{"key":"k","track":"unnamed","at":0}"#, r#"track "unnamed" does not name the nodes it moves"#),
    ] {
        let error = placed(&names, nodes).expect_err(nodes);
        assert!(error.message().contains(why), "{}", error.message());
    }
}
