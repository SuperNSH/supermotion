use std::sync::Arc;

use base64::Engine as _;
use glam::{Mat4, Quat, Vec3};
use serde_json::{Value, json};
use supermotion_3d::{
    Assets, Image, ModelAsset, ModelPart, Object, Result, Scene, Texture, flatten_children, load_gltf_asset,
    parse_scene, posed_nodes, render,
};

const SIZE: u32 = 96;
const SHOULDER: Vec3 = Vec3::new(0.25, 0.75, 0.0);
const HAND: Vec3 = Vec3::new(1.25, 0.75, 0.0);
const QUARTER_TURN: [f32; 4] = [0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2];

#[derive(Default)]
struct Buffer {
    bytes: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Buffer {
    fn add(&mut self, component: u32, kind: &str, count: usize, raw: &[u8]) -> usize {
        self.bytes.resize(self.bytes.len().next_multiple_of(4), 0);
        self.views.push(json!({"buffer": 0, "byteOffset": self.bytes.len(), "byteLength": raw.len()}));
        self.bytes.extend_from_slice(raw);
        let view = self.views.len() - 1;
        self.accessors.push(json!({"bufferView": view, "componentType": component, "count": count, "type": kind}));
        view
    }

    fn floats<const N: usize>(&mut self, rows: &[[f32; N]]) -> usize {
        let raw: Vec<u8> = rows.iter().flatten().flat_map(|value| value.to_le_bytes()).collect();
        let index = self.add(5126, ["SCALAR", "VEC2", "VEC3", "VEC4"][N - 1], rows.len(), &raw);
        for (key, pick) in [("min", f32::min as fn(f32, f32) -> f32), ("max", f32::max as fn(f32, f32) -> f32)] {
            let bound = |axis: usize| rows.iter().map(|row| row[axis]).reduce(pick).expect("a row");
            self.accessors[index][key] = json!((0..N).map(bound).collect::<Vec<f32>>());
        }
        index
    }
}

fn sheet(half: f32, height: f32) -> [[f32; 3]; 4] {
    [[-half, height, 0.0], [half, height, 0.0], [half, 0.0, 0.0], [-half, 0.0, 0.0]]
}

fn doll() -> ModelAsset {
    let mut buffer = Buffer::default();
    let collar = [[-0.1, 0.3, 0.0], [0.1, 0.3, 0.0], [0.0, 0.5, 0.0]];
    let skin = [&sheet(0.25, 1.0)[..], &sheet(0.25, 1.0)[..], &collar[..]].concat();
    let joints: Vec<u8> = [vec![[0u8, 0, 0, 0]; 4], vec![[1, 0, 0, 0]; 4], vec![[0, 1, 0, 0]; 3]].concat().concat();
    let whole = [1.0f32, 0.0, 0.0, 0.0];
    let weights = [vec![whole; 8], vec![[0.6, 0.4, 0.0, 0.0]; 3]].concat();
    let skin = json!({
        "attributes": {
            "POSITION": buffer.floats(&skin),
            "JOINTS_0": buffer.add(5121, "VEC4", 11, &joints),
            "WEIGHTS_0": buffer.floats(&weights),
        },
        "indices": buffer.add(5121, "SCALAR", 15, &[0, 2, 1, 0, 3, 2, 4, 6, 5, 4, 7, 6, 8, 9, 10]),
        "material": 0,
    });
    let hat = json!({
        "attributes": {"POSITION": buffer.floats(&sheet(0.3, 0.5))},
        "indices": buffer.add(5121, "SCALAR", 6, &[0, 2, 1, 0, 3, 2]),
        "material": 0,
    });
    let times = buffer.floats(&[[0.0], [1.0]]);
    let still = [0.0, 0.0, 0.0, 1.0];
    let clip = |name: &str, moves: &[(usize, &str, usize)]| {
        let samplers: Vec<Value> =
            moves.iter().map(|(_, _, output)| json!({"input": times, "output": output})).collect();
        let channel = |(sampler, (node, path, _)): (usize, &(usize, &str, usize))| json!({"sampler": sampler, "target": {"node": node, "path": path}});
        json!({"name": name, "samplers": samplers, "channels": moves.iter().enumerate().map(channel).collect::<Vec<_>>()})
    };
    let turn = buffer.floats(&[still, QUARTER_TURN]);
    let rise = buffer.floats(&[[0.0, 0.0, 0.0], [0.0, 0.5, 0.0]]);
    let shrink = buffer.floats(&[[1.0; 3], [0.0; 3]]);
    let animations = [
        clip("Wave", &[(2, "rotation", turn)]),
        clip("Lift", &[(0, "translation", rise), (3, "rotation", turn), (1, "rotation", turn)]),
        clip("Vanish", &[(4, "scale", shrink)]),
    ];
    let encoded = base64::engine::general_purpose::STANDARD.encode(&buffer.bytes);
    let document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 6]}],
        "nodes": [
            {"name": "Body", "children": [1, 2]},
            {"name": "Head", "translation": [0, 1, 0], "children": [5]},
            {"name": "Shoulder", "translation": SHOULDER.to_array(), "children": [3]},
            {"name": "Elbow", "translation": [0.5, 0, 0], "children": [4]},
            {"name": "Hand", "translation": [0.5, 0, 0]},
            {"name": "Hat", "translation": [0, 1, 0], "mesh": 1},
            {"name": "Skin", "mesh": 0, "skin": 0},
        ],
        "skins": [{"joints": [0, 1]}],
        "materials": [{"doubleSided": true, "pbrMetallicRoughness": {"metallicFactor": 0}}],
        "meshes": [{"primitives": [skin]}, {"primitives": [hat]}],
        "animations": animations,
        "buffers": [{"uri": format!("data:application/octet-stream;base64,{encoded}"), "byteLength": buffer.bytes.len()}],
        "bufferViews": buffer.views,
        "accessors": buffer.accessors,
    });
    load_gltf_asset(document.to_string().as_bytes()).expect("loads the doll")
}

