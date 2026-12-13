//! Two labelled periods: touch/release noise, then normal playing. Store just
//! the gate, velocity reference and a mask of ringing open strings in one word.
//! No audio is kept.
use crate::spectrum::{Estimate, KEYS, LOW};
pub const OPEN: [u8; 6] = [40, 45, 50, 55, 59, 64];
pub const HOPS: usize = 6000;
const NOISE: usize = 1000;
#[derive(Default)]
pub struct Learner {
    pub count: usize,
    noise: [u16; 24],
    playing: [u16; 24],
    ringing: [u16; 6],
}
pub fn db(v: f32) -> f32 {
    20. * v.max(1e-6).log10()
}
pub fn gain(v: f32) -> f32 {
    10f32.powf(v / 20.)
}
fn percentile(h: &[u16; 24], p: f32) -> f32 {
    let n = (h.iter().sum::<u16>() as f32 * p) as u16;
    let mut sum = 0;
    for (i, v) in h.iter().enumerate() {
        sum += v;
        if sum > n {
            return (i as f32 * 4.) - 94.;
        }
    }
    -2.
}
impl Learner {
    pub fn observe(&mut self, est: &[Estimate; KEYS]) {
        if self.count <= NOISE {
            for (j, key) in OPEN.iter().enumerate() {
                let e = est[(key - LOW) as usize];
                if e.present > 0.56 && e.level > 0.0005 {
                    self.ringing[j] += 1;
                }
            }
        }
    }
    pub fn feed(&mut self, rms: f32) -> Option<u32> {
        let level = db(rms);
        let bin = ((level + 96.) * 0.25) as usize;
        if self.count < NOISE {
            self.noise[bin.min(23)] += 1;
        } else if level > -66. {
            self.playing[bin.min(23)] += 1;
        }
        self.count += 1;
        if self.count != HOPS {
            return None;
        }
        if self.playing.iter().sum::<u16>() < 120 {
            return Some(0);
        }
        let loud = percentile(&self.playing, 0.92);
        let quiet = percentile(&self.playing, 0.3);
        let floor = percentile(&self.noise, 0.96);
        if loud < floor + 6. {
            return Some(0);
        }
        let gate = (floor + 5.)
            .max(loud - 38.)
            .min(quiet - 5.)
            .clamp(-72., -26.);
        let mut word = (-gate as u32) | ((-loud as u32) << 8);
        for (j, n) in self.ringing.iter().enumerate() {
            if *n >= 10 {
                word |= 1 << (16 + j);
            }
        }
        Some(word)
    }
}
pub fn profile(word: u32) -> (f32, f32) {
    if word == 0 {
        return (-54., -15.);
    }
    (-((word & 255) as f32), -(((word >> 8) & 255) as f32))
}
