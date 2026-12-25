use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use nsh_core::{ApproxTextEngine, Points, Size};
use nsh_media::{Codec, DecoderKill};
use nsh_render::{FontRegistry, SkiaTextEngine};
use serde_json::{Value, json};

use crate::{
    AudioClip, Cancel, Driver, EditDocument, Error, FrameRange, MotionBlur, RenderJob,
    bundle::{Bundle, CompileOptions, Extensions, compile_with},
    code_frame::code_frame,
    driver::{CompositionMeta, StudioInfo},
    inspect::{self, Node},
    render::{self, Renderer, StepSetup, Stepper},
    stage::{
        Answer, CACHE_BYTES, DecoderGroup, Edits, Format, FrameCache, FrameKey, Reply, Request, STAGE_WAIT, Stage,
        StageError, StageJob, StageThread, Wanted, end_stages, join_within, lock, run_stage,
    },
    studio_edits::{self, ImageCache, MAX_UNDO},
    watch::snapshot,
};

include!(concat!(env!("OUT_DIR"), "/studio_page.rs"));

const MAX_CONNECTIONS: usize = 32;

const MAX_HEAD: usize = 8 * 1024;

const IDLE: Duration = Duration::from_secs(30);

const POLL: Duration = Duration::from_millis(100);

const KEEP_ALIVE: Duration = Duration::from_secs(15);

const WATCH_POLL: Duration = Duration::from_millis(100);

const DEBOUNCE: Duration = Duration::from_millis(100);

const MAX_SCALE: f32 = 4.0;
const MIN_FRAME_SIDE: u32 = 16;
const MAX_FRAME_SIDE: u32 = 7680;

const MAX_PROPS: usize = 64 * 1024;
const MAX_EDITS: usize = studio_edits::MAX_DOCUMENT_BYTES;
const DEFAULT_WAVEFORM_BUCKETS: usize = 200;
const MAX_WAVEFORM_BUCKETS: usize = 4096;
const MAX_INSPECTIONS: usize = 64;

const ERR_BAD_REQUEST: &str = "ERR_EXACT_BAD_REQUEST";
const ERR_FORBIDDEN_HOST: &str = "ERR_EXACT_FORBIDDEN_HOST";
const ERR_METHOD: &str = "ERR_EXACT_METHOD";
const ERR_NOT_FOUND: &str = "ERR_EXACT_NOT_FOUND";
const ERR_FRAME_RANGE: &str = "ERR_EXACT_FRAME_RANGE";
const ERR_NO_AUDIO: &str = "ERR_EXACT_NO_AUDIO";
const ERR_RANGE: &str = "ERR_EXACT_RANGE";
const ERR_STALE: &str = "ERR_EXACT_STALE_VERSION";
const ERR_UNAVAILABLE: &str = "ERR_EXACT_UNAVAILABLE";
const ERR_HEAD_TOO_LARGE: &str = "ERR_EXACT_HEAD_TOO_LARGE";
const ERR_FORBIDDEN_SITE: &str = "ERR_EXACT_FORBIDDEN_SITE";
const ERR_OUTSIDE_PROJECT: &str = "ERR_EXACT_OUTSIDE_PROJECT";
const ERR_BUSY: &str = "ERR_EXACT_BUSY";
const ERR_CONTENT_TYPE: &str = "ERR_EXACT_CONTENT_TYPE";
const OWN_WRITE_WINDOW: Duration = Duration::from_secs(10);
const MAX_COALESCE: usize = 80;
const MAX_ASSETS: usize = 500;
const MAX_ASSET_DEPTH: usize = 6;

const ASSET_SKIP: [&str; 5] = ["node_modules", ".git", "target", "out", ".supermotion"];
const ASSET_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];

const SECURITY_HEADERS: &str =
    "Cross-Origin-Resource-Policy: same-origin\r\nContent-Security-Policy: frame-ancestors 'none'\r\n";

const WATCHER_WAIT: Duration = Duration::from_millis(500);

const DRAIN: Duration = Duration::from_millis(200);
const DRAIN_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ExactOptions {
    pub entry: PathBuf,
    pub composition: Option<String>,
    pub props: Option<Value>,
    pub host: IpAddr,
    pub port: u16,
    pub system_fonts: bool,
    pub motion_blur: Option<MotionBlur>,
    pub props_file: Option<PathBuf>,
    pub scale: f32,
    pub extensions: Extensions,
    pub renderer: Renderer,
}

impl ExactOptions {
    pub fn new(entry: impl Into<PathBuf>) -> Self {
        Self {
            entry: entry.into(),
            composition: None,
            props: None,
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            system_fonts: false,
            motion_blur: None,
            props_file: None,
            scale: 0.5,
            extensions: Extensions::default(),
            renderer: Renderer::Auto,
        }
    }
}

pub struct Server {
    shared: Arc<Shared>,
    addr: SocketAddr,
    accept: Option<JoinHandle<()>>,
    watcher: Option<JoinHandle<()>>,
    audio_dir: Option<tempfile::TempDir>,
}

impl Server {
    pub fn start(options: ExactOptions) -> Result<Self, Error> {
        if !options.scale.is_finite() || options.scale <= 0.0 || options.scale > MAX_SCALE {
            return Err(Error::invalid(format!(
                "scale must be above 0 and at most {MAX_SCALE}, got {}",
                options.scale
            )));
        }
        let listener = TcpListener::bind((options.host, options.port)).map_err(|error| {
            Error::io(format!("listening on {}", SocketAddr::new(options.host, options.port)), error)
        })?;
        let addr = listener.local_addr().map_err(|error| Error::io("reading the listening address", error))?;
        let audio_dir = tempfile::Builder::new()
            .prefix("supermotion-exact-")
            .tempdir()
            .map_err(|error| Error::io("creating the audio directory", error))?;
        let studio = StudioState::new(&options.entry);
        let root = studio_edits::project_root(&options.entry);
        let props_source = options.props_file.as_deref().map(|file| props_source_name(&root, file));
        let images = ImageCache::new(&root);
        let shared = Arc::new(Shared {
            root,
            images,
            props_file: options.props_file,
            props_source: Mutex::new(props_source),
            entry: options.entry,
            composition: options.composition,
            props: Mutex::new(options.props),
            props_changed: AtomicBool::new(false),
            scale: options.scale,
            system_fonts: options.system_fonts,
            motion_blur: options.motion_blur,
            extensions: options.extensions,
            port: addr.port(),
            lan: !options.host.is_loopback(),
            stop: Cancel::new(),
            state: Mutex::new(State { version: start_version(), ..State::default() }),
            stages: Mutex::new(BTreeMap::new()),
            stage_threads: Mutex::new(Vec::new()),
            cache: Arc::new(Mutex::new(FrameCache::new(CACHE_BYTES))),
            audio: Mutex::new(BTreeMap::new()),
            audio_ready: Condvar::new(),
            audio_serial: AtomicU64::new(0),
            gpu: nsh_render::Gpu::lazy(),
            renderer: options.renderer,
            stage_serial: AtomicU64::new(0),
            audio_path: audio_dir.path().to_path_buf(),
            subscribers: Mutex::new(Vec::new()),
            active: AtomicUsize::new(0),
            timelines: Mutex::new(BTreeMap::new()),
            waveforms: Mutex::new(BTreeMap::new()),
            inspect_queue: Mutex::new(None),
            inspect_thread: Mutex::new(None),
            inspect_decoders: DecoderGroup::default(),
            inspections: Mutex::new(Inspections::default()),
            selection: Mutex::new(Value::Null),
            render: Arc::new(Mutex::new(RenderTask::default())),
            render_thread: Mutex::new(None),
            own_writes: Mutex::new(Vec::new()),
            fonts: Arc::new(Mutex::new(None)),
            studio: Arc::new(Mutex::new(studio)),
            edits_version: Arc::new(AtomicU64::new(0)),
            check: Arc::new(Mutex::new(CheckTask::default())),
            check_thread: Mutex::new(None),
            console: Mutex::new(Console::default()),
            console_since: AtomicU64::new(0),
        });
        let accept = {
            let shared = shared.clone();
            thread::Builder::new()
                .name("supermotion-exact-accept".into())
                .spawn(move || accept_loop(listener, &shared))
                .map_err(|error| Error::io("starting the preview server", error))?
        };
        let watcher = {
            let stop = shared.stop.clone();
            let shared = shared.clone();
            match thread::Builder::new().name("supermotion-exact-watch".into()).spawn(move || watch_loop(&shared)) {
                Ok(watcher) => watcher,
                Err(error) => {
                    stop.cancel();
                    return Err(Error::io("starting the source watcher", error));
                }
            }
        };
        Ok(Self { shared, addr, accept: Some(accept), watcher: Some(watcher), audio_dir: Some(audio_dir) })
    }

    pub fn url(&self) -> String {
        let shown = match self.addr.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() || ip.is_loopback() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() || ip.is_loopback() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            ip => ip,
        };
        format!("http://{}/", SocketAddr::new(shown, self.addr.port()))
    }

    pub fn lan_urls(&self) -> Vec<String> {
        let ip = self.addr.ip();
        if ip.is_loopback() {
            return Vec::new();
        }
        let shown = if ip.is_unspecified() { outgoing_ip(ip.is_ipv6()) } else { Some(ip) };
        shown.into_iter().map(|ip| format!("http://{}/", SocketAddr::new(ip, self.addr.port()))).collect()
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn audio_dir(&self) -> &Path {
        &self.shared.audio_path
    }

    pub fn shutdown(self) {
        drop(self);
    }

    fn stop(&mut self) {
        self.shared.stop.cancel();
        lock(&self.shared.state).cancel.cancel();
        if let Some(accept) = self.accept.take() {
            let _ = accept.join();
        }
        lock(&self.shared.stages).clear();
        let threads: Vec<StageThread> = lock(&self.shared.stage_threads).drain(..).collect();
        end_stages(threads);
        if let Some(cancel) = &lock(&self.shared.render).cancel {
            cancel.cancel();
        }
        if let Some(render) = lock(&self.shared.render_thread).take() {
            join_within(render, STAGE_WAIT);
        }
        if let Some(check) = lock(&self.shared.check_thread).take() {
            join_within(check, STAGE_WAIT);
        }
        lock(&self.shared.inspect_queue).take();
        self.shared.inspect_decoders.kill_all();
        if let Some(inspector) = lock(&self.shared.inspect_thread).take() {
            join_within(inspector, STAGE_WAIT);
        }
        if let Some(watcher) = self.watcher.take() {
            join_within(watcher, WATCHER_WAIT);
        }
        {
            let mut state = lock(&self.shared.state);
            state.bundle = None;
            state.compositions.clear();
        }
        drop(self.audio_dir.take());
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn outgoing_ip(v6: bool) -> Option<IpAddr> {
    let (local, remote) = if v6 { ("[::]:0", "[2001:db8::1]:9") } else { ("0.0.0.0:0", "192.0.2.1:9") };
    let socket = UdpSocket::bind(local).ok()?;
    // why: connecting a UDP socket sends nothing; it only makes the system pick the outgoing interface's address.
    socket.connect(remote).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

fn start_version() -> u64 {
    // why: frames are cached as immutable under their version, so a restart on the same port must not reuse old numbers.
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |elapsed| elapsed.as_secs().max(1))
}

struct Shared {
    root: PathBuf,
    images: ImageCache,
    props_file: Option<PathBuf>,
    props_source: Mutex<Option<String>>,
    entry: PathBuf,
    composition: Option<String>,
    props: Mutex<Option<Value>>,
    props_changed: AtomicBool,
    scale: f32,
    system_fonts: bool,
    motion_blur: Option<MotionBlur>,
    extensions: Extensions,
    port: u16,
    lan: bool,
    stop: Cancel,
    state: Mutex<State>,
    stages: Mutex<BTreeMap<String, Stage>>,
    stage_threads: Mutex<Vec<StageThread>>,
    cache: Arc<Mutex<FrameCache<FrameKey>>>,
    audio: Mutex<BTreeMap<AudioKey, AudioSlot>>,
    timelines: Mutex<BTreeMap<(u64, String), Arc<Value>>>,
    waveforms: Mutex<BTreeMap<(u64, String, usize), Arc<Value>>>,
    inspect_queue: Mutex<Option<Sender<InspectJob>>>,
    inspect_thread: Mutex<Option<JoinHandle<()>>>,
    inspect_decoders: DecoderGroup,
    inspections: Mutex<Inspections>,
    selection: Mutex<Value>,
    render: Arc<Mutex<RenderTask>>,
    render_thread: Mutex<Option<JoinHandle<()>>>,
    own_writes: Mutex<Vec<(PathBuf, Instant)>>,
    fonts: Arc<Mutex<Option<Arc<FontRegistry>>>>,
    studio: Arc<Mutex<StudioState>>,
    edits_version: Arc<AtomicU64>,
    check: Arc<Mutex<CheckTask>>,
    check_thread: Mutex<Option<JoinHandle<()>>>,
    console: Mutex<Console>,
    console_since: AtomicU64,
    audio_ready: Condvar,
    audio_serial: AtomicU64,
    gpu: Arc<nsh_render::Gpu>,
    renderer: Renderer,
    stage_serial: AtomicU64,
    audio_path: PathBuf,
    subscribers: Mutex<Vec<Sender<String>>>,
    active: AtomicUsize,
}

#[derive(Default)]
struct State {
    version: u64,
    bundle: Option<Arc<Bundle>>,
    compositions: Vec<CompositionMeta>,
    props: Option<Value>,
    error: Option<ErrorInfo>,
    cancel: Cancel,
}

struct ErrorInfo {
    code: &'static str,
    message: String,
    frame: Option<Value>,
}

#[derive(Default)]
struct Console {
    version: u64,
    lines: Vec<(String, u64)>,
    consumed: u64,
}

fn console_json(shared: &Shared, version: u64) -> (u64, Vec<String>) {
    let (total, recent) = crate::app_log::recent_lines();
    let mut console = lock(&shared.console);
    if console.version != version {
        *console = Console { version, lines: Vec::new(), consumed: shared.console_since.load(Ordering::SeqCst) };
    }
    for text in recent_pushes(&recent, total.saturating_sub(console.consumed)) {
        match console.lines.iter_mut().find(|(seen, _)| *seen == text) {
            Some(entry) => entry.1 += 1,
            None => console.lines.push((text, 1)),
        }
    }
    console.consumed = total;
    (
        console.lines.len() as u64,
        console
            .lines
            .iter()
            .map(|(line, count)| if *count > 1 { format!("{line} (x{count})") } else { line.clone() })
            .collect(),
    )
}

fn recent_pushes(recent: &[String], mut count: u64) -> Vec<String> {
    let mut out = Vec::new();
    for line in recent.iter().rev() {
        if count == 0 {
            break;
        }
        let (text, repeats) = line
            .strip_suffix(')')
            .and_then(|body| body.rsplit_once(" (x"))
            .and_then(|(text, repeats)| repeats.parse::<u64>().ok().map(|repeats| (text, repeats)))
            .unwrap_or((line.as_str(), 1));
        let take = count.min(repeats);
        count -= take;
        out.extend(std::iter::repeat_n(text.to_owned(), take as usize));
    }
    out.reverse();
    out
}

#[derive(Clone)]
enum AudioSlot {
    Pending,
    Done(Option<PathBuf>),
}

type AudioKey = (u64, String, AudioFormat);
type FrameOf = (u64, String, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AudioFormat {
    M4a,
    Wav,
}

impl AudioFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::Wav => "wav",
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::M4a => "audio/mp4",
            Self::Wav => "audio/wav",
        }
    }
}

struct Built {
    bundle: Bundle,
    compositions: Vec<CompositionMeta>,
    props: Option<Value>,
}

fn build(
    entry: &Path,
    props: Option<&Value>,
    composition: Option<&str>,
    extensions: &Extensions,
) -> Result<Built, Error> {
    let bundle = compile_with(
        entry,
        &CompileOptions { extensions: extensions.clone(), studio: true, ..CompileOptions::default() },
    )?;
    let viewport = Size::new(Points(1920.0), Points(1080.0));
    let mut driver = Driver::start(&bundle, viewport, 1.0, ApproxTextEngine)?;
    if let Some(props) = props {
        driver.set_props(props.clone())?;
    }
    driver.resolve_compositions(None)?;
    let compositions = driver.compositions();
    if compositions.is_empty() {
        return Err(Error::composition("the bundle registered no <Composition>"));
    }
    if let Some(id) = composition
        && compositions.iter().all(|meta| meta.id != id)
    {
        return Err(Error::composition(format!("no composition named {id:?} in {}", entry.display())));
    }
    Ok(Built { bundle, compositions, props: props.cloned() })
}

