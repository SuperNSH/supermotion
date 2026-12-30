use std::sync::{Arc, Mutex, PoisonError};

use nsh_scene::{DisplayItem, display::LayerFilter};
use skia_safe::{Data, Image, ImageInfo, images};

const MAX_ENTRIES: usize = 32;
const MAX_BYTES: usize = 64 << 20;
pub(crate) const MAX_SIDE: i32 = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub(crate) scale: (u32, u32),
    pub(crate) phase: (u32, u32),
    pub(crate) font_version: u32,
    pub(crate) pixel_ratio: u32,
}

#[derive(Clone)]
pub(crate) struct Cached {
    pub(crate) image: Image,
    pub(crate) origin: (f32, f32),
    pub(crate) skipped: usize,
}

struct Entry {
    hash: u64,
    placement: Placement,
    filters: Vec<LayerFilter>,
    items: Vec<DisplayItem>,
    cached: Cached,
    used: u64,
}

impl Entry {
    fn bytes(&self) -> usize {
        self.cached.image.width().max(0) as usize * self.cached.image.height().max(0) as usize * 4
    }
}

#[derive(Clone, Copy)]
struct LayerKey<'a> {
    hash: u64,
    placement: Placement,
    filters: &'a [LayerFilter],
    items: &'a [DisplayItem],
}

fn matches_layer(
    entry: LayerKey<'_>,
    query: LayerKey<'_>,
    same: &impl Fn(&DisplayItem, &DisplayItem) -> bool,
) -> bool {
    entry.hash == query.hash
        && entry.placement == query.placement
        && entry.filters == query.filters
        && entry.items.len() == query.items.len()
        && entry.items.iter().zip(query.items).all(|(a, b)| same(a, b))
}

#[derive(Default)]
pub(crate) struct LayerCache {
    entries: Vec<Entry>,
    bytes: usize,
    tick: u64,
    pub(crate) hits: usize,
    pub(crate) misses: usize,
}

impl LayerCache {
    pub(crate) fn get(
        &mut self,
        hash: u64,
        placement: Placement,
        filters: &[LayerFilter],
        items: &[DisplayItem],
        same: impl Fn(&DisplayItem, &DisplayItem) -> bool,
    ) -> Option<&Cached> {
        self.tick += 1;
        let tick = self.tick;
        let query = LayerKey { hash, placement, filters, items };
        let index = self.entries.iter().position(|entry| {
            let candidate =
                LayerKey { hash: entry.hash, placement: entry.placement, filters: &entry.filters, items: &entry.items };
            matches_layer(candidate, query, &same)
        })?;
        self.entries[index].used = tick;
        if index != 0 {
            self.entries.swap(0, index);
        }
        self.hits += 1;
        Some(&self.entries[0].cached)
    }

    pub(crate) fn insert(
        &mut self,
        hash: u64,
        placement: Placement,
        filters: &[LayerFilter],
        items: &[DisplayItem],
        cached: Cached,
    ) -> &Cached {
        self.misses += 1;
        self.tick += 1;
        let entry =
            Entry { hash, placement, filters: filters.to_vec(), items: items.to_vec(), cached, used: self.tick };
        let bytes = entry.bytes();
        while self.entries.len() >= MAX_ENTRIES || self.bytes + bytes > MAX_BYTES {
            let Some(oldest) =
                self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map(|(index, _)| index)
            else {
                break;
            };
            self.bytes -= self.entries.swap_remove(oldest).bytes();
        }
        self.bytes += bytes;
        self.entries.push(entry);
        &self.entries.last().expect("the entry just pushed").cached
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Clone)]
pub(crate) enum SharedPixels {
    Cpu { width: i32, height: i32, row_bytes: usize, bytes: Arc<[u8]> },
    Gpu { width: i32, height: i32, texture: Arc<wgpu::Texture> },
}

impl SharedPixels {
    pub(crate) fn bytes(&self) -> usize {
        let (width, height) = match self {
            Self::Cpu { width, height, .. } | Self::Gpu { width, height, .. } => (*width, *height),
        };
        width.max(0) as usize * height.max(0) as usize * 4
    }

