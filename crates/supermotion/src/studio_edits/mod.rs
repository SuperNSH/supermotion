mod easing;
mod eval;
mod export;
#[cfg(test)]
mod format2_tests;
mod media;
mod model;
mod paint;
mod parse;
mod sound;
mod stage;
#[cfg(test)]
mod tests;
mod text;
mod tree;
mod write;

use std::path::{Path, PathBuf};

pub use easing::{Bezier, Easing, ease};
pub use eval::{Clip, Placed, badge_size, measured, place, sample, sample_color, transition_progress};
pub use export::{component_names, to_tsx};
pub use media::{CachedImage, ImageCache, MissingImage, check_images, missing_images};
pub use model::*;
pub(crate) use paint::{View, stepped_with};
pub use paint::{composite, overlay};
pub(crate) use stage::{
    ChosenDocument, Stage, StageParts, StageSetup, props_over_studio, studio_sounds, studio_tracks,
};

pub const MAX_LAYERS: usize = 1024;
pub const MAX_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_UNDO: usize = 100;
pub const SIDECAR_FORMAT: u64 = 1;
pub const LATEST_SIDECAR_FORMAT: u64 = 2;
pub const MAX_KEYFRAMES: usize = 512;
pub const MAX_TRANSITION: u32 = 240;
pub const DEFAULT_TRANSITION: u32 = 12;
pub const MAX_HIDDEN: usize = 16;
pub const MAX_MARKER_LABEL: usize = 120;

const FAMILIES: [&str; 5] = ["Inter", "Space Grotesk", "Newsreader", "Oswald", "JetBrains Mono"];
// why: nsh-render embeds these faces privately, so the preview serves the same files by path and keeps one copy.
const BUNDLED_FONTS: [(&str, &[u8]); 5] = [
    ("Inter", include_bytes!("../../../nsh-render/fonts/Inter-Regular.ttf")),
    ("JetBrains Mono", include_bytes!("../../../nsh-render/fonts/JetBrainsMono-400.ttf")),
    ("Newsreader", include_bytes!("../../../nsh-render/fonts/Newsreader-400.ttf")),
    ("Oswald", include_bytes!("../../../nsh-render/fonts/Oswald-700.ttf")),
    ("Space Grotesk", include_bytes!("../../../nsh-render/fonts/SpaceGrotesk-500.ttf")),
];

pub fn valid_layer_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

pub fn parse_hide(query: &str) -> Option<Vec<String>> {
    let Some(list) = query_value(query, "hide") else { return Some(Vec::new()) };
    if list.is_empty() {
        return Some(Vec::new());
    }
    let mut ids: Vec<String> = list.split(',').map(str::to_owned).collect();
    if ids.len() > MAX_HIDDEN || ids.iter().any(|id| !valid_layer_id(id)) {
        return None;
    }
    ids.sort();
    ids.dedup();
    Some(ids)
}

fn query_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.split_once('=').filter(|(key, _)| *key == name).map(|(_, value)| value))
}

pub fn fonts() -> Vec<&'static str> {
    let mut families = FAMILIES.to_vec();
    families.sort_unstable();
    families
}

pub fn bundled_font(family: &str) -> Option<&'static [u8]> {
    BUNDLED_FONTS.iter().find(|(name, _)| *name == family).map(|(_, bytes)| *bytes)
}

pub fn project_root(entry: &Path) -> PathBuf {
    let directory = if entry.is_dir() {
        entry
    } else {
        entry.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."))
    };
    directory.canonicalize().unwrap_or_else(|_| directory.to_path_buf())
}

pub fn sidecar_path(entry: &Path) -> Result<std::path::PathBuf, crate::Error> {
    let entry = crate::bundle::resolve_entry(entry)?;
    let stem = entry.file_stem().and_then(|stem| stem.to_str()).unwrap_or("index");
    Ok(entry.with_file_name(format!("{stem}.studio.json")))
}
