#![cfg_attr(windows, windows_subsystem = "windows")]

mod appearance;
mod native;
#[path = "../../xtask/src/shared/catalog.rs"]
pub mod tool_catalog;
#[path = "../../xtask/src/shared/toolchain.rs"]
mod toolchain;
mod window;
#[cfg(windows)]
mod window_motion;

// 后台工具仍由发行版启动器和 xtask 调用。窗口不再初始化资源、存档或服务。
#[allow(dead_code)]
mod assets;
#[allow(dead_code)]
mod backend;
#[allow(dead_code)]
mod catalog;
#[allow(dead_code)]
mod flows;
#[allow(dead_code)]
mod save_profiles;
#[allow(dead_code)]
mod service;
#[allow(dead_code)]
mod service_status;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};

fn main() -> Result<()> {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == native::JOB) {
        std::process::exit(native::entry());
    }
    ensure!(std::env::args_os().nth(1).is_none(), "桌面窗口不接受启动参数");
    let theme = find_repo().ok().map(|root| appearance::load(&root)).unwrap_or_default();
    let result = window::open(theme);
    #[cfg(windows)]
    if let Err(error) = &result {
        show_startup_dialog("DoctorateNext · 启动失败", &format!("{error:#}"), 0x10);
    }
    result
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
                matches!(info["platform"].as_str(), Some("windows-x64-desktop" | "windows-x64-management")),
                "这不是可用的 Windows 桌面包，请重新完整解压"
            );
            ensure!(dir.join("config/dtnext.toml").is_file(),
                "桌面包不完整，未找到服务配置，请完整解压后重试");
            return backend::local(&path_text(dir));
        }
        ensure!(!dir.join(crate::tool_catalog::LAUNCHER).is_file(),
            "发行包缺少 build-manifest.json，请修复当前版本");
        if dir.join("Cargo.toml").is_file() && dir.join("tools/gpui/Cargo.toml").is_file()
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
        fn MessageBoxW(
            owner: *mut c_void,
            text: *const u16,
            title: *const u16,
            flags: u32,
        ) -> i32;
    }
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // The strings remain alive for the synchronous dialog; no main window exists yet.
    unsafe { MessageBoxW(std::ptr::null_mut(), message.as_ptr(), title.as_ptr(), flags) };
}
