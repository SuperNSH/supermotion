use std::{
    borrow::Cow,
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::Instant,
};

use serde_json::{Map, Value, json};
use supermotion_3d::bake::{Bake, BakeData, MAX_FRAMES, canonical, encode};

use crate::{
    Error,
    assets::AssetResolver,
    segment_cache::{hash_file, put, put_stamp},
};

use self::progress::Progress;

#[cfg(test)]
mod arm_tests;
mod bones;
#[cfg(test)]
mod collider_tests;
mod crowd;
#[cfg(test)]
mod declare_tests;
#[cfg(test)]
mod draw_tests;
mod grid;
#[cfg(test)]
mod lines;
mod orca;
mod physics;
#[cfg(test)]
mod physics_tests;
pub(crate) mod picture;
pub(crate) mod progress;
mod puppet;
#[cfg(test)]
mod release_tests;
#[cfg(test)]
mod report_tests;
#[cfg(test)]
mod rig_tests;
mod springs;
#[cfg(test)]
mod springs_tests;
#[cfg(test)]
mod vehicle_tests;

pub(crate) const BAKES: &str = "bakes";
const MEMORY_BYTES: usize = 1 << 30;
const MAX_BAKES: usize = 16;
pub(crate) const MAX_SPEC_BYTES: usize = 16 << 20;
const MAX_JS_EVENTS: usize = 20_000;

pub(crate) struct Kind {
    pub(crate) name: &'static str,
    pub(crate) version: u32,
    pub(crate) inputs: fn(&Value) -> Vec<String>,
    pub(crate) run: fn(&Job) -> Result<BakeData, Error>,
}

pub(crate) struct Job<'a> {
    pub(crate) spec: &'a Value,
    pub(crate) fps: f64,
    pub(crate) frames: u32,
    pub(crate) files: &'a [PathBuf],
    pub(crate) cancelled: &'a dyn Fn() -> bool,
    pub(crate) progress: &'a dyn Fn(u32),
}

const KINDS: &[Kind] = &[
    physics::KIND,
    grid::KIND,
    springs::KIND,
    crowd::KIND,
    #[cfg(test)]
    lines::KIND,
];

#[derive(Clone, Copy)]
pub(crate) struct Request<'a> {
    pub(crate) name: &'a str,
    pub(crate) spec: &'a Value,
    pub(crate) fps: f64,
    pub(crate) frames: u32,
}

#[derive(Debug)]
pub(crate) struct Baked {
    pub(crate) key: String,
    pub(crate) bake: Arc<Bake>,
    pub(crate) cached: bool,
}

type Slot = Arc<Mutex<Option<Arc<Bake>>>>;

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct BakeReport {
    pub name: String,
    pub kind: String,
    pub frames: u32,
    pub tracks: usize,
    pub events: usize,
    pub cached: bool,
    pub ms: f64,
}

#[derive(Default)]
struct Entry {
    slot: Slot,
    used: u64,
    bytes: usize,
}

#[derive(Default)]
struct Memory {
    entries: BTreeMap<PathBuf, Entry>,
    clock: u64,
}

pub(crate) struct Bakes {
    memory: Mutex<Memory>,
    limit: usize,
}

pub(crate) fn shared() -> &'static Bakes {
    static SHARED: LazyLock<Bakes> = LazyLock::new(|| Bakes::new(MEMORY_BYTES));
    &SHARED
}

impl Bakes {
    pub(crate) fn new(limit: usize) -> Self {
        Self { memory: Mutex::default(), limit }
    }

