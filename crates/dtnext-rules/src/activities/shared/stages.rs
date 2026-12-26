use dtnext_rules_core::prelude::*;
use dtnext_state::DungeonStageField;
use dtnext_rules_core::activity::story_collection;
use dtnext_rules_core::stage::{
    self, StandardBattleStage, STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER,
};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use super::sidestory::SideStory;
use crate::{
    act5d0::STAGES as ACT5D0, act19side::STAGES as ACT19, act20side::STAGES as ACT20, act21side::STAGES as ACT21,
    act25side::content::STAGES as ACT25, act27side::event::STAGES as ACT27,
    act29side::STAGES as ACT29, act38side::STAGES as ACT38, act42side::economy::STAGES as ACT42,
    act44side::STAGES as ACT44, act46side::battle::STAGES as ACT46,
};
use crate::act27side::event as volcano;
use crate::act32side::{self, battle as crystal_arrow};
use crate::act3d0::battle::{
    self as obsidian, BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry,
};
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;

mod unlock;
pub(crate) use unlock::scan_unlock_chain;

pub(in crate::activities) fn record_start(state: &mut PlayerState, stage: &str) -> RuleResult {
    let mut entry = state.dungeon_stage_entry_with_defaults(stage)?;
    let count = entry.get(DungeonStageField::StartTimes);
    entry.set(DungeonStageField::StartTimes, count.saturating_add(1));
    state.put_dungeon_stage_entry(entry)?;
    Ok(())
}

pub(in crate::activities) fn record_result(
    state: &mut PlayerState,
    stage: &str,
    rank: i64,
) -> RuleResult<i64> {
    let mut entry = state.dungeon_stage_entry_with_defaults(stage)?;
    let previous = entry.get(DungeonStageField::State);
    entry.set(DungeonStageField::State, previous.max(rank));
    if rank >= 2 {
        let count = entry.get(DungeonStageField::CompleteTimes);
        entry.set(DungeonStageField::CompleteTimes, count.saturating_add(1));
    }
    state.put_dungeon_stage_entry(entry)?;
    Ok(previous)
}

pub(crate) fn favor_chars(detail: Record<'_>, now: i64) -> RuleResult<Vec<&str>> {
    let Some(rows) = detail.list("FavorUpList") else { return Ok(Vec::new()) };
    let mut result = Vec::new();
    for index in 0..rows.len() {
        let row = rows.table(index).and_then(|row| row.table("Value"))
            .or_internal("活动信赖加成条目无效")?;
        let start = row.require_i64("DisplayStartTime")?;
        let end = row.require_i64("DisplayEndTime")?;
        if now >= start && (end <= 0 || now <= end) {
            result.push(row.require_str("CharId")?);
        }
    }
    Ok(result)
}

pub(crate) fn unlocked_stage(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Option<StandardBattleStage> {
    let stage = resolve_stage_at(package, stage_id, now)?;
    stage::stage_conditions_satisfied(state, &stage.unlock_conditions).then_some(stage)
}

pub(crate) fn resolve_stage_at(package: &Package, stage_id: &str, now: i64) -> Option<StandardBattleStage> {
    let mut stage = match stage_record_at(package, stage_id, now) {
        Some(row) => stage_from_record(package, stage_id, &row, now)?,
        None => stage::paradox_stage(package, stage_id)?,
    };
    if let Some(zone) = crate::default_activity::limited_zone(package, stage_id, now)
        .map(str::to_owned)
        .or_else(|| crate::act9d0::limited_zone(package, stage_id, now))
        .or_else(|| crate::act35side::live_zone(package, stage_id, now))
    {
        stage.zone_id = zone;
    }
    crate::act25side::content::stage_variant(package, now, &mut stage);
    volcano::apply_original_challenge(package, now, &mut stage);
    for story in [&ACT38, &ACT42, &ACT44] {
        story.restore_original_zone(package, now, &mut stage);
    }
    snow_mountain::stage_variant(package, now, &mut stage);
    Some(stage)
}

pub(crate) fn stage_record_at<'a>(
    package: &'a Package,
    stage_id: &str,
    now: i64,
) -> Option<dtnext_data::Record<'a>> {
    if crate::mainss::is_permanent_stage(package, stage_id, now)
        || crate::act9d0::retro_stage(package, stage_id, now)
        || crate::act11d0::retro_stage(package, stage_id, now)
        || crate::act13d5::retro_stage(package, stage_id, now)
        || [&ACT5D0, &ACT20, &ACT19, &ACT21, &ACT25, &ACT27, &ACT29]
            .iter().any(|story| story.is_retro(package, stage_id, now))
        || crate::act35side::retro_stage(package, stage_id, now)
        || [&ACT38, &ACT42, &ACT44, &ACT46].iter().any(|story| story.is_retro(package, stage_id, now))
    {
        package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
    } else {
        package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
    }
}

