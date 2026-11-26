use super::*;

pub(super) fn shop_info(dex: &Dex, content: &Content<'_>, now: i64) -> Result<Value, RuleError> {
    let stock = shelf(content, now)?;
    Ok(json!({"code": OK, "shopId": "ARKDUEL", "shopInfo": {
        "nextRefreshTs": millis((game_day(now) + 1) * 86_400 - 4 * 3600),
        "items": stock.iter().enumerate().map(|(index, item)| json!({
            "index": index + 1, "itemId": item.id, "price": item.price,
            "count": item.stock.saturating_sub(sold(dex, now, item.id)),
        })).collect::<Vec<_>>()
    }}))
}

struct Product {
    id: i64,
    price: i64,
    stock: i64,
}

fn shelf(content: &Content<'_>, now: i64) -> Result<Vec<Product>, RuleError> {
    let mut rng = SeededRng::new(game_day(now) as u64);
    let mut ids = vec![5004, 5005, 5006];
    for mut pool in [(5007..=5011).collect::<Vec<_>>(), (5014..=5021).collect()] {
        for _ in 0..2 {
            let index = random_index(&mut rng, pool.len());
            ids.push(pool.remove(index));
        }
    }
    ids.into_iter()
        .map(|id| {
            if content.item(id).is_none() {
                return Err(RuleError::internal("奇象商店商品缺少内容包记录"));
            }
            // 价格和库存由网关货架下发，活动内容包只包含道具本身。
            let (price, stock) = match id {
                5004 => (40, 99),
                5005 => (60, 99),
                5006 => (250, 2),
                _ => (60, 5),
            };
            Ok(Product { id, price, stock })
        })
        .collect()
}

fn sold(dex: &Dex, now: i64, id: i64) -> i64 {
    if dex.sold_day == Some(game_day(now)) {
        dex.sold.get(&id).copied().unwrap_or(0)
    } else {
        0
    }
}

pub(super) fn buy_item(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let index = integer(args, "index")?;
    let count = count(args)?;
    let stock = shelf(content, now)?;
    let Some(item) = index
        .checked_sub(1)
        .and_then(|n| usize::try_from(n).ok())
        .and_then(|index| stock.get(index))
    else {
        return Ok(json!({"code": 602}));
    };
    let sold = sold(dex, now, item.id);
    if count > item.stock - sold {
        return Ok(json!({"code": 604}));
    }
    let price = item.price * count;
    if dex.coin < price {
        return Ok(json!({"code": 603}));
    }
    let owned = dex.items.get(&item.id).copied().unwrap_or(0);
    let limit = content
        .item(item.id)
        .and_then(|item| item.i64("StackLimit"))
        .filter(|limit| *limit > 0)
        .unwrap_or(i64::MAX);
    let Some(new) = owned.checked_add(count).filter(|new| *new <= limit) else {
        return Ok(json!({"code": 605}));
    };
    if dex.sold_day != Some(game_day(now)) {
        dex.sold_day = Some(game_day(now));
        dex.sold.clear();
    }
    dex.sold.insert(item.id, sold + count);
    dex.coin -= price;
    dex.items.insert(item.id, new);
    Ok(
        json!({"code": OK, "index": index, "itemId": item.id, "count": count, "price": price, "currentCoin": dex.coin, "itemCount": new}),
    )
}

