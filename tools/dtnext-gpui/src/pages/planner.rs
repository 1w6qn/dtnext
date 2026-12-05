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
