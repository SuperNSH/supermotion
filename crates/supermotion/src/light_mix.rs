use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

use nsh_scene::display::{DisplayItem, DisplayList, Pixels, Rect};
use serde_json::{Value, json};
use supermotion_3d::{ToneMapping, linear_to_srgb, map_tone, srgb_to_linear};

use crate::{
    Crop, Error,
    render::Renderer,
    review::{Edges, Session, Source, Xf, at_frames, check_sheet, contact_sheet, is_png, placed, write_output},
    three::{HeldScene, RESOLVED},
    timespec::{TimeList, TimePoint},
};

pub(crate) const DEFAULT_SCALE: f32 = 0.5;
const SHEET_COLUMNS: u32 = 4;
const WHOLE_PICTURE: &str = "all";
const GAINS: [f32; 5] = [8.0, 1.0, 0.125, 0.015_625, 0.001_953_125];
const CLIPPED: u8 = 250;
const CLIPPED_SHARE: usize = 10_000;
const MAX_SAMPLES: usize = 4096;
const SOLVER_STEPS: usize = 40;
const SLOPE_STEP: f32 = 0.02;
const MAX_STEP: f32 = 1.5;
const MAX_LOG: f32 = 7.0;
const SOLVED: f32 = 1e-4;
const CHECKS: usize = 4;
const CLOSE: f32 = 0.005;
const REACHED: f32 = 0.03;

pub(crate) struct LightsJob {
    pub(crate) source: Source,
    pub(crate) at: TimePoint,
    pub(crate) targets: Vec<(String, f32)>,
    pub(crate) regions: Vec<(String, Crop)>,
    pub(crate) output: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) struct Mixed {
    pub(crate) composition: String,
    pub(crate) frame: u32,
    pub(crate) seconds: f64,
    pub(crate) scenes: usize,
    pub(crate) targets: Vec<MixedTarget>,
    pub(crate) lights: Vec<MixedLight>,
    pub(crate) drawn_once: Vec<&'static str>,
}

#[derive(Debug)]
pub(crate) struct MixedTarget {
    pub(crate) name: String,
    pub(crate) asked: f32,
    pub(crate) before: f32,
    pub(crate) after: f32,
}

impl MixedTarget {
    pub(crate) fn reached(&self) -> bool {
        off_by(self.asked, self.after) <= REACHED
    }
}

#[derive(Debug)]
pub(crate) struct MixedLight {
    pub(crate) kind: String,
    pub(crate) color: String,
    pub(crate) position: Value,
    pub(crate) before: f64,
    pub(crate) intensity: f64,
}

