use std::{
    collections::BTreeMap,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use nsh_media::ffmpeg_binary;
use nsh_render::SharedGpuContext;
use serde_json::{Value, json};

use crate::{Error, assets::Reads, remote::system_font_dirs};

const OS_VERSION_FILE: &str = "/System/Library/CoreServices/SystemVersion.plist";
const MAX_FONT_DIR_DEPTH: u32 = 3;
const MMAP_HASH_THRESHOLD: u64 = 128 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        Some(Self { len: metadata.len(), modified: metadata.modified().ok() })
    }
}

struct Dependencies {
    files: Vec<String>,
    gpu: bool,
}

impl Dependencies {
    fn read(path: &Path) -> Option<Self> {
        let listed: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let files = listed["files"].as_array()?.iter().map(|file| file.as_str().map(str::to_owned));
        Some(Self { files: files.collect::<Option<_>>()?, gpu: listed["gpu"].as_bool()? })
    }
}

pub(crate) struct SegmentStore {
    dir: PathBuf,
    extension: String,
    environment: [u8; 32],
    contents: Mutex<BTreeMap<PathBuf, (Stamp, [u8; 32])>>,
}

impl SegmentStore {
    pub(crate) fn new(dir: PathBuf, extension: &str, rendered_as: &str) -> Self {
        Self { dir, extension: extension.to_owned(), environment: environment(rendered_as), contents: Mutex::default() }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn find(&self, key: &str) -> Option<PathBuf> {
        let path = self.segment_path(key, &Dependencies::read(&self.dependencies_path(key))?)?;
        is_segment(&path).then_some(path)
    }

    pub(crate) fn store(
        &self,
        key: &str,
        encoded: &Path,
        reads: &[Reads],
        gpu: bool,
    ) -> Result<Option<PathBuf>, Error> {
        let mut files = Vec::new();
        for (path, stamp) in reads.iter().flat_map(Reads::list) {
            if Stamp::of(&path) != stamp {
                return Ok(None);
            }
            let Some(path) = path.to_str() else {
                return Ok(None);
            };
            files.push(path.to_owned());
        }
        files.sort();
        files.dedup();
        let dependencies = Dependencies { files, gpu };
        let Some(path) = self.segment_path(key, &dependencies) else {
            return Ok(None);
        };
        let saving = |error| Error::io(format!("saving cached segment {}", path.display()), error);
        if let Err(error) = std::fs::rename(encoded, &path) {
            // why: Windows refuses to replace a file another process has open, such as this segment in a second render.
            if !is_segment(&path) {
                return Err(saving(error));
            }
            let _ = std::fs::remove_file(encoded);
        }
        let mut listed = tempfile::Builder::new().prefix(".segment-").tempfile_in(&self.dir).map_err(saving)?;
        let json = json!({ "files": dependencies.files, "gpu": dependencies.gpu });
        listed.write_all(json.to_string().as_bytes()).map_err(saving)?;
        listed.persist(self.dependencies_path(key)).map_err(|error| saving(error.error))?;
        Ok(Some(path))
    }

    fn dependencies_path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{}.json", self.hasher(key).finalize().to_hex()))
    }

    fn hasher(&self, key: &str) -> blake3::Hasher {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"supermotion-segment-v2");
        hasher.update(key.as_bytes());
        hasher.update(&self.environment);
        hasher
    }

    fn segment_path(&self, key: &str, dependencies: &Dependencies) -> Option<PathBuf> {
        let mut hasher = self.hasher(key);
        for file in &dependencies.files {
            put(&mut hasher, file.as_bytes());
            match self.content(Path::new(file)) {
                Ok(Some(content)) => put(&mut hasher, &content),
                Ok(None) => put(&mut hasher, b"missing"),
                Err(_) => return None,
            }
        }
        if dependencies.gpu {
            put(&mut hasher, gpu_identity().as_bytes());
        }
        let name = hasher.finalize().to_hex();
        Some(if self.extension.is_empty() {
            self.dir.join(name.as_str())
        } else {
            self.dir.join(format!("{name}.{}", self.extension))
        })
    }

    fn content(&self, path: &Path) -> std::io::Result<Option<[u8; 32]>> {
        let Some(stamp) = Stamp::of(path) else {
            return Ok(None);
        };
        let mut contents = self.contents.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, content)) = contents.get(path)
            && *known == stamp
        {
            return Ok(Some(*content));
        }
        let content = hash_file(path)?;
        contents.insert(path.to_owned(), (stamp, content));
        Ok(Some(content))
    }
}

