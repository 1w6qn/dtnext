use anyhow::{Context as _, Result};
use chrono::{DateTime, Local};
use serde_json::Value;

mod daily;
mod jade;
mod locks;
mod picker;
mod resume;
mod timeline;

use daily::{Daily, PlanKey};

fn label(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "—".into(),
        _ => value.to_string(),
    }
}

fn action_line(action: &Value, names: &Value) -> String {
    let body = &action["body"];
    let room = label(body.get("roomSlotId").unwrap_or(&body["slotId"]));
    match action["route"].as_str().unwrap_or("") {
        "/building/assignChar" => {
            let operators = body["charInstIdList"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .filter(|id| *id > 0)
                .map(|id| {
                    names
                        .get(id.to_string())
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("干员 #{id}"))
                })
                .collect::<Vec<_>>();
            if operators.is_empty() {
                format!("{room} · 撤出全部干员")
            } else {
                format!("{room} · 进驻 {}", operators.join("、"))
            }
        }
        "/building/changeManufactureSolution" => format!(
            "{room} · 改为配方 {}，生产 {} 份",
            label(&body["targetFormulaId"]),
            label(&body["solutionCount"])
        ),
        "/building/changeStrategy" => format!(
            "{room} · 接单策略改为 {}",
            match body["strategy"].as_str() {
                Some("O_DIAMOND") => "开采协力",
                Some("O_GOLD") => "龙门商法",
                Some(other) => other,
                None => "—",
            }
        ),
        "/building/settleManufacture" => {
            let rooms = body["roomSlotIdList"]
                .as_array()
                .into_iter()
                .flatten()
                .map(label)
                .collect::<Vec<_>>();
            format!("收取制造产物 · {}", rooms.join("、"))
        }
        "/building/deliveryOrder" => format!("{room} · 交付订单 {}", label(&body["orderId"])),
        "/building/accelerateOrder" | "/building/accelerateSolution" => {
            let target = if let Some(order) = body.get("orderId") {
                format!("订单 {}", label(order))
            } else {
                "生产".into()
            };
            let cost = body
                .get("cost")
                .map(|v| format!("（{} 架无人机）", label(v)))
                .unwrap_or_default();
            format!("{room} · 加速{target}{cost}")
        }
        _ => format!("{} · {body}", label(&action["route"])),
    }
}

pub(crate) fn result(report: &Value) -> Result<Vec<String>> {
    anyhow::ensure!(
        report["provenOptimal"] != true || report["optimalityProof"].is_object(),
        "没有对应的完整证明凭据，不能标记为最优"
    );
    let best = &report["best"];
    let shifts = best["shifts"].as_array().context("缺少基建排班明细")?;
    let mut lines = Vec::new();
    if let Some(proof) = report["optimalityProof"].as_object() {
        let exact = report["provenOptimal"] == true;
        anyhow::ensure!(
            !exact
                || (report["replay"]["verified"] == true
                    && proof.get("complete").is_some_and(|v| v == true)
                    && proof.get("certificate").is_some_and(Value::is_object)),
            "此基建规划器未生成完整的证明凭据。请在「构建版本」切回当前构建后重试。"
        );
        let lower = proof.get("lowerBound").and_then(Value::as_i64);
        let upper = proof.get("upperBound").and_then(Value::as_i64);
        let gap = proof.get("objectiveGap").and_then(Value::as_i64);
        let inspected = proof.get("evaluated").and_then(Value::as_u64).unwrap_or(0);
        let finite =
            |number: Option<i64>| number.map_or("未知".into(), |value| value.to_string());
        if exact {
            lines.push(format!(
                "配置内已证明最优 · 得分 {} · 复演一致",
                finite(lower)
            ));
        } else if proof
            .get("primaryObjectiveProven")
            .is_some_and(|v| v == true)
        {
            lines.push(format!(
                "主目标 {} 已封顶 · 平手排名尚未证明",
                finite(lower)
            ));
        } else {
            let stop = if proof.get("termination").and_then(Value::as_str) == Some("deadline") {
                "时限内"
            } else {
                "转移限额内"
            };
            lines.push(format!(
                "{stop}未证明最优 · 下界 {} / 上界 {} · 尚可能提高 {}",
                finite(lower),
                finite(upper),
                finite(gap)
            ));
        }
        lines.push(format!(
            "核对 {inspected} 次班次转移 · 固定布局、配置和收工策略，不是实机结果"
        ));
        if !exact {
            if let Some(reason) = proof.get("workUnavailableReason").and_then(Value::as_str) {
                lines.push(format!("工时界未启用：{reason}。仍使用可核对的较宽上界。"));
            }
        }
        if proof.get("selected").and_then(Value::as_str) == Some("beam") {
            lines.push("显示的是另一路常规规划；未计入证明下界。".into());
        }
    }
    for (title, key) in [
        ("龙门币", "netLmd"),
        ("经验", "netExp"),
        ("合成玉", "netOrundum"),
    ] {
        let planned = best[key].as_i64().context("缺少计划产出")?;
        let baseline = report["baseline"][key].as_i64().context("缺少原排班产出")?;
        lines.push(format!(
            "{title}　预计净收益 {planned}　·　原排班 {baseline}　·　变化 {:+}",
            planned.saturating_sub(baseline)
        ));
    }
    if report["optimalityProof"].is_null() {
        lines.insert(0, daily::confidence(report).into());
    }
    lines.insert(0, daily::workload(report));
    lines.insert(0, daily::period(report));
    lines.extend(jade::costs(report));
    let visits = daily::visits(report, shifts)?;
    if visits.is_empty() {
        lines.push("此规划区间内没有安排上线。".into());
    }
    for (at, entries) in visits {
        lines.push(format!("{}（本地时间）", daily::when(at)));
        lines.extend(entries);
    }
    Ok(lines)
}

