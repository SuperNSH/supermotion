use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};

use rustc_hash::FxHashMap;

use skia_safe::Image;

use crate::canvas::{SvgContent, SvgImage};

const DEFAULT_BYTE_LIMIT: usize = 512 << 20;
const GLOBAL_BYTE_LIMIT: usize = 1024 << 20;
const MASK_SHARE: usize = 4;
const MAX_SVG_ENTRIES: usize = 256;
const SVG_BASE_BYTES: usize = 4096;
const SKIA_DOM_MULTIPLIER: usize = 8;
const MAX_SVG_RASTER_ESTIMATE: u64 = 64 << 20;

static GLOBAL_BYTES: AtomicUsize = AtomicUsize::new(0);
static GLOBAL_STORES: OnceLock<Mutex<Vec<Weak<Mutex<Store>>>>> = OnceLock::new();

fn global_stores() -> &'static Mutex<Vec<Weak<Mutex<Store>>>> {
    GLOBAL_STORES.get_or_init(Mutex::default)
}

fn register_store(store: &Arc<Mutex<Store>>) {
    let mut list = global_stores().lock().unwrap_or_else(PoisonError::into_inner);
    if list.len() >= 32 {
        list.retain(|weak| weak.strong_count() > 0);
    }
    list.push(Arc::downgrade(store));
}

fn trim_global_stores(limit: usize) {
    let over = GLOBAL_BYTES.load(Ordering::Relaxed).saturating_sub(limit);
    if over == 0 {
        return;
    }
    let live: Vec<Arc<Mutex<Store>>> = {
        let mut list = global_stores().lock().unwrap_or_else(PoisonError::into_inner);
        let mut live = Vec::with_capacity(list.len());
        list.retain(|weak| match weak.upgrade() {
            Some(store) => {
                live.push(store);
                true
            }
            None => false,
        });
        live
    };
    trim_stores_by(&live, over);
}

fn trim_stores_by(stores: &[Arc<Mutex<Store>>], mut to_free: usize) {
    while to_free > 0 {
        let mut freed_any = false;
        for store in stores {
            if to_free == 0 {
                return;
            }
            let mut guard = store.lock().unwrap_or_else(PoisonError::into_inner);
            let freed = guard.masks.evict().or_else(|| guard.images.evict());
            if let Some(bytes) = freed {
                to_free = to_free.saturating_sub(bytes);
                freed_any = true;
            }
        }
        if !freed_any {
            break;
        }
    }
}

fn svg_bytes(svg: &SvgImage) -> usize {
    let parsed = match &svg.content {
        SvgContent::Drawing(drawing) => drawing
            .ops
            .len()
            .saturating_mul(std::mem::size_of::<nsh_core::canvas::CanvasOp>())
            .saturating_add(drawing.nodes.len().saturating_mul(std::mem::size_of::<nsh_core::canvas::CanvasNode>()))
            .saturating_add(drawing.slots.len().saturating_mul(std::mem::size_of::<nsh_core::animation::NodeId>()))
            .saturating_add(
                drawing.view_paints.len().saturating_mul(std::mem::size_of::<(u32, nsh_core::canvas::ViewPaint)>()),
            ),
        SvgContent::SkiaDom(bytes) => bytes.len().saturating_mul(SKIA_DOM_MULTIPLIER),
    };
    let raster_estimate = if svg.width.is_finite() && svg.height.is_finite() && svg.width > 0.0 && svg.height > 0.0 {
        let pixels = (svg.width as u64).saturating_mul(svg.height as u64);
        (pixels.saturating_mul(4).min(MAX_SVG_RASTER_ESTIMATE) / 4) as usize
    } else {
        0
    };
    svg.encoded.saturating_add(parsed).saturating_add(raster_estimate).saturating_add(SVG_BASE_BYTES)
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) enum Key {
    Image(Arc<str>),
    Mask(u64),
}

#[derive(Clone)]
pub(crate) enum Asset {
    Raster(Image),
    Svg(Arc<SvgImage>),
}

