use std::{path::PathBuf, sync::Arc};

use nsh_media::{Backend, Hardware};
use serde_json::{Map, Value, json};
use supermotion_3d::bake::Bake;

use super::{BAKES, Bakes, Request};
use crate::{Error, FrameRange, RenderJob, Renderer, assets::AssetResolver, render};

pub(super) fn bake(spec: &Value, fps: f64, frames: u32) -> Result<(Arc<Bake>, Vec<u8>), Error> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
    let request = Request { name: "pile", spec, fps, frames };
    let baked = Bakes::new(1 << 30).get(&request, &assets, dir.path(), &|| false)?;
    let file = std::fs::read(dir.path().join(BAKES).join(format!("{}.smbake", baked.key))).expect("the bake file");
    Ok((baked.bake, file))
}

pub(super) fn physics(mut spec: Value, frames: u32) -> Arc<Bake> {
    spec["kind"] = json!("physics");
    bake(&spec, 30.0, frames).expect("bakes").0
}

pub(super) fn pose(bake: &Bake, name: &str, item: u32, frame: u32) -> Option<([f32; 3], [f32; 4])> {
    let track = bake.track(name).expect("a track");
    bake.pose(track, item, f64::from(frame)).map(|pose| (pose.position, pose.rotation))
}

pub(super) fn position(bake: &Bake, name: &str, item: u32, frame: u32) -> [f32; 3] {
    pose(bake, name, item, frame).expect("a pose").0
}

