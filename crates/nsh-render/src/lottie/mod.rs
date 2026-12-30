mod archive;
mod draw;
mod effects;
mod eval;
mod expression;
mod geometry;
mod json;
mod overrides;
mod paint;
mod parse;
mod shapes;
mod text;
mod three;
mod value;

use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex, PoisonError, Weak},
};

use nsh_scene::display::Pixels;
use rustc_hash::FxHashMap;
use serde_json::Value;
use skia_safe::{AlphaType, Color, ColorType, Image, ImageInfo, surfaces::raster_n32_premul};

pub use self::overrides::{LottieOverrides, LottieTheme};
use self::{
    archive::{Bundle, is_archive},
    draw::Painter,
    eval::Cx,
    expression::Program,
    geometry::Mat,
    json::{Object, number_of, positive_of, rec_of},
    parse::{Comp, Reader, join_path, modernize},
    text::FontBook,
};
use crate::{
    fonts::FontRegistry,
    painter::{SkiaImageContext, SkiaImageSource},
};

const MAX_SOURCE_BYTES: usize = 32 << 20;
const MAX_CANVAS_DIM: u32 = 8192;
const FIRST_PRUNE: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct LottieMarker {
    pub name: String,
    pub frame: f64,
    pub duration_in_frames: f64,
}

