#[cfg(any(target_os = "linux", test))]
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

#[cfg(target_os = "linux")]
const DEV_DIR: &str = "/dev";

#[cfg(any(target_os = "linux", test))]
const NVIDIA_EGL_LIB: &str = "libEGL_nvidia.so.0";

#[cfg(target_os = "linux")]
const DEFAULT_VK_API_VERSION: &str = "1.0.0";

#[cfg(target_os = "linux")]
const MAX_SIBLING_PRELOADS: usize = 8;

#[cfg(any(target_os = "linux", test))]
const DEFAULT_NVIDIA_EGL_PATHS: &[&str] = &[
    "/usr/lib64-nvidia/libEGL_nvidia.so.0",
    "/usr/local/nvidia/lib64/libEGL_nvidia.so.0",
    "/usr/local/nvidia/lib/libEGL_nvidia.so.0",
    "/usr/lib/x86_64-linux-gnu/nvidia/libEGL_nvidia.so.0",
    "/usr/lib/x86_64-linux-gnu/nvidia/current/libEGL_nvidia.so.0",
    "/usr/lib/x86_64-linux-gnu/libEGL_nvidia.so.0",
    "/usr/lib/aarch64-linux-gnu/libEGL_nvidia.so.0",
    "/usr/local/lib/libEGL_nvidia.so.0",
    "/lib/x86_64-linux-gnu/libEGL_nvidia.so.0",
    "/lib64/libEGL_nvidia.so.0",
    "/usr/lib64/libEGL_nvidia.so.0",
    "/usr/lib/libEGL_nvidia.so.0",
    "/run/opengl-driver/lib/libEGL_nvidia.so.0",
];

pub fn prepare_vulkan_icd() {
    #[cfg(target_os = "linux")]
    {
        static PREPARED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        PREPARED.get_or_init(probe_and_configure_linux_nvidia_icd);
    }
}

#[cfg(target_os = "linux")]
fn is_at_secure() -> bool {
    // SAFETY: getauxval has no preconditions and returns 0 when AT_SECURE is absent.
    unsafe { libc::getauxval(libc::AT_SECURE) != 0 }
}

// why: Vulkan loader splits VK_DRIVER_FILES on ':', so a TMPDIR containing ':' breaks manifest discovery.
#[cfg(any(target_os = "linux", test))]
fn safe_manifest_dir(temp_dir: &Path) -> PathBuf {
    if temp_dir.to_string_lossy().contains(':') { PathBuf::from("/tmp") } else { temp_dir.to_path_buf() }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, Default)]
struct IcdEnv<'a> {
    vk_driver_files: Option<&'a str>,
    vk_icd_filenames: Option<&'a str>,
    vk_add_driver_files: Option<&'a str>,
}

#[cfg(target_os = "linux")]
fn probe_and_configure_linux_nvidia_icd() {
    if is_at_secure() {
        return;
    }
    let vk_driver_files = std::env::var("VK_DRIVER_FILES").ok();
    let vk_icd_filenames = std::env::var("VK_ICD_FILENAMES").ok();
    let vk_add_driver_files = std::env::var("VK_ADD_DRIVER_FILES").ok();
    let ld_library_path = std::env::var("LD_LIBRARY_PATH").ok();
    let cwd = std::env::current_dir().ok();
    let home = std::env::var("HOME").ok();
    let xdg_config_home = std::env::var("XDG_CONFIG_HOME").ok();
    let xdg_config_dirs = std::env::var("XDG_CONFIG_DIRS").ok();
    let xdg_data_home = std::env::var("XDG_DATA_HOME").ok();
    let xdg_data_dirs = std::env::var("XDG_DATA_DIRS").ok();
    let icd_dirs = icd_search_dirs(
        home.as_deref(),
        xdg_config_home.as_deref(),
        xdg_config_dirs.as_deref(),
        xdg_data_home.as_deref(),
        xdg_data_dirs.as_deref(),
    );
    let candidates = candidate_nvidia_egl_paths_from(ld_library_path.as_deref(), cwd.as_deref());
    let manifest_dir = safe_manifest_dir(&std::env::temp_dir());
    let env = IcdEnv {
        vk_driver_files: vk_driver_files.as_deref(),
        vk_icd_filenames: vk_icd_filenames.as_deref(),
        vk_add_driver_files: vk_add_driver_files.as_deref(),
    };
    let Some(driver_files) = resolve_headless_nvidia_icd_checked(
        false,
        has_nvidia_device_node(Path::new(DEV_DIR)),
        env,
        &icd_dirs,
        &candidates,
        &manifest_dir,
        probe_vk_driver_version,
    ) else {
        return;
    };
    // SAFETY: called once inside OnceLock before Vulkan instance creation.
    unsafe {
        std::env::set_var("VK_DRIVER_FILES", &driver_files);
        std::env::set_var("VK_ICD_FILENAMES", &driver_files);
    }
}

