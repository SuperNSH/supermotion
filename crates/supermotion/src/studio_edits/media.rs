use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::UNIX_EPOCH,
};

use nsh_core::picker::image_size;

use super::model::*;

const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
const VIDEO_EXTENSIONS: [&str; 5] = ["mp4", "mov", "m4v", "webm", "mkv"];
const AUDIO_EXTENSIONS: [&str; 7] = ["wav", "mp3", "m4a", "aac", "flac", "ogg", "opus"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    pub(super) fn of(kind: Kind) -> Option<Self> {
        match kind {
            Kind::Image => Some(Self::Image),
            Kind::Video => Some(Self::Video),
            Kind::Audio => Some(Self::Audio),
            _ => None,
        }
    }

    pub(super) fn extensions(self) -> &'static str {
        match self {
            Self::Image => "png, jpg, jpeg, webp, gif or bmp",
            Self::Video => "mp4, mov, m4v, webm or mkv",
            Self::Audio => "wav, mp3, m4a, aac, flac, ogg or opus",
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "sound",
        }
    }

    pub(super) fn names(self, path: &str) -> bool {
        let list: &[&str] = match self {
            Self::Image => &IMAGE_EXTENSIONS,
            Self::Video => &VIDEO_EXTENSIONS,
            Self::Audio => &AUDIO_EXTENSIONS,
        };
        path.rsplit_once('.').is_some_and(|(_, extension)| list.contains(&extension.to_ascii_lowercase().as_str()))
    }
}

pub struct CachedImage {
    pub bytes: Arc<[u8]>,
    pub size: Option<(u32, u32)>,
    pub stamp: String,
}

type FlightKey = (String, String);

struct ImageFlight {
    outcome: Mutex<Option<Result<Arc<CachedImage>, String>>>,
    done: Condvar,
}

impl Default for ImageFlight {
    fn default() -> Self {
        Self { outcome: Mutex::new(None), done: Condvar::new() }
    }
}

#[derive(Default)]
struct ImageFiles {
    files: BTreeMap<String, Arc<CachedImage>>,
    flights: BTreeMap<FlightKey, Arc<ImageFlight>>,
}

struct ImageFlightGuard<'a> {
    state: &'a Mutex<ImageFiles>,
    src: String,
    key: FlightKey,
    flight: Arc<ImageFlight>,
    finished: bool,
}

impl ImageFlightGuard<'_> {
    fn finish(mut self, outcome: Result<Arc<CachedImage>, String>) -> Result<Arc<CachedImage>, String> {
        {
            let mut state = lock(self.state);
            state.flights.remove(&self.key);
            if let Ok(image) = &outcome {
                state.files.insert(self.src.clone(), image.clone());
            }
        }
        *lock(&self.flight.outcome) = Some(outcome.clone());
        self.flight.done.notify_all();
        self.finished = true;
        outcome
    }
}

impl Drop for ImageFlightGuard<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        lock(self.state).flights.remove(&self.key);
        *lock(&self.flight.outcome) = Some(Err(format!("{}: load panicked", self.src)));
        self.flight.done.notify_all();
    }
}

pub struct ImageCache {
    root: Option<PathBuf>,
    state: Mutex<ImageFiles>,
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(Path::new("."))
    }
}

