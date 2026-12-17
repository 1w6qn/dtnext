//! 同一时间轴区分上线前库存和结算后库存；曲线按实际时间间距绘制。
use super::*;
use daily::when;
use gpui::{PathBuilder, canvas, point};

const METRICS: &[&str] = &["赤金", "待交订单", "制造仓库", "无人机"];
const KEYS: &[(&str, &str)] = &[
    ("gold", "orderGold"),
    ("orders", "orderCap"),
    ("warehouse", "warehouseCap"),
    ("drones", "droneCap"),
];

fn alert_text(alert: &Value) -> String {
    let lo = alert["from"].as_i64().unwrap_or_default();
    let hi = alert["by"].as_i64().unwrap_or(lo);
    let when_full = if hi - lo > 60 {
        format!("{} 至 {}", when(lo), when(hi))
    } else {
        format!("约 {}", when(hi))
    };
    let title = match alert["kind"].as_str() {
        Some("gold") => "扣除保留线后，已入库赤金不足以交完现有订单；先收金再交单",
        Some("orders") => "订单满，先交单",
        Some("warehouse") => "制造仓满，先收货",
        Some("drones") => "无人机满，若要避免溢出请提前安排加速",
        _ => "检查库存",
    };
    let lead = alert["visit"]
        .as_i64()
        .filter(|&v| v > lo)
        .map(|v| {
            let minutes = (v - lo + 59) / 60;
            format!(
                " · 比本次上线提前 {} 小时 {} 分",
                minutes / 60,
                minutes % 60
            )
        })
        .unwrap_or_default();
    format!("{when_full} {} {title}{lead}", label(&alert["slot"]))
}

pub(super) fn at_visit(report: &Value, at: i64) -> String {
    let timeline = &report["replay"]["best"]["timeline"];
    let target = report["best"]["shifts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["through"] == at);
    if let Some(row) = target {
        let before = timeline["points"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["at"] == at && v["phase"] == "before");
        let current = before
            .map(|point| label(&point["drones"]))
            .unwrap_or_else(|| "—".into());
        return format!(
            "无人机：本班回复 {}，上线时 {}，用 {}，留 {} / {}",
            label(&row["naturalDronesRecovered"]),
            current,
            label(&row["dronesSpent"]),
            label(&row["dronesLeft"]),
            label(&report["droneCapacity"])
        );
    }
    format!(
        "期初无人机 {} / {}",
        label(&report["planOpeningDrones"]),
        label(&report["droneCapacity"])
    )
}

impl Desktop {
    pub(super) fn render_timeline(&self, plan: &Daily, cx: &mut Context<Self>) -> Div {
        let report = &plan.report;
        let trace = &report["replay"]["best"]["timeline"];
        let points = trace["points"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let metric = self.planner.metric;
        let (key, limit) = KEYS[metric];
        let colors = self.appearance.palette();
        let mut page = card(
            cx,
            "库存曲线",
            "实线为库存，浅线为上限（赤金页为待交订单所需赤金）。同刻落差表示上线操作。",
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button("trace-back", "返回班次", false, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.planner.panel = 0;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(colors.muted)
                        .child(daily::period(report)),
                ),
        )
        .child(choice(
            cx,
            "查看项目",
            METRICS,
            metric,
            true,
            |state, index| state.metric = index,
        ));
        if points.is_empty() {
            return page.child("此方案未生成库存采样，请重新规划。");
        }
        let start = report["startTs"].as_i64().unwrap_or_default();
        let end = report["endTs"].as_i64().unwrap_or(start);
        let span = (end - start).max(1) as f32;
        let high = points
            .iter()
            .flat_map(|v| [v[key].as_i64(), v[limit].as_i64()])
            .flatten()
            .max()
            .unwrap_or(0)
            .max(1);
        let minimum = points
            .iter()
            .filter_map(|v| v[key].as_i64())
            .min()
            .unwrap_or(0);
        let maximum = points
            .iter()
            .filter_map(|v| v[key].as_i64())
            .max()
            .unwrap_or(0);
        let samples = |field: &str| {
            points
                .iter()
                .map(|v| {
                    let t = (v["at"].as_i64()? - start) as f32 / span;
                    let y = 1. - (v[field].as_i64()? as f32 / high as f32).clamp(0., 1.);
                    Some((t, y))
                })
                .collect::<Vec<_>>()
        };
        let series = [
            (samples(limit), colors.muted, 1.),
            (samples(key), colors.accent, 2.5),
        ];
        let diagram = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for (samples, color, weight) in series {
                    let mut line = PathBuilder::stroke(px(weight));
                    let mut started = false;
                    for sample in samples {
                        let Some((x, y)) = sample else {
                            started = false;
                            continue;
                        };
                        let pt =
                            bounds.origin + point(bounds.size.width * x, bounds.size.height * y);
                        if started {
                            line.line_to(pt);
                        } else {
                            line.move_to(pt);
                        }
                        started = true;
                    }
                    if let Ok(path) = line.build() {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .w_full()
        .h(px(90.));
        page = page
            .child(div().p_2().bg(colors.surface).rounded_md().child(diagram))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .child(when(start))
                    .child(format!("最低 {minimum} · 最高 {maximum} · 纵轴 0–{high}"))
                    .child(when(end)),
            );
        if metric == 0 {
            page = page.child(div().text_sm().child(format!(
                "赤金保留 {}；待交需求不含未收取的制造产物。",
                label(&report["openingGoldReserve"])
            )));
        }
        if metric == 2 {
            page = page.child(
                div()
                    .text_xs()
                    .child("按当前配方可装的完整批次计；旧档没有仓容数据时不推断上限。"),
            );
        }
        let mut lines = trace["alerts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["kind"] == key)
            .map(alert_text)
            .collect::<Vec<_>>();
        if lines.is_empty() {
            lines.push("可用采样中未发现触线。".into());
        }
        if metric == 3 {
            let config = &report["configuration"];
            let budget = if config["drain_natural_drones"] == true {
                "只花累计已回复量".to_owned()
            } else {
                format!("最多 {} 架", label(&config["max_drones"]))
            };
            page = page.child(div().text_sm().child(format!(
                "{budget} · 期初 {}，实际回复 {}，花费 {}，保留线 {}",
                label(&report["planOpeningDrones"]),
                label(&report["best"]["naturalDronesRecovered"]),
                label(&report["best"]["dronesSpent"]),
                label(&config["daily"]["reserve_drones"])
            )));
            for row in trace["droneChoices"].as_array().into_iter().flatten() {
                let (Some(at), Some(next)) = (row["at"].as_i64(), row["next"].as_i64()) else {
                    continue;
                };
                lines.push(format!(
                    "{} 花 {} 架 → {} 可用 {}；若保留则 {}（仅比较同排班库存）。",
                    when(at),
                    label(&row["used"]),
                    when(next),
                    label(&row["spendNow"]),
                    label(&row["hold"])
                ));
            }
        }
        if trace["incomplete"] == true {
            lines.push("部分时点无法复算，未据此推测耗尽时间。".into());
        }
        page.child(
            div()
                .id(("stock-warnings", metric))
                .max_h(px(142.))
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(lines.into_iter().map(|v| div().text_sm().child(v))),
                ),
        )
    }
}
