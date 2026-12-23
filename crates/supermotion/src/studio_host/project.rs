use std::{
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use super::{
    cache::temporary_beside,
    protocol::{BAD_REQUEST, HostError, NOT_FOUND, OUTSIDE_PROJECT, Ticket, UNSUPPORTED},
};

const SKIPPED: [&str; 4] = ["node_modules", "target", "out", "dist"];
const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 5000;
pub(super) const MAX_CAPTION_BYTES: u64 = 8 * 1024 * 1024;
const COPY_CHUNK: usize = 1 << 20;
const MAX_NAME_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Image,
    Video,
    Audio,
    Captions,
    Font,
}

impl Kind {
    pub(super) fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => Self::Image,
            "mp4" | "mov" | "m4v" | "webm" | "mkv" => Self::Video,
            "wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus" => Self::Audio,
            "srt" | "vtt" => Self::Captions,
            "ttf" | "otf" | "ttc" => Self::Font,
            _ => return None,
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Captions => "captions",
            Self::Font => "font",
        }
    }
}

pub(super) fn kind_of_file(path: &Path) -> Option<Kind> {
    Kind::of(path).or_else(|| is_transcript(path).then_some(Kind::Captions))
}

fn is_transcript(path: &Path) -> bool {
    if !path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("json")) {
        return false;
    }
    if !fs::metadata(path).is_ok_and(|metadata| metadata.len() <= MAX_CAPTION_BYTES) {
        return false;
    }
    let text = fs::read_to_string(path).unwrap_or_default();
    let has = |key: &str| text.contains(&format!("\"{key}\""));
    has("start") && has("end") && (has("segments") || has("words"))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct Identity {
    pub(super) path: PathBuf,
    bytes: u64,
    modified_ns: u128,
}

impl Identity {
    pub(super) fn of(path: &Path) -> Result<Self, HostError> {
        let metadata = fs::metadata(path).map_err(|error| HostError::io(path.display(), error))?;
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        let modified_ns = modified.duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        Ok(Self { path: path.to_path_buf(), bytes: metadata.len(), modified_ns })
    }

    pub(super) fn key(&self, what: &str) -> String {
        let text = format!("{}\0{}\0{}\0{what}", self.path.display(), self.bytes, self.modified_ns);
        blake3::hash(text.as_bytes()).to_hex()[..32].to_owned()
    }
}

#[derive(Clone)]
pub(super) struct Project {
    pub(super) root: PathBuf,
}

impl Project {
    pub(super) fn file(&self, requested: &str) -> Result<PathBuf, HostError> {
        let outside = || {
            HostError::new(OUTSIDE_PROJECT, format!("{requested:?} is not a file path inside {}", self.root.display()))
        };
        let mut joined = self.root.clone();
        for component in Path::new(requested).components() {
            match component {
                Component::Normal(part) if part.eq_ignore_ascii_case(".git") => return Err(outside()),
                Component::Normal(part) => joined.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(outside()),
            }
        }
        let real = joined
            .canonicalize()
            .map_err(|_| HostError::new(NOT_FOUND, format!("{requested} is not in the project")))?;
        if !real.starts_with(&self.root) {
            return Err(outside());
        }
        if !real.is_file() {
            return Err(HostError::new(NOT_FOUND, format!("{requested} is not a file")));
        }
        Ok(real)
    }

