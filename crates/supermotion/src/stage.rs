use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use nsh_media::{DecoderKill, Frame};
use nsh_render::FontRegistry;
use nsh_scene::display::{DisplayList, Rgba};
use serde_json::Value;

use crate::{
    Cancel, EditDocument, Error, MotionBlur,
    assets::AssetResolver,
    bundle::Bundle,
    render::{FramePainter, Renderer, StepSetup, Stepped, Stepper},
    studio_edits::{self, ImageCache, StageParts, View},
};

const PREFETCH: u32 = 30;
pub(crate) const CACHE_BYTES: usize = 256 * 1024 * 1024;
const STEPPED_CACHE_BYTES: usize = 64 * 1024 * 1024;
const STEPPED_CACHE_ENTRIES: usize = 512;
const MAX_CHECKPOINTS: usize = 8;
const LOOKBEHIND_FRAMES: u32 = 16;
const CHECKPOINT_MIN_DURATION: u32 = 32;
const CHECKPOINT_CHUNK: u32 = 8;
const CHECKPOINT_QUIET: Duration = Duration::from_millis(150);
const JPEG_QUALITY: u8 = 85;
pub(crate) const STAGE_WAIT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Format {
    Png,
    Jpeg,
}

#[derive(Clone, Default)]
pub(crate) struct DecoderGroup(Arc<Mutex<DecoderGroupState>>);

#[derive(Default)]
struct DecoderGroupState {
    next_id: u64,
    entries: Vec<(u64, DecoderKill)>,
}

impl DecoderGroup {
    pub(crate) fn register(&self) -> (u64, DecoderKill) {
        let kill = DecoderKill::default();
        let mut state = lock(&self.0);
        state.next_id += 1;
        let id = state.next_id;
        state.entries.push((id, kill.clone()));
        (id, kill)
    }

    pub(crate) fn remove(&self, id: u64) {
        lock(&self.0).entries.retain(|(entry_id, _)| *entry_id != id);
    }

    pub(crate) fn kill_all(&self) {
        let kills: Vec<DecoderKill> = lock(&self.0).entries.iter().map(|(_, kill)| kill.clone()).collect();
        for kill in kills {
            kill.kill_all();
        }
    }
}

pub(crate) struct Stage {
    pub(crate) id: u64,
    pub(crate) requests: Sender<Request>,
    pub(crate) retired: Cancel,
    pub(crate) decoders: DecoderGroup,
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.retired.cancel();
        self.decoders.kill_all();
    }
}

pub(crate) struct StageThread {
    pub(crate) handle: JoinHandle<()>,
    pub(crate) decoders: DecoderGroup,
}