impl ImageCache {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = std::fs::canonicalize(root.as_ref()).unwrap_or_else(|_| root.as_ref().to_path_buf());
        Self { root: Some(root), state: Mutex::new(ImageFiles::default()) }
    }

    pub fn load(&self, src: &str) -> Result<Arc<CachedImage>, String> {
        self.load_with(src, |path| {
            let bytes = std::fs::read(path).map_err(|error| format!("{src}: {error}"))?;
            let size = image_size(&bytes).map(|size| (size.width.0.max(0) as u32, size.height.0.max(0) as u32));
            Ok((bytes.into(), size))
        })
    }

    fn load_with(
        &self,
        src: &str,
        decode: impl FnOnce(&Path) -> Result<(Arc<[u8]>, Option<(u32, u32)>), String>,
    ) -> Result<Arc<CachedImage>, String> {
        let (path, stamp) = locate(&self.root, src, MediaKind::Image)?;
        let key = (src.to_owned(), stamp.clone());
        let (flight, leader) = {
            let mut state = lock(&self.state);
            if let Some(cached) = state.files.get(src).filter(|cached| cached.stamp == stamp) {
                return Ok(cached.clone());
            }
            match state.flights.get(&key) {
                Some(flight) => (flight.clone(), false),
                None => {
                    let flight = Arc::new(ImageFlight::default());
                    state.flights.insert(key.clone(), flight.clone());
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
        let guard = ImageFlightGuard { state: &self.state, src: src.to_owned(), key, flight, finished: false };
        let outcome = decode(&path).map(|(bytes, size)| Arc::new(CachedImage { bytes, size, stamp }));
        guard.finish(outcome)
    }

    pub fn exists(&self, src: &str) -> Result<(), String> {
        self.holds(src, MediaKind::Image)
    }

    fn holds(&self, src: &str, kind: MediaKind) -> Result<(), String> {
        locate(&self.root, src, kind).map(|_| ())
    }
}

fn locate(root: &Option<PathBuf>, src: &str, kind: MediaKind) -> Result<(PathBuf, String), String> {
    if !kind.names(src) {
        return Err(format!("{src} is not a {} file", kind.extensions()));
    }
    let root = root.clone().unwrap_or_else(|| PathBuf::from("."));
    let path = root.join(src);
    let metadata = std::fs::metadata(&path).map_err(|error| format!("{src}: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("{src} is not a regular file"));
    }
    if kind == MediaKind::Image && metadata.len() > MAX_IMAGE_BYTES {
        return Err(format!("{src} is larger than {} MiB", MAX_IMAGE_BYTES / (1024 * 1024)));
    }
    let real = std::fs::canonicalize(&path).map_err(|error| format!("{src}: {error}"))?;
    if !real.starts_with(&root) {
        return Err(format!("{src} leads outside the project"));
    }
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    Ok((path, format!("{modified}:{}", metadata.len())))
}

pub struct MissingImage {
    pub id: String,
    pub message: String,
}

pub fn missing_images(document: &EditDocument, images: &ImageCache) -> Vec<MissingImage> {
    document
        .layers
        .iter()
        .enumerate()
        .filter_map(|(index, layer)| {
            let kind = MediaKind::of(layer.kind)?;
            let src = layer.src.as_deref()?;
            images.holds(src, kind).err().map(|error| MissingImage {
                id: layer.id.clone(),
                message: format!("layers[{index}].src names no {} in the project: {error}", kind.noun()),
            })
        })
        .collect()
}

pub fn check_images(document: &EditDocument, root: &Path) -> Result<(), String> {
    missing_images(document, &ImageCache::new(root)).into_iter().next().map_or(Ok(()), |missing| Err(missing.message))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};

    use super::*;

    fn wait_for_flight(cache: &ImageCache, src: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if lock(&cache.state).flights.keys().any(|(name, _)| name == src) {
                return;
            }
            std::thread::yield_now();
        }
        panic!("leader never registered flight for {src}");
    }

    fn wait_for_waiter(cache: &ImageCache, src: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let count = lock(&cache.state)
                .flights
                .iter()
                .find(|((name, _), _)| name == src)
                .map(|(_, flight)| Arc::strong_count(flight))
                .unwrap_or(0);
            if count >= 3 {
                return;
            }
            std::thread::yield_now();
        }
        panic!("waiter never joined flight for {src}");
    }

    #[test]
    fn singleflight_deduplicates_same_image_and_shares_arc() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.png"), b"img-a").unwrap();
        let cache = ImageCache::new(temp.path());
        let calls = AtomicUsize::new(0);

        let (first, second) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                cache.load_with("a.png", |path| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    wait_for_waiter(&cache, "a.png");
                    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                    Ok((bytes.into(), Some((4, 2))))
                })
            });
            wait_for_flight(&cache, "a.png");
            let waiter = scope.spawn(|| {
                cache.load_with("a.png", |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err("waiter should not decode".to_owned())
                })
            });
            (leader.join().unwrap().unwrap(), waiter.join().unwrap().unwrap())
        });

        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first.bytes.as_ref(), b"img-a");
        assert_eq!(first.size, Some((4, 2)));
        let cached = cache
            .load_with("a.png", |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Err("cached entry should not decode".to_owned())
            })
            .unwrap();
        assert!(Arc::ptr_eq(&first, &cached));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn singleflight_loads_distinct_images_concurrently() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.png"), b"img-a").unwrap();
        std::fs::write(temp.path().join("b.png"), b"img-b").unwrap();
        let cache = ImageCache::new(temp.path());
        let barrier = Barrier::new(2);

        let (first, second) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                cache.load_with("a.png", |path| {
                    barrier.wait();
                    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                    Ok((bytes.into(), None))
                })
            });
            let b = scope.spawn(|| {
                cache.load_with("b.png", |path| {
                    barrier.wait();
                    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                    Ok((bytes.into(), None))
                })
            });
            (a.join().unwrap().unwrap(), b.join().unwrap().unwrap())
        });

        assert_eq!(first.bytes.as_ref(), b"img-a");
        assert_eq!(second.bytes.as_ref(), b"img-b");
    }

    #[test]
    fn singleflight_propagates_errors_and_allows_retry() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.png"), b"img-a").unwrap();
        let cache = ImageCache::new(temp.path());
        let calls = AtomicUsize::new(0);

        let (first, second) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                cache.load_with("a.png", |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    wait_for_waiter(&cache, "a.png");
                    Err("decode failed".to_owned())
                })
            });
            wait_for_flight(&cache, "a.png");
            let waiter = scope.spawn(|| {
                cache.load_with("a.png", |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err("waiter should not decode".to_owned())
                })
            });
            (leader.join().unwrap(), waiter.join().unwrap())
        });

        assert!(first.is_err());
        assert_eq!(first.err(), second.err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let recovered = cache
            .load_with("a.png", |path| {
                calls.fetch_add(1, Ordering::SeqCst);
                let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                Ok((bytes.into(), None))
            })
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(recovered.bytes.as_ref(), b"img-a");
    }

    #[test]
    fn singleflight_releases_waiters_when_leader_panics() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.png"), b"img-a").unwrap();
        let cache = ImageCache::new(temp.path());

        let (leader, waiter) = std::thread::scope(|scope| {
            let leader = scope.spawn(|| {
                cache.load_with("a.png", |_| {
                    wait_for_waiter(&cache, "a.png");
                    panic!("decode panicked");
                })
            });
            wait_for_flight(&cache, "a.png");
            let waiter = scope.spawn(|| cache.load_with("a.png", |_| Err("waiter should not decode".to_owned())));
            (leader.join(), waiter.join().unwrap())
        });

        assert!(leader.is_err());
        assert!(waiter.is_err());
        assert!(lock(&cache.state).flights.is_empty());

        let recovered = cache
            .load_with("a.png", |path| {
                let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                Ok((bytes.into(), None))
            })
            .unwrap();
        assert_eq!(recovered.bytes.as_ref(), b"img-a");
    }
}
