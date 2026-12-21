use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RuleError, ext};

use super::super::{
    multiplay_battle::{MULTI_RECEIPT, recent_partner},
    multiplay_squad,
};
use super::{
    Action, EXT, ROOT,
    content::{Content, Difficulty, Project},
    stage_score,
};

const SQUADS: [&str; 4] = [ROOT[0], ROOT[1], ROOT[2], "squads"];
const MATCH: [&str; 4] = [ROOT[0], ROOT[1], ROOT[2], "match"];

pub(super) fn set_squads(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    args: &Value,
) -> Result<Value, RuleError> {
    let mut seen = BTreeSet::new();
    let mut squads = json!({});
    for (key, field, limit) in [
        ("prefer", "preferSlots", data.const_data.squad_max_num),
        ("backup", "backupSlots", data.const_data.max_unlock_num),
    ] {
        let slots = args[field]
            .as_array()
            .filter(|slots| slots.len() <= limit)
            .ok_or_else(|| RuleError::bad_request("罗德岛促融共竞编队人数超出上限"))?;
        let mut selected = Vec::with_capacity(slots.len());
        for slot in slots {
            let member = multiplay_squad::select(state, package, slot)?;
            if i32::try_from(member.instance).is_err() {
                return Err(RuleError::bad_request("无效的罗德岛促融共竞编队干员"));
            }
            if !seen.insert(member.char_id) {
                return Err(RuleError::bad_request("罗德岛促融共竞编队包含重复干员"));
            }
            let mut templates = json!({});
            if let Some(patches) = slot["tmpl"].as_object() {
                for (id, choice) in patches {
                    templates[id] = json!({"skillIndex":choice["skillIndex"], "currentEquip":choice["currentEquip"]});
                }
            }
            let mut entry = member.value;
            entry["instId"] = json!(member.instance);
            entry["tmpl"] = templates;
            selected.push(entry);
        }
        squads[key] = Value::Array(selected);
    }
    state.set_value(&SQUADS, squads)?;
    Ok(json!({}))
}

pub(super) fn admission(
    state: &mut PlayerState,
    package: &Package,
    data: &Content,
    uid: &str,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    if banned(state, now) {
        return Ok(json!({"result": 2}));
    }
    let constants = &data.const_data;
    if stage_score(state, &constants.team_unlock_stage_id) < constants.team_unlock_param {
        return Err(RuleError::bad_request("请先完成常规项目规则教学"));
    }
    let squads = state.get(&SQUADS).unwrap_or_default();
    let characters = state.get(&["troop", "chars"]).unwrap_or_default();
    if multiplay_squad::selected_count(&squads, &characters).unwrap_or(0) < constants.max_unlock_num {
        return Err(RuleError::bad_request(format!(
            "请为罗德岛促融共竞配置至少 {} 名干员",
            constants.max_unlock_num,
        )));
    }
    let mut stages = BTreeMap::new();
    let mut stage_selection = BTreeMap::new();
    let mut mode_difficulty = BTreeMap::new();
    let mut mode_squad_max = BTreeMap::new();
    for (id, mode) in &data.map_type_datas {
        let (difficulty, regular) = match mode.difficulty {
            Difficulty::Training => continue,
            Difficulty::Ordinary => ("ORDINARY", "mode_normal_ordinary"),
            Difficulty::Difficulty => ("DIFFICULTY", "mode_normal_difficulty"),
        };
        if !data.mode_unlocked(state, id) {
            continue;
        }
        let available: Vec<_> = mode
            .stage_id_in_mode_list
            .iter()
            .filter(|stage| data.stage_open(package, stage, now))
            .collect();
        if available.is_empty() {
            continue;
        }
        let unlock_all = data.mode_score(state, regular) >= constants.dif_unlock_cond;
        let threshold = match mode.project {
            Project::Normal => constants.normal_great_voice_star,
            Project::Football => constants.football_great_voice_num,
            Project::Defence => constants.defence_great_voice_wave,
        };
        stage_selection.insert(
            id,
            available
                .iter()
                .copied()
                .filter(|stage| unlock_all || stage_score(state, stage) >= threshold)
                .collect::<Vec<_>>(),
        );
        stages.insert(id, available);
        mode_difficulty.insert(id, difficulty);
        mode_squad_max.insert(id, mode.squad_max);
    }
    if stages.is_empty() {
        return Err(RuleError::bad_request("没有可参与的罗德岛促融共竞项目"));
    }
    let mut response = json!({"result": 0});
    if action == Action::StartMatch {
        let option = &args["option"];
        let modes = option["modeList"]
            .as_array()
            .ok_or_else(|| RuleError::bad_request("缺少匹配项目"))?;
        let mentor = option["beMentor"].as_i64().unwrap_or(0);
        if modes.is_empty()
            || modes.iter().any(|mode| {
                mode.as_str()
                    .is_none_or(|mode| !stages.keys().any(|id| id.as_str() == mode))
            })
            || !matches!(mentor, 0 | 1)
        {
            return Err(RuleError::bad_request("所选罗德岛促融共竞项目未开放"));
        }
        stages.retain(|mode, _| modes.iter().any(|selected| selected == mode.as_str()));
        response["matchOptions"] = json!({"mentor": mentor, "reverse": false});
        if mentor == 1 {
            let eligible = data
                .map_type_datas
                .get("mode_normal_difficulty")
                .is_some_and(|mode| {
                    data.mode_unlocked(state, "mode_normal_difficulty")
                        && mode
                            .stage_id_in_mode_list
                            .iter()
                            .filter(|stage| {
                                stage_score(state, stage) >= constants.normal_great_voice_star
                            })
                            .take(4)
                            .count()
                            == 4
                });
            if !eligible {
                return Err(RuleError::bad_request("兼任教练资格尚未解锁"));
            }
        }
    }
    let mut profile = crate::social_profile(state, uid);
    profile["characters"] = characters;
    profile["squads"] = squads;
    profile["stageSelection"] = json!(stage_selection);
    profile["modeDifficulty"] = json!(mode_difficulty);
    profile["modeSquadMax"] = json!(mode_squad_max);
    profile["squadMin"] = json!(constants.squad_min_num);
    profile["tempCharMax"] = json!(2);
    profile["tempChars"] = temporary_operators(package, data);
    profile["nameCard"] = state.get(&["nameCardStyle"]).unwrap_or(json!({}));
    response["profile"] = profile;
    response["stages"] = json!(stages);
    Ok(response)
}

