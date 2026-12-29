//! 控制队列在玩家请求之间读同一版本。只投影排班所需字段，不推进业务时钟。
use crate::resources::ShardResources;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dtnext_state::PlayerState;
use flate2::{write::GzEncoder, Compression};
use serde_json::{json, Map, Value};

fn project<'a>(state: &mut PlayerState, root: &[&'a str], fields: &[&'a str]) -> Value {
    let mut row = Map::new();
    let mut path = root.to_vec();
    for key in fields {
        path.push(key);
        if let Some(value) = state.get(&path) {
            row.insert((*key).to_owned(), value);
        }
        path.pop();
    }
    Value::Object(row)
}

pub(in crate::control) fn read(state: &mut PlayerState, resources: &ShardResources) -> Result<Option<Vec<u8>>> {
    let Some(layout) = state.get(&["building"]) else {
        return Ok(None);
    };
    if !layout["roomSlots"].as_object().is_some_and(|rooms| {
        rooms.values().any(|room| {
            room["state"].as_i64() == Some(2)
                && matches!(room["roomId"].as_str(), Some("TRADING" | "MANUFACTURE"))
        })
    }) {
        return Ok(None);
    }
    let package = resources
        .package
        .as_ref()
        .context("base plan: no active package")?;
    let mut chars = Map::new();
    for key in state.object_keys(&["troop", "chars"]).unwrap_or_default() {
        let row = project(
            state,
            &["troop", "chars", &key],
            &["instId", "charId", "level", "evolvePhase", "favorPoint"],
        );
        chars.insert(key, row);
    }
    let mut stages = Map::new();
    for req in resources
        .building.production.formulas
        .values()
        .flat_map(|f| &f.require_stages)
    {
        if let Some(value) = state.get_i64(&["dungeon", "stages", &req.stage_id, "state"]) {
            stages.insert(req.stage_id.clone(), json!({"state": value}));
        }
    }
    let view = json!({
        "schema": 1, "contentHash": package.content_hash, "stateVersion": state.version(),
        "user": {
            "status": project(state, &["status"], &["uid", "gold", "diamondShard", "lastRefreshTs"]),
            "building": layout,
            "inventory": state.get(&["inventory"]).unwrap_or_else(|| json!({})),
            "troop": {"chars": chars},
            "dungeon": {"stages": stages},
            "pushFlags": project(state, &["pushFlags"], &["hasClues"]),
            "dnExt": project(state, &["dnExt"], &["building"]),
        }
    });
    // 管理面分区仍受 256 KiB 限制；不提限、不分次拼接活动存档。
    let raw = serde_json::to_vec(&view)?;
    ensure!(
        raw.len() <= 8 * 1024 * 1024,
        "base plan projection too large"
    );
    let mut out = GzEncoder::new(Vec::new(), Compression::fast());
    std::io::Write::write_all(&mut out, &raw)?;
    let envelope = serde_json::to_vec(&json!({
        "encoding": "gzip+base64", "bytes": raw.len(), "payload": STANDARD.encode(out.finish()?)
    }))?;
    ensure!(envelope.len() <= 256 * 1024, "base plan envelope too large");
    Ok(Some(envelope))
}
