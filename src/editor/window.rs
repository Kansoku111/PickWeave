//! The Win32 side of the editor.
//!
//! Calls into the host (a resize, a parameter edit) can come straight back into this window,
//! so the state sits in a "RefCell" that every entry point only *tries* to borrow.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use vst3::{ComPtr, Steinberg::*};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::paint::Painter;
use super::ui::{Cursor, Ui, BASE_H, BASE_W};
use crate::shared::Shared;

const TIMER: usize = 1;
const FRAME_MS: u32 = 33;
const WM_MOUSELEAVE: u32 = 0x02A3;

static REGISTERED: AtomicBool = AtomicBool::new(false);

fn class_name() -> Vec<u16> {
    // unique per loaded copy of the module
    format!("{}Editor_{:x}", crate::TITLE, wndproc as *const () as usize)
        .encode_utf16()
        .chain([0])
        .collect()
}

unsafe fn module() -> HINSTANCE {
    let mut h: HMODULE = null_mut();
    GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        wndproc as *const u16,
        &mut h,
    );
    h
}

unsafe fn register() {
    if REGISTERED.swap(true, Ordering::AcqRel) {
        return;
    }
    let name = class_name();
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.style = CS_DBLCLKS;
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = module();
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.lpszClassName = name.as_ptr();
    RegisterClassW(&wc);
}

/// Called from ExitDll, after every window is gone.
pub fn unregister_window_class() {
    if REGISTERED.swap(false, Ordering::AcqRel) {
        unsafe {
            let name = class_name();
            UnregisterClassW(name.as_ptr(), module());
        }
    }
}

/// Everything one view owns.  UI thread only.
pub struct Host {
    ui: RefCell<Ui>,
    painter: RefCell<Painter>,
    hwnd: Cell<HWND>,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    view: Cell<*mut IPlugView>,
    last_tick: Cell<Option<Instant>>,
}

impl Host {
    pub fn new(shared: Arc<Shared>) -> Host {
        Host {
            ui: RefCell::new(Ui::new(shared)),
            painter: RefCell::new(Painter::default()),
            hwnd: Cell::new(null_mut()),
            frame: RefCell::new(None),
            view: Cell::new(null_mut()),
            last_tick: Cell::new(None),
        }
    }

    pub fn set_view(&self, view: *mut IPlugView) {
        self.view.set(view);
    }

    pub fn set_frame(&self, frame: Option<ComPtr<IPlugFrame>>) {
        // the old one is released after the borrow ends
        let old = self.frame.replace(frame);
        drop(old);
    }

    pub fn size(&self) -> (i32, i32) {
        self.ui
            .try_borrow()
            .map_or((BASE_W as i32, BASE_H as i32), |ui| {
                let (w, h) = ui.pixel_size();
                (w as i32, h as i32)
            })
    }

    pub fn open(this: &Rc<Host>, parent: *mut c_void) -> bool {
        this.close();
        unsafe {
            register();
            let (w, h) = this.size();
            let name = class_name();
            let hwnd = CreateWindowExW(
                0,
                name.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                w,
                h,
                parent as HWND,
                null_mut(),
                module(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return false;
            }
            // the window keeps one reference until "close"
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(this.clone()) as isize);
            this.hwnd.set(hwnd);
            this.last_tick.set(Some(Instant::now()));
            // the first picture is there before the window is first painted
            if let (Ok(mut ui), Ok(mut painter)) =
                (this.ui.try_borrow_mut(), this.painter.try_borrow_mut())
            {
                ui.begin_metering();
                painter.paint(&ui);
            }
            SetTimer(hwnd, TIMER, FRAME_MS, None);
        }
        true
    }

    pub fn close(&self) {
        let hwnd = self.hwnd.replace(null_mut());
        if hwnd.is_null() {
            return;
        }
        if let Ok(mut ui) = self.ui.try_borrow_mut() {
            ui.finish();
        }
        unsafe {
            KillTimer(hwnd, TIMER);
            let data = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *const Host;
            DestroyWindow(hwnd);
            if !data.is_null() {
                drop(Rc::from_raw(data));
            }
        }
    }

    fn act(&self, event: impl FnOnce(&mut Ui)) {
        if let Ok(mut ui) = self.ui.try_borrow_mut() {
            event(&mut ui);
        }
    }

