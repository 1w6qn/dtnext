use super::{Build, Platform};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    env, fs,
    process::{Command, Stdio},
};

impl Build<'_> {
    fn command(&self, program: &str) -> Result<Command> {
        let tmp = self.scratch.path();
        let mut cmd = self.rust_command(program)?;
        cmd.env("TMP", tmp).env("TEMP", tmp).env("TMPDIR", tmp);
        if self.offline {
            cmd.env("CARGO_NET_OFFLINE", "true");
        }
        Ok(cmd)
    }

    fn rust_command(&self, program: &str) -> Result<Command> {
        if !self.installed {
            // cargo xtask 的 PATH 可能优先命中工具链内的 cargo，只有 rustup 代理接受 +toolchain。
            let mut cmd = Command::new("rustup");
            cmd.args(["run", self.toolchain, program])
                .env_remove("RUSTC");
            return Ok(cmd);
        }
        if !cfg!(windows) {
            let mut cmd = Command::new(program);
            cmd.env_remove("RUSTC");
            return Ok(cmd);
        }
        let repo = &self.repo;
        if self.platform != Platform::Gpui {
            let workspace = crate::Workspace::discover(repo);
            let exe = workspace.cargo.with_file_name(format!("{program}.exe"));
            let mut cmd = Command::new(exe);
            workspace.configure(&mut cmd)?;
            return Ok(cmd);
        }
        let bin = crate::gui::toolchain();
        let exe = bin.join(format!("{program}.exe"));
        ensure!(exe.is_file(), "缺少本机工具链文件 {}", exe.display());
        let mut cmd = Command::new(exe);
        let path = env::var_os("PATH").unwrap_or_default();
        cmd.env("CARGO_HOME", repo.join("tmp/rust/cargo"))
            .env("RUSTC", bin.join("rustc.exe"))
            .env(
                "PATH",
                env::join_paths(std::iter::once(bin).chain(env::split_paths(&path)))?,
            );
        Ok(cmd)
    }

    pub(super) fn compiler_version(&self) -> Result<String> {
        let toolchain = self.toolchain;
        let info = output(self.command("rustc")?.arg("-vV"))?;
        ensure!(
            info.lines()
                .any(|s| s.strip_prefix("host: ") == Some(self.platform.target()))
                && info
                    .lines()
                    .any(|s| s.strip_prefix("release: ") == Some(self.version)),
            "当前编译器与 {toolchain} 不匹配"
        );
        let rustc = info.lines().next().context("无法读取编译器版本")?;

        Ok(rustc.to_owned())
    }

    fn common(&self) -> [&str; 3] {
        ["--locked", "--manifest-path", self.platform.manifest()]
    }

    pub(super) fn cargo(&self, check: bool) -> Result<Command> {
        let mut cargo = self.command("cargo")?;
        if self.platform == Platform::Gpui
            && let Some(fxc) = crate::gui::shader_compiler()
        {
            cargo.env("GPUI_FXC_PATH", fxc);
        }
        cargo
            .arg(if check { "check" } else { "build" })
            .args(self.common())
            .args(["--target", self.platform.target(), "--target-dir"])
            .arg(&self.dir);
        for package in self
            .matrix
            .iter()
            .map(|c| c.package)
            .collect::<BTreeSet<_>>()
        {
            cargo.args(["-p", package]);
        }

        Ok(cargo)
    }

    pub(super) fn launcher(&self, check: bool) -> Result<()> {
        // 启动器要能在动态 VC++ 运行库缺失时显示修复指引。
        let mut launcher = self.command("rustc")?;
        let service_paths = crate::tools()
            .filter(|tool| tool.service)
            .map(|tool| tool.windows_path())
            .collect::<Vec<_>>()
            .join("|");
        launcher.env("DTNEXT_SERVICE_PATHS", service_paths).env(
            "DTNEXT_GUI_PATH",
            crate::tool_catalog::required("gui").windows_path(),
        );
        launcher.args([
            "--edition=2024",
            "--target",
            self.platform.target(),
            "-Copt-level=s",
            "-Ctarget-feature=+crt-static",
            "-Cpanic=abort",
            "-Cstrip=symbols",
            "-Clink-arg=/Brepro",
            "tools/xtask/desktop/launcher.rs",
        ]);
        if check {
            launcher
                .arg("--emit=metadata")
                .arg("--out-dir")
                .arg(self.scratch.path());
        } else {
            let root = self.output_dir();
            fs::create_dir_all(&root)?;
            launcher
                .arg("-o")
                .arg(root.join(crate::tool_catalog::LAUNCHER));
        }
        crate::execute(&mut launcher, false)
    }

    pub(super) fn metadata(&self) -> Result<Value> {
        let metadata: Value = serde_json::from_str(&output(
            self.command("cargo")?
                .args([
                    "metadata",
                    "--format-version",
                    "1",
                    "--filter-platform",
                    self.platform.target(),
                ])
                .args(self.common()),
        )?)?;

        Ok(metadata)
    }
}

fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("无法运行 {cmd:?}"))?;
    ensure!(result.status.success(), "{cmd:?} 失败，{}", result.status);
    Ok(String::from_utf8(result.stdout)?)
}
