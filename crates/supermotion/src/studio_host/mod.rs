mod builds;
mod cache;
mod captions;
mod frames;
mod media;
mod peaks;
mod project;
mod protocol;
mod reel;

use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use nsh_media::ffmpeg_installed;
use serde_json::{Map, Value, json};

use self::{
    builds::{Builds, Edited, is_studio_document},
    cache::DiskCache,
    captions::Format,
    frames::{Ask, Frames, document_of},
    media::{Media, Strip},
    peaks::{Range, Waveforms},
    project::{Identity, Kind, MAX_CAPTION_BYTES, Project},
    protocol::{
        HostError, Lane, Line, Output, Params, Registry, Ticket, UNKNOWN_METHOD, UNSUPPORTED, read_line, wait_until,
    },
};
use crate::{
    Cancel, Error,
    bundle::{self, Extensions},
    review::{CheckOptions, CheckReport, Every, Source, check_watched},
    stage::lock,
    studio_edits::project_root,
    watch::snapshot,
};

const FRAMES_BUDGET: u64 = 192 * 1024 * 1024;
const MEDIA_BUDGET: u64 = 320 * 1024 * 1024;
const MAX_PARAMS_FILE_BYTES: u64 = 16 * 1024 * 1024;
const WATCH_POLL: Duration = Duration::from_millis(250);
const DEBOUNCE: Duration = Duration::from_millis(120);
const STOP_POLL: Duration = Duration::from_millis(20);
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
const MAX_SECONDS: f64 = 1e7;
const PARTIAL: &str = ".partial-";

pub(crate) struct HostConfig {
    pub(crate) entry: PathBuf,
    pub(crate) extensions: Extensions,
    pub(crate) cache_bytes: Option<u64>,
}

struct Host {
    project: Project,
    requests: PathBuf,
    builds: Arc<Builds>,
    media: Media,
    waveforms: Waveforms,
    frames: Arc<Frames>,
    checking: std::sync::Mutex<Cancel>,
    output: Output,
    stop: Cancel,
}

struct Lanes {
    quick: Lane,
    pictures: Lane,
    copies: Lane,
    sounds: Lane,
    checks: Lane,
}

pub(crate) fn run(config: HostConfig, stop: &Cancel) -> Result<(), Error> {
    let parent = Parent::now();
    let entry = bundle::resolve_entry(&config.entry)?;
    let output = Output::new(Box::new(std::io::stdout()), stop.clone());
    let registry = Registry::new(output.clone());
    let host = Arc::new(Host::new(&entry, config, output, stop.clone())?);
    let lanes = Lanes {
        quick: Lane::new("project", 2, 256)?,
        pictures: Lane::new("picture", 3, 256)?,
        copies: Lane::new("import", 1, 64)?,
        sounds: Lane::new("waveform", 2, 256)?,
        checks: Lane::new("check", 1, 8)?,
    };
    host.frames.start()?;
    spawn("studio-host-watch", {
        let host = host.clone();
        move || host.watch()
    })?;
    spawn("studio-host-stdin", {
        let (host, registry, stop) = (host.clone(), registry.clone(), stop.clone());
        move || {
            read_requests(&host, &registry, &lanes);
            stop.cancel();
        }
    })?;
    wait_until(|| stop.is_cancelled() || parent.is_gone(), STOP_POLL);
    stop.cancel();
    registry.cancel_all();
    host.waveforms.kill_all();
    host.frames.end();
    Ok(())
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    thread::Builder::new()
        .name(name.to_owned())
        .stack_size(crate::render::ENGINE_STACK_BYTES)
        .spawn(work)
        .map(|_| ())
        .map_err(|error| Error::io(format!("starting {name}"), error))
}

pub(crate) struct Parent {
    #[cfg(unix)]
    id: u32,
}

impl Parent {
    #[cfg(unix)]
    pub(crate) fn now() -> Self {
        Self { id: std::os::unix::process::parent_id() }
    }

    #[cfg(unix)]
    pub(crate) fn is_gone(&self) -> bool {
        std::os::unix::process::parent_id() != self.id
    }

    #[cfg(not(unix))]
    pub(crate) fn now() -> Self {
        Self {}
    }

    #[cfg(not(unix))]
    pub(crate) fn is_gone(&self) -> bool {
        false
    }
}

