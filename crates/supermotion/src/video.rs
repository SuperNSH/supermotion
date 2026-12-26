use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use nsh_media::{DecoderKill, Decoders, ToneMapping, VideoSource, View};
use nsh_scene::{
    DisplayItem, DisplayList,
    display::{Affine, ImageFit, Pixels, Size},
};

use crate::{Error, assets::AssetResolver, render::resolve_media};

#[cfg(test)]
use nsh_media::HARD_DECODER_CAP;
use nsh_scene::display::ImageItem;
#[cfg(test)]
use nsh_scene::display::{AxisPosition, Matrix, Radii, Rect, Rgba};

pub(crate) const CARRIER: &str = "asset:/.supermotion-video/";

pub(crate) const MAX_DECODERS: usize = 6;

struct Probed {
    source: VideoSource,
    len: u64,
    mtime: Option<SystemTime>,
}

type ResolvedFrame = (Arc<str>, Size, Arc<Pixels>);
type Resolved = HashMap<(PathBuf, usize, View), ResolvedFrame>;

#[derive(Clone, Copy)]
struct Placement {
    x: (f32, f32),
    y: (f32, f32),
}

impl Placement {
    const IDENTITY: Self = Self { x: (1.0, 0.0), y: (0.0, 1.0) };

    fn then(self, inner: Affine) -> Self {
        let along = |x: f32, y: f32| (self.x.0 * x + self.y.0 * y, self.x.1 * x + self.y.1 * y);
        Self { x: along(inner.scale_x, inner.skew_y), y: along(inner.skew_x, inner.scale_y) }
    }

    fn largest_scale(self) -> f32 {
        let (a, b, c, d) = (self.x.0, self.x.1, self.y.0, self.y.1);
        0.5 * ((a + d).hypot(b - c) + (a - d).hypot(b + c))
    }
}

struct PlacementStack {
    current: Option<Placement>,
    saved: Vec<Option<Placement>>,
}

impl PlacementStack {
    fn new() -> Self {
        Self { current: Some(Placement::IDENTITY), saved: Vec::new() }
    }

    fn step(&mut self, item: &DisplayItem) {
        match item {
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. } => self.saved.push(self.current),
            DisplayItem::SaveLayerShader { .. } => {
                self.saved.push(self.current);
                self.current = None;
            }
            DisplayItem::Restore | DisplayItem::RestoreLayer => self.current = self.saved.pop().flatten(),
            DisplayItem::Concat(matrix) => {
                self.current = self.current.zip(matrix.affine()).map(|(placement, inner)| placement.then(inner));
            }
            _ => {}
        }
    }
}

fn fitted_scale(image: &ImageItem, natural: Size) -> f32 {
    let (across, down) = (image.rect.width / natural.width, image.rect.height / natural.height);
    match image.fit {
        ImageFit::Stretch | ImageFit::Cover => across.max(down),
        ImageFit::Contain => across.min(down),
        ImageFit::Center => 1.0,
        ImageFit::ScaleDown => across.min(down).min(1.0),
    }
}

pub(crate) struct VideoFrames {
    assets: AssetResolver,
    decoders: Decoders,
    sources: HashMap<PathBuf, Probed>,
    resolved: Resolved,
}

impl VideoFrames {
    pub(crate) fn new(assets: AssetResolver, killer: DecoderKill) -> Self {
        Self {
            assets,
            decoders: Decoders::new(killer, MAX_DECODERS),
            sources: HashMap::new(),
            resolved: HashMap::new(),
        }
    }

    pub(crate) fn has_audio(&mut self, src: &str) -> Result<bool, Error> {
        let path = resolve_media(src, &self.assets, "video")?;
        Ok(probe(&mut self.sources, &mut self.decoders, &mut self.resolved, &path)?.source.info().has_audio)
    }