struct Shelf(Arc<ModelAsset>);

impl Shelf {
    fn new() -> Self {
        Self(Arc::new(doll()))
    }

    fn scene(&mut self, objects: Value, lights: Value) -> Result<Scene> {
        let scene = json!({
            "camera": {"position": [0.5, 1.25, 5], "target": [0.5, 1.25, 0], "up": [0, 1, 0], "orthoHeight": 3, "near": 0.1, "far": 100},
            "environment": "none",
            "toneMapping": "linear",
            "shadows": true,
            "antialias": 1,
            "lights": lights,
            "objects": objects,
        });
        parse_scene(&scene.to_string(), self)
    }

    fn doll(&mut self, fields: Value) -> Result<Vec<Object>> {
        self.scene(json!([model(fields)]), json!([])).map(|scene| scene.objects)
    }

    fn fails(&mut self, objects: Value) -> String {
        self.scene(objects, json!([])).err().expect("an error").message().to_owned()
    }
}

impl Assets for Shelf {
    fn model(&mut self, _src: &str) -> Result<Arc<Vec<ModelPart>>> {
        self.0.evaluate(None, 0.0, false).map(Arc::new)
    }

    fn model_asset(&mut self, _src: &str) -> Result<Option<Arc<ModelAsset>>> {
        Ok(Some(self.0.clone()))
    }

    fn texture(&mut self, _src: &str) -> Result<Arc<Texture>> {
        Texture::from_linear_rgba8(1, 1, &[255; 4]).map(Arc::new)
    }
}

fn model(fields: Value) -> Value {
    let mut object = json!({"kind": "model", "component": "Mesh", "src": "doll.glb"});
    object.as_object_mut().expect("an object").extend(fields.as_object().expect("fields").clone());
    object
}

fn cube(matrix: Mat4) -> Value {
    json!({"kind": "mesh", "component": "Mesh", "geometry": "box", "args": [0.1, 0.1, 0.1], "matrix": matrix.to_cols_array()})
}

