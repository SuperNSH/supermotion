use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

use super::protocol::HostError;
use crate::stage::lock;

const ABANDONED_AFTER: Duration = Duration::from_secs(600);
const TEMPORARY: &str = ".tmp-";

static SERIAL: AtomicU64 = AtomicU64::new(0);

pub(super) struct DiskCache {
    directory: PathBuf,
    budget: u64,
    files: Mutex<Files>,
}

#[derive(Default)]
struct Files {
    by_name: BTreeMap<String, Kept>,
    clock: u64,
    bytes: u64,
}

struct Kept {
    bytes: u64,
    used: u64,
}

impl Files {
    fn keep(&mut self, name: String, bytes: u64) {
        self.clock += 1;
        if let Some(old) = self.by_name.insert(name, Kept { bytes, used: self.clock }) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
    }

    fn forget(&mut self, name: &str) {
        if let Some(old) = self.by_name.remove(name) {
            self.bytes -= old.bytes;
        }
    }

    fn oldest(&self) -> Option<String> {
        self.by_name.iter().min_by_key(|(_, kept)| kept.used).map(|(name, _)| name.clone())
    }
}

pub(super) struct Stored {
    pub(super) path: PathBuf,
    pub(super) evicted: Vec<PathBuf>,
}

impl DiskCache {
    pub(super) fn open(directory: PathBuf, budget: u64) -> Result<Self, HostError> {
        fs::create_dir_all(&directory)
            .map_err(|error| HostError::io(format!("creating {}", directory.display()), error))?;
        let mut found: Vec<(SystemTime, String, u64)> = Vec::new();
        for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let (Ok(metadata), Ok(name)) = (entry.metadata(), entry.file_name().into_string()) else { continue };
            let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if name.starts_with(TEMPORARY) {
                if modified.elapsed().is_ok_and(|age| age > ABANDONED_AFTER) {
                    let _ = fs::remove_file(entry.path());
                }
            } else if metadata.is_file() {
                found.push((modified, name, metadata.len()));
            }
        }
        found.sort();
        let mut files = Files::default();
        for (_, name, bytes) in found {
            files.keep(name, bytes);
        }
        let cache = Self { directory, budget, files: Mutex::new(files) };
        cache.evict(&mut lock(&cache.files), None);
        Ok(cache)
    }

    pub(super) fn find(&self, name: &str) -> Option<PathBuf> {
        let path = self.directory.join(name);
        let mut files = lock(&self.files);
        let Ok(metadata) = fs::metadata(&path) else {
            files.forget(name);
            return None;
        };
        files.keep(name.to_owned(), metadata.len());
        drop(files);
        if let Ok(file) = fs::File::options().append(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(path)
    }

    pub(super) fn store(&self, name: &str, bytes: &[u8]) -> Result<Stored, HostError> {
        let path = self.directory.join(name);
        write_atomic(&path, bytes)?;
        let mut files = lock(&self.files);
        files.keep(name.to_owned(), bytes.len() as u64);
        let evicted = self.evict(&mut files, Some(name));
        Ok(Stored { path, evicted })
    }

    fn evict(&self, files: &mut Files, newest: Option<&str>) -> Vec<PathBuf> {
        let mut evicted = Vec::new();
        while files.bytes > self.budget {
            let Some(name) = files.oldest().filter(|name| Some(name.as_str()) != newest) else { break };
            files.forget(&name);
            let path = self.directory.join(name);
            let _ = fs::remove_file(&path);
            evicted.push(path);
        }
        evicted
    }
}

pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), HostError> {
    let temporary = temporary_beside(path);
    let written = fs::File::create_new(&temporary)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&temporary, path));
    written.map_err(|error| {
        let _ = fs::remove_file(&temporary);
        HostError::io(format!("writing {}", path.display()), error)
    })
}

pub(super) fn temporary_beside(path: &Path) -> PathBuf {
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!("{TEMPORARY}{}-{serial}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(directory).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_least_recently_used_file_goes_first() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().to_path_buf(), 25).unwrap();
        cache.store("a", &[0; 10]).unwrap();
        cache.store("b", &[0; 10]).unwrap();
        assert!(cache.find("a").is_some());
        let stored = cache.store("c", &[0; 10]).unwrap();
        assert_eq!(stored.evicted, vec![dir.path().join("b")]);
        assert_eq!(names(dir.path()), ["a", "c"]);
    }

    #[test]
    fn a_reopened_cache_keeps_the_order_and_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        for (name, age) in [("old", 30), ("new", 10), ("mid", 20), (".tmp-1-1", 7200), (".tmp-1-2", 1)] {
            let file = fs::File::create(dir.path().join(name)).unwrap();
            file.set_len(10).unwrap();
            file.set_modified(now - Duration::from_secs(age)).unwrap();
        }
        DiskCache::open(dir.path().to_path_buf(), 20).unwrap();
        assert_eq!(names(dir.path()), [".tmp-1-2", "mid", "new"]);
    }

    #[test]
    fn a_file_over_the_limit_is_kept_until_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().to_path_buf(), 5).unwrap();
        assert!(cache.store("big", &[0; 10]).unwrap().evicted.is_empty());
        assert_eq!(cache.store("next", &[0; 1]).unwrap().evicted.len(), 1);
    }

    #[test]
    fn a_file_someone_else_removed_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path().to_path_buf(), 50).unwrap();
        cache.store("a", &[0; 10]).unwrap();
        fs::remove_file(dir.path().join("a")).unwrap();
        assert!(cache.find("a").is_none());
    }
}