fn publish(shared: &Shared, built: Result<Built, Error>) {
    let error_frame = match &built {
        Err(error) => code_frame(&shared.entry, &error.to_string()),
        Ok(_) => None,
    };
    let (message, retired_audio, prune_before) = {
        let mut stages = lock(&shared.stages);
        let mut state = lock(&shared.state);
        if shared.stop.is_cancelled() {
            return;
        }
        let mut retired_audio = None;
        let mut prune_before = None;
        match built {
            Ok(built) => {
                state.version += 1;
                state.bundle = Some(Arc::new(built.bundle));
                state.compositions = built.compositions;
                state.props = built.props;
                state.error = None;
                stages.clear();
                retired_audio = Some(std::mem::take(&mut state.cancel));
                prune_before = Some(state.version);
                load_sidecar(shared, &state.compositions);
            }
            Err(error) => {
                state.error = Some(ErrorInfo { code: error.code(), message: error.to_string(), frame: error_frame })
            }
        }
        (version_message(&state, shared.edits_version.load(Ordering::SeqCst)).to_string(), retired_audio, prune_before)
    };
    notify(shared, message);
    if let Some(version) = prune_before {
        lock(&shared.cache).retain(|key| key.version >= version);
    }
    if let Some(cancel) = retired_audio {
        cancel.cancel();
        lock(&shared.timelines).clear();
        lock(&shared.waveforms).clear();
        lock(&shared.inspections).clear();
        let mut audio = lock(&shared.audio);
        for slot in audio.values() {
            if let AudioSlot::Done(Some(path)) = slot {
                let _ = std::fs::remove_file(path);
            }
        }
        audio.clear();
        drop(audio);
        join_finished_stages(shared);
    }
}

fn join_finished_stages(shared: &Shared) {
    let finished: Vec<StageThread> = {
        let mut threads = lock(&shared.stage_threads);
        let (finished, running): (Vec<_>, Vec<_>) = threads.drain(..).partition(|thread| thread.handle.is_finished());
        *threads = running;
        finished
    };
    for thread in finished {
        let _ = thread.handle.join();
    }
}

fn notify(shared: &Shared, message: String) {
    lock(&shared.subscribers).retain(|subscriber| subscriber.send(message.clone()).is_ok());
}

fn version_message(state: &State, edits_version: u64) -> Value {
    json!({ "version": state.version, "error": state.error.as_ref().map(error_json), "editsVersion": edits_version })
}

fn error_json(error: &ErrorInfo) -> Value {
    json!({ "code": error.code, "message": error.message, "frame": error.frame.clone().unwrap_or(Value::Null) })
}

fn is_current(shared: &Shared, version: u64) -> bool {
    lock(&shared.state).version == version
}

fn stale(version: u64) -> Failure {
    Failure::new(410, ERR_STALE, format!("version {version} is no longer current"))
}

fn stage_stopped() -> Failure {
    Failure::new(503, ERR_UNAVAILABLE, "the stage stopped")
}

fn rebuild(shared: &Shared) -> Result<Built, Error> {
    shared.console_since.store(crate::app_log::recent_lines().0, Ordering::SeqCst);
    let props = current_props(shared);
    build(&shared.entry, props.as_ref(), shared.composition.as_deref(), &shared.extensions)
}

fn current_props(shared: &Shared) -> Option<Value> {
    lock(&shared.props).clone()
}

fn load_saved_props(shared: &Shared) {
    if current_props(shared).is_some() {
        return;
    }
    let Some(composition) = selected_composition(shared) else { return };
    let relative = format!("{composition}.props.json");
    let real = std::fs::canonicalize(shared.root.join(&relative)).ok().filter(|real| real.starts_with(&shared.root));
    let Some(real) = real else { return };
    let loaded = std::fs::read_to_string(&real)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, error.to_string()))
        .and_then(|text| props_from_text(&text));
    match loaded {
        Ok(props) => {
            *lock(&shared.props) = Some(props);
            *lock(&shared.props_source) = Some(relative.clone());
            publish(shared, rebuild(shared));
            let _ = writeln!(std::io::stderr(), "note: loaded props from {relative}");
        }
        Err(failure) => {
            let _ = writeln!(std::io::stderr(), "note: {relative} was not loaded: {}", failure.message);
        }
    }
}

fn watch_loop(shared: &Shared) {
    let mut last = snapshot(&shared.entry);
    publish(shared, rebuild(shared));
    load_saved_props(shared);
    let mut changed: Vec<PathBuf> = Vec::new();
    let mut changed_at: Option<Instant> = None;
    while !shared.stop.is_cancelled() {
        thread::sleep(WATCH_POLL);
        if shared.stop.is_cancelled() {
            return;
        }
        if shared.props_changed.swap(false, Ordering::SeqCst) {
            publish(shared, rebuild(shared));
            continue;
        }
        let now = snapshot(&shared.entry);
        if now != last {
            let fresh: Vec<PathBuf> =
                crate::cli::changed_paths(&last, &now).into_iter().filter(|path| !is_own_write(shared, path)).collect();
            last = now;
            if !fresh.is_empty() {
                changed.extend(fresh);
                changed_at = Some(Instant::now());
            }
        } else if changed_at.is_some_and(|at| at.elapsed() >= DEBOUNCE) {
            changed_at = None;
            let paths = std::mem::take(&mut changed);
            let (restart, render) = crate::cli::watch_decision(&paths, crate::cli::in_runner());
            if restart {
                let _ = writeln!(std::io::stderr(), "{}", crate::cli::RESTART_NOTE);
            }
            if render {
                publish(shared, rebuild(shared));
            }
        }
    }
}

fn remember_write(shared: &Shared, path: &Path) {
    let mut writes = lock(&shared.own_writes);
    writes.retain(|(written, at)| written != path && at.elapsed() < OWN_WRITE_WINDOW);
    writes.push((path.to_path_buf(), Instant::now()));
}

fn is_own_write(shared: &Shared, path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let directory = |path: &Path| path.parent().and_then(|parent| parent.canonicalize().ok());
    let place = directory(path);
    lock(&shared.own_writes).iter().any(|(written, at)| {
        if at.elapsed() >= OWN_WRITE_WINDOW {
            return false;
        }
        let stem = written.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
        let named = Some(name) == written.file_name().and_then(|name| name.to_str())
            || (!stem.is_empty() && name.starts_with(&format!("{stem}.partial-")));
        named && place.is_some() && place == directory(written)
    })
}

