use super::*;

fn slots_at<'a>(season: &Season<'_>, node: &'a Value, stage: &str) -> &'a [Value] {
    let slots = match season.version() {
        Version::Original => &node["defend"][stage],
        Version::V2 => &node["defendStages"][stage]["defendSquad"],
    };
    slots.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn write_defend_slots(season: &Season<'_>, node: &mut Value, stage: &str, slots: &[Value]) {
    match season.version() {
        Version::Original => node["defend"][stage] = json!(slots),
        Version::V2 => node["defendStages"][stage]["defendSquad"] = json!(slots),
    }
}

pub(super) fn occupied(season: &Season<'_>, node: &Value, stage: &str) -> bool {
    slots_at(season, node, stage)
        .iter()
        .any(|slot| slot["charInstId"].as_i64().is_some_and(|id| id > 0))
}

pub(super) fn excluded_chars(
    state: &mut PlayerState,
    season: &Season<'_>,
    node: &Value,
    except: Option<&str>,
) -> BTreeSet<String> {
    season
        .stages()
        .filter(|(stage, kind)| *kind == StageKind::Defense && Some(*stage) != except)
        .flat_map(|(stage, _)| slots_at(season, node, stage))
        .filter_map(|slot| squad::char_identity(state, slot.get("charInstId")?.as_i64()?))
        .collect()
}

fn active_buffs(node: &Value) -> Vec<String> {
    node["activatedBuff"].array_items()
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

fn available_buff<'a>(season: &'a Season<'_>, node: &Value, buff: &str) -> Option<&'a str> {
    if !season.buff_known(buff) {
        return None;
    }
    season
        .stages()
        .filter_map(|(stage, kind)| {
            (kind == StageKind::Defense && occupied(season, node, stage))
                .then(|| season.defense(stage))
                .flatten()
        })
        .find_map(|defense| (defense.buff == buff).then_some(defense.group))
}

fn valid_buffs(season: &Season<'_>, node: &Value, ids: &[String]) -> Vec<String> {
    let mut groups = BTreeSet::new();
    ids.iter()
        .filter(|id| available_buff(season, node, id).is_some_and(|group| groups.insert(group)))
        .take(season.buff_limit())
        .cloned()
        .collect()
}

pub(super) fn equipped_buffs(season: &Season<'_>, node: &Value) -> Vec<String> {
    if season.version() == Version::Original {
        return season
            .stages()
            .filter(|(stage, kind)| *kind == StageKind::Defense && occupied(season, node, stage))
            .filter_map(|(stage, _)| Some(season.defense(stage)?.buff.to_owned()))
            .collect();
    }
    valid_buffs(season, node, &active_buffs(node))
}

pub(super) fn update_buffs(season: &Season<'_>, node: &mut Value) {
    match season.version() {
        Version::Original => {
            node["buffDict"] = Value::Object(
                season
                    .stages()
                    .filter_map(|(stage, _)| {
                        let buff = season.defense(stage)?.buff;
                        Some((
                            buff.to_owned(),
                            json!({"state": i64::from(occupied(season, node, stage))}),
                        ))
                    })
                    .collect(),
            );
        }
        Version::V2 => node["activatedBuff"] = json!(equipped_buffs(season, node)),
    }
}

pub fn change_buff(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    now: i64,
    buffs: &[String],
) -> RuleResult {
    let season = playable_season(state, package, Version::V2, activity_id, now)?;
    let mut node = read_season(state, &season);
    RuleError::reject_if(valid_buffs(&season, &node, buffs).len() != buffs.len(), "战备补给未解锁、同组重复或超过装配上限")?;
    node["activatedBuff"] = json!(buffs);
    write_season(state, &season, node)
}

pub fn set_defend(
    state: &mut PlayerState,
    package: &Package,
    version: Version,
    activity_id: &str,
    stage_id: &str,
    now: i64,
    slots: &Value,
) -> RuleResult {
    let season = playable_season(state, package, version, activity_id, now)?;
    let info = season.defense(stage_id).or_bad_request("未知驻防点")?;
    let mut node = read_season(state, &season);
    let slots = slots
        .as_array()
        .map(Vec::as_slice)
        .or_else(|| (version == Version::Original && slots.is_null()).then_some(&[]))
        .or_bad_request("驻防编队必须为数组")?;
    let slots: Vec<_> = slots
        .iter()
        .map(|slot| squad::stationed_slot(state, slot))
        .collect::<Result<_, _>>()?;
    let pending = [EXT, "replacement", season.id, stage_id];
    if slots.is_empty() {
        if let Some(index) = info
            .ordered_stages
            .iter()
            .position(|stage| *stage == stage_id)
        {
            for stage in &info.ordered_stages[index..] {
                if occupied(&season, &node, stage) {
                    write_defend_slots(&season, &mut node, stage, &[]);
                }
                ext_remove(state, &[EXT, "replacement", season.id, stage])?;
            }
        }
    } else {
        let excluded = excluded_chars(state, &season, &node, Some(stage_id));
        let mut seen = BTreeSet::new();
        RuleError::reject_if(
            slots.len() > info.limit
                || slots
                    .iter()
                    .any(|(id, _)| excluded.contains(id) || !seen.insert(id)),
            "驻防编队人数超限或干员已在其他控制点驻防",
        )?;
        let slots: Vec<_> = slots.into_iter().map(|(_, slot)| slot).collect();
        if slots != slots_at(&season, &node, stage_id) {
            if !stage_open(
                state,
                package,
                &season,
                &node,
                stage_id,
                StageKind::Defense,
                now,
            ) || ext_get(state, &pending).as_ref().and_then(Value::as_array) != Some(&slots)
            {
                return Err(RuleError::bad_request("替换驻防队伍须使用该队伍通关"));
            }
            write_defend_slots(&season, &mut node, stage_id, &slots);
        }
        ext_remove(state, &pending)?;
    }
    update_buffs(&season, &mut node);
    update_available_stages(state, package, &season, &node, now)?;
    write_season(state, &season, node)
}

pub(super) fn settle_defense(
    state: &mut PlayerState,
    season: &Season<'_>,
    node: &mut Value,
    battle: &Battle,
    limited: bool,
    now: i64,
) -> RuleResult {
    let stage = battle.stage_id.as_str();
    let previous = &node["defendStages"][stage];
    let stationed = occupied(season, node, stage);
    let prior_limited = stat_number(previous.get("recvTimeLimited")) != 0;
    let previous_slots = slots_at(season, node, stage).to_vec();
    let mut assigned = false;
    let replacement = [EXT, "replacement", season.id, stage];
    // 另一条驻防指令可能在开战后撤走上级点或占用了本队干员。
    if let Some(info) = season.defense(stage) {
        let excluded = excluded_chars(state, season, node, Some(stage));
        let valid = info
            .ordered_stages
            .iter()
            .position(|id| *id == stage)
            .is_some_and(|index| {
                info.ordered_stages[..index]
                    .iter()
                    .all(|id| occupied(season, node, id))
            })
            && battle.slots.iter().all(|slot| {
                slot["charInstId"]
                    .as_i64()
                    .and_then(|id| squad::char_identity(state, id))
                    .is_some_and(|id| !excluded.contains(&id))
            })
            && now <= season.end;
        if valid && !stationed {
            assigned = true;
        } else if valid && battle.slots != previous_slots {
            ext_set(state, &replacement, json!(battle.slots))?;
        }
        if !valid || assigned || battle.slots == previous_slots {
            ext_remove(state, &replacement)?;
        }
    }
    if season.version() == Version::Original {
        if assigned {
            write_defend_slots(season, node, stage, &battle.slots);
        }
        update_buffs(season, node);
        return Ok(());
    }
    node["defendStages"][stage] = json!({
        "stageId": stage,
        "recvNormal": true,
        "recvTimeLimited": prior_limited || limited,
        "defendSquad": if assigned { &battle.slots } else { &previous_slots },
    });
    if assigned {
        if let Some(info) = season.defense(stage) {
            let mut requested = active_buffs(node);
            requested.push(info.buff.to_owned());
            node["activatedBuff"] = json!(valid_buffs(season, node, &requested));
        }
    }
    Ok(())
}
