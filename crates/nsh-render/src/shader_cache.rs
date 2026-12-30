use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use skia_safe::{
    Data,
    gpu::ganesh::context_options::{PersistentCache, PersistentCacheHandle},
};

pub(crate) const SKIA_VERSION: &str = "m158.4";
pub(crate) const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_ENTRY_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_WGPU_CACHE_BYTES: usize = 32 * 1024 * 1024;

const MAGIC: &[u8; 4] = b"SMSK";
const WGPU_MAGIC: &[u8; 4] = b"SMWG";
const FORMAT_VERSION: u32 = 1;
const HEADER_LEN: usize = 20;
const WGPU_HEADER_LEN: usize = 16;
const WGPU_CACHE_FILENAME: &str = "pipeline_cache.bin";
const WGPU_SAVE_DEBOUNCE: Duration = Duration::from_millis(50);
const WGPU_SAVE_MAX_DELAY: Duration = Duration::from_millis(250);
const CRC32_POLY: u32 = 0xedb8_8320;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_OFFSET_ALT: u64 = 0x9e37_79b9_7f4a_7c15;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

const CRC_TABLE: [u32; 256] = make_crc_table();

const fn make_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            if c & 1 != 0 {
                c = CRC32_POLY ^ (c >> 1);
            } else {
                c >>= 1;
            }
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        let idx = ((crc ^ u32::from(byte)) & 0xff) as usize;
        crc = CRC_TABLE[idx] ^ (crc >> 8);
    }
    crc
}

fn crc32_bytes(data: &[u8]) -> u32 {
    !crc32_update(0xffff_ffff, data)
}

fn crc32_pair(key: &[u8], data: &[u8]) -> u32 {
    let crc = crc32_update(0xffff_ffff, key);
    !crc32_update(crc, data)
}