pub(super) fn use_item(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
) -> Result<Value, RuleError> {
    let id = integer(args, "itemId")?;
    let count = count(args)?;
    let owned = dex.items.get(&id).copied().unwrap_or(0);
    if owned < count {
        return Ok(json!({"code": 606}));
    }
    let Some(effect) = item_effect(content, id)? else {
        return Ok(json!({"code": 606}));
    };
    let encounter = if effect.summon {
        if count != 1 || dex.encounter.is_some() {
            return Ok(json!({"code": 606}));
        }
        let encounter = create_encounter(dex, content, args, now, uid, Some(effect))?;
        let Some(encounter) = encounter else {
            return Ok(json!({"code": 608}));
        };
        let info = battle_info(&encounter);
        dex.encounter = Some(encounter);
        Some(info)
    } else {
        let prior = dex
            .active_lure
            .as_ref()
            .filter(|lure| lure.item_id == id)
            .map_or(0, |lure| lure.uses);
        let uses = effect
            .uses
            .checked_mul(count)
            .and_then(|uses| uses.checked_add(prior))
            .ok_or_else(|| RuleError::bad_request("诱引剂次数超出上限"))?;
        let limit = content
            .item(id)
            .and_then(|item| item.i64("MaxEffectCount"))
            .filter(|limit| *limit > 0)
            .unwrap_or(i64::MAX);
        if uses > limit {
            return Ok(json!({"code": 606}));
        }
        dex.active_lure = Some(ActiveLure { item_id: id, uses });
        None
    };
    dex.items.insert(id, owned - count);
    Ok(
        json!({"code": OK, "itemId": id, "itemCount": owned - count, "coin": dex.coin, "battleInfo": encounter}),
    )
}

pub(super) fn daily_supply(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
) -> Result<Value, RuleError> {
    if dex.supply_day.is_some_and(|day| day >= game_day(now)) {
        return Ok(json!({"code": OK, "coin": dex.coin, "claimed": false}));
    }
    if content.item(GOLD_ID).is_none() {
        return Err(RuleError::internal("活动兑换券缺少内容包记录"));
    }
    dex.supply_day = Some(game_day(now));
    dex.supply_days = dex.supply_days.saturating_add(1);
    if now >= super::super::PHASE_TWO {
        dex.phase_two_supply_days = dex.phase_two_supply_days.saturating_add(1);
    }
    dex.coin = dex.coin.saturating_add(100);
    Ok(json!({"code": OK, "coin": dex.coin, "claimed": true, "reward": 100}))
}

pub(super) fn delete_creatures(dex: &mut Dex, args: &Value) -> Result<Value, RuleError> {
    let ids = array(args, "uniqueIds")?
        .iter()
        .map(id)
        .collect::<Result<BTreeSet<_>, _>>()?;
    if ids.is_empty() || ids.len() > 100 {
        return Err(RuleError::bad_request("无效的奇象生物列表"));
    }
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
        json!({"code": OK, "deletedCreatureIds": ids, "squads": dex.squads, "followingCreatureUniqueId": dex.following_creature_unique_id}),
    )
}

pub(super) fn set_like(dex: &mut Dex, args: &Value) -> Result<Value, RuleError> {
    let id = id(&args["uniqueId"])?;
    let creature = dex
        .creatures
        .get_mut(&id)
        .ok_or_else(|| missing_creature(id))?;
    creature.liked = args["liked"]
        .as_bool()
        .ok_or_else(|| RuleError::bad_request("缺少收藏状态"))?;
    Ok(json!({"code": OK, "alteredCreatures": [creature]}))
}

pub(super) fn set_following(dex: &mut Dex, args: &Value) -> Result<Value, RuleError> {
    let id = id(&args["uniqueId"])?;
    if id != 0 && !dex.creatures.contains_key(&id) {
        return Err(missing_creature(id));
    }
    dex.following_creature_unique_id = id;
    Ok(json!({"code": OK, "followingCreatureUniqueId": id}))
}