#[derive(Clone, Debug)]
pub struct LottieInfo {
    pub width: f64,
    pub height: f64,
    pub fps: f64,
    pub frames: f64,
    pub duration: f64,
    pub markers: Vec<LottieMarker>,
    pub animations: Vec<String>,
    pub themes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LottieDirection {
    Forward,
    Reverse,
    Alternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LottieLoop {
    Once,
    Times(u32),
    Forever,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LottieResizeMode {
    Contain,
    Cover,
    Fill,
    None,
}

#[derive(Clone, Debug)]
pub struct LottieOptions {
    pub playback_rate: f64,
    pub looped: LottieLoop,
    pub direction: LottieDirection,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub marker: Option<String>,
    pub resize_mode: LottieResizeMode,
    pub colors: BTreeMap<String, [f32; 4]>,
}

impl Default for LottieOptions {
    fn default() -> Self {
        Self {
            playback_rate: 1.0,
            looped: LottieLoop::Once,
            direction: LottieDirection::Forward,
            from: None,
            to: None,
            marker: None,
            resize_mode: LottieResizeMode::Contain,
            colors: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct LottieScene {
    pub animation: Arc<LottieAnimation>,
    pub frame: f64,
    pub fps: f64,
    pub options: LottieOptions,
    pub pixel_size: (u32, u32),
    pub font_version: u32,
}

pub struct LottieAnimation {
    fps: f64,
    in_point: f64,
    out_point: f64,
    width: f64,
    height: f64,
    markers: Vec<LottieMarker>,
    root: Comp,
    program: Option<Arc<Program>>,
    fonts: FontBook,
    hash: String,
}

impl LottieAnimation {
    pub fn font_version(&self) -> u32 {
        self.fonts.version()
    }

    fn frames(&self) -> f64 {
        self.out_point - self.in_point
    }

    fn marker_range(&self, name: &str) -> Result<(f64, f64), String> {
        let Some(marker) = self.markers.iter().find(|marker| marker.name == name) else {
            let known: Vec<&str> = self.markers.iter().map(|marker| marker.name.as_str()).collect();
            let known = if known.is_empty() { "none".to_owned() } else { known.join(", ") };
            return Err(format!("<Lottie>: the animation has no marker {name:?}; it has {known}"));
        };
        let end = if marker.duration_in_frames > 0.0 {
            marker.frame + marker.duration_in_frames
        } else {
            let later = self.markers.iter().map(|other| other.frame).filter(|frame| *frame > marker.frame);
            later.fold(self.frames(), f64::min)
        };
        Ok((marker.frame, end))
    }
}

fn position_of(elapsed: f64, span: f64, looped: LottieLoop, direction: LottieDirection) -> f64 {
    let last = (span - 1.0).max(0.0);
    let passes = match looped {
        LottieLoop::Once => 1.0,
        LottieLoop::Times(count) => f64::from(count.max(1)),
        LottieLoop::Forever => f64::INFINITY,
    };
    let elapsed = elapsed.max(0.0);
    let (pass, within) = if elapsed < passes * span {
        ((elapsed / span).floor(), elapsed.rem_euclid(span))
    } else {
        (passes - 1.0, last)
    };
    let backwards = match direction {
        LottieDirection::Forward => false,
        LottieDirection::Reverse => true,
        LottieDirection::Alternate => pass % 2.0 == 1.0,
    };
    let held = if pass + 1.0 == passes { within.min(last) } else { within };
    if backwards { (last - held).max(0.0) } else { held }
}

impl LottieScene {
    pub fn root_time(&self) -> Result<f64, String> {
        let (animation, options) = (&self.animation, &self.options);
        let frames = animation.frames();
        let (from, to) = match &options.marker {
            Some(_) if options.from.is_some() || options.to.is_some() => {
                return Err("<Lottie>: use marker, or from and to, but not both".to_owned());
            }
            Some(marker) => animation.marker_range(marker)?,
            None => (options.from.unwrap_or(0.0), options.to.unwrap_or(frames)),
        };
        if !(from >= 0.0 && to <= frames && to > from) {
            return Err(format!(
                "<Lottie>: from and to must be a range inside the animation's {frames} frames, got {from} to {to}"
            ));
        }
        if !self.fps.is_finite() || self.fps <= 0.0 {
            return Err(format!("<Lottie>: fps must be positive, got {}", self.fps));
        }
        if !options.playback_rate.is_finite() || options.playback_rate <= 0.0 {
            return Err(format!("<Lottie>: playbackRate must be a positive number, got {}", options.playback_rate));
        }
        let elapsed = (self.frame / self.fps) * animation.fps * options.playback_rate;
        let position = position_of(elapsed, to - from, options.looped, options.direction);
        Ok(animation.in_point + from + if position.is_finite() { position } else { 0.0 })
    }

    pub fn cache_key(&self) -> Result<String, String> {
        let time = self.root_time()?;
        let (width, height) = self.pixel_size;
        let mut colors = crate::hash::Fnv::new();
        for (key, color) in &self.options.colors {
            colors.str(key);
            color.iter().for_each(|channel| colors.f32(*channel));
        }
        Ok(format!(
            "{}:{:016x}:{:016x}:{:02x}:{}:{width}x{height}",
            self.animation.hash,
            time.to_bits(),
            colors.finish(),
            self.options.resize_mode as u8,
            self.font_version,
        ))
    }

    pub fn render_rgba(&self) -> Result<Vec<u8>, String> {
        let (width, height) = self.pixel_size;
        check_pixel_size(width, height)?;
        let mut surface = raster_n32_premul((width as i32, height as i32))
            .ok_or_else(|| format!("Lottie: cannot allocate {width}x{height} raster surface"))?;
        self.render_into(&mut surface)?;
        let row_bytes = width as usize * 4;
        let info = ImageInfo::new((width as i32, height as i32), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut out = vec![0u8; row_bytes * height as usize];
        if !surface.read_pixels(&info, &mut out, row_bytes, (0, 0)) {
            return Err(format!("Lottie: cannot read {width}x{height} surface"));
        }
        Ok(out)
    }

    pub fn render_on_gpu(&self, ctx: &mut SkiaImageContext<'_>) -> Result<Image, String> {
        let (width, height) = self.pixel_size;
        check_pixel_size(width, height)?;
        let mut surface = ctx
            .surface(width as i32, height as i32)
            .ok_or_else(|| format!("Lottie: cannot allocate {width}x{height} GPU surface"))?;
        self.render_into(&mut surface)?;
        #[cfg(target_os = "macos")]
        ctx.flush_surface_submit(&mut surface);
        Ok(surface.image_snapshot())
    }

    fn render_into(&self, surface: &mut skia_safe::Surface) -> Result<(), String> {
        let (width, height) = self.pixel_size;
        let time = self.root_time()?;
        let animation = &self.animation;
        let size = [animation.width, animation.height];
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        let cx = Cx::new(&self.options.colors, animation.program.as_ref());
        let painter = Painter {
            canvas,
            cx: &cx,
            fonts: &animation.fonts,
            font_version: self.font_version,
            fps: animation.fps,
            depth: Cell::new(0),
        };
        painter.fit(&fit_of(self.options.resize_mode, size, [f64::from(width), f64::from(height)]));
        painter.comp(&animation.root, time, size);
        cx.finish()
    }
}

fn check_pixel_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > MAX_CANVAS_DIM || height > MAX_CANVAS_DIM {
        return Err(format!("Lottie: canvas size must be 1..={MAX_CANVAS_DIM}, got {width}x{height}"));
    }
    Ok(())
}

fn fit_of(mode: LottieResizeMode, [width, height]: [f64; 2], [box_width, box_height]: [f64; 2]) -> Mat {
    let (fit_x, fit_y) = (box_width / width, box_height / height);
    let (sx, sy) = match mode {
        LottieResizeMode::Contain => (fit_x.min(fit_y), fit_x.min(fit_y)),
        LottieResizeMode::Cover => (fit_x.max(fit_y), fit_x.max(fit_y)),
        LottieResizeMode::Fill => (fit_x, fit_y),
        LottieResizeMode::None => (1.0, 1.0),
    };
    [sx, 0.0, 0.0, sy, (box_width - width * sx) / 2.0, (box_height - height * sy) / 2.0]
}

type AssetLoader<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>, String>;

#[derive(Clone, Default)]
pub struct LottieSource<'a> {
    pub dir: Option<&'a str>,
    pub loader: Option<AssetLoader<'a>>,
    pub hash: Option<&'a str>,
    pub fonts: Option<Arc<FontRegistry>>,
    pub overrides: LottieOverrides,
}

struct Head {
    width: f64,
    height: f64,
    fps: f64,
    in_point: f64,
    out_point: f64,
    markers: Vec<LottieMarker>,
}

impl Head {
    fn of(root: &Object) -> Result<Self, String> {
        let in_point = number_of(root.get("ip"), "ip", 0.0)?;
        let out_point = number_of(root.get("op"), "op", f64::NAN)?;
        if out_point.is_nan() || out_point <= in_point {
            return Err(format!("Lottie: op must come after ip, got {out_point} after {in_point}"));
        }
        Ok(Self {
            width: positive_of(root.get("w"), "w")?,
            height: positive_of(root.get("h"), "h")?,
            fps: positive_of(root.get("fr"), "fr")?,
            in_point,
            out_point,
            markers: markers_of(root.get("markers"), in_point)?,
        })
    }
}

fn read_json(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!("Lottie: animation JSON is {} bytes, over the {MAX_SOURCE_BYTES} byte limit", bytes.len()));
    }
    serde_json::from_slice(bytes).map_err(|error| format!("Lottie: animation is not valid JSON: {error}"))
}

fn open_bundle(bytes: &[u8]) -> Result<Option<Bundle<'_>>, String> {
    if !is_archive(bytes) {
        return Ok(None);
    }
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "Lottie: the .lottie file is {} bytes, over the {MAX_SOURCE_BYTES} byte limit",
            bytes.len()
        ));
    }
    Bundle::open(bytes).map(Some)
}

