use super::*;

const REWARD_ONLY: &str = "REWARD_ONLY";
const YEAR_5: &str = "YEAR_5_GENERAL";
const YEAR_5_ID: &str = "act1mainss";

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
    body: &Value,
    claim: bool,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, REWARD_ONLY)?;
    activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let pool_id = request_string(body, "poolId")?;
    if claim
        && now
            < config["constData"]["claimStartTime"]
                .as_i64()
                .ok_or_else(|| RuleError::internal("特别招募缺少开始时间"))?
    {
        return Err(bad_request("特别招募领取尚未开放"));
    }
    let pool = config["rewardPoolDataDict"]
        .get(pool_id)
        .ok_or_else(|| bad_request("特别招募队列不存在"))?;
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

fn year5_state(state: &mut PlayerState, id: &str) -> Result<Map<String, Value>, RuleError> {
    let mut activity = activity_state(state, YEAR_5, id)?;
    activity
        .entry("unconfirmedPoints")
        .or_insert(Value::from(0));
    activity.entry("nextRewardIndex").or_insert(Value::from(1));
    activity.entry("coin").or_insert(Value::from(0));
    activity
        .entry("favorList")
        .or_insert_with(|| Value::Array(Vec::new()));
    Ok(activity)
}

pub(super) fn refresh_year5(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let activity = year5_state(state, id)?;
    write_activity(state, YEAR_5, id, activity)
}

pub fn record_ap(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    ap: i64,
) -> Result<(), RuleError> {
    if ap <= 0 {
        return Ok(());
    }
    let Some(basic) = package.record(TABLE, "BasicInfo", YEAR_5_ID) else {
        return Ok(());
    };
    if now < basic.i64("StartTime").unwrap_or(i64::MAX) || now > basic.i64("EndTime").unwrap_or(0) {
        return Ok(());
    }
    let Some(stage) = package.record("stage_table", "Stages", stage_id) else {
        return Ok(());
    };
    let kind = package.enum_name(
        "enum__Torappu_StageType",
        stage.i64("StageType").unwrap_or(0),
    );
    if !matches!(kind, Some("MAIN" | "DAILY")) {
        return Ok(());
    }
    let mut activity = year5_state(state, YEAR_5_ID)?;
    let points = activity["unconfirmedPoints"]
        .as_i64()
        .unwrap_or(0)
        .saturating_add(ap);
    activity.insert("unconfirmedPoints".into(), Value::from(points));
    write_activity(state, YEAR_5, YEAR_5_ID, activity)
}

pub(super) fn year5_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, YEAR_5)?;
    activity_window(package, id, now)?;
    let config = detail(package, "Year5GeneralData", id)
        .ok_or_else(|| RuleError::internal("战备物资配置缺失"))?;
    let step = config
        .table("ConstData")
        .and_then(|row| row.i64("RewPoint"))
        .filter(|step| *step > 0)
        .ok_or_else(|| RuleError::internal("战备物资理智门槛无效"))?;
    let list = config
        .list("UnlimitedApRewards")
        .filter(|list| !list.is_empty())
        .ok_or_else(|| RuleError::internal("战备物资奖励列表缺失"))?;
    let mut activity = year5_state(state, id)?;
    let points = activity["unconfirmedPoints"]
        .as_i64()
        .filter(|points| *points >= 0)
        .ok_or_else(|| RuleError::internal("战备物资理智进度无效"))?;
    let count = (points / step).min(366);
    if count == 0 {
        return Ok(response_field("items", &[]));
    }
    let length = list.len() as i64;
    let next = activity["nextRewardIndex"]
        .as_i64()
        .filter(|index| (1..=length).contains(index))
        .ok_or_else(|| RuleError::internal("战备物资奖励索引无效"))?;
    let mut rewards = Vec::new();
    for offset in 0..count {
        let index = ((next - 1 + offset) % length) as usize;
        let item = list
            .table(index)
            .and_then(|row| row.table("RewardItem"))
            .ok_or_else(|| RuleError::internal("战备物资奖励无效"))?;
        rewards.push(RewardBundle::from_record(package, item));
    }
    // 慈悲灯塔（2024 年五周年）战备物资的理智小样于 05-27 03:59 到期。
    let expiry = serde_json::json!({"ap_supply_lt_010": 1716753599_i64});
    let items = grant_activity_rewards(state, package, now, id, &rewards, Some(&expiry))?;
    activity.insert(
        "unconfirmedPoints".into(),
        Value::from(points - count * step),
    );
    activity.insert(
        "nextRewardIndex".into(),
        Value::from((next - 1 + count) % length + 1),
    );
    write_activity(state, YEAR_5, id, activity)?;
    Ok(response_field("items", &items))
}
