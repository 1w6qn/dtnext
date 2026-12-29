use super::tally::{accumulate_level_drops, current_tally};
use super::*;

fn active_layer<'a>(current: &'a Value, error: &str) -> RuleResult<(usize, &'a [Value], &'a str)> {
    let coord = at_i64(&current["status"], "coord").max(0) as usize;
    let layers = current["layer"].as_array().or_bad_request(error)?;
    let entry = layers.get(coord).filter(|entry| !layer_passed(entry)).or_bad_request(error)?;
    Ok((coord, layers, at_str(entry, "id")))
}

pub fn battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    stage_id: &str,
    battle_id: &str,
    now: i64,
) -> RuleResult {
    let (mut root, _) = load_run(state, package, now, "STANDBY")?;
    let current = &mut root["current"];
    let (coord, _, stage) = active_layer(current, "当前没有待作战的保全派驻层")?;
    let stage = stage.to_owned();
    RuleError::reject_if(!same_stage(package, &stage, stage_id), "只能开始当前保全派驻层")?;
    let tries = at_i64(&current["layer"][coord], "try");
    current["layer"][coord]["try"] = json!(tries.saturating_add(1));
    refresh_owned_cards(state, current);
    let login_time = login_time_of(state);
    if state.contains(&["dnExt", "tower", PENDING_BATTLE]) {
        mark_failed_attempt(state)?;
    }
    ext_set(
        state,
        &["tower", PENDING_BATTLE],
        json!({
            "stageId": stage, "battleId": battle_id, "loginTime": login_time,
        }),
    )?;
    store_tower(state, root)?;
    Ok(())
}

fn same_stage(package: Option<&Package>, level: &str, supplied: &str) -> bool {
    !level.is_empty()
        && (level == supplied
            || package
                .and_then(|pkg| pkg.record(TOWER_TABLE, LEVELS, level))
                .and_then(|level| level.str("LevelId"))
                == Some(supplied))
}

pub(super) fn layer_passed(layer: &Value) -> bool {
    at_bool(layer, "pass") || at_i64(layer, "pass") == 1
}

fn mark_failed_attempt(state: &mut PlayerState) -> RuleResult {
    let failures = crate::ext::ext_get_i64(state, &["tower", RUN_FAILURES]).unwrap_or(0);
    ext_set(
        state,
        &["tower", RUN_FAILURES],
        json!(failures.saturating_add(1)),
    )?;
    Ok(())
}

pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    login_time: i64,
    data: &str,
    seed: u64,
    now: i64,
) -> RuleResult<BattleFinishOutcome> {
    let pending = ext_get(state, &["tower", PENDING_BATTLE])
        .filter(|pending| !at_str(pending, "battleId").is_empty()).or_bad_request("缺少保全派驻战斗凭证")?;
    let login_time = pending["loginTime"].as_i64().unwrap_or(login_time);
    let Ok(report) = decrypt_battle_data(data, login_time) else {
        return Ok(BattleFinishOutcome {
            decrypt_failed: true,
            ..Default::default()
        });
    };
    let (mut root, season) = load_run(state, package, now, "STANDBY")?;
    let (coord, layer, stage) = active_layer(&root["current"], "当前没有可结算的保全派驻层")?;
    let complete_state = report["completeState"].as_i64().or_bad_request("保全派驻战报缺少作战结果")?;
    if at_str(&pending, "stageId") != stage
        || at_str(&report, "battleId") != at_str(&pending, "battleId")
        || report["stageId"]
            .as_str()
            .is_some_and(|id| !same_stage(package, stage, id))
        || !(0..=3).contains(&complete_state)
    {
        return Err(RuleError::bad_request("保全派驻战报与当前作战不匹配"));
    }
    let passed = rank_passed(complete_state) && !at_bool(&report, "isCheat");
    let before = current_tally(state, &root);
    let mut outcome = BattleFinishOutcome {
        passed,
        reward: SweepReward::between(before, before),
        ..Default::default()
    };
    if passed {
        let total = layer.len();
        let prev_cleared = layer[..coord]
            .iter()
            .filter(|entry| layer_passed(entry))
            .count() as i64;
        let tower = at_str(&root["current"]["status"], "tower").to_owned();
        let training = is_training_tower(package, &tower);
        let hard = at_bool(&root["current"]["status"], "isHard");
        let record = &root["outer"]["towers"][&tower];
        let best = at_i64(record, if hard { "hardBest" } else { "best" });
        outcome.is_new_record = !training && prev_cleared + 1 > best;
        if !training {
            (outcome.drop, outcome.reward) = accumulate_level_drops(state, &root, package, stage, before)?;
        }
        let next = coord + 1;
        let current = &mut root["current"];
        current["layer"][coord]["pass"] = json!(true);
        current["status"]["coord"] = json!(next);
        current["halftime"] = empty_halftime();
        if next == total {
            current["status"]["state"] = json!("END");
            if !training && crate::ext::ext_get_i64(state, &["tower", RUN_FAILURES]) == Some(0) {
                ext_set(state, &["tower", NO_MISTAKE, &tower], json!(1))?;
            }
        } else {
            let detail = detail_const(package);
            let next_id = at_str(&current["layer"][next], "id");
            if level_sort(package, next_id)? == detail.positive("SubcardStageSort").or_internal("保全派驻缺少导能配件甄选层数")? {
                current["status"]["state"] = json!("SUB_GOD_CARD_RECRUIT");
                if detail.positive("SweepStartTime").is_some_and(|start| now < start) {
                    outcome.trap = parse_trap(&report);
                    current["trap"] = json!(outcome.trap);
                }
            } else {
                current["status"]["state"] = json!("RECRUIT");
                begin_halftime(state, package, current, seed)?;
            }
        }
        if !training {
            advance_battle_missions(season.as_deref(), &mut root, prev_cleared);
        }
    } else {
        mark_failed_attempt(state)?;
    }
    ext_remove(state, &["tower", PENDING_BATTLE])?;
    store_tower(state, root)?;
    Ok(outcome)
}

fn parse_trap(value: &Value) -> Vec<TrapInfo> {
    value["battleData"]["stats"]["extraBattleInfo"].object_entries()
        .filter(|(key, _)| key.starts_with("DETAILED") && key.ends_with("legion_gain_reward_trap"))
        .filter_map(|(key, _)| {
            let mut parts = key.split(',').skip(1);
            Some(TrapInfo { id: parts.next()?.into(), alias: parts.next()?.into() })
        })
        .collect()
}
