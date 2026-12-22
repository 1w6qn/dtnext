use super::*;
use crate::rlv2::content::RogueTables;
use crate::rlv2::{development, rogue_5::{mechanics, progress}, training};

struct Rogue5;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { credit_only_normal: true, track_monthly: true, budget_from_content: true, ..SettlementModes::DEFAULT },
    exchange_receipts: Some(&["rlv2", "run", "jiyuan", "exchangeScore"]),
    ..SettlementRules::new(&Rogue5)
};

impl SettlementHooks for Rogue5 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        if p.normal { progress::settle_normal(p.state, p.pkg, p.outer, p.brief, p.success, p.now)?; }
        Ok(())
    }
    fn after_medals(&self, state: &mut PlayerState, brief: &Value, ordinary_win: bool) -> RuleResult {
        if ordinary_win { mechanics::record_ending(state, brief)?; }
        Ok(())
    }
    fn score_zones(&self, state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, passed: i64) -> i64 {
        if input.mode == "NORMAL" { passed_with_sky_return(state, pkg, input.current, input.brief, input.success).unwrap_or(passed) }
        else { passed }
    }
    fn score_activity(&self, state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
        if input.mode == "NORMAL" { traded_activity(state, pkg, input, steps) } else {
            (steps, progress_items(state, input.current), progress_recruits(state, input.current))
        }
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(if mode == "NORMAL" {
            let percent = development::rogue_5_settlement_percent(pkg, outer.pointer("/buff/unlocked"), &current["game"])?;
            SampleMultiplier::percent(percent, true)
        } else { SampleMultiplier::display_only(BaseScoring::ROGUE_5_SPECIAL_DISPLAY_EFFICIENCY) })
    }
}

fn passed_with_sky_return(
    state: &mut PlayerState, pkg: &Package, current: &Value, brief: &Value, success: i64,
) -> Option<i64> {
    if current["game"]["mode"].as_str() != Some("NORMAL")
        || brief["mode"].as_str() != Some("NORMAL")
        || brief["over"].as_bool() != Some(true)
        || brief["success"].as_i64() != Some(success)
        || !matches!(success, 0 | 1)
    {
        return None;
    }
    let zone = current.pointer("/player/cursor/zone")?.as_i64()?;
    let key = zone.to_string();
    let base_id = format!("zone_{zone}");
    let map = current.pointer("/map/zones")?.as_object()?;
    let ordinary = map.get(&key)?;
    let id = ordinary["id"].as_str()?;
    if zone <= 0
        || ordinary["index"].as_i64() != Some(zone)
        || ordinary.get("type").is_some()
        || (id != base_id.as_str() && id != format!("{base_id}_b").as_str())
        || brief["endZoneId"].as_str() != Some(base_id.as_str())
    {
        return None;
    }

    // 天途额外层分只计入已核实的返回路径。
    let sky = current.pointer("/module/sky/zones")?.as_object()?;
    let private = crate::ext::ext_get(state, &["rlv2", "run", "sky"])?;
    let private_maps = private.get("maps")?.as_object()?;
    if private.get("entry").is_some() || sky.is_empty() || sky.len() != private_maps.len()
        || sky.contains_key(&key)
    {
        return None;
    }
    let mut sky_ids = Vec::with_capacity(sky.len());
    for (key, row) in sky {
        let authored_id = row["id"].as_str()?;
        let visible = map.get(key)?;
        let index = key.parse::<i64>().ok()?;
        let origin = private_maps.get(key)?["origin"].as_i64()?.to_string();
        if visible["id"].as_str() != Some(authored_id)
            || visible["type"].as_str() != Some("SP")
            || visible["index"].as_i64() != Some(index)
            || row["ap"].as_i64() != Some(0)
            || !row["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
            || !visible["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
        {
            return None;
        }
        sky_ids.push(authored_id);
    }

    let detail = pkg.rogue_detail("rogue_5")?;
    if sky_ids.iter().any(|id| !BaseScoring::FEISHI_RETURN_ZONES.contains(id)
        || detail.dict_record("Zones", id).and_then(|row| row.str("Id")) != Some(*id)) {
        return None;
    }
    let bonus = BaseScoring::FEISHI_RETURN_BONUS;
    let entered = crate::ext::ext_get(state, &["rlv2", "run", "enteredZones"])?;
    let entered = entered.as_object()?;
    let passed = match crate::ext::ext_get(state, &["rlv2", "run", "passedZones"]) {
        Some(value) => value.as_i64()?,
        None if zone == 1 => 0,
        None => return None,
    };
    if entered.len() != usize::try_from(passed).ok()?.checked_add(1)?
        || !entered.contains_key("zone_1")
        || !entered.contains_key(&base_id)
        || entered.values().any(|n| n.as_i64() != Some(1))
    {
        return None;
    }
    if success == 1 {
        let node = crate::rlv2::cursor_node(current)?.node;
        if node["zone_end"].as_bool() != Some(true)
            || mechanics::continues(current, zone)
            || training::rogue_5_ending(pkg, node["stage"].as_str()?)?.as_str()
                != brief["ending"].as_str()?
        {
            return None;
        }
    }
    Some(passed.saturating_add(success).saturating_add(bonus))
}
