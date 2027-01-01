use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc, Condvar, LazyLock, Mutex, OnceLock, PoisonError, RwLock, Weak,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use glam::{Mat4, Vec2};
use nsh_render::{
    FontRegistry, SharedGpuContext, SvgImageData, TextureSource, rasterize_svg_rgba8, render_canvas_rgba,
};
use nsh_scene::{
    DisplayItem, DisplayList,
    display::{CanvasItem, ImageItem, PixelBytes, Pixels, Rect, Rgba, Size},
};
use rustc_hash::FxHashMap;
use serde_json::Value;
use supermotion_3d::{
    Assets, EnvMap, Lut3D, Mesh, MeshCache, MeshKey, ModelAsset, ModelInfo, ModelPart, Scene, SvgEmbed, Texture,
    Window,
    bake::Bake,
    gpu::{GpuRenderer, build_mips},
};

use crate::{
    Crop, Error,
    assets::AssetResolver,
    kit::SharedFonts,
    render::Renderer,
    render::resolve_media,
    review::{Edges, Xf, placed},
};

pub(crate) const CARRIER: &str = "asset:/.supermotion-3d/";
pub(crate) const RESOLVED: &str = "supermotion-3d:";
const MAIN_OUTPUT: &str = "color";

const MAX_DESCRIPTIONS: usize = 128;
const MAX_DESCRIPTION_BYTES: usize = 64 << 20;
pub(crate) const MAX_SCENE_BYTES: usize = 8 << 20;
const MAX_LIST_BYTES: usize = 256 << 20;
const STORED_LIST: &str = r#"{"stored":""#;
const MAX_OUTLINE_BYTES: usize = 64 << 20;
const STORED_OUTLINE: &str = r#""outline":{"stored":""#;
const OUTLINE_FIELD: &str = r#""outline":""#;
const MAX_RENDERED: usize = 32;
const MAX_MESHES: usize = 256;
const MAX_MODELS: usize = 32;
const MAX_MODEL_ASSETS: usize = 16;
const MAX_TEXTURES: usize = 128;
const MAX_VARIANT_TEXTURES: usize = 128;
const MAX_VARIANT_TEXTURE_BYTES: usize = 512 << 20;
const MAX_SEEN_VARIANTS: usize = 1024;
const MAX_ENV_MAPS: usize = 16;
const MAX_LUTS: usize = 16;
const MAX_SVG_TEXTURES: usize = 64;
const MAX_SCENE_TEXTURES: usize = 32;
const MAX_CANVAS_TEXTURES: usize = 64;
const MAX_CANVAS_SIDE: u32 = 8192;
const MAX_TEXTURE_CACHE_BYTES: usize = 256 << 20;
const MAX_NESTING_DEPTH: u8 = 6;
const MAX_MOTION_BLUR_SAMPLES: usize = supermotion_3d::MotionBlur::MAX_SAMPLES as usize;
const FIRST_PRUNE: usize = 16;

pub(crate) type Outline = Arc<[Vec<Vec2>]>;

static GPU_PICTURES: LazyLock<Mutex<GpuPictures>> = LazyLock::new(Mutex::default);
static RENDERER: OnceLock<Result<Arc<GpuRenderer>, String>> = OnceLock::new();

#[derive(Default)]
struct GpuPictures {
    held: FxHashMap<usize, (Weak<Pixels>, Arc<GpuPicture>)>,
}

type NamedList = (String, [u8; 32], Weak<[f64]>);
type NamedOutline = (String, [u8; 32], Weak<[Vec<Vec2>]>);
type Lists = FxHashMap<String, ([u8; 32], Arc<[f64]>)>;
type Outlines = FxHashMap<String, ([u8; 32], Outline)>;

#[derive(Clone)]
struct SceneText {
    json: Arc<str>,
    lists: Arc<Lists>,
    outlines: Arc<Outlines>,
}

#[derive(Clone)]
enum StoredScene {
    Single(SceneText),
    Blurred { whole: SceneText, subframes: Arc<[SceneText]> },
}

struct ListStore {
    held: Lru<([u8; 32], Arc<[f64]>)>,
    names: FxHashMap<String, NamedList>,
    bytes: usize,
    max_bytes: usize,
    prune_at: usize,
}

impl ListStore {
    fn new(max_bytes: usize) -> Self {
        Self { held: Lru::default(), names: FxHashMap::default(), bytes: 0, max_bytes, prune_at: FIRST_PRUNE }
    }

    fn insert(&mut self, id: &str, values: Vec<f64>) {
        let mut hasher = blake3::Hasher::new();
        for value in &values {
            hasher.update(&value.to_le_bytes());
        }
        let digest = *hasher.finalize().as_bytes();
        let hash = blake3::Hash::from_bytes(digest).to_hex().to_string();
        let list = match self.held.get(&hash) {
            Some((_, list)) => list.clone(),
            None => {
                let list: Arc<[f64]> = values.into();
                self.bytes += size_of_val(&*list);
                self.held.insert(hash.clone(), (digest, list.clone()));
                list
            }
        };
        while self.bytes > self.max_bytes && self.held.len() > 1 {
            let Some((_, oldest)) = self.held.pop_oldest() else { break };
            self.bytes -= size_of_val(&*oldest);
        }
        if self.names.len() >= self.prune_at {
            self.names.retain(|_, (_, _, list)| list.strong_count() > 0);
            self.prune_at = (self.names.len() * 2).max(FIRST_PRUNE);
        }
        self.names.insert(id.to_owned(), (hash, digest, Arc::downgrade(&list)));
    }

    fn find(&mut self, name: &str) -> Option<(String, [u8; 32], Arc<[f64]>)> {
        if let Some((hash, digest, list)) = self.names.get(name) {
            let list = self.held.get(hash).map(|(_, held)| held.clone()).or_else(|| list.upgrade())?;
            return Some((hash.clone(), *digest, list));
        }
        self.held.get(name).map(|(digest, list)| (name.to_owned(), *digest, list.clone()))
    }

    fn collect<'a>(&mut self, scene: &'a str) -> Result<(Cow<'a, str>, Lists), Error> {
        let mut parts = scene.split(STORED_LIST);
        let first = parts.next().unwrap_or_default();
        let mut lists = Lists::default();
        if first.len() == scene.len() {
            return Ok((Cow::Borrowed(scene), lists));
        }
        let mut text = first.to_owned();
        for part in parts {
            let (name, rest) = part.split_once('"').unwrap_or((part, ""));
            let (hash, digest, list) = self.find(name).ok_or_else(|| {
                Error::invalid(format!(
                    "Scene3D: the point lists of one frame are over the {} MB limit. Lower the steps, bake the mesh, or \
                     load it from a .glb file",
                    self.max_bytes >> 20
                ))
            })?;
            text.push_str(STORED_LIST);
            text.push_str(&hash);
            text.push('"');
            text.push_str(rest);
            lists.insert(hash, (digest, list));
        }
        Ok((Cow::Owned(text), lists))
    }
}

fn outline_bytes(contours: &[Vec<Vec2>]) -> usize {
    size_of_val(contours) + contours.iter().map(|ring| size_of_val(ring.as_slice())).sum::<usize>()
}

struct OutlineStore {
    held: Lru<([u8; 32], Outline)>,
    names: FxHashMap<String, NamedOutline>,
    bytes: usize,
    max_bytes: usize,
    prune_at: usize,
}

impl OutlineStore {
    fn new(max_bytes: usize) -> Self {
        Self { held: Lru::default(), names: FxHashMap::default(), bytes: 0, max_bytes, prune_at: FIRST_PRUNE }
    }

    fn insert(&mut self, id: &str, contours: Vec<Vec<Vec2>>) {
        let digest = supermotion_3d::contours_key(&contours);
        let hash = blake3::Hash::from_bytes(digest).to_hex().to_string();
        let outline = match self.held.get(&hash) {
            Some((_, outline)) => outline.clone(),
            None => {
                let outline: Outline = contours.into();
                self.bytes += outline_bytes(&outline);
                self.held.insert(hash.clone(), (digest, outline.clone()));
                outline
            }
        };
        while self.bytes > self.max_bytes && self.held.len() > 1 {
            let Some((_, oldest)) = self.held.pop_oldest() else { break };
            self.bytes -= outline_bytes(&oldest);
        }
        if self.names.len() >= self.prune_at {
            self.names.retain(|_, (_, _, outline)| outline.strong_count() > 0);
            self.prune_at = (self.names.len() * 2).max(FIRST_PRUNE);
        }
        self.names.insert(id.to_owned(), (hash, digest, Arc::downgrade(&outline)));
    }

    fn find(&mut self, name: &str) -> Option<(String, [u8; 32], Outline)> {
        if let Some((hash, digest, outline)) = self.names.get(name) {
            let outline = self.held.get(hash).map(|(_, held)| held.clone()).or_else(|| outline.upgrade())?;
            return Some((hash.clone(), *digest, outline));
        }
        self.held.get(name).map(|(digest, outline)| (name.to_owned(), *digest, outline.clone()))
    }

    fn collect<'a>(&mut self, scene: &'a str) -> Result<(Cow<'a, str>, Outlines), Error> {
        let mut parts = scene.split(STORED_OUTLINE);
        let first = parts.next().unwrap_or_default();
        let mut outlines = Outlines::default();
        if first.len() == scene.len() {
            return Ok((Cow::Borrowed(scene), outlines));
        }
        let mut text = first.to_owned();
        for part in parts {
            let (name, rest) = part.split_once(r#""}"#).unwrap_or((part, ""));
            let (hash, digest, outline) = self.find(name).ok_or_else(|| {
                Error::invalid(format!(
                    "Scene3D: the outlines of one frame are over the {} MB limit. Lower the steps, bake the mesh, or \
                     load it from a .glb file",
                    self.max_bytes >> 20
                ))
            })?;
            text.push_str(OUTLINE_FIELD);
            text.push_str(&hash);
            text.push('"');
            text.push_str(rest);
            outlines.insert(hash, (digest, outline));
        }
        Ok((Cow::Owned(text), outlines))
    }

    fn collect_hashes(&mut self, scene: &str) -> Outlines {
        let mut outlines = Outlines::default();
        let mut parts = scene.split(OUTLINE_FIELD);
        let first = parts.next().unwrap_or_default();
        if first.len() == scene.len() {
            return outlines;
        }
        for part in parts {
            let Some((hash, _)) = part.split_once('"') else { continue };
            if let Some((digest, outline)) = self.held.get(hash).cloned() {
                outlines.insert(hash.to_owned(), (digest, outline));
            }
        }
        outlines
    }
}

fn check_scene_size(scene: &str) -> Result<(), Error> {
    if scene.len() <= MAX_SCENE_BYTES {
        return Ok(());
    }
    let parts = match largest_parts(scene).as_slice() {
        [] => String::new(),
        [part] => format!("; the largest part is {part}"),
        [first, second, ..] => format!("; the largest parts are {first} and {second}"),
    };
    Err(Error::invalid(format!(
        "Scene3D: a scene of {} bytes is over the {MAX_SCENE_BYTES} limit{parts}. Lower the steps, bake the mesh, or \
         load it from a .glb file",
        scene.len()
    )))
}

fn largest_parts(scene: &str) -> Vec<String> {
    let root: Value = serde_json::from_str(scene).unwrap_or_default();
    let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
    for object in root["objects"].as_array().into_iter().flatten() {
        let name = object["component"].as_str().or(object["kind"].as_str()).unwrap_or("an object");
        *sizes.entry(name).or_default() += object.to_string().len();
    }
    let mut sizes: Vec<(&str, usize)> = sizes.into_iter().collect();
    sizes.sort_by_key(|&(_, bytes)| Reverse(bytes));
    sizes
        .into_iter()
        .map(|(name, bytes)| (name, format!("{:.1}", bytes as f64 / f64::from(1 << 20))))
        .filter(|(_, size)| size != "0.0")
        .map(|(name, size)| format!("{name} ({size} MB)"))
        .collect()
}

type CanvasSnapshot = FxHashMap<Arc<str>, ([u8; 32], CanvasItem)>;

fn canvas_item_hash(item: &CanvasItem) -> [u8; 32] {
    let mut list = DisplayList::new(item.size, 1.0, Rgba::TRANSPARENT);
    list.push(DisplayItem::Canvas(Box::new(CanvasItem {
        size: item.size,
        pixel_ratio: 1.0,
        drawing: item.drawing.clone(),
        slots: item.slots.clone(),
        rtl: item.rtl,
    })));
    list.hash()
}

fn snapshot_named_canvases(list: &DisplayList) -> Result<(Option<Arc<CanvasSnapshot>>, Option<String>), Error> {
    let named = list.named_canvases();
    if named.is_empty() {
        return Ok((None, None));
    }
    let mut map: CanvasSnapshot = FxHashMap::default();
    let mut hashes: BTreeMap<&str, [u8; 32]> = BTreeMap::new();
    for (name, item) in named {
        let hash = canvas_item_hash(item);
        if let Some((existing_hash, _)) = map.get(name) {
            if *existing_hash != hash {
                return Err(Error::invalid(format!(
                    "canvasTexture: duplicate canvas name \"{name}\" with different drawing"
                )));
            }
            continue;
        }
        hashes.insert(name.as_ref(), hash);
        map.insert(name.clone(), (hash, item.clone()));
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(hashes.len() as u64).to_le_bytes());
    for (name, hash) in hashes {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(&hash);
    }
    Ok((Some(Arc::new(map)), Some(hasher.finalize().to_hex().to_string())))
}

type ParsedScenes = Result<Arc<[Arc<Scene>]>, String>;

struct LazyScene {
    stored: StoredScene,
    assets: Arc<SceneAssets>,
    canvases: Option<Arc<CanvasSnapshot>>,
    parsed_cpu: Mutex<Option<ParsedScenes>>,
    parsed_gpu: Mutex<Option<ParsedScenes>>,
    cpu_is_done: AtomicBool,
}

impl LazyScene {
    fn new(stored: StoredScene, assets: Arc<SceneAssets>, canvases: Option<Arc<CanvasSnapshot>>) -> Self {
        Self {
            stored,
            assets,
            canvases,
            parsed_cpu: Mutex::default(),
            parsed_gpu: Mutex::default(),
            cpu_is_done: AtomicBool::new(false),
        }
    }

    fn get(&self, gpu: Option<&SharedGpuContext>) -> Result<Arc<[Arc<Scene>]>, String> {
        let parse = || parse_stored(&self.stored, &self.assets, self.canvases.as_deref(), gpu);
        if gpu.is_some() {
            return self.parsed_gpu.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(parse).clone();
        }
        self.parsed_cpu.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(parse).clone()
    }

    // why: decoded textures inside a parsed scene cost tens of MB each while caches retain the rendered picture.
    fn forget_cpu(&self) {
        self.cpu_is_done.store(true, Ordering::Release);
        *self.parsed_cpu.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn get_traced(&self) -> Result<Arc<[Arc<Scene>]>, String> {
        let on_gpu = || match self.held_gpu() {
            Some(Ok(scenes)) if traced(&scenes) => Some(scenes),
            _ => None,
        };
        if let Some(scenes) = on_gpu() {
            return Ok(scenes);
        }
        self.get(None).or_else(|error| on_gpu().ok_or(error))
    }

    fn get_prepared_gpu(&self) -> Result<Arc<[Arc<Scene>]>, String> {
        self.held_gpu()
            .ok_or_else(|| "Scene3D: GPU scene was not prepared before paint; call prepare_list first".to_owned())?
    }

    fn held_gpu(&self) -> Option<Result<Arc<[Arc<Scene>]>, String>> {
        self.parsed_gpu.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    // why: a path-traced scene stays on GPU because the CPU fallback path reads it via get_traced.
    fn forget_gpu(&self) {
        let mut held = self.parsed_gpu.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(&*held, Some(Ok(scenes)) if !traced(scenes)) {
            *held = None;
        }
    }
}

fn parse_stored(
    stored: &StoredScene,
    assets: &Arc<SceneAssets>,
    canvases: Option<&CanvasSnapshot>,
    gpu: Option<&SharedGpuContext>,
) -> Result<Arc<[Arc<Scene>]>, String> {
    let parse = |text: &SceneText| -> supermotion_3d::Result<Arc<Scene>> {
        let lists = Some(&*text.lists);
        let outlines = Some(&*text.outlines);
        let mut loader = SharedLoader {
            assets,
            gpu,
            canvases,
            lists,
            outlines,
            depth: 0,
            max_subtree_depth: 0,
            variants: FxHashMap::default(),
        };
        supermotion_3d::parse_scene(&text.json, &mut loader).map(Arc::new)
    };
    match stored {
        StoredScene::Single(text) => {
            let scene = parse(text).map_err(|error| error.message().to_owned())?;
            Ok(Arc::from([scene]))
        }
        StoredScene::Blurred { whole, subframes } => {
            let mut parsed: FxHashMap<Arc<str>, Arc<Scene>> = FxHashMap::default();
            let mut scene_of = |text: &SceneText| -> supermotion_3d::Result<Arc<Scene>> {
                if let Some(existing) = parsed.get(&text.json) {
                    return Ok(existing.clone());
                }
                let scene = parse(text)?;
                parsed.insert(text.json.clone(), scene.clone());
                Ok(scene)
            };
            subframes
                .iter()
                .map(|text| scene_of(text).or_else(|_| scene_of(whole)))
                .collect::<supermotion_3d::Result<_>>()
                .map_err(|error| error.message().to_owned())
        }
    }
}

struct GpuPicture {
    scene: Arc<LazyScene>,
    width: u32,
    height: u32,
    window: Option<Window>,
    shared: Option<(Arc<SharedDraw>, Arc<str>)>,
    texture: OnceLock<Result<wgpu::Texture, String>>,
}

impl GpuPicture {
    fn render_size(&self) -> (u32, u32) {
        self.window.map_or((self.width, self.height), |window| (window.width, window.height))
    }
}

const HIGH_RES_3D_PIXELS: u64 = 1280 * 720;
const FULL_HD_3D_PIXELS: u64 = 1920 * 1080;
const MULTI_FRAME_3D_THRESHOLD: u32 = 10;
const HEAVY_3D_MOTION_BLUR_SAMPLES: u32 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlowCpuWorkload {
    pub(crate) features: Vec<String>,
    pub(crate) max_width: u32,
    pub(crate) max_height: u32,
    pub(crate) frames: u32,
    pub(crate) has_path_tracing: bool,
}

#[derive(Default)]
struct WorkloadCollector {
    features: Vec<String>,
    max_width: u32,
    max_height: u32,
    has_path_tracing: bool,
}

impl WorkloadCollector {
    fn record(&mut self, feature: String, (width, height): (u32, u32)) {
        if !self.features.contains(&feature) {
            self.features.push(feature);
        }
        if u64::from(width) * u64::from(height) >= u64::from(self.max_width) * u64::from(self.max_height) {
            self.max_width = width;
            self.max_height = height;
        }
    }
}

fn might_have_heavy_3d(json: &str) -> bool {
    [
        "\"quality\"",
        "\"volume\"",
        "\"dof\"",
        "\"ssao\"",
        "\"ssr\"",
        "\"gtao\"",
        "\"godRays\"",
        "\"motionBlur\"",
        "\"scene\"",
    ]
    .iter()
    .any(|needle| json.contains(needle))
}

fn analyze_stored_scene(
    stored: &StoredScene,
    size: (u32, u32),
    frame_count: u32,
    motion_blur_samples: u32,
    collector: &mut WorkloadCollector,
) {
    match stored {
        StoredScene::Single(description) => {
            analyze_scene_json(&description.json, size, frame_count, motion_blur_samples.max(1), 0, collector);
        }
        StoredScene::Blurred { whole, subframes } => {
            let effective = motion_blur_samples.max(1).saturating_mul(subframes.len().max(1) as u32);
            let mut seen: Vec<&str> = Vec::with_capacity(subframes.len() + 1);
            seen.push(&whole.json);
            analyze_scene_json(&whole.json, size, frame_count, effective, 0, collector);
            for subframe in subframes.iter() {
                if !seen.contains(&subframe.json.as_ref()) {
                    seen.push(&subframe.json);
                    analyze_scene_json(&subframe.json, size, frame_count, effective, 0, collector);
                }
            }
        }
    }
}

fn analyze_scene_json(
    json: &str,
    size: (u32, u32),
    frame_count: u32,
    effective_subframes: u32,
    depth: u8,
    collector: &mut WorkloadCollector,
) {
    if depth > MAX_NESTING_DEPTH || !might_have_heavy_3d(json) {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(json) else {
        return;
    };
    analyze_scene_value(&value, size, frame_count, effective_subframes, depth, collector);
}

fn analyze_scene_value(
    root: &Value,
    size: (u32, u32),
    frame_count: u32,
    effective_subframes: u32,
    depth: u8,
    collector: &mut WorkloadCollector,
) {
    if depth > MAX_NESTING_DEPTH {
        return;
    }
    let Some(fields) = root.as_object() else {
        return;
    };
    let is_color = match fields.get("output") {
        None | Some(Value::Null) => true,
        Some(Value::String(name)) => name == "color",
        _ => false,
    };
    if is_color && let Some(quality) = fields.get("quality").and_then(Value::as_object) {
        let mode_path = quality.get("mode").and_then(Value::as_str) == Some("path");
        let caustics = quality.get("caustics").and_then(Value::as_bool).unwrap_or(false);
        if mode_path {
            let samples =
                quality.get("samples").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(64);
            let bounces =
                quality.get("bounces").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(4);
            let denoise = quality.get("denoise").and_then(Value::as_bool).unwrap_or(true);
            let label = if denoise {
                format!("path tracing ({samples} samples, {bounces} bounces, denoise)")
            } else {
                format!("path tracing ({samples} samples, {bounces} bounces)")
            };
            collector.has_path_tracing = true;
            collector.record(label, size);
        }
        if caustics {
            collector.has_path_tracing = true;
            collector.record("caustics (photon mapping)".to_owned(), size);
        }
    }

    let pixels = u64::from(size.0) * u64::from(size.1);
    let scene_mb_samples = fields.get("motionBlur").and_then(Value::as_object).map_or(1, |mb| {
        let samples = mb.get("samples").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(4);
        let shutter = mb.get("shutterAngle").and_then(Value::as_f64).unwrap_or(180.0);
        if samples > 1 && shutter > 0.0 { samples } else { 1 }
    });
    let subframes = effective_subframes.max(scene_mb_samples);
    let frames = frame_count.max(1);

    if frames >= MULTI_FRAME_3D_THRESHOLD && pixels >= HIGH_RES_3D_PIXELS {
        let mut has_volume = false;
        let mut max_volume_steps = 0u32;
        if let Some(objects) = fields.get("objects").and_then(Value::as_array) {
            for object in objects {
                if object.get("kind").and_then(Value::as_str) == Some("volume") {
                    has_volume = true;
                    let steps =
                        object.get("steps").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(64);
                    max_volume_steps = max_volume_steps.max(steps);
                }
            }
        }
        if has_volume {
            collector.record(format!("Volume3D ({max_volume_steps} steps)"), size);
        }

        let has_dof = is_color
            && fields.get("dof").and_then(Value::as_object).is_some_and(|dof| {
                let aperture = dof.get("aperture").and_then(Value::as_f64).unwrap_or(1.0);
                let max_blur = dof.get("maxBlur").and_then(Value::as_f64).unwrap_or(0.02);
                aperture > 0.0 && max_blur > 0.0
            });
        let has_ssao = is_color
            && match fields.get("ssao") {
                Some(Value::Bool(true)) => true,
                Some(Value::Object(ssao)) => ssao.get("intensity").and_then(Value::as_f64).unwrap_or(1.0) > 0.0,
                _ => false,
            };
        let post = is_color.then(|| fields.get("post").and_then(Value::as_object)).flatten();
        let has_gtao = post.is_some_and(|post| post.get("gtao").and_then(Value::as_bool).unwrap_or(false));
        let has_ssr = post.is_some_and(|post| {
            post.get("ssr")
                .and_then(Value::as_object)
                .is_some_and(|ssr| ssr.get("strength").and_then(Value::as_f64).unwrap_or(0.0) > 0.0)
        });
        let has_god_rays = is_color
            && fields.get("godRays").and_then(Value::as_object).is_some_and(|rays| {
                let intensity = rays.get("intensity").and_then(Value::as_f64).unwrap_or(1.0);
                let samples = rays.get("samples").and_then(Value::as_u64).unwrap_or(64);
                intensity > 0.0 && samples > 0
            });

        if has_dof {
            collector.record("depth of field (dof)".to_owned(), size);
        }
        if has_gtao {
            collector.record("GTAO ambient occlusion".to_owned(), size);
        } else if has_ssao {
            collector.record("SSAO ambient occlusion".to_owned(), size);
        }
        if has_ssr {
            collector.record("screen-space reflections (ssr)".to_owned(), size);
        }
        if has_god_rays {
            collector.record("god rays".to_owned(), size);
        }

        if pixels >= FULL_HD_3D_PIXELS && subframes >= HEAVY_3D_MOTION_BLUR_SAMPLES {
            collector.record(format!("3D motion blur ({subframes}x subframes)"), size);
        }
    }

    for (key, child) in fields {
        if key != "scene" {
            walk_nested_scenes(child, frames, subframes, depth + 1, collector);
        }
    }
}

fn walk_nested_scenes(
    value: &Value,
    frame_count: u32,
    effective_subframes: u32,
    depth: u8,
    collector: &mut WorkloadCollector,
) {
    if depth > MAX_NESTING_DEPTH {
        return;
    }
    match value {
        Value::Object(fields) => {
            if let Some(nested) = fields.get("scene") {
                let width =
                    fields.get("width").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
                let height =
                    fields.get("height").and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
                match nested {
                    Value::Object(_) => {
                        analyze_scene_value(
                            nested,
                            (width, height),
                            frame_count,
                            effective_subframes,
                            depth,
                            collector,
                        );
                    }
                    Value::String(text) if text.starts_with('{') => {
                        analyze_scene_json(text, (width, height), frame_count, effective_subframes, depth, collector);
                    }
                    _ => {}
                }
            }
            for (key, child) in fields {
                if key != "scene" {
                    walk_nested_scenes(child, frame_count, effective_subframes, depth, collector);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_nested_scenes(item, frame_count, effective_subframes, depth, collector);
            }
        }
        _ => {}
    }
}

pub(crate) fn slow_cpu_workload(
    parts: &[(DisplayList, u32)],
    frame_count: u32,
    motion_blur_samples: u32,
) -> Option<SlowCpuWorkload> {
    let mut seen: Vec<usize> = Vec::new();
    let mut pictures: Vec<Arc<GpuPicture>> = Vec::new();
    for (list, _) in parts {
        list.visit(&mut |item| {
            let DisplayItem::Image(image) = item else {
                return;
            };
            if !image.key.starts_with(RESOLVED) {
                return;
            }
            let Some(pixels) = &image.pixels else {
                return;
            };
            let ptr = Arc::as_ptr(pixels) as usize;
            if seen.contains(&ptr) {
                return;
            }
            seen.push(ptr);
            let picture = GPU_PICTURES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .held
                .get(&ptr)
                .filter(|(held, _)| held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels)))
                .map(|(_, picture)| picture.clone());
            if let Some(picture) = picture {
                pictures.push(picture);
            }
        });
    }
    if pictures.is_empty() {
        return None;
    }
    let frames = frame_count.max(1);
    let mut collector = WorkloadCollector::default();
    for picture in &pictures {
        analyze_stored_scene(&picture.scene.stored, picture.render_size(), frames, motion_blur_samples, &mut collector);
    }
    if collector.features.is_empty() {
        return None;
    }
    Some(SlowCpuWorkload {
        features: collector.features,
        max_width: collector.max_width,
        max_height: collector.max_height,
        frames,
        has_path_tracing: collector.has_path_tracing,
    })
}

impl Drop for GpuPicture {
    fn drop(&mut self) {
        if self.shared.is_none()
            && let Some(Ok(texture)) = self.texture.take()
            && let Some(Ok(renderer)) = RENDERER.get()
        {
            renderer.recycle(texture);
        }
    }
}

fn held_picture(pixels: &Arc<Pixels>) -> Option<Arc<GpuPicture>> {
    GPU_PICTURES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .held
        .get(&(Arc::as_ptr(pixels) as usize))
        .filter(|(held, _)| held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels)))
        .map(|(_, picture)| picture.clone())
}