fn accept_loop(listener: TcpListener, shared: &Arc<Shared>) {
    if listener.set_nonblocking(true).is_err() {
        return;
    }
    while !shared.stop.is_cancelled() {
        match listener.accept() {
            Ok((stream, _)) => {
                if shared.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    shared.active.fetch_sub(1, Ordering::SeqCst);
                    refuse(stream);
                    continue;
                }
                let slot = Slot(shared.clone());
                let _ = thread::Builder::new().name("supermotion-exact-connection".into()).spawn(move || {
                    let slot = slot;
                    serve_connection(stream, &slot.0);
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

struct Slot(Arc<Shared>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

fn refuse(mut stream: TcpStream) {
    if stream.set_nonblocking(false).is_ok() {
        let _ = refuse_and_close(
            &mut stream,
            &Failure { retry_after: true, ..Failure::new(503, ERR_UNAVAILABLE, "too many connections") },
        );
    }
}

fn serve_connection(mut stream: TcpStream, shared: &Shared) {
    if stream.set_nonblocking(false).is_err()
        || stream.set_read_timeout(Some(POLL)).is_err()
        || stream.set_write_timeout(Some(IDLE)).is_err()
    {
        return;
    }
    let _ = stream.set_nodelay(true);
    let mut pending = Vec::new();
    let mut idle_since = Instant::now();
    loop {
        let head = match read_head(&mut stream, &mut pending, shared, idle_since) {
            Ok(Some(head)) => head,
            Ok(None) => return,
            Err(failure) => {
                let _ = refuse_and_close(&mut stream, &failure);
                return;
            }
        };
        let body = match read_request_body(&mut stream, &mut pending, &head, shared) {
            Ok(body) => body,
            Err(failure) => {
                let _ = refuse_and_close(&mut stream, &failure);
                return;
            }
        };
        let keep = match respond(&mut stream, &head, body.as_deref(), shared) {
            Ok(keep) => keep,
            Err(_) => return,
        };
        if !keep || shared.stop.is_cancelled() {
            return;
        }
        idle_since = Instant::now();
    }
}

fn read_request_body(
    stream: &mut impl Read,
    pending: &mut Vec<u8>,
    head: &Head,
    shared: &Shared,
) -> Result<Option<String>, Failure> {
    if !head.has_body {
        return Ok(None);
    }
    let length = match head.content_length {
        Some(length) if is_body_post(head) && !head.chunked_or_expect => length,
        _ => {
            return Err(Failure::new(
                400,
                ERR_BAD_REQUEST,
                "send a Content-Length body without Expect or Transfer-Encoding",
            ));
        }
    };
    let limit = body_limit(path_of(&head.target));
    if length > limit as u64 {
        return Err(Failure::new(400, ERR_BAD_REQUEST, format!("the body is larger than {limit} bytes")));
    }
    let length = length as usize;
    let started = Instant::now();
    let mut chunk = [0u8; 4096];
    while pending.len() < length {
        if shared.stop.is_cancelled() || started.elapsed() >= IDLE {
            return Err(Failure::new(400, ERR_BAD_REQUEST, "the body did not arrive"));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(Failure::new(400, ERR_BAD_REQUEST, "the body ended early")),
            Ok(read) => pending.extend_from_slice(&chunk[..read]),
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => return Err(Failure::new(400, ERR_BAD_REQUEST, "the body could not be read")),
        }
    }
    let body: Vec<u8> = pending.drain(..length).collect();
    String::from_utf8(body).map(Some).map_err(|_| Failure::new(400, ERR_BAD_REQUEST, "the body is not UTF-8"))
}

fn body_limit(path: &str) -> usize {
    if DOCUMENT_ROUTES.contains(&path) { MAX_EDITS } else { MAX_PROPS }
}

fn refuse_and_close(stream: &mut TcpStream, failure: &Failure) -> io::Result<()> {
    send_failure(stream, false, failure)?;
    // why: a socket closed with unread request bytes sends a reset that can cut the answer off before the client reads it.
    let _ = stream.shutdown(Shutdown::Write);
    let deadline = Instant::now() + DRAIN;
    let mut drained = 0;
    let mut chunk = [0u8; 4096];
    while Instant::now() < deadline && drained < DRAIN_BYTES {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => drained += read,
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

fn read_head(
    stream: &mut impl Read,
    pending: &mut Vec<u8>,
    shared: &Shared,
    idle_since: Instant,
) -> Result<Option<Head>, Failure> {
    let mut chunk = [0u8; 1024];
    loop {
        if let Some(head) = take_head(pending)? {
            return Ok(Some(head));
        }
        if shared.stop.is_cancelled() || idle_since.elapsed() >= IDLE {
            return Ok(None);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(read) => pending.extend_from_slice(&chunk[..read]),
            Err(error)
                if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(_) => return Ok(None),
        }
    }
}

fn take_head(pending: &mut Vec<u8>) -> Result<Option<Head>, Failure> {
    let Some(end) = pending.windows(4).position(|window| window == b"\r\n\r\n").map(|at| at + 4) else {
        if pending.len() >= MAX_HEAD {
            return Err(Failure::new(431, ERR_HEAD_TOO_LARGE, "the request head is larger than 8 KB"));
        }
        return Ok(None);
    };
    if end > MAX_HEAD {
        return Err(Failure::new(431, ERR_HEAD_TOO_LARGE, "the request head is larger than 8 KB"));
    }
    let head = parse_head(&pending[..end]).map_err(|_| Failure::new(400, ERR_BAD_REQUEST, "malformed request head"))?;
    pending.drain(..end);
    Ok(Some(head))
}

#[derive(Debug, PartialEq, Eq)]
struct Head {
    method: String,
    target: String,
    host: Option<String>,
    range: Option<String>,
    sec_fetch_site: Option<String>,
    keep_alive: bool,
    has_body: bool,
    content_length: Option<u64>,
    chunked_or_expect: bool,
    origin: Option<String>,
    content_type: Option<String>,
}

fn parse_head(bytes: &[u8]) -> Result<Head, ()> {
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    let mut lines = text.split("\r\n");
    let request = lines.next().ok_or(())?;
    let mut parts = request.split(' ');
    let (Some(method), Some(target), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(());
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0")
        || !target.starts_with('/')
        || target.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(());
    }
    let mut head = Head {
        method: method.to_owned(),
        target: target.to_owned(),
        host: None,
        range: None,
        sec_fetch_site: None,
        keep_alive: version == "HTTP/1.1",
        has_body: false,
        content_length: None,
        chunked_or_expect: false,
        origin: None,
        content_type: None,
    };
    for line in lines {
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(())?;
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => {
                if head.host.replace(value.to_owned()).is_some() {
                    return Err(());
                }
            }
            "range" => head.range = Some(value.to_owned()),
            "sec-fetch-site" => head.sec_fetch_site = Some(value.to_owned()),
            "origin" => head.origin = Some(value.to_owned()),
            "content-type" => head.content_type = Some(value.to_owned()),
            "content-length" => {
                let length = value.parse::<u64>().map_err(|_| ())?;
                if head.content_length.replace(length).is_some() {
                    return Err(());
                }
                head.has_body |= length != 0;
            }
            "transfer-encoding" | "expect" => {
                head.chunked_or_expect = true;
                head.has_body = true;
            }
            "connection" => {
                for token in value.split(',') {
                    match token.trim().to_ascii_lowercase().as_str() {
                        "close" => head.keep_alive = false,
                        "keep-alive" => head.keep_alive = true,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(head)
}

// why: refusing foreign Host names is what stops DNS rebinding; an IP literal cannot be rebound.
fn host_allowed(host: Option<&str>, port: u16, lan: bool) -> bool {
    let Some(host) = host.map(str::to_ascii_lowercase) else { return false };
    let (name, named_port) = match host.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((name, "")) => (name, None),
            Some((name, tail)) => match tail.strip_prefix(':') {
                Some(text) => (name, Some(text)),
                None => return false,
            },
            None => return false,
        },
        None => match host.rsplit_once(':') {
            Some((name, text)) => (name, Some(text)),
            None => (host.as_str(), None),
        },
    };
    let port_matches = match named_port {
        Some(text) => text.parse::<u16>() == Ok(port),
        None => port == 80,
    };
    port_matches && (matches!(name, "127.0.0.1" | "localhost" | "::1") || (lan && name.parse::<IpAddr>().is_ok()))
}

fn origin_allowed(origin: Option<&str>, host: Option<&str>) -> bool {
    let Some(origin) = origin else { return true };
    let origin = origin.trim().to_ascii_lowercase();
    let (default, named) = match (origin.strip_prefix("http://"), origin.strip_prefix("https://")) {
        (Some(named), _) => (80, named),
        (None, Some(named)) => (443, named),
        _ => return false,
    };
    let Some(host) = host else { return false };
    authority(named, default).zip(authority(host, 80)).is_some_and(|(origin, host)| origin == host)
}

fn authority(text: &str, default_port: u16) -> Option<(String, u16)> {
    let text = text.trim().trim_end_matches('/');
    let (name, port) = match text.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((name, "")) => (name, default_port),
            Some((name, tail)) => (name, tail.strip_prefix(':')?.parse().ok()?),
            None => return None,
        },
        None => match text.rsplit_once(':') {
            Some((name, text)) => (name, text.parse().ok()?),
            None => (text, default_port),
        },
    };
    Some((name.to_ascii_lowercase(), port))
}

fn is_json(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|value| {
        value.split(';').next().is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
    })
}

fn fetch_site_allowed(site: Option<&str>) -> bool {
    site.is_none_or(|site| matches!(site.trim().to_ascii_lowercase().as_str(), "same-origin" | "none"))
}

#[derive(Debug, PartialEq)]
enum Target {
    Page,
    State,
    Timeline { version: u64, composition: String },
    Frame { version: u64, composition: String, frame: u32, scale: f32, format: Format, hidden: Vec<String> },
    Audio { version: u64, composition: String, format: AudioFormat },
    Waveform { version: u64, composition: String, buckets: usize },
    Inspect { version: u64, composition: String, frame: u32, point: Option<(f32, f32)> },
    Selection,
    RenderStatus,
    Edits { composition: Option<String> },
    CheckStatus,
    Assets,
    Font(String),
}

const BODY_ROUTES: [&str; 12] = [
    "/api/props",
    "/api/props/save",
    "/api/selection",
    "/api/render",
    "/api/render/cancel",
    "/api/edits",
    "/api/edits/undo",
    "/api/edits/redo",
    "/api/edits/save",
    "/api/edits/export-tsx",
    "/api/check",
    "/api/check/cancel",
];
const EMPTY_BODY_ROUTES: [&str; 6] = [
    "/api/edits/undo",
    "/api/edits/redo",
    "/api/edits/save",
    "/api/edits/export-tsx",
    "/api/check",
    "/api/check/cancel",
];
const DOCUMENT_ROUTES: [&str; 2] = ["/api/edits", "/api/edits/export-tsx"];

fn path_of(target: &str) -> &str {
    target.split_once('?').map_or(target, |(path, _)| path)
}

fn is_body_post(head: &Head) -> bool {
    head.method == "POST" && BODY_ROUTES.contains(&path_of(&head.target))
}

fn is_event_stream(target: &str) -> bool {
    target.split_once('?').map_or(target, |(path, _)| path) == "/api/events"
}

fn parse_target(target: &str) -> Result<Target, Failure> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match path {
        "/" => return Ok(Target::Page),
        "/api/state" => return Ok(Target::State),
        "/api/selection" => return Ok(Target::Selection),
        "/api/render/status" => return Ok(Target::RenderStatus),
        "/api/edits" => {
            return Ok(Target::Edits {
                composition: match query_value(query, "composition") {
                    Some(id) => Some(decode_segment(id)?),
                    None => None,
                },
            });
        }
        "/api/check/status" => return Ok(Target::CheckStatus),
        "/api/assets" => return Ok(Target::Assets),
        "/api/props" => return Err(Failure::new(405, ERR_METHOD, "props are posted to /api/props, not read")),
        "/api/check" => return Err(Failure::new(405, ERR_METHOD, "a check is posted to /api/check, not read")),
        _ => {}
    }
    let not_found = || Failure::new(404, ERR_NOT_FOUND, format!("no route for {path}"));
    let segments: Vec<&str> = path.split('/').collect();
    match segments.as_slice() {
        ["", "frame", version, composition, file] => {
            let (number, extension) = file.rsplit_once('.').ok_or_else(not_found)?;
            if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(not_found());
            }
            let frame = number
                .parse::<u32>()
                .map_err(|_| Failure::new(404, ERR_FRAME_RANGE, format!("frame {number} is out of range")))?;
            let default_format = match extension {
                "png" => Format::Png,
                "jpg" => Format::Jpeg,
                _ => return Err(not_found()),
            };
            let scale = match query_value(query, "scale") {
                Some(text) => parse_scale(text)?,
                None => 1.0,
            };
            let format = match query_value(query, "format") {
                None => default_format,
                Some("png") => Format::Png,
                Some("jpeg") => Format::Jpeg,
                Some(other) => {
                    return Err(Failure::new(400, ERR_BAD_REQUEST, format!("format must be png or jpeg, not {other}")));
                }
            };
            let hidden = studio_edits::parse_hide(query)
                .ok_or_else(|| Failure::new(400, ERR_BAD_REQUEST, "hide must list up to 16 layer ids"))?;
            Ok(Target::Frame {
                version: parse_version(version)?,
                composition: decode_segment(composition)?,
                frame,
                scale,
                format,
                hidden,
            })
        }
        ["", "api", "inspect", version, composition, frame] => {
            let frame = frame
                .parse::<u32>()
                .ok()
                .filter(|_| frame.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or_else(|| Failure::new(404, ERR_FRAME_RANGE, format!("frame {frame} is out of range")))?;
            let coordinate = |name: &str| -> Result<Option<f32>, Failure> {
                query_value(query, name)
                    .map(|text| {
                        text.parse::<f32>().ok().filter(|value| value.is_finite()).ok_or_else(|| {
                            Failure::new(400, ERR_BAD_REQUEST, format!("{name} must be a number, got {text}"))
                        })
                    })
                    .transpose()
            };
            let point = match (coordinate("x")?, coordinate("y")?) {
                (Some(x), Some(y)) => Some((x, y)),
                (None, None) => None,
                _ => return Err(Failure::new(400, ERR_BAD_REQUEST, "a point needs both x and y")),
            };
            Ok(Target::Inspect {
                version: parse_version(version)?,
                composition: decode_segment(composition)?,
                frame,
                point,
            })
        }
        ["", "api", "waveform", version, composition] => {
            let buckets = match query_value(query, "buckets") {
                None => DEFAULT_WAVEFORM_BUCKETS,
                Some(text) => {
                    text.parse::<usize>().ok().filter(|count| (1..=MAX_WAVEFORM_BUCKETS).contains(count)).ok_or_else(
                        || {
                            Failure::new(
                                400,
                                ERR_BAD_REQUEST,
                                format!("buckets must be from 1 to {MAX_WAVEFORM_BUCKETS}, got {text}"),
                            )
                        },
                    )?
                }
            };
            Ok(Target::Waveform {
                version: parse_version(version)?,
                composition: decode_segment(composition)?,
                buckets,
            })
        }
        ["", "api", "timeline", version, composition] => {
            Ok(Target::Timeline { version: parse_version(version)?, composition: decode_segment(composition)? })
        }
        ["", "api", "fonts", family] if !family.is_empty() => Ok(Target::Font(decode_segment(family)?)),
        ["", "audio", version, file] => {
            let (id, format) = match (file.strip_suffix(".m4a"), file.strip_suffix(".wav")) {
                (Some(id), _) => (id, AudioFormat::M4a),
                (None, Some(id)) => (id, AudioFormat::Wav),
                (None, None) => return Err(not_found()),
            };
            Ok(Target::Audio { version: parse_version(version)?, composition: decode_segment(id)?, format })
        }
        _ => Err(not_found()),
    }
}

fn parse_version(text: &str) -> Result<u64, Failure> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no version {text}")));
    }
    text.parse().map_err(|_| Failure::new(404, ERR_NOT_FOUND, format!("no version {text}")))
}

fn parse_scale(text: &str) -> Result<f32, Failure> {
    match text.parse::<f32>() {
        Ok(scale) if scale.is_finite() && scale > 0.0 && scale <= MAX_SCALE => Ok(scale),
        _ => Err(Failure::new(
            400,
            ERR_BAD_REQUEST,
            format!("scale must be above 0 and at most {MAX_SCALE}, got {text}"),
        )),
    }
}

fn decode_segment(segment: &str) -> Result<String, Failure> {
    percent_decode(segment)
        .ok_or_else(|| Failure::new(400, ERR_BAD_REQUEST, "a path segment is not valid UTF-8 percent-encoding"))
}

fn query_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = bytes.get(at + 1..at + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let digits = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

struct Body {
    status: u16,
    headers: Vec<(&'static str, String)>,
    data: Arc<Vec<u8>>,
}

fn respond(stream: &mut TcpStream, head: &Head, body: Option<&str>, shared: &Shared) -> io::Result<bool> {
    let keep = head.keep_alive;
    if !host_allowed(head.host.as_deref(), shared.port, shared.lan) {
        let named = if shared.lan { "an IP address of this machine or localhost" } else { "127.0.0.1 or localhost" };
        let failure = Failure::new(403, ERR_FORBIDDEN_HOST, format!("the Host header must name {named}"));
        send_failure(stream, keep, &failure)?;
        return Ok(keep);
    }
    if !fetch_site_allowed(head.sec_fetch_site.as_deref()) {
        let failure = Failure::new(403, ERR_FORBIDDEN_SITE, "requests from another site are refused");
        send_failure(stream, keep, &failure)?;
        return Ok(keep);
    }
    // why: browsers omit Sec-Fetch-Site on plain HTTP to a LAN address, so the Origin header is checked too.
    if !origin_allowed(head.origin.as_deref(), head.host.as_deref()) {
        let failure = Failure::new(403, ERR_FORBIDDEN_SITE, "requests from another origin are refused");
        send_failure(stream, keep, &failure)?;
        return Ok(keep);
    }
    // why: a cross-site form can post text/plain without a preflight, but not application/json.
    if is_body_post(head) && !is_json(head.content_type.as_deref()) {
        let failure = Failure::new(415, ERR_CONTENT_TYPE, "posts must be sent as application/json");
        send_failure(stream, keep, &failure)?;
        return Ok(keep);
    }
    if is_body_post(head) {
        let path = path_of(&head.target);
        let result = match body {
            Some(text) => post_body(shared, path, text),
            None if path == "/api/render/cancel" => Ok(cancel_render(shared)),
            None if EMPTY_BODY_ROUTES.contains(&path) => post_body(shared, path, "{}"),
            None => Err(Failure::new(400, ERR_BAD_REQUEST, format!("{path} needs a JSON body"))),
        };
        return answer(stream, keep, shared, result);
    }
    if head.method != "GET" {
        let routes = BODY_ROUTES.join(", ");
        send_failure(
            stream,
            keep,
            &Failure::new(405, ERR_METHOD, format!("only GET, and POST to {routes}, is served")),
        )?;
        return Ok(keep);
    }
    if is_event_stream(&head.target) {
        serve_events(stream, shared)?;
        return Ok(false);
    }
    if path_of(&head.target) == "/api/render/file" {
        return serve_render_file(stream, keep, &head.target, shared);
    }
    match parse_target(&head.target) {
        Ok(Target::Frame { version, composition, frame, scale, format, hidden }) => {
            serve_frame(stream, keep, shared, &FrameRequest { version, composition, frame, scale, format, hidden })
        }
        other => answer(stream, keep, shared, other.and_then(|target| body_for(target, head.range.as_deref(), shared))),
    }
}

fn serve_frame(stream: &mut TcpStream, keep: bool, shared: &Shared, request: &FrameRequest) -> io::Result<bool> {
    let content_type = match request.format {
        Format::Png => "image/png",
        Format::Jpeg => "image/jpeg",
    };
    // why: Chrome logs a frame with no response or a non-2xx status as a console error, so both answer 204.
    match frame_bytes(shared, request) {
        Ok(Some(data)) => answer(
            stream,
            keep,
            shared,
            Ok(Body {
                status: 200,
                headers: vec![
                    ("Content-Type", content_type.into()),
                    ("Cache-Control", "max-age=3600, immutable".into()),
                ],
                data,
            }),
        ),
        Err(failure) if cut_by_rebuild(shared, &failure) => answer(
            stream,
            keep,
            shared,
            Ok(Body {
                status: 204,
                headers: vec![("Cache-Control", "no-store".into()), ("Retry-After", "1".into())],
                data: Arc::default(),
            }),
        ),
        Err(failure) => answer(stream, keep, shared, Err(failure)),
        Ok(None) => answer(
            stream,
            keep,
            shared,
            Ok(Body { status: 204, headers: vec![("Cache-Control", "no-store".into())], data: Arc::default() }),
        ),
    }
}

fn cut_by_rebuild(shared: &Shared, failure: &Failure) -> bool {
    !shared.stop.is_cancelled() && matches!(failure.status, 410 | 503)
}

fn answer(stream: &mut TcpStream, keep: bool, shared: &Shared, result: Result<Body, Failure>) -> io::Result<bool> {
    match result {
        Ok(body) => {
            let headers: Vec<(&str, &str)> = body.headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
            send(stream, keep, body.status, &headers, &body.data)?;
        }
        Err(failure) => {
            let frame = if failure.status >= 500 { code_frame(&shared.entry, &failure.message) } else { None };
            send_failure(stream, keep, &Failure { frame: frame.map(Box::new), ..failure })?;
        }
    }
    Ok(keep)
}

fn body_for(target: Target, range: Option<&str>, shared: &Shared) -> Result<Body, Failure> {
    match target {
        Target::Page => Ok(text_body("text/html; charset=utf-8", PAGE.as_bytes().to_vec())),
        Target::State => Ok(text_body("application/json", state_json(shared).to_string().into_bytes())),
        Target::Frame { .. } => unreachable!("respond serves frames with the connection in hand"),
        Target::Timeline { version, composition } => timeline_body(shared, version, &composition),
        Target::Audio { version, composition, format } => audio_body(shared, version, &composition, format, range),
        Target::Waveform { version, composition, buckets } => waveform_body(shared, version, &composition, buckets),
        Target::Inspect { version, composition, frame, point } => {
            inspect_body(shared, version, &composition, frame, point)
        }
        Target::Selection => Ok(json_body(200, &json!({ "selection": lock(&shared.selection).clone() }))),
        Target::RenderStatus => Ok(json_body(200, &lock(&shared.render).json())),
        Target::Edits { composition } => {
            let composition = match composition {
                Some(id) => {
                    if composition_of(shared, &id).is_none() {
                        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no composition {id}")));
                    }
                    Some(id)
                }
                None => selected_composition(shared),
            };
            Ok(json_body(200, &edits_json(shared, composition)))
        }
        Target::CheckStatus => Ok(json_body(200, &lock(&shared.check).json())),
        Target::Assets => Ok(json_body(200, &assets_json(&shared.root))),
        Target::Font(family) => match studio_edits::bundled_font(&family) {
            Some(bytes) => Ok(Body {
                status: 200,
                headers: vec![
                    ("Content-Type", "font/ttf".into()),
                    ("Cache-Control", format!("max-age=3600, immutable, version={}", lock(&shared.state).version)),
                ],
                data: Arc::new(bytes.to_vec()),
            }),
            None => Err(Failure::new(404, ERR_NOT_FOUND, format!("no bundled font named {family}"))),
        },
    }
}

fn assets_json(root: &Path) -> Value {
    let mut images = Vec::new();
    let mut queue = vec![(root.to_path_buf(), 0usize)];
    while let Some((directory, depth)) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') || ASSET_SKIP.contains(&name) || kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_ASSET_DEPTH {
                    queue.push((path, depth + 1));
                }
            } else if is_image_name(name)
                && let Ok(metadata) = entry.metadata()
            {
                images.push(json!({ "path": relative_posix(&path, root), "bytes": metadata.len() }));
            }
        }
    }
    images.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    images.truncate(MAX_ASSETS);
    json!({ "images": images })
}

fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, extension)| ASSET_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
}