#[cfg(any(target_os = "linux", test))]
fn format_vk_api_version(version: u32) -> String {
    format!("{}.{}.{}", version >> 22, (version >> 12) & 0x3ff, version & 0xfff)
}

#[cfg(target_os = "linux")]
fn last_dlerror() -> String {
    // SAFETY: dlerror returns NULL or a NUL-terminated thread-local diagnostic string.
    let err = unsafe { libc::dlerror() };
    if err.is_null() {
        return "unknown dlopen error".to_owned();
    }
    // SAFETY: err is non-null and NUL-terminated by POSIX dlerror.
    unsafe { std::ffi::CStr::from_ptr(err) }.to_string_lossy().into_owned()
}

// why: headless Linux NVIDIA drivers return NULL for vkCreateInstance via libGLX_nvidia.so.0, whereas libEGL_nvidia.so.0 exposes the GPU.
#[cfg(target_os = "linux")]
fn probe_vk_driver_version(library: &str) -> Option<String> {
    use std::ffi::{CString, c_char, c_void};

    type GetInstanceProcAddr = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void;
    type EnumerateInstanceVersion = unsafe extern "C" fn(*mut u32) -> i32;

    let lib_cstr = CString::new(library).ok()?;
    let lib_path = Path::new(library);
    let lib_dir = lib_path.is_absolute().then(|| lib_path.parent()).flatten();
    let mut preloaded = Vec::new();
    let mut attempted = HashSet::new();
    // why: RTLD_LAZY avoids rejecting optional X11/GL symbols in headless mode while still loading DT_NEEDED siblings.
    let handle = loop {
        // SAFETY: lib_cstr is a valid NUL-terminated path passed to POSIX dlopen.
        let handle = unsafe { libc::dlopen(lib_cstr.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            break handle;
        }
        let message = last_dlerror();
        let sibling = lib_dir
            .filter(|_| preloaded.len() < MAX_SIBLING_PRELOADS)
            .and_then(|dir| resolve_sibling_library(&message, dir))
            .filter(|path| attempted.insert(path.clone()));
        let Some(sibling_path) = sibling else {
            for open in preloaded {
                // SAFETY: each handle in preloaded was returned non-null by dlopen and is closed once.
                unsafe { libc::dlclose(open) };
            }
            return None;
        };
        let Ok(sibling_cstr) = CString::new(sibling_path.to_string_lossy().as_bytes()) else {
            continue;
        };
        // SAFETY: sibling_cstr is a valid NUL-terminated path inside lib_dir passed to POSIX dlopen.
        let sibling_handle = unsafe { libc::dlopen(sibling_cstr.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if !sibling_handle.is_null() {
            preloaded.push(sibling_handle);
        }
    };
    // SAFETY: handle is a live dlopen handle and the symbol name is NUL-terminated.
    let sym = unsafe { libc::dlsym(handle, c"vk_icdGetInstanceProcAddr".as_ptr()) };
    let version = if sym.is_null() {
        None
    } else {
        // SAFETY: Vulkan ICD ABI defines vk_icdGetInstanceProcAddr with this signature.
        let get_proc = unsafe { std::mem::transmute::<*mut c_void, GetInstanceProcAddr>(sym) };
        // SAFETY: querying vkCreateInstance with a NULL instance is valid per Vulkan ICD spec.
        let create_instance = unsafe { get_proc(std::ptr::null_mut(), c"vkCreateInstance".as_ptr()) };
        if create_instance.is_null() {
            None
        } else {
            // SAFETY: querying vkEnumerateInstanceVersion with a NULL instance is valid per Vulkan 1.1+ spec.
            let enumerate = unsafe { get_proc(std::ptr::null_mut(), c"vkEnumerateInstanceVersion".as_ptr()) };
            if enumerate.is_null() {
                Some(DEFAULT_VK_API_VERSION.to_owned())
            } else {
                // SAFETY: Vulkan ABI defines vkEnumerateInstanceVersion with this signature.
                let enumerate = unsafe { std::mem::transmute::<*mut c_void, EnumerateInstanceVersion>(enumerate) };
                let mut raw = 0u32;
                // SAFETY: raw is a valid writable u32 out-parameter.
                let status = unsafe { enumerate(&mut raw) };
                if status == 0 && raw != 0 {
                    Some(format_vk_api_version(raw))
                } else {
                    Some(DEFAULT_VK_API_VERSION.to_owned())
                }
            }
        }
    };
    // SAFETY: handle was returned non-null by dlopen above and is closed once.
    unsafe { libc::dlclose(handle) };
    if version.is_none() {
        for open in preloaded {
            // SAFETY: each handle in preloaded was returned non-null by dlopen and is closed once.
            unsafe { libc::dlclose(open) };
        }
    }
    version
}

#[cfg(any(target_os = "linux", test))]
fn is_nvidia_device_node_name(name: &str) -> bool {
    name.strip_prefix("nvidia").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(any(target_os = "linux", test))]
fn has_nvidia_device_node(dev_dir: &Path) -> bool {
    if let Ok(entries) = fs::read_dir(dev_dir) {
        let mut has_ctl = false;
        let mut has_caps_dir = false;
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            if let Some(name) = name.to_str() {
                if is_nvidia_device_node_name(name) {
                    return true;
                }
                if name == "nvidiactl" {
                    has_ctl = true;
                } else if name == "nvidia-caps" && entry.path().is_dir() {
                    has_caps_dir = true;
                }
            }
        }
        return has_ctl && has_caps_dir;
    }
    if (0..8).any(|index| dev_dir.join(format!("nvidia{index}")).exists()) {
        return true;
    }
    dev_dir.join("nvidiactl").exists() && dev_dir.join("nvidia-caps").is_dir()
}

#[cfg(any(target_os = "linux", test))]
fn missing_soname_from_dlerror(message: &str) -> Option<&str> {
    let (candidate, _) = message.split_once(": cannot open shared object file")?;
    let name = candidate.trim();
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }
    (name.starts_with("lib") && name.contains(".so")).then_some(name)
}

#[cfg(any(target_os = "linux", test))]
fn resolve_sibling_library(dlerror: &str, library_dir: &Path) -> Option<PathBuf> {
    let soname = missing_soname_from_dlerror(dlerror)?;
    let path = library_dir.join(soname);
    path.is_file().then_some(path)
}

#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IcdKind {
    Ignored,
    NonNvidia,
    NvidiaGlx,
    NvidiaOther,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default)]
