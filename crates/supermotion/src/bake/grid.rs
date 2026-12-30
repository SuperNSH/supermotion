use std::cell::Cell;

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

mod gpu;
mod life;
mod reaction;
mod ripple;
mod smoke;

thread_local! {
    static GRID_GPU_ACTIVE: Cell<Option<bool>> = const { Cell::new(None) };
    static GRID_LAST_FELL_BACK_TO_CPU: Cell<bool> = const { Cell::new(false) };
}

struct GridGpuGuard(Option<bool>);

impl Drop for GridGpuGuard {
    fn drop(&mut self) {
        GRID_GPU_ACTIVE.with(|flag| flag.set(self.0));
    }
}

pub(crate) fn with_gpu_active<R>(active: bool, f: impl FnOnce() -> R) -> R {
    let prev = GRID_GPU_ACTIVE.with(|flag| flag.replace(Some(active)));
    let _guard = GridGpuGuard(prev);
    f()
}

pub(crate) fn gpu_active() -> bool {
    let explicit = GRID_GPU_ACTIVE.with(Cell::get);
    if explicit == Some(false) {
        return false;
    }
    if let Some(env) = std::env::var_os("SUPERMOTION_GRID_GPU") {
        if env == "0" || env == "false" {
            return false;
        }
        if env == "1" || env == "true" {
            return true;
        }
    }
    explicit.unwrap_or(false)
}

pub(crate) fn take_fell_back_to_cpu() -> bool {
    GRID_LAST_FELL_BACK_TO_CPU.with(|flag| flag.replace(false))
}

pub(crate) fn cache_backend_key(spec: &Value) -> Option<String> {
    if !gpu_active() {
        return None;
    }
    if !matches!(spec.get("rule").and_then(Value::as_str), Some("ripple" | "reaction-diffusion" | "smoke")) {
        return None;
    }
    gpu::backend_tag()
}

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

enum ParsedRule {
    Ripple(ripple::Ripple),
    Life(life::Life),
    Reaction(reaction::Reaction),
    Smoke(smoke::Smoke),
}

impl ParsedRule {
    fn step(&mut self, scene: &Scene, frames: [f64; 2]) {
        match self {
            Self::Ripple(rule) => rule.step(scene, frames),
            Self::Life(rule) => rule.step(scene, frames),
            Self::Reaction(rule) => rule.step(scene, frames),
            Self::Smoke(rule) => rule.step(scene, frames),
        }
    }
}

