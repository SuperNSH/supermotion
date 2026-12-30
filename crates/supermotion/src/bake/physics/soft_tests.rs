use std::sync::Arc;

use serde_json::{Value, json};
use supermotion_3d::bake::{Bake, TrackKind};

use crate::{
    Error,
    assets::AssetResolver,
    bake::{BAKES, Bakes, Request},
};

pub(super) fn bake(mut spec: Value, frames: u32) -> Result<(Arc<Bake>, Vec<u8>), Error> {
    spec["kind"] = json!("physics");
    let dir = tempfile::tempdir().expect("a temp dir");
    let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
    let request = Request { name: "pile", spec: &spec, fps: 30.0, frames };
    let baked = Bakes::new(1 << 30).get(&request, &assets, dir.path(), &|| false)?;
    let file = std::fs::read(dir.path().join(BAKES).join(format!("{}.smbake", baked.key))).expect("the bake file");
    Ok((baked.bake, file))
}

pub(super) fn soft(spec: Value, frames: u32) -> Arc<Bake> {
    bake(spec, frames).expect("bakes").0
}

pub(super) fn points(bake: &Bake, name: &str, frame: u32) -> Vec<[f32; 3]> {
    let track = bake.track(name).expect("a track");
    assert_eq!(track.kind, TrackKind::Points);
    (0..track.items)
        .map(|item| {
            let mut point = [0.0; 3];
            bake.row(track, item, frame, &mut point);
            point
        })
        .collect()
}

fn faces(bake: &Bake, name: &str) -> Vec<[u32; 3]> {
    bake.indices(bake.track(name).expect("a track"), 0)
}

pub(super) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f32>().sqrt()
}

fn lowest(points: &[[f32; 3]]) -> f32 {
    points.iter().map(|point| point[1]).fold(f32::MAX, f32::min)
}

fn highest(points: &[[f32; 3]]) -> f32 {
    points.iter().map(|point| point[1]).fold(f32::MIN, f32::max)
}

