use std::{
    collections::{BTreeMap, VecDeque},
    io::{BufRead, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};

use nsh_media::DecoderKill;
use serde_json::{Map, Value, json};

use crate::{Cancel, Error, code_frame::code_frame, stage::lock};

pub(super) const BAD_REQUEST: &str = "ERR_HOST_BAD_REQUEST";
pub(super) const UNKNOWN_METHOD: &str = "ERR_HOST_UNKNOWN_METHOD";
pub(super) const CANCELLED: &str = "ERR_HOST_CANCELLED";
pub(super) const SUPERSEDED: &str = "ERR_HOST_SUPERSEDED";
pub(super) const BUSY: &str = "ERR_HOST_BUSY";
pub(super) const OUTSIDE_PROJECT: &str = "ERR_HOST_OUTSIDE_PROJECT";
pub(super) const NOT_FOUND: &str = "ERR_HOST_NOT_FOUND";
pub(super) const NO_FFMPEG: &str = "ERR_HOST_NO_FFMPEG";
pub(super) const UNSUPPORTED: &str = "ERR_HOST_UNSUPPORTED";
pub(super) const NO_SOUND: &str = "ERR_HOST_NO_SOUND";
pub(super) const FRAME_RANGE: &str = "ERR_HOST_FRAME_RANGE";
pub(super) const BAD_DOCUMENT: &str = "ERR_HOST_BAD_DOCUMENT";
pub(super) const BAD_CAPTIONS: &str = "ERR_HOST_BAD_CAPTIONS";
pub(super) const IO: &str = "ERR_HOST_IO";
pub(super) const FAILED: &str = "ERR_HOST_FAILED";

const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct HostError {
    code: &'static str,
    message: String,
    place: Option<(String, u64, u64)>,
}

impl HostError {
    pub(super) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), place: None }
    }

    pub(super) fn bad(message: impl Into<String>) -> Self {
        Self::new(BAD_REQUEST, message)
    }

    pub(super) fn cancelled() -> Self {
        Self::new(CANCELLED, "the request was cancelled")
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.code == CANCELLED
    }

    pub(super) fn superseded() -> Self {
        Self::new(SUPERSEDED, "a newer request took this one's place")
    }

    pub(super) fn io(context: impl std::fmt::Display, error: std::io::Error) -> Self {
        let code = if error.kind() == std::io::ErrorKind::NotFound { NOT_FOUND } else { IO };
        Self::new(code, format!("{context}: {error}"))
    }

    pub(super) fn located(code: &'static str, message: String, entry: &Path) -> Self {
        let place = code_frame(entry, &message).and_then(|frame| {
            Some((frame["file"].as_str()?.to_owned(), frame["line"].as_u64()?, frame["column"].as_u64()?))
        });
        Self { code, message, place }
    }

    pub(super) fn of(error: &Error, entry: &Path) -> Self {
        match error {
            Error::Cancelled => Self::cancelled(),
            error => Self::located(error.code(), error.to_string(), entry),
        }
    }

    pub(super) fn to_json(&self) -> Value {
        let mut body = json!({ "code": self.code, "message": self.message });
        if let Some((file, line, column)) = &self.place {
            body["file"] = json!(file);
            body["line"] = json!(line);
            body["column"] = json!(column);
        }
        body
    }
}

impl From<nsh_media::MediaError> for HostError {
    fn from(error: nsh_media::MediaError) -> Self {
        use nsh_media::code::{FFMPEG_NOT_FOUND, FFPROBE_NOT_FOUND, NATIVE};
        let code = match error.code() {
            FFMPEG_NOT_FOUND | FFPROBE_NOT_FOUND => NO_FFMPEG,
            NATIVE if !nsh_media::ffmpeg_installed() => NO_FFMPEG,
            code => code,
        };
        Self::new(code, error.to_string())
    }
}

#[derive(Clone)]
pub(super) struct Output(Arc<OutputState>);

