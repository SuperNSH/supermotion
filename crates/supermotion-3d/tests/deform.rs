#[path = "support/graphics_card.rs"]
mod graphics_card;

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use glam::Vec3;
use supermotion_3d::bake::{Bake, BakeData, TrackData, Values, encode};
use supermotion_3d::gpu::render_gpu;
use supermotion_3d::{Assets, Error, Mesh, ModelPart, Object, Result, Scene, Texture, parse_scene, render};

const HEAD: &str = r#""camera":{"position":[0,2,7],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","antialias":1"#;
const IDENTITY: &str = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";
const BEND: &str = r#"{"kind":"bend","at":[-2,0,0],"along":[1,0,0],"toward":[0,0,1],"angle":90,"length":4}"#;
const RIBBON: &str = r#""kind":"mesh","geometry":"plane","args":[4,0.2]"#;
const JELLY_SIDES: [usize; 3] = [3, 4, 3];

struct Files;

impl Assets for Files {
    fn model(&mut self, src: &str) -> Result<Arc<Vec<ModelPart>>> {
        Err(Error::new(format!("no model {src}")))
    }

    fn texture(&mut self, src: &str) -> Result<Arc<Texture>> {
        Err(Error::new(format!("no texture {src}")))
    }

    fn bake(&mut self, key: &str) -> Result<Arc<Bake>> {
        assert_eq!(key, "yard");
        let mut jelly = Vec::new();
        for lift in [0.0, 1.0] {
            for x in 0..JELLY_SIDES[0] {
                for y in 0..JELLY_SIDES[1] {
                    for z in 0..JELLY_SIDES[2] {
                        jelly.extend([x as f32 - 1.0, y as f32 * 2.0 / 3.0 - 1.0 + lift, z as f32 - 1.0]);
                    }
                }
            }
        }
        let rope = (0..16).flat_map(|index| [index as f32, 0.0, 0.0]).collect();
        let track = |name: &str, items: usize, points: Vec<f32>| TrackData {
            name: name.to_owned(),
            items: items as u32,
            values: Values::Points(points),
            names: Vec::new(),
            scale: None,
            start: None,
        };
        let data = BakeData {
            kind: "physics".to_owned(),
            frames: 2,
            fps: 30.0,
            tracks: vec![track("cage", JELLY_SIDES.iter().product(), jelly), track("rope", 8, rope)],
            events: Vec::new(),
            event_kinds: Vec::new(),
            event_names: Vec::new(),
        };
        Ok(Arc::new(Bake::decode(encode(&data)?)?))
    }
}

