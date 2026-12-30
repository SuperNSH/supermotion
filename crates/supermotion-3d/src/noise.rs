use std::{cell::RefCell, fmt, sync::OnceLock};

use rustc_hash::FxHashMap;

// why: tsx/noise.ts and tsx/math.ts run the same f64 operations in the same order; reordering one changes the bits.
const GRADIENTS_2D: [[f64; 2]; 8] =
    [[1.0, 1.0], [-1.0, 1.0], [1.0, -1.0], [-1.0, -1.0], [1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];

const GRADIENTS_3D: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, -1.0, -1.0],
];

const CURL_STEP: f64 = 1e-4;
const EXACT_INT_LIMIT: f64 = 4_503_599_627_370_496.0;
const FNV_OFFSET: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seed {
    Number(u32),
    Text(String),
}

impl Default for Seed {
    fn default() -> Self {
        Self::Number(0)
    }
}

impl From<u32> for Seed {
    fn from(number: u32) -> Self {
        Self::Number(number)
    }
}

impl From<&str> for Seed {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl fmt::Display for Seed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(number) => number.fmt(formatter),
            Self::Text(text) => formatter.write_str(text),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FbmOptions {
    pub octaves: u32,
    pub lacunarity: f64,
    pub gain: f64,
    pub seed: u32,
}

impl Default for FbmOptions {
    fn default() -> Self {
        Self { octaves: 4, lacunarity: 2.0, gain: 0.5, seed: 0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldSpec {
    Wind { x: f64, y: f64, z: f64 },
    Noise { scale: f64, strength: f64, speed: f64, seed: Seed },
    Vortex { x: f64, y: f64, strength: f64, radius: f64 },
    Point { x: f64, y: f64, z: f64, strength: f64, radius: f64 },
}

fn hash_number(seed: u32) -> u32 {
    let mut h = seed;
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

#[inline(always)]
fn fnv_step(h: u32, unit: u32) -> u32 {
    (h ^ unit).wrapping_mul(FNV_PRIME)
}

fn hash_text(text: &str) -> u32 {
    text.encode_utf16().fold(FNV_OFFSET, |h, unit| fnv_step(h, u32::from(unit)))
}

#[inline(always)]
fn hash_u32_decimal(mut h: u32, mut value: u32) -> u32 {
    let mut buf = [0u8; 10];
    let mut len = 0usize;
    loop {
        buf[len] = b'0' + (value % 10) as u8;
        len += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while len > 0 {
        len -= 1;
        h = fnv_step(h, u32::from(buf[len]));
    }
    h
}

#[inline(always)]
fn hash_u32_colon_u32(a: u32, b: u32) -> u32 {
    let h = fnv_step(hash_u32_decimal(FNV_OFFSET, a), u32::from(b':'));
    hash_u32_decimal(h, b)
}

fn curl3d_seeds(seed: &Seed) -> (u32, u32, u32) {
    match seed {
        Seed::Number(number) => {
            let base = fnv_step(hash_u32_decimal(FNV_OFFSET, *number), u32::from(b':'));
            (*number, fnv_step(base, u32::from(b'1')), fnv_step(base, u32::from(b'2')))
        }
        Seed::Text(text) => {
            let a = hash_text(text);
            let base = fnv_step(a, u32::from(b':'));
            (a, fnv_step(base, u32::from(b'1')), fnv_step(base, u32::from(b'2')))
        }
    }
}

pub fn hash_seed(seed: &Seed) -> u32 {
    match seed {
        Seed::Number(number) => hash_number(*number),
        Seed::Text(text) => hash_text(text),
    }
}

pub fn mulberry32(seed: u32) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state = state.wrapping_add(0x6d2b_79f5);
        let mut t = state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

pub(crate) fn build_perm(seed: u32) -> [u8; 512] {
    let mut next = mulberry32(hash_number(seed));
    let mut base: [u8; 256] = std::array::from_fn(|index| index as u8);
    for i in (1..256).rev() {
        base.swap(i, (next() * (i + 1) as f64).floor() as usize);
    }
    std::array::from_fn(|index| base[index & 255])
}

const INLINE_SLOTS: usize = 8;

struct PermCache {
    inline_len: usize,
    inline_seeds: [u32; INLINE_SLOTS],
    inline_perms: [[u8; 512]; INLINE_SLOTS],
    tables: FxHashMap<u32, Box<[u8; 512]>>,
}

impl Default for PermCache {
    fn default() -> Self {
        Self {
            inline_len: 0,
            inline_seeds: [0; INLINE_SLOTS],
            inline_perms: [[0; 512]; INLINE_SLOTS],
            tables: FxHashMap::default(),
        }
    }
}

impl PermCache {
    #[inline(always)]
    fn get(&mut self, seed: u32) -> &[u8; 512] {
        if let Some(index) = self.inline_seeds[..self.inline_len].iter().position(|&s| s == seed) {
            return &self.inline_perms[index];
        }
        if self.inline_len < INLINE_SLOTS {
            let index = self.inline_len;
            self.inline_seeds[index] = seed;
            self.inline_perms[index] = build_perm(seed);
            self.inline_len += 1;
            return &self.inline_perms[index];
        }
        self.tables.entry(seed).or_insert_with(|| Box::new(build_perm(seed)))
    }
}

#[inline(always)]
fn with_perm<R>(seed: u32, f: impl FnOnce(&[u8; 512]) -> R) -> R {
    thread_local! {
        static CACHE: RefCell<PermCache> = RefCell::default();
    }
    CACHE.with_borrow_mut(|cache| f(cache.get(seed)))
}

#[inline(always)]
fn lattice(cell: f64) -> usize {
    if cell.abs() < EXACT_INT_LIMIT {
        ((cell as i64) & 255) as usize
    } else {
        cell.rem_euclid(256.0) as usize
    }
}

#[inline(always)]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline(always)]
fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[inline(always)]
pub(crate) fn noise2d_perm(perm: &[u8; 512], x: f64, y: f64) -> f64 {
    let (xi, yi) = (x.floor(), y.floor());
    let (xf, yf) = (x - xi, y - yi);
    let (cx, cy) = (lattice(xi), lattice(yi));
    let gradient = |hash: u8, dx: f64, dy: f64| {
        let [gx, gy] = GRADIENTS_2D[(hash & 7) as usize];
        gx * dx + gy * dy
    };
    let p0 = usize::from(perm[cx]) + cy;
    let p1 = usize::from(perm[cx + 1]) + cy;
    let n00 = gradient(perm[p0], xf, yf);
    let n10 = gradient(perm[p1], xf - 1.0, yf);
    let n01 = gradient(perm[p0 + 1], xf, yf - 1.0);
    let n11 = gradient(perm[p1 + 1], xf - 1.0, yf - 1.0);
    let u = fade(xf);
    lerp(fade(yf), lerp(u, n00, n10), lerp(u, n01, n11))
}

#[inline(always)]
pub(crate) fn noise3d_perm(perm: &[u8; 512], x: f64, y: f64, z: f64) -> f64 {
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (cx, cy, cz) = (lattice(xi), lattice(yi), lattice(zi));
    let gradient = |hash: u8, dx: f64, dy: f64, dz: f64| {
        let [gx, gy, gz] = GRADIENTS_3D[(hash & 15) as usize];
        gx * dx + gy * dy + gz * dz
    };
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let a = usize::from(perm[cx]) + cy;
    let b = usize::from(perm[cx + 1]) + cy;
    let aa = usize::from(perm[a]) + cz;
    let ab = usize::from(perm[a + 1]) + cz;
    let ba = usize::from(perm[b]) + cz;
    let bb = usize::from(perm[b + 1]) + cz;
    let plane0 = lerp(
        v,
        lerp(u, gradient(perm[aa], xf, yf, zf), gradient(perm[ba], xf - 1.0, yf, zf)),
        lerp(u, gradient(perm[ab], xf, yf - 1.0, zf), gradient(perm[bb], xf - 1.0, yf - 1.0, zf)),
    );
    let plane1 = lerp(
        v,
        lerp(u, gradient(perm[aa + 1], xf, yf, zf - 1.0), gradient(perm[ba + 1], xf - 1.0, yf, zf - 1.0)),
        lerp(u, gradient(perm[ab + 1], xf, yf - 1.0, zf - 1.0), gradient(perm[bb + 1], xf - 1.0, yf - 1.0, zf - 1.0)),
    );
    lerp(w, plane0, plane1)
}

pub fn noise2d(x: f64, y: f64, seed: u32) -> f64 {
    with_perm(seed, |perm| noise2d_perm(perm, x, y))
}

pub fn noise3d(x: f64, y: f64, z: f64, seed: u32) -> f64 {
    with_perm(seed, |perm| noise3d_perm(perm, x, y, z))
}

pub fn fbm(x: f64, y: f64, options: &FbmOptions) -> f64 {
    let (mut sum, mut amplitude, mut frequency, mut total) = (0.0, 1.0, 1.0, 0.0);
    for octave in 0..options.octaves {
        let seed = if octave == 0 { options.seed } else { hash_u32_colon_u32(options.seed, octave) };
        sum += amplitude * noise2d(x * frequency, y * frequency, seed);
        total += amplitude;
        amplitude *= options.gain;
        frequency *= options.lacunarity;
    }
    sum / total
}

pub(crate) const TABLE_SIDE: usize = 64;
pub(crate) const TABLE_PERIOD: f64 = 8.0;

pub(crate) fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let perm = build_perm(0);
        let step = TABLE_PERIOD / TABLE_SIDE as f64;
        (0..TABLE_SIDE.pow(3))
            .map(|index| {
                let at = [index % TABLE_SIDE, index / TABLE_SIDE % TABLE_SIDE, index / (TABLE_SIDE * TABLE_SIDE)]
                    .map(|texel| texel as f64 * step);
                let (mut sum, mut squares) = (0.0, 0.0);
                for corner in 0..8 {
                    let mut weight = 1.0;
                    let [x, y, z] = std::array::from_fn(|axis| {
                        let back = corner >> axis & 1 == 1;
                        let part = at[axis] / TABLE_PERIOD;
                        weight *= if back { part } else { 1.0 - part };
                        at[axis] - if back { TABLE_PERIOD } else { 0.0 }
                    });
                    sum += weight * noise3d_perm(&perm, x, y, z);
                    squares += weight * weight;
                }
                (sum / squares.sqrt()) as f32
            })
            .collect()
    })
}

fn seed_of(seed: &Seed) -> u32 {
    match seed {
        Seed::Number(number) => *number,
        Seed::Text(text) => hash_text(text),
    }
}

pub(crate) fn curl2d_u32(x: f64, y: f64, z: f64, seed: u32) -> [f64; 2] {
    let h = CURL_STEP;
    with_perm(seed, |perm| {
        [
            (noise3d_perm(perm, x, y + h, z) - noise3d_perm(perm, x, y - h, z)) / (2.0 * h),
            -(noise3d_perm(perm, x + h, y, z) - noise3d_perm(perm, x - h, y, z)) / (2.0 * h),
        ]
    })
}

pub fn curl2d(x: f64, y: f64, z: f64, seed: &Seed) -> [f64; 2] {
    curl2d_u32(x, y, z, seed_of(seed))
}

pub(crate) fn curl_seeds(seed: &Seed) -> [u32; 3] {
    let (a, b, c) = curl3d_seeds(seed);
    [a, b, c]
}

pub fn curl3d(x: f64, y: f64, z: f64, seed: &Seed) -> [f64; 3] {
    seeded_curl3d(x, y, z, curl_seeds(seed))
}

pub(crate) fn seeded_curl3d(x: f64, y: f64, z: f64, [a, b, c]: [u32; 3]) -> [f64; 3] {
    let h = CURL_STEP;
    let two_h = 2.0 * h;
    let (dz_a, dy_a) = with_perm(a, |perm| {
        (
            (noise3d_perm(perm, x, y, z + h) - noise3d_perm(perm, x, y, z - h)) / two_h,
            (noise3d_perm(perm, x, y + h, z) - noise3d_perm(perm, x, y - h, z)) / two_h,
        )
    });
    let (dz_b, dx_b) = with_perm(b, |perm| {
        (
            (noise3d_perm(perm, x, y, z + h) - noise3d_perm(perm, x, y, z - h)) / two_h,
            (noise3d_perm(perm, x + h, y, z) - noise3d_perm(perm, x - h, y, z)) / two_h,
        )
    });
    let (dy_c, dx_c) = with_perm(c, |perm| {
        (
            (noise3d_perm(perm, x, y + h, z) - noise3d_perm(perm, x, y - h, z)) / two_h,
            (noise3d_perm(perm, x + h, y, z) - noise3d_perm(perm, x - h, y, z)) / two_h,
        )
    });
    [dy_c - dz_b, dz_a - dx_c, dx_b - dy_a]
}

fn field_part(spec: &FieldSpec, x: f64, y: f64, z: f64, time: f64) -> [f64; 3] {
    match *spec {
        FieldSpec::Wind { x, y, z } => [x, y, z],
        FieldSpec::Noise { scale, strength, speed, ref seed } => {
            let [cx, cy] = curl2d(x * scale, y * scale, time * speed, seed);
            [cx * strength, cy * strength, 0.0]
        }
        FieldSpec::Vortex { x: cx, y: cy, strength, radius } => {
            let (dx, dy) = (x - cx, y - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d == 0.0 || d >= radius {
                return [0.0; 3];
            }
            let pull = (strength * (1.0 - d / radius)) / d;
            [-dy * pull, dx * pull, 0.0]
        }
        FieldSpec::Point { x: cx, y: cy, z: cz, strength, radius } => {
            let (dx, dy, dz) = (x - cx, y - cy, z - cz);
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            if d == 0.0 || d >= radius {
                return [0.0; 3];
            }
            let pull = (strength * (1.0 - d / radius)) / d;
            [-dx * pull, -dy * pull, -dz * pull]
        }
    }
}

pub fn field(specs: &[FieldSpec], x: f64, y: f64, z: f64, time: f64) -> [f64; 3] {
    specs.iter().fold([0.0; 3], |sum, spec| {
        let at = field_part(spec, x, y, z, time);
        [sum[0] + at[0], sum[1] + at[1], sum[2] + at[2]]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_seed_hashing_matches_formatted_utf16_hash_bit_for_bit() {
        for base in [0u32, 1, 7, 10, 99, 123_456, 999_999_999, u32::MAX] {
            for octave in [0u32, 1, 2, 9, 10, 100, u32::MAX] {
                assert_eq!(
                    hash_u32_colon_u32(base, octave),
                    hash_text(&format!("{base}:{octave}")),
                    "base={base} octave={octave}"
                );
            }
        }
        for seed in [Seed::Number(0), Seed::Number(7), Seed::Number(u32::MAX), Seed::from("a"), Seed::from("s\u{1f30a}e")] {
            let (a, b, c) = curl3d_seeds(&seed);
            assert_eq!(a, seed_of(&seed));
            assert_eq!(b, hash_text(&format!("{seed}:1")));
            assert_eq!(c, hash_text(&format!("{seed}:2")));
        }
    }

    #[test]
    fn fast_lattice_matches_rem_euclid_across_edge_values() {
        let edges = [
            0.0,
            -0.0,
            -1.0,
            1.0,
            255.0,
            256.0,
            -256.0,
            -257.0,
            512.0,
            1e9,
            -1e12,
            4_294_967_301.0,
            -4_294_967_301.0,
            1e16,
            -1e16,
        ];
        for v in edges {
            assert_eq!(lattice(v), v.rem_euclid(256.0) as usize, "value={v}");
        }
    }
}
