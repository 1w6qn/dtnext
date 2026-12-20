//! 一次上线合并前一班的收货和下一班的换人；班次卡与工具报告共用同一份复演数据。
use std::{collections::BTreeMap, path::PathBuf};

use super::*;

#[derive(PartialEq)]
pub(super) struct PlanKey {
    slot: String,
    package: PathBuf,
    server: Option<u32>,
}

pub(super) struct Daily {
    key: PlanKey,
    pub(super) report: Value,
    pub(super) locks: super::locks::Locks,
    pub(super) visits: Vec<(i64, Vec<String>)>,
    pub(super) index: usize,
    detailed: bool,
    pub(super) picker: super::picker::Picker,
    pub(super) actual: std::collections::BTreeSet<usize>,
}

pub(super) fn when(at: i64) -> String {
    DateTime::from_timestamp(at, 0)
        .map(|t| t.with_timezone(&Local).format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| at.to_string())
}

pub(super) fn period(report: &Value) -> String {
    let date = |key: &str| {
        report[key]
            .as_i64()
            .map(when)
            .unwrap_or_else(|| "未知".into())
    };
    format!(
        "{} {} · 计划 {} 至 {}",
        if report["liveStateVersion"].is_u64() {
            "在线快照"
        } else {
            "存档时钟"
        },
        date("savedBuildingTs"),
        date("startTs"),
        date("endTs")
    )
}

pub(super) fn confidence(report: &Value) -> &'static str {
    if report["replay"]["verified"] == true && report["replay"]["scope"] == "offline_building_rules"
    {
        "离线复演可行 · 产出是估算，未证明最优"
    } else {
        "仅估算 · 尚未通过离线复演"
    }
}

pub(super) fn workload(report: &Value) -> String {
    let counts = &report["best"]["workload"];
    format!(
        "上线操作 {} 次 · 换班 {} 房次 · 共 {} 步",
        label(&counts["visitsWithActions"]),
        label(&counts["staffRoomChanges"]),
        label(&report["replay"]["best"]["actions"])
    )
}

pub(super) fn operators(list: &Value) -> Vec<i64> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .filter(|id| *id > 0)
        .collect()
}

fn handover(item: &Value, names: &Value) -> String {
    let before = operators(&item["before"]);
    let after = operators(&item["after"]);
    let room = label(&item["slot"]);
    let diff = |ids: &[i64], skip: &[i64]| {
        ids.iter()
            .filter(|id| !skip.contains(id))
            .map(|id| {
                names
                    .get(id.to_string())
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("干员 #{id}"))
            })
            .collect::<Vec<_>>()
            .join("、")
    };
    let enter = diff(&after, &before);
    let leave = diff(&before, &after);
    match (enter.is_empty(), leave.is_empty()) {
        (true, true) => format!("{room} · 调整站位：{}", diff(&after, &[])),
        (true, false) => format!("{room} · 下岗 {leave}"),
        (false, true) => format!("{room} · 上岗 {enter}"),
        _ => format!("{room} · 下岗 {leave} → 上岗 {enter}"),
    }
}

pub(super) fn visits(report: &Value, shifts: &[Value]) -> Result<BTreeMap<i64, Vec<String>>> {
    let mut visits: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let changes = &report["replay"]["best"]["handovers"];
    let names = &report["assignedNames"];
    for shift in shifts {
        for (time, actions, flag) in [
            ("from", "actionsAtStart", "visitAtStart"),
            ("through", "operationsAtEnd", "visitAtEnd"),
        ] {
            let at = shift[time].as_i64().context("缺少规划时间")?;
            let actions = shift[actions].as_array().context("缺少换班操作")?;
            if shift[flag] != true && actions.is_empty() {
                continue;
            }
            let entries = visits.entry(at).or_default();
            let handovers = changes
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| time == "from" && item["at"].as_i64() == Some(at))
                .map(|item| handover(item, names))
                .collect::<Vec<_>>();
            let mut replaced = false;
            for action in actions {
                if action["route"] == "/building/assignChar" && !handovers.is_empty() {
                    if !replaced {
                        entries.extend(handovers.iter().cloned());
                        replaced = true;
                    }
                } else {
                    entries.push(action_line(action, names));
                }
            }
        }
    }
    for entries in visits.values_mut() {
        if entries.is_empty() {
            entries.push("本次无需操作，沿用当前排班。".into());
        }
    }
    Ok(visits)
}

