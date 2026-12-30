use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    time::SystemTime,
};

use nsh_media::{EFFECTS_VERSION, Effects, SFX, Sfx, effected_wav};
use nsh_render::decode_data_uri;
use nsh_scene::{DisplayItem, DisplayList};
use rustc_hash::FxHashMap;

use crate::{Error, assets::AssetResolver, remote, suggest::nearest};

const SFX_CACHE_VERSION: u32 = 1;
const PNG_SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const STILL_MEMO_CAP: usize = 512;

type CacheKey = (PathBuf, String);

struct Flight {
    outcome: Mutex<Option<Result<PathBuf, String>>>,
    done: Condvar,
}

impl Default for Flight {
    fn default() -> Self {
        Self { outcome: Mutex::new(None), done: Condvar::new() }
    }
}

struct CacheState {
    files: BTreeMap<CacheKey, PathBuf>,
    flights: BTreeMap<CacheKey, Arc<Flight>>,
}

impl CacheState {
    const fn new() -> Self {
        Self { files: BTreeMap::new(), flights: BTreeMap::new() }
    }
}

struct FlightGuard<'a> {
    cache: &'a Mutex<CacheState>,
    key: CacheKey,
    flight: Arc<Flight>,
    finished: bool,
}

impl FlightGuard<'_> {
    fn finish(mut self, outcome: Result<PathBuf, String>) -> Result<PathBuf, String> {
        {
            let mut state = lock(self.cache);
            state.flights.remove(&self.key);
            if let Ok(path) = &outcome {
                state.files.insert(self.key.clone(), path.clone());
            }
        }
        *lock(&self.flight.outcome) = Some(outcome.clone());
        self.flight.done.notify_all();
        self.finished = true;
        outcome
    }
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        lock(self.cache).flights.remove(&self.key);
        *lock(&self.flight.outcome) = Some(Err(format!("materializing {} panicked", self.key.1)));
        self.flight.done.notify_all();
    }
}

static CACHE: Mutex<CacheState> = Mutex::new(CacheState::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const HEAD_BYTES: usize = 16;

pub(crate) fn data_uri_file(uri: &str) -> Result<PathBuf, String> {
    let key = blake3::hash(uri.as_bytes()).to_hex().to_string();
    made_once(key, |stem| {
        let bytes = decode_data_uri(uri)?;
        let content_type = uri.strip_prefix("data:").and_then(|rest| rest.split([';', ',']).next());
        let head = &bytes[..bytes.len().min(HEAD_BYTES)];
        let path = stem.with_extension(remote::extension(head, "", content_type));
        if !path.is_file() {
            publish(&path, |file| file.write_all(&bytes).map_err(|error| error.to_string()))?;
        }
        Ok(path)
    })
}

pub(crate) fn effected_file(source: &Path, stream: usize, effects: &Effects, tail: bool) -> Result<PathBuf, String> {
    let failed = |error: std::io::Error| format!("reading {}: {error}", source.display());
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(source).map_err(failed)?).map_err(failed)?;
    hasher.update(format!("\n{stream} {tail} {EFFECTS_VERSION} {effects:?}").as_bytes());
    made_once(hasher.finalize().to_hex().to_string(), |stem| {
        let path = stem.with_extension("wav");
        if !path.is_file() {
            let wav = effected_wav(source, stream, effects, tail).map_err(|error| error.to_string())?;
            publish(&path, |file| file.write_all(&wav).map_err(|error| error.to_string()))?;
        }
        Ok(path)
    })
}

fn parse_sfx_params(src: &str) -> Result<(&'static Sfx, u32, f64), String> {
    let request = src.strip_prefix("sfx:").unwrap_or(src);
    let (name, query) = request.split_once('?').unwrap_or((request, ""));
    let (mut seed, mut seconds) = ("0", None);
    for part in query.split('&').filter(|part| !part.is_empty()) {
        match part.split_once('=') {
            Some(("seed", value)) => seed = value,
            Some(("seconds", value)) => seconds = Some(value),
            _ => return Err(format!("sfx: {src:?} takes only seed and seconds")),
        }
    }
    parse_sfx_parts(name, seed, seconds)
}

fn parse_sfx_parts(name: &str, seed: &str, seconds: Option<&str>) -> Result<(&'static Sfx, u32, f64), String> {
    let sound = sfx_named(name)?;
    let seed = seed
        .parse::<u32>()
        .map_err(|_| format!("sfx: seed must be a whole number from 0 to {}, got {seed}", u32::MAX))?;
    let seconds = match seconds {
        None => sound.seconds,
        Some(given) => given
            .parse::<f64>()
            .ok()
            .filter(|seconds| (0.02..=10.0).contains(seconds))
            .ok_or_else(|| format!("sfx: seconds must be from 0.02 to 10, got {given}"))?,
    };
    Ok((sound, seed, seconds))
}

