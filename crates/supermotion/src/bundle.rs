use std::{
    collections::VecDeque,
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::SystemTime,
};

use nsh_core::element::{Registry, description::SetDescription};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value, json};

use crate::{error::Error, tsx_scan};

include!(concat!(env!("OUT_DIR"), "/webgpu_tsx.rs"));
include!(concat!(env!("OUT_DIR"), "/sdk_catalog.rs"));

pub const DEFAULT_SEED: u64 = 0x2545_f491;

const HOST_GRANT: &str = "supermotion:*";

#[derive(Clone)]
pub struct Extensions {
    ui_sets: Vec<Registry>,
}

impl Extensions {
    pub fn with_ui_set(mut self, set: Registry) -> Self {
        self.ui_sets.push(set);
        self
    }

    pub fn ui_sets(&self) -> &[Registry] {
        &self.ui_sets
    }
}

impl Default for Extensions {
    fn default() -> Self {
        static DEFAULT: OnceLock<Extensions> = OnceLock::new();
        DEFAULT.get_or_init(|| Self { ui_sets: vec![nsh_base::registry(), nsh_webgpu::__nsh_native_module()] }).clone()
    }
}

impl std::fmt::Debug for Extensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Extensions").field("ui_sets", &self.ui_sets.len()).finish()
    }
}

#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub development: bool,
    pub minify: bool,
    pub seed: u64,
    pub extensions: Extensions,
    pub fps: Option<f64>,
    pub studio: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            development: true,
            minify: false,
            seed: DEFAULT_SEED,
            extensions: Extensions::default(),
            fps: None,
            studio: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct LazySourceMap {
    raw: Arc<str>,
    prelude_lines: usize,
    scratch_dir: PathBuf,
    app: PathBuf,
    rewritten: Arc<OnceLock<Option<Arc<str>>>>,
}

impl LazySourceMap {
    fn new(raw: String, prelude_lines: usize, scratch_dir: PathBuf, app: PathBuf) -> Self {
        Self { raw: Arc::from(raw), prelude_lines, scratch_dir, app, rewritten: Arc::new(OnceLock::new()) }
    }

    pub(crate) fn rewritten(&self) -> Option<&str> {
        self.rewritten
            .get_or_init(|| {
                rewrite_source_map(&self.raw, self.prelude_lines, |name| {
                    project_name(&self.scratch_dir, &self.app, name)
                })
                .map(Arc::<str>::from)
            })
            .as_deref()
    }

    pub(crate) fn symbolicate(&self, text: &str) -> String {
        match self.rewritten() {
            Some(map) => nsh_engine::symbolicate(map, text),
            None => text.to_owned(),
        }
    }
}

#[derive(Default)]
pub(crate) struct BundleAnalysis {
    pub(crate) user_regions: OnceLock<Vec<Range<usize>>>,
    pub(crate) can_direct_seek: OnceLock<bool>,
    pub(crate) parallel_refusal: OnceLock<Option<String>>,
    pub(crate) needs_layout_for_audio: OnceLock<bool>,
    pub(crate) has_dynamic_layout: OnceLock<bool>,
    pub(crate) timeline_plan: OnceLock<Option<crate::driver::timeline::TimelinePlan>>,
}

pub struct Bundle {
    pub(crate) engine: nsh_engine::Bundle,
    pub(crate) scratch: tempfile::TempDir,
    pub(crate) entry: PathBuf,
    pub(crate) asset_root: PathBuf,
    pub(crate) seed: u64,
    pub(crate) code: String,
    pub(crate) source_map: Option<LazySourceMap>,
    pub(crate) extensions: Extensions,
    pub(crate) studio: bool,
    pub(crate) user_files: Vec<PathBuf>,
    pub(crate) analysis: BundleAnalysis,
}

impl std::fmt::Debug for Bundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bundle").field("entry", &self.entry).field("seed", &self.seed).finish_non_exhaustive()
    }
}

impl Bundle {
    pub fn engine(&self) -> &nsh_engine::Bundle {
        &self.engine
    }

    pub fn entry(&self) -> &Path {
        &self.entry
    }

    pub fn asset_root(&self) -> &Path {
        &self.asset_root
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn scratch_dir(&self) -> &Path {
        self.scratch.path()
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub(crate) fn user_region_ranges(&self) -> &[Range<usize>] {
        self.analysis.user_regions.get_or_init(|| compute_user_region_ranges(&self.code))
    }
}

fn compute_user_region_ranges(code: &str) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let mut in_internal = code.contains("//#region ");
    let mut current_start: Option<usize> = None;
    let mut offset = 0usize;
    for raw_line in code.split_inclusive('\n') {
        let line_start = offset;
        let line_end = offset + raw_line.len();
        offset = line_end;
        let line = raw_line.trim_end_matches(['\r', '\n']);
        if let Some(region) = line.strip_prefix("//#region ") {
            if let Some(start) = current_start.take()
                && !code[start..line_start].trim().is_empty()
            {
                regions.push(start..line_start);
            }
            in_internal = is_internal_module_path(region.trim());
            continue;
        }
        if line == "//#endregion" {
            if let Some(start) = current_start.take()
                && !code[start..line_start].trim().is_empty()
            {
                regions.push(start..line_start);
            }
            in_internal = false;
            continue;
        }
        if !in_internal && current_start.is_none() {
            current_start = Some(line_start);
        }
    }
    if let Some(start) = current_start
        && !code[start..code.len()].trim().is_empty()
    {
        regions.push(start..code.len());
    }
    regions
}

pub(crate) fn scratch_root() -> PathBuf {
    std::env::temp_dir()
}

pub fn compile(entry: &Path) -> Result<Bundle, Error> {
    compile_with(entry, &CompileOptions::default())
}

pub fn compile_with(entry: &Path, options: &CompileOptions) -> Result<Bundle, Error> {
    let entry = resolve_entry(entry)?;
    let app = nsh_bundler::app_dir::app_dir(entry.parent().unwrap_or(Path::new(".")));
    let mut config = merged_config(&app, &entry)?;
    let mut scan_files: FxHashMap<PathBuf, Option<tsx_scan::SourceFile>> = FxHashMap::default();
    let mut scanned_legacy: FxHashSet<PathBuf> = FxHashSet::default();
    check_legacy_threejs_with_cache(&app, &entry, Some(&config), &mut scan_files, &mut scanned_legacy)?;

    let scratch = tempfile::Builder::new()
        .prefix("supermotion-build-")
        .tempdir_in(scratch_root())
        .map_err(|e| Error::io("creating a build directory", e))?;
    let (slim, gl_use) = prebundle_scan(&app, &entry, &config, &mut scan_files);
    if let Some(slim) = slim {
        let slim_path = scratch.path().join(".slim/supermotion/index.tsx");
        if let Some(parent) = slim_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io("creating the build directory", e))?;
        }
        std::fs::write(&slim_path, slim).map_err(|e| Error::io("writing the build's index", e))?;
        if let Some(alias) = config
            .get_mut("resolve")
            .and_then(Value::as_object_mut)
            .and_then(|resolve| resolve.get_mut("alias"))
            .and_then(Value::as_object_mut)
        {
            alias.insert("supermotion".to_owned(), json!("./.slim/supermotion/index.tsx"));
        }
    }
    write_scratch_with_gl(scratch.path(), &app, &config, &entry, gl_use)?;
    let wrapper = scratch.path().join("wrapper.tsx");
    link(wrapper, scratch, entry, &app, options, &scanned_legacy)
}

#[doc(hidden)]
pub fn compile_in_place(entry: &Path) -> Result<Bundle, Error> {
    let entry = resolve_entry(entry)?;
    let app = app_root(&entry)?;
    let mut scan_files = FxHashMap::default();
    let mut scanned_legacy = FxHashSet::default();
    check_legacy_threejs_with_cache(&app, &entry, None, &mut scan_files, &mut scanned_legacy)?;
    let scratch = tempfile::Builder::new()
        .prefix("supermotion-build-")
        .tempdir_in(scratch_root())
        .map_err(|e| Error::io("creating a build directory", e))?;
    link(entry.clone(), scratch, entry, &app, &CompileOptions::default(), &scanned_legacy)
}

fn link(
    root: PathBuf,
    scratch: tempfile::TempDir,
    entry: PathBuf,
    app: &Path,
    options: &CompileOptions,
    scanned_legacy: &FxHashSet<PathBuf>,
) -> Result<Bundle, Error> {
    if let Some(fps) = options.fps {
        checked_fps(fps)?;
    }
    let ui_sets: Vec<SetDescription> =
        options.extensions.ui_sets().iter().flat_map(Registry::sets).map(SetDescription::from).collect();
    let scratch_dir = canonical(scratch.path()).map_err(|e| Error::io("finding the build directory", e))?;
    let bundled = nsh_bundler::bundle(&nsh_bundler::BundleOptions {
        entry: root,
        minify: options.minify,
        split: false,
        ui_sets: ui_sets.clone(),
        development: options.development,
        asset_root_from: Some(entry.clone()),
        ..Default::default()
    })
    .map_err(|e| {
        let raw = e.to_string();
        if let Some(message) = tsx_scan::map_unresolved_threejs_bundle_error(&raw) {
            return Error::bundle(&entry, message);
        }
        let message = tsx_scan::locate_missing_exports(&raw, app, |name| lexical_join(&scratch_dir, name));
        let message = tsx_scan::explain_type_named_like_a_tag(message, app);
        Error::bundle(&entry, with_url_import_hint(message))
    })?;
    let user_files = user_files(&bundled.watch_files, &scratch_dir);
    check_bundled_legacy_threejs(&bundled.watch_files, &user_files, &bundled.code, app, &entry, scanned_legacy)?;
    if let Some(message) = tsx_scan::class_name_error(&user_files, app) {
        return Err(Error::bundle(&entry, message));
    }

    let mut prelude = prelude(options.seed);
    if options.studio {
        prelude.push_str("\nglobalThis.__superMotionStudio = true;");
    }
    if let Some(fps) = options.fps {
        prelude.push_str(&format!("\nglobalThis.__superMotionFps = {fps:?};"));
    }
    let code = assemble_bundle_code(&prelude, &bundled.code);
    let source_map =
        bundled.source_map.map(|map| LazySourceMap::new(map, prelude.lines().count(), scratch_dir, app.to_path_buf()));
    let used_ui_sets: Vec<SetDescription> =
        ui_sets.into_iter().filter(|set| bundled.natives.iter().any(|native| native == &set.specifier)).collect();
    let bytecode = nsh_js::compile_bytecode_with(&code, nsh_js::Strip::Source, &used_ui_sets)
        .map_err(|e| Error::bundle(&entry, e))?;
    let capabilities = bundled.capabilities.as_ref().map(|c| c.to_json().to_string());
    // SAFETY: the bytecode was compiled by this build from the app's sources.
    let engine = unsafe { nsh_engine::Bundle::bytecode(bytecode) }
        .with_capabilities_json(capabilities.as_deref())
        .map_err(|e| Error::bundle(&entry, e))?
        .with_links(bundled.links)
        .with_main_window(bundled.main_window.as_deref())
        .with_application(bundled.application.as_deref());
    let asset_root = bundled.asset_root.clone();
    Ok(Bundle {
        engine,
        scratch,
        entry,
        asset_root,
        seed: options.seed,
        code,
        source_map,
        // why: nsh_base supplies theme token rules even when the entry imports no nsh/base component.
        extensions: options.extensions.clone(),
        studio: options.studio,
        user_files,
        analysis: BundleAnalysis::default(),
    })
}