struct ScannedIcds {
    nvidia_other_libraries: Vec<String>,
    glx_nvidia_libraries: Vec<String>,
    fallback_manifests: Vec<PathBuf>,
}

#[cfg(any(target_os = "linux", test))]
fn split_env_paths(value: Option<&str>) -> Vec<PathBuf> {
    value
        .into_iter()
        .flat_map(|raw| raw.split(':'))
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[cfg(any(target_os = "linux", test))]
fn effective_icd_override(vk_driver_files: Option<&str>, vk_icd_filenames: Option<&str>) -> Option<Vec<PathBuf>> {
    let driver_files = split_env_paths(vk_driver_files);
    if !driver_files.is_empty() {
        return Some(driver_files);
    }
    let icd_filenames = split_env_paths(vk_icd_filenames);
    (!icd_filenames.is_empty()).then_some(icd_filenames)
}

#[cfg(any(target_os = "linux", test))]
fn resolve_manifest_library_path(manifest_path: &Path, library_path: &str) -> String {
    let path = Path::new(library_path);
    if path.is_absolute() || !library_path.contains('/') {
        return library_path.to_owned();
    }
    match manifest_path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        Some(parent) => parent.join(path).to_string_lossy().into_owned(),
        None => library_path.to_owned(),
    }
}