fn read_requests(host: &Arc<Host>, registry: &Registry, lanes: &Lanes) {
    let mut reader = BufReader::new(std::io::stdin());
    loop {
        let outcome = match read_line(&mut reader) {
            Line::End => return,
            Line::TooLong => Err(HostError::bad("the request line is too long; send its params as paramsFile")),
            Line::Text(line) if line.trim().is_empty() => Ok(()),
            Line::Text(line) => host.take(&line, registry, lanes),
        };
        if let Err(error) = outcome {
            host.output.send(&json!({ "id": null, "error": error.to_json() }));
        }
    }
}

impl Host {
    fn new(entry: &Path, config: HostConfig, output: Output, stop: Cancel) -> Result<Self, Error> {
        let project = Project { root: project_root(entry) };
        let state = project.root.join(".supermotion");
        crate::preview::ensure_ignore(&state)?;
        let home = state.join("studio");
        let requests = home.join("requests");
        fs::create_dir_all(&requests).map_err(|error| Error::io(format!("creating {}", requests.display()), error))?;
        let open = |name: &str, budget: u64| {
            DiskCache::open(home.join(name), config.cache_bytes.unwrap_or(budget))
                .map(Arc::new)
                .map_err(|error| Error::invalid(error.to_json()["message"].to_string()))
        };
        let (pictures, shown) = (open("media", MEDIA_BUDGET)?, open("frames", FRAMES_BUDGET)?);
        let evicted: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync> = {
            let (project, output) = (project.clone(), output.clone());
            Arc::new(move |files: Vec<PathBuf>| {
                if !files.is_empty() {
                    let files: Vec<String> = files.iter().map(|file| project.relative(file)).collect();
                    output.event("evicted", Map::from_iter([("files".to_owned(), json!(files))]));
                }
            })
        };
        let told = || {
            let evicted = evicted.clone();
            Box::new(move |files| evicted(files))
        };
        let builds = Arc::new(Builds::new(entry.to_path_buf(), config.extensions));
        Ok(Self {
            media: Media::new(pictures.clone(), told()),
            waveforms: Waveforms::new(pictures, told()),
            frames: Arc::new(Frames::new(builds.clone(), project.clone(), shown, evicted, stop.clone())),
            checking: std::sync::Mutex::new(Cancel::new()),
            project,
            requests,
            builds,
            output,
            stop,
        })
    }

    fn take(self: &Arc<Self>, line: &str, registry: &Registry, lanes: &Lanes) -> Result<(), HostError> {
        let mut request: Value =
            serde_json::from_str(line).map_err(|error| HostError::bad(format!("the request is not JSON: {error}")))?;
        if !request.is_object() {
            return Err(HostError::bad("a request must be a JSON object"));
        }
        if request["method"].as_str() == Some("cancel") {
            registry.cancel(&request["params"]["id"]);
            self.waveforms.cancel_idle();
            return Ok(());
        }
        let ticket = registry.open(request["id"].take())?;
        let Some(method) = request["method"].as_str().map(str::to_owned) else {
            ticket.finish(Err(HostError::bad("a request needs a method")));
            return Ok(());
        };
        let params = match request.get("paramsFile") {
            None | Some(Value::Null) => Params::new(request["params"].take()),
            Some(Value::String(file)) => self.params_file(file).and_then(Params::new),
            Some(_) => Err(HostError::bad("paramsFile must be a string")),
        };
        match params {
            Ok(params) => self.answer(&method, ticket, params, lanes),
            Err(error) => ticket.finish(Err(error)),
        }
        Ok(())
    }

    fn request_file(&self, requested: &str) -> Result<PathBuf, HostError> {
        let path = self.project.file(requested)?;
        if path.parent() != self.requests.canonicalize().ok().as_deref() {
            let place = self.project.relative(&self.requests);
            return Err(HostError::bad(format!("{requested} must be a file directly in {place}")));
        }
        Ok(path)
    }

    fn import_parts(&self, ticket: &Ticket, params: &Params) -> Result<Value, HostError> {
        let mut parts = Vec::new();
        for part in params.texts("parts")? {
            match self.request_file(part) {
                Ok(path) => parts.push(path),
                Err(error) => {
                    for kept in &parts {
                        let _ = fs::remove_file(kept);
                    }
                    return Err(error);
                }
            }
        }
        let placed = self.project.import_parts(ticket, params.text("name")?, &parts);
        for part in &parts {
            let _ = fs::remove_file(part);
        }
        Ok(json!({ "path": self.project.relative(&placed?) }))
    }

    fn params_file(&self, requested: &str) -> Result<Value, HostError> {
        let path = self.request_file(requested)?;
        let length = fs::metadata(&path).map_or(0, |metadata| metadata.len());
        let text = if length > MAX_PARAMS_FILE_BYTES {
            Err(HostError::bad(format!("paramsFile holds {length} bytes; the limit is {MAX_PARAMS_FILE_BYTES}")))
        } else {
            fs::read_to_string(&path).map_err(|error| HostError::io(requested, error))
        };
        let _ = fs::remove_file(&path);
        serde_json::from_str(&text?).map_err(|error| HostError::bad(format!("paramsFile is not JSON: {error}")))
    }

