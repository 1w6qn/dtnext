use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, RwLock, Weak};

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::data::AutoChessData;
use crate::RuleError;

const OWN: i64 = 0;
const BACK_UP: i64 = 1;
const ASSIST: i64 = 2;
const DIY: i64 = 3;
const PRESET: i64 = 4;

type Squad = Map<String, Value>;
pub(crate) type Roster = BTreeMap<String, Value>;

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or("")
}

fn integer(value: &Value, field: &str) -> Option<i64> {
    value.get(field).and_then(Value::as_i64)
}

pub(crate) fn ordinal(value: &Value, prefix: &str) -> Option<i64> {
    value.as_i64().or_else(|| {
        let name = value.as_str()?;
        name.strip_prefix(prefix)?.parse::<i64>().ok()
    })
}

fn chess_type(package: &Package, row: &Value) -> Result<&'static str, RuleError> {
    let kind = row
        .get("chessType")
        .ok_or_else(|| RuleError::internal("missing chess type"))?;
    let name = kind
        .as_str()
        .or_else(|| package.enum_name("enum__Torappu_AutoChessChessType", kind.as_i64()?));
    match name {
        Some("NORMAL") => Ok("NORMAL"),
        Some("DIY") => Ok("DIY"),
        Some("PRESET") => Ok("PRESET"),
        _ => Err(RuleError::internal("unknown AutoChess chess type")),
    }
}

pub(crate) fn roster(state: &mut PlayerState) -> Result<Roster, RuleError> {
    select_roster(state, |_| true)
}

fn select_roster(state: &mut PlayerState, include: impl Fn(&str) -> bool) -> Result<Roster, RuleError> {
    let mut owned = BTreeMap::new();
    if !state.contains(&["troop", "chars"]) {
        return Ok(owned);
    }
    let chars = state.object_rows(&["troop", "chars"])
        .ok_or_else(|| RuleError::internal("invalid troop chars"))?;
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
        package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
    } else {
        package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template)
    }
}

fn effect(data: &AutoChessData, character: &Value) -> Result<String, RuleError> {
    cultivate_effect(&data.shared["cultivateEffectList"], character)
}

pub(crate) fn cultivate_effect(rows: &Value, character: &Value) -> Result<String, RuleError> {
    let phase = integer(character, "evolvePhase").unwrap_or(0);
    let level = integer(character, "level").unwrap_or(1);
    let rows = rows
        .as_array()
        .ok_or_else(|| RuleError::internal("missing AutoChess cultivate effects"))?;
    let mut selected = None;
    for row in rows {
        let required_phase = row
            .get("evolvePhase")
            .and_then(|value| ordinal(value, "PHASE_"))
            .ok_or_else(|| RuleError::internal("invalid cultivate phase"))?;
        let required_level = integer(row, "charLevel")
            .ok_or_else(|| RuleError::internal("invalid cultivate level"))?;
        let threshold = (required_phase, required_level);
        if (phase, level) >= threshold && selected.as_ref().is_none_or(|(old, _)| threshold > *old)
        {
            selected = Some((threshold, text(row, "effectId").to_string()));
        }
    }
    Ok(selected.map(|(_, id)| id).unwrap_or_default())
}

fn skill_allowed(
    package: &Package,
    season: &Value,
    chess_id: &str,
    slot: &Value,
    index: i64,
) -> bool {
    let Some(status) = season
        .get("charChessDataDict")
        .and_then(|rows| rows.get(chess_id))
        .and_then(|row| row.get("status"))
    else {
        return false;
    };
    let Some(phase) = status
        .get("evolvePhase")
        .and_then(|value| ordinal(value, "PHASE_"))
    else {
        return false;
    };
    let level = integer(status, "charLevel").unwrap_or(1);
    skill_at_level(
        package,
        text(slot, "charId"),
        text(slot, "tmplId"),
        index,
        (phase, level),
    )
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
    let condition = skill
        .table("InitialUnlockCond")
        .or_else(|| skill.table("UnlockCond"));
    let required_phase = condition.and_then(|row| row.i64("Phase")).unwrap_or(0);
    let required_level = condition.and_then(|row| row.i64("Level")).unwrap_or(1);
    growth >= (required_phase, required_level)
}

