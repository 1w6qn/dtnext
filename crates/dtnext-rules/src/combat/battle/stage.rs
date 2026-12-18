use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use super::*;

/// 从内容包解析一关的配置（关卡不在 StageTable → None）。
pub fn resolve_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    resolve_stage_record(
        package, stage_id, package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id), None,
    )
}

pub(crate) fn resolve_stage_at(package: &Package, stage_id: &str, now: i64) -> Option<StandardBattleStage> {
    let mut stage = resolve_stage_record(package, stage_id, stage_record_at(package, stage_id, now), Some(now))?;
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

pub(crate) fn stage_record_at<'a>(package: &'a Package, stage_id: &str, now: i64) -> Option<dtnext_data::Record<'a>> {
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
        || (retro.is_none() && is_paradox_stage(package, id.trim()))
    {
        return Vec::new();
    }
    stage_progress::prerequisites(package, &row)
        .filter(|condition| {
            retro.is_none_or(|r| stage_progress::prerequisites(package, &r).any(|c| c == *condition))
        })
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect()
}

fn resolve_stage_record(
    package: &Package,
    stage_id: &str,
    record: Option<Record<'_>>,
    now: Option<i64>,
) -> Option<StandardBattleStage> {
    let Some(record) = record else {
        // 悖论模拟（干员密录 mem_ 关卡）：不进 StageTable，按 handbook 元数据构造
        // 零理智/零经验/零金币、无前置、无掉落的可结算关卡片段。
        let meta = paradox_meta(package, stage_id)?;
        return Some(StandardBattleStage {
            stage_id: meta.stage_id,
            zone_id: meta.zone_id,
            ap_cost: 0,
            ap_fail_return: 0,
            exp_gain: 0,
            gold_gain: 0,
            pass_favor: 0,
            complete_favor: 0,
            practice_ticket_cost: 0,
            danger_level: String::new(),
            first_rewards: Vec::new(),
            drop_entries: Vec::new(),
            unlock_conditions: Vec::new(),
        });
    };
    Some(stage_from_record(package, stage_id, &record, now))
}

pub(super) fn stage_from_record(
    package: &Package,
    stage_id: &str,
    record: &Record<'_>,
    now: Option<i64>,
) -> StandardBattleStage {
    let stage_id = record.str("StageId").unwrap_or(stage_id).to_string();
    let zone_id = record.str("ZoneId").unwrap_or("").to_string();
    let ap_cost = record.i64("ApCost").unwrap_or(0).max(0);
    let ap_fail_return = record.i64("ApFailReturn").unwrap_or(ap_cost).max(0);
    let exp_gain = record.i64("ExpGain").unwrap_or(0).max(0);
    let gold_gain = record.i64("GoldGain").unwrap_or(0).max(0);
    let pass_favor = record.i64("PassFavor").unwrap_or(ap_cost).max(0);
    let complete_favor = record.i64("CompleteFavor").unwrap_or(ap_cost).max(0);
    let practice_ticket_cost = record.i64("PracticeTicketCost").unwrap_or(1).max(0);
    let danger_level = record.str("DangerLevel").unwrap_or("").to_string();
    let mut first_rewards = Vec::new();
    let mut drop_entries = Vec::new();
    let archived_rewards = if crate::act12side::is_stage(&stage_id)
        && now.is_some_and(|now| crate::act12side::archived(package, now))
    {
        package.record(RETRO_TABLE, RETRO_STAGE_LIST, &stage_id)
    } else {
        None
    };
    let reward_record = archived_rewards.as_ref().unwrap_or(record);
    let timely_drops = now
        .filter(|_| zone_id == year5::ZONE_ID)
        .and_then(|now| year5::stages::temporary_drops(package, &stage_id, now));
    if let Some(drop_info) = timely_drops.or_else(|| reward_record.table("StageDropInfo")) {
        if let Some(list) = drop_info.list("DisplayDetailRewards") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let drop_type = entry.i64("DropType").unwrap_or(0);
                let item_id = entry.str("Id").unwrap_or("").to_string();
                if item_id.is_empty() || (timely_drops.is_some() && item_id == year5::COIN_ID) {
                    continue;
                }
                let item_type = item_type_name(package, entry.i64("Type").unwrap_or(0));
                if FIRST_CLEAR_DROP_TYPES.contains(&drop_type) {
                    first_rewards.push(RewardBundle::new(item_id, 1, item_type));
                    continue;
                }
                if matches!(drop_type, 2 | 3 | 4) {
                    drop_entries.push(StageDropEntry {
                        drop_type,
                        // FlatBuffers 省略默认枚举值 0 ⇒ 字段缺失即 ALWAYS。
                        occ_percent: entry.i64("OccPercent").unwrap_or(0),
                        item_id,
                        item_type,
                    });
                }
            }
        }
    }
    let unlock_conditions = stage_progress::prerequisites(package, record)
        .filter(|(stage, _)| {
            zone_id != year5::ZONE_ID
                || !now.is_some_and(|now| year5::lift_prerequisite(package, now, stage))
        })
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect();
    StandardBattleStage {
        stage_id,
        zone_id,
        ap_cost,
        ap_fail_return,
        exp_gain,
        gold_gain,
        pass_favor,
        complete_favor,
        practice_ticket_cost,
        danger_level,
        first_rewards,
        drop_entries,
        unlock_conditions,
    }
}

