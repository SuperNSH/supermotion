use std::{path::PathBuf, sync::Arc};

use nsh_media::{Backend, Hardware};
use serde_json::{Value, json};
use supermotion_3d::bake::Bake;

use super::{BAKES, Bakes, Request};
use crate::{Error, FrameRange, RenderJob, Renderer, assets::AssetResolver, render};

fn bake(spec: &Value, fps: f64, frames: u32) -> Result<(Arc<Bake>, Vec<u8>), Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
    let request = Request { name: "pile", spec, fps, frames };
    let baked = Bakes::new(1 << 30).get(&request, &assets, dir.path(), &|| false)?;
    let file = std::fs::read(dir.path().join(BAKES).join(format!("{}.smbake", baked.key))).expect("the bake file");
    Ok((baked.bake, file))
}

fn physics(mut spec: Value, frames: u32) -> Arc<Bake> {
    spec["kind"] = json!("physics");
    bake(&spec, 30.0, frames).expect("bakes").0
}

fn pose(bake: &Bake, name: &str, item: u32, frame: u32) -> Option<([f32; 3], [f32; 4])> {
    let track = bake.track(name).expect("a track");
    bake.pose(track, item, f64::from(frame)).map(|pose| (pose.position, pose.rotation))
}

fn position(bake: &Bake, name: &str, item: u32, frame: u32) -> [f32; 3] {
    pose(bake, name, item, frame).expect("a pose").0
}

fn close(actual: f32, expected: f32, within: f32) {
    assert!((actual - expected).abs() <= within, "{actual} is not within {within} of {expected}");
}

#[test]
fn a_dropped_body_of_every_shape_rests_on_the_ground() {
    let cube: Vec<[f32; 3]> =
        (0..8).map(|corner| [0, 1, 2].map(|axis| if corner >> axis & 1 == 1 { 0.25 } else { -0.25 })).collect();
    let bake = physics(
        json!({ "ground": true, "bodies": {
            "box": { "shape": "box", "size": [0.4, 0.4, 0.4], "positions": [[0, 1, 0]] },
            "sphere": { "shape": "sphere", "radius": 0.3, "positions": [3, 1, 0] },
            "capsule": { "shape": "capsule", "radius": 0.2, "height": 0.6, "positions": [6, 1, 0] },
            "cylinder": { "shape": "cylinder", "radius": 0.3, "height": 0.8, "positions": [9, 1, 0] },
            "cone": { "shape": "cone", "radius": 0.3, "height": 0.8, "positions": [12, 1, 0] },
            "hull": { "shape": "hull", "points": cube, "positions": [15, 1, 0] },
        }}),
        90,
    );
    for (name, rest) in
        [("box", 0.2), ("sphere", 0.3), ("capsule", 0.5), ("cylinder", 0.4), ("cone", 0.4), ("hull", 0.25)]
    {
        close(position(&bake, name, 0, 89)[1], rest, 0.01);
    }
    let track = |name: &str| bake.track(name).expect("a track").clone();
    assert_eq!(track("box").scale, Some(vec![[0.4, 0.4, 0.4]]));
    assert_eq!(track("sphere").scale, Some(vec![[0.3, 0.3, 0.3]]));
    assert_eq!(track("capsule").scale, None);
    assert_eq!(track("box").names, ["box[0]"]);
}

#[test]
fn velocity_spin_rotation_and_a_fixed_body_without_gravity() {
    let bake = physics(
        json!({ "gravity": [0, 0, 0], "bodies": {
            "moving": { "shape": "sphere", "radius": 0.1, "positions": [[0, 0, 0], [0, 5, 0]], "velocity": [2, 0, 0] },
            "spinning": { "shape": "box", "size": [1, 1, 1], "positions": [0, 10, 0], "spin": [0, 0, 90] },
            "still": { "shape": "box", "size": [1, 1, 1], "positions": [0, -10, 0], "type": "fixed",
                       "rotations": [90, 90, 0] },
        }}),
        31,
    );
    close(position(&bake, "moving", 0, 30)[0], 2.0, 0.001);
    close(position(&bake, "moving", 1, 30)[0], 2.0, 0.001);
    let (_, turned) = pose(&bake, "spinning", 0, 30).expect("a pose");
    for (actual, expected) in
        turned.into_iter().zip([0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2])
    {
        close(actual, expected, 0.01);
    }
    let (at, rotated) = pose(&bake, "still", 0, 30).expect("a pose");
    assert_eq!(at, [0.0, -10.0, 0.0]);
    for (actual, expected) in rotated.into_iter().zip([0.5, 0.5, -0.5, 0.5]) {
        close(actual, expected, 0.0001);
    }
}