fn equip_allowed(package: &Package, slot: &Value, equip_id: &str, owned: &Roster) -> bool {
    if equip_id.is_empty() {
        return true;
    }
    let Some(equip) = package.record(UNIEQUIP_TABLE, "EquipDict", equip_id) else {
        return false;
    };
    let char_id = text(slot, "charId");
    let template = text(slot, "tmplId");
    let equip_template = equip
        .str("TmplId")
        .filter(|id| !id.is_empty())
        .unwrap_or(char_id);
    let target_template = if template.is_empty() {
        char_id
    } else {
        template
    };
    if equip.str("CharId") != Some(char_id) || equip_template != target_template {
        return false;
    }
    if integer(slot, "type") != Some(OWN)
        && (integer(slot, "type") != Some(DIY) || !text(slot, "diyBackupChessId").is_empty())
    {
        return true;
    }
    let Some(character) = owned.get(char_id) else {
        return false;
    };
    let Some(equip_state) = profile(character, template)
        .and_then(|profile| profile.get("equip"))
        .and_then(|equips| equips.get(equip_id))
    else {
        return false;
    };
    integer(equip_state, "locked") == Some(0) && integer(equip_state, "level").unwrap_or(0) > 0
}

fn slot_value(previous: Option<&Value>, chess_id: &str) -> Value {
    let mut slot = previous
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (name, value) in [
        ("chessId", json!(chess_id)),
        ("charId", json!("")),
        ("tmplId", json!("")),
        ("diyBackupChessId", json!("")),
        ("cultivateEffect", json!("")),
        ("currentEquip", json!("")),
        ("skin", json!("")),
        ("type", json!(OWN)),
        ("potentialRank", json!(0)),
        ("skillIndex", json!(0)),
        ("assistInfo", Value::Null),
    ] {
        slot.entry(name.to_string()).or_insert(value);
    }
    Value::Object(slot)
}

fn fixed_slot(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    row: &Value,
    previous: Option<&Value>,
) -> Result<Value, RuleError> {
    let char_id = text(row, "charId");
    let template = text(row, "tmplId");
    if char_id.is_empty() {
        return Err(RuleError::internal(
            "fixed AutoChess chess has no character",
        ));
    }
    let character = owned
        .get(char_id)
        .filter(|character| profile(character, template).is_some());
    let preset = chess_type(package, row)? == "PRESET";
    let assist = character.is_none()
        && !preset
        && previous.is_some_and(|slot| {
            integer(slot, "type") == Some(ASSIST)
                && text(slot, "charId") == char_id
                && template_matches(text(slot, "tmplId"), template, char_id)
                && slot
                    .get("assistInfo")
                    .is_some_and(|info| !text(info, "uid").is_empty())
        });
    if assist {
        return Ok(previous.cloned().expect("assist requires previous slot"));
    }
    let mut slot = slot_value(previous, chess_id);
    let backup = character.is_none() && !preset;
    slot["chessId"] = json!(chess_id);
    slot["charId"] = json!(if backup {
        text(row, "backupCharId")
    } else {
        char_id
    });
    slot["tmplId"] = json!(if backup {
        text(row, "backupTmplId")
    } else {
        template
    });
    if text(&slot, "charId").is_empty()
        || definition(package, text(&slot, "charId"), text(&slot, "tmplId")).is_none()
    {
        return Err(RuleError::internal(
            "missing AutoChess character definition",
        ));
    }
    slot["type"] = json!(if backup {
        BACK_UP
    } else if character.is_some() {
        OWN
    } else {
        PRESET
    });
    slot["diyBackupChessId"] = json!("");
    slot["potentialRank"] = json!(character
        .and_then(|value| integer(value, "potentialRank"))
        .unwrap_or_else(|| integer(row, "backupCharPotRank").unwrap_or(0)));
    slot["cultivateEffect"] = json!(match character {
        Some(value) => effect(data, value)?,
        None => String::new(),
    });
    if let Some(character) = character {
        let current = profile(character, template).unwrap_or(character);
        slot["skin"] = json!(current
            .get("skinId")
            .or_else(|| current.get("skin"))
            .and_then(Value::as_str)
            .unwrap_or(""));
    } else {
        slot["skin"] = json!("");
    }
    let identity_changed = previous.is_none_or(|old| {
        text(old, "charId") != text(&slot, "charId")
            || text(old, "tmplId") != text(&slot, "tmplId")
            || old.get("type") != slot.get("type")
    });
    // Every ordinary, preset or backup slot is explicitly non-borrowed.
    // Also repair old saves that projected an empty lender object.
    slot["assistInfo"] = Value::Null;
    let default_skill = integer(
        row,
        if backup {
            "backupCharSkillIndex"
        } else {
            "defaultSkillIndex"
        },
    )
    .ok_or_else(|| RuleError::internal("missing default AutoChess skill"))?;
    if backup
        || identity_changed
        || !skill_allowed(
            package,
            season,
            chess_id,
            &slot,
            integer(&slot, "skillIndex").unwrap_or(-1),
        )
    {
        if !skill_allowed(package, season, chess_id, &slot, default_skill) {
            return Err(RuleError::internal("invalid AutoChess default skill"));
        }
        slot["skillIndex"] = json!(default_skill);
    }
    if backup
        || identity_changed
        || !equip_allowed(package, &slot, text(&slot, "currentEquip"), owned)
    {
        let equip_id = text(
            row,
            if backup {
                "backupCharUniEquipId"
            } else {
                "defaultUniEquipId"
            },
        );
        slot["currentEquip"] = json!(if equip_allowed(package, &slot, equip_id, owned) {
            equip_id
        } else {
            ""
        });
    }
    Ok(slot)
}

