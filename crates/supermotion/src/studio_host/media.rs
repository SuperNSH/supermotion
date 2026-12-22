use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    thread,
};

use nsh_media::{Frame, FrameSize, MediaShape, VideoShape, encode_jpeg, encode_png, probe_shape, read_ffmpeg};
use nsh_scene::display::{AxisPosition, DisplayItem, DisplayList, ImageFit, ImageItem, Radii, Rect, Rgba, Size};
use serde_json::{Value, json};

use super::{
    cache::DiskCache,
    project::{Identity, Kind, kind_of_file},
    protocol::{HostError, Ticket, UNSUPPORTED},
};
use crate::{stage::lock, waveform::WavSamples};

const FORMAT: &str = "media-1";
const JPEG_QUALITY: u8 = 82;
const KEPT_SHAPES: usize = 512;
const MAX_IMAGE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SHEET_WIDTH: u32 = 8192;
const SEEKERS: usize = 6;
const POSTER_SECONDS: f64 = 3.0;
const CONTINUOUS_STEP_SECONDS: f64 = 0.5;
const KEYFRAME_STEP_SECONDS: f64 = 8.0;
const END_MARGIN_SECONDS: f64 = 0.05;

pub(super) struct Media {
    disk: Arc<DiskCache>,
    shapes: Mutex<BTreeMap<Identity, Arc<MediaShape>>>,
    evicted: Box<dyn Fn(Vec<PathBuf>) + Send + Sync>,
}

pub(super) struct Strip {
    pub(super) from: f64,
    pub(super) to: f64,
    pub(super) count: u32,
    pub(super) height: u32,
}

pub(super) struct Sheet {
    pub(super) image: PathBuf,
    pub(super) columns: u32,
    pub(super) width: u32,
    pub(super) height: u32,
}

struct Tile {
    width: u32,
    height: u32,
}

impl Tile {
    fn bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

impl Media {
    pub(super) fn new(disk: Arc<DiskCache>, evicted: Box<dyn Fn(Vec<PathBuf>) + Send + Sync>) -> Self {
        Self { disk, shapes: Mutex::default(), evicted }
    }

    pub(super) fn probe(&self, ticket: &Ticket, path: &Path) -> Result<Value, HostError> {
        let kind = known_kind(path)?;
        match kind {
            Kind::Captions | Kind::Font => Ok(json!({ "kind": kind.name() })),
            Kind::Image => {
                let bytes = image_bytes(path)?;
                let (width, height) = image_size(path, &bytes)?;
                Ok(
                    json!({ "kind": kind.name(), "width": width, "height": height, "hasAlpha": image_has_alpha(&bytes) }),
                )
            }
            Kind::Video | Kind::Audio => match self.shape(ticket, path) {
                Ok(shape) => Ok(shape_json(&shape)),
                Err(error) => match WavSamples::open(path) {
                    Ok(wav) => {
                        let seconds = wav.frames as f64 / f64::from(wav.rate);
                        Ok(json!({ "kind": "audio", "seconds": seconds, "hasAudio": true }))
                    }
                    Err(_) => Err(error),
                },
            },
        }
    }

    pub(super) fn thumbnail(&self, ticket: &Ticket, path: &Path, side: u32) -> Result<PathBuf, HostError> {
        let kind = known_kind(path)?;
        let file = Identity::of(path)?;
        let key = file.key(&format!("{FORMAT} thumbnail {side}"));
        if let Some(found) = self.find(&key) {
            return Ok(found);
        }
        let (frame, has_alpha) = match kind {
            Kind::Image => paint_image(path, side)?,
            Kind::Video => {
                let shape = self.shape(ticket, path)?;
                let video = video_of(&shape, path)?;
                let tile = fit_within(video.width, video.height, side);
                let at = shape.seconds.map_or(0.0, |seconds| (seconds * 0.1).min(POSTER_SECONDS));
                let picture = match seek(ticket, path, video, at, &tile, false)? {
                    Some(picture) => picture,
                    None => first_picture(ticket, path, video, &tile)?,
                };
                (Frame::new(FrameSize::new(tile.width, tile.height), picture)?, video.has_alpha)
            }
            Kind::Audio | Kind::Captions | Kind::Font => {
                return Err(HostError::new(UNSUPPORTED, format!("a {} file has no thumbnail", kind.name())));
            }
        };
        self.keep(&key, &frame, has_alpha)
    }