use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::Button,
};

use crate::{
    Desktop, Page, backend,
    commands::Tool,
    reports::Report,
    save_profiles::Slot,
    tasks::TaskCommand,
    window::{button, card, choice as option_button},
};

pub(crate) struct PlannerUi {
    slot: Option<String>,
    saves_open: bool,
    options_open: bool,
    objective: usize,
    hours: usize,
    visit: usize,
    production: usize,
    natural_drones: usize,
    per_visit: usize,
    reserve: usize,
    effort: usize,
    panel: usize,
    metric: usize,
    resume: Option<Value>,
    jade: jade::Selection,
    quote: bool,
    staffing: usize,
    morning: usize,
    evening: usize,
    clock_edit: Option<bool>,
    pending: Option<PlanKey>,
    daily: Option<Daily>,
    previous: Option<Daily>,
    origin: usize,
    inspect: bool,
}

impl Default for PlannerUi {
    fn default() -> Self {
        Self {
            slot: None,
            saves_open: false,
            options_open: false,
            objective: 2,
            hours: 1,
            visit: 1,
            production: 2,
            natural_drones: 0,
            per_visit: 0,
            reserve: 0,
            effort: 1,
            panel: 0,
            metric: 0,
            resume: None,
            jade: Default::default(),
            quote: false,
            staffing: 1,
            morning: 7 * 60 + 30,
            evening: 20 * 60 + 30,
            clock_edit: None,
            pending: None,
            daily: None,
            previous: None,
            origin: 0,
            inspect: false,
        }
    }
}

const GOALS: &[&str] = &["缺钱", "缺经验", "均衡"];
const HOURS: &[&str] = &["24 小时", "48 小时", "72 小时"];
const VISITS: &[&str] = &[
    "一天一次",
    "早晚两次",
    "每 6 小时",
    "每 8 小时",
    "每 12 小时",
    "每 24 小时",
];
const PRODUCTION: &[&str] = &["默认", "沿用现有", "自动分配", "赤金", "作战录像"];
const DRONES: &[&str] = &[
    "不使用",
    "只花已恢复量",
    "30 架",
    "60 架",
    "120 架",
    "200 架",
];
const PER_VISIT: &[&str] = &["由方案分配", "10 架", "30 架", "60 架"];
const RESERVES: &[&str] = &["不预留", "10 架", "30 架", "60 架"];
const EFFORT: &[&str] = &["仅限次数", "100 分", "500 分", "1000 分"];
const STAFFING: &[&str] = &["收益优先", "少动一点", "不换人"];

