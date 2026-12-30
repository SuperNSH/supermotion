use std::{
    f32::consts::TAU,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

use glam::{Vec2, Vec3};
use nsh_media::{Frame, FrameSize};
use serde_json::{Value, json};
use supermotion_3d::Camera;

use crate::{
    Error,
    render::Renderer,
    review::{SceneMoment, Source, labelled_sheet, scene_moments, write_output},
    three::ThreeScenes,
    watch_scene::{ReadError, Solid, WatchScene, corners, picture_size},
};

const SEED: u64 = 0x5EED_CA3E;
const SHORT_SIDE: u32 = 120;
const SEEDS: usize = 6;
const CHANGES: usize = 40;
const PAIR_POOL: usize = 24;
const LENSES: [f32; 3] = [24.0, 35.0, 50.0];
const THIRDS: [f32; 3] = [0.0, -1.0 / 3.0, 1.0 / 3.0];
const GOLDEN: f32 = 0.618_034;
const LOW_DEGREES: f32 = -4.0;
const HIGH_DEGREES: f32 = 32.0;
const NEAREST: f32 = 0.95;
const FARTHEST: f32 = 1.7;
const SEEN_POINTS: f64 = 1.5;
const EDGE_POINTS: f64 = 1.2;
const FACING_POINTS: f64 = 0.7;
const WORST_POINTS: f64 = 1.0;
const HEADS_POINTS: f64 = 0.15;
const TURN_POINTS: f64 = 0.5;
const HEAD_SHARE: f64 = 0.3;
const ALIKE_DEGREES: f32 = 12.0;
const USUAL_HEIGHT: f64 = 0.5;
const SHEET_SIDE: f32 = 480.0;
const SHEET_COLUMNS: u32 = 3;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Subject {
    name: String,
    height: f64,
}

pub(crate) fn subjects(text: &str) -> Result<Vec<Subject>, Error> {
    let subjects = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (name, height) = match part.rsplit_once(':') {
                Some((name, height)) => (name.trim(), height.trim().parse().ok()),
                None => (part, Some(USUAL_HEIGHT)),
            };
            let height = height.filter(|height: &f64| *height > 0.0 && *height <= 1.0);
            match height {
                Some(height) if !name.is_empty() => Ok(Subject { name: name.to_owned(), height }),
                _ => Err(Error::invalid(format!(
                    "--subjects takes names with a height from 0 to 1, such as hero:1,mayor:0.8, not {part:?}"
                ))),
            }
        })
        .collect::<Result<Vec<Subject>, Error>>()?;
    if subjects.is_empty() {
        return Err(Error::invalid("--subjects needs at least one name"));
    }
    Ok(subjects)
}

pub(crate) struct FrameJob {
    pub(crate) source: Source,
    pub(crate) at: u32,
    pub(crate) until: Option<u32>,
    pub(crate) subjects: Vec<Subject>,
    pub(crate) tries: usize,
    pub(crate) top: usize,
    pub(crate) workers: usize,
    pub(crate) sheet: Option<PathBuf>,
}

pub(crate) struct Found {
    pub(crate) takes: Vec<Take>,
    pub(crate) tried: usize,
    pub(crate) refused: Option<usize>,
}

pub(crate) struct Take {
    pub(crate) score: f64,
    pub(crate) shots: Vec<Shot>,
}

#[derive(Clone, Debug)]
pub(crate) struct Shot {
    pub(crate) frame: u32,
    pub(crate) subjects: Vec<Framed>,
    camera: Camera,
    score: f64,
    lens: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Framed {
    pub(crate) name: String,
    pub(crate) visible: f64,
    pub(crate) inside: f64,
    pub(crate) size: f64,
    height: f64,
    facing: f64,
}

pub(crate) fn find(job: &FrameJob) -> Result<Found, Error> {
    let mut frames = vec![job.at];
    frames.extend(job.until.filter(|until| *until != job.at));
    let (three, moments) = scene_moments(&job.source, &frames)?;
    let stages =
        moments.iter().map(|moment| Stage::open(moment, &job.subjects, &three)).collect::<Result<Vec<_>, _>>()?;
    let mut tried = 0;
    let mut ranked = Vec::with_capacity(stages.len());
    for stage in &stages {
        let (count, shots) = stage.search(job)?;
        if shots.is_empty() {
            let frame = stage.frame;
            return Err(Error::invalid(format!(
                "every camera tried at frame {frame} is inside a mesh or below the subjects; raise --try"
            )));
        }
        tried += count;
        ranked.push(shots);
    }
    let (takes, refused) = match ranked.as_slice() {
        [from, to] => pairs(&stages, from, to, job.top),
        _ => {
            let picked = stages[0].distinct(&ranked[0], job.top);
            (picked.into_iter().map(|shot| Take { score: shot.score, shots: vec![shot] }).collect(), None)
        }
    };
    if takes.is_empty() {
        return Err(Error::invalid("every pair of cameras crosses the line between the first two subjects"));
    }
    if let Some(path) = &job.sheet {
        write_output(path, &sheet(&moments, &stages, &takes, &three, job.source.renderer)?)?;
    }
    Ok(Found { takes, tried, refused })
}

struct Stage<'a> {
    frame: u32,
    subjects: &'a [Subject],
    json: &'a str,
    shape: (f32, f32),
    scene: WatchScene,
    things: Vec<usize>,
    solids: Vec<Solid>,
    low: Vec3,
    high: Vec3,
    heading: f32,
}

