use std::collections::BTreeSet;

use glam::Vec3;
use nsh_media::Frame;
use nsh_scene::display::{DisplayList, Size};
use serde_json::{Deserializer, Value, json};

use crate::{
    Crop, Error, FrameRange,
    review::{Finding, Severity, Xf},
    three::{SeenScene, ThreeScenes},
    watch_scene::{ReadError, Sight, Thing, WATCH_FIELD, WatchScene, picture_size, point},
};

const W_HIDDEN: &str = "MOTION_W020";
const W_CUT: &str = "MOTION_W021";
const W_TINY: &str = "MOTION_W022";
const W_DIM: &str = "MOTION_W023";
const W_DARK_SCENE: &str = "MOTION_W024";
const W_EYE_JUMP: &str = "MOTION_W025";

const EVERY: u32 = 10;
const SHORT_SIDE: u32 = 180;
const DARK_LEVEL: f64 = 0.12;
const DARK_FRAMES: u32 = 30;
const LIT_SHARE: f64 = 0.001;
const JUMP_SHARE: f64 = 0.5;
const CUT_DEGREES: f32 = 15.0;
const CUT_TRAVEL: f32 = 0.25;
const RING_SHARE: f64 = 0.25;
const RING_PIXELS: usize = 4;

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WatchedThing {
    pub name: String,
    pub node: Option<String>,
    pub frames: Vec<WatchedFrame>,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WatchedFrame {
    pub frame: u32,
    pub center: Option<[f64; 2]>,
    pub bounds: Option<[f64; 4]>,
    pub visible: Option<f64>,
    pub inside: f64,
    pub size: f64,
    pub light: Option<f64>,
}

#[derive(Clone, Debug)]
struct Sample {
    thing: Thing,
    seen: WatchedFrame,
    edge: Option<&'static str>,
    hider: Option<String>,
    around: Option<f64>,
}

struct Moment {
    frame: u32,
    samples: Vec<Sample>,
    dark: BTreeSet<String>,
}

struct Prior {
    frame: u32,
    scenes: Vec<SeenScene>,
}

pub(crate) struct SceneWatch {
    due: u32,
    last: u32,
    starts: BTreeSet<u32>,
    prior: Option<Prior>,
    moments: Vec<Moment>,
    jumps: Vec<Finding>,
    notes: BTreeSet<String>,
}

pub(crate) struct Watched {
    pub(crate) findings: Vec<Finding>,
    pub(crate) things: Vec<WatchedThing>,
    pub(crate) notes: BTreeSet<String>,
}

#[derive(Clone, Copy)]
struct Canvas<'a> {
    image: &'a Frame,
    size: Size,
    unit: f64,
}

impl SceneWatch {
    pub(crate) fn new(first: u32, last: u32) -> Self {
        Self {
            due: first,
            last,
            starts: BTreeSet::new(),
            prior: None,
            moments: Vec::new(),
            jumps: Vec::new(),
            notes: BTreeSet::new(),
        }
    }

    pub(crate) fn see(
        &mut self,
        frame: u32,
        list: &DisplayList,
        images: (&Frame, Option<&Frame>),
        meta_width: f32,
        three: &ThreeScenes,
    ) -> Result<(), Error> {
        let scenes = three.seen(list);
        let (image, before) = images;
        let canvas = Canvas { image, size: list.size(), unit: f64::from(meta_width) / f64::from(list.size().width) };
        let prior = self.prior.take().filter(|prior| prior.frame + 1 == frame && is_cut(&prior.scenes, &scenes));
        let cut = prior.is_some();
        if let (Some(prior), Some(before)) = (prior, before)
            && self.moments.last().is_none_or(|moment| moment.frame != prior.frame)
        {
            self.measure(prior.frame, &prior.scenes, Canvas { image: before, ..canvas }, three)?;
        }
        if cut || frame >= self.due || frame == self.last || self.starts.contains(&frame) {
            self.measure(frame, &scenes, canvas, three)?;
            self.due = self.due.max(frame + EVERY);
        }
        if cut {
            self.jumps.extend(self.jump(f64::from(meta_width)));
        }
        self.prior = Some(Prior { frame, scenes });
        Ok(())
    }

