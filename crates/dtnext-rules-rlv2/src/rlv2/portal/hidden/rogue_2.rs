use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) fn require_rogue_2_layout(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &Value,
) -> RuleResult {
    if let Some(row) = current["map"]["zones"].get("7") {
        RuleError::reject_if(row.field_str("id") != Some("zone_7"), "已存绀碧摇篮区域不符，未重建")?;
        crate::rlv2::exploration::saved_floor_cursor(current, player, 7, false)?;
    } else {
        let floor = player["cursor"].field_i64("zone").filter(|zone| (1..=6).contains(zone))
            .or_bad_request("当前无法进入绀碧摇篮")?;
        crate::rlv2::map::custom_floor_config(state, pkg, "rogue_2", floor, "绀碧摇篮地图")?;
    }
    Ok(())
}

pub(in crate::rlv2) fn enter_rogue_2(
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
    require_rogue_2_layout(state, pkg, current, player)?;
    let existing = crate::rlv2::exploration::saved_floor_cursor(current, player, 7, false)?;
    if existing.is_none() {
        let map = crate::rlv2::map::generate_rogue_2_hidden_zone(detail, seed).or_internal("绀碧摇篮关卡缺失")?;
        crate::rlv2::rogue_2_progress::note_zone(state, current, 7)?;
        current["map"]["zones"]["7"] = map["zones"]["7"].clone();
    }
    crate::ext::ext_set(state, &["rlv2", "portal", "hidden", "7"], origin)?;
    player["cursor"] = existing.unwrap_or_else(|| json!({"zone": 7, "position": null}));
    Ok(())
}
