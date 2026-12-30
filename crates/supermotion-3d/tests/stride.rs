use base64::Engine as _;
use serde_json::{Value, json};
use supermotion_3d::{ModelAsset, load_gltf_asset};

const TIMES: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const LEFT: [[f32; 3]; 5] = [[0.1, 0.0, 0.5], [0.1, 0.0, 0.0], [0.1, 0.0, -0.5], [0.1, 0.3, 0.0], [0.1, 0.0, 0.5]];
const RIGHT: [[f32; 3]; 5] =
    [[-0.1, 0.0, -0.5], [-0.1, 0.3, 0.0], [-0.1, 0.0, 0.5], [-0.1, 0.0, 0.0], [-0.1, 0.0, -0.5]];

const TRIANGLE: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

fn walker(names: [&str; 2]) -> ModelAsset {
    let bytes: Vec<u8> = TIMES
        .iter()
        .chain(LEFT.as_flattened())
        .chain(RIGHT.as_flattened())
        .chain(TRIANGLE.as_flattened())
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let buffer = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let view = |offset: usize, length: usize| json!({ "buffer": 0, "byteOffset": offset, "byteLength": length });
    let moves = |view: usize| json!({ "bufferView": view, "componentType": 5126, "count": 5, "type": "VEC3" });
    let channel = |node: usize| json!({ "sampler": node, "target": { "node": node, "path": "translation" } });
    let document: Value = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0, 1] }],
        "nodes": [{ "name": names[0], "mesh": 0 }, { "name": names[1] }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 3 } }] }],
        "animations": [{
            "name": "Walk",
            "samplers": [{ "input": 0, "output": 1 }, { "input": 0, "output": 2 }],
            "channels": [channel(0), channel(1)],
        }],
        "buffers": [{ "uri": format!("data:application/octet-stream;base64,{buffer}"), "byteLength": bytes.len() }],
        "bufferViews": [view(0, 20), view(20, 60), view(80, 60), view(140, 36)],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 5, "type": "SCALAR", "min": [0], "max": [1] },
            moves(1),
            moves(2),
            { "bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] },
        ],
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the walker")
}

#[test]
fn a_walk_clip_knows_how_far_one_loop_goes() {
    let stride = |names| walker(names).info().expect("info").clips[0].stride;
    let measured = stride(["LeftFoot", "RightFoot"]).expect("a stride");
    assert!((measured - 2.0).abs() < 0.05, "{measured}");
    assert_eq!(stride(["ankle.L", "ankle.R"]), Some(measured));
    assert_eq!(stride(["Hand", "Head"]), None);
}
