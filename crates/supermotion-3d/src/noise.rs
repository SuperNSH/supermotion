use std::{cell::RefCell, fmt, rc::Rc, sync::OnceLock};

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

fn hash_text(text: &str) -> u32 {
    text.encode_utf16().fold(0x811c_9dc5, |h, unit| (h ^ u32::from(unit)).wrapping_mul(0x0100_0193))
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

fn permutation_of(seed: u32) -> Rc<[usize; 512]> {
    thread_local! {
        static TABLES: RefCell<FxHashMap<u32, Rc<[usize; 512]>>> = RefCell::default();
    }
    TABLES.with_borrow_mut(|tables| {
        Rc::clone(tables.entry(seed).or_insert_with(|| {
            let mut next = mulberry32(hash_number(seed));
            let mut base: [usize; 256] = std::array::from_fn(|index| index);
            for i in (1..256).rev() {
                base.swap(i, (next() * (i + 1) as f64).floor() as usize);
            }
            Rc::new(std::array::from_fn(|index| base[index & 255]))
        }))
    })
}

fn lattice(cell: f64) -> usize {
    cell.rem_euclid(256.0) as usize
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

pub fn noise2d(x: f64, y: f64, seed: u32) -> f64 {
    let perm = permutation_of(seed);
    let (xi, yi) = (x.floor(), y.floor());
    let (xf, yf) = (x - xi, y - yi);
    let (cx, cy) = (lattice(xi), lattice(yi));
    let gradient = |hash: usize, dx: f64, dy: f64| {
        let [gx, gy] = GRADIENTS_2D[hash & 7];
        gx * dx + gy * dy
    };
    let n00 = gradient(perm[perm[cx] + cy], xf, yf);
    let n10 = gradient(perm[perm[cx + 1] + cy], xf - 1.0, yf);
    let n01 = gradient(perm[perm[cx] + cy + 1], xf, yf - 1.0);
    let n11 = gradient(perm[perm[cx + 1] + cy + 1], xf - 1.0, yf - 1.0);
    lerp(fade(yf), lerp(fade(xf), n00, n10), lerp(fade(xf), n01, n11))
}

pub fn noise3d(x: f64, y: f64, z: f64, seed: u32) -> f64 {
    let perm = permutation_of(seed);
    let (xi, yi, zi) = (x.floor(), y.floor(), z.floor());
    let (xf, yf, zf) = (x - xi, y - yi, z - zi);
    let (cx, cy, cz) = (lattice(xi), lattice(yi), lattice(zi));
    let gradient = |hash: usize, dx: f64, dy: f64, dz: f64| {
        let [gx, gy, gz] = GRADIENTS_3D[hash & 15];
        gx * dx + gy * dy + gz * dz
    };
    let (u, v, w) = (fade(xf), fade(yf), fade(zf));
    let a = perm[cx] + cy;
    let b = perm[cx + 1] + cy;
    let aa = perm[a] + cz;
    let ab = perm[a + 1] + cz;
    let ba = perm[b] + cz;
    let bb = perm[b + 1] + cz;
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

pub fn fbm(x: f64, y: f64, options: &FbmOptions) -> f64 {
    let (mut sum, mut amplitude, mut frequency, mut total) = (0.0, 1.0, 1.0, 0.0);
    for octave in 0..options.octaves {
        let seed = if octave == 0 { options.seed } else { hash_text(&format!("{}:{octave}", options.seed)) };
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
                    sum += weight * noise3d(x, y, z, 0);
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

pub fn curl2d(x: f64, y: f64, z: f64, seed: &Seed) -> [f64; 2] {
    let seed = seed_of(seed);
    let h = CURL_STEP;
    [
        (noise3d(x, y + h, z, seed) - noise3d(x, y - h, z, seed)) / (2.0 * h),
        -(noise3d(x + h, y, z, seed) - noise3d(x - h, y, z, seed)) / (2.0 * h),
    ]
}

pub(crate) fn curl_seeds(seed: &Seed) -> [u32; 3] {
    [seed_of(seed), hash_text(&format!("{seed}:1")), hash_text(&format!("{seed}:2"))]
}

pub fn curl3d(x: f64, y: f64, z: f64, seed: &Seed) -> [f64; 3] {
    seeded_curl3d(x, y, z, curl_seeds(seed))
}

pub(crate) fn seeded_curl3d(x: f64, y: f64, z: f64, [a, b, c]: [u32; 3]) -> [f64; 3] {
    let h = CURL_STEP;
    let dx = |s| (noise3d(x + h, y, z, s) - noise3d(x - h, y, z, s)) / (2.0 * h);
    let dy = |s| (noise3d(x, y + h, z, s) - noise3d(x, y - h, z, s)) / (2.0 * h);
    let dz = |s| (noise3d(x, y, z + h, s) - noise3d(x, y, z - h, s)) / (2.0 * h);
    [dy(c) - dz(b), dz(a) - dx(c), dx(b) - dy(a)]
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
