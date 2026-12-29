use super::defense::{equipped_buffs, excluded_chars, settle_defense};
use super::*;

pub fn start_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: StartBattle<'_>,
) -> RuleResult {
    let season = playable_season(state, package, request.version, request.activity_id, now)?;
    let node = read_season(state, &season);
    let kind = season
        .kind(request.stage_id)
        .filter(|kind| (*kind == StageKind::Defense) == (request.mode == BattleMode::Defense))
        .or_bad_request("关卡与矢量突破赛季或战斗类型不符")?;
    RuleError::reject_if(!stage_open(state, package, &season, &node, request.stage_id, kind, now), "矢量突破关卡未解锁或尚未开放")?;
    let limit = if kind == StageKind::Defense {
        season
            .defense(request.stage_id)
            .map_or(0, |info| info.limit)
    } else {
        12
    };
    let except = (kind == StageKind::Defense).then_some(request.stage_id);
    let excluded = excluded_chars(state, &season, &node, except);
    let (slots, squad) = squad::player_squad(state, request.squad, &excluded, limit)?;
    for tmpl in slots
        .iter()
        .filter_map(|slot| slot["currentTmpl"].as_str())
        .filter(|id| !id.is_empty())
    {
        RuleError::reject_if(!dtnext_rules_core::character::template_unlocked(state, package, tmpl), "出战干员形态未解锁")?;
    }
    let assist_char = squad::assist_snapshot(request.assist, &squad, &excluded)?;
    RuleError::reject_if(request.mode == BattleMode::Defense && !assist_char.is_null(), "特别战线不能使用助战")?;
    let buffs = if request.mode == BattleMode::Offense && season.buff_available_in(request.stage_id)
    {
        equipped_buffs(&season, &node)
    } else {
        Vec::new()
    };
    RuleError::reject_if(slots.len() + usize::from(!assist_char.is_null()) == 0, "矢量突破编队至少需要一名干员")?;
    let battle = Battle {
        mode: request.mode,
        activity_id: season.id.to_owned(),
        stage_id: request.stage_id.to_owned(),
        battle_id: request.battle_id.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
        slots,
        squad,
        assist_char,
        buffs,
    };
    let mut stage = state
        .dungeon_stage_entry(request.stage_id)?
        .unwrap_or_else(|| DungeonStageEntry::new(request.stage_id));
    stage_progress::apply_start(&mut stage);
    state.put_dungeon_stage_entry(stage)?;
    ext_set(
        state,
        &[EXT, "pending"],
        serde_json::to_value(battle)?,
    )?;
    Ok(())
}

pub fn start_original_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    squad: &Value,
    assist: &Value,
    battle_id: &str,
) -> RuleResult {
    let (activity_id, _) = stage_id
        .split_once('_').or_bad_request("未知矢量突破关卡")?;
    let season = find_season(package, activity_id)
        .filter(|season| season.version() == Version::Original)
        .ok_or_else(activity_error)?;
    let mode = match season.kind(stage_id) {
        Some(StageKind::Offense(_)) => BattleMode::Offense,
        Some(StageKind::Defense) => BattleMode::Defense,
        _ => return Err(RuleError::bad_request("未知矢量突破关卡")),
    };
    start_battle(
        state,
        package,
        now,
        StartBattle {
            version: Version::Original,
            activity_id,
            stage_id,
            squad,
            assist,
            mode,
            battle_id,
        },
    )
}

pub(super) fn best_record(
    state: &mut PlayerState,
    season: &Season<'_>,
    battle: &Battle,
    level: i64,
    now: i64,
) -> RuleResult {
    let path = [EXT, "records", season.id];
    if let Some(current) = ext_get(state, &path) {
        let current_level = match current["stageId"].as_str().and_then(|id| season.kind(id)) {
            Some(StageKind::Offense(level)) => level,
            _ => 0,
        };
        let current_buffs = current["buff"].as_array().map_or(0, Vec::len);
        let current_ts = stat_number(current.get("showTs"));
        if level < current_level
            || (level == current_level
                && (battle.buffs.len() > current_buffs
                    || (battle.buffs.len() == current_buffs && now < current_ts)))
        {
            return Ok(());
        }
    }
    ext_set(
        state,
        &path,
        json!({
            "stageId": battle.stage_id,
            "buff": battle.buffs,
            "showTs": now,
            "squad": battle.squad,
            "assistChar": battle.assist_char,
        }),
    )?;
    Ok(())
}

