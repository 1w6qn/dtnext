use dtnext_rules_core::prelude::*;

pub(crate) fn require_rogue_2_layout(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
) -> RuleResult {
    rogue_2_entry_cursor(state, pkg, current, player).map(|_| ())
}

fn rogue_2_entry_cursor(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
) -> RuleResult<Option<Value>> {
    if let Some(row) = current["map"]["zones"].get("7") {
        RuleError::reject_if(row.field_str("id") != Some("zone_7"), "已存绀碧摇篮区域不符，未重建")?;
        let cursor = crate::exploration::saved_floor_cursor(current, player, 7, false)?;
        if !crate::rogue_2_story::hidden_zone_completed(current) {
            return Ok(cursor);
        }
    }
    let floor = player["cursor"].field_i64("zone").filter(|zone| (1..=6).contains(zone))
        .or_bad_request("当前无法进入绀碧摇篮")?;
    crate::map::floor_config(state, pkg, "rogue_2", floor, "绀碧摇篮地图")?;
    Ok(None)
}

pub(crate) fn enter_rogue_2(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed: u64,
) -> RuleResult {
    let source = player["cursor"]["zone"].as_i64().filter(|zone| (1..=6).contains(zone))
        .or_bad_request("当前无法进入绀碧摇篮")?;
    let position = player["cursor"]["position"].as_object().or_bad_request("当前来源位置无效")?;
    let origin = json!({"returnZone": source, "returnPosition": position});
    let existing = rogue_2_entry_cursor(state, pkg, current, player)?;
    if existing.is_none() {
        let (map, truth) = crate::map::generate_rogue_2_hidden_zone(
            &crate::catalog::loaded(pkg)?.columns, detail, seed,
        ).or_internal("绀碧摇篮关卡缺失")?;
        crate::ext::ext_set(state, &["rlv2", "truth", "7"], truth)?;
        crate::rogue_2_progress::note_zone(state, current, 7)?;
        current["map"]["zones"]["7"] = map["zones"]["7"].clone();
    }
    crate::ext::ext_set(state, &["rlv2", "portal", "hidden", "7"], origin)?;
    player["cursor"] = existing.unwrap_or_else(|| json!({"zone": 7, "position": null}));
    Ok(())
}