    fn answer(self: &Arc<Self>, method: &str, ticket: Ticket, params: Params, lanes: &Lanes) {
        let host = self.clone();
        match method {
            "hello" => {
                let root = self.project.root.to_string_lossy();
                ticket.finish(Ok(json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "ffmpeg": ffmpeg_installed(),
                    "root": root,
                })));
            }
            "listMedia" => lanes.quick.run(ticket, move |ticket| host.project.list_media(ticket)),
            "probe" => lanes.quick.run(ticket, move |ticket| host.media.probe(ticket, &host.file(&params)?)),
            "captions" => lanes.quick.run(ticket, move |_| host.captions(&params)),
            "thumbnail" => lanes.pictures.run(ticket, move |ticket| {
                let side = params.whole("size", 16, 2048)?;
                let image = host.media.thumbnail(ticket, &host.file(&params)?, side)?;
                Ok(json!({ "image": host.project.relative(&image) }))
            }),
            "filmstrip" => lanes.pictures.run(ticket, move |ticket| host.filmstrip(ticket, &params)),
            "waveform" => self.waveform(ticket, &params, &lanes.sounds),
            "importFile" => lanes.copies.run(ticket, move |ticket| {
                let path = host.project.import(ticket, params.optional_text("name")?, params.text("source")?)?;
                Ok(json!({ "path": host.project.relative(&path) }))
            }),
            "importParts" => lanes.copies.run(ticket, move |ticket| host.import_parts(ticket, &params)),
            "frame" => match frame_ask(params) {
                Ok(ask) => self.frames.ask(ticket, ask),
                Err(error) => ticket.finish(Err(error)),
            },
            "check" => {
                let cancel = Cancel::new();
                std::mem::replace(&mut *lock(&self.checking), cancel.clone()).cancel();
                lanes.checks.run(ticket, move |ticket| host.check(ticket, params, &cancel));
            }
            other => ticket.finish(Err(HostError::new(UNKNOWN_METHOD, format!("there is no method {other:?}")))),
        }
    }

    fn file(&self, params: &Params) -> Result<PathBuf, HostError> {
        self.project.file(params.text("path")?)
    }

    fn captions(&self, params: &Params) -> Result<Value, HostError> {
        let path = self.file(params)?;
        let fps = params.number("fps", 1.0, 1000.0)?;
        let format = Format::of(&path)
            .ok_or_else(|| HostError::new(UNSUPPORTED, "captions are read from .srt, .vtt and .json files"))?;
        let failed = |error| HostError::io(path.display(), error);
        if fs::metadata(&path).map_err(failed)?.len() > MAX_CAPTION_BYTES {
            return Err(HostError::new(UNSUPPORTED, "the caption file is over 8 MiB"));
        }
        captions::read(&fs::read(&path).map_err(failed)?, format, fps)
    }

    fn filmstrip(&self, ticket: &Ticket, params: &Params) -> Result<Value, HostError> {
        let path = self.file(params)?;
        let (from, to) = span(params)?;
        let strip = Strip { from, to, count: params.whole("count", 1, 200)?, height: params.whole("height", 16, 360)? };
        let sheet = self.media.filmstrip(ticket, &path, &strip)?;
        Ok(json!({
            "image": self.project.relative(&sheet.image),
            "columns": sheet.columns,
            "width": sheet.width,
            "height": sheet.height,
        }))
    }

    fn waveform(self: &Arc<Self>, ticket: Ticket, params: &Params, lane: &Lane) {
        let asked = (|| {
            let path = self.file(params)?;
            if !matches!(Kind::of(&path), Some(Kind::Audio | Kind::Video)) {
                return Err(HostError::new(UNSUPPORTED, "only a sound or a video has a waveform"));
            }
            let (from, to) = span(params)?;
            Ok((Identity::of(&path)?, Range { from, to, buckets: params.whole("buckets", 1, 20_000)? }))
        })();
        let (file, range) = match asked {
            Ok(asked) => asked,
            Err(error) => return ticket.finish(Err(error)),
        };
        if let Some(serial) = self.waveforms.join(file.clone(), ticket, range) {
            let host = self.clone();
            let refused = file.clone();
            if let Err(error) = lane.queue(move || host.waveforms.decode(&file, serial)) {
                self.waveforms.refuse(&refused, serial, &error);
            }
        }
    }

    fn check(&self, ticket: &Ticket, mut params: Params, newer: &Cancel) -> Result<Value, HostError> {
        let composition = params.text("composition")?.to_owned();
        let every = params.optional_text("every")?.map(str::parse::<Every>).transpose().map_err(HostError::bad)?;
        let edited = Edited::new(params.object("document")?, params.object("props")?)?;
        if newer.is_cancelled() {
            return Err(HostError::superseded());
        }
        let build = self.builds.current()?;
        let meta = self.builds.composition(&build, &composition, edited.props.as_ref())?;
        let mut source = Source::new(self.builds.entry.clone());
        source.studio = document_of(&edited, meta.fps)?.map(|document| (composition.clone(), document));
        source.composition = Some(composition);
        source.props = edited.props;
        source.extensions = self.builds.extensions.clone();
        let mut told = Instant::now();
        let report = check_watched(&source, &CheckOptions { every, ..CheckOptions::default() }, &mut |done, total| {
            if told.elapsed() >= PROGRESS_EVERY {
                told = Instant::now();
                ticket.progress(u64::from(done), u64::from(total));
            }
            !(ticket.is_cancelled() || newer.is_cancelled() || self.stop.is_cancelled())
        });
        match report {
            Ok(report) => Ok(json!({ "findings": findings(&report) })),
            Err(Error::Cancelled) if newer.is_cancelled() => Err(HostError::superseded()),
            Err(error) => Err(HostError::of(&error, &self.builds.entry)),
        }
    }

    fn watch(&self) {
        let mut last = snapshot(&self.builds.entry);
        let mut changed: Vec<PathBuf> = Vec::new();
        let mut changed_at = Instant::now();
        while !self.stop.is_cancelled() {
            thread::sleep(WATCH_POLL);
            let now = snapshot(&self.builds.entry);
            if now != last {
                changed.extend(crate::cli::changed_paths(&last, &now).into_iter().filter(|path| !is_own_file(path)));
                last = now;
                changed_at = Instant::now();
            } else if !changed.is_empty() && changed_at.elapsed() >= DEBOUNCE {
                self.sources_changed(&std::mem::take(&mut changed));
            }
        }
    }

    fn sources_changed(&self, changed: &[PathBuf]) {
        let mut body = Map::new();
        if changed.iter().all(|path| Kind::of(path).is_some()) {
            self.builds.media_changed();
            self.output.event("media", body);
            return;
        }
        let (restart, _) = crate::cli::watch_decision(changed, crate::cli::in_runner());
        if let Some(Err(error)) = self.builds.sources_changed() {
            body.insert("error".to_owned(), error.to_json());
        }
        if restart {
            body.insert("restart".to_owned(), json!(true));
        }
        body.insert("version".to_owned(), json!(self.builds.serial()));
        self.output.event("sources", body);
    }
}