fn as_object(root: &Value) -> Result<&Object, String> {
    root.as_object().ok_or_else(|| "Lottie: the animation must be an object".to_owned())
}

pub fn inspect(bytes: &[u8], animation: Option<&str>) -> Result<LottieInfo, String> {
    let bundle = open_bundle(bytes)?;
    let root = match &bundle {
        Some(bundle) => bundle.animation(animation)?.1,
        None => read_json(bytes)?,
    };
    let Head { width, height, fps, in_point, out_point, markers } = Head::of(as_object(&root)?)?;
    let frames = out_point - in_point;
    Ok(LottieInfo {
        width,
        height,
        fps,
        frames,
        duration: frames / fps,
        markers,
        animations: bundle.as_ref().map(Bundle::animation_ids).unwrap_or_default(),
        themes: bundle.map(|bundle| bundle.themes).unwrap_or_default(),
    })
}

pub fn parse_animation(bytes: &[u8], source: &LottieSource<'_>) -> Result<Arc<LottieAnimation>, String> {
    let overrides = &source.overrides;
    let bundle = open_bundle(bytes)?;
    let (id, mut root, theme) = match &bundle {
        Some(bundle) => {
            let (id, root) = bundle.animation(overrides.animation.as_deref())?;
            let theme = match &overrides.theme {
                LottieTheme::Off => None,
                LottieTheme::Named(theme) => Some(theme.as_str()),
                LottieTheme::Initial => bundle.initial_theme(&id),
            };
            let theme = theme.map(|theme| Ok::<_, String>((theme.to_owned(), bundle.theme(theme)?))).transpose()?;
            (id, root, theme)
        }
        None => {
            if let Some(animation) = &overrides.animation {
                return Err(format!(
                    "Lottie: animation {animation:?} was chosen, but only a .lottie file holds several"
                ));
            }
            if let LottieTheme::Named(theme) = &overrides.theme {
                return Err(format!("Lottie: theme {theme:?} was chosen, but only a .lottie file has themes"));
            }
            (String::new(), read_json(bytes)?, None)
        }
    };
    let theme = theme.as_ref().map(|(id, theme)| (id.as_str(), theme));
    overrides::apply(&mut root, theme, &id, overrides)?;
    let object = root.as_object_mut().ok_or("Lottie: the animation must be an object")?;
    modernize(object);
    let Head { width, height, fps, in_point, out_point, markers } = Head::of(object)?;
    let program = Program::of(object)?;
    let load = |folder: &str, path: &str| -> Result<Vec<u8>, String> {
        if path.starts_with("data:") {
            return crate::decode_data_uri(path);
        }
        let is_http = |s: &str| {
            let b = s.as_bytes();
            b.get(..7).is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
                || b.get(..8).is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
        };
        if is_http(path) || is_http(folder) {
            let url = if is_http(path) {
                path.to_owned()
            } else {
                format!("{}/{}", folder.trim_end_matches('/'), path.trim_start_matches('/'))
            };
            return match source.loader {
                Some(loader) => loader(&url),
                None => {
                    Err(format!("remote URL {url:?} is not allowed without a policy-checked cache or network opt-in"))
                }
            };
        }
        if let Some(bundle) = bundle.as_ref().filter(|_| !path.starts_with("asset:/")) {
            return bundle.asset(folder, path);
        }
        let uri = if path.starts_with("asset:/") {
            path.to_owned()
        } else {
            let dir = source.dir.ok_or("it is a file: pass src so it is found beside the JSON")?;
            format!("asset:/{}", join_path(&[dir, folder, path]))
        };
        source.loader.ok_or("it needs an asset loader")?(&uri)
    };
    let registry = Some(source.fonts.clone().unwrap_or_else(|| Arc::new(FontRegistry::new(true))));
    let mut reader = Reader::new(object, &load);
    let root = reader.root(object)?;
    let fonts = FontBook::parse(object, registry.filter(|_| reader.has_text), &|path| load("", path))?;
    let hash = source.hash.map_or_else(
        || {
            let mut hasher = blake3::Hasher::new();
            hasher.update(bytes);
            hasher.update(overrides.fingerprint().as_bytes());
            hasher.finalize().to_hex().to_string()
        },
        str::to_owned,
    );
    Ok(Arc::new(LottieAnimation { fps, in_point, out_point, width, height, markers, root, program, fonts, hash }))
}

