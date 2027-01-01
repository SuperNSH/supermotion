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

#[cfg(any(target_os = "linux", all(test, unix)))]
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
extern "C" fn prepare_vulkan_icd_before_main() {
    prepare_vulkan_icd();
}

// why: Rust's test harness spawns worker threads before running tests, so VK_DRIVER_FILES must be set pre-main while Threads == 1.
// SAFETY: prepare_vulkan_icd_before_main takes no args, returns nothing, and runs once single-threaded before main.
#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static PREPARE_VULKAN_ICD_INIT: extern "C" fn() = prepare_vulkan_icd_before_main;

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

#[cfg(any(target_os = "linux", test))]
fn parse_proc_status_threads(status: &str) -> Option<usize> {
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("Threads:")?;
        rest.trim().parse::<usize>().ok()
    })
}

#[cfg(target_os = "linux")]
fn process_thread_count() -> Option<usize> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    parse_proc_status_threads(&status)
}

#[cfg(target_os = "linux")]
fn probe_and_configure_linux_nvidia_icd() {
    if is_at_secure() {
        log::warn!("AT_SECURE is set; Vulkan loader ignores VK_DRIVER_FILES and VK_ICD_FILENAMES");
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
    let Some(driver_files) = resolve_headless_nvidia_icd(
        has_nvidia_device_node(Path::new(DEV_DIR)),
        env,
        &icd_dirs,
        &candidates,
        &manifest_dir,
        probe_vk_driver_version,
    ) else {
        return;
    };
    match process_thread_count() {
        Some(1) => {
            log::info!("configured headless NVIDIA Vulkan ICD: {driver_files}");
            // SAFETY: /proc/self/status confirmed Threads == 1 right before mutation, so no other thread can race on environ.
            unsafe {
                std::env::set_var("VK_DRIVER_FILES", &driver_files);
                std::env::set_var("VK_ICD_FILENAMES", &driver_files);
            }
        }
        Some(threads) => {
            log::warn!(
                "skipping VK_DRIVER_FILES/VK_ICD_FILENAMES mutation because process already has {threads} threads; call prepare_vulkan_icd() before spawning threads or export VK_DRIVER_FILES={driver_files}"
            );
        }
        None => {
            log::warn!(
                "skipping VK_DRIVER_FILES/VK_ICD_FILENAMES mutation because /proc/self/status thread count could not be verified; export VK_DRIVER_FILES={driver_files}"
            );
        }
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
            log::warn!("failed to dlopen Vulkan ICD candidate {library}: {message}");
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
    // why: loading the NVIDIA driver takes about 0.1 s, so a working driver stays loaded for the Vulkan loader.
    if version.is_none() {
        // SAFETY: handle was returned non-null by dlopen above and is closed once.
        unsafe { libc::dlclose(handle) };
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

#[cfg(any(target_os = "linux", all(test, unix)))]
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
fn resolve_headless_nvidia_icd(
    nvidia_device_present: bool,
    env: IcdEnv<'_>,
    icd_dirs: &[PathBuf],
    candidates: &[PathBuf],
    manifest_dir: &Path,
    probe_library: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if !nvidia_device_present {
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
            let path = std::env::temp_dir().join(format!("supermotion-vk-icd-{tag}-{}-{n}", std::process::id()));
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_driver_that_passes_the_probe_stays_loaded() {
        for library in [c"libGLX_nvidia.so.0", c"libEGL_nvidia.so.0"] {
            if probe_vk_driver_version(library.to_str().unwrap()).is_some() {
                // SAFETY: RTLD_NOLOAD only looks up a library that is already loaded.
                let loaded = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD) };
                assert!(!loaded.is_null(), "{library:?} was unloaded after the probe");
            }
        }
    }

    #[test]
    fn explicit_icd_env_vars_handle_empty_and_colon_only_and_preserve_precedence() {
        assert_eq!(effective_icd_override(None, None), None);
        assert_eq!(effective_icd_override(Some(""), Some("   ")), None);
        assert_eq!(effective_icd_override(Some(":::  ::"), Some("")), None);
        assert_eq!(
            effective_icd_override(Some("/custom/icd.json"), Some("/other.json")),
            Some(vec![PathBuf::from("/custom/icd.json")])
        );
        assert_eq!(
            effective_icd_override(Some("  : "), Some("/custom/icd.json")),
            Some(vec![PathBuf::from("/custom/icd.json")])
        );
    }

    #[test]
    fn device_node_detection_matches_numbered_nodes_and_mig_caps_only() {
        assert!(is_nvidia_device_node_name("nvidia0"));
        assert!(is_nvidia_device_node_name("nvidia1"));
        assert!(is_nvidia_device_node_name("nvidia12"));
        assert!(!is_nvidia_device_node_name("nvidia"));
        assert!(!is_nvidia_device_node_name("nvidiactl"));
        assert!(!is_nvidia_device_node_name("nvidia-uvm"));
        assert!(!is_nvidia_device_node_name("nvidia-modeset"));
        assert!(!is_nvidia_device_node_name("nvidia-caps"));

        let dir = TempDir::new("dev");
        assert!(!has_nvidia_device_node(&dir.0));
        fs::write(dir.0.join("nvidiactl"), b"").unwrap();
        fs::write(dir.0.join("nvidia-uvm"), b"").unwrap();
        assert!(!has_nvidia_device_node(&dir.0));
        fs::create_dir(dir.0.join("nvidia-caps")).unwrap();
        assert!(has_nvidia_device_node(&dir.0), "MIG requires nvidiactl + nvidia-caps directory");

        let caps_only = TempDir::new("dev-caps-only");
        fs::create_dir(caps_only.0.join("nvidia-caps")).unwrap();
        assert!(!has_nvidia_device_node(&caps_only.0));

        let numbered = TempDir::new("dev-numbered");
        fs::write(numbered.0.join("nvidia1"), b"").unwrap();
        assert!(has_nvidia_device_node(&numbered.0));
    }

    #[test]
    fn safe_manifest_dir_avoids_colons_in_tmpdir() {
        assert_eq!(safe_manifest_dir(Path::new("/var/tmp")), PathBuf::from("/var/tmp"));
        assert_eq!(safe_manifest_dir(Path::new("/tmp/a:b")), PathBuf::from("/tmp"));
    }

    #[test]
    fn format_vk_api_version_decodes_major_minor_patch() {
        let v1_3_277 = (1u32 << 22) | (3u32 << 12) | 277;
        let v1_4_0 = (1u32 << 22) | (4u32 << 12);
        assert_eq!(format_vk_api_version(v1_3_277), "1.3.277");
        assert_eq!(format_vk_api_version(v1_4_0), "1.4.0");
    }

    // why: Linux Vulkan ICD loader uses POSIX '/' paths and ':' lists, which collide with Windows drive prefixes and '\'.
    #[cfg(unix)]
    #[test]
    fn resolve_manifest_library_path_resolves_relative_dirs_but_preserves_bare_sonames() {
        let manifest = Path::new("/opt/nvidia/icd.d/nvidia.json");
        assert_eq!(resolve_manifest_library_path(manifest, "libGLX_nvidia.so.0"), "libGLX_nvidia.so.0");
        assert_eq!(
            resolve_manifest_library_path(manifest, "/usr/lib64-nvidia/libEGL_nvidia.so.0"),
            "/usr/lib64-nvidia/libEGL_nvidia.so.0"
        );
        assert_eq!(
            resolve_manifest_library_path(manifest, "../lib/libEGL_nvidia.so.0"),
            "/opt/nvidia/icd.d/../lib/libEGL_nvidia.so.0"
        );
        assert_eq!(
            resolve_manifest_library_path(manifest, "./libEGL_nvidia.so.0"),
            "/opt/nvidia/icd.d/./libEGL_nvidia.so.0"
        );
    }

    #[test]
    fn missing_soname_resolution_only_accepts_bare_shared_libraries_in_library_dir() {
        let dir = TempDir::new("siblings");
        let glcore = dir.0.join("libnvidia-glcore.so.550.54.15");
        let spirv = dir.0.join("libnvidia-glvkspirv.so.550.54.15");
        fs::write(&glcore, b"fake").unwrap();
        fs::write(&spirv, b"fake").unwrap();

        assert_eq!(
            missing_soname_from_dlerror(
                "libnvidia-glcore.so.550.54.15: cannot open shared object file: No such file or directory"
            ),
            Some("libnvidia-glcore.so.550.54.15")
        );
        assert_eq!(
            resolve_sibling_library(
                "libnvidia-glvkspirv.so.550.54.15: cannot open shared object file: No such file or directory",
                &dir.0,
            ),
            Some(spirv)
        );
        assert_eq!(
            missing_soname_from_dlerror("../evil.so: cannot open shared object file: No such file or directory"),
            None
        );
        assert_eq!(
            missing_soname_from_dlerror("/tmp/evil.so: cannot open shared object file: No such file or directory"),
            None
        );
        assert_eq!(missing_soname_from_dlerror("undefined symbol: foo"), None);
        assert_eq!(
            resolve_sibling_library(
                "libmissing.so.0: cannot open shared object file: No such file or directory",
                &dir.0,
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn explicit_broken_glx_override_is_replaced_while_llvmpipe_and_custom_overrides_stay() {
        let dir = TempDir::new("explicit");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();

        let glx_manifest = icd_dir.join("nvidia_icd.json");
        fs::write(&glx_manifest, r#"{"ICD":{"library_path":"libGLX_nvidia.so.0"}}"#).unwrap();
        let lvp_manifest = icd_dir.join("lvp_icd.x86_64.json");
        fs::write(&lvp_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_lvp.so"}}"#).unwrap();
        let extra_manifest = icd_dir.join("extra_icd.json");
        fs::write(&extra_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_extra.so"}}"#).unwrap();
        let egl_lib = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();
        let probe = |library: &str| (library == egl_lib.to_str().unwrap()).then(|| "1.3.277".to_owned());

        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv { vk_driver_files: Some(lvp_manifest.to_str().unwrap()), ..IcdEnv::default() },
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                probe,
            )
            .is_none(),
            "explicit llvmpipe override must be respected"
        );

        let mixed = format!("{}:{}", glx_manifest.display(), lvp_manifest.display());
        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv { vk_driver_files: Some(&mixed), ..IcdEnv::default() },
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                probe,
            )
            .is_none(),
            "mixed explicit override must be respected"
        );

        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv { vk_driver_files: Some("/nonexistent/override.json"), ..IcdEnv::default() },
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                probe,
            )
            .is_none(),
            "missing explicit override must be respected"
        );

        let replaced = resolve_headless_nvidia_icd(
            true,
            IcdEnv {
                vk_icd_filenames: Some(glx_manifest.to_str().unwrap()),
                vk_add_driver_files: Some(extra_manifest.to_str().unwrap()),
                ..IcdEnv::default()
            },
            std::slice::from_ref(&icd_dir),
            std::slice::from_ref(&egl_lib),
            &out_dir,
            probe,
        )
        .expect("broken explicit GLX-only override should synthesize EGL ICD");
        let entries: Vec<&str> = replaced.split(':').collect();
        assert_eq!(entries.len(), 2, "replacement keeps VK_ADD_DRIVER_FILES: {replaced}");
        assert_eq!(Path::new(entries[1]), extra_manifest.as_path());
        let manifest_text = fs::read_to_string(entries[0]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&manifest_text).unwrap();
        assert_eq!(parsed["ICD"]["library_path"].as_str(), egl_lib.to_str());
        assert_eq!(parsed["ICD"]["api_version"], "1.3.277");

        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv {
                    vk_driver_files: Some(""),
                    vk_icd_filenames: Some(lvp_manifest.to_str().unwrap()),
                    ..IcdEnv::default()
                },
                &[icd_dir],
                &[egl_lib],
                &out_dir,
                |_| Some("1.3.0".to_owned()),
            )
            .is_none(),
            "empty VK_DRIVER_FILES falls through to explicit VK_ICD_FILENAMES"
        );
    }

    #[cfg(unix)]
    #[test]
    fn stale_non_glx_nvidia_manifest_and_vksc_manifest_are_handled_correctly() {
        let dir = TempDir::new("stale-egl");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();

        let stale = icd_dir.join("nvidia_egl_icd.json");
        fs::write(&stale, r#"{"ICD":{"library_path":"/stale/libEGL_nvidia.so.0"}}"#).unwrap();
        let vksc = icd_dir.join("nvidia_icd_vksc.json");
        fs::write(&vksc, r#"{"ICD":{"library_path":"/usr/lib/libnvidia-vksc-core.so.1"}}"#).unwrap();
        let lvp = icd_dir.join("lvp_icd.x86_64.json");
        fs::write(&lvp, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_lvp.so"}}"#).unwrap();
        let working = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&working, b"fake-so").unwrap();

        let result = resolve_headless_nvidia_icd(
            true,
            IcdEnv::default(),
            &[icd_dir],
            std::slice::from_ref(&working),
            &out_dir,
            |library| (library == working.to_str().unwrap()).then(|| "1.4.303".to_owned()),
        )
        .expect("stale non-GLX NVIDIA ICD and vksc manifest should not block synthesis");
        assert!(!result.contains("nvidia_egl_icd.json"), "{result}");
        assert!(!result.contains("nvidia_icd_vksc.json"), "{result}");
        assert!(result.ends_with(&format!(":{}", lvp.display())), "{result}");
        let manifest_path = result.split(':').next().unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&fs::read_to_string(manifest_path).unwrap()).unwrap();
        assert_eq!(parsed["ICD"]["api_version"], "1.4.303");
    }

    #[test]
    fn bare_egl_soname_fallback_runs_when_no_absolute_disk_candidate_matches() {
        let dir = TempDir::new("bare-fallback");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        fs::write(icd_dir.join("nvidia_icd.json"), r#"{"ICD":{"library_path":"libGLX_nvidia.so.0"}}"#).unwrap();

        let result = resolve_headless_nvidia_icd(
            true,
            IcdEnv::default(),
            &[icd_dir],
            &[dir.0.join("missing/libEGL_nvidia.so.0")],
            &out_dir,
            |library| (library == NVIDIA_EGL_LIB).then(|| "1.2.175".to_owned()),
        )
        .expect("bare libEGL_nvidia.so.0 fallback succeeds via ld.so.cache");
        let parsed: serde_json::Value = serde_json::from_str(&fs::read_to_string(&result).unwrap()).unwrap();
        assert_eq!(parsed["ICD"]["library_path"], NVIDIA_EGL_LIB);
        assert_eq!(parsed["ICD"]["api_version"], "1.2.175");
    }

    #[test]
    fn icd_library_path_parsing_and_classification_distinguish_glx_egl_vksc_and_mesa() {
        let glx =
            r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libGLX_nvidia.so.0","api_version":"1.3.277"}}"#;
        let egl = r#"{"file_format_version":"1.0.1","ICD":{"library_path":"/usr/lib64-nvidia/libEGL_nvidia.so.0","api_version":"1.3.0"}}"#;
        let mesa =
            r#"{"file_format_version":"1.0.0","ICD":{"library_path":"/usr/lib/x86_64-linux-gnu/libvulkan_lvp.so"}}"#;

        assert_eq!(parse_icd_library_path(glx).as_deref(), Some("libGLX_nvidia.so.0"));
        assert_eq!(classify_icd_manifest(Path::new("nvidia_icd.json"), "libGLX_nvidia.so.0"), IcdKind::NvidiaGlx);
        assert_eq!(
            classify_icd_manifest(Path::new("nvidia_egl_icd.json"), "/usr/lib64-nvidia/libEGL_nvidia.so.0"),
            IcdKind::NvidiaOther
        );
        assert_eq!(
            classify_icd_manifest(Path::new("nvidia_icd_vksc.json"), "/usr/lib/libnvidia-vksc-core.so.1"),
            IcdKind::Ignored
        );
        assert_eq!(
            classify_icd_manifest(Path::new("custom.json"), "/usr/lib/libnvidia-vksc-core.so.1"),
            IcdKind::Ignored
        );
        assert_eq!(
            classify_icd_manifest(Path::new("lvp_icd.json"), "/usr/lib/x86_64-linux-gnu/libvulkan_lvp.so"),
            IcdKind::NonNvidia
        );
        assert_eq!(parse_icd_library_path(egl).as_deref(), Some("/usr/lib64-nvidia/libEGL_nvidia.so.0"));
        assert_eq!(parse_icd_library_path(mesa).as_deref(), Some("/usr/lib/x86_64-linux-gnu/libvulkan_lvp.so"));
        assert_eq!(parse_icd_library_path("{}"), None);
        assert_eq!(parse_icd_library_path("not json"), None);
    }

    #[cfg(unix)]
    #[test]
    fn candidate_paths_prioritize_ld_library_path_absolutize_and_deduplicate() {
        let candidates = candidate_nvidia_egl_paths_from(
            Some("/opt/nvidia:/usr/lib64-nvidia::relative/nvidia:/opt/nvidia"),
            Some(Path::new("/work")),
        );
        assert_eq!(candidates[0], PathBuf::from("/opt/nvidia/libEGL_nvidia.so.0"));
        assert_eq!(candidates[1], PathBuf::from("/usr/lib64-nvidia/libEGL_nvidia.so.0"));
        assert_eq!(candidates[2], PathBuf::from("/work/relative/nvidia/libEGL_nvidia.so.0"));
        assert!(candidates.iter().all(|path| path.is_absolute()));
        assert_eq!(
            candidates
                .iter()
                .filter(|path| path.as_path() == Path::new("/usr/lib64-nvidia/libEGL_nvidia.so.0"))
                .count(),
            1
        );
        for expected in [
            "/usr/local/nvidia/lib64/libEGL_nvidia.so.0",
            "/usr/lib/x86_64-linux-gnu/nvidia/libEGL_nvidia.so.0",
            "/usr/lib/x86_64-linux-gnu/nvidia/current/libEGL_nvidia.so.0",
            "/usr/local/lib/libEGL_nvidia.so.0",
            "/lib/x86_64-linux-gnu/libEGL_nvidia.so.0",
            "/lib64/libEGL_nvidia.so.0",
            "/run/opengl-driver/lib/libEGL_nvidia.so.0",
        ] {
            assert!(candidates.contains(&PathBuf::from(expected)), "missing {expected}");
        }
    }

    #[test]
    fn rendered_manifest_matches_vulkan_icd_format() {
        let text = render_nvidia_icd_manifest("/usr/lib64-nvidia/libEGL_nvidia.so.0", "1.3.277");
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed["file_format_version"], "1.0.1");
        assert_eq!(parsed["ICD"]["library_path"], "/usr/lib64-nvidia/libEGL_nvidia.so.0");
        assert_eq!(parsed["ICD"]["api_version"], "1.3.277");
        if cfg!(target_pointer_width = "64") {
            assert_eq!(parsed["ICD"]["library_arch"], "64");
        }
    }

    #[cfg(unix)]
    #[test]
    fn colab_headless_scenario_synthesizes_egl_manifest_and_preserves_llvmpipe_and_extra_fallbacks() {
        let dir = TempDir::new("colab");
        let icd_dir = dir.0.join("icd.d");
        let lib_dir = dir.0.join("lib64-nvidia");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        fs::create_dir_all(&lib_dir).unwrap();

        let lvp_manifest = icd_dir.join("lvp_icd.x86_64.json");
        fs::write(&lvp_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_lvp.so"}}"#).unwrap();
        let glx_manifest = icd_dir.join("nvidia_icd.json");
        fs::write(&glx_manifest, r#"{"ICD":{"library_path":"libGLX_nvidia.so.0"}}"#).unwrap();
        let extra_manifest = icd_dir.join("extra.json");
        fs::write(&extra_manifest, r#"{"ICD":{"library_path":"/usr/lib/libvulkan_extra.so"}}"#).unwrap();

        let egl_lib = lib_dir.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();
        let missing_lib = dir.0.join("missing/libEGL_nvidia.so.0");

        let result = resolve_headless_nvidia_icd(
            true,
            IcdEnv { vk_add_driver_files: Some(extra_manifest.to_str().unwrap()), ..IcdEnv::default() },
            &[icd_dir],
            &[missing_lib, egl_lib.clone()],
            &out_dir,
            |library| (library == egl_lib.to_str().unwrap()).then(|| "1.3.277".to_owned()),
        )
        .expect("synthesizes headless NVIDIA EGL ICD");

        let entries: Vec<&str> = result.split(':').collect();
        assert_eq!(entries.len(), 3, "{result}");
        assert_eq!(Path::new(entries[1]), extra_manifest.as_path());
        assert_eq!(Path::new(entries[2]), lvp_manifest.as_path());
        let manifest_text = fs::read_to_string(entries[0]).unwrap();
        assert_eq!(parse_icd_library_path(&manifest_text).as_deref(), egl_lib.to_str());
        assert!(!result.contains("nvidia_icd.json"), "broken GLX manifest is excluded: {result}");
    }

    #[test]
    fn existing_working_nvidia_icd_or_missing_device_or_failed_probe_leaves_env_untouched() {
        let dir = TempDir::new("noop");
        let icd_dir = dir.0.join("icd.d");
        let out_dir = dir.0.join("tmp");
        fs::create_dir_all(&icd_dir).unwrap();
        let egl_lib = dir.0.join("libEGL_nvidia.so.0");
        fs::write(&egl_lib, b"fake-so").unwrap();

        assert!(
            resolve_headless_nvidia_icd(
                false,
                IcdEnv::default(),
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                |_| Some("1.3.0".to_owned()),
            )
            .is_none()
        );
        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv { vk_driver_files: Some("/explicit.json"), ..IcdEnv::default() },
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                |_| Some("1.3.0".to_owned()),
            )
            .is_none()
        );
        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv::default(),
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                |_| None,
            )
            .is_none()
        );

        fs::write(icd_dir.join("nvidia_icd.json"), r#"{"ICD":{"library_path":"libGLX_nvidia.so.0"}}"#).unwrap();
        assert!(
            resolve_headless_nvidia_icd(
                true,
                IcdEnv::default(),
                std::slice::from_ref(&icd_dir),
                std::slice::from_ref(&egl_lib),
                &out_dir,
                |library| (library == "libGLX_nvidia.so.0").then(|| "1.3.0".to_owned()),
            )
            .is_none()
        );

        fs::write(
            icd_dir.join("nvidia_egl_icd.json"),
            r#"{"ICD":{"library_path":"/usr/lib64-nvidia/libEGL_nvidia.so.0"}}"#,
        )
        .unwrap();
        assert!(
            resolve_headless_nvidia_icd(true, IcdEnv::default(), &[icd_dir], &[egl_lib], &out_dir, |_| None).is_none()
        );
    }

    #[test]
    fn write_manifest_file_reuses_identical_manifest_with_private_mode_and_handles_concurrency() {
        let dir = TempDir::new("idempotent");
        let manifest = render_nvidia_icd_manifest("/usr/lib64-nvidia/libEGL_nvidia.so.0", "1.3.277");
        let first = write_manifest_file(&dir.0, &manifest).unwrap();
        let second = write_manifest_file(&dir.0, &manifest).unwrap();
        assert_eq!(first, second);
        assert_eq!(fs::read_to_string(&first).unwrap(), manifest);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o600);
        }

        let results: Vec<PathBuf> = std::thread::scope(|scope| {
            (0..8)
                .map(|_| {
                    let dir_path = dir.0.as_path();
                    let text = manifest.as_str();
                    scope.spawn(move || write_manifest_file(dir_path, text).unwrap())
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect()
        });
        assert!(results.iter().all(|path| path == &first));
    }

    #[test]
    fn icd_search_dirs_follow_xdg_and_system_order() {
        let dirs = icd_search_dirs(
            Some("/home/user"),
            None,
            Some("/etc/xdg:/opt/xdg"),
            Some("/data"),
            Some("/usr/local/share:/usr/share"),
        );
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/home/user/.config/vulkan/icd.d"),
                PathBuf::from("/etc/xdg/vulkan/icd.d"),
                PathBuf::from("/opt/xdg/vulkan/icd.d"),
                PathBuf::from("/etc/vulkan/icd.d"),
                PathBuf::from("/data/vulkan/icd.d"),
                PathBuf::from("/usr/local/share/vulkan/icd.d"),
                PathBuf::from("/usr/share/vulkan/icd.d"),
            ]
        );
    }

    #[test]
    fn parse_proc_status_threads_extracts_thread_count_and_rejects_invalid_entries() {
        assert_eq!(
            parse_proc_status_threads("Name:\tsupermotion\nState:\tR (running)\nThreads:\t1\nSigQ:\t0/1\n"),
            Some(1)
        );
        assert_eq!(parse_proc_status_threads("Threads:   12\n"), Some(12));
        assert_eq!(parse_proc_status_threads("Name:\tfoo\nPid:\t42\n"), None);
        assert_eq!(parse_proc_status_threads("Threads:\tnot-a-number\n"), None);
    }
}
