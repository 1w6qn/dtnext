use super::*;

// The native list recycles rows by lender UID, even across character queries.
const SYSTEM_ASSIST_UID_PREFIX: &str = "dtnext-system-assist:";

const SYSTEM_ASSIST_NAME: &str = "系统助战";

pub fn system_assist_chess_id(uid: &str) -> Option<&str> {
    uid.strip_prefix(SYSTEM_ASSIST_UID_PREFIX).filter(|id| !id.is_empty())
}

fn assist_available(package: &Package, row: &Value) -> bool {
    row["isHidden"] != true && matches!(chess_type(package, row), Ok("NORMAL"))
}

pub(super) fn assist_row<'a>(package: &Package, rows: &'a Squad, chess_id: &str) -> RuleResult<&'a Value> {
    rows.get(chess_id).filter(|row| assist_available(package, row)).or_bad_request("该棋位不提供助战")
}

fn matches_query(query: &str, char_id: &str, template: &str) -> bool {
    !query.is_empty() && (query == char_id || query == template)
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
    let eligible = |row: &Value| !text(row, "charId").is_empty() && assist_available(package, row);
    let found = if chess_id.is_empty() {
        rows.iter().find(|(_, row)| {
            matches_query(query, text(row, "charId"), text(row, "tmplId"))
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
    let Some((phase, level)) = chess_growth(status) else { return Ok(Value::Null) };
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
    let default = row.field_i64("defaultSkillIndex").unwrap_or(0);
    let Some(skill) = std::iter::once(default)
        .chain((0..skills.len()).map(|index| index as i64))
        .find(|&skill| skill_at_level(package, char_id, template, skill, (phase, level)))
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
    let social = json!({
        "nickName":SYSTEM_ASSIST_NAME, "nickNumber":"", "serverName":"", "level":1, "avatar":null,
        "lastOnlineTime":0, "secretary":char_id, "secretarySkinId":skin, "secretarySkinSp":false,
    });
    let assist = Assist { uid: &lender_uid, social: &social, unit: &unit };
    let mut entry = assist.season_entry();
    entry["aliasName"] = json!("");
    for field in ["isFriend", "canRequestFriend", "isStarFriend"] {
        entry[field] = Value::Bool(false);
    }
    let mut candidate = assist.snapshot(package, data, season, version, id, row)?;
    candidate["entry"] = entry;
    Ok(candidate)
}

pub(in crate::multiplayer) struct Assist<'a> {
    pub uid: &'a str,
    pub social: &'a Value,
    pub unit: &'a Value,
}

impl Assist<'_> {
    pub fn entry(&self, index: usize, units: &[Value]) -> Value {
        let social = self.social;
        json!({
            "uid": self.uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"],
            "serverName": social["serverName"], "level": social["level"], "avatar": social["avatar"],
            "lastOnlineTime": social["lastOnlineTime"], "recentVisited": false,
            "assistSlotIndex": index, "assistCharList": units,
        })
    }

    fn season_entry(&self) -> Value {
        let mut entry = self.entry(0, std::slice::from_ref(self.unit));
        for field in ["secretary", "secretarySkinId", "secretarySkinSp"] {
            entry[field] = self.social[field].clone();
        }
        entry
    }

    pub fn populate(&self, package: &Package, effects: &Value, slot: &mut Value) -> RuleResult {
        let Self { uid, social, unit } = *self;
        let template = text(unit, "currentTmpl");
        let current = profile(unit, template).or_bad_request("助战干员配置无效")?;
        populate_profile(slot, effects, unit, current, unit["potentialRank"].i64_or_zero().clamp(0, 5))?;
        slot["skillIndex"] = current["skillIndex"].clone();
        // 模板中显式的 null 表示未装备，不能沿用基础职业的模组。
        let equip = current.get("currentEquip").or_else(|| unit.get("currentEquip"))
            .and_then(Value::as_str).unwrap_or_default();
        let modules = current.get("equip").or_else(|| current.get("equips"));
        if !equip.is_empty() && modules.and_then(|items| items.get(equip)).is_some_and(unlocked)
            && equip_matches(package, text(unit, "charId"), template, equip)
        {
            slot["currentEquip"] = json!(equip);
        }
        slot["assistInfo"] = json!({
            "uid": uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"], "alias": "",
        });
        Ok(())
    }

    pub(super) fn snapshot(
        &self, package: &Package, data: &AutoChessData, season: &Value, version: &str,
        chess_id: &str, row: &Value,
    ) -> RuleResult<Value> {
        let mut slot = slot_value(None, chess_id, ASSIST, text(row, "charId"), text(row, "tmplId"));
        self.populate(package, &data.shared["cultivateEffectList"], &mut slot)?;
        let allowed = |index| skill_allowed(package, season, chess_id, &slot, index);
        if !slot.field_i64("skillIndex").is_some_and(allowed) {
            let default = row["defaultSkillIndex"].i64_or_zero();
            RuleError::internal_if(!allowed(default), "卫戍协议助战技能配置无效")?;
            slot["skillIndex"] = json!(default);
        }
        Ok(json!({"version": version, "contentHash": data.content_hash, "slot": slot}))
    }
}

pub(in crate::multiplayer) fn assist_matches(row: &Value, unit: &Value) -> bool {
    let char_id = text(row, "charId");
    text(unit, "charId") == char_id
        && template_matches(text(row, "tmplId"), text(unit, "currentTmpl"), char_id)
}

pub(in crate::multiplayer) fn check_borrow_limit(
    squad: &Squad, occupied: Option<i64>, limit: usize,
) -> RuleResult {
    let borrowed = || squad.values().filter(|slot| slot["type"] == ASSIST).count();
    RuleError::reject_if(occupied != Some(ASSIST) && borrowed() >= limit, "卫戍协议助战已达上限")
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
        Some(assist_row(package, rows, chess_id)?)
    };
    let social = crate::social_profile::social_profile_with_package(state, uid, Some(package));
    let units = some_or!(social["assistCharList"].as_array(), return Ok(Value::Null));
    for unit in units {
        let char_id = text(unit, "charId");
        if char_id.is_empty() {
            continue;
        }
        let assist = Assist { uid, social: &social, unit };
        let Some(row) = target else {
            if matches_query(query, char_id, text(unit, "currentTmpl"))
                && rows.values().any(|row| assist_matches(row, unit) && assist_available(package, row))
            {
                return Ok(json!({"entry":assist.season_entry()}));
            }
            continue;
        };
        if assist_matches(row, unit) {
            return assist.snapshot(package, data, season, version, chess_id, row);
        }
    }
    Ok(Value::Null)
}
