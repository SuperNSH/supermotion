use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use nsh_media::{EFFECTS_VERSION, Effects, SFX, Sfx, effected_wav};
use nsh_render::decode_data_uri;
use nsh_scene::{DisplayItem, DisplayList};

use crate::{Error, assets::AssetResolver, remote, suggest::nearest};

static FILES: Mutex<BTreeMap<(PathBuf, String), PathBuf>> = Mutex::new(BTreeMap::new());

const HEAD_BYTES: usize = 16;

pub(crate) fn data_uri_file(uri: &str) -> Result<PathBuf, String> {
    let key = blake3::hash(uri.as_bytes()).to_hex().to_string();
    made_once(key, |stem| {
        let bytes = decode_data_uri(uri)?;
        let content_type = uri.strip_prefix("data:").and_then(|rest| rest.split([';', ',']).next());
        let head = &bytes[..bytes.len().min(HEAD_BYTES)];
        let path = stem.with_extension(remote::extension(head, "", content_type));
        publish(&path, |file| file.write_all(&bytes).map_err(|error| error.to_string()))?;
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

pub(crate) fn sfx_file(src: &str) -> Result<PathBuf, String> {
    made_once(blake3::hash(src.as_bytes()).to_hex().to_string(), |stem| {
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
        let wav = sfx_wav(name, seed, seconds)?;
        let path = stem.with_extension("wav");
        // why: the segment cache stamps a file's modification time, so an unchanged sound is left alone.
        if std::fs::read(&path).ok().as_ref() != Some(&wav) {
            publish(&path, |file| file.write_all(&wav).map_err(|error| error.to_string()))?;
        }
        Ok(path)
    })
}

pub(crate) fn sfx_wav(name: &str, seed: &str, seconds: Option<&str>) -> Result<Vec<u8>, String> {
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
    let extension = name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase());
    matches!(extension.as_deref(), Some("avif" | "heic" | "heif"))
}

fn is_heif(bytes: &[u8]) -> bool {
    matches!(remote::sniff(bytes), Some("avif" | "heic"))
}

fn still_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
    let extension = remote::sniff(bytes).unwrap_or("heic");
    let key = blake3::hash(bytes).to_hex().to_string();
    let source = made_once(key, |stem| {
        let path = stem.with_extension(extension);
        publish(&path, |file| file.write_all(bytes).map_err(|error| error.to_string()))?;
        Ok(path)
    })?;
    still_from_file(&source)
}

fn still_from_file(path: &Path) -> Result<PathBuf, String> {
    let failed = |error: String| format!("image {}: {error}", path.display());
    let metadata = std::fs::metadata(path).map_err(|error| failed(error.to_string()))?;
    let modified = metadata.modified().ok().and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
    let stamp = format!("{}\n{}\n{:?}", path.display(), metadata.len(), modified);
    made_once(blake3::hash(stamp.as_bytes()).to_hex().to_string(), |stem| {
        let png = stem.with_extension("png");
        publish(&png, |file| {
            nsh_media::convert_still(path, file.path()).map_err(|error| failed(error.to_string()))?;
            let mut signature = [0; 8];
            std::fs::File::open(file.path())
                .and_then(|mut made| made.read_exact(&mut signature))
                .map_err(|error| failed(error.to_string()))
        })?;
        Ok(png)
    })
}

fn made_once(key: String, make: impl FnOnce(&Path) -> Result<PathBuf, String>) -> Result<PathBuf, String> {
    let directory = remote::media_directory()?;
    let memo = (directory.clone(), key);
    let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(path) = files.get(&memo).filter(|path| path.is_file()) {
        return Ok(path.clone());
    }
    std::fs::create_dir_all(&directory).map_err(|error| format!("creating {}: {error}", directory.display()))?;
    let path = make(&directory.join(&memo.1))?;
    files.insert(memo, path.clone());
    Ok(path)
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
    use super::*;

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
}
