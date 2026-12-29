use super::encounter::{capture_map, create, from_pheromone, lure_effect};
use super::*;

const SCAN_REWARD: i64 = 15;

fn battle_info(encounter: &Encounter) -> Value {
    json!({
        "mapId": encounter.map_id, "stageId": encounter.stage_id, "captureType": encounter.capture_type,
        "creatures": encounter.creatures.iter().map(brief).collect::<Vec<_>>(),
    })
}

fn requested_pheromone(dex: &Dex, now: i64, args: &Value) -> RuleResult<Option<Pheromone>> {
    let pheromone = Pheromone::deserialize(&args["pheromone"])
        .map_err(|_| RuleError::bad_request("奇象信息素目标无效"))?;
    if pheromone.id == 0
        || pheromone.id > MAX_JSON_ID
        || pheromone.id != id(&args["creatureInstId"])?
        || pheromone.map_id != integer(args, "mapId")?
    {
        return Err(RuleError::bad_request("奇象信息素目标与场景不匹配"));
    }
    if pheromone.expires_at <= now || dex.scanned_pheromones.contains_key(&pheromone.id) {
        return Ok(None);
    }
    Ok(Some(pheromone))
}

pub(super) fn pheromone_info(
    dex: &Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let Some(pheromone) = requested_pheromone(dex, now, args)? else {
        return Ok(json!({"code": 201}));
    };
    let (_, stage) = capture_map(pheromone.map_id)?;
    RuleError::internal_if(
        int_value(content.module, "CreatureData", pheromone.template_id).is_none(),
        "信息素奇象生物缺少内容包定义",
    )?;
    Ok(json!({"code": OK, "battleInfo": {
        "stageId": stage, "captureType": CAPTURE_PHEROMONE, "creatures": [{
            "uniqueId": pheromone.id, "templateId": pheromone.template_id, "persona": pheromone.persona,
        }],
    }}))
}

pub(super) fn info(dex: &Dex, args: &Value) -> RuleResult<Value> {
    let target = args.get("creatureInstId").map(id).transpose()?.unwrap_or(0);
    let Some(encounter) = &dex.encounter else {
        return Ok(
            json!({ "code": if target == 0 { OK } else { 201 }, "battleId": null, "battleInfo": null }),
        );
    };
    if target != 0
        && !encounter
            .creatures
            .iter()
            .any(|creature| creature.unique_id == target)
    {
        return Ok(json!({ "code": 201, "battleId": null, "battleInfo": null }));
    }
    Ok(json!({ "code": OK, "battleId": encounter.battle_id, "battleInfo": battle_info(encounter) }))
}

