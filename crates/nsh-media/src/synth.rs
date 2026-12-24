use std::f64::consts::{FRAC_PI_2, TAU};

use crate::{error::MediaError, pcm::wav_header};

const RATE: u32 = 48_000;
const HEAD_FADE: usize = 24;
const TAIL_FADE: usize = 480;

pub struct Sfx {
    pub name: &'static str,
    pub seconds: f64,
    pub hit: f64,
    peak_dbfs: f64,
    make: fn(usize, &mut Noise) -> Vec<f64>,
}

pub const SFX: [Sfx; 8] = [
    Sfx { name: "whoosh", seconds: 0.5, hit: WHOOSH_PEAK, peak_dbfs: -6.0, make: whoosh },
    Sfx { name: "impact", seconds: 1.0, hit: 0.0, peak_dbfs: -2.0, make: impact },
    Sfx { name: "tick", seconds: 0.05, hit: 0.0, peak_dbfs: -9.0, make: tick },
    Sfx { name: "click", seconds: 0.03, hit: 0.0, peak_dbfs: -8.0, make: click },
    Sfx { name: "pop", seconds: 0.12, hit: 0.0, peak_dbfs: -6.0, make: pop },
    Sfx { name: "ding", seconds: 1.2, hit: 0.0, peak_dbfs: -8.0, make: ding },
    Sfx { name: "riser", seconds: 2.0, hit: 1.0, peak_dbfs: -6.0, make: riser },
    Sfx { name: "braam", seconds: 2.0, hit: BRAAM_PEAK, peak_dbfs: -3.0, make: braam },
];

const WHOOSH_PEAK: f64 = 0.6;
const BRAAM_PEAK: f64 = 0.05;

impl Sfx {
    pub fn samples(&self, seed: u32, seconds: f64) -> Vec<i16> {
        let n = (seconds * f64::from(RATE)).round() as usize;
        let mut raw = (self.make)(n, &mut Noise(u64::from(seed)));
        let head = HEAD_FADE.min(n / 10).max(1);
        let tail = TAIL_FADE.min(n / 10).max(1);
        for (i, sample) in raw.iter_mut().enumerate() {
            *sample *= (i as f64 / head as f64).min(1.0) * ((n - 1 - i) as f64 / tail as f64).min(1.0);
        }
        let loudest = raw.iter().fold(f64::MIN_POSITIVE, |loudest, sample| loudest.max(sample.abs()));
        let gain = libm::pow(10.0, self.peak_dbfs / 20.0) * f64::from(i16::MAX) / loudest;
        raw.iter().map(|sample| libm::round(sample * gain) as i16).collect()
    }

    pub fn wav(&self, seed: u32, seconds: f64) -> Result<Vec<u8>, MediaError> {
        let samples = self.samples(seed, seconds);
        let mut bytes = wav_header(samples.len() as u64, 1)?.to_vec();
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        Ok(bytes)
    }
}

struct Noise(u64);

impl Noise {
    // why: SplitMix64, so that neighbouring seeds give unrelated streams.
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }

    fn around(&mut self, value: f64, spread: f64) -> f64 {
        value * (1.0 + spread * self.next())
    }
}

#[derive(Default)]
struct Filter {
    first: f64,
    second: f64,
}

struct Bands {
    low: f64,
    band: f64,
    high: f64,
}

impl Filter {
    // why: the trapezoidal state-variable filter stays stable while its cutoff moves.
    fn run(&mut self, input: f64, hz: f64, q: f64) -> Bands {
        let g = libm::tan(FRAC_PI_2 * 2.0 * hz.min(20_000.0) / f64::from(RATE));
        let k = 1.0 / q;
        let a = 1.0 / (1.0 + g * (g + k));
        let v3 = input - self.second;
        let band = a * self.first + g * a * v3;
        let low = self.second + g * band;
        self.first = 2.0 * band - self.first;
        self.second = 2.0 * low - self.second;
        Bands { low, band, high: input - k * band - low }
    }
}