impl Asset {
    fn bytes(&self) -> usize {
        match self {
            Asset::Raster(image) => image.width().max(0) as usize * image.height().max(0) as usize * 4,
            Asset::Svg(svg) => svg_bytes(svg),
        }
    }

    fn is_svg(&self) -> bool {
        matches!(self, Asset::Svg(_))
    }
}

type Made = Result<Asset, String>;
type Cell = Arc<Mutex<Option<Made>>>;

#[derive(Clone)]
pub struct ImageStore {
    inner: Arc<Mutex<Store>>,
    still_svgs: Arc<Mutex<BTreeMap<StillSvg, Reported>>>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct StillSvg {
    pub image: String,
    pub part: String,
}

type Reported = bool;

const INLINE_SVG: &str = "inline SVG";

impl ImageStore {
    pub fn new(byte_limit: usize) -> Self {
        let store = Store {
            images: Lru::new(byte_limit, MAX_SVG_ENTRIES),
            masks: Lru::new(byte_limit / MASK_SHARE, MAX_SVG_ENTRIES),
            pending: FxHashMap::default(),
        };
        let inner = Arc::new(Mutex::new(store));
        register_store(&inner);
        Self { inner, still_svgs: Arc::default() }
    }

    pub fn note_still_svg(&self, source: &str, part: &str) {
        let image = if source.is_empty() || source.starts_with("data:") { INLINE_SVG } else { source };
        let still = StillSvg { image: image.to_owned(), part: part.to_owned() };
        self.noted_svgs().entry(still).or_insert(false);
    }

    pub fn still_svgs(&self) -> Vec<StillSvg> {
        self.noted_svgs().keys().cloned().collect()
    }

    pub fn take_unreported_still_svgs(&self) -> Vec<StillSvg> {
        let mut noted = self.noted_svgs();
        noted
            .iter_mut()
            .filter_map(|(still, reported)| (!std::mem::replace(reported, true)).then(|| still.clone()))
            .collect()
    }

    fn noted_svgs(&self) -> MutexGuard<'_, BTreeMap<StillSvg, Reported>> {
        self.still_svgs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get_or_make(&self, key: Key, make: impl FnOnce() -> Made) -> Made {
        let mut store = self.lock();
        if let Some(asset) = store.lru(&key).get(&key) {
            return Ok(asset);
        }
        if let Some(cell) = store.pending.get(&key).cloned() {
            drop(store);
            return settled(&cell);
        }
        let cell: Cell = Arc::new(Mutex::new(None));
        let mut slot = cell.lock().unwrap_or_else(PoisonError::into_inner);
        store.pending.insert(key.clone(), Arc::clone(&cell));
        drop(store);
        let made = make();
        *slot = Some(made.clone());
        drop(slot);
        let mut store = self.lock();
        store.pending.remove(&key);
        let inserted = if let Ok(asset) = &made { store.lru(&key).insert(key, asset.clone()) } else { false };
        drop(store);
        if inserted && GLOBAL_BYTES.load(Ordering::Relaxed) > GLOBAL_BYTE_LIMIT {
            trim_global_stores(GLOBAL_BYTE_LIMIT);
        }
        made
    }

    fn lock(&self) -> MutexGuard<'_, Store> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn settled(cell: &Cell) -> Made {
    let slot = cell.lock().unwrap_or_else(PoisonError::into_inner);
    slot.clone().unwrap_or_else(|| Err("the image was not made".to_string()))
}

impl Default for ImageStore {
    fn default() -> Self {
        Self::new(DEFAULT_BYTE_LIMIT)
    }
}

struct Store {
    images: Lru,
    masks: Lru,
    pending: FxHashMap<Key, Cell>,
}

impl Store {
    fn lru(&mut self, key: &Key) -> &mut Lru {
        match key {
            Key::Image(_) => &mut self.images,
            Key::Mask(_) => &mut self.masks,
        }
    }
}

struct Lru {
    limit: usize,
    max_svgs: usize,
    bytes: usize,
    svg_count: usize,
    entries: FxHashMap<Key, usize>,
    slots: Vec<Slot>,
    free: Vec<usize>,
    newest: Option<usize>,
    oldest: Option<usize>,
    hand: Option<usize>,
}

struct Slot {
    key: Key,
    asset: Option<Asset>,
    bytes: usize,
    is_svg: bool,
    visited: bool,
    newer: Option<usize>,
    older: Option<usize>,
}

impl Drop for Lru {
    fn drop(&mut self) {
        if self.bytes > 0 {
            GLOBAL_BYTES.fetch_sub(self.bytes, Ordering::Relaxed);
        }
    }
}

impl Lru {
    fn new(limit: usize, max_svgs: usize) -> Self {
        Self {
            limit,
            max_svgs,
            bytes: 0,
            svg_count: 0,
            entries: FxHashMap::default(),
            slots: Vec::new(),
            free: Vec::new(),
            newest: None,
            oldest: None,
            hand: None,
        }
    }