fn fnv1a_64(seed: u64, bytes: impl Iterator<Item = u8>) -> u64 {
    let mut hash = seed;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn hash_key(key: &[u8]) -> u128 {
    let lo = fnv1a_64(FNV_OFFSET, key.iter().copied());
    let hi = fnv1a_64(FNV_OFFSET_ALT, key.iter().rev().copied());
    (u128::from(hi) << 64) | u128::from(lo)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CacheNamespace {
    skia_version: &'static str,
    backend: &'static str,
    pointer_bits: usize,
    identity: String,
}

impl CacheNamespace {
    fn new(backend: &'static str, identity: String) -> Self {
        Self { skia_version: SKIA_VERSION, backend, pointer_bits: std::mem::size_of::<usize>() * 8, identity }
    }

    #[cfg(test)]
    pub(crate) fn with_parts(
        skia_version: &'static str,
        backend: &'static str,
        pointer_bits: usize,
        identity: impl Into<String>,
    ) -> Self {
        Self { skia_version, backend, pointer_bits, identity: identity.into() }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn vulkan(instance: &ash::Instance, physical: ash::vk::PhysicalDevice) -> Self {
        // SAFETY: plain query of a physical device belonging to the live instance.
        let props = unsafe { instance.get_physical_device_properties(physical) };
        let name = props.device_name_as_c_str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut uuid = String::with_capacity(props.pipeline_cache_uuid.len() * 2);
        for byte in props.pipeline_cache_uuid {
            use std::fmt::Write;
            let _ = write!(&mut uuid, "{byte:02x}");
        }
        let identity =
            format!("{:08x}:{:08x}:{:08x}:{uuid}:{name}", props.vendor_id, props.device_id, props.driver_version);
        Self::new("vulkan", identity)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn metal(device: &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLDevice>) -> Self {
        use objc2_metal::MTLDevice;
        let registry_id = device.registryID();
        let name = device.name();
        Self::new("metal", format!("{registry_id:016x}:{name}"))
    }

    fn dir_name(&self) -> String {
        let digest = fnv1a_64(FNV_OFFSET, self.identity.as_bytes().iter().copied());
        format!("{}-{}-p{}-{digest:016x}", self.skia_version, self.backend, self.pointer_bits)
    }
}

#[cfg(target_os = "linux")]
const MISSING_CACHE_DIR_REASON: &str = "neither an absolute XDG_CACHE_HOME nor HOME is set";
#[cfg(target_os = "macos")]
const MISSING_CACHE_DIR_REASON: &str = "HOME is not set";
#[cfg(target_os = "windows")]
const MISSING_CACHE_DIR_REASON: &str = "LOCALAPPDATA is not set";
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
const MISSING_CACHE_DIR_REASON: &str = "platform cache directory is unsupported";

fn platform_cache_root() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".cache")))
            .map(|p| p.join("supermotion"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(|h| PathBuf::from(h).join("Library").join("Caches").join("supermotion"))
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()).map(|p| PathBuf::from(p).join("supermotion"))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn platform_cache_dir() -> Option<PathBuf> {
    platform_cache_root().map(|p| p.join("skia"))
}

fn platform_wgpu_cache_dir() -> Option<PathBuf> {
    platform_cache_root().map(|p| p.join("wgpu"))
}

struct EntryMeta {
    size: u64,
    mtime: SystemTime,
    order: u64,
}

struct Index {
    entries: HashMap<String, EntryMeta>,
    total_bytes: u64,
    next_order: u64,
}

impl Index {
    fn scan(dir: &Path) -> Self {
        let mut entries = HashMap::new();
        let mut total_bytes = 0u64;
        if let Ok(read_dir) = fs::read_dir(dir) {
            for item in read_dir.flatten() {
                let path = item.path();
                if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                    continue;
                };
                let Ok(meta) = item.metadata() else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let size = meta.len();
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                entries.insert(name, EntryMeta { size, mtime, order: 0 });
                total_bytes = total_bytes.saturating_add(size);
            }
        }
        Self { entries, total_bytes, next_order: 1 }
    }

    fn record(&mut self, name: String, size: u64, mtime: SystemTime) {
        if let Some(old) = self.entries.remove(&name) {
            self.total_bytes = self.total_bytes.saturating_sub(old.size);
        }
        let order = self.next_order;
        self.next_order = self.next_order.saturating_add(1);
        self.entries.insert(name, EntryMeta { size, mtime, order });
        self.total_bytes = self.total_bytes.saturating_add(size);
    }

    fn remove(&mut self, name: &str) {
        if let Some(old) = self.entries.remove(name) {
            self.total_bytes = self.total_bytes.saturating_sub(old.size);
        }
    }

    fn evict_over_limit(&mut self, dir: &Path, max_total_bytes: u64) {
        if self.total_bytes <= max_total_bytes {
            return;
        }
        let mut victims: Vec<(SystemTime, u64, String, u64)> =
            self.entries.iter().map(|(name, meta)| (meta.mtime, meta.order, name.clone(), meta.size)).collect();
        victims.sort();
        for (_, _, name, size) in victims {
            if self.total_bytes <= max_total_bytes {
                break;
            }
            let _ = fs::remove_file(dir.join(&name));
            self.entries.remove(&name);
            self.total_bytes = self.total_bytes.saturating_sub(size);
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stats {
    pub(crate) loads: u64,
    pub(crate) hits: u64,
    pub(crate) stores: u64,
}

enum DecodeError {
    Corrupt,
    KeyMismatch,
}

fn encode_entry(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let key_len = u32::try_from(key.len()).ok()?;
    let data_len = u32::try_from(data.len()).ok()?;
    let total_len = HEADER_LEN.checked_add(key.len())?.checked_add(data.len())?;
    let crc = crc32_pair(key, data);
    let mut buf = Vec::with_capacity(total_len);
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    buf.extend_from_slice(&key_len.to_le_bytes());
    buf.extend_from_slice(&data_len.to_le_bytes());
    buf.extend_from_slice(&crc.to_le_bytes());
    buf.extend_from_slice(key);
    buf.extend_from_slice(data);
    Some(buf)
}

fn decode_entry<'a>(bytes: &'a [u8], expected_key: &[u8]) -> Result<&'a [u8], DecodeError> {
    if bytes.len() < HEADER_LEN || &bytes[0..4] != MAGIC {
        return Err(DecodeError::Corrupt);
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| DecodeError::Corrupt)?);
    if version != FORMAT_VERSION {
        return Err(DecodeError::Corrupt);
    }
    let key_len = u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| DecodeError::Corrupt)?) as usize;
    let data_len = u32::from_le_bytes(bytes[12..16].try_into().map_err(|_| DecodeError::Corrupt)?) as usize;
    let expected_crc = u32::from_le_bytes(bytes[16..20].try_into().map_err(|_| DecodeError::Corrupt)?);
    let expected_total =
        HEADER_LEN.checked_add(key_len).and_then(|n| n.checked_add(data_len)).ok_or(DecodeError::Corrupt)?;
    if bytes.len() != expected_total {
        return Err(DecodeError::Corrupt);
    }
    let key_end = HEADER_LEN + key_len;
    let stored_key = &bytes[HEADER_LEN..key_end];
    let stored_data = &bytes[key_end..];
    if crc32_pair(stored_key, stored_data) != expected_crc {
        return Err(DecodeError::Corrupt);
    }
    if stored_key != expected_key {
        return Err(DecodeError::KeyMismatch);
    }
    Ok(stored_data)
}

