use dtnext_rules_core::prelude::*;
use super::*;

const REWARD_ONLY: &str = "REWARD_ONLY";

pub(super) fn refresh_reward_only(state: &mut PlayerState, id: &str) -> RuleResult {
    if !state.contains(&["activity", REWARD_ONLY, id]) {
        state.set_value(
            &["activity", REWARD_ONLY, id],
            serde_json::json!({"choice":"","hit":""}),
        )?;
    }
    Ok(())
}

pub(super) fn reward_only(
    state: &mut PlayerState,
    event: Event<'_>,
    pool_id: Option<&str>,
    claim: bool,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, REWARD_ONLY)?;
    activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let pool_id = require_string(pool_id, "poolId")?;
    if claim
        && now
            < config["constData"]["claimStartTime"].as_i64().or_internal("特别招募缺少开始时间")?
    {
        return Err(RuleError::bad_request("特别招募领取尚未开放"));
    }
    let pool = config["rewardPoolDataDict"].get(pool_id).or_bad_request("特别招募队列不存在")?;
    let mut activity = activity_state(state, REWARD_ONLY, id)?;
    if activity.field_str("hit")
        .is_some_and(|value| !value.is_empty())
    {
        return Ok(Map::new());
    }
    activity.insert("choice".into(), Value::from(pool_id));
    let mut response = Map::new();
    if claim {
        let chars = pool["charIdList"]
            .as_array().filter(|list| !list.is_empty()).or_internal("特别招募队列为空")?;
        let roll = crate::random::splitmix64(activity_seed(state, id, 0));
        let id_at = (roll % chars.len() as u64) as usize;
        let char_id = chars[id_at]
            .as_str().filter(|id| !id.is_empty()).or_internal("特别招募干员配置无效")?;
        let grant = crate::char_grant::grant_char(state, package, now, char_id, "CLASSIC")?;
        state.record_rule("按选定的特别招募队列领取干员");
        activity.insert("hit".into(), Value::from(char_id));
        let potent = grant
            .potent
            .map(|potent| serde_json::json!({"delta":potent.delta,"now":potent.now}));
        response.insert(
            "charGet".into(),
            serde_json::json!({
                "charInstId": grant.char_inst_id,
                "charId": grant.char_id,
                "isNew": grant.is_new,
                "itemGet": granted_json(&grant.items),
                "potent": potent,
            }),
        );
    } else {
        activity.entry("hit").or_insert_with(|| Value::from(""));
    }
    write_activity(state, REWARD_ONLY, id, activity)?;
    Ok(response)
}
