use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use supermotion_3d::{ToneMapping as Operator, map_tone};

pub(crate) const SDR_WHITE_NITS: f32 = 203.0;
pub(crate) const DEFAULT_PEAK_NITS: f32 = 1000.0;
const HLG_PEAK_NITS: f32 = 1000.0;
const HLG_GAMMA: f32 = 1.2;
const PQ_PEAK_NITS: f64 = 10_000.0;

pub(crate) const STEPS: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToneMapping {
    #[default]
    Auto,
    None,
    Aces,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Transfer {
    Sdr,
    Pq,
    Hlg,
}

#[derive(Clone, Debug)]
struct Table(Vec<f32>);

impl Table {
    fn new(of: impl Fn(f64) -> f64) -> Self {
        Self((0..=STEPS + 1).map(|step| of(step.min(STEPS) as f64 / STEPS as f64) as f32).collect())
    }

    #[inline(always)]
    fn at(&self, position: f32) -> f32 {
        let scaled = position.clamp(0.0, 1.0) * STEPS as f32;
        let index = scaled as usize;
        let (low, high) = (self.0[index], self.0[index + 1]);
        low + (high - low) * (scaled - index as f32)
    }
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
pub(crate) struct ToneTables<'a> {
    pub(crate) linear: &'a [f32],
    pub(crate) hlg_system_gain: Option<&'a [f32]>,
    pub(crate) peak: f32,
    pub(crate) has_operator: bool,
    pub(crate) gain: &'a [f32],
    pub(crate) encode: &'a [f32],
}

#[derive(Clone, Debug)]
pub(crate) struct ToneCurve(Arc<Curves>);

#[derive(Debug)]
struct Curves {
    linear: Table,
    hlg_system_gain: Option<Table>,
    peak: f32,
    operator: Option<Operator>,
    gain: Table,
    encode: Table,
}

const MAX_CACHED_CURVES: usize = 64;

impl ToneCurve {
    pub(crate) fn new(transfer: Transfer, peak_nits: f32, tone: ToneMapping) -> Self {
        type CurveKey = (Transfer, u32, ToneMapping);
        static CACHE: OnceLock<Mutex<HashMap<CurveKey, ToneCurve>>> = OnceLock::new();

        let peak_nits = match transfer {
            Transfer::Sdr => SDR_WHITE_NITS,
            Transfer::Pq => peak_nits.clamp(SDR_WHITE_NITS, PQ_PEAK_NITS as f32),
            Transfer::Hlg => HLG_PEAK_NITS,
        };
        let key = (transfer, peak_nits.to_bits(), tone);
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(cached) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
            return cached.clone();
        }
        let operator = match tone {
            ToneMapping::Aces => Some(Operator::Aces),
            ToneMapping::Neutral => Some(Operator::Neutral),
            ToneMapping::Auto | ToneMapping::None => None,
        };
        let white = f64::from(SDR_WHITE_NITS);
        let linear = match transfer {
            Transfer::Sdr => Table::new(srgb_to_linear),
            Transfer::Pq => Table::new(|code| pq_to_nits(code) / white),
            Transfer::Hlg => Table::new(hlg_to_scene),
        };
        let hlg_system_gain = (transfer == Transfer::Hlg).then(|| {
            Table::new(|root| (root * root).powf(f64::from(HLG_GAMMA) - 1.0) * f64::from(HLG_PEAK_NITS) / white)
        });
        let peak = f64::from(peak_nits);
        let gain = Table::new(|fourth_root| {
            let nits = (fourth_root.powi(4) * peak).max(1e-6);
            bt2390(nits, peak, white) / nits
        });
        let built = Self(Arc::new(Curves {
            linear,
            hlg_system_gain,
            peak: peak_nits / SDR_WHITE_NITS,
            operator,
            gain,
            encode: Table::new(|root| linear_to_srgb(root * root) * 255.0),
        }));
        let mut map = cache.lock().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= MAX_CACHED_CURVES {
            map.clear();
        }
        map.entry(key).or_insert_with(|| built.clone()).clone()
    }

    #[cfg(test)]
    pub(crate) fn shares_tables(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    #[inline(always)]
    pub(crate) fn tables(&self) -> ToneTables<'_> {
        let curves = &*self.0;
        ToneTables {
            linear: &curves.linear.0,
            hlg_system_gain: curves.hlg_system_gain.as_ref().map(|table| table.0.as_slice()),
            peak: curves.peak,
            has_operator: curves.operator.is_some(),
            gain: &curves.gain.0,
            encode: &curves.encode.0,
        }
    }

    #[inline(always)]
    pub(crate) fn map(&self, code: [f32; 3]) -> [f32; 3] {
        let curves = &*self.0;
        let mut light = code.map(|value| curves.linear.at(value));
        if let Some(system_gain) = &curves.hlg_system_gain {
            let scene = 0.2627 * light[0] + 0.678 * light[1] + 0.0593 * light[2];
            let gain = system_gain.at(scene.max(0.0).sqrt());
            light = light.map(|value| value * gain);
        }
        let light = into_gamut(bt2020_to_bt709(light));
        let encoded = |light: [f32; 3]| light.map(|value| curves.encode.at(value.max(0.0).sqrt()));
        if let Some(operator) = curves.operator {
            return encoded(map_tone(operator, light));
        }
        let brightest = light[0].max(light[1]).max(light[2]);
        let gain = if brightest >= curves.peak {
            1.0 / brightest
        } else {
            curves.gain.at((brightest / curves.peak).sqrt().sqrt())
        };
        encoded(light.map(|value| value * gain))
    }
}

