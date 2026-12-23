use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
    time::Duration,
};

use nsh_render::{FontRegistry, Gpu};
use serde_json::{Value, json};

use super::{
    builds::{Builds, Edited},
    cache::DiskCache,
    project::Project,
    protocol::{BAD_DOCUMENT, FAILED, FRAME_RANGE, HostError, Ticket},
};
use crate::{
    Cancel, EditDocument, Error,
    driver::CompositionMeta,
    render::ENGINE_STACK_BYTES,
    stage::{
        Answer, CACHE_BYTES, DecoderGroup, Edits, Format, FrameCache, FrameKey, Reply, Request, Stage, StageError,
        StageJob, StageThread, Wanted, end_stages, lock, run_stage,
    },
};

const WARM_STAGES: usize = 2;
const IDLE_POLL: Duration = Duration::from_millis(500);

pub(super) struct Ask {
    pub(super) composition: String,
    pub(super) frame: u32,
    pub(super) scale: f32,
    pub(super) edited: Edited,
}

struct Line {
    requests: mpsc::Sender<Request>,
    retired: Cancel,
}

struct Warm {
    composition: String,
    build: u64,
    props: Option<Value>,
    meta: CompositionMeta,
    stage: Stage,
}

#[derive(Default)]
struct Pending(BTreeMap<String, (u64, Ticket, Ask)>, u64);

pub(super) struct Frames {
    pub(super) builds: Arc<Builds>,
    pub(super) project: Project,
    pub(super) disk: Arc<DiskCache>,
    pub(super) evicted: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    pub(super) stop: Cancel,
    pending: Mutex<Pending>,
    wake: Condvar,
    threads: Mutex<Vec<StageThread>>,
}

impl Frames {
    pub(super) fn new(
        builds: Arc<Builds>,
        project: Project,
        disk: Arc<DiskCache>,
        evicted: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
        stop: Cancel,
    ) -> Self {
        Self {
            builds,
            project,
            disk,
            evicted,
            stop,
            pending: Mutex::default(),
            wake: Condvar::new(),
            threads: Mutex::default(),
        }
    }

    pub(super) fn start(self: &Arc<Self>) -> Result<(), Error> {
        let frames = self.clone();
        thread::Builder::new()
            .name("studio-host-frames".into())
            .stack_size(ENGINE_STACK_BYTES)
            .spawn(move || frames.run())
            .map(|_| ())
            .map_err(|error| Error::io("starting the frames thread", error))
    }

    pub(super) fn ask(&self, ticket: Ticket, ask: Ask) {
        let mut pending = lock(&self.pending);
        pending.1 += 1;
        let serial = pending.1;
        let older = pending.0.insert(ask.composition.clone(), (serial, ticket, ask));
        drop(pending);
        if let Some((_, ticket, _)) = older {
            ticket.finish(Err(HostError::superseded()));
        }
        self.wake.notify_one();
    }

    pub(super) fn end(&self) {
        end_stages(std::mem::take(&mut *lock(&self.threads)));
    }