    fn measure(
        &mut self,
        frame: u32,
        scenes: &[SeenScene],
        canvas: Canvas<'_>,
        three: &ThreeScenes,
    ) -> Result<(), Error> {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let mut moment = Moment { frame, samples: Vec::new(), dark: BTreeSet::new() };
        for seen in scenes.iter().filter(|seen| seen.json.contains(WATCH_FIELD)) {
            let size = picture_size((seen.rect.width, seen.rect.height), SHORT_SIDE);
            let looked = WatchScene::read(&seen.json, &[], size, three.assets()).and_then(|scene| {
                let Some(mut scene) = scene else { return Ok(None) };
                let sights = scene.look(scene.camera, threads).map_err(ReadError::Picture)?;
                Ok(Some((scene, sights)))
            });
            let (scene, sights) = match looked {
                Ok(Some(looked)) => looked,
                Ok(None) => continue,
                Err(ReadError::Watch(message)) => return Err(Error::invalid(message)),
                Err(ReadError::Picture(message)) => {
                    self.notes.insert(format!("the watch checks skipped a scene: {message}"));
                    continue;
                }
            };
            let place = Place { canvas, seen, size: scene.size };
            if place.is_dark() {
                moment.dark.insert(seen.id.clone());
            }
            for (thing, sight) in scene.things.into_iter().zip(sights) {
                self.starts.extend(thing.frames.iter().map(|&(first, _)| first));
                let Some(sight) = sight else { continue };
                if thing.counts_at(frame) {
                    moment.samples.push(place.sample(frame, thing, sight));
                }
            }
        }
        self.moments.push(moment);
        Ok(())
    }

    fn jump(&self, width: f64) -> Option<Finding> {
        let [.., before, after] = self.moments.as_slice() else { return None };
        let ((_, from), (name, to)) = (before.eye()?, after.eye()?);
        let share = (to[0] - from[0]).hypot(to[1] - from[1]) / width;
        let frame = after.frame;
        (share > JUMP_SHARE).then(|| {
            Finding::new(
                W_EYE_JUMP,
                Severity::Warning,
                Some(FrameRange { start: frame, end: frame }),
                format!("across the cut at frame {frame} the subject jumps {} of the picture width", percent(share)),
            )
            .with_node(name)
            .with_fix("frame both shots so the subject stays near the same place across the cut".to_owned())
        })
    }

    pub(crate) fn finish(mut self) -> Watched {
        let mut findings = std::mem::take(&mut self.jumps);
        findings.extend(self.dark_scenes());
        let mut names: Vec<&str> = Vec::new();
        for sample in self.moments.iter().flat_map(|moment| &moment.samples) {
            if !names.contains(&sample.thing.name.as_str()) {
                names.push(&sample.thing.name);
            }
        }
        let mut things = Vec::with_capacity(names.len());
        for name in names {
            let track: Vec<Option<&Sample>> = self.moments.iter().map(|moment| moment.largest(name)).collect();
            for rule in RULES {
                findings.extend(rule.findings(&track));
            }
            let node = track.iter().flatten().next().and_then(|sample| sample.thing.node.clone());
            let frames = track.iter().flatten().map(|sample| sample.seen.clone()).collect();
            things.push(WatchedThing { name: name.to_owned(), node, frames });
        }
        Watched { findings, things, notes: self.notes }
    }

    fn dark_scenes(&self) -> Vec<Finding> {
        let ids: BTreeSet<&String> = self.moments.iter().flat_map(|moment| &moment.dark).collect();
        let mut findings = Vec::new();
        for id in ids {
            for run in self.moments.chunk_by(|a, b| a.dark.contains(id) == b.dark.contains(id)) {
                let (start, end) = (run[0].frame, run[run.len() - 1].frame);
                let frames = end - start + 1;
                if !run[0].dark.contains(id) || frames < DARK_FRAMES {
                    continue;
                }
                let level = percent(DARK_LEVEL);
                findings.push(
                    Finding::new(
                        W_DARK_SCENE,
                        Severity::Warning,
                        Some(FrameRange { start, end }),
                        format!("nothing in this scene is brighter than {level} for {frames} frames"),
                    )
                    .with_fix("add a light, or raise a light's intensity or the scene's exposure".to_owned()),
                );
            }
        }
        findings
    }
}

impl Moment {
    fn largest(&self, name: &str) -> Option<&Sample> {
        let named = self.samples.iter().filter(|sample| sample.thing.name == name);
        named.max_by(|a, b| a.seen.size.total_cmp(&b.seen.size))
    }

