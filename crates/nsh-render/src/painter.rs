use std::{
    any::Any,
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    f32::consts::FRAC_PI_2,
    path::Path,
    path::PathBuf,
    sync::{Arc, Mutex, Once, PoisonError, Weak},
};

use nsh_core::shader::ShaderInput;
use nsh_scene::{
    DisplayItem, DisplayList,
    display::{
        self as scene, BorderStroke, ImageFit, ImageItem, LayerBlend, LayerFilter, Paint as Fill, ParagraphLayout,
        Pixels, Rect as SceneRect, TextFill, TextItem,
    },
};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use skia_safe::{
    AlphaType, BlendMode, Blender, Canvas, ClipOp, Color, Color4f, ColorType, Data, FilterMode, IRect, Image,
    ImageInfo, M44, MaskFilter, Matrix as SkMatrix, MipmapMode, Paint as SkPaint, PaintJoin, PaintStyle, PathBuilder,
    PathDirection, PathFillType, Picture as SkPicture, PictureRecorder, Point as SkPoint, RRect, Rect as SkRect,
    RoundOut, RuntimeEffect, SamplingOptions, Surface, TileMode, Vector,
    canvas::SaveLayerRec,
    color_filters,
    gradient::{Colors as GradientColors, Gradient, Interpolation, interpolation::InPremul, shaders},
    image_filters, images,
    runtime_effect::ChildPtr,
    surfaces::{self, raster_n32_premul},
    textlayout::{Paragraph, RectHeightStyle, RectWidthStyle},
};

#[cfg(target_os = "linux")]
use crate::gpu_context::VulkanExternalBuffer;
use crate::{
    RenderError, bounds,
    canvas::{self, SvgImage},
    decode::decode_srgb,
    emoji::name_font_in_svg,
    fonts::{FontRegistry, FontSet},
    gpu::{Gpu, MAX_SIDE, NO_ADAPTER, Picture, RenderedFrame, picture_size},
    gpu_blend::{BATCH, Batch, Resolve},
    gpu_context::{SharedGpuContext, paint_text},
    gpu_filter::{self, FilterTile},
    gpu_lane::GpuLane,
    gpu_yuv::{self, YuvRead},
    hash::Fnv,
    images::{Asset, ImageStore, Key},
    layer_cache::{self, Cached, LayerCache, Placement, SharedCached, SharedLayerCache, SharedPixels},
    text::{ParagraphSpec, TextStroke, align_fraction, paragraph_from_spec},
};

const PARAGRAPH_CACHE_LIMIT: usize = 1024;
const SKIA_RESIDENT_LIMIT: usize = 32;
// why: SkPicture culls glyphs, strokes and shadows outside the recording bounds.
const TEXT_PICTURE_CULL: f32 = 1e6;
const SVG_DOM_CACHE_LIMIT: usize = 64;
const FONT_CACHE_BYTES: usize = 64 << 20;
const RESOURCE_CACHE_BYTES: usize = 256 << 20;
const MIN_PREFIX_LEN: usize = 4;
const MIN_SINGLE_FRAME_GPU_FILTER_PIXELS: u64 = 32_768;
const FROM_PICTURES: usize = 4;
const SOFT_DEVICE_SIGMA: f32 = 4.0;
const MAX_MASK_PIXELS: f32 = 8192.0 * 8192.0;
const UPRIGHT: f32 = 1e-3;
const OUTGOING_SCENE: &str = "fn sm_outgoing(";
const LEAVING_TRANSITION: &str = "leaving: f32";
static CACHE_LIMITS: Once = Once::new();

#[derive(Clone, Copy, PartialEq, Eq)]
struct PrefixKey {
    width: i32,
    height: i32,
    alpha_premul: bool,
    background: scene::Rgba,
    pixel_ratio_bits: u32,
    font_version: u32,
    prefix_len: usize,
}

struct PrefixSnapshot {
    key: PrefixKey,
    items: Arc<Vec<DisplayItem>>,
    image: Image,
    skipped: usize,
    open_saves: usize,
    state_indices: Vec<usize>,
}

pub(crate) struct SharedPrefixSnapshot {
    key: PrefixKey,
    items: Arc<Vec<DisplayItem>>,
    pixels: SharedPixels,
    skipped: usize,
    open_saves: usize,
    state_indices: Vec<usize>,
}

#[derive(Default)]
struct SharedPrefixCacheInner {
    snapshot: Option<Arc<SharedPrefixSnapshot>>,
    retired: Vec<Arc<wgpu::Texture>>,
}

#[derive(Clone, Default)]
pub(crate) struct SharedPrefixCache {
    inner: Arc<Mutex<SharedPrefixCacheInner>>,
}

impl SharedPrefixCache {
    fn get(
        &self,
        width: i32,
        height: i32,
        alpha_premul: bool,
        background: scene::Rgba,
        pixel_ratio_bits: u32,
        font_version: u32,
        items: &[DisplayItem],
    ) -> Option<Arc<SharedPrefixSnapshot>> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = inner.snapshot.as_ref()?;
        let key = &snapshot.key;
        let matches = key.width == width
            && key.height == height
            && key.alpha_premul == alpha_premul
            && key.background == background
            && key.pixel_ratio_bits == pixel_ratio_bits
            && key.font_version == font_version
            && items.len() >= key.prefix_len
            && items[..key.prefix_len].iter().zip(snapshot.items.iter()).all(|(a, b)| display_item_eq(a, b));
        matches.then(|| Arc::clone(snapshot))
    }

    fn set(&self, snapshot: Arc<SharedPrefixSnapshot>) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = inner.snapshot.replace(snapshot)
            && let SharedPixels::Gpu { texture, .. } = &previous.pixels
        {
            inner.retired.push(Arc::clone(texture));
        }
    }

    fn invalidate(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = inner.snapshot.take()
            && let SharedPixels::Gpu { texture, .. } = &previous.pixels
        {
            inner.retired.push(Arc::clone(texture));
        }
    }

    fn take_retired(&self) -> Vec<Arc<wgpu::Texture>> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut inner.retired)
    }
}

struct SharedCaches {
    layers: SharedLayerCache,
    prefix: SharedPrefixCache,
}

#[derive(Clone, Copy, PartialEq)]
struct Place {
    x: f32,
    y: f32,
    zoom: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlaceKey {
    x: u32,
    y: u32,
    zoom_x: u32,
    zoom_y: u32,
}

impl Place {
    fn key(self) -> Option<PlaceKey> {
        if self.x.is_nan() || self.y.is_nan() || self.zoom.0.is_nan() || self.zoom.1.is_nan() {
            return None;
        }
        Some(PlaceKey {
            x: float_bits(self.x),
            y: float_bits(self.y),
            zoom_x: float_bits(self.zoom.0),
            zoom_y: float_bits(self.zoom.1),
        })
    }
}

fn float_bits(value: f32) -> u32 {
    if value == 0.0 { 0.0f32.to_bits() } else { value.to_bits() }
}

struct Fitted<'a> {
    item: Cow<'a, scene::ShaderItem>,
    matrix: SkMatrix,
    place: Place,
    area: SkRect,
}

struct FromPicture {
    list: Arc<DisplayList>,
    size: (u32, u32),
    place: PlaceKey,
    clear: scene::Rgba,
    frame: Arc<RenderedFrame>,
}

struct PrevDisplayList {
    width: i32,
    height: i32,
    alpha_premul: bool,
    background: scene::Rgba,
    pixel_ratio_bits: u32,
    font_version: u32,
    items: Arc<Vec<DisplayItem>>,
}

#[derive(Clone)]
struct AtlasTilePlacement {
    src: SkRect,
    dst_origin: (f32, f32),
    skipped: usize,
    end: usize,
}

struct AtlasBatch {
    image: Image,
    tiles: HashMap<(usize, usize), AtlasTilePlacement>,
}

pub struct SkiaImageContext<'a> {
    lane: &'a mut GpuLane,
}

impl SkiaImageContext<'_> {
    pub fn surface(&mut self, width: i32, height: i32) -> Option<Surface> {
        self.lane.surface((width, height))
    }

    pub fn upload_pixels(&mut self, pixels: &Arc<Pixels>) -> Option<Image> {
        self.lane.texture(pixels, false, || pixel_image(pixels))
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn flush_surface_submit(&mut self, surface: &mut Surface) {
        self.lane.flush_surface_submit(surface);
    }
}

pub trait SkiaImageSource: Send + Sync {
    fn image(&self, pixels: &Arc<Pixels>, ctx: &mut SkiaImageContext<'_>) -> Option<Result<Image, String>>;
}

pub trait TextureSource: Send + Sync {
    fn texture(&self, pixels: &Arc<Pixels>, shared: &SharedGpuContext) -> Option<Result<wgpu::Texture, String>>;
}

type SvgDomEntry = (Weak<[u8]>, skia_safe::svg::Dom);

struct LruCache<K, V> {
    entries: HashMap<K, (u64, V)>,
    order: VecDeque<(u64, K)>,
    clock: u64,
    limit: usize,
}

impl<K: Copy + Eq + std::hash::Hash, V> LruCache<K, V> {
    fn new(limit: usize) -> Self {
        Self { entries: HashMap::default(), order: VecDeque::new(), clock: 0, limit: limit.max(1) }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.clock = 0;
    }

    fn touch(&mut self, key: &K) -> bool {
        let Some((stamp, _)) = self.entries.get_mut(key) else {
            return false;
        };
        self.clock = self.clock.wrapping_add(1);
        *stamp = self.clock;
        self.order.push_back((self.clock, *key));
        self.maybe_compact();
        true
    }

    fn peek(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|(_, value)| value)
    }

    fn get(&mut self, key: &K) -> Option<&V> {
        if self.touch(key) { self.peek(key) } else { None }
    }

    fn insert(&mut self, key: K, value: V) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (stamp, value);
            self.order.push_back((stamp, key));
            self.maybe_compact();
            return;
        }
        while self.entries.len() >= self.limit {
            if !self.evict_one() {
                break;
            }
        }
        self.entries.insert(key, (stamp, value));
        self.order.push_back((stamp, key));
        self.maybe_compact();
    }

    fn remove(&mut self, key: &K) -> Option<V> {
        self.entries.remove(key).map(|(_, value)| value)
    }

    fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        self.entries.retain(|key, (_, value)| keep(key, value));
        let entries = &self.entries;
        self.order.retain(|(stamp, key)| entries.get(key).is_some_and(|(current, _)| *current == *stamp));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn evict_one(&mut self) -> bool {
        while let Some((stamp, old_key)) = self.order.pop_front() {
            if self.entries.get(&old_key).is_some_and(|(current, _)| *current == stamp) {
                self.entries.remove(&old_key);
                return true;
            }
        }
        if let Some(arbitrary) = self.entries.keys().next().copied() {
            self.entries.remove(&arbitrary);
            return true;
        }
        false
    }

    fn maybe_compact(&mut self) {
        if self.order.len() > self.limit.saturating_mul(2) {
            let entries = &self.entries;
            self.order.retain(|(stamp, key)| entries.get(key).is_some_and(|(current, _)| *current == *stamp));
        }
    }
}

#[derive(Clone)]
struct TextPictureEntry {
    color_hash: u64,
    ink: SkRect,
    height: f32,
    max_intrinsic_width: f32,
    picture: SkPicture,
}

struct SharedTextPictureCache {
    entries: LruCache<u64, TextPictureEntry>,
    hits: usize,
    misses: usize,
}

impl Default for SharedTextPictureCache {
    fn default() -> Self {
        Self { entries: LruCache::new(PARAGRAPH_CACHE_LIMIT), hits: 0, misses: 0 }
    }
}

impl SharedTextPictureCache {
    fn clear(&mut self) {
        self.entries.clear();
    }
}

pub struct Painter {
    plus_darker: Blender,
    fonts: FontSet,
    registry: Arc<FontRegistry>,
    surface: Option<Surface>,
    surface_size: (i32, i32),
    paragraphs: LruCache<u64, Paragraph>,
    text_pictures: SharedTextPictureCache,
    svg_doms: HashMap<(usize, u32), SvgDomEntry>,
    failed_images: HashMap<Arc<str>, String>,
    store: ImageStore,
    bounded_layers: bool,
    pixel_ratio: f32,
    asset_root: Option<PathBuf>,
    asset_files: Arc<BTreeMap<String, PathBuf>>,
    skipped: usize,
    gpu: Option<Arc<Gpu>>,
    backdrops: Vec<RenderedFrame>,
    page: Option<(Surface, (i32, i32))>,
    prefix_cache: Option<PrefixSnapshot>,
    prev_list: Option<PrevDisplayList>,
    prefix_hits: usize,
    prefix_snapshots: usize,
    shader_readbacks: usize,
    skia_resident: LruCache<usize, (Weak<Pixels>, Image)>,
    lane: Option<GpuLane>,
    texture_source: Option<Arc<dyn TextureSource>>,
    skia_image_source: Option<Arc<dyn SkiaImageSource>>,
    resident: HashMap<usize, wgpu::Texture>,
    from_pictures: VecDeque<FromPicture>,
    layers: LayerCache,
    shared_layers: Option<SharedLayerCache>,
    shared_prefix: Option<SharedPrefixCache>,
    layer_caching: bool,
    in_cached_layer: bool,
    blend_cacheable: Option<HashSet<u64>>,
    atlas_batch: Option<AtlasBatch>,
    current_subframe: Option<(usize, usize)>,
    has_outgoing_transitions: bool,
    font_version: u32,
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

impl Painter {
    pub fn new() -> Self {
        raise_cache_limits();
        Self {
            plus_darker: plus_darker_blender(),
            fonts: FontSet::new(false),
            registry: Arc::new(FontRegistry::new(false)),
            surface: None,
            surface_size: (0, 0),
            paragraphs: LruCache::new(PARAGRAPH_CACHE_LIMIT),
            text_pictures: SharedTextPictureCache::default(),
            svg_doms: HashMap::default(),
            failed_images: HashMap::default(),
            store: ImageStore::default(),
            bounded_layers: true,
            pixel_ratio: 1.0,
            asset_root: None,
            asset_files: Arc::default(),
            skipped: 0,
            gpu: None,
            backdrops: Vec::new(),
            page: None,
            prefix_cache: None,
            prev_list: None,
            prefix_hits: 0,
            prefix_snapshots: 0,
            shader_readbacks: 0,
            skia_resident: LruCache::new(SKIA_RESIDENT_LIMIT),
            lane: None,
            texture_source: None,
            skia_image_source: None,
            resident: HashMap::default(),
            from_pictures: VecDeque::new(),
            layers: LayerCache::default(),
            shared_layers: None,
            shared_prefix: None,
            layer_caching: true,
            in_cached_layer: false,
            blend_cacheable: None,
            atlas_batch: None,
            current_subframe: None,
            has_outgoing_transitions: false,
            font_version: 0,
        }
    }

    pub fn with_gpu() -> Result<Self, RenderError> {
        Ok(Self { lane: Some(GpuLane::open()?), ..Self::new() })
    }

    pub fn is_gpu(&self) -> bool {
        self.lane.is_some()
    }

    pub fn gpu_context(&self) -> Option<&'static SharedGpuContext> {
        self.lane.as_ref().map(|lane| lane.shared())
    }

    pub fn set_texture_source(&mut self, source: Arc<dyn TextureSource>) {
        self.texture_source = Some(source);
    }

    pub fn set_skia_image_source(&mut self, source: Arc<dyn SkiaImageSource>) {
        self.skia_image_source = Some(source);
    }

    pub fn new_shared_caches() -> Arc<dyn Any + Send + Sync> {
        Arc::new(SharedCaches { layers: SharedLayerCache::default(), prefix: SharedPrefixCache::default() })
    }

    pub fn attach_shared_caches(&mut self, caches: &Arc<dyn Any + Send + Sync>) {
        if let Some(shared) = caches.downcast_ref::<SharedCaches>() {
            self.shared_layers = Some(shared.layers.clone());
            self.shared_prefix = Some(shared.prefix.clone());
        }
    }

    pub fn invalidate_shared_caches(&mut self) {
        self.invalidate_prefix_cache();
        if let Some(shared) = &self.shared_prefix {
            shared.invalidate();
        }
        if let Some(shared) = &self.shared_layers {
            shared.clear();
        }
    }

    fn invalidate_prefix_cache(&mut self) {
        self.prefix_cache = None;
        self.prev_list = None;
        self.from_pictures.clear();
        self.layers.clear();
        self.skia_resident.clear();
    }

    pub fn set_font_registry(&mut self, registry: Arc<FontRegistry>) {
        self.fonts = FontSet::new(registry.system_fonts());
        self.registry = registry;
        self.paragraphs.clear();
        self.text_pictures.clear();
        self.svg_doms.clear();
        self.invalidate_prefix_cache();
    }

    pub fn set_asset_root(&mut self, root: Option<PathBuf>) {
        if self.asset_root != root {
            self.failed_images.clear();
            self.invalidate_prefix_cache();
        }
        self.asset_root = root;
    }

    pub fn set_asset_files(&mut self, files: Arc<BTreeMap<String, PathBuf>>) {
        self.failed_images.clear();
        self.asset_files = files;
        self.invalidate_prefix_cache();
    }

    pub fn set_gpu(&mut self, gpu: Arc<Gpu>) {
        self.gpu = Some(gpu);
        self.invalidate_prefix_cache();
    }

    pub fn set_image_store(&mut self, store: ImageStore) {
        self.store = store;
        self.invalidate_prefix_cache();
    }

    #[cfg(test)]
    pub(crate) fn set_bounded_layers(&mut self, enabled: bool) {
        self.bounded_layers = enabled;
        self.invalidate_prefix_cache();
    }

    #[cfg(test)]
    pub(crate) fn set_layer_caching(&mut self, enabled: bool) {
        self.layer_caching = enabled;
        self.invalidate_prefix_cache();
    }

    fn bounded(&self, canvas: &Canvas, filters: &[LayerFilter], content: &[DisplayItem]) -> Option<SkRect> {
        if self.bounded_layers { bounds::layer(canvas, filters, content) } else { None }
    }

    pub fn skipped(&self) -> usize {
        self.skipped
    }

    pub fn preload(&mut self, list: &DisplayList) -> Vec<RenderError> {
        let mut errors = Vec::new();
        list.visit(&mut |item| {
            if let DisplayItem::Image(image) = item
                && image.pixels.is_none()
                && let Err(error) = self.image_asset(&image.key, image.data.as_deref())
            {
                errors.push(error);
            }
            if let DisplayItem::Canvas(canvas_item) = item {
                for image in canvas_item.drawing.images() {
                    if let Err(error) = self.image_asset(&image.uri, None) {
                        errors.push(error);
                    }
                }
            }
        });
        errors
    }

    pub fn paint(&mut self, list: &DisplayList, out: &mut [u8]) -> Result<(), RenderError> {
        self.paint_as(list, out, AlphaType::Unpremul)
    }

    pub fn paint_premultiplied(&mut self, list: &DisplayList, out: &mut [u8]) -> Result<(), RenderError> {
        self.paint_as(list, out, AlphaType::Premul)
    }

    pub fn begin_blend(&mut self, parts: &[(DisplayList, u32)]) {
        self.blend_cacheable = (parts.len() > 1).then(|| repeated_filter_layers(parts));
    }

    pub fn end_blend(&mut self) {
        self.blend_cacheable = None;
    }

    pub fn paint_blended(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        out: &mut [u8],
    ) -> Result<(), RenderError> {
        let Some(size) = self.blend_size(parts)? else {
            return Ok(());
        };
        frame_bytes(&parts[0].0, out)?;
        self.blend_parts(parts, total, size, Resolve::Pixels, |lane, submission| {
            lane.read_blend(submission, out).map_err(RenderError::gpu_renderer)
        })
    }

