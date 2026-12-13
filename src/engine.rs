//! Sample-driven tracker. All timers use the 5 ms analysis clock, not DAW blocks.
use crate::{fretboard::Fretboard, gesture::Gesture, learn::*, params::*, spectrum::*};
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Midi {
    On(u8, f32),
    Off(u8),
    Bend(u16),
    Breath(u8),
}
#[derive(Clone, Copy, Default)]
struct Track {
    active: bool,
    consecutive: u16,
    missing: u16,
    age: u32,
    old: f32,
    slow: f32,
    fresh: u16,
    peak: f32,
    dip: u16,
    muted: bool,
    damped: bool,
    // Offset of the continuous pitch ridge relative to the note we emitted.
    drift: f32,
    // Smoothed per-partial magnitudes and hops since a joint rise.
    harmonics: [f32; 6],
    local: u16,
}
#[derive(Default)]
struct LowPass {
    a: f32,
    b: f32,
    c: f32,
    z1: f32,
    z2: f32,
}
impl LowPass {
    fn new(sr: f32, q: f32) -> Self {
        let k = (PI * (4650. / sr).min(0.43)).tan();
        let norm = (1. + k / q + k * k).recip();
        Self {
            a: k * k * norm,
            b: 2. * (k * k - 1.) * norm,
            c: (1. - k / q + k * k) * norm,
            ..Self::default()
        }
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.a * x + self.z1;
        self.z1 = 2. * self.a * x - self.b * y + self.z2;
        self.z2 = self.a * x - self.c * y;
        y
    }
}

#[derive(Clone, Copy)]
struct Config {
    mode: usize,
    guard: f32,
    gate: f32,
    release: u16,
    touch: f32,
    reference: f32,
    ringing: u32,
    bend: bool,
    breath: bool,
}
impl Config {
    fn new(v: &Values, learned: u32) -> Self {
        let (gate, reference) = profile(learned);
        Self {
            mode: v[MODE] as usize,
            guard: v[GUARD] * 0.01,
            gate: gain((v[GATE] + gate + 54.).clamp(-82., -15.)),
            release: (v[HOLD] / 5.).round() as u16,
            touch: v[TOUCH] * 0.01,
            reference: gain(reference),
            ringing: learned >> 16,
            bend: v[BEND] > 0.5,
            breath: v[BREATH] > 0.5,
        }
    }
}