pub(crate) struct HeldScene(Arc<LazyScene>);

impl HeldScene {
    pub(crate) fn behind(pixels: &Arc<Pixels>) -> Option<Self> {
        held_picture(pixels).map(|picture| Self(picture.scene.clone()))
    }

    pub(crate) fn json(&self) -> &str {
        &self.text().json
    }

    pub(crate) fn render(&self, json: &str, (width, height): (u32, u32), mode: Renderer) -> Result<Vec<u8>, String> {
        let text = self.text();
        let kept =
            Kept { lists: Some(&*text.lists), outlines: Some(&*text.outlines), canvases: self.0.canvases.as_deref() };
        render_scene_rgba(&self.0.assets, kept, json, width, height, mode).map(|(rgba, _)| rgba)
    }

    fn text(&self) -> &SceneText {
        match &self.0.stored {
            StoredScene::Single(text) | StoredScene::Blurred { whole: text, .. } => text,
        }
    }
}

struct SharedDraw {
    scene: Arc<LazyScene>,
    width: u32,
    height: u32,
    on_cpu: OnceLock<Result<Vec<Vec<u8>>, String>>,
    on_gpu: OnceLock<Result<Vec<wgpu::Texture>, String>>,
}

impl SharedDraw {
    fn new(scene: Arc<LazyScene>, width: u32, height: u32) -> Self {
        Self { scene, width, height, on_cpu: OnceLock::new(), on_gpu: OnceLock::new() }
    }

    fn pixels(&self, name: &str, counts: &RenderCounts) -> Result<Vec<u8>, String> {
        let scenes = self.scene.get_traced()?;
        let index = output_index(&scenes, name)?;
        let pictures = self.on_cpu.get_or_init(|| {
            let images = counts
                .render(|threads| supermotion_3d::render_outputs(&refs(&scenes), self.width, self.height, threads));
            images.map(|images| images.into_iter().map(|image| image.rgba).collect())
        });
        pictures.as_ref().map(|pictures| pictures[index].clone()).map_err(String::clone)
    }

    fn texture(&self, name: &str, gpu: &SharedGpuContext) -> Result<wgpu::Texture, String> {
        let scenes = self.scene.get_prepared_gpu()?;
        let index = output_index(&scenes, name)?;
        let textures = self.on_gpu.get_or_init(|| {
            encode_on_gpu(gpu, |renderer| {
                let images = renderer.encode_and_submit_outputs(&refs(&scenes), self.width, self.height)?;
                Ok(images.into_iter().map(|image| image.texture).collect())
            })
        });
        textures.as_ref().map(|textures| textures[index].clone()).map_err(String::clone)
    }
}

impl Drop for SharedDraw {
    fn drop(&mut self) {
        if let Some(Ok(textures)) = self.on_gpu.take()
            && let Some(Ok(renderer)) = RENDERER.get()
        {
            for (index, texture) in textures.iter().enumerate() {
                if !textures[..index].contains(texture) {
                    renderer.recycle(texture.clone());
                }
            }
        }
    }
}

fn refs(scenes: &[Arc<Scene>]) -> Vec<&Scene> {
    scenes.iter().map(Arc::as_ref).collect()
}

fn output_index(scenes: &[Arc<Scene>], name: &str) -> Result<usize, String> {
    let outputs = scenes.get(scenes.len() / 2).map_or(&[][..], |scene| scene.outputs.as_slice());
    if name == MAIN_OUTPUT {
        return Ok(0);
    }
    outputs.iter().position(|(known, _)| known == name).map(|index| index + 1).ok_or_else(|| {
        let known: Vec<&str> = outputs.iter().map(|(known, _)| known.as_str()).collect();
        format!("SceneOutput: the Scene3D has no output \"{name}\", only: {}", known.join(", "))
    })
}

#[derive(Clone, Default)]
struct RenderCounts {
    rendering: Arc<AtomicUsize>,
    cpu_renders: Arc<AtomicUsize>,
}

impl RenderCounts {
    fn render<T>(&self, draw: impl FnOnce(usize) -> supermotion_3d::Result<T>) -> Result<T, String> {
        self.cpu_renders.fetch_add(1, Ordering::Relaxed);
        let busy = self.rendering.fetch_add(1, Ordering::Relaxed) + 1;
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let drawn = draw(cpu_render_threads(cores, busy));
        self.rendering.fetch_sub(1, Ordering::Relaxed);
        drawn.map_err(|error| error.message().to_owned())
    }
}
pub(crate) fn prepare_list(list: &DisplayList, gpu: Option<&SharedGpuContext>) -> Result<(), Error> {
    let mut failure: Option<Error> = None;
    list.visit(&mut |item| {
        if failure.is_some() {
            return;
        }
        let DisplayItem::Image(image) = item else {
            return;
        };
        if !image.key.starts_with(RESOLVED) {
            return;
        }
        let Some(pixels) = &image.pixels else {
            return;
        };
        if let Some(picture) = held_picture(pixels)
            && let Err(message) = prepare_picture(&picture, pixels, gpu)
        {
            failure = Some(Error::invalid(message));
        }
    });
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn prepare_picture(picture: &GpuPicture, pixels: &Pixels, gpu: Option<&SharedGpuContext>) -> Result<(), String> {
    // why: a picture that is already drawn needs its scene no more, and a held one comes back here every frame.
    let is_drawn = match gpu {
        Some(_) => matches!(picture.texture.get(), Some(Ok(_))),
        None => picture.scene.cpu_is_done.load(Ordering::Acquire),
    };
    if is_drawn {
        return Ok(());
    }
    let scenes = picture.scene.get(gpu)?;
    if let Some((_, name)) = &picture.shared {
        output_index(&scenes, name)?;
    }
    if gpu.is_some() {
        scenes.iter().for_each(|scene| build_mips(scene));
    }
    if gpu.is_none() && traced(&scenes) {
        pixels.rgba.load()?;
    }
    Ok(())
}

fn traced(scenes: &[Arc<Scene>]) -> bool {
    scenes.iter().any(|scene| scene.traced_path().is_some())
}

pub(crate) struct ThreeTextures;

impl TextureSource for ThreeTextures {
    fn texture(&self, pixels: &Arc<Pixels>, shared: &SharedGpuContext) -> Option<Result<wgpu::Texture, String>> {
        let picture = held_picture(pixels)?;
        Some(picture.texture.get_or_init(|| render_on_gpu(&picture, shared)).clone())
    }
}

fn render_on_gpu(picture: &GpuPicture, shared: &SharedGpuContext) -> Result<wgpu::Texture, String> {
    if let Some((draw, name)) = &picture.shared {
        return draw.texture(name, shared);
    }
    let scenes = picture.scene.get_prepared_gpu()?;
    let drawn = encode_on_gpu(shared, |renderer| {
        let image = if scenes.len() == 1 {
            renderer.encode_and_submit(&scenes[0], picture.width, picture.height)
        } else {
            renderer.encode_and_submit_scenes(&refs(&scenes), picture.width, picture.height)
        };
        image.map(|image| image.texture)
    });
    if drawn.is_ok() {
        picture.scene.forget_gpu();
    }
    drawn
}

fn submit_on_the_shared_queue(submit: &mut dyn FnMut()) {
    let _queue = SharedGpuContext::get().ok().map(SharedGpuContext::lock_queue);
    submit();
}

fn gpu_renderer(shared: &SharedGpuContext) -> Result<Arc<GpuRenderer>, String> {
    assert!(!shared.holds_queue(), "a 3D encode takes the queue lock inside its encode lock, never the other way");
    RENDERER
        .get_or_init(|| {
            GpuRenderer::with_submit_guard(shared.device(), shared.queue(), Arc::new(submit_on_the_shared_queue))
                .map(Arc::new)
                .map_err(|error| error.message().to_owned())
        })
        .clone()
}

fn encode_on_gpu<T>(
    shared: &SharedGpuContext,
    encode: impl FnOnce(&GpuRenderer) -> supermotion_3d::Result<T>,
) -> Result<T, String> {
    let renderer = gpu_renderer(shared)?;
    let drawn = encode(&renderer).map_err(|error| error.message().to_owned())?;
    shared.record_vram_peak(renderer.peak_vram_bytes());
    if let Some(reason) = renderer.take_path_fallback() {
        log::warn!(target: nsh_media::USER_LOG_TARGET, "Scene3D GPU path tracing fallback: {reason}");
    }
    Ok(drawn)
}

fn hold_for_gpu(
    pixels: &Arc<Pixels>,
    scene: Arc<LazyScene>,
    window: Option<Window>,
    shared: Option<(Arc<SharedDraw>, Arc<str>)>,
) {
    let mut pictures = GPU_PICTURES.lock().unwrap_or_else(PoisonError::into_inner);
    // why: a picture holds its scene with every texture in it, so one that is gone must not wait for others to go.
    pictures.held.retain(|_, (held, _)| held.strong_count() > 0);
    let picture =
        GpuPicture { scene, width: pixels.width, height: pixels.height, window, shared, texture: OnceLock::new() };
    pictures.held.insert(Arc::as_ptr(pixels) as usize, (Arc::downgrade(pixels), Arc::new(picture)));
}

struct Lru<V> {
    entries: FxHashMap<String, (V, u64)>,
    order: BTreeMap<u64, String>,
    clock: u64,
}

impl<V> Default for Lru<V> {
    fn default() -> Self {
        Self { entries: FxHashMap::default(), order: BTreeMap::new(), clock: 0 }
    }
}

impl<V> Lru<V> {
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn get(&mut self, key: &str) -> Option<&V> {
        self.touch(key);
        self.entries.get(key).map(|(value, _)| value)
    }

    fn touch(&mut self, key: &str) {
        self.clock += 1;
        if let Some((_, used)) = self.entries.get_mut(key) {
            let name = self.order.remove(used);
            *used = self.clock;
            if let Some(name) = name {
                self.order.insert(self.clock, name);
            }
        }
    }

    fn insert(&mut self, key: String, value: V) -> Option<V> {
        self.clock += 1;
        let replaced = self.entries.insert(key.clone(), (value, self.clock)).map(|(old, used)| {
            self.order.remove(&used);
            old
        });
        self.order.insert(self.clock, key);
        replaced
    }

    fn pop_oldest(&mut self) -> Option<V> {
        let (_, key) = self.order.pop_first()?;
        self.entries.remove(&key).map(|(value, _)| value)
    }

    fn insert_bounded(&mut self, key: String, value: V, limit: usize) {
        self.insert(key, value);
        while self.len() > limit {
            if self.pop_oldest().is_none() {
                break;
            }
        }
    }
}

struct CachedTexture {
    texture: Arc<Texture>,
    bytes: usize,
    subtree_depth: u8,
}

struct VariantCache {
    textures: TextureCache,
    seen: Lru<()>,
}

struct TextureCache {
    lru: Lru<CachedTexture>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl TextureCache {
    fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self { lru: Lru::default(), bytes: 0, max_entries, max_bytes }
    }

    fn get(&mut self, key: &str) -> Option<(Arc<Texture>, u8)> {
        self.lru.get(key).map(|entry| (entry.texture.clone(), entry.subtree_depth))
    }

    fn insert(&mut self, key: String, texture: Arc<Texture>, subtree_depth: u8) {
        let entry_bytes = texture.width as usize * texture.height as usize * 20;
        if entry_bytes > self.max_bytes {
            return;
        }
        if let Some(old) = self.lru.insert(key, CachedTexture { texture, bytes: entry_bytes, subtree_depth }) {
            self.bytes -= old.bytes;
        }
        self.bytes += entry_bytes;
        while self.lru.len() > self.max_entries || self.bytes > self.max_bytes {
            let Some(evicted) = self.lru.pop_oldest() else {
                break;
            };
            self.bytes -= evicted.bytes;
        }
    }
}

struct MeshFlight {
    outcome: Mutex<Option<supermotion_3d::Result<Arc<Mesh>>>>,
    done: Condvar,
}

impl Default for MeshFlight {
    fn default() -> Self {
        Self { outcome: Mutex::new(None), done: Condvar::new() }
    }
}

struct MeshCacheState {
    cache: MeshCache,
    flights: FxHashMap<MeshKey, Arc<MeshFlight>>,
}

impl MeshCacheState {
    fn new(limit: usize) -> Self {
        Self { cache: MeshCache::new(limit), flights: FxHashMap::default() }
    }
}

struct MeshFlightGuard<'a> {
    state: &'a Mutex<MeshCacheState>,
    key: MeshKey,
    flight: Arc<MeshFlight>,
    finished: bool,
}

impl MeshFlightGuard<'_> {
    fn finish(mut self, outcome: supermotion_3d::Result<Arc<Mesh>>) -> supermotion_3d::Result<Arc<Mesh>> {
        {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.flights.remove(&self.key);
            if let Ok(mesh) = &outcome {
                state.cache.insert(self.key.clone(), mesh.clone());
            }
        }
        *self.flight.outcome.lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome.clone());
        self.flight.done.notify_all();
        self.finished = true;
        outcome
    }
}

impl Drop for MeshFlightGuard<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.state.lock().unwrap_or_else(PoisonError::into_inner).flights.remove(&self.key);
        *self.flight.outcome.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(Err(supermotion_3d::Error::new("building mesh panicked")));
        self.flight.done.notify_all();
    }
}

fn mesh_get_or_build(
    state: &Mutex<MeshCacheState>,
    key: MeshKey,
    build: &mut dyn FnMut() -> supermotion_3d::Result<Mesh>,
) -> supermotion_3d::Result<Arc<Mesh>> {
    let (flight, leader) = {
        let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mesh) = guard.cache.get(&key) {
            return Ok(mesh);
        }
        match guard.flights.get(&key) {
            Some(flight) => (flight.clone(), false),
            None => {
                let flight = Arc::new(MeshFlight::default());
                guard.flights.insert(key.clone(), flight.clone());
                (flight, true)
            }
        }
    };
    if !leader {
        let mut outcome = flight.outcome.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(found) = outcome.as_ref() {
                return found.clone();
            }
            outcome = flight.done.wait(outcome).unwrap_or_else(PoisonError::into_inner);
        }
    }
    let guard = MeshFlightGuard { state, key, flight, finished: false };
    let outcome = build().map(Arc::new);
    guard.finish(outcome)
}

pub(crate) struct SceneAssets {
    assets: Arc<AssetResolver>,
    fonts: OnceLock<SharedFonts>,
    fallback_fonts: OnceLock<Arc<FontRegistry>>,
    outlines: RwLock<FxHashMap<String, ([u8; 32], Outline)>>,
    meshes: Mutex<MeshCacheState>,
    models: Mutex<Lru<Arc<Vec<ModelPart>>>>,
    model_assets: Mutex<Lru<Arc<ModelAsset>>>,
    textures: Mutex<Lru<Arc<Texture>>>,
    env_maps: Mutex<Lru<Arc<EnvMap>>>,
    luts: Mutex<Lru<Arc<Lut3D>>>,
    svg_textures: Mutex<TextureCache>,
    scene_textures: Mutex<TextureCache>,
    canvas_textures: Mutex<TextureCache>,
    variant_textures: Mutex<VariantCache>,
    canvas_paint_count: AtomicUsize,
}

