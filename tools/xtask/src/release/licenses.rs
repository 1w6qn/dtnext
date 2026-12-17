use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write, fs};

pub(super) fn write(offline: bool) -> Result<()> {
    let mut packages = BTreeMap::new();
    for (label, target, manifest) in [
        ("Windows", "x86_64-pc-windows-gnu", "Cargo.toml"),
        ("Linux", "x86_64-unknown-linux-gnu", "Cargo.toml"),
        ("GPUI", "x86_64-pc-windows-msvc", "tools/gpui/Cargo.toml"),
    ] {
        let mut cmd = crate::cargo()?;
        cmd.args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--manifest-path",
            manifest,
            "--filter-platform",
            target,
        ]);
        if offline {
            cmd.arg("--offline");
        }
        let output = cmd.output()?;
        ensure!(
            output.status.success(),
            "读取 {label} 依赖失败，{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: Value = serde_json::from_slice(&output.stdout)?;
        for pkg in metadata["packages"]
            .as_array()
            .context("Cargo 未返回依赖清单")?
        {
            let name = pkg["name"].as_str().context("缺少包名")?;
            if pkg["source"].is_null() && name != "proc-macro-error2" {
                continue;
            }
            let version = pkg["version"].as_str().context("缺少包版本")?;
            let key = format!("{name}/{version}");
            let license = pkg["license"]
                .as_str()
                .filter(|s| !s.is_empty())
                .with_context(|| format!("缺少许可声明 {key}"))?;
            let entry = packages
                .entry(key)
                .or_insert_with(|| (license.to_owned(), Vec::new()));
            ensure!(entry.0 == license, "{name} {version} 的许可声明不一致");
            entry.1.push(label);
        }
    }
    let mut text = String::from(
        "# 第三方组件与许可\n\n本表按两个 Cargo.lock 和默认功能列出 x86_64 依赖，包含间接依赖、构建工具和开发依赖。Windows 与 Linux 指主工作区的 GNU 目标，GPUI 指桌面端的 Windows MSVC 目标。单个发行包只使用其中一部分。\n\n组件链接指向对应版本的 crates.io 页面。许可表达式沿用上游声明，版权和许可全文见各版本源码。GPUI 使用本地修补的 proc-macro-error2 2.0.1，将 proc_macro 公开以修复重导出兼容性问题。桌面包附带补丁说明及 MIT、Apache-2.0 许可原文。\n\n更新依赖后在仓库根目录运行 `cargo xtask release third-party` 重新生成。\n\n| 组件与版本 | 上游许可 | 目标 |\n| --- | --- | --- |\n",
    );
    for (key, (license, targets)) in packages {
        writeln!(
            text,
            "| [{}](https://crates.io/crates/{key}) | `{license}` | {} |",
            key.replace('/', " "),
            targets.join("、")
        )?;
    }
    fs::write("THIRD_PARTY.md", text)?;
    Ok(())
}