    pub fn paint_blended_yuv(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        planar: bool,
        out: &mut [u8],
    ) -> Result<bool, RenderError> {
        let Some((width, height)) = self.blend_size(parts)?.filter(|(width, height)| gpu_yuv::fits(*width, *height))
        else {
            return Ok(false);
        };
        if out.len() as u64 != u64::from(width) * u64::from(height) * 3 / 2 {
            return Err(RenderError::readback(width, height));
        }
        self.blend_parts(parts, total, (width, height), Resolve::Yuv { planar }, |lane, submission| {
            lane.read_blend_yuv(submission, out).map_err(RenderError::gpu_renderer)
        })?;
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    pub fn supports_biplanar_io_surface(&self) -> bool {
        self.lane.as_ref().is_some_and(GpuLane::biplanar_supported)
    }

    #[cfg(target_os = "macos")]
    pub fn paint_blended_into_io_surface(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        io_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<(), RenderError> {
        let submission = self.paint_blended_into_io_surface_async(parts, total, io_surface)?;
        let shared = self.gpu_context().ok_or_else(|| RenderError::gpu_renderer("missing GPU context"))?;
        shared.wait_submission(submission).map_err(RenderError::gpu_renderer)
    }

    #[cfg(target_os = "macos")]
    pub fn paint_blended_into_io_surface_async(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        io_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        let Some((width, height)) = self.blend_size(parts)? else {
            let shared = self.gpu_context().ok_or_else(|| RenderError::gpu_renderer("missing GPU context"))?;
            return Ok(shared.queue().submit([]));
        };
        if self.lane_mut().bgra_storage_supported()
            && let Some(bgra) =
                self.lane_mut().import_io_surface_plane(io_surface, 0, (width, height), wgpu::TextureFormat::Bgra8Unorm)
        {
            return self.blend_parts(parts, total, (width, height), Resolve::BgraSurface(bgra), |_, submission| {
                Ok(submission)
            });
        }
        let failed = RenderError::readback(width, height);
        self.blend_parts(parts, total, (width, height), Resolve::Target, |lane, _| {
            let image = lane.blend_target().and_then(|target| lane.texture_image(&target, true)).ok_or(failed)?;
            let size = (width as i32, height as i32);
            let mut target =
                lane.io_surface_target(io_surface, size, None).ok_or_else(|| RenderError::surface(width, height))?;
            let mut paint = SkPaint::default();
            paint.set_blend_mode(BlendMode::Src);
            target.surface.canvas().draw_image(&image, (0, 0), Some(&paint));
            let Some(submission) = lane.finish_on_gpu_async(target.fence_tex) else {
                return Err(RenderError::readback(width, height));
            };
            lane.return_io_surface_target(target.surface, target.key);
            Ok(submission)
        })
    }

    #[cfg(target_os = "macos")]
    pub fn paint_blended_into_420v_io_surface(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<bool, RenderError> {
        let Some(submission) = self.paint_blended_into_420v_io_surface_async(parts, total, y_surface, uv_surface)?
        else {
            return Ok(false);
        };
        let shared = self.gpu_context().ok_or_else(|| RenderError::gpu_renderer("missing GPU context"))?;
        shared.wait_submission(submission).map_err(RenderError::gpu_renderer)?;
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    pub fn paint_blended_into_420v_io_surface_async(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<Option<wgpu::SubmissionIndex>, RenderError> {
        if !self.supports_biplanar_io_surface() {
            return Ok(None);
        }
        let Some((width, height)) =
            self.blend_size(parts)?.filter(|(width, height)| gpu_yuv::fits_biplanar(*width, *height))
        else {
            return Ok(None);
        };
        let plane_y = self
            .lane_mut()
            .import_io_surface_plane(y_surface, 0, (width, height), wgpu::TextureFormat::R8Unorm)
            .ok_or_else(|| RenderError::gpu_renderer("failed to wrap the 420v Y IOSurface plane"))?;
        let plane_uv = self
            .lane_mut()
            .import_io_surface_plane(uv_surface, 1, (width / 2, height / 2), wgpu::TextureFormat::Rg8Unorm)
            .ok_or_else(|| RenderError::gpu_renderer("failed to wrap the 420v UV IOSurface plane"))?;
        let submission = self.blend_parts(
            parts,
            total,
            (width, height),
            Resolve::Biplanar { plane_y, plane_uv },
            |_, submission| Ok(submission),
        )?;
        Ok(Some(submission))
    }

    #[cfg(target_os = "linux")]
    pub fn paint_blended_into_external_nv12(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        dst: &VulkanExternalBuffer,
    ) -> Result<Option<wgpu::SubmissionIndex>, RenderError> {
        if self.lane.is_none() || !dst.pitch().is_multiple_of(gpu_yuv::BLOCK_WIDTH) {
            return Ok(None);
        }
        let Some((width, height)) = self.blend_size(parts)?.filter(|(w, h)| gpu_yuv::fits(*w, *h) && dst.pitch() >= *w)
        else {
            return Ok(None);
        };
        let submission = self.blend_parts(
            parts,
            total,
            (width, height),
            Resolve::ExternalNv12 { dst: dst.wgpu_buffer().clone(), pitch: dst.pitch() },
            |_, submission| Ok(submission),
        )?;
        Ok(Some(submission))
    }

    fn blend_size(&self, parts: &[(DisplayList, u32)]) -> Result<Option<(u32, u32)>, RenderError> {
        if self.lane.is_none() {
            return Err(RenderError::gpu_renderer("a CPU painter blends on the CPU"));
        }
        Ok(parts
            .first()
            .map(|(list, _)| (list.size().width.round().max(1.0) as u32, list.size().height.round().max(1.0) as u32)))
    }

    fn blend_parts<T>(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        size: (u32, u32),
        resolve: Resolve,
        finish: impl FnOnce(&mut GpuLane, wgpu::SubmissionIndex) -> Result<T, RenderError>,
    ) -> Result<T, RenderError> {
        let finished =
            self.blend_batches(parts, total, size, resolve).and_then(|submission| finish(self.lane_mut(), submission));
        self.end_lane_frame();
        if finished.is_err() {
            self.invalidate_prefix_cache();
        }
        finished
    }

    fn blend_batches(
        &mut self,
        parts: &[(DisplayList, u32)],
        total: u32,
        (width, height): (u32, u32),
        resolve: Resolve,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        let batch_limit = if u64::from(width) * u64::from(height) > 2_500_000 { 8 } else { BATCH };
        let repeated = (parts.len() > 1).then(|| repeated_filter_layers(parts));
        if self.layer_caching
            && let Some(repeated) = &repeated
        {
            self.atlas_batch = self.build_filter_atlas(parts, repeated)?;
        }
        let multi_queue = self.lane_mut().shared().is_multi_queue();
        let lane = self.lane_mut();
        let textures: Vec<_> =
            (0..parts.len().min(batch_limit)).map(|_| lane.shared_texture((width, height))).collect();
        let batches = parts.len().div_ceil(batch_limit);
        let mut resolve = Some(resolve);
        let mut resolved = None;
        self.blend_cacheable = repeated;
        let outcome = (|| -> Result<wgpu::SubmissionIndex, RenderError> {
            for (index, chunk) in parts.chunks(batch_limit).enumerate() {
                let frames = &textures[..chunk.len()];
                #[cfg(target_os = "macos")]
                let _metal = if chunk.iter().any(|(list, _)| has_dense_canvas(list)) {
                    self.lane.as_ref().and_then(GpuLane::lock_metal_canvas)
                } else {
                    None
                };
                let mut surfaces = Vec::with_capacity(chunk.len());
                let mut drawn = Ok(());
                for (local_i, ((list, _), texture)) in chunk.iter().zip(frames).enumerate() {
                    let subframe_idx = index * batch_limit + local_i;
                    if let Err(error) = self.prepare_frame_inputs(list) {
                        drawn = Err(error);
                        break;
                    }
                    let _queue = self.lane_mut().lock_ganesh_queue();
                    let lane = self.lane_mut();
                    if index > 0 && !multi_queue {
                        lane.recycle(texture);
                    }
                    let Some(target) = lane.texture_surface(texture) else {
                        drawn = Err(RenderError::surface(width, height));
                        break;
                    };
                    self.current_subframe = Some((subframe_idx, list.items().as_ptr() as usize));
                    let res = self.draw_list_prepared(list, true, Some(target));
                    self.current_subframe = None;
                    match res {
                        Ok(surface) => surfaces.push(surface),
                        Err(error) => {
                            drawn = Err(error);
                            break;
                        }
                    }
                }
                let lane = self.lane_mut();
                let drawn_count = surfaces.len();
                let handed_back = lane.hand_back_all(&mut surfaces, &frames[..drawn_count], index + 1 == batches);
                drop(surfaces);
                #[cfg(target_os = "macos")]
                drop(_metal);
                drawn?;
                if !handed_back {
                    return Err(RenderError::readback(width, height));
                }
                let weights: Vec<u32> = chunk.iter().map(|(_, weight)| *weight).collect();
                let batch = Batch {
                    frames,
                    weights: &weights,
                    total: total.max(1),
                    first: index == 0,
                    resolve: if index + 1 == batches { resolve.take() } else { None },
                };
                resolved = lane.blend(&batch).map_err(RenderError::gpu_renderer)?;
            }
            resolved.ok_or_else(|| RenderError::readback(width, height))
        })();
        self.current_subframe = None;
        self.blend_cacheable = None;
        self.atlas_batch = None;
        outcome
    }

    #[cfg(target_os = "macos")]
    pub fn paint_into_io_surface(
        &mut self,
        list: &DisplayList,
        io_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<(), RenderError> {
        let submission = self.paint_into_io_surface_async(list, io_surface)?;
        let shared = self.gpu_context().ok_or_else(|| RenderError::gpu_renderer("missing GPU context"))?;
        shared.wait_submission(submission).map_err(RenderError::gpu_renderer)
    }

    #[cfg(target_os = "macos")]
    pub fn paint_into_io_surface_async(
        &mut self,
        list: &DisplayList,
        io_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<wgpu::SubmissionIndex, RenderError> {
        let width = list.size().width.round().max(1.0) as i32;
        let height = list.size().height.round().max(1.0) as i32;
        if self.lane.is_none() {
            return Err(RenderError::gpu_renderer("a CPU painter cannot draw into an IOSurface"));
        }
        if let Err(error) = self.prepare_frame_inputs(list) {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        let finished = {
            let _metal =
                if has_dense_canvas(list) { self.lane.as_ref().and_then(GpuLane::lock_metal_canvas) } else { None };
            let _queue = self.lane_mut().lock_ganesh_queue();
            let target = self
                .lane_mut()
                .io_surface_target(io_surface, (width, height), None)
                .ok_or_else(|| RenderError::surface(width as u32, height as u32));
            match target {
                Ok(target) => {
                    let (surface, key, fence_tex) = (target.surface, target.key, target.fence_tex);
                    self.draw_list_prepared(list, true, Some(surface)).map(|surface| {
                        let lane = self.lane_mut();
                        let submission = lane.finish_on_gpu_async(fence_tex);
                        if submission.is_some() {
                            lane.return_io_surface_target(surface, key);
                        }
                        submission
                    })
                }
                Err(error) => Err(error),
            }
        };
        self.end_lane_frame();
        match finished {
            Ok(Some(submission)) => Ok(submission),
            Ok(None) => {
                self.invalidate_prefix_cache();
                Err(RenderError::readback(width as u32, height as u32))
            }
            Err(error) => {
                self.invalidate_prefix_cache();
                Err(error)
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub fn paint_into_420v_io_surface(
        &mut self,
        list: &DisplayList,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<bool, RenderError> {
        let Some(submission) = self.paint_into_420v_io_surface_async(list, y_surface, uv_surface)? else {
            return Ok(false);
        };
        let shared = self.gpu_context().ok_or_else(|| RenderError::gpu_renderer("missing GPU context"))?;
        shared.wait_submission(submission).map_err(RenderError::gpu_renderer)?;
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    pub fn paint_into_420v_io_surface_async(
        &mut self,
        list: &DisplayList,
        y_surface: &objc2_io_surface::IOSurfaceRef,
        uv_surface: &objc2_io_surface::IOSurfaceRef,
    ) -> Result<Option<wgpu::SubmissionIndex>, RenderError> {
        let width = list.size().width.round().max(1.0) as u32;
        let height = list.size().height.round().max(1.0) as u32;
        if !self.lane.as_ref().is_some_and(|lane| lane.biplanar_supported() && gpu_yuv::fits_biplanar(width, height)) {
            return Ok(None);
        }
        if let Err(error) = self.prepare_frame_inputs(list) {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        let drawn_texture = {
            let _metal =
                if has_dense_canvas(list) { self.lane.as_ref().and_then(GpuLane::lock_metal_canvas) } else { None };
            let _queue = self.lane_mut().lock_ganesh_queue();
            let texture = self.lane_mut().shared_texture((width, height));
            let Some(target) = self.lane_mut().texture_surface(&texture) else {
                drop(_queue);
                drop(_metal);
                self.end_lane_frame();
                self.invalidate_prefix_cache();
                return Err(RenderError::surface(width, height));
            };
            self.draw_list_prepared(list, true, Some(target)).and_then(|mut surface| {
                let lane = self.lane_mut();
                if !lane.hand_back_final(&mut surface, &texture) {
                    return Err(RenderError::readback(width, height));
                }
                drop(surface);
                Ok(texture)
            })
        };
        let written = drawn_texture.and_then(|texture| {
            self.lane_mut()
                .write_biplanar_io_surface_async(&texture, y_surface, uv_surface)
                .map_err(RenderError::gpu_renderer)
        });
        self.end_lane_frame();
        if written.is_err() {
            self.invalidate_prefix_cache();
        }
        written.map(Some)
    }

    pub fn paint_yuv(&mut self, list: &DisplayList, planar: bool, out: &mut [u8]) -> Result<bool, RenderError> {
        let width = list.size().width.round().max(1.0) as u32;
        let height = list.size().height.round().max(1.0) as u32;
        if self.lane.is_none() || !gpu_yuv::fits(width, height) {
            return Ok(false);
        }
        let failed = RenderError::readback(width, height);
        if out.len() as u64 != u64::from(width) * u64::from(height) * 3 / 2 {
            return Err(failed);
        }
        let texture = self.draw_for_yuv(list, (width, height))?;
        let converted = self.lane_mut().read_yuv(&texture, planar, out).map_err(RenderError::gpu_renderer);
        self.end_lane_frame();
        if converted.is_err() {
            self.invalidate_prefix_cache();
        }
        converted.map(|()| true)
    }

    pub fn paint_yuv_deferred(&mut self, list: &DisplayList, planar: bool) -> Result<Option<YuvRead>, RenderError> {
        let width = list.size().width.round().max(1.0) as u32;
        let height = list.size().height.round().max(1.0) as u32;
        let on_vulkan = self.lane.as_ref().is_some_and(|lane| lane.shared().backend() == wgpu::Backend::Vulkan);
        if !on_vulkan || !gpu_yuv::fits(width, height) {
            return Ok(None);
        }
        let texture = self.draw_for_yuv(list, (width, height))?;
        let submitted = self.lane_mut().submit_yuv(&texture, planar).map_err(RenderError::gpu_renderer);
        self.end_lane_frame();
        if submitted.is_err() {
            self.invalidate_prefix_cache();
        }
        submitted.map(Some)
    }

    fn draw_for_yuv(&mut self, list: &DisplayList, (width, height): (u32, u32)) -> Result<wgpu::Texture, RenderError> {
        if let Err(error) = self.prepare_frame_inputs(list) {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        #[cfg(target_os = "macos")]
        let _metal =
            if has_dense_canvas(list) { self.lane.as_ref().and_then(GpuLane::lock_metal_canvas) } else { None };
        let _queue = self.lane_mut().lock_ganesh_queue();
        let texture = self.lane_mut().shared_texture((width, height));
        let Some(target) = self.lane_mut().texture_surface(&texture) else {
            drop(_queue);
            #[cfg(target_os = "macos")]
            drop(_metal);
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(RenderError::surface(width, height));
        };
        let drawn = self.draw_list_prepared(list, true, Some(target)).and_then(|mut surface| {
            let lane = self.lane_mut();
            if !lane.hand_back_final(&mut surface, &texture) {
                return Err(RenderError::readback(width, height));
            }
            drop(surface);
            Ok(())
        });
        drop(_queue);
        #[cfg(target_os = "macos")]
        drop(_metal);
        if let Err(error) = drawn {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        Ok(texture)
    }

    #[cfg(target_os = "linux")]
    pub fn paint_into_external_nv12(
        &mut self,
        list: &DisplayList,
        dst: &VulkanExternalBuffer,
    ) -> Result<Option<wgpu::SubmissionIndex>, RenderError> {
        let width = list.size().width.round().max(1.0) as u32;
        let height = list.size().height.round().max(1.0) as u32;
        if self.lane.is_none()
            || !gpu_yuv::fits(width, height)
            || dst.pitch() < width
            || !dst.pitch().is_multiple_of(gpu_yuv::BLOCK_WIDTH)
        {
            return Ok(None);
        }
        if let Err(error) = self.prepare_frame_inputs(list) {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        let texture = {
            let _queue = self.lane_mut().lock_ganesh_queue();
            let texture = self.lane_mut().shared_texture((width, height));
            let Some(target) = self.lane_mut().texture_surface(&texture) else {
                drop(_queue);
                self.end_lane_frame();
                self.invalidate_prefix_cache();
                return Err(RenderError::surface(width, height));
            };
            let drawn = self.draw_list_prepared(list, true, Some(target)).and_then(|mut surface| {
                let lane = self.lane_mut();
                if !lane.hand_back_final(&mut surface, &texture) {
                    return Err(RenderError::readback(width, height));
                }
                drop(surface);
                Ok(())
            });
            drop(_queue);
            if let Err(error) = drawn {
                self.end_lane_frame();
                self.invalidate_prefix_cache();
                return Err(error);
            }
            texture
        };
        let submitted = self.lane_mut().write_external_nv12(&texture, dst).map_err(RenderError::gpu_renderer);
        self.end_lane_frame();
        if submitted.is_err() {
            self.invalidate_prefix_cache();
        }
        submitted.map(Some)
    }

    fn lane_mut(&mut self) -> &mut GpuLane {
        self.lane.as_mut().expect("a GPU painter's lane")
    }

    fn load_pixels(&mut self, list: &DisplayList) -> Result<(), RenderError> {
        self.resident.clear();
        let texture_source = self.texture_source.as_ref();
        let skia_source = self.skia_image_source.as_ref();
        let lane = &mut self.lane;
        let resident = &mut self.resident;
        let skia_resident = &mut self.skia_resident;
        let mut failure = None;
        list.visit(&mut |item| {
            let DisplayItem::Image(image) = item else {
                return;
            };
            let Some(pixels) = &image.pixels else {
                return;
            };
            let key = pixels_key(pixels);
            if failure.is_some() || resident.contains_key(&key) {
                return;
            }
            if skia_resident
                .get(&key)
                .is_some_and(|(held, _)| held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels)))
            {
                return;
            }
            skia_resident.remove(&key);
            if let (Some(lane), Some(source)) = (lane.as_mut(), skia_source) {
                #[cfg(target_os = "macos")]
                let _metal = if crate::lottie::has_gpu_scene(pixels) { lane.lock_metal_canvas() } else { None };
                let _queue = lane.lock_ganesh_queue();
                let mut ctx = SkiaImageContext { lane };
                match source.image(pixels, &mut ctx) {
                    Some(Ok(img)) => {
                        skia_resident.insert(key, (Arc::downgrade(pixels), img));
                        return;
                    }
                    Some(Err(message)) => {
                        failure = Some(RenderError::shader(message));
                        return;
                    }
                    None => {}
                }
            }
            match lane.as_mut().zip(texture_source).and_then(|(lane, source)| {
                let shared = lane.shared();
                source.texture(pixels, shared).map(|result| (lane, result))
            }) {
                Some((lane, Ok(texture))) => {
                    lane.mark_external_wgpu_texture();
                    if lane.can_wrap(&texture, pixels.premultiplied) {
                        resident.insert(key, texture);
                        return;
                    }
                }
                Some((_, Err(message))) => {
                    failure = Some(RenderError::gpu_renderer(message));
                    return;
                }
                None => {}
            }
            // why: drawing holds a Vulkan queue lock, and making these pixels can redraw a whole 3D scene on the CPU.
            if let Err(message) = pixels.rgba.load() {
                failure = Some(RenderError::image_decode(&image.key, message));
            }
        });
        failure.map_or(Ok(()), Err)
    }

    // why: every exit of a composition frame, failed or not, must let go of the textures it borrowed.
    fn end_lane_frame(&mut self) {
        self.skia_resident.retain(|_, (held, _)| held.strong_count() > 0);
        self.resident.clear();
        if let Some(lane) = &mut self.lane {
            if let Some(shared) = &self.shared_layers {
                lane.defer_drop_export(shared.take_retired());
            }
            if let Some(shared) = &self.shared_prefix {
                lane.defer_drop_export(shared.take_retired());
            }
            lane.flush_unflushed();
            lane.release_held();
            lane.end_frame();
        }
    }

    fn prepare_frame_inputs(&mut self, list: &DisplayList) -> Result<(), RenderError> {
        let version = list.fonts();
        let registered = self.registry.version();
        if version > registered {
            return Err(RenderError::fonts(version, registered));
        }
        if self.fonts.sync(&self.registry, version) {
            self.paragraphs.clear();
            self.text_pictures.clear();
            self.svg_doms.clear();
        }
        self.load_pixels(list)?;
        self.pixel_ratio = list.pixel_ratio();
        self.font_version = version;
        Ok(())
    }

    fn paint_as(&mut self, list: &DisplayList, out: &mut [u8], alpha: AlphaType) -> Result<(), RenderError> {
        let (width, height) = frame_bytes(list, out)?;
        let is_cpu = self.lane.is_none();
        if let Err(error) = self.prepare_frame_inputs(list) {
            self.end_lane_frame();
            self.invalidate_prefix_cache();
            return Err(error);
        }
        #[cfg(target_os = "macos")]
        let metal = if has_dense_canvas(list) { self.lane.as_ref().and_then(GpuLane::lock_metal_canvas) } else { None };
        let _queue = self.lane.as_ref().map(GpuLane::lock_ganesh_queue);
        let drawn = self.draw_list_prepared(list, alpha == AlphaType::Premul, None).map(|mut surface| {
            if let Some(lane) = &mut self.lane {
                lane.prepare_for_read_pixels(&mut surface);
                #[cfg(target_os = "macos")]
                if metal.is_some() {
                    lane.flush_surface_submit(&mut surface);
                }
            }
            surface
        });
        #[cfg(target_os = "macos")]
        drop(metal);
        let read = drawn.map(|mut surface| {
            let read = read_surface_rgba(&mut surface, width, height, alpha, out, is_cpu);
            if let Some(lane) = &mut self.lane {
                lane.mark_gpu_idle();
            }
            self.surface = Some(surface);
            read
        });
        drop(_queue);
        self.end_lane_frame();
        if !read? {
            self.invalidate_prefix_cache();
            return Err(RenderError::readback(width as u32, height as u32));
        }
        Ok(())
    }

    #[cfg(test)]
    fn draw_list(&mut self, list: &DisplayList, alpha_premul: bool) -> Result<Surface, RenderError> {
        self.prepare_frame_inputs(list)?;
        self.draw_list_prepared(list, alpha_premul, None)
    }

    fn draw_list_prepared(
        &mut self,
        list: &DisplayList,
        alpha_premul: bool,
        target: Option<Surface>,
    ) -> Result<Surface, RenderError> {
        let width = list.size().width.round().max(1.0) as i32;
        let height = list.size().height.round().max(1.0) as i32;
        let version = self.font_version;
        let mut surface = match target.or_else(|| self.surface.take().filter(|_| self.surface_size == (width, height)))
        {
            Some(surface) => surface,
            _ => {
                self.surface_size = (width, height);
                let made = match &mut self.lane {
                    Some(lane) => lane.surface((width, height)),
                    None => raster_n32_premul((width, height)),
                };
                made.ok_or_else(|| RenderError::surface(width as u32, height as u32))?
            }
        };
        self.backdrops.clear();

        let pixel_ratio_bits = list.pixel_ratio().to_bits();
        let background = list.background();
        let items = list.items();
        self.has_outgoing_transitions =
            items.iter().any(|item| matches!(item, DisplayItem::ShaderBackdrop { item } if reads_outgoing(item)));

        let cached_hit = self.prefix_cache.as_ref().is_some_and(|cached| {
            let key = &cached.key;
            key.width == width
                && key.height == height
                && key.alpha_premul == alpha_premul
                && key.background == background
                && key.pixel_ratio_bits == pixel_ratio_bits
                && key.font_version == version
                && items.len() >= key.prefix_len
                && items[..key.prefix_len].iter().zip(cached.items.iter()).all(|(a, b)| display_item_eq(a, b))
        });
        let cached = if cached_hit {
            self.prefix_cache.take()
        } else {
            self.prefix_cache = None;
            self.shared_prefix
                .as_ref()
                .and_then(|shared| {
                    shared.get(width, height, alpha_premul, background, pixel_ratio_bits, version, items)
                })
                .and_then(|snapshot| {
                    let image = self.materialize_shared_pixels(&snapshot.pixels)?;
                    Some(PrefixSnapshot {
                        key: snapshot.key,
                        items: Arc::clone(&snapshot.items),
                        image,
                        skipped: snapshot.skipped,
                        open_saves: snapshot.open_saves,
                        state_indices: snapshot.state_indices.clone(),
                    })
                })
        };
        let start_from = cached.as_ref().map_or(0, |c| c.key.prefix_len);
        let start_saves = cached.as_ref().map_or(0, |c| c.open_saves);
        let prev_prefix = self
            .prev_list
            .as_ref()
            .filter(|prev| {
                prev.width == width
                    && prev.height == height
                    && prev.alpha_premul == alpha_premul
                    && prev.background == background
                    && prev.pixel_ratio_bits == pixel_ratio_bits
                    && prev.font_version == version
                    && match &cached {
                        Some(cached) => {
                            prev.items.len() >= start_from
                                && prev.items[..start_from]
                                    .iter()
                                    .zip(cached.items.iter())
                                    .all(|(a, b)| display_item_eq(a, b))
                        }
                        None => true,
                    }
            })
            .map(|prev| common_balanced_prefix_from(start_from, start_saves, &prev.items, items))
            .unwrap_or(start_from);
        let new_snapshot_len = (prev_prefix >= MIN_PREFIX_LEN && prev_prefix < items.len() && prev_prefix > start_from)
            .then_some(prev_prefix);

        let mut new_snapshot: Option<(usize, Image, usize)> = None;
        let mut hit_count_inc = 0usize;
        let drawn = (|| -> Result<(), RenderError> {
            let mut paint_from = 0usize;
            let mut prefix_skipped_base = 0usize;
            if let Some(cached) = &cached {
                let mut src_paint = SkPaint::default();
                src_paint.set_blend_mode(BlendMode::Src);
                surface.canvas().draw_image(&cached.image, (0.0, 0.0), Some(&src_paint));
                for &index in &cached.state_indices {
                    apply_state_item(surface.canvas(), &cached.items[index]);
                }
                self.skipped += cached.skipped;
                prefix_skipped_base = cached.skipped;
                paint_from = cached.key.prefix_len;
                hit_count_inc = 1;
            } else if let Some((fill_color, skip, push_save)) = leading_opaque_fill(items, width, height) {
                surface.canvas().clear(Color4f::from(rgba_color(fill_color)));
                if push_save {
                    surface.canvas().save();
                }
                paint_from = skip;
            } else {
                surface.canvas().clear(Color4f::from(rgba_color(background)));
            }
            if let Some(snapshot_len) = new_snapshot_len {
                let skipped_before = self.skipped;
                self.draw_items(surface.canvas(), &items[paint_from..snapshot_len])?;
                let total_prefix_skipped = prefix_skipped_base + (self.skipped - skipped_before);
                let image = surface.image_snapshot();
                new_snapshot = Some((snapshot_len, image, total_prefix_skipped));
                paint_from = snapshot_len;
            }
            self.draw_items(surface.canvas(), &items[paint_from..])
        })();
        if let Err(error) = drawn {
            self.backdrops.clear();
            self.prev_list = None;
            return Err(error);
        }
        self.prefix_hits += hit_count_inc;
        if let Some((prefix_len, image, skipped)) = new_snapshot {
            let prefix_items = list.shared_items();
            let state_indices = open_save_state(&prefix_items[..prefix_len]);
            let open_saves =
                state_indices.iter().filter(|&&idx| matches!(prefix_items[idx], DisplayItem::Save)).count();
            let key = PrefixKey {
                width,
                height,
                alpha_premul,
                background,
                pixel_ratio_bits,
                font_version: version,
                prefix_len,
            };
            if let Some(shared_prefix) = self.shared_prefix.clone()
                && let Some(pixels) = self.export_shared_pixels(&image)
            {
                shared_prefix.set(Arc::new(SharedPrefixSnapshot {
                    key,
                    items: Arc::clone(&prefix_items),
                    pixels,
                    skipped,
                    open_saves,
                    state_indices: state_indices.clone(),
                }));
            }
            self.prefix_cache =
                Some(PrefixSnapshot { key, items: prefix_items, image, skipped, open_saves, state_indices });
            self.prefix_snapshots += 1;
        } else if let Some(cached) = cached {
            self.prefix_cache = Some(cached);
        }
        self.prev_list = Some(PrevDisplayList {
            width,
            height,
            alpha_premul,
            background,
            pixel_ratio_bits,
            font_version: version,
            items: list.shared_items(),
        });
        Ok(surface)
    }

    fn draw_fill(&mut self, canvas: &Canvas, rect: SceneRect, radii: Option<scene::Radii>, fill: &Fill) {
        if matches!(fill, Fill::Solid(color) if color.is_transparent()) {
            return;
        }
        let Some(paint) = fill_paint(fill) else {
            self.skipped += 1;
            return;
        };
        match radii {
            Some(radii) => draw_rounded(canvas, rect, radii, &paint),
            None => {
                canvas.draw_rect(sk_rect(rect), &paint);
            }
        }
    }

    fn draw_fill_path(&mut self, canvas: &Canvas, shape: &scene::ClipShape, fill: &Fill) {
        if matches!(fill, Fill::Solid(color) if color.is_transparent()) {
            return;
        }
        let Some(mut paint) = fill_paint(fill) else {
            self.skipped += 1;
            return;
        };
        paint.set_anti_alias(shape.anti_alias);
        canvas.draw_path(&shape_path(shape), &paint);
    }

    fn draw_items(&mut self, canvas: &Canvas, items: &[DisplayItem]) -> Result<(), RenderError> {
        let mut rest = items;
        while let Some((item, after)) = rest.split_first() {
            rest = after;
            if self.has_outgoing_transitions
                && let Some(end) = transition_group(item, after)
            {
                self.draw_apart(canvas, item, &after[..end])?;
                rest = &after[end + 1..];
                continue;
            }
            match item {
                DisplayItem::SaveLayerShader { item } => {
                    let end = layer_end(after).ok_or_else(|| RenderError::shader("a shader layer is never closed"))?;
                    self.draw_shader_layer(canvas, item, &after[..end])?;
                    rest = &after[end + 1..];
                }
                DisplayItem::ShaderBackdrop { item } => self.push_backdrop(canvas, item)?,
                DisplayItem::ShaderFill { item, radii } => self.draw_shader_fill(canvas, item, *radii)?,
                DisplayItem::RestoreLayer => return Err(RenderError::shader("a RestoreLayer closes no shader layer")),
                DisplayItem::Save
                | DisplayItem::Translate { .. }
                | DisplayItem::Concat(_)
                | DisplayItem::ClipRect(_)
                | DisplayItem::ClipRRect { .. }
                | DisplayItem::ClipPath { .. } => {
                    apply_state_item(canvas, item);
                }
                DisplayItem::Restore => {
                    canvas.restore();
                }
                DisplayItem::SaveLayerAlpha { alpha } => {
                    let alpha = alpha.clamp(0.0, 1.0);
                    if let Some(used) = self.alpha_cached_layer(canvas, alpha, after)? {
                        rest = &after[used..];
                    } else if alpha >= 1.0 {
                        canvas.save();
                    } else {
                        canvas.save_layer_alpha_f(self.bounded(canvas, &[], rest), alpha);
                    }
                }
                DisplayItem::SaveLayerFilter { filters } => match filter_chain(filters, None) {
                    Some(_) if let Some(end) = self.cached_layer(canvas, 1.0, filters, after)? => {
                        rest = &after[end + 1..];
                    }
                    Some(_)
                        if self.lane.is_none()
                            && let Some(simple) = cpu_simple_filter(filters)
                            && let Some(end) = bounds::restore_of(after)
                            && self.draw_cpu_filtered(canvas, 1.0, simple, filters, &after[..end])? =>
                    {
                        rest = &after[end + 1..];
                    }
                    Some(filter) => {
                        let mut paint = SkPaint::default();
                        paint.set_image_filter(filter);
                        let bounds = self.bounded(canvas, filters, rest);
                        save_layer(canvas, &paint, bounds);
                        if let Some(end) = bounds::restore_of(after) {
                            let inner = unwrap_redundant_normal_layer(&after[..end]);
                            self.draw_isolated_layer_content(canvas, inner)?;
                            canvas.restore();
                            rest = &after[end + 1..];
                        }
                    }
                    None => {
                        canvas.save();
                    }
                },
                DisplayItem::FillRect { rect, paint } => self.draw_fill(canvas, *rect, None, paint),
                DisplayItem::FillRRect(fill) => self.draw_fill(canvas, fill.rect, Some(fill.radii), &fill.paint),
                DisplayItem::StrokeRRect(item) => stroke_rrect(canvas, item.rect, item.radii, &item.stroke),
                DisplayItem::BoxShadow(shadow) => self.draw_shadow(canvas, shadow, after),
                DisplayItem::Text(text) => self.draw_text(canvas, text),
                DisplayItem::Image(image) => self.draw_image(canvas, image),
                DisplayItem::SaveLayerBlend { alpha, blend } => {
                    let paint = self.blend_paint(*alpha, *blend);
                    // why: DstIn erases what is below wherever the layer is empty, so a matte must cover the whole clip.
                    let straight = canvas.local_to_device_as_3x3().is_scale_translate();
                    let bounds = (*blend == LayerBlend::Css(nsh_core::BlendMode::Normal)
                        || (straight && bounds::keeps_what_is_below(*blend)))
                    .then(|| self.bounded(canvas, &[], rest))
                    .flatten();
                    save_layer(canvas, &paint, bounds);
                }
                DisplayItem::BackdropFilter { filters, alpha } => draw_backdrop(canvas, filters, *alpha),
                DisplayItem::FillPath(fill) => self.draw_fill_path(canvas, &fill.shape, &fill.paint),
                DisplayItem::Canvas(canvas_item) => canvas::draw_canvas(self, canvas, canvas_item),
            }
        }
        Ok(())
    }

    fn blend_paint(&self, alpha: f32, blend: LayerBlend) -> SkPaint {
        let mut paint = SkPaint::default();
        paint.set_alpha_f(alpha.clamp(0.0, 1.0));
        match blend {
            LayerBlend::Css(nsh_core::BlendMode::PlusDarker) => {
                paint.set_blender(self.plus_darker.clone());
            }
            blend => {
                paint.set_blend_mode(sk_blend(blend));
            }
        }
        paint
    }

    // why: Skia reads pixels back only from a surface's base layer, so a layer whose pixels are read needs its own.
    fn draw_apart(&mut self, canvas: &Canvas, group: &DisplayItem, content: &[DisplayItem]) -> Result<(), RenderError> {
        let mut paint = SkPaint::default();
        let mut direct_composite = false;
        match group {
            DisplayItem::SaveLayerAlpha { alpha } => {
                paint.set_alpha_f(alpha.clamp(0.0, 1.0));
                direct_composite = true;
            }
            DisplayItem::SaveLayerFilter { filters } => {
                paint.set_image_filter(filter_chain(filters, None));
            }
            DisplayItem::SaveLayerBlend { alpha, blend } => {
                paint = self.blend_paint(*alpha, *blend);
                direct_composite = true;
            }
            _ => {}
        }
        if direct_composite {
            canvas.save();
        } else {
            save_layer(canvas, &paint, None);
        }
        if let Some(seen) = canvas.device_clip_bounds() {
            let size = (seen.width(), seen.height());
            let made = match &mut self.lane {
                Some(lane) => lane.surface(size),
                None => raster_n32_premul(size),
            };
            let mut surface = made.ok_or_else(|| RenderError::surface(size.0 as u32, size.1 as u32))?;
            let apart = surface.canvas();
            apart.clear(Color::TRANSPARENT);
            apart.translate((-seen.left, -seen.top));
            apart.concat_44(&canvas.local_to_device());
            let page = self.page.take();
            self.page = match &page {
                Some((page, at)) => Some((page.clone(), (at.0 + seen.left, at.1 + seen.top))),
                // SAFETY: the canvas belongs to a surface that outlives this call; the handle adds its own reference.
                None => unsafe { canvas.surface() }.map(|page| (page, (seen.left, seen.top))),
            };
            let drawn = self.draw_items(apart, content);
            self.page = page;
            drawn?;
            canvas.reset_matrix();
            let draw_paint = direct_composite.then_some(&paint);
            canvas.draw_image(
                surface.make_temporary_image().unwrap_or_else(|| surface.image_snapshot()),
                (seen.left, seen.top),
                draw_paint,
            );
        }
        canvas.restore();
        Ok(())
    }

    fn alpha_cached_layer(
        &mut self,
        canvas: &Canvas,
        alpha: f32,
        after: &[DisplayItem],
    ) -> Result<Option<usize>, RenderError> {
        let Some((DisplayItem::SaveLayerFilter { filters }, inner)) = after.split_first() else {
            return Ok(None);
        };
        let Some(end) = bounds::restore_of(inner) else {
            return Ok(None);
        };
        if !matches!(inner.get(end + 1), Some(DisplayItem::Restore)) {
            return Ok(None);
        }
        Ok(self.cached_layer(canvas, alpha, filters, inner)?.map(|end| end + 3))
    }

    fn cached_layer(
        &mut self,
        canvas: &Canvas,
        alpha: f32,
        filters: &[LayerFilter],
        after: &[DisplayItem],
    ) -> Result<Option<usize>, RenderError> {
        if !self.layer_caching || self.in_cached_layer || !bounds::has_spatial_filter(filters) {
            return Ok(None);
        }
        if let Some((subframe_idx, base_ptr)) = self.current_subframe
            && let Some(batch) = &self.atlas_batch
        {
            let offset_bytes = (after.as_ptr() as usize).wrapping_sub(base_ptr);
            let after_idx = offset_bytes / std::mem::size_of::<DisplayItem>();
            if let Some(tile) = batch.tiles.get(&(subframe_idx, after_idx)).cloned() {
                let image = batch.image.clone();
                if let Some(lane) = &mut self.lane {
                    lane.drain_skia_waits_on_canvas(canvas);
                }
                let matrix = canvas.local_to_device_as_3x3();
                let shift = (matrix.translate_x(), matrix.translate_y());
                self.skipped += tile.skipped;
                let mut paint = SkPaint::default();
                paint.set_alpha_f(alpha);
                let dst = SkRect::from_xywh(
                    shift.0.floor() + tile.dst_origin.0,
                    shift.1.floor() + tile.dst_origin.1,
                    tile.src.width(),
                    tile.src.height(),
                );
                canvas.save();
                canvas.reset_matrix();
                canvas.draw_image_rect_with_sampling_options(
                    &image,
                    Some((&tile.src, skia_safe::canvas::SrcRectConstraint::Strict)),
                    dst,
                    SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
                    &paint,
                );
                canvas.restore();
                return Ok(Some(tile.end));
            }
        }
        let matrix = canvas.local_to_device_as_3x3();
        let (scale, shift) = ((matrix.scale_x(), matrix.scale_y()), (matrix.translate_x(), matrix.translate_y()));
        if !matrix.is_scale_translate()
            || !(scale.0 > 0.0 && scale.1 > 0.0)
            || !shift.0.is_finite()
            || !shift.1.is_finite()
        {
            return Ok(None);
        }
        let Some(end) = bounds::restore_of(after) else {
            return Ok(None);
        };
        let content = &after[..end];
        if content.iter().any(|item| matches!(item, DisplayItem::Image(image) if image.pixels.is_some())) {
            return Ok(None);
        }
        let Some(extent) = bounds::filtered_extent(filters, content, scale) else {
            return Ok(None);
        };
        let soft = soft_filters(filters, scale.0.min(scale.1));
        let phase = if soft { (0.0, 0.0) } else { (shift.0 - shift.0.floor(), shift.1 - shift.1.floor()) };
        let origin = ((extent[0] + phase.0).floor(), (extent[1] + phase.1).floor());
        let size = ((extent[2] + phase.0).ceil() - origin.0, (extent[3] + phase.1).ceil() - origin.1);
        let side = 1.0..=layer_cache::MAX_SIDE as f32;
        if !side.contains(&size.0) || !side.contains(&size.1) {
            return Ok(None);
        }
        let layer_hash = filter_layer_hash(filters, content);
        if let Some(cacheable) = &self.blend_cacheable
            && !cacheable.contains(&layer_hash)
        {
            if self.lane.is_none()
                && let Some(simple) = cpu_simple_filter(filters)
            {
                let (x, y) = if soft { shift } else { (shift.0.floor(), shift.1.floor()) };
                let sampling = if soft {
                    SamplingOptions::new(FilterMode::Linear, MipmapMode::None)
                } else {
                    SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)
                };
                let drawn = self.render_cpu_filtered_parts(simple, content, scale, phase, origin, size)?;
                let mut paint = SkPaint::default();
                paint.set_alpha_f(alpha);
                canvas.save();
                canvas.reset_matrix();
                draw_cpu_filtered_parts(canvas, &drawn, (x + origin.0, y + origin.1), alpha, sampling, &paint);
                canvas.restore();
                return Ok(Some(end));
            }
            let clip = SkRect::from_xywh(shift.0.floor() + origin.0, shift.1.floor() + origin.1, size.0, size.1);
            let mut paint = SkPaint::default();
            paint.set_alpha_f(alpha);
            paint.set_image_filter(filter_chain(filters, None));
            canvas.save();
            canvas.reset_matrix();
            canvas.clip_rect(clip, ClipOp::Intersect, false);
            canvas.concat(&matrix);
            canvas.save_layer(&SaveLayerRec::default().paint(&paint));
            let inner = unwrap_redundant_normal_layer(content);
            let drawn = self.draw_isolated_layer_content(canvas, inner);
            canvas.restore();
            canvas.restore();
            drawn?;
            return Ok(Some(end));
        }
        let placement = Placement {
            scale: (scale.0.to_bits(), scale.1.to_bits()),
            phase: (phase.0.to_bits(), phase.1.to_bits()),
            font_version: self.font_version,
            pixel_ratio: self.pixel_ratio.to_bits(),
        };
        let found = self.layers.get(layer_hash, placement, filters, content, display_item_eq).cloned();
        let cached = match found {
            Some(cached) => cached,
            None => {
                let shared_hit = self
                    .shared_layers
                    .as_ref()
                    .and_then(|shared| shared.get(layer_hash, placement, filters, content, display_item_eq))
                    .and_then(|shared_cached| {
                        let image = self.materialize_shared_pixels(&shared_cached.pixels)?;
                        Some(Cached { image, origin: shared_cached.origin, skipped: shared_cached.skipped })
                    });
                let made = match shared_hit {
                    Some(hit) => hit,
                    None => {
                        let rendered = self.render_layer(filters, content, scale, phase, origin, size)?;
                        if let Some(shared) = self.shared_layers.clone()
                            && let Some(pixels) = self.export_shared_pixels(&rendered.image)
                        {
                            shared.insert(
                                layer_hash,
                                placement,
                                filters,
                                content,
                                SharedCached { pixels, origin: rendered.origin, skipped: rendered.skipped },
                                display_item_eq,
                            );
                        }
                        rendered
                    }
                };
                self.layers.insert(layer_hash, placement, filters, content, made).clone()
            }
        };
        self.skipped += cached.skipped;
        let (x, y) = if soft { shift } else { (shift.0.floor(), shift.1.floor()) };
        let sampling = if soft {
            SamplingOptions::new(FilterMode::Linear, MipmapMode::None)
        } else {
            SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)
        };
        let mut paint = SkPaint::default();
        paint.set_alpha_f(alpha);
        canvas.save();
        canvas.reset_matrix();
        let at = (x + cached.origin.0, y + cached.origin.1);
        canvas.draw_image_with_sampling_options(&cached.image, at, sampling, Some(&paint));
        canvas.restore();
        Ok(Some(end))
    }

    fn draw_isolated_layer_content(&mut self, canvas: &Canvas, content: &[DisplayItem]) -> Result<(), RenderError> {
        if let Some((before, alpha, rect, fill)) = split_trailing_fill_matte(content) {
            let contained = bounds::content_span(before).is_some_and(|span| {
                span[0] >= rect.x + 1.0
                    && span[1] >= rect.y + 1.0
                    && span[2] <= rect.x + rect.width - 1.0
                    && span[3] <= rect.y + rect.height - 1.0
            });
            let aligned = rect_on_device_pixels(&canvas.local_to_device_as_3x3(), rect);
            if contained || aligned {
                self.draw_items(canvas, before)?;
                let alpha = alpha.clamp(0.0, 1.0);
                if alpha <= 0.0 || matches!(fill, Fill::Solid(color) if color.is_transparent()) {
                    canvas.clear(Color::TRANSPARENT);
                } else if let Some(mut paint) = fill_paint(fill) {
                    paint.set_blend_mode(BlendMode::DstIn);
                    if alpha < 1.0 {
                        paint.set_alpha_f(paint.alpha_f() * alpha);
                    }
                    canvas.draw_rect(sk_rect(rect), &paint);
                    if !contained {
                        canvas.save();
                        canvas.clip_rect(sk_rect(rect), ClipOp::Difference, false);
                        let mut clear_paint = SkPaint::default();
                        clear_paint.set_blend_mode(BlendMode::Clear);
                        canvas.draw_paint(&clear_paint);
                        canvas.restore();
                    }
                } else {
                    self.skipped += 1;
                    canvas.clear(Color::TRANSPARENT);
                }
                return Ok(());
            }
        }
        self.draw_items(canvas, content)
    }

    fn build_filter_atlas(
        &mut self,
        parts: &[(DisplayList, u32)],
        repeated: &HashSet<u64>,
    ) -> Result<Option<AtlasBatch>, RenderError> {
        struct Pending<'a> {
            subframe: usize,
            after_idx: usize,
            end: usize,
            filters: &'a [LayerFilter],
            content: &'a [DisplayItem],
            scale: (f32, f32),
            phase: (f32, f32),
            origin: (f32, f32),
            w: u32,
            h: u32,
            atlas_x: u32,
            atlas_y: u32,
            pixel_ratio: f32,
            font_version: u32,
        }

        type ScaleShift = (f32, f32, f32, f32);
        let max_atlas = self.lane_mut().max_filter_atlas_side();
        let max_tile = 1536u32.min(max_atlas);
        let mut pending: Vec<Pending<'_>> = Vec::new();
        for (subframe, (list, _)) in parts.iter().enumerate() {
            let items = list.items();
            let mut stack: Vec<(Option<ScaleShift>, usize)> = Vec::new();
            let mut cur: Option<ScaleShift> = Some((1.0, 1.0, 0.0, 0.0));
            let mut clip_depth = 0usize;
            let mut idx = 0usize;
            while idx < items.len() {
                match &items[idx] {
                    DisplayItem::Save
                    | DisplayItem::SaveLayerAlpha { .. }
                    | DisplayItem::SaveLayerBlend { .. }
                    | DisplayItem::BackdropFilter { .. } => {
                        stack.push((cur, clip_depth));
                    }
                    DisplayItem::Restore => {
                        if let Some((saved_cur, saved_clip)) = stack.pop() {
                            cur = saved_cur;
                            clip_depth = saved_clip;
                        }
                    }
                    DisplayItem::Translate { x, y } => {
                        cur = cur.map(|(sx, sy, tx, ty)| (sx, sy, tx + sx * *x, ty + sy * *y));
                    }
                    DisplayItem::Concat(m) => {
                        cur = match (cur, m.affine()) {
                            (Some((sx, sy, tx, ty)), Some(a)) if a.skew_x == 0.0 && a.skew_y == 0.0 => {
                                Some((sx * a.scale_x, sy * a.scale_y, tx + sx * a.trans_x, ty + sy * a.trans_y))
                            }
                            _ => None,
                        };
                    }
                    DisplayItem::ClipRect(_) | DisplayItem::ClipRRect { .. } | DisplayItem::ClipPath { .. } => {
                        clip_depth += 1;
                    }
                    DisplayItem::SaveLayerShader { .. } => {
                        if let Some(end) = layer_end(&items[idx + 1..]) {
                            idx += end + 2;
                            continue;
                        }
                        break;
                    }
                    DisplayItem::SaveLayerFilter { filters } => {
                        let after = &items[idx + 1..];
                        if let Some(end) = bounds::restore_of(after) {
                            let content = &after[..end];
                            if clip_depth == 0
                                && let Some((sx, sy, tx, ty)) = cur
                                && sx > 0.0
                                && sy > 0.0
                                && sx.is_finite()
                                && sy.is_finite()
                                && tx.is_finite()
                                && ty.is_finite()
                                && gpu_filter::supported_filters(filters, (sx, sy))
                                && !repeated.contains(&filter_layer_hash(filters, content))
                                && !content.iter().any(|item| {
                                    matches!(
                                        item,
                                        DisplayItem::Image(im) if im.pixels.is_some()
                                    ) || matches!(
                                        item,
                                        DisplayItem::ShaderFill { .. }
                                            | DisplayItem::ShaderBackdrop { .. }
                                            | DisplayItem::SaveLayerShader { .. }
                                            | DisplayItem::BackdropFilter { .. }
                                    )
                                })
                                && let Some(extent) = bounds::filtered_extent(filters, content, (sx, sy))
                            {
                                let phase = (tx - tx.floor(), ty - ty.floor());
                                let origin = ((extent[0] + phase.0).floor(), (extent[1] + phase.1).floor());
                                let w = ((extent[2] + phase.0).ceil() - origin.0) as u32;
                                let h = ((extent[3] + phase.1).ceil() - origin.1) as u32;
                                if (1..=max_tile).contains(&w) && (1..=max_tile).contains(&h) {
                                    pending.push(Pending {
                                        subframe,
                                        after_idx: idx + 1,
                                        end,
                                        filters,
                                        content,
                                        scale: (sx, sy),
                                        phase,
                                        origin,
                                        w,
                                        h,
                                        atlas_x: 0,
                                        atlas_y: 0,
                                        pixel_ratio: list.pixel_ratio(),
                                        font_version: list.fonts(),
                                    });
                                }
                            }
                            idx += end + 2;
                            continue;
                        }
                        break;
                    }
                    _ => {}
                }
                idx += 1;
            }
        }
        if pending.is_empty() {
            return Ok(None);
        }

        let sizes: Vec<(u32, u32)> = pending.iter().map(|p| (p.w, p.h)).collect();
        let (placed, used_w, used_h) = pack_atlas_shelves(&sizes, max_atlas, max_atlas);
        let mut packed: Vec<usize> = Vec::with_capacity(placed.len());
        for (i, ax, ay) in placed {
            pending[i].atlas_x = ax;
            pending[i].atlas_y = ay;
            packed.push(i);
        }
        if packed.is_empty() || used_w == 0 || used_h == 0 {
            return Ok(None);
        }

        let src_tex = self.lane_mut().prepare_filter_atlas((used_w, used_h));
        let _queue = self.lane_mut().lock_ganesh_queue();
        let Some(mut surface) = self.lane_mut().texture_surface(&src_tex) else {
            return Ok(None);
        };
        let used_rect = SkRect::from_xywh(0.0, 0.0, used_w as f32, used_h as f32);
        let canvas = surface.canvas();
        canvas.save();
        canvas.clip_rect(used_rect, ClipOp::Intersect, false);
        canvas.clear(Color::TRANSPARENT);
        canvas.restore();
        let mut placements: HashMap<(usize, usize), AtlasTilePlacement> = HashMap::default();
        let mut filter_tiles: Vec<FilterTile> = Vec::with_capacity(packed.len());
        let saved_ratio = self.pixel_ratio;
        let saved_font_ver = self.font_version;
        self.in_cached_layer = true;
        let drawn = (|| -> Result<(), RenderError> {
            for &i in &packed {
                let p = &pending[i];
                let registered = self.registry.version();
                if p.font_version > registered {
                    return Err(RenderError::fonts(p.font_version, registered));
                }
                if self.fonts.sync(&self.registry, p.font_version) {
                    self.paragraphs.clear();
                    self.text_pictures.clear();
                    self.svg_doms.clear();
                }
                self.pixel_ratio = p.pixel_ratio;
                self.font_version = p.font_version;
                let skipped_before = self.skipped;
                let canvas = surface.canvas();
                let tile_rect = SkRect::from_xywh(p.atlas_x as f32, p.atlas_y as f32, p.w as f32, p.h as f32);
                canvas.save();
                canvas.clip_rect(tile_rect, ClipOp::Intersect, false);
                canvas
                    .translate((p.atlas_x as f32 + p.phase.0 - p.origin.0, p.atlas_y as f32 + p.phase.1 - p.origin.1));
                canvas.scale(p.scale);
                let inner = unwrap_redundant_normal_layer(p.content);
                self.draw_isolated_layer_content(canvas, inner)?;
                canvas.restore();
                let tile_skipped = self.skipped - skipped_before;
                self.skipped -= tile_skipped;
                placements.insert(
                    (p.subframe, p.after_idx),
                    AtlasTilePlacement { src: tile_rect, dst_origin: p.origin, skipped: tile_skipped, end: p.end },
                );
                filter_tiles.push(FilterTile {
                    x: p.atlas_x,
                    y: p.atlas_y,
                    w: p.w,
                    h: p.h,
                    scale: p.scale,
                    filters: p.filters.to_vec(),
                });
            }
            Ok(())
        })();
        self.in_cached_layer = false;
        self.pixel_ratio = saved_ratio;
        self.font_version = saved_font_ver;
        let handed = self.lane_mut().hand_back(&mut surface, &src_tex);
        drop(surface);
        drop(_queue);
        drawn?;
        if !handed {
            return Ok(None);
        }
        let Some(out_tex) = self.lane_mut().run_filter_atlas(&filter_tiles) else {
            return Ok(None);
        };
        let _queue = self.lane_mut().lock_ganesh_queue();
        let Some(image) = self.lane_mut().texture_image(&out_tex, true) else {
            return Ok(None);
        };
        Ok(Some(AtlasBatch { image, tiles: placements }))
    }

    fn materialize_shared_pixels(&mut self, pixels: &SharedPixels) -> Option<Image> {
        match pixels {
            SharedPixels::Cpu { .. } => pixels.cpu_image(),
            SharedPixels::Gpu { width, height, texture } => {
                self.lane.as_mut()?.copy_readonly_texture(texture, (*width, *height))
            }
        }
    }

    fn export_shared_pixels(&mut self, image: &Image) -> Option<SharedPixels> {
        let (width, height) = (image.width(), image.height());
        if width <= 0 || height <= 0 {
            return None;
        }
        match &mut self.lane {
            Some(lane) => {
                let texture = lane.export_texture((width as u32, height as u32));
                let mut target = lane.texture_surface(&texture)?;
                let mut paint = SkPaint::default();
                paint.set_blend_mode(BlendMode::Src);
                target.canvas().draw_image(image, (0, 0), Some(&paint));
                if !lane.hand_back_readonly(&mut target, &texture) {
                    return None;
                }
                Some(SharedPixels::Gpu { width, height, texture })
            }
            None => {
                let row_bytes = width as usize * 4;
                let mut bytes = vec![0u8; row_bytes * height as usize];
                let info = ImageInfo::new_n32_premul((width, height), None);
                if !image.read_pixels(&info, &mut bytes, row_bytes, (0, 0), skia_safe::image::CachingHint::Disallow) {
                    return None;
                }
                Some(SharedPixels::Cpu { width, height, row_bytes, bytes: Arc::from(bytes) })
            }
        }
    }

    fn render_layer(
        &mut self,
        filters: &[LayerFilter],
        content: &[DisplayItem],
        scale: (f32, f32),
        phase: (f32, f32),
        origin: (f32, f32),
        size: (f32, f32),
    ) -> Result<Cached, RenderError> {
        if self.lane.is_none()
            && let Some(simple) = cpu_simple_filter(filters)
        {
            let pixels = (size.0 as i32, size.1 as i32);
            let parts = self.render_cpu_filtered_parts(simple, content, scale, phase, origin, size)?;
            let mut surface =
                raster_n32_premul(pixels).ok_or_else(|| RenderError::surface(pixels.0 as u32, pixels.1 as u32))?;
            let canvas = surface.canvas();
            canvas.clear(Color::TRANSPARENT);
            let sampling = SamplingOptions::new(FilterMode::Nearest, MipmapMode::None);
            let paint = SkPaint::default();
            draw_cpu_filtered_parts(canvas, &parts, (0.0, 0.0), 1.0, sampling, &paint);
            return Ok(Cached { image: surface.image_snapshot(), origin, skipped: parts.skipped });
        }
        let pixels = (size.0 as i32, size.1 as i32);
        let (w, h) = (pixels.0 as u32, pixels.1 as u32);
        if self.atlas_batch.is_none()
            && let Some(lane) = self.lane.as_ref()
            && u64::from(w) * u64::from(h) >= MIN_SINGLE_FRAME_GPU_FILTER_PIXELS
            && gpu_filter::is_heavy_single_frame(filters, scale)
        {
            let max_tile = 1536u32.min(lane.max_filter_atlas_side());
            if w <= max_tile
                && h <= max_tile
                && !content.iter().any(|item| {
                    matches!(item, DisplayItem::Image(im) if im.pixels.is_some())
                        || matches!(
                            item,
                            DisplayItem::ShaderFill { .. }
                                | DisplayItem::ShaderBackdrop { .. }
                                | DisplayItem::SaveLayerShader { .. }
                                | DisplayItem::BackdropFilter { .. }
                        )
                })
                && let Some(cached) = self.render_layer_gpu_filter(filters, content, scale, phase, origin, (w, h))?
            {
                return Ok(cached);
            }
        }
        let made = match &mut self.lane {
            Some(lane) => lane.surface(pixels),
            None => raster_n32_premul(pixels),
        };
        let mut surface = made.ok_or_else(|| RenderError::surface(pixels.0 as u32, pixels.1 as u32))?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.translate((phase.0 - origin.0, phase.1 - origin.1));
        canvas.scale(scale);
        let mut paint = SkPaint::default();
        paint.set_image_filter(filter_chain(filters, None));
        canvas.save_layer(&SaveLayerRec::default().paint(&paint));
        let skipped = self.skipped;
        self.in_cached_layer = true;
        let inner = unwrap_redundant_normal_layer(content);
        let drawn = self.draw_isolated_layer_content(canvas, inner);
        self.in_cached_layer = false;
        drawn?;
        canvas.restore();
        let skipped = self.skipped - skipped;
        self.skipped -= skipped;
        Ok(Cached {
            image: surface.make_temporary_image().unwrap_or_else(|| surface.image_snapshot()),
            origin,
            skipped,
        })
    }

    fn render_layer_gpu_filter(
        &mut self,
        filters: &[LayerFilter],
        content: &[DisplayItem],
        scale: (f32, f32),
        phase: (f32, f32),
        origin: (f32, f32),
        (w, h): (u32, u32),
    ) -> Result<Option<Cached>, RenderError> {
        let src_tex = self.lane_mut().prepare_filter_atlas((w, h));
        let Some(mut src_surface) = self.lane_mut().texture_surface(&src_tex) else {
            return Ok(None);
        };
        let tile_rect = SkRect::from_xywh(0.0, 0.0, w as f32, h as f32);
        let skipped_before = self.skipped;
        let drawn = {
            let canvas = src_surface.canvas();
            canvas.save();
            canvas.clip_rect(tile_rect, ClipOp::Intersect, false);
            canvas.clear(Color::TRANSPARENT);
            canvas.translate((phase.0 - origin.0, phase.1 - origin.1));
            canvas.scale(scale);
            self.in_cached_layer = true;
            let inner = unwrap_redundant_normal_layer(content);
            let res = self.draw_isolated_layer_content(canvas, inner);
            self.in_cached_layer = false;
            canvas.restore();
            res
        };
        let skipped = self.skipped - skipped_before;
        self.skipped -= skipped;
        let handed = self.lane_mut().hand_back(&mut src_surface, &src_tex);
        drop(src_surface);
        drawn?;
        if !handed {
            return Ok(None);
        }
        let tile = FilterTile { x: 0, y: 0, w, h, scale, filters: filters.to_vec() };
        let Some(out_tex) = self.lane_mut().run_filter_atlas(&[tile]) else {
            return Ok(None);
        };
        let Some(image) = self.lane_mut().copy_filter_output(&out_tex, (w, h)) else {
            return Ok(None);
        };
        Ok(Some(Cached { image, origin, skipped }))
    }

    fn draw_cpu_filtered(
        &mut self,
        canvas: &Canvas,
        alpha: f32,
        simple: CpuSimpleFilter,
        filters: &[LayerFilter],
        content: &[DisplayItem],
    ) -> Result<bool, RenderError> {
        let matrix = canvas.local_to_device_as_3x3();
        let (scale, shift) = ((matrix.scale_x(), matrix.scale_y()), (matrix.translate_x(), matrix.translate_y()));
        if !matrix.is_scale_translate()
            || !(scale.0 > 0.0 && scale.1 > 0.0)
            || !shift.0.is_finite()
            || !shift.1.is_finite()
        {
            return Ok(false);
        }
        let Some(extent) = bounds::filtered_extent(filters, content, scale) else {
            return Ok(false);
        };
        let soft = soft_filters(filters, scale.0.min(scale.1));
        let phase = if soft { (0.0, 0.0) } else { (shift.0 - shift.0.floor(), shift.1 - shift.1.floor()) };
        let origin = ((extent[0] + phase.0).floor(), (extent[1] + phase.1).floor());
        let size = ((extent[2] + phase.0).ceil() - origin.0, (extent[3] + phase.1).ceil() - origin.1);
        let side = 1.0..=layer_cache::MAX_SIDE as f32;
        if !side.contains(&size.0) || !side.contains(&size.1) {
            return Ok(false);
        }
        let parts = self.render_cpu_filtered_parts(simple, content, scale, phase, origin, size)?;
        let (x, y) = if soft { shift } else { (shift.0.floor(), shift.1.floor()) };
        let sampling = if soft {
            SamplingOptions::new(FilterMode::Linear, MipmapMode::None)
        } else {
            SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)
        };
        let mut paint = SkPaint::default();
        paint.set_alpha_f(alpha);
        canvas.save();
        canvas.reset_matrix();
        draw_cpu_filtered_parts(canvas, &parts, (x + origin.0, y + origin.1), alpha, sampling, &paint);
        canvas.restore();
        Ok(true)
    }

    fn render_cpu_filtered_parts(
        &mut self,
        simple: CpuSimpleFilter,
        content: &[DisplayItem],
        scale: (f32, f32),
        phase: (f32, f32),
        origin: (f32, f32),
        size: (f32, f32),
    ) -> Result<CpuFilteredParts, RenderError> {
        let w = size.0 as usize;
        let h = size.1 as usize;
        let info = ImageInfo::new((w as i32, h as i32), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut surface =
            surfaces::raster(&info, None, None).ok_or_else(|| RenderError::surface(w as u32, h as u32))?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.translate((phase.0 - origin.0, phase.1 - origin.1));
        canvas.scale(scale);
        let skipped = self.skipped;
        let was_in = self.in_cached_layer;
        self.in_cached_layer = true;
        let inner = unwrap_redundant_normal_layer(content);
        let drawn = self.draw_isolated_layer_content(canvas, inner);
        self.in_cached_layer = was_in;
        drawn?;
        let skipped = self.skipped - skipped;
        self.skipped -= skipped;

        let row_bytes = w * 4;
        let mut rgba = vec![0u8; row_bytes * h];
        if !surface.read_pixels(&info, &mut rgba, row_bytes, (0, 0)) {
            return Err(RenderError::readback(w as u32, h as u32));
        }

        match simple {
            CpuSimpleFilter::Blur { sigma } => {
                let (sx, sy) = (sigma * scale.0, sigma * scale.1);
                let (blurred, bw, bh, ds) = cpu_blur_rgba_downscaled(&rgba, w, h, sx, sy);
                let b_info = ImageInfo::new((bw as i32, bh as i32), ColorType::RGBA8888, AlphaType::Premul, None);
                let image = images::raster_from_data(&b_info, Data::new_copy(&blurred), bw * 4)
                    .ok_or_else(|| RenderError::surface(bw as u32, bh as u32))?;
                Ok(CpuFilteredParts {
                    shadow: None,
                    foreground: image,
                    dst_size: (w as f32, h as f32),
                    fg_src_scale: ds,
                    skipped,
                })
            }
            CpuSimpleFilter::DropShadow { offset_x, offset_y, sigma, color } => {
                let (sx, sy) = (sigma * scale.0, sigma * scale.1);
                let mut alpha = vec![0u8; w * h];
                extract_alpha(&rgba, &mut alpha);
                let (blurred_a, bw, bh, ds) = cpu_blur_alpha_downscaled(&alpha, w, h, sx, sy);
                let mut tinted = vec![0u8; bw * bh * 4];
                tint_shadow_rgba(&blurred_a, color, &mut tinted);
                let s_info = ImageInfo::new((bw as i32, bh as i32), ColorType::RGBA8888, AlphaType::Premul, None);
                let shadow_img = images::raster_from_data(&s_info, Data::new_copy(&tinted), bw * 4)
                    .ok_or_else(|| RenderError::surface(bw as u32, bh as u32))?;
                let fg_img = surface.image_snapshot();
                Ok(CpuFilteredParts {
                    shadow: Some((shadow_img, (offset_x * scale.0, offset_y * scale.1), ds)),
                    foreground: fg_img,
                    dst_size: (w as f32, h as f32),
                    fg_src_scale: 1,
                    skipped,
                })
            }
        }
    }

    fn draw_shader_fill(
        &mut self,
        canvas: &Canvas,
        item: &scene::ShaderItem,
        radii: scene::Radii,
    ) -> Result<(), RenderError> {
        let backdrop = self.take_backdrop(item);
        let fitted = at_device_scale(canvas, item);
        let (width, height) = picture_size(&fitted.item);
        if width == 0 || height == 0 {
            return Ok(());
        }
        let frame = self.frame_of(&fitted.item, None, None, backdrop.as_ref())?;
        canvas.save();
        clip_rrect(
            canvas,
            SceneRect::new(0.0, 0.0, item.size.width * item.scale, item.size.height * item.scale),
            radii,
        );
        let drawn = self.draw_frame(canvas, frame, &fitted);
        canvas.restore();
        drawn
    }

    fn take_backdrop(&mut self, item: &scene::ShaderItem) -> Option<RenderedFrame> {
        match item.shader.inputs().contains(ShaderInput::Backdrop) {
            true => self.backdrops.pop(),
            false => None,
        }
    }

    fn push_backdrop(&mut self, canvas: &Canvas, item: &scene::ShaderItem) -> Result<(), RenderError> {
        let mut fitted = at_device_scale(canvas, item);
        let picture = match self.page.clone().filter(|_| !reads_outgoing(item)) {
            Some((mut page, at)) => {
                fitted.matrix.post_translate(at);
                self.snapshot(page.canvas(), &fitted)?
            }
            None => self.snapshot(canvas, &fitted)?,
        };
        self.backdrops.push(picture);
        Ok(())
    }

    fn draw_shader_layer(
        &mut self,
        canvas: &Canvas,
        item: &scene::ShaderItem,
        content: &[DisplayItem],
    ) -> Result<(), RenderError> {
        let backdrop = self.take_backdrop(item);
        let fitted = at_device_scale(canvas, item);
        let (width, height) = picture_size(&fitted.item);
        if width == 0 || height == 0 {
            return self.draw_items(canvas, content);
        }
        let picture = self.picture(content, width, height, fitted.place, item.clear, false)?;
        let from = match &item.from {
            Some(list) => Some(self.transition_from(list, width, height, fitted.place, item.clear)?),
            None => None,
        };
        let frame = self.frame_of(&fitted.item, Some(&picture), from.as_deref(), backdrop.as_ref())?;
        self.draw_frame(canvas, frame, &fitted)
    }

    fn frame_of(
        &mut self,
        item: &scene::ShaderItem,
        content: Option<&RenderedFrame>,
        from: Option<&RenderedFrame>,
        backdrop: Option<&RenderedFrame>,
    ) -> Result<RenderedFrame, RenderError> {
        let gpu = self.gpu.as_ref().ok_or_else(|| RenderError::shader(NO_ADAPTER))?;
        let mut inputs: Vec<(ShaderInput, &RenderedFrame)> = Vec::new();
        for input in item.shader.inputs().iter() {
            let picture = match input {
                ShaderInput::Content | ShaderInput::To => content,
                ShaderInput::From => from,
                ShaderInput::Backdrop => backdrop,
                _ => None,
            };
            if let Some(picture) = picture {
                inputs.push((input, picture));
            }
        }
        if let Some(lane) = &mut self.lane {
            let (width, height) = crate::gpu::frame_size(item);
            let limit = lane.shared().device().limits().max_texture_dimension_2d;
            if width > limit || height > limit {
                return Err(RenderError::shader(format!(
                    "a shader frame of {width}x{height} is larger than the device's {limit} pixels a side"
                )));
            }
            let target = lane.shader_target((width, height));
            let (scratch, waits) = lane.shader_scratch_and_waits();
            let (frame, signal) =
                gpu.render_for_lane(item, &inputs, target, scratch, waits).map_err(RenderError::shader)?;
            for (_, input_frame) in &inputs {
                if let RenderedFrame::GpuTexture { texture, .. } = input_frame {
                    lane.set_texture_layout(texture, crate::gpu_lane::ImageLayout::ShaderReadOnly);
                }
            }
            if let Some(sync) = signal {
                lane.push_skia_wait(sync);
            }
            return Ok(frame);
        }
        let frame = gpu.render(item, &inputs, false).map_err(RenderError::shader)?;
        if matches!(frame, RenderedFrame::Pixels(_)) {
            self.shader_readbacks += 1;
        }
        Ok(frame)
    }

    // why: a transition's from list is recorded once when it starts, so its picture holds for every frame it runs.
    fn transition_from(
        &mut self,
        list: &Arc<DisplayList>,
        width: u32,
        height: u32,
        place: Place,
        clear: scene::Rgba,
    ) -> Result<Arc<RenderedFrame>, RenderError> {
        let Some(place_key) = place.key() else {
            return self.picture(list.items(), width, height, place, clear, true).map(Arc::new);
        };
        let size = (width, height);
        let held = self.from_pictures.iter().find(|held| {
            held.size == size
                && held.place == place_key
                && held.clear == clear
                && (Arc::ptr_eq(&held.list, list) || display_list_eq(&held.list, list))
        });
        if let Some(held) = held {
            return Ok(Arc::clone(&held.frame));
        }
        let frame = Arc::new(self.picture(list.items(), width, height, place, clear, true)?);
        if self.from_pictures.len() >= FROM_PICTURES {
            self.from_pictures.pop_front();
        }
        self.from_pictures.push_back(FromPicture {
            list: Arc::clone(list),
            size,
            place: place_key,
            clear,
            frame: Arc::clone(&frame),
        });
        Ok(frame)
    }

    fn picture(
        &mut self,
        items: &[DisplayItem],
        width: u32,
        height: u32,
        place: Place,
        clear: scene::Rgba,
        kept: bool,
    ) -> Result<RenderedFrame, RenderError> {
        self.rasterised(width, height, kept, |painter, canvas| {
            canvas.clear(Color4f::from(rgba_color(clear)));
            canvas.translate((place.x, place.y));
            if place.zoom != (1.0, 1.0) {
                canvas.scale(place.zoom);
            }
            painter.draw_items(canvas, items)
        })
    }

    fn rasterised(
        &mut self,
        width: u32,
        height: u32,
        kept: bool,
        draw: impl FnOnce(&mut Self, &Canvas) -> Result<(), RenderError>,
    ) -> Result<RenderedFrame, RenderError> {
        let (w, h) = (width as i32, height as i32);
        let resident = self.lane.as_mut().map(|lane| {
            // why: a pooled texture is drawn over by the next frame, so a picture kept across frames needs its own.
            let texture = if kept { lane.new_texture((width, height)) } else { lane.shared_texture((width, height)) };
            lane.texture_surface(&texture).map(|surface| (texture, surface))
        });
        let (mut surface, texture) = match resident {
            Some(Some((texture, surface))) => (surface, Some(texture)),
            Some(None) => return Err(RenderError::surface(width, height)),
            None => (raster_n32_premul((w, h)).ok_or_else(|| RenderError::surface(width, height))?, None),
        };
        let page = self.page.take();
        let drawn = draw(self, surface.canvas());
        self.page = page;
        drawn?;
        if let Some(texture) = texture {
            if !self.lane_mut().hand_back(&mut surface, &texture) {
                return Err(RenderError::readback(width, height));
            }
            return Ok(RenderedFrame::GpuTexture { texture, width, height, premultiplied: true });
        }
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        self.shader_readbacks += 1;
        if !read_surface_rgba(&mut surface, w, h, AlphaType::Premul, &mut pixels, true) {
            return Err(RenderError::readback(width, height));
        }
        Ok(RenderedFrame::Pixels(Picture { width, height, pixels }))
    }

    fn snapshot(&mut self, canvas: &Canvas, fitted: &Fitted) -> Result<RenderedFrame, RenderError> {
        let (width, height) = picture_size(&fitted.item);
        let offset = fitted.item.overflow * fitted.item.scale;
        if !fitted.matrix.is_translate() {
            let to_device = SkMatrix::concat(&fitted.matrix, &SkMatrix::translate((-offset, -offset)));
            return self.snapshot_through(canvas, &to_device, width, height);
        }
        let corner = fitted.matrix.map_point((-offset, -offset));
        let (x0, y0) = (corner.x.round() as i32, corner.y.round() as i32);
        let base = canvas.base_layer_size();
        let (left, top) = (x0.max(0), y0.max(0));
        let (right, bottom) = ((x0 + width as i32).min(base.width), (y0 + height as i32).min(base.height));
        if self.lane.is_some() {
            return self.snapshot_on_gpu(canvas, (x0, y0), IRect::new(left, top, right, bottom), (width, height));
        }
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        self.shader_readbacks += 1;
        if right > left && bottom > top {
            let (w, h) = ((right - left) as usize, (bottom - top) as usize);
            let dst_offset = (top - y0) as usize * width as usize * 4 + (left - x0) as usize * 4;
            let info = ImageInfo::new((w as i32, h as i32), ColorType::RGBA8888, AlphaType::Premul, None);
            if !canvas.read_pixels(&info, &mut pixels[dst_offset..], width as usize * 4, (left, top)) {
                return Err(RenderError::readback(w as u32, h as u32));
            }
        }
        Ok(RenderedFrame::Pixels(Picture { width, height, pixels }))
    }

    fn snapshot_through(
        &mut self,
        canvas: &Canvas,
        to_device: &SkMatrix,
        width: u32,
        height: u32,
    ) -> Result<RenderedFrame, RenderError> {
        let base = canvas.base_layer_size();
        let (reach, _) = to_device.map_rect(SkRect::from_wh(width as f32, height as f32));
        let reach: IRect = reach.with_outset((1.0, 1.0)).round_out();
        let seen = IRect::intersect(&reach, &IRect::from_size(base));
        let behind = match (to_device.invert(), seen) {
            (Some(to_picture), Some(seen)) => {
                // SAFETY: the canvas belongs to a surface that outlives this call; the handle adds its own reference.
                let source = unsafe { canvas.surface() };
                let image = source.and_then(|mut source| source.image_snapshot_with_bounds(seen));
                Some((image.ok_or_else(|| RenderError::readback(width, height))?, seen, to_picture))
            }
            _ => None,
        };
        self.rasterised(width, height, false, |_, canvas| {
            canvas.clear(Color::TRANSPARENT);
            if let Some((image, seen, to_picture)) = &behind {
                canvas.concat(to_picture);
                let sampling = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
                canvas.draw_image_with_sampling_options(image, (seen.left, seen.top), sampling, None);
            }
            Ok(())
        })
    }

    fn snapshot_on_gpu(
        &mut self,
        canvas: &Canvas,
        (x0, y0): (i32, i32),
        inside: IRect,
        (width, height): (u32, u32),
    ) -> Result<RenderedFrame, RenderError> {
        let failed = RenderError::readback(width, height);
        let lane = self.lane_mut();
        let texture = lane.shared_texture((width, height));
        let mut target = lane.texture_surface(&texture).ok_or_else(|| RenderError::surface(width, height))?;
        target.canvas().clear(Color::TRANSPARENT);
        if !inside.is_empty() {
            // SAFETY: the canvas belongs to a surface that outlives this call; the handle adds its own reference.
            let mut source = unsafe { canvas.surface() }.ok_or_else(|| failed.clone())?;
            let image = source.image_snapshot_with_bounds(inside).ok_or_else(|| failed.clone())?;
            let mut paint = SkPaint::default();
            paint.set_blend_mode(BlendMode::Src);
            target.canvas().draw_image(&image, ((inside.left - x0) as f32, (inside.top - y0) as f32), Some(&paint));
        }
        if !lane.hand_back(&mut target, &texture) {
            return Err(failed);
        }
        Ok(RenderedFrame::GpuTexture { texture, width, height, premultiplied: true })
    }

    fn draw_frame(&mut self, canvas: &Canvas, frame: RenderedFrame, fitted: &Fitted) -> Result<(), RenderError> {
        let image = match frame {
            RenderedFrame::Pixels(picture) => {
                let info = ImageInfo::new(
                    (picture.width as i32, picture.height as i32),
                    ColorType::RGBA8888,
                    AlphaType::Premul,
                    None,
                );
                images::raster_from_data(&info, Data::new_copy(&picture.pixels), picture.width as usize * 4)
            }
            RenderedFrame::GpuTexture { texture, premultiplied, .. } => self.lane.as_mut().and_then(|lane| {
                lane.drain_skia_waits_on_canvas(canvas);
                lane.texture_image(&texture, premultiplied)
            }),
        }
        .ok_or_else(|| RenderError::shader("the GPU's frame does not wrap as an image"))?;
        canvas.save();
        if matches!(fitted.item, Cow::Owned(_)) {
            canvas.set_matrix(&M44::from(fitted.matrix));
        }
        let dst = SceneRect::new(fitted.area.left, fitted.area.top, fitted.area.width(), fitted.area.height());
        let aligned = is_exact_pixel_aligned(canvas, dst, image.width(), image.height());
        let mut paint = SkPaint::default();
        paint.set_anti_alias(!aligned);
        canvas.draw_image_rect_with_sampling_options(
            &image,
            None,
            fitted.area,
            SamplingOptions::new(if aligned { FilterMode::Nearest } else { FilterMode::Linear }, MipmapMode::None),
            &paint,
        );
        canvas.restore();
        Ok(())
    }

    fn draw_text(&mut self, canvas: &Canvas, item: &TextItem) {
        let opacity = item.opacity.clamp(0.0, 1.0);
        if opacity <= 0.0 || item.text.text.is_empty() {
            return;
        }
        let scale = if item.scale > 0.0 { item.scale } else { 1.0 };
        let layout = item.layout.downcast::<ParagraphLayout>();
        let wrap = layout.map(|layout| layout.wrap_width).unwrap_or_else(|| (item.size.width / scale).max(1.0));
        let raised = layout.map_or(&[][..], |layout| &layout.raised_attachments);
        let mut spec = ParagraphSpec::from_attributed(&item.text).with_ascents(raised);
        spec.stroke = item.outline.map(|outline| TextStroke {
            width: outline.line_width,
            color: packed(outline.color),
            join: PaintJoin::Round,
        });
        let override_color = item.color.map(packed);
        if let Some(color) = override_color {
            for run in &mut spec.runs {
                run.style.color = color;
            }
        }
        if item.fill.is_none()
            && item.outline.is_none()
            && spec.shadow.is_none_or(|shadow| shadow.color as u8 == 0)
            && spec.text.is_ascii()
            && spec.runs.iter().all(|run| {
                let text_alpha = if run.style.hidden { 0 } else { run.style.color as u8 };
                let bg_alpha = run.style.background.map_or(0, |bg| bg.color as u8);
                let deco_visible = (run.style.underline || run.style.line_through)
                    && run.style.decoration_color.map_or(text_alpha, |color| color as u8) != 0;
                text_alpha == 0 && bg_alpha == 0 && !deco_visible
            })
        {
            return;
        }
        if let Some(fill) = &item.fill {
            self.draw_text_fill(canvas, item, fill, &spec, scale, wrap);
        }
        let color_hash = text_color_hash(&spec, override_color);
        let has_backgrounds = spec.runs.iter().any(|run| run.style.background.is_some());
        canvas.save();
        if opacity < 1.0 {
            canvas.save_layer_alpha_f(None, opacity);
        }
        if let Some(entry) = self.cached_text_picture(&spec, wrap, override_color, color_hash) {
            place_text_metrics(canvas, item, &spec, scale, entry.height, entry.max_intrinsic_width);
            if has_backgrounds {
                let paragraph = self.paragraph(&spec, wrap, override_color);
                draw_text_backgrounds(canvas, paragraph, &spec);
            }
            paint_text(canvas, entry.ink, |canvas| {
                canvas.draw_picture(&entry.picture, None, None);
            });
        } else {
            let paragraph = self.paragraph(&spec, wrap, override_color);
            place_text(canvas, item, &spec, scale, paragraph);
            draw_text_backgrounds(canvas, paragraph, &spec);
            paint_paragraph(canvas, &spec, paragraph);
        }
        if opacity < 1.0 {
            canvas.restore();
        }
        canvas.restore();
    }

    fn draw_text_fill(
        &mut self,
        canvas: &Canvas,
        item: &TextItem,
        fill: &TextFill,
        spec: &ParagraphSpec,
        scale: f32,
        wrap: f32,
    ) {
        let bounds = sk_rect(fill.rect.translated(item.origin.x, item.origin.y));
        canvas.save();
        canvas.save_layer(&SaveLayerRec::default().bounds(&bounds));
        for paint in &fill.paints {
            self.draw_fill(canvas, fill.rect.translated(item.origin.x, item.origin.y), Some(fill.radii), paint);
        }
        let mut mask = SkPaint::default();
        mask.set_blend_mode(BlendMode::DstIn);
        canvas.save_layer(&SaveLayerRec::default().paint(&mask));
        let spec = spec.glyph_mask();
        let color_hash = text_color_hash(&spec, None);
        if let Some(entry) = self.cached_text_picture(&spec, wrap, None, color_hash) {
            place_text_metrics(canvas, item, &spec, scale, entry.height, entry.max_intrinsic_width);
            paint_text(canvas, entry.ink, |canvas| {
                canvas.draw_picture(&entry.picture, None, None);
            });
        } else {
            let paragraph = self.paragraph(&spec, wrap, None);
            place_text(canvas, item, &spec, scale, paragraph);
            paint_paragraph(canvas, &spec, paragraph);
        }
        canvas.restore();
        canvas.restore();
        canvas.restore();
    }

    fn cached_text_picture(
        &mut self,
        spec: &ParagraphSpec,
        wrap: f32,
        override_color: Option<u32>,
        color_hash: u64,
    ) -> Option<TextPictureEntry> {
        let key = text_shape_key(spec, wrap);
        if let Some(entry) = self.text_pictures.entries.get(&key)
            && entry.color_hash == color_hash
        {
            self.text_pictures.hits += 1;
            return Some(entry.clone());
        }
        self.text_pictures.misses += 1;
        let paragraph = self.paragraph(spec, wrap, override_color);
        let ink = spec.ink(paragraph);
        let height = paragraph.height();
        let max_intrinsic_width = paragraph.max_intrinsic_width();
        let cull = SkRect::new(-TEXT_PICTURE_CULL, -TEXT_PICTURE_CULL, TEXT_PICTURE_CULL, TEXT_PICTURE_CULL);
        let mut recorder = PictureRecorder::new();
        let rec = recorder.begin_recording(cull, false);
        paragraph.paint(rec, (0.0, 0.0));
        let picture = recorder.finish_recording_as_picture(None)?;
        let entry = TextPictureEntry { color_hash, ink, height, max_intrinsic_width, picture };
        self.text_pictures.entries.insert(key, entry.clone());
        Some(entry)
    }

    pub(crate) fn paragraph(&mut self, spec: &ParagraphSpec, wrap: f32, override_color: Option<u32>) -> &Paragraph {
        let mut hash = Fnv::new();
        spec.hash_into(&mut hash);
        hash.f32(wrap);
        match override_color {
            Some(color) => {
                hash.u8(1);
                hash.u32(color);
            }
            None => hash.u8(0),
        }
        let key = hash.finish();
        if self.paragraphs.touch(&key) {
            return self.paragraphs.peek(&key).expect("checked above");
        }
        let mut paragraph = paragraph_from_spec(&self.fonts, spec);
        paragraph.layout(wrap);
        self.paragraphs.insert(key, paragraph);
        self.paragraphs.peek(&key).expect("just inserted")
    }

    fn draw_image(&mut self, canvas: &Canvas, item: &ImageItem) {
        if item.rect.width <= 0.0 || item.rect.height <= 0.0 || item.opacity <= 0.0 {
            return;
        }
        let resident = item.pixels.as_ref().and_then(|pixels| {
            let key = pixels_key(pixels);
            if let Some((held, image)) = self.skia_resident.peek(&key)
                && held.upgrade().is_some_and(|held| Arc::ptr_eq(&held, pixels))
            {
                return Some(image.clone());
            }
            let texture = self.resident.get(&key)?;
            let lane = self.lane.as_mut()?;
            lane.drain_skia_waits_on_canvas(canvas);
            lane.texture_image(texture, pixels.premultiplied)
        });
        let image = match (&item.pixels, resident.clone()) {
            (_, Some(image)) => image,
            (Some(pixels), None) => match pixel_image(pixels) {
                Some(image) => image,
                None => {
                    self.skipped += 1;
                    return;
                }
            },
            (None, None) => match self.image_asset(&item.key, item.data.as_deref()) {
                Ok(Asset::Svg(svg)) => {
                    self.draw_svg(canvas, item, &svg);
                    return;
                }
                Ok(Asset::Raster(image)) => image,
                Err(_error) => {
                    self.skipped += 1;
                    return;
                }
            },
        };
        let natural = item.natural_size.unwrap_or(scene::Size::new(image.width() as f32, image.height() as f32));
        let target = fitted(item, natural);
        let minified = target.width < image.width() as f32 || target.height < image.height() as f32;
        let (image, mipmap) = match (&item.pixels, &mut self.lane) {
            _ if resident.is_some() => (image, if minified { MipmapMode::Linear } else { MipmapMode::None }),
            (Some(pixels), Some(lane)) => match lane.texture(pixels, minified, || Some(image)) {
                Some(texture) => (texture, if minified { MipmapMode::Linear } else { MipmapMode::None }),
                None => {
                    self.skipped += 1;
                    return;
                }
            },
            _ => match (item.pixels.is_some() && minified).then(|| image.with_default_mipmaps()).flatten() {
                Some(mipped) => (mipped, MipmapMode::Linear),
                None => (image, MipmapMode::None),
            },
        };
        canvas.save();
        clip_rrect(canvas, item.rect, item.radii);
        let aligned = is_exact_pixel_aligned(canvas, target, image.width(), image.height());
        let filter = if (item.pixelated && !minified) || aligned { FilterMode::Nearest } else { FilterMode::Linear };
        let mut paint = SkPaint::default();
        paint.set_anti_alias(!aligned);
        paint.set_alpha_f(item.opacity.clamp(0.0, 1.0));
        if let Some(tint) = item.tint
            && let Some(filter) = color_filters::blend(rgba_color(tint), BlendMode::SrcIn)
        {
            paint.set_color_filter(filter);
        }
        if item.blur > 0.01 {
            paint.set_image_filter(image_filters::blur((item.blur, item.blur), None, None, None));
        }
        canvas.draw_image_rect_with_sampling_options(
            &image,
            None,
            sk_rect(target),
            SamplingOptions::new(filter, mipmap),
            &paint,
        );
        canvas.restore();
    }

    fn draw_svg(&mut self, canvas: &Canvas, item: &ImageItem, svg: &SvgImage) {
        let natural =
            item.natural_size.unwrap_or(scene::Size::new(svg.width * self.pixel_ratio, svg.height * self.pixel_ratio));
        let target = fitted(item, natural);
        let base = SkMatrix::new_all(
            target.width / svg.width,
            0.0,
            target.x,
            0.0,
            target.height / svg.height,
            target.y,
            0.0,
            0.0,
            1.0,
        );
        let root = canvas.local_to_device_as_3x3();
        canvas.save();
        clip_rrect(canvas, item.rect, item.radii);
        let mut paint = SkPaint::default();
        paint.set_alpha_f(item.opacity.clamp(0.0, 1.0));
        if let Some(tint) = item.tint
            && let Some(filter) = color_filters::blend(rgba_color(tint), BlendMode::SrcIn)
        {
            paint.set_color_filter(filter);
        }
        if item.blur > 0.01 {
            paint.set_image_filter(image_filters::blur((item.blur, item.blur), None, None, None));
        }
        let layered = item.opacity < 1.0 || item.tint.is_some() || item.blur > 0.01;
        if layered {
            save_layer(canvas, &paint, None);
        }
        canvas::draw_svg_content(self, canvas, svg, root, base, self.pixel_ratio);
        if layered {
            canvas.restore();
        }
        canvas.restore();
    }

    pub(crate) fn svg_dom(&mut self, bytes: &Arc<[u8]>, width: f32, height: f32) -> Option<skia_safe::svg::Dom> {
        let key = (Arc::as_ptr(bytes) as *const u8 as usize, self.font_version);
        if let Some((held, dom)) = self.svg_doms.get(&key)
            && held.upgrade().is_some_and(|alive| Arc::ptr_eq(&alive, bytes))
        {
            return Some(dom.clone());
        }
        let named = name_font_in_svg(bytes, self.fonts.emoji_family());
        let mut dom = canvas::load_svg(&named, self.fonts.svg_font_mgr_for(bytes))?;
        dom.set_container_size((width, height));
        if self.svg_doms.len() >= SVG_DOM_CACHE_LIMIT {
            self.svg_doms.retain(|_, (held, _)| held.strong_count() > 0);
            if self.svg_doms.len() >= SVG_DOM_CACHE_LIMIT {
                self.svg_doms.clear();
            }
        }
        self.svg_doms.insert(key, (Arc::downgrade(bytes), dom.clone()));
        Some(dom)
    }

    pub(crate) fn skip(&mut self) {
        self.skipped += 1;
    }

    pub fn image_path(&self, key: &str) -> Result<PathBuf, String> {
        let path = Path::new(key);
        if path.is_absolute() {
            return Ok(path.to_path_buf());
        }
        let lower = key.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Err("http(s) images are not supported in v1: bundle the file and use `asset:/…`".to_string());
        }
        if let Some(rest) = scheme_rest(key, "asset:") {
            let root = self
                .asset_root
                .as_deref()
                .ok_or_else(|| "`asset:/…` needs an asset root: call Painter::set_asset_root".to_string())?;
            let rest = rest.strip_prefix("//").unwrap_or(rest);
            let rest = rest.trim_start_matches('/');
            return Ok(match self.asset_files.get(rest) {
                Some(file) => file.clone(),
                None => root.join(rest),
            });
        }
        if let Some(rest) = scheme_rest(key, "file:") {
            let rest = rest.strip_prefix("//").unwrap_or(rest);
            let path = Path::new(rest);
            return Ok(match self.asset_root.as_deref() {
                Some(root) if path.is_relative() => root.join(path),
                _ => path.to_path_buf(),
            });
        }
        if let Some((scheme, _)) = key.split_once(':')
            && scheme.len() > 1
            && !scheme.contains('/')
            && !scheme.contains('\\')
        {
            return Err(format!(
                "`{scheme}:` image keys are not supported in v1: pass the bytes in `data`, or use `asset:/…`, `file:` or a path"
            ));
        }
        Ok(match self.asset_root.as_deref() {
            Some(root) => root.join(path),
            None => path.to_path_buf(),
        })
    }

    pub(crate) fn image_asset(&mut self, key: &Arc<str>, data: Option<&[u8]>) -> Result<Asset, RenderError> {
        if let Some(message) = self.failed_images.get(key.as_ref()) {
            return Err(RenderError::image_decode(key, message.clone()));
        }
        match self.store.get_or_make(Key::Image(key.clone()), || self.load(key, data)) {
            Ok(asset) => Ok(asset),
            Err(message) => {
                self.failed_images.insert(key.clone(), message.clone());
                Err(RenderError::image_decode(key, message))
            }
        }
    }

    fn load(&self, key: &Arc<str>, data: Option<&[u8]>) -> Result<Asset, String> {
        let bytes: Cow<'_, [u8]> = match data {
            Some(bytes) => Cow::Borrowed(bytes),
            None => {
                let path = self.image_path(key)?;
                let bytes = std::fs::read(&path).map_err(|error| {
                    format!(
                        "cannot read {}: {error}; import the file, or write its path from the nsh.json folder after asset:/",
                        path.display()
                    )
                })?;
                Cow::Owned(bytes)
            }
        };
        if bytes.starts_with(&[0x1f, 0x8b]) || nsh_core::svg::sniff(&bytes) {
            let svg = canvas::svg_image(&bytes)?;
            if svg.animated && !key.starts_with(crate::MOVED_SVG) {
                self.store.note_still_svg(key, "an animated SVG on a <Canvas>");
            }
            return Ok(Asset::Svg(Arc::new(svg)));
        }
        decode_srgb(&bytes)?
            .make_raster_image(None::<&mut skia_safe::gpu::DirectContext>, skia_safe::image::CachingHint::Disallow)
            .map(Asset::Raster)
            .ok_or_else(|| format!("{} bytes are not a decodable image", bytes.len()))
    }

    fn draw_shadow(&mut self, canvas: &Canvas, shadow: &scene::Shadow, after: &[DisplayItem]) {
        if shadow.color.a == 0 {
            return;
        }
        let sigma = (shadow.blur * 0.5).max(0.0);
        if shadow.inset {
            draw_inset_shadow(canvas, shadow, sigma);
            return;
        }
        let shape = shadow.rect.translated(shadow.offset_x, shadow.offset_y).inset(-shadow.spread);
        if shape.width <= 0.0 || shape.height <= 0.0 {
            return;
        }
        let punch = shadow_punchout(canvas, shadow, after);
        if let Some((inner, inner_radii)) = punch {
            canvas.save();
            clip_rounded(canvas, inner, inner_radii, ClipOp::Difference);
        }
        let pad = mask_pad(sigma);
        if (shape.width + pad * 2.0) * (shape.height + pad * 2.0) > MAX_MASK_PIXELS {
            draw_rounded(canvas, shape, shadow.radii, &shadow_paint(rgba_color(shadow.color), sigma));
            if punch.is_some() {
                canvas.restore();
            }
            return;
        }
        let Some(mask) = self.shadow_mask(shape, shadow.radii, sigma, pad) else {
            self.skipped += 1;
            if punch.is_some() {
                canvas.restore();
            }
            return;
        };
        let target = SceneRect::new(shape.x - pad, shape.y - pad, mask.width() as f32, mask.height() as f32);
        let aligned = is_exact_pixel_aligned(canvas, target, mask.width(), mask.height());
        let mut paint = SkPaint::default();
        paint.set_anti_alias(!aligned);
        if let Some(filter) = color_filters::blend(rgba_color(shadow.color), BlendMode::SrcIn) {
            paint.set_color_filter(filter);
        }
        canvas.draw_image_rect_with_sampling_options(
            &mask,
            None,
            sk_rect(target),
            SamplingOptions::new(if aligned { FilterMode::Nearest } else { FilterMode::Linear }, MipmapMode::None),
            &paint,
        );
        if punch.is_some() {
            canvas.restore();
        }
    }

    fn shadow_mask(&mut self, shape: SceneRect, radii: scene::Radii, sigma: f32, pad: f32) -> Option<Image> {
        let width = shape.width.round().max(1.0) as i32;
        let height = shape.height.round().max(1.0) as i32;
        let mut hash = Fnv::new();
        hash.u32(width as u32);
        hash.u32(height as u32);
        hash_radii(&mut hash, radii);
        hash.f32(sigma);
        let key = hash.finish();
        match self.store.get_or_make(Key::Mask(key), || {
            shadow_mask_image(width, height, radii, sigma, pad)
                .map(Asset::Raster)
                .ok_or_else(|| "a shadow mask has no surface".to_string())
        }) {
            Ok(Asset::Raster(image)) => Some(image),
            Ok(Asset::Svg(_)) | Err(_) => None,
        }
    }
}

fn paint_paragraph(canvas: &Canvas, spec: &ParagraphSpec, paragraph: &Paragraph) {
    if canvas.direct_context().is_some() && canvas.local_to_device_as_3x3().has_perspective() {
        paint_text(canvas, spec.ink(paragraph), |canvas| paragraph.paint(canvas, (0.0, 0.0)));
    } else {
        paragraph.paint(canvas, (0.0, 0.0));
    }
}

fn is_exact_pixel_aligned(canvas: &Canvas, dst: SceneRect, src_width: i32, src_height: i32) -> bool {
    if dst.width != src_width as f32 || dst.height != src_height as f32 {
        return false;
    }
    if !dst.x.is_finite() || !dst.y.is_finite() || dst.x.fract() != 0.0 || dst.y.fract() != 0.0 {
        return false;
    }
    let matrix = canvas.local_to_device_as_3x3();
    if !matrix.is_translate() {
        return false;
    }
    let (tx, ty) = (matrix.translate_x(), matrix.translate_y());
    tx.is_finite() && ty.is_finite() && tx.fract() == 0.0 && ty.fract() == 0.0
}

fn opaque_card_rect(item: &DisplayItem) -> Option<(SceneRect, scene::Radii)> {
    match item {
        DisplayItem::FillRect { rect, paint: Fill::Solid(color) } if color.a == 255 => {
            Some((*rect, scene::Radii::default()))
        }
        DisplayItem::FillRRect(fill) if matches!(fill.paint, Fill::Solid(color) if color.a == 255) => {
            Some((fill.rect, fill.radii))
        }
        _ => None,
    }
}

fn shadow_punchout(
    canvas: &Canvas,
    shadow: &scene::Shadow,
    after: &[DisplayItem],
) -> Option<(SceneRect, scene::Radii)> {
    if shadow.inset {
        return None;
    }
    let next = after.iter().find(|item| !matches!(item, DisplayItem::BoxShadow(_)))?;
    let (card_rect, card_radii) = opaque_card_rect(next)?;
    if card_rect != shadow.rect || card_radii != shadow.radii {
        return None;
    }
    let matrix = canvas.local_to_device_as_3x3();
    let sx = matrix.scale_x().hypot(matrix.skew_y()).abs();
    let sy = matrix.scale_y().hypot(matrix.skew_x()).abs();
    let min_scale = sx.min(sy);
    if !min_scale.is_finite() || min_scale <= 0.0 || matrix.has_perspective() {
        return None;
    }
    let margin = (1.5 / min_scale).max(1.5);
    let inner = card_rect.inset(margin);
    if inner.width <= 0.0 || inner.height <= 0.0 {
        return None;
    }
    let inner_radii = card_radii.map(|radius| (radius - margin).max(0.0));
    Some((inner, inner_radii))
}

fn shadow_paint(color: Color, sigma: f32) -> SkPaint {
    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    paint.set_color(color);
    if sigma > 0.01 {
        paint.set_mask_filter(MaskFilter::blur(skia_safe::BlurStyle::Normal, sigma, None));
    }
    paint
}

fn shadow_mask_image(width: i32, height: i32, radii: scene::Radii, sigma: f32, pad: f32) -> Option<Image> {
    let pad_px = pad as i32;
    let size = (width + pad_px * 2, height + pad_px * 2);
    let mut surface =
        skia_safe::surfaces::raster(&ImageInfo::new_a8(size), None, None).or_else(|| raster_n32_premul(size))?;
    {
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        let paint = shadow_paint(Color::WHITE, sigma);
        draw_rounded(canvas, SceneRect::new(pad, pad, width as f32, height as f32), radii, &paint);
    }
    surface.make_temporary_image().or_else(|| Some(surface.image_snapshot()))
}

fn frame_bytes(list: &DisplayList, out: &[u8]) -> Result<(i32, i32), RenderError> {
    let width = list.size().width.round().max(1.0) as i32;
    let height = list.size().height.round().max(1.0) as i32;
    let bytes = u64::from(width as u32).checked_mul(u64::from(height as u32)).and_then(|px| px.checked_mul(4));
    let expected = match bytes.and_then(|bytes| usize::try_from(bytes).ok()) {
        Some(expected) => expected,
        None => return Err(RenderError::frame_too_large(width as u32, height as u32)),
    };
    if out.len() != expected {
        return Err(RenderError::frame_size(expected, out.len()));
    }
    Ok((width, height))
}

#[cfg(target_os = "macos")]
fn has_dense_canvas(list: &DisplayList) -> bool {
    // why: concurrent Skia Ganesh Metal DirectContext path-drawing on dense canvases exhibits 1-LSB driver non-determinism across workers.
    const DENSE_CANVAS_OPS: usize = 1024;
    let mut ops = 0usize;
    list.visit(&mut |item| {
        if let DisplayItem::Canvas(canvas) = item {
            ops = ops.saturating_add(canvas.drawing.ops.len());
        }
    });
    ops >= DENSE_CANVAS_OPS
}

fn read_surface_rgba(
    surface: &mut Surface,
    width: i32,
    height: i32,
    alpha: AlphaType,
    out: &mut [u8],
    try_peek: bool,
) -> bool {
    if try_peek
        && let Some(pixmap) = surface.peek_pixels()
        && copy_pixmap_rgba(&pixmap, width, height, alpha, out)
    {
        return true;
    }
    let info = ImageInfo::new((width, height), ColorType::RGBA8888, alpha, None);
    surface.read_pixels(&info, out, width as usize * 4, (0, 0))
}

fn copy_pixmap_rgba(pixmap: &skia_safe::Pixmap, width: i32, height: i32, alpha: AlphaType, out: &mut [u8]) -> bool {
    if pixmap.width() != width
        || pixmap.height() != height
        || pixmap.color_type() != ColorType::RGBA8888
        || pixmap.alpha_type() != alpha
    {
        return false;
    }
    let Some(src) = pixmap.bytes() else {
        return false;
    };
    let row_bytes = width as usize * 4;
    let rows = height as usize;
    let total_bytes = row_bytes * rows;
    if out.len() < total_bytes {
        return false;
    }
    let src_row_bytes = pixmap.row_bytes();
    if src_row_bytes == row_bytes {
        if src.len() < total_bytes {
            return false;
        }
        out[..total_bytes].copy_from_slice(&src[..total_bytes]);
        return true;
    }
    if src_row_bytes < row_bytes || rows == 0 || src.len() < (rows - 1) * src_row_bytes + row_bytes {
        return false;
    }
    for y in 0..rows {
        let s = y * src_row_bytes;
        let d = y * row_bytes;
        out[d..d + row_bytes].copy_from_slice(&src[s..s + row_bytes]);
    }
    true
}

fn at_device_scale<'a>(canvas: &Canvas, item: &'a scene::ShaderItem) -> Fitted<'a> {
    let matrix = canvas.local_to_device_as_3x3();
    let grown = (item.size.width + 2.0 * item.overflow, item.size.height + 2.0 * item.overflow);
    let reach = item.overflow * item.scale;
    let plain = Fitted {
        item: Cow::Borrowed(item),
        matrix,
        place: Place { x: reach, y: reach, zoom: (1.0, 1.0) },
        area: SkRect::from_xywh(-reach, -reach, grown.0 * item.scale, grown.1 * item.scale),
    };
    if matrix.is_translate()
        || matrix.has_perspective()
        || !(item.shader.inputs().contains(ShaderInput::Backdrop) || item.shader.source().contains(LEAVING_TRANSITION))
    {
        return plain;
    }
    let growth = (matrix.scale_x() * matrix.scale_y() - matrix.skew_x() * matrix.skew_y()).abs().sqrt();
    let largest = MAX_SIDE as f32 / (grown.0.max(grown.1) * item.scale);
    let zoom = growth.min(largest.max(1.0));
    let scale = item.scale * zoom;
    let width = (grown.0 * scale).round().max(0.0) as u32;
    let height = (grown.1 * scale).round().max(0.0) as u32;
    if !zoom.is_finite() || width == 0 || height == 0 {
        return plain;
    }
    let scaled = scene::ShaderItem { scale, ..item.clone() };
    let reach = item.overflow * scaled.scale;
    let mut unit = matrix;
    unit.pre_scale((1.0 / zoom, 1.0 / zoom), None);
    let off = [unit.scale_x() - 1.0, unit.scale_y() - 1.0, unit.skew_x(), unit.skew_y()];
    if off.iter().all(|value| value.abs() < UPRIGHT) {
        let corner = (unit.translate_x() - reach, unit.translate_y() - reach);
        unit = SkMatrix::translate((corner.0.round() + reach, corner.1.round() + reach));
    }
    let stretch = (width as f32 / grown.0, height as f32 / grown.1);
    Fitted {
        item: Cow::Owned(scaled),
        matrix: unit,
        place: Place {
            x: item.overflow * stretch.0,
            y: item.overflow * stretch.1,
            zoom: (stretch.0 / item.scale, stretch.1 / item.scale),
        },
        area: SkRect::from_xywh(-reach, -reach, width as f32, height as f32),
    }
}

fn save_layer(canvas: &Canvas, paint: &SkPaint, bounds: Option<SkRect>) {
    match bounds {
        Some(bounds) => canvas.save_layer(&SaveLayerRec::default().bounds(&bounds).paint(paint)),
        None => canvas.save_layer(&SaveLayerRec::default().paint(paint)),
    };
}

fn raise_cache_limits() {
    CACHE_LIMITS.call_once(|| {
        skia_safe::graphics::set_font_cache_limit(FONT_CACHE_BYTES);
        skia_safe::graphics::set_resource_cache_total_bytes_limit(RESOURCE_CACHE_BYTES);
    });
}

fn pixels_key(pixels: &Arc<Pixels>) -> usize {
    Arc::as_ptr(pixels) as usize
}

pub(crate) fn pixel_image(pixels: &Pixels) -> Option<Image> {
    let row_bytes = pixels.width as usize * 4;
    let bytes = pixels.rgba.load().ok()?;
    if pixels.width == 0 || pixels.height == 0 || bytes.len() != row_bytes * pixels.height as usize {
        return None;
    }
    let alpha = if pixels.premultiplied { AlphaType::Premul } else { AlphaType::Unpremul };
    let info = ImageInfo::new((pixels.width as i32, pixels.height as i32), ColorType::RGBA8888, alpha, None);
    // why: Skia keeps the data owner alive as long as the data, so the bytes are shared, not copied.
    images::raster_from_data(&info, Data::new_with_owner(SharedBytes(Arc::clone(bytes))), row_bytes)
}

struct SharedBytes(Arc<Vec<u8>>);

impl AsRef<[u8]> for SharedBytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

fn fitted(item: &ImageItem, natural: scene::Size) -> SceneRect {
    let (natural_w, natural_h) = (natural.width.max(0.0001), natural.height.max(0.0001));
    let (width, height) = match item.fit {
        ImageFit::Stretch => (item.rect.width, item.rect.height),
        ImageFit::Cover => {
            let scale = (item.rect.width / natural_w).max(item.rect.height / natural_h);
            (natural_w * scale, natural_h * scale)
        }
        ImageFit::Contain => {
            let scale = (item.rect.width / natural_w).min(item.rect.height / natural_h);
            (natural_w * scale, natural_h * scale)
        }
        ImageFit::Center => (natural.width, natural.height),
        ImageFit::ScaleDown => {
            let scale = (item.rect.width / natural_w).min(item.rect.height / natural_h).min(1.0);
            (natural_w * scale, natural_h * scale)
        }
    };
    let x = item.rect.x + item.position_x.resolve(item.rect.width - width);
    let y = item.rect.y + item.position_y.resolve(item.rect.height - height);
    SceneRect::new(x, y, width, height)
}

fn draw_inset_shadow(canvas: &Canvas, shadow: &scene::Shadow, sigma: f32) {
    let rect = shadow.rect;
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    canvas.save();
    clip_rrect(canvas, rect, shadow.radii);
    let grow = sigma * 3.0 + shadow.offset_x.abs() + shadow.offset_y.abs() + 32.0;
    let hole = rect.translated(shadow.offset_x, shadow.offset_y).inset(shadow.spread);
    let mut shrink = [shadow.spread; 4];
    shrink[0] += shadow.offset_x.max(0.0) + shadow.offset_y.max(0.0);
    shrink[1] += (-shadow.offset_x).max(0.0) + shadow.offset_y.max(0.0);
    shrink[2] += (-shadow.offset_x).max(0.0) + (-shadow.offset_y).max(0.0);
    shrink[3] += shadow.offset_x.max(0.0) + (-shadow.offset_y).max(0.0);
    let hole_radii = scene::Radii {
        top_left: (shadow.radii.top_left - shrink[0]).max(0.0),
        top_right: (shadow.radii.top_right - shrink[1]).max(0.0),
        bottom_right: (shadow.radii.bottom_right - shrink[2]).max(0.0),
        bottom_left: (shadow.radii.bottom_left - shrink[3]).max(0.0),
        continuous: shadow.radii.continuous,
    };
    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    paint.set_color(rgba_color(shadow.color));
    if sigma > 0.01 {
        paint.set_mask_filter(MaskFilter::blur(skia_safe::BlurStyle::Normal, sigma, None));
    }
    let outer = sk_rect(rect.inset(-grow));
    if !shadow.radii.continuous && hole.width > 0.0 && hole.height > 0.0 {
        canvas.draw_drrect(RRect::new_rect(outer), rrect(sk_rect(hole), hole_radii), &paint);
    } else if !shadow.radii.continuous {
        canvas.draw_rect(outer, &paint);
    } else {
        let path = with_scratch_path(PathFillType::EvenOdd, |builder| {
            builder.set_is_volatile(true);
            builder.add_rect(outer, None, None);
            if hole.width > 0.0 && hole.height > 0.0 {
                add_rounded(builder, hole, hole_radii);
            }
            builder.detach()
        });
        canvas.draw_path(&path, &paint);
    }
    canvas.restore();
}

fn stroke_rrect(canvas: &Canvas, rect: SceneRect, radii: scene::Radii, stroke: &BorderStroke) {
    if stroke.is_empty() {
        return;
    }
    if stroke.is_uniform() {
        let width = stroke.widths[0];
        if width <= 0.0 {
            return;
        }
        let inset = width * 0.5;
        let inner = rect.inset(inset);
        if inner.width <= 0.0 || inner.height <= 0.0 {
            return;
        }
        let mut paint = SkPaint::default();
        paint.set_anti_alias(true);
        paint.set_style(PaintStyle::Stroke);
        paint.set_stroke_width(width);
        paint.set_color(rgba_color(stroke.colors[0]));
        if radii.continuous && stroke.style == scene::BorderStyle::Solid {
            // why: a stroke of the inset superellipse drifts off the fill's edge, so the ring is cut from both outlines.
            let hole = rect.inset(width);
            let path = with_scratch_path(PathFillType::EvenOdd, |ring| {
                ring.set_is_volatile(true);
                add_rounded(ring, rect, radii);
                if hole.width > 0.0 && hole.height > 0.0 {
                    add_rounded(ring, hole, radii.map(|radius| (radius - width).max(0.0)));
                }
                ring.detach()
            });
            paint.set_style(PaintStyle::Fill);
            canvas.draw_path(&path, &paint);
            return;
        }
        apply_border_style(&mut paint, stroke.style, width);
        draw_rounded(canvas, inner, radii.map(|radius| (radius - inset).max(0.0)), &paint);
        return;
    }
    let [top, right, bottom, left] = stroke.widths;
    let inner = rect.inset_edges(stroke.widths);
    let inner_radii = scene::Radii {
        top_left: (radii.top_left - top.max(left)).max(0.0),
        top_right: (radii.top_right - top.max(right)).max(0.0),
        bottom_right: (radii.bottom_right - bottom.max(right)).max(0.0),
        bottom_left: (radii.bottom_left - bottom.max(left)).max(0.0),
        continuous: radii.continuous,
    };
    canvas.save();
    clip_rrect(canvas, rect, radii);
    if inner.width > 0.0 && inner.height > 0.0 {
        clip_rounded(canvas, inner, inner_radii, ClipOp::Difference);
    }
    let sides = [
        (SceneRect::new(rect.x, rect.y, rect.width, top), stroke.colors[0]),
        (SceneRect::new(rect.x + rect.width - right, rect.y, right, rect.height), stroke.colors[1]),
        (SceneRect::new(rect.x, rect.y + rect.height - bottom, rect.width, bottom), stroke.colors[2]),
        (SceneRect::new(rect.x, rect.y, left, rect.height), stroke.colors[3]),
    ];
    for (side, color) in sides {
        if side.width <= 0.0 || side.height <= 0.0 || color.a == 0 {
            continue;
        }
        let mut paint = SkPaint::default();
        paint.set_anti_alias(true);
        paint.set_color(rgba_color(color));
        canvas.draw_rect(sk_rect(side), &paint);
    }
    canvas.restore();
}

fn apply_border_style(paint: &mut SkPaint, style: scene::BorderStyle, width: f32) {
    use skia_safe::PathEffect;
    match style {
        scene::BorderStyle::Solid => {}
        scene::BorderStyle::Dashed => {
            paint.set_path_effect(PathEffect::dash(&[width * 3.0, width * 2.0], 0.0));
        }
        scene::BorderStyle::Dotted => {
            paint.set_stroke_cap(skia_safe::PaintCap::Round);
            paint.set_path_effect(PathEffect::dash(&[0.0, width * 2.0], 0.0));
        }
    }
}

fn fill_paint(fill: &Fill) -> Option<SkPaint> {
    let mut paint = SkPaint::default();
    paint.set_anti_alias(true);
    match fill {
        Fill::Solid(color) => {
            if color.a == 0 {
                return None;
            }
            paint.set_color(rgba_color(*color));
        }
        Fill::Linear(gradient) => {
            let dx = gradient.end.x - gradient.start.x;
            let dy = gradient.end.y - gradient.start.y;
            if dx.hypot(dy) < 0.001 {
                // why: CSS draws a zero-length linear gradient as its last stop.
                let color = last_stop(&gradient.stops)?;
                paint.set_color(rgba_color(color));
                return Some(paint);
            }
            let (colors, positions) = gradient_colors(&gradient.stops, gradient.repeat);
            let spec = Gradient::new(
                GradientColors::new(&colors, Some(&positions), tile_mode(gradient.repeat), None),
                css_interpolation(),
            );
            let (start, end) = match gradient.repeat {
                Some((first, last)) => {
                    (along(gradient.start, gradient.end, first), along(gradient.start, gradient.end, last))
                }
                None => (gradient.start, gradient.end),
            };
            let shader = shaders::linear_gradient((sk_point(start), sk_point(end)), &spec, None)?;
            paint.set_shader(shader);
        }
        Fill::Radial(gradient) => {
            if gradient.radius_x <= 0.0 || gradient.radius_y <= 0.0 {
                let color = last_stop(&gradient.stops)?;
                paint.set_color(rgba_color(color));
                return Some(paint);
            }
            let rx = gradient.radius_x;
            let ry = gradient.radius_y;
            let (colors, positions) = gradient_colors(&gradient.stops, gradient.repeat);
            let spec = Gradient::new(
                GradientColors::new(&colors, Some(&positions), tile_mode(gradient.repeat), None),
                css_interpolation(),
            );
            let matrix = SkMatrix::new_all(rx, 0.0, gradient.center.x, 0.0, ry, gradient.center.y, 0.0, 0.0, 1.0);
            let shader = match gradient.repeat {
                Some((first, last)) => {
                    // why: Skia refuses a negative radius, so the span moves up by whole periods of the repeating pattern.
                    let period = last - first;
                    let shift = (-first / period).ceil().max(0.0) * period;
                    shaders::two_point_conical_gradient(
                        (SkPoint::new(0.0, 0.0), first + shift),
                        (SkPoint::new(0.0, 0.0), last + shift),
                        &spec,
                        Some(&matrix),
                    )?
                }
                None => shaders::radial_gradient((SkPoint::new(0.0, 0.0), 1.0), &spec, Some(&matrix))?,
            };
            paint.set_shader(shader);
        }
        Fill::Conic(gradient) => {
            let (colors, positions) = gradient_colors(&gradient.stops, gradient.repeat);
            let spec = Gradient::new(
                GradientColors::new(&colors, Some(&positions), tile_mode(gradient.repeat), None),
                css_interpolation(),
            );
            // why: Skia sweep angles are degrees clockwise from 3 o'clock; CSS uses radians from 12 o'clock.
            let start = (gradient.start_angle - FRAC_PI_2).to_degrees();
            // why: Skia's sweep clamps past its own angles, so conic_rotation turns a full sweep to start at from.
            let (first, last) = gradient.repeat.unwrap_or((0.0, 1.0));
            let rotation = conic_rotation(gradient.center.x, gradient.center.y, start + first * 360.0);
            let sweep = (0.0, (last - first) * 360.0);
            let shader = shaders::sweep_gradient(sk_point(gradient.center), sweep, &spec, Some(&rotation))?;
            paint.set_shader(shader);
        }
    }
    Some(paint)
}

pub(crate) fn conic_rotation(cx: f32, cy: f32, origin: f32) -> SkMatrix {
    let (s, c) = origin.to_radians().sin_cos();
    SkMatrix::new_all(c, -s, cx - c * cx + s * cy, s, c, cy - s * cx - c * cy, 0.0, 0.0, 1.0)
}

fn last_stop(stops: &[scene::GradientStop]) -> Option<scene::Rgba> {
    // why: CSS paints a degenerate gradient as its last stop, transparent or not.
    stops.last().map(|stop| stop.color)
}

pub(crate) fn gradient_colors(stops: &[scene::GradientStop], repeat: Option<(f32, f32)>) -> (Vec<Color4f>, Vec<f32>) {
    let placed: Vec<(f32, scene::Rgba)> = match repeat {
        Some((first, last)) => {
            stops.iter().map(|stop| (((stop.offset - first) / (last - first)).clamp(0.0, 1.0), stop.color)).collect()
        }
        None => visible_stops(stops),
    };
    let mut colors: Vec<Color4f> = placed.iter().map(|(_, color)| Color4f::from(rgba_color(*color))).collect();
    let mut positions: Vec<f32> = placed.iter().map(|(offset, _)| *offset).collect();
    if colors.is_empty() {
        colors.push(Color4f::from(Color::TRANSPARENT));
        positions.push(0.0);
    }
    if colors.len() == 1 {
        colors.push(colors[0]);
        positions.push(1.0);
    }
    for index in 1..positions.len() {
        if positions[index] < positions[index - 1] {
            positions[index] = positions[index - 1];
        }
    }
    (colors, positions)
}

// why: CSS draws the colors at the ends by interpolating the stops around them, so stops outside [0, 1] still count.
fn visible_stops(stops: &[scene::GradientStop]) -> Vec<(f32, scene::Rgba)> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(stops.len() + 2);
    if first.offset < 0.0 {
        out.push((0.0, color_at(stops, 0.0)));
    }
    out.extend(stops.iter().filter(|stop| (0.0..=1.0).contains(&stop.offset)).map(|stop| (stop.offset, stop.color)));
    if last.offset > 1.0 && out.last().is_none_or(|&(offset, _)| offset < 1.0) {
        out.push((1.0, color_at(stops, 1.0)));
    }
    out
}

// why: CSS interpolates gradient stops premultiplied (css-images-3).
fn color_at(stops: &[scene::GradientStop], t: f32) -> scene::Rgba {
    match stops.iter().rposition(|stop| stop.offset <= t) {
        None => stops[0].color,
        Some(i) if i + 1 == stops.len() => stops[i].color,
        Some(i) => {
            let (a, b) = (stops[i], stops[i + 1]);
            let f = (t - a.offset) / (b.offset - a.offset);
            let (ca, cb) = (a.color, b.color);
            let (aa, ab) = (f32::from(ca.a) / 255.0, f32::from(cb.a) / 255.0);
            let alpha = aa + (ab - aa) * f;
            let channel = |x: u8, y: u8| {
                let (px, py) = (f32::from(x) * aa, f32::from(y) * ab);
                px + (py - px) * f
            };
            if alpha <= 0.0 {
                return scene::Rgba::TRANSPARENT;
            }
            let unpremultiply = |p: f32| (p / alpha).round().clamp(0.0, 255.0) as u8;
            scene::Rgba::new(
                unpremultiply(channel(ca.r, cb.r)),
                unpremultiply(channel(ca.g, cb.g)),
                unpremultiply(channel(ca.b, cb.b)),
                (alpha * 255.0).round().clamp(0.0, 255.0) as u8,
            )
        }
    }
}

fn tile_mode(repeat: Option<(f32, f32)>) -> TileMode {
    if repeat.is_some() { TileMode::Repeat } else { TileMode::Clamp }
}

fn along(from: scene::Point, to: scene::Point, t: f32) -> scene::Point {
    scene::Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
}

fn reads_outgoing(item: &scene::ShaderItem) -> bool {
    item.shader.inputs().contains(ShaderInput::Backdrop) && item.shader.source().contains(OUTGOING_SCENE)
}

fn transition_group(group: &DisplayItem, after: &[DisplayItem]) -> Option<usize> {
    match group {
        DisplayItem::SaveLayerAlpha { alpha } if *alpha < 1.0 => {}
        DisplayItem::SaveLayerFilter { .. } | DisplayItem::SaveLayerBlend { .. } => {}
        _ => return None,
    }
    let mut depth = 0usize;
    let mut found = false;
    let mut index = 0;
    while let Some(item) = after.get(index) {
        match item {
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. } => depth += 1,
            DisplayItem::Restore if depth == 0 => return found.then_some(index),
            DisplayItem::Restore => depth -= 1,
            DisplayItem::SaveLayerShader { .. } => index += layer_end(&after[index + 1..])? + 1,
            DisplayItem::ShaderBackdrop { item } => found |= reads_outgoing(item),
            _ => {}
        }
        index += 1;
    }
    None
}

fn layer_end(items: &[DisplayItem]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, item) in items.iter().enumerate() {
        match item {
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. }
            | DisplayItem::SaveLayerShader { .. } => depth += 1,
            DisplayItem::Restore => depth = depth.checked_sub(1)?,
            DisplayItem::RestoreLayer => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn filter_chain(filters: &[LayerFilter], tile: Option<TileMode>) -> Option<skia_safe::ImageFilter> {
    let mut image: Option<skia_safe::ImageFilter> = None;
    let mut pending_color: Option<skia_safe::ColorFilter> = None;
    let flush_color = |image: &mut Option<skia_safe::ImageFilter>, pending: &mut Option<skia_safe::ColorFilter>| {
        if let Some(cf) = pending.take() {
            *image = image_filters::color_filter(cf, image.take(), None);
        }
    };
    for filter in filters {
        match *filter {
            LayerFilter::ColorMatrix(matrix) => {
                let cf = color_filters::matrix_row_major(&matrix, None);
                pending_color = match pending_color {
                    Some(prev) => color_filters::compose(cf, prev),
                    None => Some(cf),
                };
            }
            LayerFilter::Blur { sigma } if sigma > 0.01 => {
                flush_color(&mut image, &mut pending_color);
                image = image_filters::blur((sigma, sigma), tile, image, None);
            }
            LayerFilter::Blur { .. } => {}
            LayerFilter::DropShadow { offset_x, offset_y, sigma, color } => {
                flush_color(&mut image, &mut pending_color);
                image = image_filters::drop_shadow(
                    Vector::new(offset_x, offset_y),
                    (sigma, sigma),
                    Color4f::from(rgba_color(color)),
                    None,
                    image,
                    None,
                );
            }
        }
    }
    flush_color(&mut image, &mut pending_color);
    image
}

#[derive(Clone, Copy)]
enum CpuSimpleFilter {
    Blur { sigma: f32 },
    DropShadow { offset_x: f32, offset_y: f32, sigma: f32, color: scene::Rgba },
}

struct CpuFilteredParts {
    shadow: Option<(Image, (f32, f32), usize)>,
    foreground: Image,
    dst_size: (f32, f32),
    fg_src_scale: usize,
    skipped: usize,
}

fn cpu_simple_filter(filters: &[LayerFilter]) -> Option<CpuSimpleFilter> {
    let mut found = None;
    for filter in filters {
        match *filter {
            LayerFilter::Blur { sigma } if sigma <= 0.01 => {}
            LayerFilter::Blur { sigma } if found.is_none() => {
                found = Some(CpuSimpleFilter::Blur { sigma });
            }
            LayerFilter::DropShadow { offset_x, offset_y, sigma, color } if found.is_none() => {
                found = Some(CpuSimpleFilter::DropShadow { offset_x, offset_y, sigma, color });
            }
            _ => return None,
        }
    }
    found
}

fn draw_cpu_filtered_parts(
    canvas: &Canvas,
    parts: &CpuFilteredParts,
    at: (f32, f32),
    alpha: f32,
    sampling: SamplingOptions,
    paint: &SkPaint,
) {
    let (w, h) = parts.dst_size;
    let draw_img = |canvas: &Canvas, img: &Image, dst_x: f32, dst_y: f32, scale: usize, p: &SkPaint| {
        if scale > 1 {
            let src = SkRect::from_xywh(0.0, 0.0, w / scale as f32, h / scale as f32);
            let dst = SkRect::from_xywh(dst_x, dst_y, w, h);
            let linear = SamplingOptions::new(FilterMode::Linear, MipmapMode::None);
            canvas.draw_image_rect_with_sampling_options(
                img,
                Some((&src, skia_safe::canvas::SrcRectConstraint::Strict)),
                dst,
                linear,
                p,
            );
        } else {
            canvas.draw_image_with_sampling_options(img, (dst_x, dst_y), sampling, Some(p));
        }
    };
    if let Some((shadow_img, (ox, oy), ds)) = &parts.shadow {
        if alpha < 1.0 {
            let bounds = SkRect::from_xywh(at.0 + ox.min(0.0), at.1 + oy.min(0.0), w + ox.abs(), h + oy.abs());
            let opaque = SkPaint::default();
            canvas.save_layer_alpha_f(Some(bounds), alpha);
            draw_img(canvas, shadow_img, at.0 + ox, at.1 + oy, *ds, &opaque);
            draw_img(canvas, &parts.foreground, at.0, at.1, parts.fg_src_scale, &opaque);
            canvas.restore();
        } else {
            draw_img(canvas, shadow_img, at.0 + ox, at.1 + oy, *ds, paint);
            draw_img(canvas, &parts.foreground, at.0, at.1, parts.fg_src_scale, paint);
        }
    } else {
        draw_img(canvas, &parts.foreground, at.0, at.1, parts.fg_src_scale, paint);
    }
}

fn cpu_blur_scale(sigma_x: f32, sigma_y: f32) -> usize {
    let min_sigma = sigma_x.min(sigma_y);
    let mut scale = 1usize;
    // why: downscaling below sigma 16 double-resamples cached soft layers and drops x86_64 SSIM below 0.999.
    while scale < 16 && min_sigma / (scale as f32 * 2.0) >= 8.0 {
        scale *= 2;
    }
    scale
}

fn gauss_box_radii(sigma: f32) -> [usize; 3] {
    if sigma <= 0.01 {
        return [0, 0, 0];
    }
    let w_ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - 3.0 * (wl * wl) as f32 - 12.0 * wl as f32 - 9.0) / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().clamp(0.0, 3.0) as usize;
    let mut radii = [0usize; 3];
    for (i, r) in radii.iter_mut().enumerate() {
        let w = if i < m { wl } else { wu };
        *r = (w - 1) / 2;
    }
    radii
}

#[inline(always)]
fn div_round_window(sum: u32, w: u32, half: u32, recip: u64, exact_recip: bool) -> u8 {
    if exact_recip {
        (((sum as u64 + half as u64) * recip) >> 32).min(255) as u8
    } else {
        ((sum + half) / w).min(255) as u8
    }
}

fn extract_alpha(rgba: &[u8], alpha: &mut [u8]) {
    let n = alpha.len().min(rgba.len() / 4);
    #[cfg(not(target_arch = "aarch64"))]
    let i = 0usize;
    #[cfg(target_arch = "aarch64")]
    let i = {
        use std::arch::aarch64::{vld4q_u8, vst1q_u8};
        let mut i = 0usize;
        while i + 16 <= n {
            // SAFETY: i + 16 <= n guarantees rgba[i*4..i*4+64] and alpha[i..i+16] are in bounds.
            unsafe {
                let px = vld4q_u8(rgba.as_ptr().add(i * 4));
                vst1q_u8(alpha.as_mut_ptr().add(i), px.3);
            }
            i += 16;
        }
        i
    };
    for k in i..n {
        alpha[k] = rgba[k * 4 + 3];
    }
}

fn downsample_2x_alpha(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], dw: usize, dh: usize) {
    for y in 0..dh {
        let y0 = y * 2;
        let y1 = y0 + 1;
        let row0 = &src[y0 * sw..(y0 + 1) * sw];
        let has_row1 = y1 < sh;
        let row1 = if has_row1 { &src[y1 * sw..(y1 + 1) * sw] } else { &[] };
        let dst_row = &mut dst[y * dw..(y + 1) * dw];
        let mut x = 0usize;
        #[cfg(target_arch = "aarch64")]
        if has_row1 {
            use std::arch::aarch64::{vaddq_u16, vld1q_u8, vpaddlq_u8, vrshrn_n_u16, vst1_u8};
            while x + 8 <= dw && x * 2 + 16 <= sw {
                let sx = x * 2;
                // SAFETY: sx + 16 <= sw and x + 8 <= dw keep both loads and the store in bounds.
                unsafe {
                    let a0 = vld1q_u8(row0.as_ptr().add(sx));
                    let a1 = vld1q_u8(row1.as_ptr().add(sx));
                    let sum = vaddq_u16(vpaddlq_u8(a0), vpaddlq_u8(a1));
                    let avg = vrshrn_n_u16::<2>(sum);
                    vst1_u8(dst_row.as_mut_ptr().add(x), avg);
                }
                x += 8;
            }
        }
        while x < dw {
            let sx = x * 2;
            let p00 = row0[sx] as u16;
            let p01 = if sx + 1 < sw { row0[sx + 1] as u16 } else { 0 };
            let p10 = if has_row1 { row1[sx] as u16 } else { 0 };
            let p11 = if has_row1 && sx + 1 < sw { row1[sx + 1] as u16 } else { 0 };
            dst_row[x] = ((p00 + p01 + p10 + p11 + 2) >> 2) as u8;
            x += 1;
        }
    }
}

fn downsample_2x_rgba(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], dw: usize, dh: usize) {
    let s_stride = sw * 4;
    let d_stride = dw * 4;
    for y in 0..dh {
        let y0 = y * 2;
        let y1 = y0 + 1;
        let row0 = &src[y0 * s_stride..(y0 + 1) * s_stride];
        let has_row1 = y1 < sh;
        let row1 = if has_row1 { &src[y1 * s_stride..(y1 + 1) * s_stride] } else { &[] };
        let dst_row = &mut dst[y * d_stride..(y + 1) * d_stride];
        let mut x = 0usize;
        #[cfg(target_arch = "aarch64")]
        if has_row1 {
            use std::arch::aarch64::{
                vaddl_u8, vaddq_u16, vcombine_u8, vget_high_u8, vget_low_u8, vld1q_u8, vreinterpretq_u8_u32,
                vreinterpretq_u32_u8, vrshrn_n_u16, vst1q_u8, vuzpq_u32,
            };
            while x + 4 <= dw && x * 2 + 8 <= sw {
                let sx = x * 8;
                // SAFETY: sx + 32 <= s_stride and x * 4 + 16 <= d_stride keep all loads and the store in bounds.
                unsafe {
                    let a0 = vreinterpretq_u32_u8(vld1q_u8(row0.as_ptr().add(sx)));
                    let b0 = vreinterpretq_u32_u8(vld1q_u8(row0.as_ptr().add(sx + 16)));
                    let a1 = vreinterpretq_u32_u8(vld1q_u8(row1.as_ptr().add(sx)));
                    let b1 = vreinterpretq_u32_u8(vld1q_u8(row1.as_ptr().add(sx + 16)));
                    let p0 = vuzpq_u32(a0, b0);
                    let p1 = vuzpq_u32(a1, b1);
                    let e0 = vreinterpretq_u8_u32(p0.0);
                    let o0 = vreinterpretq_u8_u32(p0.1);
                    let e1 = vreinterpretq_u8_u32(p1.0);
                    let o1 = vreinterpretq_u8_u32(p1.1);
                    let sum_lo = vaddq_u16(
                        vaddl_u8(vget_low_u8(e0), vget_low_u8(o0)),
                        vaddl_u8(vget_low_u8(e1), vget_low_u8(o1)),
                    );
                    let sum_hi = vaddq_u16(
                        vaddl_u8(vget_high_u8(e0), vget_high_u8(o0)),
                        vaddl_u8(vget_high_u8(e1), vget_high_u8(o1)),
                    );
                    let avg = vcombine_u8(vrshrn_n_u16::<2>(sum_lo), vrshrn_n_u16::<2>(sum_hi));
                    vst1q_u8(dst_row.as_mut_ptr().add(x * 4), avg);
                }
                x += 4;
            }
        }
        while x < dw {
            let sx = x * 2;
            let has_x1 = sx + 1 < sw;
            let dx = x * 4;
            for c in 0..4 {
                let p00 = row0[sx * 4 + c] as u16;
                let p01 = if has_x1 { row0[(sx + 1) * 4 + c] as u16 } else { 0 };
                let p10 = if has_row1 { row1[sx * 4 + c] as u16 } else { 0 };
                let p11 = if has_row1 && has_x1 { row1[(sx + 1) * 4 + c] as u16 } else { 0 };
                dst_row[dx + c] = ((p00 + p01 + p10 + p11 + 2) >> 2) as u8;
            }
            x += 1;
        }
    }
}

fn box_blur_h_alpha(src: &[u8], dst: &mut [u8], width: usize, height: usize, r: usize) {
    if r == 0 || width == 0 || height == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let w = (2 * r + 1) as u32;
    let half = r as u32;
    let exact_recip = w <= 4095;
    let recip = if exact_recip { (1u64 << 32).div_ceil(w as u64) } else { 0 };
    for y in 0..height {
        let srow = &src[y * width..(y + 1) * width];
        let drow = &mut dst[y * width..(y + 1) * width];
        let mut sum = 0u32;
        for &v in &srow[..=r.min(width - 1)] {
            sum += v as u32;
        }
        if width > 2 * r + 1 {
            for x in 0..r {
                drow[x] = div_round_window(sum, w, half, recip, exact_recip);
                sum += srow[x + r + 1] as u32;
            }
            let mid_end = width - r - 1;
            for x in r..mid_end {
                drow[x] = div_round_window(sum, w, half, recip, exact_recip);
                sum = sum + srow[x + r + 1] as u32 - srow[x - r] as u32;
            }
            for x in mid_end..width {
                drow[x] = div_round_window(sum, w, half, recip, exact_recip);
                sum -= srow[x - r] as u32;
            }
        } else {
            for x in 0..width {
                drow[x] = div_round_window(sum, w, half, recip, exact_recip);
                if x >= r {
                    sum -= srow[x - r] as u32;
                }
                if x + r + 1 < width {
                    sum += srow[x + r + 1] as u32;
                }
            }
        }
    }
}

fn box_blur_h_rgba(src: &[u8], dst: &mut [u8], width: usize, height: usize, r: usize) {
    if r == 0 || width == 0 || height == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let stride = width * 4;
    let w = (2 * r + 1) as u32;
    let half = r as u32;
    let exact_recip = w <= 4095;
    let recip = if exact_recip { (1u64 << 32).div_ceil(w as u64) } else { 0 };
    for y in 0..height {
        let srow = &src[y * stride..(y + 1) * stride];
        let drow = &mut dst[y * stride..(y + 1) * stride];
        let mut sum = [0u32; 4];
        for k in 0..=r.min(width - 1) {
            let off = k * 4;
            for c in 0..4 {
                sum[c] += srow[off + c] as u32;
            }
        }
        if width > 2 * r + 1 {
            for x in 0..r {
                let d = x * 4;
                let add = (x + r + 1) * 4;
                for c in 0..4 {
                    drow[d + c] = div_round_window(sum[c], w, half, recip, exact_recip);
                    sum[c] += srow[add + c] as u32;
                }
            }
            let mid_end = width - r - 1;
            for x in r..mid_end {
                let d = x * 4;
                let add = (x + r + 1) * 4;
                let sub = (x - r) * 4;
                for c in 0..4 {
                    drow[d + c] = div_round_window(sum[c], w, half, recip, exact_recip);
                    sum[c] = sum[c] + srow[add + c] as u32 - srow[sub + c] as u32;
                }
            }
            for x in mid_end..width {
                let d = x * 4;
                let sub = (x - r) * 4;
                for c in 0..4 {
                    drow[d + c] = div_round_window(sum[c], w, half, recip, exact_recip);
                    sum[c] -= srow[sub + c] as u32;
                }
            }
        } else {
            for x in 0..width {
                let d = x * 4;
                for c in 0..4 {
                    drow[d + c] = div_round_window(sum[c], w, half, recip, exact_recip);
                }
                if x >= r {
                    let sub = (x - r) * 4;
                    for c in 0..4 {
                        sum[c] -= srow[sub + c] as u32;
                    }
                }
                if x + r + 1 < width {
                    let add = (x + r + 1) * 4;
                    for c in 0..4 {
                        sum[c] += srow[add + c] as u32;
                    }
                }
            }
        }
    }
}

fn box_blur_v_stride(src: &[u8], dst: &mut [u8], stride: usize, height: usize, r: usize) {
    if r == 0 || stride == 0 || height == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let w = (2 * r + 1) as u32;
    let half = r as u32;
    let exact_recip = w <= 4095;
    let recip = if exact_recip { (1u64 << 32).div_ceil(w as u64) } else { 0 };
    #[cfg(not(target_arch = "aarch64"))]
    let col = 0usize;
    #[cfg(target_arch = "aarch64")]
    let col = if exact_recip && std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: neon support was checked above and exact_recip guarantees w <= 4095.
        unsafe { box_blur_v_neon(src, dst, stride, height, r, w) }
    } else {
        0
    };
    for c in col..stride {
        let mut sum = 0u32;
        for k in 0..=r.min(height - 1) {
            sum += src[k * stride + c] as u32;
        }
        for y in 0..height {
            dst[y * stride + c] = div_round_window(sum, w, half, recip, exact_recip);
            if y >= r {
                sum -= src[(y - r) * stride + c] as u32;
            }
            if y + r + 1 < height {
                sum += src[(y + r + 1) * stride + c] as u32;
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn box_blur_v_neon(src: &[u8], dst: &mut [u8], stride: usize, height: usize, r: usize, w: u32) -> usize {
    use std::arch::aarch64::{
        vaddq_f32, vaddq_u32, vcombine_u8, vcombine_u16, vcvtq_f32_u32, vcvtq_u32_f32, vdupq_n_f32, vdupq_n_u32,
        vget_high_u8, vget_high_u16, vget_low_u8, vget_low_u16, vld1q_u8, vminq_u32, vmovl_u8, vmovl_u16, vmovn_u16,
        vmovn_u32, vmulq_f32, vst1q_u8, vsubq_u32,
    };
    let inv_v = vdupq_n_f32(1.0 / w as f32);
    let half_v = vdupq_n_f32(0.5);
    let max_v = vdupq_n_u32(255);
    let mut col = 0usize;
    while col + 16 <= stride {
        let mut s0 = vdupq_n_u32(0);
        let mut s1 = vdupq_n_u32(0);
        let mut s2 = vdupq_n_u32(0);
        let mut s3 = vdupq_n_u32(0);
        for k in 0..=r.min(height - 1) {
            // SAFETY: k < height and col + 16 <= stride keep the load in bounds.
            unsafe {
                let v = vld1q_u8(src.as_ptr().add(k * stride + col));
                let lo = vmovl_u8(vget_low_u8(v));
                let hi = vmovl_u8(vget_high_u8(v));
                s0 = vaddq_u32(s0, vmovl_u16(vget_low_u16(lo)));
                s1 = vaddq_u32(s1, vmovl_u16(vget_high_u16(lo)));
                s2 = vaddq_u32(s2, vmovl_u16(vget_low_u16(hi)));
                s3 = vaddq_u32(s3, vmovl_u16(vget_high_u16(hi)));
            }
        }
        for y in 0..height {
            // SAFETY: y < height and col + 16 <= stride keep store and optional loads in bounds.
            unsafe {
                let q0 = vminq_u32(vcvtq_u32_f32(vaddq_f32(vmulq_f32(vcvtq_f32_u32(s0), inv_v), half_v)), max_v);
                let q1 = vminq_u32(vcvtq_u32_f32(vaddq_f32(vmulq_f32(vcvtq_f32_u32(s1), inv_v), half_v)), max_v);
                let q2 = vminq_u32(vcvtq_u32_f32(vaddq_f32(vmulq_f32(vcvtq_f32_u32(s2), inv_v), half_v)), max_v);
                let q3 = vminq_u32(vcvtq_u32_f32(vaddq_f32(vmulq_f32(vcvtq_f32_u32(s3), inv_v), half_v)), max_v);
                let lo16 = vcombine_u16(vmovn_u32(q0), vmovn_u32(q1));
                let hi16 = vcombine_u16(vmovn_u32(q2), vmovn_u32(q3));
                let out8 = vcombine_u8(vmovn_u16(lo16), vmovn_u16(hi16));
                vst1q_u8(dst.as_mut_ptr().add(y * stride + col), out8);
                if y >= r {
                    let v = vld1q_u8(src.as_ptr().add((y - r) * stride + col));
                    let lo = vmovl_u8(vget_low_u8(v));
                    let hi = vmovl_u8(vget_high_u8(v));
                    s0 = vsubq_u32(s0, vmovl_u16(vget_low_u16(lo)));
                    s1 = vsubq_u32(s1, vmovl_u16(vget_high_u16(lo)));
                    s2 = vsubq_u32(s2, vmovl_u16(vget_low_u16(hi)));
                    s3 = vsubq_u32(s3, vmovl_u16(vget_high_u16(hi)));
                }
                if y + r + 1 < height {
                    let v = vld1q_u8(src.as_ptr().add((y + r + 1) * stride + col));
                    let lo = vmovl_u8(vget_low_u8(v));
                    let hi = vmovl_u8(vget_high_u8(v));
                    s0 = vaddq_u32(s0, vmovl_u16(vget_low_u16(lo)));
                    s1 = vaddq_u32(s1, vmovl_u16(vget_high_u16(lo)));
                    s2 = vaddq_u32(s2, vmovl_u16(vget_low_u16(hi)));
                    s3 = vaddq_u32(s3, vmovl_u16(vget_high_u16(hi)));
                }
            }
        }
        col += 16;
    }
    col
}

fn cpu_blur_alpha_downscaled(
    src: &[u8],
    w: usize,
    h: usize,
    sigma_x: f32,
    sigma_y: f32,
) -> (Vec<u8>, usize, usize, usize) {
    let scale = cpu_blur_scale(sigma_x, sigma_y);
    let (mut cur, mut cw, mut ch) = (src.to_vec(), w, h);
    let mut step = 1usize;
    while step < scale {
        let nw = cw.div_ceil(2);
        let nh = ch.div_ceil(2);
        let mut next = vec![0u8; nw * nh];
        downsample_2x_alpha(&cur, cw, ch, &mut next, nw, nh);
        cur = next;
        cw = nw;
        ch = nh;
        step *= 2;
    }
    let ds_var = if scale > 1 { (scale * scale - 1) as f32 / 12.0 } else { 0.0 };
    let sx = (sigma_x * sigma_x - ds_var).max(0.0).sqrt() / scale as f32;
    let sy = (sigma_y * sigma_y - ds_var).max(0.0).sqrt() / scale as f32;
    let rx = gauss_box_radii(sx);
    let ry = gauss_box_radii(sy);
    if rx != [0, 0, 0] || ry != [0, 0, 0] {
        let mut tmp = vec![0u8; cw * ch];
        for i in 0..3 {
            box_blur_h_alpha(&cur, &mut tmp, cw, ch, rx[i]);
            box_blur_v_stride(&tmp, &mut cur, cw, ch, ry[i]);
        }
    }
    (cur, cw, ch, scale)
}

fn cpu_blur_rgba_downscaled(
    src: &[u8],
    w: usize,
    h: usize,
    sigma_x: f32,
    sigma_y: f32,
) -> (Vec<u8>, usize, usize, usize) {
    let scale = cpu_blur_scale(sigma_x, sigma_y);
    let (mut cur, mut cw, mut ch) = (src.to_vec(), w, h);
    let mut step = 1usize;
    while step < scale {
        let nw = cw.div_ceil(2);
        let nh = ch.div_ceil(2);
        let mut next = vec![0u8; nw * nh * 4];
        downsample_2x_rgba(&cur, cw, ch, &mut next, nw, nh);
        cur = next;
        cw = nw;
        ch = nh;
        step *= 2;
    }
    let ds_var = if scale > 1 { (scale * scale - 1) as f32 / 12.0 } else { 0.0 };
    let sx = (sigma_x * sigma_x - ds_var).max(0.0).sqrt() / scale as f32;
    let sy = (sigma_y * sigma_y - ds_var).max(0.0).sqrt() / scale as f32;
    let rx = gauss_box_radii(sx);
    let ry = gauss_box_radii(sy);
    if rx != [0, 0, 0] || ry != [0, 0, 0] {
        let mut tmp = vec![0u8; cw * ch * 4];
        for i in 0..3 {
            box_blur_h_rgba(&cur, &mut tmp, cw, ch, rx[i]);
            box_blur_v_stride(&tmp, &mut cur, cw * 4, ch, ry[i]);
        }
    }
    (cur, cw, ch, scale)
}

fn tint_shadow_rgba(alpha: &[u8], color: scene::Rgba, out: &mut [u8]) {
    let pa = color.a as u32;
    let pr = (color.r as u32 * pa + 127) / 255;
    let pg = (color.g as u32 * pa + 127) / 255;
    let pb = (color.b as u32 * pa + 127) / 255;
    for (&a, px) in alpha.iter().zip(out.as_chunks_mut::<4>().0) {
        let a = a as u32;
        px[0] = ((pr * a + 127) / 255) as u8;
        px[1] = ((pg * a + 127) / 255) as u8;
        px[2] = ((pb * a + 127) / 255) as u8;
        px[3] = ((pa * a + 127) / 255) as u8;
    }
}

fn pack_atlas_shelves(sizes: &[(u32, u32)], max_w: u32, max_h: u32) -> (Vec<(usize, u32, u32)>, u32, u32) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| sizes[b].1.cmp(&sizes[a].1).then(sizes[b].0.cmp(&sizes[a].0)));
    let mut cursor_x = 0u32;
    let mut cursor_y = 0u32;
    let mut shelf_h = 0u32;
    let mut used_w = 0u32;
    let mut used_h = 0u32;
    let mut placed = Vec::with_capacity(sizes.len());
    for i in order {
        let (tw, th) = sizes[i];
        if tw > max_w {
            continue;
        }
        if cursor_x + tw > max_w {
            cursor_x = 0;
            cursor_y += shelf_h + 1;
            shelf_h = 0;
        }
        if cursor_y + th > max_h {
            continue;
        }
        placed.push((i, cursor_x, cursor_y));
        used_w = used_w.max(cursor_x + tw);
        used_h = used_h.max(cursor_y + th);
        cursor_x += tw + 1;
        shelf_h = shelf_h.max(th);
    }
    (placed, used_w, used_h)
}

fn leading_opaque_fill(items: &[DisplayItem], width: i32, height: i32) -> Option<(scene::Rgba, usize, bool)> {
    let covers = |rect: SceneRect| {
        rect.x <= 0.0 && rect.y <= 0.0 && rect.x + rect.width >= width as f32 && rect.y + rect.height >= height as f32
    };
    match items {
        [DisplayItem::FillRect { rect, paint: Fill::Solid(color) }, ..] if color.a == 255 && covers(*rect) => {
            Some((*color, 1, false))
        }
        [DisplayItem::Save, DisplayItem::FillRect { rect, paint: Fill::Solid(color) }, ..]
            if color.a == 255 && covers(*rect) =>
        {
            Some((*color, 2, true))
        }
        _ => None,
    }
}

fn strip_outer_saves(mut items: &[DisplayItem]) -> &[DisplayItem] {
    while items.len() >= 2
        && matches!(items.first(), Some(DisplayItem::Save))
        && matches!(items.last(), Some(DisplayItem::Restore))
        && bounds::restore_of(&items[1..]) == Some(items.len() - 2)
    {
        items = &items[1..items.len() - 1];
    }
    items
}

fn unwrap_redundant_normal_layer(mut items: &[DisplayItem]) -> &[DisplayItem] {
    loop {
        items = strip_outer_saves(items);
        if items.len() >= 2
            && let Some(DisplayItem::SaveLayerBlend { alpha, blend: LayerBlend::Css(nsh_core::BlendMode::Normal) }) =
                items.first()
            && *alpha >= 1.0
            && matches!(items.last(), Some(DisplayItem::Restore))
            && bounds::restore_of(&items[1..]) == Some(items.len() - 2)
        {
            items = &items[1..items.len() - 1];
            continue;
        }
        return items;
    }
}

fn split_trailing_fill_matte(items: &[DisplayItem]) -> Option<(&[DisplayItem], f32, SceneRect, &Fill)> {
    if !matches!(items.last(), Some(DisplayItem::Restore)) {
        return None;
    }
    let mut depth = 0usize;
    let mut open_idx = None;
    for i in (0..items.len() - 1).rev() {
        match &items[i] {
            DisplayItem::Restore => depth += 1,
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. } => {
                if depth == 0 {
                    open_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            DisplayItem::SaveLayerShader { .. } | DisplayItem::RestoreLayer => return None,
            _ => {}
        }
    }
    let open = open_idx?;
    let DisplayItem::SaveLayerBlend { alpha, blend: LayerBlend::DestinationIn } = items[open] else {
        return None;
    };
    let body = strip_outer_saves(&items[open + 1..items.len() - 1]);
    let [DisplayItem::FillRect { rect, paint }] = body else {
        return None;
    };
    let before = &items[..open];
    if !is_balanced_for_matte(before) {
        return None;
    }
    Some((before, alpha, *rect, paint))
}

fn is_balanced_for_matte(items: &[DisplayItem]) -> bool {
    let mut depth = 0usize;
    for item in items {
        match item {
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. } => depth += 1,
            DisplayItem::Restore => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
            }
            DisplayItem::Translate { .. }
            | DisplayItem::Concat(_)
            | DisplayItem::ClipRect(_)
            | DisplayItem::ClipRRect { .. }
            | DisplayItem::ClipPath { .. } => {
                if depth == 0 {
                    return false;
                }
            }
            DisplayItem::SaveLayerShader { .. } | DisplayItem::RestoreLayer => return false,
            _ => {}
        }
    }
    depth == 0
}

fn rect_on_device_pixels(matrix: &SkMatrix, rect: SceneRect) -> bool {
    if !matrix.is_scale_translate() {
        return false;
    }
    let a = matrix.map_point((rect.x, rect.y));
    let b = matrix.map_point((rect.x + rect.width, rect.y + rect.height));
    [a.x, a.y, b.x, b.y].iter().all(|v| v.is_finite() && (*v - v.round()).abs() < 1e-4)
}

fn repeated_filter_layers(parts: &[(DisplayList, u32)]) -> HashSet<u64> {
    let mut counts: HashMap<u64, u32> = HashMap::default();
    for (list, _) in parts {
        let items = list.items();
        for (idx, item) in items.iter().enumerate() {
            if let DisplayItem::SaveLayerFilter { filters } = item
                && bounds::has_spatial_filter(filters)
                && let Some(end) = bounds::restore_of(&items[idx + 1..])
            {
                let h = filter_layer_hash(filters, &items[idx + 1..idx + 1 + end]);
                *counts.entry(h).or_insert(0) += 1;
            }
        }
    }
    counts.into_iter().filter_map(|(h, count)| (count >= 2).then_some(h)).collect()
}

fn hash_rgba(hash: &mut Fnv, color: scene::Rgba) {
    hash.u8(color.r);
    hash.u8(color.g);
    hash.u8(color.b);
    hash.u8(color.a);
}

fn hash_rect(hash: &mut Fnv, rect: SceneRect) {
    hash.f32(rect.x);
    hash.f32(rect.y);
    hash.f32(rect.width);
    hash.f32(rect.height);
}

fn hash_radii(hash: &mut Fnv, radii: scene::Radii) {
    hash.f32(radii.top_left);
    hash.f32(radii.top_right);
    hash.f32(radii.bottom_right);
    hash.f32(radii.bottom_left);
    hash.u8(u8::from(radii.continuous));
}

fn hash_repeat(hash: &mut Fnv, repeat: Option<(f32, f32)>) {
    match repeat {
        Some((a, b)) => {
            hash.u8(1);
            hash.f32(a);
            hash.f32(b);
        }
        None => hash.u8(0),
    }
}

fn hash_fill(hash: &mut Fnv, paint: &Fill) {
    match paint {
        Fill::Solid(color) => {
            hash.u8(1);
            hash_rgba(hash, *color);
        }
        Fill::Linear(g) => {
            hash.u8(2);
            hash.f32(g.start.x);
            hash.f32(g.start.y);
            hash.f32(g.end.x);
            hash.f32(g.end.y);
            hash_repeat(hash, g.repeat);
            hash.u32(g.stops.len() as u32);
            for stop in &g.stops {
                hash.f32(stop.offset);
                hash_rgba(hash, stop.color);
            }
        }
        Fill::Radial(g) => {
            hash.u8(3);
            hash.f32(g.center.x);
            hash.f32(g.center.y);
            hash.f32(g.radius_x);
            hash.f32(g.radius_y);
            hash_repeat(hash, g.repeat);
            hash.u32(g.stops.len() as u32);
            for stop in &g.stops {
                hash.f32(stop.offset);
                hash_rgba(hash, stop.color);
            }
        }
        Fill::Conic(g) => {
            hash.u8(4);
            hash.f32(g.center.x);
            hash.f32(g.center.y);
            hash.f32(g.start_angle);
            hash_repeat(hash, g.repeat);
            hash.u32(g.stops.len() as u32);
            for stop in &g.stops {
                hash.f32(stop.offset);
                hash_rgba(hash, stop.color);
            }
        }
    }
}

fn hash_shape(hash: &mut Fnv, shape: &scene::ClipShape) {
    hash.u8(u8::from(shape.even_odd));
    hash.u8(u8::from(shape.anti_alias));
    hash.u32(shape.segments.len() as u32);
    for seg in &shape.segments {
        match *seg {
            scene::ClipSegment::Move(p) => {
                hash.u8(1);
                hash.f32(p.x);
                hash.f32(p.y);
            }
            scene::ClipSegment::Line(p) => {
                hash.u8(2);
                hash.f32(p.x);
                hash.f32(p.y);
            }
            scene::ClipSegment::Cubic([a, b, c]) => {
                hash.u8(3);
                for p in [a, b, c] {
                    hash.f32(p.x);
                    hash.f32(p.y);
                }
            }
            scene::ClipSegment::Close => hash.u8(4),
        }
    }
}

fn filter_layer_hash(filters: &[LayerFilter], content: &[DisplayItem]) -> u64 {
    let mut hash = Fnv::new();
    hash.u32(filters.len() as u32);
    for filter in filters {
        match *filter {
            LayerFilter::Blur { sigma } => {
                hash.u8(1);
                hash.f32(sigma);
            }
            LayerFilter::DropShadow { offset_x, offset_y, sigma, color } => {
                hash.u8(2);
                hash.f32(offset_x);
                hash.f32(offset_y);
                hash.f32(sigma);
                hash_rgba(&mut hash, color);
            }
            LayerFilter::ColorMatrix(m) => {
                hash.u8(3);
                for v in m {
                    hash.f32(v);
                }
            }
        }
    }
    hash.u32(content.len() as u32);
    for item in content {
        match item {
            DisplayItem::Save => hash.u8(1),
            DisplayItem::Restore => hash.u8(2),
            DisplayItem::Translate { x, y } => {
                hash.u8(3);
                hash.f32(*x);
                hash.f32(*y);
            }
            DisplayItem::Concat(m) => {
                hash.u8(4);
                for v in m.0 {
                    hash.f32(v);
                }
            }
            DisplayItem::ClipRect(r) => {
                hash.u8(5);
                hash_rect(&mut hash, *r);
            }
            DisplayItem::ClipRRect { rect, radii } => {
                hash.u8(6);
                hash_rect(&mut hash, *rect);
                hash_radii(&mut hash, *radii);
            }
            DisplayItem::ClipPath { shape } => {
                hash.u8(7);
                hash_shape(&mut hash, shape);
            }
            DisplayItem::SaveLayerAlpha { alpha } => {
                hash.u8(8);
                hash.f32(*alpha);
            }
            DisplayItem::SaveLayerFilter { filters } => {
                hash.u8(9);
                hash.u32(filters.len() as u32);
                for f in filters {
                    match *f {
                        LayerFilter::Blur { sigma } => {
                            hash.u8(1);
                            hash.f32(sigma);
                        }
                        LayerFilter::DropShadow { offset_x, offset_y, sigma, color } => {
                            hash.u8(2);
                            hash.f32(offset_x);
                            hash.f32(offset_y);
                            hash.f32(sigma);
                            hash_rgba(&mut hash, color);
                        }
                        LayerFilter::ColorMatrix(m) => {
                            hash.u8(3);
                            for v in m {
                                hash.f32(v);
                            }
                        }
                    }
                }
            }
            DisplayItem::SaveLayerBlend { alpha, blend } => {
                hash.u8(10);
                hash.f32(*alpha);
                hash.u8(match blend {
                    LayerBlend::DestinationIn => 0,
                    LayerBlend::Css(mode) => 1 + *mode as u8,
                });
            }
            DisplayItem::FillRect { rect, paint } => {
                hash.u8(11);
                hash_rect(&mut hash, *rect);
                hash_fill(&mut hash, paint);
            }
            DisplayItem::FillRRect(fill) => {
                hash.u8(12);
                hash_rect(&mut hash, fill.rect);
                hash_radii(&mut hash, fill.radii);
                hash_fill(&mut hash, &fill.paint);
            }
            DisplayItem::StrokeRRect(item) => {
                hash.u8(13);
                hash_rect(&mut hash, item.rect);
                hash_radii(&mut hash, item.radii);
                for w in item.stroke.widths {
                    hash.f32(w);
                }
                for c in item.stroke.colors {
                    hash_rgba(&mut hash, c);
                }
            }
            DisplayItem::BoxShadow(s) => {
                hash.u8(14);
                hash_rect(&mut hash, s.rect);
                hash_radii(&mut hash, s.radii);
                hash.f32(s.offset_x);
                hash.f32(s.offset_y);
                hash.f32(s.blur);
                hash.f32(s.spread);
                hash_rgba(&mut hash, s.color);
                hash.u8(u8::from(s.inset));
            }
            DisplayItem::Text(t) => {
                hash.u8(15);
                hash.f32(t.origin.x);
                hash.f32(t.origin.y);
                hash.f32(t.size.width);
                hash.f32(t.size.height);
                hash.f32(t.opacity);
                hash.bytes(t.text.text.as_bytes());
            }
            DisplayItem::FillPath(fill) => {
                hash.u8(16);
                hash_shape(&mut hash, &fill.shape);
                hash_fill(&mut hash, &fill.paint);
            }
            DisplayItem::Image(im) => {
                hash.u8(17);
                hash_rect(&mut hash, im.rect);
                hash.bytes(im.key.as_bytes());
                hash.f32(im.opacity);
                hash.f32(im.blur);
            }
            _ => hash.u8(255),
        }
    }
    hash.finish()
}

fn soft_filters(filters: &[LayerFilter], scale: f32) -> bool {
    let mut sigma = 0.0;
    for filter in filters {
        match *filter {
            LayerFilter::Blur { sigma: blur } => sigma += blur.max(0.0),
            LayerFilter::DropShadow { .. } => return false,
            LayerFilter::ColorMatrix(_) => {}
        }
    }
    sigma * scale >= SOFT_DEVICE_SIGMA
}

fn draw_backdrop(canvas: &Canvas, filters: &[LayerFilter], alpha: f32) {
    let filter = filter_chain(filters, Some(TileMode::Clamp));
    let mut paint = SkPaint::default();
    paint.set_alpha_f(alpha.clamp(0.0, 1.0));
    let mut rec = SaveLayerRec::default().paint(&paint).backdrop_tile_mode(TileMode::Clamp);
    if let Some(filter) = &filter {
        rec = rec.backdrop(filter);
    }
    canvas.save_layer(&rec);
}

fn with_scratch_path<R>(fill_type: PathFillType, build: impl FnOnce(&mut PathBuilder) -> R) -> R {
    thread_local! {
        static SCRATCH_PATH: std::cell::RefCell<PathBuilder> = std::cell::RefCell::new(PathBuilder::new());
    }
    SCRATCH_PATH.with(|cell| {
        let mut builder = cell.borrow_mut();
        builder.reset();
        builder.set_fill_type(fill_type);
        build(&mut builder)
    })
}

fn append_shape_segments(builder: &mut PathBuilder, shape: &scene::ClipShape) {
    for segment in &shape.segments {
        match *segment {
            scene::ClipSegment::Move(p) => {
                builder.move_to(sk_point(p));
            }
            scene::ClipSegment::Line(p) => {
                builder.line_to(sk_point(p));
            }
            scene::ClipSegment::Cubic([a, b, c]) => {
                builder.cubic_to(sk_point(a), sk_point(b), sk_point(c));
            }
            scene::ClipSegment::Close => {
                builder.close();
            }
        }
    }
}

fn shape_path(shape: &scene::ClipShape) -> skia_safe::Path {
    let fill_type = if shape.even_odd { PathFillType::EvenOdd } else { PathFillType::Winding };
    with_scratch_path(fill_type, |builder| {
        append_shape_segments(builder, shape);
        builder.detach()
    })
}

// why: Compositing 2 defines plus-darker as max(0, min(1, as + ab) - ((as - cs) + (ab - cb))), and Skia has no such mode.
const PLUS_DARKER_SKSL: &str = "half4 main(half4 src, half4 dst) {
    half alpha = min(src.a + dst.a, 1.0);
    return half4(max(half3(0.0), alpha - ((src.a - src.rgb) + (dst.a - dst.rgb))), alpha);
}";

// why: CSS gradients interpolate premultiplied (css-images-3); Skia's default interpolates straight colors.
fn css_interpolation() -> Interpolation {
    Interpolation { in_premul: InPremul::Yes, ..Default::default() }
}

fn plus_darker_blender() -> Blender {
    let effect = RuntimeEffect::make_for_blender(PLUS_DARKER_SKSL, None).expect("the plus-darker blender compiles");
    let no_children: Option<&[ChildPtr]> = None;
    effect.make_blender(Data::new_empty(), no_children).expect("the plus-darker blender is made")
}

fn sk_blend(blend: LayerBlend) -> BlendMode {
    match blend {
        LayerBlend::DestinationIn => BlendMode::DstIn,
        LayerBlend::Css(mode) => match mode {
            nsh_core::BlendMode::Normal => BlendMode::SrcOver,
            nsh_core::BlendMode::Multiply => BlendMode::Multiply,
            nsh_core::BlendMode::Screen => BlendMode::Screen,
            nsh_core::BlendMode::Overlay => BlendMode::Overlay,
            nsh_core::BlendMode::Darken => BlendMode::Darken,
            nsh_core::BlendMode::Lighten => BlendMode::Lighten,
            nsh_core::BlendMode::ColorDodge => BlendMode::ColorDodge,
            nsh_core::BlendMode::ColorBurn => BlendMode::ColorBurn,
            nsh_core::BlendMode::HardLight => BlendMode::HardLight,
            nsh_core::BlendMode::SoftLight => BlendMode::SoftLight,
            nsh_core::BlendMode::Difference => BlendMode::Difference,
            nsh_core::BlendMode::Exclusion => BlendMode::Exclusion,
            nsh_core::BlendMode::Hue => BlendMode::Hue,
            nsh_core::BlendMode::Saturation => BlendMode::Saturation,
            nsh_core::BlendMode::Color => BlendMode::Color,
            nsh_core::BlendMode::Luminosity => BlendMode::Luminosity,
            nsh_core::BlendMode::PlusLighter => BlendMode::Plus,
            nsh_core::BlendMode::PlusDarker => BlendMode::SrcOver,
        },
    }
}

pub(crate) fn clip_rrect(canvas: &Canvas, rect: SceneRect, radii: scene::Radii) {
    if radii.is_zero() {
        canvas.clip_rect(sk_rect(rect), ClipOp::Intersect, true);
    } else {
        clip_rounded(canvas, rect, radii, ClipOp::Intersect);
    }
}

fn clip_rounded(canvas: &Canvas, rect: SceneRect, radii: scene::Radii, op: ClipOp) {
    if radii.continuous {
        canvas.clip_path(&continuous_path(rect, radii), op, true);
    } else {
        canvas.clip_rrect(rrect(sk_rect(rect), radii), op, true);
    }
}

fn draw_rounded(canvas: &Canvas, rect: SceneRect, radii: scene::Radii, paint: &SkPaint) {
    if radii.continuous {
        canvas.draw_path(&continuous_path(rect, radii), paint);
    } else {
        canvas.draw_rrect(rrect(sk_rect(rect), radii), paint);
    }
}

fn add_rounded(builder: &mut PathBuilder, rect: SceneRect, radii: scene::Radii) {
    if radii.continuous {
        let shape = scene::ClipShape::rounded(rect, radii.fitted(rect.width, rect.height));
        append_shape_segments(builder, &shape);
    } else {
        builder.add_rrect(rrect(sk_rect(rect), radii), PathDirection::CW, None);
    }
}

fn continuous_path(rect: SceneRect, radii: scene::Radii) -> skia_safe::Path {
    shape_path(&scene::ClipShape::rounded(rect, radii.fitted(rect.width, rect.height)))
}

fn rrect(rect: SkRect, radii: scene::Radii) -> RRect {
    let corners = [
        Vector::new(radii.top_left, radii.top_left),
        Vector::new(radii.top_right, radii.top_right),
        Vector::new(radii.bottom_right, radii.bottom_right),
        Vector::new(radii.bottom_left, radii.bottom_left),
    ];
    RRect::new_rect_radii(rect, &corners)
}

fn sk_rect(rect: SceneRect) -> SkRect {
    SkRect::new(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)
}

fn sk_point(point: scene::Point) -> SkPoint {
    SkPoint::new(point.x, point.y)
}

fn rgba_color(color: scene::Rgba) -> Color {
    Color::from_argb(color.a, color.r, color.g, color.b)
}

fn mask_pad(sigma: f32) -> f32 {
    (sigma * 3.0).ceil() + 1.0
}

fn place_text(canvas: &Canvas, item: &TextItem, spec: &ParagraphSpec, scale: f32, paragraph: &Paragraph) {
    place_text_metrics(canvas, item, spec, scale, paragraph.height(), paragraph.max_intrinsic_width());
}

fn place_text_metrics(
    canvas: &Canvas,
    item: &TextItem,
    spec: &ParagraphSpec,
    scale: f32,
    height: f32,
    max_intrinsic_width: f32,
) {
    canvas.translate((item.origin.x, item.origin.y));
    canvas.scale((scale, scale));
    if item.center_y {
        let free = (item.size.height / scale - height).max(0.0);
        canvas.translate((0.0, free / 2.0));
    }
    if spec.no_wrap {
        let factor = align_fraction(spec.align, spec.rtl);
        if factor > 0.0 {
            let layout = item.layout.downcast::<ParagraphLayout>();
            let text_width = layout.map(|layout| layout.text_width).unwrap_or(max_intrinsic_width);
            canvas.translate(((item.size.width / scale - text_width).max(0.0) * factor, 0.0));
        }
    }
}

fn text_shape_key(spec: &ParagraphSpec, wrap: f32) -> u64 {
    let mut hash = Fnv::new();
    hash.str(&spec.text);
    hash.u32(spec.runs.len() as u32);
    for run in &spec.runs {
        hash.u32(run.start);
        hash.u32(run.end);
        hash_run_style_shape(&run.style, &mut hash);
    }
    hash.u8(spec.align as u8);
    hash.u32(spec.max_lines);
    hash.u8(spec.ellipsize as u8);
    hash.u8(u8::from(spec.no_wrap));
    hash.u8(u8::from(spec.rtl));
    hash.u32(spec.placeholders.len() as u32);
    for placeholder in &spec.placeholders {
        hash.u32(placeholder.index);
        hash.f32(placeholder.width);
        hash.f32(placeholder.height);
        hash.f32(placeholder.ascent);
    }
    match spec.locale {
        Some(locale) => hash.str(locale.as_str()),
        None => hash.str(""),
    }
    match &spec.shadow {
        Some(shadow) => {
            hash.u8(1);
            hash.f32(shadow.offset_x);
            hash.f32(shadow.offset_y);
            hash.f32(shadow.sigma);
        }
        None => hash.u8(0),
    }
    match &spec.strut {
        Some(strut) => {
            hash.u8(1);
            hash_run_style_shape(strut, &mut hash);
        }
        None => hash.u8(0),
    }
    match spec.stroke {
        Some(stroke) => {
            hash.u8(1);
            hash.f32(stroke.width);
            hash.u8(stroke.join as u8);
        }
        None => hash.u8(0),
    }
    hash.f32(wrap);
    hash.finish()
}

fn hash_run_style_shape(style: &crate::text::RunStyle, hash: &mut Fnv) {
    hash.u8(u8::from(style.hidden));
    hash.f32(style.font_size);
    hash.u16(style.font_weight);
    match &style.family {
        Some(family) => hash.str(family),
        None => hash.str(""),
    }
    hash.u8(u8::from(style.italic));
    hash.f32(style.letter_spacing);
    hash.f32(style.line_height);
    hash.f32(style.line_height_multiple);
    hash.u8(u8::from(style.underline));
    hash.u8(u8::from(style.line_through));
    hash.u8(style.decoration_style as u8);
    match style.decoration_thickness {
        Some(thickness) => {
            hash.u8(1);
            hash.f32(thickness);
        }
        None => hash.u8(0),
    }
    for (tag, value) in &style.features {
        hash.bytes(tag);
        hash.u32(*value);
    }
    hash.f32(style.baseline_shift);
    for (tag, value) in style.axes {
        hash.bytes(tag);
        hash.f32(*value);
    }
}

fn text_color_hash(spec: &ParagraphSpec, override_color: Option<u32>) -> u64 {
    let mut hash = Fnv::new();
    match override_color {
        Some(color) => {
            hash.u8(1);
            hash.u32(color);
        }
        None => hash.u8(0),
    }
    hash.u32(spec.runs.len() as u32);
    for run in &spec.runs {
        hash.u32(run.start);
        hash.u32(run.end);
        hash.u8(u8::from(run.style.hidden));
        hash.u32(run.style.color);
        match run.style.decoration_color {
            Some(color) => {
                hash.u8(1);
                hash.u32(color);
            }
            None => hash.u8(0),
        }
    }
    match &spec.shadow {
        Some(shadow) => {
            hash.u8(1);
            hash.u32(shadow.color);
        }
        None => hash.u8(0),
    }
    match spec.stroke {
        Some(stroke) => {
            hash.u8(1);
            hash.u32(stroke.color);
        }
        None => hash.u8(0),
    }
    hash.finish()
}

// why: SkParagraph has no span backgrounds, so the painter fills each run's line boxes itself.
fn draw_text_backgrounds(canvas: &Canvas, paragraph: &Paragraph, spec: &ParagraphSpec) {
    for run in &spec.runs {
        let Some(background) = &run.style.background else {
            continue;
        };
        if run.end <= run.start {
            continue;
        }
        let mut paint = SkPaint::default();
        paint.set_anti_alias(true);
        paint.set_color(rgba_color(scene::Rgba::from_color(nsh_core::Color(background.color))));
        let boxes = paragraph.get_rects_for_range(
            run.start as usize..run.end as usize,
            RectHeightStyle::Tight,
            RectWidthStyle::Tight,
        );
        for text_box in boxes {
            let rect = text_box.rect;
            let rect = SkRect::new(rect.left, rect.top - background.top, rect.right, rect.bottom + background.bottom);
            canvas.draw_rrect(rrect(rect, scene::Radii::uniform(background.radius)), &paint);
        }
    }
}

fn scheme_rest<'a>(key: &'a str, scheme: &str) -> Option<&'a str> {
    let prefix = key.get(..scheme.len())?;
    prefix.eq_ignore_ascii_case(scheme).then(|| &key[scheme.len()..])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerOpener {
    Save,
    LayerRestore,
    RestoreLayer,
}

fn apply_state_item(canvas: &Canvas, item: &DisplayItem) {
    match item {
        DisplayItem::Save => {
            canvas.save();
        }
        DisplayItem::Translate { x, y } => {
            canvas.translate((*x, *y));
        }
        DisplayItem::Concat(matrix) => match matrix.affine() {
            Some(affine) => {
                let matrix = SkMatrix::new_all(
                    affine.scale_x,
                    affine.skew_x,
                    affine.trans_x,
                    affine.skew_y,
                    affine.scale_y,
                    affine.trans_y,
                    0.0,
                    0.0,
                    1.0,
                );
                canvas.concat(&matrix);
            }
            None => {
                canvas.concat_44(&M44::col_major(&matrix.0));
            }
        },
        DisplayItem::ClipRect(rect) => {
            canvas.clip_rect(sk_rect(*rect), ClipOp::Intersect, true);
        }
        DisplayItem::ClipRRect { rect, radii } => {
            clip_rrect(canvas, *rect, *radii);
        }
        DisplayItem::ClipPath { shape } => {
            canvas.clip_path(&shape_path(shape), ClipOp::Intersect, shape.anti_alias);
        }
        _ => {}
    }
}

fn open_save_state(items: &[DisplayItem]) -> Vec<usize> {
    let mut frames: Vec<Vec<usize>> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        match item {
            DisplayItem::Save
            | DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. }
            | DisplayItem::SaveLayerShader { .. } => {
                frames.push(vec![i]);
            }
            DisplayItem::Restore | DisplayItem::RestoreLayer => {
                frames.pop();
            }
            DisplayItem::Translate { .. }
            | DisplayItem::Concat(_)
            | DisplayItem::ClipRect(_)
            | DisplayItem::ClipRRect { .. }
            | DisplayItem::ClipPath { .. } => {
                if let Some(top) = frames.last_mut() {
                    top.push(i);
                }
            }
            _ => {}
        }
    }
    frames.into_iter().flatten().collect()
}

