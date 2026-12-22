//! Authored historical activities are not ordinary starts with an extra label.
use super::Mode;
use dtnext_rules_core::prelude::*;

pub(super) fn require_playable(
    pkg: &Package, detail: &Record<'_>, id: Option<&str>, mode: Mode, now: i64,
) -> RuleResult {
    let Some(id) = id.filter(|id| !id.is_empty()) else { return Ok(()); };
    let activity = detail.table("Activity").or_bad_request("当前主题没有该集成战略活动")?;
    let row = activity.dict_record("BasicDatas", id)
        .filter(|row| row.str("Id") == Some(id)).or_bad_request("当前主题没有该集成战略活动")?;
    let start = row.i64("StartTime").filter(|&ts| ts > 0).or_internal("原包活动缺少开始时间")?;
    let end = row.i64("EndTime").filter(|&ts| ts >= start).or_internal("原包活动缺少有效结束时间")?;
    RuleError::reject_if(!(start..=end).contains(&now), "集成战略活动不在原包开放时段")?;
    RuleError::reject_if(
        row.i64("ValidMode") != Some(crate::rlv2::mode_id(mode.id())), "集成战略活动不支持该模式",
    )?;
    let kind = row.i64("Type").and_then(|raw| pkg.enum_name("enum__Torappu_RoguelikeActivityType", raw));
    if kind == Some("SEED_MODE") && row.bool("IsPresentSeedMode") == Some(true) {
        let native = activity.table("ActivityTable")
            .and_then(|data| data.dict_record("SeedModeDict", id))
            .and_then(|data| data.list("OfficialSeedDataList"));
        RuleError::internal_if(native.is_none_or(|rows| rows.is_empty()), "原包缺少该活动预设目录")?;
        // The display tokens and difficulty suffix do not specify native map
        // construction. Never silently run the regular randomized opening.
        return Err(RuleError::bad_request("该历史预设缺少已验证的种子输入和同图生成规则，不能以常规地图替代"));
    }
    Err(RuleError::bad_request("该原包活动类型尚无可验证的开局规则"))
}
