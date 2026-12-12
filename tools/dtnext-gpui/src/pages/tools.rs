use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};

use crate::{Desktop, Field, backend, commands::Tool, window::{button, card, page_tabs}};

impl Desktop {
    pub(crate) fn render_solve(&self, cx: &mut Context<Self>) -> Div {
        self.tool_workspace(true, self.solve_import, cx, |ui, cx| ui.render_client_solver(cx))
    }

    pub(crate) fn render_replay(&self, cx: &mut Context<Self>) -> Div {
        self.tool_workspace(false, self.replay_import, cx, Self::render_local_replay)
    }

    fn tool_workspace(
        &self, solver: bool, importing: bool, cx: &mut Context<Self>,
        local: impl FnOnce(&Self, &mut Context<Self>) -> Div,
    ) -> Div {
        let nav = page_tabs(
            [
                (false, "tool-source-local", if solver { "客户端演习" } else { "本机录像" }),
                (true, "tool-source-official", "官服导入"),
            ],
            importing, true, cx, move |ui, import, cx| {
                ui.search_select.close();
                if solver { ui.solve_import = import; } else { ui.replay_import = import; }
                cx.notify();
            },
        );
        div().flex().flex_col().gap_3().child(nav)
            .child(if importing { self.official_import_card(solver, cx) } else { local(self, cx) })
    }

    fn render_local_replay(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        card(cx, "战斗回放检查",
            "读取已经生成的 Journal 或原生结果，不重放、不提交结算。",
        )
        .child(self.row("JSON 文件", Field::Replay, Some(("pick-replay", false)), cx))
        .child(
            button("replay", "读取并分析", true, !busy)
                .on_click(cx.listener(|this, _, _, cx| this.replay(cx))),
        )
    }

    pub(crate) fn render_maintenance(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.tasks.busy();
        let source = self.repo.join("Cargo.toml").is_file();
        card(cx, "项目维护",
            if source {
                "只从本地缓存构建，不启动或部署服务。日志保存在本次报告目录。"
            } else {
                "独立发行包已包含编译好的组件。更新前请停服并备份实例，使用同一版本的完整发行包。"
            },
        )
        .when(source, |panel| panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button(
                        "build-tools",
                        "构建服务与工具",
                        true,
                        !busy && self.service.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::BuildTools, cx))),
                )
                .child(
                    button(
                        "build-client-bridge",
                        "构建客户端桥",
                        false,
                        !busy && self.service.is_none(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::BuildClientBridge, cx))),
                )
                .child(button("reveal-lua", "插件源码目录", false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        cx.reveal_path(&this.repo.join("tools/il2cpp-bridge/lua"))
                    }),
                )),
        ))
        .child(self.render_game_source(cx))
        .child(
            button("reveal-game", "打开游戏目录", false, self.game_directory(cx).is_some()).on_click(cx.listener(
                |this, _, _, cx| {
                    match this.require_game_directory(cx) {
                        Ok(path) => cx.reveal_path(&path),
                        Err(error) => this.tasks.status = format!("{error:#}"),
                    }
                    cx.notify();
                },
            )),
        )
    }

    fn begin_official_import(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let prepared = (|| -> anyhow::Result<_> {
            let mut cmd = backend::desktop_script(&self.repo, "gpui/official-import.ps1")?;
            let dir = backend::report_dir(&self.repo, "official-import")?;
            cmd.args(["-Kind", kind, "-OutputDir"]).arg(crate::path_text(&dir));
            let game = self.require_game_directory(cx)?;
            cmd.arg("-GameDir").arg(crate::path_text(&game));
            Ok(crate::tasks::TaskCommand::mutation(cmd, dir)
                .with_report(crate::reports::Report::OnSuccess(Self::receive_official_import)))
        })();
        self.start_task(prepared, cx);
    }

    fn receive_official_import(
        &mut self,
        value: &serde_json::Value,
    ) -> anyhow::Result<Vec<String>> {
        use anyhow::{Context as _, ensure};
        let dir = self.tasks.directory.as_ref().context("缺少导入目录")?;
        let (label, expected, slot) = match value["kind"].as_str() {
            Some("Roster") => (
                format!("已读取 {} 名干员", value["count"].as_u64().context("缺少干员数量")?),
                "roster.json",
                &mut self.official_roster,
            ),
            Some("Replay") => (
                format!("已读取 {} 的录像", value["stage"].as_str().context("缺少关卡 ID")?),
                "replay.json",
                &mut self.official_replay,
            ),
            _ => anyhow::bail!("无法识别导入结果"),
        };
        ensure!(value["file"] == expected, "导入文件名不符");
        let file = dir.join(expected).canonicalize()?;
        ensure!(file.starts_with(dir) && file.is_file(), "导入文件不在报告目录");
        *slot = Some(file);
        Ok(vec![label])
    }

    fn official_import_card(&self, roster: bool, cx: &mut Context<Self>) -> Div {
        let kind = if roster { "Roster" } else { "Replay" };
        let on_job = self.tasks.busy()
            && self.tasks.origin == Some(if roster { crate::Page::Solve } else { crate::Page::Replay })
            && self.tasks.directory.as_ref().and_then(|p| p.file_name())
                .is_some_and(|name| name.to_string_lossy().starts_with("official-import-"));
        let file = if roster { &self.official_roster } else { &self.official_replay };
        card(cx, if roster { "从官服导入干员" } else { "从官服导入代理录像" },
            if roster {
                "在装有 DTNext 桥的官服客户端停在登录页。先点下面的按钮，再用游戏登录页支持的账号密码、扫码或短信验证码登录。GUI 不收集凭据，也不修改账号。"
            } else {
                "先登录官服。点击后，在游戏中打开一份已保存的代理录像。本次只读取该关录像，不上传录像，也不改存档。"
            },
        )
        .child(button(
            "official-import",
            if roster { "等待官服登录并读取干员" } else { "等待游戏打开录像" },
            true, !self.tasks.busy(),
        ).on_click(cx.listener(move |this, _, _, cx| this.begin_official_import(kind, cx))))
        .when(on_job, |d| {
            let phase = self.tasks.lines.iter().rev()
                .find_map(|s| s.strip_prefix("DTNEXT-PHASE "))
                .unwrap_or("正在连接客户端桥，请等候提示。");
            d.child(phase.to_owned())
                .child(button("cancel-official-import", "取消导入", false, true).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(dir) = &this.tasks.directory {
                            if std::fs::File::create_new(dir.join("cancel")).is_ok() {
                                this.tasks.status = "正在取消导入…".into();
                                cx.notify();
                            }
                        }
                    }),
                ))
        })
        .when_some(file.as_ref(), |d, file| {
            let path = crate::path_text(file);
            d.child(button(
                "use-official-artifact",
                if roster { "定位上次导入的名单" } else { "检查上次导入的录像" },
                false, !self.tasks.busy(),
            ).on_click(cx.listener(move |this, _, win, cx| {
                if roster {
                    cx.reveal_path(std::path::Path::new(&path));
                } else {
                    this.field(Field::Replay).update(cx, |input, cx| input.set_value(path.clone(), win, cx));
                    this.replay_import = false;
                    this.replay(cx);
                }
                cx.notify();
            })))
        })
    }
}