fn common_balanced_prefix_from(start: usize, open_saves: usize, a: &[DisplayItem], b: &[DisplayItem]) -> usize {
    let limit = a.len().min(b.len());
    let mut stack: Vec<LayerOpener> = vec![LayerOpener::Save; open_saves];
    let mut backdrop_depth = 0usize;
    let mut safe_len = start;
    for i in start..limit {
        let item = &a[i];
        if !display_item_eq(item, &b[i]) {
            break;
        }
        match item {
            DisplayItem::Save => {
                stack.push(LayerOpener::Save);
            }
            DisplayItem::SaveLayerAlpha { .. }
            | DisplayItem::SaveLayerFilter { .. }
            | DisplayItem::SaveLayerBlend { .. }
            | DisplayItem::BackdropFilter { .. } => {
                stack.push(LayerOpener::LayerRestore);
            }
            DisplayItem::Restore => match stack.pop() {
                Some(LayerOpener::Save | LayerOpener::LayerRestore) => {}
                _ => break,
            },
            DisplayItem::SaveLayerShader { item } => {
                if item.shader.inputs().contains(ShaderInput::Backdrop) {
                    backdrop_depth = backdrop_depth.saturating_sub(1);
                }
                stack.push(LayerOpener::RestoreLayer);
            }
            DisplayItem::RestoreLayer => {
                if stack.pop() != Some(LayerOpener::RestoreLayer) {
                    break;
                }
            }
            DisplayItem::ShaderBackdrop { .. } => {
                backdrop_depth += 1;
            }
            DisplayItem::ShaderFill { item, .. } => {
                if item.shader.inputs().contains(ShaderInput::Backdrop) {
                    backdrop_depth = backdrop_depth.saturating_sub(1);
                }
            }
            DisplayItem::Translate { .. }
            | DisplayItem::Concat(_)
            | DisplayItem::ClipRect(_)
            | DisplayItem::ClipRRect { .. }
            | DisplayItem::ClipPath { .. } => {
                if stack.is_empty() {
                    break;
                }
            }
            DisplayItem::FillRect { .. }
            | DisplayItem::FillRRect(_)
            | DisplayItem::StrokeRRect(_)
            | DisplayItem::BoxShadow(_)
            | DisplayItem::Text(_)
            | DisplayItem::Image(_)
            | DisplayItem::FillPath(_)
            | DisplayItem::Canvas(_) => {}
        }
        if backdrop_depth == 0 && stack.iter().all(|opener| *opener == LayerOpener::Save) {
            safe_len = i + 1;
        }
    }
    safe_len
}

