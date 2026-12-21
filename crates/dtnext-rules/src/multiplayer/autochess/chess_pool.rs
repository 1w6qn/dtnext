use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, RwLock, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use super::data::AutoChessData;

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

fn skin(current: &Value) -> &str {
    current.get("skinId").or_else(|| current.get("skin")).and_then(Value::as_str).unwrap_or("")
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
        package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
    } else {
        package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template)
    }
}

fn effect(data: &AutoChessData, character: &Value) -> RuleResult<String> {
    cultivate_effect(&data.shared["cultivateEffectList"], character)
}

pub(crate) fn cultivate_effect(rows: &Value, character: &Value) -> RuleResult<String> {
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

fn skill_allowed(
    package: &Package,
    season: &Value,
    chess_id: &str,
    slot: &Value,
    index: i64,
) -> bool {
    let status = &season["charChessDataDict"][chess_id]["status"];
    let phase = some_or!(ordinal(&status["evolvePhase"], "PHASE_"), return false);
    let growth = (phase, status.field_i64("charLevel").unwrap_or(1));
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
    let condition = skill
        .table("InitialUnlockCond")
        .or_else(|| skill.table("UnlockCond"));
    let required_phase = condition.and_then(|row| row.i64("Phase")).unwrap_or(0);
    let required_level = condition.and_then(|row| row.i64("Level")).unwrap_or(1);
    growth >= (required_phase, required_level)
}

pub(crate) fn equip_matches(package: &Package, char_id: &str, template: &str, equip_id: &str) -> bool {
    package.record(UNIEQUIP_TABLE, "EquipDict", equip_id).is_some_and(|equip| {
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

fn slot_value(previous: Option<&Value>, chess_id: &str) -> Value {
    let mut slot = json!({
        "chessId":chess_id, "charId":"", "tmplId":"", "diyBackupChessId":"",
        "cultivateEffect":"", "currentEquip":"", "skin":"", "type":OWN,
        "potentialRank":0, "skillIndex":0, "assistInfo":null,
    });
    if let Some(old) = previous.and_then(Value::as_object) {
        slot.as_object_mut().unwrap().extend(old.clone());
    }
    slot
}

fn clear_diy(previous: &Value, chess_id: &str) -> Value {
    let mut cleared = previous.clone();
    let defaults = slot_value(None, chess_id);
    for (key, value) in defaults.object_entries() {
        if key != "chessId" || previous.get(key).is_none() {
            cleared[key] = value.clone();
        }
    }
    cleared["type"] = json!(DIY);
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
    let mut slot = slot_value(previous, chess_id);
    slot["chessId"] = json!(chess_id);
    slot["charId"] = json!(char_id);
    slot["tmplId"] = json!(template);
    slot["type"] = json!(source);
    slot["diyBackupChessId"] = json!("");
    slot["potentialRank"] = json!(character.and_then(|(unit, _)| unit.field_i64("potentialRank"))
        .unwrap_or_else(|| row["backupCharPotRank"].i64_or_zero()));
    slot["cultivateEffect"] = json!(character.map(|(unit, _)| effect(data, unit)).transpose()?.unwrap_or_default());
    slot["skin"] = json!(character.map_or("", |(_, current)| skin(current)));
    // 旧档中的空出借人对象也要还原为非借用状态。
    slot["assistInfo"] = Value::Null;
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
) -> RuleResult<Value> {
    let season = data.season(activity, version).or_bad_request("unknown AutoChess season")?;
    let rows = season["charShopChessDatas"].as_object().or_internal("missing AutoChess chess catalog")?;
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
    let level = status.field_i64("charLevel").unwrap_or(1);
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
    let default = row.field_i64("defaultSkillIndex").unwrap_or(0);
    let Some(skill) = std::iter::once(default)
        .chain((0..skills.len()).map(|index| index as i64))
        .find(|&skill| skill_allowed(package, season, id, &slot, skill))
        else { return Ok(Value::Null) };
    let mut unit = json!({
        "charId":char_id, "skinId":skin, "skills":skills,
        "mainSkillLvl":status.field_i64("skillLevel").unwrap_or(1).clamp(1, 7),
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
) -> RuleResult<Value> {
    let season = data.season(act_id, version).or_bad_request("卫戍协议序列不可用")?;
    let rows = season["charShopChessDatas"].as_object().or_internal("缺少卫戍协议棋池目录")?;
    let chess_id = text(args, "assistChessId");
    let query = text(args, "charId");
    let target = if chess_id.is_empty() {
        None
    } else {
        Some(
            rows.get(chess_id)
                .filter(|row| {
                    row["isHidden"] != true && matches!(chess_type(package, row), Ok("NORMAL"))
                }).or_bad_request("该棋位不提供助战")?,
        )
    };
    let social = crate::social_profile::social_profile(state, uid);
    let units = some_or!(social["assistCharList"].as_array(), return Ok(Value::Null));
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
        slot["potentialRank"] = json!(unit.field_i64("potentialRank").unwrap_or(0).clamp(0, 5));
        slot["cultivateEffect"] = json!(effect(data, unit)?);
        slot["skin"] = json!(skin(current));
        let skill = current.field_i64("skillIndex")
            .or_else(|| current.field_i64("defaultSkillIndex"))
            .or_else(|| unit.field_i64("skillIndex"))
            .unwrap_or(0);
        let skill = if skill_allowed(package, season, chess_id, &slot, skill) {
            skill
        } else {
            row.field_i64("defaultSkillIndex").unwrap_or(0)
        };
        RuleError::internal_if(!skill_allowed(package, season, chess_id, &slot, skill), "卫戍协议助战技能配置无效")?;
        slot["skillIndex"] = json!(skill);
        let equip = text(unit, "currentEquip");
        let modules = current
            .get("equip")
            .or_else(|| current.get("equips"))
            .unwrap_or(&Value::Null);
        if modules.get(equip).is_some_and(unlocked) && equip_allowed(package, &slot, equip, &Roster::new()) {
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
) -> RuleResult<(&'a Value, Squad)> {
    let season = data.season(act_id, version).or_bad_request("unknown AutoChess season")?;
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
) -> RuleResult<Value> {
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    let allowed = season.field_object("diyChessDict").or_internal("missing DIY rarity catalogue")?;
    let rarity = allowed.get(chess_id).and_then(diy_rarity).or_bad_request("unknown DIY slot")?;
    let row = rows
        .get(chess_id)
        .filter(|row| row.field_bool("isHidden") != Some(true))
        .or_bad_request("unknown DIY chess")?;
    RuleError::reject_if(chess_type(package, row)? != "DIY", "slot is not DIY")?;
    let char_id = text(request, "diyChar");
    let fixed = rows.values().any(|row| {
        row.field_bool("isHidden") != Some(true) && text(row, "charId") == char_id
    });
    RuleError::reject_if(char_id.is_empty() || fixed, "invalid DIY character")?;
    let original = match request.get("origChessId") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid origChessId")),
    };
    let system = season["constData"]["systemCustomChar"].array_items().any(|value| value == char_id);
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
                    && backup.field_i64("chessLevel") == row.field_i64("chessLevel")
            }).or_bad_request("invalid DIY backup origin")?;
        slot["tmplId"] = json!(text(backup, "backupTmplId"));
        slot["skillIndex"] = json!(backup.field_i64("backupCharSkillIndex")
            .or_internal("missing backup skill")?);
        slot["currentEquip"] = json!(text(backup, "backupCharUniEquipId"));
        slot["potentialRank"] = json!(backup.field_i64("backupCharPotRank").unwrap_or(0));
        slot["cultivateEffect"] = json!("");
        if !reconcile {
            deploy(package, season, owned, chess_id, &mut slot, request)?;
        }
    } else {
        let character = owned.get(char_id).or_bad_request("DIY character is not owned")?;
        let definition = definition(package, char_id, "").or_bad_request("unknown DIY character")?;
        if definition.i64("Rarity") != Some(rarity) || !original.is_empty() {
            return Err(RuleError::bad_request("invalid DIY rarity or origin"));
        }
        slot["potentialRank"] = json!(character.field_i64("potentialRank").unwrap_or(0));
        slot["cultivateEffect"] = json!(effect(data, character)?);
        let current = profile(character, "").or_internal("invalid character profile")?;
        slot["skin"] = json!(skin(current));
        let mut request = request.clone();
        if reconcile {
            let index = request.field_i64("skillIndex").unwrap_or(-1);
            if !skill_allowed(package, season, chess_id, &slot, index) {
                request["skillIndex"] = json!(row.field_i64("defaultSkillIndex")
                    .or_internal("missing DIY default skill")?);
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
) -> RuleResult<(Vec<String>, Vec<String>)> {
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    let mut changed = Vec::new();
    let mut diy_changed = Vec::new();
    let mut keys: Vec<_> = rows.keys().collect();
    keys.sort();
    for chess_id in keys {
        let row = &rows[chess_id];
        if row.field_bool("isHidden") == Some(true) {
            continue;
        }
        let previous = squad.get(chess_id);
        let (slot, updates) = if chess_type(package, row)? == "DIY" {
            let Some(previous) = previous else { continue };
            RuleError::internal_if(!previous.is_object(), "invalid DIY squad slot")?;
            if text(previous, "charId").is_empty() {
                continue;
            }
            let request = json!({
                "diyChar": text(previous, "charId"),
                "origChessId": text(previous, "diyBackupChessId"),
                "skillIndex": previous.field_i64("skillIndex"),
                "currentEquip": text(previous, "currentEquip"),
            });
            let updated = match diy_slot(package, data, season, owned, chess_id, &request, Some(previous), true) {
                Ok(slot) => slot,
                Err(RuleError::BadRequest(_)) => clear_diy(previous, chess_id),
                Err(error) => return Err(error),
            };
            (updated, &mut diy_changed)
        } else {
            let cached = defaults.and_then(|slots| slots.get(chess_id))
                .filter(|_| !owned.contains_key(text(row, "charId")));
            let fixed = match (cached, previous) {
                (Some(default), None) => default.clone(),
                (Some(default), Some(old)) if old == default => continue,
                _ => fixed_slot(package, data, season, owned, chess_id, row, previous)?,
            };
            (fixed, &mut changed)
        };
        if previous != Some(&slot) {
            squad.insert(chess_id.clone(), slot);
            updates.push(chess_id.clone());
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
) -> RuleResult<(Vec<String>, Vec<String>)> {
    sync_inner(state, package, data, act_id, version, None)
}

pub(super) fn sync_account(
    state: &mut PlayerState,
    package: &Package,
    data: &Arc<AutoChessData>,
    act_id: &str,
    version: &str,
) -> RuleResult<(Vec<String>, Vec<String>)> {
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
) -> RuleResult<(Vec<String>, Vec<String>)> {
    let (season, mut squad) = context(state, data, act_id, version)?;
    let rows = season.field_object("charShopChessDatas");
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
) -> RuleResult {
    let index = request.field_i64("skillIndex").or_bad_request("invalid skillIndex")?;
    let equip = match request.get("currentEquip") {
        None | Some(Value::Null) => "",
        Some(Value::String(value)) => value,
        _ => return Err(RuleError::bad_request("invalid currentEquip")),
    };
    if slot.field_i64("type") == Some(BACK_UP) || !text(slot, "diyBackupChessId").is_empty() {
        if slot.field_i64("skillIndex") != Some(index) || text(slot, "currentEquip") != equip {
            return Err(RuleError::bad_request("backup deployment is fixed"));
        }
        // These values came from the validated original backup, not the
        // DIY destination's generic growth or the borrower's inventory.
        return Ok(());
    }
    RuleError::reject_if(
        !skill_allowed(package, season, chess_id, slot, index)
            || !equip_allowed(package, slot, equip, owned),
        "unavailable AutoChess skill or equipment",
    )?;
    slot["skillIndex"] = json!(index);
    slot["currentEquip"] = json!(equip);
    Ok(())
}

fn remove_diy_slot(state: &mut PlayerState, activity: &str, chess_id: &str) -> RuleResult {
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
) -> RuleResult<Value> {
    let (season, mut squad) = context(state, data, act_id, version)?;
    let owned = roster(state)?;
    refresh(package, data, season, &mut squad, &owned, None)?;
    let rows = season
        .field_object("charShopChessDatas").or_internal("missing AutoChess chess catalogue")?;
    match action {
        "setChessPoolDeploy" => {
            let requests = args.field_object("chessPool").or_bad_request("invalid chessPool")?;
            for (chess_id, request) in requests {
                let row = rows
                    .get(chess_id)
                    .filter(|row| row.field_bool("isHidden") != Some(true))
                    .or_bad_request("unknown chess slot")?;
                if chess_type(package, row)? == "DIY" && !squad.contains_key(chess_id) {
                    return Err(RuleError::bad_request("unassigned DIY slot"));
                }
                let slot = squad.get_mut(chess_id).or_bad_request("missing chess slot")?;
                deploy(package, season, &owned, chess_id, slot, request)?;
            }
        }
        "setChessPoolDiyChar" => {
            let requests = args.field_object("diyChessPool").or_bad_request("invalid diyChessPool")?;
            let allowed = season
                .field_object("diyChessDict").or_internal("missing DIY rarity catalogue")?;
            for (chess_id, request) in requests {
                let slot = diy_slot(package, data, season, &owned, chess_id, request, squad.get(chess_id), false)?;
                squad.insert(chess_id.clone(), slot);
            }
            let mut seen = BTreeSet::new();
            for (chess_id, slot) in &squad {
                if allowed.contains_key(chess_id)
                    && !text(slot, "charId").is_empty()
                    && !seen.insert((
                        rows.get(chess_id)
                            .and_then(|row| row.field_i64("chessLevel")),
                        text(slot, "charId"),
                    ))
                {
                    return Err(RuleError::bad_request("duplicate DIY character in tier"));
                }
            }
        }
        "removeChessPoolChar" => {
            let chess_id = text(args, "chessId");
            let row = rows.get(chess_id).or_bad_request("unknown chess slot")?;
            if chess_type(package, row)? == "DIY" {
                remove_diy_slot(state, act_id, chess_id)?;
                squad.remove(chess_id);
            } else if matches!(squad.get(chess_id).and_then(|slot| slot.field_i64("type")), Some(ASSIST | BACK_UP)) {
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
                }).or_bad_request("该棋位不提供助战")?;
            let candidate = &args["candidate"];
            let slot = &candidate["slot"];
            if uid.is_empty()
                || text(&slot["assistInfo"], "uid") != uid
                || text(candidate, "version") != version
                || text(candidate, "contentHash") != data.content_hash
                || slot.field_i64("type") != Some(ASSIST)
                || text(slot, "chessId") != chess_id
                || text(slot, "charId") != text(row, "charId")
                || text(slot, "tmplId") != text(row, "tmplId")
                || !skill_allowed(package, season, chess_id, slot, slot.field_i64("skillIndex").unwrap_or(-1))
                || !equip_allowed(package, slot, text(slot, "currentEquip"), &owned)
            {
                return Err(RuleError::bad_request("助战干员不可用"));
            }
            let occupied = squad.get(chess_id).and_then(|slot| slot.field_i64("type"));
            RuleError::reject_if(!matches!(occupied, Some(BACK_UP | ASSIST)), "已有干员的棋位不可借用助战")?;
            let borrow_count = season["constData"].field_i64("borrowCount")
                .and_then(|count| usize::try_from(count).ok()).or_internal("卫戍协议助战上限配置无效")?;
            if occupied != Some(ASSIST)
                && squad
                    .values()
                    .filter(|slot| slot.field_i64("type") == Some(ASSIST))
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
