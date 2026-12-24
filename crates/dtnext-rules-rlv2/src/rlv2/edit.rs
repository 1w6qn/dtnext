use super::{battle, common, content::RogueTables, rogue_3_chaos, rogue_4_mechanics, scrap};
use dtnext_rules_core::prelude::*;
use dtnext_state::EXT_PARTITION;

mod items;
mod operators;
mod route;

pub fn catalog(state: &mut PlayerState, pkg: &Package, theme: &str, current: &Value, now: i64) -> Value {
    let battle = state.contains(&[EXT_PARTITION, "rlv2", "battle"]);
    let readonly = battle || current["record"]["brief"].is_object();
    let route = route::catalog(current, pkg, theme, now, readonly);
    if readonly {
        return json!({"battle":battle, "route":route});
    }
    json!({
        "operators": operators::catalog(state, pkg, theme),
        "items": items::catalog(pkg, theme),
        "route": route,
    })
}

pub fn apply(state: &mut PlayerState, pkg: &Package, now: i64, action: &Value) -> RuleResult {
    RuleError::reject_if(state.contains(&[EXT_PARTITION, "rlv2", "battle"]), "请结束战斗后再编辑")?;
    common::ensure_active(&common::require_player(state)?)?;
    RuleError::reject_if(
        state.get(&["rlv2", "current", "record", "brief"]).is_some_and(|v| v.is_object()),
        "当前探索已结束，请先结算",
    )?;
    match action["kind"].as_str() {
        Some("operators") => operators::apply(state, pkg, now, action),
        Some("items") => items::apply(state, pkg, now, action),
        Some("route") => route::apply(state, pkg, now, action),
        _ => Err(RuleError::bad_request("未知的局内编辑操作")),
    }
}

fn command_level(pkg: &Package, theme: &str, old: &Value, property: &mut Value) -> RuleResult {
    let before = old["level"].as_i64().or_bad_request("缺少指挥等级")?;
    let target = property["level"].as_i64().or_bad_request("指挥等级必须为整数")?;
    let exp = property["exp"].as_i64().or_bad_request("指挥经验必须为整数")?;
    let cap = old["maxLevel"].as_i64().or_bad_request("缺少指挥等级上限")?;
    RuleError::reject_if(
        !(1..=cap).contains(&target) || !(0..=i32::MAX as i64).contains(&exp),
        "指挥等级或经验超出范围",
    )?;
    let rows = battle::player_level_table(&common::theme_detail(pkg, theme)?);
    RuleError::reject_if(rows.is_empty(), "缺少当前主题的指挥等级表")?;
    let (level, remaining) = battle::advance_levels(&rows, target, cap, exp, |_| {});
    property["level"] = json!(level);
    property["exp"] = json!(remaining);
    let mut stats = old.clone();
    for n in before.min(level) + 1..=before.max(level) {
        let row = rows.iter().find(|r| r.level == n).or_bad_request("缺少对应的指挥等级数据")?;
        row.apply_stats(&mut stats, if level > before { i64::saturating_add } else { i64::saturating_sub });
    }
    for path in ["/population/max", "/capacity", "/hp/max", "/hp/current"] {
        if property.pointer(path) == old.pointer(path) {
            if let (Some(to), Some(from)) = (property.pointer_mut(path), stats.pointer(path)) {
                *to = from.clone();
            }
        }
    }
    Ok(())
}

pub fn normalize(state: &mut PlayerState, pkg: &Package, old: &Value, current: &mut Value) -> RuleResult {
    let theme = old["game"]["theme"].as_str().or_bad_request("缺少探索主题")?;
    let before = &old["player"]["property"];
    let after = &mut current["player"]["property"];
    if before["level"] != after["level"] || before["exp"] != after["exp"] {
        command_level(pkg, theme, before, after)?;
    }
    for path in [
        "/san/sanity",
        "/dice/count",
        "/vision/value",
        "/chaos/value",
        "/fragment/limitWeight",
        "/disaster/disperseStep",
        "/gridZone/stepRemain",
        "/scrap/limit",
    ] {
        let old_value = old["module"].pointer(path);
        let new_value = current["module"].pointer(path);
        if old_value == new_value {
            continue;
        }
        let initial = old_value.and_then(Value::as_i64).or_bad_request("当前主题没有该资源")?;
        let value = new_value
            .and_then(Value::as_i64)
            .filter(|n| (0..=i32::MAX as i64).contains(n))
            .or_bad_request("主题资源必须是非负整数且不超过 2147483647")?;
        match path {
            "/san/sanity" => {
                let max = pkg
                    .rogue_module(theme)
                    .and_then(|m| m.table("SanCheck"))
                    .and_then(|san| san.records("SanRanges").filter_map(|row| row.i64("SanMax")).max())
                    .or_bad_request("未找到灯火上限")?;
                RuleError::reject_if(value > max, "超过当前主题的灯火上限")?;
            }
            "/vision/value" => {
                let max = rogue_3_chaos::effective_vision_max(pkg, &current["inventory"]);
                RuleError::reject_if(value > max, "超过本局视野上限")?;
                rogue_3_chaos::sync_vision_cap(current, pkg);
                super::exploration::refresh_cursor_fog(state, pkg, current)?;
            }
            "/chaos/value" => {
                current["module"]["chaos"]["value"] = json!(initial);
                rogue_3_chaos::change(current, pkg, value.saturating_sub(initial));
                RuleError::reject_if(current["module"]["chaos"]["value"] != value, "无法计算当前难度的坍缩值")?;
            }
            "/fragment/limitWeight" => rogue_4_mechanics::limit_bonus(current, 0),
            "/scrap/limit" => RuleError::reject_if(scrap::overloaded(current), "容量不能低于已持有零件数量")?,
            "/gridZone/stepRemain" => {
                RuleError::reject_if(value == 0, "行动步数耗尽会触发离开区域，请至少保留一步")?;
                current["module"]["gridZone"]["needConfirmStepZero"] = json!(false);
            }
            _ => {}
        }
    }
    Ok(())
}
