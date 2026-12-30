use std::sync::Arc;

use glam::{Quat, Vec3};
use serde_json::{Value, json};
use supermotion_3d::{
    ClipLayer, ModelAsset, NodeLocal, NodePoses, Posing, Selector, bake::Bake, load_model_asset_with,
};

use super::{BAKES, Bakes, Request, puppet::find};
use crate::{Error, assets::AssetResolver};

const PUPPET: &str = include_str!("../../tests/fixtures/bake/puppet.gltf");
const HAIR: [&str; 4] = ["Hair_01", "Hair_02", "Hair_03", "Hair_04"];

pub(super) fn bake(spec: &Value, frames: u32) -> Result<(Arc<Bake>, Vec<u8>), Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("puppet.gltf"), PUPPET).expect("writes the model");
    let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
    let request = Request { name: "mia", spec, fps: 30.0, frames };
    let baked = Bakes::new(1 << 30).get(&request, &assets, dir.path(), &|| false)?;
    let file = std::fs::read(dir.path().join(BAKES).join(format!("{}.smbake", baked.key))).expect("the bake file");
    Ok((baked.bake, file))
}

pub(super) fn puppet() -> ModelAsset {
    let asset = load_model_asset_with(PUPPET.as_bytes(), &mut |name| {
        Err(supermotion_3d::Error::new(format!("no file {name}")))
    });
    asset.expect("the model loads")
}

pub(super) fn posed(asset: &ModelAsset, clip: Option<&str>, frame: u32, bake: Option<(&Bake, &str)>) -> NodePoses {
    let seconds = (f64::from(frame) / 30.0) as f32;
    let layers: Vec<_> = clip.map(|clip| ClipLayer::new(Selector::Name(clip), seconds, true)).into_iter().collect();
    let mut baked = Vec::new();
    if let Some((bake, track)) = bake {
        let track = bake.track(track).expect("a track of nodes");
        for (item, name) in (0..).zip(&track.names) {
            let pose = bake.pose(track, item, f64::from(frame)).expect("a pose");
            baked.push(NodeLocal {
                name: name.clone(),
                position: Vec3::from_array(pose.position),
                rotation: Quat::from_array(pose.rotation),
            });
        }
    }
    asset.node_poses(&Posing { layers: &layers, baked: &baked, ..Posing::default() }).expect("poses")
}

pub(super) fn place(asset: &ModelAsset, poses: &NodePoses, name: &str) -> Vec3 {
    poses.world[find(asset, name).expect("a node")].w_axis.truncate()
}

fn hair(more: Value) -> Value {
    let mut spec = json!({
        "kind": "springs", "model": "puppet.gltf", "clips": [{ "clip": "Still" }],
        "chains": { "tail": { "from": "Hair_01", "to": "Hair_04", "stiffness": 0.35, "damping": 0.5, "gravity": 0.3,
                              "radius": 0.02 } },
    });
    for (key, value) in more.as_object().expect("fields") {
        spec[key] = value.clone();
    }
    spec
}

fn sidestep() -> Value {
    json!([{ "frame": 10, "position": [0, 0, 0] }, { "frame": 16, "position": [0.6, 0, 0] }])
}

fn stepped(frame: u32) -> Vec3 {
    Vec3::X * 0.6 * ((frame as f32 - 10.0) / 6.0).clamp(0.0, 1.0)
}

#[test]
fn springs_rest() {
    let level = hair(json!({ "colliders": ["Head"], "clips": [] }));
    let mut tilted = hair(json!({ "colliders": ["Head"] }));
    tilted["chains"]["tail"]["gravity"] = json!(0);
    let asset = puppet();
    for (spec, name) in [(level, None), (tilted, Some("Still"))] {
        let (bake, _) = bake(&spec, 90).expect("bakes");
        assert_eq!(bake.track("nodes").expect("a track").names, HAIR[..3]);
        for frame in 0..90 {
            let clip = posed(&asset, name, frame, None);
            let sprung = posed(&asset, name, frame, Some((&bake, "nodes")));
            for hair in HAIR {
                let node = find(&asset, hair).expect("a node");
                assert!(sprung.world[node].abs_diff_eq(clip.world[node], 1e-3), "{hair} of {name:?} at {frame}");
            }
        }
    }
}

#[test]
fn hair_hangs_down_when_the_head_tilts() {
    let (bake, _) = bake(&hair(json!({ "at": { "rotation": [0, 0, 60] } })), 1).expect("bakes");
    let asset = puppet();
    let tilt = Quat::from_rotation_z(60.0_f32.to_radians());
    let tip = |poses: &NodePoses| (tilt * place(&asset, poses, "Hair_04")).y;
    let hung = tip(&posed(&asset, Some("Still"), 0, Some((&bake, "nodes"))));
    let stiff = tip(&posed(&asset, Some("Still"), 0, None));
    assert!(hung < stiff - 0.01, "the tip hangs at {hung}, a stiff one at {stiff}");
}

