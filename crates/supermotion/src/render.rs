#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::sync::OnceLock;
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::OsStr,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use nsh_core::{MountBatch, Points, Size};
use nsh_media::{
    AudioInput, Backend, BufferPool, Codec, Container, DecoderKill, Encoder, EncoderCancel, EncoderConfig, Fps, Frame,
    FrameLayout, FrameSender, FrameSize, Hardware, ImageSequence, Loudness, OrderedWriter, PixelFormat, Preset,
    SphericalProjection, SubtitleTrack, Tune, USER_LOG_TARGET, WRITER_STOPPED, WholeMix, add_subtitles,
    encode_segment_audio, encode_webp, ffmpeg_installed, flatten_over_black, join_segments_with_audio,
    nv12_from_premultiplied, nv12_from_straight, subtitle_codec, write_jpeg, yuv420p_from_premultiplied,
    yuv420p_from_straight,
};
use nsh_render::{
    FontRegistry, ImageStore, Painter, SkiaTextEngine, StillSvg,
    blend::{accumulate, resolve},
};
use nsh_scene::{DisplayItem, DisplayList, Scene};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Value, json};

use crate::{
    Driver, DriverOptions, Error, MotionBlur,
    assets::{AssetResolver, Reads},
    bundle::{Bundle, CompileOptions, Extensions, canonical, compile_with, strip_verbatim},
    driver::CompositionMeta,
    gpu_views::GpuFrames,
    kit::{KitAnswers, SharedFonts},
    review::BakeReport,
    scope::Scope,
    segment_cache::{SegmentStore, Stamp},
    studio_edits::{self, ChosenDocument, EditDocument, Stage, StageSetup, props_over_studio, studio_sounds},
    video::VideoFrames,
};

pub(crate) const MAX_CONCURRENCY: usize = 256;

const MAX_AUTO_GPU_CONCURRENCY: usize = 4;

const MAX_DISCRETE_VULKAN_GPU_CONCURRENCY: usize = 8;

const MAX_CPU_SW_CONCURRENCY: usize = 12;

const MAX_CPU_LIGHT_CONCURRENCY: usize = 16;

// why: one frame left on the GPU while the next is drawn keeps the GPU fed; each more costs a frame of video memory per painter.
const MAX_UNREAD_FRAMES: usize = 1;

const PAINTERS_STOPPED: &str = "the paint workers stopped";

const PUMP_STOPPED: &str = "the frame pump stopped";

pub(crate) const ENGINE_STACK_BYTES: usize = 16 << 20;

static FAST_EXIT: AtomicBool = AtomicBool::new(false);

pub(crate) fn enable_fast_exit() {
    FAST_EXIT.store(true, Ordering::Release);
}

fn fast_exit_enabled() -> bool {
    FAST_EXIT.load(Ordering::Acquire)
}

const CANCEL_GRACE: Duration = Duration::from_secs(5);

const CANCEL_POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<CancelState>);

#[derive(Debug, Default)]
struct CancelState {
    cancelled: AtomicBool,
    partials: Mutex<Vec<PathBuf>>,
}

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    pub fn discard_partial(&self) {
        let paths = std::mem::take(&mut *self.partial_slot());
        for path in paths {
            let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        }
    }

    fn partial_slot(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        self.0.partials.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn open_partial(&self, path: PathBuf) {
        self.partial_slot().push(path);
    }

    fn close_partial(&self, path: &Path) {
        self.partial_slot().retain(|open| open != path);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameRange {
    pub start: u32,
    pub end: u32,
}

impl FrameRange {
    pub fn new(start: u32, end: u32) -> Result<Self, Error> {
        if end < start {
            return Err(Error::invalid(format!("frame range {start}-{end} ends before it starts")));
        }
        Ok(Self { start, end })
    }

    pub fn count(self) -> u32 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameBound {
    Frame(u32),
    Seconds(f64),
    Percent(f64),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSpan {
    pub start: Option<FrameBound>,
    pub end: Option<FrameBound>,
}

impl From<FrameRange> for FrameSpan {
    fn from(range: FrameRange) -> Self {
        Self { start: Some(FrameBound::Frame(range.start)), end: Some(FrameBound::Frame(range.end)) }
    }
}

const RANGE_GRAMMAR: &str = "like 30-59, 1.5s..4s, 10%..50%, 90.. or ..end";

impl std::str::FromStr for FrameSpan {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let malformed = || format!("{text:?} is not a frame range like {RANGE_GRAMMAR}");
        if let Some((start, end)) = text.split_once("..") {
            let bound = |part: &str| -> Result<Option<FrameBound>, String> {
                let part = part.trim();
                if part.is_empty() { Ok(None) } else { parse_bound(part).map(Some).ok_or_else(malformed) }
            };
            let span = Self { start: bound(start)?, end: bound(end)? };
            match (span.start, span.end) {
                (Some(FrameBound::Frame(first)), Some(FrameBound::Frame(last))) if last < first => {
                    return Err(format!("{text:?} ends before it starts"));
                }
                _ => {}
            }
            return Ok(span);
        }
        let (start, end) = text.split_once('-').ok_or_else(malformed)?;
        let frame = |part: &str| part.trim().parse::<u32>().map_err(|_| malformed());
        let range = FrameRange::new(frame(start)?, frame(end)?).map_err(|error| error.to_string())?;
        Ok(range.into())
    }
}

fn parse_bound(part: &str) -> Option<FrameBound> {
    if part == "end" {
        return Some(FrameBound::End);
    }
    if let Some(number) = part.strip_suffix('s') {
        return number
            .parse::<f64>()
            .ok()
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(FrameBound::Seconds);
    }
    if let Some(number) = part.strip_suffix('%') {
        return number.parse::<f64>().ok().filter(|percent| (0.0..=100.0).contains(percent)).map(FrameBound::Percent);
    }
    part.parse::<u32>().ok().map(FrameBound::Frame)
}

impl FrameSpan {
    pub(crate) fn resolve(self, duration: u32, fps: f64) -> Result<FrameRange, Error> {
        let last = duration.saturating_sub(1);
        let at = |bound: FrameBound| -> Result<u32, Error> {
            match bound {
                FrameBound::Frame(frame) => Ok(frame),
                FrameBound::Seconds(seconds) => {
                    let frame = (seconds * fps).round();
                    if frame > f64::from(u32::MAX) {
                        return Err(Error::invalid(format!("{seconds}s is past the end of any composition")));
                    }
                    Ok(frame as u32)
                }
                FrameBound::Percent(percent) => Ok((percent / 100.0 * f64::from(last)).round() as u32),
                FrameBound::End => Ok(last),
            }
        };
        let start = self.start.map_or(Ok(0), at)?;
        let end = self.end.map_or(Ok(last), at)?;
        if start >= duration {
            return Err(Error::invalid(format!(
                "frame range starts at frame {start}, past the composition's {duration} frames"
            )));
        }
        if end >= duration {
            return Err(Error::invalid(format!(
                "frame range {start}-{end} is outside the composition's {duration} frames"
            )));
        }
        FrameRange::new(start, end)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Encoding {
    pub preset: Option<Preset>,
    pub tune: Option<Tune>,
    pub gop: Option<u32>,
    pub max_rate: Option<u64>,
    pub pixel_format: Option<PixelFormat>,
    pub audio_bitrate: Option<u64>,
    pub loop_count: Option<u16>,
    pub draft: bool,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Segments {
    #[default]
    Off,
    Count(u32),
    Auto,
}

const MAX_SEGMENTS: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Crop {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self { x, y, width, height }
    }
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AudioSummary {
    pub output: PathBuf,
    pub frames: u32,
    pub duration_s: f64,
    pub elapsed: Duration,
}

#[derive(Clone, Debug)]
pub struct RenderJob {
    pub entry: PathBuf,
    pub composition: Option<String>,
    pub output: PathBuf,
    pub codec: Codec,
    pub crf: Option<u8>,
    pub bitrate: Option<u64>,
    pub hardware: Hardware,
    pub backend: Backend,
    pub frames: Option<FrameSpan>,
    pub concurrency: Option<usize>,
    pub scale: f32,
    pub props: Option<Value>,
    pub frame_hashes: Option<PathBuf>,
    pub motion_blur: Option<MotionBlur>,
    pub fps: Option<f64>,
    pub system_fonts: bool,
    pub cancel: Cancel,
    pub delay_timeout: Duration,
    pub extensions: Extensions,
    pub encoding: Encoding,
    pub segments: Segments,
    pub timings: Option<PathBuf>,
    pub cache: Option<PathBuf>,
    pub null_encoder: bool,
    pub renderer: Renderer,
    pub allow_software_gpu: bool,
    pub allow_slow_cpu: bool,
    pub spherical: Option<SphericalProjection>,
    pub studio: Option<(String, EditDocument)>,
    pub subtitles: Vec<SubtitleTrack>,
    pub(crate) sized: bool,
}

impl RenderJob {
    pub fn new(entry: impl Into<PathBuf>, output: impl Into<PathBuf>) -> Self {
        Self {
            entry: entry.into(),
            composition: None,
            fps: None,
            output: output.into(),
            codec: Codec::H264,
            crf: None,
            bitrate: None,
            hardware: Hardware::Auto,
            backend: Backend::Auto,
            frames: None,
            concurrency: None,
            scale: 1.0,
            props: None,
            frame_hashes: None,
            motion_blur: None,
            system_fonts: false,
            cancel: Cancel::new(),
            delay_timeout: DriverOptions::default().delay_timeout,
            extensions: Extensions::default(),
            encoding: Encoding::default(),
            segments: Segments::Off,
            timings: None,
            cache: None,
            null_encoder: false,
            renderer: Renderer::Auto,
            allow_software_gpu: false,
            allow_slow_cpu: false,
            spherical: None,
            studio: None,
            subtitles: Vec::new(),
            sized: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderSummary {
    pub frames: u32,
    pub painted: u32,
    pub deduped: u32,
    pub elapsed: Duration,
    pub fps: f64,
    pub output: PathBuf,
    pub left_out: Vec<(String, u64)>,
    pub audio_left_out: bool,
    pub renderer_used: &'static str,
    pub gpu_adapter: Option<String>,
    pub encoder_used: Option<String>,
    pub vram_bytes: u64,
    pub size_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub frame: u32,
    pub total: u32,
    pub painted: u32,
    pub deduped: u32,
}

impl Progress {
    pub fn done(&self) -> u32 {
        self.painted + self.deduped
    }
}

// why: JPEG has no alpha, so a JPEG frame is composited over opaque black first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg {
        quality: u8,
    },
    WebP {
        quality: u8,
    },
}

#[derive(Clone, Debug)]
pub struct StillJob {
    pub entry: PathBuf,
    pub composition: Option<String>,
    pub output: PathBuf,
    pub frame: u32,
    pub scale: f32,
    pub props: Option<Value>,
    pub format: ImageFormat,
    pub motion_blur: Option<MotionBlur>,
    pub fps: Option<f64>,
    pub system_fonts: bool,
    pub cancel: Cancel,
    pub delay_timeout: Duration,
    pub crop: Option<Crop>,
    pub scope: Option<Scope>,
    pub extensions: Extensions,
    pub renderer: Renderer,
    pub allow_software_gpu: bool,
    pub allow_slow_cpu: bool,
    pub studio: Option<(String, EditDocument)>,
}

impl StillJob {
    pub fn new(entry: impl Into<PathBuf>, output: impl Into<PathBuf>) -> Self {
        Self {
            entry: entry.into(),
            composition: None,
            fps: None,
            output: output.into(),
            frame: 0,
            crop: None,
            scope: None,
            format: ImageFormat::Png,
            motion_blur: None,
            scale: 1.0,
            props: None,
            system_fonts: false,
            cancel: Cancel::new(),
            delay_timeout: DriverOptions::default().delay_timeout,
            extensions: Extensions::default(),
            renderer: Renderer::Auto,
            allow_software_gpu: false,
            allow_slow_cpu: false,
            studio: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct StillSummary {
    pub frame: u32,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub elapsed: Duration,
}

#[derive(Clone, Debug)]
pub struct FramesJob {
    pub entry: PathBuf,
    pub composition: Option<String>,
    pub output: PathBuf,
    pub frames: Option<FrameSpan>,
    pub concurrency: Option<usize>,
    pub scale: f32,
    pub props: Option<Value>,
    pub format: ImageFormat,
    pub every: u32,
    pub frame_pattern: Option<String>,
    pub motion_blur: Option<MotionBlur>,
    pub fps: Option<f64>,
    pub system_fonts: bool,
    pub cancel: Cancel,
    pub delay_timeout: Duration,
    pub extensions: Extensions,
    pub renderer: Renderer,
    pub allow_software_gpu: bool,
    pub allow_slow_cpu: bool,
    pub studio: Option<(String, EditDocument)>,
}

impl FramesJob {
    pub fn new(entry: impl Into<PathBuf>, output: impl Into<PathBuf>) -> Self {
        Self {
            entry: entry.into(),
            composition: None,
            fps: None,
            output: output.into(),
            format: ImageFormat::Png,
            every: 1,
            frame_pattern: None,
            motion_blur: None,
            frames: None,
            concurrency: None,
            scale: 1.0,
            props: None,
            system_fonts: false,
            cancel: Cancel::new(),
            delay_timeout: DriverOptions::default().delay_timeout,
            extensions: Extensions::default(),
            renderer: Renderer::Auto,
            allow_software_gpu: false,
            allow_slow_cpu: false,
            studio: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FramesSummary {
    pub frames: u32,
    pub dir: PathBuf,
    pub elapsed: Duration,
}

#[derive(Clone)]
pub(crate) struct SharedRenderSetup {
    pub(crate) fonts: SharedFonts,
    pub(crate) gpu: Arc<nsh_render::Gpu>,
    pub(crate) gpu_checked: Option<nsh_render::GpuAdapterInfo>,
}

impl std::fmt::Debug for SharedRenderSetup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedRenderSetup").field("gpu_checked", &self.gpu_checked).finish()
    }
}

impl SharedRenderSetup {
    pub(crate) fn new(system_fonts: bool, renderer: Renderer, allow_software_gpu: bool) -> Result<Self, Error> {
        let gpu_checked = if renderer == Renderer::Gpu {
            let allow_sw = allow_software_gpu || env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU");
            let info = gpu_ready_checked(allow_sw)?;
            if let Some(warning) = cpu_gpu_adapter_warning(&info) {
                log::warn!(target: USER_LOG_TARGET, "{warning}");
            }
            Some(info)
        } else {
            None
        };
        let fonts = SharedFonts::lazy(system_fonts);
        let _ = fonts.get();
        let gpu = nsh_render::Gpu::lazy();
        Ok(Self { fonts, gpu, gpu_checked })
    }
}

pub fn render(job: &RenderJob, progress: impl FnMut(Progress) + Send + 'static) -> Result<RenderSummary, Error> {
    render_inner(job, None, None, false, progress)
}

pub(crate) fn render_with_bundle(
    job: &RenderJob,
    bundle: Arc<Bundle>,
    interactive_cpu_prompt: bool,
    progress: impl FnMut(Progress) + Send + 'static,
) -> Result<RenderSummary, Error> {
    render_inner(job, Some(bundle), None, interactive_cpu_prompt, progress)
}

pub(crate) fn render_with_setup(
    job: &RenderJob,
    bundle: Arc<Bundle>,
    setup: SharedRenderSetup,
    interactive_cpu_prompt: bool,
    progress: impl FnMut(Progress) + Send + 'static,
) -> Result<RenderSummary, Error> {
    render_inner(job, Some(bundle), Some(setup), interactive_cpu_prompt, progress)
}

fn render_inner(
    job: &RenderJob,
    bundle: Option<Arc<Bundle>>,
    shared_setup: Option<SharedRenderSetup>,
    interactive_cpu_prompt: bool,
    progress: impl FnMut(Progress) + Send + 'static,
) -> Result<RenderSummary, Error> {
    if !job.null_encoder && Container::from_path(&job.output).is_ok_and(Container::is_audio_only) {
        return Err(Error::invalid(format!("{} is an audio file; render it with render_audio", job.output.display())));
    }
    if !job.null_encoder {
        check_job(job)?;
    }
    let started = Instant::now();
    let warnings_guard = crate::app_log::Warnings::collect();
    let profiler = Arc::new(Profiler::default());
    let config = RunConfig {
        entry: job.entry.clone(),
        bundle,
        shared_setup,
        composition: job.composition.clone(),
        scale: job.scale,
        fps: job.fps,
        props: job.props.clone(),
        frames: job.frames,
        delay_timeout: job.delay_timeout,
        concurrency: job.concurrency,
        frame_hashes: job.frame_hashes.clone(),
        motion_blur: job.motion_blur,
        system_fonts: job.system_fonts,
        cancel: job.cancel.clone(),
        extensions: job.extensions.clone(),
        segments: job.segments,
        profiler: profiler.clone(),
        renderer: job.renderer,
        allow_software_gpu: job.allow_software_gpu,
        allow_slow_cpu: job.allow_slow_cpu,
        interactive_cpu_prompt,
        studio: job.studio.clone(),
        mode: Mode::Video {
            output: job.output.clone(),
            codec: job.codec,
            crf: job.crf,
            bitrate: job.bitrate,
            hardware: job.hardware,
            backend: job.backend,
            encoding: job.encoding.clone(),
            null_encoder: job.null_encoder,
            cache: job.cache.clone(),
            spherical: job.spherical,
            subtitles: job.subtitles.clone(),
            sized: job.sized,
        },
    };
    let (mut outcome, painted, deduped) = spawn(config, progress)?;
    let elapsed = started.elapsed();
    let fps = f64::from(outcome.frames) / elapsed.as_secs_f64().max(f64::EPSILON);
    outcome.warnings = warnings_guard.take();
    outcome.size_bytes =
        if job.null_encoder { 0 } else { std::fs::metadata(&outcome.output).map(|m| m.len()).unwrap_or(0) };
    if job.null_encoder && outcome.encoder_used.is_none() {
        outcome.encoder_used = Some("null".to_owned());
    }
    if let Some(path) = &job.timings {
        write_timings(path, &profiler.report(elapsed, &outcome, deduped, fps))?;
    }
    Ok(RenderSummary {
        frames: outcome.frames,
        painted,
        deduped,
        elapsed,
        fps,
        output: outcome.output,
        left_out: outcome.left_out,
        audio_left_out: outcome.audio_left_out,
        renderer_used: outcome.renderer_used,
        gpu_adapter: outcome.gpu_adapter.map(|adapter| adapter.name),
        encoder_used: outcome.encoder_used,
        vram_bytes: outcome.vram_bytes,
        size_bytes: outcome.size_bytes,
        warnings: outcome.warnings,
    })
}

pub fn render_still(job: &StillJob) -> Result<StillSummary, Error> {
    let started = Instant::now();
    let config = RunConfig {
        entry: job.entry.clone(),
        bundle: None,
        shared_setup: None,
        composition: job.composition.clone(),
        scale: job.scale,
        fps: job.fps,
        props: job.props.clone(),
        frames: Some(FrameRange { start: job.frame, end: job.frame }.into()),
        delay_timeout: job.delay_timeout,
        concurrency: Some(1),
        frame_hashes: None,
        motion_blur: job.motion_blur,
        system_fonts: job.system_fonts,
        cancel: job.cancel.clone(),
        extensions: job.extensions.clone(),
        segments: Segments::Off,
        profiler: Arc::new(Profiler::default()),
        renderer: job.renderer,
        allow_software_gpu: job.allow_software_gpu,
        allow_slow_cpu: job.allow_slow_cpu,
        interactive_cpu_prompt: false,
        studio: job.studio.clone(),
        mode: Mode::Still { path: job.output.clone(), format: job.format, crop: job.crop, scope: job.scope },
    };
    let (outcome, _, _) = spawn(config, |_| {})?;
    let (width, height) = job.scope.map_or((outcome.width, outcome.height), Scope::size);
    Ok(StillSummary { frame: job.frame, path: job.output.clone(), width, height, elapsed: started.elapsed() })
}

pub fn render_frames(job: &FramesJob, progress: impl FnMut(Progress) + Send + 'static) -> Result<FramesSummary, Error> {
    render_frames_inner(job, None, false, progress)
}

pub(crate) fn render_frames_with_bundle(
    job: &FramesJob,
    bundle: Arc<Bundle>,
    interactive_cpu_prompt: bool,
    progress: impl FnMut(Progress) + Send + 'static,
) -> Result<FramesSummary, Error> {
    render_frames_inner(job, Some(bundle), interactive_cpu_prompt, progress)
}

fn render_frames_inner(
    job: &FramesJob,
    bundle: Option<Arc<Bundle>>,
    interactive_cpu_prompt: bool,
    progress: impl FnMut(Progress) + Send + 'static,
) -> Result<FramesSummary, Error> {
    let started = Instant::now();
    let config = RunConfig {
        entry: job.entry.clone(),
        bundle,
        shared_setup: None,
        composition: job.composition.clone(),
        scale: job.scale,
        fps: job.fps,
        props: job.props.clone(),
        frames: job.frames,
        delay_timeout: job.delay_timeout,
        concurrency: job.concurrency,
        frame_hashes: None,
        motion_blur: job.motion_blur,
        system_fonts: job.system_fonts,
        cancel: job.cancel.clone(),
        extensions: job.extensions.clone(),
        segments: Segments::Off,
        profiler: Arc::new(Profiler::default()),
        renderer: job.renderer,
        allow_software_gpu: job.allow_software_gpu,
        allow_slow_cpu: job.allow_slow_cpu,
        interactive_cpu_prompt,
        studio: job.studio.clone(),
        mode: Mode::Sequence {
            dir: job.output.clone(),
            format: job.format,
            every: job.every,
            pattern: job.frame_pattern.clone(),
        },
    };
    let (outcome, _, _) = spawn(config, progress)?;
    Ok(FramesSummary { frames: outcome.frames, dir: job.output.clone(), elapsed: started.elapsed() })
}

pub(crate) struct StillSessionConfig {
    pub(crate) entry: PathBuf,
    pub(crate) bundle: Option<Arc<Bundle>>,
    pub(crate) composition: Option<String>,
    pub(crate) scale: f32,
    pub(crate) fps: Option<f64>,
    pub(crate) props: Option<Value>,
    pub(crate) motion_blur: Option<MotionBlur>,
    pub(crate) system_fonts: bool,
    pub(crate) cancel: Cancel,
    pub(crate) delay_timeout: Duration,
    pub(crate) extensions: Extensions,
    pub(crate) renderer: Renderer,
    pub(crate) allow_software_gpu: bool,
    pub(crate) allow_slow_cpu: bool,
    pub(crate) interactive_cpu_prompt: bool,
    pub(crate) studio: Option<(String, EditDocument)>,
    pub(crate) initial_frame: Option<u32>,
    pub(crate) crop: Option<Crop>,
}

pub(crate) struct StillTarget {
    pub(crate) frame: u32,
    pub(crate) output: PathBuf,
    pub(crate) format: ImageFormat,
    pub(crate) crop: Option<Crop>,
    pub(crate) scope: Option<Scope>,
    pub(crate) capture_list: bool,
}

pub(crate) struct StillCapture {
    pub(crate) summary: StillSummary,
    pub(crate) list: Option<DisplayList>,
    pub(crate) meta_width: u32,
    pub(crate) meta_height: u32,
}

struct CachedStillFrame {
    frame: u32,
    crop: Option<Crop>,
    image: Frame,
    list: DisplayList,
}

pub(crate) struct StillSession {
    bundle: Arc<Bundle>,
    composition: Option<String>,
    scale: f32,
    props: Option<Value>,
    motion_blur: Option<MotionBlur>,
    system_fonts: bool,
    cancel: Cancel,
    delay_timeout: Duration,
    strict_gpu: bool,
    gpu_active_for_bake: bool,
    can_direct_seek: bool,
    can_parallel_step: bool,
    answers: KitAnswers,
    kit_reads: Reads,
    painter_reads: Reads,
    watched_assets: Vec<(PathBuf, Option<Stamp>)>,
    shared_bakes: crate::driver::SharedBakes,
    shared_fonts: Arc<FontRegistry>,
    gpu: Arc<nsh_render::Gpu>,
    images: ImageStore,
    decoders: DecoderKill,
    stepper: Stepper,
    studio: Option<Stage>,
    painter: FramePainter,
    meta: CompositionMeta,
    size: FrameSize,
    next_frame: u32,
    last_frame: Option<CachedStillFrame>,
    broken: bool,
}

impl StillSession {
    pub(crate) fn open(config: StillSessionConfig) -> Result<Self, Error> {
        let props = props_over_studio(config.studio.as_ref(), config.props);
        if config.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if !config.scale.is_finite() || config.scale <= 0.0 {
            return Err(Error::invalid(format!("scale must be positive, got {}", config.scale)));
        }
        if let Some(blur) = config.motion_blur {
            MotionBlur::new(blur.samples, blur.shutter_angle)?;
        }
        let allow_software_gpu = config.allow_software_gpu || env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU");
        let strict_gpu = config.renderer == Renderer::Gpu || env_truthy("SUPERMOTION_STRICT_GPU");
        if config.renderer == Renderer::Gpu {
            let info = gpu_ready_checked(allow_software_gpu)?;
            if let Some(warning) = cpu_gpu_adapter_warning(&info) {
                log::warn!(target: USER_LOG_TARGET, "{warning}");
            }
            if let Ok(shared) = nsh_render::SharedGpuContext::get() {
                shared.reset_peak_vram_bytes();
            }
        }
        let bundle = match config.bundle {
            Some(bundle) => bundle,
            None => Arc::new(compile_with(
                &config.entry,
                &CompileOptions {
                    extensions: config.extensions,
                    fps: config.fps,
                    studio: true,
                    ..CompileOptions::default()
                },
            )?),
        };
        crate::unknown_props::warn_bundle(&bundle);
        let can_direct_seek = bundle.studio && bundle_can_direct_seek(&bundle);
        let can_parallel_step = bundle.studio && bundle_can_parallel_step(&bundle);
        let answers = KitAnswers::default();
        let kit_reads = answers.reads();
        let shared_bakes: crate::driver::SharedBakes = Arc::new(Mutex::new(None));
        let shared_fonts = Arc::new(FontRegistry::new(config.system_fonts));
        let gpu = nsh_render::Gpu::lazy();
        let gpu_active_for_bake = gpu_active_for_bake(config.renderer, allow_software_gpu, || {
            gpu.available().then(|| nsh_render::SharedGpuContext::get().ok().map(|s| s.adapter_info())).flatten()
        });
        let images = ImageStore::default();
        let decoders = DecoderKill::default();
        let cancel = config.cancel.clone();
        let initial_span = config.initial_frame.map(|frame| FrameRange { start: frame, end: frame }.into());
        let mut stepper = Stepper::start_with_runtime(
            &bundle,
            StepSetup {
                scale: config.scale,
                props: props.as_ref(),
                composition: config.composition.as_deref(),
                motion_blur: config.motion_blur,
                system_fonts: config.system_fonts,
                decoders: decoders.clone(),
                gpu: Some(gpu.clone()),
                gpu_views: true,
                warnings: true,
                delay_timeout: config.delay_timeout,
                images: images.clone(),
            },
            StepRuntime {
                answers: answers.clone(),
                shared_fonts: Some(shared_fonts.clone()),
                audio_pass: false,
                frames: initial_span,
                gpu_active: gpu_active_for_bake,
                shared_bakes: Some(shared_bakes.clone()),
                shared_three_assets: None,
            },
            move || cancel.is_cancelled(),
        )?;
        stepper.crop = config.crop;
        stepper.set_strict_gpu(strict_gpu);
        let assets = stepper.assets();
        let painter_reads = assets.reads();
        let meta = stepper.meta().clone();
        let fonts = stepper.fonts();
        let width = ((meta.width as f32) * config.scale).round().max(1.0) as u32;
        let height = ((meta.height as f32) * config.scale).round().max(1.0) as u32;
        let size = FrameSize::new(width, height);
        let studio = Stage::open(
            config.studio.as_ref(),
            StageSetup {
                entry: &config.entry,
                meta: &meta,
                scale: config.scale,
                fonts: fonts.clone(),
                assets: &assets,
                decoders: decoders.clone(),
            },
        )?;
        let painter = FramePainter::new(&assets, fonts, gpu.clone(), images.clone(), config.renderer)
            .with_allow_software_gpu(allow_software_gpu)
            .with_cpu_guard(config.allow_slow_cpu, config.interactive_cpu_prompt);
        let next_frame = stepper.start_frame();
        Ok(Self {
            bundle,
            composition: config.composition,
            scale: config.scale,
            props,
            motion_blur: config.motion_blur,
            system_fonts: config.system_fonts,
            cancel: config.cancel,
            delay_timeout: config.delay_timeout,
            strict_gpu,
            gpu_active_for_bake,
            can_direct_seek,
            can_parallel_step,
            answers,
            kit_reads,
            painter_reads,
            watched_assets: Vec::new(),
            shared_bakes,
            shared_fonts,
            gpu,
            images,
            decoders,
            stepper,
            studio,
            painter,
            meta,
            size,
            next_frame,
            last_frame: None,
            broken: false,
        })
    }

    pub(crate) fn meta(&self) -> &CompositionMeta {
        &self.meta
    }

    pub(crate) fn bundle(&self) -> &Arc<Bundle> {
        &self.bundle
    }

    pub(crate) fn is_broken(&self) -> bool {
        self.broken
    }

    pub(crate) fn set_allow_slow_cpu(&mut self, allow: bool) {
        self.painter.set_allow_slow_cpu(allow);
    }

    pub(crate) fn set_expected_frames(&mut self, frames: u32) {
        self.painter.set_expected_frames(frames);
    }

    pub(crate) fn asset_reads(&self) -> Vec<(PathBuf, Option<Stamp>)> {
        let mut seen = FxHashSet::default();
        let mut out = Vec::new();
        let mut push = |(path, stamp): (PathBuf, Option<Stamp>)| {
            if seen.insert(path.clone()) {
                out.push((path, stamp));
            }
        };
        for entry in self.stepper.assets().reads().list() {
            push(entry);
        }
        for entry in self.painter_reads.list() {
            push(entry);
        }
        for entry in self.kit_reads.list() {
            push(entry);
        }
        for entry in &self.watched_assets {
            push(entry.clone());
        }
        out
    }

    pub(crate) fn render_frame(&mut self, target: &StillTarget) -> Result<StillCapture, Error> {
        let started = Instant::now();
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        check_format(target.format)?;
        resolve_range(Some(FrameRange { start: target.frame, end: target.frame }.into()), &self.meta)?;
        if let Some(crop) = target.crop {
            check_crop(crop, self.size)?;
        }
        let (width, height) = target.scope.map_or((self.size.width, self.size.height), Scope::size);
        if let Some(cached) = &self.last_frame
            && cached.frame == target.frame
            && cached.crop == target.crop
        {
            write_still_frame(&target.output, &cached.image, target.format, target.crop, target.scope)?;
            return Ok(StillCapture {
                summary: StillSummary {
                    frame: target.frame,
                    path: target.output.clone(),
                    width,
                    height,
                    elapsed: started.elapsed(),
                },
                list: target.capture_list.then(|| cached.list.clone()),
                meta_width: self.meta.width,
                meta_height: self.meta.height,
            });
        }
        let (image, list) = match self.step_and_paint(target.frame, target.crop) {
            Ok(pair) => pair,
            Err(error) => {
                self.broken = true;
                return Err(error);
            }
        };
        let returned_list = target.capture_list.then(|| list.clone());
        self.last_frame = Some(CachedStillFrame { frame: target.frame, crop: target.crop, image, list });
        let frame_ref = &self.last_frame.as_ref().expect("cached still frame").image;
        write_still_frame(&target.output, frame_ref, target.format, target.crop, target.scope)?;
        Ok(StillCapture {
            summary: StillSummary {
                frame: target.frame,
                path: target.output.clone(),
                width,
                height,
                elapsed: started.elapsed(),
            },
            list: returned_list,
            meta_width: self.meta.width,
            meta_height: self.meta.height,
        })
    }

    fn step_and_paint(&mut self, frame: u32, crop: Option<Crop>) -> Result<(Frame, DisplayList), Error> {
        if frame < self.next_frame {
            self.rewind(frame)?;
        }
        if frame > self.next_frame {
            if self.next_frame == 0 && self.can_direct_seek {
                self.stepper.seek_for_parallel(0, frame)?;
                self.next_frame = frame;
            } else if self.next_frame > 0 && self.can_parallel_step {
                self.stepper.seek_for_parallel(self.next_frame - 1, frame)?;
                self.next_frame = frame;
            } else {
                for skipped in self.next_frame..frame {
                    self.stepper.step(skipped, false)?;
                    self.next_frame = skipped + 1;
                }
            }
        }
        self.stepper.crop = crop;
        let Some(mut stepped) = self.stepper.step(frame, true)? else {
            return Err(Error::engine(format!("frame {frame} was stepped without a display list")));
        };
        self.next_frame = frame + 1;
        if let Some(studio) = &mut self.studio {
            let overlay = studio.frame(frame)?;
            if !overlay.is_empty() {
                for (list, _) in stepped.parts.iter_mut() {
                    *list = studio_edits::composite(list, &overlay);
                }
                stepped.key = parts_key(stepped.parts.iter().map(|(list, _)| list.hash()), stepped.total);
            }
        }
        let list = stepped
            .parts
            .first()
            .map(|(list, _)| list.clone())
            .ok_or_else(|| Error::engine(format!("frame {frame} has no display list")))?;
        let image = self.painter.paint(&stepped)?;
        Ok((image, list))
    }

    fn rewind(&mut self, frame: u32) -> Result<(), Error> {
        self.watched_assets.extend(self.stepper.assets().reads().list());
        let cancel = self.cancel.clone();
        let mut stepper = Stepper::start_with_runtime(
            &self.bundle,
            StepSetup {
                scale: self.scale,
                props: self.props.as_ref(),
                composition: self.composition.as_deref(),
                motion_blur: self.motion_blur,
                system_fonts: self.system_fonts,
                decoders: self.decoders.clone(),
                gpu: Some(self.gpu.clone()),
                gpu_views: true,
                warnings: true,
                delay_timeout: self.delay_timeout,
                images: self.images.clone(),
            },
            StepRuntime {
                answers: self.answers.clone(),
                shared_fonts: Some(self.shared_fonts.clone()),
                audio_pass: false,
                frames: Some(FrameRange { start: frame, end: frame }.into()),
                gpu_active: self.gpu_active_for_bake,
                shared_bakes: Some(self.shared_bakes.clone()),
                shared_three_assets: None,
            },
            move || cancel.is_cancelled(),
        )?;
        stepper.set_strict_gpu(self.strict_gpu);
        self.next_frame = stepper.start_frame();
        self.stepper = stepper;
        self.last_frame = None;
        Ok(())
    }
}

pub(crate) fn render_stills(
    mut config: StillSessionConfig,
    targets: &[StillTarget],
) -> Result<Vec<StillCapture>, Error> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    for target in targets {
        check_format(target.format)?;
    }
    let mut order: Vec<usize> = (0..targets.len()).collect();
    order.sort_by_key(|&index| (targets[index].frame, index));
    let first = &targets[order[0]];
    config.initial_frame = Some(first.frame);
    config.crop = first.crop;
    let mut session = StillSession::open(config)?;
    session.set_expected_frames(targets.len() as u32);
    let mut slots: Vec<Option<StillCapture>> = (0..targets.len()).map(|_| None).collect();
    for index in order {
        slots[index] = Some(session.render_frame(&targets[index])?);
    }
    Ok(slots.into_iter().map(|slot| slot.expect("rendered target")).collect())
}

pub fn compositions(entry: &Path) -> Result<Vec<CompositionMeta>, Error> {
    compositions_with(entry, &Extensions::default())
}

pub fn compositions_with(entry: &Path, extensions: &Extensions) -> Result<Vec<CompositionMeta>, Error> {
    let bundle = compile_with(entry, &CompileOptions { extensions: extensions.clone(), ..CompileOptions::default() })?;
    compositions_from_bundle(&bundle)
}

pub(crate) fn compositions_from_bundle(bundle: &Bundle) -> Result<Vec<CompositionMeta>, Error> {
    let viewport = Size::new(Points(1920.0), Points(1080.0));
    let mut driver = Driver::start(bundle, viewport, 1.0, nsh_core::ApproxTextEngine)?;
    driver.resolve_compositions(None)?;
    Ok(driver.compositions())
}

#[derive(Debug, Default)]
struct Profiler {
    bundle_ns: AtomicU64,
    audio_prepass_ns: AtomicU64,
    step_ns: AtomicU64,
    paint_ns: AtomicU64,
    encode_ns: AtomicU64,
    cache_hits: AtomicU64,
    zero_copy_frames: AtomicU64,
    vram_bytes: AtomicU64,
    encoder_used: Mutex<Option<String>>,
    bakes: Mutex<BTreeMap<String, BakeTime>>,
}

#[derive(Debug)]
struct BakeTime {
    ms: f64,
    cached: bool,
}

impl Profiler {
    fn add_bakes(&self, reports: &[BakeReport]) {
        let mut bakes = self.bakes.lock().unwrap_or_else(PoisonError::into_inner);
        for report in reports {
            let bake = bakes.entry(report.name.clone()).or_insert(BakeTime { ms: 0.0, cached: true });
            bake.ms = bake.ms.max(report.ms);
            bake.cached &= report.cached;
        }
    }

    fn add_bundle(&self, elapsed: Duration) {
        self.bundle_ns.fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    fn add_audio_prepass(&self, elapsed: Duration) {
        self.audio_prepass_ns.fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    fn add_step(&self, elapsed: Duration) {
        self.step_ns.fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    fn add_paint(&self, elapsed: Duration) {
        self.paint_ns.fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    fn add_encode(&self, elapsed: Duration) {
        self.encode_ns.fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    fn record_cache_hit(&self) {
        self.cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn record_zero_copy(&self) {
        self.zero_copy_frames.fetch_add(1, Ordering::Relaxed);
    }

    fn record_vram_bytes(&self, bytes: u64) {
        self.vram_bytes.fetch_max(bytes, Ordering::Relaxed);
    }

    fn set_encoder_used(&self, encoder: impl Into<String>) {
        let mut slot = self.encoder_used.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(encoder.into());
        }
    }

    fn encoder_used(&self) -> Option<String> {
        self.encoder_used.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn report(&self, total: Duration, outcome: &RunOutcome, deduped: u32, fps: f64) -> Value {
        let bakes = self.bakes.lock().unwrap_or_else(PoisonError::into_inner);
        let audio_ms = ns_to_ms(self.audio_prepass_ns.load(Ordering::Relaxed));
        let vram_bytes = self.vram_bytes.load(Ordering::Relaxed).max(outcome.vram_bytes);
        let encoder_used = outcome.encoder_used.clone().or_else(|| self.encoder_used());
        json!({
            "bake_ms": bakes.values().map(|bake| bake.ms).sum::<f64>(),
            "bake_cached": bakes.values().filter(|bake| bake.cached).count(),
            "bundle_ms": ns_to_ms(self.bundle_ns.load(Ordering::Relaxed)),
            "audio_ms": audio_ms,
            "audio_prepass_ms": audio_ms,
            "step_ms": ns_to_ms(self.step_ns.load(Ordering::Relaxed)),
            "paint_ms": ns_to_ms(self.paint_ns.load(Ordering::Relaxed)),
            "encode_ms": ns_to_ms(self.encode_ns.load(Ordering::Relaxed)),
            "total_ms": total.as_secs_f64() * 1000.0,
            "frames": outcome.frames,
            "held_frames": deduped,
            "cache_hits": self.cache_hits.load(Ordering::Relaxed),
            "zero_copy_frames": self.zero_copy_frames.load(Ordering::Relaxed),
            "vram_bytes": vram_bytes,
            "size_bytes": outcome.size_bytes,
            "width": outcome.width,
            "height": outcome.height,
            "fps": fps,
            "segments": outcome.segments,
            "renderer_used": outcome.renderer_used,
            "gpu_adapter": outcome.gpu_adapter.as_ref().map(|adapter| adapter.name.as_str()),
            "gpu_device_type": outcome.gpu_adapter.as_ref().map(|adapter| adapter.device_type),
            "gpu_backend": outcome.gpu_adapter.as_ref().map(|adapter| adapter.backend),
            "encoder_used": encoder_used,
            "warnings": outcome.warnings,
        })
    }
}

fn ns_to_ms(ns: u64) -> f64 {
    ns as f64 / 1_000_000.0
}

fn write_timings(path: &Path, report: &Value) -> Result<(), Error> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    }
    let mut text = serde_json::to_string_pretty(report)
        .map_err(|error| Error::engine(format!("formatting timings JSON: {error}")))?;
    text.push('\n');
    std::fs::write(path, text).map_err(|error| Error::io(format!("writing {}", path.display()), error))
}

#[derive(Clone, Debug)]
struct RunConfig {
    entry: PathBuf,
    bundle: Option<Arc<Bundle>>,
    shared_setup: Option<SharedRenderSetup>,
    composition: Option<String>,
    scale: f32,
    fps: Option<f64>,
    props: Option<Value>,
    frames: Option<FrameSpan>,
    delay_timeout: Duration,
    concurrency: Option<usize>,
    frame_hashes: Option<PathBuf>,
    motion_blur: Option<MotionBlur>,
    system_fonts: bool,
    cancel: Cancel,
    extensions: Extensions,
    segments: Segments,
    profiler: Arc<Profiler>,
    renderer: Renderer,
    allow_software_gpu: bool,
    allow_slow_cpu: bool,
    interactive_cpu_prompt: bool,
    studio: Option<(String, EditDocument)>,
    mode: Mode,
}

#[derive(Clone, Debug)]
enum Mode {
    Video {
        output: PathBuf,
        codec: Codec,
        crf: Option<u8>,
        bitrate: Option<u64>,
        hardware: Hardware,
        backend: Backend,
        encoding: Encoding,
        null_encoder: bool,
        cache: Option<PathBuf>,
        spherical: Option<SphericalProjection>,
        subtitles: Vec<SubtitleTrack>,
        sized: bool,
    },
    Sequence {
        dir: PathBuf,
        format: ImageFormat,
        every: u32,
        pattern: Option<String>,
    },
    Still {
        path: PathBuf,
        format: ImageFormat,
        crop: Option<Crop>,
        scope: Option<Scope>,
    },
}

struct RunOutcome {
    output: PathBuf,
    frames: u32,
    width: u32,
    height: u32,
    segments: u32,
    renderer_used: &'static str,
    gpu_adapter: Option<nsh_render::GpuAdapterInfo>,
    encoder_used: Option<String>,
    vram_bytes: u64,
    size_bytes: u64,
    warnings: Vec<String>,
    left_out: Vec<(String, u64)>,
    audio_left_out: bool,
}

pub(crate) const LEFT_OUT: [&str; 5] = ["Component", "ComponentProps", "NativeProps", "GpuView", "Navigation header"];

pub(crate) fn left_out(views: impl Fn(&str) -> usize) -> Vec<(String, u64)> {
    LEFT_OUT
        .iter()
        .filter_map(|kind| {
            let count = views(kind);
            (count > 0).then(|| ((*kind).to_owned(), count as u64))
        })
        .collect()
}

const MAX_SCROLL_ROUNDS: usize = 4;

fn report_shaders(
    driver: &mut Driver<SkiaTextEngine>,
    scene: &mut Scene,
    gpu: Option<&nsh_render::Gpu>,
    checked: &mut bool,
) -> Result<(), Error> {
    for (id, revision) in scene.take_new_shaders() {
        let Some(gpu) = gpu else {
            driver.report_shader_ready(id, revision);
            continue;
        };
        require_gpu(gpu, checked)?;
        let Some(shader) = scene.shader_program(id) else {
            continue;
        };
        if let Err(message) = gpu.prepare(&shader) {
            return Err(Error::Render(nsh_render::RenderError::shader(message)));
        }
        driver.report_shader_ready(id, revision);
    }
    Ok(())
}

fn require_gpu(gpu: &nsh_render::Gpu, checked: &mut bool) -> Result<(), Error> {
    if *checked {
        return Ok(());
    }
    if !gpu.available() {
        return Err(Error::Render(nsh_render::RenderError::shader(nsh_render::NO_ADAPTER)));
    }
    *checked = true;
    Ok(())
}

fn report_scrolls<M: nsh_core::TextEngine + 'static>(
    driver: &mut Driver<M>,
    scene: &mut Scene,
    time: f64,
) -> Result<(), Error> {
    let mut parked = Vec::new();
    for round in 0..MAX_SCROLL_ROUNDS {
        let events = scene.take_scroll_events();
        if events.is_empty() {
            break;
        }
        if round == 0 {
            parked = driver.take_pending();
        }
        for event in events {
            driver.report_scroll(event.id, event.offset, event.applied);
        }
        for batch in driver.settle_batches()? {
            scene.apply(&batch);
        }
        let finished = scene.tick(time);
        driver.report_finished(finished)?;
        parked.extend(driver.take_pending());
    }
    driver.restore_pending(parked);
    Ok(())
}

#[derive(Debug)]
enum Event {
    Encoders(Vec<EncoderCancel>),
    Decoders(DecoderKill),
    Stepped { frame: u32, total: u32 },
    Wrote { duplicate: bool },
    Hash { index: u32, digest: [u8; 32] },
}

#[derive(Default)]
struct Failures {
    first: Mutex<Option<Error>>,
    failed: AtomicBool,
}

type FailureSlot = Arc<Failures>;

fn record_failure(slot: &FailureSlot, error: Error) {
    {
        let mut failure = slot.first.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if failure.is_none() {
            *failure = Some(error);
        }
    }
    slot.failed.store(true, Ordering::Release);
}

enum Task {
    Paint { sink: Arc<Sink>, index: u32, key: [u8; 32], list: DisplayList, on_gpu: bool },
    Blend { sink: Arc<Sink>, index: u32, key: [u8; 32], parts: Vec<(DisplayList, u32)>, total: u32, on_gpu: bool },
    Duplicate { sink: Arc<Sink>, index: u32 },
}

struct FrameJob {
    index: u32,
    kind: FrameKind,
    _in_flight: Option<InFlightGuard>,
}

enum FrameKind {
    Paint(Frame),
    Duplicate,
}

#[derive(Clone)]
enum Sink {
    Pump {
        sender: SyncSender<FrameJob>,
        #[cfg(target_os = "linux")]
        nvenc_pool: Option<Arc<OnceLock<nsh_media::NvencPixelPool>>>,
    },
    Sequence {
        sequence: ImageSequence,
        flatten: bool,
    },
    Still {
        path: PathBuf,
        format: ImageFormat,
        crop: Option<Crop>,
        scope: Option<Scope>,
    },
}

impl Sink {
    fn pump(sender: SyncSender<FrameJob>) -> Self {
        Self::Pump {
            sender,
            #[cfg(target_os = "linux")]
            nvenc_pool: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn nvenc_pool(&self) -> Option<&nsh_media::NvencPixelPool> {
        match self {
            Self::Pump { nvenc_pool: Some(cell), .. } => cell.get(),
            _ => None,
        }
    }

    fn store(
        &self,
        index: u32,
        frame: Frame,
        events: &Sender<Event>,
        in_flight: Option<InFlightGuard>,
    ) -> Result<(), Error> {
        match self {
            Self::Pump { sender, .. } => sender
                .send(FrameJob { index, kind: FrameKind::Paint(frame), _in_flight: in_flight })
                .map_err(|_| Error::Media(nsh_media::MediaError::writer(PUMP_STOPPED))),
            Self::Sequence { sequence, flatten } => {
                let frame = if *flatten { flatten_over_black(&frame)? } else { frame };
                sequence.write(u64::from(index), &frame)?;
                let _ = events.send(Event::Wrote { duplicate: false });
                Ok(())
            }
            Self::Still { path, format, crop, scope } => {
                write_still_frame(path, &frame, *format, *crop, *scope)?;
                let _ = events.send(Event::Wrote { duplicate: false });
                Ok(())
            }
        }
    }

    fn duplicate(&self, index: u32, in_flight: Option<InFlightGuard>) -> Result<(), Error> {
        let Self::Pump { sender, .. } = self else {
            unreachable!("a still sink cannot receive a held frame");
        };
        sender
            .send(FrameJob { index, kind: FrameKind::Duplicate, _in_flight: in_flight })
            .map_err(|_| Error::Media(nsh_media::MediaError::writer(PUMP_STOPPED)))
    }
}

fn write_still_frame(
    path: &Path,
    frame: &Frame,
    format: ImageFormat,
    crop: Option<Crop>,
    scope: Option<Scope>,
) -> Result<(), Error> {
    let cropped;
    let frame = match crop {
        Some(crop) => {
            cropped = nsh_media::crop(frame, crop.x, crop.y, crop.width, crop.height)?;
            &cropped
        }
        None => frame,
    };
    let scoped;
    let frame = match scope {
        Some(scope) => {
            scoped = scope.draw(&flatten_over_black(frame)?)?;
            &scoped
        }
        None => frame,
    };
    match format {
        ImageFormat::Png => nsh_media::write_png(path, frame)?,
        ImageFormat::Jpeg { quality } => {
            write_jpeg(path, &flatten_over_black(frame)?, quality)?;
        }
        ImageFormat::WebP { quality } => {
            let bytes = encode_webp(frame, quality)?;
            std::fs::write(path, bytes).map_err(|error| Error::io(format!("writing {}", path.display()), error))?;
        }
    }
    Ok(())
}

fn check_subtitles(job: &RenderJob) -> Result<(), Error> {
    if job.subtitles.is_empty() {
        return Ok(());
    }
    subtitle_codec(Container::from_path(&job.output).map_err(Error::Media)?).map_err(Error::Media)?;
    if job.frames.is_some() {
        return Err(Error::invalid("--subtitles cannot be used with --frames"));
    }
    // why: ffmpeg's stream copy drops the parameter sets of an HEVC alpha layer, which loses the transparency.
    if job.codec == Codec::HevcAlpha {
        return Err(Error::invalid("--subtitles cannot be used with hevc-alpha; use --codec prores4444"));
    }
    if !ffmpeg_installed() {
        return Err(Error::invalid("--subtitles needs ffmpeg (set FFMPEG)"));
    }
    match job.subtitles.iter().find(|track| !track.path.is_file()) {
        Some(track) => Err(Error::invalid(format!("no subtitle file at {}", track.path.display()))),
        None => Ok(()),
    }
}

fn check_hardware_preflight(backend: Backend, hardware: Hardware, codec: Codec, target_os: &str) -> Result<(), Error> {
    // why: ffmpeg has no software encoder for HEVC with alpha, so this is refused before the engine starts.
    if codec == Codec::HevcAlpha && !matches!(hardware, Hardware::Auto | Hardware::VideoToolbox) {
        return Err(Error::invalid("HEVC with alpha needs VideoToolbox; use --hardware auto"));
    }
    if backend == Backend::Native {
        match target_os {
            // why: AVFoundation ignores the hardware choice.
            "macos" if hardware != Hardware::Auto => {
                return Err(Error::invalid(
                    "--hardware selects the ffmpeg encoder's VideoToolbox or software path; drop it with --encoder native",
                ));
            }
            "windows" => match hardware {
                Hardware::VideoToolbox => {
                    return Err(Error::invalid("--hardware videotoolbox is only available on macOS"));
                }
                Hardware::Vaapi => return Err(Error::invalid("--hardware vaapi is only available on Linux")),
                Hardware::Auto | Hardware::Software | Hardware::Nvenc | Hardware::Qsv | Hardware::Amf => {}
            },
            "linux" => match hardware {
                Hardware::VideoToolbox => {
                    return Err(Error::invalid("--hardware videotoolbox is only available on macOS"));
                }
                Hardware::Qsv => {
                    return Err(Error::invalid(
                        "--hardware qsv is not supported by the Linux native encoder; use --encoder ffmpeg or --hardware auto",
                    ));
                }
                Hardware::Amf => {
                    return Err(Error::invalid(
                        "--hardware amf is not supported by the Linux native encoder; use --encoder ffmpeg or --hardware auto",
                    ));
                }
                Hardware::Auto | Hardware::Software | Hardware::Nvenc | Hardware::Vaapi => {}
            },
            _ => match hardware {
                Hardware::VideoToolbox => {
                    return Err(Error::invalid("--hardware videotoolbox is only available on macOS"));
                }
                Hardware::Vaapi => return Err(Error::invalid("--hardware vaapi is only available on Linux")),
                Hardware::Nvenc => {
                    return Err(Error::invalid("--hardware nvenc is only available on Linux and Windows"));
                }
                Hardware::Qsv => return Err(Error::invalid("--hardware qsv is only available on Linux and Windows")),
                Hardware::Amf => return Err(Error::invalid("--hardware amf is only available on Windows and Linux")),
                Hardware::Auto | Hardware::Software => {}
            },
        }
        return Ok(());
    }
    match hardware {
        Hardware::Auto | Hardware::Software => Ok(()),
        Hardware::VideoToolbox => {
            if target_os != "macos" {
                return Err(Error::invalid("--hardware videotoolbox is only available on macOS"));
            }
            if !matches!(
                codec,
                Codec::H264
                    | Codec::Hevc
                    | Codec::HevcAlpha
                    | Codec::ProRes422
                    | Codec::ProRes422Standard
                    | Codec::ProResLt
                    | Codec::ProResProxy
                    | Codec::ProRes4444
            ) {
                return Err(Error::invalid(format!("VideoToolbox cannot encode {codec}; use --hardware software")));
            }
            Ok(())
        }
        Hardware::Nvenc => {
            if !matches!(target_os, "linux" | "windows") {
                return Err(Error::invalid("--hardware nvenc is only available on Linux and Windows"));
            }
            if !matches!(codec, Codec::H264 | Codec::Hevc | Codec::Av1) {
                return Err(Error::invalid(format!("NVENC cannot encode {codec}; use --hardware software")));
            }
            Ok(())
        }
        Hardware::Qsv => {
            if !matches!(target_os, "linux" | "windows") {
                return Err(Error::invalid("--hardware qsv is only available on Linux and Windows"));
            }
            if !matches!(codec, Codec::H264 | Codec::Hevc) {
                return Err(Error::invalid(format!("QSV cannot encode {codec}; use --hardware software")));
            }
            Ok(())
        }
        Hardware::Amf => {
            if !matches!(target_os, "linux" | "windows") {
                return Err(Error::invalid("--hardware amf is only available on Windows and Linux"));
            }
            if !matches!(codec, Codec::H264 | Codec::Hevc) {
                return Err(Error::invalid(format!("AMF cannot encode {codec}; use --hardware software")));
            }
            Ok(())
        }
        Hardware::Vaapi => {
            if target_os != "linux" {
                return Err(Error::invalid("--hardware vaapi is only available on Linux"));
            }
            if !matches!(codec, Codec::H264 | Codec::Hevc) {
                return Err(Error::invalid(format!("VAAPI cannot encode {codec}; use --hardware software")));
            }
            Ok(())
        }
    }
}

fn check_job(job: &RenderJob) -> Result<(), Error> {
    check_subtitles(job)?;
    nsh_media::check_backend(job.backend, job.codec).map_err(Error::Media)?;
    // why: AVAssetWriter writes HEVC with alpha to .mov only.
    if job.codec == Codec::HevcAlpha
        && job.backend == Backend::Native
        && matches!(nsh_media::Container::from_path(&job.output), Ok(nsh_media::Container::Mp4))
    {
        return Err(Error::invalid(
            "the native encoder writes HEVC with alpha to .mov only; use .mov or --encoder ffmpeg",
        ));
    }
    check_hardware_preflight(job.backend, job.hardware, job.codec, std::env::consts::OS)
}

fn spawn(
    config: RunConfig,
    mut progress: impl FnMut(Progress) + Send + 'static,
) -> Result<(RunOutcome, u32, u32), Error> {
    let hash_path = config.frame_hashes.clone();
    let cancel = config.cancel.clone();
    let (events, received) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("supermotion-engine".into())
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || run(config, events))
        .map_err(|error| Error::io("spawning the render thread", error))?;

    let mut state = Progress::default();
    let mut hashes: BTreeMap<u32, [u8; 32]> = BTreeMap::new();
    let mut encoders: Vec<EncoderCancel> = Vec::new();
    let mut decoders: Vec<DecoderKill> = Vec::new();
    let mut cancelled_at: Option<Instant> = None;
    loop {
        let event = match received.recv_timeout(CANCEL_POLL) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let mut changed = false;
        match event {
            Some(Event::Encoders(cancels)) => encoders.extend(cancels),
            Some(Event::Decoders(kill)) => decoders.push(kill),
            Some(Event::Stepped { frame, total }) => {
                state.frame = frame;
                state.total = total;
                changed = true;
            }
            Some(Event::Wrote { duplicate }) => {
                if duplicate {
                    state.deduped += 1;
                } else {
                    state.painted += 1;
                }
                changed = true;
            }
            Some(Event::Hash { index, digest }) => {
                hashes.insert(index, digest);
                changed = true;
            }
            None => {}
        }
        if changed {
            progress(state);
        }
        if cancelled_at.is_none() && cancel.is_cancelled() {
            cancelled_at = Some(Instant::now());
        }
        if cancelled_at.is_some() {
            for decoders in &decoders {
                decoders.kill_all();
            }
        }
        if cancelled_at.is_some_and(|at| at.elapsed() >= CANCEL_GRACE) {
            for cancel in encoders.drain(..) {
                cancel.kill();
            }
        }
    }

    let outcome = match handle.join() {
        Ok(result) => result?,
        Err(_) => return Err(Error::engine("the render thread panicked")),
    };
    if let Some(path) = hash_path {
        write_hashes(&path, &hashes)?;
    }
    Ok((outcome, state.painted, state.deduped))
}

fn run(config: RunConfig, events: Sender<Event>) -> Result<RunOutcome, Error> {
    let cancel = config.cancel.clone();
    let scale = config.scale;
    let sized = matches!(config.mode, Mode::Video { sized: true, .. });
    let mut composition = None;
    match run_pass(config, events, &mut composition) {
        Err(error) if cancel.is_cancelled() && !matches!(error, Error::Cancelled) => Err(Error::Cancelled),
        result => result.map_err(|error| match composition {
            Some(composition) => with_even_sides_advice(error, composition, scale, sized),
            None => error,
        }),
    }
}

fn with_even_sides_advice(error: Error, composition: (u32, u32), scale: f32, sized: bool) -> Error {
    let Error::Media(media) = &error else { return error };
    let text = media.to_string();
    match text.strip_prefix(media.code()).and_then(|rest| rest.strip_prefix(": ")) {
        Some(message) if media.code() == nsh_media::code::INVALID_CONFIG && message.contains(" even ") => {
            let advice = even_sides_advice(composition, scale, sized);
            Error::Media(nsh_media::MediaError::invalid_config(format!("{message}; {advice}")))
        }
        _ => error,
    }
}

fn even_sides_advice((width, height): (u32, u32), scale: f32, sized: bool) -> String {
    if sized {
        let (mut divisor, mut rest) = (width, height);
        while rest != 0 {
            (divisor, rest) = (rest, divisor % rest);
        }
        let (step_width, step_height) = (2 * width / divisor, 2 * height / divisor);
        let steps = (width as f32 * scale / step_width as f32).round().max(1.0) as u32;
        let (width, height) = (step_width * steps, step_height * steps);
        return format!("a size of {width}x{height} keeps the proportions with even sides");
    }
    let even = even_scale(width, height, scale);
    let side = |pixels: u32| (pixels as f32 * even).round().max(1.0) as u32;
    let (width, height) = (side(width), side(height));
    if width.is_multiple_of(2) && height.is_multiple_of(2) {
        format!("a scale of {even} gives {width}x{height}")
    } else {
        "choose a scale that gives an even width and height".to_owned()
    }
}

fn run_pass(
    mut config: RunConfig,
    events: Sender<Event>,
    composition: &mut Option<(u32, u32)>,
) -> Result<RunOutcome, Error> {
    config.props = props_over_studio(config.studio.as_ref(), config.props.take());
    if config.cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if !config.scale.is_finite() || config.scale <= 0.0 {
        return Err(Error::invalid(format!("scale must be positive, got {}", config.scale)));
    }
    let cores = thread::available_parallelism().map_or(1, std::num::NonZero::get);
    if let Some(explicit) = config.concurrency
        && !(1..=MAX_CONCURRENCY).contains(&explicit)
    {
        return Err(Error::invalid(format!("concurrency must be between 1 and {MAX_CONCURRENCY}, got {explicit}")));
    }
    if let Some(blur) = config.motion_blur {
        MotionBlur::new(blur.samples, blur.shutter_angle)?;
    }
    if let Mode::Sequence { format, .. } | Mode::Still { format, .. } = &config.mode {
        check_format(*format)?;
    }
    if let Mode::Sequence { every: 0, .. } = &config.mode {
        return Err(Error::invalid("--every must be at least 1"));
    }
    let allow_software_gpu = config.allow_software_gpu || env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU");
    let strict_gpu = config.renderer == Renderer::Gpu || env_truthy("SUPERMOTION_STRICT_GPU");
    let mut gpu_adapter = None;
    if config.renderer == Renderer::Gpu {
        let info = if let Some(info) = config.shared_setup.as_ref().and_then(|s| s.gpu_checked.clone()) {
            info
        } else {
            let info = gpu_ready_checked(allow_software_gpu)?;
            if let Some(warning) = cpu_gpu_adapter_warning(&info) {
                log::warn!(target: USER_LOG_TARGET, "{warning}");
            }
            info
        };
        if let Ok(shared) = nsh_render::SharedGpuContext::get() {
            shared.reset_peak_vram_bytes();
        }
        gpu_adapter = Some(info);
    }
    let is_discrete_vulkan = cfg!(any(target_os = "linux", target_os = "windows"))
        && gpu_adapter.as_ref().is_some_and(|info| info.device_type == "discrete" && info.backend == "vulkan");
    let concurrency = config
        .concurrency
        .unwrap_or_else(|| default_concurrency_for(config.renderer, &config.mode, cores, is_discrete_vulkan));
    let gpu_concurrency =
        gpu_concurrency_for(config.renderer, config.concurrency, concurrency, cores, is_discrete_vulkan);
    let profiler = config.profiler.clone();
    let video = matches!(config.mode, Mode::Video { .. });
    let null_encoder = matches!(config.mode, Mode::Video { null_encoder: true, .. });
    let output = match &config.mode {
        Mode::Video { output, .. } => output.clone(),
        Mode::Sequence { dir, .. } => dir.clone(),
        Mode::Still { path, .. } => path.clone(),
    };

    let bundle_started = Instant::now();
    let use_studio_tracks = !matches!(&config.mode, Mode::Video { cache: Some(_), .. });
    let bundle = match config.bundle {
        Some(bundle) => bundle,
        None => Arc::new(compile_with(
            &config.entry,
            &CompileOptions {
                extensions: config.extensions.clone(),
                fps: config.fps,
                studio: use_studio_tracks,
                ..CompileOptions::default()
            },
        )?),
    };
    profiler.add_bundle(bundle_started.elapsed());
    crate::unknown_props::warn_bundle(&bundle);
    let muted = matches!(&config.mode, Mode::Video { encoding, .. } if encoding.muted);
    let silent = matches!(config.mode, Mode::Video { codec: Codec::Gif | Codec::WebpAnim | Codec::Apng, .. });
    let answers = KitAnswers::default();
    let kit_reads = answers.reads();
    let shared_bakes: crate::driver::SharedBakes = Arc::new(Mutex::new(None));
    let shared_fonts =
        config.shared_setup.as_ref().map_or_else(|| SharedFonts::lazy(config.system_fonts), |s| s.fonts.clone());
    let needs_audio_pass = should_run_audio_pass(video, muted, null_encoder, &bundle);
    let overlap_audio = needs_audio_pass
        && !silent
        && !null_encoder
        // why: the sound is added by copying the finished video, which is proven only for the codecs --segments joins.
        && matches!(
            &config.mode,
            Mode::Video { backend, codec: Codec::H264 | Codec::Hevc | Codec::Vp9 | Codec::Av1, .. }
                if *backend == Backend::Ffmpeg || (*backend == Backend::Auto && ffmpeg_installed())
        );
    let mut pending_audio = if overlap_audio {
        Some(spawn_audio_pass(
            bundle.clone(),
            OwnedAudioPass {
                answers: answers.clone(),
                fonts: shared_fonts.clone(),
                props: config.props.clone(),
                composition: config.composition.clone(),
                scale: config.scale,
                delay_timeout: config.delay_timeout,
            },
            config.cancel.clone(),
            profiler.clone(),
        )?)
    } else {
        None
    };
    let (mut audio, audio_meta) = if needs_audio_pass && pending_audio.is_none() {
        let audio_started = Instant::now();
        let (clips, meta, bakes) = collect_audio_with_fonts(
            &bundle,
            AudioPass {
                answers: answers.clone(),
                props: config.props.as_ref(),
                composition: config.composition.as_deref(),
                system_fonts: config.system_fonts,
                scale: config.scale,
                delay_timeout: config.delay_timeout,
            },
            Some(shared_fonts.clone()),
            &config.cancel,
        )?;
        profiler.add_audio_prepass(audio_started.elapsed());
        profiler.add_bakes(&bakes);
        (clips, Some(meta))
    } else {
        (Vec::new(), None)
    };

    let gpu = config.shared_setup.as_ref().map_or_else(nsh_render::Gpu::lazy, |s| s.gpu.clone());
    let gpu_active_for_bake = gpu_active_for_bake(config.renderer, allow_software_gpu, || {
        gpu.available().then(|| nsh_render::SharedGpuContext::get().ok().map(|s| s.adapter_info())).flatten()
    });
    let images = ImageStore::default();
    let decoders_killer = DecoderKill::default();
    let _ = events.send(Event::Decoders(decoders_killer.clone()));
    let cancel = config.cancel.clone();
    let step_start_started = Instant::now();
    let shared_fonts_arc = shared_fonts.get().clone();
    let mut stepper = Stepper::start_with_runtime(
        &bundle,
        StepSetup {
            scale: config.scale,
            props: config.props.as_ref(),
            composition: config.composition.as_deref(),
            motion_blur: config.motion_blur,
            system_fonts: config.system_fonts,
            decoders: decoders_killer.clone(),
            gpu: Some(gpu.clone()),
            gpu_views: true,
            warnings: true,
            delay_timeout: config.delay_timeout,
            images: images.clone(),
        },
        StepRuntime {
            answers: answers.clone(),
            shared_fonts: Some(shared_fonts_arc.clone()),
            audio_pass: false,
            frames: config.frames,
            gpu_active: gpu_active_for_bake,
            shared_bakes: Some(shared_bakes.clone()),
            shared_three_assets: None,
        },
        move || cancel.is_cancelled(),
    )?;
    if let Mode::Still { crop, .. } = &config.mode {
        stepper.crop = *crop;
    }
    stepper.set_strict_gpu(strict_gpu);
    profiler.add_step(step_start_started.elapsed());
    profiler.add_bakes(stepper.bake_reports());
    if let Some(expected) = audio_meta.filter(|expected| expected != stepper.meta()) {
        return Err(Error::Metadata(format!(
            "composition `{}` resolved differently in the audio pre-pass and the frames",
            expected.id
        )));
    }
    let assets = stepper.assets();
    let meta = stepper.meta().clone();
    let fonts = stepper.fonts();
    let mut studio = Stage::open(
        config.studio.as_ref(),
        StageSetup {
            entry: &config.entry,
            meta: &meta,
            scale: config.scale,
            fonts: fonts.clone(),
            assets: &assets,
            decoders: decoders_killer.clone(),
        },
    )?;
    let studio_audio = if video && !muted { studio.as_ref().map_or_else(Vec::new, Stage::sounds) } else { Vec::new() };
    let range = resolve_range(config.frames, &meta)?;
    if let Mode::Sequence { every, .. } = &config.mode
        && painted_frames(range, *every) == 0
    {
        return Err(Error::invalid(format!(
            "--every {every} selects no frame of the range {}-{}",
            range.start, range.end
        )));
    }
    *composition = Some((meta.width, meta.height));
    let width = ((meta.width as f32) * config.scale).round().max(1.0) as u32;
    let height = ((meta.height as f32) * config.scale).round().max(1.0) as u32;
    let size = FrameSize::new(width, height);
    if let Mode::Still { crop: Some(crop), .. } = &config.mode {
        check_crop(*crop, size)?;
    }
    let background = meta.background.0.to_be_bytes();
    let alpha_background = background[3] < 255;
    // why: ffmpeg keeps VP9 alpha as yuva420p; a codec without alpha is flattened over black.
    let video_flatten = match &config.mode {
        Mode::Video { codec, .. } => {
            alpha_background
                && !matches!(
                    codec,
                    Codec::HevcAlpha | Codec::ProRes4444 | Codec::Vp9 | Codec::Gif | Codec::WebpAnim | Codec::Apng
                )
        }
        _ => false,
    };

    if pending_audio.is_none() {
        audio.extend(studio_audio.iter().cloned());
    }
    let audio_left_out = silent && !audio.is_empty();
    let counts = match &config.mode {
        Mode::Video { codec, backend, hardware, null_encoder, cache, .. } => {
            let is_hw_encoder = !*null_encoder
                && matches!(
                    nsh_media::resolve_hardware(*codec, *hardware),
                    Ok(Hardware::Nvenc | Hardware::Qsv | Hardware::Amf | Hardware::Vaapi)
                );
            let chosen = effective_segments(config.segments, range.count(), cache.is_some(), is_hw_encoder);
            let counts = segment_frame_counts(chosen, range.count(), meta.fps, size)?;
            if !*null_encoder && !matches!(config.segments, Segments::Off) {
                check_segmenting(*codec, *backend, *hardware)?;
            }
            counts
        }
        Mode::Sequence { .. } | Mode::Still { .. } => vec![range.count()],
    };
    let mut first = Vec::with_capacity(counts.len());
    let mut next_first = range.start;
    for &count in &counts {
        first.push(next_first);
        next_first += count;
    }
    let planar_wanted = !null_encoder
        && !alpha_background
        && config.frame_hashes.is_none()
        && size.width.is_multiple_of(2)
        && size.height.is_multiple_of(2)
        && matches!(
            &config.mode,
            Mode::Video { codec: Codec::H264 | Codec::Hevc | Codec::Vp9 | Codec::Av1, backend, encoding, .. }
                if (*backend == Backend::Ffmpeg || *backend == Backend::Auto && ffmpeg_installed())
                    && encoding.pixel_format.is_none_or(|format| format == PixelFormat::Yuv420p)
        );
    let layout = match &config.mode {
        Mode::Video { codec, hardware, .. } if planar_wanted => yuv_layout(*codec, *hardware),
        _ => FrameLayout::Rgba,
    };
    let window = segment_window(config.segments, counts.len(), concurrency, cores);
    if video
        && !null_encoder
        && let Some(warning) = segments_exceed_cores_warning(config.segments, counts.len(), window, cores)
    {
        log::warn!(target: USER_LOG_TARGET, "{warning}");
    }
    // why: x264 writes its thread count into the stream, so it must not follow --concurrency as the window does.
    let seg_threads = segment_threads(segment_window(config.segments, counts.len(), usize::MAX, cores), cores);
    // why: ffmpeg wants its audio inputs when it starts, so a sound still being collected is added to the finished video.
    let split_audio = counts.len() == 1 && pending_audio.is_some();
    let failures: FailureSlot = Arc::default();
    let mut partial: Option<PartialVideo> = None;
    let mut segment_dir: Option<PartialVideo> = None;
    let mut join: Option<JoinPlan> = None;
    let mut subtitles_inlined = false;
    let mut pending_seg_audio: Option<PendingSegmentAudio> = None;
    let mut cached_lanes = vec![false; counts.len()];
    let mut segment_commits: Option<Arc<SegmentCommits>> = None;
    let paints_on_gpu = Arc::new(AtomicBool::new(false));
    let used_gpu = Arc::new(AtomicBool::new(false));
    let target = match &config.mode {
        Mode::Video { null_encoder: true, .. } => LaneTarget::Null,
        Mode::Video {
            output, codec, crf, bitrate, hardware, backend, encoding, cache, spherical, subtitles, ..
        } => {
            let fps = fps_from_f64(meta.fps)?;
            check_output(output)?;
            if let Some(format) = encoding.pixel_format
                && *codec == Codec::Vp9
                && alpha_background
                && format != PixelFormat::Yuva420p
            {
                return Err(Error::invalid(format!(
                    "--pixel-format {format} would drop the alpha of this transparent composition, which VP9 keeps as yuva420p; leave --pixel-format unset or make the background opaque"
                )));
            }
            let temp = partial_path(output)
                .map_err(|error| Error::io(format!("reserving a partial video next to {}", output.display()), error))?;
            partial = Some(PartialVideo { path: temp.clone(), cancel: config.cancel.clone(), keep: false });
            config.cancel.open_partial(temp.clone());
            let segmented = counts.len() > 1;
            let extension = output.extension().and_then(OsStr::to_str).unwrap_or_default();
            let directory = if segmented || split_audio {
                let parent = output.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
                let directory = tempfile::Builder::new()
                    .prefix(&format!("{}{}-", crate::leftovers::SEGMENTS_PREFIX, std::process::id()))
                    .tempdir_in(parent)
                    .map_err(|error| Error::io("creating the segment directory", error))?
                    .keep();
                segment_dir =
                    Some(PartialVideo { path: directory.clone(), cancel: config.cancel.clone(), keep: false });
                config.cancel.open_partial(directory.clone());
                Some(directory)
            } else {
                None
            };
            let files: Vec<PathBuf> = if let Some(directory) = directory.as_ref().filter(|_| segmented) {
                let trackable = config.extensions.ui_sets().len() == Extensions::default().ui_sets().len();
                if cache.is_some() && !trackable {
                    log::warn!(
                        target: USER_LOG_TARGET,
                        "--cache is off for this render: the app's native modules can read files the cache cannot follow"
                    );
                }
                if let Some(cache_dir) = cache.as_ref().filter(|_| trackable) {
                    std::fs::create_dir_all(cache_dir)
                        .map_err(|error| Error::io(format!("creating segment cache {}", cache_dir.display()), error))?;
                    // why: ffmpeg resolves a concat list's relative paths against the list's directory, so cache paths are canonical.
                    let cache_dir = canonical(cache_dir).map_err(|error| {
                        Error::io(format!("resolving segment cache {}", cache_dir.display()), error)
                    })?;
                    let bundle_bytes = deterministic_bundle_bytes(&bundle);
                    let mut props_json = Vec::new();
                    match &config.props {
                        Some(value) => write_canonical_json(value, &mut props_json),
                        None => props_json.extend_from_slice(b"null"),
                    }
                    let font_fp = font_fingerprint(&assets, &fonts)?;
                    let store = SegmentStore::new(cache_dir, extension, &format!("{:?} {layout:?}", config.renderer));
                    let pix_fmt = effective_pixel_format(*codec, alpha_background, encoding.pixel_format);
                    let mut studio_json = Vec::new();
                    match &config.studio {
                        Some((_, document)) => write_canonical_json(&document.to_value(), &mut studio_json),
                        None => studio_json.extend_from_slice(b"null"),
                    }
                    let key_params = SegmentKeyParams {
                        bundle_bytes: &bundle_bytes,
                        props_json: &props_json,
                        studio_json: &studio_json,
                        composition_id: &meta.id,
                        width,
                        height,
                        scale: config.scale,
                        fps: meta.fps,
                        codec: *codec,
                        crf: *crf,
                        bitrate: *bitrate,
                        pixel_format: pix_fmt,
                        threads: seg_threads,
                        encoding,
                        alpha_background,
                        motion_blur: config.motion_blur.or(meta.motion_blur),
                        extension,
                        font_fingerprint: &font_fp,
                    };
                    let mut keys = Vec::with_capacity(counts.len());
                    let mut lanes = Vec::with_capacity(counts.len());
                    let dot_ext = if extension.is_empty() { String::new() } else { format!(".{extension}") };
                    for (index, (&start, &count)) in first.iter().zip(&counts).enumerate() {
                        let end = start + count.saturating_sub(1);
                        let key = segment_cache_key(&key_params, start, end);
                        let found = if config.frame_hashes.is_none() { store.find(&key) } else { None };
                        keys.push(key);
                        if let Some(finished) = found {
                            profiler.record_cache_hit();
                            cached_lanes[index] = true;
                            lanes.push((finished, None));
                        } else {
                            let temp_path = tempfile::Builder::new()
                                .prefix(".segment-")
                                .suffix(&dot_ext)
                                .tempfile_in(store.dir())
                                .map_err(|error| {
                                    Error::io(
                                        format!("reserving cached segment {index} in {}", store.dir().display()),
                                        error,
                                    )
                                })?
                                .into_temp_path()
                                .keep()
                                .map_err(|error| {
                                    Error::io(
                                        format!("reserving cached segment {index} in {}", store.dir().display()),
                                        error.error,
                                    )
                                })?;
                            config.cancel.open_partial(temp_path.clone());
                            let guard =
                                PartialVideo { path: temp_path.clone(), cancel: config.cancel.clone(), keep: false };
                            lanes.push((temp_path, Some(guard)));
                        }
                    }
                    let commits = SegmentCommits {
                        store,
                        keys,
                        lanes: Mutex::new(lanes),
                        reads: [assets.reads(), kit_reads.clone()],
                        gpu: paints_on_gpu.clone(),
                    };
                    let files = commits.files();
                    segment_commits = Some(Arc::new(commits));
                    files
                } else {
                    (0..counts.len()).map(|index| directory.join(format!("segment-{index:03}.{extension}"))).collect()
                }
            } else if let Some(directory) = &directory {
                vec![directory.join(format!("video.{extension}"))]
            } else {
                vec![temp.clone()]
            };
            let mut settings = VideoSettings {
                codec: *codec,
                crf: *crf,
                bitrate: *bitrate,
                hardware: *hardware,
                backend: *backend,
                encoding: encoding.clone(),
                size,
                fps,
                alpha_background,
                layout,
                loudness: meta.loudness.map(Loudness::from),
                segment_threads: seg_threads,
                spherical: *spherical,
                subtitles: subtitles.clone(),
            };
            subtitles_inlined = segmented || *backend != Backend::Native;
            for (lane, ((file, &count), &cached)) in files.iter().zip(&counts).zip(&cached_lanes).enumerate() {
                if !cached {
                    let position = segmented.then_some((lane, counts.len()));
                    settings.encoder(file, count, position).validate().map_err(Error::Media)?;
                }
            }
            let range_start_s = f64::from(range.start) / meta.fps;
            let range_duration_s = f64::from(range.count()) / meta.fps;
            let deferred_audio = pending_audio.take().map(|pending| {
                Box::new(DeferredAudio {
                    pending,
                    studio_audio: studio_audio.clone(),
                    expected_meta: meta.clone(),
                    assets: assets.unrecorded(),
                    decoders: decoders_killer.clone(),
                    range_start_s,
                    range_duration_s,
                })
            });
            let inputs = if silent || deferred_audio.is_some() {
                Vec::new()
            } else {
                let (assets, videos) = (assets.unrecorded(), stepper.videos());
                let (inputs, loudness) = span_audio(&audio, &assets, videos, &meta, range_start_s, range_duration_s)?;
                settings.loudness = loudness;
                inputs
            };
            if let Some(directory) = directory {
                let mut joined = settings.encoder(&temp, range.count(), Some((0, 1)));
                joined.faststart = true;
                joined.threads = None;
                joined.spherical = settings.spherical;
                joined.subtitles = settings.subtitles.clone();
                joined.validate().map_err(Error::Media)?;
                let container = Container::from_path(output).map_err(Error::Media)?;
                let audio_path = directory.join(format!("audio.{}", container.temp_audio_extension()));
                settings.spherical = None;
                settings.subtitles.clear();
                if let Some(deferred) = deferred_audio {
                    let mix_duration_s = if segmented { range_duration_s } else { joined.duration_s() };
                    pending_seg_audio = Some(spawn_segment_audio_from_deferred(
                        deferred,
                        mix_duration_s,
                        audio_path,
                        container,
                        encoding.audio_bitrate,
                        config.cancel.clone(),
                    )?);
                } else if !inputs.is_empty() {
                    pending_seg_audio = Some(spawn_segment_audio(
                        inputs.clone(),
                        audio_path,
                        container,
                        range_duration_s,
                        encoding.audio_bitrate,
                        settings.loudness.clone(),
                        config.cancel.clone(),
                    )?);
                }
                joined.audio = inputs.clone();
                joined.loudness = settings.loudness.clone();
                join = Some(JoinPlan { config: joined, files: files.clone(), list: directory.join("segments.txt") });
            }
            LaneTarget::Video { settings, files, inputs, segmented }
        }
        Mode::Sequence { dir, format, pattern, .. } => LaneTarget::Frames {
            sink: Sink::Sequence {
                sequence: sequence_for(dir, *format, pattern.as_deref())?,
                flatten: matches!(format, ImageFormat::Jpeg { .. }),
            },
        },
        Mode::Still { path, format, crop, scope } => {
            LaneTarget::Frames { sink: Sink::Still { path: path.clone(), format: *format, crop: *crop, scope: *scope } }
        }
    };

    let every = match &config.mode {
        Mode::Sequence { every, .. } => *every,
        Mode::Video { .. } | Mode::Still { .. } => 1,
    };
    let last_uncached = cached_lanes.iter().rposition(|&cached| !cached);
    let last_step_frame = last_uncached.map(|lane| first[lane] + counts[lane].saturating_sub(1));
    let segments = counts.len() as u32;
    let total_to_paint = painted_frames(range, every);

    if let Some(last_step_frame) = last_step_frame {
        let shared = LaneShared {
            events: events.clone(),
            failures: failures.clone(),
            assets: assets.clone(),
            fonts: fonts.clone(),
            gpu: gpu.clone(),
            images: images.clone(),
            shared_caches: Some(Painter::new_shared_caches()),
            layout,
            pool: BufferPool::default(),
            cache: video.then(|| Arc::new(Mutex::new(FrameCache::default()))),
            profiler: profiler.clone(),
            cancel: config.cancel.clone(),
            segments: segment_commits.clone(),
            hashes: config.frame_hashes.is_some(),
            flatten: video_flatten,
            opaque: !alpha_background,
            #[cfg(target_os = "linux")]
            renderer: config.renderer,
            #[cfg(target_os = "linux")]
            direct_nvenc: !split_audio,
            #[cfg(target_os = "macos")]
            apple_pool: Arc::new(OnceLock::new()),
        };
        let lane_starts = first.clone();
        let mut lanes = Lanes::start(concurrency, gpu_concurrency, window, first, counts, target, shared)?;

        let mut last_painted: Option<([u8; 32], u32)> = None;
        let driver_count = parallel_driver_count(
            &bundle,
            range.count(),
            stepper.samples(),
            cores,
            studio.is_some(),
            stepper.declares_bakes(),
        );
        if let Some(warning) = serial_step_warning(&bundle, range.count(), stepper.samples(), cores) {
            log::warn!(target: USER_LOG_TARGET, "{warning}");
        }
        let warned_auto_gpu = Arc::new(AtomicBool::new(false));
        let mut cpu_slow_gate = CpuSlowGate::new(config.renderer, config.allow_slow_cpu, config.interactive_cpu_prompt);
        let mut emit_frame = |frame: u32, stepped: Option<Stepped>| -> Result<(), Error> {
            let in_range = frame >= range.start && frame.is_multiple_of(every);
            let lane = in_range.then(|| lanes.lane_of(frame));
            let (Some(lane), Some(Stepped { mut key, mut parts, total })) = (lane, stepped) else {
                return Ok(());
            };
            if let Some(studio) = &mut studio {
                let overlay = studio.frame(frame)?;
                if !overlay.is_empty() {
                    for (list, _) in parts.iter_mut() {
                        *list = studio_edits::composite(list, &overlay);
                    }
                    key = parts_key(parts.iter().map(|(list, _)| list.hash()), total);
                }
            }
            let on_gpu = should_use_gpu_with(config.renderer, allow_software_gpu, &parts, total, &warned_auto_gpu)?;
            if !on_gpu {
                cpu_slow_gate.check(&parts, total_to_paint, total)?;
            }
            if on_gpu {
                used_gpu.store(true, Ordering::Release);
            }
            if on_gpu || gains_from_gpu(&parts, total) {
                paints_on_gpu.store(true, Ordering::Release);
            }
            let opening = !lanes.is_open(lane);
            if opening {
                lanes.open(lane, &failures, &config.cancel)?;
            }
            let duplicate = video && !opening && last_painted.is_some_and(|(previous, _)| previous == key);
            let sink = lanes.sink(lane)?;
            let task = if duplicate {
                Task::Duplicate { sink, index: frame }
            } else {
                if video {
                    last_painted = Some((key, frame));
                }
                if parts.len() == 1 {
                    let (list, _) = parts.swap_remove(0);
                    Task::Paint { sink, index: frame, key, list, on_gpu }
                } else {
                    Task::Blend { sink, index: frame, key, parts, total, on_gpu }
                }
            };
            // why: a lane may report its frame written at once, so the total is announced before the frame is dispatched.
            let _ = events.send(Event::Stepped { frame, total: total_to_paint });
            lanes.dispatch(lane, task, &failures, &config.cancel)
        };
        let stepped = if driver_count > 1 {
            let chunk_size = if stepper.samples() >= 4 { 6 } else { 8 };
            let should_paint = |frame: u32| {
                let lane = lane_starts.partition_point(|&first| first <= frame).saturating_sub(1);
                frame >= range.start && frame.is_multiple_of(every) && !cached_lanes[lane]
            };
            let aborted = || {
                config.cancel.is_cancelled()
                    || failures.failed.load(Ordering::Acquire)
                    || pending_seg_audio.as_ref().is_some_and(PendingSegmentAudio::has_failed)
            };
            let extra = ParallelDriverSetup {
                bundle: bundle.clone(),
                scale: config.scale,
                props: config.props.clone(),
                composition: config.composition.clone(),
                motion_blur: config.motion_blur,
                system_fonts: config.system_fonts,
                decoders: decoders_killer.clone(),
                gpu: Some(gpu.clone()),
                gpu_active: gpu_active_for_bake,
                delay_timeout: config.delay_timeout,
                images: images.clone(),
                answers: answers.clone(),
                shared_bakes: Some(shared_bakes.clone()),
                shared_fonts: shared_fonts_arc.clone(),
                shared_three_assets: Some(stepper.three.shared_assets()),
                frames: config.frames,
                cancel: config.cancel.clone(),
                strict_gpu,
            };
            let start_frame = stepper.start_frame();
            run_parallel_stepping(
                driver_count,
                &mut stepper,
                extra,
                start_frame,
                last_step_frame,
                chunk_size,
                &should_paint,
                &aborted,
                &profiler,
                &mut emit_frame,
            )
        } else {
            (|| -> Result<(), Error> {
                for frame in stepper.start_frame()..=last_step_frame {
                    if config.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    if failures.failed.load(Ordering::Acquire)
                        || pending_seg_audio.as_ref().is_some_and(PendingSegmentAudio::has_failed)
                    {
                        return Err(Error::engine(PAINTERS_STOPPED));
                    }
                    let in_range = frame >= range.start && frame % every == 0;
                    let lane = in_range.then(|| lane_starts.partition_point(|&first| first <= frame).saturating_sub(1));
                    let should_paint = lane.is_some_and(|lane| !cached_lanes[lane]);
                    let step_started = Instant::now();
                    let stepped = stepper.step(frame, should_paint)?;
                    profiler.add_step(step_started.elapsed());
                    emit_frame(frame, stepped)?;
                }
                Ok(())
            })()
        };
        if stepped.is_err() || failures.failed.load(Ordering::Acquire) {
            failures.failed.store(true, Ordering::Release);
            if let Some(audio_job) = pending_seg_audio.as_ref() {
                audio_job.abort();
            }
            lanes.abort();
        }
        lanes.finish(&failures);

        let worker_failure = failures.first.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
        let failure = match stepped.err() {
            Some(Error::Cancelled) => Some(Error::Cancelled),
            Some(Error::Engine(message)) if message == PAINTERS_STOPPED => {
                if let Some(error) = worker_failure {
                    Some(error)
                } else if pending_seg_audio.as_ref().is_some_and(PendingSegmentAudio::has_failed) {
                    pending_seg_audio.take().and_then(|audio_job| audio_job.finish().err())
                } else {
                    Some(Error::Engine(message))
                }
            }
            Some(error) => Some(error),
            None => worker_failure,
        };
        if let Some(error) = failure {
            return Err(if config.cancel.is_cancelled() { Error::Cancelled } else { error });
        }
    }

    let pre_encoded_audio = match pending_seg_audio.take() {
        Some(audio_job) => audio_job.finish()?,
        None => None,
    };

    if let (Some(plan), Some(commits)) = (join.as_mut(), &segment_commits) {
        plan.files = commits.files();
    }
    if let Some(mut guard) = partial.take() {
        if let Some(plan) = join.take() {
            let encode_started = Instant::now();
            let cancelled = || config.cancel.is_cancelled();
            join_segments_with_audio(&plan.config, &plan.files, &plan.list, pre_encoded_audio.as_deref(), cancelled)
                .map_err(Error::Media)?;
            profiler.add_encode(encode_started.elapsed());
        }
        if !subtitles_inlined
            && let Mode::Video { subtitles, .. } = &config.mode
            && !subtitles.is_empty()
        {
            let temp = partial_path(&output)
                .map_err(|error| Error::io(format!("reserving a partial video next to {}", output.display()), error))?;
            let subtitled = PartialVideo { path: temp.clone(), cancel: config.cancel.clone(), keep: false };
            config.cancel.open_partial(temp.clone());
            let encode_started = Instant::now();
            add_subtitles(&guard.path, &temp, subtitles, || config.cancel.is_cancelled())
                .map_err(|error| if config.cancel.is_cancelled() { Error::Cancelled } else { Error::Media(error) })?;
            profiler.add_encode(encode_started.elapsed());
            guard = subtitled;
        }
        guard.keep = true;
        std::fs::rename(&guard.path, &output).map_err(|error| {
            Error::io(
                format!(
                    "moving the finished video to {}; the render is kept at {}",
                    output.display(),
                    guard.path.display()
                ),
                error,
            )
        })?;
    }
    drop(segment_dir);
    let used_gpu_any = used_gpu.load(Ordering::Acquire);
    if (used_gpu_any || gpu_adapter.is_some())
        && let Ok(shared) = nsh_render::SharedGpuContext::get()
    {
        profiler.record_vram_bytes(shared.peak_vram_bytes());
    }
    let gpu_adapter = gpu_adapter.or_else(|| {
        used_gpu_any
            .then(|| nsh_render::SharedGpuContext::get().ok().map(nsh_render::SharedGpuContext::adapter_info))
            .flatten()
    });
    let renderer_used = if used_gpu_any || config.renderer == Renderer::Gpu { "gpu" } else { "cpu" };
    let vram_bytes = profiler.vram_bytes.load(Ordering::Relaxed);
    let encoder_used = profiler.encoder_used();
    let outcome = RunOutcome {
        output,
        frames: total_to_paint,
        width,
        height,
        segments,
        renderer_used,
        gpu_adapter,
        encoder_used,
        vram_bytes,
        size_bytes: 0,
        warnings: Vec::new(),
        left_out: left_out(|kind| stepper.views_left_out(kind)),
        audio_left_out,
    };
    if fast_exit_enabled() && !config.cancel.is_cancelled() && decoders_killer.running() == 0 {
        drop(bundle);
        std::mem::forget(stepper);
        std::mem::forget(images);
        std::mem::forget(shared_fonts);
        std::mem::forget(config.extensions);
    }
    Ok(outcome)
}

fn configure(painter: &mut Painter, assets: &AssetResolver) {
    painter.set_asset_root(Some(assets.root().to_path_buf()));
    painter.set_asset_files(assets.files());
}

#[cfg(test)]
static INJECTED_PAINT_FAILURE: Mutex<Option<(PathBuf, u32)>> = Mutex::new(None);

#[cfg(test)]
fn injected_failure_root(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn injected_failure(root: &Path, index: u32) -> Result<(), Error> {
    #[cfg(test)]
    {
        let active = INJECTED_PAINT_FAILURE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((target_root, target_index)) = active.as_ref()
            && *target_index == index
            && injected_failure_root(root) == *target_root
        {
            return Err(Error::engine("an injected paint failure"));
        }
    }
    #[cfg(not(test))]
    let _ = (root, index);
    Ok(())
}

struct SchedulerGuard<T> {
    queue: Arc<ChunkScheduler<T>>,
    lane: usize,
}

impl<T> Drop for SchedulerGuard<T> {
    fn drop(&mut self) {
        self.queue.release(self.lane);
    }
}

type InFlightGuard = SchedulerGuard<Task>;

const DEFAULT_SCHEDULER_CHUNK_SIZE: usize = 8;

struct Chunk<T> {
    id: u64,
    lane: usize,
    tasks: VecDeque<T>,
}

struct ChunkSchedulerState<T> {
    mailboxes: Vec<VecDeque<Chunk<T>>>,
    in_flight: Vec<usize>,
    lane_tail: Vec<Option<(usize, u64)>>,
    lane_cursor: Vec<usize>,
    gpu_workers: usize,
    max_in_flight: usize,
    max_queued: usize,
    chunk_size: usize,
    total_queued: usize,
    next_chunk_id: u64,
    idle_gpu_workers: usize,
    idle_cpu_workers: usize,
    idle_workers: usize,
    closed: bool,
}

struct ChunkScheduler<T> {
    state: Mutex<ChunkSchedulerState<T>>,
    not_empty: Condvar,
    cpu_not_empty: Condvar,
    not_full: Condvar,
}

fn affine_worker_range(lane: usize, lane_count: usize, worker_count: usize) -> std::ops::Range<usize> {
    let workers = worker_count.max(1);
    let lanes = lane_count.max(1);
    if workers <= lanes {
        let home = lane % workers;
        home..(home + 1)
    } else {
        let start = (lane * workers) / lanes;
        let end = ((lane + 1) * workers) / lanes;
        start..end
    }
}

fn scheduler_chunk_size(threads: usize, total: &[u32]) -> usize {
    let total_frames: usize = total.iter().map(|&n| n as usize).sum();
    let cap = (total_frames / (threads.max(1) * 2)).max(1);
    DEFAULT_SCHEDULER_CHUNK_SIZE.min(cap)
}

fn mailbox_task_count<T>(mailbox: &VecDeque<Chunk<T>>) -> usize {
    mailbox.iter().map(|chunk| chunk.tasks.len()).sum()
}

fn pick_worker_for_chunk<T>(state: &mut ChunkSchedulerState<T>, lane: usize, worker_limit: usize) -> usize {
    let lane_count = state.in_flight.len();
    let worker_count = state.mailboxes.len().min(worker_limit).max(1);
    let range = affine_worker_range(lane, lane_count, worker_count);
    let span = range.len();
    let offset = state.lane_cursor[lane] % span;
    let mut best = range.start + offset;
    let mut best_load = mailbox_task_count(&state.mailboxes[best]);
    for step in 1..span {
        let candidate = range.start + (offset + step) % span;
        let load = mailbox_task_count(&state.mailboxes[candidate]);
        if load < best_load {
            best = candidate;
            best_load = load;
        }
    }
    state.lane_cursor[lane] = (offset + 1) % span;
    best
}

fn append_task<T>(state: &mut ChunkSchedulerState<T>, lane: usize, task: T, worker_limit: usize) {
    if let Some((worker, tail_id)) = state.lane_tail[lane]
        && worker < worker_limit
        && let Some(back) = state.mailboxes[worker].back_mut()
        && back.id == tail_id
        && back.lane == lane
        && back.tasks.len() < state.chunk_size
    {
        back.tasks.push_back(task);
        state.total_queued += 1;
        return;
    }
    let worker = pick_worker_for_chunk(state, lane, worker_limit);
    let id = state.next_chunk_id;
    state.next_chunk_id = state.next_chunk_id.wrapping_add(1);
    let mut tasks = VecDeque::with_capacity(state.chunk_size);
    tasks.push_back(task);
    state.mailboxes[worker].push_back(Chunk { id, lane, tasks });
    state.lane_tail[lane] = Some((worker, id));
    state.total_queued += 1;
}

fn take_from_mailbox_matching<T>(
    mailbox: &mut VecDeque<Chunk<T>>,
    in_flight: &[usize],
    max_in_flight: usize,
    allow: &impl Fn(&T) -> bool,
) -> Option<(usize, T)> {
    let (pos, task_pos) = mailbox.iter().enumerate().find_map(|(ci, chunk)| {
        if in_flight[chunk.lane] >= max_in_flight {
            return None;
        }
        chunk.tasks.iter().position(allow).map(|ti| (ci, ti))
    })?;
    let lane = mailbox[pos].lane;
    let task = mailbox[pos].tasks.remove(task_pos).expect("checked task index");
    if mailbox[pos].tasks.is_empty() {
        mailbox.remove(pos);
    }
    Some((lane, task))
}

fn steal_for_worker_matching<T>(
    state: &mut ChunkSchedulerState<T>,
    worker_id: usize,
    allow: &impl Fn(&T) -> bool,
) -> Option<(usize, T)> {
    let worker_count = state.mailboxes.len();
    for offset in 1..worker_count {
        let victim = (worker_id + offset) % worker_count;
        if state.mailboxes[victim].is_empty() {
            continue;
        }
        let whole_pos = if state.mailboxes[victim].len() >= 2 {
            state.mailboxes[victim].iter().rposition(|chunk| {
                !chunk.tasks.is_empty()
                    && state.in_flight[chunk.lane] < state.max_in_flight
                    && chunk.tasks.iter().any(allow)
            })
        } else {
            None
        };
        if let Some(pos) = whole_pos {
            let mut stolen = state.mailboxes[victim].remove(pos).expect("checked index");
            let lane = stolen.lane;
            let id = stolen.id;
            let task_pos = stolen.tasks.iter().position(allow).expect("checked matching task");
            let task = stolen.tasks.remove(task_pos).expect("checked task index");
            if !stolen.tasks.is_empty() {
                if state.lane_tail[lane] == Some((victim, id)) {
                    state.lane_tail[lane] = Some((worker_id, id));
                }
                state.mailboxes[worker_id].push_back(stolen);
            } else if state.lane_tail[lane] == Some((victim, id)) {
                state.lane_tail[lane] = None;
            }
            return Some((lane, task));
        }
        let split_pos = state.mailboxes[victim].iter().rposition(|chunk| {
            chunk.tasks.len() >= 2 && state.in_flight[chunk.lane] < state.max_in_flight && chunk.tasks.iter().any(allow)
        });
        if let Some(pos) = split_pos {
            let (lane, old_id, mut tail) = {
                let chunk = &mut state.mailboxes[victim][pos];
                let half = chunk.tasks.len() / 2;
                (chunk.lane, chunk.id, chunk.tasks.split_off(half))
            };
            let task = if let Some(task_pos) = tail.iter().position(allow) {
                tail.remove(task_pos).expect("checked task index")
            } else {
                let chunk = &mut state.mailboxes[victim][pos];
                let task_pos = chunk.tasks.iter().position(allow).expect("checked matching task");
                chunk.tasks.remove(task_pos).expect("checked task index")
            };
            if !tail.is_empty() {
                let new_id = state.next_chunk_id;
                state.next_chunk_id = state.next_chunk_id.wrapping_add(1);
                if state.lane_tail[lane] == Some((victim, old_id)) {
                    state.lane_tail[lane] = Some((worker_id, new_id));
                }
                state.mailboxes[worker_id].push_back(Chunk { id: new_id, lane, tasks: tail });
            } else if state.lane_tail[lane] == Some((victim, old_id)) {
                state.lane_tail[lane] = None;
            }
            if state.mailboxes[victim][pos].tasks.is_empty() {
                state.mailboxes[victim].remove(pos);
            }
            return Some((lane, task));
        }
        let single_pos = state.mailboxes[victim].iter().enumerate().find_map(|(ci, chunk)| {
            if state.in_flight[chunk.lane] >= state.max_in_flight {
                return None;
            }
            chunk.tasks.iter().position(allow).map(|ti| (ci, ti))
        });
        if let Some((pos, task_pos)) = single_pos {
            let lane = state.mailboxes[victim][pos].lane;
            let id = state.mailboxes[victim][pos].id;
            let task = state.mailboxes[victim][pos].tasks.remove(task_pos).expect("checked task index");
            if state.mailboxes[victim][pos].tasks.is_empty() {
                state.mailboxes[victim].remove(pos);
                if state.lane_tail[lane] == Some((victim, id)) {
                    state.lane_tail[lane] = None;
                }
            }
            return Some((lane, task));
        }
    }
    None
}

fn take_oldest_stalled<T>(
    state: &mut ChunkSchedulerState<T>,
    allow: &impl Fn(&T) -> bool,
    order: &impl Fn(&T) -> u32,
) -> Option<(usize, T)> {
    let mut best: Option<(u32, usize, usize, usize)> = None;
    for (worker, mailbox) in state.mailboxes.iter().enumerate() {
        for (ci, chunk) in mailbox.iter().enumerate() {
            if state.in_flight[chunk.lane] < state.max_in_flight {
                continue;
            }
            for (ti, task) in chunk.tasks.iter().enumerate() {
                if !allow(task) {
                    continue;
                }
                let key = order(task);
                if best.is_none_or(|(best_key, ..)| key < best_key) {
                    best = Some((key, worker, ci, ti));
                }
            }
        }
    }
    let (_, worker, pos, task_pos) = best?;
    let lane = state.mailboxes[worker][pos].lane;
    let id = state.mailboxes[worker][pos].id;
    let task = state.mailboxes[worker][pos].tasks.remove(task_pos).expect("checked task index");
    if state.mailboxes[worker][pos].tasks.is_empty() {
        state.mailboxes[worker].remove(pos);
        if state.lane_tail[lane] == Some((worker, id)) {
            state.lane_tail[lane] = None;
        }
    }
    Some((lane, task))
}

impl<T> ChunkScheduler<T> {
    #[cfg(test)]
    fn new(
        lane_count: usize,
        worker_count: usize,
        chunk_size: usize,
        max_in_flight: usize,
        max_queued: usize,
    ) -> Arc<Self> {
        Self::with_gpu_workers(lane_count, worker_count, worker_count, chunk_size, max_in_flight, max_queued)
    }

    fn with_gpu_workers(
        lane_count: usize,
        worker_count: usize,
        gpu_workers: usize,
        chunk_size: usize,
        max_in_flight: usize,
        max_queued: usize,
    ) -> Arc<Self> {
        let lanes = lane_count.max(1);
        let workers = worker_count.max(1);
        let max_in_flight = max_in_flight.max(1);
        Arc::new(Self {
            state: Mutex::new(ChunkSchedulerState {
                mailboxes: (0..workers).map(|_| VecDeque::new()).collect(),
                in_flight: vec![0; lanes],
                lane_tail: vec![None; lanes],
                lane_cursor: vec![0; lanes],
                gpu_workers: gpu_workers.min(workers),
                max_in_flight,
                max_queued: max_queued.max(max_in_flight),
                chunk_size: chunk_size.max(1),
                total_queued: 0,
                next_chunk_id: 0,
                idle_gpu_workers: 0,
                idle_cpu_workers: 0,
                idle_workers: 0,
                closed: false,
            }),
            not_empty: Condvar::new(),
            cpu_not_empty: Condvar::new(),
            not_full: Condvar::new(),
        })
    }

    #[cfg(test)]
    fn push(&self, lane: usize, task: T, tight: bool, failures: &FailureSlot, cancel: &Cancel) -> Result<(), Error> {
        self.push_task(lane, task, tight, false, failures, cancel)
    }

    fn push_task(
        &self,
        lane: usize,
        task: T,
        tight: bool,
        gpu_only: bool,
        failures: &FailureSlot,
        cancel: &Cancel,
    ) -> Result<(), Error> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let limit = if tight { state.max_in_flight } else { state.max_queued };
        while !state.closed && state.total_queued >= limit {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if failures.failed.load(Ordering::Acquire) {
                return Err(Error::engine(PAINTERS_STOPPED));
            }
            let (guard, _) =
                self.not_full.wait_timeout(state, CANCEL_POLL).unwrap_or_else(|poisoned| poisoned.into_inner());
            state = guard;
        }
        if state.closed {
            return Err(Error::engine(PAINTERS_STOPPED));
        }
        let worker_limit = if gpu_only && state.gpu_workers > 0 {
            state.gpu_workers.min(state.mailboxes.len())
        } else {
            state.mailboxes.len()
        };
        append_task(&mut state, lane, task, worker_limit);
        if state.idle_gpu_workers > 0 {
            self.not_empty.notify_all();
        }
        if !gpu_only && state.idle_cpu_workers > 0 {
            self.cpu_not_empty.notify_all();
        }
        Ok(())
    }

    #[cfg(test)]
    fn pop(self: &Arc<Self>, worker_id: usize) -> Option<(T, SchedulerGuard<T>)> {
        self.pop_matching(worker_id, |_| true)
    }

    #[cfg(test)]
    fn pop_matching(self: &Arc<Self>, worker_id: usize, allow: impl Fn(&T) -> bool) -> Option<(T, SchedulerGuard<T>)> {
        self.pop_matching_ordered(worker_id, allow, None::<fn(&T) -> u32>)
    }

    fn pop_matching_ordered(
        self: &Arc<Self>,
        worker_id: usize,
        allow: impl Fn(&T) -> bool,
        order: Option<impl Fn(&T) -> u32>,
    ) -> Option<(T, SchedulerGuard<T>)> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            let picked = {
                let state = &mut *state;
                take_from_mailbox_matching(
                    &mut state.mailboxes[worker_id],
                    &state.in_flight,
                    state.max_in_flight,
                    &allow,
                )
            }
            .or_else(|| steal_for_worker_matching(&mut state, worker_id, &allow))
            .or_else(|| {
                let order = order.as_ref()?;
                if state.total_queued == 0 || state.idle_workers + 1 < state.mailboxes.len() {
                    return None;
                }
                take_oldest_stalled(&mut state, &allow, order)
            });
            if let Some((lane, task)) = picked {
                state.total_queued -= 1;
                state.in_flight[lane] += 1;
                self.not_full.notify_one();
                if state.closed && state.total_queued == 0 && state.idle_workers > 0 {
                    self.not_empty.notify_all();
                    self.cpu_not_empty.notify_all();
                }
                return Some((task, SchedulerGuard { queue: Arc::clone(self), lane }));
            }
            if state.closed && state.total_queued == 0 {
                return None;
            }
            let is_gpu_worker = worker_id < state.gpu_workers;
            state.idle_workers += 1;
            if is_gpu_worker {
                state.idle_gpu_workers += 1;
                state = self.not_empty.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
                state.idle_gpu_workers = state.idle_gpu_workers.saturating_sub(1);
            } else {
                state.idle_cpu_workers += 1;
                state = self.cpu_not_empty.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
                state.idle_cpu_workers = state.idle_cpu_workers.saturating_sub(1);
            }
            state.idle_workers = state.idle_workers.saturating_sub(1);
        }
    }

    #[cfg(test)]
    fn try_pop(self: &Arc<Self>, worker_id: usize) -> Option<(T, SchedulerGuard<T>)> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = &mut *state;
        let picked =
            take_from_mailbox_matching(&mut state.mailboxes[worker_id], &state.in_flight, state.max_in_flight, &|_| {
                true
            })
            .or_else(|| steal_for_worker_matching(state, worker_id, &|_| true));
        let (lane, task) = picked?;
        state.total_queued -= 1;
        state.in_flight[lane] += 1;
        self.not_full.notify_one();
        if state.closed && state.total_queued == 0 && state.idle_workers > 0 {
            self.not_empty.notify_all();
            self.cpu_not_empty.notify_all();
        }
        Some((task, SchedulerGuard { queue: Arc::clone(self), lane }))
    }

    fn release(&self, lane: usize) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let was_full = state.in_flight[lane] >= state.max_in_flight;
        state.in_flight[lane] = state.in_flight[lane].saturating_sub(1);
        if was_full {
            if state.idle_gpu_workers > 0 {
                self.not_empty.notify_all();
            }
            if state.idle_cpu_workers > 0 {
                self.cpu_not_empty.notify_all();
            }
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.closed = true;
        self.not_empty.notify_all();
        self.cpu_not_empty.notify_all();
        self.not_full.notify_all();
    }

    fn abort(&self) {
        let drained = {
            let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state.closed = true;
            state.total_queued = 0;
            state.lane_tail.fill(None);
            let mut drained = Vec::with_capacity(state.mailboxes.len());
            for mailbox in &mut state.mailboxes {
                if !mailbox.is_empty() {
                    drained.push(std::mem::take(mailbox));
                }
            }
            self.not_empty.notify_all();
            self.cpu_not_empty.notify_all();
            self.not_full.notify_all();
            drained
        };
        drop(drained);
    }
}

fn task_has_eager_pixels(task: &Task) -> bool {
    let check_list = |list: &DisplayList| {
        let mut eager = false;
        list.visit(&mut |item| {
            if let DisplayItem::Image(image) = item
                && image.key.starts_with("supermotion-video:")
            {
                eager = true;
            }
        });
        eager
    };
    match task {
        Task::Paint { list, .. } => check_list(list),
        Task::Blend { parts, .. } => parts.iter().any(|(list, _)| check_list(list)),
        Task::Duplicate { .. } => false,
    }
}

impl Task {
    fn index(&self) -> u32 {
        match self {
            Self::Paint { index, .. } | Self::Blend { index, .. } | Self::Duplicate { index, .. } => *index,
        }
    }

    fn is_gpu(&self) -> bool {
        match self {
            Self::Paint { on_gpu, .. } | Self::Blend { on_gpu, .. } => *on_gpu,
            Self::Duplicate { .. } => false,
        }
    }
}

fn paint(
    work: Arc<ChunkScheduler<Task>>,
    worker_id: usize,
    shared: LaneShared,
    can_paint_gpu: bool,
) -> Result<(), Error> {
    let output = FrameOutput {
        layout: shared.layout,
        pool: shared.pool.clone(),
        cache: shared.cache.clone(),
        profiler: Some(shared.profiler.clone()),
        opaque: shared.opaque,
        #[cfg(target_os = "macos")]
        apple_pool: shared.apple_pool.clone(),
    };
    let mut painters = LanePainters::default();
    let mut blur = BlurBuffers::default();
    let mut scratch = Vec::new();
    let mut unread = VecDeque::new();
    while let Some((task, in_flight)) =
        work.pop_matching_ordered(worker_id, |task| can_paint_gpu || !task.is_gpu(), Some(Task::index))
    {
        if shared.cancel.is_cancelled() || shared.failures.failed.load(Ordering::Acquire) {
            work.abort();
            break;
        }
        let outcome = match task {
            Task::Paint { sink, index, key, list, on_gpu } => {
                injected_failure(shared.assets.root(), index)?;
                let painter = painters.get(
                    on_gpu,
                    &shared.assets,
                    &shared.fonts,
                    &shared.gpu,
                    &shared.images,
                    shared.shared_caches.as_ref(),
                )?;
                #[cfg(target_os = "linux")]
                let nvenc_pool = sink.nvenc_pool();
                cached_frame(&output, key, || {
                    paint_list(
                        painter,
                        &list,
                        &output,
                        &mut scratch,
                        #[cfg(target_os = "linux")]
                        nvenc_pool,
                    )
                })
                .and_then(|frame| {
                    unread.extend(frame.is_unread().then(|| frame.clone()));
                    sink.store(index, frame, &shared.events, Some(in_flight))?;
                    read_oldest_frames(&mut unread, &shared.profiler)
                })
            }
            Task::Blend { sink, index, key, parts, total, on_gpu } => {
                let painter = painters.get(
                    on_gpu,
                    &shared.assets,
                    &shared.fonts,
                    &shared.gpu,
                    &shared.images,
                    shared.shared_caches.as_ref(),
                )?;
                #[cfg(target_os = "linux")]
                let nvenc_pool = sink.nvenc_pool();
                cached_frame(&output, key, || {
                    blend(
                        painter,
                        &mut blur,
                        &parts,
                        total,
                        &output,
                        #[cfg(target_os = "linux")]
                        nvenc_pool,
                    )
                })
                .and_then(|frame| sink.store(index, frame, &shared.events, Some(in_flight)))
            }
            Task::Duplicate { sink, index } => sink.duplicate(index, Some(in_flight)),
        };
        if let Err(error) = outcome {
            work.abort();
            return if writer_stopped(&error, PUMP_STOPPED) { Ok(()) } else { Err(error) };
        }
    }
    if painters.gpu.is_some()
        && let Ok(shared_gpu) = nsh_render::SharedGpuContext::get()
    {
        shared.profiler.record_vram_bytes(shared_gpu.peak_vram_bytes());
    }
    if fast_exit_enabled() && !shared.cancel.is_cancelled() && !shared.failures.failed.load(Ordering::Acquire) {
        std::mem::forget(painters);
        std::mem::forget(blur);
        std::mem::forget(scratch);
    }
    Ok(())
}

fn read_oldest_frames(unread: &mut VecDeque<Frame>, profiler: &Profiler) -> Result<(), Error> {
    unread.retain(Frame::is_unread);
    while unread.len() > MAX_UNREAD_FRAMES
        && let Some(frame) = unread.pop_front()
    {
        let started = Instant::now();
        finish_read(&frame)?;
        profiler.add_paint(started.elapsed());
    }
    Ok(())
}

fn finish_read(frame: &Frame) -> Result<(), Error> {
    frame.finish_read().map_err(|message| nsh_render::RenderError::gpu_renderer(message).into())
}

#[derive(Clone)]
struct FrameOutput {
    layout: FrameLayout,
    pool: BufferPool,
    cache: Option<Arc<Mutex<FrameCache>>>,
    profiler: Option<Arc<Profiler>>,
    opaque: bool,
    #[cfg(target_os = "macos")]
    apple_pool: Arc<OnceLock<nsh_media::ApplePixelPool>>,
}

impl FrameOutput {
    fn rgba() -> Self {
        Self {
            layout: FrameLayout::Rgba,
            pool: BufferPool::default(),
            cache: None,
            profiler: None,
            opaque: false,
            #[cfg(target_os = "macos")]
            apple_pool: Arc::default(),
        }
    }
}

struct FrameCache {
    frames: VecDeque<([u8; 32], Frame)>,
    seen: FxHashSet<[u8; 32]>,
    bytes: usize,
    max_frames: usize,
    max_bytes: usize,
}

const FRAME_CACHE_FRAMES: usize = 64;
const FRAME_CACHE_BYTES: usize = 512 << 20;

impl Default for FrameCache {
    fn default() -> Self {
        Self::with_limits(FRAME_CACHE_FRAMES, FRAME_CACHE_BYTES)
    }
}

impl FrameCache {
    fn with_limits(max_frames: usize, max_bytes: usize) -> Self {
        Self { frames: VecDeque::new(), seen: FxHashSet::default(), bytes: 0, max_frames, max_bytes }
    }

    fn remember(&mut self, key: [u8; 32], frame: Frame) {
        if !self.seen.insert(key) {
            self.insert(key, frame);
        }
    }

    fn get(&mut self, key: &[u8; 32]) -> Option<Frame> {
        let position = self.frames.iter().position(|(hash, _)| hash == key)?;
        let entry = self.frames.remove(position)?;
        let frame = entry.1.clone();
        self.frames.push_back(entry);
        Some(frame)
    }

    fn insert(&mut self, key: [u8; 32], frame: Frame) {
        let bytes = frame.byte_len();
        if bytes > self.max_bytes || self.frames.iter().any(|(hash, _)| hash == &key) {
            return;
        }
        self.bytes += bytes;
        self.frames.push_back((key, frame));
        while self.frames.len() > self.max_frames || self.bytes > self.max_bytes {
            let Some((_, evicted)) = self.frames.pop_front() else {
                break;
            };
            self.bytes -= evicted.byte_len();
        }
    }
}

fn is_pinned_gpu_slot(frame: &Frame) -> bool {
    #[cfg(target_os = "linux")]
    {
        frame.nvenc_buffer().is_some()
    }
    #[cfg(target_os = "macos")]
    {
        frame.apple_pixel_buffer().is_some()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = frame;
        false
    }
}

fn cached_frame(
    output: &FrameOutput,
    key: [u8; 32],
    paint: impl FnOnce() -> Result<Frame, Error>,
) -> Result<Frame, Error> {
    let Some(cache) = &output.cache else {
        let started = Instant::now();
        let frame = paint()?;
        if let Some(profiler) = &output.profiler {
            profiler.add_paint(started.elapsed());
        }
        return Ok(frame);
    };
    if let Some(frame) = lock_cache(cache).get(&key) {
        if let Some(profiler) = &output.profiler {
            profiler.record_cache_hit();
        }
        return Ok(frame);
    }
    let started = Instant::now();
    let frame = paint()?;
    if let Some(profiler) = &output.profiler {
        profiler.add_paint(started.elapsed());
    }
    if !is_pinned_gpu_slot(&frame) {
        lock_cache(cache).remember(key, frame.clone());
    }
    Ok(frame)
}

#[cfg(target_os = "macos")]
fn choose_zero_copy_pool(
    segmented: bool,
    flatten: bool,
    hashes: bool,
    layout: FrameLayout,
    bgra: impl FnOnce() -> Option<nsh_media::ApplePixelPool>,
    nv12: impl FnOnce() -> Option<nsh_media::ApplePixelPool>,
) -> Option<nsh_media::ApplePixelPool> {
    if segmented || flatten {
        return None;
    }
    if !hashes
        && matches!(layout, FrameLayout::Rgba | FrameLayout::Nv12)
        && let Some(pool) = nv12()
    {
        return Some(pool);
    }
    (layout == FrameLayout::Rgba).then(bgra).flatten()
}

#[cfg(target_os = "macos")]
fn paint_into_pixel_buffer(
    painter: &mut Painter,
    output: &FrameOutput,
    paint_bgra: impl FnOnce(
        &mut Painter,
        &objc2_io_surface::IOSurfaceRef,
    ) -> Result<wgpu::SubmissionIndex, nsh_render::RenderError>,
    paint_nv12: impl FnOnce(
        &mut Painter,
        &objc2_io_surface::IOSurfaceRef,
        &objc2_io_surface::IOSurfaceRef,
    ) -> Result<Option<wgpu::SubmissionIndex>, nsh_render::RenderError>,
) -> Result<Option<Frame>, Error> {
    let Some(pool) = output.apple_pool.get().filter(|_| painter.is_gpu()) else {
        return Ok(None);
    };
    let Some(shared_gpu) = painter.gpu_context() else {
        return Ok(None);
    };
    if pool.is_420v() {
        if !matches!(output.layout, FrameLayout::Rgba | FrameLayout::Nv12) || !painter.supports_biplanar_io_surface() {
            return Ok(None);
        }
        let buffer = pool.checkout()?;
        let y = buffer
            .plane_io_surface(0)
            .ok_or_else(|| Error::engine("the encoder's 420v pixel buffer is missing its Y plane"))?;
        let uv = buffer
            .plane_io_surface(1)
            .ok_or_else(|| Error::engine("the encoder's 420v pixel buffer is missing its UV plane"))?;
        let Some(submission) = paint_nv12(painter, &y, &uv)? else {
            return Ok(None);
        };
        buffer.set_gpu_wait(move || shared_gpu.wait_submission(submission));
        if let Some(profiler) = &output.profiler {
            profiler.record_zero_copy();
        }
        return Ok(Some(Frame::from_apple_pixel_buffer(buffer)));
    }
    if output.layout != FrameLayout::Rgba {
        return Ok(None);
    }
    let buffer = pool.checkout()?;
    let surface = buffer.io_surface().ok_or_else(|| Error::engine("the encoder's pixel buffer has no IOSurface"))?;
    let submission = paint_bgra(painter, &surface)?;
    buffer.set_gpu_wait(move || shared_gpu.wait_submission(submission));
    if let Some(profiler) = &output.profiler {
        profiler.record_zero_copy();
    }
    Ok(Some(Frame::from_apple_pixel_buffer(buffer)))
}

#[cfg(target_os = "linux")]
fn try_spawn_nvenc_direct(
    encoder: &EncoderConfig,
    renderer: Renderer,
    hashes: bool,
    flatten: bool,
    opaque: bool,
) -> Option<Encoder> {
    if renderer == Renderer::Cpu || hashes || flatten || !opaque || !ffmpeg_installed() {
        return None;
    }
    if !nsh_media::nvenc_direct_supports_config(encoder) {
        return None;
    }
    if encoder.hardware != Hardware::Nvenc
        && !matches!(nsh_media::resolve_hardware(encoder.codec, encoder.hardware), Ok(Hardware::Nvenc))
    {
        return None;
    }
    if !encoder.size.width.is_multiple_of(8) || !encoder.size.height.is_multiple_of(2) {
        return None;
    }
    let shared_gpu = match nsh_render::SharedGpuContext::get() {
        Ok(gpu) => gpu,
        Err(error) => {
            log::warn!(target: USER_LOG_TARGET, "direct NVENC skipped: no shared GPU context ({error})");
            return None;
        }
    };
    if !shared_gpu.supports_vulkan_external_memory_fd() {
        log::warn!(target: USER_LOG_TARGET, "direct NVENC skipped: Vulkan external memory fd unavailable");
        return None;
    }
    let Some(uuid) = shared_gpu.vulkan_device_uuid() else {
        log::warn!(target: USER_LOG_TARGET, "direct NVENC skipped: Vulkan device UUID unavailable");
        return None;
    };
    if let Err(error) = nsh_media::nvenc_direct_probe(uuid) {
        log::warn!(target: USER_LOG_TARGET, "direct NVENC probe failed, falling back to ffmpeg pipe: {error}");
        return None;
    }
    let mut direct_config = encoder.clone();
    direct_config.input = FrameLayout::Nv12;
    match Encoder::spawn_nvenc_direct(direct_config, uuid, move |w, h, pitch| {
        let (buf, fd, allocation_size) = shared_gpu.alloc_external_nv12_buffer(w, h, pitch)?;
        Ok(nsh_media::ExternalMemorySlotSpec { fd, allocation_size, pitch, owner: Arc::new(buf) })
    }) {
        Ok(spawned) => Some(spawned),
        Err(error) => {
            log::warn!(target: USER_LOG_TARGET, "direct NVENC init failed, falling back to ffmpeg pipe: {error}");
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn paint_into_nvenc_buffer(
    painter: &mut Painter,
    output: &FrameOutput,
    nvenc_pool: Option<&nsh_media::NvencPixelPool>,
    paint: impl FnOnce(
        &mut Painter,
        &nsh_render::VulkanExternalBuffer,
    ) -> Result<Option<wgpu::SubmissionIndex>, nsh_render::RenderError>,
) -> Result<Option<Frame>, Error> {
    let Some(pool) = nvenc_pool.filter(|_| painter.is_gpu() && output.layout == FrameLayout::Nv12) else {
        return Ok(None);
    };
    let Some(shared_gpu) = painter.gpu_context() else {
        return Ok(None);
    };
    let Some(buffer) = pool.try_checkout()? else {
        return Ok(None);
    };
    let Some(ext_buf) = buffer.owner().downcast_ref::<nsh_render::VulkanExternalBuffer>() else {
        return Ok(None);
    };
    let Some(submission) = paint(painter, ext_buf)? else {
        return Ok(None);
    };
    buffer.set_gpu_wait(move || shared_gpu.wait_submission(submission));
    if let Some(profiler) = &output.profiler {
        profiler.record_zero_copy();
    }
    Ok(Some(Frame::from_nvenc_buffer(buffer)))
}

fn lock_cache(cache: &Mutex<FrameCache>) -> MutexGuard<'_, FrameCache> {
    cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn paint_list(
    painter: &mut Painter,
    list: &DisplayList,
    output: &FrameOutput,
    scratch: &mut Vec<u8>,
    #[cfg(target_os = "linux")] nvenc_pool: Option<&nsh_media::NvencPixelPool>,
) -> Result<Frame, Error> {
    crate::three::prepare_list(list, painter.gpu_context())?;
    let width = list.size().width.round().max(1.0) as u32;
    let height = list.size().height.round().max(1.0) as u32;
    let size = FrameSize::new(width, height);
    #[cfg(target_os = "macos")]
    if let Some(frame) = paint_into_pixel_buffer(
        painter,
        output,
        |painter, surface| painter.paint_into_io_surface_async(list, surface),
        |painter, y, uv| painter.paint_into_420v_io_surface_async(list, y, uv),
    )? {
        return Ok(frame);
    }
    #[cfg(target_os = "linux")]
    if let Some(frame) = paint_into_nvenc_buffer(painter, output, nvenc_pool, |painter, dst| {
        painter.paint_into_external_nv12(list, dst)
    })? {
        return Ok(frame);
    }
    match output.layout {
        FrameLayout::Rgba => {
            let mut buffer = output.pool.take(size.rgba_len());
            painter.paint(list, &mut buffer)?;
            Ok(Frame::pooled(size, FrameLayout::Rgba, buffer, &output.pool)?)
        }
        layout => {
            let planar = layout == FrameLayout::Yuv420p;
            if let Some(read) = painter.paint_yuv_deferred(list, planar)? {
                return Ok(Frame::unread(size, layout, &output.pool, move |bytes| read.finish(bytes))?);
            }
            let mut buffer = output.pool.take(size.pixel_count() * 3 / 2);
            if painter.paint_yuv(list, planar, &mut buffer)? {
                return Ok(Frame::pooled(size, layout, buffer, &output.pool)?);
            }
            scratch.resize(size.rgba_len(), 0);
            painter.paint_premultiplied(list, scratch)?;
            let convert =
                if layout == FrameLayout::Nv12 { nv12_from_premultiplied } else { yuv420p_from_premultiplied };
            convert(scratch.as_slice(), width as usize, height as usize, &mut buffer)?;
            Ok(Frame::pooled(size, layout, buffer, &output.pool)?)
        }
    }
}

struct VideoSettings {
    codec: Codec,
    crf: Option<u8>,
    bitrate: Option<u64>,
    hardware: Hardware,
    backend: Backend,
    encoding: Encoding,
    size: FrameSize,
    fps: Fps,
    alpha_background: bool,
    layout: FrameLayout,
    loudness: Option<Loudness>,
    segment_threads: Option<u32>,
    spherical: Option<SphericalProjection>,
    subtitles: Vec<SubtitleTrack>,
}

impl VideoSettings {
    fn encoder(&self, file: &Path, frames: u32, segment: Option<(usize, usize)>) -> EncoderConfig {
        let is_segment = segment.is_some();
        let mut config = EncoderConfig::new(file, self.size, self.fps, u64::from(frames), self.codec);
        config.crf = self.crf;
        config.bitrate = self.bitrate;
        config.hardware = self.hardware;
        config.backend = if is_segment { Backend::Ffmpeg } else { self.backend };
        if self.codec == Codec::Vp9 && self.alpha_background {
            config.pix_fmt = Some(PixelFormat::Yuva420p);
        }
        config.preset = self.encoding.preset;
        config.tune = self.encoding.tune;
        config.gop = self.encoding.gop;
        config.max_rate = self.encoding.max_rate;
        config.audio_bitrate = self.encoding.audio_bitrate;
        config.loop_count = self.encoding.loop_count;
        config.draft = self.encoding.draft;
        if let Some(format) = self.encoding.pixel_format {
            config.pix_fmt = Some(format);
        }
        config.input = self.layout;
        config.loudness = if is_segment { None } else { self.loudness.clone() };
        config.faststart = !is_segment;
        config.threads = if is_segment { self.segment_threads } else { None };
        config.spherical = if is_segment { None } else { self.spherical };
        config.subtitles =
            if is_segment || self.backend == Backend::Native { Vec::new() } else { self.subtitles.clone() };
        if let Some((lane, count)) = segment {
            config.frames_before = lane > 0;
            config.frames_after = lane + 1 < count;
        }
        config
    }
}

struct JoinPlan {
    config: EncoderConfig,
    files: Vec<PathBuf>,
    list: PathBuf,
}

struct DeferredAudio {
    pending: PendingAudio,
    studio_audio: Vec<crate::MixClip>,
    expected_meta: CompositionMeta,
    assets: AssetResolver,
    decoders: DecoderKill,
    range_start_s: f64,
    range_duration_s: f64,
}

enum LaneTarget {
    Video { settings: VideoSettings, files: Vec<PathBuf>, inputs: Vec<AudioInput>, segmented: bool },
    Null,
    Frames { sink: Sink },
}

#[derive(Clone)]
struct LaneShared {
    events: Sender<Event>,
    failures: FailureSlot,
    assets: AssetResolver,
    fonts: Arc<FontRegistry>,
    gpu: Arc<nsh_render::Gpu>,
    images: ImageStore,
    shared_caches: Option<Arc<dyn std::any::Any + Send + Sync>>,
    layout: FrameLayout,
    pool: BufferPool,
    cache: Option<Arc<Mutex<FrameCache>>>,
    profiler: Arc<Profiler>,
    cancel: Cancel,
    segments: Option<Arc<SegmentCommits>>,
    hashes: bool,
    flatten: bool,
    opaque: bool,
    #[cfg(target_os = "linux")]
    renderer: Renderer,
    // why: direct NVENC writes video only, and a render whose sound is added later keeps the encoder it had with sound.
    #[cfg(target_os = "linux")]
    direct_nvenc: bool,
    #[cfg(target_os = "macos")]
    apple_pool: Arc<OnceLock<nsh_media::ApplePixelPool>>,
}

struct Lane {
    sink: Option<Arc<Sink>>,
    pump: Option<thread::JoinHandle<()>>,
}

struct LaneDone {
    lane: usize,
    sender: Sender<usize>,
}

impl Drop for LaneDone {
    fn drop(&mut self) {
        let _ = self.sender.send(self.lane);
    }
}

struct Lanes {
    first: Vec<u32>,
    total: Vec<u32>,
    open: Vec<Option<Lane>>,
    active_lanes: VecDeque<usize>,
    finished: Vec<bool>,
    done_sender: Sender<usize>,
    done_receiver: Receiver<usize>,
    window: usize,
    target: LaneTarget,
    shared: LaneShared,
    queue: Option<Arc<ChunkScheduler<Task>>>,
    painters: Vec<thread::JoinHandle<()>>,
}

impl Lanes {
    fn start(
        threads: usize,
        gpu_workers: usize,
        window: usize,
        first: Vec<u32>,
        total: Vec<u32>,
        target: LaneTarget,
        shared: LaneShared,
    ) -> Result<Self, Error> {
        let (done_sender, done_receiver) = mpsc::channel();
        let segmented = first.len() > 1;
        let (max_in_flight, max_queued, chunk_size) = if segmented {
            let in_flight = (threads * 2).max(4);
            let window_frames: usize = total.iter().take(window).map(|&n| n as usize).sum();
            (in_flight, window_frames.clamp(in_flight * 2, 1024), scheduler_chunk_size(threads, &total))
        } else {
            unsegmented_scheduler_limits(threads, &total)
        };
        let queue =
            ChunkScheduler::with_gpu_workers(first.len(), threads, gpu_workers, chunk_size, max_in_flight, max_queued);
        let mut painters = Vec::with_capacity(threads);
        struct PainterAbortGuard<T> {
            queue: Arc<ChunkScheduler<T>>,
            clean: bool,
        }
        impl<T> Drop for PainterAbortGuard<T> {
            fn drop(&mut self) {
                if !self.clean {
                    self.queue.abort();
                }
            }
        }
        for index in 0..threads {
            let work = Arc::clone(&queue);
            let shared = shared.clone();
            let can_paint_gpu = index < gpu_workers;
            let handle = thread::Builder::new()
                .name(format!("supermotion-paint-{index}"))
                .spawn(move || {
                    let mut abort_guard = PainterAbortGuard { queue: Arc::clone(&work), clean: false };
                    let failures = shared.failures.clone();
                    match paint(work, index, shared, can_paint_gpu) {
                        Ok(()) => abort_guard.clean = true,
                        Err(error) => record_failure(&failures, error),
                    }
                })
                .map_err(|error| Error::io("spawning a paint thread", error))?;
            painters.push(handle);
        }
        Ok(Self {
            open: (0..first.len()).map(|_| None).collect(),
            active_lanes: VecDeque::new(),
            finished: vec![false; first.len()],
            first,
            total,
            done_sender,
            done_receiver,
            window,
            target,
            shared,
            queue: Some(queue),
            painters,
        })
    }

    fn lane_of(&self, frame: u32) -> usize {
        self.first.partition_point(|&first| first <= frame).saturating_sub(1)
    }

    fn is_open(&self, lane: usize) -> bool {
        self.open[lane].is_some()
    }

    fn open(&mut self, lane: usize, failures: &FailureSlot, cancel: &Cancel) -> Result<(), Error> {
        for earlier in self.open[..lane].iter_mut().flatten() {
            earlier.sink = None;
        }
        while self.active_lanes.len() >= self.window
            && let Some(oldest) = self.active_lanes.pop_front()
        {
            self.wait_finished(oldest, failures, cancel)?;
        }
        let opened = self.spawn(lane)?;
        self.open[lane] = Some(opened);
        self.active_lanes.push_back(lane);
        Ok(())
    }

    fn wait_finished(&mut self, lane: usize, failures: &FailureSlot, cancel: &Cancel) -> Result<(), Error> {
        while !self.finished[lane] && self.open[lane].is_some() {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if failures.failed.load(Ordering::Acquire) {
                return Err(Error::engine(PAINTERS_STOPPED));
            }
            match self.done_receiver.recv_timeout(CANCEL_POLL) {
                Ok(index) => self.finished[index] = true,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        Ok(())
    }

    fn spawn(&mut self, lane: usize) -> Result<Lane, Error> {
        let (first, total) = (self.first[lane], self.total[lane]);
        let (sink, pump) = match &mut self.target {
            LaneTarget::Video { settings, files, inputs, segmented } => {
                let segmented = *segmented;
                let position = segmented.then_some((lane, self.total.len()));
                let mut encoder = settings.encoder(&files[lane], total, position);
                let (job_sender, jobs) = mpsc::sync_channel::<FrameJob>(self.painters.len() * 2);
                let done = LaneDone { lane, sender: self.done_sender.clone() };
                let events = self.shared.events.clone();
                let cancel = self.shared.cancel.clone();
                let failures = self.shared.failures.clone();
                let profiler = self.shared.profiler.clone();
                let (hashes, flatten) = (self.shared.hashes, self.shared.flatten);
                #[cfg(target_os = "linux")]
                let mut nvenc_pool: Option<Arc<OnceLock<nsh_media::NvencPixelPool>>> = None;
                if !segmented {
                    encoder.audio = std::mem::take(inputs);
                }
                encoder.validate().map_err(Error::Media)?;
                #[cfg(target_os = "linux")]
                let direct = self.shared.direct_nvenc.then(|| {
                    try_spawn_nvenc_direct(&encoder, self.shared.renderer, hashes, flatten, self.shared.opaque)
                });
                #[cfg(target_os = "linux")]
                let spawned = match direct.flatten() {
                    Some(direct) => {
                        if let Some(pool) = direct.zero_copy_nvenc_pool() {
                            let cell = Arc::new(OnceLock::new());
                            let _ = cell.set(pool);
                            nvenc_pool = Some(cell);
                        }
                        direct
                    }
                    None => Encoder::spawn(encoder)?,
                };
                #[cfg(not(target_os = "linux"))]
                let spawned = Encoder::spawn(encoder)?;
                self.shared.profiler.set_encoder_used(spawned.encoder_name());
                #[cfg(target_os = "macos")]
                if let Some(pool) = choose_zero_copy_pool(
                    segmented,
                    self.shared.flatten,
                    hashes,
                    self.shared.layout,
                    || spawned.zero_copy_pool(),
                    || spawned.zero_copy_420v_pool(),
                ) {
                    let _ = self.shared.apple_pool.set(pool);
                }
                let _ = self.shared.events.send(Event::Encoders(vec![spawned.cancel_handle()]));
                let writer = OrderedWriter::new(spawned, 16)?;
                let segments = self.shared.segments.clone();
                let pump = thread::Builder::new()
                    .name(format!("supermotion-pump-{lane}"))
                    .spawn(move || {
                        let _done = done;
                        let pumped = pump_frames(
                            writer, jobs, hashes, first, total, events, cancel, &failures, flatten, profiler,
                        );
                        let committed = pumped.and_then(|complete| match segments {
                            Some(segments) if complete => segments.commit(lane),
                            _ => Ok(()),
                        });
                        if let Err(error) = committed {
                            record_failure(&failures, error);
                        }
                    })
                    .map_err(|error| Error::io("spawning the frame pump thread", error))?;
                (
                    Sink::Pump {
                        sender: job_sender,
                        #[cfg(target_os = "linux")]
                        nvenc_pool,
                    },
                    Some(pump),
                )
            }
            LaneTarget::Null => {
                let (job_sender, jobs) = mpsc::sync_channel::<FrameJob>(self.painters.len() * 2);
                let done = LaneDone { lane, sender: self.done_sender.clone() };
                let events = self.shared.events.clone();
                let cancel = self.shared.cancel.clone();
                let failures = self.shared.failures.clone();
                let (hashes, flatten) = (self.shared.hashes, self.shared.flatten);
                let pump = thread::Builder::new()
                    .name(format!("supermotion-null-{lane}"))
                    .spawn(move || {
                        let _done = done;
                        if let Err(error) = pump_null(jobs, hashes, first, total, events, cancel, flatten) {
                            record_failure(&failures, error);
                        }
                    })
                    .map_err(|error| Error::io("spawning the null frame pump thread", error))?;
                (Sink::pump(job_sender), Some(pump))
            }
            LaneTarget::Frames { sink } => (sink.clone(), None),
        };
        Ok(Lane { sink: Some(Arc::new(sink)), pump })
    }

    fn sink(&self, lane: usize) -> Result<Arc<Sink>, Error> {
        self.open[lane].as_ref().and_then(|opened| opened.sink.clone()).ok_or_else(|| Error::engine(PAINTERS_STOPPED))
    }

    fn dispatch(&self, lane: usize, task: Task, failures: &FailureSlot, cancel: &Cancel) -> Result<(), Error> {
        let tight = task_has_eager_pixels(&task);
        let gpu_only = task.is_gpu();
        self.queue
            .as_ref()
            .ok_or_else(|| Error::engine(PAINTERS_STOPPED))?
            .push_task(lane, task, tight, gpu_only, failures, cancel)
    }

    fn abort(&self) {
        if let Some(queue) = &self.queue {
            queue.abort();
        }
    }

    fn finish(&mut self, failures: &FailureSlot) {
        if let Some(queue) = self.queue.take() {
            if failures.failed.load(Ordering::Acquire) || self.shared.cancel.is_cancelled() {
                queue.abort();
            } else {
                queue.close();
            }
        }
        for opened in self.open.iter_mut().flatten() {
            opened.sink = None;
        }
        for handle in self.painters.drain(..) {
            if handle.join().is_err() {
                record_failure(failures, Error::engine("a paint thread panicked"));
            }
        }
        for opened in self.open.iter_mut().flatten() {
            if let Some(pump) = opened.pump.take()
                && pump.join().is_err()
            {
                record_failure(failures, Error::engine("the frame pump panicked"));
            }
        }
    }
}

fn segment_window(segments: Segments, lane_count: usize, concurrency: usize, cores: usize) -> usize {
    let max_cap = if cores >= 24 { 8 } else { 4 };
    let cap = if cores <= 2 { 1 } else { (cores / 4).clamp(2, max_cap) };
    match segments {
        Segments::Off => 1,
        Segments::Count(count) => (count as usize).min(lane_count).min(cap).max(1),
        Segments::Auto => lane_count.min(concurrency).min(cap).max(1),
    }
}

fn segment_threads(window: usize, cores: usize) -> Option<u32> {
    if window <= 1 {
        return None;
    }
    Some(((cores * 3 / 2) / window).clamp(2, cores.max(2)) as u32)
}

fn segments_exceed_cores_warning(segments: Segments, lane_count: usize, window: usize, cores: usize) -> Option<String> {
    let Segments::Count(count) = segments else {
        return None;
    };
    (count as usize > cores && lane_count > 1).then(|| {
        format!(
            "--segments {count} exceeds the {cores} available CPU core(s); running at most {window} encoder(s) at once (use --segments auto or <= {cores} to avoid starving encoders)"
        )
    })
}

const AUTO_SEGMENT_PIXEL_BUDGET: u64 = 300_000_000;

fn auto_hw_segments(total: u32) -> u32 {
    if total < 90 {
        1
    } else if total < 240 {
        2
    } else {
        3
    }
}

fn effective_segments(segments: Segments, total: u32, cached: bool, is_hw_encoder: bool) -> Segments {
    if segments == Segments::Auto && !cached && is_hw_encoder {
        Segments::Count(auto_hw_segments(total))
    } else {
        segments
    }
}

fn unsegmented_scheduler_limits(threads: usize, total: &[u32]) -> (usize, usize, usize) {
    let threads = threads.max(1);
    let chunk_size = scheduler_chunk_size(threads, total);
    let min_in_flight = threads.max(4);
    let max_in_flight = (threads * chunk_size).min(64).max(min_in_flight);
    let max_queued = max_in_flight.max((threads * 3).max(8));
    (max_in_flight, max_queued, chunk_size)
}

fn auto_segment_length(total: u32, fps: f64, size: FrameSize) -> u32 {
    let by_time = (2.0 * fps).ceil() as u32;
    let pixels_per_frame = u64::from(size.width).saturating_mul(u64::from(size.height)).max(1);
    let by_pixels = (AUTO_SEGMENT_PIXEL_BUDGET / pixels_per_frame).clamp(1, u64::from(u32::MAX)) as u32;
    by_time.min(by_pixels).max(total.div_ceil(MAX_SEGMENTS)).clamp(1, total.max(1))
}

fn segment_frame_counts(segments: Segments, total: u32, fps: f64, size: FrameSize) -> Result<Vec<u32>, Error> {
    let counts = match segments {
        Segments::Off => vec![total],
        Segments::Count(count) => {
            if !(1..=MAX_SEGMENTS).contains(&count) {
                return Err(Error::invalid(format!("--segments must be between 1 and {MAX_SEGMENTS}, got {count}")));
            }
            let count = count.min(total.max(1));
            let (each, extra) = (total / count, total % count);
            (0..count).map(|index| each + u32::from(index < extra)).collect()
        }
        Segments::Auto => {
            let length = auto_segment_length(total, fps, size);
            let mut counts = Vec::new();
            let mut left = total;
            while left > 0 {
                let frames = left.min(length);
                counts.push(frames);
                left -= frames;
            }
            counts
        }
    };
    Ok(counts)
}

fn yuv_layout(codec: Codec, hardware: Hardware) -> FrameLayout {
    match nsh_media::resolve_hardware(codec, hardware) {
        Ok(Hardware::Software) => FrameLayout::Yuv420p,
        _ => FrameLayout::Nv12,
    }
}

fn check_segmenting(codec: Codec, backend: Backend, hardware: Hardware) -> Result<(), Error> {
    if !matches!(codec, Codec::H264 | Codec::Hevc | Codec::Vp9 | Codec::Av1) {
        return Err(Error::invalid(format!("--segments writes H.264, HEVC, VP9 or AV1, not {codec}")));
    }
    if backend == Backend::Native {
        return Err(Error::invalid("--segments needs the ffmpeg encoder; use --encoder ffmpeg or drop --segments"));
    }
    match hardware {
        Hardware::VideoToolbox if !matches!(codec, Codec::H264 | Codec::Hevc) => {
            return Err(Error::invalid(format!("VideoToolbox cannot encode {codec}; use --hardware software")));
        }
        Hardware::Nvenc if !matches!(codec, Codec::H264 | Codec::Hevc | Codec::Av1) => {
            return Err(Error::invalid(format!("NVENC cannot encode {codec}; use --hardware software")));
        }
        Hardware::Qsv if !matches!(codec, Codec::H264 | Codec::Hevc) => {
            return Err(Error::invalid(format!("QSV cannot encode {codec}; use --hardware software")));
        }
        Hardware::Amf if !matches!(codec, Codec::H264 | Codec::Hevc) => {
            return Err(Error::invalid(format!("AMF cannot encode {codec}; use --hardware software")));
        }
        Hardware::Vaapi if !matches!(codec, Codec::H264 | Codec::Hevc) => {
            return Err(Error::invalid(format!("VAAPI cannot encode {codec}; use --hardware software")));
        }
        _ => {}
    }
    Ok(())
}

#[derive(Default)]
struct BlurBuffers {
    sums: Vec<u32>,
    scratch: Vec<u8>,
}

fn blend(
    painter: &mut Painter,
    buffers: &mut BlurBuffers,
    parts: &[(DisplayList, u32)],
    total: u32,
    output: &FrameOutput,
    #[cfg(target_os = "linux")] nvenc_pool: Option<&nsh_media::NvencPixelPool>,
) -> Result<Frame, Error> {
    let parts = &whole_for_undrawable(parts, painter.gpu_context())?;
    let Some((first, _)) = parts.first() else {
        return Err(Error::engine("a blended frame has no sub-frames"));
    };
    #[cfg(target_os = "macos")]
    if let Some(frame) = paint_into_pixel_buffer(
        painter,
        output,
        |painter, surface| painter.paint_blended_into_io_surface_async(parts, total, surface),
        |painter, y, uv| painter.paint_blended_into_420v_io_surface_async(parts, total, y, uv),
    )? {
        return Ok(frame);
    }
    #[cfg(target_os = "linux")]
    if let Some(frame) = paint_into_nvenc_buffer(painter, output, nvenc_pool, |painter, dst| {
        painter.paint_blended_into_external_nv12(parts, total, dst)
    })? {
        return Ok(frame);
    }
    let width = first.size().width.round().max(1.0) as u32;
    let height = first.size().height.round().max(1.0) as u32;
    let size = FrameSize::new(width, height);
    let len = size.rgba_len();
    if painter.is_gpu() && output.layout.is_4_2_0() {
        let mut buffer = output.pool.take(size.pixel_count() * 3 / 2);
        if painter.paint_blended_yuv(parts, total, output.layout == FrameLayout::Yuv420p, &mut buffer)? {
            return Ok(Frame::pooled(size, output.layout, buffer, &output.pool)?);
        }
        output.pool.give(buffer);
    }
    let mut straight = output.pool.take(len);
    if painter.is_gpu() {
        painter.paint_blended(parts, total, &mut straight)?;
    } else {
        buffers.sums.clear();
        buffers.sums.resize(len, 0);
        buffers.scratch.resize(len, 0);
        painter.begin_blend(parts);
        let painted = (|| -> Result<(), Error> {
            for (list, weight) in parts {
                painter.paint(list, &mut buffers.scratch)?;
                accumulate(&buffers.scratch, *weight, &mut buffers.sums, output.opaque);
            }
            Ok(())
        })();
        painter.end_blend();
        painted?;
        resolve(&buffers.sums, total, &mut straight);
    }
    let straight = Frame::pooled(size, FrameLayout::Rgba, straight, &output.pool)?;
    match output.layout {
        FrameLayout::Rgba => Ok(straight),
        layout => {
            let mut buffer = output.pool.take(size.pixel_count() * 3 / 2);
            let convert = if layout == FrameLayout::Nv12 { nv12_from_straight } else { yuv420p_from_straight };
            convert(straight.data(), width as usize, height as usize, &mut buffer)?;
            Ok(Frame::pooled(size, layout, buffer, &output.pool)?)
        }
    }
}

fn whole_for_undrawable(
    parts: &[(DisplayList, u32)],
    gpu: Option<&nsh_render::SharedGpuContext>,
) -> Result<Vec<(DisplayList, u32)>, Error> {
    let mut kept: Vec<(DisplayList, u32)> = Vec::with_capacity(parts.len());
    for (list, weight) in parts {
        if let Err(error) = crate::three::prepare_list(list, gpu) {
            let Some((_, whole)) = kept.first_mut() else {
                return Err(error);
            };
            *whole += weight;
        } else {
            kept.push((list.clone(), *weight));
        }
    }
    Ok(kept)
}

enum SubFrames {
    Empty,
    Single { list: DisplayList, hash: [u8; 32] },
    Multi { parts: Vec<(DisplayList, u32)>, last_hash: [u8; 32], hasher: Box<blake3::Hasher> },
}

impl SubFrames {
    fn new() -> Self {
        Self::Empty
    }

    fn push(&mut self, list: DisplayList, hash: [u8; 32], times: u32) {
        match self {
            Self::Empty if times == 1 => {
                *self = Self::Single { list, hash };
            }
            Self::Empty => {
                let mut hasher = Box::new(blake3::Hasher::new());
                for _ in 0..times {
                    hasher.update(&hash);
                }
                let mut parts = Vec::with_capacity(16);
                parts.push((list, times));
                *self = Self::Multi { parts, last_hash: hash, hasher };
            }
            Self::Single { .. } => {
                let Self::Single { list: first, hash: first_hash } = std::mem::replace(self, Self::Empty) else {
                    unreachable!()
                };
                let mut hasher = Box::new(blake3::Hasher::new());
                hasher.update(&first_hash);
                for _ in 0..times {
                    hasher.update(&hash);
                }
                let mut parts = Vec::with_capacity(16);
                if first_hash == hash {
                    parts.push((first, 1 + times));
                } else {
                    parts.push((first, 1));
                    parts.push((list, times));
                }
                *self = Self::Multi { parts, last_hash: hash, hasher };
            }
            Self::Multi { parts, last_hash, hasher } => {
                for _ in 0..times {
                    hasher.update(&hash);
                }
                if *last_hash == hash
                    && let Some((_, weight)) = parts.last_mut()
                {
                    *weight += times;
                } else {
                    *last_hash = hash;
                    parts.push((list, times));
                }
            }
        }
    }

    fn repeat_whole(&mut self) {
        match self {
            Self::Empty => {}
            Self::Single { .. } => {
                let Self::Single { list, hash } = std::mem::replace(self, Self::Empty) else { unreachable!() };
                let mut hasher = Box::new(blake3::Hasher::new());
                hasher.update(&hash);
                hasher.update(&hash);
                *self = Self::Multi { parts: vec![(list, 2)], last_hash: hash, hasher };
            }
            Self::Multi { parts, last_hash, hasher } => {
                hasher.update(last_hash);
                parts[0].1 += 1;
            }
        }
    }

    fn finish(self, samples: u32) -> ([u8; 32], Vec<(DisplayList, u32)>) {
        match self {
            Self::Empty => ([0; 32], Vec::new()),
            Self::Single { list, hash } => (hash, vec![(list, 1)]),
            Self::Multi { parts, last_hash, hasher } => {
                let key = if samples == 1 { last_hash } else { *hasher.finalize().as_bytes() };
                (key, parts)
            }
        }
    }
}

pub(crate) fn parts_key(hashes: impl Iterator<Item = [u8; 32]>, samples: u32) -> [u8; 32] {
    let mut hashes = hashes;
    let Some(first) = hashes.next() else { return [0; 32] };
    if samples == 1 {
        return first;
    }
    let mut hasher = blake3::Hasher::new();
    hasher.update(&first);
    for hash in hashes {
        hasher.update(&hash);
    }
    *hasher.finalize().as_bytes()
}

pub(crate) struct Stepped {
    pub(crate) key: [u8; 32],
    pub(crate) parts: Vec<(DisplayList, u32)>,
    pub(crate) total: u32,
}

pub(crate) struct StepSetup<'a> {
    pub(crate) scale: f32,
    pub(crate) props: Option<&'a Value>,
    pub(crate) composition: Option<&'a str>,
    pub(crate) motion_blur: Option<MotionBlur>,
    pub(crate) system_fonts: bool,
    pub(crate) decoders: DecoderKill,
    pub(crate) gpu: Option<Arc<nsh_render::Gpu>>,
    pub(crate) gpu_views: bool,
    pub(crate) warnings: bool,
    pub(crate) delay_timeout: Duration,
    pub(crate) images: ImageStore,
}

pub(crate) const ANIMATED_SVG: &str = "is drawn still in every frame";
pub(crate) const ANIMATED_SVG_FIX: &str =
    "animate it from the frame, with <Svg draw>, <Path>, <Morph> or a transform, or use a <Lottie> or a <Video>";

pub(crate) struct Stepper {
    driver: Driver<SkiaTextEngine>,
    scene: Scene,
    fonts: Arc<FontRegistry>,
    assets: AssetResolver,
    gpu: Option<Arc<nsh_render::Gpu>>,
    gpu_checked: bool,
    preloader: Painter,
    videos: VideoFrames,
    three: Arc<crate::three::ThreeScenes>,
    sksl: Arc<crate::sksl::SkslShaders>,
    lottie: Arc<crate::lottie::LottieSlots>,
    svgs: crate::svg_motion::SvgMotions,
    webgpu: crate::webgpu_views::WebGpuCanvases,
    gpu_views: Option<GpuFrames>,
    images: ImageStore,
    warnings: bool,
    seen_images: FxHashSet<Arc<str>>,
    meta: CompositionMeta,
    offsets: Vec<f64>,
    samples: u32,
    start_frame: u32,
    anchored: bool,
    crop: Option<Crop>,
    strict_gpu: bool,
    step_batches: Vec<MountBatch>,
}

#[derive(Default)]
struct StepRuntime {
    answers: KitAnswers,
    shared_fonts: Option<Arc<FontRegistry>>,
    audio_pass: bool,
    frames: Option<FrameSpan>,
    gpu_active: bool,
    shared_bakes: Option<crate::driver::SharedBakes>,
    shared_three_assets: Option<Arc<crate::three::SceneAssets>>,
}

impl Stepper {
    pub(crate) fn start(
        bundle: &Bundle,
        setup: StepSetup<'_>,
        cancel: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, Error> {
        Self::start_with_runtime(bundle, setup, StepRuntime::default(), cancel)
    }

    fn start_with_runtime(
        bundle: &Bundle,
        setup: StepSetup<'_>,
        runtime: StepRuntime,
        cancel: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, Error> {
        let viewport = Size::new(Points(1920.0), Points(1080.0));
        let fonts = runtime.shared_fonts.unwrap_or_else(|| Arc::new(FontRegistry::new(setup.system_fonts)));
        let mut driver = Driver::start_with_three_assets(
            bundle,
            viewport,
            setup.scale,
            SkiaTextEngine::with_fonts(fonts.clone()).warnings(setup.warnings),
            DriverOptions { track_animations: false, delay_timeout: setup.delay_timeout },
            runtime.shared_three_assets,
        )?;
        let assets = driver.assets();
        driver.set_fonts(fonts.clone());
        driver.share_kit_answers(runtime.answers);
        driver.set_gpu_active(runtime.gpu_active);
        if let Some(bakes) = runtime.shared_bakes {
            driver.share_bakes(bakes);
        }
        driver.set_cancel_check(cancel);
        if runtime.audio_pass {
            driver.set_audio_pass(true)?;
        }
        if let Some(props) = setup.props {
            driver.set_props(props.clone())?;
        }
        let meta = driver.select(setup.composition)?;
        let start_frame = if !runtime.audio_pass && bundle.studio && bundle_can_direct_seek(bundle) {
            resolve_range(runtime.frames, &meta)?.start
        } else {
            0
        };
        let blur = (!runtime.audio_pass).then(|| setup.motion_blur.or(meta.motion_blur)).flatten();
        let samples = blur.map_or(1, |blur| blur.samples);
        let shutter = blur.map_or(0.0, |blur| blur.shutter_angle / 360.0);
        let offsets = (0..samples).map(|index| f64::from(index) / f64::from(samples) * shutter).collect();
        let mut scene = Scene::new(meta.size(), setup.scale);
        scene.set_background(meta.background);
        let mut preloader = Painter::new();
        configure(&mut preloader, &assets);
        preloader.set_image_store(setup.images.clone());
        let videos = VideoFrames::new(assets.clone(), setup.decoders);
        let three = driver.three_scenes();
        let sksl = driver.sksl_shaders();
        let lottie = driver.lottie_slots();
        let mut stepper = Self {
            driver,
            scene,
            fonts,
            assets,
            gpu: setup.gpu,
            gpu_checked: false,
            preloader,
            videos,
            three,
            sksl,
            lottie,
            svgs: crate::svg_motion::SvgMotions::new(setup.images.clone()),
            webgpu: crate::webgpu_views::WebGpuCanvases::default(),
            gpu_views: setup.gpu_views.then(GpuFrames::default),
            images: setup.images,
            warnings: setup.warnings,
            seen_images: FxHashSet::default(),
            meta,
            offsets,
            samples,
            start_frame,
            anchored: false,
            crop: None,
            strict_gpu: false,
            step_batches: Vec::new(),
        };
        if start_frame > 0 {
            stepper.anchor_at_zero()?;
            let mut cursor = 0u32;
            while let Some(boundary) =
                next_overlapping_sequence_start(&stepper.driver.studio().tracks, cursor, start_frame)
            {
                stepper.driver.seek_to(boundary);
                stepper.step(boundary, false)?;
                cursor = boundary;
            }
            stepper.driver.seek_to(start_frame);
        }
        Ok(stepper)
    }

    fn anchor_at_zero(&mut self) -> Result<(), Error> {
        if self.anchored {
            return Ok(());
        }
        self.anchored = true;
        // why: nsh-core's Animator anchors timing animations on their first tick, so Composition's clock must anchor at t = 0 before jumping.
        for batch in self.driver.take_pending() {
            self.scene.apply(&batch);
        }
        let finished = self.scene.tick(0.0);
        self.driver.report_finished(finished)
    }

    pub(crate) fn set_strict_gpu(&mut self, strict: bool) {
        self.strict_gpu = strict;
    }

    pub(crate) fn start_frame(&self) -> u32 {
        self.start_frame
    }

    pub(crate) fn samples(&self) -> u32 {
        self.samples
    }

    pub(crate) fn declares_bakes(&self) -> bool {
        self.driver.declares_bakes(&self.meta.id)
    }

    fn seek_for_parallel(&mut self, prev_end: u32, target: u32) -> Result<(), Error> {
        if target > prev_end {
            self.anchor_at_zero()?;
        }
        let mut cursor = prev_end;
        while let Some(boundary) = next_overlapping_sequence_start(&self.driver.studio().tracks, cursor, target) {
            self.driver.seek_to(boundary);
            self.step(boundary, false)?;
            cursor = boundary;
        }
        self.driver.seek_to(target);
        Ok(())
    }

    pub(crate) fn meta(&self) -> &CompositionMeta {
        &self.meta
    }

    pub(crate) fn three(&self) -> &Arc<crate::three::ThreeScenes> {
        &self.three
    }

    pub(crate) fn audio_clips(&self) -> Vec<crate::AudioClip> {
        self.driver.audio_clips()
    }

    pub(crate) fn studio(&self) -> crate::driver::StudioInfo {
        self.driver.studio()
    }

    pub(crate) fn fonts(&self) -> Arc<FontRegistry> {
        self.fonts.clone()
    }

    pub(crate) fn assets(&self) -> AssetResolver {
        self.assets.clone()
    }

    pub(crate) fn bake_reports(&self) -> &[BakeReport] {
        self.driver.bake_reports()
    }

    pub(crate) fn videos(&mut self) -> &mut VideoFrames {
        &mut self.videos
    }

    pub(crate) fn views_left_out(&self, kind: &str) -> usize {
        self.scene.stats().views_left_out(kind)
    }

    fn warn_of_still_svgs(&self) {
        if self.driver.drew_animated_inline_svg() {
            self.images.note_still_svg("", "an animated SVG with draw");
        }
        if self.three.drew_animated_svg() {
            self.images.note_still_svg("", "an animated SVG in a 3D texture");
        }
        if self.sksl.drew_animated_svg() {
            self.images.note_still_svg("", "an animated SVG in a RuntimeShader");
        }
        if self.warnings {
            for StillSvg { image, part } in self.images.take_unreported_still_svgs() {
                eprintln!("warning: {image}: {part} {ANIMATED_SVG}; {ANIMATED_SVG_FIX}");
            }
        }
    }

    pub(crate) fn caption_pages(&self) -> Vec<crate::reading_speed::CaptionPage> {
        self.driver.caption_pages()
    }

    pub(crate) fn still_svgs(&self) -> Vec<StillSvg> {
        self.images.still_svgs()
    }

    pub(crate) fn step(&mut self, frame: u32, paint: bool) -> Result<Option<Stepped>, Error> {
        let stepped = self.step_sub_frames(frame, paint);
        stepped.map_err(|error| if self.driver.between_frames() { error.in_sub_frame() } else { error })
    }

    fn step_sub_frames(&mut self, frame: u32, paint: bool) -> Result<Option<Stepped>, Error> {
        if frame == 0 {
            self.anchored = true;
        }
        let mut subframes = SubFrames::new();
        let held = self.meta.duration_in_frames > 1 && frame + 1 >= self.meta.duration_in_frames;
        let steps = if paint && !held { self.offsets.len() } else { 1 };
        let times = if held { self.samples } else { 1 };
        for index in 0..steps {
            let offset = self.offsets[index];
            let time = self.driver.step_at_into(frame, offset, &mut self.step_batches)?;
            for batch in &self.step_batches {
                self.scene.apply(batch);
            }
            let finished = self.scene.tick(time);
            self.driver.report_finished(finished)?;
            report_scrolls(&mut self.driver, &mut self.scene, time)?;
            report_shaders(&mut self.driver, &mut self.scene, self.gpu.as_deref(), &mut self.gpu_checked)?;
            if let Some(views) = self.gpu_views.as_mut() {
                views.step(&self.driver, &mut self.scene, time)?;
            }
            if !paint {
                continue;
            }
            match self.resolved_list(time) {
                Ok(list) => {
                    let hash = list.hash();
                    subframes.push(list, hash, times);
                }
                Err(error) if index > 0 => {
                    if self.strict_gpu {
                        return Err(error);
                    }
                    log::warn!(
                        target: USER_LOG_TARGET,
                        "motion blur subframe {index} of frame {frame} failed ({error}); repeating whole frame"
                    );
                    self.seen_images.clear();
                    subframes.repeat_whole();
                }
                Err(error) => return Err(error),
            }
        }
        self.videos.end_pass();
        if !paint {
            return Ok(None);
        }
        self.warn_of_still_svgs();
        let (key, parts) = subframes.finish(self.samples);
        Ok(Some(Stepped { key, parts, total: self.samples }))
    }

    fn resolved_list(&mut self, time: f64) -> Result<DisplayList, Error> {
        let mut list = self.scene.display_list();
        let mut has_shader = false;
        let mut has_image = false;
        let mut has_bake = false;
        let mut has_video = false;
        let mut has_sksl = false;
        let mut has_lottie = false;
        let mut has_three = false;
        let mut has_webgpu = false;
        let mut has_gpu_view = false;
        let mut has_canvas_image = false;
        list.visit(&mut |item| match item {
            DisplayItem::ShaderFill { .. } | DisplayItem::SaveLayerShader { .. } => {
                has_shader = true;
            }
            DisplayItem::Canvas(canvas) => {
                if !has_canvas_image && canvas.drawing.images().next().is_some() {
                    has_canvas_image = true;
                }
            }
            DisplayItem::Image(image) => {
                has_image = true;
                let key = image.key.as_ref();
                if key.starts_with(crate::bake::picture::CARRIER) {
                    has_bake = true;
                } else if key.starts_with(crate::video::CARRIER) {
                    has_video = true;
                } else if key.starts_with(crate::sksl::CARRIER) {
                    has_sksl = true;
                } else if key.starts_with(crate::lottie::CARRIER) {
                    has_lottie = true;
                } else if key.starts_with(crate::three::CARRIER) {
                    has_three = true;
                } else if key.starts_with(nsh_scene::WEBGPU_VIEW_PREFIX) {
                    has_webgpu = true;
                } else if key.starts_with(nsh_scene::GPU_VIEW_PREFIX) {
                    has_gpu_view = true;
                }
            }
            _ => {}
        });
        if has_shader
            && !self.gpu_checked
            && let Some(gpu) = self.gpu.as_deref()
        {
            require_gpu(gpu, &mut self.gpu_checked)?;
        }
        list.set_fonts(self.fonts.version());
        if has_image {
            crate::remote::resolve_images(&mut list)?;
            crate::materialized::resolve_stills(&mut list, &self.assets)?;
            if has_bake {
                crate::bake::picture::resolve(&mut list)?;
            }
            if has_video {
                self.videos.resolve(&mut list)?;
            }
            if has_sksl {
                self.sksl.resolve(&mut list, &mut self.videos, &self.fonts)?;
            }
            if has_lottie {
                self.lottie.resolve(&mut list, time * self.meta.fps)?;
            }
            self.svgs.resolve(&mut list, time, |key| {
                let path = self.preloader.image_path(key).ok()?;
                self.assets.note(&path);
                Some(path)
            });
            if has_three {
                self.three.resolve(&mut list, self.crop)?;
            }
            if has_webgpu {
                self.webgpu.resolve(&mut list)?;
            }
            if has_gpu_view && let Some(views) = self.gpu_views.as_mut() {
                views.resolve(&mut list)?;
            }
        }
        if (has_image || has_canvas_image) && has_new_image(&list, &mut self.seen_images) {
            visit_image_files(&list, |key| {
                if !key.starts_with(nsh_render::MOVED_SVG)
                    && let Ok(path) = self.preloader.image_path(key)
                {
                    self.assets.note(&path);
                }
            });
            if let Some(error) = self.preloader.preload(&list).into_iter().next() {
                return Err(Error::Render(error));
            }
        }
        Ok(list)
    }
}

pub(crate) struct FramePainter {
    painters: LanePainters,
    renderer: Renderer,
    allow_software_gpu: bool,
    cpu_slow_gate: CpuSlowGate,
    expected_frames: u32,
    warned_auto_gpu: AtomicBool,
    assets: AssetResolver,
    fonts: Arc<FontRegistry>,
    gpu: Arc<nsh_render::Gpu>,
    images: ImageStore,
    shared_caches: Arc<dyn std::any::Any + Send + Sync>,
    blur: BlurBuffers,
    output: FrameOutput,
    scratch: Vec<u8>,
}

impl FramePainter {
    pub(crate) fn new(
        assets: &AssetResolver,
        fonts: Arc<FontRegistry>,
        gpu: Arc<nsh_render::Gpu>,
        images: ImageStore,
        renderer: Renderer,
    ) -> Self {
        Self {
            painters: LanePainters::default(),
            renderer,
            allow_software_gpu: env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU"),
            cpu_slow_gate: CpuSlowGate::new(renderer, false, false),
            expected_frames: 1,
            warned_auto_gpu: AtomicBool::new(false),
            assets: assets.clone(),
            fonts,
            gpu,
            images,
            shared_caches: Painter::new_shared_caches(),
            blur: BlurBuffers::default(),
            output: FrameOutput::rgba(),
            scratch: Vec::new(),
        }
    }

    pub(crate) fn with_allow_software_gpu(mut self, allow: bool) -> Self {
        self.allow_software_gpu = allow || env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU");
        self
    }

    pub(crate) fn with_cpu_guard(mut self, allow_slow_cpu: bool, interactive: bool) -> Self {
        self.cpu_slow_gate = CpuSlowGate::new(self.renderer, allow_slow_cpu, interactive);
        self
    }

    pub(crate) fn set_allow_slow_cpu(&mut self, allow: bool) {
        self.cpu_slow_gate.set_allow_slow_cpu(allow);
    }

    pub(crate) fn set_expected_frames(&mut self, frames: u32) {
        self.expected_frames = frames.max(1);
    }

    pub(crate) fn paint(&mut self, stepped: &Stepped) -> Result<Frame, Error> {
        let on_gpu = should_use_gpu_with(
            self.renderer,
            self.allow_software_gpu,
            &stepped.parts,
            stepped.total,
            &self.warned_auto_gpu,
        )?;
        if !on_gpu {
            self.cpu_slow_gate.check(&stepped.parts, self.expected_frames, stepped.total)?;
        }
        let painter =
            self.painters.get(on_gpu, &self.assets, &self.fonts, &self.gpu, &self.images, Some(&self.shared_caches))?;
        match stepped.parts.as_slice() {
            [(list, _)] => paint_list(
                painter,
                list,
                &self.output,
                &mut self.scratch,
                #[cfg(target_os = "linux")]
                None,
            ),
            parts => blend(
                painter,
                &mut self.blur,
                parts,
                stepped.total,
                &self.output,
                #[cfg(target_os = "linux")]
                None,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Renderer {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

const GPU_PIXELS: u64 = 3840 * 2160;
const GPU_SAMPLES: u32 = 4;
const HEAVY_SHADOW_BLUR: f32 = 64.0;
const HEAVY_SHADOW_WORK: f32 = 200.0;

#[cfg(test)]
pub(crate) fn should_use_gpu(renderer: Renderer, parts: &[(DisplayList, u32)], total: u32) -> Result<bool, Error> {
    let warned = AtomicBool::new(false);
    should_use_gpu_with(renderer, env_truthy("SUPERMOTION_ALLOW_SOFTWARE_GPU"), parts, total, &warned)
}

fn should_use_gpu_with(
    renderer: Renderer,
    allow_software_gpu: bool,
    parts: &[(DisplayList, u32)],
    total: u32,
    warned_auto_gpu: &AtomicBool,
) -> Result<bool, Error> {
    match renderer {
        Renderer::Cpu => Ok(false),
        Renderer::Gpu => gpu_ready_checked(allow_software_gpu).map(|info| {
            if let Some(warning) = cpu_gpu_adapter_warning(&info) {
                log::warn!(target: USER_LOG_TARGET, "{warning}");
            }
            true
        }),
        Renderer::Auto => {
            if !gains_from_gpu(parts, total) {
                return Ok(false);
            }
            select_auto_gpu(&gpu_ready(), allow_software_gpu, warned_auto_gpu)
        }
    }
}

fn select_auto_gpu(
    probe: &Result<nsh_render::GpuAdapterInfo, Error>,
    allow_software_gpu: bool,
    warned_auto_gpu: &AtomicBool,
) -> Result<bool, Error> {
    match probe {
        Ok(info) if info.is_cpu && !allow_software_gpu => {
            if !warned_auto_gpu.swap(true, Ordering::AcqRel) {
                log::warn!(
                    target: USER_LOG_TARGET,
                    "--renderer auto skipped CPU software GPU adapter {:?} ({}); falling back to CPU renderer",
                    info.name,
                    info.backend
                );
            }
            Ok(false)
        }
        Ok(_) => Ok(true),
        Err(error) => {
            if !warned_auto_gpu.swap(true, Ordering::AcqRel) {
                log::warn!(target: USER_LOG_TARGET, "--renderer auto falling back to CPU: {error}");
            }
            Ok(false)
        }
    }
}

const ALLOW_SLOW_CPU_ENV: &str = "SUPERMOTION_ALLOW_SLOW_CPU";

pub(crate) struct CpuSlowGate {
    renderer: Renderer,
    allow_slow_cpu: bool,
    interactive: bool,
    consented: bool,
    warned: bool,
}

impl CpuSlowGate {
    pub(crate) fn new(renderer: Renderer, allow_slow_cpu: bool, interactive: bool) -> Self {
        Self::from_parts(renderer, allow_slow_cpu || env_truthy(ALLOW_SLOW_CPU_ENV), interactive)
    }

    fn from_parts(renderer: Renderer, allow_slow_cpu: bool, interactive: bool) -> Self {
        Self { renderer, allow_slow_cpu, interactive, consented: false, warned: false }
    }

    pub(crate) fn set_allow_slow_cpu(&mut self, allow: bool) {
        self.allow_slow_cpu = allow || env_truthy(ALLOW_SLOW_CPU_ENV);
    }

    pub(crate) fn check(
        &mut self,
        parts: &[(DisplayList, u32)],
        frame_count: u32,
        motion_blur_samples: u32,
    ) -> Result<(), Error> {
        if self.allow_slow_cpu || self.consented {
            return Ok(());
        }
        let Some(workload) = crate::three::slow_cpu_workload(parts, frame_count, motion_blur_samples) else {
            return Ok(());
        };
        let is_tty = workload.has_path_tracing
            && self.interactive
            && std::io::stdin().is_terminal()
            && std::io::stderr().is_terminal();
        if !is_tty {
            let mut empty = std::io::empty();
            let mut sink = std::io::sink();
            return self.gate_workload(&workload, false, &mut empty, &mut sink);
        }
        let mut stdin = std::io::stdin().lock();
        let mut stderr = std::io::stderr().lock();
        self.gate_workload(&workload, true, &mut stdin, &mut stderr)
    }

    fn gate_workload(
        &mut self,
        workload: &crate::three::SlowCpuWorkload,
        is_tty: bool,
        input: &mut impl BufRead,
        err: &mut impl Write,
    ) -> Result<(), Error> {
        if self.allow_slow_cpu || self.consented {
            return Ok(());
        }
        let reason = match self.renderer {
            Renderer::Cpu => "--renderer cpu",
            Renderer::Auto => "--renderer auto fell back to CPU (no hardware GPU available)",
            Renderer::Gpu => "CPU fallback",
        };
        let features = workload.features.join(", ");
        let frame_label =
            if workload.frames == 1 { "1 frame".to_owned() } else { format!("{} frames", workload.frames) };
        let size_label = if workload.max_width > 0 && workload.max_height > 0 {
            format!("{}x{}, {frame_label}", workload.max_width, workload.max_height)
        } else {
            frame_label
        };
        if !workload.has_path_tracing {
            if !self.warned {
                self.warned = true;
                log::warn!(
                    target: USER_LOG_TARGET,
                    "slow CPU render ({reason}; {size_label}): {features}. Use a GPU (--renderer gpu) for faster renders, or pass --allow-slow-cpu (MCP: allow_slow_cpu: true, env: {ALLOW_SLOW_CPU_ENV}=1) to silence this warning"
                );
            }
            return Ok(());
        }
        let speed_note = "Ray tracing on CPU can drop below 1 fps and turn a short render into hours";
        if is_tty {
            let _ = write!(
                err,
                "\r\x1b[2Kwarning: slow CPU render detected ({reason})\n  features: {features}\n  workload: {size_label}\n  note: {speed_note}.\n[y/N] Continue on CPU? "
            );
            let _ = err.flush();
            let mut line = String::new();
            let approved = input
                .read_line(&mut line)
                .is_ok_and(|n| n > 0 && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"));
            if approved {
                self.consented = true;
                return Ok(());
            }
            return Err(Error::slow_cpu(format!(
                "aborted slow CPU render ({size_label}): {features}. Use a GPU (--renderer gpu) or pass --allow-slow-cpu (or set {ALLOW_SLOW_CPU_ENV}=1) to run on CPU"
            )));
        }
        Err(Error::slow_cpu(format!(
            "refused slow CPU render ({reason}; {size_label}): {features}. {speed_note}; use a GPU (--renderer gpu), or pass --allow-slow-cpu (MCP: allow_slow_cpu: true, env: {ALLOW_SLOW_CPU_ENV}=1)"
        )))
    }
}

fn env_truthy(key: &str) -> bool {
    std::env::var_os(key).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn check_gpu_adapter(
    info: nsh_render::GpuAdapterInfo,
    allow_software_gpu: bool,
) -> Result<nsh_render::GpuAdapterInfo, Error> {
    if info.is_cpu && !allow_software_gpu {
        return Err(Error::Render(nsh_render::RenderError::gpu_renderer(format!(
            "--renderer gpu rejected CPU software rasterizer {:?} ({}); pass --allow-software-gpu or set SUPERMOTION_ALLOW_SOFTWARE_GPU=1",
            info.name, info.backend
        ))));
    }
    Ok(info)
}

fn gpu_active_for_bake(
    renderer: Renderer,
    allow_software_gpu: bool,
    probe: impl FnOnce() -> Option<nsh_render::GpuAdapterInfo>,
) -> bool {
    match renderer {
        Renderer::Cpu => false,
        Renderer::Gpu => true,
        Renderer::Auto => probe().is_some_and(|info| !info.is_cpu || allow_software_gpu),
    }
}

fn gpu_ready_checked(allow_software_gpu: bool) -> Result<nsh_render::GpuAdapterInfo, Error> {
    check_gpu_adapter(gpu_ready()?, allow_software_gpu)
}

fn gains_from_gpu(parts: &[(DisplayList, u32)], total: u32) -> bool {
    total >= GPU_SAMPLES
        || parts.iter().any(|(list, _)| {
            let size = list.size();
            let pixels = size.width.round().max(0.0) as u64 * size.height.round().max(0.0) as u64;
            let mut heavy = pixels >= GPU_PIXELS;
            let mut shadow_work = 0.0f32;
            list.visit(&mut |item| {
                heavy |= match item {
                    DisplayItem::SaveLayerFilter { .. }
                    | DisplayItem::BackdropFilter { .. }
                    | DisplayItem::SaveLayerShader { .. }
                    | DisplayItem::ShaderFill { .. } => true,
                    DisplayItem::BoxShadow(shadow) => {
                        shadow_work += shadow.blur.max(0.0);
                        shadow.blur >= HEAVY_SHADOW_BLUR || shadow_work >= HEAVY_SHADOW_WORK
                    }
                    DisplayItem::Image(image) => {
                        image.key.starts_with(nsh_render::GPU_VIEW_FRAME)
                            || image.key.starts_with(crate::three::RESOLVED)
                            || image.key.starts_with(crate::sksl::RESOLVED)
                            || image.key.starts_with(crate::lottie::RESOLVED)
                            || image.key.starts_with(crate::webgpu_views::RESOLVED)
                    }
                    _ => false,
                };
            });
            heavy
        })
}

fn gpu_ready() -> Result<nsh_render::GpuAdapterInfo, Error> {
    let shared = nsh_render::SharedGpuContext::get()
        .map_err(|message| Error::Render(nsh_render::RenderError::gpu_renderer(message)))?;
    shared.ganesh_available().map_err(|message| Error::Render(nsh_render::RenderError::gpu_renderer(message)))?;
    Ok(shared.adapter_info())
}

fn cpu_gpu_adapter_warning(info: &nsh_render::GpuAdapterInfo) -> Option<String> {
    info.is_cpu.then(|| {
        format!(
            "--renderer gpu selected CPU software rasterizer {:?} ({}); rendering may be slower than --renderer cpu",
            info.name, info.backend
        )
    })
}

#[derive(Default)]
struct LanePainters {
    cpu: Option<Painter>,
    gpu: Option<Painter>,
}

impl LanePainters {
    fn get(
        &mut self,
        on_gpu: bool,
        assets: &AssetResolver,
        fonts: &Arc<FontRegistry>,
        gpu: &Arc<nsh_render::Gpu>,
        images: &ImageStore,
        shared_caches: Option<&Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Result<&mut Painter, Error> {
        let slot = if on_gpu { &mut self.gpu } else { &mut self.cpu };
        if slot.is_none() {
            *slot = Some(lane_painter(on_gpu, assets, fonts.clone(), gpu.clone(), images, shared_caches)?);
        }
        Ok(slot.as_mut().expect("a painter"))
    }
}

fn lane_painter(
    on_gpu: bool,
    assets: &AssetResolver,
    fonts: Arc<FontRegistry>,
    gpu: Arc<nsh_render::Gpu>,
    images: &ImageStore,
    shared_caches: Option<&Arc<dyn std::any::Any + Send + Sync>>,
) -> Result<Painter, Error> {
    let mut painter = if on_gpu { Painter::with_gpu()? } else { Painter::new() };
    configure(&mut painter, assets);
    painter.set_font_registry(fonts);
    painter.set_gpu(gpu);
    painter.set_image_store(images.clone());
    painter.set_texture_source(Arc::new(KitTextures));
    painter.set_skia_image_source(Arc::new(CompositeSkiaImages));
    if let Some(caches) = shared_caches {
        painter.attach_shared_caches(caches);
    }
    Ok(painter)
}

struct CompositeSkiaImages;

impl nsh_render::SkiaImageSource for CompositeSkiaImages {
    fn image(
        &self,
        pixels: &Arc<nsh_scene::display::Pixels>,
        ctx: &mut nsh_render::SkiaImageContext<'_>,
    ) -> Option<Result<nsh_render::SkiaImage, String>> {
        nsh_render::SkiaImageSource::image(&nsh_render::lottie::LottieImages, pixels, ctx)
            .or_else(|| nsh_render::SkiaImageSource::image(&crate::sksl::SkslImages, pixels, ctx))
    }
}

struct KitTextures;

impl nsh_render::TextureSource for KitTextures {
    fn texture(
        &self,
        pixels: &Arc<nsh_scene::display::Pixels>,
        shared: &nsh_render::SharedGpuContext,
    ) -> Option<Result<wgpu::Texture, String>> {
        crate::three::ThreeTextures
            .texture(pixels, shared)
            .or_else(|| crate::webgpu_views::WebGpuTextures.texture(pixels, shared))
            .or_else(|| nsh_render::GpuViewTextures.texture(pixels, shared))
    }
}

fn check_format(format: ImageFormat) -> Result<(), Error> {
    match format {
        ImageFormat::Png => Ok(()),
        ImageFormat::Jpeg { quality } if (1..=100).contains(&quality) => Ok(()),
        ImageFormat::WebP { quality } if (1..=100).contains(&quality) => Ok(()),
        ImageFormat::Jpeg { quality } => {
            Err(Error::invalid(format!("JPEG quality must be between 1 and 100, got {quality}")))
        }
        ImageFormat::WebP { quality } => {
            Err(Error::invalid(format!("WebP quality must be between 1 and 100, got {quality}")))
        }
    }
}

struct PartialVideo {
    path: PathBuf,
    cancel: Cancel,
    keep: bool,
}

impl PartialVideo {
    fn keep(&mut self) {
        self.keep = true;
    }
}

impl Drop for PartialVideo {
    fn drop(&mut self) {
        if !self.keep {
            // why: Windows may still hold the file open, so its removal is best effort.
            let _ =
                if self.path.is_dir() { std::fs::remove_dir_all(&self.path) } else { std::fs::remove_file(&self.path) };
        }
        self.cancel.close_partial(&self.path);
    }
}

pub fn partial_path(output: &Path) -> std::io::Result<PathBuf> {
    crate::leftovers::sweep(output);
    let stem = output.file_stem().unwrap_or_default().to_os_string();
    let extension = output.extension().map(OsStr::to_os_string);
    let named = |suffix: &str| {
        let mut name = stem.clone();
        name.push(format!(".partial-{}{suffix}", std::process::id()));
        if let Some(extension) = &extension {
            name.push(".");
            name.push(extension);
        }
        output.with_file_name(name)
    };
    let mut counter = 0;
    loop {
        let suffix = if counter == 0 { String::new() } else { format!("-{counter}") };
        let candidate = named(&suffix);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => counter += 1,
            Err(error) => return Err(error),
        }
    }
}

fn check_output(output: &Path) -> Result<(), Error> {
    if output.is_dir() {
        return Err(Error::invalid(format!("{} is a directory; name the video file", output.display())));
    }
    if let Some(parent) = output.parent().filter(|parent| !parent.as_os_str().is_empty())
        && !parent.is_dir()
    {
        // why: ffmpeg exits with this code when it cannot open the output, so a missing directory gets the same error.
        return Err(Error::Media(nsh_media::MediaError::ffmpeg_failed(
            format!("the output directory {} does not exist", parent.display()),
            String::new(),
        )));
    }
    Ok(())
}

struct SegmentCommits {
    store: SegmentStore,
    keys: Vec<String>,
    lanes: Mutex<Vec<(PathBuf, Option<PartialVideo>)>>,
    reads: [Reads; 2],
    gpu: Arc<AtomicBool>,
}

impl SegmentCommits {
    fn lanes(&self) -> MutexGuard<'_, Vec<(PathBuf, Option<PartialVideo>)>> {
        self.lanes.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn files(&self) -> Vec<PathBuf> {
        self.lanes().iter().map(|(file, _)| file.clone()).collect()
    }

    fn commit(&self, lane: usize) -> Result<(), Error> {
        let encoded = self.lanes()[lane].0.clone();
        let gpu = self.gpu.load(Ordering::Acquire);
        let Some(stored) = self.store.store(&self.keys[lane], &encoded, &self.reads, gpu)? else {
            return Ok(());
        };
        let (_, guard) = std::mem::replace(&mut self.lanes()[lane], (stored, None));
        if let Some(mut guard) = guard {
            guard.keep();
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct SegmentKeyParams<'a> {
    bundle_bytes: &'a [u8],
    props_json: &'a [u8],
    studio_json: &'a [u8],
    composition_id: &'a str,
    width: u32,
    height: u32,
    scale: f32,
    fps: f64,
    codec: Codec,
    crf: Option<u8>,
    bitrate: Option<u64>,
    pixel_format: PixelFormat,
    threads: Option<u32>,
    encoding: &'a Encoding,
    alpha_background: bool,
    motion_blur: Option<MotionBlur>,
    extension: &'a str,
    font_fingerprint: &'a [u8; 32],
}

fn put_bytes(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

fn put_str(hasher: &mut blake3::Hasher, text: &str) {
    put_bytes(hasher, text.as_bytes());
}

fn put_opt_u64(hasher: &mut blake3::Hasher, value: Option<u64>) {
    match value {
        Some(v) => {
            hasher.update(&[1]);
            hasher.update(&v.to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
}

fn deterministic_bundle_bytes(bundle: &Bundle) -> Vec<u8> {
    let code = bundle.code();
    let scratch_path = bundle.scratch_dir().to_string_lossy();
    if code.contains(scratch_path.as_ref()) {
        return code.replace(scratch_path.as_ref(), "<supermotion-scratch>").into_bytes();
    }
    if let Some(name) = bundle.scratch_dir().file_name().and_then(|name| name.to_str())
        && code.contains(name)
    {
        return code.replace(name, "<supermotion-scratch>").into_bytes();
    }
    code.as_bytes().to_vec()
}

fn write_canonical_json(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            let _ = serde_json::to_writer(&mut *out, value);
        }
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out);
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by_key(|(a, _)| *a);
            out.push(b'{');
            for (index, (key, val)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                let _ = serde_json::to_writer(&mut *out, key);
                out.push(b':');
                write_canonical_json(val, out);
            }
            out.push(b'}');
        }
    }
}

fn codec_tag(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264",
        Codec::Hevc => "hevc",
        Codec::HevcAlpha => "hevc-alpha",
        Codec::ProRes422 => "prores-422-hq",
        Codec::ProRes422Standard => "prores-422",
        Codec::ProResLt => "prores-lt",
        Codec::ProResProxy => "prores-proxy",
        Codec::ProRes4444 => "prores-4444",
        Codec::Vp9 => "vp9",
        Codec::Av1 => "av1",
        Codec::WebpAnim => "webp",
        Codec::Apng => "apng",
        Codec::Gif => "gif",
    }
}

fn effective_pixel_format(codec: Codec, alpha_background: bool, requested: Option<PixelFormat>) -> PixelFormat {
    if let Some(format) = requested {
        format
    } else if codec == Codec::Vp9 && alpha_background {
        PixelFormat::Yuva420p
    } else {
        codec.default_pix_fmt()
    }
}

fn is_font_path(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "woff" | "woff2"))
}

fn font_fingerprint(assets: &AssetResolver, fonts: &FontRegistry) -> Result<[u8; 32], Error> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"supermotion-fonts-v1");
    hasher.update(&[u8::from(fonts.system_fonts())]);

    let fonts_dir = assets.root().join("fonts");
    let mut local_paths = Vec::new();
    match std::fs::read_dir(&fonts_dir) {
        Ok(entries) => {
            for entry in entries {
                let path = entry.map_err(|error| Error::io(format!("reading {}", fonts_dir.display()), error))?.path();
                if is_font_path(&path) && path.is_file() {
                    local_paths.push(path);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::io(format!("reading {}", fonts_dir.display()), error)),
    }
    local_paths.sort();
    for path in local_paths {
        if let Some(name) = path.file_name().and_then(OsStr::to_str) {
            put_str(&mut hasher, name);
        }
        let bytes = std::fs::read(&path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
        put_bytes(&mut hasher, &bytes);
    }

    for (key, path) in assets.files().iter() {
        if is_font_path(path) && path.is_file() {
            put_str(&mut hasher, key);
            let bytes = std::fs::read(path).map_err(|error| Error::io(format!("reading {}", path.display()), error))?;
            put_bytes(&mut hasher, &bytes);
        }
    }
    Ok(*hasher.finalize().as_bytes())
}

fn segment_cache_key(params: &SegmentKeyParams<'_>, start_frame: u32, end_frame: u32) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"supermotion-segment-cache-v1");
    put_bytes(&mut hasher, params.bundle_bytes);
    put_bytes(&mut hasher, params.props_json);
    put_bytes(&mut hasher, params.studio_json);
    put_str(&mut hasher, params.composition_id);
    hasher.update(&start_frame.to_le_bytes());
    hasher.update(&end_frame.to_le_bytes());
    hasher.update(&params.width.to_le_bytes());
    hasher.update(&params.height.to_le_bytes());
    hasher.update(&params.scale.to_bits().to_le_bytes());
    hasher.update(&params.fps.to_bits().to_le_bytes());
    put_str(&mut hasher, codec_tag(params.codec));
    put_opt_u64(&mut hasher, params.crf.map(u64::from));
    put_str(&mut hasher, params.pixel_format.as_str());
    put_opt_u64(&mut hasher, params.threads.map(u64::from));
    hasher.update(params.font_fingerprint);
    put_str(&mut hasher, params.extension);
    put_opt_u64(&mut hasher, params.bitrate);
    put_str(&mut hasher, params.encoding.preset.map_or("", Preset::name));
    put_str(&mut hasher, params.encoding.tune.map_or("", Tune::name));
    put_opt_u64(&mut hasher, params.encoding.gop.map(u64::from));
    put_opt_u64(&mut hasher, params.encoding.max_rate);
    hasher.update(&[u8::from(params.encoding.draft), u8::from(params.alpha_background)]);
    match params.motion_blur {
        Some(blur) => {
            hasher.update(&[1]);
            hasher.update(&blur.samples.to_le_bytes());
            hasher.update(&blur.shutter_angle.to_bits().to_le_bytes());
        }
        None => {
            hasher.update(&[0]);
        }
    }
    hasher.finalize().to_hex().to_string()
}

fn drain_ordered_frames(
    jobs: Receiver<FrameJob>,
    first: u32,
    total: u32,
    cancel: &Cancel,
    flatten: bool,
    mut emit: impl FnMut(u32, Frame, bool) -> Result<(), Error>,
) -> Result<bool, Error> {
    let mut pending: BTreeMap<u32, (FrameKind, Option<InFlightGuard>)> = BTreeMap::new();
    let mut next = first;
    let mut last: Option<Frame> = None;
    for job in jobs {
        if cancel.is_cancelled() {
            continue;
        }
        pending.insert(job.index, (job.kind, job._in_flight));
        while let Some((kind, _guard)) = pending.remove(&next) {
            match kind {
                FrameKind::Paint(frame) => {
                    finish_read(&frame)?;
                    let frame = if flatten { flatten_over_black(&frame)? } else { frame };
                    let is_last = next.saturating_sub(first).saturating_add(1) == total;
                    if !is_last {
                        last = Some(frame.clone());
                    }
                    emit(next, frame, false)?;
                }
                FrameKind::Duplicate => {
                    let Some(pixels) = last.as_ref() else {
                        return Err(Error::Media(nsh_media::MediaError::writer(format!(
                            "frame {next} is held but no earlier frame was painted"
                        ))));
                    };
                    emit(next, pixels.clone(), true)?;
                }
            }
            next = next.saturating_add(1);
            if next.saturating_sub(first) == total {
                return Ok(true);
            }
        }
    }
    Ok(next.saturating_sub(first) == total)
}

#[allow(clippy::too_many_arguments)]
fn pump_frames(
    writer: OrderedWriter,
    jobs: Receiver<FrameJob>,
    hashes: bool,
    first: u32,
    total: u32,
    events: Sender<Event>,
    cancel: Cancel,
    failures: &FailureSlot,
    flatten: bool,
    profiler: Arc<Profiler>,
) -> Result<bool, Error> {
    let sender = writer.sender();
    let result = drain_ordered_frames(jobs, first, total, &cancel, flatten, |index, frame, duplicate| {
        write_frame(&sender, hashes, &events, first, index, frame, duplicate, &profiler)
    });
    drop(sender);
    if matches!(result, Ok(false)) && cancel.is_cancelled() {
        // why: ffmpeg exits with an error after a cut stream, which is not a failure once the render was stopped.
        let _ = writer.abort(CANCEL_GRACE);
        return Err(Error::Cancelled);
    }
    if matches!(result, Ok(false)) && failures.failed.load(Ordering::Acquire) {
        let _ = writer.abort(CANCEL_GRACE);
        return Ok(false);
    }
    // why: when ffmpeg dies its stderr names the cause, while the pump only sees a closed writer channel.
    let finish_started = Instant::now();
    let finished = writer.finish().map_err(Error::Media);
    profiler.add_encode(finish_started.elapsed());
    match (result, finished) {
        (Err(error), Err(finish)) if writer_stopped(&error, WRITER_STOPPED) => Err(finish),
        (Err(error), _) => Err(error),
        (Ok(complete), finished) => finished.map(|_| complete),
    }
}

fn pump_null(
    jobs: Receiver<FrameJob>,
    hashes: bool,
    first: u32,
    total: u32,
    events: Sender<Event>,
    cancel: Cancel,
    flatten: bool,
) -> Result<(), Error> {
    let result = drain_ordered_frames(jobs, first, total, &cancel, flatten, |index, frame, duplicate| {
        if hashes {
            let digest = *blake3::hash(frame.data()).as_bytes();
            let _ = events.send(Event::Hash { index, digest });
        }
        let _ = events.send(Event::Wrote { duplicate });
        Ok(())
    });
    if matches!(result, Ok(false)) && cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    result.map(|_| ())
}

fn writer_stopped(error: &Error, message: &str) -> bool {
    matches!(error, Error::Media(media) if media.writer_message() == Some(message))
}

fn write_frame(
    sender: &FrameSender,
    hashes: bool,
    events: &Sender<Event>,
    first: u32,
    index: u32,
    frame: Frame,
    duplicate: bool,
    profiler: &Profiler,
) -> Result<(), Error> {
    let digest = hashes.then(|| *blake3::hash(frame.data()).as_bytes());
    let encode_started = Instant::now();
    let sent = sender.send(u64::from(index - first), frame).map_err(Error::Media);
    profiler.add_encode(encode_started.elapsed());
    sent?;
    if let Some(digest) = digest {
        let _ = events.send(Event::Hash { index, digest });
    }
    let _ = events.send(Event::Wrote { duplicate });
    Ok(())
}

fn should_run_audio_pass(video: bool, muted: bool, null_encoder: bool, bundle: &Bundle) -> bool {
    video && !muted && !null_encoder && bundle_may_emit_audio(bundle)
}

// why: Rolldown tree-shakes unused Audio, Video and Narration components but keeps postClip whenever audio is reachable.
fn bundle_may_emit_audio(bundle: &Bundle) -> bool {
    let code = bundle.code();
    let needle = crate::driver::AUDIO_POST;
    code.match_indices(needle).any(|(start, _)| matches!(code.as_bytes().get(start + needle.len()), Some(b'"' | b'\'')))
}

fn any_user_line(bundle: &Bundle, mut check: impl FnMut(&str) -> bool) -> bool {
    let code = bundle.code();
    bundle.user_region_ranges().iter().any(|range| code[range.clone()].lines().any(&mut check))
}

fn bundle_imports_nsh_list(bundle: &Bundle) -> bool {
    bundle.code().lines().any(|line| {
        line.contains("\"nsh:rt\"")
            && line
                .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'))
                .any(|ident| ident == "list")
    })
}

fn base_ident(name: &str) -> &str {
    if let Some((head, tail)) = name.rsplit_once('$')
        && !head.is_empty()
        && !tail.is_empty()
        && tail.bytes().all(|b| b.is_ascii_digit())
    {
        head
    } else {
        name
    }
}

fn is_forbidden_direct_seek_ident(name: &str) -> bool {
    matches!(
        name,
        "setTimeout"
            | "setInterval"
            | "requestAnimationFrame"
            | "registerFont"
            | "queueMicrotask"
            | "Promise"
            | "delayRender"
            | "kitCall"
            | "useKit"
            | "effect"
            | "onCleanup"
            | "cleanup"
            | "createAnimatedValue"
            | "Scroll"
            | "ShaderTransition"
            | "ScreenTransition"
            | "LayoutAnimation"
            | "transitionSeries"
            | "_$cond"
    )
}

fn is_forbidden_parallel_only_ident(name: &str) -> bool {
    matches!(name, "Loop" | "SeamlessLoop" | "Freeze" | "signal" | "createSignal")
}

fn is_forbidden_direct_seek_prop(name: &str) -> bool {
    matches!(
        name,
        "onScroll"
            | "onFinish"
            | "onFirstFrame"
            | "onReady"
            | "transition"
            | "layoutTransition"
            | "premountFor"
            | "postmountFor"
    )
}

fn is_forbidden_parallel_only_prop(name: &str) -> bool {
    matches!(name, "onLayout" | "playbackRate")
}

// why: these run the callback before returning, so its writes belong to the caller. Receivers are not type-checked.
fn is_sync_array_method(name: &str) -> bool {
    matches!(
        name,
        "forEach"
            | "map"
            | "reduce"
            | "reduceRight"
            | "filter"
            | "some"
            | "every"
            | "find"
            | "findIndex"
            | "findLast"
            | "findLastIndex"
            | "flatMap"
            | "sort"
            | "toSorted"
    )
}

fn is_mutating_method(name: &str) -> bool {
    matches!(
        name,
        "push"
            | "pop"
            | "shift"
            | "unshift"
            | "splice"
            | "sort"
            | "reverse"
            | "fill"
            | "copyWithin"
            | "set"
            | "add"
            | "delete"
            | "clear"
    )
}

fn is_forbidden_direct_seek_member(name: &str) -> bool {
    matches!(
        name,
        "setTimeout"
            | "setInterval"
            | "requestAnimationFrame"
            | "queueMicrotask"
            | "registerFont"
            | "delayRender"
            | "kitCall"
            | "useKit"
            | "createAnimatedValue"
            | "ShaderTransition"
            | "ScreenTransition"
            | "LayoutAnimation"
            | "transitionSeries"
    )
}

#[derive(Default)]
struct AnalysisImports {
    rt_helpers: FxHashMap<String, String>,
    forbidden_direct: FxHashSet<String>,
    forbidden_parallel: FxHashSet<String>,
}

impl AnalysisImports {
    fn from_bundle_code(code: &str) -> Self {
        let mut out = Self::default();
        for line in code.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("//#region ") {
                break;
            }
            let Some(rest) = trimmed.strip_prefix("import ") else {
                continue;
            };
            let Some((clause, from_part)) = rest.split_once(" from ") else {
                continue;
            };
            let source = from_part.trim().trim_end_matches(';').trim().trim_matches(|c| c == '"' || c == '\'');
            if !matches!(source, "nsh:rt" | "nsh" | "supermotion") {
                continue;
            }
            let Some(inner) = clause.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
                continue;
            };
            for spec in inner.split(',') {
                let spec = spec.trim();
                if spec.is_empty() {
                    continue;
                }
                let (imported, local) = match spec.split_once(" as ") {
                    Some((imp, loc)) => (imp.trim(), loc.trim()),
                    None => (spec, spec),
                };
                out.record_import(source, imported, local);
            }
        }
        out
    }

    fn record_import(&mut self, source: &str, imported: &str, local: &str) {
        if source == "nsh:rt" {
            self.rt_helpers.insert(local.to_owned(), imported.to_owned());
            if imported == "cond" {
                self.forbidden_direct.insert(local.to_owned());
            }
            return;
        }
        if is_forbidden_direct_seek_ident(imported) {
            self.forbidden_direct.insert(local.to_owned());
        }
        if is_forbidden_parallel_only_ident(imported) {
            self.forbidden_parallel.insert(local.to_owned());
        }
    }

    fn rt_helper(&self, name: &str) -> Option<&str> {
        if let Some(helper) = self.rt_helpers.get(name) {
            return Some(helper.as_str());
        }
        match base_ident(name) {
            "_$element" | "element" => Some("element"),
            "_$template" | "template" => Some("template"),
            "_$prop" | "prop" => Some("prop"),
            "_$bindProp" | "bindProp" => Some("bindProp"),
            "_$cond" => Some("cond"),
            _ => None,
        }
    }
}

struct FnScope {
    parent: Option<usize>,
    depth: usize,
    inline: bool,
    name: Option<String>,
}

struct RegionAnalysisScan<'b> {
    imports: &'b mut AnalysisImports,
    fn_depth: usize,
    scopes: Vec<Vec<(String, usize)>>,
    inline_callbacks: FxHashSet<u32>,
    bound_names: FxHashMap<u32, String>,
    fns: Vec<FnScope>,
    current_fn: Option<usize>,
    callees: FxHashSet<u32>,
    calls: Vec<(String, Option<usize>)>,
    escaped: FxHashSet<String>,
    pending_writes: Vec<(String, usize, Option<usize>)>,
    in_template_call: usize,
    needs_layout: bool,
    direct_seek_ok: bool,
    refusal: Option<String>,
}

impl RegionAnalysisScan<'_> {
    fn refuse(&mut self, why: String) {
        self.refusal.get_or_insert(why);
    }

    fn declare(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name.to_owned(), self.fn_depth));
        }
    }

    fn is_shadowed(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|scope| scope.iter().any(|(declared, _)| declared == name))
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

    fn hoist_functions(&mut self, stmts: &[oxc::ast::ast::Statement<'_>]) {
        for stmt in stmts {
            if let oxc::ast::ast::Statement::FunctionDeclaration(func) = stmt
                && let Some(id) = &func.id
            {
                self.declare(id.name.as_str());
            }
        }
    }

    fn declared_depth(&self, name: &str) -> Option<usize> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.iter().rev().find(|(declared, _)| declared == name).map(|&(_, depth)| depth))
    }

    fn check_mutation(&mut self, root: &str) {
        if self.declared_depth(root).unwrap_or(0) < self.fn_depth {
            self.refuse(format!("an inner function writes to `{root}`, which is declared outside it"));
        }
    }

    // why: an array that outlives the function changing it is only safe when that function cannot run later than its owner.
    fn check_method_mutation(&mut self, root: &str) {
        let owner = self.declared_depth(root).unwrap_or(0);
        if self.fn_depth > 0 && owner == 0 {
            self.refuse(format!("`{root}` is declared at module level and changed in place inside a function"));
        } else if owner < self.fn_depth {
            self.pending_writes.push((root.to_owned(), owner, self.current_fn));
        }
    }

    fn enter_fn(&mut self, start: u32, name: Option<String>) {
        let inline = self.inline_callbacks.contains(&start);
        self.fn_depth += usize::from(!inline);
        let name = name.or_else(|| self.bound_names.remove(&start));
        self.fns.push(FnScope { parent: self.current_fn, depth: self.fn_depth, inline, name });
        self.current_fn = Some(self.fns.len() - 1);
    }

    fn leave_fn(&mut self) {
        if let Some(scope) = self.current_fn.map(|id| &self.fns[id]) {
            let (parent, inline) = (scope.parent, scope.inline);
            self.current_fn = parent;
            self.fn_depth -= usize::from(!inline);
        }
    }

    // why: confined means every use of the function's name is a call from code that is itself confined to its owner.
    fn settle_method_writes(&mut self) {
        let mut confined: Vec<bool> =
            self.fns.iter().map(|f| f.name.as_ref().is_some_and(|name| !self.escaped.contains(name))).collect();
        let stays = |confined: &[bool], mut at: Option<usize>, owner: usize| {
            while let Some(id) = at {
                let f = &self.fns[id];
                if f.depth <= owner {
                    break;
                }
                if !f.inline && !confined[id] {
                    return false;
                }
                at = f.parent;
            }
            true
        };
        loop {
            let mut changed = false;
            for id in 0..self.fns.len() {
                let f = &self.fns[id];
                let Some(name) = f.name.as_ref().filter(|_| confined[id]) else { continue };
                let owner = f.parent.map_or(0, |parent| self.fns[parent].depth);
                if self.calls.iter().any(|(callee, site)| callee == name && !stays(&confined, *site, owner)) {
                    confined[id] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let unsafe_root = self
            .pending_writes
            .iter()
            .find(|(_, owner, writer)| !stays(&confined, *writer, *owner))
            .map(|(root, ..)| root.clone());
        if let Some(root) = unsafe_root {
            self.refuse(format!("`{root}` is changed in place by a function that can run again later"));
        }
    }

    fn mark_inline_callback(&mut self, arg: Option<&oxc::ast::ast::Argument<'_>>) {
        let start = match arg {
            Some(oxc::ast::ast::Argument::ArrowFunctionExpression(arrow)) => arrow.span.start,
            Some(oxc::ast::ast::Argument::FunctionExpression(func)) => func.span.start,
            _ => return,
        };
        self.inline_callbacks.insert(start);
    }

    fn check_prop_name(&mut self, name: &str) {
        if name == "onLayout" {
            self.needs_layout = true;
            self.refuse("it uses onLayout".into());
        } else if name.starts_with("scrollTo") {
            self.needs_layout = true;
            self.direct_seek_ok = false;
            self.refuse("it uses scrollTo".into());
        } else if is_forbidden_direct_seek_prop(name) {
            self.direct_seek_ok = false;
            self.refuse(format!("it uses the `{name}` prop"));
        } else if is_forbidden_parallel_only_prop(name) {
            self.refuse(format!("it uses the `{name}` prop"));
        }
    }

    fn check_host_tag(&mut self, tag: &str) {
        if tag == "scroll" {
            self.needs_layout = true;
            self.direct_seek_ok = false;
            self.refuse("it uses a scroll view".into());
        } else if matches!(tag, "shadertransition" | "screentransition") {
            self.direct_seek_ok = false;
            self.refuse(format!("it uses <{tag}>"));
        }
    }
}

fn expression_root<'a>(expr: &'a oxc::ast::ast::Expression<'a>) -> Option<&'a str> {
    use oxc::ast::ast::Expression;
    match expr {
        Expression::Identifier(id) => Some(id.name.as_str()),
        Expression::StaticMemberExpression(member) => expression_root(&member.object),
        Expression::ComputedMemberExpression(member) => expression_root(&member.object),
        Expression::PrivateFieldExpression(member) => expression_root(&member.object),
        Expression::ParenthesizedExpression(paren) => expression_root(&paren.expression),
        _ => None,
    }
}

fn simple_target_root<'a>(target: &'a oxc::ast::ast::SimpleAssignmentTarget<'a>) -> Option<&'a str> {
    use oxc::ast::ast::SimpleAssignmentTarget;
    match target {
        SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => Some(id.name.as_str()),
        SimpleAssignmentTarget::StaticMemberExpression(member) => expression_root(&member.object),
        SimpleAssignmentTarget::ComputedMemberExpression(member) => expression_root(&member.object),
        SimpleAssignmentTarget::PrivateFieldExpression(member) => expression_root(&member.object),
        _ => None,
    }
}

impl<'a> oxc::ast_visit::Visit<'a> for RegionAnalysisScan<'_> {
    fn visit_program(&mut self, it: &oxc::ast::ast::Program<'a>) {
        self.hoist_functions(&it.body);
        oxc::ast_visit::walk::walk_program(self, it);
    }

    fn visit_import_declaration(&mut self, it: &oxc::ast::ast::ImportDeclaration<'a>) {
        let source = it.source.value.as_str();
        if let Some(specifiers) = &it.specifiers {
            for spec in specifiers {
                if let oxc::ast::ast::ImportDeclarationSpecifier::ImportSpecifier(named) = spec {
                    self.imports.record_import(source, named.imported.name().as_str(), named.local.name.as_str());
                }
            }
        }
    }

    fn visit_identifier_reference(&mut self, it: &oxc::ast::ast::IdentifierReference<'a>) {
        let raw = it.name.as_str();
        if self.callees.remove(&it.span.start) {
            self.calls.push((raw.to_owned(), self.current_fn));
        } else {
            self.escaped.insert(raw.to_owned());
        }
        if self.is_shadowed(raw) {
            return;
        }
        let base = base_ident(raw);
        if raw == "requestAnimationFrame" || base == "requestAnimationFrame" {
            self.needs_layout = true;
            self.direct_seek_ok = false;
            self.refuse("it uses requestAnimationFrame".into());
            return;
        }
        if raw == "onLayout" || raw.starts_with("scrollTo") {
            self.needs_layout = true;
            if raw.starts_with("scrollTo") {
                self.direct_seek_ok = false;
            }
            self.refuse(format!("it uses `{raw}`"));
            return;
        }
        if self.imports.forbidden_direct.contains(raw) || is_forbidden_direct_seek_ident(base) {
            self.direct_seek_ok = false;
            self.refuse(format!("it uses `{raw}`"));
            if base == "Scroll" {
                self.needs_layout = true;
            }
            return;
        }
        if self.imports.forbidden_parallel.contains(raw) || is_forbidden_parallel_only_ident(base) {
            self.refuse(format!("it uses `{raw}`"));
        }
    }

    fn visit_new_expression(&mut self, it: &oxc::ast::ast::NewExpression<'a>) {
        if let oxc::ast::ast::Expression::Identifier(id) = &it.callee
            && id.name.as_str() == "Date"
            && !self.is_shadowed("Date")
        {
            self.direct_seek_ok = false;
            self.refuse("it reads the wall clock with new Date".into());
        }
        oxc::ast_visit::walk::walk_new_expression(self, it);
    }

    fn visit_await_expression(&mut self, it: &oxc::ast::ast::AwaitExpression<'a>) {
        self.direct_seek_ok = false;
        self.refuse("it has async code (await)".into());
        oxc::ast_visit::walk::walk_await_expression(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &oxc::ast::ast::StaticMemberExpression<'a>) {
        let prop = it.property.name.as_str();
        if let oxc::ast::ast::Expression::Identifier(obj) = &it.object {
            let obj_name = obj.name.as_str();
            if !self.is_shadowed(obj_name)
                && matches!(
                    (obj_name, prop),
                    ("Date", "now") | ("performance", "now") | ("Math", "random") | ("nsh", "time")
                )
            {
                self.direct_seek_ok = false;
                self.refuse(format!("it uses `{obj_name}.{prop}`"));
            }
        }
        if prop == "onLayout" {
            self.needs_layout = true;
            self.refuse("it uses onLayout".into());
        } else if prop == "requestAnimationFrame" || prop.starts_with("scrollTo") {
            self.needs_layout = true;
            self.direct_seek_ok = false;
            self.refuse(format!("it uses `.{prop}`"));
        } else if is_forbidden_direct_seek_member(prop) {
            self.direct_seek_ok = false;
            self.refuse(format!("it uses `.{prop}`"));
        } else if matches!(prop, "Loop" | "SeamlessLoop" | "Freeze") {
            self.refuse(format!("it uses `.{prop}`"));
        }
        oxc::ast_visit::walk::walk_static_member_expression(self, it);
    }

    fn visit_computed_member_expression(&mut self, it: &oxc::ast::ast::ComputedMemberExpression<'a>) {
        if let oxc::ast::ast::Expression::StringLiteral(lit) = &it.expression {
            let value = lit.value.as_str();
            if value == "onLayout" {
                self.needs_layout = true;
                self.refuse("it uses onLayout".into());
            } else if value.starts_with("scrollTo") {
                self.needs_layout = true;
                self.direct_seek_ok = false;
                self.refuse("it uses scrollTo".into());
            }
        }
        oxc::ast_visit::walk::walk_computed_member_expression(self, it);
    }

    fn visit_property_key(&mut self, it: &oxc::ast::ast::PropertyKey<'a>) {
        match it {
            oxc::ast::ast::PropertyKey::StaticIdentifier(id) => self.check_prop_name(id.name.as_str()),
            oxc::ast::ast::PropertyKey::StringLiteral(lit) => self.check_prop_name(lit.value.as_str()),
            _ => {}
        }
        oxc::ast_visit::walk::walk_property_key(self, it);
    }

    fn visit_array_expression(&mut self, it: &oxc::ast::ast::ArrayExpression<'a>) {
        if self.in_template_call > 0
            && let Some(oxc::ast::ast::ArrayExpressionElement::StringLiteral(lit)) = it.elements.first()
        {
            self.check_host_tag(lit.value.as_str());
        }
        oxc::ast_visit::walk::walk_array_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &oxc::ast::ast::CallExpression<'a>) {
        if let oxc::ast::ast::Expression::StaticMemberExpression(member) = &it.callee {
            let method = member.property.name.as_str();
            if is_mutating_method(method)
                && let Some(root) = expression_root(&member.object)
            {
                self.check_method_mutation(root);
            }
            if is_sync_array_method(method) {
                self.mark_inline_callback(it.arguments.first());
            } else if method == "from"
                && let oxc::ast::ast::Expression::Identifier(object) = &member.object
                && object.name.as_str() == "Array"
                && !self.is_shadowed("Array")
            {
                self.mark_inline_callback(it.arguments.get(1));
            }
        }
        let mut entered_template = false;
        if let oxc::ast::ast::Expression::Identifier(callee) = &it.callee {
            self.callees.insert(callee.span.start);
            let callee_name = callee.name.as_str();
            if !self.is_shadowed(callee_name) {
                match self.imports.rt_helper(callee_name) {
                    Some("element") => {
                        if let Some(oxc::ast::ast::Argument::StringLiteral(lit)) = it.arguments.first() {
                            self.check_host_tag(lit.value.as_str());
                        }
                    }
                    Some("template") => {
                        self.in_template_call += 1;
                        entered_template = true;
                    }
                    Some("prop" | "bindProp") => {
                        if let Some(oxc::ast::ast::Argument::StringLiteral(lit)) = it.arguments.get(1) {
                            self.check_prop_name(lit.value.as_str());
                        }
                    }
                    Some("cond") => {
                        self.direct_seek_ok = false;
                        self.refuse("it has a conditional branch that keeps state (nsh cond)".into());
                    }
                    _ if base_ident(callee_name) == "hostComponent" => {
                        if let Some(oxc::ast::ast::Argument::StringLiteral(lit)) = it.arguments.get(1) {
                            self.check_host_tag(lit.value.as_str());
                        }
                    }
                    _ => {}
                }
            }
        }
        for arg in &it.arguments {
            if let oxc::ast::ast::Argument::StringLiteral(lit) = arg {
                let value = lit.value.as_str();
                if value == "onLayout" {
                    self.needs_layout = true;
                    self.refuse("it uses onLayout".into());
                } else if value.starts_with("scrollTo") {
                    self.needs_layout = true;
                    self.direct_seek_ok = false;
                    self.refuse("it uses scrollTo".into());
                }
            }
        }
        oxc::ast_visit::walk::walk_call_expression(self, it);
        if entered_template {
            self.in_template_call -= 1;
        }
    }

    fn visit_variable_declaration(&mut self, it: &oxc::ast::ast::VariableDeclaration<'a>) {
        for declarator in &it.declarations {
            for ident in declarator.id.get_binding_identifiers() {
                self.declare(ident.name.as_str());
            }
            if let oxc::ast::ast::BindingPattern::BindingIdentifier(id) = &declarator.id {
                let start = match &declarator.init {
                    Some(oxc::ast::ast::Expression::ArrowFunctionExpression(arrow)) => Some(arrow.span.start),
                    Some(oxc::ast::ast::Expression::FunctionExpression(func)) if !func.generator => {
                        Some(func.span.start)
                    }
                    _ => None,
                };
                if let Some(start) = start {
                    self.bound_names.insert(start, id.name.to_string());
                }
            }
        }
        oxc::ast_visit::walk::walk_variable_declaration(self, it);
    }

    fn visit_class(&mut self, it: &oxc::ast::ast::Class<'a>) {
        if let Some(id) = &it.id {
            self.declare(id.name.as_str());
        }
        oxc::ast_visit::walk::walk_class(self, it);
    }

    fn visit_function(&mut self, it: &oxc::ast::ast::Function<'a>, flags: oxc::syntax::scope::ScopeFlags) {
        if it.r#async {
            self.direct_seek_ok = false;
            self.refuse("it has an async function".into());
        }
        if let Some(id) = &it.id {
            self.declare(id.name.as_str());
        }
        let name =
            (it.is_declaration() && !it.generator).then(|| it.id.as_ref().map(|id| id.name.to_string())).flatten();
        self.enter_fn(it.span.start, name);
        self.scopes.push(Vec::new());
        self.declare_params(&it.params);
        if let Some(body) = &it.body {
            self.hoist_functions(&body.statements);
        }
        oxc::ast_visit::walk::walk_function(self, it, flags);
        self.scopes.pop();
        self.leave_fn();
    }

    fn visit_arrow_function_expression(&mut self, it: &oxc::ast::ast::ArrowFunctionExpression<'a>) {
        if it.r#async {
            self.direct_seek_ok = false;
            self.refuse("it has an async function".into());
        }
        self.enter_fn(it.span.start, None);
        self.scopes.push(Vec::new());
        self.declare_params(&it.params);
        if let oxc::ast::ast::ArrowFunctionBody::FunctionBody(body) = &it.body {
            self.hoist_functions(&body.statements);
        }
        oxc::ast_visit::walk::walk_arrow_function_expression(self, it);
        self.scopes.pop();
        self.leave_fn();
    }

    fn visit_block_statement(&mut self, it: &oxc::ast::ast::BlockStatement<'a>) {
        self.scopes.push(Vec::new());
        self.hoist_functions(&it.body);
        oxc::ast_visit::walk::walk_block_statement(self, it);
        self.scopes.pop();
    }

    fn visit_for_statement(&mut self, it: &oxc::ast::ast::ForStatement<'a>) {
        self.scopes.push(Vec::new());
        oxc::ast_visit::walk::walk_for_statement(self, it);
        self.scopes.pop();
    }

    fn visit_for_in_statement(&mut self, it: &oxc::ast::ast::ForInStatement<'a>) {
        self.scopes.push(Vec::new());
        oxc::ast_visit::walk::walk_for_in_statement(self, it);
        self.scopes.pop();
    }

    fn visit_for_of_statement(&mut self, it: &oxc::ast::ast::ForOfStatement<'a>) {
        if it.r#await {
            self.direct_seek_ok = false;
            self.refuse("it has a for await loop".into());
        }
        self.scopes.push(Vec::new());
        oxc::ast_visit::walk::walk_for_of_statement(self, it);
        self.scopes.pop();
    }

    fn visit_catch_clause(&mut self, it: &oxc::ast::ast::CatchClause<'a>) {
        self.scopes.push(Vec::new());
        if let Some(param) = &it.param {
            for ident in param.pattern.get_binding_identifiers() {
                self.declare(ident.name.as_str());
            }
        }
        oxc::ast_visit::walk::walk_catch_clause(self, it);
        self.scopes.pop();
    }

    // why: assignments, updates, loop heads and destructuring patterns all reach their targets through these two.
    fn visit_simple_assignment_target(&mut self, it: &oxc::ast::ast::SimpleAssignmentTarget<'a>) {
        if let Some(root) = simple_target_root(it) {
            self.check_mutation(root);
        }
        oxc::ast_visit::walk::walk_simple_assignment_target(self, it);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        it: &oxc::ast::ast::AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.check_mutation(it.binding.name.as_str());
        oxc::ast_visit::walk::walk_assignment_target_property_identifier(self, it);
    }
}

fn bundle_wide_refusal(bundle: &Bundle, imports_list: bool) -> Option<String> {
    let code = bundle.code();
    let why = if bundle.extensions.ui_sets().len() > 2 {
        "it uses extra native UI sets"
    } else if code.contains("gpuView") || code.contains("GpuView") || crate::webgpu_views::uses_webgpu(code) {
        "it draws with a GPU view or WebGPU"
    } else if code.contains("font-register") {
        "it registers fonts while running"
    } else if code.contains("transitionSeries") {
        "it uses transitionSeries"
    } else if imports_list {
        "it imports a list view from nsh"
    } else if code.contains("function Loop(") {
        "it uses <Loop>"
    } else if code.contains("function SeamlessLoop(") {
        "it uses <SeamlessLoop>"
    } else if code.contains("function Freeze(") {
        "it uses <Freeze>"
    } else {
        return None;
    };
    Some(why.into())
}

fn ensure_bundle_region_analysis(bundle: &Bundle) {
    if bundle.analysis.can_direct_seek.get().is_some()
        && bundle.analysis.parallel_refusal.get().is_some()
        && bundle.analysis.needs_layout_for_audio.get().is_some()
    {
        return;
    }
    let code = bundle.code();
    let imports_list = bundle_imports_nsh_list(bundle);
    let mut needs_layout = imports_list;
    let mut direct_seek_ok = bundle.extensions.ui_sets().len() <= 2
        && !code.contains("gpuView")
        && !code.contains("font-register")
        && !code.contains("transitionSeries")
        && !imports_list;
    let mut refusal = bundle_wide_refusal(bundle, imports_list);

    let mut imports = AnalysisImports::from_bundle_code(code);
    for range in bundle.user_region_ranges() {
        let region = &code[range.clone()];
        let allocator = oxc::allocator::Allocator::default();
        let parsed = oxc::parser::Parser::new(&allocator, region, oxc::span::SourceType::mjs()).parse();
        if !parsed.diagnostics.is_empty() {
            needs_layout = true;
            direct_seek_ok = false;
            refusal.get_or_insert_with(|| "its code could not be analysed".into());
            break;
        }
        let mut scan = RegionAnalysisScan {
            imports: &mut imports,
            fn_depth: 0,
            scopes: vec![Vec::new()],
            inline_callbacks: FxHashSet::default(),
            bound_names: FxHashMap::default(),
            fns: Vec::new(),
            current_fn: None,
            callees: FxHashSet::default(),
            calls: Vec::new(),
            escaped: FxHashSet::default(),
            pending_writes: Vec::new(),
            in_template_call: 0,
            needs_layout,
            direct_seek_ok,
            refusal,
        };
        oxc::ast_visit::Visit::visit_program(&mut scan, &parsed.program);
        scan.settle_method_writes();
        needs_layout = scan.needs_layout;
        direct_seek_ok = scan.direct_seek_ok;
        refusal = scan.refusal;
    }
    let _ = bundle.analysis.needs_layout_for_audio.set(needs_layout);
    let _ = bundle.analysis.can_direct_seek.set(direct_seek_ok);
    if !direct_seek_ok {
        refusal.get_or_insert_with(|| "its frames cannot be reached without playing the ones before".into());
    }
    let _ = bundle.analysis.parallel_refusal.set(refusal);
}

fn bundle_needs_layout_for_audio(bundle: &Bundle) -> bool {
    ensure_bundle_region_analysis(bundle);
    *bundle.analysis.needs_layout_for_audio.get().expect("bundle analysis initialized")
}

fn next_overlapping_sequence_start(tracks: &[crate::driver::TrackMeta], after: u32, target: u32) -> Option<u32> {
    tracks
        .iter()
        .filter(|track| track.kind == "sequence")
        .filter_map(|track| {
            let from = track.from.ceil();
            let end = track.end.unwrap_or(f64::INFINITY);
            if !from.is_finite() || from < 0.0 || from >= f64::from(target) || f64::from(target) >= end {
                return None;
            }
            let frame = from as u32;
            (frame > after && frame < target).then_some(frame)
        })
        .min()
}

fn bundle_can_direct_seek(bundle: &Bundle) -> bool {
    ensure_bundle_region_analysis(bundle);
    *bundle.analysis.can_direct_seek.get().expect("bundle analysis initialized")
}

const MULTI_DRIVER_CAP: usize = 8;
const MULTI_DRIVER_MIN_STEPS: u32 = 48;

fn parallel_driver_count(
    bundle: &Bundle,
    total_frames: u32,
    samples: u32,
    cores: usize,
    _has_studio: bool,
    _has_bakes: bool,
) -> usize {
    if serial_step_reason(bundle).is_some() {
        return 1;
    }
    let total_steps = total_frames.saturating_mul(samples);
    if total_steps < MULTI_DRIVER_MIN_STEPS {
        return 1;
    }
    ((total_steps / 24) as usize)
        .min((cores / 2).max(1))
        .min((total_frames / 2).max(1) as usize)
        .clamp(1, MULTI_DRIVER_CAP)
}

fn serial_step_reason(bundle: &Bundle) -> Option<&str> {
    if !bundle.studio && bundle.code().contains("registerSequence") {
        Some("it uses <Sequence>")
    } else if let Some(why) = bundle_parallel_refusal(bundle) {
        Some(why)
    } else {
        bundle.code().contains(crate::video::CARRIER).then_some("it uses <Video>")
    }
}

// why: a short render would have used one worker anyway, so only a lost speed-up is reported.
fn serial_step_warning(bundle: &Bundle, total_frames: u32, samples: u32, cores: usize) -> Option<String> {
    let long_enough = total_frames.saturating_mul(samples) >= MULTI_DRIVER_MIN_STEPS && cores >= 4;
    let why = serial_step_reason(bundle).filter(|_| long_enough)?;
    Some(format!("the scene's script ran on one worker: {why}"))
}

pub(crate) fn bundle_can_parallel_step(bundle: &Bundle) -> bool {
    bundle_parallel_refusal(bundle).is_none()
}

fn bundle_parallel_refusal(bundle: &Bundle) -> Option<&str> {
    ensure_bundle_region_analysis(bundle);
    bundle.analysis.parallel_refusal.get().expect("bundle analysis initialized").as_deref()
}

#[derive(Clone)]
struct ParallelDriverSetup {
    bundle: Arc<Bundle>,
    scale: f32,
    props: Option<Value>,
    composition: Option<String>,
    motion_blur: Option<MotionBlur>,
    system_fonts: bool,
    decoders: DecoderKill,
    gpu: Option<Arc<nsh_render::Gpu>>,
    gpu_active: bool,
    delay_timeout: Duration,
    images: ImageStore,
    answers: KitAnswers,
    shared_bakes: Option<crate::driver::SharedBakes>,
    shared_fonts: Arc<FontRegistry>,
    shared_three_assets: Option<Arc<crate::three::SceneAssets>>,
    frames: Option<FrameSpan>,
    cancel: Cancel,
    strict_gpu: bool,
}

struct StepWindowState {
    next_chunk: u32,
    oldest_unemitted: u32,
    ready: BTreeMap<u32, Option<Stepped>>,
    error: Option<Error>,
    abort: bool,
}

struct StepWindow {
    state: Mutex<StepWindowState>,
    cv: Condvar,
    aborted: AtomicBool,
}

impl StepWindow {
    fn new(start: u32, oldest_unemitted: u32) -> Self {
        Self {
            state: Mutex::new(StepWindowState {
                next_chunk: start,
                oldest_unemitted,
                ready: BTreeMap::new(),
                error: None,
                abort: false,
            }),
            cv: Condvar::new(),
            aborted: AtomicBool::new(false),
        }
    }

    fn try_claim_chunk(
        &self,
        end: u32,
        chunk_size: u32,
        max_step_ahead: u32,
        aborted: &dyn Fn() -> bool,
    ) -> Option<(u32, u32)> {
        if self.aborted.load(Ordering::Acquire) {
            return None;
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.abort || aborted() {
            state.abort = true;
            self.aborted.store(true, Ordering::Release);
            self.cv.notify_all();
            return None;
        }
        if state.next_chunk > end || state.ready.contains_key(&state.oldest_unemitted) {
            return None;
        }
        if state.next_chunk == state.oldest_unemitted
            || state.next_chunk < state.oldest_unemitted.saturating_add(max_step_ahead)
        {
            let chunk_start = state.next_chunk;
            let chunk_end = chunk_start.saturating_add(chunk_size.saturating_sub(1)).min(end);
            state.next_chunk = chunk_end.saturating_add(1);
            return Some((chunk_start, chunk_end));
        }
        None
    }

    fn claim_chunk(
        &self,
        end: u32,
        chunk_size: u32,
        max_step_ahead: u32,
        aborted: &dyn Fn() -> bool,
    ) -> Option<(u32, u32)> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if state.abort || aborted() {
                state.abort = true;
                self.aborted.store(true, Ordering::Release);
                self.cv.notify_all();
                return None;
            }
            if state.next_chunk > end {
                return None;
            }
            if state.next_chunk == state.oldest_unemitted
                || state.next_chunk < state.oldest_unemitted.saturating_add(max_step_ahead)
            {
                let chunk_start = state.next_chunk;
                let chunk_end = chunk_start.saturating_add(chunk_size.saturating_sub(1)).min(end);
                state.next_chunk = chunk_end.saturating_add(1);
                return Some((chunk_start, chunk_end));
            }
            let (guard, _) = self.cv.wait_timeout(state, CANCEL_POLL).unwrap_or_else(PoisonError::into_inner);
            state = guard;
        }
    }

    fn publish(&self, frame: u32, stepped: Option<Stepped>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.ready.insert(frame, stepped);
        self.cv.notify_all();
    }

    #[cfg(test)]
    fn try_take(&self, frame: u32) -> Option<Option<Stepped>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).ready.remove(&frame)
    }

    fn take_ready_batch(&self, start: u32, end: u32, out: &mut Vec<(u32, Option<Stepped>)>) {
        out.clear();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut frame = start;
        while frame <= end {
            let Some(stepped) = state.ready.remove(&frame) else { break };
            out.push((frame, stepped));
            frame = frame.saturating_add(1);
        }
        if !out.is_empty() {
            state.oldest_unemitted = frame;
            self.cv.notify_all();
        }
    }

    fn set_oldest(&self, frame: u32) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.oldest_unemitted = frame;
        self.cv.notify_all();
    }

    fn fail(&self, error: Error) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.error.is_none() {
            state.error = Some(error);
        }
        state.abort = true;
        self.aborted.store(true, Ordering::Release);
        self.cv.notify_all();
    }

    fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
    }

    fn take_error(&self) -> Option<Error> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).error.take()
    }

    fn wait_for_ready(&self, frame: u32, aborted: &dyn Fn() -> bool) -> Option<Option<Stepped>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(stepped) = state.ready.remove(&frame) {
                state.oldest_unemitted = frame.saturating_add(1);
                self.cv.notify_all();
                return Some(stepped);
            }
            if state.abort || aborted() {
                state.abort = true;
                self.aborted.store(true, Ordering::Release);
                self.cv.notify_all();
                return None;
            }
            let (guard, _) = self.cv.wait_timeout(state, CANCEL_POLL).unwrap_or_else(PoisonError::into_inner);
            state = guard;
        }
    }
}

fn parallel_step_chunk(total: u32, driver_count: usize, base_chunk: u32) -> u32 {
    let drivers = driver_count.max(1) as u32;
    let max_chunk = base_chunk.max(1).saturating_mul(4).clamp(16, 32);
    (total / drivers.saturating_mul(3)).clamp(1, max_chunk)
}

#[allow(clippy::too_many_arguments)]
fn run_parallel_stepping(
    driver_count: usize,
    primary: &mut Stepper,
    extra: ParallelDriverSetup,
    start: u32,
    end: u32,
    chunk_size: u32,
    should_paint: &(dyn Fn(u32) -> bool + Sync),
    aborted: &(dyn Fn() -> bool + Sync),
    profiler: &Profiler,
    emit: &mut dyn FnMut(u32, Option<Stepped>) -> Result<(), Error>,
) -> Result<(), Error> {
    if start > end {
        return Ok(());
    }
    let total = end - start + 1;
    let effective_drivers = driver_count.min(total as usize).max(1);
    if effective_drivers == 1 {
        let primary_cursor = primary.start_frame();
        primary.seek_for_parallel(primary_cursor, start)?;
        for frame in start..=end {
            if aborted() {
                return Err(if extra.cancel.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::engine(PAINTERS_STOPPED)
                });
            }
            let step_started = Instant::now();
            let stepped = primary.step(frame, should_paint(frame))?;
            profiler.add_step(step_started.elapsed());
            emit(frame, stepped)?;
        }
        return Ok(());
    }
    let step_chunk = parallel_step_chunk(total, effective_drivers, chunk_size);
    let primary_first_end = start.saturating_add(step_chunk - 1).min(end);
    let worker_start = primary_first_end.saturating_add(1);
    let max_step_ahead = (effective_drivers as u32).saturating_mul(step_chunk).saturating_mul(2).max(32);
    let window = StepWindow::new(worker_start, start);
    let mut primary_cursor = primary.start_frame();
    let mut next_emit = start;

    let mut ready_batch: Vec<(u32, Option<Stepped>)> = Vec::new();
    let mut drain_ready = |next_emit: &mut u32, emit: &mut dyn FnMut(u32, Option<Stepped>) -> Result<(), Error>| {
        loop {
            if *next_emit > end {
                return true;
            }
            window.take_ready_batch(*next_emit, end, &mut ready_batch);
            if ready_batch.is_empty() {
                return true;
            }
            for (frame, stepped) in ready_batch.drain(..) {
                if let Err(error) = emit(frame, stepped) {
                    window.fail(error);
                    return false;
                }
                *next_emit = frame.saturating_add(1);
            }
        }
    };

    thread::scope(|scope| {
        for index in 1..effective_drivers {
            let extra = extra.clone();
            let window = &window;
            let spawn = thread::Builder::new()
                .name(format!("supermotion-driver-{index}"))
                .stack_size(ENGINE_STACK_BYTES)
                .spawn_scoped(scope, move || {
                    let cancel = extra.cancel.clone();
                    let mut stepper = match Stepper::start_with_runtime(
                        &extra.bundle,
                        StepSetup {
                            scale: extra.scale,
                            props: extra.props.as_ref(),
                            composition: extra.composition.as_deref(),
                            motion_blur: extra.motion_blur,
                            system_fonts: extra.system_fonts,
                            decoders: extra.decoders.clone(),
                            gpu: extra.gpu.clone(),
                            gpu_views: true,
                            warnings: false,
                            delay_timeout: extra.delay_timeout,
                            images: extra.images.clone(),
                        },
                        StepRuntime {
                            answers: extra.answers.clone(),
                            shared_fonts: Some(extra.shared_fonts.clone()),
                            audio_pass: false,
                            frames: extra.frames,
                            gpu_active: extra.gpu_active,
                            shared_bakes: extra.shared_bakes.clone(),
                            shared_three_assets: extra.shared_three_assets.clone(),
                        },
                        move || cancel.is_cancelled(),
                    ) {
                        Ok(mut stepper) => {
                            stepper.set_strict_gpu(extra.strict_gpu);
                            stepper
                        }
                        Err(error) => {
                            window.fail(error);
                            return;
                        }
                    };
                    let mut cursor = stepper.start_frame();
                    while let Some((chunk_start, chunk_end)) =
                        window.claim_chunk(end, step_chunk, max_step_ahead, aborted)
                    {
                        if let Err(error) = stepper.seek_for_parallel(cursor, chunk_start) {
                            window.fail(error);
                            return;
                        }
                        for frame in chunk_start..=chunk_end {
                            if window.is_aborted() || aborted() {
                                return;
                            }
                            let step_started = Instant::now();
                            let stepped = match stepper.step(frame, should_paint(frame)) {
                                Ok(stepped) => stepped,
                                Err(error) => {
                                    window.fail(error);
                                    return;
                                }
                            };
                            profiler.add_step(step_started.elapsed());
                            window.publish(frame, stepped);
                        }
                        cursor = chunk_end;
                    }
                });
            if let Err(error) = spawn {
                window.fail(Error::io("spawning parallel stepper thread", error));
                break;
            }
        }

        if let Err(error) = primary.seek_for_parallel(primary_cursor, start) {
            window.fail(error);
        } else {
            for frame in start..=primary_first_end {
                if window.is_aborted() || aborted() {
                    if !window.is_aborted() {
                        window.fail(if extra.cancel.is_cancelled() {
                            Error::Cancelled
                        } else {
                            Error::engine(PAINTERS_STOPPED)
                        });
                    }
                    break;
                }
                let step_started = Instant::now();
                let stepped = match primary.step(frame, should_paint(frame)) {
                    Ok(stepped) => stepped,
                    Err(error) => {
                        window.fail(error);
                        break;
                    }
                };
                profiler.add_step(step_started.elapsed());
                if let Err(error) = emit(frame, stepped) {
                    window.fail(error);
                    break;
                }
                next_emit = next_emit.saturating_add(1);
                window.set_oldest(next_emit);
            }
            primary_cursor = primary_first_end;
        }

        while next_emit <= end && !window.is_aborted() {
            if !drain_ready(&mut next_emit, emit) || next_emit > end || window.is_aborted() {
                break;
            }
            if aborted() {
                window.fail(if extra.cancel.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::engine(PAINTERS_STOPPED)
                });
                break;
            }
            if let Some((chunk_start, chunk_end)) = window.try_claim_chunk(end, step_chunk, max_step_ahead, aborted) {
                if let Err(error) = primary.seek_for_parallel(primary_cursor, chunk_start) {
                    window.fail(error);
                    break;
                }
                for frame in chunk_start..=chunk_end {
                    if window.is_aborted() || aborted() {
                        if !window.is_aborted() {
                            window.fail(if extra.cancel.is_cancelled() {
                                Error::Cancelled
                            } else {
                                Error::engine(PAINTERS_STOPPED)
                            });
                        }
                        break;
                    }
                    let step_started = Instant::now();
                    let stepped = match primary.step(frame, should_paint(frame)) {
                        Ok(stepped) => stepped,
                        Err(error) => {
                            window.fail(error);
                            break;
                        }
                    };
                    profiler.add_step(step_started.elapsed());
                    if frame == next_emit {
                        if let Err(error) = emit(frame, stepped) {
                            window.fail(error);
                            break;
                        }
                        next_emit = next_emit.saturating_add(1);
                        window.set_oldest(next_emit);
                        if !drain_ready(&mut next_emit, emit) {
                            break;
                        }
                    } else {
                        window.publish(frame, stepped);
                        if !drain_ready(&mut next_emit, emit) {
                            break;
                        }
                    }
                }
                primary_cursor = chunk_end;
                continue;
            }
            if window.is_aborted() || aborted() {
                if !window.is_aborted() {
                    window.fail(if extra.cancel.is_cancelled() {
                        Error::Cancelled
                    } else {
                        Error::engine(PAINTERS_STOPPED)
                    });
                }
                break;
            }
            let Some(stepped) = window.wait_for_ready(next_emit, aborted) else { break };
            if let Err(error) = emit(next_emit, stepped) {
                window.fail(error);
                break;
            }
            next_emit = next_emit.saturating_add(1);
        }
    });

    if let Some(error) = window.take_error() {
        return Err(if extra.cancel.is_cancelled() { Error::Cancelled } else { error });
    }
    if next_emit <= end {
        return Err(if extra.cancel.is_cancelled() { Error::Cancelled } else { Error::engine(PAINTERS_STOPPED) });
    }
    Ok(())
}

struct AudioPass<'a> {
    answers: KitAnswers,
    props: Option<&'a Value>,
    composition: Option<&'a str>,
    system_fonts: bool,
    scale: f32,
    delay_timeout: Duration,
}

struct OwnedAudioPass {
    answers: KitAnswers,
    fonts: SharedFonts,
    props: Option<Value>,
    composition: Option<String>,
    scale: f32,
    delay_timeout: Duration,
}

type AudioPassOutput = Result<(Vec<crate::MixClip>, CompositionMeta), Error>;

struct PendingAudio {
    handle: Option<thread::JoinHandle<AudioPassOutput>>,
    abort: Arc<AtomicBool>,
}

impl PendingAudio {
    fn finish(mut self) -> AudioPassOutput {
        match self.handle.take().expect("audio thread").join() {
            Ok(result) => result,
            Err(_) => Err(Error::engine("the audio pre-pass thread panicked")),
        }
    }
}

impl Drop for PendingAudio {
    fn drop(&mut self) {
        self.abort.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct PendingSegmentAudio {
    handle: Option<thread::JoinHandle<Result<Option<PathBuf>, Error>>>,
    abort: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    pass_abort: Option<Arc<AtomicBool>>,
}

impl PendingSegmentAudio {
    fn abort(&self) {
        self.abort.store(true, Ordering::Release);
        if let Some(pass) = &self.pass_abort {
            pass.store(true, Ordering::Release);
        }
    }

    fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    fn finish(mut self) -> Result<Option<PathBuf>, Error> {
        match self.handle.take().expect("segment audio thread").join() {
            Ok(result) => result,
            Err(_) => Err(Error::engine("the segment audio thread panicked")),
        }
    }
}

impl Drop for PendingSegmentAudio {
    fn drop(&mut self) {
        self.abort();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn spawn_segment_audio_from_deferred(
    deferred: Box<DeferredAudio>,
    mix_duration_s: f64,
    output: PathBuf,
    container: Container,
    bitrate: Option<u64>,
    cancel: Cancel,
) -> Result<PendingSegmentAudio, Error> {
    let abort = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let thread_abort = abort.clone();
    let thread_failed = failed.clone();
    let pass_abort = Some(deferred.pending.abort.clone());
    let handle = thread::Builder::new()
        .name("supermotion-seg-audio".into())
        .spawn(move || {
            let result = (|| -> Result<Option<PathBuf>, Error> {
                let (mut clips, audio_meta) = deferred.pending.finish()?;
                clips.extend(deferred.studio_audio);
                if audio_meta != deferred.expected_meta {
                    return Err(Error::Metadata(format!(
                        "composition `{}` resolved differently in the audio pre-pass and the frames",
                        audio_meta.id
                    )));
                }
                let mut videos = VideoFrames::new(deferred.assets.clone(), deferred.decoders);
                let (start_s, duration_s) = (deferred.range_start_s, deferred.range_duration_s);
                let (inputs, loudness) =
                    span_audio(&clips, &deferred.assets, &mut videos, &audio_meta, start_s, duration_s)?;
                if inputs.is_empty() {
                    return Ok(None);
                }
                encode_segment_audio(&output, container, &inputs, mix_duration_s, bitrate, loudness.as_ref(), || {
                    cancel.is_cancelled() || thread_abort.load(Ordering::Acquire)
                })
                .map_err(Error::Media)?;
                Ok(Some(output))
            })();
            if result.is_err() {
                thread_failed.store(true, Ordering::Release);
            }
            result
        })
        .map_err(|error| Error::io("spawning the segment audio thread", error))?;
    Ok(PendingSegmentAudio { handle: Some(handle), abort, failed, pass_abort })
}

fn spawn_segment_audio(
    inputs: Vec<AudioInput>,
    output: PathBuf,
    container: Container,
    duration_s: f64,
    bitrate: Option<u64>,
    loudness: Option<Loudness>,
    cancel: Cancel,
) -> Result<PendingSegmentAudio, Error> {
    let abort = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(AtomicBool::new(false));
    let thread_abort = abort.clone();
    let thread_failed = failed.clone();
    let handle = thread::Builder::new()
        .name("supermotion-seg-audio".into())
        .spawn(move || {
            let result =
                encode_segment_audio(&output, container, &inputs, duration_s, bitrate, loudness.as_ref(), || {
                    cancel.is_cancelled() || thread_abort.load(Ordering::Acquire)
                })
                .map_err(Error::Media)
                .map(|()| Some(output));
            if result.is_err() {
                thread_failed.store(true, Ordering::Release);
            }
            result
        })
        .map_err(|error| Error::io("spawning the segment audio thread", error))?;
    Ok(PendingSegmentAudio { handle: Some(handle), abort, failed, pass_abort: None })
}

fn spawn_audio_pass(
    bundle: Arc<Bundle>,
    pass: OwnedAudioPass,
    cancel: Cancel,
    profiler: Arc<Profiler>,
) -> Result<PendingAudio, Error> {
    let abort = Arc::new(AtomicBool::new(false));
    let thread_abort = abort.clone();
    let handle = thread::Builder::new()
        .name("supermotion-audio".into())
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || {
            let started = Instant::now();
            let check_cancel = cancel.clone();
            let check_abort = thread_abort.clone();
            let outcome = step_audio_pass_inner(
                &bundle,
                AudioPass {
                    answers: pass.answers,
                    props: pass.props.as_ref(),
                    composition: pass.composition.as_deref(),
                    system_fonts: pass.fonts.system_fonts(),
                    scale: pass.scale,
                    delay_timeout: pass.delay_timeout,
                },
                Some(pass.fonts),
                move || check_cancel.is_cancelled() || check_abort.load(Ordering::Acquire),
            );
            profiler.add_audio_prepass(started.elapsed());
            outcome.map(|audio| {
                profiler.add_bakes(&audio.bakes);
                (audio.mix_clips(), audio.meta)
            })
        })
        .map_err(|error| Error::io("spawning the audio pre-pass thread", error))?;
    Ok(PendingAudio { handle: Some(handle), abort })
}

struct AudioStepper {
    clips: Vec<crate::MixClip>,
    bakes: Vec<BakeReport>,
    studio: crate::driver::StudioInfo,
    #[cfg(test)]
    three: Arc<crate::three::ThreeScenes>,
    #[cfg(test)]
    sksl: Arc<crate::sksl::SkslShaders>,
    #[cfg(test)]
    lottie: Arc<crate::lottie::LottieSlots>,
    #[cfg(test)]
    captions: Vec<crate::reading_speed::CaptionPage>,
    meta: CompositionMeta,
}

impl AudioStepper {
    fn mix_clips(&self) -> Vec<crate::MixClip> {
        self.clips.clone()
    }

    fn studio(&self) -> crate::driver::StudioInfo {
        self.studio.clone()
    }
}

// why: ffmpeg takes its audio inputs when it starts, and a clip inside a Sequence or a list row posts only when it mounts.
fn collect_audio(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    cancel: &Cancel,
) -> Result<(Vec<crate::MixClip>, CompositionMeta), Error> {
    let (clips, meta, _) = collect_audio_with_fonts(bundle, pass, None, cancel)?;
    Ok((clips, meta))
}

fn collect_audio_with_fonts(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    fonts: Option<SharedFonts>,
    cancel: &Cancel,
) -> Result<(Vec<crate::MixClip>, CompositionMeta, Vec<BakeReport>), Error> {
    let check = cancel.clone();
    let audio = step_audio_pass_inner(bundle, pass, fonts, move || check.is_cancelled())?;
    Ok((audio.clips, audio.meta, audio.bakes))
}

fn step_audio_pass(bundle: &Bundle, pass: AudioPass<'_>, cancel: &Cancel) -> Result<AudioStepper, Error> {
    let check = cancel.clone();
    step_audio_pass_inner(bundle, pass, None, move || check.is_cancelled())
}

fn bundle_needs_clock_for_audio(bundle: &Bundle) -> bool {
    let code = bundle.code();
    code.contains(crate::video::CARRIER)
        || any_user_line(bundle, |line| {
            line.contains("setTimeout")
                || line.contains("setInterval")
                || line.contains("Date.now")
                || line.contains("new Date")
                || line.contains("performance.now")
                || line.contains("queueMicrotask")
                || line.contains("Promise")
                || line.contains("async ")
                || line.contains("async(")
                || line.contains("onFinish")
                || line.contains("onFirstFrame")
                || line.contains("onReady")
                || line.contains("createAnimatedValue(")
                || line.contains("delayRender")
                || line.contains("supermotion:delay-render")
                || line.contains("useKit")
                || line.contains("kitCall")
                || line.contains("readGzipText")
                || line.contains("useGzipText")
                || line.contains("useTextFile")
                || line.contains("useCsv")
                || line.contains("useMediaInfo")
                || line.contains("useAudioData")
                || line.contains("useBeats")
                || line.contains("useSilences")
                || line.contains("useWaveform")
                || line.contains("useBake")
                || line.contains("useTrack")
        })
}

fn bundle_needs_timers_for_audio(bundle: &Bundle) -> bool {
    any_user_line(bundle, |line| {
        line.contains("setTimeout")
            || line.contains("setInterval")
            || line.contains("Date.now")
            || line.contains("new Date")
            || line.contains("performance.now")
            || line.contains("createAnimatedValue(")
            || line.contains("onFinish")
    })
}

#[derive(Clone, Copy)]
enum AudioStepMode {
    Sweep,
    Lite { advance_clock: bool, track_animations: bool },
    FullScene,
}

fn step_audio_pass_inner(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    fonts: Option<SharedFonts>,
    cancelled: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<AudioStepper, Error> {
    let shared_fonts = fonts.unwrap_or_else(|| SharedFonts::lazy(pass.system_fonts));
    let needs_layout = bundle_needs_layout_for_audio(bundle);
    let needs_clock = bundle_needs_clock_for_audio(bundle);
    if needs_layout {
        let engine = SkiaTextEngine::with_fonts(shared_fonts.get().clone()).warnings(false);
        step_audio_pass_with_engine(bundle, pass, shared_fonts, engine, AudioStepMode::FullScene, cancelled)
    } else if !needs_clock {
        step_audio_pass_with_engine(
            bundle,
            pass,
            shared_fonts,
            nsh_core::ApproxTextEngine,
            AudioStepMode::Sweep,
            cancelled,
        )
    } else if any_user_line(bundle, |line| line.contains("onFirstFrame") || line.contains("onReady")) {
        step_audio_pass_with_engine(
            bundle,
            pass,
            shared_fonts,
            nsh_core::ApproxTextEngine,
            AudioStepMode::FullScene,
            cancelled,
        )
    } else {
        let track_animations =
            any_user_line(bundle, |line| line.contains("createAnimatedValue(") || line.contains("onFinish"));
        let advance_clock = bundle_needs_timers_for_audio(bundle);
        step_audio_pass_with_engine(
            bundle,
            pass,
            shared_fonts,
            nsh_core::ApproxTextEngine,
            AudioStepMode::Lite { advance_clock, track_animations },
            cancelled,
        )
    }
}

fn step_audio_pass_with_engine<M: nsh_core::TextEngine + 'static>(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    shared_fonts: SharedFonts,
    text_engine: M,
    mode: AudioStepMode,
    cancelled: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<AudioStepper, Error> {
    let cancelled = Arc::new(cancelled);
    let viewport = Size::new(Points(1920.0), Points(1080.0));
    let track_animations = matches!(mode, AudioStepMode::Lite { track_animations: true, .. });
    let mut driver = Driver::start_with(
        bundle,
        viewport,
        pass.scale,
        text_engine,
        DriverOptions { track_animations, delay_timeout: pass.delay_timeout },
    )?;
    driver.set_shared_fonts(shared_fonts);
    driver.share_kit_answers(pass.answers);
    let check_driver = cancelled.clone();
    driver.set_cancel_check(move || check_driver());
    driver.set_audio_pass(true)?;
    if let Some(props) = pass.props {
        driver.set_props(props.clone())?;
    }
    let meta = driver.select(pass.composition)?;
    #[cfg(test)]
    let three = driver.three_scenes();
    #[cfg(test)]
    let sksl = driver.sksl_shaders();
    #[cfg(test)]
    let lottie = driver.lottie_slots();
    if bundle_may_emit_audio(bundle) {
        let frames = meta.duration_in_frames;
        match mode {
            AudioStepMode::Sweep => {
                const AUDIO_SWEEP_CHUNK: u32 = 256;
                let mut start = 0;
                while start < frames {
                    if cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let end = (start + AUDIO_SWEEP_CHUNK).min(frames);
                    driver.sweep_audio_frames(start, end)?;
                    start = end;
                }
            }
            AudioStepMode::Lite { advance_clock, .. } => {
                for frame in 0..frames {
                    if cancelled() {
                        return Err(Error::Cancelled);
                    }
                    driver.step_audio_frame(frame, advance_clock)?;
                }
            }
            AudioStepMode::FullScene => {
                let mut scene = Scene::new(meta.size(), pass.scale);
                scene.set_background(meta.background);
                for frame in 0..frames {
                    if cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let output = driver.step_at(frame, 0.0)?;
                    for batch in &output.batches {
                        scene.apply(batch);
                    }
                    let finished = scene.tick(output.time);
                    driver.report_finished(finished)?;
                    report_scrolls(&mut driver, &mut scene, output.time)?;
                    for (id, revision) in scene.take_new_shaders() {
                        driver.report_shader_ready(id, revision);
                    }
                }
            }
        }
    }
    Ok(AudioStepper {
        #[cfg(test)]
        captions: driver.caption_pages(),
        clips: driver.mix_clips(),
        bakes: driver.bake_reports().to_vec(),
        studio: driver.studio(),
        #[cfg(test)]
        three,
        #[cfg(test)]
        sksl,
        #[cfg(test)]
        lottie,
        meta,
    })
}

fn collect_audio_and_studio(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    cancel: &Cancel,
) -> Result<(Vec<crate::MixClip>, CompositionMeta, crate::driver::StudioInfo), Error> {
    let audio = step_audio_pass(bundle, pass, cancel)?;
    let clips = audio.mix_clips();
    let studio = audio.studio();
    Ok((clips, audio.meta, studio))
}

pub(crate) struct MixRequest<'a> {
    pub(crate) studio: Option<&'a ChosenDocument>,
    pub(crate) entry: &'a Path,
    pub(crate) extensions: &'a Extensions,
    pub(crate) props: Option<&'a Value>,
    pub(crate) composition: Option<&'a str>,
    pub(crate) frames: Option<FrameSpan>,
}

pub(crate) struct MixPlan {
    pub(crate) inputs: Vec<AudioInput>,
    pub(crate) loudness: Option<Loudness>,
    pub(crate) meta: CompositionMeta,
    pub(crate) range: FrameRange,
    pub(crate) studio: crate::driver::StudioInfo,
}

impl MixPlan {
    pub(crate) fn start_s(&self) -> f64 {
        f64::from(self.range.start) / self.meta.fps
    }

    pub(crate) fn duration_s(&self) -> f64 {
        f64::from(self.range.end - self.range.start + 1) / self.meta.fps
    }
}

pub(crate) fn mix_plan(request: MixRequest<'_>, cancel: &Cancel) -> Result<MixPlan, Error> {
    let bundle = compile_with(
        request.entry,
        &CompileOptions { extensions: request.extensions.clone(), studio: true, ..CompileOptions::default() },
    )?;
    let props = props_over_studio(request.studio, request.props.cloned());
    let pass = AudioPass {
        answers: KitAnswers::default(),
        props: props.as_ref(),
        composition: request.composition,
        system_fonts: false,
        scale: 1.0,
        delay_timeout: DriverOptions::default().delay_timeout,
    };
    let (mut clips, meta, studio) = collect_audio_and_studio(&bundle, pass, cancel)?;
    clips.extend(studio_sounds(request.studio, request.entry, &meta)?);
    let range = resolve_range(request.frames, &meta)?;
    let start_s = f64::from(range.start) / meta.fps;
    let duration_s = f64::from(range.end - range.start + 1) / meta.fps;
    let assets = AssetResolver::new(bundle.asset_root(), bundle.extensions.ui_sets())?;
    let mut videos = VideoFrames::new(assets.clone(), DecoderKill::default());
    let (inputs, loudness) = span_audio(&clips, &assets, &mut videos, &meta, start_s, duration_s)?;
    Ok(MixPlan { inputs, loudness, meta, range, studio })
}

pub(crate) fn audio_track(
    bundle: &Bundle,
    props: Option<&Value>,
    composition: Option<&str>,
    system_fonts: bool,
    cancel: &Cancel,
    output: &Path,
) -> Result<bool, Error> {
    let pass = AudioPass {
        answers: KitAnswers::default(),
        props,
        composition,
        system_fonts,
        scale: 1.0,
        delay_timeout: DriverOptions::default().delay_timeout,
    };
    write_audio(bundle, pass, cancel, output, AudioOutput::default()).map(|written| written.is_some())
}

#[derive(Clone, Copy, Debug, Default)]
struct AudioOutput<'a> {
    frames: Option<FrameSpan>,
    bitrate: Option<u64>,
    studio: Option<(&'a ChosenDocument, &'a Path)>,
}

fn write_audio(
    bundle: &Bundle,
    pass: AudioPass<'_>,
    cancel: &Cancel,
    output: &Path,
    options: AudioOutput<'_>,
) -> Result<Option<(u32, f64)>, Error> {
    let (mut clips, meta) = collect_audio(bundle, pass, cancel)?;
    if let Some((studio, entry)) = options.studio {
        clips.extend(studio_sounds(Some(studio), entry, &meta)?);
    }
    let range = resolve_range(options.frames, &meta)?;
    let frames = range.end - range.start + 1;
    let start_s = f64::from(range.start) / meta.fps;
    let duration_s = f64::from(frames) / meta.fps;
    let assets = AssetResolver::new(bundle.asset_root(), bundle.extensions.ui_sets())?;
    let mut videos = VideoFrames::new(assets.clone(), DecoderKill::default());
    let (inputs, loudness) = span_audio(&clips, &assets, &mut videos, &meta, start_s, duration_s)?;
    if inputs.is_empty() {
        return Ok(None);
    }
    let encoded = nsh_media::encode_audio(output, &inputs, duration_s, options.bitrate, loudness.as_ref(), || {
        cancel.is_cancelled()
    });
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    encoded?;
    Ok(Some((frames, duration_s)))
}

pub fn render_audio(job: &RenderJob) -> Result<AudioSummary, Error> {
    render_audio_inner(job, None)
}

pub(crate) fn render_audio_with_bundle(job: &RenderJob, bundle: Arc<Bundle>) -> Result<AudioSummary, Error> {
    render_audio_inner(job, Some(bundle))
}

fn render_audio_inner(job: &RenderJob, bundle: Option<Arc<Bundle>>) -> Result<AudioSummary, Error> {
    let started = Instant::now();
    let container = Container::from_path(&job.output).map_err(Error::Media)?;
    if !container.is_audio_only() {
        return Err(Error::invalid(format!("{} is not an audio file; write .wav, .mp3 or .m4a", job.output.display())));
    }
    if job.encoding.muted {
        return Err(Error::invalid("--muted leaves an audio file with nothing in it; drop --muted or write a video"));
    }
    check_subtitles(job)?;
    check_output(&job.output)?;
    let temp = partial_path(&job.output).map_err(|error| {
        Error::io(format!("reserving a partial audio file next to {}", job.output.display()), error)
    })?;
    let mut partial = PartialVideo { path: temp.clone(), cancel: job.cancel.clone(), keep: false };
    let bundle = match bundle {
        Some(bundle) => bundle,
        None => Arc::new(compile_with(
            &job.entry,
            &CompileOptions { extensions: job.extensions.clone(), fps: job.fps, ..CompileOptions::default() },
        )?),
    };
    crate::unknown_props::warn_bundle(&bundle);
    let props = props_over_studio(job.studio.as_ref(), job.props.clone());
    let pass = AudioPass {
        answers: KitAnswers::default(),
        props: props.as_ref(),
        composition: job.composition.as_deref(),
        system_fonts: job.system_fonts,
        scale: 1.0,
        delay_timeout: job.delay_timeout,
    };
    let options = AudioOutput {
        frames: job.frames,
        bitrate: job.encoding.audio_bitrate,
        studio: job.studio.as_ref().map(|studio| (studio, job.entry.as_path())),
    };
    let Some((frames, duration_s)) = write_audio(&bundle, pass, &job.cancel, &temp, options)? else {
        return Err(Error::invalid(format!("the composition has no sound to write to {}", job.output.display())));
    };
    std::fs::rename(&temp, &job.output)
        .map_err(|error| Error::io(format!("moving the audio file to {}", job.output.display()), error))?;
    partial.keep = true;
    Ok(AudioSummary { output: job.output.clone(), frames, duration_s, elapsed: started.elapsed() })
}

pub fn scale_to(
    entry: &Path,
    composition: Option<&str>,
    extensions: &Extensions,
    width: u32,
    height: u32,
) -> Result<f32, Error> {
    let metas = compositions_with(entry, extensions)?;
    let meta = find_composition_meta(&metas, entry, composition)?;
    scale_to_meta(meta, width, height)
}

pub(crate) fn scale_to_meta(meta: &CompositionMeta, width: u32, height: u32) -> Result<f32, Error> {
    size_scale(width, height, meta).ok_or_else(|| {
        Error::invalid(format!(
            "--size {width}x{height} has different proportions from the composition's {}x{}; give a size with the same proportions, or use --scale",
            meta.width, meta.height
        ))
    })
}

pub(crate) fn size_scale(width: u32, height: u32, meta: &CompositionMeta) -> Option<f32> {
    (u64::from(width) * u64::from(meta.height) == u64::from(height) * u64::from(meta.width))
        .then_some(width as f32 / meta.width as f32)
}

pub(crate) fn draft_scale_meta(meta: &CompositionMeta, scale: f32) -> f32 {
    even_scale(meta.width, meta.height, scale)
}

pub(crate) fn find_composition_meta<'a>(
    metas: &'a [CompositionMeta],
    entry: &Path,
    composition: Option<&str>,
) -> Result<&'a CompositionMeta, Error> {
    metas.iter().find(|meta| composition.is_none_or(|id| meta.id == id)).ok_or_else(|| match composition {
        Some(id) => Error::invalid(format!("{} registers no composition {id:?}", entry.display())),
        None => Error::invalid(format!("{} registers no composition", entry.display())),
    })
}

fn even_scale(width: u32, height: u32, scale: f32) -> f32 {
    if width == 0 || height == 0 || !scale.is_finite() || scale <= 0.0 {
        return scale;
    }
    let nearest_even = |pixels: u32| ((pixels as f32 * scale / 2.0).round().max(1.0) as i64) * 2;
    let midpoint_for = |even_w: i64, even_h: i64| -> Option<f32> {
        if even_w < 2 || even_h < 2 {
            return None;
        }
        let w = width as f32;
        let h = height as f32;
        let low = ((even_w as f32 - 0.5) / w).max((even_h as f32 - 0.5) / h);
        let high = ((even_w as f32 + 0.5) / w).min((even_h as f32 + 0.5) / h);
        if low >= high {
            return None;
        }
        let mid = (low + high) / 2.0;
        let rounded_w = (w * mid).round().max(1.0) as u32;
        let rounded_h = (h * mid).round().max(1.0) as u32;
        (rounded_w.is_multiple_of(2) && rounded_h.is_multiple_of(2)).then_some(mid)
    };
    let ew = nearest_even(width);
    let eh = nearest_even(height);
    if let Some(mid) = midpoint_for(ew, eh) {
        return mid;
    }
    let mut best: Option<(f32, f32)> = None;
    for dw in -4..=4 {
        for dh in -4..=4 {
            let (Some(cand_w), Some(cand_h)) = (ew.checked_add(2 * dw), eh.checked_add(2 * dh)) else {
                continue;
            };
            let Some(mid) = midpoint_for(cand_w, cand_h) else {
                continue;
            };
            let dist = (mid - scale).abs();
            if best.is_none_or(|(best_dist, _)| dist < best_dist) {
                best = Some((dist, mid));
            }
        }
    }
    best.map_or(scale, |(_, mid)| mid)
}

fn sequence_for(dir: &Path, format: ImageFormat, pattern: Option<&str>) -> Result<ImageSequence, Error> {
    let sequence = match format {
        ImageFormat::Png => ImageSequence::png(dir),
        ImageFormat::Jpeg { quality } => ImageSequence::jpeg(dir, quality),
        ImageFormat::WebP { quality } => ImageSequence::webp(dir, quality),
    };
    match pattern {
        Some(pattern) => sequence.with_pattern(pattern).map_err(Error::Media),
        None => Ok(sequence),
    }
}

fn painted_frames(range: FrameRange, every: u32) -> u32 {
    let first = range.start.div_ceil(every) * every;
    if first > range.end { 0 } else { (range.end - first) / every + 1 }
}

fn check_crop(crop: Crop, size: FrameSize) -> Result<(), Error> {
    let inside = crop.width > 0
        && crop.height > 0
        && crop.x.checked_add(crop.width).is_some_and(|right| right <= size.width)
        && crop.y.checked_add(crop.height).is_some_and(|bottom| bottom <= size.height);
    if inside {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "--crop {},{},{},{} does not fit in the {size} frame",
            crop.x, crop.y, crop.width, crop.height
        )))
    }
}

type ResolvedClip = Option<Option<(PathBuf, usize)>>;

fn span_audio(
    clips: &[crate::MixClip],
    assets: &AssetResolver,
    videos: &mut VideoFrames,
    meta: &CompositionMeta,
    range_start_s: f64,
    range_duration_s: f64,
) -> Result<(Vec<AudioInput>, Option<Loudness>), Error> {
    let mut resolved = vec![None; clips.len()];
    let inputs = audio_inputs_with(clips, assets, videos, range_start_s, range_duration_s, &mut resolved)?;
    let Some(target) = meta.loudness else {
        return Ok((inputs, None));
    };
    let duration_s = f64::from(meta.duration_in_frames) / meta.fps;
    if range_start_s == 0.0 && range_duration_s == duration_s {
        return Ok((inputs, Some(target.into())));
    }
    if inputs.is_empty() {
        return Ok((inputs, Some(target.into())));
    }
    let audio = audio_inputs_with(clips, assets, videos, 0.0, duration_s, &mut resolved)?;
    Ok((inputs, Some(Loudness { target, cut_from: Some(WholeMix { audio, duration_s }) })))
}

fn audio_inputs_with(
    clips: &[crate::MixClip],
    assets: &AssetResolver,
    videos: &mut VideoFrames,
    range_start_s: f64,
    range_duration_s: f64,
    resolved: &mut [ResolvedClip],
) -> Result<Vec<AudioInput>, Error> {
    let mut inputs = Vec::with_capacity(clips.len());
    for (index, crate::MixClip { clip, mix }) in clips.iter().enumerate() {
        let source_start = clip.trim_start_s.max(0.0);
        let source_end = match (clip.trim_end_s, clip.end_s) {
            _ if clip.looped => clip.trim_end_s,
            (Some(trim), Some(end)) => {
                Some(trim.min(source_start + (end - clip.start_s).max(0.0) * clip.playback_rate))
            }
            (Some(trim), None) => Some(trim),
            (None, Some(end)) => Some(source_start + (end - clip.start_s).max(0.0) * clip.playback_rate),
            (None, None) => None,
        };
        let mut start_s = clip.start_s - range_start_s;
        let mut trim_start_s = source_start;
        if clip.end_s.is_some_and(|end| end <= range_start_s) || start_s >= range_duration_s {
            continue;
        }
        let cut = (-start_s).max(0.0);
        if start_s < 0.0 {
            start_s = 0.0;
            if !clip.looped {
                trim_start_s += cut * clip.playback_rate;
            }
        }
        if source_end.is_some_and(|end| end <= trim_start_s) {
            continue;
        }
        let (path, stream_index) = match &resolved[index] {
            Some(Some(cached)) => cached.clone(),
            Some(None) => continue,
            None => {
                let what = if clip.from_video { "video" } else { "audio" };
                let path = resolve_media(&clip.src, assets, what)?;
                if clip.from_video && !videos.has_audio(&clip.src)? {
                    resolved[index] = Some(None);
                    continue;
                }
                let entry = match &clip.effects {
                    None => (path, mix.stream_index),
                    Some(effects) => {
                        let made = crate::materialized::effected_file(&path, mix.stream_index, effects, !clip.looped);
                        (made.map_err(Error::invalid)?, 0)
                    }
                };
                resolved[index] = Some(Some(entry.clone()));
                entry
            }
        };
        let mut input = AudioInput::new(path);
        input.start_s = start_s;
        input.trim_start_s = trim_start_s;
        input.trim_end_s = source_end;
        input.volume = clip.volume.clamp(0.0, MAX_AUDIO_VOLUME);
        input.pan = clip.pan;
        input.playback_rate = clip.playback_rate;
        input.pitch_semitones = clip.pitch_semitones;
        input.lowpass_hz = clip.lowpass_hz;
        input.highpass_hz = clip.highpass_hz;
        let repeats = clip.looped && mix.loop_curve == nsh_media::LoopCurve::Repeat;
        input.envelope = if repeats { clip.envelope.clone() } else { envelope_from(&clip.envelope, cut) };
        input.preserve_pitch = mix.preserve_pitch;
        input.loop_curve = mix.loop_curve;
        input.stream_index = stream_index;
        input.voice = mix.voice;
        input.duck = mix.duck;
        input.looped = clip.looped;
        if clip.looped {
            input.loop_length_s = clip.end_s.map(|end| end - range_start_s - start_s);
            input.loop_offset_s = cut;
        }
        inputs.push(input);
    }
    Ok(inputs)
}

fn envelope_from(points: &[(f64, f64)], offset: f64) -> Vec<(f64, f64)> {
    if offset <= 0.0 || points.is_empty() {
        return points.to_vec();
    }
    let mut shifted = vec![(0.0, envelope_gain(points, offset))];
    for &(time, gain) in points {
        let shifted_time = time - offset;
        if shifted_time >= shifted[shifted.len() - 1].0 + ENVELOPE_SPACING {
            shifted.push((shifted_time, gain));
        }
    }
    shifted
}

const ENVELOPE_SPACING: f64 = 1e-4;

const MAX_AUDIO_VOLUME: f64 = 4.0;

fn envelope_gain(points: &[(f64, f64)], time: f64) -> f64 {
    match points.iter().position(|&(point, _)| point > time) {
        None => points.last().map_or(1.0, |&(_, gain)| gain),
        Some(0) => points[0].1,
        Some(next) => {
            let ((from, from_gain), (to, to_gain)) = (points[next - 1], points[next]);
            if to - time < ENVELOPE_SPACING {
                return to_gain;
            }
            from_gain + (to_gain - from_gain) * (time - from) / (to - from)
        }
    }
}

pub(crate) fn resolve_media(src: &str, assets: &AssetResolver, what: &str) -> Result<PathBuf, Error> {
    if crate::remote::is_remote(src) {
        let path = crate::remote::fetch(src)?;
        assets.note(&path);
        return Ok(path);
    }
    if src.starts_with("data:") {
        let path = crate::materialized::data_uri_file(src)
            .map_err(|message| Error::invalid(format!("{what} data URI: {message}")))?;
        assets.note(&path);
        return Ok(path);
    }
    if src.starts_with("sfx:") {
        let path = crate::materialized::sfx_file(src).map_err(Error::invalid)?;
        assets.note(&path);
        return Ok(path);
    }
    let path = if let Some(rest) = src.strip_prefix("asset:/") {
        assets.file(rest)
    } else if Path::new(src).is_absolute() {
        PathBuf::from(src)
    } else {
        assets.root().join(src)
    };
    // why: Windows canonical paths carry a \\?\ prefix, which ffmpeg does not accept.
    let path = strip_verbatim(path);
    assets.note(&path);
    let metadata =
        std::fs::metadata(&path).map_err(|error| Error::io(format!("reading {what} {}", path.display()), error))?;
    if !metadata.is_file() {
        return Err(Error::invalid(format!("{what} {} is not a file", path.display())));
    }
    Ok(path)
}

fn resolve_range(frames: Option<FrameSpan>, meta: &CompositionMeta) -> Result<FrameRange, Error> {
    match frames {
        Some(span) => span.resolve(meta.duration_in_frames, meta.fps),
        None => Ok(FrameRange { start: 0, end: meta.duration_in_frames.saturating_sub(1) }),
    }
}

fn auto_gpu_concurrency(cores: usize, is_discrete_vulkan: bool) -> usize {
    let cap = if is_discrete_vulkan && cores >= 10 {
        (cores * 2 / 3).clamp(MAX_AUTO_GPU_CONCURRENCY, MAX_DISCRETE_VULKAN_GPU_CONCURRENCY)
    } else {
        MAX_AUTO_GPU_CONCURRENCY
    };
    cores.clamp(1, cap)
}

fn default_concurrency_for(renderer: Renderer, mode: &Mode, cores: usize, is_discrete_vulkan: bool) -> usize {
    match renderer {
        Renderer::Gpu => auto_gpu_concurrency(cores, is_discrete_vulkan),
        Renderer::Auto | Renderer::Cpu => match mode {
            Mode::Still { .. } => 1,
            Mode::Sequence { .. } => cores.saturating_sub(2).clamp(1, MAX_CPU_LIGHT_CONCURRENCY),
            Mode::Video { null_encoder: true, .. } => cores.saturating_sub(2).clamp(1, MAX_CPU_LIGHT_CONCURRENCY),
            Mode::Video {
                hardware: Hardware::VideoToolbox | Hardware::Nvenc | Hardware::Qsv | Hardware::Amf | Hardware::Vaapi,
                ..
            }
            | Mode::Video { backend: Backend::Native, .. } => {
                cores.saturating_sub(2).clamp(1, MAX_CPU_LIGHT_CONCURRENCY)
            }
            Mode::Video { .. } => (cores * 3 / 4).clamp(1, MAX_CPU_SW_CONCURRENCY),
        },
    }
}

fn gpu_concurrency_for(
    renderer: Renderer,
    explicit: Option<usize>,
    concurrency: usize,
    cores: usize,
    is_discrete_vulkan: bool,
) -> usize {
    match (renderer, explicit) {
        (Renderer::Cpu, _) => 0,
        (Renderer::Auto, None) => concurrency.min(auto_gpu_concurrency(cores, is_discrete_vulkan)),
        (Renderer::Auto, Some(_)) | (Renderer::Gpu, _) => concurrency,
    }
}

fn fps_from_f64(fps: f64) -> Result<Fps, Error> {
    if !fps.is_finite() || fps <= 0.0 || fps > 10_000.0 {
        return Err(Error::invalid(format!("the composition's fps must be positive, got {fps}")));
    }
    let whole = fps.round();
    if (fps - whole).abs() < 1e-6 {
        return Fps::try_new(whole as u32, 1).map_err(Error::Media);
    }
    for numerator in [23u32, 24, 29, 30, 47, 48, 59, 60, 119, 120] {
        if (fps - f64::from(numerator) * 1000.0 / 1001.0).abs() < 1e-3 {
            return Fps::try_new(numerator * 1000, 1001).map_err(Error::Media);
        }
    }
    Fps::try_new((fps * 1000.0).round() as u32, 1000).map_err(Error::Media)
}

fn has_new_image(list: &DisplayList, seen: &mut FxHashSet<Arc<str>>) -> bool {
    let mut new = false;
    visit_image_files(list, |key| {
        if !seen.contains(key) {
            seen.insert(Arc::clone(key));
            new = true;
        }
    });
    new
}

fn visit_image_files(list: &DisplayList, mut see: impl FnMut(&Arc<str>)) {
    list.visit(&mut |item| match item {
        DisplayItem::Image(image) if image.pixels.is_none() => see(&image.key),
        DisplayItem::Canvas(canvas) => canvas.drawing.images().for_each(|image| see(&image.uri)),
        _ => {}
    });
}

fn write_hashes(path: &Path, hashes: &BTreeMap<u32, [u8; 32]>) -> Result<(), Error> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| Error::io(format!("creating {}", parent.display()), error))?;
    }
    let mut text = String::with_capacity(hashes.len() * 71);
    for (index, digest) in hashes {
        text.push_str(&format!("{index:05} "));
        for byte in digest {
            text.push_str(&format!("{byte:02x}"));
        }
        text.push('\n');
    }
    std::fs::write(path, text).map_err(|error| Error::io(format!("writing {}", path.display()), error))
}

#[cfg(test)]
mod tests {
    static INJECTION: Mutex<()> = Mutex::new(());

    fn ffmpeg_present() -> bool {
        std::process::Command::new(nsh_media::ffmpeg_binary())
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success())
    }

    fn assets_at(dir: &Path) -> AssetResolver {
        AssetResolver::new(dir, &[]).expect("resolves")
    }

    use super::*;

    fn audio_inputs(
        clips: &[crate::AudioClip],
        assets: &AssetResolver,
        videos: &mut VideoFrames,
        range_start_s: f64,
        range_duration_s: f64,
    ) -> Result<Vec<AudioInput>, Error> {
        let mixed: Vec<crate::MixClip> =
            clips.iter().map(|clip| crate::MixClip { clip: clip.clone(), mix: crate::ClipMix::default() }).collect();
        super::audio_inputs_with(&mixed, assets, videos, range_start_s, range_duration_s, &mut vec![None; mixed.len()])
    }

    #[test]
    fn the_mix_options_reach_the_audio_input_and_a_repeating_curve_is_not_shifted_by_a_cut() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tone.wav"), b"RIFF").unwrap();
        let clip = crate::AudioClip {
            src: "tone.wav".into(),
            start_s: 1.0,
            end_s: Some(3.0),
            trim_start_s: 0.0,
            trim_end_s: Some(0.5),
            volume: 1.0,
            envelope: vec![(0.0, 0.0), (0.5, 1.0)],
            looped: true,
            from_video: false,
            pan: 0.0,
            playback_rate: 4.0,
            pitch_semitones: 0.0,
            lowpass_hz: None,
            highpass_hz: None,
            effects: None,
        };
        let mix = crate::ClipMix {
            preserve_pitch: false,
            loop_curve: nsh_media::LoopCurve::Repeat,
            stream_index: 2,
            voice: true,
            duck: Some(nsh_media::Duck::default()),
        };
        let mixed = [crate::MixClip { clip, mix }];
        let inputs =
            super::audio_inputs_with(&mixed, &assets_at(dir.path()), &mut videos(dir.path()), 1.5, 2.0, &mut [None])
                .unwrap();
        let input = &inputs[0];
        assert!(!input.preserve_pitch && input.voice && input.stream_index == 2, "{input:?}");
        assert_eq!((input.loop_curve, input.duck), (nsh_media::LoopCurve::Repeat, Some(nsh_media::Duck::default())));
        assert_eq!(input.envelope, [(0.0, 0.0), (0.5, 1.0)], "a repeating curve keeps its pass time");
    }

    #[test]
    fn span_audio_reuses_resolved_clips_for_whole_mix_loudness() {
        let dir = tempfile::tempdir().unwrap();
        let tone_path = dir.path().join("tone.wav");
        let tail_path = dir.path().join("tail.wav");
        std::fs::write(&tone_path, b"RIFF").unwrap();
        std::fs::write(&tail_path, b"RIFF").unwrap();
        let clips = vec![
            crate::MixClip {
                clip: crate::AudioClip {
                    src: "tone.wav".into(),
                    start_s: 0.0,
                    end_s: Some(4.0),
                    trim_start_s: 0.0,
                    trim_end_s: Some(4.0),
                    volume: 1.0,
                    envelope: vec![],
                    looped: false,
                    from_video: false,
                    pan: 0.0,
                    playback_rate: 1.0,
                    pitch_semitones: 0.0,
                    lowpass_hz: None,
                    highpass_hz: None,
                    effects: None,
                },
                mix: crate::ClipMix::default(),
            },
            crate::MixClip {
                clip: crate::AudioClip {
                    src: "tail.wav".into(),
                    start_s: 3.0,
                    end_s: Some(4.0),
                    trim_start_s: 0.0,
                    trim_end_s: Some(1.0),
                    volume: 0.5,
                    envelope: vec![],
                    looped: false,
                    from_video: false,
                    pan: 0.0,
                    playback_rate: 1.0,
                    pitch_semitones: 0.0,
                    lowpass_hz: None,
                    highpass_hz: None,
                    effects: None,
                },
                mix: crate::ClipMix::default(),
            },
        ];
        let meta = CompositionMeta {
            id: "test".into(),
            width: 100,
            height: 100,
            fps: 10.0,
            duration_in_frames: 40,
            seed: None,
            background: nsh_core::Color::BLACK,
            motion_blur: None,
            loudness: Some(-16.0),
            schema: None,
        };
        let assets = assets_at(dir.path());
        let mut video_frames = videos(dir.path());

        let (full_inputs, full_loudness) = span_audio(&clips, &assets, &mut video_frames, &meta, 0.0, 4.0).unwrap();
        assert_eq!(full_inputs.len(), 2);
        assert_eq!(full_loudness, Some(Loudness { target: -16.0, cut_from: None }));

        let (span_inputs, span_loudness) = span_audio(&clips, &assets, &mut video_frames, &meta, 1.5, 1.0).unwrap();
        assert_eq!(span_inputs.len(), 1);
        assert_eq!(span_inputs[0].trim_start_s, 1.5);
        assert_eq!(
            span_loudness,
            Some(Loudness { target: -16.0, cut_from: Some(WholeMix { audio: full_inputs, duration_s: 4.0 }) })
        );

        let mut no_loudness_meta = meta.clone();
        no_loudness_meta.loudness = None;
        let (plain_inputs, plain_loudness) =
            span_audio(&clips, &assets, &mut video_frames, &no_loudness_meta, 1.5, 1.0).unwrap();
        assert_eq!(plain_inputs, span_inputs);
        assert_eq!(plain_loudness, None);

        let (empty_inputs, empty_loudness) = span_audio(&clips, &assets, &mut video_frames, &meta, 4.5, 1.0).unwrap();
        assert!(empty_inputs.is_empty());
        assert_eq!(empty_loudness, Some(Loudness { target: -16.0, cut_from: None }));

        let mut resolved = vec![None; clips.len()];
        let cached_span =
            super::audio_inputs_with(&clips, &assets, &mut video_frames, 1.5, 1.0, &mut resolved).unwrap();
        assert_eq!(cached_span, span_inputs);
        std::fs::remove_file(&tone_path).unwrap();
        let cached_whole =
            super::audio_inputs_with(&clips, &assets, &mut video_frames, 0.0, 4.0, &mut resolved).unwrap();
        assert_eq!(cached_whole.len(), 2);
        assert_eq!(cached_whole[0].path, cached_span[0].path);
    }
    use crate::bundle::verbatim_text;

    #[test]
    fn a_paint_failure_on_one_frame_ends_the_render_with_that_error() {
        let dir = tempfile::tempdir().unwrap();
        let source = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx"),
        )
        .unwrap();
        let entry = dir.path().join("video.tsx");
        std::fs::write(&entry, source.replace("durationInFrames={12}", "durationInFrames={400}")).unwrap();
        let mut job = FramesJob::new(&entry, dir.path().join("frames"));
        job.concurrency = Some(4);
        let stepped = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = stepped.clone();
        let _serial = INJECTION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *INJECTED_PAINT_FAILURE.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((injected_failure_root(dir.path()), 120));
        let result = render_frames(&job, move |progress| {
            seen.fetch_max(progress.frame, Ordering::SeqCst);
        });
        *INJECTED_PAINT_FAILURE.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let error = result.expect_err("the render fails with the painter's error");
        assert!(error.to_string().contains("an injected paint failure"), "{error}");
        let last = stepped.load(Ordering::SeqCst);
        assert!(last < 300, "stepping stopped at frame {last} of 400, not at the end");
    }

    #[test]
    fn a_segment_that_fails_removes_the_segment_directory_and_the_partial_video() {
        if !ffmpeg_present() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx"),
        )
        .unwrap();
        let entry = dir.path().join("video.tsx");
        std::fs::write(&entry, source.replace("durationInFrames={12}", "durationInFrames={400}")).unwrap();
        let output = dir.path().join("out.mp4");
        let mut job = RenderJob::new(&entry, &output);
        job.hardware = Hardware::Software;
        job.segments = Segments::Count(3);
        let _serial = INJECTION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *INJECTED_PAINT_FAILURE.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((injected_failure_root(dir.path()), 120));
        let result = render(&job, |_| {});
        *INJECTED_PAINT_FAILURE.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let error = result.expect_err("the segmented render fails with the painter's error");
        assert!(error.to_string().contains("an injected paint failure"), "{error}");
        assert!(!output.exists());
        let leftovers: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".nsh-segments-") || name.contains(".partial-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn a_clip_that_a_scroll_mounts_is_in_the_pre_pass() {
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/scroll-audio.tsx");
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(clips.len(), 1, "the row the scroll at frame 5 brings into view mounts its clip");
        assert_eq!(clips[0].clip.start_s, 0.0);
    }

    #[test]
    fn audio_prepass_skips_3d_scene_serialization_while_collecting_sequenced_audio() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("scene3d-audio.tsx");
        std::fs::write(
            &entry,
            r#"
import { mount } from "nsh";
import { Audio, Composition, Light, Mesh, Scene3D, Sequence, useCurrentFrame } from "supermotion";

function Comp() {
  const frame = useCurrentFrame();
  return (
    <Scene3D
      width={320}
      height={180}
      camera={() => ({ position: [frame() * 0.1, 1, 5], target: [0, 0, 0] })}
    >
      <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
      <Mesh geometry="sphere" args={[0.8]} />
      <Audio src="root.wav" />
      <Sequence from={4} durationInFrames={6}>
        <Audio src="late.wav" />
      </Sequence>
    </Scene3D>
  );
}

mount(<Composition id="c" component={Comp} width={320} height={180} fps={30} durationInFrames={12} />);
"#,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let stepper = step_audio_pass(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        let clips = stepper.mix_clips();
        assert_eq!(clips.len(), 2, "collects both root and sequenced audio clips");
        assert_eq!(stepper.three.description_count(), 0, "does not serialize 3D scenes during audio pre-pass");
    }

    #[test]
    fn audio_prepass_skips_canvas_draw_and_shader_uniforms_while_collecting_audio_and_rendering_normally() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("canvas-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { Canvas, mount, ShaderEffect, signal, View } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence, useCurrentFrame } from "supermotion";

const SHADER = `
struct Uniforms { level: f32 };
fn shade(uv: vec2f) -> vec4f {
  let c = sample_content(uv);
  return vec4f(c.rgb * uniforms.level, c.a);
}
`;

function Comp() {
  const frame = useCurrentFrame();
  const laidOut = signal(false);
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <ShaderEffect
        source={SHADER}
        uniforms={{
          level: (() => {
            if ((globalThis as { __superMotionAudioPass?: boolean }).__superMotionAudioPass) {
              throw new Error("ShaderEffect uniforms ran during audio pre-pass");
            }
            return 0.5 + frame() * 0.05;
          })(),
        }}
        style={{ width: 64, height: 64 }}
      >
        <Canvas
          style={{ width: 64, height: 64 }}
          onLayout={() => {
            laidOut.set(true);
          }}
          draw={(cx, size) => {
            if ((globalThis as { __superMotionAudioPass?: boolean }).__superMotionAudioPass) {
              throw new Error("Canvas draw ran during audio pre-pass");
            }
            const f = frame();
            cx.fillStyle = f >= 3 ? "#ff0000" : "#00ff00";
            cx.fillRect(0, 0, size.width, size.height);
          }}
        />
        <View style={{ width: 1, height: 1 }} />
      </ShaderEffect>
      {() => (laidOut() ? <Audio src="from-layout.wav" /> : null)}
      <Audio src="root.wav" />
      <Sequence from={4} durationInFrames={4}>
        <Audio src="late.wav" />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="c" component={Comp} width={64} height={64} fps={30} durationInFrames={8} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let stepper = step_audio_pass(&bundle, pass, &Cancel::new()).expect("audio pre-pass skips draw & uniforms");
        let clips = stepper.mix_clips();
        assert_eq!(clips.len(), 3, "collects root, onLayout-gated, and sequenced audio clips");

        let canvas_only = dir.path().join("canvas-render.tsx");
        std::fs::write(
            &canvas_only,
            r##"
import { Canvas, mount } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence, useCurrentFrame } from "supermotion";

function Comp() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <Canvas
        style={{ width: 32, height: 32 }}
        draw={(cx, size) => {
          if ((globalThis as { __superMotionAudioPass?: boolean }).__superMotionAudioPass) {
            throw new Error("Canvas draw ran during audio pre-pass");
          }
          cx.fillStyle = frame() >= 2 ? "#ff0000" : "#00ff00";
          cx.fillRect(0, 0, size.width, size.height);
        }}
      />
      <Audio src="root.wav" />
      <Sequence from={2} durationInFrames={2}>
        <Audio src="late.wav" />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="c" component={Comp} width={32} height={32} fps={30} durationInFrames={4} />);
"##,
        )
        .unwrap();
        let canvas_bundle = crate::bundle::compile(&canvas_only).unwrap();
        assert!(!bundle_needs_layout_for_audio(&canvas_bundle), "plain Canvas avoids FullScene audio pre-pass");
        let audio = step_audio_pass(
            &canvas_bundle,
            AudioPass {
                answers: KitAnswers::default(),
                props: None,
                composition: None,
                system_fonts: false,
                scale: 1.0,
                delay_timeout: DriverOptions::default().delay_timeout,
            },
            &Cancel::new(),
        )
        .expect("sweep audio pre-pass succeeds without running draw");
        assert_eq!(audio.mix_clips().len(), 2);

        let frames_dir = dir.path().join("frames");
        let mut job = FramesJob::new(&canvas_only, &frames_dir);
        job.renderer = Renderer::Cpu;
        render_frames(&job, |_| {}).expect("normal render runs Canvas draw");
        let f0 = std::fs::read(frames_dir.join("frame-00000.png")).expect("frame 0");
        let f2 = std::fs::read(frames_dir.join("frame-00002.png")).expect("frame 2");
        assert_ne!(f0, f2, "Canvas draw executes normally during frame rendering");
    }

    #[test]
    fn bundle_needs_layout_for_audio_ignores_comments_and_plain_scroll_strings() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("plain-scroll-comment.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";

function Comp() {
  const mode = "scroll";
  return (
    <AbsoluteFill>
      <Text style={{ fontSize: 16 }}>{mode}</Text>
      <Audio src="clip.wav" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="c" component={Comp} width={64} height={64} fps={30} durationInFrames={4} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(
            !bundle_needs_layout_for_audio(&bundle),
            "plain string literal \"scroll\" must not force FullScene layout audio pre-pass"
        );
    }

    #[test]
    fn audio_prepass_skips_runtime_shader_serialization() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("sksl-audio.tsx");
        std::fs::write(
            &entry,
            r#"
import { mount, View } from "nsh";
import { Audio, Composition, RuntimeShader, useCurrentFrame } from "supermotion";

function Comp() {
  const frame = useCurrentFrame();
  return (
    <View style={{ width: 64, height: 64 }}>
      <RuntimeShader
        source="uniform float uT; vec4 main(vec2 p) { return vec4(uT, 0, 0, 1); }"
        width={64}
        height={64}
        uniforms={{ uT: frame() / 10 }}
      />
      <Audio src="root.wav" />
    </View>
  );
}

mount(() => <Composition id="c" component={Comp} width={64} height={64} fps={30} durationInFrames={6} />);
"#,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let stepper = step_audio_pass(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(stepper.mix_clips().len(), 1);
        assert_eq!(stepper.sksl.description_count(), 0, "does not post RuntimeShader payloads during audio pre-pass");
    }

    #[test]
    fn audio_prepass_posts_no_caption_pages() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("captions-audio.tsx");
        std::fs::write(
            &entry,
            r#"
import { mount, View } from "nsh";
import { Audio, Captions, Composition } from "supermotion";

function Comp() {
  return (
    <View style={{ width: 640, height: 360 }}>
      <Captions words={[{ text: "hello", startMs: 0, endMs: 100 }]} />
      <Audio src="root.wav" />
    </View>
  );
}

mount(() => <Composition id="c" component={Comp} width={640} height={360} fps={30} durationInFrames={3} />);
"#,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let stepper = step_audio_pass(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(stepper.mix_clips().len(), 1);
        assert!(stepper.captions.is_empty(), "{:?}", stepper.captions);
    }

    #[test]
    fn audio_prepass_skips_lottie_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("lottie-audio.tsx");
        std::fs::write(
            &entry,
            r#"
import { mount, View } from "nsh";
import { Audio, Composition, Lottie } from "supermotion";

const animation = {
  v: "5.7.4", fr: 30, ip: 0, op: 6, w: 64, h: 64, ddd: 0, assets: [], markers: [],
  layers: [{
    ddd: 0, ind: 1, ty: 4, nm: "Dot", sr: 1, ip: 0, op: 6, st: 0, bm: 0,
    ks: { o: { a: 0, k: 100 }, r: { a: 0, k: 0 }, p: { a: 0, k: [32, 32] }, a: { a: 0, k: [0, 0] }, s: { a: 0, k: [100, 100] } },
    shapes: [{ ty: "gr", it: [
      { ty: "el", p: { a: 0, k: [0, 0] }, s: { a: 0, k: [20, 20] }, d: 1 },
      { ty: "fl", c: { a: 0, k: [1, 1, 1] }, o: { a: 0, k: 100 }, r: 1 },
      { ty: "tr", p: { a: 0, k: [0, 0] }, a: { a: 0, k: [0, 0] }, s: { a: 0, k: [100, 100] }, r: { a: 0, k: 0 }, o: { a: 0, k: 100 }, sk: { a: 0, k: 0 }, sa: { a: 0, k: 0 } }
    ] }],
  }],
};

function Comp() {
  return (
    <View style={{ width: 64, height: 64 }}>
      <Lottie data={animation} />
      <Audio src="root.wav" />
    </View>
  );
}

mount(() => <Composition id="c" component={Comp} width={64} height={64} fps={30} durationInFrames={6} />);
"#,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let stepper = step_audio_pass(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(stepper.mix_clips().len(), 1);
        assert_eq!(stepper.lottie.parse_count(), 0, "does not parse Lottie animations during audio pre-pass");
    }

    #[test]
    fn frame_rates_become_exact_rationals() {
        assert_eq!(fps_from_f64(30.0).unwrap().as_arg(), "30/1");
        assert_eq!(fps_from_f64(23.976).unwrap().as_arg(), "24000/1001");
        assert_eq!(fps_from_f64(29.97).unwrap().as_arg(), "30000/1001");
        assert_eq!(fps_from_f64(12.5).unwrap().as_arg(), "12500/1000");
        assert!(fps_from_f64(0.0).is_err());
        assert!(fps_from_f64(f64::NAN).is_err());
    }

    fn videos(dir: &Path) -> VideoFrames {
        VideoFrames::new(assets_at(dir), DecoderKill::default())
    }

    #[test]
    fn audio_clips_map_into_the_rendered_range() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tone.wav"), b"not audio").unwrap();
        let clip = |start_s, end_s, trim_start_s, trim_end_s| crate::AudioClip {
            src: "tone.wav".into(),
            start_s,
            end_s,
            trim_start_s,
            trim_end_s,
            volume: 0.5,
            envelope: Vec::new(),
            looped: false,
            from_video: false,
            pan: 0.0,
            playback_rate: 1.0,
            pitch_semitones: 0.0,
            lowpass_hz: None,
            highpass_hz: None,
            effects: None,
        };

        let shifted = audio_inputs(
            &[clip(1.0, Some(2.0), 0.25, Some(1.25))],
            &assets_at(dir.path()),
            &mut videos(dir.path()),
            1.5,
            1.0,
        )
        .unwrap();
        assert_eq!(shifted.len(), 1);
        assert_eq!(shifted[0].start_s, 0.0);
        assert_eq!(shifted[0].trim_start_s, 0.75);
        assert_eq!(shifted[0].trim_end_s, Some(1.25));

        let inside = audio_inputs(
            &[clip(2.0, Some(2.5), 0.25, None)],
            &assets_at(dir.path()),
            &mut videos(dir.path()),
            1.5,
            1.0,
        )
        .unwrap();
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].start_s, 0.5);
        assert_eq!(inside[0].trim_start_s, 0.25);
        assert_eq!(inside[0].trim_end_s, Some(0.75));

        let faded = crate::AudioClip { envelope: vec![(0.0, 0.0), (2.0, 1.0)], ..clip(1.0, Some(3.0), 0.0, None) };
        let cut = audio_inputs(&[faded], &assets_at(dir.path()), &mut videos(dir.path()), 1.5, 1.0).unwrap();
        assert_eq!(cut[0].start_s, 0.0);
        assert_eq!(cut[0].trim_start_s, 0.5);
        assert_eq!(cut[0].envelope, [(0.0, 0.25), (1.5, 1.0)]);
        assert!(!cut[0].looped);

        let looped = crate::AudioClip { looped: true, ..clip(1.0, Some(3.0), 0.25, Some(0.75)) };
        let cut = audio_inputs(&[looped], &assets_at(dir.path()), &mut videos(dir.path()), 1.5, 1.0).unwrap();
        assert_eq!(cut[0].start_s, 0.0);
        assert_eq!(cut[0].trim_start_s, 0.25, "a loop keeps its trim: the cut is an offset into the loop");
        assert_eq!(cut[0].trim_end_s, Some(0.75));
        assert_eq!(cut[0].loop_offset_s, 0.5);
        assert_eq!(cut[0].loop_length_s, Some(1.5));
        assert!(cut[0].looped);

        let open = crate::AudioClip { looped: true, ..clip(2.0, Some(2.5), 0.25, None) };
        let inside = audio_inputs(&[open], &assets_at(dir.path()), &mut videos(dir.path()), 1.5, 1.0).unwrap();
        assert_eq!(inside[0].start_s, 0.5);
        assert_eq!(inside[0].loop_offset_s, 0.0);
        assert_eq!(inside[0].loop_length_s, Some(0.5));
        assert_eq!(inside[0].trim_end_s, None);

        let outside = audio_inputs(
            &[clip(0.0, Some(1.0), 0.0, None), clip(3.0, Some(4.0), 0.0, None), clip(4.0, None, 0.0, None)],
            &assets_at(dir.path()),
            &mut videos(dir.path()),
            1.5,
            1.0,
        )
        .unwrap();
        assert!(outside.is_empty(), "{outside:?}");
    }

    #[test]
    fn a_playback_rate_stretches_the_source_span_it_maps() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tone.wav"), b"not audio").unwrap();
        let clip = crate::AudioClip {
            src: "tone.wav".into(),
            start_s: 1.0,
            end_s: Some(3.0),
            trim_start_s: 0.0,
            trim_end_s: None,
            volume: 1.0,
            envelope: Vec::new(),
            looped: false,
            from_video: false,
            pan: 0.0,
            playback_rate: 2.0,
            pitch_semitones: 0.0,
            lowpass_hz: None,
            highpass_hz: None,
            effects: None,
        };
        let whole =
            audio_inputs(std::slice::from_ref(&clip), &assets_at(dir.path()), &mut videos(dir.path()), 0.0, 10.0)
                .unwrap();
        assert_eq!(
            (whole[0].start_s, whole[0].trim_end_s),
            (1.0, Some(4.0)),
            "two timeline seconds are four source seconds"
        );
        assert_eq!(whole[0].playback_rate, 2.0);
        let cut = audio_inputs(&[clip], &assets_at(dir.path()), &mut videos(dir.path()), 1.5, 10.0).unwrap();
        assert_eq!((cut[0].start_s, cut[0].trim_start_s), (0.0, 1.0), "half a timeline second is one source second");
        assert_eq!(cut[0].trim_end_s, Some(4.0));
    }

    #[test]
    fn an_envelope_starts_where_the_range_does() {
        let points = [(0.0, 0.0), (2.0, 1.0), (3.0, 0.0)];
        assert_eq!(envelope_from(&points, 0.0), points);
        assert_eq!(envelope_from(&points, 1.0), [(0.0, 0.5), (1.0, 1.0), (2.0, 0.0)]);
        assert_eq!(envelope_from(&points, 2.5), [(0.0, 0.5), (0.5, 0.0)]);
        assert_eq!(envelope_from(&points, 4.0), [(0.0, 0.0)]);
    }

    #[test]
    fn a_cut_envelope_has_no_point_closer_than_a_tenth_of_a_millisecond() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tone.wav"), b"not audio").unwrap();
        let envelope: Vec<(f64, f64)> =
            (0..48).map(|frame| (f64::from(frame) / 24.0, f64::from(frame % 7) / 6.0)).collect();
        for range_frame in [8, 11, 13, 26, 29, 32] {
            let clip = crate::AudioClip {
                src: "tone.wav".into(),
                start_s: 1.0 / 24.0,
                end_s: None,
                trim_start_s: 0.0,
                trim_end_s: None,
                volume: 1.0,
                envelope: envelope.clone(),
                looped: false,
                from_video: false,
                pan: 0.0,
                playback_rate: 1.0,
                pitch_semitones: 0.0,
                lowpass_hz: None,
                highpass_hz: None,
                effects: None,
            };
            let inputs = audio_inputs(
                &[clip],
                &assets_at(dir.path()),
                &mut videos(dir.path()),
                f64::from(range_frame) / 24.0,
                10.0,
            )
            .unwrap();
            let points = &inputs[0].envelope;
            assert_eq!(points[0].0, 0.0, "range {range_frame}: {points:?}");
            for pair in points.windows(2) {
                assert!(pair[1].0 - pair[0].0 >= 1e-4, "range {range_frame}: {points:?}");
            }
        }
    }

    #[test]
    fn a_painter_treats_a_stopped_pump_as_a_consequence() {
        let (pump, jobs) = mpsc::sync_channel(1);
        drop(jobs);
        let queue = ChunkScheduler::new(1, 1, 1, 1, 1);
        queue
            .push(
                0,
                Task::Duplicate { sink: Arc::new(Sink::pump(pump)), index: 3 },
                false,
                &FailureSlot::default(),
                &Cancel::new(),
            )
            .unwrap();
        queue.close();
        let result = paint(queue, 0, painter_shared(), false);
        assert!(result.is_ok(), "the pump records the encoder failure: {result:?}");
    }

    #[test]
    fn a_painter_leaving_a_stopped_pump_releases_painters_that_cannot_take_the_queued_gpu_frames() {
        let (pump, jobs) = mpsc::sync_channel(1);
        drop(jobs);
        let sink = Arc::new(Sink::pump(pump));
        let queue = ChunkScheduler::new(1, 2, 2, 2, 2);
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let list = DisplayList::new(nsh_scene::display::Size::new(64.0, 64.0), 1.0, nsh_scene::display::Rgba::BLACK);
        queue.push(0, Task::Duplicate { sink: Arc::clone(&sink), index: 0 }, false, &failures, &cancel).unwrap();
        queue
            .push(0, Task::Paint { sink, index: 1, key: [0; 32], list, on_gpu: true }, false, &failures, &cancel)
            .unwrap();
        queue.close();
        paint(Arc::clone(&queue), 0, painter_shared(), true).unwrap();
        let (exited, outcome) = mpsc::channel();
        let (work, shared) = (Arc::clone(&queue), painter_shared());
        let cpu_painter = thread::spawn(move || {
            let _ = exited.send(paint(work, 1, shared, false).is_ok());
        });
        let outcome = outcome.recv_timeout(Duration::from_secs(5));
        queue.abort();
        cpu_painter.join().unwrap();
        assert_eq!(outcome, Ok(true), "the CPU painter waits for a GPU frame that no painter is left to take");
    }

    fn painter_shared() -> LaneShared {
        LaneShared {
            events: mpsc::channel().0,
            failures: FailureSlot::default(),
            assets: assets_at(&PathBuf::new()),
            fonts: Arc::new(FontRegistry::new(false)),
            gpu: nsh_render::Gpu::lazy(),
            images: ImageStore::default(),
            shared_caches: None,
            layout: FrameLayout::Rgba,
            pool: BufferPool::default(),
            cache: None,
            profiler: Arc::default(),
            cancel: Cancel::new(),
            segments: None,
            hashes: false,
            flatten: false,
            opaque: false,
            #[cfg(target_os = "linux")]
            renderer: Renderer::Auto,
            #[cfg(target_os = "linux")]
            direct_nvenc: true,
            #[cfg(target_os = "macos")]
            apple_pool: Arc::default(),
        }
    }

    #[test]
    fn verbatim_prefixes_are_dropped_for_ffmpeg() {
        assert_eq!(verbatim_text(r"\\?\C:\clips\a.wav").as_deref(), Some(r"C:\clips\a.wav"));
        assert_eq!(verbatim_text(r"\\?\UNC\server\share\a.wav").as_deref(), Some(r"\\server\share\a.wav"));
        assert_eq!(verbatim_text(r"C:\clips\a.wav"), None);
    }

    #[test]
    fn the_partial_video_is_named_for_this_process_and_skips_taken_names() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("demo.mp4");
        let pid = std::process::id();
        let first = partial_path(&output).unwrap();
        assert_eq!(first, dir.path().join(format!("demo.partial-{pid}.mp4")));
        assert!(first.is_file(), "the name is reserved on disk");
        assert_eq!(partial_path(&output).unwrap(), dir.path().join(format!("demo.partial-{pid}-1.mp4")));
    }

    #[test]
    fn ranges_validate_their_order() {
        assert!(FrameRange::new(5, 4).is_err());
        assert_eq!(FrameRange::new(5, 5).unwrap().count(), 1);
        assert_eq!(FrameRange::new(0, 9).unwrap().count(), 10);
    }

    #[test]
    fn a_render_that_leaves_nothing_out_names_nothing() {
        assert!(left_out(|_| 0).is_empty());
    }

    #[test]
    fn what_a_render_leaves_out_is_named_in_the_fixed_order() {
        let out = left_out(|kind| match kind {
            "GpuView" => 2,
            "Component" => 1,
            "Navigation header" => 0,
            _ => 0,
        });
        assert_eq!(out, vec![("Component".to_owned(), 1), ("GpuView".to_owned(), 2)]);
    }

    #[test]
    fn has_new_image_sees_an_image_nested_in_a_transition_picture() {
        use nsh_core::shader::Shader;
        use nsh_scene::display::{AxisPosition, ImageFit, ImageItem, Radii, Rect, Rgba, ShaderItem, Size};
        let image = DisplayItem::Image(Box::new(ImageItem {
            rect: Rect::new(0.0, 0.0, 64.0, 48.0),
            radii: Radii::uniform(0.0),
            key: Arc::from("picture-key"),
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
        }));
        let mut before = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::TRANSPARENT);
        before.push(image);
        let item = ShaderItem {
            shader: Shader::compile("fn shade(uv: vec2f) -> vec4f { return vec4f(1.0); }").expect("compiles"),
            words: Arc::from(Vec::new()),
            size: Size::new(64.0, 48.0),
            scale: 1.0,
            time_s: 0.0,
            progress: 0.5,
            overflow: 0.0,
            render_scale: 1.0,
            role: nsh_core::shader::ShaderRole::Transition,
            from: Some(Arc::new(before)),
            clear: Rgba::TRANSPARENT,
        };
        let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::TRANSPARENT);
        list.push(DisplayItem::SaveLayerShader { item: Box::new(item) });
        list.push(DisplayItem::RestoreLayer);
        let mut seen = FxHashSet::default();
        assert!(has_new_image(&list, &mut seen), "the clip in the 'from' picture is new");
        assert!(!has_new_image(&list, &mut seen), "its key is kept after the first frame");
    }

    #[test]
    fn a_sequence_writes_the_frames_whose_index_is_a_multiple_of_every() {
        let range = FrameRange::new(30, 59).expect("a range");
        assert_eq!(painted_frames(range, 1), 30);
        assert_eq!(painted_frames(range, 10), 3);
        assert_eq!(painted_frames(FrameRange::new(31, 39).expect("a range"), 10), 0);
        assert_eq!(painted_frames(FrameRange::new(31, 40).expect("a range"), 10), 1);
    }

    #[test]
    fn a_draft_scale_keeps_both_sides_even() {
        for (width, height) in
            [(270, 480), (480, 270), (135, 240), (302, 538), (1080, 1350), (1920, 1080), (1280, 720), (1080, 1920)]
        {
            let scale = even_scale(width, height, 0.5);
            assert_eq!((width as f32 * scale).round() as u32 % 2, 0, "{width}x{height}");
            assert_eq!((height as f32 * scale).round() as u32 % 2, 0, "{width}x{height}");
            assert!((scale - 0.5).abs() < 0.01, "{width}x{height}: {scale}");
        }
    }

    #[test]
    fn a_render_says_once_why_its_script_ran_on_one_worker() {
        crate::app_log::print_to_stderr();
        let warnings = |body: &str| {
            let dir = tempfile::tempdir().unwrap();
            let entry = dir.path().join("video.tsx");
            let source = format!(
                r#"import {{ mount, View }} from "nsh";
import {{ Composition, useCurrentFrame }} from "supermotion";
let seen = 0;
function Scene() {{
  const frame = useCurrentFrame();
  return <View style={{{{ width: {body}, height: 10 }}}} />;
}}
mount(() => <Composition id="main" width={{64}} height={{64}} fps={{30}} durationInFrames={{96}} component={{Scene}} />);
"#
            );
            std::fs::write(&entry, source).unwrap();
            let bundle = Arc::new(
                crate::bundle::compile_with(&entry, &CompileOptions { studio: true, ..CompileOptions::default() })
                    .expect("bundle compiles"),
            );
            let mut job = RenderJob::new(&entry, dir.path().join("out.mp4"));
            job.null_encoder = true;
            job.renderer = Renderer::Cpu;
            let summary = render_with_bundle(&job, bundle, false, |_| {}).expect("render succeeds");
            summary.warnings.into_iter().filter(|warning| warning.contains("one worker")).collect::<Vec<_>>()
        };
        if std::thread::available_parallelism().map_or(1, usize::from) >= 4 {
            assert_eq!(
                warnings("(seen += frame())"),
                [
                    "the scene's script ran on one worker: an inner function writes to `seen`, which is declared outside it"
                ]
            );
        }
        assert!(warnings("frame() + seen").is_empty());
    }

    #[test]
    fn render_and_still_warn_on_unknown_props() {
        crate::app_log::print_to_stderr();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let entry = dir.path().join("video.tsx");
        std::fs::write(
            &entry,
            r#"import { mount } from "nsh";
import { Composition, LowerThird } from "supermotion";

function Scene() {
  return <LowerThird name="Ada" titel="Hi" />;
}

mount(() => <Composition id="main" width={320} height={180} fps={30} durationInFrames={2} component={Scene} />);
"#,
        )
        .unwrap();
        let bundle = Arc::new(crate::bundle::compile(&entry).expect("bundle compiles"));
        let expected = "MOTION_E008 video.tsx:5:33: <LowerThird> has no prop `titel`; did you mean `title`? (props: durationInFrames, name, side, style, theme, title)";
        assert_eq!(crate::unknown_props::warnings_for_bundle(&bundle), [expected]);

        let mut job = RenderJob::new(&entry, dir.path().join("out.mp4"));
        job.null_encoder = true;
        job.renderer = Renderer::Cpu;
        let summary = render_with_bundle(&job, Arc::clone(&bundle), false, |_| {}).expect("render succeeds");
        assert!(summary.warnings.iter().any(|warning| warning == expected), "{:?}", summary.warnings);

        let still_warnings = crate::app_log::Warnings::collect();
        let captures = render_stills(
            StillSessionConfig {
                entry,
                bundle: Some(bundle),
                composition: None,
                scale: 1.0,
                fps: None,
                props: None,
                motion_blur: None,
                system_fonts: false,
                cancel: Cancel::new(),
                delay_timeout: DriverOptions::default().delay_timeout,
                extensions: Extensions::default(),
                renderer: Renderer::Cpu,
                allow_software_gpu: false,
                allow_slow_cpu: false,
                interactive_cpu_prompt: false,
                studio: None,
                initial_frame: None,
                crop: None,
            },
            &[StillTarget {
                frame: 0,
                output: dir.path().join("still.png"),
                format: ImageFormat::Png,
                crop: None,
                scope: None,
                capture_list: false,
            }],
        )
        .expect("render_stills succeeds");
        assert_eq!(captures.len(), 1);
        let captured = still_warnings.take();
        assert!(captured.iter().any(|warning| warning == expected), "{captured:?}");
    }

    #[test]
    fn a_crop_must_fit_inside_the_frame() {
        let size = FrameSize::new(64, 36);
        assert!(check_crop(Crop::new(0, 0, 64, 36), size).is_ok());
        assert!(check_crop(Crop::new(60, 0, 5, 1), size).is_err());
        assert!(check_crop(Crop::new(0, 0, 0, 1), size).is_err());
    }

    #[test]
    fn silent_bundle_lacks_audio_marker_while_conditional_late_audio_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let silent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx");
        let silent_bundle = crate::bundle::compile(&silent).unwrap();
        assert!(!bundle_may_emit_audio(&silent_bundle), "silent composition tree-shakes audio helper");

        let late_entry = dir.path().join("late-audio.tsx");
        std::fs::write(dir.path().join("tone.wav"), b"not audio").unwrap();
        std::fs::write(
            &late_entry,
            r##"import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition, useCurrentFrame } from "supermotion";

function Late() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      {frame() >= 10 ? <Audio src="tone.wav" /> : null}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="late" width={64} height={64} fps={30} durationInFrames={12} component={Late} />);
"##,
        )
        .unwrap();
        let late_bundle = crate::bundle::compile(&late_entry).unwrap();
        assert!(bundle_may_emit_audio(&late_bundle), "conditional late audio retains audio helper");
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&late_bundle, pass, &Cancel::new()).expect("collects late audio");
        assert_eq!(clips.len(), 1);
    }

    #[test]
    fn audio_placed_from_a_bake_event_is_mixed_in_sweep_and_lite_modes() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("bake-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence, useBake } from "supermotion";

function Scene() {
  const pile = useBake("pile");
  return (
    <AbsoluteFill>
      {pile.events({ kind: "end" }).map((event) => (
        <Sequence from={event.frame}>
          <Audio src="hit.wav" />
        </Sequence>
      ))}
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="bake-audio" width={64} height={64} fps={30} durationInFrames={12} component={Scene}
    bakes={{ pile: { kind: "lines", tag: "audio", count: 1, step: [0, 0, 0] } }} />
));
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(bundle_needs_clock_for_audio(&bundle), "a bundle that reads a bake is never only swept");
        let pass = || AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        for mode in [AudioStepMode::Sweep, AudioStepMode::Lite { advance_clock: false, track_animations: false }] {
            let audio = step_audio_pass_with_engine(
                &bundle,
                pass(),
                SharedFonts::lazy(false),
                nsh_core::ApproxTextEngine,
                mode,
                || false,
            )
            .expect("the pre-pass");
            let clips = audio.mix_clips();
            assert_eq!(clips.len(), 1);
            assert_eq!(clips[0].clip.src, "hit.wav");
            assert!((clips[0].clip.start_s - 11.0 / 30.0).abs() < 1e-9, "{}", clips[0].clip.start_s);
        }
    }

    #[test]
    fn null_encoder_and_timings_profile_without_creating_output_or_encoding() {
        let dir = tempfile::tempdir().unwrap();
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx");
        let output = dir.path().join("should-not-exist.mp4");
        let timings = dir.path().join("reports/timings.json");

        let mut job = RenderJob::new(&entry, &output);
        job.null_encoder = true;
        job.timings = Some(timings.clone());
        let summary = render(&job, |_| {}).expect("null encoder render succeeds");
        assert!(!output.exists(), "null encoder writes no output video");
        assert_eq!(summary.frames, 12);
        assert_eq!(summary.painted + summary.deduped, 12);

        let report: Value = serde_json::from_str(&std::fs::read_to_string(&timings).unwrap()).unwrap();
        assert_eq!(report["audio_ms"].as_f64(), Some(0.0));
        assert_eq!(report["audio_prepass_ms"].as_f64(), Some(0.0));
        assert_eq!(report["encode_ms"].as_f64(), Some(0.0));
        assert_eq!(report["frames"].as_u64(), Some(12));
        assert_eq!(report["width"].as_u64(), Some(320));
        assert_eq!(report["height"].as_u64(), Some(180));
        assert_eq!(report["segments"].as_u64(), Some(1));
        assert_eq!(report["renderer_used"].as_str(), Some("cpu"));
        assert_eq!(report["encoder_used"].as_str(), Some("null"));
        assert_eq!(report["size_bytes"].as_u64(), Some(0));
        assert!(report["warnings"].is_array(), "{report}");
        for key in ["bundle_ms", "step_ms", "paint_ms", "total_ms", "fps", "held_frames", "cache_hits", "vram_bytes"] {
            assert!(report.get(key).is_some_and(Value::is_number), "missing numeric {key}: {report}");
        }
        assert!(report["gpu_adapter"].is_null(), "cpu-only render records null gpu_adapter: {report}");
        assert!(report["gpu_device_type"].is_null(), "{report}");
        assert!(report["gpu_backend"].is_null(), "{report}");
        assert_eq!(summary.renderer_used, "cpu");
        assert_eq!(summary.encoder_used.as_deref(), Some("null"));
        assert_eq!(summary.size_bytes, 0);
    }

    #[test]
    fn null_encoder_skips_audio_prepass_even_when_bundle_has_audio() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("with-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { Audio, Composition } from "supermotion";

function Comp() {
  return (
    <View style={{ width: 64, height: 64 }}>
      <Audio src="missing.wav" />
    </View>
  );
}

mount(() => <Composition id="a" width={64} height={64} fps={30} durationInFrames={6} component={Comp} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(should_run_audio_pass(true, false, false, &bundle));
        assert!(!should_run_audio_pass(true, false, true, &bundle));
        assert!(!should_run_audio_pass(true, true, false, &bundle));
        assert!(!should_run_audio_pass(false, false, false, &bundle));

        let timings = dir.path().join("timings.json");
        let mut job = RenderJob::new(&entry, dir.path().join("out.mp4"));
        job.null_encoder = true;
        job.timings = Some(timings.clone());
        let summary = render(&job, |_| {}).expect("null encoder skips audio pre-pass");
        assert_eq!(summary.frames, 6);
        let report: Value = serde_json::from_str(&std::fs::read_to_string(&timings).unwrap()).unwrap();
        assert_eq!(report["audio_prepass_ms"].as_f64(), Some(0.0));
    }

    #[test]
    fn gpu_render_timings_record_adapter_name_type_and_backend() {
        if gpu_ready().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx");
        let output = dir.path().join("gpu-timings.mp4");
        let timings = dir.path().join("gpu-timings.json");

        let mut job = RenderJob::new(&entry, &output);
        job.renderer = Renderer::Gpu;
        job.null_encoder = true;
        job.timings = Some(timings.clone());
        render(&job, |_| {}).expect("gpu null encoder render succeeds");

        let report: Value = serde_json::from_str(&std::fs::read_to_string(&timings).unwrap()).unwrap();
        assert!(report["gpu_adapter"].as_str().is_some_and(|name| !name.is_empty()), "{report}");
        assert!(
            matches!(report["gpu_device_type"].as_str(), Some("discrete" | "integrated" | "virtual" | "cpu" | "other")),
            "{report}"
        );
        assert!(
            matches!(report["gpu_backend"].as_str(), Some("vulkan" | "metal" | "dx12" | "gl" | "webgpu" | "noop")),
            "{report}"
        );
    }

    #[test]
    fn cpu_gpu_adapter_warning_flags_software_rasterizer_only() {
        let llvmpipe = nsh_render::GpuAdapterInfo {
            name: "llvmpipe (LLVM 15.0.7, 256 bits)".to_owned(),
            device_type: "cpu",
            backend: "vulkan",
            is_cpu: true,
        };
        let warning = cpu_gpu_adapter_warning(&llvmpipe).expect("warns on CPU rasterizer");
        assert!(warning.contains("llvmpipe"), "{warning}");
        assert!(warning.contains("vulkan"), "{warning}");
        assert!(warning.contains("--renderer gpu"), "{warning}");

        let t4 = nsh_render::GpuAdapterInfo {
            name: "Tesla T4".to_owned(),
            device_type: "discrete",
            backend: "vulkan",
            is_cpu: false,
        };
        assert_eq!(cpu_gpu_adapter_warning(&t4), None);
    }

    #[test]
    fn gpu_adapter_rejection_respects_allow_software_gpu() {
        let llvmpipe = nsh_render::GpuAdapterInfo {
            name: "llvmpipe".to_owned(),
            device_type: "cpu",
            backend: "vulkan",
            is_cpu: true,
        };
        let err = check_gpu_adapter(llvmpipe.clone(), false).unwrap_err().to_string();
        assert!(err.contains("--allow-software-gpu"), "{err}");
        assert!(check_gpu_adapter(llvmpipe, true).is_ok());

        let warned = AtomicBool::new(false);
        let probe_err = Err(Error::engine("no vulkan device"));
        assert!(!select_auto_gpu(&probe_err, false, &warned).unwrap());
        assert!(warned.load(Ordering::Acquire));
    }

    #[test]
    fn segments_exceed_cores_warning_flags_explicit_oversubscription() {
        let warning = segments_exceed_cores_warning(Segments::Count(12), 12, 2, 2)
            .expect("warns when explicit segments exceed cores");
        assert!(warning.contains("--segments 12"), "{warning}");
        assert!(warning.contains("2 available CPU core(s)"), "{warning}");
        assert!(warning.contains("at most 2 encoder(s)"), "{warning}");

        assert_eq!(segments_exceed_cores_warning(Segments::Count(2), 2, 2, 2), None);
        assert_eq!(segments_exceed_cores_warning(Segments::Count(12), 1, 1, 2), None);
        assert_eq!(segments_exceed_cores_warning(Segments::Auto, 12, 2, 2), None);
        assert_eq!(segments_exceed_cores_warning(Segments::Off, 1, 1, 2), None);
    }

    #[test]
    fn segment_cache_keys_are_deterministic_and_cover_all_inputs() {
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx");
        let bundle_a = crate::bundle::compile(&entry).unwrap();
        let bundle_b = crate::bundle::compile(&entry).unwrap();
        let bytes_a = deterministic_bundle_bytes(&bundle_a);
        let bytes_b = deterministic_bundle_bytes(&bundle_b);
        assert_eq!(bytes_a, bytes_b, "separate compilations normalize scratch dir differences");

        let enc = Encoding::default();
        let fp = [9u8; 32];
        let base = SegmentKeyParams {
            bundle_bytes: &bytes_a,
            props_json: br#"{"a":1,"b":2}"#,
            studio_json: b"null",
            composition_id: "comp",
            width: 1280,
            height: 720,
            scale: 1.0,
            fps: 30.0,
            codec: Codec::H264,
            crf: Some(18),
            bitrate: None,
            pixel_format: PixelFormat::Yuv420p,
            threads: Some(12),
            encoding: &enc,
            alpha_background: false,
            motion_blur: None,
            extension: "mp4",
            font_fingerprint: &fp,
        };
        let key = segment_cache_key(&base, 0, 29);
        assert_eq!(
            key,
            segment_cache_key(&SegmentKeyParams { bundle_bytes: &bytes_b, ..base }, 0, 29),
            "identical inputs across builds produce identical keys"
        );
        assert_ne!(key, segment_cache_key(&base, 30, 59));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { crf: Some(22), ..base }, 0, 29));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { pixel_format: PixelFormat::Yuv444p, ..base }, 0, 29));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { codec: Codec::Hevc, ..base }, 0, 29));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { threads: Some(6), ..base }, 0, 29));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { props_json: br#"{"a":2}"#, ..base }, 0, 29));
        assert_ne!(key, segment_cache_key(&SegmentKeyParams { font_fingerprint: &[3u8; 32], ..base }, 0, 29));

        let mut canonical_a = Vec::new();
        let mut canonical_b = Vec::new();
        write_canonical_json(&serde_json::json!({"b": 2, "a": 1}), &mut canonical_a);
        write_canonical_json(&serde_json::json!({"a": 1, "b": 2}), &mut canonical_b);
        assert_eq!(canonical_a, canonical_b);
    }

    #[test]
    fn the_segment_cache_key_changes_with_the_studio_document() {
        let bytes = deterministic_bundle_bytes(
            &crate::bundle::compile(
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx"),
            )
            .unwrap(),
        );
        let base = SegmentKeyParams {
            bundle_bytes: &bytes,
            props_json: b"null",
            studio_json: b"null",
            composition_id: "animated",
            width: 320,
            height: 180,
            scale: 1.0,
            fps: 30.0,
            codec: Codec::H264,
            crf: None,
            bitrate: None,
            pixel_format: PixelFormat::Yuv420p,
            threads: None,
            encoding: &Encoding::default(),
            alpha_background: false,
            motion_blur: None,
            extension: "mp4",
            font_fingerprint: &[0; 32],
        };
        let plain = segment_cache_key(&base, 0, 11);
        let document = crate::studio_edits::EditDocument::from_value(
            &serde_json::json!({ "layers": [{ "id": "l_1", "kind": "text", "text": "Hi" }] }),
            30.0,
        )
        .unwrap();
        let mut json = Vec::new();
        write_canonical_json(&document.to_value(), &mut json);
        let keyed = segment_cache_key(&SegmentKeyParams { studio_json: &json, ..base }, 0, 11);
        assert_ne!(keyed, plain, "an edited render never reuses a plain segment");
        let mut again = Vec::new();
        write_canonical_json(&document.to_value(), &mut again);
        assert_eq!(keyed, segment_cache_key(&SegmentKeyParams { studio_json: &again, ..base }, 0, 11));
        let moved = crate::studio_edits::EditDocument::from_value(
            &serde_json::json!({ "layers": [{ "id": "l_1", "kind": "text", "text": "Hi", "x": 40 }] }),
            30.0,
        )
        .unwrap();
        let mut moved_json = Vec::new();
        write_canonical_json(&moved.to_value(), &mut moved_json);
        assert_ne!(keyed, segment_cache_key(&SegmentKeyParams { studio_json: &moved_json, ..base }, 0, 11));
    }

    #[test]
    fn segment_cache_reuses_segments_on_hit_and_rebuilds_on_miss() {
        if !ffmpeg_present() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let entry = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/render/animated.tsx");
        let cache_dir = dir.path().join("seg-cache");
        let first_out = dir.path().join("first.mp4");
        let second_out = dir.path().join("second.mp4");
        let third_out = dir.path().join("third.mp4");
        let timings_hit = dir.path().join("timings-hit.json");

        let mut job = RenderJob::new(&entry, &first_out);
        job.hardware = Hardware::Software;
        job.segments = Segments::Count(2);
        job.cache = Some(cache_dir.clone());
        let first_summary = render(&job, |_| {}).expect("initial segmented cached render succeeds");
        assert!(first_out.is_file());
        assert_eq!(first_summary.frames, 12);
        assert!(first_summary.painted > 0);
        let initial_files: Vec<PathBuf> = std::fs::read_dir(&cache_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().and_then(OsStr::to_str) == Some("mp4"))
            .collect();
        assert_eq!(initial_files.len(), 2, "one cached segment file per segment");

        job.output = second_out.clone();
        job.timings = Some(timings_hit.clone());
        let second_summary = render(&job, |_| {}).expect("second segmented cached render hits cache");
        assert!(second_out.is_file());
        assert_eq!(second_summary.frames, 12);
        assert_eq!(second_summary.painted, 0, "cache hit paints zero frames");
        assert_eq!(second_summary.deduped, 0);
        let report: Value = serde_json::from_str(&std::fs::read_to_string(&timings_hit).unwrap()).unwrap();
        assert!(report["cache_hits"].as_u64().unwrap() >= 2, "{report}");

        job.output = third_out.clone();
        job.crf = Some(26);
        job.timings = None;
        let third_summary = render(&job, |_| {}).expect("changed crf invalidates cache and renders");
        assert!(third_out.is_file());
        assert!(third_summary.painted > 0);
        let total_files = std::fs::read_dir(&cache_dir)
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().path().extension().and_then(OsStr::to_str) == Some("mp4"))
            .count();
        assert_eq!(total_files, 4, "miss populates two new cached segments");
    }
}

#[cfg(test)]
mod frame_span_tests {
    use super::*;

    fn span(text: &str) -> FrameSpan {
        text.parse().expect("a span")
    }

    #[test]
    fn spans_resolve_against_the_composition_length_and_rate() {
        let range = |text: &str| span(text).resolve(300, 30.0).map(|range| (range.start, range.end));
        assert_eq!(range("1.5s..4s").expect("resolves"), (45, 120));
        assert_eq!(range("10%..50%").expect("resolves"), (30, 150));
        assert_eq!(range("90..").expect("resolves"), (90, 299));
        assert_eq!(range("90%..").expect("resolves"), (269, 299));
        assert_eq!(range("..end").expect("resolves"), (0, 299));
        assert_eq!(range(" 30 - 59 ").expect("resolves"), (30, 59));
        assert!(range("0-300").is_err(), "a range past the last frame");
        assert!(range("10s..").is_err(), "a time past the end");
        assert!("5-4".parse::<FrameSpan>().is_err(), "a range that ends before it starts");
        assert!("9..3".parse::<FrameSpan>().is_err(), "a range that ends before it starts");
    }
}

#[cfg(test)]
mod plane_tests {
    use super::*;

    #[test]
    fn discard_partial_removes_every_open_partial_and_segment_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("video.partial-1.mp4");
        let segments = dir.path().join(".nsh-segments-x");
        std::fs::write(&file, b"").unwrap();
        std::fs::create_dir(&segments).unwrap();
        std::fs::write(segments.join("segment-000.mp4"), b"x").unwrap();
        let cancel = Cancel::new();
        cancel.open_partial(file.clone());
        cancel.open_partial(segments.clone());
        cancel.discard_partial();
        assert!(!file.exists());
        assert!(!segments.exists());
    }

    #[test]
    fn a_key_is_kept_from_its_second_paint_and_shares_the_frame_after() {
        let output = FrameOutput { cache: Some(Arc::new(Mutex::new(FrameCache::default()))), ..FrameOutput::rgba() };
        let key = [7u8; 32];
        let mut paints = 0;
        let mut paint = || -> Result<Frame, Error> {
            paints += 1;
            Ok(Frame::filled(FrameSize::new(2, 2), [1, 2, 3, 255]))
        };
        let first = cached_frame(&output, key, &mut paint).unwrap();
        let second = cached_frame(&output, key, &mut paint).unwrap();
        let third = cached_frame(&output, key, &mut paint).unwrap();
        assert_eq!(paints, 2);
        assert_eq!(first, third);
        assert_eq!(second, third);
    }

    #[test]
    fn a_frame_seen_once_is_not_held_so_its_buffer_returns_to_the_pool() {
        let pool = BufferPool::default();
        let size = FrameSize::new(2, 2);
        let mut cache = FrameCache::default();
        let buffer = pool.take(size.rgba_len());
        let address = buffer.as_ptr();
        cache.remember([9; 32], Frame::pooled(size, FrameLayout::Rgba, buffer, &pool).unwrap());
        assert!(cache.frames.is_empty());
        let again = pool.take(size.rgba_len());
        assert_eq!(again.as_ptr(), address, "the painted buffer is free again");
    }

    #[test]
    fn a_gpu_blend_to_4_2_0_converts_on_the_gpu_and_never_paints_an_rgba_frame() {
        use nsh_scene::display::{Paint, Rect, Rgba, Size};
        let Ok(mut painter) = Painter::with_gpu() else {
            return;
        };
        let size = FrameSize::new(64, 48);
        let parts: Vec<(DisplayList, u32)> = (0..3)
            .map(|index| {
                let mut list = DisplayList::new(Size::new(64.0, 48.0), 1.0, Rgba::new(10, 20, 30, 255));
                list.push(DisplayItem::FillRect {
                    rect: Rect::new(4.0 + index as f32 * 5.0, 8.0, 20.0, 16.0),
                    paint: Paint::solid(Rgba::new(240, 120, 40, 255)),
                });
                (list, 1 + index)
            })
            .collect();
        let output = FrameOutput { layout: FrameLayout::Yuv420p, ..FrameOutput::rgba() };
        output.pool.give(vec![0; size.pixel_count() * 3 / 2]);
        output.pool.give(vec![0xAB; size.rgba_len()]);
        let frame = blend(
            &mut painter,
            &mut BlurBuffers::default(),
            &parts,
            6,
            &output,
            #[cfg(target_os = "linux")]
            None,
        )
        .expect("a GPU blend");
        assert!(output.pool.take(size.rgba_len()).iter().all(|byte| *byte == 0xAB), "no RGBA frame was painted");
        let mut straight = vec![0; size.rgba_len()];
        painter.paint_blended(&parts, 6, &mut straight).expect("an RGBA GPU blend");
        let mut expected = vec![0; size.pixel_count() * 3 / 2];
        yuv420p_from_straight(&straight, 64, 48, &mut expected).expect("a CPU conversion");
        assert!(frame.data() == expected.as_slice(), "the GPU frame is the conversion of the RGBA blend");
    }

    #[test]
    fn a_software_encode_takes_planar_yuv_and_videotoolbox_takes_nv12() {
        assert_eq!(yuv_layout(Codec::H264, Hardware::Software), FrameLayout::Yuv420p);
        assert_eq!(yuv_layout(Codec::Vp9, Hardware::Auto), FrameLayout::Yuv420p);
        assert_eq!(yuv_layout(Codec::Hevc, Hardware::VideoToolbox), FrameLayout::Nv12);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn frame_hashes_never_selects_420v_zero_copy_pool() {
        let size = FrameSize::new(64, 48);
        let bgra = nsh_media::ApplePixelPool::new(size).expect("32BGRA pool");
        let nv12 = nsh_media::ApplePixelPool::new_420v(size).expect("420v pool");

        let with_hashes = choose_zero_copy_pool(
            false,
            false,
            true,
            FrameLayout::Rgba,
            || Some(bgra.clone()),
            || panic!("frame_hashes must never select the 420v pool"),
        );
        assert!(with_hashes.is_some_and(|pool| !pool.is_420v()));

        let with_hashes_nv12 = choose_zero_copy_pool(
            false,
            false,
            true,
            FrameLayout::Nv12,
            || Some(bgra.clone()),
            || panic!("frame_hashes must never select the 420v pool"),
        );
        assert!(with_hashes_nv12.is_none());

        let without_hashes_rgba =
            choose_zero_copy_pool(false, false, false, FrameLayout::Rgba, || Some(bgra.clone()), || Some(nv12.clone()));
        assert!(without_hashes_rgba.is_some_and(|pool| pool.is_420v()));

        let without_hashes_nv12 =
            choose_zero_copy_pool(false, false, false, FrameLayout::Nv12, || Some(bgra.clone()), || Some(nv12.clone()));
        assert!(without_hashes_nv12.is_some_and(|pool| pool.is_420v()));

        let fallback_bgra =
            choose_zero_copy_pool(false, false, false, FrameLayout::Rgba, || Some(bgra.clone()), || None);
        assert!(fallback_bgra.is_some_and(|pool| !pool.is_420v()));

        assert!(
            choose_zero_copy_pool(true, false, false, FrameLayout::Rgba, || Some(bgra.clone()), || Some(nv12.clone()))
                .is_none()
        );
        assert!(
            choose_zero_copy_pool(false, true, false, FrameLayout::Rgba, || Some(bgra.clone()), || Some(nv12.clone()))
                .is_none()
        );
    }

    #[test]
    fn segment_window_and_threads_cap_parallel_encoder_oversubscription() {
        assert_eq!(super::segment_window(Segments::Off, 1, 8, 16), 1);
        assert_eq!(super::segment_window(Segments::Count(12), 12, 2, 1), 1);
        assert_eq!(super::segment_window(Segments::Count(12), 12, 2, 2), 1);
        assert_eq!(super::segment_window(Segments::Auto, 12, 2, 2), 1);
        assert_eq!(super::segment_window(Segments::Count(12), 12, 2, 3), 2);
        assert_eq!(super::segment_window(Segments::Count(2), 2, 8, 16), 2);
        assert_eq!(super::segment_window(Segments::Count(4), 4, 8, 16), 4);
        assert_eq!(super::segment_window(Segments::Count(16), 16, 8, 16), 4);
        assert_eq!(super::segment_window(Segments::Auto, 15, 8, 16), 4);
        assert_eq!(super::segment_window(Segments::Auto, 2, 8, 16), 2);
        assert_eq!(super::segment_window(Segments::Auto, 15, 1, 16), 1);
        assert_eq!(super::segment_window(Segments::Auto, 15, 8, 24), 6);
        assert_eq!(super::segment_window(Segments::Count(16), 16, 8, 24), 6);
        assert_eq!(super::segment_window(Segments::Auto, 15, 8, 32), 8);
        assert_eq!(super::segment_window(Segments::Auto, 15, 8, 48), 8);
        assert_eq!(super::segment_window(Segments::Count(16), 16, 8, 48), 8);
        assert_eq!(super::segment_threads(1, 2), None);
        assert_eq!(super::segment_threads(1, 16), None);
        assert_eq!(super::segment_threads(2, 16), Some(12));
        assert_eq!(super::segment_threads(4, 16), Some(6));
        assert_eq!(super::segment_threads(4, 4), Some(2));
    }

    fn unread_frame(pool: &BufferPool, index: u8, fails: bool) -> Frame {
        Frame::unread(FrameSize::new(4, 2), FrameLayout::Yuv420p, pool, move |out| {
            out.fill(index);
            if fails { Err("the device is lost".to_owned()) } else { Ok(()) }
        })
        .unwrap()
    }

    #[test]
    fn the_pump_reads_unread_frames_in_order_and_stops_at_a_failed_read() {
        let pool = BufferPool::default();
        let (jobs, queued) = mpsc::channel();
        for index in [2u8, 0, 3, 1] {
            let kind = FrameKind::Paint(unread_frame(&pool, index, index == 3));
            jobs.send(FrameJob { index: u32::from(index), kind, _in_flight: None }).unwrap();
        }
        drop(jobs);
        let mut written = Vec::new();
        let error = drain_ordered_frames(queued, 0, 5, &Cancel::new(), false, |index, frame, _| {
            written.push((index, frame.data().to_vec()));
            Ok(())
        })
        .expect_err("frame 3 cannot be read");
        assert_eq!(written, [(0, vec![0; 12]), (1, vec![1; 12]), (2, vec![2; 12])]);
        assert!(error.to_string().contains("the device is lost"), "{error}");
    }

    #[test]
    fn a_painter_leaves_one_frame_unread_and_reads_the_ones_before_it() {
        let pool = BufferPool::default();
        let frames: Vec<Frame> = (0..3).map(|index| unread_frame(&pool, index, false)).collect();
        let mut unread = VecDeque::new();
        let mut left = Vec::new();
        for frame in &frames {
            unread.push_back(frame.clone());
            read_oldest_frames(&mut unread, &Profiler::default()).unwrap();
            left.push(frames.iter().map(Frame::is_unread).collect::<Vec<bool>>());
        }
        assert_eq!(left, [[true, true, true], [false, true, true], [false, false, true]]);
        unread.push_front(unread_frame(&pool, 9, true));
        assert!(read_oldest_frames(&mut unread, &Profiler::default()).is_err(), "a failed read stops the painter");
    }

    #[test]
    fn pump_frames_aborts_empty_segment_when_failure_flag_is_set() {
        if !nsh_media::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("seg.mp4");
        let mut config = EncoderConfig::new(&output, FrameSize::new(64, 64), Fps::new(30, 1), 146, Codec::H264);
        config.hardware = Hardware::Software;
        config.backend = Backend::Ffmpeg;
        config.input = FrameLayout::Yuv420p;
        config.frames_before = false;
        config.frames_after = true;
        config.faststart = false;
        let encoder = Encoder::spawn(config).expect("spawn encoder");
        let writer = OrderedWriter::new(encoder, 4).expect("ordered writer");
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let (events, _ev_rx) = mpsc::channel();
        let failures = FailureSlot::default();
        failures.failed.store(true, Ordering::Release);
        let result = pump_frames(
            writer,
            rx,
            false,
            0,
            146,
            events,
            Cancel::new(),
            &failures,
            false,
            Arc::new(Profiler::default()),
        );
        assert!(matches!(result, Ok(false)), "expected aborted empty segment, got {result:?}");
    }

    #[test]
    fn segments_cut_at_lengths_that_depend_on_the_frame_count_and_size() {
        let hd = FrameSize::new(1920, 1080);
        let uhd = FrameSize::new(3840, 2160);
        assert_eq!(segment_frame_counts(Segments::Off, 10, 30.0, hd).unwrap(), vec![10]);
        assert_eq!(segment_frame_counts(Segments::Count(3), 10, 30.0, hd).unwrap(), vec![4, 3, 3]);
        assert_eq!(segment_frame_counts(Segments::Count(4), 10, 30.0, hd).unwrap(), vec![3, 3, 2, 2]);
        assert_eq!(segment_frame_counts(Segments::Count(3), 2, 30.0, hd).unwrap(), vec![1, 1]);
        assert_eq!(segment_frame_counts(Segments::Count(3), 1, 30.0, hd).unwrap(), vec![1]);
        assert_eq!(segment_frame_counts(Segments::Auto, 1800, 30.0, hd).unwrap().len(), 30);
        assert_eq!(segment_frame_counts(Segments::Auto, 60, 30.0, hd).unwrap(), vec![60]);
        assert_eq!(segment_frame_counts(Segments::Auto, 60, 30.0, uhd).unwrap(), vec![36, 24]);
        assert_eq!(segment_frame_counts(Segments::Auto, 18_000, 30.0, hd).unwrap().len(), 128);
        assert!(segment_frame_counts(Segments::Count(0), 10, 30.0, hd).is_err());
        assert!(segment_frame_counts(Segments::Count(129), 1000, 30.0, hd).is_err());
    }

    #[test]
    fn auto_nvenc_segments_caps_uncached_auto_runs_at_three_engines() {
        let hd = FrameSize::new(1920, 1080);
        assert_eq!(auto_hw_segments(0), 1);
        assert_eq!(auto_hw_segments(60), 1);
        assert_eq!(auto_hw_segments(89), 1);
        assert_eq!(auto_hw_segments(90), 2);
        assert_eq!(auto_hw_segments(239), 2);
        assert_eq!(auto_hw_segments(240), 3);
        assert_eq!(auto_hw_segments(1753), 3);

        let ep02 = effective_segments(Segments::Auto, 1753, false, true);
        assert_eq!(ep02, Segments::Count(3));
        assert_eq!(segment_frame_counts(ep02, 1753, 30.0, hd).unwrap(), vec![585, 584, 584]);

        assert_eq!(effective_segments(Segments::Auto, 1753, true, true), Segments::Auto);
        assert_eq!(effective_segments(Segments::Auto, 1753, false, false), Segments::Auto);
        assert_eq!(effective_segments(Segments::Count(6), 1753, false, true), Segments::Count(6));
        assert_eq!(effective_segments(Segments::Off, 1753, false, true), Segments::Off);
    }

    #[test]
    fn unsegmented_scheduler_uses_consecutive_frame_chunks_and_scales_down_on_short_clips() {
        assert_eq!(scheduler_chunk_size(8, &[1753]), 8);
        assert_eq!(scheduler_chunk_size(8, &[10]), 1);
        assert_eq!(scheduler_chunk_size(4, &[400]), 8);

        assert_eq!(unsegmented_scheduler_limits(8, &[1753]), (64, 64, 8));
        assert_eq!(unsegmented_scheduler_limits(4, &[400]), (32, 32, 8));
        assert_eq!(unsegmented_scheduler_limits(8, &[10]), (8, 24, 1));
        assert_eq!(unsegmented_scheduler_limits(1, &[100]), (8, 8, 8));
        assert_eq!(unsegmented_scheduler_limits(64, &[1753]), (64, 192, 8));
    }

    #[test]
    fn segments_need_h264_hevc_vp9_or_av1_from_ffmpeg() {
        assert!(check_segmenting(Codec::H264, Backend::Auto, Hardware::Software).is_ok());
        assert!(check_segmenting(Codec::H264, Backend::Auto, Hardware::VideoToolbox).is_ok());
        assert!(check_segmenting(Codec::Hevc, Backend::Ffmpeg, Hardware::VideoToolbox).is_ok());
        assert!(check_segmenting(Codec::Av1, Backend::Ffmpeg, Hardware::Auto).is_ok());
        assert!(check_segmenting(Codec::Av1, Backend::Ffmpeg, Hardware::Nvenc).is_ok());
        assert!(check_segmenting(Codec::Vp9, Backend::Ffmpeg, Hardware::Nvenc).is_err());
        for hw in [Hardware::Qsv, Hardware::Amf, Hardware::Vaapi] {
            assert!(check_segmenting(Codec::H264, Backend::Ffmpeg, hw).is_ok(), "{hw:?} H264");
            assert!(check_segmenting(Codec::Hevc, Backend::Ffmpeg, hw).is_ok(), "{hw:?} Hevc");
            assert!(check_segmenting(Codec::Av1, Backend::Ffmpeg, hw).is_err(), "{hw:?} Av1");
            assert!(check_segmenting(Codec::Vp9, Backend::Ffmpeg, hw).is_err(), "{hw:?} Vp9");
        }
        assert!(check_segmenting(Codec::Av1, Backend::Auto, Hardware::VideoToolbox).is_err());
        assert!(check_segmenting(Codec::ProRes422, Backend::Auto, Hardware::Software).is_err());
        assert!(check_segmenting(Codec::Gif, Backend::Auto, Hardware::Software).is_err());
        assert!(check_segmenting(Codec::H264, Backend::Native, Hardware::Software).is_err());
    }

    #[test]
    fn video_settings_preserves_hardware_and_sets_segment_neighbor_flags() {
        let settings = VideoSettings {
            codec: Codec::H264,
            crf: Some(18),
            bitrate: None,
            hardware: Hardware::VideoToolbox,
            backend: Backend::Auto,
            encoding: Encoding::default(),
            size: FrameSize::new(1920, 1080),
            fps: Fps::new(30, 1),
            alpha_background: false,
            layout: FrameLayout::Nv12,
            loudness: None,
            segment_threads: Some(6),
            spherical: None,
            subtitles: vec!["eng=/tmp/en.srt".parse().expect("valid subtitle")],
        };
        let single = settings.encoder(Path::new("out.mp4"), 30, None);
        assert_eq!(single.subtitles.len(), 1);
        assert_eq!(single.subtitles[0].language, "eng");

        let first = settings.encoder(Path::new("0.mp4"), 30, Some((0, 3)));
        assert_eq!(first.hardware, Hardware::VideoToolbox);
        assert_eq!(first.backend, Backend::Ffmpeg);
        assert!(!first.faststart);
        assert!(!first.frames_before);
        assert!(first.frames_after);
        assert!(first.subtitles.is_empty());

        let middle = settings.encoder(Path::new("1.mp4"), 30, Some((1, 3)));
        assert!(middle.frames_before);
        assert!(middle.frames_after);

        let last = settings.encoder(Path::new("2.mp4"), 30, Some((2, 3)));
        assert!(last.frames_before);
        assert!(!last.frames_after);

        let mut settings = settings;
        settings.backend = Backend::Native;
        assert!(settings.encoder(Path::new("out.mp4"), 30, None).subtitles.is_empty());
    }

    #[test]
    fn the_cache_evicts_the_least_recently_used_frame_past_its_frame_limit() {
        let frame = |value: u8| Frame::filled(FrameSize::new(1, 1), [value, 0, 0, 255]);
        let mut cache = FrameCache::with_limits(2, 1 << 20);
        cache.insert([1; 32], frame(1));
        cache.insert([2; 32], frame(2));
        assert!(cache.get(&[1; 32]).is_some());
        cache.insert([3; 32], frame(3));
        assert!(cache.get(&[2; 32]).is_none(), "the least recently used frame goes first");
        assert!(cache.get(&[1; 32]).is_some());
        assert!(cache.get(&[3; 32]).is_some());
    }

    #[test]
    fn the_cache_holds_no_more_pixel_bytes_than_its_limit() {
        let frame = Frame::filled(FrameSize::new(2, 2), [1, 2, 3, 4]);
        let mut cache = FrameCache::with_limits(64, 40);
        cache.insert([1; 32], frame.clone());
        cache.insert([2; 32], frame.clone());
        cache.insert([3; 32], frame.clone());
        assert!(cache.get(&[1; 32]).is_none());
        assert!(cache.get(&[2; 32]).is_some());
        assert!(cache.get(&[3; 32]).is_some());
        assert!(cache.bytes <= 40);
    }

    fn one_list(width: f32, height: f32, items: Vec<DisplayItem>) -> Vec<(DisplayList, u32)> {
        let mut list =
            DisplayList::new(nsh_scene::display::Size::new(width, height), 1.0, nsh_scene::display::Rgba::BLACK);
        for item in items {
            list.push(item);
        }
        vec![(list, 1)]
    }

    fn shadow(blur: f32) -> DisplayItem {
        DisplayItem::BoxShadow(Box::new(nsh_scene::display::Shadow {
            rect: nsh_scene::display::Rect::new(10.0, 10.0, 40.0, 40.0),
            radii: nsh_scene::display::Radii::uniform(4.0),
            offset_x: 0.0,
            offset_y: 0.0,
            blur,
            spread: 0.0,
            color: nsh_scene::display::Rgba::BLACK,
            inset: false,
        }))
    }

    #[test]
    fn auto_keeps_light_scenes_on_the_cpu_and_moves_heavy_ones_to_the_gpu() {
        assert!(!gains_from_gpu(&one_list(1920.0, 1080.0, vec![shadow(36.0)]), 1));
        assert!(!gains_from_gpu(&one_list(1920.0, 1080.0, Vec::new()), 2));
        assert!(gains_from_gpu(&one_list(1920.0, 1080.0, vec![shadow(80.0)]), 1));
        assert!(gains_from_gpu(&one_list(3840.0, 2160.0, Vec::new()), 1));
        assert!(gains_from_gpu(&one_list(640.0, 360.0, Vec::new()), 4));
        let blur = DisplayItem::SaveLayerFilter { filters: vec![nsh_scene::display::LayerFilter::Blur { sigma: 4.0 }] };
        assert!(gains_from_gpu(&one_list(640.0, 360.0, vec![blur, DisplayItem::Restore]), 1));
    }

    fn picture(key: &str) -> DisplayItem {
        DisplayItem::Image(Box::new(nsh_scene::display::ImageItem {
            rect: nsh_scene::display::Rect::new(0.0, 0.0, 64.0, 64.0),
            radii: nsh_scene::display::Radii::default(),
            key: Arc::from(key),
            data: None,
            fit: nsh_scene::display::ImageFit::Stretch,
            natural_size: None,
            position_x: nsh_scene::display::AxisPosition::CENTER,
            position_y: nsh_scene::display::AxisPosition::CENTER,
            opacity: 1.0,
            tint: None,
            blur: 0.0,
            pixelated: false,
            pixels: None,
        }))
    }

    #[test]
    fn auto_moves_a_frame_showing_a_gpu_view_to_the_gpu() {
        let frame = format!("{}7", nsh_render::GPU_VIEW_FRAME);
        assert!(gains_from_gpu(&one_list(640.0, 360.0, vec![picture(&frame)]), 1));
        assert!(!gains_from_gpu(&one_list(640.0, 360.0, vec![picture("gpu-view-none")]), 1), "a view with no frame");
        assert!(!gains_from_gpu(&one_list(640.0, 360.0, vec![picture("asset:/logo.png")]), 1));
    }

    #[test]
    fn the_cpu_renderer_never_asks_for_a_gpu() {
        assert!(!should_use_gpu(Renderer::Cpu, &one_list(3840.0, 2160.0, Vec::new()), 16).expect("no GPU needed"));
    }

    fn video_mode(hardware: Hardware, backend: Backend, null_encoder: bool) -> Mode {
        Mode::Video {
            output: PathBuf::from("out.mp4"),
            codec: Codec::H264,
            crf: None,
            bitrate: None,
            hardware,
            backend,
            encoding: Encoding::default(),
            null_encoder,
            cache: None,
            spherical: None,
            subtitles: Vec::new(),
            sized: false,
        }
    }

    #[test]
    fn default_concurrency_caps_cpu_and_gpu_by_workload_and_cores() {
        let sw_video = video_mode(Hardware::Software, Backend::Ffmpeg, false);
        let auto_video = video_mode(Hardware::Auto, Backend::Auto, false);
        let vt_video = video_mode(Hardware::VideoToolbox, Backend::Ffmpeg, false);
        let nvenc_video = video_mode(Hardware::Nvenc, Backend::Ffmpeg, false);
        let qsv_video = video_mode(Hardware::Qsv, Backend::Ffmpeg, false);
        let amf_video = video_mode(Hardware::Amf, Backend::Ffmpeg, false);
        let vaapi_video = video_mode(Hardware::Vaapi, Backend::Ffmpeg, false);
        let native_video = video_mode(Hardware::Auto, Backend::Native, false);
        let null_video = video_mode(Hardware::Software, Backend::Ffmpeg, true);
        let sequence =
            Mode::Sequence { dir: PathBuf::from("frames"), format: ImageFormat::Png, every: 1, pattern: None };
        let still = Mode::Still { path: PathBuf::from("still.png"), format: ImageFormat::Png, crop: None, scope: None };

        for (cores, expected) in [(1, 1), (2, 2), (4, 4), (8, 4), (16, 4), (32, 4), (48, 4)] {
            assert_eq!(default_concurrency_for(Renderer::Gpu, &sw_video, cores, false), expected);
            assert_eq!(default_concurrency_for(Renderer::Gpu, &sequence, cores, false), expected);
        }

        for (cores, expected) in [(1, 1), (2, 2), (4, 4), (8, 4), (10, 6), (12, 8), (16, 8), (24, 8), (32, 8), (48, 8)]
        {
            assert_eq!(auto_gpu_concurrency(cores, true), expected);
            assert_eq!(default_concurrency_for(Renderer::Gpu, &sw_video, cores, true), expected);
        }

        for (cores, expected) in [(1, 1), (2, 1), (4, 3), (8, 6), (12, 9), (16, 12), (24, 12), (32, 12)] {
            for mode in [&sw_video, &auto_video] {
                assert_eq!(default_concurrency_for(Renderer::Cpu, mode, cores, false), expected);
                assert_eq!(default_concurrency_for(Renderer::Auto, mode, cores, false), expected);
            }
        }

        for (cores, expected) in [(1, 1), (2, 1), (4, 2), (8, 6), (16, 14), (18, 16), (32, 16)] {
            for mode in
                [&vt_video, &nvenc_video, &qsv_video, &amf_video, &vaapi_video, &native_video, &null_video, &sequence]
            {
                assert_eq!(default_concurrency_for(Renderer::Cpu, mode, cores, false), expected);
                assert_eq!(default_concurrency_for(Renderer::Auto, mode, cores, false), expected);
            }
        }

        assert_eq!(default_concurrency_for(Renderer::Cpu, &still, 16, false), 1);
        assert_eq!(default_concurrency_for(Renderer::Auto, &still, 16, false), 1);
    }

    #[test]
    fn hardware_preflight_validates_qsv_amf_vaapi_across_platforms_and_backends() {
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Qsv, Codec::H264, "linux").is_ok());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Qsv, Codec::Hevc, "windows").is_ok());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Qsv, Codec::H264, "macos").is_err());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Qsv, Codec::Vp9, "linux").is_err());

        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Amf, Codec::H264, "windows").is_ok());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Amf, Codec::Hevc, "linux").is_ok());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Amf, Codec::H264, "macos").is_err());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Amf, Codec::Av1, "windows").is_err());

        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Vaapi, Codec::H264, "linux").is_ok());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Vaapi, Codec::H264, "windows").is_err());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Vaapi, Codec::H264, "macos").is_err());
        assert!(check_hardware_preflight(Backend::Ffmpeg, Hardware::Vaapi, Codec::Av1, "linux").is_err());

        assert!(check_hardware_preflight(Backend::Native, Hardware::Qsv, Codec::H264, "windows").is_ok());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Amf, Codec::H264, "windows").is_ok());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Vaapi, Codec::H264, "windows").is_err());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Vaapi, Codec::H264, "linux").is_ok());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Qsv, Codec::H264, "linux").is_err());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Amf, Codec::H264, "linux").is_err());
        assert!(check_hardware_preflight(Backend::Native, Hardware::Qsv, Codec::H264, "macos").is_err());

        for hw in [Hardware::Software, Hardware::Nvenc, Hardware::Qsv, Hardware::Amf, Hardware::Vaapi] {
            assert!(check_hardware_preflight(Backend::Ffmpeg, hw, Codec::HevcAlpha, "macos").is_err());
        }
    }

    #[test]
    fn gpu_active_for_bake_refuses_cpu_software_vulkan_under_auto_unless_allowed() {
        let llvmpipe = nsh_render::GpuAdapterInfo {
            name: "llvmpipe (LLVM 18.1.3, 256 bits)".to_owned(),
            device_type: "cpu",
            backend: "vulkan",
            is_cpu: true,
        };
        let swiftshader = nsh_render::GpuAdapterInfo {
            name: "SwiftShader Device (Subzero)".to_owned(),
            device_type: "cpu",
            backend: "vulkan",
            is_cpu: true,
        };
        let discrete = nsh_render::GpuAdapterInfo {
            name: "NVIDIA GeForce RTX 4090".to_owned(),
            device_type: "discrete",
            backend: "vulkan",
            is_cpu: false,
        };

        assert!(!gpu_active_for_bake(Renderer::Cpu, true, || Some(discrete.clone())));
        assert!(gpu_active_for_bake(Renderer::Gpu, false, || Some(discrete.clone())));
        assert!(gpu_active_for_bake(Renderer::Auto, false, || Some(discrete.clone())));
        assert!(!gpu_active_for_bake(Renderer::Auto, false, || Some(llvmpipe.clone())));
        assert!(!gpu_active_for_bake(Renderer::Auto, false, || Some(swiftshader.clone())));
        assert!(gpu_active_for_bake(Renderer::Auto, true, || Some(llvmpipe)));
        assert!(gpu_active_for_bake(Renderer::Auto, true, || Some(swiftshader)));
        assert!(!gpu_active_for_bake(Renderer::Auto, true, || None));
    }

    #[test]
    fn parallel_step_chunk_prevents_short_render_worker_starvation_and_step_window_lets_primary_claim() {
        for (total, drivers, base_chunk) in
            [(24, 4, 4), (48, 2, 8), (48, 4, 8), (64, 4, 8), (72, 3, 8), (96, 4, 8), (96, 8, 6), (300, 4, 8)]
        {
            let chunk = parallel_step_chunk(total, drivers, base_chunk);
            assert!((1..=32).contains(&chunk), "total={total} drivers={drivers} chunk={chunk}");
            let chunks = total.div_ceil(chunk);
            assert!(
                chunks >= (drivers as u32) * 2,
                "total={total} drivers={drivers} chunk={chunk} only gives {chunks} chunks"
            );
        }

        let window = StepWindow::new(8, 0);
        assert_eq!(window.try_claim_chunk(95, 8, 64, &|| false), Some((8, 15)));
        assert_eq!(window.try_claim_chunk(95, 8, 64, &|| false), Some((16, 23)));
        window.publish(0, None);
        assert_eq!(window.try_claim_chunk(95, 8, 64, &|| false), None);
        assert!(window.try_take(0).is_some());
        window.set_oldest(1);
        assert_eq!(window.try_claim_chunk(95, 8, 64, &|| false), Some((24, 31)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_apple_pixel_buffer_is_pinned_gpu_slot_and_skipped_by_frame_cache() {
        let size = FrameSize::new(64, 64);
        let pool = nsh_media::ApplePixelPool::new(size).expect("pixel pool");
        let buffer = pool.checkout().expect("checkout");
        let gpu_frame = Frame::from_apple_pixel_buffer(buffer);
        assert!(is_pinned_gpu_slot(&gpu_frame));

        let cpu_frame = Frame::filled(size, [10, 20, 30, 255]);
        assert!(!is_pinned_gpu_slot(&cpu_frame));

        let cache = Arc::new(Mutex::new(FrameCache::default()));
        let mut output = FrameOutput::rgba();
        output.cache = Some(cache.clone());
        let key_gpu = [7u8; 32];
        let _ = cached_frame(&output, key_gpu, || Ok(gpu_frame.clone())).unwrap();
        let _ = cached_frame(&output, key_gpu, || Ok(gpu_frame.clone())).unwrap();
        assert!(lock_cache(&cache).get(&key_gpu).is_none(), "ApplePixelBuffer must not be pinned in FrameCache");

        let key_cpu = [9u8; 32];
        let _ = cached_frame(&output, key_cpu, || Ok(cpu_frame.clone())).unwrap();
        let _ = cached_frame(&output, key_cpu, || Ok(cpu_frame)).unwrap();
        assert!(lock_cache(&cache).get(&key_cpu).is_some(), "regular CPU Frame is cached after repeat");
    }

    #[test]
    fn gpu_concurrency_caps_auto_without_changing_explicit_concurrency() {
        for cores in [1, 2, 4, 8, 16, 32] {
            assert_eq!(gpu_concurrency_for(Renderer::Cpu, None, 12, cores, false), 0);
            assert_eq!(gpu_concurrency_for(Renderer::Cpu, Some(8), 8, cores, true), 0);
        }
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 1, 1, false), 1);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 1, 2, false), 1);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 3, 4, false), 3);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 6, 8, false), 4);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 12, 16, false), 4);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 16, 32, false), 4);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 9, 12, true), 8);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 12, 16, true), 8);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, None, 16, 48, true), 8);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, Some(8), 8, 16, false), 8);
        assert_eq!(gpu_concurrency_for(Renderer::Auto, Some(2), 2, 16, false), 2);
        assert_eq!(gpu_concurrency_for(Renderer::Gpu, Some(8), 8, 16, false), 8);
        assert_eq!(gpu_concurrency_for(Renderer::Gpu, None, 4, 16, false), 4);
        assert_eq!(gpu_concurrency_for(Renderer::Gpu, None, 8, 48, true), 8);
    }

    #[test]
    fn segment_queue_keeps_gpu_tasks_on_gpu_workers() {
        let (pump, _jobs) = mpsc::sync_channel(4);
        let sink = Arc::new(Sink::pump(pump));
        let queue = ChunkScheduler::new(1, 2, 1, 2, 4);
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let list = DisplayList::new(nsh_scene::display::Size::new(64.0, 64.0), 1.0, nsh_scene::display::Rgba::BLACK);
        queue
            .push(
                0,
                Task::Paint { sink: Arc::clone(&sink), index: 10, key: [0; 32], list, on_gpu: true },
                false,
                &failures,
                &cancel,
            )
            .unwrap();
        queue.push(0, Task::Duplicate { sink: Arc::clone(&sink), index: 11 }, false, &failures, &cancel).unwrap();

        let (cpu_task, cpu_guard) = queue.pop_matching(0, |task| !task.is_gpu()).unwrap();
        assert!(!cpu_task.is_gpu());
        assert!(matches!(cpu_task, Task::Duplicate { index: 11, .. }));

        let (gpu_task, gpu_guard) = queue.pop_matching(1, |_| true).unwrap();
        assert!(gpu_task.is_gpu());
        assert!(matches!(gpu_task, Task::Paint { index: 10, on_gpu: true, .. }));

        drop(cpu_guard);
        drop(gpu_guard);
        queue.close();
        assert!(queue.pop_matching(1, |_| true).is_none());
    }

    #[test]
    fn gpu_only_tasks_route_only_to_gpu_mailboxes_without_waking_cpu_workers() {
        let queue = ChunkScheduler::with_gpu_workers(1, 9, 4, 2, 16, 32);
        let failures = FailureSlot::default();
        let cancel = Cancel::new();

        for i in 0..12u32 {
            queue.push_task(0, (i, true), false, true, &failures, &cancel).unwrap();
        }
        {
            let state = queue.state.lock().unwrap_or_else(PoisonError::into_inner);
            let gpu_queued: usize = state.mailboxes[..4].iter().map(mailbox_task_count).sum();
            let cpu_queued: usize = state.mailboxes[4..].iter().map(mailbox_task_count).sum();
            assert_eq!(gpu_queued, 12, "all GPU tasks must land in GPU worker mailboxes");
            assert_eq!(cpu_queued, 0, "no GPU tasks should land in CPU-only worker mailboxes");
        }
        while queue.try_pop(0).is_some() {}

        let cpu_wakes = Arc::new(AtomicU64::new(0));
        let cpu_wakes_worker = Arc::clone(&cpu_wakes);
        let cpu_queue = Arc::clone(&queue);
        thread::scope(|scope| {
            scope.spawn(move || {
                let _ = cpu_queue.pop_matching_ordered(
                    4,
                    |&(_, is_gpu)| {
                        cpu_wakes_worker.fetch_add(1, Ordering::SeqCst);
                        !is_gpu
                    },
                    Some(|&(idx, _): &(u32, bool)| idx),
                );
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while queue.state.lock().unwrap_or_else(PoisonError::into_inner).idle_cpu_workers < 1 {
                assert!(Instant::now() < deadline, "CPU worker did not park");
                thread::yield_now();
            }
            let wakes_before = cpu_wakes.load(Ordering::SeqCst);
            for i in 0..8u32 {
                queue.push_task(0, (i, true), false, true, &failures, &cancel).unwrap();
            }
            while queue.try_pop(0).is_some() {}
            assert_eq!(
                cpu_wakes.load(Ordering::SeqCst),
                wakes_before,
                "GPU-only pushes must not wake parked CPU-only workers"
            );
            queue.close();
        });
    }

    #[test]
    fn overlapped_audio_prepass_muxes_sequenced_audio_and_reports_missing_files() {
        if !nsh_media::ffmpeg_installed() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("tone.wav");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/audio_data/tone-1k.wav"), &wav).unwrap();
        let entry = dir.path().join("overlapped.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount } from "nsh";
import { AbsoluteFill, Audio, Composition, Light, Mesh, Scene3D, Sequence, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#101018" }}>
      <Scene3D width={128} height={96} camera={() => ({ position: [frame() * 0.1, 0, 4], target: [0, 0, 0] })} antialias={1} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="box" args={[1, 1, 1]} material={{ color: "#38bdf8" }} />
      </Scene3D>
      <Sequence from={3} durationInFrames={5}>
        <Audio src="tone.wav" />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="ov" width={128} height={96} fps={30} durationInFrames={10} component={Scene} />);
"##,
        )
        .unwrap();

        let run = |workers: usize| {
            let out = dir.path().join(format!("out-{workers}.mp4"));
            let hashes = dir.path().join(format!("hashes-{workers}.txt"));
            let mut job = RenderJob::new(&entry, &out);
            job.concurrency = Some(workers);
            job.hardware = Hardware::Software;
            job.backend = Backend::Ffmpeg;
            job.frame_hashes = Some(hashes.clone());
            render(&job, |_| {}).expect("overlapped audio render succeeds");
            assert!(out.is_file() && std::fs::metadata(&out).unwrap().len() > 0);
            std::fs::read_to_string(&hashes).unwrap()
        };
        assert_eq!(run(1), run(4), "overlapped audio pre-pass is deterministic across worker counts");

        std::fs::remove_file(&wav).unwrap();
        let mut missing_job = RenderJob::new(&entry, dir.path().join("missing.mp4"));
        missing_job.hardware = Hardware::Software;
        missing_job.backend = Backend::Ffmpeg;
        assert!(render(&missing_job, |_| {}).is_err(), "missing audio file fails cleanly in overlapped pre-pass");
    }

    #[test]
    fn audio_prepass_runs_layout_for_a_list_mounting_audio_on_frame_zero() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("list-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { List, mount, View } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";

const rows = [0, 1, 2];

function Scene() {
  return (
    <AbsoluteFill>
      <List each={rows} keyExtractor={(row: number) => String(row)} estimatedItemSize={40} style={{ width: 100, height: 120 }}>
        {(row: () => number) => (
          <View style={{ height: 40 }}>{row() === 0 ? <Audio src="clip.wav" /> : null}</View>
        )}
      </List>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="list-audio" width={100} height={120} fps={30} durationInFrames={10} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(bundle_needs_layout_for_audio(&bundle), "compiled <List> triggers layout audio pre-pass");
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(clips.len(), 1);
    }

    #[test]
    fn audio_prepass_ticks_native_animations_on_quiet_frames_to_collect_onfinish_audio() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("anim-finish-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { createAnimatedValue, mount, signal, View } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";

function Scene() {
  const done = signal(false);
  const value = createAnimatedValue(0);
  value.timing(1, { duration: 150 }).then(() => done.set(true));
  return (
    <AbsoluteFill>
      <View style={{ width: 40, height: 40, opacity: value }} />
      {() => (done() ? <Audio src="after.wav" /> : null)}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="anim-audio" width={100} height={100} fps={30} durationInFrames={15} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(clips.len(), 1, "native animation onFinish mounts audio on quiet frame");
        assert_eq!(clips[0].clip.src, "after.wav");
    }

    #[test]
    fn audio_prepass_collects_async_microtask_audio_mounted_inside_finite_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("async-seq-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { cleanup, mount, signal, View } from "nsh";
import { AbsoluteFill, Audio, Composition, Sequence } from "supermotion";

function AsyncSound() {
  const ready = signal(false);
  let alive = true;
  cleanup(() => {
    alive = false;
  });
  Promise.resolve().then(() => {
    if (alive) ready.set(true);
  });
  return <View>{() => (ready() ? <Audio src="async.wav" /> : null)}</View>;
}

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={5} durationInFrames={10}>
        <AsyncSound />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="async-seq" width={100} height={100} fps={30} durationInFrames={30} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(clips.len(), 1, "async microtask audio inside a finite Sequence must be collected");
        assert_eq!(clips[0].clip.src, "async.wav");
    }

    #[test]
    fn audio_prepass_uses_skia_text_metrics_when_layout_is_needed() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("layout-text-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Scroll, signal, Text, View } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";

function Scene() {
  const wide = signal(false);
  return (
    <AbsoluteFill>
      <Scroll style={{ width: 600, height: 200 }}>
        <View
          style={{ alignSelf: "flex-start" }}
          onLayout={({ bounds }: { bounds: { size: { width: number; height: number } } }) => {
            if (bounds.size.width > 320) wide.set(true);
          }}
        >
          <Text style={{ fontFamily: "Inter", fontSize: 40 }}>WWWWWWWWWW</Text>
        </View>
      </Scroll>
      {() => (wide() ? <Audio src="wide.wav" /> : null)}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="layout-text" width={600} height={200} fps={30} durationInFrames={8} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(bundle_needs_layout_for_audio(&bundle), "compiled <Scroll>/onLayout triggers layout audio pre-pass");
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("the pre-pass");
        assert_eq!(clips.len(), 1, "Skia text measurement triggers onLayout audio identically to real render");
    }

    #[test]
    fn a_static_scene3d_survives_more_than_max_descriptions_unpainted_frames_of_an_animated_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("static-and-anim-3d.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Light, Mesh, Scene3D, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Scene3D width={64} height={64} camera={{ position: [0, 0, 4], target: [0, 0, 0] }} antialias={1} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="box" args={[1, 1, 1]} material={{ color: "#38bdf8" }} />
      </Scene3D>
      <Scene3D width={64} height={64} camera={() => ({ position: [frame() * 0.05, 0, 4], target: [0, 0, 0] })} antialias={1} environment="none">
        <Light type="directional" position={[2, 4, 3]} intensity={1.5} />
        <Mesh geometry="sphere" args={[0.5]} material={{ color: "#f59e0b" }} />
      </Scene3D>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="two-3d" width={64} height={64} fps={30} durationInFrames={160} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let mut stepper = Stepper::start(
            &bundle,
            StepSetup {
                scale: 1.0,
                props: None,
                composition: None,
                motion_blur: None,
                system_fonts: false,
                decoders: DecoderKill::default(),
                gpu: None,
                gpu_views: false,
                warnings: false,
                delay_timeout: DriverOptions::default().delay_timeout,
                images: ImageStore::default(),
            },
            || false,
        )
        .expect("stepper starts");
        for frame in 0..150 {
            stepper.step(frame, false).expect("unpainted step succeeds");
        }
        let stepped = stepper.step(150, true).expect("frame 150 resolves both static and animated 3D scenes");
        let stepped = stepped.expect("a stepped frame");
        let mut resolved = 0usize;
        stepped.parts[0].0.visit(&mut |item| {
            if let DisplayItem::Image(image) = item
                && image.key.starts_with(crate::three::RESOLVED)
            {
                resolved += 1;
            }
        });
        assert_eq!(resolved, 2, "both static and animated 3D scenes resolved on frame 150");
    }

    #[test]
    fn plain_audio_composition_stays_on_fast_approx_text_audio_pass() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("plain-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Audio, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <Text style={{ fontSize: 20 }}>{() => String(frame())}</Text>
      <Audio src="clip.wav" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="plain" width={100} height={100} fps={30} durationInFrames={5} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(!bundle_needs_layout_for_audio(&bundle), "plain audio composition avoids Skia text pre-pass");
    }

    #[test]
    fn layer_and_webgpu_compositions_avoid_layout_audio_prepass() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("layer-webgpu-audio.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Text } from "nsh";
import { AbsoluteFill, Audio, Composition, Glass, Layer, useCurrentFrame } from "supermotion";
import { Canvas as WebGpuCanvas } from "nsh-webgpu";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <WebGpuCanvas style={{ width: 100, height: 100 }} />
      <Layer filters={{ blur: 4 }}>
        <Glass blur={12} style={{ width: 80, height: 80 }}>
          <Text style={{ fontSize: 16 }}>{() => String(frame())}</Text>
        </Glass>
      </Layer>
      <Audio src="clip.wav" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="layer-webgpu" width={100} height={100} fps={30} durationInFrames={5} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(
            !bundle_needs_layout_for_audio(&bundle),
            "internal Layer/WebGpuCanvas onLayout must not force Skia layout audio pre-pass"
        );
        assert!(
            !bundle_needs_clock_for_audio(&bundle),
            "internal supermotion runtime must not force slow per-frame clock audio pre-pass"
        );
    }

    #[test]
    fn direct_seek_late_frame_matches_full_render_bit_for_bit() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("seek.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, Freeze, Loop, Sequence, useAnimatedFrame, useCurrentFrame } from "supermotion";

function LateAct() {
  const frame = useCurrentFrame();
  const mountedAt = frame();
  const anim = useAnimatedFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <View
        style={{
          position: "absolute",
          left: 10 + mountedAt * 2,
          top: 20,
          width: 30,
          height: 30,
          backgroundColor: "#38bdf8",
          translate: [anim.mul(4), 0],
        }}
      />
      <Loop durationInFrames={10}>
        <View style={{ position: "absolute", left: 10, top: 60, width: 20, height: 20, backgroundColor: "#f59e0b" }}>
          <Text style={{ fontSize: 12, color: "#ffffff" }}>{() => String(frame())}</Text>
        </View>
      </Loop>
      <Freeze frame={7}>
        <View style={{ position: "absolute", left: 80, top: 60, width: 20, height: 20, backgroundColor: "#22c55e" }} />
      </Freeze>
    </AbsoluteFill>
  );
}

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={0} durationInFrames={50}>
        <View style={{ width: 100, height: 100, backgroundColor: "#ef4444" }} />
      </Sequence>
      <Sequence from={50} durationInFrames={60}>
        <LateAct />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="seek" width={200} height={120} fps={30} durationInFrames={110} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(bundle_can_direct_seek(&bundle), "pure declarative composition supports direct seek");

        let full_dir = dir.path().join("full");
        let mut full_job = FramesJob::new(&entry, &full_dir);
        full_job.frames = Some(FrameRange::new(0, 75).unwrap().into());
        render_frames(&full_job, |_| {}).expect("full render");

        let seek_dir = dir.path().join("seek");
        let mut seek_job = FramesJob::new(&entry, &seek_dir);
        seek_job.frames = Some(FrameRange::new(75, 75).unwrap().into());
        render_frames(&seek_job, |_| {}).expect("direct-seek range render");

        let expected = std::fs::read(full_dir.join("frame-00075.png")).expect("full frame 75");
        let actual = std::fs::read(seek_dir.join("frame-00075.png")).expect("seek frame 75");
        assert_eq!(actual, expected, "direct-seek frame 75 is bit-identical to stepping from 0");

        let still_path = dir.path().join("still75.png");
        let mut still_job = StillJob::new(&entry, &still_path);
        still_job.frame = 75;
        render_still(&still_job).expect("direct-seek still");
        let decode_rgba = |path: &Path| {
            let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
            let mut reader = decoder.read_info().unwrap();
            let mut buf = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut buf).unwrap();
            buf.truncate(info.buffer_size());
            buf
        };
        assert_eq!(
            decode_rgba(&still_path),
            decode_rgba(&full_dir.join("frame-00075.png")),
            "direct-seek still pixels match frame 75 of full render bit-for-bit"
        );

        let timer_entry = dir.path().join("timer.tsx");
        std::fs::write(
            &timer_entry,
            r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
function Scene() { setTimeout(() => {}, 10); return <View />; }
mount(() => <Composition id="t" width={64} height={64} fps={30} durationInFrames={10} component={Scene} />);
"##,
        )
        .unwrap();
        let timer_bundle = crate::bundle::compile(&timer_entry).unwrap();
        assert!(!bundle_can_direct_seek(&timer_bundle), "user setTimeout disables direct seek");
    }

    #[test]
    fn cached_segmented_range_preserves_sequence_mount_frame() {
        if !std::process::Command::new(nsh_media::ffmpeg_binary())
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("cached-seq.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";

function Late() {
  const frame = useCurrentFrame();
  const mountedAt = frame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <View style={{ position: "absolute", left: 10 + mountedAt * 4, top: 20, width: 30, height: 30, backgroundColor: "#38bdf8" }} />
    </AbsoluteFill>
  );
}

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={50} durationInFrames={40}>
        <Late />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="cached-seq" width={160} height={96} fps={30} durationInFrames={90} component={Scene} />);
"##,
        )
        .unwrap();

        let full_hashes = dir.path().join("full.txt");
        let mut full = RenderJob::new(&entry, dir.path().join("full.mp4"));
        full.hardware = Hardware::Software;
        full.frames = Some(FrameRange::new(0, 65).unwrap().into());
        full.frame_hashes = Some(full_hashes.clone());
        render(&full, |_| {}).expect("full render");

        let cached_hashes = dir.path().join("cached.txt");
        let mut cached = RenderJob::new(&entry, dir.path().join("cached.mp4"));
        cached.hardware = Hardware::Software;
        cached.segments = Segments::Count(2);
        cached.cache = Some(dir.path().join("seg-cache"));
        cached.frames = Some(FrameRange::new(60, 65).unwrap().into());
        cached.frame_hashes = Some(cached_hashes.clone());
        render(&cached, |_| {}).expect("cached range render");

        let full_lines: Vec<String> =
            std::fs::read_to_string(&full_hashes).unwrap().lines().skip(60).map(str::to_owned).collect();
        let cached_lines: Vec<String> =
            std::fs::read_to_string(&cached_hashes).unwrap().lines().map(str::to_owned).collect();
        assert_eq!(cached_lines, full_lines, "cached segmented range matches full render bit-for-bit");
    }

    #[test]
    fn direct_seek_handles_fractional_sequence_start_and_disables_for_transition_series() {
        let dir = tempfile::tempdir().unwrap();
        let frac = dir.path().join("fractional.tsx");
        std::fs::write(
            &frac,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";

function Late() {
  const frame = useCurrentFrame();
  const mountedAt = frame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <View style={{ position: "absolute", left: 10 + Math.round(mountedAt * 8), top: 20, width: 20, height: 20, backgroundColor: "#22c55e" }} />
    </AbsoluteFill>
  );
}

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={10.5} durationInFrames={20}>
        <Late />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="frac" width={160} height={80} fps={30} durationInFrames={35} component={Scene} />);
"##,
        )
        .unwrap();

        let full_dir = dir.path().join("full");
        let mut full_job = FramesJob::new(&frac, &full_dir);
        full_job.frames = Some(FrameRange::new(0, 20).unwrap().into());
        render_frames(&full_job, |_| {}).expect("full render");

        let seek_dir = dir.path().join("seek");
        let mut seek_job = FramesJob::new(&frac, &seek_dir);
        seek_job.frames = Some(FrameRange::new(20, 20).unwrap().into());
        render_frames(&seek_job, |_| {}).expect("seek render");

        assert_eq!(
            std::fs::read(seek_dir.join("frame-00020.png")).unwrap(),
            std::fs::read(full_dir.join("frame-00020.png")).unwrap(),
            "fractional Sequence from={{10.5}} mounts at frame 11 during direct seek"
        );

        let trans = dir.path().join("trans.tsx");
        std::fs::write(
            &trans,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, linearTiming, transitionSeries } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill>
      {transitionSeries([
        { durationInFrames: 10, component: () => <View style={{ width: 64, height: 64, backgroundColor: "#ff0000" }} /> },
        { type: "fade", timing: linearTiming({ durationInFrames: 4 }) },
        { durationInFrames: 10, component: () => <View style={{ width: 64, height: 64, backgroundColor: "#0000ff" }} /> },
      ])}
    </AbsoluteFill>
  );
}

mount(() => <Composition id="trans" width={64} height={64} fps={30} durationInFrames={16} component={Scene} />);
"##,
        )
        .unwrap();
        let trans_bundle = crate::bundle::compile(&trans).unwrap();
        assert!(!bundle_can_direct_seek(&trans_bundle), "transitionSeries disables direct seek");
    }

    #[test]
    fn direct_seek_disabled_for_stateful_effect_and_async_apis() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("effect-state.tsx");
        std::fs::write(
            &entry,
            r##"
import { effect, mount, signal, untracked, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const seen = signal(0);
  effect(() => {
    frame();
    seen.set(untracked(seen) + 1);
  });
  return (
    <AbsoluteFill style={{ backgroundColor: "#000000" }}>
      <View style={{ position: "absolute", left: seen() * 4, top: 10, width: 20, height: 20, backgroundColor: "#ffffff" }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="eff" width={160} height={60} fps={30} durationInFrames={30} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        assert!(!bundle_can_direct_seek(&bundle), "user effect() disables direct seek");

        let full_dir = dir.path().join("full");
        let mut full_job = FramesJob::new(&entry, &full_dir);
        full_job.frames = Some(FrameRange::new(0, 15).unwrap().into());
        render_frames(&full_job, |_| {}).expect("full render");

        let seek_dir = dir.path().join("seek");
        let mut seek_job = FramesJob::new(&entry, &seek_dir);
        seek_job.frames = Some(FrameRange::new(15, 15).unwrap().into());
        render_frames(&seek_job, |_| {}).expect("range render");

        assert_eq!(
            std::fs::read(seek_dir.join("frame-00015.png")).unwrap(),
            std::fs::read(full_dir.join("frame-00015.png")).unwrap(),
            "stateful effect() composition matches full render bit-for-bit"
        );
    }

    #[test]
    fn user_region_scanner_handles_embedded_endregion_and_user_supermotion_subdir() {
        assert!(
            !crate::bundle::is_internal_module_path("supermotion/app.tsx"),
            "arbitrary user files under supermotion/ are not internal runtime modules"
        );
        let dir = tempfile::tempdir().unwrap();
        let subdir = dir.path().join("supermotion");
        std::fs::create_dir_all(&subdir).unwrap();
        let nested = subdir.join("app.tsx");
        std::fs::write(
            &nested,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Audio, Composition } from "supermotion";

const marker = `
//#endregion
`;

function Scene() {
  setTimeout(() => {}, 10);
  return (
    <AbsoluteFill>
      <View onLayout={() => { void marker; }} style={{ width: 64, height: 64 }} />
      <Audio src="clip.wav" />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="nested" width={64} height={64} fps={30} durationInFrames={5} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&nested).unwrap();
        assert!(bundle_needs_layout_for_audio(&bundle), "user file inside supermotion/ dir is still scanned");
        assert!(!bundle_can_direct_seek(&bundle), "embedded //#endregion line cannot disable scanning");
    }

    #[test]
    fn audio_prepass_collects_looped_video_audio_inside_finite_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("loop.mp4");
        let ok = std::process::Command::new(nsh_media::ffmpeg_binary())
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x64:r=30:d=0.5",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=0.5",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&clip)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let entry = dir.path().join("video-loop-seq.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount } from "nsh";
import { AbsoluteFill, Composition, Sequence, Video } from "supermotion";

function Scene() {
  return (
    <AbsoluteFill>
      <Sequence from={50} durationInFrames={100}>
        <Video src="loop.mp4" loop />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="vloop" width={64} height={64} fps={30} durationInFrames={300} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = crate::bundle::compile(&entry).unwrap();
        let pass = AudioPass {
            answers: KitAnswers::default(),
            props: None,
            composition: None,
            system_fonts: false,
            scale: 1.0,
            delay_timeout: DriverOptions::default().delay_timeout,
        };
        let (clips, _) = collect_audio(&bundle, pass, &Cancel::new()).expect("audio pre-pass");
        assert!(!clips.is_empty(), "looped <Video> inside finite <Sequence> must collect its audio clips");
    }

    #[test]
    fn invalid_3d_scene_preserves_err_motion_invalid_code_and_nan_light_angle_fails_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let bad_tone = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/three/look.tsx");
        let mut job = StillJob::new(&bad_tone, dir.path().join("bad-tone.png"));
        job.props = Some(json!({ "toneMapping": "filmic" }));
        let error = render_still(&job).expect_err("unknown tone mapping fails");
        assert_eq!(error.code(), crate::error::code::INVALID, "{error}");

        let bad_angle = dir.path().join("bad-angle.tsx");
        std::fs::write(
            &bad_angle,
            r##"
import { mount } from "nsh";
import { Composition, Light, Mesh, Scene3D } from "supermotion";

function Scene() {
  return (
    <Scene3D width={64} height={64} camera={{ position: [0, 0, 4], target: [0, 0, 0] }} antialias={1} environment="none">
      <Light type="spot" angle={Number.NaN} position={[0, 3, 2]} />
      <Mesh geometry="box" args={[1, 1, 1]} />
    </Scene3D>
  );
}

mount(() => <Composition id="bad-angle" width={64} height={64} fps={30} durationInFrames={1} component={Scene} />);
"##,
        )
        .unwrap();
        let angle_err = render_still(&StillJob::new(&bad_angle, dir.path().join("bad-angle.png")))
            .expect_err("NaN light angle fails cleanly");
        assert!(angle_err.to_string().contains("Light") && angle_err.to_string().contains("angle"), "{angle_err}");
    }

    #[test]
    fn bundle_can_parallel_step_rejects_every_g22_construct() {
        let dir = tempfile::tempdir().unwrap();
        let compile_case = |name: &str, body: &str| {
            let path = dir.path().join(format!("{name}.tsx"));
            std::fs::write(&path, body).unwrap();
            crate::bundle::compile_with(&path, &CompileOptions { studio: true, ..CompileOptions::default() }).unwrap()
        };

        let pure = compile_case(
            "pure",
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  let sum = 0;
  for (let i = 0; i < 4; i++) {
    sum += i;
  }
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <Sequence from={4} durationInFrames={12}>
        <View style={{ width: 20 + frame() + sum, height: 20, backgroundColor: "#38bdf8" }} />
      </Sequence>
    </AbsoluteFill>
  );
}
mount(() => <Composition id="pure" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
        );
        assert!(bundle_can_parallel_step(&pure), "pure declarative composition allows parallel stepping");

        let inline = compile_case("inline-callbacks", INLINE_CALLBACK_SCENE);
        assert!(bundle_can_parallel_step(&inline), "inline array callbacks may write their caller's locals");

        let builder = compile_case(
            "call-only-helpers",
            r##"
import { mount, View } from "nsh";
import { Composition, useCurrentFrame } from "supermotion";
function build() {
  const sounds: number[] = [];
  const push = (t: number) => sounds.push(t);
  function twice(t: number) {
    push(t);
    push(t);
  }
  [1, 2].forEach((t) => twice(t));
  return sounds;
}
const SOUNDS = build();
function Scene() {
  const frame = useCurrentFrame();
  return <View style={{ width: frame() + SOUNDS.length, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
        );
        assert!(bundle_can_parallel_step(&builder), "helpers that are only ever called may fill their caller's arrays");

        let rejected: [(&str, &str); 20] = [
            (
                "loop",
                r##"
import { mount, View } from "nsh";
import { Composition, Loop } from "supermotion";
function Scene() { return <Loop durationInFrames={5}><View /></Loop>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "seamless-loop",
                r##"
import { mount, View } from "nsh";
import { Composition, SeamlessLoop } from "supermotion";
function Scene() { return <SeamlessLoop durationInFrames={10} overlap={2}><View /></SeamlessLoop>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "freeze",
                r##"
import { mount, View } from "nsh";
import { Composition, Freeze } from "supermotion";
function Scene() { return <Freeze frame={3}><View /></Freeze>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "premount-for",
                r##"
import { mount, View } from "nsh";
import { Composition, Sequence } from "supermotion";
function Scene() { return <Sequence from={5} premountFor={2}><View /></Sequence>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "postmount-for",
                r##"
import { mount, View } from "nsh";
import { Composition, Sequence } from "supermotion";
function Scene() { return <Sequence from={5} durationInFrames={8} postmountFor={2}><View /></Sequence>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "playback-rate",
                r##"
import { mount, View } from "nsh";
import { Composition, Sequence } from "supermotion";
function Scene() { return <Sequence from={0} playbackRate={2}><View /></Sequence>; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "webgpu",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
const marker = "supermotion:webgpu-device";
function Scene() { return <View accessibilityLabel={marker} />; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "gpu-views",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
const marker = "gpuView";
function Scene() { return <View accessibilityLabel={marker} />; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "module-mutation",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
let counter = 0;
function Scene() {
  counter += 1;
  return <View style={{ width: counter, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "closure-mutation",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
function Scene() {
  let counter = 0;
  const bump = () => ++counter;
  return <View style={{ width: bump(), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "on-layout",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
function Scene() { return <View onLayout={() => {}} />; }
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "module-push",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
const seen: number[] = [];
function Scene() {
  seen.push(1);
  return <View style={{ width: seen.length, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "module-map-set",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
const cache = new Map<string, number>();
function Scene() {
  cache.set("width", (cache.get("width") ?? 0) + 1);
  return <View style={{ width: cache.get("width"), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "module-array-destructuring",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
let low = 1;
let high = 2;
function Scene() {
  [low, high] = [high, low];
  return <View style={{ width: low, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "module-object-destructuring",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
let width = 1;
function Scene() {
  ({ width } = { width: width + 1 });
  return <View style={{ width, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "callback-module-write",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";
let total = 0;
function Scene() {
  [1, 2].forEach((n) => (total += n));
  return <View style={{ width: total, height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "component-array-pushed-by-jsx-closure",
                r##"
import { mount, View } from "nsh";
import { Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  const trail: number[] = [];
  const grow = () => {
    trail.push(frame());
    return trail.length;
  };
  return <View style={{ width: grow(), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "mutating-helper-escapes",
                r##"
import { mount, View } from "nsh";
import { Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  const seen: number[] = [];
  const add = () => seen.push(frame());
  const measure = (step: () => number) => step();
  return <View style={{ width: measure(add), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "mutating-helper-called-by-escaping-closure",
                r##"
import { mount, View } from "nsh";
import { Composition, useCurrentFrame } from "supermotion";
function Scene() {
  const frame = useCurrentFrame();
  const seen: number[] = [];
  function add() {
    return seen.push(1);
  }
  return <View style={{ width: add() + frame(), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
            (
                "callback-escaping-closure",
                r##"
import { mount, View } from "nsh";
import { Composition } from "supermotion";

function Scene() {
  let count = 0;
  const bumps = [1].map(() => () => ++count);
  return <View style={{ width: bumps[0](), height: 10 }} />;
}
mount(() => <Composition id="c" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
            ),
        ];

        for (name, source) in rejected {
            let bundle = compile_case(name, source);
            assert!(!bundle_can_parallel_step(&bundle), "{name} must be rejected by bundle_can_parallel_step");
        }
    }

    fn stepped_keys(bundle: &Arc<Bundle>, driver_count: usize, last: u32) -> Vec<(u32, [u8; 32])> {
        let answers = KitAnswers::default();
        let shared_fonts = Arc::new(FontRegistry::new(false));
        let images = ImageStore::default();
        let decoders = DecoderKill::default();
        let cancel = Cancel::new();
        let frames = Some(FrameRange::new(0, last).unwrap().into());
        let mut primary = Stepper::start_with_runtime(
            bundle,
            StepSetup {
                scale: 1.0,
                props: None,
                composition: None,
                motion_blur: None,
                system_fonts: false,
                decoders: decoders.clone(),
                gpu: None,
                gpu_views: false,
                warnings: false,
                delay_timeout: Duration::from_secs(10),
                images: images.clone(),
            },
            StepRuntime {
                answers: answers.clone(),
                shared_fonts: Some(shared_fonts.clone()),
                audio_pass: false,
                frames,
                gpu_active: false,
                shared_bakes: None,
                shared_three_assets: None,
            },
            || false,
        )
        .unwrap();
        let mut out = Vec::new();
        if driver_count == 1 {
            for frame in 0..=last {
                let stepped = primary.step(frame, true).unwrap().unwrap();
                out.push((frame, stepped.key));
            }
        } else {
            let extra = ParallelDriverSetup {
                bundle: bundle.clone(),
                scale: 1.0,
                props: None,
                composition: None,
                motion_blur: None,
                system_fonts: false,
                decoders,
                gpu: None,
                gpu_active: false,
                delay_timeout: Duration::from_secs(10),
                images,
                answers,
                shared_bakes: None,
                shared_fonts,
                shared_three_assets: Some(primary.three.shared_assets()),
                frames,
                cancel,
                strict_gpu: false,
            };
            let profiler = Profiler::default();
            run_parallel_stepping(
                driver_count,
                &mut primary,
                extra,
                0,
                last,
                4,
                &|_| true,
                &|| false,
                &profiler,
                &mut |frame, stepped| {
                    out.push((frame, stepped.expect("painted frame").key));
                    Ok(())
                },
            )
            .unwrap();
        }
        out
    }

    #[test]
    fn parallel_stepping_matches_single_driver_bit_for_bit() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("parallel-determinism.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";

function LateAct() {
  const frame = useCurrentFrame();
  const mountedAt = frame();
  return (
    <AbsoluteFill>
      <View style={{ position: "absolute", left: 8 + mountedAt * 3, top: 10, width: 16, height: 16, backgroundColor: "#38bdf8" }} />
    </AbsoluteFill>
  );
}

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <View style={{ position: "absolute", left: frame() * 2, top: 4, width: 12, height: 12, backgroundColor: "#ef4444" }} />
      <Sequence from={6} durationInFrames={18}>
        <LateAct />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="det" width={128} height={64} fps={30} durationInFrames={24} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle = Arc::new(
            crate::bundle::compile_with(&entry, &CompileOptions { studio: true, ..CompileOptions::default() }).unwrap(),
        );
        assert!(bundle_can_parallel_step(&bundle), "test scene must support parallel stepping");

        let baseline = stepped_keys(&bundle, 1, 23);
        assert_eq!(baseline.len(), 24);
        for drivers in [2, 3, 4] {
            let actual = stepped_keys(&bundle, drivers, 23);
            assert_eq!(actual, baseline, "K={drivers} must produce bit-identical frame keys to K=1");
        }
    }

    const INLINE_CALLBACK_SCENE: &str = r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

const TABLE: number[] = [];
[3, 1, 2].forEach((n) => TABLE.push(n));

function smoothed(rows: number[][]) {
  const out = new Array(2).fill(0);
  for (let i = 0; i < rows.length; i++) rows[i].forEach((v, k) => (out[k] += v));
  return out;
}

function Scene() {
  const frame = useCurrentFrame();
  const width = () => {
    let total = 0;
    TABLE.forEach((n) => {
      total += n + frame();
    });
    const seen: number[] = [];
    const keep = (n: number) => seen.push(n);
    TABLE.map((n) => keep(n));
    Array.from({ length: 3 }, () => total++);
    let [low, high] = smoothed([[frame(), 1], [2, 3]]);
    [low, high] = [high, low];
    return total + seen.length + low + high;
  };
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <View style={{ position: "absolute", left: 0, top: 8, width: width(), height: 16, backgroundColor: "#38bdf8" }} />
    </AbsoluteFill>
  );
}

mount(() => <Composition id="inline" width={256} height={64} fps={30} durationInFrames={48} component={Scene} />);
"##;

    #[test]
    fn inline_callback_writes_step_identically_on_one_and_eight_drivers() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("inline-callbacks.tsx");
        std::fs::write(&entry, INLINE_CALLBACK_SCENE).unwrap();
        let bundle = Arc::new(
            crate::bundle::compile_with(&entry, &CompileOptions { studio: true, ..CompileOptions::default() }).unwrap(),
        );
        assert_eq!(parallel_driver_count(&bundle, 240, 1, 16, false, false), 8);

        let baseline = stepped_keys(&bundle, 1, 47);
        assert_eq!(baseline.len(), 48);
        assert_ne!(baseline[0].1, baseline[1].1, "the scene must change between frames");
        assert_eq!(stepped_keys(&bundle, 8, 47), baseline);
    }

    #[test]
    fn chunk_scheduler_routes_lanes_to_affine_mailboxes_in_contiguous_chunks() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();

        for (lanes, workers) in [(1, 4), (2, 4), (2, 5), (3, 3), (4, 2), (8, 3)] {
            for lane in 0..lanes {
                let range = affine_worker_range(lane, lanes, workers);
                assert!(!range.is_empty());
                assert!(range.end <= workers);
            }
        }

        let scheduler = ChunkScheduler::<u32>::new(2, 4, 3, 16, 32);
        for frame in 0..6 {
            scheduler.push(0, frame, false, &failures, &cancel).unwrap();
        }
        for frame in 100..106 {
            scheduler.push(1, frame, false, &failures, &cancel).unwrap();
        }

        let drained = {
            let state = scheduler.state.lock().unwrap();
            let mut per_worker = Vec::new();
            for mailbox in &state.mailboxes {
                let chunks: Vec<(usize, Vec<u32>)> =
                    mailbox.iter().map(|chunk| (chunk.lane, chunk.tasks.iter().copied().collect())).collect();
                per_worker.push(chunks);
            }
            per_worker
        };

        for entries in drained.iter().take(2) {
            assert!(!entries.is_empty());
            for (lane, frames) in entries {
                assert_eq!(*lane, 0);
                assert_eq!(frames.len(), 3);
                assert_eq!(frames[1], frames[0] + 1);
                assert_eq!(frames[2], frames[1] + 1);
            }
        }
        for entries in drained.iter().take(4).skip(2) {
            assert!(!entries.is_empty());
            for (lane, frames) in entries {
                assert_eq!(*lane, 1);
                assert_eq!(frames.len(), 3);
                assert_eq!(frames[1], frames[0] + 1);
                assert_eq!(frames[2], frames[1] + 1);
            }
        }

        let folded = ChunkScheduler::<u32>::new(4, 2, 4, 16, 32);
        for lane in 0..4 {
            for offset in 0..2 {
                folded.push(lane, (lane as u32) * 10 + offset, false, &failures, &cancel).unwrap();
            }
        }
        let state = folded.state.lock().unwrap();
        for chunk in &state.mailboxes[0] {
            assert_eq!(chunk.lane % 2, 0);
        }
        for chunk in &state.mailboxes[1] {
            assert_eq!(chunk.lane % 2, 1);
        }
    }

    #[test]
    fn chunk_scheduler_steals_back_half_tail_when_affine_worker_is_empty() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();

        let split = ChunkScheduler::<u32>::new(1, 2, 6, 8, 16);
        for frame in 0..6 {
            split.push(0, frame, false, &failures, &cancel).unwrap();
        }
        let (stolen, _guard) = split.try_pop(1).expect("idle worker steals back half");
        assert_eq!(stolen, 3);
        let (stolen_next, _guard2) = split.try_pop(1).expect("thief retains stolen tail");
        assert_eq!(stolen_next, 4);
        let (stolen_last, _guard3) = split.try_pop(1).expect("thief retains stolen tail");
        assert_eq!(stolen_last, 5);
        let (owner_first, _g4) = split.try_pop(0).expect("owner keeps front half");
        let (owner_second, _g5) = split.try_pop(0).expect("owner keeps front half");
        let (owner_third, _g6) = split.try_pop(0).expect("owner keeps front half");
        assert_eq!([owner_first, owner_second, owner_third], [0, 1, 2]);

        let whole = ChunkScheduler::<u32>::new(2, 2, 4, 16, 32);
        for frame in 0..8 {
            whole.push(0, frame, false, &failures, &cancel).unwrap();
        }
        let (stolen_chunk_first, _g7) = whole.try_pop(1).expect("idle worker steals back chunk");
        assert_eq!(stolen_chunk_first, 4);
        let (owner_chunk_first, _g8) = whole.try_pop(0).expect("owner keeps front chunk");
        assert_eq!(owner_chunk_first, 0);
    }

    #[test]
    fn chunk_scheduler_preserves_exact_order_under_out_of_order_completion() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let scheduler = ChunkScheduler::<(u32, u64)>::new(3, 4, 4, 4, 12);
        let results = Arc::new(Mutex::new(BTreeMap::<u32, u64>::new()));

        let total = 60u32;
        let expected: Vec<(u32, u64)> = (0..total).map(|frame| (frame, u64::from(frame) * 17 + 3)).collect();

        thread::scope(|scope| {
            for worker_id in 0..4 {
                let scheduler = Arc::clone(&scheduler);
                let results = Arc::clone(&results);
                scope.spawn(move || {
                    while let Some(((frame, payload), _guard)) = scheduler.pop(worker_id) {
                        if frame % 5 == 0 {
                            thread::sleep(Duration::from_millis(2));
                        }
                        results.lock().unwrap().insert(frame, payload);
                    }
                });
            }

            for &(frame, payload) in &expected {
                let lane = (frame / 20) as usize;
                scheduler.push(lane, (frame, payload), false, &failures, &cancel).unwrap();
            }
            scheduler.close();
        });

        let actual: Vec<(u32, u64)> = results.lock().unwrap().iter().map(|(&k, &v)| (k, v)).collect();
        assert_eq!(actual, expected);
        let state = scheduler.state.lock().unwrap();
        assert_eq!(state.total_queued, 0);
        assert!(state.in_flight.iter().all(|&count| count == 0));
    }

    #[test]
    fn chunk_scheduler_enforces_backpressure_and_wakes_on_release() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let scheduler = ChunkScheduler::<u32>::new(1, 2, 4, 2, 8);
        for frame in 0..4 {
            scheduler.push(0, frame, false, &failures, &cancel).unwrap();
        }
        let (first, guard_first) = scheduler.try_pop(0).unwrap();
        let (second, guard_second) = scheduler.try_pop(0).unwrap();
        assert_eq!([first, second], [0, 1]);
        assert!(scheduler.try_pop(0).is_none());
        assert!(scheduler.try_pop(1).is_none());

        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let waiter = Arc::clone(&scheduler);
            scope.spawn(move || {
                let (frame, _guard) = waiter.pop(0).unwrap();
                tx.send(frame).unwrap();
            });
            thread::sleep(Duration::from_millis(20));
            drop(guard_first);
            let woke = rx.recv_timeout(Duration::from_secs(2)).expect("waiter must wake on release");
            assert_eq!(woke, 2);
            drop(guard_second);
            scheduler.close();
        });
    }

    #[test]
    fn chunk_scheduler_unblocks_head_of_line_stall() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let scheduler = ChunkScheduler::<u32>::new(1, 2, 1, 2, 4);
        for frame in [0, 1, 2] {
            scheduler.push(0, frame, false, &failures, &cancel).unwrap();
        }
        let (first, guard_first) = scheduler.try_pop(0).unwrap();
        let (second, guard_second) = scheduler.try_pop(1).unwrap();
        assert_eq!([first, second], [0, 1]);
        scheduler.push(0, 3, false, &failures, &cancel).unwrap();
        struct CloseOnDrop<'a>(&'a ChunkScheduler<u32>);
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                self.0.close();
            }
        }
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let _close = CloseOnDrop(&scheduler);
            let idle = Arc::clone(&scheduler);
            let waiter = Arc::clone(&scheduler);
            scope.spawn(move || {
                let _ = idle.pop_matching_ordered(0, |&f| f == u32::MAX, Some(|&f: &u32| f));
            });
            let wait_deadline = Instant::now() + Duration::from_secs(2);
            while scheduler.state.lock().unwrap_or_else(PoisonError::into_inner).idle_workers < 1 {
                assert!(Instant::now() < wait_deadline, "idle worker did not park");
                thread::yield_now();
            }
            scope.spawn(move || {
                let (frame, _guard) = waiter.pop_matching_ordered(1, |_| true, Some(|&f: &u32| f)).unwrap();
                tx.send(frame).unwrap();
            });
            let woke = rx.recv_timeout(Duration::from_secs(2)).expect("head-of-line frame must unblock");
            assert_eq!(woke, 2);
            drop(guard_first);
            drop(guard_second);
            let (last, _guard_last) = scheduler.try_pop(0).expect("drain remaining frame");
            assert_eq!(last, 3);
        });
    }

    #[test]
    fn chunk_scheduler_abort_clears_stalled_queue_and_wakes_waiters() {
        let failures = FailureSlot::default();
        let cancel = Cancel::new();
        let token = Arc::new(());
        let scheduler = ChunkScheduler::<Arc<()>>::new(1, 2, 1, 2, 4);
        for _ in 0..3 {
            scheduler.push(0, Arc::clone(&token), false, &failures, &cancel).unwrap();
        }
        let (first, guard_first) = scheduler.try_pop(0).unwrap();
        let (second, guard_second) = scheduler.try_pop(1).unwrap();
        let (tx, rx) = mpsc::channel();
        thread::scope(|scope| {
            let waiter = Arc::clone(&scheduler);
            scope.spawn(move || {
                let result = waiter.pop_matching_ordered(1, |_| true, Some(|_: &Arc<()>| 0u32));
                tx.send(result.is_none()).unwrap();
            });
            thread::sleep(Duration::from_millis(20));
            scheduler.abort();
            let exited_empty = rx.recv_timeout(Duration::from_secs(2)).expect("waiter must wake on abort");
            assert!(exited_empty);
        });
        drop((first, guard_first, second, guard_second));
        assert_eq!(Arc::strong_count(&token), 1);
    }

    #[test]
    fn bundle_analysis_ignores_comments_text_and_shadowed_locals() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("shadowed.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  const effect = "glow";
  const cleanup = 2;
  const cfg = { effect, cleanup, label: "Promise setTimeout onScroll async ()" };
  return (
    <AbsoluteFill style={{ backgroundColor: "#111827" }}>
      <View style={{ width: 20 + frame() + cfg.cleanup, height: 20, backgroundColor: "#38bdf8" }} />
      <Text style={{ fontSize: 12, color: "#ffffff" }}>{cfg.label}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="shadowed" width={64} height={64} fps={30} durationInFrames={20} component={Scene} />);
"##,
        )
        .unwrap();
        let bundle =
            crate::bundle::compile_with(&entry, &CompileOptions { studio: true, ..CompileOptions::default() }).unwrap();
        assert!(bundle_can_direct_seek(&bundle), "shadowed locals and text strings must allow direct seek");
        assert!(bundle_can_parallel_step(&bundle), "shadowed locals and text strings must allow parallel step");
        assert!(!bundle_needs_layout_for_audio(&bundle), "plain text does not need layout for audio");
    }

    #[test]
    fn still_session_matches_render_still_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("session.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition, Sequence, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0f172a" }}>
      <View style={{ position: "absolute", left: frame() * 2, top: 8, width: 16, height: 16, backgroundColor: "#38bdf8" }} />
      <Sequence from={10} durationInFrames={20}>
        <View style={{ position: "absolute", left: 4, top: 32, width: 20 + frame(), height: 12, backgroundColor: "#f59e0b" }} />
      </Sequence>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="session" width={96} height={64} fps={30} durationInFrames={30} component={Scene} />);
"##,
        )
        .unwrap();

        let frames = [20u32, 0, 12, 20];
        let mut targets = Vec::new();
        for (index, &frame) in frames.iter().enumerate() {
            targets.push(StillTarget {
                frame,
                output: dir.path().join(format!("batch-{index}.png")),
                format: ImageFormat::Png,
                crop: None,
                scope: None,
                capture_list: true,
            });
        }
        let captures = render_stills(
            StillSessionConfig {
                entry: entry.clone(),
                bundle: None,
                composition: None,
                scale: 1.0,
                fps: None,
                props: None,
                motion_blur: None,
                system_fonts: false,
                cancel: Cancel::new(),
                delay_timeout: DriverOptions::default().delay_timeout,
                extensions: Extensions::default(),
                renderer: Renderer::Cpu,
                allow_software_gpu: false,
                allow_slow_cpu: false,
                interactive_cpu_prompt: false,
                studio: None,
                initial_frame: None,
                crop: None,
            },
            &targets,
        )
        .expect("render_stills");
        assert_eq!(captures.len(), frames.len());

        let mut session = StillSession::open(StillSessionConfig {
            entry: entry.clone(),
            bundle: None,
            composition: None,
            scale: 1.0,
            fps: None,
            props: None,
            motion_blur: None,
            system_fonts: false,
            cancel: Cancel::new(),
            delay_timeout: DriverOptions::default().delay_timeout,
            extensions: Extensions::default(),
            renderer: Renderer::Cpu,
            allow_software_gpu: false,
            allow_slow_cpu: false,
            interactive_cpu_prompt: false,
            studio: None,
            initial_frame: Some(20),
            crop: None,
        })
        .expect("open session");

        for (index, &frame) in frames.iter().enumerate() {
            let ref_path = dir.path().join(format!("ref-{index}.png"));
            let mut job = StillJob::new(&entry, &ref_path);
            job.frame = frame;
            job.renderer = Renderer::Cpu;
            render_still(&job).expect("render_still");
            let expected = std::fs::read(&ref_path).unwrap();

            assert_eq!(captures[index].summary.frame, frame);
            assert!(captures[index].list.is_some());
            assert_eq!(
                std::fs::read(&targets[index].output).unwrap(),
                expected,
                "render_stills frame {frame} matches render_still byte-for-byte"
            );

            let reused_path = dir.path().join(format!("reused-{index}.png"));
            let reused = session
                .render_frame(&StillTarget {
                    frame,
                    output: reused_path.clone(),
                    format: ImageFormat::Png,
                    crop: None,
                    scope: None,
                    capture_list: false,
                })
                .expect("reused render_frame");
            assert_eq!(reused.summary.frame, frame);
            assert_eq!(
                std::fs::read(&reused_path).unwrap(),
                expected,
                "StillSession out-of-order/repeat frame {frame} matches render_still byte-for-byte"
            );
        }
    }

    fn sample_path_workload() -> crate::three::SlowCpuWorkload {
        crate::three::SlowCpuWorkload {
            features: vec!["path tracing (64 samples, 4 bounces)".to_owned(), "caustics (photon mapping)".to_owned()],
            max_width: 1920,
            max_height: 1080,
            frames: 1800,
            has_path_tracing: true,
        }
    }

    #[test]
    fn cpu_slow_gate_refuses_non_tty_with_actionable_code_and_features() {
        let workload = sample_path_workload();
        for (renderer, expected_reason) in
            [(Renderer::Cpu, "--renderer cpu"), (Renderer::Auto, "--renderer auto fell back to CPU")]
        {
            let mut gate = CpuSlowGate::from_parts(renderer, false, false);
            let mut input = std::io::Cursor::new(b"y\n".as_slice());
            let mut err = Vec::new();
            let error = gate.gate_workload(&workload, false, &mut input, &mut err).expect_err("must refuse non-tty");
            assert_eq!(error.code(), crate::error::code::SLOW_CPU);
            let text = error.to_string();
            assert!(text.contains(expected_reason), "{text}");
            assert!(text.contains("path tracing (64 samples, 4 bounces)"), "{text}");
            assert!(text.contains("caustics (photon mapping)"), "{text}");
            assert!(text.contains("1920x1080, 1800 frames"), "{text}");
            assert!(text.contains("--renderer gpu"), "{text}");
            assert!(text.contains("--allow-slow-cpu"), "{text}");
            assert!(text.contains("allow_slow_cpu: true"), "{text}");
            assert!(text.contains("SUPERMOTION_ALLOW_SLOW_CPU=1"), "{text}");
            assert!(err.is_empty(), "non-tty refusal must not write interactive prompt");
            assert_eq!(input.position(), 0, "non-tty refusal must not read stdin");
        }
    }

    #[test]
    fn cpu_slow_gate_allows_when_opted_in() {
        let workload = sample_path_workload();
        let mut gate = CpuSlowGate::from_parts(Renderer::Cpu, true, false);
        let mut input = std::io::Cursor::new(b"".as_slice());
        let mut err = Vec::new();
        gate.gate_workload(&workload, false, &mut input, &mut err).expect("allow_slow_cpu opts in");
        assert!(err.is_empty());
    }

    fn sample_heavy_3d_workload() -> crate::three::SlowCpuWorkload {
        crate::three::SlowCpuWorkload {
            features: vec!["depth of field (dof)".to_owned(), "SSAO ambient occlusion".to_owned()],
            max_width: 1080,
            max_height: 1920,
            frames: 300,
            has_path_tracing: false,
        }
    }

    #[test]
    fn cpu_slow_gate_warns_once_and_continues_for_non_pathtraced_videos() {
        let heavy = sample_heavy_3d_workload();
        for is_tty in [false, true] {
            let mut gate = CpuSlowGate::from_parts(Renderer::Cpu, false, is_tty);
            let mut input = std::io::Cursor::new(b"n\n".as_slice());
            let mut err = Vec::new();
            gate.gate_workload(&heavy, is_tty, &mut input, &mut err).expect("must continue without refusing");
            assert!(gate.warned);
            assert!(!gate.consented);
            assert!(err.is_empty(), "must not write interactive prompt for non-pathtraced video");
            assert_eq!(input.position(), 0, "must not read stdin for non-pathtraced video");

            gate.gate_workload(&heavy, is_tty, &mut input, &mut err).expect("second call stays allowed");
            assert!(gate.warned);
            assert!(!gate.consented);

            let path = sample_path_workload();
            let error = gate.gate_workload(&path, false, &mut input, &mut err).expect_err("path tracing still refused");
            assert_eq!(error.code(), crate::error::code::SLOW_CPU);
        }

        let mut opted_in = CpuSlowGate::from_parts(Renderer::Cpu, true, false);
        let mut input = std::io::Cursor::new(b"".as_slice());
        let mut err = Vec::new();
        opted_in.gate_workload(&heavy, false, &mut input, &mut err).expect("allow_slow_cpu silences warning");
        assert!(!opted_in.warned);
    }

    #[test]
    fn cpu_slow_gate_prompts_interactive_tty_and_remembers_consent() {
        let workload = sample_path_workload();
        for reply in [b"y\n".as_slice(), b"YES\r\n".as_slice()] {
            let mut gate = CpuSlowGate::from_parts(Renderer::Auto, false, true);
            let mut input = std::io::Cursor::new(reply);
            let mut err = Vec::new();
            gate.gate_workload(&workload, true, &mut input, &mut err).expect("yes approves");
            let prompt = String::from_utf8(err).expect("utf8");
            assert!(prompt.contains("path tracing (64 samples, 4 bounces)"), "{prompt}");
            assert!(prompt.contains("caustics (photon mapping)"), "{prompt}");
            assert!(prompt.contains("1920x1080, 1800 frames"), "{prompt}");
            assert!(prompt.contains("[y/N] Continue on CPU?"), "{prompt}");

            let mut second_input = std::io::Cursor::new(b"n\n".as_slice());
            let mut second_err = Vec::new();
            gate.gate_workload(&workload, true, &mut second_input, &mut second_err).expect("consent reused");
            assert!(second_err.is_empty(), "must not prompt a second time after consent");
        }

        for reply in [b"n\n".as_slice(), b"\n".as_slice(), b"".as_slice(), b"nope\n".as_slice()] {
            let mut gate = CpuSlowGate::from_parts(Renderer::Cpu, false, true);
            let mut input = std::io::Cursor::new(reply);
            let mut err = Vec::new();
            let error = gate.gate_workload(&workload, true, &mut input, &mut err).expect_err("declined");
            assert_eq!(error.code(), crate::error::code::SLOW_CPU);
            let text = error.to_string();
            assert!(text.contains("--allow-slow-cpu") && text.contains("--renderer gpu"), "{text}");
            let prompt = String::from_utf8(err).expect("utf8");
            assert!(prompt.contains("[y/N] Continue on CPU?"), "{prompt}");
        }
    }
}