pub(super) fn add_strategy_reward_slots(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    band_id: &str,
    squad: &mut Value,
) -> Result<(), RuleError> {
    let squad = squad
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("invalid AutoChess squad"))?;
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

pub(crate) fn template_matches(left: &str, right: &str, char_id: &str) -> bool {
    let left = if left.is_empty() { char_id } else { left };
    let right = if right.is_empty() { char_id } else { right };
    left == right
}

// The native list recycles rows by lender UID, even across character queries.
const SYSTEM_ASSIST_UID_PREFIX: &str = "dtnext-system-assist:";
const SYSTEM_ASSIST_NAME: &str = "系统助战";

pub fn system_assist_chess_id(uid: &str) -> Option<&str> {
    uid.strip_prefix(SYSTEM_ASSIST_UID_PREFIX).filter(|id| !id.is_empty())
}

pub fn system_assist_candidate(
    package: &Package,
    data: &AutoChessData,
    activity: &str,
    version: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let season = data.season(activity, version)
        .ok_or_else(|| RuleError::bad_request("unknown AutoChess season"))?;
    let rows = season["charShopChessDatas"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess chess catalog"))?;
    let chess_id = text(args, "assistChessId");
    let query = text(args, "charId");
    let eligible = |row: &Value| {
        row["isHidden"] != true && !text(row, "charId").is_empty()
            && matches!(chess_type(package, row), Ok("NORMAL"))
    };
    let found = if chess_id.is_empty() {
        rows.iter().find(|(_, row)| {
            !query.is_empty() && (text(row, "charId") == query || text(row, "tmplId") == query)
                && eligible(row)
        })
    } else {
        rows.get_key_value(chess_id).filter(|(_, row)| eligible(row))
    };
    let Some((id, row)) = found else { return Ok(Value::Null) };
    let lender_uid = format!("{SYSTEM_ASSIST_UID_PREFIX}{id}");
    let char_id = text(row, "charId");
    let template = text(row, "tmplId");
    let status = &season["charChessDataDict"][id]["status"];
    let Some(phase) = status.get("evolvePhase").and_then(|v| ordinal(v, "PHASE_"))
        else { return Ok(Value::Null) };
    let level = integer(status, "charLevel").unwrap_or(1);
    let base_profile = Map::from_iter([
        ("evolvePhase".to_owned(), json!(phase)),
        ("level".to_owned(), json!(level)),
    ]);
    let visual_template = if template.is_empty() { char_id } else { template };
    let Some(profile) = dtnext_rules_core::character::initial_template_profile(
        package, &base_profile, char_id, visual_template,
    ) else { return Ok(Value::Null) };
    let properties = Value::Object(profile);
    let skin = text(&properties, "skinId");
    let Some(skills) = properties["skills"].as_array() else { return Ok(Value::Null) };
    let mut slot = slot_value(None, id);
    slot["type"] = json!(ASSIST);
    slot["charId"] = json!(char_id);
    slot["tmplId"] = json!(template);
    let default = integer(row, "defaultSkillIndex").unwrap_or(0);
    let Some(skill) = std::iter::once(default)
        .chain((0..skills.len()).map(|index| index as i64))
        .find(|&skill| skill_allowed(package, season, id, &slot, skill))
        else { return Ok(Value::Null) };
    let mut unit = json!({
        "charId":char_id, "skinId":skin, "skills":skills,
        "mainSkillLvl":integer(status, "skillLevel").unwrap_or(1).clamp(1, 7),
        "skillIndex":skill, "evolvePhase":phase, "level":level,
        "favorPoint":0, "potentialRank":0, "crisisRecord":{}, "crisisV2Record":{},
        "currentEquip":null, "equip":properties["equip"],
    });
    if !template.is_empty() && template != char_id {
        let profile = unit.clone();
        unit["currentTmpl"] = json!(template);
        unit["tmpl"] = json!({(template):profile});
    }
    slot["skillIndex"] = json!(skill);
    slot["skin"] = json!(skin);
    slot["cultivateEffect"] = json!(effect(data, &unit)?);
    slot["assistInfo"] = json!({
        "uid":lender_uid, "nickName":SYSTEM_ASSIST_NAME, "nickNumber":"", "alias":"",
    });
    let entry = json!({
        "uid":lender_uid, "nickName":SYSTEM_ASSIST_NAME, "nickNumber":"",
        "serverName":"", "aliasName":"", "level":1, "avatar":null, "recentVisited":false,
        "lastOnlineTime":0, "secretary":char_id, "secretarySkinId":skin, "secretarySkinSp":false,
        "isFriend":false, "canRequestFriend":false, "isStarFriend":false,
        "assistSlotIndex":0, "assistCharList":[unit],
    });
    Ok(json!({"entry":entry,"version":version,"contentHash":data.content_hash,"slot":slot}))
}

pub fn assist_candidate(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
    uid: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let season = data
        .season(act_id, version)
        .ok_or_else(|| RuleError::bad_request("卫戍协议序列不可用"))?;
    let rows = season["charShopChessDatas"]
        .as_object()
        .ok_or_else(|| RuleError::internal("缺少卫戍协议棋池目录"))?;
    let chess_id = text(args, "assistChessId");
    let query = text(args, "charId");
    let target = if chess_id.is_empty() {
        None
    } else {
        Some(
            rows.get(chess_id)
                .filter(|row| {
                    row["isHidden"] != true && matches!(chess_type(package, row), Ok("NORMAL"))
                })
                .ok_or_else(|| RuleError::bad_request("该棋位不提供助战"))?,
        )
    };
    let social = crate::social_profile::social_profile(state, uid);
    let Some(units) = social["assistCharList"].as_array() else {
        return Ok(Value::Null);
    };
    for unit in units {
        let char_id = text(unit, "charId");
        if char_id.is_empty() {
            continue;
        }
        let template = text(unit, "currentTmpl");
        let row = match target {
            Some(row)
                if text(row, "charId") == char_id
                    && template_matches(text(row, "tmplId"), template, char_id) =>
            {
                row
            }
            None if char_id == query || (!template.is_empty() && template == query) => {
                let Some(row) = rows.values().find(|row| {
                    text(row, "charId") == char_id
                        && template_matches(text(row, "tmplId"), template, char_id)
                        && row["isHidden"] != true
                        && matches!(chess_type(package, row), Ok("NORMAL"))
                }) else {
                    continue;
                };
                row
            }
            _ => continue,
        };
        let entry = json!({
            "uid": uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"],
            "serverName": social["serverName"], "level": social["level"], "avatar": social["avatar"],
            "lastOnlineTime": social["lastOnlineTime"], "recentVisited": false,
            "secretary": social["secretary"], "secretarySkinId": social["secretarySkinId"],
            "secretarySkinSp": social["secretarySkinSp"], "assistSlotIndex": 0,
            "assistCharList": [unit],
        });
        if chess_id.is_empty() {
            return Ok(json!({"entry": entry}));
        }
        let current = profile(unit, template).unwrap_or(unit);
        let mut slot = slot_value(None, chess_id);
        slot["type"] = json!(ASSIST);
        slot["charId"] = json!(char_id);
        slot["tmplId"] = json!(text(row, "tmplId"));
        slot["potentialRank"] = json!(integer(unit, "potentialRank").unwrap_or(0).clamp(0, 5));
        slot["cultivateEffect"] = json!(effect(data, unit)?);
        slot["skin"] = json!(current
            .get("skinId")
            .or_else(|| current.get("skin"))
            .and_then(Value::as_str)
            .unwrap_or(""));
        let skill = integer(current, "skillIndex")
            .or_else(|| integer(current, "defaultSkillIndex"))
            .or_else(|| integer(unit, "skillIndex"))
            .unwrap_or(0);
        let skill = if skill_allowed(package, season, chess_id, &slot, skill) {
            skill
        } else {
            integer(row, "defaultSkillIndex").unwrap_or(0)
        };
        if !skill_allowed(package, season, chess_id, &slot, skill) {
            return Err(RuleError::internal("卫戍协议助战技能配置无效"));
        }
        slot["skillIndex"] = json!(skill);
        let equip = text(unit, "currentEquip");
        let modules = current
            .get("equip")
            .or_else(|| current.get("equips"))
            .unwrap_or(&Value::Null);
        if modules.get(equip).is_some_and(|module| {
            integer(module, "locked") == Some(0) && integer(module, "level").unwrap_or(0) > 0
        }) && equip_allowed(package, &slot, equip, &Roster::new())
        {
            slot["currentEquip"] = json!(equip);
        }
        slot["assistInfo"] = json!({
            "uid": uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"], "alias": "",
        });
        return Ok(json!({"version": version, "contentHash": data.content_hash, "slot": slot}));
    }
    Ok(Value::Null)
}

fn context<'a>(
    state: &mut PlayerState,
    data: &'a AutoChessData,
    act_id: &str,
    version: &str,
) -> Result<(&'a Value, Squad), RuleError> {
    let season = data
        .season(act_id, version)
        .ok_or_else(|| RuleError::bad_request("unknown AutoChess season"))?;
    let current = state
        .get(&super::season::state_path(act_id, &["chessSquad"]))
        .unwrap_or_else(|| json!({}));
    let Value::Object(squad) = current else {
        return Err(RuleError::internal("invalid AutoChess chess squad"));
    };
    Ok((season, squad))
}