    pub(crate) fn cpu_image(&self) -> Option<Image> {
        let Self::Cpu { width, height, row_bytes, bytes } = self else {
            return None;
        };
        let info = ImageInfo::new_n32_premul((*width, *height), None);
        images::raster_from_data(&info, Data::new_copy(bytes), *row_bytes)
    }
}

#[derive(Clone)]
pub(crate) struct SharedCached {
    pub(crate) pixels: SharedPixels,
    pub(crate) origin: (f32, f32),
    pub(crate) skipped: usize,
}

struct SharedEntry {
    hash: u64,
    placement: Placement,
    filters: Vec<LayerFilter>,
    items: Vec<DisplayItem>,
    cached: SharedCached,
    used: u64,
}

#[derive(Default)]
struct SharedLayerCacheInner {
    entries: Vec<SharedEntry>,
    bytes: usize,
    tick: u64,
    hits: usize,
    misses: usize,
    retired: Vec<Arc<wgpu::Texture>>,
}

#[derive(Clone, Default)]
pub(crate) struct SharedLayerCache {
    inner: Arc<Mutex<SharedLayerCacheInner>>,
}

impl SharedLayerCache {
    pub(crate) fn get(
        &self,
        hash: u64,
        placement: Placement,
        filters: &[LayerFilter],
        items: &[DisplayItem],
        same: impl Fn(&DisplayItem, &DisplayItem) -> bool,
    ) -> Option<SharedCached> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.tick += 1;
        let tick = inner.tick;
        let query = LayerKey { hash, placement, filters, items };
        let index = inner.entries.iter().position(|entry| {
            let candidate =
                LayerKey { hash: entry.hash, placement: entry.placement, filters: &entry.filters, items: &entry.items };
            matches_layer(candidate, query, &same)
        });
        let found = index.map(|index| {
            inner.entries[index].used = tick;
            if index != 0 {
                inner.entries.swap(0, index);
            }
            inner.entries[0].cached.clone()
        });
        if found.is_some() {
            inner.hits += 1;
        } else {
            inner.misses += 1;
        }
        found
    }

    pub(crate) fn insert(
        &self,
        hash: u64,
        placement: Placement,
        filters: &[LayerFilter],
        items: &[DisplayItem],
        cached: SharedCached,
        same: impl Fn(&DisplayItem, &DisplayItem) -> bool,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.tick += 1;
        let tick = inner.tick;
        let query = LayerKey { hash, placement, filters, items };
        if let Some(index) = inner.entries.iter().position(|entry| {
            let candidate =
                LayerKey { hash: entry.hash, placement: entry.placement, filters: &entry.filters, items: &entry.items };
            matches_layer(candidate, query, &same)
        }) {
            inner.entries[index].used = tick;
            if index != 0 {
                inner.entries.swap(0, index);
            }
            if let SharedPixels::Gpu { texture, .. } = cached.pixels {
                inner.retired.push(texture);
            }
            return;
        }
        let bytes = cached.pixels.bytes();
        while inner.entries.len() >= MAX_ENTRIES || inner.bytes + bytes > MAX_BYTES {
            let Some(oldest) =
                inner.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map(|(index, _)| index)
            else {
                break;
            };
            let removed = inner.entries.swap_remove(oldest);
            inner.bytes -= removed.cached.pixels.bytes();
            if let SharedPixels::Gpu { texture, .. } = removed.cached.pixels {
                inner.retired.push(texture);
            }
        }
        inner.bytes += bytes;
        inner.entries.push(SharedEntry {
            hash,
            placement,
            filters: filters.to_vec(),
            items: items.to_vec(),
            cached,
            used: tick,
        });
    }

    pub(crate) fn take_retired(&self) -> Vec<Arc<wgpu::Texture>> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut inner.retired)
    }

    pub(crate) fn clear(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let inner = &mut *inner;
        for removed in inner.entries.drain(..) {
            if let SharedPixels::Gpu { texture, .. } = removed.cached.pixels {
                inner.retired.push(texture);
            }
        }
        inner.bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> (usize, usize, usize, usize) {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        (inner.entries.len(), inner.bytes, inner.hits, inner.misses)
    }

    #[cfg(test)]
    pub(crate) fn retired_len(&self) -> usize {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).retired.len()
    }
}