fn wall() -> Value {
    let matrix = Mat4::from_translation(Vec3::NEG_Z).to_cols_array();
    json!({"kind": "mesh", "component": "Mesh", "geometry": "plane", "args": [8, 8], "matrix": matrix})
}

fn on_node(node: &str, objects: Value) -> Value {
    json!({"objects": [{"kind": "nodeGroup", "node": node, "objects": objects}]})
}

fn matrix_of(object: &Object) -> Mat4 {
    let Object::Mesh { matrix, .. } = object else { panic!("a mesh") };
    *matrix
}

fn last_matrix(objects: &[Object]) -> Mat4 {
    matrix_of(objects.last().expect("an object"))
}

fn near(found: Mat4, expected: Mat4) {
    assert!(found.abs_diff_eq(expected, 1e-5), "{found} is not {expected}");
}

fn triangles(objects: &[Object]) -> Vec<[Vec3; 3]> {
    let mut found = Vec::new();
    for object in objects {
        let Object::Mesh { mesh, matrix, .. } = object else { panic!("a mesh") };
        for corners in mesh.indices.as_chunks::<3>().0 {
            found.push(corners.map(|index| matrix.transform_point3(mesh.positions[index as usize])));
        }
    }
    found
}

fn top(objects: &[Object]) -> f32 {
    triangles(objects).as_flattened().iter().map(|point| point.y).fold(f32::NEG_INFINITY, f32::max)
}

fn drawn(scene: &Scene) -> Result<Image> {
    let image = render(scene, SIZE, SIZE, 1)?;
    assert_eq!(image.rgba, render(scene, SIZE, SIZE, 4)?.rgba, "one and four threads paint the same bytes");
    Ok(image)
}

fn at(image: &Image, x: f32, y: f32) -> u8 {
    let pixels = SIZE as f32 / 3.0;
    let (column, row) = ((x - 0.5) * pixels + 48.0, 48.0 - (y - 1.25) * pixels);
    image.rgba[(row as usize * SIZE as usize + column as usize) * 4]
}

#[test]
fn child_follows_clip() -> Result<()> {
    let mut shelf = Shelf::new();
    let turn = Quat::from_rotation_z(0.5);
    let placement = Mat4::from_scale_rotation_translation(Vec3::splat(2.0), turn, Vec3::new(1.0, -2.0, 3.0));
    let grip = Mat4::from_rotation_translation(Quat::from_rotation_x(0.3), Vec3::new(0.0, 0.1, 0.0));
    for time in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let objects = shelf.doll(json!({
            "matrix": placement.to_cols_array(),
            "animation": "Wave",
            "animationTime": time,
            "animationLoop": false,
            "children": on_node("Hand", json!([cube(grip)])),
        }))?;
        let raised = Quat::IDENTITY.slerp(Quat::from_array(QUARTER_TURN), time);
        let hand = Mat4::from_rotation_translation(raised, SHOULDER) * Mat4::from_translation(Vec3::X);
        near(last_matrix(&objects), placement * hand * grip);
    }
    Ok(())
}

#[test]
fn child_follows_reach() -> Result<()> {
    let goal = Vec3::new(3.5, 1.5, 0.25);
    let objects = Shelf::new().doll(json!({
        "matrix": Mat4::from_translation(Vec3::new(3.0, 0.25, 0.0)).to_cols_array(),
        "reach": [{"end": "Hand", "target": goal.to_array()}],
        "children": on_node("Hand", json!([cube(Mat4::IDENTITY)])),
    }))?;
    let found = last_matrix(&objects).w_axis.truncate();
    assert!(found.distance(goal) < 1e-4, "{found} is not the goal {goal}");
    Ok(())
}