fn is_segment(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

pub(crate) fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();
    if len >= MMAP_HASH_THRESHOLD {
        drop(file);
        hasher.update_mmap_rayon(path)?;
    } else {
        hasher.update_reader(file)?;
    }
    Ok(*hasher.finalize().as_bytes())
}

pub(crate) fn put(hasher: &mut blake3::Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

pub(crate) fn put_stamp(hasher: &mut blake3::Hasher, path: &Path) {
    put(hasher, path.as_os_str().as_encoded_bytes());
    put(hasher, format!("{:?}", Stamp::of(path)).as_bytes());
}

fn environment(rendered_as: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    put(&mut hasher, env!("CARGO_PKG_VERSION").as_bytes());
    if let Ok(program) = std::env::current_exe() {
        put_stamp(&mut hasher, &program);
    }
    put(&mut hasher, rendered_as.as_bytes());
    let encoder = Command::new(ffmpeg_binary()).arg("-version").output().map(|output| output.stdout);
    put(&mut hasher, &encoder.unwrap_or_default());
    put(&mut hasher, &std::fs::read(OS_VERSION_FILE).unwrap_or_default());
    let mut fonts = Vec::new();
    for dir in system_font_dirs() {
        list_files(&dir, 0, &mut fonts);
    }
    fonts.sort();
    for font in fonts {
        put_stamp(&mut hasher, &font);
    }
    *hasher.finalize().as_bytes()
}

fn list_files(dir: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if !path.is_dir() {
            found.push(path);
        } else if depth < MAX_FONT_DIR_DEPTH {
            list_files(&path, depth + 1, found);
        }
    }
}

fn gpu_identity() -> String {
    SharedGpuContext::get().map_or_else(|_| "no GPU".to_owned(), |shared| format!("{:?}", shared.adapter().get_info()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &Path) -> (SegmentStore, PathBuf, PathBuf) {
        let read = dir.join("picture.png");
        std::fs::write(&read, "first").expect("writes the file");
        let encoded = dir.join("encoded.mp4");
        std::fs::write(&encoded, "segment").expect("writes the segment");
        (SegmentStore::new(dir.to_path_buf(), "mp4", "Cpu Rgba"), read, encoded)
    }

    #[test]
    fn a_segment_is_found_only_while_its_files_are_unchanged() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (store, read, encoded) = store_in(dir.path());
        let absent = dir.path().join("absent.png");
        let reads = Reads::default();
        reads.note(&read);
        reads.note(&absent);
        let kept = store.store("key", &encoded, std::slice::from_ref(&reads), false).expect("stores").expect("a path");
        assert_eq!(store.find("key"), Some(kept.clone()));
        assert_eq!(store.find("another key"), None);
        std::fs::write(&absent, "now here").expect("writes the file");
        assert_eq!(store.find("key"), None, "a file that was missing has appeared");
        std::fs::remove_file(&absent).expect("removes the file");
        std::fs::write(&read, "other content").expect("writes the file");
        assert_eq!(store.find("key"), None, "a file has changed");
        std::fs::write(&read, "first").expect("writes the file");
        assert_eq!(store.find("key"), Some(kept));
        let elsewhere = SegmentStore::new(dir.path().to_path_buf(), "mp4", "Gpu Rgba");
        assert_eq!(elsewhere.find("key"), None, "another renderer has its own segments");
    }

    #[test]
    fn a_segment_whose_file_changed_during_the_render_is_not_kept() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (store, read, encoded) = store_in(dir.path());
        let reads = Reads::default();
        reads.note(&read);
        std::fs::write(&read, "changed while rendering").expect("writes the file");
        assert_eq!(store.store("key", &encoded, &[reads], false).expect("no error"), None);
        assert!(encoded.is_file() && store.find("key").is_none());
    }

    #[test]
    fn hash_file_matches_blake3_hash_for_small_and_large_files() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let small = dir.path().join("small.bin");
        let small_bytes: Vec<u8> = (0..1024u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&small, &small_bytes).expect("writes small file");
        assert_eq!(hash_file(&small).expect("hashes small"), *blake3::hash(&small_bytes).as_bytes());

        let large = dir.path().join("large.bin");
        let large_len = (MMAP_HASH_THRESHOLD as usize) * 2 + 13;
        let large_bytes: Vec<u8> = (0..large_len).map(|i| (i % 251) as u8).collect();
        std::fs::write(&large, &large_bytes).expect("writes large file");
        assert_eq!(hash_file(&large).expect("hashes large"), *blake3::hash(&large_bytes).as_bytes());
    }
}
