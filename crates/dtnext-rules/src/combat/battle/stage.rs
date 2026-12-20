use super::*;

// 助战通过独立字段传递，不参与编队条件。isNotPass 暂按仅未通关时校验解释，未经真机确认。
#[derive(Debug, Clone, Default)]
pub(super) struct StageStartCond {
    pub(super) require_chars: Vec<(String, i64)>,
    pub(super) is_not_pass: bool,
}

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

// DangerLevel 形如「精英2 LV.30」，只取末尾的等级数字。
fn danger_level_number(danger: &str) -> Option<i64> {
    let tail: String = danger.chars().rev().take(2).collect();
    let digits: String = tail.chars().rev().collect::<String>().replace('.', "");
    digits.parse::<i64>().ok()
}

// 战力不足只影响客户端提示，不影响开战资格。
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
