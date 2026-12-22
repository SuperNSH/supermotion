use std::{cell::Cell, collections::BTreeMap, io::Read as _};

use flate2::{Crc, read::DeflateDecoder};
use serde_json::Value;

const MAX_ENTRIES: usize = 4096;
const MAX_FILE_BYTES: u64 = 64 << 20;
const MAX_TOTAL_BYTES: u64 = 256 << 20;
const END_RECORD: [u8; 4] = *b"PK\x05\x06";
const CENTRAL_RECORD: [u8; 4] = *b"PK\x01\x02";
const LOCAL_RECORD: [u8; 4] = *b"PK\x03\x04";
const END_BYTES: usize = 22;
const CENTRAL_BYTES: usize = 46;
const LOCAL_BYTES: usize = 30;
const MAX_COMMENT_BYTES: usize = 0xffff;
const ZIP64_MARK: u32 = u32::MAX;
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const ENCRYPTED: u16 = 1;

struct Entry {
    header: usize,
    packed: usize,
    size: u64,
    method: u16,
    crc: u32,
}

pub(super) struct Archive<'a> {
    bytes: &'a [u8],
    entries: BTreeMap<String, Entry>,
    unpacked: Cell<u64>,
}

fn short(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn long(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn is_safe(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains(['\\', '\0', ':'])
        && name.split('/').all(|part| part != ".." && part != ".")
}

pub(super) fn is_archive(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK")
}

impl<'a> Archive<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let broken = || "Lottie: the .lottie file is not a readable zip archive".to_owned();
        let last = bytes.len().checked_sub(END_BYTES).ok_or_else(broken)?;
        let first = last.saturating_sub(MAX_COMMENT_BYTES);
        let end = (first..=last).rev().find(|at| bytes[*at..].starts_with(&END_RECORD)).ok_or_else(broken)?;
        let count = usize::from(short(bytes, end + 10));
        if count > MAX_ENTRIES {
            return Err(format!("Lottie: the .lottie file has {count} entries, over the limit of {MAX_ENTRIES}"));
        }
        let mut at = long(bytes, end + 16) as usize;
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let record = bytes.get(at..at.saturating_add(CENTRAL_BYTES)).ok_or_else(broken)?;
            if !record.starts_with(&CENTRAL_RECORD) {
                return Err(broken());
            }
            let name_end = at + CENTRAL_BYTES + usize::from(short(record, 28));
            let name = bytes.get(at + CENTRAL_BYTES..name_end).ok_or_else(broken)?;
            let name = std::str::from_utf8(name).map_err(|_| broken())?.to_owned();
            at = name_end + usize::from(short(record, 30)) + usize::from(short(record, 32));
            if name.ends_with('/') {
                continue;
            }
            if !is_safe(&name) {
                return Err(format!("Lottie: the .lottie file has an entry with an unsafe name: {name:?}"));
            }
            let (packed, size) = (long(record, 20), long(record, 24));
            if packed == ZIP64_MARK || size == ZIP64_MARK {
                return Err("Lottie: the .lottie file is a zip64 archive, which is not supported".to_owned());
            }
            if short(record, 8) & ENCRYPTED != 0 {
                return Err(format!("Lottie: {name} in the .lottie file is encrypted, which is not supported"));
            }
            let entry = Entry {
                header: long(record, 42) as usize,
                packed: packed as usize,
                size: u64::from(size),
                method: short(record, 10),
                crc: long(record, 16),
            };
            if entries.insert(name.clone(), entry).is_some() {
                return Err(format!("Lottie: the .lottie file has {name} twice"));
            }
        }
        Ok(Self { bytes, entries, unpacked: Cell::new(0) })
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub(super) fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let entry = self.entries.get(name).ok_or_else(|| format!("the .lottie file has no {name}"))?;
        let broken = || format!("{name} in the .lottie file is damaged");
        if entry.size > MAX_FILE_BYTES {
            return Err(format!("{name} unpacks to {} bytes, over the limit of {MAX_FILE_BYTES}", entry.size));
        }
        let total = self.unpacked.get() + entry.size;
        if total > MAX_TOTAL_BYTES {
            return Err(format!("the .lottie file unpacks to more than {MAX_TOTAL_BYTES} bytes"));
        }
        self.unpacked.set(total);
        let local = self.bytes.get(entry.header..entry.header.saturating_add(LOCAL_BYTES)).ok_or_else(broken)?;
        if !local.starts_with(&LOCAL_RECORD) {
            return Err(broken());
        }
        let start = entry.header + LOCAL_BYTES + usize::from(short(local, 26)) + usize::from(short(local, 28));
        let packed = self.bytes.get(start..start.saturating_add(entry.packed)).ok_or_else(broken)?;
        let mut out = Vec::new();
        match entry.method {
            STORED => out.extend_from_slice(packed),
            DEFLATED => {
                let limit = entry.size + 1;
                DeflateDecoder::new(packed).take(limit).read_to_end(&mut out).map_err(|_| broken())?;
            }
            other => return Err(format!("{name} is packed with zip method {other}, which is not supported")),
        }
        let mut crc = Crc::new();
        crc.update(&out);
        if out.len() as u64 != entry.size || crc.sum() != entry.crc {
            return Err(broken());
        }
        Ok(out)
    }

    pub(super) fn json(&self, name: &str) -> Result<Value, String> {
        let bytes = self.read(name).map_err(|error| format!("Lottie: {error}"))?;
        serde_json::from_slice(&bytes)
            .map_err(|error| format!("Lottie: {name} in the .lottie file is not valid JSON: {error}"))
    }
}