fn each(n: usize, mut sample: impl FnMut(f64, f64) -> f64) -> Vec<f64> {
    (0..n).map(|i| sample(i as f64 / f64::from(RATE), i as f64 / n as f64)).collect()
}

fn sine(phase: f64) -> f64 {
    libm::sin(TAU * phase)
}

fn decay(x: f64, rate: f64) -> f64 {
    libm::exp(-x * rate)
}

fn whoosh(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(170.0, 0.15);
    let mut air = Filter::default();
    let mut body = Filter::default();
    each(n, |_, x| {
        let rising = if x < WHOOSH_PEAK {
            libm::sin(FRAC_PI_2 * x / WHOOSH_PEAK)
        } else {
            libm::cos(FRAC_PI_2 * (x - WHOOSH_PEAK) / (1.0 - WHOOSH_PEAK))
        };
        let hz = base * libm::pow(9.0, rising);
        let white = noise.next();
        rising * rising * (air.run(white, hz, 1.4).band + 0.6 * body.run(white, hz * 0.5, 0.8).low)
    })
}

fn impact(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(52.0, 0.08);
    let mut rumble = Filter::default();
    let mut phase = 0.0;
    each(n, |t, x| {
        phase += (base + 3.0 * base * decay(t, 30.0)) / f64::from(RATE);
        let thud = rumble.run(noise.next(), 1500.0, 0.7).low;
        libm::tanh(2.2 * sine(phase)) * decay(x, 5.0) + 1.4 * thud * decay(t, 35.0) * decay(x, 5.0)
    })
}

fn tick(n: usize, noise: &mut Noise) -> Vec<f64> {
    let hz = noise.around(3800.0, 0.06);
    let mut snap = Filter::default();
    each(n, |t, x| {
        let white = noise.next();
        sine(hz * t + 0.25) * decay(x, 9.0) + 0.7 * snap.run(white, 5000.0, 0.7).high * decay(x, 18.0)
    })
}

fn click(n: usize, noise: &mut Noise) -> Vec<f64> {
    let hz = noise.around(2200.0, 0.1);
    let mut body = Filter::default();
    each(n, |t, x| body.run(noise.next(), hz, 1.2).band * decay(x, 14.0) + 0.6 * sine(0.55 * hz * t) * decay(x, 9.0))
}

fn pop(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(230.0, 0.1);
    let mut phase = 0.0;
    each(n, |t, x| {
        phase += base * libm::pow(3.5, (x * 3.0).min(1.0)) / f64::from(RATE);
        sine(phase) * (t / 0.002).min(1.0) * decay(x, 7.0)
    })
}

fn ding(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(1318.5, 0.006);
    let partials = [(1.0, 1.0, 4.0), (2.76, 0.45, 7.0), (5.4, 0.2, 11.0)]
        .map(|(ratio, level, rate)| (base * ratio, noise.around(level, 0.15), rate));
    each(n, |t, x| partials.iter().map(|&(hz, level, rate)| level * sine(hz * t) * decay(x, rate)).sum())
}

fn riser(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(110.0, 0.05);
    let mut air = Filter::default();
    let mut phase = 0.0;
    each(n, |_, x| {
        phase += base * libm::pow(8.0, x) / f64::from(RATE);
        let wind = air.run(noise.next(), 200.0 * libm::pow(30.0, x), 1.5).band;
        x * x * (wind + 0.35 * sine(phase) + 0.15 * sine(2.01 * phase))
    })
}

