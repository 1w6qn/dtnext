use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::COMPLETE_STATE;
use crate::activities::shared::sidestory::battle::{first_item, fixed_item};
use super::content;

pub(super) fn plan(package: &Package, info: Record<'_>, stage: &str, rank: i64, first: bool)
    -> RuleResult<(Vec<RewardBundle>, Vec<RewardBundle>)>
{
    let mut regular = Vec::new();
    let mut first_rewards = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let display = info.list("DisplayDetailRewards").or_internal("炼金奖励表缺少展示条目")?;
    for i in 0..display.len() {
        let row = display.table(i).or_internal("炼金奖励条目无效")?;
        let id = row.nonempty_str("Id").or_internal("炼金奖励缺少物品标识")?;
        let ty = row.i64("Type").and_then(|v| package.enum_name(dtnext_rules_core::reward::ITEM_TYPE_ENUM, v));
        let kind = package.enum_name("enum__Torappu_StageDropType", row.i64_or_zero("DropType"));
        let (target, item) = match kind {
            Some("COMPLETE" | "ONCE") if first => (&mut first_rewards, first_item(package, info, id)),
            Some("COMPLETE" | "ONCE") => continue,
            Some("NORMAL") => (&mut regular, fixed_item(package, info, rank, id)),
            _ => return Err(RuleError::internal(format!("炼金奖励类别未经原包确认：{stage}/{id}"))),
        };
        if !seen.insert((kind, id)) { continue; }
        let item = item.filter(|item| ty == Some(item.item_type.as_str())).ok_or_else(||
            RuleError::internal(format!("原包 MeldingDropDict 缺少 {rank} 星炼金奖励的数量或完整权重：{stage}/{id}")))?;
        target.push(item);
    }
    Ok((regular, first_rewards))
}

pub(crate) fn require_battle_drops(package: &Package, stage: &str, started_at: i64, first: bool) -> RuleResult {
    if !super::is_stage(stage) { return Ok(()); }
    let Some(id) = content::active(package, stage, started_at) else { return Ok(()) };
    let activity = content::load(package, id)?;
    if let Some(info) = activity.stage_drops.get(stage) {
        for rank in [2, COMPLETE_STATE] { plan(package, *info, stage, rank, first)?; }
    }
    Ok(())
}
