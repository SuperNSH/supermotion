use rapier3d::math::Vector;
use serde_json::json;

use super::{models::Models, scene, sim::Sim};

#[test]
fn a_flat_body_never_leaves_the_plane() {
    let spec = json!({ "kind": "physics", "plane": { "pixelsPerMetre": 100 }, "walls": { "y": [0, 400] }, "bodies": {
        "box": { "shape": "box", "size": [80, 40], "positions": [[200, 100], [230, 200], [180, 300]],
                 "rotations": [10, 40, 70] },
        "disc": { "shape": "sphere", "radius": 30, "positions": [210, 40], "spin": 500 },
        "hull": { "shape": "hull", "points": [[0, -30], [30, 20], [-30, 20]], "positions": [190, 0] },
    }});
    let scene = scene(&spec, &Models::new(&spec, &[]).expect("no models")).expect("a scene");
    let mut sim = Sim::new(&scene, 30.0);
    for _ in 0..480 {
        sim.advance().expect("steps");
        for found in sim.poses() {
            let (index, pose) = found.expect("finite");
            let (at, turn) = (pose.translation, pose.rotation);
            let out = [at.z, turn.x, turn.y];
            assert_eq!(out, [0.0; 3], "body {index} at step {}", sim.step);
        }
    }
}

#[test]
fn a_flat_arm_reaches_a_goal_in_pixels_and_stays_in_the_plane() {
    let tie = |a: &str, b: &str, at: f64| json!({ "type": "hinge", "a": a, "b": b, "anchorA": [at, 0], "anchorB": [-50, 0], "multibody": true });
    let spec = json!({ "kind": "physics", "plane": { "pixelsPerMetre": 100 }, "bodies": {
        "base": { "shape": "sphere", "radius": 10, "positions": [0, 0], "type": "fixed" },
        "upper": { "shape": "box", "size": [90, 10], "positions": [50, 0] },
        "fore": { "shape": "box", "size": [90, 10], "positions": [150, 0],
                  "goal": { "anchor": [50, 0], "path": [
                      { "frame": 0, "position": [200, 0] }, { "frame": 30, "position": [100, -60] } ] } },
    }, "joints": [tie("base", "upper", 0.0), tie("upper", "fore", 50.0)] });
    let scene = scene(&spec, &Models::new(&spec, &[]).expect("no models")).expect("a scene");
    let mut sim = Sim::new(&scene, 30.0);
    let mut tip = Vector::ZERO;
    for _ in 0..480 {
        sim.advance().expect("steps");
        for found in sim.poses() {
            let (index, pose) = found.expect("finite");
            assert!(pose.translation.z.abs() < 1e-5, "body {index} left the plane: {}", pose.translation.z);
            if index == 1 {
                tip = pose.transform_point(Vector::new(0.5, 0.0, 0.0));
            }
        }
    }
    assert!((tip - Vector::new(1.0, 0.6, 0.0)).length() < 0.001, "{tip:?}");
}
