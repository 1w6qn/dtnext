use crate::reset::{game_day_key, game_day_start_from_key, latest_game_day_start};
use super::*;

pub(super) fn shop_info(dex: &Dex, content: &Content<'_>, now: i64) -> Result<Value, RuleError> {
    let stock = shelf(content, now)?;
    Ok(json!({"code": OK, "shopId": "ARKDUEL", "shopInfo": {
        "nextRefreshTs": millis(game_day_start_from_key(game_day_key(now) + 1)),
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
    let mut rng = SeededRng::new(game_day_key(now) as u64);
    let mut ids = vec![5004, 5005, 5006];
    let last_lure = if now >= super::super::PHASE_TWO {
        5012
    } else {
        5011
    };
    for mut pool in [
        (5007..=last_lure).collect::<Vec<_>>(),
        (5014..=5021).collect(),
    ] {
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
            // 国服 2026 夏日嘉年华，PRTS 奇象记录。价格和库存由货架下发。
            let (price, stock) = match id {
                5004 => (40, 99),
                5005 => (60, 99),
                5006 | 5016 => (250, 2),
                5012 => (250, 1),
                5014 => (40, 5),
                _ => (60, 5),
            };
            Ok(Product { id, price, stock })
        })
        .collect()
}

fn sold(dex: &Dex, now: i64, id: i64) -> i64 {
    if dex.sold_day == Some(game_day_key(now)) {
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
    if dex.sold_day != Some(game_day_key(now)) {
        dex.sold_day = Some(game_day_key(now));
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
    let mut removed_lure = None;
    let pheromone = if effect.summon {
        if count != 1 {
            return Ok(json!({"code": 606}));
        }
        let map_id = integer(args, "mapId")?;
        if capture_map(map_id).is_err() {
            return Ok(json!({"code": 609}));
        }
        let spawn_id = super::id(&args["spawnId"])?;
        let expires_at = integer(args, "expiresAt")?;
        if spawn_id == 0 || spawn_id > MAX_JSON_ID || expires_at <= now {
            return Err(RuleError::internal("信息素生成编号或有效期无效"));
        }
        let encounter = create_encounter(dex, content, args, now, uid, Some(effect))?;
        let Some(encounter) = encounter else {
            return Ok(json!({"code": 608}));
        };
        let creature = &encounter.creatures[0];
        Some(Pheromone {
            id: spawn_id,
            map_id,
            expires_at,
            template_id: creature.template_id,
            persona: creature.persona,
        })
    } else {
        if dex
            .encounter
            .as_ref()
            .is_some_and(|encounter| encounter.battle_id.is_some())
        {
            return Ok(json!({"code": 606}));
        }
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
        removed_lure = dex
            .active_lure
            .as_ref()
            .map(|lure| lure.item_id)
            .filter(|old| *old != id);
        dex.active_lure = Some(ActiveLure { item_id: id, uses });
        if dex
            .encounter
            .as_ref()
            .is_some_and(|encounter| !encounter.guide)
        {
            dex.encounter = None;
        }
        None
    };
    dex.items.insert(id, owned - count);
    Ok(
        json!({"code": OK, "itemId": id, "itemCount": owned - count, "coin": dex.coin, "pheromone": pheromone,
            "activeLure": dex.active_lure, "removedLureId": removed_lure}),
    )
}

pub(super) fn daily_supply(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
) -> Result<Value, RuleError> {
    if dex.supply_day.is_some_and(|day| day >= game_day_key(now)) {
        return Ok(json!({"code": OK, "coin": dex.coin, "claimed": false}));
    }
    let (rewards, item_changes) = content.grant_configured_reward(dex, "reward_daily_task_01")?;
    dex.supply_day = Some(game_day_key(now));
    dex.supply_days = dex.supply_days.saturating_add(1);
    if now >= super::super::PHASE_TWO {
        dex.phase_two_supply_days = dex.phase_two_supply_days.saturating_add(1);
    }
    Ok(json!({
        "code": OK, "coin": dex.coin, "claimed": true, "itemChanges": item_changes, "rewards": rewards,
        "dailyTaskTs": latest_game_day_start(now),
    }))
}

pub(super) fn delete_creatures(dex: &mut Dex, args: &Value) -> Result<Value, RuleError> {
    let ids = array(args, "uniqueIds")?
        .iter()
        .map(id)
        .collect::<Result<BTreeSet<_>, _>>()?;
    if ids.is_empty() {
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
        json!({"code": OK, "deletedCreatureIds": ids, "squads": dex.squads, "followingCreatureUniqueId": dex.following_creature_unique_id,
            "followingCreatureTemplateId": following_template(dex)}),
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
    Ok(
        json!({"code": OK, "followingCreatureUniqueId": id, "followingCreatureTemplateId": following_template(dex)}),
    )
}

pub(super) fn set_squads(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
) -> Result<Value, RuleError> {
    let squads = array(args, "squads")?;
    let limit = content.limit("TeamSlots")?;
    let slots = content.limit("TeamSize")?;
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
        let rarity = slot
            .iter()
            .filter_map(|slot| dex.creatures.get(&slot.creature_unique_id))
            .map(|creature| creature.rarity)
            .sum::<i64>();
        if rarity > content.limit("MaxTeamRarityCount")? as i64 {
            return Err(RuleError::bad_request("奇象编队珍奇度超出上限"));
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

pub(super) fn join_duel(
    dex: &mut Dex,
    content: &Content<'_>,
    now: i64,
    args: &Value,
    uid: &str,
    nickname: &str,
) -> Result<Value, RuleError> {
    let mode = args["modeType"].as_i64().unwrap_or_default();
    let option = args["optionId"].as_i64().unwrap_or(0);
    let map = integer(args, "mapId")?;
    let target = args["tableId"]
        .as_i64()
        .or_else(|| args["targetId"].as_i64());
    let hall = map == -1_520_665_757;
    let direct = values(content.module, "ModeData").find(|row| row.i64("ModeNumId") == Some(mode));
    let duel_table = target
        .and_then(|id| int_value(content.activity, "InteractiveUnitData", id))
        .filter(|row| row.i64("ActorType") == Some(2) && row.i64("SceneId") == Some(map))
        .and_then(|row| row.str("ActorParam"))
        .and_then(|key| string_entry(content.module, "ModeData", key)?.table("Value"));
    let duel_config = int_value(content.module, "NpcBattleParamData", option)
        .or_else(|| target.and_then(|id| int_value(content.module, "NpcBattleParamData", id)));
    let mut npc_battle_id = 0;
    let mode_config = if args.get("tableId").is_some() {
        duel_table
    } else if direct.is_some_and(|row| row.bool("IsMultiplayer") == Some(true)) {
        direct.filter(|row| {
            hall && (row.bool("IsMatching") == Some(true)
                || duel_table.and_then(|table| table.i64("ModeNumId")) == Some(mode))
        })
    } else if let Some(config) = duel_config {
        npc_battle_id = config.i64("NpcBattleId").unwrap_or_default();
        let expected_map = match npc_battle_id {
            1..=6 => -1_520_665_757,
            7 | 10 => -820_616_879,
            8 => -820_813_487,
            9 => PROTECTED_MAP,
            _ => return Ok(json!({"code": 301})),
        };
        if map != expected_map {
            return Ok(json!({"code": 301}));
        }
        config
            .str("ModeId")
            .and_then(|key| string_entry(content.module, "ModeData", key)?.table("Value"))
    } else {
        direct.filter(|row| hall && matches!(row.i64("ModeNumId"), Some(1..=3)))
    };
    let Some(mode_config) = mode_config else {
        return Ok(json!({"code": 301}));
    };
    let mode = mode_config
        .i64("ModeNumId")
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少编号"))?;
    let multiplayer = mode_config.bool("IsMultiplayer").unwrap_or_default();
    let sequence = dex
        .sequence
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("奇象对局编号耗尽"))?;
    let battle_id = sequence
        .checked_add(INSTANCE_BASE)
        .filter(|id| *id <= MAX_JSON_ID)
        .ok_or_else(|| RuleError::internal("奇象对局编号耗尽"))?;
    let mut rng = request_rng(args, now, battle_id, uid)?;
    let stage = mode_config
        .list("StageIds")
        .filter(|list| list.len() > 0)
        .and_then(|list| list.str(random_index(&mut rng, list.len())))
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少关卡"))?;
    let npc_count = mode_config
        .i64("BattleNpcCount")
        .unwrap_or_default()
        .clamp(0, 3) as usize;
    let mut opponents = Vec::with_capacity(npc_count);
    let mut selected = BTreeSet::new();
    for _ in 0..npc_count {
        let npc = match npc_battle_id {
            4 => int_value(content.module, "NpcInfoData", 1),
            5..=10 => int_value(content.module, "NpcInfoData", npc_battle_id),
            _ => weighted(
                &mut rng,
                values(content.module, "NpcInfoData").filter_map(|row| {
                    let id = row.i64("NpcId")?;
                    let weight = usize::try_from(row.i64("NpcProb")?).ok()?;
                    (!selected.contains(&id) && weight > 0).then_some((weight, row))
                }),
            ),
        }
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少对手"))?;
        let npc_id = npc
            .i64("NpcId")
            .ok_or_else(|| RuleError::internal("奇象拟合对手缺少编号"))?;
        let group = npc
            .str("StrategyGroupId")
            .and_then(|group| string_entry(content.module, "NpcDuelStrategyData", group))
            .ok_or_else(|| RuleError::internal("奇象拟合对手缺少策略组"))?;
        let strategy = weighted(
            &mut rng,
            values(group, "Value").filter_map(|row| {
                let weight = usize::try_from(row.i64("Weight")?).ok()?;
                Some((weight, row.str("StrategyId")?))
            }),
        )
        .ok_or_else(|| RuleError::internal("奇象拟合对手缺少策略"))?;
        selected.insert(npc_id);
        opponents.push(json!({"npcId": npc_id, "strategyId": strategy}));
    }
    let index = integer(args, "squadIdx")?;
    let members = dex
        .squads
        .iter()
        .find(|squad| squad.squad_idx as i64 == index)
        .into_iter()
        .flat_map(|squad| &squad.slot)
        .filter_map(|slot| dex.creatures.get(&slot.creature_unique_id))
        .collect::<Vec<_>>();
    if members.len() != content.limit("TeamSize")?
        || members.iter().map(|creature| creature.rarity).sum::<i64>()
            > content.limit("MaxTeamRarityCount")? as i64
    {
        return Ok(json!({"code": 301}));
    }
    let creatures = members.into_iter().map(brief).collect::<Vec<_>>();
    let seed = (rng.next_f64() * f64::from(i32::MAX)) as u32;
    let max_rounds = mode_config
        .i64("MaxRoundNumber")
        .filter(|&rounds| rounds > 0)
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少有效轮数"))?;
    let character_limit = mode_config
        .i64("CharacterLimit")
        .filter(|&limit| limit >= 0)
        .ok_or_else(|| RuleError::internal("奇象拟合模式缺少有效上场人数"))?;
    let loading_ms = millis(content.limit("MaxLoadingTime")? as i64);
    let prepare_ms = millis(content.limit("DeployPhaseTime")? as i64);
    let battle_ms = millis(content.limit("BattlePhaseTimeMax")? as i64);
    if !multiplayer {
        dex.sequence = sequence;
        dex.pending_duel = Some(PendingDuel {
            battle_id,
            mode,
            npc_battle_id,
        });
    }
    Ok(json!({
        "code": OK, "duelId": format!("{uid}:{battle_id}"), "battleId": battle_id,
        "stageId": stage, "modeType": mode, "maxRounds": max_rounds, "randSeed": seed,
        "players": [{"uid": uid, "nickname": nickname, "creatures": creatures}],
        "loadingMs": loading_ms, "prepareMs": prepare_ms, "battleMs": battle_ms,
        "npcInfo": opponents, "multiplayer": multiplayer,
        "matching": mode_config.bool("IsMatching").unwrap_or_default(),
        "playersRequired": mode_config.i64("NumMax"), "characterLimit": character_limit,
    }))
}

pub(super) fn settle_duel(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
    multiplayer: bool,
    uid: &str,
) -> Result<(Value, Option<i64>), RuleError> {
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
        return Ok((result.clone(), None));
    }
    let npc_battle_id = if multiplayer {
        None
    } else {
        let Some(duel) = dex
            .pending_duel
            .as_ref()
            .filter(|duel| duel.battle_id == battle_id && duel.mode == mode)
        else {
            return Ok((json!({"code": 305}), None));
        };
        let npc_id = duel.npc_battle_id;
        dex.pending_duel = None;
        (win && npc_id != 0).then_some(npc_id)
    };
    let unlocked_guide = match npc_battle_id {
        Some(4) => Some("arkdex_battle_guide"),
        Some(5) if !dex.glimmer_unlocked => {
            dex.glimmer_unlocked = true;
            Some("area_2_guard")
        }
        Some(6) if !dex.protected_unlocked => {
            dex.protected_unlocked = true;
            Some("area_3_guard")
        }
        _ => None,
    };
    let reward = if win { 15 } else { 7 };
    let drop_seed = win.then(|| player_seed(uid, battle_id ^ u64::from_le_bytes(*b"arkduel!")));
    let (rewards, item_changes) = content.grant_settlement_rewards(dex, reward, drop_seed)?;
    dex.duel_count = dex.duel_count.saturating_add(1);
    let result = json!({
        "code": OK, "battleId": battle_id, "coin": dex.coin, "reward": reward,
        "rewards": rewards, "itemChanges": item_changes, "unlockedGuide": unlocked_guide
    });
    dex.last_duel_settlement = Some(result.clone());
    Ok((result, npc_battle_id))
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