#[cfg(any(target_os = "linux", test))]
fn broken_explicit_glx_override(paths: &[PathBuf], probe_library: &impl Fn(&str) -> Option<String>) -> bool {
    let mut libraries = Vec::with_capacity(paths.len());
    for path in paths {
        let Ok(text) = fs::read_to_string(path) else {
            return false;
        };
        let Some(raw_library) = parse_icd_library_path(&text) else {
            return false;
        };
        let library = resolve_manifest_library_path(path, &raw_library);
        if classify_icd_manifest(path, &library) != IcdKind::NvidiaGlx {
            return false;
        }
        libraries.push(library);
    }
    !libraries.is_empty() && !libraries.iter().any(|library| probe_library(library).is_some())
}

#[cfg(any(target_os = "linux", test))]
fn parse_icd_library_path(manifest_json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(manifest_json).ok()?;
    let path = value.get("ICD")?.get("library_path")?.as_str()?.trim();
    (!path.is_empty()).then(|| path.to_owned())
}

#[cfg(any(target_os = "linux", test))]
fn classify_icd_manifest(manifest_path: &Path, library_path: &str) -> IcdKind {
    let manifest_lower = manifest_path.to_string_lossy().to_ascii_lowercase();
    let lib_lower = library_path.to_ascii_lowercase();
    // why: Vulkan SC manifests share the NVIDIA prefix but cannot satisfy desktop Vulkan loaders.
    if manifest_lower.contains("vksc") || lib_lower.contains("vksc") {
        IcdKind::Ignored
    } else if !lib_lower.contains("nvidia") {
        IcdKind::NonNvidia
    } else if lib_lower.contains("libglx_nvidia") {
        IcdKind::NvidiaGlx
    } else {
        IcdKind::NvidiaOther
    }
}

#[cfg(any(target_os = "linux", test))]
fn push_unique_path(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if seen.insert(path.clone()) {
        out.push(path);
    }
}

