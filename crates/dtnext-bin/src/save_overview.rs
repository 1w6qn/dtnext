use std::path::Path;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

pub fn print_display_catalog(path: &Path) -> Result<()> {
    let package = dtnext_data::Package::open(path)?;
    let labels = |table, container| -> std::collections::BTreeMap<String, String> {
        package
            .keys(table, container)
            .into_iter()
            .flatten()
            .take(20_000)
            .filter_map(|id| {
                let name = package.record(table, container, &id)?.str("Name")?;
                (!name.is_empty()).then(|| (id.to_string(), name.to_owned()))
            })
            .collect()
    };
    let item_icons: std::collections::BTreeMap<_, _> = package
        .keys("item_table", "Items").into_iter().flatten().take(20_000)
        .filter_map(|id| {
            let icon = package.record("item_table", "Items", &id)?.str("IconId")?;
            (!icon.is_empty() && icon != id).then(|| (id, icon.to_owned()))
        })
        .collect();
    println!(
        "{}",
        json!({
            "items": labels("item_table", "Items"),
            "itemIcons": item_icons,
            "operators": labels("character_table", "Characters"),
        })
    );
    Ok(())
}

pub fn print_snapshot(path: &Path, uid: &str) -> Result<()> {
    ensure!(
        path.is_absolute() && path.is_file(),
        "请选择已有的本地存档快照"
    );
    ensure!(
        !uid.is_empty()
            && uid.len() <= 64
            && uid
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "存档 UID 无效"
    );
    let Some((seq, rows)) =
        dtnext_store::read_player_snapshot(path, uid, &["status", "troop", "inventory"])?
    else {
        println!("{}", json!({"found": false, "source":"snapshot"}));
        return Ok(());
    };
    let read =
        |name| -> Result<Value> {
            match rows.iter().find(|(key, _)| key == name) {
                Some((_, bytes)) => Ok(serde_json::from_slice(bytes)
                    .with_context(|| format!("无法读取 {name} 分区"))?),
                None => Ok(Value::Null),
            }
        };
    let status = read("status")?;
    let troop = read("troop")?;
    let inventory = read("inventory")?;
    println!("{}", project(&status, &troop, &inventory, "snapshot", uid, json!(seq)));
    Ok(())
}

pub fn print_maxed_template(path: &Path) -> Result<()> {
    let package = dtnext_data::Package::open(path)?;
    let seed = dtnext_rules::version_test_save(&package, 0)?;
    println!("{}", project(&seed["status"], &seed["troop"], &seed["inventory"], "template", "1", Value::Null));
    Ok(())
}

fn project(status: &Value, troop: &Value, inventory: &Value, source: &str, uid: &str, seq: Value) -> Value {
    let roster = troop["chars"].as_object();
    let items: Vec<_> = inventory
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, value)| {
            value
                .as_i64()
                .filter(|&n| n > 0)
                .map(|n| json!({"id":id,"count":n}))
        })
        .take(4096)
        .collect();
    let squad_defaults = troop.is_object() && troop["squads"].as_object().is_none_or(|map| map.is_empty());
    let defaults = squad_defaults.then(dtnext_state::standard_squads);
    let squads: Vec<_> = defaults.as_ref().unwrap_or(&troop["squads"])
        .as_object()
        .into_iter()
        .flatten()
        .take(32)
        .map(|(id, squad)| {
            let members: Vec<_> = squad["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .take(12)
                .map(|slot| {
                    let raw = &slot["charInstId"];
                    let instance = raw.as_i64().or_else(|| raw.as_str()?.parse().ok()).filter(|&id| id > 0);
                    instance
                        .and_then(|id| roster?.get(&id.to_string()))
                        .and_then(|row| row["charId"].as_str())
                })
                .collect();
            json!({"id":id,"name":squad["name"].as_str(),"members":members})
        })
        .collect();
    let operators: Vec<_> = roster
        .into_iter()
        .flatten()
        .take(600)
        .filter_map(|(_, row)| {
            Some(json!({
                "id": row["charId"].as_str()?,
                "level": row["level"].as_i64(),
                "phase": row["evolvePhase"].as_i64(),
            }))
        })
        .collect();
    json!({
            "found": true, "source": source, "snapshotSeq": seq, "uid": uid,
            "name": status["nickName"].as_str(), "level": status["level"].as_i64(),
            "gold": status["gold"].as_i64(), "orundum": status["diamondShard"].as_i64(),
            "ap": status["ap"].as_i64(), "stage": status["mainStageProgress"].as_str(),
            "operatorCount": roster.map(|chars| chars.len()), "operators": operators,
            "exp": status["exp"].as_i64(), "maxAp": status["maxAp"].as_i64(),
            "socialPoint": status["socialPoint"].as_i64(), "recruitLicense": status["recruitLicense"].as_i64(),
            "items": if inventory.is_object() { Some(items) } else { None },
            "squads": if troop.is_object() { Some(squads) } else { None },
            "squadDefaults": squad_defaults,
    })
}
