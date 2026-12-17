//! Local DWM preview and window-scoped Win32 messages. No framebuffer or hook is installed.
use anyhow::{Result, bail, ensure};
use std::{
    ffi::c_void,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
};
type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl Rect {
    pub fn width(self) -> i32 {
        self.right - self.left
    }
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
    pub fn fit(self, w: i32, h: i32) -> Option<Self> {
        if self.width() <= 0 || self.height() <= 0 || w <= 0 || h <= 0 {
            return None;
        }
        let scale =
            (f64::from(self.width()) / f64::from(w)).min(f64::from(self.height()) / f64::from(h));
        let dw = (f64::from(w) * scale).floor().max(1.) as i32;
        let dh = (f64::from(h) * scale).floor().max(1.) as i32;
        let left = self.left + (self.width() - dw) / 2;
        let top = self.top + (self.height() - dh) / 2;
        Some(Self {
            left,
            top,
            right: left + dw,
            bottom: top + dh,
        })
    }
    pub fn map(self, x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32)> {
        if x < self.left || y < self.top || x >= self.right || y >= self.bottom || w <= 0 || h <= 0
        {
            return None;
        }
        Some((
            ((i64::from(x - self.left) * i64::from(w)) / i64::from(self.width())) as i32,
            ((i64::from(y - self.top) * i64::from(h)) / i64::from(self.height())) as i32,
        ))
    }
}

#[repr(C)]
struct ThumbnailProperties {
    flags: u32,
    dest: Rect,
    source: Rect,
    opacity: u8,
    visible: i32,
    client_only: i32,
}
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmRegisterThumbnail(destination: Handle, source: Handle, thumbnail: *mut Handle) -> i32;
    fn DwmUnregisterThumbnail(thumbnail: Handle) -> i32;
    fn DwmUpdateThumbnailProperties(thumbnail: Handle, props: *const ThumbnailProperties) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        name: *mut u16,
        length: *mut u32,
    ) -> i32;
    fn WaitForSingleObject(object: Handle, millis: u32) -> u32;
}
#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Handle, isize) -> i32, param: isize) -> i32;
    fn IsWindowVisible(window: Handle) -> i32;
    fn SetForegroundWindow(window: Handle) -> i32;
    fn ShowWindowAsync(window: Handle, command: i32) -> i32;
    fn IsIconic(window: Handle) -> i32;
    fn GetWindow(window: Handle, command: u32) -> Handle;
    fn GetWindowThreadProcessId(window: Handle, pid: *mut u32) -> u32;
    fn GetClassNameW(window: Handle, name: *mut u16, length: i32) -> i32;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn ClientToScreen(window: Handle, point: *mut Point) -> i32;
    fn PostMessageW(window: Handle, message: u32, w: usize, l: isize) -> i32;
    fn MapVirtualKeyW(key: u32, mode: u32) -> u32;
}
fn owner_pid(hwnd: Handle) -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}
fn client_rect(hwnd: Handle) -> Option<Rect> {
    let mut rect = Rect::default();
    (unsafe { GetClientRect(hwnd, &mut rect) } != 0 && rect.width() > 0 && rect.height() > 0)
        .then_some(rect)
}
pub(super) struct Target {
    window: Handle,
    process: OwnedHandle,
    pid: u32,
}
impl Target {
    pub fn attach(pid: u32, expected: &Path) -> Result<Self> {
        let raw = unsafe { OpenProcess(0x100000 | 0x1000, 0, pid) };
        ensure!(!raw.is_null(), "无法验证客户端进程，请重新检测");
        // The handle pins the process identity and closes on every exit.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut name = vec![0u16; 32768];
        let mut count = name.len() as u32;
        ensure!(
            unsafe { QueryFullProcessImageNameW(raw, 0, name.as_mut_ptr(), &mut count) } != 0,
            "无法读取客户端可执行文件"
        );
        let path = String::from_utf16(&name[..count as usize])?;
        let canonical = std::fs::canonicalize(&path)?;
        let expected = std::fs::canonicalize(expected)?;
        ensure!(
            canonical
                .to_string_lossy()
                .eq_ignore_ascii_case(&expected.to_string_lossy()),
            "客户端已更换，未连接；请重新检测"
        );
        let mut candidates = Candidates {
            pid,
            best: None,
            multiple: false,
            score: 0,
        };
        unsafe {
            EnumWindows(find_window, std::ptr::from_mut(&mut candidates) as isize);
        }
        ensure!(
            !candidates.multiple,
            "发现多个游戏窗口，请只保留要预览的窗口"
        );
        let Some(window) = candidates.best else {
            bail!("没有找到游戏窗口，请等待客户端就绪");
        };
        let target = Self {
            window,
            process,
            pid,
        };
        ensure!(target.alive(), "客户端已退出，请重新检测");
        Ok(target)
    }
    // Explicit "返回游戏" only. No synthetic clicks, focus-stealing fallback or other windows.
    pub(super) fn activate(&self) -> Result<()> {
        ensure!(self.alive(), "原游戏窗口已关闭");
        unsafe {
            if IsIconic(self.window) != 0 { ShowWindowAsync(self.window, 9); }
            ensure!(self.alive() && SetForegroundWindow(self.window) != 0, "系统暂未允许切换窗口");
        }
        Ok(())
    }

