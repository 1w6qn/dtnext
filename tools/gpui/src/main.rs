#![cfg_attr(windows, windows_subsystem = "windows")]

mod appearance;
mod backend;
mod library;
mod native;
mod service;
#[path = "../../xtask/src/shared/catalog.rs"]
pub mod tool_catalog;
#[path = "../../xtask/src/shared/toolchain.rs"]
mod toolchain;
#[path = "../../xtask/src/shared/version_stamp.rs"]
mod version_stamp;
mod web_portal_host;
mod window;
#[cfg(windows)]
mod window_motion {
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
        pending_move: Cell<Option<(usize, isize)>>,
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
                        drag.pending_move.set(Some((wparam, lparam)));
                        return 0;
                    }
                    drag.monitor.set(monitor);
                    drag.pending_move.set(None);
                }
                WM_SIZE | WM_DPICHANGED | WM_DISPLAYCHANGE | WM_EXITSIZEMOVE => {
                    if msg == WM_EXITSIZEMOVE {
                        drag.active.set(false);
                    }
                    if let Some((move_wparam, move_lparam)) = drag.pending_move.take() {
                        DefSubclassProc(hwnd, WM_MOVE, move_wparam, move_lparam);
                    }
                }
                _ => {}
            }
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
    }
}

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};

fn main() -> Result<()> {
    let result = match std::env::args_os().nth(1) {
        Some(arg) if arg == native::JOB => std::process::exit(native::entry()),
        Some(arg) if arg == web_portal_host::JOB => web_portal_host::entry(),
        Some(_) => Err(anyhow::anyhow!("桌面窗口不接受启动参数")),
        None => find_repo().and_then(window::open),
    };
    #[cfg(windows)]
    if let Err(error) = &result {
        show_startup_dialog("DoctorateNext · 启动失败", &format!("{error:#}"), 0x10);
    }
    result
}

fn job(repo: &Path, op: &str, args: &[&str]) -> Result<serde_json::Value> {
    let output = backend::command(&std::env::current_exe()?, repo)
        .args([native::JOB, op])
        .args(args)
        .output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("DTNEXT-ERROR "));
        anyhow::bail!("{}", message.unwrap_or("桌面任务未正常完成"));
    }
    dtnext_json::from_slice(&output.stdout).context("桌面任务未返回有效结果")
}

fn path_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

fn history_key(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn find_repo() -> Result<PathBuf> {
    // 只从本进程定位。快捷方式或旧版工作目录不是配置 / 存档的可信来源。
    let executable = std::env::current_exe()?;
    for dir in executable.ancestors().skip(1) {
        let manifest = dir.join("build-manifest.json");
        if manifest.try_exists().context("无法访问桌面清单")? {
            let info = backend::read_json(&manifest, 1024 * 1024)
                .context("桌面清单损坏，请从完整安装包修复")?;
            ensure!(info["schema"] == 1, "桌面清单版本不受支持");
            ensure!(
                matches!(
                    info["platform"].as_str(),
                    Some("windows-x64-desktop" | "windows-x64-management")
                ),
                "这不是可用的 Windows 桌面包，请重新完整解压"
            );
            ensure!(
                dir.join("data/rlv2.json").is_file(),
                "桌面包不完整，未找到集成战略数据，请完整解压后重试"
            );
            ensure!(
                dir.join("data/drop.json").is_file(),
                "桌面包不完整，未找到掉落数据，请完整解压后重试"
            );
            return backend::local(&path_text(dir));
        }
        ensure!(
            !dir.join(crate::tool_catalog::LAUNCHER).is_file(),
            "发行包缺少 build-manifest.json，请修复当前版本"
        );
        if dir.join("Cargo.toml").is_file()
            && dir.join("tools/gpui/Cargo.toml").is_file()
            && dir.join("start-gui.vbs").is_file()
        {
            return backend::local(&path_text(dir));
        }
    }
    anyhow::bail!("请完整解压 Windows 桌面包，或从开发仓库运行 cargo xtask run gui")
}

#[cfg(windows)]
fn show_startup_dialog(title: &str, message: &str, flags: u32) {
    use std::ffi::c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, flags: u32) -> i32;
    }
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // The strings remain alive for the synchronous dialog; no main window exists yet.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            flags,
        )
    };
}