pub struct Engine {
    spec: Spectrum,
    gesture: Gesture,
    frets: Fretboard,
    buf: [f32; WINDOW],
    tracks: [Track; KEYS],
    config: Config,
    lp: [LowPass; 2],
    dc: f32,
    dc_k: f32,
    prev: f32,
    phase: f64,
    step: f64,
    hop: usize,
    power: f32,
    prev_rms: f32,
    recent: f32,
    attack: u16,
    quiet: u16,
    bend: f32,
    last_bend: u16,
    last_cc: u8,
    cc_age: u16,
    pub level: f32,
    pub(crate) notes: u64,
    pub learn: Option<Learner>,
    pub learned: Option<u32>,
}
impl Engine {
    pub fn new(rate: f64) -> Self {
        let rate = if rate.is_finite() {
            rate.clamp(1000., 1_600_000.)
        } else {
            48000.
        };
        Self {
            spec: Spectrum::default(),
            gesture: Gesture::new(),
            frets: Fretboard::default(),
            buf: [0.; WINDOW],
            tracks: [Track::default(); KEYS],
            config: Config::new(&defaults(), 0),
            lp: [
                LowPass::new(rate as f32, 0.541196),
                LowPass::new(rate as f32, 1.306563),
            ],
            dc: 0.,
            dc_k: 1. - (-2. * PI * 33. / rate as f32).exp(),
            prev: 0.,
            phase: 0.,
            step: FS as f64 / rate,
            hop: 0,
            power: 0.,
            prev_rms: 0.,
            recent: 0.,
            attack: 255,
            quiet: 255,
            bend: 0.,
            last_bend: 8192,
            last_cc: 0,
            cc_age: 0,
            level: 0.,
            notes: 0,
            learn: None,
            learned: None,
        }
    }
    pub fn active_notes(&self) -> u64 {
        self.notes
    }
    pub fn configure(&mut self, v: &Values, profile: u32, emit: &mut impl FnMut(Midi)) {
        let new = Config::new(v, profile);
        if new.mode != self.config.mode {
            self.reset(emit);
        }
        if !new.bend && self.last_bend != 8192 {
            emit(Midi::Bend(8192));
            self.bend = 0.;
            self.last_bend = 8192;
        }
        if !new.breath && self.last_cc != 0 {
            emit(Midi::Breath(0));
            self.last_cc = 0;
        }
        self.config = new;
    }
    pub fn reset(&mut self, emit: &mut impl FnMut(Midi)) {
        for (i, t) in self.tracks.iter_mut().enumerate() {
            if t.active {
                emit(Midi::Off(LOW + i as u8))
            }
            *t = Track::default()
        }
        self.buf.fill(0.);
        self.gesture.reset();
        self.frets = Fretboard::default();
        self.power = 0.;
        self.notes = 0;
        self.recent = 0.;
        self.prev_rms = 0.;
        self.hop = 0;
        self.quiet = 255;
        self.attack = 255;
        for f in &mut self.lp {
            f.z1 = 0.;
            f.z2 = 0.;
        }
        self.dc = 0.;
        self.prev = 0.;
        self.phase = 0.;
        self.level = 0.;
        self.reset_expression(emit);
    }
    fn reset_expression(&mut self, emit: &mut impl FnMut(Midi)) {
        if self.last_bend != 8192 {
            emit(Midi::Bend(8192));
        }
        if self.last_cc != 0 {
            emit(Midi::Breath(0));
        }
        self.last_bend = 8192;
        self.bend = 0.;
        self.last_cc = 0;
        self.cc_age = 0;
    }
    #[inline]
    pub fn push(&mut self, x: f32, emit: &mut impl FnMut(Midi)) {
        let x = if x.is_finite() { x.clamp(-4., 4.) } else { 0. };
        self.dc += self.dc_k * (x - self.dc);
        let f = self.lp[0].run(x - self.dc);
        let y = self.lp[1].run(f);
        self.phase += self.step;
        while self.phase >= 1. - 1e-12 {
            self.phase -= 1.;
            let s = y + (self.prev - y) * (self.phase / self.step) as f32;
            // The first 60 slots are written backwards during a hop. Shift once per hop.
            self.buf[59 - self.hop] = s;
            self.power += s * s;
            self.hop += 1;
            if self.hop == 60 {
                self.hop = 0;
                let rms = (self.power / 60.).sqrt();
                self.power = 0.;
                self.frame(rms, emit);
                self.buf.copy_within(..WINDOW - 60, 60);
                if self.quiet > 30 && self.dc.abs() < 1e-18 {
                    self.dc = 0.;
                    for f in &mut self.lp {
                        if f.z1.abs() + f.z2.abs() < 1e-18 {
                            f.z1 = 0.;
                            f.z2 = 0.;
                        }
                    }
                }
            }
        }
        self.prev = y;
    }
    fn off(&mut self, k: usize, emit: &mut impl FnMut(Midi)) {
        self.tracks[k].active = false;
        self.tracks[k].consecutive = 0;
        self.notes &= !(1u64 << k);
        emit(Midi::Off(k as u8 + LOW));
    }
    fn on(&mut self, k: usize, level: f32, emit: &mut impl FnMut(Midi)) {
        let t = &mut self.tracks[k];
        t.active = true;
        t.age = 0;
        t.missing = 0;
        t.peak = level;
        t.dip = 0;
        t.damped = false;
        t.drift = 0.;
        self.notes |= 1u64 << k;
        let c = self.config;
        let v = (0.76 + (level / c.reference).max(0.001).log10() * 0.62 + 0.64 * (c.touch - 0.5))
            .clamp(0.08, 1.);
        emit(Midi::On(k as u8 + LOW, v));
    }
    fn frame(&mut self, rms: f32, emit: &mut impl FnMut(Midi)) {
        let c = self.config;
        self.level = rms.max(self.level * 0.95);
        if self.level < 1.0e-12_f32 {
            self.level = 0.;
        }
        if let Some(l) = self.learn.as_mut() {
            if let Some(word) = l.feed(rms) {
                self.learned = Some(word);
                self.learn = None;
            }
        }
        self.quiet = if rms < c.gate * 0.52 {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        self.attack = self.attack.saturating_add(1);
        if rms > self.prev_rms * 1.55 + c.gate * 0.45 && rms > c.gate {
            self.attack = 0;
        }
        self.prev_rms = self.prev_rms * 0.58 + rms * 0.42;
        self.recent = rms.max(self.recent * 0.974);
        // A real gap separates a deliberately quiet pick from a residual string.
        // Keep active voices for their release but discard the old masking floor.
        if self.quiet == 3 {
            self.recent = 0.;
            self.prev_rms = 0.;
            self.buf.fill(0.);
            self.gesture.reset();
            self.frets = Fretboard::default();
            for t in &mut self.tracks {
                t.peak = 0.;
                t.slow = 0.;
                t.harmonics.fill(0.);
                t.local = u16::MAX;
                t.muted = false;
                t.damped = t.active;
            }
        }
        if self.quiet > 15 && self.notes == 0 {
            if self.quiet == 16 {
                self.tracks.fill(Track::default());
            }
            if self.prev_rms < 1e-15 {
                self.prev_rms = 0.;
                self.recent = 0.;
            }
            return;
        }
        let est = if self.quiet < 4 {
            self.spec.analyse(&self.buf)
        } else {
            [Estimate::default(); KEYS]
        };
        if let Some(l) = self.learn.as_mut() {
            l.observe(&est);
        }
        let pick = self.gesture.analyse(&self.buf);
        self.frets.update(self.notes);
        let prob: [f32; KEYS] =
            std::array::from_fn(|k| est[k].present + (est[k].played - est[k].present) * c.guard);
        let glide = self.continuous_bend(&est);
        let mut winner = (0, false);
        let mut accepted = [false; KEYS];
        let mut retrigger = [false; KEYS];

        let mut best = 0.;
        let ctx = self.onset_evidence(&prob, pick, rms);
        // A confident candidate can play straight away. Weaker candidates must
        // persist, have their own attack, and clear the recent masking envelope.
        for k in 0..KEYS {
            let t = &mut self.tracks[k];
            let level = est[k].level;
            let p = prob[k];
            let peaked = (k == 0 || p > prob[k - 1]) && (k == KEYS - 1 || p >= prob[k + 1]);
            let repick = t.update_envelope(level, p, self.attack, self.quiet, c.gate);
            t.update_partials(&est[k], c.gate);
            if t.active {
                if glide.is_some_and(|(anchor, center)| {
                    k == anchor && (prob[center] > 0.095 || p > 0.095)
                }) {
                    t.missing = 0;
                } else if !peaked || p < 0.145 || level < c.gate * 0.38 || self.quiet >= 3 {
                    t.missing = t.missing.saturating_add(1);
                } else {
                    t.missing = 0;
                }
                // Phase breaks are ambiguous with other ringing strings.
                // Use local partials and a common attack for strums instead.
                let rearticulate = level > t.peak * 0.47
                    && self.notes.count_ones() == 1
                    && t.age > 9
                    && !t.damped
                    && glide.is_none()
                    && p > 0.57
                    && t.missing == 0
                    && self.quiet == 0
                    && self.gesture.cycle_break(&self.buf, k);
                let strum = self.notes.count_ones() >= 2
                    && self.attack <= 6
                    && t.age > 21
                    && t.local <= 3
                    && p > 0.8
                    && level > t.slow * 1.12
                    && k >= 14;
                retrigger[k] = repick || rearticulate || strum;
                let hold = if c.mode == 2 {
                    c.release + 13
                } else {
                    c.release
                };
                if t.missing >= hold && !retrigger[k] {
                    self.off(k, emit);
                }
                continue;
            }
            if let Some((anchor, center)) = glide {
                let offset = k as f32 - anchor as f32;
                if k.abs_diff(center) <= 1
                    && offset.abs() <= 2.
                    && offset * (center as f32 - anchor as f32) >= 0.
                    && self.attack > 5
                {
                    t.consecutive = 0;
                    continue;
                }
            }
            if !ctx.allows(t, k, level, p, peaked) {
                continue;
            }
            let value = p * level.sqrt();
            accepted[k] = true;
            if value > best {
                winner = (k, ctx.picked);
                best = value;
            }
        }
        if c.mode == 1 {
            self.sax(
                &est,
                &prob,
                &retrigger,
                glide,
                (best > 0.).then_some(winner),
                emit,
            );
        } else {
            self.poly(&est, &prob, &retrigger, accepted, emit);
        }
    }
    fn onset_evidence(&self, prob: &[f32; KEYS], pick: f32, rms: f32) -> OnsetFrame {
        let c = self.config;
        let voices = self.notes.count_ones();
        let recent_voice = self.tracks.iter().map(|t| t.peak).fold(0., f32::max);
        // Prefer the fretted string that just went quiet. In a solo line the
        // same absolute pitch may also be played one string lower, e.g. fifth
        // fret vs open. Consider that ambiguity only without pick evidence.
        let dying = |k: usize| {
            let prev = &self.tracks[k];
            prev.age > 12
                && (prev.missing >= 2 || prob[k] < 0.25)
                && !prev.damped
                && prev.peak > c.gate
        };
        let held = self.notes.trailing_zeros() as usize;
        let releases = std::array::from_fn(|j| {
            self.frets.fretted_voice(j).is_some_and(dying)
                || (voices == 1
                    && pick < 0.54
                    && (1..=7).contains(&(held as i32 + LOW as i32 - OPEN[j] as i32))
                    && dying(held))
        });
        // A second ringing string tends to mask the pick transient. Only
        // compensate over one or two settled voices with energy 30–65 ms
        // ago; excitation during a busy strum can't be assigned to a key.
        let cutoff = if voices == 2 { 0.47 } else { 0.54 };
        let picked = pick > cutoff + 0.30 * c.guard
            && (1..=2).contains(&voices)
            && self
                .tracks
                .iter()
                .filter(|t| t.active)
                .all(|t| t.age > 11 && !t.damped)
            && self.buf[360..].as_chunks::<60>().0.iter().any(|block| {
                block.iter().map(|x| x * x).sum::<f32>() > 60. * (0.42 * recent_voice).powi(2)
            });
        OnsetFrame {
            config: c,
            voices,
            releases,
            picked,
            pick,
            recent_voice,
            attack: self.attack,
            quiet: self.quiet,
            mask: self.recent,
            prev_rms: self.prev_rms,
            rms,
        }
    }
    fn continuous_bend(&mut self, est: &[Estimate; KEYS]) -> Option<(usize, usize)> {
        let c = self.config;
        // Follow a continuous bend across semitone boundaries. The long-window
        // partials must be drifting in that direction *before* a neighbour wins.
        // A new pick or silence breaks the link; a chord must not be collapsed.
        let mono = c.mode == 1;
        let mut glide = None;
        if self.notes.count_ones() == 1 && self.quiet == 0 && (!mono || c.bend) {
            let k = self.notes.trailing_zeros() as usize;
            let t = &mut self.tracks[k];
            let center = (k as f32 + t.drift.round()).clamp(0., (KEYS - 1) as f32) as usize;
            let value = (center as f32 - k as f32) + self.spec.bend(center);
            if self.attack <= 3 || t.damped || t.age < 4 || (value - t.drift).abs() > 0.245 {
                t.drift = 0.;
            } else if value.abs() <= 2.4 && est[center].level > c.gate {
                t.drift += 0.65 * (value - t.drift);
                if t.drift.abs() > 0.22 && t.age > 10 {
                    glide = Some((k, center));
                }
            }
        }

        glide
    }
    fn sax(
        &mut self,
        est: &[Estimate; KEYS],
        prob: &[f32; KEYS],
        retrigger: &[bool; KEYS],
        glide: Option<(usize, usize)>,
        candidate: Option<(usize, bool)>,
        emit: &mut impl FnMut(Midi),
    ) {
        let c = self.config;
        let old = self.notes.trailing_zeros() as usize;
        let mut playing = glide.map_or(old, |(_, center)| center);
        if let Some((winner, picked)) = candidate {
            // Prefer the currently held string over a competing string from the
            // same pick. A truly new attack must be younger than the note.
            let new_note = old == 64 || self.tracks[old].damped || {
                let t = self.tracks[old];
                let fresh = self.tracks[winner].fresh;
                let changed = (t.missing >= 3
                    && prob[old] < 0.26
                    && (self.attack < 10 || fresh < 9 || t.missing >= 8))
                    || (self.attack < 5
                        && prob[winner] > prob[old] + 0.45
                        && fresh < 6
                        && t.missing > 0
                        && est[old].level < t.peak * 0.46);
                let same_stroke = est[old].level > t.peak * 0.42
                    && prob[old] > 0.09
                    && self.attack >= t.age.min(65535) as u16
                    && fresh >= t.age.min(65535) as u16;
                let distinct = glide.is_none()
                    && t.missing >= 2
                    && prob[old] < 0.18
                    && prob[winner] > 0.65
                    && (self.tracks[winner].local < 10 || self.tracks[winner].consecutive < 5);
                let repicked = picked
                    && glide.is_none()
                    && prob[winner] > 0.78
                    && prob[old] < 0.26
                    && est[old].level < t.peak * 0.32
                    && est[winner].level > est[old].level;
                t.age >= 6 && (changed || distinct || repicked) && !same_stroke
            };
            // A change by one or two semitones is not itself proof of a
            // slur. Only a continuous partial trajectory can replace NoteOn
            // with pitch bend; those candidates were filtered in frame().
            if new_note {
                if old != 64 {
                    self.off(old, emit);
                }
                self.reset_expression(emit);
                self.on(winner, est[winner].level, emit);
                playing = winner;
            }
        } else if old != 64 && retrigger[old] {
            self.off(old, emit);
            self.reset_expression(emit);
            self.on(old, est[old].level, emit);
        }
        if self.notes == 0 {
            self.reset_expression(emit);
            return;
        }
        let held = self.notes.trailing_zeros() as usize;
        if c.bend && self.quiet == 0 && prob[playing] > 0.25 {
            let deviation = self.spec.bend(playing);
            let target = if glide.is_some() && playing.abs_diff(held) <= 2 {
                self.tracks[held].drift
            } else {
                playing as f32 - held as f32 + deviation
            }
            .clamp(-2., 2.);
            self.bend += (target - self.bend) * 0.42;
            let value = (8192. + 4096. * self.bend).clamp(0., 16383.) as u16;
            if value.abs_diff(self.last_bend) > 48 {
                self.last_bend = value;
                emit(Midi::Bend(value));
            }
        }
        self.cc_age = self.cc_age.saturating_add(1);
        if c.breath && self.cc_age >= 3 {
            self.cc_age = 0;
            let v = (110. * (self.prev_rms / c.reference).sqrt()).min(127.) as u8;
            if v.abs_diff(self.last_cc) > 1 {
                self.last_cc = v;
                emit(Midi::Breath(v));
            }
        }
    }
    fn poly(
        &mut self,
        est: &[Estimate; KEYS],
        prob: &[f32; KEYS],
        retrigger: &[bool; KEYS],
        mut accepted: [bool; KEYS],
        emit: &mut impl FnMut(Midi),
    ) {
        for (k, &yes) in retrigger.iter().enumerate() {
            if yes {
                self.off(k, emit);
                self.on(k, est[k].level, emit);
            }
        }
        for _ in 0..6 {
            let Some(k) = (0..KEYS)
                .filter(|&k| accepted[k])
                .max_by(|&i, &j| prob[i].total_cmp(&prob[j]))
            else {
                break;
            };
            accepted[k] = false;
            // A continuous bend was handled above. A clean semitone step
            // can take over before the previous note's release expires.
            let unresolved = (k.saturating_sub(1)..=(k + 1).min(KEYS - 1)).any(|j| {
                let old = &self.tracks[j];
                if j == k || !old.active || old.damped {
                    return false;
                }
                let fresh =
                    self.attack <= 15 || self.tracks[k].local <= 15 || self.tracks[k].fresh <= 15;
                let weak = est[k].level < old.peak * 0.33;
                prob[j] > 0.23
                    || old.age < 6
                    || (!fresh && est[k].level < old.peak * 0.65)
                    || ((prob[k] < 0.95 || weak) && old.missing < 5)
                    || (weak && self.attack > 9)
            });
            if unresolved {
                continue;
            }
            if self.notes.count_ones() >= 6 {
                // Reclaim lost string positions even without a global silence.
                let Some(old) = (0..KEYS)
                    .filter(|&i| {
                        self.tracks[i].active
                            && (self.tracks[i].damped
                                || (self.tracks[i].missing >= 4
                                    && prob[i] < 0.18
                                    && prob[k] > 0.65))
                    })
                    .max_by_key(|&i| self.tracks[i].missing)
                else {
                    break;
                };
                self.off(old, emit);
            }
            self.on(k, est[k].level, emit);
        }
    }
}
// Frame-wide evidence frozen before judging the 53 pitch candidates. No
// note accepted on this hop is allowed to set the noise floor for another.
struct OnsetFrame {
    voices: u32,
    config: Config,
    releases: [bool; 6],
    picked: bool,
    pick: f32,
    recent_voice: f32,
    attack: u16,
    quiet: u16,
    mask: f32,
    prev_rms: f32,
    rms: f32,
}
impl OnsetFrame {
    fn allows(&self, track: &mut Track, k: usize, level: f32, p: f32, peaked: bool) -> bool {
        let c = self.config;
        let recent_voice = self.recent_voice;
        let string = OPEN.iter().position(|&key| key == k as u8 + LOW);
        let is_open = string.is_some();
        let prone = string.is_some_and(|j| c.ringing & (1 << j) != 0);
        // A quiet pitch exposed as a louder string is damped can become the
        // loudest one *without* being picked. Latch the rejection until a
        // new attack rather than just turning down the level for one hop.
        let other = recent_voice > 0.;
        let released = string.is_some_and(|j| self.releases[j]);
        // Excitation by itself does not identify the note. Require spectral
        // pitch evidence and either a local rise or an open string transition.
        let intentional = self.picked
            && self.quiet == 0
            && p > 0.5
            && (track.local < 8 || is_open && self.attack > 18)
            && level > recent_voice * 0.08
            && self.rms > level * 0.45;
        let suspect = c.guard > 0.28
            && released
            && !intentional
            && level < recent_voice * (0.53 + 0.55 * c.guard)
            && p > 0.2
            && !track.damped;
        let floor = c.gate.max(
            self.mask
                * c.guard
                * if prone {
                    0.5
                } else if is_open {
                    0.33
                } else {
                    0.18
                },
        );
        if (track.fresh == 0 && (self.attack < 9 || level > recent_voice * 0.46)) || self.quiet > 5
        {
            track.muted = false;
        }
        if other
            && p > 0.22
            && level < c.guard * recent_voice * if is_open { 0.58 } else { 0.22 }
            && self.attack > 9
            && self.prev_rms < recent_voice * c.guard * 0.78
        {
            track.muted = true;
        }
        if suspect {
            track.muted = true;
        }
        if intentional {
            track.muted = false;
        }
        let floor = if intentional { c.gate } else { floor };
        let strong = level > floor && self.prev_rms > floor * 0.80;
        let bass = k < 14;
        let threshold = 0.26 + c.guard * if bass { 0.46 } else { 0.23 };
        if prone && !intentional && self.attack > 7 && level < c.reference * c.guard * 0.24 {
            track.muted = true;
        }
        if track.muted || p < threshold || !peaked || !strong || self.quiet > 0 {
            track.consecutive = 0;
            return false;
        }
        track.consecutive = track.consecutive.saturating_add(1);
        let needed = if (intentional
            && self.attack > 9
            && p > 0.78
            && level < recent_voice * 0.68
            && is_open)
            || (c.guard < 0.2 && p > 0.92)
        {
            1
        } else if bass && c.guard > 0.4 {
            if p > 0.85 {
                3
            } else {
                5
            }
        } else if p > 0.68 {
            2
        } else {
            3
        };
        if bass && c.guard > 0.4 && self.voices != 0 && level < recent_voice * 0.15 && !intentional
        {
            return false;
        }
        // During a chord, a previously obscured pitch can
        // rise in confidence without being played again.
        if self.voices >= 2
            && c.guard > 0.35
            && !intentional
            && self.attack > 12
            && track.local > 10
            && track.fresh > 10
            && (track.peak > c.gate || level < recent_voice * 0.5)
        {
            return false;
        }
        if c.guard > 0.45
            && !is_open
            && self.attack > 30
            && track.fresh > 22
            && track.local > 22
            && level < recent_voice * 0.23
        {
            return false;
        }
        if track.consecutive < needed
            || (!intentional
                && self.attack > 15
                && track.fresh > 14
                && (track.local > 7 || p < 0.74)
                && c.guard > 0.15
                && p < 0.9)
        {
            return false;
        }
        // Low fundamentals usually need the longer confirmation. An open
        // string can bypass it if excitation and pitch agree strongly.
        if bass
            && c.guard > 0.3
            && self.attack > 10
            && track.fresh > 8
            && !(intentional && level < recent_voice * 0.62 && is_open && self.pick + p > 1.5)
            && p < 0.94
        {
            return false;
        }
        true
    }
}
impl Track {
    fn update_partials(&mut self, est: &Estimate, gate: f32) {
        self.local = self.local.saturating_add(1);
        let mut rises = 0;
        for (&v, base) in est.partials.iter().zip(&mut self.harmonics) {
            if v > *base * 1.6 && v > gate && v > est.level * 0.09 {
                rises += 1;
            }
            *base = (0.18 * v + 0.82 * *base).max(1e-12);
        }
        if rises >= 3 {
            self.local = 0;
        }
    }
    // Match a re-pick only after the previous voice has settled. An isolated
    // dynamic swell should not cause a second NoteOn.
    fn update_envelope(&mut self, level: f32, p: f32, attack: u16, quiet: u16, gate: f32) -> bool {
        self.age = self.age.saturating_add(1);
        self.fresh = self.fresh.saturating_add(1);
        if level > gate && level > self.slow * 1.6 && level > self.old * 1.1 {
            self.fresh = 0;
        }
        let recovered = self.fresh < 4
            && attack <= 5
            && level > self.slow * 1.55
            && (self.dip >= 4 || level > self.peak * 1.55);
        let raised = self.age > 23
            && self.fresh < 3
            && level > self.slow * 1.37
            && p > 0.64
            && (attack < 7 || level > self.slow * 1.65);
        let repick = self.age > 11
            && p > 0.5
            && (recovered || raised || (self.damped && p > 0.68 && quiet == 0 && attack < 12));
        if level < self.peak * 0.32 {
            self.dip = self.dip.saturating_add(1);
        } else if attack > 5 {
            self.dip = 0;
        }
        if self.active {
            self.peak = level.max(self.peak * 0.992);
        } else {
            self.peak *= 0.976;
        }
        self.slow = level * 0.13 + self.slow * 0.87;
        self.old = level;

        repick
    }
}
