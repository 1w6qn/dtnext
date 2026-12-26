use super::{SKINS_CONTAINER, SKIN_TABLE};
use crate::prelude::*;
use dtnext_state::ObjectRow;

pub fn require_skin_inventory(state: &mut PlayerState) -> RuleResult {
    if state
        .object_row(&["skin", "characterSkins"])
        .is_some_and(|row| !row.is_object())
    {
        return Err(RuleError::internal("皮肤拥有记录必须是对象"));
    }
    Ok(())
}

pub fn resolve_owned_skin(
    state: &mut PlayerState,
    package: &Package,
    skin_id: &str,
    inst_hint: Option<i64>,
    expected_char: Option<&str>,
) -> RuleResult<(String, i64)> {
    let skin = package
        .record(SKIN_TABLE, SKINS_CONTAINER, skin_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知皮肤：{skin_id}")))?;
    let char_id = skin
        .nonempty_str("CharId")
        .or_internal("皮肤缺少干员归属")?;
    RuleError::reject_if(
        expected_char.is_some_and(|expected| expected != char_id),
        "皮肤与干员不匹配",
    )?;
    let unlocked = skin_id == format!("{char_id}#1")
        || state
            .get_i64(&["skin", "characterSkins", skin_id])
            .is_some_and(|ts| ts > 0);
    let elite = skin_id == format!("{char_id}#2");
    let allowed = |row: ObjectRow<'_>| {
        // 异格模板仍归属于基础干员实例，精英阶段取对应模板。
        let phase = if row.get_str("charId").as_deref() == Some(char_id) {
            row.get_i64("evolvePhase")
        } else {
            row.member("tmpl")?.member(char_id)?.get_i64("evolvePhase")
        };
        Some(unlocked || (elite && phase.is_some_and(|phase| phase >= 2)))
    };
    let inst_id = if let Some(inst_id) = inst_hint {
        let accessible = state
            .object_row(&["troop", "chars", &inst_id.to_string()])
            .and_then(allowed)
            .or_bad_request("助理干员实例不存在或与皮肤不匹配")?;
        RuleError::reject_if(!accessible, "助理皮肤尚未解锁")?;
        inst_id
    } else {
        state
            .object_rows(&["troop", "chars"])
            .or_bad_request("缺少玩家干员记录")?
            .filter_map(|(id, row)| {
                let inst_id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
                allowed(row)?.then_some(inst_id)
            })
            .min()
            .or_bad_request("未拥有该干员或皮肤尚未解锁")?
    };
    Ok((char_id.to_owned(), inst_id))
}
