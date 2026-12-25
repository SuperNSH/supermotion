use rapier3d::math::{Rotation, Vector};
use serde_json::{Value, json};
use supermotion_3d::bake::Bake;

use super::physics_tests::{bake, close, physics, pose, position};

fn tip(bake: &Bake, name: &str, anchor: [f32; 3], frame: u32) -> Vector {
    let (at, turn) = pose(bake, name, 0, frame).expect("a pose");
    Vector::from_array(at) + Rotation::from_array(turn) * Vector::from_array(anchor)
}

fn arm(joint: &str, goal: Value) -> Value {
    let link = |x: f64, goal: Value| {
        let mut link = json!({ "shape": "box", "size": [0.9, 0.1, 0.1], "positions": [x, 2, 0] });
        if !goal.is_null() {
            link["goal"] = goal;
        }
        link
    };
    let tie = |a: &str, b: &str, at: f64| json!({ "type": joint, "a": a, "b": b, "anchorA": [at, 0, 0], "anchorB": [-0.5, 0, 0], "multibody": true });
    json!({
        "bodies": {
            "base": { "shape": "sphere", "radius": 0.1, "positions": [0, 2, 0], "type": "fixed" },
            "upper": link(0.5, Value::Null),
            "fore": link(1.5, goal),
        },
        "joints": [tie("base", "upper", 0.0), tie("upper", "fore", 0.5)],
    })
}

#[test]
fn an_arm_tip_follows_its_goal_within_a_millimetre() {
    let goal = json!({ "anchor": [0.5, 0, 0], "path": [
        { "frame": 0, "position": [2, 2, 0] }, { "frame": 30, "position": [1.2, 2.6, 0] } ] });
    let bake = physics(arm("hinge", goal), 60);
    for (frame, goal) in [(15, [1.6, 2.3, 0.0]), (30, [1.2, 2.6, 0.0]), (59, [1.2, 2.6, 0.0])] {
        let off = (tip(&bake, "fore", [0.5, 0.0, 0.0], frame) - Vector::from_array(goal)).length();
        let within = if frame == 59 { 0.001 } else { 0.02 };
        assert!(off < within, "frame {frame}: {off} m from the goal");
    }
}

#[test]
fn an_arm_reaching_past_its_length_settles_stretched_towards_the_goal() {
    let base = Vector::new(0.0, 2.0, 0.0);
    for joint in ["hinge", "ball"] {
        for goal in [[20.0, 9.0, 0.0], [0.0, 9.0, 0.0], [20.0, 2.0, 0.0], [2.2, 2.0, 0.0]] {
            let path = json!({ "anchor": [0.5, 0, 0], "path": [{ "frame": 0, "position": goal }] });
            let bake = physics(arm(joint, path), 120);
            let stretched = base + (Vector::from_array(goal) - base).normalize() * 2.0;
            for frame in 60..120 {
                let off = (tip(&bake, "fore", [0.5, 0.0, 0.0], frame) - stretched).length();
                assert!(off < 0.02, "{joint} {goal:?} frame {frame}: {off} m from stretched");
            }
        }
    }
}

#[test]
fn a_ball_jointed_arm_reaches_out_of_its_plane() {
    let goal = json!({ "anchor": [0.5, 0, 0], "path": [
        { "frame": 0, "position": [2, 2, 0] }, { "frame": 30, "position": [1, 1.4, 0.8] } ] });
    let bake = physics(arm("ball", goal), 60);
    let off = (tip(&bake, "fore", [0.5, 0.0, 0.0], 59) - Vector::new(1.0, 1.4, 0.8)).length();
    assert!(off < 0.001, "{off} m from the goal");
}

#[test]
fn an_arm_reaching_for_a_goal_pushes_what_is_in_the_way() {
    let goal = json!({ "anchor": [0.5, 0, 0], "path": [
        { "frame": 0, "position": [2, 2, 0] }, { "frame": 30, "position": [1, 3, 0] } ] });
    let mut spec = arm("hinge", goal);
    spec["gravity"] = json!([0, 0, 0]);
    spec["bodies"]["ball"] = json!({ "shape": "sphere", "radius": 0.2, "positions": [1.5, 2.6, 0] });
    let bake = physics(spec, 45);
    assert!(position(&bake, "ball", 0, 44)[1] > 2.9, "{:?}", position(&bake, "ball", 0, 44));
}

