#![windows_subsystem = "windows"]

// This bootstrap must still work when the dynamic CRT
// cannot load. Do not acquire dependencies from PATH or the current directory.
use std::{
    env,
    ffi::{OsStr, c_void},
    fs,
    io::Read,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{self, Command},
    ptr,
};

const GUI: &str = env!("DTNEXT_GUI_PATH");

fn prefers_english(root: &Path) -> bool {
    let Ok(file) = fs::File::open(root.join("run/native-gpui/desktop.json")) else {
        return false;
    };
    // Only read the top-level locale line written by serde_json::to_vec_pretty.
    let mut prefs = String::new();
    file.metadata().is_ok_and(|meta| meta.len() <= 4096)
        && file.take(4096).read_to_string(&mut prefs).is_ok()
        && prefs
            .lines()
            .any(|line| line.trim_end_matches(',') == r#"  "locale": "en-US""#)
}

macro_rules! tr_format {
    ($english:expr, $zh:literal, $en:literal $(,)?) => {
        if $english { format!($en) } else { format!($zh) }
    };
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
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
    let title = wide(OsStr::new("DoctorateNext · Dock"));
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

fn update_command(root: &Path, worker: bool, english: bool) -> Result<Command, String> {
    let exe = root.join(if worker {
        ".desktop-update/worker.exe"
    } else {
        GUI
    });
    if !exe.is_file()
        || !exe
            .canonicalize()
            .is_ok_and(|p| root.canonicalize().is_ok_and(|r| p.starts_with(r)))
    {
        return Err(tr_format!(
            english,
            "升级工具缺失或目录指向外部，已停止操作。请保留原目录。",
            "The update tool is missing or points outside the installation folder. The update stopped. Keep the original folder."
        ));
    }
    let scratch = root.join("tmp/gpui-build");
    fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.current_dir(root).creation_flags(0x0800_0000).args([
        "--desktop-job",
        "desktop-update",
        "-Action",
    ]);
    for name in ["TMP", "TEMP", "TMPDIR"] {
        cmd.env(name, &scratch);
    }
    Ok(cmd)
}

fn begin_switch(root: &Path, english: bool) -> Result<bool, String> {
    let vault = root.join(".desktop-update");
    if !vault.join("pending.json").is_file() && !vault.join("switching.json").is_file() {
        // VK_SHIFT is sampled only at this user-initiated launch.
        if !vault.join("previous.json").is_file()
            || unsafe { GetAsyncKeyState(0x10) } >= 0
            || !message(
                &tr_format!(
                    english,
                    "退回上一个已核验的桌面程序？存档、插件配置和快捷键留在原位置。",
                    "Restore the last verified launcher? Saves, plugin settings and shortcuts will stay in place."
                ),
                true,
            )
        {
            return Ok(false);
        }
        let output = update_command(root, false, english)?
            .arg("recover")
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            let reason = String::from_utf8_lossy(&output.stderr);
            return Err(tr_format!(
                english,
                "未能准备回退：{reason}",
                "Could not prepare the rollback: {reason}"
            ));
        }
    }
    update_command(root, true, english)?
        .arg("apply")
        .arg("-LauncherPid")
        .arg(process::id().to_string())
        .spawn()
        .map_err(|e| {
            tr_format!(
                english,
                "无法启动切换工具，未改动版本：{e}",
                "Could not start the updater. The installed version is unchanged: {e}"
            )
        })?;
    Ok(true)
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
    let english = !check && prefers_english(root);
    if !check && begin_switch(root, english)? {
        return Ok(());
    }
    for file in env!("DTNEXT_SERVICE_PATHS").split('|').chain([
        GUI,
        "build-manifest.json",
        "SHA256SUMS.txt",
    ]) {
        if !root.join(file).is_file() {
            return Err(tr_format!(
                english,
                "桌面包缺少 {file}。\n请重新解压整个桌面包，保留原目录结构。",
                "The desktop package is missing {file}.\nExtract the entire package again, keeping the original folder structure."
            ));
        }
    }
    let system = system_dir().ok_or_else(|| {
        tr_format!(
            english,
            "未找到 Windows 系统目录。",
            "Windows system folder not found."
        )
    })?;
    for file in ["vcruntime140.dll", "msvcp140.dll"] {
        if !system.join(file).is_file() {
            if !check
                && message(
                    &tr_format!(
                        english,
                        "缺少 {file}。请安装 Microsoft Visual C++ x64 运行库后重试。\n打开微软官方下载页？",
                        "{file} is missing. Install the Microsoft Visual C++ x64 Redistributable and try again.\nOpen the official Microsoft download page?"
                    ),
                    true,
                )
            {
                let url = wide(OsStr::new(if english {
                    "https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist"
                } else {
                    "https://learn.microsoft.com/zh-cn/cpp/windows/latest-supported-vc-redist"
                }));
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
    fs::create_dir_all(&scratch).map_err(|e| {
        tr_format!(
            english,
            "无法写入桌面目录，请选择可写位置。\n{e}",
            "Cannot write to the launcher folder. Choose a writable location.\n{e}"
        )
    })?;
    let mut child = Command::new(root.join(GUI));
    child.current_dir(root).creation_flags(0x0800_0000);
    for key in ["TMP", "TEMP", "TMPDIR"] {
        child.env(key, &scratch);
    }
    child.spawn().map_err(|e| {
        tr_format!(
            english,
            "桌面启动失败。请检查系统图形组件与 Visual C++ x64 运行库。\n{e}",
            "The launcher could not start. Check the system graphics components and the Visual C++ x64 Redistributable.\n{e}"
        )
    })?;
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