#[inline(always)]
fn bt2020_to_bt709([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        1.660_491 * r - 0.587_641_1 * g - 0.072_849_9 * b,
        -0.124_550_5 * r + 1.132_899_9 * g - 0.008_349_4 * b,
        -0.018_150_8 * r - 0.100_578_9 * g + 1.118_729_7 * b,
    ]
}

#[inline(always)]
fn into_gamut(light: [f32; 3]) -> [f32; 3] {
    let lowest = light[0].min(light[1]).min(light[2]);
    if lowest >= 0.0 {
        return light;
    }
    let luminance = 0.2126 * light[0] + 0.7152 * light[1] + 0.0722 * light[2];
    if luminance <= 0.0 {
        return [0.0; 3];
    }
    let keep = luminance / (luminance - lowest);
    light.map(|value| luminance + (value - luminance) * keep)
}

const PQ_M1: f64 = 2610.0 / 16384.0;
const PQ_M2: f64 = 2523.0 / 4096.0 * 128.0;
const PQ_C1: f64 = 3424.0 / 4096.0;
const PQ_C2: f64 = 2413.0 / 4096.0 * 32.0;
const PQ_C3: f64 = 2392.0 / 4096.0 * 32.0;

fn pq_to_nits(code: f64) -> f64 {
    let power = code.max(0.0).powf(1.0 / PQ_M2);
    PQ_PEAK_NITS * ((power - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * power)).powf(1.0 / PQ_M1)
}

fn nits_to_pq(nits: f64) -> f64 {
    let power = (nits.max(0.0) / PQ_PEAK_NITS).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * power) / (1.0 + PQ_C3 * power)).powf(PQ_M2)
}

fn hlg_to_scene(code: f64) -> f64 {
    const A: f64 = 0.178_832_77;
    const B: f64 = 1.0 - 4.0 * A;
    let c = 0.5 - A * (4.0 * A).ln();
    if code <= 0.5 { code * code / 3.0 } else { (((code - c) / A).exp() + B) / 12.0 }
}

