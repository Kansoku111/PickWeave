//! The plug-in window (`IPlugView`) on Windows: a child window that shows a picture drawn in
//! software about 30 times a second.  `ui.rs` holds the state and the gestures, `paint.rs`
//! draws, and this file only connects them to Windows and to the host.

// Reuse the existing processor-independent Win32 host and software canvas.
// The painter and all interaction code below are specific to PickWeave.
pub mod gfx;
pub mod paint;
pub mod ui;

#[cfg(windows)]
#[allow(for_loops_over_fallibles)]
mod window;

use std::ffi::{c_char, c_void, CStr};
use std::rc::Rc;
use std::sync::Arc;

use vst3::{ComPtr, ComRef, ComWrapper, Steinberg::*};

use crate::shared::Shared;

#[cfg(windows)]
pub use window::unregister_window_class;

pub struct EditorView {
    #[cfg(windows)]
    host: Rc<window::Host>,
}

impl vst3::Class for EditorView {
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

impl EditorView {
    /// A new view with one reference, which belongs to the caller.
    pub fn create(shared: Arc<Shared>) -> *mut IPlugView {
        #[cfg(windows)]
        {
            let wrapper = ComWrapper::new(EditorView {
                host: Rc::new(window::Host::new(shared)),
            });
            let Some(view) = wrapper.to_com_ptr::<IPlugView>() else {
                return std::ptr::null_mut();
            };
            wrapper.host.set_view(view.as_ptr());
            view.into_raw()
        }
        #[cfg(not(windows))]
        {
            let _ = shared;
            std::ptr::null_mut()
        }
    }
}

#[cfg(windows)]
impl Drop for EditorView {
    fn drop(&mut self) {
        self.host.close();
        self.host.set_view(std::ptr::null_mut());
        self.host.set_frame(None);
    }
}

#[cfg(windows)]
impl IPlugViewTrait for EditorView {
    unsafe fn isPlatformTypeSupported(&self, t: FIDString) -> tresult {
        if !t.is_null() && CStr::from_ptr(t as *const c_char).to_bytes() == b"HWND" {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn attached(&self, parent: *mut c_void, t: FIDString) -> tresult {
        if parent.is_null() || self.isPlatformTypeSupported(t) != kResultTrue {
            return kResultFalse;
        }
        if window::Host::open(&self.host, parent) {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn removed(&self) -> tresult {
        self.host.close();
        kResultOk
    }

    unsafe fn onWheel(&self, distance: f32) -> tresult {
        if distance.is_finite() && window::Host::host_wheel(&self.host, distance) {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    unsafe fn onKeyDown(&self, _key: char16, _code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn onKeyUp(&self, _key: char16, _code: int16, _modifiers: int16) -> tresult {
        kResultFalse
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        if size.is_null() {
            return kInvalidArgument;
        }
        let (w, h) = self.host.size();
        *size = ViewRect {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        kResultOk
    }

    unsafe fn onSize(&self, rect: *mut ViewRect) -> tresult {
        if rect.is_null() {
            return kInvalidArgument;
        }
        kResultOk
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        let frame: Option<ComPtr<IPlugFrame>> = ComRef::from_raw(frame).map(|f| f.to_com_ptr());
        self.host.set_frame(frame);
        kResultOk
    }

    unsafe fn canResize(&self) -> tresult {
        // the size follows the display scale only
        kResultFalse
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        if rect.is_null() {
            return kInvalidArgument;
        }
        let r = &mut *rect;
        let (w, h) = self.host.size();
        r.right = r.left + w;
        r.bottom = r.top + h;
        kResultOk
    }
}

#[cfg(windows)]
impl IPlugViewContentScaleSupportTrait for EditorView {
    unsafe fn setContentScaleFactor(
        &self,
        factor: IPlugViewContentScaleSupport_::ScaleFactor,
    ) -> tresult {
        if !factor.is_finite() || factor <= 0.0 {
            return kInvalidArgument;
        }
        self.host.set_dpi_scale(factor);
        kResultOk
    }
}
