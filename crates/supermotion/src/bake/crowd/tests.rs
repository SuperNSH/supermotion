use std::path::Path;

use nsh_media::{Backend, Hardware};
use serde_json::{Value, json};
use supermotion_3d::bake::encode;

use super::*;
use crate::{RenderJob, Renderer, render};

const RADIUS: f32 = 0.35;

fn solved(spec: &Value, frames: u32) -> Result<BakeData, Error> {
    let job = Job { spec, fps: 30.0, frames, files: &[], cancelled: &|| false, progress: &|_| {} };
    run(&job)
}

fn street(then: &str) -> Value {
    json!({
        "kind": "crowd",
        "people": 60,
        "area": [[-20, -8], [20, 8]],
        "speed": [2, 3.2],
        "seed": 3,
        "goals": "wander",
        "avoid": {
            "stall": { "circle": [4, 0], "radius": 2 },
            "hero": [{ "frame": 0, "position": [-18, 0] }, { "frame": 300, "position": [18, 0, 2] }],
        },
        "events": [{ "frame": 96, "at": [2, 0], "react": "scare", "speed": 40, "radius": 15, "then": then }],
    })
}

fn numbers(data: &BakeData, name: &str) -> Vec<f32> {
    let track = data.tracks.iter().find(|track| track.name == name).expect("a track");
    match &track.values {
        Values::Pose(values) | Values::Scalar { values, .. } => values.clone(),
        _ => panic!("{name} holds other values"),
    }
}

fn row(values: &[f32], channels: usize, people: usize, frame: usize, person: usize) -> &[f32] {
    &values[(frame * people + person) * channels..][..channels]
}

fn spot(poses: &[f32], people: usize, frame: usize, person: usize) -> [f32; 2] {
    let pose = row(poses, 7, people, frame, person);
    [pose[0], pose[2]]
}

