//! Offline planning is a separate, explicit workflow from a live practice session.
//! Every run is tied to one release and one roster. Never try another engine on failure.


mod workshop;
mod practice;
pub(crate) use practice::Practice;

use std::{collections::BTreeSet, io::Write, path::PathBuf, process::Command, time::Duration};

use anyhow::{Context as _, Result, ensure};
use gpui::{Context, Div, ParentElement, Styled, div, prelude::FluentBuilder, px};
use gpui_component::{Sizable, button::ButtonVariants};
use serde_json::Value;

use crate::{
    Desktop, Field, Page, backend, path_text, reports::Report, tasks::TaskCommand,
    visual::Visual, window::{button, card, page_tabs, secondary_menu},
};
pub(crate) use super::battle_sheet::Sheet;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Offline,
    Practice,
    Import,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Pool {
    #[default]
    Save,
    Imported,
    Max,
}

#[derive(Default)]
pub(crate) struct Ui {
    pub(crate) tab: Tab,
    pub(crate) player: super::replay_report::player::Player,
    budget: Option<u32>,
    options_open: bool,
    roster: Pool,
    rogue: bool,
    pending: Option<Request>,
    last: Option<Run>,
    draft: Option<Run>,
    issue: Option<String>,
    comparison: workshop::Criterion,
    pub(crate) step: usize,
}

#[derive(Clone)]
struct Request {
    root: PathBuf,
    release: String,
    game: Option<PathBuf>,
    roster: Option<PathBuf>,
    pool: Pool,
    source: String,
    owned: Option<BTreeSet<String>>,
    snapshot: Option<std::sync::Arc<Vec<u8>>>,
    round: u64,
    lock: Option<(PathBuf, u32)>,
    resume: Option<PathBuf>,
    pause_file: PathBuf,
    edit: Option<workshop::Change>,
    rogue: bool,
    stage: String,
    budget: Option<u32>,
}

struct Run {
    request: Request,
    file: PathBuf,
    identity: Value,
    outcome: Value,
    fingerprint: Value,
    sheet: Sheet,
    lines: Vec<String>,
    raw: Value,
}

impl Request {
    fn command(&self, repo: &std::path::Path, verify: Option<&std::path::Path>) -> Result<Command> {
        let mut cmd = backend::tool_command(repo, "battle-plan", &["tmp", "temp"])?;
        cmd.arg("--resources").arg(path_text(&self.root))
            .arg("--release").arg(&self.release)
            .arg("--cache").arg(path_text(&repo.join("data/resource-cache/bundles")));
        if let Some(dir) = &self.game {
            cmd.arg("--game").arg(path_text(dir));
        }
        if let Some(roster) = &self.roster {
            ensure!(roster.is_file(), "阵容快照已不可用，请刷新存档或重新导入。");
            if let Some(bytes) = &self.snapshot {
                ensure!(std::fs::metadata(roster)?.len() == bytes.len() as u64
                    && std::fs::read(roster)?.as_slice() == bytes.as_slice(), "阵容快照已变化，请重新生成方案");
            }
            cmd.arg("--roster").arg(path_text(roster));
        }
        if self.pool == Pool::Max { cmd.arg("--maxed"); }
        if self.rogue { cmd.arg("--rogue"); }
        if let Some(file) = verify {
            cmd.arg("verify").arg("--plan").arg(path_text(file));
        } else if let Some(edit) = &self.edit {
            edit.apply(&mut cmd);
        } else {
            cmd.arg("solve").arg("--stage").arg(&self.stage).arg("--review")
                .arg("--seed").arg(self.round.to_string());
            cmd.arg("--pause-file").arg(path_text(&self.pause_file));
            if let Some((file, tick)) = &self.lock {
                cmd.arg("--lock-plan").arg(path_text(file)).arg("--lock-through").arg(tick.to_string());
            } else if let Some(file) = &self.resume {
                cmd.arg("--resume-plan").arg(path_text(file));
            } else {
                cmd.arg("--first-clear");
            }
            if let Some(ms) = self.budget {
                cmd.arg("--budget-ms").arg(ms.to_string()).args(["--attempts", "100000"]);
            } else {
                cmd.args(["--attempts", "4096", "--compact"]);
            }
        }
        Ok(cmd)
    }
}