    pub(crate) fn get(
        &self,
        request: &Request,
        assets: &AssetResolver,
        cache: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Baked, Error> {
        let name = request.name;
        let failed = |why: String| Error::invalid(format!("bake \"{name}\": {why}"));
        let wanted = request.spec["kind"].as_str().ok_or_else(|| failed("it has no \"kind\"".to_owned()))?;
        let kind = KINDS.iter().find(|kind| kind.name == wanted).ok_or_else(|| {
            let built: Vec<&str> = KINDS.iter().map(|kind| kind.name).collect();
            failed(format!("unknown kind \"{wanted}\"; this build has {}", built.join(", ")))
        })?;
        let frames = match request.spec.get("frames") {
            None => request.frames,
            Some(wanted) => wanted
                .as_f64()
                .filter(|count| count.fract() == 0.0 && (1.0..=f64::from(MAX_FRAMES)).contains(count))
                .ok_or_else(|| failed(format!("frames must be a whole number from 1 to {MAX_FRAMES}, got {wanted}")))?
                as u32,
        };
        if frames == 0 || frames > MAX_FRAMES {
            return Err(failed(format!("{frames} frames: a bake holds 1 to {MAX_FRAMES}")));
        }
        let mut files = Vec::new();
        let mut contents = Vec::new();
        for source in (kind.inputs)(request.spec) {
            // why: a data: URI has no file, and its bytes are already in the spec that is hashed.
            let Some(file) = assets.source_path(&source) else { continue };
            assets.note(&file);
            contents.push(hash_file(&file).map_err(|error| failed(format!("reading {source}: {error}")))?);
            files.push(file);
        }
        let key = key(&Request { frames, ..*request }, kind, &contents);
        let folder = cache.join(BAKES);
        let path = folder.join(format!("{key}.smbake"));
        let slot = self.slot(&path);
        let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bake) = held.clone() {
            return Ok(Baked { key, bake, cached: true });
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let saved = load(&path).unwrap_or_else(|why| {
            log::warn!("bake \"{name}\": {}: {why}; baking again", path.display());
            None
        });
        let cached = saved.is_some();
        let bake = match saved {
            Some(bake) => bake,
            None => {
                let mut spec = Cow::Borrowed(request.spec);
                if spec.get("frames").is_some()
                    && let Some(fields) = spec.to_mut().as_object_mut()
                {
                    fields.remove("frames");
                }
                if kind.name == grid::KIND.name {
                    let _ = grid::take_fell_back_to_cpu();
                }
                let meter = Progress::new(name, frames);
                let report = |done| meter.frame(done);
                let job = Job { spec: &spec, fps: request.fps, frames, files: &files, cancelled, progress: &report };
                let bytes = encode(&(kind.run)(&job)?).map_err(|error| failed(error.to_string()))?;
                if kind.name == grid::KIND.name && grid::take_fell_back_to_cpu() {
                    let cpu_key =
                        grid::with_gpu_active(false, || self::key(&Request { frames, ..*request }, kind, &contents));
                    let cpu_path = folder.join(format!("{cpu_key}.smbake"));
                    drop(held);
                    let cpu_slot = self.slot(&cpu_path);
                    let mut cpu_held = cpu_slot.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(bake) = cpu_held.clone() {
                        return Ok(Baked { key: cpu_key, bake, cached: true });
                    }
                    save(&folder, &cpu_path, &bytes)?;
                    let bake = Arc::new(Bake::decode(bytes).map_err(|error| failed(error.to_string()))?);
                    *cpu_held = Some(bake.clone());
                    drop(cpu_held);
                    self.keep(&cpu_path, bake.size());
                    return Ok(Baked { key: cpu_key, bake, cached: false });
                }
                save(&folder, &path, &bytes)?;
                Bake::decode(bytes).map_err(|error| failed(error.to_string()))?
            }
        };
        let bake = Arc::new(bake);
        *held = Some(bake.clone());
        drop(held);
        self.keep(&path, bake.size());
        Ok(Baked { key, bake, cached })
    }

    pub(crate) fn by_key(&self, key: &str, cache: &Path) -> Result<Arc<Bake>, String> {
        if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("\"{key}\" is not a bake key"));
        }
        let path = cache.join(BAKES).join(format!("{key}.smbake"));
        let slot = self.slot(&path);
        let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bake) = held.clone() {
            return Ok(bake);
        }
        let saved = load(&path).map_err(|why| format!("{}: {why}", path.display()))?;
        let bake = Arc::new(saved.ok_or_else(|| format!("the bake {key} was not stored"))?);
        *held = Some(bake.clone());
        drop(held);
        self.keep(&path, bake.size());
        Ok(bake)
    }

    fn slot(&self, path: &Path) -> Slot {
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        memory.clock += 1;
        let used = memory.clock;
        let entry = memory.entries.entry(path.to_path_buf()).or_default();
        entry.used = used;
        entry.slot.clone()
    }

    fn keep(&self, path: &Path, bytes: usize) {
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = memory.entries.get_mut(path) {
            entry.bytes = bytes;
        }
        while memory.entries.values().map(|entry| entry.bytes).sum::<usize>() > self.limit {
            let oldest = memory
                .entries
                .iter()
                .filter(|(other, entry)| entry.bytes > 0 && other.as_path() != path)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(other, _)| other.clone());
            let Some(oldest) = oldest else { break };
            memory.entries.remove(&oldest);
        }
    }
}