pub(super) fn set_squads(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
) -> Result<Value, RuleError> {
    let squads = array(args, "squads")?;
    let limit = content.limit("TotalSquadCnt")?;
    let slots = content.limit("TeamSlots")?;
    if squads.len() > limit {
        return Err(RuleError::bad_request("奇象编队数超出上限"));
    }
    let mut updated = BTreeMap::new();
    for squad in squads {
        let index = integer(squad, "squadIdx")?;
        let position = usize::try_from(index)
            .ok()
            .filter(|index| *index < limit)
            .ok_or_else(|| RuleError::bad_request("奇象编队编号无效"))?;
        let members = array(squad, "slot")?;
        let mut ids = BTreeSet::new();
        let mut positions = BTreeSet::new();
        let mut slot = Vec::new();
        for member in members {
            let index = usize::try_from(integer(member, "slotIdx")?)
                .ok()
                .filter(|index| *index < slots)
                .ok_or_else(|| RuleError::bad_request("奇象编队位置无效"))?;
            let unique = id(&member["creatureUniqueId"])?;
            if !positions.insert(index) {
                return Err(RuleError::bad_request("重复的奇象编队位置"));
            }
            if unique == 0 {
                continue;
            }
            if !dex.creatures.contains_key(&unique) {
                return Err(missing_creature(unique));
            }
            if !ids.insert(unique) {
                return Err(RuleError::bad_request("同一奇象生物重复编队"));
            }
            slot.push(Slot {
                slot_idx: index,
                creature_unique_id: unique,
            });
        }
        if updated
            .insert(
                position,
                Squad {
                    squad_idx: position,
                    slot,
                },
            )
            .is_some()
        {
            return Err(RuleError::bad_request("重复的奇象编队"));
        }
    }
    let mut all: BTreeMap<_, _> = std::mem::take(&mut dex.squads)
        .into_iter()
        .map(|squad| (squad.squad_idx, squad))
        .collect();
    all.append(&mut updated);
    dex.squads = all.into_values().collect();
    Ok(json!({"code": OK, "squads": dex.squads}))
}

pub(super) fn npc_duel(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
    nickname: &str,
) -> Result<Value, RuleError> {
    let mode = integer(args, "modeType")?;
    let option = args["optionId"].as_i64().unwrap_or(0);
    let target = args["targetId"].as_i64().unwrap_or(0);
    let config = int_value(content.module, "NpcBattleParamData", option)
        .or_else(|| int_value(content.module, "NpcBattleParamData", target));
    let explicit =
        values(content.module, "ModeData").find(|row| row.i64("ModeNumId") == Some(mode));
    let mode_config = explicit
        .filter(|row| row.bool("IsMultiplayer").unwrap_or_default())
        .or_else(|| {
            config
                .and_then(|row| row.str("ModeId"))
                .and_then(|key| string_entry(content.module, "ModeData", key)?.table("Value"))
        })
        .or(explicit);
    let Some(mode_config) = mode_config else {
        return Ok(json!({"code": 301}));
    };
    let multiplayer = mode_config.bool("IsMultiplayer").unwrap_or_default();
    let stage = mode_config
        .list("StageIds")
        .and_then(|list| list.str(0))
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少关卡"))?;
    let npc_count = mode_config
        .i64("BattleNpcCount")
        .unwrap_or_default()
        .clamp(0, 3) as usize;
    let mut opponents = Vec::new();
    if npc_count > 0 {
        let selected = int_value(content.module, "NpcInfoData", target)
            .or_else(|| int_value(content.module, "NpcInfoData", option));
        for npc in selected.into_iter().chain(
            values(content.module, "NpcInfoData")
                .filter(|row| row.i64("NpcProb").unwrap_or_default() > 0),
        ) {
            let npc_id = npc.i64("NpcId").unwrap_or_default();
            if opponents.iter().any(|row: &Value| row["npcId"] == npc_id) {
                continue;
            }
            let strategy = npc
                .str("StrategyGroupId")
                .and_then(|group| string_entry(content.module, "NpcDuelStrategyData", group))
                .and_then(|group| values(group, "Value").next())
                .and_then(|row| row.str("StrategyId"));
            if let Some(strategy) = strategy {
                opponents.push(json!({"npcId": npc_id, "strategyId": strategy}));
            }
            if opponents.len() == npc_count {
                break;
            }
        }
        if opponents.len() != npc_count {
            return Err(RuleError::internal("奇象拟合模式缺少对手或策略"));
        }
    }
    let index = args["squadIdx"].as_u64().unwrap_or_default();
    let creatures = dex
        .squads
        .iter()
        .find(|squad| squad.squad_idx as u64 == index)
        .into_iter()
        .flat_map(|squad| &squad.slot)
        .filter_map(|slot| dex.creatures.get(&slot.creature_unique_id))
        .map(brief)
        .collect::<Vec<_>>();
    if creatures.is_empty() {
        return Ok(json!({"code": 301}));
    }
    let sequence = dex
        .sequence
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("奇象对局编号耗尽"))?;
    let battle_id = sequence
        .checked_add(INSTANCE_BASE)
        .filter(|id| *id <= MAX_JSON_ID)
        .ok_or_else(|| RuleError::internal("奇象对局编号耗尽"))?;
    let seed = (request_rng(args, now, battle_id, uid)?.next_f64() * f64::from(u32::MAX)) as u32;
    let constants = content.module.table("DexConstData");
    let seconds = |field| {
        constants
            .and_then(|row| row.i64(field))
            .filter(|&value| value > 0)
            .unwrap_or(60)
    };
    if !multiplayer {
        dex.sequence = sequence;
        dex.pending_duel = Some(PendingDuel {
            battle_id,
            mode,
            unlock_protected: mode_config.i64("ModeNumId") == Some(11),
        });
    }
    Ok(
        json!({"code": OK, "duelId": format!("{uid}:{battle_id}"), "battleId": battle_id, "stageId": stage, "modeType": mode,
        "maxRounds": mode_config.i64("MaxRoundNumber").unwrap_or(1).max(1), "randSeed": seed,
        "players": [{"uid": uid, "nickname": nickname, "creatures": creatures}],
        "loadingMs": millis(seconds("MaxLoadingTime")), "prepareMs": millis(seconds("DeployPhaseTime")),
        "battleMs": millis(seconds("BattlePhaseTimeMax")), "npcInfo": opponents,
        "multiplayer": multiplayer, "matching": mode_config.bool("IsMatching").unwrap_or_default(),
        "playersRequired": mode_config.i64("NumMax"), "characterLimit": mode_config.i64("CharacterLimit")}),
    )
}