#[derive(Clone, Copy, Debug)]
struct Pick {
    turn: f32,
    rise: f32,
    lens: f32,
    distance: f32,
    third: f32,
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((mixed ^ (mixed >> 31)) >> 40) as f32 / (1u32 << 24) as f32
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll()
    }
}

impl<'a> Stage<'a> {
    fn open(moment: &'a SceneMoment, subjects: &'a [Subject], three: &ThreeScenes) -> Result<Self, Error> {
        let frame = moment.frame;
        let wanted: Vec<String> = subjects.iter().map(|subject| subject.name.clone()).collect();
        let mut known: Vec<String> = Vec::new();
        for seen in &moment.scenes {
            let shape = (seen.rect.width, seen.rect.height);
            let read = WatchScene::read(&seen.json, &wanted, picture_size(shape, SHORT_SIDE), three.assets());
            let scene = match read {
                Ok(Some(scene)) => scene,
                Ok(None) => continue,
                Err(ReadError::Watch(message) | ReadError::Picture(message)) => return Err(Error::invalid(message)),
            };
            let place =
                |name: &String| scene.things.iter().position(|thing| thing.name == *name && thing.bounds.is_some());
            let Some(things) = wanted.iter().map(place).collect::<Option<Vec<usize>>>() else {
                known.extend(scene.things.iter().map(|thing| format!("`{}`", thing.name)));
                continue;
            };
            let boxes = things.iter().filter_map(|&thing| scene.things[thing].bounds);
            let start = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            let (low, high) = boxes.fold(start, |(low, high), [from, to]| (low.min(from), high.max(to)));
            let front: Vec3 = things.iter().map(|&thing| scene.things[thing].front.normalize_or_zero()).sum();
            return Ok(Self {
                frame,
                subjects,
                json: &seen.json,
                shape,
                solids: scene.solids(),
                scene,
                things,
                low,
                high,
                heading: if front.length() > 1e-3 { front.x.atan2(front.z) } else { 0.0 },
            });
        }
        let known = if known.is_empty() { "none of them".to_owned() } else { format!("only {}", known.join(", ")) };
        Err(Error::invalid(format!(
            "no Scene3D at frame {frame} shows every subject: it has {known}; name one with <Mesh watch=\"{}\"> or use the file name of its src",
            wanted[0]
        )))
    }

    fn center(&self) -> Vec3 {
        (self.low + self.high) * 0.5
    }

    fn aspect(&self) -> f32 {
        self.shape.0 / self.shape.1
    }

    fn search(&self, job: &FrameJob) -> Result<(usize, Vec<Shot>), Error> {
        let mut dice = Dice(SEED);
        let first: Vec<Pick> = (0..job.tries)
            .map(|index| Pick {
                turn: (index as f32 * GOLDEN + dice.between(0.0, 0.1)).fract() * TAU,
                rise: dice.between(LOW_DEGREES, HIGH_DEGREES),
                lens: LENSES[index % LENSES.len()],
                distance: dice.between(NEAREST, FARTHEST),
                third: THIRDS[index / LENSES.len() % THIRDS.len()],
            })
            .collect();
        let mut shots = self.rate(&first, job.workers)?;
        let around: Vec<Pick> = shots
            .iter()
            .take(SEEDS)
            .flat_map(|(pick, _)| vec![*pick; CHANGES])
            .map(|pick| Pick {
                turn: pick.turn + dice.between(-0.2, 0.2),
                rise: (pick.rise + dice.between(-6.0, 6.0)).clamp(LOW_DEGREES, HIGH_DEGREES),
                distance: pick.distance * dice.between(0.85, 1.15),
                ..pick
            })
            .collect();
        shots.extend(self.rate(&around, job.workers)?);
        shots.sort_by(|(_, a), (_, b)| b.score.total_cmp(&a.score));
        Ok((first.len() + around.len(), shots.into_iter().map(|(_, shot)| shot).collect()))
    }

