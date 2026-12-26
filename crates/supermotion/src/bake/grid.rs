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

mod life;
mod reaction;
mod ripple;
mod smoke;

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

const FIELDS: &[&str] = &["kind", "rule", "width", "height", "stepsPerFrame", "seed", "start", "obstacles", "colors"];
const RULES: [(&str, u64, &[&str]); 4] = [
    ("ripple", 2, ripple::FIELDS),
    ("life", 1, life::FIELDS),
    ("reaction-diffusion", 16, reaction::FIELDS),
    ("smoke", 1, smoke::FIELDS),
];

trait Rule {
    fn step(&mut self, scene: &Scene, frames: [f64; 2]);
    fn level(&self, cell: usize) -> f32;
}

struct Scene {
    width: usize,
    height: usize,
    steps: u32,
    seed: Seed,
    circles: Vec<[f32; 3]>,
    picture: Vec<f32>,
    density: f64,
    obstacles: Vec<Obstacle>,
    colors: Option<[[f32; 4]; 2]>,
}

impl Scene {
    fn marks(&self) -> Vec<f32> {
        let mut marks = vec![0.0; self.width * self.height];
        for &[x, y, radius] in &self.circles {
            over_disc(self, [x, y], radius, |cell, dx, dy| {
                if dx * dx + dy * dy < radius * radius {
                    marks[cell] = 1.0;
                }
            });
        }
        for (mark, &light) in marks.iter_mut().zip(&self.picture) {
            *mark = light.max(*mark);
        }
        if self.density > 0.0 {
            let mut random = mulberry32(hash_seed(&self.seed));
            for mark in &mut marks {
                if random() < self.density {
                    *mark = 1.0;
                }
            }
        }
        marks
    }
}

struct Obstacle {
    radius: f32,
    emit: f32,
    keys: Vec<(f64, [f64; 2])>,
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

fn number(at: &str, value: Option<&Value>, unset: Option<f64>, [min, max]: [f64; 2]) -> Result<f64, Error> {
    let found = match value {
        Some(value) => value.as_f64(),
        None => unset,
    };
    found.filter(|number| (min..=max).contains(number)).ok_or_else(|| {
        let got = value.map_or_else(|| "nothing".to_owned(), Value::to_string);
        refused(format!("{at} must be a number from {min} to {max}, got {got}"))
    })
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

fn obstacle(index: usize, value: &Value, known: &[&str]) -> Result<Obstacle, Error> {
    let at = format!("obstacles[{index}]");
    let fields = object(&at, value, known)?;
    let radius = number(&format!("{at}.radius"), fields.get("radius"), None, [0.5, 1024.0])? as f32;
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
    let emit = number(&format!("{at}.emit"), fields.get("emit"), Some(0.0), [0.0, 1.0])? as f32;
    Ok(Obstacle { radius, emit, keys })
}

fn colour(index: usize, value: &Value) -> Result<[f32; 4], Error> {
    value
        .as_str()
        .and_then(|text| parse_color(text).ok())
        .ok_or_else(|| refused(format!("colors[{index}] is not a colour: {value}")))
}

fn scene(job: &Job) -> Result<(Scene, Box<dyn Rule>), Error> {
    let map = job.spec.as_object().ok_or_else(|| refused("its spec must be an object".to_owned()))?;
    let wanted = map.get("rule");
    let Some(&(rule, steps, own)) = RULES.iter().find(|(name, ..)| wanted.and_then(Value::as_str) == Some(name)) else {
        let rules = RULES.map(|(name, ..)| format!("\"{name}\"")).join(", ");
        let got = wanted.map_or_else(|| "nothing".to_owned(), Value::to_string);
        return Err(refused(format!("rule must be one of {rules}, got {got}")));
    };
    if let Some(key) = map.keys().find(|key| !FIELDS.contains(&key.as_str()) && !own.contains(&key.as_str())) {
        return Err(refused(format!("{key} is not a field of rule {rule}")));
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
    let (mut circles, mut image, mut density) = (Vec::new(), None, 0.0);
    if let Some(value) = map.get("start") {
        let fields: &[&str] = if rule == "ripple" { &["image", "circles"] } else { &["image", "circles", "density"] };
        let start = object("start", value, fields)?;
        for (index, value) in list("start.circles", start.get("circles"), MAX_CIRCLES)?.iter().enumerate() {
            let circle = numbers::<3>(value)
                .filter(|circle| circle[2] > 0.0)
                .ok_or_else(|| refused(format!("start.circles[{index}] must be [x, y, radius], got {value}")))?;
            circles.push(circle.map(|number| number as f32));
        }
        if let Some(value) = start.get("image") {
            let source = value.as_str().ok_or_else(|| refused(format!("start.image must be a path, got {value}")))?;
            image = Some(source);
        }
        density = number("start.density", start.get("density"), Some(0.0), [0.0, 1.0])?;
    }
    let obstacle_fields: &[&str] = if rule == "smoke" { &["radius", "path", "emit"] } else { &["radius", "path"] };
    let obstacles = list("obstacles", map.get("obstacles"), MAX_OBSTACLES)?
        .iter()
        .enumerate()
        .map(|(index, value)| obstacle(index, value, obstacle_fields))
        .collect::<Result<_, _>>()?;
    let colors = match map.get("colors") {
        None => None,
        Some(value) => match value.as_array().map(Vec::as_slice) {
            Some([low, high]) => Some([colour(0, low)?, colour(1, high)?]),
            _ => return Err(refused(format!("colors must be [low, high], got {value}"))),
        },
    };
    let (width, height) = (width as usize, height as usize);
    let picture = match image {
        None => Vec::new(),
        Some(source) => brightness([width, height], source, job)?,
    };
    let steps = whole("stepsPerFrame", map.get("stepsPerFrame"), Some(steps), [1, 64])? as u32;
    let scene = Scene { width, height, steps, seed, circles, picture, density, obstacles, colors };
    let rule: Box<dyn Rule> = match rule {
        "ripple" => Box::new(ripple::Ripple::new(map, &scene, job.fps)?),
        "life" => Box::new(life::Life::new(map, &scene)?),
        "reaction-diffusion" => Box::new(reaction::Reaction::new(map, &scene)?),
        _ => Box::new(smoke::Smoke::new(map, &scene)?),
    };
    Ok((scene, rule))
}

fn over_disc(scene: &Scene, [x, y]: [f32; 2], reach: f32, mut see: impl FnMut(usize, f32, f32)) {
    let span = |at: f32, side: usize| {
        let first = (at - reach).floor().max(0.0) as usize;
        first..((at + reach).ceil().max(0.0) as usize).min(side)
    };
    let rows = span(y, scene.height);
    let columns = span(x, scene.width);
    let width = scene.width;
    for row in rows {
        let row_offset = row * width;
        let dy = row as f32 + 0.5 - y;
        for column in columns.clone() {
            see(row_offset + column, column as f32 + 0.5 - x, dy);
        }
    }
}

fn brightness([width, height]: [usize; 2], source: &str, job: &Job) -> Result<Vec<f32>, Error> {
    let unreadable = || refused(format!("cannot read start.image \"{source}\""));
    let bytes = if source.starts_with("data:") {
        decode_data_uri(source).map_err(|_| unreadable())?
    } else {
        std::fs::read(job.files.first().ok_or_else(unreadable)?).map_err(|_| unreadable())?
    };
    let size = (width as u32, height as u32);
    let picture = decode_image_pixels(&bytes, None, Some(size)).map_err(|_| unreadable())?;
    let rgba = picture.rgba.load().map_err(|_| unreadable())?;
    let (across, down) = (picture.width as usize, picture.height as usize);
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        let y = row * down / height;
        let row_rgba = &rgba[y * across * 4..];
        for column in 0..width {
            let x = column * across / width;
            let pixel = &row_rgba[x * 4..][..3];
            let light = 0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2]);
            out.push(light / 255.0);
        }
    }
    Ok(out)
}

