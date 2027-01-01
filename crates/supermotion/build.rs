use std::{
    collections::BTreeSet,
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const TSX_FILE_NAMES: &[&str] = &[
    "index.tsx",
    "captions.tsx",
    "kit.ts",
    "path-tools.tsx",
    "text-outline.ts",
    "pixels.ts",
    "canvas-compat.ts",
    "bake.ts",
    "physics.ts",
    "sim.ts",
    "crowd.tsx",
    "rope.ts",
    "shatter.ts",
    "timing.ts",
    "easing.ts",
    "color.ts",
    "color-parse.ts",
    "style.ts",
    "noise.ts",
    "keyframes.ts",
    "motion.ts",
    "animate.tsx",
    "timeline.ts",
    "camera.tsx",
    "caption-io.ts",
    "graphemes.ts",
    "text-layout.ts",
    "text.tsx",
    "text-animator.tsx",
    "text-motion.ts",
    "motion-text.tsx",
    "path.ts",
    "path-grammar.ts",
    "affine.ts",
    "svg-paint.ts",
    "svg.ts",
    "svg-vertices.ts",
    "svg-image.ts",
    "svg-css.ts",
    "svg-xml.ts",
    "hatch.ts",
    "stroke.ts",
    "shapes.tsx",
    "beam.tsx",
    "rig.tsx",
    "audio-data.tsx",
    "audio-mix.ts",
    "sfx.ts",
    "lipsync.ts",
    "layer.tsx",
    "effects.tsx",
    "artistic.tsx",
    "charts.tsx",
    "code.tsx",
    "blocks.tsx",
    "icons.ts",
    "schema.ts",
    "host.ts",
    "math.ts",
    "wgsl.ts",
    "stack.tsx",
    "transitions.tsx",
    "gl-transition.ts",
    "gl-transitions.ts",
    "video.tsx",
    "gain.ts",
    "lottie.tsx",
    "springs.ts",
    "three.tsx",
    "copies.ts",
    "shot3d.tsx",
    "look3d.tsx",
    "ink3d.tsx",
    "portal3d.tsx",
    "facerig.ts",
    "motion3d.tsx",
    "cut.ts",
    "fracture.ts",
    "pieces3d.tsx",
    "deform.ts",
    "shape-json.ts",
    "runtime-shader.tsx",
    "glossy.tsx",
    "morph.tsx",
    "tex.tsx",
    "geo.tsx",
    "geo-data.ts",
    "fonts.ts",
    "narration.tsx",
    "styles.ts",
    "theme.tsx",
];

const PLAYER_FILE_NAMES: &[&str] = &["player.tsx", "playback.ts"];
const WEBGPU_SHIM_NAMES: &[&str] = &["webgpu.tsx"];
const PACKAGE_META_ENTRIES: &[(&str, &str)] =
    &[("package.json", r#"{"sideEffects":["./host.ts","./webgpu.tsx","./preview.ts"]}"#)];

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let package = webgpu_package(&manifest.join("Cargo.toml"));
    let mut files = Vec::new();
    collect(&package.join("tsx"), &["ts", "tsx"], &mut files);
    files.push(package.join("nsh.json"));
    files.sort();
    let entries = embedded(&package, &files);
    let out = out_dir.join("webgpu_tsx.rs");
    fs::write(out, format!("pub(crate) const WEBGPU_TSX: &[(&str, &str)] = &[\n{entries}];\n"))
        .expect("writing the nsh-webgpu module list");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", package.join("tsx").display());
    println!("cargo:rerun-if-changed={}", package.join("nsh.json").display());
    for file in &files {
        println!("cargo:rerun-if-changed={}", file.display());
    }
    sdk_catalog(&manifest.join("../../tsx"), &package, &files, &out_dir);
    studio_page(&manifest.join("src"));
    registry(&manifest.join("../../registry"));
}

fn read_named_files(root: &Path, names: &[&str]) -> Vec<(String, String, PathBuf)> {
    names
        .iter()
        .map(|name| {
            let path = root.join(name);
            println!("cargo:rerun-if-changed={}", path.display());
            let source =
                fs::read_to_string(&path).unwrap_or_else(|error| panic!("reading {}: {error}", path.display()));
            ((*name).to_owned(), source, path)
        })
        .collect()
}

fn format_embedded_files(files: &[(String, String, PathBuf)]) -> String {
    files
        .iter()
        .map(|(name, _, path)| format!("    ({name:?}, include_str!({:?})),\n", path.to_string_lossy()))
        .collect()
}

fn sdk_catalog(tsx_root: &Path, webgpu_root: &Path, webgpu_files: &[PathBuf], out_dir: &Path) {
    let tsx_files = read_named_files(tsx_root, TSX_FILE_NAMES);
    let player_files = read_named_files(tsx_root, PLAYER_FILE_NAMES);
    let webgpu_shim = read_named_files(tsx_root, WEBGPU_SHIM_NAMES);
    let webgpu_sources: Vec<(String, String)> = webgpu_files
        .iter()
        .map(|path| {
            let relative =
                path.strip_prefix(webgpu_root).expect("a file under its root").to_string_lossy().replace('\\', "/");
            let source = fs::read_to_string(path).unwrap_or_else(|error| panic!("reading {}: {error}", path.display()));
            (relative, source)
        })
        .collect();

    let mut hasher = blake3::Hasher::new();
    let hash_part = |hasher: &mut blake3::Hasher, part: &str| {
        hasher.update(&(part.len() as u64).to_le_bytes());
        hasher.update(part.as_bytes());
    };
    for group in [&tsx_files, &player_files, &webgpu_shim] {
        for (name, source, _) in group {
            hash_part(&mut hasher, "supermotion");
            hash_part(&mut hasher, name);
            hash_part(&mut hasher, source);
        }
    }
    for (name, source) in PACKAGE_META_ENTRIES {
        hash_part(&mut hasher, "supermotion");
        hash_part(&mut hasher, name);
        hash_part(&mut hasher, source);
    }
    for (name, source) in &webgpu_sources {
        hash_part(&mut hasher, "nsh-webgpu");
        hash_part(&mut hasher, name);
        hash_part(&mut hasher, source);
    }
    let cache_name = format!("supermotion-modules-{}", &hasher.finalize().to_hex()[..16]);
    let cache_name_no_gl = format!("{cache_name}-nogl");

    let (core_body, reexports, all_exports) = build_index_catalog(&tsx_files);

    let mut out = String::new();
    writeln!(out, "pub(crate) const TSX_FILES: &[(&str, &str)] = &[\n{}];", format_embedded_files(&tsx_files))
        .expect("write");
    writeln!(out, "pub(crate) const PLAYER_FILES: &[(&str, &str)] = &[\n{}];", format_embedded_files(&player_files))
        .expect("write");
    writeln!(out, "const WEBGPU_SHIM: &[(&str, &str)] = &[\n{}];", format_embedded_files(&webgpu_shim)).expect("write");
    writeln!(out, "const PACKAGE_META: &[(&str, &str)] = &[").expect("write");
    for (name, source) in PACKAGE_META_ENTRIES {
        writeln!(out, "    ({name:?}, {source:?}),").expect("write");
    }
    writeln!(out, "];").expect("write");
    writeln!(out, "pub(crate) const MODULE_CACHE_NAME: &str = {cache_name:?};").expect("write");
    writeln!(out, "pub(crate) const MODULE_CACHE_NAME_NO_GL: &str = {cache_name_no_gl:?};").expect("write");
    writeln!(out, "pub(crate) const INDEX_CORE_BODY: &str = {core_body:?};").expect("write");
    writeln!(out, "pub(crate) struct StaticReexportClause {{").expect("write");
    writeln!(out, "    pub(crate) statement: &'static str,").expect("write");
    writeln!(out, "    pub(crate) exports: &'static [&'static str],").expect("write");
    writeln!(out, "}}").expect("write");
    writeln!(out, "pub(crate) const INDEX_REEXPORTS: &[StaticReexportClause] = &[").expect("write");
    for (statement, exports) in reexports {
        write!(out, "    StaticReexportClause {{ statement: {statement:?}, exports: &[").expect("write");
        for name in exports {
            write!(out, "{name:?}, ").expect("write");
        }
        writeln!(out, "] }},").expect("write");
    }
    writeln!(out, "];").expect("write");
    write!(out, "pub(crate) const INDEX_ALL_EXPORTS: &[&str] = &[").expect("write");
    for name in all_exports {
        write!(out, "{name:?}, ").expect("write");
    }
    writeln!(out, "];").expect("write");

    fs::write(out_dir.join("sdk_catalog.rs"), out).expect("writing the sdk catalog");
}

type ReexportEntry = (String, BTreeSet<String>);
type IndexCatalogData = (String, Vec<ReexportEntry>, BTreeSet<String>);

fn build_index_catalog(tsx_files: &[(String, String, PathBuf)]) -> IndexCatalogData {
    let source = &tsx_files[0].1;
    let mut core_lines = Vec::new();
    let mut reexports = Vec::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("export * from \"./")
            && let Some(module) = rest.strip_suffix("\";")
        {
            let mut exports = BTreeSet::new();
            let mut visited = BTreeSet::new();
            collect_module_exports(tsx_files, module, &mut exports, &mut visited);
            reexports.push((format!("export * from \"../../supermotion/{module}\";"), exports));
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
                let mut exports = BTreeSet::new();
                collect_braced_exports(inner, &mut exports);
                reexports.push((block.replace("from \"./", "from \"../../supermotion/"), exports));
                continue;
            }
            core_lines.push(block.replace("from \"./", "from \"../../supermotion/"));
            continue;
        }
        core_lines.push(line.replace("from \"./", "from \"../../supermotion/"));
    }
    let core_body = core_lines.join("\n");
    let mut all_exports = BTreeSet::new();
    collect_source_exports(&core_body, &mut all_exports);
    for (_, exports) in &reexports {
        all_exports.extend(exports.iter().cloned());
    }
    (core_body, reexports, all_exports)
}

