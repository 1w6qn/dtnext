use anyhow::{Context as _, Result};
use chrono::{DateTime, Local};
use serde_json::Value;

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
    let best = &report["best"];
    let shifts = best["shifts"].as_array().context("缺少基建排班明细")?;
    let mut lines = Vec::new();
    if let Some(proof) = report["optimalityProof"].as_object() {
        let exact = report["provenOptimal"] == true;
        anyhow::ensure!(!exact || (report["replay"]["verified"] == true
            && proof.get("complete").is_some_and(|v| v == true)
            && proof.get("certificate").is_some_and(Value::is_object)),
            "此基建规划器未生成完整的证明凭据。请在「构建版本」切回当前构建后重试。");
        let lower = proof.get("lowerBound").and_then(Value::as_i64);
        let upper = proof.get("upperBound").and_then(Value::as_i64);
        let gap = proof.get("objectiveGap").and_then(Value::as_i64);
        let inspected = proof.get("evaluated").and_then(Value::as_u64).unwrap_or(0);
        let finite = |number: Option<i64>| number.map_or("未知".into(), |value| value.to_string());
        if exact {
            lines.push(format!("配置内已证明最优 · 得分 {} · 复演一致", finite(lower)));
        } else if proof.get("primaryObjectiveProven").is_some_and(|v| v == true) {
            lines.push(format!("主目标 {} 已封顶 · 平手排名尚未证明", finite(lower)));
        } else {
            let stop = if proof.get("termination").and_then(Value::as_str) == Some("deadline") { "时限内" } else { "转移限额内" };
            lines.push(format!("{stop}未证明最优 · 下界 {} / 上界 {} · 尚可能提高 {}",
                finite(lower), finite(upper), finite(gap)));
        }
        lines.push(format!("核对 {inspected} 次班次转移 · 固定布局、配置和收工策略，不是实机结果"));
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
    let mut visit = None;
    for shift in shifts {
        for (time, actions) in [("from", "actionsAtStart"), ("through", "operationsAtEnd")] {
            let at = shift[time].as_i64().context("缺少规划时间")?;
            if visit.is_some_and(|first| first != at) {
                return Ok(lines);
            }
            let actions = shift[actions].as_array().context("缺少换班操作")?;
            if actions.is_empty() {
                continue;
            }
            if visit.is_none() {
                let when = DateTime::from_timestamp(at, 0)
                    .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_else(|| at.to_string());
                lines.push(format!("计划中首次需要操作　{when}（本地时间）"));
                visit = Some(at);
            }
            lines.extend(
                actions
                    .iter()
                    .map(|action| action_line(action, &report["assignedNames"])),
            );
        }
    }
    if visit.is_none() {
        lines.push("此规划区间内没有需要手动执行的操作。".into());
    }
    Ok(lines)
}

use gpui::{
    Context, Div, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    Disableable,
    button::{Button, ButtonVariants},
};

use crate::{
    Desktop, Page, backend,
    commands::Tool,
    reports::Report,
    save_profiles::Slot,
    tasks::TaskCommand,
    window::{button, card},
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
    staffing: usize,
}

impl Default for PlannerUi {
    fn default() -> Self {
        Self {
            slot: None,
            saves_open: false,
            options_open: false,
            objective: 0,
            hours: 1,
            visit: 1,
            production: 0,
            natural_drones: 0,
            staffing: 0,
        }
    }
}

const GOALS: &[&str] = &["龙门币", "作战录像", "均衡"];
const HOURS: &[&str] = &["24 小时", "48 小时", "72 小时"];
const VISITS: &[&str] = &["6 小时", "8 小时", "12 小时", "24 小时"];
const PRODUCTION: &[&str] = &["默认", "沿用现有", "自动分配", "赤金", "作战录像"];
const DRONES: &[&str] = &["不使用", "只用自然恢复量"];
const STAFFING: &[&str] = &["允许换班", "保持干员不变"];