pub(crate) struct Composition<'a> {
    pub(crate) specs: &'a Value,
    pub(crate) fps: f64,
    pub(crate) frames: u32,
}

pub(crate) fn declared_with_gpu(
    composition: &Composition,
    assets: &AssetResolver,
    cache: &Path,
    cancelled: &dyn Fn() -> bool,
    gpu_active: bool,
) -> Result<(Value, Vec<BakeReport>), Error> {
    grid::with_gpu_active(gpu_active, || declared(composition, assets, cache, cancelled))
}

pub(crate) fn declared(
    composition: &Composition,
    assets: &AssetResolver,
    cache: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Value, Vec<BakeReport>), Error> {
    let specs = composition.specs.as_object().ok_or_else(|| Error::invalid("bakes must be an object of specs"))?;
    if specs.len() > MAX_BAKES {
        return Err(Error::invalid(format!("{} bakes: a composition takes {MAX_BAKES}", specs.len())));
    }
    let mut baked = Map::new();
    let mut reports = Vec::new();
    for (name, spec) in specs {
        let bytes = canonical(spec).len();
        if bytes > MAX_SPEC_BYTES {
            return Err(Error::invalid(format!(
                "bake \"{name}\": its spec is {} MiB, over the {} MiB limit",
                bytes.div_ceil(1 << 20),
                MAX_SPEC_BYTES >> 20
            )));
        }
        let request = Request { name, spec, fps: composition.fps, frames: composition.frames };
        let started = Instant::now();
        let found = shared().get(&request, assets, cache, cancelled)?;
        reports.push(BakeReport {
            name: name.clone(),
            kind: found.bake.kind().to_owned(),
            frames: found.bake.frames(),
            tracks: found.bake.tracks().len(),
            events: found.bake.events().len(),
            cached: found.cached,
            ms: started.elapsed().as_secs_f64() * 1000.0,
        });
        log::debug!("bake \"{name}\": {} {}", found.key, if found.cached { "was cached" } else { "was baked" });
        baked.insert(name.clone(), handle(name, &found));
    }
    Ok((Value::Object(baked), reports))
}

fn handle(name: &str, baked: &Baked) -> Value {
    let bake = &baked.bake;
    let tracks: Vec<Value> = bake
        .tracks()
        .iter()
        .map(|track| json!({ "name": track.name, "type": track.kind.name(), "items": track.items, "names": track.names }))
        .collect();
    let all = bake.events();
    if all.len() > MAX_JS_EVENTS {
        log::warn!("bake \"{name}\": {} events; the composition gets the first {MAX_JS_EVENTS}", all.len());
    }
    let item = |index: Option<u32>| index.and_then(|index| bake.event_names().get(index as usize));
    let events: Vec<Value> = all
        .iter()
        .take(MAX_JS_EVENTS)
        .map(|event| {
            json!({
                "frame": event.frame,
                "sub": event.sub,
                "kind": bake.event_kinds().get(event.kind as usize),
                "a": item(event.a),
                "b": item(event.b),
                "strength": event.strength,
                "position": event.position,
            })
        })
        .collect();
    json!({ "key": baked.key, "frames": bake.frames(), "tracks": tracks, "events": events })
}

fn key(request: &Request, kind: &Kind, contents: &[[u8; 32]]) -> String {
    let mut hasher = blake3::Hasher::new();
    put(&mut hasher, b"supermotion-bake-v1");
    put(&mut hasher, env!("CARGO_PKG_VERSION").as_bytes());
    if let Ok(program) = std::env::current_exe() {
        put_stamp(&mut hasher, &program);
    }
    put(&mut hasher, kind.name.as_bytes());
    put(&mut hasher, &kind.version.to_le_bytes());
    if kind.name == grid::KIND.name
        && let Some(backend) = grid::cache_backend_key(request.spec)
    {
        put(&mut hasher, backend.as_bytes());
    }
    put(&mut hasher, canonical(request.spec).as_bytes());
    put(&mut hasher, &request.frames.to_le_bytes());
    put(&mut hasher, &request.fps.to_bits().to_le_bytes());
    for content in contents {
        put(&mut hasher, content);
    }
    hasher.finalize().to_hex().to_string()
}

