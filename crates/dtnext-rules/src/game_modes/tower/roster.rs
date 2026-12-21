use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::character::{CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::{
    advance_recruit_mission, at_i64, at_str, detail_const, ensure_period,
    read_tower, require_state, store_tower, tower_seed, Rng, TowerSlot, ASSIST_USED,
    CHARACTER_TABLE, CHARS_CONTAINER, EQUIP_DICT, TACTICAL_KEYS, UNIEQUIP_TABLE,
};
use crate::{ext::ext_set, RuleError};

// 3★ 预备与 5★ 特派使用内容包中的对应角色，卫戍协议的同名角色有独立 ID。
const RESERVE_OPERATORS: [&str; 5] = [
    "char_504_rguard",
    "char_514_rdfend",
    "char_507_rsnipe",
    "char_506_rmedic",
    "char_505_rcast",
];
const ELITE_OPERATORS: [&str; 5] = [
    "char_513_apionr",
    "char_508_aguard",
    "char_511_asnipe",
    "char_510_amedic",
    "char_509_acast",
];

pub fn init_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    slots: &[TowerSlot],
    assist: &Value,
    resolved_assists: &[Value],
    now: i64,
) -> Result<bool, RuleError> {
    let mut root = read_tower(state);
    ensure_period(state, package, &mut root, now)?;
    require_state(&root, "INIT_CARD")?;
    let assists = match assist {
        Value::Null => &[][..],
        Value::Array(list) => list.as_slice(),
        _ => return Err(RuleError::bad_request("assist 必须是数组")),
    };
    let detail = detail_const(package);
    if assists.len() > detail.assist_limit as usize || assists.len() != resolved_assists.len() {
        return Err(RuleError::bad_request("保全派驻助战数量无效"));
    }
    if slots.len() + assists.len() != detail.init_char_count as usize {
        return Err(RuleError::bad_request(format!(
            "保全派驻初始编队须包含 {} 名干员",
            detail.init_char_count
        )));
    }
    let chars = state.get(&["troop", "chars"]).unwrap_or(Value::Null);
    let mut seen = BTreeSet::new();
    let mut squad = Vec::with_capacity(slots.len());
    let mut cards = Map::new();
    for slot in slots {
        let relation = slot.char_inst_id.to_string();
        let char = chars
            .get(&relation)
            .ok_or_else(|| RuleError::bad_request(format!("未知干员实例：{relation}")))?;
        let char_id = at_str(char, "charId");
        if char_id.is_empty() || !seen.insert(char_id) {
            return Err(RuleError::bad_request("保全派驻编队包含无效或重复干员"));
        }
        let id = cards.len() + 1;
        let mut card = char_card_from(char, id, "CHAR", &relation);
        let mut memory = json!({
            "charInstId": slot.char_inst_id,
            "skillIndex": slot.skill_index
                .or_else(|| char["defaultSkillIndex"].as_i64())
                .unwrap_or(0),
            "currentEquip": slot.current_equip,
        });
        if let Some(template) = slot.current_tmpl.as_deref().filter(|id| !id.is_empty()) {
            let templates = slot
                .tmpl
                .as_ref()
                .and_then(Value::as_object)
                .filter(|map| map.contains_key(template))
                .ok_or_else(|| RuleError::bad_request("保全派驻所选形态缺少编队技能和模组"))?;
            let mut patch_memory = Map::new();
            for (form, selection) in templates {
                let profile = card["tmpl"]
                    .get_mut(form)
                    .filter(|profile| profile.is_object())
                    .ok_or_else(|| RuleError::bad_request("保全派驻所选干员形态未解锁"))?;
                let skill = selection["skillIndex"].as_i64();
                let equip = selection["currentEquip"].as_str();
                select_skill_equip(package, profile, char_id, form, skill, equip)?;
                patch_memory.insert(
                    form.clone(),
                    json!({
                        "skillIndex": profile["defaultSkillIndex"],
                        "currentEquip": profile["currentEquip"],
                    }),
                );
            }
            card["currentTmpl"] = json!(template);
            memory["currentTmpl"] = json!(template);
            memory["tmpl"] = Value::Object(patch_memory);
        } else {
            card.as_object_mut()
                .expect("card object")
                .remove("currentTmpl");
            select_skill_equip(
                package,
                &mut card,
                char_id,
                char_id,
                slot.skill_index,
                slot.current_equip.as_deref(),
            )?;
        }
        squad.push(memory);
        cards.insert(id.to_string(), card);
    }
    for (request, char) in assists.iter().zip(resolved_assists) {
        let uid = at_str(request, "uid");
        let char_id = at_str(request, "charId");
        let template = at_str(request, "templateId");
        if uid.is_empty()
            || uid != at_str(char, "uid")
            || char_id.is_empty()
            || char_id != at_str(char, "charId")
            || template != at_str(char, "templateId")
            || !seen.insert(char_id)
        {
            return Err(RuleError::bad_request("保全派驻助战干员无效或重复"));
        }
        let id = cards.len() + 1;
        let mut card = char_card_from(char, id, "ASSIST", uid);
        if !template.is_empty() {
            card["currentTmpl"] = json!(template);
        }
        cards.insert(id.to_string(), card);
    }
    root["current"]["status"]["state"] = json!("STANDBY");
    root["outer"]["squad"] = Value::Array(squad);
    root["current"]["cards"] = Value::Object(cards);
    ext_set(state, &["tower", ASSIST_USED], json!(!assists.is_empty()))?;
    store_tower(state, root)?;
    Ok(true)
}