fn display_item_eq(a: &DisplayItem, b: &DisplayItem) -> bool {
    match a {
        DisplayItem::Save => matches!(b, DisplayItem::Save),
        DisplayItem::Restore => matches!(b, DisplayItem::Restore),
        DisplayItem::Translate { x, y } => {
            matches!(b, DisplayItem::Translate { x: bx, y: by } if x == bx && y == by)
        }
        DisplayItem::Concat(ma) => matches!(b, DisplayItem::Concat(mb) if ma == mb),
        DisplayItem::ClipRect(ra) => matches!(b, DisplayItem::ClipRect(rb) if ra == rb),
        DisplayItem::ClipRRect { rect, radii } => {
            matches!(b, DisplayItem::ClipRRect { rect: br, radii: brd } if rect == br && radii == brd)
        }
        DisplayItem::SaveLayerAlpha { alpha } => {
            matches!(b, DisplayItem::SaveLayerAlpha { alpha: ba } if alpha == ba)
        }
        DisplayItem::SaveLayerFilter { filters } => {
            matches!(b, DisplayItem::SaveLayerFilter { filters: bf } if filters == bf)
        }
        DisplayItem::FillRect { rect, paint } => {
            matches!(b, DisplayItem::FillRect { rect: br, paint: bp } if rect == br && paint == bp)
        }
        DisplayItem::FillRRect(fa) => matches!(b, DisplayItem::FillRRect(fb) if fa == fb),
        DisplayItem::StrokeRRect(sa) => matches!(b, DisplayItem::StrokeRRect(sb) if sa == sb),
        DisplayItem::BoxShadow(sa) => matches!(b, DisplayItem::BoxShadow(sb) if sa == sb),
        DisplayItem::Text(ta) => matches!(b, DisplayItem::Text(tb) if text_item_eq(ta, tb)),
        DisplayItem::Image(ia) => matches!(b, DisplayItem::Image(ib) if image_item_eq(ia, ib)),
        DisplayItem::SaveLayerBlend { alpha, blend } => {
            matches!(b, DisplayItem::SaveLayerBlend { alpha: ba, blend: bb } if alpha == ba && blend == bb)
        }
        DisplayItem::BackdropFilter { filters, alpha } => {
            matches!(b, DisplayItem::BackdropFilter { filters: bf, alpha: ba } if filters == bf && alpha == ba)
        }
        DisplayItem::ClipPath { shape } => matches!(b, DisplayItem::ClipPath { shape: sb } if shape == sb),
        DisplayItem::FillPath(fa) => matches!(b, DisplayItem::FillPath(fb) if fa == fb),
        DisplayItem::Canvas(ca) => matches!(b, DisplayItem::Canvas(cb) if canvas_item_eq(ca, cb)),
        DisplayItem::ShaderFill { item, radii } => {
            matches!(b, DisplayItem::ShaderFill { item: ib, radii: br } if radii == br && shader_item_eq(item, ib))
        }
        DisplayItem::ShaderBackdrop { item } => {
            matches!(b, DisplayItem::ShaderBackdrop { item: ib } if shader_item_eq(item, ib))
        }
        DisplayItem::SaveLayerShader { item } => {
            matches!(b, DisplayItem::SaveLayerShader { item: ib } if shader_item_eq(item, ib))
        }
        DisplayItem::RestoreLayer => matches!(b, DisplayItem::RestoreLayer),
    }
}