fn braam(n: usize, noise: &mut Noise) -> Vec<f64> {
    let base = noise.around(55.0, 0.03);
    let voices = [1.0, noise.around(1.007, 0.002), noise.around(0.993, 0.002), 2.0, noise.around(2.011, 0.002)];
    let mut brass = Filter::default();
    each(n, |t, x| {
        let swell = (x / BRAAM_PEAK).min(1.0);
        let release = if x < 0.6 { 1.0 } else { libm::cos(FRAC_PI_2 * (x - 0.6) / 0.4) };
        let level = swell * decay((x - BRAAM_PEAK).max(0.0), 1.5) * release * release;
        let saws: f64 = voices
            .iter()
            .map(|ratio| {
                let turns = base * ratio * t;
                2.0 * (turns - libm::floor(turns)) - 1.0
            })
            .sum();
        level * libm::tanh(0.7 * brass.run(saws, 250.0 + 2800.0 * level, 1.3).low)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudest_at(samples: &[i16], window: usize) -> f64 {
        let window = window.clamp(1, samples.len());
        let power = |at: usize| samples[at..at + window].iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
        let best = (0..=samples.len() - window)
            .step_by((window / 8).max(1))
            .max_by(|&a, &b| power(a).total_cmp(&power(b)))
            .unwrap();
        (best + window / 2) as f64 / samples.len() as f64
    }

    fn sound(name: &str) -> &'static Sfx {
        SFX.iter().find(|sound| sound.name == name).unwrap()
    }

    #[test]
    fn whoosh_seed_0_has_the_same_samples_on_every_machine() {
        let bytes: Vec<u8> = sound("whoosh").samples(0, 0.5).iter().flat_map(|s| s.to_le_bytes()).collect();
        assert_eq!(
            blake3::hash(&bytes).to_hex().as_str(),
            "45eeccca30e1b88ad6b0e9a9bfce7350a4c79e72733ab226b2040db6f8e6aefb"
        );
    }

    #[test]
    fn every_sound_is_audible_below_full_scale_and_ends_quietly() {
        for sound in &SFX {
            for seconds in [0.02, sound.seconds, 10.0] {
                let samples = sound.samples(3, seconds);
                let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
                let name = sound.name;
                assert_eq!(samples.len(), (seconds * 48_000.0).round() as usize, "{name}");
                assert!((8_000..32_767).contains(&peak), "{name} {seconds}: peak {peak}");
                assert!(samples.last().unwrap().unsigned_abs() < 200, "{name} {seconds}: ends on a step");
            }
        }
    }

    #[test]
    fn each_sound_is_loudest_where_its_hit_is_documented() {
        for (name, window_ms, from, to) in [
            ("whoosh", 40, 0.52, 0.68),
            ("impact", 20, 0.0, 0.04),
            ("tick", 5, 0.0, 0.15),
            ("click", 4, 0.0, 0.2),
            ("pop", 10, 0.0, 0.2),
            ("ding", 20, 0.0, 0.05),
            ("riser", 100, 0.9, 1.0),
            ("braam", 100, 0.0, 0.15),
        ] {
            for seed in [0, 1, 2, 99] {
                let sound = sound(name);
                let at = loudest_at(&sound.samples(seed, sound.seconds), window_ms * 48);
                assert!((from..=to).contains(&at), "{name} seed {seed}: loudest at {at}");
                assert!((from - 0.08..=to).contains(&sound.hit), "{name}: documented hit {}", sound.hit);
            }
        }
    }

    #[test]
    fn a_seed_always_gives_the_same_sound_and_another_seed_another() {
        for sound in &SFX {
            let first = sound.samples(7, sound.seconds);
            assert!(first == sound.samples(7, sound.seconds), "{}", sound.name);
            assert!(first != sound.samples(8, sound.seconds), "{}", sound.name);
        }
    }

    #[test]
    fn a_wav_file_holds_the_samples_after_a_mono_header() {
        let sound = sound("tick");
        let wav = sound.wav(0, sound.seconds).unwrap();
        assert_eq!(wav.len(), 44 + 2 * 2400);
        assert_eq!((&wav[..4], &wav[22..24], &wav[24..28]), (&b"RIFF"[..], &[1, 0][..], &48_000u32.to_le_bytes()[..]));
    }
}
