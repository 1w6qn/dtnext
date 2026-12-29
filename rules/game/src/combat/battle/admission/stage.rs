use dtnext_rules_core::some_or;
use super::super::*;

// 助战通过独立字段传递，不参与编队条件。isNotPass 暂按仅未通关时校验解释，未经真机确认。
#[derive(Debug, Clone, Default)]
pub(in super::super) struct StageStartCond {
    pub(in super::super) require_chars: Vec<(String, i64)>,
    pub(in super::super) is_not_pass: bool,
}

pub(in super::super) fn stage_start_cond(package: &Package, stage_id: &str) -> RuleResult<Option<StageStartCond>> {
    let Some(record) = package.record(STAGE_TABLE, STAGE_START_CONDS_CONTAINER, stage_id) else {
        return Ok(None);
    };
    let list = record.list("RequireChars").or_internal("关卡编队条件缺失")?;
    let mut require_chars = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let entry = list.table(index).or_internal("关卡编队条件无效")?;
        let char_id = entry.nonempty_str("CharId").or_internal("关卡编队干员缺失")?;
        let phase = entry.enum_value("EvolvePhase").or_internal("关卡编队精英阶段无效")?;
        require_chars.push((char_id.to_owned(), phase));
    }
    Ok(Some(StageStartCond {
        require_chars,
        is_not_pass: record.require_bool("IsNotPass")?,
    }))
}

pub(in super::super) fn ap_protect_period(package: &Package, zone_id: &str, now: i64) -> bool {
    if zone_id.trim().is_empty() {
        return false;
    }
    let record = some_or!(package.record(STAGE_TABLE, AP_PROTECT_ZONE_CONTAINER, zone_id), return false);
    let list = some_or!(record.list("TimeRanges"), return false);
    list.records()
        .any(|entry| {
            entry.i64("StartTs").zip(entry.i64("EndTs"))
                .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
        })
}

// DangerLevel 形如「精英2 LV.30」，只取末尾的等级数字。
fn danger_level_number(danger: &str) -> Option<i64> {
    let tail: String = danger.chars().rev().take(2).collect();
    let digits: String = tail.chars().rev().collect::<String>().replace('.', "");
    digits.parse::<i64>().ok()
}

// 战力不足只影响客户端提示，不影响开战资格。
pub(in super::super) fn power_score_not_enough(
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
    let stage_level = some_or!(danger_level_number(danger), return false);
    squad_char_stats(state, squad)
        .iter()
        .any(|(_, phase, level)| *phase < required_phase || *level < stage_level)
}

pub(in super::super) fn owns_paradox_char(state: &mut PlayerState, meta: &ParadoxMeta) -> bool {
    state.object_rows(&["troop", "chars"]).is_some_and(|mut chars| {
        chars.find(|(_, row)| row.get_str("charId").as_deref() == Some(meta.char_id.as_str()))
            .is_some_and(|(_, row)| {
                row.get_i64_or_zero("evolvePhase") >= meta.unlock_phase
                    && row.get_i64_or_zero("level") >= meta.unlock_level
            })
    })
}