    fn rate(&self, picks: &[Pick], workers: usize) -> Result<Vec<(Pick, Shot)>, Error> {
        let next = AtomicUsize::new(0);
        let work = || -> Result<Vec<(usize, Pick, Shot)>, String> {
            let mut scene = self.scene.clone();
            let mut rated = Vec::new();
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(&pick) = picks.get(index) else { return Ok(rated) };
                if let Some(camera) = self.camera(pick) {
                    rated.push((index, pick, self.judge(&mut scene, camera, pick.lens)?));
                }
            }
        };
        let mut rated = std::thread::scope(|scope| -> Result<Vec<(usize, Pick, Shot)>, String> {
            let threads: Vec<_> = (0..workers.clamp(1, picks.len().max(1))).map(|_| scope.spawn(work)).collect();
            let mut rated = Vec::with_capacity(picks.len());
            for thread in threads {
                match thread.join() {
                    Ok(part) => rated.extend(part?),
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            }
            Ok(rated)
        })
        .map_err(Error::invalid)?;
        rated.sort_by(|(a, _, first), (b, _, second)| second.score.total_cmp(&first.score).then(a.cmp(b)));
        Ok(rated.into_iter().map(|(_, pick, shot)| (pick, shot)).collect())
    }

    fn camera(&self, pick: Pick) -> Option<Camera> {
        let (turn, rise) = (self.heading + pick.turn, pick.rise.to_radians());
        let back = Vec3::new(rise.cos() * turn.sin(), rise.sin(), rise.cos() * turn.cos());
        let forward = -back;
        let right = forward.cross(Vec3::Y).normalize();
        let upward = right.cross(forward);
        let half = (pick.lens.to_radians() * 0.5).tan();
        let center = self.center();
        let (mut needed, mut nearest) = (0.0f32, 0.0f32);
        for corner in corners(self.low - center, self.high - center) {
            let (x, y, z) = (corner.dot(right).abs(), corner.dot(upward).abs(), corner.dot(forward));
            nearest = nearest.max(-z);
            needed = needed.max(pick.distance * x / (half * self.aspect()) - z).max(pick.distance * y / half - z);
        }
        let distance = needed.max(nearest * 1.05 + 1e-3);
        let step = 10f64.powi(distance.log10().floor() as i32 - 3);
        let round = |at: Vec3| at.to_array().map(|side| ((f64::from(side) / step).round() * step) as f32);
        let eye = Vec3::from_array(round(center + back * distance));
        let aside = right * (pick.third * distance * half * self.aspect());
        if eye.y < self.low.y || self.solids.iter().any(|solid| solid.holds(eye)) {
            return None;
        }
        let mut camera = Camera::default();
        camera.position = eye;
        camera.target = Vec3::from_array(round(center - aside));
        camera.fov_y_degrees = pick.lens;
        camera.near = self.scene.camera.near;
        camera.far = self.scene.camera.far;
        Some(camera)
    }

    fn judge(&self, scene: &mut WatchScene, camera: Camera, lens: f32) -> Result<Shot, String> {
        let sights = scene.look(camera, 1)?;
        let mut framed = Vec::with_capacity(self.things.len());
        let mut heads = Vec::with_capacity(self.things.len());
        let (mut total, mut worst) = (0.0, 1.0f64);
        for (subject, &index) in self.subjects.iter().zip(&self.things) {
            let thing = &self.scene.things[index];
            let middle = thing.bounds.map_or(Vec3::ZERO, |[low, high]| (low + high) * 0.5);
            let facing = facing(thing.front, camera.position - middle);
            let Some(sight) = &sights[index] else { continue };
            let visible = sight.visible.unwrap_or(0.0);
            let height = sight.bounds.map_or(0.0, |[_, top, _, bottom]| bottom - top);
            total += visible * SEEN_POINTS + (height / subject.height).min(1.0) - (1.0 - sight.inside) * EDGE_POINTS
                + facing * FACING_POINTS;
            worst = worst.min(visible * sight.inside);
            heads.extend(sight.bounds.map(|[left, top, right, _]| [left, top, right, top + height * HEAD_SHARE]));
            framed.push(Framed {
                name: subject.name.clone(),
                visible,
                inside: sight.inside,
                size: sight.size,
                height,
                facing,
            });
        }
        let apart = heads.len() > 1
            && heads.iter().enumerate().all(|(at, head)| heads[at + 1..].iter().all(|other| !overlap(head, other)));
        let bonus = if apart { HEADS_POINTS } else { 0.0 };
        Ok(Shot {
            frame: self.frame,
            subjects: framed,
            camera,
            score: total / self.things.len() as f64 + worst * WORST_POINTS + bonus,
            lens,
        })
    }

