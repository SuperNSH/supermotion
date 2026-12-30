use std::{collections::BTreeSet, fs::File, io::Read, ops::Deref, path::Path};

use glam::{Mat4, Quat, Vec3};
use serde_json::{Map, Value, json};

use crate::error::{Error, Result};

pub const MAX_FRAMES: u32 = 36_000;
pub const MAX_ITEMS: u32 = 100_000;
pub const MAX_TRACKS: usize = 256;
pub const MAX_BYTES: usize = 512 << 20;
pub const MAX_HEADER_BYTES: usize = 1 << 20;
pub const MAX_EVENTS: usize = 100_000;

const MAGIC: &[u8; 4] = b"SMBK";
const VERSION: u32 = 1;
const HEADER_AT: usize = 48;
const ALIGN: usize = 16;
const EVENT_BYTES: usize = 36;
const NONE: u32 = u32::MAX;
const MMAP_THRESHOLD: u64 = 1 << 20;
const PARALLEL_HASH_THRESHOLD: usize = 128 << 10;

#[derive(Clone, Debug, PartialEq)]
pub struct BakeData {
    pub kind: String,
    pub frames: u32,
    pub fps: f64,
    pub tracks: Vec<TrackData>,
    pub events: Vec<Event>,
    pub event_kinds: Vec<String>,
    pub event_names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackData {
    pub name: String,
    pub items: u32,
    pub values: Values,
    pub names: Vec<String>,
    pub scale: Option<Vec<[f32; 3]>>,
    pub start: Option<Vec<u32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Values {
    Pose(Vec<f32>),
    Points(Vec<f32>),
    Fluid { drop: f32, smooth: f32, values: Vec<f32> },
    Scalar { channels: u32, values: Vec<f32> },
    Indices(Vec<u32>),
    Grid { width: u32, height: u32, channels: u32, values: Vec<u8> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackKind {
    Pose,
    Points,
    Scalar,
    Indices,
    Grid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub name: String,
    pub kind: TrackKind,
    pub items: u32,
    pub channels: u32,
    pub width: u32,
    pub height: u32,
    pub names: Vec<String>,
    pub scale: Option<Vec<[f32; 3]>>,
    pub start: Option<Vec<u32>>,
    pub(crate) fluid: Option<FluidSurface>,
    frames: u32,
    offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Event {
    pub frame: u32,
    pub sub: f32,
    pub kind: u32,
    pub a: Option<u32>,
    pub b: Option<u32>,
    pub strength: f32,
    pub position: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Debug)]
enum BakeBytes {
    Owned(Vec<u8>),
    Mmap(memmap2::Mmap),
}

impl Deref for BakeBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::Mmap(mmap) => mmap,
        }
    }
}

#[derive(Debug)]
pub struct Bake {
    bytes: BakeBytes,
    data: usize,
    kind: String,
    frames: u32,
    fps: f64,
    tracks: Vec<Track>,
    events: Vec<Event>,
    event_kinds: Vec<String>,
    event_names: Vec<String>,
}

pub fn blend(mut pose: [f32; 7], mut other: [f32; 7], t: f32) -> [f32; 7] {
    if pose[3..].iter().zip(&other[3..]).map(|(a, b)| a * b).sum::<f32>() < 0.0 {
        other[3..].iter_mut().for_each(|value| *value = -*value);
    }
    pose.iter_mut().zip(other).for_each(|(a, b)| *a += (b - *a) * t);
    let length = pose[3..].iter().map(|value| value * value).sum::<f32>().sqrt();
    if length > 0.0 {
        pose[3..].iter_mut().for_each(|value| *value /= length);
    }
    pose
}

pub fn canonical(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|key| (key.clone(), sorted(&map[key]))).collect::<Map<_, _>>())
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

