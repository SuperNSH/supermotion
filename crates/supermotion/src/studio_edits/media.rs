use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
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

#[derive(Default)]
struct ImageFiles {
    root: Option<PathBuf>,
    files: BTreeMap<String, Arc<CachedImage>>,
}

pub struct ImageCache(Mutex<ImageFiles>);

impl Default for ImageCache {
    fn default() -> Self {
        Self::new(Path::new("."))
    }
}

impl ImageCache {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = std::fs::canonicalize(root.as_ref()).unwrap_or_else(|_| root.as_ref().to_path_buf());
        Self(Mutex::new(ImageFiles { root: Some(root), files: BTreeMap::new() }))
    }

    pub fn load(&self, src: &str) -> Result<Arc<CachedImage>, String> {
        let mut files = lock(&self.0);
        let (path, stamp) = locate(&files.root, src, MediaKind::Image)?;
        if let Some(cached) = files.files.get(src).filter(|cached| cached.stamp == stamp) {
            return Ok(cached.clone());
        }
        let bytes = std::fs::read(&path).map_err(|error| format!("{src}: {error}"))?;
        let size = image_size(&bytes).map(|size| (size.width.0.max(0) as u32, size.height.0.max(0) as u32));
        let image = Arc::new(CachedImage { bytes: bytes.into(), size, stamp });
        files.files.insert(src.to_owned(), image.clone());
        Ok(image)
    }

    pub fn exists(&self, src: &str) -> Result<(), String> {
        self.holds(src, MediaKind::Image)
    }

    fn holds(&self, src: &str, kind: MediaKind) -> Result<(), String> {
        locate(&lock(&self.0).root, src, kind).map(|_| ())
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