#[test]
fn friction_and_restitution_change_what_happens() {
    let slide = |friction: f64| {
        let bake = physics(
            json!({ "ground": true, "bodies": { "a": {
                "shape": "box", "size": [1, 0.2, 1], "positions": [0, 0.1, 0], "velocity": [4, 0, 0],
                "friction": friction } } }),
            30,
        );
        position(&bake, "a", 0, 29)[0]
    };
    assert!(slide(0.0) > slide(1.0) + 1.0);
    let bounce = |restitution: f64| {
        let bake = physics(
            json!({ "ground": true, "bodies": { "a": {
                "shape": "sphere", "radius": 0.2, "positions": [0, 2, 0], "restitution": restitution } } }),
            45,
        );
        (25..45).map(|frame| position(&bake, "a", 0, frame)[1]).fold(0.0, f32::max)
    };
    assert!(bounce(1.0) > bounce(0.0) + 0.2);
}

#[test]
fn a_heavier_body_pushes_a_lighter_one_further() {
    let hit = |density: f64| {
        let bake = physics(
            json!({ "gravity": [0, 0, 0], "bodies": {
                "a": { "shape": "sphere", "radius": 0.5, "positions": [-2, 0, 0], "velocity": [4, 0, 0],
                       "density": density },
                "b": { "shape": "sphere", "radius": 0.5, "positions": [0, 0, 0] },
            }}),
            30,
        );
        position(&bake, "b", 0, 29)[0]
    };
    assert!(hit(10.0) > hit(0.1) + 0.5);
}

#[test]
fn ccd_stops_a_fast_body_passing_through_a_thin_moving_one() {
    let end = |ccd: bool| {
        let bake = physics(
            json!({ "gravity": [0, 0, 0], "stepsPerSecond": 60, "bodies": {
                "bullet": { "shape": "box", "size": [0.05, 0.05, 0.05], "positions": [-2.03, 0, 0],
                            "velocity": [80, 0, 0], "ccd": ccd },
                "wall": { "shape": "box", "size": [0.02, 2, 2], "positions": [0, 0, 0], "density": 1000 },
            }}),
            16,
        );
        position(&bake, "bullet", 0, 15)[0]
    };
    assert!(end(false) > 1.0, "{}", end(false));
    assert!(end(true) < 0.0, "{}", end(true));
}

#[test]
fn a_body_is_held_out_until_its_start_frame() {
    let bake = physics(
        json!({ "ground": true, "bodies": { "a": {
            "shape": "box", "size": [1, 1, 1], "positions": [[0, 3, 0], [0, 3, 0]], "start": [0, 45] } } }),
        60,
    );
    assert_eq!(pose(&bake, "a", 1, 44), None);
    assert_eq!(position(&bake, "a", 1, 45), [0.0, 3.0, 0.0]);
    assert!(position(&bake, "a", 1, 50)[1] < 3.0);
    close(position(&bake, "a", 0, 45)[1], 0.5, 0.01);
}

#[test]
fn the_motion_is_the_same_at_any_frame_rate() {
    let spec = json!({ "kind": "physics", "ground": true, "bodies": { "a": {
        "shape": "box", "size": [1, 1, 1], "positions": [0, 3, 0], "spin": [40, 0, 70] } } });
    let slow = bake(&spec, 30.0, 31).expect("bakes").0;
    let fast = bake(&spec, 60.0, 61).expect("bakes").0;
    let above = bake(&spec, 480.0, 481).expect("bakes").0;
    for frame in 0..=30 {
        assert_eq!(pose(&slow, "a", 0, frame), pose(&fast, "a", 0, frame * 2));
        assert_eq!(pose(&slow, "a", 0, frame), pose(&above, "a", 0, frame * 16));
    }
}

fn boxes(columns: u32, layers: u32) -> Vec<[f64; 3]> {
    (0..columns * columns * layers)
        .map(|item| {
            let (column, row, layer) = (item % columns, item / columns % columns, item / columns / columns);
            let shift = |by: u32| f64::from((item * by) % 13) * 0.01 - 0.06;
            [f64::from(column) * 0.45 + shift(7), 0.3 + f64::from(layer) * 0.5, f64::from(row) * 0.45 + shift(5)]
        })
        .collect()
}

#[test]
fn a_fixed_scene_bakes_the_committed_bytes_on_every_system() {
    let spec = json!({ "kind": "physics", "ground": true, "bodies": {
        "blocks": { "shape": "box", "size": [0.4, 0.4, 0.4], "positions": boxes(4, 4), "restitution": 0.1,
                    "rotations": [5, 10, 15] },
        "ball": { "shape": "sphere", "radius": 0.6, "positions": [-6, 1, 0.5], "velocity": [14, 0, 0],
                  "start": 15 },
    }});
    let (_, file) = bake(&spec, 30.0, 60).expect("bakes");
    assert_eq!(
        blake3::hash(&file).to_hex().as_str(),
        "5b0fe41fbf3a79c24556bbb399c6a5c5e79b15655e88406af945a011529df325"
    );
}

