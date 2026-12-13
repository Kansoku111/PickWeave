use super::gfx::R;
use crate::{
    params::*,
    shared::{Edit, Shared},
};
use std::sync::{atomic::Ordering, Arc};
pub const BASE_W: f32 = 806.;
pub const BASE_H: f32 = 442.;
pub const LEARN: R = R::new(575., 386., 143., 34.);
pub const CLEAR: R = R::new(726., 386., 58., 34.);
pub const STOP: R = R::new(696., 19., 88., 32.);
pub fn slider(i: usize) -> R {
    R::new(26. + (i - 1) as f32 * 196., 266., 165., 74.)
}
pub fn cell(i: usize, j: usize) -> R {
    match i {
        MODE => R::new(22. + 110. * j as f32, 77., 108., 36.),
        OUTPUT => R::new(492. + 98. * j as f32, 77., 96., 36.),
        BEND => R::new(22., 386., 100., 34.),
        _ => R::new(130., 386., 114., 34.),
    }
}
#[derive(Clone, Copy, PartialEq, Default)]
pub enum Hit {
    #[default]
    None,
    Slider(usize),
    Choice(usize, usize),
    Learn,
    Clear,
    Stop,
}
pub enum Cursor {
    Arrow,
    Hand,
    UpDown,
}
struct Drag {
    index: usize,
    x: f32,
    y: f32,
    n: f64,
}
pub struct Ui {
    pub shared: Arc<Shared>,
    pub pointer: (f32, f32),
    pub hover: Hit,
    scale: f32,
    drag: Option<Drag>,
    pub meter: f32,
}
impl Ui {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            scale: 1.,
            pointer: (-1., -1.),
            hover: Hit::None,
            drag: None,
            meter: 0.,
        }
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn pixel_size(&self) -> (u32, u32) {
        (
            (BASE_W * self.scale).round() as u32,
            (BASE_H * self.scale).round() as u32,
        )
    }
    pub fn set_dpi_scale(&mut self, f: f32) {
        if f.is_finite() {
            self.scale = f.clamp(0.75, 3.);
        }
    }
    pub fn begin_metering(&mut self) {
        self.tick(0.);
    }
    pub fn tick(&mut self, dt: f32) {
        self.shared.deliver_profile_change();
        self.meter = f32::from_bits(self.shared.meter.load(Ordering::Relaxed))
            .max(self.meter * (-9. * dt).exp());
    }
    fn hit(&self, x: f32, y: f32) -> Hit {
        for i in [MODE, OUTPUT, BEND, BREATH] {
            if i >= BEND && self.shared.values()[MODE] != 1. {
                continue;
            }
            for j in 0..if i >= BEND { 1 } else { 3 } {
                if cell(i, j).contains(x, y) {
                    return Hit::Choice(i, j);
                }
            }
        }
        for i in GUARD..=TOUCH {
            if slider(i).contains(x, y) {
                return Hit::Slider(i);
            }
        }
        if LEARN.contains(x, y) {
            Hit::Learn
        } else if CLEAR.contains(x, y) {
            Hit::Clear
        } else if STOP.contains(x, y) {
            Hit::Stop
        } else {
            Hit::None
        }
    }
    pub fn cursor(&self) -> Cursor {
        match self.hover {
            Hit::Slider(_) => Cursor::UpDown,
            Hit::None => Cursor::Arrow,
            _ => Cursor::Hand,
        }
    }
    fn set(&self, i: usize, n: f64) {
        self.shared.edit(i, Edit::Begin);
        self.shared.edit(i, Edit::Perform(n));
        self.shared.edit(i, Edit::End);
    }
    pub fn mouse_down(&mut self, x: f32, y: f32) {
        self.cancel_drag();
        let s = &self.shared;
        match self.hit(x, y) {
            Hit::Slider(i) => {
                s.edit(i, Edit::Begin);
                let r = slider(i);
                if y > r.y + 31. {
                    s.edit(i, Edit::Perform(((x - r.x) / r.w) as f64));
                }
                self.drag = Some(Drag {
                    index: i,
                    x,
                    y,
                    n: s.norm(i),
                });
            }
            Hit::Choice(i, j) => self.set(
                i,
                if i >= BEND {
                    1. - s.norm(i)
                } else {
                    PARAMS[i].to_norm(j as f32)
                },
            ),
            Hit::Stop => s.reset.store(true, Ordering::Release),
            Hit::Learn => {
                let status = s.learn_progress.load(Ordering::Acquire);
                let cmd = if status == 0 || status == u32::MAX {
                    1
                } else {
                    2
                };
                s.learn_progress
                    .store(if cmd == 1 { 1 } else { 0 }, Ordering::Release);
                s.command.store(cmd, Ordering::Release);
            }
            Hit::Clear => {
                s.command.store(2, Ordering::Release);
                s.learn_progress.store(0, Ordering::Release);
                if s.profile.swap(0, Ordering::AcqRel) != 0 {
                    s.notify_profile.store(true, Ordering::Release);
                    s.deliver_profile_change();
                }
            }
            Hit::None => {}
        }
    }
    pub fn mouse_move(&mut self, x: f32, y: f32, fine: bool) {
        self.pointer = (x, y);
        self.hover = self.hit(x, y);
        if let Some(d) = &mut self.drag {
            let delta = (x - d.x + d.y - y) as f64 / if fine { 825. } else { 165. };
            d.x = x;
            d.y = y;
            d.n = (d.n + delta).clamp(0., 1.);
            self.shared.edit(d.index, Edit::Perform(d.n));
        }
    }
    pub fn mouse_up(&mut self) {
        self.cancel_drag();
    }
    pub fn cancel_drag(&mut self) {
        if let Some(d) = self.drag.take() {
            self.shared.edit(d.index, Edit::End);
        }
    }
    pub fn double_click(&mut self, x: f32, y: f32) {
        self.cancel_drag();
        if let Hit::Slider(i) = self.hit(x, y) {
            self.set(i, PARAMS[i].default_norm());
        }
    }
    pub fn wheel(&mut self, x: f32, y: f32, notches: f32, fine: bool) {
        if let Hit::Slider(i) = self.hit(x, y) {
            self.set(
                i,
                self.shared.norm(i) + notches as f64 * if fine { 0.002 } else { 0.02 },
            );
        }
    }
    pub fn leave(&mut self) {
        self.hover = Hit::None;
    }
    pub fn finish(&mut self) {
        self.cancel_drag();
    }
}
