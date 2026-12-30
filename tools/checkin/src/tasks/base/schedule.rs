use super::{array, auto, item_name, number, present, rows, table, text};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashSet;

pub(super) enum Action {
    Staff {
        slot: String,
        ids: Vec<i64>,
        preset: Option<usize>,
    },
    Product {
        slot: String,
        formula: String,
        name: String,
    },
    Order {
        slot: String,
        order: String,
    },
    Drone {
        slot: String,
        cost: i64,
        order: Option<i64>,
    },
}

impl Action {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Staff {
                slot,
                ids,
                preset: Some(i),
            } => format!("{slot} 应用第 {} 组预设队列（{} 人）", i + 1, ids.len()),
            Self::Staff { slot, ids, .. } => format!("{slot} 换人 {} 名", ids.len()),
            Self::Product { slot, name, .. } => format!("{slot} 产物改为 {name}"),
            Self::Order { slot, order } => format!(
                "{slot} 订单改为 {}",
                if order == "O_DIAMOND" {
                    "开采协力"
                } else {
                    "龙门商法"
                }
            ),
            Self::Drone {
                slot,
                cost,
                order: Some(id),
            } => format!("{slot} 用至多 {cost} 架无人机加速订单 #{id}"),
            Self::Drone { slot, cost, .. } => format!("{slot} 用至多 {cost} 架无人机加速制造"),
        }
    }
}

fn clock(value: &Value) -> Option<i64> {
    let (h, m) = value.as_str()?.trim().split_once(':')?;
    if !(1..=2).contains(&h.len())
        || m.len() != 2
        || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    (h <= 23 && m <= 59).then_some(h * 60 + m)
}

fn active_plan(schedule: &Value, now: i64) -> Option<&Value> {
    let offset = schedule["timezone"].as_f64().unwrap_or(8.0);
    let minutes = (now + (offset * 3600.0) as i64).rem_euclid(86400) / 60;
    array(&schedule["plans"]).iter().find(|plan| {
        let period = &plan["period"];
        if period.is_null() {
            return true;
        }
        match (clock(&period[0]), clock(&period[1])) {
            (Some(start), Some(end)) if start < end => (start..end).contains(&minutes),
            (Some(start), Some(end)) => minutes >= start || minutes < end,
            _ => false,
        }
    })
}

fn selected(data: &Value, config: &Value, now: i64, notes: &mut Vec<String>) -> Option<Value> {
    let schedule = &config["schedule"];
    if schedule["auto"]["enable"] == true {
        match auto::rotate(data, schedule, now, notes) {
            Ok(plan) => return Some(plan),
            Err(e) => notes.push(format!("自动排班不可用（{e}），尝试手写排班")),
        }
    }
    if !schedule.is_null() {
        let plan = active_plan(schedule, now);
        if plan.is_none() {
            notes.push("当前时间没有匹配的手写排班".into());
        }
        return plan.cloned();
    }
    for (key, rooms) in rows(&config["building"]) {
        if matches!(key, "always" | "default" | "true") {
            return Some(json!({"name": format!("legacy:{key}"), "rooms": rooms}));
        }
    }
    notes.push("没有配置有效的基建排班".into());
    None
}

fn resolve<'a>(rooms: &'a Value, spec: &str) -> Option<(&'a str, &'a Value)> {
    if let Some((kind, index)) = spec.trim().split_once(':') {
        let index = index.parse::<usize>().ok()?.checked_sub(1)?;
        return rows(&rooms[kind]).nth(index);
    }
    rows(rooms).find_map(|(_, bucket)| rows(bucket).find(|(slot, _)| *slot == spec))
}

fn ids(group: &Value) -> Vec<i64> {
    let mut ids: Vec<_> = array(group)
        .iter()
        .filter_map(Value::as_i64)
        .filter(|id| *id > 0)
        .collect();
    ids.sort_unstable();
    ids
}

fn staffing(data: &Value, plan: &Value, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    let building = &data["building"];
    for (spec, entries) in rows(&plan["rooms"]) {
        let Some((slot, room)) = resolve(&building["rooms"], spec) else {
            notes.push(format!("找不到房间槽位 {spec}"));
            continue;
        };
        let mut wanted = Vec::new();
        for entry in array(entries).iter().filter_map(Value::as_str) {
            if let Some(name) = entry.strip_prefix("group:") {
                let group = &plan["groups"][name];
                if !group.is_array() {
                    notes.push(format!("找不到编组 {name}"));
                }
                wanted.extend(array(group).iter().filter_map(Value::as_str));
            } else {
                wanted.push(entry);
            }
        }
        let mut instances = Vec::new();
        for id in wanted {
            let inst = number(&data["dexNav"]["character"][id]["charInstId"]);
            if inst > 0 {
                instances.push(inst);
            } else {
                notes.push(format!("干员 {id} 未拥有或缺少 charInstId，已跳过"));
            }
        }
        if instances.is_empty() {
            continue;
        }
        let mut sorted = instances.clone();
        sorted.sort_unstable();
        if ids(&building["roomSlots"][slot]["charInstIds"]) == sorted {
            continue;
        }
        // 空预设也占用正式下标，匹配之前不能过滤掉。
        let preset = array(&room["presetQueue"])
            .iter()
            .position(|group| ids(group) == sorted);
        actions.push(Action::Staff {
            slot: slot.to_owned(),
            ids: instances,
            preset,
        });
    }
}