    fn eye(&self) -> Option<(&str, [f64; 2])> {
        let sample = self.samples.iter().max_by(|a, b| a.seen.size.total_cmp(&b.seen.size))?;
        Some((&sample.thing.name, sample.seen.center?))
    }
}

struct Rule {
    code: &'static str,
    badness: fn(&Sample) -> Option<f64>,
    message: fn(&Sample, &str) -> String,
    fix: &'static str,
}

const RULES: [Rule; 4] = [
    Rule {
        code: W_HIDDEN,
        badness: |sample| {
            sample.seen.visible.filter(|&share| share < sample.thing.limits.visible).map(|share| 1.0 - share)
        },
        message: |sample, at| {
            let hidden = percent(1.0 - sample.seen.visible.unwrap_or(1.0));
            let by = sample.hider.as_ref().map_or_else(String::new, |hider| format!(", by `{hider}`"));
            format!("{} is {hidden} hidden at {at}{by}", sample.subject())
        },
        fix: "move the camera or what is in front of it; `supermotion frame` searches for a camera",
    },
    Rule {
        code: W_CUT,
        badness: |sample| (sample.seen.inside < sample.thing.limits.inside).then_some(1.0 - sample.seen.inside),
        message: |sample, at| {
            let outside = percent(1.0 - sample.seen.inside);
            match sample.edge {
                Some(edge) if sample.seen.inside > 0.0 => {
                    format!("{} is cut by the {edge} edge at {at}, {outside} is outside", sample.subject())
                }
                _ => format!("{} is outside the picture at {at}", sample.subject()),
            }
        },
        fix: "turn the camera to it or move back; `supermotion frame` searches for a camera",
    },
    Rule {
        code: W_TINY,
        badness: |sample| {
            let (size, least) = (sample.seen.size, sample.thing.limits.size);
            (size < least && sample.seen.inside > 0.0).then_some(least - size)
        },
        message: |sample, at| {
            let (size, least) = (percent(sample.seen.size), percent(sample.thing.limits.size));
            format!("{} fills {size} of the picture at {at}, the least asked for is {least}", sample.subject())
        },
        fix: "move the camera closer, use a longer lens or scale it up",
    },
    Rule {
        code: W_DIM,
        badness: |sample| {
            let least = sample.thing.limits.light;
            sample.seen.light.filter(|&light| light < least).map(|light| least - light)
        },
        message: |sample, at| {
            let light = percent(sample.seen.light.unwrap_or(0.0));
            let around =
                sample.around.map_or_else(String::new, |around| format!(", its surroundings at {}", percent(around)));
            format!("{} is at {light} brightness at {at}{around}", sample.subject())
        },
        fix: "light it: add a light on its camera side, or raise a light's intensity",
    },
];

impl Rule {
    fn findings(&self, track: &[Option<&Sample>]) -> Vec<Finding> {
        let judged: Vec<Option<(&Sample, f64)>> =
            track.iter().map(|sample| sample.and_then(|sample| Some((sample, (self.badness)(sample)?)))).collect();
        judged
            .chunk_by(|a, b| a.is_some() == b.is_some())
            .filter_map(|run| {
                let failed: Vec<(&Sample, f64)> = run.iter().copied().flatten().collect();
                let (start, end) = (failed.first()?.0.seen.frame, failed.last()?.0.seen.frame);
                let (worst, _) = failed.into_iter().rev().max_by(|a, b| a.1.total_cmp(&b.1))?;
                let at = if start == end { format!("frame {start}") } else { format!("frames {start} to {end}") };
                let mut finding = Finding::new(
                    self.code,
                    Severity::Warning,
                    Some(FrameRange { start, end }),
                    (self.message)(worst, &at),
                )
                .with_node(&worst.thing.name)
                .with_fix(self.fix.to_owned());
                finding.region = worst.seen.bounds.map(|[x, y, width, height]| {
                    let whole = |value: f64| value.round().max(0.0) as u32;
                    Crop::new(whole(x), whole(y), whole(width).max(1), whole(height).max(1))
                });
                Some(finding)
            })
            .collect()
    }
}

impl Sample {
    fn subject(&self) -> String {
        match &self.thing.node {
            Some(node) => format!("the {node} of `{}`", self.thing.name),
            None => format!("`{}`", self.thing.name),
        }
    }
}

