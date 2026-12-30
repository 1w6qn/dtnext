use crate::{backend, native, toolchain::Workspace};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::path::Path;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Host {
    pub(crate) data_dir: String,
    pub(crate) version: String,
    pub(crate) port: u16,
    pub(crate) pid: u32,
    pub(crate) id: Option<String>,
    #[serde(default)]
    pub(crate) setup_required: bool,
}

impl Host {
    pub(crate) fn online(&self) -> bool {
        self.pid != 0 && native::os::listening(self.port, self.pid)
    }

    pub(crate) fn url(&self, page: &str) -> String {
        format!("http://127.0.0.1:{}/{page}", self.port)
    }
}

pub(crate) fn control(repo: &Path, action: &str, instance: Option<&str>) -> Result<Host> {
    let program = backend::tool_binary(repo, "checkin")?;
    if !program.is_file() && repo.join("tools/checkin/Cargo.toml").is_file() {
        let root = std::path::PathBuf::from(crate::path_text(repo));
        let workspace = Workspace::discover(&root);
        let mut build = backend::command(&workspace.cargo, repo);
        workspace.configure(&mut build)?;
        build.env("CARGO_TARGET_DIR", root.join("target"));
        ensure!(
            build.args(["build", "--offline", "--locked", "-p", "dtnext-checkin"]).status()?.success(),
            tr_format!("账号自动化工具构建失败", "Could not build the automation tool.")
        );
    }
    let mut cmd = backend::command(&program, repo);
    cmd.args([action, "--json"]);
    if let Some(id) = instance {
        cmd.args(["--instance", id]);
    }
    let output = cmd.output().context(tr_format!(
        "无法启动账号自动化工具，请检查安装文件。", "Could not launch the automation tool. Check the installation."
    ))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let host: Host = serde_json::from_slice(&output.stdout)?;
    ensure!(
        host.pid == 0 || host.online(),
        tr_format!(
            "无法核对本机 checkin 监听进程，请刷新状态。",
            "Could not verify the local checkin process. Refresh its status."
        )
    );
    Ok(host)
}
