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
    event.require_reward(REWARD_ONLY)?;
    let config = require_dyn_act_config(package, id)?;
    let pool_id = require_string(pool_id, "poolId")?;
    let constants = &config["constData"];
    // 2026 感谢庆典预选在 07:00 结束，招募在 12:00 版本更新后开放。
    let preselection_end = constants.field_i64("claimStartTime").or_internal("特别招募缺少预选结束时间")?;
    let recruitment_start = constants.field_i64("countTime").or_internal("特别招募缺少招募开始时间")?;
    RuleError::reject_if(now < recruitment_start && (claim || now >= preselection_end), "特别招募尚未开放")?;
    if claim {
        let stage = constants.field_str("unlockLevelId").or_internal("特别招募缺少解锁关卡")?;
        RuleError::reject_if(!dtnext_rules_core::activity::stage_cleared(state, stage), "特别招募解锁关卡尚未通关")?;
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
        let char_id = event.draw_character(state, chars, 0)
            .filter(|id| !id.is_empty()).or_internal("特别招募干员配置无效")?;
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