    fn get(&mut self, key: &Key) -> Option<Asset> {
        let slot = &mut self.slots[*self.entries.get(key)?];
        slot.visited = true;
        slot.asset.clone()
    }

    fn insert(&mut self, key: Key, asset: Asset) -> bool {
        let bytes = asset.bytes();
        let is_svg = asset.is_svg();
        if bytes > self.limit || self.entries.contains_key(&key) {
            return false;
        }
        while (self.bytes + bytes > self.limit || (is_svg && self.svg_count >= self.max_svgs)) && self.evict().is_some()
        {
        }
        let slot = Slot {
            key: key.clone(),
            asset: Some(asset),
            bytes,
            is_svg,
            visited: false,
            newer: None,
            older: self.newest,
        };
        let index = match self.free.pop() {
            Some(index) => {
                self.slots[index] = slot;
                index
            }
            None => {
                self.slots.push(slot);
                self.slots.len() - 1
            }
        };
        match self.newest {
            Some(newest) => self.slots[newest].newer = Some(index),
            None => self.oldest = Some(index),
        }
        self.newest = Some(index);
        self.bytes += bytes;
        if is_svg {
            self.svg_count += 1;
        }
        GLOBAL_BYTES.fetch_add(bytes, Ordering::Relaxed);
        self.entries.insert(key, index);
        true
    }

    fn evict(&mut self) -> Option<usize> {
        let mut hand = self.hand.or(self.oldest)?;
        while self.slots[hand].visited {
            self.slots[hand].visited = false;
            hand = self.slots[hand].newer.or(self.oldest)?;
        }
        let Slot { newer, older, bytes, is_svg, .. } = self.slots[hand];
        match newer {
            Some(newer) => self.slots[newer].older = older,
            None => self.newest = older,
        }
        match older {
            Some(older) => self.slots[older].newer = newer,
            None => self.oldest = newer,
        }
        self.hand = newer;
        self.bytes -= bytes;
        if is_svg {
            self.svg_count -= 1;
        }
        GLOBAL_BYTES.fetch_sub(bytes, Ordering::Relaxed);
        let removed = &mut self.slots[hand];
        removed.asset = None;
        self.entries.remove(&removed.key);
        self.free.push(hand);
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc, Barrier,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
        time::Duration,
    };

    use skia_safe::{Image, surfaces::raster_n32_premul};

    use super::{Asset, ImageStore, Key};

    fn square(side: i32) -> Image {
        let mut surface = raster_n32_premul((side, side)).expect("a surface");
        surface.image_snapshot()
    }

    fn key(name: &str) -> Key {
        Key::Image(Arc::from(name))
    }

    fn made_by(store: &ImageStore, key: Key, side: i32) -> bool {
        let mut made = false;
        let asset = store.get_or_make(key, || {
            made = true;
            Ok(Asset::Raster(square(side)))
        });
        assert!(asset.is_ok());
        made
    }

    #[test]
    fn a_key_is_made_once_and_then_shared() {
        let store = ImageStore::new(1 << 20);
        assert!(made_by(&store, key("a"), 4));
        assert!(!made_by(&store, key("a"), 4));
    }

