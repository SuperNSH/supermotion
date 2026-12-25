use rapier3d::math::{Rotation, Vector};
use serde_json::{Value, json};
use supermotion_3d::bake::Bake;

use super::physics_tests::{bake, close, physics, pose, position};

fn car(throttle: f64) -> Value {
    let wheel = |x: f64, z: f64| json!({ "position": [x, -0.1, z], "radius": 0.3 });
    json!({
        "ground": true,
        "bodies": { "car": { "shape": "box", "size": [2, 0.4, 1], "positions": [0, 0.8, 0], "density": 100 } },
        "vehicle": {
            "chassis": "car",
            "wheels": [wheel(0.8, 0.55), wheel(0.8, -0.55), wheel(-0.8, 0.55), wheel(-0.8, -0.55)],
            "throttle": [{ "frame": 0, "value": 0 }, { "frame": 29, "value": 0 }, { "frame": 30, "value": throttle }],
        },
    })
}

fn upright(bake: &Bake, frame: u32) -> f32 {
    let turn = Rotation::from_array(pose(bake, "car", 0, frame).expect("a pose").1);
    (turn * Vector::Y).y
}

#[test]
fn a_car_on_flat_ground_drives_forward_and_stays_upright() {
    let bake = physics(car(3.0), 90);
    let [rest, end] = [29, 89].map(|frame| position(&bake, "car", 0, frame));
    close(rest[0], 0.0, 0.05);
    assert!(rest[1] > 0.45 && rest[1] < 0.8, "the springs hold it up, {rest:?}");
    assert!(end[0] > 4.0, "{end:?}");
    close(end[2], 0.0, 0.1);
    for frame in 0..90 {
        assert!(upright(&bake, frame) > 0.98, "frame {frame}: {}", upright(&bake, frame));
    }
    let wheels = bake.track("car.wheels").expect("a wheel track");
    assert_eq!(wheels.items, 4);
    assert_eq!(wheels.names[3], "car.wheels[3]");
    let [still, rolled] = [29, 89].map(|frame| pose(&bake, "car.wheels", 0, frame).expect("a wheel"));
    close(still.0[1], 0.3, 0.05);
    close(rolled.0[0] - position(&bake, "car", 0, 89)[0], 0.8, 0.05);
    close(rolled.0[2], 0.55, 0.1);
    let axle = Rotation::from_array(still.1) * Vector::Y;
    close(axle.z.abs(), 1.0, 0.01);
    assert_ne!(still.1, rolled.1, "the wheel turns");
}

#[test]
fn a_car_with_something_hung_in_a_multibody_joint_still_drives() {
    for [a, b] in [["car", "flag"], ["flag", "car"]] {
        for joint in ["fixed", "ball"] {
            let mut spec = car(3.0);
            spec["bodies"]["flag"] = json!({ "shape": "box", "size": [0.2, 0.2, 0.2], "positions": [0, 1.3, 0] });
            let (on_a, on_b) = if a == "car" { (0.3, -0.2) } else { (-0.2, 0.3) };
            spec["joints"] = json!([{ "type": joint, "a": a, "b": b, "anchorA": [0, on_a, 0],
                                      "anchorB": [0, on_b, 0], "multibody": true }]);
            let bake = physics(spec, 90);
            let [rest, end] = [29, 89].map(|frame| position(&bake, "car", 0, frame));
            assert!(rest[1] > 0.45 && rest[1] < 0.8, "{joint} {a} to {b}: the springs hold it up, {rest:?}");
            assert!(end[0] > 4.0, "{joint} {a} to {b}: {end:?}");
            close(end[2], 0.0, 0.1);
        }
    }
}

#[test]
fn a_car_without_throttle_stays_and_a_negative_one_reverses() {
    close(position(&physics(car(0.0), 90), "car", 0, 89)[0], 0.0, 0.05);
    assert!(position(&physics(car(-3.0), 90), "car", 0, 89)[0] < -4.0);
}

#[test]
fn a_car_climbs_over_a_bump_and_stays_upright() {
    let mut spec = car(3.0);
    spec["bodies"]["bump"] = json!({ "shape": "cylinder", "radius": 0.2, "height": 3, "positions": [3, -0.05, 0],
                                     "rotations": [90, 0, 0], "type": "fixed" });
    let bake = physics(spec, 90);
    let highest = (0..90).map(|frame| position(&bake, "car", 0, frame)[1]).fold(0.0, f32::max);
    assert!(highest > position(&bake, "car", 0, 29)[1] + 0.05, "{highest}");
    assert!(position(&bake, "car", 0, 89)[0] > 4.0);
    for frame in 0..90 {
        assert!(upright(&bake, frame) > 0.9, "frame {frame}: {}", upright(&bake, frame));
    }
}

#[test]
fn a_vehicle_that_cannot_be_built_says_why() {
    let with = |field: &str, value: Value| {
        let mut spec = car(1.0);
        spec["vehicle"][field] = value;
        spec
    };
    let mut flat = car(1.0);
    flat["plane"] = json!({ "pixelsPerMetre": 100 });
    flat["ground"] = json!(false);
    flat["bodies"]["car"] = json!({ "shape": "box", "size": [200, 40], "positions": [0, 0] });
    let mut fixed = car(1.0);
    fixed["bodies"]["car"]["type"] = json!("fixed");
    let mut taken = car(1.0);
    taken["bodies"]["car.wheels"] = json!({ "shape": "sphere", "radius": 1, "positions": [9, 9, 9] });
    for (mut spec, message) in [
        (flat, "vehicle is not for a flat scene"),
        (with("chassis", json!("van")), "vehicle.chassis names body \"van\", which does not exist"),
        (fixed, "vehicle.chassis must be a group of one dynamic body"),
        (taken, "a vehicle names its wheel track car.wheels; rename that body group"),
        (with("wheels", json!([])), "vehicle.wheels must be a list of 1 to 16 wheels"),
        (with("wheels", json!([{ "radius": 1 }])), "vehicle.wheels[0].position is missing"),
        (
            with("wheels", json!([{ "position": [0, 0, 0], "radius": 0 }])),
            "vehicle.wheels[0].radius must be above 0, got 0",
        ),
        (with("steer", json!(1)), "vehicle.steer is not a field; it takes chassis, wheels, throttle"),
        (with("throttle", json!([])), "vehicle.throttle is empty"),
        (
            with("throttle", json!([{ "frame": 3, "value": 1 }, { "frame": 3, "value": 1 }])),
            "vehicle.throttle[1].frame must be above the one before, got 3",
        ),
    ] {
        spec["kind"] = json!("physics");
        let error = bake(&spec, 30.0, 4).expect_err(message).to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}
