use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use supermotion_3d::bake::{BakeData, Event, TrackData, Values};

use super::{Job, Kind};
use crate::Error;

pub(super) const KIND: Kind = Kind {
    name: "lines",
    version: 1,
    inputs: |spec| spec["file"].as_str().map(str::to_owned).into_iter().collect(),
    run,
};

static RUNS: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

pub(super) fn runs(tag: &str) -> u32 {
    RUNS.lock().unwrap_or_else(PoisonError::into_inner).get(tag).copied().unwrap_or(0)
}

fn run(job: &Job) -> Result<BakeData, Error> {
    if (job.cancelled)() {
        return Err(Error::Cancelled);
    }
    let tag = job.spec["tag"].as_str().unwrap_or_default().to_owned();
    *RUNS.lock().unwrap_or_else(PoisonError::into_inner).entry(tag).or_default() += 1;
    std::thread::sleep(Duration::from_millis(50));
    let count = job.spec["count"].as_u64().unwrap_or(0) as u32;
    let step: Vec<f32> = (0..3).map(|axis| job.spec["step"][axis].as_f64().unwrap_or(0.0) as f32).collect();
    assert!(job.files.iter().all(|file| file.is_file()), "the inputs are local files");
    let mut values = Vec::new();
    for frame in 0..job.frames {
        for item in 0..count.min(1000) {
            let at = frame as f32;
            let x = step[0] * at;
            values.extend([x, step[1] * at + item as f32, step[2] * at, 0.0, 0.0, 0.0, 1.0]);
        }
    }
    let mut events = vec![Event {
        frame: job.frames - 1,
        sub: 0.0,
        kind: 0,
        a: job.spec["who"].as_str().map(|_| 0),
        b: None,
        strength: 1.0,
        position: [0.0; 3],
    }];
    let hit = Event { frame: 0, sub: 0.0, kind: 1, a: None, b: None, strength: 1.0, position: [0.0; 3] };
    events.extend((0..job.spec["hits"].as_u64().unwrap_or(0)).map(|_| hit));
    let mut data = BakeData {
        kind: "lines".to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks: vec![TrackData {
            name: "lines".to_owned(),
            items: count,
            values: Values::Pose(values),
            names: Vec::new(),
            scale: None,
            start: job.spec["late"].as_bool().filter(|late| *late).map(|_| (0..count).map(|item| 2 * item).collect()),
        }],
        events,
        event_kinds: vec!["end".to_owned(), "hit".to_owned()],
        event_names: job.spec["who"].as_str().map(str::to_owned).into_iter().collect(),
    };
    if job.spec["sheet"].as_bool() == Some(true) {
        data.tracks.extend(sheet(job.frames, step[1]));
    }
    Ok(data)
}

fn sheet(frames: u32, rise: f32) -> [TrackData; 2] {
    let corners = |frame: u32| [-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0 + rise * frame as f32, 0.0, -1.0, 1.0, 0.0];
    let faces = |frame: u32| if frame < 20 { [0, 1, 2, 0, 2, 3] } else { [0, 1, 2, 0, 0, 0] };
    let track = |name: &str, items, values| TrackData {
        name: name.to_owned(),
        items,
        values,
        names: Vec::new(),
        scale: None,
        start: None,
    };
    [
        track("sheet", 4, Values::Points((0..frames).flat_map(corners).collect())),
        track("mesh", 2, Values::Indices((0..frames).flat_map(faces).collect())),
    ]
}