fn packed(color: scene::Rgba) -> u32 {
    u32::from_be_bytes([color.r, color.g, color.b, color.a])
}

fn text_item_eq(a: &TextItem, b: &TextItem) -> bool {
    a.origin == b.origin
        && a.size == b.size
        && a.scale == b.scale
        && a.color == b.color
        && a.opacity == b.opacity
        && a.center_y == b.center_y
        && a.outline == b.outline
        && a.fill == b.fill
        && text_layout_eq(&a.layout, &b.layout)
        && (Arc::ptr_eq(&a.text, &b.text) || *a.text == *b.text)
}

fn text_layout_eq(a: &nsh_core::TextLayout, b: &nsh_core::TextLayout) -> bool {
    if Arc::ptr_eq(&a.0, &b.0) {
        return true;
    }
    match (a.downcast::<ParagraphLayout>(), b.downcast::<ParagraphLayout>()) {
        (Some(la), Some(lb)) => {
            la.wrap_width == lb.wrap_width
                && la.text_width == lb.text_width
                && la.text_height == lb.text_height
                && la.raised_attachments == lb.raised_attachments
        }
        _ => false,
    }
}

fn image_item_eq(a: &ImageItem, b: &ImageItem) -> bool {
    a.rect == b.rect
        && a.radii == b.radii
        && (Arc::ptr_eq(&a.key, &b.key) || a.key == b.key)
        && a.fit == b.fit
        && a.natural_size == b.natural_size
        && a.position_x == b.position_x
        && a.position_y == b.position_y
        && a.opacity == b.opacity
        && a.tint == b.tint
        && a.blur == b.blur
        && a.pixelated == b.pixelated
        && opt_arc_slice_eq(&a.data, &b.data)
        && opt_arc_eq(&a.pixels, &b.pixels)
}

