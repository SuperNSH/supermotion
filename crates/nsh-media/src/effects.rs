use std::{f64::consts::TAU, path::Path};

use crate::{
    MediaError,
    biquad::{Coefficients, StereoBiquad},
    mix::{MIX_RATE, decode_whole},
    pcm::float_wav_header,
};

pub const EFFECTS_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EqKind {
    Bell,
    LowShelf,
    HighShelf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqBand {
    pub kind: EqKind,
    pub hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compress {
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reverb {
    pub room: f64,
    pub damp: f64,
    pub mix: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub eq: Vec<EqBand>,
    pub compress: Option<Compress>,
    pub reverb: Option<Reverb>,
}

impl Effects {
    pub fn apply(&self, frames: &mut Vec<[f64; 2]>, tail: bool) {
        for band in &self.eq {
            let mut filter = StereoBiquad::new(band.coefficients());
            frames.iter_mut().for_each(|frame| *frame = filter.process(*frame));
        }
        if let Some(compress) = self.compress {
            compress.apply(frames);
        }
        if let Some(reverb) = self.reverb {
            reverb.apply(frames, tail);
        }
    }
}

impl EqBand {
    fn coefficients(&self) -> Coefficients {
        let w0 = TAU * self.hz / f64::from(MIX_RATE);
        let (sin, cos) = (libm::sin(w0), libm::cos(w0));
        let alpha = sin / (2.0 * self.q);
        let a = libm::pow(10.0, self.gain_db / 40.0);
        let slope = 2.0 * a.sqrt() * alpha;
        let shelf = |side: f64| {
            let (more, less) = (a + 1.0, a - 1.0);
            Coefficients::normalised(
                [
                    a * (more - side * less * cos + slope),
                    side * 2.0 * a * (less - side * more * cos),
                    a * (more - side * less * cos - slope),
                ],
                [
                    more + side * less * cos + slope,
                    side * -2.0 * (less + side * more * cos),
                    more + side * less * cos - slope,
                ],
            )
        };
        match self.kind {
            EqKind::Bell => Coefficients::normalised(
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            ),
            EqKind::LowShelf => shelf(1.0),
            EqKind::HighShelf => shelf(-1.0),
        }
    }
}

impl Compress {
    fn apply(&self, frames: &mut [[f64; 2]]) {
        let follow = |ms: f64| if ms > 0.0 { libm::exp(-1000.0 / (ms * f64::from(MIX_RATE))) } else { 0.0 };
        let (attack, release) = (follow(self.attack_ms), follow(self.release_ms));
        let mut reduction = 0.0;
        for frame in frames {
            let level = frame[0].abs().max(frame[1].abs());
            let over = 20.0 * libm::log10(level.max(f64::MIN_POSITIVE)) - self.threshold_db;
            let target = over.max(0.0) * (1.0 - 1.0 / self.ratio);
            let keep = if target > reduction { attack } else { release };
            reduction = target + keep * (reduction - target);
            let gain = libm::pow(10.0, (self.makeup_db - reduction) / 20.0);
            *frame = frame.map(|sample| sample * gain);
        }
    }
}

// why: these are the tunings and scalings of Jezar's public-domain Freeverb, stated at 44.1 kHz.
const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASSES: [usize; 4] = [556, 441, 341, 225];
const SPREAD: usize = 23;
const INPUT_GAIN: f64 = 0.015;
const WET_GAIN: f64 = 3.0;

const TAIL_FRAMES: usize = 2 * MIX_RATE as usize;
const TAIL_FADE: usize = MIX_RATE as usize / 20;
const SILENT: f64 = 1e-4;

struct Delay {
    line: Vec<f64>,
    at: usize,
    low: f64,
}

impl Delay {
    fn new(tuning: usize) -> Self {
        let frames = (tuning * MIX_RATE as usize + 22_050) / 44_100;
        Self { line: vec![0.0; frames], at: 0, low: 0.0 }
    }

    fn step(&mut self, write: impl FnOnce(f64, &mut f64) -> f64) -> f64 {
        let out = self.line[self.at];
        self.line[self.at] = write(out, &mut self.low);
        self.at = (self.at + 1) % self.line.len();
        out
    }
}

impl Reverb {
    fn apply(&self, frames: &mut Vec<[f64; 2]>, tail: bool) {
        let dry_frames = frames.len();
        if tail {
            frames.resize(dry_frames + TAIL_FRAMES, [0.0; 2]);
        }
        let feedback = self.room * 0.28 + 0.7;
        let damp = self.damp * 0.4;
        let mut sides = [0, SPREAD].map(|spread| {
            (COMBS.map(|tuning| Delay::new(tuning + spread)), ALLPASSES.map(|tuning| Delay::new(tuning + spread)))
        });
        for frame in frames.iter_mut() {
            let input = (frame[0] + frame[1]) * INPUT_GAIN;
            for (sample, (combs, allpasses)) in frame.iter_mut().zip(&mut sides) {
                let mut wet = 0.0;
                for comb in combs {
                    wet += comb.step(|out, low| {
                        *low = out * (1.0 - damp) + *low * damp;
                        input + *low * feedback
                    });
                }
                for allpass in allpasses {
                    let delayed = allpass.step(|out, _| wet + out * 0.5);
                    wet = delayed - wet;
                }
                *sample = *sample * (1.0 - self.mix) + wet * WET_GAIN * self.mix;
            }
        }
        if !tail {
            return;
        }
        let heard = frames.iter().rposition(|frame| frame[0].abs().max(frame[1].abs()) > SILENT);
        let end = heard.map_or(0, |last| last + 1).max(dry_frames);
        if end == frames.len() {
            for (index, frame) in frames.iter_mut().rev().take(TAIL_FADE).enumerate() {
                *frame = frame.map(|sample| sample * index as f64 / TAIL_FADE as f64);
            }
        }
        frames.truncate(end);
    }
}

pub fn effected_wav(path: &Path, stream: usize, effects: &Effects, tail: bool) -> Result<Vec<u8>, MediaError> {
    let (mut frames, mono) = decode_whole(path, stream)?;
    effects.apply(&mut frames, tail);
    let channels: u16 = if mono { 1 } else { 2 };
    let mut bytes = float_wav_header(frames.len() as u64, channels)?.to_vec();
    bytes.extend(
        frames
            .iter()
            .flat_map(|frame| frame.iter().take(usize::from(channels)))
            .flat_map(|&sample| (sample as f32).to_le_bytes()),
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::mix::tests::{sine_wav, write_wav};

    fn sine(hz: f64, amplitude: f64, frames: usize) -> Vec<[f64; 2]> {
        (0..frames).map(|n| [amplitude * (2.0 * PI * hz * n as f64 / 48_000.0).sin(); 2]).collect()
    }

    fn level_db(frames: &[[f64; 2]]) -> f64 {
        10.0 * (frames.iter().map(|frame| frame[0] * frame[0]).sum::<f64>() / frames.len() as f64).log10()
    }

    fn change_db(effects: &Effects, hz: f64, amplitude: f64) -> f64 {
        let dry = sine(hz, amplitude, 48_000);
        let mut wet = dry.clone();
        effects.apply(&mut wet, false);
        level_db(&wet[24_000..]) - level_db(&dry[24_000..])
    }

    fn band(kind: EqKind, hz: f64, gain_db: f64) -> Effects {
        Effects { eq: vec![EqBand { kind, hz, gain_db, q: 0.707 }], ..Effects::default() }
    }

    fn compressor() -> Effects {
        let compress = Compress { threshold_db: -18.0, ratio: 4.0, attack_ms: 5.0, release_ms: 120.0, makeup_db: 0.0 };
        Effects { compress: Some(compress), ..Effects::default() }
    }

    fn room() -> Effects {
        Effects { reverb: Some(Reverb { room: 0.5, damp: 0.5, mix: 0.3 }), ..Effects::default() }
    }

    #[test]
    fn a_bell_band_changes_a_sine_by_its_gain() {
        for gain in [6.0, -9.0] {
            let changed = change_db(&band(EqKind::Bell, 1_000.0, gain), 1_000.0, 0.1);
            assert!((changed - gain).abs() < 0.1, "asked {gain} dB, got {changed} dB");
        }
        assert!(change_db(&band(EqKind::Bell, 1_000.0, 12.0), 60.0, 0.1).abs() < 0.2);
    }

    #[test]
    fn a_shelf_changes_its_side_only() {
        assert!((change_db(&band(EqKind::LowShelf, 500.0, 6.0), 40.0, 0.1) - 6.0).abs() < 0.2);
        assert!(change_db(&band(EqKind::LowShelf, 500.0, 6.0), 8_000.0, 0.1).abs() < 0.2);
        assert!((change_db(&band(EqKind::HighShelf, 2_000.0, -6.0), 16_000.0, 0.1) + 6.0).abs() < 0.2);
        assert!(change_db(&band(EqKind::HighShelf, 2_000.0, -6.0), 100.0, 0.1).abs() < 0.2);
    }

    #[test]
    fn a_compressor_narrows_a_loud_and_quiet_pair() {
        let loud = change_db(&compressor(), 440.0, 0.8);
        let quiet = change_db(&compressor(), 440.0, 0.05);
        assert!(quiet.abs() < 0.01, "quiet moved {quiet} dB");
        assert!(loud < -8.0, "loud moved {loud} dB");
    }

    #[test]
    fn a_reverb_rings_on_for_at_most_two_seconds_unless_the_length_is_fixed() {
        let burst = sine(440.0, 0.5, 4_800);
        let mut ringing = burst.clone();
        room().apply(&mut ringing, true);
        assert!(ringing.len() > 24_000 && ringing.len() <= 4_800 + 96_000, "{} frames", ringing.len());
        assert!(level_db(&ringing[4_800..9_600]) > -40.0);
        let mut fixed = burst.clone();
        room().apply(&mut fixed, false);
        assert_eq!(fixed.len(), 4_800);
        assert_ne!(fixed, burst);
    }

    #[test]
    fn the_same_file_gives_the_same_bytes_and_keeps_its_channel_count() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mono = dir.path().join("mono.wav");
        sine_wav(&mono, 48_000, 440.0, 0.5, 0.25);
        let stereo = dir.path().join("stereo.wav");
        write_wav(&stereo, 48_000, 2, &[8_000; 4_800]);
        let effects = Effects { eq: band(EqKind::Bell, 440.0, 3.0).eq, ..room() };
        for (path, channels) in [(mono, 1), (stereo, 2)] {
            let first = effected_wav(&path, 0, &effects, true).expect("processed");
            assert_eq!(first, effected_wav(&path, 0, &effects, true).expect("processed again"));
            assert_eq!(u16::from_le_bytes([first[22], first[23]]), channels);
        }
    }

    #[test]
    fn a_format_the_mixer_cannot_read_is_decoded_by_ffmpeg() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let wav = dir.path().join("tone.wav");
        sine_wav(&wav, 48_000, 440.0, 0.5, 0.5);
        let opus = dir.path().join("tone.webm");
        let made = std::process::Command::new(crate::ffmpeg_binary())
            .args(["-v", "error", "-i"])
            .arg(&wav)
            .args(["-c:a", "libopus"])
            .arg(&opus)
            .status()
            .is_ok_and(|status| status.success());
        if !made {
            return;
        }
        let bytes = effected_wav(&opus, 0, &band(EqKind::Bell, 440.0, 3.0), false).expect("processed");
        assert!(bytes.len() > 44 + 80_000, "{} bytes", bytes.len());
    }

    #[test]
    fn a_refused_source_is_reported_with_its_own_name() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("long.wav");
        sine_wav(&path, 48_000, 440.0, 0.5, 0.5);
        let long = crate::mix::decode_capped(&path, 0, 4_800).expect_err("too long").to_string();
        assert!(long.contains("long.wav: is longer than") && !long.contains("decoded.wav"), "{long}");
        let stream = effected_wav(&path, 3, &room(), true).expect_err("no such stream").to_string();
        assert!(stream.ends_with("long.wav: the file has no audio stream 3"), "{stream}");
    }

    #[test]
    fn a_boost_past_full_scale_is_kept_for_the_volume_to_bring_down() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("loud.wav");
        sine_wav(&path, 48_000, 1_000.0, 0.9, 0.25);
        let bytes = effected_wav(&path, 0, &band(EqKind::Bell, 1_000.0, 12.0), false).expect("processed");
        let peak = bytes[44..].as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b).abs()).fold(0.0, f32::max);
        assert!(peak > 2.0, "peak {peak}");
    }
}