fn find_tsx_module<'a>(tsx_files: &'a [(String, String, PathBuf)], module: &str) -> Option<&'a str> {
    let ts = format!("{module}.ts");
    let tsx = format!("{module}.tsx");
    tsx_files.iter().find(|(name, _, _)| *name == ts || *name == tsx).map(|(_, src, _)| src.as_str())
}

fn collect_module_exports(
    tsx_files: &[(String, String, PathBuf)],
    module: &str,
    out: &mut BTreeSet<String>,
    visited: &mut BTreeSet<String>,
) {
    if !visited.insert(module.to_owned()) {
        return;
    }
    let Some(source) = find_tsx_module(tsx_files, module) else {
        return;
    };
    collect_source_exports(source, out);
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("export * from \"./")
            && let Some(sub) = rest.strip_suffix("\";")
        {
            collect_module_exports(tsx_files, sub, out, visited);
        }
    }
}

fn collect_source_exports(source: &str, out: &mut BTreeSet<String>) {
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

fn collect_braced_exports(inner: &str, out: &mut BTreeSet<String>) {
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

fn registry(root: &Path) {
    let mut files = Vec::new();
    collect(root, &["json", "svg", "ts", "tsx"], &mut files);
    files.sort();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("registry_files.rs");
    fs::write(out, format!("const FILES: &[(&str, &str)] = &[\n{}];\n", embedded(root, &files)))
        .expect("writing the registry file list");
    println!("cargo:rerun-if-changed={}", root.display());
}

fn embedded(root: &Path, files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|path| {
            let relative = path.strip_prefix(root).expect("a file under its root").to_string_lossy().replace('\\', "/");
            format!("    ({relative:?}, include_str!({:?})),\n", path.to_string_lossy())
        })
        .collect()
}

fn studio_page(src: &Path) {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("studio_page.rs");
    let page = src.join("exact.html");
    let mut html = fs::read_to_string(&page).unwrap_or_else(|error| panic!("reading {}: {error}", page.display()));
    for (close, extension) in [("</style>", "css"), ("</script>", "js")] {
        let directory = src.join("studio");
        let mut files: Vec<PathBuf> = fs::read_dir(&directory)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == extension))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        let mut parts = Vec::with_capacity(files.len());
        for file in &files {
            println!("cargo:rerun-if-changed={}", file.display());
            parts.push(fs::read_to_string(file).unwrap_or_else(|error| panic!("reading {}: {error}", file.display())));
        }
        println!("cargo:rerun-if-changed={}", directory.display());
        html = html.replacen(close, &format!("{}\n{close}", parts.join("\n")), 1);
    }
    fs::write(out, format!("pub(crate) const PAGE: &str = {:?};\n", html)).expect("writing the studio page");
    println!("cargo:rerun-if-changed={}", page.display());
}