pub(super) fn resolve_obsidian_stage(
    package: &Package,
    stage_id: &str,
    edition: ObsidianEdition,
    now: i64,
) -> Option<(StandardBattleStage, ObsidianBattleEntry)> {
    let record = obsidian::stage_record(package, stage_id, edition)?;
    let mut stage = stage_from_record(package, stage_id, &record, Some(now));
    let entry = obsidian::configure(&mut stage, &record, edition, now);
    Some((stage, entry))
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
    if crate::vec_break::stage_belongs(package, stage_id)
        || crate::boss_rush::stage_belongs(package, stage_id)
        || crate::act_dp::stage_belongs(package, stage_id)
        || crate::football::stage_belongs(package, stage_id)
        || crate::multiplay_verify2::stage_belongs(package, stage_id)
        || crate::halfidle::stage_belongs(stage_id)
        || crate::act42d0::stage_belongs(package, stage_id)
        || (crate::interlock::stage_belongs(stage_id)
            && !crate::interlock::training_open(state, package, stage_id, now))
    {
        return None;
    }
    let stage = resolve_stage_at(package, stage_id, now)?;
    if stage_not_open_yet(package, &stage.stage_id, now)
        || (stage.zone_id == year5::ZONE_ID && !year5::chapter_ready(state, package, now))
        || !crate::mainss::player_stage_open(state, package, &stage.stage_id, now)
        || !crate::act9d0::player_stage_open(state, package, &stage.stage_id, now)
        || (stage.stage_id == crate::fifth_anniv::EG6 && !crate::fifth_anniv::hidden_story_open(state))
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
        || (crate::story_collection::stage_belongs(package, &stage.stage_id)
            && !crate::story_collection::entered(state))
    {
        return None;
    }
    Some((stage, None))
}

/// 关卡开局条件（stage_table.StageStartConds 的一条）。
///
/// 数据形状：requireChars:[{charId,evolvePhase}]、excludeAssists:[charId]、isNotPass，
/// 例如 8-16 / 14-19 要求编队里带「精英二阿米娅」。excludeAssists 由「编队槽位只引用本玩家
/// troop.chars 实例」（助战走 assistFriend 独立字段）天然满足。isNotPass 按「仅在关卡未通关时
/// 校验」理解（本数据里 4 条全为 true；未在真机验证，但要求的干员是精英化不可逆的阿米娅，
/// 已通关存档必然仍满足，对官服行为零差异）。
#[derive(Debug, Clone, Default)]
pub(super) struct StageStartCond {
    pub(super) require_chars: Vec<(String, i64)>,
    pub(super) is_not_pass: bool,
}

