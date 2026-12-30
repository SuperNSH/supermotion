use serde_json::{Value, json};
use supermotion_3d::bake::Bake;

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
        (
            ball("release", json!({ "hit": "a", "at": 1 })),
            "bodies.a.release.at is not a field; it takes hit, minStrength",
        ),
        (ball("release", json!({ "minStrength": 1 })), "bodies.a.release.hit must be the name of a body group"),
        (
            ball("release", json!({ "hit": "b", "minStrength": -1 })),
            "bodies.a.release.minStrength must be 0 or more, got -1",
        ),
        (
            ball("release", json!({ "hit": "a" })),
            "bodies.a.release.hit names \"a\", which is not another group of dynamic bodies",
        ),
        (
            json!({ "shape": "sphere", "radius": 1, "positions": [0, 0, 0], "supports": true }),
            "bodies.a.supports is only for bodies held by a release",
        ),
        (ball("neighbors", json!("b")), "bodies.a.neighbors must be a list of body names"),
    ] {
        assert_eq!(refusal(body), format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}

fn releases(bake: &Bake) -> Vec<(u32, String, Option<String>, f32)> {
    let name = |item: u32| bake.event_names()[item as usize].clone();
    bake.events()
        .iter()
        .filter(|event| bake.event_kinds()[event.kind as usize] == "release")
        .map(|event| (event.frame, name(event.a.expect("a freed body")), event.b.map(name), event.strength))
        .collect()
}

fn struck(min_strength: f64) -> Value {
    json!({ "gravity": [0, 0, 0], "bodies": {
        "pane": { "shape": "box", "size": [0.2, 2, 2], "positions": [0, 0, 0],
                  "release": { "hit": "ball", "minStrength": min_strength } },
        "ball": { "shape": "sphere", "radius": 0.2, "positions": [-4.3, 0, 0], "velocity": [4, 0, 0], "density": 50 },
    }})
}

#[test]
fn a_hit_frees_a_held_body_and_the_heavy_striker_goes_on() {
    let bake = physics(struck(2.0), 60);
    let [(frame, freed, by, strength)] = releases(&bake).try_into().expect("one release");
    assert_eq!((freed.as_str(), by.as_deref()), ("pane[0]", Some("ball[0]")));
    assert!((29..=31).contains(&frame), "{frame}");
    close(strength, 4.0, 0.1);
    for still in 0..frame {
        assert_eq!(position(&bake, "pane", 0, still), [0.0; 3], "frame {still}");
    }
    assert!(position(&bake, "pane", 0, frame + 2)[0] > 0.05);
    assert!(position(&bake, "ball", 0, 59)[0] > 0.0);
}

#[test]
fn a_touch_below_the_least_strength_frees_nothing() {
    let bake = physics(struck(5.0), 60);
    assert_eq!(position(&bake, "pane", 0, 59), [0.0; 3]);
    assert!(releases(&bake).is_empty());
    assert_eq!(bake.events().len(), 1);
}

fn row(hold: &Value, last_density: f64) -> Value {
    let mut bodies = json!({ "ball": { "shape": "sphere", "radius": 1, "density": 14, "ccd": true,
                                       "positions": [0, 0, 10], "velocity": [0, 0, -30] } });
    for item in 0..4 {
        let mut board = json!({ "shape": "box", "size": [3, 3, 0.4], "positions": [0, 0, -0.4 * f64::from(item)],
                                "density": if item == 3 { last_density } else { 0.4 } });
        board.as_object_mut().expect("a body").extend(hold.as_object().expect("fields").clone());
        bodies[format!("board{item}")] = board;
    }
    json!({ "gravity": [0, 0, 0], "bodies": bodies })
}

#[test]
fn a_striker_goes_through_held_bodies_that_touch_as_through_loose_ones() {
    let held = physics(row(&json!({ "release": { "hit": "ball" } }), 0.4), 60);
    let loose = physics(row(&json!({}), 0.4), 60);
    close(position(&held, "ball", 0, 59)[2], position(&loose, "ball", 0, 59)[2], 0.2);
    let freed: Vec<_> = releases(&held).into_iter().map(|(_, name, by, _)| (name, by.expect("a striker"))).collect();
    let pair = |name: &str, by: &str| (format!("{name}[0]"), format!("{by}[0]"));
    assert_eq!(
        freed,
        [pair("board0", "ball"), pair("board1", "board0"), pair("board2", "board1"), pair("board3", "board2")]
    );
    assert_eq!(position(&held, "board3", 0, 8), position(&held, "board3", 0, 0));
}

#[test]
fn a_body_too_heavy_for_the_blow_stays_held_and_stops_what_strikes_it() {
    let bake = physics(row(&json!({ "release": { "hit": "ball" } }), 4000.0), 60);
    assert_eq!(position(&bake, "board3", 0, 59), position(&bake, "board3", 0, 0));
    assert!(position(&bake, "ball", 0, 59)[2] > 0.0);
    assert!(releases(&bake).iter().all(|(_, name, ..)| name != "board3[0]"));
}

#[test]
fn a_body_that_lost_its_support_from_a_hit_can_free_what_it_lands_on() {
    let bake = physics(
        json!({ "bodies": {
            "base": { "shape": "box", "size": [1, 1, 1], "positions": [0, 0.5, 0], "type": "fixed" },
            "ball": { "shape": "sphere", "radius": 0.3, "density": 14, "ccd": true,
                      "positions": [-2.5, 1.7, 0], "velocity": [20, 0, 0] },
            "lower": { "shape": "box", "size": [1, 1.2, 1], "density": 0.4, "positions": [0, 1.6, 0],
                       "neighbors": ["base"], "supports": true, "release": { "hit": "ball" } },
            "upper": { "shape": "box", "size": [1, 1, 1], "density": 10, "positions": [0, 5.5, 6],
                       "neighbors": ["lower"], "supports": true, "release": { "hit": "ball" } },
            "target": { "shape": "box", "size": [1, 1, 1], "density": 0.4, "positions": [0, 1.5, 6],
                        "release": { "hit": "ball" } },
        }}),
        60,
    );
    let freed: Vec<_> = releases(&bake).into_iter().map(|(_, name, by, _)| (name, by)).collect();
    assert_eq!(
        freed,
        [
            ("lower[0]".to_owned(), Some("ball[0]".to_owned())),
            ("upper[0]".to_owned(), None),
            ("target[0]".to_owned(), Some("upper[0]".to_owned())),
        ]
    );
    assert!(position(&bake, "target", 0, 59)[1] < 0.0);
}

#[test]
fn unsupported_pieces_inherit_the_root_of_their_own_broken_support() {
    let bake = physics(
        json!({ "bodies": {
            "base": { "shape": "box", "size": [10, 1, 1], "positions": [0, 0.5, 0], "type": "fixed" },
            "ball_a": { "shape": "sphere", "radius": 0.3, "density": 14, "ccd": true,
                        "positions": [-6.5, 1.7, 0], "velocity": [20, 0, 0] },
            "ball_b": { "shape": "sphere", "radius": 0.3, "density": 14, "ccd": true,
                        "positions": [6.5, 1.7, 0], "velocity": [-20, 0, 0] },
            "lower_a": { "shape": "box", "size": [1, 1.2, 1], "density": 0.4, "positions": [-4, 1.6, 0],
                         "neighbors": ["base"], "supports": true, "release": { "hit": "ball_a" } },
            "upper_a": { "shape": "box", "size": [1, 1, 1], "density": 10, "positions": [-4, 5.5, 6],
                         "neighbors": ["lower_a"], "supports": true, "release": { "hit": "ball_a" } },
            "lower_b": { "shape": "box", "size": [1, 1.2, 1], "density": 0.4, "positions": [4, 1.6, 0],
                         "neighbors": ["base"], "supports": true, "release": { "hit": "ball_b" } },
            "upper_b": { "shape": "box", "size": [1, 1, 1], "density": 10, "positions": [4, 5.5, 6],
                         "neighbors": ["lower_b"], "supports": true, "release": { "hit": "ball_b" } },
            "target_b": { "shape": "box", "size": [1, 1, 1], "density": 0.4, "positions": [4, 1.5, 6],
                          "release": { "hit": "ball_b" } },
        }}),
        60,
    );
    assert!(
        releases(&bake).iter().any(|(_, name, by, _)| name == "target_b[0]" && by.as_deref() == Some("upper_b[0]"))
    );
    assert!(position(&bake, "target_b", 0, 59)[1] < 0.0);
}

#[test]
fn the_harder_striker_in_a_group_is_recorded_when_two_hit_together() {
    let bake = physics(
        json!({ "gravity": [0, 0, 0], "bodies": {
            "pane": { "shape": "box", "size": [0.4, 6, 2], "positions": [0, 0, 0],
                      "release": { "hit": "balls", "minStrength": 2 } },
            "balls": { "shape": "sphere", "radius": 0.2, "density": 50,
                       "positions": [[-0.401, -1.5, 0], [-0.401, 1.5, 0]],
                       "velocity": [[4, 0, 0], [12, 0, 0]] },
        }}),
        10,
    );
    let [(_, freed, by, strength)] = releases(&bake).try_into().expect("one release");
    assert_eq!((freed.as_str(), by.as_deref()), ("pane[0]", Some("balls[1]")));
    close(strength, 12.0, 0.2);
}

#[test]
fn a_body_that_lost_its_support_falls_and_the_one_below_stays() {
    let held = |y: f64, below: &str, release: Value| {
        json!({ "shape": "box", "size": [1, 1, 1], "positions": [0, y, 0], "neighbors": [below],
                "supports": true, "release": release })
    };
    let bake = physics(
        json!({ "bodies": {
            "base": { "shape": "box", "size": [3, 1, 3], "positions": [0, 0.5, 0], "type": "fixed" },
            "stone": { "shape": "sphere", "radius": 0.1, "positions": [40, 0, 0] },
            "low": held(1.5, "base", json!({ "hit": "stone" })),
            "middle": held(3.0, "low", json!(10)),
            "top": held(4.5, "middle", json!({ "hit": "stone" })),
        }}),
        60,
    );
    let freed: Vec<_> = releases(&bake).into_iter().map(|(frame, name, by, _)| (frame, name, by)).collect();
    assert_eq!(freed, [(10, "middle[0]".to_owned(), None), (10, "top[0]".to_owned(), None)]);
    assert_eq!(position(&bake, "top", 0, 10), [0.0, 4.5, 0.0]);
    assert!(position(&bake, "top", 0, 40)[1] < 4.0);
    assert_eq!(position(&bake, "low", 0, 59), [0.0, 1.5, 0.0]);
}

#[test]
fn a_burst_pushes_a_ring_outward_at_one_speed() {
    let ring: Vec<[f64; 3]> = (0..8)
        .map(|item| {
            let (sin, cos) = (f64::from(item) * std::f64::consts::FRAC_PI_4).sin_cos();
            [2.0 * cos, 0.0, 2.0 * sin]
        })
        .collect();
    let bake = physics(
        json!({ "gravity": [0, 0, 0], "burst": [{ "frame": 5, "position": [0, 0, 0], "strength": 1, "radius": 4 }],
                "bodies": {
                    "ring": { "shape": "sphere", "radius": 0.2, "positions": ring, "density": 100 },
                    "far": { "shape": "sphere", "radius": 0.2, "positions": [9, 0, 0] },
                } }),
        36,
    );
    let moved = |item: u32, frame| {
        let ([x, _, z], [from_x, _, from_z]) = (position(&bake, "ring", item, frame), position(&bake, "ring", item, 0));
        (x * from_x + z * from_z) / 2.0 - 2.0
    };
    let first = moved(0, 35);
    assert!(first > 0.1, "{first}");
    for item in 0..8 {
        close(moved(item, 5), 0.0, 0.0001);
        close(moved(item, 35), first, 0.001);
    }
    assert_eq!(position(&bake, "far", 0, 35), [9.0, 0.0, 0.0]);
}

#[test]
fn a_burst_that_cannot_be_used_says_why() {
    for (burst, message) in [
        (json!({}), "burst must be a list"),
        (json!([{ "frame": 1 }]), "burst[0].position is missing"),
        (
            json!([{ "frame": 1, "size": 2 }]),
            "burst[0].size is not a field; it takes frame, position, strength, radius, lineOfSight",
        ),
        (
            json!([{ "frame": 0.5, "position": [0, 0, 0], "strength": 1, "radius": 1 }]),
            "burst[0].frame must be a whole frame from 0, got 0.5",
        ),
        (
            json!([{ "frame": 1, "position": [0, 0, 0], "strength": 1, "radius": 0 }]),
            "burst[0].radius must be above 0, got 0",
        ),
    ] {
        let spec = json!({ "kind": "physics", "burst": burst,
                           "bodies": { "a": { "shape": "sphere", "radius": 1, "positions": [0, 0, 0] } } });
        let error = bake(&spec, 30.0, 4).expect_err("refused").to_string();
        assert_eq!(error, format!("ERR_MOTION_INVALID: physics: {message}"));
    }
}