#[cfg(test)]
mod tests {
    use nsh_scene::{DisplayItem, display::LayerFilter};
    use skia_safe::surfaces::raster_n32_premul;

    use super::*;

    fn cached(side: i32) -> Cached {
        let image = raster_n32_premul((side, side)).expect("a raster surface").image_snapshot();
        Cached { image, origin: (0.0, 0.0), skipped: 0 }
    }

    fn placement(index: u32) -> Placement {
        Placement {
            scale: (1.0f32.to_bits(), 1.0f32.to_bits()),
            phase: (index, 0),
            font_version: 0,
            pixel_ratio: 1.0f32.to_bits(),
        }
    }

    #[test]
    fn the_layer_cache_keeps_at_most_its_entry_and_byte_limits_and_drops_the_oldest_first() {
        let filters = [LayerFilter::Blur { sigma: 8.0 }];
        let items = [DisplayItem::Save];
        let mut cache = LayerCache::default();
        for index in 0..(MAX_ENTRIES as u32 + 8) {
            cache.insert(1, placement(index), &filters, &items, cached(4));
            assert!(cache.get(1, placement(0), &filters, &items, |_, _| true).is_some(), "a hit keeps entry 0");
        }
        assert_eq!(cache.len(), MAX_ENTRIES);
        assert!(cache.get(1, placement(1), &filters, &items, |_, _| true).is_none(), "entry 1 went first");
        for index in 100..108 {
            cache.insert(1, placement(index), &filters, &items, cached(MAX_SIDE));
        }
        assert!(cache.bytes <= MAX_BYTES, "{} bytes held", cache.bytes);
    }

    fn shared_cpu_cached(side: i32, fill: u8) -> SharedCached {
        let row_bytes = side as usize * 4;
        let bytes = Arc::from(vec![fill; row_bytes * side as usize]);
        SharedCached {
            pixels: SharedPixels::Cpu { width: side, height: side, row_bytes, bytes },
            origin: (1.0, 2.0),
            skipped: 3,
        }
    }

