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

impl Desktop {
    pub(crate) fn inspect_client(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let path = self.value(Field::GameDir, cx);
        self.launch.inspecting(path.clone());
        let result = (|| {
            let mut cmd = backend::desktop_script(&self.repo, "gpui/client-inspect.ps1")?;
            if !path.is_empty() {
                cmd.arg("-GameDir").arg(path_text(&backend::local(&path)?));
            }
            if let Some(install) = crate::launch_path("INSTALLSTATEPATH")? {
                cmd.arg("-InstallStatePath").arg(path_text(&install));
            }
            Ok(TaskCommand::json(
                cmd,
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
