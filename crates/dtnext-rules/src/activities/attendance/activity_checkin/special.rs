use super::*;

const REWARD_ONLY: &str = "REWARD_ONLY";

pub(super) fn refresh_reward_only(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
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
    package: &Package,
    now: i64,
    id: &str,
    pool_id: Option<&str>,
    claim: bool,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, REWARD_ONLY)?;
    activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let pool_id = require_string(pool_id, "poolId")?;
    if claim
        && now
            < config["constData"]["claimStartTime"]
                .as_i64()
                .ok_or_else(|| RuleError::internal("特别招募缺少开始时间"))?
    {
        return Err(RuleError::bad_request("特别招募领取尚未开放"));
    }
    let pool = config["rewardPoolDataDict"]
        .get(pool_id)
        .ok_or_else(|| RuleError::bad_request("特别招募队列不存在"))?;
    let mut activity = activity_state(state, REWARD_ONLY, id)?;
    if activity
        .get("hit")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
    {
        return Ok(Map::new());
    }
    activity.insert("choice".into(), Value::from(pool_id));
    let mut response = Map::new();
    if claim {
        let chars = pool["charIdList"]
            .as_array()
            .filter(|list| !list.is_empty())
            .ok_or_else(|| RuleError::internal("特别招募队列为空"))?;
        let roll = crate::random::splitmix64(activity_seed(state, id, 0));
        let id_at = (roll % chars.len() as u64) as usize;
        let char_id = chars[id_at]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("特别招募干员配置无效"))?;
        let grant = crate::char_grant::grant_char(state, package, now, char_id, "CLASSIC")?;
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
