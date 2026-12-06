//! Reuse the last composed frame during native, same-monitor title-bar drags.
use std::{cell::Cell, ffi::c_void};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

type Hwnd = *mut c_void;
type Subclass = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;
const ID: usize = 1;
const WM_MOVE: u32 = 0x0003;
const WM_SIZE: u32 = 0x0005;
const WM_DISPLAYCHANGE: u32 = 0x007e;
const WM_NCDESTROY: u32 = 0x0082;
const WM_ENTERSIZEMOVE: u32 = 0x0231;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const WM_DPICHANGED: u32 = 0x02e0;
const MONITOR_DEFAULTTONEAREST: u32 = 2;

#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(hwnd: Hwnd, proc: Subclass, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(hwnd: Hwnd, proc: Subclass, id: usize) -> i32;
    fn DefSubclassProc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> *mut c_void;
}

#[derive(Default)]
struct Drag {
    active: Cell<bool>,
    monitor: Cell<*mut c_void>,
    pending: Cell<Option<(usize, isize)>>,
}

pub(crate) fn install(window: &gpui::Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as Hwnd;
    let state = Box::into_raw(Box::<Drag>::default());
    // GPUI owns this live HWND on the current UI thread; the subclass owns the box until NCDESTROY.
    unsafe {
        if SetWindowSubclass(hwnd, message, ID, state as usize) == 0 {
            drop(Box::from_raw(state));
        }
    }
}

unsafe extern "system" fn message(
    hwnd: Hwnd,
    msg: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    data: usize,
) -> isize {
    let state = data as *mut Drag;
    // The installed callback and the HWND run on the same UI thread.
    unsafe {
        let drag = &*state;
        match msg {
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, message, id);
                drop(Box::from_raw(state));
            }
            WM_ENTERSIZEMOVE => {
                drag.monitor
                    .set(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
                drag.active.set(true);
            }
            WM_MOVE if drag.active.get() => {
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if !monitor.is_null() && monitor == drag.monitor.get() {
                    // GPUI 0.2.2 marks the entire scene dirty on WM_MOVE even when its
                    // size and scale are unchanged. Windows already moves the surface.
                    drag.pending.set(Some((wparam, lparam)));
                    return 0;
                }
                drag.monitor.set(monitor);
                drag.pending.set(None); // the new position supersedes the old pending position
            }
            WM_SIZE | WM_DPICHANGED | WM_DISPLAYCHANGE | WM_EXITSIZEMOVE => {
                if msg == WM_EXITSIZEMOVE {
                    drag.active.set(false);
                }
                // Publish the final position, or publish before GPUI handles a real size/DPI change.
                if let Some((w, l)) = drag.pending.take() {
                    DefSubclassProc(hwnd, WM_MOVE, w, l);
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}
