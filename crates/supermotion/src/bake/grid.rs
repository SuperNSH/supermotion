use nsh_render::{
    decode_data_uri,
    runtime_shader::{decode_image_pixels, parse_color},
};
use serde_json::{Map, Value};
use supermotion_3d::{
    bake::{BakeData, MAX_BYTES, TrackData, Values},
    noise::{Seed, hash_seed, mulberry32},
};

use super::{Job, Kind};
use crate::Error;

pub(super) const KIND: Kind = Kind {
    name: "gridSim",
    version: 1,
    inputs: |spec| spec["start"]["image"].as_str().map(str::to_owned).into_iter().collect(),
    run,
};

const MAX_CELLS: u64 = 262_144;
const MAX_OBSTACLES: usize = 64;
const MAX_KEYS: usize = 10_000;
const MAX_CIRCLES: usize = 10_000;
const DROP_RADIUS: f32 = 2.5;
const PUSH: f32 = 0.25;

const FIELDS: [&str; 12] = [
    "kind",
    "rule",
    "width",
    "height",
    "stepsPerFrame",
    "seed",
    "start",
    "obstacles",
    "colors",
    "speed",
    "damping",
    "drops",
];

struct Scene {
    width: usize,
    height: usize,
    steps: u32,
    pull: f32,
    keep: f32,
    seed: Seed,
    circles: Vec<[f32; 3]>,
    image: Option<String>,
    obstacles: Vec<Obstacle>,
    colors: Option<[[f32; 4]; 2]>,
    drops: Option<Drops>,
}

struct Obstacle {
    radius: f32,
    keys: Vec<(f64, [f64; 2])>,
}

struct Drops {
    rate: f64,
    strength: f32,
}

impl Obstacle {
    fn at(&self, frame: f64) -> [f32; 2] {
        let next = self.keys.partition_point(|key| key.0 <= frame);
        let from = self.keys[next.saturating_sub(1)];
        let to = self.keys.get(next).copied().unwrap_or(from);
        let span = to.0 - from.0;
        let t = if span > 0.0 { ((frame - from.0) / span).clamp(0.0, 1.0) } else { 0.0 };
        [0, 1].map(|axis| (from.1[axis] + (to.1[axis] - from.1[axis]) * t) as f32)
    }
}

fn refused(why: String) -> Error {
    Error::invalid(format!("gridSim: {why}"))
}

fn object<'a>(at: &str, value: &'a Value, fields: &[&str]) -> Result<&'a Map<String, Value>, Error> {
    let map = value.as_object().ok_or_else(|| refused(format!("{at} must be an object, got {value}")))?;
    match map.keys().find(|key| !fields.contains(&key.as_str())) {
        Some(key) => Err(refused(format!("{at}.{key} is not a field"))),
        None => Ok(map),
    }
}

fn list<'a>(at: &str, value: Option<&'a Value>, most: usize) -> Result<&'a [Value], Error> {
    let Some(value) = value else { return Ok(&[]) };
    let items = value.as_array().ok_or_else(|| refused(format!("{at} must be a list, got {value}")))?;
    if items.len() > most {
        return Err(refused(format!("{at} takes at most {most} entries, got {}", items.len())));
    }
    Ok(items)
}

fn number(at: &str, value: Option<&Value>, unset: f64, [min, max]: [f64; 2]) -> Result<f64, Error> {
    let Some(value) = value else { return Ok(unset) };
    value
        .as_f64()
        .filter(|number| (min..=max).contains(number))
        .ok_or_else(|| refused(format!("{at} must be a number from {min} to {max}, got {value}")))
}

fn whole(at: &str, value: Option<&Value>, unset: Option<u64>, [min, max]: [u64; 2]) -> Result<u64, Error> {
    let found = match value {
        Some(value) => value.as_f64().filter(|number| number.fract() == 0.0).map(|number| number as i64),
        None => unset.map(|number| number as i64),
    };
    found.and_then(|number| u64::try_from(number).ok()).filter(|number| (min..=max).contains(number)).ok_or_else(|| {
        let got = value.map_or_else(|| "nothing".to_owned(), Value::to_string);
        refused(format!("{at} must be a whole number from {min} to {max}, got {got}"))
    })
}

fn numbers<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let items = value.as_array().filter(|items| items.len() == N)?;
    let mut out = [0.0; N];
    for (out, item) in out.iter_mut().zip(items) {
        *out = item.as_f64()?;
    }
    Some(out)
}