pub(super) fn settle_duel(dex: &mut Dex, args: &Value) -> Result<Value, RuleError> {
    let battle_id = id(&args["battleId"])?;
    let mode = integer(args, "modeType")?;
    let win = args["win"]
        .as_bool()
        .ok_or_else(|| RuleError::bad_request("缺少拟合对局结果"))?;
    if let Some(result) = dex
        .last_duel_settlement
        .as_ref()
        .filter(|row| row["battleId"] == battle_id)
    {
        return Ok(result.clone());
    }
    let Some(duel) = dex
        .pending_duel
        .as_ref()
        .filter(|duel| duel.battle_id == battle_id && duel.mode == mode)
    else {
        return Ok(json!({"code": 305}));
    };
    if win && duel.unlock_protected {
        dex.protected_unlocked = true;
    }
    let reward = if win { 15 } else { 7 };
    dex.pending_duel = None;
    dex.coin = dex.coin.saturating_add(reward);
    dex.duel_count = dex.duel_count.saturating_add(1);
    let result = json!({"code": OK, "battleId": battle_id, "coin": dex.coin, "reward": reward, "rewards": [{"id": GOLD_ID, "count": reward}]});
    dex.last_duel_settlement = Some(result.clone());
    Ok(result)
}

pub(super) fn preset_exchange(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let wanting = integer(args, "wanting")?;
    let giving = id(&args["giving"])?;
    if wanting == 0 && giving == 0 {
        dex.trade = None;
    } else {
        if int_value(content.module, "CreatureData", wanting).is_none() {
            return Err(RuleError::bad_request("想交换的奇象种类不存在"));
        }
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
