use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder};

use crate::{Desktop, Field, backend, commands::Tool, window::{button, card, page_tabs}};

impl Desktop {
    pub(crate) fn render_replay(&self, cx: &mut Context<Self>) -> Div {
        let nav = page_tabs(
            [(false, "replay-local", "本机录像"), (true, "replay-official", "官服导入")],
            self.replay_import, true, cx, |ui, import, cx| {
                ui.search_select.close();
                ui.replay_import = import;
                cx.notify();
            },
        );
        let loaded = self.battle.has_journal() && !self.replay_import;
        let choosing = self.battle.player.choosing_file;
        let mut page = div().flex().flex_col().min_w_0().gap_3()
            .child(div().flex().flex_wrap().items_center().justify_between().gap_2()
                .child(nav)
                .when(loaded, |bar| bar.child(
                    button("replay-change", if choosing { "收起文件选择" } else { "更换文件" }, false, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.search_select.close();
                            ui.battle.player.choosing_file = !ui.battle.player.choosing_file;
                            cx.notify();
                        })),
                )));
        if self.replay_import {
            return page.child(self.official_import_card(false, cx));
        }
        if !loaded || choosing {
            let selected = !self.value(Field::Replay, cx).trim().is_empty();
            page = page.child(card(cx, "回放文件", "支持作战记录 JSON 和无声录屏 AVI。")
                .child(self.row("", Field::Replay, selected.then_some(("pick-replay", false)), cx))
                .child(div().flex().child(if selected {
                    button("replay", "打开回放", true, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, _, cx| ui.replay(cx)))
                } else {
                    button("pick-replay", "选择录像…", true, !self.tasks.busy())
                        .on_click(cx.listener(|ui, _, window, cx| ui.choose(Field::Replay, false, window, cx)))
                })));
        }
        page.child(self.event_player(cx))
    }

    pub(crate) fn render_maintenance(&self, cx: &mut Context<Self>) -> Div {
        let source = self.repo.join("Cargo.toml").is_file();
        let available = !self.tasks.busy() && self.service.is_none();
        if !source {
            return card(cx, "项目维护", "已安装发行包。更新前请停服并备份实例，再使用同一版本的完整发行包。");
        }
        card(cx, "构建组件", "仅使用本地缓存。构建后不会自动部署或启动服务。")
            .when(self.service.is_some(), |view| view.child(
                div().text_sm().text_color(self.appearance.palette().warning).child("构建前请先停止本机服务。")))
            .child(div().flex().flex_wrap().gap_2()
                .child(button("build-tools", "构建服务与工具", true, available)
                    .on_click(cx.listener(|ui, _, _, cx| ui.run(Tool::BuildTools, cx))))
                .child(button("build-client-bridge", "构建客户端桥", false, available)
                    .on_click(cx.listener(|ui, _, _, cx| ui.run(Tool::BuildClientBridge, cx))))
                .child(button("reveal-lua", "打开插件源码", false, true)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        cx.reveal_path(&ui.repo.join("tools/il2cpp/bridge/lua"))
                    }))))
    }

    fn begin_official_import(&mut self, kind: &'static str, cx: &mut Context<Self>) {
        if self.tasks.busy() {
            return;
        }
        let prepared = (|| -> anyhow::Result<_> {
            let mut cmd = backend::desktop_job(&self.repo, "official-import")?;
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

    pub(super) fn official_import_card(&self, roster: bool, cx: &mut Context<Self>) -> Div {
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
                if roster { "用此名单规划" } else { "检查上次导入的录像" },
                false, !self.tasks.busy(),
            ).on_click(cx.listener(move |this, _, win, cx| {
                if roster {
                    this.use_imported_roster();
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