fn diy_slot(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    request: &Value,
    previous: Option<&Value>,
    reconcile: bool,
) -> Result<Value, RuleError> {
    let rows = season
        .get("charShopChessDatas")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess chess catalogue"))?;
    let allowed = season
        .get("diyChessDict")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing DIY rarity catalogue"))?;
    let rarity = allowed
        .get(chess_id)
        .and_then(|value| {
            ordinal(value, "TIER_").map(|number| {
                if value.is_string() {
                    number - 1
                } else {
                    number
                }
            })
        })
        .ok_or_else(|| RuleError::bad_request("unknown DIY slot"))?;
    let row = rows
        .get(chess_id)
        .filter(|row| row.get("isHidden").and_then(Value::as_bool) != Some(true))
        .ok_or_else(|| RuleError::bad_request("unknown DIY chess"))?;
    if chess_type(package, row)? != "DIY" {
        return Err(RuleError::bad_request("slot is not DIY"));
    }
    let char_id = text(request, "diyChar");
    let fixed = rows.values().any(|row| {
        row.get("isHidden").and_then(Value::as_bool) != Some(true) && text(row, "charId") == char_id
    });
    if char_id.is_empty() || fixed {
        return Err(RuleError::bad_request("invalid DIY character"));
    }
    let original = match request.get("origChessId") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid origChessId")),
    };
    let system = season
        .get("constData")
        .and_then(|value| value.get("systemCustomChar"))
        .and_then(Value::as_array)
        .is_some_and(|chars| chars.iter().any(|value| value.as_str() == Some(char_id)));
    let mut slot = slot_value(previous, chess_id);
    slot["chessId"] = json!(chess_id);
    slot["type"] = json!(DIY);
    slot["charId"] = json!(char_id);
    slot["tmplId"] = json!("");
    slot["diyBackupChessId"] = json!(original);
    slot["skin"] = json!("");
    if system {
        let backup = rows
            .get(original)
            .filter(|backup| {
                text(backup, "backupCharId") == char_id
                    && integer(backup, "chessLevel") == integer(row, "chessLevel")
            })
            .ok_or_else(|| RuleError::bad_request("invalid DIY backup origin"))?;
        slot["tmplId"] = json!(text(backup, "backupTmplId"));
        slot["skillIndex"] = json!(integer(backup, "backupCharSkillIndex")
            .ok_or_else(|| RuleError::internal("missing backup skill"))?);
        slot["currentEquip"] = json!(text(backup, "backupCharUniEquipId"));
        slot["potentialRank"] = json!(integer(backup, "backupCharPotRank").unwrap_or(0));
        slot["cultivateEffect"] = json!("");
        if !reconcile {
            deploy(package, season, owned, chess_id, &mut slot, request)?;
        }
    } else {
        let character = owned
            .get(char_id)
            .ok_or_else(|| RuleError::bad_request("DIY character is not owned"))?;
        let definition = definition(package, char_id, "")
            .ok_or_else(|| RuleError::bad_request("unknown DIY character"))?;
        if definition.i64("Rarity") != Some(rarity) || !original.is_empty() {
            return Err(RuleError::bad_request("invalid DIY rarity or origin"));
        }
        slot["potentialRank"] = json!(integer(character, "potentialRank").unwrap_or(0));
        slot["cultivateEffect"] = json!(effect(data, character)?);
        let current = profile(character, "")
            .ok_or_else(|| RuleError::internal("invalid character profile"))?;
        slot["skin"] = json!(current
            .get("skinId")
            .or_else(|| current.get("skin"))
            .and_then(Value::as_str)
            .unwrap_or(""));
        let mut request = request.clone();
        if reconcile {
            let index = integer(&request, "skillIndex").unwrap_or(-1);
            if !skill_allowed(package, season, chess_id, &slot, index) {
                request["skillIndex"] = json!(integer(row, "defaultSkillIndex")
                    .ok_or_else(|| RuleError::internal("missing DIY default skill"))?);
            }
            if !equip_allowed(package, &slot, text(&request, "currentEquip"), owned) {
                request["currentEquip"] = json!("");
            }
        }
        deploy(package, season, owned, chess_id, &mut slot, &request)?;
    }
    slot["assistInfo"] = Value::Null;
    Ok(slot)
}