    pub(super) fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    pub(super) fn list_media(&self, ticket: &Ticket) -> Result<Value, HostError> {
        let mut files = Vec::new();
        let mut directories = vec![(self.root.clone(), 0)];
        while let Some((directory, depth)) = directories.pop() {
            ticket.ensure_running()?;
            for entry in fs::read_dir(&directory).into_iter().flatten().flatten() {
                let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else { continue };
                if name.starts_with('.') || kind.is_symlink() {
                    continue;
                }
                let path = entry.path();
                if kind.is_dir() {
                    if depth < MAX_DEPTH && !SKIPPED.contains(&name.as_str()) {
                        directories.push((path, depth + 1));
                    }
                } else if let (Some(media), Ok(metadata)) = (kind_of_file(&path), entry.metadata()) {
                    let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
                    files.push((self.relative(&path), media, metadata.len(), milliseconds(modified)));
                }
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files.truncate(MAX_FILES);
        let files: Vec<Value> = files
            .into_iter()
            .map(|(path, kind, bytes, modified)| {
                json!({ "path": path, "kind": kind.name(), "bytes": bytes, "modified": modified })
            })
            .collect();
        Ok(json!({ "files": files }))
    }

    pub(super) fn import(&self, ticket: &Ticket, name: Option<&str>, source: &str) -> Result<PathBuf, HostError> {
        let source = Path::new(source);
        if !source.is_absolute() {
            return Err(HostError::bad("source must be an absolute path"));
        }
        let source = source.canonicalize().map_err(|error| HostError::io(source.display(), error))?;
        let metadata = fs::metadata(&source).map_err(|error| HostError::io(source.display(), error))?;
        if !metadata.is_file() {
            return Err(HostError::new(UNSUPPORTED, format!("{} is not a file", source.display())));
        }
        if kind_of_file(&source).is_none() {
            let message = format!("{} is not an image, video, sound, caption or font file", source.display());
            return Err(HostError::new(UNSUPPORTED, message));
        }
        if let Ok(inside) = source.strip_prefix(&self.root) {
            if inside
                .components()
                .any(|part| matches!(part, Component::Normal(name) if name.eq_ignore_ascii_case(".git")))
            {
                return Err(HostError::new(
                    OUTSIDE_PROJECT,
                    format!("{} is not a media path inside {}", source.display(), self.root.display()),
                ));
            }
            return Ok(source);
        }
        let own_name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (stem, extension) = import_name(name.unwrap_or(&own_name), &source)?;
        self.place(&stem, &extension, |target| copy(ticket, &source, target, metadata.len()))
    }

    pub(super) fn import_parts(&self, ticket: &Ticket, name: &str, parts: &[PathBuf]) -> Result<PathBuf, HostError> {
        let named = Path::new(name);
        if kind_of_file(named).is_none() {
            let message = format!("{name} is not an image, video, sound, caption or font file");
            return Err(HostError::new(UNSUPPORTED, message));
        }
        let (stem, extension) = import_name(name, named)?;
        self.place(&stem, &extension, |target| join(ticket, parts, target))
    }

    fn place(
        &self,
        stem: &str,
        extension: &str,
        fill: impl FnOnce(&Path) -> Result<(), HostError>,
    ) -> Result<PathBuf, HostError> {
        let assets = self.root.join("assets");
        fs::create_dir_all(&assets).map_err(|error| HostError::io("creating assets", error))?;
        let assets = assets.canonicalize().map_err(|error| HostError::io("opening assets", error))?;
        if !assets.starts_with(&self.root) {
            return Err(HostError::new(OUTSIDE_PROJECT, "assets is a link out of the project"));
        }
        let temporary = Discarded(temporary_beside(&assets.join(format!("{stem}.{extension}"))));
        fill(&temporary.0)?;
        settle(&temporary.0, &assets, stem, extension)
    }
}

struct Discarded(PathBuf);

impl Drop for Discarded {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn milliseconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn import_name(name: &str, source: &Path) -> Result<(String, String), HostError> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let extension = source.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let stem = match base.rsplit_once('.') {
        Some((stem, given)) if given.eq_ignore_ascii_case(&extension) => stem,
        _ => base,
    };
    let kept: String = stem
        .chars()
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c })
        .take(MAX_NAME_CHARS)
        .collect();
    let kept = kept.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if kept.is_empty() {
        return Err(HostError::new(BAD_REQUEST, format!("{name:?} is not a file name")));
    }
    Ok((kept, extension))
}

fn settle(temporary: &Path, directory: &Path, stem: &str, extension: &str) -> Result<PathBuf, HostError> {
    for number in 1u32.. {
        let name = if number == 1 { format!("{stem}.{extension}") } else { format!("{stem}-{number}.{extension}") };
        let target = directory.join(name);
        let placed = match fs::hard_link(temporary, &target) {
            // why: exFAT and some network shares have no hard links, so there the name is claimed and renamed over.
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                fs::File::create_new(&target).and_then(|_| fs::rename(temporary, &target))
            }
            linked => linked,
        };
        match placed {
            Ok(()) => return Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(HostError::io(format!("writing {}", target.display()), error)),
        }
    }
    Err(HostError::bad(format!("no free name for {stem}.{extension}")))
}

