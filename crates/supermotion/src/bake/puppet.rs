use std::path::Path;

use glam::{Mat4, Vec3};
use serde_json::{Map, Value};
use supermotion_3d::{ClipLayer, ModelAsset, NodePoses, Posing, Selector, load_model_asset_with};

use super::physics::space::turn;

pub(super) const FIELDS: [&str; 3] = ["clips", "at", "path"];
const CLIP_FIELDS: [&str; 6] = ["clip", "time", "timeScale", "loop", "weight", "additive"];

pub(super) type Fields = Map<String, Value>;

#[derive(Clone, Copy)]
pub(super) struct Moment {
    frame: f64,
    seconds: f64,
}

impl Moment {
    pub(super) const START: Self = Self { frame: 0.0, seconds: 0.0 };

    pub(super) fn new(frame: f64, fps: f64) -> Self {
        Self { frame, seconds: frame / fps }
    }

    pub(super) fn seconds(self) -> f64 {
        self.seconds
    }
}

enum ClipName {
    Name(String),
    Index(usize),
}

struct Clip {
    clip: ClipName,
    time: f64,
    time_scale: f32,
    looping: bool,
    weight: Vec<(f64, f32)>,
    additive: bool,
}

struct Key {
    frame: f64,
    position: Vec3,
    degrees: Vec3,
}

struct Place {
    scale: f32,
    keys: Vec<Key>,
}

pub(super) struct Puppet {
    pub(super) asset: ModelAsset,
    clips: Vec<Clip>,
    place: Place,
}

pub(super) fn load(file: &Path) -> Result<ModelAsset, String> {
    let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
    load_model_asset_with(&bytes, &mut |name| {
        Err(supermotion_3d::Error::new(format!("it needs the file \"{name}\"; use one self-contained .glb")))
    })
    .map_err(|error| error.message().to_owned())
}

pub(super) fn short(name: &str) -> &str {
    name.rsplit([':', '|']).next().unwrap_or(name)
}

pub(super) fn number(value: &Value) -> Option<f32> {
    value.as_f64().map(|number| number as f32).filter(|number| number.is_finite())
}

pub(super) fn vector(value: &Value) -> Option<Vec3> {
    match value.as_array()?.as_slice() {
        [x, y, z] => Some(Vec3::new(number(x)?, number(y)?, number(z)?)),
        _ => None,
    }
}

pub(super) fn known(at: &str, value: &Value, fields: &[&str]) -> Result<Fields, String> {
    let given = value.as_object().ok_or_else(|| format!("{at} must be an object, got {value}"))?;
    match given.keys().find(|field| !fields.contains(&field.as_str())) {
        Some(field) => Err(format!("{at}.{field} is not a field; it takes {}", fields.join(", "))),
        None => Ok(given.clone()),
    }
}

pub(super) fn vector_or(at: &str, fields: &Fields, field: &str, default: Vec3) -> Result<Vec3, String> {
    match fields.get(field) {
        None => Ok(default),
        Some(value) => vector(value).ok_or_else(|| format!("{at}.{field} must be [x, y, z], got {value}")),
    }
}

pub(super) fn number_or(at: &str, fields: &Fields, field: &str, default: f32) -> Result<f32, String> {
    match fields.get(field) {
        None => Ok(default),
        Some(value) => number(value).ok_or_else(|| format!("{at}.{field} must be a number, got {value}")),
    }
}

pub(super) fn listed<T>(
    at: &str,
    value: &Value,
    read: impl Fn(&str, &Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let items = value.as_array().ok_or_else(|| format!("{at} must be a list, got {value}"))?;
    items.iter().enumerate().map(|(index, value)| read(&format!("{at}[{index}]"), value)).collect()
}

fn later(frame: f64, before: Option<f64>) -> bool {
    frame.is_finite() && before.is_none_or(|before| frame > before)
}

fn between(frames: &[f64], frame: f64) -> (usize, usize, f32) {
    let next = frames.partition_point(|key| *key <= frame);
    let from = next.saturating_sub(1);
    let to = if next < frames.len() { next } else { from };
    let span = frames[to] - frames[from];
    let t = if span > 0.0 { ((frame - frames[from]) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
    (from, to, t)
}

fn weights(at: &str, value: Option<&Value>) -> Result<Vec<(f64, f32)>, String> {
    let Some(value) = value else { return Ok(vec![(0.0, 1.0)]) };
    let amount = |value: &Value| number(value).filter(|weight| *weight >= 0.0);
    if let Some(weight) = amount(value) {
        return Ok(vec![(0.0, weight)]);
    }
    let wrong = || format!("{at}.weight must be 0 or more, or a list of [frame, weight] in order, got {value}");
    let mut keys: Vec<(f64, f32)> = Vec::new();
    for key in value.as_array().filter(|keys| !keys.is_empty()).ok_or_else(wrong)? {
        let (frame, weight) = match key.as_array().map(Vec::as_slice) {
            Some([frame, weight]) => (frame.as_f64(), amount(weight)),
            _ => (None, None),
        };
        let frame = frame.filter(|frame| later(*frame, keys.last().map(|key| key.0)));
        keys.push(frame.zip(weight).ok_or_else(wrong)?);
    }
    Ok(keys)
}

fn clip(at: &str, value: &Value) -> Result<Clip, String> {
    let fields = known(at, value, &CLIP_FIELDS)?;
    let named = fields.get("clip").unwrap_or(&Value::Null);
    let index = named.as_u64().and_then(|index| usize::try_from(index).ok()).map(ClipName::Index);
    let clip = named.as_str().map(|name| ClipName::Name(name.to_owned())).or(index);
    let flag = |field: &str, default: bool| match fields.get(field) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| format!("{at}.{field} must be true or false, got {value}")),
    };
    Ok(Clip {
        clip: clip.ok_or_else(|| format!("{at}.clip must be a clip name or index, got {named}"))?,
        time: f64::from(number_or(at, &fields, "time", 0.0)?),
        time_scale: number_or(at, &fields, "timeScale", 1.0)?,
        looping: flag("loop", true)?,
        weight: weights(at, fields.get("weight"))?,
        additive: flag("additive", false)?,
    })
}

impl Clip {
    fn layer(&self, at: Moment) -> ClipLayer<'_> {
        let frames: Vec<f64> = self.weight.iter().map(|key| key.0).collect();
        let (from, to, t) = between(&frames, at.frame);
        let [from, to] = [from, to].map(|key| self.weight[key].1);
        let clip = match &self.clip {
            ClipName::Name(name) => Selector::Name(name),
            ClipName::Index(index) => Selector::Index(*index),
        };
        ClipLayer {
            clip,
            seconds: (self.time + at.seconds) as f32 * self.time_scale,
            looping: self.looping,
            weight: from + (to - from) * t,
            additive: self.additive,
        }
    }
}