    fn turn_between(&self, a: &Shot, b: &Shot) -> f32 {
        let center = self.center();
        (a.camera.position - center).angle_between(b.camera.position - center)
    }

    fn distinct(&self, shots: &[Shot], count: usize) -> Vec<Shot> {
        let mut picked: Vec<&Shot> = Vec::with_capacity(count);
        let mut alike = Vec::new();
        for shot in shots {
            let same =
                |known: &&Shot| known.lens == shot.lens && self.turn_between(known, shot).to_degrees() < ALIKE_DEGREES;
            if picked.len() == count {
                break;
            }
            if picked.iter().any(same) { alike.push(shot) } else { picked.push(shot) }
        }
        let missing = count - picked.len();
        picked.extend(alike.into_iter().take(missing));
        picked.sort_by(|a, b| b.score.total_cmp(&a.score));
        picked.into_iter().cloned().collect()
    }

    fn side(&self, shot: &Shot) -> Option<bool> {
        let middle = |index: usize| {
            let thing = *self.things.get(index)?;
            self.scene.things[thing].bounds.map(|[low, high]| (low + high) * 0.5)
        };
        let (first, second) = (middle(0)?, middle(1)?);
        Some((second - first).cross(shot.camera.position - first).y > 0.0)
    }
}

fn pairs(stages: &[Stage<'_>], from: &[Shot], to: &[Shot], top: usize) -> (Vec<Take>, Option<usize>) {
    let (first, last) = (&stages[0], &stages[1]);
    let (starts, ends) = (first.distinct(from, PAIR_POOL), last.distinct(to, PAIR_POOL));
    let mut refused = 0;
    let mut takes = Vec::new();
    for start in &starts {
        for end in &ends {
            if first.side(start) != last.side(end) {
                refused += 1;
                continue;
            }
            let turn = f64::from(first.turn_between(start, end)) / std::f64::consts::PI;
            let score = (start.score + end.score) * 0.5 - turn * TURN_POINTS;
            takes.push(Take { score, shots: vec![start.clone(), end.clone()] });
        }
    }
    takes.sort_by(|a, b| b.score.total_cmp(&a.score));
    takes.truncate(top);
    (takes, Some(refused))
}

fn facing(front: Vec3, toward: Vec3) -> f64 {
    let flat = |way: Vec3| Vec2::new(way.x, way.z).normalize_or_zero();
    f64::from(flat(front).dot(flat(toward)).max(0.0))
}

fn overlap(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn sheet(
    moments: &[SceneMoment],
    stages: &[Stage<'_>],
    takes: &[Take],
    three: &ThreeScenes,
    renderer: Renderer,
) -> Result<Frame, Error> {
    let shape = stages[0].shape;
    let short_side = (SHEET_SIDE * shape.0.min(shape.1) / shape.0.max(shape.1)).round() as u32;
    let size = picture_size(shape, short_side);
    let mut pictures = Vec::new();
    for (rank, take) in takes.iter().enumerate() {
        for ((moment, stage), shot) in moments.iter().zip(stages).zip(&take.shots) {
            let scene = shot.scene_json(stage.json)?;
            let rgba = three.picture_of(&moment.list, &scene, size, renderer)?;
            let label = format!("{}  f{}  {:.2}", rank + 1, shot.frame, take.score);
            pictures.push((label, Frame::new(FrameSize::new(size.0, size.1), rgba)?));
        }
    }
    let labelled: Vec<(String, &Frame)> = pictures.iter().map(|(label, picture)| (label.clone(), picture)).collect();
    labelled_sheet(&labelled, if stages.len() == 2 { 2 } else { SHEET_COLUMNS })
}

impl Shot {
    fn scene_json(&self, scene: &str) -> Result<String, Error> {
        let mut scene: Value =
            serde_json::from_str(scene).map_err(|error| Error::engine(format!("a scene is not JSON: {error}")))?;
        if let Some(fields) = scene.as_object_mut() {
            for key in ["dof", "motionBlur", "quality"] {
                fields.remove(key);
            }
        }
        let mut camera = self.camera_json();
        camera["up"] = json!([0, 1, 0]);
        camera["near"] = json!(self.camera.near);
        camera["far"] = json!(self.camera.far);
        scene["camera"] = camera;
        Ok(scene.to_string())
    }

    fn camera_json(&self) -> Value {
        let usual = Camera::default();
        let mut camera = json!({
            "position": self.camera.position.to_array().map(plain),
            "target": self.camera.target.to_array().map(plain),
            "fov": plain(self.camera.fov_y_degrees),
        });
        if self.camera.near != usual.near {
            camera["near"] = json!(plain(self.camera.near));
        }
        if self.camera.far != usual.far {
            camera["far"] = json!(plain(self.camera.far));
        }
        camera
    }

    pub(crate) fn props(&self) -> String {
        let list = |at: Vec3| at.to_array().map(|side| side.to_string()).join(", ");
        let (camera, usual) = (&self.camera, Camera::default());
        let mut props = format!(
            "position: [{}], target: [{}], fov: {}",
            list(camera.position),
            list(camera.target),
            camera.fov_y_degrees
        );
        if camera.near != usual.near {
            props.push_str(&format!(", near: {}", camera.near));
        }
        if camera.far != usual.far {
            props.push_str(&format!(", far: {}", camera.far));
        }
        format!("camera={{{{ {props} }}}}")
    }
}

fn plain(value: f32) -> f64 {
    value.to_string().parse().unwrap_or(f64::from(value))
}

pub(crate) fn takes_json(takes: &[Take]) -> Value {
    let places = |value: f64| (value * 1e4).round() / 1e4;
    let framed = |subject: &Framed| {
        json!({
            "name": subject.name,
            "visible": places(subject.visible),
            "inside": places(subject.inside),
            "size": places(subject.size),
            "height": places(subject.height),
            "facing": places(subject.facing),
        })
    };
    let shot = |shot: &Shot| {
        json!({
            "frame": shot.frame,
            "camera": shot.camera_json(),
            "props": shot.props(),
            "subjects": shot.subjects.iter().map(framed).collect::<Vec<Value>>(),
        })
    };
    takes
        .iter()
        .enumerate()
        .map(|(rank, take)| {
            json!({
                "rank": rank + 1,
                "score": places(take.score),
                "shots": take.shots.iter().map(shot).collect::<Vec<Value>>(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Dice, SEED, Subject, facing, overlap, subjects};
    use glam::Vec3;

    #[test]
    fn subjects_take_a_height_and_name_what_is_wrong() {
        let read = subjects("hero:1, mayor:0.8,octopus").expect("three subjects");
        let named = |name: &str, height| Subject { name: name.to_owned(), height };
        assert_eq!(read, [named("hero", 1.0), named("mayor", 0.8), named("octopus", 0.5)]);
        for wrong in ["hero:2", "hero:tall", ":1", " , "] {
            assert!(subjects(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_dice_roll_the_same_numbers_from_zero_to_one() {
        let rolls = || {
            let mut dice = Dice(SEED);
            (0..100).map(|_| dice.roll()).collect::<Vec<f32>>()
        };
        assert_eq!(rolls(), rolls());
        assert!(rolls().iter().all(|roll| (0.0..1.0).contains(roll)));
        assert!(rolls().iter().any(|roll| *roll < 0.2) && rolls().iter().any(|roll| *roll > 0.8));
    }

    #[test]
    fn a_subject_faces_the_camera_in_front_of_it() {
        assert!((facing(Vec3::Z, Vec3::new(0.0, 4.0, 2.0)) - 1.0).abs() < 1e-6);
        assert_eq!(facing(Vec3::Z, Vec3::NEG_Z), 0.0);
        assert_eq!(facing(Vec3::ZERO, Vec3::Z), 0.0);
        assert!(overlap(&[0.0, 0.0, 0.5, 0.5], &[0.4, 0.4, 1.0, 1.0]));
        assert!(!overlap(&[0.0, 0.0, 0.5, 0.5], &[0.5, 0.0, 1.0, 0.5]));
    }
}