#[test]
fn a_spec_that_cannot_be_simulated_says_why() {
    let ball = |field: &str, value: Value| {
        let mut body = json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0] });
        body[field] = value;
        json!({ "bodies": { "ball": body } })
    };
    let many: Vec<[u32; 3]> = vec![[0, 0, 0]; 10_001];
    for (mut spec, message) in [
        (json!({}), "bodies is missing"),
        (json!({ "bodies": {} }), "bodies is empty"),
        (json!({ "bodies": 3 }), "bodies must be an object of body groups"),
        (json!({ "bodies": { "a": 1 } }), "bodies.a must be an object"),
        (
            json!({ "bodies": { "a": {} }, "gravty": 1 }),
            "gravty is not a field; it takes gravity, stepsPerSecond, ground, bodies",
        ),
        (json!({ "bodies": {}, "gravity": [0, 1] }), "gravity must be [x, y, z], got [0,1]"),
        (json!({ "bodies": {}, "stepsPerSecond": 30 }), "stepsPerSecond must be a whole number from 60 to 960, got 30"),
        (json!({ "bodies": {}, "ground": 1 }), "ground must be true or false, got 1"),
        (
            ball("shape", json!("torus")),
            "bodies.ball.shape must be box, sphere, capsule, cylinder, cone or hull, got \"torus\"",
        ),
        (ball("radius", json!(-1)), "bodies.ball.radius must be above 0, got -1"),
        (ball("size", json!([1, 1, 1])), "bodies.ball.size is not a field of a sphere"),
        (ball("positions", Value::Null), "bodies.ball.positions is missing"),
        (ball("positions", json!([])), "bodies.ball.positions is empty"),
        (ball("positions", json!([[0, 0]])), "bodies.ball.positions[0] must be [x, y, z], got [0,0]"),
        (ball("velocity", json!([[0, 0, 0], [0, 0, 0]])), "bodies.ball.velocity has 2 values for 1 bodies"),
        (ball("type", json!("kinematic")), "bodies.ball.type must be dynamic or fixed, got \"kinematic\""),
        (ball("density", json!(0)), "bodies.ball.density must be above 0, got 0"),
        (ball("friction", json!(-0.5)), "bodies.ball.friction must be 0 or more, got -0.5"),
        (ball("restitution", json!("a")), "bodies.ball.restitution must be 0 or more, got \"a\""),
        (ball("start", json!(1.5)), "bodies.ball.start must be a whole frame from 0, got 1.5"),
        (ball("ccd", json!("yes")), "bodies.ball.ccd must be true or false, got \"yes\""),
        (
            json!({ "bodies": { "a": { "shape": "box", "size": [1, 0, 1], "positions": [0, 0, 0] } } }),
            "bodies.a.size must be three numbers above 0, got [1,0,1]",
        ),
        (
            json!({ "bodies": { "a": { "shape": "hull", "points": [[0, 0, 0], [1, 0, 0]], "positions": [0, 0, 0] } } }),
            "bodies.a.points do not enclose a volume",
        ),
        (ball("positions", json!(many)), "10001 bodies; the limit is 10000"),
        (
            ball("spin", json!([3e38, 0, 0])),
            "body ball[0] left the finite range at 0.0 s; lower the speed or raise stepsPerSecond",
        ),
    ] {
        spec["kind"] = json!("physics");
        let error = bake(&spec, 30.0, 30).expect_err(message).to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}

#[test]
fn a_bake_too_large_to_save_is_refused_before_it_runs() {
    let spec = json!({ "kind": "physics", "bodies": {
        "a": { "shape": "sphere", "radius": 1, "positions": vec![[0, 0, 0]; 10_000] } } });
    assert_eq!(
        bake(&spec, 30.0, 3000).expect_err("too large").to_string(),
        "ERR_MOTION_INVALID: physics: 10000 bodies over 3000 frames is over the 512 MiB limit: lower the count or the duration"
    );
}

#[test]
fn a_pile_of_500_boxes_renders_the_same_at_1_and_8_workers() {
    let hashes = |workers: usize| {
        let dir = tempfile::tempdir().expect("a temp dir");
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bake/pile.tsx");
        let list = dir.path().join("hashes.txt");
        let mut job = RenderJob::new(fixture, dir.path().join("out.mp4"));
        job.composition = Some("pile".to_owned());
        job.hardware = Hardware::Software;
        job.backend = Backend::Ffmpeg;
        job.renderer = Renderer::Cpu;
        job.frame_hashes = Some(list.clone());
        job.concurrency = Some(workers);
        job.frames = Some(FrameRange::new(0, 44).expect("a range").into());
        render(&job, |_| {}).expect("renders");
        std::fs::read_to_string(list).expect("hashes").lines().map(str::to_owned).collect::<Vec<_>>()
    };
    let one = hashes(1);
    assert_eq!(one.len(), 45);
    assert_ne!(one[0], one[44], "the boxes fall");
    assert_eq!(hashes(8), one);
}