fn with_url_import_hint(message: String) -> String {
    if !message.contains("stream did not contain valid UTF-8") {
        return message;
    }
    let file = message.lines().find_map(imported_file).unwrap_or("./name.ext");
    format!("{message}\n  help: import a file of this type as its URL: import file from \"{file}?url\"")
}

fn imported_file(line: &str) -> Option<&str> {
    let (_, import) = line.split_once("import ")?;
    let start = import.find(['"', '\''])?;
    let quoted = &import[start + 1..];
    let file = &quoted[..quoted.find(['"', '\''])?];
    file.starts_with('.').then_some(file)
}

pub(crate) fn app_root(entry: &Path) -> Result<PathBuf, Error> {
    let app = nsh_bundler::app_dir::app_dir(entry.parent().unwrap_or(Path::new(".")));
    canonical(&app).map_err(|e| Error::io(format!("finding {}", app.display()), e))
}

fn user_files(watched: &[PathBuf], scratch: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = watched
        .iter()
        .filter(|path| is_script_file(path) && !path.starts_with(scratch))
        .filter(|path| path.iter().all(|part| part != "node_modules" && !is_module_cache_part(part)))
        .cloned()
        .collect();
    files.sort();
    files
}

pub(crate) fn lexical_join(base: &Path, name: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for component in Path::new(name).components() {
        match component {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            other => path.push(other),
        }
    }
    path
}

fn project_name(scratch: &Path, app: &Path, name: &str) -> String {
    let path = lexical_join(scratch, name);
    let mut parts = path.iter();
    if parts.any(is_module_cache_part) {
        return slashed(parts.as_path());
    }
    if let Ok(built) = path.strip_prefix(scratch) {
        return slashed(built.strip_prefix(".slim").unwrap_or(built));
    }
    slashed(path.strip_prefix(app).unwrap_or(&path))
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn checked_fps(fps: f64) -> Result<f64, Error> {
    if !fps.is_finite() || fps <= 0.0 {
        return Err(Error::composition(format!("a <Composition> needs a positive `fps`, got {fps}")));
    }
    Ok(fps)
}

pub(crate) fn resolve_entry(entry: &Path) -> Result<PathBuf, Error> {
    let entry = if entry.is_dir() {
        let named = nsh_bundler::app_dir::config_entry(entry).map_err(|e| Error::bundle(entry, e))?;
        let default = entry.join(nsh_bundler::app_dir::ENTRY);
        named.or_else(|| default.is_file().then_some(default)).ok_or_else(|| {
            Error::invalid(format!(
                r#"{} does not say which file to render: pass the .tsx file, or add "entry": "video.tsx" to its nsh.json"#,
                entry.display()
            ))
        })?
    } else {
        entry.to_path_buf()
    };
    canonical(&entry).map_err(|e| Error::io(format!("finding {}", entry.display()), e))
}

pub(crate) enum ConfigRead {
    Missing,
    InvalidJson(String),
    Value(Value),
}

type ConfigCacheKey = (PathBuf, u64, Option<SystemTime>);

fn nsh_json_cache() -> &'static Mutex<FxHashMap<ConfigCacheKey, Value>> {
    static CACHE: OnceLock<Mutex<FxHashMap<ConfigCacheKey, Value>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

const NSH_JSON_CACHE_CAP: usize = 64;

pub(crate) fn read_nsh_json_cached(app: &Path) -> Result<ConfigRead, Error> {
    let path = app.join("nsh.json");
    let meta = match std::fs::metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ConfigRead::Missing),
        Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
    };
    let abs = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
    let key = (abs, meta.len(), meta.modified().ok());
    if let Some(cached) = nsh_json_cache().lock().unwrap_or_else(PoisonError::into_inner).get(&key).cloned() {
        return Ok(ConfigRead::Value(cached));
    }
    let text = match nsh_bundler::app_dir::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ConfigRead::Missing),
        Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => {
            let mut cache = nsh_json_cache().lock().unwrap_or_else(PoisonError::into_inner);
            if cache.len() >= NSH_JSON_CACHE_CAP {
                cache.clear();
            }
            cache.insert(key, value.clone());
            Ok(ConfigRead::Value(value))
        }
        Err(e) => Ok(ConfigRead::InvalidJson(e.to_string())),
    }
}

pub(crate) fn merged_config(app: &Path, entry: &Path) -> Result<Map<String, Value>, Error> {
    let mut config = match read_nsh_json_cached(app)? {
        ConfigRead::Value(Value::Object(map)) => map,
        ConfigRead::Value(_) => return Err(Error::bundle(entry, "nsh.json is not a JSON object")),
        ConfigRead::InvalidJson(e) => return Err(Error::bundle(entry, format!("nsh.json: {e}"))),
        ConfigRead::Missing => Map::new(),
    };

    // why: nsh-bundler resolves relative paths from the directory of the nsh.json it reads, which is the scratch app.
    absolutize_paths(&mut config, app);

    let resolve = config.entry("resolve").or_insert_with(|| json!({}));
    if !resolve.is_object() {
        *resolve = json!({});
    }
    let resolve = resolve.as_object_mut().expect("an object");
    let alias = resolve.entry("alias").or_insert_with(|| json!({}));
    if !alias.is_object() {
        *alias = json!({});
    }
    let alias = alias.as_object_mut().expect("an object");
    alias.insert("supermotion".to_owned(), json!("./supermotion/index.tsx"));
    alias.insert("supermotion/player".to_owned(), json!("./supermotion/player.tsx"));
    alias.insert("nsh-webgpu".to_owned(), json!("./supermotion/webgpu.tsx"));

    // why: NSH grants no host call without a declaration, so the build declares the app's capabilities plus the driver's namespace.
    let mut capabilities = match config.get("capabilities") {
        None => nsh_core::access::Capabilities::all(),
        Some(value) => {
            nsh_core::access::Capabilities::from_json_lenient(value)
                .map_err(|e| Error::bundle(entry, format!("nsh.json capabilities: {e}")))?
                .0
        }
    };
    if !capabilities.host.iter().any(|name| name == "*" || name == HOST_GRANT) {
        capabilities.host.push(HOST_GRANT.to_owned());
    }
    config.insert("capabilities".to_owned(), capabilities.to_json());
    Ok(config)
}

fn write_scratch_with_gl(
    scratch: &Path,
    app: &Path,
    config: &Map<String, Value>,
    entry: &Path,
    gl_use: GlTransitionUse,
) -> Result<(), Error> {
    write_config(scratch, config, entry)?;
    let (cache, with_gl, gl_override) = match gl_use {
        GlTransitionUse::None => (module_cache_no_gl(&scratch_root())?, false, None),
        GlTransitionUse::Subset(text) => (module_cache(&scratch_root())?, true, Some(text)),
        GlTransitionUse::All => (module_cache(&scratch_root())?, true, None),
    };
    link_modules(&cache, scratch, with_gl, gl_override.as_deref())?;
    let wrapper = format!("import {};\n", import_literal(scratch, entry));
    std::fs::write(scratch.join("wrapper.tsx"), wrapper).map_err(|e| Error::io("writing the build's entry", e))?;
    copy_locales(app, scratch)?;
    copy_lock(app, scratch, entry)
}

pub(crate) fn write_config(dir: &Path, config: &Map<String, Value>, entry: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io("creating the build directory", e))?;
    let bytes = serde_json::to_vec(config).map_err(|e| Error::bundle(entry, format!("nsh.json: {e}")))?;
    std::fs::write(dir.join("nsh.json"), bytes).map_err(|e| Error::io("writing the build's nsh.json", e))
}

type Modules = &'static [(&'static str, &'static str)];

const MODULE_DIRS: [(&str, &[Modules]); 2] =
    [("supermotion", &[TSX_FILES, PLAYER_FILES, WEBGPU_SHIM, PACKAGE_META]), ("nsh-webgpu", &[WEBGPU_TSX])];

pub(crate) fn module_sources() -> impl Iterator<Item = (String, &'static str)> {
    MODULE_DIRS.into_iter().flat_map(|(dir, groups)| {
        groups.iter().copied().flatten().map(move |(name, source)| (format!("{dir}/{name}"), *source))
    })
}

pub(crate) fn is_internal_module_path(region: &str) -> bool {
    let norm = region.replace('\\', "/");
    let stripped = norm.strip_prefix("./").unwrap_or(&norm);
    if stripped == "wrapper.tsx"
        || stripped == ".slim/supermotion/index.tsx"
        || stripped.starts_with("\0nsh-")
        || stripped.starts_with("\\0nsh-")
    {
        return true;
    }
    for cache in [module_cache_name(), module_cache_name_no_gl()] {
        if norm.contains(&format!("/{cache}/")) || stripped.starts_with(&format!("{cache}/")) {
            return true;
        }
    }
    for (dir, groups) in MODULE_DIRS {
        if let Some(rest) = stripped.strip_prefix(dir).and_then(|s| s.strip_prefix('/'))
            && groups.iter().copied().flatten().any(|(name, _)| *name == rest)
        {
            return true;
        }
    }
    false
}

fn module_cache_name() -> &'static str {
    MODULE_CACHE_NAME
}

const GL_TRANSITIONS_FILE: &str = "gl-transitions.ts";
const GL_TRANSITIONS_STUB: &str = "export const GL_TRANSITIONS = {};\n";
const MAX_GL_SCAN_FILES: usize = 512;

fn module_cache_name_no_gl() -> &'static str {
    MODULE_CACHE_NAME_NO_GL
}

fn is_module_cache_part(part: &std::ffi::OsStr) -> bool {
    part == module_cache_name() || part == module_cache_name_no_gl()
}

fn module_cache(root: &Path) -> Result<PathBuf, Error> {
    write_module_cache(root, module_cache_name(), true)
}

fn module_cache_no_gl(root: &Path) -> Result<PathBuf, Error> {
    write_module_cache(root, module_cache_name_no_gl(), false)
}

fn write_module_cache(root: &Path, name: &str, with_gl: bool) -> Result<PathBuf, Error> {
    let cache = root.join(name);
    if cache.is_dir() {
        return Ok(cache);
    }
    let staging = tempfile::Builder::new()
        .prefix("supermotion-modules-")
        .tempdir_in(root)
        .map_err(|e| Error::io("creating the module cache", e))?;
    for (dir, groups) in MODULE_DIRS {
        for files in groups {
            if with_gl {
                write_modules(&staging.path().join(dir), files)?;
            } else {
                write_modules_mapped(&staging.path().join(dir), files, |file, source| {
                    if dir == "supermotion" && file == GL_TRANSITIONS_FILE { GL_TRANSITIONS_STUB } else { source }
                })?;
            }
        }
    }
    // why: a concurrent build may publish the same cache first; its files are identical, so losing the rename is fine.
    if std::fs::rename(staging.path(), &cache).is_err() && !cache.is_dir() {
        return Err(Error::io("publishing the module cache", std::io::Error::other(cache.display().to_string())));
    }
    Ok(cache)
}

