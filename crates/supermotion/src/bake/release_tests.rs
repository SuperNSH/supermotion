use serde_json::{Value, json};

use super::physics_tests::{bake, close, physics, pose, position};

#[test]
fn a_body_is_held_still_and_drawn_until_its_release_frame() {
    let bake = physics(
        json!({ "bodies": {
            "a": { "shape": "box", "size": [1, 1, 1], "positions": [[0, 3, 0], [5, 3, 0]], "release": [30, 0] },
            "b": { "shape": "sphere", "radius": 0.5, "positions": [10, 3, 0], "start": 10, "release": 20,
                   "velocity": [2, 0, 0] },
        }}),
        60,
    );
    for frame in 0..=30 {
        assert_eq!(position(&bake, "a", 0, frame), [0.0, 3.0, 0.0], "frame {frame}");
    }
    assert!(position(&bake, "a", 0, 45)[1] < 2.0);
    assert!(position(&bake, "a", 1, 15)[1] < 2.0);
    assert_eq!(pose(&bake, "b", 0, 9), None);
    assert_eq!(position(&bake, "b", 0, 20), [10.0, 3.0, 0.0]);
    close(position(&bake, "b", 0, 35)[0], 11.0, 0.02);
}

#[test]
fn a_held_body_stops_what_hits_it_without_moving() {
    let bake = physics(
        json!({ "gravity": [0, 0, 0], "bodies": {
            "pane": { "shape": "box", "size": [0.2, 2, 2], "positions": [0, 0, 0], "release": 45 },
            "ball": { "shape": "sphere", "radius": 0.2, "positions": [-2, 0, 0], "velocity": [4, 0, 0] },
        }}),
        40,
    );
    assert_eq!(position(&bake, "pane", 0, 39), [0.0, 0.0, 0.0]);
    assert!(position(&bake, "ball", 0, 39)[0] < -0.29);
    assert_eq!(bake.events().len(), 1);
}

#[test]
fn shattered_pieces_stay_whole_then_fall() {
    let prism = |ring: [[f64; 2]; 3]| -> Value {
        let points: Vec<[f64; 3]> = [0.0, 0.2].into_iter().flat_map(|z| ring.map(|[x, y]| [x, y, z])).collect();
        json!({ "shape": "hull", "points": points, "positions": [0, 3, 0], "release": 15 })
    };
    let bake = physics(
        json!({ "ground": true, "bodies": {
            "p0": prism([[-1.0, -1.0], [1.0, -1.0], [0.0, 0.0]]),
            "p1": prism([[1.0, -1.0], [1.0, 1.0], [0.0, 0.0]]),
            "p2": prism([[1.0, 1.0], [-1.0, 1.0], [0.0, 0.0]]),
            "p3": prism([[-1.0, 1.0], [-1.0, -1.0], [0.0, 0.0]]),
        }}),
        90,
    );
    for name in ["p0", "p1", "p2", "p3"] {
        assert_eq!(position(&bake, name, 0, 15), [0.0, 3.0, 0.0]);
        let end = position(&bake, name, 0, 89);
        assert!(end[1] < 2.0 && end.iter().all(|at| at.abs() < 4.0), "{name} {end:?}");
    }
}

#[test]
fn release_is_refused_where_nothing_can_be_released() {
    let refusal = |body: Value| {
        let spec = json!({ "kind": "physics", "bodies": { "a": body } });
        bake(&spec, 30.0, 4).expect_err("refused").to_string()
    };
    let ball = |field: &str, value: Value| {
        let mut body = json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0], "release": 3 });
        body[field] = value;
        body
    };
    for (body, message) in [
        (ball("type", json!("fixed")), "bodies.a.release is only for a dynamic body"),
        (
            json!({ "shape": "sphere", "radius": 1, "type": "kinematic", "release": 3,
                    "path": [{ "frame": 0, "position": [0, 0, 0] }] }),
            "bodies.a.release is only for a dynamic body",
        ),
        (ball("release", json!(-1)), "bodies.a.release must be a whole frame from 0, got -1"),
        (ball("release", json!([1, 2])), "bodies.a.release has 2 values for 1 bodies"),
    ] {
        assert_eq!(refusal(body), format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}
