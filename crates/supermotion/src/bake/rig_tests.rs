use std::path::PathBuf;

use glam::{Quat, Vec3};
use nsh_media::{Backend, Hardware};
use serde_json::{Value, json};
use supermotion_3d::{ModelAsset, bake::Bake};

use super::springs_tests::{bake, place, posed, puppet};
use crate::{FrameRange, RenderJob, Renderer, render};

const BONES: [(&str, &str, &str); 10] = [
    ("mia.Spine", "Spine", "Spine2"),
    ("mia.Spine2", "Spine2", "Head"),
    ("mia.LeftArm", "LeftArm", "LeftForeArm"),
    ("mia.LeftForeArm", "LeftForeArm", "LeftHand"),
    ("mia.RightArm", "RightArm", "RightForeArm"),
    ("mia.RightForeArm", "RightForeArm", "RightHand"),
    ("mia.LeftUpLeg", "LeftUpLeg", "LeftLeg"),
    ("mia.LeftLeg", "LeftLeg", "LeftFoot"),
    ("mia.RightUpLeg", "RightUpLeg", "RightLeg"),
    ("mia.RightLeg", "RightLeg", "RightFoot"),
];

fn scene(rig: Value, bodies: Value) -> Value {
    let mut mia = json!({ "rig": "puppet.gltf", "clips": [{ "clip": "Wave" }] });
    for (key, value) in rig.as_object().expect("fields") {
        mia[key] = value.clone();
    }
    let mut listed = bodies;
    listed["mia"] = mia;
    json!({ "kind": "physics", "ground": true, "bodies": listed })
}

fn body(bake: &Bake, name: &str, frame: u32) -> (Vec3, Quat) {
    let track = bake.track("mia").expect("a track of bones");
    let item = track.names.iter().position(|held| held == name).expect("a bone");
    let pose = bake.pose(track, item as u32, f64::from(frame)).expect("a pose");
    (Vec3::from_array(pose.position), Quat::from_array(pose.rotation))
}

fn ends(asset: &ModelAsset, bake: &Bake, bone: (&str, &str, &str), frame: u32) -> [Vec3; 2] {
    let rest = asset.node_poses(&supermotion_3d::Posing::default()).expect("poses");
    let half = place(asset, &rest, bone.1).distance(place(asset, &rest, bone.2)) / 2.0;
    let (at, turn) = body(bake, bone.0, frame);
    [at - turn * Vec3::Y * half, at + turn * Vec3::Y * half]
}

fn follows(bake: &Bake, mut frames: impl Iterator<Item = u32>) -> Option<u32> {
    let asset = puppet();
    frames.find(|&frame| {
        let clip = posed(&asset, Some("Wave"), frame, None);
        BONES.iter().any(|bone| {
            let [from, to] = ends(&asset, bake, *bone, frame);
            let off = from.distance(place(&asset, &clip, bone.1)).max(to.distance(place(&asset, &clip, bone.2)));
            off > 1e-4
        })
    })
}

#[test]
fn rig_matches_clip() {
    let (bake, _) = bake(&scene(json!({}), json!({})), 60).expect("bakes");
    assert_eq!(bake.track("mia").expect("a track").items, 16);
    assert_eq!(follows(&bake, 0..60), None);
}

#[test]
fn a_rig_stands_where_at_or_its_path_puts_it() {
    let moved = json!({ "clips": [{ "clip": "Still" }], "path": [{ "frame": 0, "position": [0, 0, 0] }, { "frame": 30, "position": [3, 0, 0], "rotation": [0, 90, 0] }],
                        "at": { "scale": 2 } });
    let (still, _) = bake(&scene(json!({ "clips": [{ "clip": "Still" }] }), json!({})), 2).expect("bakes");
    let (bake, _) = bake(&scene(moved, json!({})), 31).expect("bakes");
    let hand = body(&bake, "mia.LeftHand", 30).0;
    let clip = body(&still, "mia.LeftHand", 0).0;
    assert!(hand.z < -1.0, "the left hand of a rig that turned left points at -z, got {hand}");
    assert!(clip.x > 0.5);
}

#[test]
fn ragdoll_starts_smooth() {
    let (bake, _) = bake(&scene(json!({ "release": 20 }), json!({})), 120).expect("bakes");
    assert_eq!(follows(&bake, 0..21), None);
    let at = |name: &str, frame: u32| body(&bake, name, frame).0;
    for (name, ..) in BONES {
        let before = at(name, 20) - at(name, 19);
        let after = at(name, 21) - at(name, 20);
        assert!((after - before).length() < 0.03, "{name} goes from {before} to {after} a frame");
    }
    assert!(at("mia.Spine2", 119).y < 0.6, "it lies down, got {}", at("mia.Spine2", 119));
    let asset = puppet();
    for frame in 20..120 {
        for (upper, lower) in [(2, 3), (4, 5), (6, 7), (8, 9)] {
            let [upper, lower] = [upper, lower].map(|bone| ends(&asset, &bake, BONES[bone], frame));
            let gap = upper[1].distance(lower[0]);
            assert!(gap < 0.03, "a limb came apart by {gap} at {frame}");
        }
    }
}

#[test]
fn the_model_lies_where_its_ragdoll_does() {
    let (bake, _) = bake(&scene(json!({ "release": 10 }), json!({})), 60).expect("bakes");
    let asset = puppet();
    for frame in [5, 10, 25, 59] {
        let model = posed(&asset, Some("Wave"), frame, Some((&bake, "mia.nodes")));
        for bone in BONES {
            let [from, _] = ends(&asset, &bake, bone, frame);
            let off = from.distance(place(&asset, &model, bone.1));
            assert!(off < 0.06, "{} is {off} from its body at {frame}", bone.0);
        }
    }
}