fn obstacle(index: usize, value: &Value) -> Result<Obstacle, Error> {
    let at = format!("obstacles[{index}]");
    let fields = object(&at, value, &["radius", "path"])?;
    let radius = number(&format!("{at}.radius"), fields.get("radius"), 0.0, [0.5, 1024.0])? as f32;
    let mut keys: Vec<(f64, [f64; 2])> = Vec::new();
    for (index, value) in list(&format!("{at}.path"), fields.get("path"), MAX_KEYS)?.iter().enumerate() {
        let at = format!("{at}.path[{index}]");
        let key = object(&at, value, &["frame", "position"])?;
        let frame = key
            .get("frame")
            .and_then(Value::as_f64)
            .filter(|frame| keys.last().is_none_or(|last| *frame > last.0))
            .ok_or_else(|| refused(format!("{at}.frame must be a number above the one before")))?;
        let position = key
            .get("position")
            .and_then(numbers::<2>)
            .ok_or_else(|| refused(format!("{at}.position must be [x, y]")))?;
        keys.push((frame, position));
    }
    if keys.is_empty() {
        return Err(refused(format!("{at}.path is empty")));
    }
    Ok(Obstacle { radius, keys })
}

fn colour(index: usize, value: &Value) -> Result<[f32; 4], Error> {
    value
        .as_str()
        .and_then(|text| parse_color(text).ok())
        .ok_or_else(|| refused(format!("colors[{index}] is not a colour: {value}")))
}

fn scene(spec: &Value) -> Result<Scene, Error> {
    let map = spec.as_object().ok_or_else(|| refused("its spec must be an object".to_owned()))?;
    if let Some(key) = map.keys().find(|key| !FIELDS.contains(&key.as_str())) {
        return Err(refused(format!("{key} is not a field")));
    }
    match map.get("rule") {
        Some(Value::String(rule)) if rule == "ripple" => {}
        other => {
            let got = other.map_or_else(|| "nothing".to_owned(), Value::to_string);
            return Err(refused(format!("rule must be \"ripple\", got {got}")));
        }
    }
    let width = whole("width", map.get("width"), None, [16, 1024])?;
    let height = whole("height", map.get("height"), None, [16, 1024])?;
    if width * height > MAX_CELLS {
        return Err(refused(format!("width x height must be at most {MAX_CELLS} cells, got {}", width * height)));
    }
    let seed = match map.get("seed") {
        None => Seed::default(),
        Some(Value::String(text)) => Seed::Text(text.clone()),
        value => Seed::Number(whole("seed", value, None, [0, u64::from(u32::MAX)])? as u32),
    };
    let (mut circles, mut image) = (Vec::new(), None);
    if let Some(value) = map.get("start") {
        let start = object("start", value, &["image", "circles"])?;
        for (index, value) in list("start.circles", start.get("circles"), MAX_CIRCLES)?.iter().enumerate() {
            let circle = numbers::<3>(value)
                .filter(|circle| circle[2] > 0.0)
                .ok_or_else(|| refused(format!("start.circles[{index}] must be [x, y, radius], got {value}")))?;
            circles.push(circle.map(|number| number as f32));
        }
        if let Some(value) = start.get("image") {
            let source = value.as_str().ok_or_else(|| refused(format!("start.image must be a path, got {value}")))?;
            image = Some(source.to_owned());
        }
    }
    let obstacles = list("obstacles", map.get("obstacles"), MAX_OBSTACLES)?
        .iter()
        .enumerate()
        .map(|(index, value)| obstacle(index, value))
        .collect::<Result<_, _>>()?;
    let colors = match map.get("colors") {
        None => None,
        Some(value) => match value.as_array().map(Vec::as_slice) {
            Some([low, high]) => Some([colour(0, low)?, colour(1, high)?]),
            _ => return Err(refused(format!("colors must be [low, high], got {value}"))),
        },
    };
    let drops = match map.get("drops") {
        None => None,
        Some(value) => {
            let drops = object("drops", value, &["rate", "strength"])?;
            Some(Drops {
                rate: number("drops.rate", drops.get("rate"), 0.0, [0.0, 1000.0])?,
                strength: number("drops.strength", drops.get("strength"), 0.0, [-10.0, 10.0])? as f32,
            })
        }
    };
    let speed = number("speed", map.get("speed"), 0.5, [0.0, 0.7])? as f32;
    Ok(Scene {
        width: width as usize,
        height: height as usize,
        steps: whole("stepsPerFrame", map.get("stepsPerFrame"), Some(2), [1, 64])? as u32,
        pull: speed * speed,
        keep: 1.0 - number("damping", map.get("damping"), 0.01, [0.0, 1.0])? as f32,
        seed,
        circles,
        image,
        obstacles,
        colors,
        drops,
    })
}

fn over_disc(scene: &Scene, [x, y]: [f32; 2], reach: f32, mut see: impl FnMut(usize, f32, f32)) {
    let span = |at: f32, side: usize| {
        let first = (at - reach).floor().max(0.0) as usize;
        first..((at + reach).ceil().max(0.0) as usize).min(side)
    };
    for row in span(y, scene.height) {
        for column in span(x, scene.width) {
            see(row * scene.width + column, column as f32 + 0.5 - x, row as f32 + 0.5 - y);
        }
    }
}

fn raise(scene: &Scene, heights: &mut [f32], [x, y, radius]: [f32; 3], by: f32) {
    over_disc(scene, [x, y], radius, |cell, dx, dy| {
        heights[cell] += by * (1.0 - (dx * dx + dy * dy) / (radius * radius)).max(0.0);
    });
}