pub(crate) fn run(job: &LightsJob) -> Result<Mixed, Error> {
    if let Some(output) = &job.output
        && !is_png(output)
    {
        return Err(Error::invalid(format!("the lights are drawn as one .png; got {}", output.display())));
    }
    let mut session = Session::open(&job.source)?;
    let at = TimeList(vec![job.at.clone()]);
    let frame = at_frames(&job.source, &at, session.total(), session.fps())?.into_iter().next().unwrap_or(0);
    let list = session.display_list(frame)?;
    let (picture, scenes) = Picture::find(&list, job.source.renderer)
        .ok_or_else(|| Error::invalid(format!("frame {frame} of {} draws no Scene3D", session.meta.id)))?;
    let root: Value = serde_json::from_str(picture.held.json())
        .map_err(|error| Error::invalid(format!("the scene of frame {frame} is not JSON: {error}")))?;
    let strengths = strengths(&root);
    if strengths.iter().all(|&strength| strength == 0.0) {
        return Err(Error::invalid(format!("the Scene3D of frame {frame} has no <Light> that is on")));
    }
    if !root["output"].is_null() {
        return Err(Error::invalid("lights mixes a colour picture, and this Scene3D sets output"));
    }
    let unit = session.meta.width as f32 / list.size().width;
    let areas = job
        .targets
        .iter()
        .map(|(name, _)| picture.area(name, &root, &job.regions, unit))
        .collect::<Result<Vec<_>, Error>>()?;
    let asked: Vec<f32> = job.targets.iter().map(|&(_, level)| level).collect();

    let original = picture.draw(&root)?;
    let before: Vec<f32> = areas.iter().map(|area| drawn_brightness(&original, area)).collect();
    let (mixer, alone) = Mixer::new(&picture, &root, &strengths, &areas, job.output.is_some())?;
    let best = search(&picture, &root, &mixer, &areas, &asked, &before)?;

    if let Some(output) = &job.output {
        let pictures: Vec<Vec<u8>> = [original, best.rgba].into_iter().chain(alone).collect();
        let count = pictures.len() as u32;
        let mut cells = Vec::with_capacity(pictures.len());
        for (index, rgba) in pictures.into_iter().enumerate() {
            let image = session.paint(picture.replaced(&list, rgba))?;
            check_sheet(count, SHEET_COLUMNS, image.size(), "--scale")?;
            cells.push(((index + 1).to_string(), image));
        }
        write_output(output, &contact_sheet(&cells, SHEET_COLUMNS)?)?;
    }

    let targets = job
        .targets
        .iter()
        .zip(before.iter().zip(&best.after))
        .map(|((name, asked), (&before, &after))| MixedTarget { name: name.clone(), asked: *asked, before, after })
        .collect();
    let lights = root["lights"].as_array().into_iter().flatten();
    Ok(Mixed {
        composition: session.meta.id.clone(),
        frame,
        seconds: f64::from(frame) / session.fps(),
        scenes,
        targets,
        lights: lights
            .zip(strengths.iter().zip(best.strengths))
            .map(|(light, (&before, intensity))| MixedLight {
                kind: light["type"].as_str().unwrap_or("light").to_owned(),
                color: hex(&light["color"]),
                position: match light["type"].as_str() {
                    Some("ambient") => Value::Null,
                    _ => light["position"].clone(),
                },
                before,
                intensity,
            })
            .collect(),
        drawn_once: drawn_once(&root),
    })
}

struct Best {
    miss: f32,
    strengths: Vec<f64>,
    after: Vec<f32>,
    rgba: Vec<u8>,
}

fn search(
    picture: &Picture,
    root: &Value,
    mixer: &Mixer,
    areas: &[Vec<f32>],
    asked: &[f32],
    before: &[f32],
) -> Result<Best, Error> {
    let old = strengths(root);
    let mut logs = vec![0.0_f32; old.len()];
    let shift = |aim: f32, wanted: f32, got: f32| (aim + wanted - got).clamp(0.0, 1.0);
    let mut aims: Vec<f32> = asked
        .iter()
        .zip(mixer.read(&logs))
        .zip(before)
        .map(|((&asked, read), &drawn)| shift(asked, read, drawn))
        .collect();
    let mut best: Option<Best> = None;
    for _ in 0..CHECKS {
        logs = solve(&aims, logs, |logs| mixer.read(logs));
        let strengths: Vec<f64> =
            old.iter().zip(&logs).map(|(&old, &log)| four_digits(old * f64::from(log).exp())).collect();
        let rgba = picture.draw(&with_strengths(root, &strengths))?;
        let after: Vec<f32> = areas.iter().map(|area| drawn_brightness(&rgba, area)).collect();
        let miss = asked.iter().zip(&after).map(|(&asked, &after)| off_by(asked, after)).fold(0.0, f32::max);
        for (aim, (&asked, &after)) in aims.iter_mut().zip(asked.iter().zip(&after)) {
            *aim = shift(*aim, asked, after);
        }
        if best.as_ref().is_none_or(|best| miss < best.miss) {
            best = Some(Best { miss, strengths, after, rgba });
        }
        if miss <= CLOSE {
            break;
        }
    }
    best.ok_or_else(|| Error::invalid("no light strength was tried"))
}

fn off_by(asked: f32, after: f32) -> f32 {
    (after - asked).abs() / asked.max(0.01)
}

fn four_digits(value: f64) -> f64 {
    format!("{value:.3e}").parse().unwrap_or(value)
}

