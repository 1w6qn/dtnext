use std::{collections::BTreeSet, path::Path, process::Command, sync::LazyLock};

use crate::version_stamp::sidecar_name;
use anyhow::{Result, bail, ensure};

// 启动器只随发行包构建，不注册为开发工具。
pub const LAUNCHER: &str = "DoctorateNext.exe";

pub const PROJECT_LICENSE_FILES: &[&str] = &["LICENSE", "NOTICE", "tools/apk-build/LICENSE"];

pub const GAMEPLAY_CATALOGS: &[&str] = &["data/rlv2.json", "data/drop.json"];

pub const RELEASE_MANIFEST: &str = "build-manifest.json";
pub const RELEASE_CHECKSUMS: &str = "SHA256SUMS.txt";
pub const DESKTOP_INVENTORY_FIELD: &str = "runtimeInventory";
pub const DESKTOP_INVENTORY_VERSION: u64 = 2;

// 清单 v2 的安装路径由已发布的更新器校验，与源码目录独立。
pub const DESKTOP_VENDOR_DIR: &str = "tools/gpui/vendor/proc-macro-error2";

pub fn release_static_files(include_gameplay: bool) -> impl Iterator<Item = &'static str> {
    PROJECT_LICENSE_FILES
        .iter()
        .chain(if include_gameplay { GAMEPLAY_CATALOGS } else { &[] })
        .copied()
}

pub fn desktop_static_files() -> impl Iterator<Item = (String, String)> {
    let licenses = ["LICENSE-APACHE", "LICENSE-MIT"].map(|name| {
        (
            format!("apps/launcher/vendor/proc-macro-error2/{name}"),
            format!("{DESKTOP_VENDOR_DIR}/{name}"),
        )
    });
    release_static_files(true)
        .map(|file| (file.to_owned(), file.to_owned()))
        .chain(licenses)
}

#[derive(Clone, Copy)]
pub enum DesktopBundle {
    Full,
    Management,
}

impl DesktopBundle {
    pub fn parse(platform: &str) -> Result<Self> {
        if platform == Self::Full.platform() {
            Ok(Self::Full)
        } else if platform == Self::Management.platform() {
            Ok(Self::Management)
        } else {
            bail!("需要同类型的 Windows 桌面包")
        }
    }

    pub const fn platform(self) -> &'static str {
        match self {
            Self::Full => "windows-x64-desktop",
            Self::Management => "windows-x64-management",
        }
    }

    pub fn entries(self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let service_only = matches!(self, Self::Management);
        tools()
            .filter(move |tool| tool.desktop && tool.in_core(service_only))
            .map(|tool| (tool.id, tool.windows_path()))
            .chain([
                ("gui", required("gui").windows_path()),
                ("launcher", LAUNCHER),
            ])
    }

    pub fn files(self) -> impl Iterator<Item = String> {
        desktop_static_files()
            .map(|(_, dest)| dest)
            .chain([RELEASE_MANIFEST.to_owned(), RELEASE_CHECKSUMS.to_owned()])
            .chain(
                self.entries()
                    .flat_map(|(_, file)| [file.to_owned(), sidecar_name(file)]),
            )
    }
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub id: &'static str,
    pub package: &'static str,
    pub windows: &'static Path,
    #[serde(default)]
    pub desktop: bool,
    #[serde(default)]
    pub service: bool,
    pub unix: Option<&'static str>,
    #[serde(default = "default_check_help")]
    pub check_help: bool,
    #[serde(rename = "desktopBuild")]
    pub build: Option<&'static str>,
}

fn default_check_help() -> bool {
    true
}

impl Tool {
    pub fn in_core(&self, service_only: bool) -> bool {
        self.id != "gui" && (!service_only || self.service)
    }

    pub fn runnable(&self) -> bool {
        self.windows.extension().is_some_and(|ext| ext == "exe")
    }

    pub fn windows_path(&self) -> &'static str {
        self.windows.to_str().unwrap()
    }

    pub fn name(&self) -> &'static str {
        self.windows.file_name().unwrap().to_str().unwrap()
    }

    pub fn bin(&self) -> &'static str {
        self.windows.file_stem().unwrap().to_str().unwrap()
    }
}

pub fn tools() -> impl Iterator<Item = Tool> {
    static CATALOG: LazyLock<Vec<Tool>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../catalog.json")).expect("工具清单格式错误")
    });
    CATALOG.iter().copied()
}

pub fn tool(id: &str) -> Option<Tool> {
    tools().find(|t| t.id == id)
}

pub fn required(id: &str) -> Tool {
    tool(id).unwrap_or_else(|| panic!("工具清单缺少 {id}"))
}

pub fn desktop_targets(cmd: &mut Command, group: &str) -> Result<()> {
    let mut packages = BTreeSet::new();
    for tool in tools().filter(|t| t.build == Some(group)) {
        if packages.insert(tool.package) {
            cmd.args(["-p", tool.package]);
        }
        if tool.name().ends_with(".dll") {
            cmd.arg("--lib");
        } else {
            cmd.args(["--bin", tool.bin()]);
        }
    }
    ensure!(!packages.is_empty(), "未知构建目标 {group}");
    Ok(())
}