impl Desktop {
    pub(super) fn plan_key(&self) -> Result<PlanKey> {
        Ok(PlanKey {
            slot: self.planner_slot().id.clone(),
            package: self.release()?.package.clone(),
            server: self
                .service
                .as_ref()
                .filter(|service| service.work == self.planner_slot().work_dir(&self.repo))
                .map(|service| service.id()),
        })
    }

    pub(super) fn current_daily(&self) -> Option<&Daily> {
        let key = self.plan_key().ok()?;
        self.planner.daily.as_ref().filter(|plan| plan.key == key)
    }

    pub(super) fn receive_daily(&mut self, report: &Value) -> Result<Vec<String>> {
        let key = self.planner.pending.take().context("基建请求已经失效")?;
        anyhow::ensure!(self.plan_key()? == key, "存档或资源已切换，请重新生成方案");
        let lines = result(report)?;
        let shifts = report["best"]["shifts"].as_array().context("缺少排班")?;
        let visits = visits(report, shifts)?.into_iter().collect::<Vec<_>>();
        // 通用图表会自动把当前页切到「执行摘要」，日常结果优先留在逐班操作卡。
        self.tasks.visual = None;
        let same_window = self.current_daily().is_some_and(|prior| {
            report["snapshotDigest"].is_string()
                && report["replay"]["verified"] == true
                && prior.report["replay"]["verified"] == true
                && [
                    "snapshotDigest",
                    "contentHash",
                    "startTs",
                    "endTs",
                    "continuation",
                ]
                .iter()
                .all(|&key| report[key] == prior.report[key])
        });
        let locks = self
            .current_daily()
            .map(|plan| plan.locks.clone())
            .unwrap_or_default();
        self.planner.previous = if same_window {
            self.planner.daily.take()
        } else {
            None
        };
        self.planner.daily = Some(Daily {
            key,
            locks,
            report: report.clone(),
            visits,
            index: 0,
            detailed: false,
            picker: Default::default(),
            actual: Default::default(),
        });
        self.planner.panel = 0;
        self.planner.inspect = true;
        Ok(lines)
    }

