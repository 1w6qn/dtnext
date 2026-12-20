use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use super::{Catalog, FAMILY, ID, number, required_text, text};
use crate::RuleError;
use crate::autochess::chess_pool::{
    Roster, cultivate_effect, definition, ordinal, profile, roster, skill_at_level,
    template_matches,
};

const PATH: &[&str] = &["activity", FAMILY, ID, "chessPool"];
const OWN: i64 = 0;
const BACKUP: i64 = 1;
const ASSIST: i64 = 2;
const DIY: i64 = 3;

type Cards = Map<String, Value>;

fn rows(catalog: &Catalog) -> Result<&Cards, RuleError> {
    catalog.activity["charShopChessDatas"]
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍协议棋子目录无效"))
}

fn kind(card: &Value) -> Option<i64> {
    card["type"].as_i64()
}

pub(super) fn character<'a>(catalog: &'a Catalog, card: &'a Value) -> Option<(&'a str, &'a str)> {
    let rows = &catalog.activity["charShopChessDatas"];
    let row = rows.get(text(card, "chessId"))?;
    let (id, template) = match kind(card)? {
        OWN | ASSIST => (text(row, "charId"), text(row, "tmplId")),
        BACKUP => (text(row, "backupCharId"), ""),
        DIY => (text(card, "diyChar"), ""),
        _ => return None,
    };
    (!id.is_empty()).then_some((id, template))
}

fn card(chess_id: &str, kind: i64) -> Value {
    json!({
        "chessId": chess_id, "type": kind, "diyChar": "", "diyOrigChessId": "",
        "potentialRank": 0, "cultivateEffect": "", "skillIndex": 0, "currentEquip": "",
        "skin": "", "assistInfo": null,
    })
}

fn battle_skill(package: &Package, catalog: &Catalog, slot: &Value, index: i64) -> bool {
    let Some((id, template)) = character(catalog, slot) else {
        return false;
    };
    let settings = &catalog.activity["charChessDataDict"][text(slot, "chessId")]["status"];
    let Some(phase) = ordinal(&settings["evolvePhase"], "PHASE_") else {
        return false;
    };
    skill_at_level(
        package,
        id,
        template,
        index,
        (phase, number(settings, "charLevel")),
    )
}

fn equip_available(
    package: &Package,
    id: &str,
    template: &str,
    profile: &Value,
    equip: &str,
) -> bool {
    if equip.is_empty() {
        return true;
    }
    let Some(row) = package.record(UNIEQUIP_TABLE, "EquipDict", equip) else {
        return false;
    };
    let module = &profile["equip"][equip];
    row.str("CharId") == Some(id)
        && template_matches(row.str("TmplId").unwrap_or_default(), template, id)
        && module["locked"].as_i64() == Some(0)
        && number(module, "level") > 0
}

fn populate_player_card(
    package: &Package,
    catalog: &Catalog,
    slot: &mut Value,
    operator: &Value,
    previous: Option<&Value>,
) -> Result<(), RuleError> {
    let (id, template) =
        character(catalog, slot).ok_or_else(|| RuleError::internal("卫戍协议棋子缺少干员定义"))?;
    let current = profile(operator, template)
        .ok_or_else(|| RuleError::internal("卫戍协议棋子缺少干员配置"))?;
    let row = &catalog.activity["charShopChessDatas"][text(slot, "chessId")];
    let skill = previous
        .and_then(|old| old["skillIndex"].as_i64())
        .filter(|index| battle_skill(package, catalog, slot, *index))
        .unwrap_or_else(|| number(row, "defaultSkillIndex"));
    let equip = previous
        .map(|old| text(old, "currentEquip"))
        .filter(|equip| equip_available(package, id, template, current, equip))
        .unwrap_or_else(|| text(row, "defaultUniEquipId"));
    let equip = if equip_available(package, id, template, current, equip) {
        equip
    } else {
        ""
    };
    let equip = Value::from(equip);
    slot["skillIndex"] = json!(skill);
    slot["currentEquip"] = equip;
    slot["potentialRank"] = json!(number(operator, "potentialRank").clamp(0, 5));
    slot["cultivateEffect"] = json!(cultivate_effect(
        &catalog.activity["cultivateEffectList"],
        operator
    )?);
    slot["skin"] = json!(
        current["skinId"]
            .as_str()
            .unwrap_or_else(|| text(current, "skin"))
    );
    Ok(())
}