impl PlannerUi {
    fn config(&self) -> Value {
        serde_json::json!({
            "objective": (["lmd", "experience", "balanced"][self.objective]),
            "hours": ([24, 48, 72][self.hours]),
            "shift_hours": ([6, 8, 12, 24][self.visit]),
            "default_production": ([None, Some("keep"), Some("auto"), Some("gold"), Some("experience")][self.production]),
            "drain_natural_drones": self.natural_drones == 1,
            "change_staff": self.staffing == 0,
        })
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
        .flex_col()
        .gap_1()
        .child(title)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(options.iter().enumerate().map(|(index, label)| {
                    let control = Button::new((title, index)).label(*label).disabled(!enabled);
                    let control = if index == selected {
                        control.primary()
                    } else {
                        control
                    };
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

    pub(crate) fn plan_command(&self, prove: bool) -> Result<TaskCommand> {
        anyhow::ensure!(
            self.profile_error.is_none(),
            "无法读取存档列表，请在存档页检查后重试"
        );
        let slot = self.planner_slot();
        anyhow::ensure!(
            !self.planner_slot_running(slot),
            "请先正常停止使用此存档的本机服务，再运行规划"
        );
        let expected = slot.snapshot_path(&self.repo);
        anyhow::ensure!(expected.is_file(), "此存档还没有本机数据，请进入游戏后再试");
        let snapshot = backend::local(&crate::path_text(&expected))?;
        anyhow::ensure!(
            snapshot == expected && snapshot.is_file(),
            "存档快照不在 DoctorateNext 目录内"
        );
        let release = self.release().context("请先准备本机游戏资源，再运行规划")?;
        let mut cmd = backend::tool_command(&self.repo, "base-plan", &["tmp", "temp"])?;
        let dir = backend::report_dir(&self.repo, "base-plan")?;
        let config = dir.join("planner-config.json");
        std::fs::write(&config, serde_json::to_vec_pretty(&self.planner.config())?)?;
        cmd.arg("--snapshot-db")
            .arg(snapshot)
            .arg("--package")
            .arg(&release.package)
            .arg("--config")
            .arg(config);
        if prove {
            cmd.args(["--prove-optimal", "--proof-budget", "2000", "--proof-time-ms", "30000"]);
        }
        Ok(TaskCommand::json(cmd, dir, Report::Planner))
    }

    pub(crate) fn render_planner(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.planner;
        let slot = self.planner_slot();
        let busy = self.tasks.busy();
        let status = if self.profile_error.is_some() {
            Some(("无法读取存档列表。", "查看存档", Page::SaveLibrary))
        } else if self.planner_slot_running(slot) {
            Some((
                "请先停止使用此存档的本机服务，或切换规划存档。",
                "查看本机服务",
                Page::Server,
            ))
        } else if !slot.snapshot_path(&self.repo).is_file() {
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
                                let control = if selected { control.primary() } else { control };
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
            "离线基建规划",
            "基于存档当前布局计算收益，不更改存档或建筑。",
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .flex_wrap()
                .child("规划存档")
                .child(selector),
        )
        .when_some(slots, |page, slots| page.child(slots))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    button(
                        "planner-expand-options",
                        if state.options_open {
                            "▴ 收起配置"
                        } else {
                            "▾ 展开配置"
                        },
                        false,
                        !busy,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.planner.options_open = !this.planner.options_open;
                        cx.notify();
                    })),
                )
                .when(!state.options_open, |row| {
                    row.child(format!(
                        "{} · {} · 每 {} 上线",
                        GOALS[state.objective], HOURS[state.hours], VISITS[state.visit],
                    ))
                }),
        )
        .when(state.options_open, |page| {
            page.child(choice(
                cx,
                "收益目标",
                GOALS,
                state.objective,
                !busy,
                |s, i| s.objective = i,
            ))
            .child(choice(
                cx,
                "规划时长",
                HOURS,
                state.hours,
                !busy,
                |s, i| s.hours = i,
            ))
            .child(choice(
                cx,
                "每次上线间隔",
                VISITS,
                state.visit,
                !busy,
                |s, i| s.visit = i,
            ))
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
                "无人机",
                DRONES,
                state.natural_drones,
                !busy,
                |s, i| s.natural_drones = i,
            ))
            .child(choice(
                cx,
                "干员换班",
                STAFFING,
                state.staffing,
                !busy,
                |s, i| s.staffing = i,
            ))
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
        .child(
            div().flex().flex_wrap().items_center().gap_2()
                .child(button("plan", "运行规划", true, !busy && status.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::Plan, cx))))
                .child(button("plan-prove", "证明最优", false, !busy && status.is_none()).outline()
                    .on_click(cx.listener(|this, _, _, cx| this.run(Tool::ProvePlan, cx)))),
        )
        .child(div().text_xs().text_color(self.appearance.palette().muted)
            .child("证明固定布局和上线策略内的最优。软时限 30 秒、最多 2,000 次班次转移；未证明时显示上下界。"))
    }
}