    pub(super) fn render_daily(&self, plan: &Daily, cx: &mut Context<Self>) -> Div {
        if self.planner.panel == 1 {
            return self.render_locks(plan, cx);
        }
        if self.planner.panel == 2 {
            return self.render_timeline(plan, cx);
        }
        if self.planner.panel == 3 {
            return self.render_resume(plan, cx);
        }
        if self.planner.panel == 4 {
            return self.render_orundum(plan, cx);
        }
        if matches!(self.planner.panel, 5 | 6) {
            return self.render_staff_picker(plan, self.planner.panel == 5, cx);
        }
        let report = &plan.report;
        let visits = &plan.visits;
        let i = plan.index;
        let muted = self.appearance.palette().muted;
        let done = !self.tasks.busy();
        let title = match visits.get(i) {
            Some((at, _)) => format!("{} · {} / {} 次上线", when(*at), i + 1, visits.len()),
            None => "本时段没有安排上线".to_owned(),
        };
        let step = |this: &mut Desktop, forward: bool| {
            if let Some(plan) = &mut this.planner.daily {
                plan.actual.clear();
                plan.detailed = false;
                plan.index = if forward {
                    (plan.index + 1).min(plan.visits.len().saturating_sub(1))
                } else {
                    plan.index.saturating_sub(1)
                };
            }
        };
        card(
            cx,
            title,
            format!("{} · {}", self.planner_slot().name, period(report)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    button("plan-back", "调整计划", false, done).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.planner.inspect = false;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("plan-prev", "上一次", false, i > 0).on_click(cx.listener(
                        move |this, _, _, cx| {
                            step(this, false);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("plan-next", "下一次", true, i + 1 < visits.len()).on_click(
                        cx.listener(move |this, _, _, cx| {
                            step(this, true);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .when_some(report["continuation"]["at"].as_i64(), |page, at| {
            let mode = if report["continuation"]["current"] == true {
                "按实际存档"
            } else {
                "按确认记录"
            };
            page.child(
                div()
                    .text_sm()
                    .child(format!("{} {mode}续排；以下只计剩余时段。", when(at))),
            )
        })
        .when(
            report["endTs"]
                .as_i64()
                .is_some_and(|end| Local::now().timestamp() > end),
            |page| {
                page.child(div().text_sm().text_color(self.appearance.palette().warning)
                .child("本地时间已过计划末期。如按现实时间安排，请在更多设置中选择「现在」再算。"))
            },
        )
        .when(plan.conflicts(), |page| {
            page.child(
                div()
                    .text_sm()
                    .child("现方案与锁定冲突。请按新约束重排后再操作。"),
            )
        })
        .when_some(
            visits.get(i).filter(|_| !plan.conflicts()),
            |page, (at, rows)| {
                let prior = report["best"]["shifts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|shift| shift["through"].as_i64() == Some(*at))
                    .and_then(|shift| shift["operationsAtEnd"].as_array())
                    .map_or(0, Vec::len);
                // 收货和连续交单可能占满卡片；有后续换班时优先把换人露出来。
                let foldable = prior > 2 && prior < rows.len();
                let skip = if foldable && !plan.detailed { prior } else { 0 };
                page.when(foldable, |page| {
                    let label = if plan.detailed {
                        "收起前序操作".to_owned()
                    } else {
                        format!("换班前先完成 {prior} 步 · 查看顺序")
                    };
                    page.child(
                        button("plan-details", label, false, true).on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(plan) = &mut this.planner.daily {
                                    plan.detailed = !plan.detailed;
                                    cx.notify();
                                }
                            },
                        )),
                    )
                })
                .child(
                    div()
                        .id((
                            if skip == 0 {
                                "handover"
                            } else {
                                "handover-folded"
                            },
                            i,
                        ))
                        .max_h(px(210.))
                        .overflow_y_scroll()
                        .child(
                            div().flex().flex_col().gap_2().children(
                                rows.iter()
                                    .skip(skip)
                                    .map(|row| div().text_sm().child(row.clone())),
                            ),
                        ),
                )
            },
        )
        .child(div().flex().flex_wrap().items_center().gap_2()
            .when(i + 1 < visits.len(), |bar| bar.child(
                button("plan-resume", "按实际换班续排", false, done)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.planner.panel = 3;
                        cx.notify();
                    })),
            ))
            .child(menu_with_trigger(
                button("plan-tools", "方案工具", false, done),
                vec![
                    (1, "锁定干员、房间或配方".into(), done),
                    (2, "查看库存曲线".into(), done),
                    (4, "计算搓玉成本".into(), done && report["continuation"].is_null()),
                ],
                None,
                cx,
                |this, panel, _, _| this.planner.panel = panel,
            )))
        .when_some(visits.get(i), |page, (at, _)| {
            page.child(
                div()
                    .text_sm()
                    .child(super::timeline::at_visit(report, *at)),
            )
        })
        .children(
            super::jade::costs(report)
                .into_iter()
                .map(|v| div().text_sm().child(v)),
        )
        .child(div().text_sm().child(workload(report)))
        .when_some(self.planner.previous.as_ref(), |page, prior| {
            let delta = |key: &str| {
                report["best"][key]
                    .as_i64()
                    .unwrap_or_default()
                    .saturating_sub(prior.report["best"][key].as_i64().unwrap_or_default())
            };
            let rooms = |r: &Value| {
                r["best"]["workload"]["staffRoomChanges"]
                    .as_i64()
                    .unwrap_or_default()
            };
            page.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        button("compare-previous", "切换对照方案", false, done).on_click(
                            cx.listener(|this, _, _, cx| {
                                let plans = &mut this.planner;
                                if let (Some(shown), Some(other)) =
                                    (&plans.daily, &mut plans.previous)
                                {
                                    other.locks = shown.locks.clone();
                                    std::mem::swap(&mut plans.daily, &mut plans.previous);
                                    plans.panel = 0;
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                    .child(div().text_sm().child(format!(
                        "同一快照、时段：龙门币 {:+} · 经验 {:+} · 合成玉 {:+} · 房次 {:+}",
                        delta("netLmd"),
                        delta("netExp"),
                        delta("netOrundum"),
                        rooms(report).saturating_sub(rooms(&prior.report))
                    ))),
            )
        })
        .child(
            div().flex().flex_wrap().gap_3().children(
                [
                    ("龙门币", "netLmd"),
                    ("经验", "netExp"),
                    ("合成玉", "netOrundum"),
                ]
                .into_iter()
                .map(|(title, key)| {
                    let net = report["best"][key].as_i64().unwrap_or_default();
                    let baseline = report["baseline"][key].as_i64().unwrap_or_default();
                    div().text_sm().child(format!(
                        "{title} {net}（比原排班 {:+}）",
                        net.saturating_sub(baseline)
                    ))
                }),
            ),
        )
        .child(div().text_xs().text_color(muted).child(confidence(report)))
    }
}