fn relative_posix(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn text_body(content_type: &str, data: Vec<u8>) -> Body {
    Body {
        status: 200,
        headers: vec![("Content-Type", content_type.into()), ("Cache-Control", "no-store".into())],
        data: Arc::new(data),
    }
}

fn state_json(shared: &Shared) -> Value {
    let state = lock(&shared.state);
    let compositions: Vec<Value> = state
        .compositions
        .iter()
        .map(|meta| {
            json!({
                "id": meta.id,
                "width": meta.width,
                "height": meta.height,
                "fps": meta.fps,
                "durationInFrames": meta.duration_in_frames,
                "alpha": has_alpha(meta),
                "schema": meta.schema.clone(),
            })
        })
        .collect();
    let (console_total, console) = console_json(shared, state.version);
    json!({
        "version": state.version,
        "entry": shared.entry.display().to_string(),
        "scale": shared.scale,
        "systemFonts": shared.system_fonts,
        "motionBlur": shared.motion_blur.map(|blur| json!({ "samples": blur.samples, "shutterAngle": blur.shutter_angle })),
        "compositions": compositions,
        "selected": selected_in(&state, shared.composition.as_deref()),
        "error": state.error.as_ref().map(error_json),
        "props": state.props.clone(),
        "propsSource": lock(&shared.props_source).clone(),
        "consoleTotal": console_total,
        "console": console,
        "editsVersion": shared.edits_version.load(Ordering::SeqCst),
        "fonts": studio_edits::fonts(),
    })
}

fn has_alpha(meta: &CompositionMeta) -> bool {
    meta.background.0.to_be_bytes()[3] < 255
}

fn serve_events(stream: &mut TcpStream, shared: &Shared) -> io::Result<()> {
    let (subscriber, messages) = mpsc::channel::<String>();
    lock(&shared.subscribers).push(subscriber);
    stream.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{SECURITY_HEADERS}Connection: close\r\n\r\n")
            .as_bytes(),
    )?;
    let current = version_message(&lock(&shared.state), shared.edits_version.load(Ordering::SeqCst)).to_string();
    stream.write_all(format!("data: {current}\n\n").as_bytes())?;
    stream.flush()?;
    let mut last_write = Instant::now();
    while !shared.stop.is_cancelled() {
        match messages.recv_timeout(POLL) {
            Ok(message) => {
                stream.write_all(format!("data: {message}\n\n").as_bytes())?;
                last_write = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {
                if last_write.elapsed() >= KEEP_ALIVE {
                    stream.write_all(b": keep-alive\n\n")?;
                    last_write = Instant::now();
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        stream.flush()?;
    }
    Ok(())
}

fn audio_body(
    shared: &Shared,
    version: u64,
    composition: &str,
    format: AudioFormat,
    range: Option<&str>,
) -> Result<Body, Failure> {
    let build = current_bundle(shared, version, composition)?;
    let path = audio_file(shared, version, composition, format, &build)?
        .ok_or_else(|| Failure::new(404, ERR_NO_AUDIO, format!("composition {composition} has no audio")))?;
    let mut file = File::open(&path).map_err(|error| Failure::new(500, ERR_UNAVAILABLE, error.to_string()))?;
    let len = file.metadata().map_err(|error| Failure::new(500, ERR_UNAVAILABLE, error.to_string()))?.len();
    let (status, start, end) = match parse_range(range, len) {
        Err(()) => {
            return Err(Failure {
                content_range: Some(format!("bytes */{len}")),
                ..Failure::new(416, ERR_RANGE, format!("the audio is {len} bytes"))
            });
        }
        Ok(None) => (200, 0, len.saturating_sub(1)),
        Ok(Some((start, end))) => (206, start, end),
    };
    let mut data = vec![0u8; if len == 0 { 0 } else { (end - start + 1) as usize }];
    file.seek(SeekFrom::Start(start))
        .and_then(|_| file.read_exact(&mut data))
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("reading the audio: {error}")))?;
    let mut headers = vec![
        ("Content-Type", format.content_type().into()),
        ("Accept-Ranges", "bytes".into()),
        ("Cache-Control", "no-store".into()),
    ];
    if status == 206 {
        headers.push(("Content-Range", format!("bytes {start}-{end}/{len}")));
    }
    Ok(Body { status, headers, data: Arc::new(data) })
}

#[derive(Default)]
struct RenderTask {
    serial: u64,
    state: &'static str,
    codec: &'static str,
    preset: Option<&'static str>,
    crf: Option<u8>,
    muted: bool,
    scale: Option<f32>,
    frame: u32,
    total: u32,
    output: String,
    path: Option<PathBuf>,
    error: Option<String>,
    cancel: Option<Cancel>,
}

impl RenderTask {
    fn running(&self) -> bool {
        self.state == "running"
    }

    fn json(&self) -> Value {
        json!({
            "id": self.serial,
            "state": if self.state.is_empty() { "idle" } else { self.state },
            "codec": self.codec,
            "preset": self.preset,
            "crf": self.crf,
            "muted": self.muted,
            "scale": self.scale,
            "frame": self.frame,
            "total": self.total,
            "output": self.output,
            "path": self.path.as_ref().map(|path| path.display().to_string()),
            "error": self.error,
        })
    }
}

type RenderCodec = (&'static str, Codec, &'static [&'static str]);

const RENDER_PRESETS: [nsh_media::Preset; 9] = [
    nsh_media::Preset::UltraFast,
    nsh_media::Preset::SuperFast,
    nsh_media::Preset::VeryFast,
    nsh_media::Preset::Faster,
    nsh_media::Preset::Fast,
    nsh_media::Preset::Medium,
    nsh_media::Preset::Slow,
    nsh_media::Preset::Slower,
    nsh_media::Preset::VerySlow,
];
const PRESET_NAMES: &str = "ultrafast, superfast, veryfast, faster, fast, medium, slow, slower or veryslow";

fn takes_preset(codec: Codec) -> bool {
    matches!(codec, Codec::H264 | Codec::Hevc | Codec::Vp9 | Codec::Av1)
}

const RENDER_CODECS: [RenderCodec; 5] = [
    ("h264", Codec::H264, &["mp4", "mov", "mkv"]),
    ("hevc", Codec::Hevc, &["mp4", "mov", "mkv"]),
    ("prores4444", Codec::ProRes4444, &["mov"]),
    ("gif", Codec::Gif, &["gif"]),
    ("webp", Codec::WebpAnim, &["webp"]),
];

fn start_render(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let bad = |message: String| Failure::new(400, ERR_BAD_REQUEST, message);
    let request: Value =
        serde_json::from_str(text).map_err(|error| bad(format!("the render request is not JSON: {error}")))?;
    let field = |name: &str| request.get(name).filter(|value| !value.is_null());
    let composition =
        field("composition").and_then(Value::as_str).ok_or_else(|| bad("a render names its composition".into()))?;
    let output = field("output").and_then(Value::as_str).ok_or_else(|| bad("a render names its output file".into()))?;
    let codec_name = field("codec").and_then(Value::as_str).unwrap_or("h264");
    let (codec_name, codec, extensions) = RENDER_CODECS
        .iter()
        .find(|(name, _, _)| *name == codec_name)
        .copied()
        .ok_or_else(|| bad(format!("codec must be h264, hevc, prores4444, gif or webp, not {codec_name}")))?;
    let extension = Path::new(output).extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase);
    if !extension.as_deref().is_some_and(|ext| extensions.contains(&ext)) {
        return Err(bad(format!("a {codec_name} render is written as .{}", extensions.join(", ."))));
    }
    let size = match (field("width"), field("height")) {
        (None, None) => None,
        (Some(width), Some(height)) => {
            let pixel = |value: &Value, name: &str| {
                value
                    .as_u64()
                    .and_then(|side| u32::try_from(side).ok())
                    .filter(|side| side % 2 == 0 && (MIN_FRAME_SIDE..=MAX_FRAME_SIDE).contains(side))
                    .ok_or_else(|| {
                        bad(format!(
                            "{name} must be an even number of pixels from {MIN_FRAME_SIDE} to {MAX_FRAME_SIDE}"
                        ))
                    })
            };
            Some((pixel(width, "width")?, pixel(height, "height")?))
        }
        _ => return Err(bad("a render sends width and height together, or neither".into())),
    };
    let scale = match field("scale") {
        None => None,
        Some(value) => Some(
            value
                .as_f64()
                .map(|scale| scale as f32)
                .filter(|scale| scale.is_finite() && *scale > 0.0 && *scale <= MAX_SCALE)
                .ok_or_else(|| bad(format!("scale must be above 0 and at most {MAX_SCALE}")))?,
        ),
    };
    let draft = field("draft").and_then(Value::as_bool).unwrap_or(false);
    let preset = match field("preset") {
        None => None,
        Some(value) => {
            let name = value.as_str().ok_or_else(|| bad(format!("preset must be {PRESET_NAMES}")))?;
            Some(
                RENDER_PRESETS
                    .iter()
                    .copied()
                    .find(|preset| preset.name() == name)
                    .ok_or_else(|| bad(format!("preset must be {PRESET_NAMES}, not {name}")))?,
            )
        }
    };
    let crf = match field("crf") {
        None => None,
        Some(value) => Some(
            u8::try_from(
                value
                    .as_u64()
                    .filter(|crf| *crf <= 51)
                    .ok_or_else(|| bad("crf must be a whole number from 0 to 51".to_owned()))?,
            )
            .expect("at most 51"),
        ),
    };
    for name in ["muted", "overwrite"] {
        if field(name).is_some_and(|value| !value.is_boolean()) {
            return Err(bad(format!("{name} must be true or false")));
        }
    }
    let (preset, crf) = if takes_preset(codec) { (preset, crf) } else { (None, None) };
    let muted = field("muted").and_then(Value::as_bool).unwrap_or(false);
    let overwrite = field("overwrite").and_then(Value::as_bool).unwrap_or(false);
    let props = match field("props") {
        Some(props) if props.is_object() => Some(props.clone()),
        Some(_) => return Err(bad("the render's props must be a JSON object".into())),
        None => lock(&shared.state).props.clone(),
    };
    let meta = lock(&shared.state)
        .compositions
        .iter()
        .find(|meta| meta.id == composition)
        .cloned()
        .ok_or_else(|| Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")))?;
    let duration = meta.duration_in_frames;
    let scale = match (scale, size) {
        (None, None) => 1.0,
        (Some(scale), None) => scale,
        (Some(_), Some(_)) => return Err(bad("a render sends scale, or width and height, not both".into())),
        (None, Some((width, height))) => render::size_scale(width, height, &meta).ok_or_else(|| {
            bad(format!(
                "{width}x{height} has different proportions from the composition's {}x{}; send a size with the same proportions, or send scale",
                meta.width, meta.height
            ))
        })?,
    };
    let frames = match field("frames") {
        None => None,
        Some(range) => {
            let bound =
                |name: &str| range.get(name).and_then(Value::as_u64).and_then(|frame| u32::try_from(frame).ok());
            match (bound("first"), bound("last")) {
                (Some(first), Some(last)) if first <= last && last < duration => {
                    Some(FrameRange { start: first, end: last })
                }
                _ => return Err(bad(format!("frames must be a first and last frame within the {duration} frames"))),
            }
        }
    };
    let studio =
        lock(&shared.studio).documents.get(composition).map(|document| (composition.to_owned(), (**document).clone()));
    let mut task = lock(&shared.render);
    if task.running() {
        return Err(Failure::new(409, ERR_BUSY, "a render is already running"));
    }
    let path = project_path(&shared.root, output)?;
    if path.exists() && !overwrite {
        return Err(Failure::new(409, ERR_BUSY, "the output exists; send overwrite: true to replace it"));
    }
    let cancel = Cancel::new();
    let mut job = RenderJob::new(&shared.entry, &path);
    job.composition = Some(composition.to_owned());
    job.codec = codec;
    job.scale = scale;
    job.frames = frames.map(Into::into);
    job.props = props;
    job.motion_blur = shared.motion_blur;
    job.system_fonts = shared.system_fonts;
    job.extensions = shared.extensions.clone();
    job.renderer = shared.renderer;
    job.crf = crf;
    job.encoding.draft = draft;
    job.encoding.preset = preset;
    job.encoding.muted = muted;
    job.studio = studio;
    job.cancel = cancel.clone();
    let serial = task.serial + 1;
    remember_write(shared, &path);
    let status = shared.render.clone();
    let handle = thread::Builder::new()
        .name("supermotion-exact-render".into())
        .stack_size(crate::render::ENGINE_STACK_BYTES)
        .spawn(move || run_render(&job, &status, serial))
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("starting the render: {error}")))?;
    *task = RenderTask {
        serial,
        state: "running",
        codec: codec_name,
        preset: preset.map(nsh_media::Preset::name),
        crf,
        muted,
        scale: Some(scale),
        frame: 0,
        total: frames.map_or(duration, FrameRange::count),
        output: output.to_owned(),
        path: Some(path),
        error: None,
        cancel: Some(cancel),
    };
    let reply = task.json();
    drop(task);
    if let Some(old) = lock(&shared.render_thread).replace(handle) {
        join_within(old, Duration::ZERO);
    }
    Ok(json_body(202, &reply))
}

fn run_render(job: &RenderJob, status: &Arc<Mutex<RenderTask>>, serial: u64) {
    let progress = {
        let status = status.clone();
        move |progress: crate::Progress| {
            let mut task = lock(&status);
            if task.serial == serial {
                task.frame = progress.done();
                task.total = progress.total;
            }
        }
    };
    let result = render::render(job, progress);
    let mut task = lock(status);
    if task.serial != serial {
        return;
    }
    task.cancel = None;
    match result {
        Ok(summary) => {
            task.state = "done";
            task.frame = summary.frames;
            task.total = summary.frames;
            task.path = Some(summary.output);
        }
        Err(Error::Cancelled) => task.state = "cancelled",
        Err(error) => {
            task.state = "failed";
            task.error = Some(error.to_string());
        }
    }
}

fn cancel_render(shared: &Shared) -> Body {
    let task = lock(&shared.render);
    if let (true, Some(cancel)) = (task.running(), &task.cancel) {
        cancel.cancel();
    }
    json_body(202, &task.json())
}

fn cancel_check(shared: &Shared) -> Body {
    let mut task = lock(&shared.check);
    if task.running() {
        task.serial += 1;
        task.state = "cancelled";
    }
    json_body(202, &task.json())
}

type FileAnswer = (File, u64, Vec<(&'static str, String)>);

#[derive(Default)]
struct Inspections {
    clock: u64,
    frames: BTreeMap<FrameOf, (Arc<Vec<Node>>, u64)>,
}

impl Inspections {
    fn get(&mut self, key: &FrameOf) -> Option<Arc<Vec<Node>>> {
        let (nodes, stamp) = self.frames.get_mut(key)?;
        self.clock += 1;
        *stamp = self.clock;
        Some(nodes.clone())
    }

    fn insert(&mut self, key: FrameOf, nodes: Arc<Vec<Node>>) {
        if self.frames.len() >= MAX_INSPECTIONS && !self.frames.contains_key(&key) {
            let oldest = self.frames.iter().min_by_key(|(_, (_, stamp))| *stamp).map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.frames.remove(&oldest);
            }
        }
        self.clock += 1;
        self.frames.insert(key, (nodes, self.clock));
    }

    fn clear(&mut self) {
        self.frames.clear();
    }
}

fn with_text_engine<T>(shared: &Shared, measure: impl FnOnce(&SkiaTextEngine) -> T) -> T {
    let fonts = lock(&shared.fonts).clone().unwrap_or_else(|| Arc::new(FontRegistry::new(shared.system_fonts)));
    measure(&SkiaTextEngine::with_fonts(fonts).warnings(false))
}

#[derive(Default)]
struct CompositionHistory {
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
}

struct HistoryEntry {
    document: EditDocument,
    label: Option<String>,
    coalesce: Option<String>,
}

struct Saved {
    version: u64,
    path: PathBuf,
    relative: String,
}

#[derive(Default)]
struct StudioState {
    documents: BTreeMap<String, Arc<EditDocument>>,
    history: BTreeMap<String, CompositionHistory>,
    version: u64,
    saved: Option<Saved>,
    saved_documents: BTreeMap<String, Value>,
    error: Option<String>,
    pending: Option<(PathBuf, String)>,
}

fn saved_snapshot<'a>(documents: impl IntoIterator<Item = (&'a String, &'a EditDocument)>) -> BTreeMap<String, Value> {
    documents
        .into_iter()
        .filter(|(_, document)| !document.is_empty())
        .map(|(id, document)| (id.clone(), document.to_value()))
        .collect()
}

impl StudioState {
    fn new(entry: &Path) -> Self {
        let mut state = Self::default();
        match studio_edits::sidecar_path(entry) {
            Ok(path) if path.is_file() => match std::fs::read_to_string(&path) {
                Ok(text) => state.pending = Some((path, text)),
                Err(error) => state.error = Some(format!("reading {}: {error}", path.display())),
            },
            Ok(_) => {}
            Err(error) => state.error = Some(error.to_string()),
        }
        state
    }

    fn dirty(&self) -> bool {
        saved_snapshot(self.documents.iter().map(|(id, document)| (id, document.as_ref()))) != self.saved_documents
    }
}

fn selected_composition(shared: &Shared) -> Option<String> {
    selected_in(&lock(&shared.state), shared.composition.as_deref())
}

fn selected_in(state: &State, wanted: Option<&str>) -> Option<String> {
    match wanted {
        Some(id) if state.compositions.iter().any(|meta| meta.id == id) => Some(id.to_owned()),
        _ => state.compositions.first().map(|meta| meta.id.clone()),
    }
}

fn composition_of(shared: &Shared, composition: &str) -> Option<CompositionMeta> {
    lock(&shared.state).compositions.iter().find(|meta| meta.id == composition).cloned()
}

fn load_sidecar(shared: &Shared, compositions: &[CompositionMeta]) {
    let fps: BTreeMap<String, f64> = compositions.iter().map(|meta| (meta.id.clone(), meta.fps)).collect();
    let mut studio = lock(&shared.studio);
    let Some((path, text)) = studio.pending.take() else { return };
    if studio.version != 0 {
        return;
    }
    let saved = || {
        relative_to_root(&shared.root, &path).map(|relative| Saved { version: 0, path: path.clone(), relative }).ok()
    };
    let root = studio_edits::project_root(&shared.entry);
    match EditDocument::read_sidecar(&text, |id| fps.get(id).copied().unwrap_or(30.0))
        .and_then(|documents| check_sidecar_images(&documents, &root))
    {
        Ok(documents) => {
            studio.saved_documents = saved_snapshot(documents.iter());
            studio.documents = documents.into_iter().map(|(id, document)| (id, Arc::new(document))).collect();
            studio.saved = saved();
        }
        Err(error) => studio.error = Some(error),
    }
}

fn check_sidecar_images(
    documents: &BTreeMap<String, EditDocument>,
    root: &Path,
) -> Result<BTreeMap<String, EditDocument>, String> {
    for (id, document) in documents {
        studio_edits::check_images(document, root).map_err(|error| format!("{id}: {error}"))?;
    }
    Ok(documents.clone())
}

fn history_of<'a>(studio: &'a mut StudioState, composition: &str) -> &'a mut CompositionHistory {
    studio.history.entry(composition.to_owned()).or_default()
}