fn load(path: &Path) -> Result<Option<Bake>, String> {
    match std::fs::metadata(path) {
        Ok(_) => Bake::decode_file(path).map(Some).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn save(folder: &Path, path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let saving = |error| Error::io(format!("saving the bake {}", path.display()), error);
    std::fs::create_dir_all(folder).map_err(saving)?;
    let mut file = tempfile::Builder::new().prefix(".bake-").tempfile_in(folder).map_err(saving)?;
    file.write_all(bytes).map_err(saving)?;
    if let Err(error) = file.persist(path) {
        // why: Windows refuses to replace a file another process has open, such as this bake in a second render.
        if !path.is_file() {
            return Err(saving(error.error));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    struct Run {
        dir: tempfile::TempDir,
        assets: AssetResolver,
    }

    impl Run {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("a temp dir");
            let assets = AssetResolver::from_files(dir.path(), []).expect("a resolver");
            Self { dir, assets }
        }

        fn get_at(&self, bakes: &Bakes, spec: &Value, fps: f64) -> Result<Baked, Error> {
            let request = Request { name: "pile", spec, fps, frames: 4 };
            bakes.get(&request, &self.assets, self.dir.path(), &|| false)
        }

        fn get(&self, bakes: &Bakes, spec: &Value) -> Baked {
            self.get_at(bakes, spec, 30.0).expect("bakes")
        }

        fn file(&self, baked: &Baked) -> PathBuf {
            self.dir.path().join(BAKES).join(format!("{}.smbake", baked.key))
        }
    }

    fn process() -> Bakes {
        Bakes::new(MEMORY_BYTES)
    }

    fn spec(tag: &str) -> Value {
        json!({ "kind": "lines", "tag": tag, "count": 3, "step": [1.0, 0.0, 0.0] })
    }

    #[test]
    fn a_second_run_reads_the_file_instead_of_solving() {
        let run = Run::new();
        let spec = spec("second run");
        let first = run.get(&process(), &spec);
        assert!(!first.cached && run.file(&first).is_file());
        let second = run.get(&process(), &spec);
        assert!(second.cached);
        assert_eq!(second.key, first.key);
        assert_eq!(lines::runs("second run"), 1);
        let track = second.bake.track("lines").expect("a track");
        assert_eq!(second.bake.pose(track, 2, 3.0).expect("a pose").position, [3.0, 2.0, 0.0]);
    }

    #[test]
    fn a_changed_spec_fps_or_input_file_solves_again() {
        let run = Run::new();
        let input = run.dir.path().join("shape.bin");
        std::fs::write(&input, "a").expect("writes the input");
        let mut spec = spec("changes");
        spec["file"] = json!("shape.bin");
        let first = run.get(&process(), &spec);
        assert!(run.assets.reads().list().iter().any(|(path, _)| *path == input), "a segment goes stale with it");
        let reordered =
            json!({ "file": "shape.bin", "step": [1.0, 0.0, 0.0], "count": 3, "tag": "changes", "kind": "lines" });
        assert_eq!(run.get(&process(), &reordered).key, first.key, "the order of the fields does not matter");
        let faster = run.get_at(&process(), &spec, 60.0).expect("bakes");
        let mut bigger = spec.clone();
        bigger["count"] = json!(4);
        let bigger = run.get(&process(), &bigger);
        std::fs::write(&input, "other").expect("writes the input");
        let edited = run.get(&process(), &spec);
        for other in [faster, bigger, edited] {
            assert!(!other.cached);
            assert_ne!(other.key, first.key);
        }
        assert_eq!(lines::runs("changes"), 4);
    }

    #[test]
    fn a_bake_with_frames_has_that_length_whatever_the_composition_is() {
        let run = Run::new();
        let mut short = spec("own length");
        short["frames"] = json!(9);
        let get = |composition: u32| {
            let request = Request { name: "pile", spec: &short, fps: 30.0, frames: composition };
            shared().get(&request, &run.assets, run.dir.path(), &|| false).expect("bakes")
        };
        let (first, longer) = (get(4), get(3600));
        assert_eq!((first.bake.frames(), longer.bake.frames()), (9, 9));
        assert_eq!(longer.key, first.key);
        assert_eq!(lines::runs("own length"), 1);
        assert_ne!(run.get(&process(), &spec("own length")).key, first.key);
    }

    #[test]
    fn a_bake_refuses_a_length_it_cannot_hold() {
        let run = Run::new();
        for bad in [json!(0), json!(-1), json!(2.5), json!("3"), json!(null), json!(36_001)] {
            let mut spec = spec("bad length");
            spec["frames"] = bad.clone();
            assert_eq!(
                run.get_at(&process(), &spec, 30.0).expect_err("fails").to_string(),
                format!("ERR_MOTION_INVALID: bake \"pile\": frames must be a whole number from 1 to 36000, got {bad}")
            );
        }
    }

    #[test]
    fn a_corrupt_file_is_baked_again() {
        let run = Run::new();
        let spec = spec("corrupt");
        let first = run.get(&process(), &spec);
        let path = run.file(&first);
        let good = std::fs::read(&path).expect("reads the bake");
        let mut bad = good.clone();
        *bad.last_mut().expect("bytes") ^= 1;
        std::fs::write(&path, bad).expect("writes the bake");
        assert!(!run.get(&process(), &spec).cached);
        assert_eq!(std::fs::read(&path).expect("reads the bake"), good);
        assert_eq!(lines::runs("corrupt"), 2);
    }

    #[test]
    fn threads_asking_at_once_solve_once() {
        let run = Run::new();
        let spec = spec("threads");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| run.get(shared(), &spec));
            }
        });
        assert_eq!(lines::runs("threads"), 1);
    }

    #[test]
    fn the_least_recently_used_bake_leaves_memory_first() {
        let run = Run::new();
        let (a, b, c) = (spec("lru a"), spec("lru b"), spec("lru c"));
        let size = run.get(&process(), &a).bake.size();
        let bakes = Bakes::new(size * 2 + size / 2);
        let files: Vec<PathBuf> = [&a, &b].iter().map(|spec| run.file(&run.get(&bakes, spec))).collect();
        run.get(&bakes, &a);
        run.get(&bakes, &c);
        for file in files {
            std::fs::remove_file(file).expect("removes the bake");
        }
        assert!(run.get(&bakes, &a).cached, "used after b, so still held");
        assert!(!run.get(&bakes, &b).cached, "dropped to make room for c");
    }

    #[test]
    fn a_scene_reads_a_bake_by_its_key_from_memory_or_the_file() {
        let run = Run::new();
        let spec = spec("by key");
        let baked = run.get(&process(), &spec);
        let bakes = process();
        let read = bakes.by_key(&baked.key, run.dir.path()).expect("reads the file");
        std::fs::remove_file(run.file(&baked)).expect("removes the bake");
        let held = bakes.by_key(&baked.key, run.dir.path()).expect("is still held");
        assert!(Arc::ptr_eq(&read, &held));
        let message = |key: &str| process().by_key(key, run.dir.path()).expect_err("refused");
        assert_eq!(message(&baked.key), format!("the bake {} was not stored", baked.key));
        assert_eq!(message("../other"), "\"../other\" is not a bake key");
    }

    #[test]
    fn a_cancelled_bake_leaves_nothing_behind() {
        let run = Run::new();
        let spec = spec("cancelled");
        let bakes = process();
        let request = Request { name: "pile", spec: &spec, fps: 30.0, frames: 4 };
        let stopped = bakes.get(&request, &run.assets, run.dir.path(), &|| true);
        assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
        assert!(!run.dir.path().join(BAKES).exists());
        assert!(!run.get(&bakes, &spec).cached);
    }

    #[test]
    fn a_bake_that_cannot_run_is_named_in_the_error() {
        let run = Run::new();
        let message = |spec: Value| run.get_at(&process(), &spec, 30.0).expect_err("fails").to_string();
        assert_eq!(
            message(json!({ "kind": "fluid" })),
            "ERR_MOTION_INVALID: bake \"pile\": unknown kind \"fluid\"; this build has physics, gridSim, springs, crowd, lines"
        );
        assert_eq!(message(json!({})), "ERR_MOTION_INVALID: bake \"pile\": it has no \"kind\"");
        let mut missing = spec("missing");
        missing["file"] = json!("absent.bin");
        assert!(message(missing).starts_with("ERR_MOTION_INVALID: bake \"pile\": reading absent.bin: "));
        let mut huge = spec("huge");
        huge["count"] = json!(200_000);
        assert_eq!(
            message(huge),
            "ERR_MOTION_INVALID: bake \"pile\": track \"lines\" has 200000 items; the limit is 100000"
        );
    }
}
