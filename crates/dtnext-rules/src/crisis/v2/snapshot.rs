use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_set};
use crate::RuleError;

pub(super) fn build(
    score_current: &[i64; 6],
    score_record: &[i64; 6],
    comments_old: &[String],
    comments_new: &[String],
    rune_ids: &[String],
    now: i64,
    left_hp: Option<i64>,
    squad: &[Value],
    assist: Option<&Value>,
) -> Value {
    let common = json!({
        "scoreCurrent": score_current,
        "CommentOld": comments_old,
        "CommentNew": comments_new,
        "rune": rune_ids,
        "ts": now,
    });
    let mut simple = common.clone();
    simple["squad"] = Value::Array(
        squad
            .iter()
            .filter_map(|operator| {
                let id = operator["charId"].as_str()?;
                Some(json!({"charId": id, "tmplId": operator["currentTmpl"]}))
            })
            .collect(),
    );
    simple["assistSkinId"] = json!(assist
        .and_then(|operator| {
            operator["currentTmpl"]
                .as_str()
                .and_then(|id| operator["tmpl"][id]["skinId"].as_str())
                .or_else(|| operator["skinId"].as_str())
        })
        .unwrap_or_default());

    let detail = left_hp.map(|left_hp| {
        let mut detail = common;
        detail["leftHp"] = json!(left_hp);
        detail["scoreRecord"] = json!(score_record);
        detail["squad"] = json!(squad);
        detail["assistFriend"] = json!(assist);
        detail
    });
    json!({"simple": simple, "detail": detail})
}

pub(super) fn record(
    state: &mut PlayerState,
    season_id: &str,
    snapshot: Value,
) -> Result<(), RuleError> {
    ext_set(state, &["crisis", "v2Snapshots", season_id], snapshot)?;
    Ok(())
}

pub fn get(state: &mut PlayerState) -> Value {
    let mut response = json!({"simple": {}, "detail": {}});
    if let Some(Value::Object(seasons)) = ext_get(state, &["crisis", "v2Snapshots"]) {
        // 客户端成就页按赛季 ID 先查详细快照，再查简要快照。
        for (season, snapshot) in seasons {
            for key in ["simple", "detail"] {
                if let Some(entry @ Value::Object(_)) = snapshot.get(key) {
                    response[key][&season] = entry.clone();
                }
            }
        }
    }
    response
}