#[test]
fn child_light() -> Result<()> {
    let mut shelf = Shelf::new();
    let lamp = |at: Vec3| json!({"type": "point", "intensity": 6, "position": at.to_array(), "target": [0, 0, 0]});
    let group = json!({"objects": [{"kind": "nodeGroup", "node": "Hand", "lights": [lamp(Vec3::ZERO)]}]});
    let held = shelf.scene(json!([wall(), model(json!({"children": group}))]), json!([]))?;
    let typed = shelf.scene(json!([wall(), model(json!({}))]), json!([lamp(HAND)]))?;
    let dark = shelf.scene(json!([wall(), model(json!({}))]), json!([]))?;
    assert_eq!(held.lights[0].position, HAND);
    let picture = drawn(&held)?;
    assert_eq!(picture.rgba, drawn(&typed)?.rgba, "the held lamp lights the scene as one typed at its place");
    assert_ne!(picture.rgba, drawn(&dark)?.rgba, "the lamp lights something");
    Ok(())
}

#[test]
fn hide_skin() -> Result<()> {
    let mut shelf = Shelf::new();
    assert_eq!(top(&shelf.doll(json!({}))?), 2.5, "the hat is the highest");
    assert_eq!(top(&shelf.doll(json!({"hide": ["Head"]}))?), 1.0, "nothing is left above the neck");
    let sun = json!([{"type": "directional", "intensity": 2, "position": [-4, 1.5, 4], "target": [0, 1.5, 0]}]);
    let mut shaded =
        |fields: Value| shelf.scene(json!([wall(), model(fields)]), sun.clone()).and_then(|scene| drawn(&scene));
    let (whole, hidden) = (shaded(json!({}))?, shaded(json!({"hide": ["Head"]}))?);
    let (head, body, open) = ((1.0, 1.5), (1.0, 0.5), (1.7, 1.5));
    assert!(at(&whole, head.0, head.1) < at(&whole, open.0, open.1) / 2, "the head shades the wall");
    let shade = at(&hidden, head.0, head.1).abs_diff(at(&hidden, open.0, open.1));
    assert!(shade < 4, "a hidden head has no shadow");
    assert!(at(&hidden, body.0, body.1) < at(&hidden, open.0, open.1) / 2, "the body still shades the wall");
    Ok(())
}

#[test]
fn only_equals_rest() -> Result<()> {
    let mut shelf = Shelf::new();
    let sorted = |mut found: Vec<[Vec3; 3]>| {
        found.sort_by_key(|corners| corners.map(|corner| corner.to_array().map(f32::to_bits)));
        found
    };
    let whole = sorted(triangles(&shelf.doll(json!({}))?));
    assert_eq!(whole.len(), 7);
    for (node, count) in [("Head", 4), ("Hat", 2), ("Body", 7), ("Hand", 0), ("Skin", 5)] {
        let mut both = triangles(&shelf.doll(json!({"only": [node]}))?);
        assert_eq!(both.len(), count, "only {node}");
        both.extend(triangles(&shelf.doll(json!({"hide": [node]}))?));
        assert_eq!(sorted(both), whole, "{node}: every triangle is drawn once");
    }
    Ok(())
}

#[test]
fn pose_matches_picture() -> Result<()> {
    let mut shelf = Shelf::new();
    let posing = json!({
        "matrix": Mat4::from_scale_rotation_translation(Vec3::splat(1.5), Quat::from_rotation_y(0.4), Vec3::Y).to_cols_array(),
        "animations": [{"clip": "Wave", "time": 0.7, "weight": 0.6}, {"clip": "Lift", "time": 0.4, "weight": 0.4}],
        "reach": [{"end": "Hand", "target": [1, 2, 1], "weight": 0.5}],
    });
    let nodes = posed_nodes(&shelf.0, &posing)?;
    let place = |name: &str| nodes.iter().find(|(node, _)| node == name).expect("the node").1;
    let names: Vec<&str> = nodes.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Body", "Head", "Shoulder", "Elbow", "Hand", "Hat", "Skin"]);
    for (name, matrix) in &nodes {
        let mut fields = posing.clone();
        fields["children"] = on_node(name, json!([cube(Mat4::IDENTITY)]));
        let objects = shelf.doll(fields)?;
        near(last_matrix(&objects), *matrix);
        assert!(objects.iter().any(|object| matrix_of(object) == place("Hat")), "the hat is drawn at its node");
    }
    assert_ne!(
        place("Hand"),
        posed_nodes(&shelf.0, &json!({"matrix": posing["matrix"]}))?[4].1,
        "the clips move the hand"
    );
    Ok(())
}