struct DefaultSquad {
    data: Weak<AutoChessData>,
    version: String,
    slots: Squad,
}

#[derive(Default)]
struct DefaultSquads(RwLock<BTreeMap<String, Arc<DefaultSquad>>>);

fn default_squad(
    package: &Package,
    data: &Arc<AutoChessData>,
    activity: &str,
    version: &str,
) -> Option<Arc<DefaultSquad>> {
    let cache = package.cached_projection(DefaultSquads::default);
    if let Some(last) = cache.0.read().ok()?.get(activity) {
        if last.data.as_ptr() == Arc::as_ptr(data) && last.version == version {
            return Some(Arc::clone(last));
        }
    }
    // 仅用目录和空名册生成，不把玩家的编队、助战或装备选择带入共享数据。
    let season = data.season(activity, version)?;
    let mut slots = Squad::new();
    refresh(package, data, season, &mut slots, &Roster::new(), None).ok()?;
    let defaults = Arc::new(DefaultSquad {
        data: Arc::downgrade(data),
        version: version.to_owned(),
        slots,
    });
    cache.0.write().ok()?.insert(activity.to_owned(), Arc::clone(&defaults));
    Some(defaults)
}

fn refresh(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    squad: &mut Squad,
    owned: &Roster,
    defaults: Option<&Squad>,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let rows = season
        .get("charShopChessDatas")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess chess catalogue"))?;
    let mut changed = Vec::new();
    let mut diy_changed = Vec::new();
    let mut keys: Vec<_> = rows.keys().collect();
    keys.sort();
    for chess_id in keys {
        let row = &rows[chess_id];
        if row.get("isHidden").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if chess_type(package, row)? == "DIY" {
            if let Some(previous) = squad.get(chess_id) {
                if !previous.is_object() {
                    return Err(RuleError::internal("invalid DIY squad slot"));
                }
                if text(previous, "charId").is_empty() {
                    continue;
                }
                let request = json!({
                    "diyChar": text(previous, "charId"),
                    "origChessId": text(previous, "diyBackupChessId"),
                    "skillIndex": integer(previous, "skillIndex"),
                    "currentEquip": text(previous, "currentEquip"),
                });
                let updated = match diy_slot(
                    package,
                    data,
                    season,
                    owned,
                    chess_id,
                    &request,
                    Some(previous),
                    true,
                ) {
                    Ok(slot) => slot,
                    Err(RuleError::BadRequest(_)) => {
                        let mut cleared = slot_value(Some(previous), chess_id);
                        for name in [
                            "charId",
                            "tmplId",
                            "diyBackupChessId",
                            "cultivateEffect",
                            "currentEquip",
                            "skin",
                        ] {
                            cleared[name] = json!("");
                        }
                        cleared["type"] = json!(DIY);
                        cleared["potentialRank"] = json!(0);
                        cleared["skillIndex"] = json!(0);
                        cleared["assistInfo"] =
                            Value::Null;
                        cleared
                    }
                    Err(error) => return Err(error),
                };
                if &updated != previous {
                    squad.insert(chess_id.clone(), updated);
                    diy_changed.push(chess_id.clone());
                }
            }
            continue;
        }
        if let Some(default) = defaults.and_then(|slots| slots.get(chess_id)) {
            if !owned.contains_key(text(row, "charId")) {
                match squad.get(chess_id) {
                    None => {
                        squad.insert(chess_id.clone(), default.clone());
                        changed.push(chess_id.clone());
                        continue;
                    }
                    Some(previous) if previous == default => continue,
                    Some(_) => {}
                }
            }
        }
        let slot = fixed_slot(
            package,
            data,
            season,
            owned,
            chess_id,
            row,
            squad.get(chess_id),
        )?;
        if squad.get(chess_id) != Some(&slot) {
            squad.insert(chess_id.clone(), slot);
            changed.push(chess_id.clone());
        }
    }
    Ok((changed, diy_changed))
}