    pub(super) fn filmstrip(&self, ticket: &Ticket, path: &Path, strip: &Strip) -> Result<Sheet, HostError> {
        if known_kind(path)? != Kind::Video {
            return Err(HostError::new(UNSUPPORTED, "only a video has a filmstrip"));
        }
        let file = Identity::of(path)?;
        let shape = self.shape(ticket, path)?;
        let video = video_of(&shape, path)?;
        let scaled = f64::from(video.width) * f64::from(strip.height) / f64::from(video.height);
        let tile = Tile { width: (scaled.round() as u32).clamp(1, MAX_SHEET_WIDTH), height: strip.height };
        let columns = (MAX_SHEET_WIDTH / tile.width).clamp(1, strip.count);
        let key = file.key(&format!(
            "{FORMAT} filmstrip {:x} {:x} {} {}",
            strip.from.to_bits(),
            strip.to.to_bits(),
            strip.count,
            strip.height
        ));
        let image = match self.find(&key) {
            Some(found) => found,
            None => {
                let tiles = read_tiles(ticket, path, &shape, video, strip, &tile)?;
                self.keep(&key, &sheet(&tiles, columns, &tile)?, video.has_alpha)?
            }
        };
        Ok(Sheet { image, columns, width: tile.width, height: tile.height })
    }

    fn shape(&self, ticket: &Ticket, path: &Path) -> Result<Arc<MediaShape>, HostError> {
        let file = Identity::of(path)?;
        if let Some(shape) = lock(&self.shapes).get(&file) {
            return Ok(shape.clone());
        }
        let shape = Arc::new(probe_shape(path, &ticket.children)?);
        let mut shapes = lock(&self.shapes);
        if shapes.len() >= KEPT_SHAPES {
            shapes.clear();
        }
        shapes.insert(file, shape.clone());
        Ok(shape)
    }

    fn find(&self, key: &str) -> Option<PathBuf> {
        ["jpg", "png"].iter().find_map(|extension| self.disk.find(&format!("{key}.{extension}")))
    }

    fn keep(&self, key: &str, frame: &Frame, has_alpha: bool) -> Result<PathBuf, HostError> {
        let (bytes, extension) =
            if has_alpha { (encode_png(frame)?, "png") } else { (encode_jpeg(frame, JPEG_QUALITY)?, "jpg") };
        let stored = self.disk.store(&format!("{key}.{extension}"), &bytes)?;
        (self.evicted)(stored.evicted);
        Ok(stored.path)
    }
}

fn known_kind(path: &Path) -> Result<Kind, HostError> {
    kind_of_file(path).ok_or_else(|| HostError::new(UNSUPPORTED, format!("{} is not a media file", path.display())))
}

fn video_of<'a>(shape: &'a MediaShape, path: &Path) -> Result<&'a VideoShape, HostError> {
    shape.video.as_ref().ok_or_else(|| HostError::new(UNSUPPORTED, format!("{} has no picture", path.display())))
}

fn shape_json(shape: &MediaShape) -> Value {
    let mut body = json!({ "kind": if shape.video.is_some() { "video" } else { "audio" } });
    body["hasAudio"] = json!(shape.audio.is_some());
    if let Some(seconds) = shape.seconds {
        body["seconds"] = json!(seconds);
    }
    if let Some(video) = &shape.video {
        body["width"] = json!(video.width);
        body["height"] = json!(video.height);
        body["hasAlpha"] = json!(video.has_alpha);
        if let Some(fps) = video.fps {
            body["fps"] = json!(fps);
        }
    }
    body
}

fn image_bytes(path: &Path) -> Result<Vec<u8>, HostError> {
    let failed = |error| HostError::io(path.display(), error);
    if std::fs::metadata(path).map_err(failed)?.len() > MAX_IMAGE_BYTES {
        return Err(HostError::new(UNSUPPORTED, format!("{} is too large for an image", path.display())));
    }
    std::fs::read(path).map_err(failed)
}

fn image_size(path: &Path, bytes: &[u8]) -> Result<(u32, u32), HostError> {
    nsh_core::picker::image_size(bytes)
        .map(|size| (size.width.0.max(0) as u32, size.height.0.max(0) as u32))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .ok_or_else(|| HostError::new(UNSUPPORTED, format!("{} is not an image that can be read", path.display())))
}

fn image_has_alpha(bytes: &[u8]) -> bool {
    let holds = |marker: &[u8]| bytes.windows(marker.len()).any(|window| window == marker);
    if bytes.starts_with(b"\x89PNG") {
        return bytes.get(25).is_some_and(|color| matches!(color, 4 | 6)) || holds(b"tRNS");
    }
    if bytes.starts_with(b"RIFF") {
        return match bytes.get(12..16) {
            Some(b"VP8X") => bytes.get(20).is_some_and(|flags| flags & 0x10 != 0),
            Some(b"VP8L") => bytes.get(24).is_some_and(|bits| bits & 0x10 != 0),
            _ => false,
        };
    }
    bytes.starts_with(b"GIF8") && bytes.windows(4).any(|block| block[..3] == [0x21, 0xf9, 0x04] && block[3] & 1 == 1)
}

