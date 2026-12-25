use base64::Engine as _;
use glam::{Mat4, Vec3};
use serde_json::json;
use supermotion_3d::{LookAt, ModelAsset, Posing, Reach, load_gltf_asset};

const HAND: Vec3 = Vec3::new(2.0, 0.0, 0.0);
const ELBOW: Vec3 = Vec3::X;

fn tail(bones: usize) -> ModelAsset {
    bent_tail(bones, 0.0)
}

fn bent_tail(bones: usize, bend: f32) -> ModelAsset {
    let count = bones + 1;
    let names: Vec<String> = (0..count).map(|at| format!("B{at}")).collect();
    let mut nodes: Vec<serde_json::Value> = names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let mut node = json!({"name": name, "translation": [if at == 0 { 0.0 } else { 1.0 }, 0, 0]});
            if at > 0 && at < bones {
                node["rotation"] = json!([0.0, 0.0, (bend * 0.5).sin(), (bend * 0.5).cos()]);
            }
            if at < bones {
                node["children"] = json!([at + 1]);
            }
            node
        })
        .collect();
    let mut bytes: Vec<u8> = Vec::new();
    for at in 0..count {
        bytes.extend(Vec3::new(at as f32, 0.0, 0.0).to_array().iter().flat_map(|value| value.to_le_bytes()));
    }
    for at in 0..count {
        bytes.extend([at as u8, 0, 0, 0]);
    }
    for _ in 0..count {
        bytes.extend([1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()));
    }
    for bone in 0..count {
        let inverse = Mat4::from_translation(Vec3::X * -(bone as f32)).to_cols_array();
        bytes.extend(inverse.iter().flat_map(|value| value.to_le_bytes()));
    }
    let indices: Vec<u8> = (0..count as u8).chain(std::iter::repeat_n(0, count.next_multiple_of(3) - count)).collect();
    bytes.extend(&indices);
    nodes.push(json!({"mesh": 0, "skin": 0}));
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let view = |offset: usize, length: usize| json!({"buffer": 0, "byteOffset": offset, "byteLength": length});
    let accessor = |view: usize, component: u32, kind: &str| json!({"bufferView": view, "componentType": component, "count": count, "type": kind});
    let mut positions = accessor(0, 5126, "VEC3");
    positions["min"] = json!([0, 0, 0]);
    positions["max"] = json!([bones, 0, 0]);
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, count]}],
        "nodes": nodes,
        "skins": [{"joints": (0..count).collect::<Vec<_>>(), "inverseBindMatrices": 3}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}, "indices": 4}]}],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len()}],
        "bufferViews": [view(0, count * 12), view(count * 12, count * 4), view(count * 16, count * 16), view(count * 32, count * 64), view(count * 96, indices.len())],
        "accessors": [positions, accessor(1, 5121, "VEC4"), accessor(2, 5126, "VEC4"), accessor(3, 5126, "MAT4"), {"bufferView": 4, "componentType": 5121, "count": indices.len(), "type": "SCALAR"}],
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the tail")
}

fn joints(model: &ModelAsset, wanted: &[Reach]) -> Vec<Vec3> {
    let parts = model.pose(&Posing { reach: wanted, ..Posing::default() }).expect("poses");
    parts[0].mesh.positions.iter().take(7).map(|&at| parts[0].matrix.transform_point3(at)).collect()
}

fn whip(target: Vec3, chain: u32) -> Reach {
    Reach { end: "B6".into(), target, pole: None, weight: 1.0, chain }
}

#[test]
fn a_longer_chain_lands_and_keeps_its_bone_lengths() {
    let model = tail(6);
    for target in [Vec3::new(3.0, 2.0, 1.0), Vec3::new(2.0, 1.0, 0.0), Vec3::new(1.0, -3.0, 0.0)] {
        let found = joints(&model, &[whip(target, 4)]);
        assert!(found[6].distance(target) < 1e-3, "{} is not {target}", found[6]);
        for pair in found.windows(2) {
            assert!((pair[0].distance(pair[1]) - 1.0).abs() < 1e-4, "{pair:?} changed length");
        }
        near(found[1], Vec3::X);
        near(found[2], Vec3::X * 2.0);
    }
    let whole = Vec3::new(2.0, 3.0, 1.0);
    assert!(joints(&model, &[whip(whole, 6)])[6].distance(whole) < 1e-3);
    assert_eq!(joints(&model, &[whip(whole, 6)]), joints(&model, &[whip(whole, 6)]));
}

#[test]
fn a_longer_chain_out_of_reach_is_straight_and_weight_zero_leaves_it() {
    let model = tail(6);
    for (at, found) in joints(&model, &[whip(Vec3::Y * 99.0, 6)]).into_iter().enumerate() {
        near(found, Vec3::Y * at as f32);
    }
    let rest = joints(&model, &[]);
    assert_eq!(joints(&model, &[Reach { weight: 0.0, ..whip(Vec3::Y, 6) }]), rest);
}