fn has_user_alias(config: &Map<String, Value>) -> bool {
    config
        .get("resolve")
        .and_then(Value::as_object)
        .and_then(|resolve| resolve.get("alias"))
        .and_then(Value::as_object)
        .is_some_and(|alias| {
            alias.keys().any(|key| !matches!(key.as_str(), "supermotion" | "supermotion/player" | "nsh-webgpu"))
        })
}

enum GlTransitionUse {
    None,
    Subset(String),
    All,
}

fn gl_transitions_source() -> &'static str {
    TSX_FILES.iter().find(|(name, _)| *name == GL_TRANSITIONS_FILE).map(|(_, src)| *src).unwrap_or(GL_TRANSITIONS_STUB)
}

fn slice_gl_transitions(names: &FxHashSet<String>) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let source = gl_transitions_source();
    let header = "export const GL_TRANSITIONS = {\n";
    let footer = "} as const;\n";
    let body = source.strip_prefix(header)?.strip_suffix(footer)?;
    let mut found = FxHashSet::default();
    let mut total = 0usize;
    let mut out = String::from(header);
    let mut rest = body;
    while !rest.is_empty() {
        let end = rest.find("\n  },\n")? + "\n  },\n".len();
        let entry = &rest[..end];
        rest = &rest[end..];
        let name = entry.strip_prefix("  ")?.split_once(": {\n")?.0;
        total += 1;
        if names.contains(name) {
            found.insert(name);
            out.push_str(entry);
        }
    }
    if found.len() != names.len() || found.len() == total {
        return None;
    }
    out.push_str(footer);
    Some(out)
}

fn read_cached_source<'a>(
    key: &Path,
    app: &Path,
    files: &'a mut FxHashMap<PathBuf, Option<tsx_scan::SourceFile>>,
) -> Option<&'a str> {
    if !files.contains_key(key) {
        let meta = std::fs::metadata(key).ok()?;
        if meta.len() as usize > MAX_SCAN_FILE_BYTES {
            return None;
        }
        let loaded = tsx_scan::SourceFile::read(key, app);
        files.insert(key.to_path_buf(), loaded);
    }
    let source = files.get(key)?.as_ref()?;
    if source.text.len() > MAX_SCAN_FILE_BYTES {
        return None;
    }
    Some(source.text.as_str())
}

fn prebundle_scan(
    app: &Path,
    entry: &Path,
    config: &Map<String, Value>,
    files: &mut FxHashMap<PathBuf, Option<tsx_scan::SourceFile>>,
) -> (Option<String>, GlTransitionUse) {
    let entry_key = canonical(entry).unwrap_or_else(|_| entry.to_path_buf());
    let mut tailored_ok = true;
    let mut needed = FxHashSet::default();
    let mut tailored_visited = FxHashSet::default();
    let mut tailored_queue = VecDeque::new();
    tailored_queue.push_back(entry_key.clone());

    let mut gl_all = has_user_alias(config);
    let mut gl_used = FxHashSet::default();
    let mut gl_visited = FxHashSet::default();
    let mut gl_queue = VecDeque::new();
    if !gl_all {
        gl_queue.push_back(entry_key);
        if !collect_app_scripts(app, &mut gl_queue, MAX_GL_SCAN_FILES) {
            gl_all = true;
        }
    }

    while let Some(file) = tailored_queue.pop_front() {
        let key = canonical(&file).unwrap_or(file);
        if !tailored_visited.insert(key.clone()) {
            continue;
        }
        let Some(source) = read_cached_source(&key, app, files) else {
            tailored_ok = false;
            if !gl_all && gl_visited.insert(key) {
                gl_all = true;
            }
            break;
        };
        let parent = key.parent().unwrap_or(Path::new("."));
        let Some(tokens) = lex_code(source) else {
            tailored_ok = false;
            if !gl_all && gl_visited.insert(key) {
                gl_all = true;
            }
            break;
        };
        if !scan_module_imports_tokens(&tokens, parent, &mut needed, &mut tailored_queue) {
            tailored_ok = false;
        }
        if !gl_all
            && gl_visited.insert(key.clone())
            && (gl_visited.len() > MAX_GL_SCAN_FILES
                || source.contains("GL_TRANSITIONS")
                || !scan_gl_specifiers(&tokens, parent, &mut gl_queue)
                || (source.contains("glTransition") && !collect_gl_transition_names(&tokens, &mut gl_used)))
        {
            gl_all = true;
        }
        if !tailored_ok {
            break;
        }
    }

    if !gl_all {
        while let Some(file) = gl_queue.pop_front() {
            let key = canonical(&file).unwrap_or(file);
            if !gl_visited.insert(key.clone()) {
                continue;
            }
            if gl_visited.len() > MAX_GL_SCAN_FILES {
                gl_all = true;
                break;
            }
            let Some(source) = read_cached_source(&key, app, files) else {
                gl_all = true;
                break;
            };
            if source.contains("GL_TRANSITIONS") {
                gl_all = true;
                break;
            }
            let Some(tokens) = lex_code(source) else {
                gl_all = true;
                break;
            };
            let parent = key.parent().unwrap_or(Path::new("."));
            if !scan_gl_specifiers(&tokens, parent, &mut gl_queue) {
                gl_all = true;
                break;
            }
            if source.contains("glTransition") && !collect_gl_transition_names(&tokens, &mut gl_used) {
                gl_all = true;
                break;
            }
        }
    }

    let slim = tailored_ok.then(|| build_tailored_index(&needed));
    let gl_use = if gl_all {
        GlTransitionUse::All
    } else if gl_used.is_empty() {
        GlTransitionUse::None
    } else {
        match slice_gl_transitions(&gl_used) {
            Some(sliced) => GlTransitionUse::Subset(sliced),
            None => GlTransitionUse::All,
        }
    };
    (slim, gl_use)
}

fn build_tailored_index(needed: &FxHashSet<String>) -> String {
    let mut out = String::with_capacity(INDEX_CORE_BODY.len() + 512);
    out.push_str(INDEX_CORE_BODY);
    out.push('\n');
    for clause in INDEX_REEXPORTS {
        if needed.iter().any(|name| clause.exports.binary_search(&name.as_str()).is_ok()) {
            out.push_str(clause.statement);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
fn gl_transition_use(app: &Path, entry: &Path, config: &Map<String, Value>) -> GlTransitionUse {
    let mut files = FxHashMap::default();
    prebundle_scan(app, entry, config, &mut files).1
}

fn collect_gl_transition_names(tokens: &[Token<'_>], used: &mut FxHashSet<String>) -> bool {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i], Token::Ident("import")) && matches!(tokens.get(i + 1), Some(Token::Punct('{'))) {
            let mut j = i + 2;
            let mut saw_gl = false;
            while j < tokens.len() && !matches!(tokens[j], Token::Punct('}')) {
                if matches!(tokens[j], Token::Ident("glTransition")) {
                    if matches!(tokens.get(j + 1), Some(Token::Ident("as"))) {
                        return false;
                    }
                    saw_gl = true;
                }
                j += 1;
            }
            if j >= tokens.len() {
                return false;
            }
            if saw_gl
                && !(matches!(tokens.get(j + 1), Some(Token::Ident("from")))
                    && matches!(tokens.get(j + 2), Some(Token::Str("supermotion"))))
            {
                return false;
            }
            i = j + 1;
            continue;
        }
        if matches!(tokens[i], Token::Ident("glTransition")) {
            if i > 0 && matches!(tokens.get(i - 1), Some(Token::Punct('.'))) {
                return false;
            }
            let Some(Token::Punct('(')) = tokens.get(i + 1) else {
                return false;
            };
            let Some(Token::Str(name)) = tokens.get(i + 2) else {
                return false;
            };
            let Some(Token::Punct(',' | ')')) = tokens.get(i + 3) else {
                return false;
            };
            used.insert((*name).to_owned());
            i += 4;
            continue;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
fn app_uses_gl_transitions(app: &Path, entry: &Path, config: &Map<String, Value>) -> bool {
    !matches!(gl_transition_use(app, entry, config), GlTransitionUse::None)
}

fn scan_gl_specifiers(tokens: &[Token<'_>], dir: &Path, queue: &mut VecDeque<PathBuf>) -> bool {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i], Token::Ident("require"))
            && matches!(tokens.get(i + 1), Some(Token::Punct('(')))
            && (i == 0 || !matches!(tokens.get(i - 1), Some(Token::Punct('.'))))
        {
            return false;
        }
        let is_import = matches!(tokens[i], Token::Ident("import"));
        let is_export = matches!(tokens[i], Token::Ident("export"));
        if !is_import && !is_export {
            i += 1;
            continue;
        }
        if is_import && matches!(tokens.get(i + 1), Some(Token::Punct('('))) {
            return false;
        }
        if is_import && matches!(tokens.get(i + 1), Some(Token::Punct('.'))) {
            i += 2;
            continue;
        }
        if is_import && let Some(Token::Str(spec)) = tokens.get(i + 1) {
            if !check_gl_specifier(spec, dir, queue) {
                return false;
            }
            i += 2;
            continue;
        }
        let mut j = i + 1;
        let mut depth = 0usize;
        let mut from_pos = None;
        while j < tokens.len() {
            match tokens[j] {
                Token::Punct('{') => depth += 1,
                Token::Punct('}') => depth = depth.saturating_sub(1),
                Token::Punct(';') if depth == 0 => break,
                Token::Ident("from") if depth == 0 => {
                    if matches!(tokens.get(j + 1), Some(Token::Str(_))) {
                        from_pos = Some(j);
                        break;
                    }
                }
                Token::Ident("function" | "const" | "let" | "var" | "class" | "interface" | "enum") if depth == 0 => {
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let Some(from_idx) = from_pos else {
            i += 1;
            continue;
        };
        let Some(Token::Str(spec)) = tokens.get(from_idx + 1) else {
            i = from_idx + 1;
            continue;
        };
        if !check_gl_specifier(spec, dir, queue) {
            return false;
        }
        i = from_idx + 2;
    }
    true
}

fn check_gl_specifier(spec: &str, dir: &Path, queue: &mut VecDeque<PathBuf>) -> bool {
    if is_builtin_specifier(spec) {
        return true;
    }
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return false;
    }
    if let Some(resolved) = resolve_local_import(dir, spec)
        && is_script_file(&resolved)
    {
        queue.push_back(resolved);
    }
    true
}

fn collect_app_scripts(dir: &Path, out: &mut VecDeque<PathBuf>, limit: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for item in entries {
        let Ok(item) = item else {
            return false;
        };
        let path = item.path();
        let name = item.file_name();
        if path.is_dir() {
            if matches!(name.to_str(), Some("node_modules" | ".git" | "target" | ".supermotion")) {
                continue;
            }
            if !collect_app_scripts(&path, out, limit) {
                return false;
            }
        } else if is_script_file(&path) {
            if out.len() >= limit {
                return false;
            }
            out.push_back(path);
        }
    }
    true
}

fn link_module_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to)
    }
    #[cfg(not(unix))]
    {
        let _ = (from, to);
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "directory symlinks skipped"))
    }
}

fn link_modules(cache: &Path, scratch: &Path, with_gl: bool, gl_override: Option<&str>) -> Result<(), Error> {
    for (dir, groups) in MODULE_DIRS {
        let target_dir = scratch.join(dir);
        let override_here = if dir == "supermotion" { gl_override } else { None };
        if override_here.is_none() && link_module_dir(&cache.join(dir), &target_dir).is_ok() {
            continue;
        }
        for (name, source) in groups.iter().copied().flatten() {
            let to = target_dir.join(name);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io("creating the build directory", e))?;
            }
            if *name == GL_TRANSITIONS_FILE
                && let Some(text) = override_here
            {
                std::fs::write(&to, text)
                    .map_err(|e| Error::io(format!("writing the authoring module ({name})"), e))?;
                continue;
            }
            if std::fs::hard_link(cache.join(dir).join(name), &to).is_err() {
                let text = if !with_gl && dir == "supermotion" && *name == GL_TRANSITIONS_FILE {
                    GL_TRANSITIONS_STUB
                } else {
                    source
                };
                std::fs::write(&to, text)
                    .map_err(|e| Error::io(format!("writing the authoring module ({name})"), e))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn write_modules(dir: &Path, files: &[(&str, &str)]) -> Result<(), Error> {
    write_modules_mapped(dir, files, |_, source| source)
}

fn write_modules_mapped<'a>(
    dir: &Path,
    files: &[(&str, &'a str)],
    map: impl Fn(&str, &'a str) -> &'a str,
) -> Result<(), Error> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io("creating the build directory", e))?;
    for (name, source) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io("creating the build directory", e))?;
        }
        std::fs::write(path, map(name, source))
            .map_err(|e| Error::io(format!("writing the authoring module ({name})"), e))?;
    }
    Ok(())
}

fn absolutize_paths(config: &mut Map<String, Value>, app: &Path) {
    if let Some(alias) = config
        .get_mut("resolve")
        .and_then(Value::as_object_mut)
        .and_then(|resolve| resolve.get_mut("alias"))
        .and_then(Value::as_object_mut)
    {
        // why: nsh-bundler treats only ./ and ../ as paths; a bare specifier may name a module or an nsh.lock package.
        for to in alias.values_mut() {
            if let Value::String(path) = to
                && (path.starts_with("./") || path.starts_with("../"))
            {
                *path = app.join(&*path).to_string_lossy().into_owned();
            }
        }
    }
    if let Some(Value::String(theme)) = config.get_mut("theme")
        && Path::new(theme).is_relative()
    {
        *theme = app.join(&*theme).to_string_lossy().into_owned();
    }
}

// why: nsh-bundler reads translations from the directory of its nsh.json via cap-std, which rejects directory symlinks escaping the scratch root.
pub(crate) fn copy_locales(app: &Path, scratch: &Path) -> Result<(), Error> {
    let from = app.join("locales");
    if !from.is_dir() {
        return Ok(());
    }
    copy_dir(&from, &scratch.join("locales"))
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(to).map_err(|e| Error::io(format!("creating {}", to.display()), e))?;
    for item in std::fs::read_dir(from).map_err(|e| Error::io(format!("reading {}", from.display()), e))? {
        let item = item.map_err(|e| Error::io(format!("reading {}", from.display()), e))?;
        let (path, target) = (item.path(), to.join(item.file_name()));
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            std::fs::copy(&path, &target).map_err(|e| Error::io(format!("copying {}", path.display()), e))?;
        }
    }
    Ok(())
}

pub(crate) fn copy_lock(app: &Path, scratch: &Path, entry: &Path) -> Result<(), Error> {
    let path = app.join("nsh.lock");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
    };
    let mut lock: Value = serde_json::from_str(&text).map_err(|e| Error::bundle(entry, format!("nsh.lock: {e}")))?;
    if let Some(packages) = lock.get_mut("packages").and_then(Value::as_array_mut) {
        for package in packages {
            if let Some(Value::String(relative)) = package.get_mut("path")
                && !Path::new(relative).is_absolute()
            {
                let absolute = app.join(&*relative);
                *relative = absolute.to_string_lossy().into_owned();
            }
        }
    }
    let text = serde_json::to_string_pretty(&lock).map_err(|e| Error::bundle(entry, format!("nsh.lock: {e}")))?;
    std::fs::write(scratch.join("nsh.lock"), text).map_err(|e| Error::io("writing the build's nsh.lock", e))
}