#[cfg(target_os = "macos")]
fn clones(source: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let device = |path: Option<&Path>| path.and_then(|path| fs::metadata(path).ok()).map(|metadata| metadata.dev());
    // why: std::fs::copy clones on APFS, which is instant for a file of any size, but only within one volume.
    device(Some(source)) == device(target.parent()) && fs::copy(source, target).is_ok()
}

#[cfg(not(target_os = "macos"))]
fn clones(_source: &Path, _target: &Path) -> bool {
    false
}

fn copy(ticket: &Ticket, source: &Path, target: &Path, total: u64) -> Result<(), HostError> {
    if clones(source, target) {
        return Ok(());
    }
    let reading = |error| HostError::io(format!("reading {}", source.display()), error);
    let writing = |error| HostError::io(format!("writing {}", target.display()), error);
    let mut from = fs::File::open(source).map_err(reading)?;
    let mut to = fs::File::create(target).map_err(writing)?;
    let mut chunk = vec![0; COPY_CHUNK];
    let mut done = 0;
    loop {
        ticket.ensure_running()?;
        let read = from.read(&mut chunk).map_err(reading)?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&chunk[..read]).map_err(writing)?;
        done += read as u64;
        ticket.progress(done, total.max(done));
    }
}

fn join(ticket: &Ticket, parts: &[PathBuf], target: &Path) -> Result<(), HostError> {
    let writing = |error| HostError::io(format!("writing {}", target.display()), error);
    let mut to = fs::File::create(target).map_err(writing)?;
    for (done, part) in parts.iter().enumerate() {
        ticket.ensure_running()?;
        let mut from = fs::File::open(part).map_err(|error| HostError::io(part.display(), error))?;
        std::io::copy(&mut from, &mut to).map_err(writing)?;
        ticket.progress(done as u64 + 1, parts.len() as u64);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_name_keeps_the_sources_extension_and_loses_its_path() {
        let source = Path::new("/x/Holiday.MOV");
        let name = |name: &str| import_name(name, source).map(|(stem, extension)| format!("{stem}.{extension}")).ok();
        assert_eq!(name("Holiday.MOV").as_deref(), Some("Holiday.mov"));
        assert_eq!(name("../../etc/pass:wd").as_deref(), Some("pass-wd.mov"));
        assert_eq!(name("a.b.txt").as_deref(), Some("a.b.txt.mov"));
        assert_eq!(name("...").as_deref(), None);
        assert_eq!(name("東京 1.mov").as_deref(), Some("東京 1.mov"));
    }

    #[test]
    fn a_transcript_is_told_from_other_json() {
        let dir = tempfile::tempdir().unwrap();
        let kind = |name: &str, text: &str| {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            kind_of_file(&path)
        };
        assert_eq!(kind("w.json", r#"{"segments":[{"start":0,"end":1,"text":"a"}]}"#), Some(Kind::Captions));
        assert_eq!(kind("e.json", r#"{"words":[{"text":"a","start":0,"end":1}]}"#), Some(Kind::Captions));
        let long = "word ".repeat(4000);
        let late = format!(r#"{{"text":"{long}","words":[{{"text":"a","start":0,"end":1}}]}}"#);
        assert_eq!(kind("long.json", &late), Some(Kind::Captions), "the words come after the whole text");
        assert_eq!(kind("package.json", r#"{"words":["a"]}"#), None);
        assert_eq!(kind("notes.txt", "words"), None);
    }

    #[test]
    fn a_path_stays_inside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("app/.git")).unwrap();
        fs::write(root.join("app/a.png"), "a").unwrap();
        fs::write(root.join("app/.git/config"), "a").unwrap();
        fs::write(root.join("secret.png"), "a").unwrap();
        let project = Project { root: root.join("app") };
        assert_eq!(project.file("./a.png").unwrap(), root.join("app/a.png"));
        for bad in ["../secret.png", ".git/config", "missing.png", ".", root.join("secret.png").to_str().unwrap()] {
            assert!(project.file(bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secret.png"), root.join("app/link.png")).unwrap();
            assert!(project.file("link.png").is_err(), "a link out of the project is refused");
        }
    }
}
