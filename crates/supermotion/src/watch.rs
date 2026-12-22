use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

pub type Entry = (PathBuf, Option<SystemTime>, u64);

pub type Snapshot = Vec<Entry>;

pub fn snapshot(entry: &Path) -> Snapshot {
    let root = entry.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    for dir in crate::runner::watched_crates(entry) {
        walk(&dir, 0, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Snapshot) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if matches!(name.as_ref(), "out" | "target" | "node_modules" | ".git" | ".supermotion") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else { continue };
        if metadata.is_dir() {
            walk(&path, depth + 1, out);
        } else if metadata.is_file() {
            out.push((path, metadata.modified().ok(), metadata.len()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_a_preview_writes_itself_are_not_sources() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let entry = dir.path().join("video.tsx");
        std::fs::write(&entry, "x").unwrap();
        let before = snapshot(&entry);
        for made in [".supermotion/studio/frames", "out", "node_modules/a"] {
            std::fs::create_dir_all(dir.path().join(made)).unwrap();
            std::fs::write(dir.path().join(made).join("file.png"), "x").unwrap();
        }
        assert_eq!(snapshot(&entry), before);
    }
}