pub(super) fn start(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> RuleResult<Value> {
    let map_id = integer(args, "mapId")?;
    let target = args.get("creatureInstId").map(id).transpose()?.unwrap_or(0);
    capture_map(map_id)?;
    if dex.creatures.len() >= content.limit("ArkdexCreatureBagMaxNum")? {
        return Ok(json!({"code": 203}));
    }
    if dex.encounter.as_ref().is_some_and(|encounter| {
        encounter.battle_id.is_none()
            && (args.get("pheromone").is_some() || (target == 0 && encounter.map_id != map_id))
    }) {
        dex.encounter = None;
    }
    if let Some(encounter) = &dex.encounter {
        RuleError::reject_if(
            encounter.map_id != map_id
                || (target != 0
                    && encounter
                        .pheromone
                        .as_ref()
                        .is_none_or(|spawn| spawn.id != target)
                    && !encounter
                        .creatures
                        .iter()
                        .any(|creature| creature.unique_id == target)),
            "Another ArkDex encounter is pending",
        )?;
    } else if args.get("pheromone").is_some() {
        let Some(pheromone) = requested_pheromone(dex, now, args)? else {
            return Ok(json!({"code": 201}));
        };
        dex.encounter = Some(from_pheromone(dex, content, now, pheromone)?);
    } else {
        RuleError::reject_if(target != 0, "ArkDex capture target no longer exists (201)")?;
        let effect = lure_effect(dex, content)?;
        dex.encounter = create(dex, content, args, now, uid, effect)?;
    }
    let encounter = dex.encounter.as_mut().ok_or_else(|| {
        RuleError::bad_request("No ArkDex creatures match this area and effect (608)")
    })?;
    let battle_id = encounter.battle_id.get_or_insert_with(|| {
        format!("{uid}:{}:{}", millis(now), encounter.creatures[0].unique_id)
    });
    Ok(json!({ "code": OK, "battleId": battle_id, "battleInfo": battle_info(encounter) }))
}

pub(super) fn prepare(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
    guide: bool,
) -> RuleResult<Value> {
    let map_id = integer(args, "mapId")?;
    capture_map(map_id)?;
    let area_id = args
        .get("areaId")
        .map(|_| integer(args, "areaId"))
        .transpose()?;
    RuleError::reject_if(
        area_id.is_some_and(|id| int_value(content.module, "CaptureAreaData", id).is_none()),
        "奇象生息区域未配置",
    )?;
    if dex.creatures.len() >= content.limit("ArkdexCreatureBagMaxNum")? {
        return Ok(json!({"code": 203}));
    }
    if let Some(encounter) = &dex.encounter {
        if encounter.battle_id.is_some() {
            return Ok(json!({"code": 506}));
        }
        if encounter.map_id == map_id
            && encounter.capture_type == CAPTURE_STANDARD
            && ((encounter.guide && !guide)
                || (encounter.guide == guide && encounter.area_id == area_id))
        {
            return Ok(json!({"code": OK, "battleInfo": battle_info(encounter)}));
        }
    }
    let effect = if guide {
        None
    } else {
        lure_effect(dex, content)?
    };
    dex.encounter = create(dex, content, args, now, uid, effect)?;
    Ok(match &mut dex.encounter {
        Some(encounter) => {
            encounter.guide = guide;
            json!({"code": OK, "battleInfo": battle_info(encounter)})
        }
        None => json!({"code": 608}),
    })
}

pub(super) fn finish(
    state: &mut PlayerState,
    dex: &mut Dex,
    package: Option<&Package>,
    now: i64,
    args: &Value,
    uid: &str,
) -> RuleResult<Value> {
    let capture_guide = dex
        .encounter
        .as_ref()
        .is_some_and(|encounter| encounter.guide);
    let mut result = end_capture(dex, &Content::load(package)?, now, args, &uid)?;
    if capture_guide
        && result["settleInfo"]["isSuccess"] == true
        && state.get_i64_or_zero(CAPTURE_GUIDE) == 0
    {
        state.set_i64(CAPTURE_GUIDE, 1)?;
        result["captureGuide"] = json!(1);
    }
    Ok(result)
}

fn selected_creatures(
    encounter: &Encounter,
    complete_state: i64,
    captured: &[Value],
    owned: usize,
) -> RuleResult<Vec<(Creature, Species)>> {
    RuleError::reject_if(
        !(1..=3).contains(&complete_state),
        "Unknown ArkDex capture completeState",
    )?;
    if captured.len() > encounter.creatures.len() || (complete_state != 3 && !captured.is_empty()) {
        return Err(RuleError::bad_request("Invalid ArkDex captured slots"));
    }
    let mut slots = BTreeSet::new();
    let mut selected = Vec::new();
    for slot in captured {
        let index = slot
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .filter(|&index| index < encounter.creatures.len())
            .or_bad_request("ArkDex captured slot is out of range")?;
        RuleError::reject_if(!slots.insert(index), "Duplicate ArkDex captured slot")?;
        selected.push((
            encounter.creatures[index].clone(),
            encounter.species[index].clone(),
        ));
    }
    if owned + selected.len() > encounter.bag_limit && !selected.is_empty() {
        return Err(RuleError::bad_request("ArkDex creature bag is full (203)"));
    }
    Ok(selected)
}

fn consume_lure(dex: &mut Dex) -> Option<i64> {
    let lure = dex.active_lure.as_mut()?;
    lure.uses -= 1;
    if lure.uses > 0 {
        return None;
    }
    dex.active_lure.take().map(|lure| lure.item_id)
}

fn end_capture(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> RuleResult<Value> {
    let battle_id = args["battleId"]
        .as_str()
        .or_bad_request("battleId is required")?;
    let complete_state = integer(args, "completeState")?;
    let captured = args
        .get("captured")
        .map_or(Ok(&[][..]), |_| array(args, "captured"))?;
    if battle_id.is_empty()
        && complete_state == 1
        && captured.is_empty()
        && dex
            .encounter
            .as_ref()
            .is_none_or(|encounter| encounter.battle_id.is_none())
    {
        dex.encounter = None;
        return Ok(json!({
            "settleInfo": { "isSuccess": false, "endTime": millis(now), "creatures": [], "rewards": [] },
            "coin": dex.coin,
        }));
    }
    let encounter = dex
        .encounter
        .as_ref()
        .filter(|encounter| encounter.battle_id.as_deref() == Some(battle_id))
        .ok_or_else(|| {
            RuleError::bad_request("ArkDex capture battle is missing or already settled")
        })?;
    let selected = selected_creatures(encounter, complete_state, captured, dex.creatures.len())?;
    let success = !selected.is_empty();
    if success && encounter.capture_type == CAPTURE_PHEROMONE {
        dex.pheromone_scans = dex.pheromone_scans.saturating_add(1);
        if let Some(pheromone) = &encounter.pheromone {
            dex.scanned_pheromones.retain(|_, expiry| *expiry > now);
            if pheromone.expires_at > now {
                dex.scanned_pheromones
                    .insert(pheromone.id, pheromone.expires_at);
            }
        }
    }
    let drop_seed = encounter
        .creatures
        .first()
        .map(|creature| player_seed(uid, creature.unique_id ^ u64::from_le_bytes(*b"capture!")));
    let used_lure = encounter.uses_lure && success;
    let (rewards, item_changes) = content.grant_settlement_rewards(
        dex,
        if success { SCAN_REWARD } else { 0 },
        "arkdex.scanBonus",
        drop_seed,
    )?;
    let removed_lure = if used_lure { consume_lure(dex) } else { None };
    let mut creatures = Vec::with_capacity(selected.len());
    let mut templates = BTreeSet::new();
    for (mut creature, species) in selected {
        creature.gain_time = now;
        templates.insert(creature.template_id);
        creatures.push(creature.clone());
        dex.collect_creature(creature, species);
    }
    let collection: Vec<_> = templates
        .into_iter()
        .map(|id| dex.collection[&id].collection_entry())
        .collect();
    dex.encounter = None;
    Ok(
        json!({ "settleInfo": { "isSuccess": success, "endTime": millis(now), "creatures": creatures.iter().map(brief).collect::<Vec<_>>(), "rewards": rewards },
            "alteredCreatures": creatures, "alteredCollections": collection,
            "coin": dex.coin, "itemChanges": item_changes, "activeLure": dex.active_lure, "removedLureId": removed_lure }),
    )
}