fn edits_json(shared: &Shared, composition: Option<String>) -> Value {
    let known: BTreeSet<String> = lock(&shared.state).compositions.iter().map(|meta| meta.id.clone()).collect();
    let studio = lock(&shared.studio);
    let orphaned: Vec<&String> = studio.documents.keys().filter(|id| !known.contains(*id)).collect();
    let history = composition.as_ref().and_then(|id| studio.history.get(id));
    let stack = |entries: &[HistoryEntry]| -> Vec<Value> {
        entries.iter().map(|entry| json!({ "label": entry.label, "composition": composition })).collect()
    };
    let entries = history.map_or_else(Vec::new, |history| stack(&history.undo));
    let redo_entries = history.map_or_else(Vec::new, |history| stack(&history.redo));
    let measured: BTreeMap<String, Value> = composition
        .as_ref()
        .and_then(|id| studio.documents.get(id))
        .map(|document| {
            let sizes = with_text_engine(shared, |engine| studio_edits::measured(document, engine));
            sizes
                .iter()
                .map(|(id, (width, height))| {
                    (
                        id.clone(),
                        json!({ "width": (width * 100.0).round() / 100.0, "height": (height * 100.0).round() / 100.0 }),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let document = composition
        .as_ref()
        .and_then(|id| studio.documents.get(id))
        .map_or_else(|| json!({ "layers": [] }), |document| document.to_value());
    let studio_error = studio.error.clone().or_else(|| {
        composition
            .as_ref()
            .and_then(|id| studio.documents.get(id))
            .and_then(|document| studio_edits::missing_images(document, &shared.images).into_iter().next())
            .map(|missing| missing.message)
    });
    json!({
        "version": studio.version,
        "composition": composition,
        "document": document,
        "history": {
            "undo": history.map_or(0, |history| history.undo.len()),
            "redo": history.map_or(0, |history| history.redo.len()),
            "label": history.and_then(|history| history.undo.last()).and_then(|entry| entry.label.clone()),
            "redoLabel": history.and_then(|history| history.redo.last()).and_then(|entry| entry.label.clone()),
            "entries": entries,
            "redoEntries": redo_entries,
        },
        "saved": studio.saved.as_ref().map(|saved| json!({
            "version": saved.version,
            "path": saved.path.display().to_string(),
            "relative": saved.relative,
        })),
        "dirty": studio.dirty(),
        "studioError": studio_error,
        "orphaned": orphaned,
        "measured": measured,
    })
}

fn requested_composition(shared: &Shared, request: &Value) -> Result<String, Failure> {
    let bad = |message: String| edit_failure(message);
    let composition = match request.get("composition") {
        None | Some(Value::Null) => selected_composition(shared),
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return Err(bad("composition must be a string".into())),
    }
    .ok_or_else(|| bad("no composition is selected".into()))?;
    if composition_of(shared, &composition).is_none() {
        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")));
    }
    Ok(composition)
}

fn json_request(text: &str, what: &str) -> Result<Value, Failure> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(text)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| edit_failure(format!("{what} is a JSON object")))
}

fn set_document(studio: &mut StudioState, composition: &str, document: EditDocument) {
    if document.is_empty() {
        studio.documents.remove(composition);
    } else {
        studio.documents.insert(composition.to_owned(), Arc::new(document));
    }
}

fn bump_edits(shared: &Shared, mut studio: MutexGuard<'_, StudioState>) {
    studio.version += 1;
    let version = studio.version;
    drop(studio);
    shared.edits_version.store(version, Ordering::SeqCst);
    lock(&shared.cache).retain(|key| key.edits == version);
    let message = version_message(&lock(&shared.state), version).to_string();
    notify(shared, message);
}

fn edit_failure(message: String) -> Failure {
    Failure::new(400, ERR_BAD_REQUEST, message)
}

fn post_edit(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let bad = |message: String| edit_failure(message);
    let request: Value = serde_json::from_str(text).map_err(|error| bad(format!("the edit is not JSON: {error}")))?;
    let fields = request.as_object().ok_or_else(|| bad("an edit is a JSON object".to_owned()))?;
    for key in fields.keys() {
        if !matches!(key.as_str(), "composition" | "document" | "label" | "coalesce") {
            return Err(bad(format!("{key} is not an edit field")));
        }
    }
    let composition = request
        .get("composition")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("an edit names its composition".to_owned()))?
        .to_owned();
    let meta = composition_of(shared, &composition);
    let document = EditDocument::from_value(
        request.get("document").ok_or_else(|| bad("an edit carries a document".to_owned()))?,
        meta.as_ref().map_or(30.0, |meta| meta.fps),
    )
    .map_err(|message| bad(format!("{message} (composition {composition})")))?;
    studio_edits::check_images(&document, &shared.root)
        .map_err(|message| bad(format!("{message} (composition {composition})")))?;
    if meta.is_none() {
        return forget_orphan(shared, &composition, document);
    }
    let label = match request.get("label") {
        None | Some(Value::Null) => None,
        Some(Value::String(label)) if label.chars().count() <= 80 => Some(label.clone()),
        Some(_) => return Err(bad("label must be a string of at most 80 characters".to_owned())),
    };
    let coalesce = match request.get("coalesce") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) if key.chars().count() <= MAX_COALESCE => Some(key.clone()),
        Some(Value::String(_)) => {
            return Err(bad(format!("coalesce must be a string of at most {MAX_COALESCE} characters")));
        }
        Some(_) => return Err(bad("coalesce must be a string".to_owned())),
    };
    let mut studio = lock(&shared.studio);
    let previous = studio.documents.get(&composition).cloned();
    if previous.as_deref() == Some(&document) || previous.is_none() && document.is_empty() {
        drop(studio);
        return Ok(json_body(200, &edits_json(shared, Some(composition))));
    }
    let coalesces = coalesce.is_some()
        && history_of(&mut studio, &composition).undo.last().is_some_and(|entry| entry.coalesce == coalesce);
    if !coalesces {
        let history = history_of(&mut studio, &composition);
        history.undo.push(HistoryEntry {
            document: previous.map_or_else(EditDocument::default, |document| (*document).clone()),
            label,
            coalesce,
        });
        if history.undo.len() > MAX_UNDO {
            history.undo.remove(0);
        }
    }
    history_of(&mut studio, &composition).redo.clear();
    set_document(&mut studio, &composition, document);
    bump_edits(shared, studio);
    Ok(json_body(200, &edits_json(shared, Some(composition))))
}

fn forget_orphan(shared: &Shared, composition: &str, document: EditDocument) -> Result<Body, Failure> {
    if !document.is_empty() {
        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")));
    }
    let mut studio = lock(&shared.studio);
    if studio.documents.remove(composition).is_some() {
        bump_edits(shared, studio);
    } else {
        drop(studio);
    }
    Ok(json_body(200, &edits_json(shared, Some(composition.to_owned()))))
}

fn walk_history(shared: &Shared, back: bool, text: &str) -> Result<Body, Failure> {
    let request = json_request(text, "an undo or redo")?;
    for key in request.as_object().expect("an object").keys() {
        if key != "composition" {
            return Err(edit_failure(format!("{key} is not a field of an undo or redo")));
        }
    }
    let composition = requested_composition(shared, &request)?;
    let mut studio = lock(&shared.studio);
    let entry = { history_of(&mut studio, &composition).undo_or_redo(back).pop() };
    let Some(entry) = entry else {
        drop(studio);
        return Ok(json_body(200, &edits_json(shared, Some(composition))));
    };
    let document = studio.documents.get(&composition).map(|document| (**document).clone());
    history_of(&mut studio, &composition).undo_or_redo(!back).push(HistoryEntry {
        document: document.unwrap_or_default(),
        label: entry.label,
        coalesce: None,
    });
    set_document(&mut studio, &composition, entry.document);
    bump_edits(shared, studio);
    Ok(json_body(200, &edits_json(shared, Some(composition))))
}

impl CompositionHistory {
    fn undo_or_redo(&mut self, back: bool) -> &mut Vec<HistoryEntry> {
        if back { &mut self.undo } else { &mut self.redo }
    }
}

fn save_edits(shared: &Shared) -> Result<Body, Failure> {
    let (documents, version) = {
        let studio = lock(&shared.studio);
        (studio.documents.iter().map(|(id, document)| (id.clone(), (**document).clone())).collect(), studio.version)
    };
    let path = studio_edits::sidecar_path(&shared.entry).map_err(Failure::from)?;
    let relative = relative_to_root(&shared.root, &path)?;
    let path = project_path(&shared.root, &relative)?;
    if path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("nsh.json")) {
        return Err(Failure::new(403, ERR_OUTSIDE_PROJECT, "nsh.json is the app's manifest, not a studio document"));
    }
    remember_write(shared, &path);
    let mut json = serde_json::to_string_pretty(&EditDocument::sidecar_value(&documents))
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("writing the studio document: {error}")))?;
    json.push('\n');
    std::fs::write(&path, json)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("writing {}: {error}", path.display())))?;
    let mut studio = lock(&shared.studio);
    studio.saved = Some(Saved { version, path: path.clone(), relative: relative.clone() });
    studio.saved_documents = saved_snapshot(documents.iter());
    Ok(json_body(200, &json!({ "path": path.display().to_string(), "relative": relative, "version": version })))
}

fn export_tsx(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let bad = |message: String| edit_failure(message);
    let request: Value = serde_json::from_str(text).map_err(|error| bad(format!("the export is not JSON: {error}")))?;
    if !request.is_object() {
        return Err(bad("the export request is a JSON object".to_owned()));
    }
    for key in request.as_object().expect("an object").keys() {
        if !matches!(key.as_str(), "composition" | "document") {
            return Err(bad(format!("{key} is not an export field")));
        }
    }
    let composition = requested_composition(shared, &request)?;
    let meta = composition_of(shared, &composition).expect("a known composition");
    let document = match request.get("document") {
        None | Some(Value::Null) => lock(&shared.studio)
            .documents
            .get(&composition)
            .map_or_else(EditDocument::default, |document| (**document).clone()),
        Some(value) => EditDocument::from_value(value, meta.fps).map_err(edit_failure)?,
    };
    let tsx = with_text_engine(shared, |engine| studio_edits::to_tsx(&document, meta.width, meta.height, engine));
    Ok(json_body(200, &json!({ "tsx": tsx })))
}

#[derive(Default)]
struct CheckTask {
    serial: u64,
    state: &'static str,
    composition: Option<String>,
    frames: u32,
    checked: Option<FrameRange>,
    error: Option<String>,
    findings: Vec<Value>,
}

impl CheckTask {
    fn running(&self) -> bool {
        self.state == "running"
    }

    fn json(&self) -> Value {
        json!({
            "state": if self.state.is_empty() { "idle" } else { self.state },
            "composition": self.composition,
            "frames": self.frames,
            "checked": self.checked.map(|range| json!({ "start": range.start, "end": range.end })),
            "error": self.error,
            "findings": self.findings,
        })
    }
}

fn start_check(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let bad = |message: String| edit_failure(message);
    let request: Value =
        serde_json::from_str(text).map_err(|error| bad(format!("the check request is not JSON: {error}")))?;
    let fields = request.as_object().ok_or_else(|| bad("the check request is a JSON object".to_owned()))?;
    for key in fields.keys() {
        if !matches!(key.as_str(), "composition" | "every" | "safeArea" | "captionZone") {
            return Err(bad(format!("{key} is not a check field")));
        }
    }
    let composition = match request.get("composition") {
        None | Some(Value::Null) => selected_composition(shared),
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return Err(bad("composition must be a string".to_owned())),
    }
    .ok_or_else(|| bad("no composition is selected".to_owned()))?;
    composition_of(shared, &composition)
        .ok_or_else(|| Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")))?;
    let every = match request.get("every") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => {
            Some(text.parse::<crate::review::Every>().map_err(|message| bad(format!("every: {message}")))?)
        }
        Some(_) => return Err(bad("every must be a frame count such as \"1\" or a time such as \"0.5s\"".to_owned())),
    };
    let safe_area = match request.get("safeArea") {
        None | Some(Value::Null) => false,
        Some(value) => value.as_bool().ok_or_else(|| bad("safeArea must be true or false".to_owned()))?,
    };
    let caption_zone = match request.get("captionZone") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let percent = value.as_f64().filter(|percent| percent.is_finite() && *percent > 0.0 && *percent < 100.0);
            Some(
                percent.ok_or_else(|| bad("captionZone is a percent above 0 and under 100".to_owned()))? as f32 / 100.0,
            )
        }
    };
    let mut task = lock(&shared.check);
    if task.running() {
        return Err(Failure::new(409, ERR_BUSY, "a check is already running"));
    }
    let serial = task.serial + 1;
    let mut source = crate::review::Source::new(shared.entry.clone());
    source.composition = Some(composition.clone());
    source.props = lock(&shared.state).props.clone();
    source.extensions = shared.extensions.clone();
    source.system_fonts = shared.system_fonts;
    source.renderer = shared.renderer;
    source.studio =
        lock(&shared.studio).documents.get(&composition).map(|document| (composition.clone(), (**document).clone()));
    let options = crate::review::CheckOptions { every, safe_area, caption_zone, ..Default::default() };
    *task = CheckTask { serial, state: "running", composition: Some(composition), ..Default::default() };
    let status = shared.check.clone();
    let handle = match thread::Builder::new()
        .name("supermotion-exact-check".into())
        .stack_size(crate::render::ENGINE_STACK_BYTES)
        .spawn(move || run_check(source, options, status, serial))
    {
        Ok(handle) => handle,
        Err(error) => {
            *task = CheckTask::default();
            return Err(Failure::new(500, ERR_UNAVAILABLE, format!("starting the check: {error}")));
        }
    };
    let reply = task.json();
    drop(task);
    if let Some(old) = lock(&shared.check_thread).replace(handle) {
        join_within(old, Duration::ZERO);
    }
    Ok(json_body(202, &reply))
}

fn run_check(
    source: crate::review::Source,
    options: crate::review::CheckOptions,
    status: Arc<Mutex<CheckTask>>,
    serial: u64,
) {
    let report = crate::review::check_with(&source, &options);
    let mut task = lock(&status);
    if task.serial != serial {
        return;
    }
    match report {
        Ok(report) => {
            let mut findings: Vec<Value> = report
                .findings
                .iter()
                .map(|finding| {
                    json!({
                        "code": finding.code,
                        "severity": finding.severity.as_str(),
                        "frame": finding.frames.map(|range| range.start),
                        "frames": finding.frames.map(|range| json!({ "start": range.start, "end": range.end })),
                        "node": finding.node,
                        "message": finding.message,
                        "region": finding.region.map(|area| json!({ "x": area.x, "y": area.y, "width": area.width, "height": area.height })),
                        "fix": finding.fix,
                    })
                })
                .collect();
            findings.sort_by_key(|finding| finding["frame"].as_u64().unwrap_or(0));
            task.state = "done";
            task.frames = report.frames;
            task.checked = Some(report.checked);
            task.findings = findings;
        }
        Err(error) => {
            task.state = "failed";
            task.error = Some(error.to_string());
        }
    }
}

fn serve_render_file(stream: &mut TcpStream, keep: bool, target: &str, shared: &Shared) -> io::Result<bool> {
    let query = target.split_once('?').map_or("", |(_, query)| query);
    match render_file(shared, query_value(query, "id")) {
        Ok((mut file, len, headers)) => {
            let headers: Vec<(&str, &str)> = headers.iter().map(|(name, value)| (*name, value.as_str())).collect();
            send_head(stream, keep, 200, &headers, len)?;
            io::copy(&mut Read::take(&mut file, len), stream)?;
            stream.flush()?;
        }
        Err(failure) => send_failure(stream, keep, &failure)?,
    }
    Ok(keep)
}

fn render_file(shared: &Shared, id: Option<&str>) -> Result<FileAnswer, Failure> {
    let (path, serial) = {
        let task = lock(&shared.render);
        (task.path.clone().filter(|_| task.state == "done"), task.serial)
    };
    if let Some(id) = id {
        let id =
            id.parse::<u64>().map_err(|_| Failure::new(400, ERR_BAD_REQUEST, format!("{id} is not a render id")))?;
        if id != serial {
            return Err(Failure::new(410, ERR_STALE, format!("render {id} is not the latest render")));
        }
    }
    let path = path.ok_or_else(|| Failure::new(404, ERR_NOT_FOUND, "no render has finished"))?;
    let file = File::open(&path)
        .map_err(|error| Failure::new(404, ERR_NOT_FOUND, format!("reading {}: {error}", path.display())))?;
    let len = file.metadata().map_err(|error| Failure::new(500, ERR_UNAVAILABLE, error.to_string()))?.len();
    let extension = path.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase);
    let content_type = match extension.as_deref() {
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mkv") => "video/x-matroska",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    };
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("render").replace(['"', '\\'], "_");
    let headers = vec![
        ("Content-Type", content_type.into()),
        ("Content-Disposition", format!("attachment; filename=\"{name}\"")),
        ("Cache-Control", "no-store".into()),
    ];
    Ok((file, len, headers))
}

fn relative_to_root(root: &Path, file: &Path) -> Result<String, Failure> {
    let outside = || {
        Failure::new(403, ERR_OUTSIDE_PROJECT, format!("{} is outside the project {}", file.display(), root.display()))
    };
    let absolute = if file.is_absolute() {
        file.to_path_buf()
    } else {
        std::env::current_dir().map_err(|_| outside())?.join(file)
    };
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        rest.push(existing.file_name().ok_or_else(outside)?);
        existing = existing.parent().ok_or_else(outside)?;
    }
    let mut real = existing.canonicalize().map_err(|_| outside())?;
    real.extend(rest.into_iter().rev());
    let relative = real.strip_prefix(root).map_err(|_| outside())?;
    relative.to_str().map(|text| text.replace('\\', "/")).ok_or_else(outside)
}

fn props_source_name(root: &Path, file: &Path) -> String {
    relative_to_root(root, file).unwrap_or_else(|_| file.display().to_string().replace('\\', "/"))
}