pub(super) struct Bundle<'a> {
    pub(super) archive: Archive<'a>,
    animations: Vec<Listed>,
    pub(super) themes: Vec<String>,
    initial: Option<String>,
}

struct Listed {
    id: String,
    initial_theme: Option<String>,
}

fn ids_of(manifest: &Value, key: &str) -> Vec<String> {
    let list = manifest.get(key).and_then(Value::as_array).into_iter().flatten();
    list.filter_map(|entry| entry.get("id").and_then(Value::as_str)).map(str::to_owned).collect()
}

impl<'a> Bundle<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let archive = Archive::open(bytes)?;
        let manifest = archive.json("manifest.json")?;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let list = manifest.get("animations").and_then(Value::as_array).into_iter().flatten();
        let animations: Vec<Listed> = list
            .filter_map(|entry| {
                Some(Listed { id: text(entry.get("id"))?, initial_theme: text(entry.get("initialTheme")) })
            })
            .collect();
        if animations.is_empty() {
            return Err("Lottie: the .lottie file lists no animations".to_owned());
        }
        let initial = manifest.get("initial").and_then(|initial| initial.get("animation"));
        let initial = text(initial.or_else(|| manifest.get("activeAnimationId")));
        Ok(Self { archive, animations, themes: ids_of(&manifest, "themes"), initial })
    }

    pub(super) fn animation_ids(&self) -> Vec<String> {
        self.animations.iter().map(|listed| listed.id.clone()).collect()
    }

    fn listed(&self, wanted: Option<&str>) -> Result<&Listed, String> {
        let initial = self.initial.as_deref().filter(|id| self.animations.iter().any(|listed| listed.id == **id));
        let Some(wanted) = wanted.or(initial) else {
            return Ok(&self.animations[0]);
        };
        self.animations.iter().find(|listed| listed.id == wanted).ok_or_else(|| {
            let known = self.animation_ids().join(", ");
            format!("Lottie: the .lottie file has no animation {wanted:?}; it has {known}")
        })
    }

    pub(super) fn animation(&self, wanted: Option<&str>) -> Result<(String, Value), String> {
        let id = &self.listed(wanted)?.id;
        let paths = [format!("a/{id}.json"), format!("animations/{id}.json")];
        let path = paths.iter().find(|path| self.archive.has(path)).unwrap_or(&paths[0]);
        Ok((id.clone(), self.archive.json(path)?))
    }

    pub(super) fn initial_theme(&self, animation: &str) -> Option<&str> {
        self.animations.iter().find(|listed| listed.id == animation)?.initial_theme.as_deref()
    }

    pub(super) fn theme(&self, id: &str) -> Result<Value, String> {
        if !self.themes.iter().any(|known| known == id) {
            let known = if self.themes.is_empty() { "none".to_owned() } else { self.themes.join(", ") };
            return Err(format!("Lottie: the .lottie file has no theme {id:?}; it has {known}"));
        }
        if self.archive.has(&format!("themes/{id}.lss")) {
            return Err(format!("Lottie: theme {id:?} is an LSS style sheet, which is not supported"));
        }
        self.archive.json(&format!("t/{id}.json"))
    }

    pub(super) fn asset(&self, folder: &str, name: &str) -> Result<Vec<u8>, String> {
        let bare = name.rsplit('/').next().unwrap_or(name);
        let joined = super::parse::join_path(&[folder, name]);
        let joined = joined.trim_start_matches('/');
        let places = [
            joined.to_owned(),
            format!("i/{bare}"),
            format!("images/{bare}"),
            format!("f/{bare}"),
            format!("fonts/{bare}"),
        ];
        let place = places.iter().find(|place| self.archive.has(place));
        self.archive.read(place.ok_or_else(|| format!("the .lottie file has no {bare}"))?)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write as _;

    use flate2::{Compression, write::DeflateEncoder};

    use super::*;

    pub(crate) fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        zip_with_sizes(files, |size| size)
    }

    fn zip_with_sizes(files: &[(&str, &[u8])], claimed: impl Fn(u32) -> u32) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, content) in files {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(content).unwrap();
            let packed = encoder.finish().unwrap();
            let mut crc = Crc::new();
            crc.update(content);
            let header = out.len() as u32;
            let mut shared = Vec::new();
            shared.extend([20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
            shared.extend(crc.sum().to_le_bytes());
            shared.extend((packed.len() as u32).to_le_bytes());
            shared.extend(claimed(content.len() as u32).to_le_bytes());
            shared.extend((name.len() as u16).to_le_bytes());
            shared.extend([0, 0]);
            out.extend(LOCAL_RECORD);
            out.extend(&shared);
            out.extend(name.as_bytes());
            out.extend(packed);
            central.extend(CENTRAL_RECORD);
            central.extend([20, 0]);
            central.extend(&shared);
            central.extend([0; 10]);
            central.extend(header.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let (start, count) = (out.len() as u32, files.len() as u16);
        out.extend(&central);
        out.extend(END_RECORD);
        out.extend([0; 4]);
        out.extend(count.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn a_file_comes_back_as_it_was_packed() {
        let bytes = zip(&[("manifest.json", b"{}"), ("i/dot.png", &[7; 5000])]);
        let archive = Archive::open(&bytes).unwrap();
        assert_eq!(archive.read("i/dot.png").unwrap(), [7; 5000]);
        assert!(archive.read("i/none.png").unwrap_err().contains("i/none.png"));
    }

    #[test]
    fn a_file_that_unpacks_past_its_stated_size_is_refused() {
        let bytes = zip_with_sizes(&[("a/big.json", &[b' '; 100_000])], |_| 10);
        assert!(Archive::open(&bytes).unwrap().read("a/big.json").unwrap_err().contains("damaged"));
    }

    #[test]
    fn a_file_over_the_size_limit_is_refused_before_it_is_unpacked() {
        let bytes = zip_with_sizes(&[("a/big.json", b"{}")], |_| MAX_FILE_BYTES as u32 + 1);
        assert!(Archive::open(&bytes).unwrap().read("a/big.json").unwrap_err().contains("over the limit"));
    }

    #[test]
    fn names_that_leave_the_archive_are_refused() {
        for name in ["../secret", "/etc/hosts", "a/../../b", "c:\\x"] {
            let bytes = zip(&[(name, b"x")]);
            assert!(Archive::open(&bytes).err().unwrap().contains("unsafe"), "{name}");
        }
    }

    #[test]
    fn a_cut_archive_is_an_error() {
        let bytes = zip(&[("manifest.json", b"{}"), ("a/one.json", b"{}")]);
        for length in 0..bytes.len() {
            assert!(Archive::open(&bytes[..length]).is_err());
        }
    }

    #[test]
    fn the_named_the_initial_and_the_first_animation_can_be_opened() {
        let manifest = br#"{"version":"2","animations":[{"id":"one"},{"id":"two"}],"initial":{"animation":"two"}}"#;
        let bytes = zip(&[("manifest.json", manifest), ("a/one.json", b"1"), ("a/two.json", b"2")]);
        let bundle = Bundle::open(&bytes).unwrap();
        assert_eq!(bundle.animation(None).unwrap(), ("two".to_owned(), Value::from(2)));
        assert_eq!(bundle.animation(Some("one")).unwrap().1, Value::from(1));
        let error = bundle.animation(Some("three")).unwrap_err();
        assert!(error.contains("three") && error.contains("one, two"), "{error}");
    }

    #[test]
    fn version_one_archives_keep_their_own_folders() {
        let bytes = zip(&[
            ("manifest.json", br#"{"animations":[{"id":"x"}]}"#),
            ("animations/x.json", b"3"),
            ("images/a.png", b"p"),
        ]);
        let bundle = Bundle::open(&bytes).unwrap();
        assert_eq!(bundle.animation(None).unwrap().1, Value::from(3));
        assert_eq!(bundle.asset("images/", "a.png").unwrap(), b"p");
        assert_eq!(bundle.asset("/images/", "a.png").unwrap(), b"p");
    }
}