pub(crate) fn relative_path(from: &Path, to: &Path) -> Option<PathBuf> {
    let from = canonical(from).ok()?;
    let to = canonical(to).ok()?;
    relative_specifier(&from.to_string_lossy(), &to.to_string_lossy()).map(PathBuf::from)
}

pub(crate) fn relative_specifier(from: &str, to: &str) -> Option<String> {
    let (from_root, from_parts) = split_path(from);
    let (to_root, to_parts) = split_path(to);
    if from_root != to_root {
        return None;
    }
    let common = from_parts.iter().zip(&to_parts).take_while(|(a, b)| a == b).count();
    let mut out = "../".repeat(from_parts.len() - common);
    out.push_str(&to_parts[common..].join("/"));
    if !out.starts_with("../") {
        out.insert_str(0, "./");
    }
    Some(out)
}

fn split_path(path: &str) -> (String, Vec<String>) {
    let text = verbatim_text(path).unwrap_or_else(|| path.to_owned()).replace('\\', "/");
    let (root, rest) = if let Some(unc) = text.strip_prefix("//") {
        let mut parts = unc.splitn(3, '/');
        let server = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        (format!("//{server}/{share}"), parts.next().unwrap_or_default().to_owned())
    } else if let Some(drive) = text.get(..2).filter(|d| d.ends_with(':') && d.as_bytes()[0].is_ascii_alphabetic()) {
        (drive.to_ascii_uppercase(), text[2..].to_owned())
    } else {
        (String::new(), text.clone())
    };
    let parts = rest.split('/').filter(|part| !part.is_empty() && *part != ".").map(str::to_owned).collect();
    (root, parts)
}

pub(crate) fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path).map(strip_verbatim)
}

pub(crate) fn strip_verbatim(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(verbatim_text) {
        Some(text) => PathBuf::from(text),
        None => path,
    }
}

pub(crate) fn verbatim_text(text: &str) -> Option<String> {
    match text.strip_prefix(r"\\?\UNC\") {
        Some(unc) => Some(format!(r"\\{unc}")),
        None => text.strip_prefix(r"\\?\").map(str::to_owned),
    }
}

pub(crate) fn import_literal(dir: &Path, entry: &Path) -> String {
    let specifier = relative_path(dir, entry).unwrap_or_else(|| entry.to_path_buf());
    serde_json::to_string(&specifier.to_string_lossy().replace('\\', "/")).expect("a string is JSON")
}

fn find_top_level_value(map: &str, key: &str) -> Option<usize> {
    let bytes = map.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let skip_ws = |idx: &mut usize| {
        while *idx < len && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };
    let skip_string = |idx: &mut usize| -> Option<(usize, usize)> {
        if *idx >= len || bytes[*idx] != b'"' {
            return None;
        }
        *idx += 1;
        let start = *idx;
        while *idx < len {
            match bytes[*idx] {
                b'\\' => *idx += 2,
                b'"' => {
                    let end = *idx;
                    *idx += 1;
                    return Some((start, end));
                }
                _ => *idx += 1,
            }
        }
        None
    };
    skip_ws(&mut i);
    if i >= len || bytes[i] != b'{' {
        return None;
    }
    i += 1;
    loop {
        skip_ws(&mut i);
        if i >= len || bytes[i] == b'}' {
            return None;
        }
        let (key_start, key_end) = skip_string(&mut i)?;
        let wanted = &map[key_start..key_end] == key;
        skip_ws(&mut i);
        if i >= len || bytes[i] != b':' {
            return None;
        }
        i += 1;
        skip_ws(&mut i);
        if i >= len {
            return None;
        }
        if wanted {
            return Some(i);
        }
        match bytes[i] {
            b'"' => {
                skip_string(&mut i)?;
            }
            b'{' | b'[' => {
                let mut depth = 1usize;
                i += 1;
                while i < len && depth > 0 {
                    match bytes[i] {
                        b'"' => {
                            skip_string(&mut i)?;
                        }
                        b'{' | b'[' => {
                            depth += 1;
                            i += 1;
                        }
                        b'}' | b']' => {
                            depth -= 1;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
                if depth != 0 {
                    return None;
                }
            }
            _ => {
                while i < len && !matches!(bytes[i], b',' | b'}') {
                    i += 1;
                }
            }
        }
        skip_ws(&mut i);
        if i >= len {
            return None;
        }
        if bytes[i] == b',' {
            i += 1;
        } else {
            return None;
        }
    }
}

fn rewrite_source_map(map: &str, lines: usize, rename: impl Fn(&str) -> String) -> Option<String> {
    let mappings_at = find_top_level_value(map, "mappings").filter(|at| map.as_bytes()[*at] == b'"');
    let sources_edit = find_top_level_value(map, "sources").and_then(|start| {
        let mut values = serde_json::Deserializer::from_str(&map[start..]).into_iter::<Vec<Option<String>>>();
        let names = values.next()?.ok()?;
        let end = start + values.byte_offset();
        let renamed: Vec<Option<String>> = names.into_iter().map(|name| name.map(|name| rename(&name))).collect();
        let replacement = serde_json::to_string(&renamed).ok()?;
        Some((start, end, replacement))
    });
    if let Some(quote) = mappings_at {
        let insert_at = quote + 1;
        let prefix = ";".repeat(lines);
        let mut out = String::with_capacity(map.len() + lines + 64);
        match sources_edit {
            Some((start, end, replacement)) if start < insert_at => {
                out.push_str(&map[..start]);
                out.push_str(&replacement);
                out.push_str(&map[end..insert_at]);
                out.push_str(&prefix);
                out.push_str(&map[insert_at..]);
            }
            Some((start, end, replacement)) => {
                out.push_str(&map[..insert_at]);
                out.push_str(&prefix);
                out.push_str(&map[insert_at..start]);
                out.push_str(&replacement);
                out.push_str(&map[end..]);
            }
            None => {
                out.push_str(&map[..insert_at]);
                out.push_str(&prefix);
                out.push_str(&map[insert_at..]);
            }
        }
        return Some(out);
    }
    let shifted = shift_source_map(map, lines)?;
    Some(rename_sources(&shifted, rename).unwrap_or(shifted))
}

fn shift_source_map(map: &str, lines: usize) -> Option<String> {
    let mappings = find_top_level_value(map, "mappings").filter(|at| map.as_bytes()[*at] == b'"');
    if let Some(insert_at) = mappings.map(|quote| quote + 1) {
        let mut out = String::with_capacity(map.len() + lines);
        out.push_str(&map[..insert_at]);
        for _ in 0..lines {
            out.push(';');
        }
        out.push_str(&map[insert_at..]);
        return Some(out);
    }
    let mut value: Value = serde_json::from_str(map).ok()?;
    let mappings = value.get("mappings").and_then(Value::as_str)?.to_owned();
    *value.get_mut("mappings")? = Value::String(format!("{}{mappings}", ";".repeat(lines)));
    serde_json::to_string(&value).ok()
}

fn rename_sources(map: &str, rename: impl Fn(&str) -> String) -> Option<String> {
    let start = find_top_level_value(map, "sources")?;
    let mut values = serde_json::Deserializer::from_str(&map[start..]).into_iter::<Vec<Option<String>>>();
    let names = values.next()?.ok()?;
    let end = start + values.byte_offset();
    let renamed: Vec<Option<String>> = names.into_iter().map(|name| name.map(|name| rename(&name))).collect();
    let renamed = serde_json::to_string(&renamed).ok()?;
    Some(format!("{}{renamed}{}", &map[..start], &map[end..]))
}

fn collect_braced_imports(inner: &str, out: &mut FxHashSet<String>) -> bool {
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let item = item.strip_prefix("type ").map_or(item, str::trim);
        let imported = item.split_once(" as ").map_or(item, |(orig, _)| orig).trim();
        if imported.is_empty() || !imported.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$') {
            return false;
        }
        out.insert(imported.to_owned());
    }
    true
}

const MAX_SCAN_FILE_BYTES: usize = 2 << 20;

#[cfg(test)]
fn tailored_index(entry: &Path) -> Option<String> {
    let mut needed = FxHashSet::default();
    let mut visited = FxHashSet::default();
    let mut queue = VecDeque::new();
    queue.push_back(entry.to_path_buf());

    while let Some(file) = queue.pop_front() {
        let key = canonical(&file).unwrap_or(file);
        if !visited.insert(key.clone()) {
            continue;
        }
        let meta = std::fs::metadata(&key).ok()?;
        if meta.len() as usize > MAX_SCAN_FILE_BYTES {
            return None;
        }
        let source = std::fs::read_to_string(&key).ok()?;
        let parent = key.parent().unwrap_or(Path::new("."));
        let tokens = lex_code(&source)?;
        if !scan_module_imports_tokens(&tokens, parent, &mut needed, &mut queue) {
            return None;
        }
    }

    Some(build_tailored_index(&needed))
}

#[derive(Clone, Copy, Debug)]
enum Token<'a> {
    Ident(&'a str),
    Str(&'a str),
    Punct(char),
}

fn lex_code(source: &str) -> Option<Vec<Token<'_>>> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 >= len {
                return None;
            }
            i += 2;
            continue;
        }
        if b == b'/' && regex_allowed(tokens.last().copied()) {
            let saved = i;
            i += 1;
            let mut in_class = false;
            let mut closed = false;
            while i < len {
                if bytes[i] == b'\n' {
                    break;
                }
                if !in_class && bytes[i] == b'/' {
                    closed = true;
                    break;
                }
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'[' {
                    in_class = true;
                } else if bytes[i] == b']' {
                    in_class = false;
                }
                i += 1;
            }
            if closed {
                i += 1;
                while i < len && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                tokens.push(Token::Punct('/'));
                continue;
            }
            i = saved + 1;
            tokens.push(Token::Punct('/'));
            continue;
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            let start = i;
            while i < len && bytes[i] != quote {
                if bytes[i] == b'\n' || bytes[i] == b'\r' {
                    return None;
                }
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            if i >= len {
                return None;
            }
            let text = source.get(start..i)?;
            i += 1;
            tokens.push(Token::Str(text));
            continue;
        }
        if b == b'`' {
            i += 1;
            while i < len && bytes[i] != b'`' {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
                    i += 2;
                    let mut depth = 1usize;
                    while i < len && depth > 0 {
                        match bytes[i] {
                            b'{' => depth += 1,
                            b'}' => depth -= 1,
                            b'\\' => i += 1,
                            _ => {}
                        }
                        i += 1;
                    }
                    continue;
                }
                i += 1;
            }
            if i >= len {
                return None;
            }
            i += 1;
            tokens.push(Token::Punct('`'));
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                i += 1;
            }
            tokens.push(Token::Ident(&source[start..i]));
            continue;
        }
        tokens.push(Token::Punct(b as char));
        i += 1;
    }
    Some(tokens)
}

