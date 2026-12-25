use std::f64::consts::PI;

// why: ffmpeg's lowpass and highpass default to this Q, so both mixers give the same curve.
const FFMPEG_Q: f64 = 0.707;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Coefficients {
    pub(crate) b: [f64; 3],
    pub(crate) a: [f64; 2],
}

impl Coefficients {
    pub(crate) fn lowpass(cutoff_hz: f64, rate: f64) -> Self {
        let (cos, alpha) = angle(cutoff_hz, rate);
        Self::normalised([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub(crate) fn highpass(cutoff_hz: f64, rate: f64) -> Self {
        let (cos, alpha) = angle(cutoff_hz, rate);
        Self::normalised([(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
    }

    pub(crate) fn normalised(b: [f64; 3], a: [f64; 3]) -> Self {
        Self { b: b.map(|value| value / a[0]), a: [a[1] / a[0], a[2] / a[0]] }
    }
}

fn angle(cutoff_hz: f64, rate: f64) -> (f64, f64) {
    let w0 = 2.0 * PI * cutoff_hz / rate;
    (w0.cos(), w0.sin() / (2.0 * FFMPEG_Q))
}

#[derive(Clone, Debug)]
pub(crate) struct StereoBiquad {
    coefficients: Coefficients,
    state: [[f64; 2]; 2],
}

impl StereoBiquad {
    pub(crate) fn new(coefficients: Coefficients) -> Self {
        Self { coefficients, state: [[0.0; 2]; 2] }
    }

    pub(crate) fn process(&mut self, frame: [f64; 2]) -> [f64; 2] {
        let Coefficients { b, a } = self.coefficients;
        let mut out = [0.0; 2];
        for ((input, output), state) in frame.into_iter().zip(&mut out).zip(&mut self.state) {
            let value = b[0] * input + state[0];
            state[0] = b[1] * input - a[0] * value + state[1];
            state[1] = b[2] * input - a[1] * value;
            *output = value;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gain_db(coefficients: Coefficients, frequency: f64) -> f64 {
        let mut filter = StereoBiquad::new(coefficients);
        let (mut input, mut output) = (0.0, 0.0);
        for index in 0..48_000 {
            let sample = (2.0 * PI * frequency * f64::from(index) / 48_000.0).sin();
            let [left, right] = filter.process([sample, sample]);
            assert_eq!(left, right);
            if index >= 24_000 {
                input += sample * sample;
                output += left * left;
            }
        }
        10.0 * (output / input).log10()
    }

    #[test]
    fn a_lowpass_is_three_decibels_down_at_its_cutoff_and_falls_twelve_an_octave() {
        let filter = Coefficients::lowpass(1_000.0, 48_000.0);
        assert!(gain_db(filter, 100.0).abs() < 0.01);
        assert!((gain_db(filter, 1_000.0) + 3.01).abs() < 0.02);
        assert!((gain_db(filter, 8_000.0) - gain_db(filter, 4_000.0) + 12.9).abs() < 1.0);
    }

    #[test]
    fn a_highpass_mirrors_the_lowpass() {
        let filter = Coefficients::highpass(1_000.0, 48_000.0);
        assert!(gain_db(filter, 10_000.0).abs() < 0.01);
        assert!((gain_db(filter, 1_000.0) + 3.01).abs() < 0.02);
        assert!((gain_db(filter, 250.0) - gain_db(filter, 125.0) - 12.0).abs() < 0.3);
    }
}