fn fit_within(width: u32, height: u32, side: u32) -> Tile {
    let scale = (f64::from(side) / f64::from(width.max(height))).min(1.0);
    let scaled = |length: u32| (f64::from(length) * scale).round().max(1.0) as u32;
    Tile { width: scaled(width), height: scaled(height) }
}

fn paint_image(path: &Path, side: u32) -> Result<(Frame, bool), HostError> {
    let bytes = image_bytes(path)?;
    let (width, height) = image_size(path, &bytes)?;
    let has_alpha = image_has_alpha(&bytes);
    let tile = fit_within(width, height, side);
    let size = Size::new(tile.width as f32, tile.height as f32);
    let natural = Size::new(width as f32, height as f32);
    let mut list = DisplayList::new(size, 1.0, Rgba::TRANSPARENT);
    list.push(DisplayItem::Image(Box::new(ImageItem {
        pixelated: false,
        rect: Rect::new(0.0, 0.0, size.width, size.height),
        radii: Radii::default(),
        key: path.to_string_lossy().into(),
        data: Some(bytes.into()),
        fit: ImageFit::Stretch,
        natural_size: Some(natural),
        position_x: AxisPosition::CENTER,
        position_y: AxisPosition::CENTER,
        opacity: 1.0,
        tint: None,
        blur: 0.0,
        pixels: None,
    })));
    let mut pixels = vec![0; tile.bytes()];
    let mut painter = nsh_render::Painter::new();
    let unreadable = |error: nsh_render::RenderError| HostError::new(UNSUPPORTED, error.to_string());
    if let Some(error) = painter.preload(&list).pop() {
        return Err(unreadable(error));
    }
    painter.paint(&list, &mut pixels).map_err(unreadable)?;
    Ok((Frame::new(FrameSize::new(tile.width, tile.height), pixels)?, has_alpha))
}

fn read_pictures(
    ticket: &Ticket,
    path: &Path,
    video: &VideoShape,
    input: &[String],
    output: &[String],
    limit: usize,
) -> Result<Vec<u8>, HostError> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    args.extend(video.decoder_arguments().iter().map(Into::into));
    args.extend(input.iter().map(Into::into));
    args.extend(["-i".into(), path.as_os_str().to_owned()]);
    args.extend(["-map".into(), format!("0:{}", video.stream).into()]);
    args.extend(output.iter().map(Into::into));
    args.extend(["-f", "rawvideo", "-pix_fmt", "rgba", "-"].map(Into::into));
    let mut pixels = Vec::new();
    let read = read_ffmpeg(args, &ticket.children, |bytes| {
        pixels.extend_from_slice(&bytes[..bytes.len().min(limit.saturating_sub(pixels.len()))]);
        true
    });
    ticket.ensure_running()?;
    read?;
    Ok(pixels)
}

fn seek(
    ticket: &Ticket,
    path: &Path,
    video: &VideoShape,
    at: f64,
    tile: &Tile,
    keyframes: bool,
) -> Result<Option<Vec<u8>>, HostError> {
    let mut input: Vec<String> = vec!["-threads".into(), "2".into()];
    if keyframes {
        input.extend(["-skip_frame", "nokey", "-noaccurate_seek"].map(Into::into));
    }
    input.extend(["-ss".into(), format!("{at:.6}")]);
    let filter = video.thumbnail_filter(tile.width, tile.height);
    let output = ["-frames:v".into(), "1".into(), "-vf".into(), filter];
    let pixels = read_pictures(ticket, path, video, &input, &output, tile.bytes())?;
    Ok((pixels.len() == tile.bytes()).then_some(pixels))
}

fn first_picture(ticket: &Ticket, path: &Path, video: &VideoShape, tile: &Tile) -> Result<Vec<u8>, HostError> {
    seek(ticket, path, video, 0.0, tile, false)?
        .ok_or_else(|| HostError::new(UNSUPPORTED, format!("{} has no picture that can be read", path.display())))
}