impl TrackKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pose => "pose",
            Self::Points => "points",
            Self::Scalar => "scalar",
            Self::Indices => "indices",
            Self::Grid => "grid",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Pose, Self::Points, Self::Scalar, Self::Indices, Self::Grid].into_iter().find(|kind| kind.name() == name)
    }

    fn element_bytes(self) -> u64 {
        if self == Self::Grid { 1 } else { 4 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FluidSurface {
    pub drop: f32,
    pub smooth: f32,
}

impl Track {
    fn item_len(&self) -> usize {
        match self.kind {
            TrackKind::Grid => self.width as usize * self.height as usize * self.channels as usize,
            _ => self.channels as usize,
        }
    }

    fn item_bytes(&self) -> u64 {
        let pixels = if self.kind == TrackKind::Grid { u64::from(self.width) * u64::from(self.height) } else { 1 };
        pixels.saturating_mul(u64::from(self.channels)).saturating_mul(self.kind.element_bytes())
    }

    fn data_bytes(&self) -> u64 {
        self.item_bytes().saturating_mul(u64::from(self.items)).saturating_mul(u64::from(self.frames))
    }

    fn check(&self, frames: u32) -> Result<()> {
        let name = &self.name;
        if let Some(fluid) = self.fluid {
            let radius = fluid.drop * 4.0 * fluid.smooth;
            if self.kind != TrackKind::Points || !radius.is_normal() || fluid.drop <= 0.0 || fluid.smooth <= 0.0 {
                return Err(Error::new(format!("invalid fluid parameters on track \"{name}\"")));
            }
        }
        if self.items > MAX_ITEMS {
            return Err(Error::new(format!("track \"{name}\" has {} items; the limit is {MAX_ITEMS}", self.items)));
        }
        if self.item_bytes() == 0 {
            return Err(Error::new(format!("track \"{name}\" has no channels")));
        }
        if self.frames != frames && !(self.kind == TrackKind::Indices && self.frames == 1) {
            return Err(Error::new(format!("track \"{name}\" does not cover {frames} frames")));
        }
        let per_item = |len: Option<usize>| len.is_none_or(|len| len == self.items as usize);
        if !per_item((!self.names.is_empty()).then_some(self.names.len()))
            || !per_item(self.scale.as_ref().map(Vec::len))
            || !per_item(self.start.as_ref().map(Vec::len))
        {
            return Err(Error::new(format!("track \"{name}\" needs one name, scale and start per item")));
        }
        Ok(())
    }
}

fn check_counts(frames: u32, tracks: &[Track], events: usize) -> Result<()> {
    if frames == 0 || frames > MAX_FRAMES {
        return Err(Error::new(format!("{frames} frames: a bake holds 1 to {MAX_FRAMES}")));
    }
    if tracks.len() > MAX_TRACKS {
        return Err(Error::new(format!("{} tracks: a bake holds {MAX_TRACKS}", tracks.len())));
    }
    if events > MAX_EVENTS {
        return Err(Error::new(format!("{events} events: a bake holds {MAX_EVENTS}")));
    }
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    for track in tracks {
        if !names.insert(&track.name) {
            return Err(Error::new(format!("two tracks are named \"{}\"", track.name)));
        }
        track.check(frames)?;
        total = total.saturating_add(track.data_bytes());
    }
    if total > MAX_BYTES as u64 {
        return Err(over_limit(total));
    }
    Ok(())
}

fn over_limit(bytes: u64) -> Error {
    Error::new(format!(
        "{} MiB of tracks is over the {} MiB limit: lower the count or the duration",
        bytes.div_ceil(1 << 20),
        MAX_BYTES >> 20
    ))
}

fn check_event(event: &Event, frames: u32, kinds: usize, names: usize) -> Result<()> {
    if event.frame >= frames {
        return Err(Error::new(format!("an event is at frame {} of {frames}", event.frame)));
    }
    if event.kind as usize >= kinds {
        return Err(Error::new(format!("an event has kind {} of {kinds}", event.kind)));
    }
    if let Some(item) = [event.a, event.b].into_iter().flatten().find(|item| *item as usize >= names) {
        return Err(Error::new(format!("an event names item {item} of {names}")));
    }
    if ![event.sub, event.strength].iter().chain(&event.position).all(|number| number.is_finite()) {
        return Err(Error::new("an event holds a number that is not finite"));
    }
    Ok(())
}

impl TrackData {
    fn layout(&self, frames: u32) -> Track {
        let (kind, channels, width, height, held) = match &self.values {
            Values::Pose(_) => (TrackKind::Pose, 7, 0, 0, frames),
            Values::Points(_) | Values::Fluid { .. } => (TrackKind::Points, 3, 0, 0, frames),
            Values::Scalar { channels, .. } => (TrackKind::Scalar, *channels, 0, 0, frames),
            Values::Indices(values) => {
                let fixed = values.len() as u64 == u64::from(self.items) * 3;
                (TrackKind::Indices, 3, 0, 0, if fixed { 1 } else { frames })
            }
            Values::Grid { width, height, channels, .. } => (TrackKind::Grid, *channels, *width, *height, frames),
        };
        Track {
            name: self.name.clone(),
            kind,
            items: self.items,
            channels,
            width,
            height,
            names: self.names.clone(),
            scale: self.scale.clone(),
            start: self.start.clone(),
            fluid: match &self.values {
                Values::Fluid { drop, smooth, .. } => Some(FluidSurface { drop: *drop, smooth: *smooth }),
                _ => None,
            },
            frames: held,
            offset: 0,
        }
    }

    fn check_values(&self, track: &Track) -> Result<()> {
        let held = match &self.values {
            Values::Pose(values)
            | Values::Points(values)
            | Values::Fluid { values, .. }
            | Values::Scalar { values, .. } => values.len(),
            Values::Indices(values) => values.len(),
            Values::Grid { values, .. } => values.len(),
        };
        let expected = track.data_bytes() / track.kind.element_bytes();
        if held as u64 != expected {
            return Err(Error::new(format!("track \"{}\" holds {held} numbers, not {expected}", self.name)));
        }
        let finite = match &self.values {
            Values::Pose(values)
            | Values::Points(values)
            | Values::Fluid { values, .. }
            | Values::Scalar { values, .. } => values.iter().all(|value| value.is_finite()),
            Values::Indices(_) | Values::Grid { .. } => true,
        };
        if !finite || !self.scale.iter().flatten().flatten().all(|value| value.is_finite()) {
            return Err(Error::new(format!("track \"{}\" holds a number that is not finite", self.name)));
        }
        Ok(())
    }
}

fn align(blocks: &mut Vec<u8>) {
    blocks.resize(blocks.len().next_multiple_of(ALIGN), 0);
}

fn put_block(blocks: &mut Vec<u8>, words: impl IntoIterator<Item = [u8; 4]>) -> usize {
    align(blocks);
    let offset = blocks.len();
    blocks.extend(words.into_iter().flatten());
    offset
}

pub fn encode(data: &BakeData) -> Result<Vec<u8>> {
    let tracks: Vec<Track> = data.tracks.iter().map(|track| track.layout(data.frames)).collect();
    check_counts(data.frames, &tracks, data.events.len())?;
    let mut blocks = Vec::new();
    let mut listed = Vec::new();
    for (source, track) in data.tracks.iter().zip(&tracks) {
        source.check_values(track)?;
        let offset = match &source.values {
            Values::Pose(values)
            | Values::Points(values)
            | Values::Fluid { values, .. }
            | Values::Scalar { values, .. } => put_block(&mut blocks, values.iter().map(|value| value.to_le_bytes())),
            Values::Indices(values) => put_block(&mut blocks, values.iter().map(|value| value.to_le_bytes())),
            Values::Grid { values, .. } => {
                align(&mut blocks);
                let offset = blocks.len();
                blocks.extend_from_slice(values);
                offset
            }
        };
        let mut entry = json!({
            "name": track.name,
            "type": track.kind.name(),
            "items": track.items,
            "channels": track.channels,
            "offset": offset,
        });
        if let Some(fluid) = track.fluid {
            entry["fluid"] = json!({ "version": 1, "drop": fluid.drop.to_bits(), "smooth": fluid.smooth.to_bits() });
        }
        if !track.names.is_empty() {
            entry["names"] = json!(track.names);
        }
        if let Some(scale) = &track.scale {
            entry["scale"] = json!(put_block(&mut blocks, scale.iter().flatten().map(|value| value.to_le_bytes())));
        }
        if let Some(start) = &track.start {
            entry["start"] = json!(put_block(&mut blocks, start.iter().map(|value| value.to_le_bytes())));
        }
        if track.kind == TrackKind::Grid {
            entry["width"] = json!(track.width);
            entry["height"] = json!(track.height);
        }
        if track.frames != data.frames {
            entry["fixed"] = json!(true);
        }
        listed.push(entry);
    }
    let mut events = data.events.clone();
    for event in &events {
        check_event(event, data.frames, data.event_kinds.len(), data.event_names.len())?;
    }
    events.sort_by_key(|event| (event.frame, event.kind, event.a, event.b));
    let words = events.iter().flat_map(|event| {
        [
            event.frame.to_le_bytes(),
            event.sub.to_le_bytes(),
            event.kind.to_le_bytes(),
            event.a.unwrap_or(NONE).to_le_bytes(),
            event.b.unwrap_or(NONE).to_le_bytes(),
            event.strength.to_le_bytes(),
            event.position[0].to_le_bytes(),
            event.position[1].to_le_bytes(),
            event.position[2].to_le_bytes(),
        ]
    });
    let events_at = put_block(&mut blocks, words);
    align(&mut blocks);
    let header = canonical(&json!({
        "kind": data.kind,
        "frames": data.frames,
        "fps": data.fps,
        "tracks": listed,
        "events": {
            "offset": events_at,
            "count": events.len(),
            "kinds": data.event_kinds,
            "names": data.event_names,
        },
    }));
    if header.len() > MAX_HEADER_BYTES {
        return Err(Error::new(format!(
            "a header of {} bytes is over the 1 MiB limit: lower the count or shorten the names",
            header.len()
        )));
    }
    let data_at = HEADER_AT + header.len().next_multiple_of(ALIGN);
    let size = data_at + blocks.len();
    if size > MAX_BYTES {
        return Err(over_limit(size as u64));
    }
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&(header.len() as u32).to_le_bytes());
    bytes.resize(HEADER_AT, 0);
    bytes.extend_from_slice(header.as_bytes());
    bytes.resize(data_at, 0);
    bytes.append(&mut blocks);
    let hash = digest(&bytes[HEADER_AT..]);
    bytes[16..HEADER_AT].copy_from_slice(&hash);
    Ok(bytes)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    if bytes.len() >= PARALLEL_HASH_THRESHOLD {
        let mut hasher = blake3::Hasher::new();
        hasher.update_rayon(bytes);
        *hasher.finalize().as_bytes()
    } else {
        *blake3::hash(bytes).as_bytes()
    }
}

fn word(bytes: &[u8], at: usize) -> [u8; 4] {
    [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]
}

fn block(data: &[u8], offset: usize, len: u64) -> Result<&[u8]> {
    usize::try_from(len)
        .ok()
        .and_then(|len| data.get(offset..offset.checked_add(len)?))
        .ok_or_else(|| Error::new("the bake file has a block outside the file"))
}

fn bad_header() -> Error {
    Error::new("the bake file has a header this build cannot read")
}

fn number(value: &Value) -> Result<u32> {
    value.as_u64().and_then(|number| u32::try_from(number).ok()).ok_or_else(bad_header)
}

fn text(value: &Value) -> Result<String> {
    value.as_str().map(str::to_owned).ok_or_else(bad_header)
}

fn texts(value: &Value) -> Result<Vec<String>> {
    value.as_array().ok_or_else(bad_header)?.iter().map(text).collect()
}

fn read_track(entry: &Value, frames: u32, data: &[u8]) -> Result<Track> {
    let kind = entry["type"].as_str().and_then(TrackKind::from_name).ok_or_else(bad_header)?;
    let grid = |key: &str| if kind == TrackKind::Grid { number(&entry[key]) } else { Ok(0) };
    let mut track = Track {
        name: text(&entry["name"])?,
        kind,
        items: number(&entry["items"])?,
        channels: number(&entry["channels"])?,
        width: grid("width")?,
        height: grid("height")?,
        names: entry.get("names").map(texts).transpose()?.unwrap_or_default(),
        scale: None,
        start: None,
        fluid: match entry.get("fluid") {
            None => None,
            Some(meta) if meta["version"] == 1 => Some(FluidSurface {
                drop: f32::from_bits(number(&meta["drop"])?),
                smooth: f32::from_bits(number(&meta["smooth"])?),
            }),
            _ => return Err(bad_header()),
        },
        frames: if entry["fixed"] == true { 1 } else { frames },
        offset: number(&entry["offset"])? as usize,
    };
    if matches!((kind, track.channels), (TrackKind::Pose, c) if c != 7)
        || matches!((kind, track.channels), (TrackKind::Points | TrackKind::Indices, c) if c != 3)
        || track.items > MAX_ITEMS
    {
        return Err(bad_header());
    }
    block(data, track.offset, track.data_bytes())?;
    let items = u64::from(track.items);
    if let Some(offset) = entry.get("scale") {
        let bytes = block(data, number(offset)? as usize, items * 12)?;
        let axis = |item: &[u8], at| f32::from_le_bytes(word(item, at));
        track.scale =
            Some(bytes.as_chunks::<12>().0.iter().map(|item| [axis(item, 0), axis(item, 4), axis(item, 8)]).collect());
    }
    if let Some(offset) = entry.get("start") {
        let bytes = block(data, number(offset)? as usize, items * 4)?;
        track.start = Some(bytes.as_chunks::<4>().0.iter().map(|item| u32::from_le_bytes(*item)).collect());
    }
    Ok(track)
}

fn read_event(bytes: &[u8]) -> Event {
    let int = |at: usize| u32::from_le_bytes(word(bytes, at * 4));
    let float = |at: usize| f32::from_le_bytes(word(bytes, at * 4));
    let item = |at| Some(int(at)).filter(|item| *item != NONE);
    Event {
        frame: int(0),
        sub: float(1),
        kind: int(2),
        a: item(3),
        b: item(4),
        strength: float(5),
        position: [float(6), float(7), float(8)],
    }
}

impl Bake {
    pub fn decode(bytes: Vec<u8>) -> Result<Self> {
        Self::decode_bytes(BakeBytes::Owned(bytes))
    }

    pub fn decode_mmap(file: &File) -> Result<Self> {
        // SAFETY: `.smbake` files are content-addressed and atomically persisted before decoding, so they are never mutated or truncated while mapped.
        let mmap = unsafe { memmap2::Mmap::map(file) }.map_err(|error| Error::new(error.to_string()))?;
        Self::decode_bytes(BakeBytes::Mmap(mmap))
    }

    pub fn decode_file(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(|error| Error::new(error.to_string()))?;
        let len = file.metadata().map_err(|error| Error::new(error.to_string()))?.len();
        if len >= MMAP_THRESHOLD {
            Self::decode_mmap(&file)
        } else {
            let mut bytes = Vec::with_capacity(len as usize);
            file.read_to_end(&mut bytes).map_err(|error| Error::new(error.to_string()))?;
            Self::decode(bytes)
        }
    }

    fn decode_bytes(bytes: BakeBytes) -> Result<Self> {
        if bytes.len() < HEADER_AT {
            return Err(Error::new("not a bake file: it is too short"));
        }
        if &bytes[..4] != MAGIC {
            return Err(Error::new("not a bake file: the first bytes are not SMBK"));
        }
        let version = u32::from_le_bytes(word(&bytes, 4));
        if version != VERSION {
            return Err(Error::new(format!("the bake file is version {version}; this build reads version {VERSION}")));
        }
        if bytes.len() > MAX_BYTES || digest(&bytes[HEADER_AT..]) != bytes[16..HEADER_AT] {
            return Err(Error::new("the bake file is damaged: its hash does not match"));
        }
        let header_len = u32::from_le_bytes(word(&bytes, 8)) as usize;
        if header_len > MAX_HEADER_BYTES {
            return Err(bad_header());
        }
        let header = bytes.get(HEADER_AT..HEADER_AT + header_len).ok_or_else(bad_header)?;
        let header: Value = serde_json::from_slice(header).map_err(|_| bad_header())?;
        let data_at = HEADER_AT + header_len.next_multiple_of(ALIGN);
        let data = bytes.get(data_at..).ok_or_else(bad_header)?;
        let frames = number(&header["frames"])?;
        let listed = header["tracks"].as_array().ok_or_else(bad_header)?;
        if listed.len() > MAX_TRACKS {
            return Err(bad_header());
        }
        let tracks = listed.iter().map(|entry| read_track(entry, frames, data)).collect::<Result<Vec<_>>>()?;
        let listed = &header["events"];
        let count = number(&listed["count"])? as usize;
        check_counts(frames, &tracks, count)?;
        let event_kinds = texts(&listed["kinds"])?;
        let event_names = texts(&listed["names"])?;
        let records = block(data, number(&listed["offset"])? as usize, (count * EVENT_BYTES) as u64)?;
        let events: Vec<Event> = records.as_chunks::<EVENT_BYTES>().0.iter().map(|record| read_event(record)).collect();
        for event in &events {
            check_event(event, frames, event_kinds.len(), event_names.len())?;
        }
        let kind = text(&header["kind"])?;
        let fps = header["fps"].as_f64().ok_or_else(bad_header)?;
        Ok(Self { bytes, data: data_at, kind, frames, fps, tracks, events, event_kinds, event_names })
    }

    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn kind(&self) -> &str {
        &self.kind
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn fps(&self) -> f64 {
        self.fps
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn track(&self, name: &str) -> Option<&Track> {
        self.tracks.iter().find(|track| track.name == name)
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn event_kinds(&self) -> &[String] {
        &self.event_kinds
    }

    pub fn event_names(&self) -> &[String] {
        &self.event_names
    }

    fn item(&self, track: &Track, item: u32, frame: u32) -> &[u8] {
        let len = track.item_len() * track.kind.element_bytes() as usize;
        let at = self.data + track.offset + (frame as usize * track.items as usize + item as usize) * len;
        &self.bytes[at..at + len]
    }

    fn floats(&self, track: &Track, item: u32, frame: u32) -> impl Iterator<Item = f32> {
        self.item(track, item, frame).as_chunks::<4>().0.iter().map(|value| f32::from_le_bytes(*value))
    }

    fn span(&self, at: f64) -> (u32, u32, f32) {
        let last = self.frames - 1;
        let at = at.max(0.0).min(f64::from(last));
        let frame = at.floor();
        (frame as u32, (frame as u32 + 1).min(last), (at - frame) as f32)
    }

    pub fn pose(&self, track: &Track, item: u32, at: f64) -> Option<Pose> {
        if track.kind != TrackKind::Pose || item >= track.items {
            return None;
        }
        let start = track.start.as_ref().map_or(0, |start| start[item as usize]);
        let (frame, next, t) = self.span(at);
        if frame < start {
            return None;
        }
        let read = |frame| {
            let mut values = self.floats(track, item, frame);
            let mut pose = [0.0; 7];
            pose.fill_with(|| values.next().unwrap_or_default());
            pose
        };
        let pose = if t > 0.0 { blend(read(frame), read(next), t) } else { read(frame) };
        Some(Pose { position: [pose[0], pose[1], pose[2]], rotation: [pose[3], pose[4], pose[5], pose[6]] })
    }

    pub fn matrix(&self, track: &Track, item: u32, at: f64) -> Option<Mat4> {
        let pose = self.pose(track, item, at)?;
        let scale = track.scale.as_ref().map_or(Vec3::ONE, |scale| Vec3::from_array(scale[item as usize]));
        let rotation = Quat::from_array(pose.rotation).normalize();
        Some(Mat4::from_scale_rotation_translation(scale, rotation, Vec3::from_array(pose.position)))
    }

    pub fn values(&self, track: &Track, item: u32, at: f64, out: &mut [f32]) -> bool {
        let numeric = matches!(track.kind, TrackKind::Points | TrackKind::Scalar);
        if !numeric || item >= track.items || out.len() != track.channels as usize {
            return false;
        }
        let (frame, next, t) = self.span(at);
        if track.fluid.is_some() && track.start.as_ref().is_some_and(|start| start[item as usize] > frame) {
            return false;
        }
        out.iter_mut().zip(self.floats(track, item, frame)).for_each(|(out, value)| *out = value);
        if t > 0.0 {
            out.iter_mut().zip(self.floats(track, item, next)).for_each(|(out, value)| *out += (value - *out) * t);
        }
        true
    }

    pub fn row(&self, track: &Track, item: u32, frame: u32, out: &mut [f32]) {
        out.iter_mut().zip(self.floats(track, item, frame)).for_each(|(out, value)| *out = value);
    }

    pub fn indices(&self, track: &Track, frame: u32) -> Vec<[u32; 3]> {
        if track.kind != TrackKind::Indices {
            return Vec::new();
        }
        let frame = frame.min(track.frames - 1);
        let corner = |bytes: &[u8], at| u32::from_le_bytes(word(bytes, at));
        (0..track.items)
            .map(|item| self.item(track, item, frame))
            .map(|bytes| [corner(bytes, 0), corner(bytes, 4), corner(bytes, 8)])
            .collect()
    }

    pub fn picture(&self, track: &Track, at: f64) -> Option<Vec<u8>> {
        if track.kind != TrackKind::Grid || track.items != 1 || !matches!(track.channels, 1 | 4) {
            return None;
        }
        let (frame, next, t) = self.span(at);
        let mut bytes = self.grid(track, 0, frame).to_vec();
        if t > 0.0 {
            bytes.iter_mut().zip(self.grid(track, 0, next)).for_each(|(byte, &other)| {
                *byte = (f32::from(*byte) + (f32::from(other) - f32::from(*byte)) * t).round() as u8;
            });
        }
        Some(match track.channels {
            1 => bytes.into_iter().flat_map(|grey| [grey, grey, grey, u8::MAX]).collect(),
            _ => bytes,
        })
    }

    pub fn grid(&self, track: &Track, item: u32, frame: u32) -> &[u8] {
        if track.kind != TrackKind::Grid || item >= track.items {
            return &[];
        }
        self.item(track, item, frame.min(track.frames - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f32, rotation: [f32; 4]) -> [f32; 7] {
        [x, 0.0, 0.0, rotation[0], rotation[1], rotation[2], rotation[3]]
    }

    fn track(name: &str, items: u32, values: Values) -> TrackData {
        TrackData { name: name.to_owned(), items, values, names: Vec::new(), scale: None, start: None }
    }

    fn sample() -> BakeData {
        let identity = [0.0, 0.0, 0.0, 1.0];
        let quarter = [0.0, 0.0, -std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2];
        let poses = [pose(0.0, identity), pose(5.0, identity), pose(2.0, quarter), pose(7.0, identity)];
        let mut blocks = track("blocks", 2, Values::Pose(poses.concat()));
        blocks.names = vec!["blocks[0]".to_owned(), "blocks[1]".to_owned()];
        blocks.scale = Some(vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
        blocks.start = Some(vec![0, 1]);
        let event =
            |frame, kind, a| Event { frame, sub: 0.25, kind, a, b: None, strength: 1.5, position: [1.0, 2.0, 3.0] };
        BakeData {
            kind: "lines".to_owned(),
            frames: 2,
            fps: 30.0,
            tracks: vec![
                blocks,
                track("cloth", 1, Values::Points(vec![0.0, 0.0, 0.0, 4.0, 8.0, 2.0])),
                track("heat", 1, Values::Scalar { channels: 1, values: vec![1.0, 3.0] }),
                track("mesh", 1, Values::Indices(vec![0, 1, 2])),
                track("smoke", 1, Values::Grid { width: 2, height: 1, channels: 1, values: vec![1, 2, 3, 4] }),
            ],
            events: vec![event(1, 0, Some(1)), event(0, 0, Some(0))],
            event_kinds: vec!["hit".to_owned()],
            event_names: vec!["blocks[0]".to_owned(), "blocks[1]".to_owned()],
        }
    }

    fn refusal(bytes: Vec<u8>) -> String {
        Bake::decode(bytes).expect_err("refused").to_string()
    }

    #[test]
    fn a_bake_reads_back_what_was_written() {
        let data = sample();
        let bytes = encode(&data).expect("encodes");
        assert_eq!(bytes, encode(&data).expect("encodes"), "the same data gives the same bytes");
        assert_eq!(bytes.len() % ALIGN, 0);
        let bake = Bake::decode(bytes).expect("decodes");
        assert_eq!((bake.kind(), bake.frames(), bake.fps()), ("lines", 2, 30.0));
        let blocks = bake.track("blocks").expect("a track");
        assert_eq!((blocks.kind, blocks.items, blocks.channels), (TrackKind::Pose, 2, 7));
        assert_eq!(blocks.names, data.tracks[0].names);
        assert_eq!(blocks.scale, data.tracks[0].scale);
        assert_eq!(blocks.start, data.tracks[0].start);
        assert_eq!(bake.pose(blocks, 0, 0.0).expect("a pose").position, [0.0; 3]);
        assert_eq!(bake.pose(blocks, 1, 1.0).expect("a pose").position, [7.0, 0.0, 0.0]);
        assert_eq!(bake.pose(blocks, 2, 0.0), None, "there is no third item");
        let mut point = [0.0; 3];
        assert!(bake.values(bake.track("cloth").expect("a track"), 0, 1.0, &mut point));
        assert_eq!(point, [4.0, 8.0, 2.0]);
        let mesh = bake.track("mesh").expect("a track");
        assert_eq!(bake.indices(mesh, 1), [[0, 1, 2]], "a fixed topology serves every frame");
        assert_eq!(bake.grid(bake.track("smoke").expect("a track"), 0, 1), [3, 4]);
        assert_eq!(bake.events().iter().map(|event| event.frame).collect::<Vec<_>>(), [0, 1], "sorted");
        assert_eq!(bake.events()[1], data.events[0]);
        assert_eq!(bake.event_kinds(), ["hit"]);
        assert_eq!(bake.event_names(), data.event_names);
        assert!(bake.track("nothing").is_none());
    }

    #[test]
    fn fluid_points_and_ordinary_points_round_trip_together() {
        let mut data = sample();
        let drop = 0.060000002;
        let values = vec![0.0, 0.0, 0.0, -0.0, f32::from_bits(1), 12.345678];
        let mut water = track("pool", 1, Values::Fluid { drop, smooth: 1.0, values: values.clone() });
        water.start = Some(vec![1]);
        data.tracks.push(water);
        let bytes = encode(&data).unwrap();
        let bake = Bake::decode(bytes.clone()).unwrap();
        let pool = bake.track("pool").unwrap();
        let cloth = bake.track("cloth").unwrap();
        assert_eq!(pool.fluid.unwrap().drop, drop);
        assert_eq!(cloth.fluid, None);
        assert_eq!(pool.data_bytes(), cloth.data_bytes());
        let mut point = [0.0; 3];
        assert!(!bake.values(pool, 0, 0.5, &mut point));
        assert!(bake.values(pool, 0, 1.0, &mut point));
        assert_eq!(point.map(f32::to_bits), [values[3].to_bits(), 1, values[5].to_bits()]);
        assert!(bake.values(cloth, 0, 0.5, &mut point));
        assert_eq!(point, [2.0, 4.0, 1.0]);
        let mut future = bytes;
        let version = br#""version":1"#;
        let at = future.windows(version.len()).position(|word| word == version).unwrap();
        future[at + version.len() - 1] = b'2';
        let hash = digest(&future[HEADER_AT..]);
        future[16..HEADER_AT].copy_from_slice(&hash);
        assert!(Bake::decode(future).is_err());
    }

    #[test]
    fn a_grid_becomes_a_picture_blended_between_frames_and_held_outside_them() {
        let data = BakeData {
            tracks: vec![
                track("grey", 1, Values::Grid { width: 2, height: 1, channels: 1, values: vec![0, 10, 100, 20] }),
                track("colour", 1, Values::Grid { width: 1, height: 1, channels: 4, values: (1..9).collect() }),
                track("cloth", 1, Values::Points(vec![0.0; 6])),
            ],
            ..sample()
        };
        let bake = Bake::decode(encode(&data).expect("encodes")).expect("decodes");
        let picture = |name, at| bake.picture(bake.track(name).expect("a track"), at);
        assert_eq!(picture("grey", 0.5), Some(vec![50, 50, 50, 255, 15, 15, 15, 255]));
        assert_eq!(picture("grey", -3.0), picture("grey", 0.0));
        assert_eq!(picture("grey", 7.0), Some(vec![100, 100, 100, 255, 20, 20, 20, 255]));
        assert_eq!(picture("colour", 1.0), Some(vec![5, 6, 7, 8]));
        assert_eq!(picture("cloth", 0.0), None);
    }

    #[test]
    fn poses_are_blended_between_frames_and_held_outside_them() {
        let bake = Bake::decode(encode(&sample()).expect("encodes")).expect("decodes");
        let blocks = bake.track("blocks").expect("a track");
        let half = bake.pose(blocks, 0, 0.5).expect("a pose");
        assert_eq!(half.position, [1.0, 0.0, 0.0]);
        let eighth = std::f32::consts::FRAC_PI_8;
        for (got, want) in half.rotation.iter().zip([0.0, 0.0, eighth.sin(), eighth.cos()]) {
            assert!((got - want).abs() < 1e-6, "the shortest way round: {:?}", half.rotation);
        }
        assert_eq!(bake.pose(blocks, 0, -4.0), bake.pose(blocks, 0, 0.0));
        assert_eq!(bake.pose(blocks, 0, 9.0), bake.pose(blocks, 0, 1.0));
        assert_eq!(bake.pose(blocks, 1, 0.5), None, "the second item starts at frame 1");
        let mut point = [0.0; 3];
        assert!(bake.values(bake.track("cloth").expect("a track"), 0, 0.25, &mut point));
        assert_eq!(point, [1.0, 2.0, 0.5]);
        let mut heat = [0.0];
        assert!(bake.values(bake.track("heat").expect("a track"), 0, 0.5, &mut heat));
        assert_eq!(heat, [2.0]);
    }

    #[test]
    fn a_truncated_another_version_or_altered_file_is_refused() {
        let bytes = encode(&sample()).expect("encodes");
        assert_eq!(refusal(bytes[..20].to_vec()), "not a bake file: it is too short");
        assert_eq!(refusal(bytes[..bytes.len() - 16].to_vec()), "the bake file is damaged: its hash does not match");
        let mut other = bytes.clone();
        other[4] = 2;
        assert_eq!(refusal(other), "the bake file is version 2; this build reads version 1");
        let mut flipped = bytes.clone();
        *flipped.last_mut().expect("bytes") ^= 1;
        assert_eq!(refusal(flipped), "the bake file is damaged: its hash does not match");
        let mut magic = bytes;
        magic[0] = b'X';
        assert_eq!(refusal(magic), "not a bake file: the first bytes are not SMBK");
    }

    #[test]
    fn a_header_that_points_outside_the_file_is_refused_even_with_a_good_hash() {
        let mut bytes = encode(&sample()).expect("encodes");
        bytes.truncate(bytes.len() - 64);
        let hash = *blake3::hash(&bytes[HEADER_AT..]).as_bytes();
        bytes[16..HEADER_AT].copy_from_slice(&hash);
        assert!(refusal(bytes).contains("outside the file"));
    }

    #[test]
    fn data_over_a_limit_or_of_the_wrong_length_is_not_written() {
        let refused = |change: &dyn Fn(&mut BakeData)| {
            let mut data = sample();
            change(&mut data);
            encode(&data).expect_err("refused").to_string()
        };
        assert_eq!(refused(&|data| data.frames = MAX_FRAMES + 1), "36001 frames: a bake holds 1 to 36000");
        assert_eq!(refused(&|data| data.tracks[1].items = 2), "track \"cloth\" holds 6 numbers, not 12");
        assert_eq!(refused(&|data| data.tracks[1].name = "blocks".to_owned()), "two tracks are named \"blocks\"");
        assert_eq!(
            refused(&|data| data.tracks[2].values = Values::Scalar { channels: 1, values: vec![1.0, f32::NAN] }),
            "track \"heat\" holds a number that is not finite"
        );
        assert_eq!(refused(&|data| data.events[0].a = Some(2)), "an event names item 2 of 2");
        assert_eq!(
            refused(&|data| {
                let cloth = &mut data.tracks[1];
                cloth.items = MAX_ITEMS;
                data.frames = MAX_FRAMES;
                data.tracks = vec![cloth.clone()];
            }),
            "41199 MiB of tracks is over the 512 MiB limit: lower the count or the duration"
        );
    }

    #[test]
    fn decode_file_and_decode_mmap_match_decode_and_reject_corruption() {
        let dir = std::env::temp_dir().join(format!("supermotion-bake-mmap-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("creates temp dir");

        let large_values = vec![42u8; (MMAP_THRESHOLD as usize) + 4096];
        let data = BakeData {
            kind: "lines".to_owned(),
            frames: 1,
            fps: 30.0,
            tracks: vec![track(
                "big",
                1,
                Values::Grid { width: large_values.len() as u32, height: 1, channels: 1, values: large_values },
            )],
            events: Vec::new(),
            event_kinds: Vec::new(),
            event_names: Vec::new(),
        };
        let bytes = encode(&data).expect("encodes large bake");
        assert!(bytes.len() as u64 >= MMAP_THRESHOLD);
        let path = dir.join("large.smbake");
        std::fs::write(&path, &bytes).expect("writes large bake");

        let from_vec = Bake::decode(bytes.clone()).expect("decodes vec");
        let from_file = Bake::decode_file(&path).expect("decodes file");
        let from_mmap = Bake::decode_mmap(&File::open(&path).expect("opens file")).expect("decodes mmap");
        assert_eq!(from_file.size(), from_vec.size());
        assert_eq!(from_mmap.size(), from_vec.size());
        assert_eq!(from_file.kind(), from_vec.kind());
        assert_eq!(from_file.frames(), from_vec.frames());
        assert_eq!(
            from_file.grid(from_file.track("big").expect("track"), 0, 0),
            from_vec.grid(from_vec.track("big").expect("track"), 0, 0)
        );
        assert_eq!(
            from_mmap.grid(from_mmap.track("big").expect("track"), 0, 0),
            from_vec.grid(from_vec.track("big").expect("track"), 0, 0)
        );

        let mut bad = bytes;
        *bad.last_mut().expect("bytes") ^= 1;
        let bad_path = dir.join("corrupt.smbake");
        std::fs::write(&bad_path, &bad).expect("writes corrupt bake");
        let err_vec = Bake::decode(bad).expect_err("refuses vec").to_string();
        let err_file = Bake::decode_file(&bad_path).expect_err("refuses file").to_string();
        let err_mmap =
            Bake::decode_mmap(&File::open(&bad_path).expect("opens corrupt")).expect_err("refuses mmap").to_string();
        assert_eq!(err_file, err_vec);
        assert_eq!(err_mmap, err_vec);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