    #[test]
    fn concurrent_callers_share_one_make() {
        let store = ImageStore::new(1 << 20);
        let makes = AtomicUsize::new(0);
        let barrier = Barrier::new(8);
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    barrier.wait();
                    let asset = store.get_or_make(key("shared"), || {
                        makes.fetch_add(1, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(100));
                        Ok(Asset::Raster(square(4)))
                    });
                    assert!(asset.is_ok());
                });
            }
        });
        assert_eq!(makes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn concurrent_callers_share_one_failure_and_the_next_call_makes_again() {
        let store = ImageStore::new(1 << 20);
        let makes = AtomicUsize::new(0);
        let barrier = Barrier::new(4);
        thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    barrier.wait();
                    let failed = store.get_or_make(key("bad"), || {
                        makes.fetch_add(1, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(100));
                        Err("bad bytes".to_string())
                    });
                    assert_eq!(failed.err().as_deref(), Some("bad bytes"));
                });
            }
        });
        assert_eq!(makes.load(Ordering::SeqCst), 1);
        assert!(made_by(&store, key("bad"), 4));
    }

    #[test]
    fn the_least_recently_used_image_goes_first_past_the_byte_limit() {
        let store = ImageStore::new(3 * 10 * 10 * 4);
        for name in ["a", "b", "c"] {
            made_by(&store, key(name), 10);
        }
        assert!(!made_by(&store, key("a"), 10));
        assert!(made_by(&store, key("d"), 10));
        assert!(!made_by(&store, key("a"), 10));
        assert!(!made_by(&store, key("c"), 10));
        assert!(!made_by(&store, key("d"), 10));
        assert!(made_by(&store, key("b"), 10));
    }

    #[test]
    fn a_hit_keeps_an_image_through_many_evictions_and_freed_slots_are_reused() {
        let store = ImageStore::new(4 * 10 * 10 * 4);
        made_by(&store, key("kept"), 10);
        for round in 0..64 {
            assert!(!made_by(&store, key("kept"), 10), "round {round}: the image in use stays");
            assert!(made_by(&store, key(&format!("passing {round}")), 10));
        }
        let held = store.lock();
        assert!(held.images.slots.len() <= 5, "{} slots for four images", held.images.slots.len());
        assert!(held.images.bytes <= 4 * 10 * 10 * 4);
    }

    #[test]
    fn an_image_larger_than_the_limit_is_not_kept() {
        let store = ImageStore::new(100);
        assert!(made_by(&store, key("big"), 10));
        assert!(made_by(&store, key("big"), 10));
    }

    #[test]
    fn masks_evict_among_themselves_and_leave_images_alone() {
        let store = ImageStore::new(1 << 20);
        made_by(&store, key("photo"), 10);
        for mask in 0..5 {
            made_by(&store, Key::Mask(mask), 200);
        }
        assert!(!made_by(&store, key("photo"), 10));
    }

    #[test]
    fn a_failed_make_is_reported_to_every_caller_and_not_kept() {
        let store = ImageStore::new(1 << 20);
        let failed = store.get_or_make(key("bad"), || Err("bad bytes".to_string()));
        assert_eq!(failed.err().as_deref(), Some("bad bytes"));
        assert!(made_by(&store, key("bad"), 4));
    }

    #[test]
    fn svg_memory_accounting_counts_dom_and_raster_overhead() {
        let skia_svg = super::SvgImage {
            content: super::SvgContent::SkiaDom(Arc::from(&b"<svg width='100' height='100'/>"[..])),
            width: 100.0,
            height: 100.0,
            encoded: 32,
            animated: false,
        };
        assert!(super::svg_bytes(&skia_svg) > skia_svg.encoded + 10_000);
    }

    #[test]
    fn global_trim_evicts_across_stores_to_honor_shared_budget() {
        let a = ImageStore::new(1 << 20);
        let b = ImageStore::new(1 << 20);
        made_by(&a, key("a1"), 64);
        made_by(&b, key("b1"), 64);
        let one = 64 * 64 * 4;
        assert_eq!(a.lock().images.bytes + b.lock().images.bytes, 2 * one);
        super::trim_stores_by(&[a.inner.clone(), b.inner.clone()], one);
        assert_eq!(a.lock().images.bytes + b.lock().images.bytes, one);
    }
}
