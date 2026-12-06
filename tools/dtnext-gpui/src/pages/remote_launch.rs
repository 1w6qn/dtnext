
use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};
use serde_json::Value;

use crate::{Desktop, Field, Page, backend, path_text, reports::Report, tasks::TaskCommand,
    window::{button, card}};

impl Desktop {
    pub(crate) fn render_remote_launch(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let mut view = card(cx, "第三方服",
            "连接你信任的 HTTPS 私服。使用独立测试身份，不使用官服账号；不启动本机服务，也不改下次启动的配置。")
            .child(button("expand-remote", if self.remote_open { "收起第三方服" } else { "连接已有的第三方服…" }, false, !busy)
                .on_click(cx.listener(|ui, _, _, cx| { ui.remote_open = !ui.remote_open; cx.notify(); })));
        if self.remote_open {
            let ready = !self.value(Field::RemoteOrigin, cx).is_empty();
            view = view.child(self.row("服务器地址", Field::RemoteOrigin, None, cx))
                .child(button("run-remote-client", "检查并启动第三方服客户端", true, !busy && ready)
                    .on_click(cx.listener(|ui, _, _, cx| ui.run_remote_client(cx))))
                .child(div().text_sm().text_color(self.appearance.palette().muted)
                    .child("需要新版客户端桥以及与本机 PC 客户端匹配的服务端。切服前请退出游戏。"));
        }
        view.when_some(self.remote_status.as_ref(), |d, status| d.child(status.clone()))
    }

    fn run_remote_client(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Launch { return; }
        self.remote_status = None;
        self.launch.cancel_guided();
        let target = self.value(Field::RemoteOrigin, cx);
        let input = self.value(Field::GameDir, cx);
        let game = self.launch.checked_directory(&input).unwrap_or(input);
        let job = (|| -> Result<_> {
            ensure!(!target.is_empty() && target.len() <= 280 && target.starts_with("https://"), "请输入第三方服的 HTTPS 地址。");
            let mut cmd = backend::desktop_script(&self.repo, "gpui/client-remote.ps1")?;
            cmd.args(["-Origin", &target]);
            if !game.is_empty() { cmd.arg("-GameDir").arg(path_text(&backend::local(&game)?)); }
            Ok(TaskCommand::mutation(cmd, backend::report_dir(&self.repo, "client-remote")?)
                .with_report(Report::OnSuccess(Self::receive_remote_launch)))
        })();
        self.start_task(job, cx);
    }

    fn receive_remote_launch(&mut self, value: &Value) -> Result<Vec<String>> {
        ensure!(value["kind"] == "third-party-launch", "第三方服启动回执无效");
        let address = value["endpoint"].as_str().context("启动回执缺少地址")?;
        let pid = value["pid"].as_u64().filter(|p| *p > 0).context("启动回执缺少进程")?;
        let text = format!("已启动第三方服客户端 · {address} · PID {pid}。连接是否成功请在客户端状态页确认。");
        self.remote_status = Some(text.clone());
        Ok(vec![text])
    }
}
