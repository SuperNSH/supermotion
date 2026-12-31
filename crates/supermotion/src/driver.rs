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
    Size, TextEngine, ViewKind, ViewStyle,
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
use rustc_hash::{FxHashMap, FxHashSet};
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
pub const THREE_LIST_POST: &str = "supermotion:three-list";
pub const THREE_OUTLINE_POST: &str = "supermotion:three-outline";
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

pub(crate) type SharedBakes = Arc<Mutex<Option<(Value, Vec<crate::review::BakeReport>)>>>;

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
        self.frame_wanted.store(true, Ordering::Release);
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
    scratch_batches: Vec<MountBatch>,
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
    border_widths: FxHashMap<NodeId, Edges<Points>>,
    has_dynamic_layout: bool,
    text_touched: bool,
    capturing_step: bool,
    step_items_non_style: bool,
    step_style_updates: Vec<(NodeId, Box<ViewStyle>)>,
    gpu_active: bool,
    shared_bakes: Option<SharedBakes>,
    timeline_state: timeline::TimelineState,
    timeline_fast_path_steps: u64,
    #[cfg(test)]
    work_counts_calls: u64,
    work_counts_slot: Arc<Mutex<Option<nsh_core::WorkCounts>>>,
    settling: Arc<SettleState>,
}

struct SettleState {
    base: Instant,
    idle: AtomicBool,
    answered: AtomicBool,
    advanced: AtomicBool,
    due_present: AtomicBool,
    due_negative: AtomicBool,
    due_nanos: AtomicU64,
}

impl Default for SettleState {
    fn default() -> Self {
        Self::new(Instant::now())
    }
}

impl SettleState {
    fn new(base: Instant) -> Self {
        Self {
            base,
            idle: AtomicBool::new(false),
            answered: AtomicBool::new(false),
            advanced: AtomicBool::new(false),
            due_present: AtomicBool::new(false),
            due_negative: AtomicBool::new(false),
            due_nanos: AtomicU64::new(0),
        }
    }

    fn reset(&self) {
        self.idle.store(false, Ordering::Release);
        self.answered.store(false, Ordering::Release);
        self.advanced.store(false, Ordering::Release);
        self.due_present.store(false, Ordering::Release);
    }