fn record(scene: &Scene, rule: &dyn Rule, out: &mut Vec<u8>) {
    let byte = |value: f32| (value * 255.0).round() as u8;
    let cells = scene.width * scene.height;
    let start = out.len();
    match scene.colors {
        None => {
            out.resize(start + cells, 0);
            let dst = &mut out[start..start + cells];
            for (cell, slot) in dst.iter_mut().enumerate() {
                *slot = byte(rule.level(cell).clamp(0.0, 1.0));
            }
        }
        Some([low, high]) => {
            out.resize(start + cells * 4, 0);
            let dst = &mut out[start..start + cells * 4];
            let diff = [high[0] - low[0], high[1] - low[1], high[2] - low[2], high[3] - low[3]];
            for (cell, pixel) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let level = rule.level(cell).clamp(0.0, 1.0);
                pixel[0] = byte(low[0] + diff[0] * level);
                pixel[1] = byte(low[1] + diff[1] * level);
                pixel[2] = byte(low[2] + diff[2] * level);
                pixel[3] = byte(low[3] + diff[3] * level);
            }
        }
    }
}

fn run(job: &Job) -> Result<BakeData, Error> {
    let (scene, mut rule) = scene(job)?;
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
    let mut values = Vec::with_capacity(bytes as usize);
    record(&scene, rule.as_ref(), &mut values);
    for frame in 1..job.frames {
        for part in 0..scene.steps {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            let time = |part: u32| f64::from(frame - 1) + f64::from(part) / f64::from(scene.steps);
            rule.step(&scene, [time(part), time(part + 1)]);
        }
        record(&scene, rule.as_ref(), &mut values);
        (job.progress)(frame + 1);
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use supermotion_3d::bake::encode;

    use super::*;

    #[test]
    fn two_bakes_of_every_rule_give_equal_bytes() {
        for (rule, ..) in RULES {
            let spec = json!({
                "kind": "gridSim",
                "rule": rule,
                "width": 32,
                "height": 24,
                "start": { "circles": [[16, 12, 4]] },
                "obstacles": [{ "radius": 3, "path": [{ "frame": 0, "position": [4, 12] }, { "frame": 5, "position": [28, 12] }] }],
            });
            let bake = || {
                let job =
                    Job { spec: &spec, fps: 30.0, frames: 6, files: &[], cancelled: &|| false, progress: &|_| {} };
                encode(&run(&job).expect("bakes")).expect("encodes")
            };
            assert!(bake() == bake(), "{rule}");
        }
    }
}
