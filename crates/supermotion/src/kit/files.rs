use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::Kit;
use crate::assets::AssetResolver;

const MAX_TEXT_BYTES: usize = 32 << 20;
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    if name == "read-csv" {
        return Some(read_csv(args, kit));
    }
    let (call, gzip_only) = match name {
        "read-gzip-text" => ("readGzipText", true),
        "read-text-file" => ("useTextFile", false),
        _ => return None,
    };
    Some(read_text(call, args, kit, gzip_only).map(|(_, text)| Value::String(text)))
}

fn read_csv(args: &Value, kit: &Kit) -> Result<Value, String> {
    let (src, text) = read_text("useCsv", args, kit, false)?;
    let rows =
        crate::batch::csv_rows(text.trim_start_matches('\u{feff}'), Path::new(&src)).map_err(|error| match error {
            crate::Error::Invalid(message) => format!("useCsv: {message}"),
            other => format!("useCsv: {other}"),
        })?;
    Ok(Value::Array(rows))
}

pub(super) fn read_text(call: &str, args: &Value, kit: &Kit, gzip_only: bool) -> Result<(String, String), String> {
    let src = args["src"]
        .as_str()
        .or_else(|| args["path"].as_str())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{call} needs a non-empty `src`"))?;
    let path = resolve_confined(call, src, &kit.assets)?;
    let bytes = read_bytes(call, src, &path, gzip_only)?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{call} {src:?}: the file is not UTF-8 text"))?;
    Ok((src.to_owned(), text))
}

fn resolve_confined(call: &str, src: &str, assets: &AssetResolver) -> Result<PathBuf, String> {
    let lower = src.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("data:") {
        return Err(format!("{call} {src:?}: remote and data URIs are not supported"));
    }
    if let Some(rest) = src.strip_prefix("asset:/") {
        let rest = rest.trim_start_matches('/');
        if let Some(registered) = assets.files().get(rest) {
            return verify_file(call, src, registered.clone());
        }
        return confine_under_root(call, src, assets.root(), assets.root().join(rest));
    }
    let candidate = if Path::new(src).is_absolute() { PathBuf::from(src) } else { assets.root().join(src) };
    confine_under_root(call, src, assets.root(), candidate)
}

fn confine_under_root(call: &str, src: &str, root: &Path, candidate: PathBuf) -> Result<PathBuf, String> {
    let outside = || format!("{call} {src:?}: outside the app directory");
    let canonical_root =
        root.canonicalize().map_err(|error| format!("{call}: asset root {}: {error}", root.display()))?;
    let canonical_path = candidate
        .canonicalize()
        .map_err(|error| if has_parent_escape(src) { outside() } else { format!("{call} {src:?}: {error}") })?;
    if !canonical_path.starts_with(&canonical_root) {
        return Err(outside());
    }
    verify_file(call, src, canonical_path)
}

fn has_parent_escape(src: &str) -> bool {
    Path::new(src).components().any(|component| matches!(component, std::path::Component::ParentDir))
}

fn verify_file(call: &str, src: &str, path: PathBuf) -> Result<PathBuf, String> {
    let metadata = std::fs::metadata(&path).map_err(|error| format!("{call} {src:?}: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{call} {src:?}: {} is not a file", path.display()));
    }
    Ok(path)
}

fn read_bytes(call: &str, src: &str, path: &Path, gzip_only: bool) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|error| format!("{call} {src:?}: {error}"))?;
    let mut head = Vec::new();
    (&mut file).take(2).read_to_end(&mut head).map_err(|error| format!("{call} {src:?}: {error}"))?;
    let gzipped = head == GZIP_MAGIC;
    if gzip_only && !gzipped {
        return Err(format!("{call} {src:?}: file is not valid gzip data"));
    }
    let whole = head.as_slice().chain(file);
    let limit = MAX_TEXT_BYTES as u64 + 1;
    let mut out = Vec::new();
    if gzipped {
        flate2::read::GzDecoder::new(whole)
            .take(limit)
            .read_to_end(&mut out)
            .map_err(|error| format!("{call} {src:?}: invalid gzip data: {error}"))?;
    } else {
        whole.take(limit).read_to_end(&mut out).map_err(|error| format!("{call} {src:?}: {error}"))?;
    }
    if out.len() > MAX_TEXT_BYTES {
        return Err(format!("{call} {src:?}: the text exceeds the {MAX_TEXT_BYTES} byte limit"));
    }
    Ok(out)
}