const MAX_MEM_CACHE_BYTES: usize = 16 * 1024 * 1024;
type CachedShaderEntry = (Box<[u8]>, Box<[u8]>);

#[derive(Default)]
struct MemReadCache {
    entries: HashMap<u128, CachedShaderEntry>,
    order: VecDeque<u128>,
    bytes: usize,
}

impl MemReadCache {
    fn get(&self, hash: u128, key: &[u8]) -> Option<&[u8]> {
        self.entries.get(&hash).and_then(|(k, v)| (&**k == key).then_some(&**v))
    }

    fn insert(&mut self, hash: u128, key: &[u8], value: &[u8]) {
        self.insert_with_limit(hash, key, value, MAX_MEM_CACHE_BYTES);
    }

    fn insert_with_limit(&mut self, hash: u128, key: &[u8], value: &[u8], max_bytes: usize) {
        let entry_bytes = key.len() + value.len();
        if entry_bytes > max_bytes {
            return;
        }
        self.remove(hash);
        while self.bytes + entry_bytes > max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((k, v)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(k.len() + v.len());
            }
        }
        self.entries.insert(hash, (key.into(), value.into()));
        self.order.push_back(hash);
        self.bytes = self.bytes.saturating_add(entry_bytes);
    }

    fn remove(&mut self, hash: u128) {
        if let Some((k, v)) = self.entries.remove(&hash) {
            self.bytes = self.bytes.saturating_sub(k.len() + v.len());
            if let Some(pos) = self.order.iter().position(|&h| h == hash) {
                self.order.remove(pos);
            }
        }
    }
}

pub(crate) struct DiskShaderCache {
    dir: PathBuf,
    max_total_bytes: u64,
    max_entry_bytes: usize,
    index: Mutex<Index>,
    mem: Mutex<MemReadCache>,
    seq: AtomicU64,
    loads: AtomicU64,
    hits: AtomicU64,
    stores: AtomicU64,
}

impl DiskShaderCache {
    pub(crate) fn open(base_dir: &Path, namespace: &CacheNamespace) -> Option<Arc<Self>> {
        Self::with_limits(base_dir, namespace, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES)
    }

    pub(crate) fn with_limits(
        base_dir: &Path,
        namespace: &CacheNamespace,
        max_total_bytes: u64,
        max_entry_bytes: usize,
    ) -> Option<Arc<Self>> {
        let dir = base_dir.join(namespace.dir_name());
        fs::create_dir_all(&dir).ok()?;
        let index = Index::scan(&dir);
        Some(Arc::new(Self {
            dir,
            max_total_bytes,
            max_entry_bytes,
            index: Mutex::new(index),
            mem: Mutex::new(MemReadCache::default()),
            seq: AtomicU64::new(0),
            loads: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            stores: AtomicU64::new(0),
        }))
    }