fn strengths(root: &Value) -> Vec<f64> {
    let lights = root["lights"].as_array().into_iter().flatten();
    lights.map(|light| light["intensity"].as_f64().unwrap_or(1.0)).collect()
}

fn with_strengths(root: &Value, strengths: &[f64]) -> Value {
    let mut root = root.clone();
    if let Some(lights) = root["lights"].as_array_mut() {
        for (light, strength) in lights.iter_mut().zip(strengths) {
            light["intensity"] = json!(strength);
        }
    }
    root
}

fn without_effects(root: &Value) -> Value {
    let mut plain = root.clone();
    if let Some(fields) = plain.as_object_mut() {
        for name in ["bloom", "post", "godRays", "motionBlur", "outputColorSpace"] {
            fields.remove(name);
        }
    }
    if plain["quality"].is_object() {
        plain["quality"]["denoise"] = json!(false);
    }
    plain
}

fn lit_by(root: &Value, only: Option<usize>) -> Value {
    let mut plain = without_effects(root);
    plain["background"] = Value::Null;
    plain["toneMapping"] = json!("linear");
    if let Some(lights) = plain["lights"].as_array_mut() {
        for (index, light) in lights.iter_mut().enumerate() {
            if Some(index) != only {
                light["intensity"] = json!(0);
                light["castShadow"] = json!(false);
            }
        }
    }
    plain
}

fn drawn_once(root: &Value) -> Vec<&'static str> {
    let on = |name: &str| !root[name].is_null();
    let mut objects = root["objects"].as_array().into_iter().flatten();
    let glass = objects.any(|object| object["material"]["transmission"].as_f64().is_some_and(|amount| amount > 0.0));
    [("bloom", on("bloom")), ("god rays", on("godRays")), ("post effects", on("post")), ("glass", glass)]
        .into_iter()
        .filter_map(|(name, used)| used.then_some(name))
        .collect()
}

fn hex(color: &Value) -> String {
    let byte = |index: usize| (color[index].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(0), byte(1), byte(2))
}

fn names_of(object: &Value) -> Vec<String> {
    let mut names = Vec::new();
    match &object["lightGroup"] {
        Value::String(name) => names.push(name.clone()),
        Value::Array(list) => names.extend(list.iter().filter_map(Value::as_str).map(str::to_owned)),
        _ => {}
    }
    let watches = object["watch"].as_array().into_iter().flatten();
    names.extend(watches.filter_map(|watch| watch["name"].as_str()).map(str::to_owned));
    names.extend(object["objectId"].as_u64().map(|id| id.to_string()));
    names
}

struct Picture {
    index: usize,
    held: HeldScene,
    size: (u32, u32),
    rect: Rect,
    place: Xf,
    renderer: Renderer,
}

