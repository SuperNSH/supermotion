use std::path::Path;

use serde_json::{Value, json};

use super::{Baked, Bakes, Request};
use crate::{Error, assets::AssetResolver};

const CUBE: &str = include_str!("../../../supermotion-3d/tests/fixtures/cube.gltf");

fn block(bottom: f32, top: f32) -> String {
    let mut text = String::new();
    for corner in 0..8 {
        let side = |axis: u32| if corner >> axis & 1 == 1 { 0.5 } else { -0.5 };
        let y = if side(1) > 0.0 { top } else { bottom };
        text += &format!("v {} {y} {}\n", side(0), side(2));
    }
    text + "f 1 3 4 2\nf 5 6 8 7\nf 1 2 6 5\nf 3 7 8 4\nf 1 5 7 3\nf 2 4 8 6\n"
}

fn run(dir: &Path, bakes: &Bakes, body: Value) -> Result<Baked, Error> {
    let assets = AssetResolver::from_files(dir, []).expect("a resolver");
    let spec = json!({ "kind": "physics", "ground": true, "bodies": { "a": body } });
    let request = Request { name: "pile", spec: &spec, fps: 30.0, frames: 60 };
    bakes.get(&request, &assets, dir, &|| false)
}

fn rest(baked: &Baked) -> f32 {
    let track = baked.bake.track("a").expect("a track");
    baked.bake.pose(track, 0, 59.0).expect("a pose").position[1]
}

fn model(file: &str) -> Value {
    json!({ "shape": { "hull": file }, "positions": [0, 2, 0] })
}

fn at_rest(file: &str, bytes: &str) -> f32 {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join(file), bytes).expect("writes");
    rest(&run(dir.path(), &Bakes::new(1 << 30), model(file)).expect("bakes"))
}

#[test]
fn a_model_collides_with_the_hull_of_its_own_vertices() {
    let centred = at_rest("block.obj", &block(-0.5, 0.5));
    assert!((centred - 0.5).abs() < 0.01, "{centred}");
    let standing = at_rest("block.obj", &block(0.0, 1.0));
    assert!(standing.abs() < 0.01, "{standing}");
    let scaled = CUBE.replacen(r#""mesh": 0"#, r#""mesh": 0, "scale": [2, 2, 2]"#, 1);
    assert_ne!(scaled, CUBE);
    let large = at_rest("cube.gltf", &scaled);
    assert!((large - 1.0).abs() < 0.01, "{large}");
}

#[test]
fn a_changed_model_file_bakes_again() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("block.obj");
    let bakes = Bakes::new(1 << 30);
    std::fs::write(&file, block(-0.5, 0.5)).expect("writes");
    let first = run(dir.path(), &bakes, model("block.obj")).expect("bakes");
    assert!(run(dir.path(), &bakes, model("block.obj")).expect("bakes").cached);
    std::fs::write(&file, block(-0.25, 0.25)).expect("writes");
    let second = run(dir.path(), &bakes, model("block.obj")).expect("bakes");
    assert!(!second.cached);
    assert_ne!(second.key, first.key);
    assert!(rest(&second) < rest(&first) - 0.2);
}

#[test]
fn a_model_that_cannot_collide_says_why() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("block.obj"), block(-0.5, 0.5)).expect("writes");
    std::fs::write(dir.path().join("flat.obj"), block(0.0, 0.0)).expect("writes");
    std::fs::write(dir.path().join("note.txt"), "hello").expect("writes");
    let refusal = |body: Value| run(dir.path(), &Bakes::new(1 << 30), body).expect_err("refused").to_string();
    let refused = |why: &str| format!("ERR_MOTION_INVALID: physics: {why}");
    assert_eq!(refusal(model("flat.obj")), refused("bodies.a.shape.hull flat.obj does not enclose a volume"));
    let mut extra = model("block.obj");
    extra["points"] = json!([]);
    assert_eq!(refusal(extra), refused("bodies.a.points is not a field of a model"));
    assert_eq!(refusal(model("data:model/obj;base64,dg==")), refused("a model hull is a model file, not a data: URI"));
    let unread = refusal(model("note.txt"));
    assert!(unread.starts_with(&refused("bodies.a.shape.hull note.txt: ")), "{unread}");
    let missing = refusal(model("gone.glb"));
    assert!(missing.starts_with("ERR_MOTION_INVALID: bake \"pile\": reading gone.glb: "), "{missing}");
}
