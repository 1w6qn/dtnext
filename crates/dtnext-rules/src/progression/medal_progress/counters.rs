//! 各玩法的事件累计入口。

use super::*;

pub(crate) fn record_sandbox_v2(state: &mut PlayerState, topic: &str, char_id: Option<&str>) {
    let key = match char_id {
        Some(id) => format!("Sbv2BattleFinishWithChar|{topic}|{id}"),
        None => format!("Sbv2PassRiftCount|{topic}"),
    };
    bump_counter(state, &key, 1);
}

pub(crate) fn record_sandbox_v2_catch(state: &mut PlayerState, topic: &str, item: &str, count: i64) {
    if count <= 0 {
        return;
    }
    let path = &["medal", "sandboxV2Catches", topic, item];
    let total = crate::ext::ext_get_i64(state, path).unwrap_or(0).saturating_add(count);
    let _ = crate::ext::ext_set_i64(state, path, total);
}

pub(crate) fn record_rlv2_weather_clear(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
) -> Result<(), RuleError> {
    let template = "Rlv2KillWeather";
    bump_counter(state, &format!("{template}|{theme}"), 1);
    settle_event_counter_medals(state, pkg, now, template)?;
    Ok(())
}

/// 勋章 RecruitCount：每次公开招募完成 +1（`recruit::finish_normal_gacha` 调用）。
pub fn record_recruit(state: &mut PlayerState) {
    bump_counter(state, "RecruitCount", 1);
}

/// 勋章 ActivityCoinCost：活动商店代币消耗累计（按商店 id 记账，刷新时按活动 id 汇总）。
pub fn record_activity_coin(state: &mut PlayerState, shop_id: &str, cost: i64) {
    if shop_id.is_empty() || cost <= 0 {
        return;
    }
    bump_counter(state, &format!("ActivityCoinCost|{shop_id}"), cost);
}

/// TotalCheckinCount 只计成功签到。
pub fn record_checkin(state: &mut PlayerState) {
    bump_counter(state, "TotalCheckinCount", 1);
}

/// 勋章 CrisisUseAssist / CrisisV2UseAssist：危机合约结算确认「使用助战」时按赛季 +1。
///
/// 计数器键 `模板|赛季`：V1/V2 各自独立；refresh_medals 按「存档基线 + 该计数器」回算进度。
pub fn record_crisis_assist(state: &mut PlayerState, template: &str, season_id: &str) {
    let Some(key) = counter_key(template, &[season_id.to_string()]) else {
        return;
    };
    bump_counter(state, &key, 1);
}

pub(crate) fn record_rebuild_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    let template = crate::act46side::MEDAL_TEMPLATE;
    let key = format!("{template}|{activity_id}");
    bump_counter(state, &key, 1);
    settle_event_counter_medals(state, package, now, template)?;
    Ok(())
}

pub(crate) fn record_full_potential_overflow(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let template = "FullPotentialOverflow";
    let next = counter_value(state, template).saturating_add(1);
    crate::ext::ext_set_i64(state, &["medal", "counters", template], next)?;
    settle_event_counter_medals(state, package, now, template)?;
    Ok(())
}