fn markers_of(value: Option<&Value>, in_point: f64) -> Result<Vec<LottieMarker>, String> {
    let list = value.and_then(Value::as_array).into_iter().flatten();
    list.map(|entry| {
        let marker = rec_of(entry, "marker")?;
        Ok(LottieMarker {
            name: marker.get("cm").and_then(Value::as_str).unwrap_or("").to_owned(),
            frame: number_of(marker.get("tm"), "marker time", 0.0)? - in_point,
            duration_in_frames: number_of(marker.get("dr"), "marker duration", 0.0)?,
        })
    })
    .collect()
}

static LOTTIE_SCENES: LazyLock<Mutex<GpuScenes>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct GpuScenes {
    held: FxHashMap<usize, (Weak<Pixels>, Arc<LottieScene>)>,
    prune_at: usize,
}

pub fn hold_for_gpu(pixels: &Arc<Pixels>, scene: LottieScene) {
    let mut scenes = LOTTIE_SCENES.lock().unwrap_or_else(PoisonError::into_inner);
    if scenes.held.len() >= scenes.prune_at {
        scenes.held.retain(|_, (held, _)| held.strong_count() > 0);
        scenes.prune_at = (scenes.held.len() * 2).max(FIRST_PRUNE);
    }
    scenes.held.insert(Arc::as_ptr(pixels) as usize, (Arc::downgrade(pixels), Arc::new(scene)));
}

#[cfg(target_os = "macos")]
pub(crate) fn has_gpu_scene(pixels: &Arc<Pixels>) -> bool {
    let scenes = LOTTIE_SCENES.lock().unwrap_or_else(PoisonError::into_inner);
    scenes
        .held
        .get(&(Arc::as_ptr(pixels) as usize))
        .is_some_and(|(held, _)| held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels)))
}

pub struct LottieImages;

impl SkiaImageSource for LottieImages {
    fn image(&self, pixels: &Arc<Pixels>, ctx: &mut SkiaImageContext<'_>) -> Option<Result<Image, String>> {
        let scene = {
            let scenes = LOTTIE_SCENES.lock().unwrap_or_else(PoisonError::into_inner);
            scenes
                .held
                .get(&(Arc::as_ptr(pixels) as usize))
                .filter(|(held, _)| held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels)))
                .map(|(_, scene)| scene.clone())?
        };
        Some(scene.render_on_gpu(ctx))
    }
}

#[cfg(test)]
mod tests;
