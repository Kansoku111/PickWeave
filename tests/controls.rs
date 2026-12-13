use pickweave::{
    editor::{paint::Painter, ui::*},
    params::*,
    shared::Shared,
    state,
};
use std::sync::{atomic::Ordering, Arc};
#[test]
fn recall_profile_and_refuse_bad_data() {
    let src = Shared::new();
    src.set_real(MODE, 2.);
    src.set_real(GATE, -40.);
    src.set_bypass(1.);
    src.profile
        .store(41 | (14 << 8) | (5 << 16), Ordering::Relaxed);
    let good = src.save();
    let dst = Shared::new();
    dst.apply(&state::decode(&good).unwrap());
    assert_eq!(dst.save(), good);
    let mut bad = good.clone();
    bad[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(state::decode(&bad).is_none());
    for i in 0..good.len() {
        assert!(state::decode(&good[..i]).is_none());
    }
    bad = good;
    bad[state::MAX_STATE - 1] = 2;
    assert!(state::decode(&bad).is_none());
}
#[test]
fn gesture_and_controls() {
    let s = Arc::new(Shared::new());
    let mut ui = Ui::new(s.clone());
    let mut painter = Painter::default();
    assert!(painter.paint(&ui).is_some());
    assert!(painter.paint(&ui).is_none());
    let click = |u: &mut Ui, r: pickweave::editor::gfx::R| {
        u.mouse_down(r.cx(), r.cy());
        u.mouse_up();
    };
    click(&mut ui, cell(MODE, 1));
    assert_eq!(s.real(MODE), 1.);
    click(&mut ui, cell(BEND, 0));
    assert_eq!(s.real(BEND), 0.);
    click(&mut ui, cell(OUTPUT, 2));
    assert_eq!(s.real(OUTPUT), 2.);
    let g = slider(GUARD);
    ui.mouse_down(g.cx(), g.cy());
    ui.mouse_move(g.cx() + 55., g.cy(), false);
    ui.mouse_up();
    assert!(s.real(GUARD) > 75.);
    ui.double_click(g.cx(), g.cy());
    assert!((s.real(GUARD) - 62.).abs() < 0.01);
    click(&mut ui, LEARN);
    assert_eq!(s.command.load(Ordering::Relaxed), 1);
    s.learn_progress.store(60, Ordering::Relaxed);
    click(&mut ui, LEARN);
    assert_eq!(s.command.load(Ordering::Relaxed), 2);
    click(&mut ui, STOP);
    assert!(s.reset.load(Ordering::Relaxed));
    ui.set_dpi_scale(1.5);
    s.notes.store(1 << 24, Ordering::Relaxed);
    painter.paint(&ui);
    assert_eq!(painter.picture().width(), 1209);
}

// An editor must dirty the project for profile changes, but not on state restore.
#[test]
fn learned_profile_notifies_on_ui_tick_and_clear() {
    use std::cell::Cell;
    use vst3::{
        Class, ComWrapper,
        Steinberg::{Vst::*, *},
    };
    struct Handler(Cell<u32>);
    impl Class for Handler {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }
    impl IComponentHandlerTrait for Handler {
        unsafe fn beginEdit(&self, _: u32) -> i32 {
            kResultOk
        }
        unsafe fn performEdit(&self, _: u32, _: f64) -> i32 {
            kResultOk
        }
        unsafe fn endEdit(&self, _: u32) -> i32 {
            kResultOk
        }
        unsafe fn restartComponent(&self, _: i32) -> i32 {
            kResultOk
        }
    }
    impl IComponentHandler2Trait for Handler {
        unsafe fn setDirty(&self, dirty: TBool) -> i32 {
            self.0.set(self.0.get() + dirty as u32);
            kResultOk
        }
        unsafe fn requestOpenEditor(&self, _: FIDString) -> i32 {
            kNotImplemented
        }
        unsafe fn startGroupEdit(&self) -> i32 {
            kNotImplemented
        }
        unsafe fn finishGroupEdit(&self) -> i32 {
            kNotImplemented
        }
    }
    let h = ComWrapper::new(Handler(Cell::new(0)));
    let state = Arc::new(Shared::new());
    let mut ui = Ui::new(state.clone());
    *state.handler.lock().unwrap() = h.to_com_ptr::<IComponentHandler>();
    state.profile.store(42 | (12 << 8), Ordering::Release);
    state.notify_profile.store(true, Ordering::Release);
    assert_eq!(h.0.get(), 0);
    ui.tick(0.02);
    ui.tick(0.02);
    assert_eq!(h.0.get(), 1);
    let old = state.save();
    ui.mouse_down(CLEAR.cx(), CLEAR.cy());
    ui.mouse_up();
    assert_eq!(h.0.get(), 2);
    assert_eq!(state.profile.load(Ordering::Acquire), 0);
    state.apply(&state::decode(&old).unwrap());
    ui.tick(0.02);
    assert_eq!(h.0.get(), 2);
}
