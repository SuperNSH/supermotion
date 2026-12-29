use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    Color, Command, Edges, EventKind, EventPayload, JsonValue, MountBatch, MountItem, NodeId, Point, Points, ROOT_ID,
    Size, TextEngine, ViewKind,
    animation::{Animator, Finished},
    canvas::render::{ImageFormat, RenderFailure},
    platform::{ColorScheme, Locale, TimeZone},
    shader::{Shader, ShaderLayer, UniformValue},
    time::Clock,
};
use nsh_engine::{EngineConfig, EngineControl, EnvironmentPins, HostChannel, LocalEngine, MountSink};
use nsh_media::{
    Compress, Duck, Effects, EqBand, EqKind, LoopCurve, MAX_PLAYBACK_RATE, MIN_PLAYBACK_RATE, Reverb, USER_LOG_TARGET,
};
use rustc_hash::FxHashSet;
use serde_json::{Value, json};

use crate::{
    assets::AssetResolver,
    batch,
    bundle::{Bundle, LazySourceMap},
    error::Error,
    kit::Kit,
    reading_speed::{CaptionPage, parse_pages},
    suggest,
};

// why: nsh stops an embedded app's call after 2 s of wall time, which valid work passes on a slow computer.
const SCRIPT_CALL_LIMIT: Duration = Duration::from_secs(20);

pub const FRAME_EVENT: &str = "supermotion:frame";
pub const SELECT_EVENT: &str = "supermotion:select";
pub const PROPS_EVENT: &str = "supermotion:props";
pub const RESOLVE_EVENT: &str = "supermotion:resolve";
pub const AUDIO_PASS_EVENT: &str = "supermotion:audio-pass";
pub const AUDIO_SWEEP_EVENT: &str = "supermotion:audio-sweep";
const BAKE_SPEC: &str = "supermotion:bake-spec";
const BAKES_EVENT: &str = "supermotion:bakes";
pub const COMPOSITION_POST: &str = "supermotion:composition";
pub const AUDIO_POST: &str = "supermotion:audio";
pub(crate) const ANIMATED_SVG_POST: &str = "supermotion:animated-svg";
const CAPTIONS_POST: &str = "supermotion:captions";
pub const DELAY_POST: &str = "supermotion:delay-render";
pub const CONTINUE_POST: &str = "supermotion:continue-render";
pub const CANCEL_POST: &str = "supermotion:cancel-render";
pub const STUDIO_POST: &str = "supermotion:studio";
pub const THREE_SCENE_POST: &str = "supermotion:three-scene";
pub const THREE_SCENE_DROP: &str = "supermotion:three-scene-drop";
pub const RUNTIME_SHADER_POST: &str = "supermotion:runtime-shader";
pub const RUNTIME_SHADER_DROP: &str = "supermotion:runtime-shader-drop";
const WGSL_CHECK_POST: &str = "supermotion:wgsl-check";
pub const LOTTIE_POST: &str = "supermotion:lottie";
pub const LOTTIE_DROP: &str = "supermotion:lottie-drop";

#[derive(Debug, Clone, PartialEq)]
pub struct CompositionMeta {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_in_frames: u32,
    pub seed: Option<u64>,
    pub background: Color,
    pub motion_blur: Option<MotionBlur>,
    pub loudness: Option<f64>,
    pub schema: Option<Value>,
}

impl CompositionMeta {
    pub fn size(&self) -> Size<Points> {
        Size::new(Points(self.width as f32), Points(self.height as f32))
    }

