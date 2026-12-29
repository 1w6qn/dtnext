use super::{STRONGHOLD, Session, status};
use anyhow::{Result, ensure};
use dtnext_ops::save_overview::{self, SquadAccess};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{thread, time::Instant};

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
    let mut view = save_overview::project(
        &status,
        troop.as_ref().unwrap_or(&Value::Null),
        inventory.as_ref().unwrap_or(&Value::Null),
    );
    view["source"] = "live".into();
    view["uid"] = "1".into();
    view["squads"] = troop.as_ref().map(|data| {
        save_overview::squads(data["squads"].as_object(), &data["chars"], SquadAccess::Editable)
    }).into();
    view["journey"] = journey.into();
    view["drawHistory"] = history.into();
    view["replays"] = replays.into();
    view["shopStatus"] = shop.into();
    view["rogue"] = rogue.into();
    view["building"] = building.into();
    view["stronghold"] = stronghold.into();
    Ok(finish(view, Some(projection_started)))
}