struct OutputState {
    writer: Mutex<Box<dyn Write + Send>>,
    closed: Cancel,
}

impl Output {
    pub(super) fn new(writer: Box<dyn Write + Send>, closed: Cancel) -> Self {
        Self(Arc::new(OutputState { writer: Mutex::new(writer), closed }))
    }

    pub(super) fn send(&self, message: &Value) {
        let mut writer = lock(&self.0.writer);
        if writeln!(writer, "{message}").and_then(|()| writer.flush()).is_err() {
            self.0.closed.cancel();
        }
    }

    pub(super) fn event(&self, name: &str, mut body: Map<String, Value>) {
        body.insert("event".to_owned(), json!(name));
        self.send(&Value::Object(body));
    }
}

struct Running {
    cancel: Cancel,
    children: DecoderKill,
}

#[derive(Clone)]
pub(super) struct Registry {
    running: Arc<Mutex<BTreeMap<String, Running>>>,
    output: Output,
}

impl Registry {
    pub(super) fn new(output: Output) -> Self {
        Self { running: Arc::default(), output }
    }

    pub(super) fn open(&self, id: Value) -> Result<Ticket, HostError> {
        if !(id.is_number() || id.is_string()) {
            return Err(HostError::bad("a request needs an id that is a number or a string"));
        }
        let key = id.to_string();
        let mut running = lock(&self.running);
        if running.contains_key(&key) {
            return Err(HostError::bad(format!("request {key} is still running, so its id is taken")));
        }
        let cancel = Cancel::new();
        let children = DecoderKill::default();
        running.insert(key.clone(), Running { cancel: cancel.clone(), children: children.clone() });
        Ok(Ticket { id, key, cancel, children, registry: self.clone() })
    }

    pub(super) fn cancel(&self, id: &Value) {
        let Some(request) = lock(&self.running).remove(&id.to_string()) else { return };
        request.cancel.cancel();
        request.children.kill_all();
        self.output.send(&json!({ "id": id, "error": HostError::cancelled().to_json() }));
    }

    pub(super) fn cancel_all(&self) {
        for request in std::mem::take(&mut *lock(&self.running)).into_values() {
            request.cancel.cancel();
            request.children.kill_all();
        }
    }
}

pub(super) struct Ticket {
    id: Value,
    key: String,
    pub(super) cancel: Cancel,
    pub(super) children: DecoderKill,
    registry: Registry,
}

impl Ticket {
    pub(super) fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub(super) fn ensure_running(&self) -> Result<(), HostError> {
        if self.is_cancelled() { Err(HostError::cancelled()) } else { Ok(()) }
    }

    pub(super) fn progress(&self, done: u64, total: u64) {
        let running = lock(&self.registry.running);
        if running.contains_key(&self.key) && !self.is_cancelled() {
            self.registry.output.send(&json!({ "id": self.id, "progress": { "done": done, "total": total } }));
        }
    }

    pub(super) fn finish(self, outcome: Result<Value, HostError>) {
        self.answer(outcome);
    }

    fn answer(&self, outcome: Result<Value, HostError>) {
        if self.is_cancelled() || lock(&self.registry.running).remove(&self.key).is_none() {
            return;
        }
        self.registry.output.send(&match outcome {
            Ok(result) => json!({ "id": self.id, "result": result }),
            Err(error) => json!({ "id": self.id, "error": error.to_json() }),
        });
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.answer(Err(HostError::new(FAILED, "the host gave up on this request; its stderr says why")));
    }
}

type Job = Box<dyn FnOnce() + Send>;

pub(super) struct Lane {
    name: &'static str,
    capacity: usize,
    queue: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
}

impl Lane {
    pub(super) fn new(name: &'static str, threads: usize, capacity: usize) -> Result<Self, Error> {
        let queue: Arc<(Mutex<VecDeque<Job>>, Condvar)> = Arc::default();
        for _ in 0..threads {
            let queue = queue.clone();
            thread::Builder::new()
                .name(format!("studio-host-{name}"))
                .stack_size(crate::render::ENGINE_STACK_BYTES)
                .spawn(move || work(&queue))
                .map_err(|error| Error::io(format!("starting the {name} thread"), error))?;
        }
        Ok(Self { name, capacity, queue })
    }