fn canvas_item_eq(a: &scene::CanvasItem, b: &scene::CanvasItem) -> bool {
    a.size == b.size
        && a.pixel_ratio == b.pixel_ratio
        && a.rtl == b.rtl
        && a.slots == b.slots
        && (Arc::ptr_eq(&a.drawing, &b.drawing) || a.drawing.ops == b.drawing.ops)
}

fn shader_item_eq(a: &scene::ShaderItem, b: &scene::ShaderItem) -> bool {
    a.shader == b.shader
        && (Arc::ptr_eq(&a.words, &b.words) || *a.words == *b.words)
        && a.size == b.size
        && a.scale == b.scale
        && a.time_s == b.time_s
        && a.progress == b.progress
        && a.overflow == b.overflow
        && a.render_scale == b.render_scale
        && a.role == b.role
        && a.clear == b.clear
        && match (&a.from, &b.from) {
            (None, None) => true,
            (Some(la), Some(lb)) => Arc::ptr_eq(la, lb) || display_list_eq(la, lb),
            _ => false,
        }
}

fn display_list_eq(a: &DisplayList, b: &DisplayList) -> bool {
    a.size() == b.size()
        && a.pixel_ratio() == b.pixel_ratio()
        && a.background() == b.background()
        && a.fonts() == b.fonts()
        && a.items().len() == b.items().len()
        && a.items().iter().zip(b.items()).all(|(ia, ib)| display_item_eq(ia, ib))
}

fn opt_arc_slice_eq(a: &Option<Arc<[u8]>>, b: &Option<Arc<[u8]>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a.as_ref() == b.as_ref(),
        _ => false,
    }
}