#[test]
fn springs_lag() {
    let (bake, _) = bake(&hair(json!({ "path": sidestep() })), 120).expect("bakes");
    let asset = puppet();
    let behind = |frame: u32| {
        let poses = posed(&asset, Some("Still"), frame, Some((&bake, "nodes")));
        place(&asset, &poses, "Hair_04").x - place(&asset, &poses, "Hair_01").x
    };
    assert!(behind(9).abs() < 1e-3, "it hangs still before the step");
    let lagging = (11..=16).filter(|frame| behind(*frame) < -0.01).count();
    assert!(lagging >= 3, "the tip trails for {lagging} frames");
    let passed = (17..60).map(behind).fold(f32::MIN, f32::max);
    assert!(passed > 0.005, "the tip swings past the root, got {passed}");
    assert!((110..120).all(|frame| behind(frame).abs() < 1e-3), "it settles");
}

#[test]
fn springs_collide() {
    let nearest = |more: Value, apart: &dyn Fn(Vec3) -> f32| {
        let mut fields = json!({ "path": sidestep() });
        for (key, value) in more.as_object().expect("fields") {
            fields[key] = value.clone();
        }
        let (bake, _) = bake(&hair(fields), 60).expect("bakes");
        let asset = puppet();
        let mut nearest = f32::MAX;
        for frame in 0..60 {
            let poses = posed(&asset, Some("Still"), frame, Some((&bake, "nodes")));
            for name in &HAIR[1..] {
                nearest = nearest.min(apart(place(&asset, &poses, name) + stepped(frame)));
            }
        }
        nearest
    };
    let ball = Vec3::new(0.75, 1.42, -0.2);
    let to_ball = |point: Vec3| point.distance(ball) - 0.12;
    let to_post = |point: Vec3| point.with_y(0.0).distance(ball.with_y(0.0)) - 0.12;
    let to_wall = |point: Vec3| 0.63 - point.x;
    let cases: [(Value, &dyn Fn(Vec3) -> f32); 3] = [
        (json!({ "position": ball.to_array(), "radius": 0.1 }), &to_ball),
        (json!({ "from": [0.75, 1, -0.2], "to": [0.75, 2, -0.2], "radius": 0.1 }), &to_post),
        (json!({ "normal": [-1, 0, 0], "distance": -0.65 }), &to_wall),
    ];
    for (collider, apart) in cases {
        let free = nearest(json!({}), apart);
        assert!(free < -0.005, "without {collider} the hair gets to {free}");
        let kept = nearest(json!({ "colliders": [collider] }), apart);
        assert!(kept > -1e-3, "{collider} lets the hair in by {kept}");
    }
}

#[test]
fn a_cone_limit_holds_the_hair_near_its_pose() {
    let widest = |limit: Value| {
        let mut spec = hair(json!({ "path": sidestep() }));
        spec["chains"]["tail"]["limit"] = limit;
        let (bake, _) = bake(&spec, 40).expect("bakes");
        let asset = puppet();
        let clip = posed(&asset, Some("Still"), 0, None);
        let node = find(&asset, "Hair_01").expect("a node");
        let turn = |poses: &NodePoses| poses.local[node].to_scale_rotation_translation().1;
        let sprung = (0..40).map(|frame| turn(&posed(&asset, Some("Still"), frame, Some((&bake, "nodes")))));
        sprung.map(|sprung| turn(&clip).angle_between(sprung).to_degrees()).fold(0.0, f32::max)
    };
    assert!(widest(json!(180)) > 6.0);
    assert!(widest(json!(5)) < 5.1);
}

#[test]
fn springs_bake_the_same_bytes_every_time() {
    let spec = hair(json!({ "path": sidestep(), "clips": [{ "clip": "Wave" }], "colliders": ["Head", "LeftArm"],
        "wind": [{ "type": "noise", "scale": 0.7, "strength": 3, "speed": 0.8, "seed": "gust" }] }));
    let first = bake(&spec, 45).expect("bakes").1;
    assert_eq!(bake(&spec, 45).expect("bakes").1, first);
}

#[test]
fn a_chain_that_cannot_be_solved_says_why() {
    let refusal = |spec: Value| bake(&spec, 2).expect_err("refused").to_string();
    let refused = |why: &str| format!("ERR_MOTION_INVALID: springs: {why}");
    let chain = |chain: Value| hair(json!({ "chains": { "tail": chain } }));
    for (spec, why) in [
        (chain(json!({ "from": "Tail" })), "chains.tail.from: the model has no node \"Tail\""),
        (chain(json!({ "from": "Hair_01" })), "chains.tail branches at \"Hair_01\"; name its last node with to"),
        (chain(json!({ "from": "Hair_04" })), "chains.tail is one node; give it a tail, its length in metres"),
        (
            chain(json!({ "from": "Hair_04", "to": "Hair_01" })),
            "chains.tail.to is not under chains.tail.from in the model",
        ),
        (
            chain(json!({ "from": "Hair_04", "tail": 0.1, "stiffness": 2 })),
            "chains.tail.stiffness must be from 0 to 1, got 2",
        ),
        (hair(json!({ "colliders": ["Hat"] })), "colliders[0]: the model has no node \"Hat\""),
        (hair(json!({ "chains": {} })), "chains must be an object of chains, such as { tail: { from: \"Hair_01\" } }"),
    ] {
        assert_eq!(refusal(spec), refused(why));
    }
}