    pub(crate) fn load(&self, key: &Data) -> Option<Data> {
        self.loads.fetch_add(1, Ordering::Relaxed);
        let key_bytes = key.as_bytes();
        let hash = hash_key(key_bytes);
        if let Some(hit) =
            self.mem.lock().unwrap_or_else(PoisonError::into_inner).get(hash, key_bytes).map(Data::new_copy)
        {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Some(hit);
        }
        let name = format!("{hash:032x}.bin");
        let path = self.dir.join(&name);
        let bytes = fs::read(&path).ok()?;
        match decode_entry(&bytes, key_bytes) {
            Ok(data) => {
                self.hits.fetch_add(1, Ordering::Relaxed);
                let out = Data::new_copy(data);
                self.mem.lock().unwrap_or_else(PoisonError::into_inner).insert(hash, key_bytes, data);
                Some(out)
            }
            Err(DecodeError::Corrupt) => {
                self.mem.lock().unwrap_or_else(PoisonError::into_inner).remove(hash);
                let mut index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
                if let Ok(current) = fs::read(&path)
                    && matches!(decode_entry(&current, key_bytes), Err(DecodeError::Corrupt))
                {
                    let _ = fs::remove_file(&path);
                    index.remove(&name);
                }
                None
            }
            Err(DecodeError::KeyMismatch) => None,
        }
    }

    pub(crate) fn store(&self, key: &Data, data: &Data, _description: &str) {
        let key_bytes = key.as_bytes();
        let data_bytes = data.as_bytes();
        if data_bytes.len() > self.max_entry_bytes {
            return;
        }
        let Some(encoded) = encode_entry(key_bytes, data_bytes) else {
            return;
        };
        let encoded_len = encoded.len() as u64;
        if encoded_len > self.max_total_bytes {
            return;
        }
        let hash = hash_key(key_bytes);
        self.mem.lock().unwrap_or_else(PoisonError::into_inner).remove(hash);
        let name = format!("{hash:032x}.bin");
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self.dir.join(format!("{hash:032x}.{}.{seq}.tmp", std::process::id()));
        let final_path = self.dir.join(&name);

        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let written = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&encoded)?;
            file.flush()?;
            drop(file);
            fs::rename(&tmp_path, &final_path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp_path);
            return;
        }
        let mut index = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(meta) = fs::metadata(&final_path) {
            let mtime = meta.modified().unwrap_or_else(|_| SystemTime::now());
            index.record(name, meta.len(), mtime);
            index.evict_over_limit(&self.dir, self.max_total_bytes);
        }
        self.stores.fetch_add(1, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> Stats {
        Stats {
            loads: self.loads.load(Ordering::Relaxed),
            hits: self.hits.load(Ordering::Relaxed),
            stores: self.stores.load(Ordering::Relaxed),
        }
    }
}

pub(crate) struct SharedDiskCache(pub(crate) Arc<DiskShaderCache>);

impl PersistentCache for SharedDiskCache {
    fn load(&self, key: &Data) -> Option<Data> {
        DiskShaderCache::load(&self.0, key)
    }

    fn store(&self, key: &Data, data: &Data, description: &str) {
        DiskShaderCache::store(&self.0, key, data, description);
    }
}

pub(crate) fn open_persistent_cache(namespace: &CacheNamespace) -> Option<PersistentCacheHandle> {
    let Some(base_dir) = platform_cache_dir() else {
        log::warn!("disk shader cache disabled: {MISSING_CACHE_DIR_REASON}");
        return None;
    };
    let cache = DiskShaderCache::open(&base_dir, namespace)?;
    Some(PersistentCacheHandle::new(SharedDiskCache(cache)))
}

fn encode_wgpu_blob(data: &[u8]) -> Option<Vec<u8>> {
    let data_len = u32::try_from(data.len()).ok()?;
    let total_len = WGPU_HEADER_LEN.checked_add(data.len())?;
    let crc = crc32_bytes(data);
    let mut buf = Vec::with_capacity(total_len);
    buf.extend_from_slice(WGPU_MAGIC);
    buf.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    buf.extend_from_slice(&data_len.to_le_bytes());
    buf.extend_from_slice(&crc.to_le_bytes());
    buf.extend_from_slice(data);
    Some(buf)
}

fn decode_wgpu_blob(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < WGPU_HEADER_LEN || &bytes[0..4] != WGPU_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if version != FORMAT_VERSION {
        return None;
    }
    let data_len = u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
    let expected_crc = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    if bytes.len() != WGPU_HEADER_LEN.checked_add(data_len)? {
        return None;
    }
    let payload = &bytes[WGPU_HEADER_LEN..];
    (crc32_bytes(payload) == expected_crc).then_some(payload)
}

pub(crate) struct WgpuCacheFile {
    dir: PathBuf,
    path: PathBuf,
    max_bytes: usize,
    seq: AtomicU64,
}

