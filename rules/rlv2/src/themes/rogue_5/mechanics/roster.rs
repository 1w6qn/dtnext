use super::*;

pub(crate) fn expedition_spec(choice: &str) -> Option<(&'static str, i64)> {
    match choice {
        "choice_ro5_scout_1" | "choice_ro5_spband_26" | "choice_ro5_spband1_23" => Some(("NORMAL", 0)),
        "choice_ro5_scout_3" | "choice_ro5_spband_5" | "choice_ro5_spband1_4" => Some(("CANDLE", 1)),
        "choice_ro5_scout_4" | "choice_ro5_scout_5" | "choice_ro5_lokksp_3" => Some(("GUIDED", 0)),
        _ => None,
    }
}

pub(super) fn can_dispatch(current: &Value, inst: &str, kind: &str) -> bool {
    current["troop"]["expeditionDetails"].get(inst).is_none()
        && current["troop"]["chars"].get(inst).is_some_and(|ch| kind != "CANDLE" || !candled(ch))
}

pub(crate) fn expedition_choice(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
    choice: Option<&str>,
    leave: bool,
) -> RuleResult {
    let detail = pkg.rogue_detail(THEME).or_internal("界园内容包缺失")?;
    let mut player = current["player"].take();
    let (mut pending, child) = crate::runtime::pending::PendingQueue::dispatch(&mut player)?;
    let id = child["content"]["expedition"]["_choiceId"].str_or_empty();
    let (kind, cost) = expedition_spec(&id).or_bad_request("无效的先行一步选项")?;
    if !leave {
        let inst = choice
            .filter(|inst| can_dispatch(&current, inst, kind)).or_bad_request("无法派遣该干员")?;
        let ty = match kind {
            "GUIDED" => GUIDED,
            "CANDLE" => 2,
            _ => 0,
        };
        if cost > 0 {
            let hp = player["property"]["hp"]["current"].i64_or_zero();
            RuleError::reject_if(hp <= cost, "目标生命不足")?;
            player["property"]["hp"]["current"] = json!(hp - cost);
            collection::nonbattle_hp_loss(state, THEME, cost);
            if super::super::battle::record_hp_cost(pkg, &mut current, cost) {
                state.save_part("inventory", &current["inventory"])?;
            }
        }
        current["troop"]["expedition"].as_array_mut().or_internal("先行一步队列无效")?
            .push(json!(inst));
        current["troop"]["expeditionDetails"][inst] = json!(ty);
        let row = detail.dict_record("Choices", &id).or_internal("先行一步选项缺失")?;
        let scene = row.nonempty_str("NextSceneId").or_internal("先行一步续幕未配置")?;
        let seq = child["content"]["expedition"]["_originEventIndex"].str_or_empty().strip_prefix("e_")
            .and_then(|s| s.parse().ok()).or_internal("先行一步缺少来源场景编号")?;
        *pending.linked_scene(&child)? =
            crate::choice::chain_scene_event(crate::catalog::loaded(pkg)?.menus(), &detail, &current, &player, scene, seq)?;
        state.save_part("troop", current["troop"].take())?;
    }
    pending.resume(&mut player);
    state.save_part("player", player)?;
    Ok(())
}

pub(crate) fn validate_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    let retired = state.get(&["rlv2", "current", "troop", "expedition"]);
    let selected = squad_members(squad);
    if retired
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|id| selected.contains(id))
    {
        return Err(RuleError::bad_request("暂时离队的干员无法参战"));
    }
    Ok(())
}

pub(super) fn promote_returning(state: &mut PlayerState, pkg: &Package, op: &mut Value) -> bool {
    if op["upgradeLimited"] != true {
        return false;
    }
    let Some(owned) = crate::recruit::upgrade_source(state, pkg, op)
        .filter(|owned| owned["evolvePhase"] == 2) else {
        return false;
    };
    crate::recruit::project_direct_upgrade(&owned, op);
    run_counter_add(state, &["upgradeChar"], 1);
    true
}

pub(crate) fn final_roster(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    choice: &str,
) -> RuleResult {
    let chars = current["troop"]["chars"].as_object().or_internal("当前队伍缺失")?;
    let mut guided = Vec::new();
    let mut removed = Vec::new();
    let mut details = Map::new();
    for (inst, ch) in chars {
        let stays = if choice == "choice_ro5_end2_1" {
            candled(ch)
        } else {
            current["troop"]["expeditionDetails"][inst].as_i64() == Some(GUIDED)
        };
        if stays && choice == "choice_ro5_end3_1" {
            guided.push(inst.clone());
        } else if !stays {
            removed.push(json!(inst));
            details.insert(inst.clone(), json!(NON_GUIDED));
        }
    }
    if !guided.is_empty() {
        let mut back = Vec::new();
        for inst in guided {
            let upgraded = promote_returning(state, pkg, &mut current["troop"]["chars"][&inst]);
            back.push(json!({"instId": inst, "isUpgrade": upgraded, "isCure": false, "isCandle": false}));
        }
        current["troop"]["expeditionReturn"] = json!({"char": back, "rewards": []});
        current["troop"]["hasExpeditionReturn"] = json!(true);
    }
    if let Some(old) = current["troop"]["expeditionDetails"].as_object() {
        for inst in old.keys().filter(|inst| !details.contains_key(*inst)) {
            state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "troop",
                "expeditionDetails",
                inst,
            ])?;
        }
    }
    current["troop"]["expedition"] = json!(removed);
    current["troop"]["expeditionDetails"] = json!(details);
    state.save_part("troop", &current["troop"])?;
    Ok(())
}

pub(crate) fn squad_members(squad: &Value) -> BTreeSet<String> {
    squad["slots"].array_items()
        .filter_map(|slot| {
            let id = &slot["charInstId"];
            id.as_i64()
                .filter(|inst| *inst > 0)
                .map(|inst| inst.to_string())
                .or_else(|| {
                    id.as_str()
                        .filter(|s| s.parse::<u32>().is_ok_and(|n| n > 0))
                        .map(str::to_owned)
                })
        })
        .collect()
}
