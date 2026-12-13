//! Causal note classifier. These constants and the feature layout must match
//! tools/train.py. Analysis and the entire neural net use preallocated storage.
use realfft::{num_complex::Complex32, RealFftPlanner, RealToComplex};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

pub const LOW: u8 = 36;
pub const KEYS: usize = 53;
pub const FS: usize = 12_000;
pub const WINDOW: usize = 816;
const FFT: usize = 2048;
const BINS: usize = FFT / 2 + 1;
const FEATURES: usize = 112;
const MODEL: &[u8; 4 * (112 * 64 + 64 * 32 + 32 + 32 * 2 + 2)] =
    include_bytes!("../model/intent.bin");
const SIDE: [f32; 15] = [
    0.25,
    1. / 3.,
    0.5,
    2. / 3.,
    0.75,
    4. / 3.,
    1.5,
    5. / 3.,
    2.5,
    3.5,
    4.5,
    5.5,
    6.5,
    7.5,
    8.5,
];

pub fn hz(key: f32) -> f32 {
    440. * ((key - 69.) / 12.).exp2()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Estimate {
    /// Support for physical vibration, then for a deliberately played voice.
    pub present: f32,
    pub played: f32,
    pub level: f32,
    pub partials: [f32; 6],
}

#[derive(Clone, Copy, Default)]
struct Bin {
    i: usize,
    fraction: f32,
}

struct Bank {
    coeff: Vec<f32>,
    bins: Vec<[Bin; 55]>,
}

impl Bank {
    fn new(len: usize, edge: usize) -> Self {
        let coeff = (0..len)
            .map(|t| {
                let phase =
                    ((t + 1) as f32 / edge as f32).min((len - t) as f32 / (len - edge) as f32);
                (phase * FRAC_PI_2).sin().powi(2)
            })
            .collect();
        let bins = (0..KEYS)
            .map(|k| {
                let f = hz(LOW as f32 + k as f32);
                std::array::from_fn(|j| {
                    let q = if j < 40 {
                        let h = f * (j / 5 + 1) as f32;
                        h + (j as f32 % 5. - 2.) * (0.047 * h).max(0.6 * FS as f32 / len as f32)
                    } else {
                        f * SIDE[j - 40]
                    };
                    if !(40.0..5200.).contains(&q) {
                        return Bin::default();
                    }
                    let x = q * (FFT as f32 / FS as f32);
                    Bin {
                        i: x as usize,
                        fraction: x.fract(),
                    }
                })
            })
            .collect();
        Self { coeff, bins }
    }
}

pub struct Spectrum {
    banks: [Bank; 2],
    fft: Arc<dyn RealToComplex<f32>>,
    time: Vec<f32>,
    bins: Vec<Complex32>,
    scratch: Vec<Complex32>,
    mag: Vec<f32>,
    input: Vec<[f32; FEATURES]>,
    weights: Vec<f32>,
}

// Input-major matrix: contiguous output lanes vectorize even with baseline SSE2.
#[inline]
pub(crate) fn dense<const N: usize>(x: &[f32], matrix: &[f32], mut y: [f32; N]) -> [f32; N] {
    for (&v, w) in x.iter().zip(matrix.as_chunks::<N>().0.iter()) {
        for j in 0..N {
            y[j] += v * w[j];
        }
    }
    y
}
pub(crate) fn sigmoid(v: f32) -> f32 {
    1. / (1. + (-v).exp())
}

impl Default for Spectrum {
    fn default() -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        Self {
            banks: [Bank::new(324, 48), Bank::new(WINDOW, 96)],
            time: fft.make_input_vec(),
            bins: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            mag: vec![0.; BINS],
            input: vec![[0.; FEATURES]; KEYS],
            weights: MODEL
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect(),
        }
    }
}
impl Spectrum {
    /// `samples[0]` is now. The two windows end at the same sample.
    pub fn analyse(&mut self, samples: &[f32; WINDOW]) -> [Estimate; KEYS] {
        let mut levels = [0.; KEYS];
        let mut partials = [[0.; 6]; KEYS];
        for (id, bank) in self.banks.iter().enumerate() {
            self.time.fill(0.);
            for ((y, &c), &x) in self.time.iter_mut().zip(&bank.coeff).zip(samples) {
                *y = x * c;
            }
            if self
                .fft
                .process_with_scratch(&mut self.time, &mut self.bins, &mut self.scratch)
                .is_err()
            {
                return [Estimate::default(); KEYS];
            }
            let mut peak = 1e-6f32;
            for (m, b) in self.mag.iter_mut().zip(&self.bins) {
                *m = b.norm();
                peak = peak.max(*m);
            }
            self.mag[0] = 0.;
            let scale = peak.recip();
            for (k, row) in bank.bins.iter().enumerate() {
                let x = &mut self.input[k];
                for (j, b) in row.iter().enumerate() {
                    let lo = self.mag[b.i];
                    let a = lo + (self.mag[b.i + 1] - lo) * b.fraction;
                    x[id * 55 + j] = (a * scale).sqrt();
                }
                if id == 0 {
                    let mut power = 0.;
                    for j in [2, 7, 12, 17, 22, 27] {
                        power += x[j].powi(4);
                    }
                    levels[k] = power.sqrt() * peak * (2.828427 / 324.);
                    partials[k] =
                        std::array::from_fn(|h| x[h * 5 + 2].powi(2) * peak * (2.828427 / 324.));
                }
            }
        }
        let w = &self.weights;
        std::array::from_fn(|k| {
            let x = &mut self.input[k];
            x[110] = (k as f32 + LOW as f32 - 60.) / 26.;
            x[111] = 1.;
            let h1 = dense(x, &w[..7168], [0.; 64]).map(|v| v.max(0.));
            let h2 = dense(
                &h1,
                &w[7168..9216],
                std::array::from_fn::<_, 32, _>(|i| w[9216 + i]),
            )
            .map(|v| v.max(0.));
            let [a, b] = dense(&h2, &w[9248..9312], [w[9312], w[9313]]);
            Estimate {
                present: sigmoid(a),
                played: sigmoid(b),
                level: levels[k],
                partials: partials[k],
            }
        })
    }

