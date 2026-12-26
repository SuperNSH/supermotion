use std::{collections::VecDeque, f64::consts::PI};

use crate::{
    MediaError,
    biquad::{Coefficients, StereoBiquad},
    master::MASTER_RATE,
};

pub(crate) const LOUDNESS_TRUE_PEAK_DBTP: f64 = -1.5;
const LOUDNESS_TOLERANCE_LU: f64 = 0.1;

const HOP_FRAMES: usize = MASTER_RATE as usize / 10;
const HOPS_PER_BLOCK: usize = 4;
const ABSOLUTE_GATE_LUFS: f64 = -70.0;
const RELATIVE_GATE_LU: f64 = -10.0;

const OVERSAMPLING: usize = 4;
const PEAK_HALF_WIDTH: usize = 16;
const PEAK_TAPS: usize = 2 * PEAK_HALF_WIDTH;

// why: ITU-R BS.1770 tabulates its K-weighting filters at 48 kHz, the rate the mixer runs at.
const K_SHELF: Coefficients = Coefficients {
    b: [1.53512485958697, -2.69169618940638, 1.19839281085285],
    a: [-1.69065929318241, 0.73248077421585],
};
const K_HIGHPASS: Coefficients = Coefficients { b: [1.0, -2.0, 1.0], a: [-1.99004745483398, 0.99007225036621] };

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LoudnessMeasure {
    pub(crate) integrated_lufs: f64,
    pub(crate) true_peak_dbtp: f64,
}

impl LoudnessMeasure {
    pub(crate) fn gain_db(self, target: f64) -> f64 {
        (target - self.integrated_lufs).min(LOUDNESS_TRUE_PEAK_DBTP - self.true_peak_dbtp)
    }

    pub(crate) fn shortfall(self, target: f64) -> Option<String> {
        let achieved = self.integrated_lufs + self.gain_db(target);
        (target - achieved > LOUDNESS_TOLERANCE_LU).then(|| {
            format!(
                "the mix reaches {achieved:.1} LUFS, not the {target:.1} LUFS of audio.loudness: more gain would lift its peaks above {LOUDNESS_TRUE_PEAK_DBTP} dBTP. Turn its loudest peaks down or lower the target"
            )
        })
    }
}

pub(crate) fn silent_mix() -> MediaError {
    MediaError::invalid_config(
        "the mix is silent, so its loudness cannot be normalized; remove the loudness target or add sound",
    )
}

pub(crate) struct Meter {
    shelf: StereoBiquad,
    highpass: StereoBiquad,
    hop_energy: f64,
    hop_frames: usize,
    hops: VecDeque<f64>,
    blocks: Vec<f64>,
    peak: TruePeak,
}

impl Meter {
    pub(crate) fn new() -> Self {
        Self {
            shelf: StereoBiquad::new(K_SHELF),
            highpass: StereoBiquad::new(K_HIGHPASS),
            hop_energy: 0.0,
            hop_frames: 0,
            hops: VecDeque::with_capacity(HOPS_PER_BLOCK),
            blocks: Vec::new(),
            peak: TruePeak::new(),
        }
    }

    pub(crate) fn push(&mut self, frame: [f32; 2]) {
        self.peak.push(frame);
        let [left, right] = self.highpass.process(self.shelf.process(frame.map(f64::from)));
        self.hop_energy += left * left + right * right;
        self.hop_frames += 1;
        if self.hop_frames < HOP_FRAMES {
            return;
        }
        if self.hops.len() == HOPS_PER_BLOCK {
            self.hops.pop_front();
        }
        self.hops.push_back(self.hop_energy);
        (self.hop_energy, self.hop_frames) = (0.0, 0);
        if self.hops.len() == HOPS_PER_BLOCK {
            self.blocks.push(self.hops.iter().sum::<f64>() / (HOPS_PER_BLOCK * HOP_FRAMES) as f64);
        }
    }

    pub(crate) fn finish(mut self) -> Option<LoudnessMeasure> {
        let integrated_lufs = match integrated(&self.blocks) {
            Some(loudness) => loudness,
            None => {
                for _ in 0..HOPS_PER_BLOCK * HOP_FRAMES {
                    self.push([0.0; 2]);
                }
                integrated(&self.blocks)?
            }
        };
        Some(LoudnessMeasure { integrated_lufs, true_peak_dbtp: 20.0 * self.peak.finish().log10() })
    }
}