fn is_own_file(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    is_studio_document(path) || name.starts_with(".tmp-") || name.contains(PARTIAL)
}

fn span(params: &Params) -> Result<(f64, f64), HostError> {
    let from = params.number("from", 0.0, MAX_SECONDS)?;
    let to = params.number("to", 0.0, MAX_SECONDS)?;
    if to > from { Ok((from, to)) } else { Err(HostError::bad("to must be after from")) }
}

fn frame_ask(mut params: Params) -> Result<Ask, HostError> {
    Ok(Ask {
        composition: params.text("composition")?.to_owned(),
        frame: params.whole("frame", 0, u32::MAX)?,
        scale: params.number("scale", 0.05, 4.0)? as f32,
        edited: Edited::new(params.object("document")?, params.object("props")?)?,
    })
}

fn findings(report: &CheckReport) -> Vec<Value> {
    let mut findings: Vec<Value> = report
        .findings
        .iter()
        .map(|finding| {
            let frame = finding.frames.map_or(0, |range| range.start);
            let mut body = json!({
                "code": finding.code,
                "severity": finding.severity.as_str(),
                "message": finding.message,
                "frame": frame,
            });
            if let Some(range) = finding.frames {
                body["end"] = json!(range.end);
            }
            if let Some(area) = finding.region {
                body["box"] = json!({ "x": area.x, "y": area.y, "width": area.width, "height": area.height });
            }
            if let Some(fix) = &finding.fix {
                body["fix"] = json!(fix);
            }
            if let Some(node) = &finding.node {
                body["node"] = json!(node);
            }
            body
        })
        .collect();
    findings.sort_by_key(|finding| finding["frame"].as_u64());
    findings
}