fn select_skill_equip(
    package: Option<&Package>,
    profile: &mut Value,
    char_id: &str,
    template: &str,
    skill: Option<i64>,
    equip: Option<&str>,
) -> Result<(), RuleError> {
    if let Some(index) = skill {
        let skills = profile["skills"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let valid = if skills.is_empty() {
            matches!(index, -1 | 0)
        } else {
            usize::try_from(index)
                .ok()
                .and_then(|index| skills.get(index))
                .is_some_and(|row| {
                    row["unlock"].as_bool() != Some(false) && row["unlock"].as_i64() != Some(0)
                })
        };
        if !valid {
            return Err(RuleError::bad_request("保全派驻所选技能未解锁"));
        }
        profile["defaultSkillIndex"] = json!(index);
    }
    let equip = equip.filter(|id| !id.is_empty());
    if let Some(id) = equip {
        let equipped = package
            .and_then(|pkg| pkg.record(UNIEQUIP_TABLE, EQUIP_DICT, id))
            .filter(|row| {
                row.str("CharId") == Some(char_id)
                    && row
                        .str("TmplId")
                        .filter(|id| !id.is_empty())
                        .unwrap_or(char_id)
                        == template
            })
            .is_some_and(|row| {
                row.i64("Type").unwrap_or(0) == 0
                    || profile["equip"].get(id).is_some_and(|entry| {
                        entry["locked"].as_bool() == Some(false)
                            || entry["locked"].as_i64() == Some(0)
                    })
            });
        if !equipped {
            return Err(RuleError::bad_request(
                "保全派驻所选模组未解锁或与干员形态不符",
            ));
        }
    }
    profile["currentEquip"] = json!(equip);
    Ok(())
}

fn char_card_from(char: &Value, inst_id: usize, kind: &str, relation: &str) -> Value {
    let mut card = json!({
        "charId": char["charId"],
        "type": kind,
        "instId": inst_id,
        "relation": relation,
        "evolvePhase": at_i64(char, "evolvePhase"),
        "level": at_i64(char, "level"),
        "favorPoint": char["favorPoint"].as_f64().unwrap_or_default() as i64,
        "potentialRank": at_i64(char, "potentialRank"),
        "mainSkillLvl": at_i64(char, "mainSkillLvl"),
        "defaultSkillIndex": at_i64(char, "defaultSkillIndex"),
        "skin": at_str(char, "skin"),
        "skills": char["skills"].as_array().cloned().unwrap_or_default(),
        "equip": char["equip"].as_object().cloned().unwrap_or_default(),
        "currentEquip": char["currentEquip"],
    });
    for key in ["currentTmpl", "tmpl", "voiceLan", "master"] {
        if let Some(value) = char.get(key) {
            card[key] = value.clone();
        }
    }
    card
}

pub(super) fn refresh_owned_cards(state: &mut PlayerState, current: &mut Value) {
    let chars = state.get(&["troop", "chars"]).unwrap_or(Value::Null);
    let Some(cards) = current["cards"].as_object_mut() else {
        return;
    };
    for (id, card) in cards {
        if at_str(card, "type") != "CHAR" {
            continue;
        }
        let relation = at_str(card, "relation");
        let (Some(char), Ok(inst_id)) = (chars.get(relation), id.parse::<usize>()) else {
            continue;
        };
        let mut refreshed = char_card_from(char, inst_id, "CHAR", relation);
        for key in ["defaultSkillIndex", "currentEquip", "currentTmpl"] {
            refreshed[key] = card[key].clone();
        }
        if let Some(templates) = card["tmpl"].as_object() {
            for (template, saved) in templates {
                if let Some(updated) = refreshed["tmpl"].get_mut(template) {
                    updated["defaultSkillIndex"] = saved["defaultSkillIndex"].clone();
                    updated["currentEquip"] = saved["currentEquip"].clone();
                }
            }
        }
        *card = refreshed;
    }
}

pub(super) fn begin_halftime(
    state: &mut PlayerState,
    package: Option<&Package>,
    current: &mut Value,
    seed: u64,
) {
    let candidate = build_recruit_candidate(state, package, current, seed);
    current["halftime"] = json!({
        "count": detail_const(package).recruit_times,
        "candidate": candidate,
        "canGiveUp": true,
    });
}

pub(super) fn repair_halftime(
    state: &mut PlayerState,
    package: Option<&Package>,
    current: &mut Value,
) {
    let status = &current["status"];
    let rounds = at_i64(&current["halftime"], "count");
    if at_str(status, "state") != "RECRUIT" || rounds <= 0 {
        return;
    }
    let grouped = current["halftime"]["candidate"]
        .as_array()
        .is_some_and(|candidates| {
            !candidates.is_empty()
                && candidates.iter().all(|candidate| {
                    !at_str(candidate, "groupId").is_empty()
                        && candidate["cards"]
                            .as_array()
                            .is_some_and(|cards| !cards.is_empty())
                })
        });
    if !grouped {
        let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
        let tag = format!(
            "{}:{}:{}",
            at_str(status, "tower"),
            at_i64(status, "coord"),
            rounds
        );
        let seed = tower_seed(&uid, 0, at_i64(status, "start"), &tag);
        current["halftime"]["candidate"] = build_recruit_candidate(state, package, current, seed);
    }
    current["halftime"]["canGiveUp"] = json!(true);
}

pub fn recruit(
    state: &mut PlayerState,
    package: Option<&Package>,
    group_id: &str,
    char_id: &str,
    give_up: bool,
    now: i64,
    seed: u64,
) -> Result<(), RuleError> {
    let mut root = read_tower(state);
    let season = ensure_period(state, package, &mut root, now)?;
    require_state(&root, "RECRUIT")?;
    let current = &mut root["current"];
    repair_halftime(state, package, current);
    let rounds = at_i64(&current["halftime"], "count");
    if rounds <= 0 {
        return Err(RuleError::bad_request("当前没有保全派驻增调轮次"));
    }
    let mut profession = None;
    if !give_up {
        let mut card = current["halftime"]["candidate"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|candidate| at_str(candidate, "groupId") == group_id)
            .and_then(|candidate| candidate["cards"].as_array())
            .and_then(|cards| cards.iter().find(|card| at_str(card, "charId") == char_id))
            .cloned()
            .ok_or_else(|| RuleError::bad_request("干员不在本轮保全派驻候选中"))?;
        let cards = current["cards"]
            .as_object_mut()
            .ok_or_else(|| RuleError::bad_request("保全派驻对局缺少卡组"))?;
        let next = cards
            .keys()
            .filter_map(|id| id.parse::<usize>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        profession = card_profession(package, &card);
        card["instId"] = json!(next);
        cards.insert(next.to_string(), card);
    } else if current["halftime"]["canGiveUp"].as_bool() != Some(true) {
        return Err(RuleError::bad_request("本轮保全派驻增调不可放弃"));
    }
    if rounds == 1 {
        current["status"]["state"] = json!("STANDBY");
        current["halftime"] = super::empty_halftime();
    } else {
        let candidate = build_recruit_candidate(state, package, current, seed);
        current["halftime"]["candidate"] = candidate;
        current["halftime"]["count"] = json!(rounds - 1);
    }
    if let (Some(season), Some(profession)) = (season, profession.as_deref()) {
        advance_recruit_mission(&season, &mut root["season"], profession);
    }
    store_tower(state, root)?;
    Ok(())
}

pub(super) fn card_profession(package: Option<&Package>, card: &Value) -> Option<String> {
    let package = package?;
    let patch = card["currentTmpl"]
        .as_str()
        .and_then(|template| package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template));
    let role = if let Some(record) = patch {
        dtnext_rules_core::character::profession_from_mask(package, record.i64("Profession")?)?.to_owned()
    } else {
        dtnext_rules_core::character::char_profession(package, at_str(card, "charId"))?
    };
    TACTICAL_KEYS.contains(&role.as_str()).then_some(role)
}

#[derive(Clone)]
struct Candidate {
    card: Value,
    profession: String,
    family: String,
}

fn build_recruit_candidate(
    state: &mut PlayerState,
    package: Option<&Package>,
    current: &Value,
    seed: u64,
) -> Value {
    let used: BTreeSet<_> = current["cards"]
        .as_object()
        .into_iter()
        .flat_map(|cards| cards.values())
        .filter(|card| at_str(card, "type") != "NPC")
        .map(|card| at_str(card, "charId"))
        .collect();
    let chars = state.get(&["troop", "chars"]).unwrap_or(Value::Null);
    let mut owned: Vec<_> = chars
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(inst, char)| inst.parse::<i64>().ok().map(|id| (id, inst, char)))
        .collect();
    owned.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let mut seen = BTreeSet::new();
    let mut pool: Vec<_> = owned
        .into_iter()
        .filter_map(|(_, inst, char)| {
            let id = at_str(char, "charId");
            if id.is_empty() || used.contains(id) || !seen.insert(id) {
                return None;
            }
            candidate(package, char_card_from(char, 0, "CHAR", inst))
        })
        .collect();
    let optimize = at_str(&current["status"], "strategy") == "OPTIMIZE";
    let reserves = RESERVE_OPERATORS
        .iter()
        .filter_map(|id| npc_card(package, id))
        .filter_map(|card| candidate(package, card))
        .collect::<Vec<_>>();
    let mut rng = Rng::new(seed);
    if !optimize && pool.len() >= 4 {
        pool.extend(
            ELITE_OPERATORS
                .iter()
                .filter_map(|id| npc_card(package, id))
                .filter_map(|card| candidate(package, card)),
        );
        pool.extend(reserves.iter().cloned());
    }
    shuffle(&mut pool, &mut rng);
    if optimize {
        pool.sort_by_key(|candidate| std::cmp::Reverse(at_i64(&candidate.card, "evolvePhase")));
    }
    let mut reserves = reserves;
    shuffle(&mut reserves, &mut rng);
    let mut professions = BTreeSet::new();
    let mut families = BTreeSet::new();
    let choices = pool
        .into_iter()
        .chain(reserves)
        .filter(|candidate| {
            if professions.contains(&candidate.profession) || families.contains(&candidate.family) {
                return false;
            }
            professions.insert(candidate.profession.clone());
            families.insert(candidate.family.clone());
            true
        })
        .take(detail_const(package).recruit_choice as usize)
        .map(|candidate| candidate_group(candidate.card))
        .collect();
    Value::Array(choices)
}