pub fn sync(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    sync_inner(state, package, data, act_id, version, None)
}

pub(super) fn sync_account(
    state: &mut PlayerState,
    package: &Package,
    data: &Arc<AutoChessData>,
    act_id: &str,
    version: &str,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let defaults = default_squad(package, data, act_id, version);
    sync_inner(state, package, data, act_id, version, defaults.as_ref().map(|d| &d.slots))
}

fn sync_inner(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
    defaults: Option<&Squad>,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let (season, mut squad) = context(state, data, act_id, version)?;
    // 固定棋位按目录查找干员，自选棋位按已保存的选择查找。
    let rows = season.get("charShopChessDatas").and_then(Value::as_object);
    let candidates: HashSet<_> = rows.into_iter().flat_map(|rows| rows.values())
        .chain(squad.values())
        .filter_map(|row| row.get("charId")?.as_str())
        .collect();
    let owned = select_roster(state, |id| candidates.contains(id))?;
    let changes = refresh(package, data, season, &mut squad, &owned, defaults)?;
    // refresh 只在这两组槽位变化时改写阵容。空阵容仍需在首次同步时建档。
    if squad.is_empty() || !changes.0.is_empty() || !changes.1.is_empty() {
        state.set_value(
            &super::season::state_path(act_id, &["chessSquad"]),
            Value::Object(squad),
        )?;
    }
    Ok(changes)
}

