//! State shared by the processor, the controller and the editor window.  Everything the audio
//! thread touches is a plain atomic; the host handler is only used on the UI thread.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::params::{index_of_id, Values, BYPASS_ID, NUM_PARAMS, PARAMS};
use std::sync::atomic::AtomicU32;
use vst3::{ComPtr, Steinberg::Vst::*};

use crate::state;

#[derive(Clone, Copy)]
pub enum Edit {
    Begin,
    Perform(f64),
    End,
}

pub struct Shared {
    /// 0..1, as the host knows them
    norm: [AtomicU64; NUM_PARAMS],
    bypass: AtomicU64,
    sample_rate: AtomicU64,
    pub handler: Mutex<Option<ComPtr<IComponentHandler>>>,
    /// everything the editor draws
    pub meter: AtomicU32,
    pub notes: AtomicU64,
    pub profile: AtomicU32,
    pub notify_profile: std::sync::atomic::AtomicBool,
    pub learn_progress: AtomicU32,
    pub command: AtomicU32,
    pub reset: std::sync::atomic::AtomicBool,
}

// The handler is only touched from the UI thread; the rest is plain atomic data.
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

impl Shared {
    pub fn new() -> Self {
        Shared {
            norm: std::array::from_fn(|i| AtomicU64::new(PARAMS[i].default_norm().to_bits())),
            bypass: AtomicU64::new(0.0f64.to_bits()),
            sample_rate: AtomicU64::new(44100.0f64.to_bits()),
            handler: Mutex::new(None),
            meter: 0.into(),
            notes: 0.into(),
            profile: 0.into(),
            notify_profile: false.into(),
            learn_progress: 0.into(),
            command: 0.into(),
            reset: false.into(),
        }
    }

    pub fn norm(&self, i: usize) -> f64 {
        f64::from_bits(self.norm[i].load(Ordering::Relaxed))
    }

    pub fn real(&self, i: usize) -> f32 {
        PARAMS[i].from_norm(self.norm(i))
    }

    pub fn values(&self) -> Values {
        std::array::from_fn(|i| self.real(i))
    }

    /// A normalized value from the host or the editor.  Non finite values are ignored.
    pub fn set_norm(&self, i: usize, v: f64) -> bool {
        if !v.is_finite() {
            return false;
        }
        self.norm[i].store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        true
    }

    pub fn set_real(&self, i: usize, v: f32) {
        self.set_norm(i, PARAMS[i].to_norm(v));
    }

    pub fn bypass_norm(&self) -> f64 {
        f64::from_bits(self.bypass.load(Ordering::Relaxed))
    }

    pub fn bypassed(&self) -> bool {
        self.bypass_norm() >= 0.5
    }

    pub fn set_bypass(&self, v: f64) -> bool {
        if !v.is_finite() {
            return false;
        }
        self.bypass
            .store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        true
    }

    pub fn param_norm_by_id(&self, id: u32) -> Option<f64> {
        if id == BYPASS_ID {
            return Some(self.bypass_norm());
        }
        index_of_id(id).map(|i| self.norm(i))
    }

    pub fn sample_rate(&self) -> f64 {
        f64::from_bits(self.sample_rate.load(Ordering::Relaxed))
    }

    pub fn set_sample_rate(&self, sr: f64) {
        self.sample_rate.store(sr.to_bits(), Ordering::Relaxed);
    }

    pub fn save(&self) -> Vec<u8> {
        state::encode(
            &self.values(),
            self.profile.load(Ordering::Acquire),
            self.bypassed(),
        )
    }

    /// Only fully decoded snapshots can reach this point.
    pub fn apply(&self, loaded: &state::Loaded) {
        for (i, p) in PARAMS.iter().enumerate() {
            self.set_norm(i, p.to_norm(loaded.values[i]));
        }
        self.set_bypass(if loaded.bypass { 1.0 } else { 0.0 });
        self.notify_profile.store(false, Ordering::Release);
        self.profile.store(loaded.profile, Ordering::Release);
        self.command.store(2, Ordering::Release);
        self.reset.store(true, Ordering::Release);
    }

    fn handler(&self) -> Option<ComPtr<IComponentHandler>> {
        // cloned out of the lock before calling the host, so a host that calls straight back
        // into the controller cannot deadlock
        self.handler.lock().ok().and_then(|h| h.clone())
    }

    /// Non-parameter changes (Learn/Clear) are announced from the UI only.
    pub fn deliver_profile_change(&self) {
        if self.notify_profile.swap(false, Ordering::AcqRel) {
            if let Some(handler) = self.handler().and_then(|h| h.cast::<IComponentHandler2>()) {
                unsafe {
                    handler.setDirty(1);
                }
            }
        }
    }

    /// A gesture from the editor: update the value and tell the host.
    pub fn edit(&self, i: usize, e: Edit) {
        if let Edit::Perform(v) = e {
            if !self.set_norm(i, v) {
                return;
            }
        }
        if let Some(h) = self.handler() {
            let id = PARAMS[i].id;
            unsafe {
                match e {
                    Edit::Begin => h.beginEdit(id),
                    Edit::Perform(v) => h.performEdit(id, v.clamp(0.0, 1.0)),
                    Edit::End => h.endEdit(id),
                };
            }
        }
    }
}
