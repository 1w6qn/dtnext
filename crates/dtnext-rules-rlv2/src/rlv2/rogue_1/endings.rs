use dtnext_rules_core::prelude::*;
use super::super::*;

mod archive;
pub(in crate::rlv2) use archive::{
    note_floor as note_archive_floor, note_landing as note_archive_landing,
    note_roster as note_archive_roster,
};

const THEME: &str = "rogue_1";
const DOLL: &str = "rogue_1_relic_m16";
const SCISSORS: &str = "rogue_1_relic_m17";
const LETTER: &str = "rogue_1_relic_m18";
const SCARF: &str = "rogue_1_relic_m19";
const ACTOR: &str = "rogue_1_relic_m20";
const INSIGHT: &str = "rogue_1_relic_m21";
const DANCE: &str = "rogue_1_relic_n01";
const OPENING: &str = "rogue_1_relic_n02";
const ENDINGS: [&str; 4] = ["ro_ending_1", "ro_ending_2", "ro_ending_3", "ro_ending_4"];

pub(in crate::rlv2) fn route_item(id: &str) -> bool {
    matches!(id, DOLL | SCISSORS | LETTER | SCARF | ACTOR | INSIGHT | DANCE | OPENING)
}

pub(in crate::rlv2) fn route_scene(id: &str) -> bool {
    ["side1", "side2", "side3", "hidden1", "hidden2", "writer1", "writer2"]
        .iter()
        .any(|family| id.strip_prefix("scene_")
            .and_then(|rest| rest.split_once('_'))
            .is_some_and(|(name, _)| name == *family))
}


/// Resolve the package-declared stage if available. Explicit local bindings
/// never replace a native stage; sampling an unweighted local list is custom only.
pub(in crate::rlv2) fn event_battle<'a>(pkg:&Package,detail:&Record<'a>,choice:&str,now:i64,event_index:&str)
    -> RuleResult<Option<String>> {
    if let Some(id)=detail.dict_record("Choices",choice).and_then(|c|c.table("DisplayData")?.nonempty_str("InstId"))
        .filter(|id|detail.dict_record("Stages",id).is_some()) { return Ok(Some(id.to_owned())); }
    let Some(pool)=crate::rlv2::catalog::loaded(pkg)?.table("sceneSelection")["eventBattles"].get(choice) else {return Ok(None);};
    let rows=pool.as_array().filter(|v| !v.is_empty()).or_internal("事件作战候选不能为空")?;
    RuleError::reject_if(rows.len()>1 && !pkg.allows_custom_rlv2_rules(),
        "该事件有多个候选作战，但原包没有给出抽取概率")?;
    let i=if rows.len()==1 {0} else {
        let (theme,salt)=if choice.starts_with("choice_ro6_") {("rogue_6",format!("{choice}|{event_index}"))}
            else {(THEME,format!("sleeping-statue|{event_index}"))};
        rng_below(&mut SeededRng::new(seed(now,theme,&salt)),rows.len())
    };
    let id=rows[i].as_str().filter(|id|detail.dict_record("Stages",id).is_some()).or_bad_request("本地绑定的事件关卡不在当前原包中")?;
    Ok(Some(id.to_owned()))
}

fn clear(outer: &Value, ending: &str) -> bool {
    let recorded = outer["record"]["bandCnt"].object_values()
        .any(|row| row[ending].i64_or_zero() > 0);
    let archived = outer["record"]["history"].array_items()
        .any(|row| row["ending"].as_str() == Some(ending)
            && row["result"].as_i64() == Some(1) && row["mode"].as_str() != Some("EASY"));
    recorded || archived
}