fn deploy(
    package: &Package,
    season: &Value,
    owned: &Roster,
    chess_id: &str,
    slot: &mut Value,
    request: &Value,
) -> Result<(), RuleError> {
    let index = integer(request, "skillIndex")
        .ok_or_else(|| RuleError::bad_request("invalid skillIndex"))?;
    let equip = match request.get("currentEquip") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid currentEquip")),
    };
    if integer(slot, "type") == Some(BACK_UP) || !text(slot, "diyBackupChessId").is_empty() {
        if integer(slot, "skillIndex") != Some(index) || text(slot, "currentEquip") != equip {
            return Err(RuleError::bad_request("backup deployment is fixed"));
        }
        // These values came from the validated original backup, not the
        // DIY destination's generic growth or the borrower's inventory.
        return Ok(());
    }
    if !skill_allowed(package, season, chess_id, slot, index)
        || !equip_allowed(package, slot, equip, owned)
    {
        return Err(RuleError::bad_request(
            "unavailable AutoChess skill or equipment",
        ));
    }
    slot["skillIndex"] = json!(index);
    slot["currentEquip"] = json!(equip);
    Ok(())
}

fn remove_diy_slot(state: &mut PlayerState, activity: &str, chess_id: &str) -> Result<(), RuleError> {
    // modified is deep-merged by the client: absent map entries are not deletions.
    state.remove_value_with_delta(&super::season::state_path(activity, &["chessSquad", chess_id]))?;
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    act_id: &str,
    version: &str,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let (season, mut squad) = context(state, data, act_id, version)?;
    let owned = roster(state)?;
    refresh(package, data, season, &mut squad, &owned, None)?;
    let rows = season
        .get("charShopChessDatas")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess chess catalogue"))?;
    match action {
        "setChessPoolDeploy" => {
            let requests = args
                .get("chessPool")
                .and_then(Value::as_object)
                .ok_or_else(|| RuleError::bad_request("invalid chessPool"))?;
            for (chess_id, request) in requests {
                let row = rows
                    .get(chess_id)
                    .filter(|row| row.get("isHidden").and_then(Value::as_bool) != Some(true))
                    .ok_or_else(|| RuleError::bad_request("unknown chess slot"))?;
                if chess_type(package, row)? == "DIY" && !squad.contains_key(chess_id) {
                    return Err(RuleError::bad_request("unassigned DIY slot"));
                }
                let slot = squad
                    .get_mut(chess_id)
                    .ok_or_else(|| RuleError::bad_request("missing chess slot"))?;
                deploy(package, season, &owned, chess_id, slot, request)?;
            }
        }
        "setChessPoolDiyChar" => {
            let requests = args
                .get("diyChessPool")
                .and_then(Value::as_object)
                .ok_or_else(|| RuleError::bad_request("invalid diyChessPool"))?;
            let allowed = season
                .get("diyChessDict")
                .and_then(Value::as_object)
                .ok_or_else(|| RuleError::internal("missing DIY rarity catalogue"))?;
            for (chess_id, request) in requests {
                let slot = diy_slot(
                    package,
                    data,
                    season,
                    &owned,
                    chess_id,
                    request,
                    squad.get(chess_id),
                    false,
                )?;
                squad.insert(chess_id.clone(), slot);
            }
            let mut seen = BTreeSet::new();
            for (chess_id, slot) in &squad {
                if allowed.contains_key(chess_id)
                    && !text(slot, "charId").is_empty()
                    && !seen.insert((
                        rows.get(chess_id)
                            .and_then(|row| integer(row, "chessLevel")),
                        text(slot, "charId"),
                    ))
                {
                    return Err(RuleError::bad_request("duplicate DIY character in tier"));
                }
            }
        }
        "removeChessPoolChar" => {
            let chess_id = text(args, "chessId");
            let row = rows
                .get(chess_id)
                .ok_or_else(|| RuleError::bad_request("unknown chess slot"))?;
            if chess_type(package, row)? == "DIY" {
                remove_diy_slot(state, act_id, chess_id)?;
                squad.remove(chess_id);
            } else if matches!(squad.get(chess_id).and_then(|slot| integer(slot, "type")), Some(ASSIST | BACK_UP)) {
                squad.insert(
                    chess_id.to_string(),
                    fixed_slot(package, data, season, &owned, chess_id, row, None)?,
                );
            } else {
                return Err(RuleError::bad_request("fixed chess slot cannot be removed"));
            }
        }
        "setChessPoolAssist" => {
            let chess_id = text(args, "assistChessId");
            let uid = text(args, "assistUid");
            let row = rows
                .get(chess_id)
                .filter(|row| {
                    row["isHidden"] != true && matches!(chess_type(package, row), Ok("NORMAL"))
                })
                .ok_or_else(|| RuleError::bad_request("该棋位不提供助战"))?;
            let candidate = &args["candidate"];
            let slot = &candidate["slot"];
            if uid.is_empty()
                || text(&slot["assistInfo"], "uid") != uid
                || text(candidate, "version") != version
                || text(candidate, "contentHash") != data.content_hash
                || integer(slot, "type") != Some(ASSIST)
                || text(slot, "chessId") != chess_id
                || text(slot, "charId") != text(row, "charId")
                || text(slot, "tmplId") != text(row, "tmplId")
                || !skill_allowed(
                    package,
                    season,
                    chess_id,
                    slot,
                    integer(slot, "skillIndex").unwrap_or(-1),
                )
                || !equip_allowed(package, slot, text(slot, "currentEquip"), &owned)
            {
                return Err(RuleError::bad_request("助战干员不可用"));
            }
            let occupied = squad.get(chess_id).and_then(|slot| integer(slot, "type"));
            if !matches!(occupied, Some(BACK_UP | ASSIST)) {
                return Err(RuleError::bad_request("已有干员的棋位不可借用助战"));
            }
            let borrow_count = integer(&season["constData"], "borrowCount")
                .and_then(|count| usize::try_from(count).ok())
                .ok_or_else(|| RuleError::internal("卫戍协议助战上限配置无效"))?;
            if occupied != Some(ASSIST)
                && squad
                    .values()
                    .filter(|slot| integer(slot, "type") == Some(ASSIST))
                    .count()
                    >= borrow_count
            {
                return Err(RuleError::bad_request("卫戍协议助战已达上限"));
            }
            let mut updated = slot_value(squad.get(chess_id), chess_id);
            updated
                .as_object_mut()
                .expect("valid squad slot")
                .extend(slot.as_object().expect("validated assist snapshot").clone());
            squad.insert(chess_id.to_owned(), updated);
        }
        _ => {
            return Err(RuleError::bad_request(
                "unknown AutoChess chess-pool action",
            ))
        }
    }
    state.set_value(
        &super::season::state_path(act_id, &["chessSquad"]),
        Value::Object(squad),
    )?;
    Ok(json!({}))
}
