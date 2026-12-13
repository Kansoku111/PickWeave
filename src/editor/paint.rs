use super::{gfx::*, ui::*};
use crate::{
    learn,
    params::*,
    spectrum::{KEYS, LOW},
};
use std::sync::atomic::Ordering;
use tiny_skia::Pixmap;
const BG: C = rgb(0x101b20);
const PANEL: C = rgb(0x192931);
const TEXT: C = rgb(0xeff6f4);
const MUTED: C = rgb(0xa1b7be);
const GREEN: C = rgb(0x5ce4b7);
const ORANGE: C = rgb(0xffbd77);
const LINE: C = rgb(0x2c424b);
pub struct Dirty {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
#[derive(PartialEq)]
struct Frame {
    v: Values,
    hover: Hit,
    scale: f32,
    notes: u64,
    progress: u32,
    profile: u32,
    db: i32,
    bypass: bool,
}
pub struct Painter {
    pub canvas: Canvas,
    prev: Option<Frame>,
}
impl Default for Painter {
    fn default() -> Self {
        Self {
            canvas: Canvas::new(1, 1, 1.),
            prev: None,
        }
    }
}
fn label(c: &mut Canvas, r: R, s: &str, sz: f32, color: C) {
    c.text(s, r, sz, Face::Semibold, color, Align::Left);
}
fn button(c: &mut Canvas, r: R, text: &str, on: bool, hot: bool, accent: C) {
    c.round(
        r,
        6.,
        if on {
            accent
        } else if hot {
            LINE
        } else {
            PANEL
        },
    );
    c.text(
        text,
        r,
        14.,
        Face::Semibold,
        if on {
            BG
        } else if hot {
            TEXT
        } else {
            MUTED
        },
        Align::Centre,
    );
}
fn keyboard(c: &mut Canvas, bits: u64) {
    let white = |key: usize| matches!(key % 12, 0 | 2 | 4 | 5 | 7 | 9 | 11);
    let count = (0..KEYS).filter(|&k| white(k)).count();
    let w = 758. / count as f32;
    for pass in [true, false] {
        let mut x = 24.;
        for k in 0..KEYS {
            let held = bits & (1u64 << k) != 0;
            if white(k) == pass {
                if pass {
                    c.round(
                        R::new(x, 177., w - 1.8, 63.),
                        3.,
                        if held { GREEN } else { rgb(0xc1cdd0) },
                    );
                    if k % 12 == 0 {
                        c.text(
                            &format!("C{}", (k + LOW as usize) / 12 - 1),
                            R::new(x, 219., w - 2., 18.),
                            11.4,
                            Face::Semibold,
                            BG,
                            Align::Centre,
                        );
                    }
                } else {
                    c.round(
                        R::new(x - w * 0.30 - 1., 175., w * 0.60, 40.),
                        2.,
                        if held { ORANGE } else { BG },
                    );
                }
            }
            if white(k) {
                x += w;
            }
        }
    }
}
impl Painter {
    pub fn picture(&self) -> &Pixmap {
        &self.canvas.pix
    }
    pub fn paint(&mut self, u: &Ui) -> Option<Dirty> {
        let s = &u.shared;
        let f = Frame {
            v: s.values(),
            hover: u.hover,
            scale: u.scale(),
            notes: s.notes.load(Ordering::Relaxed),
            progress: s.learn_progress.load(Ordering::Acquire),
            profile: s.profile.load(Ordering::Acquire),
            db: learn::db(u.meter).round() as i32,
            bypass: s.bypassed(),
        };
        if self.prev.as_ref() == Some(&f) {
            return None;
        }
        let (w, h) = u.pixel_size();
        let c = &mut self.canvas;
        c.resize(w, h, f.scale);
        c.rect(R::new(0., 0., BASE_W, BASE_H), BG);
        for (j, height) in [10., 23., 32., 17., 10.].iter().enumerate() {
            c.round(
                R::new(24. + 6. * j as f32, 35. - height / 2., 3.6, *height),
                1.8,
                GREEN,
            );
        }
        label(c, R::new(63., 10., 194., 46.), "PickWeave", 26., TEXT);
        label(
            c,
            R::new(205., 21., 231., 30.),
            if crate::SIDECHAIN {
                "SIDECHAIN   /   MIDI"
            } else {
                "GUITAR   /   MIDI"
            },
            12.,
            MUTED,
        );
        let notes: String = (0..KEYS)
            .filter(|&k| f.notes & (1 << k) != 0)
            .map(|k| {
                format!(
                    "{}{}  ",
                    ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"][k % 12],
                    (k + LOW as usize) / 12 - 1
                )
            })
            .collect();
        c.text(
            if f.bypass {
                "Bypassed"
            } else {
                notes.trim_end()
            },
            R::new(397., 16., 278., 34.),
            17.,
            Face::Semibold,
            GREEN,
            Align::Right,
        );
        button(c, STOP, "Panic", false, f.hover == Hit::Stop, ORANGE);
        c.rect(R::new(0., 64., BASE_W, 1.), LINE);
        for (i, accent) in [(MODE, GREEN), (OUTPUT, ORANGE)] {
            for (j, t) in PARAMS[i].options.iter().enumerate() {
                button(
                    c,
                    cell(i, j),
                    t,
                    f.v[i] as usize == j,
                    f.hover == Hit::Choice(i, j),
                    accent,
                );
            }
        }
        label(c, R::new(414., 77., 76., 36.), "Monitor", 13., MUTED);
        c.round(R::new(14., 129., 778., 123.), 10., rgb(0x0a1319));
        label(c, R::new(25., 135., 56., 30.), "Input", 13., MUTED);
        let db = |v: f32| ((v + 78.) / 78.).clamp(0., 1.) * 588.;
        c.round(R::new(81., 147., 588., 6.), 3., LINE);
        c.round(
            R::new(81., 147., db(f.db as f32), 6.),
            3.,
            if f.db >= -3 { ORANGE } else { GREEN },
        );
        let threshold = (f.v[GATE] + learn::profile(f.profile).0 + 54.).clamp(-82., -15.);
        c.rect(R::new(80. + db(threshold), 142., 2., 16.), ORANGE);
        c.text(
            &if f.db < -78 {
                "– dB".into()
            } else {
                format!("{} dB", f.db)
            },
            R::new(685., 134., 92., 31.),
            15.,
            Face::Semibold,
            TEXT,
            Align::Right,
        );
        keyboard(c, f.notes);
        for (i, param) in PARAMS.iter().enumerate().take(TOUCH + 1).skip(GUARD) {
            let r = slider(i);
            let pos = param.to_norm(f.v[i]) as f32;
            let accent = if i == GATE { ORANGE } else { GREEN };
            label(c, R::new(r.x, r.y, 75., 28.), param.name, 17., TEXT);
            let amount = f.v[i];
            c.text(
                &format!("{:.0} {}", amount, param.unit),
                R::new(r.x + 65., r.y, 100., 28.),
                15.,
                Face::Semibold,
                accent,
                Align::Right,
            );
            c.round(R::new(r.x, r.y + 50., r.w, 5.), 2., LINE);
            c.round(R::new(r.x, r.y + 50., r.w * pos, 5.), 2., accent);
            c.circle(
                r.x + r.w * pos,
                r.y + 52.5,
                if f.hover == Hit::Slider(i) { 9. } else { 7. },
                TEXT,
            );
        }
        c.rect(R::new(22., 349., 762., 1.), LINE);
        label(c, R::new(22., 354., 220., 29.), "SAX", 11., MUTED);
        for i in [BEND, BREATH] {
            let r = cell(i, 0);
            let txt = if i == BEND {
                "Bend  ±2"
            } else {
                "Breath  CC2"
            };
            if f.v[MODE] == 1. {
                button(c, r, txt, f.v[i] > 0.5, f.hover == Hit::Choice(i, 0), GREEN);
            } else {
                c.outline(r, 5., LINE, 1.);
                c.text(txt, r, 14., Face::Semibold, rgb(0x7c949c), Align::Centre);
            }
        }
        label(
            c,
            R::new(285., 354., 180., 29.),
            "PLAYER PROFILE",
            11.,
            MUTED,
        );
        let running = (1..=learn::HOPS as u32).contains(&f.progress);
        let sec = 31 - f.progress.min(6000).div_ceil(200);
        let status = match f.progress {
            0 if f.profile == 0 => "Not calibrated".to_string(),
            0 => format!("Learned   /   Gate {:.0} dB", threshold),
            u32::MAX => "Low signal  ·  Try again".to_string(),
            1..=1000 => format!("Touch & mute   ·   {} s", sec - 25),
            _ => format!("Play normally   ·   {sec} s"),
        };
        label(
            c,
            R::new(285., 385., 278., 35.),
            &status,
            15.,
            if running { ORANGE } else { TEXT },
        );
        button(
            c,
            LEARN,
            if running { "Cancel" } else { "Learn   30 s" },
            running,
            f.hover == Hit::Learn,
            ORANGE,
        );
        button(c, CLEAR, "Clear", false, f.hover == Hit::Clear, ORANGE);
        self.prev = Some(f);
        Some(Dirty {
            x: 0,
            y: 0,
            w: w as i32,
            h: h as i32,
        })
    }
}
