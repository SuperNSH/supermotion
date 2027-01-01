#[cfg(target_os = "linux")]
use std::os::fd::{FromRawFd, OwnedFd};
use std::{
    cell::Cell,
    ops::{Deref, DerefMut},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use skia_safe::{
    Canvas, IRect, Rect, RoundOut,
    gpu::{DirectContext, ganesh::context_options::PersistentCacheHandle},
    surfaces::raster_n32_premul,
};

use crate::{
    gpu::{NO_ADAPTER, device_limits, open_shared_device},
    shader_cache::WgpuPipelineCache,
};

pub const NO_GANESH: &str = "the GPU renderer needs a Metal or Vulkan device";
#[cfg(any(target_os = "linux", target_os = "windows"))]
const MAX_CACHED_SEMAPHORES: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub device_type: &'static str,
    pub backend: &'static str,
    pub is_cpu: bool,
}

impl GpuAdapterInfo {
    pub fn from_wgpu(info: &wgpu::AdapterInfo) -> Self {
        Self::from_parts(info.name.clone(), info.device_type, info.backend)
    }

    fn from_parts(name: String, device_type: wgpu::DeviceType, backend: wgpu::Backend) -> Self {
        Self {
            name,
            device_type: device_type_name(device_type),
            backend: backend_name(backend),
            is_cpu: device_type == wgpu::DeviceType::Cpu,
        }
    }
}

fn device_type_name(kind: wgpu::DeviceType) -> &'static str {
    match kind {
        wgpu::DeviceType::DiscreteGpu => "discrete",
        wgpu::DeviceType::IntegratedGpu => "integrated",
        wgpu::DeviceType::VirtualGpu => "virtual",
        wgpu::DeviceType::Cpu => "cpu",
        wgpu::DeviceType::Other => "other",
    }
}

fn backend_name(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Vulkan => "vulkan",
        wgpu::Backend::Metal => "metal",
        wgpu::Backend::Dx12 => "dx12",
        wgpu::Backend::Gl => "gl",
        wgpu::Backend::BrowserWebGpu => "webgpu",
        wgpu::Backend::Noop => "noop",
    }
}

pub struct SharedGpuContext {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    backend: wgpu::Backend,
    native: Option<Native>,
    persistent_cache: Option<PersistentCacheHandle>,
    wgpu_pipeline_cache: Option<WgpuPipelineCache>,
    queue_lock: Mutex<()>,
    #[cfg(target_os = "macos")]
    metal_canvas_lock: Mutex<()>,
    peak_vram_bytes: AtomicU64,
    tracked_vram_bytes: Arc<AtomicU64>,
}

pub struct TrackedVram {
    tracked: Arc<AtomicU64>,
    bytes: u64,
}

impl Drop for TrackedVram {
    fn drop(&mut self) {
        decrement_tracked_vram(&self.tracked, self.bytes);
    }
}

fn decrement_tracked_vram(tracked: &AtomicU64, bytes: u64) {
    let mut current = tracked.load(Ordering::Relaxed);
    loop {
        let next = current.saturating_sub(bytes);
        match tracked.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(observed) => current = observed,
        }
    }
}

#[cfg(target_os = "linux")]
pub struct VulkanExternalBuffer {
    buffer: wgpu::Buffer,
    pitch: u32,
}

#[cfg(target_os = "linux")]
impl VulkanExternalBuffer {
    pub fn wgpu_buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }

    pub fn pitch(&self) -> u32 {
        self.pitch
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueueSync(ash::vk::Semaphore);

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueueSync;

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl QueueSync {
    pub(crate) fn to_skia_semaphore(self) -> skia_safe::gpu::BackendSemaphore {
        use ash::vk::Handle;
        // SAFETY: the handle is a live Vulkan binary semaphore on the shared VkDevice.
        unsafe { skia_safe::gpu::ganesh::vk::backend_semaphores::make_vk(self.0.as_raw() as _) }
    }
}

#[cfg(target_os = "macos")]
pub(crate) struct MetalCanvasGuard<'a> {
    _guard: MutexGuard<'a, ()>,
}

#[cfg(target_os = "macos")]
impl Drop for MetalCanvasGuard<'_> {
    fn drop(&mut self) {
        HOLDS_METAL_CANVAS.set(false);
    }
}

thread_local! {
    static HOLDS_QUEUE: Cell<bool> = const { Cell::new(false) };
    #[cfg(target_os = "macos")]
    static HOLDS_METAL_CANVAS: Cell<bool> = const { Cell::new(false) };
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    static HOLDS_GANESH_QUEUE: Cell<Option<usize>> = const { Cell::new(None) };
}

pub struct QueueGuard<'a> {
    lock: Option<MutexGuard<'a, ()>>,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    prev_ganesh_slot: Option<Option<usize>>,
}

impl Drop for QueueGuard<'_> {
    fn drop(&mut self) {
        if self.lock.is_some() {
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            if let Some(prev) = self.prev_ganesh_slot {
                HOLDS_GANESH_QUEUE.set(prev);
                return;
            }
            HOLDS_QUEUE.set(false);
        }
    }
}

pub struct GaneshContext<'a> {
    shared: &'a SharedGpuContext,
    context: DirectContext,
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    queue_index: usize,
}

impl<'a> GaneshContext<'a> {
    pub(crate) fn lock_queue(&self) -> QueueGuard<'a> {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            self.shared.lock_ganesh_queue(self.queue_index)
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            self.shared.lock_queue()
        }
    }

    #[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
    pub(crate) fn queue_index(&self) -> usize {
        self.queue_index
    }
}

impl Deref for GaneshContext<'_> {
    type Target = DirectContext;

    fn deref(&self) -> &DirectContext {
        &self.context
    }
}

impl DerefMut for GaneshContext<'_> {
    fn deref_mut(&mut self) -> &mut DirectContext {
        &mut self.context
    }
}

impl Drop for GaneshContext<'_> {
    fn drop(&mut self) {
        // why: Skia submits to its VkQueue and waits on it when a context closes, and NVIDIA loses the device if another thread submits meanwhile.
        let _queue = self.lock_queue();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if self.context.has_new_vk_pipeline_cache_data() {
            self.context.store_vk_pipeline_cache_data_with_max_size(crate::shader_cache::MAX_ENTRY_BYTES);
        }
        self.context.release_resources_and_abandon();
        drop(_queue);
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        self.shared.release_ganesh_queue(self.queue_index);
    }
}

static SHARED: OnceLock<Result<SharedGpuContext, String>> = OnceLock::new();