impl Place {
    fn read(fields: &Fields) -> Result<Self, String> {
        let own = match fields.get("at") {
            Some(value) => known("at", value, &["position", "rotation", "scale"])?,
            None => Fields::new(),
        };
        let scale = number_or("at", &own, "scale", 1.0)?;
        if scale <= 0.0 {
            return Err(format!("at.scale must be above 0, got {scale}"));
        }
        let Some(value) = fields.get("path") else {
            let position = vector_or("at", &own, "position", Vec3::ZERO)?;
            let degrees = vector_or("at", &own, "rotation", Vec3::ZERO)?;
            return Ok(Self { scale, keys: vec![Key { frame: 0.0, position, degrees }] });
        };
        if let Some(field) = ["position", "rotation"].into_iter().find(|field| own.contains_key(*field)) {
            return Err(format!("at.{field} cannot be used with path, whose keys place the model"));
        }
        let keys = listed("path", value, |at, value| {
            let key = known(at, value, &["frame", "position", "rotation"])?;
            let frame = key.get("frame").and_then(Value::as_f64);
            let position = key.get("position").and_then(vector);
            Ok(Key {
                frame: frame.ok_or_else(|| format!("{at}.frame must be a number"))?,
                position: position.ok_or_else(|| format!("{at}.position must be [x, y, z]"))?,
                degrees: vector_or(at, &key, "rotation", Vec3::ZERO)?,
            })
        })?;
        if keys.is_empty() || keys.windows(2).any(|pair| !later(pair[1].frame, Some(pair[0].frame))) {
            return Err("path must be a list of keys, each with a frame above the one before".to_owned());
        }
        Ok(Self { scale, keys })
    }

    fn matrix(&self, frame: f64) -> Mat4 {
        let frames: Vec<f64> = self.keys.iter().map(|key| key.frame).collect();
        let (from, to, t) = between(&frames, frame);
        let (from, to) = (&self.keys[from], &self.keys[to]);
        let rotation = turn(from.degrees.lerp(to.degrees, t));
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), rotation, from.position.lerp(to.position, t))
    }
}

impl Puppet {
    pub(super) fn read(asset: ModelAsset, fields: &Fields) -> Result<Self, String> {
        let clips = match fields.get("clips") {
            Some(value) => listed("clips", value, clip)?,
            None => Vec::new(),
        };
        let puppet = Self { asset, clips, place: Place::read(fields)? };
        puppet.poses(Moment::START)?;
        Ok(puppet)
    }

    pub(super) fn poses(&self, at: Moment) -> Result<NodePoses, String> {
        let layers: Vec<ClipLayer<'_>> = self.clips.iter().map(|clip| clip.layer(at)).collect();
        let posing = Posing { layers: &layers, ..Posing::default() };
        self.asset.node_poses(&posing).map_err(|error| error.message().to_owned())
    }

    pub(super) fn rest(&self) -> Result<NodePoses, String> {
        self.asset.node_poses(&Posing::default()).map_err(|error| error.message().to_owned())
    }

    pub(super) fn placement(&self, at: Moment) -> Mat4 {
        self.place.matrix(at.frame)
    }

    pub(super) fn node(&self, name: &str) -> Result<usize, String> {
        find(&self.asset, name)
    }

    pub(super) fn unique_name(&self, node: usize) -> Result<&str, String> {
        let name = self.asset.node_name(node).ok_or_else(|| format!("node {node} of the model has no name"))?;
        let same = self.asset.node_order().iter().filter(|&&other| self.asset.node_name(other) == Some(name));
        if same.count() > 1 {
            return Err(format!("the model has more than one node named \"{name}\""));
        }
        Ok(name)
    }
}

pub(super) fn find(asset: &ModelAsset, name: &str) -> Result<usize, String> {
    let named: [fn(&str) -> &str; 2] = [|name| name, short];
    for by in named {
        let mut found = asset.node_order().iter().filter(|&&node| asset.node_name(node).map(by) == Some(name));
        match (found.next(), found.next()) {
            (Some(&node), None) => return Ok(node),
            (Some(_), Some(_)) => return Err(format!("the model has more than one node named \"{name}\"")),
            _ => {}
        }
    }
    Err(format!("the model has no node \"{name}\""))
}

pub(super) fn children(asset: &ModelAsset, node: usize) -> impl Iterator<Item = usize> {
    asset.node_order().iter().copied().filter(move |&child| asset.node_parent(child) == Some(node))
}

pub(super) fn record(local: &Mat4) -> [f32; 7] {
    let (_, turn, at) = local.to_scale_rotation_translation();
    let turn = turn.normalize();
    [at.x, at.y, at.z, turn.x, turn.y, turn.z, turn.w]
}