    /// Our size changed: ask the host for the room.
    fn apply_size(&self) {
        let (w, h) = self.size();
        let frame = self.frame.borrow().clone();
        let view = self.view.get();
        if let (Some(frame), false) = (frame, view.is_null()) {
            let mut rect = ViewRect {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            };
            unsafe { frame.resizeView(view, &mut rect) };
        }
        let hwnd = self.hwnd.get();
        if !hwnd.is_null() {
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    w,
                    h,
                    SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
                );
                self.redraw();
            }
        }
    }

    pub fn set_dpi_scale(&self, factor: f32) {
        let changed = match self.ui.try_borrow_mut() {
            Ok(mut ui) => {
                let before = ui.pixel_size();
                ui.set_dpi_scale(factor);
                ui.pixel_size() != before
            }
            Err(_) => false,
        };
        if changed && !self.hwnd.get().is_null() {
            self.apply_size();
        }
    }

    /// A wheel turn that the host passed on, at the last known pointer position.
    pub fn host_wheel(this: &Rc<Host>, notches: f32) -> bool {
        if this.hwnd.get().is_null() {
            return false;
        }
        this.act(|ui| {
            let (x, y) = ui.pointer;
            ui.wheel(x, y, notches, shift());
        });
        true
    }

    /// Bring the picture up to date and invalidate what changed.  Windows then copies only
    /// those areas, whatever "on_paint" hands it.
    unsafe fn redraw(&self) {
        let hwnd = self.hwnd.get();
        let (Ok(ui), Ok(mut painter)) = (self.ui.try_borrow(), self.painter.try_borrow_mut())
        else {
            return;
        };
        for d in painter.paint(&ui) {
            let r = RECT {
                left: d.x,
                top: d.y,
                right: d.x + d.w,
                bottom: d.y + d.h,
            };
            InvalidateRect(hwnd, &r, 0);
        }
    }

    unsafe fn on_paint(&self, hwnd: HWND) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        // always begin and end, or Windows would ask again at once
        let dc = BeginPaint(hwnd, &mut ps);
        if let Ok(painter) = self.painter.try_borrow() {
            let picture = painter.picture();
            let (w, h) = (picture.width(), picture.height());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w as i32;
            info.bmiHeader.biHeight = -(h as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            SetDIBitsToDevice(
                dc,
                0,
                0,
                w,
                h,
                0,
                0,
                0,
                h,
                picture.data().as_ptr() as *const c_void,
                &info,
                DIB_RGB_COLORS,
            );
        }
        EndPaint(hwnd, &ps);
    }

    unsafe fn message(&self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let logical = |x: i32, y: i32| -> Option<(f32, f32)> {
            let s = self.ui.try_borrow().ok()?.scale();
            Some((x as f32 / s, y as f32 / s))
        };
        let at = |l: LPARAM| {
            logical(
                (l & 0xFFFF) as u16 as i16 as i32,
                ((l >> 16) & 0xFFFF) as u16 as i16 as i32,
            )
        };
        match msg {
            WM_SHOWWINDOW if wp == 0 => self.last_tick.set(None),
            WM_TIMER => {
                if IsWindowVisible(hwnd) != 0 {
                    let now = Instant::now();
                    if let Some(previous) = self.last_tick.replace(Some(now)) {
                        let seconds = (now - previous).as_secs_f32().clamp(0.0, 0.2);
                        self.act(|ui| ui.tick(seconds));
                    } else {
                        self.act(Ui::begin_metering);
                    }
                    self.redraw();
                } else {
                    self.last_tick.set(None);
                }
            }
            WM_PAINT => {
                if self.last_tick.get().is_none() && IsWindowVisible(hwnd) != 0 {
                    self.last_tick.set(Some(Instant::now()));
                    self.act(Ui::begin_metering);
                    self.redraw();
                }
                self.on_paint(hwnd);
            }
            WM_ERASEBKGND => return Some(1),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(hwnd);
                let (x, y) = at(lp)?;
                self.act(|ui| {
                    ui.mouse_move(x, y, shift());
                    if msg == WM_LBUTTONDBLCLK {
                        ui.double_click(x, y);
                    } else {
                        ui.mouse_down(x, y);
                    }
                });
                self.redraw();
            }
            WM_MOUSEMOVE => {
                let (x, y) = at(lp)?;
                self.act(|ui| ui.mouse_move(x, y, shift()));
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
                self.redraw();
            }
            WM_MOUSELEAVE => self.act(Ui::leave),
            WM_LBUTTONUP => {
                let (x, y) = at(lp)?;
                self.act(|ui| {
                    ui.mouse_move(x, y, shift());
                    ui.mouse_up();
                });
                ReleaseCapture();
                self.redraw();
            }
            WM_CAPTURECHANGED => self.act(Ui::cancel_drag),
            WM_MOUSEWHEEL => {
                let notches = ((wp >> 16) & 0xFFFF) as u16 as i16 as f32 / 120.0;
                // the wheel comes with screen coordinates
                let mut p = POINT {
                    x: (lp & 0xFFFF) as u16 as i16 as i32,
                    y: ((lp >> 16) & 0xFFFF) as u16 as i16 as i32,
                };
                ScreenToClient(hwnd, &mut p);
                let (x, y) = logical(p.x, p.y)?;
                self.act(|ui| ui.wheel(x, y, notches, shift()));
                self.redraw();
            }
            WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT && wp as HWND == hwnd => {
                let shape = match self.ui.try_borrow().ok()?.cursor() {
                    Cursor::Arrow => IDC_ARROW,
                    Cursor::Hand => IDC_HAND,
                    Cursor::UpDown => IDC_SIZENS,
                };
                SetCursor(LoadCursorW(null_mut(), shape));
                return Some(1);
            }
            _ => return None,
        }
        Some(0)
    }
}

fn shift() -> bool {
    unsafe { (GetKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Host;
    if data.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // a reference of our own: the host may close the view while we are inside one of its calls
    Rc::increment_strong_count(data);
    let host = Rc::from_raw(data);
    // a panic must not travel into the host
    match catch_unwind(AssertUnwindSafe(|| host.message(hwnd, msg, wp, lp))) {
        Ok(Some(result)) => result,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
