use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::COMPLETE_STATE;
use crate::activities::shared::side_story::battle::FixedDrops;
use super::content;

pub(super) fn plan(
    package: &Package, edition: &str, info: Record<'_>, stage: &str, started_at: i64,
    rank: i64, first: bool, battle_id: Option<&str>,
) -> RuleResult<(Vec<RewardBundle>, Vec<RewardBundle>)> {
    let mut regular = Vec::new();
    let mut sampled = Vec::new();
    let mut first_rewards = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let display = info.list("DisplayDetailRewards").or_internal("炼金奖励表缺少展示条目")?;
    let drops = FixedDrops { pkg: package, edition, stage, rank, info: Some(info) };
    for i in 0..display.len() {
        let row = display.table(i).or_internal("炼金奖励条目无效")?;
        let id = row.nonempty_str("Id").or_internal("炼金奖励缺少物品标识")?;
        let ty = row.enum_name("Type", dtnext_rules_core::reward::ITEM_TYPE_ENUM);
        let kind = row.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE);
        let (target, once) = match kind {
            Some("COMPLETE" | "ONCE") if first && rank == COMPLETE_STATE => (&mut first_rewards, true),
            Some("COMPLETE" | "ONCE") => continue,
            Some("NORMAL") => (&mut regular, false),
            _ => return Err(RuleError::internal(format!("炼金奖励类别未经原包确认：{stage}/{id}"))),
        };
        if !seen.insert((kind, id)) { continue; }
        let item = drops.item(once, id, None);
        if kind == Some("NORMAL") && item.is_none() && ty == Some("ACTIVITY_ITEM") {
            // 通关评级共用展示表，逐局样本只覆盖三星。二星只发原包或目录明定的奖励。
            if rank == COMPLETE_STATE { sampled.push(id); }
            continue;
        }
        let item = item.filter(|item| ty == Some(item.item_type.as_str())).ok_or_else(||
            RuleError::internal(format!("缺少已核实的 {rank} 星炼金奖励数量或完整权重：{edition}/{stage}/{id}")))?;
        if item.count > 0 { target.push(item); }
    }
    regular.extend(crate::battle::drop_patterns::event_items(
        package, edition, stage, started_at, &sampled, battle_id,
    )?);
    Ok((regular, first_rewards))
}

pub(crate) fn require_battle_drops(package: &Package, stage: &str, started_at: i64, first: bool) -> RuleResult {
    if !super::is_stage(stage) { return Ok(()); }
    let Some(id) = content::active(package, stage, started_at) else { return Ok(()) };
    let activity = content::load(package, id)?;
    if let Some(info) = activity.stage_drops.get(stage) {
        plan(package, id, *info, stage, started_at, COMPLETE_STATE, first, None)?;
    }
    Ok(())
}
