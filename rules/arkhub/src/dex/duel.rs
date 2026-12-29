use super::*;

/// 两种对局共用上场条件和跨回合消耗记录。
#[derive(Clone)]
pub struct DuelLineup {
    available: BTreeSet<u64>,
    used: BTreeSet<u64>,
    deployed: Vec<(u64, u64, u64)>,
    limit: usize,
}

impl DuelLineup {
    pub fn new(available: impl IntoIterator<Item = u64>, limit: usize) -> Self {
        Self {
            available: available.into_iter().collect(),
            used: BTreeSet::new(),
            deployed: Vec::new(),
            limit,
        }
    }

    pub fn prepare<E>(
        &mut self,
        slots: impl IntoIterator<Item = Result<(u64, u64, u64), E>>,
    ) -> Result<bool, E> {
        let mut deployed = Vec::new();
        for slot in slots {
            let (id, row, column) = slot?;
            if deployed.len() >= self.limit
                || !self.available.contains(&id)
                || self.used.contains(&id)
                || row > i32::MAX as u64
                || column > i32::MAX as u64
                || deployed
                    .iter()
                    .any(|&(other, r, c)| id == other || (row, column) == (r, c))
            {
                return Ok(false);
            }
            deployed.push((id, row, column));
        }
        self.deployed = deployed;
        Ok(true)
    }

    pub fn deployed(&self) -> &[(u64, u64, u64)] {
        &self.deployed
    }
    pub fn used(&self) -> impl Iterator<Item = u64> + '_ {
        self.used.iter().copied()
    }

    pub fn next_round(&mut self) {
        self.used
            .extend(self.deployed.drain(..).map(|(id, _, _)| id));
    }
}

pub(super) fn cancel(dex: &mut Dex, args: &Value) -> Value {
    if dex
        .pending_duel
        .as_ref()
        .is_some_and(|duel| Some(duel.battle_id) == args["battleId"].as_u64())
    {
        dex.pending_duel = None;
    }
    json!({"code": OK})
}

struct Mode<'a> {
    config: Record<'a>,
    npc_battle_id: i64,
}

fn resolve_mode<'a>(content: &Content<'a>, args: &Value) -> RuleResult<Option<Mode<'a>>> {
    let mode = args["modeType"].i64_or_zero();
    let option = args["optionId"].i64_or_zero();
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
        npc_battle_id = config.require_i64("NpcBattleId")?;
        let expected_map = match npc_battle_id {
            1..=6 => -1_520_665_757,
            7 | 10 => -820_616_879,
            8 => -820_813_487,
            9 => PROTECTED_MAP,
            _ => return Ok(None),
        };
        if map != expected_map {
            return Ok(None);
        }
        config
            .str("ModeId")
            .and_then(|key| string_entry(content.module, "ModeData", key)?.table("Value"))
    } else {
        direct.filter(|row| hall && matches!(row.i64("ModeNumId"), Some(1..=3)))
    };
    Ok(mode_config.map(|config| Mode {
        config,
        npc_battle_id,
    }))
}

fn opponents(
    content: &Content<'_>,
    mode_config: Record<'_>,
    npc_battle_id: i64,
    rng: &mut SeededRng,
) -> RuleResult<Vec<Value>> {
    let npc_count = mode_config.require_i64("BattleNpcCount")?.clamp(0, 3) as usize;
    let mut opponents = Vec::with_capacity(npc_count);
    let mut selected = BTreeSet::new();
    for _ in 0..npc_count {
        let npc = match npc_battle_id {
            4 => int_value(content.module, "NpcInfoData", 1),
            5..=10 => int_value(content.module, "NpcInfoData", npc_battle_id),
            _ => weighted(
                rng,
                values(content.module, "NpcInfoData").filter_map(|row| {
                    let id = row.i64("NpcId")?;
                    let weight = usize::try_from(row.i64("NpcProb")?).ok()?;
                    (!selected.contains(&id) && weight > 0).then_some((weight, row))
                }),
            ),
        }
        .or_internal("奇象拟合模式缺少对手")?;
        let npc_id = npc.i64("NpcId").or_internal("奇象拟合对手缺少编号")?;
        let group = npc
            .str("StrategyGroupId")
            .and_then(|group| string_entry(content.module, "NpcDuelStrategyData", group))
            .or_internal("奇象拟合对手缺少策略组")?;
        let strategy = weighted(
            rng,
            values(group, "Value").filter_map(|row| {
                let weight = usize::try_from(row.i64("Weight")?).ok()?;
                Some((weight, row.str("StrategyId")?))
            }),
        )
        .or_internal("奇象拟合对手缺少策略")?;
        selected.insert(npc_id);
        opponents.push(json!({"npcId": npc_id, "strategyId": strategy}));
    }
    Ok(opponents)
}

fn squad_members(dex: &Dex, content: &Content<'_>, args: &Value) -> RuleResult<Option<Vec<Value>>> {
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
        return Ok(None);
    }
    Ok(Some(members.into_iter().map(brief).collect()))
}