fn save_props(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let request: Value = serde_json::from_str(text)
        .map_err(|error| Failure::new(400, ERR_BAD_REQUEST, format!("the save is not JSON: {error}")))?;
    let composition = request
        .get("composition")
        .and_then(Value::as_str)
        .ok_or_else(|| Failure::new(400, ERR_BAD_REQUEST, "a save names its composition"))?;
    let props = request
        .get("props")
        .filter(|props| props.is_object())
        .ok_or_else(|| Failure::new(400, ERR_BAD_REQUEST, "the saved props must be a JSON object"))?;
    if !lock(&shared.state).compositions.iter().any(|meta| meta.id == composition) {
        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")));
    }
    let requested = match &shared.props_file {
        Some(file) => relative_to_root(&shared.root, file)?,
        None => format!("{composition}.props.json"),
    };
    let path = project_path(&shared.root, &requested)?;
    if path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("nsh.json")) {
        return Err(Failure::new(403, ERR_OUTSIDE_PROJECT, "nsh.json is the app's manifest, not a props file"));
    }
    remember_write(shared, &path);
    let mut json = serde_json::to_string_pretty(props)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("writing the props: {error}")))?;
    json.push('\n');
    std::fs::write(&path, json)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("writing {}: {error}", path.display())))?;
    Ok(json_body(200, &json!({ "path": path.display().to_string(), "relative": requested })))
}

fn project_path(root: &Path, requested: &str) -> Result<PathBuf, Failure> {
    let outside = || {
        Failure::new(
            403,
            ERR_OUTSIDE_PROJECT,
            format!("{requested:?} is not a file path inside the project {}", root.display()),
        )
    };
    if requested.is_empty() || requested.ends_with(['/', '\\']) || requested.contains('\0') {
        return Err(outside());
    }
    let mut joined = root.to_path_buf();
    for component in Path::new(requested).components() {
        match component {
            Component::Normal(part) if part.eq_ignore_ascii_case(".git") => return Err(outside()),
            Component::Normal(part) => joined.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(outside()),
        }
    }
    let parent = joined.parent().filter(|_| joined != root).ok_or_else(outside)?.to_path_buf();
    let within = |path: &Path| path.canonicalize().is_ok_and(|real| real.starts_with(root));
    let mut existing = parent.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or_else(outside)?;
    }
    if !within(existing) {
        return Err(outside());
    }
    std::fs::create_dir_all(&parent)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("creating {}: {error}", parent.display())))?;
    if !within(&parent) || (joined.symlink_metadata().is_ok() && !within(&joined)) {
        return Err(outside());
    }
    Ok(joined)
}

fn post_body(shared: &Shared, path: &str, text: &str) -> Result<Body, Failure> {
    match path {
        "/api/props" => set_props(shared, text),
        "/api/props/save" => save_props(shared, text),
        "/api/selection" => set_selection(shared, text),
        "/api/render" => start_render(shared, text),
        "/api/render/cancel" => Ok(cancel_render(shared)),
        "/api/edits" => post_edit(shared, text),
        "/api/edits/undo" => walk_history(shared, true, text),
        "/api/edits/redo" => walk_history(shared, false, text),
        "/api/edits/save" => save_edits(shared),
        "/api/edits/export-tsx" => export_tsx(shared, text),
        "/api/check" => start_check(shared, text),
        "/api/check/cancel" => Ok(cancel_check(shared)),
        _ => Err(Failure::new(404, ERR_NOT_FOUND, format!("no route for {path}"))),
    }
}

fn set_selection(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let selection: Value = serde_json::from_str(text)
        .map_err(|error| Failure::new(400, ERR_BAD_REQUEST, format!("the selection is not JSON: {error}")))?;
    let named = selection.get("composition").is_some_and(Value::is_string);
    let framed = selection.get("frame").is_some_and(Value::is_u64);
    if !selection.is_null() && !(selection.is_object() && named && framed) {
        return Err(Failure::new(
            400,
            ERR_BAD_REQUEST,
            "a selection is null or an object with a composition id and a frame number",
        ));
    }
    *lock(&shared.selection) = selection.clone();
    Ok(json_body(200, &json!({ "selection": selection })))
}

fn set_props(shared: &Shared, text: &str) -> Result<Body, Failure> {
    let props = props_from_text(text)?;
    *lock(&shared.props) = Some(props.clone());
    shared.props_changed.store(true, Ordering::SeqCst);
    Ok(json_body(202, &json!({ "props": props })))
}

fn props_from_text(text: &str) -> Result<Value, Failure> {
    if text.len() > MAX_PROPS {
        return Err(Failure::new(400, ERR_BAD_REQUEST, format!("props are larger than {MAX_PROPS} bytes")));
    }
    let props: Value = serde_json::from_str(text)
        .map_err(|error| Failure::new(400, ERR_BAD_REQUEST, format!("props are not JSON: {error}")))?;
    if !props.is_object() {
        return Err(Failure::new(400, ERR_BAD_REQUEST, "props must be a JSON object"));
    }
    Ok(props)
}

fn json_body(status: u16, value: &Value) -> Body {
    Body {
        status,
        headers: vec![("Content-Type", "application/json".into()), ("Cache-Control", "no-store".into())],
        data: Arc::new(value.to_string().into_bytes()),
    }
}

fn timeline_body(shared: &Shared, version: u64, composition: &str) -> Result<Body, Failure> {
    let key = (version, composition.to_owned());
    let cached = lock(&shared.timelines).get(&key).cloned();
    if let Some(cached) = cached {
        return Ok(json_body(200, &cached));
    }
    let build = current_bundle(shared, version, composition)?;
    let timeline =
        collect_timeline(&build.bundle, build.props.as_ref(), composition, shared.system_fonts, &build.cancel)?;
    let value = Arc::new(timeline_json(&timeline, composition));
    if is_current(shared, version) {
        lock(&shared.timelines).insert(key, value.clone());
    }
    Ok(json_body(200, &value))
}

struct Inspector {
    version: u64,
    composition: String,
    stepper: Stepper,
    next: u32,
    decoder_id: u64,
    decoders: DecoderKill,
    group: DecoderGroup,
}

impl Drop for Inspector {
    fn drop(&mut self) {
        self.decoders.kill_all();
        self.group.remove(self.decoder_id);
    }
}

struct InspectJob {
    version: u64,
    composition: String,
    frame: u32,
    bundle: Arc<Bundle>,
    props: Option<Value>,
    cancel: Cancel,
    reply: SyncSender<Result<Vec<Node>, Failure>>,
}

fn inspect_body(
    shared: &Shared,
    version: u64,
    composition: &str,
    frame: u32,
    point: Option<(f32, f32)>,
) -> Result<Body, Failure> {
    let (width, height, duration) = {
        let state = lock(&shared.state);
        let meta = state.compositions.iter().find(|meta| meta.id == composition);
        meta.map_or((0, 0, 0), |meta| (meta.width, meta.height, meta.duration_in_frames))
    };
    let build = current_bundle(shared, version, composition)?;
    if frame >= duration {
        return Err(Failure::new(
            404,
            ERR_FRAME_RANGE,
            format!("frame {frame} is outside the {duration} frames of {composition}"),
        ));
    }
    let key = (version, composition.to_owned(), frame);
    let cached = lock(&shared.inspections).get(&key);
    let nodes = match cached {
        Some(nodes) => nodes,
        None => {
            let nodes = Arc::new(inspect_frame(shared, version, composition, frame, build)?);
            if is_current(shared, version) {
                lock(&shared.inspections).insert(key, nodes.clone());
            }
            nodes
        }
    };
    let hit = point.and_then(|(x, y)| inspect::hit(&nodes, x, y));
    Ok(json_body(
        200,
        &json!({
            "version": version,
            "composition": composition,
            "frame": frame,
            "width": width,
            "height": height,
            "nodes": inspect::nodes_json(&nodes),
            "hit": hit,
        }),
    ))
}

fn inspect_frame(
    shared: &Shared,
    version: u64,
    composition: &str,
    frame: u32,
    build: CurrentBuild,
) -> Result<Vec<Node>, Failure> {
    let (reply, answer) = mpsc::sync_channel(1);
    let job = InspectJob {
        version,
        composition: composition.to_owned(),
        frame,
        bundle: build.bundle,
        props: build.props,
        cancel: build.cancel,
        reply,
    };
    let mut queue = lock(&shared.inspect_queue);
    let job = match queue.as_ref() {
        Some(sender) => match sender.send(job) {
            Ok(()) => None,
            Err(mpsc::SendError(job)) => Some(job),
        },
        None => Some(job),
    };
    if let Some(job) = job {
        let (sender, jobs) = mpsc::channel();
        let (stop, group, system_fonts) = (shared.stop.clone(), shared.inspect_decoders.clone(), shared.system_fonts);
        let handle = thread::Builder::new()
            .name("supermotion-exact-inspect".into())
            .stack_size(crate::render::ENGINE_STACK_BYTES)
            .spawn(move || run_inspector(&jobs, &stop, &group, system_fonts))
            .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("starting the inspector: {error}")))?;
        sender.send(job).map_err(|_| stage_stopped())?;
        *queue = Some(sender);
        if let Some(old) = lock(&shared.inspect_thread).replace(handle) {
            join_within(old, Duration::ZERO);
        }
    }
    drop(queue);
    answer.recv().map_err(|_| stage_stopped())?
}

fn run_inspector(jobs: &Receiver<InspectJob>, stop: &Cancel, group: &DecoderGroup, system_fonts: bool) {
    let mut inspector: Option<Inspector> = None;
    while !stop.is_cancelled() {
        let job = match jobs.recv_timeout(POLL) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let result = inspect_job(&mut inspector, &job, stop, group, system_fonts);
        if result.is_err() {
            inspector = None;
        }
        let _ = job.reply.send(result.map_err(Failure::from));
    }
}

fn inspect_job(
    slot: &mut Option<Inspector>,
    job: &InspectJob,
    stop: &Cancel,
    group: &DecoderGroup,
    system_fonts: bool,
) -> Result<Vec<Node>, Error> {
    let reusable = slot.as_ref().is_some_and(|inspector| {
        inspector.version == job.version && inspector.composition == job.composition && inspector.next <= job.frame
    });
    if !reusable {
        *slot = None;
        let (decoder_id, decoders) = group.register();
        let (stop, cancel) = (stop.clone(), job.cancel.clone());
        let stepper = Stepper::start(
            &job.bundle,
            StepSetup {
                scale: 1.0,
                props: job.props.as_ref(),
                composition: Some(&job.composition),
                motion_blur: None,
                system_fonts,
                decoders: decoders.clone(),
                gpu: None,
                gpu_views: false,
                warnings: false,
                delay_timeout: crate::DriverOptions::default().delay_timeout,
                images: nsh_render::ImageStore::default(),
            },
            move || stop.is_cancelled() || cancel.is_cancelled(),
        );
        let stepper = match stepper {
            Ok(stepper) => stepper,
            Err(error) => {
                group.remove(decoder_id);
                return Err(error);
            }
        };
        *slot = Some(Inspector {
            version: job.version,
            composition: job.composition.clone(),
            stepper,
            next: 0,
            decoder_id,
            decoders,
            group: group.clone(),
        });
    }
    let inspector = slot.as_mut().ok_or(Error::Cancelled)?;
    while inspector.next < job.frame {
        inspector.stepper.step(inspector.next, false)?;
        inspector.next += 1;
    }
    let stepped = inspector.stepper.step(job.frame, true)?;
    inspector.next = job.frame + 1;
    let stepped = stepped.ok_or_else(|| Error::engine("the stepper built no lists for the inspected frame"))?;
    Ok(stepped.parts.first().map(|(list, _)| inspect::layers(list)).unwrap_or_default())
}

fn waveform_body(shared: &Shared, version: u64, composition: &str, buckets: usize) -> Result<Body, Failure> {
    let key = (version, composition.to_owned(), buckets);
    let cached = lock(&shared.waveforms).get(&key).cloned();
    if let Some(cached) = cached {
        return Ok(json_body(200, &cached));
    }
    let build = current_bundle(shared, version, composition)?;
    let path = audio_file(shared, version, composition, AudioFormat::Wav, &build)?
        .ok_or_else(|| Failure::new(404, ERR_NO_AUDIO, format!("composition {composition} has no audio")))?;
    let bytes = std::fs::read(&path)
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("reading the audio: {error}")))?;
    let waveform = crate::waveform::wav_waveform(&bytes, buckets)
        .map_err(|message| Failure::new(500, ERR_UNAVAILABLE, format!("reading the audio: {message}")))?;
    let rounded = |values: &[f32]| -> Vec<f64> {
        values.iter().map(|value| (f64::from(*value) * 10_000.0).round() / 10_000.0).collect()
    };
    let value = Arc::new(json!({
        "buckets": rounded(&waveform.peaks),
        "rms": rounded(&waveform.rms),
        "durationSeconds": waveform.duration_s,
    }));
    if is_current(shared, version) {
        lock(&shared.waveforms).insert(key, value.clone());
    }
    Ok(json_body(200, &value))
}

struct Timeline {
    fps: f64,
    duration: u32,
    studio: StudioInfo,
    audio: Vec<AudioClip>,
}

fn collect_timeline(
    bundle: &Bundle,
    props: Option<&Value>,
    composition: &str,
    system_fonts: bool,
    cancel: &Cancel,
) -> Result<Timeline, Failure> {
    let check = cancel.clone();
    let mut stepper = Stepper::start(
        bundle,
        StepSetup {
            scale: 1.0,
            props,
            composition: Some(composition),
            motion_blur: None,
            system_fonts,
            decoders: DecoderKill::default(),
            gpu: None,
            gpu_views: false,
            warnings: false,
            delay_timeout: crate::DriverOptions::default().delay_timeout,
            images: nsh_render::ImageStore::default(),
        },
        move || check.is_cancelled(),
    )?;
    let meta = stepper.meta().clone();
    for frame in 0..meta.duration_in_frames {
        if cancel.is_cancelled() {
            return Err(Failure::from(Error::Cancelled));
        }
        stepper.step(frame, false)?;
    }
    Ok(Timeline {
        fps: meta.fps,
        duration: meta.duration_in_frames,
        studio: stepper.studio(),
        audio: stepper.audio_clips(),
    })
}

fn timeline_json(timeline: &Timeline, composition: &str) -> Value {
    let tracks = timeline.studio.tracks.iter().map(|track| {
        json!({
            "kind": track.kind,
            "name": track.name,
            "from": track.from,
            "end": track.end,
            "depth": track.depth,
            "sound": track.sound,
        })
    });
    let sounds = timeline.audio.iter().filter(|clip| !clip.from_video).map(|clip| {
        json!({
            "kind": "audio",
            "name": clip.src.rsplit('/').next().unwrap_or(&clip.src),
            "from": clip.start_s * timeline.fps,
            "end": clip.end_s.map(|end| end * timeline.fps),
            "depth": 0,
            "sound": true,
        })
    });
    json!({
        "fps": timeline.fps,
        "durationInFrames": timeline.duration,
        "defaults": timeline.studio.defaults.get(composition).cloned().unwrap_or_else(|| json!({})),
        "tracks": tracks.chain(sounds).collect::<Vec<Value>>(),
    })
}

fn parse_range(header: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(spec) = header.and_then(|header| header.trim().strip_prefix("bytes=")) else { return Ok(None) };
    if spec.contains(',') {
        return Ok(None);
    }
    let Some((first, last)) = spec.split_once('-') else { return Ok(None) };
    if len == 0 {
        return Err(());
    }
    let last_byte = len - 1;
    match (first.is_empty(), last.is_empty()) {
        (true, true) => Ok(None),
        (true, false) => {
            let Ok(suffix) = last.parse::<u64>() else { return Ok(None) };
            if suffix == 0 {
                return Err(());
            }
            Ok(Some((len.saturating_sub(suffix), last_byte)))
        }
        (false, true) => {
            let Ok(start) = first.parse::<u64>() else { return Ok(None) };
            if start > last_byte {
                return Err(());
            }
            Ok(Some((start, last_byte)))
        }
        (false, false) => {
            let (Ok(start), Ok(end)) = (first.parse::<u64>(), last.parse::<u64>()) else { return Ok(None) };
            if start > end || start > last_byte {
                return Err(());
            }
            Ok(Some((start, end.min(last_byte))))
        }
    }
}

struct CurrentBuild {
    bundle: Arc<Bundle>,
    props: Option<Value>,
    cancel: Cancel,
}

fn current_bundle(shared: &Shared, version: u64, composition: &str) -> Result<CurrentBuild, Failure> {
    let state = lock(&shared.state);
    if version != state.version {
        return Err(stale(version));
    }
    if !state.compositions.iter().any(|meta| meta.id == composition) {
        return Err(Failure::new(404, ERR_NOT_FOUND, format!("no composition {composition}")));
    }
    let bundle =
        state.bundle.clone().ok_or_else(|| Failure::new(503, ERR_UNAVAILABLE, "no build has succeeded yet"))?;
    Ok(CurrentBuild { bundle, props: state.props.clone(), cancel: state.cancel.clone() })
}