#[cfg(any(target_os = "linux", test))]
fn candidate_nvidia_egl_paths_from(ld_library_path: Option<&str>, base_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(paths) = ld_library_path {
        for dir in paths.split(':').map(str::trim).filter(|entry| !entry.is_empty()) {
            let dir_path = Path::new(dir);
            let absolute_dir = if dir_path.is_absolute() {
                dir_path.to_path_buf()
            } else if let Some(base) = base_dir {
                base.join(dir_path)
            } else {
                continue;
            };
            push_unique_path(&mut out, &mut seen, absolute_dir.join(NVIDIA_EGL_LIB));
        }
    }
    for path in DEFAULT_NVIDIA_EGL_PATHS {
        push_unique_path(&mut out, &mut seen, PathBuf::from(path));
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn icd_search_dirs(
    home: Option<&str>,
    xdg_config_home: Option<&str>,
    xdg_config_dirs: Option<&str>,
    xdg_data_home: Option<&str>,
    xdg_data_dirs: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(dir) = xdg_config_home.filter(|value| !value.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(dir).join("vulkan/icd.d"));
    } else if let Some(home) = home.filter(|value| !value.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(home).join(".config/vulkan/icd.d"));
    }
    let config_dirs = xdg_config_dirs.filter(|value| !value.is_empty()).unwrap_or("/etc/xdg");
    for dir in config_dirs.split(':').filter(|entry| !entry.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(dir).join("vulkan/icd.d"));
    }
    push_unique_path(&mut out, &mut seen, PathBuf::from("/etc/vulkan/icd.d"));
    if let Some(dir) = xdg_data_home.filter(|value| !value.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(dir).join("vulkan/icd.d"));
    } else if let Some(home) = home.filter(|value| !value.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(home).join(".local/share/vulkan/icd.d"));
    }
    let data_dirs = xdg_data_dirs.filter(|value| !value.is_empty()).unwrap_or("/usr/local/share:/usr/share");
    for dir in data_dirs.split(':').filter(|entry| !entry.is_empty()) {
        push_unique_path(&mut out, &mut seen, Path::new(dir).join("vulkan/icd.d"));
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn scan_icd_dirs(dirs: &[PathBuf]) -> ScannedIcds {
    let mut scanned = ScannedIcds::default();
    let mut seen_manifests = HashSet::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        files.sort();
        for path in files {
            if !seen_manifests.insert(path.clone()) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Some(raw_library) = parse_icd_library_path(&text) else {
                continue;
            };
            let library = resolve_manifest_library_path(&path, &raw_library);
            match classify_icd_manifest(&path, &library) {
                IcdKind::Ignored => {}
                IcdKind::NvidiaOther => {
                    scanned.nvidia_other_libraries.push(library);
                }
                IcdKind::NvidiaGlx => {
                    scanned.glx_nvidia_libraries.push(library);
                }
                IcdKind::NonNvidia => {
                    scanned.fallback_manifests.push(path);
                }
            }
        }
    }
    scanned
}

#[cfg(any(target_os = "linux", test))]
fn render_nvidia_icd_manifest(library_path: &str, api_version: &str) -> String {
    let mut icd = serde_json::Map::new();
    icd.insert("library_path".to_owned(), serde_json::Value::String(library_path.to_owned()));
    icd.insert("api_version".to_owned(), serde_json::Value::String(api_version.to_owned()));
    if cfg!(target_pointer_width = "64") {
        icd.insert("library_arch".to_owned(), serde_json::Value::String("64".to_owned()));
    }
    let manifest = serde_json::json!({
        "file_format_version": "1.0.1",
        "ICD": icd,
    });
    let mut text = serde_json::to_string_pretty(&manifest).expect("manifest JSON serializes");
    text.push('\n');
    text
}

#[cfg(any(target_os = "linux", test))]
fn build_driver_files_env(
    nvidia_manifest: &Path,
    extra_manifests: &[PathBuf],
    fallback_manifests: &[PathBuf],
) -> String {
    let mut parts = Vec::with_capacity(1 + extra_manifests.len() + fallback_manifests.len());
    let mut seen = HashSet::new();
    let first = nvidia_manifest.to_string_lossy().into_owned();
    seen.insert(first.clone());
    parts.push(first);
    for path in extra_manifests.iter().chain(fallback_manifests.iter()) {
        let text = path.to_string_lossy().into_owned();
        if seen.insert(text.clone()) {
            parts.push(text);
        }
    }
    parts.join(":")
}

#[cfg(any(target_os = "linux", test))]
fn current_uid() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: geteuid has no preconditions and always succeeds.
        Some(unsafe { libc::geteuid() })
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(any(target_os = "linux", test))]
fn is_reusable_manifest(path: &Path, manifest: &str, expected_uid: Option<u32>) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() {
        return false;
    }
    #[cfg(unix)]
    if let Some(uid) = expected_uid {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != uid {
            return false;
        }
    }
    #[cfg(not(unix))]
    let _ = expected_uid;
    fs::read_to_string(path).ok().as_deref() == Some(manifest)
}