fn chain_of(model: &ModelAsset, bones: usize, target: Vec3) -> Vec<Vec3> {
    let wanted = Reach { end: format!("B{bones}"), target, pole: None, weight: 1.0, chain: bones as u32 };
    let parts = model.pose(&Posing { reach: &[wanted], ..Posing::default() }).expect("poses");
    parts[0].mesh.positions.iter().take(bones + 1).map(|&at| parts[0].matrix.transform_point3(at)).collect()
}

#[test]
fn a_longer_chain_follows_a_moving_target_without_jumping() {
    for bones in [3, 6] {
        let radius = 0.6 * bones as f32;
        for bend in [0.15, -0.15, 0.0] {
            let model = bent_tail(bones, bend);
            for tilt in [0.0f32, 0.4] {
                let mut before: Option<Vec<Vec3>> = None;
                for step in 0..=360 {
                    let (sin, cos) = (step as f32).to_radians().sin_cos();
                    let target = Vec3::new(cos, sin * tilt.cos(), sin * tilt.sin()) * radius;
                    let found = chain_of(&model, bones, target);
                    assert!(found[bones].distance(target) < 1e-3, "{} is not {target} at {step}", found[bones]);
                    for (joint, (was, now)) in before.iter().flatten().zip(&found).enumerate() {
                        let moved = was.distance(*now);
                        assert!(moved < 0.2, "joint {joint} of {bones} jumps {moved} at {step}, bend {bend}");
                    }
                    before = Some(found);
                }
            }
        }
    }
}

#[test]
fn a_straight_chain_bends_to_any_target_within_its_length() {
    for bones in [3, 6, 32] {
        let model = tail(bones);
        let length = bones as f32;
        let targets = [Vec3::X * (length * 0.5), Vec3::X * (length * -0.5), Vec3::Y * (length * 0.99)];
        for target in targets {
            let found = chain_of(&model, bones, target);
            assert!(found[bones].distance(target) < 2e-3 * length.sqrt(), "{} is not {target}", found[bones]);
            for pair in found.windows(2) {
                assert!((pair[0].distance(pair[1]) - 1.0).abs() < 1e-3, "{pair:?} changed length");
            }
        }
    }
}

#[test]
fn a_bad_chain_says_what_is_wrong() {
    let fail = |wanted: Reach| {
        tail(6).pose(&Posing { reach: &[wanted], ..Posing::default() }).err().expect("fails").message().to_owned()
    };
    assert_eq!(fail(whip(Vec3::Y, 7)), "a model reach end \"B6\" needs 7 parent nodes");
    for chain in [0, 1, 33] {
        assert_eq!(fail(whip(Vec3::Y, chain)), format!("a model reach chain must be from 2 to 32, not {chain}"));
    }
    assert_eq!(fail(Reach { pole: Some(Vec3::Z), ..whip(Vec3::Y, 3) }), "a model reach pole needs a chain of 2, not 3");
}

fn arm() -> ModelAsset {
    let mut bytes: Vec<u8> = Vec::new();
    for point in [HAND, ELBOW, Vec3::ZERO] {
        bytes.extend(point.to_array().iter().flat_map(|value| value.to_le_bytes()));
    }
    bytes.extend([2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    for _ in 0..3 {
        bytes.extend([1.0f32, 0.0, 0.0, 0.0].iter().flat_map(|value| value.to_le_bytes()));
    }
    for bone in 0..3 {
        let inverse = Mat4::from_translation(Vec3::X * -(bone as f32)).to_cols_array();
        bytes.extend(inverse.iter().flat_map(|value| value.to_le_bytes()));
    }
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let view = |offset: usize, length: usize| json!({"buffer": 0, "byteOffset": offset, "byteLength": length});
    let accessor = |view: usize, component: u32, count: usize, kind: &str| json!({"bufferView": view, "componentType": component, "count": count, "type": kind});
    let mut positions = accessor(0, 5126, 3, "VEC3");
    positions["min"] = json!([0, 0, 0]);
    positions["max"] = json!([2, 0, 0]);
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 3]}],
        "nodes": [
            {"name": "Shoulder", "children": [1]},
            {"name": "Elbow", "translation": [1, 0, 0], "children": [2]},
            {"name": "Hand", "translation": [1, 0, 0]},
            {"mesh": 0, "skin": 0},
        ],
        "skins": [{"joints": [0, 1, 2], "inverseBindMatrices": 3}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}}]}],
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len()}],
        "bufferViews": [view(0, 36), view(36, 12), view(48, 48), view(96, 192)],
        "accessors": [positions, accessor(1, 5121, 3, "VEC4"), accessor(2, 5126, 3, "VEC4"), accessor(3, 5126, 3, "MAT4")],
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the arm")
}