impl Picture {
    fn find(list: &DisplayList, renderer: Renderer) -> Option<(Self, usize)> {
        let canvas = Edges { left: 0.0, top: 0.0, right: list.size().width, bottom: list.size().height };
        let mut found: Vec<(f32, Self)> = Vec::new();
        placed(list, |index, item, pose| {
            if let DisplayItem::Image(image) = item
                && image.key.starts_with(RESOLVED)
                && let Some(pixels) = &image.pixels
                && let Some(held) = HeldScene::behind(pixels)
            {
                let area = pose.xf.edges(image.rect).intersect(canvas).area();
                let size = (pixels.width, pixels.height);
                found.push((area, Self { index, held, size, rect: image.rect, place: pose.xf, renderer }));
            }
        });
        let count = found.len();
        found.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, picture)| (picture, count))
    }

    fn pixels(&self) -> usize {
        self.size.0 as usize * self.size.1 as usize
    }

    fn draw(&self, root: &Value) -> Result<Vec<u8>, Error> {
        self.held.render(&root.to_string(), self.size, self.renderer).map_err(Error::invalid)
    }

    fn replaced(&self, list: &DisplayList, rgba: Vec<u8>) -> DisplayList {
        let mut list = list.clone();
        if let Some(DisplayItem::Image(image)) = list.items_mut().get_mut(self.index) {
            image.key = Arc::from(format!("{RESOLVED}lights-{}", blake3::hash(&rgba).to_hex()));
            image.pixels = Some(Arc::new(Pixels {
                width: self.size.0,
                height: self.size.1,
                rgba: rgba.into(),
                premultiplied: false,
            }));
        }
        list
    }

    fn area(&self, name: &str, root: &Value, regions: &[(String, Crop)], unit: f32) -> Result<Vec<f32>, Error> {
        let area = if let Some((_, region)) = regions.iter().find(|(known, _)| known == name) {
            self.region(*region, unit)
        } else if name == WHOLE_PICTURE {
            vec![1.0; self.pixels()]
        } else {
            self.matte(name, root)?
        };
        if area.iter().all(|&weight| weight == 0.0) {
            return Err(Error::invalid(format!("nothing of \"{name}\" is in the 3D picture of this frame")));
        }
        Ok(area)
    }

    fn region(&self, region: Crop, unit: f32) -> Vec<f32> {
        let mut area = vec![0.0; self.pixels()];
        let Some(inverse) = self.place.inverse() else { return area };
        let points = |value: u32| value as f32 / unit;
        let inside =
            inverse.edges(Rect::new(points(region.x), points(region.y), points(region.width), points(region.height)));
        let (width, height) = self.size;
        let span = |from: f32, to: f32, origin: f32, length: f32, pixels: u32| {
            let pixel = |value: f32| ((value - origin) / length * pixels as f32).round().clamp(0.0, pixels as f32);
            pixel(from) as usize..pixel(to) as usize
        };
        let columns = span(inside.left, inside.right, self.rect.x, self.rect.width, width);
        for row in span(inside.top, inside.bottom, self.rect.y, self.rect.height, height) {
            area[row * width as usize..][columns.clone()].fill(1.0);
        }
        area
    }

    fn matte(&self, name: &str, root: &Value) -> Result<Vec<f32>, Error> {
        let mut root = without_effects(root);
        root["quality"] = Value::Null;
        let mut known = BTreeSet::new();
        let mut found = false;
        for object in root["objects"].as_array_mut().into_iter().flatten() {
            let names = names_of(object);
            let wanted = names.iter().any(|known| known == name);
            known.extend(names);
            found |= wanted;
            if let Some(fields) = object.as_object_mut() {
                fields.remove("objectId");
                if wanted {
                    fields.insert("objectId".to_owned(), json!(1));
                }
            }
        }
        if !found {
            let known = if known.is_empty() {
                "no object has a name".to_owned()
            } else {
                format!("the objects are named {}", known.into_iter().collect::<Vec<_>>().join(", "))
            };
            return Err(Error::invalid(format!(
                "there is no \"{name}\" to light: {known}. Give the object a lightGroup, or draw a box with \
                 --region {name}=x,y,w,h"
            )));
        }
        root["output"] = json!({ "kind": "matte", "ids": [1] });
        let rgba = self.draw(&root)?;
        Ok(rgba.as_chunks::<4>().0.iter().map(|pixel| f32::from(pixel[3]) / 255.0).collect())
    }

    fn layer(&self, root: &Value) -> Result<Layer, Error> {
        let exposure = root["exposure"].as_f64().unwrap_or(1.0);
        let levels: Vec<f32> = (0..=u8::MAX).map(|value| srgb_to_linear(f32::from(value) / 255.0)).collect();
        let mut root = root.clone();
        let mut layer = Layer { rgb: vec![[0.0; 3]; self.pixels()], alpha: vec![0.0; self.pixels()] };
        let mut open = vec![[true; 3]; self.pixels()];
        for gain in GAINS {
            root["exposure"] = json!(exposure * f64::from(gain));
            let rgba = self.draw(&root)?;
            let mut left = 0;
            for (index, pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
                layer.alpha[index] = f32::from(pixel[3]) / 255.0;
                for ((level, open), &value) in layer.rgb[index].iter_mut().zip(&mut open[index]).zip(pixel) {
                    if *open {
                        *level = levels[usize::from(value)] / gain;
                        *open = value >= CLIPPED;
                        left += usize::from(*open);
                    }
                }
            }
            if left * CLIPPED_SHARE <= self.pixels() {
                break;
            }
        }
        Ok(layer)
    }
}