impl WgpuCacheFile {
    pub(crate) fn open(base_dir: &Path, namespace: &CacheNamespace) -> Option<Self> {
        Self::with_max_bytes(base_dir, namespace, MAX_WGPU_CACHE_BYTES)
    }

    pub(crate) fn with_max_bytes(base_dir: &Path, namespace: &CacheNamespace, max_bytes: usize) -> Option<Self> {
        let dir = base_dir.join(namespace.dir_name());
        fs::create_dir_all(&dir).ok()?;
        let path = dir.join(WGPU_CACHE_FILENAME);
        Some(Self { dir, path, max_bytes, seq: AtomicU64::new(0) })
    }

    pub(crate) fn load(&self) -> Option<Vec<u8>> {
        let bytes = fs::read(&self.path).ok()?;
        match decode_wgpu_blob(&bytes) {
            Some(payload) => Some(payload.to_vec()),
            None => {
                let _ = fs::remove_file(&self.path);
                None
            }
        }
    }

    pub(crate) fn save(&self, data: &[u8]) -> bool {
        if data.is_empty() || data.len() > self.max_bytes {
            return false;
        }
        let Some(encoded) = encode_wgpu_blob(data) else {
            return false;
        };
        if fs::create_dir_all(&self.dir).is_err() {
            return false;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self.dir.join(format!("pipeline_cache.{}.{seq}.tmp", std::process::id()));
        let written = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(&encoded)?;
            file.flush()?;
            drop(file);
            fs::rename(&tmp_path, &self.path)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp_path);
            return false;
        }
        true
    }
}

struct SaveSignal {
    pending: bool,
    closed: bool,
    generation: u64,
}

struct DebouncedCacheWriter {
    signal: Arc<(Mutex<SaveSignal>, Condvar)>,
    worker: Option<std::thread::JoinHandle<()>>,
}

fn flush_wgpu_cache(store: &WgpuCacheFile, saved_hash: &mut u64, fetch: &(impl Fn() -> Option<Vec<u8>> + ?Sized)) {
    let Some(data) = fetch() else {
        return;
    };
    if data.is_empty() {
        return;
    }
    let hash = fnv1a_64(FNV_OFFSET, data.iter().copied());
    if hash == *saved_hash {
        return;
    }
    if store.save(&data) {
        *saved_hash = hash;
    }
}