pub(crate) fn sfx_file(src: &str) -> Result<PathBuf, String> {
    let (sound, seed, seconds) = parse_sfx_params(src)?;
    let key = blake3::hash(format!("sfx-v{SFX_CACHE_VERSION}\n{}\n{seed}\n{seconds:?}", sound.name).as_bytes())
        .to_hex()
        .to_string();
    made_once(key, |stem| {
        let path = stem.with_extension("wav");
        // why: the segment cache stamps a file's modification time, so an unchanged sound is left alone.
        if !path.is_file() {
            let wav = sound.wav(seed, seconds).map_err(|error| error.to_string())?;
            publish(&path, |file| file.write_all(&wav).map_err(|error| error.to_string()))?;
        }
        Ok(path)
    })
}

pub(crate) fn sfx_wav(name: &str, seed: &str, seconds: Option<&str>) -> Result<Vec<u8>, String> {
    let (sound, seed, seconds) = parse_sfx_parts(name, seed, seconds)?;
    sound.wav(seed, seconds).map_err(|error| error.to_string())
}

fn sfx_named(name: &str) -> Result<&'static Sfx, String> {
    if let Some(sound) = SFX.iter().find(|sound| sound.name == name) {
        return Ok(sound);
    }
    let hint = match nearest(name, SFX.iter().map(|sound| sound.name)) {
        Some(known) => format!("did you mean \"{known}\"?"),
        None => format!("use one of {}", SFX.map(|sound| sound.name).join(", ")),
    };
    Err(format!("sfx: unknown sound \"{name}\"; {hint}"))
}

pub(crate) fn resolve_stills(list: &mut DisplayList, assets: &AssetResolver) -> Result<(), Error> {
    let mut failure = None;
    list.visit_mut(&mut |item| {
        let DisplayItem::Image(image) = item else {
            return;
        };
        if failure.is_some() || image.pixels.is_some() {
            return;
        }
        let converted = match &image.data {
            Some(data) if is_heif(data) => still_from_bytes(data),
            Some(_) => return,
            None if !names_heif(&image.key) => return,
            None => still_from_file(&asset_file(&image.key, assets)),
        };
        match converted {
            Ok(path) => {
                image.key = path.display().to_string().into();
                image.data = None;
            }
            Err(message) => failure = Some(Error::invalid(message)),
        }
    });
    failure.map_or(Ok(()), Err)
}

pub(crate) fn readable_still(path: PathBuf) -> Result<PathBuf, String> {
    if names_heif(&path.to_string_lossy()) { still_from_file(&path) } else { Ok(path) }
}

fn asset_file(key: &str, assets: &AssetResolver) -> PathBuf {
    let path = match key.strip_prefix("asset:/") {
        Some(rest) => assets.file(rest.trim_start_matches('/')),
        None => assets.root().join(key.strip_prefix("file://").unwrap_or(key)),
    };
    assets.note(&path);
    path
}

fn names_heif(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("avif")
            || extension.eq_ignore_ascii_case("heic")
            || extension.eq_ignore_ascii_case("heif")
    })
}

fn is_heif(bytes: &[u8]) -> bool {
    matches!(remote::sniff(bytes), Some("avif" | "heic"))
}

type StillFileKey = (PathBuf, PathBuf, u64, Option<SystemTime>);
type StillBytesKey = (PathBuf, [u8; 32]);

fn still_file_memo() -> &'static Mutex<FxHashMap<StillFileKey, PathBuf>> {
    static MEMO: OnceLock<Mutex<FxHashMap<StillFileKey, PathBuf>>> = OnceLock::new();
    MEMO.get_or_init(Mutex::default)
}

fn still_bytes_memo() -> &'static Mutex<FxHashMap<StillBytesKey, PathBuf>> {
    static MEMO: OnceLock<Mutex<FxHashMap<StillBytesKey, PathBuf>>> = OnceLock::new();
    MEMO.get_or_init(Mutex::default)
}

fn has_png_signature(path: &Path) -> bool {
    let mut signature = [0u8; 8];
    std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut signature)).is_ok()
        && signature == PNG_SIGNATURE
}

fn still_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
    let directory = remote::media_directory()?;
    let hash = blake3::hash(bytes);
    let memo_key = (directory.clone(), *hash.as_bytes());
    if let Some(cached) = lock(still_bytes_memo()).get(&memo_key).filter(|path| path.is_file()).cloned() {
        return Ok(cached);
    }
    let extension = remote::sniff(bytes).unwrap_or("heic");
    let source = made_once_in(&CACHE, directory, hash.to_hex().to_string(), |stem| {
        let path = stem.with_extension(extension);
        if !path.is_file() {
            publish(&path, |file| file.write_all(bytes).map_err(|error| error.to_string()))?;
        }
        Ok(path)
    })?;
    let png = still_from_file(&source)?;
    let mut memo = lock(still_bytes_memo());
    if memo.len() >= STILL_MEMO_CAP {
        memo.clear();
    }
    memo.insert(memo_key, png.clone());
    Ok(png)
}