struct Layer {
    rgb: Vec<[f32; 3]>,
    alpha: Vec<f32>,
}

impl Layer {
    fn above(mut self, base: &Self) -> Self {
        for (lit, base) in self.rgb.iter_mut().zip(&base.rgb) {
            *lit = [lit[0] - base[0], lit[1] - base[1], lit[2] - base[2]];
        }
        self
    }

    fn picture(&self, tone: ToneMapping) -> Vec<u8> {
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let pixels = self.rgb.iter().zip(&self.alpha);
        pixels
            .flat_map(|(rgb, &alpha)| {
                let [red, green, blue] = map_tone(tone, rgb.map(|value| value.max(0.0))).map(linear_to_srgb);
                [byte(red), byte(green), byte(blue), byte(alpha)]
            })
            .collect()
    }
}

struct Sample {
    weight: f32,
    alpha: f32,
    base: [f32; 3],
    behind: [f32; 4],
}

struct Mixer {
    tone: ToneMapping,
    samples: Vec<Sample>,
    lights: Vec<Vec<[f32; 3]>>,
    ends: Vec<usize>,
}

impl Mixer {
    fn new(
        picture: &Picture,
        root: &Value,
        strengths: &[f64],
        areas: &[Vec<f32>],
        keep: bool,
    ) -> Result<(Self, Vec<Vec<u8>>), Error> {
        let tone = tone_of(root);
        let mut spots: Vec<(usize, f32)> = Vec::new();
        let mut ends = Vec::with_capacity(areas.len());
        for area in areas {
            let inside: Vec<(usize, f32)> =
                area.iter().copied().enumerate().filter(|&(_, weight)| weight > 0.0).collect();
            spots.extend(inside.iter().step_by(inside.len().div_ceil(MAX_SAMPLES).max(1)));
            ends.push(spots.len());
        }
        let base = picture.layer(&lit_by(root, None))?;
        let behind = backdrop(picture, root)?;
        let samples = spots
            .iter()
            .map(|&(pixel, weight)| Sample {
                weight,
                alpha: base.alpha[pixel],
                base: base.rgb[pixel],
                behind: behind[pixel],
            })
            .collect();
        let mut lights = Vec::with_capacity(strengths.len());
        let mut alone = Vec::new();
        for (index, &strength) in strengths.iter().enumerate() {
            if strength == 0.0 {
                lights.push(vec![[0.0; 3]; spots.len()]);
                if keep {
                    alone.push(vec![0; picture.pixels() * 4]);
                }
                continue;
            }
            let layer = picture.layer(&lit_by(root, Some(index)))?.above(&base);
            lights.push(spots.iter().map(|&(pixel, _)| layer.rgb[pixel]).collect());
            if keep {
                alone.push(layer.picture(tone));
            }
        }
        Ok((Self { tone, samples, lights, ends }, alone))
    }

    fn read(&self, logs: &[f32]) -> Vec<f32> {
        let gains: Vec<f32> = logs.iter().map(|log| log.exp()).collect();
        let mut start = 0;
        self.ends
            .iter()
            .map(|&end| {
                let (mut sum, mut total) = (0.0, 0.0);
                for (index, sample) in self.samples.iter().enumerate().take(end).skip(start) {
                    let mut light = sample.base;
                    for (own, gain) in self.lights.iter().zip(&gains) {
                        for (channel, own) in light.iter_mut().zip(own[index]) {
                            *channel += own * gain;
                        }
                    }
                    let (rgb, alpha) = composited(self.tone, light, sample.alpha, sample.behind);
                    sum += sample.weight * alpha * luma(rgb.map(|value| linear_to_srgb(value.clamp(0.0, 1.0))));
                    total += sample.weight * alpha;
                }
                start = end;
                if total > 0.0 { sum / total } else { 0.0 }
            })
            .collect()
    }
}