fn lufs(energy: f64) -> f64 {
    -0.691 + 10.0 * energy.log10()
}

fn integrated(blocks: &[f64]) -> Option<f64> {
    let mean_above = |gate: f64| {
        let (sum, count) = blocks
            .iter()
            .filter(|energy| lufs(**energy) > gate)
            .fold((0.0, 0usize), |(sum, count), energy| (sum + energy, count + 1));
        (count > 0).then_some(sum / count as f64)
    };
    let ungated = lufs(mean_above(ABSOLUTE_GATE_LUFS)?);
    mean_above(ABSOLUTE_GATE_LUFS.max(ungated + RELATIVE_GATE_LU)).map(lufs)
}

struct TruePeak {
    phases: Vec<[f32; PEAK_TAPS]>,
    l1_bounds: [f32; OVERSAMPLING],
    history: Vec<[f32; 2]>,
    peak: f32,
}

impl TruePeak {
    fn new() -> Self {
        let phases: Vec<[f32; PEAK_TAPS]> = (0..OVERSAMPLING)
            .map(|phase| {
                let offset = phase as f64 / OVERSAMPLING as f64;
                let mut taps: [f64; PEAK_TAPS] = std::array::from_fn(|tap| {
                    let distance = tap as f64 - (PEAK_HALF_WIDTH as f64 - 1.0) - offset;
                    let window = 0.5 + 0.5 * (PI * distance / PEAK_HALF_WIDTH as f64).cos();
                    let sinc = if distance == 0.0 { 1.0 } else { (PI * distance).sin() / (PI * distance) };
                    sinc * window
                });
                let sum: f64 = taps.iter().sum();
                taps.iter_mut().for_each(|tap| *tap /= sum);
                taps.map(|tap| tap as f32)
            })
            .collect();
        // why: f32 rounding in the 32-tap dot product can exceed the exact sum by up to 32*u (~1.9e-6).
        let l1_bounds = std::array::from_fn(|phase| {
            let sum: f64 = phases[phase].iter().map(|tap| f64::from(tap.abs())).sum();
            (sum * (1.0 + 1e-5)) as f32
        });
        Self { phases, l1_bounds, history: vec![[0.0; 2]; PEAK_TAPS - 1], peak: 0.0 }
    }

    fn push(&mut self, frame: [f32; 2]) {
        self.history.push(frame);
        if self.history.len() == PEAK_TAPS + HOP_FRAMES {
            self.measure();
        }
    }

    fn measure(&mut self) {
        let max_bound = self.l1_bounds.iter().copied().fold(0.0f32, f32::max);
        let mut window_max = 0.0f32;
        let mut window_max_valid = false;
        let mut leaving = 0.0f32;
        for window in self.history.windows(PEAK_TAPS) {
            if !window_max_valid || (leaving == window_max && window_max > 0.0) {
                window_max = window.iter().fold(0.0f32, |acc, frame| acc.max(frame[0].abs()).max(frame[1].abs()));
                window_max_valid = true;
            } else {
                let entering = window[PEAK_TAPS - 1];
                window_max = window_max.max(entering[0].abs()).max(entering[1].abs());
            }
            leaving = window[0][0].abs().max(window[0][1].abs());
            if window_max * max_bound <= self.peak {
                continue;
            }
            for (taps, &bound) in self.phases.iter().zip(&self.l1_bounds) {
                if window_max * bound <= self.peak {
                    continue;
                }
                let (mut left, mut right) = (0.0f32, 0.0f32);
                for (tap, frame) in taps.iter().zip(window) {
                    left += tap * frame[0];
                    right += tap * frame[1];
                }
                self.peak = self.peak.max(left.abs()).max(right.abs());
            }
        }
        let kept = self.history.len() - (PEAK_TAPS - 1);
        self.history.drain(..kept);
    }

