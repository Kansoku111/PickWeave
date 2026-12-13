//! Soft priors for a standard-tuned guitar. Infer one likely fingering for
//! the current chord, not a claim that individual strings can be separated.
use crate::{learn::OPEN, spectrum::LOW};

#[derive(Default)]
pub struct Fretboard {
    // A key is stored as an absolute MIDI pitch, 0 means no voice.
    fingers: [u8; 6],
    previous: [u8; 6],
    age: [u8; 6],
    held: u64,
}
impl Fretboard {
    pub fn update(&mut self, notes: u64) {
        for n in &mut self.age {
            *n = n.saturating_add(1);
        }
        if self.held == notes {
            return;
        }
        self.held = notes;
        let mut best = [0; 6];
        let mut best_cost = i32::MAX;
        // Enumerate ordered one-to-one assignments (at most 20 for a triad).
        // Prefer low positions, small stretches, and no movement of ringing
        // notes. Unplayable voicings fall back to no fingering constraint.
        for mask in 0u32..64 {
            if mask.count_ones() != notes.count_ones() {
                continue;
            }
            let mut plan = [0; 6];
            let mut remaining = notes;
            let mut cost = 0;
            let mut lo = 25;
            let mut hi = 0;
            for (i, &open) in OPEN.iter().enumerate() {
                if mask & (1 << i) == 0 {
                    continue;
                }
                let key = remaining.trailing_zeros() as u8 + LOW;
                remaining &= remaining - 1;
                let fret = key as i32 - open as i32;
                if !(0..=24).contains(&fret) {
                    cost = i32::MAX;
                    break;
                }
                plan[i] = key;
                if fret > 0 {
                    lo = lo.min(fret);
                    hi = hi.max(fret);
                }
                cost += fret;
                if self.fingers[i] == key {
                    cost -= 7;
                }
            }
            if cost == i32::MAX {
                continue;
            }
            cost += (hi - lo - 4).max(0) * 4;
            if cost < best_cost {
                best_cost = cost;
                best = plan;
            }
        }
        for (j, &key) in self.fingers.iter().enumerate() {
            if key > OPEN[j] && best[j] != key {
                self.previous[j] = key;
                self.age[j] = 0;
            }
        }
        self.fingers = best;
    }
    pub fn fretted_voice(&self, string: usize) -> Option<usize> {
        let held = self.fingers[string];
        let key = if held > OPEN[string] {
            held
        } else if self.age[string] <= 9 {
            self.previous[string]
        } else {
            0
        };
        key.checked_sub(LOW).map(usize::from)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voicing_and_recent_release() {
        let mut f = Fretboard::default();
        f.update(
            [40, 47, 52, 56, 59, 64]
                .iter()
                .fold(0, |b, &v| b | (1 << (v - 36))),
        );
        assert_eq!(f.fingers, [40, 47, 52, 56, 59, 64]);
        assert_eq!(f.fretted_voice(3), Some(20));
        f.update(0);
        assert_eq!(f.fretted_voice(3), Some(20));
        for _ in 0..10 {
            f.update(0);
        }
        assert_eq!(f.fretted_voice(3), None);
    }
}