pub(in crate::rlv2) fn scene(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: i64,
    node_type: i64,
    node_index: &str,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Option<&'static str>> {
    if node_type != 32 || !(1..=5).contains(&zone) {
        return Ok(None);
    }
    let outer = state.get(&["rlv2", "outer", THEME]).unwrap_or_default();
    let grade = current["game"]["equivalentGrade"].i64_or_zero();
    let difficulty = super::super::difficulty_effects::at(pkg, THEME, "NORMAL", grade);
    let profile = crate::rlv2::catalog::loaded(pkg)?.table("rogue_1.opening");
    let doll = has_relic(current, DOLL);
    let scissors = has_relic(current, SCISSORS);
    let scarf = has_relic(current, SCARF);
    let actor = has_relic(current, ACTOR);
    let dance = has_relic(current, DANCE);
    let challenge = current["game"]["mode"].as_str() == Some("CHALLENGE");
    let eligible = [
        ("scene_side1_enter", zone <= 4 && !doll && (challenge || clear(&outer, ENDINGS[0]))),
        ("scene_side2_enter", doll && !scissors),
        ("scene_side3_enter", scissors && !has_relic(current, LETTER)),
        ("scene_hidden1_enter", zone <= 3 && !scarf && (challenge || clear(&outer, ENDINGS[1]))),
        ("scene_hidden2_enter", zone == 5 && actor && !has_relic(current, INSIGHT)),
        ("scene_writer1_enter", (2..=3).contains(&zone) && !dance
            && (challenge || ENDINGS.iter().any(|ending| clear(&outer, ending)))),
        ("scene_writer2_enter", zone >= 2 && dance && !has_relic(current, OPENING)),
    ];
    let mut candidates = Vec::new();
    let mut cumulative = 0usize;
    for (id, available) in eligible {
        if available
            && pool_config.and_then(|config| config.weight(PoolKind::Scene, id)) != Some(0)
            && crate::ext::ext_get_i64(state, &["rlv2", "run", "phantomScenes", id]).is_none()
        {
            RuleError::reject_if(!pkg.allows_custom_rlv2_rules(), "当前原包未给出古堡结局事件在此节点的抽取权重")?;
            let weight = if difficulty.enabled("ending.enhanced") {
                profile["enhancedWeights"][id].as_u64().or_internal("缺少古堡结局事件权重")?
            } else { 1 };
            let weight=usize::try_from(weight).map_err(|_|RuleError::internal("古堡事件权重过大"))?;
            cumulative=cumulative.checked_add(weight).or_internal("古堡事件总权重溢出")?;
            candidates.push((cumulative,id));
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    let start = current["game"]["start"].i64_or_zero();
    let mut rng = SeededRng::new(seed(start, THEME, &format!("route|{zone}|{node_index}")));
    let ordinary = profile["baseIncidentWeight"].as_u64().or_internal("缺少古堡普通事件权重")?;
    let ordinary=usize::try_from(ordinary).map_err(|_|RuleError::internal("古堡普通事件权重过大"))?;
    let pick = rng_below(&mut rng, cumulative.checked_add(ordinary).or_internal("古堡事件总权重溢出")?);
    let Some((_,id))=candidates.into_iter().find(|(until,_)|pick<*until) else { return Ok(None); };
    crate::ext::ext_set_i64(state, &["rlv2", "run", "phantomScenes", id], 1)?;
    Ok(Some(id))
}

pub(in crate::rlv2) fn set_floor_boss(pkg:&Package, current: &Value, generated: &mut Value, zone: i64) -> RuleResult {
    if zone == 5 && current["game"]["predefined"].as_str() == Some("rogue_1_challenge_11") {
        return Ok(());
    }
    // The generated map already holds its default boss. Only an actual alternate
    // ending changes it; follow this package's endpoint rather than a stage number.
    let ending=match zone {
        5 if has_relic(current,DOLL) => ENDINGS[1],
        6 if has_relic(current,OPENING) => ENDINGS[3],
        _=>return Ok(()),
    };
    let detail=pkg.rogue_detail(THEME).or_internal("古堡主题配置缺失")?;
    let stage=super::super::map::linked_ending(&detail,THEME,ending)
        .or_bad_request("当前包的结局未唯一关联首领关卡")?;
    if let Some(nodes) = generated["zones"][zone.to_string()]["nodes"].as_object_mut() {
        for node in nodes.values_mut().filter(|node| node["type"].as_i64() == Some(4)) {
            node["stage"] = json!(stage);
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn continues(current: &Value) -> bool {
    has_relic(current, OPENING) || has_relic(current, INSIGHT)
}

pub(in crate::rlv2) fn update_route(current: &Value, player: &mut Value) {
    let ending = if has_relic(current, OPENING) {
        ENDINGS[3]
    } else if has_relic(current, INSIGHT) {
        ENDINGS[2]
    } else if has_relic(current, DOLL) {
        ENDINGS[1]
    } else {
        ENDINGS[0]
    };
    if player["toEnding"].as_str() != Some(ending) {
        player["toEnding"] = json!(ending);
        player["chgEnding"] = json!(true);
    }
}

pub(in crate::rlv2) fn stage_ending(current: &Value, zone: i64, stage: &str) -> Option<&'static str> {
    match (zone, stage) {
        (5, "ro1_b_6") if !continues(current) => Some(ENDINGS[0]),
        (5, "ro1_b_7") if !continues(current) => Some(ENDINGS[1]),
        (6, "ro1_b_8") => Some(ENDINGS[2]),
        (6, "ro1_b_9") => Some(ENDINGS[3]),
        _ => None,
    }
}

pub(in crate::rlv2) fn battle_rewards(current: &Value, stage: &str, zone: i64, rewards: &mut Vec<Value>) {
    let item = match stage {
        "ro1_ev_4" => DANCE,
        "ro1_ev_5" => OPENING,
        "ro1_b_1" | "ro1_b_2" | "ro1_b_3" | "ro1_b_4" | "ro1_b_5"
            if zone == 3 && has_relic(current, SCARF) => ACTOR,
        _ => return,
    };
    if !has_relic(current, item) {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":item,"count":1,"sub":0}]}));
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    brief: &Value,
    record: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    let mode = brief["mode"].str_or_empty();
    if !matches!(mode, "NORMAL" | "EASY" | "HARD") {
        return Ok(());
    }
    super::super::rogue_1_opening::record_normal_exploration(state, current, outer)?;
    let count = &mut outer["record"]["modeCnt"][mode];
    *count = json!(count.as_i64().unwrap_or(0).saturating_add(1));
    if mode == "EASY" {
        return Ok(());
    }
    let detail = pkg.rogue_detail(THEME).or_internal("古堡主题内容缺失")?;
    let grade = if mode == "HARD" { 4 } else { brief["modeGrade"].i64_or_zero() };
    let ending = brief["ending"].as_str().filter(|id| ENDINGS.contains(id));
    if success {
        if let Some(ending) = ending {
            super::super::endbook::project_ending_picture(pkg, &detail, THEME, outer, ending, now);
            if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
                common::record_band(outer, band, ending, grade, 0);
            }
            outer["collect"]["mode"]["CHALLENGE"]["state"] = json!(1);
        }
    }
    for (id, _) in common::mode_grades(&detail, "NORMAL") {
        let entry = &mut outer["collect"]["modeGrade"]["NORMAL"][id.to_string()];
        let status = entry["state"].i64_or_zero();
        let next = if success && id <= grade {
            2
        } else if id <= 3 || (success && id == grade.saturating_add(1)) {
            1
        } else {
            0
        };
        entry["state"] = json!(status.max(next));
    }
    for id in record["relicList"].array_items().filter_map(Value::as_str) {
        if roguelike_item_type(pkg, &detail, id).as_deref() == Some("RELIC") {
            outer["collect"]["relic"][id] = json!({"state":2,"progress":[]});
        }
    }
    for (id, unlocked) in [
        (DOLL, clear(outer, ENDINGS[0])),
        (SCARF, clear(outer, ENDINGS[1])),
    ] {
        if unlocked && outer["collect"]["relic"][id]["state"].i64_or_zero() == 0 {
            outer["collect"]["relic"][id] = json!({"state":1,"progress":[]});
        }
    }
    archive::record(state, pkg, &detail, current, outer, brief, success, now)?;
    unlock_bands(state, current, outer, brief, record, success)
}

fn unlock_bands(
    state: &mut PlayerState,
    current: &Value,
    outer: &mut Value,
    brief: &Value,
    record: &Value,
    success: bool,
) -> RuleResult {
    let mut total = |name: &str| -> RuleResult<i64> {
        let path = ["rlv2", "progress", THEME, name];
        let added = crate::ext::ext_get_i64(state, &["rlv2", "run", name]).unwrap_or(0);
        let new = crate::ext::ext_get_i64(state, &path).unwrap_or(0).saturating_add(added);
        crate::ext::ext_set_i64(state, &path, new)?;
        Ok(new)
    };
    let reached_4 = current.pointer("/map/zones/4").is_some();
    let hp = brief["endProperty"]["hp"].i64_or_zero();
    let profession = |id: &str| record["cntRecruitProfession"][id].i64_or_zero();
    let count = record["cntRecruitChar"].i64_or_zero();
    for (id, unlocked) in [
        (2, reached_4),
        (3, total("goldGained")? >= 200),
        (4, success && hp >= 10),
        (5, success && profession("PIONEER") + profession("WARRIOR") >= 5),
        (6, success && profession("TANK") + profession("SUPPORT") >= 5),
        (7, success && profession("MEDIC") + profession("SNIPER") >= 5),
        (8, success && profession("CASTER") + profession("SPECIAL") >= 5),
        (9, total("phantomExp")? >= 1000),
        (10, success && count >= 20),
    ] {
        if unlocked {
            let entry = &mut outer["collect"]["band"][format!("rogue_1_band_{id}")];
            if entry["state"].i64_or_zero() == 0 {
                *entry = json!({"state":1,"progress":null});
            }
        }
    }
    Ok(())
}