fn populate_backup(slot: &mut Value, row: &Value) {
    slot["skillIndex"] = row["backupCharSkillIndex"].clone();
    slot["currentEquip"] = json!(text(row, "backupCharUniEquipId"));
    slot["potentialRank"] = row["backupCharPotRank"].clone();
}

fn normal_card(
    package: &Package,
    catalog: &Catalog,
    owned: &Roster,
    chess_id: &str,
    row: &Value,
    previous: Option<&Value>,
) -> Result<Value, RuleError> {
    if let Some(operator) = owned
        .get(text(row, "charId"))
        .filter(|operator| profile(operator, text(row, "tmplId")).is_some())
    {
        let mut slot = card(chess_id, OWN);
        let previous = previous.filter(|old| kind(old) == Some(OWN));
        populate_player_card(package, catalog, &mut slot, operator, previous)?;
        return Ok(slot);
    }
    if let Some(previous) = previous.filter(|old| {
        row["canBeRented"] == true
            && kind(old) == Some(ASSIST)
            && !text(&old["assistInfo"], "uid").is_empty()
    }) {
        return Ok(previous.clone());
    }
    let mut slot = card(chess_id, BACKUP);
    populate_backup(&mut slot, row);
    Ok(slot)
}

fn diy_card(
    package: &Package,
    catalog: &Catalog,
    owned: &Roster,
    chess_id: &str,
    id: &str,
    origin: &str,
    previous: Option<&Value>,
) -> Result<Value, RuleError> {
    let rarity = &catalog.activity["diyChessSlotDataDict"][chess_id]["charRarity"];
    let required_rarity = ordinal(rarity, "TIER_")
        .map(|value| if rarity.is_string() { value - 1 } else { value })
        .ok_or_else(|| RuleError::bad_request("卫戍协议甄选棋位无效"))?;
    let rows = rows(catalog)?;
    let row = &rows[chess_id];
    if id.is_empty() || rows.values().any(|row| text(row, "charId") == id) {
        return Err(RuleError::bad_request("该干员不能加入甄选编队"));
    }
    let mut slot = card(chess_id, DIY);
    slot["diyChar"] = json!(id);
    slot["diyOrigChessId"] = json!(origin);
    if origin.is_empty() {
        let operator = owned.get(id).ok_or_else(|| RuleError::bad_request("未拥有甄选干员"))?;
        if definition(package, id, "").and_then(|row| row.i64("Rarity")) != Some(required_rarity) {
            return Err(RuleError::bad_request("卫戍协议甄选干员星级不符"));
        }
        populate_player_card(package, catalog, &mut slot, operator, previous)?;
    } else {
        let backup = rows
            .get(origin)
            .filter(|origin_row| {
                text(origin_row, "backupCharId") == id
                    && number(origin_row, "chessLevel") == number(row, "chessLevel")
            })
            .ok_or_else(|| RuleError::bad_request("卫戍协议甄选原型棋位无效"))?;
        populate_backup(&mut slot, backup);
    }
    Ok(slot)
}

fn saved_cards(state: &mut PlayerState) -> Cards {
    match state.get(PATH) {
        Some(Value::Object(cards)) => cards,
        _ => Cards::new(),
    }
}

fn save_cards(state: &mut PlayerState, previous: &Cards, current: Cards) -> Result<(), RuleError> {
    for id in previous.keys().filter(|id| !current.contains_key(*id)) {
        state.remove_value_with_delta(&["activity", FAMILY, ID, "chessPool", id])?;
    }
    state.set_value(PATH, Value::Object(current))?;
    Ok(())
}