fn audio_file(
    shared: &Shared,
    version: u64,
    composition: &str,
    format: AudioFormat,
    build: &CurrentBuild,
) -> Result<Option<PathBuf>, Failure> {
    let key = (version, composition.to_owned(), format);
    let mut audio = lock(&shared.audio);
    loop {
        if !is_current(shared, version) {
            return Err(stale(version));
        }
        match audio.get(&key) {
            Some(AudioSlot::Done(file)) => return Ok(file.clone()),
            Some(AudioSlot::Pending) => {
                if shared.stop.is_cancelled() {
                    return Err(stage_stopped());
                }
                let (waited, _) = shared.audio_ready.wait_timeout(audio, POLL).unwrap_or_else(PoisonError::into_inner);
                audio = waited;
            }
            None => break,
        }
    }
    audio.insert(key.clone(), AudioSlot::Pending);
    let serial = shared.audio_serial.fetch_add(1, Ordering::SeqCst);
    let path = shared.audio_path.join(format!("audio-{version}-{serial}.{}", format.extension()));
    drop(audio);

    let mut pending = PendingAudio { slots: &shared.audio, ready: &shared.audio_ready, key: key.clone(), done: false };
    let made = render::audio_track(
        &build.bundle,
        build.props.as_ref(),
        Some(composition),
        shared.system_fonts,
        &build.cancel,
        &path,
    );
    let mut audio = lock(&shared.audio);
    let current = is_current(shared, version);
    let result = match made {
        Ok(made) if current => {
            let file = made.then(|| path.clone());
            audio.insert(key, AudioSlot::Done(file.clone()));
            Ok(file)
        }
        Ok(_) => {
            audio.remove(&key);
            Err(stale(version))
        }
        Err(error) => {
            audio.remove(&key);
            Err(if current { Failure::from(error) } else { stale(version) })
        }
    };
    pending.done = true;
    drop(audio);
    if result.is_err() || matches!(result, Ok(None)) {
        let _ = std::fs::remove_file(&path);
    }
    shared.audio_ready.notify_all();
    result
}

struct PendingAudio<'a> {
    slots: &'a Mutex<BTreeMap<AudioKey, AudioSlot>>,
    ready: &'a Condvar,
    key: AudioKey,
    done: bool,
}

impl Drop for PendingAudio<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        {
            let mut slots = lock(self.slots);
            if matches!(slots.get(&self.key), Some(AudioSlot::Pending)) {
                slots.remove(&self.key);
            }
        }
        self.ready.notify_all();
    }
}

struct FrameRequest {
    version: u64,
    composition: String,
    frame: u32,
    scale: f32,
    format: Format,
    hidden: Vec<String>,
}

fn frame_bytes(shared: &Shared, request: &FrameRequest) -> Result<Option<Arc<Vec<u8>>>, Failure> {
    match frame_reply(shared, request)? {
        Reply::Frame(bytes) => Ok(Some(bytes)),
        Reply::Refused(error) => Err(error.into()),
        Reply::Superseded => Ok(None),
    }
}

fn frame_reply(shared: &Shared, request: &FrameRequest) -> Result<Reply, Failure> {
    let source = frame_source(shared, request)?;
    let hidden = frame_hidden(shared, &request.composition, &request.hidden);
    let edits = {
        let studio = lock(&shared.studio);
        Edits { version: studio.version, document: studio.documents.get(&request.composition).cloned() }
    };
    let wanted = Wanted {
        frame: request.frame,
        scale: request.scale,
        format: request.format,
        hidden: Arc::from(hidden.join(",").as_str()),
        edits,
    };
    let key = wanted.key(request.version, &request.composition);
    if let Some(bytes) = lock(&shared.cache).get(&key) {
        return Ok(Reply::Frame(bytes));
    }
    let mut attempt = 0;
    loop {
        let (sender, answer) = mpsc::sync_channel(1);
        let reply = Answer::new(move |reply| {
            let _ = sender.send(reply);
        });
        let (queue, id) = stage_for(
            shared,
            request.version,
            &request.composition,
            source.bundle.clone(),
            source.props.clone(),
            (source.duration, source.size.0, source.size.1),
        )?;
        match queue.send(Request { wanted: wanted.clone(), cancel: Cancel::new(), reply }) {
            Ok(()) => return Ok(answer.recv().unwrap_or_else(|_| Reply::Refused(StageError::gone()))),
            Err(_) if attempt == 0 => {
                remove_stage(shared, &request.composition, id);
                attempt += 1;
            }
            Err(_) => return Ok(Reply::Refused(StageError::gone())),
        }
    }
}

struct FrameSource {
    bundle: Arc<Bundle>,
    props: Option<Value>,
    duration: u32,
    size: (u32, u32),
}

fn frame_hidden(shared: &Shared, composition: &str, hidden: &[String]) -> Vec<String> {
    let document = lock(&shared.studio).documents.get(composition).cloned();
    let mut ids = hidden.to_vec();
    if let Some(document) = document {
        ids.extend(studio_edits::missing_images(&document, &shared.images).into_iter().map(|missing| missing.id));
    }
    ids.sort();
    ids.dedup();
    ids
}

fn frame_source(shared: &Shared, request: &FrameRequest) -> Result<FrameSource, Failure> {
    let state = lock(&shared.state);
    if request.version != state.version {
        return Err(stale(request.version));
    }
    let meta = state
        .compositions
        .iter()
        .find(|meta| meta.id == request.composition)
        .ok_or_else(|| Failure::new(404, ERR_NOT_FOUND, format!("no composition {}", request.composition)))?;
    if request.frame >= meta.duration_in_frames {
        return Err(Failure::new(
            404,
            ERR_FRAME_RANGE,
            format!("frame {} is outside the {} frames of {}", request.frame, meta.duration_in_frames, meta.id),
        ));
    }
    let bundle =
        state.bundle.clone().ok_or_else(|| Failure::new(503, ERR_UNAVAILABLE, "no build has succeeded yet"))?;
    Ok(FrameSource {
        bundle,
        props: state.props.clone(),
        duration: meta.duration_in_frames,
        size: (meta.width, meta.height),
    })
}

fn remove_stage(shared: &Shared, composition: &str, id: u64) {
    let mut stages = lock(&shared.stages);
    if stages.get(composition).is_some_and(|stage| stage.id == id) {
        stages.remove(composition);
    }
}

fn stage_for(
    shared: &Shared,
    version: u64,
    composition: &str,
    bundle: Arc<Bundle>,
    props: Option<Value>,
    size: (u32, u32, u32),
) -> Result<(Sender<Request>, u64), Failure> {
    let mut stages = lock(&shared.stages);
    if let Some(stage) = stages.get(composition) {
        return Ok((stage.requests.clone(), stage.id));
    }
    if lock(&shared.state).version != version {
        return Err(Failure::new(410, ERR_STALE, format!("version {version} is no longer current")));
    }
    let (requests, queue) = mpsc::channel();
    let retired = Cancel::new();
    let decoders = DecoderGroup::default();
    let id = shared.stage_serial.fetch_add(1, Ordering::SeqCst);
    let job = StageJob {
        bundle,
        composition: composition.to_owned(),
        props,
        version,
        duration: size.0,
        size: (size.1 as f32, size.2 as f32),
        stop: shared.stop.clone(),
        retired: retired.clone(),
        cache: shared.cache.clone(),
        requests: queue,
        gpu: shared.gpu.clone(),
        renderer: shared.renderer,
        decoders: decoders.clone(),
        system_fonts: shared.system_fonts,
        motion_blur: shared.motion_blur,
        root: shared.root.clone(),
        fonts: shared.fonts.clone(),
    };
    let handle = thread::Builder::new()
        .name(format!("supermotion-exact-stage-{composition}"))
        .stack_size(crate::render::ENGINE_STACK_BYTES)
        .spawn(move || run_stage(job))
        .map_err(|error| Failure::new(500, ERR_UNAVAILABLE, format!("starting a stage: {error}")))?;
    lock(&shared.stage_threads).push(StageThread { handle, decoders: decoders.clone() });
    stages.insert(composition.to_owned(), Stage { id, requests: requests.clone(), retired, decoders });
    Ok((requests, id))
}

#[derive(Clone, Debug)]
struct Failure {
    status: u16,
    code: &'static str,
    message: String,
    content_range: Option<String>,
    retry_after: bool,
    frame: Option<Box<Value>>,
}

impl Failure {
    fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), content_range: None, retry_after: false, frame: None }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let status = if matches!(error, Error::Cancelled) { 503 } else { 500 };
        Self {
            status,
            code: error.code(),
            message: error.to_string(),
            content_range: None,
            retry_after: false,
            frame: None,
        }
    }
}

impl From<StageError> for Failure {
    fn from(error: StageError) -> Self {
        match error {
            StageError::Stopped(message) => Self::new(503, ERR_UNAVAILABLE, message),
            StageError::Failed { code, message, cancelled } => {
                Self::new(if cancelled { 503 } else { 500 }, code, message)
            }
        }
    }
}

fn failure_body(failure: &Failure) -> String {
    json!({
        "error": { "code": failure.code, "message": failure.message, "frame": failure.frame.as_deref().unwrap_or(&Value::Null) }
    })
    .to_string()
}

fn send_failure(stream: &mut impl Write, keep: bool, failure: &Failure) -> io::Result<()> {
    let mut headers = vec![("Content-Type", "application/json"), ("Cache-Control", "no-store")];
    if let Some(range) = &failure.content_range {
        headers.push(("Content-Range", range.as_str()));
    }
    if failure.retry_after {
        headers.push(("Retry-After", "1"));
    }
    send(stream, keep, failure.status, &headers, failure_body(failure).as_bytes())
}

fn send(stream: &mut impl Write, keep: bool, status: u16, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    send_head(stream, keep, status, headers, body.len() as u64)?;
    stream.write_all(body)?;
    stream.flush()
}

