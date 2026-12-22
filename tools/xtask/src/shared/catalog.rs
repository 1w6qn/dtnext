use std::{collections::BTreeSet, path::Path, process::Command};

use anyhow::{Result, ensure};

// 启动器只随发行包构建，不注册为开发工具。
pub const LAUNCHER: &str = "DoctorateNext.exe";

pub const PROJECT_LICENSE_FILES: &[&str] = &["LICENSE", "NOTICE", "tools/apk-build/LICENSE"];

pub const DESKTOP_INVENTORY_FIELD: &str = "runtimeInventory";
pub const DESKTOP_INVENTORY_VERSION: u64 = 2;

const DESKTOP_RUNTIME_FILES: &[&str] = &[
    "data/rlv2.json",
    "data/drop.json",
    "tools/gpui/vendor/proc-macro-error2/LICENSE-APACHE",
    "tools/gpui/vendor/proc-macro-error2/LICENSE-MIT",
];

pub fn desktop_static_files() -> impl Iterator<Item = &'static str> {
    PROJECT_LICENSE_FILES.iter().chain(DESKTOP_RUNTIME_FILES).copied()
}

pub struct Tool {
    pub id: &'static str,
    pub package: &'static str,
    pub windows: &'static Path,
    pub desktop: bool,
    pub service: bool,
    pub unix: Option<&'static str>,
    pub check_help: bool,
    pub build: Option<&'static str>,
}

impl Tool {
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
    use std::sync::LazyLock;
    static CATALOG: LazyLock<Vec<serde_json::Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../catalog.json")).expect("工具清单格式错误")
    });
    CATALOG.iter().map(|row| Tool {
        id: row["id"].as_str().expect("缺少工具 ID"),
        package: row["package"].as_str().expect("缺少 Cargo 包名"),
        windows: Path::new(row["windows"].as_str().expect("缺少 Windows 产物路径")),
        desktop: row["desktop"] == true,
        service: row["service"] == true,
        unix: row["unix"].as_str(),
        check_help: row["checkHelp"] != false,
        build: row["desktopBuild"].as_str(),
    })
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