#[cfg(any(target_os = "linux", test))]
fn write_manifest_file(dir: &Path, manifest: &str) -> Option<PathBuf> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    let uid = current_uid();
    let hash = blake3::hash(manifest.as_bytes()).to_hex();
    let stem = match uid {
        Some(id) => format!("supermotion-nvidia-icd-{id}-{}", &hash[..16]),
        None => format!("supermotion-nvidia-icd-{}", &hash[..16]),
    };
    let target = dir.join(format!("{stem}.json"));
    if is_reusable_manifest(&target, manifest, uid) {
        return Some(target);
    }
    fs::create_dir_all(dir).ok()?;
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{stem}-{}-{seq}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).ok()?;
    if file.write_all(manifest.as_bytes()).is_err() || file.sync_all().is_err() {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return None;
    }
    drop(file);
    if fs::rename(&tmp, &target).is_err() {
        let _ = fs::remove_file(&tmp);
        return is_reusable_manifest(&target, manifest, uid).then_some(target);
    }
    Some(target)
}

#[cfg(any(target_os = "linux", test))]
fn select_working_candidate(
    candidates: &[PathBuf],
    probe_library: &impl Fn(&str) -> Option<String>,
) -> Option<(String, String)> {
    for path in candidates {
        if path.is_absolute()
            && path.is_file()
            && let Some(text) = path.to_str()
            && let Some(api_version) = probe_library(text)
        {
            return Some((text.to_owned(), api_version));
        }
    }
    probe_library(NVIDIA_EGL_LIB).map(|api_version| (NVIDIA_EGL_LIB.to_owned(), api_version))
}