impl Desktop {
    pub(super) fn use_imported_roster(&mut self) {
        self.battle.roster = Pool::Imported;
        self.battle.tab = Tab::Offline;
        self.workspace.report = None;
    }

    pub(crate) fn render_solve(&self, cx: &mut Context<Self>) -> Div {
        let tab = self.battle.tab;
        let tabs = page_tabs(
            [
                (Tab::Offline, "plan-offline", "离线规划"),
                (Tab::Practice, "plan-practice", "客户端演习"),
                (Tab::Import, "plan-import", "导入干员"),
            ],
            tab, true, cx,
            |ui, tab, cx| {
                ui.search_select.close();
                ui.battle.tab = tab;
                ui.workspace.report = None;
                if tab == Tab::Practice { ui.refresh_client_solver_if_connected(cx); }
                cx.notify();
            },
        );
        div().flex().flex_col().min_w_0().gap_3().child(tabs)
            .child(match tab {
                Tab::Offline => self.offline_plan(cx),
                Tab::Practice => self.render_client_solver(cx),
                Tab::Import => self.official_import_card(true, cx),
            })
    }

    fn offline_plan(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let ui = &self.battle;
        let available = self.release().ok();
        let ready = !self.tasks.busy();
        let roster_available = ui.roster != Pool::Imported || self.official_roster.is_some();
        let options = [(None, "静态搜索"), (Some(16), "16 ms"), (Some(100), "100 ms"),
            (Some(1000), "1 秒"), (Some(5000), "5 秒")];
        let budget = options.iter().find(|v| v.0 == ui.budget).map_or("静态搜索", |v| v.1);
        let stage = self.value(Field::Stage, cx);
        let unsupported = stage.eq_ignore_ascii_case("H8-4");
        let example = button("plan-example", "试试 1-7", false, ready).small().ghost()
            .on_click(cx.listener(|ui, _, window, cx| {
                ui.search_select.close();
                ui.field(Field::Stage).clone().update(cx, |input, cx| input.set_value("1-7", window, cx));
                cx.notify();
            }));
        let resource = div().flex().flex_wrap().items_center().gap_2()
            .child(div().text_sm().text_color(if available.is_some() { p.muted } else { p.warning })
                .child(available.map(|r| format!("PC {} · {}", r.client, r.assets))
                    .unwrap_or_else(|| "请先选择含关卡数据的资源。".into())))
            .child(button("plan-resource", if available.is_some() { "切换资源" } else { "选择资源" }, false, ready)
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.resource_tab = crate::pages::releases::ResourceTab::Versions;
                    ui.navigate(Page::Releases, cx);
                })));
        let mut pane = card(cx, "关卡与阵容", "离线推演不写入存档。模型通过不代表实机通关。")
            .child(self.row("关卡", Field::Stage, None, cx));
        if unsupported {
            pane = pane.child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_sm().text_color(p.warning)
                    .child("H8-4 需要保护单位，当前模型只能查看地形。"))
                .child(example));
        } else if ui.options_open {
            pane = pane.child(example);
        }
        pane = pane.child(div().flex().flex_col().gap_2().min_w_0()
            .rounded(px(18.)).bg(p.surface).p_3()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().text_sm().text_color(p.muted).child("阵容"))
                .child(page_tabs([(Pool::Save, "plan-save", "所选存档"), (Pool::Imported, "plan-roster", "导入名单"),
                    (Pool::Max, "plan-pool", "满配试算")],
                    ui.roster, ready, cx, |ui, roster, cx| {
                        if roster == Pool::Imported && ui.official_roster.is_none() {
                            ui.battle.tab = Tab::Import;
                        } else {
                            ui.battle.roster = roster;
                        }
                        ui.search_select.close();
                        cx.notify();
                    })))
            .when(ui.roster == Pool::Save, |d| d.child(div().flex().items_center().flex_wrap().gap_2()
                .child(div().text_sm().text_color(p.muted)
                    .child(format!("{} · 使用上次刷新的干员和技能", self.profiles.active().name)))
                .child(button("plan-open-save", "查看存档", false, ready).small().ghost()
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_save_overview(cx))))))
            .when(ui.roster == Pool::Max, |d| d.child(div().text_sm().text_color(p.warning)
                .child("满级、满潜、满信赖，使用满级一技能和首个满级常规模组。只计已支持的效果。")))
            .when(!roster_available, |d| d.child(div().text_sm().text_color(p.warning)
                .child("请先在「导入干员」中读取名单。"))));
        if ui.rogue {
            pane = pane.child(div().text_sm().text_color(p.warning)
                .child("集成战略仅推演静态地图，不含藏品和难度加成。随机关卡需指定分支。"));
        }
        if available.is_none() || ui.options_open {
            pane = pane.child(resource);
        }
        if let Some(message) = &ui.issue {
            pane = pane.child(div().text_sm().text_color(p.warning).child(message.clone()));
        }
        pane.child(div().flex().flex_wrap().items_center().gap_2()
            .child(button("plan-go", if self.tasks.busy() && self.tasks.origin == Some(Page::Solve) {
                "处理中…"
            } else if unsupported { "查看地形" } else { "生成部署图" },
                true, ready && available.is_some() && roster_available)
                .on_click(cx.listener(|ui, _, _, cx| ui.start_battle_plan(false, cx))))
            .child(button("plan-options", if ui.options_open { "收起设置" } else { "规划设置" }, false, ready)
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.battle.options_open = !ui.battle.options_open;
                    cx.notify();
                })))
            .when(!ui.options_open && ui.budget.is_some(), |row| row
                .child(div().text_sm().text_color(p.muted).child(format!("搜索预算 {budget}")))))
            .when(ui.options_open, |page| page.child(
                div().flex().flex_col().gap_2().min_w_0().rounded(px(18.)).p_3().bg(p.surface)
                    .child(div().flex().flex_wrap().items_center().gap_2()
                        .child(div().text_sm().text_color(p.muted).child("搜索预算"))
                        .child(secondary_menu("planner-time", budget,
                            options.into_iter().map(|(ms, label)| (ms, label.into(), ready)).collect(),
                            Some(ui.budget), cx, |ui, budget, _, _| ui.battle.budget = budget))
                        .child(crate::window::choice(
                            button("plan-rogue", if ui.rogue { "集成战略已开启" } else { "启用集成战略" }, false, ready),
                            ui.rogue, cx)
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.battle.rogue = !ui.battle.rogue;
                                cx.notify();
                            }))))
                    .child(div().text_sm().text_color(p.muted).child(if ui.budget.is_some() {
                        "从准备关卡起计时，不含资源加载和进程启动。"
                    } else {
                        "最多尝试 4096 次，找到首个通过校验的方案即停止。"
                    }))
            ))
            .child(self.plan_workshop(cx))
    }

    fn start_battle_plan(&mut self, verify: bool, cx: &mut Context<Self>) {
        if self.tasks.busy() { return; }
        self.battle.pending = None;
        self.battle.issue = None;
        let prepared = (|| -> Result<TaskCommand> {
            let repo = self.repo.clone();
            if verify {
                let run = self.battle.current().context("尚无可复验的方案")?;
                let (request, file) = (run.request.clone(), run.file.clone());
                let dir = backend::report_dir(&repo, "plan-check")?;
                return Ok(TaskCommand::deferred_json(
                    move || request.command(&repo, Some(&file)), dir,
                    Report::OnSuccess(Self::receive_recheck),
                ));
            }
            let stage = self.value(Field::Stage, cx);
            ensure!(!stage.is_empty() && stage.len() <= 180 && !stage.starts_with('-')
                && !stage.chars().any(char::is_control), "请填写关卡代码或从候选中选一个关卡。");
            let local = self.local_planning_roster();
            let owned = local.as_ref().and_then(|(_, v)| v.pointer("/troop/chars")?.as_object())
                .map(|chars| chars.values().filter_map(|v| v["charId"].as_str().map(str::to_owned)).collect());
            let dir = backend::report_dir(&repo, "battle-plan")?;
            let (roster, source, snapshot) = match self.battle.roster {
                Pool::Save => {
                    let (label, value) = local.context("先打开所选存档并刷新，再回到战斗规划。")?;
                    ensure!(owned.as_ref().is_some_and(|ids: &BTreeSet<String>| !ids.is_empty()), "当前存档没有可读取的干员");
                    let path = dir.join("roster.json");
                    let bytes = std::sync::Arc::new(serde_json::to_vec(&value)?);
                    std::fs::File::create_new(&path)?.write_all(&bytes)?;
                    (Some(path), label, Some(bytes))
                }
                Pool::Imported => (Some(self.official_roster.clone().context("请先导入干员名单。")?), "导入名单".to_owned(), None),
                Pool::Max => (None, "满配试算".to_owned(), None),
            };
            let release = self.release()?;
            let request = Request {
                root: release.directory.ancestors().nth(2).context("资源发布目录不完整")?.to_owned(),
                release: release.id.clone(),
                game: self.game_directory(cx).and_then(|path| backend::local(&path).ok()),
                roster, pool: self.battle.roster, source, owned, snapshot,
                round: 0, lock: None, resume: None, pause_file: dir.join("pause.request"), edit: None,
                rogue: self.battle.rogue, stage, budget: self.battle.budget,
            };
            self.battle.pending = Some(request.clone());
            Ok(TaskCommand::deferred_json(
                move || request.command(&repo, None), dir,
                Report::OnSuccess(Self::receive_battle_plan),
            ))
        })();
        self.start_task(prepared.map(|cmd| cmd.with_read_timeout(Duration::from_secs(600))), cx);
    }

    fn receive_battle_plan(&mut self, v: &Value) -> Result<Vec<String>> {
        let request = self.battle.pending.take().context("没有对应的离线规划请求")?;
        let (mut sheet, mut lines) = Sheet::parse(v)?;
        ensure!(v["stage"] == request.stage || v["code"].as_str().is_some_and(|code| code.eq_ignore_ascii_case(&request.stage)),
            "返回关卡与请求不符，已丢弃");
        ensure!(v["maxed"] == (request.pool == Pool::Max) && v["max_base"] == false,
            "规划工具返回的阵容模式不符，请更新配套工具后重试。");
        if v["plan"].is_object() {
            let plan = &v["plan"];
            ensure!(plan["identity"]["release"] == request.release && plan["identity"]["stage"] == v["stage"],
                "方案版本或关卡与请求不符，已丢弃");
            sheet.editable = true;
            let origin = workshop::source_line(&request, v);
            lines.insert(0, origin.clone());
            sheet.annotate(&origin);
            let run = Run {
                request, file: self.tasks.directory.as_ref().context("报告目录缺失")?.join("report.json"),
                identity: plan["identity"].clone(), outcome: plan["outcome"].clone(),
                fingerprint: plan["fingerprint"].clone(), sheet: sheet.clone(), lines: lines.clone(), raw: v.clone(),
            };
            self.battle.accept_run(run);
            if let Some(current) = self.battle.current() {
                sheet = current.sheet.clone();
            }
        } else {
            self.battle.issue = Some(if self.battle.last.is_some() {
                "这次没有可复演的结果，上次主解保留。"
            } else { "本次没有可复演的结果，可查看地形与原因。" }.into());
            self.battle.step = 0;
        }
        self.tasks.visual = Some(Visual::Battle(sheet));
        Ok(lines)
    }

    fn receive_recheck(&mut self, v: &Value) -> Result<Vec<String>> {
        let original = self.battle.current().context("原方案不可用")?;
        ensure!(v["client_verified"] == false && v["verified"] == true
            && v["identity"] == original.identity && v["outcome"] == original.outcome
            && !original.fingerprint.is_null() && v["fingerprint"] == original.fingerprint,
            "原方案与独立复演结果不一致");
        let mut lines = vec!["独立模型复演一致 · 资源、阵容、动作与终局指纹匹配；不是实机验收。".to_string()];
        lines.extend(original.lines.iter().cloned());
        let mut sheet = original.sheet.clone();
        self.battle.step = 0;
        sheet.rechecked = true;
        self.tasks.visual = Some(Visual::Battle(sheet));
        Ok(lines)
    }
}
