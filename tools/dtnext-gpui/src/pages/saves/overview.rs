use std::path::PathBuf;

use gpui::{Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px};
use serde::Deserialize;
use serde_json::Value;

use crate::{Desktop, Page, backend, path_text, reports::Report, tasks::TaskCommand, visual::badge, window::{button, card}};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Overview {
    found: bool,
    source: String,
    name: Option<String>,
    level: Option<i64>,
    gold: Option<i64>,
    orundum: Option<i64>,
    ap: Option<i64>,
    stage: Option<String>,
    operator_count: Option<usize>,
    #[serde(default)]
    operators: Vec<Operator>,
}

#[derive(Deserialize)]
struct Operator {
    id: String,
    level: Option<i64>,
    phase: Option<i64>,
}

pub(crate) fn profile_name(maxed: bool) -> &'static str {
    if maxed { "满配测试档" } else { "普通档" }
}

impl Desktop {
    fn select_save_profile(&mut self, maxed: bool, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.service.is_some() || self.maxed == maxed {
            return;
        }
        self.maxed = maxed;
        self.saves.invalidate_preview();
        if self.page == Page::Backups && self.saves.tab == super::SaveTab::Overview {
            self.read_save_overview(cx);
        }
        cx.notify();
    }

    fn save_snapshot_path(&self) -> PathBuf {
        self.repo.join(if self.maxed {
            "run/native-gpui/service/shared/maxed/accounts/players/shard-0/state.redb"
        } else {
            "run/native-gpui/service/shared/normal/state/logs/shard-0/state.redb"
        })
    }

    pub(crate) fn save_profile_buttons(&self, cx: &mut Context<Self>) -> Div {
        let can_switch = !self.tasks.busy() && self.service.is_none();
        div().flex().flex_wrap().gap_2().children(
            [("choose-normal-save", false), ("choose-maxed-save", true)].map(|(id, maxed)| {
                button(id, profile_name(maxed), self.maxed == maxed, can_switch)
                    .on_click(cx.listener(move |ui, _, _, cx| ui.select_save_profile(maxed, cx)))
            })
        )
    }

    pub(crate) fn open_save_overview(&mut self, cx: &mut Context<Self>) {
        self.saves.tab = super::SaveTab::Overview;
        self.navigate(Page::Backups, cx);
        self.read_save_overview(cx);
    }

    pub(super) fn read_save_overview(&mut self, cx: &mut Context<Self>) {
        if self.tasks.busy() || self.page != Page::Backups || self.service.as_ref().is_some_and(|s| s.stopping) {
            return;
        }
        self.saves.overview = None;
        let cmd = (|| {
            let mut cmd = if let Some(service) = &self.service {
                let mut cmd = backend::desktop_script(&self.repo, "gpui/save-overview.ps1")?;
                cmd.arg("-ServiceId").arg(service.id().to_string())
                    .arg("-ManagePort").arg(service.manage_port.to_string())
                    .arg("-ServiceWork").arg(path_text(&service.work));
                cmd
            } else {
                let path = self.save_snapshot_path();
                if !path.try_exists()? {
                    self.saves.overview = Some(Overview {
                        found: false, source: "snapshot".into(), name: None, level: None,
                        gold: None, orundum: None, ap: None, stage: None, operator_count: None,
                        operators: Vec::new(),
                    });
                    cx.notify();
                    return Ok(None);
                }
                let verified = backend::local(&path_text(&path))?;
                anyhow::ensure!(verified == path && verified.is_file(), "存档路径指向其他位置");
                let mut cmd = backend::tool_command(&self.repo, "server", &["tmp", "gpui-build"])?;
                cmd.arg("--inspect-save-snapshot").arg(path_text(&verified));
                cmd
            };
            cmd.current_dir(&self.repo);
            Ok(Some(TaskCommand::json(cmd, backend::report_dir(&self.repo, "save-overview")?,
                Report::OnSuccess(Self::apply_save_overview))))
        })();
        match cmd {
            Ok(None) => {}
            Ok(Some(command)) => self.start_task(Ok(command), cx),
            Err(error) => self.start_task(Err(error), cx),
        }
    }

    fn apply_save_overview(&mut self, result: &Value) -> anyhow::Result<Vec<String>> {
        let overview: Overview = serde_json::from_value(result.clone())?;
        let info = if overview.found { "存档概览已读取" } else { "这个档还没有玩家进度" };
        if self.page == Page::Backups {
            self.saves.overview = Some(overview);
        }
        Ok(vec![info.into()])
    }

    pub(super) fn render_save_overview(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let busy = self.tasks.busy();
        let stopping = self.service.as_ref().is_some_and(|s| s.stopping);
        let settings = card(cx, "本机存档", if self.service.is_some() {
            "正常停服后可切换档位。"
        } else {
            "下次启动本机私服使用所选存档。"
        })
        .child(self.save_profile_buttons(cx))
        .child(div().flex().flex_wrap().gap_2()
            .child(button("save-read-overview", "读取存档", true, !busy && !stopping)
                .on_click(cx.listener(|ui, _, _, cx| ui.read_save_overview(cx))))
            .child(button("save-back-to-play", "返回开始游戏", false, true)
                .on_click(cx.listener(|ui, _, _, cx| ui.navigate(Page::Launch, cx))))
            .when(self.service.is_some() && !stopping, |d| {
                d.child(button("save-stop-to-switch", "正常停服", false, !busy)
                    .on_click(cx.listener(|ui, _, _, cx| ui.local_service(cx))))
            })
        );
        let Some(v) = &self.saves.overview else {
            return settings;
        };
        if !v.found {
            return settings.child(div().text_sm().child("暂无可查看的玩家快照。若是新档，首次进入本机私服后会建立存档。"));
        }
        let display = |value: Option<i64>| value.map_or_else(|| "—".into(), |n| n.to_string());
        let count = v.operator_count.map_or_else(|| "—".into(), |n| n.to_string());
        let source = if v.source == "live" { "实时 · 只读" } else { "上次落盘快照 · 只读" };
        settings.child(
            card(cx, v.name.clone().unwrap_or_else(|| "本机玩家".into()), source)
            .child(div().flex().flex_wrap().gap_2().children([
                badge(p, "等级", display(v.level), p.accent),
                badge(p, "干员", count, p.text),
                badge(p, "龙门币", display(v.gold), p.text),
                badge(p, "合成玉", display(v.orundum), p.text),
                badge(p, "理智", display(v.ap), p.text),
                badge(p, "主线进度", v.stage.clone().unwrap_or_else(|| "—".into()), p.text),
            ]))
            .when(!v.operators.is_empty(), |d| {
                d.child(div().text_sm().child("干员名单"))
                 .child(div().id("save-overview-roster").max_h(px(168.)).overflow_y_scroll()
                    .children(v.operators.iter().map(|row| {
                        div().text_sm().p_1().child(format!(
                            "{}  ·  精英 {} / Lv.{}", row.id,
                            display(row.phase), display(row.level)
                        ))
                    })))
            })
            .when(v.operator_count.is_none(), |d| d.child("实时干员列表不可读；可停服后重读快照。"))
        )
    }
}
