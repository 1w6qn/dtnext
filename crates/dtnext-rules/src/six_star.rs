//! 六星关卡词条（`/quest/editStageSixStarTag`）。
//!
//! 词条来自关卡自身 `AdvancedRuneIdList1/2`：两级各可选一个，保存为
//! `dungeon.sixStar.stages.<stageId>.tagSelected`；首次写入补 `tagFinish=0`。
//! 关卡与词条均以内容包为准，未知或跨关卡的词条整笔拒绝，不落部分状态。

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::battle::{STAGE_TABLE, STAGES_CONTAINER};
use crate::RuleError;

pub const DIFFICULTY_ENUM: &str = "enum__Torappu_LevelData_Difficulty";

fn rune_ids(record: dtnext_data::Record<'_>, field: &str) -> BTreeSet<String> {
    record
        .list(field)
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.str(index).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn edit_stage_six_star_tag(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    selected: &[String],
) -> Result<(), RuleError> {
    let stage_id = stage_id.trim();
    if stage_id.is_empty() {
        return Err(RuleError::bad_request("缺少关卡 id"));
    }
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) else {
        return Err(RuleError::bad_request("未知关卡"));
    };
    if package.enum_name(DIFFICULTY_ENUM, record.i64("Difficulty").unwrap_or(0)) != Some("SIX_STAR")
    {
        return Err(RuleError::bad_request("不是六星关卡"));
    }
    let level1 = rune_ids(record, "AdvancedRuneIdList1");
    let level2 = rune_ids(record, "AdvancedRuneIdList2");
    let mut seen = BTreeSet::new();
    let (mut picked1, mut picked2) = (0usize, 0usize);
    for rune in selected {
        if !seen.insert(rune.as_str()) {
            return Err(RuleError::bad_request("词条重复"));
        }
        if level1.contains(rune) {
            picked1 += 1;
            if picked1 > 1 {
                return Err(RuleError::bad_request("一级词条最多选择一个"));
            }
        } else if level2.contains(rune) {
            picked2 += 1;
            if picked2 > 1 {
                return Err(RuleError::bad_request("二级词条最多选择一个"));
            }
        } else {
            return Err(RuleError::bad_request("词条不属于该关卡"));
        }
    }

    let mut prepared = state.fork();
    if prepared
        .get(&["dungeon", "sixStar", "stages", stage_id, "tagFinish"])
        .is_none()
    {
        prepared.set_i64(&["dungeon", "sixStar", "stages", stage_id, "tagFinish"], 0)?;
    }
    prepared.set_value(
        &["dungeon", "sixStar", "stages", stage_id, "tagSelected"],
        Value::Array(selected.iter().cloned().map(Value::String).collect()),
    )?;
    *state = prepared;
    Ok(())
}