fn scene_with(object: &str, lights: &str) -> Result<Scene> {
    parse_scene(&format!(r#"{{{HEAD},"lights":[{lights}],"objects":[{{{object}}}]}}"#), &mut Files)
}

fn scene(object: &str) -> Result<Scene> {
    scene_with(object, r#"{"type":"directional","position":[2,4,3],"intensity":2}"#)
}

fn deform(steps: &str) -> String {
    format!(r#""deform":[{{"matrix":{IDENTITY},"steps":[{steps}]}}]"#)
}

fn mesh_of(object: &str) -> Result<Arc<Mesh>> {
    match scene(object)?.objects.as_slice() {
        [Object::Mesh { mesh, .. }] => Ok(mesh.clone()),
        objects => panic!("one mesh, not {}", objects.len()),
    }
}

fn volume(mesh: &Mesh) -> f64 {
    let faces = mesh.indices.as_chunks::<3>().0.iter();
    let corners = faces.map(|face| face.map(|index| mesh.positions[index as usize].as_dvec3()));
    corners.map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
}

#[test]
fn bend_zero() -> Result<()> {
    let still = [
        r#"{"kind":"bend","at":[-2,0,0],"along":[1,0,0],"toward":[0,0,1],"angle":0,"length":4}"#,
        r#"{"kind":"dent","at":[0,0,0],"radius":1,"push":[0,0,0]}"#,
        r#"{"kind":"squash","at":[0,0,0],"axis":[0,1,0],"amount":1}"#,
    ];
    assert_eq!(mesh_of(RIBBON)?, mesh_of(&format!("{RIBBON},{}", deform(&still.join(","))))?);
    Ok(())
}

#[test]
fn bend_length() -> Result<()> {
    let bent = mesh_of(&format!("{RIBBON},{}", deform(BEND)))?;
    let mut edge: Vec<Vec3> = bent.positions.iter().copied().filter(|at| (at.y - 0.1).abs() < 1e-5).collect();
    edge.sort_by(|a, b| a.x.total_cmp(&b.x));
    assert!(edge.len() >= 17, "the edge was split into {} points", edge.len());
    let length: f32 = edge.windows(2).map(|pair| pair[0].distance(pair[1])).sum();
    assert!((length - 4.0).abs() < 0.004, "{length}");
    let radius = 4.0 / FRAC_PI_2;
    let end = Vec3::new(radius - 2.0, 0.1, radius);
    assert!(edge[edge.len() - 1].distance(end) < 1e-4, "{} is not {end}", edge[edge.len() - 1]);
    Ok(())
}

#[test]
fn normals_after_bend() -> Result<()> {
    let bent = mesh_of(&format!("{RIBBON},{}", deform(BEND)))?;
    let radius = 4.0 / FRAC_PI_2;
    for (at, normal) in bent.positions.iter().zip(&bent.normals) {
        let expected = Vec3::new(-2.0 - at.x, 0.0, radius - at.z).normalize();
        assert!(normal.dot(expected) > 1f32.to_radians().cos(), "{normal} at {at}, not {expected}");
    }
    Ok(())
}

#[test]
fn squash_volume() -> Result<()> {
    let ball = r#""kind":"mesh","geometry":"sphere","args":[1]"#;
    let squash = r#"{"kind":"squash","at":[0,-1,0],"axis":[0,2,0],"amount":0.5}"#;
    let (before, after) = (mesh_of(ball)?, mesh_of(&format!("{ball},{}", deform(squash)))?);
    let share = volume(&after) / volume(&before);
    assert!((share - 1.0).abs() < 0.005, "{share}");
    let top = after.positions.iter().fold(f32::MIN, |most, at| most.max(at.y));
    assert!(top.abs() < 1e-4, "the top of the ball is at {top}");
    Ok(())
}

#[test]
fn an_interior_dent_survives_a_large_face() -> Result<()> {
    let sheet = r#""kind":"mesh","geometry":"plane","args":[100,100]"#;
    let dent = r#"{"kind":"dent","at":[17,-11,0],"radius":0.1,"push":[0,0,2]}"#;
    let bent = mesh_of(&format!("{sheet},{}", deform(dent)))?;
    assert!(bent.positions.iter().any(|at| at.z > 1.9));
    assert!(bent.uvs.iter().zip(&bent.positions).all(|(uv, at)| uv.distance(at.truncate() / 100.0 + 0.5) < 1e-5));
    Ok(())
}

#[test]
fn split_no_gaps() -> Result<()> {
    let slab = r#""kind":"mesh","geometry":"box","args":[4,0.1,4]"#;
    let steps = [
        r#"{"kind":"dent","at":[1,0.05,0.4],"radius":0.03,"push":[0,0.1,0]}"#,
        r#"{"kind":"wave","at":[1,0,0.4],"radius":0.08,"width":0.01,"height":0.3}"#,
        r#"{"kind":"bend","at":[-1,0,0],"along":[1,0,0.3],"toward":[0,1,0],"angle":70,"length":2}"#,
        r#"{"kind":"dent","at":[1,0,0],"radius":1,"push":[0,-0.3,0]}"#,
        r#"{"kind":"wave","at":[0,0,0],"radius":1,"width":0.4,"height":0.3}"#,
        r#"{"kind":"twist","at":[0,0,0],"axis":[0,0,1],"perUnit":40}"#,
        r#"{"kind":"smear","at":[0,0,0],"along":[1,0,0],"amount":0.5,"ragged":{"width":0.5,"seed":3}}"#,
    ];
    for steps in steps.iter().map(|step| (*step).to_owned()).chain([steps.join(",")]) {
        let split = mesh_of(&format!("{slab},{}", deform(&steps)))?;
        assert!(split.triangle_count() > 12, "{steps} splits nothing");
        let place = |index: u32| (split.positions[index as usize] + 0.0).to_array().map(f32::to_bits);
        let mut edges: HashMap<_, usize> = HashMap::new();
        for &[a, b, c] in split.indices.as_chunks::<3>().0 {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                *edges.entry((place(from), place(to))).or_default() += 1;
            }
        }
        assert!(
            edges.iter().all(|(&(a, b), &count)| a != b && count == 1 && edges.get(&(b, a)) == Some(&1)),
            "{steps} opens a gap"
        );
    }
    Ok(())
}

#[test]
fn cage_at_rest() -> Result<()> {
    let ball = r#""kind":"mesh","geometry":"sphere","args":[1]"#;
    let cage =
        |at: f32| deform(&format!(r#"{{"kind":"cage","baked":{{"key":"yard","track":"cage","at":{at}}},"box":null}}"#));
    let plain = mesh_of(ball)?;
    for (at, lift) in [(0.0, 0.0), (0.5, 0.5), (1.0, 1.0)] {
        let held = mesh_of(&format!("{ball},{}", cage(at)))?;
        let bounds = |mesh: &Mesh| {
            mesh.positions.iter().fold((Vec3::MAX, Vec3::MIN), |(low, high), at| (low.min(*at), high.max(*at)))
        };
        let ((low, high), (held_low, held_high)) = (bounds(&plain), bounds(&held));
        let lift = Vec3::Y * lift;
        assert!(held_low.distance(low + lift) < 1e-4 && held_high.distance(high + lift) < 1e-4, "at {at}");
        let vertices = plain.positions.iter().zip(&held.positions).zip(plain.normals.iter().zip(&held.normals));
        for ((position, held), (normal, turned)) in vertices {
            assert!(held.distance(*position + lift) < 1e-4, "{held} at {at}");
            assert!(turned.distance(*normal) < 1e-3, "{turned} at {at}, not {normal}");
        }
    }
    Ok(())
}

#[test]
fn a_group_bends_its_children_and_lights_in_its_own_space() -> Result<()> {
    let group = "[1,0,0,0,0,1,0,0,0,0,1,0,10,0,0,1]";
    let bend = r#"{"kind":"bend","at":[0,0,0],"along":[1,0,0],"toward":[0,1,0],"angle":90,"length":2}"#;
    let deform = format!(r#""deform":[{{"matrix":{group},"steps":[{bend}]}}]"#);
    let child = "[1,0,0,0,0,1,0,0,0,0,1,0,12,0,0,1]";
    let points = format!(r#""kind":"line","points":[0,0,0,3,0,0],"width":0.1,"color":[1,1,1,1],"matrix":{child}"#);
    let light = r#""type":"point","position":[12,0,0],"target":[9,0,0],"intensity":1"#;
    let scene = scene_with(&format!("{points},{deform}"), &format!("{{{light},{deform}}}"))?;
    let radius = 2.0 / FRAC_PI_2;
    let (start, end) = (Vec3::new(10.0 + radius, radius, 0.0), Vec3::new(10.0 + radius, radius + 3.0, 0.0));
    let Object::Line { points, matrix, .. } = &scene.objects[0] else { panic!("a line") };
    let placed: Vec<Vec3> = points.iter().map(|at| matrix.transform_point3(*at)).collect();
    assert!(placed[0].distance(start) < 1e-4 && placed[1].distance(end) < 1e-4, "{placed:?}");
    assert!(scene.lights[0].position.distance(start) < 1e-4, "{}", scene.lights[0].position);
    assert!(scene.lights[0].target.distance(Vec3::X * 9.0) < 1e-5, "{}", scene.lights[0].target);
    Ok(())
}

#[test]
fn both_renderers() -> Result<()> {
    let floor =
        r#""kind":"mesh","geometry":"box","args":[4,0.2,2],"material":{"color":[0.9,0.4,0.2,1],"roughness":0.6}"#;
    let bend = r#"{"kind":"bend","at":[-1,0,0],"along":[1,0,0],"toward":[0,1,0],"angle":80,"length":2}"#;
    let bent = scene(&format!("{floor},{}", deform(bend)))?;
    let cpu = render(&bent, 240, 180, 1)?;
    assert_eq!(cpu.rgba, render(&bent, 240, 180, 8)?.rgba);
    assert_ne!(cpu.rgba, render(&scene(floor)?, 240, 180, 1)?.rgba);
    let Some((device, queue)) = graphics_card::device() else { return Ok(()) };
    let gpu = render_gpu(&device, &queue, &bent, 240, 180)?.read(&device, &queue)?;
    let squared: f64 = cpu.rgba.iter().zip(&gpu.rgba).map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2)).sum();
    let db = 10.0 * (255.0 * 255.0 * cpu.rgba.len() as f64 / squared.max(1.0)).log10();
    assert!(db >= 37.0, "the renderers agree at {db:.2} dB");
    Ok(())
}

#[test]
fn a_deform_that_cannot_work_says_why() {
    let error = |object: &str| scene(object).map(|_| ()).expect_err("an error").to_string();
    let still = deform(r#"{"kind":"squash","at":[0,0,0],"axis":[0,1,0],"amount":1}"#);
    let copies = r#""instances":{"matrices":[[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]]}"#;
    assert!(error(&format!("{RIBBON},{copies},{still}")).contains("does not work with instances"));
    assert!(error(&format!(r#""kind":"sprite",{still}"#)).contains("does not work on a Sprite3D"));
    let aimless = r#"{"kind":"twist","at":[0,0,0],"axis":[0,0,0],"perUnit":1}"#;
    assert!(error(&format!("{RIBBON},{}", deform(aimless))).contains("twist axis needs a direction"));
    let sideways = r#"{"kind":"bend","at":[0,0,0],"along":[1,1,0],"toward":[2,2,0],"angle":9,"length":1}"#;
    assert!(error(&format!("{RIBBON},{}", deform(sideways))).contains("bend toward"));
    let many = [BEND; 9].join(",");
    assert!(error(&format!("{RIBBON},{}", deform(&many))).contains("at most 8 steps, not 9"));
    let rope = r#"{"kind":"cage","baked":{"key":"yard","track":"rope","at":0},"box":null}"#;
    assert!(error(&format!("{RIBBON},{}", deform(rope))).contains("needs a jelly"));
    let short = r#"{"kind":"lattice","box":[[0,0,0],[1,1,1]],"sides":[2,2,2],"points":[0,0,0]}"#;
    assert!(error(&format!("{RIBBON},{}", deform(short))).contains("needs 8 points, not 1"));
}