fn reconciled(
    package: &Package,
    catalog: &Catalog,
    owned: &Roster,
    previous: &Cards,
) -> Result<Cards, RuleError> {
    let mut cards = Cards::new();
    for (chess_id, row) in rows(catalog)? {
        let old = previous.get(chess_id);
        let slot = if row["isDiyChessSlot"] == true {
            let Some(old) = old.filter(|slot| kind(slot) == Some(DIY)) else {
                continue;
            };
            match diy_card(
                package,
                catalog,
                owned,
                chess_id,
                text(old, "diyChar"),
                text(old, "diyOrigChessId"),
                Some(old),
            ) {
                Ok(slot) => slot,
                Err(RuleError::BadRequest(_)) => continue,
                Err(error) => return Err(error),
            }
        } else {
            normal_card(package, catalog, owned, chess_id, row, old)?
        };
        cards.insert(chess_id.clone(), slot);
    }
    Ok(cards)
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    catalog: &Catalog,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let previous = saved_cards(state);
    let owned = roster(state)?;
    let cards = reconciled(package, catalog, &owned, &previous)?;
    let mut changed = Vec::new();
    let mut diy_changed = Vec::new();
    for (id, row) in rows(catalog)? {
        if cards.get(id) != previous.get(id) {
            if row["isDiyChessSlot"] == true {
                diy_changed.push(id.clone());
            } else {
                changed.push(id.clone());
            }
        }
    }
    save_cards(state, &previous, cards)?;
    Ok((changed, diy_changed))
}

fn nullable_text<'a>(request: &'a Value, key: &str) -> Result<&'a str, RuleError> {
    match request.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(value)) => Ok(value),
        _ => Err(RuleError::bad_request(format!("卫戍协议 {key} 无效"))),
    }
}

fn deploy(
    package: &Package,
    catalog: &Catalog,
    owned: &Roster,
    slot: &mut Value,
    request: &Value,
) -> Result<(), RuleError> {
    let index = request["skillIndex"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("卫戍协议技能无效"))?;
    let equip = nullable_text(request, "currentEquip")?;
    if matches!(kind(slot), Some(BACKUP | ASSIST)) || !text(slot, "diyOrigChessId").is_empty() {
        if slot["skillIndex"].as_i64() != Some(index) || text(slot, "currentEquip") != equip {
            return Err(RuleError::bad_request("该棋子使用固定的技能与模组"));
        }
        return Ok(());
    }
    let (id, template) = character(catalog, slot).ok_or_else(|| RuleError::bad_request("卫戍协议棋子无效"))?;
    let current = owned
        .get(id)
        .and_then(|operator| profile(operator, template))
        .ok_or_else(|| RuleError::bad_request("未拥有卫戍协议干员"))?;
    if !battle_skill(package, catalog, slot, index)
        || !equip_available(package, id, template, current, equip)
    {
        return Err(RuleError::bad_request("卫戍协议技能或模组不可用"));
    }
    slot["skillIndex"] = json!(index);
    slot["currentEquip"] = json!(equip);
    Ok(())
}

pub(super) fn execute(
    state: &mut PlayerState,
    package: &Package,
    catalog: &Catalog,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let previous = saved_cards(state);
    let owned = roster(state)?;
    let mut cards = reconciled(package, catalog, &owned, &previous)?;
    let rows = rows(catalog)?;
    match action {
        "setChessPoolDeploy" => {
            let requests = args["chessPool"]
                .as_object()
                .ok_or_else(|| RuleError::bad_request("卫戍协议棋池配置无效"))?;
            for (id, request) in requests {
                let slot = cards
                    .get_mut(id)
                    .ok_or_else(|| RuleError::bad_request("卫戍协议棋位未设置"))?;
                deploy(package, catalog, &owned, slot, request)?;
            }
        }
        "setChessPoolDiyChar" => {
            let requests = args["diyChessPool"]
                .as_object()
                .ok_or_else(|| RuleError::bad_request("卫戍协议甄选配置无效"))?;
            for (id, request) in requests {
                let mut slot = diy_card(
                    package,
                    catalog,
                    &owned,
                    id,
                    required_text(request, "diyChar")?,
                    nullable_text(request, "origChessId")?,
                    None,
                )?;
                deploy(package, catalog, &owned, &mut slot, request)?;
                cards.insert(id.clone(), slot);
            }
            let mut seen = BTreeSet::new();
            for (id, slot) in &cards {
                if kind(slot) == Some(DIY)
                    && !seen.insert((number(&rows[id], "chessLevel"), text(slot, "diyChar")))
                {
                    return Err(RuleError::bad_request("同阶甄选干员重复"));
                }
            }
        }
        "removeChessPoolChar" => {
            let id = required_text(args, "chessId")?;
            match cards.get(id).and_then(kind) {
                Some(DIY) => {
                    cards.remove(id);
                }
                Some(ASSIST) => {
                    let slot = normal_card(package, catalog, &owned, id, &rows[id], None)?;
                    cards.insert(id.to_owned(), slot);
                }
                _ => return Err(RuleError::bad_request("该棋位没有可移除的干员")),
            }
        }
        "setChessPoolAssist" => {
            let id = required_text(args, "assistChessId")?;
            let uid = required_text(args, "assistUid")?;
            let slot = &args["assistSlot"];
            let occupied = cards.get(id).and_then(kind);
            if rows.get(id).is_none_or(|row| row["canBeRented"] != true)
                || !matches!(occupied, Some(BACKUP | ASSIST))
                || kind(slot) != Some(ASSIST)
                || text(slot, "chessId") != id
                || text(&slot["assistInfo"], "uid") != uid
                || !battle_skill(package, catalog, slot, number(slot, "skillIndex"))
            {
                return Err(RuleError::bad_request("该棋位无法使用所选助战"));
            }
            let limit = usize::try_from(number(catalog.constants(), "borrowCount"))
                .map_err(|_| RuleError::internal("卫戍协议助战上限无效"))?;
            if occupied != Some(ASSIST)
                && cards
                    .values()
                    .filter(|slot| kind(slot) == Some(ASSIST))
                    .count()
                    >= limit
            {
                return Err(RuleError::bad_request("卫戍协议助战已达上限"));
            }
            cards.insert(id.to_owned(), slot.clone());
        }
        _ => return Err(RuleError::bad_request("卫戍协议棋池命令无效")),
    }
    save_cards(state, &previous, cards)?;
    Ok(json!({}))
}

