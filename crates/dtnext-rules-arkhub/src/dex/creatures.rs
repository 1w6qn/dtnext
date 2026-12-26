use super::*;

pub(super) fn delete_creatures(dex: &mut Dex, args: &Value) -> RuleResult<Value> {
    let ids = array(args, "uniqueIds")?
        .iter()
        .map(id)
        .collect::<Result<BTreeSet<_>, _>>()?;
    RuleError::reject_if(ids.is_empty(), "无效的奇象生物列表")?;
    for id in &ids {
        if !dex.creatures.contains_key(id) {
            return Err(missing_creature(*id));
        }
    }
    for id in &ids {
        dex.creatures.remove(id);
    }
    if ids.contains(&dex.following_creature_unique_id) {
        dex.following_creature_unique_id = 0;
    }
    if dex
        .trade
        .as_ref()
        .is_some_and(|trade| ids.contains(&trade.giving))
    {
        dex.trade = None;
    }
    for squad in &mut dex.squads {
        squad
            .slot
            .retain(|slot| !ids.contains(&slot.creature_unique_id));
    }
    Ok(
        json!({"code": OK, "deletedCreatureIds": ids, "squads": dex.squads, "followingCreatureUniqueId": dex.following_creature_unique_id,
            "followingCreatureTemplateId": following_template(dex)}),
    )
}

pub(super) fn set_like(dex: &mut Dex, args: &Value) -> RuleResult<Value> {
    let id = id(&args["uniqueId"])?;
    let creature = dex
        .creatures
        .get_mut(&id)
        .ok_or_else(|| missing_creature(id))?;
    creature.liked = args["liked"].as_bool().or_bad_request("缺少收藏状态")?;
    Ok(json!({"code": OK, "alteredCreatures": [creature]}))
}

pub(super) fn set_following(dex: &mut Dex, args: &Value) -> RuleResult<Value> {
    let id = id(&args["uniqueId"])?;
    if id != 0 && !dex.creatures.contains_key(&id) {
        return Err(missing_creature(id));
    }
    dex.following_creature_unique_id = id;
    Ok(
        json!({"code": OK, "followingCreatureUniqueId": id, "followingCreatureTemplateId": following_template(dex)}),
    )
}

pub(super) fn set_squads(dex: &mut Dex, content: &Content<'_>, args: &Value) -> RuleResult<Value> {
    let squads = array(args, "squads")?;
    let limit = content.limit("TeamSlots")?;
    let slots = content.limit("TeamSize")?;
    RuleError::reject_if(squads.len() > limit, "奇象编队数超出上限")?;
    let mut updated = BTreeMap::new();
    for squad in squads {
        let index = integer(squad, "squadIdx")?;
        let position = usize::try_from(index)
            .ok()
            .filter(|index| *index < limit)
            .or_bad_request("奇象编队编号无效")?;
        let members = array(squad, "slot")?;
        let slot = checked_slots(dex, content, members, slots)?;
        let squad = Squad {
            squad_idx: position,
            slot,
        };
        RuleError::reject_if(updated.insert(position, squad).is_some(), "重复的奇象编队")?;
    }
    let mut all: BTreeMap<_, _> = std::mem::take(&mut dex.squads)
        .into_iter()
        .map(|squad| (squad.squad_idx, squad))
        .collect();
    all.append(&mut updated);
    dex.squads = all.into_values().collect();
    Ok(json!({"code": OK, "squads": dex.squads}))
}