/// 只用于提前排除未解锁关卡。实际版本仍由 stage_record_at 按时间选取。
pub(crate) fn common_stage_prerequisites(package: &Package, id: &str) -> Option<Vec<(String, i64)>> {
    let row = package.record(STAGE_TABLE, STAGES_CONTAINER, id)?;
    let retro = package.record(RETRO_TABLE, RETRO_STAGE_LIST, id);
    // 周年章节会限时解除部分前置，缺少回溯记录时还可能走无前置的悖论模拟。
    if row.str("ZoneId") == Some(year5::ZONE_ID)
        || retro.is_some_and(|r| r.str("ZoneId") == Some(year5::ZONE_ID))
        || (retro.is_none() && stage::is_paradox_stage(package, id.trim()))
    {
        return Some(Vec::new());
    }
    let retro_conditions = match &retro {
        Some(record) => Some(stage::prerequisites(package, record)?.collect::<Vec<_>>()),
        None => None,
    };
    Some(stage::prerequisites(package, &row)?
        .filter(|condition| retro_conditions.as_ref().is_none_or(|rules| rules.contains(condition)))
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect())
}

pub(crate) fn stage_from_record(
    package: &Package,
    stage_id: &str,
    record: &Record<'_>,
    now: i64,
) -> Option<StandardBattleStage> {
    let zone_id = record.nonempty_str("ZoneId")?;
    let archived_rewards = if crate::act12side::is_stage(stage_id) && crate::act12side::archived(package, now)
    {
        package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
    } else {
        None
    };
    let reward_record = archived_rewards.as_ref().unwrap_or(record);
    let timely_drops = (zone_id == year5::ZONE_ID)
        .then(|| year5::stages::temporary_drops(package, stage_id, now))
        .flatten();
    let drops = timely_drops.or_else(|| reward_record.table("StageDropInfo"));
    let mut stage = stage::stage_from_record(package, stage_id, record, drops)?;
    if timely_drops.is_some() {
        stage.first_rewards.retain(|reward| reward.id != year5::COIN_ID);
        stage.drop_entries.retain(|entry| entry.item_id != year5::COIN_ID);
    }
    if zone_id == year5::ZONE_ID {
        stage
            .unlock_conditions
            .retain(|(id, _)| !year5::lift_prerequisite(package, now, id));
    }
    Some(stage)
}

pub(crate) fn resolve_obsidian_stage(
    package: &Package,
    stage_id: &str,
    edition: ObsidianEdition,
    now: i64,
) -> Option<(StandardBattleStage, ObsidianBattleEntry)> {
    let record = obsidian::stage_record(package, stage_id, edition)?;
    let mut stage = stage_from_record(package, stage_id, &record, now)?;
    let entry = obsidian::configure(&mut stage, &record, edition, now)?;
    Some((stage, entry))
}

/// 以下玩法由专用入口建立战斗，普通开战和自动补建都必须跳过。
fn requires_separate_entry(package: &Package, stage_id: &str) -> bool {
    crate::vec_break::stage_belongs(package, stage_id)
        || dtnext_rules_core::activity::boss_rush_stage_belongs(package, stage_id)
        || crate::act_dp::stage_belongs(package, stage_id)
        || crate::football::stage_belongs(package, stage_id)
        || crate::halfidle::stage_belongs(stage_id)
        || crate::act42d0::stage_belongs(package, stage_id)
}