fn srgb_to_linear(code: f64) -> f64 {
    if code <= 0.040_45 { code / 12.92 } else { ((code + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(light: f64) -> f64 {
    if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
}

fn bt2390(nits: f64, source_peak: f64, target_peak: f64) -> f64 {
    if source_peak <= target_peak {
        return nits;
    }
    let source = nits_to_pq(source_peak);
    let target = nits_to_pq(target_peak) / source;
    let level = (nits_to_pq(nits) / source).min(1.0);
    let knee = 1.5 * target - 0.5;
    if level <= knee {
        return nits;
    }
    let t = (level - knee) / (1.0 - knee);
    let (t2, t3) = (t * t, t * t * t);
    let rolled =
        (2.0 * t3 - 3.0 * t2 + 1.0) * knee + (t3 - 2.0 * t2 + t) * (1.0 - knee) + (-2.0 * t3 + 3.0 * t2) * target;
    pq_to_nits(rolled * source)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pq_and_hlg_decode_their_reference_levels() {
        assert!((pq_to_nits(nits_to_pq(203.0)) - 203.0).abs() < 1e-6);
        assert!((nits_to_pq(100.0) - 0.508).abs() < 0.001, "BT.2100 puts 100 nits at 50.8 % PQ");
        assert!((nits_to_pq(1000.0) - 0.7518).abs() < 0.001);
        assert!((hlg_to_scene(0.5) - 1.0 / 12.0).abs() < 1e-9);
        assert!((hlg_to_scene(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_roll_off_keeps_shadows_and_lands_the_source_peak_on_white() {
        assert_eq!(bt2390(20.0, 1000.0, 203.0), 20.0, "below the knee nothing moves");
        assert!((bt2390(1000.0, 1000.0, 203.0) - 203.0).abs() < 1e-6);
        let mut before = 0.0;
        for nits in 1..=1000 {
            let mapped = bt2390(f64::from(nits), 1000.0, 203.0);
            assert!(mapped > before && mapped <= f64::from(nits) + 1e-9, "{nits} nits gives {mapped}");
            before = mapped;
        }
    }

    #[test]
    fn neutral_stays_neutral_and_the_peak_is_white() {
        for (transfer, white) in [(Transfer::Pq, nits_to_pq(1000.0) as f32), (Transfer::Hlg, 1.0)] {
            let curve = ToneCurve::new(transfer, 1000.0, ToneMapping::Auto);
            for value in curve.map([white; 3]) {
                assert!((value - 255.0).abs() < 0.5, "{transfer:?} peak is {value}");
            }
            assert_eq!(curve.map([0.0; 3]), [0.0; 3]);
            let [r, g, b] = curve.map([0.5; 3]);
            assert!((r - g).abs() < 0.05 && (g - b).abs() < 0.05, "{transfer:?}: {r} {g} {b}");
        }
    }

    #[test]
    fn hdr_reference_white_lands_near_the_same_level_from_pq_and_hlg() {
        let pq = ToneCurve::new(Transfer::Pq, 1000.0, ToneMapping::Auto).map([nits_to_pq(203.0) as f32; 3])[1];
        let hlg = ToneCurve::new(Transfer::Hlg, 1000.0, ToneMapping::Auto).map([0.75; 3])[1];
        assert!((pq - hlg).abs() < 1.5, "PQ {pq}, HLG {hlg}");
        assert!((205.0..245.0).contains(&pq), "reference white is {pq} of 255");
    }

    #[test]
    fn aces_and_neutral_put_reference_white_where_scene3d_puts_1() {
        for (tone, operator) in [(ToneMapping::Aces, Operator::Aces), (ToneMapping::Neutral, Operator::Neutral)] {
            let shown = ToneCurve::new(Transfer::Pq, 1000.0, tone).map([nits_to_pq(203.0) as f32; 3]);
            let want = map_tone(operator, [1.0; 3]).map(|light| (linear_to_srgb(f64::from(light)) * 255.0) as f32);
            assert!(shown.iter().zip(want).all(|(got, want)| (got - want).abs() < 0.5), "{tone:?}: {shown:?} {want:?}");
        }
    }

    #[test]
    fn a_saturated_bt2020_green_stays_green_inside_the_smaller_gamut() {
        let curve = ToneCurve::new(Transfer::Pq, 1000.0, ToneMapping::Auto);
        let [r, g, b] = curve.map([0.0, nits_to_pq(150.0) as f32, 0.0]);
        assert!(g > 150.0 && r < 60.0 && b < 0.7 * g, "{r} {g} {b}");
    }
}