    fn next(&self) -> Option<(Ticket, Ask)> {
        let mut pending = lock(&self.pending);
        loop {
            let oldest = pending.0.iter().min_by_key(|(_, (serial, ..))| *serial).map(|(id, _)| id.clone());
            if let Some((_, ticket, ask)) = oldest.and_then(|id| pending.0.remove(&id)) {
                return Some((ticket, ask));
            }
            if self.stop.is_cancelled() {
                return None;
            }
            pending = self.wake.wait_timeout(pending, IDLE_POLL).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }

    fn run(self: &Arc<Self>) {
        let mut warm = WarmStages {
            stages: Vec::new(),
            serial: 0,
            cache: Arc::new(Mutex::new(FrameCache::new(CACHE_BYTES))),
            fonts: Arc::default(),
            gpu: Gpu::lazy(),
        };
        while let Some((ticket, ask)) = self.next() {
            if ticket.is_cancelled() {
                continue;
            }
            self.draw(&mut warm, ticket, &ask);
        }
        warm.stages.iter().for_each(Warm::retire);
    }

    fn draw(self: &Arc<Self>, warm: &mut WarmStages, ticket: Ticket, ask: &Ask) {
        let (stage, wanted) = match self.wanted(warm, ask) {
            Ok(ready) => ready,
            Err(error) => return ticket.finish(Err(error)),
        };
        let (frames, retired_slot, cancel) = (self.clone(), Arc::new(Mutex::new(stage.retired)), ticket.cancel.clone());
        let reply = Answer::new({
            let retired_slot = retired_slot.clone();
            move |reply| {
                let retired = lock(&retired_slot).clone();
                let outcome = frames.outcome(&ticket, reply, &retired);
                ticket.finish(outcome);
            }
        });
        if let Err(mpsc::SendError(request)) = stage.requests.send(Request { wanted, cancel, reply }) {
            warm.stages.retain(|warm| warm.composition != ask.composition);
            if let Ok((fresh, _)) = self.wanted(warm, ask) {
                *lock(&retired_slot) = fresh.retired;
                let _ = fresh.requests.send(request);
            }
        }
    }

    fn wanted(&self, warm: &mut WarmStages, ask: &Ask) -> Result<(Line, Wanted), HostError> {
        let build = self.builds.current()?;
        let at = warm.stages.iter().position(|stage| {
            stage.composition == ask.composition && stage.build == build.serial && stage.props == ask.edited.props
        });
        let stage = match at {
            Some(at) => warm.stages.remove(at),
            None => {
                let meta = self.builds.composition(&build, &ask.composition, ask.edited.props.as_ref())?;
                warm.retire(&ask.composition, build.serial);
                self.start_stage(warm, &build, ask, meta)?
            }
        };
        warm.stages.insert(0, stage);
        warm.stages.drain(WARM_STAGES.min(warm.stages.len())..).for_each(|stage| stage.retire());
        warm.prune_cache();
        let stage = &warm.stages[0];
        if ask.frame >= stage.meta.duration_in_frames {
            let message = format!(
                "frame {} is outside the {} frames of {}",
                ask.frame, stage.meta.duration_in_frames, stage.meta.id
            );
            return Err(HostError::new(FRAME_RANGE, message));
        }
        let edits = edits_of(ask, stage.meta.fps)?;
        let wanted = Wanted { frame: ask.frame, scale: ask.scale, format: Format::Png, hidden: Arc::from(""), edits };
        Ok((Line { requests: stage.stage.requests.clone(), retired: stage.stage.retired.clone() }, wanted))
    }

    fn start_stage(
        &self,
        warm: &mut WarmStages,
        build: &super::builds::Build,
        ask: &Ask,
        meta: CompositionMeta,
    ) -> Result<Warm, HostError> {
        warm.serial += 1;
        let (requests, queue) = mpsc::channel();
        let retired = Cancel::new();
        let decoders = DecoderGroup::default();
        let job = StageJob {
            bundle: build.bundle.clone(),
            composition: ask.composition.clone(),
            props: ask.edited.props.clone(),
            version: warm.serial,
            duration: meta.duration_in_frames,
            size: (meta.width as f32, meta.height as f32),
            root: self.project.root.clone(),
            fonts: warm.fonts.clone(),
            stop: self.stop.clone(),
            retired: retired.clone(),
            cache: warm.cache.clone(),
            requests: queue,
            gpu: warm.gpu.clone(),
            renderer: crate::render::Renderer::Auto,
            decoders: decoders.clone(),
            system_fonts: false,
            motion_blur: None,
        };
        let handle = thread::Builder::new()
            .name(format!("studio-host-stage-{}", ask.composition))
            .stack_size(ENGINE_STACK_BYTES)
            .spawn(move || run_stage(job))
            .map_err(|error| HostError::io("starting a stage", error))?;
        let mut threads = lock(&self.threads);
        threads.retain(|thread| !thread.handle.is_finished());
        threads.push(StageThread { handle, decoders: decoders.clone() });
        Ok(Warm {
            composition: ask.composition.clone(),
            build: build.serial,
            props: ask.edited.props.clone(),
            meta,
            stage: Stage { id: warm.serial, requests, retired, decoders },
        })
    }

    fn outcome(&self, ticket: &Ticket, reply: Reply, retired: &Cancel) -> Result<Value, HostError> {
        let bytes = match reply {
            Reply::Frame(bytes) => bytes,
            Reply::Superseded => return Err(HostError::superseded()),
            Reply::Refused(StageError::Stopped(_)) if retired.is_cancelled() => return Err(HostError::superseded()),
            Reply::Refused(StageError::Stopped(why)) => return Err(HostError::new(FAILED, why)),
            Reply::Refused(StageError::Failed { cancelled: true, .. }) => return Err(HostError::cancelled()),
            Reply::Refused(StageError::Failed { code, message, .. }) => {
                return Err(HostError::located(code, message, &self.builds.entry));
            }
        };
        ticket.ensure_running()?;
        let name = format!("{}.png", &blake3::hash(&bytes).to_hex()[..32]);
        let path = match self.disk.find(&name) {
            Some(path) => path,
            None => {
                let stored = self.disk.store(&name, &bytes)?;
                (self.evicted)(stored.evicted);
                stored.path
            }
        };
        let (width, height) = png_size(&bytes);
        Ok(json!({ "image": self.project.relative(&path), "width": width, "height": height }))
    }
}

struct WarmStages {
    stages: Vec<Warm>,
    serial: u64,
    cache: Arc<Mutex<FrameCache<FrameKey>>>,
    fonts: Arc<Mutex<Option<Arc<FontRegistry>>>>,
    gpu: Arc<Gpu>,
}

impl WarmStages {
    fn retire(&mut self, composition: &str, build: u64) {
        let (stale, kept): (Vec<Warm>, Vec<Warm>) = std::mem::take(&mut self.stages)
            .into_iter()
            .partition(|stage| stage.composition == composition || stage.build != build);
        stale.iter().for_each(Warm::retire);
        if stale.iter().any(|stage| stage.build != build) {
            *lock(&self.fonts) = None;
        }
        self.stages = kept;
        if !stale.is_empty() {
            self.prune_cache();
        }
    }

