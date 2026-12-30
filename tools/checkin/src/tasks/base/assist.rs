use super::{array, rows, table, text, Context};
use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_TRUST: i64 = 25_570;

#[derive(PartialEq)]
struct Replacement {
    position: usize,
    from: i64,
    to: i64,
}

fn replacements(data: &Value, families: &HashMap<&str, &str>) -> Vec<Replacement> {
    let slots = array(&data["building"]["assist"]);
    let chars = &data["troop"]["chars"];
    let base = &data["building"]["chars"];
    if slots.is_empty() || slots.len() > 5 || !base.is_object() || !chars.is_object() {
        return Vec::new();
    }
    let family = |id: &str| families.get(id).copied().unwrap_or(id).to_owned();
    let mut seen = HashSet::new();
    let mut occupied = HashSet::new();
    for slot in slots {
        let inst = slot.as_i64().unwrap_or_default();
        if inst == -1 {
            continue;
        }
        let id = text(&chars[inst.to_string()]["charId"]);
        if inst <= 0 || !seen.insert(inst) || id.is_empty() {
            return Vec::new();
        }
        occupied.insert(family(id));
    }
    let mut points = HashMap::<String, i64>::new();
    let mut remember = |id: &str, value: &Value| {
        if let Some(point) = value.as_i64().filter(|p| *p >= 0) {
            let current = points.entry(family(id)).or_default();
            *current = (*current).max(point);
        }
    };
    for (id, group) in rows(&data["troop"]["charGroup"]) {
        remember(id, &group["favorPoint"]);
    }
    for (_, character) in rows(chars) {
        remember(text(&character["charId"]), &character["favorPoint"]);
    }
    // add=0 仍是待收气泡。轮换前后都要确认没有新的待收信赖。
    let available = |inst: i64| {
        let key = inst.to_string();
        let c = &chars[&key];
        let b = &base[&key];
        inst > 0
            && c["instId"] == inst
            && !text(&c["charId"]).is_empty()
            && c["charId"] == b["charId"]
            && b["bubble"]["assist"]["add"] == -1
            && c["favorPoint"].as_i64().is_some_and(|p| p >= 0)
    };
    let mut candidates = Vec::new();
    for (key, c) in rows(chars) {
        let Ok(inst) = key.parse::<i64>() else {
            continue;
        };
        if available(inst) {
            let group = family(text(&c["charId"]));
            if let Some(&point) = points.get(&group).filter(|&&p| p < MAX_TRUST) {
                candidates.push((point, inst, group));
            }
        }
    }
    candidates.sort_unstable();
    let mut candidates = candidates.into_iter();
    let mut result = Vec::new();
    for (position, slot) in slots.iter().enumerate() {
        let from = slot.as_i64().unwrap_or_default();
        if !available(from)
            || chars[from.to_string()]["favorPoint"]
                .as_i64()
                .unwrap_or_default()
                < MAX_TRUST
        {
            continue;
        }
        let Some((_, to, _)) = candidates.find(|(_, _, group)| occupied.insert(group.clone()))
        else {
            break;
        };
        result.push(Replacement { position, from, to });
    }
    result
}

pub(crate) fn assist_rotation(ctx: &mut Context) -> Result<String> {
    if ctx.config["enableAssistRotation"] != true {
        return Ok("副手轮换已关闭".into());
    }
    if !matches!(ctx.region.as_str(), "cn" | "bilibili") {
        return Ok("仅官服和 B 服支持副手轮换，已跳过".into());
    }
    let mut families = HashMap::new();
    for group in array(&table("extraRewardRules")?["favorGroups"]) {
        let mut ids = array(group).iter().filter_map(Value::as_str);
        if let Some(first) = ids.next() {
            families.extend(ids.map(|id| (id, first)));
        }
    }
    let plan = replacements(&ctx.data, &families);
    let names = table("character_table")?;
    let mut changed = 0;
    for step in &plan {
        if changed > 0 && !replacements(&ctx.data, &families).contains(step) {
            ctx.detail("副手状态已更新，停止剩余轮换");
            break;
        }
        let name = |inst: i64| {
            let id = text(&ctx.data["troop"]["chars"][inst.to_string()]["charId"]);
            names[id]["name"].as_str().unwrap_or(id)
        };
        let position = step.position;
        let floor = if position == 0 {
            "中枢".to_owned()
        } else {
            format!("B{position}")
        };
        let line = format!("{floor}副手 {} → {}", name(step.from), name(step.to));
        if ctx.dry {
            ctx.detail(format!("[演练] {line}"));
            continue;
        }
        let mut expected = ctx.data["building"]["assist"].clone();
        expected[position] = json!(step.to);
        ctx.post(
            "/building/setBuildingAssist",
            json!({"type": position, "charInstId": step.to}),
        )
        .with_context(|| format!("已轮换 {changed} 位副手，{line} 失败"))?;
        ensure!(
            ctx.data["building"]["assist"] == expected,
            "已轮换 {changed} 位副手，{line} 未收到预期副手名单，停止剩余轮换"
        );
        changed += 1;
        ctx.detail(line);
    }
    Ok(if ctx.dry {
        format!("[演练] 计划轮换 {} 位副手", plan.len())
    } else if changed > 0 {
        format!("已轮换 {changed} 位满信赖副手")
    } else {
        "没有符合轮换条件的副手或候选人".into()
    })
}