fn tone_of(root: &Value) -> ToneMapping {
    match root["toneMapping"].as_str() {
        Some("neutral") => ToneMapping::Neutral,
        Some("agx") => ToneMapping::AgX,
        Some("reinhard") => ToneMapping::Reinhard,
        Some("cineon") => ToneMapping::Cineon,
        Some("linear") => ToneMapping::Linear,
        _ => ToneMapping::Aces,
    }
}

fn backdrop(picture: &Picture, root: &Value) -> Result<Vec<[f32; 4]>, Error> {
    if root["background"].is_null() {
        return Ok(vec![[0.0; 4]; picture.pixels()]);
    }
    let mut empty = without_effects(root);
    empty["objects"] = json!([]);
    empty["lights"] = json!([]);
    let rgba = picture.draw(&empty)?;
    let level = |value: u8| f32::from(value) / 255.0;
    Ok(rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[red, green, blue, alpha]| {
            let covered = level(alpha);
            let [red, green, blue] = [red, green, blue].map(|value| srgb_to_linear(level(value)) * covered);
            [red, green, blue, covered]
        })
        .collect())
}

fn composited(tone: ToneMapping, light: [f32; 3], alpha: f32, behind: [f32; 4]) -> ([f32; 3], f32) {
    let shown = map_tone(tone, light.map(|value| value.max(0.0)));
    let covered = alpha + behind[3] * (1.0 - alpha);
    if covered <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    let over = |channel: usize| (shown[channel] * alpha + behind[channel] * (1.0 - alpha)) / covered;
    ([over(0), over(1), over(2)], covered)
}

fn luma([red, green, blue]: [f32; 3]) -> f32 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

fn drawn_brightness(rgba: &[u8], area: &[f32]) -> f32 {
    let (mut sum, mut total) = (0.0_f64, 0.0_f64);
    for (&[red, green, blue, alpha], &weight) in rgba.as_chunks::<4>().0.iter().zip(area) {
        let weight = f64::from(weight) * f64::from(alpha) / 255.0;
        sum += weight * f64::from(luma([red, green, blue].map(|value| f32::from(value) / 255.0)));
        total += weight;
    }
    if total > 0.0 { (sum / total) as f32 } else { 0.0 }
}

fn solve(wanted: &[f32], start: Vec<f32>, read: impl Fn(&[f32]) -> Vec<f32>) -> Vec<f32> {
    let misses = |logs: &[f32]| -> Vec<f32> { read(logs).iter().zip(wanted).map(|(got, want)| want - got).collect() };
    let size = |miss: &[f32]| miss.iter().fold(0.0_f32, |most, miss| most.max(miss.abs()));
    let mut logs = start;
    let mut miss = misses(&logs);
    let mut reach = MAX_STEP;
    for _ in 0..SOLVER_STEPS {
        if size(&miss) <= SOLVED || reach < 1e-3 {
            break;
        }
        let slopes: Vec<Vec<f32>> = (0..logs.len())
            .map(|light| {
                let mut nudged = logs.clone();
                nudged[light] += SLOPE_STEP;
                misses(&nudged).iter().zip(&miss).map(|(nudged, miss)| (miss - nudged) / SLOPE_STEP).collect()
            })
            .collect();
        let pull = least_change(&slopes, &miss);
        let next: Vec<f32> = logs
            .iter()
            .zip(&slopes)
            .map(|(log, slopes)| {
                let step: f32 = slopes.iter().zip(&pull).map(|(slope, pull)| slope * pull).sum();
                (log + step.clamp(-reach, reach)).clamp(-MAX_LOG, MAX_LOG)
            })
            .collect();
        let after = misses(&next);
        if size(&after) < size(&miss) {
            (logs, miss) = (next, after);
        } else {
            reach *= 0.5;
        }
    }
    logs
}

