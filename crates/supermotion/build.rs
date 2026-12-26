use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let package = webgpu_package(&manifest.join("Cargo.toml"));
    let mut files = Vec::new();
    collect(&package.join("tsx"), &["ts", "tsx"], &mut files);
    files.push(package.join("nsh.json"));
    files.sort();
    let entries = embedded(&package, &files);
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("webgpu_tsx.rs");
    fs::write(out, format!("pub(crate) const WEBGPU_TSX: &[(&str, &str)] = &[\n{entries}];\n"))
        .expect("writing the nsh-webgpu module list");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", package.join("tsx").display());
    studio_page(&manifest.join("src"));
    registry(&manifest.join("../../registry"));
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