pub fn finish_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    version: Version,
    mode: Option<BattleMode>,
    data: &str,
    battle_data: &Value,
) -> RuleResult<Finish> {
    let Some(battle) = ext_read::<Battle>(state, &[EXT, "pending"])?
        .filter(|pending| mode.is_none_or(|mode| pending.mode == mode))
    else {
        return Ok(Finish::default());
    };
    let Some(season) =
        find_season(package, &battle.activity_id).filter(|season| season.version() == version)
    else {
        return Ok(Finish::default());
    };
    let kind = some_or!(season.kind(&battle.stage_id), return Ok(Finish::default()));
    let mut node = read_season(state, &season);
    let point = stat_number(node["milestone"].get("point")).max(0);
    let mut outcome = Finish {
        ms_before: point,
        ms_after: point,
        ..Finish::default()
    };
    if now < battle.started_at || now > season.reward_end {
        return Ok(outcome);
    }
    RuleError::reject_if(battle_data.get("isCheat").is_some_and(|flag| stat_number(Some(flag)) != 0), "矢量突破战报校验失败")?;
    let mut report = decrypt_battle_data(data, battle.login_time)
        .map_err(|_| RuleError::bad_request("矢量突破战报解密失败"))?;
    let (battle_id, rank, _) = report_fields(&report);
    if battle_id != battle.battle_id
        || report.field_str("stageId")
            .is_some_and(|id| id != battle.stage_id)
        || !(1..=3).contains(&rank)
    {
        return Ok(outcome);
    }
    let mut stage = state
        .dungeon_stage_entry(&battle.stage_id)?
        .unwrap_or_else(|| DungeonStageEntry::new(&battle.stage_id));
    let previous = stage_progress::apply_result(&mut stage, rank);
    let clear = rank_passed(rank);
    if clear {
        let first = !rank_passed(previous)
            && stat_number(node["defendStages"][&battle.stage_id].get("recvNormal")) == 0;
        let (points, timed) = season.points(&battle.stage_id, first, now)?;
        let cap = season
            .milestones(package)?
            .iter()
            .filter(|row| row.available <= now)
            .map(|row| row.points)
            .max()
            .unwrap_or(0);
        outcome.ms_after = point
            .saturating_add(points)
            .saturating_add(timed)
            .min(cap)
            .max(point);
        node["milestone"]["point"] = json!(outcome.ms_after);
        if let Some(item) = season.original_point_item() {
            let earned = outcome.ms_after - point;
            let normal = season.points(&battle.stage_id, false, now)?.0.min(earned);
            let first_bonus = earned - normal;
            if normal > 0 {
                outcome
                    .rewards
                    .push(json!({"id": item, "type": "ACTIVITY_ITEM", "count": normal}));
            }
            if first_bonus > 0 {
                outcome
                    .first_rewards
                    .push(json!({"id": item, "type": "ACTIVITY_ITEM", "count": first_bonus}));
            }
        }
        match kind {
            StageKind::Defense => {
                settle_defense(state, &season, &mut node, &battle, timed > 0, now)?
            }
            StageKind::Offense(level) => {
                if version == Version::V2 {
                    best_record(state, &season, &battle, level, now)?;
                    if previous < 3 && rank == 3 {
                        let key = [EXT, "medalClear", &battle.stage_id];
                        if ext_get(state, &key).is_none() {
                            ext_set(state, &key, json!(battle.buffs))?;
                        }
                    }
                }
            }
            StageKind::Hard => {}
        }
    }
    state.put_dungeon_stage_entry(stage)?;
    ext_remove(state, &[EXT, "pending"])?;
    outcome.accepted = true;
    outcome.fin_ts = now;
    if clear {
        outcome.unlocked_stages = update_available_stages(state, package, &season, &node, now)?;
        write_season(state, &season, node)?;
    }
    merge_activity_battle_stats(&mut report, Some(battle_data));
    let stats = &report["battleData"]["stats"];
    let medal_stats = BattleMedalStats::from_stats(&battle.stage_id, rank, stats);
    outcome.medals = crate::record_battle_stats(state, package, now, battle.started_at, &medal_stats)?.achieved;
    if clear {
        outcome.medals.extend(settle_medals(state, package, now, &season)?);
    }
    Ok(outcome)
}