fn least_change(slopes: &[Vec<f32>], miss: &[f32]) -> Vec<f32> {
    let count = miss.len();
    let mut rows: Vec<Vec<f64>> = (0..count)
        .map(|row| {
            let product =
                |column: usize| -> f64 { slopes.iter().map(|light| f64::from(light[row] * light[column])).sum() };
            (0..count).map(product).chain([f64::from(miss[row])]).collect()
        })
        .collect();
    let strongest = (0..count).map(|row| rows[row][row]).fold(0.0, f64::max);
    for (index, row) in rows.iter_mut().enumerate() {
        row[index] += strongest * 1e-4 + 1e-9;
    }
    for pivot in 0..count {
        let own = rows[pivot].clone();
        for (_, row) in rows.iter_mut().enumerate().filter(|(index, _)| *index != pivot) {
            let share = row[pivot] / own[pivot];
            for (value, own) in row.iter_mut().zip(&own) {
                *value -= share * own;
            }
        }
    }
    rows.iter().enumerate().map(|(index, row)| (row[count] / row[index]) as f32).collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn write_scene(dir: &Path, name: &str, ball: f64, floor: f64) -> PathBuf {
        let entry = dir.join(name);
        std::fs::write(
            &entry,
            format!(
                r##"import {{ mount }} from "nsh";
import {{ Composition, Light, Mesh, Scene3D }} from "supermotion";

function Scene() {{
  return (
    <Scene3D width={{160}} height={{90}} camera={{{{ position: [0, 2, 6], target: [0, 0, 0] }}}} environment="none" background="#101820">
      <Light type="ambient" intensity={{0.05}} />
      <Light type="directional" position={{[2, 4, 5]}} intensity={{{ball}}} only="ball" />
      <Light type="directional" position={{[-3, 6, 2]}} intensity={{{floor}}} except="ball" color="#ffd9a0" />
      <Mesh geometry="sphere" args={{[1]}} lightGroup="ball" material={{{{ color: "#d0d0d0", roughness: 0.8 }}}} />
      <Mesh geometry="box" args={{[8, 0.2, 8]}} position={{[0, -1.1, 0]}} lightGroup="floor" material={{{{ color: "#b0b0b0", roughness: 0.9 }}}} />
    </Scene3D>
  );
}}

mount(() => <Composition id="scene" width={{160}} height={{90}} fps={{10}} durationInFrames={{4}} component={{Scene}} />);
"##
            ),
        )
        .expect("writes the entry");
        entry
    }

    fn job(entry: &Path, targets: &[(&str, f32)]) -> LightsJob {
        let mut source = Source::new(entry);
        source.scale = 1.0;
        source.renderer = Renderer::Cpu;
        LightsJob {
            source,
            at: "2".parse().expect("a time"),
            targets: targets.iter().map(|&(name, level)| (name.to_owned(), level)).collect(),
            regions: vec![("corner".to_owned(), Crop::new(0, 70, 60, 20))],
            output: None,
        }
    }

    #[test]
    fn the_lights_one_by_one_add_up_to_the_full_render() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = write_scene(dir.path(), "sum.tsx", 1.4, 0.8);
        let mut session = Session::open(&job(&entry, &[]).source).expect("a session");
        let list = session.display_list(0).expect("a list");
        let (picture, scenes) = Picture::find(&list, Renderer::Cpu).expect("a scene");
        assert_eq!(scenes, 1);
        let root: Value = serde_json::from_str(picture.held.json()).expect("JSON");
        let mut sum = picture.layer(&lit_by(&root, None)).expect("the base");
        let base = picture.layer(&lit_by(&root, None)).expect("the base again");
        for index in 0..strengths(&root).len() {
            let light = picture.layer(&lit_by(&root, Some(index))).expect("a light").above(&base);
            for (sum, light) in sum.rgb.iter_mut().zip(&light.rgb) {
                *sum = [sum[0] + light[0], sum[1] + light[1], sum[2] + light[2]];
            }
        }
        let mut full = without_effects(&root);
        full["background"] = Value::Null;
        let full = picture.draw(&full).expect("the full render");
        let added = sum.picture(tone_of(&root));
        let squares: f64 = full.iter().zip(&added).map(|(&a, &b)| f64::from(a.abs_diff(b)).powi(2)).sum();
        let ratio = 10.0 * (255.0_f64.powi(2) * full.len() as f64 / squares.max(1.0)).log10();
        assert!(ratio >= 48.0, "{ratio:.1} dB");
        assert!(full.iter().any(|&value| value > 60 && value < 255), "the lights reach the picture");
    }

    #[test]
    fn the_printed_strengths_give_the_asked_brightness_when_they_are_pasted() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let targets = [("ball", 0.45), ("corner", 0.3)];
        let first = run(&job(&write_scene(dir.path(), "first.tsx", 0.3, 2.0), &targets)).expect("mixes");
        assert_eq!((first.frame, first.lights.len()), (2, 3));
        assert!(first.targets.iter().all(MixedTarget::reached), "{:?}", first.targets);
        assert!(
            first.targets.iter().any(|target| off_by(target.asked, target.before) > REACHED),
            "{:?}",
            first.targets
        );
        let pasted = std::fs::read_to_string(dir.path().join("first.tsx"))
            .expect("the entry")
            .replace("intensity={0.05}", &format!("intensity={{{}}}", first.lights[0].intensity))
            .replace("intensity={0.3}", &format!("intensity={{{}}}", first.lights[1].intensity))
            .replace("intensity={2}", &format!("intensity={{{}}}", first.lights[2].intensity));
        let entry = dir.path().join("pasted.tsx");
        std::fs::write(&entry, pasted).expect("writes the entry");
        let mut second = job(&entry, &targets);
        second.output = Some(dir.path().join("sheet.png"));
        for target in run(&second).expect("mixes again").targets {
            assert!(off_by(target.asked, target.before) <= REACHED, "{target:?}");
        }
        assert!(dir.path().join("sheet.png").is_file());
    }

    #[test]
    fn lights_are_measured_without_denoise() {
        let measured = without_effects(&json!({ "quality": { "mode": "path", "samples": 8 } }));
        assert_eq!(measured["quality"], json!({ "mode": "path", "samples": 8, "denoise": false }));
        assert!(without_effects(&json!({ "quality": null }))["quality"].is_null());
    }

    #[test]
    fn an_unknown_name_lists_the_names_the_scene_has() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = write_scene(dir.path(), "names.tsx", 1.0, 1.0);
        let error = run(&job(&entry, &[("hat", 0.4)])).expect_err("no hat").to_string();
        assert!(error.contains("ball, floor") && error.contains("--region hat=x,y,w,h"), "{error}");
    }

    #[test]
    fn a_name_comes_from_a_group_a_watch_or_an_object_id() {
        let named = |object: Value| names_of(&object);
        assert_eq!(named(json!({ "lightGroup": ["cast", "kai"], "objectId": 7 })), ["cast", "kai", "7"]);
        assert_eq!(
            named(json!({ "watch": [{ "name": "mayor", "size": 0.02 }, { "name": "crowd" }] })),
            ["mayor", "crowd"]
        );
        assert!(named(json!({ "kind": "mesh" })).is_empty());
    }

    #[test]
    fn the_solver_meets_two_targets_and_stops_at_one_it_cannot_meet() {
        let read = |logs: &[f32]| {
            let [key, fill] = [logs[0].exp(), logs[1].exp()];
            vec![1.0 - (-(key + 0.1 * fill)).exp(), 1.0 - (-(0.2 * key + fill)).exp()]
        };
        let met = read(&solve(&[0.6, 0.3], vec![0.0, 0.0], read));
        assert!((met[0] - 0.6).abs() < 1e-3 && (met[1] - 0.3).abs() < 1e-3, "{met:?}");
        let capped = |logs: &[f32]| vec![0.5 * read(logs)[0]];
        let logs = solve(&[0.9], vec![0.0, 0.0], capped);
        assert!(capped(&logs)[0] > 0.45 && logs.iter().all(|log| log.abs() <= MAX_LOG), "{logs:?}");
    }
}
