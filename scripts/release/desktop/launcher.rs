#![windows_subsystem = "windows"]

// This bootstrap must still work when the scripting engine or dynamic CRT
// cannot load. Do not acquire dependencies from PATH or the current directory.
use std::{
    env,
    ffi::{OsStr, c_void},
    fs,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::PathBuf,
    process::{self, Command},
    ptr,
};

const GUI: &str = "target/gpui/x86_64-pc-windows-msvc/debug/dtnext-gpui.exe";
const ENGINE: &str = "runtime/pwsh/pwsh.exe";
const VC_HELP: &str = "https://learn.microsoft.com/zh-cn/cpp/windows/latest-supported-vc-redist";

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(owner: *mut c_void, message: *const u16, title: *const u16, style: u32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, len: u32) -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        owner: *mut c_void,
        verb: *const u16,
        path: *const u16,
        args: *const u16,
        cwd: *const u16,
        show: i32,
    ) -> isize;
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn message(text: &str, confirm: bool) -> bool {
    let message = wide(OsStr::new(text));
    let title = wide(OsStr::new("DoctorateNext"));
    // The NUL-terminated buffers outlive this synchronous dialog.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            if confirm { 0x34 } else { 0x10 },
        ) == 6
    }
}

fn system_dir() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut buf = [0u16; 1024];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (len > 0 && len < buf.len()).then(|| std::ffi::OsString::from_wide(&buf[..len]).into())
}

fn start(check: bool) -> Result<(), String> {
    let path = env::current_exe().map_err(|e| e.to_string())?;
    let root = path.parent().ok_or("无法定位桌面程序。")?;
    let volume = root.ancestors().last().ok_or("无法定位磁盘。")?;
    if !matches!(
        unsafe { GetDriveTypeW(wide(volume.as_os_str()).as_ptr()) },
        2 | 3 | 6
    ) {
        return Err("请将整包解压到本机可写磁盘，不要从网络共享或压缩包内启动。".into());
    }
    for file in [
        GUI,
        ENGINE,
        "runtime/pwsh/pwsh.dll",
        "runtime/pwsh/hostfxr.dll",
        "target/debug/dtnext.exe",
        "target/debug/data-package.exe",
        "scripts/gpui/save-overview.ps1",
        "scripts/lib/desktop/volume.ps1",
        "build-manifest.json",
        "SHA256SUMS.txt",
    ] {
        if !root.join(file).is_file() {
            return Err(format!(
                "桌面包缺少 {file}。\n请重新解压整个桌面包，保留原目录结构。"
            ));
        }
    }
    let system = system_dir().ok_or("未找到 Windows 系统目录。")?;
    for file in ["vcruntime140.dll", "msvcp140.dll"] {
        if !system.join(file).is_file() {
            if !check
                && message(
                    &format!(
                        "缺少 {file}。请安装 Microsoft Visual C++ x64 运行库后重试。\n打开微软官方下载页？"
                    ),
                    true,
                )
            {
                let url = wide(OsStr::new(VC_HELP));
                unsafe {
                    ShellExecuteW(
                        ptr::null_mut(),
                        ptr::null(),
                        url.as_ptr(),
                        ptr::null(),
                        ptr::null(),
                        1,
                    );
                }
            }
            process::exit(2);
        }
    }
    if check {
        return Ok(());
    }
    let scratch = root.join("tmp/gpui-build");
    fs::create_dir_all(&scratch).map_err(|e| format!("无法写入桌面目录，请选择可写位置。\n{e}"))?;
    let mut child = Command::new(root.join(GUI));
    child.current_dir(root).creation_flags(0x0800_0000);
    for key in ["TMP", "TEMP", "TMPDIR"] {
        child.env(key, &scratch);
    }
    child
        .spawn()
        .map_err(|e| format!("桌面启动失败。请检查系统图形组件与 Visual C++ x64 运行库。\n{e}"))?;
    Ok(())
}

fn main() {
    let check = env::args_os().nth(1).as_deref() == Some(OsStr::new("--check"));
    if let Err(e) = start(check) {
        if !check {
            message(&e, false);
        }
        process::exit(1);
    }
}