    pub(crate) fn seconds(&mut self, src: &str) -> Result<Option<f64>, Error> {
        let path = resolve_media(src, &self.assets, "video")?;
        Ok(probe(&mut self.sources, &mut self.decoders, &mut self.resolved, &path)?.source.info().duration())
    }

    pub(crate) fn resolve(&mut self, list: &mut DisplayList) -> Result<(), Error> {
        let mut failure = None;
        let mut placements = PlacementStack::new();
        list.visit_top_and_nested_mut(&mut |item, nested| {
            if !nested {
                placements.step(item);
            }
            let placement = placements.current.filter(|_| !nested);
            if let DisplayItem::Image(image) = item
                && failure.is_none()
                && let Err(error) = self.resolve_image(image, placement)
            {
                failure = Some(error);
            }
        });
        failure.map_or(Ok(()), Err)
    }

    pub(crate) fn end_pass(&mut self) {
        self.resolved.clear();
        self.decoders.end_pass();
    }

    pub(crate) fn decode_at(&mut self, src: &str, time_s: f64) -> Result<ResolvedFrame, Error> {
        self.decode_view(src, time_s, ToneMapping::Auto, |_| None)
    }

    fn decode_view(
        &mut self,
        src: &str,
        time_s: f64,
        tone: ToneMapping,
        drawn_scale: impl FnOnce(Size) -> Option<f32>,
    ) -> Result<ResolvedFrame, Error> {
        if !time_s.is_finite() || time_s < 0.0 {
            return Err(Error::invalid(format!("video time must be a finite number >= 0, got {time_s}")));
        }
        let path = resolve_media(src, &self.assets, "video")?;
        let probed = probe(&mut self.sources, &mut self.decoders, &mut self.resolved, &path)?;
        let index = probed.source.frame_index(time_s);
        let info = probed.source.info();
        let natural = Size::new(info.width as f32, info.height as f32);
        let level = drawn_scale(natural).map_or(0, |scale| probed.source.level_for(scale));
        let view = View { level, tone };
        let cache_key = (path.clone(), index, view);
        if let Some((key, natural, pixels)) = self.resolved.get(&cache_key) {
            return Ok((Arc::clone(key), *natural, Arc::clone(pixels)));
        }
        let picture = self.decoders.picture(&probed.source, index, view)?;
        let mtime = probed.mtime.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
        let toned = tone_tag(tone).map_or_else(String::new, |tag| format!("-{tag}"));
        let key: Arc<str> = Arc::from(format!(
            "supermotion-video:{}#{index}/{level}{toned}@{}-{}",
            path.display(),
            probed.len,
            mtime.map_or(0, |time| time.as_nanos())
        ));
        let (width, height) = (picture.width(), picture.height());
        let pixels = Arc::new(Pixels { width, height, rgba: Arc::clone(picture.rgba()).into(), premultiplied: false });
        self.resolved.insert(cache_key, (Arc::clone(&key), natural, Arc::clone(&pixels)));
        Ok((key, natural, pixels))
    }

    fn resolve_image(&mut self, image: &mut ImageItem, placement: Option<Placement>) -> Result<(), Error> {
        let Some(carrier) = image.key.strip_prefix(CARRIER).map(str::to_owned) else {
            return Ok(());
        };
        if image.rect.width <= 0.0 || image.rect.height <= 0.0 {
            image.key = Arc::from("supermotion-video:unseen");
            image.pixels =
                Some(Arc::new(Pixels { width: 1, height: 1, rgba: Arc::new(vec![0; 4]).into(), premultiplied: false }));
            return Ok(());
        }
        let Carrier { micros, tone, src } = parse_carrier(&carrier)?;
        let (key, natural, pixels) = self.decode_view(&src, (micros as f64 + 0.5) / 1e6, tone, |natural| {
            Some(placement?.largest_scale() * fitted_scale(image, natural))
        })?;
        image.key = key;
        image.natural_size = Some(natural);
        image.pixels = Some(pixels);
        Ok(())
    }
}

