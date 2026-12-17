mod view;

use crate::{
    Desktop, Field, backend, history_key, path_text,
    reports::{Report, preview},
    service::ManageScript,
    tasks::TaskCommand,
};
use anyhow::{Context as _, Result, ensure};
use gpui::Context;
use serde_json::Value;
use std::{path::Path, process::Command};

fn client_inspection_command(repo: &Path, path: &str) -> Result<Command> {
    let mut cmd = backend::desktop_script(repo, "gpui/client-inspect.ps1")?;
    if !path.is_empty() {
        cmd.arg("-GameDir").arg(path_text(&backend::local(path)?));
    }
    if let Some(install) = crate::launch_path("INSTALLSTATEPATH")? {
        cmd.arg("-InstallStatePath").arg(path_text(&install));
    }
    Ok(cmd)
}

impl Desktop {
    pub(crate) fn inspect_client_at_startup(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.clone();
        let path = self.value(Field::GameDir, cx);
        self.launch.startup_inspecting = true;
        let scan = cx.background_executor().spawn(async move {
            let output = client_inspection_command(&repo, &path)?.output()?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let message = stderr.lines().find_map(|line| line.strip_prefix("DTNEXT-ERROR "));
                anyhow::bail!("{}", message.map(dtnext_log::sanitize)
                    .unwrap_or_else(|| format!("客户端检测退出：{}", output.status)));
            }
            ensure!(output.stdout.len() <= 1024 * 1024, "客户端检测结果超过读取上限");
            Ok(dtnext_json::from_slice::<Value>(&output.stdout)?)
        });
        cx.spawn(async move |weak, cx| {
            let result = scan.await;
            let _ = weak.update(cx, |ui, cx| ui.finish_startup_inspection(result, cx));
        }).detach();
    }

    pub(crate) fn inspect_client(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let path = self.value(Field::GameDir, cx);
        self.launch.inspecting(path.clone());
        self.invalidate_inspected_artwork();
        let result = (|| {
            Ok(TaskCommand::json(
                client_inspection_command(&self.repo, &path)?,
                backend::report_dir(&self.repo, "inspect")?,
                Report::OnSuccess(Self::receive_client_inspection),
            ))
        })();
        self.start_client_job(result, cx);
    }

    pub(crate) fn inspect(
        &mut self,
        kind: &'static str,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.tasks.busy() {
            return;
        }
        let result = (|| {
            let service = self
                .service
                .as_ref()
                .filter(|s| !s.stopping)
                .context("请先启动本窗口的本机服务")?;
            let mut cmd = service.manage_command(&self.repo, ManageScript::Query, kind)?;
            if let Some(key) = key {
                ensure!(history_key(&key), "请输入有效的房间号或 UID");
                cmd.args(["-Key", &key]);
            }
            let dir = backend::report_dir(&self.repo, "inspect")?;
            let report = if kind == "stronghold" {
                self.room_cursor = None;
                Report::OnSuccess(Self::apply_room_list)
            } else {
                Report::Preview
            };
            Ok(TaskCommand::json(cmd, dir, report))
        })();
        self.start_task(result, cx);
    }

    fn apply_room_list(&mut self, r: &Value) -> Result<Vec<String>> {
        self.room_cursor = r["nextCursor"]
            .as_str()
            .filter(|cursor| cursor.len() <= 80 && history_key(cursor))
            .map(str::to_owned);
        Ok(preview(r, 120))
    }
}
