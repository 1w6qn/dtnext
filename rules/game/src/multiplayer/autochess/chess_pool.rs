mod assist;
mod deployment;
mod squad;

pub use assist::{assist_candidate, system_assist_candidate, system_assist_chess_id};
pub(in crate::multiplayer) use assist::{Assist, assist_matches, check_borrow_limit};
pub use deployment::execute;
pub use squad::sync;
pub(super) use squad::sync_account;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, RwLock, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::skill_unlock_requirement;
use super::data::AutoChessData;

pub(in crate::multiplayer) const OWN: i64 = 0;
pub(in crate::multiplayer) const BACK_UP: i64 = 1;
pub(in crate::multiplayer) const ASSIST: i64 = 2;
pub(in crate::multiplayer) const DIY: i64 = 3;
const PRESET: i64 = 4;

pub(in crate::multiplayer) type Squad = Map<String, Value>;
pub(crate) type Roster = BTreeMap<String, Value>;

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn unlocked(equip: &Value) -> bool {
    equip.field_i64("locked") == Some(0) && equip["level"].i64_or_zero() > 0
}

pub(crate) fn diy_rarity(value: &Value) -> Option<i64> {
    Some(ordinal(value, "TIER_")? - i64::from(value.is_string()))
}

pub(crate) fn ordinal(value: &Value, prefix: &str) -> Option<i64> {
    value.as_i64().or_else(|| {
        let name = value.as_str()?;
        name.strip_prefix(prefix)?.parse::<i64>().ok()
    })
}

fn chess_type(package: &Package, row: &Value) -> RuleResult<&'static str> {
    let kind = row.get("chessType").or_internal("missing chess type")?;
    let name = package.enum_text("enum__Torappu_AutoChessChessType", kind);
    match name {
        Some("NORMAL") => Ok("NORMAL"),
        Some("DIY") => Ok("DIY"),
        Some("PRESET") => Ok("PRESET"),
        _ => Err(RuleError::internal("unknown AutoChess chess type")),
    }
}

pub(crate) fn roster(state: &mut PlayerState) -> RuleResult<Roster> {
    select_roster(state, |_| true)
}

fn select_roster(state: &mut PlayerState, include: impl Fn(&str) -> bool) -> RuleResult<Roster> {
    let mut owned = BTreeMap::new();
    if !state.contains(&["troop", "chars"]) {
        return Ok(owned);
    }
    let chars = state.object_rows(&["troop", "chars"]).or_internal("invalid troop chars")?;
    for (_, character) in chars {
        let Some(id) = character.get_str("charId") else { continue };
        if !id.is_empty() && include(&id) {
            owned.entry(id.into_owned()).or_insert_with(|| character.to_value());
        }
    }
    Ok(owned)
}

pub(crate) fn profile<'a>(character: &'a Value, template: &str) -> Option<&'a Value> {
    let template = if template.is_empty() {
        text(character, "charId")
    } else {
        template
    };
    if let Some(value) = character.get("tmpl").and_then(|value| value.get(template)) {
        return value.as_object().map(|_| value);
    }
    (template == text(character, "charId")).then_some(character)
}

pub(crate) fn definition<'a>(package: &'a Package, char_id: &str, template: &str) -> Option<Record<'a>> {
    if template.is_empty() || template == char_id {
        package.character(char_id)
    } else {
        package.character_patch(template)
    }
}

pub(in crate::multiplayer) fn populate_profile(
    slot: &mut Value,
    effects: &Value,
    unit: &Value,
    current: &Value,
    potential: i64,
) -> RuleResult {
    slot["potentialRank"] = json!(potential);
    slot["cultivateEffect"] = json!(cultivate_effect(effects, unit)?);
    slot["skin"] = json!(current["skinId"].as_str().unwrap_or_else(|| text(current, "skin")));
    Ok(())
}