    fn finish(mut self) -> f64 {
        self.history.resize(self.history.len() + PEAK_TAPS, [0.0; 2]);
        self.measure();
        f64::from(self.peak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frequency: f64, amplitude: f64, phase: f64, seconds: f64) -> impl Iterator<Item = [f32; 2]> {
        (0..(seconds * 48_000.0) as usize).map(move |index| {
            let value = amplitude * (2.0 * PI * frequency * index as f64 / 48_000.0 + phase).sin();
            [value as f32; 2]
        })
    }

    fn measure(frames: impl Iterator<Item = [f32; 2]>) -> Option<LoudnessMeasure> {
        let mut meter = Meter::new();
        frames.for_each(|frame| meter.push(frame));
        meter.finish()
    }

    #[test]
    fn a_stereo_tone_at_minus_23_dbfs_reads_minus_23_lufs_as_ebu_tech_3341_asks() {
        let amplitude = 10f64.powf(-23.0 / 20.0);
        let measured = measure(sine(1_000.0, amplitude, 0.0, 20.0)).unwrap();
        assert!((measured.integrated_lufs + 23.0).abs() < 0.1, "{measured:?}");
    }

    #[test]
    fn quiet_passages_are_gated_out_of_the_integrated_loudness() {
        let level = |db: f64| 10f64.powf(db / 20.0);
        let frames = sine(1_000.0, level(-36.0), 0.0, 10.0).chain(sine(1_000.0, level(-23.0), 0.0, 60.0)).chain(sine(
            1_000.0,
            level(-36.0),
            0.0,
            10.0,
        ));
        let measured = measure(frames).unwrap();
        assert!((measured.integrated_lufs + 23.0).abs() < 0.1, "{measured:?}");
    }

    #[test]
    fn a_peak_between_samples_is_seen() {
        let measured = measure(sine(12_000.0, 0.5, PI / 4.0, 1.0)).unwrap();
        assert!((measured.true_peak_dbtp + 6.02).abs() < 0.2, "{measured:?}, where every sample is 3 dB lower");
    }

    #[test]
    fn a_sound_shorter_than_one_gating_block_is_measured_and_silence_is_not() {
        let measured = measure(sine(1_000.0, 0.5, 0.0, 0.2)).unwrap();
        assert!(measured.integrated_lufs.is_finite());
        assert_eq!(measure(std::iter::repeat_n([0.0; 2], 96_000)), None);
        assert_eq!(measure(std::iter::empty()), None);
    }

    fn unpruned_true_peak(frames: &[[f32; 2]]) -> f64 {
        let mut tracker = TruePeak::new();
        tracker.history.extend_from_slice(frames);
        tracker.history.resize(tracker.history.len() + PEAK_TAPS, [0.0; 2]);
        let mut peak = 0.0f32;
        for window in tracker.history.windows(PEAK_TAPS) {
            for taps in &tracker.phases {
                let (mut left, mut right) = (0.0f32, 0.0f32);
                for (tap, frame) in taps.iter().zip(window) {
                    left += tap * frame[0];
                    right += tap * frame[1];
                }
                peak = peak.max(left.abs()).max(right.abs());
            }
        }
        f64::from(peak)
    }

    #[test]
    fn pruned_true_peak_is_bit_identical_to_unpruned() {
        let silence = vec![[0.0f32; 2]; HOP_FRAMES * 2 + 13];
        let mut impulse = vec![[0.0f32; 2]; HOP_FRAMES * 2 + 17];
        impulse[10] = [0.25, -0.25];
        impulse[HOP_FRAMES + 5] = [-1.0, 0.99];
        impulse[HOP_FRAMES * 2] = [0.5, 0.5];
        let sine_wave: Vec<[f32; 2]> = sine(12_000.0, 0.5, PI / 4.0, 0.25).collect();
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mixed: Vec<[f32; 2]> = (0..HOP_FRAMES * 3 + 31)
            .map(|index| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let noise = ((seed >> 40) as f32 / (1u32 << 24) as f32) * 2.0 - 1.0;
                let env = match index / (HOP_FRAMES / 2) {
                    0 => 0.0,
                    1 => 0.05,
                    2 => 0.85,
                    3 => 0.15,
                    _ => 0.6,
                };
                let tone = (2.0 * PI * 997.0 * index as f64 / 48_000.0).sin() as f32;
                [env * (0.7 * tone + 0.3 * noise), env * (-0.5 * tone + 0.5 * noise)]
            })
            .collect();
        for (name, frames) in [("silence", &silence), ("impulse", &impulse), ("sine", &sine_wave), ("mixed", &mixed)] {
            let mut tracker = TruePeak::new();
            for &frame in frames {
                tracker.push(frame);
            }
            let got = tracker.finish();
            let want = unpruned_true_peak(frames);
            assert_eq!(got.to_bits(), want.to_bits(), "{name}: got {got:?}, want {want:?}");
        }
    }
}
