use dtnext_rules_core::prelude::*;

use super::battle::CrisisV2Finish;
use super::squad::Squad;
use crate::ext::{ext_get, ext_set};

#[derive(Default)]
pub struct V2Snapshot {
    pub simple: Map<String, Value>,
    pub detail: Map<String, Value>,
}

pub fn get(state: &mut PlayerState) -> V2Snapshot {
    let mut response = V2Snapshot::default();
    let Some(Value::Object(seasons)) = ext_get(state, &["crisis", "v2Snapshots"]) else {
        return response;
    };
    // 客户端按赛季 ID 先找详细快照，再回退到简要快照。
    for (season, mut snapshot) in seasons {
        if let Some(simple) = snapshot.get_mut("simple").filter(|entry| entry.is_object()) {
            response.simple.insert(season.clone(), simple.take());
        }
        if let Some(detail) = snapshot.get_mut("detail").filter(|entry| entry.is_object()) {
            response.detail.insert(season, detail.take());
        }
    }
    response
}

pub(super) fn record(
    state: &mut PlayerState,
    season_id: &str,
    outcome: &CrisisV2Finish,
    squad: Squad<'_>,
    left_hp: Option<i64>,
) -> RuleResult {
    let mut simple = json!({
        "scoreCurrent": outcome.score_current,
        "CommentOld": outcome.comment_old,
        "CommentNew": outcome.comment_new,
        "rune": outcome.rune_ids,
        "ts": outcome.ts,
    });
    let detail = left_hp.map(|left_hp| {
        let mut detail = simple.clone();
        detail["leftHp"] = json!(left_hp);
        // 结算回执保留挑战前的纪录，快照展示本次打破纪录的分数。
        detail["scoreRecord"] = json!(outcome.score_current);
        detail["squad"] = json!(squad.operators);
        detail["assistFriend"] = json!(squad.assist);
        detail
    });
    simple["squad"] = Value::Array(squad.operators.iter().filter_map(simple_operator).collect());
    simple["assistSkinId"] = json!(squad.assist.and_then(assist_skin).unwrap_or_default());
    ext_set(
        state,
        &["crisis", "v2Snapshots", season_id],
        json!({"simple": simple, "detail": detail}),
    )?;
    Ok(())
}

fn simple_operator(operator: &Value) -> Option<Value> {
    let id = operator["charId"].as_str()?;
    Some(json!({"charId": id, "tmplId": operator["currentTmpl"]}))
}

fn assist_skin(operator: &Value) -> Option<&str> {
    operator["currentTmpl"]
        .as_str()
        .and_then(|id| operator["tmpl"][id]["skinId"].as_str())
        .or_else(|| operator["skinId"].as_str())
}