struct Place<'a> {
    canvas: Canvas<'a>,
    seen: &'a SeenScene,
    size: (u32, u32),
}

impl Place<'_> {
    fn on_canvas(&self, x: f64, y: f64) -> [f64; 2] {
        let SeenScene { rect, xf: Xf { a, b, c, d, e, f }, .. } = *self.seen;
        let (x, y) = (f64::from(rect.x) + x * f64::from(rect.width), f64::from(rect.y) + y * f64::from(rect.height));
        [f64::from(a) * x + f64::from(c) * y + f64::from(e), f64::from(b) * x + f64::from(d) * y + f64::from(f)]
    }

    fn in_composition(&self, x: f64, y: f64) -> [f64; 2] {
        self.on_canvas(x, y).map(|side| side * self.canvas.unit)
    }

    fn picture_share(&self) -> f64 {
        let (Size { width, height }, Xf { a, b, c, d, .. }) = (self.canvas.size, self.seen.xf);
        let scale = f64::from((a * d - b * c).abs());
        let rect = f64::from(self.seen.rect.width) * f64::from(self.seen.rect.height);
        scale * rect / (f64::from(width) * f64::from(height))
    }

    fn brightness(&self, pixel: usize) -> Option<f64> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let across = ((pixel % width) as f64 + 0.5) / width as f64;
        let down = ((pixel / width) as f64 + 0.5) / height as f64;
        let [x, y] = self.on_canvas(across, down);
        let size = self.canvas.image.size();
        let x = x * f64::from(size.width) / f64::from(self.canvas.size.width);
        let y = y * f64::from(size.height) / f64::from(self.canvas.size.height);
        if x < 0.0 || y < 0.0 || x >= f64::from(size.width) || y >= f64::from(size.height) {
            return None;
        }
        let at = (y as usize * size.width as usize + x as usize) * 4;
        let [red, green, blue, alpha] = *self.canvas.image.data().get(at..at + 4)?.first_chunk::<4>()?;
        let luma = 0.2126 * f64::from(red) + 0.7152 * f64::from(green) + 0.0722 * f64::from(blue);
        Some(luma * f64::from(alpha) / (255.0 * 255.0))
    }

    fn average(&self, pixels: impl Iterator<Item = usize>) -> Option<f64> {
        let (mut total, mut count) = (0.0, 0u32);
        for brightness in pixels.filter_map(|pixel| self.brightness(pixel)) {
            total += brightness;
            count += 1;
        }
        (count > 0).then(|| total / f64::from(count))
    }

    fn is_dark(&self) -> bool {
        let pixels = self.size.0 as usize * self.size.1 as usize;
        let seen = (0..pixels).filter_map(|pixel| self.brightness(pixel));
        let (total, lit) =
            seen.fold((0usize, 0usize), |(total, lit), light| (total + 1, lit + usize::from(light > DARK_LEVEL)));
        total > 0 && (lit as f64) < LIT_SHARE * total as f64
    }

    fn around(&self, sight: &Sight) -> Option<f64> {
        let (width, height) = (self.size.0 as usize, self.size.1 as usize);
        let [left, top, right, bottom] = sight.bounds?;
        let grown = |low: f64, high: f64, side: usize| {
            let (low, high) = (low * side as f64, high * side as f64);
            let ring = (high - low) * RING_SHARE + RING_PIXELS as f64;
            ((low - ring).max(0.0) as usize, ((high + ring).ceil() as usize).min(side))
        };
        let ((x0, x1), (y0, y1)) = (grown(left, right, width), grown(top, bottom, height));
        let ring = (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * width + x));
        self.average(ring.filter(|pixel| sight.pixels.binary_search(pixel).is_err()))
    }

    fn sample(&self, frame: u32, thing: Thing, sight: Sight) -> Sample {
        let light = self.average(sight.pixels.iter().copied());
        let around = self.around(&sight);
        let bounds = sight.bounds.map(|[left, top, right, bottom]| {
            let corners =
                [(left, top), (right, top), (left, bottom), (right, bottom)].map(|(x, y)| self.in_composition(x, y));
            let side = |axis: usize| corners.map(|corner| corner[axis]);
            let low = |axis: usize| side(axis).into_iter().fold(f64::INFINITY, f64::min);
            let high = |axis: usize| side(axis).into_iter().fold(f64::NEG_INFINITY, f64::max);
            [low(0), low(1), high(0) - low(0), high(1) - low(1)]
        });
        let seen = WatchedFrame {
            frame,
            center: bounds.map(|[x, y, width, height]| [x + width * 0.5, y + height * 0.5]),
            bounds,
            visible: sight.visible,
            inside: sight.inside,
            size: sight.size * self.picture_share(),
            light,
        };
        Sample { thing, seen, edge: sight.edge, hider: sight.hider, around }
    }
}