pub(crate) fn resolve_player_stage_at(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Option<(StandardBattleStage, Option<ObsidianBattleEntry>)> {
    if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
        if !obsidian::available(state, package, now, stage_id, edition) {
            return None;
        }
        let (stage, entry) = resolve_obsidian_stage(package, stage_id, edition, now)?;
        return Some((stage, Some(entry)));
    }
    if requires_separate_entry(package, stage_id)
        || crate::multiplay_verify2::stage_belongs(package, stage_id)
        || (crate::multiplayer::interlock::stage_belongs(stage_id)
            && !crate::multiplayer::interlock::training_open(state, package, stage_id, now))
    {
        return None;
    }
    let stage = resolve_stage_at(package, stage_id, now)?;
    if stage_not_open_yet(package, &stage.stage_id, now)
        || (stage.zone_id == year5::ZONE_ID && !year5::chapter_ready(state, package, now))
        || !crate::mainss::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act9d0::player_stage_open(state, package, &stage.stage_id, now)
        || (stage.stage_id == year5::EG6 && !year5::hidden_story_open(state))
        || (act32side::stage_belongs(&stage.stage_id) && !act32side::unlocked(state))
        || !crate::act11d0::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act13d5::player_stage_open(state, package, &stage.stage_id, now)
        || !ACT5D0.player_open(state, package, &stage.stage_id, now)
        || (crate::act36side::is_stage(&stage.stage_id) && !crate::act36side::entered(state))
        || !crate::act12side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_item_unlocked(state, package, &stage.stage_id)
        || [&ACT19, &ACT20, &ACT21, &ACT25, &ACT27, &ACT29]
            .iter().any(|story| !story.player_open(state, package, &stage.stage_id, now))
        || !crate::act35side::player_stage_open(state, package, &stage.stage_id, now)
        || [&ACT38, &ACT42, &ACT44, &ACT46]
            .iter().any(|story| !story.player_open(state, package, &stage.stage_id, now))
        || SideStory::for_stage(&stage.stage_id).is_some_and(|story| !story.can_start(state, &stage.stage_id))
        || (story_collection::stage_belongs(package, &stage.stage_id)
            && !story_collection::entered(state))
    {
        return None;
    }
    Some((stage, None))
}

// 常驻关可能没有时间窗，EndTs 非正表示开放后常驻。此处只拦截整段在未来的窗口。
pub fn stage_not_open_yet(package: &Package, stage_id: &str, now: i64) -> bool {
    let open = crate::mainss::stage_open(package, stage_id, now)
        .or_else(|| crate::april_fool::rap_stage_open(package, stage_id, now))
        .or_else(|| SideStory::for_stage(stage_id).map(|story| (story.open)(package, stage_id, now)))
        .or_else(|| story_collection::stage_gate(package, stage_id, now))
        .or_else(|| act32side::stage_belongs(stage_id).then(|| crystal_arrow::stage_open(package, stage_id, now)))
        .or_else(|| ACT38.open(package, stage_id, now))
        .or_else(|| ACT42.open(package, stage_id, now))
        .or_else(|| crate::act45side::stage_belongs(stage_id).then(|| crate::act45side::stage_open(package, stage_id, now)))
        .or_else(|| ACT25.open(package, stage_id, now))
        .or_else(|| ACT27.open(package, stage_id, now))
        .or_else(|| crate::act36side::is_stage(stage_id).then(|| crate::act36side::stage_open(package, stage_id, now)))
        .or_else(|| crate::act24side::stage_open(package, stage_id, now))
        .or_else(|| ACT21.open(package, stage_id, now))
        .or_else(|| ACT19.open(package, stage_id, now))
        .or_else(|| crate::act11d0::stage_open(package, stage_id, now))
        .or_else(|| ACT5D0.open(package, stage_id, now))
        .or_else(|| {
            (crate::act12side::is_stage(stage_id) && crate::act12side::active_id(package, now).is_some())
                .then_some(true)
        })
        .or_else(|| crate::act13d5::stage_open(package, stage_id, now))
        .or_else(|| crate::act13side::zone_open(package, now, stage_id))
        .or_else(|| ACT20.open(package, stage_id, now))
        .or_else(|| crate::act35side::stage_open(package, stage_id, now))
        .or_else(|| ACT29.open(package, stage_id, now))
        .or_else(|| ACT44.open(package, stage_id, now))
        .or_else(|| ACT46.open(package, stage_id, now))
        .or_else(|| crate::default_activity::stage_open(package, stage_id, now))
        .or_else(|| crate::act9d0::stage_open(package, stage_id, now));
    if let Some(open) = open {
        return !open;
    }
    if crate::default_activity::stage_belongs(stage_id) {
        return true;
    }
    let record = some_or!(package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id), return false);
    let Some((start, end)) = record.i64("StartTs").zip(record.i64("EndTs")) else {
        return true;
    };
    if start <= 0 || now >= start {
        return false;
    }
    end <= 0 || now < end
}