fn cultivate_effect(rows: &Value, character: &Value) -> RuleResult<String> {
    let phase = character.field_i64("evolvePhase").unwrap_or(0);
    let level = character.field_i64("level").unwrap_or(1);
    let rows = rows.as_array().or_internal("missing AutoChess cultivate effects")?;
    let mut selected = None;
    for row in rows {
        let required_phase = row
            .get("evolvePhase")
            .and_then(|value| ordinal(value, "PHASE_")).or_internal("invalid cultivate phase")?;
        let required_level = row.field_i64("charLevel").or_internal("invalid cultivate level")?;
        let threshold = (required_phase, required_level);
        if (phase, level) >= threshold && selected.as_ref().is_none_or(|(old, _)| threshold > *old)
        {
            selected = Some((threshold, text(row, "effectId").to_string()));
        }
    }
    Ok(selected.map(|(_, id)| id).unwrap_or_default())
}

fn chess_growth(status: &Value) -> Option<(i64, i64)> {
    Some((ordinal(&status["evolvePhase"], "PHASE_")?, status.field_i64("charLevel").unwrap_or(1)))
}

fn skill_allowed(
    package: &Package,
    season: &Value,
    chess_id: &str,
    slot: &Value,
    index: i64,
) -> bool {
    let status = &season["charChessDataDict"][chess_id]["status"];
    let growth = some_or!(chess_growth(status), return false);
    skill_at_level(package, text(slot, "charId"), text(slot, "tmplId"), index, growth)
}

pub(crate) fn skill_at_level(
    package: &Package,
    char_id: &str,
    template: &str,
    index: i64,
    growth: (i64, i64),
) -> bool {
    let Ok(index) = usize::try_from(index) else {
        return false;
    };
    let Some(skill) = definition(package, char_id, template)
        .and_then(|definition| definition.list("Skills"))
        .and_then(|skills| skills.table(index))
    else {
        return false;
    };
    skill_unlock_requirement(&skill).is_some_and(|required| growth >= required)
}

pub(crate) fn equip_matches(package: &Package, char_id: &str, template: &str, equip_id: &str) -> bool {
    package.equipment(equip_id).is_some_and(|equip| {
        equip.str("CharId") == Some(char_id)
            && template_matches(equip.str("TmplId").unwrap_or_default(), template, char_id)
    })
}

fn equip_allowed(package: &Package, slot: &Value, equip_id: &str, owned: &Roster) -> bool {
    if equip_id.is_empty() {
        return true;
    }
    let char_id = text(slot, "charId");
    let template = text(slot, "tmplId");
    if !equip_matches(package, char_id, template, equip_id) {
        return false;
    }
    if slot.field_i64("type") != Some(OWN)
        && (slot.field_i64("type") != Some(DIY) || !text(slot, "diyBackupChessId").is_empty())
    {
        return true;
    }
    owned.get(char_id).and_then(|unit| profile(unit, template))
        .is_some_and(|profile| unlocked(&profile["equip"][equip_id]))
}

fn slot_value(previous: Option<&Value>, chess_id: &str, kind: i64, char_id: &str, template: &str) -> Value {
    let mut slot = json!({
        "chessId":chess_id, "charId":char_id, "tmplId":template, "diyBackupChessId":"",
        "cultivateEffect":"", "currentEquip":"", "skin":"", "type":kind,
        "potentialRank":0, "skillIndex":0, "assistInfo":null,
    });
    if let Some(old) = previous.and_then(Value::as_object) {
        let fields = slot.as_object_mut().unwrap();
        for (key, value) in old {
            if (kind != DIY && matches!(key.as_str(), "skillIndex" | "currentEquip"))
                || !fields.contains_key(key)
            {
                fields.insert(key.clone(), value.clone());
            }
        }
    }
    slot
}

fn clear_diy(previous: &Value, chess_id: &str) -> Value {
    let mut cleared = slot_value(Some(previous), chess_id, DIY, "", "");
    if let Some(id) = previous.get("chessId") {
        cleared["chessId"] = id.clone();
    }
    cleared
}