fn candidate_group(card: Value) -> Value {
    json!({
        "groupId": card["charId"],
        "type": card["type"],
        "cards": [card],
    })
}

fn shuffle<T>(pool: &mut [T], rng: &mut Rng) {
    for index in (1..pool.len()).rev() {
        pool.swap(index, rng.below(index + 1));
    }
}

fn candidate(package: Option<&Package>, card: Value) -> Option<Candidate> {
    let profession = card_profession(package, &card)?;
    let char_id = at_str(&card, "charId");
    // SpCharGroups 仅以本体为键，异格也要反查到同一组；仅在本轮候选内去重。
    let family = package
        .and_then(|pkg| crate::progression::favor::family(pkg, char_id))
        .and_then(|members| members.first().cloned())
        .unwrap_or_else(|| char_id.to_owned());
    Some(Candidate {
        card,
        profession,
        family,
    })
}

fn npc_card(package: Option<&Package>, char_id: &str) -> Option<Value> {
    let character = package?.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let phases = character.list("Phases")?;
    let phase = phases.len().checked_sub(1)?;
    let level = phases.table(phase)?.i64("MaxLevel")?;
    let skills = character
        .list("Skills")
        .map(|skills| {
            (0..skills.len())
                .filter_map(|i| skills.table(i)?.str("SkillId"))
                .map(|skill| json!({ "skillId": skill, "unlock": true, "specializeLevel": 0 }))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let skill_index = if skills.is_empty() { -1 } else { 0 };
    let char = json!({
        "charId": char_id,
        "evolvePhase": phase,
        "level": level,
        "favorPoint": 0,
        "potentialRank": 0,
        "mainSkillLvl": if skills.is_empty() { 1 } else { 7 },
        "defaultSkillIndex": skill_index,
        "skills": skills,
        "skin": format!("{char_id}#1"),
    });
    Some(char_card_from(&char, 0, "NPC", char_id))
}