fn probe<'a>(
    sources: &'a mut HashMap<PathBuf, Probed>,
    decoders: &mut Decoders,
    resolved: &mut Resolved,
    path: &Path,
) -> Result<&'a Probed, Error> {
    let metadata =
        std::fs::metadata(path).map_err(|error| Error::io(format!("reading video {}", path.display()), error))?;
    let (len, mtime) = (metadata.len(), metadata.modified().ok());
    let current = sources.get(path).is_some_and(|probed| probed.len == len && probed.mtime == mtime);
    if !current {
        decoders.forget(path);
        resolved.retain(|(cached_path, _, _), _| cached_path != path);
        let source = VideoSource::open(path, &decoders.killer())?;
        sources.insert(path.to_path_buf(), Probed { source, len, mtime });
    }
    Ok(&sources[path])
}

fn tone_tag(tone: ToneMapping) -> Option<&'static str> {
    match tone {
        ToneMapping::Auto => None,
        ToneMapping::None => Some("plain"),
        ToneMapping::Aces => Some("aces"),
        ToneMapping::Neutral => Some("neutral"),
    }
}

pub(crate) fn carrier_key(micros: u64, tone: ToneMapping, src: &str) -> String {
    let toned = tone_tag(tone).map_or_else(String::new, |tag| format!(".{tag}"));
    let mut key = format!("{CARRIER}{micros}{toned}/");
    for byte in src.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.') {
            key.push(char::from(byte));
        } else {
            key.push_str(&format!("~{byte:02X}"));
        }
    }
    key
}

struct Carrier {
    micros: u64,
    tone: ToneMapping,
    src: String,
}

fn parse_carrier(rest: &str) -> Result<Carrier, Error> {
    let (time, escaped) =
        rest.split_once('/').ok_or_else(|| Error::invalid("a <Video> picture has no source after its time"))?;
    let (micros, tone) = [ToneMapping::None, ToneMapping::Aces, ToneMapping::Neutral]
        .into_iter()
        .find_map(|tone| Some((time.strip_suffix(tone_tag(tone)?)?.strip_suffix('.')?, tone)))
        .unwrap_or((time, ToneMapping::Auto));
    let micros =
        micros.parse::<u64>().map_err(|_| Error::invalid("a <Video> picture has no time in whole microseconds"))?;
    let src = unescape(escaped)?;
    if src.is_empty() {
        return Err(Error::invalid("a <Video> picture has no src"));
    }
    Ok(Carrier { micros, tone, src })
}