fn apart(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

#[test]
fn crowd_no_overlap() -> Result<(), Error> {
    let mut packed = street("away");
    packed["people"] = json!(100);
    packed["avoid"] = json!({});
    packed["events"] = json!([
        { "frame": 30, "at": [2, 0], "react": "scare", "speed": 10, "then": "away" },
        { "frame": 130, "at": [-19, 0], "react": "scare", "speed": 20, "then": "away" },
    ]);
    let mut lanes = street("back");
    lanes["goals"] = json!([[[-20, -3], [20, -3]], [[-20, 3], [0, 4], [20, 3]]]);
    lanes["avoid"] = json!({});
    let mut places = street("back");
    places["goals"] = json!([[-10, 0], [10, 0], [0, 6]]);
    for (name, spec) in [("street", street("back")), ("packed", packed), ("lanes", lanes), ("places", places)] {
        let people = spec["people"].as_u64().expect("a count") as usize;
        let poses = numbers(&solved(&spec, 300)?, "people");
        for frame in 0..300 {
            for a in 0..people {
                for b in 0..a {
                    let distance = apart(spot(&poses, people, frame, a), spot(&poses, people, frame, b));
                    assert!(distance >= 2.0 * RADIUS * 0.98, "{name}: {a} and {b} are {distance} apart at {frame}");
                }
                if name == "street" {
                    let distance = apart(spot(&poses, people, frame, a), [4.0, 0.0]);
                    assert!(distance >= (2.0 + RADIUS) * 0.98, "{a} is in the stall at {frame}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn crowd_same_everywhere() -> Result<(), Error> {
    let spec = street("away");
    let data = solved(&spec, 300)?;
    let bytes = encode(&data).expect("encodes");
    for workers in [1, 4, 8] {
        let found: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let running: Vec<_> = (0..workers)
                .map(|_| scope.spawn(|| encode(&solved(&spec, 300).expect("bakes")).expect("encodes")))
                .collect();
            running.into_iter().map(|worker| worker.join().expect("a worker")).collect()
        });
        assert!(found.iter().all(|found| *found == bytes), "{workers} workers");
    }
    let checksum = ["people", "motion"]
        .iter()
        .flat_map(|name| numbers(&data, name))
        .flat_map(f32::to_le_bytes)
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    assert_eq!(checksum, 0x0713_281c_2a37_49ec, "every target bakes the same numbers");
    Ok(())
}

#[test]
fn the_order_of_the_obstacles_does_not_matter() -> Result<(), Error> {
    let text = |avoid: &str| format!(r#"{{"kind":"crowd","people":20,"area":[[-6,-6],[6,6]],"avoid":{{{avoid}}}}}"#);
    let (a, b) = (r#""a":{"circle":[0,0],"radius":1}"#, r#""b":{"circle":[3,1],"radius":1}"#);
    let baked = |avoid: String| solved(&serde_json::from_str(&text(&avoid)).expect("JSON"), 90);
    assert_eq!(baked(format!("{a},{b}"))?, baked(format!("{b},{a}"))?);
    Ok(())
}

#[test]
fn reaction_order() -> Result<(), Error> {
    const START: f64 = 96.0;
    const DELAY: f64 = 0.25 * 30.0;
    let due = |event: &Event| f64::from(event.frame) + f64::from(event.sub);
    let travel = |event: &Event| f64::from(event.strength) / 40.0 * 30.0;
    let data = solved(&street("back"), 300)?;
    let poses = numbers(&data, "people");
    let motion = numbers(&data, "motion");
    let near = (0..60).filter(|&person| apart(spot(&poses, 60, 96, person), [2.0, 0.0]) <= 15.0).count();
    assert!(near > 30 && data.events.len() == near, "{} of {near} react", data.events.len());
    assert_eq!(data.event_kinds, ["scare"]);
    for event in &data.events {
        let late = due(event) - START - travel(event);
        assert!((-0.001..=DELAY + 0.001).contains(&late), "{late} frames after the wave");
        let person = event.a.expect("a person") as usize;
        let at = due(event).ceil() as usize;
        let before = row(&motion, 5, 60, at - 1, person);
        assert_eq!(before[3..], [0.0, 0.0]);
        let reacting = row(&motion, 5, 60, at + 40, person);
        assert!(reacting[3] == 1.0 && (f64::from(reacting[4]) - due(event)).abs() < 0.001, "{reacting:?}");
        let pose = row(&poses, 7, 60, at + 40, person);
        let face = [2.0 * pose[4] * pose[6], 1.0 - 2.0 * pose[4] * pose[4]];
        let way = [2.0 - pose[0], -pose[2]];
        let length = apart(way, [0.0, 0.0]);
        assert!((face[0] * way[0] + face[1] * way[1]) / length > 0.95, "{person} does not look at the event");
        assert_eq!(row(&motion, 5, 60, at + 55, person)[3], 0.0, "{person} goes back to walking");
    }
    let mut sharp = street("back");
    sharp["events"][0]["delay"] = json!(0);
    let mut wave = solved(&sharp, 300)?.events;
    wave.sort_by(|a, b| a.strength.total_cmp(&b.strength));
    assert!(wave.windows(2).all(|pair| due(&pair[0]) <= due(&pair[1]) + 1e-4), "the wave runs outward");
    Ok(())
}

#[test]
fn a_scared_crowd_runs_away_and_a_curious_one_does_not() -> Result<(), Error> {
    let mean = |then: &str, frame: usize| -> Result<f32, Error> {
        let data = solved(&street(then), 300)?;
        let poses = numbers(&data, "people");
        let far = |event: &Event| apart(spot(&poses, 60, frame, event.a.unwrap_or(0) as usize), [2.0, 0.0]);
        Ok(data.events.iter().map(far).sum::<f32>() / data.events.len() as f32)
    };
    assert_eq!(mean("away", 96)?, mean("back", 96)?);
    assert!(mean("away", 220)? > mean("back", 220)? + 2.0);
    Ok(())
}

#[test]
fn the_distance_walked_is_the_length_of_the_path() -> Result<(), Error> {
    let spec = json!({
        "people": 1, "area": [[-6, -6], [6, 6]], "speed": 1.4,
        "goals": [[[-5, -5], [5, -5], [5, 5], [-5, 5], [-5, -5]]],
    });
    let data = solved(&spec, 600)?;
    let (poses, motion) = (numbers(&data, "people"), numbers(&data, "motion"));
    let path: f32 = (1..600).map(|frame| apart(spot(&poses, 1, frame - 1, 0), spot(&poses, 1, frame, 0))).sum();
    let walked = row(&motion, 5, 1, 599, 0)[0];
    assert!(walked > 24.0, "{walked} m in 20 s");
    assert!((walked - path).abs() < 0.01, "{walked} walked, {path} travelled");
    Ok(())
}

#[test]
fn two_people_on_one_spot_step_apart() {
    let disc = |x: f64| Disc { at: DVec2::new(x, 0.0), velocity: DVec2::ZERO, radius: 0.35 };
    let timing = Timing { horizon: HORIZON, step: 1.0 / 30.0 };
    let line = orca::line(&disc(0.0), &disc(0.0), timing, 0.5, DVec2::X);
    let left = orca::velocity(&[line], 0, 1.4, DVec2::ZERO);
    let line = orca::line(&disc(0.0), &disc(0.0), timing, 0.5, DVec2::NEG_X);
    let right = orca::velocity(&[line], 0, 1.4, DVec2::ZERO);
    assert!(left.is_finite() && right.is_finite());
    assert!((left - right).length() > 1.0, "{left} and {right}");
}

#[test]
fn a_crowd_that_cannot_be_baked_says_why() {
    let message = |field: &str, value: Value| {
        let mut spec = json!({ "people": 4, "area": [[-6, -6], [6, 6]] });
        spec[field] = value;
        solved(&spec, 2).err().map(|error| error.to_string()).unwrap_or_default()
    };
    for (field, value, wanted) in [
        ("people", json!(0), "people must be a whole number from 1 to 1000, got 0"),
        ("people", json!(1000), "1000 people of radius 0.35 do not fit where they start"),
        ("area", json!([[0, 0]]), "area must be two corners, [[x, z], [x, z]], got [[0,0]]"),
        ("area", json!([[0, 0], [0, 4]]), "area must have a width and a depth"),
        ("speed", json!([3, 2]), "speed must go from slow to fast, got [3,2]"),
        ("goals", json!("run"), "goals must be \"wander\", a list of points or a list of paths, got \"run\""),
        ("goals", json!([[[0, 0]]]), "goals[0] needs at least 2 different points"),
        ("avoid", json!({ "pole": { "circle": [0, 0] } }), "avoid.pole.radius is missing"),
        ("avoid", json!({ "pole": { "radius": 1 } }), "avoid.pole needs a circle or a path"),
        ("events", json!([{ "frame": 0, "at": [0, 0] }]), "events[0].react is missing"),
        (
            "events",
            json!([{ "frame": 0, "at": [0, 0], "react": "wave", "then": "sit" }]),
            "events[0].then must be \"back\" or \"away\", got \"sit\"",
        ),
        ("walls", json!(1), "the spec has no field \"walls\""),
    ] {
        let found = message(field, value);
        assert!(found.starts_with(&format!("ERR_MOTION_INVALID: crowd: {wanted}")), "{found}");
    }
}

fn drawn(id: &str, workers: usize) -> Vec<String> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = tempfile::tempdir().expect("a temp dir");
    for file in ["bake/crowd.tsx", "three/slider.gltf"] {
        let from = fixtures.join(file);
        std::fs::copy(&from, dir.path().join(from.file_name().expect("a name"))).expect("copies the fixture");
    }
    let list = dir.path().join("hashes.txt");
    let mut job = RenderJob::new(dir.path().join("crowd.tsx"), dir.path().join("out.mp4"));
    job.composition = Some(id.to_owned());
    job.hardware = Hardware::Software;
    job.backend = Backend::Ffmpeg;
    job.renderer = Renderer::Cpu;
    job.concurrency = Some(workers);
    job.frame_hashes = Some(list.clone());
    render(&job, |_| {}).expect("renders");
    std::fs::read_to_string(list).expect("hashes").lines().map(str::to_owned).collect()
}

#[test]
fn a_drawn_crowd_moves_and_is_the_same_from_any_worker_count() {
    let street = drawn("street", 1);
    assert_eq!(street.len(), 60);
    assert_ne!(street[0], street[40], "the people move");
    assert_eq!(drawn("street", 8), street, "8 workers");
}

#[test]
fn posed_instances_in_tsx_draw_like_separate_meshes() {
    let copies = drawn("copies", 2);
    assert_ne!(copies[0], copies[20], "the copies move");
    assert_eq!(copies, drawn("singles", 2));
}
