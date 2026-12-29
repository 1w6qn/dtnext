use crate::{backend, native, path_text};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{env, path::Path};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Host {
    pub(crate) root: String,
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
        format!("http://127.0.0.1:{}/#/{page}", self.port)
    }
}

pub(crate) fn directory(repo: &Path, selected: Option<&str>) -> String {
    selected
        .map(str::to_owned)
        .or_else(|| env::var("DTNEXT_CHECKIN_DIR").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| path_text(&repo.parent().unwrap_or(repo).join("checkin")))
}

pub(crate) fn control(repo: &Path, root: &str, action: &str, instance: Option<&str>) -> Result<Host> {
    let root = backend::local(root).context(tr_format!(
        "请选择本机的 checkin 根目录。",
        "Select the local checkin project folder."
    ))?;
    let node = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|dir| backend::safe_path(dir))
        .map(|dir| dir.join("node.exe"))
        .find(|path| path.is_file())
        .context(tr_format!(
            "未找到 Node.js，请安装 Node.js 22 或更高版本。",
            "Install Node.js 22 or later and add it to PATH."
        ))?;
    let dir = backend::subdirs(repo, &["run", "native-gpui"])?;
    ensure!(dir == repo.join("run/native-gpui"), "桌面配置目录被重定向");
    // 与 xtask 共用同一入口。发布版没有开发仓库，脚本随桌面程序嵌入。
    let bridge = dir.join("checkin.cjs");
    native::atomic(&bridge, include_bytes!("../../../../../tools/checkin/main.cjs"))?;
    let mut cmd = backend::command(&node, repo);
    cmd.arg(path_text(&bridge))
        .args([action, "--json", "--dir", &path_text(&root)]);
    if let Some(id) = instance {
        cmd.args(["--instance", id]);
    }
    let output = cmd.output()?;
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