impl SceneAssets {
    pub(crate) fn new(assets: Arc<AssetResolver>) -> Self {
        Self {
            assets,
            fonts: OnceLock::new(),
            fallback_fonts: OnceLock::new(),
            outlines: RwLock::default(),
            meshes: Mutex::new(MeshCacheState::new(MAX_MESHES)),
            models: Mutex::default(),
            model_assets: Mutex::default(),
            textures: Mutex::default(),
            env_maps: Mutex::default(),
            luts: Mutex::default(),
            svg_textures: Mutex::new(TextureCache::new(MAX_SVG_TEXTURES, MAX_TEXTURE_CACHE_BYTES)),
            scene_textures: Mutex::new(TextureCache::new(MAX_SCENE_TEXTURES, MAX_TEXTURE_CACHE_BYTES)),
            canvas_textures: Mutex::new(TextureCache::new(MAX_CANVAS_TEXTURES, MAX_TEXTURE_CACHE_BYTES)),
            variant_textures: Mutex::new(VariantCache {
                textures: TextureCache::new(MAX_VARIANT_TEXTURES, MAX_VARIANT_TEXTURE_BYTES),
                seen: Lru::default(),
            }),
            canvas_paint_count: AtomicUsize::new(0),
        }
    }

    fn variant_texture(
        &self,
        key: [u8; 32],
        build: &mut dyn FnMut() -> supermotion_3d::Result<Texture>,
    ) -> supermotion_3d::Result<Arc<Texture>> {
        let key = blake3::Hash::from_bytes(key).to_hex().to_string();
        let mut cache = self.variant_textures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((texture, _)) = cache.textures.get(&key) {
            return Ok(texture);
        }
        // why: a map that moves every frame never repeats a key, and holding each one would pin its copy on the GPU.
        if cache.seen.get(&key).is_none() {
            cache.seen.insert_bounded(key, (), MAX_SEEN_VARIANTS);
            drop(cache);
            return build().map(Arc::new);
        }
        let texture = Arc::new(build()?);
        cache.textures.insert(key, texture.clone(), 0);
        Ok(texture)
    }

    #[cfg(test)]
    pub(crate) fn canvas_paint_count(&self) -> usize {
        self.canvas_paint_count.load(Ordering::Relaxed)
    }

    pub(crate) fn set_fonts(&self, fonts: SharedFonts) {
        let _ = self.fonts.set(fonts);
    }

    pub(crate) fn store_outline(&self, contours: Vec<Vec<Vec2>>) -> String {
        let digest = supermotion_3d::contours_key(&contours);
        let id = blake3::Hash::from_bytes(digest).to_hex().to_string();
        self.outlines
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id.clone())
            .or_insert_with(|| (digest, contours.into()));
        id
    }

    pub(crate) fn model_asset(&self, src: &str) -> supermotion_3d::Result<Arc<ModelAsset>> {
        let mut held = self.model_assets.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(asset) = held.get(src) {
            return Ok(asset.clone());
        }
        let asset = Arc::new(load_model(&self.assets, src)?);
        held.insert_bounded(src.to_owned(), asset.clone(), MAX_MODEL_ASSETS);
        Ok(asset)
    }

    pub(crate) fn model_parts(&self, src: &str) -> supermotion_3d::Result<Vec<ModelPart>> {
        self.model_asset(src)?.evaluate(None, 0.0, false)
    }

    pub(crate) fn font_registry(&self) -> &Arc<FontRegistry> {
        match self.fonts.get() {
            Some(shared) => shared.get(),
            None => self.fallback_fonts.get_or_init(|| Arc::new(FontRegistry::new(false))),
        }
    }
}

pub(crate) struct SeenScene {
    pub(crate) id: String,
    pub(crate) json: Arc<str>,
    pub(crate) rect: Rect,
    pub(crate) xf: Xf,
}

pub(crate) fn parse_on_cpu(assets: &SceneAssets, scene: &str) -> Result<Scene, String> {
    let mut loader = SharedLoader {
        assets,
        gpu: None,
        canvases: None,
        lists: None,
        outlines: None,
        depth: 0,
        max_subtree_depth: 0,
        variants: FxHashMap::default(),
    };
    supermotion_3d::parse_scene(scene, &mut loader).map_err(|error| error.message().to_owned())
}

pub(crate) fn flatten_on_cpu(assets: &SceneAssets, scene: &mut Value) -> Result<(), String> {
    let mut loader = SharedLoader {
        assets,
        gpu: None,
        canvases: None,
        lists: None,
        outlines: None,
        depth: 0,
        max_subtree_depth: 0,
        variants: FxHashMap::default(),
    };
    supermotion_3d::flatten_children(scene, &mut loader).map_err(|error| error.message().to_owned())
}

pub(crate) fn render_preview_rgba(
    assets: &SceneAssets,
    scene_json: &str,
    width: u32,
    height: u32,
    mode: Renderer,
) -> Result<(Vec<u8>, &'static str), String> {
    render_scene_rgba(assets, Kept { lists: None, outlines: None, canvases: None }, scene_json, width, height, mode)
}

#[derive(Clone, Copy)]
struct Kept<'a> {
    lists: Option<&'a Lists>,
    outlines: Option<&'a Outlines>,
    canvases: Option<&'a CanvasSnapshot>,
}

fn render_scene_rgba(
    assets: &SceneAssets,
    Kept { lists, outlines, canvases }: Kept<'_>,
    scene_json: &str,
    width: u32,
    height: u32,
    mode: Renderer,
) -> Result<(Vec<u8>, &'static str), String> {
    if mode != Renderer::Cpu {
        match SharedGpuContext::get() {
            Ok(shared) => match gpu_renderer(shared) {
                Ok(renderer) => {
                    let mut loader = SharedLoader {
                        assets,
                        gpu: Some(shared),
                        canvases,
                        lists,
                        outlines,
                        depth: 0,
                        max_subtree_depth: 0,
                        variants: FxHashMap::default(),
                    };
                    let scene = supermotion_3d::parse_scene(scene_json, &mut loader)
                        .map_err(|error| error.message().to_owned())?;
                    build_mips(&scene);
                    let gpu_result = renderer.encode_and_submit(&scene, width, height).and_then(|gpu_image| {
                        shared.record_vram_peak(renderer.peak_vram_bytes());
                        if let Some(reason) = renderer.take_path_fallback() {
                            log::warn!(target: nsh_media::USER_LOG_TARGET, "Scene3D GPU path tracing fallback: {reason}");
                        }
                        let read = renderer.read_image(&gpu_image);
                        renderer.recycle(gpu_image.texture);
                        read
                    });
                    match gpu_result {
                        Ok(image) => return Ok((image.rgba, "gpu")),
                        Err(error) if mode == Renderer::Gpu => return Err(error.message().to_owned()),
                        Err(error) => {
                            let _ = writeln!(
                                std::io::stderr(),
                                "supermotion: Scene3D GPU render failed ({}), falling back to CPU",
                                error.message()
                            );
                        }
                    }
                }
                Err(error) if mode == Renderer::Gpu => return Err(error),
                Err(error) => {
                    let _ = writeln!(
                        std::io::stderr(),
                        "supermotion: Scene3D GPU renderer unavailable ({error}), falling back to CPU"
                    );
                }
            },
            Err(error) if mode == Renderer::Gpu => return Err(error),
            Err(error) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "supermotion: Scene3D GPU context unavailable ({error}), falling back to CPU"
                );
            }
        }
    }
    let mut loader = SharedLoader {
        assets,
        gpu: None,
        canvases,
        lists,
        outlines,
        depth: 0,
        max_subtree_depth: 0,
        variants: FxHashMap::default(),
    };
    let scene = supermotion_3d::parse_scene(scene_json, &mut loader).map_err(|error| error.message().to_owned())?;
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let image = supermotion_3d::render(&scene, width, height, cores).map_err(|error| error.message().to_owned())?;
    Ok((image.rgba, "cpu"))
}

pub(crate) struct ThreeScenes {
    scene_assets: Arc<SceneAssets>,
    lists: Mutex<ListStore>,
    outlines: Mutex<OutlineStore>,
    state: Mutex<State>,
    counts: RenderCounts,
}

#[derive(Default)]
struct State {
    descriptions: Lru<Arc<str>>,
    description_bytes: usize,
    slots: FxHashMap<String, (String, StoredScene)>,
    rendered: Lru<Arc<Pixels>>,
    shared_draws: FxHashMap<String, Weak<SharedDraw>>,
    has_animated_svg: bool,
}

fn holds_animated_svg(scene: &Value) -> bool {
    match scene {
        Value::Object(fields) => {
            fields.get("svg").and_then(Value::as_str).is_some_and(nsh_render::is_animated_svg)
                || fields.values().any(holds_animated_svg)
        }
        Value::Array(items) => items.iter().any(holds_animated_svg),
        Value::String(nested) => nested.starts_with('{') && has_animated_texture(nested),
        _ => false,
    }
}

fn has_animated_texture(scene: &str) -> bool {
    scene.contains("svg")
        && ["<animate", "<set", "keyframes"].iter().any(|mark| scene.contains(mark))
        && serde_json::from_str(scene).is_ok_and(|scene| holds_animated_svg(&scene))
}

impl ThreeScenes {
    pub(crate) fn new(assets: Arc<AssetResolver>) -> Self {
        Self::with_assets(Arc::new(SceneAssets::new(assets)))
    }

    pub(crate) fn with_assets(scene_assets: Arc<SceneAssets>) -> Self {
        Self {
            scene_assets,
            lists: Mutex::new(ListStore::new(MAX_LIST_BYTES)),
            outlines: Mutex::new(OutlineStore::new(MAX_OUTLINE_BYTES)),
            state: Mutex::new(State::default()),
            counts: RenderCounts::default(),
        }
    }

    pub(crate) fn shared_assets(&self) -> Arc<SceneAssets> {
        self.scene_assets.clone()
    }

    pub(crate) fn set_fonts(&self, fonts: SharedFonts) {
        let _ = self.scene_assets.fonts.set(fonts);
    }

    pub(crate) fn store(&self, scene: &str) -> Result<String, Error> {
        self.intern(scene).map(|(digest, _)| digest.to_hex().to_string())
    }

    fn intern(&self, scene: &str) -> Result<(blake3::Hash, SceneText), Error> {
        check_scene_size(scene)?;
        let (after_outlines, outlines) = self.lock_outlines().collect(scene)?;
        let (collected, lists) = self.lock_lists().collect(&after_outlines)?;
        let digest = blake3::hash(collected.as_bytes());
        let hash = digest.to_hex().to_string();
        let mut state = self.lock();
        let json = if let Some(existing) = state.descriptions.get(&hash).cloned() {
            existing
        } else {
            let shared: Arc<str> = Arc::from(collected.as_ref());
            state.add_description(hash, shared.clone());
            shared
        };
        Ok((digest, SceneText { json, lists: Arc::new(lists), outlines: Arc::new(outlines) }))
    }

    pub(crate) fn store_slot(&self, id: &str, scene: &str) -> Result<String, Error> {
        let (digest, text) = self.intern(scene)?;
        let hash = digest.to_hex().to_string();
        self.lock().slots.insert(id.to_owned(), (hash.clone(), StoredScene::Single(text)));
        Ok(hash)
    }

    pub(crate) fn store_blurred_slot(&self, id: &str, scenes: &[&str]) -> Result<String, Error> {
        let samples = scenes.len().saturating_sub(1);
        if samples == 0 || samples > MAX_MOTION_BLUR_SAMPLES {
            return Err(Error::invalid(format!(
                "Scene3D: motionBlur samples must be a whole number from 1 to {MAX_MOTION_BLUR_SAMPLES}, got {samples}"
            )));
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"supermotion-3d:mb\0");
        hasher.update(&(scenes.len() as u32).to_le_bytes());
        let mut interned: Vec<(blake3::Hash, SceneText)> = Vec::with_capacity(scenes.len());
        for (index, &scene) in scenes.iter().enumerate() {
            let (digest, text) = match scenes[..index].iter().position(|&prev| prev == scene) {
                Some(existing) => interned[existing].clone(),
                None => self.intern(scene)?,
            };
            hasher.update(&(text.json.len() as u64).to_le_bytes());
            hasher.update(digest.as_bytes());
            interned.push((digest, text));
        }
        let hash = hasher.finalize().to_hex().to_string();
        let mut texts: Vec<SceneText> = interned.into_iter().map(|(_, text)| text).collect();
        let whole = texts.remove(0);
        let stored = StoredScene::Blurred { whole, subframes: Arc::from(texts) };
        self.lock().slots.insert(id.to_owned(), (hash.clone(), stored));
        Ok(hash)
    }

    pub(crate) fn store_list(&self, id: &str, json: &str) -> Result<(), Error> {
        let values = if json.starts_with("[[") {
            serde_json::from_str::<Vec<Vec<f64>>>(json).map(|rows| rows.concat())
        } else {
            serde_json::from_str(json)
        };
        let values =
            values.map_err(|error| Error::invalid(format!("Scene3D: a stored list is not numbers: {error}")))?;
        self.lock_lists().insert(id, values);
        Ok(())
    }

    pub(crate) fn store_outline_json(&self, id: &str, json: &str) -> Result<(), Error> {
        let rings: Vec<Vec<f64>> = serde_json::from_str(json)
            .map_err(|error| Error::invalid(format!("Scene3D: a stored outline is not contours: {error}")))?;
        let mut contours = Vec::with_capacity(rings.len());
        for ring in rings {
            if !ring.len().is_multiple_of(2) {
                return Err(Error::invalid(format!(
                    "Extrude3D: extrude contours need two numbers per point, not {}",
                    ring.len()
                )));
            }
            let mut points = Vec::with_capacity(ring.len() / 2);
            for pair in ring.as_chunks::<2>().0 {
                let x = pair[0] as f32;
                let y = pair[1] as f32;
                if !x.is_finite() || !y.is_finite() {
                    return Err(Error::invalid("Extrude3D: extrude contours must be finite numbers"));
                }
                points.push(Vec2::new(x, y));
            }
            contours.push(points);
        }
        self.lock_outlines().insert(id, contours);
        Ok(())
    }

    fn lock_lists(&self) -> std::sync::MutexGuard<'_, ListStore> {
        self.lists.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_outlines(&self) -> std::sync::MutexGuard<'_, OutlineStore> {
        self.outlines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn assets(&self) -> &SceneAssets {
        &self.scene_assets
    }

    pub(crate) fn seen(&self, list: &DisplayList) -> Vec<SeenScene> {
        let mut found = Vec::new();
        placed(list, |_, item, pose| {
            if let DisplayItem::Image(image) = item
                && let Some(key) = image.key.strip_prefix(RESOLVED)
                && let Some((id, json)) = self.description_of(key.split(['+', '@']).next().unwrap_or(key))
            {
                found.push(SeenScene { id, json, rect: image.rect, xf: pose.xf });
            }
        });
        found
    }

    pub(crate) fn picture_of(
        &self,
        list: &DisplayList,
        scene: &str,
        size: (u32, u32),
        mode: Renderer,
    ) -> Result<Vec<u8>, Error> {
        let (canvases, _) = snapshot_named_canvases(list)?;
        let (_, lists) = self.lock_lists().collect(scene)?;
        let outlines = self.lock_outlines().collect_hashes(scene);
        let kept = Kept {
            lists: (!lists.is_empty()).then_some(&lists),
            outlines: (!outlines.is_empty()).then_some(&outlines),
            canvases: canvases.as_deref(),
        };
        render_scene_rgba(&self.scene_assets, kept, scene, size.0, size.1, mode)
            .map(|(rgba, _)| rgba)
            .map_err(Error::invalid)
    }

    fn description_of(&self, hash: &str) -> Option<(String, Arc<str>)> {
        let mut state = self.lock();
        let slot = state.slots.iter().filter(|(_, (held, _))| held.as_str() == hash).min_by_key(|(id, _)| *id);
        if let Some((id, (_, stored))) = slot {
            let (StoredScene::Single(text) | StoredScene::Blurred { whole: text, .. }) = stored;
            return Some((id.clone(), text.json.clone()));
        }
        state.descriptions.get(hash).map(|json| (hash.to_owned(), json.clone()))
    }

    pub(crate) fn drew_animated_svg(&self) -> bool {
        self.lock().has_animated_svg
    }

    pub(crate) fn drop_slot(&self, id: &str) {
        self.lock().slots.remove(id);
    }

    pub(crate) fn store_outline(&self, contours: Vec<Vec<Vec2>>) -> String {
        // why: JS keeps a mounted Text3D's handle, so an outline stays until the ThreeScenes of its render drops.
        self.scene_assets.store_outline(contours)
    }

    pub(crate) fn model_parts(&self, src: &str) -> supermotion_3d::Result<Vec<ModelPart>> {
        self.scene_assets.model_parts(src)
    }

    pub(crate) fn model_info(&self, src: &str) -> supermotion_3d::Result<ModelInfo> {
        self.scene_assets.model_asset(src)?.info()
    }

    pub(crate) fn model_pose(&self, src: &str, posing: &Value) -> supermotion_3d::Result<Vec<(String, Mat4)>> {
        supermotion_3d::posed_nodes(self.scene_assets.model_asset(src)?.as_ref(), posing)
    }

    #[cfg(test)]
    pub(crate) fn description_count(&self) -> usize {
        self.lock().descriptions.len()
    }

    #[cfg(test)]
    pub(crate) fn canvas_paint_count(&self) -> usize {
        self.scene_assets.canvas_paint_count()
    }

    pub(crate) fn resolve(&self, list: &mut DisplayList, crop: Option<Crop>) -> Result<(), Error> {
        let (canvases, canvases_key) = snapshot_named_canvases(list)?;
        let pixel_ratio = list.pixel_ratio();
        let mut views = crop.map(|crop| cropped_views(list, crop)).unwrap_or_default().into_iter();
        let mut failure = None;
        list.visit_top_and_nested_mut(&mut |item, nested| {
            if let DisplayItem::Image(image) = item
                && image.key.starts_with(CARRIER)
            {
                let view = if nested { None } else { views.next().flatten() };
                if failure.is_none()
                    && let Err(error) =
                        self.resolve_image(image, pixel_ratio, view, canvases.as_ref(), canvases_key.as_deref())
                {
                    failure = Some(error);
                }
            }
        });
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resolve_image(
        &self,
        image: &mut ImageItem,
        pixel_ratio: f32,
        view: Option<Edges>,
        canvases: Option<&Arc<CanvasSnapshot>>,
        canvases_key: Option<&str>,
    ) -> Result<(), Error> {
        if image.rect.width <= 0.0 || image.rect.height <= 0.0 {
            if let Some(token) = picture_hash(&image.key) {
                let slot_key = slot_token(token);
                let mut state = self.lock();
                let hash = state.slots.get(slot_key).map(|(hash, _)| hash.clone());
                state.descriptions.touch(hash.as_deref().unwrap_or(token));
            }
            image.key = Arc::from("supermotion-3d:unseen");
            image.pixels =
                Some(Arc::new(Pixels { width: 1, height: 1, rgba: Arc::new(vec![0; 4]).into(), premultiplied: false }));
            return Ok(());
        }
        let rest = image.key.strip_prefix(CARRIER).unwrap_or_default().to_owned();
        let (token, size) =
            rest.split_once('/').ok_or_else(|| Error::invalid("a 3D picture has no scene hash and size"))?;
        let (size, output) = size.split_once('/').map_or((size, None), |(size, name)| (size, Some(name)));
        let (width, height) = parse_size(size)?;
        let (width, height) = (device_pixels(width, pixel_ratio), device_pixels(height, pixel_ratio));
        let part = match output {
            Some(name) => Part::Output(name),
            None => Part::Window(view.and_then(|view| window_of(view, image.rect, (width, height)))),
        };
        let (key, pixels) = self.resolve_picture(token, width, height, part, canvases, canvases_key)?;
        image.key = Arc::from(format!("{RESOLVED}{key}"));
        image.natural_size = Some(Size::new(width as f32, height as f32));
        image.pixels = Some(pixels);
        Ok(())
    }

    #[cfg(test)]
    fn picture(&self, token: &str, width: u32, height: u32) -> Result<Arc<Pixels>, Error> {
        self.resolve_picture(token, width, height, Part::Window(None), None, None).map(|(_, pixels)| pixels)
    }

    fn resolve_picture(
        &self,
        token: &str,
        width: u32,
        height: u32,
        part: Part,
        canvases: Option<&Arc<CanvasSnapshot>>,
        canvases_key: Option<&str>,
    ) -> Result<(String, Arc<Pixels>), Error> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let slot_key = slot_token(token);
        let (hash, slot_description) = match state.slots.get(slot_key) {
            Some((hash, description)) => (hash.clone(), Some(description.clone())),
            None => (token.to_owned(), None),
        };
        state.descriptions.touch(&hash);
        let effective_hash = match canvases_key {
            Some(canvases_key) => format!("{hash}+c:{canvases_key}"),
            None => hash.clone(),
        };
        let key = picture_key(&effective_hash, width, height, part);
        if let Some(pixels) = state.rendered.get(&key) {
            return Ok((key, pixels.clone()));
        }
        let stored = match (slot_description, state.descriptions.get(&hash)) {
            (Some(stored), _) => stored,
            (None, Some(json)) => {
                let (_, lists) = self.lock_lists().collect(json)?;
                let outlines = self.lock_outlines().collect_hashes(json);
                StoredScene::Single(SceneText {
                    json: json.clone(),
                    lists: Arc::new(lists),
                    outlines: Arc::new(outlines),
                })
            }
            (None, None) => return Err(Error::invalid("a 3D picture names a scene that was not stored")),
        };
        let new_scene = || Arc::new(LazyScene::new(stored, self.scene_assets.clone(), canvases.cloned()));
        let counts = self.counts.clone();
        let (scene, window, shared, rgba) = match part {
            Part::Window(window) => {
                let scene = new_scene();
                let on_cpu = scene.clone();
                let rgba = PixelBytes::lazy(move || {
                    let scenes = on_cpu.get_traced()?;
                    let drawn = counts
                        .render(|threads| {
                            supermotion_3d::render_window(&refs(&scenes), (width, height), window, threads)
                        })
                        .map(|image| image.rgba);
                    on_cpu.forget_cpu();
                    drawn
                });
                (scene, window, None, rgba)
            }
            Part::Output(name) => {
                let draw_key = picture_key(&effective_hash, width, height, Part::Window(None));
                let draw = state.shared_draw(draw_key, || SharedDraw::new(new_scene(), width, height));
                let name: Arc<str> = Arc::from(name);
                let (on_cpu, named) = (draw.clone(), name.clone());
                let rgba = PixelBytes::lazy(move || on_cpu.pixels(&named, &counts));
                (draw.scene.clone(), None, Some((draw, name)), rgba)
            }
        };
        let pixels = Arc::new(Pixels { width, height, rgba, premultiplied: false });
        hold_for_gpu(&pixels, scene, window, shared);
        state.rendered.insert(key.clone(), pixels.clone());
        while state.rendered.len() > MAX_RENDERED {
            state.rendered.pop_oldest();
        }
        Ok((key, pixels))
    }
}