fn read_tiles(
    ticket: &Ticket,
    path: &Path,
    shape: &MediaShape,
    video: &VideoShape,
    strip: &Strip,
    tile: &Tile,
) -> Result<Vec<Vec<u8>>, HostError> {
    let step = (strip.to - strip.from) / f64::from(strip.count);
    let last = shape.seconds.map_or(f64::MAX, |seconds| (seconds - END_MARGIN_SECONDS).max(0.0));
    let times: Vec<f64> =
        (0..strip.count).map(|index| (strip.from + (f64::from(index) + 0.5) * step).clamp(0.0, last)).collect();
    let mut tiles = if step <= CONTINUOUS_STEP_SECONDS && strip.count > 1 {
        run_of_tiles(ticket, path, video, times[0], step, strip.count, tile)?
    } else {
        sought_tiles(ticket, path, video, &times, tile, step >= KEYFRAME_STEP_SECONDS)?
    };
    let fallback = match tiles.iter().flatten().next() {
        Some(first) => first.clone(),
        None => first_picture(ticket, path, video, tile)?,
    };
    let mut shown = fallback;
    Ok(tiles
        .drain(..)
        .map(|tile| {
            if let Some(tile) = tile {
                shown = tile;
            }
            shown.clone()
        })
        .collect())
}

fn run_of_tiles(
    ticket: &Ticket,
    path: &Path,
    video: &VideoShape,
    from: f64,
    step: f64,
    count: u32,
    tile: &Tile,
) -> Result<Vec<Option<Vec<u8>>>, HostError> {
    let input = ["-ss".into(), format!("{from:.6}")];
    let every = format!("fps=fps={:.6}:start_time=0:round=up", 1.0 / step);
    let filter = format!("{every},{}", video.thumbnail_filter(tile.width, tile.height));
    let output = ["-frames:v".into(), count.to_string(), "-vf".into(), filter];
    let pixels = read_pictures(ticket, path, video, &input, &output, tile.bytes() * count as usize)?;
    let mut tiles: Vec<Option<Vec<u8>>> =
        pixels.chunks_exact(tile.bytes()).map(|picture| Some(picture.to_vec())).collect();
    tiles.resize(count as usize, None);
    Ok(tiles)
}

fn sought_tiles(
    ticket: &Ticket,
    path: &Path,
    video: &VideoShape,
    times: &[f64],
    tile: &Tile,
    keyframes: bool,
) -> Result<Vec<Option<Vec<u8>>>, HostError> {
    type Sought = Result<Option<Vec<u8>>, HostError>;
    let next = AtomicU32::new(0);
    let done = AtomicU32::new(0);
    let found: Mutex<BTreeMap<u32, Sought>> = Mutex::default();
    thread::scope(|scope| {
        for _ in 0..SEEKERS.min(times.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(at) = times.get(index as usize).filter(|_| !ticket.is_cancelled()) else { return };
                    let sought = seek(ticket, path, video, *at, tile, keyframes);
                    if sought.is_err() {
                        next.fetch_max(times.len() as u32, Ordering::Relaxed);
                    }
                    lock(&found).insert(index, sought);
                    ticket.progress(u64::from(done.fetch_add(1, Ordering::Relaxed) + 1), times.len() as u64);
                }
            });
        }
    });
    ticket.ensure_running()?;
    let found = found.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    found.into_values().collect()
}

fn sheet(tiles: &[Vec<u8>], columns: u32, tile: &Tile) -> Result<Frame, HostError> {
    let columns = columns as usize;
    let rows = tiles.len().div_ceil(columns);
    let stride = tile.width as usize * 4;
    let line = stride * columns;
    let mut pixels = vec![0; line * tile.height as usize * rows];
    for (index, picture) in tiles.iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        for (y, source) in picture.chunks_exact(stride).enumerate() {
            let at = (row * tile.height as usize + y) * line + column * stride;
            pixels[at..at + stride].copy_from_slice(source);
        }
    }
    let size = FrameSize::new(tile.width * columns as u32, tile.height * rows as u32);
    Ok(Frame::new(size, pixels)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_places_its_tiles_row_by_row() {
        let tile = Tile { width: 2, height: 1 };
        let tiles: Vec<Vec<u8>> = (1..=3u8).map(|value| vec![value; tile.bytes()]).collect();
        let frame = sheet(&tiles, 2, &tile).unwrap();
        let firsts: Vec<u8> = frame.data().as_chunks::<8>().0.iter().map(|tile| tile[0]).collect();
        assert_eq!(firsts, [1, 2, 3, 0]);
    }

    #[test]
    fn a_thumbnail_is_never_larger_than_its_image() {
        let size = |width, height, side| {
            let tile = fit_within(width, height, side);
            (tile.width, tile.height)
        };
        assert_eq!(size(1920, 1080, 320), (320, 180));
        assert_eq!(size(100, 50, 320), (100, 50));
        assert_eq!(size(4000, 1, 320), (320, 1));
    }
}