pub(super) fn close(actual: f32, expected: f32, within: f32) {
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
        "812c002ae16caa4cc04a1ebf99ecbff8a783dad62df8aa191f2e44a8cba078e9"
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
    let groups: Map<String, Value> = (0..257)
        .map(|item| {
            let body = json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0], "spin": [3e38, 0, 0] });
            (format!("g{item}"), body)
        })
        .collect();
    for (mut spec, message) in [
        (json!({}), "bodies is missing"),
        (json!({ "bodies": {} }), "bodies is empty"),
        (json!({ "bodies": 3 }), "bodies must be an object of body groups"),
        (json!({ "bodies": { "a": 1 } }), "bodies.a must be an object"),
        (
            json!({ "bodies": { "a": {} }, "gravty": 1 }),
            "gravty is not a field; it takes gravity, stepsPerSecond, ground, walls, wind, plane, bodies, cloth, softRope, jelly, balloon, joints, events, vehicle, burst, water",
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
        (ball("type", json!("ghost")), "bodies.ball.type must be dynamic, fixed or kinematic, got \"ghost\""),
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
        (json!({ "bodies": groups }), "257 body groups; the limit is 256"),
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

fn hits(bake: &Bake) -> Vec<(u32, Option<&str>, Option<&str>, f32)> {
    let name = |item: Option<u32>| item.map(|item| bake.event_names()[item as usize].as_str());
    assert!(bake.events().is_empty() || bake.event_kinds() == ["hit"]);
    bake.events().iter().map(|event| (event.frame, name(event.a), name(event.b), event.strength)).collect()
}

fn head_on(events: Value) -> Value {
    json!({ "gravity": [0, 0, 0], "events": events, "bodies": {
        "left": { "shape": "sphere", "radius": 0.5, "positions": [-2, 0, 0], "velocity": [2, 0, 0] },
        "right": { "shape": "sphere", "radius": 0.5, "positions": [2, 0, 0], "velocity": [-2, 0, 0] },
    }})
}

#[test]
fn two_balls_make_one_hit_at_the_frame_they_touch() {
    let bake = physics(head_on(json!({})), 45);
    let found = hits(&bake);
    assert_eq!(found.len(), 1, "{found:?}");
    let (frame, a, b, strength) = found[0];
    assert_eq!((frame, a, b), (22, Some("left[0]"), Some("right[0]")));
    close(strength, 4.0, 0.001);
    let event = bake.events()[0];
    close(event.sub, 0.5, 0.01);
    for axis in event.position {
        close(axis, 0.0, 0.01);
    }
}

fn pairs(bake: &Bake) -> Vec<(&str, &str)> {
    hits(bake).iter().map(|(_, a, b, _)| (a.expect("a body"), b.unwrap_or("ground"))).collect()
}

#[test]
fn things_that_start_millimetres_apart_still_hit_each_other() {
    for gap in [0.001, 0.005] {
        let row = physics(
            json!({ "gravity": [0, 0, 0], "bodies": {
                "a": { "shape": "sphere", "radius": 0.5, "positions": [-1.1, 0, 0], "velocity": [3, 0, 0] },
                "b": { "shape": "sphere", "radius": 0.5,
                       "positions": [[0, 0, 0], [1.0 + gap, 0, 0], [2.0 + 2.0 * gap, 0, 0]] },
            }}),
            45,
        );
        assert_eq!(pairs(&row), [("a[0]", "b[0]"), ("b[0]", "b[1]"), ("b[1]", "b[2]")], "gap {gap}");
    }
    let drop = physics(
        json!({ "ground": true, "bodies": { "a": { "shape": "sphere", "radius": 0.5, "positions": [0, 0.519, 0] } } }),
        45,
    );
    assert_eq!(pairs(&drop), [("a[0]", "ground")]);
    close(hits(&drop)[0].3, (2.0_f32 * 9.81 * 0.019).sqrt(), 0.05);
}

#[test]
fn a_near_miss_is_not_a_hit() {
    let bake = physics(
        json!({ "gravity": [0, 0, 0], "events": { "minStrength": 0 }, "bodies": {
            "a": { "shape": "sphere", "radius": 0.5, "positions": [-2, 0, 0], "velocity": [8, 0, 0] },
            "post": { "shape": "sphere", "radius": 0.5, "positions": [0, 1.01, 0], "type": "fixed" },
        }}),
        30,
    );
    assert_eq!(position(&bake, "a", 0, 29)[1], 0.0);
    assert_eq!(hits(&bake), []);
}

fn rattle(cooldown: u32) -> Arc<Bake> {
    physics(
        json!({ "ground": true, "events": { "cooldownFrames": cooldown }, "bodies": { "ball": {
            "shape": "sphere", "radius": 0.2, "positions": [0, 2, 0], "restitution": 1 } } }),
        90,
    )
}

#[test]
fn the_cooldown_merges_a_rattle_and_the_ground_has_no_name() {
    let every = rattle(0);
    let found = hits(&every);
    assert!(found.len() > 2, "{found:?}");
    assert!(found.iter().all(|(_, a, b, _)| (*a, *b) == (Some("ball[0]"), None)), "{found:?}");
    assert_eq!(hits(&rattle(1000)), found[..1]);
    let gap = found[1].0 - found[0].0;
    assert!(hits(&rattle(gap + 1)).len() < found.len());
}

fn three_drops(events: Value) -> Arc<Bake> {
    physics(
        json!({ "ground": true, "events": events, "bodies": { "ball": {
            "shape": "sphere", "radius": 0.2, "positions": [[0, 1, 0], [3, 3, 0], [6, 2, 0]] } } }),
        45,
    )
}

#[test]
fn weak_hits_are_left_out_and_the_strongest_are_kept_in_frame_order() {
    let found = |events| {
        let bake = three_drops(events);
        hits(&bake).iter().map(|(_, a, _, _)| a.expect("a ball").to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(found(json!({})), ["ball[0]", "ball[2]", "ball[1]"]);
    assert_eq!(found(json!({ "limit": 2 })), ["ball[2]", "ball[1]"]);
    assert_eq!(found(json!({ "minStrength": 5 })), ["ball[2]", "ball[1]"]);
    assert_eq!(found(json!({ "minStrength": 7 })), ["ball[1]"]);
    assert!(found(json!({ "limit": 0 })).is_empty());
}

#[test]
fn event_settings_that_make_no_sense_say_why() {
    for (events, message) in [
        (json!(1), "events must be an object"),
        (json!({ "minStrenght": 1 }), "events.minStrenght is not a field; it takes minStrength, limit, cooldownFrames"),
        (json!({ "minStrength": -1 }), "events.minStrength must be 0 or more, got -1"),
        (json!({ "limit": 20001 }), "events.limit must be a whole number from 0 to 20000, got 20001"),
        (json!({ "cooldownFrames": 1.5 }), "events.cooldownFrames must be a whole number of frames, got 1.5"),
    ] {
        let mut spec = head_on(events);
        spec["kind"] = json!("physics");
        let error = bake(&spec, 30.0, 4).expect_err(message).to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}

#[test]
fn a_shorter_bake_is_the_start_of_the_long_one_and_holds_its_last_state() {
    let ball = json!({ "shape": "sphere", "radius": 0.5, "positions": [0, 5, 0] });
    let spec = json!({ "kind": "physics", "bodies": { "a": ball } });
    let mut own = spec.clone();
    own["frames"] = json!(12);
    let (cut, bytes) = bake(&own, 30.0, 3600).expect("bakes");
    assert_eq!(bytes, bake(&spec, 30.0, 12).expect("bakes").1);
    assert_eq!(position(&cut, "a", 0, 500), position(&cut, "a", 0, 11));
}

#[test]
fn a_bake_says_each_frame_it_has_done() {
    let solid = json!({ "kind": "physics", "bodies": { "a": { "shape": "sphere", "radius": 0.5,
        "positions": [0, 5, 0] } } });
    let grid = json!({ "kind": "gridSim", "rule": "life", "width": 16, "height": 16 });
    for (kind, spec) in [(&super::physics::KIND, solid), (&super::grid::KIND, grid)] {
        let done = std::cell::RefCell::new(Vec::new());
        let progress = |frame| done.borrow_mut().push(frame);
        let job =
            super::Job { spec: &spec, fps: 30.0, frames: 5, files: &[], cancelled: &|| false, progress: &progress };
        (kind.run)(&job).expect("bakes");
        assert_eq!(done.into_inner().last(), Some(&5), "{}", kind.name);
    }
}

#[test]
fn a_sound_placed_on_a_hit_starts_on_its_frame() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let entry = dir.path().join("clack.tsx");
    std::fs::write(
        &entry,
        r##"
import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition, physics, Sequence, useBake } from "supermotion";

function Scene() {
  const pile = useBake("pile");
  return (
    <AbsoluteFill>
      {pile.events({ kind: "hit" }).map((event) => (
        <Sequence from={event.frame}>
          <Audio src="clack.wav" />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="clack" width={64} height={64} fps={30} durationInFrames={45} component={Scene}
    bakes={{ pile: physics({ gravity: [0, 0, 0], bodies: {
      left: { shape: "sphere", radius: 0.5, positions: [-2, 0, 0], velocity: [2, 0, 0] },
      right: { shape: "sphere", radius: 0.5, positions: [2, 0, 0], velocity: [-2, 0, 0] },
    } }) }} />
));
"##,
    )
    .expect("writes the composition");
    std::fs::write(dir.path().join("clack.wav"), []).expect("writes the sound");
    let request = render::MixRequest {
        studio: None,
        entry: &entry,
        extensions: &crate::Extensions::default(),
        props: None,
        composition: None,
        frames: None,
    };
    let plan = render::mix_plan(request, &crate::Cancel::new()).expect("a mix");
    let starts: Vec<f64> = plan.inputs.iter().map(|input| input.start_s).collect();
    assert_eq!(starts.len(), 1);
    close(starts[0] as f32, 22.0 / 30.0, 1e-6);
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt()
}

fn pinned(body: Value, joint: Value, frames: u32) -> Arc<Bake> {
    let mut joint = joint;
    joint["a"] = json!("pivot");
    joint["b"] = json!("arm");
    physics(
        json!({ "bodies": {
            "pivot": { "shape": "sphere", "radius": 0.05, "positions": [0, 3, 0], "type": "fixed" },
            "arm": body,
        }, "joints": [joint] }),
        frames,
    )
}

fn bar() -> Value {
    json!({ "shape": "box", "size": [1, 0.1, 0.1], "positions": [0.5, 3, 0] })
}

fn angle(bake: &Bake, frame: u32) -> f32 {
    let at = position(bake, "arm", 0, frame);
    (at[1] - 3.0).atan2(at[0]).to_degrees()
}

#[test]
fn a_pendulum_keeps_its_length() {
    let bob = json!({ "shape": "sphere", "radius": 0.1, "positions": [1, 3, 0] });
    let bake = pinned(bob, json!({ "type": "ball", "anchorB": [-1, 0, 0] }), 90);
    for frame in 0..90 {
        close(distance(position(&bake, "arm", 0, frame), [0.0, 3.0, 0.0]), 1.0, 0.02);
    }
    assert!(position(&bake, "arm", 0, 15)[1] < 2.5);
}

#[test]
fn a_hinge_turns_about_its_axis_and_stays_in_its_limits() {
    let bake = pinned(bar(), json!({ "type": "hinge", "anchorB": [-0.5, 0, 0], "limits": [-30, 30] }), 60);
    for frame in 0..60 {
        let at = angle(&bake, frame);
        assert!((-32.0..=1.0).contains(&at), "{at} at {frame}");
        close(position(&bake, "arm", 0, frame)[2], 0.0, 0.001);
    }
    close(angle(&bake, 59), -30.0, 1.5);
}

#[test]
fn a_motor_reaches_its_speed() {
    let bake = pinned(bar(), json!({ "type": "hinge", "anchorB": [-0.5, 0, 0], "motor": { "speed": 90 } }), 61);
    close(angle(&bake, 60) - angle(&bake, 30), 90.0, 3.0);
}

#[test]
fn a_slider_moves_along_its_axis_between_its_limits() {
    let bake = pinned(
        json!({ "shape": "box", "size": [0.2, 0.2, 0.2], "positions": [0, 3, 0] }),
        json!({ "type": "slider", "axis": [1, 0, 0], "limits": [-1, 2], "motor": { "speed": 1 } }),
        121,
    );
    close(position(&bake, "arm", 0, 30)[0], 1.0, 0.1);
    close(position(&bake, "arm", 0, 120)[0], 2.0, 0.05);
    close(position(&bake, "arm", 0, 120)[1], 3.0, 0.01);
}

#[test]
fn fixed_rope_and_spring_joints_hold_as_named() {
    let welded = pinned(bar(), json!({ "type": "fixed", "anchorB": [-0.5, 0, 0] }), 45);
    close(angle(&welded, 44), 0.0, 1.0);
    let bob = || json!({ "shape": "sphere", "radius": 0.1, "positions": [0, 2.5, 0] });
    let roped = pinned(bob(), json!({ "type": "rope", "length": 1.5 }), 90);
    let lowest = (0..90).map(|frame| position(&roped, "arm", 0, frame)[1]).fold(f32::MAX, f32::min);
    assert!((1.4..1.6).contains(&lowest), "{lowest}");
    let held = pinned(bob(), json!({ "type": "rope" }), 45);
    close(position(&held, "arm", 0, 44)[1], 2.5, 0.05);
    let mut heavy = bob();
    heavy["density"] = json!(1000);
    let sprung = pinned(heavy, json!({ "type": "spring", "stiffness": 20, "damping": 0 }), 90);
    let ys: Vec<f32> = (0..90).map(|frame| position(&sprung, "arm", 0, frame)[1]).collect();
    assert!(ys.iter().any(|y| *y < 2.3) && ys.windows(2).any(|pair| pair[1] > pair[0]), "{ys:?}");
}

#[test]
fn a_joint_waits_until_both_bodies_have_started() {
    let bob = json!({ "shape": "sphere", "radius": 0.1, "positions": [1, 3, 0], "start": 30 });
    let bake = pinned(bob, json!({ "type": "ball", "anchorB": [-1, 0, 0] }), 60);
    close(distance(position(&bake, "arm", 0, 59), [0.0, 3.0, 0.0]), 1.0, 0.02);
}

#[test]
fn a_kinematic_pusher_follows_its_path_and_moves_a_box() {
    let bake = physics(
        json!({ "ground": true, "bodies": {
            "pusher": { "shape": "box", "size": [0.4, 1, 1], "type": "kinematic", "path": [
                { "frame": 0, "position": [-2, 0.5, 0] },
                { "frame": 30, "position": [1, 0.5, 0], "rotation": [0, 0, 0] },
            ] },
            "crate": { "shape": "box", "size": [0.5, 0.5, 0.5], "positions": [0, 0.25, 0] },
        }}),
        45,
    );
    close(position(&bake, "pusher", 0, 15)[0], -0.5, 0.01);
    close(position(&bake, "pusher", 0, 44)[0], 1.0, 0.001);
    assert!(position(&bake, "crate", 0, 30)[0] > 1.4, "{:?}", position(&bake, "crate", 0, 30));
    assert!(!bake.events().is_empty());
}

#[test]
fn walls_keep_a_body_in() {
    let end = |walls: Value| {
        let bake = physics(
            json!({ "gravity": [0, 0, 0], "walls": walls, "bodies": { "a": {
                "shape": "sphere", "radius": 0.2, "positions": [0, 0, 0], "velocity": [5, 0, -5] } } }),
            60,
        );
        position(&bake, "a", 0, 59)
    };
    let held = end(json!({ "x": [-1, 1], "z": [-2, 2] }));
    assert!(held[0].abs() <= 0.81 && held[2].abs() <= 1.81, "{held:?}");
    assert!(end(json!(false))[0] > 9.0);
}

fn flat(spec: Value, frames: u32) -> Arc<Bake> {
    let mut spec = spec;
    spec["plane"] = json!({ "pixelsPerMetre": 100 });
    physics(spec, frames)
}

fn row(bake: &Bake, name: &str, item: u32, frame: u32) -> [f32; 3] {
    let track = bake.track(name).expect("a track");
    let mut row = [0.0; 3];
    assert!(bake.values(track, item, f64::from(frame), &mut row), "{name} is not x, y, angle");
    row
}

#[test]
fn flat_positions_round_trip_in_pixels_and_fall_down_the_screen() {
    let bake = flat(
        json!({ "walls": { "y": [0, 720] }, "bodies": {
            "pin": { "shape": "box", "size": [100, 50], "positions": [640, 360], "rotations": 30, "type": "fixed" },
            "block": { "shape": "box", "size": [100, 50], "positions": [[100, 100]] },
            "disc": { "shape": "sphere", "radius": 40, "positions": [300, 100], "spin": 400 },
        }}),
        90,
    );
    for (actual, expected) in row(&bake, "pin", 0, 89).into_iter().zip([640.0, 360.0, 30.0]) {
        close(actual, expected, 0.01);
    }
    assert_eq!(row(&bake, "block", 0, 0), [100.0, 100.0, 0.0]);
    assert!(row(&bake, "block", 0, 10)[1] > 120.0);
    close(row(&bake, "block", 0, 89)[1], 695.0, 1.5);
    close(row(&bake, "disc", 0, 89)[1], 680.0, 1.5);
    let turned = row(&bake, "disc", 0, 3)[2];
    close(turned, 40.0, 2.0);
    assert!(row(&bake, "disc", 0, 30)[2] > 360.0, "the angle keeps counting past a full turn");
    assert!(bake.events().iter().all(|event| event.position[2] == 0.0 && event.position[1] > 600.0));
}

#[test]
fn a_flat_hinge_turns_clockwise_for_a_positive_motor() {
    let bake = flat(
        json!({ "gravity": [0, 0, 0], "bodies": {
            "pivot": { "shape": "sphere", "radius": 5, "positions": [200, 200], "type": "fixed" },
            "arm": { "shape": "box", "size": [100, 10], "positions": [250, 200] },
        }, "joints": [{ "type": "hinge", "a": "pivot", "b": "arm", "anchorB": [-50, 0],
                        "motor": { "speed": 90 } }] }),
        31,
    );
    let [x, y, angle] = row(&bake, "arm", 0, 30);
    assert!(y > 230.0 && x < 240.0, "{x} {y}");
    close(angle, 90.0, 5.0);
}

#[test]
fn joints_walls_paths_and_flat_mode_say_what_is_wrong() {
    let two = |joint: Value| {
        json!({ "bodies": {
            "a": { "shape": "sphere", "radius": 1, "positions": [0, 0, 0] },
            "row": { "shape": "sphere", "radius": 1, "positions": [[0, 3, 0], [0, 6, 0]] },
        }, "joints": [joint] })
    };
    let with = |field: &str, value: Value| {
        let mut joint = json!({ "type": "hinge", "a": "a", "b": "row[0]" });
        joint[field] = value;
        two(joint)
    };
    let walker = |body: Value| json!({ "bodies": { "w": body } });
    let plane = |body: Value| json!({ "plane": { "pixelsPerMetre": 100 }, "bodies": { "a": body } });
    let ball = json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0] });
    for (mut spec, message) in [
        (with("b", json!("arm")), "joint 0 names body \"arm\", which does not exist"),
        (with("b", json!("row[2]")), "joint 0 names body \"row[2]\", which does not exist"),
        (with("b", json!("row")), "joint 0 names \"row\", which is 2 bodies; name one, such as row[0]"),
        (with("b", json!("a[0]")), "joint 0 joins a[0] to itself"),
        (with("type", json!("glue")), "joint 0.type must be hinge, ball, fixed, slider, rope or spring, got \"glue\""),
        (with("length", json!(2)), "joint 0.length is not a field of a hinge"),
        (with("limits", json!([3, 1])), "joint 0.limits must be [min, max], got [3,1]"),
        (with("axis", json!([0, 0, 0])), "joint 0.axis must be a direction, got [0,0,0]"),
        (with("motor", json!({})), "joint 0.motor.speed is missing"),
        (
            json!({ "walls": true, "bodies": { "a": ball } }),
            "walls must be false or an object with x and z as [min, max], got true",
        ),
        (json!({ "walls": { "x": [1, 1] }, "bodies": { "a": ball } }), "walls.x must be [min, max], got [1,1]"),
        (walker(json!({ "shape": "sphere", "radius": 1, "type": "kinematic" })), "bodies.w.path is missing"),
        (
            walker(json!({ "shape": "sphere", "radius": 1, "type": "kinematic", "positions": [0, 0, 0], "path": [] })),
            "bodies.w.positions is not a field of a kinematic body; its path places it",
        ),
        (
            walker(json!({ "shape": "sphere", "radius": 1, "type": "kinematic", "path": [
                { "frame": 3, "position": [0, 0, 0] }, { "frame": 3, "position": [0, 0, 0] }] })),
            "bodies.w.path[1].frame must be above the one before, got 3",
        ),
        (
            walker(json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0], "path": [] })),
            "bodies.w.path is only for a kinematic body",
        ),
        (
            plane(json!({ "shape": "cone", "radius": 1, "height": 1, "positions": [0, 0] })),
            "bodies.a.shape must be box, sphere, capsule or hull in a flat scene, got \"cone\"",
        ),
        (plane(ball.clone()), "bodies.a.positions must be [x, y], got [0,0,0]"),
        (
            json!({ "plane": { "pixelsPerMetre": 100 }, "ground": true, "bodies": { "a": ball } }),
            "ground is at y = 0, the top of a flat scene; give walls a y instead",
        ),
        (json!({ "plane": {}, "bodies": { "a": ball } }), "plane.pixelsPerMetre is missing"),
    ] {
        spec["kind"] = json!("physics");
        let error = bake(&spec, 30.0, 4).expect_err(message).to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}
