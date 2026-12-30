use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use nsh_core::element::{AssetFile, Registry};
use rustc_hash::FxHashMap;

use crate::{bundle::strip_verbatim, error::Error, remote, segment_cache::Stamp};

#[derive(Clone, Debug, Default)]
pub(crate) struct Reads(Arc<RwLock<FxHashMap<PathBuf, Option<Stamp>>>>);

fn is_clean_absolute(path: &Path) -> bool {
    path.is_absolute() && path.components().all(|component| !matches!(component, Component::CurDir))
}

impl Reads {
    pub(crate) fn note(&self, path: &Path) {
        let clean = is_clean_absolute(path);
        if clean && self.0.read().unwrap_or_else(PoisonError::into_inner).contains_key(path) {
            return;
        }
        let absolute = if clean {
            path.to_path_buf()
        } else {
            let resolved = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            if self.0.read().unwrap_or_else(PoisonError::into_inner).contains_key(&resolved) {
                return;
            }
            resolved
        };
        let stamp = Stamp::of(&absolute);
        let mut reads = self.0.write().unwrap_or_else(PoisonError::into_inner);
        reads.entry(absolute).or_insert(stamp);
    }

    pub(crate) fn list(&self) -> Vec<(PathBuf, Option<Stamp>)> {
        let reads = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let mut list: Vec<(PathBuf, Option<Stamp>)> =
            reads.iter().map(|(path, stamp)| (path.clone(), *stamp)).collect();
        list.sort_by(|(a, _), (b, _)| a.cmp(b));
        list
    }
}

#[derive(Clone, Debug)]
pub struct AssetResolver {
    root: PathBuf,
    files: Arc<BTreeMap<String, PathBuf>>,
    reads: Reads,
}

impl AssetResolver {
    pub fn new(root: impl Into<PathBuf>, ui_sets: &[Registry]) -> Result<Self, Error> {
        Self::from_files(root, ui_sets.iter().flat_map(|set| set.asset_files()))
    }

    pub fn from_files<'a>(
        root: impl Into<PathBuf>,
        files: impl IntoIterator<Item = &'a AssetFile>,
    ) -> Result<Self, Error> {
        let mut map = BTreeMap::new();
        for file in files {
            let Some(source) = file.source else {
                return Err(Error::runner(format!(
                    "the asset {} has no source path: build its crate with nsh-core's declarations feature",
                    file.path()
                )));
            };
            map.insert(file.path().to_owned(), PathBuf::from(source));
        }
        Ok(Self { root: root.into(), files: Arc::new(map), reads: Reads::default() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn files(&self) -> Arc<BTreeMap<String, PathBuf>> {
        Arc::clone(&self.files)
    }

    pub fn file(&self, path: &str) -> PathBuf {
        match self.files.get(path) {
            Some(file) => file.clone(),
            None => self.root.join(path),
        }
    }

    pub(crate) fn note(&self, path: &Path) {
        self.reads.note(path);
    }

    pub(crate) fn reads(&self) -> Reads {
        self.reads.clone()
    }

    pub(crate) fn rooted_at(&self, root: &Path) -> Self {
        Self { root: root.to_path_buf(), files: Arc::default(), reads: self.reads.clone() }
    }

    pub(crate) fn unrecorded(&self) -> Self {
        Self { reads: Reads::default(), ..self.clone() }
    }

    pub(crate) fn source_path(&self, src: &str) -> Option<PathBuf> {
        if src.starts_with("data:") {
            return None;
        }
        if src.starts_with("sfx:") {
            return crate::materialized::sfx_file(src).ok();
        }
        if remote::is_remote(src) {
            return remote::fetch(src).ok();
        }
        Some(strip_verbatim(match src.strip_prefix("asset:/") {
            Some(rest) => self.file(rest.trim_start_matches('/')),
            None => self.root.join(src),
        }))
    }
}

impl nsh_engine::Assets for AssetResolver {
    fn read(&self, uri: &str) -> Result<Vec<u8>, String> {
        let path = uri.strip_prefix("asset:/").ok_or_else(|| format!("not an asset URI: {uri}"))?;
        let file = self.file(path);
        self.note(&file);
        std::fs::read(file).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::element::{AssetFile, AssetKind};
    use nsh_engine::Assets;

    use super::*;

    #[test]
    fn a_ui_set_file_is_read_from_its_source_and_other_paths_from_the_directory() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let source = dir.path().join("build").join("logo.png");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"from the build").unwrap();
        let source: &'static str = Box::leak(source.to_string_lossy().into_owned().into_boxed_str());
        let files = [AssetFile { uri: "asset:/@pkg/logo.png", source: Some(source), kind: AssetKind::Image }];
        let app = dir.path().join("app");
        std::fs::create_dir_all(app.join("@pkg")).unwrap();
        std::fs::write(app.join("@pkg").join("note.txt"), b"from the app").unwrap();

        let resolver = AssetResolver::from_files(&app, &files).expect("resolves");
        assert_eq!(resolver.file("@pkg/logo.png"), PathBuf::from(source));
        assert_eq!(resolver.file("@pkg/note.txt"), app.join("@pkg").join("note.txt"));
        assert_eq!(resolver.read("asset:/@pkg/logo.png").unwrap(), b"from the build");
        assert_eq!(resolver.read("asset:/@pkg/note.txt").unwrap(), b"from the app");
        assert!(resolver.read("asset:/@pkg/missing.png").is_err());
        assert!(resolver.read("https://example.com/logo.png").is_err());
    }

    #[test]
    fn a_ui_set_file_without_a_source_is_an_error() {
        let files = [AssetFile { uri: "asset:/@pkg/logo.png", source: None, kind: AssetKind::Image }];
        let error = AssetResolver::from_files("/app", &files).unwrap_err();
        assert!(error.to_string().contains("declarations"), "{error}");
    }
}