fn clock_text(minute: usize) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl PlannerUi {
    fn clock_choice(&self, cx: &mut Context<Desktop>, first: bool, enabled: bool) -> Div {
        let selected = if first { self.morning } else { self.evening };
        let (id, title, presets) = if first {
            ("planner-first", "第一次", [390, 450, 480, 540, 600, 720])
        } else if self.visit == 0 {
            ("planner-once", "每天", [450, 540, 720, 1080, 1230, 1410])
        } else {
            ("planner-second", "第二次", [1080, 1140, 1230, 1260, 1320, 1410])
        };
        let editing = self.clock_edit == Some(first);
        let menu = if first { "planner-edit-first" } else { "planner-edit-second" };
        let mut row = div().flex().flex_wrap().items_center().gap_2()
            .child(div().w(px(108.)).text_sm().child(format!("{title}  {}", clock_text(selected))));
        if editing {
            for (index, (text, delta)) in [
                ("−1 小时", -60), ("−15 分", -15), ("−1 分", -1),
                ("+1 分", 1), ("+15 分", 15), ("+1 小时", 60),
            ].into_iter().enumerate() {
                row = row.child(Button::new((id, index)).label(text).rounded_full().disabled(!enabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.tasks.busy() { return; }
                        let state = &mut this.planner;
                        let time = if first { &mut state.morning } else { &mut state.evening };
                        *time = (*time as i32 + delta).rem_euclid(1440) as usize;
                        cx.notify();
                    })));
            }
        } else {
            for (index, minute) in presets.into_iter().enumerate() {
                let button = Button::new((id, index)).label(clock_text(minute)).disabled(!enabled);
                let button = option_button(button, selected == minute, cx);
                row = row.child(button.on_click(cx.listener(move |this, _, _, cx| {
                    if this.tasks.busy() { return; }
                    if first { this.planner.morning = minute; } else { this.planner.evening = minute; }
                    cx.notify();
                })));
            }
        }
        row.child(button(menu, if editing { "完成" } else { "微调" }, editing, enabled)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.planner.clock_edit = (!editing).then_some(first);
                cx.notify();
            })))
    }

    fn overlapping_visits(&self) -> bool {
        self.visit == 1 && self.morning == self.evening
    }

    fn config(&self) -> Value {
        use serde_json::json;
        let mut config = json!({
            "objective": (["lmd", "experience", "balanced"][self.objective]),
            "hours": ([24, 48, 72][self.hours]),
            "default_production": ([None, Some("keep"), Some("auto"), Some("gold"), Some("experience")][self.production]),
            "drain_natural_drones": self.natural_drones == 1,
            "max_drones": ([0, 0, 30, 60, 120, 200][self.natural_drones]),
            "max_drones_per_shift": if self.natural_drones > 0 {
                [None, Some(10), Some(30), Some(60)][self.per_visit]
            } else { None },
            "daily": {
                "reserve_drones": if self.natural_drones > 0 { [0, 10, 30, 60][self.reserve] } else { 0 },
                "cost_per_room": if self.staffing == 1 { [0, 100, 500, 1000][self.effort] } else { 0 },
            },
            "change_staff": self.staffing != 2,
        });
        if self.origin == 1 {
            config["start"] = json!(Local::now().timestamp());
        }
        if self.visit < 2 {
            let mut times = vec![clock_text(self.evening)];
            if self.visit == 1 {
                times.push(clock_text(self.morning));
                times.sort();
            }
            config["visit_schedule"] = json!({
                "weekdays": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"],
                "times": times,
                "utc_offset_minutes": Local::now().offset().local_minus_utc() / 60,
            });
        } else {
            config["shift_hours"] = json!([6, 8, 12, 24][self.visit - 2]);
        }
        if self.staffing == 1 {
            config["max_staff_rooms_per_shift"] = json!(1);
            config["max_total_staff_room_changes"] = json!(4);
        }
        config
    }
}

fn choice(
    cx: &mut Context<Desktop>,
    title: &'static str,
    options: &'static [&'static str],
    selected: usize,
    enabled: bool,
    set: fn(&mut PlannerUi, usize),
) -> Div {
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap_2()
        .child(div().w(px(108.)).text_sm().child(title))
        .child(
            div()
                .flex_1()
                .min_w(px(158.))
                .flex()
                .flex_wrap()
                .gap_2()
                .children(options.iter().enumerate().map(|(index, label)| {
                    let control = Button::new((title, index)).compact().px_3().label(*label).disabled(!enabled);
                    let control = option_button(control, index == selected, cx);
                    control.on_click(cx.listener(move |this, _, _, cx| {
                        if !this.tasks.busy() {
                            set(&mut this.planner, index);
                            cx.notify();
                        }
                    }))
                })),
        )
}