/// 读一关的开局条件；无 requireChars 返回 None。
pub(super) fn stage_start_cond(package: &Package, stage_id: &str) -> Option<StageStartCond> {
    let record = package.record(STAGE_TABLE, STAGE_START_CONDS_CONTAINER, stage_id)?;
    let mut require_chars = Vec::new();
    if let Some(list) = record.list("RequireChars") {
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            let Some(char_id) = entry.str("CharId") else {
                continue;
            };
            if char_id.trim().is_empty() {
                continue;
            }
            let phase = entry.i64("EvolvePhase").unwrap_or(0).max(0);
            require_chars.push((char_id.to_string(), phase));
        }
    }
    if require_chars.is_empty() {
        return None;
    }
    Some(StageStartCond {
        require_chars,
        is_not_pass: record.bool("IsNotPass").unwrap_or(false),
    })
}

/// 编队槽位 → (charId, evolvePhase, level)；槽位为空或 charInstId 不在 troop.chars 时跳过。
///
/// 客户端 wire 是 squad: {slots: [{charInstId, ...} | null]}（battleStart 请求体）。
pub fn squad_char_stats(state: &mut PlayerState, squad: &Value) -> Vec<(String, i64, i64)> {
    let Some(slots) = squad.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for slot in slots {
        let Some(inst) = slot.get("charInstId").and_then(Value::as_i64) else {
            continue;
        };
        let key = inst.to_string();
        let Some(entry) = state.get(&["troop", "chars", key.as_str()]) else {
            continue;
        };
        let Some(char_id) = entry.get("charId").and_then(Value::as_str) else {
            continue;
        };
        let phase = entry
            .get("evolvePhase")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let level = entry.get("level").and_then(Value::as_i64).unwrap_or(0);
        out.push((char_id.to_string(), phase, level));
    }
    out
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
    if let Some(open) = crate::story_collection::stage_gate(package, stage_id, now) {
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

/// 区域表是否处在再战激励时间窗口，具体的扣费和返还由开战规则处理。
pub(super) fn ap_protect_period(package: &Package, zone_id: &str, now: i64) -> bool {
    if zone_id.trim().is_empty() {
        return false;
    }
    let Some(record) = package.record(STAGE_TABLE, AP_PROTECT_ZONE_CONTAINER, zone_id) else {
        return false;
    };
    let Some(list) = record.list("TimeRanges") else {
        return false;
    };
    (0..list.len())
        .filter_map(|index| list.table(index))
        .any(|entry| {
            let start = entry.i64("StartTs").unwrap_or(0);
            let end = entry.i64("EndTs").unwrap_or(0);
            start > 0 && end > 0 && now >= start && now <= end
        })
}

/// "精英2 LV.30" → 30（取末尾两位数字，与客户端/参考实现同口径）。
fn danger_level_number(danger: &str) -> Option<i64> {
    let tail: String = danger.chars().rev().take(2).collect();
    let digits: String = tail.chars().rev().collect::<String>().replace('.', "");
    digits.parse::<i64>().ok()
}

/// 战力不足提示：DangerLevel 要求「精英1/精英2 + 等级」，编队任一干员不满足就置
/// notifyPowerScoreNotEnoughIfFailed（只提示，不拒绝开战；参考实现同口径）。
pub(super) fn power_score_not_enough(
    state: &mut PlayerState,
    stage: &StandardBattleStage,
    squad: &Value,
) -> bool {
    let danger = stage.danger_level.trim();
    if danger.is_empty() || danger == "-" {
        return false;
    }
    let required_phase = if danger.starts_with("精英2") {
        2
    } else if danger.starts_with("精英1") {
        1
    } else {
        return false;
    };
    let Some(stage_level) = danger_level_number(danger) else {
        return false;
    };
    squad_char_stats(state, squad)
        .iter()
        .any(|(_, phase, level)| *phase < required_phase || *level < stage_level)
}

/// 在 handbook_info_table.HandbookStageData 里按 StageId 反查悖论模拟关卡元数据。
///
/// 手册按 charId 存储，先用 StageId 索引排除普通关卡，命中后按原表顺序取第一条。
pub fn paradox_meta(package: &Package, stage_id: &str) -> Option<ParadoxMeta> {
    let wanted = stage_id.trim();
    if wanted.is_empty() || !is_paradox_stage(package, wanted) {
        return None;
    }
    let keys = package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER)?;
    for key in keys {
        let Some(record) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &key) else {
            continue;
        };
        if record.str("StageId") != Some(wanted) {
            continue;
        }
        let mut rewards = Vec::new();
        if let Some(list) = record.list("RewardItem") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let bundle = RewardBundle::new(
                    entry.str("Id").unwrap_or(""),
                    entry.i64("Count").unwrap_or(0),
                    item_type_name(package, entry.i64("Type").unwrap_or(0)),
                );
                if !bundle.id.is_empty() && bundle.count > 0 {
                    rewards.push(bundle);
                }
            }
        }
        // 开战条件：`HandbookStageData.UnlockParam` 里只有 AWAKE 会在开战时校验
        // （精英化阶段 / 等级），其余类型（FAVOR 等）留给密录故事解锁。数据实测 2.7.71
        // 316 关全部恰一条 AWAKE；缺配置时保持 0/0 = 不额外限制（与旧行为一致）。
        let (mut unlock_phase, mut unlock_level) = (0, 0);
        if let Some(params) = record.list("UnlockParam") {
            for index in 0..params.len() {
                let Some(param) = params.table(index) else {
                    continue;
                };
                let unlock_type = package
                    .enum_name(DATA_UNLOCK_TYPE_ENUM, param.i64("UnlockType").unwrap_or(0))
                    .unwrap_or("NONE");
                if unlock_type != "AWAKE" {
                    continue;
                }
                unlock_phase = param
                    .str("UnlockParam1")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                unlock_level = param
                    .str("UnlockParam2")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
            }
        }
        return Some(ParadoxMeta {
            char_id: record.str("CharId").unwrap_or(&key).to_string(),
            stage_id: wanted.to_string(),
            zone_id: record.str("ZoneId").unwrap_or("").to_string(),
            level_id: record.str("LevelId").unwrap_or("").to_string(),
            rewards,
            unlock_phase,
            unlock_level,
            unlock_ts: record.i64("StageGetTime").unwrap_or(0),
        });
    }
    None
}

fn is_paradox_stage(package: &Package, id: &str) -> bool {
    struct ParadoxStages(std::collections::HashSet<String>);
    let stages = package.cached_projection(|| {
        let keys = package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER).unwrap_or_default();
        ParadoxStages(
            keys.into_iter()
                .filter_map(|key| {
                    let row = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &key)?;
                    Some(row.str("StageId")?.to_owned())
                })
                .collect(),
        )
    });
    stages.0.contains(id)
}

/// 悖论模拟开战资格：持有该干员实例，且达到手册 AWAKE 条件（精英化阶段 / 等级）。
pub(super) fn owns_paradox_char(state: &mut PlayerState, meta: &ParadoxMeta) -> bool {
    let Some(chars) = state.get(&["troop", "chars"]) else {
        return false;
    };
    let Some(chars) = chars.as_object() else {
        return false;
    };
    for instance in chars.values() {
        if instance.get("charId").and_then(Value::as_str) != Some(meta.char_id.as_str()) {
            continue;
        }
        let phase = instance
            .get("evolvePhase")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let level = instance.get("level").and_then(Value::as_i64).unwrap_or(0);
        return phase >= meta.unlock_phase && level >= meta.unlock_level;
    }
    false
}