impl State {
    fn shared_draw(&mut self, key: String, make: impl FnOnce() -> SharedDraw) -> Arc<SharedDraw> {
        if let Some(draw) = self.shared_draws.get(&key).and_then(Weak::upgrade) {
            return draw;
        }
        self.shared_draws.retain(|_, draw| draw.strong_count() > 0);
        let draw = Arc::new(make());
        self.shared_draws.insert(key, Arc::downgrade(&draw));
        draw
    }

    fn add_description(&mut self, hash: String, scene: Arc<str>) {
        self.has_animated_svg = self.has_animated_svg || has_animated_texture(&scene);
        self.description_bytes += scene.len();
        self.descriptions.insert(hash, scene);
        while self.descriptions.len() > MAX_DESCRIPTIONS || self.description_bytes > MAX_DESCRIPTION_BYTES {
            let Some(text) = self.descriptions.pop_oldest() else {
                break;
            };
            self.description_bytes -= text.len();
        }
    }
}

fn cpu_render_threads(cores: usize, busy: usize) -> usize {
    if busy > 1 { 1 } else { cores.max(1) }
}

fn slot_token(token: &str) -> &str {
    token.split_once('_').map_or(token, |(slot, _)| slot)
}

fn picture_hash(key: &str) -> Option<&str> {
    key.strip_prefix(CARRIER)?.split_once('/').map(|(hash, _)| hash)
}

#[derive(Clone, Copy)]
enum Part<'a> {
    Window(Option<Window>),
    Output(&'a str),
}

fn picture_key(hash: &str, width: u32, height: u32, part: Part) -> String {
    let part = match part {
        Part::Window(None) => String::new(),
        Part::Window(Some(part)) => format!("+{},{},{},{}", part.x, part.y, part.width, part.height),
        Part::Output(name) => format!("+out:{name}"),
    };
    format!("{hash}@{width}x{height}{part}")
}

const SAMPLING_MARGIN: f32 = 8.0;

fn cropped_views(list: &DisplayList, crop: Crop) -> Vec<Option<Edges>> {
    let pulls_from_elsewhere = list.items().iter().any(|item| {
        matches!(
            item,
            DisplayItem::SaveLayerFilter { .. }
                | DisplayItem::BackdropFilter { .. }
                | DisplayItem::SaveLayerShader { .. }
                | DisplayItem::ShaderBackdrop { .. }
        )
    });
    let (from, to) = (|at: u32| at as f32 - SAMPLING_MARGIN, |at: u32| at as f32 + SAMPLING_MARGIN);
    let area = Rect::new(
        from(crop.x),
        from(crop.y),
        to(crop.x + crop.width) - from(crop.x),
        to(crop.y + crop.height) - from(crop.y),
    );
    let mut views = Vec::new();
    placed(list, |_, item, pose| {
        if let DisplayItem::Image(image) = item
            && image.key.starts_with(CARRIER)
        {
            let whole = pulls_from_elsewhere || !pose.exact || image.blur > 0.0;
            views.push(if whole { None } else { pose.xf.inverse().map(|inverse| inverse.edges(area)) });
        }
    });
    views
}

fn window_of(view: Edges, rect: Rect, (width, height): (u32, u32)) -> Option<Window> {
    let (across, down) = (width as f32 / rect.width, height as f32 / rect.height);
    let fills = (across - down).abs() * rect.width.max(rect.height) <= 2.0;
    let span = |from: f32, to: f32, scale: f32, pixels: u32| {
        let first = ((from * scale - SAMPLING_MARGIN).floor().max(0.0) as u32).min(pixels - 1);
        let last = ((to * scale + SAMPLING_MARGIN).ceil().max(0.0) as u32).clamp(first + 1, pixels);
        (first, last - first)
    };
    let (x, wide) = span(view.left - rect.x, view.right - rect.x, across, width);
    let (y, tall) = span(view.top - rect.y, view.bottom - rect.y, down, height);
    fills.then_some(Window { x, y, width: wide, height: tall })
}

fn device_pixels(side: u32, pixel_ratio: f32) -> u32 {
    (side as f32 * pixel_ratio).round().max(1.0) as u32
}

fn parse_size(size: &str) -> Result<(u32, u32), Error> {
    let (width, height) = size
        .split_once('x')
        .and_then(|(width, height)| Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)))
        .ok_or_else(|| Error::invalid("a 3D picture size must be WIDTHxHEIGHT"))?;
    if width == 0 || height == 0 {
        return Err(Error::invalid("a 3D picture needs a width and height above 0"));
    }
    Ok((width, height))
}

struct SharedLoader<'a> {
    assets: &'a SceneAssets,
    gpu: Option<&'a SharedGpuContext>,
    canvases: Option<&'a CanvasSnapshot>,
    lists: Option<&'a Lists>,
    outlines: Option<&'a Outlines>,
    depth: u8,
    max_subtree_depth: u8,
    variants: FxHashMap<[u8; 32], Arc<Texture>>,
}

fn read(assets: &AssetResolver, src: &str) -> supermotion_3d::Result<Vec<u8>> {
    let path = resolve_media(src, assets, "3D asset").map_err(|error| supermotion_3d::Error::new(error.to_string()))?;
    std::fs::read(&path).map_err(|error| supermotion_3d::Error::new(format!("reading {}: {error}", path.display())))
}

fn model_file(assets: &AssetResolver, src: &str, name: &str) -> supermotion_3d::Result<PathBuf> {
    if crate::remote::is_remote(src) {
        return Err(supermotion_3d::Error::new(format!(
            "the model {src} names the file \"{name}\": a model loaded from a URL must be one self-contained .glb"
        )));
    }
    let model =
        resolve_media(src, assets, "3D asset").map_err(|error| supermotion_3d::Error::new(error.to_string()))?;
    let folder = model.parent().unwrap_or(assets.root());
    let path = supermotion_3d::resolve_gltf_file(folder, assets.root(), name)?;
    assets.note(&path);
    Ok(path)
}

fn in_file<T>(src: &str, result: supermotion_3d::Result<T>) -> supermotion_3d::Result<T> {
    result.map_err(|error| match src.starts_with("data:") || error.message().contains(src) {
        true => error,
        false => supermotion_3d::Error::new(format!("{src}: {error}")),
    })
}

fn load_model(assets: &AssetResolver, src: &str) -> supermotion_3d::Result<ModelAsset> {
    static WARNED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let bytes = read(assets, src)?;
    let loaded = supermotion_3d::load_model_asset_with(&bytes, &mut |name| {
        let path = model_file(assets, src, name)?;
        std::fs::read(&path).map_err(|error| supermotion_3d::Error::new(format!("reading {}: {error}", path.display())))
    });
    let asset = in_file(src, loaded)?;
    if !asset.warnings().is_empty() {
        let warning = format!("warning: 3D model {src}: {}", asset.warnings().join("; "));
        if WARNED.lock().unwrap_or_else(PoisonError::into_inner).insert(warning.clone()) {
            let _ = writeln!(std::io::stderr(), "{warning}");
        }
    }
    Ok(asset)
}

fn read_confined_svg_asset(assets: &AssetResolver, href: &str) -> Option<Vec<u8>> {
    if href.is_empty() {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return None;
    }
    let rel = if lower.starts_with("asset:") {
        let rest = &href[6..];
        let rest = rest.strip_prefix("//").unwrap_or(rest).trim_start_matches('/');
        if let Some(registered) = assets.files().get(rest) {
            assets.note(registered);
            return std::fs::read(registered).ok();
        }
        rest
    } else {
        if let Some((scheme, _)) = href.split_once(':')
            && scheme.len() > 1
            && !scheme.contains('/')
            && !scheme.contains('\\')
        {
            return None;
        }
        href
    };
    let rel_path = Path::new(rel);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return None;
    }
    let root = std::fs::canonicalize(assets.root()).ok()?;
    assets.note(&root.join(rel_path));
    let candidate = std::fs::canonicalize(root.join(rel_path)).ok()?;
    if !candidate.starts_with(&root) {
        return None;
    }
    std::fs::read(&candidate).ok()
}

fn encode_embed_png(width: u32, height: u32, rgba: &[u8]) -> supermotion_3d::Result<Vec<u8>> {
    let stored_blocks = rgba.len() / 65_535 + 1;
    let mut bytes = Vec::with_capacity(rgba.len() + height as usize + stored_blocks * 5 + 128);
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    // why: stored deflate blocks skip Huffman compression and Skia's inflate while keeping SkPngCodec's exact premul path.
    encoder.set_compression(png::Compression::NoCompression);
    encoder.set_filter(png::Filter::NoFilter);
    let mut writer = encoder.write_header().map_err(|error| supermotion_3d::Error::new(error.to_string()))?;
    writer.write_image_data(rgba).map_err(|error| supermotion_3d::Error::new(error.to_string()))?;
    writer.finish().map_err(|error| supermotion_3d::Error::new(error.to_string()))?;
    Ok(bytes)
}

fn depth_exceeded() -> supermotion_3d::Error {
    supermotion_3d::Error::new(format!("nested 3D scene exceeds maximum nesting depth of {MAX_NESTING_DEPTH}"))
}

impl SharedLoader<'_> {
    fn render_child_rgba(&self, scene_json: &str, width: u32, height: u32) -> supermotion_3d::Result<(Vec<u8>, u8)> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(depth_exceeded());
        }
        let mut child_loader = SharedLoader {
            assets: self.assets,
            gpu: self.gpu,
            canvases: self.canvases,
            lists: None,
            outlines: None,
            depth: self.depth + 1,
            max_subtree_depth: 0,
            variants: FxHashMap::default(),
        };
        let child_scene = supermotion_3d::parse_scene(scene_json, &mut child_loader)?;
        let subtree_depth = 1u8.saturating_add(child_loader.max_subtree_depth);
        let rgba = if let Some(shared) = self.gpu {
            let renderer = gpu_renderer(shared).map_err(supermotion_3d::Error::new)?;
            build_mips(&child_scene);
            let gpu_image = renderer.encode_and_submit(&child_scene, width, height)?;
            shared.record_vram_peak(renderer.peak_vram_bytes());
            if let Some(reason) = renderer.take_path_fallback() {
                log::warn!(target: nsh_media::USER_LOG_TARGET, "Scene3D GPU path tracing fallback: {reason}");
            }
            let image = renderer.read_image(&gpu_image)?;
            renderer.recycle(gpu_image.texture);
            image.rgba
        } else {
            let threads = usize::from(self.gpu.is_none());
            supermotion_3d::render(&child_scene, width, height, threads)?.rgba
        };
        Ok((rgba, subtree_depth))
    }
}