impl Desktop {
    pub(crate) fn plan_active_base(&mut self, cx: &mut Context<Self>) {
        self.planner.slot = None;
        self.planner.inspect = false;
        self.planner.saves_open = false;
        self.navigate(Page::Planner, cx);
    }

    fn planner_slot(&self) -> &Slot {
        self.planner
            .slot
            .as_ref()
            .and_then(|id| {
                self.profiles
                    .slots
                    .iter()
                    .find(|s| &s.id == id && !s.removed)
            })
            .unwrap_or_else(|| self.profiles.active())
    }

    fn planner_slot_running(&self, slot: &Slot) -> bool {
        self.service
            .as_ref()
            .is_some_and(|service| service.work == slot.work_dir(&self.repo))
    }

    pub(crate) fn plan_command(&mut self, prove: bool) -> Result<TaskCommand> {
        anyhow::ensure!(
            self.profile_error.is_none(),
            "无法读取存档列表，请在存档页检查后重试"
        );
        let relock = self.planner.inspect && self.planner.panel == 1 && !prove;
        anyhow::ensure!(
            relock || self.planner.resume.is_some() || !self.planner.overlapping_visits(),
            "两次上线时间相同，请微调其中一个或改为一天一次"
        );
        let slot = self.planner_slot();
        let release = self.release().context("请先准备本机游戏资源，再运行规划")?;
        let mut cmd = backend::tool_command(&self.repo, "base-plan", &["tmp", "temp"])?;
        let dir = backend::report_dir(&self.repo, "base-plan")?;
        let config = dir.join("planner-config.json");
        let locked_plan = if relock {
            Some(self.current_daily().context("原方案已失效，请重新规划")?)
        } else {
            None
        };
        let confirmed = locked_plan.map(Daily::resume_for_locks).transpose()?.flatten();
        let mut settings = if let Some(request) = confirmed.as_ref().or(self.planner.resume.as_ref()) {
            let plan = self.current_daily().context("原方案已失效，请重新规划")?;
            anyhow::ensure!(
                !prove && plan.report["replay"]["verified"] == true,
                "只能从已复演的日常方案续排"
            );
            let request_path = dir.join("resume-day.json");
            std::fs::write(&request_path, serde_json::to_vec_pretty(request)?)?;
            cmd.arg("--resume-day").arg(request_path);
            let prior = &plan.report["continuation"]["priorSettings"];
            if prior.is_object() && request["current"] != true {
                prior.clone()
            } else {
                plan.report["configuration"].clone()
            }
        } else if let Some(plan) = locked_plan {
            plan.report["configuration"].clone()
        } else {
            self.planner.config()
        };
        settings["daily"]["timeline"] = Value::Bool(!prove);
        if let Some(plan) = self.current_daily() {
            plan.apply_locks(&mut settings);
            if self.planner.quote {
                anyhow::ensure!(
                    plan.report["continuation"].is_null(),
                    "续排期间不重新发放材料额度，请从调整计划开始一份新的日常方案"
                );
                self.planner.jade.apply(plan, &mut settings)?;
            }
        } else {
            anyhow::ensure!(!self.planner.quote, "存档已切换，请先运行日常排班");
        }
        std::fs::write(&config, serde_json::to_vec_pretty(&settings)?)?;
        cmd.arg("--package")
            .arg(&release.package)
            .arg("--config")
            .arg(&config);
        if let Some(service) = self
            .service
            .as_ref()
            .filter(|s| s.work == slot.work_dir(&self.repo))
        {
            anyhow::ensure!(!prove, "在线快照只用于日常排班");
            anyhow::ensure!(!service.stopping, "服务正在结束，请稍后刷新");
            let mut query = backend::desktop_job(&self.repo, "base-snapshot")?;
            service.bind_manage_command(&mut query);
            cmd.args(["--save", "-"]);
            self.planner.pending = Some(self.plan_key()?);
            return Ok(TaskCommand::json_with_input(
                move || {
                    let reply = query.output().context("读取在线快照失败，请刷新")?;
                    anyhow::ensure!(
                        reply.status.code() != Some(3),
                        "请先进入基建，建成至少一间制造站或贸易站，再刷新。旧版服务请先更新后使用在线排班。"
                    );
                    anyhow::ensure!(
                        reply.status.success()
                            && !reply.stdout.is_empty()
                            && reply.stdout.len() <= 260 * 1024,
                        "本窗口服务未返回完整基建快照，请确认仍在运行后再刷新。"
                    );
                    Ok((cmd, reply.stdout))
                },
                dir,
                Report::OnSuccess(Self::receive_daily),
            ));
        }
        let expected = slot.snapshot_path(&self.repo);
        anyhow::ensure!(expected.is_file(), "此存档还没有本机数据，请进入基建后再试");
        let snapshot = backend::local(&crate::path_text(&expected))?;
        anyhow::ensure!(
            snapshot == expected && snapshot.is_file(),
            "存档快照不在 DoctorateNext 目录内"
        );
        cmd.arg("--snapshot-db").arg(snapshot);
        if prove {
            cmd.args([
                "--prove-optimal",
                "--proof-budget",
                "2000",
                "--proof-time-ms",
                "30000",
            ]);
        }
        let report = if prove {
            Report::Planner
        } else {
            self.planner.pending = Some(self.plan_key()?);
            Report::OnSuccess(Self::receive_daily)
        };
        Ok(TaskCommand::json(cmd, dir, report))
    }