#[test]
fn node_scale_is_kept_or_ignored() -> Result<()> {
    let mut shelf = Shelf::new();
    let placement = Mat4::from_scale(Vec3::splat(3.0));
    let mut sized = |scale: Value| -> Result<Mat4> {
        let group = json!({"kind": "nodeGroup", "node": "Hand", "nodeScale": scale, "objects": [cube(Mat4::IDENTITY)]});
        let objects = shelf.doll(json!({
            "matrix": placement.to_cols_array(),
            "nodeOverrides": {"Hand": {"scale": [2, 2, 1]}},
            "children": {"objects": [group]},
        }))?;
        Ok(last_matrix(&objects))
    };
    let at = Mat4::from_translation(HAND * 3.0);
    let grown = at * Mat4::from_scale(Vec3::new(6.0, 6.0, 3.0));
    near(sized(Value::Null)?, grown);
    near(sized(json!("keep"))?, grown);
    near(sized(json!("ignore"))?, at);
    let error = sized(json!("half")).expect_err("no such scale").message().to_owned();
    assert_eq!(error, "Group3D: nodeScale must be \"keep\" or \"ignore\", not \"half\"");
    Ok(())
}

#[test]
fn children_of_a_node_scaled_to_nothing_are_not_drawn() -> Result<()> {
    let mut shelf = Shelf::new();
    for (time, count) in [(0.5, 3), (1.0, 2)] {
        let fields = json!({
            "animation": "Vanish",
            "animationTime": time,
            "animationLoop": false,
            "children": on_node("Hand", json!([cube(Mat4::IDENTITY)])),
        });
        assert_eq!(shelf.doll(fields)?.len(), count, "at {time}");
    }
    Ok(())
}

#[test]
fn children_without_a_node_stand_in_the_model_and_are_drawn_right_after_it() -> Result<()> {
    let mut shelf = Shelf::new();
    let placement = Mat4::from_translation(Vec3::X * 2.0);
    let inner = Mat4::from_translation(Vec3::Y);
    let first = model(json!({"matrix": placement.to_cols_array(), "children": {"objects": [cube(inner)]}}));
    let scene = shelf.scene(json!([first, cube(Mat4::IDENTITY)]), json!([]))?;
    assert_eq!(scene.objects.len(), 4);
    assert_eq!(matrix_of(&scene.objects[2]), placement * inner);
    assert_eq!(matrix_of(&scene.objects[3]), Mat4::IDENTITY);
    Ok(())
}

#[test]
fn models_nest_up_to_four_levels() -> Result<()> {
    let mut shelf = Shelf::new();
    let nested = |levels: usize| {
        (0..levels).fold(cube(Mat4::IDENTITY), |held, _| model(json!({"children": on_node("Hand", json!([held]))})))
    };
    let objects = shelf.scene(json!([nested(4)]), json!([]))?.objects;
    near(last_matrix(&objects), Mat4::from_translation(HAND * 4.0));
    assert_eq!(shelf.fails(json!([nested(5)])), "Mesh: models with children nest up to 4 levels deep");
    Ok(())
}

#[test]
fn a_cut_model_keeps_its_cut_when_subdivided_and_decorated() -> Result<()> {
    let mut shelf = Shelf::new();
    let round = top(&shelf.doll(json!({"hide": ["Head"], "subdivide": 1}))?);
    assert!(round <= 1.001, "the hidden faces stay hidden, not {round}");
    let badge = json!([{"map": "badge.png", "matrix": Mat4::from_translation(Vec3::Y * 1.5).to_cols_array(), "size": [0.2, 0.2, 0.2]}]);
    assert_eq!(shelf.doll(json!({"decals": badge}))?.len(), 3, "a badge on the head");
    assert_eq!(shelf.doll(json!({"decals": badge, "hide": ["Head"]}))?.len(), 1, "no badge without the head");
    Ok(())
}

