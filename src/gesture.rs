//! Excitation detector, separate from the spectral pitch model. All history is
//! in the past. A predicted pick is evidence, not permission to emit a note.
use crate::spectrum::{dense, hz, sigmoid, FS, KEYS, LOW, WINDOW};

const WEIGHTS: &[u8; 4305 * 4] = include_bytes!("../model/gesture.bin");
// log2(1e-5 + rms/peak of a zero hop), as in tools/gestures.py.
const EMPTY: [f32; 8] = [
    -16.47214, -16.60964, -16.47214, -16.60964, -16.47214, -16.60964, -16.47214, -16.60964,
];

pub struct Gesture {
    w: Vec<f32>,
    history: [[f32; 8]; 9],
    scores: [f32; 6],
    periods: [f32; KEYS],
}

impl Gesture {
    pub fn new() -> Self {
        Self {
            w: WEIGHTS
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| f32::from_le_bytes(*v))
                .collect(),
            history: [EMPTY; 9],
            scores: [0.; 6],
            periods: std::array::from_fn(|k| FS as f32 / hz((k as u8 + LOW) as f32)),
        }
    }
    pub fn reset(&mut self) {
        self.history.fill(EMPTY);
        self.scores.fill(0.);
    }
    pub fn analyse(&mut self, x: &[f32; WINDOW]) -> f32 {
        // The waveform is newest-first. Each backward difference is
        // aligned to the same sample, including across hop boundaries.
        let mut sum = [0f32; 4];
        let mut peaks = [0f32; 4];
        for i in 0..60 {
            let a = x[i] - x[i + 1];
            let b = x[i + 1] - x[i + 2];
            let d = x[i + 2] - x[i + 3];
            for (j, v) in [x[i], a, a - b, a - b - b + d].into_iter().enumerate() {
                sum[j] += v * v;
                peaks[j] = peaks[j].max(v.abs());
            }
        }
        self.history.copy_within(1.., 0);
        self.history[8] = std::array::from_fn(|i| {
            let v = if i % 2 == 0 {
                (sum[i / 2] / 60. + 1e-12).sqrt()
            } else {
                peaks[i / 2]
            };
            (1e-5 + v).log2()
        });
        let reference = self.history.iter().map(|f| f[0]).fold(-20., f32::max);
        let f: [f32; 72] =
            std::array::from_fn(|i| (self.history[i / 8][i % 8] - reference) * 0.125);
        let w = &self.w;
        let h = dense(
            &f,
            &w[..3456],
            std::array::from_fn::<_, 48, _>(|i| w[3456 + i]),
        )
        .map(|x| x.max(0.));
        let h = dense(
            &h,
            &w[3504..4272],
            std::array::from_fn::<_, 16, _>(|i| w[4272 + i]),
        )
        .map(|x| x.max(0.));
        let p = sigmoid(dense(&h, &w[4288..4304], [w[4304]])[0]);
        self.scores.copy_within(1.., 0);
        self.scores[5] = p;
        self.scores.iter().copied().fold(0., f32::max)
    }

    /// Match a short loss and recovery of periodic motion. A new stroke
    /// need not be louder than the old one. Only meaningful for a solo note.
    pub fn cycle_break(&self, x: &[f32; WINDOW], k: usize) -> bool {
        let pitch = self.periods[k];
        // Use more than one cycle for high pitches. Limit latency on low ones.
        let lag = pitch * (58. / pitch).round().max(1.);
        let period = lag as usize;
        let alpha = lag.fract();
        let mismatch = |offset: usize| {
            let mut delta = 0.;
            let mut total = 0.;
            for i in offset..offset + 60 {
                let y = x[i + period] + alpha * (x[i + period + 1] - x[i + period]);
                delta += (x[i] - y).powi(2);
                total += x[i] * x[i] + y * y;
            }
            delta / (total + 1e-9)
        };
        let len = 60 + period;
        mismatch(0) < 0.033
            && mismatch(len * 2) < 0.033
            && (mismatch(len) > 0.19 || mismatch(60) > 0.19)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_training_features_and_exported_weights() {
        // Reference: gestures.features on 3 samples of silence + 9 hops,
        // followed by PyTorch inference. Compare before temporal pooling.
        let mut detector = Gesture::new();
        for (strength, reference) in [(0., 0.50921935), (0.05, 0.8785246)] {
            detector.reset();
            let mut window = [0.; WINDOW];
            for hop in 0..9 {
                window.copy_within(..WINDOW - 60, 60);
                for (j, sample) in window[..60].iter_mut().rev().enumerate() {
                    let i = 3 + 60 * hop + j;
                    *sample = if i < 356 {
                        ((i % 41) as f32 - 20.) / 256.
                    } else {
                        ((i % 60) as f32 - 30.) / 2048.
                    };
                    if (356..375).contains(&i) {
                        *sample += ((i * 23 % 13) as f32 - 6.) * strength;
                    }
                }
                detector.analyse(&window);
            }
            assert!(
                (detector.scores[5] - reference).abs() < 0.0001,
                "{:?}",
                detector.scores
            );
        }
    }
}
