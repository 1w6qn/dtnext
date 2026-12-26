use anyhow::{ensure, Context, Result};
use serde_json::{json, Map, Value};
use std::path::Path;

mod catalog;
mod replay;
mod snapshot;
mod template;

pub use catalog::print_display_catalog;
pub use replay::{decode_replay_stdin, export_replay};
pub use snapshot::print_snapshot;
pub use template::print_maxed_template;

fn validate_snapshot(path: &Path, uid: &str) -> Result<()> {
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
    Ok(())
}

fn snapshot_scope(path: &Path) -> Result<String> {
    path.canonicalize()?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("存档路径无效"))
}

fn decode_partition(name: &str, bytes: &[u8]) -> Result<Value> {
    dtnext_json::from_slice(bytes).with_context(|| format!("无法读取 {name} 分区"))
}

enum Source<'a> {
    Snapshot { uid: &'a str, seq: u64 },
    MaxedTemplate,
}

impl Source<'_> {
    fn project(self, status: &Value, troop: &Value, inventory: &Value) -> Value {
        let (source, uid, seq) = match self {
            Self::Snapshot { uid, seq } => ("snapshot", uid, Some(seq)),
            Self::MaxedTemplate => ("template", "1", None),
        };
        let items = inventory.as_object().map(inventory_items);
        let roster = troop["chars"].as_object();
        let (squads, defaults) = squads(troop, roster);
        let operators: Vec<_> = roster
            .into_iter()
            .flatten()
            .take(600)
            .filter_map(|(key, row)| operator(key, row))
            .collect();
        json!({
            "found": true, "source": source, "snapshotSeq": seq, "uid": uid,
            "name": status["nickName"].as_str(), "level": status["level"].as_i64(),
            "gold": status["gold"].as_i64(), "orundum": status["diamondShard"].as_i64(),
            "ap": status["ap"].as_i64(), "stage": status["mainStageProgress"].as_str(),
            "operatorCount": roster.map(|chars| chars.len()), "operators": operators,
            "exp": status["exp"].as_i64(), "maxAp": status["maxAp"].as_i64(),
            "socialPoint": status["socialPoint"].as_i64(), "recruitLicense": status["recruitLicense"].as_i64(),
            "items": items, "squads": squads, "squadDefaults": defaults,
            "replays": [],
        })
    }
}

fn inventory_items(inventory: &Map<String, Value>) -> Vec<Value> {
    inventory
        .iter()
        .filter_map(|(id, value)| {
            value
                .as_i64()
                .filter(|&n| n > 0)
                .map(|n| json!({"id":id,"count":n}))
        })
        .take(4096)
        .collect()
}

fn squads(troop: &Value, roster: Option<&Map<String, Value>>) -> (Option<Vec<Value>>, bool) {
    if !troop.is_object() {
        return (None, false);
    }
    let saved = troop["squads"]
        .as_object()
        .filter(|squads| !squads.is_empty());
    let defaults;
    let rows = match saved {
        Some(rows) => rows,
        None => {
            defaults = dtnext_state::standard_squads();
            &defaults
        }
    };
    let squads = rows
        .iter()
        .take(32)
        .map(|(id, squad)| {
            let member_instances: Vec<_> = squad["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .take(dtnext_state::STANDARD_SQUAD_SLOTS)
                .map(|slot| instance(&slot["charInstId"]))
                .collect();
            let members: Vec<_> = member_instances
                .iter()
                .map(|id| {
                    let id = id.as_ref()?.to_string();
                    roster?.get(&id)?.get("charId")?.as_str()
                })
                .collect();
            json!({
                "id":id,"name":squad["name"].as_str(),"members":members,
                "memberInstances":member_instances,
            })
        })
        .collect();
    (Some(squads), saved.is_none())
}

fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn instance(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|id| *id > 0)
}

fn skill(skill: &Value) -> Option<Value> {
    let id = skill["skillId"].as_str().filter(|id| !id.is_empty())?;
    let unlock = skill["unlock"]
        .as_bool()
        .or_else(|| integer(&skill["unlock"]).map(|n| n == 1));
    Some(json!({"id":id, "unlock":unlock, "specializeLevel":integer(&skill["specializeLevel"])}))
}

fn operator(key: &str, row: &Value) -> Option<Value> {
    let instance_id = key
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0)
        .or_else(|| instance(&row["instId"]));
    let current = row["currentTmpl"].as_str().filter(|id| !id.is_empty());
    let active = current.and_then(|id| row["tmpl"].get(id));
    let field = |key| {
        active
            .and_then(|data| data.get(key))
            .or_else(|| row.get(key))
    };
    // 仅读当前形态、当前模组，不转交完整背包或账号档案。
    let equip_id = field("currentEquip")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    let equip = equip_id.and_then(|id| field("equip")?.get(id));
    let locked = equip.and_then(|v| {
        v["locked"]
            .as_bool()
            .or_else(|| integer(&v["locked"]).map(|n| n != 0))
    });
    let skills: Vec<_> = field("skills")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(skill)
        .collect();
    Some(json!({
        "id": row["charId"].as_str()?,
        "instanceId": instance_id,
        "level": integer(&row["level"]),
        "phase": integer(&row["evolvePhase"]),
        "gainTime": integer(&row["gainTime"]),
        "favorPoint": row["favorPoint"].as_f64()
            .or_else(|| row["favorPoint"].as_str()?.parse::<f64>().ok())
            .filter(|value| value.is_finite()),
        "potential": integer(&row["potentialRank"]),
        "skillLevel": integer(&row["mainSkillLvl"]),
        "exp": integer(&row["exp"]),
        "currentTmpl": current,
        "skills": skills,
        "defaultSkillIndex": field("defaultSkillIndex").and_then(integer),
        "currentEquip": equip_id,
        "equipLevel": equip.and_then(|v| integer(&v["level"])),
        "equipLocked": locked,
        "skin": field("skin").and_then(Value::as_str).filter(|id| !id.is_empty()),
    }))
}