    pub fn time(&self, frame: u32) -> f64 {
        f64::from(frame) / self.fps
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlur {
    pub samples: u32,
    pub shutter_angle: f64,
}

impl MotionBlur {
    pub fn new(samples: u32, shutter_angle: f64) -> Result<Self, Error> {
        check_motion_blur(f64::from(samples), shutter_angle).map_err(Error::invalid)
    }
}

fn check_motion_blur(samples: f64, shutter_angle: f64) -> Result<MotionBlur, String> {
    if !samples.is_finite() || samples.fract() != 0.0 || !(1.0..=64.0).contains(&samples) {
        return Err(format!("motion blur needs an integer sample count from 1 to 64, got {samples}"));
    }
    if !shutter_angle.is_finite() || shutter_angle <= 0.0 || shutter_angle > 360.0 {
        return Err(format!("motion blur needs a shutter angle above 0 and at most 360 degrees, got {shutter_angle}"));
    }
    Ok(MotionBlur { samples: samples as u32, shutter_angle })
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioClip {
    pub src: String,
    pub start_s: f64,
    pub end_s: Option<f64>,
    pub trim_start_s: f64,
    pub trim_end_s: Option<f64>,
    pub volume: f64,
    pub envelope: Vec<(f64, f64)>,
    pub looped: bool,
    pub from_video: bool,
    pub pan: f64,
    pub playback_rate: f64,
    pub pitch_semitones: f64,
    pub lowpass_hz: Option<f64>,
    pub highpass_hz: Option<f64>,
    pub effects: Option<Effects>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipMix {
    pub preserve_pitch: bool,
    pub loop_curve: LoopCurve,
    pub stream_index: usize,
    pub voice: bool,
    pub duck: Option<Duck>,
}

impl Default for ClipMix {
    fn default() -> Self {
        Self { preserve_pitch: true, loop_curve: LoopCurve::Extend, stream_index: 0, voice: false, duck: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixClip {
    pub clip: AudioClip,
    pub mix: ClipMix,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackMeta {
    pub kind: String,
    pub name: Option<String>,
    pub from: f64,
    pub end: Option<f64>,
    pub depth: u32,
    pub sound: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StudioInfo {
    pub tracks: Vec<TrackMeta>,
    pub defaults: BTreeMap<String, Value>,
}

#[derive(Debug)]
pub struct FrameOutput {
    pub frame: u32,
    pub time: f64,
    pub batches: Vec<MountBatch>,
}

#[derive(Debug, Clone)]
pub struct DriverOptions {
    pub track_animations: bool,
    pub delay_timeout: Duration,
}

impl Default for DriverOptions {
    fn default() -> Self {
        Self { track_animations: true, delay_timeout: Duration::from_secs(30) }
    }
}

#[derive(Default)]
struct Shared {
    entries: Vec<Entry>,
    audio: Vec<MixClip>,
    delays: BTreeMap<u64, String>,
    errors: Vec<String>,
    metadata_failure: Option<String>,
    studio: StudioInfo,
    animated_inline_svg: bool,
    captions: Vec<CaptionPage>,
    declares_bakes: BTreeSet<String>,
    bake_reply: Option<Value>,
}

enum Entry {
    Pending { id: String, token: u64 },
    Ready(CompositionMeta),
}

impl Entry {
    fn id(&self) -> &str {
        match self {
            Self::Pending { id, .. } => id,
            Self::Ready(meta) => &meta.id,
        }
    }
}

enum Post {
    Static(CompositionMeta),
    Pending { id: String, token: u64 },
    Resolved { meta: CompositionMeta, token: u64 },
    Failed { id: String, token: u64, message: String },
}

fn apply_post(shared: &mut Shared, post: Post) {
    match post {
        Post::Static(meta) => register(shared, Entry::Ready(meta)),
        Post::Pending { id, token } => register(shared, Entry::Pending { id, token }),
        Post::Resolved { meta, token } => {
            let slot = shared.entries.iter().position(
                |entry| matches!(entry, Entry::Pending { id, token: pending } if *id == meta.id && *pending == token),
            );
            match slot {
                Some(index) => shared.entries[index] = Entry::Ready(meta),
                None => {
                    shared.errors.push(format!("calculateMetadata of `{}` resolved without a pending request", meta.id))
                }
            }
        }
        Post::Failed { id, token, message } => {
            let pending = shared.entries.iter().any(|entry| {
                matches!(entry, Entry::Pending { id: pending_id, token: pending } if *pending_id == id && *pending == token)
            });
            if pending {
                if shared.metadata_failure.is_none() {
                    shared.metadata_failure = Some(message);
                }
            } else {
                shared.errors.push(message);
            }
        }
    }
}

fn register(shared: &mut Shared, entry: Entry) {
    if shared.entries.iter().any(|known| known.id() == entry.id()) {
        let id = entry.id().to_owned();
        shared.errors.push(format!("two compositions registered the id `{id}`"));
    } else {
        shared.entries.push(entry);
    }
}

fn wgsl_problem(data: &Value) -> Option<String> {
    let text = |key| data.get(key).and_then(Value::as_str).unwrap_or_default();
    let who = text("who");
    match Shader::compile(text("source")) {
        Err(error) => Some(format!("{who}: the shader does not compile: {error}")),
        Ok(shader) if shader.animated() => {
            Some(format!("{who}: nsh.time counts from when the frame was first drawn; pass the time through uniforms"))
        }
        Ok(shader) => {
            let problem = uniform_problem(shader, data.get("values")?.as_object()?)?;
            Some(format!("{who}: {problem}"))
        }
    }
}

fn uniform_problem(shader: Shader, values: &serde_json::Map<String, Value>) -> Option<String> {
    let mut packed = Vec::with_capacity(values.len());
    for (name, value) in values {
        let Some(value) = uniform_value(value) else {
            return Some(format!("uniform `{name}` has a value no shader can take"));
        };
        packed.push((Arc::from(name.as_str()), value));
    }
    let mut warnings = Vec::new();
    ShaderLayer::new(shader.clone(), &packed, &mut warnings);
    let missing = shader.uniforms().iter().find(|field| !values.contains_key(&*field.name));
    warnings.into_iter().next().or_else(|| missing.map(|field| format!("uniform `{}` has no value", field.name)))
}

fn uniform_value(value: &Value) -> Option<UniformValue> {
    match value {
        Value::Number(number) => number.as_f64().map(|number| UniformValue::Number(number as f32)),
        Value::String(text) => Color::parse(text).map(UniformValue::Color),
        Value::Array(items) => items.iter().map(uniform_value).collect::<Option<Vec<_>>>().map(UniformValue::List),
        Value::Object(_) => Some(UniformValue::Animated(0)),
        Value::Null | Value::Bool(_) => None,
    }
}

#[derive(Clone, Default)]
struct Sink {
    batches: Arc<Mutex<Vec<MountBatch>>>,
    has_batches: Arc<AtomicBool>,
    errors: Arc<Mutex<Vec<String>>>,
    has_errors: Arc<AtomicBool>,
    frame_requests: Arc<AtomicU64>,
    frame_wanted: Arc<AtomicBool>,
}

impl MountSink for Sink {
    fn submit(&self, batch: MountBatch) {
        lock(&self.batches).push(batch);
        self.has_batches.store(true, Ordering::Release);
    }

    fn request_frame(&self) {
        self.frame_requests.fetch_add(1, Ordering::Relaxed);
        self.frame_wanted.store(true, Ordering::Relaxed);
    }

    fn report_error(&self, message: &str) {
        lock(&self.errors).push(message.to_owned());
        self.has_errors.store(true, Ordering::Release);
    }
}

fn replace_sent_texts(batches: &mut [MountBatch], sent: usize) {
    let (earlier, later) = batches.split_at_mut(sent);
    let mut places = HashMap::new();
    for (batch, items) in earlier.iter().enumerate() {
        for (index, item) in items.items.iter().enumerate() {
            if let MountItem::Text { id, .. } = item {
                places.insert(*id, (batch, index));
            }
        }
    }
    for batch in later {
        batch.items.retain_mut(|item| {
            let MountItem::Text { id, .. } = item else { return true };
            let Some(&(batch, index)) = places.get(id) else { return true };
            std::mem::swap(&mut earlier[batch].items[index], item);
            false
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn manual_start() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

pub struct Driver<M: TextEngine + 'static> {
    engine: LocalEngine<M>,
    control: EngineControl,
    clock: Clock,
    epoch: Instant,
    host: HostChannel,
    kit: Arc<Kit>,
    source_map: Option<LazySourceMap>,
    bake_cache: PathBuf,
    bake_reports: Vec<crate::review::BakeReport>,
    sink: Sink,
    shared: Arc<Mutex<Shared>>,
    has_shared_error: Arc<AtomicBool>,
    has_delays: Arc<AtomicBool>,
    animated_inline_svg: Arc<AtomicBool>,
    events_queued: AtomicBool,
    next_due: Option<Instant>,
    due_known: bool,
    animator: Animator,
    pending: Vec<MountBatch>,
    options: DriverOptions,
    ready_hook: Option<Box<dyn Fn() -> bool + Send + 'static>>,
    given_props: BTreeSet<String>,
    cancelled: Option<Box<dyn Fn() -> bool + Send + 'static>>,
    viewport: Size<Points>,
    selected: Option<CompositionMeta>,
    frame_now: f64,
    next_frame: u32,
    sub_offset: f64,
    steps: u32,
    typeset_layouts: u64,
    live_texts: FxHashSet<NodeId>,
    #[cfg(test)]
    work_counts_calls: u64,
    settling: Arc<SettleState>,
}

#[derive(Default)]
struct SettleState {
    idle: AtomicBool,
    answered: AtomicBool,
    advanced: AtomicBool,
    due: Mutex<Option<Instant>>,
}

impl SettleState {
    fn reset(&self) {
        self.idle.store(false, Ordering::SeqCst);
        self.answered.store(false, Ordering::SeqCst);
        self.advanced.store(false, Ordering::SeqCst);
        *lock(&self.due) = None;
    }
}

impl<M: TextEngine + 'static> Driver<M> {
    pub fn start(bundle: &Bundle, viewport: Size<Points>, pixel_ratio: f32, text_engine: M) -> Result<Self, Error> {
        Self::start_with(bundle, viewport, pixel_ratio, text_engine, DriverOptions::default())
    }

    pub fn start_with(
        bundle: &Bundle,
        viewport: Size<Points>,
        pixel_ratio: f32,
        text_engine: M,
        options: DriverOptions,
    ) -> Result<Self, Error> {
        let clock = Clock::manual(manual_start());
        let sink = Sink::default();
        let host = HostChannel::new();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let has_shared_error = Arc::new(AtomicBool::new(false));
        let has_delays = Arc::new(AtomicBool::new(false));
        let animated_inline_svg = Arc::new(AtomicBool::new(false));
        register_handlers(&host, &shared, &has_shared_error, &has_delays, &animated_inline_svg);
        let assets = Arc::new(AssetResolver::new(bundle.asset_root(), bundle.extensions.ui_sets())?);
        let kit = Kit::register(&host, assets.clone());
        let three = kit.three.clone();
        let three_kit = kit.clone();
        let three_state = shared.clone();
        let three_err = has_shared_error.clone();
        host.handle(THREE_SCENE_POST, move |call| {
            if three_kit.is_audio_pass() {
                return;
            }
            let data = call.data();
            let Some(id) = data.get("id").and_then(Value::as_str) else {
                lock(&three_state).errors.push("Scene3D: missing scene id".to_owned());
                three_err.store(true, Ordering::Release);
                return;
            };
            if let Some(scenes_val) = data.get("scenes") {
                let Some(array) = scenes_val.as_array() else {
                    lock(&three_state)
                        .errors
                        .push("Scene3D: motionBlur scenes must be an array of JSON strings".to_owned());
                    three_err.store(true, Ordering::Release);
                    return;
                };
                let mut scenes = Vec::with_capacity(array.len());
                for item in array {
                    let Some(scene) = item.as_str() else {
                        lock(&three_state)
                            .errors
                            .push("Scene3D: the scene must be the JSON text of a scene".to_owned());
                        three_err.store(true, Ordering::Release);
                        return;
                    };
                    scenes.push(scene);
                }
                if let Err(error) = three.store_blurred_slot(id, &scenes) {
                    lock(&three_state).errors.push(error.to_string());
                    three_err.store(true, Ordering::Release);
                }
                return;
            }
            let Some(scene) = data.get("scene").and_then(Value::as_str) else {
                lock(&three_state).errors.push("Scene3D: the scene must be the JSON text of a scene".to_owned());
                three_err.store(true, Ordering::Release);
                return;
            };
            if let Err(error) = three.store_slot(id, scene) {
                lock(&three_state).errors.push(error.to_string());
                three_err.store(true, Ordering::Release);
            }
        });
        let three_drop = kit.three.clone();
        host.handle(THREE_SCENE_DROP, move |call| {
            if let Some(id) = call.data().get("id").and_then(Value::as_str) {
                three_drop.drop_slot(id);
            }
        });
        let sksl = kit.sksl.clone();
        let sksl_kit = kit.clone();
        let sksl_state = shared.clone();
        let sksl_err = has_shared_error.clone();
        host.handle(RUNTIME_SHADER_POST, move |call| {
            if sksl_kit.is_audio_pass() {
                return;
            }
            let data = call.data();
            let Some(id) = data.get("id").and_then(Value::as_str) else {
                lock(&sksl_state).errors.push("RuntimeShader: missing shader slot id".to_owned());
                sksl_err.store(true, Ordering::Release);
                return;
            };
            let Some(shader) = data.get("shader").and_then(Value::as_str) else {
                lock(&sksl_state).errors.push("RuntimeShader: missing shader payload".to_owned());
                sksl_err.store(true, Ordering::Release);
                return;
            };
            if let Err(error) = sksl.store_slot(id, shader) {
                lock(&sksl_state).errors.push(error.to_string());
                sksl_err.store(true, Ordering::Release);
            }
        });
        let sksl_drop = kit.sksl.clone();
        host.handle(RUNTIME_SHADER_DROP, move |call| {
            if let Some(id) = call.data().get("id").and_then(Value::as_str) {
                sksl_drop.drop_slot(id);
            }
        });
        let wgsl_kit = kit.clone();
        let wgsl_state = shared.clone();
        let wgsl_err = has_shared_error.clone();
        host.handle(WGSL_CHECK_POST, move |call| {
            if wgsl_kit.is_audio_pass() {
                return;
            }
            if let Some(problem) = wgsl_problem(call.data()) {
                lock(&wgsl_state).errors.push(problem);
                wgsl_err.store(true, Ordering::Release);
            }
        });
        let lottie = kit.lottie.clone();
        let lottie_kit = kit.clone();
        let lottie_state = shared.clone();
        let lottie_err = has_shared_error.clone();
        host.handle(LOTTIE_POST, move |call| {
            if lottie_kit.is_audio_pass() {
                return;
            }
            if let Err(error) = lottie.update(call.data()) {
                lock(&lottie_state).errors.push(error);
                lottie_err.store(true, Ordering::Release);
            }
        });
        let lottie_drop = kit.lottie.clone();
        host.handle(LOTTIE_DROP, move |call| {
            if let Some(id) = call.data().get("id").and_then(Value::as_str) {
                lottie_drop.drop_slot(id);
            }
        });

        let mut config = EngineConfig::new(bundle.engine().clone());
        config.viewport = viewport;
        config.clock = clock.clone();
        config.host = host.clone();
        config.assets = Some(assets);
        config.content_culling = false;
        config.limits.call_budget = SCRIPT_CALL_LIMIT;
        config.limits.load_budget = SCRIPT_CALL_LIMIT;
        config.ui_sets = bundle.extensions.ui_sets().to_vec();
        config.environment.window = viewport;
        config.environment.pixel_ratio = pixel_ratio;
        config.environment.color_scheme = ColorScheme::Light;
        config.environment.reduce_motion = false;
        config.environment.shaders = true;
        config.environment.canvas_render = true;
        let mut pinned = EnvironmentPins::default();
        pinned.locale = Some(Locale::EN_US);
        pinned.time_zone = Some(TimeZone::UTC);
        pinned.reduce_motion = Some(false);
        pinned.safe_area = Some(Edges::default());
        config.pinned = pinned;

        let engine = LocalEngine::start(config, text_engine, sink.clone())
            .ok_or_else(|| Error::engine("the engine did not start"))?;
        let epoch = clock.now();
        let control = engine.control();
        let mut driver = Self {
            engine,
            control,
            clock,
            epoch,
            host,
            kit,
            source_map: bundle.source_map.clone(),
            bake_cache: crate::remote::current().cache().to_path_buf(),
            bake_reports: Vec::new(),
            sink,
            shared,
            has_shared_error,
            has_delays,
            animated_inline_svg,
            events_queued: AtomicBool::new(false),
            next_due: None,
            due_known: false,
            animator: Animator::default(),
            pending: Vec::new(),
            options,
            ready_hook: None,
            given_props: BTreeSet::new(),
            cancelled: None,
            viewport,
            selected: None,
            frame_now: 0.0,
            next_frame: 0,
            sub_offset: 0.0,
            steps: 0,
            typeset_layouts: 0,
            live_texts: FxHashSet::default(),
            #[cfg(test)]
            work_counts_calls: 0,
            settling: Arc::default(),
        };
        driver.settle()?;
        if driver.drain()? {
            driver.settle()?;
        }
        if crate::webgpu_views::uses_webgpu(bundle.code()) {
            let device = crate::webgpu_views::shared_device();
            driver.host.send(crate::webgpu_views::DEVICE_EVENT, json!(device)).map_err(Error::engine)?;
            driver.settle()?;
        }
        Ok(driver)
    }

    pub fn compositions(&self) -> Vec<CompositionMeta> {
        lock(&self.shared)
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Ready(meta) => Some(meta.clone()),
                Entry::Pending { .. } => None,
            })
            .collect()
    }

    pub fn composition(&self) -> Option<&CompositionMeta> {
        self.selected.as_ref()
    }

    pub fn audio_clips(&self) -> Vec<AudioClip> {
        lock(&self.shared).audio.iter().map(|mixed| mixed.clip.clone()).collect()
    }

    pub fn mix_clips(&self) -> Vec<MixClip> {
        lock(&self.shared).audio.clone()
    }

    pub(crate) fn bake_reports(&self) -> &[crate::review::BakeReport] {
        &self.bake_reports
    }

    pub fn studio(&self) -> StudioInfo {
        lock(&self.shared).studio.clone()
    }

    pub(crate) fn declares_bakes(&self, id: &str) -> bool {
        lock(&self.shared).declares_bakes.contains(id)
    }

    pub fn pending_delays(&self) -> Vec<String> {
        lock(&self.shared).delays.values().cloned().collect()
    }

    pub fn frame_requests(&self) -> u64 {
        self.sink.frame_requests.load(Ordering::Relaxed)
    }

    pub fn viewport(&self) -> Size<Points> {
        self.viewport
    }

    pub fn set_ready_hook(&mut self, hook: impl Fn() -> bool + Send + 'static) {
        self.ready_hook = Some(Box::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn set_bake_cache(&mut self, cache: &std::path::Path) {
        self.bake_cache = cache.to_path_buf();
    }

    pub(crate) fn share_kit_answers(&self, answers: crate::kit::KitAnswers) {
        self.kit.share_answers(answers);
    }

    pub(crate) fn assets(&self) -> AssetResolver {
        AssetResolver::clone(&self.kit.assets)
    }

    pub(crate) fn three_scenes(&self) -> Arc<crate::three::ThreeScenes> {
        self.kit.three.clone()
    }

    pub(crate) fn sksl_shaders(&self) -> Arc<crate::sksl::SkslShaders> {
        self.kit.sksl.clone()
    }

    pub(crate) fn lottie_slots(&self) -> Arc<crate::lottie::LottieSlots> {
        self.kit.lottie.clone()
    }

    pub(crate) fn drew_animated_inline_svg(&self) -> bool {
        self.animated_inline_svg.load(Ordering::Acquire)
    }

    pub(crate) fn caption_pages(&self) -> Vec<CaptionPage> {
        lock(&self.shared).captions.clone()
    }

    pub(crate) fn set_fonts(&self, fonts: Arc<nsh_render::FontRegistry>) {
        let shared = crate::kit::SharedFonts::from_registry(fonts);
        self.kit.three.set_fonts(shared.clone());
        self.kit.lottie.set_fonts(shared.clone());
        let _ = self.kit.fonts.set(shared);
    }

    pub(crate) fn set_shared_fonts(&self, fonts: crate::kit::SharedFonts) {
        self.kit.three.set_fonts(fonts.clone());
        self.kit.lottie.set_fonts(fonts.clone());
        let _ = self.kit.fonts.set(fonts);
    }

    pub fn set_delay_timeout(&mut self, timeout: Duration) {
        self.options.delay_timeout = timeout;
    }

    pub fn set_cancel_check(&mut self, cancelled: impl Fn() -> bool + Send + 'static) {
        self.cancelled = Some(Box::new(cancelled));
    }

    pub fn set_props(&mut self, props: Value) -> Result<(), Error> {
        if self.selected.is_some() {
            return Err(Error::composition("props must be set before the composition is selected"));
        }
        self.given_props = props.as_object().into_iter().flat_map(|props| props.keys().cloned()).collect();
        self.host.send(PROPS_EVENT, props).map_err(Error::engine)?;
        self.settle()?;
        Ok(())
    }

    pub(crate) fn set_audio_pass(&mut self, active: bool) -> Result<(), Error> {
        self.kit.set_audio_pass(active);
        self.host.send(AUDIO_PASS_EVENT, Value::Bool(active)).map_err(Error::engine)?;
        self.settle()?;
        Ok(())
    }

    pub fn resolve_compositions(&mut self, only: Option<&str>) -> Result<(), Error> {
        let pending: Vec<String> = lock(&self.shared)
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Pending { id, .. } if only.is_none_or(|wanted| wanted == id.as_str()) => Some(id.clone()),
                _ => None,
            })
            .collect();
        for id in pending {
            self.host.send(RESOLVE_EVENT, Value::String(id.clone())).map_err(Error::engine)?;
            self.await_resolved(&id)?;
        }
        Ok(())
    }

    fn await_resolved(&mut self, id: &str) -> Result<(), Error> {
        let started = Instant::now();
        loop {
            self.check_cancel()?;
            self.settle()?;
            if self.drain()? {
                continue;
            }
            if !self.is_pending(id) {
                return Ok(());
            }
            if started.elapsed() >= self.options.delay_timeout {
                return Err(Error::Metadata(format!(
                    "calculateMetadata of `{id}` did not resolve within {} ms",
                    self.options.delay_timeout.as_millis()
                )));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn is_pending(&self, id: &str) -> bool {
        lock(&self.shared)
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Pending { id: pending, .. } if pending == id))
    }

    pub(crate) fn peek_meta(&mut self, id: Option<&str>) -> Result<CompositionMeta, Error> {
        if self.steps > 0 || self.selected.is_some() {
            return Err(Error::composition("the composition is already selected"));
        }
        let first = lock(&self.shared).entries.first().map(|entry| entry.id().to_owned());
        self.resolve_compositions(id.or(first.as_deref()))?;
        let compositions = self.compositions();
        match id {
            Some(id) => compositions.iter().find(|c| c.id == id).cloned().ok_or_else(|| {
                let known: Vec<&str> = compositions.iter().map(|c| c.id.as_str()).collect();
                Error::composition(format!(
                    "no composition `{id}` (registered: {})",
                    if known.is_empty() { "none".to_owned() } else { known.join(", ") }
                ))
            }),
            None => compositions
                .first()
                .cloned()
                .ok_or_else(|| Error::composition("the bundle registered no <Composition>")),
        }
    }

    pub fn select(&mut self, id: Option<&str>) -> Result<CompositionMeta, Error> {
        let meta = self.peek_meta(id)?;
        self.warn_of_misspelled_props(&meta);
        if meta.size() != self.viewport {
            self.control.resize(meta.size());
            self.viewport = meta.size();
        }
        if lock(&self.shared).declares_bakes.contains(&meta.id) {
            self.bake(&meta)?;
        }
        self.host.send(SELECT_EVENT, Value::String(meta.id.clone())).map_err(Error::engine)?;
        self.selected = Some(meta.clone());
        self.frame_now = 0.0;
        self.next_frame = 0;
        self.sub_offset = 0.0;
        self.settle_ready()?;
        self.tick(0.0)?;
        Ok(meta)
    }

    fn warn_of_misspelled_props(&self, meta: &CompositionMeta) {
        let Some(fields) = meta.schema.as_ref().and_then(|schema| schema["fields"].as_object()) else { return };
        let shared = lock(&self.shared);
        let defaults = shared.studio.defaults.get(&meta.id);
        let is_known =
            |name: &str| fields.contains_key(name) || defaults.is_some_and(|props| props.get(name).is_some());
        for name in self.given_props.iter().filter(|name| *name != batch::ID_COLUMN && !is_known(name)) {
            let not_given = fields.keys().filter(|field| !self.given_props.contains(*field));
            if let Some(near) = suggest::nearest(name, not_given.map(String::as_str)) {
                log::warn!(
                    target: USER_LOG_TARGET,
                    "the prop `{name}` is not in the schema of `{}`; nearest: {near}",
                    meta.id
                );
            }
        }
    }

    fn bake(&mut self, meta: &CompositionMeta) -> Result<(), Error> {
        self.host.send(BAKE_SPEC, Value::String(meta.id.clone())).map_err(Error::engine)?;
        self.settle()?;
        self.drain()?;
        let reply = lock(&self.shared).bake_reply.take();
        let reply = reply.ok_or_else(|| Error::composition(format!("`{}` did not declare its bakes", meta.id)))?;
        if let Some(error) = reply.get("error").and_then(Value::as_str) {
            return Err(Error::invalid(error.to_owned()));
        }
        let cancelled = || self.cancelled.as_ref().is_some_and(|cancelled| cancelled());
        let request =
            crate::bake::Composition { specs: &reply["specs"], fps: meta.fps, frames: meta.duration_in_frames };
        let (baked, reports) = crate::bake::declared(&request, &self.kit.assets, &self.bake_cache, &cancelled)?;
        self.bake_reports = reports;
        self.host.send(BAKES_EVENT, baked).map_err(Error::engine)?;
        self.settle()?;
        Ok(())
    }

    pub(crate) fn between_frames(&self) -> bool {
        self.frame_now.fract() != 0.0
    }

    pub(crate) fn seek_to(&mut self, frame: u32) {
        self.next_frame = frame;
        self.sub_offset = 0.0;
    }

    pub fn step(&mut self, frame: u32) -> Result<FrameOutput, Error> {
        self.step_at(frame, 0.0)
    }

    pub fn step_at(&mut self, frame: u32, offset: f64) -> Result<FrameOutput, Error> {
        if self.selected.is_none() {
            self.select(None)?;
        }
        if !(0.0..1.0).contains(&offset) {
            return Err(Error::invalid(format!("a sub-frame offset must be at least 0 and below 1, got {offset}")));
        }
        if offset == 0.0 {
            if frame != self.next_frame {
                return Err(Error::FrameOrder { expected: self.next_frame, got: frame });
            }
        } else if self.next_frame == 0 || frame.saturating_add(1) != self.next_frame || offset <= self.sub_offset {
            return Err(Error::invalid(format!(
                "sub-frame {offset} of frame {frame} must follow the frame's own step, in increasing offset"
            )));
        }
        let fps = self.selected.as_ref().expect("selected").fps;
        let position = f64::from(frame) + offset;
        let time = position / fps;
        self.frame_now = position;
        if position > 0.0 {
            self.advance_to(position)?;
        }
        let event = if offset == 0.0 { json!(frame) } else { json!(position) };
        self.host.send(FRAME_EVENT, event).map_err(Error::engine)?;
        self.due_known = false;
        self.control.frame();
        self.sink.frame_wanted.store(false, Ordering::Relaxed);
        self.settle_ready()?;
        self.tick(time)?;
        self.typeset_afresh()?;
        let batches = std::mem::take(&mut self.pending);
        self.sub_offset = offset;
        if offset == 0.0 {
            self.next_frame = frame + 1;
        }
        self.steps += 1;
        Ok(FrameOutput { frame, time, batches })
    }

    pub(crate) fn step_audio_frame(&mut self, frame: u32, advance_clock: bool) -> Result<(), Error> {
        if self.selected.is_none() {
            self.select(None)?;
        }
        if frame != self.next_frame {
            return Err(Error::FrameOrder { expected: self.next_frame, got: frame });
        }
        let fps = self.selected.as_ref().expect("selected").fps;
        let position = f64::from(frame);
        let time = position / fps;
        self.frame_now = position;
        if advance_clock && position > 0.0 {
            self.advance_to(position)?;
        }
        self.host.send(FRAME_EVENT, json!(frame)).map_err(Error::engine)?;
        self.sink.frame_wanted.store(false, Ordering::Relaxed);
        self.settle_ready()?;
        self.tick(time)?;
        self.pending.clear();
        self.sub_offset = 0.0;
        self.next_frame = frame + 1;
        self.steps += 1;
        Ok(())
    }

    pub fn sweep_audio_frames(&mut self, start: u32, end: u32) -> Result<(), Error> {
        if self.selected.is_none() {
            self.select(None)?;
        }
        self.host.send(AUDIO_SWEEP_EVENT, json!([start, end])).map_err(Error::engine)?;
        self.sink.frame_wanted.store(false, Ordering::Relaxed);
        self.settle_ready()?;
        self.pending.clear();
        self.next_frame = end;
        self.steps = end;
        Ok(())
    }

    pub fn report_shader_ready(&self, id: u32, source_revision: u64) {
        self.events_queued.store(true, Ordering::Release);
        self.control.shader_first_frame(id, source_revision);
    }

    pub fn report_gpu_event(&self, id: u32, name: Arc<str>, data: JsonValue) {
        self.events_queued.store(true, Ordering::Release);
        self.control.dispatch_event(id, EventKind::NativeEvent, EventPayload::Native { name, data });
    }

    pub fn report_finished(&mut self, finished: Vec<Finished>) -> Result<(), Error> {
        if finished.is_empty() {
            return Ok(());
        }
        self.due_known = false;
        self.control.animations_finished(finished);
        self.settle_ready()
    }

    pub fn report_scroll(&mut self, id: u32, offset: Point<Points>, applied: u32) {
        self.events_queued.store(true, Ordering::Release);
        self.control.scroll(id, offset, applied);
    }

    pub fn settle_batches(&mut self) -> Result<Vec<MountBatch>, Error> {
        self.settle_ready()?;
        self.typeset_afresh()?;
        Ok(std::mem::take(&mut self.pending))
    }

    pub fn take_pending(&mut self) -> Vec<MountBatch> {
        std::mem::take(&mut self.pending)
    }

    pub fn restore_pending(&mut self, mut batches: Vec<MountBatch>) {
        batches.append(&mut self.pending);
        self.pending = batches;
    }

    // why: nsh-core keeps a text's lines while its box rounds to the same pixels, so they would depend on the frames before.
    fn typeset_afresh(&mut self) -> Result<(), Error> {
        if self.kit.is_audio_pass() || self.live_texts.is_empty() {
            return Ok(());
        }
        for _ in 0..MAX_TYPESET_ROUNDS {
            let before = self.work_counts()?;
            if before.layouts == self.typeset_layouts {
                return Ok(());
            }
            let sent = self.pending.len();
            self.control.fonts_changed();
            self.settle_ready()?;
            let after = self.work_counts()?;
            self.typeset_layouts = after.layouts;
            if after.ops == before.ops {
                replace_sent_texts(&mut self.pending, sent);
                return Ok(());
            }
        }
        Ok(())
    }

    fn work_counts(&mut self) -> Result<nsh_core::WorkCounts, Error> {
        #[cfg(test)]
        {
            self.work_counts_calls += 1;
        }
        let counts = Arc::new(Mutex::new(None));
        let answer = Arc::clone(&counts);
        self.control.work_counts(move |work| *lock(&answer) = Some(work));
        self.engine.pump();
        lock(&counts).take().ok_or_else(|| Error::engine("the engine stopped before it could count its work"))
    }

    #[cfg(test)]
    pub(crate) fn work_counts_calls(&self) -> u64 {
        self.work_counts_calls
    }

    fn advance_to(&mut self, position: f64) -> Result<(), Error> {
        let meta = self.selected.as_ref().expect("selected");
        let target = self.epoch + frame_duration(position, meta.fps);
        if self.due_known
            && !self.events_queued.load(Ordering::Acquire)
            && self.next_due.is_none_or(|due| due > target)
            && self.clock.next_alarm().is_none_or(|alarm| alarm > target)
        {
            self.clock.advance_to(target);
            return Ok(());
        }
        let by = target.saturating_duration_since(self.clock.now());
        self.advance_clock(by)
    }

    fn advance_clock(&mut self, by: Duration) -> Result<(), Error> {
        self.due_known = false;
        self.settling.reset();
        let state = Arc::clone(&self.settling);
        self.control.advance_clock(by, move || state.advanced.store(true, Ordering::SeqCst));
        self.engine.pump();
        if !self.settling.advanced.load(Ordering::SeqCst) {
            return Err(Error::engine("the engine stopped before it could move the clock"));
        }
        Ok(())
    }

    fn settle(&mut self) -> Result<Option<Instant>, Error> {
        let deadline = Instant::now() + self.options.delay_timeout.max(Duration::from_secs(1));
        loop {
            self.check_cancel()?;
            self.report_errors()?;
            self.events_queued.store(false, Ordering::Release);
            self.settling.reset();
            self.due_known = false;
            let state = Arc::clone(&self.settling);
            self.control.flush_until_due(move |is_idle, next, _reading| {
                state.answered.store(true, Ordering::SeqCst);
                *lock(&state.due) = next;
                state.idle.store(is_idle, Ordering::SeqCst);
            });
            // why: nsh-engine's pump returns the next deadline only on the system clock; a manual clock's comes from flush_until_due.
            self.engine.pump();
            if !self.settling.answered.load(Ordering::SeqCst) {
                return Err(Error::engine("the engine stopped before it could flush"));
            }
            if self.settling.idle.load(Ordering::SeqCst) {
                self.report_errors()?;
                let due = *lock(&self.settling.due);
                self.next_due = due;
                self.due_known = true;
                return Ok(due);
            }
            if Instant::now() >= deadline {
                return Err(Error::engine("the engine did not go idle"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn settle_ready(&mut self) -> Result<(), Error> {
        let started = Instant::now();
        loop {
            self.check_cancel()?;
            let due = self.settle()?;
            if self.drain()? {
                continue;
            }
            let busy = self.has_delays.load(Ordering::Acquire);
            let hook_ready = self.ready_hook.as_ref().is_none_or(|hook| hook());
            if !busy && hook_ready {
                return Ok(());
            }
            let elapsed = started.elapsed();
            if elapsed >= self.options.delay_timeout {
                let labels = self.pending_delays();
                return Err(Error::DelayRenderTimeout { labels, waited: elapsed });
            }
            if busy && self.sink.frame_wanted.swap(false, Ordering::Relaxed) {
                self.due_known = false;
                self.control.frame();
                continue;
            }
            if busy {
                let now = self.clock.now();
                let next = due.filter(|at| *at > now).map_or(Duration::from_millis(1), |at| at.duration_since(now));
                let left = self.options.delay_timeout.saturating_sub(elapsed).max(Duration::from_millis(1));
                self.advance_clock(next.min(left))?;
                self.reanchor();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn reanchor(&mut self) {
        let Some(meta) = &self.selected else {
            return;
        };
        let now = self.clock.now();
        self.epoch = now.checked_sub(frame_duration(self.frame_now, meta.fps)).unwrap_or(now);
    }

    fn check_cancel(&self) -> Result<(), Error> {
        match &self.cancelled {
            Some(cancelled) if cancelled() => Err(Error::Cancelled),
            _ => Ok(()),
        }
    }

    fn drain(&mut self) -> Result<bool, Error> {
        let mut canvas_renders = Vec::new();
        if self.sink.has_batches.swap(false, Ordering::AcqRel) {
            let mut batches = std::mem::take(&mut *lock(&self.sink.batches));
            for batch in &batches {
                for item in &batch.items {
                    if self.options.track_animations {
                        self.animator.apply(item);
                    }
                    match item {
                        MountItem::Create { id, kind: ViewKind::Text | ViewKind::Input }
                        | MountItem::Text { id, .. } => {
                            self.live_texts.insert(*id);
                        }
                        MountItem::Delete { id } => {
                            self.live_texts.remove(id);
                        }
                        MountItem::Command {
                            id: ROOT_ID,
                            command: Command::RenderCanvas { id, drawing, width, height, scale, format },
                        } => {
                            canvas_renders.push((*id, Arc::clone(drawing), *width, *height, *scale, *format));
                        }
                        _ => {}
                    }
                }
            }
            self.pending.append(&mut batches);
        }
        let replied = !canvas_renders.is_empty();
        for (id, drawing, width, height, scale, format) in canvas_renders {
            let result = self.render_offscreen_canvas(&drawing, width, height, scale, format);
            self.control.dispatch_event(ROOT_ID, EventKind::CanvasImage, EventPayload::CanvasImage { id, result });
        }
        self.report_errors()?;
        Ok(replied)
    }

    fn render_offscreen_canvas(
        &self,
        drawing: &nsh_core::canvas::Drawing,
        width: u32,
        height: u32,
        scale: f32,
        format: ImageFormat,
    ) -> Result<Vec<u8>, RenderFailure> {
        const MAX_SIDE: u32 = 16_384;
        const MAX_PIXELS: u64 = 64 * 1024 * 1024;
        if width > MAX_SIDE || height > MAX_SIDE || (width as u64) * (height as u64) > MAX_PIXELS {
            return Err(RenderFailure::TooLarge(format!(
                "a {width}x{height} pixel image is over the limit ({MAX_SIDE} pixels a side, {MAX_PIXELS} pixels)"
            )));
        }
        let fonts = self.kit.fonts().cloned().unwrap_or_else(|| Arc::new(nsh_render::FontRegistry::new(false)));
        let assets = self.kit.assets.clone();
        let resolve_image = move |uri: &str| {
            if uri.starts_with("data:") {
                return nsh_render::decode_data_uri(uri).ok();
            }
            let path = assets.source_path(uri)?;
            assets.note(&path);
            std::fs::read(&path).ok()
        };
        match format {
            ImageFormat::Png => {
                nsh_render::render_canvas_png(drawing, &[], width, height, scale, false, fonts, resolve_image)
                    .map_err(RenderFailure::Failed)
            }
            _ => Err(RenderFailure::Failed(format!("unsupported offscreen canvas format: {}", format.mime()))),
        }
    }

    fn symbolicate(&self, message: &str) -> String {
        match &self.source_map {
            Some(map) => map.symbolicate(message),
            None => message.to_owned(),
        }
    }

    fn report_errors(&self) -> Result<(), Error> {
        if self.sink.has_errors.load(Ordering::Acquire)
            && let Some(message) = lock(&self.sink.errors).first()
        {
            crate::app_log::uncaught_reported(message);
            let message = self.symbolicate(message);
            return Err(Error::engine(format!("the app failed: {message}")));
        }
        if self.has_shared_error.load(Ordering::Acquire) {
            let shared = lock(&self.shared);
            if let Some(message) = shared.metadata_failure.as_ref() {
                return Err(Error::Metadata(self.symbolicate(message)));
            }
            if let Some(message) = shared.errors.first() {
                return Err(Error::composition(self.symbolicate(message)));
            }
        }
        Ok(())
    }

    fn tick(&mut self, time: f64) -> Result<(), Error> {
        if !self.options.track_animations {
            return Ok(());
        }
        self.animator.tick(time);
        for _ in 0..MAX_FINISH_ROUNDS {
            if self.animator.finished.is_empty() {
                return Ok(());
            }
            let finished = std::mem::take(&mut self.animator.finished);
            self.control.animations_finished(finished);
            self.settle_ready()?;
            self.animator.tick(time);
        }
        Err(Error::engine(format!(
            "animation finishes kept starting animations that finish at once, {MAX_FINISH_ROUNDS} rounds"
        )))
    }
}

const MAX_FINISH_ROUNDS: usize = 64;
const MAX_TYPESET_ROUNDS: usize = 8;

fn frame_duration(position: f64, fps: f64) -> Duration {
    Duration::from_nanos(((position / fps) * 1_000_000_000.0).round() as u64)
}

fn register_handlers(
    host: &HostChannel,
    shared: &Arc<Mutex<Shared>>,
    has_shared_error: &Arc<AtomicBool>,
    has_delays: &Arc<AtomicBool>,
    animated_inline_svg: &Arc<AtomicBool>,
) {
    let state = shared.clone();
    let err = has_shared_error.clone();
    host.handle(COMPOSITION_POST, move |call| {
        let mut shared = lock(&state);
        if call.data().get("bakes").and_then(Value::as_bool) == Some(true)
            && let Some(id) = call.data().get("id").and_then(Value::as_str)
        {
            shared.declares_bakes.insert(id.to_owned());
        }
        match parse_post(call.data()) {
            Ok(post) => apply_post(&mut shared, post),
            Err(message) => shared.errors.push(message),
        }
        if shared.metadata_failure.is_some() || !shared.errors.is_empty() {
            err.store(true, Ordering::Release);
        }
    });
    let state = shared.clone();
    host.handle(BAKE_SPEC, move |call| lock(&state).bake_reply = Some(call.data().clone()));
    let state = shared.clone();
    let err = has_shared_error.clone();
    host.handle(AUDIO_POST, move |call| {
        match parse_audio(call.data())
            .and_then(|(clip, key)| parse_clip_mix(call.data()).map(|mix| (MixClip { clip, mix }, key)))
        {
            Ok((mixed, key)) => {
                let mut state = lock(&state);
                let key = format!("{key}|{:?}", mixed.mix);
                if !state.audio.iter().any(|known| format!("{}|{:?}", audio_key(&known.clip), known.mix) == key) {
                    state.audio.push(mixed);
                }
            }
            Err(message) => {
                lock(&state).errors.push(message);
                err.store(true, Ordering::Release);
            }
        }
    });
    let state = shared.clone();
    let err = has_shared_error.clone();
    host.handle(STUDIO_POST, move |call| match parse_studio(call.data()) {
        Ok(StudioPost::Defaults { id, defaults }) => {
            lock(&state).studio.defaults.insert(id, defaults);
        }
        Ok(StudioPost::Track(track)) => {
            let mut shared = lock(&state);
            if !shared.studio.tracks.contains(&track) {
                shared.studio.tracks.push(track);
            }
        }
        Err(message) => {
            lock(&state).errors.push(message);
            err.store(true, Ordering::Release);
        }
    });
    let state = shared.clone();
    let svg_flag = animated_inline_svg.clone();
    host.handle(ANIMATED_SVG_POST, move |_| {
        lock(&state).animated_inline_svg = true;
        svg_flag.store(true, Ordering::Release);
    });
    let state = shared.clone();
    host.handle(CAPTIONS_POST, move |call| {
        let mut state = lock(&state);
        for page in parse_pages(call.data()) {
            if !state.captions.contains(&page) {
                state.captions.push(page);
            }
        }
    });
    let state = shared.clone();
    let err = has_shared_error.clone();
    let delays = has_delays.clone();
    host.handle(DELAY_POST, move |call| {
        let data = call.data();
        let Some(id) = data.get("id").and_then(Value::as_u64) else {
            lock(&state).errors.push("delayRender posted no handle id".to_owned());
            err.store(true, Ordering::Release);
            return;
        };
        let label = data.get("label").and_then(Value::as_str).unwrap_or("delayRender").to_owned();
        lock(&state).delays.insert(id, label);
        delays.store(true, Ordering::Release);
    });
    let state = shared.clone();
    let err = has_shared_error.clone();
    host.handle(CANCEL_POST, move |call| {
        let message = call.data().get("message").and_then(Value::as_str).unwrap_or("cancelRender").to_owned();
        lock(&state).errors.push(message);
        err.store(true, Ordering::Release);
    });
    let state = shared.clone();
    let delays = has_delays.clone();
    host.handle(CONTINUE_POST, move |call| {
        if let Some(id) = call.data().get("id").and_then(Value::as_u64) {
            let mut shared = lock(&state);
            shared.delays.remove(&id);
            delays.store(!shared.delays.is_empty(), Ordering::Release);
        }
    });
}

fn parse_composition(data: &Value) -> Result<CompositionMeta, String> {
    let id = data
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "a <Composition> registered no id".to_owned())?
        .to_owned();
    let background = match data.get("background") {
        None | Some(Value::Null) => Color::BLACK,
        Some(Value::String(text)) => {
            Color::parse(text).ok_or_else(|| format!("a composition's background {text:?} is not a CSS color"))?
        }
        Some(other) => return Err(format!("a composition's background must be a color string, got {other}")),
    };
    let motion_blur = match data.get("motionBlur") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let samples = value
                .get("samples")
                .and_then(Value::as_f64)
                .ok_or_else(|| "a composition's motionBlur needs a numeric `samples`".to_owned())?;
            let shutter = value.get("shutterAngle").and_then(Value::as_f64).unwrap_or(180.0);
            Some(check_motion_blur(samples, shutter).map_err(|message| format!("a composition's {message}"))?)
        }
    };
    Ok(CompositionMeta {
        id,
        width: positive_u32(data, "width")?,
        height: positive_u32(data, "height")?,
        fps: positive_f64(data, "fps")?,
        duration_in_frames: positive_u32(data, "durationInFrames")?,
        seed: match data.get("seed") {
            None | Some(Value::Null) => None,
            Some(seed) => {
                Some(seed.as_u64().ok_or_else(|| "a composition's seed must be a non-negative integer".to_owned())?)
            }
        },
        background,
        motion_blur,
        loudness: parse_loudness(data)?,
        schema: match data.get("schema") {
            None | Some(Value::Null) => None,
            Some(schema) => Some(schema.clone()),
        },
    })
}

enum StudioPost {
    Defaults { id: String, defaults: Value },
    Track(TrackMeta),
}

fn parse_studio(data: &Value) -> Result<StudioPost, String> {
    match data.get("kind").and_then(Value::as_str) {
        Some("composition") => {
            let id = data.get("id").and_then(Value::as_str).ok_or("a studio composition post names no id")?;
            let defaults = data.get("defaults").cloned().unwrap_or_else(|| json!({}));
            Ok(StudioPost::Defaults { id: id.to_owned(), defaults })
        }
        Some(kind @ ("sequence" | "video")) => {
            let from = data
                .get("from")
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("a studio {kind} post has no start frame"))?;
            let depth = data.get("depth").and_then(Value::as_u64).and_then(|depth| u32::try_from(depth).ok());
            Ok(StudioPost::Track(TrackMeta {
                kind: kind.to_owned(),
                name: data.get("name").and_then(Value::as_str).map(str::to_owned),
                from,
                end: data.get("end").and_then(Value::as_f64),
                depth: depth.unwrap_or(0),
                sound: data.get("sound").and_then(Value::as_bool).unwrap_or(false),
            }))
        }
        other => Err(format!("a studio post has the unknown kind {other:?}")),
    }
}

fn parse_post(data: &Value) -> Result<Post, String> {
    let token = || {
        data.get("token").and_then(Value::as_u64).ok_or_else(|| "a <Composition> posted no metadata token".to_owned())
    };
    let id = || {
        data.get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| "a <Composition> registered no id".to_owned())
    };
    match data.get("state").and_then(Value::as_str) {
        None => parse_composition(data).map(Post::Static),
        Some("pending") => Ok(Post::Pending { id: id()?, token: token()? }),
        Some("resolved") => Ok(Post::Resolved { meta: parse_composition(data)?, token: token()? }),
        Some("failed") => Ok(Post::Failed {
            id: id()?,
            token: token()?,
            message: data.get("message").and_then(Value::as_str).unwrap_or("calculateMetadata failed").to_owned(),
        }),
        Some(state) => Err(format!("a <Composition> posted the unknown state {state:?}")),
    }
}

fn parse_loudness(data: &Value) -> Result<Option<f64>, String> {
    let audio = match data.get("audio") {
        None | Some(Value::Null) => return Ok(None),
        Some(audio @ Value::Object(_)) => audio,
        Some(other) => return Err(format!("a composition's audio must be an object, got {other}")),
    };
    match audio.get("loudness") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|lufs| (-70.0..=-5.0).contains(lufs))
            .map(Some)
            .ok_or_else(|| format!("a composition's audio.loudness must be from -70 to -5 LUFS, got {value}")),
    }
}

fn parse_audio(data: &Value) -> Result<(AudioClip, String), String> {
    let src = data
        .get("src")
        .and_then(Value::as_str)
        .filter(|src| !src.is_empty())
        .ok_or_else(|| "an <Audio> has no src".to_owned())?
        .to_owned();
    let number = |key: &str| data.get(key).and_then(Value::as_f64);
    let clip = AudioClip {
        src,
        start_s: number("start").unwrap_or(0.0),
        end_s: number("end"),
        trim_start_s: number("trimStart").unwrap_or(0.0),
        trim_end_s: number("trimEnd"),
        volume: number("volume").unwrap_or(1.0),
        envelope: parse_envelope(data.get("envelope"))?,
        looped: data.get("loop").and_then(Value::as_bool).unwrap_or(false),
        from_video: data.get("video").and_then(Value::as_bool).unwrap_or(false),
        pan: number("pan").unwrap_or(0.0),
        playback_rate: number("playbackRate").unwrap_or(1.0),
        pitch_semitones: number("pitch").unwrap_or(0.0),
        lowpass_hz: number("lowpass"),
        highpass_hz: number("highpass"),
        effects: parse_effects(data.get("effects"))?,
    };
    if !clip.start_s.is_finite() || clip.start_s < 0.0 {
        return Err(format!("an <Audio> starts at {} s: the start must be finite and not negative", clip.start_s));
    }
    if let Some(end) = clip.end_s
        && (!end.is_finite() || end < clip.start_s)
    {
        return Err(format!("an <Audio> ends at {end} s, before its start at {} s", clip.start_s));
    }
    if !clip.trim_start_s.is_finite() || clip.trim_start_s < 0.0 {
        return Err(format!(
            "an <Audio> trims from {} s: trimStart must be finite and not negative",
            clip.trim_start_s
        ));
    }
    if let Some(end) = clip.trim_end_s
        && (!end.is_finite() || end <= clip.trim_start_s)
    {
        return Err(format!("an <Audio> trims to {end} s: trimEnd must be after trimStart at {} s", clip.trim_start_s));
    }
    if !clip.volume.is_finite() || !(0.0..=4.0).contains(&clip.volume) {
        return Err(format!("an <Audio> has volume {}: volume must be finite and between 0 and 4", clip.volume));
    }
    if !(-1.0..=1.0).contains(&clip.pan) {
        return Err(format!("an <Audio> has pan {}: pan must be between -1 and 1", clip.pan));
    }
    if !(MIN_PLAYBACK_RATE..=MAX_PLAYBACK_RATE).contains(&clip.playback_rate) {
        return Err(format!(
            "an <Audio> has playbackRate {}: playbackRate must be from {MIN_PLAYBACK_RATE} to {MAX_PLAYBACK_RATE}",
            clip.playback_rate
        ));
    }
    if !(-12.0..=12.0).contains(&clip.pitch_semitones) {
        return Err(format!(
            "an <Audio> has pitch {}: pitch must be between -12 and 12 semitones",
            clip.pitch_semitones
        ));
    }
    for (name, cutoff) in [("lowpass", clip.lowpass_hz), ("highpass", clip.highpass_hz)] {
        if let Some(hz) = cutoff
            && !(hz > 0.0 && hz < 24_000.0)
        {
            return Err(format!("an <Audio> has {name} {hz}: {name} must be above 0 and below 24000 Hz"));
        }
    }
    let key = audio_key(&clip);
    Ok((clip, key))
}

fn parse_clip_mix(data: &Value) -> Result<ClipMix, String> {
    let defaults = ClipMix::default();
    let flag = |key: &str, default: bool| match data.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| format!("an <Audio> {key} must be true or false, got {value}")),
    };
    let loop_curve = match data.get("loopVolumeCurveBehavior") {
        None | Some(Value::Null) => defaults.loop_curve,
        Some(value) => match value.as_str() {
            Some("extend") => LoopCurve::Extend,
            Some("repeat") => LoopCurve::Repeat,
            _ => {
                return Err(format!(
                    "an <Audio> loopVolumeCurveBehavior must be \"repeat\" or \"extend\", got {value}"
                ));
            }
        },
    };
    let stream_index = match data.get("audioStreamIndex") {
        None | Some(Value::Null) => defaults.stream_index,
        Some(value) => {
            value.as_u64().filter(|index| *index <= MAX_STREAM_INDEX).map(|index| index as usize).ok_or_else(|| {
                format!("an <Audio> audioStreamIndex must be a whole number from 0 to {MAX_STREAM_INDEX}, got {value}")
            })?
        }
    };
    Ok(ClipMix {
        preserve_pitch: flag("preservePitch", defaults.preserve_pitch)?,
        loop_curve,
        stream_index,
        voice: flag("voice", defaults.voice)?,
        duck: parse_duck(data.get("duck"))?,
    })
}

const MAX_STREAM_INDEX: u64 = 64;

fn parse_duck(value: Option<&Value>) -> Result<Option<Duck>, String> {
    let fields = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(fields)) => fields,
        Some(other) => return Err(format!("an <Audio> duck must be an object, got {other}")),
    };
    let defaults = Duck::default();
    let field = |key: &str, default: f64, range: std::ops::RangeInclusive<f64>| match fields.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value.as_f64().filter(|number| range.contains(number)).ok_or_else(|| {
            format!("an <Audio> duckUnderVoice {key} must be from {} to {}, got {value}", range.start(), range.end())
        }),
    };
    Ok(Some(Duck {
        depth_db: field("depthDb", defaults.depth_db, -60.0..=0.0)?,
        attack_s: field("attack", defaults.attack_s, 0.0..=60.0)?,
        hold_s: field("hold", defaults.hold_s, 0.0..=60.0)?,
        release_s: field("release", defaults.release_s, 0.0..=60.0)?,
        merge_gap_s: field("mergeGap", defaults.merge_gap_s, 0.0..=60.0)?,
    }))
}

fn parse_envelope(value: Option<&Value>) -> Result<Vec<(f64, f64)>, String> {
    let points = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(points)) => points,
        Some(other) => return Err(format!("an <Audio> envelope must be a list of [seconds, gain] pairs, got {other}")),
    };
    if points.len() > MAX_ENVELOPE_POINTS {
        return Err(format!(
            "an <Audio> envelope has {} points: at most {MAX_ENVELOPE_POINTS} are allowed",
            points.len()
        ));
    }
    let mut envelope: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for point in points {
        let pair = match point.as_array().map(Vec::as_slice) {
            Some([time, gain]) => time.as_f64().zip(gain.as_f64()),
            _ => None,
        };
        let (time, gain) =
            pair.ok_or_else(|| format!("an <Audio> envelope point is {point}: each point is [seconds, gain]"))?;
        envelope.push((time, gain));
    }
    if envelope.first().is_some_and(|&(time, _)| time != 0.0) {
        return Err(format!("an <Audio> envelope must start at time 0, got {} s", envelope[0].0));
    }
    for pair in envelope.windows(2) {
        if pair[1].0 <= pair[0].0 {
            return Err(format!(
                "an <Audio> envelope times must increase: {} s comes after {} s",
                pair[1].0, pair[0].0
            ));
        }
    }
    if let Some(&(_, gain)) = envelope.iter().find(|(_, gain)| !(0.0..=4.0).contains(gain)) {
        return Err(format!("an <Audio> envelope has gain {gain}: gains must be between 0 and 4"));
    }
    Ok(envelope)
}

fn audio_key(clip: &AudioClip) -> String {
    format!(
        "{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        clip.src,
        clip.start_s,
        clip.end_s,
        clip.trim_start_s,
        clip.trim_end_s,
        clip.volume,
        clip.envelope,
        clip.looped,
        clip.from_video,
        clip.pan,
        clip.playback_rate,
        clip.pitch_semitones,
        clip.lowpass_hz,
        clip.highpass_hz,
        clip.effects
    )
}

const MAX_EQ_BANDS: usize = 8;

fn parse_effects(value: Option<&Value>) -> Result<Option<Effects>, String> {
    let Some(data) = value.filter(|value| !value.is_null()) else { return Ok(None) };
    let number = |fields: &Value, name: &str, key: &str, from: f64, to: f64| {
        fields
            .get(key)
            .and_then(Value::as_f64)
            .filter(|number| (from..=to).contains(number))
            .ok_or_else(|| format!("an <Audio> {name}.{key} must be from {from} to {to}"))
    };
    let section = |key: &str| data.get(key).filter(|value| !value.is_null());
    let bands = data.get("eq").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    if bands.len() > MAX_EQ_BANDS {
        return Err(format!("an <Audio> eq has {} bands: at most {MAX_EQ_BANDS} are allowed", bands.len()));
    }
    let eq = bands.iter().map(|band| {
        let kind = match band.get("type").and_then(Value::as_str) {
            Some("bell") => EqKind::Bell,
            Some("lowShelf") => EqKind::LowShelf,
            Some("highShelf") => EqKind::HighShelf,
            _ => return Err("an <Audio> eq type must be bell, lowShelf or highShelf".to_owned()),
        };
        Ok(EqBand {
            kind,
            hz: number(band, "eq", "hz", 20.0, 20_000.0)?,
            gain_db: number(band, "eq", "gainDb", -24.0, 24.0)?,
            q: number(band, "eq", "q", 0.1, 10.0)?,
        })
    });
    let compress = section("compress").map(|fields| {
        Ok::<_, String>(Compress {
            threshold_db: number(fields, "compress", "thresholdDb", -60.0, 0.0)?,
            ratio: number(fields, "compress", "ratio", 1.0, 20.0)?,
            attack_ms: number(fields, "compress", "attackMs", 0.0, 1000.0)?,
            release_ms: number(fields, "compress", "releaseMs", 1.0, 5000.0)?,
            makeup_db: number(fields, "compress", "makeupDb", 0.0, 24.0)?,
        })
    });
    let reverb = section("reverb").map(|fields| {
        Ok::<_, String>(Reverb {
            room: number(fields, "reverb", "room", 0.0, 1.0)?,
            damp: number(fields, "reverb", "damp", 0.0, 1.0)?,
            mix: number(fields, "reverb", "mix", 0.0, 1.0)?,
        })
    });
    Ok(Some(Effects {
        eq: eq.collect::<Result<_, _>>()?,
        compress: compress.transpose()?,
        reverb: reverb.transpose()?,
    }))
}

const MAX_ENVELOPE_POINTS: usize = 64;

fn positive_u32(data: &Value, key: &str) -> Result<u32, String> {
    let value =
        data.get(key).and_then(Value::as_f64).ok_or_else(|| format!("a <Composition> needs a numeric `{key}`"))?;
    if !value.is_finite() || value <= 0.0 || value > f64::from(u32::MAX) {
        return Err(format!("a <Composition> needs a positive `{key}`, got {value}"));
    }
    let rounded = value.round();
    if rounded < 1.0 {
        return Err(format!("a <Composition>'s `{key}` rounds to 0, the smallest is 1: got {value}"));
    }
    Ok(rounded as u32)
}

fn positive_f64(data: &Value, key: &str) -> Result<f64, String> {
    let value =
        data.get(key).and_then(Value::as_f64).ok_or_else(|| format!("a <Composition> needs a numeric `{key}`"))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("a <Composition> needs a positive `{key}`, got {value}"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn composition(width: Value, height: Value, duration: Value) -> Value {
        json!({
            "id": "main",
            "width": width,
            "height": height,
            "fps": 30,
            "durationInFrames": duration,
            "seed": null,
        })
    }

    #[test]
    fn a_composition_size_rounds_up_and_never_becomes_zero() {
        let mut data = composition(json!(640.6), json!(360), json!(60));
        let meta = parse_composition(&data).expect("a fractional size rounds");
        assert_eq!((meta.width, meta.height, meta.duration_in_frames), (641, 360, 60));

        for (key, value) in [("width", 0.4), ("height", 0.4), ("durationInFrames", 0.4)] {
            data = composition(json!(640), json!(360), json!(60));
            data[key] = json!(value);
            let error = parse_composition(&data).expect_err("a size that rounds to 0 is rejected");
            assert!(error.contains(key), "{key}: {error}");
        }
    }

    #[test]
    fn a_reset_settle_state_forgets_the_last_flush_answer() {
        let state = super::SettleState::default();
        state.idle.store(true, Ordering::SeqCst);
        state.answered.store(true, Ordering::SeqCst);
        state.advanced.store(true, Ordering::SeqCst);
        *super::lock(&state.due) = Some(Instant::now());
        state.reset();
        assert!(!state.idle.load(Ordering::SeqCst) && !state.answered.load(Ordering::SeqCst));
        assert!(!state.advanced.load(Ordering::SeqCst));
        assert!(super::lock(&state.due).is_none());
    }

    #[test]
    fn a_composition_needs_a_positive_finite_fps() {
        for fps in [json!(0), json!(-30), json!(f64::NAN), json!(f64::INFINITY), json!("30")] {
            let mut data = composition(json!(640), json!(360), json!(60));
            data["fps"] = fps;
            assert!(parse_composition(&data).is_err());
        }
    }

    #[test]
    fn audio_rejects_trims_and_volumes_it_cannot_play() {
        let audio = |patch: Value| -> Result<AudioClip, String> {
            let mut data = json!({
                "src": "clip.wav",
                "start": 0.5,
                "end": 4.0,
                "trimStart": 1.0,
                "trimEnd": 3.0,
                "volume": 0.5,
            });
            for (key, value) in patch.as_object().expect("an object") {
                data[key] = value.clone();
            }
            parse_audio(&data).map(|(clip, _)| clip)
        };
        let clip = audio(json!({})).expect("a playable clip");
        assert_eq!(clip.start_s, 0.5);
        assert_eq!(clip.end_s, Some(4.0));
        assert_eq!(clip.trim_start_s, 1.0);
        assert_eq!(clip.trim_end_s, Some(3.0));
        assert_eq!(clip.volume, 0.5);

        // why: JSON has no NaN or infinity, so a JS NaN reaches the channel as null.
        for patch in [
            json!({ "start": -1.0 }),
            json!({ "end": 0.25 }),
            json!({ "trimStart": -1.0 }),
            json!({ "trimEnd": 0.5 }),
            json!({ "volume": 4.5 }),
            json!({ "volume": -0.5 }),
            json!({ "pan": 1.5 }),
            json!({ "playbackRate": 200.0 }),
            json!({ "playbackRate": 0.0 }),
            json!({ "pitch": -13.0 }),
            json!({ "lowpass": 0.0 }),
        ] {
            let error = audio(patch.clone()).expect_err("a clip nsh-media cannot play is rejected");
            let key = patch.as_object().expect("an object").keys().next().expect("a field");
            assert!(error.contains(key), "{patch}: {error}");
        }
    }

    #[test]
    fn audio_processing_fields_default_to_unchanged_sound() {
        let data = json!({ "src": "clip.wav", "start": 0.0, "volume": 4.0 });
        let (clip, _) = parse_audio(&data).expect("a plain clip");
        assert_eq!((clip.volume, clip.pan, clip.playback_rate, clip.pitch_semitones), (4.0, 0.0, 1.0, 0.0));
        assert_eq!((clip.lowpass_hz, clip.highpass_hz), (None, None));
        let data = json!({ "src": "clip.wav", "pan": -0.5, "playbackRate": 0.5, "pitch": 12, "lowpass": 8000, "highpass": 120 });
        let (clip, key) = parse_audio(&data).expect("a processed clip");
        assert_eq!((clip.pan, clip.playback_rate, clip.pitch_semitones), (-0.5, 0.5, 12.0));
        assert_eq!((clip.lowpass_hz, clip.highpass_hz), (Some(8000.0), Some(120.0)));
        assert!(key.contains("8000.0"), "{key}");
    }

    #[test]
    fn mix_options_are_parsed_with_their_defaults_and_checked() {
        let mix = |data: Value| parse_clip_mix(&data);
        assert_eq!(mix(json!({ "src": "a.wav" })).unwrap(), ClipMix::default());
        let given = mix(json!({
            "preservePitch": false,
            "loopVolumeCurveBehavior": "repeat",
            "audioStreamIndex": 1,
            "voice": true,
            "duck": { "depthDb": -20, "attack": 0.1, "hold": 0.3, "release": 1.5, "mergeGap": 0.8 },
        }))
        .unwrap();
        assert!(!given.preserve_pitch && given.voice && given.stream_index == 1);
        assert_eq!(given.loop_curve, LoopCurve::Repeat);
        assert_eq!(
            given.duck,
            Some(Duck { depth_db: -20.0, attack_s: 0.1, hold_s: 0.3, release_s: 1.5, merge_gap_s: 0.8 })
        );
        for (data, needle) in [
            (json!({ "audioStreamIndex": -1 }), "audioStreamIndex"),
            (json!({ "audioStreamIndex": 1.5 }), "audioStreamIndex"),
            (json!({ "loopVolumeCurveBehavior": "bounce" }), "loopVolumeCurveBehavior"),
            (
                json!({ "duck": { "depthDb": 5, "attack": 0.2, "hold": 0.3, "release": 0.8, "mergeGap": 0.8 } }),
                "depthDb",
            ),
            (
                json!({ "duck": { "depthDb": -12, "attack": -1, "hold": 0.3, "release": 0.8, "mergeGap": 0.8 } }),
                "attack",
            ),
        ] {
            let error = mix(data.clone()).expect_err("a bad mix option is refused");
            assert!(error.contains(needle), "{data}: {error}");
        }
    }

    #[test]
    fn composition_loudness_is_parsed_and_checked() {
        assert_eq!(parse_loudness(&json!({})).expect("unset"), None);
        assert_eq!(parse_loudness(&json!({ "audio": { "loudness": -14 } })).expect("a target"), Some(-14.0));
        assert_eq!(parse_loudness(&json!({ "audio": {} })).expect("no target"), None);
        assert!(parse_loudness(&json!({ "audio": { "loudness": 3 } })).is_err());
        assert!(parse_loudness(&json!({ "audio": 3 })).is_err());
    }

    #[test]
    fn audio_envelopes_and_loops_are_parsed_and_checked() {
        let audio = |patch: Value| -> Result<AudioClip, String> {
            let mut data = json!({ "src": "clip.wav", "start": 0.5, "volume": 1.0 });
            for (key, value) in patch.as_object().expect("an object") {
                data[key] = value.clone();
            }
            parse_audio(&data).map(|(clip, _)| clip)
        };
        let clip = audio(json!({ "envelope": [[0, 0], [1.5, 1]], "loop": true })).expect("a playable envelope");
        assert_eq!(clip.envelope, [(0.0, 0.0), (1.5, 1.0)]);
        assert!(clip.looped);
        let many: Vec<Value> = (0..65).map(|index| json!([f64::from(index) / 100.0, 0.5])).collect();
        let error = audio(json!({ "envelope": many })).expect_err("65 points are rejected");
        assert!(error.contains("at most 64"), "{error}");
        let plain = audio(json!({ "envelope": null })).expect("no envelope");
        assert!(plain.envelope.is_empty() && !plain.looped);

        for (patch, needle) in [
            (json!({ "envelope": [[0.5, 1]] }), "start at time 0"),
            (json!({ "envelope": [[0, 1], [0, 0.5]] }), "must increase"),
            (json!({ "envelope": [[0, 4.5]] }), "between 0 and 4"),
            (json!({ "envelope": [[0]] }), "[seconds, gain]"),
            (json!({ "envelope": 3 }), "envelope"),
        ] {
            let error = audio(patch.clone()).expect_err("a bad envelope is rejected");
            assert!(error.contains(needle), "{patch}: {error}");
        }
    }

    #[test]
    fn typeset_afresh_skips_work_counts_without_text_and_during_audio_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let no_text = dir.path().join("no-text.tsx");
        std::fs::write(
            &no_text,
            r##"
import { Canvas, mount, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <View style={{ width: 64, height: 64, opacity: 0.5 + frame() * 0.05 }} />
      <Canvas
        style={{ width: 64, height: 64 }}
        draw={(cx) => {
          cx.fillStyle = "#ffffff";
          cx.fillRect(0, 0, frame() + 1, 10);
        }}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="plain" width={64} height={64} fps={30} durationInFrames={6} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&no_text).unwrap();
        let mut driver = Driver::start(&bundle, Size::new(Points(64.0), Points(64.0)), 1.0, nsh_core::ApproxTextEngine)
            .expect("start driver");
        for frame in 0..6 {
            driver.step(frame).expect("step frame");
        }
        assert_eq!(driver.work_counts_calls(), 0, "text-free composition must skip work_counts() on every frame");

        let with_text = dir.path().join("with-text.tsx");
        std::fs::write(
            &with_text,
            r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Sequence from={3} durationInFrames={3}>
        <Text style={{ fontSize: 16 }}>{() => `f${frame()}`}</Text>
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="text" width={64} height={64} fps={30} durationInFrames={6} component={Scene} />);
"##,
        )
        .unwrap();
        let text_bundle = crate::bundle::compile(&with_text).unwrap();

        let mut audio_driver =
            Driver::start(&text_bundle, Size::new(Points(64.0), Points(64.0)), 1.0, nsh_core::ApproxTextEngine)
                .expect("start audio driver");
        audio_driver.set_audio_pass(true).expect("enable audio pass");
        for frame in 0..6 {
            audio_driver.step(frame).expect("audio step");
        }
        assert_eq!(
            audio_driver.work_counts_calls(),
            0,
            "audio pass must skip work_counts() even when Text nodes mount"
        );

        let mut normal_driver =
            Driver::start(&text_bundle, Size::new(Points(64.0), Points(64.0)), 1.0, nsh_core::ApproxTextEngine)
                .expect("start normal driver");
        for frame in 0..3 {
            normal_driver.step(frame).expect("step before sequence");
        }
        assert_eq!(normal_driver.work_counts_calls(), 0, "frames before Text mounts skip work_counts()");
        for frame in 3..6 {
            normal_driver.step(frame).expect("step during text sequence");
        }
        assert!(normal_driver.work_counts_calls() > 0, "frames with mounted Text run typeset_afresh()");
    }
}
