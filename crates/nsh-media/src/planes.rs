use std::{
    any::Any,
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    sync::{Arc, Condvar, Mutex, OnceLock, PoisonError},
    thread,
};

use crate::tone::{DEFAULT_PEAK_NITS, ToneCurve, ToneMapping, Transfer};

pub(crate) const MAX_LEVEL: u32 = 4;

const FRACTION_BITS: u32 = 4;
const PIXELS_PER_THREAD: usize = 1 << 19;
const MAX_THREADS: usize = 6;
const MAX_CACHED_CONVERTERS: usize = 64;

struct RowScratch {
    luma: Vec<i32>,
    cb: Vec<i32>,
    cr: Vec<i32>,
    chroma_cb: Vec<i32>,
    chroma_cr: Vec<i32>,
}

thread_local! {
    static AVERAGE_SCRATCH: RefCell<(Vec<u8>, Vec<u32>)> = const { RefCell::new((Vec::new(), Vec::new())) };
    static ROW_SCRATCH: RefCell<RowScratch> = const {
        RefCell::new(RowScratch {
            luma: Vec::new(),
            cb: Vec::new(),
            cr: Vec::new(),
            chroma_cb: Vec::new(),
            chroma_cr: Vec::new(),
        })
    };
}

struct Latch {
    remaining: Mutex<usize>,
    done: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

impl Latch {
    fn new(count: usize) -> Self {
        Self { remaining: Mutex::new(count), done: Condvar::new(), panic: Mutex::new(None) }
    }

    fn wait(&self) {
        let mut rem = self.remaining.lock().unwrap_or_else(PoisonError::into_inner);
        while *rem > 0 {
            rem = self.done.wait(rem).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn finish(&self, result: thread::Result<()>) {
        if let Err(payload) = result {
            let mut slot = self.panic.lock().unwrap_or_else(PoisonError::into_inner);
            if slot.is_none() {
                *slot = Some(payload);
            }
        }
        let mut rem = self.remaining.lock().unwrap_or_else(PoisonError::into_inner);
        *rem -= 1;
        if *rem == 0 {
            self.done.notify_one();
        }
    }
}

struct LatchGuard<'a>(&'a Latch);

impl Drop for LatchGuard<'_> {
    fn drop(&mut self) {
        self.0.wait();
    }
}

struct PoolJob {
    run: unsafe fn(*const (), usize),
    ctx: *const (),
    index: usize,
    latch: *const Latch,
}

// SAFETY: `ctx` points to a `Sync` closure alive until `latch` reaches 0, and `latch` outlives the job.
unsafe impl Send for PoolJob {}

struct PoolState {
    queue: Mutex<VecDeque<PoolJob>>,
    wake: Condvar,
}

struct WorkerPool {
    state: Arc<PoolState>,
    workers: usize,
}

impl WorkerPool {
    fn new(max_workers: usize) -> Self {
        let state = Arc::new(PoolState { queue: Mutex::new(VecDeque::new()), wake: Condvar::new() });
        let mut workers = 0;
        for id in 0..max_workers {
            let shared = Arc::clone(&state);
            let spawned = thread::Builder::new().name(format!("nsh-media-planes-{id}")).spawn(move || {
                loop {
                    let job = {
                        let mut queue = shared.queue.lock().unwrap_or_else(PoisonError::into_inner);
                        while queue.is_empty() {
                            queue = shared.wake.wait(queue).unwrap_or_else(PoisonError::into_inner);
                        }
                        queue.pop_front()
                    };
                    let Some(job) = job else { continue };
                    // SAFETY: caller's `LatchGuard` keeps `job.ctx` alive until `finish` decrements `remaining`.
                    let result = catch_unwind(AssertUnwindSafe(|| unsafe { (job.run)(job.ctx, job.index) }));
                    // SAFETY: `job.latch` stays alive on the caller's stack until `finish` signals `remaining == 0`.
                    unsafe { (*job.latch).finish(result) };
                }
            });
            if spawned.is_ok() {
                workers += 1;
            }
        }
        Self { state, workers }
    }

    fn dispatch<F: Fn(usize) + Sync>(&self, count: usize, f: &F) {
        if count <= 1 || self.workers == 0 {
            for index in 0..count {
                f(index);
            }
            return;
        }
        unsafe fn run_fn<F: Fn(usize) + Sync>(ctx: *const (), index: usize) {
            // SAFETY: `ctx` was created from `f: &F` which outlives `LatchGuard`.
            let f = unsafe { &*ctx.cast::<F>() };
            f(index);
        }
        let latch = Latch::new(count - 1);
        let ctx = std::ptr::from_ref(f).cast::<()>();
        let latch_ptr = std::ptr::from_ref(&latch);
        {
            let mut queue = self.state.queue.lock().unwrap_or_else(PoisonError::into_inner);
            queue.reserve(count - 1);
            for index in 1..count {
                queue.push_back(PoolJob { run: run_fn::<F>, ctx, index, latch: latch_ptr });
            }
            self.state.wake.notify_all();
        }
        let guard = LatchGuard(&latch);
        let local = catch_unwind(AssertUnwindSafe(|| f(0)));
        drop(guard);
        if let Err(payload) = local {
            resume_unwind(payload);
        }
        if let Some(payload) = latch.panic.into_inner().unwrap_or_else(PoisonError::into_inner) {
            resume_unwind(payload);
        }
    }
}

fn worker_pool() -> &'static WorkerPool {
    static POOL: OnceLock<WorkerPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = thread::available_parallelism().map_or(1, std::num::NonZero::get);
        WorkerPool::new(cores.min(MAX_THREADS).saturating_sub(1))
    })
}

struct SendMutPtr<T>(*mut T);

impl<T> SendMutPtr<T> {
    fn ptr(&self) -> *mut T {
        self.0
    }
}

// SAFETY: each worker operates on a strictly disjoint sub-slice.
unsafe impl<T: Send> Send for SendMutPtr<T> {}
// SAFETY: concurrent accesses are strictly to disjoint indices; no aliasing occurs.
unsafe impl<T: Send> Sync for SendMutPtr<T> {}

fn parallel_chunks<T: Send>(out: &mut [T], chunk_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let total = out.len();
    if total == 0 || chunk_len == 0 || chunk_len >= total {
        f(0, out);
        return;
    }
    let count = total.div_ceil(chunk_len);
    let base = SendMutPtr(out.as_mut_ptr());
    worker_pool().dispatch(count, &|index| {
        let start = index * chunk_len;
        let len = (total - start).min(chunk_len);
        // SAFETY: each `index` in `0..count` produces a disjoint range within `0..total`.
        let slice = unsafe { std::slice::from_raw_parts_mut(base.ptr().add(start), len) };
        f(index, slice);
    });
}

