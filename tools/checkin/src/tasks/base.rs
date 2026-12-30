use crate::data::table;
use crate::tasks::Context;
use anyhow::{Context as _, Result};
use serde_json::{json, Value};

mod assist;
mod auto;
mod schedule;
mod social;

pub(crate) use assist::assist_rotation;
use schedule::Action;
pub(crate) use social::social;

fn rows(value: &Value) -> impl Iterator<Item = (&str, &Value)> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn server_error(error: &anyhow::Error, code: &str, message: &str) -> bool {
    let description = format!("{error:#}").to_ascii_lowercase();
    description
        .split(|c: char| !c.is_ascii_digit())
        .any(|s| s == code)
        || description.contains(message)
}

fn item_name(id: &str) -> &str {
    table("item_table")
        .ok()
        .and_then(|t| t["items"][id]["name"].as_str())
        .unwrap_or(id)
}

fn collect(ctx: &mut Context) -> Vec<String> {
    let mut rewards = Vec::new();
    let mut add_items = |items: &Value| {
        for item in array(items) {
            let id = text(&item["id"]);
            rewards.push(format!("{}×{}", item_name(id), number(&item["count"])));
        }
    };
    if let Err(e) = ctx.post("/building/gainAllIntimacy", json!({})) {
        ctx.detail(format!("收取信赖失败，继续处理基建（{e}）"));
    }
    for (kind, path, name) in [
        ("MANUFACTURE", "/building/settleManufacture", "制造站结算"),
        ("TRADING", "/building/deliveryBatchOrder", "贸易站交付"),
        ("RECYCLE", "/building/settleRecycleRoom", "回收站结算"),
    ] {
        let slots: Vec<_> = rows(&ctx.data["building"]["rooms"][kind])
            .map(|(slot, _)| slot)
            .collect();
        if slots.is_empty() {
            continue;
        }
        let body = match kind {
            "MANUFACTURE" => json!({"roomSlotIdList": slots, "supplement": 1}),
            "TRADING" => json!({"slotList": slots}),
            _ => json!({"roomSlotIdList": slots}),
        };
        match ctx.post(path, body) {
            Ok(response) => match kind {
                "MANUFACTURE" => {
                    let count = number(&response["supplement"]);
                    if count > 0 {
                        ctx.detail(format!("制造站结算，{count} 个站补货"));
                    }
                }
                "TRADING" => {
                    let mut count = 0;
                    for (_, items) in rows(&response["delivered"]) {
                        count += 1;
                        add_items(items);
                    }
                    if count > 0 {
                        ctx.detail(format!("贸易站交付 {count} 个槽位的订单"));
                    }
                }
                _ => add_items(&response["rewards"]),
            },
            Err(e) => ctx.detail(format!("{name}失败，继续处理基建（{e}）")),
        }
    }
    rewards
}

fn change_product(ctx: &mut Context, slot: &str, formula: &str) -> Result<bool> {
    let data = table("building")?;
    let capacity = data["constants"]["manufactInputCapacity"]
        .as_i64()
        .unwrap_or(99)
        .max(1);
    let recipe = &data["manufactFormulas"][formula];
    let mut count = capacity;
    let mut missing = Vec::new();
    // 上一个制造站可能已消耗同种材料，装载量必须以最近一次回包为准。
    for cost in array(&recipe["costs"]) {
        let per = number(&cost["count"]);
        if per <= 0 {
            continue;
        }
        let id = text(&cost["itemId"]);
        let have = number(&ctx.data["inventory"][id]).max(0);
        count = count.min(have / per);
        if have < per * capacity {
            missing.push(format!("{} {have}/{}", item_name(id), per * capacity));
        }
    }
    if count < capacity {
        let reason = if count == 0 {
            "跳过换产物".into()
        } else {
            format!("仅装载 {count}/{capacity} 份")
        };
        ctx.detail(format!(
            "{slot} 材料不足（{}），{reason}",
            missing.join("、")
        ));
        if count == 0 {
            return Ok(false);
        }
    }
    match ctx.post(
        "/building/changeManufactureSolution",
        json!({
            "roomSlotId": slot, "targetFormulaId": formula, "solutionCount": count
        }),
    ) {
        Ok(_) => return Ok(true),
        Err(e) if server_error(&e, "5653", "manufacture formula is not unlock") => {
            ctx.detail(format!("{slot} 配方 {formula} 尚未解锁，跳过"));
        }
        Err(e) if server_error(&e, "5533", "not enough item") => {
            ctx.detail(format!("{slot} 材料不足，跳过换产物"));
        }
        Err(e) => return Err(e),
    }
    Ok(false)
}