#[test]
fn a_hit_lets_the_rig_go_and_pushes_it() {
    for (hitter, by) in [
        (
            json!({ "shape": "sphere", "radius": 0.15, "density": 60, "positions": [0, 1.35, 2], "velocity": [0, 1, -8] }),
            "ball",
        ),
        (
            json!({ "shape": "sphere", "radius": 0.15, "type": "kinematic",
                    "path": [{ "frame": 0, "position": [0, 1.35, 2] }, { "frame": 15, "position": [0, 1.35, -1] }] }),
            "fist",
        ),
    ] {
        let (bake, _) = bake(&scene(json!({ "release": { "hit": by } }), json!({ by: hitter })), 60).expect("bakes");
        let left = follows(&bake, 0..60).expect("it is let go");
        assert!((4..12).contains(&left), "{by} lets it go at {left}");
        let [before, after] = [left - 1, left + 4].map(|frame| body(&bake, "mia.Spine2", frame).0);
        assert!(after.z < before.z - 0.05, "{by} pushes it from {before} to {after}");
        assert!(body(&bake, "mia.Spine2", 59).0.y < 0.8);
    }
}

#[test]
fn a_weak_touch_does_not_let_the_rig_go() {
    let rig = json!({ "release": { "hit": "ball", "minStrength": 5 } });
    let ball = json!({ "shape": "sphere", "radius": 0.15, "positions": [0, 1.35, 1], "velocity": [0, 1, -2] });
    let (bake, _) = bake(&scene(rig, json!({ "ball": ball })), 45).expect("bakes");
    assert_eq!(follows(&bake, 0..45), None);
}

#[test]
fn a_fallen_rig_gets_up_into_the_clip() {
    let rise = json!({ "release": 10, "rise": { "after": 40, "frames": 15 } });
    let (bake, _) = bake(&scene(rise, json!({})), 90).expect("bakes");
    assert!(body(&bake, "mia.Spine2", 49).0.y < 0.9);
    assert_eq!(follows(&bake, 66..90), None);
    let steps =
        (49..66).map(|frame| body(&bake, "mia.Spine2", frame + 1).0.distance(body(&bake, "mia.Spine2", frame).0));
    let fastest = steps.fold(0.0, f32::max);
    assert!(fastest < 0.25, "it moves {fastest} in one frame");
}

#[test]
fn a_ragdoll_bakes_the_same_bytes_every_time() {
    let spec = scene(
        json!({ "release": { "hit": "ball" }, "rise": { "after": 60 } }),
        json!({ "ball": {
        "shape": "sphere", "radius": 0.15, "density": 60, "positions": [0, 1.35, 2], "velocity": [0, 1, -8] } }),
    );
    let first = bake(&spec, 120).expect("bakes").1;
    assert_eq!(bake(&spec, 120).expect("bakes").1, first);
}

#[test]
fn a_rig_that_cannot_be_built_says_why() {
    let refusal = |spec: Value| bake(&spec, 2).expect_err("refused").to_string();
    let refused = |why: &str| format!("ERR_MOTION_INVALID: physics: bodies.mia{why}");
    for (rig, why) in [
        (
            json!({ "shape": "box" }),
            ".shape is not a field; it takes rig, bones, thickness, release, rise, density, friction, restitution, drag, ccd, clips, at, path",
        ),
        (json!({ "bones": ["Tail"] }), ": the model has no node \"Tail\""),
        (json!({ "bones": ["LeftArm", "RightArm"] }), ": its bones hang from more than one root; list them in bones"),
        (json!({ "release": { "hit": "fist" } }), ": release.hit names \"fist\", which does not exist"),
        (json!({ "release": { "hit": "mia" } }), ": release.hit names the rig itself"),
        (json!({ "rise": { "after": 10 } }), ": rise needs release"),
    ] {
        assert_eq!(refusal(scene(rig, json!({}))), refused(why));
    }
}

#[test]
fn a_ragdoll_and_its_hair_render_the_same_at_1_and_4_workers() {
    let hashes = |composition: &str, workers: usize| {
        let dir = tempfile::tempdir().expect("a temp dir");
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bake");
        let fixture = dir.path().join("fallen.tsx");
        std::fs::copy(fixtures.join("fallen.tsx"), &fixture).expect("copies fixture");
        std::fs::copy(fixtures.join("puppet.gltf"), dir.path().join("puppet.gltf")).expect("copies model");
        let list = dir.path().join("hashes.txt");
        let mut job = RenderJob::new(fixture, dir.path().join("out.mp4"));
        job.composition = Some(composition.to_owned());
        job.hardware = Hardware::Software;
        job.backend = Backend::Ffmpeg;
        job.renderer = Renderer::Cpu;
        job.frame_hashes = Some(list.clone());
        job.concurrency = Some(workers);
        job.frames = Some(FrameRange::new(0, 44).expect("a range").into());
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(list).expect("hashes").lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let clip = hashes("clip", 1);
    for composition in ["fall", "hair"] {
        let one = hashes(composition, 1);
        assert_eq!(one.len(), 45);
        assert_ne!(one[44], clip[44], "{composition} moves the model");
        assert_eq!(hashes(composition, 4), one);
    }
}
