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
