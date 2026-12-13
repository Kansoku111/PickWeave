//! Small built-in audition voices. MIDI output is independent of the monitor.
use crate::{engine::Midi, spectrum::hz};
use std::f32::consts::TAU;
#[derive(Default, Clone, Copy)]
struct Voice {
    key: u8,
    mode: usize,
    phase: f32,
    step: f32,
    detune: f32,
    amp: f32,
    env: f32,
    held: bool,
}
pub struct Preview {
    voices: [Voice; 16],
    rate: f32,
    attack: [f32; 3],
    release: [f32; 3],
    decay: f32,
    bend: f32,
    breath: f32,
    level: f32,
    filter: f32,
    vib: f32,
}
impl Preview {
    pub fn new(rate: f32) -> Self {
        let pole = |s: f32| (-1. / (s * rate)).exp();
        Self {
            voices: [Voice::default(); 16],
            rate,
            attack: [0.002, 0.01, 0.052].map(|s| 1. - pole(s)),
            release: [0.038, 0.021, 0.092].map(pole),
            decay: pole(0.65),
            bend: 1.,
            breath: 1.,
            level: 1.,
            filter: 1. - pole(0.025),
            vib: 0.,
        }
    }
    pub fn event(&mut self, m: Midi, mode: usize) {
        match m {
            Midi::Off(k) => {
                for v in &mut self.voices {
                    if v.key == k {
                        v.held = false;
                    }
                }
            }
            Midi::On(k, vel) => {
                let mut slot = 0;
                for (i, v) in self.voices.iter().enumerate() {
                    if !v.held && (self.voices[slot].held || v.env < self.voices[slot].env) {
                        slot = i;
                    }
                }
                self.voices[slot] = Voice {
                    key: k,
                    mode,
                    step: TAU * hz(k as f32) / self.rate,
                    amp: vel,
                    held: true,
                    ..Voice::default()
                };
            }
            Midi::Bend(raw) => self.bend = ((raw as f32 - 8192.) / (4096. * 12.)).exp2(),
            Midi::Breath(v) => self.breath = if v == 0 { 1. } else { 0.22 + v as f32 / 162. },
        }
    }
    pub fn next_sample(&mut self) -> f32 {
        self.level += self.filter * (self.breath - self.level);
        self.vib += TAU * 4.7 / self.rate;
        if self.vib >= TAU {
            self.vib -= TAU;
        }
        let mut out = 0.;
        for v in &mut self.voices {
            if v.held {
                v.env += (v.amp - v.env) * self.attack[v.mode];
            } else {
                v.env *= self.release[v.mode];
                if v.env < 1e-5 {
                    v.env = 0.;
                    continue;
                }
            }
            let p = v.phase;
            let wave = match v.mode {
                0 => {
                    v.amp *= self.decay;
                    if v.amp < 1e-8 {
                        v.amp = 0.;
                        v.env = 0.;
                    }
                    p.sin()
                        + v.amp
                            * (0.53 * (p * 2. + v.detune).sin()
                                + 0.26 * (p * 3. + 3. * v.detune).sin()
                                + 0.14 * (p * 5. + 9. * v.detune).sin())
                }
                1 => {
                    (p.sin()
                        + 0.65 * (p * 2.).sin()
                        + 0.34 * (p * 3.).sin()
                        + 0.12 * (p * 4.).sin())
                        * 1.32
                        * self.level
                }
                _ => {
                    0.6 * p.sin()
                        + 0.48 * (p + 3. * v.detune + 0.16 * self.vib.sin()).sin()
                        + 0.32 * (p * 2.).sin()
                        + 0.21 * (p * 3.).sin()
                        + 0.1 * (p * 4.).sin()
                }
            };
            v.phase += v.step * if v.mode == 1 { self.bend } else { 1. };
            if v.phase >= TAU {
                v.phase -= TAU;
            }
            v.detune += v.step * 0.0013;
            if v.detune >= TAU {
                v.detune -= TAU;
            }
            out += wave * v.env;
        }
        (out * 0.14).clamp(-0.94, 0.94)
    }
}