fn scene(job: &Job) -> Result<(Scene, ParsedRule), Error> {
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
    let rule = match rule {
        "ripple" => ParsedRule::Ripple(ripple::Ripple::new(map, &scene, job.fps)?),
        "life" => ParsedRule::Life(life::Life::new(map, &scene)?),
        "reaction-diffusion" => ParsedRule::Reaction(reaction::Reaction::new(map, &scene)?),
        _ => ParsedRule::Smoke(smoke::Smoke::new(map, &scene)?),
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

#[inline]
fn record_slice(colors: Option<[[f32; 4]; 2]>, src: &[f32], out: &mut Vec<u8>, level: impl Fn(f32) -> f32) {
    let byte = |value: f32| (value * 255.0).round() as u8;
    let cells = src.len();
    let start = out.len();
    match colors {
        None => {
            out.resize(start + cells, 0);
            let dst = &mut out[start..start + cells];
            for (&raw, slot) in src.iter().zip(dst.iter_mut()) {
                *slot = byte(level(raw).clamp(0.0, 1.0));
            }
        }
        Some([low, high]) => {
            out.resize(start + cells * 4, 0);
            let dst = &mut out[start..start + cells * 4];
            let diff = [high[0] - low[0], high[1] - low[1], high[2] - low[2], high[3] - low[3]];
            for (&raw, pixel) in src.iter().zip(dst.as_chunks_mut::<4>().0.iter_mut()) {
                let t = level(raw).clamp(0.0, 1.0);
                pixel[0] = byte(low[0] + diff[0] * t);
                pixel[1] = byte(low[1] + diff[1] * t);
                pixel[2] = byte(low[2] + diff[2] * t);
                pixel[3] = byte(low[3] + diff[3] * t);
            }
        }
    }
}

fn record(scene: &Scene, rule: &ParsedRule, out: &mut Vec<u8>) {
    let cells = scene.width * scene.height;
    match rule {
        ParsedRule::Ripple(r) => record_slice(scene.colors, &r.now[..cells], out, |v| 0.5 + v * 0.5),
        ParsedRule::Life(l) => l.record(scene.colors, out),
        ParsedRule::Reaction(r) => record_slice(scene.colors, &r.now[1][..cells], out, |v| v * reaction::SHOWN),
        ParsedRule::Smoke(s) => record_slice(scene.colors, &s.density[..cells], out, |v| v),
    }
}

fn run(job: &Job) -> Result<BakeData, Error> {
    GRID_LAST_FELL_BACK_TO_CPU.with(|flag| flag.set(false));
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
    let want_gpu = gpu_active() && !matches!(rule, ParsedRule::Life(_));
    let gpu_values = if want_gpu {
        let sim = match &mut rule {
            ParsedRule::Ripple(r) => Some(gpu::GpuSimInput::Ripple(r)),
            ParsedRule::Reaction(r) => Some(gpu::GpuSimInput::Reaction(r)),
            ParsedRule::Smoke(s) => Some(gpu::GpuSimInput::Smoke(s)),
            ParsedRule::Life(_) => None,
        };
        if let Some(sim) = sim {
            match gpu::run_shared(&scene, sim, job.frames, job.cancelled, job.progress) {
                Some(Ok(values)) => Some(values),
                Some(Err(Error::Cancelled)) => return Err(Error::Cancelled),
                Some(Err(err)) => {
                    log::warn!(target: nsh_media::USER_LOG_TARGET, "gridSim: GPU compute failed ({err}); falling back to CPU");
                    if matches!(rule, ParsedRule::Ripple(_))
                        && let Some(map) = job.spec.as_object()
                    {
                        rule = ParsedRule::Ripple(ripple::Ripple::new(map, &scene, job.fps)?);
                    }
                    None
                }
                None => None,
            }
        } else {
            None
        }
    } else {
        None
    };
    if want_gpu && gpu_values.is_none() {
        GRID_LAST_FELL_BACK_TO_CPU.with(|flag| flag.set(true));
    }
    let values = match gpu_values {
        Some(values) => values,
        None => run_cpu(&scene, &mut rule, job, bytes as usize)?,
    };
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

fn run_cpu(scene: &Scene, rule: &mut ParsedRule, job: &Job, bytes: usize) -> Result<Vec<u8>, Error> {
    let mut values = Vec::with_capacity(bytes);
    record(scene, rule, &mut values);
    for frame in 1..job.frames {
        for part in 0..scene.steps {
            if (job.cancelled)() {
                return Err(Error::Cancelled);
            }
            let time = |part: u32| f64::from(frame - 1) + f64::from(part) / f64::from(scene.steps);
            rule.step(scene, [time(part), time(part + 1)]);
        }
        record(scene, rule, &mut values);
        (job.progress)(frame + 1);
    }
    Ok(values)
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

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a
            .iter()
            .zip(b)
            .map(|(&x, &y)| {
                let d = f64::from(x) - f64::from(y);
                d * d
            })
            .sum::<f64>()
            / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    }

    fn ssim(a: &[u8], b: &[u8]) -> f64 {
        let n = a.len() as f64;
        let mean_a = a.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
        let mean_b = b.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
        let (mut var_a, mut var_b, mut cov) = (0.0, 0.0, 0.0);
        for (&x, &y) in a.iter().zip(b) {
            let da = f64::from(x) - mean_a;
            let db = f64::from(y) - mean_b;
            var_a += da * da;
            var_b += db * db;
            cov += da * db;
        }
        var_a /= n;
        var_b /= n;
        cov /= n;
        let c1 = (0.01 * 255.0f64).powi(2);
        let c2 = (0.03 * 255.0f64).powi(2);
        ((2.0 * mean_a * mean_b + c1) * (2.0 * cov + c2))
            / ((mean_a * mean_a + mean_b * mean_b + c1) * (var_a + var_b + c2))
    }

    #[test]
    fn gpu_compute_matches_cpu_and_stays_deterministic() {
        let Ok(shared) = nsh_render::SharedGpuContext::get() else {
            return;
        };
        if !gpu::device_supports_compute(shared.device()) {
            return;
        }
        let specs = [
            (
                "ripple_drops_colors",
                json!({
                    "kind": "gridSim",
                    "rule": "ripple",
                    "width": 64,
                    "height": 48,
                    "seed": 7,
                    "drops": { "rate": 25.0, "strength": 0.9 },
                    "colors": ["#102040", "#80d0ff"],
                    "start": { "circles": [[32, 24, 6]] },
                    "obstacles": [{ "radius": 4, "path": [{ "frame": 0, "position": [10, 24] }, { "frame": 5, "position": [54, 24] }] }],
                }),
                40.0,
                0.995,
            ),
            (
                "reaction_diffusion",
                json!({
                    "kind": "gridSim",
                    "rule": "reaction-diffusion",
                    "width": 48,
                    "height": 48,
                    "start": { "circles": [[24, 24, 6]] },
                    "obstacles": [{ "radius": 3, "path": [{ "frame": 0, "position": [10, 12] }, { "frame": 5, "position": [38, 12] }] }],
                }),
                45.0,
                0.998,
            ),
            (
                "smoke_obstacles",
                json!({
                    "kind": "gridSim",
                    "rule": "smoke",
                    "width": 48,
                    "height": 48,
                    "iterations": 20,
                    "start": { "circles": [[24, 34, 6]] },
                    "obstacles": [
                        { "radius": 4, "emit": 0.9, "path": [{ "frame": 0, "position": [24, 38] }] },
                        { "radius": 5, "path": [{ "frame": 0, "position": [24, 20] }, { "frame": 5, "position": [28, 20] }] }
                    ],
                }),
                40.0,
                0.995,
            ),
        ];
        for (name, spec, min_psnr, min_ssim) in specs {
            let job = Job { spec: &spec, fps: 30.0, frames: 6, files: &[], cancelled: &|| false, progress: &|_| {} };
            let (parsed_scene, mut cpu_rule) = scene(&job).expect("scene");
            let cpu = run_cpu(&parsed_scene, &mut cpu_rule, &job, 1 << 20).expect("cpu");
            let run_gpu_once = || {
                let (s, mut r) = scene(&job).expect("scene");
                let sim = match &mut r {
                    ParsedRule::Ripple(v) => gpu::GpuSimInput::Ripple(v),
                    ParsedRule::Reaction(v) => gpu::GpuSimInput::Reaction(v),
                    ParsedRule::Smoke(v) => gpu::GpuSimInput::Smoke(v),
                    ParsedRule::Life(_) => unreachable!(),
                };
                gpu::run_with_device(shared.device(), shared.queue(), &s, sim, job.frames, job.cancelled, job.progress)
                    .expect("gpu")
            };
            let gpu_a = run_gpu_once();
            let gpu_b = run_gpu_once();
            assert_eq!(gpu_a, gpu_b, "{name}: GPU gridSim must be deterministic");
            assert_eq!(cpu.len(), gpu_a.len(), "{name}: byte length mismatch");
            let db = psnr(&cpu, &gpu_a);
            let sim = ssim(&cpu, &gpu_a);
            assert!(db >= min_psnr, "{name}: PSNR too low ({db:.2} dB < {min_psnr:.1} dB)");
            assert!(sim >= min_ssim, "{name}: SSIM too low ({sim:.5} < {min_ssim:.4})");
        }
    }

    #[test]
    fn gpu_compute_grows_event_buffer_and_batches_multiple_chunks_cleanly() {
        let Ok(shared) = nsh_render::SharedGpuContext::get() else {
            return;
        };
        if !gpu::device_supports_compute(shared.device()) {
            return;
        }
        let spec = json!({
            "kind": "gridSim",
            "rule": "ripple",
            "width": 32,
            "height": 24,
            "seed": 42,
            "stepsPerFrame": 4,
            "drops": { "rate": 250.0, "strength": 0.6 },
            "start": { "circles": [[16, 12, 4]] },
            "obstacles": (0..20).map(|i| json!({
                "radius": 2.0,
                "path": [
                    { "frame": 0, "position": [2 + (i % 10) * 3, 4 + (i / 10) * 10] },
                    { "frame": 20, "position": [30 - (i % 10) * 3, 20 - (i / 10) * 10] }
                ]
            })).collect::<Vec<_>>(),
        });
        let job = Job { spec: &spec, fps: 30.0, frames: 20, files: &[], cancelled: &|| false, progress: &|_| {} };
        let (parsed_scene, mut cpu_rule) = scene(&job).expect("scene");
        let cpu = run_cpu(&parsed_scene, &mut cpu_rule, &job, 1 << 20).expect("cpu");
        let (s, mut r) = scene(&job).expect("scene");
        let sim = match &mut r {
            ParsedRule::Ripple(v) => gpu::GpuSimInput::Ripple(v),
            _ => unreachable!(),
        };
        let gpu =
            gpu::run_with_device(shared.device(), shared.queue(), &s, sim, job.frames, job.cancelled, job.progress)
                .expect("gpu grows event buffer dynamically");
        assert_eq!(cpu.len(), gpu.len());
        let db = psnr(&cpu, &gpu);
        assert!(db >= 40.0, "batched high-event ripple PSNR too low ({db:.2} dB)");
    }

    #[test]
    fn backend_cache_key_is_none_for_cpu_and_life_and_some_for_gpu_rules() {
        let ripple = json!({ "kind": "gridSim", "rule": "ripple", "width": 32, "height": 24 });
        let life = json!({ "kind": "gridSim", "rule": "life", "width": 32, "height": 24 });
        with_gpu_active(false, || {
            assert_eq!(cache_backend_key(&ripple), None);
            assert_eq!(cache_backend_key(&life), None);
        });
        with_gpu_active(true, || {
            assert_eq!(cache_backend_key(&life), None);
            if gpu::backend_tag().is_some() {
                assert!(cache_backend_key(&ripple).is_some_and(|k| k.starts_with("gpu:")));
            }
        });
    }

    #[test]
    fn gpu_fallback_preserves_ripple_prng_warns_user_and_never_poisons_gpu_cache() {
        crate::app_log::print_to_stderr();
        let spec = json!({
            "kind": "gridSim",
            "rule": "ripple",
            "width": 32,
            "height": 24,
            "seed": "fallback-prng",
            "drops": { "rate": 60.0, "strength": 0.9 },
            "start": { "circles": [[16, 12, 4]] }
        });
        let dir = tempfile::tempdir().expect("tempdir");
        let assets = crate::assets::AssetResolver::from_files(dir.path(), []).expect("assets");
        let bakes = crate::bake::Bakes::new(1 << 24);
        let request = crate::bake::Request { name: "g", spec: &spec, fps: 30.0, frames: 6 };

        let cpu_dir = dir.path().join("cpu");
        let cpu_baked = with_gpu_active(false, || bakes.get(&request, &assets, &cpu_dir, &|| false)).expect("cpu");

        let gpu_dir = dir.path().join("gpu");
        let warnings = crate::app_log::Warnings::collect();
        let fallback_baked = with_gpu_active(true, || {
            gpu::with_injected_failure("injected mid-run failure", || bakes.get(&request, &assets, &gpu_dir, &|| false))
        })
        .expect("fallback succeeds");
        let collected = warnings.take();

        assert!(
            collected.iter().any(|w| w.contains("gridSim: GPU compute failed") && w.contains("falling back to CPU")),
            "expected USER_LOG_TARGET fallback warning, got {collected:?}"
        );
        assert_eq!(fallback_baked.key, cpu_baked.key, "fallback must cache under CPU key, not gpu:* key");
        let cached_files: Vec<_> = std::fs::read_dir(gpu_dir.join(crate::bake::BAKES))
            .expect("bakes dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(cached_files, vec![format!("{}.smbake", cpu_baked.key)]);
        assert_eq!(
            supermotion_3d::bake::encode(&with_gpu_active(false, || {
                run(&Job { spec: &spec, fps: 30.0, frames: 6, files: &[], cancelled: &|| false, progress: &|_| {} })
                    .expect("cpu run")
            }))
            .expect("encode cpu"),
            std::fs::read(gpu_dir.join(crate::bake::BAKES).join(format!("{}.smbake", cpu_baked.key))).expect("smbake"),
            "fallback Ripple PRNG must match pure CPU run bit-for-bit"
        );
    }
}