impl Assets for SharedLoader<'_> {
    fn stored(&mut self, id: &str) -> supermotion_3d::Result<Arc<[f64]>> {
        self.lists
            .and_then(|lists| lists.get(id))
            .map(|(_, list)| list.clone())
            .ok_or_else(|| supermotion_3d::Error::new(format!("the list {id} was not stored")))
    }

    fn stored_digest(&mut self, id: &str) -> Option<[u8; 32]> {
        self.lists.and_then(|lists| lists.get(id)).map(|&(digest, _)| digest)
    }

    fn cached_mesh(&mut self, key: &MeshKey) -> Option<Arc<Mesh>> {
        self.assets.meshes.lock().unwrap_or_else(PoisonError::into_inner).cache.get(key)
    }

    fn bake(&mut self, key: &str) -> supermotion_3d::Result<Arc<Bake>> {
        crate::bake::shared().by_key(key, crate::remote::current().cache()).map_err(supermotion_3d::Error::new)
    }

    fn model(&mut self, src: &str) -> supermotion_3d::Result<Arc<Vec<ModelPart>>> {
        if let Some(parts) = self.assets.models.lock().unwrap_or_else(PoisonError::into_inner).get(src) {
            return Ok(parts.clone());
        }
        let parts = Arc::new(self.assets.model_asset(src)?.evaluate(None, 0.0, false)?);
        self.assets.models.lock().unwrap_or_else(PoisonError::into_inner).insert_bounded(
            src.to_owned(),
            parts.clone(),
            MAX_MODELS,
        );
        Ok(parts)
    }

    fn model_asset(&mut self, src: &str) -> supermotion_3d::Result<Option<Arc<ModelAsset>>> {
        self.assets.model_asset(src).map(Some)
    }

    fn texture(&mut self, src: &str) -> supermotion_3d::Result<Arc<Texture>> {
        if let Some(texture) = self.assets.textures.lock().unwrap_or_else(PoisonError::into_inner).get(src) {
            return Ok(texture.clone());
        }
        let texture = Arc::new(match src.strip_prefix(crate::bake::picture::CARRIER) {
            Some(rest) => {
                let picture = crate::bake::picture::read(rest).map_err(supermotion_3d::Error::new)?;
                Texture::from_srgb_rgba8(picture.width, picture.height, &picture.rgba)?
            }
            None => in_file(src, Texture::from_encoded(&read(&self.assets.assets, src)?))?,
        });
        self.assets.textures.lock().unwrap_or_else(PoisonError::into_inner).insert_bounded(
            src.to_owned(),
            texture.clone(),
            MAX_TEXTURES,
        );
        Ok(texture)
    }

    fn derived_texture(
        &mut self,
        key: [u8; 32],
        build: &mut dyn FnMut() -> supermotion_3d::Result<Texture>,
    ) -> supermotion_3d::Result<Arc<Texture>> {
        let key = format!("\0derived:{}", blake3::Hash::from_bytes(key).to_hex());
        let mut textures = self.assets.textures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(texture) = textures.get(&key) {
            return Ok(texture.clone());
        }
        let texture = Arc::new(build()?);
        textures.insert_bounded(key, texture.clone(), MAX_TEXTURES);
        Ok(texture)
    }

    fn variant_texture(
        &mut self,
        key: [u8; 32],
        build: &mut dyn FnMut() -> supermotion_3d::Result<Texture>,
    ) -> supermotion_3d::Result<Arc<Texture>> {
        // why: two maps of one frame can share a key, which must not count as the key repeating in another frame.
        if let Some(texture) = self.variants.get(&key) {
            return Ok(texture.clone());
        }
        let texture = self.assets.variant_texture(key, build)?;
        self.variants.insert(key, texture.clone());
        Ok(texture)
    }

    fn env_map(&mut self, src: &str) -> supermotion_3d::Result<Arc<EnvMap>> {
        if let Some(map) = self.assets.env_maps.lock().unwrap_or_else(PoisonError::into_inner).get(src) {
            return Ok(map.clone());
        }
        let map = Arc::new(in_file(src, EnvMap::load(&read(&self.assets.assets, src)?))?);
        self.assets.env_maps.lock().unwrap_or_else(PoisonError::into_inner).insert_bounded(
            src.to_owned(),
            map.clone(),
            MAX_ENV_MAPS,
        );
        Ok(map)
    }

    fn generated_env_map(
        &mut self,
        key: &str,
        build: &mut dyn FnMut() -> supermotion_3d::Result<EnvMap>,
    ) -> supermotion_3d::Result<Arc<EnvMap>> {
        if let Some(map) = self.assets.env_maps.lock().unwrap_or_else(PoisonError::into_inner).get(key) {
            return Ok(map.clone());
        }
        let map = Arc::new(build()?);
        self.assets.env_maps.lock().unwrap_or_else(PoisonError::into_inner).insert_bounded(
            key.to_owned(),
            map.clone(),
            MAX_ENV_MAPS,
        );
        Ok(map)
    }

    fn lut(&mut self, src: &str) -> supermotion_3d::Result<Arc<Lut3D>> {
        if let Some(lut) = self.assets.luts.lock().unwrap_or_else(PoisonError::into_inner).get(src) {
            return Ok(lut.clone());
        }
        let lut = Arc::new(in_file(src, Lut3D::from_bytes(&read(&self.assets.assets, src)?))?);
        self.assets.luts.lock().unwrap_or_else(PoisonError::into_inner).insert_bounded(
            src.to_owned(),
            lut.clone(),
            MAX_LUTS,
        );
        Ok(lut)
    }

    fn font(&mut self, src: &str) -> supermotion_3d::Result<Vec<u8>> {
        read(&self.assets.assets, src)
    }

    fn outline(&mut self, id: &str) -> supermotion_3d::Result<Outline> {
        self.outline_with_key(id).map(|(outline, _)| outline)
    }

    fn outline_with_key(&mut self, id: &str) -> supermotion_3d::Result<supermotion_3d::KeyedOutline> {
        if let Some((digest, outline)) = self.outlines.and_then(|outlines| outlines.get(id)) {
            return Ok((outline.clone(), Some(*digest)));
        }
        self.assets
            .outlines
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|(digest, outline)| (outline.clone(), Some(*digest)))
            .ok_or_else(|| supermotion_3d::Error::new(format!("Text3D: the outline {id} is no longer held")))
    }

    fn mesh(
        &mut self,
        key: MeshKey,
        build: &mut dyn FnMut() -> supermotion_3d::Result<Mesh>,
    ) -> supermotion_3d::Result<Arc<Mesh>> {
        mesh_get_or_build(&self.assets.meshes, key, build)
    }

    fn svg_texture(
        &mut self,
        svg: &str,
        width: u32,
        height: u32,
        embeds: &[(String, SvgEmbed)],
    ) -> supermotion_3d::Result<Arc<Texture>> {
        if embeds.iter().any(|(_, embed)| matches!(embed, SvgEmbed::Scene { .. })) && self.depth >= MAX_NESTING_DEPTH {
            return Err(depth_exceeded());
        }
        let fonts = self.assets.font_registry();
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[u8::from(self.gpu.is_some()), u8::from(fonts.system_fonts())]);
        hasher.update(&fonts.version().to_le_bytes());
        hasher.update(&width.to_le_bytes());
        hasher.update(&height.to_le_bytes());
        hasher.update(&(svg.len() as u64).to_le_bytes());
        hasher.update(svg.as_bytes());
        hasher.update(&(embeds.len() as u64).to_le_bytes());
        for (name, embed) in embeds {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            match embed {
                SvgEmbed::Image(src) => {
                    hasher.update(&[0]);
                    hasher.update(&(src.len() as u64).to_le_bytes());
                    hasher.update(src.as_bytes());
                }
                SvgEmbed::Scene { scene_json, width: ew, height: eh } => {
                    hasher.update(&[1]);
                    hasher.update(&ew.to_le_bytes());
                    hasher.update(&eh.to_le_bytes());
                    hasher.update(&(scene_json.len() as u64).to_le_bytes());
                    hasher.update(scene_json.as_bytes());
                }
            }
        }
        let cache_key = hasher.finalize().to_hex().to_string();
        if let Some((cached, subtree_depth)) =
            self.assets.svg_textures.lock().unwrap_or_else(PoisonError::into_inner).get(&cache_key)
        {
            if self.depth.saturating_add(subtree_depth) > MAX_NESTING_DEPTH {
                return Err(depth_exceeded());
            }
            self.max_subtree_depth = self.max_subtree_depth.max(subtree_depth);
            return Ok(cached);
        }

        let mut subtree_depth = 0u8;
        let mut resolved_embeds: HashMap<String, SvgImageData> = HashMap::with_capacity(embeds.len());
        for (name, embed) in embeds {
            let bytes = match embed {
                SvgEmbed::Image(src) => {
                    if src.starts_with("data:") {
                        nsh_render::decode_data_uri(src).map_err(supermotion_3d::Error::new)?
                    } else {
                        read(&self.assets.assets, src)?
                    }
                }
                SvgEmbed::Scene { scene_json, width: ew, height: eh } => {
                    let (rgba, child_depth) = self.render_child_rgba(scene_json, *ew, *eh)?;
                    subtree_depth = subtree_depth.max(child_depth);
                    encode_embed_png(*ew, *eh, &rgba)?
                }
            };
            resolved_embeds.insert(name.clone(), SvgImageData::from_vec(bytes));
        }

        let resolver = self.assets.assets.clone();
        let rgba = rasterize_svg_rgba8(svg.as_bytes(), width, height, fonts, move |href| {
            if let Some(id) = href.strip_prefix("embed:")
                && let Some(data) = resolved_embeds.get(id)
            {
                return Some(data.clone());
            }
            if let Some(data) = resolved_embeds.get(href) {
                return Some(data.clone());
            }
            read_confined_svg_asset(&resolver, href).map(SvgImageData::from_vec)
        })
        .map_err(supermotion_3d::Error::new)?;

        let texture = Arc::new(Texture::from_srgb_rgba8_arc(width, height, rgba)?);
        self.max_subtree_depth = self.max_subtree_depth.max(subtree_depth);
        self.assets.svg_textures.lock().unwrap_or_else(PoisonError::into_inner).insert(
            cache_key,
            texture.clone(),
            subtree_depth,
        );
        Ok(texture)
    }

    fn scene_texture(&mut self, scene_json: &str, width: u32, height: u32) -> supermotion_3d::Result<Arc<Texture>> {
        if self.depth >= MAX_NESTING_DEPTH {
            return Err(depth_exceeded());
        }
        let fonts = self.assets.font_registry();
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[u8::from(self.gpu.is_some()), u8::from(fonts.system_fonts())]);
        hasher.update(&fonts.version().to_le_bytes());
        hasher.update(&width.to_le_bytes());
        hasher.update(&height.to_le_bytes());
        hasher.update(scene_json.as_bytes());
        let cache_key = hasher.finalize().to_hex().to_string();
        if let Some((cached, subtree_depth)) =
            self.assets.scene_textures.lock().unwrap_or_else(PoisonError::into_inner).get(&cache_key)
        {
            if self.depth.saturating_add(subtree_depth) > MAX_NESTING_DEPTH {
                return Err(depth_exceeded());
            }
            self.max_subtree_depth = self.max_subtree_depth.max(subtree_depth);
            return Ok(cached);
        }
        let (rgba, subtree_depth) = self.render_child_rgba(scene_json, width, height)?;
        let texture = Arc::new(Texture::from_srgb_rgba8_owned(width, height, rgba)?);
        self.max_subtree_depth = self.max_subtree_depth.max(subtree_depth);
        self.assets.scene_textures.lock().unwrap_or_else(PoisonError::into_inner).insert(
            cache_key,
            texture.clone(),
            subtree_depth,
        );
        Ok(texture)
    }

    fn canvas_texture(
        &mut self,
        name: &str,
        width: u32,
        height: u32,
        linear: bool,
    ) -> supermotion_3d::Result<Arc<Texture>> {
        if !(1..=MAX_CANVAS_SIDE).contains(&width) || !(1..=MAX_CANVAS_SIDE).contains(&height) {
            return Err(supermotion_3d::Error::new(format!(
                "canvasTexture \"{name}\": dimensions must be from 1 to {MAX_CANVAS_SIDE}, got {width}x{height}"
            )));
        }
        let Some((item_hash, item)) = self.canvases.and_then(|canvases| canvases.get(name)) else {
            return Err(supermotion_3d::Error::new(format!(
                "canvasTexture: no <Canvas name=\"{name}\"> was found in this frame"
            )));
        };
        let mut resolved_images: FxHashMap<Arc<str>, Vec<u8>> = FxHashMap::default();
        for image in item.drawing.images() {
            if resolved_images.contains_key(&image.uri) {
                continue;
            }
            let bytes = if image.uri.starts_with("data:") {
                nsh_render::decode_data_uri(&image.uri).ok()
            } else {
                read_confined_svg_asset(&self.assets.assets, &image.uri)
            };
            if let Some(bytes) = bytes {
                resolved_images.insert(image.uri.clone(), bytes);
            }
        }
        let fonts = self.assets.font_registry();
        let mut hasher = blake3::Hasher::new();
        hasher.update(item_hash);
        hasher.update(&width.to_le_bytes());
        hasher.update(&height.to_le_bytes());
        hasher.update(&[u8::from(linear), u8::from(item.rtl), u8::from(fonts.system_fonts())]);
        hasher.update(&fonts.version().to_le_bytes());
        let mut image_keys: Vec<&str> = resolved_images.keys().map(AsRef::as_ref).collect();
        image_keys.sort_unstable();
        hasher.update(&(image_keys.len() as u64).to_le_bytes());
        for key in image_keys {
            hasher.update(&(key.len() as u64).to_le_bytes());
            hasher.update(key.as_bytes());
            let bytes = &resolved_images[key];
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        let cache_key = hasher.finalize().to_hex().to_string();
        if let Some((cached, _)) =
            self.assets.canvas_textures.lock().unwrap_or_else(PoisonError::into_inner).get(&cache_key)
        {
            return Ok(cached);
        }
        self.assets.canvas_paint_count.fetch_add(1, Ordering::Relaxed);
        let rgba = render_canvas_rgba(&item.drawing, &item.slots, width, height, 1.0, item.rtl, fonts.clone(), |uri| {
            resolved_images.get(uri).cloned()
        })
        .map_err(supermotion_3d::Error::new)?;
        let texture = Arc::new(if linear {
            Texture::from_linear_rgba8_owned(width, height, rgba)?
        } else {
            Texture::from_srgb_rgba8_owned(width, height, rgba)?
        });
        self.assets.canvas_textures.lock().unwrap_or_else(PoisonError::into_inner).insert(
            cache_key,
            texture.clone(),
            0,
        );
        Ok(texture)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nsh_scene::{
        DisplayItem, DisplayList,
        display::{AxisPosition, ImageFit, ImageItem, PixelBytes, Pixels, Radii, Rect, Rgba, Size},
    };

    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{CARRIER, MAX_DESCRIPTION_BYTES, MAX_DESCRIPTIONS, MAX_SCENE_BYTES, ThreeScenes};
    use crate::{Crop, assets::AssetResolver};

    const EMPTY_SCENE: &str = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","objects":[]}"#;

    #[test]
    fn a_traced_picture_is_traced_before_the_painter_takes_it() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let assets = Arc::new(AssetResolver::new(dir.path(), &[]).expect("a resolver"));
        let assets = Arc::new(super::SceneAssets::new(assets));
        let traced = EMPTY_SCENE.replacen('{', r#"{"quality":{"mode":"path","samples":1,"bounces":1},"#, 1);
        for (scene, early) in [(traced.as_str(), true), (EMPTY_SCENE, false)] {
            let stored = super::StoredScene::Single(super::SceneText {
                json: scene.into(),
                lists: Arc::default(),
                outlines: Arc::default(),
            });
            let scene = Arc::new(super::LazyScene::new(stored, assets.clone(), None));
            let picture = super::GpuPicture {
                scene,
                width: 4,
                height: 4,
                window: None,
                shared: None,
                texture: Default::default(),
            };
            let made = Arc::new(AtomicBool::new(false));
            let flag = made.clone();
            let rgba = PixelBytes::lazy(move || {
                flag.store(true, Ordering::Relaxed);
                Ok(vec![0; 64])
            });
            let pixels = Pixels { width: 4, height: 4, rgba, premultiplied: false };
            super::prepare_picture(&picture, &pixels, None).expect("prepares");
            assert_eq!(made.load(Ordering::Relaxed), early, "{early}");
        }
    }

    fn scenes() -> (tempfile::TempDir, ThreeScenes) {
        let dir = tempfile::tempdir().expect("a temp dir");
        let assets = AssetResolver::new(dir.path(), &[]).expect("a resolver");
        (dir, ThreeScenes::new(Arc::new(assets)))
    }

    fn stored(scenes: &ThreeScenes, scene: &str) -> String {
        scenes.store(scene).expect("the scene is stored")
    }

    fn carrier(hash: &str, width: u32, height: u32, visible: bool) -> DisplayItem {
        DisplayItem::Image(Box::new(ImageItem {
            rect: Rect::new(0.0, 0.0, if visible { 64.0 } else { 0.0 }, 48.0),
            radii: Radii::default(),
            key: Arc::from(format!("{CARRIER}{hash}/{width}x{height}")),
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

    #[test]
    fn equal_scenes_share_a_hash_and_the_store_is_bounded() {
        let (_dir, scenes) = scenes();
        let first = stored(&scenes, EMPTY_SCENE);
        assert_eq!(first, stored(&scenes, EMPTY_SCENE));
        assert_ne!(first, stored(&scenes, r#"{"other":true}"#));
        for index in 0..MAX_DESCRIPTIONS * 2 {
            stored(&scenes, &format!(r#"{{"n":{index}}}"#));
        }
        let state = scenes.lock();
        assert!(state.descriptions.len() <= MAX_DESCRIPTIONS, "{} descriptions held", state.descriptions.len());
        assert!(!state.descriptions.contains_key(&first), "the oldest description is dropped");
    }

    #[test]
    fn the_store_is_bounded_by_bytes_and_refuses_a_scene_over_its_limit() {
        let (_dir, scenes) = scenes();
        let padding = "x".repeat(MAX_SCENE_BYTES / 2);
        for index in 0..24 {
            stored(&scenes, &format!(r#"{{"n":{index},"pad":"{padding}"}}"#));
        }
        let state = scenes.lock();
        assert!(state.description_bytes <= MAX_DESCRIPTION_BYTES, "{} bytes held", state.description_bytes);
        assert!(state.descriptions.len() < 24, "the byte bound drops the oldest scenes");
        drop(state);
        let too_big = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_SCENE_BYTES));
        assert!(scenes.store(&too_big).is_err(), "a scene over the per-scene limit is refused");
    }

    #[test]
    fn a_scene_over_the_limit_names_its_largest_parts() {
        let (_dir, scenes) = scenes();
        let part =
            |component: &str, bytes: usize| format!(r#"{{"component":"{component}","pad":"{}"}}"#, "x".repeat(bytes));
        let describe = |parts: &[String]| format!(r#"{{"objects":[{}]}}"#, parts.join(","));
        let half = 2 << 20;
        let scene = describe(&[
            part("Mesh", 100),
            part("Surface3D", 5 << 19),
            part("CustomMesh3D", half),
            part("CustomMesh3D", 2 * half),
        ]);
        let wanted = format!(
            "Scene3D: a scene of {} bytes is over the 8388608 limit; the largest parts are CustomMesh3D (6.0 MB) and \
             Surface3D (2.5 MB). Lower the steps, bake the mesh, or load it from a .glb file",
            scene.len()
        );
        let error = scenes.store_slot("s1", &scene).expect_err("over the limit").to_string();
        assert!(error.ends_with(&wanted), "{error}");
        let blurred = scenes.store_blurred_slot("s1", &[&scene, &scene]).expect_err("over the limit").to_string();
        assert_eq!(blurred, error);
        let error = scenes.store(&describe(&[part("Mesh", 9 << 20)])).expect_err("over the limit").to_string();
        assert!(error.contains("limit; the largest part is Mesh (9.0 MB). Lower"), "{error}");
    }

    const LIST_OBJECTS: &str = r#"{"camera":{"position":[0,1,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","lights":[{"type":"directional","color":[1,1,1],"intensity":2,"position":[1,3,4]}],"objects":[{"kind":"surface","component":"Surface3D","columns":2,"rows":2,"points":SURFACE,"colorBy":"none","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]},{"kind":"custom","component":"CustomMesh3D","positions":POSITIONS,"indices":INDICES,"normals":NORMALS,"uvs":UVS,"colors":COLORS,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]},{"kind":"points","component":"Points3D","positions":DOTS,"colors":COLORS,"sizes":SIZES,"size":0.1,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}]}"#;
    const LISTS: [(&str, &str); 8] = [
        ("SURFACE", "[-2,-1,-1,2,-1,-1,-2,-1,1.1,2,-0.7,1]"),
        ("POSITIONS", "[[-1,0,0],[1,0,0.3],[0,1.4,0]]"),
        ("INDICES", "[0,1,2]"),
        ("NORMALS", "[[0,0,1],[0.6,0,0.8],[0,0,1]]"),
        ("UVS", "[[0,0],[1,0],[0.5,1]]"),
        ("COLORS", "[[1,0.2,0.1,1],[0.1,0.8,0.3,1],[0.2,0.3,1,1]]"),
        ("DOTS", "[-1.5,0.5,0,1.5,0.5,0.2,0,1.8,0]"),
        ("SIZES", "[0.2,0.35,0.15]"),
    ];

    #[test]
    fn stored_lists_draw_the_same_picture_as_the_lists_written_out() {
        let (_dir, scenes) = scenes();
        let (mut written, mut by_id) = (LIST_OBJECTS.to_owned(), LIST_OBJECTS.to_owned());
        for (index, (name, values)) in LISTS.iter().enumerate() {
            written = written.replace(name, values);
            by_id = by_id.replace(name, &format!(r#"{{"stored":"a{index}"}}"#));
            scenes.store_list(&format!("a{index}"), values).expect("stores the list");
        }
        let load = |id: &str, scene: &str| {
            scenes.store_slot(id, scene).expect("stores the scene");
            scenes.picture(&format!("{id}_1"), 64, 48).expect("a picture").rgba.load().expect("renders").clone()
        };
        let plain = load("s1", &written);
        assert!(plain.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count() > 100, "the objects are drawn");
        assert!(plain == load("s2", &by_id), "the stored lists change the picture");
        let blurred = scenes.store_blurred_slot("s3", &[&by_id, &by_id, &by_id]).expect("stores the sub-frames");
        assert_ne!(blurred, scenes.store_slot("s2", &by_id).expect("stores the scene"));
        let named = scenes.store(&by_id).expect("stores the scene");
        assert!(plain == *scenes.picture(&named, 64, 48).expect("a picture").rgba.load().expect("renders"));
    }

    #[test]
    fn a_scene_hash_follows_the_values_of_its_lists_and_not_their_ids() {
        let (_dir, scenes) = scenes();
        let hash = |id: &str, values: &str| {
            scenes.store_list(id, values).expect("stores the list");
            stored(&scenes, &format!(r#"{{"objects":[{{"points":{{"stored":"{id}"}}}}]}}"#))
        };
        let first = hash("a1", "[1,2,3]");
        assert_eq!(first, hash("a2", "[1,2,3]"));
        assert_ne!(first, hash("a3", "[1,2,4]"));
        assert!(scenes.store_list("a4", "[1,null]").is_err());
        assert!(scenes.store(r#"{"objects":[{"points":{"stored":"gone"}}]}"#).is_err(), "a list that is not held");
    }

    #[test]
    fn a_list_that_changes_every_frame_stays_under_the_bound_and_a_mounted_scene_keeps_its_own() {
        const LIMIT: usize = 64 * 1024;
        let (_dir, scenes) = scenes();
        *scenes.lock_lists() = super::ListStore::new(LIMIT);
        let list = |frame: usize| serde_json::to_string(&vec![frame as f64; 1024]).expect("JSON");
        let scene =
            |id: &str, seconds: usize| format!(r#"{{"t":{seconds},"objects":[{{"points":{{"stored":"{id}"}}}}]}}"#);
        scenes.store_list("still", &list(9999)).expect("stores the list");
        scenes.store_slot("s1", &scene("still", 0)).expect("stores the scene");
        for frame in 0..300 {
            let id = format!("a{frame}");
            scenes.store_list(&id, &list(frame)).expect("stores the list");
            scenes.store_slot("s2", &scene(&id, 0)).expect("stores the scene");
            let lists = scenes.lock_lists();
            assert!(lists.bytes <= LIMIT, "{} bytes held at frame {frame}", lists.bytes);
            assert!(lists.names.len() <= 64, "{} ids held at frame {frame}", lists.names.len());
        }
        scenes.store_slot("s1", &scene("still", 1)).expect("a mounted scene's list outlives the bound");
        let error = scenes.store_slot("s2", &scene("a0", 1)).expect_err("a dropped list").to_string();
        assert!(error.contains("point lists of one frame are over the"), "{error}");
    }

    #[test]
    fn a_large_grid_leaves_a_small_scene_text() {
        use crate::review::{Session, Source};

        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = dir.path().join("grid.tsx");
        std::fs::write(
            &entry,
            r##"import { mount } from "nsh";
import { Composition, Scene3D, Surface3D } from "supermotion";

const Grid = () => (
  <Scene3D width={64} height={36} camera={{ position: [0, 3, 4], target: [0, 0, 0] }}>
    <Surface3D steps={256} fn={(u, v) => [u * 4 - 2, Math.sin(u * 9) * Math.cos(v * 7) * 0.3, v * 4 - 2]} />
  </Scene3D>
);

mount(() => <Composition id="grid" width={64} height={36} fps={10} durationInFrames={1} component={Grid} />);
"##,
        )
        .expect("writes the entry");
        let list = Session::open(&Source::new(&entry)).expect("a session").display_list(0).expect("a list");
        let mut texts = Vec::new();
        list.visit(&mut |item| {
            if let DisplayItem::Image(image) = item
                && let Some(scene) = image.pixels.as_ref().and_then(super::HeldScene::behind)
            {
                texts.push(scene.json().to_owned());
            }
        });
        let [text] = texts.as_slice() else { panic!("{} scenes", texts.len()) };
        assert!(text.len() < 10 * 1024 && text.contains(super::STORED_LIST), "{} bytes", text.len());
    }

    #[test]
    fn workers_that_want_the_same_derived_texture_build_it_once() {
        use supermotion_3d::{Assets, Texture};

        let (_dir, scenes) = scenes();
        let builds = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let mut loader = super::SharedLoader {
                        assets: &scenes.scene_assets,
                        gpu: None,
                        canvases: None,
                        lists: None,
                        outlines: None,
                        depth: 0,
                        max_subtree_depth: 0,
                        variants: super::FxHashMap::default(),
                    };
                    loader
                        .derived_texture([7; 32], &mut || {
                            builds.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            Texture::from_linear_rgba8(1, 1, &[0; 4])
                        })
                        .expect("a texture");
                });
            }
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_still_map_is_held_across_frames_and_a_moving_one_is_not() {
        use nsh_media::{Frame, FrameSize, encode_png};
        use supermotion_3d::Object;

        let (dir, scenes) = scenes();
        let png = encode_png(&Frame::filled(FrameSize::new(4, 4), [128, 128, 255, 255])).expect("png");
        std::fs::write(dir.path().join("floor.png"), png).unwrap();
        let frame = |offset: f32| {
            let json = format!(
                r#"{{"camera":{{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","objects":[{{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"material":{{"map":{{"src":"floor.png","repeat":[2,2]}},"aoMap":{{"src":"floor.png","offset":[{offset},0]}},"metalRoughMap":{{"src":"floor.png","offset":[{offset},0]}}}}}}]}}"#
            );
            let mut scene = super::parse_on_cpu(&scenes.scene_assets, &json).expect("the scene parses");
            let Object::Mesh { material, .. } = scene.objects.remove(0) else { panic!("a mesh") };
            let (still, ao) = (material.texture.expect("a map"), material.ao_map.expect("an aoMap"));
            assert!(Arc::ptr_eq(&ao, &material.roughness_map.expect("a metalRoughMap")), "equal maps are one texture");
            (still, Arc::downgrade(&ao))
        };
        frame(0.1);
        let (still, _) = frame(0.2);
        for step in 3..40 {
            let (again, moving) = frame(step as f32 / 10.0);
            assert!(Arc::ptr_eq(&still, &again), "frame {step} has a still map of its own");
            assert_eq!(moving.strong_count(), 0, "frame {step}'s moving map is held");
        }
        let cache = scenes.scene_assets.variant_textures.lock().unwrap();
        assert_eq!(cache.textures.lru.len(), 2, "the still map and the pixels the moving ones share");
    }

    #[test]
    fn held_map_variants_stay_within_their_limits() {
        let (_dir, scenes) = scenes();
        let assets = &scenes.scene_assets;
        for n in 0..2 * super::MAX_SEEN_VARIANTS {
            let key = *blake3::hash(&n.to_le_bytes()).as_bytes();
            for _ in 0..2 {
                assets
                    .variant_texture(key, &mut || super::Texture::from_linear_rgba8(1, 1, &[0; 4]))
                    .expect("a texture");
            }
        }
        let cache = assets.variant_textures.lock().unwrap();
        assert_eq!(cache.textures.lru.len(), super::MAX_VARIANT_TEXTURES);
        assert_eq!(cache.textures.bytes, super::MAX_VARIANT_TEXTURES * 20);
        assert_eq!(cache.seen.len(), super::MAX_SEEN_VARIANTS);
    }

    #[test]
    fn a_held_scene_is_rendered_once() {
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, EMPTY_SCENE);
        let first = scenes.picture(&hash, 16, 12).expect("the scene renders");
        let second = scenes.picture(&hash, 16, 12).expect("the scene renders again");
        assert!(Arc::ptr_eq(&first, &second), "the same picture is reused, not rendered again");
        assert_eq!((first.width, first.height), (16, 12));
    }

    #[test]
    fn the_pictures_named_in_outputs_come_from_one_draw() {
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, &PBR_SCENE.replacen('{', r#"{"outputs":{"ink":"normal","ids":"objectId"},"#, 1));
        let resolve = |hash: &str, output: &str| {
            let mut item = carrier(hash, 64, 48, true);
            let DisplayItem::Image(image) = &mut item else { panic!("an image") };
            image.key = Arc::from(format!("{}{output}", image.key));
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            list.push(item);
            scenes.resolve(&mut list, None).expect("resolves");
            let DisplayItem::Image(image) = &list.items()[0] else { panic!("an image") };
            (image.key.clone(), image.pixels.clone().expect("pixels"))
        };
        let bytes = |pixels: &Arc<Pixels>| pixels.rgba.load().expect("draws").to_vec();
        let shared = ["/color", "/ink", "/ids"].map(|output| resolve(&hash, output));
        let drawn: Vec<Vec<u8>> = shared.iter().map(|(_, pixels)| bytes(pixels)).collect();
        assert_eq!(scenes.counts.cpu_renders.load(Ordering::Relaxed), 1, "three pictures, one draw");
        assert!(shared[0].0 != shared[1].0 && shared[1].0 != shared[2].0, "each picture has its own key");
        for (drawn, output) in drawn.iter().zip(["", r#""output":"normal","#, r#""output":"objectId","#]) {
            let alone = stored(&scenes, &PBR_SCENE.replacen('{', &format!("{{{output}"), 1));
            assert!(*drawn == bytes(&resolve(&alone, "").1), "{output}");
        }
        let pixels = resolve(&hash, "/pencil").1;
        let unknown = pixels.rgba.load().expect_err("no such output");
        assert!(unknown.contains("no output \"pencil\", only: "), "{unknown}");
    }

    #[test]
    fn a_crop_traces_only_its_part_and_a_filter_or_blur_takes_the_whole_picture() {
        let (_dir, scenes) = scenes();
        let traced = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","quality":{"mode":"path","samples":1,"bounces":1,"denoise":false},"objects":[{"kind":"mesh","component":"Mesh","geometry":"plane","args":[30,30],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"material":{"unlit":true}}]}"#;
        let hash = stored(&scenes, traced);
        let crop = Crop::new(8, 8, 8, 8);
        let corner_alpha = |blur: f32, layer: Option<DisplayItem>| {
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            list.push(layer.unwrap_or(DisplayItem::Save));
            let mut item = carrier(&hash, 64, 48, true);
            if let DisplayItem::Image(image) = &mut item {
                image.blur = blur;
            }
            list.push(item);
            list.push(DisplayItem::Restore);
            scenes.resolve(&mut list, Some(crop)).expect("resolves");
            let DisplayItem::Image(image) = &list.items()[1] else { panic!("no picture") };
            let rgba = image.pixels.as_ref().expect("pixels").rgba.load().expect("the picture is traced").clone();
            let alpha = |x: usize, y: usize| rgba[(y * 64 + x) * 4 + 3];
            assert_eq!(alpha(12, 12), 255, "the crop is painted");
            alpha(63, 47)
        };
        assert_eq!(corner_alpha(0.0, None), 0);
        assert_eq!(corner_alpha(4.0, None), 255);
        assert_eq!(corner_alpha(0.0, Some(DisplayItem::SaveLayerFilter { filters: Vec::new() })), 255);
    }

    #[test]
    fn a_held_scene_outlives_more_scenes_than_the_store_keeps() {
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, EMPTY_SCENE);
        let held = scenes.picture(&hash, 16, 12).expect("the scene renders");
        for index in 0..MAX_DESCRIPTIONS * 2 {
            stored(&scenes, &format!(r#"{{"n":{index}}}"#));
            let again = scenes.picture(&hash, 16, 12).expect("the held scene is still stored");
            assert!(Arc::ptr_eq(&held, &again), "the held picture is reused after {index} other scenes");
        }
    }

    #[test]
    fn a_hidden_scene_keeps_its_description_while_it_is_in_the_list() {
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, EMPTY_SCENE);
        for index in 0..MAX_DESCRIPTIONS * 2 {
            stored(&scenes, &format!(r#"{{"n":{index}}}"#));
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            list.push(carrier(&hash, 16, 12, false));
            scenes.resolve(&mut list, None).expect("a hidden scene resolves");
        }
        assert!(scenes.picture(&hash, 16, 12).is_ok(), "the hidden scene is still stored");
    }

    #[test]
    fn a_picture_is_drawn_at_the_device_pixels_of_its_box() {
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, EMPTY_SCENE);
        let mut list = DisplayList::new(Size::new(64.0, 48.0), 2.0, Rgba::BLACK);
        list.push(carrier(&hash, 64, 48, true));
        scenes.resolve(&mut list, None).expect("the scene resolves");
        let DisplayItem::Image(image) = &list.items()[0] else {
            panic!("an image");
        };
        let pixels = image.pixels.as_ref().expect("a picture");
        assert_eq!((pixels.width, pixels.height), (128, 96));
    }

    const PBR_SCENE: &str = r#"{"camera":{"position":[0.4,1.2,4.6],"target":[0,-0.1,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","shadows":true,"antialias":2,"background":[0.05,0.06,0.1,1],"lights":[{"type":"directional","color":[1,1,1],"intensity":2.2,"position":[2,4,3],"target":[0,0,0]},{"type":"spot","cone":28,"color":[0.6,0.8,1],"intensity":6,"position":[0,3,1],"target":[0,0,0]}],"objects":[{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.6],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-0.8,0,0,1],"material":{"color":[0.95,0.3,0.2],"roughness":0.35}},{"kind":"mesh","component":"Mesh","geometry":"torus","args":[0.5,0.18],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0.9,0.05,-0.2,1],"material":{"color":[0.95,0.8,0.4],"metalness":1,"roughness":0.25}},{"kind":"mesh","component":"Mesh","geometry":"box","args":[5,0.1,5],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,-0.65,0,1],"material":{"color":[0.8,0.8,0.82],"roughness":0.8}},{"kind":"text","component":"Text3D","text":"3D","size":0.6,"depth":0.15,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,-0.4,0.7,-0.6,1],"material":{"color":[0.2,0.9,0.5]}}]}"#;

    #[test]
    fn a_gpu_painter_draws_a_3d_scene_from_its_gpu_texture_without_the_cpu_rasterizer() {
        use nsh_render::Painter;

        let mut gpu = match Painter::with_gpu() {
            Ok(painter) => painter,
            Err(error) => {
                if cfg!(target_os = "macos") {
                    panic!("a Mac has a Metal device: {error}");
                }
                return;
            }
        };
        gpu.set_texture_source(Arc::new(super::ThreeTextures));
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, PBR_SCENE);
        let mut list = DisplayList::new(Size::new(64.0, 48.0), 2.0, Rgba::BLACK);
        list.push(carrier(&hash, 64, 48, true));
        scenes.resolve(&mut list, None).expect("the scene resolves");
        let (mut on_gpu, mut on_cpu) = (vec![0u8; 64 * 48 * 4], vec![0u8; 64 * 48 * 4]);
        super::prepare_list(&list, gpu.gpu_context()).expect("prepares GPU scene");
        gpu.paint(&list, &mut on_gpu).expect("a GPU paint");
        assert_eq!(
            scenes.counts.cpu_renders.load(Ordering::Relaxed),
            0,
            "the GPU painter draws the scene's GPU texture"
        );
        Painter::new().paint(&list, &mut on_cpu).expect("a CPU paint");
        assert_eq!(scenes.counts.cpu_renders.load(Ordering::Relaxed), 1, "the CPU painter rasterizes the scene once");
        let squared: f64 =
            on_gpu.iter().zip(&on_cpu).map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2)).sum::<f64>();
        let db = 10.0 * (255.0f64 * 255.0 / (squared / on_gpu.len() as f64).max(1e-12)).log10();
        assert!(db >= 35.0, "the GPU picture matches the CPU picture: {db:.2} dB");
    }

    #[test]
    fn preparing_a_gpu_picture_builds_the_color_mips_its_draw_uploads() {
        use nsh_render::Painter;
        use supermotion_3d::Object;

        let gpu = match Painter::with_gpu() {
            Ok(painter) => painter,
            Err(_) if !cfg!(target_os = "macos") => return,
            Err(error) => panic!("a Mac has a Metal device: {error}"),
        };
        let (_dir, scenes) = scenes();
        let scene = serde_json::json!({
            "camera": { "position": [0.0, 0.0, 2.2], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
            "environment": "none",
            "objects": [{
                "kind": "mesh", "component": "Mesh", "geometry": "plane", "args": [1.8, 1.8],
                "material": { "map": { "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'/>", "width": 8, "height": 8 } }
            }]
        });
        let hash = stored(&scenes, &scene.to_string());
        let mut list = DisplayList::new(Size::new(16.0, 16.0), 1.0, Rgba::BLACK);
        list.push(carrier(&hash, 16, 16, true));
        scenes.resolve(&mut list, None).expect("the scene resolves");
        super::prepare_list(&list, gpu.gpu_context()).expect("prepares the GPU scene");
        let DisplayItem::Image(image) = &list.items()[0] else {
            panic!("an image");
        };
        let picture = super::held_picture(image.pixels.as_ref().expect("a picture")).expect("a held picture");
        let parsed = picture.scene.get_prepared_gpu().expect("a prepared scene");
        let Object::Mesh { material, .. } = &parsed[0].objects[0] else {
            panic!("a mesh");
        };
        let map = material.texture.as_ref().expect("a map");
        assert!(map.mips_ready(false), "the draw finds its mips built");
        assert!(!map.mips_ready(true), "a color map has no normal mips");
    }

    #[test]
    fn a_cropped_traced_scene_renders_on_gpu_without_cpu_fallback() {
        use nsh_render::Painter;

        let mut gpu = match Painter::with_gpu() {
            Ok(painter) => painter,
            Err(error) => {
                if cfg!(target_os = "macos") {
                    panic!("a Mac has a Metal device: {error}");
                }
                return;
            }
        };
        gpu.set_texture_source(Arc::new(super::ThreeTextures));
        let (_dir, scenes) = scenes();
        let traced = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","quality":{"mode":"path","samples":2,"bounces":2,"denoise":true},"objects":[{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.8],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"material":{"color":[0.3,0.6,0.9],"roughness":0.3}}]}"#;
        let hash = stored(&scenes, traced);
        let mut paint = |crop: Option<Crop>| {
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            list.push(carrier(&hash, 64, 48, true));
            scenes.resolve(&mut list, crop).expect("the scene resolves");
            super::prepare_list(&list, gpu.gpu_context()).expect("prepares GPU scene");
            let mut out = vec![0u8; 64 * 48 * 4];
            gpu.paint(&list, &mut out).expect("a GPU paint");
            out
        };
        let whole = paint(None);
        let cut = paint(Some(Crop::new(16, 12, 24, 20)));
        assert_eq!(
            scenes.counts.cpu_renders.load(Ordering::Relaxed),
            0,
            "cropped traced GPU paint must not fall back to CPU"
        );
        assert_eq!(whole, cut, "cropped traced GPU paint matches uncropped GPU paint bit-for-bit");
    }

    #[test]
    fn the_first_of_many_outlines_still_resolves_while_its_scenes_are_alive() {
        use glam::Vec2;
        use supermotion_3d::Assets;

        let (_dir, scenes) = scenes();
        let outline = |n: usize| vec![vec![Vec2::new(0.0, 0.0), Vec2::new(n as f32 + 1.0, 0.0), Vec2::new(0.0, 1.0)]];
        let first = scenes.store_outline(outline(0));
        assert_eq!(scenes.store_outline(outline(0)), first, "equal contours share a handle");
        for n in 1..=300 {
            scenes.store_outline(outline(n));
        }
        let mut loader = super::SharedLoader {
            assets: &scenes.scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };
        let held = loader.outline(&first).expect("handle 0 resolves after 300 more outlines");
        assert_eq!(held[0][1], Vec2::new(1.0, 0.0));
    }

    #[test]
    fn scenes_that_differ_only_in_their_camera_share_meshes() {
        use glam::Vec2;
        use supermotion_3d::Object;

        let (_dir, scenes) = scenes();
        let triangle = vec![vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]];
        let outline = scenes.store_outline(triangle);
        let identity = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";
        let describe = |x: f32| {
            format!(
                r#"{{"camera":{{"position":[{x},0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100}},"environment":"none","objects":[{{"kind":"mesh","component":"Mesh","geometry":"sphere","args":[0.5],"matrix":{identity}}},{{"kind":"extrude","component":"Text3D","outline":"{outline}","depth":0.2,"matrix":{identity}}}]}}"#
            )
        };
        let parse = |json: &str| {
            let mut loader = super::SharedLoader {
                assets: &scenes.scene_assets,
                gpu: None,
                canvases: None,
                lists: None,
                outlines: None,
                depth: 0,
                max_subtree_depth: 0,
                variants: super::FxHashMap::default(),
            };
            supermotion_3d::parse_scene(json, &mut loader).expect("the scene parses")
        };
        let (first, second) = (parse(&describe(0.0)), parse(&describe(1.0)));
        assert_eq!(first.objects.len(), 2);
        for (left, right) in first.objects.iter().zip(&second.objects) {
            let (Object::Mesh { mesh: left, .. }, Object::Mesh { mesh: right, .. }) = (left, right) else {
                panic!("two meshes");
            };
            assert!(Arc::ptr_eq(left, right), "an unchanged mesh is built once");
        }
    }

    const SLIDER_GLTF: &str = include_str!("../tests/fixtures/three/slider.gltf");

    #[test]
    fn an_animated_model_is_parsed_once_and_posed_per_frame() {
        use glam::{Mat4, Vec3};
        use supermotion_3d::{ClipLayer, Object, Posing, Selector};

        let (dir, scenes) = scenes();
        std::fs::write(dir.path().join("slider.gltf"), SLIDER_GLTF).unwrap();
        let mut loader = super::SharedLoader {
            assets: &scenes.scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };
        let pose = |clip, seconds| {
            let layers = [ClipLayer::new(clip, seconds, true)];
            scenes.scene_assets.model_asset("slider.gltf")?.pose(&Posing { layers: &layers, ..Posing::default() })
        };
        let start = pose(Selector::Name("Slide"), 0.0).expect("poses");
        let middle = pose(Selector::Name("Slide"), 0.5).expect("poses");
        let spin = pose(Selector::Index(1), 0.5).expect("poses");
        let held = scenes.scene_assets.model_assets.lock().unwrap();
        assert_eq!(held.len(), 1, "the model is parsed once for every clip and time");
        drop(held);
        assert_eq!(start[0].matrix.transform_point3(Vec3::ZERO), Vec3::new(-1.5, 0.0, 0.0));
        assert_eq!(middle[0].matrix, Mat4::IDENTITY, "half way through the slide the quad is home");
        assert!(Arc::ptr_eq(&start[0].mesh, &middle[0].mesh), "a rigid pose reuses the parsed mesh");
        assert_ne!(spin[0].matrix.transform_vector3(Vec3::X), Vec3::X, "index 1 is the Spin clip");
        let error = pose(Selector::Name("Nope"), 0.0).err().expect("no such clip").message().to_owned();
        assert!(error.contains("\"Nope\"") && error.contains("Slide, Spin"), "{error}");

        let object = r#"{"kind":"model","component":"Mesh","src":"slider.gltf","animation":"Slide","animationTime":0.5,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}"#;
        let json = EMPTY_SCENE.replace("\"objects\":[]", &format!("\"objects\":[{object}]"));
        let scene = supermotion_3d::parse_scene(&json, &mut loader).expect("the scene parses");
        let Object::Mesh { matrix, .. } = &scene.objects[0] else {
            panic!("a mesh");
        };
        assert_eq!(*matrix, Mat4::IDENTITY, "the scene JSON poses the model through the same cache");
        assert_eq!(
            scenes.scene_assets.models.lock().unwrap().len(),
            0,
            "an animated model is not loaded as a still one"
        );
    }

    #[test]
    fn a_picture_of_an_unstored_scene_is_an_error() {
        let (_dir, scenes) = scenes();
        assert!(scenes.picture("0000", 16, 12).is_err());
    }

    #[test]
    fn loader_decodes_png_jpeg_and_webp_textures() {
        use nsh_media::{Frame, FrameSize, encode_jpeg, encode_png};
        use skia_safe::{AlphaType, ColorType, Data, ImageInfo, images, webp_encoder};
        use supermotion_3d::Assets as _;

        let (dir, _scenes) = scenes();
        let frame = Frame::filled(FrameSize::new(2, 2), [0, 220, 40, 255]);
        std::fs::write(dir.path().join("tex.png"), encode_png(&frame).expect("png")).unwrap();
        std::fs::write(dir.path().join("tex.jpg"), encode_jpeg(&frame, 90).expect("jpeg")).unwrap();
        let info = ImageInfo::new((2, 2), ColorType::RGBA8888, AlphaType::Unpremul, None);
        let image = images::raster_from_data(&info, Data::new_copy(frame.data()), 8).expect("an image");
        let options = webp_encoder::Options { compression: webp_encoder::Compression::Lossless, ..Default::default() };
        let webp = webp_encoder::encode_image(None, &image, &options).expect("webp");
        std::fs::write(dir.path().join("tex.webp"), webp.as_bytes()).unwrap();

        let assets = Arc::new(AssetResolver::new(dir.path(), &[]).expect("resolver"));
        let scene_assets = super::SceneAssets::new(assets);
        let mut loader = super::SharedLoader {
            assets: &scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };

        for name in ["tex.png", "tex.jpg", "tex.webp"] {
            let loaded = loader.texture(name).expect("decodes encoded texture");
            assert_eq!((loaded.width, loaded.height), (2, 2));
            let again = loader.texture(name).expect("reuses cached texture");
            assert!(Arc::ptr_eq(&loaded, &again));
        }
    }

    #[test]
    fn loader_decodes_and_caches_hdr_and_png_environment_maps_and_names_a_missing_one() {
        use nsh_media::{Frame, FrameSize, encode_png};
        use supermotion_3d::Assets as _;

        let (dir, _scenes) = scenes();
        let header = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n";
        let hdr: Vec<u8> = header.iter().copied().chain([255, 128, 0, 129, 0, 0, 255, 128]).collect();
        std::fs::write(dir.path().join("studio.hdr"), hdr).unwrap();
        let frame = Frame::filled(FrameSize::new(3, 2), [10, 200, 230, 255]);
        std::fs::write(dir.path().join("sky.png"), encode_png(&frame).expect("png")).unwrap();

        let assets = Arc::new(AssetResolver::new(dir.path(), &[]).expect("resolver"));
        let scene_assets = super::SceneAssets::new(assets);
        let mut loader = super::SharedLoader {
            assets: &scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };
        let hdr = loader.env_map("studio.hdr").expect("decodes the Radiance map");
        assert_eq!((hdr.width, hdr.height), (2, 1));
        let fixture = supermotion_3d::EnvMap::from_radiance(include_bytes!("../tests/fixtures/three/studio.hdr"))
            .expect("the RLE fixture with literal and repeated runs decodes");
        assert_eq!((fixture.width, fixture.height), (128, 64));
        let (sun_row, sun_column) = (
            (0.399f32.acos() / std::f32::consts::PI * 64.0) as usize,
            (0.769f32.atan2(-0.499) / std::f32::consts::TAU * 128.0) as usize,
        );
        assert!(fixture.texels[sun_row * 128 + sun_column].x > 20.0, "the fixture's sun is bright");
        assert!(
            fixture.texels[60 * 128].x < 0.1 && fixture.texels[0].x > 0.15,
            "the fixture's floor is dim and its zenith bright"
        );
        assert_eq!(hdr.texels[0], glam::Vec3::new(255.0, 128.0, 0.0) / 128.0);
        assert!(Arc::ptr_eq(&hdr, &loader.env_map("studio.hdr").expect("cached")), "the same map is reused");
        let png = loader.env_map("sky.png").expect("decodes the PNG map");
        assert_eq!((png.width, png.height), (3, 2));
        assert_eq!(png.texels[0].y, supermotion_3d::srgb_to_linear(200.0 / 255.0), "an LDR map decodes from sRGB");
        let missing = loader.env_map("missing.hdr").err().map(|error| error.message().to_owned()).unwrap_or_default();
        assert!(missing.contains("missing.hdr"), "{missing}");
        std::fs::write(dir.path().join("broken.hdr"), b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 2 +X 2\n\0\0\0\0")
            .unwrap();
        let error = loader.env_map("broken.hdr").err().map(|error| error.message().to_owned()).unwrap_or_default();
        assert!(error.contains("ends before"), "a truncated map names its cause: {error}");
        assert!(error.contains("broken.hdr"), "and its file: {error}");
        std::fs::write(dir.path().join("cut.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
        let error = loader.texture("cut.png").err().map(|error| error.message().to_owned()).unwrap_or_default();
        assert!(error.contains("cut.png"), "a cut picture names its file: {error}");
        std::fs::write(dir.path().join("cut.glb"), b"glTF\x02\0\0\0").unwrap();
        let error = loader.model("cut.glb").err().map(|error| error.message().to_owned()).unwrap_or_default();
        assert!(error.contains("cut.glb"), "a cut model names its file: {error}");
    }

    #[test]
    fn loader_builds_a_sky_once_for_the_same_sun_and_again_for_another() {
        let (dir, _scenes) = scenes();
        let assets = Arc::new(AssetResolver::new(dir.path(), &[]).expect("resolver"));
        let scene_assets = super::SceneAssets::new(assets);
        let mut loader = super::SharedLoader {
            assets: &scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };
        let mut sky = |elevation: f32| {
            let json = format!(
                r#"{{"camera":{{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":40,"near":0.1,"far":100}},"environment":{{"sky":{{"sunElevation":{elevation},"sunAzimuth":0}}}},"objects":[]}}"#
            );
            supermotion_3d::parse_scene(&json, &mut loader).expect("parses").env_map.expect("a sky map")
        };
        let first = sky(10.0);
        assert!(Arc::ptr_eq(&first, &sky(10.0)), "the same sun reuses its map");
        assert!(!Arc::ptr_eq(&first, &sky(10.000001)), "another sun is another map");
    }

    #[test]
    fn store_slot_maps_slot_ids_to_content_hashes_and_deduplicates_equal_scenes() {
        let (_dir, scenes) = scenes();
        let hash1 = scenes.store_slot("s1", EMPTY_SCENE).expect("stores s1");
        let hash2 = scenes.store_slot("s2", EMPTY_SCENE).expect("stores s2");
        assert_eq!(hash1, hash2);

        let mut list1 = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        list1.push(carrier("s1", 16, 12, true));
        scenes.resolve(&mut list1, None).expect("resolves s1");

        let mut list2 = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
        list2.push(carrier("s2", 16, 12, true));
        scenes.resolve(&mut list2, None).expect("resolves s2");

        let DisplayItem::Image(first) = &list1.items()[0] else { panic!("image") };
        let DisplayItem::Image(second) = &list2.items()[0] else { panic!("image") };
        assert_eq!(first.key, second.key);
        assert!(first.key.contains(&hash1), "resolved key uses content hash: {}", first.key);
        assert!(Arc::ptr_eq(first.pixels.as_ref().unwrap(), second.pixels.as_ref().unwrap()));
    }

    #[test]
    fn parallel_picture_parsing_produces_identical_pixels_across_threads() {
        use nsh_scene::display::Pixels;

        let (_dir, scenes) = scenes();
        let scenes = Arc::new(scenes);
        let hashes: Vec<String> = (0..8)
            .map(|i| {
                let json = PBR_SCENE.replace("0.4,1.2,4.6", &format!("{:.2},1.2,4.6", 0.4 + i as f32 * 0.1));
                scenes.store(&json).expect("stored")
            })
            .collect();
        let resolved: Vec<Arc<Pixels>> = hashes.iter().map(|h| scenes.picture(h, 32, 24).expect("picture")).collect();
        let handles: Vec<_> = resolved
            .into_iter()
            .map(|pixels| std::thread::spawn(move || pixels.rgba.load().expect("renders").to_vec()))
            .collect();
        let outputs: Vec<Vec<u8>> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        for (i, h) in hashes.iter().enumerate() {
            let (_dir2, fresh) = self::scenes();
            let json = PBR_SCENE.replace("0.4,1.2,4.6", &format!("{:.2},1.2,4.6", 0.4 + i as f32 * 0.1));
            let fresh_hash = fresh.store(&json).expect("stored");
            assert_eq!(&fresh_hash, h);
            let serial = fresh.picture(&fresh_hash, 32, 24).expect("picture").rgba.load().expect("renders").to_vec();
            assert_eq!(outputs[i], serial, "parallel frame {i} matches serial render");
        }
    }

    #[test]
    fn a_picture_lets_go_of_its_parsed_scene_once_it_is_drawn() {
        let (_dir, scenes) = scenes();
        let picture = |x: f32| {
            let json = PBR_SCENE.replace("0.4,1.2,4.6", &format!("{x:.2},1.2,4.6"));
            scenes.picture(&scenes.store(&json).expect("stored"), 32, 24).expect("picture")
        };
        let first = picture(0.4);
        first.rgba.load().expect("renders");
        let held = super::held_picture(&first).expect("held");
        assert!(held.scene.parsed_cpu.lock().unwrap().is_none(), "a drawn picture holds no textures");
    }

    #[test]
    fn nested_svg_and_sub_scene_textures_render_with_custom_fonts_and_embeds_on_cpu_and_gpu() {
        use nsh_media::{Frame, FrameSize, encode_png};
        use nsh_render::{FontRegistry, Painter};

        let (dir, scenes) = scenes();
        let fonts = Arc::new(FontRegistry::new(false));
        fonts.register(include_bytes!("../tests/fixtures/fonts/Custom.ttf")).expect("registers custom font");
        scenes.set_fonts(crate::kit::SharedFonts::from_registry(fonts));

        let badge = Frame::filled(FrameSize::new(8, 8), [20, 220, 40, 255]);
        std::fs::write(dir.path().join("badge.png"), encode_png(&badge).expect("png")).unwrap();

        let make_nested_scene = |cube_r: f32| {
            let logo_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64"><rect width="64" height="64" fill="#182030"/><circle cx="32" cy="32" r="22" fill="#f59e0b"/></svg>"##;
            let cube_scene = serde_json::json!({
                "camera": { "position": [0.0, 0.0, 2.8], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
                "background": [0.05, 0.08, 0.14, 1.0],
                "environment": "none",
                "toneMapping": "linear",
                "antialias": 1,
                "objects": [{
                    "kind": "mesh",
                    "component": "Mesh",
                    "geometry": "box",
                    "args": [1.3, 1.3, 1.3],
                    "material": {
                        "color": [cube_r, 0.9, 0.9, 1.0],
                        "unlit": true,
                        "map": { "svg": logo_svg, "width": 64, "height": 64 }
                    }
                }]
            });
            let ui_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128"><rect width="128" height="128" fill="#0d1320"/><image href="embed:cube" x="8" y="8" width="64" height="64"/><image href="badge" x="80" y="8" width="40" height="40"/><image href="badge.png" x="80" y="56" width="40" height="40"/><text x="12" y="114" font-family="Custom" font-size="22" fill="#ffffff">HI</text></svg>"##;
            serde_json::json!({
                "camera": { "position": [0.0, 0.0, 2.2], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
                "background": [0.0, 0.0, 0.0, 1.0],
                "environment": "none",
                "toneMapping": "linear",
                "antialias": 1,
                "objects": [{
                    "kind": "mesh",
                    "component": "Mesh",
                    "geometry": "plane",
                    "args": [1.8, 1.8],
                    "material": {
                        "unlit": true,
                        "map": {
                            "svg": ui_svg,
                            "width": 128,
                            "height": 128,
                            "embeds": {
                                "cube": { "scene": cube_scene, "width": 64, "height": 64 },
                                "badge": "badge.png"
                            }
                        }
                    }
                }]
            })
            .to_string()
        };

        let json_a = make_nested_scene(1.0);
        let json_b = make_nested_scene(0.2);
        let hash_a = stored(&scenes, &json_a);
        let hash_b = stored(&scenes, &json_b);
        assert_ne!(hash_a, hash_b, "changing nested scene changes parent hash");

        let mut list_a = DisplayList::new(Size::new(96.0, 96.0), 1.0, Rgba::BLACK);
        list_a.push(carrier(&hash_a, 96, 96, true));
        scenes.resolve(&mut list_a, None).expect("resolves A");

        let mut list_b = DisplayList::new(Size::new(96.0, 96.0), 1.0, Rgba::BLACK);
        list_b.push(carrier(&hash_b, 96, 96, true));
        scenes.resolve(&mut list_b, None).expect("resolves B");

        let mut cpu_a = vec![0u8; 96 * 96 * 4];
        let mut cpu_b = vec![0u8; 96 * 96 * 4];
        Painter::new().paint(&list_a, &mut cpu_a).expect("CPU paints A");
        Painter::new().paint(&list_b, &mut cpu_b).expect("CPU paints B");
        assert_ne!(cpu_a, cpu_b, "changing nested cube color invalidates cache and changes output");

        let amber_hits = cpu_a.as_chunks::<4>().0.iter().filter(|p| p[0] > 180 && p[1] > 100 && p[2] < 80).count();
        let green_hits = cpu_a.as_chunks::<4>().0.iter().filter(|p| p[1] > 180 && p[0] < 80 && p[2] < 80).count();
        let white_hits = cpu_a.as_chunks::<4>().0.iter().filter(|p| p[0] > 200 && p[1] > 200 && p[2] > 200).count();
        assert!(
            amber_hits > 10,
            "4-level nested amber logo inside cube inside SVG inside monitor rendered: {amber_hits}"
        );
        assert!(green_hits > 20, "embedded badge and relative path image rendered: {green_hits}");
        assert!(white_hits > 5, "custom font text inside SVG rendered: {white_hits}");

        let mut gpu = match Painter::with_gpu() {
            Ok(painter) => painter,
            Err(_) if !cfg!(target_os = "macos") => return,
            Err(error) => panic!("a Mac has a Metal device: {error}"),
        };
        gpu.set_texture_source(Arc::new(super::ThreeTextures));
        let before_cpu = scenes.counts.cpu_renders.load(Ordering::Relaxed);
        let mut gpu_a = vec![0u8; 96 * 96 * 4];
        super::prepare_list(&list_a, gpu.gpu_context()).expect("prepares nested GPU scene");
        gpu.paint(&list_a, &mut gpu_a).expect("GPU paints nested scene");
        assert_eq!(
            scenes.counts.cpu_renders.load(Ordering::Relaxed),
            before_cpu,
            "GPU paint runs nested scenes without CPU fallback"
        );
        let squared: f64 = gpu_a.iter().zip(&cpu_a).map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2)).sum();
        let db = 10.0 * (255.0f64 * 255.0 / (squared / gpu_a.len() as f64).max(1e-12)).log10();
        assert!(db >= 35.0, "nested 4-level GPU matches CPU: {db:.2} dB");
    }

    #[test]
    fn nested_scene_depth_past_six_is_rejected() {
        let (_dir, scenes) = scenes();
        let mut inner = serde_json::json!({
            "camera": { "position": [0.0, 0.0, 3.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
            "environment": "none",
            "objects": []
        });
        for _ in 0..7 {
            inner = serde_json::json!({
                "camera": { "position": [0.0, 0.0, 3.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
                "environment": "none",
                "objects": [{
                    "kind": "mesh",
                    "component": "Mesh",
                    "geometry": "plane",
                    "args": [1.0, 1.0],
                    "material": { "map": { "scene": inner, "width": 8, "height": 8 } }
                }]
            });
        }
        let hash = stored(&scenes, &inner.to_string());
        let pixels = scenes.picture(&hash, 16, 16).expect("picture");
        let err = pixels.rgba.load().expect_err("depth 7 exceeds cap of 6");
        assert!(err.contains("depth"), "error names depth cap: {err}");
    }

    #[test]
    fn cached_nested_subtree_cannot_bypass_max_depth_at_deeper_level() {
        let (_dir, scenes) = scenes();
        let leaf = serde_json::json!({
            "camera": { "position": [0.0, 0.0, 3.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
            "environment": "none",
            "objects": []
        });
        let wrap = |child: serde_json::Value| {
            serde_json::json!({
                "camera": { "position": [0.0, 0.0, 3.0], "target": [0.0, 0.0, 0.0], "up": [0.0, 1.0, 0.0], "fov": 45.0, "near": 0.1, "far": 100.0 },
                "environment": "none",
                "objects": [{
                    "kind": "mesh",
                    "component": "Mesh",
                    "geometry": "plane",
                    "args": [1.0, 1.0],
                    "material": { "map": { "scene": child, "width": 8, "height": 8 } }
                }]
            })
        };
        let depth_two_subtree = wrap(leaf);
        let warm = wrap(depth_two_subtree.clone());
        let warm_hash = stored(&scenes, &warm.to_string());
        scenes.picture(&warm_hash, 16, 16).expect("picture").rgba.load().expect("depth 2 caches cleanly");

        let mut at_cap = depth_two_subtree;
        for _ in 0..5 {
            at_cap = wrap(at_cap);
        }
        let cap_hash = stored(&scenes, &at_cap.to_string());
        scenes.picture(&cap_hash, 16, 16).expect("picture").rgba.load().expect("total depth 6 is allowed");

        let too_deep = wrap(at_cap);
        let deep_hash = stored(&scenes, &too_deep.to_string());
        let deep_pixels = scenes.picture(&deep_hash, 16, 16).expect("picture");
        let err = deep_pixels
            .rgba
            .load()
            .expect_err("reusing cached depth-2 subtree at outer depth 5 (total 7 > 6) must fail");
        assert!(err.contains("depth"), "error names depth cap: {err}");
    }

    #[test]
    fn another_thread_takes_the_queue_lock_while_a_scene_encodes() {
        let Ok(shared) = super::SharedGpuContext::get() else {
            return;
        };
        let taken = super::encode_on_gpu(shared, |_| {
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                drop(shared.lock_queue());
                let _ = sender.send(());
            });
            Ok(receiver.recv_timeout(std::time::Duration::from_secs(30)).is_ok())
        });
        assert_eq!(taken, Ok(true), "an encode holds the queue lock only for its submits");
    }

    #[test]
    fn the_cpu_pixels_of_a_gpu_scene_can_be_made_under_the_queue_lock() {
        let Ok(shared) = super::SharedGpuContext::get() else {
            return;
        };
        let nested = PBR_SCENE.replacen(
            r#""material":{"#,
            &format!(r#""material":{{"map":{{"scene":{PBR_SCENE},"width":16,"height":16}},"#),
            1,
        );
        let bytes = |under_lock: bool| {
            let (_dir, scenes) = scenes();
            let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::BLACK);
            list.push(carrier(&stored(&scenes, &nested), 64, 48, true));
            scenes.resolve(&mut list, None).expect("resolves");
            super::prepare_list(&list, Some(shared)).expect("prepares");
            let DisplayItem::Image(image) = &list.items()[0] else { panic!("an image") };
            let pixels = image.pixels.as_ref().expect("pixels");
            let _queue = under_lock.then(|| shared.lock_queue());
            pixels.rgba.load().expect("draws on the CPU").to_vec()
        };
        assert!(bytes(true) == bytes(false));
    }

    #[test]
    fn scenes_drawn_at_once_on_the_gpu_match_scenes_drawn_alone() {
        if super::SharedGpuContext::get().is_err() {
            return;
        }
        let (_dir, scenes) = scenes();
        let draw = |turn: u8| {
            let eye = format!(r#""position":[{},1.2,4.6]"#, 0.4 + f32::from(turn) * 0.1);
            let scene = PBR_SCENE.replacen(r#""position":[0.4,1.2,4.6]"#, &eye, 1);
            super::render_preview_rgba(&scenes.scene_assets, &scene, 96, 72, crate::render::Renderer::Gpu)
                .expect("the scene draws")
                .0
        };
        let draw = &draw;
        let alone: Vec<Vec<u8>> = (0..8).map(draw).collect();
        assert_ne!(alone[0], alone[1], "each turn is its own picture");
        for _ in 0..4 {
            let together: Vec<Vec<u8>> = std::thread::scope(|scope| {
                let draws: Vec<_> = (0..8).map(|turn| scope.spawn(move || draw(turn))).collect();
                draws.into_iter().map(|drawn| drawn.join().expect("a draw")).collect()
            });
            assert!(alone == together, "a scene does not depend on the scenes drawn beside it");
        }
    }

    #[test]
    fn gpu_paint_without_prepare_list_fails_instead_of_parsing_inside_queue_lock() {
        use nsh_render::Painter;

        let mut gpu = match Painter::with_gpu() {
            Ok(painter) => painter,
            Err(_) if !cfg!(target_os = "macos") => return,
            Err(error) => panic!("a Mac has a Metal device: {error}"),
        };
        gpu.set_texture_source(Arc::new(super::ThreeTextures));
        let (_dir, scenes) = scenes();
        let hash = stored(&scenes, PBR_SCENE);
        let mut list = DisplayList::new(Size::new(32.0, 24.0), 1.0, Rgba::BLACK);
        list.push(carrier(&hash, 32, 24, true));
        scenes.resolve(&mut list, None).expect("resolves");
        let mut out = vec![0u8; 32 * 24 * 4];
        let err =
            gpu.paint(&list, &mut out).expect_err("unprepared GPU paint must fail instead of locking inside queue");
        assert!(err.to_string().contains("prepare"), "error names prepare_list: {err}");
    }

    #[test]
    fn svg_image_href_rejects_traversal_absolute_paths_and_http_urls() {
        use nsh_media::{Frame, FrameSize, encode_png};
        use supermotion_3d::Assets as _;

        let outer = tempfile::tempdir().expect("outer dir");
        let root = outer.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        let green = Frame::filled(FrameSize::new(4, 4), [20, 230, 40, 255]);
        let secret_path = outer.path().join("secret.png");
        std::fs::write(&secret_path, encode_png(&green).expect("png")).unwrap();
        std::fs::write(root.join("ok.png"), encode_png(&green).expect("png")).unwrap();

        let assets = Arc::new(AssetResolver::new(&root, &[]).expect("resolver"));
        let scene_assets = super::SceneAssets::new(assets);
        let mut loader = super::SharedLoader {
            assets: &scene_assets,
            gpu: None,
            canvases: None,
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };

        for blocked in [
            "../secret.png".to_owned(),
            secret_path.to_string_lossy().into_owned(),
            "/etc/hosts".to_owned(),
            "https://example.com/a.png".to_owned(),
        ] {
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><rect width="16" height="16" fill="#000000"/><image href="{blocked}" x="0" y="0" width="16" height="16"/></svg>"##
            );
            let tex = loader.svg_texture(&svg, 16, 16, &[]).expect("renders without leaking outside file");
            let center = tex.texels()[8 * 16 + 8];
            assert!(center.y < 0.1, "blocked href {blocked:?} must not load outside image: {center:?}");
        }

        let allowed_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><rect width="16" height="16" fill="#000000"/><image href="ok.png" x="0" y="0" width="16" height="16"/></svg>"##;
        let tex = loader.svg_texture(allowed_svg, 16, 16, &[]).expect("allowed relative path renders");
        let center = tex.texels()[8 * 16 + 8];
        assert!(center.y > 0.5, "confined in-root ok.png renders green: {center:?}");
    }

    #[test]
    fn cpu_render_threads_uses_one_thread_when_multiple_workers_render() {
        assert_eq!(super::cpu_render_threads(16, 1), 16);
        assert_eq!(super::cpu_render_threads(1, 1), 1);
        assert_eq!(super::cpu_render_threads(0, 1), 1);
        assert_eq!(super::cpu_render_threads(16, 2), 1);
        assert_eq!(super::cpu_render_threads(16, 4), 1);
        assert_eq!(super::cpu_render_threads(8, 3), 1);
        assert_eq!(super::cpu_render_threads(8, 0), 8);
    }

    #[test]
    fn texture_cache_evicts_oldest_when_byte_budget_exceeded() {
        let mut cache = super::TextureCache::new(64, 200_000);
        for i in 0..4u8 {
            let rgba = vec![i; 64 * 64 * 4];
            let tex = Arc::new(supermotion_3d::Texture::from_srgb_rgba8(64, 64, &rgba).expect("tex"));
            cache.insert(format!("k{i}"), tex, 0);
        }
        assert!(cache.bytes <= 200_000, "bytes stayed within budget: {}", cache.bytes);
        assert!(cache.get("k0").is_none(), "oldest texture evicted by byte budget");
        assert!(cache.get("k1").is_none(), "second oldest evicted by byte budget");
        assert!(cache.get("k2").is_some() && cache.get("k3").is_some(), "newest textures retained");
    }

    fn wait_for_mesh_waiter(state: &std::sync::Mutex<super::MeshCacheState>, key: &supermotion_3d::MeshKey) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            let count = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .flights
                .get(key)
                .map(Arc::strong_count)
                .unwrap_or(0);
            if count >= 3 {
                return;
            }
            std::thread::yield_now();
        }
        panic!("waiter never joined mesh flight");
    }

    #[test]
    fn mesh_singleflight_deduplicates_concurrent_same_key_builds() {
        use std::sync::{Barrier, Mutex, atomic::AtomicUsize};

        let state = Arc::new(Mutex::new(super::MeshCacheState::new(16)));
        let key = supermotion_3d::MeshKey::hashed("dedup", [1; 32]);
        let started = Arc::new(Barrier::new(2));
        let builds = Arc::new(AtomicUsize::new(0));

        let leader = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            let builds = builds.clone();
            std::thread::spawn(move || {
                super::mesh_get_or_build(&state, key.clone(), &mut || {
                    builds.fetch_add(1, Ordering::SeqCst);
                    started.wait();
                    wait_for_mesh_waiter(&state, &key);
                    Ok(supermotion_3d::Mesh::default())
                })
                .expect("leader builds mesh")
            })
        };

        let follower = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            let builds = builds.clone();
            std::thread::spawn(move || {
                started.wait();
                super::mesh_get_or_build(&state, key, &mut || {
                    builds.fetch_add(1, Ordering::SeqCst);
                    Ok(supermotion_3d::Mesh::default())
                })
                .expect("follower receives shared mesh")
            })
        };

        let first = leader.join().expect("leader thread");
        let second = follower.join().expect("follower thread");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(builds.load(Ordering::SeqCst), 1);

        let third = super::mesh_get_or_build(&state, key, &mut || {
            builds.fetch_add(1, Ordering::SeqCst);
            Ok(supermotion_3d::Mesh::default())
        })
        .expect("cached hit");
        assert!(Arc::ptr_eq(&first, &third));
        assert_eq!(builds.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn mesh_singleflight_allows_distinct_keys_to_build_concurrently() {
        use std::sync::{Barrier, Mutex};

        let state = Arc::new(Mutex::new(super::MeshCacheState::new(16)));
        let both_building = Arc::new(Barrier::new(2));
        let key_a = supermotion_3d::MeshKey::hashed("a", [1; 32]);
        let key_b = supermotion_3d::MeshKey::hashed("b", [2; 32]);

        let spawn_build = |key: supermotion_3d::MeshKey| {
            let state = state.clone();
            let both_building = both_building.clone();
            std::thread::spawn(move || {
                super::mesh_get_or_build(&state, key, &mut || {
                    both_building.wait();
                    Ok(supermotion_3d::Mesh::default())
                })
                .expect("distinct key builds")
            })
        };

        let thread_a = spawn_build(key_a);
        let thread_b = spawn_build(key_b);
        let a = thread_a.join().expect("thread a");
        let b = thread_b.join().expect("thread b");
        assert!(!Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn mesh_singleflight_propagates_error_and_retries_next_call() {
        use std::sync::{Barrier, Mutex, atomic::AtomicUsize};

        let state = Arc::new(Mutex::new(super::MeshCacheState::new(16)));
        let key = supermotion_3d::MeshKey::hashed("retry", [3; 32]);
        let started = Arc::new(Barrier::new(2));
        let builds = Arc::new(AtomicUsize::new(0));

        let leader = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            let builds = builds.clone();
            std::thread::spawn(move || {
                super::mesh_get_or_build(&state, key.clone(), &mut || {
                    builds.fetch_add(1, Ordering::SeqCst);
                    started.wait();
                    wait_for_mesh_waiter(&state, &key);
                    Err(supermotion_3d::Error::new("boom"))
                })
            })
        };

        let follower = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            let builds = builds.clone();
            std::thread::spawn(move || {
                started.wait();
                super::mesh_get_or_build(&state, key, &mut || {
                    builds.fetch_add(1, Ordering::SeqCst);
                    Ok(supermotion_3d::Mesh::default())
                })
            })
        };

        assert!(leader.join().expect("leader").unwrap_err().message().contains("boom"));
        assert!(follower.join().expect("follower").unwrap_err().message().contains("boom"));
        assert_eq!(builds.load(Ordering::SeqCst), 1);

        super::mesh_get_or_build(&state, key, &mut || {
            builds.fetch_add(1, Ordering::SeqCst);
            Ok(supermotion_3d::Mesh::default())
        })
        .expect("retry succeeds after error");
        assert_eq!(builds.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn mesh_singleflight_recovers_from_leader_panic_and_notifies_waiters() {
        use std::sync::{Barrier, Mutex};

        let state = Arc::new(Mutex::new(super::MeshCacheState::new(16)));
        let key = supermotion_3d::MeshKey::hashed("panic", [4; 32]);
        let started = Arc::new(Barrier::new(2));

        let leader = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            std::thread::spawn(move || {
                super::mesh_get_or_build(&state, key.clone(), &mut || {
                    started.wait();
                    wait_for_mesh_waiter(&state, &key);
                    panic!("mesh boom");
                })
            })
        };

        let follower = {
            let state = state.clone();
            let key = key.clone();
            let started = started.clone();
            std::thread::spawn(move || {
                started.wait();
                super::mesh_get_or_build(&state, key, &mut || Ok(supermotion_3d::Mesh::default()))
            })
        };

        assert!(leader.join().is_err());
        let follower_err = follower.join().expect("follower did not panic").unwrap_err();
        assert!(follower_err.message().contains("panicked"), "unexpected error: {follower_err}");
        assert!(state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).flights.is_empty());

        super::mesh_get_or_build(&state, key, &mut || Ok(supermotion_3d::Mesh::default()))
            .expect("next call builds cleanly after panic");
    }

    #[test]
    fn an_unchanging_canvas_is_painted_only_once() {
        use super::Assets as _;
        use nsh_core::canvas::{CanvasOp, Drawing, Num, Paint as CanvasPaint};

        let (dir, scenes) = scenes();
        let _ = dir;
        let red_item = nsh_scene::display::CanvasItem {
            size: Size::new(16.0, 16.0),
            pixel_ratio: 1.0,
            drawing: Arc::new(Drawing {
                ops: vec![
                    CanvasOp::FillStyle(CanvasPaint::Color(nsh_core::Color::rgba(255, 0, 0, 255))),
                    CanvasOp::FillRect([Num::Const(0.0), Num::Const(0.0), Num::Const(16.0), Num::Const(16.0)]),
                ],
                ..Default::default()
            }),
            slots: Vec::new(),
            rtl: false,
        };
        let mut list = DisplayList::new(Size::new(16.0, 16.0), 1.0, super::Rgba::TRANSPARENT);
        list.push_named_canvas(Arc::from("hud"), red_item);
        let (snapshot, _) = super::snapshot_named_canvases(&list).expect("snapshots");
        let mut loader = super::SharedLoader {
            assets: &scenes.scene_assets,
            gpu: None,
            canvases: snapshot.as_deref(),
            lists: None,
            outlines: None,
            depth: 0,
            max_subtree_depth: 0,
            variants: super::FxHashMap::default(),
        };

        assert_eq!(scenes.canvas_paint_count(), 0);
        let first = loader.canvas_texture("hud", 16, 16, false).expect("first paint");
        assert_eq!(scenes.canvas_paint_count(), 1);
        let second = loader.canvas_texture("hud", 16, 16, false).expect("cached paint");
        assert_eq!(scenes.canvas_paint_count(), 1);
        assert!(Arc::ptr_eq(&first, &second));

        let resized = loader.canvas_texture("hud", 32, 32, false).expect("resized paint");
        assert_eq!(scenes.canvas_paint_count(), 2);
        assert!(!Arc::ptr_eq(&first, &resized));
    }

    #[test]
    fn duplicate_canvas_name_with_different_drawing_errors() {
        use nsh_core::canvas::{CanvasOp, Drawing, Num, Paint as CanvasPaint};

        let make = |r: u8, b: u8| nsh_scene::display::CanvasItem {
            size: Size::new(16.0, 16.0),
            pixel_ratio: 1.0,
            drawing: Arc::new(Drawing {
                ops: vec![
                    CanvasOp::FillStyle(CanvasPaint::Color(nsh_core::Color::rgba(r, 0, b, 255))),
                    CanvasOp::FillRect([Num::Const(0.0), Num::Const(0.0), Num::Const(16.0), Num::Const(16.0)]),
                ],
                ..Default::default()
            }),
            slots: Vec::new(),
            rtl: false,
        };

        let mut same = DisplayList::new(Size::new(16.0, 16.0), 1.0, super::Rgba::TRANSPARENT);
        same.push_named_canvas(Arc::from("dup"), make(255, 0));
        same.push_named_canvas(Arc::from("dup"), make(255, 0));
        assert!(super::snapshot_named_canvases(&same).is_ok());

        let mut diff = DisplayList::new(Size::new(16.0, 16.0), 1.0, super::Rgba::TRANSPARENT);
        diff.push_named_canvas(Arc::from("dup"), make(255, 0));
        diff.push_named_canvas(Arc::from("dup"), make(0, 255));
        let error = super::snapshot_named_canvases(&diff).expect_err("must reject conflicting duplicate").to_string();
        assert!(error.contains("dup") && error.contains("duplicate"), "unexpected error: {error}");
    }

    fn resolve_single_3d(scenes: &ThreeScenes, json: &str, width: u32, height: u32) -> DisplayList {
        let hash = stored(scenes, json);
        let mut list = DisplayList::new(Size::new(width as f32, height as f32), 1.0, Rgba::BLACK);
        list.push(carrier(&hash, width, height, true));
        scenes.resolve(&mut list, None).expect("resolves 3D scene");
        list
    }

    #[test]
    fn slow_cpu_workload_detects_path_tracing_caustics_and_nested_traced_scenes() {
        let (_dir, scenes) = scenes();
        let path_caustics = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","quality":{"mode":"path","samples":32,"bounces":6,"denoise":true,"caustics":true},"objects":[]}"#;
        let list = resolve_single_3d(&scenes, path_caustics, 64, 48);
        let workload = super::slow_cpu_workload(&[(list, 1)], 1, 1).expect("path tracing detected");
        assert!(workload.has_path_tracing);
        assert_eq!((workload.max_width, workload.max_height, workload.frames), (64, 48, 1));
        assert!(
            workload.features.iter().any(|f| f == "path tracing (32 samples, 6 bounces, denoise)"),
            "{:?}",
            workload.features
        );
        assert!(workload.features.iter().any(|f| f == "caustics (photon mapping)"), "{:?}", workload.features);

        let caustics_only = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","quality":{"caustics":true},"objects":[]}"#;
        let list = resolve_single_3d(&scenes, caustics_only, 64, 48);
        let workload = super::slow_cpu_workload(&[(list, 1)], 1, 1).expect("caustics-only detected");
        assert!(workload.has_path_tracing);
        assert_eq!(workload.features, vec!["caustics (photon mapping)"]);

        let normal_pass = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","output":"normal","quality":{"mode":"path","samples":64},"objects":[]}"#;
        let list = resolve_single_3d(&scenes, normal_pass, 1920, 1080);
        assert!(super::slow_cpu_workload(&[(list, 1)], 60, 1).is_none());

        let nested = serde_json::json!({
            "camera": { "position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
            "environment": "none",
            "objects": [{
                "kind": "mesh",
                "component": "Mesh",
                "geometry": "plane",
                "args": [2, 2],
                "material": {
                    "map": {
                        "width": 512,
                        "height": 512,
                        "scene": {
                            "camera": { "position": [0, 0, 4], "target": [0, 0, 0], "up": [0, 1, 0], "fov": 45, "near": 0.1, "far": 100 },
                            "environment": "none",
                            "quality": { "mode": "path", "samples": 16, "bounces": 3 },
                            "objects": []
                        }
                    }
                }
            }]
        })
        .to_string();
        let list = resolve_single_3d(&scenes, &nested, 320, 180);
        let workload = super::slow_cpu_workload(&[(list, 1)], 1, 1).expect("nested path tracing detected");
        assert!(workload.has_path_tracing);
        assert!(workload.features.iter().any(|f| f.contains("path tracing (16 samples, 3 bounces, denoise)")));
    }

    #[test]
    fn slow_cpu_workload_leaves_normal_2d_and_lightweight_3d_unrestricted() {
        let (_dir, scenes) = scenes();
        let plain_2d = DisplayList::new(Size::new(3840.0, 2160.0), 1.0, Rgba::BLACK);
        assert!(super::slow_cpu_workload(&[(plain_2d, 1)], 1800, 1).is_none());

        let pbr = resolve_single_3d(&scenes, PBR_SCENE, 1920, 1080);
        assert!(super::slow_cpu_workload(&[(pbr, 1)], 1800, 1).is_none());

        let small_heavy = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","ssao":true,"dof":{"focusDistance":4,"aperture":1},"godRays":{"position":[0,3,-20],"intensity":4},"post":{"ssr":{"strength":0.6}},"objects":[{"kind":"volume","type":"smoke","steps":64}]}"#;
        let small = resolve_single_3d(&scenes, small_heavy, 240, 180);
        assert!(super::slow_cpu_workload(&[(small, 1)], 30, 1).is_none());
    }

    #[test]
    fn slow_cpu_workload_detects_high_res_volumes_and_screen_space_passes() {
        let (_dir, scenes) = scenes();
        let volume_scene = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","objects":[{"kind":"volume","type":"cloud","steps":96}]}"#;
        let vol_list = resolve_single_3d(&scenes, volume_scene, 1080, 1920);
        assert!(super::slow_cpu_workload(&[(vol_list.clone(), 1)], 1, 1).is_none());
        assert!(super::slow_cpu_workload(&[(vol_list.clone(), 1)], 9, 1).is_none());
        let vol = super::slow_cpu_workload(&[(vol_list, 1)], 10, 1).expect("multi-frame volume detected");
        assert!(!vol.has_path_tracing);
        assert!(vol.features.iter().any(|f| f == "Volume3D (96 steps)"), "{:?}", vol.features);

        let multi_pass = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","ssao":{"radius":0.5,"intensity":1.0},"dof":{"focusDistance":4,"aperture":0.8,"maxBlur":0.04},"post":{"ssr":{"strength":0.5}},"godRays":{"position":[0,3,-20],"intensity":3},"objects":[]}"#;
        let hd_list = resolve_single_3d(&scenes, multi_pass, 1080, 1920);
        assert!(super::slow_cpu_workload(&[(hd_list.clone(), 1)], 1, 1).is_none());
        assert!(super::slow_cpu_workload(&[(hd_list.clone(), 1)], 9, 1).is_none());
        let hd = super::slow_cpu_workload(&[(hd_list, 1)], 300, 1).expect("multi-frame combined passes detected");
        assert!(!hd.has_path_tracing);
        for expected in ["depth of field (dof)", "SSAO ambient occlusion", "screen-space reflections (ssr)", "god rays"]
        {
            assert!(hd.features.iter().any(|f| f == expected), "missing {expected} in {:?}", hd.features);
        }

        let single_ssr = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"studio","post":{"ssr":{"strength":0.6}},"objects":[]}"#;
        let ssr_720p_still = resolve_single_3d(&scenes, single_ssr, 1280, 720);
        assert!(super::slow_cpu_workload(&[(ssr_720p_still.clone(), 1)], 1, 1).is_none());
        let ssr_720p_video = super::slow_cpu_workload(&[(ssr_720p_still, 1)], 30, 1).expect("720p multi-frame ssr");
        assert!(!ssr_720p_video.has_path_tracing);
        assert!(ssr_720p_video.features.iter().any(|f| f == "screen-space reflections (ssr)"));

        let uhd_list = resolve_single_3d(&scenes, multi_pass, 3840, 2160);
        assert!(super::slow_cpu_workload(&[(uhd_list.clone(), 1)], 1, 1).is_none());
        assert!(super::slow_cpu_workload(&[(uhd_list.clone(), 1)], 9, 1).is_none());
        let uhd_video = super::slow_cpu_workload(&[(uhd_list, 1)], 10, 1).expect("uhd video detected");
        assert!(!uhd_video.has_path_tracing);

        let mb_list = resolve_single_3d(&scenes, multi_pass, 1920, 1080);
        assert!(super::slow_cpu_workload(&[(mb_list.clone(), 1)], 9, 8).is_none());
        let mb_video = super::slow_cpu_workload(&[(mb_list, 1)], 10, 4).expect("motion blur video detected");
        assert!(!mb_video.has_path_tracing);
        assert!(mb_video.features.iter().any(|f| f == "3D motion blur (4x subframes)"), "{:?}", mb_video.features);
    }

    #[test]
    fn uncompressed_embed_png_matches_fast_png_across_all_alpha_values() {
        let (width, height) = (256u32, 4u32);
        let mut raw = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let a = x as u8;
                let (r, g, b) = match y {
                    0 => (255, 128, 64),
                    1 => (x as u8, 255 - x as u8, (x as u8).wrapping_mul(3)),
                    2 => (200, 100, 50),
                    _ => (0, 0, 0),
                };
                raw.extend_from_slice(&[r, g, b, a]);
            }
        }

        let stored_png = super::encode_embed_png(width, height, &raw).expect("stored png");
        let mut fast_png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut fast_png, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            encoder.set_filter(png::Filter::NoFilter);
            let mut writer = encoder.write_header().expect("header");
            writer.write_image_data(&raw).expect("image data");
            writer.finish().expect("finish");
        }
        let flat = vec![0; raw.len()];
        let flat_png = super::encode_embed_png(width, height, &flat).expect("flat png");
        assert!(flat_png.len() > flat.len(), "stored PNG should remain uncompressed");

        let fonts = nsh_render::FontRegistry::new(false);
        for svg in [
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="4" viewBox="0 0 256 4"><rect width="256" height="4" fill="#161b22"/><image href="embed:cube" x="0" y="0" width="256" height="4"/></svg>"##.as_slice(),
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="4" viewBox="0 0 256 4"><image href="embed:cube" x="0" y="0" width="256" height="4"/></svg>"##.as_slice(),
        ] {
            let stored_data = nsh_render::SvgImageData::from_vec(stored_png.clone());
            let got = nsh_render::rasterize_svg_rgba8(svg, width, height, &fonts, move |href| {
                (href == "embed:cube").then(|| stored_data.clone())
            })
            .expect("rasterizes stored embed");
            let fast_bytes = fast_png.clone();
            let expected = nsh_render::rasterize_svg(svg, width, height, &fonts, move |href| {
                (href == "embed:cube").then(|| fast_bytes.clone())
            })
            .expect("rasterizes fast embed");
            assert_eq!(&*got, expected.as_slice());
        }
    }

    #[test]
    fn stored_outlines_draw_the_same_picture_as_inline_contours_and_stay_bounded() {
        const EXTRUDE_SCENE: &str = r#"{"camera":{"position":[0,0,4],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","lights":[{"type":"directional","color":[1,1,1],"intensity":2,"position":[1,2,4]}],"objects":[{"kind":"extrude","component":"Extrude3D","depth":0.4,"bevelSize":0.02,"bevelSegments":2,CONTOUR,"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}]}"#;
        const RING: &str = "[[-1,-0.8,1,-0.8,0,1]]";

        let (_dir, scenes) = scenes();
        scenes.store_outline_json("o1", RING).expect("stores outline");
        scenes.store_outline_json("o2", RING).expect("stores equal outline");
        scenes.store_outline_json("o3", "[[-1,-0.8,1.2,-0.8,0,1]]").expect("stores changed outline");

        let inline = EXTRUDE_SCENE.replace("CONTOUR", &format!(r#""contours":{RING}"#));
        let stored_1 = EXTRUDE_SCENE.replace("CONTOUR", r#""outline":{"stored":"o1"}"#);
        let stored_2 = EXTRUDE_SCENE.replace("CONTOUR", r#""outline":{"stored":"o2"}"#);
        let stored_3 = EXTRUDE_SCENE.replace("CONTOUR", r#""outline":{"stored":"o3"}"#);

        let h1 = scenes.store(&stored_1).expect("stores outline scene 1");
        let h2 = scenes.store(&stored_2).expect("stores outline scene 2");
        let h3 = scenes.store(&stored_3).expect("stores outline scene 3");
        assert_eq!(h1, h2, "scene hash follows outline values and not ids");
        assert_ne!(h1, h3, "changed outline changes scene hash");

        let load_slot = |id: &str, json: &str| {
            scenes.store_slot(id, json).expect("stores slot");
            scenes.picture(&format!("{id}_1"), 64, 48).expect("a picture").rgba.load().expect("renders").clone()
        };
        let plain = load_slot("e1", &inline);
        assert!(plain.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count() > 50, "extrude is drawn");
        assert_eq!(plain, load_slot("e2", &stored_1), "stored outline matches inline contours bit-for-bit");
        assert_eq!(plain, *scenes.picture(&h1, 64, 48).expect("named picture").rgba.load().expect("renders"));

        let blurred_hash = scenes.store_blurred_slot("e3", &[&stored_1, &stored_1, &stored_1]).expect("blurred");
        let blurred_same = scenes.store_blurred_slot("e4", &[&stored_2, &stored_2, &stored_2]).expect("blurred same");
        assert_eq!(blurred_hash, blurred_same, "deduplicated blurred subframes keep the same hash");

        assert!(scenes.store_outline_json("bad_odd", "[[0,0,1]]").is_err());
        assert!(scenes.store_outline_json("bad_type", "[1]").is_err());

        const LIMIT: usize = 16 * 1024;
        *scenes.lock_outlines() = super::OutlineStore::new(LIMIT);
        let big_ring = |frame: usize| {
            let values: Vec<f64> = (0..512).map(|i| (frame * 512 + i) as f64 * 0.01).collect();
            serde_json::to_string(&[values]).expect("json")
        };
        let scene_for = |id: &str, t: usize| {
            format!(r#"{{"t":{t},"objects":[{{"kind":"extrude","depth":0.2,"outline":{{"stored":"{id}"}}}}]}}"#)
        };
        scenes.store_outline_json("still", &big_ring(9999)).expect("stores still outline");
        scenes.store_slot("s1", &scene_for("still", 0)).expect("mounts still outline");
        for frame in 0..120 {
            let id = format!("f{frame}");
            scenes.store_outline_json(&id, &big_ring(frame)).expect("stores outline");
            scenes.store_slot("s2", &scene_for(&id, 0)).expect("stores slot");
            let store = scenes.lock_outlines();
            assert!(store.bytes <= LIMIT, "{} bytes held at frame {frame}", store.bytes);
            assert!(store.names.len() <= 64, "{} ids held at frame {frame}", store.names.len());
        }
        scenes.store_slot("s1", &scene_for("still", 1)).expect("mounted outline outlives LRU bound");
        assert!(scenes.store_slot("s2", &scene_for("f0", 1)).is_err(), "evicted outline fails cleanly");
    }

    #[test]
    fn shared_scene_assets_reuse_meshes_across_three_scenes_instances_and_guard_animated_svg() {
        use supermotion_3d::Object;

        let (_dir, primary) = scenes();
        let peer = super::ThreeScenes::with_assets(primary.shared_assets());
        let json = r#"{"camera":{"position":[0,0,5],"target":[0,0,0],"up":[0,1,0],"fov":45,"near":0.1,"far":100},"environment":"none","objects":[{"kind":"mesh","component":"Mesh","geometry":"box","args":[1,1,1],"matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]}]}"#;
        let a = super::parse_on_cpu(primary.assets(), json).expect("primary parses");
        let b = super::parse_on_cpu(peer.assets(), json).expect("peer parses");
        let (Object::Mesh { mesh: ma, .. }, Object::Mesh { mesh: mb, .. }) = (&a.objects[0], &b.objects[0]) else {
            panic!("expected meshes");
        };
        assert!(Arc::ptr_eq(ma, mb), "parallel drivers sharing SceneAssets must share Arc<Mesh>");

        assert!(!super::has_animated_texture(r#"{"text":"<set foo/> keyframes"}"#));
        assert!(super::has_animated_texture(r#"{"svg":"<svg><rect><animate attributeName='x'/></rect></svg>"}"#));
    }

    #[test]
    fn extrude3d_leaves_a_small_scene_text_with_stored_outline() {
        use crate::review::{Session, Source};

        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = dir.path().join("extrude.tsx");
        std::fs::write(
            &entry,
            r##"import { mount } from "nsh";
import { Composition, Extrude3D, Scene3D } from "supermotion";

const ring: [number, number][] = Array.from({ length: 400 }, (_, i) => {
  const a = (i / 400) * Math.PI * 2;
  return [Math.cos(a), Math.sin(a)];
});

const Extruded = () => (
  <Scene3D width={64} height={36} camera={{ position: [0, 0, 4], target: [0, 0, 0] }}>
    <Extrude3D contours={[ring]} depth={0.4} />
  </Scene3D>
);

mount(() => <Composition id="extrude" width={64} height={36} fps={10} durationInFrames={1} component={Extruded} />);
"##,
        )
        .expect("writes entry");
        let list = Session::open(&Source::new(&entry)).expect("session").display_list(0).expect("list");
        let mut texts = Vec::new();
        list.visit(&mut |item| {
            if let DisplayItem::Image(image) = item
                && let Some(scene) = image.pixels.as_ref().and_then(super::HeldScene::behind)
            {
                texts.push(scene.json().to_owned());
            }
        });
        let [text] = texts.as_slice() else { panic!("{} scenes", texts.len()) };
        assert!(text.len() < 2 * 1024 && text.contains(super::OUTLINE_FIELD), "{} bytes: {text}", text.len());
    }
}