pub(super) fn banned(state: &mut PlayerState, now: i64) -> bool {
    state
        .get(&[ROOT[0], ROOT[1], ROOT[2], "globalBan"])
        .is_some_and(|value| value == true)
        || state
            .get_i64(&[MATCH[0], MATCH[1], MATCH[2], MATCH[3], "bannedUntilTs"])
            .unwrap_or(0)
            > now
}

fn temporary_operators(package: &Package, data: &Content) -> Value {
    let chars: BTreeMap<_, _> = data.temp_char_data_list.iter().enumerate().filter_map(|(index, config)| {
        let row = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &config.char_id)?;
        let skills = row.list("Skills").map_or(0, |skills| skills.len());
        let phase = config.evolve_phase.strip_prefix("PHASE_")?.parse::<i64>().ok()?;
        let instance = 1_000_000 + index;
        Some((instance.to_string(), json!({
            "instId": instance, "charId": config.char_id, "level": config.level, "evolvePhase": phase,
            "mainSkillLvl": config.main_skill_level, "potentialRank": config.potential_rank, "favorPoint": config.favor_point,
            "defaultSkillIndex": if skills == 0 { -1 } else { 0 },
            "skills": vec![json!({"unlock":1,"specializeLevel":config.specialize_level}); skills],
            "skin": format!("{}#1", config.char_id),
        })))
    }).collect();
    json!(chars)
}

pub(super) fn report(
    state: &mut PlayerState,
    data: &Content,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let (scene, partner) = recent_partner(state, &[EXT, MULTI_RECEIPT], args)?;
    let reasons = args["reasons"]
        .as_array()
        .filter(|values| !values.is_empty() && values.len() <= data.const_data.report_max_num)
        .ok_or_else(|| RuleError::bad_request("无效的举报原因"))?;
    let unique: BTreeSet<_> = reasons.iter().filter_map(Value::as_str).collect();
    if unique.len() != reasons.len()
        || !unique
            .iter()
            .all(|id| data.report_data_list.iter().any(|reason| reason.id == *id))
    {
        return Err(RuleError::bad_request("无效的举报原因"));
    }
    let path = [EXT, "lastReport"];
    if !ext::ext_get(state, &path).is_some_and(|record| record["sceneId"] == scene) {
        ext::ext_set(
            state,
            &path,
            json!({"sceneId": scene, "partnerUid": partner, "reasons": reasons, "ts": now}),
        )?;
    }
    Ok(json!({}))
}
