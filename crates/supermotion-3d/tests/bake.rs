use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use supermotion_3d::bake::{Bake, BakeData, TrackData, Values, encode};
use supermotion_3d::{Assets, ModelPart, Object, Result, Scene, Texture, parse_scene, render};

struct Baked(Arc<Bake>);

impl Assets for Baked {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(supermotion_3d::Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(supermotion_3d::Error::new(format!("no texture {src}")))
    }

    fn bake(&mut self, key: &str) -> Result<Arc<Bake>> {
        assert_eq!(key, "k");
        Ok(self.0.clone())
    }
}

const QUARTER: [f32; 4] = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];

fn assets() -> Baked {
    let still = [0.0, 0.0, 0.0, 1.0];
    let pose = |x: f32, y: f32, q: [f32; 4]| [x, y, 0.0, q[0], q[1], q[2], q[3]];
    let poses = [
        pose(-1.0, 0.0, still),
        pose(0.0, 0.5, QUARTER),
        pose(1.0, 0.0, still),
        pose(-1.0, 1.0, still),
        pose(0.0, -0.5, QUARTER),
        pose(1.0, 0.5, QUARTER),
    ];
    let track = |name: &str, items, values| TrackData {
        name: name.to_owned(),
        items,
        values,
        names: Vec::new(),
        scale: None,
        start: None,
    };
    let mut blocks = track("blocks", 3, Values::Pose(poses.concat()));
    blocks.scale = Some(vec![[1.0; 3], [2.0, 0.5, 1.0], [1.0; 3]]);
    blocks.start = Some(vec![0, 0, 1]);
    let data = BakeData {
        kind: "lines".to_owned(),
        frames: 2,
        fps: 30.0,
        tracks: vec![blocks, track("cloth", 1, Values::Points(vec![0.0; 6]))],
        events: Vec::new(),
        event_kinds: Vec::new(),
        event_names: Vec::new(),
    };
    Baked(Arc::new(Bake::decode(encode(&data).expect("encodes")).expect("decodes")))
}

const HEAD: &str = r#""camera":{"position":[0,0,6],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio""#;

fn scene(object: &str) -> Result<Scene> {
    let mesh = format!(r#"{{"kind":"mesh","geometry":"box","args":[0.5,0.5,0.5],{object}}}"#);
    parse_scene(&format!(r#"{{{HEAD},"objects":[{mesh}]}}"#), &mut assets())
}

fn trs(scale: [f32; 3], rotation: [f32; 4], x: f32, y: f32) -> Mat4 {
    let rotation = Quat::from_array(rotation).normalize();
    Mat4::from_scale_rotation_translation(Vec3::from_array(scale), rotation, Vec3::new(x, y, 0.0))
}

fn instances(scene: &Scene) -> Vec<Mat4> {
    match scene.objects.first() {
        Some(Object::InstancedMesh { instances, .. }) => instances.iter().map(|instance| instance.matrix).collect(),
        _ => Vec::new(),
    }
}

fn written(matrices: &[Mat4], colors: &str) -> Result<Scene> {
    let list: Vec<String> = matrices.iter().map(|matrix| format!("{:?}", matrix.to_cols_array())).collect();
    scene(&format!(r#""instances":{{"matrices":[{}]{colors}}}"#, list.join(",")))
}

fn same_pixels(a: &Scene, b: &Scene) -> Result<()> {
    assert_eq!(render(a, 96, 72, 1)?.rgba, render(b, 96, 72, 1)?.rgba);
    Ok(())
}

#[test]
fn instances_from_a_bake_draw_like_the_same_matrices_written_by_hand() -> Result<()> {
    let baked =
        scene(r#""instances":{"baked":{"key":"k","track":"blocks","at":0},"colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]]}"#)?;
    let matrices = [trs([1.0; 3], [0.0, 0.0, 0.0, 1.0], -1.0, 0.0), trs([2.0, 0.5, 1.0], QUARTER, 0.0, 0.5)];
    assert_eq!(instances(&baked), matrices, "the third item has not started");
    same_pixels(&baked, &written(&matrices, r#","colors":[[1,0,0,1],[0,1,0,1]]"#)?)
}

#[test]
fn a_fractional_frame_is_blended_and_a_started_item_keeps_its_own_color() -> Result<()> {
    let baked =
        scene(r#""instances":{"baked":{"key":"k","track":"blocks","at":1},"colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]]}"#)?;
    let matrices = [
        trs([1.0; 3], [0.0, 0.0, 0.0, 1.0], -1.0, 1.0),
        trs([2.0, 0.5, 1.0], QUARTER, 0.0, -0.5),
        trs([1.0; 3], QUARTER, 1.0, 0.5),
    ];
    same_pixels(&baked, &written(&matrices, r#","colors":[[1,0,0,1],[0,1,0,1],[0,0,1,1]]"#)?)?;
    let half = scene(r#""instances":{"baked":{"key":"k","track":"blocks","at":0.5}}"#)?;
    assert_eq!(instances(&half)[0], trs([1.0; 3], [0.0, 0.0, 0.0, 1.0], -1.0, 0.5));
    Ok(())
}

#[test]
fn a_baked_mesh_follows_one_item_inside_its_own_transform() -> Result<()> {
    let lift = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0.25,0,1]";
    let baked = scene(&format!(r#""matrix":{lift},"baked":{{"key":"k","track":"blocks","item":1,"at":0}}"#))?;
    let matrix = Mat4::from_translation(Vec3::new(0.0, 0.25, 0.0)) * trs([2.0, 0.5, 1.0], QUARTER, 0.0, 0.5);
    let hand = scene(&format!(r#""matrix":{:?}"#, matrix.to_cols_array()))?;
    same_pixels(&baked, &hand)?;
    let waiting = scene(r#""baked":{"key":"k","track":"blocks","item":2,"at":0}"#)?;
    assert!(waiting.objects.is_empty(), "an item is not drawn before its first frame");
    Ok(())
}

#[test]
fn a_bake_that_cannot_be_read_says_why() {
    for (object, message) in [
        (
            r#""instances":{"baked":{"key":"k","track":"cloth","at":0}}"#,
            r#"Mesh: track "cloth" holds points, not poses"#,
        ),
        (r#""baked":{"key":"k","track":"blocks","item":3,"at":0}"#, r#"Mesh: track "blocks" has no item 3; it has 3"#),
        (r#""baked":{"key":"k","track":"none","item":0,"at":0}"#, r#"Mesh: the bake has no track "none""#),
        (
            r#""instances":{"baked":{"key":"k","track":"blocks","at":0},"colors":[[1,0,0,1]]}"#,
            r#"Mesh: instances.colors length 1 must match the 3 items of track "blocks""#,
        ),
    ] {
        assert_eq!(scene(object).expect_err(object).message(), message);
    }
}