fn chain(multibody: bool) -> Value {
    let joints: Vec<Value> = (0..6)
        .map(|item| {
            let a = if item == 0 { "hook".to_owned() } else { format!("link[{}]", item - 1) };
            let b = if item == 5 { "weight".to_owned() } else { format!("link[{item}]") };
            json!({ "type": "ball", "a": a, "b": b, "anchorA": [if item == 0 { 0.0 } else { 0.1 }, 0, 0],
                    "anchorB": [-0.1, 0, 0], "multibody": multibody })
        })
        .collect();
    let links: Vec<[f64; 3]> = (0..5).map(|item| [0.1 + 0.2 * f64::from(item), 3.0, 0.0]).collect();
    json!({
        "bodies": {
            "hook": { "shape": "sphere", "radius": 0.05, "positions": [0, 3, 0], "type": "fixed" },
            "link": { "shape": "sphere", "radius": 0.05, "positions": links },
            "weight": { "shape": "sphere", "radius": 0.09, "positions": [1.1, 3, 0], "density": 500 },
        },
        "joints": joints,
    })
}

#[test]
fn a_multibody_chain_never_stretches() {
    let bake = physics(chain(true), 45);
    let mut lowest = 3.0_f32;
    for frame in 0..45 {
        let end = tip(&bake, "weight", [-0.1, 0.0, 0.0], frame);
        let last = (0..5).map(|item| {
            let (at, turn) = pose(&bake, "link", item, frame).expect("a pose");
            let turn = Rotation::from_array(turn);
            [-0.1, 0.1].map(|x| Vector::from_array(at) + turn * Vector::new(x, 0.0, 0.0))
        });
        let mut ends = vec![Vector::new(0.0, 3.0, 0.0)];
        ends.extend(last.flatten());
        ends.push(end);
        for pair in ends.chunks(2) {
            close((pair[0] - pair[1]).length(), 0.0, 0.002);
        }
        lowest = lowest.min(end.y);
    }
    assert!(lowest < 2.05, "the weight swings down, {lowest}");
}

#[test]
fn a_light_limb_swings_the_same_with_and_without_multibody() {
    let limb = |x: f64| json!({ "shape": "box", "size": [0.4, 0.1, 0.1], "positions": [x, 0, 0] });
    for joint in ["ball", "hinge"] {
        let tie = |a: &str, b: &str, at: f64, multibody| {
            json!({ "type": joint, "a": a, "b": b,
            "anchorA": [at, 0, 0], "anchorB": [-0.2, 0, 0], "multibody": multibody })
        };
        let [chained, plain] = [true, false].map(|multibody| {
            physics(
                json!({ "bodies": {
                    "base": { "shape": "sphere", "radius": 0.05, "positions": [0, 0, 0], "type": "fixed" },
                    "upper": limb(0.2),
                    "fore": limb(0.6),
                }, "joints": [tie("base", "upper", 0.0, multibody), tie("upper", "fore", 0.2, multibody)] }),
                30,
            )
        });
        for (name, frame) in [("upper", 10), ("upper", 20), ("fore", 10), ("fore", 20), ("fore", 29)] {
            let [a, b] = [&chained, &plain].map(|bake| Vector::from_array(position(bake, name, 0, frame)));
            assert!((a - b).length() < 0.03, "{joint} {name} at {frame}: {a} against {b}");
        }
    }
}

fn hung(multibody: bool, joints: Value) -> Value {
    let mut ties = vec![json!({ "type": "fixed", "a": "base", "b": "arm", "anchorA": [0.15, 0, 0],
                                "anchorB": [-0.85, 0, 0], "multibody": multibody })];
    ties.extend(joints.as_array().expect("joints").iter().cloned());
    let load = |x: f64| json!({ "shape": "box", "size": [0.3, 0.3, 0.3], "positions": [x, 1.4, 0] });
    json!({ "ground": true, "bodies": {
        "base": { "shape": "box", "size": [0.3, 0.3, 0.3], "type": "fixed", "positions": [-1, 2, 0] },
        "arm": { "shape": "box", "size": [1.6, 0.12, 0.5], "positions": [0, 2, 0] },
        "one": load(0.6),
        "two": load(-0.2),
    }, "joints": ties })
}