fn checked_slots(
    dex: &Dex,
    content: &Content<'_>,
    members: &[Value],
    slots: usize,
) -> RuleResult<Vec<Slot>> {
    let mut ids = BTreeSet::new();
    let mut positions = BTreeSet::new();
    let mut slot = Vec::new();
    for member in members {
        let index = usize::try_from(integer(member, "slotIdx")?)
            .ok()
            .filter(|index| *index < slots)
            .or_bad_request("奇象编队位置无效")?;
        let unique = id(&member["creatureUniqueId"])?;
        RuleError::reject_if(!positions.insert(index), "重复的奇象编队位置")?;
        if unique == 0 {
            continue;
        }
        if !dex.creatures.contains_key(&unique) {
            return Err(missing_creature(unique));
        }
        RuleError::reject_if(!ids.insert(unique), "同一奇象生物重复编队")?;
        slot.push(Slot {
            slot_idx: index,
            creature_unique_id: unique,
        });
    }
    let rarity = slot
        .iter()
        .filter_map(|slot| dex.creatures.get(&slot.creature_unique_id))
        .map(|creature| creature.rarity)
        .sum::<i64>();
    RuleError::reject_if(
        rarity > content.limit("MaxTeamRarityCount")? as i64,
        "奇象编队珍奇度超出上限",
    )?;
    Ok(slot)
}

pub(super) fn preset_exchange(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let wanting = integer(args, "wanting")?;
    let giving = id(&args["giving"])?;
    if wanting == 0 && giving == 0 {
        dex.trade = None;
    } else {
        RuleError::reject_if(
            int_value(content.module, "CreatureData", wanting).is_none(),
            "想交换的奇象种类不存在",
        )?;
        if !dex.creatures.contains_key(&giving) {
            return Err(missing_creature(giving));
        }
        dex.trade = Some(Trade {
            wanting,
            giving,
            timestamp: millis(now),
        });
    }
    Ok(json!({"code": OK, "trade": dex.trade}))
}

pub fn prepare_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    args: &Value,
) -> RuleResult<Value> {
    let dex = load_dex(state.get(STATE).as_ref())?;
    let outgoing = id(&args["outgoing"])?;
    let creature = dex
        .creatures
        .get(&outgoing)
        .ok_or_else(|| missing_creature(outgoing))?;
    let content = Content::load(package)?;
    let want = args["requirePreset"].as_bool().unwrap_or_default();
    let friends_only = state.get_i64(&["dnExt", "arkhub", "settings", "5"]) == Some(0);
    RuleError::reject_if(
        want && friends_only && args["isFriend"] != true,
        "对方仅接受好友交换请求",
    )?;
    if creature.liked
        || (want
            && !dex.trade.as_ref().is_some_and(|trade| {
                trade.giving == outgoing
                    && Some(trade.wanting) == args["incoming"]["templateId"].as_i64()
            }))
    {
        return Err(RuleError::bad_request("奇象数据交换条件已变化"));
    }
    let species = dex
        .collection
        .get(&creature.template_id)
        .or_internal("奇象个体缺少图鉴记录")?;
    let ttl = content.limit("TradeRequestTime")?;
    Ok(json!({"creature": creature, "species": species, "ttl": ttl}))
}

pub fn apply_exchange(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let saved = state.get(STATE);
    let mut dex = load_dex(saved.as_ref())?;
    let mut creature = Creature::deserialize(&args["incoming"]["creature"])
        .map_err(|err| RuleError::internal(err.to_string()))?;
    let mut species = Species::deserialize(&args["incoming"]["species"])
        .map_err(|err| RuleError::internal(err.to_string()))?;
    species.active = now >= PHASE_TWO
        && int_value(
            Content::load(package)?.module,
            "CreatureData",
            creature.template_id,
        )
        .or_internal("交易奇象缺少物种配置")?
        .require_bool("UpWeightTagIsShow")?;
    let mut change = delete_creatures(&mut dex, &json!({"uniqueIds": [args["outgoing"]]}))?;
    dex.sequence = dex.sequence.checked_add(1).or_internal("奇象编号耗尽")?;
    creature.unique_id = dex
        .sequence
        .checked_add(INSTANCE_BASE)
        .filter(|id| *id <= MAX_JSON_ID)
        .or_internal("奇象编号耗尽")?;
    creature.source_uid = super::super::text(args, "sourceUid")?.to_owned();
    creature.liked = false;
    species.personas = BTreeSet::from([creature.persona]);
    change["alteredCreatures"] = json!([creature]);
    dex.collect_creature(creature, species);
    change["trade"] = json!(dex.trade);
    save_dex(state, dex, saved.as_ref())?;
    progress::refresh(state, package, now)?;
    Ok(change)
}