pub(crate) fn end_stages(mut running: Vec<StageThread>) {
    let deadline = Instant::now() + STAGE_WAIT;
    loop {
        let (finished, still): (Vec<StageThread>, Vec<StageThread>) =
            running.into_iter().partition(|thread| thread.handle.is_finished());
        for thread in finished {
            let _ = thread.handle.join();
        }
        running = still;
        if running.is_empty() || Instant::now() >= deadline {
            return;
        }
        for thread in &running {
            thread.decoders.kill_all();
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn join_within(handle: JoinHandle<()>, limit: Duration) {
    let deadline = Instant::now() + limit;
    while !handle.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FrameKey {
    pub(crate) version: u64,
    pub(crate) composition: String,
    pub(crate) frame: u32,
    pub(crate) scale: u32,
    pub(crate) format: Format,
    pub(crate) edits: u64,
    pub(crate) hidden: Arc<str>,
}

fn hidden_ids(hidden: &str) -> Vec<String> {
    if hidden.is_empty() { Vec::new() } else { hidden.split(',').map(str::to_owned).collect() }
}

pub(crate) struct FrameCache<K: Ord + Clone> {
    budget: usize,
    used: usize,
    clock: u64,
    entries: BTreeMap<K, (Arc<Vec<u8>>, u64)>,
    by_age: BTreeMap<u64, K>,
}

impl<K: Ord + Clone> FrameCache<K> {
    pub(crate) fn new(budget: usize) -> Self {
        Self { budget, used: 0, clock: 0, entries: BTreeMap::new(), by_age: BTreeMap::new() }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<Arc<Vec<u8>>> {
        let (bytes, age) = self.entries.get_mut(key)?;
        let old = *age;
        self.clock += 1;
        *age = self.clock;
        let bytes = bytes.clone();
        self.by_age.remove(&old);
        self.by_age.insert(self.clock, key.clone());
        Some(bytes)
    }

    fn insert(&mut self, key: K, bytes: Vec<u8>) -> Arc<Vec<u8>> {
        let bytes = Arc::new(bytes);
        if let Some((old, age)) = self.entries.remove(&key) {
            self.used -= old.len();
            self.by_age.remove(&age);
        }
        if bytes.len() > self.budget {
            return bytes;
        }
        while self.used + bytes.len() > self.budget {
            let Some((_, oldest)) = self.by_age.pop_first() else { break };
            if let Some((old, _)) = self.entries.remove(&oldest) {
                self.used -= old.len();
            }
        }
        self.clock += 1;
        self.used += bytes.len();
        self.entries.insert(key.clone(), (bytes.clone(), self.clock));
        self.by_age.insert(self.clock, key);
        bytes
    }

    fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let Self { entries, by_age, used, .. } = self;
        entries.retain(|key, (bytes, age)| {
            if keep(key) {
                true
            } else {
                *used -= bytes.len();
                by_age.remove(age);
                false
            }
        });
    }

    #[cfg(test)]
    fn used(&self) -> usize {
        self.used
    }
}

#[derive(Clone)]
struct CachedStep {
    stepped: Arc<Stepped>,
    fonts: Arc<FontRegistry>,
}

struct SteppedCache {
    max_bytes: usize,
    max_entries: usize,
    used: usize,
    clock: u64,
    entries: BTreeMap<(u32, u32), (CachedStep, usize, u64)>,
    by_age: BTreeMap<u64, (u32, u32)>,
}

impl SteppedCache {
    fn new(max_bytes: usize, max_entries: usize) -> Self {
        Self { max_bytes, max_entries, used: 0, clock: 0, entries: BTreeMap::new(), by_age: BTreeMap::new() }
    }

    fn get(&mut self, key: (u32, u32)) -> Option<CachedStep> {
        let (step, _, age) = self.entries.get_mut(&key)?;
        let old = *age;
        self.clock += 1;
        *age = self.clock;
        let step = step.clone();
        self.by_age.remove(&old);
        self.by_age.insert(self.clock, key);
        Some(step)
    }

    fn insert(&mut self, key: (u32, u32), step: CachedStep) {
        let bytes = stepped_bytes(&step.stepped);
        if let Some((_, old_bytes, age)) = self.entries.remove(&key) {
            self.used -= old_bytes;
            self.by_age.remove(&age);
        }
        if bytes > self.max_bytes || self.max_entries == 0 {
            return;
        }
        while self.entries.len() >= self.max_entries || self.used + bytes > self.max_bytes {
            let Some((_, oldest)) = self.by_age.pop_first() else { break };
            if let Some((_, old_bytes, _)) = self.entries.remove(&oldest) {
                self.used -= old_bytes;
            }
        }
        self.clock += 1;
        self.used += bytes;
        self.entries.insert(key, (step, bytes, self.clock));
        self.by_age.insert(self.clock, key);
    }

    #[cfg(test)]
    fn used(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

fn stepped_bytes(stepped: &Stepped) -> usize {
    let mut total = 128usize;
    for (list, _) in &stepped.parts {
        total = total.saturating_add(256).saturating_add(list.len().saturating_mul(128));
        list.visit(&mut |item| {
            if let nsh_scene::DisplayItem::Image(image) = item
                && let Some(pixels) = &image.pixels
            {
                let bytes = (pixels.width as usize).saturating_mul(pixels.height as usize).saturating_mul(4);
                total = total.saturating_add(bytes);
            }
        });
    }
    total
}

#[derive(Clone, Debug)]
pub(crate) enum Reply {
    Frame(Arc<Vec<u8>>),
    Refused(StageError),
    Superseded,
}

#[derive(Clone, Debug)]
pub(crate) enum StageError {
    Stopped(&'static str),
    Failed { code: &'static str, message: String, cancelled: bool },
}

impl StageError {
    pub(crate) fn gone() -> Self {
        Self::Stopped("the stage stopped")
    }
}

impl From<Error> for StageError {
    fn from(error: Error) -> Self {
        Self::Failed { code: error.code(), message: error.to_string(), cancelled: matches!(error, Error::Cancelled) }
    }
}

pub(crate) struct Answer(Option<Box<dyn FnOnce(Reply) + Send>>);

impl Answer {
    pub(crate) fn new(deliver: impl FnOnce(Reply) + Send + 'static) -> Self {
        Self(Some(Box::new(deliver)))
    }

    fn send(mut self, reply: Reply) {
        if let Some(deliver) = self.0.take() {
            deliver(reply);
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(deliver) = self.0.take() {
            deliver(Reply::Refused(StageError::gone()));
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Edits {
    pub(crate) version: u64,
    pub(crate) document: Option<Arc<EditDocument>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Wanted {
    pub(crate) frame: u32,
    pub(crate) scale: f32,
    pub(crate) format: Format,
    pub(crate) hidden: Arc<str>,
    pub(crate) edits: Edits,
}

impl Wanted {
    fn is(&self, other: &Self) -> bool {
        self.frame == other.frame
            && self.scale.to_bits() == other.scale.to_bits()
            && self.format == other.format
            && self.hidden == other.hidden
            && self.edits.version == other.edits.version
    }

    pub(crate) fn key(&self, version: u64, composition: &str) -> FrameKey {
        FrameKey {
            version,
            composition: composition.to_owned(),
            frame: self.frame,
            scale: self.scale.to_bits(),
            format: self.format,
            edits: self.edits.version,
            hidden: self.hidden.clone(),
        }
    }
}

pub(crate) struct Request {
    pub(crate) wanted: Wanted,
    pub(crate) cancel: Cancel,
    pub(crate) reply: Answer,
}

pub(crate) struct StageJob {
    pub(crate) bundle: Arc<Bundle>,
    pub(crate) composition: String,
    pub(crate) props: Option<Value>,
    pub(crate) version: u64,
    pub(crate) duration: u32,
    pub(crate) size: (f32, f32),
    pub(crate) root: PathBuf,
    pub(crate) fonts: Arc<Mutex<Option<Arc<FontRegistry>>>>,
    pub(crate) stop: Cancel,
    pub(crate) retired: Cancel,
    pub(crate) cache: Arc<Mutex<FrameCache<FrameKey>>>,
    pub(crate) requests: Receiver<Request>,
    pub(crate) gpu: Arc<nsh_render::Gpu>,
    pub(crate) renderer: Renderer,
    pub(crate) decoders: DecoderGroup,
    pub(crate) system_fonts: bool,
    pub(crate) motion_blur: Option<MotionBlur>,
}

const IDLE_WAIT: Duration = Duration::from_millis(50);

pub(crate) fn run_stage(job: StageJob) {
    let mut worker = Worker::new(job);
    let requests = worker.requests.take().expect("stage requests");
    let mut queue: Vec<Request> = Vec::new();
    while !worker.halted() {
        if serve_queued(&mut worker, &requests, &mut queue) {
            continue;
        }
        if worker.prefetch_due() {
            worker.prefetch_one(&requests, &mut queue);
            continue;
        }
        if worker.build_checkpoints(&requests, &mut queue) {
            continue;
        }
        match requests.recv_timeout(IDLE_WAIT) {
            Ok(request) => queue.push(request),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn serve_queued(worker: &mut Worker, requests: &Receiver<Request>, queue: &mut Vec<Request>) -> bool {
    queue.extend(requests.try_iter());
    let Some(request) = queue.pop() else {
        return false;
    };
    let mut twins = Vec::new();
    for older in queue.drain(..) {
        if older.wanted.is(&request.wanted) {
            twins.push(older);
        } else {
            older.reply.send(Reply::Superseded);
        }
    }
    if request.cancel.is_cancelled() && twins.iter().all(|twin| twin.cancel.is_cancelled()) {
        return true;
    }
    let answer = worker.answer(&request, requests, queue);
    request.reply.send(answer.clone());
    for twin in twins {
        twin.reply.send(answer.clone());
    }
    true
}

struct Decoding {
    id: u64,
    kill: DecoderKill,
    group: DecoderGroup,
}

impl Decoding {
    fn of(group: &DecoderGroup) -> Self {
        let (id, kill) = group.register();
        Self { id, kill, group: group.clone() }
    }
}

impl Drop for Decoding {
    fn drop(&mut self) {
        self.kill.kill_all();
        self.group.remove(self.id);
    }
}

struct Engine {
    _decoding: Decoding,
    scale_bits: u32,
    stepper: Stepper,
    painter: FramePainter,
    next: u32,
}

struct Edited {
    _decoding: Decoding,
    stage: studio_edits::Stage,
    version: u64,
    scale_bits: u32,
    fonts: Arc<FontRegistry>,
}

impl Engine {
    fn start(worker: &Worker, scale: f32) -> Result<Self, Error> {
        let stop = worker.stop.clone();
        let retired = worker.retired.clone();
        let decoding = Decoding::of(&worker.decoders);
        let stepper = Stepper::start(
            &worker.bundle,
            StepSetup {
                scale,
                props: worker.props.as_ref(),
                composition: Some(&worker.composition),
                motion_blur: worker.motion_blur,
                system_fonts: worker.system_fonts,
                decoders: decoding.kill.clone(),
                gpu: Some(worker.gpu.clone()),
                gpu_views: true,
                warnings: true,
                delay_timeout: crate::DriverOptions::default().delay_timeout,
                images: worker.images.clone(),
            },
            move || stop.is_cancelled() || retired.is_cancelled(),
        )?;
        let fonts = stepper.fonts();
        let painter = FramePainter::new(
            &stepper.assets(),
            fonts.clone(),
            worker.gpu.clone(),
            worker.images.clone(),
            worker.renderer,
        );
        *lock(&worker.fonts) = Some(fonts);
        Ok(Self { scale_bits: scale.to_bits(), stepper, painter, next: 0, _decoding: decoding })
    }

    fn skip(&mut self) -> Result<(), Error> {
        self.stepper.step(self.next, false)?;
        self.next += 1;
        Ok(())
    }

    fn step_and_capture(&mut self) -> Result<CachedStep, Error> {
        let stepped = self
            .stepper
            .step(self.next, true)?
            .ok_or_else(|| Error::engine("the stepper built no lists for a frame it painted"))?;
        self.next += 1;
        Ok(CachedStep { stepped: Arc::new(stepped), fonts: self.stepper.fonts() })
    }
}

fn paint_with(painter: &mut FramePainter, stepped: &Stepped, overlay: &DisplayList) -> Result<Frame, Error> {
    if overlay.is_empty() {
        return painter.paint(stepped);
    }
    painter.paint(&studio_edits::stepped_with(stepped, overlay))
}

fn encode(frame: &Frame, format: Format) -> Result<Vec<u8>, Error> {
    Ok(match format {
        Format::Png => nsh_media::encode_png(frame)?,
        Format::Jpeg => nsh_media::encode_jpeg(&nsh_media::flatten_over_black(frame)?, JPEG_QUALITY)?,
    })
}

#[cfg(test)]
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct WorkerStats {
    stepped_cache_hits: u64,
    engine_starts: u64,
}

struct Worker {
    bundle: Arc<Bundle>,
    composition: String,
    props: Option<Value>,
    version: u64,
    duration: u32,
    size: (f32, f32),
    fonts: Arc<Mutex<Option<Arc<FontRegistry>>>>,
    sources: ImageCache,
    root: PathBuf,
    fps: Option<f64>,
    edited: Option<Edited>,
    stop: Cancel,
    retired: Cancel,
    cache: Arc<Mutex<FrameCache<FrameKey>>>,
    requests: Option<Receiver<Request>>,
    gpu: Arc<nsh_render::Gpu>,
    renderer: Renderer,
    system_fonts: bool,
    motion_blur: Option<MotionBlur>,
    images: nsh_render::ImageStore,
    decoders: DecoderGroup,
    assets: Option<AssetResolver>,
    engines: Vec<Engine>,
    checkpoint_builder: Option<(u32, Engine)>,
    stepped_cache: SteppedCache,
    cached_painter: Option<(Arc<FontRegistry>, FramePainter)>,
    last: Option<Wanted>,
    answered_at: Option<Instant>,
    prefetch_next: u32,
    #[cfg(test)]
    stats: WorkerStats,
}

impl Worker {
    fn new(job: StageJob) -> Self {
        let sources = ImageCache::new(&job.root);
        Self {
            bundle: job.bundle,
            composition: job.composition,
            props: job.props,
            version: job.version,
            duration: job.duration,
            size: job.size,
            fonts: job.fonts,
            sources,
            root: job.root,
            fps: None,
            edited: None,
            stop: job.stop,
            retired: job.retired,
            cache: job.cache,
            requests: Some(job.requests),
            gpu: job.gpu,
            renderer: job.renderer,
            system_fonts: job.system_fonts,
            motion_blur: job.motion_blur,
            images: nsh_render::ImageStore::default(),
            decoders: job.decoders,
            assets: None,
            engines: Vec::new(),
            checkpoint_builder: None,
            stepped_cache: SteppedCache::new(STEPPED_CACHE_BYTES, STEPPED_CACHE_ENTRIES),
            cached_painter: None,
            last: None,
            answered_at: None,
            prefetch_next: 0,
            #[cfg(test)]
            stats: WorkerStats::default(),
        }
    }

    fn note_stepped_hit(&mut self) {
        #[cfg(test)]
        {
            self.stats.stepped_cache_hits += 1;
        }
    }

    fn note_engine_start(&mut self) {
        #[cfg(test)]
        {
            self.stats.engine_starts += 1;
        }
    }

    fn halted(&self) -> bool {
        self.stop.is_cancelled() || self.retired.is_cancelled()
    }

    fn key(&self, wanted: &Wanted) -> FrameKey {
        wanted.key(self.version, &self.composition)
    }

    fn overlay(&mut self, wanted: &Wanted, fonts: &Arc<FontRegistry>) -> Result<DisplayList, Error> {
        let scale = wanted.scale;
        let Some(document) = &wanted.edits.document else {
            return Ok(DisplayList::new(nsh_scene::display::Size::new(0.0, 0.0), scale, Rgba::TRANSPARENT));
        };
        let mut hidden = hidden_ids(&wanted.hidden);
        hidden.extend(studio_edits::missing_images(document, &self.sources).into_iter().map(|missing| missing.id));
        let kept = self
            .edited
            .take()
            .filter(|edited| edited.scale_bits == scale.to_bits() && Arc::ptr_eq(&edited.fonts, fonts));
        let edited = match kept {
            Some(mut edited) => {
                if edited.version != wanted.edits.version {
                    edited.stage.revise(document.clone());
                    edited.version = wanted.edits.version;
                }
                edited
            }
            None => self.edit(document.clone(), wanted, fonts)?,
        };
        self.edited.insert(edited).stage.frame_as_files_are_now(wanted.frame, &hidden)
    }

    fn edit(
        &mut self,
        document: Arc<EditDocument>,
        wanted: &Wanted,
        fonts: &Arc<FontRegistry>,
    ) -> Result<Edited, Error> {
        let decoding = Decoding::of(&self.decoders);
        let view = View { width: self.size.0, height: self.size.1, scale: wanted.scale, video_fps: self.fps };
        let parts = StageParts {
            root: self.root.clone(),
            view,
            frames: self.duration,
            fonts: fonts.clone(),
            assets: &self.assets()?,
            decoders: decoding.kill.clone(),
        };
        Ok(Edited {
            stage: studio_edits::Stage::new(document, parts),
            version: wanted.edits.version,
            scale_bits: wanted.scale.to_bits(),
            fonts: fonts.clone(),
            _decoding: decoding,
        })
    }

    fn assets(&mut self) -> Result<AssetResolver, Error> {
        if let Some(assets) = &self.assets {
            return Ok(assets.clone());
        }
        let assets = AssetResolver::new(self.bundle.asset_root(), self.bundle.extensions.ui_sets())?;
        Ok(self.assets.insert(assets).clone())
    }

    fn paint_and_capture(&mut self, engine: &mut Engine, wanted: &Wanted) -> Result<(CachedStep, Vec<u8>), Error> {
        let cached = engine.step_and_capture()?;
        let overlay = self.overlay(wanted, &cached.fonts)?;
        let frame = paint_with(&mut engine.painter, &cached.stepped, &overlay)?;
        Ok((cached, encode(&frame, wanted.format)?))
    }

    fn answer(&mut self, request: &Request, requests: &Receiver<Request>, queue: &mut Vec<Request>) -> Reply {
        let key = self.key(&request.wanted);
        let cached = lock(&self.cache).get(&key);
        let bytes = match cached {
            Some(bytes) => bytes,
            None => match self.render(request, requests, queue) {
                Ok(Some(encoded)) => lock(&self.cache).insert(key, encoded),
                Ok(None) => return Reply::Superseded,
                Err(failure) => return Reply::Refused(failure),
            },
        };
        self.last = Some(request.wanted.clone());
        self.answered_at = Some(Instant::now());
        self.prefetch_next = request.wanted.frame + 1;
        Reply::Frame(bytes)
    }

    fn take_engine(&mut self, frame: u32, scale: f32) -> Result<Engine, Error> {
        let scale_bits = scale.to_bits();
        self.park_builder_of_other_scale(scale_bits);
        let pool_best = self
            .engines
            .iter()
            .enumerate()
            .filter(|(_, engine)| engine.scale_bits == scale_bits && engine.next <= frame)
            .max_by_key(|(_, engine)| engine.next)
            .map(|(index, engine)| (index, engine.next));
        let builder_next = self
            .checkpoint_builder
            .as_ref()
            .filter(|(_, engine)| engine.scale_bits == scale_bits)
            .map(|(_, engine)| engine.next)
            .filter(|&next| next <= frame);
        let engine = match (pool_best, builder_next) {
            (Some((_, pool_next)), Some(builder_n)) if builder_n > pool_next => {
                self.checkpoint_builder.take().expect("builder").1
            }
            (Some((index, _)), _) => self.engines.remove(index),
            (None, Some(_)) => self.checkpoint_builder.take().expect("builder").1,
            (None, None) => {
                self.note_engine_start();
                Engine::start(self, scale)?
            }
        };
        if self.assets.is_none() {
            self.assets = Some(engine.stepper.assets());
            self.fps = Some(engine.stepper.meta().fps);
        }
        Ok(engine)
    }

    fn park_builder_of_other_scale(&mut self, scale_bits: u32) {
        if self.checkpoint_builder.as_ref().is_some_and(|(_, engine)| engine.scale_bits != scale_bits)
            && let Some((_, engine)) = self.checkpoint_builder.take()
        {
            self.park_engine(engine);
        }
    }

    fn park_engine(&mut self, engine: Engine) {
        if engine.next >= self.duration {
            return;
        }
        let active_next = engine.next;
        let scale_bits = engine.scale_bits;
        if let Some(existing) =
            self.engines.iter().position(|other| other.next == active_next && other.scale_bits == scale_bits)
        {
            self.engines[existing] = engine;
            return;
        }
        self.engines.push(engine);
        self.engines.sort_by_key(|other| other.next);
        while self.engines.len() > MAX_CHECKPOINTS {
            let Some(evict) = pick_eviction_index(&self.engines, active_next, self.duration) else {
                break;
            };
            self.engines.remove(evict);
        }
    }

    fn paint_cached(&mut self, cached: &CachedStep, wanted: &Wanted) -> Result<Vec<u8>, Error> {
        let overlay = self.overlay(wanted, &cached.fonts)?;
        let assets = self.assets()?;
        let painter = match &mut self.cached_painter {
            Some((fonts, painter)) if Arc::ptr_eq(fonts, &cached.fonts) => painter,
            slot => {
                let painter = FramePainter::new(
                    &assets,
                    cached.fonts.clone(),
                    self.gpu.clone(),
                    self.images.clone(),
                    self.renderer,
                );
                &mut slot.insert((cached.fonts.clone(), painter)).1
            }
        };
        let painted = paint_with(painter, &cached.stepped, &overlay)?;
        encode(&painted, wanted.format)
    }

    fn render(
        &mut self,
        request: &Request,
        requests: &Receiver<Request>,
        queue: &mut Vec<Request>,
    ) -> Result<Option<Vec<u8>>, StageError> {
        let wanted = &request.wanted;
        let Wanted { frame, scale, .. } = *wanted;
        let scale_bits = scale.to_bits();
        if let Some(cached) = self.stepped_cache.get((frame, scale_bits)) {
            self.note_stepped_hit();
            return Ok(Some(self.paint_cached(&cached, wanted)?));
        }
        let is_backward = self.last.as_ref().is_some_and(|last| frame < last.frame);
        let mut engine = self.take_engine(frame, scale)?;
        let capture_from = if is_backward { frame.saturating_sub(LOOKBEHIND_FRAMES) } else { frame };
        while engine.next < frame {
            queue.extend(requests.try_iter());
            let abandoned = request.cancel.is_cancelled() && queue.is_empty();
            if abandoned || queue.iter().any(|pending| !pending.wanted.is(wanted)) {
                self.park_engine(engine);
                return Ok(None);
            }
            if self.halted() {
                return Err(StageError::Stopped("the preview stopped"));
            }
            if engine.next >= capture_from {
                let step_frame = engine.next;
                let captured = engine.step_and_capture()?;
                self.stepped_cache.insert((step_frame, scale_bits), captured);
            } else {
                engine.skip()?;
            }
        }
        let (cached, bytes) = self.paint_and_capture(&mut engine, wanted)?;
        self.stepped_cache.insert((frame, scale_bits), cached);
        self.park_engine(engine);
        Ok(Some(bytes))
    }

    fn prefetch_due(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|last| self.prefetch_next <= last.frame + PREFETCH && self.prefetch_next < self.duration)
    }

    fn prefetch_one(&mut self, requests: &Receiver<Request>, queue: &mut Vec<Request>) {
        let Some(last) = self.last.clone() else { return };
        let frame = self.prefetch_next;
        self.prefetch_next += 1;
        let wanted = Wanted { frame, ..last };
        let key = self.key(&wanted);
        if lock(&self.cache).contains(&key) {
            return;
        }
        let scale_bits = wanted.scale.to_bits();
        if let Some(cached) = self.stepped_cache.get((frame, scale_bits)) {
            if let Ok(bytes) = self.paint_cached(&cached, &wanted) {
                lock(&self.cache).insert(key, bytes);
            }
            return;
        }
        let Some(index) = self
            .engines
            .iter()
            .enumerate()
            .filter(|(_, engine)| engine.scale_bits == scale_bits && engine.next <= frame && frame - engine.next <= 2)
            .max_by_key(|(_, engine)| engine.next)
            .map(|(index, _)| index)
        else {
            return;
        };
        let mut engine = self.engines.remove(index);
        while engine.next < frame {
            queue.extend(requests.try_iter());
            if !queue.is_empty() || self.halted() {
                self.park_engine(engine);
                return;
            }
            if engine.skip().is_err() {
                self.last = None;
                return;
            }
        }
        queue.extend(requests.try_iter());
        if !queue.is_empty() || self.halted() {
            self.park_engine(engine);
            return;
        }
        match self.paint_and_capture(&mut engine, &wanted) {
            Ok((cached, bytes)) => {
                self.stepped_cache.insert((frame, scale_bits), cached);
                lock(&self.cache).insert(key, bytes);
                self.park_engine(engine);
            }
            Err(_) => self.last = None,
        }
    }

    fn checkpoint_due(&self) -> bool {
        self.last.as_ref().is_some_and(|last| {
            self.duration > CHECKPOINT_MIN_DURATION
                && (self.checkpoint_builder.is_some()
                    || next_checkpoint_target(&self.engines, last.scale.to_bits(), last.frame, self.duration).is_some())
        })
    }

    fn quiet(&self) -> bool {
        self.answered_at.is_none_or(|at| at.elapsed() >= CHECKPOINT_QUIET)
    }

    fn build_checkpoints(&mut self, requests: &Receiver<Request>, queue: &mut Vec<Request>) -> bool {
        if !self.checkpoint_due() || (self.checkpoint_builder.is_none() && !self.quiet()) {
            return false;
        }
        self.checkpoint_step(requests, queue);
        true
    }

    fn checkpoint_step(&mut self, requests: &Receiver<Request>, queue: &mut Vec<Request>) {
        let Some(last) = self.last.clone() else {
            self.checkpoint_builder = None;
            return;
        };
        let scale_bits = last.scale.to_bits();
        self.park_builder_of_other_scale(scale_bits);
        let (target, mut engine) = match self.checkpoint_builder.take() {
            Some((target, engine)) => {
                if target >= last.frame || engine.next > target {
                    self.park_engine(engine);
                    return;
                }
                (target, engine)
            }
            None => {
                let Some(target) = next_checkpoint_target(&self.engines, scale_bits, last.frame, self.duration) else {
                    return;
                };
                match Engine::start(self, last.scale) {
                    Ok(engine) => {
                        self.note_engine_start();
                        if self.assets.is_none() {
                            self.assets = Some(engine.stepper.assets());
                        }
                        (target, engine)
                    }
                    Err(_) => {
                        self.last = None;
                        return;
                    }
                }
            }
        };
        for _ in 0..CHECKPOINT_CHUNK {
            if engine.next >= target {
                break;
            }
            queue.extend(requests.try_iter());
            if !queue.is_empty() {
                self.park_engine(engine);
                return;
            }
            if self.halted() {
                return;
            }
            if engine.skip().is_err() {
                self.last = None;
                return;
            }
        }
        if engine.next >= target {
            self.park_engine(engine);
        } else {
            self.checkpoint_builder = Some((target, engine));
        }
    }
}

fn pick_eviction_index(engines: &[Engine], active_next: u32, duration: u32) -> Option<usize> {
    let mut best: Option<(u32, usize)> = None;
    for (index, engine) in engines.iter().enumerate() {
        if engine.next == active_next {
            continue;
        }
        let scale_bits = engine.scale_bits;
        let left =
            engines[..index].iter().rev().find(|other| other.scale_bits == scale_bits).map_or(0, |other| other.next);
        let right = engines[index + 1..]
            .iter()
            .find(|other| other.scale_bits == scale_bits)
            .map_or(duration, |other| other.next);
        let gap = right.saturating_sub(left);
        if best.is_none_or(|(best_gap, _)| gap < best_gap) {
            best = Some((gap, index));
        }
    }
    best.map(|(_, index)| index)
}

fn next_checkpoint_target(engines: &[Engine], scale_bits: u32, last_frame: u32, duration: u32) -> Option<u32> {
    if last_frame < CHECKPOINT_MIN_DURATION || engines.len() >= MAX_CHECKPOINTS.saturating_sub(1) {
        return None;
    }
    let stride = (duration / (MAX_CHECKPOINTS as u32 - 1)).max(CHECKPOINT_MIN_DURATION);
    let mut points = Vec::with_capacity(engines.len() + 2);
    points.push(0);
    for engine in engines.iter().filter(|engine| engine.scale_bits == scale_bits) {
        if engine.next > 0 && engine.next < last_frame {
            points.push(engine.next);
        }
    }
    points.push(last_frame);
    points.sort_unstable();
    points.dedup();
    let (left, right) = points
        .windows(2)
        .filter(|pair| pair[1].saturating_sub(pair[0]) >= stride)
        .map(|pair| (pair[0], pair[1]))
        .max_by_key(|&(left, right)| (right - left, right))?;
    let target = left + (right - left) / 2;
    (target > left && target < right).then_some(target)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::mpsc};

    use serde_json::json;

    use super::*;
    use crate::bundle::{CompileOptions, compile_with};

    #[test]
    fn dropping_a_stage_retires_its_thread_and_kills_its_decoders() {
        let (requests, _queue) = mpsc::channel();
        let retired = Cancel::new();
        let stage = Stage { id: 0, requests, retired: retired.clone(), decoders: DecoderGroup::default() };
        assert!(!retired.is_cancelled());
        drop(stage);
        assert!(retired.is_cancelled(), "the stage's thread sees the retirement and ends");
    }

    #[test]
    fn an_edit_repaints_from_the_stepped_cache_without_restarting_the_engine() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = dir.path().join("anim.tsx");
        std::fs::write(
            &entry,
            r##"import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <View style={{ position: "absolute", left: frame() * 4, top: 20, width: 24, height: 24, backgroundColor: "#38bdf8" }} />
      <Text style={{ position: "absolute", left: 10, top: 60, fontSize: 18, color: "#f8fafc" }}>{`f${frame()}`}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="anim" width={240} height={120} fps={30} durationInFrames={48} component={Scene} />);
"##,
        )
        .expect("writes entry");
        let (mut worker, _tx, rx) = test_worker(&entry, "anim", 48);
        let before = ask_worker(&mut worker, &rx, 10, 0.5);
        let document = EditDocument::from_value(
            &json!({ "layers": [{ "id": "l_1", "kind": "shape", "x": 10, "y": 10, "width": 40, "height": 40, "fill": "#ff8800" }] }),
            30.0,
        )
        .unwrap();
        let edited = Wanted { edits: Edits { version: 1, document: Some(Arc::new(document)) }, ..wanted(10, 0.5) };
        let (starts, hits) = (worker.stats.engine_starts, worker.stats.stepped_cache_hits);
        let after = ask_edited(&mut worker, &rx, edited.clone());
        assert_ne!(after, before, "the layer is painted over the frame");
        assert_eq!(worker.stats.engine_starts, starts, "the engine is not restarted for an edit");
        assert!(worker.stats.stepped_cache_hits > hits, "the stepped list is reused: {:?}", worker.stats);
        assert_eq!(ask_edited(&mut worker, &rx, edited), after, "the edited frame is stable");
        assert_eq!(ask_worker(&mut worker, &rx, 10, 0.5), before, "removing the layers restores the plain frame");
    }

    #[test]
    fn the_frame_cache_evicts_the_least_recently_used() {
        let mut cache = FrameCache::new(10);
        cache.insert("a", vec![0; 4]);
        cache.insert("b", vec![0; 4]);
        assert!(cache.get(&"a").is_some());
        cache.insert("c", vec![0; 4]);
        assert!(cache.contains(&"a"));
        assert!(!cache.contains(&"b"), "b was the oldest");
        assert!(cache.contains(&"c"));
        assert_eq!(cache.used(), 8);
    }

    #[test]
    fn the_frame_cache_keeps_nothing_over_its_budget_and_replaces_in_place() {
        let mut cache = FrameCache::new(10);
        let big = cache.insert("big", vec![0; 11]);
        assert_eq!(big.len(), 11, "the caller still gets the bytes");
        assert!(!cache.contains(&"big"));
        cache.insert("a", vec![0; 6]);
        cache.insert("a", vec![0; 3]);
        assert_eq!(cache.used(), 3);
    }

    #[test]
    fn frame_cache_retain_removes_stale_entries_and_reclaims_bytes() {
        let mut cache = FrameCache::new(32);
        cache.insert((1u64, 0u32), vec![1; 10]);
        cache.insert((2u64, 0u32), vec![2; 8]);
        cache.insert((2u64, 1u32), vec![3; 6]);
        assert_eq!(cache.used(), 24);
        cache.retain(|(version, _)| *version >= 2);
        assert!(!cache.contains(&(1, 0)));
        assert!(cache.contains(&(2, 0)));
        assert!(cache.contains(&(2, 1)));
        assert_eq!(cache.used(), 14);
    }

    #[test]
    fn stepped_cache_evicts_lru_within_entry_and_byte_budgets() {
        use nsh_scene::display::{DisplayList, Rgba as SceneRgba, Size as SceneSize};
        let fonts = Arc::new(FontRegistry::new(false));
        let make_step = || {
            let list = DisplayList::new(SceneSize::new(64.0, 48.0), 1.0, SceneRgba::BLACK);
            let key = list.hash();
            CachedStep { stepped: Arc::new(Stepped { key, parts: vec![(list, 1)], total: 1 }), fonts: fonts.clone() }
        };
        let mut cache = SteppedCache::new(4096, 2);
        cache.insert((0, 1), make_step());
        cache.insert((1, 1), make_step());
        assert_eq!(cache.len(), 2);
        assert!(cache.get((0, 1)).is_some());
        cache.insert((2, 1), make_step());
        assert_eq!(cache.len(), 2);
        assert!(cache.get((0, 1)).is_some());
        assert!(cache.get((1, 1)).is_none());
        assert!(cache.get((2, 1)).is_some());
        assert!(cache.used() <= 4096);
    }

    #[test]
    fn decoder_group_tracks_and_removes_independent_engines() {
        let group = DecoderGroup::default();
        let (id1, _k1) = group.register();
        let (id2, _k2) = group.register();
        assert_eq!(lock(&group.0).entries.len(), 2);
        group.remove(id1);
        let entries = &lock(&group.0).entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, id2);
    }

    #[test]
    fn checkpoint_target_splits_largest_gap_toward_last_frame() {
        let engines = Vec::<Engine>::new();
        let half = 0.5f32.to_bits();
        assert_eq!(next_checkpoint_target(&engines, half, 20, 120), None);
        assert_eq!(next_checkpoint_target(&engines, half, 90, 120), Some(45));
    }

    #[test]
    fn a_scale_change_keeps_the_other_scales_engines_parked() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = anim_entry(dir.path());
        let (mut forward, _tx_fwd, rx_fwd) = test_worker(&entry, "anim", 48);
        let expected: Vec<Vec<u8>> = (0..12u32).map(|frame| ask_worker(&mut forward, &rx_fwd, frame, 0.5)).collect();

        let (mut worker, _tx, rx) = test_worker(&entry, "anim", 48);
        let (half, full) = (0.5f32.to_bits(), 1.0f32.to_bits());
        ask_worker(&mut worker, &rx, 0, 0.5);
        assert_eq!(parked(&worker), vec![(1, half)]);
        ask_worker(&mut worker, &rx, 10, 1.0);
        assert_eq!(worker.stats.engine_starts, 2);
        assert_eq!(parked(&worker), vec![(1, half), (11, full)], "the zoom drops no engine: {:?}", parked(&worker));
        for frame in [3u32, 8, 11] {
            let actual = ask_worker(&mut worker, &rx, frame, 0.5);
            assert_eq!(
                decode_rgba(&actual),
                decode_rgba(&expected[frame as usize]),
                "frame {frame} from the parked engine"
            );
            assert_eq!(actual, expected[frame as usize], "frame {frame} png");
        }
        assert_eq!(worker.stats.engine_starts, 2, "zooming back restarts nothing: {:?}", worker.stats);
        assert_eq!(parked(&worker), vec![(11, full), (12, half)]);
    }

    fn parked(worker: &Worker) -> Vec<(u32, u32)> {
        worker.engines.iter().map(|engine| (engine.next, engine.scale_bits)).collect()
    }

    #[test]
    fn eviction_picks_the_smallest_gap_within_an_engines_own_scale() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = anim_entry(dir.path());
        let (worker, _tx, _rx) = test_worker(&entry, "anim", 48);
        let mut engines = Vec::new();
        for (scale, next) in [(0.5, 10u32), (1.0, 12), (0.5, 14)] {
            let mut engine = Engine::start(&worker, scale).expect("an engine");
            engine.next = next;
            engines.push(engine);
        }
        assert_eq!(pick_eviction_index(&engines, 14, 48), Some(0), "a lone full-scale engine spans the whole timeline");
        engines[1].scale_bits = 0.5f32.to_bits();
        assert_eq!(pick_eviction_index(&engines, 14, 48), Some(1), "within one scale the tightest gap goes");
    }

    #[test]
    fn the_checkpoint_builder_starts_once_the_stage_is_quiet() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = anim_entry(dir.path());
        let (mut worker, _tx, rx) = test_worker(&entry, "anim", 48);
        let mut queue = Vec::new();
        assert!(!worker.build_checkpoints(&rx, &mut queue), "nothing to checkpoint before a request");
        ask_worker(&mut worker, &rx, 36, 0.5);
        assert!(worker.checkpoint_due(), "a gap is open after frame 36");
        assert!(!worker.build_checkpoints(&rx, &mut queue), "a stage that just answered is not quiet");
        assert!(worker.checkpoint_builder.is_none() && worker.stats.engine_starts == 1, "{:?}", worker.stats);
        worker.answered_at = Some(Instant::now() - CHECKPOINT_QUIET);
        assert!(worker.build_checkpoints(&rx, &mut queue));
        assert_eq!(worker.stats.engine_starts, 2, "the builder starts once the stage went quiet: {:?}", worker.stats);
        assert!(worker.checkpoint_builder.is_some());
        assert!(worker.build_checkpoints(&rx, &mut queue), "a builder in progress is not held back");
        assert_eq!(worker.stats.engine_starts, 2, "the next chunk continues the same builder: {:?}", worker.stats);
        let (target, engine) = worker.checkpoint_builder.as_ref().expect("the builder keeps going");
        assert_eq!((*target, engine.next), (18, 16), "two chunks of eight steps from frame 0");
    }

    fn test_worker(entry: &Path, composition: &str, duration: u32) -> (Worker, Sender<Request>, Receiver<Request>) {
        let options = CompileOptions { studio: true, ..CompileOptions::default() };
        let bundle = compile_with(entry, &options).expect("compiles");
        let (tx, rx) = mpsc::channel();
        let job = StageJob {
            bundle: Arc::new(bundle),
            composition: composition.to_owned(),
            props: None,
            version: 1,
            duration,
            size: (240.0, 120.0),
            root: entry.parent().expect("a directory").to_path_buf(),
            fonts: Arc::new(Mutex::new(None)),
            stop: Cancel::new(),
            retired: Cancel::new(),
            cache: Arc::new(Mutex::new(FrameCache::new(CACHE_BYTES))),
            requests: rx,
            gpu: nsh_render::Gpu::lazy(),
            renderer: Renderer::Auto,
            decoders: DecoderGroup::default(),
            system_fonts: false,
            motion_blur: None,
        };
        let mut worker = Worker::new(job);
        let rx = worker.requests.take().expect("rx");
        (worker, tx, rx)
    }

    fn wanted(frame: u32, scale: f32) -> Wanted {
        Wanted { frame, scale, format: Format::Png, hidden: Arc::from(""), edits: Edits::default() }
    }

    fn request(wanted: Wanted) -> (Request, Receiver<Reply>) {
        let (sender, answer) = mpsc::sync_channel(1);
        let reply = Answer::new(move |reply| {
            let _ = sender.send(reply);
        });
        (Request { wanted, cancel: Cancel::new(), reply }, answer)
    }

    fn ask_worker(worker: &mut Worker, rx: &Receiver<Request>, frame: u32, scale: f32) -> Vec<u8> {
        ask_edited(worker, rx, wanted(frame, scale))
    }

    fn ask_edited(worker: &mut Worker, rx: &Receiver<Request>, wanted: Wanted) -> Vec<u8> {
        let (request, _answer) = request(wanted);
        served(worker.answer(&request, rx, &mut Vec::new())).to_vec()
    }

    fn served(reply: Reply) -> Arc<Vec<u8>> {
        match reply {
            Reply::Frame(bytes) => bytes,
            reply => panic!("not a frame: {reply:?}"),
        }
    }

    fn decode_rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().expect("png header");
        let mut buffer = vec![0; reader.output_buffer_size().expect("buf size")];
        let info = reader.next_frame(&mut buffer).expect("png pixels");
        buffer.truncate(info.buffer_size());
        (info.width, info.height, buffer)
    }

    fn anim_entry(dir: &Path) -> PathBuf {
        let entry = dir.join("anim.tsx");
        std::fs::write(
            &entry,
            r##"import { mount, Text, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#0b1220" }}>
      <View style={{ position: "absolute", left: frame() * 4, top: 20, width: 24, height: 24, backgroundColor: "#38bdf8" }} />
      <Text style={{ position: "absolute", left: 10, top: 60, fontSize: 18, color: "#f8fafc" }}>{`f${frame()}`}</Text>
    </AbsoluteFill>
  );
}

mount(() => <Composition id="anim" width={240} height={120} fps={30} durationInFrames={48} component={Scene} />);
"##,
        )
        .expect("writes entry");
        entry
    }

    #[test]
    fn backward_seek_produces_bit_identical_pixels_to_forward_playback() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = anim_entry(dir.path());

        let (mut forward, _tx_fwd, rx_fwd) = test_worker(&entry, "anim", 48);
        let mut expected = Vec::with_capacity(48);
        for frame in 0..48u32 {
            expected.push(ask_worker(&mut forward, &rx_fwd, frame, 0.5));
        }

        let (mut seeker, _tx_seek, rx_seek) = test_worker(&entry, "anim", 48);
        assert_eq!(ask_worker(&mut seeker, &rx_seek, 47, 0.5), expected[47]);
        for frame in (0..47u32).rev() {
            let actual = ask_worker(&mut seeker, &rx_seek, frame, 0.5);
            assert_eq!(decode_rgba(&actual), decode_rgba(&expected[frame as usize]), "frame {frame} pixel mismatch");
            assert_eq!(actual, expected[frame as usize], "frame {frame} png byte mismatch");
        }
        assert!(seeker.stats.stepped_cache_hits >= 30, "expected stepped cache hits: {:?}", seeker.stats);
        assert!(seeker.stats.engine_starts <= 4, "too many engine restarts: {:?}", seeker.stats);

        let mut checkpoints_worker = {
            let (mut w, tx_cp, rx_cp) = test_worker(&entry, "anim", 48);
            assert_eq!(ask_worker(&mut w, &rx_cp, 36, 0.5), expected[36]);
            while w.checkpoint_due() {
                let mut q = Vec::new();
                w.checkpoint_step(&rx_cp, &mut q);
            }
            assert!(w.engines.len() >= 2, "expected idle checkpoint engines, got {}", w.engines.len());
            assert_eq!(w.engines.iter().map(|engine| engine.next).collect::<Vec<_>>(), vec![18, 37]);
            (w, tx_cp, rx_cp)
        };
        for frame in [20u32, 35, 10, 28, 5, 40, 0] {
            let actual = ask_worker(&mut checkpoints_worker.0, &checkpoints_worker.2, frame, 0.5);
            assert_eq!(decode_rgba(&actual), decode_rgba(&expected[frame as usize]));
        }
    }

    #[test]
    fn backward_seek_with_motion_blur_is_bit_identical_to_forward_playback() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = dir.path().join("blur.tsx");
        std::fs::write(
            &entry,
            r##"import { mount, View } from "nsh";
import { AbsoluteFill, Composition, useCurrentFrame } from "supermotion";

function Scene() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill style={{ backgroundColor: "#101820" }}>
      <View style={{ position: "absolute", left: frame() * 8, top: 20, width: 32, height: 32, backgroundColor: "#f472b6" }} />
    </AbsoluteFill>
  );
}

mount(() => (
  <Composition id="blur" width={240} height={120} fps={30} durationInFrames={20} motionBlur={{ samples: 4, shutterAngle: 180 }} component={Scene} />
));
"##,
        )
        .expect("writes entry");

        let (mut forward, _tx_fwd, rx_fwd) = test_worker(&entry, "blur", 20);
        let expected: Vec<Vec<u8>> = (0..20u32).map(|frame| ask_worker(&mut forward, &rx_fwd, frame, 0.5)).collect();

        let (mut seeker, _tx_seek, rx_seek) = test_worker(&entry, "blur", 20);
        assert_eq!(ask_worker(&mut seeker, &rx_seek, 19, 0.5), expected[19]);
        for frame in [18u32, 17, 16, 15, 14, 5, 4, 0] {
            let actual = ask_worker(&mut seeker, &rx_seek, frame, 0.5);
            assert_eq!(decode_rgba(&actual), decode_rgba(&expected[frame as usize]), "blurred frame {frame}");
            assert_eq!(actual, expected[frame as usize], "blurred png {frame}");
        }
        assert!(seeker.stats.stepped_cache_hits >= 5, "{:?}", seeker.stats);
    }

    fn answered(receiver: &Receiver<Reply>) -> Reply {
        receiver.recv_timeout(Duration::from_secs(60)).expect("an answer within a minute")
    }

    #[test]
    fn an_identical_frame_request_joins_the_one_in_flight_instead_of_a_503() {
        let dir = tempfile::tempdir().expect("temp dir");
        let entry = anim_entry(dir.path());
        let (mut worker, tx, rx) = test_worker(&entry, "anim", 48);
        let queued = |frame: u32| {
            let (request, answer) = request(wanted(frame, 0.5));
            tx.send(request).expect("the stage is alive");
            answer
        };
        let mut queue = Vec::new();
        let warm = queued(0);
        assert!(serve_queued(&mut worker, &rx, &mut queue));
        served(answered(&warm));
        assert!(queue.is_empty(), "frame 0 is answered");
        assert!(!serve_queued(&mut worker, &rx, &mut queue), "nothing queued is nothing served");

        let (first, twin) = (queued(40), queued(40));
        assert!(serve_queued(&mut worker, &rx, &mut queue));
        let (first, twin) = (served(answered(&first)), served(answered(&twin)));
        assert_eq!(first.as_slice(), twin.as_slice(), "two requests for one frame are both served");
        assert!(queue.is_empty(), "the twin was answered, not superseded");
        assert_eq!(ask_worker(&mut worker, &rx, 40, 0.5), first.as_slice(), "the served bytes are frame 40's");

        let mid_render = queued(44);
        let (pending, _answer) = request(wanted(44, 0.5));
        let painted = worker.answer(&pending, &rx, &mut queue);
        assert_eq!(queue.len(), 1, "a twin arriving while the frame is being painted waits for it: {painted:?}");
        assert!(serve_queued(&mut worker, &rx, &mut queue));
        assert_eq!(served(answered(&mid_render)).as_slice(), served(painted).as_slice());
        assert!(queue.is_empty());

        let newer = queued(46);
        let (pending, _answer) = request(wanted(47, 0.5));
        let superseded = worker.answer(&pending, &rx, &mut queue);
        assert!(matches!(superseded, Reply::Superseded), "another frame still supersedes a long seek: {superseded:?}");
        assert_eq!(queue.len(), 1);
        assert!(serve_queued(&mut worker, &rx, &mut queue));
        served(answered(&newer));
        assert_eq!(decode_rgba(&ask_worker(&mut worker, &rx, 45, 0.5)).0, 120, "the stage still paints afterwards");
    }
    #[test]
    fn a_cancelled_seek_stops_early_and_keeps_its_engine() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut worker, _tx, rx) = test_worker(&anim_entry(dir.path()), "anim", 48);
        ask_worker(&mut worker, &rx, 3, 0.5);
        let (pending, _answer) = request(wanted(40, 0.5));
        pending.cancel.cancel();
        assert!(matches!(worker.answer(&pending, &rx, &mut Vec::new()), Reply::Superseded));
        assert_eq!(parked(&worker), vec![(4, 0.5f32.to_bits())], "the engine waits where it was");
    }

    #[test]
    fn a_request_dropped_unanswered_is_refused() {
        let (pending, answer) = request(wanted(0, 0.5));
        drop(pending);
        assert!(matches!(answered(&answer), Reply::Refused(StageError::Stopped(_))));
    }
}