impl DebouncedCacheWriter {
    fn spawn(
        store: WgpuCacheFile,
        initial_hash: u64,
        debounce: Duration,
        max_delay: Duration,
        fetch: impl Fn() -> Option<Vec<u8>> + Send + 'static,
    ) -> Result<Self, WgpuCacheFile> {
        let signal =
            Arc::new((Mutex::new(SaveSignal { pending: false, closed: false, generation: 0 }), Condvar::new()));
        let worker_signal = Arc::clone(&signal);
        let fallback_store = WgpuCacheFile {
            dir: store.dir.clone(),
            path: store.path.clone(),
            max_bytes: store.max_bytes,
            seq: AtomicU64::new(store.seq.load(Ordering::Relaxed)),
        };
        let Ok(worker) = std::thread::Builder::new().name("nsh-wgpu-cache".to_owned()).spawn(move || {
            let mut saved_hash = initial_hash;
            let (lock, condvar) = &*worker_signal;
            loop {
                let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
                while !state.pending && !state.closed {
                    state = condvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                if !state.pending && state.closed {
                    break;
                }
                let deadline = Instant::now() + max_delay;
                while !state.closed {
                    let observed = state.generation;
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let wait_for = debounce.min(remaining);
                    let (next, result) =
                        condvar.wait_timeout(state, wait_for).unwrap_or_else(PoisonError::into_inner);
                    state = next;
                    if state.generation == observed && result.timed_out() {
                        break;
                    }
                }
                state.pending = false;
                let closed = state.closed;
                drop(state);
                flush_wgpu_cache(&store, &mut saved_hash, &fetch);
                if closed {
                    break;
                }
            }
        }) else {
            return Err(fallback_store);
        };
        Ok(Self { signal, worker: Some(worker) })
    }

    fn trigger(&self) {
        let (lock, condvar) = &*self.signal;
        let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
        state.pending = true;
        state.generation = state.generation.wrapping_add(1);
        condvar.notify_one();
    }
}

impl Drop for DebouncedCacheWriter {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.signal;
        {
            let mut state = lock.lock().unwrap_or_else(PoisonError::into_inner);
            state.closed = true;
            condvar.notify_one();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

enum SaveTarget {
    Async(DebouncedCacheWriter),
    Sync { store: WgpuCacheFile, saved_hash: Mutex<u64> },
}

pub(crate) struct WgpuPipelineCache {
    cache: wgpu::PipelineCache,
    target: SaveTarget,
}

impl WgpuPipelineCache {
    pub(crate) fn open(device: &wgpu::Device, namespace: &CacheNamespace) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let Some(base_dir) = platform_wgpu_cache_dir() else {
            log::warn!("wgpu pipeline cache disabled: {MISSING_CACHE_DIR_REASON}");
            return None;
        };
        let store = WgpuCacheFile::open(&base_dir, namespace)?;
        let initial = store.load();
        let initial_hash = initial.as_deref().map_or(0, |bytes| fnv1a_64(FNV_OFFSET, bytes.iter().copied()));
        // SAFETY: `device` has PIPELINE_CACHE enabled, `initial` was validated by CRC32, and `fallback: true` ignores driver mismatches.
        let cache = unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some("nsh wgpu pipeline cache"),
                data: initial.as_deref(),
                fallback: true,
            })
        };
        let worker_cache = cache.clone();
        let target = match DebouncedCacheWriter::spawn(
            store,
            initial_hash,
            WGPU_SAVE_DEBOUNCE,
            WGPU_SAVE_MAX_DELAY,
            move || worker_cache.get_data(),
        ) {
            Ok(writer) => SaveTarget::Async(writer),
            Err(store) => SaveTarget::Sync { store, saved_hash: Mutex::new(initial_hash) },
        };
        Some(Self { cache, target })
    }

    pub(crate) fn cache(&self) -> &wgpu::PipelineCache {
        &self.cache
    }

    pub(crate) fn save(&self) {
        match &self.target {
            SaveTarget::Async(writer) => writer.trigger(),
            SaveTarget::Sync { store, saved_hash } => {
                let mut hash = saved_hash.lock().unwrap_or_else(PoisonError::into_inner);
                flush_wgpu_cache(store, &mut hash, &|| self.cache.get_data());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("supermotion-shader-cache-{label}-{}-{n}", std::process::id()));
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

    fn bin_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("bin"))
            .collect()
    }

    #[test]
    fn round_trip_persists_entry_across_reopen() {
        let temp = TempDir::new("round-trip");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "vendor:device:driver");
        let cache = DiskShaderCache::with_limits(&temp.0, &ns, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES).unwrap();
        let key = Data::new_copy(b"shader-key");
        let value = Data::new_copy(b"compiled-binary-payload");
        cache.store(&key, &value, "test");
        assert_eq!(cache.stats(), Stats { loads: 0, hits: 0, stores: 1 });
        drop(cache);

        let reopened = DiskShaderCache::with_limits(&temp.0, &ns, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES).unwrap();
        let loaded = reopened.load(&key).expect("persisted entry");
        assert_eq!(loaded.as_bytes(), value.as_bytes());
        assert_eq!(reopened.stats(), Stats { loads: 1, hits: 1, stores: 0 });
    }

    #[test]
    fn corrupt_entry_is_deleted_and_returns_none() {
        let temp = TempDir::new("corrupt");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "metal", 64, "0001:apple");
        let cache = DiskShaderCache::with_limits(&temp.0, &ns, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES).unwrap();
        let key = Data::new_copy(b"corrupt-key");
        let value = Data::new_copy(b"corrupt-value");
        let path = cache.dir.join(format!("{:032x}.bin", hash_key(key.as_bytes())));

        let cases: &[fn(&mut Vec<u8>)] = &[
            |buf| buf.truncate(HEADER_LEN - 1),
            |buf| buf[0] ^= 0xff,
            |buf| buf[4] = 99,
            |buf| {
                let new_len = buf.len() - 1;
                buf.truncate(new_len);
            },
            |buf| {
                let last = buf.len() - 1;
                buf[last] ^= 0x01;
            },
        ];

        for corrupt in cases {
            cache.store(&key, &value, "test");
            let mut raw = fs::read(&path).unwrap();
            corrupt(&mut raw);
            fs::write(&path, raw).unwrap();
            assert!(cache.load(&key).is_none());
            assert!(!path.exists());
        }
    }

    #[test]
    fn entry_exceeding_max_entry_bytes_is_skipped() {
        let temp = TempDir::new("max-entry");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "metal", 64, "max-entry");
        let cache = DiskShaderCache::with_limits(&temp.0, &ns, MAX_TOTAL_BYTES, 8).unwrap();
        let key = Data::new_copy(b"big");
        cache.store(&key, &Data::new_copy(&[7u8; 9]), "too-big");
        assert!(cache.load(&key).is_none());
        assert_eq!(cache.stats().stores, 0);
        assert!(bin_files(&cache.dir).is_empty());
    }

    #[test]
    fn eviction_keeps_total_bytes_within_limit() {
        let temp = TempDir::new("evict");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "evict");
        let entry_size = (HEADER_LEN + 1 + 16) as u64;
        let max_total_bytes = entry_size * 2;
        let cache = DiskShaderCache::with_limits(&temp.0, &ns, max_total_bytes, MAX_ENTRY_BYTES).unwrap();
        for i in 0..4u8 {
            cache.store(&Data::new_copy(&[i]), &Data::new_copy(&[i; 16]), "evict");
        }
        let files = bin_files(&cache.dir);
        let total_bytes: u64 = files.iter().map(|p| fs::metadata(p).unwrap().len()).sum();
        assert_eq!(files.len(), 2);
        assert!(total_bytes <= max_total_bytes);
        assert!(cache.load(&Data::new_copy(&[0])).is_none());
        assert!(cache.load(&Data::new_copy(&[1])).is_none());
        assert!(cache.load(&Data::new_copy(&[2])).is_some());
        assert!(cache.load(&Data::new_copy(&[3])).is_some());
    }

    #[test]
    fn concurrent_stores_and_loads_stay_consistent() {
        let temp = TempDir::new("concurrent");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "concurrent");
        let cache = DiskShaderCache::with_limits(&temp.0, &ns, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES).unwrap();
        std::thread::scope(|scope| {
            for t in 0..4u8 {
                let cache = Arc::clone(&cache);
                scope.spawn(move || {
                    for i in 0..16u8 {
                        let key = Data::new_copy(&[t, i]);
                        let value = Data::new_copy(&[t, i, 1, 2, 3, 4]);
                        cache.store(&key, &value, "concurrent");
                        let loaded = cache.load(&key).expect("stored entry");
                        assert_eq!(loaded.as_bytes(), value.as_bytes());
                    }
                });
            }
        });
        assert_eq!(cache.stats().stores, 64);
        assert_eq!(cache.stats().hits, 64);
    }

    #[test]
    fn namespace_isolation_produces_distinct_dir_names() {
        let base = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "dev-a");
        let others = [
            CacheNamespace::with_parts("m999.0", "vulkan", 64, "dev-a"),
            CacheNamespace::with_parts(SKIA_VERSION, "metal", 64, "dev-a"),
            CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 32, "dev-a"),
            CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "dev-b"),
        ];
        let base_dir = base.dir_name();
        for other in others {
            assert_ne!(base_dir, other.dir_name());
        }
    }

    #[test]
    fn wgpu_cache_file_round_trip_persists_across_reopen() {
        let temp = TempDir::new("wgpu-round-trip");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "nvidia:blackwell");
        let store = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        assert!(store.load().is_none());
        let payload = b"vulkan-pipeline-cache-blob-v1";
        assert!(store.save(payload));
        assert_eq!(store.load().as_deref(), Some(&payload[..]));
        drop(store);

        let reopened = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        assert_eq!(reopened.load().as_deref(), Some(&payload[..]));
    }

    #[test]
    fn wgpu_cache_file_corrupt_data_is_deleted_and_returns_none() {
        let temp = TempDir::new("wgpu-corrupt");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "nvidia:corrupt");
        let store = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        let payload = b"valid-pipeline-cache-bytes";
        let cases: &[fn(&mut Vec<u8>)] = &[
            |buf| buf.truncate(WGPU_HEADER_LEN - 1),
            |buf| buf[0] ^= 0xff,
            |buf| buf[4] = 99,
            |buf| {
                let len = buf.len() - 1;
                buf.truncate(len);
            },
            |buf| {
                let last = buf.len() - 1;
                buf[last] ^= 0x01;
            },
        ];
        for corrupt in cases {
            assert!(store.save(payload));
            let mut raw = fs::read(&store.path).unwrap();
            corrupt(&mut raw);
            fs::write(&store.path, raw).unwrap();
            assert!(store.load().is_none());
            assert!(!store.path.exists());
        }
    }

    #[test]
    fn wgpu_cache_file_atomic_write_leaves_no_temp_files_and_overwrites_cleanly() {
        let temp = TempDir::new("wgpu-atomic");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "nvidia:atomic");
        let store = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        assert!(store.save(b"first-generation"));
        assert!(store.save(b"second-generation-larger-blob"));
        assert_eq!(store.load().as_deref(), Some(&b"second-generation-larger-blob"[..]));
        let entries: Vec<String> =
            fs::read_dir(&store.dir).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        assert_eq!(entries, vec![WGPU_CACHE_FILENAME.to_owned()]);
    }

    #[test]
    fn wgpu_cache_file_exceeding_max_bytes_or_empty_is_skipped() {
        let temp = TempDir::new("wgpu-limits");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "nvidia:limits");
        let store = WgpuCacheFile::with_max_bytes(&temp.0, &ns, 8).unwrap();
        assert!(!store.save(&[]));
        assert!(!store.save(&[5u8; 9]));
        assert!(store.load().is_none());
        assert!(!store.path.exists());
    }

    #[test]
    fn mem_read_cache_keeps_order_synchronized_across_reinsert_remove_and_eviction() {
        let mut cache = MemReadCache::default();
        let limit = 8;
        cache.insert_with_limit(1, b"k1", b"v1", limit);
        cache.insert_with_limit(2, b"k2", b"v2", limit);
        cache.insert_with_limit(1, b"k1", b"v1", limit);
        cache.insert_with_limit(3, b"k3", b"v3", limit);

        assert_eq!(cache.order.len(), cache.entries.len());
        assert_eq!(cache.get(1, b"k1"), Some(&b"v1"[..]));
        assert_eq!(cache.get(2, b"k2"), None);
        assert_eq!(cache.get(3, b"k3"), Some(&b"v3"[..]));

        cache.remove(1);
        assert_eq!(cache.order.len(), cache.entries.len());
        cache.insert_with_limit(1, b"k1", b"v1", limit);
        cache.insert_with_limit(4, b"k4", b"v4", limit);

        assert_eq!(cache.order.len(), cache.entries.len());
        assert_eq!(cache.get(3, b"k3"), None);
        assert_eq!(cache.get(1, b"k1"), Some(&b"v1"[..]));
        assert_eq!(cache.get(4, b"k4"), Some(&b"v4"[..]));
    }

    #[test]
    fn debounced_wgpu_cache_writer_coalesces_bursts_and_flushes_on_drop() {
        let temp = TempDir::new("wgpu-debounce");
        let ns = CacheNamespace::with_parts(SKIA_VERSION, "vulkan", 64, "nvidia:debounce");
        let store = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        let fetches = Arc::new(AtomicU64::new(0));
        let payload = Arc::new(Mutex::new(b"v1-pipeline-blob".to_vec()));
        let worker_fetches = Arc::clone(&fetches);
        let worker_payload = Arc::clone(&payload);
        let Ok(writer) = DebouncedCacheWriter::spawn(
            store,
            0,
            Duration::from_millis(40),
            Duration::from_millis(200),
            move || {
                worker_fetches.fetch_add(1, Ordering::Relaxed);
                Some(worker_payload.lock().unwrap_or_else(PoisonError::into_inner).clone())
            },
        ) else {
            panic!("spawn debounced writer");
        };

        for _ in 0..8 {
            writer.trigger();
        }
        *payload.lock().unwrap_or_else(PoisonError::into_inner) = b"v2-pipeline-blob".to_vec();
        writer.trigger();
        drop(writer);

        let count = fetches.load(Ordering::Relaxed);
        assert!((1..=2).contains(&count));
        let reopened = WgpuCacheFile::open(&temp.0, &ns).unwrap();
        assert_eq!(reopened.load().as_deref(), Some(&b"v2-pipeline-blob"[..]));
    }
}