fn opt_arc_eq<T: PartialEq>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || **a == **b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use nsh_core::{
        AttributedText, Color, ResolvedTextStyle, TextEngine, TextSpan,
        geometry::{Percentage, Size, px},
        shader::{Shader, ShaderLayer, ShaderRole},
    };
    use nsh_scene::display::{
        AxisPosition, FillRRectItem, GradientStop, LinearGradient, Point, Radii, Rgba, Shadow, Size as SceneSize,
        StrokeRRectItem,
    };

    use super::*;
    use crate::SkiaTextEngine;

    #[test]
    fn end_lane_frame_prunes_expired_and_bounds_resident_skia_images() {
        let mut painter = Painter::new();
        let info = ImageInfo::new((1, 1), ColorType::RGBA8888, AlphaType::Premul, None);
        let make = || {
            let pixels = Arc::new(Pixels {
                width: 1,
                height: 1,
                rgba: Arc::new(vec![255, 0, 0, 255]).into(),
                premultiplied: true,
            });
            let image = images::raster_from_data(&info, Data::new_copy(&[255, 0, 0, 255]), 4).expect("image");
            (pixels, image)
        };
        let (live, image) = make();
        painter.skia_resident.insert(1, (Arc::downgrade(&live), image));
        painter.end_lane_frame();
        assert_eq!(painter.skia_resident.len(), 1);
        drop(live);
        painter.end_lane_frame();
        assert!(painter.skia_resident.is_empty());

        let mut held = Vec::new();
        for key in 0..(SKIA_RESIDENT_LIMIT + 4) {
            let (pixels, img) = make();
            painter.skia_resident.insert(key, (Arc::downgrade(&pixels), img));
            if key == 1 {
                let _ = painter.skia_resident.get(&0);
            }
            held.push(pixels);
        }
        assert_eq!(painter.skia_resident.len(), SKIA_RESIDENT_LIMIT);
        assert!(painter.skia_resident.peek(&1).is_none());
        assert!(painter.skia_resident.peek(&(SKIA_RESIDENT_LIMIT + 3)).is_some());
    }

    fn paint_fresh(list: &DisplayList, premul: bool) -> Vec<u8> {
        let width = list.size().width.round().max(1.0) as usize;
        let height = list.size().height.round().max(1.0) as usize;
        let mut out = vec![0u8; width * height * 4];
        let mut painter = Painter::new();
        if premul {
            painter.paint_premultiplied(list, &mut out).expect("paint premul");
        } else {
            painter.paint(list, &mut out).expect("paint");
        }
        out
    }

    fn paint_fresh_with_fonts(list: &DisplayList, registry: Arc<FontRegistry>, premul: bool) -> Vec<u8> {
        let width = list.size().width.round().max(1.0) as usize;
        let height = list.size().height.round().max(1.0) as usize;
        let mut out = vec![0u8; width * height * 4];
        let mut painter = Painter::new();
        painter.set_font_registry(registry);
        if premul {
            painter.paint_premultiplied(list, &mut out).expect("paint premul");
        } else {
            painter.paint(list, &mut out).expect("paint");
        }
        out
    }

    fn text_display_item(engine: &SkiaTextEngine, label: &str, x: f32, y: f32, color: Color) -> DisplayItem {
        let style = ResolvedTextStyle { font_size: px(16.0), color, ..Default::default() };
        let utf16_end: u32 = label.chars().map(|c| c.len_utf16() as u32).sum();
        let text = AttributedText {
            text: label.to_owned(),
            spans: vec![TextSpan { start: 0, end: utf16_end, style }],
            ..Default::default()
        };
        let prepared = engine.prepare(&text);
        let box_size = Size::new(px(120.0), px(30.0));
        let layout = engine.layout(&prepared, box_size);
        DisplayItem::Text(Box::new(TextItem {
            origin: Point::new(x, y),
            size: SceneSize::new(box_size.width.0, box_size.height.0),
            scale: 1.0,
            layout,
            text: Arc::new(text),
            color: None,
            opacity: 1.0,
            center_y: false,
            outline: None,
            fill: None,
        }))
    }

    fn animated_scene(engine: &SkiaTextEngine, frame: u32, background: Rgba) -> DisplayList {
        let mut list = DisplayList::new(SceneSize::new(160.0, 120.0), 1.0, background);
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(4.0, 4.0, 152.0, 112.0),
            radii: scene::Radii::uniform(12.0),
            paint: Fill::Linear(Box::new(LinearGradient {
                start: Point::new(0.0, 0.0),
                end: Point::new(160.0, 120.0),
                stops: vec![
                    GradientStop::new(0.0, Rgba::new(20, 30, 60, 255)),
                    GradientStop::new(1.0, Rgba::new(45, 70, 110, 255)),
                ],
                repeat: None,
            })),
        })));
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 10.0, y: 12.0 });
        list.push(DisplayItem::BoxShadow(Box::new(Shadow {
            rect: SceneRect::new(0.0, 0.0, 80.0, 40.0),
            radii: Radii::uniform(8.0),
            offset_x: 2.0,
            offset_y: 3.0,
            blur: 6.0,
            spread: 0.0,
            color: Rgba::new(0, 0, 0, 120),
            inset: false,
        })));
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(0.0, 0.0, 80.0, 40.0),
            radii: Radii::uniform(8.0),
            paint: Fill::solid(Rgba::new(35, 95, 195, 220)),
        })));
        list.push(DisplayItem::StrokeRRect(Box::new(StrokeRRectItem {
            rect: SceneRect::new(0.0, 0.0, 80.0, 40.0),
            radii: Radii::uniform(8.0),
            stroke: BorderStroke::uniform(2.0, Rgba::new(255, 255, 255, 180)),
        })));
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::SaveLayerAlpha { alpha: 0.75 });
        list.push(text_display_item(engine, "Static Title", 14.0, 18.0, Color::rgba(240, 244, 255, 255)));
        list.push(DisplayItem::Restore);

        let x = 16.0 + (frame as f32) * 14.0;
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(x, 66.0, 36.0, 28.0),
            radii: Radii::uniform(6.0),
            paint: Fill::solid(Rgba::new(240, 90, 50, 180)),
        })));
        list.push(text_display_item(engine, &format!("F{frame}"), x + 4.0, 70.0, Color::rgba(255, 255, 255, 255)));
        list
    }

    #[test]
    fn static_prefix_cache_hits_and_is_bit_identical_for_unpremul_and_premul() {
        let engine = SkiaTextEngine::new();
        for (premul, background) in [
            (false, Rgba::new(10, 12, 16, 255)),
            (true, Rgba::new(10, 12, 16, 255)),
            (false, Rgba::TRANSPARENT),
            (true, Rgba::new(20, 40, 60, 128)),
        ] {
            let mut painter = Painter::new();
            let len = 160 * 120 * 4;
            let mut out = vec![0u8; len];
            for frame in 0..5 {
                let list = animated_scene(&engine, frame, background);
                if premul {
                    painter.paint_premultiplied(&list, &mut out).expect("paint premul");
                } else {
                    painter.paint(&list, &mut out).expect("paint");
                }
                let expected = paint_fresh(&list, premul);
                assert_eq!(out, expected, "frame {frame} differs (premul={premul})");
                match frame {
                    0 => {
                        assert_eq!(painter.prefix_snapshots, 0);
                        assert_eq!(painter.prefix_hits, 0);
                    }
                    1 => {
                        assert_eq!(painter.prefix_snapshots, 1);
                        assert_eq!(painter.prefix_hits, 0);
                    }
                    _ => {
                        assert_eq!(painter.prefix_snapshots, 1);
                        assert_eq!(painter.prefix_hits, (frame - 1) as usize);
                    }
                }
            }
        }
    }

    #[test]
    fn prefix_cache_skips_whole_frame_repeats_and_tiny_prefixes() {
        let engine = SkiaTextEngine::new();
        let whole_repeat = animated_scene(&engine, 0, Rgba::BLACK);
        let mut painter = Painter::new();
        let mut out = vec![0u8; 160 * 120 * 4];
        for _ in 0..3 {
            painter.paint(&whole_repeat, &mut out).expect("paint");
            assert_eq!(out, paint_fresh(&whole_repeat, false));
        }
        assert_eq!(painter.prefix_snapshots, 0);
        assert_eq!(painter.prefix_hits, 0);

        let mut tiny_painter = Painter::new();
        let mut tiny_out = vec![0u8; 64 * 64 * 4];
        for frame in 0..4 {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            for i in 0..3 {
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(i as f32 * 8.0, 4.0, 6.0, 6.0),
                    paint: Fill::solid(Rgba::WHITE),
                });
            }
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(frame as f32 * 8.0, 24.0, 12.0, 12.0),
                paint: Fill::solid(Rgba::new(255, 0, 0, 255)),
            });
            tiny_painter.paint(&list, &mut tiny_out).expect("paint tiny");
            assert_eq!(tiny_out, paint_fresh(&list, false));
        }
        assert_eq!(tiny_painter.prefix_snapshots, 0);
        assert_eq!(tiny_painter.prefix_hits, 0);
    }

    #[test]
    fn prefix_cache_respects_save_restore_and_root_transform_boundaries() {
        let mut painter = Painter::new();
        let mut out = vec![0u8; 64 * 64 * 4];
        for frame in 0..4 {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: 4.0, y: 4.0 });
            for i in 0..4 {
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(i as f32 * 6.0, 0.0, 5.0, 5.0),
                    paint: Fill::solid(Rgba::new(80, 180, 255, 255)),
                });
            }
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(frame as f32 * 8.0, 16.0, 10.0, 10.0),
                paint: Fill::solid(Rgba::new(255, 120, 40, 255)),
            });
            list.push(DisplayItem::Restore);
            painter.paint(&list, &mut out).expect("paint open save");
            assert_eq!(out, paint_fresh(&list, false));
        }
        assert_eq!(painter.prefix_snapshots, 1);
        assert_eq!(painter.prefix_hits, 2);

        let mut nested_painter = Painter::new();
        for frame in 0..4 {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            list.push(DisplayItem::Save);
            list.push(DisplayItem::ClipRRect {
                rect: SceneRect::new(2.0, 2.0, 58.0, 58.0),
                radii: scene::Radii::uniform(6.0),
            });
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: 6.0, y: 4.0 });
            let mut rot = nsh_scene::display::Matrix::IDENTITY;
            let angle = 0.15_f32;
            rot.0[0] = angle.cos();
            rot.0[1] = angle.sin();
            rot.0[4] = -angle.sin();
            rot.0[5] = angle.cos();
            list.push(DisplayItem::Concat(Box::new(rot)));
            list.push(DisplayItem::ClipRect(SceneRect::new(0.0, 0.0, 52.0, 52.0)));
            for i in 0..3 {
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(i as f32 * 6.0, 0.0, 5.0, 5.0),
                    paint: Fill::solid(Rgba::new(80, 180, 255, 255)),
                });
            }
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: 0.0, y: 20.0 });
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(0.0, 0.0, 8.0, 8.0),
                paint: Fill::solid(Rgba::new(120, 220, 120, 255)),
            });
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(frame as f32 * 6.0, 16.0, 12.0, 12.0),
                paint: Fill::solid(Rgba::new(255, 120, 40, 255)),
            });
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);
            nested_painter.paint(&list, &mut out).expect("paint nested open saves");
            assert_eq!(out, paint_fresh(&list, false));
        }
        assert_eq!(nested_painter.prefix_snapshots, 1);
        assert_eq!(nested_painter.prefix_hits, 2);

        let mut layer_painter = Painter::new();
        for frame in 0..4 {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
            for i in 0..4 {
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(i as f32 * 6.0, 0.0, 5.0, 5.0),
                    paint: Fill::solid(Rgba::new(80, 180, 255, 255)),
                });
            }
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(frame as f32 * 8.0, 16.0, 10.0, 10.0),
                paint: Fill::solid(Rgba::new(255, 120, 40, 255)),
            });
            list.push(DisplayItem::Restore);
            layer_painter.paint(&list, &mut out).expect("paint open save layer");
            assert_eq!(out, paint_fresh(&list, false));
        }
        assert_eq!(layer_painter.prefix_snapshots, 0);
        assert_eq!(layer_painter.prefix_hits, 0);

        let mut root_painter = Painter::new();
        for frame in 0..4 {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            list.push(DisplayItem::ClipRect(SceneRect::new(2.0, 2.0, 60.0, 60.0)));
            for i in 0..4 {
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(i as f32 * 6.0, 0.0, 5.0, 5.0),
                    paint: Fill::solid(Rgba::new(80, 180, 255, 255)),
                });
            }
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(frame as f32 * 8.0, 16.0, 10.0, 10.0),
                paint: Fill::solid(Rgba::new(255, 120, 40, 255)),
            });
            root_painter.paint(&list, &mut out).expect("paint root clip");
            assert_eq!(out, paint_fresh(&list, false));
        }
        assert_eq!(root_painter.prefix_snapshots, 0);
        assert_eq!(root_painter.prefix_hits, 0);
    }

    #[test]
    fn prefix_cache_invalidates_on_key_changes_and_pixel_updates() {
        let registry = Arc::new(FontRegistry::new(false));
        let engine = SkiaTextEngine::with_fonts(registry.clone());
        let mut painter = Painter::new();
        painter.set_font_registry(registry.clone());

        let mut out_160 = vec![0u8; 160 * 120 * 4];
        for frame in 0..3 {
            let list = animated_scene(&engine, frame, Rgba::BLACK);
            painter.paint(&list, &mut out_160).expect("paint");
            assert_eq!(out_160, paint_fresh_with_fonts(&list, registry.clone(), false));
        }
        assert_eq!(painter.prefix_hits, 1);

        let hits_before = painter.prefix_hits;
        let bg_changed = animated_scene(&engine, 3, Rgba::new(30, 30, 30, 255));
        painter.paint(&bg_changed, &mut out_160).expect("paint changed bg");
        assert_eq!(painter.prefix_hits, hits_before);
        assert_eq!(out_160, paint_fresh_with_fonts(&bg_changed, registry.clone(), false));

        let premul_list = animated_scene(&engine, 4, Rgba::new(30, 30, 30, 255));
        painter.paint_premultiplied(&premul_list, &mut out_160).expect("paint premul");
        assert_eq!(painter.prefix_hits, hits_before);
        assert_eq!(out_160, paint_fresh_with_fonts(&premul_list, registry.clone(), true));

        let mut resized = DisplayList::new(SceneSize::new(120.0, 90.0), 1.0, Rgba::BLACK);
        resized.push(DisplayItem::FillRect {
            rect: SceneRect::new(0.0, 0.0, 40.0, 40.0),
            paint: Fill::solid(Rgba::WHITE),
        });
        let mut out_120 = vec![0u8; 120 * 90 * 4];
        painter.paint(&resized, &mut out_120).expect("paint resized");
        assert_eq!(painter.prefix_hits, hits_before);
        assert_eq!(out_120, paint_fresh(&resized, false));

        registry.register(include_bytes!("../../supermotion/tests/fixtures/fonts/Custom.ttf")).expect("register font");
        let font_v0 = animated_scene(&engine, 0, Rgba::BLACK);
        let mut font_v1_a = animated_scene(&engine, 1, Rgba::BLACK);
        font_v1_a.set_fonts(1);
        let mut font_v1_b = animated_scene(&engine, 2, Rgba::BLACK);
        font_v1_b.set_fonts(1);
        let mut font_v1_c = animated_scene(&engine, 3, Rgba::BLACK);
        font_v1_c.set_fonts(1);

        painter.paint(&font_v0, &mut out_160).expect("v0");
        let hits_before_font = painter.prefix_hits;
        painter.paint(&font_v1_a, &mut out_160).expect("v1 a");
        assert_eq!(painter.prefix_hits, hits_before_font);
        assert_eq!(out_160, paint_fresh_with_fonts(&font_v1_a, registry.clone(), false));
        painter.paint(&font_v1_b, &mut out_160).expect("v1 b");
        assert_eq!(out_160, paint_fresh_with_fonts(&font_v1_b, registry.clone(), false));
        painter.paint(&font_v1_c, &mut out_160).expect("v1 c");
        assert_eq!(painter.prefix_hits, hits_before_font + 1);
        assert_eq!(out_160, paint_fresh_with_fonts(&font_v1_c, registry.clone(), false));

        let mut px_painter = Painter::new();
        let mut px_out = vec![0u8; 64 * 64 * 4];
        let pixel_list = |rgba: [u8; 4], suffix_x: f32| {
            let mut list = DisplayList::new(SceneSize::new(64.0, 64.0), 1.0, Rgba::BLACK);
            list.push(DisplayItem::SaveLayerBlend { alpha: 0.9, blend: LayerBlend::Css(nsh_core::BlendMode::Normal) });
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(2.0, 2.0, 20.0, 20.0),
                paint: Fill::solid(Rgba::new(40, 80, 120, 255)),
            });
            list.push(DisplayItem::BackdropFilter { filters: vec![LayerFilter::Blur { sigma: 1.0 }], alpha: 0.5 });
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Image(Box::new(ImageItem {
                rect: SceneRect::new(8.0, 8.0, 16.0, 16.0),
                radii: Radii::default(),
                key: Arc::from("shared-gpu-key"),
                data: None,
                fit: ImageFit::Stretch,
                natural_size: None,
                position_x: AxisPosition::CENTER,
                position_y: AxisPosition::CENTER,
                opacity: 1.0,
                tint: None,
                blur: 0.0,
                pixelated: false,
                pixels: Some(Arc::new(Pixels {
                    width: 2,
                    height: 2,
                    rgba: Arc::new(rgba.repeat(4)).into(),
                    premultiplied: false,
                })),
            })));
            list.push(DisplayItem::FillRect {
                rect: SceneRect::new(suffix_x, 40.0, 10.0, 10.0),
                paint: Fill::solid(Rgba::WHITE),
            });
            list
        };
        let p0 = pixel_list([255, 0, 0, 255], 0.0);
        let p1 = pixel_list([255, 0, 0, 255], 10.0);
        let p1_hit = pixel_list([255, 0, 0, 255], 15.0);
        let p2 = pixel_list([0, 255, 0, 255], 20.0);
        px_painter.paint(&p0, &mut px_out).expect("p0");
        px_painter.paint(&p1, &mut px_out).expect("p1");
        assert_eq!(px_out, paint_fresh(&p1, false));
        px_painter.paint(&p1_hit, &mut px_out).expect("p1 hit");
        assert_eq!(px_painter.prefix_hits, 1);
        assert_eq!(px_out, paint_fresh(&p1_hit, false));
        px_painter.paint(&p2, &mut px_out).expect("p2");
        assert_eq!(px_painter.prefix_hits, 1);
        assert_eq!(px_out, paint_fresh(&p2, false));
    }

    fn gpu_painter() -> Option<Painter> {
        match Painter::with_gpu() {
            Ok(painter) => Some(painter),
            Err(error) => {
                if cfg!(target_os = "macos") {
                    panic!("a Mac has a Metal device: {error}");
                }
                None
            }
        }
    }

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let squared: f64 = a.iter().zip(b).map(|(&x, &y)| (f64::from(x) - f64::from(y)).powi(2)).sum();
        let mse = squared / a.len() as f64;
        if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() }
    }

    fn ssim(a: &[u8], b: &[u8], width: usize, height: usize) -> f64 {
        let luma = |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
        let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
        let mut total = 0.0;
        let mut windows = 0.0;
        for wy in (0..height.saturating_sub(7)).step_by(8) {
            for wx in (0..width.saturating_sub(7)).step_by(8) {
                let mut xs = [0.0; 64];
                let mut ys = [0.0; 64];
                for i in 0..64 {
                    let at = ((wy + i / 8) * width + wx + i % 8) * 4;
                    xs[i] = luma(&a[at..at + 4]);
                    ys[i] = luma(&b[at..at + 4]);
                }
                let (mx, my) = (xs.iter().sum::<f64>() / 64.0, ys.iter().sum::<f64>() / 64.0);
                let (mut vx, mut vy, mut cov) = (0.0, 0.0, 0.0);
                for i in 0..64 {
                    vx += (xs[i] - mx).powi(2) / 63.0;
                    vy += (ys[i] - my).powi(2) / 63.0;
                    cov += (xs[i] - mx) * (ys[i] - my) / 63.0;
                }
                total += ((2.0 * mx * my + c1) * (2.0 * cov + c2)) / ((mx * mx + my * my + c1) * (vx + vy + c2));
                windows += 1.0;
            }
        }
        total / windows
    }

    fn filtered_scene(frame: u32) -> DisplayList {
        let mut list = DisplayList::new(SceneSize::new(160.0, 120.0), 1.0, Rgba::new(12, 16, 24, 255));
        list.push(DisplayItem::BoxShadow(Box::new(Shadow {
            rect: SceneRect::new(20.0, 20.0, 60.0, 40.0),
            radii: Radii::uniform(10.0),
            offset_x: 4.0,
            offset_y: 6.0,
            blur: 24.0,
            spread: 2.0,
            color: Rgba::new(0, 0, 0, 160),
            inset: false,
        })));
        list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 6.0 }] });
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(20.0 + frame as f32 * 6.0, 20.0, 60.0, 40.0),
            radii: Radii::uniform(10.0),
            paint: Fill::solid(Rgba::new(240, 120, 40, 255)),
        })));
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::SaveLayerBlend { alpha: 1.0, blend: LayerBlend::Css(nsh_core::BlendMode::Normal) });
        list.push(DisplayItem::FillRect {
            rect: SceneRect::new(90.0, 60.0, 50.0, 40.0),
            paint: Fill::solid(Rgba::new(255, 255, 255, 90)),
        });
        list.push(DisplayItem::BackdropFilter { filters: vec![LayerFilter::Blur { sigma: 4.0 }], alpha: 1.0 });
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Restore);
        list
    }

    fn layered_scene(frame: u32) -> DisplayList {
        let mut list = DisplayList::new(SceneSize::new(200.0, 160.0), 1.0, Rgba::new(8, 10, 20, 255));
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 20.37 + frame as f32 * 9.13, y: 20.25 });
        list.push(DisplayItem::SaveLayerAlpha { alpha: 0.6 });
        list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 9.0 }] });
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(0.0, 0.0, 60.0, 60.0),
            radii: Radii::uniform(30.0),
            paint: Fill::solid(Rgba::new(14, 165, 233, 255)),
        })));
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 30.5 + frame as f32 * 7.0, y: 96.0 });
        list.push(DisplayItem::SaveLayerFilter {
            filters: vec![LayerFilter::DropShadow {
                offset_x: 3.0,
                offset_y: 4.0,
                sigma: 2.0,
                color: Rgba::new(0, 0, 0, 170),
            }],
        });
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(0.0, 0.0, 50.0, 30.0),
            radii: Radii::uniform(6.0),
            paint: Fill::solid(Rgba::new(240, 120, 40, 255)),
        })));
        list.push(DisplayItem::StrokeRRect(Box::new(StrokeRRectItem {
            rect: SceneRect::new(0.0, 0.0, 50.0, 30.0),
            radii: Radii::uniform(6.0),
            stroke: BorderStroke::uniform(2.0, Rgba::new(255, 255, 255, 200)),
        })));
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Restore);
        list
    }

    fn painters_for_layers() -> Vec<(&'static str, Painter)> {
        let mut painters = vec![("cpu", Painter::new())];
        painters.extend(gpu_painter().map(|gpu| ("gpu", gpu)));
        painters
    }

    fn fresh_like(kind: &str) -> Painter {
        if kind == "gpu" { gpu_painter().expect("a GPU painter") } else { Painter::new() }
    }

    fn tile_layer(pixel_ratio: f32) -> DisplayList {
        const TILE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="12" viewBox="0 0 20 12"><rect x="2" y="2" width="14" height="8" fill="#3366ff"/></svg>"##;
        let mut list = DisplayList::new(SceneSize::new(120.0, 80.0), pixel_ratio, Rgba::BLACK);
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 10.5, y: 8.0 });
        list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 1.5 }] });
        list.push(DisplayItem::Image(Box::new(ImageItem {
            rect: SceneRect::new(0.0, 0.0, 90.0, 60.0),
            radii: Radii::uniform(0.0),
            key: Arc::from("memory://ratio-tile"),
            data: Some(Arc::from(TILE.as_bytes())),
            fit: ImageFit::Center,
            natural_size: None,
            position_x: AxisPosition::CENTER,
            position_y: AxisPosition::CENTER,
            opacity: 1.0,
            tint: None,
            blur: 0.0,
            pixelated: false,
            pixels: None,
        })));
        list.push(DisplayItem::Restore);
        list.push(DisplayItem::Restore);
        list
    }

    #[test]
    fn a_cached_layer_repaints_when_the_pixel_ratio_changes() {
        let mut painter = Painter::new();
        let mut out = vec![0u8; 120 * 80 * 4];
        let mut fresh = vec![0u8; out.len()];
        painter.paint(&tile_layer(1.0), &mut out).expect("a paint at 1x");
        painter.paint(&tile_layer(2.0), &mut out).expect("a paint at 2x");
        Painter::new().paint(&tile_layer(2.0), &mut fresh).expect("a fresh paint at 2x");
        assert_eq!(painter.layers.misses, 2, "a new pixel ratio misses");
        assert!(out == fresh, "the layer is painted at the new pixel ratio");
    }

    #[test]
    fn a_cached_layer_past_the_i32_range_lands_inside_where_a_direct_draw_does() {
        let far = |caching: bool| {
            let mut list = DisplayList::new(SceneSize::new(200.0, 160.0), 1.0, Rgba::new(8, 10, 20, 255));
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: -3.0e9, y: 20.0 });
            list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 9.0 }] });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(3.0e9, 0.0, 512.0, 60.0),
                radii: Radii::uniform(20.0),
                paint: Fill::solid(Rgba::new(14, 165, 233, 255)),
            })));
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);
            let mut painter = Painter::new();
            painter.set_layer_caching(caching);
            let mut out = vec![0u8; 200 * 160 * 4];
            painter.paint(&list, &mut out).expect("a paint");
            (out, painter.layers.misses)
        };
        let ((cached, misses), (direct, _)) = (far(true), far(false));
        assert_eq!(misses, 1, "the far layer goes through the cache");
        let inside = |pixels: &[u8]| -> Vec<u8> {
            pixels.as_chunks::<{ 200 * 4 }>().0.iter().flat_map(|row| row[20 * 4..].to_vec()).collect()
        };
        let worst = inside(&cached).iter().zip(&inside(&direct)).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 2, "the cached layer is off by up to {worst} away from its blurred edge");
    }

    #[test]
    fn a_translated_filtered_layer_renders_once_and_hits_afterwards() {
        let mut painter = Painter::new();
        let mut out = vec![0u8; 200 * 160 * 4];
        for frame in 0..5 {
            painter.paint(&layered_scene(frame), &mut out).expect("a paint");
        }
        assert_eq!((painter.layers.misses, painter.layers.hits), (2, 8));
        assert_eq!(painter.layers.len(), 2);
    }

    #[test]
    fn a_cached_layer_paints_the_same_bytes_cold_and_warm() {
        for (kind, mut warm) in painters_for_layers() {
            let mut out = vec![0u8; 200 * 160 * 4];
            let mut cold = vec![0u8; 200 * 160 * 4];
            for frame in 0..4 {
                warm.paint(&layered_scene(frame), &mut out).expect("a warm paint");
                fresh_like(kind).paint(&layered_scene(frame), &mut cold).expect("a cold paint");
                assert!(out == cold, "{kind} frame {frame}: a hit paints what a miss does");
            }
            assert!(warm.layers.hits >= 6, "{kind}: {} hits", warm.layers.hits);
        }
    }

    #[test]
    fn a_cached_layer_stays_within_50_db_of_painting_it_directly() {
        for (kind, mut cached) in painters_for_layers() {
            let mut direct = fresh_like(kind);
            direct.set_layer_caching(false);
            let mut a = vec![0u8; 200 * 160 * 4];
            let mut b = vec![0u8; 200 * 160 * 4];
            for frame in 0..4 {
                cached.paint(&layered_scene(frame), &mut a).expect("a cached paint");
                direct.paint(&layered_scene(frame), &mut b).expect("a direct paint");
                let (db, similar) = (psnr(&a, &b), ssim(&a, &b, 200, 160));
                let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
                // why: Skia's x86_64 CPU blur and bilinear sampling differ from direct save_layer by up to 3 at 53 dB.
                assert!(
                    db >= 50.0 && similar >= 0.999 && worst <= 4,
                    "{kind} frame {frame}: {db:.2} dB, SSIM {similar:.5}, off by up to {worst}"
                );
            }
            assert_eq!(direct.layers.hits + direct.layers.misses, 0);
        }
    }

    #[test]
    fn the_gpu_painter_matches_the_cpu_painter_within_psnr_and_ssim() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let engine = SkiaTextEngine::new();
        let mut out = vec![0u8; 160 * 120 * 4];
        for frame in 0..3 {
            for list in [animated_scene(&engine, frame, Rgba::BLACK), filtered_scene(frame)] {
                gpu.paint(&list, &mut out).expect("a GPU paint");
                let cpu = paint_fresh(&list, false);
                let (db, similar) = (psnr(&out, &cpu), ssim(&out, &cpu, 160, 120));
                assert!(db >= 40.0 && similar >= 0.995, "frame {frame}: {db:.2} dB, SSIM {similar:.5}");
            }
        }
    }

    #[test]
    fn a_gpu_painter_with_its_prefix_cache_paints_the_bytes_a_fresh_one_does() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let engine = SkiaTextEngine::new();
        let mut out = vec![0u8; 160 * 120 * 4];
        let mut fresh = vec![0u8; 160 * 120 * 4];
        for frame in 0..5 {
            let list = animated_scene(&engine, frame, Rgba::new(10, 12, 16, 255));
            gpu.paint(&list, &mut out).expect("a GPU paint");
            gpu_painter().expect("a second GPU painter").paint(&list, &mut fresh).expect("a fresh GPU paint");
            assert_eq!(out, fresh, "frame {frame}");
        }
        assert_eq!(gpu.prefix_hits, 3);
    }

    #[test]
    fn a_gpu_blend_of_one_sub_frame_is_that_frame() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let list = filtered_scene(1);
        let mut painted = vec![0u8; 160 * 120 * 4];
        let mut blended = vec![0u8; 160 * 120 * 4];
        gpu.paint(&list, &mut painted).expect("a GPU paint");
        gpu.paint_blended(&[(list, 4)], 4, &mut blended).expect("a GPU blend");
        let worst = painted.iter().zip(&blended).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 1, "the blend differs by up to {worst}");
    }

    #[test]
    fn gpu_yuv_frames_match_the_cpu_conversion_of_the_premultiplied_paint_byte_for_byte() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let (width, height) = (160usize, 120usize);
        for seed in 1..4 {
            let list = filtered_scene(seed);
            let mut premultiplied = vec![0u8; width * height * 4];
            gpu.paint_premultiplied(&list, &mut premultiplied).expect("a premultiplied GPU paint");
            for planar in [false, true] {
                let mut expected = vec![0u8; width * height * 3 / 2];
                let convert =
                    if planar { nsh_media::yuv420p_from_premultiplied } else { nsh_media::nv12_from_premultiplied };
                convert(&premultiplied, width, height, &mut expected).expect("a CPU conversion");
                let mut on_gpu = vec![0u8; expected.len()];
                assert!(gpu.paint_yuv(&list, planar, &mut on_gpu).expect("a GPU YUV paint"), "160x120 fits");
                let off = expected.iter().zip(&on_gpu).filter(|(a, b)| a != b).count();
                assert_eq!(off, 0, "seed {seed}, planar {planar}: {off} bytes differ");
            }
        }
        let mut odd = vec![0u8; 162 * 120 * 3 / 2];
        let mut list = DisplayList::new(scene::Size::new(162.0, 120.0), 1.0, Rgba::BLACK);
        list.push(DisplayItem::FillRect {
            rect: SceneRect::new(0.0, 0.0, 10.0, 10.0),
            paint: Fill::solid(Rgba::WHITE),
        });
        assert!(!gpu.paint_yuv(&list, true, &mut odd).expect("a refusal"), "a width off the 8 pixel blocks falls back");
    }

    #[test]
    fn yuv_frames_read_after_later_frames_are_drawn_match_frames_read_at_once() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let on_vulkan = gpu.gpu_context().is_some_and(|shared| shared.backend() == wgpu::Backend::Vulkan);
        let lists: Vec<DisplayList> = (0..8).map(filtered_scene).collect();
        let expected: Vec<Vec<u8>> = lists
            .iter()
            .map(|list| {
                let mut out = vec![0u8; 160 * 120 * 3 / 2];
                assert!(gpu.paint_yuv(list, true, &mut out).expect("a YUV paint"));
                out
            })
            .collect();
        let caches = Painter::new_shared_caches();
        std::thread::scope(|scope| {
            for worker in 0..4usize {
                let (caches, lists, expected) = (&caches, &lists, &expected);
                scope.spawn(move || {
                    let check = |(index, read): (usize, YuvRead)| {
                        let mut out = vec![0u8; expected[index].len()];
                        read.finish(&mut out).expect("a read");
                        assert!(out == expected[index], "worker {worker}: frame {index} differs");
                    };
                    let mut painter = Painter::with_gpu().expect("a worker's painter");
                    painter.attach_shared_caches(caches);
                    let mut unread = VecDeque::new();
                    for step in 0..lists.len() * 3 {
                        let index = (step + worker) % lists.len();
                        let read = painter.paint_yuv_deferred(&lists[index], true).expect("a deferred paint");
                        assert_eq!(read.is_some(), on_vulkan);
                        unread.extend(read.map(|read| (index, read)));
                        if unread.len() > 3 {
                            unread.remove(1).into_iter().for_each(check);
                        }
                    }
                    drop(painter);
                    unread.into_iter().rev().for_each(check);
                });
            }
        });
    }

    #[test]
    fn a_painter_keeps_the_items_it_painted_without_copying_them() {
        let list = filtered_scene(1);
        let mut painter = Painter::new();
        let mut out = vec![0u8; 160 * 120 * 4];
        painter.paint(&list, &mut out).expect("a CPU paint");
        let held = painter.prev_list.as_ref().expect("the painted list").items.clone();
        assert!(Arc::ptr_eq(&held, &list.shared_items()), "the painter shares the list's items");
    }

    fn blend_parts(count: u32) -> (Vec<(DisplayList, u32)>, u32) {
        let parts: Vec<_> = (0..count).map(|index| (layered_scene(index), 1 + index % 3)).collect();
        let total = parts.iter().map(|(_, weight)| weight).sum();
        (parts, total)
    }

    fn cpu_blend(parts: &[(DisplayList, u32)], total: u32) -> Vec<u8> {
        let mut painter = Painter::new();
        let mut frame = vec![0u8; 200 * 160 * 4];
        let mut sums = vec![0u32; frame.len()];
        for (list, weight) in parts {
            painter.paint(list, &mut frame).expect("a CPU paint");
            crate::blend::accumulate(&frame, *weight, &mut sums, false);
        }
        crate::blend::resolve(&sums, total, &mut frame);
        frame
    }

    #[test]
    fn the_gpu_blend_stays_within_45_db_of_the_cpu_blend() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let (width, height) = (200usize, 160usize);
        for count in [1, 3, 9, 16] {
            let (parts, total) = blend_parts(count);
            let expected = cpu_blend(&parts, total);
            let mut blended = vec![0u8; expected.len()];
            gpu.paint_blended(&parts, total, &mut blended).expect("a GPU blend");
            let (db, similar) = (psnr(&blended, &expected), ssim(&blended, &expected, width, height));
            assert!(db >= 45.0 && similar >= 0.997, "{count} sub-frames: {db:.2} dB, SSIM {similar:.5}");
            let mut cpu_yuv = vec![0u8; width * height * 3 / 2];
            nsh_media::yuv420p_from_straight(&expected, width, height, &mut cpu_yuv).expect("a CPU conversion");
            let mut gpu_yuv = vec![0u8; cpu_yuv.len()];
            assert!(gpu.paint_blended_yuv(&parts, total, true, &mut gpu_yuv).expect("a YUV GPU blend"));
            let db = psnr(&gpu_yuv, &cpu_yuv);
            assert!(db >= 45.0, "{count} sub-frames in YUV: {db:.2} dB");
        }
    }

    #[test]
    fn gpu_blends_are_bit_identical_on_one_thread_and_on_four() {
        let Some(mut alone) = gpu_painter() else {
            return;
        };
        let counts = [1u32, 3, 5, 9, 16];
        let blend = |painter: &mut Painter, count: u32| {
            let (parts, total) = blend_parts(count);
            let mut rgba = vec![0u8; 200 * 160 * 4];
            let mut yuv = vec![0u8; 200 * 160 * 3 / 2];
            painter.paint_blended(&parts, total, &mut rgba).expect("an RGBA GPU blend");
            assert!(painter.paint_blended_yuv(&parts, total, false, &mut yuv).expect("a YUV GPU blend"));
            (rgba, yuv)
        };
        let expected: Vec<_> = counts.iter().map(|&count| blend(&mut alone, count)).collect();
        std::thread::scope(|scope| {
            for shift in 0..4 {
                let (expected, blend) = (&expected, &blend);
                scope.spawn(move || {
                    let mut painter = gpu_painter().expect("a GPU painter");
                    for step in 0..counts.len() * 2 {
                        let index = (step + shift) % counts.len();
                        let got = blend(&mut painter, counts[index]);
                        assert!(got == expected[index], "thread {shift}: {} sub-frames differ", counts[index]);
                    }
                });
            }
        });
    }

    #[test]
    fn a_gpu_blend_that_fails_mid_batch_flushes_what_it_drew() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let (mut parts, total) = blend_parts(5);
        parts[3].0.set_fonts(99);
        let mut out = vec![0u8; 200 * 160 * 4];
        assert!(gpu.paint_blended(&parts, total, &mut out).is_err());
        assert_eq!(gpu.lane.as_ref().expect("a lane").unflushed, 0, "every wrapped sub-frame is flushed");
        let (parts, total) = blend_parts(5);
        let mut fresh = vec![0u8; out.len()];
        gpu.paint_blended(&parts, total, &mut out).expect("a GPU blend after a failure");
        gpu_painter().expect("a GPU painter").paint_blended(&parts, total, &mut fresh).expect("a fresh GPU blend");
        assert!(out == fresh, "a blend after a failure paints what a fresh painter does");
    }

    #[test]
    fn a_gpu_yuv_blend_is_the_cpu_conversion_of_its_rgba_blend_byte_for_byte() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let (width, height) = (200usize, 160usize);
        for count in [1, 3, 5, 8, 9, 16] {
            let (parts, total) = blend_parts(count);
            let mut straight = vec![0u8; width * height * 4];
            gpu.paint_blended(&parts, total, &mut straight).expect("an RGBA GPU blend");
            for planar in [false, true] {
                let mut expected = vec![0u8; width * height * 3 / 2];
                let convert = if planar { nsh_media::yuv420p_from_straight } else { nsh_media::nv12_from_straight };
                convert(&straight, width, height, &mut expected).expect("a CPU conversion");
                let mut on_gpu = vec![0u8; expected.len()];
                assert!(gpu.paint_blended_yuv(&parts, total, planar, &mut on_gpu).expect("a YUV GPU blend"));
                let off = expected.iter().zip(&on_gpu).filter(|(a, b)| a != b).count();
                assert_eq!(off, 0, "{count} sub-frames, planar {planar}: {off} bytes differ");
            }
        }
    }

    fn shader_item(source: &str, role: ShaderRole, width: f32, height: f32) -> scene::ShaderItem {
        let shader = Shader::compile(source).expect("the program compiles");
        let layer = ShaderLayer::new(shader, &[], &mut Vec::new()).with_role(role).with_progress(Percentage(0.5), None);
        scene::ShaderItem {
            shader: layer.shader.clone(),
            words: layer.uniforms.clone(),
            size: SceneSize::new(width, height),
            scale: 1.0,
            time_s: 0.0,
            progress: layer.progress.0,
            overflow: 0.0,
            render_scale: 1.0,
            role: layer.role,
            from: None,
            clear: Rgba::TRANSPARENT,
        }
    }

    fn shader_scene(frame: u32) -> DisplayList {
        let shift = frame as f32 * 7.0;
        let mut list = DisplayList::new(SceneSize::new(160.0, 120.0), 1.0, Rgba::new(12, 16, 24, 255));
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(4.0 + shift, 6.0, 70.0, 50.0),
            radii: Radii::uniform(12.0),
            paint: Fill::solid(Rgba::new(240, 120, 40, 255)),
        })));
        let backdrop = shader_item(
            "fn shade(uv: vec2f) -> vec4f { return vec4f(1.0 - sample_backdrop(uv).rgb, 1.0); }",
            ShaderRole::Fill,
            60.0,
            40.0,
        );
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 10.0, y: 10.0 });
        list.push(DisplayItem::ShaderBackdrop { item: Box::new(backdrop.clone()) });
        list.push(DisplayItem::ShaderFill { item: Box::new(backdrop), radii: Radii::uniform(8.0) });
        list.push(DisplayItem::Restore);
        let mut effect = shader_item(
            "fn shade(uv: vec2f) -> vec4f { let c = sample_content(uv); return vec4f(c.g, c.b, c.r, c.a); }",
            ShaderRole::Effect,
            60.0,
            50.0,
        );
        effect.overflow = 4.0;
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 86.0, y: 8.0 });
        list.push(DisplayItem::SaveLayerShader { item: Box::new(effect) });
        list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(shift * 0.5, 4.0, 44.0, 40.0),
            radii: Radii::uniform(14.0),
            paint: Fill::solid(Rgba::new(56, 189, 248, 255)),
        })));
        list.push(DisplayItem::RestoreLayer);
        list.push(DisplayItem::Restore);
        let mut before = DisplayList::new(SceneSize::new(120.0, 48.0), 1.0, Rgba::TRANSPARENT);
        before.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: SceneRect::new(0.0, 0.0, 120.0, 48.0),
            radii: Radii::uniform(10.0),
            paint: Fill::solid(Rgba::new(120, 40, 220, 255)),
        })));
        let mut transition = shader_item(
            "fn shade(uv: vec2f) -> vec4f { return mix(sample_from(uv), sample_to(uv), uv.x); }",
            ShaderRole::Transition,
            120.0,
            48.0,
        );
        transition.from = Some(Arc::new(before));
        list.push(DisplayItem::Save);
        list.push(DisplayItem::Translate { x: 20.0, y: 64.0 });
        list.push(DisplayItem::SaveLayerShader { item: Box::new(transition) });
        list.push(DisplayItem::FillRect {
            rect: SceneRect::new(shift, 0.0, 80.0, 48.0),
            paint: Fill::solid(Rgba::new(40, 220, 120, 255)),
        });
        list.push(DisplayItem::RestoreLayer);
        list.push(DisplayItem::Restore);
        list
    }

    #[test]
    fn a_gpu_painter_composites_shader_frames_without_reading_them_back() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let shaders = Gpu::lazy();
        gpu.set_gpu(Arc::clone(&shaders));
        let mut cpu = Painter::new();
        cpu.set_gpu(Arc::clone(&shaders));
        let (mut out, mut expected, mut fresh) =
            (vec![0u8; 160 * 120 * 4], vec![0u8; 160 * 120 * 4], vec![0u8; 160 * 120 * 4]);
        for frame in 0..3 {
            let list = shader_scene(frame);
            gpu.paint(&list, &mut out).expect("a GPU paint");
            cpu.paint(&list, &mut expected).expect("a CPU paint");
            let (db, similar) = (psnr(&out, &expected), ssim(&out, &expected, 160, 120));
            assert!(db >= 40.0 && similar >= 0.995, "frame {frame}: {db:.2} dB, SSIM {similar:.5}");
            let mut other = gpu_painter().expect("a second GPU painter");
            other.set_gpu(Arc::clone(&shaders));
            other.paint(&list, &mut fresh).expect("a fresh GPU paint");
            assert_eq!(out, fresh, "frame {frame} is deterministic");
        }
        assert_eq!(gpu.shader_readbacks, 0, "the GPU painter keeps every shader picture on the GPU");
        assert!(cpu.shader_readbacks > 0);
    }

    #[test]
    fn a_cpu_painter_does_not_blend() {
        let list = filtered_scene(0);
        let mut out = vec![0u8; 160 * 120 * 4];
        let error = Painter::new().paint_blended(&[(list, 1)], 1, &mut out).expect_err("a CPU painter refuses");
        assert_eq!(error.code(), crate::code::GPU_RENDERER);
    }
    struct Resident {
        calls: std::sync::atomic::AtomicUsize,
        answer: Result<wgpu::Texture, String>,
    }

    impl TextureSource for Resident {
        fn texture(&self, _pixels: &Arc<Pixels>, _shared: &SharedGpuContext) -> Option<Result<wgpu::Texture, String>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some(self.answer.clone())
        }
    }

    fn resident(
        painter: &mut Painter,
        answer: impl FnOnce(&wgpu::Device) -> Result<wgpu::Texture, String>,
    ) -> Arc<Resident> {
        let device = painter.lane_mut().shared().device();
        let source = Arc::new(Resident { calls: Default::default(), answer: answer(device) });
        painter.set_texture_source(source.clone());
        source
    }

    fn picture_texture(device: &wgpu::Device) -> Result<wgpu::Texture, String> {
        Ok(device.create_texture(&wgpu::TextureDescriptor {
            label: Some("a resident picture"),
            size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: crate::gpu::SHARED_TEXTURE_USAGES,
            view_formats: &[],
        }))
    }

    fn resident_image_list() -> DisplayList {
        let mut list = DisplayList::new(SceneSize::new(16.0, 16.0), 1.0, Rgba::BLACK);
        list.push(DisplayItem::Image(Box::new(ImageItem {
            rect: SceneRect::new(0.0, 0.0, 16.0, 16.0),
            radii: Radii::default(),
            key: Arc::from("a resident picture"),
            data: None,
            fit: ImageFit::Stretch,
            natural_size: None,
            position_x: AxisPosition::CENTER,
            position_y: AxisPosition::CENTER,
            opacity: 1.0,
            tint: None,
            blur: 0.0,
            pixelated: false,
            pixels: Some(Arc::new(Pixels {
                width: 4,
                height: 4,
                rgba: Arc::new(vec![255; 64]).into(),
                premultiplied: true,
            })),
        })));
        list
    }

    #[test]
    fn a_texture_source_that_fails_fails_the_gpu_paint() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        resident(&mut gpu, |_| Err("the scene's texture is gone".to_owned()));
        let error = gpu.paint(&resident_image_list(), &mut vec![0u8; 16 * 16 * 4]).expect_err("the paint fails");
        assert_eq!(error.code(), crate::code::GPU_RENDERER);
        assert!(error.to_string().contains("the scene's texture is gone"), "{error}");
    }

    #[test]
    fn a_texture_skia_cannot_wrap_is_drawn_from_pixels_made_outside_the_queue_lock() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let shared = gpu.lane_mut().shared();
        resident(&mut gpu, picture_texture);
        let made_under_lock = Arc::new(Mutex::new(Vec::new()));
        let seen = made_under_lock.clone();
        let mut list = resident_image_list();
        list.visit_mut(&mut |item| {
            let DisplayItem::Image(image) = item else { return };
            let seen = seen.clone();
            let rgba = scene::PixelBytes::lazy(move || {
                seen.lock().unwrap().push(shared.holds_any_queue());
                Ok([10, 200, 30, 255].repeat(16))
            });
            image.pixels = Some(Arc::new(Pixels { width: 4, height: 4, rgba, premultiplied: true }));
        });
        let mut out = vec![0u8; 16 * 16 * 4];
        crate::gpu_lane::REFUSE_TO_WRAP.set(true);
        gpu.paint(&list, &mut out).expect("a paint from the pixels");
        assert_eq!(*made_under_lock.lock().unwrap(), [false], "made once, with no queue lock held");
        assert!(out.as_chunks::<4>().0.iter().all(|pixel| *pixel == [10, 200, 30, 255]), "the picture is still drawn");
    }

    #[test]
    fn a_resident_image_is_asked_for_its_texture_once_a_frame() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let source = resident(&mut gpu, picture_texture);
        gpu.paint(&resident_image_list(), &mut vec![0u8; 16 * 16 * 4]).expect("a GPU paint");
        assert_eq!(source.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn a_failed_gpu_paint_lets_go_of_the_textures_it_borrowed() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        resident(&mut gpu, picture_texture);
        let mut list = resident_image_list();
        list.push(DisplayItem::RestoreLayer);
        gpu.paint(&list, &mut vec![0u8; 16 * 16 * 4]).expect_err("a RestoreLayer with no layer fails");
        assert!(gpu.lane_mut().held.is_empty(), "{} textures held", gpu.lane_mut().held.len());
    }

    #[test]
    fn a_gpu_blend_ends_one_frame_for_all_its_sub_frames() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let parts: Vec<(DisplayList, u32)> = (0..4).map(|frame| (filtered_scene(frame), 1)).collect();
        gpu.paint_blended(&parts, 4, &mut vec![0u8; 160 * 120 * 4]).expect("a GPU blend");
        assert_eq!(gpu.lane_mut().frame, 1);
    }
    #[test]
    fn a_gpu_lane_hands_a_picture_texture_out_again_once_its_frame_is_over() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let lane = gpu.lane_mut();
        let first = lane.shared_texture((8, 8));
        lane.release_held();
        assert_eq!(lane.shared_texture((8, 8)), first);
        assert_ne!(lane.shared_texture((8, 8)), first, "a texture in use this frame is not handed out twice");
    }

    #[test]
    fn unrepeated_filtered_layers_in_gpu_blend_skip_layer_cache_and_match_uncached() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let parts: Vec<(DisplayList, u32)> = (0..4)
            .map(|i| {
                let mut list = DisplayList::new(SceneSize::new(200.0, 140.0), 1.0, Rgba::BLACK);
                list.push(DisplayItem::Save);
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(0.0, 0.0, 200.0, 140.0),
                    paint: Fill::Solid(Rgba::new(4, 7, 16, 255)),
                });
                list.push(DisplayItem::Save);
                list.push(DisplayItem::Translate { x: 20.0 + i as f32 * 6.5, y: 20.0 });
                list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
                list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 10.0 }] });
                list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                    rect: SceneRect::new(0.0, 0.0, 40.0, 40.0),
                    radii: Radii::uniform(20.0),
                    paint: Fill::Solid(Rgba::new(14, 165, 233, 255)),
                })));
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Save);
                list.push(DisplayItem::Translate { x: 80.5 + i as f32 * 3.25, y: 30.0 });
                list.push(DisplayItem::SaveLayerFilter {
                    filters: vec![
                        LayerFilter::Blur { sigma: 2.0 + i as f32 * 1.5 },
                        LayerFilter::DropShadow {
                            offset_x: -4.0 + i as f32 * 2.0,
                            offset_y: 6.0,
                            sigma: 5.0,
                            color: Rgba::new(0, 0, 0, 180),
                        },
                    ],
                });
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(0.0, 0.0, 60.0, 60.0),
                    paint: Fill::Solid(Rgba::new(240, 100, 60, 255)),
                });
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                (list, 1)
            })
            .collect();
        let mut out_cached = vec![0u8; 200 * 140 * 4];
        gpu.paint_blended(&parts, 4, &mut out_cached).expect("blended");
        assert_eq!(gpu.layers.len(), 1, "only the repeated orb layer enters LayerCache, not the 4 animated layers");
        assert_eq!(gpu.layers.hits, 3, "the repeated orb hits on subframes 1..4");

        let Some(mut baseline) = gpu_painter() else {
            return;
        };
        baseline.set_layer_caching(false);
        let mut out_base = vec![0u8; 200 * 140 * 4];
        baseline.paint_blended(&parts, 4, &mut out_base).expect("baseline blended");
        let max_diff = out_cached.iter().zip(&out_base).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        let mse: f64 =
            out_cached.iter().zip(&out_base).map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2)).sum::<f64>()
                / out_cached.len() as f64;
        let psnr = if mse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 / mse).log10() };
        assert!(psnr >= 50.0 && max_diff <= 4, "vs uncached blend: {psnr:.2} dB, max diff {max_diff}");
    }

    #[test]
    fn pack_atlas_shelves_ignores_unpacked_wrapped_shelf() {
        let sizes = [(600u32, 600u32), (600, 600)];
        let (placed, used_w, used_h) = pack_atlas_shelves(&sizes, 1000, 1000);
        assert_eq!(placed.len(), 1);
        assert_eq!(used_w, 600);
        assert_eq!(used_h, 600);
    }

    #[test]
    fn a_transition_paints_its_from_picture_once_for_all_its_frames() {
        let shaders = Gpu::lazy();
        if !shaders.available() {
            return;
        }
        let mut cpu = Painter::new();
        cpu.set_gpu(Arc::clone(&shaders));
        let mut out = vec![0u8; 160 * 120 * 4];
        cpu.paint(&shader_scene(0), &mut out).expect("a CPU paint");
        let first = cpu.shader_readbacks;
        cpu.paint(&shader_scene(1), &mut out).expect("a CPU paint");
        assert_eq!(cpu.shader_readbacks - first, first - 1, "the second frame reuses the from picture");
        let mut fresh = Painter::new();
        fresh.set_gpu(shaders);
        let mut expected = vec![0u8; 160 * 120 * 4];
        fresh.paint(&shader_scene(1), &mut expected).expect("a fresh CPU paint");
        assert_eq!(out, expected);
    }

    #[test]
    fn from_picture_place_key_normalizes_negative_zero_and_rejects_nan() {
        let neg = Place { x: -0.0, y: 0.0, zoom: (1.0, -0.0) };
        let pos = Place { x: 0.0, y: -0.0, zoom: (1.0, 0.0) };
        assert!(neg.key().is_some());
        assert_eq!(neg.key(), pos.key());
        assert_ne!(
            Place { x: 1.0, y: 2.0, zoom: (3.0, 4.0) }.key(),
            Place { x: 1.0, y: 2.0, zoom: (3.0, 4.0 + f32::EPSILON * 4.0) }.key()
        );
        assert_eq!(Place { x: f32::NAN, y: 0.0, zoom: (1.0, 1.0) }.key(), None);
        assert_eq!(Place { x: 0.0, y: f32::NAN, zoom: (1.0, 1.0) }.key(), None);
        assert_eq!(Place { x: 0.0, y: 0.0, zoom: (f32::NAN, 1.0) }.key(), None);
        assert_eq!(Place { x: 0.0, y: 0.0, zoom: (1.0, f32::NAN) }.key(), None);
    }

    #[test]
    fn from_picture_cache_evicts_oldest_entry_fifo() {
        let mut painter = Painter::new();
        let clear = Rgba::new(0, 0, 0, 0);
        let place = Place { x: 0.0, y: 0.0, zoom: (1.0, 1.0) };
        let lists: Vec<Arc<DisplayList>> = (0..=FROM_PICTURES)
            .map(|i| Arc::new(DisplayList::new(SceneSize::new(8.0, 8.0), 1.0, Rgba::new(i as u8, 0, 0, 255))))
            .collect();
        for list in &lists {
            painter.transition_from(list, 8, 8, place, clear).expect("from picture");
        }
        assert_eq!(painter.from_pictures.len(), FROM_PICTURES);
        let before = painter.shader_readbacks;
        let neg_zero = Place { x: -0.0, y: -0.0, zoom: (1.0, 1.0) };
        painter.transition_from(&lists[1], 8, 8, neg_zero, clear).expect("cached hit");
        assert_eq!(painter.shader_readbacks, before);
        painter.transition_from(&lists[0], 8, 8, place, clear).expect("evicted miss");
        assert_eq!(painter.shader_readbacks, before + 1);
    }

    #[test]
    fn text_in_perspective_on_the_gpu_is_the_text_the_cpu_paints() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let engine = SkiaTextEngine::new();
        let label = "Weekly signups";
        let item = |y: f32, shadow: bool, outline: Option<scene::TextOutline>| {
            let style = ResolvedTextStyle {
                font_size: px(26.0),
                color: nsh_core::Color::rgba(255, 255, 255, 255),
                font_weight: 700,
                ..Default::default()
            };
            let text = AttributedText {
                text: label.to_owned(),
                spans: vec![TextSpan { start: 0, end: label.len() as u32, style }],
                shadow: shadow.then(|| nsh_core::TextShadow {
                    color: nsh_core::Color::rgba(255, 0, 0, 255),
                    offset_x: px(3.0),
                    offset_y: px(3.0),
                    radius: px(0.0),
                }),
                ..Default::default()
            };
            let layout = engine.layout(&engine.prepare(&text), Size::new(px(300.0), px(60.0)));
            DisplayItem::Text(Box::new(TextItem {
                origin: Point::new(20.0, y),
                size: SceneSize::new(300.0, 60.0),
                scale: 1.0,
                layout,
                text: Arc::new(text),
                color: None,
                opacity: 1.0,
                center_y: false,
                outline,
                fill: None,
            }))
        };
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="60"><text x="4" y="40" font-size="26" fill="#ffffff">Weekly signups</text></svg>"##;
        let picture = DisplayItem::Image(Box::new(ImageItem {
            rect: SceneRect::new(20.0, 200.0, 300.0, 60.0),
            radii: Radii::default(),
            key: Arc::from("memory://tilted-text"),
            data: Some(Arc::from(svg.as_bytes())),
            fit: ImageFit::Stretch,
            natural_size: None,
            position_x: AxisPosition::CENTER,
            position_y: AxisPosition::CENTER,
            opacity: 1.0,
            tint: None,
            blur: 0.0,
            pixelated: false,
            pixels: None,
        }));
        let outline = scene::TextOutline { line_width: 2.0, color: Rgba::new(0, 255, 0, 255) };
        // why: a transparent layer rounds once more, and the CPU rounds coverage again under an SVG's antialiased clip.
        for (name, rounding, item) in [
            ("plain", 2, item(10.0, false, None)),
            ("sharp shadow", 2, item(70.0, true, None)),
            ("outline", 2, item(130.0, false, Some(outline))),
            ("svg", 8, picture),
        ] {
            let mut list = DisplayList::new(SceneSize::new(360.0, 280.0), 1.0, Rgba::new(10, 12, 18, 255));
            let mut tilt = nsh_scene::display::Matrix::IDENTITY;
            tilt.0[3] = 0.0012;
            tilt.0[7] = 0.0006;
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Concat(Box::new(tilt)));
            list.push(item);
            list.push(DisplayItem::Restore);
            let (mut on_gpu, mut on_cpu) = (vec![0u8; 360 * 280 * 4], vec![0u8; 360 * 280 * 4]);
            gpu.paint(&list, &mut on_gpu).expect("a GPU paint");
            Painter::new().paint(&list, &mut on_cpu).expect("a CPU paint");
            assert!(on_cpu.as_chunks::<4>().0.iter().any(|pixel| pixel[1] > 200), "{name}: the CPU paints the text");
            let off = on_gpu.iter().zip(&on_cpu).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            assert!(off <= rounding, "{name}: a byte differs by {off}");
        }
    }

    #[test]
    fn text_on_the_gpu_is_bit_identical_warm_and_cold() {
        let Some(_) = gpu_painter() else {
            return;
        };
        let engine = SkiaTextEngine::new();
        let make_text = |label: &str, font_size: f32, x: f32, y: f32| {
            let utf16_end: u32 = label.chars().map(|c| c.len_utf16() as u32).sum();
            let style = ResolvedTextStyle {
                font_size: px(font_size),
                color: nsh_core::Color::rgba(255, 255, 255, 255),
                font_weight: 700,
                font_family: Some(nsh_core::FontFamily::new("Inter")),
                ..Default::default()
            };
            let text = AttributedText {
                text: label.to_owned(),
                spans: vec![TextSpan { start: 0, end: utf16_end, style }],
                ..Default::default()
            };
            let prepared = engine.prepare(&text);
            let box_size = Size::new(px(640.0), px(360.0));
            let layout = engine.layout(&prepared, box_size);
            DisplayItem::Text(Box::new(TextItem {
                origin: Point::new(x, y),
                size: SceneSize::new(box_size.width.0, box_size.height.0),
                scale: 1.0,
                layout,
                text: Arc::new(text),
                color: None,
                opacity: 1.0,
                center_y: false,
                outline: None,
                fill: None,
            }))
        };

        let check = |name: &str, width: usize, height: usize, build: &dyn Fn(u32) -> DisplayList| {
            let mut warm = gpu_painter().expect("warm gpu painter");
            let mut cold = gpu_painter().expect("cold gpu painter");
            let mut warm_buf = vec![0u8; width * height * 4];
            for frame in 0..=207u32 {
                warm.paint(&build(frame), &mut warm_buf).expect("warm paint");
            }
            let mut cold_buf = vec![0u8; width * height * 4];
            cold.paint(&build(207), &mut cold_buf).expect("cold paint");
            let diff = warm_buf.iter().zip(&cold_buf).filter(|(a, b)| a != b).count();
            assert_eq!(diff, 0, "{name}: warm vs cold GPU frame 207 differed in {diff} bytes");
        };

        check("rotated-248", 720, 400, &|frame| {
            let mut list = DisplayList::new(SceneSize::new(720.0, 400.0), 1.0, Rgba::new(10, 12, 18, 255));
            let val = ((frame * 76) / 207).min(76);
            list.push(DisplayItem::Save);
            let mut m = nsh_scene::display::Matrix::IDENTITY;
            let a = (frame as f32 * 0.002).sin() * 0.05;
            m.0[0] = a.cos();
            m.0[1] = a.sin();
            m.0[4] = -a.sin();
            m.0[5] = a.cos();
            list.push(DisplayItem::Concat(Box::new(m)));
            list.push(make_text(&format!("{val}"), 248.0, 60.0, 40.0));
            list.push(DisplayItem::Restore);
            list
        });

        check("dpr2-248", 360, 200, &|frame| {
            let mut list = DisplayList::new(SceneSize::new(360.0, 200.0), 2.0, Rgba::new(10, 12, 18, 255));
            let val = ((frame * 76) / 207).min(76);
            list.push(make_text(&format!("{val}"), 248.0, 10.0, 10.0));
            list
        });

        check("perspective", 720, 400, &|frame| {
            let mut list = DisplayList::new(SceneSize::new(720.0, 400.0), 1.0, Rgba::new(10, 12, 18, 255));
            list.push(make_text(&format!("Frame {frame}"), 21.0 + (frame % 7) as f32, 30.0, 330.0));
            for (row, tilt) in [0.0004, -0.0006, 0.0009].into_iter().enumerate() {
                list.push(DisplayItem::Save);
                let mut m = nsh_scene::display::Matrix::IDENTITY;
                m.0[0] = 0.2 + frame as f32 * 0.003;
                m.0[3] = tilt * (1.0 + (207 - frame) as f32 * 0.01);
                m.0[7] = tilt * 0.5;
                list.push(DisplayItem::Concat(Box::new(m)));
                list.push(make_text("Weekly signups", 34.0, 40.0, 30.0 + row as f32 * 90.0));
                list.push(DisplayItem::Restore);
            }
            list
        });
    }

    #[test]
    fn cpu_begin_blend_caches_only_repeated_filter_layers_and_matches_uncached() {
        let parts: Vec<(DisplayList, u32)> = (0..4)
            .map(|i| {
                let mut list = DisplayList::new(SceneSize::new(200.0, 140.0), 1.0, Rgba::BLACK);
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(0.0, 0.0, 200.0, 140.0),
                    paint: Fill::Solid(Rgba::new(4, 7, 16, 255)),
                });
                list.push(DisplayItem::Save);
                list.push(DisplayItem::Translate { x: 20.0 + i as f32 * 6.5, y: 20.0 });
                list.push(DisplayItem::SaveLayerAlpha { alpha: 0.5 });
                list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 10.0 }] });
                list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                    rect: SceneRect::new(0.0, 0.0, 40.0, 40.0),
                    radii: Radii::uniform(20.0),
                    paint: Fill::Solid(Rgba::new(14, 165, 233, 255)),
                })));
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Save);
                list.push(DisplayItem::Translate { x: 80.5 + i as f32 * 3.25, y: 30.0 });
                list.push(DisplayItem::SaveLayerFilter {
                    filters: vec![LayerFilter::DropShadow {
                        offset_x: -4.0 + i as f32 * 2.0,
                        offset_y: 6.0,
                        sigma: 5.0,
                        color: Rgba::new(0, 0, 0, 180),
                    }],
                });
                list.push(DisplayItem::FillRect {
                    rect: SceneRect::new(0.0, 0.0, 60.0, 60.0),
                    paint: Fill::Solid(Rgba::new(240, 100, 60, 255)),
                });
                list.push(DisplayItem::Restore);
                list.push(DisplayItem::Restore);
                (list, 1)
            })
            .collect();

        let mut cpu = Painter::new();
        let mut frame = vec![0u8; 200 * 140 * 4];
        let mut cached_sums = vec![0u32; frame.len()];
        cpu.begin_blend(&parts);
        for (list, _) in &parts {
            cpu.paint(list, &mut frame).expect("cpu blend paint");
            for (sum, &b) in cached_sums.iter_mut().zip(&frame) {
                *sum += b as u32;
            }
        }
        cpu.end_blend();
        assert!(cpu.blend_cacheable.is_none());
        assert_eq!(cpu.layers.len(), 1, "only the repeated orb layer enters LayerCache");
        assert_eq!(cpu.layers.hits, 3, "the repeated orb hits on subframes 1..4");

        let mut baseline = Painter::new();
        baseline.set_layer_caching(false);
        let mut base_sums = vec![0u32; frame.len()];
        for (list, _) in &parts {
            baseline.paint(list, &mut frame).expect("cpu uncached paint");
            for (sum, &b) in base_sums.iter_mut().zip(&frame) {
                *sum += b as u32;
            }
        }
        let cached_avg: Vec<u8> = cached_sums.iter().map(|&s| (s / 4) as u8).collect();
        let base_avg: Vec<u8> = base_sums.iter().map(|&s| (s / 4) as u8).collect();
        let db = psnr(&cached_avg, &base_avg);
        let worst = cached_avg.iter().zip(&base_avg).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(db >= 50.0 && worst <= 4, "cpu blend_cacheable vs uncached: {db:.2} dB, max diff {worst}");
    }

    fn paint_skia_reference(list: &DisplayList, filters: &[LayerFilter], alpha: f32) -> Vec<u8> {
        let width = list.size().width as i32;
        let height = list.size().height as i32;
        let info = ImageInfo::new((width, height), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut surface = surfaces::raster(&info, None, None).expect("reference surface");
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::TRANSPARENT);
        let mut paint = SkPaint::default();
        paint.set_alpha_f(alpha);
        paint.set_image_filter(filter_chain(filters, None));
        canvas.save_layer(&SaveLayerRec::default().paint(&paint));
        let mut rect_paint = SkPaint::default();
        rect_paint.set_color(skia_safe::Color::from_argb(255, 240, 120, 40));
        canvas.draw_rrect(RRect::new_rect_xy(SkRect::from_xywh(90.0, 70.0, 80.0, 60.0), 14.0, 14.0), &rect_paint);
        canvas.restore();
        let mut out = vec![0u8; (width * height * 4) as usize];
        assert!(surface.read_pixels(&info, &mut out, width as usize * 4, (0, 0)));
        out
    }

    #[test]
    fn cpu_downscaled_blur_matches_skia_filter_chain_within_psnr_and_ssim() {
        for sigma in [4.0f32, 9.0, 24.0, 54.0] {
            let filters = vec![LayerFilter::Blur { sigma }];
            let mut list = DisplayList::new(SceneSize::new(260.0, 200.0), 1.0, Rgba::TRANSPARENT);
            list.push(DisplayItem::SaveLayerFilter { filters: filters.clone() });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(90.0, 70.0, 80.0, 60.0),
                radii: Radii::uniform(14.0),
                paint: Fill::Solid(Rgba::new(240, 120, 40, 255)),
            })));
            list.push(DisplayItem::Restore);

            let mut painter = Painter::new();
            let mut actual = vec![0u8; 260 * 200 * 4];
            painter.paint_premultiplied(&list, &mut actual).expect("cpu blur paint");
            let expected = paint_skia_reference(&list, &filters, 1.0);
            let (db, similar) = (psnr(&actual, &expected), ssim(&actual, &expected, 260, 200));
            assert!(db >= 35.0 && similar >= 0.99, "blur sigma={sigma}: {db:.2} dB, SSIM {similar:.5}");
        }
    }

    #[test]
    fn cpu_alpha_only_drop_shadow_matches_skia_filter_chain_within_psnr_and_ssim() {
        for (sigma, alpha) in [(2.0f32, 1.0f32), (12.0, 1.0), (4.0, 0.6)] {
            let filters = vec![LayerFilter::DropShadow {
                offset_x: 6.0,
                offset_y: 8.0,
                sigma,
                color: Rgba::new(20, 30, 80, 180),
            }];
            let mut list = DisplayList::new(SceneSize::new(260.0, 200.0), 1.0, Rgba::TRANSPARENT);
            if alpha < 1.0 {
                list.push(DisplayItem::SaveLayerAlpha { alpha });
            }
            list.push(DisplayItem::SaveLayerFilter { filters: filters.clone() });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(90.0, 70.0, 80.0, 60.0),
                radii: Radii::uniform(14.0),
                paint: Fill::Solid(Rgba::new(240, 120, 40, 255)),
            })));
            list.push(DisplayItem::Restore);
            if alpha < 1.0 {
                list.push(DisplayItem::Restore);
            }

            let mut painter = Painter::new();
            let mut actual = vec![0u8; 260 * 200 * 4];
            painter.paint_premultiplied(&list, &mut actual).expect("cpu drop shadow paint");
            let expected = paint_skia_reference(&list, &filters, alpha);
            let (db, similar) = (psnr(&actual, &expected), ssim(&actual, &expected, 260, 200));
            assert!(
                db >= 38.0 && similar >= 0.99,
                "drop shadow sigma={sigma} alpha={alpha}: {db:.2} dB, SSIM {similar:.5}"
            );
        }
    }

    #[test]
    fn cpu_filter_helpers_match_scalar_reference_on_odd_dimensions() {
        let (w, h) = (19usize, 13usize);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| ((i * 37 + 13) % 256) as u8).collect();
        let mut alpha = vec![0u8; w * h];
        extract_alpha(&rgba, &mut alpha);
        let expected_alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        assert_eq!(alpha, expected_alpha);

        let (dw, dh) = (w.div_ceil(2), h.div_ceil(2));
        let mut ds_a = vec![0u8; dw * dh];
        downsample_2x_alpha(&alpha, w, h, &mut ds_a, dw, dh);
        let mut exp_ds_a = vec![0u8; dw * dh];
        for y in 0..dh {
            for x in 0..dw {
                let get = |px: usize, py: usize| {
                    if px < w && py < h { alpha[py * w + px] as u16 } else { 0 }
                };
                exp_ds_a[y * dw + x] = ((get(2 * x, 2 * y)
                    + get(2 * x + 1, 2 * y)
                    + get(2 * x, 2 * y + 1)
                    + get(2 * x + 1, 2 * y + 1)
                    + 2)
                    >> 2) as u8;
            }
        }
        assert_eq!(ds_a, exp_ds_a);

        let mut ds_rgba = vec![0u8; dw * dh * 4];
        downsample_2x_rgba(&rgba, w, h, &mut ds_rgba, dw, dh);
        let mut exp_ds_rgba = vec![0u8; dw * dh * 4];
        for y in 0..dh {
            for x in 0..dw {
                for c in 0..4 {
                    let get = |px: usize, py: usize| {
                        if px < w && py < h { rgba[(py * w + px) * 4 + c] as u16 } else { 0 }
                    };
                    exp_ds_rgba[(y * dw + x) * 4 + c] = ((get(2 * x, 2 * y)
                        + get(2 * x + 1, 2 * y)
                        + get(2 * x, 2 * y + 1)
                        + get(2 * x + 1, 2 * y + 1)
                        + 2)
                        >> 2) as u8;
                }
            }
        }
        assert_eq!(ds_rgba, exp_ds_rgba);

        for r in [1usize, 3, 7] {
            let mut v_out = vec![0u8; w * h];
            box_blur_v_stride(&alpha, &mut v_out, w, h, r);
            let win = (2 * r + 1) as u32;
            let mut exp_v = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    let mut sum = 0u32;
                    for dy in -(r as isize)..=(r as isize) {
                        let sy = y as isize + dy;
                        if sy >= 0 && sy < h as isize {
                            sum += alpha[sy as usize * w + x] as u32;
                        }
                    }
                    exp_v[y * w + x] = ((sum + r as u32) / win).min(255) as u8;
                }
            }
            assert_eq!(v_out, exp_v, "vertical box blur mismatch for r={r}");
        }
    }

    #[test]
    fn text_picture_cache_hits_matching_color_and_misses_on_color_change() {
        let engine = SkiaTextEngine::new();
        let make_list = |color: Color| {
            let mut list = DisplayList::new(SceneSize::new(160.0, 48.0), 1.0, Rgba::new(0, 0, 0, 255));
            list.push(text_display_item(&engine, "Color Guard", 10.0, 10.0, color));
            list
        };
        let red_list = make_list(Color::rgba(255, 0, 0, 255));
        let blue_list = make_list(Color::rgba(0, 0, 255, 255));
        let red_expected = paint_fresh(&red_list, false);
        let blue_expected = paint_fresh(&blue_list, false);
        assert_ne!(red_expected, blue_expected);

        let mut painter = Painter::new();
        let mut buf = vec![0u8; 160 * 48 * 4];

        painter.paint(&red_list, &mut buf).expect("paint red 1");
        assert_eq!(painter.text_pictures.misses, 1);
        assert_eq!(painter.text_pictures.hits, 0);
        assert_eq!(buf, red_expected);

        painter.paint(&red_list, &mut buf).expect("paint red 2");
        assert_eq!(painter.text_pictures.misses, 1);
        assert_eq!(painter.text_pictures.hits, 1);
        assert_eq!(buf, red_expected);

        painter.paint(&blue_list, &mut buf).expect("paint blue 1");
        assert_eq!(painter.text_pictures.misses, 2);
        assert_eq!(painter.text_pictures.hits, 1);
        assert_eq!(buf, blue_expected);

        painter.paint(&blue_list, &mut buf).expect("paint blue 2");
        assert_eq!(painter.text_pictures.misses, 2);
        assert_eq!(painter.text_pictures.hits, 2);
        assert_eq!(buf, blue_expected);
    }

    #[test]
    fn lru_cache_evicts_cold_entries_and_preserves_hot_entries() {
        let mut cache: LruCache<u64, u64> = LruCache::new(3);
        cache.insert(1, 10);
        cache.insert(2, 20);
        cache.insert(3, 30);
        assert_eq!(cache.get(&1), Some(&10));
        cache.insert(4, 40);
        assert_eq!(cache.peek(&1), Some(&10));
        assert_eq!(cache.peek(&2), None);
        assert_eq!(cache.peek(&3), Some(&30));
        assert_eq!(cache.peek(&4), Some(&40));
    }

    #[test]
    fn text_picture_cache_preserves_hot_entries_past_limit() {
        let engine = SkiaTextEngine::new();
        let mut painter = Painter::new();
        let mut buf = vec![0u8; 160 * 48 * 4];
        let make = |label: &str| {
            let mut list = DisplayList::new(SceneSize::new(160.0, 48.0), 1.0, Rgba::new(0, 0, 0, 255));
            list.push(text_display_item(&engine, label, 10.0, 10.0, Color::rgba(255, 255, 255, 255)));
            list
        };
        let hot = make("hot-entry");
        painter.paint(&hot, &mut buf).expect("paint hot");
        assert_eq!(painter.text_pictures.misses, 1);

        for i in 0..(PARAGRAPH_CACHE_LIMIT + 16) {
            if i % 64 == 0 {
                painter.paint(&hot, &mut buf).expect("keep hot");
            }
            let cold = make(&format!("cold-{i}"));
            painter.paint(&cold, &mut buf).expect("paint cold");
        }
        let hits_before = painter.text_pictures.hits;
        let misses_before = painter.text_pictures.misses;
        painter.paint(&hot, &mut buf).expect("hot entry survived eviction");
        assert_eq!(painter.text_pictures.hits, hits_before + 1);
        assert_eq!(painter.text_pictures.misses, misses_before);
        assert_eq!(painter.text_pictures.entries.entries.len(), PARAGRAPH_CACHE_LIMIT);
    }

    #[test]
    fn peek_pixels_readback_matches_read_pixels_bit_for_bit() {
        for (width, height) in [(64, 48), (37, 19)] {
            let mut list = DisplayList::new(SceneSize::new(width as f32, height as f32), 1.0, Rgba::new(0, 0, 0, 0));
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(2.0, 3.0, 20.0, 14.0),
                radii: scene::Radii::default(),
                paint: Fill::solid(Rgba::new(255, 64, 32, 128)),
            })));
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(10.0, 5.0, 24.0, 10.0),
                radii: scene::Radii::default(),
                paint: Fill::solid(Rgba::new(16, 180, 240, 255)),
            })));
            let mut painter = Painter::new();
            for alpha in [AlphaType::Premul, AlphaType::Unpremul] {
                let mut surface = painter.draw_list(&list, alpha == AlphaType::Premul).expect("draw list");
                let mut via_peek = vec![0xAAu8; width * height * 4];
                let mut via_read = vec![0x55u8; width * height * 4];
                assert!(read_surface_rgba(&mut surface, width as i32, height as i32, alpha, &mut via_peek, true));
                assert!(read_surface_rgba(&mut surface, width as i32, height as i32, alpha, &mut via_read, false));
                assert_eq!(via_peek, via_read, "{width}x{height} {alpha:?}");
            }
        }
    }

    #[test]
    fn transition_from_reuses_arc_frame_on_cache_hit() {
        let mut painter = Painter::new();
        let clear = Rgba::new(0, 0, 0, 0);
        let place = Place { x: 0.0, y: 0.0, zoom: (1.0, 1.0) };
        let list = Arc::new(DisplayList::new(SceneSize::new(16.0, 16.0), 1.0, Rgba::new(10, 20, 30, 255)));
        let first = painter.transition_from(&list, 16, 16, place, clear).expect("first from");
        let second = painter.transition_from(&list, 16, 16, place, clear).expect("cached from");
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn alpha8_shadow_mask_matches_n32_mask_compositing() {
        let (width, height, sigma) = (40, 28, 6.0_f32);
        let pad = mask_pad(sigma);
        let radii =
            scene::Radii { top_left: 8.0, top_right: 8.0, bottom_right: 8.0, bottom_left: 8.0, continuous: false };
        let a8_mask = shadow_mask_image(width, height, radii, sigma, pad).expect("a8 shadow mask");
        assert_eq!(a8_mask.color_type(), ColorType::Alpha8);

        let pad_px = pad as i32;
        let size = (width + pad_px * 2, height + pad_px * 2);
        let mut n32_surface = raster_n32_premul(size).expect("n32 surface");
        n32_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
        draw_rounded(
            n32_surface.canvas(),
            SceneRect::new(pad, pad, width as f32, height as f32),
            radii,
            &shadow_paint(skia_safe::Color::WHITE, sigma),
        );
        let n32_mask = n32_surface.image_snapshot();

        let render = |mask: &Image| {
            let mut out_surface = raster_n32_premul(size).expect("out surface");
            out_surface.canvas().clear(skia_safe::Color::TRANSPARENT);
            let mut paint = SkPaint::default();
            paint.set_anti_alias(false);
            if let Some(filter) = color_filters::blend(rgba_color(Rgba::new(15, 25, 40, 180)), BlendMode::SrcIn) {
                paint.set_color_filter(filter);
            }
            out_surface.canvas().draw_image_rect_with_sampling_options(
                mask,
                None,
                SkRect::from_wh(size.0 as f32, size.1 as f32),
                SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
                &paint,
            );
            let mut buf = vec![0u8; (size.0 * size.1 * 4) as usize];
            assert!(read_surface_rgba(&mut out_surface, size.0, size.1, AlphaType::Premul, &mut buf, true));
            buf
        };
        assert_eq!(render(&a8_mask), render(&n32_mask));
    }

    #[test]
    fn shadow_punchout_matches_full_shadow_for_opaque_card() {
        let radii =
            scene::Radii { top_left: 10.0, top_right: 10.0, bottom_right: 10.0, bottom_left: 10.0, continuous: false };
        let rect = SceneRect::new(24.0, 24.0, 80.0, 56.0);
        let shadow = Shadow {
            rect,
            radii,
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 12.0,
            spread: 0.0,
            color: Rgba::new(0, 0, 0, 160),
            inset: false,
        };
        let opaque_card = DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect,
            radii,
            paint: Fill::solid(Rgba::new(240, 242, 245, 255)),
        }));
        let translucent_card = DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect,
            radii,
            paint: Fill::solid(Rgba::new(240, 242, 245, 200)),
        }));
        let mismatched_card = DisplayItem::FillRRect(Box::new(FillRRectItem {
            rect: rect.inset(2.0),
            radii,
            paint: Fill::solid(Rgba::new(240, 242, 245, 255)),
        }));

        let mut surface = raster_n32_premul((128, 128)).expect("surface");
        let canvas = surface.canvas();
        assert!(shadow_punchout(canvas, &shadow, std::slice::from_ref(&opaque_card)).is_some());
        assert!(shadow_punchout(canvas, &shadow, &[translucent_card]).is_none());
        assert!(shadow_punchout(canvas, &shadow, &[mismatched_card]).is_none());
        let mut inset_shadow = shadow;
        inset_shadow.inset = true;
        assert!(shadow_punchout(canvas, &inset_shadow, std::slice::from_ref(&opaque_card)).is_none());

        for rotated in [false, true] {
            let mut painter = Painter::new();
            let mut with_punch = raster_n32_premul((128, 128)).expect("with punch");
            let mut without_punch = raster_n32_premul((128, 128)).expect("without punch");
            for (target, after) in [(&mut with_punch, &[opaque_card.clone()][..]), (&mut without_punch, &[][..])] {
                let c = target.canvas();
                c.clear(skia_safe::Color::TRANSPARENT);
                if rotated {
                    c.translate((64.0, 64.0));
                    c.rotate(17.0, None);
                    c.translate((-64.0, -64.0));
                }
                painter.draw_shadow(c, &shadow, after);
                painter.draw_fill(c, rect, Some(radii), &Fill::solid(Rgba::new(240, 242, 245, 255)));
            }
            let mut a = vec![0u8; 128 * 128 * 4];
            let mut b = vec![0u8; 128 * 128 * 4];
            assert!(read_surface_rgba(&mut with_punch, 128, 128, AlphaType::Premul, &mut a, true));
            assert!(read_surface_rgba(&mut without_punch, 128, 128, AlphaType::Premul, &mut b, true));
            assert_eq!(a, b, "rotated={rotated}");
        }
    }

    #[test]
    fn scratch_path_builder_handles_continuous_corners_without_reentrancy() {
        let rect = SceneRect::new(12.0, 12.0, 64.0, 44.0);
        let radii =
            scene::Radii { top_left: 12.0, top_right: 12.0, bottom_right: 12.0, bottom_left: 12.0, continuous: true };
        let mut list = DisplayList::new(SceneSize::new(96.0, 72.0), 1.0, Rgba::new(255, 255, 255, 255));
        list.push(DisplayItem::BoxShadow(Box::new(Shadow {
            rect,
            radii,
            offset_x: 0.0,
            offset_y: 2.0,
            blur: 8.0,
            spread: 0.0,
            color: Rgba::new(0, 0, 0, 100),
            inset: true,
        })));
        list.push(DisplayItem::StrokeRRect(Box::new(StrokeRRectItem {
            rect,
            radii,
            stroke: BorderStroke::uniform(2.0, Rgba::new(20, 40, 80, 255)),
        })));
        let pixels = paint_fresh(&list, true);
        assert!(pixels.as_chunks::<4>().0.iter().any(|px| px[0] < 250 || px[1] < 250 || px[2] < 250));
    }

    #[test]
    fn exact_pixel_aligned_detects_integer_identity_and_translation_only() {
        let mut surface = raster_n32_premul((64, 64)).expect("surface");
        let canvas = surface.canvas();
        let rect = SceneRect::new(10.0, 20.0, 32.0, 16.0);
        assert!(is_exact_pixel_aligned(canvas, rect, 32, 16));
        assert!(!is_exact_pixel_aligned(canvas, rect, 30, 16));
        assert!(!is_exact_pixel_aligned(canvas, SceneRect::new(10.5, 20.0, 32.0, 16.0), 32, 16));

        canvas.save();
        canvas.translate((5.0, -3.0));
        assert!(is_exact_pixel_aligned(canvas, rect, 32, 16));
        canvas.restore();

        canvas.save();
        canvas.translate((5.25, -3.0));
        assert!(!is_exact_pixel_aligned(canvas, rect, 32, 16));
        canvas.restore();

        canvas.save();
        canvas.rotate(10.0, None);
        assert!(!is_exact_pixel_aligned(canvas, rect, 32, 16));
        canvas.restore();
    }

    #[test]
    fn shared_prefix_snapshot_reuses_across_painters_and_invalidates_cleanly() {
        let engine = SkiaTextEngine::new();
        let caches = Painter::new_shared_caches();
        let mut first = Painter::new();
        first.attach_shared_caches(&caches);
        let mut second = Painter::new();
        second.attach_shared_caches(&caches);

        let mut out_a = vec![0u8; 160 * 120 * 4];
        let mut out_b = vec![0u8; 160 * 120 * 4];
        for frame in 0..3 {
            let list = animated_scene(&engine, frame, Rgba::BLACK);
            first.paint(&list, &mut out_a).expect("first paint");
            assert_eq!(out_a, paint_fresh(&list, false), "first frame {frame}");
        }
        assert_eq!(first.prefix_snapshots, 1);

        let frame_3 = animated_scene(&engine, 3, Rgba::BLACK);
        second.paint(&frame_3, &mut out_b).expect("second paint");
        assert_eq!(second.prefix_hits, 1);
        assert_eq!(out_b, paint_fresh(&frame_3, false));

        second.invalidate_shared_caches();
        let mut third = Painter::new();
        third.attach_shared_caches(&caches);
        let mut out_c = vec![0u8; 160 * 120 * 4];
        let frame_4 = animated_scene(&engine, 4, Rgba::BLACK);
        third.paint(&frame_4, &mut out_c).expect("third paint after invalidation");
        assert_eq!(third.prefix_hits, 0);
        assert_eq!(out_c, paint_fresh(&frame_4, false));
    }

    #[test]
    fn shared_layer_cache_reuses_rendered_layers_across_painters_bit_identically() {
        let caches = Painter::new_shared_caches();
        let mut first = Painter::new();
        first.attach_shared_caches(&caches);
        let mut second = Painter::new();
        second.attach_shared_caches(&caches);

        let list = filtered_scene(1);
        let mut out_a = vec![0u8; 160 * 120 * 4];
        let mut out_b = vec![0u8; 160 * 120 * 4];
        first.paint(&list, &mut out_a).expect("first paint");
        second.paint(&list, &mut out_b).expect("second paint");
        assert_eq!(out_a, out_b);
        assert_eq!(out_b, paint_fresh(&list, false));

        let shared = caches.downcast_ref::<SharedCaches>().expect("shared caches");
        let (len, _, hits, _) = shared.layers.stats();
        assert!(len > 0);
        assert!(hits > 0);
    }

    #[test]
    fn shared_prefix_cache_set_retires_previous_gpu_texture_even_when_cloned() {
        let Ok(shared) = SharedGpuContext::get() else {
            return;
        };
        let make_tex = || {
            Arc::new(shared.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("nsh prefix retire test"),
                size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: crate::gpu::SHARED_TEXTURE_USAGES,
                view_formats: &[],
            }))
        };
        let key = PrefixKey {
            width: 4,
            height: 4,
            alpha_premul: true,
            background: Rgba::TRANSPARENT,
            pixel_ratio_bits: 1.0f32.to_bits(),
            font_version: 0,
            prefix_len: 0,
        };
        let cache = SharedPrefixCache::default();
        let first_tex = make_tex();
        let first = Arc::new(SharedPrefixSnapshot {
            key,
            items: Arc::new(Vec::new()),
            pixels: SharedPixels::Gpu { width: 4, height: 4, texture: Arc::clone(&first_tex) },
            skipped: 0,
            open_saves: 0,
            state_indices: Vec::new(),
        });
        cache.set(Arc::clone(&first));
        let held_clone = cache.get(4, 4, true, Rgba::TRANSPARENT, 1.0f32.to_bits(), 0, &[]).expect("cached snapshot");
        assert!(Arc::strong_count(&held_clone) > 1);

        let second = Arc::new(SharedPrefixSnapshot {
            key,
            items: Arc::new(Vec::new()),
            pixels: SharedPixels::Gpu { width: 4, height: 4, texture: make_tex() },
            skipped: 0,
            open_saves: 0,
            state_indices: Vec::new(),
        });
        cache.set(second);
        let retired = cache.take_retired();
        assert_eq!(retired.len(), 1);
        assert!(Arc::ptr_eq(&retired[0], &first_tex));
    }

    fn moving_blurs_scene(frame: u32) -> DisplayList {
        let mut list = DisplayList::new(SceneSize::new(1920.0, 1080.0), 1.0, Rgba::new(16, 24, 40, 255));
        let shadow =
            LayerFilter::DropShadow { offset_x: 0.0, offset_y: 12.0, sigma: 18.0, color: Rgba::new(0, 0, 0, 255) };
        for (filter, rect, color) in [
            (
                LayerFilter::Blur { sigma: 14.0 },
                SceneRect::new(180.0 + frame as f32 * 3.0, 240.0, 520.0, 360.0),
                Rgba::new(14, 165, 233, 255),
            ),
            (
                LayerFilter::Blur { sigma: 9.0 },
                SceneRect::new(1340.0, 340.0, 300.0, 200.0),
                Rgba::new(249, 115, 22, 255),
            ),
            (shadow, SceneRect::new(340.0, 850.0, 200.0 + frame as f32 * 4.0, 90.0), Rgba::new(163, 230, 53, 255)),
        ] {
            list.push(DisplayItem::SaveLayerFilter { filters: vec![filter] });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect,
                radii: Radii::uniform(24.0),
                paint: Fill::solid(color),
            })));
            list.push(DisplayItem::Restore);
        }
        list
    }

    #[test]
    fn concurrent_gpu_painters_read_back_identical_rgba_frames_of_moving_blurs() {
        let Ok(mut reference) = Painter::with_gpu() else {
            return;
        };
        if !reference.gpu_context().is_some_and(SharedGpuContext::is_multi_queue) {
            return;
        }
        const FRAMES: u32 = 48;
        const WORKERS: u32 = 4;
        let bytes = 1920 * 1080 * 4;
        let expected: Vec<Vec<u8>> = (0..FRAMES)
            .map(|frame| {
                let mut out = vec![0u8; bytes];
                reference.paint(&moving_blurs_scene(frame), &mut out).expect("reference frame");
                out
            })
            .collect();
        drop(reference);

        let caches = Painter::new_shared_caches();
        let wrong = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for worker in 0..WORKERS {
                let (caches, expected, wrong) = (&caches, &expected, &wrong);
                scope.spawn(move || {
                    let mut painter = Painter::with_gpu().expect("worker painter");
                    painter.attach_shared_caches(caches);
                    let mut out = vec![0u8; bytes];
                    for step in 0..FRAMES {
                        let frame = (step + worker * FRAMES / WORKERS) % FRAMES;
                        painter.paint(&moving_blurs_scene(frame), &mut out).expect("worker frame");
                        if out != expected[frame as usize] {
                            wrong.lock().expect("no worker panicked").push((worker, frame));
                        }
                    }
                });
            }
        });
        let wrong = wrong.into_inner().expect("no worker panicked");
        assert!(wrong.is_empty(), "{} (worker, frame) pairs differ: {wrong:?}", wrong.len());
    }

    #[test]
    fn concurrent_gpu_painters_produce_bit_identical_yuv_and_blended_frames() {
        let Ok(mut reference) = Painter::with_gpu() else {
            return;
        };
        let (width, height) = (160u32, 120u32);
        let yuv_len = (width * height * 3 / 2) as usize;
        let frames: Vec<DisplayList> = (0..8u32).map(filtered_scene).collect();
        let mut expected_yuv = Vec::with_capacity(frames.len());
        for list in &frames {
            let mut out = vec![0u8; yuv_len];
            assert!(reference.paint_yuv(list, true, &mut out).expect("ref yuv"));
            expected_yuv.push(out);
        }
        let blend_parts: Vec<(DisplayList, u32)> =
            frames[..4].iter().cloned().enumerate().map(|(i, l)| (l, (i as u32) + 1)).collect();
        let total: u32 = blend_parts.iter().map(|(_, w)| *w).sum();
        let mut expected_blend = vec![0u8; yuv_len];
        assert!(reference.paint_blended_yuv(&blend_parts, total, false, &mut expected_blend).expect("ref blend"));
        drop(reference);

        let caches = Painter::new_shared_caches();
        let frames = Arc::new(frames);
        let blend_parts = Arc::new(blend_parts);
        let expected_yuv = Arc::new(expected_yuv);
        let expected_blend = Arc::new(expected_blend);
        std::thread::scope(|scope| {
            for worker in 0..4usize {
                let caches = Arc::clone(&caches);
                let frames = Arc::clone(&frames);
                let blend_parts = Arc::clone(&blend_parts);
                let expected_yuv = Arc::clone(&expected_yuv);
                let expected_blend = Arc::clone(&expected_blend);
                scope.spawn(move || {
                    let mut painter = Painter::with_gpu().expect("worker painter");
                    painter.attach_shared_caches(&caches);
                    let mut out = vec![0u8; yuv_len];
                    for round in 0..2 {
                        for idx in 0..frames.len() {
                            let i = (idx + worker + round) % frames.len();
                            assert!(painter.paint_yuv(&frames[i], true, &mut out).expect("worker yuv"));
                            assert_eq!(out, expected_yuv[i], "worker {worker} round {round} frame {i}");
                        }
                        assert!(painter.paint_blended_yuv(&blend_parts, total, false, &mut out).expect("worker blend"));
                        assert_eq!(out, *expected_blend, "worker {worker} round {round} blend");
                    }
                });
            }
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_async_io_surface_and_420v_keep_in_flight_textures_and_render_distinct_frames() {
        let Ok(mut painter) = Painter::with_gpu() else {
            return;
        };
        let shared = painter.gpu_context().expect("gpu context");
        let (w, h) = (64u32, 48u32);
        let size = nsh_media::FrameSize::new(w, h);
        let colors = [
            Rgba::new(220, 40, 30, 255),
            Rgba::new(30, 210, 50, 255),
            Rgba::new(40, 60, 230, 255),
            Rgba::new(200, 180, 40, 255),
        ];

        let bgra_pool = nsh_media::ApplePixelPool::new(size).expect("bgra pool");
        let mut bgra_pending = Vec::new();
        for color in colors {
            let list = DisplayList::new(SceneSize::new(w as f32, h as f32), 1.0, color);
            let buf = bgra_pool.checkout().expect("bgra buf");
            let surface = buf.io_surface().expect("io_surface");
            let sub = painter.paint_into_io_surface_async(&list, &surface).expect("paint bgra async");
            bgra_pending.push((buf, sub, color));
        }
        for (buf, sub, color) in bgra_pending {
            shared.wait_submission(sub).expect("wait bgra");
            let frame = nsh_media::Frame::from_apple_pixel_buffer(buf);
            assert_eq!(&frame.data()[..4], &[color.r, color.g, color.b, 255]);
        }

        if painter.supports_biplanar_io_surface() {
            let nv12_pool = nsh_media::ApplePixelPool::new_420v(size).expect("420v pool");
            let mut nv12_pending = Vec::new();
            for color in colors {
                let list = DisplayList::new(SceneSize::new(w as f32, h as f32), 1.0, color);
                let buf = nv12_pool.checkout().expect("420v buf");
                let y = buf.plane_io_surface(0).expect("y plane");
                let uv = buf.plane_io_surface(1).expect("uv plane");
                let sub = painter
                    .paint_into_420v_io_surface_async(&list, &y, &uv)
                    .expect("paint 420v async")
                    .expect("biplanar supported");
                nv12_pending.push((buf, sub, color));
            }
            for (buf, sub, color) in nv12_pending {
                shared.wait_submission(sub).expect("wait 420v");
                let mut ref_yuv = vec![0u8; (w * h * 3 / 2) as usize];
                let list = DisplayList::new(SceneSize::new(w as f32, h as f32), 1.0, color);
                assert!(painter.paint_yuv(&list, false, &mut ref_yuv).expect("ref yuv"));
                let frame = nsh_media::Frame::from_apple_pixel_buffer(buf);
                assert_eq!(frame.data(), ref_yuv.as_slice());
            }
        }
    }

    #[test]
    fn single_frame_heavy_gpu_filter_matches_direct_is_deterministic_and_handles_multiple_layers() {
        let Some(mut gpu) = gpu_painter() else {
            return;
        };
        let Some(mut direct) = gpu_painter() else {
            return;
        };
        direct.set_layer_caching(false);

        let build_scene = |shift: f32| {
            let mut list = DisplayList::new(SceneSize::new(360.0, 320.0), 1.0, Rgba::new(10, 14, 24, 255));
            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: 40.0 + shift, y: 40.0 });
            list.push(DisplayItem::SaveLayerFilter { filters: vec![LayerFilter::Blur { sigma: 12.0 }] });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(0.0, 0.0, 160.0, 120.0),
                radii: Radii::uniform(18.0),
                paint: Fill::solid(Rgba::new(56, 189, 248, 255)),
            })));
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);

            list.push(DisplayItem::Save);
            list.push(DisplayItem::Translate { x: 110.0, y: 120.0 + shift });
            list.push(DisplayItem::SaveLayerFilter {
                filters: vec![LayerFilter::DropShadow {
                    offset_x: 6.0,
                    offset_y: 10.0,
                    sigma: 10.0,
                    color: Rgba::new(0, 0, 0, 180),
                }],
            });
            list.push(DisplayItem::FillRRect(Box::new(FillRRectItem {
                rect: SceneRect::new(0.0, 0.0, 170.0, 120.0),
                radii: Radii::uniform(14.0),
                paint: Fill::solid(Rgba::new(240, 120, 40, 255)),
            })));
            list.push(DisplayItem::Restore);
            list.push(DisplayItem::Restore);
            list
        };

        let mut a = vec![0u8; 360 * 320 * 4];
        let mut b = vec![0u8; 360 * 320 * 4];
        let scene0 = build_scene(0.0);
        gpu.paint(&scene0, &mut a).expect("gpu filtered 0");
        direct.paint(&scene0, &mut b).expect("direct filtered 0");
        let (db, sim) = (psnr(&a, &b), ssim(&a, &b, 360, 320));
        assert!(db >= 46.0 && sim >= 0.998, "single-frame gpu_filter vs direct: {db:.2} dB, SSIM {sim:.5}");
        assert_eq!(gpu.layers.len(), 2);

        let scene1 = build_scene(12.0);
        let mut warm = vec![0u8; 360 * 320 * 4];
        let mut cold = vec![0u8; 360 * 320 * 4];
        gpu.paint(&scene1, &mut warm).expect("warm filtered 1");
        gpu_painter().expect("fresh gpu").paint(&scene1, &mut cold).expect("cold filtered 1");
        assert_eq!(warm, cold, "single-frame gpu_filter cold and warm outputs must be bit-identical");
        assert!(gpu.layers.hits >= 2);
    }
}
