use anyhow::{Context, Result, anyhow, ensure};
use std::{
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    process::{Child, Command},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_CANCELLED, ERROR_ELEVATION_REQUIRED, WAIT_OBJECT_0},
    System::{
        Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize},
        Threading::{GetProcessId, INFINITE, WaitForSingleObject},
    },
    UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
};

pub(in crate::native) enum GameProcess {
    Direct(Child),
    Elevated { handle: OwnedHandle, pid: u32 },
}

impl GameProcess {
    pub(in crate::native) fn id(&self) -> u32 {
        match self {
            Self::Direct(child) => child.id(),
            Self::Elevated { pid, .. } => *pid,
        }
    }

    pub(in crate::native) fn wait(&mut self) -> io::Result<()> {
        match self {
            Self::Direct(child) => child.wait().map(|_| ()),
            Self::Elevated { handle, .. } => {
                if unsafe { WaitForSingleObject(handle.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            }
        }
    }
}

fn needs_elevation(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED as i32)
}

pub(in crate::native) fn launch(game: &Path, mut direct: Command) -> Result<GameProcess> {
    match direct.spawn() {
        Ok(child) => Ok(GameProcess::Direct(child)),
        Err(error) if needs_elevation(&error) => {
            // ShellExecuteExW cannot apply Command's environment filtering. Do not
            // silently start with inherited overrides or a different connection.
            ensure!(
                ["DTNEXT_REMOTE_SERVER_ORIGIN_V1", "DTNEXT_PLUGIN_CONFIG"]
                    .iter().all(|name| std::env::var_os(name).is_none()),
                "游戏需要管理员权限，但当前存在客户端连接环境变量；请清除覆盖变量后再启动。"
            );
            elevated(game)
        }
        Err(error) => Err(error.into()),
    }
}

struct ComApartment;
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn elevated(game: &Path) -> Result<GameProcess> {
    let exe = game.join("Arknights.exe");
    ensure!(exe.is_absolute() && exe.is_file(), "找不到预期的 Arknights.exe。");
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let dir: Vec<u16> = game.as_os_str().encode_wide().chain([0]).collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain([0]).collect();
    let hr = unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    ensure!(hr >= 0, "无法初始化 Windows 游戏启动服务（0x{:08X}）。", hr as u32);
    let _apartment = ComApartment;

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpDirectory: dir.as_ptr(),
        nShow: 1, // SW_SHOWNORMAL
        ..Default::default()
    };
    eprintln!("DTNEXT-PHASE 游戏需要管理员权限，请在 Windows 提示中确认…");
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
            return Err(anyhow!("已取消 Windows 权限确认，未启动游戏。"));
        }
        return Err(error).context("Windows 未能以管理员权限启动游戏");
    }
    ensure!(!info.hProcess.is_null(), "Windows 未返回游戏进程句柄。");
    let handle = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
    let pid = unsafe { GetProcessId(handle.as_raw_handle()) };
    ensure!(pid != 0, "Windows 未返回游戏进程编号。");
    Ok(GameProcess::Elevated { handle, pid })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_win32_elevation_error_requests_uac() {
        assert!(needs_elevation(&io::Error::from_raw_os_error(ERROR_ELEVATION_REQUIRED as i32)));
        assert!(!needs_elevation(&io::Error::from_raw_os_error(ERROR_CANCELLED as i32)));
        assert!(!needs_elevation(&io::Error::from_raw_os_error(5)));
        assert!(!needs_elevation(&io::Error::from_raw_os_error(2)));
    }
}