fn points(model: &ModelAsset, posing: &Posing<'_>) -> [Vec3; 3] {
    let parts = model.pose(posing).expect("poses");
    let part = &parts[0];
    std::array::from_fn(|at| part.matrix.transform_point3(part.mesh.positions[at]))
}

fn reach(target: Vec3) -> Reach {
    Reach { end: "Hand".into(), target, pole: None, weight: 1.0, chain: 2 }
}

fn solved(wanted: Reach) -> [Vec3; 3] {
    points(&arm(), &Posing { reach: &[wanted], ..Posing::default() })
}

#[track_caller]
fn near(found: Vec3, expected: Vec3) {
    assert!(found.distance(expected) < 1e-4, "{found} is not {expected}");
}

#[test]
fn a_reached_hand_lands_and_the_skin_follows() {
    let target = Vec3::new(0.5, 1.0, 0.5);
    let [hand, elbow, shoulder] = solved(reach(target));
    near(hand, target);
    near(shoulder, Vec3::ZERO);
    assert!((elbow.length() - 1.0).abs() < 1e-4 && (elbow.distance(hand) - 1.0).abs() < 1e-4, "{elbow}");
}

#[test]
fn a_target_out_of_reach_gives_a_straight_limb() {
    let [hand, elbow, _] = solved(reach(Vec3::new(0.0, 9.0, 0.0)));
    near(hand, Vec3::Y * 2.0);
    near(elbow, Vec3::Y);
}

#[test]
fn the_pole_picks_the_side_the_joint_bends_to() {
    for side in [1.0, -1.0] {
        let pole = Some(Vec3::new(0.0, 0.0, side * 3.0));
        let [hand, elbow, _] = solved(Reach { pole, ..reach(Vec3::X) });
        near(hand, Vec3::X);
        near(elbow, Vec3::new(0.5, 0.0, side * 0.75f32.sqrt()));
    }
}

#[test]
fn weight_blends_from_the_pose_and_zero_leaves_it() {
    let model = arm();
    let rest = points(&model, &Posing::default());
    assert_eq!(solved(Reach { weight: 0.0, ..reach(Vec3::Y) }), rest);
    let [hand, ..] = solved(Reach { weight: 0.5, ..reach(Vec3::new(0.0, 2.0, 0.0)) });
    near(hand, Vec3::new(1.0, 1.0, 0.0));
}

#[test]
fn the_floor_and_the_placement_are_in_the_world() {
    let placement = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), glam::Quat::IDENTITY, Vec3::Y);
    let wanted = [reach(Vec3::new(2.0, -3.0, 0.0))];
    let posing = Posing { reach: &wanted, floor: Some(0.0), placement, ..Posing::default() };
    let [hand, ..] = points(&arm(), &posing);
    near(placement.transform_point3(hand), Vec3::new(2.0, 0.0, 0.0));
}

#[test]
fn look_at_turns_the_front_of_a_node_to_a_point() {
    let look = |weight| [LookAt { node: "Elbow".into(), target: Vec3::new(9.0, 0.0, 0.0), weight }];
    let full = look(1.0);
    let [hand, elbow, _] = points(&arm(), &Posing { look_at: &full, ..Posing::default() });
    near(elbow, ELBOW);
    near(hand, Vec3::new(1.0, 0.0, -1.0));
    let none = look(0.0);
    assert_eq!(points(&arm(), &Posing { look_at: &none, ..Posing::default() })[0], HAND);
}

#[test]
fn a_bad_reach_says_what_is_wrong() {
    let fail = |wanted: Reach| {
        arm().pose(&Posing { reach: &[wanted], ..Posing::default() }).err().expect("fails").message().to_owned()
    };
    assert!(
        fail(Reach { end: "Paw".into(), ..reach(Vec3::Y) }).starts_with("model reach: the model has no node \"Paw\"")
    );
    assert_eq!(
        fail(Reach { end: "Elbow".into(), ..reach(Vec3::Y) }),
        "a model reach end \"Elbow\" needs two parent nodes"
    );
    assert_eq!(fail(Reach { weight: 2.0, ..reach(Vec3::Y) }), "a model reach weight must be within 0..1, not 2");
}

#[test]
fn info_lists_the_rig() {
    let rig = arm().info().expect("info").rig;
    let found: Vec<(&str, Option<&str>, Vec3)> =
        rig.iter().map(|node| (node.name.as_str(), node.parent.as_deref(), node.position)).collect();
    let expected = [("Shoulder", None, Vec3::ZERO), ("Elbow", Some("Shoulder"), ELBOW), ("Hand", Some("Elbow"), HAND)];
    assert_eq!(found, expected);
}