    pub(crate) fn render_planner(&self, cx: &mut Context<Self>) -> Div {
        let p = self.appearance.palette();
        let state = &self.planner;
        let slot = self.planner_slot();
        let busy = self.tasks.busy();
        let proof_available = state.options_open
            && !self.planner_slot_running(slot)
            && (state.staffing != 1 || state.effort == 0)
            && (state.natural_drones == 0 || state.reserve == 0)
            && self
                .current_daily()
                .is_none_or(|plan| plan.locks.is_empty());
        if state.inspect
            && let Some(plan) = self.current_daily()
        {
            return self.render_daily(plan, cx);
        }
        let status = if self.profile_error.is_some() {
            Some(("无法读取存档列表。", "查看存档", Page::SaveLibrary))
        } else if !self.planner_slot_running(slot) && !slot.snapshot_path(&self.repo).is_file() {
            Some((
                "此存档还没有本机数据。用它进入游戏后再试，或选择其他存档。",
                "查看存档",
                Page::SaveLibrary,
            ))
        } else if self.release().is_err() {
            Some(("尚未准备游戏资源。", "管理本机资源", Page::Releases))
        } else {
            None
        };
        let selector = button(
            "planner-choose-save",
            format!(
                "{}{}  {}",
                slot.name,
                if slot.id == self.profiles.active().id {
                    "（当前）"
                } else {
                    ""
                },
                if state.saves_open { "▴" } else { "▾" },
            ),
            false,
            !busy,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.planner.saves_open = !this.planner.saves_open;
            cx.notify();
        }));
        let slots = state.saves_open.then(|| {
            div()
                .id("planner-saves-list")
                .max_h(px(130.))
                .overflow_y_scroll()
                .child(
                    div().flex().flex_wrap().gap_2().children(
                        self.profiles
                            .slots
                            .iter()
                            .filter(|s| !s.removed)
                            .enumerate()
                            .map(|(index, option)| {
                                let selected = option.id == slot.id;
                                let choice_id = option.id.clone();
                                let active = option.id == self.profiles.active().id;
                                let control = Button::new(("planner-save-option", index))
                                    .label(format!(
                                        "{}{}",
                                        option.name,
                                        if active { "（当前）" } else { "" }
                                    ))
                                    .disabled(busy);
                                let control = option_button(control, selected, cx);
                                control.on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.tasks.busy() {
                                        this.planner.slot = if active {
                                            None
                                        } else {
                                            Some(choice_id.clone())
                                        };
                                        this.planner.saves_open = false;
                                        cx.notify();
                                    }
                                }))
                            }),
                    ),
                )
        });
        card(
            cx,
            "基建排班",
            if self.planner_slot_running(slot) {
                "游戏可继续运行。读取本窗口服务已提交的基建状态，只推算，不写回。"
            } else {
                "按存档时钟和当前布局推算，不改存档。上线时间使用本地时间。"
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .bg(p.secondary_container)
                .rounded(px(18.))
                .px_4()
                .py_3()
                .gap_3()
                .flex_wrap()
                .child(div().text_sm().text_color(p.on_secondary_container)
                    .font_weight(gpui::FontWeight::SEMIBOLD).child("规划存档"))
                .child(selector)
                .when(self.current_daily().is_some(), |row| row.child(
                    button("planner-last", "查看上次方案", false, !busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.planner.inspect = true;
                            cx.notify();
                        })),
                )),
        )
        .when_some(slots, |page, slots| page.child(slots))
        .when(!state.options_open, |page| page
        .child(choice(cx, "上线频率", VISITS, state.visit, !busy, |s, i| {
            s.visit = i;
            s.clock_edit = None;
            if i == 0 {
                s.staffing = 1;
                s.hours = s.hours.max(1);
            }
        }))
        .when(state.visit == 1, |page| page.child(state.clock_choice(cx, true, !busy)))
        .when(state.visit < 2, |page| page.child(state.clock_choice(cx, false, !busy)))
        .child(choice(cx, "收益目标", GOALS, state.objective, !busy, |s, i| s.objective = i))
        .child(choice(cx, "干员换班", STAFFING, state.staffing, !busy, |s, i| s.staffing = i))
        .when(state.staffing == 1, |page| page.child(div().text_xs()
            .text_color(p.muted)
            .child(format!("每班最多调 1 间，全程最多 4 房次。每调一间：{}（只影响排序）。", EFFORT[state.effort])))))
        .child(div().flex().items_center().flex_wrap().gap_3()
            .rounded(px(18.)).bg(p.surface).p_3()
            .child(button("planner-expand-options", if state.options_open { "返回上线时间" } else { "更多设置" }, false, !busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.planner.options_open = !this.planner.options_open;
                    cx.notify();
                })))
            .child(div().text_sm().text_color(p.muted).child(if state.options_open {
                format!("{} · {} · {}", VISITS[state.visit], GOALS[state.objective], STAFFING[state.staffing])
            } else {
                format!("{} · {} · 无人机：{}", HOURS[state.hours], PRODUCTION[state.production], DRONES[state.natural_drones])
            })))
        .when(state.options_open, |page| {
            page.child(choice(cx, "起点", &["存档时钟", "现在（本地）"], state.origin, !busy, |s, i| s.origin = i))
            .when(state.visit == 0, |page| page.child(choice(cx, "规划时长", &["48 小时", "72 小时"], state.hours.saturating_sub(1), !busy,
                |s, i| s.hours = i + 1)))
            .when(state.visit != 0, |page| page.child(choice(cx, "规划时长", HOURS, state.hours, !busy, |s, i| s.hours = i)))
            .child(choice(
                cx,
                "制造站生产",
                PRODUCTION,
                state.production,
                !busy,
                |s, i| s.production = i,
            ))
            .child(choice(
                cx,
                "无人机 · 全程预算",
                DRONES,
                state.natural_drones,
                !busy,
                |s, i| s.natural_drones = i,
            ))
            .when(state.natural_drones != 0, |page| page
                .child(choice(cx, "单次上限", PER_VISIT, state.per_visit, !busy, |s, i| s.per_visit = i))
                .child(choice(cx, "最低保留", RESERVES, state.reserve, !busy, |s, i| s.reserve = i)))
            .when(state.staffing == 1, |page| page.child(
                choice(cx, "每房次操作代价", EFFORT, state.effort, !busy, |s, i| s.effort = i)))
            .when(state.visit == 0, |page| page.child(div().text_xs()
                .child("一天一次至少排 48 小时，才能包括两次上线之间的生产。")))
        })
        .when_some(status, |page, (message, action, destination)| {
            page.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(message)
                    .child(
                        button("planner-blocked-action", action, false, !busy).on_click(
                            cx.listener(move |this, _, _, cx| this.navigate(destination, cx)),
                        ),
                    ),
            )
        })
        .when(state.overlapping_visits(), |page| page.child(div().text_sm()
            .text_color(p.warning)
            .child("两次上线时间相同，请微调其中一个或改为一天一次。")))
        .child(
            div().flex().flex_wrap().items_center().gap_2()
                .child(button("plan", "运行规划", true, !busy && status.is_none() && !state.overlapping_visits())
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::Plan, cx))))
                .when(proof_available, |row| row.child(button("plan-prove", "单独核验最优性", false, !busy && status.is_none() && !state.overlapping_visits()).outline()
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::ProvePlan, cx))))),
        )
        .when(proof_available, |page| page.child(div().text_xs().text_color(p.muted)
            .child("核验仅限固定布局和当前策略。软时限 30 秒、最多 2,000 次班次转移；不影响日常规划。")))
    }
}