fn lock_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn webgpu_package(manifest: &Path) -> PathBuf {
    let lock = manifest.parent().expect("a manifest has a directory").join("../../Cargo.lock");
    let cache = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("webgpu_package.cache");
    let key = fs::read(&lock).ok().map(|bytes| {
        println!("cargo:rerun-if-changed={}", lock.display());
        format!("{:016x}:{}", lock_hash(&bytes), bytes.len())
    });
    if let (Some(key), Ok(saved)) = (&key, fs::read_to_string(&cache))
        && let Some((cached_key, cached_path)) = saved.split_once('\n')
        && cached_key == key
    {
        let path = PathBuf::from(cached_path);
        if path.join("nsh.json").is_file() && path.join("tsx").is_dir() {
            return path;
        }
    }
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target = env::var("TARGET").expect("cargo sets TARGET");
    // why: without --filter-platform, cargo metadata --offline tries to fetch crates for other OS targets.
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--offline", "--filter-platform", &target, "--manifest-path"])
        .arg(manifest)
        .output()
        .expect("running cargo metadata");
    assert!(output.status.success(), "cargo metadata failed: {}", String::from_utf8_lossy(&output.stderr));
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let path = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|package| package["name"] == "nsh-webgpu")
        .and_then(|package| package["manifest_path"].as_str())
        .expect("nsh-webgpu is a dependency");
    let package = Path::new(path).parent().expect("a manifest has a directory").to_path_buf();
    if let Some(key) = key {
        let _ = fs::write(&cache, format!("{key}\n{}", package.display()));
    }
    package
}

fn collect(dir: &Path, extensions: &[&str], files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|error| panic!("reading {}: {error}", dir.display())) {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            collect(&path, extensions, files);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
        {
            files.push(path);
        }
    }
}