    /// Interpolate the strongest partials of a *single* sustained note for
    /// vibrato. Weight upper harmonics for resolution, reject unrelated peaks.
    pub fn bend(&self, key: usize) -> f32 {
        let f = hz((key + LOW as usize) as f32) * FFT as f32 / FS as f32;
        let mut detune = 0.;
        let mut weight = 0.;
        for h in 1..=6 {
            let center = f * h as f32;
            let b = center.round() as usize;
            if b < 3 || b + 3 >= BINS {
                break;
            }
            let mut i = b;
            for j in b - 2..=b + 2 {
                if self.mag[j] > self.mag[i] {
                    i = j;
                }
            }
            let (l, p, r) = (self.mag[i - 1], self.mag[i], self.mag[i + 1]);
            let shift = (0.5 * (r - l) / (2. * p - l - r).max(1e-8)).clamp(-0.5, 0.5);
            let d = 12. * ((i as f32 + shift) / center).log2();
            if d.abs() < 0.8 {
                let m = p * p * h as f32;
                weight += m;
                detune += m * d;
            }
        }
        detune / weight.max(1e-10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pitch_probe() {
        let mut a = Spectrum::default();
        for chord in [
            &[40][..],
            &[45],
            &[57],
            &[69],
            &[76],
            &[48, 52, 55],
            &[52, 55, 59, 64],
            &[40, 47, 52, 56, 59, 64],
        ] {
            for ms in [15, 25, 40, 80] {
                let x = std::array::from_fn(|i| {
                    let t = ms as f32 * 0.001 - i as f32 / 12000.;
                    if t < 0. {
                        return 0.;
                    }
                    chord
                        .iter()
                        .map(|&n| {
                            let p = std::f32::consts::TAU * hz(n as f32) * t;
                            (p.sin()
                                + 0.55 * (2. * p + 0.5).sin()
                                + 0.4 * (3. * p).sin()
                                + 0.21 * (4. * p + 1.).sin()
                                + 0.18 * (5. * p).sin())
                                * 0.12
                        })
                        .sum()
                });
                let s = a.analyse(&x);
                let mut keys: Vec<_> = (0..KEYS).filter(|&i| s[i].played > 0.12).collect();
                keys.sort_by(|&i, &j| s[j].played.total_cmp(&s[i].played));
                assert!(s
                    .iter()
                    .all(|v| v.played.is_finite() && v.level.is_finite()));
                if chord.len() == 3 && ms >= 40 {
                    // At 40 ms the longer window includes silence. Check the
                    // complete triad only after the 68 ms window has filled.
                    let count = chord
                        .iter()
                        .filter(|&&k| keys.contains(&(k - LOW as usize)))
                        .count();
                    assert!(count >= if ms < 68 { 2 } else { 3 });
                }
                if chord.len() == 1 && ms >= 40 {
                    assert_eq!(keys[0] + 36, chord[0]);
                }
            }
        }
    }
}