    pub(super) fn run(&self, ticket: Ticket, work: impl FnOnce(&Ticket) -> Result<Value, HostError> + Send + 'static) {
        match self.room() {
            Ok(jobs) => self.push(jobs, move || {
                if !ticket.is_cancelled() {
                    let outcome = work(&ticket);
                    ticket.finish(outcome);
                }
            }),
            Err(busy) => ticket.finish(Err(busy)),
        }
    }

    pub(super) fn queue(&self, job: impl FnOnce() + Send + 'static) -> Result<(), HostError> {
        self.room().map(|jobs| self.push(jobs, job))
    }

    fn room(&self) -> Result<MutexGuard<'_, VecDeque<Job>>, HostError> {
        let jobs = lock(&self.queue.0);
        if jobs.len() < self.capacity {
            return Ok(jobs);
        }
        let message = format!("{} {} requests are waiting already", jobs.len(), self.name);
        Err(HostError::new(BUSY, message))
    }

    fn push(&self, mut jobs: MutexGuard<'_, VecDeque<Job>>, job: impl FnOnce() + Send + 'static) {
        jobs.push_back(Box::new(job));
        self.queue.1.notify_one();
    }
}

fn work((jobs, wake): &(Mutex<VecDeque<Job>>, Condvar)) {
    loop {
        let mut waiting = lock(jobs);
        let job = loop {
            match waiting.pop_front() {
                Some(job) => break job,
                None => waiting = wake.wait(waiting).unwrap_or_else(std::sync::PoisonError::into_inner),
            }
        };
        drop(waiting);
        let _ = catch_unwind(AssertUnwindSafe(job));
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Line {
    Text(String),
    TooLong,
    End,
}

pub(super) fn read_line(reader: &mut impl BufRead) -> Line {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Line::End,
        };
        if chunk.is_empty() {
            return Line::End;
        }
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let taken = end.unwrap_or(chunk.len());
        too_long |= line.len() + taken > MAX_LINE_BYTES;
        if !too_long {
            line.extend_from_slice(&chunk[..taken]);
        }
        reader.consume(end.map_or(taken, |end| end + 1));
        if end.is_some() {
            return if too_long { Line::TooLong } else { Line::Text(String::from_utf8_lossy(&line).into_owned()) };
        }
    }
}

pub(super) struct Params(Map<String, Value>);

impl Params {
    pub(super) fn new(value: Value) -> Result<Self, HostError> {
        match value {
            Value::Null => Ok(Self(Map::new())),
            Value::Object(fields) => Ok(Self(fields)),
            _ => Err(HostError::bad("params must be a JSON object")),
        }
    }

    pub(super) fn take(&mut self, name: &str) -> Value {
        self.0.remove(name).unwrap_or_default()
    }

    pub(super) fn text(&self, name: &str) -> Result<&str, HostError> {
        self.0
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| HostError::bad(format!("{name} must be a string that is not empty")))
    }

    pub(super) fn optional_text(&self, name: &str) -> Result<Option<&str>, HostError> {
        match self.0.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => self.text(name).map(Some),
        }
    }

    pub(super) fn texts(&self, name: &str) -> Result<Vec<&str>, HostError> {
        self.0
            .get(name)
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .and_then(|items| items.iter().map(Value::as_str).collect())
            .ok_or_else(|| HostError::bad(format!("{name} must be a list of strings that is not empty")))
    }

    pub(super) fn number(&self, name: &str, least: f64, most: f64) -> Result<f64, HostError> {
        self.0
            .get(name)
            .and_then(Value::as_f64)
            .filter(|number| (least..=most).contains(number))
            .ok_or_else(|| HostError::bad(format!("{name} must be a number from {least} to {most}")))
    }

    pub(super) fn whole(&self, name: &str, least: u32, most: u32) -> Result<u32, HostError> {
        let number = self.number(name, f64::from(least), f64::from(most))?;
        if number.fract() == 0.0 {
            Ok(number as u32)
        } else {
            Err(HostError::bad(format!("{name} must be a whole number")))
        }
    }

    pub(super) fn object(&mut self, name: &str) -> Result<Option<Map<String, Value>>, HostError> {
        match self.take(name) {
            Value::Null => Ok(None),
            Value::Object(fields) => Ok(Some(fields)),
            _ => Err(HostError::bad(format!("{name} must be a JSON object"))),
        }
    }
}

