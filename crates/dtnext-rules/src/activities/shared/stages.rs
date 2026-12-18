//! 活动关卡按业务时间选取表记录、限时覆盖和玩家准入条件。
//! 同一关在活动刷新、剧情和普通战斗中使用相同的期次。

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::story_collection;
use dtnext_rules_core::stage::{
    self, StandardBattleStage, STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER,
};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::PlayerState;

use super::sidestory::SideStory;
use crate::act20side;
use crate::act27side::event as volcano;
use crate::act32side::{self, battle as crystal_arrow};
use crate::act3d0::battle::{
    self as obsidian, BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry,
};
use crate::act46side::battle as snow_mountain;
use crate::activity_checkin::year5;

mod unlock;
pub(crate) use unlock::scan_unlock_chain;

impl crate::multiplayer::stages::MultiplayerStages for PlayerState {
    fn unlocked_stage(
        &mut self,
        package: &Package,
        stage_id: &str,
        now: i64,
    ) -> Option<StandardBattleStage> {
        let stage = resolve_stage_at(package, stage_id, now)?;
        stage::stage_conditions_satisfied(self, &stage.unlock_conditions).then_some(stage)
    }
}

pub(crate) fn resolve_stage_at(package: &Package, stage_id: &str, now: i64) -> Option<StandardBattleStage> {
    let mut stage = match stage_record_at(package, stage_id, now) {
        Some(row) => stage_from_record(package, stage_id, &row, now),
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
    crate::act38side::stage_variant(package, now, &mut stage);
    crate::act42side::economy::stage_variant(package, now, &mut stage);
    crate::act44side::stage_variant(package, now, &mut stage);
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
        || crate::act5d0::retro_stage(package, stage_id, now)
        || act20side::retro_stage(package, stage_id, now)
        || crate::act19side::retro_stage(package, stage_id, now)
        || crate::act21side::retro_stage(package, stage_id, now)
        || crate::act25side::content::retro_stage(package, stage_id, now)
        || volcano::retro_stage(package, stage_id, now)
        || crate::act29side::retro_stage(package, stage_id, now)
        || crate::act35side::retro_stage(package, stage_id, now)
        || crate::act38side::retro_stage(package, stage_id, now)
        || crate::act42side::economy::retro_stage(package, stage_id, now)
        || crate::act44side::retro_stage(package, stage_id, now)
        || snow_mountain::retro_stage(package, stage_id, now)
    {
        package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
    } else {
        package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
    }
}

/// 只用于提前排除未解锁关卡。实际版本仍由 stage_record_at 按时间选取。
pub(crate) fn common_stage_prerequisites(package: &Package, id: &str) -> Vec<(String, i64)> {
    let Some(row) = package.record(STAGE_TABLE, STAGES_CONTAINER, id) else {
        return Vec::new();
    };
    let retro = package.record(RETRO_TABLE, RETRO_STAGE_LIST, id);
    // 周年章节会限时解除部分前置，缺少回溯记录时还可能走无前置的悖论模拟。
    if row.str("ZoneId") == Some(year5::ZONE_ID)
        || retro.is_some_and(|r| r.str("ZoneId") == Some(year5::ZONE_ID))
        || (retro.is_none() && stage::is_paradox_stage(package, id.trim()))
    {
        return Vec::new();
    }
    stage::prerequisites(package, &row)
        .filter(|condition| retro.is_none_or(|r| stage::prerequisites(package, &r).any(|c| c == *condition)))
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect()
}

pub(crate) fn stage_from_record(
    package: &Package,
    stage_id: &str,
    record: &Record<'_>,
    now: i64,
) -> StandardBattleStage {
    let stage_id = record.str("StageId").unwrap_or(stage_id);
    let zone_id = record.str("ZoneId").unwrap_or("");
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
    let mut stage = stage::stage_from_record(package, stage_id, record, drops);
    if timely_drops.is_some() {
        stage.first_rewards.retain(|reward| reward.id != year5::COIN_ID);
        stage.drop_entries.retain(|entry| entry.item_id != year5::COIN_ID);
    }
    if zone_id == year5::ZONE_ID {
        stage
            .unlock_conditions
            .retain(|(id, _)| !year5::lift_prerequisite(package, now, id));
    }
    stage
}

pub(crate) fn resolve_obsidian_stage(
    package: &Package,
    stage_id: &str,
    edition: ObsidianEdition,
    now: i64,
) -> Option<(StandardBattleStage, ObsidianBattleEntry)> {
    let record = obsidian::stage_record(package, stage_id, edition)?;
    let mut stage = stage_from_record(package, stage_id, &record, now);
    let entry = obsidian::configure(&mut stage, &record, edition, now);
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
        || !crate::act5d0::player_stage_open(state, package, &stage.stage_id, now)
        || (crate::act36side::is_stage(&stage.stage_id) && !crate::act36side::entered(state))
        || !crate::act12side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_available(state, package, now, &stage)
        || !crate::act24side::stage_item_unlocked(state, package, &stage.stage_id)
        || !crate::act19side::player_stage_open(state, package, &stage.stage_id, now)
        || !act20side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act21side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act25side::content::player_stage_open(state, package, &stage.stage_id, now)
        || !volcano::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act29side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act35side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act38side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act42side::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act44side::player_stage_open(state, package, &stage.stage_id, now)
        || SideStory::for_stage(&stage.stage_id).is_some_and(|story| !story.can_start(state, &stage.stage_id))
        || !snow_mountain::player_stage_open(state, package, &stage.stage_id, now)
        || (story_collection::stage_belongs(package, &stage.stage_id)
            && !story_collection::entered(state))
    {
        return None;
    }
    Some((stage, None))
}

/// 关卡是否「尚未开放」：开放窗口整段仍在未来（StartTs > now，且 EndTs 也 > now 或缺失）。
///
/// 数据形状实测（内容包 2.7.71）：2701 条窗口，如 `main_17-01` = [1777590000, 1778788799]
/// （2026-05 才开放）、`act55side_09` = [1793487600, 1795291199]（2026-11 才开放）、
/// `hard_16-01` = [1760601600, 1761163199]（2025-10-16 才开放，突袭关晚主线一周）；
/// 957 关无窗口（主线老关 / 剿灭 camp_* / 资源关 / 悖论模拟 mem_ 等常驻内容）。
/// 48 条 EndTs<=0 视为「开放后常驻」。
pub fn stage_not_open_yet(package: &Package, stage_id: &str, now: i64) -> bool {
    if let Some(open) = crate::mainss::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::april_fool::rap_stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(story) = SideStory::for_stage(stage_id) {
        return !(story.open)(package, stage_id, now);
    }
    if let Some(open) = story_collection::stage_gate(package, stage_id, now) {
        return !open;
    }
    if act32side::stage_belongs(stage_id) {
        return !crystal_arrow::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act38side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act42side::economy::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act45side::stage_belongs(stage_id) {
        return !crate::act45side::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act25side::content::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = volcano::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act36side::is_stage(stage_id) {
        return !crate::act36side::stage_open(package, stage_id, now);
    }
    if let Some(open) = crate::act24side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act21side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act19side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act11d0::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act5d0::stage_open(package, stage_id, now) {
        return !open;
    }
    if crate::act12side::is_stage(stage_id) && crate::act12side::active_id(package, now).is_some() {
        return false;
    }
    if let Some(open) = crate::act13d5::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act13side::zone_open(package, now, stage_id) {
        return !open;
    }
    if let Some(open) = act20side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act35side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act29side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::act44side::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = snow_mountain::stage_open(package, stage_id, now) {
        return !open;
    }
    if let Some(open) = crate::default_activity::stage_open(package, stage_id, now)
        .or_else(|| crate::act9d0::stage_open(package, stage_id, now))
    {
        return !open;
    }
    if crate::default_activity::stage_belongs(stage_id) {
        return true;
    }
    let Some(record) = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id) else {
        return false;
    };
    let start = record.i64("StartTs").unwrap_or(0);
    let end = record.i64("EndTs").unwrap_or(0);
    if start <= 0 || now >= start {
        return false;
    }
    end <= 0 || now < end
}
