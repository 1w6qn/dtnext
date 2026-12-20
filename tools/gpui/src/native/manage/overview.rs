use super::{STRONGHOLD, Session, save, status};
use anyhow::{Result, ensure};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{thread, time::Instant};

fn operator(key: &str, row: &Value) -> Option<Value> {
    let id = row["charId"].as_str().filter(|s| !s.is_empty())?;
    let instance = key
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .or_else(|| row["instId"].as_u64());
    let form = row["currentTmpl"]
        .as_str()
        .and_then(|id| row["tmpl"].get(id));
    let field = |k: &str| {
        form.and_then(|v| v.get(k))
            .filter(|v| !v.is_null())
            .unwrap_or(&row[k])
    };
    let equipment = field("currentEquip")
        .as_str()
        .and_then(|id| field("equip").get(id));
    let skills: Vec<_> = field("skills")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|skill| {
            let skill_id = skill["skillId"].as_str().filter(|s| !s.is_empty())?;
            let unlock = skill["unlock"]
                .as_bool()
                .or_else(|| skill["unlock"].as_i64().map(|n| n == 1));
            Some(
                json!({"id":skill_id, "unlock":unlock, "specializeLevel":skill["specializeLevel"]}),
            )
        })
        .collect();
    Some(json!({
        "id":id, "instanceId":instance, "level":row["level"], "phase":row["evolvePhase"],
        "gainTime":row["gainTime"], "favorPoint":row["favorPoint"], "potential":row["potentialRank"],
        "skillLevel":row["mainSkillLvl"], "exp":row["exp"], "currentTmpl":row["currentTmpl"],
        "defaultSkillIndex":field("defaultSkillIndex"),
        "equipLevel":equipment.and_then(|e| e.get("level")),
        "equipLocked":equipment.and_then(|e| e["locked"].as_bool().or_else(|| e["locked"].as_i64().map(|n| n != 0))),
        "skills":skills, "currentEquip":field("currentEquip"), "skin":field("skin"),
    }))
}

fn squads(troop: &Value) -> Vec<Value> {
    troop["squads"]
        .as_object()
        .into_iter()
        .flatten()
        .take(32)
        .map(|(key, squad)| {
            let slots = &squad["slots"];
            let instances: Vec<_> = slots
                .as_array()
                .into_iter()
                .flatten()
                .take(save::SQUAD_SLOTS)
                .map(save::instance)
                .collect();
            let members: Vec<_> = instances
                .iter()
                .map(|id| {
                    let key = id.as_ref()?.to_string();
                    troop["chars"].get(key)?.get("charId")?.as_str()
                })
                .collect();
            // 防止异常成员被当作空位回写。
            json!({"id":key, "name":squad["name"], "members":members,
            "memberInstances":save::readable_slots(slots).then_some(instances)})
        })
        .collect()
}

fn items(inventory: &Value) -> Vec<Value> {
    inventory
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            let count = value.as_i64().filter(|n| *n > 0)?;
            Some(json!({"id":id, "count":count}))
        })
        .take(4096)
        .collect()
}

fn projection(session: &Session, key: &str) -> Result<Value> {
    if key == "stronghold" {
        let row = session.get(STRONGHOLD)?;
        ensure!(
            row["uid"] == "1" && !row["seasons"].is_null(),
            "卫戍协议存档回执不符。"
        );
        Ok(row)
    } else {
        session.partition(key)
    }
}

pub(super) fn read(session: &Session) -> Result<Value> {
    let started = Instant::now();
    let finish = |mut view: Value, projection: Option<Instant>| {
        if let Some((_, trace)) = &session.trace {
            let mut trace = trace.lock().unwrap();
            trace["httpWallUs"] = json!(
                projection
                    .unwrap_or_else(Instant::now)
                    .duration_since(started)
                    .as_micros() as u64
            );
            trace["projectionUs"] = json!(projection.map(|t| t.elapsed().as_micros() as u64));
            view["readTrace"] = trace.take();
        }
        view
    };
    let status = match session.partition("status") {
        Ok(value) => value,
        Err(e) if status(&e) == Some(StatusCode::NOT_FOUND) => {
            return Ok(finish(json!({"found":false, "source":"live"}), None));
        }
        Err(e) => return Err(e),
    };
    // 可选分区独立读取，缺失时仍展示其余存档。
    let [
        troop,
        inventory,
        building,
        rogue,
        shop,
        replays,
        history,
        stronghold,
    ] = thread::scope(|scope| {
        [
            "troop",
            "inventory",
            "buildingOverview",
            "rlv2Overview",
            "shop",
            "replayIndex",
            "gachaHistory",
            "stronghold",
        ]
        .map(|key| scope.spawn(move || projection(session, key)))
        .map(|job| job.join().ok().and_then(Result::ok))
    });
    let journey = session.partition("journeyOverview").ok();
    let projection_started = Instant::now();
    ensure!(session.ready(), "请求期间服务已停止。");
    let roster = troop.as_ref().and_then(|v| v["chars"].as_object());
    let operators: Vec<_> = roster
        .into_iter()
        .flatten()
        .take(600)
        .filter_map(|(key, row)| operator(key, row))
        .collect();
    let view = json!({
        "journey":journey, "found":true, "source":"live", "uid":"1", "name":status["nickName"], "level":status["level"],
        "gold":status["gold"], "orundum":status["diamondShard"], "ap":status["ap"],
        "stage":status["mainStageProgress"], "operatorCount":roster.map(|map| map.len()),
        "exp":status["exp"], "maxAp":status["maxAp"], "socialPoint":status["socialPoint"],
        "recruitLicense":status["recruitLicense"], "operators":operators,
        "items":inventory.as_ref().map(items), "squads":troop.as_ref().map(squads),
        "drawHistory":history, "replays":replays, "shopStatus":shop, "rogue":rogue,
        "building":building, "stronghold":stronghold,
    });
    Ok(finish(view, Some(projection_started)))
}
