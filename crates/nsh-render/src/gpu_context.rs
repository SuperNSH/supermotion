use std::{
    cell::Cell,
    ops::{Deref, DerefMut},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

use skia_safe::{
    Canvas, IRect, Rect, RoundOut,
    gpu::{DirectContext, ganesh::context_options::PersistentCacheHandle},
    surfaces::raster_n32_premul,
};

use crate::gpu::{NO_ADAPTER, device_limits, open_device};

pub const NO_GANESH: &str = "the GPU renderer needs a Metal or Vulkan device";

pub struct SharedGpuContext {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    backend: wgpu::Backend,
    native: Option<Native>,
    persistent_cache: Option<PersistentCacheHandle>,
    queue_lock: Mutex<()>,
}

thread_local! {
    static HOLDS_QUEUE: Cell<bool> = const { Cell::new(false) };
}

pub struct QueueGuard<'a> {
    lock: Option<MutexGuard<'a, ()>>,
}

impl Drop for QueueGuard<'_> {
    fn drop(&mut self) {
        if self.lock.is_some() {
            HOLDS_QUEUE.set(false);
        }
    }
}

pub struct GaneshContext<'a> {
    shared: &'a SharedGpuContext,
    context: DirectContext,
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
        // why: Skia submits to the VkQueue and waits on it when a context closes, and NVIDIA loses the device if another thread submits meanwhile.
        let _queue = self.shared.lock_queue();
        self.context.release_resources_and_abandon();
    }
}

impl SharedGpuContext {
    pub fn get() -> Result<&'static SharedGpuContext, String> {
        static SHARED: OnceLock<Result<SharedGpuContext, String>> = OnceLock::new();
        SHARED.get_or_init(Self::open).as_ref().map_err(Clone::clone)
    }

    fn open() -> Result<Self, String> {
        let (adapter, device, queue) = open_device(NO_ADAPTER, |adapter| wgpu::DeviceDescriptor {
            label: Some("nsh-render shared"),
            // why: GPU views share this device, and NSH's renderers expect every stable feature; experimental ones need an opt-in.
            required_features: adapter.features() - wgpu::Features::all_experimental_mask(),
            required_limits: device_limits(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        })?;
        // why: wgpu panics on an error no scope catches; each user of the device reads its own errors from its scope.
        device.on_uncaptured_error(Arc::new(|error: wgpu::Error| log::warn!("wgpu uncaptured error: {error}")));
        let backend = adapter.get_info().backend;
        let native = Native::of(&device, &queue);
        let persistent_cache = native
            .as_ref()
            .and_then(Native::cache_namespace)
            .and_then(|namespace| crate::shader_cache::open_persistent_cache(&namespace));
        Ok(Self { adapter, device, queue, backend, native, persistent_cache, queue_lock: Mutex::new(()) })
    }

    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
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

    pub fn ganesh_available(&self) -> Result<(), String> {
        static PROBE: OnceLock<Result<(), String>> = OnceLock::new();
        PROBE.get_or_init(|| self.direct_context().map(drop)).clone()
    }

    pub fn direct_context(&self) -> Result<GaneshContext<'_>, String> {
        let native = self.native.as_ref().ok_or_else(|| format!("{NO_GANESH}, not {:?}", self.backend))?;
        Ok(GaneshContext { shared: self, context: native.direct_context(self.persistent_cache.as_ref())? })
    }

    // why: vkQueueSubmit needs external synchronization, and Skia and wgpu submit to the same VkQueue.
    pub fn lock_queue(&self) -> QueueGuard<'_> {
        if self.backend != wgpu::Backend::Vulkan || HOLDS_QUEUE.get() {
            return QueueGuard { lock: None };
        }
        let lock = self.queue_lock.lock().unwrap_or_else(PoisonError::into_inner);
        HOLDS_QUEUE.set(true);
        QueueGuard { lock: Some(lock) }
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
    fn of(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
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
pub(crate) struct Native {
    entry: ash::Entry,
    instance: ash::Instance,
    physical: ash::vk::PhysicalDevice,
    device: ash::Device,
    queue: ash::vk::Queue,
    family: u32,
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Native {
    fn of(device: &wgpu::Device, _queue: &wgpu::Queue) -> Option<Self> {
        // SAFETY: the handles are only read and cloned; wgpu keeps owning them for the process's life.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
        let shared = hal.shared_instance();
        Some(Self {
            entry: shared.entry().clone(),
            instance: shared.raw_instance().clone(),
            physical: hal.raw_physical_device(),
            device: hal.raw_device().clone(),
            queue: hal.raw_queue(),
            family: hal.queue_family_index(),
        })
    }

    fn cache_namespace(&self) -> Option<crate::shader_cache::CacheNamespace> {
        Some(crate::shader_cache::CacheNamespace::vulkan(&self.instance, self.physical))
    }

    fn direct_context(&self, persistent_cache: Option<&PersistentCacheHandle>) -> Result<DirectContext, String> {
        use ash::vk::Handle;
        use skia_safe::gpu::{direct_contexts, vk};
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
                (self.queue.as_raw() as usize as _, self.family as usize),
                &get_proc,
                // why: passing None lets Skia query vkEnumerateInstanceVersion above wgpu's instance version and reject the device.
                Some(vk::Version::new(1, 1, 0)),
            )
            .build()
        };
        let options = context_options(persistent_cache);
        direct_contexts::make_vulkan(&backend, Some(&options))
            .ok_or_else(|| "Skia refused the Vulkan device".to_owned())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) struct Native;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
impl Native {
    fn of(_device: &wgpu::Device, _queue: &wgpu::Queue) -> Option<Self> {
        None
    }

    fn cache_namespace(&self) -> Option<crate::shader_cache::CacheNamespace> {
        None
    }

    fn direct_context(&self, _persistent_cache: Option<&PersistentCacheHandle>) -> Result<DirectContext, String> {
        Err(NO_GANESH.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use skia_safe::{AlphaType, Color, ColorType, ImageInfo, gpu};

    use super::*;

    fn shared() -> &'static SharedGpuContext {
        SharedGpuContext::get().expect("this machine has a GPU adapter")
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
        let _queue = shared.lock_queue();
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
        assert_eq!(shared.device().features(), adapter.features() - wgpu::Features::all_experimental_mask());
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
        let raw1 = match native.direct_context(Some(&handle1)) {
            Ok(context) => context,
            Err(_) => return,
        };
        let mut ctx1 = GaneshContext { shared, context: raw1 };
        {
            let _queue = shared.lock_queue();
            draw_shaded_scene(&mut ctx1);
        }
        drop(ctx1);
        drop(handle1);
        let after_first = cache.stats();
        assert!(after_first.stores > 0, "expected stores > 0 after first context, got {after_first:?}");

        let handle2 = PersistentCacheHandle::new(SharedDiskCache(Arc::clone(&cache)));
        let raw2 = native.direct_context(Some(&handle2)).expect("second Ganesh context");
        let mut ctx2 = GaneshContext { shared, context: raw2 };
        {
            let _queue = shared.lock_queue();
            draw_shaded_scene(&mut ctx2);
        }
        drop(ctx2);
        drop(handle2);
        let after_second = cache.stats();
        assert!(after_second.loads > after_first.loads, "expected loads to increase, got {after_second:?}");
        assert!(after_second.hits > 0, "expected cache hit on second context, got {after_second:?}");
    }
}