// why: a process that exits while a Vulkan driver opens a device can crash, so the drop waits for the open.
#[must_use]
pub struct EarlyOpen {
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for EarlyOpen {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl SharedGpuContext {
    pub fn get() -> Result<&'static SharedGpuContext, String> {
        SHARED.get_or_init(Self::open).as_ref().map_err(Clone::clone)
    }

    pub fn open_early() -> EarlyOpen {
        let thread = std::thread::Builder::new().name("nsh-render-gpu-open".into()).spawn(|| {
            let _ = Self::get().and_then(Self::ganesh_available);
        });
        EarlyOpen { thread: thread.ok() }
    }

    fn open() -> Result<Self, String> {
        let ray_query_env = std::env::var_os("SUPERMOTION_RAY_QUERY");
        let (adapter, device, queue, queue_count) = open_with_ray_query_fallback(|allow_ray_query| {
            let attempted_ray_query = AtomicBool::new(false);
            let result = open_shared_device(NO_ADAPTER, |adapter| {
                let enable_ray_query = allow_ray_query
                    && should_enable_ray_query(
                        adapter.get_info().backend,
                        adapter.features(),
                        ray_query_env.as_deref(),
                    );
                if enable_ray_query {
                    attempted_ray_query.store(true, Ordering::Relaxed);
                }
                shared_device_descriptor(adapter, enable_ray_query)
            });
            (result, attempted_ray_query.load(Ordering::Relaxed))
        })?;
        // why: wgpu panics on an error no scope catches; each user of the device reads its own errors from its scope.
        device.on_uncaptured_error(Arc::new(|error: wgpu::Error| log::warn!("wgpu uncaptured error: {error}")));
        let backend = adapter.get_info().backend;
        let native = Native::of(&device, &queue, queue_count);
        let namespace = native.as_ref().and_then(Native::cache_namespace);
        let persistent_cache = namespace.as_ref().and_then(crate::shader_cache::open_persistent_cache);
        let wgpu_pipeline_cache = namespace.as_ref().and_then(|ns| WgpuPipelineCache::open(&device, ns));
        Ok(Self {
            adapter,
            device,
            queue,
            backend,
            native,
            persistent_cache,
            wgpu_pipeline_cache,
            queue_lock: Mutex::new(()),
            #[cfg(target_os = "macos")]
            metal_canvas_lock: Mutex::new(()),
            peak_vram_bytes: AtomicU64::new(0),
            tracked_vram_bytes: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn current_vram_bytes(&self) -> u64 {
        let reported = {
            #[cfg(target_os = "macos")]
            {
                use objc2_metal::MTLDevice;
                self.native.as_ref().map_or(0, |native| native.device.currentAllocatedSize() as u64)
            }
            #[cfg(not(target_os = "macos"))]
            {
                self.device.generate_allocator_report().map_or(0, |report| report.total_allocated_bytes)
            }
        };
        reported.max(self.tracked_vram_bytes.load(Ordering::Relaxed))
    }

    pub fn sample_vram_bytes(&self) -> u64 {
        let current = self.current_vram_bytes();
        self.peak_vram_bytes.fetch_max(current, Ordering::Relaxed);
        self.peak_vram_bytes.load(Ordering::Relaxed)
    }

    pub fn peak_vram_bytes(&self) -> u64 {
        self.sample_vram_bytes()
    }

    pub fn reset_peak_vram_bytes(&self) {
        let current = self.current_vram_bytes();
        self.peak_vram_bytes.store(current, Ordering::Relaxed);
    }

    pub fn record_vram_allocation(&self, bytes: u64) {
        let prev = self.tracked_vram_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.peak_vram_bytes.fetch_max(prev.saturating_add(bytes), Ordering::Relaxed);
    }

    pub fn record_vram_deallocation(&self, bytes: u64) {
        decrement_tracked_vram(&self.tracked_vram_bytes, bytes);
    }

    pub fn track_vram(&self, bytes: u64) -> TrackedVram {
        self.record_vram_allocation(bytes);
        TrackedVram { tracked: Arc::clone(&self.tracked_vram_bytes), bytes }
    }

    pub fn record_vram_peak(&self, bytes: u64) {
        self.peak_vram_bytes.fetch_max(bytes, Ordering::Relaxed);
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    pub fn adapter_info(&self) -> GpuAdapterInfo {
        GpuAdapterInfo::from_wgpu(&self.adapter.get_info())
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    pub fn backend(&self) -> wgpu::Backend {
        self.backend
    }

    pub fn wgpu_pipeline_cache(&self) -> Option<&wgpu::PipelineCache> {
        self.wgpu_pipeline_cache.as_ref().map(WgpuPipelineCache::cache)
    }

    pub(crate) fn save_wgpu_pipeline_cache(&self) {
        if let Some(cache) = &self.wgpu_pipeline_cache {
            cache.save();
        }
    }

    pub fn ganesh_available(&self) -> Result<(), String> {
        static PROBE: OnceLock<Result<(), String>> = OnceLock::new();
        PROBE.get_or_init(|| self.direct_context().map(drop)).clone()
    }

    pub fn direct_context(&self) -> Result<GaneshContext<'_>, String> {
        self.direct_context_with_cache(self.persistent_cache.as_ref())
    }

    fn direct_context_with_cache(
        &self,
        persistent_cache: Option<&PersistentCacheHandle>,
    ) -> Result<GaneshContext<'_>, String> {
        let native = self.native.as_ref().ok_or_else(|| format!("{NO_GANESH}, not {:?}", self.backend))?;
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            let (context, queue_index) = native.direct_context(persistent_cache)?;
            Ok(GaneshContext { shared: self, context, queue_index })
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            Ok(GaneshContext { shared: self, context: native.direct_context(persistent_cache)? })
        }
    }

    pub(crate) fn is_multi_queue(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            self.native.as_ref().is_some_and(|native| native.pool.queues.len() > 1)
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            false
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn lock_metal_canvas(&self) -> Option<MetalCanvasGuard<'_>> {
        if self.backend != wgpu::Backend::Metal || HOLDS_METAL_CANVAS.get() {
            return None;
        }
        let guard = self.metal_canvas_lock.lock().unwrap_or_else(PoisonError::into_inner);
        HOLDS_METAL_CANVAS.set(true);
        Some(MetalCanvasGuard { _guard: guard })
    }

    // why: vkQueueSubmit needs external synchronization, and wgpu's VkQueue[0] is shared across threads.
    pub fn lock_queue(&self) -> QueueGuard<'_> {
        if self.backend != wgpu::Backend::Vulkan || HOLDS_QUEUE.get() {
            return QueueGuard {
                lock: None,
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                prev_ganesh_slot: None,
            };
        }
        let lock = self.queue_lock.lock().unwrap_or_else(PoisonError::into_inner);
        HOLDS_QUEUE.set(true);
        QueueGuard {
            lock: Some(lock),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            prev_ganesh_slot: None,
        }
    }

    pub fn holds_queue(&self) -> bool {
        HOLDS_QUEUE.get()
    }

    #[cfg(test)]
    pub(crate) fn holds_any_queue(&self) -> bool {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if HOLDS_GANESH_QUEUE.get().is_some() {
            return true;
        }
        self.holds_queue()
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn lock_ganesh_queue(&self, queue_index: usize) -> QueueGuard<'_> {
        if self.backend != wgpu::Backend::Vulkan {
            return QueueGuard { lock: None, prev_ganesh_slot: None };
        }
        if queue_index == 0 {
            return self.lock_queue();
        }
        if HOLDS_GANESH_QUEUE.get() == Some(queue_index) {
            return QueueGuard { lock: None, prev_ganesh_slot: None };
        }
        let Some(native) = &self.native else {
            return self.lock_queue();
        };
        let Some(slot_lock) = native.pool.locks.get(queue_index) else {
            return self.lock_queue();
        };
        let lock = slot_lock.lock().unwrap_or_else(PoisonError::into_inner);
        let prev = HOLDS_GANESH_QUEUE.replace(Some(queue_index));
        QueueGuard { lock: Some(lock), prev_ganesh_slot: Some(prev) }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn release_ganesh_queue(&self, queue_index: usize) {
        if let Some(native) = &self.native {
            native.pool.release_skia_slot(queue_index);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn acquire_skia_signal_sync(&self) -> Option<QueueSync> {
        if !self.is_multi_queue() {
            return None;
        }
        let native = self.native.as_ref()?;
        if let Some(sem) = native.pool.free_semaphores.lock().unwrap_or_else(PoisonError::into_inner).pop() {
            return Some(QueueSync(sem));
        }
        self.create_wgpu_signal_sync()
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    #[allow(dead_code)]
    pub(crate) fn acquire_skia_signal_sync(&self) -> Option<QueueSync> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn recycle_unused_sync(&self, sync: QueueSync) {
        if let Some(native) = &self.native {
            let mut pool = native.pool.free_semaphores.lock().unwrap_or_else(PoisonError::into_inner);
            if pool.len() < MAX_CACHED_SEMAPHORES {
                pool.push(sync.0);
                return;
            }
            drop(pool);
            // SAFETY: semaphore is idle/unused and pool reached capacity.
            unsafe { native.device.destroy_semaphore(sync.0, None) };
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    #[allow(dead_code)]
    pub(crate) fn recycle_unused_sync(&self, _sync: QueueSync) {}

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn destroy_sync(&self, sync: QueueSync) {
        if let Some(native) = &self.native {
            // SAFETY: caller verified the semaphore is idle or never submitted before destruction.
            unsafe { native.device.destroy_semaphore(sync.0, None) };
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    #[allow(dead_code)]
    pub(crate) fn destroy_sync(&self, _sync: QueueSync) {}

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn create_wgpu_signal_sync(&self) -> Option<QueueSync> {
        let native = self.native.as_ref()?;
        let info = ash::vk::SemaphoreCreateInfo::default();
        // SAFETY: creating a plain binary semaphore on the live shared VkDevice.
        unsafe { native.device.create_semaphore(&info, None) }.ok().map(QueueSync)
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn submit_wgpu(
        &self,
        commands: wgpu::CommandBuffer,
        waits: &mut Vec<QueueSync>,
        signal_for_skia: bool,
    ) -> (wgpu::SubmissionIndex, Option<QueueSync>) {
        self.submit_wgpu_inner(commands, waits, signal_for_skia, None)
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn submit_wgpu_tracked(
        &self,
        commands: wgpu::CommandBuffer,
        waits: &mut Vec<QueueSync>,
        done: Arc<AtomicBool>,
    ) -> wgpu::SubmissionIndex {
        self.submit_wgpu_inner(commands, waits, false, Some(done)).0
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    fn submit_wgpu_inner(
        &self,
        commands: wgpu::CommandBuffer,
        waits: &mut Vec<QueueSync>,
        signal_for_skia: bool,
        done: Option<Arc<AtomicBool>>,
    ) -> (wgpu::SubmissionIndex, Option<QueueSync>) {
        if !self.is_multi_queue() {
            waits.clear();
            let _queue = self.lock_queue();
            let submission = self.queue.submit([commands]);
            if let Some(done) = done {
                self.queue.on_submitted_work_done(move || {
                    done.store(true, Ordering::Release);
                });
            }
            return (submission, None);
        }
        let pending_waits = std::mem::take(waits);
        let signal = if signal_for_skia { self.acquire_skia_signal_sync() } else { None };
        let _queue = self.lock_queue();
        let mut staged = false;
        // SAFETY: only stages semaphores on wgpu's VkQueue[0] while `lock_queue` serializes access.
        if let Some(hq) = unsafe { self.queue.as_hal::<wgpu::hal::api::Vulkan>() } {
            for sync in &pending_waits {
                hq.add_wait_semaphore(sync.0, None, ash::vk::PipelineStageFlags::ALL_COMMANDS);
            }
            if let Some(sig) = signal {
                hq.add_signal_semaphore(sig.0, None);
            }
            staged = true;
        }
        let submission = self.queue.submit([commands]);
        if !staged {
            waits.extend(pending_waits);
            if let Some(sig) = signal {
                self.destroy_sync(sig);
            }
            if let Some(done) = done {
                self.queue.on_submitted_work_done(move || {
                    done.store(true, Ordering::Release);
                });
            }
            return (submission, None);
        }
        let mut consumed_waits = Vec::new();
        let mut signal_out = None;
        // SAFETY: removes any unconsumed semaphores from wgpu's VkQueue[0] while `lock_queue` is held.
        if let Some(hq) = unsafe { self.queue.as_hal::<wgpu::hal::api::Vulkan>() } {
            for sync in pending_waits {
                if hq.remove_wait_semaphore(sync.0) {
                    waits.push(sync);
                } else {
                    consumed_waits.push(sync.0);
                }
            }
            if let Some(sig) = signal {
                if hq.remove_signal_semaphore(sig.0) {
                    self.destroy_sync(sig);
                } else {
                    signal_out = Some(sig);
                }
            }
        }
        if !consumed_waits.is_empty()
            && let Some(native) = &self.native
        {
            let pool = Arc::clone(&native.pool.free_semaphores);
            let device = native.device.clone();
            self.queue.on_submitted_work_done(move || {
                let mut overflow = Vec::new();
                {
                    let mut guard = pool.lock().unwrap_or_else(PoisonError::into_inner);
                    for sem in consumed_waits {
                        if guard.len() < MAX_CACHED_SEMAPHORES {
                            guard.push(sem);
                        } else {
                            overflow.push(sem);
                        }
                    }
                }
                for sem in overflow {
                    // SAFETY: submitted work waiting on `sem` has completed and pool reached capacity.
                    unsafe { device.destroy_semaphore(sem, None) };
                }
                if let Some(done) = done {
                    done.store(true, Ordering::Release);
                }
            });
        } else if let Some(done) = done {
            self.queue.on_submitted_work_done(move || {
                done.store(true, Ordering::Release);
            });
        }
        (submission, signal_out)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    pub(crate) fn submit_wgpu(
        &self,
        commands: wgpu::CommandBuffer,
        waits: &mut Vec<QueueSync>,
        _signal_for_skia: bool,
    ) -> (wgpu::SubmissionIndex, Option<QueueSync>) {
        waits.clear();
        let _queue = self.lock_queue();
        (self.queue.submit([commands]), None)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    pub(crate) fn submit_wgpu_tracked(
        &self,
        commands: wgpu::CommandBuffer,
        waits: &mut Vec<QueueSync>,
        done: Arc<AtomicBool>,
    ) -> wgpu::SubmissionIndex {
        waits.clear();
        let _queue = self.lock_queue();
        let submission = self.queue.submit([commands]);
        self.queue.on_submitted_work_done(move || {
            done.store(true, Ordering::Release);
        });
        submission
    }

    pub fn wait_submission(&self, submission: wgpu::SubmissionIndex) -> Result<(), String> {
        self.device
            .poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: None })
            .map(|_| ())
            .map_err(|error| format!("waiting for GPU submission: {error}"))
    }

    #[cfg(target_os = "linux")]
    pub fn vulkan_device_uuid(&self) -> Option<[u8; 16]> {
        if self.backend != wgpu::Backend::Vulkan {
            return None;
        }
        let native = self.native.as_ref()?;
        if native.instance_api_version < ash::vk::API_VERSION_1_1 {
            return None;
        }
        // SAFETY: queries core Vulkan 1.0 properties of the live physical device from its owning instance.
        let props1 = unsafe { native.instance.get_physical_device_properties(native.physical) };
        if props1.api_version < ash::vk::API_VERSION_1_1 {
            return None;
        }
        let mut id_props = ash::vk::PhysicalDeviceIDProperties::default();
        let mut props2 = ash::vk::PhysicalDeviceProperties2::default().push_next(&mut id_props);
        // SAFETY: both instance and physical device support Vulkan >= 1.1 and `id_props` lives through the call.
        unsafe { native.instance.get_physical_device_properties2(native.physical, &mut props2) };
        Some(id_props.device_uuid)
    }

    #[cfg(target_os = "linux")]
    pub fn supports_vulkan_external_memory_fd(&self) -> bool {
        self.backend == wgpu::Backend::Vulkan
            && self.device.features().contains(wgpu::Features::VULKAN_EXTERNAL_MEMORY_FD)
            && self.native.as_ref().is_some_and(|native| native.instance_api_version >= ash::vk::API_VERSION_1_1)
    }

    #[cfg(target_os = "linux")]
    pub fn alloc_external_nv12_buffer(
        &self,
        width: u32,
        height: u32,
        pitch: u32,
    ) -> Result<(VulkanExternalBuffer, OwnedFd, u64), String> {
        if !self.supports_vulkan_external_memory_fd() {
            return Err("Vulkan external memory fd is not supported on this device".to_owned());
        }
        let native = self.native.as_ref().ok_or_else(|| "no native Vulkan device handle".to_owned())?;
        if width == 0 || height == 0 || !height.is_multiple_of(2) || pitch < width {
            return Err(format!("invalid external NV12 geometry {width}x{height} pitch {pitch}"));
        }
        let byte_size = u64::from(pitch)
            .checked_mul(u64::from(height))
            .and_then(|luma| luma.checked_mul(3))
            .map(|scaled| scaled / 2)
            .ok_or_else(|| format!("external NV12 buffer size overflow for {width}x{height} pitch {pitch}"))?;
        let mut external_info = ash::vk::ExternalMemoryBufferCreateInfo::default()
            .handle_types(ash::vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        let create_info = ash::vk::BufferCreateInfo::default()
            .size(byte_size)
            .usage(
                ash::vk::BufferUsageFlags::STORAGE_BUFFER
                    | ash::vk::BufferUsageFlags::TRANSFER_SRC
                    | ash::vk::BufferUsageFlags::TRANSFER_DST,
            )
            .sharing_mode(ash::vk::SharingMode::EXCLUSIVE)
            .push_next(&mut external_info);
        // SAFETY: `native.device` is live and `external_info` outlives `create_buffer`.
        let vk_buffer = unsafe { native.device.create_buffer(&create_info, None) }
            .map_err(|error| format!("vkCreateBuffer for external NV12 failed: {error}"))?;
        // SAFETY: `vk_buffer` was just created on `native.device`.
        let req = unsafe { native.device.get_buffer_memory_requirements(vk_buffer) };
        // SAFETY: queries memory properties of the live physical device from its owning instance.
        let mem_props = unsafe { native.instance.get_physical_device_memory_properties(native.physical) };
        let memory_type_index = (0..mem_props.memory_type_count).find(|&i| {
            (req.memory_type_bits & (1u32 << i)) != 0
                && mem_props.memory_types[i as usize]
                    .property_flags
                    .contains(ash::vk::MemoryPropertyFlags::DEVICE_LOCAL)
        });
        let Some(memory_type_index) = memory_type_index else {
            // SAFETY: destroys the unbound buffer when no suitable memory type exists.
            unsafe { native.device.destroy_buffer(vk_buffer, None) };
            return Err("no DEVICE_LOCAL Vulkan memory type supports external NV12 export".to_owned());
        };
        let mut export_info = ash::vk::ExportMemoryAllocateInfo::default()
            .handle_types(ash::vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        // why: NVIDIA drivers require dedicated allocation for reliable OPAQUE_FD import into CUDA.
        let mut dedicated_info = ash::vk::MemoryDedicatedAllocateInfo::default().buffer(vk_buffer);
        let alloc_info = ash::vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(memory_type_index)
            .push_next(&mut export_info)
            .push_next(&mut dedicated_info);
        // SAFETY: `native.device` is live; `export_info` and `dedicated_info` outlive `allocate_memory`.
        let vk_memory = match unsafe { native.device.allocate_memory(&alloc_info, None) } {
            Ok(memory) => memory,
            Err(error) => {
                // SAFETY: destroys `vk_buffer` because memory allocation failed before binding.
                unsafe { native.device.destroy_buffer(vk_buffer, None) };
                return Err(format!("vkAllocateMemory for external NV12 failed: {error}"));
            }
        };
        // SAFETY: `vk_memory` matches `req.size` and `req.memory_type_bits` for `vk_buffer`.
        if let Err(error) = unsafe { native.device.bind_buffer_memory(vk_buffer, vk_memory, 0) } {
            // SAFETY: cleans up buffer and memory on bind failure.
            unsafe {
                native.device.destroy_buffer(vk_buffer, None);
                native.device.free_memory(vk_memory, None);
            }
            return Err(format!("vkBindBufferMemory for external NV12 failed: {error}"));
        }
        let ext_fd = ash::khr::external_memory_fd::Device::new(&native.instance, &native.device);
        let get_fd_info = ash::vk::MemoryGetFdInfoKHR::default()
            .memory(vk_memory)
            .handle_type(ash::vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        // SAFETY: `vk_memory` was allocated with `OPAQUE_FD` exportability on `native.device`.
        let raw_fd = match unsafe { ext_fd.get_memory_fd(&get_fd_info) } {
            Ok(fd) if fd >= 0 => fd,
            Ok(fd) => {
                // SAFETY: cleans up buffer and memory when driver returns an invalid fd.
                unsafe {
                    native.device.destroy_buffer(vk_buffer, None);
                    native.device.free_memory(vk_memory, None);
                }
                return Err(format!("vkGetMemoryFdKHR returned invalid fd {fd}"));
            }
            Err(error) => {
                // SAFETY: cleans up buffer and memory on fd export failure.
                unsafe {
                    native.device.destroy_buffer(vk_buffer, None);
                    native.device.free_memory(vk_memory, None);
                }
                return Err(format!("vkGetMemoryFdKHR failed: {error}"));
            }
        };
        // SAFETY: `vkGetMemoryFdKHR` returned a freshly owned non-negative POSIX fd.
        let owned_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
        let drop_device = native.device.clone();
        let tracked = Arc::clone(&self.tracked_vram_bytes);
        let alloc_bytes = req.size;
        self.record_vram_allocation(alloc_bytes);
        let drop_callback: wgpu::hal::DropCallback = Box::new(move || {
            decrement_tracked_vram(&tracked, alloc_bytes);
            // SAFETY: runs only after wgpu finishes using the buffer and releases the HAL wrapper.
            unsafe {
                drop_device.destroy_buffer(vk_buffer, None);
                drop_device.free_memory(vk_memory, None);
            }
        });
        // SAFETY: `vk_buffer` is bound for `byte_size` bytes, never mapped by wgpu, and destroyed only in `drop_callback`.
        let hal_buf = unsafe { wgpu::hal::vulkan::Buffer::from_raw_externally_owned(vk_buffer, drop_callback) };
        let desc = wgpu::BufferDescriptor {
            label: Some("nsh external nv12"),
            size: byte_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        };
        // SAFETY: `hal_buf` was created on this Vulkan device with matching size and usage flags.
        let buffer = unsafe { self.device.create_buffer_from_hal::<wgpu::hal::api::Vulkan>(hal_buf, &desc) };
        Ok((VulkanExternalBuffer { buffer, pitch }, owned_fd, req.size))
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn signal_from_wgpu(&self) -> Option<QueueSync> {
        if !self.is_multi_queue() {
            return None;
        }
        let native = self.native.as_ref()?;
        let sync = self.acquire_skia_signal_sync()?;
        let _queue = self.lock_queue();
        let info = ash::vk::SubmitInfo::default().signal_semaphores(std::slice::from_ref(&sync.0));
        // SAFETY: `lock_queue` externally synchronizes VkQueue[0], and a signal-only submit happens after all prior submits on VkQueue[0].
        let submitted = unsafe { native.device.queue_submit(native.pool.queues[0], &[info], ash::vk::Fence::null()) };
        drop(_queue);
        match submitted {
            Ok(()) => Some(sync),
            Err(_) => {
                self.destroy_sync(sync);
                None
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    pub(crate) fn signal_from_wgpu(&self) -> Option<QueueSync> {
        None
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn queue_family(&self) -> Option<u32> {
        self.native.as_ref().map(|native| native.family)
    }

    #[cfg(target_os = "macos")]
    pub fn metal_device(&self) -> Option<&objc2::runtime::ProtocolObject<dyn objc2_metal::MTLDevice>> {
        self.native.as_ref().map(|native| &*native.device)
    }
}

pub(crate) fn paint_text(canvas: &Canvas, ink: Rect, paint: impl Fn(&Canvas)) {
    let matrix = canvas.local_to_device_as_3x3();
    if !matrix.has_perspective() || canvas.direct_context().is_none() {
        return paint(canvas);
    }
    let device = matrix.map_rect(ink).0.round_out();
    let Some(area) = canvas.device_clip_bounds().and_then(|clip| IRect::intersect(&device, &clip)) else {
        return;
    };
    // why: Ganesh's shader for text in perspective reads glyph atlas texels that nothing wrote, so the CPU draws this text.
    let Some(mut surface) = raster_n32_premul(area.size()) else {
        return paint(canvas);
    };
    surface.canvas().translate((-area.left, -area.top)).concat(&matrix);
    paint(surface.canvas());
    canvas.save();
    canvas.reset_matrix();
    canvas.draw_image(surface.image_snapshot(), (area.left, area.top), None);
    canvas.restore();
}

fn context_options(persistent_cache: Option<&PersistentCacheHandle>) -> skia_safe::gpu::ContextOptions {
    let mut options = skia_safe::gpu::ContextOptions::new();
    // why: Skia Ganesh's glyph atlas and path caches shift UV/mask packing between warm and cold contexts.
    options.allow_path_mask_caching = false;
    options.disable_distance_field_paths = true;
    options.min_distance_field_font_size = 128.0;
    options.glyphs_as_paths_font_size = 128.0;
    // why: reduced_shader_variations drops Skia Ganesh's specialized rrect shaders, shifting cached vs direct stroked corners by up to 14 LSB.
    options.reduced_shader_variations = false;
    // why: GrContextOptions holds a raw non-owning pointer, so SharedGpuContext keeps the handle alive for every DirectContext built from it.
    options.set_persistent_cache(persistent_cache);
    options
}

#[cfg(target_os = "macos")]
pub(crate) struct Native {
    pub(crate) device: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLDevice>>,
    pub(crate) queue: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLCommandQueue>>,
}

#[cfg(target_os = "macos")]
impl Native {
    fn of(device: &wgpu::Device, queue: &wgpu::Queue, _queue_count: u32) -> Option<Self> {
        use objc2::Message;
        // SAFETY: the handles are only read and retained; wgpu keeps using them as before.
        let device = unsafe { device.as_hal::<wgpu::hal::api::Metal>() }?.raw_device().clone();
        // SAFETY: as above.
        let queue = unsafe { queue.as_hal::<wgpu::hal::api::Metal>() }?.as_raw().retain();
        Some(Self { device, queue })
    }

    fn cache_namespace(&self) -> Option<crate::shader_cache::CacheNamespace> {
        Some(crate::shader_cache::CacheNamespace::metal(&self.device))
    }

    fn direct_context(&self, persistent_cache: Option<&PersistentCacheHandle>) -> Result<DirectContext, String> {
        use skia_safe::gpu::{direct_contexts, mtl};
        // SAFETY: both handles are live Metal objects; Skia retains its own references to them.
        let backend = unsafe {
            mtl::BackendContext::new(
                objc2::rc::Retained::as_ptr(&self.device).cast(),
                objc2::rc::Retained::as_ptr(&self.queue).cast(),
            )
        };
        let options = context_options(persistent_cache);
        direct_contexts::make_metal(&backend, Some(&options)).ok_or_else(|| "Skia refused the Metal device".to_owned())
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
struct QueuePool {
    queues: Vec<ash::vk::Queue>,
    locks: Vec<Mutex<()>>,
    users: Mutex<Vec<usize>>,
    free_semaphores: Arc<Mutex<Vec<ash::vk::Semaphore>>>,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl QueuePool {
    fn new(device: &ash::Device, primary: ash::vk::Queue, family: u32, count: u32) -> Self {
        let count = count.max(1) as usize;
        let mut queues = Vec::with_capacity(count);
        queues.push(primary);
        for index in 1..count {
            // SAFETY: logical device was created with `count` queues on `family`.
            queues.push(unsafe { device.get_device_queue(family, index as u32) });
        }
        let locks = (0..count).map(|_| Mutex::new(())).collect();
        let users = Mutex::new(vec![0; count]);
        Self { queues, locks, users, free_semaphores: Arc::new(Mutex::new(Vec::new())) }
    }

    fn acquire_skia_slot(&self) -> usize {
        if self.queues.len() <= 1 {
            return 0;
        }
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = (1..self.queues.len()).min_by_key(|&i| users[i]).unwrap_or(0);
        users[slot] += 1;
        slot
    }

    fn release_skia_slot(&self, slot: usize) {
        if slot > 0 && slot < self.queues.len() {
            let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
            users[slot] = users[slot].saturating_sub(1);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) struct Native {
    entry: ash::Entry,
    instance: ash::Instance,
    instance_api_version: u32,
    physical: ash::vk::PhysicalDevice,
    device: ash::Device,
    pool: QueuePool,
    family: u32,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn skia_vk_version(instance_api_version: u32) -> skia_safe::gpu::vk::Version {
    // why: Skia rejects Vulkan devices such as Mesa llvmpipe when told an API version above 1.1.0 without matching extensions.
    let version = if instance_api_version == 0 {
        ash::vk::API_VERSION_1_1
    } else {
        instance_api_version.min(ash::vk::API_VERSION_1_1)
    };
    skia_safe::gpu::vk::Version::new(
        ash::vk::api_version_major(version) as usize,
        ash::vk::api_version_minor(version) as usize,
        ash::vk::api_version_patch(version) as usize,
    )
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Native {
    fn of(device: &wgpu::Device, _queue: &wgpu::Queue, queue_count: u32) -> Option<Self> {
        // SAFETY: the handles are only read and cloned; wgpu keeps owning them for the process's life.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let shared = hal.shared_instance();
        let raw_device = hal.raw_device().clone();
        let family = hal.queue_family_index();
        let pool = QueuePool::new(&raw_device, hal.raw_queue(), family, queue_count);
        Some(Self {
            entry: shared.entry().clone(),
            instance: shared.raw_instance().clone(),
            instance_api_version: shared.instance_api_version(),
            physical: hal.raw_physical_device(),
            device: raw_device,
            pool,
            family,
        })
    }

    fn cache_namespace(&self) -> Option<crate::shader_cache::CacheNamespace> {
        Some(crate::shader_cache::CacheNamespace::vulkan(&self.instance, self.physical))
    }

    fn direct_context(
        &self,
        persistent_cache: Option<&PersistentCacheHandle>,
    ) -> Result<(DirectContext, usize), String> {
        use ash::vk::Handle;
        use skia_safe::gpu::{direct_contexts, vk};
        let slot = self.pool.acquire_skia_slot();
        let queue = self.pool.queues[slot];
        let entry = self.entry.clone();
        let instance = self.instance.clone();
        let get_proc = move |of: vk::GetProcOf| -> vk::GetProcResult {
            // SAFETY: Skia passes handles of the instance and device below and NUL-terminated names.
            let found = unsafe {
                match of {
                    vk::GetProcOf::Instance(raw, name) => {
                        entry.get_instance_proc_addr(ash::vk::Instance::from_raw(raw as usize as u64), name)
                    }
                    vk::GetProcOf::Device(raw, name) => {
                        (instance.fp_v1_0().get_device_proc_addr)(ash::vk::Device::from_raw(raw as usize as u64), name)
                    }
                }
            };
            found.map_or(std::ptr::null(), |function| function as vk::GetProcResult)
        };
        // SAFETY: wgpu keeps the instance, device and queue alive for the process; the context outlives none of them.
        let backend = unsafe {
            vk::BackendContext::new_builder(
                self.instance.handle().as_raw() as usize as _,
                self.physical.as_raw() as usize as _,
                self.device.handle().as_raw() as usize as _,
                (queue.as_raw() as usize as _, self.family as usize),
                &get_proc,
                // why: passing None lets Skia query vkEnumerateInstanceVersion above wgpu's instance version and reject the device.
                Some(skia_vk_version(self.instance_api_version)),
            )
            .build()
        };
        let options = context_options(persistent_cache);
        match direct_contexts::make_vulkan(&backend, Some(&options)) {
            Some(context) => Ok((context, slot)),
            None => {
                self.pool.release_skia_slot(slot);
                Err("Skia refused the Vulkan device".to_owned())
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) struct Native;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl Native {
    fn of(_device: &wgpu::Device, _queue: &wgpu::Queue, _queue_count: u32) -> Option<Self> {
        None
    }

    fn cache_namespace(&self) -> Option<crate::shader_cache::CacheNamespace> {
        None
    }

    fn direct_context(&self, _persistent_cache: Option<&PersistentCacheHandle>) -> Result<DirectContext, String> {
        Err(NO_GANESH.to_owned())
    }
}

fn shared_device_descriptor(adapter: &wgpu::Adapter, enable_ray_query: bool) -> wgpu::DeviceDescriptor<'static> {
    let mut required_features = adapter.features() - wgpu::Features::all_experimental_mask();
    let experimental_features = if enable_ray_query {
        required_features |= wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        // SAFETY: EXPERIMENTAL_RAY_QUERY is enabled on supported Vulkan adapters (opt-out via SUPERMOTION_RAY_QUERY=0).
        unsafe { wgpu::ExperimentalFeatures::enabled() }
    } else {
        wgpu::ExperimentalFeatures::disabled()
    };
    wgpu::DeviceDescriptor {
        label: Some("nsh-render shared"),
        // why: GPU views share this device, and NSH's renderers expect every stable feature; experimental ones are explicitly gated.
        required_features,
        required_limits: device_limits(adapter.limits()),
        experimental_features,
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..Default::default()
    }
}

fn open_with_ray_query_fallback<T>(mut attempt: impl FnMut(bool) -> (Result<T, String>, bool)) -> Result<T, String> {
    let (first, tried_ray_query) = attempt(true);
    match first {
        Ok(value) => Ok(value),
        Err(first_error) if tried_ray_query => {
            log::warn!(
                "opening shared GPU device with EXPERIMENTAL_RAY_QUERY failed ({first_error}); retrying without ray query"
            );
            attempt(false).0
        }
        Err(error) => Err(error),
    }
}

fn should_enable_ray_query(backend: wgpu::Backend, features: wgpu::Features, env: Option<&std::ffi::OsStr>) -> bool {
    if !features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        return false;
    }
    if env == Some(std::ffi::OsStr::new("0")) {
        return false;
    }
    backend == wgpu::Backend::Vulkan || env == Some(std::ffi::OsStr::new("1"))
}

#[cfg(test)]
mod tests {
    use skia_safe::{AlphaType, Color, ColorType, ImageInfo, gpu};

    use super::*;

    fn shared() -> &'static SharedGpuContext {
        SharedGpuContext::get().expect("this machine has a GPU adapter")
    }

    #[test]
    fn an_early_open_has_finished_once_it_is_dropped() {
        drop(SharedGpuContext::open_early());
        assert!(SHARED.get().is_some());
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn painters_share_at_most_four_vulkan_queues_of_their_own() {
        let Some(native) = &shared().native else { return };
        assert!(native.pool.queues.len() <= 5, "{} queues", native.pool.queues.len());
    }

    #[test]
    fn the_shared_context_is_opened_once() {
        assert!(std::ptr::eq(shared(), shared()));
        assert!(shared().device().limits().max_texture_dimension_2d >= 2048);
    }

    #[test]
    fn a_ganesh_context_on_the_shared_device_draws_and_reads_back() {
        let shared = shared();
        let ganesh = matches!(shared.backend(), wgpu::Backend::Metal | wgpu::Backend::Vulkan);
        if cfg!(target_os = "macos") {
            assert_eq!(shared.backend(), wgpu::Backend::Metal);
        }
        let mut context = match shared.direct_context() {
            Ok(context) => context,
            Err(message) => {
                assert!(!ganesh, "{message}");
                return;
            }
        };
        assert!(ganesh);
        let _queue = context.lock_queue();
        let info = ImageInfo::new((8, 8), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut surface =
            gpu::surfaces::render_target(&mut context, gpu::Budgeted::Yes, &info, None, None, None, None, None)
                .expect("a Ganesh render target");
        surface.canvas().clear(Color::from_argb(255, 10, 200, 30));
        let mut out = vec![0u8; 8 * 8 * 4];
        assert!(surface.read_pixels(&info, &mut out, 32, (0, 0)));
        assert_eq!(&out[..4], &[10, 200, 30, 255]);
    }

    #[test]
    fn the_shared_device_has_the_adapters_stable_features_and_limits_for_gpu_views() {
        let shared = shared();
        let adapter = shared.adapter();
        let stable_expected = adapter.features() - wgpu::Features::all_experimental_mask();
        let mut expected = stable_expected;
        if should_enable_ray_query(
            shared.backend(),
            adapter.features(),
            std::env::var_os("SUPERMOTION_RAY_QUERY").as_deref(),
        ) {
            expected |= wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        }
        let actual = shared.device().features();
        assert!(actual == expected || actual == stable_expected, "unexpected features: {actual:?}");
        let (device, wanted) = (shared.device().limits(), adapter.limits());
        assert_eq!(device.max_storage_buffers_per_shader_stage, wanted.max_storage_buffers_per_shader_stage);
        assert_eq!(device.max_compute_workgroup_size_x, wanted.max_compute_workgroup_size_x);
        assert!(device.max_non_sampler_bindings <= 65_536);
    }

    #[test]
    fn a_held_queue_lock_passes_on_the_same_thread() {
        let shared = shared();
        let _outer = shared.lock_queue();
        let _inner = shared.lock_queue();
    }

    #[test]
    fn context_options_disables_reduced_shader_variations_and_path_mask_caching() {
        let options = context_options(None);
        assert!(!options.reduced_shader_variations);
        assert!(!options.allow_path_mask_caching);
        assert!(options.disable_distance_field_paths);
        assert_eq!(options.min_distance_field_font_size, 128.0);
        assert_eq!(options.glyphs_as_paths_font_size, 128.0);
    }

    #[test]
    fn adapter_info_maps_device_types_and_backends() {
        let discrete =
            GpuAdapterInfo::from_parts("Tesla T4".to_owned(), wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        assert_eq!(
            discrete,
            GpuAdapterInfo { name: "Tesla T4".to_owned(), device_type: "discrete", backend: "vulkan", is_cpu: false }
        );
        let cpu = GpuAdapterInfo::from_parts(
            "llvmpipe (LLVM 15.0.7, 256 bits)".to_owned(),
            wgpu::DeviceType::Cpu,
            wgpu::Backend::Vulkan,
        );
        assert_eq!(cpu.device_type, "cpu");
        assert!(cpu.is_cpu);
        assert_eq!(
            GpuAdapterInfo::from_parts("Apple M3".to_owned(), wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Metal)
                .device_type,
            "integrated"
        );
        assert_eq!(
            GpuAdapterInfo::from_parts("VirtIO".to_owned(), wgpu::DeviceType::VirtualGpu, wgpu::Backend::Vulkan)
                .device_type,
            "virtual"
        );
        assert_eq!(
            GpuAdapterInfo::from_parts("Unknown".to_owned(), wgpu::DeviceType::Other, wgpu::Backend::Gl).device_type,
            "other"
        );
        let live = shared().adapter_info();
        assert!(!live.name.is_empty());
        assert_eq!(live.backend, backend_name(shared().backend()));
    }

    #[test]
    fn a_second_direct_context_reuses_persistent_cache() {
        use std::{
            fs,
            path::PathBuf,
            sync::atomic::{AtomicU64, Ordering},
        };

        use skia_safe::{Color4f, Paint, TileMode, gradient, image_filters};

        use crate::shader_cache::{DiskShaderCache, MAX_ENTRY_BYTES, MAX_TOTAL_BYTES, SharedDiskCache};

        struct TempDir(PathBuf);

        impl TempDir {
            fn new() -> Self {
                static COUNTER: AtomicU64 = AtomicU64::new(0);
                let n = COUNTER.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!("supermotion-gpu-cache-{}-{n}", std::process::id()));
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

        fn draw_shaded_scene(context: &mut DirectContext) {
            let info = ImageInfo::new((64, 64), ColorType::RGBA8888, AlphaType::Premul, None);
            let mut surface =
                gpu::surfaces::render_target(context, gpu::Budgeted::Yes, &info, None, None, None, None, None)
                    .expect("a Ganesh render target");
            let colors = [Color4f::new(1.0, 0.2, 0.1, 1.0), Color4f::new(0.1, 0.4, 1.0, 1.0)];
            let grad_colors = gradient::Colors::new(&colors, None, TileMode::Clamp, None);
            let grad = gradient::Gradient::new(grad_colors, gradient::Interpolation::default());
            let shader = gradient::shaders::linear_gradient(((0.0, 0.0), (64.0, 64.0)), &grad, None).expect("gradient");
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            paint.set_shader(shader);
            paint.set_image_filter(image_filters::blur((3.0, 3.0), TileMode::Decal, None, None));
            let canvas = surface.canvas();
            canvas.clear(Color4f::new(0.0, 0.0, 0.0, 0.0));
            canvas.draw_round_rect(Rect::from_xywh(8.0, 8.0, 48.0, 48.0), 8.0, 8.0, &paint);
            context.flush_submit_and_sync_cpu().expect("flush");
        }

        let shared = shared();
        let Some(native) = shared.native.as_ref() else {
            return;
        };
        let Some(namespace) = native.cache_namespace() else {
            return;
        };

        let temp = TempDir::new();
        let cache = DiskShaderCache::with_limits(&temp.0, &namespace, MAX_TOTAL_BYTES, MAX_ENTRY_BYTES).unwrap();

        let handle1 = PersistentCacheHandle::new(SharedDiskCache(Arc::clone(&cache)));
        let mut ctx1 = match shared.direct_context_with_cache(Some(&handle1)) {
            Ok(context) => context,
            Err(_) => return,
        };
        {
            let _queue = ctx1.lock_queue();
            draw_shaded_scene(&mut ctx1);
        }
        drop(ctx1);
        drop(handle1);
        let after_first = cache.stats();
        assert!(after_first.stores > 0, "expected stores > 0 after first context, got {after_first:?}");

        let handle2 = PersistentCacheHandle::new(SharedDiskCache(Arc::clone(&cache)));
        let mut ctx2 = shared.direct_context_with_cache(Some(&handle2)).expect("second Ganesh context");
        {
            let _queue = ctx2.lock_queue();
            draw_shaded_scene(&mut ctx2);
        }
        drop(ctx2);
        drop(handle2);
        let after_second = cache.stats();
        assert!(after_second.loads > after_first.loads, "expected loads to increase, got {after_second:?}");
        assert!(after_second.hits > 0, "expected cache hit on second context, got {after_second:?}");
    }

    #[test]
    fn wgpu_pipeline_cache_matches_device_feature() {
        let shared = shared();
        let expected = shared.device().features().contains(wgpu::Features::PIPELINE_CACHE)
            && shared.native.as_ref().and_then(Native::cache_namespace).is_some();
        if !expected {
            assert!(shared.wgpu_pipeline_cache().is_none());
        } else {
            assert!(shared.wgpu_pipeline_cache().is_some());
        }
    }

    #[test]
    fn ray_query_enables_by_default_on_supported_vulkan_and_honors_opt_out() {
        use std::ffi::OsStr;
        let has_rq = wgpu::Features::EXPERIMENTAL_RAY_QUERY;
        assert!(should_enable_ray_query(wgpu::Backend::Vulkan, has_rq, None));
        assert!(!should_enable_ray_query(wgpu::Backend::Vulkan, has_rq, Some(OsStr::new("0"))));
        assert!(!should_enable_ray_query(wgpu::Backend::Vulkan, wgpu::Features::empty(), None));
        assert!(!should_enable_ray_query(wgpu::Backend::Metal, has_rq, None));
        assert!(should_enable_ray_query(wgpu::Backend::Metal, has_rq, Some(OsStr::new("1"))));

        let mut calls = Vec::new();
        let recovered = open_with_ray_query_fallback(|allow_rq| {
            calls.push(allow_rq);
            if allow_rq { (Err("driver rejected ray query".to_owned()), true) } else { (Ok("fallback-device"), false) }
        });
        assert_eq!(recovered.as_deref(), Ok("fallback-device"));
        assert_eq!(calls, vec![true, false]);

        let mut no_retry_calls = Vec::new();
        let failed: Result<&str, String> = open_with_ray_query_fallback(|allow_rq| {
            no_retry_calls.push(allow_rq);
            (Err("no adapter".to_owned()), false)
        });
        assert!(failed.is_err());
        assert_eq!(no_retry_calls, vec![true]);
    }

    #[test]
    fn tracked_vram_decrements_on_deallocation_and_guard_drop_without_underflow() {
        let shared = shared();
        let bump = 16 * 1024 * 1024 * 1024u64;
        let lease = shared.track_vram(bump);
        assert!(shared.current_vram_bytes() >= bump);
        drop(lease);
        assert!(shared.tracked_vram_bytes.load(Ordering::Relaxed) < bump);

        let before = shared.tracked_vram_bytes.load(Ordering::Relaxed);
        shared.record_vram_allocation(4096);
        assert_eq!(shared.tracked_vram_bytes.load(Ordering::Relaxed), before + 4096);
        shared.record_vram_deallocation(4096);
        assert_eq!(shared.tracked_vram_bytes.load(Ordering::Relaxed), before);
        shared.record_vram_deallocation(u64::MAX);
        assert_eq!(shared.tracked_vram_bytes.load(Ordering::Relaxed), 0);
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    #[test]
    fn skia_vk_version_clamps_instance_api_version_to_vulkan_1_1() {
        let v10 = skia_vk_version(ash::vk::API_VERSION_1_0);
        assert_eq!((v10.major(), v10.minor(), v10.patch()), (1, 0, 0));
        let v11 = skia_vk_version(ash::vk::API_VERSION_1_1);
        assert_eq!((v11.major(), v11.minor(), v11.patch()), (1, 1, 0));
        let v13 = skia_vk_version(ash::vk::API_VERSION_1_3);
        assert_eq!((v13.major(), v13.minor(), v13.patch()), (1, 1, 0));
        let custom = skia_vk_version(ash::vk::make_api_version(0, 1, 2, 175));
        assert_eq!((custom.major(), custom.minor(), custom.patch()), (1, 1, 0));
        let fallback = skia_vk_version(0);
        assert_eq!((fallback.major(), fallback.minor(), fallback.patch()), (1, 1, 0));
    }
}
