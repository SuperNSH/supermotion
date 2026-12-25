use std::sync::Arc;

use serde_json::{Value, json};
use supermotion_3d::bake::Bake;

use super::soft_tests::{bake, distance, points, soft};
use crate::{
    assets::AssetResolver,
    bake::{Bakes, Request},
};

fn position(bake: &Bake, name: &str, frame: u32) -> [f32; 3] {
    let track = bake.track(name).expect("a track");
    bake.pose(track, 0, f64::from(frame)).expect("a pose").position
}

fn centre(bake: &Bake, name: &str, frame: u32) -> [f32; 3] {
    let at = points(bake, name, frame);
    [0, 1, 2].map(|axis| at.iter().map(|point| point[axis]).sum::<f32>() / at.len() as f32)
}

fn close(actual: f32, expected: f32, within: f32) {
    assert!((actual - expected).abs() <= within, "{actual} is not within {within} of {expected}");
}

fn blown() -> Value {
    json!({
        "wind": [
            { "type": "wind", "x": 5, "y": 0, "z": 2 },
            { "type": "noise", "scale": 0.7, "strength": 2, "speed": 0.8, "seed": "gust" },
        ],
        "cloth": { "flag": { "size": [1.5, 1], "position": [0.75, 2, 0], "segments": [12, 8], "density": 0.2, "pins": ["left"] } },
        "softRope": { "cord": { "from": [-1, 3, 0], "to": [-1, 2, 0], "segments": 8, "pins": ["start"] } },
        "jelly": { "cube": { "size": [0.5, 0.5, 0.5], "position": [3, 1, 0] } },
        "bodies": { "ball": { "shape": "sphere", "radius": 0.3, "positions": [-3, 1, 0] } },
        "ground": true,
    })
}

#[test]
fn a_pinned_flag_moves_downwind_and_keeps_moving() {
    let windy = soft(blown(), 120);
    let mut calm = blown();
    calm.as_object_mut().expect("an object").remove("wind");
    let calm = soft(calm, 120);
    let (still, pushed) = (centre(&calm, "flag", 119), centre(&windy, "flag", 119));
    close(still[2], 0.0, 0.001);
    assert!(pushed[2] > 0.1, "{pushed:?}");
    let free = points(&windy, "flag", 0).len() - 5;
    let travelled: f32 = (90..119)
        .map(|frame| distance(points(&windy, "flag", frame)[free], points(&windy, "flag", frame + 1)[free]))
        .sum();
    assert!(travelled > 0.1, "{travelled}");
}

#[test]
fn every_kind_of_thing_is_pushed() {
    let windy = soft(blown(), 90);
    let mut calm = blown();
    calm.as_object_mut().expect("an object").remove("wind");
    let calm = soft(calm, 90);
    assert!(position(&windy, "ball", 89)[0] > position(&calm, "ball", 89)[0] + 0.5);
    for name in ["cord", "cube"] {
        let (pushed, still) = (centre(&windy, name, 89), centre(&calm, name, 89));
        assert!(pushed[0] > still[0] + 0.1, "{name}: {pushed:?} {still:?}");
    }
}

#[test]
fn a_drag_of_zero_gives_the_same_bytes_as_no_wind() {
    let mut untouched = blown();
    for (field, name) in [("cloth", "flag"), ("softRope", "cord"), ("jelly", "cube"), ("bodies", "ball")] {
        untouched[field][name]["drag"] = json!(0);
    }
    let mut calm = untouched.clone();
    calm.as_object_mut().expect("an object").remove("wind");
    let (untouched, calm) = (soft(untouched, 60), soft(calm, 60));
    for name in ["flag", "cord", "cube"] {
        for frame in 0..60 {
            assert_eq!(points(&untouched, name, frame), points(&calm, name, frame), "{name} at {frame}");
        }
    }
    for frame in 0..60 {
        assert_eq!(position(&untouched, "ball", frame), position(&calm, "ball", frame));
    }
}

#[test]
fn a_windy_scene_bakes_the_same_bytes_twice() {
    let first = bake(blown(), 45).expect("bakes").1;
    assert_eq!(first, bake(blown(), 45).expect("bakes").1);
}

#[test]
fn a_changed_field_changes_the_bake_key() {
    let key = |strength: u32| {
        let spec = json!({ "kind": "physics", "wind": [{ "type": "wind", "x": strength, "y": 0 }],
            "bodies": { "ball": { "shape": "sphere", "radius": 0.3, "positions": [0, 1, 0] } } });
        let dir = tempfile::tempdir().expect("a temp dir");
        let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
        let request = Request { name: "pile", spec: &spec, fps: 30.0, frames: 2 };
        Bakes::new(1 << 30).get(&request, &assets, dir.path(), &|| false).expect("bakes").key.clone()
    };
    assert_ne!(key(1), key(2));
}