    fn prune_cache(&self) {
        let live: Vec<u64> = self.stages.iter().map(|stage| stage.stage.id).collect();
        lock(&self.cache).retain(|key| live.contains(&key.version));
    }
}

impl Warm {
    fn retire(&self) {
        self.stage.retired.cancel();
        self.stage.decoders.kill_all();
    }
}

pub(super) fn document_of(edited: &Edited, fps: f64) -> Result<Option<EditDocument>, HostError> {
    let Some(document) = &edited.document else { return Ok(None) };
    EditDocument::from_value(&Value::Object(document.clone()), fps)
        .map(Some)
        .map_err(|message| HostError::new(BAD_DOCUMENT, format!("the studio document: {message}")))
}

fn edits_of(ask: &Ask, fps: f64) -> Result<Edits, HostError> {
    let Some(document) = document_of(&ask.edited, fps)?.filter(|document| !document.is_empty()) else {
        return Ok(Edits::default());
    };
    let text = ask.edited.document.as_ref().map(|fields| Value::Object(fields.clone()).to_string());
    let hash = blake3::hash(text.unwrap_or_default().as_bytes());
    let version = hash.as_bytes().first_chunk().map_or(0, |bytes| u64::from_le_bytes(*bytes));
    Ok(Edits { version, document: Some(Arc::new(document)) })
}

fn png_size(bytes: &[u8]) -> (u32, u32) {
    let side = |at: usize| bytes.get(at..at + 4).and_then(|side| side.try_into().ok()).map_or(0, u32::from_be_bytes);
    (side(16), side(20))
}