pub(crate) fn unescape(escaped: &str) -> Result<String, Error> {
    let encoded = escaped.replace('~', "%");
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes
                .get(at + 1..at + 3)
                .and_then(|pair| std::str::from_utf8(pair).ok())
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| Error::invalid("a <Video> source has a bad percent escape"))?;
            out.push(hex);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| Error::invalid("a <Video> source is not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESCAPED: &str = "asset~3A~2Fa~20b~7Ec~2F~C3~BC.mp4";

    #[test]
    fn a_carrier_names_its_time_and_its_source() {
        let mapped = parse_carrier(&format!("1500000/{ESCAPED}")).unwrap();
        assert_eq!((mapped.micros, mapped.tone), (1_500_000, ToneMapping::Auto));
        assert_eq!(mapped.src, "asset:/a b~c/ü.mp4");
        let plain = parse_carrier(&format!("1500000.plain/{ESCAPED}")).unwrap();
        assert_eq!((plain.micros, plain.tone), (1_500_000, ToneMapping::None));
    }

    #[test]
    fn a_source_escape_is_read_back_exactly() {
        assert_eq!(unescape(ESCAPED).unwrap(), "asset:/a b~c/ü.mp4");
        assert_eq!(unescape("clip.mov").unwrap(), "clip.mov");
        assert!(unescape("bad~zz").is_err(), "a percent escape needs two hex digits");
    }

    #[test]
    fn a_carrier_without_a_time_or_a_source_is_rejected() {
        assert!(parse_carrier(&format!("x/{ESCAPED}")).is_err());
        assert!(parse_carrier("1500000").is_err());
        assert!(parse_carrier("1500000/").is_err());
    }

    fn carrier_item(name: &str, micros: u64) -> DisplayItem {
        DisplayItem::Image(Box::new(ImageItem {
            rect: Rect::new(0.0, 0.0, 64.0, 48.0),
            radii: Radii::default(),
            key: Arc::from(format!("{CARRIER}{micros}/{name}")),
            data: None,
            fit: ImageFit::Contain,
            natural_size: None,
            position_x: AxisPosition::CENTER,
            position_y: AxisPosition::CENTER,
            opacity: 1.0,
            tint: None,
            blur: 0.0,
            pixelated: false,
            pixels: None,
        }))
    }

    fn carrier_item_empty(name: &str, micros: u64) -> DisplayItem {
        let mut item = carrier_item(name, micros);
        if let DisplayItem::Image(image) = &mut item {
            image.rect = Rect::new(0.0, 0.0, 0.0, 48.0);
        }
        item
    }

    fn clip_copies(dir: &Path, count: usize) -> Option<Vec<String>> {
        let clip = dir.join("clip.mov");
        let status = std::process::Command::new(nsh_media::ffmpeg_binary())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=30:duration=1", "-c:v", "qtrle"])
            .arg(&clip)
            .status();
        if !status.is_ok_and(|status| status.success()) {
            eprintln!("skipping: ffmpeg is not available");
            return None;
        }
        Some(
            (0..count)
                .map(|index| {
                    let name = format!("copy-{index}.mov");
                    std::fs::copy(&clip, dir.join(&name)).unwrap();
                    name
                })
                .collect(),
        )
    }

    #[test]
    fn clips_of_one_frame_keep_their_decoders_up_to_the_hard_cap() {
        let dir = tempfile::tempdir().unwrap();
        let Some(names) = clip_copies(dir.path(), 30) else {
            return;
        };
        let killer = DecoderKill::default();
        let mut videos = VideoFrames::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"), killer.clone());
        for frame in 0..2u64 {
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            for name in &names {
                list.push(carrier_item(name, frame * 33_333));
            }
            videos.resolve(&mut list).unwrap();
            videos.end_pass();
            assert!(killer.running() <= HARD_DECODER_CAP, "{} decoders run", killer.running());
            let shown =
                list.items().iter().filter(|item| matches!(item, DisplayItem::Image(i) if i.pixels.is_some())).count();
            assert_eq!(shown, 30, "every clip shows its frame");
        }
        drop(videos);
        assert_eq!(killer.running(), 0, "no decoder outlives the render");
    }

    #[test]
    fn an_invisible_item_gets_a_transparent_picture_and_its_clip_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        list.push(carrier_item_empty("missing.mov", 0));
        let mut videos =
            VideoFrames::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"), DecoderKill::default());
        videos.resolve(&mut list).expect("an invisible item is not an error");
        let DisplayItem::Image(image) = &list.items()[0] else {
            panic!("an image");
        };
        let pixels = image.pixels.as_ref().expect("a picture");
        assert_eq!(
            (pixels.width, pixels.height, pixels.rgba.load().expect("bytes").as_slice()),
            (1, 1, &[0u8, 0, 0, 0][..])
        );

        let mut visible = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        visible.push(carrier_item("missing.mov", 0));
        assert!(videos.resolve(&mut visible).is_err(), "a visible item of a missing clip is an error");
    }

    fn half(scale: f32) -> DisplayItem {
        let mut matrix = Matrix::IDENTITY;
        (matrix.0[0], matrix.0[5]) = (scale, scale);
        DisplayItem::Concat(Box::new(matrix))
    }

    #[test]
    fn a_clip_is_developed_at_the_size_it_is_drawn_at() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("big.mp4");
        let made = std::process::Command::new(nsh_media::ffmpeg_binary())
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x960:r=30:d=0.2"])
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let mut videos =
            VideoFrames::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"), DecoderKill::default());
        let mut list = DisplayList::new(Size::new(640.0, 480.0), 1.0, Rgba::BLACK);
        let drawn = |width: f32| {
            let mut item = carrier_item("big.mp4", 0);
            if let DisplayItem::Image(image) = &mut item {
                image.rect = Rect::new(0.0, 0.0, width, width * 0.75);
            }
            item
        };
        list.push(drawn(1280.0));
        list.push(drawn(700.0));
        list.push(drawn(640.0));
        list.push(DisplayItem::Save);
        list.push(half(0.5));
        list.push(drawn(640.0));
        list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
        list.push(half(0.5));
        list.push(drawn(640.0));
        list.push(DisplayItem::Restore);
        list.push(drawn(640.0));
        list.push(DisplayItem::Restore);
        list.push(drawn(640.0));
        videos.resolve(&mut list).unwrap();
        let widths: Vec<u32> = list
            .items()
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Image(image) => {
                    assert_eq!(image.natural_size, Some(Size::new(1280.0, 960.0)), "the layout sees the clip's size");
                    image.pixels.as_ref().map(|pixels| pixels.width)
                }
                _ => None,
            })
            .collect();
        assert_eq!(widths, [1280, 1280, 640, 320, 160, 320, 640]);
    }

    #[test]
    fn two_video_items_at_the_same_frame_share_one_pixels_arc() {
        let dir = tempfile::tempdir().unwrap();
        let Some(names) = clip_copies(dir.path(), 1) else {
            return;
        };
        let mut videos =
            VideoFrames::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"), DecoderKill::default());
        let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        list.push(carrier_item(&names[0], 0));
        list.push(carrier_item(&names[0], 0));
        videos.resolve(&mut list).unwrap();
        let DisplayItem::Image(first) = &list.items()[0] else {
            panic!("first image");
        };
        let DisplayItem::Image(second) = &list.items()[1] else {
            panic!("second image");
        };
        let p1 = first.pixels.as_ref().expect("first pixels");
        let p2 = second.pixels.as_ref().expect("second pixels");
        assert!(Arc::ptr_eq(p1, p2), "duplicate video items on one frame share the same Pixels allocation");
    }

    #[test]
    fn mid_pass_disk_change_evicts_cached_video_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("swap.mov");
        let make_color = |color: &str, dur: &str, out: &Path| -> bool {
            std::process::Command::new(nsh_media::ffmpeg_binary())
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=c={color}:s=64x48:r=30:d={dur}"),
                    "-c:v",
                    "qtrle",
                ])
                .arg(out)
                .status()
                .is_ok_and(|status| status.success())
        };
        if !make_color("red", "0.2", &clip) {
            return;
        }
        let mut videos =
            VideoFrames::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"), DecoderKill::default());
        let mut first_list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        first_list.push(carrier_item("swap.mov", 0));
        videos.resolve(&mut first_list).unwrap();
        let DisplayItem::Image(first) = &first_list.items()[0] else {
            panic!("first image");
        };
        let red_bytes = first.pixels.as_ref().unwrap().rgba.load().unwrap().clone();
        assert!(red_bytes[0] > 200 && red_bytes[2] < 30, "first resolve is red");

        assert!(make_color("blue", "0.5", &clip));
        let mut second_list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        second_list.push(carrier_item("swap.mov", 0));
        videos.resolve(&mut second_list).unwrap();
        let DisplayItem::Image(second) = &second_list.items()[0] else {
            panic!("second image");
        };
        let blue_bytes = second.pixels.as_ref().unwrap().rgba.load().unwrap();
        assert!(blue_bytes[2] > 200 && blue_bytes[0] < 30, "mid-pass replaced file resolves new blue pixels");
    }
}