#[test]
fn a_rope_and_a_spring_hold_what_hangs_from_a_multibody_chain() {
    let tie = |kind: &str, body: &str, x: f64| {
        json!({ "type": kind, "a": "arm", "b": body,
        "anchorA": [x, -0.06, 0], "anchorB": [0, 0.15, 0] })
    };
    let turned = |mut joint: Value| {
        for (one, two) in [("a", "b"), ("anchorA", "anchorB")] {
            let (from, to) = (joint[one].clone(), joint[two].clone());
            (joint[one], joint[two]) = (to, from);
        }
        joint
    };
    for joints in [
        json!([tie("rope", "one", 0.6), tie("spring", "two", -0.2)]),
        json!([turned(tie("rope", "one", 0.6)), turned(tie("spring", "two", -0.2))]),
        json!([tie("rope", "one", 0.1), tie("spring", "two", 0.6)]),
    ] {
        let [chained, plain] = [true, false].map(|multibody| physics(hung(multibody, joints.clone()), 60));
        for (name, frame) in [("one", 10), ("one", 30), ("one", 59), ("two", 10), ("two", 30), ("two", 59)] {
            let [a, b] = [&chained, &plain].map(|bake| Vector::from_array(position(bake, name, 0, frame)));
            assert!((a - b).length() < 0.05, "{name} at {frame}: {a} against {b}, {joints}");
        }
    }
}

#[test]
fn a_multibody_hinge_keeps_its_limits_and_runs_its_motor() {
    let turn = |joint: Value| {
        let spec = json!({ "gravity": [0, 0, 0], "bodies": {
            "base": { "shape": "sphere", "radius": 0.1, "positions": [0, 0, 0], "type": "fixed" },
            "wheel": { "shape": "box", "size": [1, 0.2, 0.2], "positions": [0, 0, 0] },
        }, "joints": [joint] });
        let bake = physics(spec, 61);
        let angle = |frame| Rotation::from_array(pose(&bake, "wheel", 0, frame).expect("a pose").1) * Vector::X;
        [30, 60].map(|frame| angle(frame).y.atan2(angle(frame).x).to_degrees())
    };
    let free = json!({ "type": "hinge", "a": "base", "b": "wheel", "multibody": true, "motor": { "speed": 45 } });
    let [one, two] = turn(free.clone());
    close(one, 45.0, 2.0);
    close(two, 90.0, 3.0);
    let mut limited = free;
    limited["limits"] = json!([0, 30]);
    let [_, held] = turn(limited);
    close(held, 30.0, 2.0);
}

#[test]
fn a_thrown_ragdoll_keeps_the_velocity_of_its_first_body() {
    let spec = json!({ "gravity": [0, 0, 0], "bodies": {
        "torso": { "shape": "box", "size": [0.4, 0.6, 0.2], "positions": [0, 0, 0], "velocity": [2, 0, 0] },
        "head": { "shape": "sphere", "radius": 0.2, "positions": [0, 0.55, 0] },
    }, "joints": [
        { "type": "ball", "a": "torso", "b": "head", "anchorA": [0, 0.35, 0], "anchorB": [0, -0.2, 0],
          "multibody": true },
    ] });
    let bake = physics(spec, 31);
    close(position(&bake, "torso", 0, 30)[0], 2.0, 0.02);
    close(position(&bake, "head", 0, 30)[0], 2.0, 0.02);
    close(position(&bake, "head", 0, 30)[1], 0.55, 0.02);
}