fn volume(points: &[[f32; 3]], faces: &[[u32; 3]]) -> f32 {
    faces
        .iter()
        .map(|face| {
            let [a, b, c] = face.map(|corner| points[corner as usize]);
            let cross = [b[1] * c[2] - b[2] * c[1], b[2] * c[0] - b[0] * c[2], b[0] * c[1] - b[1] * c[0]];
            (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0
        })
        .sum()
}

#[test]
fn a_cloth_hangs_from_its_pinned_corners() {
    let bake = soft(
        json!({ "cloth": { "sheet": {
            "size": [2, 1], "position": [0, 3, 0], "rotation": [-90, 0, 0], "segments": [8, 4],
            "pins": ["topLeft", "topRight"] } } }),
        60,
    );
    let (first, last) = (points(&bake, "sheet", 0), points(&bake, "sheet", 59));
    assert_eq!(first.len(), 45);
    let corners = [0, 40];
    for corner in corners {
        assert_eq!(first[corner], last[corner]);
    }
    assert!(distance(first[0], [-1.0, 3.0, -0.5]) < 0.001, "{:?}", first[0]);
    assert!(distance(first[40], [1.0, 3.0, -0.5]) < 0.001, "{:?}", first[40]);
    let deepest = (0..60).map(|frame| lowest(&points(&bake, "sheet", frame))).fold(f32::MAX, f32::min);
    assert!(deepest < 2.3, "{deepest}");
    assert_eq!(faces(&bake, "sheet.faces").len(), 64);
}

#[test]
fn an_unturned_cloth_stands_facing_the_camera() {
    let bake = soft(json!({ "cloth": { "flag": { "size": [2, 1], "position": [1, 2, 3], "segments": [2, 2] } } }), 1);
    let at = points(&bake, "flag", 0);
    assert!(distance(at[0], [0.0, 2.5, 3.0]) < 0.001, "{:?}", at[0]);
    assert!(distance(at[8], [2.0, 1.5, 3.0]) < 0.001, "{:?}", at[8]);
    for face in faces(&bake, "flag.faces") {
        let [a, b, c] = face.map(|corner| at[corner as usize]);
        assert!((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0, "{face:?} faces away");
    }
}

#[test]
fn a_cloth_catches_a_ball_and_soft_contacts_are_not_hits() {
    let bake = soft(
        json!({ "ground": true,
            "cloth": { "net": {
                "size": [2, 2], "position": [0, 1.5, 0], "rotation": [-90, 0, 0], "segments": [10, 10],
                "pins": ["topLeft", "topRight", "bottomLeft", "bottomRight"] } },
            "bodies": { "ball": { "shape": "sphere", "radius": 0.3, "positions": [0, 2.5, 0] } },
        }),
        90,
    );
    let track = bake.track("ball").expect("a track");
    let ball = bake.pose(track, 0, 89.0).expect("a pose").position;
    assert!(ball[1] > 0.6, "the ball fell through: {ball:?}");
    assert!(bake.events().is_empty(), "{:?}", bake.events());
}

#[test]
fn a_soft_rope_hangs_from_its_pinned_end_and_keeps_its_length() {
    let bake = soft(
        json!({ "softRope": { "cord": { "from": [0, 4, 0], "to": [2, 4, 0], "segments": 10, "pins": ["start"] } } }),
        120,
    );
    let at = points(&bake, "cord", 119);
    assert_eq!(at.len(), 11);
    assert_eq!(at[0], [0.0, 4.0, 0.0]);
    let deepest = (0..120).map(|frame| points(&bake, "cord", frame)[10][1]).fold(f32::MAX, f32::min);
    assert!(deepest < 2.2, "{deepest}");
    let length: f32 = at.windows(2).map(|pair| distance(pair[0], pair[1])).sum();
    assert!((1.9..2.3).contains(&length), "{length}");
    assert!(bake.track("cord.faces").is_none());
}

#[test]
fn an_attached_point_follows_its_body_even_after_resting() {
    let bake = soft(
        json!({
            "bodies": { "hand": { "shape": "sphere", "radius": 0.05, "type": "kinematic", "path": [
                { "frame": 0, "position": [0, 3, 0] },
                { "frame": 150, "position": [0, 3, 0] },
                { "frame": 180, "position": [2, 3, 0] } ] } },
            "softRope": { "cord": { "from": [0, 3, 0], "to": [0, 2, 0], "segments": 5,
                "attach": [{ "point": "start", "to": "hand" }] } },
        }),
        210,
    );
    let at = points(&bake, "cord", 209);
    assert!(distance(at[0], [2.0, 3.0, 0.0]) < 0.05, "{:?}", at[0]);
    assert!(at[5][1] < 2.3 && at[5][0] > 1.0, "{:?}", at[5]);
}

#[test]
fn an_attachment_waits_for_a_body_that_starts_later() {
    let bake = soft(
        json!({
            "bodies": { "hook": { "shape": "sphere", "radius": 0.05, "type": "fixed", "positions": [0, 3, 0],
                "start": 15 } },
            "softRope": { "cord": { "from": [0, 3, 0], "to": [1, 3, 0], "segments": 4,
                "attach": [{ "point": 0, "to": "hook" }] } },
        }),
        60,
    );
    assert!(points(&bake, "cord", 14)[0][1] < 2.5);
    assert!(distance(points(&bake, "cord", 59)[0], [0.0, 3.0, 0.0]) > 0.5, "the anchor is where they met");
    let drift = distance(points(&bake, "cord", 59)[0], points(&bake, "cord", 16)[0]);
    assert!(drift < 0.05, "{drift}");
}

fn arm_scene(joint: &str, multibody: bool) -> Value {
    json!({ "ground": true, "bodies": {
        "base": { "shape": "box", "size": [0.3, 0.3, 0.3], "type": "fixed", "positions": [-1, 2, 0] },
        "arm": { "shape": "box", "size": [1.6, 0.12, 0.5], "positions": [0, 2, 0] },
    }, "joints": [{ "type": joint, "a": "base", "b": "arm", "anchorA": [0.15, 0, 0], "anchorB": [-0.85, 0, 0],
                    "multibody": multibody }] })
}

#[test]
fn cloth_and_rope_tied_to_a_link_of_a_chain_stay_tied() {
    for (joint, within) in [("fixed", 0.02), ("ball", 0.08)] {
        let [chained, plain] = [true, false].map(|multibody| {
            let mut spec = arm_scene(joint, multibody);
            spec["cloth"] = json!({ "flag": { "size": [0.8, 0.8], "position": [0.2, 1.52, 0], "segments": [8, 8],
                "attach": [{ "point": "top", "to": "arm" }] } });
            spec["softRope"] = json!({ "cord": { "from": [-0.4, 1.92, 0], "to": [-0.4, 1.3, 0], "segments": 6,
                "attach": [{ "point": "start", "to": "arm" }] } });
            soft(spec, 45)
        });
        for frame in 0..45 {
            for (name, corner) in [("flag", 0), ("flag", 72), ("cord", 0)] {
                let [a, b] = [&chained, &plain].map(|bake| points(bake, name, frame)[corner]);
                assert!(distance(a, b) < within, "{joint} {name} at {frame}: {a:?} against {b:?}");
            }
        }
    }
}

#[test]
fn a_flag_and_a_rope_follow_the_thrown_first_body_of_a_chain() {
    let bake = soft(
        json!({ "bodies": {
            "cart": { "shape": "box", "size": [1, 0.2, 0.6], "positions": [0, 2, 0], "velocity": [3, 4, 0] },
            "mast": { "shape": "box", "size": [0.1, 1, 0.1], "positions": [0, 2.7, 0] },
        }, "joints": [{ "type": "fixed", "a": "cart", "b": "mast", "anchorA": [0, 0.15, 0], "anchorB": [0, -0.55, 0],
                        "multibody": true }],
        "cloth": { "flag": { "size": [0.6, 0.4], "position": [-0.35, 3, 0], "segments": [6, 4], "density": 0.1,
            "attach": [{ "point": "right", "to": "mast" }] } },
        "softRope": { "tow": { "from": [-0.5, 2, 0], "to": [-1, 2, 0], "segments": 6, "density": 0.1,
            "attach": [{ "point": "start", "to": "cart" }] } } }),
        30,
    );
    let reach = |body: &str, name: &str, tied: usize, frame: u32| {
        let centre = bake.pose(bake.track(body).expect("a track"), 0, f64::from(frame)).expect("a pose").position;
        distance(centre, points(&bake, name, frame)[tied])
    };
    for (body, name, tied) in [("mast", "flag", 30), ("mast", "flag", 34), ("cart", "tow", 0)] {
        let first = reach(body, name, tied, 0);
        for frame in 0..30 {
            let now = reach(body, name, tied, frame);
            assert!((now - first).abs() < 0.03, "{name}[{tied}] at {frame}: {now} from {body}, {first} at the start");
        }
    }
}

#[test]
fn soft_bodies_land_on_a_link_of_a_chain() {
    let mut spec = arm_scene("fixed", true);
    spec["jelly"] = json!({ "cube": { "size": [0.4, 0.4, 0.4], "position": [0.45, 2.5, 0] } });
    spec["balloon"] = json!({ "ball": { "radius": 0.2, "position": [-0.45, 2.5, 0] } });
    spec["cloth"] = json!({ "sheet": { "size": [0.3, 0.3], "position": [0, 2.3, 0], "rotation": [-90, 0, 0],
        "segments": [6, 6] } });
    let bake = soft(spec, 60);
    for name in ["cube", "ball", "sheet"] {
        let bottom = lowest(&points(&bake, name, 59));
        assert!(bottom > 2.0, "{name} fell through the arm to {bottom}");
    }
}

#[test]
fn a_falling_limb_is_caught_by_a_cloth() {
    let limb = |y: f64| json!({ "shape": "box", "size": [0.2, 0.4, 0.2], "positions": [0, y, 0] });
    let bake = soft(
        json!({ "ground": true,
            "cloth": { "net": { "size": [2, 2], "position": [0, 1, 0], "rotation": [-90, 0, 0], "segments": [16, 16],
                "pins": ["left", "right", "top", "bottom"] } },
            "bodies": { "body": limb(1.9), "leg": limb(1.45) },
            "joints": [{ "type": "hinge", "a": "body", "b": "leg", "anchorA": [0, -0.225, 0], "anchorB": [0, 0.225, 0],
                         "multibody": true }],
        }),
        90,
    );
    for name in ["body", "leg"] {
        let at = bake.pose(bake.track(name).expect("a track"), 0, 89.0).expect("a pose").position;
        assert!(at[1] > 0.6, "{name} fell through the net to {at:?}");
    }
}

#[test]
fn a_cloth_far_away_leaves_a_chain_and_a_car_alone() {
    let wheels: Vec<Value> = [-0.75, 0.75]
        .iter()
        .flat_map(|x| [-0.65, 0.65].map(|z| json!({ "position": [x, -0.1, z], "radius": 0.3 })))
        .collect();
    let mut spec = json!({ "ground": true, "wind": [{ "type": "wind", "x": 1, "y": 0 }], "bodies": {
        "base": { "shape": "sphere", "radius": 0.1, "type": "fixed", "positions": [0, 3, 0] },
        "one": { "shape": "box", "size": [0.5, 0.1, 0.3], "positions": [0.3, 3, 0], "drag": 0.01 },
        "two": { "shape": "box", "size": [0.5, 0.1, 0.3], "positions": [0.85, 3, 0], "drag": 0.01 },
        "car": { "shape": "box", "size": [2, 0.4, 1.1], "positions": [-4, 0.8, 5], "density": 100 },
        "mast": { "shape": "box", "size": [0.1, 1, 0.1], "positions": [-4, 1.55, 5], "density": 100 },
    }, "joints": [
        { "type": "ball", "a": "base", "b": "one", "anchorB": [-0.3, 0, 0], "multibody": true },
        { "type": "ball", "a": "one", "b": "two", "anchorA": [0.275, 0, 0], "anchorB": [-0.275, 0, 0], "multibody": true },
        { "type": "fixed", "a": "car", "b": "mast", "anchorA": [0, 0.25, 0], "anchorB": [0, -0.5, 0], "multibody": true },
    ], "vehicle": { "chassis": "car", "wheels": wheels, "throttle": [{ "frame": 0, "value": 2.5 }] } });
    let alone = soft(spec.clone(), 60);
    spec["cloth"] =
        json!({ "far": { "size": [0.4, 0.4], "position": [20, 1.5, 0], "segments": [2, 2], "pins": ["top"] } });
    let beside = soft(spec, 60);
    for name in ["one", "two", "car", "mast"] {
        for frame in 0..60 {
            let [a, b] = [&beside, &alone].map(|bake| {
                bake.pose(bake.track(name).expect("a track"), 0, f64::from(frame)).expect("a pose").position
            });
            assert!(distance(a, b) < 0.03, "{name} at {frame}: {a:?} against {b:?}");
        }
    }
}

#[test]
fn a_jelly_squashes_when_it_lands_and_springs_back() {
    let bake = soft(json!({ "ground": true, "jelly": { "cube": { "size": [1, 1, 1], "position": [0, 1.5, 0] } } }), 90);
    let heights: Vec<f32> = (0..90)
        .map(|frame| {
            let at = points(&bake, "cube", frame);
            highest(&at) - lowest(&at)
        })
        .collect();
    let squashed = heights.iter().copied().fold(f32::MAX, f32::min);
    assert!(squashed < 0.85, "{squashed}");
    assert!(heights[89] > 0.8, "{}", heights[89]);
    assert!(lowest(&points(&bake, "cube", 89)).abs() < 0.05);
    let start = volume(&points(&bake, "cube", 0), &faces(&bake, "cube.faces"));
    assert!((start - 1.0).abs() < 0.01, "outward faces enclose the cube, got {start}");
}

#[test]
fn a_pinned_jelly_button_stays_on_its_base() {
    let bake = soft(
        json!({ "jelly": { "button": { "size": [1, 0.4, 1], "position": [0, 0.2, 0], "pins": ["bottom"] } },
            "bodies": { "finger": { "shape": "sphere", "radius": 0.2, "type": "kinematic", "path": [
                { "frame": 0, "position": [0, 1, 0] },
                { "frame": 15, "position": [0, 0.35, 0] },
                { "frame": 30, "position": [0, 1, 0] } ] } },
        }),
        90,
    );
    let rest = points(&bake, "button", 0);
    for (frame, moved) in [(15, true), (89, false)] {
        let at = points(&bake, "button", frame);
        let dent = rest.iter().zip(&at).map(|(a, b)| a[1] - b[1]).fold(0.0, f32::max);
        assert_eq!(dent > 0.08, moved, "frame {frame}: {dent}");
        assert!(rest.iter().zip(&at).filter(|(a, _)| a[1] < 0.001).all(|(a, b)| a == b));
    }
}

#[test]
fn a_soft_scene_bakes_the_committed_bytes_on_every_system() {
    let spec = json!({ "ground": true,
        "bodies": { "ball": { "shape": "sphere", "radius": 0.3, "positions": [0.1, 3, 0] } },
        "cloth": { "sheet": { "size": [2, 2], "position": [0, 2, 0], "rotation": [-90, 10, 0], "segments": [8, 8],
            "pins": ["topLeft", "topRight"] } },
        "softRope": { "cord": { "from": [2, 3, 0], "to": [3, 3, 0], "segments": 8, "pins": ["start"] } },
        "jelly": { "cube": { "size": [0.6, 0.6, 0.6], "position": [-2, 1, 0], "rotation": [10, 0, 20] } },
    });
    let (_, file) = bake(spec.clone(), 45).expect("bakes");
    assert_eq!(bake(spec, 45).expect("bakes").1, file, "two runs on one machine");
    assert_eq!(
        blake3::hash(&file).to_hex().as_str(),
        "04107b4eae73fe47ba17b247d92d654fe831ceb15adea61f58d949d0278568e2"
    );
}

fn drive_under_a_curtain() -> Value {
    let wheels: Vec<Value> = [-0.75, 0.75]
        .iter()
        .flat_map(|x| [-0.65, 0.65].map(|z| json!({ "position": [x, -0.1, z], "radius": 0.3 })))
        .collect();
    json!({ "ground": true,
        "cloth": { "curtain": { "size": [1, 1], "position": [0, 4, 0], "segments": [4, 4], "pins": ["top"] } },
        "bodies": { "car": { "shape": "box", "size": [2, 0.4, 1.1], "positions": [-4, 0.8, 0], "density": 100 } },
        "vehicle": { "chassis": "car", "wheels": wheels, "throttle": [{ "frame": 0, "value": 2.5 }] } })
}

#[test]
fn a_cloth_and_a_vehicle_share_a_scene() {
    let bake = soft(drive_under_a_curtain(), 60);
    let place = |name: &str, item, frame| {
        bake.pose(bake.track(name).expect("a track"), item, f64::from(frame)).expect("a pose").position
    };
    assert_eq!(bake.track("car.wheels").expect("a track").items, 4);
    assert!(place("car", 0, 59)[0] - place("car", 0, 0)[0] > 1.0);
    for wheel in 0..4 {
        assert!(distance(place("car.wheels", wheel, 59), place("car", 0, 59)) < 1.2);
    }
    let curtain = points(&bake, "curtain", 59);
    assert_eq!(curtain.len(), 25);
    assert!((highest(&curtain) - 4.5).abs() < 1e-3 && lowest(&curtain) > 3.0);
}

#[test]
fn a_soft_body_that_cannot_be_simulated_says_why() {
    let cloth = |field: &str, value: Value| {
        let mut cloth = json!({ "size": [1, 1], "position": [0, 0, 0] });
        cloth[field] = value;
        json!({ "cloth": { "c": cloth } })
    };
    let cases = [
        (cloth("size", json!([1, 0])), "cloth.c.size must be two numbers above 0, got [1,0]"),
        (cloth("position", Value::Null), "cloth.c.position must be [x, y, z], got null"),
        (cloth("segments", json!([0, 4])), "cloth.c.segments must be two whole numbers from 1 to 200, got [0,4]"),
        (cloth("colour", json!(1)), "cloth.c.colour is not a field of a cloth"),
        (cloth("stiffness", json!(0)), "cloth.c.stiffness must be above 0, got 0"),
        (
            cloth("pins", json!(["middle"])),
            "cloth.c.pins[0] must be a particle from 0 to 440 or one of top, bottom, left, right, topLeft, topRight, bottomLeft, bottomRight, got \"middle\"",
        ),
        (
            cloth("pins", json!([441])),
            "cloth.c.pins[0] must be a particle from 0 to 440 or one of top, bottom, left, right, topLeft, topRight, bottomLeft, bottomRight, got 441",
        ),
        (
            cloth("attach", json!([{ "point": "top", "to": "arm" }])),
            "cloth.c.attach[0] names body \"arm\", which does not exist",
        ),
        (cloth("attach", json!([{ "to": "arm" }])), "cloth.c.attach[0].point is missing"),
        (cloth("segments", json!([100, 100])), "10201 particles; the limit is 10000"),
        (
            json!({ "softRope": { "r": { "from": [0, 0, 0], "to": [0, 0, 0] } } }),
            "softRope.r.from and to are the same point",
        ),
        (
            json!({ "jelly": { "j": { "size": [1, 1], "position": [0, 0, 0] } } }),
            "jelly.j.size must be three numbers above 0, got [1,1]",
        ),
        (json!({ "cloth": [] }), "cloth must be an object of named cloths"),
        (
            json!({ "bodies": { "a": { "shape": "sphere", "radius": 1, "positions": [0, 0, 0] } },
                "jelly": { "a": { "size": [1, 1, 1], "position": [0, 0, 0] } } }),
            "two things are named \"a\"",
        ),
        (
            json!({ "plane": { "pixelsPerMetre": 100 }, "softRope": { "r": { "from": [0, 0], "to": [1, 0] } } }),
            "softRope needs a 3D scene; a flat scene has no soft bodies",
        ),
        (json!({ "cloth": {} }), "bodies is missing"),
    ];
    for (spec, why) in cases {
        let message = bake(spec, 1).expect_err("refused").to_string();
        assert_eq!(message, format!("ERR_MOTION_INVALID: physics: {why}"));
    }
}

fn pulled_strip(extra: Value) -> Value {
    let mut spec = json!({
        "bodies": { "puller": { "shape": "box", "size": [0.6, 0.05, 0.05], "type": "kinematic", "path": [
            { "frame": 0, "position": [0, 0.8, 0] },
            { "frame": 45, "position": [0, -0.7, 0] } ] } },
        "cloth": { "strip": { "size": [0.4, 2], "position": [0, 2, 0], "segments": [4, 20], "pins": ["top"],
            "attach": [{ "point": "bottom", "to": "puller" }] } },
    });
    spec["cloth"]["strip"].as_object_mut().expect("a strip").extend(extra.as_object().expect("fields").clone());
    spec
}

#[test]
fn a_pulled_strip_tears_once_at_the_same_frame_on_every_system() {
    let spec = pulled_strip(json!({ "tearStrain": 0.4 }));
    let (bake, file) = bake(spec.clone(), 60).expect("bakes");
    assert_eq!(self::bake(spec, 60).expect("bakes").1, file, "two runs on one machine");
    let tears: Vec<_> =
        bake.events().iter().filter(|event| bake.event_kinds()[event.kind as usize] == "tear").collect();
    assert_eq!(tears.len(), 1, "{tears:?}");
    assert_eq!(tears[0].frame, 21, "the tear frame");
    assert_eq!(bake.event_names()[tears[0].a.expect("the strip") as usize], "strip");
    assert_eq!(tears[0].b, None);
    assert!(tears[0].strength > 0.0);

    let strip = bake.track("strip").expect("a track");
    assert!(strip.items > 105, "no particle was split: {}", strip.items);
    let faces = bake.track("strip.faces").expect("a track");
    assert_eq!(faces.items, 160);
    let (first, last) = (bake.indices(faces, 0), bake.indices(faces, 59));
    assert!(first.iter().flatten().all(|corner| *corner < 105));
    assert!(last.iter().flatten().any(|corner| *corner >= 105));

    let at = points(&bake, "strip", 59);
    let before = tears[0].frame.saturating_sub(1);
    for (spare, point) in points(&bake, "strip", before).iter().enumerate().skip(105) {
        assert!(points(&bake, "strip", before)[..105].contains(point), "spare {spare} sits on its source");
    }
    let longest = last
        .iter()
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .map(|(a, b)| distance(at[*a as usize], at[*b as usize]))
        .fold(0.0, f32::max);
    assert!(longest < 0.3, "a torn strip has no stretched triangle left: {longest}");
    assert!(distance(at[20], [-0.2, -0.5, 0.0]) < 0.05, "the torn end still follows the puller: {:?}", at[20]);
    assert_eq!(
        blake3::hash(&file).to_hex().as_str(),
        "9c36d076e226d6be49c82455b3f47f9b4ea46c5cffe817c70ef88bf484a505b3"
    );
}

#[test]
fn a_strip_without_tear_strain_only_stretches() {
    let bake = soft(pulled_strip(json!({})), 60);
    assert!(bake.events().is_empty());
    assert_eq!(bake.track("strip").expect("a track").items, 105);
    let message = self::bake(pulled_strip(json!({ "tearStrain": 0 })), 1).expect_err("refused").to_string();
    assert_eq!(message, "ERR_MOTION_INVALID: physics: cloth.strip.tearStrain must be above 0, got 0");
}

#[test]
fn a_cloth_hangs_the_same_at_any_segments() {
    let lows = [[12, 12], [20, 20], [12, 40], [40, 12], [12, 120]].map(|segments| {
        let bake = soft(
            json!({ "cloth": { "sheet": { "size": [1.2, 1.6], "position": [0, 2, 0], "segments": segments,
                "tearStrain": 0.4, "pins": ["top"] } } }),
            45,
        );
        assert!(bake.events().is_empty(), "{segments:?} tore under its own weight");
        [10, 20, 30, 44].map(|frame| lowest(&points(&bake, "sheet", frame)))
    });
    for low in lows {
        assert!(low.iter().zip(lows[1]).all(|(a, b)| (a - b).abs() < 0.1), "{lows:?}");
    }
}

#[test]
fn a_jelly_stands_as_tall_at_any_segments() {
    let heights = [[3, 3, 3], [2, 2, 2], [3, 8, 3], [8, 8, 8]].map(|segments| {
        let bake = soft(
            json!({ "ground": true, "jelly": { "cube": { "size": [0.6, 0.6, 0.6], "position": [0, 0.34, 0],
                "segments": segments } } }),
            60,
        );
        [15, 59].map(|frame| {
            let at = points(&bake, "cube", frame);
            highest(&at) - lowest(&at)
        })
    });
    assert!(heights.iter().flatten().all(|height| *height > 0.36), "{heights:?}");
}

#[test]
fn a_soft_rope_and_a_balloon_keep_their_size_at_any_segments() {
    let lengths = [20, 5, 160].map(|segments| {
        let bake = soft(
            json!({ "softRope": { "cord": { "from": [0, 4, 0], "to": [1.5, 4, 0], "segments": segments,
                "pins": ["start"] } } }),
            45,
        );
        [15, 30, 44].map(|frame| -> f32 {
            points(&bake, "cord", frame).windows(2).map(|pair| distance(pair[0], pair[1])).sum()
        })
    });
    for length in lengths {
        assert!(length.iter().zip(lengths[0]).all(|(a, b)| (a - b).abs() < 0.05), "{lengths:?}");
    }
    let heights = [2, 1, 3].map(|segments| {
        let bake = soft(
            json!({ "ground": true, "balloon": { "ball": { "radius": 0.4, "position": [0, 0.8, 0],
                "segments": segments } } }),
            60,
        );
        [15, 59].map(|frame| {
            let at = points(&bake, "ball", frame);
            highest(&at) - lowest(&at)
        })
    });
    for height in heights {
        assert!(height.iter().zip(heights[0]).all(|(a, b)| (a - b).abs() < 0.05), "{heights:?}");
    }
}

#[test]
fn a_balloon_keeps_its_shape_and_pressure_swells_it() {
    let ball = |pressure: f32| {
        soft(
            json!({ "ground": true, "balloon": { "b": {
                "radius": 0.5, "position": [0, 1.2, 0], "pressure": pressure } } }),
            90,
        )
    };
    let (normal, pumped) = (ball(1.0), ball(1.5));
    let size = |bake: &Bake, frame| volume(&points(bake, "b", frame), &faces(bake, "b.faces"));
    let start = size(&normal, 0);
    assert!((0.45..0.53).contains(&start), "outward faces enclose the sphere, got {start}");
    assert_eq!(points(&normal, "b", 0).len(), 162);
    assert!((size(&normal, 89) / start - 1.0).abs() < 0.15, "{}", size(&normal, 89));
    assert!(size(&pumped, 89) / start > 1.3, "{}", size(&pumped, 89));
    let at = points(&normal, "b", 89);
    assert!(lowest(&at).abs() < 0.05, "it lands on the ground: {}", lowest(&at));
    assert!(highest(&at) > 0.8, "it does not collapse: {}", highest(&at));
}

#[test]
fn a_balloon_hangs_by_its_bottom() {
    let bake = soft(
        json!({
            "bodies": { "hand": { "shape": "sphere", "radius": 0.02, "type": "fixed", "positions": [0, 1.7, 0] } },
            "balloon": { "b": { "radius": 0.3, "position": [0, 2, 0], "attach": [{ "point": "bottom", "to": "hand" }] } },
        }),
        60,
    );
    let start = points(&bake, "b", 0);
    let bottom = (0..start.len()).min_by(|&a, &b| start[a][1].total_cmp(&start[b][1])).expect("a particle");
    let at = points(&bake, "b", 59);
    assert!(distance(at[bottom], start[bottom]) < 0.05, "{:?}", at[bottom]);
}

#[test]
fn rigid_joints_vehicle_and_soft_bodies_bake_deterministically() {
    let joints_spec = json!({
        "ground": true,
        "bodies": {
            "anchor": { "shape": "box", "size": [0.4, 0.4, 0.4], "type": "fixed", "positions": [0, 3, 0] },
            "arm": { "shape": "box", "size": [0.8, 0.2, 0.2], "positions": [0.4, 3, 0] },
            "pendulum": { "shape": "sphere", "radius": 0.2, "positions": [0.8, 2.5, 0] },
            "slider_base": { "shape": "box", "size": [0.4, 0.4, 0.4], "type": "fixed", "positions": [-2, 1.5, 0] },
            "slider_head": { "shape": "box", "size": [0.3, 0.3, 0.3], "positions": [-2, 1.5, 0.6] },
            "weight": { "shape": "sphere", "radius": 0.2, "positions": [-2, 0.8, 0.6] }
        },
        "joints": [
            { "type": "hinge", "a": "anchor", "b": "arm", "anchorA": [0.2, 0, 0], "anchorB": [-0.4, 0, 0], "axis": [0, 0, 1], "motor": { "speed": 2.0, "maxForce": 5.0 }, "multibody": true },
            { "type": "ball", "a": "arm", "b": "pendulum", "anchorA": [0.4, 0, 0], "anchorB": [0, 0.5, 0], "multibody": true },
            { "type": "slider", "a": "slider_base", "b": "slider_head", "axis": [0, 0, 1], "limits": [-0.2, 1.2] },
            { "type": "spring", "a": "slider_head", "b": "weight", "length": 0.5, "stiffness": 20.0, "damping": 1.0 }
        ]
    });
    let (_, joints_file) = bake(joints_spec.clone(), 45).expect("joints bake");
    assert_eq!(bake(joints_spec, 45).expect("joints repeat").1, joints_file);

    let vehicle_soft_spec = json!({
        "ground": true,
        "cloth": { "curtain": { "size": [1.2, 1.2], "position": [0, 3.2, 0], "segments": [6, 6], "pins": ["top"] } },
        "jelly": { "cube": { "size": [0.5, 0.5, 0.5], "position": [1.5, 1.0, 0.0], "segments": [3, 3, 3] } },
        "bodies": {
            "car": { "shape": "box", "size": [2, 0.4, 1], "positions": [-3, 0.8, 0], "density": 100 },
            "roof_box": { "shape": "box", "size": [0.3, 0.3, 0.3], "positions": [-3, 1.2, 0] }
        },
        "joints": [
            { "type": "fixed", "a": "car", "b": "roof_box", "anchorA": [0, 0.25, 0], "anchorB": [0, -0.15, 0], "multibody": true }
        ],
        "vehicle": {
            "chassis": "car",
            "wheels": [
                { "position": [0.8, -0.1, 0.55], "radius": 0.3 },
                { "position": [0.8, -0.1, -0.55], "radius": 0.3 },
                { "position": [-0.8, -0.1, 0.55], "radius": 0.3 },
                { "position": [-0.8, -0.1, -0.55], "radius": 0.3 }
            ],
            "throttle": [{ "frame": 0, "value": 2.5 }, { "frame": 44, "value": 2.5 }]
        }
    });
    let (_, vehicle_file) = bake(vehicle_soft_spec.clone(), 45).expect("vehicle bake");
    assert_eq!(bake(vehicle_soft_spec, 45).expect("vehicle repeat").1, vehicle_file);

    assert_eq!(
        blake3::hash(&joints_file).to_hex().as_str(),
        "3ab49b6fe8598eb81f297af71d9a357dc53e79e27cafa895f963dc36f6c4e174"
    );
    assert_eq!(
        blake3::hash(&vehicle_file).to_hex().as_str(),
        "96e1988b036b7056381855c6fb4bb647282fa2fa0420cc574a7589a17ba84604"
    );
}