fn execute(ctx: &mut Context, action: &Action) -> Result<bool> {
    match action {
        Action::Staff { slot, ids, preset } => {
            if let Some(index) = preset {
                let body = json!({"slotId": slot, "index": index});
                for path in ["/building/useOnePresetQueue", "/building/usePresetQueue"] {
                    match ctx.post(path, body.clone()) {
                        Ok(_) => return Ok(true),
                        Err(e) => {
                            ctx.detail(format!("{slot} 应用预设失败（{e}），尝试下一种换班方式"))
                        }
                    }
                }
            }
            ctx.post(
                "/building/assignChar",
                json!({"roomSlotId": slot, "charInstIdList": ids}),
            )?;
        }
        Action::Product { slot, formula, .. } => return change_product(ctx, slot, formula),
        Action::Order { slot, order } => {
            ctx.post(
                "/building/changeSaleSolution",
                json!({"roomSlotId": slot, "stockIndex": 0, "targetFormulaId": order, "solutionCount": 99}),
            )?;
        }
        Action::Drone { slot, cost, order } => {
            let available = number(&ctx.data["building"]["status"]["labor"]["value"]);
            let cost = (*cost).min(available);
            if cost <= 0 {
                ctx.detail(format!("{slot} 无人机已用尽，跳过"));
                return Ok(false);
            }
            if let Some(id) = order {
                ctx.post(
                    "/building/accelerateOrder",
                    json!({"slotId": slot, "orderId": id, "cost": cost}),
                )?;
            } else {
                ctx.post(
                    "/building/accelerateSolution",
                    json!({"slotId": slot, "cost": cost}),
                )?;
            }
        }
    }
    Ok(true)
}

pub(crate) fn building(ctx: &mut Context) -> Result<String> {
    if ctx.config["enableBuilding"] == false {
        return Ok("基建已关闭".into());
    }
    let rewards = if ctx.dry { Vec::new() } else { collect(ctx) };
    let mut notes = Vec::new();
    let mut actions = schedule::plan(&ctx.data, &ctx.config, ctx.now(), &mut notes)?;
    for note in notes {
        ctx.detail(note);
    }
    if ctx.config["assignChars"] != true {
        let before = actions.len();
        actions.retain(|a| !matches!(a, Action::Staff { .. }));
        if before > actions.len() {
            ctx.detail(format!(
                "assignChars 已关闭，跳过 {} 个换人动作",
                before - actions.len()
            ));
        }
    }
    let mut done = 0;
    for action in &actions {
        let line = action.describe();
        if ctx.dry {
            ctx.detail(format!("[演练] {line}"));
        } else if execute(ctx, action).with_context(|| line.clone())? {
            ctx.detail(line);
            done += 1;
        }
    }
    if ctx.config["enableBatchBuilding"] == true {
        if !actions.is_empty() {
            ctx.detail("已有排班动作，跳过批量换班以免覆盖");
        } else if ctx.dry {
            ctx.detail("[演练] 将执行游戏自带批量换班和休息");
        } else {
            ctx.post("/building/batchChangeWorkChar", json!({}))?;
            ctx.post("/building/batchRestChar", json!({}))?;
            ctx.detail("已执行游戏自带批量换班和休息");
        }
    }
    if ctx.dry {
        return Ok(format!(
            "[演练] 计划 {} 个排班动作，未发送基建请求",
            actions.len()
        ));
    }
    let mut summary = format!("已执行 {done} 个排班动作");
    if !rewards.is_empty() {
        summary.push_str(&format!("，获得 {}", rewards.join("、")));
    }
    Ok(summary)
}