struct Eye {
    position: Vec3,
    target: Vec3,
}

fn eye_of(scene: &str) -> Option<Eye> {
    let camera = scene.strip_prefix("{\"camera\":")?;
    let camera: Value = Deserializer::from_str(camera).into_iter().next()?.ok()?;
    Some(Eye { position: point(camera.get("position")?)?, target: point(camera.get("target")?)? })
}

fn is_cut(before: &[SeenScene], after: &[SeenScene]) -> bool {
    if before.is_empty() || after.is_empty() {
        return false;
    }
    let mut shared = false;
    for old in before {
        let Some(new) = after.iter().find(|new| new.id == old.id) else { continue };
        shared = true;
        if old.json != new.json
            && let (Some(from), Some(to)) = (eye_of(&old.json), eye_of(&new.json))
        {
            let (ahead, then) = (from.target - from.position, to.target - to.position);
            if ahead.angle_between(then).to_degrees() > CUT_DEGREES
                || from.position.distance(to.position) > ahead.length() * CUT_TRAVEL
            {
                return true;
            }
        }
    }
    !shared
}

fn percent(share: f64) -> String {
    let value = share * 100.0;
    let tenths = (value * 10.0).round() / 10.0;
    if value < 10.0 && tenths.fract() != 0.0 { format!("{tenths:.1}%") } else { format!("{value:.0}%") }
}

pub(crate) fn things_json(things: &[WatchedThing]) -> Value {
    let places = |value: f64, digits: i32| {
        let scale = 10f64.powi(digits);
        (value * scale).round() / scale
    };
    things
        .iter()
        .map(|thing| {
            let frames: Vec<Value> = thing
                .frames
                .iter()
                .map(|seen| {
                    json!({
                        "frame": seen.frame,
                        "center": seen.center.map(|center| center.map(|side| places(side, 1))),
                        "box": seen.bounds.map(|bounds| bounds.map(|side| places(side, 1))),
                        "visible": seen.visible.map(|share| places(share, 4)),
                        "inside": places(seen.inside, 4),
                        "size": places(seen.size, 5),
                        "light": seen.light.map(|light| places(light, 4)),
                    })
                })
                .collect();
            json!({ "name": thing.name, "node": thing.node, "frames": frames })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nsh_scene::display::Rect;

    use super::{is_cut, percent};
    use crate::{review::Xf, three::SeenScene};

    fn scene(id: &str, position: [f32; 3], target: [f32; 3]) -> SeenScene {
        SeenScene {
            id: id.to_owned(),
            json: Arc::from(format!(r#"{{"camera":{{"position":{position:?},"target":{target:?}}},"objects":[]}}"#)),
            rect: Rect::new(0.0, 0.0, 320.0, 180.0),
            xf: Xf::IDENTITY,
        }
    }

    #[test]
    fn a_camera_that_jumps_is_a_cut_and_one_that_glides_is_not() {
        let from = || vec![scene("a", [0.0, 0.0, 10.0], [0.0; 3])];
        assert!(!is_cut(&from(), &from()));
        assert!(!is_cut(&from(), &[scene("a", [0.5, 0.0, 10.0], [0.0; 3])]));
        assert!(is_cut(&from(), &[scene("a", [4.0, 0.0, 10.0], [4.0, 0.0, 0.0])]));
        assert!(is_cut(&from(), &[scene("a", [0.0, 0.0, 10.0], [5.0, 0.0, 0.0])]));
        assert!(is_cut(&from(), &[scene("b", [0.0, 0.0, 10.0], [0.0; 3])]));
        assert!(!is_cut(&from(), &[]));
    }

    #[test]
    fn a_share_reads_as_a_short_percentage() {
        assert_eq!([0.004, 0.02, 0.0997, 0.386, 1.0].map(percent), ["0.4%", "2%", "10%", "39%", "100%"]);
    }
}