    #[test]
    fn shared_layer_cache_evicts_by_entry_and_byte_limit_and_shares_bit_identical_pixels_across_threads() {
        let filters = [LayerFilter::Blur { sigma: 4.0 }];
        let items = [DisplayItem::Save];
        let cache = SharedLayerCache::default();
        for index in 0..(MAX_ENTRIES as u32 + 6) {
            cache.insert(1, placement(index), &filters, &items, shared_cpu_cached(4, (index % 250) as u8), |_, _| true);
            assert!(cache.get(1, placement(0), &filters, &items, |_, _| true).is_some());
        }
        let (len, _, _, _) = cache.stats();
        assert_eq!(len, MAX_ENTRIES);
        assert!(cache.get(1, placement(1), &filters, &items, |_, _| true).is_none());

        for index in 100..108 {
            cache.insert(1, placement(index), &filters, &items, shared_cpu_cached(MAX_SIDE, 7), |_, _| true);
        }
        let (_, bytes, _, _) = cache.stats();
        assert!(bytes <= MAX_BYTES, "{bytes} bytes held");

        let seed = shared_cpu_cached(4, 137);
        let target = placement(999);
        cache.insert(42, target, &filters, &items, seed, |_, _| true);

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let cache = cache.clone();
                let filters = filters.to_vec();
                let items = items.to_vec();
                std::thread::spawn(move || {
                    let hit = cache.get(42, target, &filters, &items, |_, _| true).expect("shared hit");
                    let image = hit.pixels.cpu_image().expect("cpu image");
                    let info = ImageInfo::new_n32_premul((4, 4), None);
                    let mut out = vec![0u8; 4 * 4 * 4];
                    assert!(image.read_pixels(&info, &mut out, 16, (0, 0), skia_safe::image::CachingHint::Disallow));
                    (out, hit.origin, hit.skipped)
                })
            })
            .collect();

        for handle in handles {
            let (out, origin, skipped) = handle.join().expect("thread");
            assert_eq!(out, vec![137u8; 4 * 4 * 4]);
            assert_eq!(origin, (1.0, 2.0));
            assert_eq!(skipped, 3);
        }
    }

    #[test]
    fn shared_layer_cache_defers_gpu_texture_drop_on_eviction_and_clear() {
        let Ok(shared) = crate::SharedGpuContext::get() else {
            return;
        };
        let make_tex = || {
            Arc::new(shared.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("nsh shared cache test"),
                size: wgpu::Extent3d { width: 4, height: 4, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: crate::gpu::SHARED_TEXTURE_USAGES,
                view_formats: &[],
            }))
        };
        let filters = [LayerFilter::Blur { sigma: 2.0 }];
        let items = [DisplayItem::Save];
        let cache = SharedLayerCache::default();
        for index in 0..(MAX_ENTRIES as u32 + 2) {
            let texture = make_tex();
            cache.insert(
                1,
                placement(index),
                &filters,
                &items,
                SharedCached {
                    pixels: SharedPixels::Gpu { width: 4, height: 4, texture },
                    origin: (0.0, 0.0),
                    skipped: 0,
                },
                |_, _| true,
            );
        }
        assert_eq!(cache.retired_len(), 2);
        let evicted = cache.take_retired();
        assert_eq!(evicted.len(), 2);
        assert_eq!(cache.retired_len(), 0);
        drop(evicted);

        cache.clear();
        assert_eq!(cache.retired_len(), MAX_ENTRIES);
        assert_eq!(cache.take_retired().len(), MAX_ENTRIES);
    }

    #[test]
    fn layer_caches_promote_hits_to_front_while_preserving_lru_eviction() {
        let filters = [LayerFilter::Blur { sigma: 4.0 }];
        let items = [DisplayItem::Save];

        let mut local = LayerCache::default();
        for index in 0..4u32 {
            local.insert(1, placement(index), &filters, &items, cached(4));
        }
        assert_eq!(local.entries[0].placement, placement(0));
        assert!(local.get(1, placement(3), &filters, &items, |_, _| true).is_some());
        assert_eq!(local.entries[0].placement, placement(3));
        assert!(local.get(1, placement(1), &filters, &items, |_, _| true).is_some());
        assert_eq!(local.entries[0].placement, placement(1));
        for index in 4..MAX_ENTRIES as u32 {
            local.insert(1, placement(index), &filters, &items, cached(4));
        }
        local.insert(1, placement(99), &filters, &items, cached(4));
        assert!(local.get(1, placement(0), &filters, &items, |_, _| true).is_none());
        assert!(local.get(1, placement(3), &filters, &items, |_, _| true).is_some());
        assert!(local.get(1, placement(1), &filters, &items, |_, _| true).is_some());

        let shared = SharedLayerCache::default();
        for index in 0..4u32 {
            shared.insert(1, placement(index), &filters, &items, shared_cpu_cached(4, index as u8), |_, _| true);
        }
        assert!(shared.get(1, placement(3), &filters, &items, |_, _| true).is_some());
        assert_eq!(shared.inner.lock().unwrap_or_else(PoisonError::into_inner).entries[0].placement, placement(3));
    }

    #[test]
    fn layer_cache_hash_prefix_skips_item_comparison_on_mismatch() {
        let filters = [LayerFilter::Blur { sigma: 4.0 }];
        let items = [DisplayItem::Save];
        let shared = SharedLayerCache::default();
        shared.insert(111, placement(0), &filters, &items, shared_cpu_cached(4, 1), |_, _| true);
        let hit = shared.get(222, placement(0), &filters, &items, |_, _| {
            panic!("mismatched hash should skip deep DisplayItem comparison");
        });
        assert!(hit.is_none());
    }
}