fn fixed_slot(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    row: &Value,
    previous: Option<&Value>,
) -> RuleResult<Value> {
    let char_id = text(row, "charId");
    let template = text(row, "tmplId");
    RuleError::internal_if(char_id.is_empty(), "fixed AutoChess chess has no character")?;
    let character = owned.get(char_id).and_then(|unit| Some((unit, profile(unit, template)?)));
    let preset = chess_type(package, row)? == "PRESET";
    let source = match character {
        Some(_) => OWN,
        None if preset => PRESET,
        None => BACK_UP,
    };
    let backup = source == BACK_UP;
    if let Some(assist) = previous.filter(|slot| {
        backup && slot.field_i64("type") == Some(ASSIST)
            && text(slot, "charId") == char_id
            && template_matches(text(slot, "tmplId"), template, char_id)
            && !text(&slot["assistInfo"], "uid").is_empty()
    }) {
        return Ok(assist.clone());
    }
    let (char_id, template) = if backup {
        (text(row, "backupCharId"), text(row, "backupTmplId"))
    } else {
        (char_id, template)
    };
    RuleError::internal_if(
        char_id.is_empty() || definition(package, char_id, template).is_none(),
        "missing AutoChess character definition",
    )?;
    let mut slot = slot_value(previous, chess_id, source, char_id, template);
    let backup_rank = row["backupCharPotRank"].i64_or_zero();
    if let Some((unit, current)) = character {
        populate_profile(&mut slot, &data.shared["cultivateEffectList"], unit, current,
            unit.field_i64("potentialRank").unwrap_or(backup_rank))?;
    } else {
        slot["potentialRank"] = json!(backup_rank);
    }
    let reset = backup || previous.is_none_or(|old| {
        text(old, "charId") != char_id || text(old, "tmplId") != template || old.get("type") != slot.get("type")
    });
    let (skill_field, equip_field) = if backup {
        ("backupCharSkillIndex", "backupCharUniEquipId")
    } else {
        ("defaultSkillIndex", "defaultUniEquipId")
    };
    let default = row.field_i64(skill_field).or_internal("missing default AutoChess skill")?;
    let allowed = |index| skill_allowed(package, season, chess_id, &slot, index);
    if reset || !allowed(slot.field_i64("skillIndex").unwrap_or(-1)) {
        RuleError::internal_if(!allowed(default), "invalid AutoChess default skill")?;
        slot["skillIndex"] = json!(default);
    }
    let allowed = |id: &str| equip_allowed(package, &slot, id, owned);
    if reset || !allowed(text(&slot, "currentEquip")) {
        let id = text(row, equip_field);
        slot["currentEquip"] = json!(if allowed(id) { id } else { "" });
    }
    Ok(slot)
}

pub(super) fn add_strategy_reward_slots(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    band_id: &str,
    squad: &mut Value,
) -> RuleResult {
    let squad = squad.as_object_mut().or_internal("invalid AutoChess squad")?;
    for chess_id in super::effects::fixed_strategy_characters(season, band_id) {
        let chess_id = chess_id?;
        let row = &season["charShopChessDatas"][chess_id];
        if row["isHidden"] != true || squad.contains_key(chess_id) {
            continue;
        }
        // Strategy-only characters need a profile in the battle squad, not in
        // the saved roster or regular shop. Hidden rows stay excluded from rolls.
        let mut slot = fixed_slot(package, data, season, &Roster::new(), chess_id, row, None)?;
        slot["bonds"] = season["charChessDataDict"][chess_id]["bondIds"].clone();
        squad.insert(chess_id.to_owned(), slot);
    }
    Ok(())
}

fn template_matches(left: &str, right: &str, char_id: &str) -> bool {
    let left = if left.is_empty() { char_id } else { left };
    let right = if right.is_empty() { char_id } else { right };
    left == right
}