fn still_from_file(path: &Path) -> Result<PathBuf, String> {
    let failed = |error: String| format!("image {}: {error}", path.display());
    let directory = remote::media_directory()?;
    let metadata = std::fs::metadata(path).map_err(|error| failed(error.to_string()))?;
    let len = metadata.len();
    let modified = metadata.modified().ok();
    let memo_key = (directory.clone(), path.to_path_buf(), len, modified);
    if let Some(cached) = lock(still_file_memo()).get(&memo_key).filter(|png| png.is_file()).cloned() {
        return Ok(cached);
    }
    let modified_epoch = modified.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
    let stamp = format!("{}\n{len}\n{modified_epoch:?}", path.display());
    let png = made_once_in(&CACHE, directory, blake3::hash(stamp.as_bytes()).to_hex().to_string(), |stem| {
        let png = stem.with_extension("png");
        if !has_png_signature(&png) {
            publish(&png, |file| {
                nsh_media::convert_still(path, file.path()).map_err(|error| failed(error.to_string()))?;
                let mut signature = [0; 8];
                std::fs::File::open(file.path())
                    .and_then(|mut made| made.read_exact(&mut signature))
                    .map_err(|error| failed(error.to_string()))
            })?;
        }
        Ok(png)
    })?;
    let mut memo = lock(still_file_memo());
    if memo.len() >= STILL_MEMO_CAP {
        memo.clear();
    }
    memo.insert(memo_key, png.clone());
    Ok(png)
}

fn made_once(key: String, make: impl FnOnce(&Path) -> Result<PathBuf, String>) -> Result<PathBuf, String> {
    let directory = remote::media_directory()?;
    made_once_in(&CACHE, directory, key, make)
}

fn made_once_in(
    cache: &Mutex<CacheState>,
    directory: PathBuf,
    key: String,
    make: impl FnOnce(&Path) -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    let memo = (directory.clone(), key);
    let (flight, leader) = {
        let mut state = lock(cache);
        if let Some(path) = state.files.get(&memo).filter(|path| path.is_file()) {
            return Ok(path.clone());
        }
        match state.flights.get(&memo) {
            Some(flight) => (flight.clone(), false),
            None => {
                let flight = Arc::new(Flight::default());
                state.flights.insert(memo.clone(), flight.clone());
                (flight, true)
            }
        }
    };
    if !leader {
        let mut outcome = lock(&flight.outcome);
        loop {
            if let Some(found) = outcome.as_ref() {
                return found.clone();
            }
            outcome = flight.done.wait(outcome).unwrap_or_else(PoisonError::into_inner);
        }
    }
    let guard = FlightGuard { cache, key: memo.clone(), flight, finished: false };
    let outcome = (|| {
        std::fs::create_dir_all(&directory).map_err(|error| format!("creating {}: {error}", directory.display()))?;
        make(&directory.join(&memo.1))
    })();
    guard.finish(outcome)
}