#[cfg(any(target_os = "linux", test))]
fn resolve_headless_nvidia_icd_checked(
    at_secure: bool,
    nvidia_device_present: bool,
    env: IcdEnv<'_>,
    icd_dirs: &[PathBuf],
    candidates: &[PathBuf],
    manifest_dir: &Path,
    probe_library: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if at_secure || !nvidia_device_present {
        return None;
    }
    let extra_manifests = split_env_paths(env.vk_add_driver_files);
    let explicit = effective_icd_override(env.vk_driver_files, env.vk_icd_filenames);
    if let Some(paths) = explicit.as_deref() {
        if !broken_explicit_glx_override(paths, &probe_library) {
            return None;
        }
        let (library_path, api_version) = select_working_candidate(candidates, &probe_library)?;
        let manifest = render_nvidia_icd_manifest(&library_path, &api_version);
        let manifest_path = write_manifest_file(manifest_dir, &manifest)?;
        return Some(build_driver_files_env(&manifest_path, &extra_manifests, &[]));
    }
    let scanned = scan_icd_dirs(icd_dirs);
    if scanned.nvidia_other_libraries.iter().any(|library| probe_library(library).is_some()) {
        return None;
    }
    if scanned.glx_nvidia_libraries.iter().any(|library| probe_library(library).is_some()) {
        return None;
    }
    let (library_path, api_version) = select_working_candidate(candidates, &probe_library)?;
    let manifest = render_nvidia_icd_manifest(&library_path, &api_version);
    let manifest_path = write_manifest_file(manifest_dir, &manifest)?;
    Some(build_driver_files_env(&manifest_path, &extra_manifests, &scanned.fallback_manifests))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("supermotion3d-vk-icd-{tag}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn at_secure_disables_icd_probe_and_manifest_synthesis() {
        let dir = TempDir::new("at-secure");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        let egl_lib = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();
        assert!(
            resolve_headless_nvidia_icd_checked(
                true,
                true,
                IcdEnv::default(),
                &[icd_dir],
                &[egl_lib],
                &out_dir,
                |_| Some("1.3.277".to_owned()),
            )
            .is_none()
        );
    }

    #[test]
    fn existing_explicit_icd_env_vars_are_respected() {
        let dir = TempDir::new("explicit-env");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        let lvp_manifest = icd_dir.join("lvp_icd.json");
        fs::write(&lvp_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_lvp.so"}}"#).unwrap();
        let egl_lib = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();

        assert!(
            resolve_headless_nvidia_icd_checked(
                false,
                true,
                IcdEnv { vk_driver_files: Some(lvp_manifest.to_str().unwrap()), ..IcdEnv::default() },
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                |_| Some("1.3.277".to_owned()),
            )
            .is_none()
        );
        assert!(
            resolve_headless_nvidia_icd_checked(
                false,
                true,
                IcdEnv { vk_icd_filenames: Some(lvp_manifest.to_str().unwrap()), ..IcdEnv::default() },
                &[icd_dir],
                &[egl_lib],
                &out_dir,
                |_| Some("1.3.277".to_owned()),
            )
            .is_none()
        );
    }

    #[test]
    fn headless_nvidia_synthesizes_egl_manifest_excluding_glx_and_preserving_fallbacks() {
        let dir = TempDir::new("headless");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        let glx_manifest = icd_dir.join("nvidia_icd.json");
        fs::write(&glx_manifest, r#"{"ICD":{"library_path":"libGLX_nvidia.so.0"}}"#).unwrap();
        let lvp_manifest = icd_dir.join("lvp_icd.json");
        fs::write(&lvp_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_lvp.so"}}"#).unwrap();
        let extra_manifest = icd_dir.join("extra_icd.json");
        fs::write(&extra_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_extra.so"}}"#).unwrap();
        let egl_lib = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();

        let result = resolve_headless_nvidia_icd_checked(
            false,
            true,
            IcdEnv { vk_add_driver_files: Some(extra_manifest.to_str().unwrap()), ..IcdEnv::default() },
            &[icd_dir],
            std::slice::from_ref(&egl_lib),
            &out_dir,
            |library| (library == egl_lib.to_str().unwrap()).then(|| "1.3.277".to_owned()),
        )
        .expect("synthesizes headless NVIDIA EGL ICD");
        let entries: Vec<&str> = result.split(':').collect();
        assert_eq!(entries.len(), 3, "{result}");
        assert_eq!(Path::new(entries[1]), extra_manifest.as_path());
        assert_eq!(Path::new(entries[2]), lvp_manifest.as_path());
        assert!(!result.contains("nvidia_icd.json"), "{result}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(entries[0]).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn helpers_resolve_search_dirs_candidates_device_nodes_and_versions() {
        assert_eq!(safe_manifest_dir(Path::new("/tmp/a:b")), PathBuf::from("/tmp"));
        assert_eq!(format_vk_api_version((1u32 << 22) | (3u32 << 12) | 277), "1.3.277");

        let dir = TempDir::new("helpers");
        assert!(!has_nvidia_device_node(&dir.0));
        fs::write(dir.0.join("nvidia0"), b"").unwrap();
        assert!(has_nvidia_device_node(&dir.0));

        let lib_dir = TempDir::new("libs");
        let glcore = lib_dir.0.join("libnvidia-glcore.so.1");
        fs::write(&glcore, b"").unwrap();
        assert_eq!(
            resolve_sibling_library("libnvidia-glcore.so.1: cannot open shared object file: No such file", &lib_dir.0),
            Some(glcore)
        );

        let candidates = candidate_nvidia_egl_paths_from(Some("/opt/nvidia"), Some(Path::new("/work")));
        assert_eq!(candidates[0], PathBuf::from("/opt/nvidia/libEGL_nvidia.so.0"));
        assert!(candidates.contains(&PathBuf::from(DEFAULT_NVIDIA_EGL_PATHS[0])));

        let dirs = icd_search_dirs(Some("/home/user"), None, Some("/etc/xdg"), None, Some("/usr/share"));
        assert_eq!(dirs[0], PathBuf::from("/home/user/.config/vulkan/icd.d"));
    }
}