fn regex_allowed(prev: Option<Token<'_>>) -> bool {
    match prev {
        None => true,
        Some(Token::Punct(ch)) => {
            matches!(
                ch,
                '(' | '[' | '{' | ',' | ':' | ';' | '=' | '!' | '&' | '|' | '?' | '+' | '-' | '*' | '%' | '~' | '^'
            )
        }
        Some(Token::Ident(word)) => {
            matches!(
                word,
                "return"
                    | "throw"
                    | "case"
                    | "typeof"
                    | "void"
                    | "delete"
                    | "in"
                    | "of"
                    | "instanceof"
                    | "new"
                    | "else"
                    | "do"
            )
        }
        Some(Token::Str(_)) => false,
    }
}

fn scan_module_imports_tokens(
    tokens: &[Token<'_>],
    dir: &Path,
    needed: &mut FxHashSet<String>,
    queue: &mut VecDeque<PathBuf>,
) -> bool {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(tokens[i], Token::Ident("require"))
            && matches!(tokens.get(i + 1), Some(Token::Punct('(')))
            && (i == 0 || !matches!(tokens.get(i - 1), Some(Token::Punct('.'))))
        {
            return false;
        }
        let is_import = matches!(tokens[i], Token::Ident("import"));
        let is_export = matches!(tokens[i], Token::Ident("export"));
        if !is_import && !is_export {
            i += 1;
            continue;
        }
        if is_import && matches!(tokens.get(i + 1), Some(Token::Punct('('))) {
            return false;
        }
        if is_import && matches!(tokens.get(i + 1), Some(Token::Punct('.'))) {
            i += 2;
            continue;
        }
        if is_import && let Some(Token::Str(spec)) = tokens.get(i + 1) {
            if !handle_specifier(spec, dir, queue) {
                return false;
            }
            i += 2;
            continue;
        }
        let start = i + 1;
        let mut j = start;
        let mut depth = 0usize;
        let mut from_pos = None;
        while j < tokens.len() {
            match tokens[j] {
                Token::Punct('{') => depth += 1,
                Token::Punct('}') => depth = depth.saturating_sub(1),
                Token::Punct(';') if depth == 0 => break,
                Token::Ident("from") if depth == 0 => {
                    if matches!(tokens.get(j + 1), Some(Token::Str(_))) {
                        from_pos = Some(j);
                        break;
                    }
                }
                Token::Ident("function" | "const" | "let" | "var" | "class" | "interface" | "enum") if depth == 0 => {
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let Some(from_idx) = from_pos else {
            i += 1;
            continue;
        };
        let Some(Token::Str(spec)) = tokens.get(from_idx + 1) else {
            i = from_idx + 1;
            continue;
        };
        if *spec == "supermotion" {
            let clause = &tokens[start..from_idx];
            if clause.iter().any(|t| matches!(t, Token::Punct('*'))) {
                return false;
            }
            let brace_open = clause.iter().position(|t| matches!(t, Token::Punct('{')));
            let brace_close = clause.iter().rposition(|t| matches!(t, Token::Punct('}')));
            let (Some(open), Some(close)) = (brace_open, brace_close) else {
                return false;
            };
            let before = &clause[..open];
            if !(before.is_empty() || matches!(before, [Token::Ident("type")])) {
                return false;
            }
            let mut inner = String::new();
            for token in &clause[open + 1..close] {
                match token {
                    Token::Ident(s) => {
                        if !inner.is_empty() && !inner.ends_with(',') {
                            inner.push(' ');
                        }
                        inner.push_str(s);
                    }
                    Token::Punct(',') => inner.push(','),
                    _ => return false,
                }
            }
            let mut imported = FxHashSet::default();
            if !collect_braced_imports(&inner, &mut imported) {
                return false;
            }
            for name in imported {
                if INDEX_ALL_EXPORTS.binary_search(&name.as_str()).is_err() {
                    return false;
                }
                needed.insert(name);
            }
        } else if !handle_specifier(spec, dir, queue) {
            return false;
        }
        i = from_idx + 2;
    }
    true
}

fn is_builtin_specifier(spec: &str) -> bool {
    spec == "nsh"
        || spec == "supermotion"
        || spec == "supermotion/player"
        || spec == "nsh-webgpu"
        || spec.starts_with("nsh:")
        || spec.starts_with("nsh/")
}

fn handle_specifier(spec: &str, dir: &Path, queue: &mut VecDeque<PathBuf>) -> bool {
    if is_builtin_specifier(spec) {
        return true;
    }
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return false;
    }
    let Some(resolved) = resolve_local_import(dir, spec) else {
        return false;
    };
    if is_script_file(&resolved) {
        queue.push_back(resolved);
    }
    true
}

fn is_script_file(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
    )
}

fn resolve_local_import(dir: &Path, spec: &str) -> Option<PathBuf> {
    resolve_target_path(&dir.join(spec))
}

fn resolve_target_path(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    for ext in [".tsx", ".ts", ".jsx", ".js", ".mjs", ".cjs"] {
        let mut os = base.as_os_str().to_os_string();
        os.push(ext);
        let with_ext = PathBuf::from(os);
        if with_ext.is_file() {
            return Some(with_ext);
        }
    }
    if base.is_dir() {
        for index in ["index.tsx", "index.ts", "index.jsx", "index.js", "index.mjs", "index.cjs"] {
            let candidate = base.join(index);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn user_resolve_aliases(config: Option<&Map<String, Value>>) -> Vec<(String, PathBuf)> {
    let Some(alias) = config
        .and_then(|map| map.get("resolve"))
        .and_then(Value::as_object)
        .and_then(|resolve| resolve.get("alias"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    alias
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "supermotion" | "supermotion/player" | "nsh-webgpu"))
        .filter_map(|(key, val)| val.as_str().map(|target| (key.clone(), PathBuf::from(target))))
        .collect()
}

fn resolve_alias_import(aliases: &[(String, PathBuf)], spec: &str) -> Option<PathBuf> {
    for (alias, target) in aliases {
        if spec == alias {
            if let Some(resolved) = resolve_target_path(target) {
                return Some(resolved);
            }
        } else if let Some(rest) = spec.strip_prefix(alias.as_str()).and_then(|s| s.strip_prefix('/'))
            && let Some(resolved) = resolve_local_import(target, rest)
        {
            return Some(resolved);
        }
    }
    None
}

fn watch_file_is_node_modules_three(path: &Path) -> bool {
    let mut prev_node_modules = false;
    for component in path.components() {
        let Component::Normal(name) = component else {
            prev_node_modules = false;
            continue;
        };
        if prev_node_modules && name == "three" {
            return true;
        }
        prev_node_modules = name == "node_modules";
    }
    false
}

fn check_bundled_legacy_threejs(
    watch_files: &[PathBuf],
    user_files: &[PathBuf],
    code: &str,
    app: &Path,
    entry: &Path,
    already_scanned: &FxHashSet<PathBuf>,
) -> Result<(), Error> {
    if watch_files.iter().any(|path| watch_file_is_node_modules_three(path)) {
        return Err(Error::bundle(
            entry,
            tsx_scan::legacy_threejs_bundle_error("bundles legacy Three.js package from \"node_modules/three\""),
        ));
    }
    for file in user_files {
        let key = canonical(file).unwrap_or_else(|_| file.clone());
        if already_scanned.contains(&key) {
            continue;
        }
        if let Some(source_file) = tsx_scan::SourceFile::read(&key, app) {
            let scan = tsx_scan::scan_legacy_threejs(&source_file);
            if let Some(message) = scan.error {
                return Err(Error::bundle(entry, message));
            }
        }
    }
    let scan = tsx_scan::scan_legacy_threejs_bundle(code);
    if let Some(message) = scan.error {
        return Err(Error::bundle(entry, message));
    }
    Ok(())
}

fn resolve_specifier(parent: &Path, aliases: &[(String, PathBuf)], spec: &str) -> Option<PathBuf> {
    if spec.ends_with("?url") {
        return None;
    }
    let clean = spec.split(['?', '#']).next().unwrap_or(spec);
    let resolved = if clean.starts_with("./") || clean.starts_with("../") {
        resolve_local_import(parent, clean)?
    } else {
        resolve_alias_import(aliases, clean)?
    };
    is_script_file(&resolved).then_some(resolved)
}

struct DynamicImportFile {
    path: PathBuf,
    imports: Vec<(String, String, String)>,
}

fn check_legacy_threejs_with_cache(
    app: &Path,
    entry: &Path,
    config: Option<&Map<String, Value>>,
    files: &mut FxHashMap<PathBuf, Option<tsx_scan::SourceFile>>,
    scanned: &mut FxHashSet<PathBuf>,
) -> Result<(), Error> {
    const MAX_LEGACY_SCAN_FILES: usize = 4096;
    let aliases = user_resolve_aliases(config);
    let mut visited = FxHashSet::default();
    let mut queue = VecDeque::new();
    let mut exports_by_file: FxHashMap<PathBuf, FxHashMap<String, Vec<String>>> = FxHashMap::default();
    let mut dynamic_files: Vec<DynamicImportFile> = Vec::new();
    queue.push_back(entry.to_path_buf());

    while let Some(file) = queue.pop_front() {
        let key = canonical(&file).unwrap_or(file);
        if !visited.insert(key.clone()) {
            continue;
        }
        if visited.len() > MAX_LEGACY_SCAN_FILES {
            break;
        }
        if !is_script_file(&key) {
            continue;
        }
        let source_file = files.entry(key.clone()).or_insert_with(|| tsx_scan::SourceFile::read(&key, app));
        let Some(source_file) = source_file.as_ref() else {
            continue;
        };
        let scan = tsx_scan::scan_legacy_threejs(source_file);
        if let Some(message) = scan.error {
            return Err(Error::bundle(entry, message));
        }
        scanned.insert(key.clone());
        if !scan.exported_strings.is_empty() {
            exports_by_file.insert(key.clone(), scan.exported_strings);
        }
        let parent = key.parent().unwrap_or(Path::new("."));
        for spec in &scan.specifiers {
            if let Some(resolved) = resolve_specifier(parent, &aliases, spec) {
                queue.push_back(resolved);
            }
        }
        if scan.has_unresolved_dynamic_import && !scan.imported_bindings.is_empty() {
            dynamic_files.push(DynamicImportFile { path: key, imports: scan.imported_bindings });
        }
    }
    for entry_file in dynamic_files {
        let parent = entry_file.path.parent().unwrap_or(Path::new("."));
        let mut external_strings = FxHashMap::default();
        for (local, spec, imported) in entry_file.imports {
            if let Some(resolved) = resolve_specifier(parent, &aliases, &spec) {
                let target = canonical(&resolved).unwrap_or(resolved);
                if let Some(values) = exports_by_file.get(&target).and_then(|map| map.get(&imported)) {
                    external_strings.insert(local, values.clone());
                }
            }
        }
        if !external_strings.is_empty()
            && let Some(Some(source_file)) = files.get(&entry_file.path)
        {
            let scan = tsx_scan::scan_legacy_threejs_with_imports(source_file, &external_strings);
            if let Some(message) = scan.error {
                return Err(Error::bundle(entry, message));
            }
        }
    }
    Ok(())
}

fn fresh_alias(code: &str, prefix: &str, counter: &mut usize) -> String {
    loop {
        let candidate = format!("{prefix}{}", *counter);
        *counter += 1;
        if !code.contains(&candidate) {
            return candidate;
        }
    }
}

fn audio_pass_import_edits(code: &str) -> Vec<(usize, usize, String)> {
    if !code.contains("Canvas")
        && !code.contains("bindProp")
        && !code.contains("nsh/canvas")
        && !code.contains("\"nsh\"")
    {
        return Vec::new();
    }
    let allocator = oxc::allocator::Allocator::default();
    let parsed = oxc::parser::Parser::new(&allocator, code, oxc::span::SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Vec::new();
    }
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut counter = 0usize;
    for stmt in &parsed.program.body {
        let oxc::ast::ast::Statement::ImportDeclaration(import) = stmt else {
            continue;
        };
        let source = import.source.value.as_str();
        let is_nsh_canvas = matches!(source, "nsh" | "nsh/canvas");
        let is_nsh_rt = source == "nsh:rt";
        if !is_nsh_canvas && !is_nsh_rt {
            continue;
        }
        let Some(specifiers) = &import.specifiers else {
            continue;
        };
        let mut wrappers = String::new();
        for specifier in specifiers {
            match specifier {
                oxc::ast::ast::ImportDeclarationSpecifier::ImportSpecifier(spec) => {
                    let imported = spec.imported.name().as_str();
                    let local = spec.local.name.as_str();
                    if is_nsh_canvas && imported == "Canvas" {
                        let alias = fresh_alias(code, "__sm_canvas_", &mut counter);
                        edits.push((spec.span.start as usize, spec.span.end as usize, format!("Canvas as {alias}")));
                        wrappers.push_str(&format!(
                            r#"function {local}(p){{return {alias}(globalThis.__superMotionAudioPass&&p&&typeof p==="object"?new Proxy(p,{{get(t,k){{return k==="draw"?()=>{{}}:Reflect.get(t,k,t);}}}}):p);}}"#
                        ));
                    } else if is_nsh_rt && imported == "bindProp" {
                        let alias = fresh_alias(code, "__sm_bindProp_", &mut counter);
                        edits.push((spec.span.start as usize, spec.span.end as usize, format!("bindProp as {alias}")));
                        wrappers.push_str(&format!(
                            r#"function {local}(n,k,g){{if(k==="uniforms"&&globalThis.__superMotionAudioPass)return;return {alias}(n,k,g);}}"#
                        ));
                    }
                }
                oxc::ast::ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(spec) if is_nsh_canvas => {
                    let local = spec.local.name.as_str();
                    let alias = fresh_alias(code, "__sm_nsh_", &mut counter);
                    edits.push((spec.local.span.start as usize, spec.local.span.end as usize, alias.clone()));
                    wrappers.push_str(&format!(
                        r#"const {local}=new Proxy({alias},{{get(t,k){{if(k==="Canvas"&&globalThis.__superMotionAudioPass)return(p)=>t.Canvas(p&&typeof p==="object"?new Proxy(p,{{get(o,m){{return m==="draw"?()=>{{}}:Reflect.get(o,m,o);}}}}):p);return Reflect.get(t,k,t);}}}});"#
                    ));
                }
                _ => {}
            }
        }
        if !wrappers.is_empty() {
            let end = import.span.end as usize;
            let needs_semi = end == 0 || code.as_bytes().get(end - 1) != Some(&b';');
            if needs_semi {
                wrappers.insert(0, ';');
            }
            edits.push((end, end, wrappers));
        }
    }
    edits.sort_by_key(|(start, end, _)| (*start, *end));
    edits
}

fn push_with_edits(out: &mut String, code: &str, edits: &[(usize, usize, String)]) {
    let mut cursor = 0usize;
    for (start, end, replacement) in edits {
        out.push_str(&code[cursor..*start]);
        out.push_str(replacement);
        cursor = *end;
    }
    out.push_str(&code[cursor..]);
}

fn assemble_bundle_code(prelude: &str, code: &str) -> String {
    let edits = audio_pass_import_edits(code);
    let extra: usize = edits.iter().map(|(_, _, text)| text.len()).sum();
    let mut out = String::with_capacity(prelude.len() + 1 + code.len() + extra);
    out.push_str(prelude);
    out.push('\n');
    if edits.is_empty() {
        out.push_str(code);
    } else {
        push_with_edits(&mut out, code, &edits);
    }
    out
}

#[cfg(test)]
fn wrap_audio_pass_imports(code: &str) -> String {
    let edits = audio_pass_import_edits(code);
    if edits.is_empty() {
        return code.to_owned();
    }
    let extra: usize = edits.iter().map(|(_, _, text)| text.len()).sum();
    let mut out = String::with_capacity(code.len() + extra);
    push_with_edits(&mut out, code, &edits);
    out
}

// why: QuickJS seeds Math.random from the wall clock, which would make frames differ between runs.
fn prelude(seed: u64) -> String {
    let seed = if seed == 0 { 0x9e37_79b9 } else { seed };
    format!(
        r#"(() => {{
  let seed = 0x{seed:x};
  const next = () => {{
    seed ^= seed << 13; seed >>>= 0;
    seed ^= seed >>> 17;
    seed ^= seed << 5; seed >>>= 0;
    return seed;
  }};
  Math.random = () => (next() * 0x200000 + (next() >>> 11)) / 9007199254740992;
}})();"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_named_like_a_component_is_named_as_the_cause() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nsh.json"), "{}").unwrap();
        let entry = dir.path().join("main.tsx");
        let code = r##"import { mount } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

type Look = { color: string };

function Scene() {
  return <Look color="#ff5b3a" />;
}

export function Look(props: Look) {
  return <AbsoluteFill style={{ backgroundColor: props.color }} />;
}

mount(() => <Composition id="main" width={32} height={18} fps={30} durationInFrames={1} component={Scene} />);
"##;
        std::fs::write(&entry, code).unwrap();
        let refused = |entry: &Path| {
            let Err(error) = compile(entry) else { panic!("the composition bundled") };
            error.to_string()
        };
        let error = refused(&entry);
        assert!(
            error.contains("<Look>: NSH's JSX compiler cannot use a name that is both a type and a value"),
            "{error}"
        );
        assert!(error.contains("for example to LookProps"), "{error}");
        std::fs::write(&entry, code.replace("function Look(", "function Other(")).unwrap();
        let error = refused(&entry);
        assert!(error.contains("<Look> names nothing in scope"), "{error}");
    }

    #[test]
    fn relative_paths_walk_up_to_a_common_ancestor() {
        let root = std::env::temp_dir().join(format!("supermotion-relative-{}", std::process::id()));
        let base = root.join("a/b");
        let target = root.join("a/c/file.tsx");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "").unwrap();
        let relative = relative_path(&base, &target).unwrap();
        assert_eq!(relative, PathBuf::from("../c/file.tsx"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_module_cache_is_written_once_and_linked_into_each_build() {
        let root = tempfile::tempdir().unwrap();
        let cache = super::module_cache(root.path()).unwrap();
        let index = cache.join("supermotion/index.tsx");
        std::fs::write(&index, "marked").unwrap();
        assert_eq!(super::module_cache(root.path()).unwrap(), cache);
        assert_eq!(std::fs::read_to_string(&index).unwrap(), "marked", "a second build reuses the cache");
        let caches = std::fs::read_dir(root.path()).unwrap().count();
        assert_eq!(caches, 1, "no staging directory is left behind");

        std::fs::write(&index, super::TSX_FILES[0].1).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        super::link_modules(&cache, scratch.path(), true, None).unwrap();
        for (dir, groups) in super::MODULE_DIRS {
            for (name, source) in groups.iter().copied().flatten() {
                assert_eq!(
                    std::fs::read_to_string(scratch.path().join(dir).join(name)).unwrap(),
                    *source,
                    "{dir}/{name}"
                );
            }
        }
    }

    #[test]
    fn the_source_map_moves_down_by_the_preludes_lines() {
        let map = r#"{"version":3,"sources":["video.tsx"],"mappings":"AAAA;AACA"}"#;
        let shifted: Value = serde_json::from_str(&shift_source_map(map, 10).expect("a map")).expect("JSON");
        assert_eq!(shifted["mappings"], json!(";;;;;;;;;;AAAA;AACA"));
        assert_eq!(shifted["sources"], json!(["video.tsx"]));
        assert_eq!(shift_source_map("not JSON", 1), None);

        let with_content = r#"{"version":3,"sources":["video.tsx"],"sourcesContent":["const s = '\"mappings\":\"fake\"';"],"mappings":"AAAA"}"#;
        let shifted2: Value = serde_json::from_str(&shift_source_map(with_content, 3).expect("a map")).expect("JSON");
        assert_eq!(shifted2["mappings"], json!(";;;AAAA"));
        assert_eq!(shifted2["sourcesContent"], json!(["const s = '\"mappings\":\"fake\"';"]));
    }

    #[test]
    fn lazy_source_map_symbolication_matches_eager_rewrite_byte_for_byte() {
        let scratch = Path::new("/tmp/build");
        let app = Path::new("/work/app");
        let raw = r#"{"version":3,"sources":["../../work/app/ui/card.tsx"],"mappings":"AAAA,KAAK"}"#;
        let prelude_lines = 8;
        let stack = "TypeError: boom\n    at render (bundle.js:9:6)";

        let eager_map = rewrite_source_map(raw, prelude_lines, |name| project_name(scratch, app, name)).unwrap();
        let eager = nsh_engine::symbolicate(&eager_map, stack);

        let lazy = LazySourceMap::new(raw.to_owned(), prelude_lines, scratch.to_path_buf(), app.to_path_buf());
        assert!(lazy.rewritten.get().is_none(), "source map rewrite is deferred until first error");
        let lazy_out = lazy.symbolicate(stack);
        assert!(lazy.rewritten.get().is_some(), "source map rewrite is cached after first error");
        assert_eq!(lazy_out, eager);
        assert_eq!(lazy_out, "TypeError: boom\n    at render (ui/card.tsx:1:6)");
    }

    #[test]
    fn sources_are_named_from_the_project_and_the_library() {
        let (scratch, app) = (Path::new("/tmp/build"), Path::new("/work/app"));
        assert_eq!(project_name(scratch, app, "../../work/app/ui/card.tsx"), "ui/card.tsx");
        assert_eq!(project_name(scratch, app, "../../work/shared/lib.ts"), "/work/shared/lib.ts");
        assert_eq!(project_name(scratch, app, ".slim/supermotion/index.tsx"), "supermotion/index.tsx");
        let cached = format!("../{}/supermotion/math.ts", module_cache_name());
        assert_eq!(project_name(scratch, app, &cached), "supermotion/math.ts");

        let map = r#"{"version":3,"sourcesContent":["\"sources\":[]"],"sources":["a.tsx",null],"mappings":"AAAA"}"#;
        let renamed: Value = serde_json::from_str(&rename_sources(map, |name| format!("x/{name}")).unwrap()).unwrap();
        assert_eq!(renamed["sources"], json!(["x/a.tsx", null]));
        assert_eq!(renamed["mappings"], json!("AAAA"));
    }

    #[test]
    fn app_uses_gl_transitions_conservatively_checks_aliases_and_bare_imports() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("video.tsx");
        std::fs::write(
            &entry,
            r#"import { mount } from "nsh";
import { Composition } from "supermotion";
export default Composition;
mount(() => null);
"#,
        )
        .unwrap();
        let empty = Map::new();
        assert!(!app_uses_gl_transitions(dir.path(), &entry, &empty));

        let mut with_alias = Map::new();
        with_alias.insert("resolve".to_owned(), json!({ "alias": { "@shared": "../shared/transitions.ts" } }));
        assert!(app_uses_gl_transitions(dir.path(), &entry, &with_alias));

        let bare = dir.path().join("bare.tsx");
        std::fs::write(&bare, r#"import { transition } from "some-pkg"; export default transition;"#).unwrap();
        assert!(app_uses_gl_transitions(dir.path(), &bare, &empty));
    }

    #[test]
    fn gl_transition_use_slices_static_literal_calls_and_falls_back_conservatively() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("helper.ts");
        std::fs::write(&helper, "export const label = 'ok';\n").unwrap();
        let single = dir.path().join("single.tsx");
        std::fs::write(
            &single,
            r#"import { mount } from "nsh";
import { Composition, glTransition } from "supermotion";
import { label } from "./helper";
export const t = glTransition("Shatter", { shards: 4 });
export const u = glTransition("HeartWipe");
export { Composition, label };
mount(() => null);
"#,
        )
        .unwrap();
        let empty = Map::new();
        match gl_transition_use(dir.path(), &single, &empty) {
            GlTransitionUse::Subset(sliced) => {
                assert!(sliced.contains("  Shatter: {\n"));
                assert!(sliced.contains("  HeartWipe: {\n"));
                assert!(!sliced.contains("  Accordion: {\n"));
                assert!(sliced.len() < gl_transitions_source().len() / 5);
            }
            _ => panic!("expected static subset"),
        }

        let dir_dyn = tempfile::tempdir().unwrap();
        let dynamic = dir_dyn.path().join("dynamic.tsx");
        std::fs::write(
            &dynamic,
            r#"import { glTransition } from "supermotion";
export const make = (name: any) => glTransition(name);
"#,
        )
        .unwrap();
        assert!(matches!(gl_transition_use(dir_dyn.path(), &dynamic, &empty), GlTransitionUse::All));

        let dir_typo = tempfile::tempdir().unwrap();
        let typo = dir_typo.path().join("typo.tsx");
        std::fs::write(
            &typo,
            r#"import { glTransition } from "supermotion";
export const bad = glTransition("PageCurl");
"#,
        )
        .unwrap();
        assert!(matches!(gl_transition_use(dir_typo.path(), &typo, &empty), GlTransitionUse::All));

        let dir_alias = tempfile::tempdir().unwrap();
        let aliased = dir_alias.path().join("aliased.tsx");
        std::fs::write(
            &aliased,
            r#"import { glTransition as gt } from "supermotion";
export const bad = gt("Shatter");
"#,
        )
        .unwrap();
        assert!(matches!(gl_transition_use(dir_alias.path(), &aliased, &empty), GlTransitionUse::All));

        let scratch = tempfile::tempdir().unwrap();
        let cache = super::module_cache(scratch.path()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let mut only_shatter = FxHashSet::default();
        only_shatter.insert("Shatter".to_owned());
        let sliced = slice_gl_transitions(&only_shatter).unwrap();
        super::link_modules(&cache, out.path(), true, Some(&sliced)).unwrap();
        assert_eq!(std::fs::read_to_string(out.path().join("supermotion/gl-transitions.ts")).unwrap(), sliced);
        assert!(out.path().join("supermotion/index.tsx").is_file());
    }

    #[test]
    fn the_prelude_seeds_a_usable_generator() {
        let text = prelude(0);
        assert!(text.contains("let seed = 0x9e3779b9"));
        assert!(text.contains("Math.random"));
        assert!(prelude(7).contains("0x7"));
    }

    #[test]
    fn a_specifier_walks_up_from_its_directory_to_the_file() {
        assert_eq!(
            relative_specifier("/app/.supermotion/preview", "/app/video.tsx").as_deref(),
            Some("../../video.tsx")
        );
        assert_eq!(relative_specifier("/app", "/app/lib/hello.tsx").as_deref(), Some("./lib/hello.tsx"));
        assert_eq!(relative_specifier("/a/b", "/a/c/file.tsx").as_deref(), Some("../c/file.tsx"));
    }

    #[test]
    fn windows_specifiers_are_the_same_with_or_without_the_verbatim_prefix() {
        let plain = r"C:\app\.supermotion\preview";
        let verbatim = r"\\?\C:\app\.supermotion\preview";
        assert_eq!(relative_specifier(plain, r"C:\app\video.tsx").as_deref(), Some("../../video.tsx"));
        assert_eq!(relative_specifier(verbatim, r"\\?\C:\app\video.tsx").as_deref(), Some("../../video.tsx"));
        assert_eq!(relative_specifier(r"c:\app", r"C:\app\video.tsx").as_deref(), Some("./video.tsx"));
        let share = r"\\?\UNC\srv\share\app";
        assert_eq!(relative_specifier(share, r"\\?\UNC\srv\share\video.tsx").as_deref(), Some("../video.tsx"));
    }

    #[test]
    fn a_file_on_another_drive_or_server_has_no_specifier() {
        assert_eq!(relative_specifier(r"C:\app", r"D:\video.tsx"), None);
        assert_eq!(relative_specifier(r"\\a\share\app", r"\\b\share\video.tsx"), None);
    }

    #[test]
    fn the_verbatim_prefix_comes_off_windows_paths() {
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\C:\app\video.tsx")), PathBuf::from(r"C:\app\video.tsx"));
        assert_eq!(
            strip_verbatim(PathBuf::from(r"\\?\UNC\srv\share\video.tsx")),
            PathBuf::from(r"\\srv\share\video.tsx")
        );
        assert_eq!(strip_verbatim(PathBuf::from("/app/video.tsx")), PathBuf::from("/app/video.tsx"));
    }

    #[test]
    fn tailored_index_includes_only_referenced_submodules_and_falls_back_conservatively() {
        let dir = tempfile::tempdir().unwrap();
        let simple = dir.path().join("simple.tsx");
        std::fs::write(
            &simple,
            r#"import { mount, View } from "nsh";
import { Composition, useCurrentFrame } from "supermotion";
mount(() => <Composition id="c" width={320} height={180} fps={30} durationInFrames={10} component={() => <View />} />);
"#,
        )
        .unwrap();
        let slim = super::tailored_index(&simple).expect("simple entry gets a tailored index");
        assert!(!slim.contains("./geo"), "unused geo module is omitted");
        assert!(!slim.contains("./charts"), "unused charts module is omitted");
        assert!(!slim.contains("./three"), "unused three module is omitted");
        assert!(!slim.contains("./artistic"), "unused artistic module is omitted");
        assert!(!slim.contains("/gl-transition"), "the shader table is loaded only when a video asks for it");

        let shader = dir.path().join("shader.tsx");
        std::fs::write(
            &shader,
            r#"import { glTransition } from "supermotion"; export default glTransition("Shatter");"#,
        )
        .unwrap();
        let slim_shader = super::tailored_index(&shader).expect("a shader entry gets a tailored index");
        assert!(slim_shader.contains("../../supermotion/gl-transition"), "the used shader module is kept");

        let three = dir.path().join("three.tsx");
        std::fs::write(
            &three,
            r#"import { mount } from "nsh";
import { Composition, Scene3D, Mesh, type Camera3D } from "supermotion";
mount(() => <Composition id="c" width={320} height={180} fps={30} durationInFrames={10} component={() => <Scene3D width={10} height={10} camera={{ position: [0,0,5], target: [0,0,0] }}><Mesh geometry="box" /></Scene3D>} />);
"#,
        )
        .unwrap();
        let slim_3d = super::tailored_index(&three).expect("3D entry gets a tailored index");
        assert!(slim_3d.contains("../../supermotion/three"), "used three module is kept");
        assert!(!slim_3d.contains("./geo"), "unused geo module is omitted");
        assert!(!slim_3d.contains("./charts"), "unused charts module is omitted");

        let helper = dir.path().join("helper.tsx");
        std::fs::write(&helper, r#"import { BarChart } from "supermotion"; export const chart = BarChart;"#).unwrap();
        let multi = dir.path().join("multi.tsx");
        std::fs::write(
            &multi,
            r#"import { Composition } from "supermotion";
import { chart } from "./helper";
export { Composition, chart };
"#,
        )
        .unwrap();
        let slim_multi = super::tailored_index(&multi).expect("local imports are followed");
        assert!(slim_multi.contains("../../supermotion/charts"), "helper's charts import is included");
        assert!(!slim_multi.contains("./geo"), "unused geo module is omitted");

        let star = dir.path().join("star.tsx");
        std::fs::write(&star, r#"import * as M from "supermotion"; export default M;"#).unwrap();
        assert!(super::tailored_index(&star).is_none(), "namespace import falls back to full index");

        let unknown = dir.path().join("unknown.tsx");
        std::fs::write(&unknown, r#"import { DoesNotExist } from "supermotion"; export default DoesNotExist;"#)
            .unwrap();
        assert!(super::tailored_index(&unknown).is_none(), "unknown symbol falls back to full index");

        let multiline = dir.path().join("multiline.tsx");
        std::fs::write(
            &multiline,
            "import { mount, Text, View } from \"nsh\";\n\
import { Composition, Scene3D, Mesh } from \"supermotion\";\n\
const re = /[\"']/g;\n\
function Comp() {\n\
  return (\n\
    <View>\n\
      <Text>{re.source}</Text>\n\
      <Scene3D width={10} height={10} camera={{ position: [0,0,5], target: [0,0,0] }}>\n\
        <Mesh geometry=\"box\" />\n\
      </Scene3D>\n\
    </View>\n\
  );\n\
}\n\
mount(() => <Composition id=\"c\" width={320} height={180} fps={30} durationInFrames={10} component={Comp} />);\n",
        )
        .unwrap();
        let slim_ml = super::tailored_index(&multiline).expect("multiline JSX with regex gets a tailored index");
        assert!(slim_ml.contains("../../supermotion/three"));
        assert!(!slim_ml.contains("./geo"));

        let external = dir.path().join("external.tsx");
        std::fs::write(
            &external,
            r#"import { foo } from "some-pkg"; import { Composition } from "supermotion"; export { foo, Composition };"#,
        )
        .unwrap();
        assert!(super::tailored_index(&external).is_none(), "external package import falls back to full index");

        let cjs = dir.path().join("cjs.tsx");
        std::fs::write(&cjs, r#"const m = require("supermotion"); export default m;"#).unwrap();
        assert!(super::tailored_index(&cjs).is_none(), "CommonJS require falls back to full index");

        let jsx_apostrophes = dir.path().join("apostrophes.tsx");
        std::fs::write(
            &jsx_apostrophes,
            "import { mount, Text, View } from \"nsh\";\n\
import { Composition } from \"supermotion\";\n\
function Comp() {\n\
  return <View><Text>don't</Text>\n\
  <Text>can't</Text></View>;\n\
}\n\
mount(() => <Composition id=\"c\" width={10} height={10} fps={30} durationInFrames={1} component={Comp} />);\n",
        )
        .unwrap();
        assert!(
            super::tailored_index(&jsx_apostrophes).is_none(),
            "multiline unclosed quotes from JSX apostrophes fall back safely instead of swallowing lines"
        );
    }

    #[test]
    fn static_sdk_hash_and_catalog_match_module_sources() {
        let mut hasher = blake3::Hasher::new();
        for (dir, groups) in MODULE_DIRS {
            for (name, source) in groups.iter().copied().flatten() {
                for part in [dir, name, source] {
                    hasher.update(&(part.len() as u64).to_le_bytes());
                    hasher.update(part.as_bytes());
                }
            }
        }
        let expected = format!("supermotion-modules-{}", &hasher.finalize().to_hex()[..16]);
        assert_eq!(MODULE_CACHE_NAME, expected);
        assert_eq!(MODULE_CACHE_NAME_NO_GL, format!("{expected}-nogl"));
        assert!(INDEX_ALL_EXPORTS.windows(2).all(|w| w[0] < w[1]));
        for clause in INDEX_REEXPORTS {
            assert!(clause.exports.windows(2).all(|w| w[0] < w[1]));
            for name in clause.exports {
                assert!(INDEX_ALL_EXPORTS.binary_search(name).is_ok(), "{name} missing from INDEX_ALL_EXPORTS");
            }
        }
    }

    #[test]
    fn audio_pass_import_wrapper_handles_named_aliased_minified_and_namespace_forms() {
        let named = "import { Canvas, mount } from \"nsh\";\nimport { bindProp as _$bindProp } from \"nsh:rt\";\nconst x = 1;\n";
        let wrapped = super::wrap_audio_pass_imports(named);
        assert_eq!(wrapped.lines().count(), named.lines().count());
        assert!(wrapped.contains("Canvas as __sm_canvas_0"), "{wrapped}");
        assert!(wrapped.contains("function Canvas(p)"), "{wrapped}");
        assert!(wrapped.contains("bindProp as __sm_bindProp_1"), "{wrapped}");
        assert!(wrapped.contains("function _$bindProp(n,k,g)"), "{wrapped}");

        let aliased = "import { Canvas as MyCanvas } from \"nsh/canvas\"\nexport default MyCanvas;\n";
        let wrapped_aliased = super::wrap_audio_pass_imports(aliased);
        assert_eq!(wrapped_aliased.lines().count(), aliased.lines().count());
        assert!(wrapped_aliased.contains(";function MyCanvas(p)"), "{wrapped_aliased}");

        let minified = "import{Canvas as t,View as v}from\"nsh\";import{bindProp as b}from\"nsh:rt\";const y=t;";
        let wrapped_min = super::wrap_audio_pass_imports(minified);
        assert_eq!(wrapped_min.lines().count(), minified.lines().count());
        assert!(wrapped_min.contains("Canvas as __sm_canvas_0"), "{wrapped_min}");
        assert!(wrapped_min.contains("function t(p)"), "{wrapped_min}");
        assert!(wrapped_min.contains("bindProp as __sm_bindProp_1"), "{wrapped_min}");
        assert!(wrapped_min.contains("function b(n,k,g)"), "{wrapped_min}");

        let ns = "import * as nsh from \"nsh\";\nconst c = nsh.Canvas;\n";
        let wrapped_ns = super::wrap_audio_pass_imports(ns);
        assert_eq!(wrapped_ns.lines().count(), ns.lines().count());
        assert!(
            wrapped_ns.contains("import * as __sm_nsh_0 from \"nsh\";const nsh=new Proxy(__sm_nsh_0"),
            "{wrapped_ns}"
        );

        let allocator = oxc::allocator::Allocator::default();
        for sample in [&wrapped, &wrapped_aliased, &wrapped_min, &wrapped_ns] {
            let parsed = oxc::parser::Parser::new(&allocator, sample, oxc::span::SourceType::mjs()).parse();
            assert!(parsed.diagnostics.is_empty(), "invalid JS: {sample}\n{:?}", parsed.diagnostics);
        }
    }

    #[test]
    fn legacy_threejs_allows_unrelated_dynamic_import_with_three_string_and_node_modules() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/three")).unwrap();
        std::fs::write(
            dir.path().join("node_modules/three/package.json"),
            r#"{"name":"three","version":"0.170.0","main":"index.js"}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("node_modules/three/index.js"), "export class Scene {}\n").unwrap();
        let entry = dir.path().join("video.tsx");
        std::fs::write(
            &entry,
            r##"
import { mount, View } from "nsh";
import { AbsoluteFill, Composition } from "supermotion";

const countLabel = "three";
export async function loadPlugin(spec: string) {
  void countLabel;
  return import(spec);
}

mount(() => (
  <Composition
    id="ok"
    width={64}
    height={64}
    fps={30}
    durationInFrames={1}
    component={() => <AbsoluteFill><View style={{ width: 64, height: 64 }} /></AbsoluteFill>}
  />
));
"##,
        )
        .unwrap();
        compile_with(&entry, &CompileOptions { minify: true, ..CompileOptions::default() })
            .expect("unrelated string \"three\" + dynamic import(spec) with node_modules/three must compile");
    }

    #[test]
    fn bundled_legacy_threejs_scan_is_minify_safe_without_region_markers() {
        let dir = tempfile::tempdir().unwrap();
        let entry = dir.path().join("video.tsx");
        let empty = FxHashSet::default();
        let minified =
            r#"const a="three";export async function load(){return import(a);}export const r=new WebGLRenderer();"#;
        let err = super::check_bundled_legacy_threejs(&[], &[], minified, dir.path(), &entry, &empty)
            .expect_err("minified bundle with legacy threejs must be rejected without //#region")
            .to_string();
        assert!(err.contains("ERR_LEGACY_THREEJS_UNSUPPORTED"), "{err}");

        let spoofed = "//#region wrapper.tsx\nconst r = new WebGLRenderer();\n//#endregion\n";
        let err = super::check_bundled_legacy_threejs(&[], &[], spoofed, dir.path(), &entry, &empty)
            .expect_err("spoofed //#region wrapper.tsx must not hide legacy threejs")
            .to_string();
        assert!(err.contains("ERR_LEGACY_THREEJS_UNSUPPORTED"), "{err}");

        let safe_minified = r#"class WebGLRenderer{}export const r=new WebGLRenderer();"#;
        super::check_bundled_legacy_threejs(&[], &[], safe_minified, dir.path(), &entry, &empty)
            .expect("minified local WebGLRenderer must not false positive");
    }
}
