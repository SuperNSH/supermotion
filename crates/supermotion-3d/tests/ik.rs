use base64::Engine as _;
use glam::{Mat4, Vec3};
use serde_json::json;
use supermotion_3d::{LookAt, ModelAsset, Posing, Reach, load_gltf_asset};

const HAND: Vec3 = Vec3::new(2.0, 0.0, 0.0);
const ELBOW: Vec3 = Vec3::X;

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
    Reach { end: "Hand".into(), target, pole: None, weight: 1.0 }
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
