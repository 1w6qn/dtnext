use super::{built_in_skin_allowed, ProfileRow};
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
        .skin(skin_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知皮肤：{skin_id}")))?;
    let char_id = skin
        .nonempty_str("CharId")
        .or_internal("皮肤缺少干员归属")?;
    RuleError::reject_if(
        expected_char.is_some_and(|expected| expected != char_id),
        "皮肤与干员不匹配",
    )?;
    let template = skin.nonempty_str("TmplId").unwrap_or(char_id);
    let owned = state.owns_skin(skin_id);
    let allowed = |row: ObjectRow<'_>| {
        if row.get_str("charId").as_deref() != Some(char_id) {
            return None;
        }
        // 助理可选非当前职业的已解锁立绘，精英阶段由各职业共享。
        Some(owned || (ProfileRow::for_selection(row, template).is_some()
            && built_in_skin_allowed(package, char_id, template, row.get_i64_or_zero("evolvePhase"), skin_id)))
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
