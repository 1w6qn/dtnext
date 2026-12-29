use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::story_collection;
use dtnext_rules_core::stage::{self, StandardBattleStage};
use super::side_story::{SideStory, SideStoryStages};
use dtnext_rules_core::activity::retro;
use crate::act27side::event as volcano;
use crate::act32side::{self, battle as crystal_arrow};
use crate::act3d0::battle::{
    self as obsidian, BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry,
};
use crate::activity_checkin::year5;

mod unlock;
pub(crate) use unlock::scan_unlock_chain;

fn story_stages(stage: &str) -> Option<&'static SideStoryStages> {
    const STORIES: &[SideStoryStages] = &[
        crate::act5d0::STAGES,
        crate::act11d0::STAGES,
        crate::act13d5::STAGES,
        crate::act13side::STAGES,
        crate::act17side::STAGES,
        crate::act19side::STAGES,
        crate::act20side::STAGES,
        crate::act21side::STAGES,
        crate::act25side::content::STAGES,
        crate::act27side::event::STAGES,
        crate::act29side::STAGES,
        crate::act38side::STAGES,
        crate::act42side::economy::STAGES,
        crate::act44side::STAGES,
        crate::act46side::battle::STAGES,
    ];
    STORIES.iter().find(|story| story.belongs(stage))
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
    if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
        return resolve_obsidian_stage(package, stage_id, edition, now).map(|(stage, _)| stage);
    }
    let mut stage = match stage_record_at(package, stage_id, now) {
        Some(row) => stage_from_record(package, stage_id, &row, now)?,
        None => stage::paradox_stage(package, stage_id)?,
    };
    if let Some(zone) = crate::default_activity::limited_zone(package, stage_id, now)
        .map(str::to_owned)
        .or_else(|| crate::act9d0::limited_zone(package, stage_id, now))
        .or_else(|| crate::act12side::effective_zone(package, stage_id, now))
        .or_else(|| crate::act24side::live_zone(package, stage_id, now))
        .or_else(|| story_stages(stage_id)?.edition_zone(package, &stage.zone_id, now))
        .or_else(|| crate::act35side::live_zone(package, stage_id, now))
    {
        stage.zone_id = zone;
    }
    let extras = if crate::act12side::is_stage(stage_id) {
        crate::act12side::active_id(package, now)
    } else if crate::act29side::stage_belongs(stage_id) {
        crate::act29side::active_id(package, now)
    } else {
        None
    };
    if let Some(edition) = extras {
        let table = package.record(dtnext_rules_core::tables::ACTIVITY_TABLE, "StageRewardsData", edition)?;
        if let Some(rows) = table.list("StageRewardsDict")?.find_by_str("Key", stage_id) {
            for row in rows.list("Value")?.records() {
                stage.drop_entries.push(stage::StageDropEntry::from_display(row)?);
            }
        }
    }
    crate::act25side::content::stage_variant(package, now, &mut stage);
    volcano::apply_original_challenge(package, now, &mut stage);
    Some(stage)
}

pub(crate) fn stage_record_at<'a>(
    package: &'a Package,
    stage_id: &str,
    now: i64,
) -> Option<dtnext_data::Record<'a>> {
    if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
        return obsidian::stage_record(package, stage_id, edition);
    }
    if retro::stage_archive(package, stage_id, now).is_some() {
        package.retro_stage(stage_id)
    } else {
        package.stage(stage_id)
    }
}

/// 只用于提前排除未解锁关卡。实际版本仍由 stage_record_at 按时间选取。
pub(crate) fn common_stage_prerequisites(package: &Package, id: &str) -> Option<Vec<(String, i64)>> {
    let row = package.stage(id)?;
    let retro = package.retro_stage(id);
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
    let timely_drops = (zone_id == year5::ZONE_ID)
        .then(|| year5::stages::temporary_drops(package, stage_id, now))
        .flatten();
    let drops = timely_drops.or_else(|| record.table("StageDropInfo"));
    let mut stage = stage::stage_from_record(package, stage_id, record, drops)?;
    for (rank, rewards) in [
        (stage::PASS_STATE, &mut stage.first_pass_rewards),
        (stage::COMPLETE_STATE, &mut stage.first_rewards),
    ] {
        for reward in rewards.iter_mut().filter(|item| item.count == 0) {
            if let Some(count) = dtnext_rules_drops::fixed(package, zone_id, stage_id, rank, true, &reward.id) {
                reward.count = count;
            }
        }
    }
    if timely_drops.is_some() {
        year5::stages::configure_tokens(&mut stage, *record);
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
        || crate::multiplayer::requires_separate_entry(package, stage_id)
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
        || (stage_id.starts_with("spst_") && !crate::combat::special_story::accessible(state, package, stage_id, now))
        || (act32side::stage_belongs(&stage.stage_id) && !act32side::unlocked(state))
        || story_stages(&stage.stage_id).is_some_and(|story| !story.player_open(state, package, &stage.stage_id, now))
        || crate::act13side::stage_available(state, package, now, &stage.stage_id) == Some(false)
        || (crate::act36side::is_stage(&stage.stage_id) && !crate::act36side::entered(state))
        || !crate::act12side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_item_unlocked(state, package, &stage.stage_id)
        || !crate::act35side::player_stage_open(state, package, &stage.stage_id, now)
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
        .or_else(|| story_stages(stage_id)?.open(package, stage_id, now))
        .or_else(|| crate::act45side::stage_belongs(stage_id).then(|| crate::act45side::stage_open(package, stage_id, now)))
        .or_else(|| crate::act36side::is_stage(stage_id).then(|| crate::act36side::stage_open(package, stage_id, now)))
        .or_else(|| crate::act24side::stage_open(package, stage_id, now))
        .or_else(|| crate::act12side::is_stage(stage_id)
            .then(|| crate::act12side::effective_zone(package, stage_id, now).is_some()))
        .or_else(|| crate::act35side::stage_open(package, stage_id, now))
        .or_else(|| crate::default_activity::stage_open(package, stage_id, now))
        .or_else(|| crate::act9d0::stage_open(package, stage_id, now));
    if let Some(open) = open {
        return !open;
    }
    if crate::default_activity::stage_belongs(stage_id) {
        return true;
    }
    if package.stage(stage_id).and_then(|stage| dtnext_rules_core::stage::mainline_open_time(package, stage))
        .is_some_and(|start| now < start)
    {
        return true;
    }
    let record = some_or!(package.stage_valid_info(stage_id), return false);
    let Some((start, end)) = record.i64("StartTs").zip(record.i64("EndTs")) else {
        return true;
    };
    if start <= 0 || now >= start {
        return false;
    }
    end <= 0 || now < end
}