fn production(
    data: &Value,
    plan: &Value,
    actions: &mut Vec<Action>,
    notes: &mut Vec<String>,
) -> Result<()> {
    let building = &data["building"];
    let rooms = &building["rooms"];
    let rules = table("building")?;
    let formulas = &rules["manufactFormulas"];
    let unlocked = &data["dexNav"]["formula"]["manufacture"];
    for (spec, target) in rows(&plan["manufactureProducts"]) {
        let Some((slot, room)) =
            resolve(rooms, spec).filter(|(s, _)| !rooms["MANUFACTURE"][*s].is_null())
        else {
            notes.push(format!("找不到制造站槽位 {spec}"));
            continue;
        };
        let target = text(target);
        let Some((formula, recipe)) = rows(formulas)
            .find(|(key, _)| *key == target)
            .or_else(|| rows(formulas).find(|(_, value)| value["itemId"] == target))
        else {
            notes.push(format!("未知制造站产物或配方 {target}"));
            continue;
        };
        let product = text(&recipe["itemId"]);
        let current = text(&room["formulaId"]);
        if rows(unlocked).next().is_some() && !present(&unlocked[formula]) {
            notes.push(format!(
                "{slot} 配方 {formula}（{}）未解锁，跳过换产物",
                item_name(product)
            ));
            continue;
        }
        if current == formula {
            continue;
        }
        if !product.is_empty() && formulas[current]["itemId"] == product {
            notes.push(format!(
                "{slot} 已生产{}，沿用配方 {current}",
                item_name(product)
            ));
            continue;
        }
        actions.push(Action::Product {
            slot: slot.to_owned(),
            formula: formula.to_owned(),
            name: item_name(product).to_owned(),
        });
    }
    for (spec, order) in rows(&plan["tradingOrders"]) {
        let Some((slot, room)) =
            resolve(rooms, spec).filter(|(s, _)| !rooms["TRADING"][*s].is_null())
        else {
            notes.push(format!("找不到贸易站槽位 {spec}"));
            continue;
        };
        let level = number(&building["roomSlots"][slot]["level"]);
        let required = rules["constants"]["tradingStrategyUnlockLevel"]
            .as_i64()
            .unwrap_or(3);
        if order == "O_DIAMOND" && level < required {
            notes.push(format!(
                "{slot} 等级 {level} 不足 {required}，无法启用开采协力"
            ));
        } else if room["strategy"] != *order && matches!(text(order), "O_GOLD" | "O_DIAMOND") {
            actions.push(Action::Order {
                slot: slot.to_owned(),
                order: text(order).to_owned(),
            });
        }
    }
    Ok(())
}

fn drones(building: &Value, drones: &Value, actions: &mut Vec<Action>, notes: &mut Vec<String>) {
    if drones.is_null() {
        return;
    }
    let cost = number(&building["status"]["labor"]["value"]);
    if cost <= 0 {
        notes.push("无人机已用尽，跳过加速".into());
        return;
    }
    let rooms = &building["rooms"];
    let mut seen = HashSet::new();
    for (kind, key) in [("MANUFACTURE", "manufacture"), ("TRADING", "trading")] {
        let targets: Vec<_> = if drones["all"] == true {
            rows(&rooms[kind]).map(|(s, _)| s).collect()
        } else {
            array(&drones[key])
                .iter()
                .filter_map(Value::as_str)
                .collect()
        };
        for target in targets {
            let Some((slot, room)) =
                resolve(rooms, target).filter(|(s, _)| !rooms[kind][*s].is_null())
            else {
                notes.push(format!("找不到无人机目标 {target}"));
                continue;
            };
            if !seen.insert(slot) {
                continue;
            }
            let order = if kind == "TRADING" {
                let id = array(&room["stock"])
                    .iter()
                    .find_map(|o| o["instId"].as_i64());
                if id.is_none() {
                    notes.push(format!("{slot} 没有可加速订单，跳过"));
                    continue;
                }
                id
            } else {
                if room["state"] != 1 || text(&room["formulaId"]).is_empty() {
                    notes.push(format!("{slot} 尚未开始生产，跳过无人机加速"));
                    continue;
                }
                None
            };
            actions.push(Action::Drone {
                slot: slot.to_owned(),
                cost,
                order,
            });
        }
    }
}

pub(super) fn plan(
    data: &Value,
    config: &Value,
    now: i64,
    notes: &mut Vec<String>,
) -> Result<Vec<Action>> {
    let mut actions = Vec::new();
    if let Some(plan) = selected(data, config, now, notes) {
        notes.push(format!("排班计划「{}」", text(&plan["name"])));
        staffing(data, &plan, &mut actions, notes);
        production(data, &plan, &mut actions, notes)?;
        drones(&data["building"], &plan["drones"], &mut actions, notes);
    }
    Ok(actions)
}