pub(super) fn wait_until(stop: impl Fn() -> bool, poll: Duration) {
    while !stop() {
        thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[derive(Clone, Default)]
    struct Lines(Arc<Mutex<Vec<u8>>>);

    impl Write for Lines {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            lock(&self.0).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Lines {
        fn values(&self) -> Vec<Value> {
            let bytes = lock(&self.0).clone();
            String::from_utf8(bytes).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
        }
    }

    fn registry() -> (Registry, Lines) {
        let lines = Lines::default();
        (Registry::new(Output::new(Box::new(lines.clone()), Cancel::new())), lines)
    }

    #[test]
    fn a_cancelled_request_is_answered_once_and_never_again() {
        let (registry, lines) = registry();
        let ticket = registry.open(json!(7)).unwrap();
        registry.cancel(&json!(7));
        registry.cancel(&json!(7));
        ticket.progress(1, 2);
        ticket.finish(Ok(json!({})));
        let sent = lines.values();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0]["id"], 7);
        assert_eq!(sent[0]["error"]["code"], CANCELLED);
    }

    #[test]
    fn an_id_is_free_again_once_its_request_has_its_answer() {
        let (registry, lines) = registry();
        let ticket = registry.open(json!("a")).unwrap();
        assert!(registry.open(json!("a")).is_err());
        ticket.finish(Ok(json!({ "ok": true })));
        drop(registry.open(json!("a")).unwrap());
        let sent = lines.values();
        assert_eq!(sent[0]["result"]["ok"], true);
        assert_eq!(sent[1]["error"]["code"], FAILED, "a dropped ticket still gets an answer");
    }

    #[test]
    fn a_full_lane_refuses_and_a_panic_does_not_end_it() {
        let (registry, lines) = registry();
        let lane = Lane::new("test", 1, 1).unwrap();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel::<()>();
        lane.run(registry.open(json!(1)).unwrap(), move |_| {
            started.send(()).unwrap();
            held.recv().unwrap();
            panic!("a broken job")
        });
        running.recv().unwrap();
        lane.run(registry.open(json!(2)).unwrap(), |_| Ok(json!("ran")));
        lane.run(registry.open(json!(3)).unwrap(), |_| Ok(json!("never")));
        assert_eq!(lines.values()[0]["error"]["code"], BUSY);
        release.send(()).unwrap();
        wait_until(|| lines.values().len() == 3, Duration::from_millis(5));
        let sent = lines.values();
        assert_eq!((sent[1]["id"].clone(), sent[1]["error"]["code"].clone()), (json!(1), json!(FAILED)));
        assert_eq!((sent[2]["id"].clone(), sent[2]["result"].clone()), (json!(2), json!("ran")));
    }

    #[test]
    fn a_line_over_the_limit_is_skipped_and_the_next_one_is_read() {
        let mut bytes = vec![b'x'; MAX_LINE_BYTES + 1];
        bytes.extend_from_slice(b"\n{}\nhalf");
        let mut reader = Cursor::new(bytes);
        assert_eq!(read_line(&mut reader), Line::TooLong);
        assert_eq!(read_line(&mut reader), Line::Text("{}".to_owned()));
        assert_eq!(read_line(&mut reader), Line::End, "a line without its end is not a request");
    }
}