#[test]
fn a_hidden_part_keeps_its_index_and_name() -> Result<()> {
    let mut shelf = Shelf::new();
    let red = json!({"color": [1, 0, 0]});
    let objects = shelf.doll(json!({"hide": ["Hat"], "materialOverrides": {"Hat": red, "Skin": red}}))?;
    assert_eq!(objects.len(), 1);
    let Object::Mesh { material, .. } = &objects[0] else { panic!("a mesh") };
    assert_eq!(material.color.truncate(), Vec3::X);
    Ok(())
}

#[test]
fn a_child_is_watched_with_its_model_and_its_front_turns_with_it() -> Result<()> {
    let mut held = cube(Mat4::IDENTITY);
    held["watch"] = json!([{"name": "sword", "front": [1, 0, 0]}]);
    let watch = json!([{"name": "hero", "front": [0, 0, 1]}, {"name": "face", "node": "Head", "front": [0, 0, 1]}]);
    let turned = Mat4::from_translation(Vec3::Y);
    let mut scene = json!({"objects": [model(json!({
        "matrix": turned.to_cols_array(),
        "nodeOverrides": {"Hand": {"rotation": [0, 0, std::f32::consts::FRAC_PI_2]}},
        "watch": watch,
        "children": on_node("Hand", json!([held])),
    }))]});
    flatten_children(&mut scene, &mut Shelf::new())?;
    let watch = scene["objects"][1]["watch"].as_array().expect("a list");
    let names: Vec<&str> = watch.iter().filter_map(|entry| entry["name"].as_str()).collect();
    assert_eq!(names, ["hero", "sword"]);
    let front: Vec<f32> = watch[1]["front"]
        .as_array()
        .expect("a point")
        .iter()
        .filter_map(|axis| axis.as_f64())
        .map(|axis| axis as f32)
        .collect();
    assert!(Vec3::from_slice(&front).distance(Vec3::Y) < 1e-5, "{front:?}");
    Ok(())
}

#[test]
fn a_bad_child_or_cut_says_what_is_wrong() {
    let mut shelf = Shelf::new();
    let group = json!({"kind": "nodeGroup", "node": "Hand", "objects": []});
    assert_eq!(shelf.fails(json!([group])), "Group3D: node needs a <Mesh src> around it");
    let inner = model(json!({"children": on_node("Hand", json!([group]))}));
    assert_eq!(shelf.fails(json!([inner])), "Group3D: node cannot be set inside another Group3D with node");
    let unknown = shelf.fails(json!([model(json!({"children": on_node("Paw", json!([]))}))]));
    assert!(unknown.starts_with("Group3D: model node: the model has no node \"Paw\""), "{unknown}");
    assert!(unknown.contains("\"Hand\""), "{unknown}");
    let mut shape = cube(Mat4::IDENTITY);
    shape["children"] = json!({"objects": [cube(Mat4::IDENTITY)]});
    assert_eq!(shelf.fails(json!([shape])), "Mesh: children need a model file (src)");
    let copies = json!({"matrices": [Mat4::IDENTITY.to_cols_array()]});
    let crowd = model(json!({"instances": copies, "children": on_node("Hand", json!([]))}));
    assert_eq!(shelf.fails(json!([crowd])), "Mesh: children cannot be used with instances");
    let both = model(json!({"hide": ["Head"], "only": ["Body"]}));
    assert_eq!(shelf.fails(json!([both])), "Mesh: model hide and only cannot both be set");
    for what in ["hide", "only"] {
        let unknown = shelf.fails(json!([model(json!({what: ["Haed"]}))]));
        assert!(unknown.starts_with(&format!("Mesh: model {what}: the model has no node \"Haed\"")), "{unknown}");
        assert!(unknown.contains("\"Head\""), "{unknown}");
    }
}