fn operator_rank(operator: &Value) -> i64 {
    let potential = number(operator, "potentialRank").clamp(0, 5);
    let phase = number(operator, "evolvePhase").clamp(0, 2);
    let level = number(operator, "level").clamp(0, 99);
    (potential * 3 + phase) * 100 + level
}

pub(super) fn assist_candidate(
    state: &mut PlayerState,
    package: &Package,
    catalog: &Catalog,
    uid: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let rows = rows(catalog)?;
    let chess_id = text(args, "assistChessId");
    let query = text(args, "charId");
    let (chess_id, row) = if chess_id.is_empty() {
        let Some((chess_id, row)) = rows.iter().find(|(_, row)| {
            row["canBeRented"] == true
                && (text(row, "charId") == query || text(row, "tmplId") == query)
        }) else {
            return Ok(Value::Null);
        };
        (chess_id.as_str(), row)
    } else {
        let row = rows
            .get(chess_id)
            .filter(|row| row["canBeRented"] == true)
            .ok_or_else(|| RuleError::bad_request("该棋位无法借用助战"))?;
        (chess_id, row)
    };
    let social = crate::social_profile::social_profile(state, uid);
    let id = text(row, "charId");
    let template = text(row, "tmplId");
    let Some(assists) = social["assistCharList"].as_array() else {
        return Ok(Value::Null);
    };
    let Some((assist_index, operator)) = assists
        .iter()
        .enumerate()
        .filter(|(_, operator)| {
            text(operator, "charId") == id
                && template_matches(text(operator, "currentTmpl"), template, id)
        })
        .max_by_key(|(_, operator)| operator_rank(operator))
    else {
        return Ok(Value::Null);
    };
    let current = profile(operator, template).ok_or_else(|| RuleError::bad_request("助战干员配置无效"))?;
    let mut slot = card(chess_id, ASSIST);
    populate_player_card(package, catalog, &mut slot, operator, Some(current))?;
    let equip = current["currentEquip"]
        .as_str()
        .unwrap_or_else(|| text(operator, "currentEquip"));
    slot["currentEquip"] = json!(if equip_available(package, id, template, current, equip) {
        equip
    } else {
        ""
    });
    slot["assistInfo"] = json!({
        "uid": uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"], "alias": "",
    });
    let entry = json!({
        "uid": uid, "nickName": social["nickName"], "nickNumber": social["nickNumber"],
        "serverName": social["serverName"], "level": social["level"], "avatar": social["avatar"],
        "lastOnlineTime": social["lastOnlineTime"], "recentVisited": false,
        "assistSlotIndex": assist_index, "assistCharList": assists,
    });
    Ok(json!({"entry": entry, "slot": slot, "rank": operator_rank(operator)}))
}