    pub fn alive(&self) -> bool {
        // WAIT_TIMEOUT means this exact process is still running. On unknown/invalid handles, fail closed.
        (unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == 258 })
            && owner_pid(self.window) == self.pid
    }
    pub fn size(&self) -> Option<(i32, i32)> {
        if !self.alive()
            || unsafe { IsIconic(self.window) != 0 || IsWindowVisible(self.window) == 0 }
        {
            return None;
        }
        let rect = client_rect(self.window)?;
        (rect.width() <= 32767 && rect.height() <= 32767).then_some((rect.width(), rect.height()))
    }
    // A bounded set of native input messages, always to the verified HWND.
    fn post(&self, message: u32, w: usize, l: isize) -> bool {
        self.alive() && unsafe { PostMessageW(self.window, message, w, l) != 0 }
    }
    pub fn mouse(&self, message: u32, modifiers: u16, xy: (i32, i32)) -> bool {
        self.post(message, usize::from(modifiers), packed(xy))
    }
    pub fn wheel(&self, amount: i16, buttons: u16, (x, y): (i32, i32)) -> bool {
        let mut p = Point { x, y };
        if !self.alive() || unsafe { ClientToScreen(self.window, &mut p) } == 0 {
            return false;
        }
        self.post(
            0x20A,
            ((amount as u16 as usize) << 16) | usize::from(buttons),
            packed((p.x, p.y)),
        )
    }
    pub fn key(&self, key: u32, down: bool, repeat: bool) -> bool {
        let scan = unsafe { MapVirtualKeyW(key, 4) };
        let extended = (scan >> 8) != 0;
        let data = 1
            | ((scan & 0xff) << 16)
            | (u32::from(extended) << 24)
            | (u32::from(repeat || !down) << 30)
            | (u32::from(!down) << 31);
        self.post(
            if down { 0x100 } else { 0x101 },
            key as usize,
            data as isize,
        )
    }
}
fn packed((x, y): (i32, i32)) -> isize {
    (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize
}
struct Candidates {
    pid: u32,
    best: Option<Handle>,
    multiple: bool,
    score: u8,
}
unsafe extern "system" fn find_window(hwnd: Handle, data: isize) -> i32 {
    let rows = unsafe { &mut *(data as *mut Candidates) };
    if owner_pid(hwnd) != rows.pid
        || unsafe { IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, 4).is_null() }
        || client_rect(hwnd).is_none()
    {
        return 1;
    }
    let mut class = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    let score = if n > 0
        && String::from_utf16_lossy(&class[..n as usize]).eq_ignore_ascii_case("UnityWndClass")
    {
        2
    } else {
        1
    };
    if score > rows.score {
        rows.best = Some(hwnd);
        rows.score = score;
        rows.multiple = false;
    } else if score == rows.score {
        rows.multiple = true;
    }
    1
}

pub(super) struct Thumbnail(Handle, Option<Rect>);
impl Thumbnail {
    pub fn new(destination: Handle, target: &Target) -> Result<Self> {
        ensure!(
            target.alive() && owner_pid(destination) == std::process::id(),
            "预览窗口不可用"
        );
        let mut result = std::ptr::null_mut();
        let status = unsafe { DwmRegisterThumbnail(destination, target.window, &mut result) };
        ensure!(
            status >= 0 && !result.is_null(),
            "Windows 无法预览游戏窗口（0x{:08X}）",
            status as u32
        );
        Ok(Self(result, None))
    }
    pub fn update(&mut self, rect: Option<Rect>) -> bool {
        if self.1 == rect {
            return true;
        }
        let props = ThumbnailProperties {
            flags: 0x01 | 0x04 | 0x08 | 0x10,
            dest: rect.unwrap_or_default(),
            source: Rect::default(),
            opacity: 255,
            visible: i32::from(rect.is_some()),
            client_only: 1,
        };
        if unsafe { DwmUpdateThumbnailProperties(self.0, &props) } < 0 {
            return false;
        }
        self.1 = rect;
        true
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.0);
        }
    }
}