fn displace(scene: &Scene, heights: &mut [f32], obstacle: &Obstacle, from: [f32; 2], to: [f32; 2]) {
    if from == to {
        return;
    }
    let reach = obstacle.radius + 0.5;
    for (at, sign) in [(to, -PUSH), (from, PUSH)] {
        over_disc(scene, at, reach, |cell, dx, dy| {
            heights[cell] += sign * (reach - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
        });
    }
}

fn spread(scene: &Scene, now: &[f32], last: &mut [f32]) {
    let (width, height) = (scene.width, scene.height);
    for row in 0..height {
        let (up, down) = (row.saturating_sub(1) * width, (row + 1).min(height - 1) * width);
        for column in 0..width {
            let at = row * width + column;
            let sides = now[up + column]
                + now[down + column]
                + now[row * width + column.saturating_sub(1)]
                + now[row * width + (column + 1).min(width - 1)];
            let centre = now[at];
            last[at] = (centre + (centre - last[at]) + scene.pull * (sides - 4.0 * centre)) * scene.keep;
        }
    }
}

fn picture_heights(scene: &Scene, source: &str, job: &Job, heights: &mut [f32]) -> Result<(), Error> {
    let unreadable = || refused(format!("cannot read start.image \"{source}\""));
    let bytes = if source.starts_with("data:") {
        decode_data_uri(source).map_err(|_| unreadable())?
    } else {
        std::fs::read(job.files.first().ok_or_else(unreadable)?).map_err(|_| unreadable())?
    };
    let size = (scene.width as u32, scene.height as u32);
    let picture = decode_image_pixels(&bytes, None, Some(size)).map_err(|_| unreadable())?;
    let rgba = picture.rgba.load().map_err(|_| unreadable())?;
    let (across, down) = (picture.width as usize, picture.height as usize);
    for (at, height) in heights.iter_mut().enumerate() {
        let x = (at % scene.width) * across / scene.width;
        let y = (at / scene.width) * down / scene.height;
        let pixel = &rgba[(y * across + x) * 4..][..3];
        let light = 0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2]);
        *height += light / 255.0;
    }
    Ok(())
}

fn record(scene: &Scene, heights: &[f32], out: &mut Vec<u8>) {
    let byte = |value: f32| (value * 255.0).round() as u8;
    for height in heights {
        let level = (0.5 + height * 0.5).clamp(0.0, 1.0);
        match scene.colors {
            None => out.push(byte(level)),
            Some([low, high]) => {
                out.extend(low.iter().zip(high).map(|(low, high)| byte(low + (high - low) * level)));
            }
        }
    }
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let scene = scene(job.spec)?;
    let cells = scene.width * scene.height;
    let channels = if scene.colors.is_some() { 4 } else { 1 };
    let bytes = cells as u64 * channels as u64 * u64::from(job.frames);
    if bytes > MAX_BYTES as u64 {
        return Err(refused(format!(
            "{cells} cells over {} frames is over the {} MiB limit: lower the size or the duration",
            job.frames,
            MAX_BYTES >> 20
        )));
    }
    let mut now = vec![0.0; cells];
    for &circle in &scene.circles {
        raise(&scene, &mut now, circle, 1.0);
    }
    if let Some(source) = &scene.image {
        picture_heights(&scene, source, job, &mut now)?;
    }
    let mut last = now.clone();
    let mut values = Vec::with_capacity(bytes as usize);
    record(&scene, &now, &mut values);
    let mut random = mulberry32(hash_seed(&scene.seed));
    let steps_per_second = job.fps * f64::from(scene.steps);
    let mut dropped = 0u64;
    let mut step = 0u64;
    for frame in 1..job.frames {
        for part in 0..scene.steps {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            spread(&scene, &now, &mut last);
            std::mem::swap(&mut now, &mut last);
            let time = |part: u32| f64::from(frame - 1) + f64::from(part) / f64::from(scene.steps);
            for obstacle in &scene.obstacles {
                displace(&scene, &mut now, obstacle, obstacle.at(time(part)), obstacle.at(time(part + 1)));
            }
            step += 1;
            if let Some(drops) = &scene.drops {
                while (dropped as f64) * steps_per_second < step as f64 * drops.rate {
                    let x = (random() * scene.width as f64) as f32;
                    let y = (random() * scene.height as f64) as f32;
                    raise(&scene, &mut now, [x, y, DROP_RADIUS], drops.strength);
                    dropped += 1;
                }
            }
        }
        record(&scene, &now, &mut values);
    }
    let (width, height) = (scene.width as u32, scene.height as u32);
    Ok(BakeData {
        kind: KIND.name.to_owned(),
        frames: job.frames,
        fps: job.fps,
        tracks: vec![TrackData {
            name: "grid".to_owned(),
            items: 1,
            values: Values::Grid { width, height, channels, values },
            names: Vec::new(),
            scale: None,
            start: None,
        }],
        events: Vec::new(),
        event_kinds: Vec::new(),
        event_names: Vec::new(),
    })
}