const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Chroma {
    Yuv420,
    Yuv422,
    Yuv444,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PlanePacking {
    Planar,
    Biplanar,
    P010,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PlaneFormat {
    pub(crate) chroma: Chroma,
    pub(crate) depth: u32,
    pub(crate) alpha: bool,
}

impl PlaneFormat {
    #[cfg(test)]
    pub(crate) fn from_hw_name(name: &str) -> Option<(Self, PlanePacking)> {
        match name {
            "nv12" => Some((Self { chroma: Chroma::Yuv420, depth: 8, alpha: false }, PlanePacking::Biplanar)),
            "p010le" => Some((Self { chroma: Chroma::Yuv420, depth: 10, alpha: false }, PlanePacking::P010)),
            other => Self::from_name(other).map(|fmt| (fmt, PlanePacking::Planar)),
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        let (body, alpha) = match name.strip_prefix("yuva") {
            Some(body) => (body, true),
            None => (name.strip_prefix("yuvj").or_else(|| name.strip_prefix("yuv"))?, false),
        };
        let (chroma, rest) = body.split_at_checked(3)?;
        let chroma = match chroma {
            "420" => Chroma::Yuv420,
            "422" => Chroma::Yuv422,
            "444" => Chroma::Yuv444,
            _ => return None,
        };
        let depth = match rest {
            "p" => 8,
            "p10le" => 10,
            "p12le" => 12,
            _ => return None,
        };
        Some(Self { chroma, depth, alpha })
    }

    pub(crate) fn name(self) -> String {
        let chroma = match self.chroma {
            Chroma::Yuv420 => "420",
            Chroma::Yuv422 => "422",
            Chroma::Yuv444 => "444",
        };
        let depth = if self.depth == 8 { "p".to_owned() } else { format!("p{}le", self.depth) };
        format!("yuv{}{chroma}{depth}", if self.alpha { "a" } else { "" })
    }

    pub(crate) fn sample_bytes(self) -> usize {
        if self.depth == 8 { 1 } else { 2 }
    }

    pub(crate) fn chroma_size(self, width: usize, height: usize) -> (usize, usize) {
        match self.chroma {
            Chroma::Yuv420 => (width.div_ceil(2), height.div_ceil(2)),
            Chroma::Yuv422 => (width.div_ceil(2), height),
            Chroma::Yuv444 => (width, height),
        }
    }

    pub(crate) fn frame_len(self, width: usize, height: usize) -> usize {
        let (chroma_width, chroma_height) = self.chroma_size(width, height);
        let alpha = if self.alpha { width * height } else { 0 };
        (width * height + 2 * chroma_width * chroma_height + alpha) * self.sample_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum YuvMatrix {
    Bt601,
    Bt709,
    Bt2020,
    Smpte240,
    Fcc,
}

impl YuvMatrix {
    fn luma_weights(self) -> (f64, f64) {
        match self {
            Self::Bt601 => (0.299, 0.114),
            Self::Bt709 => (0.2126, 0.0722),
            Self::Bt2020 => (0.2627, 0.0593),
            Self::Smpte240 => (0.212, 0.087),
            Self::Fcc => (0.30, 0.11),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Siting {
    pub(crate) left: bool,
    pub(crate) top: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Colour {
    pub(crate) matrix: YuvMatrix,
    pub(crate) full_range: bool,
    pub(crate) transfer: Transfer,
    pub(crate) wide_gamut: bool,
    pub(crate) siting: Siting,
    pub(crate) peak_nits: f32,
}

impl Default for Colour {
    fn default() -> Self {
        Self {
            matrix: YuvMatrix::Bt601,
            full_range: false,
            transfer: Transfer::Sdr,
            wide_gamut: false,
            siting: Siting { left: true, top: false },
            peak_nits: DEFAULT_PEAK_NITS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Planes {
    pub(crate) format: PlaneFormat,
    pub(crate) colour: Colour,
    pub(crate) premultiplied: bool,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Planes {
    pub(crate) fn max_level(&self) -> u32 {
        if self.format.alpha {
            return 0;
        }
        self.width.trailing_zeros().min(self.height.trailing_zeros()).min(MAX_LEVEL)
    }

    pub(crate) fn frame_len(&self) -> usize {
        self.format.frame_len(self.width, self.height)
    }

    pub(crate) fn is_tone_mapped(&self) -> bool {
        self.colour.transfer != Transfer::Sdr || self.colour.wide_gamut
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Converter {
    planes: Planes,
    packing: PlanePacking,
    curve: Option<ToneCurve>,
    integer: IntegerMatrix,
    real: RealMatrix,
}

#[derive(Clone, Copy, Debug)]
struct IntegerMatrix {
    shift: u32,
    luma: i32,
    luma_zero: i32,
    chroma_zero: i32,
    red_cr: i32,
    green_cb: i32,
    green_cr: i32,
    blue_cb: i32,
}

#[derive(Clone, Copy, Debug)]
struct RealMatrix {
    luma: f32,
    red_cr: f32,
    green_cb: f32,
    green_cr: f32,
    blue_cb: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ConverterKey {
    format: PlaneFormat,
    matrix: YuvMatrix,
    full_range: bool,
    transfer: Transfer,
    wide_gamut: bool,
    siting: Siting,
    peak_nits_bits: u32,
    premultiplied: bool,
    width: usize,
    height: usize,
    tone: ToneMapping,
    packing: PlanePacking,
}

impl ConverterKey {
    fn of(planes: Planes, tone: ToneMapping, packing: PlanePacking) -> Self {
        Self {
            format: planes.format,
            matrix: planes.colour.matrix,
            full_range: planes.colour.full_range,
            transfer: planes.colour.transfer,
            wide_gamut: planes.colour.wide_gamut,
            siting: planes.colour.siting,
            peak_nits_bits: planes.colour.peak_nits.to_bits(),
            premultiplied: planes.premultiplied,
            width: planes.width,
            height: planes.height,
            tone,
            packing,
        }
    }
}

impl Converter {
    pub(crate) fn new(planes: Planes, tone: ToneMapping) -> Self {
        Self::new_packed(planes, tone, PlanePacking::Planar)
    }

    pub(crate) fn with_packing(&self, packing: PlanePacking) -> Self {
        Self { packing, ..self.clone() }
    }

    pub(crate) fn new_packed(planes: Planes, tone: ToneMapping, packing: PlanePacking) -> Self {
        static CACHE: OnceLock<Mutex<HashMap<ConverterKey, Converter>>> = OnceLock::new();
        let key = ConverterKey::of(planes, tone, packing);
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(cached) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return cached.clone();
        }
        let colour = planes.colour;
        let curve = (tone != ToneMapping::None && planes.is_tone_mapped())
            .then(|| ToneCurve::new(colour.transfer, colour.peak_nits, tone));
        let depth = planes.format.depth;
        let step = f64::from(1u32 << (depth - 8));
        let full = f64::from((1u32 << depth) - 1);
        let (luma_range, chroma_range) = if colour.full_range { (full, full) } else { (219.0 * step, 224.0 * step) };
        let fraction = f64::from(1u32 << FRACTION_BITS);
        let (kr, kb) = colour.matrix.luma_weights();
        let kg = 1.0 - kr - kb;
        let luma = 1.0 / (luma_range * fraction);
        let chroma = 2.0 / (chroma_range * fraction);
        let red_cr = (1.0 - kr) * chroma;
        let green_cb = -kb * (1.0 - kb) / kg * chroma;
        let green_cr = -kr * (1.0 - kr) / kg * chroma;
        let blue_cb = (1.0 - kb) * chroma;
        let shift = 18 + (depth - 8).min(2);
        let fixed = |value: f64| (value * 255.0 * f64::from(1u32 << shift)).round() as i32;
        let built = Self {
            planes,
            packing,
            curve,
            integer: IntegerMatrix {
                shift,
                luma: fixed(luma),
                luma_zero: if colour.full_range { 0 } else { 16 << (depth - 8 + FRACTION_BITS) },
                chroma_zero: 128 << (depth - 8 + FRACTION_BITS),
                red_cr: fixed(red_cr),
                green_cb: fixed(green_cb),
                green_cr: fixed(green_cr),
                blue_cb: fixed(blue_cb),
            },
            real: RealMatrix {
                luma: luma as f32,
                red_cr: red_cr as f32,
                green_cb: green_cb as f32,
                green_cr: green_cr as f32,
                blue_cb: blue_cb as f32,
            },
        };
        let mut map = cache.lock().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= MAX_CACHED_CONVERTERS {
            map.clear();
        }
        map.entry(key).or_insert_with(|| built.clone()).clone()
    }

    pub(crate) fn output_len(&self, level: u32) -> usize {
        (self.planes.width >> level) * (self.planes.height >> level) * 4
    }

    pub(crate) fn convert(&self, raw: &[u8], level: u32, rgba: &mut [u8]) {
        assert!(level <= self.planes.max_level(), "level {level} is not a whole fraction of this picture");
        assert_eq!(raw.len(), self.planes.frame_len());
        assert_eq!(rgba.len(), self.output_len(level));
        let (width, height) = (self.planes.width >> level, self.planes.height >> level);
        let threads = (self.planes.width * self.planes.height / PIXELS_PER_THREAD).clamp(1, MAX_THREADS).min(height);
        if threads <= 1 {
            self.convert_rows(raw, level, 0..height, rgba);
            return;
        }
        let rows = height.div_ceil(threads);
        parallel_chunks(rgba, rows * width * 4, |index, chunk| {
            let first = index * rows;
            self.convert_rows(raw, level, first..(first + rows).min(height), chunk);
        });
    }

    fn convert_rows(&self, raw: &[u8], level: u32, rows: Range<usize>, rgba: &mut [u8]) {
        // why: the HDR curve bends, so averaged PQ or HLG samples map to another colour than the mapped pixels' average.
        if level > 0 && self.curve.is_some() {
            self.average_rows(raw, level, rows, rgba);
        } else {
            match self.packing {
                PlanePacking::Planar => {
                    if self.planes.format.depth == 8 {
                        self.convert_samples(raw, level, rows, rgba);
                    } else {
                        self.convert_samples(raw.as_chunks::<2>().0, level, rows, rgba);
                    }
                }
                PlanePacking::Biplanar => {
                    self.convert_samples_biplanar(raw, level, rows, rgba, u8::value);
                }
                PlanePacking::P010 => {
                    self.convert_samples_biplanar(raw.as_chunks::<2>().0, level, rows, rgba, p010_value);
                }
            }
        }
    }

    fn average_rows(&self, raw: &[u8], level: u32, rows: Range<usize>, rgba: &mut [u8]) {
        let side = 1usize << level;
        let width = self.planes.width >> level;
        let full_len = self.planes.width * side * 4;
        let sums_len = width * 4;
        AVERAGE_SCRATCH.with_borrow_mut(|(full, sums)| {
            full.resize(full_len, 0);
            sums.resize(sums_len, 0);
            for (y, out) in rows.zip(rgba.chunks_exact_mut(width * 4)) {
                self.convert_rows(raw, 0, y * side..(y + 1) * side, full);
                sums.fill(0);
                for row in full.chunks_exact(self.planes.width * 4) {
                    for (sum, block) in sums.as_chunks_mut::<4>().0.iter_mut().zip(row.chunks_exact(side * 4)) {
                        for pixel in block.as_chunks::<4>().0 {
                            sum[0] += u32::from(pixel[0]);
                            sum[1] += u32::from(pixel[1]);
                            sum[2] += u32::from(pixel[2]);
                            sum[3] += u32::from(pixel[3]);
                        }
                    }
                }
                for (value, sum) in out.iter_mut().zip(sums.iter()) {
                    *value = ((sum + (1 << (2 * level - 1))) >> (2 * level)) as u8;
                }
            }
        });
    }

    fn convert_samples_biplanar<S: Copy + Sync>(
        &self,
        raw: &[S],
        level: u32,
        rows: Range<usize>,
        rgba: &mut [u8],
        decode: fn(S) -> i32,
    ) {
        let Planes { format, width: full_width, height: full_height, .. } = self.planes;
        let (chroma_width, chroma_height) = format.chroma_size(full_width, full_height);
        let (luma_plane, uv_plane) = raw.split_at(full_width * full_height);
        let width = full_width >> level;
        ROW_SCRATCH.with_borrow_mut(|scratch| {
            scratch.luma.resize(width, 0);
            scratch.cb.resize(width, 0);
            scratch.cr.resize(width, 0);
            scratch.chroma_cb.resize(chroma_width + 1, 0);
            scratch.chroma_cr.resize(chroma_width + 1, 0);
            let RowScratch { luma, cb, cr, chroma_cb, chroma_cr } = scratch;
            for (y, out) in rows.zip(rgba.chunks_exact_mut(width * 4)) {
                box_row_with(luma_plane, full_width, y, level, luma, decode);
                self.chroma_row_biplanar(
                    uv_plane,
                    (chroma_width, chroma_height),
                    y,
                    level,
                    chroma_cb,
                    chroma_cr,
                    cb,
                    cr,
                    decode,
                );
                let out = out.as_chunks_mut::<4>().0;
                match &self.curve {
                    Some(curve) => self.tone_mapped_row(curve, luma, cb, cr, y, out),
                    None => self.plain_row(luma, cb, cr, y, out),
                }
            }
        });
    }

    fn chroma_row_biplanar<S: Copy>(
        &self,
        uv_plane: &[S],
        (width, height): (usize, usize),
        y: usize,
        level: u32,
        scratch_cb: &mut [i32],
        scratch_cr: &mut [i32],
        out_cb: &mut [i32],
        out_cr: &mut [i32],
        decode: fn(S) -> i32,
    ) {
        let siting = self.planes.colour.siting;
        let halved_rows = self.planes.format.chroma == Chroma::Yuv420;
        let row = |index: usize| {
            let start = index.min(height - 1) * width * 2;
            &uv_plane[start..start + width * 2]
        };
        if level == 0 {
            let (first, second, weight) = match (halved_rows, siting.top, y % 2) {
                (false, _, _) => (y, y, 4),
                (true, true, 0) => (y / 2, y / 2, 4),
                (true, true, _) => (y / 2, y / 2 + 1, 2),
                (true, false, 0) => (y / 2, (y / 2).saturating_sub(1), 3),
                (true, false, _) => (y / 2, y / 2 + 1, 3),
            };
            let near_row = row(first);
            let far_row = row(second);
            for col in 0..width {
                scratch_cb[col] = decode(near_row[col * 2]) * weight + decode(far_row[col * 2]) * (4 - weight);
                scratch_cr[col] = decode(near_row[col * 2 + 1]) * weight + decode(far_row[col * 2 + 1]) * (4 - weight);
            }
            scratch_cb[width] = scratch_cb[width - 1];
            scratch_cr[width] = scratch_cr[width - 1];
            for (scratch, out) in [(scratch_cb, out_cb), (scratch_cr, out_cr)] {
                let (pairs, last) = out.as_chunks_mut::<2>();
                if siting.left {
                    for (pair, near) in pairs.iter_mut().zip(scratch.windows(2)) {
                        *pair = [near[0] * 4, (near[0] + near[1]) * 2];
                    }
                    last.iter_mut().for_each(|value| *value = scratch[width - 1] * 4);
                } else {
                    let mut before = scratch[0];
                    for (pair, near) in pairs.iter_mut().zip(scratch.windows(2)) {
                        *pair = [before + 3 * near[0], 3 * near[0] + near[1]];
                        before = near[0];
                    }
                    last.iter_mut().for_each(|value| *value = before + 3 * scratch[width - 1]);
                }
            }
            return;
        }
        let across = 1usize << (level - 1);
        let down = if halved_rows { across } else { across * 2 };
        scratch_cb.fill(0);
        scratch_cr.fill(0);
        for (index, weight) in box_weights(down, halved_rows && siting.top) {
            let r = row(y * down + index);
            for col in 0..width {
                scratch_cb[col] += decode(r[col * 2]) * weight;
                scratch_cr[col] += decode(r[col * 2 + 1]) * weight;
            }
        }
        scratch_cb[width] = scratch_cb[width - 1];
        scratch_cr[width] = scratch_cr[width - 1];
        let shift = across.trailing_zeros() + down.trailing_zeros();
        let half = (1i32 << shift) >> 1;
        for (scratch, out) in [(scratch_cb, out_cb), (scratch_cr, out_cr)] {
            if siting.left {
                for (x, value) in out.iter_mut().enumerate() {
                    let block = &scratch[x * across..=(x + 1) * across];
                    let sum = 4 * block.iter().sum::<i32>() - block[0] - 3 * block[across];
                    *value = (sum + half) >> shift;
                }
            } else {
                for (value, block) in out.iter_mut().zip(scratch.chunks_exact(across)) {
                    *value = (4 * block.iter().sum::<i32>() + half) >> shift;
                }
            }
        }
    }

    fn convert_samples<S: Sample>(&self, raw: &[S], level: u32, rows: Range<usize>, rgba: &mut [u8]) {
        let Planes { format, width: full_width, height: full_height, .. } = self.planes;
        let (chroma_width, chroma_height) = format.chroma_size(full_width, full_height);
        let (luma_plane, rest) = raw.split_at(full_width * full_height);
        let (cb_plane, rest) = rest.split_at(chroma_width * chroma_height);
        let (cr_plane, alpha_plane) = rest.split_at(chroma_width * chroma_height);
        let width = full_width >> level;
        ROW_SCRATCH.with_borrow_mut(|scratch| {
            scratch.luma.resize(width, 0);
            scratch.cb.resize(width, 0);
            scratch.cr.resize(width, 0);
            scratch.chroma_cb.resize(chroma_width + 1, 0);
            let RowScratch { luma, cb, cr, chroma_cb, .. } = scratch;
            for (y, out) in rows.zip(rgba.chunks_exact_mut(width * 4)) {
                box_row(luma_plane, full_width, y, level, luma);
                for (plane, row) in [(cb_plane, cb.as_mut_slice()), (cr_plane, cr.as_mut_slice())] {
                    if format.chroma == Chroma::Yuv444 {
                        box_row(plane, full_width, y, level, row);
                    } else {
                        self.chroma_row(plane, (chroma_width, chroma_height), y, level, chroma_cb, row);
                    }
                }
                let out = out.as_chunks_mut::<4>().0;
                match &self.curve {
                    Some(curve) => self.tone_mapped_row(curve, luma, cb, cr, y, out),
                    None => self.plain_row(luma, cb, cr, y, out),
                }
                if format.alpha {
                    let top = (1i32 << format.depth) - 1;
                    for (pixel, alpha) in out.iter_mut().zip(&alpha_plane[y * full_width..]) {
                        pixel[3] = ((alpha.value() * 255 + top / 2) / top) as u8;
                        if self.planes.premultiplied && pixel[3] > 0 {
                            *pixel = straight(*pixel);
                        }
                    }
                }
            }
        });
    }

    fn chroma_row<S: Sample>(
        &self,
        plane: &[S],
        (width, height): (usize, usize),
        y: usize,
        level: u32,
        scratch: &mut [i32],
        out: &mut [i32],
    ) {
        let siting = self.planes.colour.siting;
        let halved_rows = self.planes.format.chroma == Chroma::Yuv420;
        let row = |index: usize| {
            let start = index.min(height - 1) * width;
            &plane[start..start + width]
        };
        if level == 0 {
            let (first, second, weight) = match (halved_rows, siting.top, y % 2) {
                (false, _, _) => (y, y, 4),
                (true, true, 0) => (y / 2, y / 2, 4),
                (true, true, _) => (y / 2, y / 2 + 1, 2),
                (true, false, 0) => (y / 2, (y / 2).saturating_sub(1), 3),
                (true, false, _) => (y / 2, y / 2 + 1, 3),
            };
            for ((mixed, near), far) in scratch.iter_mut().zip(row(first)).zip(row(second)) {
                *mixed = near.value() * weight + far.value() * (4 - weight);
            }
            scratch[width] = scratch[width - 1];
            let (pairs, last) = out.as_chunks_mut::<2>();
            if siting.left {
                for (pair, near) in pairs.iter_mut().zip(scratch.windows(2)) {
                    *pair = [near[0] * 4, (near[0] + near[1]) * 2];
                }
                last.iter_mut().for_each(|value| *value = scratch[width - 1] * 4);
            } else {
                let mut before = scratch[0];
                for (pair, near) in pairs.iter_mut().zip(scratch.windows(2)) {
                    *pair = [before + 3 * near[0], 3 * near[0] + near[1]];
                    before = near[0];
                }
                last.iter_mut().for_each(|value| *value = before + 3 * scratch[width - 1]);
            }
            return;
        }
        let across = 1usize << (level - 1);
        let down = if halved_rows { across } else { across * 2 };
        scratch.fill(0);
        for (index, weight) in box_weights(down, halved_rows && siting.top) {
            for (sum, sample) in scratch.iter_mut().zip(row(y * down + index)) {
                *sum += sample.value() * weight;
            }
        }
        scratch[width] = scratch[width - 1];
        let shift = across.trailing_zeros() + down.trailing_zeros();
        let half = (1i32 << shift) >> 1;
        if siting.left {
            for (x, value) in out.iter_mut().enumerate() {
                let block = &scratch[x * across..=(x + 1) * across];
                let sum = 4 * block.iter().sum::<i32>() - block[0] - 3 * block[across];
                *value = (sum + half) >> shift;
            }
        } else {
            for (value, block) in out.iter_mut().zip(scratch.chunks_exact(across)) {
                *value = (4 * block.iter().sum::<i32>() + half) >> shift;
            }
        }
    }

    fn plain_row(&self, luma: &[i32], cb: &[i32], cr: &[i32], y: usize, out: &mut [[u8; 4]]) {
        let m = self.integer;
        let steps = &BAYER[y % 8];
        let dithered = self.planes.format.depth > 8;
        let biases: [i32; 8] = std::array::from_fn(|x| {
            if dithered { (2 * i32::from(steps[x]) + 1) << (m.shift - 7) } else { 1 << (m.shift - 1) }
        });
        #[cfg(target_arch = "aarch64")]
        // SAFETY: NEON is baseline on all aarch64 targets.
        let done = unsafe { plain_row_neon(m, &biases, luma, cb, cr, out) };
        #[cfg(target_arch = "x86_64")]
        let done = if is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 support was verified immediately above.
            unsafe { plain_row_avx2(m, &biases, luma, cb, cr, out) }
        } else {
            0
        };
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        let done = 0;
        plain_row_scalar(m, &biases, &luma[done..], &cb[done..], &cr[done..], &mut out[done..]);
    }

    fn tone_mapped_row(&self, curve: &ToneCurve, luma: &[i32], cb: &[i32], cr: &[i32], y: usize, out: &mut [[u8; 4]]) {
        let (m, zero) = (self.real, self.integer);
        let steps = &BAYER[y % 8];
        let dithers: [f32; 8] = std::array::from_fn(|x| (2.0 * f32::from(steps[x]) + 1.0) / 128.0);
        #[cfg(target_arch = "aarch64")]
        let done = {
            let tables = curve.tables();
            if tables.has_operator {
                0
            } else {
                // SAFETY: NEON is baseline on all aarch64 targets.
                unsafe { tone_mapped_row_neon(m, zero, &tables, &dithers, luma, cb, cr, out) }
            }
        };
        #[cfg(target_arch = "x86_64")]
        let done = {
            let tables = curve.tables();
            if !tables.has_operator && is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 support was verified immediately above.
                unsafe { tone_mapped_row_avx2(m, zero, &tables, &dithers, luma, cb, cr, out) }
            } else {
                0
            }
        };
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        let done = 0;
        tone_mapped_row_scalar(m, zero, curve, &dithers, &luma[done..], &cb[done..], &cr[done..], &mut out[done..]);
    }
}

fn tone_mapped_row_scalar(
    m: RealMatrix,
    zero: IntegerMatrix,
    curve: &ToneCurve,
    dithers: &[f32; 8],
    luma: &[i32],
    cb: &[i32],
    cr: &[i32],
    out: &mut [[u8; 4]],
) {
    for (x, (((pixel, luma), cb), cr)) in out.iter_mut().zip(luma).zip(cb).zip(cr).enumerate() {
        let light = (luma - zero.luma_zero) as f32 * m.luma;
        let (cb, cr) = ((cb - zero.chroma_zero) as f32, (cr - zero.chroma_zero) as f32);
        let mapped =
            curve.map([light + cr * m.red_cr, light + cb * m.green_cb + cr * m.green_cr, light + cb * m.blue_cb]);
        let dither = dithers[x % 8];
        let [r, g, b] = mapped.map(|value| (value + dither) as u8);
        *pixel = [r, g, b, 255];
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn table_at_neon(table: &[f32], pos: core::arch::aarch64::float32x4_t) -> core::arch::aarch64::float32x4_t {
    use core::arch::aarch64::*;

    let zero = vdupq_n_f32(0.0);
    let one = vdupq_n_f32(1.0);
    let steps = vdupq_n_f32(crate::tone::STEPS as f32);
    let max_idx = vdupq_n_u32(crate::tone::STEPS as u32);
    let clamped = vminnmq_f32(vmaxnmq_f32(pos, zero), one);
    let scaled = vmulq_f32(clamped, steps);
    let idx = vminq_u32(vcvtq_u32_f32(scaled), max_idx);
    let frac = vsubq_f32(scaled, vcvtq_f32_u32(idx));
    let i0 = vgetq_lane_u32::<0>(idx) as usize;
    let i1 = vgetq_lane_u32::<1>(idx) as usize;
    let i2 = vgetq_lane_u32::<2>(idx) as usize;
    let i3 = vgetq_lane_u32::<3>(idx) as usize;
    let ptr = table.as_ptr();
    // SAFETY: caller verified `table.len() >= STEPS + 2` and every index is clamped to `<= STEPS`.
    let (p0, p1, p2, p3) =
        unsafe { (vld1_f32(ptr.add(i0)), vld1_f32(ptr.add(i1)), vld1_f32(ptr.add(i2)), vld1_f32(ptr.add(i3))) };
    let ab = vcombine_f32(p0, p1);
    let cd = vcombine_f32(p2, p3);
    let low = vuzp1q_f32(ab, cd);
    let high = vuzp2q_f32(ab, cd);
    vaddq_f32(low, vmulq_f32(vsubq_f32(high, low), frac))
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn map_quad_neon(
    tables: &crate::tone::ToneTables<'_>,
    r_code: core::arch::aarch64::float32x4_t,
    g_code: core::arch::aarch64::float32x4_t,
    b_code: core::arch::aarch64::float32x4_t,
) -> (core::arch::aarch64::float32x4_t, core::arch::aarch64::float32x4_t, core::arch::aarch64::float32x4_t) {
    use core::arch::aarch64::*;

    let zero = vdupq_n_f32(0.0);
    let one = vdupq_n_f32(1.0);
    // SAFETY: caller verified all lookup tables have length `>= STEPS + 2`.
    let (mut lr, mut lg, mut lb) = unsafe {
        (
            table_at_neon(tables.linear, r_code),
            table_at_neon(tables.linear, g_code),
            table_at_neon(tables.linear, b_code),
        )
    };
    if let Some(sys) = tables.hlg_system_gain {
        let scene = vaddq_f32(
            vaddq_f32(vmulq_f32(vdupq_n_f32(0.2627), lr), vmulq_f32(vdupq_n_f32(0.678), lg)),
            vmulq_f32(vdupq_n_f32(0.0593), lb),
        );
        // SAFETY: caller verified `sys.len() >= STEPS + 2`.
        let gain = unsafe { table_at_neon(sys, vsqrtq_f32(vmaxnmq_f32(scene, zero))) };
        lr = vmulq_f32(lr, gain);
        lg = vmulq_f32(lg, gain);
        lb = vmulq_f32(lb, gain);
    }
    let mut r = vsubq_f32(
        vsubq_f32(vmulq_f32(vdupq_n_f32(1.660_491), lr), vmulq_f32(vdupq_n_f32(0.587_641_1), lg)),
        vmulq_f32(vdupq_n_f32(0.072_849_9), lb),
    );
    let mut g = vsubq_f32(
        vaddq_f32(vmulq_f32(vdupq_n_f32(-0.124_550_5), lr), vmulq_f32(vdupq_n_f32(1.132_899_9), lg)),
        vmulq_f32(vdupq_n_f32(0.008_349_4), lb),
    );
    let mut b = vaddq_f32(
        vsubq_f32(vmulq_f32(vdupq_n_f32(-0.018_150_8), lr), vmulq_f32(vdupq_n_f32(0.100_578_9), lg)),
        vmulq_f32(vdupq_n_f32(1.118_729_7), lb),
    );
    let lowest = vminnmq_f32(vminnmq_f32(r, g), b);
    if vminvq_f32(lowest) < 0.0 {
        let lum = vaddq_f32(
            vaddq_f32(vmulq_f32(vdupq_n_f32(0.2126), r), vmulq_f32(vdupq_n_f32(0.7152), g)),
            vmulq_f32(vdupq_n_f32(0.0722), b),
        );
        let in_gamut = vcgeq_f32(lowest, zero);
        let pos_lum = vcgtq_f32(lum, zero);
        let denom = vmaxnmq_f32(vsubq_f32(lum, lowest), vdupq_n_f32(1e-30));
        let keep = vdivq_f32(lum, denom);
        let cr = vbslq_f32(pos_lum, vaddq_f32(lum, vmulq_f32(vsubq_f32(r, lum), keep)), zero);
        let cg = vbslq_f32(pos_lum, vaddq_f32(lum, vmulq_f32(vsubq_f32(g, lum), keep)), zero);
        let cb = vbslq_f32(pos_lum, vaddq_f32(lum, vmulq_f32(vsubq_f32(b, lum), keep)), zero);
        r = vbslq_f32(in_gamut, r, cr);
        g = vbslq_f32(in_gamut, g, cg);
        b = vbslq_f32(in_gamut, b, cb);
    }
    let peak = vdupq_n_f32(tables.peak);
    let brightest = vmaxnmq_f32(vmaxnmq_f32(r, g), b);
    let over_peak = vcgeq_f32(brightest, peak);
    let ratio = vmaxnmq_f32(vdivq_f32(brightest, peak), zero);
    // SAFETY: caller verified `tables.gain.len() >= STEPS + 2`.
    let gain_lo = unsafe { table_at_neon(tables.gain, vsqrtq_f32(vsqrtq_f32(ratio))) };
    let gain_hi = vdivq_f32(one, vmaxnmq_f32(brightest, peak));
    let gain = vbslq_f32(over_peak, gain_hi, gain_lo);
    r = vmulq_f32(r, gain);
    g = vmulq_f32(g, gain);
    b = vmulq_f32(b, gain);
    // SAFETY: caller verified `tables.encode.len() >= STEPS + 2`.
    unsafe {
        (
            table_at_neon(tables.encode, vsqrtq_f32(vmaxnmq_f32(r, zero))),
            table_at_neon(tables.encode, vsqrtq_f32(vmaxnmq_f32(g, zero))),
            table_at_neon(tables.encode, vsqrtq_f32(vmaxnmq_f32(b, zero))),
        )
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn tone_mapped_row_neon(
    m: RealMatrix,
    zero_m: IntegerMatrix,
    tables: &crate::tone::ToneTables<'_>,
    dithers: &[f32; 8],
    luma: &[i32],
    cb: &[i32],
    cr: &[i32],
    out: &mut [[u8; 4]],
) -> usize {
    use core::arch::aarch64::*;

    let min_len = crate::tone::STEPS + 2;
    if tables.linear.len() < min_len
        || tables.gain.len() < min_len
        || tables.encode.len() < min_len
        || tables.hlg_system_gain.is_some_and(|t| t.len() < min_len)
    {
        return 0;
    }
    let len = out.len().min(luma.len()).min(cb.len()).min(cr.len());
    let chunks = len / 8;
    let luma_zero = vdupq_n_s32(zero_m.luma_zero);
    let chroma_zero = vdupq_n_s32(zero_m.chroma_zero);
    let k_luma = vdupq_n_f32(m.luma);
    let k_red_cr = vdupq_n_f32(m.red_cr);
    let k_green_cb = vdupq_n_f32(m.green_cb);
    let k_green_cr = vdupq_n_f32(m.green_cr);
    let k_blue_cb = vdupq_n_f32(m.blue_cb);
    let fzero = vdupq_n_f32(0.0);
    let fmax = vdupq_n_f32(255.0);
    let alpha = vdup_n_u8(255);
    // SAFETY: `dithers` has length 8, so offsets 0..4 and 4..8 are in bounds.
    let (dither_lo, dither_hi) = unsafe { (vld1q_f32(dithers.as_ptr()), vld1q_f32(dithers.as_ptr().add(4))) };

    for index in 0..chunks {
        let offset = index * 8;
        // SAFETY: `index < chunks` guarantees `offset + 8 <= len` for `luma`, `cb`, `cr`, and `out`.
        unsafe {
            let y0 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(luma.as_ptr().add(offset)), luma_zero));
            let y1 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(luma.as_ptr().add(offset + 4)), luma_zero));
            let u0 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(cb.as_ptr().add(offset)), chroma_zero));
            let u1 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(cb.as_ptr().add(offset + 4)), chroma_zero));
            let v0 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(cr.as_ptr().add(offset)), chroma_zero));
            let v1 = vcvtq_f32_s32(vsubq_s32(vld1q_s32(cr.as_ptr().add(offset + 4)), chroma_zero));

            let light0 = vmulq_f32(y0, k_luma);
            let light1 = vmulq_f32(y1, k_luma);

            let (r0, g0, b0) = map_quad_neon(
                tables,
                vaddq_f32(light0, vmulq_f32(v0, k_red_cr)),
                vaddq_f32(vaddq_f32(light0, vmulq_f32(u0, k_green_cb)), vmulq_f32(v0, k_green_cr)),
                vaddq_f32(light0, vmulq_f32(u0, k_blue_cb)),
            );
            let (r1, g1, b1) = map_quad_neon(
                tables,
                vaddq_f32(light1, vmulq_f32(v1, k_red_cr)),
                vaddq_f32(vaddq_f32(light1, vmulq_f32(u1, k_green_cb)), vmulq_f32(v1, k_green_cr)),
                vaddq_f32(light1, vmulq_f32(u1, k_blue_cb)),
            );

            let quant = |lo, hi| {
                let q0 = vcvtq_u32_f32(vminnmq_f32(vmaxnmq_f32(vaddq_f32(lo, dither_lo), fzero), fmax));
                let q1 = vcvtq_u32_f32(vminnmq_f32(vmaxnmq_f32(vaddq_f32(hi, dither_hi), fzero), fmax));
                vqmovn_u16(vcombine_u16(vqmovn_u32(q0), vqmovn_u32(q1)))
            };
            let rgba = uint8x8x4_t(quant(r0, r1), quant(g0, g1), quant(b0, b1), alpha);
            vst4_u8(out.as_mut_ptr().add(offset).cast(), rgba);
        }
    }
    chunks * 8
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn table_at_avx2(table: &[f32], pos: core::arch::x86_64::__m256) -> core::arch::x86_64::__m256 {
    use core::arch::x86_64::*;

    let zero = _mm256_setzero_ps();
    let one = _mm256_set1_ps(1.0);
    let steps = _mm256_set1_ps(crate::tone::STEPS as f32);
    let max_idx = _mm256_set1_epi32(crate::tone::STEPS as i32);
    let clamped = _mm256_min_ps(_mm256_max_ps(pos, zero), one);
    let scaled = _mm256_mul_ps(clamped, steps);
    let idx = _mm256_min_epi32(_mm256_max_epi32(_mm256_cvttps_epi32(scaled), _mm256_setzero_si256()), max_idx);
    let frac = _mm256_sub_ps(scaled, _mm256_cvtepi32_ps(idx));
    let ptr = table.as_ptr();
    // SAFETY: caller verified `table.len() >= STEPS + 2` and `idx` is clamped to `0..=STEPS`.
    let (low, high) = unsafe { (_mm256_i32gather_ps::<4>(ptr, idx), _mm256_i32gather_ps::<4>(ptr.add(1), idx)) };
    _mm256_add_ps(low, _mm256_mul_ps(_mm256_sub_ps(high, low), frac))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn tone_mapped_row_avx2(
    m: RealMatrix,
    zero_m: IntegerMatrix,
    tables: &crate::tone::ToneTables<'_>,
    dithers: &[f32; 8],
    luma: &[i32],
    cb: &[i32],
    cr: &[i32],
    out: &mut [[u8; 4]],
) -> usize {
    use core::arch::x86_64::*;

    let min_len = crate::tone::STEPS + 2;
    if tables.linear.len() < min_len
        || tables.gain.len() < min_len
        || tables.encode.len() < min_len
        || tables.hlg_system_gain.is_some_and(|t| t.len() < min_len)
    {
        return 0;
    }
    let len = out.len().min(luma.len()).min(cb.len()).min(cr.len());
    let chunks = len / 8;
    let luma_zero = _mm256_set1_epi32(zero_m.luma_zero);
    let chroma_zero = _mm256_set1_epi32(zero_m.chroma_zero);
    let k_luma = _mm256_set1_ps(m.luma);
    let k_red_cr = _mm256_set1_ps(m.red_cr);
    let k_green_cb = _mm256_set1_ps(m.green_cb);
    let k_green_cr = _mm256_set1_ps(m.green_cr);
    let k_blue_cb = _mm256_set1_ps(m.blue_cb);
    let fzero = _mm256_setzero_ps();
    let fone = _mm256_set1_ps(1.0);
    let fmax = _mm256_set1_ps(255.0);
    let peak = _mm256_set1_ps(tables.peak);
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    // SAFETY: `dithers` has length 8, so 32 bytes are readable.
    let dither = unsafe { _mm256_loadu_ps(dithers.as_ptr()) };

    for index in 0..chunks {
        let offset = index * 8;
        // SAFETY: `index < chunks` guarantees `offset + 8 <= len` for `luma`, `cb`, `cr`, and `out`, and tables are `>= STEPS + 2`.
        unsafe {
            let y =
                _mm256_cvtepi32_ps(_mm256_sub_epi32(_mm256_loadu_si256(luma.as_ptr().add(offset).cast()), luma_zero));
            let u =
                _mm256_cvtepi32_ps(_mm256_sub_epi32(_mm256_loadu_si256(cb.as_ptr().add(offset).cast()), chroma_zero));
            let v =
                _mm256_cvtepi32_ps(_mm256_sub_epi32(_mm256_loadu_si256(cr.as_ptr().add(offset).cast()), chroma_zero));

            let light = _mm256_mul_ps(y, k_luma);
            let r_code = _mm256_add_ps(light, _mm256_mul_ps(v, k_red_cr));
            let g_code =
                _mm256_add_ps(_mm256_add_ps(light, _mm256_mul_ps(u, k_green_cb)), _mm256_mul_ps(v, k_green_cr));
            let b_code = _mm256_add_ps(light, _mm256_mul_ps(u, k_blue_cb));

            let mut lr = table_at_avx2(tables.linear, r_code);
            let mut lg = table_at_avx2(tables.linear, g_code);
            let mut lb = table_at_avx2(tables.linear, b_code);

            if let Some(sys) = tables.hlg_system_gain {
                let scene = _mm256_add_ps(
                    _mm256_add_ps(_mm256_mul_ps(_mm256_set1_ps(0.2627), lr), _mm256_mul_ps(_mm256_set1_ps(0.678), lg)),
                    _mm256_mul_ps(_mm256_set1_ps(0.0593), lb),
                );
                let gain = table_at_avx2(sys, _mm256_sqrt_ps(_mm256_max_ps(scene, fzero)));
                lr = _mm256_mul_ps(lr, gain);
                lg = _mm256_mul_ps(lg, gain);
                lb = _mm256_mul_ps(lb, gain);
            }

            let mut r = _mm256_sub_ps(
                _mm256_sub_ps(
                    _mm256_mul_ps(_mm256_set1_ps(1.660_491), lr),
                    _mm256_mul_ps(_mm256_set1_ps(0.587_641_1), lg),
                ),
                _mm256_mul_ps(_mm256_set1_ps(0.072_849_9), lb),
            );
            let mut g = _mm256_sub_ps(
                _mm256_add_ps(
                    _mm256_mul_ps(_mm256_set1_ps(-0.124_550_5), lr),
                    _mm256_mul_ps(_mm256_set1_ps(1.132_899_9), lg),
                ),
                _mm256_mul_ps(_mm256_set1_ps(0.008_349_4), lb),
            );
            let mut b = _mm256_add_ps(
                _mm256_sub_ps(
                    _mm256_mul_ps(_mm256_set1_ps(-0.018_150_8), lr),
                    _mm256_mul_ps(_mm256_set1_ps(0.100_578_9), lg),
                ),
                _mm256_mul_ps(_mm256_set1_ps(1.118_729_7), lb),
            );

            let lowest = _mm256_min_ps(_mm256_min_ps(r, g), b);
            if _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_LT_OQ>(lowest, fzero)) != 0 {
                let lum = _mm256_add_ps(
                    _mm256_add_ps(_mm256_mul_ps(_mm256_set1_ps(0.2126), r), _mm256_mul_ps(_mm256_set1_ps(0.7152), g)),
                    _mm256_mul_ps(_mm256_set1_ps(0.0722), b),
                );
                let in_gamut = _mm256_cmp_ps::<_CMP_GE_OQ>(lowest, fzero);
                let pos_lum = _mm256_cmp_ps::<_CMP_GT_OQ>(lum, fzero);
                let denom = _mm256_max_ps(_mm256_sub_ps(lum, lowest), _mm256_set1_ps(1e-30));
                let keep = _mm256_div_ps(lum, denom);
                let cr_g =
                    _mm256_blendv_ps(fzero, _mm256_add_ps(lum, _mm256_mul_ps(_mm256_sub_ps(r, lum), keep)), pos_lum);
                let cg_g =
                    _mm256_blendv_ps(fzero, _mm256_add_ps(lum, _mm256_mul_ps(_mm256_sub_ps(g, lum), keep)), pos_lum);
                let cb_g =
                    _mm256_blendv_ps(fzero, _mm256_add_ps(lum, _mm256_mul_ps(_mm256_sub_ps(b, lum), keep)), pos_lum);
                r = _mm256_blendv_ps(cr_g, r, in_gamut);
                g = _mm256_blendv_ps(cg_g, g, in_gamut);
                b = _mm256_blendv_ps(cb_g, b, in_gamut);
            }

            let brightest = _mm256_max_ps(_mm256_max_ps(r, g), b);
            let over_peak = _mm256_cmp_ps::<_CMP_GE_OQ>(brightest, peak);
            let ratio = _mm256_max_ps(_mm256_div_ps(brightest, peak), fzero);
            let gain_lo = table_at_avx2(tables.gain, _mm256_sqrt_ps(_mm256_sqrt_ps(ratio)));
            let gain_hi = _mm256_div_ps(fone, _mm256_max_ps(brightest, peak));
            let gain = _mm256_blendv_ps(gain_lo, gain_hi, over_peak);

            let er = table_at_avx2(tables.encode, _mm256_sqrt_ps(_mm256_max_ps(_mm256_mul_ps(r, gain), fzero)));
            let eg = table_at_avx2(tables.encode, _mm256_sqrt_ps(_mm256_max_ps(_mm256_mul_ps(g, gain), fzero)));
            let eb = table_at_avx2(tables.encode, _mm256_sqrt_ps(_mm256_max_ps(_mm256_mul_ps(b, gain), fzero)));

            let ir = _mm256_cvttps_epi32(_mm256_min_ps(_mm256_max_ps(_mm256_add_ps(er, dither), fzero), fmax));
            let ig = _mm256_cvttps_epi32(_mm256_min_ps(_mm256_max_ps(_mm256_add_ps(eg, dither), fzero), fmax));
            let ib = _mm256_cvttps_epi32(_mm256_min_ps(_mm256_max_ps(_mm256_add_ps(eb, dither), fzero), fmax));

            let rgba = _mm256_or_si256(
                _mm256_or_si256(ir, _mm256_slli_epi32(ig, 8)),
                _mm256_or_si256(_mm256_slli_epi32(ib, 16), alpha),
            );
            _mm256_storeu_si256(out.as_mut_ptr().add(offset).cast(), rgba);
        }
    }
    chunks * 8
}

fn plain_row_scalar(m: IntegerMatrix, biases: &[i32; 8], luma: &[i32], cb: &[i32], cr: &[i32], out: &mut [[u8; 4]]) {
    for (x, (((pixel, luma), cb), cr)) in out.iter_mut().zip(luma).zip(cb).zip(cr).enumerate() {
        let light = (luma - m.luma_zero) * m.luma + biases[x % 8];
        let (cb, cr) = (cb - m.chroma_zero, cr - m.chroma_zero);
        let byte = |value: i32| (value >> m.shift).clamp(0, 255) as u8;
        *pixel = [
            byte(light + cr * m.red_cr),
            byte(light + cb * m.green_cb + cr * m.green_cr),
            byte(light + cb * m.blue_cb),
            255,
        ];
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn plain_row_neon(
    m: IntegerMatrix,
    biases: &[i32; 8],
    luma: &[i32],
    cb: &[i32],
    cr: &[i32],
    out: &mut [[u8; 4]],
) -> usize {
    use core::arch::aarch64::*;

    let len = out.len().min(luma.len()).min(cb.len()).min(cr.len());
    let chunks = len / 8;
    let luma_zero = vdupq_n_s32(m.luma_zero);
    let chroma_zero = vdupq_n_s32(m.chroma_zero);
    let k_luma = vdupq_n_s32(m.luma);
    let k_red_cr = vdupq_n_s32(m.red_cr);
    let k_green_cb = vdupq_n_s32(m.green_cb);
    let k_green_cr = vdupq_n_s32(m.green_cr);
    let k_blue_cb = vdupq_n_s32(m.blue_cb);
    let neg_shift = vdupq_n_s32(-(m.shift as i32));
    let alpha = vdup_n_u8(255);
    // SAFETY: biases has length 8, so offsets 0..4 and 4..8 are in bounds.
    let (bias_lo, bias_hi) = unsafe { (vld1q_s32(biases.as_ptr()), vld1q_s32(biases.as_ptr().add(4))) };

    for index in 0..chunks {
        let offset = index * 8;
        // SAFETY: index < chunks guarantees offset + 8 <= len for luma, cb, cr, and out.
        unsafe {
            let y0 = vsubq_s32(vld1q_s32(luma.as_ptr().add(offset)), luma_zero);
            let y1 = vsubq_s32(vld1q_s32(luma.as_ptr().add(offset + 4)), luma_zero);
            let u0 = vsubq_s32(vld1q_s32(cb.as_ptr().add(offset)), chroma_zero);
            let u1 = vsubq_s32(vld1q_s32(cb.as_ptr().add(offset + 4)), chroma_zero);
            let v0 = vsubq_s32(vld1q_s32(cr.as_ptr().add(offset)), chroma_zero);
            let v1 = vsubq_s32(vld1q_s32(cr.as_ptr().add(offset + 4)), chroma_zero);

            let light0 = vmlaq_s32(bias_lo, y0, k_luma);
            let light1 = vmlaq_s32(bias_hi, y1, k_luma);

            let r0 = vshlq_s32(vmlaq_s32(light0, v0, k_red_cr), neg_shift);
            let r1 = vshlq_s32(vmlaq_s32(light1, v1, k_red_cr), neg_shift);
            let g0 = vshlq_s32(vmlaq_s32(vmlaq_s32(light0, u0, k_green_cb), v0, k_green_cr), neg_shift);
            let g1 = vshlq_s32(vmlaq_s32(vmlaq_s32(light1, u1, k_green_cb), v1, k_green_cr), neg_shift);
            let b0 = vshlq_s32(vmlaq_s32(light0, u0, k_blue_cb), neg_shift);
            let b1 = vshlq_s32(vmlaq_s32(light1, u1, k_blue_cb), neg_shift);

            let rgba = uint8x8x4_t(
                vqmovn_u16(vcombine_u16(vqmovun_s32(r0), vqmovun_s32(r1))),
                vqmovn_u16(vcombine_u16(vqmovun_s32(g0), vqmovun_s32(g1))),
                vqmovn_u16(vcombine_u16(vqmovun_s32(b0), vqmovun_s32(b1))),
                alpha,
            );
            vst4_u8(out.as_mut_ptr().add(offset).cast(), rgba);
        }
    }
    chunks * 8
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn plain_row_avx2(
    m: IntegerMatrix,
    biases: &[i32; 8],
    luma: &[i32],
    cb: &[i32],
    cr: &[i32],
    out: &mut [[u8; 4]],
) -> usize {
    use core::arch::x86_64::*;

    let len = out.len().min(luma.len()).min(cb.len()).min(cr.len());
    let chunks = len / 8;
    let luma_zero = _mm256_set1_epi32(m.luma_zero);
    let chroma_zero = _mm256_set1_epi32(m.chroma_zero);
    let k_luma = _mm256_set1_epi32(m.luma);
    let k_red_cr = _mm256_set1_epi32(m.red_cr);
    let k_green_cb = _mm256_set1_epi32(m.green_cb);
    let k_green_cr = _mm256_set1_epi32(m.green_cr);
    let k_blue_cb = _mm256_set1_epi32(m.blue_cb);
    let shift = _mm_cvtsi32_si128(m.shift as i32);
    let zero = _mm256_setzero_si256();
    let max_byte = _mm256_set1_epi32(255);
    let alpha = _mm256_set1_epi32(0xFF00_0000u32 as i32);
    // SAFETY: biases has length 8, so 32 bytes are readable.
    let bias = unsafe { _mm256_loadu_si256(biases.as_ptr().cast()) };

    for index in 0..chunks {
        let offset = index * 8;
        // SAFETY: index < chunks guarantees offset + 8 <= len for luma, cb, cr, and out.
        unsafe {
            let y = _mm256_sub_epi32(_mm256_loadu_si256(luma.as_ptr().add(offset).cast()), luma_zero);
            let u = _mm256_sub_epi32(_mm256_loadu_si256(cb.as_ptr().add(offset).cast()), chroma_zero);
            let v = _mm256_sub_epi32(_mm256_loadu_si256(cr.as_ptr().add(offset).cast()), chroma_zero);

            let light = _mm256_add_epi32(_mm256_mullo_epi32(y, k_luma), bias);
            let r = _mm256_sra_epi32(_mm256_add_epi32(light, _mm256_mullo_epi32(v, k_red_cr)), shift);
            let g = _mm256_sra_epi32(
                _mm256_add_epi32(
                    _mm256_add_epi32(light, _mm256_mullo_epi32(u, k_green_cb)),
                    _mm256_mullo_epi32(v, k_green_cr),
                ),
                shift,
            );
            let b = _mm256_sra_epi32(_mm256_add_epi32(light, _mm256_mullo_epi32(u, k_blue_cb)), shift);

            let r = _mm256_min_epi32(_mm256_max_epi32(r, zero), max_byte);
            let g = _mm256_min_epi32(_mm256_max_epi32(g, zero), max_byte);
            let b = _mm256_min_epi32(_mm256_max_epi32(b, zero), max_byte);

            let rgba = _mm256_or_si256(
                _mm256_or_si256(r, _mm256_slli_epi32(g, 8)),
                _mm256_or_si256(_mm256_slli_epi32(b, 16), alpha),
            );
            _mm256_storeu_si256(out.as_mut_ptr().add(offset).cast(), rgba);
        }
    }
    chunks * 8
}

fn straight([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let alpha = u32::from(a);
    let divided = |value: u8| ((u32::from(value) * 255 + alpha / 2) / alpha).min(255) as u8;
    [divided(r), divided(g), divided(b), a]
}

trait Sample: Copy + Sync {
    fn value(self) -> i32;
}

impl Sample for u8 {
    #[inline(always)]
    fn value(self) -> i32 {
        i32::from(self)
    }
}

impl Sample for [u8; 2] {
    #[inline(always)]
    fn value(self) -> i32 {
        i32::from(u16::from_le_bytes(self))
    }
}

#[inline(always)]
fn p010_value(sample: [u8; 2]) -> i32 {
    i32::from(u16::from_le_bytes(sample) >> 6)
}

fn box_weights(count: usize, cosited: bool) -> impl Iterator<Item = (usize, i32)> {
    let last = if cosited { count + 1 } else { count };
    (0..last).map(move |index| match (cosited, index) {
        (true, 0) => (0, 3),
        (true, index) if index == count => (index, 1),
        (_, index) => (index, 4),
    })
}

fn box_row<S: Sample>(plane: &[S], stride: usize, y: usize, level: u32, out: &mut [i32]) {
    box_row_with(plane, stride, y, level, out, S::value);
}

fn box_row_with<S: Copy>(plane: &[S], stride: usize, y: usize, level: u32, out: &mut [i32], decode: fn(S) -> i32) {
    let side = 1usize << level;
    if level == 0 {
        for (value, &sample) in out.iter_mut().zip(&plane[y * stride..(y + 1) * stride]) {
            *value = decode(sample) << FRACTION_BITS;
        }
        return;
    }
    out.fill(0);
    for row in plane[y * side * stride..(y + 1) * side * stride].chunks_exact(stride) {
        for (value, block) in out.iter_mut().zip(row.chunks_exact(side)) {
            *value += block.iter().map(|&sample| decode(sample)).sum::<i32>();
        }
    }
    match (2 * level).checked_sub(FRACTION_BITS) {
        None | Some(0) => out.iter_mut().for_each(|value| *value <<= FRACTION_BITS - 2 * level),
        Some(shift) => out.iter_mut().for_each(|value| *value = (*value + (1 << (shift - 1))) >> shift),
    }
}

pub(crate) fn stretch_rows(rgba: &[u8], width: usize, stretched: usize, out: &mut [u8]) {
    let taps: Vec<([usize; 4], [f32; 4])> = (0..stretched)
        .map(|x| {
            let at = (x as f32 + 0.5) * width as f32 / stretched as f32 - 0.5;
            let base = at.floor();
            let t = at - base;
            let index = |offset: i64| (base as i64 + offset).clamp(0, width as i64 - 1) as usize;
            let weights = [
                ((-0.5 * t + 1.0) * t - 0.5) * t,
                (1.5 * t - 2.5) * t * t + 1.0,
                ((-1.5 * t + 2.0) * t + 0.5) * t,
                (0.5 * t - 0.5) * t * t,
            ];
            ([index(-1), index(0), index(1), index(2)], weights)
        })
        .collect();
    for (row, out) in rgba.chunks_exact(width * 4).zip(out.chunks_exact_mut(stretched * 4)) {
        let row = row.as_chunks::<4>().0;
        for (pixel, (indices, weights)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&taps) {
            *pixel = std::array::from_fn(|channel| {
                let sum: f32 =
                    indices.iter().zip(weights).map(|(&at, weight)| f32::from(row[at][channel]) * weight).sum();
                (sum + 0.5) as u8
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planes(chroma: Chroma, depth: u32, width: usize, height: usize, colour: Colour) -> Planes {
        Planes { format: PlaneFormat { chroma, depth, alpha: false }, colour, premultiplied: false, width, height }
    }

    fn raw(planes: &Planes, luma: impl Fn(usize, usize) -> u16, cb: u16, cr: u16) -> Vec<u8> {
        let (chroma_width, chroma_height) = planes.format.chroma_size(planes.width, planes.height);
        let luma = (0..planes.height).flat_map(|y| (0..planes.width).map(move |x| (x, y))).map(|(x, y)| luma(x, y));
        let count = chroma_width * chroma_height;
        let samples = luma.chain(std::iter::repeat_n(cb, count)).chain(std::iter::repeat_n(cr, count));
        if planes.format.depth == 8 {
            samples.map(|sample| sample as u8).collect()
        } else {
            samples.flat_map(u16::to_le_bytes).collect()
        }
    }

    fn converted(planes: Planes, tone: ToneMapping, raw: &[u8], level: u32) -> Vec<u8> {
        let converter = Converter::new(planes, tone);
        let mut rgba = vec![0; converter.output_len(level)];
        converter.convert(raw, level, &mut rgba);
        rgba
    }

    fn bt709(full_range: bool) -> Colour {
        Colour { matrix: YuvMatrix::Bt709, full_range, ..Colour::default() }
    }

    #[test]
    fn plane_format_names_are_read_and_the_rest_is_left_to_ffmpeg() {
        let read = |name| PlaneFormat::from_name(name).map(|format| (format.chroma, format.depth, format.alpha));
        assert_eq!(read("yuv420p"), Some((Chroma::Yuv420, 8, false)));
        assert_eq!(read("yuvj422p"), Some((Chroma::Yuv422, 8, false)));
        assert_eq!(read("yuva444p12le"), Some((Chroma::Yuv444, 12, true)));
        for other in ["rgb24", "gbrp10le", "yuv410p", "yuv420p10be", "yuv420p16le", "pal8", "nv12", "yuv"] {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn black_white_and_a_known_colour_convert_in_both_ranges() {
        for chroma in [Chroma::Yuv420, Chroma::Yuv422, Chroma::Yuv444] {
            for depth in [8, 10, 12] {
                let step = 1u16 << (depth - 8);
                let limited = planes(chroma, depth, 16, 8, bt709(false));
                let level = |value: u16| value * step;
                for (luma, cb, cr, want) in
                    [(16, 128, 128, [0, 0, 0]), (235, 128, 128, [255; 3]), (88, 103, 206, [224, 48, 32])]
                {
                    let raw = raw(&limited, |_, _| level(luma), level(cb), level(cr));
                    for pixel in converted(limited, ToneMapping::Auto, &raw, 0).as_chunks::<4>().0 {
                        for channel in 0..3 {
                            assert!(pixel[channel].abs_diff(want[channel]) <= 2, "{chroma:?} {depth}: {pixel:?}");
                        }
                        assert_eq!(pixel[3], 255);
                    }
                }
                let full = planes(chroma, depth, 16, 8, bt709(true));
                let top = ((1u32 << depth) - 1) as u16;
                let raw = raw(&full, |x, _| if x < 8 { 0 } else { top }, level(128), level(128));
                let rgba = converted(full, ToneMapping::Auto, &raw, 0);
                assert_eq!((&rgba[..3], &rgba[60..63]), (&[0u8; 3][..], &[255u8; 3][..]));
            }
        }
    }

    #[test]
    fn a_ten_bit_ramp_keeps_its_mean_level_between_eight_bit_steps() {
        let ramp = planes(Chroma::Yuv420, 10, 1024, 64, bt709(false));
        let raw = raw(&ramp, |x, _| 400 + (x / 128) as u16, 512, 512);
        let rgba = converted(ramp, ToneMapping::Auto, &raw, 0);
        for step in 0..8usize {
            let mut sum = 0.0;
            for y in 0..64 {
                for x in step * 128..(step + 1) * 128 {
                    sum += f64::from(rgba[(y * 1024 + x) * 4]);
                }
            }
            let want = (400.0 + step as f64 - 64.0) / 876.0 * 255.0;
            let mean = sum / (64.0 * 128.0);
            assert!((mean - want).abs() < 0.03, "10-bit level {} averages {mean:.3}, not {want:.3}", 400 + step);
        }
    }

    #[test]
    fn a_smaller_level_is_the_average_of_the_full_picture() {
        for siting in [Siting { left: true, top: false }, Siting { left: true, top: true }] {
            for chroma in [Chroma::Yuv420, Chroma::Yuv422, Chroma::Yuv444] {
                let shape = planes(chroma, 8, 64, 32, Colour { siting, ..bt709(false) });
                let mut frame = raw(&shape, |x, y| (60 + x + y) as u16, 0, 0);
                let (chroma_width, _) = shape.format.chroma_size(64, 32);
                let scale = 64 / chroma_width;
                for (index, sample) in frame[64 * 32..].iter_mut().enumerate() {
                    *sample = (110 + (index % chroma_width) * scale / 2) as u8;
                }
                let full = converted(shape, ToneMapping::Auto, &frame, 0);
                for level in 1..=4u32 {
                    let small = converted(shape, ToneMapping::Auto, &frame, level);
                    let (side, width) = (1usize << level, 64usize >> level);
                    for (index, pixel) in small.as_chunks::<4>().0.iter().enumerate() {
                        let (left, top) = (index % width * side, index / width * side);
                        for channel in 0..3 {
                            let block = (0..side * side)
                                .map(|at| full[((top + at / side) * 64 + left + at % side) * 4 + channel]);
                            let mean = block.map(f64::from).sum::<f64>() / (side * side) as f64;
                            let got = f64::from(pixel[channel]);
                            assert!((got - mean).abs() <= 1.0, "{chroma:?} level {level}: {got} against {mean}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hdr_is_tone_mapped_unless_that_is_turned_off() {
        let colour = Colour {
            matrix: YuvMatrix::Bt2020,
            transfer: Transfer::Pq,
            wide_gamut: true,
            siting: Siting { left: true, top: true },
            ..Colour::default()
        };
        let shape = planes(Chroma::Yuv420, 10, 16, 16, colour);
        let white_at_203_nits = 64 + (876.0f32 * 0.5807) as u16;
        let raw = raw(&shape, |_, _| white_at_203_nits, 512, 512);
        let mapped = converted(shape, ToneMapping::Auto, &raw, 0);
        assert!(mapped[0] > 205 && mapped[0] == mapped[1] && mapped[1] == mapped[2], "{:?}", &mapped[..4]);
        let plain = converted(shape, ToneMapping::None, &raw, 0);
        assert!((147..=149).contains(&plain[0]), "the stored number, 58 %, is {}", plain[0]);
    }

    #[test]
    fn a_smaller_level_of_an_hdr_picture_is_the_average_of_the_tone_mapped_one() {
        let colour =
            Colour { matrix: YuvMatrix::Bt2020, transfer: Transfer::Pq, wide_gamut: true, ..Colour::default() };
        let shape = planes(Chroma::Yuv420, 10, 32, 16, colour);
        let frame = raw(&shape, |x, y| if (x + y) % 2 == 0 { 64 } else { 723 }, 512, 512);
        let full = converted(shape, ToneMapping::Auto, &frame, 0);
        for level in 1..=4u32 {
            let small = converted(shape, ToneMapping::Auto, &frame, level);
            let (side, width) = (1usize << level, 32usize >> level);
            for (index, pixel) in small.as_chunks::<4>().0.iter().enumerate() {
                let (left, top) = (index % width * side, index / width * side);
                for channel in 0..3 {
                    let block =
                        (0..side * side).map(|at| full[((top + at / side) * 32 + left + at % side) * 4 + channel]);
                    let mean = block.map(f64::from).sum::<f64>() / (side * side) as f64;
                    let got = f64::from(pixel[channel]);
                    assert!((got - mean).abs() <= 1.0, "level {level}: {got} against {mean}");
                }
            }
        }
    }

    #[test]
    fn average_rows_reuses_scratch_across_sizes_and_levels() {
        let colour =
            Colour { matrix: YuvMatrix::Bt2020, transfer: Transfer::Pq, wide_gamut: true, ..Colour::default() };
        let cases = [(16, 16, 1), (64, 32, 4), (16, 16, 2), (32, 16, 3), (8, 8, 1), (16, 16, 1)];
        for (width, height, level) in cases {
            let shape = planes(Chroma::Yuv420, 10, width, height, colour);
            let frame = raw(&shape, |x, y| (64 + ((x * 37 + y * 53) % 660)) as u16, 512, 512);
            let converter = Converter::new(shape, ToneMapping::Auto);
            let full = converted(shape, ToneMapping::Auto, &frame, 0);
            let (side, out_width, out_height) = (1usize << level, width >> level, height >> level);
            let mut got = vec![0; converter.output_len(level)];
            converter.convert_rows(&frame, level, 0..out_height, &mut got);
            let mut want = vec![0; converter.output_len(level)];
            let bias = 1u32 << (2 * level - 1);
            let shift = 2 * level;
            for (index, pixel) in want.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (left, top) = (index % out_width * side, index / out_width * side);
                let mut sum = [0u32; 4];
                for dy in 0..side {
                    for dx in 0..side {
                        let offset = ((top + dy) * width + left + dx) * 4;
                        for channel in 0..4 {
                            sum[channel] += u32::from(full[offset + channel]);
                        }
                    }
                }
                *pixel = sum.map(|value| ((value + bias) >> shift) as u8);
            }
            assert_eq!(got, want, "{width}x{height} level {level}");
        }
    }

    #[test]
    fn a_picture_split_over_threads_is_the_same_as_one_done_by_rows() {
        let shape = planes(Chroma::Yuv420, 8, 2048, 1026, bt709(false));
        let frame: Vec<u8> = (0..shape.frame_len()).map(|index| (index * 31 % 251) as u8).collect();
        let converter = Converter::new(shape, ToneMapping::Auto);
        for level in [0, 1] {
            let mut whole = vec![0; converter.output_len(level)];
            converter.convert(&frame, level, &mut whole);
            let mut by_row = vec![0; converter.output_len(level)];
            let (width, height) = (2048 >> level, 1026 >> level);
            for (y, row) in by_row.chunks_exact_mut(width * 4).enumerate().take(height) {
                converter.convert_rows(&frame, level, y..y + 1, row);
            }
            assert!(whole == by_row, "level {level}");
        }
    }

    #[test]
    fn stretching_keeps_flat_colour_and_the_order_of_columns() {
        let row: Vec<u8> = (0..8u8).flat_map(|x| [x * 30, 100, 200, 255]).collect();
        let mut out = vec![0; 12 * 4];
        stretch_rows(&row, 8, 12, &mut out);
        let pixels = out.as_chunks::<4>().0;
        assert!(pixels.windows(2).all(|pair| pair[0][0] <= pair[1][0]), "{pixels:?}");
        assert!(pixels.iter().all(|pixel| pixel[1..] == [100, 200, 255]));
    }

    #[test]
    fn plain_row_simd_matches_scalar_on_edges_and_odd_widths() {
        let edge_samples = [0i32, 16, 128, 235, 240, 255];
        let mut luma = Vec::new();
        let mut cb = Vec::new();
        let mut cr = Vec::new();
        for &y in &edge_samples {
            for &u in &edge_samples {
                for &v in &edge_samples {
                    luma.push(y << FRACTION_BITS);
                    cb.push(u << FRACTION_BITS);
                    cr.push(v << FRACTION_BITS);
                }
            }
        }
        for full_range in [false, true] {
            let shape = planes(Chroma::Yuv420, 8, 32, 16, bt709(full_range));
            let converter = Converter::new(shape, ToneMapping::None);
            let biases: [i32; 8] = [1 << (converter.integer.shift - 1); 8];
            for width in [0usize, 1, 7, 8, 9, 15, 16, 17, luma.len()] {
                let mut got = vec![[0u8; 4]; width];
                let mut want = vec![[0u8; 4]; width];
                converter.plain_row(&luma[..width], &cb[..width], &cr[..width], 0, &mut got);
                plain_row_scalar(converter.integer, &biases, &luma[..width], &cb[..width], &cr[..width], &mut want);
                assert_eq!(got, want, "full_range={full_range} width={width}");
            }
        }
        let dithered = planes(Chroma::Yuv420, 10, 32, 16, bt709(false));
        let converter = Converter::new(dithered, ToneMapping::None);
        let luma10: Vec<i32> = (0..37).map(|index| (index * 113 % 1024) << FRACTION_BITS).collect();
        let cb10: Vec<i32> = (0..37).map(|index| (index * 197 % 1024) << FRACTION_BITS).collect();
        let cr10: Vec<i32> = (0..37).map(|index| (index * 251 % 1024) << FRACTION_BITS).collect();
        for (y, bayer_row) in BAYER.iter().enumerate() {
            let biases: [i32; 8] =
                std::array::from_fn(|x| (2 * i32::from(bayer_row[x]) + 1) << (converter.integer.shift - 7));
            let mut got = vec![[0u8; 4]; 37];
            let mut want = vec![[0u8; 4]; 37];
            converter.plain_row(&luma10, &cb10, &cr10, y, &mut got);
            plain_row_scalar(converter.integer, &biases, &luma10, &cb10, &cr10, &mut want);
            assert_eq!(got, want, "10-bit row {y}");
        }
    }

    #[test]
    fn nv12_and_p010_biplanar_match_planar_conversion() {
        let shape8 = planes(Chroma::Yuv420, 8, 16, 12, bt709(false));
        let (cw, ch) = shape8.format.chroma_size(16, 12);
        let y8: Vec<u8> = (0..16 * 12).map(|i| (16 + (i * 19 % 219)) as u8).collect();
        let cb8: Vec<u8> = (0..cw * ch).map(|i| (80 + (i * 17 % 96)) as u8).collect();
        let cr8: Vec<u8> = (0..cw * ch).map(|i| (90 + (i * 23 % 96)) as u8).collect();
        let mut planar8 = Vec::new();
        planar8.extend_from_slice(&y8);
        planar8.extend_from_slice(&cb8);
        planar8.extend_from_slice(&cr8);
        let mut nv12 = y8.clone();
        for (&u, &v) in cb8.iter().zip(&cr8) {
            nv12.push(u);
            nv12.push(v);
        }
        let c_planar8 = Converter::new_packed(shape8, ToneMapping::Auto, PlanePacking::Planar);
        let c_nv12 = Converter::new_packed(shape8, ToneMapping::Auto, PlanePacking::Biplanar);
        for level in 0..=1 {
            let (mut out_p, mut out_b) = (vec![0u8; c_planar8.output_len(level)], vec![0u8; c_nv12.output_len(level)]);
            c_planar8.convert(&planar8, level, &mut out_p);
            c_nv12.convert(&nv12, level, &mut out_b);
            assert_eq!(out_b, out_p, "nv12 level {level}");
        }

        let hdr = Colour {
            matrix: YuvMatrix::Bt2020,
            transfer: Transfer::Pq,
            wide_gamut: true,
            siting: Siting { left: true, top: true },
            ..Colour::default()
        };
        let shape10 = planes(Chroma::Yuv420, 10, 16, 12, hdr);
        let y10: Vec<u16> = (0..16 * 12).map(|i| 64 + ((i * 53) % 876) as u16).collect();
        let cb10: Vec<u16> = (0..cw * ch).map(|i| 384 + ((i * 29) % 256) as u16).collect();
        let cr10: Vec<u16> = (0..cw * ch).map(|i| 384 + ((i * 41) % 256) as u16).collect();
        let planar10: Vec<u8> = y10.iter().chain(&cb10).chain(&cr10).flat_map(|s| s.to_le_bytes()).collect();
        let p010: Vec<u8> = y10
            .iter()
            .copied()
            .chain(cb10.iter().zip(&cr10).flat_map(|(&u, &v)| [u, v]))
            .flat_map(|s| (s << 6).to_le_bytes())
            .collect();
        let c_planar10 = Converter::new_packed(shape10, ToneMapping::Auto, PlanePacking::Planar);
        let c_p010 = Converter::new_packed(shape10, ToneMapping::Auto, PlanePacking::P010);
        for level in 0..=1 {
            let (mut out_p, mut out_b) = (vec![0u8; c_planar10.output_len(level)], vec![0u8; c_p010.output_len(level)]);
            c_planar10.convert(&planar10, level, &mut out_p);
            c_p010.convert(&p010, level, &mut out_b);
            assert_eq!(out_b, out_p, "p010 level {level}");
        }

        assert_eq!(
            PlaneFormat::from_hw_name("nv12"),
            Some((PlaneFormat { chroma: Chroma::Yuv420, depth: 8, alpha: false }, PlanePacking::Biplanar))
        );
        assert_eq!(
            PlaneFormat::from_hw_name("p010le"),
            Some((PlaneFormat { chroma: Chroma::Yuv420, depth: 10, alpha: false }, PlanePacking::P010))
        );
    }

    #[test]
    fn converter_cache_reuses_tone_curve_tables_across_packings_and_sizes() {
        let hdr = Colour {
            matrix: YuvMatrix::Bt2020,
            transfer: Transfer::Pq,
            wide_gamut: true,
            peak_nits: 1000.0,
            ..Colour::default()
        };
        let a = Converter::new_packed(planes(Chroma::Yuv420, 10, 32, 16, hdr), ToneMapping::Auto, PlanePacking::Planar);
        let b = Converter::new_packed(planes(Chroma::Yuv420, 10, 32, 16, hdr), ToneMapping::Auto, PlanePacking::Planar);
        let c = Converter::new_packed(planes(Chroma::Yuv420, 10, 64, 32, hdr), ToneMapping::Auto, PlanePacking::P010);
        assert!(a.curve.as_ref().unwrap().shares_tables(b.curve.as_ref().unwrap()));
        assert!(a.curve.as_ref().unwrap().shares_tables(c.curve.as_ref().unwrap()));
    }

    #[test]
    fn tone_mapped_row_simd_matches_scalar_on_pq_and_hlg() {
        let luma: Vec<i32> = (0..41).map(|index| ((index * 173 + 17) % 1024) << FRACTION_BITS).collect();
        let cb: Vec<i32> = (0..41).map(|index| ((index * 269 + 83) % 1024) << FRACTION_BITS).collect();
        let cr: Vec<i32> = (0..41).map(|index| ((index * 311 + 19) % 1024) << FRACTION_BITS).collect();
        for transfer in [Transfer::Pq, Transfer::Hlg] {
            let colour = Colour { matrix: YuvMatrix::Bt2020, transfer, wide_gamut: true, ..Colour::default() };
            let shape = planes(Chroma::Yuv420, 10, 48, 16, colour);
            let converter = Converter::new(shape, ToneMapping::Auto);
            let curve = converter.curve.as_ref().unwrap();
            for width in [0usize, 1, 7, 8, 9, 15, 16, 17, 41] {
                for y in [0usize, 3, 7] {
                    let steps = &BAYER[y % 8];
                    let dithers: [f32; 8] = std::array::from_fn(|x| (2.0 * f32::from(steps[x]) + 1.0) / 128.0);
                    let mut got = vec![[0u8; 4]; width];
                    let mut want = vec![[0u8; 4]; width];
                    converter.tone_mapped_row(curve, &luma[..width], &cb[..width], &cr[..width], y, &mut got);
                    tone_mapped_row_scalar(
                        converter.real,
                        converter.integer,
                        curve,
                        &dithers,
                        &luma[..width],
                        &cb[..width],
                        &cr[..width],
                        &mut want,
                    );
                    assert_eq!(got, want, "{transfer:?} width={width} y={y}");
                }
            }
        }
    }
}