    fn store_due(&self, next: Option<Instant>) {
        let Some(at) = next else {
            self.due_present.store(false, Ordering::Release);
            return;
        };
        let (negative, delta) =
            if at >= self.base { (false, at.duration_since(self.base)) } else { (true, self.base.duration_since(at)) };
        let nanos = u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX);
        self.due_negative.store(negative, Ordering::Relaxed);
        self.due_nanos.store(nanos, Ordering::Relaxed);
        self.due_present.store(true, Ordering::Release);
    }

    fn load_due(&self) -> Option<Instant> {
        if !self.due_present.load(Ordering::Acquire) {
            return None;
        }
        let nanos = Duration::from_nanos(self.due_nanos.load(Ordering::Relaxed));
        if self.due_negative.load(Ordering::Relaxed) {
            self.base.checked_sub(nanos)
        } else {
            self.base.checked_add(nanos)
        }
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
        Self::start_with_three_assets(bundle, viewport, pixel_ratio, text_engine, options, None)
    }

    pub(crate) fn start_with_three_assets(
        bundle: &Bundle,
        viewport: Size<Points>,
        pixel_ratio: f32,
        text_engine: M,
        options: DriverOptions,
        shared_three_assets: Option<Arc<crate::three::SceneAssets>>,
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
        let kit = Kit::register_with(&host, assets.clone(), shared_three_assets);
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
        let list_kit = kit.clone();
        let list_state = shared.clone();
        let list_err = has_shared_error.clone();
        host.handle(THREE_LIST_POST, move |call| {
            if list_kit.is_audio_pass() {
                return;
            }
            let data = call.data();
            let field = |name: &str| data.get(name).and_then(Value::as_str);
            let stored = match (field("id"), field("values")) {
                (Some(id), Some(values)) => list_kit.three.store_list(id, values),
                _ => Err(Error::invalid("Scene3D: a stored list needs an id and the JSON text of its values")),
            };
            if let Err(error) = stored {
                lock(&list_state).errors.push(error.to_string());
                list_err.store(true, Ordering::Release);
            }
        });
        let outline_kit = kit.clone();
        let outline_state = shared.clone();
        let outline_err = has_shared_error.clone();
        host.handle(THREE_OUTLINE_POST, move |call| {
            if outline_kit.is_audio_pass() {
                return;
            }
            let data = call.data();
            let field = |name: &str| data.get(name).and_then(Value::as_str);
            let stored = match (field("id"), field("contours")) {
                (Some(id), Some(contours)) => outline_kit.three.store_outline_json(id, contours),
                _ => Err(Error::invalid("Scene3D: a stored outline needs an id and the JSON text of its contours")),
            };
            if let Err(error) = stored {
                lock(&outline_state).errors.push(error.to_string());
                outline_err.store(true, Ordering::Release);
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
        let has_dynamic_layout = timeline::bundle_has_dynamic_layout(bundle);
        let timeline_state = if !has_dynamic_layout {
            timeline::TimelineState::from_bundle(bundle)
        } else {
            timeline::TimelineState::Disabled
        };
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
            scratch_batches: Vec::new(),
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
            border_widths: FxHashMap::default(),
            has_dynamic_layout,
            text_touched: false,
            capturing_step: false,
            step_items_non_style: false,
            step_style_updates: Vec::new(),
            gpu_active: false,
            shared_bakes: None,
            timeline_state,
            timeline_fast_path_steps: 0,
            #[cfg(test)]
            work_counts_calls: 0,
            work_counts_slot: Arc::new(Mutex::new(None)),
            settling: Arc::new(SettleState::new(epoch)),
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

    pub(crate) fn share_bakes(&mut self, bakes: SharedBakes) {
        self.shared_bakes = Some(bakes);
    }

    pub(crate) fn set_gpu_active(&mut self, active: bool) {
        self.gpu_active = active;
    }

    pub fn set_timeline_fast_path(&mut self, enabled: bool) {
        if !enabled {
            self.timeline_state = timeline::TimelineState::Disabled;
        }
    }

    pub fn timeline_fast_path_steps(&self) -> u64 {
        self.timeline_fast_path_steps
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
            self.timeline_state = timeline::TimelineState::Disabled;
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
        let cached_bakes = self.shared_bakes.as_ref().and_then(|slot| lock(slot).clone());
        if let Some((baked, reports)) = cached_bakes {
            self.bake_reports = reports;
            self.host.send(BAKES_EVENT, baked).map_err(Error::engine)?;
            self.settle()?;
            return Ok(());
        }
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
        let (baked, reports) =
            crate::bake::declared_with_gpu(&request, &self.kit.assets, &self.bake_cache, &cancelled, self.gpu_active)?;
        if let Some(shared_bakes) = &self.shared_bakes {
            *lock(shared_bakes) = Some((baked.clone(), reports.clone()));
        }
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
        let mut batches = Vec::new();
        let time = self.step_at_into(frame, offset, &mut batches)?;
        Ok(FrameOutput { frame, time, batches })
    }

    pub(crate) fn step_at_into(&mut self, frame: u32, offset: f64, out: &mut Vec<MountBatch>) -> Result<f64, Error> {
        out.clear();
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
        let position = f64::from(frame) + offset;
        let fps = self.selected.as_ref().expect("selected").fps;
        let time = position / fps;
        if !self.kit.is_audio_pass()
            && self.pending.is_empty()
            && self.live_texts.is_empty()
            && !self.events_queued.load(Ordering::Acquire)
            && !self.has_delays.load(Ordering::Acquire)
            && !self.animated_inline_svg.load(Ordering::Acquire)
            && self.ready_hook.is_none()
            && self.next_due.is_none()
            && let Some(meta) = self.selected.as_ref()
            && self.timeline_state.synthesize_into_if_verified(position, meta, out)
        {
            self.frame_now = position;
            self.sub_offset = offset;
            if offset == 0.0 {
                self.next_frame = frame + 1;
            }
            self.steps += 1;
            self.timeline_fast_path_steps += 1;
            return Ok(time);
        }
        self.frame_now = position;
        if position > 0.0 {
            self.advance_to(position)?;
        }
        let observe_timeline = self.timeline_state.is_observing() && !self.kit.is_audio_pass();
        self.capturing_step = observe_timeline;
        self.step_items_non_style = false;
        self.step_style_updates.clear();
        let event = if offset == 0.0 { json!(frame) } else { json!(position) };
        self.host.send(FRAME_EVENT, event).map_err(Error::engine)?;
        self.due_known = false;
        let had_frame_request = self.sink.frame_wanted.swap(false, Ordering::AcqRel);
        if had_frame_request {
            self.control.frame();
        }
        let frame_sent = self.settle_ready()?;
        if !had_frame_request && !frame_sent && self.sink.frame_wanted.swap(false, Ordering::AcqRel) {
            self.due_known = false;
            self.control.frame();
            let _ = self.settle_ready()?;
        }
        self.tick(time)?;
        self.typeset_afresh()?;
        self.capturing_step = false;
        if observe_timeline {
            let updates = std::mem::take(&mut self.step_style_updates);
            let non_style = self.step_items_non_style;
            if let Some(meta) = self.selected.as_ref() {
                self.timeline_state.record_probe(position, meta, non_style, updates);
            }
        }
        std::mem::swap(&mut self.pending, out);
        self.sub_offset = offset;
        if offset == 0.0 {
            self.next_frame = frame + 1;
        }
        self.steps += 1;
        Ok(time)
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
        self.settle_ready().map(|_| ())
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
        let touched = std::mem::take(&mut self.text_touched);
        if self.kit.is_audio_pass() || self.live_texts.is_empty() {
            return Ok(());
        }
        if !self.has_dynamic_layout && !touched {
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
            self.text_touched = false;
            let after = self.work_counts()?;
            self.typeset_layouts = after.layouts;
            if after.ops == before.ops {
                replace_sent_texts(&mut self.pending, sent);
                return Ok(());
            }
        }
        self.text_touched = false;
        Ok(())
    }

    fn work_counts(&mut self) -> Result<nsh_core::WorkCounts, Error> {
        #[cfg(test)]
        {
            self.work_counts_calls += 1;
        }
        *lock(&self.work_counts_slot) = None;
        let answer = Arc::clone(&self.work_counts_slot);
        self.control.work_counts(move |work| *lock(&answer) = Some(work));
        self.engine.pump();
        lock(&self.work_counts_slot)
            .take()
            .ok_or_else(|| Error::engine("the engine stopped before it could count its work"))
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
        self.control.advance_clock(by, move || state.advanced.store(true, Ordering::Release));
        self.engine.pump();
        if !self.settling.advanced.load(Ordering::Acquire) {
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
                state.store_due(next);
                state.idle.store(is_idle, Ordering::Release);
                state.answered.store(true, Ordering::Release);
            });
            // why: nsh-engine's pump returns the next deadline only on the system clock; a manual clock's comes from flush_until_due.
            self.engine.pump();
            if !self.settling.answered.load(Ordering::Acquire) {
                return Err(Error::engine("the engine stopped before it could flush"));
            }
            if self.settling.idle.load(Ordering::Acquire) {
                self.report_errors()?;
                let due = self.settling.load_due();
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

    fn settle_ready(&mut self) -> Result<bool, Error> {
        let started = Instant::now();
        let mut frame_sent = false;
        loop {
            self.check_cancel()?;
            let due = self.settle()?;
            if self.drain()? {
                continue;
            }
            let busy = self.has_delays.load(Ordering::Acquire);
            let hook_ready = self.ready_hook.as_ref().is_none_or(|hook| hook());
            if !busy && hook_ready {
                return Ok(frame_sent);
            }
            let elapsed = started.elapsed();
            if elapsed >= self.options.delay_timeout {
                let labels = self.pending_delays();
                return Err(Error::DelayRenderTimeout { labels, waited: elapsed });
            }
            if busy && self.sink.frame_wanted.swap(false, Ordering::AcqRel) {
                self.due_known = false;
                self.control.frame();
                frame_sent = true;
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
            self.scratch_batches.clear();
            {
                let mut sink_batches = lock(&self.sink.batches);
                std::mem::swap(&mut *sink_batches, &mut self.scratch_batches);
            }
            for batch in &self.scratch_batches {
                for item in &batch.items {
                    if self.options.track_animations {
                        self.animator.apply(item);
                    }
                    match item {
                        MountItem::Create { id, kind: ViewKind::Text | ViewKind::Input }
                        | MountItem::Text { id, .. } => {
                            self.live_texts.insert(*id);
                            self.text_touched = true;
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                        MountItem::Delete { id } => {
                            self.border_widths.remove(id);
                            if self.live_texts.remove(id) || !self.live_texts.is_empty() {
                                self.text_touched = true;
                            }
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                        MountItem::Frame { id, .. } => {
                            if self.live_texts.contains(id) {
                                self.text_touched = true;
                            }
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                        MountItem::ViewStyle { id, style } => {
                            let borders_changed = if style.borders.widths == Edges::default() {
                                self.border_widths.remove(id).is_some()
                            } else {
                                self.border_widths.insert(*id, style.borders.widths) != Some(style.borders.widths)
                            };
                            if borders_changed && !self.live_texts.is_empty() {
                                self.text_touched = true;
                            }
                            if !self.capturing_step && self.timeline_state.is_observing() {
                                self.timeline_state.record_baseline(*id, style);
                            } else if self.capturing_step {
                                self.step_style_updates.push((*id, style.clone()));
                            }
                        }
                        MountItem::Create { .. } | MountItem::Insert { .. } | MountItem::Image { .. } => {
                            if !self.live_texts.is_empty() {
                                self.text_touched = true;
                            }
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                        MountItem::Command {
                            id: ROOT_ID,
                            command: Command::RenderCanvas { id, drawing, width, height, scale, format },
                        } => {
                            canvas_renders.push((*id, Arc::clone(drawing), *width, *height, *scale, *format));
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                        MountItem::TreeOrder(_) | MountItem::Overflow { .. } => {}
                        _ => {
                            if self.capturing_step {
                                self.step_items_non_style = true;
                            }
                        }
                    }
                }
            }
            self.pending.append(&mut self.scratch_batches);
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
            // why: frame 0 is also where an error before any frame shows up, so only a later one says when it happened.
            let when =
                if self.frame_now >= 1.0 { format!(" at frame {}", self.frame_now.floor()) } else { String::new() };
            return Err(Error::engine(format!("the app failed{when}: {message}")));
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

const MAX_ENVELOPE_POINTS: usize = 1024;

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

pub(crate) mod timeline {
    use nsh_core::{Color, MountBatch, MountItem, NodeId, Points, Transform, TransformKind, ViewStyle};
    use rustc_hash::{FxHashMap, FxHashSet};

    use crate::{bundle::Bundle, driver::CompositionMeta};

    const SETTLE_THRESHOLD: f64 = 0.001;
    const SETTLE_LIMIT_SECONDS: f64 = 60.0;
    const SETTLE_STEP: f64 = 1.0 / 240.0;
    const SETTLE_CACHE_CAP: usize = 256;

    #[cfg(test)]
    pub(super) static SPRING_SETTLE_COMPUTATIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    #[derive(Default)]
    struct BundleImports {
        rt_helpers: FxHashMap<String, String>,
        nsh_imports: FxHashMap<String, String>,
    }

    impl BundleImports {
        fn from_code(code: &str) -> Self {
            let mut imports = Self::default();
            let mut snippet = String::new();
            let mut in_import = false;
            for line in code.lines() {
                let trimmed = line.trim_start();
                if !in_import && (trimmed.starts_with("import ") || trimmed.starts_with("import{")) {
                    in_import = true;
                }
                if in_import {
                    let take = if let Some(semi) = trimmed.find(';') {
                        in_import = false;
                        &trimmed[..=semi]
                    } else {
                        trimmed
                    };
                    snippet.push_str(take);
                    snippet.push('\n');
                }
            }
            if !snippet.is_empty() {
                let allocator = oxc::allocator::Allocator::default();
                let parsed = oxc::parser::Parser::new(&allocator, &snippet, oxc::span::SourceType::mjs()).parse();
                if parsed.diagnostics.is_empty() {
                    imports.record_program(&parsed.program);
                }
            }
            imports
        }

        fn record_program(&mut self, program: &oxc::ast::ast::Program<'_>) {
            for stmt in &program.body {
                if let oxc::ast::ast::Statement::ImportDeclaration(decl) = stmt {
                    self.record_import(decl);
                }
            }
        }

        fn record_import(&mut self, decl: &oxc::ast::ast::ImportDeclaration<'_>) {
            let source = decl.source.value.as_str();
            let target = if source == "nsh:rt" {
                &mut self.rt_helpers
            } else if source == "nsh" {
                &mut self.nsh_imports
            } else {
                return;
            };
            for spec in decl.specifiers.iter().flatten() {
                if let oxc::ast::ast::ImportDeclarationSpecifier::ImportSpecifier(named) = spec {
                    target.insert(named.local.name.as_str().to_owned(), named.imported.name().as_str().to_owned());
                }
            }
        }

        fn rt_helper<'a>(&'a self, name: &'a str) -> Option<&'a str> {
            if let Some(imported) = self.rt_helpers.get(name) {
                return Some(imported.as_str());
            }
            let base = base_ident(name);
            let stripped = base.strip_prefix("_$").unwrap_or(base);
            matches!(
                stripped,
                "element"
                    | "template"
                    | "clone"
                    | "prop"
                    | "bindProp"
                    | "append"
                    | "insert"
                    | "component"
                    | "spread"
                    | "merge"
                    | "cond"
                    | "each"
                    | "list"
                    | "text"
                    | "ref"
                    | "metaUrl"
                    | "setup"
                    | "i18n"
            )
            .then_some(stripped)
        }

        fn is_nsh_mount(&self, name: &str) -> bool {
            self.nsh_imports.get(name).is_some_and(|imported| imported == "mount") || base_ident(name) == "mount"
        }
    }

    fn collect_top_level_decls(program: &oxc::ast::ast::Program<'_>, out: &mut FxHashSet<String>) {
        use oxc::ast::ast::{Declaration, Statement};
        for stmt in &program.body {
            let decl = match stmt {
                Statement::ExportDeclaration(export) => Some(&export.declaration),
                Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                    oxc::ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            out.insert(id.name.as_str().to_owned());
                        }
                        None
                    }
                    oxc::ast::ast::ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                        if let Some(id) = &c.id {
                            out.insert(id.name.as_str().to_owned());
                        }
                        None
                    }
                    _ => None,
                },
                other => other.as_declaration(),
            };
            if let Some(decl) = decl {
                match decl {
                    Declaration::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            out.insert(id.name.as_str().to_owned());
                        }
                    }
                    Declaration::ClassDeclaration(c) => {
                        if let Some(id) = &c.id {
                            out.insert(id.name.as_str().to_owned());
                        }
                    }
                    Declaration::VariableDeclaration(vars) => {
                        for declarator in &vars.declarations {
                            for ident in declarator.id.get_binding_identifiers() {
                                out.insert(ident.name.as_str().to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn returns_inline_object(expr: &oxc::ast::ast::Expression<'_>) -> bool {
        use oxc::ast::ast::{Expression, Statement};
        match expr {
            Expression::ObjectExpression(_) | Expression::NullLiteral(_) => true,
            Expression::Identifier(id) if id.name == "undefined" => true,
            Expression::ParenthesizedExpression(p) => returns_inline_object(&p.expression),
            Expression::ArrowFunctionExpression(arrow) => {
                if let Some(inner) = arrow.get_expression() {
                    return returns_inline_object(inner);
                }
                if let Some(body) = arrow.get_function_body()
                    && body.statements.len() == 1
                    && let Statement::ReturnStatement(ret) = &body.statements[0]
                    && let Some(arg) = &ret.argument
                {
                    return returns_inline_object(arg);
                }
                false
            }
            Expression::FunctionExpression(func) => {
                if let Some(body) = &func.body
                    && body.statements.len() == 1
                    && let Statement::ReturnStatement(ret) = &body.statements[0]
                    && let Some(arg) = &ret.argument
                {
                    return returns_inline_object(arg);
                }
                false
            }
            _ => false,
        }
    }

    fn is_nsh_bootstrap_stmt(stmt: &oxc::ast::ast::Statement<'_>, imports: &BundleImports) -> bool {
        use oxc::ast::ast::{ChainElement, Expression, Statement};
        let Statement::ExpressionStatement(expr_stmt) = stmt else {
            return false;
        };
        match &expr_stmt.expression {
            Expression::ChainExpression(chain) => {
                let ChainElement::CallExpression(call) = &chain.expression else {
                    return false;
                };
                let mut callee = &call.callee;
                while let Expression::ParenthesizedExpression(p) = callee {
                    callee = &p.expression;
                }
                if let Expression::SequenceExpression(seq) = callee
                    && let Some(Expression::StaticMemberExpression(member)) = seq.expressions.last()
                    && member.property.name.as_str() == "target"
                {
                    return true;
                }
                false
            }
            Expression::CallExpression(call) => {
                if let Expression::Identifier(id) = &call.callee {
                    matches!(imports.rt_helper(id.name.as_str()), Some("setup" | "i18n"))
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn is_nsh_bootstrap_region(program: &oxc::ast::ast::Program<'_>, imports: &BundleImports) -> bool {
        !program.body.is_empty() && program.body.iter().all(|stmt| is_nsh_bootstrap_stmt(stmt, imports))
    }

    fn is_zero_arg_iife(call: &oxc::ast::ast::CallExpression<'_>) -> bool {
        use oxc::ast::ast::Expression;
        if !call.arguments.is_empty() {
            return false;
        }
        let mut callee = &call.callee;
        while let Expression::ParenthesizedExpression(p) = callee {
            callee = &p.expression;
        }
        match callee {
            Expression::ArrowFunctionExpression(a) => a.params.items.is_empty() && a.params.rest.is_none(),
            Expression::FunctionExpression(f) => f.params.items.is_empty() && f.params.rest.is_none(),
            _ => false,
        }
    }

    fn is_layout_prop_key(name: &str) -> bool {
        matches!(
            name,
            "width"
                | "height"
                | "minWidth"
                | "maxWidth"
                | "minHeight"
                | "maxHeight"
                | "left"
                | "right"
                | "top"
                | "bottom"
                | "inset"
                | "insetInline"
                | "insetBlock"
                | "padding"
                | "paddingLeft"
                | "paddingRight"
                | "paddingTop"
                | "paddingBottom"
                | "paddingInline"
                | "paddingBlock"
                | "margin"
                | "marginLeft"
                | "marginRight"
                | "marginTop"
                | "marginBottom"
                | "marginInline"
                | "marginBlock"
                | "gap"
                | "rowGap"
                | "columnGap"
                | "flex"
                | "flexBasis"
                | "flexGrow"
                | "flexShrink"
                | "fontSize"
                | "lineHeight"
                | "letterSpacing"
                | "wordSpacing"
                | "fontWeight"
                | "whiteSpace"
                | "textAlign"
                | "fontFamily"
                | "maxLines"
                | "ellipsis"
        )
    }

    fn expr_is_static_literal(expr: &oxc::ast::ast::Expression<'_>) -> bool {
        use oxc::ast::ast::{Expression, UnaryOperator};
        match expr {
            Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_) => true,
            Expression::TemplateLiteral(tpl) => tpl.expressions.is_empty(),
            Expression::ParenthesizedExpression(paren) => expr_is_static_literal(&paren.expression),
            Expression::UnaryExpression(unary) => {
                matches!(unary.operator, UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus)
                    && expr_is_static_literal(&unary.argument)
            }
            Expression::BinaryExpression(bin) => {
                expr_is_static_literal(&bin.left) && expr_is_static_literal(&bin.right)
            }
            _ => false,
        }
    }

    struct DynamicLayoutScan<'b> {
        imports: &'b BundleImports,
        scopes: Vec<FxHashSet<String>>,
        dynamic: bool,
    }

    impl DynamicLayoutScan<'_> {
        fn is_local(&self, name: &str) -> bool {
            self.scopes.iter().rev().any(|scope| scope.contains(name))
        }

        fn declare(&mut self, name: &str) {
            if let Some(top) = self.scopes.last_mut() {
                top.insert(name.to_owned());
            }
        }

        fn declare_params(&mut self, params: &oxc::ast::ast::FormalParameters<'_>) {
            for item in &params.items {
                for ident in item.pattern.get_binding_identifiers() {
                    self.declare(ident.name.as_str());
                }
            }
            if let Some(rest) = &params.rest {
                for ident in rest.rest.argument.get_binding_identifiers() {
                    self.declare(ident.name.as_str());
                }
            }
        }

        fn is_allowed_callee(&self, call: &oxc::ast::ast::CallExpression<'_>) -> bool {
            use oxc::ast::ast::Expression;
            if is_zero_arg_iife(call) {
                return true;
            }
            match &call.callee {
                Expression::Identifier(id) => {
                    let name = id.name.as_str();
                    if self.imports.rt_helper(name).is_some() || self.imports.is_nsh_mount(name) || self.is_local(name)
                    {
                        return true;
                    }
                    matches!(
                        base_ident(name),
                        "useCurrentFrame" | "useVideoConfig" | "interpolate" | "interpolateColors" | "spring"
                    )
                }
                Expression::StaticMemberExpression(member) => {
                    if let Expression::Identifier(obj) = &member.object {
                        matches!(base_ident(obj.name.as_str()), "Math" | "Easing")
                    } else {
                        false
                    }
                }
                _ => false,
            }
        }
    }

    impl<'a> oxc::ast_visit::Visit<'a> for DynamicLayoutScan<'_> {
        fn visit_function(&mut self, it: &oxc::ast::ast::Function<'a>, flags: oxc::syntax::scope::ScopeFlags) {
            if let Some(id) = &it.id {
                self.declare(id.name.as_str());
            }
            self.scopes.push(FxHashSet::default());
            self.declare_params(&it.params);
            oxc::ast_visit::walk::walk_function(self, it, flags);
            self.scopes.pop();
        }

        fn visit_arrow_function_expression(&mut self, it: &oxc::ast::ast::ArrowFunctionExpression<'a>) {
            self.scopes.push(FxHashSet::default());
            self.declare_params(&it.params);
            oxc::ast_visit::walk::walk_arrow_function_expression(self, it);
            self.scopes.pop();
        }

        fn visit_block_statement(&mut self, it: &oxc::ast::ast::BlockStatement<'a>) {
            self.scopes.push(FxHashSet::default());
            oxc::ast_visit::walk::walk_block_statement(self, it);
            self.scopes.pop();
        }

        fn visit_variable_declaration(&mut self, it: &oxc::ast::ast::VariableDeclaration<'a>) {
            for declarator in &it.declarations {
                for ident in declarator.id.get_binding_identifiers() {
                    self.declare(ident.name.as_str());
                }
            }
            oxc::ast_visit::walk::walk_variable_declaration(self, it);
        }

        fn visit_spread_element(&mut self, _it: &oxc::ast::ast::SpreadElement<'a>) {
            self.dynamic = true;
        }

        fn visit_object_property(&mut self, it: &oxc::ast::ast::ObjectProperty<'a>) {
            if self.dynamic {
                return;
            }
            if it.computed {
                self.dynamic = true;
                return;
            }
            let key_name = match &it.key {
                oxc::ast::ast::PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
                oxc::ast::ast::PropertyKey::StringLiteral(lit) => Some(lit.value.as_str()),
                _ => None,
            };
            match key_name {
                Some("style") if !returns_inline_object(&it.value) => {
                    self.dynamic = true;
                    return;
                }
                Some("class") if !expr_is_static_literal(&it.value) => {
                    self.dynamic = true;
                    return;
                }
                Some(name) if is_layout_prop_key(name) && !expr_is_static_literal(&it.value) => {
                    self.dynamic = true;
                    return;
                }
                _ => {}
            }
            oxc::ast_visit::walk::walk_object_property(self, it);
        }

        fn visit_call_expression(&mut self, it: &oxc::ast::ast::CallExpression<'a>) {
            use oxc::ast::ast::Expression;
            if self.dynamic {
                return;
            }
            if let Expression::Identifier(callee) = &it.callee {
                let name = callee.name.as_str();
                if let Some(helper) = self.imports.rt_helper(name) {
                    match helper {
                        "spread" | "merge" | "list" => {
                            self.dynamic = true;
                            return;
                        }
                        "component" => {
                            let allowed = it.arguments.first().and_then(|arg| arg.as_expression()).is_some_and(
                                |expr| match expr {
                                    Expression::Identifier(comp) => {
                                        let cname = comp.name.as_str();
                                        matches!(base_ident(cname), "AbsoluteFill" | "Composition")
                                            || self.is_local(cname)
                                    }
                                    _ => false,
                                },
                            );
                            if !allowed {
                                self.dynamic = true;
                                return;
                            }
                        }
                        "bindProp" | "prop" => {
                            if let Some(Expression::StringLiteral(prop)) =
                                it.arguments.get(1).and_then(|arg| arg.as_expression())
                            {
                                let prop_name = prop.value.as_str();
                                let val = it.arguments.get(2).and_then(|arg| arg.as_expression());
                                if prop_name == "class"
                                    && (helper == "bindProp" || val.is_none_or(|e| !expr_is_static_literal(e)))
                                {
                                    self.dynamic = true;
                                    return;
                                }
                                if prop_name == "style" && val.is_none_or(|e| !returns_inline_object(e)) {
                                    self.dynamic = true;
                                    return;
                                }
                                if is_layout_prop_key(prop_name)
                                    && (helper == "bindProp" || val.is_none_or(|e| !expr_is_static_literal(e)))
                                {
                                    self.dynamic = true;
                                    return;
                                }
                            } else {
                                self.dynamic = true;
                                return;
                            }
                        }
                        _ => {}
                    }
                    oxc::ast_visit::walk::walk_call_expression(self, it);
                    return;
                }
            }
            if !self.is_allowed_callee(it) {
                self.dynamic = true;
                return;
            }
            oxc::ast_visit::walk::walk_call_expression(self, it);
        }

        fn visit_assignment_expression(&mut self, it: &oxc::ast::ast::AssignmentExpression<'a>) {
            if self.dynamic {
                return;
            }
            match &it.left {
                oxc::ast::ast::AssignmentTarget::StaticMemberExpression(member)
                    if is_layout_prop_key(member.property.name.as_str()) =>
                {
                    self.dynamic = true;
                    return;
                }
                oxc::ast::ast::AssignmentTarget::ComputedMemberExpression(_) => {
                    self.dynamic = true;
                    return;
                }
                _ => {}
            }
            oxc::ast_visit::walk::walk_assignment_expression(self, it);
        }
    }

    pub(crate) fn bundle_has_dynamic_layout(bundle: &Bundle) -> bool {
        *bundle.analysis.has_dynamic_layout.get_or_init(|| compute_bundle_has_dynamic_layout(bundle))
    }

    fn compute_bundle_has_dynamic_layout(bundle: &Bundle) -> bool {
        let code = bundle.code();
        let ranges = bundle.user_region_ranges();
        if ranges.is_empty() {
            return true;
        }
        let mut imports = BundleImports::from_code(code);
        let mut local_decls = FxHashSet::default();
        let allocator = oxc::allocator::Allocator::default();
        let mut programs = Vec::with_capacity(ranges.len());
        for range in ranges {
            let region = &code[range.clone()];
            let parsed = oxc::parser::Parser::new(&allocator, region, oxc::span::SourceType::mjs()).parse();
            if !parsed.diagnostics.is_empty() {
                return true;
            }
            imports.record_program(&parsed.program);
            collect_top_level_decls(&parsed.program, &mut local_decls);
            programs.push(parsed.program);
        }
        for program in &programs {
            if is_nsh_bootstrap_region(program, &imports) {
                continue;
            }
            let mut scan = DynamicLayoutScan { imports: &imports, scopes: vec![local_decls.clone()], dynamic: false };
            oxc::ast_visit::Visit::visit_program(&mut scan, program);
            if scan.dynamic {
                return true;
            }
        }
        false
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum EaseKind {
        Linear,
        Quad,
        Cubic,
        Sin,
        Exp,
        Circle,
        Quart,
        Quint,
        Bounce,
        Back(f64),
        Elastic(f64),
        Steps(u32),
        CubicBezier { x1: f64, y1: f64, x2: f64, y2: f64 },
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum EaseDir {
        In,
        Out,
        InOut,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct EasingCurve {
        pub dir: EaseDir,
        pub kind: EaseKind,
    }

    impl EasingCurve {
        pub fn eval(&self, t: f64) -> f64 {
            match self.dir {
                EaseDir::In => self.eval_raw(t),
                EaseDir::Out => 1.0 - self.eval_raw(1.0 - t),
                EaseDir::InOut => {
                    if t < 0.5 {
                        self.eval_raw(t * 2.0) / 2.0
                    } else {
                        1.0 - self.eval_raw((1.0 - t) * 2.0) / 2.0
                    }
                }
            }
        }

        fn eval_raw(&self, t: f64) -> f64 {
            match self.kind {
                EaseKind::Linear => t,
                EaseKind::Quad => t * t,
                EaseKind::Cubic => t * t * t,
                EaseKind::Sin => 1.0 - (t * std::f64::consts::FRAC_PI_2).cos(),
                EaseKind::Exp => {
                    if t == 0.0 {
                        0.0
                    } else {
                        2.0_f64.powf(10.0 * (t - 1.0))
                    }
                }
                EaseKind::Circle => 1.0 - (1.0 - t * t).sqrt(),
                EaseKind::Quart => t * t * t * t,
                EaseKind::Quint => t * t * t * t * t,
                EaseKind::Bounce => bounce_out(t),
                EaseKind::Back(s) => t * t * ((s + 1.0) * t - s),
                EaseKind::Elastic(bounciness) => {
                    let phase = bounciness * std::f64::consts::PI;
                    1.0 - (t * std::f64::consts::FRAC_PI_2).cos().powi(3) * (t * phase).cos()
                }
                EaseKind::Steps(n) => {
                    let steps = f64::from(n);
                    (t * steps).floor().clamp(0.0, steps) / steps
                }
                EaseKind::CubicBezier { x1, y1, x2, y2 } => eval_cubic_bezier(x1, y1, x2, y2, t),
            }
        }
    }

    fn bounce_out(t: f64) -> f64 {
        if t < 1.0 / 2.75 {
            7.5625 * t * t
        } else if t < 2.0 / 2.75 {
            let u = t - 1.5 / 2.75;
            7.5625 * u * u + 0.75
        } else if t < 2.5 / 2.75 {
            let u = t - 2.25 / 2.75;
            7.5625 * u * u + 0.9375
        } else {
            let u = t - 2.625 / 2.75;
            7.5625 * u * u + 0.984375
        }
    }

    fn eval_cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let cx = 3.0 * x1;
        let bx = 3.0 * (x2 - x1) - cx;
        let ax = 1.0 - cx - bx;
        let cy = 3.0 * y1;
        let by = 3.0 * (y2 - y1) - cy;
        let ay = 1.0 - cy - by;
        let sample_x = |u: f64| ((ax * u + bx) * u + cx) * u;
        let sample_y = |u: f64| ((ay * u + by) * u + cy) * u;
        let slope_x = |u: f64| (3.0 * ax * u + 2.0 * bx) * u + cx;

        let mut u = t;
        let mut solved = false;
        for _ in 0..8 {
            let error = sample_x(u) - t;
            if error.abs() < 1e-7 {
                solved = true;
                break;
            }
            let slope = slope_x(u);
            if slope.abs() < 1e-6 {
                break;
            }
            u -= error / slope;
        }
        if !solved {
            let mut low = 0.0;
            let mut high = 1.0;
            u = t;
            for _ in 0..32 {
                let err = sample_x(u) - t;
                if err.abs() < 1e-7 {
                    break;
                }
                if err < 0.0 {
                    low = u;
                } else {
                    high = u;
                }
                u = (low + high) / 2.0;
            }
        }
        sample_y(u)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Extrapolate {
        Clamp,
        Extend,
        Identity,
        Wrap,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct InterpolateSpec {
        pub input_range: Vec<f64>,
        pub output_range: Vec<f64>,
        pub easing: Option<Vec<Option<EasingCurve>>>,
        pub extrapolate_left: Extrapolate,
        pub extrapolate_right: Extrapolate,
        pub posterize: Option<u32>,
    }

    fn wrapped(input: f64, first: f64, last: f64) -> f64 {
        let span = last - first;
        first + ((((input - first) % span) + span) % span)
    }

    pub fn eval_interpolate(input: f64, spec: &InterpolateSpec) -> f64 {
        eval_interpolate_indexed(
            input,
            &spec.input_range,
            spec.easing.as_deref(),
            spec.extrapolate_left,
            spec.extrapolate_right,
            spec.posterize,
            |i| spec.output_range[i],
        )
    }

    fn eval_interpolate_indexed(
        input: f64,
        input_range: &[f64],
        easing: Option<&[Option<EasingCurve>]>,
        extrapolate_left: Extrapolate,
        extrapolate_right: Extrapolate,
        posterize: Option<u32>,
        value_at: impl Fn(usize) -> f64,
    ) -> f64 {
        let segments = input_range.len() - 1;
        let first = input_range[0];
        let last = input_range[segments];
        let mut at = input;
        if at < first {
            match extrapolate_left {
                Extrapolate::Identity => return at,
                Extrapolate::Clamp => return value_at(0),
                Extrapolate::Wrap => at = wrapped(at, first, last),
                Extrapolate::Extend => return eval_segment_indexed(at, input_range, easing, posterize, 0, &value_at),
            }
        }
        if at > last {
            match extrapolate_right {
                Extrapolate::Identity => return at,
                Extrapolate::Clamp => return value_at(segments),
                Extrapolate::Wrap => at = wrapped(at, first, last),
                Extrapolate::Extend => {
                    return eval_segment_indexed(at, input_range, easing, posterize, segments - 1, &value_at);
                }
            }
        }
        let mut i = 0;
        while i < segments - 1 && at >= input_range[i + 1] {
            i += 1;
        }
        eval_segment_indexed(at, input_range, easing, posterize, i, &value_at)
    }

    fn eval_segment_indexed(
        input: f64,
        input_range: &[f64],
        easing: Option<&[Option<EasingCurve>]>,
        posterize: Option<u32>,
        i: usize,
        value_at: &impl Fn(usize) -> f64,
    ) -> f64 {
        let a = input_range[i];
        let b = input_range[i + 1];
        let progress = (input - a) / (b - a);
        let ease = easing.and_then(|list| list.get(i).copied().flatten());
        let eased = ease.map_or(progress, |c| c.eval(progress));
        let held = match posterize {
            Some(steps) => ((eased * f64::from(steps) + 1e-9).floor()) / f64::from(steps),
            None => eased,
        };
        let v0 = value_at(i);
        v0 + (value_at(i + 1) - v0) * held
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SpringParams {
        pub mass: f64,
        pub stiffness: f64,
        pub damping: f64,
        pub overshoot_clamping: bool,
        pub from: f64,
        pub to: f64,
        pub delay: f64,
        pub velocity: f64,
        pub duration_in_frames: Option<f64>,
        pub reverse: bool,
        pub rest_threshold: f64,
        pub settle_seconds: Option<f64>,
    }

    impl Default for SpringParams {
        fn default() -> Self {
            Self {
                mass: 1.0,
                stiffness: 100.0,
                damping: 10.0,
                overshoot_clamping: false,
                from: 0.0,
                to: 1.0,
                delay: 0.0,
                velocity: 0.0,
                duration_in_frames: None,
                reverse: false,
                rest_threshold: SETTLE_THRESHOLD,
                settle_seconds: None,
            }
        }
    }

    impl SpringParams {
        fn rate(&self) -> (f64, f64) {
            if (self.mass - 1.0).abs() == 0.0 {
                let omega = self.stiffness.sqrt();
                (omega, self.damping / (2.0 * omega))
            } else {
                ((self.stiffness / self.mass).sqrt(), self.damping / (2.0 * (self.stiffness * self.mass).sqrt()))
            }
        }

        fn precompute_settle(&mut self) {
            if self.reverse || self.duration_in_frames.is_some() {
                let (omega, zeta) = self.rate();
                self.settle_seconds = Some(spring_settle_seconds(omega, zeta, self.rest_threshold, self.velocity));
            }
        }
    }

    fn spring_value(zeta: f64, omega: f64, seconds: f64, velocity: f64) -> f64 {
        if zeta < 1.0 {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            return 1.0
                - (-zeta * omega * seconds).exp()
                    * ((damped * seconds).cos() + ((zeta * omega - velocity) / damped) * (damped * seconds).sin());
        }
        if (zeta - 1.0).abs() == 0.0 {
            return 1.0 - (-omega * seconds).exp() * (1.0 + (omega - velocity) * seconds);
        }
        let root = omega * (zeta * zeta - 1.0).sqrt();
        let r2 = -zeta * omega - root;
        let r1 = (omega * omega) / r2;
        1.0 - (-(velocity + r2) * (r1 * seconds).exp() + (r1 + velocity) * (r2 * seconds).exp()) / (r1 - r2)
    }

    type SettleKey = (u64, u64, u64, u64);
    type SettleCache = std::sync::Mutex<FxHashMap<SettleKey, f64>>;

    fn spring_settle_seconds(omega: f64, zeta: f64, threshold: f64, velocity: f64) -> f64 {
        static CACHE: std::sync::OnceLock<SettleCache> = std::sync::OnceLock::new();
        let key = (omega.to_bits(), zeta.to_bits(), threshold.to_bits(), velocity.to_bits());
        let cache = CACHE.get_or_init(|| std::sync::Mutex::new(FxHashMap::default()));
        if let Some(&hit) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
            return hit;
        }
        #[cfg(test)]
        SPRING_SETTLE_COMPUTATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut settle = 0.0;
        let mut t = 0.0;
        while t < SETTLE_LIMIT_SECONDS {
            let diff = (1.0 - spring_value(zeta, omega, t, velocity)).abs();
            if diff > threshold || diff.is_nan() {
                settle = t + SETTLE_STEP;
            }
            t += SETTLE_STEP;
        }
        let mut guard = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() >= SETTLE_CACHE_CAP {
            guard.clear();
        }
        guard.insert(key, settle);
        settle
    }

    pub fn eval_spring(frame: f64, fps: f64, p: &SpringParams) -> f64 {
        let (omega, zeta) = p.rate();
        let forward = frame - p.delay;
        let mut settle_seconds = p.settle_seconds;
        let local = if p.reverse {
            if let Some(duration) = p.duration_in_frames {
                duration - forward
            } else {
                let s =
                    settle_seconds.unwrap_or_else(|| spring_settle_seconds(omega, zeta, p.rest_threshold, p.velocity));
                settle_seconds = Some(s);
                (s * fps).ceil() - forward
            }
        } else {
            forward
        };
        let elapsed = if local > 0.0 { local } else { 0.0 };
        let seconds = if let Some(duration) = p.duration_in_frames {
            let s = settle_seconds.unwrap_or_else(|| spring_settle_seconds(omega, zeta, p.rest_threshold, p.velocity));
            (elapsed / duration) * s
        } else {
            elapsed / fps
        };
        let mut value = if let Some(duration) = p.duration_in_frames
            && local >= duration
        {
            1.0
        } else {
            spring_value(zeta, omega, seconds, p.velocity)
        };
        if p.overshoot_clamping {
            value = if p.to >= p.from { value.min(1.0) } else { value.max(1.0) };
        }
        if !value.is_finite() {
            value = 1.0;
        }
        p.from + (p.to - p.from) * value
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ColorSpace {
        Rgb,
        Oklab,
        Oklch,
        Hsl,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ColorSpec {
        pub input_range: Vec<f64>,
        pub rgba_stops: Vec<[f64; 4]>,
        pub space: ColorSpace,
        pub easing: Option<Vec<Option<EasingCurve>>>,
        pub extrapolate_left: Extrapolate,
        pub extrapolate_right: Extrapolate,
        pub posterize: Option<u32>,
    }

    fn linearize_channel(c: f64) -> f64 {
        let v = c / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    fn encode_channel(linear: f64) -> f64 {
        let v = if linear <= 0.0031308 { 12.92 * linear } else { 1.055 * linear.powf(1.0 / 2.4) - 0.055 };
        v.clamp(0.0, 1.0)
    }

    fn to_oklab(c: [f64; 4]) -> [f64; 3] {
        let r = linearize_channel(c[0]);
        let g = linearize_channel(c[1]);
        let b = linearize_channel(c[2]);
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        [
            0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
        ]
    }

    fn oklab_to_srgb(v: [f64; 3]) -> [f64; 3] {
        let l = (v[0] + 0.3963377774 * v[1] + 0.2158037573 * v[2]).powi(3);
        let m = (v[0] - 0.1055613458 * v[1] - 0.0638541728 * v[2]).powi(3);
        let s = (v[0] - 0.0894841775 * v[1] - 1.291485548 * v[2]).powi(3);
        [
            encode_channel(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
            encode_channel(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
            encode_channel(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
        ]
    }

    fn rgb_to_hsl(c: [f64; 4]) -> [f64; 3] {
        let r = c[0] / 255.0;
        let g = c[1] / 255.0;
        let b = c[2] / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let lightness = (max + min) / 2.0;
        let chroma = max - min;
        if chroma == 0.0 {
            return [f64::NAN, 0.0, lightness];
        }
        let saturation = chroma / (1.0 - (2.0 * lightness - 1.0).abs());
        let sector = if max == r {
            ((g - b) / chroma + 6.0) % 6.0
        } else if max == g {
            (b - r) / chroma + 2.0
        } else {
            (r - g) / chroma + 4.0
        };
        [sector * 60.0, saturation, lightness]
    }

    fn hsl_to_srgb(v: [f64; 3]) -> [f64; 3] {
        let (hue, saturation, lightness) = (v[0], v[1], v[2]);
        let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
        let sector = (((hue % 360.0) + 360.0) % 360.0) / 60.0;
        let x = chroma * (1.0 - ((sector % 2.0) - 1.0).abs());
        let (r, g, b) = if sector < 1.0 {
            (chroma, x, 0.0)
        } else if sector < 2.0 {
            (x, chroma, 0.0)
        } else if sector < 3.0 {
            (0.0, chroma, x)
        } else if sector < 4.0 {
            (0.0, x, chroma)
        } else if sector < 5.0 {
            (x, 0.0, chroma)
        } else {
            (chroma, 0.0, x)
        };
        let offset = lightness - chroma / 2.0;
        [(r + offset).clamp(0.0, 1.0), (g + offset).clamp(0.0, 1.0), (b + offset).clamp(0.0, 1.0)]
    }

    fn to_space(c: [f64; 4], space: ColorSpace) -> [f64; 3] {
        match space {
            ColorSpace::Hsl => rgb_to_hsl(c),
            ColorSpace::Oklab => to_oklab(c),
            ColorSpace::Oklch => {
                let lab = to_oklab(c);
                let chroma = lab[1].hypot(lab[2]);
                let hue = if chroma < 0.0001 { f64::NAN } else { lab[2].atan2(lab[1]).to_degrees() };
                [lab[0], chroma, hue]
            }
            ColorSpace::Rgb => [c[0], c[1], c[2]],
        }
    }

    fn from_space(v: [f64; 3], space: ColorSpace) -> [f64; 3] {
        match space {
            ColorSpace::Hsl => hsl_to_srgb(v),
            ColorSpace::Oklab => oklab_to_srgb(v),
            ColorSpace::Oklch => {
                let rad = v[2].to_radians();
                oklab_to_srgb([v[0], v[1] * rad.cos(), v[1] * rad.sin()])
            }
            ColorSpace::Rgb => v,
        }
    }

    fn hue_sweep(from: [f64; 3], to: [f64; 3], idx: usize) -> (f64, f64) {
        let start = if from[idx].is_nan() { to[idx] } else { from[idx] };
        if start.is_nan() {
            return (0.0, 0.0);
        }
        let end = if to[idx].is_nan() { start } else { to[idx] };
        let mut sweep = end - start;
        while sweep > 180.0 {
            sweep -= 360.0;
        }
        while sweep <= -180.0 {
            sweep += 360.0;
        }
        (start, sweep)
    }

    pub(super) fn color_from_rgb_alpha(r: u8, g: u8, b: u8, alpha: f64) -> Color {
        if !alpha.is_finite() {
            return Color::TRANSPARENT;
        }
        let quantized = ((alpha.clamp(0.0, 1.0) * 10000.0).round() / 10000.0) as f32;
        let a = (quantized.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color::rgba(r, g, b, a)
    }

    fn filled_stop(stops: &[[f64; 4]], idx: usize) -> [f64; 4] {
        let c = stops[idx];
        if c[3] > 0.0 {
            return c;
        }
        for dist in 1..stops.len() {
            if let Some(prev) = idx.checked_sub(dist).and_then(|j| stops.get(j))
                && prev[3] > 0.0
            {
                return [prev[0], prev[1], prev[2], 0.0];
            }
            if let Some(next) = stops.get(idx + dist)
                && next[3] > 0.0
            {
                return [next[0], next[1], next[2], 0.0];
            }
        }
        c
    }

    pub fn eval_color_spec(input: f64, spec: &ColorSpec) -> Color {
        let stops = &spec.rgba_stops;
        let easing = spec.easing.as_deref();
        let all_opaque = stops.iter().all(|c| (c[3] - 1.0).abs() == 0.0);
        let alpha = if all_opaque {
            1.0
        } else {
            eval_interpolate_indexed(
                input,
                &spec.input_range,
                easing,
                spec.extrapolate_left,
                spec.extrapolate_right,
                spec.posterize,
                |i| stops[i][3],
            )
            .clamp(0.0, 1.0)
        };
        if spec.space == ColorSpace::Rgb {
            if alpha == 0.0 {
                return Color::TRANSPARENT;
            }
            let r = (eval_interpolate_indexed(
                input,
                &spec.input_range,
                easing,
                spec.extrapolate_left,
                spec.extrapolate_right,
                spec.posterize,
                |i| stops[i][0] * stops[i][3],
            ) / alpha)
                .clamp(0.0, 255.0)
                .round() as u8;
            let g = (eval_interpolate_indexed(
                input,
                &spec.input_range,
                easing,
                spec.extrapolate_left,
                spec.extrapolate_right,
                spec.posterize,
                |i| stops[i][1] * stops[i][3],
            ) / alpha)
                .clamp(0.0, 255.0)
                .round() as u8;
            let b = (eval_interpolate_indexed(
                input,
                &spec.input_range,
                easing,
                spec.extrapolate_left,
                spec.extrapolate_right,
                spec.posterize,
                |i| stops[i][2] * stops[i][3],
            ) / alpha)
                .clamp(0.0, 255.0)
                .round() as u8;
            return color_from_rgb_alpha(r, g, b, alpha);
        }

        let range_len = spec.input_range.len();
        let first = spec.input_range[0];
        let last = spec.input_range[range_len - 1];
        let mut at = input;
        let mut seg = 0usize;
        let progress = if at < first && spec.extrapolate_left == Extrapolate::Clamp {
            0.0
        } else if at > last && spec.extrapolate_right == Extrapolate::Clamp {
            seg = range_len - 2;
            1.0
        } else {
            if (at < first && spec.extrapolate_left == Extrapolate::Wrap)
                || (at > last && spec.extrapolate_right == Extrapolate::Wrap)
            {
                at = wrapped(at, first, last);
            }
            if at >= first && at <= last {
                while seg < range_len - 2 && at >= spec.input_range[seg + 1] {
                    seg += 1;
                }
            } else if at > last {
                seg = range_len - 2;
            }
            let a = spec.input_range[seg];
            let b = spec.input_range[seg + 1];
            let mut p = (at - a) / (b - a);
            if let Some(ease) = easing.and_then(|list| list.get(seg).copied().flatten()) {
                p = ease.eval(p);
            }
            if let Some(steps) = spec.posterize {
                p = ((p * f64::from(steps) + 1e-9).floor()) / f64::from(steps);
            }
            p
        };
        let from = to_space(filled_stop(stops, seg), spec.space);
        let to = to_space(filled_stop(stops, seg + 1), spec.space);
        let (v0, v1, v2) = match spec.space {
            ColorSpace::Oklab => (
                from[0] + (to[0] - from[0]) * progress,
                from[1] + (to[1] - from[1]) * progress,
                from[2] + (to[2] - from[2]) * progress,
            ),
            ColorSpace::Hsl => {
                let (h0, hs) = hue_sweep(from, to, 0);
                (h0 + hs * progress, from[1] + (to[1] - from[1]) * progress, from[2] + (to[2] - from[2]) * progress)
            }
            ColorSpace::Oklch => {
                let (h0, hs) = hue_sweep(from, to, 2);
                (from[0] + (to[0] - from[0]) * progress, from[1] + (to[1] - from[1]) * progress, h0 + hs * progress)
            }
            ColorSpace::Rgb => unreachable!(),
        };
        let rgb = from_space([v0, v1, v2], spec.space);
        let r = (rgb[0] * 255.0).clamp(0.0, 255.0).round() as u8;
        let g = (rgb[1] * 255.0).clamp(0.0, 255.0).round() as u8;
        let b = (rgb[2] * 255.0).clamp(0.0, 255.0).round() as u8;
        color_from_rgb_alpha(r, g, b, alpha)
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BinOp {
        Add,
        Sub,
        Mul,
        Div,
        Rem,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum MathOp {
        Sin,
        Cos,
        Tan,
        Abs,
        Floor,
        Ceil,
        Round,
        Sqrt,
        Min,
        Max,
        Pow,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum ScalarExpr {
        Frame,
        Fps,
        DurationInFrames,
        Width,
        Height,
        Const(f64),
        Neg(Box<ScalarExpr>),
        Bin(BinOp, Box<ScalarExpr>, Box<ScalarExpr>),
        Math(MathOp, Vec<ScalarExpr>),
        Interpolate { input: Box<ScalarExpr>, spec: InterpolateSpec },
        Spring { frame: Box<ScalarExpr>, fps: Option<Box<ScalarExpr>>, params: SpringParams },
        AtMountZero(Box<ScalarExpr>),
    }

    impl ScalarExpr {
        pub fn eval(&self, frame: f64, meta: &CompositionMeta) -> f64 {
            match self {
                Self::Frame => frame,
                Self::Fps => meta.fps,
                Self::DurationInFrames => f64::from(meta.duration_in_frames),
                Self::Width => f64::from(meta.width),
                Self::Height => f64::from(meta.height),
                Self::Const(v) => *v,
                Self::AtMountZero(inner) => inner.eval(0.0, meta),
                Self::Neg(inner) => -inner.eval(frame, meta),
                Self::Bin(op, lhs, rhs) => {
                    let l = lhs.eval(frame, meta);
                    let r = rhs.eval(frame, meta);
                    match op {
                        BinOp::Add => l + r,
                        BinOp::Sub => l - r,
                        BinOp::Mul => l * r,
                        BinOp::Div => l / r,
                        BinOp::Rem => l % r,
                    }
                }
                Self::Math(op, args) => match op {
                    MathOp::Sin => args[0].eval(frame, meta).sin(),
                    MathOp::Cos => args[0].eval(frame, meta).cos(),
                    MathOp::Tan => args[0].eval(frame, meta).tan(),
                    MathOp::Abs => args[0].eval(frame, meta).abs(),
                    MathOp::Floor => args[0].eval(frame, meta).floor(),
                    MathOp::Ceil => args[0].eval(frame, meta).ceil(),
                    MathOp::Round => js_math_round(args[0].eval(frame, meta)),
                    MathOp::Sqrt => args[0].eval(frame, meta).sqrt(),
                    MathOp::Min => args.iter().map(|a| a.eval(frame, meta)).fold(f64::INFINITY, f64::min),
                    MathOp::Max => args.iter().map(|a| a.eval(frame, meta)).fold(f64::NEG_INFINITY, f64::max),
                    MathOp::Pow => args[0].eval(frame, meta).powf(args[1].eval(frame, meta)),
                },
                Self::Interpolate { input, spec } => eval_interpolate(input.eval(frame, meta), spec),
                Self::Spring { frame: f_expr, fps, params } => {
                    let f = f_expr.eval(frame, meta);
                    let resolved_fps = fps.as_ref().map_or(meta.fps, |e| e.eval(frame, meta));
                    eval_spring(f, resolved_fps, params)
                }
            }
        }

        fn depends_on_frame(&self) -> bool {
            match self {
                Self::Frame => true,
                Self::Fps | Self::DurationInFrames | Self::Width | Self::Height | Self::Const(_) => false,
                Self::Neg(inner) => inner.depends_on_frame(),
                Self::Bin(_, l, r) => l.depends_on_frame() || r.depends_on_frame(),
                Self::Math(_, args) => args.iter().any(Self::depends_on_frame),
                Self::Interpolate { input, .. } => input.depends_on_frame(),
                Self::Spring { frame, fps, .. } => {
                    frame.depends_on_frame() || fps.as_ref().is_some_and(|e| e.depends_on_frame())
                }
                Self::AtMountZero(_) => false,
            }
        }
    }

    fn js_math_round(v: f64) -> f64 {
        (v + 0.5).floor()
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum ColorExpr {
        Interpolate { input: Box<ScalarExpr>, spec: ColorSpec },
        AtMountZero(Box<ColorExpr>),
    }

    impl ColorExpr {
        pub fn eval(&self, frame: f64, meta: &CompositionMeta) -> Color {
            match self {
                Self::Interpolate { input, spec } => eval_color_spec(input.eval(frame, meta), spec),
                Self::AtMountZero(inner) => inner.eval(0.0, meta),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ElementTrack {
        pub opacity: Option<ScalarExpr>,
        pub border_radius: Option<ScalarExpr>,
        pub background_color: Option<ColorExpr>,
        pub transform_ops: Option<Vec<(TransformKind, ScalarExpr)>>,
    }

    impl ElementTrack {
        fn apply_to(&self, base: &ViewStyle, frame: f64, meta: &CompositionMeta) -> Box<ViewStyle> {
            let mut style = base.clone();
            if let Some(expr) = &self.opacity {
                style.opacity = (expr.eval(frame, meta) as f32).clamp(0.0, 1.0);
            }
            if let Some(expr) = &self.border_radius {
                let v = expr.eval(frame, meta);
                style.border_radius = Points(if v.is_finite() && v >= 0.0 { v as f32 } else { 0.0 });
            }
            if let Some(expr) = &self.background_color {
                style.background_color = expr.eval(frame, meta);
            }
            if let Some(ops) = &self.transform_ops {
                let mut t = Transform::IDENTITY;
                for (kind, expr) in ops {
                    let _ = t.push(*kind, expr.eval(frame, meta) as f32);
                }
                style.transform = t;
            }
            Box::new(style)
        }
    }

    #[derive(Debug, Clone)]
    enum VarBinding {
        FrameFn,
        Fps,
        DurationInFrames,
        Width,
        Height,
        Scalar(ScalarExpr),
        ScalarFn(ScalarExpr),
        Color(ColorExpr),
        ColorFn(ColorExpr),
        StyleTrack(Box<ElementTrack>),
    }

    fn base_ident(name: &str) -> &str {
        name.split('$').next().unwrap_or(name)
    }

    struct InterpOpts {
        easing: Option<Vec<Option<EasingCurve>>>,
        left: Extrapolate,
        right: Extrapolate,
        posterize: Option<u32>,
        space: Option<ColorSpace>,
    }

    struct Extractor<'b> {
        imports: &'b BundleImports,
        local_decls: &'b FxHashSet<String>,
        scopes: Vec<FxHashMap<String, VarBinding>>,
        tracks: Vec<ElementTrack>,
        unhandled_dynamic: bool,
    }

    impl<'b> Extractor<'b> {
        fn new(imports: &'b BundleImports, local_decls: &'b FxHashSet<String>) -> Self {
            Self {
                imports,
                local_decls,
                scopes: vec![FxHashMap::default()],
                tracks: Vec::new(),
                unhandled_dynamic: false,
            }
        }

        fn lookup(&self, name: &str) -> Option<&VarBinding> {
            self.scopes.iter().rev().find_map(|s| s.get(name))
        }

        fn bind(&mut self, name: String, value: VarBinding) {
            if let Some(top) = self.scopes.last_mut() {
                top.insert(name, value);
            }
        }

        fn is_frame_expr(expr: &oxc::ast::ast::Expression<'_>, env: &Self) -> bool {
            use oxc::ast::ast::Expression;
            match expr {
                Expression::CallExpression(call) => {
                    if let Expression::Identifier(id) = &call.callee {
                        let name = id.name.as_str();
                        if base_ident(name) == "useCurrentFrame" {
                            return true;
                        }
                        if matches!(env.lookup(name), Some(VarBinding::FrameFn)) {
                            return true;
                        }
                    }
                    if let Expression::CallExpression(inner) = &call.callee
                        && let Expression::Identifier(id) = &inner.callee
                        && base_ident(id.name.as_str()) == "useCurrentFrame"
                    {
                        return true;
                    }
                    false
                }
                Expression::ParenthesizedExpression(p) => Self::is_frame_expr(&p.expression, env),
                _ => false,
            }
        }

        fn extract_const_number(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<f64> {
            self.extract_scalar(expr).and_then(|e| match e {
                ScalarExpr::Const(v) => Some(v),
                _ => None,
            })
        }

        fn extract_number_array(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<Vec<f64>> {
            let oxc::ast::ast::Expression::ArrayExpression(arr) = expr else {
                return None;
            };
            let mut out = Vec::with_capacity(arr.elements.len());
            for el in &arr.elements {
                let expr = el.as_expression()?;
                out.push(self.extract_const_number(expr)?);
            }
            Some(out)
        }

        fn extract_string_array(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<Vec<[f64; 4]>> {
            let oxc::ast::ast::Expression::ArrayExpression(arr) = expr else {
                return None;
            };
            let mut out = Vec::with_capacity(arr.elements.len());
            for el in &arr.elements {
                let oxc::ast::ast::Expression::StringLiteral(lit) = el.as_expression()? else {
                    return None;
                };
                let c = Color::parse(lit.value.as_str())?;
                let [r, g, b, a] = c.0.to_be_bytes();
                out.push([f64::from(r), f64::from(g), f64::from(b), f64::from(a) / 255.0]);
            }
            Some(out)
        }

        fn extract_easing(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<EasingCurve> {
            use oxc::ast::ast::Expression;
            match expr {
                Expression::ParenthesizedExpression(p) => self.extract_easing(&p.expression),
                Expression::StaticMemberExpression(member) => {
                    if let Expression::Identifier(obj) = &member.object
                        && base_ident(obj.name.as_str()) == "Easing"
                    {
                        let kind = match member.property.name.as_str() {
                            "linear" => EaseKind::Linear,
                            "quad" => EaseKind::Quad,
                            "cubic" => EaseKind::Cubic,
                            "sin" => EaseKind::Sin,
                            "exp" => EaseKind::Exp,
                            "circle" => EaseKind::Circle,
                            "quart" => EaseKind::Quart,
                            "quint" => EaseKind::Quint,
                            "bounce" => EaseKind::Bounce,
                            _ => return None,
                        };
                        return Some(EasingCurve { dir: EaseDir::In, kind });
                    }
                    None
                }
                Expression::CallExpression(call) => {
                    let Expression::StaticMemberExpression(member) = &call.callee else {
                        return None;
                    };
                    let Expression::Identifier(obj) = &member.object else {
                        return None;
                    };
                    if base_ident(obj.name.as_str()) != "Easing" {
                        return None;
                    }
                    match member.property.name.as_str() {
                        "in" | "out" | "inOut" => {
                            let arg = call.arguments.first()?.as_expression()?;
                            let inner = self.extract_easing(arg)?;
                            let dir = match member.property.name.as_str() {
                                "in" => EaseDir::In,
                                "out" => EaseDir::Out,
                                _ => EaseDir::InOut,
                            };
                            Some(EasingCurve { dir, kind: inner.kind })
                        }
                        "back" => {
                            let s = match call.arguments.first().and_then(|a| a.as_expression()) {
                                Some(e) => self.extract_const_number(e)?,
                                None => 1.70158,
                            };
                            Some(EasingCurve { dir: EaseDir::In, kind: EaseKind::Back(s) })
                        }
                        "elastic" => {
                            let b = match call.arguments.first().and_then(|a| a.as_expression()) {
                                Some(e) => self.extract_const_number(e)?,
                                None => 1.0,
                            };
                            Some(EasingCurve { dir: EaseDir::In, kind: EaseKind::Elastic(b) })
                        }
                        "steps" => {
                            let n = self.extract_const_number(call.arguments.first()?.as_expression()?)?;
                            if n < 1.0 || n.fract() != 0.0 {
                                return None;
                            }
                            Some(EasingCurve { dir: EaseDir::In, kind: EaseKind::Steps(n as u32) })
                        }
                        "bezier" => {
                            if call.arguments.len() != 4 {
                                return None;
                            }
                            let x1 = self.extract_const_number(call.arguments[0].as_expression()?)?;
                            let y1 = self.extract_const_number(call.arguments[1].as_expression()?)?;
                            let x2 = self.extract_const_number(call.arguments[2].as_expression()?)?;
                            let y2 = self.extract_const_number(call.arguments[3].as_expression()?)?;
                            if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                                return None;
                            }
                            Some(EasingCurve { dir: EaseDir::In, kind: EaseKind::CubicBezier { x1, y1, x2, y2 } })
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        }

        fn parse_extrapolate(expr: &oxc::ast::ast::Expression<'_>) -> Option<Extrapolate> {
            let oxc::ast::ast::Expression::StringLiteral(s) = expr else {
                return None;
            };
            match s.value.as_str() {
                "clamp" => Some(Extrapolate::Clamp),
                "extend" => Some(Extrapolate::Extend),
                "identity" => Some(Extrapolate::Identity),
                "wrap" => Some(Extrapolate::Wrap),
                _ => None,
            }
        }

        fn parse_interp_opts(
            &self,
            obj: &oxc::ast::ast::ObjectExpression<'_>,
            segments: usize,
            allow_identity: bool,
        ) -> Option<InterpOpts> {
            let mut easing = None;
            let mut left = Extrapolate::Extend;
            let mut right = Extrapolate::Extend;
            let mut posterize = None;
            let mut space = None;
            for prop in &obj.properties {
                let oxc::ast::ast::ObjectPropertyKind::ObjectProperty(p) = prop else {
                    return None;
                };
                if p.computed {
                    return None;
                }
                let key = match &p.key {
                    oxc::ast::ast::PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                    oxc::ast::ast::PropertyKey::StringLiteral(lit) => lit.value.as_str(),
                    _ => return None,
                };
                match key {
                    "easing" => {
                        if let oxc::ast::ast::Expression::ArrayExpression(arr) = &p.value {
                            if arr.elements.len() != segments {
                                return None;
                            }
                            let mut curves = Vec::with_capacity(segments);
                            for el in &arr.elements {
                                curves.push(Some(self.extract_easing(el.as_expression()?)?));
                            }
                            easing = Some(curves);
                        } else {
                            let c = self.extract_easing(&p.value)?;
                            easing = Some(vec![Some(c); segments]);
                        }
                    }
                    "extrapolateLeft" => {
                        let ex = Self::parse_extrapolate(&p.value)?;
                        if !allow_identity && ex == Extrapolate::Identity {
                            return None;
                        }
                        left = ex;
                    }
                    "extrapolateRight" => {
                        let ex = Self::parse_extrapolate(&p.value)?;
                        if !allow_identity && ex == Extrapolate::Identity {
                            return None;
                        }
                        right = ex;
                    }
                    "posterize" => {
                        let n = self.extract_const_number(&p.value)?;
                        if n < 1.0 || n.fract() != 0.0 {
                            return None;
                        }
                        posterize = Some(n as u32);
                    }
                    "space" => {
                        let oxc::ast::ast::Expression::StringLiteral(lit) = &p.value else {
                            return None;
                        };
                        space = Some(match lit.value.as_str() {
                            "rgb" => ColorSpace::Rgb,
                            "oklab" => ColorSpace::Oklab,
                            "oklch" => ColorSpace::Oklch,
                            "hsl" => ColorSpace::Hsl,
                            _ => return None,
                        });
                    }
                    _ => return None,
                }
            }
            Some(InterpOpts { easing, left, right, posterize, space })
        }

        fn extract_scalar(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<ScalarExpr> {
            use oxc::ast::ast::{BinaryOperator, Expression, UnaryOperator};
            if Self::is_frame_expr(expr, self) {
                return Some(ScalarExpr::Frame);
            }
            match expr {
                Expression::ParenthesizedExpression(p) => self.extract_scalar(&p.expression),
                Expression::NumericLiteral(n) if n.value.is_finite() => Some(ScalarExpr::Const(n.value)),
                Expression::Identifier(id) => match self.lookup(id.name.as_str())? {
                    VarBinding::Fps => Some(ScalarExpr::Fps),
                    VarBinding::DurationInFrames => Some(ScalarExpr::DurationInFrames),
                    VarBinding::Width => Some(ScalarExpr::Width),
                    VarBinding::Height => Some(ScalarExpr::Height),
                    VarBinding::Scalar(s) => Some(s.clone()),
                    _ => None,
                },
                Expression::UnaryExpression(u) => match u.operator {
                    UnaryOperator::UnaryNegation => Some(ScalarExpr::Neg(Box::new(self.extract_scalar(&u.argument)?))),
                    UnaryOperator::UnaryPlus => self.extract_scalar(&u.argument),
                    _ => None,
                },
                Expression::BinaryExpression(b) => {
                    let op = match b.operator {
                        BinaryOperator::Addition => BinOp::Add,
                        BinaryOperator::Subtraction => BinOp::Sub,
                        BinaryOperator::Multiplication => BinOp::Mul,
                        BinaryOperator::Division => BinOp::Div,
                        BinaryOperator::Remainder => BinOp::Rem,
                        _ => return None,
                    };
                    Some(ScalarExpr::Bin(
                        op,
                        Box::new(self.extract_scalar(&b.left)?),
                        Box::new(self.extract_scalar(&b.right)?),
                    ))
                }
                Expression::CallExpression(call) => {
                    if let Expression::StaticMemberExpression(member) = &call.callee
                        && let Expression::Identifier(obj) = &member.object
                        && obj.name.as_str() == "Math"
                    {
                        let op = match member.property.name.as_str() {
                            "sin" => MathOp::Sin,
                            "cos" => MathOp::Cos,
                            "tan" => MathOp::Tan,
                            "abs" => MathOp::Abs,
                            "floor" => MathOp::Floor,
                            "ceil" => MathOp::Ceil,
                            "round" => MathOp::Round,
                            "sqrt" => MathOp::Sqrt,
                            "min" => MathOp::Min,
                            "max" => MathOp::Max,
                            "pow" => MathOp::Pow,
                            _ => return None,
                        };
                        let expected_args = match op {
                            MathOp::Min | MathOp::Max => 1..=16,
                            MathOp::Pow => 2..=2,
                            _ => 1..=1,
                        };
                        if !expected_args.contains(&call.arguments.len()) {
                            return None;
                        }
                        let mut args = Vec::with_capacity(call.arguments.len());
                        for a in &call.arguments {
                            args.push(self.extract_scalar(a.as_expression()?)?);
                        }
                        return Some(ScalarExpr::Math(op, args));
                    }
                    let Expression::Identifier(callee) = &call.callee else {
                        return None;
                    };
                    if call.arguments.is_empty()
                        && let Some(VarBinding::ScalarFn(s)) = self.lookup(callee.name.as_str())
                    {
                        return Some(s.clone());
                    }
                    match base_ident(callee.name.as_str()) {
                        "interpolate" => {
                            if !(3..=4).contains(&call.arguments.len()) {
                                return None;
                            }
                            let input = self.extract_scalar(call.arguments[0].as_expression()?)?;
                            let input_range = self.extract_number_array(call.arguments[1].as_expression()?)?;
                            let output_range = self.extract_number_array(call.arguments[2].as_expression()?)?;
                            if input_range.len() < 2 || input_range.len() != output_range.len() {
                                return None;
                            }
                            for i in 1..input_range.len() {
                                if input_range[i].partial_cmp(&input_range[i - 1]) != Some(std::cmp::Ordering::Greater)
                                {
                                    return None;
                                }
                            }
                            let (easing, left, right, posterize) = if let Some(arg) = call.arguments.get(3) {
                                let Expression::ObjectExpression(obj) = arg.as_expression()? else {
                                    return None;
                                };
                                let opts = self.parse_interp_opts(obj, input_range.len() - 1, true)?;
                                if opts.space.is_some() {
                                    return None;
                                }
                                (opts.easing, opts.left, opts.right, opts.posterize)
                            } else {
                                (None, Extrapolate::Extend, Extrapolate::Extend, None)
                            };
                            Some(ScalarExpr::Interpolate {
                                input: Box::new(input),
                                spec: InterpolateSpec {
                                    input_range,
                                    output_range,
                                    easing,
                                    extrapolate_left: left,
                                    extrapolate_right: right,
                                    posterize,
                                },
                            })
                        }
                        "spring" => {
                            if call.arguments.len() != 1 {
                                return None;
                            }
                            let Expression::ObjectExpression(obj) = call.arguments[0].as_expression()? else {
                                return None;
                            };
                            let mut frame_expr = None;
                            let mut fps_expr = None;
                            let mut params = SpringParams::default();
                            for prop in &obj.properties {
                                let oxc::ast::ast::ObjectPropertyKind::ObjectProperty(p) = prop else {
                                    return None;
                                };
                                let key = match &p.key {
                                    oxc::ast::ast::PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                                    oxc::ast::ast::PropertyKey::StringLiteral(lit) => lit.value.as_str(),
                                    _ => return None,
                                };
                                match key {
                                    "frame" => frame_expr = Some(self.extract_scalar(&p.value)?),
                                    "fps" => fps_expr = Some(Box::new(self.extract_scalar(&p.value)?)),
                                    "from" => params.from = self.extract_const_number(&p.value)?,
                                    "to" => params.to = self.extract_const_number(&p.value)?,
                                    "delay" => params.delay = self.extract_const_number(&p.value)?,
                                    "velocity" => params.velocity = self.extract_const_number(&p.value)?,
                                    "durationInFrames" => {
                                        let d = self.extract_const_number(&p.value)?;
                                        if d <= 0.0 {
                                            return None;
                                        }
                                        params.duration_in_frames = Some(d);
                                    }
                                    "reverse" => {
                                        let Expression::BooleanLiteral(b) = &p.value else { return None };
                                        params.reverse = b.value;
                                    }
                                    "durationRestThreshold" => {
                                        let r = self.extract_const_number(&p.value)?;
                                        if !(r > 0.0 && r < 1.0) {
                                            return None;
                                        }
                                        params.rest_threshold = r;
                                    }
                                    "config" => {
                                        let Expression::ObjectExpression(cfg) = &p.value else { return None };
                                        for cprop in &cfg.properties {
                                            let oxc::ast::ast::ObjectPropertyKind::ObjectProperty(cp) = cprop else {
                                                return None;
                                            };
                                            let ck = match &cp.key {
                                                oxc::ast::ast::PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                                                _ => return None,
                                            };
                                            match ck {
                                                "mass" => {
                                                    let v = self.extract_const_number(&cp.value)?;
                                                    if v <= 0.0 {
                                                        return None;
                                                    }
                                                    params.mass = v;
                                                }
                                                "stiffness" => {
                                                    let v = self.extract_const_number(&cp.value)?;
                                                    if v <= 0.0 {
                                                        return None;
                                                    }
                                                    params.stiffness = v;
                                                }
                                                "damping" => {
                                                    let v = self.extract_const_number(&cp.value)?;
                                                    if v < 0.0 {
                                                        return None;
                                                    }
                                                    params.damping = v;
                                                }
                                                "overshootClamping" => {
                                                    let Expression::BooleanLiteral(b) = &cp.value else {
                                                        return None;
                                                    };
                                                    params.overshoot_clamping = b.value;
                                                }
                                                _ => return None,
                                            }
                                        }
                                    }
                                    _ => return None,
                                }
                            }
                            params.precompute_settle();
                            Some(ScalarExpr::Spring { frame: Box::new(frame_expr?), fps: fps_expr, params })
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        }

        fn extract_color(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<ColorExpr> {
            use oxc::ast::ast::Expression;
            if let Expression::Identifier(id) = expr
                && let Some(VarBinding::Color(c)) = self.lookup(id.name.as_str())
            {
                return Some(c.clone());
            }
            let Expression::CallExpression(call) = expr else {
                return None;
            };
            let Expression::Identifier(callee) = &call.callee else {
                return None;
            };
            if call.arguments.is_empty()
                && let Some(VarBinding::ColorFn(c)) = self.lookup(callee.name.as_str())
            {
                return Some(c.clone());
            }
            if base_ident(callee.name.as_str()) != "interpolateColors" || !(3..=4).contains(&call.arguments.len()) {
                return None;
            }
            let input = self.extract_scalar(call.arguments[0].as_expression()?)?;
            let input_range = self.extract_number_array(call.arguments[1].as_expression()?)?;
            let rgba_stops = self.extract_string_array(call.arguments[2].as_expression()?)?;
            if input_range.len() < 2 || input_range.len() != rgba_stops.len() {
                return None;
            }
            for i in 1..input_range.len() {
                if input_range[i].partial_cmp(&input_range[i - 1]) != Some(std::cmp::Ordering::Greater) {
                    return None;
                }
            }
            let (easing, left, right, posterize, space) = if let Some(arg) = call.arguments.get(3) {
                let Expression::ObjectExpression(obj) = arg.as_expression()? else {
                    return None;
                };
                let opts = self.parse_interp_opts(obj, input_range.len() - 1, false)?;
                (opts.easing, opts.left, opts.right, opts.posterize, opts.space)
            } else {
                (None, Extrapolate::Extend, Extrapolate::Extend, None, None)
            };
            Some(ColorExpr::Interpolate {
                input: Box::new(input),
                spec: ColorSpec {
                    input_range,
                    rgba_stops,
                    space: space.unwrap_or(ColorSpace::Rgb),
                    easing,
                    extrapolate_left: left,
                    extrapolate_right: right,
                    posterize,
                },
            })
        }

        fn extract_angle_scalar(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<ScalarExpr> {
            use oxc::ast::ast::{BinaryOperator, Expression};
            if let Some(s) = self.extract_scalar(expr) {
                return Some(s);
            }
            match expr {
                Expression::TemplateLiteral(tpl)
                    if tpl.expressions.len() == 1
                        && tpl.quasis.len() == 2
                        && tpl.quasis[0].value.raw.is_empty()
                        && tpl.quasis[1].value.raw == "deg" =>
                {
                    self.extract_scalar(&tpl.expressions[0])
                }
                Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
                    if let Expression::StringLiteral(s) = &b.right
                        && s.value == "deg"
                    {
                        self.extract_scalar(&b.left)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }

        fn extract_style_track(&self, obj: &oxc::ast::ast::ObjectExpression<'_>) -> Option<ElementTrack> {
            let mut track =
                ElementTrack { opacity: None, border_radius: None, background_color: None, transform_ops: None };
            let mut has_dynamic = false;
            for prop in &obj.properties {
                let oxc::ast::ast::ObjectPropertyKind::ObjectProperty(p) = prop else {
                    return None;
                };
                if p.computed {
                    return None;
                }
                let key = match &p.key {
                    oxc::ast::ast::PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                    oxc::ast::ast::PropertyKey::StringLiteral(lit) => lit.value.as_str(),
                    _ => return None,
                };
                match key {
                    "opacity" => {
                        let expr = self.extract_scalar(&p.value)?;
                        if expr.depends_on_frame() {
                            has_dynamic = true;
                        }
                        track.opacity = Some(expr);
                    }
                    "borderRadius" => {
                        let expr = self.extract_scalar(&p.value)?;
                        if expr.depends_on_frame() {
                            has_dynamic = true;
                        }
                        track.border_radius = Some(expr);
                    }
                    "backgroundColor" => {
                        if let Some(color) = self.extract_color(&p.value) {
                            has_dynamic = true;
                            track.background_color = Some(color);
                        } else if !expr_is_static_literal(&p.value) {
                            return None;
                        }
                    }
                    "transform" => {
                        let oxc::ast::ast::Expression::ArrayExpression(arr) = &p.value else {
                            return None;
                        };
                        let mut ops = Vec::with_capacity(arr.elements.len());
                        for el in &arr.elements {
                            let oxc::ast::ast::Expression::ObjectExpression(item) = el.as_expression()? else {
                                return None;
                            };
                            if item.properties.len() != 1 {
                                return None;
                            }
                            let oxc::ast::ast::ObjectPropertyKind::ObjectProperty(tp) = &item.properties[0] else {
                                return None;
                            };
                            if tp.computed {
                                return None;
                            }
                            let tk = match &tp.key {
                                oxc::ast::ast::PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                                oxc::ast::ast::PropertyKey::StringLiteral(lit) => lit.value.as_str(),
                                _ => return None,
                            };
                            let kind = TransformKind::parse(tk)?;
                            let scalar = if kind.is_angle() {
                                self.extract_angle_scalar(&tp.value)?
                            } else {
                                self.extract_scalar(&tp.value)?
                            };
                            if scalar.depends_on_frame() {
                                has_dynamic = true;
                            }
                            ops.push((kind, scalar));
                        }
                        track.transform_ops = Some(ops);
                    }
                    _ => {
                        if !expr_is_static_literal(&p.value) {
                            return None;
                        }
                    }
                }
            }
            has_dynamic.then_some(track)
        }

        fn extract_return_style_object(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<ElementTrack> {
            use oxc::ast::ast::{Expression, Statement};
            match expr {
                Expression::ObjectExpression(obj) => self.extract_style_track(obj),
                Expression::ArrowFunctionExpression(arrow) => {
                    if !arrow.params.items.is_empty() {
                        return None;
                    }
                    if let Some(expr) = arrow.get_expression() {
                        return self.extract_style_track_expr(expr);
                    }
                    if let Some(body) = arrow.get_function_body()
                        && body.statements.len() == 1
                        && let Statement::ReturnStatement(ret) = &body.statements[0]
                        && let Some(arg) = &ret.argument
                    {
                        return self.extract_style_track_expr(arg);
                    }
                    None
                }
                Expression::FunctionExpression(func) => {
                    if !func.params.items.is_empty() {
                        return None;
                    }
                    let body = func.body.as_ref()?;
                    if body.statements.len() == 1
                        && let Statement::ReturnStatement(ret) = &body.statements[0]
                        && let Some(arg) = &ret.argument
                    {
                        return self.extract_style_track_expr(arg);
                    }
                    None
                }
                Expression::Identifier(id) => match self.lookup(id.name.as_str())? {
                    VarBinding::StyleTrack(track) => Some((**track).clone()),
                    _ => None,
                },
                _ => None,
            }
        }

        fn extract_style_track_expr(&self, expr: &oxc::ast::ast::Expression<'_>) -> Option<ElementTrack> {
            match expr {
                oxc::ast::ast::Expression::ObjectExpression(obj) => self.extract_style_track(obj),
                oxc::ast::ast::Expression::ParenthesizedExpression(p) => self.extract_style_track_expr(&p.expression),
                _ => None,
            }
        }

        fn record_declarator(&mut self, declarator: &oxc::ast::ast::VariableDeclarator<'_>) -> bool {
            let Some(init) = &declarator.init else {
                return false;
            };
            if let oxc::ast::ast::BindingPattern::BindingIdentifier(id) = &declarator.id {
                let name = id.name.as_str().to_owned();
                if let oxc::ast::ast::Expression::CallExpression(call) = init
                    && let oxc::ast::ast::Expression::Identifier(callee) = &call.callee
                    && base_ident(callee.name.as_str()) == "useCurrentFrame"
                {
                    self.bind(name, VarBinding::FrameFn);
                    return true;
                }
                if let Some(track) = self.extract_return_style_object(init) {
                    self.bind(name, VarBinding::StyleTrack(Box::new(track)));
                    return true;
                }
                if let oxc::ast::ast::Expression::ArrowFunctionExpression(arrow) = init
                    && arrow.params.items.is_empty()
                    && let Some(body_expr) = arrow.get_expression()
                {
                    if let Some(color) = self.extract_color(body_expr) {
                        self.bind(name, VarBinding::ColorFn(color));
                        return true;
                    }
                    if let Some(scalar) = self.extract_scalar(body_expr) {
                        self.bind(name, VarBinding::ScalarFn(scalar));
                        return true;
                    }
                }
                if Self::is_frame_expr(init, self) {
                    self.bind(name, VarBinding::Scalar(ScalarExpr::Const(0.0)));
                    return true;
                }
                if let Some(color) = self.extract_color(init) {
                    self.bind(name, VarBinding::Color(ColorExpr::AtMountZero(Box::new(color))));
                    return true;
                }
                if let Some(scalar) = self.extract_scalar(init) {
                    let frozen =
                        if scalar.depends_on_frame() { ScalarExpr::AtMountZero(Box::new(scalar)) } else { scalar };
                    self.bind(name, VarBinding::Scalar(frozen));
                    return true;
                }
            } else if let oxc::ast::ast::BindingPattern::ObjectPattern(pat) = &declarator.id
                && let oxc::ast::ast::Expression::CallExpression(call) = init
                && let oxc::ast::ast::Expression::Identifier(callee) = &call.callee
                && base_ident(callee.name.as_str()) == "useVideoConfig"
            {
                for prop in &pat.properties {
                    let key_name = match &prop.key {
                        oxc::ast::ast::PropertyKey::StaticIdentifier(k) => k.name.as_str(),
                        _ => continue,
                    };
                    let oxc::ast::ast::BindingPattern::BindingIdentifier(target) = &prop.value else {
                        return false;
                    };
                    let binding = match key_name {
                        "fps" => VarBinding::Fps,
                        "durationInFrames" => VarBinding::DurationInFrames,
                        "width" => VarBinding::Width,
                        "height" => VarBinding::Height,
                        _ => continue,
                    };
                    self.bind(target.name.as_str().to_owned(), binding);
                }
                return true;
            }
            false
        }
    }

    impl<'a> oxc::ast_visit::Visit<'a> for Extractor<'_> {
        fn visit_if_statement(&mut self, _it: &oxc::ast::ast::IfStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_conditional_expression(&mut self, _it: &oxc::ast::ast::ConditionalExpression<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_switch_statement(&mut self, _it: &oxc::ast::ast::SwitchStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_for_statement(&mut self, _it: &oxc::ast::ast::ForStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_while_statement(&mut self, _it: &oxc::ast::ast::WhileStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_do_while_statement(&mut self, _it: &oxc::ast::ast::DoWhileStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_spread_element(&mut self, _it: &oxc::ast::ast::SpreadElement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_new_expression(&mut self, _it: &oxc::ast::ast::NewExpression<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_await_expression(&mut self, _it: &oxc::ast::ast::AwaitExpression<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_yield_expression(&mut self, _it: &oxc::ast::ast::YieldExpression<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_try_statement(&mut self, _it: &oxc::ast::ast::TryStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_throw_statement(&mut self, _it: &oxc::ast::ast::ThrowStatement<'a>) {
            self.unhandled_dynamic = true;
        }

        fn visit_variable_declarator(&mut self, it: &oxc::ast::ast::VariableDeclarator<'a>) {
            if !self.unhandled_dynamic && !self.record_declarator(it) {
                oxc::ast_visit::walk::walk_variable_declarator(self, it);
            }
        }

        fn visit_function(&mut self, it: &oxc::ast::ast::Function<'a>, flags: oxc::syntax::scope::ScopeFlags) {
            self.scopes.push(FxHashMap::default());
            oxc::ast_visit::walk::walk_function(self, it, flags);
            self.scopes.pop();
        }

        fn visit_arrow_function_expression(&mut self, it: &oxc::ast::ast::ArrowFunctionExpression<'a>) {
            self.scopes.push(FxHashMap::default());
            oxc::ast_visit::walk::walk_arrow_function_expression(self, it);
            self.scopes.pop();
        }

        fn visit_object_property(&mut self, it: &oxc::ast::ast::ObjectProperty<'a>) {
            if self.unhandled_dynamic {
                return;
            }
            if it.computed {
                self.unhandled_dynamic = true;
                return;
            }
            oxc::ast_visit::walk::walk_object_property(self, it);
        }

        fn visit_call_expression(&mut self, it: &oxc::ast::ast::CallExpression<'a>) {
            use oxc::ast::ast::Expression;
            if self.unhandled_dynamic {
                return;
            }
            if is_zero_arg_iife(it) {
                oxc::ast_visit::walk::walk_expression(self, &it.callee);
                return;
            }
            let Expression::Identifier(callee) = &it.callee else {
                self.unhandled_dynamic = true;
                return;
            };
            let name = callee.name.as_str();
            if self.imports.is_nsh_mount(name) {
                for arg in &it.arguments {
                    oxc::ast_visit::walk::walk_argument(self, arg);
                }
                return;
            }
            let Some(helper) = self.imports.rt_helper(name) else {
                self.unhandled_dynamic = true;
                return;
            };
            match helper {
                "element" => {
                    let is_view = it.arguments.len() == 1
                        && matches!(
                            it.arguments[0].as_expression(),
                            Some(Expression::StringLiteral(tag)) if tag.value.as_str() == "view"
                        );
                    if !is_view {
                        self.unhandled_dynamic = true;
                    }
                }
                "template" => {
                    let is_pure_view =
                        it.arguments.len() == 1 && it.arguments[0].as_expression().is_some_and(is_pure_view_template);
                    if !is_pure_view {
                        self.unhandled_dynamic = true;
                    }
                }
                "clone" => {
                    if it.arguments.len() != 1
                        || !matches!(it.arguments[0].as_expression(), Some(Expression::Identifier(_)))
                    {
                        self.unhandled_dynamic = true;
                    }
                }
                "append" => {
                    if it.arguments.len() != 2 {
                        self.unhandled_dynamic = true;
                        return;
                    }
                    for arg in &it.arguments {
                        oxc::ast_visit::walk::walk_argument(self, arg);
                    }
                }
                "insert" => {
                    if !(2..=3).contains(&it.arguments.len()) {
                        self.unhandled_dynamic = true;
                        return;
                    }
                    if matches!(
                        it.arguments[1].as_expression(),
                        Some(Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_))
                    ) {
                        self.unhandled_dynamic = true;
                        return;
                    }
                    for arg in &it.arguments {
                        oxc::ast_visit::walk::walk_argument(self, arg);
                    }
                }
                "prop" => {
                    if it.arguments.len() != 3 {
                        self.unhandled_dynamic = true;
                        return;
                    }
                    let Some(Expression::StringLiteral(prop)) = it.arguments[1].as_expression() else {
                        self.unhandled_dynamic = true;
                        return;
                    };
                    let Some(val) = it.arguments[2].as_expression() else {
                        self.unhandled_dynamic = true;
                        return;
                    };
                    match prop.value.as_str() {
                        "style" => {
                            if let Some(track) = self.extract_return_style_object(val) {
                                self.tracks.push(track);
                            } else if !is_static_style_expr(val) {
                                self.unhandled_dynamic = true;
                                return;
                            }
                        }
                        "id" | "key" | "testID" if expr_is_static_literal(val) => {}
                        _ => {
                            self.unhandled_dynamic = true;
                            return;
                        }
                    }
                    oxc::ast_visit::walk::walk_argument(self, &it.arguments[0]);
                }
                "bindProp" => {
                    if it.arguments.len() == 3
                        && let Some(Expression::StringLiteral(prop)) = it.arguments[1].as_expression()
                        && prop.value.as_str() == "style"
                        && let Some(expr) = it.arguments[2].as_expression()
                        && let Some(track) = self.extract_return_style_object(expr)
                    {
                        self.tracks.push(track);
                        oxc::ast_visit::walk::walk_argument(self, &it.arguments[0]);
                        return;
                    }
                    self.unhandled_dynamic = true;
                }
                "component" => {
                    self.visit_component_call(it);
                }
                _ => {
                    self.unhandled_dynamic = true;
                }
            }
        }

        fn visit_assignment_expression(&mut self, it: &oxc::ast::ast::AssignmentExpression<'a>) {
            if !self.unhandled_dynamic
                && let oxc::ast::ast::AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left
                && self.lookup(id.name.as_str()).is_some()
            {
                self.unhandled_dynamic = true;
                return;
            }
            oxc::ast_visit::walk::walk_assignment_expression(self, it);
        }

        fn visit_identifier_reference(&mut self, it: &oxc::ast::ast::IdentifierReference<'a>) {
            if self.unhandled_dynamic {
                return;
            }
            let raw = it.name.as_str();
            let base = base_ident(raw);
            if matches!(
                self.lookup(raw),
                Some(
                    VarBinding::FrameFn
                        | VarBinding::Scalar(_)
                        | VarBinding::ScalarFn(_)
                        | VarBinding::Color(_)
                        | VarBinding::ColorFn(_)
                        | VarBinding::StyleTrack(_)
                )
            ) || matches!(base, "useCurrentFrame" | "Sequence")
            {
                self.unhandled_dynamic = true;
            }
        }
    }

    fn is_static_json_expr(expr: &oxc::ast::ast::Expression<'_>) -> bool {
        use oxc::ast::ast::{ArrayExpressionElement, Expression, ObjectPropertyKind};
        if expr_is_static_literal(expr) {
            return true;
        }
        match expr {
            Expression::ParenthesizedExpression(p) => is_static_json_expr(&p.expression),
            Expression::ArrayExpression(arr) => arr.elements.iter().all(|el| match el {
                ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => false,
                other => other.as_expression().is_some_and(is_static_json_expr),
            }),
            Expression::ObjectExpression(obj) => obj.properties.iter().all(|prop| {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    return false;
                };
                !p.computed && is_static_json_expr(&p.value)
            }),
            _ => false,
        }
    }

    fn is_static_style_expr(expr: &oxc::ast::ast::Expression<'_>) -> bool {
        use oxc::ast::ast::{Expression, Statement};
        match expr {
            Expression::ObjectExpression(_) | Expression::NullLiteral(_) => is_static_json_expr(expr),
            Expression::ParenthesizedExpression(p) => is_static_style_expr(&p.expression),
            Expression::ArrowFunctionExpression(arrow) => {
                if !arrow.params.items.is_empty() {
                    return false;
                }
                if let Some(inner) = arrow.get_expression() {
                    return is_static_style_expr(inner);
                }
                if let Some(body) = arrow.get_function_body()
                    && body.statements.len() == 1
                    && let Statement::ReturnStatement(ret) = &body.statements[0]
                    && let Some(arg) = &ret.argument
                {
                    return is_static_style_expr(arg);
                }
                false
            }
            Expression::FunctionExpression(func) => {
                if !func.params.items.is_empty() {
                    return false;
                }
                if let Some(body) = &func.body
                    && body.statements.len() == 1
                    && let Statement::ReturnStatement(ret) = &body.statements[0]
                    && let Some(arg) = &ret.argument
                {
                    return is_static_style_expr(arg);
                }
                false
            }
            _ => false,
        }
    }

    fn is_pure_view_template(expr: &oxc::ast::ast::Expression<'_>) -> bool {
        use oxc::ast::ast::{Expression, ObjectPropertyKind, PropertyKey};
        let Expression::ArrayExpression(arr) = expr else {
            return false;
        };
        if arr.elements.len() < 2 {
            return false;
        }
        let Some(Expression::StringLiteral(tag)) = arr.elements[0].as_expression() else {
            return false;
        };
        if tag.value.as_str() != "view" {
            return false;
        }
        match arr.elements[1].as_expression() {
            Some(Expression::NullLiteral(_)) => {}
            Some(Expression::ObjectExpression(props)) => {
                for prop in &props.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = prop else {
                        return false;
                    };
                    if p.computed {
                        return false;
                    }
                    let key = match &p.key {
                        PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                        PropertyKey::StringLiteral(s) => s.value.as_str(),
                        _ => return false,
                    };
                    if !matches!(key, "style" | "id" | "key" | "testID") || !is_static_json_expr(&p.value) {
                        return false;
                    }
                }
            }
            _ => return false,
        }
        for child in &arr.elements[2..] {
            if !child.as_expression().is_some_and(is_pure_view_template) {
                return false;
            }
        }
        true
    }

    impl Extractor<'_> {
        fn visit_component_call<'a>(&mut self, call: &oxc::ast::ast::CallExpression<'a>) {
            use oxc::ast::ast::{Expression, ObjectPropertyKind, PropertyKey};
            if call.arguments.len() != 2 {
                self.unhandled_dynamic = true;
                return;
            }
            let Some(Expression::Identifier(comp)) = call.arguments[0].as_expression() else {
                self.unhandled_dynamic = true;
                return;
            };
            let comp_raw = comp.name.as_str();
            if self.local_decls.contains(comp_raw) {
                self.unhandled_dynamic = true;
                return;
            }
            let comp_base = base_ident(comp_raw);
            let Some(Expression::ObjectExpression(props)) = call.arguments[1].as_expression() else {
                self.unhandled_dynamic = true;
                return;
            };
            match comp_base {
                "AbsoluteFill" => {
                    for prop in &props.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = prop else {
                            self.unhandled_dynamic = true;
                            return;
                        };
                        if p.computed {
                            self.unhandled_dynamic = true;
                            return;
                        }
                        let key = match &p.key {
                            PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                            PropertyKey::StringLiteral(s) => s.value.as_str(),
                            _ => {
                                self.unhandled_dynamic = true;
                                return;
                            }
                        };
                        match key {
                            "style" => {
                                if let Some(track) = self.extract_return_style_object(&p.value) {
                                    self.tracks.push(track);
                                } else if !is_static_style_expr(&p.value) {
                                    self.unhandled_dynamic = true;
                                    return;
                                }
                            }
                            "children" => {
                                oxc::ast_visit::walk::walk_expression(self, &p.value);
                                if self.unhandled_dynamic {
                                    return;
                                }
                            }
                            _ => {
                                self.unhandled_dynamic = true;
                                return;
                            }
                        }
                    }
                }
                "Composition" => {
                    for prop in &props.properties {
                        let ObjectPropertyKind::ObjectProperty(p) = prop else {
                            self.unhandled_dynamic = true;
                            return;
                        };
                        if p.computed {
                            self.unhandled_dynamic = true;
                            return;
                        }
                        let key = match &p.key {
                            PropertyKey::StaticIdentifier(id) => id.name.as_str(),
                            PropertyKey::StringLiteral(s) => s.value.as_str(),
                            _ => {
                                self.unhandled_dynamic = true;
                                return;
                            }
                        };
                        match key {
                            "id" | "width" | "height" | "fps" | "durationInFrames" | "background" | "seed"
                            | "defaultProps" | "motionBlur" => {
                                if !is_static_json_expr(&p.value) {
                                    self.unhandled_dynamic = true;
                                    return;
                                }
                            }
                            "component" => match &p.value {
                                Expression::Identifier(id) if self.local_decls.contains(id.name.as_str()) => {}
                                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => {
                                    oxc::ast_visit::walk::walk_expression(self, &p.value);
                                    if self.unhandled_dynamic {
                                        return;
                                    }
                                }
                                _ => {
                                    self.unhandled_dynamic = true;
                                    return;
                                }
                            },
                            _ => {
                                self.unhandled_dynamic = true;
                                return;
                            }
                        }
                    }
                }
                _ => {
                    self.unhandled_dynamic = true;
                }
            }
        }
    }

    #[derive(Debug, Clone)]
    pub struct BoundTrack {
        pub node_id: NodeId,
        pub baseline: Box<ViewStyle>,
        pub track: ElementTrack,
    }

    #[derive(Debug, Clone)]
    pub struct TimelinePlan {
        candidates: Vec<ElementTrack>,
    }

    impl TimelinePlan {
        pub fn compile_from_bundle(bundle: &Bundle) -> Option<Self> {
            bundle.analysis.timeline_plan.get_or_init(|| Self::compute_from_bundle(bundle)).clone()
        }

        fn compute_from_bundle(bundle: &Bundle) -> Option<Self> {
            if !crate::render::bundle_can_parallel_step(bundle) {
                return None;
            }
            let code = bundle.code();
            if code.contains(crate::video::CARRIER) {
                return None;
            }
            let ranges = bundle.user_region_ranges();
            if ranges.is_empty() {
                return None;
            }
            let mut imports = BundleImports::from_code(code);
            let mut local_decls = FxHashSet::default();
            let allocator = oxc::allocator::Allocator::default();
            let mut programs = Vec::with_capacity(ranges.len());
            for range in ranges {
                let region = &code[range.clone()];
                let parsed = oxc::parser::Parser::new(&allocator, region, oxc::span::SourceType::mjs()).parse();
                if !parsed.diagnostics.is_empty() {
                    return None;
                }
                imports.record_program(&parsed.program);
                collect_top_level_decls(&parsed.program, &mut local_decls);
                programs.push(parsed.program);
            }
            let mut candidates = Vec::new();
            for program in &programs {
                if is_nsh_bootstrap_region(program, &imports) {
                    continue;
                }
                let mut ext = Extractor::new(&imports, &local_decls);
                oxc::ast_visit::Visit::visit_program(&mut ext, program);
                if ext.unhandled_dynamic {
                    return None;
                }
                candidates.extend(ext.tracks);
            }
            (!candidates.is_empty()).then_some(Self { candidates })
        }
    }

    #[derive(Debug, Clone)]
    pub struct BoundTimeline {
        tracks: Vec<BoundTrack>,
    }

    impl BoundTimeline {
        pub fn push_batches(&self, position: f64, meta: &CompositionMeta, out: &mut Vec<MountBatch>) {
            if self.tracks.is_empty() {
                return;
            }
            let items = self
                .tracks
                .iter()
                .map(|entry| MountItem::ViewStyle {
                    id: entry.node_id,
                    style: entry.track.apply_to(&entry.baseline, position, meta),
                })
                .collect();
            out.push(MountBatch { items });
        }
    }

    struct ProbeFrame {
        position: f64,
        updates: Vec<(NodeId, Box<ViewStyle>)>,
    }

    pub(crate) struct ProbeState {
        plan: TimelinePlan,
        baselines: FxHashMap<NodeId, Box<ViewStyle>>,
        probes: Vec<ProbeFrame>,
    }

    pub(crate) enum TimelineState {
        Disabled,
        Observing(ProbeState),
        Verified(BoundTimeline),
    }

    impl TimelineState {
        pub(crate) fn from_bundle(bundle: &Bundle) -> Self {
            match TimelinePlan::compile_from_bundle(bundle) {
                Some(plan) => Self::Observing(ProbeState { plan, baselines: FxHashMap::default(), probes: Vec::new() }),
                None => Self::Disabled,
            }
        }

        pub(crate) fn is_observing(&self) -> bool {
            matches!(self, Self::Observing(_))
        }

        pub(crate) fn record_baseline(&mut self, id: NodeId, style: &ViewStyle) {
            if let Self::Observing(state) = self {
                state.baselines.insert(id, Box::new(style.clone()));
            }
        }

        pub(crate) fn record_probe(
            &mut self,
            position: f64,
            meta: &CompositionMeta,
            non_style: bool,
            updates: Vec<(NodeId, Box<ViewStyle>)>,
        ) {
            let Self::Observing(state) = self else {
                return;
            };
            if non_style {
                *self = Self::Disabled;
                return;
            }
            if updates.is_empty() && position == 0.0 && !state.plan.candidates.is_empty() {
                return;
            }
            state.probes.push(ProbeFrame { position, updates });
            if state.probes.len() < 3 {
                return;
            }
            match bind_probes(&state.plan, &state.baselines, &state.probes, meta) {
                Some(bound) => *self = Self::Verified(bound),
                None => *self = Self::Disabled,
            }
        }

        pub(crate) fn synthesize_into_if_verified(
            &self,
            position: f64,
            meta: &CompositionMeta,
            out: &mut Vec<MountBatch>,
        ) -> bool {
            let Self::Verified(bound) = self else {
                return false;
            };
            bound.push_batches(position, meta, out);
            true
        }
    }

    fn bind_probes(
        plan: &TimelinePlan,
        baselines: &FxHashMap<NodeId, Box<ViewStyle>>,
        probes: &[ProbeFrame],
        meta: &CompositionMeta,
    ) -> Option<BoundTimeline> {
        let first_updates = &probes[0].updates;
        if first_updates.is_empty() || plan.candidates.is_empty() {
            return None;
        }
        let mut node_ids = Vec::with_capacity(first_updates.len());
        for (id, _) in first_updates {
            if node_ids.contains(id) {
                return None;
            }
            node_ids.push(*id);
        }
        for probe in &probes[1..] {
            if probe.updates.len() != node_ids.len() {
                return None;
            }
            for id in &node_ids {
                if !probe.updates.iter().any(|(uid, _)| uid == id) {
                    return None;
                }
            }
        }
        let mut used_candidates = vec![false; plan.candidates.len()];
        let mut bound = Vec::with_capacity(node_ids.len());
        for id in node_ids {
            let base = baselines.get(&id)?;
            let mut matched = None;
            for (cand_idx, cand) in plan.candidates.iter().enumerate() {
                let all_match = probes.iter().all(|probe| {
                    let Some((_, observed)) = probe.updates.iter().find(|(uid, _)| *uid == id) else {
                        return false;
                    };
                    let predicted = cand.apply_to(base, probe.position, meta);
                    predicted == *observed
                });
                if all_match {
                    if matched.is_some() {
                        return None;
                    }
                    matched = Some((cand_idx, cand.clone()));
                }
            }
            let (cand_idx, track) = matched?;
            if used_candidates[cand_idx] {
                return None;
            }
            used_candidates[cand_idx] = true;
            bound.push(BoundTrack { node_id: id, baseline: base.clone(), track });
        }
        if used_candidates.iter().any(|&used| !used) {
            return None;
        }
        Some(BoundTimeline { tracks: bound })
    }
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
        state.idle.store(true, Ordering::Release);
        state.answered.store(true, Ordering::Release);
        state.advanced.store(true, Ordering::Release);
        state.store_due(Some(Instant::now()));
        state.reset();
        assert!(!state.idle.load(Ordering::Acquire) && !state.answered.load(Ordering::Acquire));
        assert!(!state.advanced.load(Ordering::Acquire));
        assert!(state.load_due().is_none());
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
        let many: Vec<Value> = (0..1025).map(|index| json!([f64::from(index) / 100.0, 0.5])).collect();
        let error = audio(json!({ "envelope": many })).expect_err("1025 points are rejected");
        assert!(error.contains("at most 1024"), "{error}");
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

    #[test]
    fn typeset_afresh_skips_work_counts_after_mount_on_static_width_text() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let static_text = dir.path().join("static-text.tsx");
        std::fs::write(
            &static_text,
            r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Text style={{ fontSize: 18, width: 120 }}>Fixed Header</Text>
      <View style={{ width: 64, height: 64, opacity: 0.2 + frame() * 0.05 }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="static-text" width={160} height={120} fps={30} durationInFrames={12} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&static_text).unwrap();
        let mut driver =
            Driver::start(&bundle, Size::new(Points(160.0), Points(120.0)), 1.0, nsh_core::ApproxTextEngine)
                .expect("start driver");
        for frame in 0..12 {
            driver.step(frame).expect("step frame");
        }
        assert!(
            driver.work_counts_calls() <= 2,
            "static-width text must check work_counts only on mount round, got {}",
            driver.work_counts_calls()
        );
    }

    #[test]
    fn timeline_plan_matches_quickjs_bit_for_bit_on_keyframes_bezier_spring_and_colors() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let entry = dir.path().join("timeline.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Easing, interpolate, interpolateColors, spring, useCurrentFrame, useVideoConfig } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const { fps } = useVideoConfig();
  const fade = () => interpolate(frame(), [0, 15, 29], [0, 1, 0.25], {
    easing: [Easing.bezier(0.25, 0.1, 0.25, 1), Easing.out(Easing.cubic)],
    extrapolateLeft: "clamp",
    extrapolateRight: "clamp",
  });
  const pop = () => spring({ frame: frame(), fps, from: 0.5, to: 1.5, config: { stiffness: 180, damping: 14 } });
  const bg = () => interpolateColors(frame(), [0, 29], ["#ff0000", "#0000ff"], { space: "oklab" });
  return (
    <AbsoluteFill>
      <View
        style={{
          width: 100,
          height: 100,
          opacity: fade(),
          borderRadius: 4 + frame() * 0.5,
          backgroundColor: bg(),
          transform: [{ translateX: frame() * 3 }, { scale: pop() }, { rotate: `${frame() * 2}deg` }],
        }}
      />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="timeline" width={200} height={200} fps={30} durationInFrames={30} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();

        let mut fast =
            Driver::start(&bundle, Size::new(Points(200.0), Points(200.0)), 1.0, nsh_core::ApproxTextEngine).unwrap();
        let mut slow =
            Driver::start(&bundle, Size::new(Points(200.0), Points(200.0)), 1.0, nsh_core::ApproxTextEngine).unwrap();
        slow.set_timeline_fast_path(false);

        let fast_pending = fast.take_pending();
        let slow_pending = slow.take_pending();
        assert_eq!(format!("{fast_pending:?}"), format!("{slow_pending:?}"));

        let mut fast_scene = nsh_scene::Scene::new(Size::new(Points(200.0), Points(200.0)), 1.0);
        let mut slow_scene = nsh_scene::Scene::new(Size::new(Points(200.0), Points(200.0)), 1.0);
        for b in &fast_pending {
            fast_scene.apply(b);
        }
        for b in &slow_pending {
            slow_scene.apply(b);
        }

        for frame in 0..30 {
            let f_out = fast.step(frame).unwrap();
            let s_out = slow.step(frame).unwrap();
            assert_eq!(
                format!("{:?}", f_out.batches),
                format!("{:?}", s_out.batches),
                "batches differ at frame {frame}"
            );
            for b in &f_out.batches {
                fast_scene.apply(b);
            }
            for b in &s_out.batches {
                slow_scene.apply(b);
            }
            let _ = fast_scene.tick(f_out.time);
            let _ = slow_scene.tick(s_out.time);
            assert_eq!(
                fast_scene.display_list().hash(),
                slow_scene.display_list().hash(),
                "display list hash differs at frame {frame}"
            );
        }
        assert!(
            fast.timeline_fast_path_steps() >= 20,
            "expected fast-path steps, got {}",
            fast.timeline_fast_path_steps()
        );
        assert_eq!(slow.timeline_fast_path_steps(), 0);
    }

    #[test]
    fn timeline_plan_rejects_opaque_library_components_and_never_locks_verified() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let cases: [(&str, &str); 7] = [
            (
                "series",
                r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, series } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      {series([
        { durationInFrames: 5, component: () => <View style={{ width: 64, height: 64, backgroundColor: "#ff0000" }} /> },
        { durationInFrames: 5, component: () => <View style={{ width: 64, height: 64, backgroundColor: "#00ff00" }} /> },
      ])}
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "effects",
                r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Effects chain={[Fx.bloom({ intensity: 0.4 })]}>
        <View style={{ width: 64, height: 64, opacity: 0.2 + frame() * 0.05, backgroundColor: "#38bdf8" }} />
      </Effects>
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "clipto",
                r##"
import { mount, View } from "nsh";
import { AbsoluteFill, ClipTo, Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <ClipTo path="M 0 0 L 64 0 L 64 64 Z" box={[64, 64]}>
        <View style={{ width: 64, height: 64, opacity: 0.2 + frame() * 0.05, backgroundColor: "#22c55e" }} />
      </ClipTo>
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "plasma",
                r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Plasma } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      <Plasma colors={["#111827", "#38bdf8"]} />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "sakura",
                r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, SakuraFall } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      <SakuraFall count={8} />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "ripple",
                r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, RippleSurface } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      <RippleSurface />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
            (
                "emitter",
                r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Emitter } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      <Emitter count={8} origin={{ x: 32, y: 32 }} />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
            ),
        ];
        for (name, source) in cases {
            let entry = dir.path().join(format!("{name}.tsx"));
            std::fs::write(&entry, source).unwrap();
            let bundle = crate::bundle::compile(&entry).unwrap();
            assert!(
                timeline::TimelinePlan::compile_from_bundle(&bundle).is_none(),
                "{name} must not compile a TimelinePlan"
            );
            let mut driver =
                Driver::start(&bundle, Size::new(Points(64.0), Points(64.0)), 1.0, nsh_core::ApproxTextEngine).unwrap();
            for frame in 0..8 {
                driver.step(frame).unwrap();
            }
            assert_eq!(driver.timeline_fast_path_steps(), 0, "{name} must never bypass QuickJS");
        }
    }

    #[test]
    fn bundle_has_dynamic_layout_detects_spreads_and_library_components() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let cases: [(&str, &str, bool); 5] = [
            (
                "static-text-view",
                r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Text style={{ fontSize: 18, width: 120 }}>Title</Text>
      <View style={{ width: 64, height: 64, opacity: 0.2 + frame() * 0.05 }} />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
                false,
            ),
            (
                "style-spread",
                r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  const extra = () => ({ width: 50 + frame() });
  return (
    <AbsoluteFill>
      <Text style={{ fontSize: 18, ...extra() }}>Title</Text>
      <View style={{ width: 64, height: 64 }} />
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
                true,
            ),
            (
                "jsx-spread",
                r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  const props = () => ({ style: { width: 50 + frame() } });
  return (
    <AbsoluteFill>
      <View {...props()}><Text>Title</Text></View>
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
                true,
            ),
            (
                "library-component",
                r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, Effects, Fx } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      <Effects chain={[Fx.bloom({ intensity: 0.3 })]}>
        <Text style={{ fontSize: 18 }}>Title</Text>
      </Effects>
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
                true,
            ),
            (
                "series-helper",
                r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Composition, series } from "supermotion";
function Scene() {
  return (
    <AbsoluteFill>
      {series([{ durationInFrames: 10, component: () => <Text style={{ fontSize: 18 }}>Title</Text> }])}
    </AbsoluteFill>
  );
}
mount(() => <Composition id="c" width={160} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
                true,
            ),
        ];
        for (name, source, expected) in cases {
            let entry = dir.path().join(format!("{name}.tsx"));
            std::fs::write(&entry, source).unwrap();
            let bundle = crate::bundle::compile(&entry).unwrap();
            assert_eq!(
                timeline::bundle_has_dynamic_layout(&bundle),
                expected,
                "unexpected dynamic layout classification for {name}"
            );
        }
    }

    #[test]
    fn spring_settle_seconds_is_cached_across_evaluations() {
        let params = timeline::SpringParams {
            mass: 1.37,
            stiffness: 193.0,
            damping: 17.25,
            duration_in_frames: Some(30.0),
            reverse: true,
            ..timeline::SpringParams::default()
        };
        let before = timeline::SPRING_SETTLE_COMPUTATIONS.load(Ordering::Relaxed);
        let first = timeline::eval_spring(5.0, 30.0, &params);
        let after_first = timeline::SPRING_SETTLE_COMPUTATIONS.load(Ordering::Relaxed);
        for frame in 0..100 {
            let val = timeline::eval_spring(f64::from(frame), 30.0, &params);
            assert!(val.is_finite());
        }
        assert_eq!(timeline::eval_spring(5.0, 30.0, &params), first);
        let after_many = timeline::SPRING_SETTLE_COMPUTATIONS.load(Ordering::Relaxed);
        assert_eq!(after_first - before, 1, "first evaluation computes settle seconds once");
        assert_eq!(after_many, after_first, "subsequent evaluations reuse cached settle seconds");
    }

    #[test]
    fn eval_color_spec_direct_color_matches_css_rgba_parsing_bit_for_bit() {
        for step in 0..=10_000u32 {
            let alpha = f64::from(step) / 10_000.0;
            let r = (step % 256) as u8;
            let g = ((step * 7) % 256) as u8;
            let b = ((step * 13) % 256) as u8;
            let expected =
                Color::parse(&format!("rgba({r}, {g}, {b}, {})", (alpha * 10000.0).round() / 10000.0)).unwrap();
            assert_eq!(timeline::color_from_rgb_alpha(r, g, b, alpha), expected, "step {step}");
        }
        for space in [
            timeline::ColorSpace::Rgb,
            timeline::ColorSpace::Oklab,
            timeline::ColorSpace::Oklch,
            timeline::ColorSpace::Hsl,
        ] {
            let spec = timeline::ColorSpec {
                input_range: vec![0.0, 10.0],
                rgba_stops: vec![[255.0, 40.0, 10.0, 0.25], [20.0, 180.0, 250.0, 0.9]],
                space,
                easing: None,
                extrapolate_left: timeline::Extrapolate::Clamp,
                extrapolate_right: timeline::Extrapolate::Clamp,
                posterize: None,
            };
            let color = timeline::eval_color_spec(5.0, &spec);
            assert_ne!(color, Color::TRANSPARENT);
        }
    }

    #[test]
    fn report_errors_includes_frame_number_only_from_frame_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let entry = dir.path().join("err.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
function Scene() {
  return <View />;
}
mount(() => <Composition id="err" width={64} height={64} fps={30} durationInFrames={60} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let mut driver =
            Driver::start(&bundle, Size::new(Points(64.0), Points(64.0)), 1.0, nsh_core::ApproxTextEngine).unwrap();
        driver.sink.report_error("boom");
        driver.frame_now = 0.0;
        let at_zero = driver.report_errors().unwrap_err().to_string();
        assert!(!at_zero.contains("at frame"), "{at_zero}");
        assert!(at_zero.contains("the app failed: boom"), "{at_zero}");
        driver.frame_now = 50.0;
        let at_fifty = driver.report_errors().unwrap_err().to_string();
        assert!(at_fifty.contains("the app failed at frame 50: boom"), "{at_fifty}");
        driver.frame_now = 50.75;
        let at_subframe = driver.report_errors().unwrap_err().to_string();
        assert!(at_subframe.contains("the app failed at frame 50: boom"), "{at_subframe}");
    }
}
