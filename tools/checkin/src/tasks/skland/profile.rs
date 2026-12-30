use super::{connect, list, text, Account};
use anyhow::{ensure, Context, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn role(account: &Account, bindings: &Value, previous: &Value) -> Result<String> {
    let selected = text(&account.config["skland"]["uid"]);
    let uid = if selected.is_empty() {
        text(&previous["uid"])
    } else {
        selected
    };
    let channel = match account.region() {
        "cn" => "1",
        "bilibili" => "2",
        _ => "",
    };
    let mut roles = Vec::new();
    for app in list(&bindings["list"]) {
        for binding in list(&app["bindingList"]) {
            if app["appCode"] != "arknights" && text(&binding["gameId"]) != "1" {
                continue;
            }
            let current = text(&binding["uid"]);
            if current.is_empty() {
                continue;
            }
            if !uid.is_empty() {
                if current == uid {
                    return Ok(current);
                }
                continue;
            }
            let server = text(&binding["channelMasterId"]);
            if !channel.is_empty() && !server.is_empty() && server != channel {
                continue;
            }
            roles.push(current);
        }
    }
    ensure!(
        !roles.is_empty(),
        "没有找到该账号对应的明日方舟角色，请检查森空岛绑定和角色 UID"
    );
    ensure!(
        roles.len() == 1,
        "森空岛绑定了多个角色，请在账号编辑页指定用于同步的角色 UID"
    );
    Ok(roles.remove(0))
}

fn number(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

fn roster(raw: &Value) -> Result<(Value, BTreeMap<String, i64>)> {
    let mut chars = json!({});
    let mut instances = BTreeMap::new();
    for (i, c) in list(&raw["chars"]).iter().enumerate() {
        let id = text(&c["charId"]);
        if id.is_empty() {
            continue;
        }
        let inst = (i + 1) as i64;
        instances.entry(id.clone()).or_insert(inst);
        let skills: Vec<_> = list(&c["skills"])
            .iter()
            .filter_map(|s| {
                let id = s["id"].as_str().or_else(|| s["skillId"].as_str())?;
                Some(json!({"skillId":id,"specializeLevel":number(&s["specializeLevel"])}))
            })
            .collect();
        chars[inst.to_string()] = json!({"instId":inst,"charId":id,
            "level":number(&c["level"]),"evolvePhase":number(&c["evolvePhase"]),
            "mainSkillLvl":number(&c["mainSkillLvl"]),"potentialRank":number(&c["potentialRank"]),
            "skills":skills,"equip":c["equip"],"skinId":c["skinId"]});
    }
    ensure!(
        !instances.is_empty(),
        "森空岛未返回干员列表，请检查角色授权"
    );
    Ok((chars, instances))
}

fn building(data: &Value, instances: &BTreeMap<String, i64>) -> Value {
    let mut slots = json!({});
    let mut rooms = json!({});
    let mut chars = json!({});
    for (kind, key) in [
        ("MANUFACTURE", "manufactures"),
        ("TRADING", "tradings"),
        ("POWER", "powers"),
        ("DORMITORY", "dormitories"),
        ("CONTROL", "control"),
        ("MEETING", "meeting"),
        ("HIRE", "hire"),
        ("TRAINING", "training"),
    ] {
        let raw = &data[key];
        let all = if raw.is_object() {
            std::slice::from_ref(raw)
        } else {
            list(raw)
        };
        for (i, item) in all.iter().filter(|v| v.is_object()).enumerate() {
            let slot = item["slotId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{}_{}", kind.to_lowercase(), i + 1));
            let mut assigned = Vec::new();
            for entry in list(&item["chars"]) {
                let id = text(&entry["charId"]);
                if let Some(&inst) = instances.get(&id) {
                    chars[inst.to_string()] = json!({"charId":id,"ap":number(&entry["ap"])});
                    assigned.push(inst);
                }
            }
            slots[&slot] = json!({"slotId":slot,"roomId":format!("{kind}:{}",i+1),"level":number(&item["level"]),"charInstIds":assigned});
            let mut detail = json!({});
            for k in ["formulaId", "strategy", "comfort"] {
                if !item[k].is_null() {
                    detail[k] = item[k].clone();
                }
            }
            rooms[kind][&slot] = detail;
        }
    }
    json!({"roomSlots":slots,"rooms":rooms,"chars":chars,"status":{"labor":data["labor"]}})
}

pub(crate) fn sync_profile(
    account: &Account,
    state: &mut Value,
    previous: &Value,
) -> Result<Value> {
    let mut notes = vec![];
    let mut client = connect(account, state, &mut notes)?;
    let bindings = client.call("/api/v1/game/player/binding", false, "", None, "")?;
    let uid = role(account, &bindings, previous)?;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("uid", &uid)
        .finish();
    let raw = client.call("/api/v1/game/player/info", false, &query, None, "")?;
    let s = &raw["status"];
    ensure!(s.is_object(), "森空岛未返回玩家状态");
    ensure!(
        s["uid"].is_null() || text(&s["uid"]) == uid,
        "森空岛响应的角色与选定角色不符"
    );
    let (chars, instances) = roster(&raw)?;
    let mut dex = json!({});
    for (id, inst) in &instances {
        dex[id] = json!({"charInstId":inst});
    }
    let level = number(&s["level"]).context("森空岛未返回角色等级")?;
    let mut user = json!({"status":{"level":level,"ap":number(&s["ap"]["current"]),"maxAp":number(&s["ap"]["max"])},
        "troop":{"chars":chars},"dexNav":{"character":dex},"building":building(&raw["building"],&instances)});
    let inventory_at = if uid == text(&previous["uid"]) {
        previous
            .get("inventoryAt")
            .unwrap_or(&previous["syncedAt"])
            .clone()
    } else {
        Value::Null
    };
    if inventory_at.is_string() {
        let old = &previous["user"];
        for k in ["inventory", "consumable", "dungeon"] {
            user[k] = old[k].clone();
        }
        for k in [
            "gold",
            "socialPoint",
            "lggShard",
            "hggShard",
            "classicShard",
            "androidDiamond",
            "buyApRemainTimes",
            "diamondShard",
        ] {
            user["status"][k] = old["status"][k].clone();
        }
        user["dexNav"]["formula"] = old["dexNav"]["formula"].clone();
        notes.push(format!(
            "仓库、货币和关卡沿用同一角色在 {} 的游戏同步数据。",
            inventory_at.as_str().unwrap()
        ));
    } else {
        notes.push(
            "森空岛未提供仓库、货币和关卡记录。未同步的库存按 0 估算，无法判断哪些关卡有录像。"
                .into(),
        );
    }
    notes.push("森空岛仅提供部分进驻干员的心情与基建数据，排班建议仅供参考。".into());
    Ok(
        json!({"source":"skland","uid":uid,"syncedAt":Utc::now().to_rfc3339(),
        "inventoryAt":inventory_at,"user":user,"notes":notes,"operators":instances.len()}),
    )
}