fn send_head(stream: &mut impl Write, keep: bool, status: u16, headers: &[(&str, &str)], len: u64) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(SECURITY_HEADERS);
    head.push_str(&format!(
        "Content-Length: {len}\r\nX-Content-Type-Options: nosniff\r\nConnection: {}\r\n\r\n",
        if keep { "keep-alive" } else { "close" }
    ));
    stream.write_all(head.as_bytes())
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        _ => "Service Unavailable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Result<Head, ()> {
        parse_head(text.as_bytes())
    }

    #[test]
    fn parses_a_get_with_host_range_and_connection_fields() {
        let parsed = head("GET /frame/1/x/5.png?scale=0.5 HTTP/1.1\r\nHost: 127.0.0.1:9\r\nRange: bytes=0-9\r\nConnection: close\r\n\r\n").unwrap();
        assert_eq!(parsed.method, "GET");
        assert_eq!(parsed.target, "/frame/1/x/5.png?scale=0.5");
        assert_eq!(parsed.host.as_deref(), Some("127.0.0.1:9"));
        assert_eq!(parsed.range.as_deref(), Some("bytes=0-9"));
        assert!(!parsed.keep_alive);
    }

    #[test]
    fn http_1_0_closes_unless_asked_to_keep_alive() {
        assert!(!head("GET / HTTP/1.0\r\n\r\n").unwrap().keep_alive);
        assert!(head("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n").unwrap().keep_alive);
        assert!(head("GET / HTTP/1.1\r\n\r\n").unwrap().keep_alive);
    }

    #[test]
    fn rejects_malformed_request_lines_and_headers() {
        assert!(head("GET HTTP/1.1\r\n\r\n").is_err());
        assert!(head("GET / HTTP/2\r\n\r\n").is_err());
        assert!(head("GET relative HTTP/1.1\r\n\r\n").is_err());
        assert!(head("GET / HTTP/1.1\r\nno colon here\r\n\r\n").is_err());
        assert!(head("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").is_err());
        assert!(head("POST /api/edits HTTP/1.1\r\nHost: a\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\n").is_err());
    }

    #[test]
    fn a_bad_method_parses_and_the_route_refuses_it() {
        let parsed = head("POST / HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\n").unwrap();
        assert_eq!(parsed.method, "POST");
    }

    #[test]
    fn a_head_over_eight_kilobytes_is_refused() {
        let mut long = b"GET / HTTP/1.1\r\nX-Pad: ".to_vec();
        long.extend(std::iter::repeat_n(b'a', MAX_HEAD));
        assert_eq!(take_head(&mut long).unwrap_err().status, 431);

        let mut unfinished = vec![b'a'; MAX_HEAD];
        assert_eq!(take_head(&mut unfinished).unwrap_err().status, 431);

        let mut partial = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:9\r\n".to_vec();
        assert!(take_head(&mut partial).unwrap().is_none());
        partial.extend_from_slice(b"\r\n");
        assert!(take_head(&mut partial).unwrap().is_some());
        assert!(partial.is_empty());
    }

    #[test]
    fn a_pipelined_second_head_stays_buffered() {
        let mut pending = b"GET /api/state HTTP/1.1\r\nHost: 127.0.0.1:9\r\n\r\nGET / HTTP/1.1\r\n".to_vec();
        let first = take_head(&mut pending).unwrap().unwrap();
        assert_eq!(first.target, "/api/state");
        assert_eq!(pending, b"GET / HTTP/1.1\r\n");
    }

    #[test]
    fn a_pending_audio_slot_is_removed_when_its_pass_panics() {
        let slots = Mutex::new(BTreeMap::new());
        let ready = Condvar::new();
        let key = (1u64, "tone".to_owned(), AudioFormat::Wav);
        lock(&slots).insert(key.clone(), AudioSlot::Pending);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _pending = PendingAudio { slots: &slots, ready: &ready, key: key.clone(), done: false };
            panic!("the audio pass panicked");
        }));
        assert!(outcome.is_err());
        assert!(lock(&slots).get(&key).is_none(), "the pending slot is removed, so waiters are not kept for ever");
    }

    #[test]
    fn a_finished_audio_slot_is_kept_when_its_owner_ends() {
        let slots = Mutex::new(BTreeMap::new());
        let ready = Condvar::new();
        let key = (1u64, "tone".to_owned(), AudioFormat::Wav);
        lock(&slots).insert(key.clone(), AudioSlot::Done(None));
        {
            let _pending = PendingAudio { slots: &slots, ready: &ready, key: key.clone(), done: true };
        }
        assert!(matches!(lock(&slots).get(&key), Some(AudioSlot::Done(None))));
    }

    #[test]
    fn a_props_post_is_recognised_with_its_length() {
        let parsed = head("POST /api/props HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 12\r\n\r\n").unwrap();
        assert_eq!(parsed.content_length, Some(12));
        assert!(is_body_post(&parsed));
        assert!(is_body_post(&head("POST /api/selection HTTP/1.1\r\n\r\n").unwrap()));
        assert!(!is_body_post(&head("GET /api/props HTTP/1.1\r\n\r\n").unwrap()));
        assert!(!is_body_post(&head("POST /api/state HTTP/1.1\r\n\r\n").unwrap()));
    }

    #[test]
    fn the_edit_routes_are_body_routes_with_their_own_limits() {
        for route in [
            "/api/edits",
            "/api/edits/undo",
            "/api/edits/redo",
            "/api/edits/save",
            "/api/edits/export-tsx",
            "/api/check",
            "/api/check/cancel",
        ] {
            let parsed =
                head(&format!("POST {route} HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 2\r\n\r\n")).unwrap();
            assert!(is_body_post(&parsed), "{route}");
        }
        assert!(!is_body_post(&head("GET /api/edits HTTP/1.1\r\n\r\n").unwrap()));
        assert!(!is_body_post(&head("GET /api/check/status HTTP/1.1\r\n\r\n").unwrap()));
        assert_eq!(body_limit("/api/edits"), MAX_EDITS);
        assert_eq!(body_limit("/api/edits/export-tsx"), MAX_EDITS);
        assert_eq!(body_limit("/api/check"), MAX_PROPS);
        assert_eq!(body_limit("/api/props"), MAX_PROPS);
        assert_eq!(parse_target("/api/edits").unwrap(), Target::Edits { composition: None });
        assert_eq!(
            parse_target("/api/edits?composition=a%20b").unwrap(),
            Target::Edits { composition: Some("a b".into()) }
        );
        assert_eq!(parse_target("/api/check/status").unwrap(), Target::CheckStatus);
        assert_eq!(parse_target("/api/check").unwrap_err().status, 405);
        assert_eq!(parse_target("/api/assets").unwrap(), Target::Assets);
        assert_eq!(parse_target("/api/fonts/JetBrains%20Mono").unwrap(), Target::Font("JetBrains Mono".into()));
        assert_eq!(parse_target("/api/fonts/").unwrap_err().status, 404);
    }

    #[test]
    fn a_request_body_or_a_body_header_is_flagged() {
        assert!(!head("GET / HTTP/1.1\r\nHost: 127.0.0.1:9\r\nContent-Length: 0\r\n\r\n").unwrap().has_body);
        assert!(head("POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n").unwrap().has_body);
        assert!(head("GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap().has_body);
        assert!(head("GET / HTTP/1.1\r\nExpect: 100-continue\r\n\r\n").unwrap().has_body);
        assert!(head("GET / HTTP/1.1\r\nContent-Length: five\r\n\r\n").is_err());
    }

    #[test]
    fn the_fetch_site_check_passes_only_same_origin_none_and_no_header() {
        assert!(fetch_site_allowed(None));
        assert!(fetch_site_allowed(Some("same-origin")));
        assert!(fetch_site_allowed(Some("none")));
        assert!(!fetch_site_allowed(Some("cross-site")));
        assert!(!fetch_site_allowed(Some("same-site")));
    }

    #[test]
    fn the_bare_host_is_allowed_on_port_80_only() {
        assert!(host_allowed(Some("127.0.0.1"), 80, false));
        assert!(host_allowed(Some("localhost"), 80, false));
        assert!(!host_allowed(Some("127.0.0.1"), 8080, false));
    }

    #[test]
    fn a_lan_binding_allows_ip_hosts_on_its_port_and_still_refuses_names() {
        assert!(host_allowed(Some("192.168.1.5:8080"), 8080, true));
        assert!(host_allowed(Some("[fe80::1]:8080"), 8080, true));
        assert!(host_allowed(Some("localhost:8080"), 8080, true));
        assert!(host_allowed(Some("10.0.0.2"), 80, true));
        assert!(!host_allowed(Some("192.168.1.5:8081"), 8080, true));
        assert!(!host_allowed(Some("evil.example:8080"), 8080, true));
        assert!(!host_allowed(Some("192.168.1.5:8080"), 8080, false));
    }

    #[test]
    fn the_waveform_route_takes_a_bucket_count_within_its_bounds() {
        assert_eq!(
            parse_target("/api/waveform/5/tone?buckets=30").expect("a route"),
            Target::Waveform { version: 5, composition: "tone".into(), buckets: 30 }
        );
        assert_eq!(
            parse_target("/api/waveform/5/tone").expect("a route"),
            Target::Waveform { version: 5, composition: "tone".into(), buckets: 200 }
        );
        for bad in ["0", "4097", "many", "-1"] {
            let failure = parse_target(&format!("/api/waveform/5/tone?buckets={bad}")).expect_err("a bad bucket count");
            assert_eq!(failure.status, 400, "{bad}");
        }
    }

    #[test]
    fn a_project_path_stays_inside_the_root_and_makes_its_directories() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let root = dir.path().canonicalize().expect("the root");
        let inside = project_path(&root, "out/clips/a.mp4").expect("a path inside the project");
        assert_eq!(inside, root.join("out/clips/a.mp4"));
        assert!(root.join("out/clips").is_dir(), "the directories are made");
        assert_eq!(project_path(&root, "./b.json").expect("a plain name"), root.join("b.json"));
        for outside in ["../escape.mp4", "out/../../escape.mp4", "/tmp/escape.mp4", "", "out/"] {
            let failure = project_path(&root, outside).expect_err(outside);
            assert_eq!(failure.code, ERR_OUTSIDE_PROJECT, "{outside}");
        }
        assert!(!dir.path().parent().expect("a parent").join("escape.mp4").exists());
        for refused in ["a\0b.mp4", ".git/hooks/pre-commit", "sub/.git/x.mp4", "sub/.GIT/x.mp4"] {
            let failure = project_path(&root, refused).expect_err(refused);
            assert_eq!(failure.code, ERR_OUTSIDE_PROJECT, "{refused:?}");
        }
        assert!(!root.join(".git").exists() && !root.join("sub").exists());
    }

    #[test]
    fn the_origin_and_content_type_are_read_from_the_head() {
        let parsed = head(
            "POST /api/props HTTP/1.1\r\nHost: 127.0.0.1:9\r\nOrigin: http://127.0.0.1:9\r\nContent-Type: application/json\r\n\r\n",
        )
        .unwrap();
        assert_eq!(parsed.origin.as_deref(), Some("http://127.0.0.1:9"));
        assert!(origin_allowed(parsed.origin.as_deref(), parsed.host.as_deref()));
        assert!(is_json(parsed.content_type.as_deref()));
        assert!(origin_allowed(None, Some("127.0.0.1:9")));
        assert!(!origin_allowed(Some("http://evil.example"), Some("127.0.0.1:9")));
        assert!(!origin_allowed(Some("null"), Some("127.0.0.1:9")));
        assert!(!origin_allowed(Some("http://127.0.0.1:10"), Some("127.0.0.1:9")));
        assert!(!origin_allowed(Some("http://127.0.0.1:9"), None), "a request without a Host has no origin to match");
        assert!(origin_allowed(Some("http://h"), Some("h:80")), "http's default port is 80");
        assert!(origin_allowed(Some("http://h:80"), Some("h")), "both ways");
        assert!(origin_allowed(Some("https://h"), Some("h:443")), "https's default port is 443");
        assert!(origin_allowed(Some("https://h:443"), Some("h:443")));
        assert!(!origin_allowed(Some("https://h"), Some("h:80")));
        assert!(!origin_allowed(Some("http://h"), Some("h:443")));
        assert!(origin_allowed(Some("http://H"), Some("h:80")), "names are case-insensitive");
        assert!(!is_json(Some("text/plain")) && !is_json(None) && !is_json(Some("application/jsonp")));
        assert!(is_json(Some("application/json;charset=utf-8")));
    }

    #[cfg(unix)]
    #[test]
    fn a_project_path_through_a_link_out_of_the_root_is_refused() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let elsewhere = tempfile::tempdir().expect("another temp dir");
        let root = dir.path().canonicalize().expect("the root");
        std::os::unix::fs::symlink(elsewhere.path(), root.join("link")).expect("a link");
        let failure = project_path(&root, "link/deeper/a.mp4").expect_err("a link out of the project");
        assert_eq!(failure.code, ERR_OUTSIDE_PROJECT);
        assert!(!elsewhere.path().join("deeper").exists(), "nothing is made outside the project");
    }

    #[test]
    fn the_event_stream_is_routed_apart_from_the_bodies() {
        assert!(is_event_stream("/api/events"));
        assert!(is_event_stream("/api/events?x=1"));
        assert!(!is_event_stream("/api/state"));
        assert_eq!(parse_target("/api/events").unwrap_err().status, 404);
    }

    #[test]
    fn percent_decoding_handles_escapes_and_rejects_bad_ones() {
        assert_eq!(percent_decode("Main%20Scene").as_deref(), Some("Main Scene"));
        assert_eq!(percent_decode("a%2Fb").as_deref(), Some("a/b"));
        assert_eq!(percent_decode("plain+plus").as_deref(), Some("plain+plus"));
        assert_eq!(percent_decode("%zz"), None);
        assert_eq!(percent_decode("%+1"), None);
        assert_eq!(percent_decode("%2"), None);
        assert_eq!(percent_decode("%ff"), None);
    }

    #[test]
    fn routes_map_to_their_parts() {
        assert_eq!(parse_target("/").unwrap(), Target::Page);
        assert_eq!(parse_target("/api/state").unwrap(), Target::State);
        assert_eq!(
            parse_target("/frame/3/Main%20Scene/5.jpg?scale=0.25").unwrap(),
            Target::Frame {
                version: 3,
                composition: "Main Scene".into(),
                frame: 5,
                scale: 0.25,
                format: Format::Jpeg,
                hidden: vec![]
            }
        );
        assert_eq!(
            parse_target("/frame/3/a%2Fb/5.png").unwrap(),
            Target::Frame {
                version: 3,
                composition: "a/b".into(),
                frame: 5,
                scale: 1.0,
                format: Format::Png,
                hidden: vec![]
            }
        );
        assert_eq!(
            parse_target("/frame/3/a/5.jpg?format=png").unwrap(),
            Target::Frame {
                version: 3,
                composition: "a".into(),
                frame: 5,
                scale: 1.0,
                format: Format::Png,
                hidden: vec![]
            }
        );
        assert_eq!(
            parse_target("/frame/3/a/5.png?scale=0.5&hide=l_2,l_1&hide=l_3").unwrap(),
            Target::Frame {
                version: 3,
                composition: "a".into(),
                frame: 5,
                scale: 0.5,
                format: Format::Png,
                hidden: vec!["l_1".into(), "l_2".into()]
            },
            "the first hide wins and the ids are sorted"
        );
        assert_eq!(
            parse_target("/frame/3/a/5.png?hide=").unwrap(),
            parse_target("/frame/3/a/5.png?scale=1").unwrap(),
            "an empty hide hides nothing"
        );
        for bad in [
            "l_1,l_2,l_3,l_4,l_5,l_6,l_7,l_8,l_9,l_10,l_11,l_12,l_13,l_14,l_15,l_16,l_17",
            "l_1,",
            "bad id",
            "x%20y",
            "l_1;l_2",
        ] {
            assert_eq!(parse_target(&format!("/frame/3/a/5.png?hide={bad}")).unwrap_err().status, 400, "hide={bad}");
        }
        assert_eq!(
            parse_target("/audio/3/a.m4a").unwrap(),
            Target::Audio { version: 3, composition: "a".into(), format: AudioFormat::M4a }
        );
    }

    #[test]
    fn unknown_or_out_of_shape_routes_are_not_found() {
        assert_eq!(parse_target("/nope").unwrap_err().status, 404);
        assert_eq!(parse_target("/frame/3/a/x.jpg").unwrap_err().status, 404);
        assert_eq!(parse_target("/frame/3/a/5.gif").unwrap_err().status, 404);
        assert_eq!(parse_target("/frame/three/a/5.png").unwrap_err().status, 404);
        assert_eq!(parse_target("/audio/3/a.mp3").unwrap_err().status, 404);
        assert_eq!(parse_target("/frame/3/a/99999999999.png").unwrap_err().status, 404);
        assert_eq!(parse_target("/frame/3/a/5.png?scale=0").unwrap_err().status, 400);
        assert_eq!(parse_target("/frame/3/a/5.png?scale=9").unwrap_err().status, 400);
        assert_eq!(parse_target("/frame/3/a/5.png?format=gif").unwrap_err().status, 400);
    }

    #[test]
    fn ranges_are_parsed_and_checked_against_the_length() {
        assert_eq!(parse_range(Some("bytes=0-99"), 1000), Ok(Some((0, 99))));
        assert_eq!(parse_range(Some("bytes=990-"), 1000), Ok(Some((990, 999))));
        assert_eq!(parse_range(Some("bytes=-100"), 1000), Ok(Some((900, 999))));
        assert_eq!(parse_range(Some("bytes=0-5000"), 1000), Ok(Some((0, 999))));
        assert_eq!(parse_range(Some("bytes=2000-"), 1000), Err(()));
        assert_eq!(parse_range(Some("bytes=5-2"), 1000), Err(()));
        assert_eq!(parse_range(Some("bytes=-0"), 1000), Err(()));
        assert_eq!(parse_range(Some("bytes=0-1"), 0), Err(()));
        assert_eq!(parse_range(Some("bytes=0-5,7-8"), 1000), Ok(None));
        assert_eq!(parse_range(Some("items=0-5"), 1000), Ok(None));
        assert_eq!(parse_range(Some("bytes=x-y"), 1000), Ok(None));
        assert_eq!(parse_range(None, 1000), Ok(None));
    }

    #[test]
    fn the_inspection_cache_evicts_the_least_recently_used_frame() {
        let mut cache = Inspections::default();
        let nodes = || Arc::new(Vec::new());
        for frame in 0..MAX_INSPECTIONS as u32 {
            cache.insert((1, "a".into(), frame), nodes());
        }
        assert!(cache.get(&(1, "a".into(), 3)).is_some(), "frame 3 is read again");
        cache.insert((1, "a".into(), MAX_INSPECTIONS as u32), nodes());
        assert_eq!(cache.frames.len(), MAX_INSPECTIONS);
        assert!(cache.frames.contains_key(&(1, "a".into(), 3)), "a recently read frame stays");
        assert!(!cache.frames.contains_key(&(1, "a".into(), 0)), "the least recently used frame goes");
        assert!(cache.frames.contains_key(&(1, "a".into(), MAX_INSPECTIONS as u32)));
        for frame in 1..=(MAX_INSPECTIONS as u32 / 2) {
            cache.insert((1, "a".into(), MAX_INSPECTIONS as u32 + frame), nodes());
        }
        assert!(cache.get(&(1, "a".into(), 3)).is_some(), "frame 3 is read again half-way through");
        for frame in (MAX_INSPECTIONS as u32 / 2 + 1)..MAX_INSPECTIONS as u32 {
            cache.insert((1, "a".into(), MAX_INSPECTIONS as u32 + frame), nodes());
        }
        assert!(cache.frames.contains_key(&(1, "a".into(), 3)), "a frame read during the turn outlives it");
        assert!(!cache.frames.contains_key(&(1, "a".into(), MAX_INSPECTIONS as u32)), "frames from before the read go");
        cache.clear();
        assert!(cache.frames.is_empty());
    }

    #[test]
    fn the_props_route_takes_a_json_object_and_nothing_else() {
        assert_eq!(props_from_text("{\"title\":\"A\"}").unwrap(), json!({ "title": "A" }));
        assert_eq!(props_from_text("[1]").unwrap_err().status, 400);
        assert_eq!(props_from_text("3").unwrap_err().status, 400);
        assert_eq!(props_from_text("{").unwrap_err().status, 400);
        let large = format!("{{\"text\":\"{}\"}}", "a".repeat(MAX_PROPS));
        assert_eq!(props_from_text(&large).unwrap_err().status, 400);
    }

    #[test]
    fn the_props_and_timeline_routes_map_to_their_parts() {
        assert_eq!(parse_target("/api/props").unwrap_err().status, 405, "props are posted, not read");
        assert_eq!(
            parse_target("/api/timeline/3/Main%20Scene").unwrap(),
            Target::Timeline { version: 3, composition: "Main Scene".into() }
        );
        assert_eq!(
            parse_target("/audio/3/a.wav").unwrap(),
            Target::Audio { version: 3, composition: "a".into(), format: AudioFormat::Wav }
        );
    }

    #[test]
    fn a_timeline_lists_its_sequences_videos_and_sounds_in_frames() {
        use crate::driver::TrackMeta;
        let clip = |src: &str, from_video: bool| AudioClip {
            src: src.into(),
            start_s: 1.0,
            end_s: Some(2.5),
            trim_start_s: 0.0,
            trim_end_s: None,
            volume: 1.0,
            envelope: Vec::new(),
            looped: false,
            from_video,
            pan: 0.0,
            playback_rate: 1.0,
            pitch_semitones: 0.0,
            lowpass_hz: None,
            highpass_hz: None,
            effects: None,
        };
        let timeline = Timeline {
            fps: 30.0,
            duration: 90,
            studio: StudioInfo {
                tracks: vec![
                    TrackMeta {
                        kind: "sequence".into(),
                        name: Some("Intro".into()),
                        from: 0.0,
                        end: Some(30.0),
                        depth: 0,
                        sound: false,
                    },
                    TrackMeta {
                        kind: "video".into(),
                        name: Some("clip.mp4".into()),
                        from: 0.0,
                        end: None,
                        depth: 1,
                        sound: true,
                    },
                ],
                defaults: BTreeMap::from([("Main".to_owned(), json!({ "title": "A" }))]),
            },
            audio: vec![clip("assets/tone.wav", false), clip("assets/clip.mp4", true)],
        };
        let value = timeline_json(&timeline, "Main");
        assert_eq!(value["fps"], 30.0);
        assert_eq!(value["durationInFrames"], 90);
        assert_eq!(value["defaults"], json!({ "title": "A" }));
        assert_eq!(
            value["tracks"],
            json!([
                { "kind": "sequence", "name": "Intro", "from": 0.0, "end": 30.0, "depth": 0, "sound": false },
                { "kind": "video", "name": "clip.mp4", "from": 0.0, "end": null, "depth": 1, "sound": true },
                { "kind": "audio", "name": "tone.wav", "from": 30.0, "end": 75.0, "depth": 0, "sound": true }
            ])
        );
    }

    #[test]
    fn recent_pushes_unfold_the_ring_oldest_first() {
        let ring = vec!["a".to_owned(), "b (x3)".to_owned(), "a (x2)".to_owned()];
        assert_eq!(recent_pushes(&ring, 0), Vec::<String>::new());
        assert_eq!(recent_pushes(&ring, 2), vec!["a", "a"]);
        assert_eq!(recent_pushes(&ring, 3), vec!["b", "a", "a"]);
        assert_eq!(recent_pushes(&ring, 99), vec!["a", "b", "b", "b", "a", "a"], "only what the ring holds");
        assert_eq!(
            recent_pushes(&["cost (x40) euros".to_owned()], 1),
            vec!["cost (x40) euros"],
            "a message that merely looks counted stays whole"
        );
    }
}
