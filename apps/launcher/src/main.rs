#![cfg_attr(windows, windows_subsystem = "windows")]

macro_rules! tr_format {
    ($zh:literal, $en:literal $($args:tt)*) => {
        if $crate::window::is_english() {
            format!($en $($args)*)
        } else {
            format!($zh $($args)*)
        }
    };
}

mod backend;
mod library;
mod native;
mod service;
#[path = "../../../tools/xtask/src/shared/catalog.rs"]
pub mod tool_catalog;
#[path = "../../../tools/xtask/src/shared/toolchain.rs"]
mod toolchain;
#[path = "../../../tools/xtask/src/shared/version_stamp.rs"]
mod version_stamp;
mod window;

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};

fn main() -> Result<()> {
    window::apply_locale(dtnext_i18n::Locale::default());
    let result = match std::env::args_os().nth(1) {
        Some(arg) if arg == native::JOB => std::process::exit(native::entry()),
        Some(_) => Err(anyhow::anyhow!("桌面窗口不接受启动参数")),
        None => find_repo().and_then(window::open),
    };
    #[cfg(windows)]
    if let Err(error) = &result {
        show_startup_dialog(
            window::tr("DoctorateNext · Dock 启动失败"),
            &window::error_text(error),
            0x10,
        );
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
            && dir.join("apps/launcher/Cargo.toml").is_file()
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