fn drifted(frames: u32, things: Value) -> Arc<Bake> {
    let mut spec = json!({ "gravity": [0, 0, 0], "wind": [{ "type": "wind", "x": 2, "y": 0 }] });
    spec.as_object_mut().expect("an object").extend(things.as_object().expect("an object").clone());
    soft(spec, frames)
}

#[test]
fn a_body_and_a_rope_of_one_kilogram_are_dragged_up_to_the_air_speed() {
    let after_two_seconds = 2.0 * (2.0 - (1.0 - (-2.0_f32).exp()));
    let bake = drifted(
        61,
        json!({
            "bodies": { "crate": { "shape": "box", "size": [1, 1, 1], "positions": [0, 0, 0] } },
            "softRope": {
                "coarse": { "from": [0, 3, 0], "to": [0, 4, 0], "segments": 4 },
                "fine": { "from": [0, 6, 0], "to": [0, 7, 0], "segments": 20 },
            },
        }),
    );
    close(position(&bake, "crate", 60)[0], after_two_seconds, 0.03);
    for name in ["coarse", "fine"] {
        close(centre(&bake, name, 60)[0], after_two_seconds, 0.05);
    }
}

#[test]
fn a_tiny_body_under_heavy_drag_follows_the_air_without_blowing_up() {
    let bake = drifted(
        61,
        json!({
            "bodies": { "seed": { "shape": "sphere", "radius": 0.02, "positions": [0, 0, 0], "drag": 50 } },
            "cloth": { "leaf": { "size": [0.1, 0.1], "position": [0, 2, 0], "rotation": [0, 90, 0],
                "segments": [2, 2], "density": 0.01, "drag": 50 } },
        }),
    );
    close(position(&bake, "seed", 60)[0], 4.0, 0.05);
    close(centre(&bake, "leaf", 60)[0], 4.0, 0.2);
}

#[test]
fn a_flat_scene_reads_the_wind_in_pixels_per_second_with_y_down() {
    let bake = soft(
        json!({ "plane": { "pixelsPerMetre": 100 }, "gravity": [0, 0, 0],
            "wind": [{ "type": "wind", "x": 200, "y": 100 }],
            "bodies": { "disc": { "shape": "sphere", "radius": 56.419, "positions": [300, 400] } } }),
        61,
    );
    let track = bake.track("disc").expect("a track");
    let mut row = [0.0; 3];
    bake.row(track, 0, 60, &mut row);
    let travelled = 2.0 - (1.0 - (-2.0_f32).exp());
    close(row[0], 300.0 + 200.0 * travelled, 3.0);
    close(row[1], 400.0 + 100.0 * travelled, 2.0);
}

#[test]
fn a_point_field_pulls_and_fields_are_read_where_the_body_is() {
    let bake = soft(
        json!({ "gravity": [0, 0, 0], "wind": [{ "type": "point", "x": 0, "y": 0, "strength": 4, "radius": 3 }],
            "bodies": {
                "near": { "shape": "box", "size": [1, 1, 1], "positions": [2, 0, 0] },
                "far": { "shape": "box", "size": [1, 1, 1], "positions": [10, 0, 0] },
            } }),
        30,
    );
    assert!(position(&bake, "near", 29)[0] < 1.8);
    assert_eq!(position(&bake, "far", 29), [10.0, 0.0, 0.0]);
}

#[test]
fn a_wrong_wind_or_drag_is_named() {
    let ball = json!({ "shape": "sphere", "radius": 0.3, "positions": [0, 1, 0] });
    let cases = [
        (json!({ "type": "wind", "x": 1 }), "wind must be a list of fields, got {\"type\":\"wind\",\"x\":1}"),
        (json!([{ "type": "gale" }]), "wind[0].type must be wind, noise, vortex or point, got \"gale\""),
        (json!([{ "type": "wind", "x": 1 }]), "wind[0].y is missing"),
        (json!([{ "type": "wind", "x": 1, "y": "up" }]), "wind[0].y must be a number, got \"up\""),
        (json!([{ "type": "wind", "x": 1, "y": 0, "speed": 2 }]), "wind[0].speed is not a field of a wind field"),
        (
            json!([{ "type": "vortex", "x": 0, "y": 0, "strength": 1, "radius": 0 }]),
            "wind[0].radius must be above 0, got 0",
        ),
        (
            json!([{ "type": "noise", "scale": 1, "strength": 1, "seed": -1 }]),
            "wind[0].seed must be a string or a whole number from 0 to 4294967295, got -1",
        ),
    ];
    for (wind, why) in cases {
        let error = bake(json!({ "wind": wind, "bodies": { "ball": ball } }), 1).expect_err(why);
        assert!(error.to_string().contains(&format!("physics: {why}")), "{error}");
    }
    let mut heavy = ball;
    heavy["drag"] = json!(-1);
    let error = bake(json!({ "bodies": { "ball": heavy } }), 1).expect_err("a negative drag");
    assert!(error.to_string().contains("physics: bodies.ball.drag must be 0 or more, got -1"), "{error}");
}
