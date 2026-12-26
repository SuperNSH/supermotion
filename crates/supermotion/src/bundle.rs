use std::{
    collections::VecDeque,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

use nsh_core::element::{Registry, description::SetDescription};
use rustc_hash::FxHashSet;
use serde_json::{Map, Value, json};

use crate::{error::Error, tsx_scan};

pub(crate) const TSX_FILES: &[(&str, &str)] = &[
    ("index.tsx", include_str!("../../../tsx/index.tsx")),
    ("captions.tsx", include_str!("../../../tsx/captions.tsx")),
    ("kit.ts", include_str!("../../../tsx/kit.ts")),
    ("path-tools.tsx", include_str!("../../../tsx/path-tools.tsx")),
    ("text-outline.ts", include_str!("../../../tsx/text-outline.ts")),
    ("bake.ts", include_str!("../../../tsx/bake.ts")),
    ("physics.ts", include_str!("../../../tsx/physics.ts")),
    ("sim.ts", include_str!("../../../tsx/sim.ts")),
    ("rope.ts", include_str!("../../../tsx/rope.ts")),
    ("shatter.ts", include_str!("../../../tsx/shatter.ts")),
    ("timing.ts", include_str!("../../../tsx/timing.ts")),
    ("easing.ts", include_str!("../../../tsx/easing.ts")),
    ("color.ts", include_str!("../../../tsx/color.ts")),
    ("color-parse.ts", include_str!("../../../tsx/color-parse.ts")),
    ("style.ts", include_str!("../../../tsx/style.ts")),
    ("noise.ts", include_str!("../../../tsx/noise.ts")),
    ("keyframes.ts", include_str!("../../../tsx/keyframes.ts")),
    ("motion.ts", include_str!("../../../tsx/motion.ts")),
    ("animate.tsx", include_str!("../../../tsx/animate.tsx")),
    ("timeline.ts", include_str!("../../../tsx/timeline.ts")),
    ("camera.tsx", include_str!("../../../tsx/camera.tsx")),
    ("caption-io.ts", include_str!("../../../tsx/caption-io.ts")),
    ("graphemes.ts", include_str!("../../../tsx/graphemes.ts")),
    ("text-layout.ts", include_str!("../../../tsx/text-layout.ts")),
    ("text.tsx", include_str!("../../../tsx/text.tsx")),
    ("text-animator.tsx", include_str!("../../../tsx/text-animator.tsx")),
    ("text-motion.ts", include_str!("../../../tsx/text-motion.ts")),
    ("motion-text.tsx", include_str!("../../../tsx/motion-text.tsx")),
    ("path.ts", include_str!("../../../tsx/path.ts")),
    ("path-grammar.ts", include_str!("../../../tsx/path-grammar.ts")),
    ("affine.ts", include_str!("../../../tsx/affine.ts")),
    ("svg-paint.ts", include_str!("../../../tsx/svg-paint.ts")),
    ("svg.ts", include_str!("../../../tsx/svg.ts")),
    ("svg-vertices.ts", include_str!("../../../tsx/svg-vertices.ts")),
    ("svg-css.ts", include_str!("../../../tsx/svg-css.ts")),
    ("svg-xml.ts", include_str!("../../../tsx/svg-xml.ts")),
    ("hatch.ts", include_str!("../../../tsx/hatch.ts")),
    ("stroke.ts", include_str!("../../../tsx/stroke.ts")),
    ("shapes.tsx", include_str!("../../../tsx/shapes.tsx")),
    ("beam.tsx", include_str!("../../../tsx/beam.tsx")),
    ("rig.tsx", include_str!("../../../tsx/rig.tsx")),
    ("audio-data.tsx", include_str!("../../../tsx/audio-data.tsx")),
    ("audio-mix.ts", include_str!("../../../tsx/audio-mix.ts")),
    ("sfx.ts", include_str!("../../../tsx/sfx.ts")),
    ("lipsync.ts", include_str!("../../../tsx/lipsync.ts")),
    ("layer.tsx", include_str!("../../../tsx/layer.tsx")),
    ("effects.tsx", include_str!("../../../tsx/effects.tsx")),
    ("charts.tsx", include_str!("../../../tsx/charts.tsx")),
    ("code.tsx", include_str!("../../../tsx/code.tsx")),
    ("blocks.tsx", include_str!("../../../tsx/blocks.tsx")),
    ("icons.ts", include_str!("../../../tsx/icons.ts")),
    ("schema.ts", include_str!("../../../tsx/schema.ts")),
    ("host.ts", include_str!("../../../tsx/host.ts")),
    ("math.ts", include_str!("../../../tsx/math.ts")),
    ("wgsl.ts", include_str!("../../../tsx/wgsl.ts")),
    ("stack.tsx", include_str!("../../../tsx/stack.tsx")),
    ("transitions.tsx", include_str!("../../../tsx/transitions.tsx")),
    ("gl-transition.ts", include_str!("../../../tsx/gl-transition.ts")),
    ("gl-transitions.ts", include_str!("../../../tsx/gl-transitions.ts")),
    ("video.tsx", include_str!("../../../tsx/video.tsx")),
    ("gain.ts", include_str!("../../../tsx/gain.ts")),
    ("lottie.tsx", include_str!("../../../tsx/lottie.tsx")),
    ("three.tsx", include_str!("../../../tsx/three.tsx")),
    ("runtime-shader.tsx", include_str!("../../../tsx/runtime-shader.tsx")),
    ("glossy.tsx", include_str!("../../../tsx/glossy.tsx")),
    ("morph.tsx", include_str!("../../../tsx/morph.tsx")),
    ("tex.tsx", include_str!("../../../tsx/tex.tsx")),
    ("geo.tsx", include_str!("../../../tsx/geo.tsx")),
    ("geo-data.ts", include_str!("../../../tsx/geo-data.ts")),
    ("fonts.ts", include_str!("../../../tsx/fonts.ts")),
    ("narration.tsx", include_str!("../../../tsx/narration.tsx")),
    ("styles.ts", include_str!("../../../tsx/styles.ts")),
    ("theme.tsx", include_str!("../../../tsx/theme.tsx")),
];

pub(crate) const PLAYER_FILES: &[(&str, &str)] = &[
    ("player.tsx", include_str!("../../../tsx/player.tsx")),
    ("playback.ts", include_str!("../../../tsx/playback.ts")),
];

const WEBGPU_SHIM: &[(&str, &str)] = &[("webgpu.tsx", include_str!("../../../tsx/webgpu.tsx"))];

const PACKAGE_META: &[(&str, &str)] =
    &[("package.json", r#"{"sideEffects":["./host.ts","./webgpu.tsx","./preview.ts"]}"#)];

include!(concat!(env!("OUT_DIR"), "/webgpu_tsx.rs"));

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

pub struct Bundle {
    pub(crate) engine: nsh_engine::Bundle,
    pub(crate) scratch: tempfile::TempDir,
    pub(crate) entry: PathBuf,
    pub(crate) asset_root: PathBuf,
    pub(crate) seed: u64,
    pub(crate) code: String,
    pub(crate) extensions: Extensions,
    pub(crate) studio: bool,
    pub(crate) user_files: Vec<PathBuf>,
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

    let scratch = tempfile::Builder::new()
        .prefix("supermotion-build-")
        .tempdir_in(scratch_root())
        .map_err(|e| Error::io("creating a build directory", e))?;
    if let Some(slim) = tailored_index(&entry) {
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
    write_scratch(scratch.path(), &app, &config, &entry)?;
    let wrapper = scratch.path().join("wrapper.tsx");
    link(wrapper, scratch, entry, &app, options)
}

#[doc(hidden)]
pub fn compile_in_place(entry: &Path) -> Result<Bundle, Error> {
    let entry = resolve_entry(entry)?;
    let app = app_root(&entry)?;
    let scratch = tempfile::Builder::new()
        .prefix("supermotion-build-")
        .tempdir_in(scratch_root())
        .map_err(|e| Error::io("creating a build directory", e))?;
    link(entry.clone(), scratch, entry, &app, &CompileOptions::default())
}

fn link(
    root: PathBuf,
    scratch: tempfile::TempDir,
    entry: PathBuf,
    app: &Path,
    options: &CompileOptions,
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
        let message = tsx_scan::locate_missing_exports(&e.to_string(), app, |name| lexical_join(&scratch_dir, name));
        let message = tsx_scan::explain_type_named_like_a_tag(message, app);
        Error::bundle(&entry, with_url_import_hint(message))
    })?;
    let user_files = user_files(&bundled.watch_files, &scratch_dir);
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
    let code = format!("{prelude}\n{}", bundled.code);
    let source_map = bundled
        .source_map
        .as_deref()
        .and_then(|map| rewrite_source_map(map, prelude.lines().count(), |name| project_name(&scratch_dir, app, name)));
    let used_ui_sets: Vec<SetDescription> =
        ui_sets.into_iter().filter(|set| bundled.natives.iter().any(|native| native == &set.specifier)).collect();
    let bytecode = nsh_js::compile_bytecode_with(&code, nsh_js::Strip::Source, &used_ui_sets)
        .map_err(|e| Error::bundle(&entry, e))?;
    let capabilities = bundled.capabilities.as_ref().map(|c| c.to_json().to_string());
    // SAFETY: the bytecode was compiled by this build from the app's sources.
    let mut engine = unsafe { nsh_engine::Bundle::bytecode(bytecode) }
        .with_capabilities_json(capabilities.as_deref())
        .map_err(|e| Error::bundle(&entry, e))?
        .with_links(bundled.links)
        .with_main_window(bundled.main_window.as_deref())
        .with_application(bundled.application.as_deref());
    if let Some(map) = source_map {
        engine = engine.with_source_map(Arc::<str>::from(map));
    }
    let asset_root = bundled.asset_root.clone();
    Ok(Bundle {
        engine,
        scratch,
        entry,
        asset_root,
        seed: options.seed,
        code,
        // why: nsh_base supplies theme token rules even when the entry imports no nsh/base component.
        extensions: options.extensions.clone(),
        studio: options.studio,
        user_files,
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

pub(crate) fn merged_config(app: &Path, entry: &Path) -> Result<Map<String, Value>, Error> {
    let path = app.join("nsh.json");
    let mut config = match nsh_bundler::app_dir::read(&path) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => map,
            Ok(_) => return Err(Error::bundle(entry, "nsh.json is not a JSON object")),
            Err(e) => return Err(Error::bundle(entry, format!("nsh.json: {e}"))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
        Err(e) => return Err(Error::io(format!("reading {}", path.display()), e)),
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

fn write_scratch(scratch: &Path, app: &Path, config: &Map<String, Value>, entry: &Path) -> Result<(), Error> {
    write_config(scratch, config, entry)?;
    let with_gl = app_uses_gl_transitions(app, entry, config);
    let cache = if with_gl { module_cache(&scratch_root())? } else { module_cache_no_gl(&scratch_root())? };
    link_modules(&cache, scratch, with_gl)?;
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
    if stripped == "wrapper.tsx" || stripped == ".slim/supermotion/index.tsx" {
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
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let mut hasher = blake3::Hasher::new();
        for (dir, groups) in MODULE_DIRS {
            for (name, source) in groups.iter().copied().flatten() {
                for part in [dir, name, source] {
                    hasher.update(&(part.len() as u64).to_le_bytes());
                    hasher.update(part.as_bytes());
                }
            }
        }
        format!("supermotion-modules-{}", &hasher.finalize().to_hex()[..16])
    })
}

const GL_TRANSITIONS_FILE: &str = "gl-transitions.ts";
const GL_TRANSITIONS_STUB: &str = "export const GL_TRANSITIONS = {};\n";
const MAX_GL_SCAN_FILES: usize = 512;

fn module_cache_name_no_gl() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| format!("{}-nogl", module_cache_name()))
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

fn app_uses_gl_transitions(app: &Path, entry: &Path, config: &Map<String, Value>) -> bool {
    if has_user_alias(config) {
        return true;
    }
    let mut visited = FxHashSet::default();
    let mut queue = VecDeque::new();
    queue.push_back(entry.to_path_buf());
    if !collect_app_scripts(app, &mut queue, MAX_GL_SCAN_FILES) {
        return true;
    }
    while let Some(file) = queue.pop_front() {
        let key = canonical(&file).unwrap_or(file);
        if !visited.insert(key.clone()) {
            continue;
        }
        if visited.len() > MAX_GL_SCAN_FILES {
            return true;
        }
        let Ok(meta) = std::fs::metadata(&key) else {
            return true;
        };
        if meta.len() as usize > MAX_SCAN_FILE_BYTES {
            return true;
        }
        let Ok(source) = std::fs::read_to_string(&key) else {
            return true;
        };
        if source.contains("glTransition") || source.contains("GL_TRANSITIONS") {
            return true;
        }
        let Some(tokens) = lex_code(&source) else {
            return true;
        };
        let parent = key.parent().unwrap_or(Path::new("."));
        if !scan_gl_specifiers(&tokens, parent, &mut queue) {
            return true;
        }
    }
    false
}

fn scan_gl_specifiers(tokens: &[Token], dir: &Path, queue: &mut VecDeque<PathBuf>) -> bool {
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i], Token::Ident(s) if s == "require")
            && matches!(tokens.get(i + 1), Some(Token::Punct('(')))
            && (i == 0 || !matches!(tokens.get(i - 1), Some(Token::Punct('.'))))
        {
            return false;
        }
        let is_import = matches!(&tokens[i], Token::Ident(s) if s == "import");
        let is_export = matches!(&tokens[i], Token::Ident(s) if s == "export");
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
            match &tokens[j] {
                Token::Punct('{') => depth += 1,
                Token::Punct('}') => depth = depth.saturating_sub(1),
                Token::Punct(';') if depth == 0 => break,
                Token::Ident(s) if depth == 0 && s == "from" => {
                    if matches!(tokens.get(j + 1), Some(Token::Str(_))) {
                        from_pos = Some(j);
                        break;
                    }
                }
                Token::Ident(s)
                    if depth == 0
                        && matches!(
                            s.as_str(),
                            "function" | "const" | "let" | "var" | "class" | "interface" | "enum"
                        ) =>
                {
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

fn link_modules(cache: &Path, scratch: &Path, with_gl: bool) -> Result<(), Error> {
    for (dir, groups) in MODULE_DIRS {
        let target_dir = scratch.join(dir);
        if link_module_dir(&cache.join(dir), &target_dir).is_ok() {
            continue;
        }
        for (name, source) in groups.iter().copied().flatten() {
            let to = target_dir.join(name);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io("creating the build directory", e))?;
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

struct ReexportClause {
    statement: String,
    exports: FxHashSet<String>,
}

struct IndexCatalog {
    core_body: String,
    reexports: Vec<ReexportClause>,
    all_exports: FxHashSet<String>,
}

fn index_catalog() -> &'static IndexCatalog {
    static CATALOG: OnceLock<IndexCatalog> = OnceLock::new();
    CATALOG.get_or_init(build_index_catalog)
}

fn build_index_catalog() -> IndexCatalog {
    let source = TSX_FILES[0].1;
    let mut core_lines = Vec::new();
    let mut reexports = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("export * from \"./")
            && let Some(module) = rest.strip_suffix("\";")
        {
            let mut exports = FxHashSet::default();
            let mut visited = FxHashSet::default();
            collect_module_exports(module, &mut exports, &mut visited);
            reexports
                .push(ReexportClause { statement: format!("export * from \"../../supermotion/{module}\";"), exports });
            continue;
        }
        if trimmed.starts_with("export {") || trimmed.starts_with("export type {") {
            let mut block = String::from(line);
            if !trimmed.contains('}') {
                for next in lines.by_ref() {
                    block.push('\n');
                    block.push_str(next);
                    if next.contains('}') {
                        break;
                    }
                }
            }
            if let Some(from_idx) = block.find("} from \"./") {
                let brace_start = block.find('{').unwrap_or(0) + 1;
                let inner = &block[brace_start..from_idx];
                let mut exports = FxHashSet::default();
                collect_braced_exports(inner, &mut exports);
                reexports.push(ReexportClause {
                    statement: block.replace("from \"./", "from \"../../supermotion/"),
                    exports,
                });
                continue;
            }
            core_lines.push(block.replace("from \"./", "from \"../../supermotion/"));
            continue;
        }
        core_lines.push(line.replace("from \"./", "from \"../../supermotion/"));
    }
    let core_body = core_lines.join("\n");
    let mut all_exports = FxHashSet::default();
    collect_source_exports(&core_body, &mut all_exports);
    for clause in &reexports {
        all_exports.extend(clause.exports.iter().cloned());
    }
    IndexCatalog { core_body, reexports, all_exports }
}

fn find_tsx_module(module: &str) -> Option<&'static str> {
    let ts = format!("{module}.ts");
    let tsx = format!("{module}.tsx");
    TSX_FILES.iter().find(|(name, _)| *name == ts || *name == tsx).map(|(_, src)| *src)
}

fn collect_module_exports(module: &str, out: &mut FxHashSet<String>, visited: &mut FxHashSet<String>) {
    if !visited.insert(module.to_owned()) {
        return;
    }
    let Some(source) = find_tsx_module(module) else {
        return;
    };
    collect_source_exports(source, out);
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("export * from \"./")
            && let Some(sub) = rest.strip_suffix("\";")
        {
            collect_module_exports(sub, out, visited);
        }
    }
}

fn collect_source_exports(source: &str, out: &mut FxHashSet<String>) {
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("export ") else {
            continue;
        };
        let rest = rest.strip_prefix("declare ").unwrap_or(rest);
        let rest = rest.strip_prefix("async ").unwrap_or(rest);
        for keyword in ["function ", "const ", "let ", "var ", "class ", "type ", "interface ", "enum "] {
            if let Some(after) = rest.strip_prefix(keyword) {
                let name: String =
                    after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect();
                if !name.is_empty() {
                    out.insert(name);
                }
                break;
            }
        }
        if rest.starts_with('{') || rest.starts_with("type {") {
            let mut block = String::from(rest);
            if !block.contains('}') {
                for next in lines.by_ref() {
                    block.push(' ');
                    block.push_str(next);
                    if next.contains('}') {
                        break;
                    }
                }
            }
            if let (Some(start), Some(end)) = (block.find('{'), block.find('}')) {
                collect_braced_exports(&block[start + 1..end], out);
            }
        }
    }
}

fn collect_braced_exports(inner: &str, out: &mut FxHashSet<String>) {
    for part in inner.split(',') {
        let item = part.trim();
        let item = item.strip_prefix("type ").map_or(item, str::trim);
        if item.is_empty() {
            continue;
        }
        let exported = item.split_once(" as ").map_or(item, |(_, alias)| alias).trim();
        if !exported.is_empty() {
            out.insert(exported.to_owned());
        }
    }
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

fn tailored_index(entry: &Path) -> Option<String> {
    let catalog = index_catalog();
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
        if !scan_module_imports(&source, parent, catalog, &mut needed, &mut queue) {
            return None;
        }
    }

    let mut out = String::with_capacity(catalog.core_body.len() + 512);
    out.push_str(&catalog.core_body);
    out.push('\n');
    for clause in &catalog.reexports {
        if needed.iter().any(|name| clause.exports.contains(name)) {
            out.push_str(&clause.statement);
            out.push('\n');
        }
    }
    Some(out)
}

#[derive(Clone, Debug)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

fn lex_code(source: &str) -> Option<Vec<Token>> {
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
        if b == b'/' && regex_allowed(tokens.last()) {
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
            let text = source.get(start..i)?.to_owned();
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
            tokens.push(Token::Ident(source[start..i].to_owned()));
            continue;
        }
        tokens.push(Token::Punct(b as char));
        i += 1;
    }
    Some(tokens)
}

fn regex_allowed(prev: Option<&Token>) -> bool {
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
                word.as_str(),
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

fn scan_module_imports(
    source: &str,
    dir: &Path,
    catalog: &IndexCatalog,
    needed: &mut FxHashSet<String>,
    queue: &mut VecDeque<PathBuf>,
) -> bool {
    let Some(tokens) = lex_code(source) else {
        return false;
    };
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i], Token::Ident(s) if s == "require")
            && matches!(tokens.get(i + 1), Some(Token::Punct('(')))
            && (i == 0 || !matches!(tokens.get(i - 1), Some(Token::Punct('.'))))
        {
            return false;
        }
        let is_import = matches!(&tokens[i], Token::Ident(s) if s == "import");
        let is_export = matches!(&tokens[i], Token::Ident(s) if s == "export");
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
            match &tokens[j] {
                Token::Punct('{') => depth += 1,
                Token::Punct('}') => depth = depth.saturating_sub(1),
                Token::Punct(';') if depth == 0 => break,
                Token::Ident(s) if depth == 0 && s == "from" => {
                    if matches!(tokens.get(j + 1), Some(Token::Str(_))) {
                        from_pos = Some(j);
                        break;
                    }
                }
                Token::Ident(s)
                    if depth == 0
                        && matches!(
                            s.as_str(),
                            "function" | "const" | "let" | "var" | "class" | "interface" | "enum"
                        ) =>
                {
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
        if spec == "supermotion" {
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
            if !(before.is_empty() || matches!(before, [Token::Ident(s)] if s == "type")) {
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
                if !catalog.all_exports.contains(&name) {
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
    let base = dir.join(spec);
    if base.is_file() {
        return Some(base);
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
        for index in ["index.tsx", "index.ts", "index.jsx", "index.js"] {
            let candidate = base.join(index);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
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
        super::link_modules(&cache, scratch.path(), true).unwrap();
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
}