fn publish(path: &Path, fill: impl FnOnce(&mut tempfile::NamedTempFile) -> Result<(), String>) -> Result<(), String> {
    let failed = |error: String| format!("writing {}: {error}", path.display());
    let folder = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::Builder::new()
        .suffix(&path.extension().map(|extension| format!(".{}", extension.display())).unwrap_or_default())
        .tempfile_in(folder)
        .map_err(|error| failed(error.to_string()))?;
    fill(&mut file)?;
    file.persist(path).map_err(|error| failed(error.error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};

    use super::*;

    fn wait_for_waiter(cache: &Mutex<CacheState>, key: &CacheKey) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let count = lock(cache).flights.get(key).map(Arc::strong_count).unwrap_or(0);
            if count >= 3 {
                return;
            }
            std::thread::yield_now();
        }
        panic!("waiter never joined flight");
    }

    #[test]
    fn a_data_uri_becomes_one_file_with_the_extension_of_its_bytes() {
        let first = data_uri_file("data:audio/wav;base64,UklGRiQAAABXQVZF").unwrap();
        assert_eq!(first.extension().unwrap(), "wav");
        assert_eq!(std::fs::read(&first).unwrap(), b"RIFF\x24\0\0\0WAVE");
        assert_eq!(data_uri_file("data:audio/wav;base64,UklGRiQAAABXQVZF").unwrap(), first);
        let typed = data_uri_file("data:text/css,a%20b").unwrap();
        assert_eq!(
            (typed.extension().unwrap().to_str(), std::fs::read(&typed).unwrap()),
            (Some("css"), b"a b".to_vec())
        );
        assert!(data_uri_file("data:audio/wav;base64,***").is_err());
        assert!(data_uri_file("data:audio/wav").is_err());
        for path in [first, typed] {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn heif_pictures_are_known_by_name_and_by_their_bytes() {
        assert!(names_heif("asset:/a/B.HEIC") && names_heif("x.avif") && !names_heif("x.png") && !names_heif("heic"));
        assert!(is_heif(b"\0\0\0\x1cftypavif\0\0\0\0") && is_heif(b"\0\0\0\x18ftypheic\0\0\0\0"));
        assert!(!is_heif(b"\0\0\0\x18ftypisom\0\0\0\0"));
    }

    #[test]
    fn singleflight_deduplicates_same_key_and_shares_outcome() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let cache = Mutex::new(CacheState::new());
        let calls = AtomicUsize::new(0);
        let memo = (dir.clone(), "same".to_owned());

        let (first, second) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "same".to_owned(), |stem| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    wait_for_waiter(&cache, &memo);
                    let path = stem.with_extension("bin");
                    std::fs::write(&path, b"shared").unwrap();
                    Ok(path)
                })
            });
            while !lock(&cache).flights.contains_key(&memo) {
                std::thread::yield_now();
            }
            let waiter = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "same".to_owned(), |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err("waiter should not build".to_owned())
                })
            });
            (leader.join().unwrap().unwrap(), waiter.join().unwrap().unwrap())
        });

        assert_eq!(first, second);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(&first).unwrap(), b"shared");
        let cached = made_once_in(&cache, dir, "same".to_owned(), |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("cached entry should not rebuild".to_owned())
        })
        .unwrap();
        assert_eq!(cached, first);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn singleflight_runs_distinct_keys_concurrently() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let cache = Mutex::new(CacheState::new());
        let barrier = Barrier::new(2);

        let (first, second) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "a".to_owned(), |stem| {
                    barrier.wait();
                    let path = stem.with_extension("bin");
                    std::fs::write(&path, b"a").unwrap();
                    Ok(path)
                })
            });
            let b = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "b".to_owned(), |stem| {
                    barrier.wait();
                    let path = stem.with_extension("bin");
                    std::fs::write(&path, b"b").unwrap();
                    Ok(path)
                })
            });
            (a.join().unwrap().unwrap(), b.join().unwrap().unwrap())
        });

        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"a");
        assert_eq!(std::fs::read(&second).unwrap(), b"b");
    }

    #[test]
    fn singleflight_propagates_errors_and_allows_retry() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let cache = Mutex::new(CacheState::new());
        let calls = AtomicUsize::new(0);
        let memo = (dir.clone(), "bad".to_owned());

        let (first, second) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "bad".to_owned(), |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    wait_for_waiter(&cache, &memo);
                    Err("boom".to_owned())
                })
            });
            while !lock(&cache).flights.contains_key(&memo) {
                std::thread::yield_now();
            }
            let waiter = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "bad".to_owned(), |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err("waiter should not run".to_owned())
                })
            });
            (leader.join().unwrap(), waiter.join().unwrap())
        });

        assert_eq!(first, Err("boom".to_owned()));
        assert_eq!(second, Err("boom".to_owned()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let retried = made_once_in(&cache, dir, "bad".to_owned(), |stem| {
            calls.fetch_add(1, Ordering::SeqCst);
            let path = stem.with_extension("bin");
            std::fs::write(&path, b"recovered").unwrap();
            Ok(path)
        })
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(std::fs::read(retried).unwrap(), b"recovered");
    }

    #[test]
    fn singleflight_releases_waiters_when_leader_panics() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let cache = Mutex::new(CacheState::new());
        let memo = (dir.clone(), "panic".to_owned());

        let (leader, waiter) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "panic".to_owned(), |_| {
                    wait_for_waiter(&cache, &memo);
                    panic!("leader failed");
                })
            });
            while !lock(&cache).flights.contains_key(&memo) {
                std::thread::yield_now();
            }
            let waiter = scope.spawn(|| {
                made_once_in(&cache, dir.clone(), "panic".to_owned(), |_| Err("waiter should not run".to_owned()))
            });
            (leader.join(), waiter.join().unwrap())
        });

        assert!(leader.is_err());
        assert!(waiter.is_err());
        assert!(lock(&cache).flights.is_empty());

        let recovered = made_once_in(&cache, dir, "panic".to_owned(), |stem| {
            let path = stem.with_extension("bin");
            std::fs::write(&path, b"ok").unwrap();
            Ok(path)
        })
        .unwrap();
        assert_eq!(std::fs::read(recovered).unwrap(), b"ok");
    }
}