#[test]
fn a_moving_body_carries_a_chain_through_an_ordinary_joint() {
    let spec = json!({ "bodies": {
        "hand": { "shape": "sphere", "radius": 0.1, "type": "kinematic",
                  "path": [{ "frame": 0, "position": [0, 3, 0] }, { "frame": 30, "position": [2, 3, 0] }] },
        "bag": { "shape": "sphere", "radius": 0.2, "positions": [0, 2, 0] },
        "tag": { "shape": "sphere", "radius": 0.1, "positions": [0, 1.5, 0] },
    }, "joints": [
        { "type": "ball", "a": "hand", "b": "bag", "anchorB": [0, 1, 0] },
        { "type": "ball", "a": "bag", "b": "tag", "anchorB": [0, 0.5, 0], "multibody": true },
    ] });
    let bake = physics(spec, 90);
    for frame in [15, 45, 89] {
        let hand = Vector::from_array(position(&bake, "hand", 0, frame));
        close((tip(&bake, "bag", [0.0, 1.0, 0.0], frame) - hand).length(), 0.0, 0.02);
        let bag = Vector::from_array(position(&bake, "bag", 0, frame));
        close((tip(&bake, "tag", [0.0, 0.5, 0.0], frame) - bag).length(), 0.0, 0.002);
    }
    assert!(position(&bake, "tag", 0, 45)[0] > 2.0);
}

#[test]
fn a_chain_or_goal_that_cannot_be_built_says_why() {
    let tie = |a: &str, b: &str| json!({ "type": "ball", "a": a, "b": b, "multibody": true });
    let spec = |extra: Value, joints: Value| {
        let ball = json!({ "shape": "sphere", "radius": 0.1, "positions": [0, 0, 0] });
        let mut spec = json!({ "kind": "physics", "bodies": { "a": ball, "b": ball, "c": ball }, "joints": joints });
        for (field, value) in extra.as_object().expect("an object") {
            let (body, field) = field.split_once('.').expect("body.field");
            spec["bodies"][body][field] = value.clone();
            if value == "kinematic" {
                spec["bodies"][body]["path"] = json!([{ "frame": 0, "position": [0, 0, 0] }]);
                spec["bodies"][body].as_object_mut().expect("a body").remove("positions");
            }
        }
        spec
    };
    let goal = json!({ "path": [{ "frame": 0, "position": [0, 0, 0] }] });
    let none = || json!({});
    for (extra, joints, message) in [
        (none(), json!([tie("a", "b"), tie("c", "b")]), "joint 1: b already hangs from another multibody joint"),
        (none(), json!([tie("a", "b"), tie("b", "c"), tie("c", "a")]), "joint 2 closes a loop; leave multibody off it"),
        (
            json!({ "b.type": "fixed" }),
            json!([tie("a", "b")]),
            "joint 0: with multibody, b must be a dynamic body without velocity or spin",
        ),
        (
            json!({ "b.velocity": [1, 0, 0] }),
            json!([tie("a", "b")]),
            "joint 0: with multibody, b must be a dynamic body without velocity or spin",
        ),
        (
            json!({ "a.type": "kinematic" }),
            json!([tie("a", "b")]),
            "joint 0: with multibody, a cannot be kinematic; tie a moving body to the chain without it",
        ),
        (json!({ "a.release": 3 }), json!([tie("a", "b")]), "joint 0: a multibody joint takes no body with a release"),
        (
            none(),
            json!([{ "type": "ball", "a": "a", "b": "b", "multibody": 1 }]),
            "joint 0.multibody must be true or false, got 1",
        ),
        (
            none(),
            json!([{ "type": "rope", "a": "a", "b": "b", "multibody": true }]),
            "joint 0.multibody is not a field of a rope",
        ),
        (
            json!({ "c.goal": goal.clone() }),
            json!([tie("a", "b")]),
            "bodies.c.goal needs a joint with multibody: true whose b is c",
        ),
        (json!({ "b.goal": 3 }), json!([tie("a", "b")]), "bodies.b.goal must be { path, anchor }, got 3"),
        (json!({ "b.goal": { "path": [] } }), json!([tie("a", "b")]), "bodies.b.goal.path is empty"),
        (
            json!({ "b.goal": { "path": [{ "frame": 0, "position": [0, 0, 0], "rotation": [0, 0, 1] }] } }),
            json!([tie("a", "b")]),
            "bodies.b.goal.path places a point, so its keys take no rotation",
        ),
        (
            json!({ "b.goal": goal, "b.positions": [[0, 0, 0], [1, 0, 0]] }),
            json!([tie("a", "b[0]")]),
            "bodies.b.goal is for a group of one body",
        ),
    ] {
        let error = bake(&spec(extra, joints), 30.0, 4).expect_err(message).to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}