pub(super) fn join(
    state: &mut PlayerState,
    dex: &mut Dex,
    package: Option<&Package>,
    now: i64,
    args: &Value,
    uid: &str,
) -> RuleResult<Value> {
    let nickname = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let content = Content::load(package)?;
    let Some(Mode {
        config: mode_config,
        npc_battle_id,
    }) = resolve_mode(&content, args)?
    else {
        return Ok(json!({"code": 301}));
    };
    let mode = mode_config
        .i64("ModeNumId")
        .or_internal("奇象拟合模式缺少编号")?;
    let multiplayer = mode_config.require_bool("IsMultiplayer")?;
    let sequence = dex
        .sequence
        .checked_add(1)
        .or_internal("奇象对局编号耗尽")?;
    let battle_id = sequence
        .checked_add(INSTANCE_BASE)
        .filter(|id| *id <= MAX_JSON_ID)
        .or_internal("奇象对局编号耗尽")?;
    let mut rng = request_rng(args, now, battle_id, uid)?;
    let stage = mode_config
        .list("StageIds")
        .filter(|list| list.len() > 0)
        .and_then(|list| list.str(random_index(&mut rng, list.len())))
        .or_internal("奇象拟合模式缺少关卡")?;
    let opponents = opponents(&content, mode_config, npc_battle_id, &mut rng)?;
    let Some(creatures) = squad_members(dex, &content, args)? else {
        return Ok(json!({"code": 301}));
    };
    let seed = (rng.next_f64() * f64::from(i32::MAX)) as u32;
    let max_rounds = mode_config
        .i64("MaxRoundNumber")
        .filter(|&rounds| rounds > 0)
        .or_internal("奇象拟合模式缺少有效轮数")?;
    let character_limit = mode_config
        .i64("CharacterLimit")
        .filter(|&limit| limit >= 0)
        .or_internal("奇象拟合模式缺少有效上场人数")?;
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
    let mut result = json!({
        "code": OK, "duelId": format!("{uid}:{battle_id}"), "battleId": battle_id,
        "stageId": stage, "modeType": mode, "maxRounds": max_rounds, "randSeed": seed,
        "players": [{"uid": uid, "nickname": nickname, "creatures": creatures}],
        "loadingMs": loading_ms, "prepareMs": prepare_ms, "battleMs": battle_ms,
        "npcInfo": opponents, "multiplayer": multiplayer,
        "matching": mode_config.require_bool("IsMatching")?,
        "playersRequired": mode_config.i64("NumMax"), "characterLimit": character_limit,
    });
    let player = &mut result["players"][0];
    player["nickNumber"] = state.get(&["status", "nickNumber"]).unwrap_or_default();
    player["level"] = json!(state.get_i64(&["status", "level"]).unwrap_or(1));
    player["avatar"] = state.get(&["status", "avatar"]).unwrap_or_default();
    player["outlook"] = state.get(super::super::HUB).unwrap_or_default();
    Ok(result)
}

pub(super) fn settle(
    state: &mut PlayerState,
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
    multiplayer: bool,
    uid: &str,
) -> RuleResult<Value> {
    let (mut result, npc_battle_id) = settle_duel(dex, content, args, multiplayer, uid)?;
    let Some(npc_battle_id) = npc_battle_id else {
        return Ok(result);
    };
    if let Some(id) = super::super::grant_npc_duel_pixel(state, content.package, npc_battle_id)? {
        result["npcPixelArt"] = json!(id);
    }
    if let Some(flag) = result["unlockedGuide"].as_str() {
        let path = ["dnExt", "arkhub", "guideFlags", flag];
        if state.get_i64_or_zero(&path) == 0 {
            state.set_i64(&path, 1)?;
        } else {
            result["unlockedGuide"] = Value::Null;
        }
    }
    dex.last_duel_settlement = Some(result.clone());
    Ok(result)
}

fn settle_duel(
    dex: &mut Dex,
    content: &Content<'_>,
    args: &Value,
    multiplayer: bool,
    uid: &str,
) -> RuleResult<(Value, Option<i64>)> {
    let battle_id = id(&args["battleId"])?;
    let mode = integer(args, "modeType")?;
    let win = args["win"].as_bool().or_bad_request("缺少拟合对局结果")?;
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
        Some(7) => Some("area_1_block"),
        Some(8) => Some("area_2_block"),
        Some(9) => Some("area_3_blcok"),
        Some(10) => Some("arkdex_mmkabi1"),
        _ => None,
    };
    let reward = if win { 15 } else { 7 };
    let drop_seed = win.then(|| player_seed(uid, battle_id ^ u64::from_le_bytes(*b"arkduel!")));
    let previous_coin = dex.coin;
    let (rewards, item_changes) =
        content.grant_settlement_rewards(dex, reward, "arkdex.duelBonus", drop_seed)?;
    dex.duel_count = dex.duel_count.saturating_add(1);
    let result = json!({
        "code": OK, "battleId": battle_id, "coin": dex.coin, "reward": dex.coin - previous_coin,
        "rewards": rewards, "itemChanges": item_changes, "unlockedGuide": unlocked_guide
    });
    dex.last_duel_settlement = Some(result.clone());
    Ok((result, npc_battle_id))
}
