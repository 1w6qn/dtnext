use super::*;

pub(super) fn schedule(
    data: &AutoChessData,
    season: &Value,
    mode: &str,
    rng: &mut StdRng,
) -> RuleResult<(String, String, BTreeMap<u8, Round>)> {
    let stages = rows(season, "stageDatasDict")?
        .values()
        .filter(|row| list_has(&row["mode"], mode));
    let stage = random_row(stages, rng)?;
    let levels = rows(&season["battleDataDict"], mode)?;
    let turns = rows(&data.shared["turnInfoDataDict"], mode)?;
    let bosses = rows(season, "bossInfoDict")?;
    let mut schedule = BTreeMap::new();
    let mut boss_id = String::new();
    for round in 1..=u8::MAX {
        let key = round.to_string();
        let levels = some_or!(levels.get(&key).and_then(Value::as_array), break);
        let turn = turns
            .get(&key)
            .or_internal("missing AutoChess round timing")?;
        let level = if levels.len() == 1 {
            &levels[0]
        } else {
            let boss = random_row(
                levels
                    .iter()
                    .filter_map(|level| bosses.get(text(level, "bossId"))),
                rng,
            )?;
            levels
                .iter()
                .find(|level| text(level, "bossId") == text(boss, "bossId"))
                .or_internal("missing AutoChess boss level")?
        };
        let level_id = text(level, "levelId");
        RuleError::internal_if(
            level_id.is_empty() || int(turn, "normalPhaseTime") <= 0,
            "invalid AutoChess round data",
        )?;
        let current_boss = text(level, "bossId");
        if boss_id.is_empty() && !current_boss.is_empty() {
            boss_id = current_boss.to_owned();
        }
        schedule.insert(
            round,
            Round {
                level_id: level_id.to_owned(),
                boss_id: current_boss.to_owned(),
                preparation_seconds: int(turn, "normalPhaseTime"),
                boss_reduce_seconds: int(turn, "bossTurnHpReduceTime"),
            },
        );
    }
    RuleError::internal_if(
        schedule.is_empty() || boss_id.is_empty(),
        "invalid AutoChess simulation schedule",
    )?;
    Ok((text(stage, "stageId").to_owned(), boss_id, schedule))
}

pub struct RunIdentity {
    pub seed: u64,
    pub team_id: String,
    pub team_token: String,
    pub scene_id: String,
    pub scene_token: String,
    pub battle_id: String,
}

pub fn create_team(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    uid: &str,
    now: i64,
    args: &Value,
    identity: RunIdentity,
) -> RuleResult<Value> {
    let (activity, version) = season::active_version(data, now)?;
    RuleError::reject_if(text(args, "activityId") != activity, "卫戍协议序列不可用")?;
    season::check_entry(state, activity)?;
    season::refresh(state, package, data, now)?;
    let mode = text(args, "modeId");
    let address = text(args, "serverAddress");
    if let Some(mut run) = Run::read(state, activity)?.filter(|run| !run.stale_lobby(data, version))
    {
        if run.phase.is_lobby() && run.mode_id == mode {
            if run.address != address {
                run.address = address.to_owned();
                season::set_team(state, activity, run.team_info())?;
                run.save(state)?;
            }
            return Ok(json!({"result": 0, "team": run.team_info()}));
        }
        return Ok(json!({"result": 1, "team": empty_team()}));
    }
    let season = data
        .season(activity, version)
        .or_internal("missing AutoChess season")?;
    let config = rows(season, "modeDataDict")?
        .get(mode)
        .or_bad_request("无效的卫戍协议模式")?;
    let modes = state
        .get(&season::state_path(activity, &["mode", mode]))
        .unwrap_or_default();
    if !season::mode_open(data, config, &modes, now) || modes["unlock"] != true {
        return Ok(json!({"result": 2, "team": empty_team()}));
    }
    if !enum_is(
        package,
        &config["modeType"],
        super::super::data::MODE_TYPE_ENUM,
        "SINGLE",
    ) {
        return Ok(json!({"result": 3, "team": empty_team()}));
    }
    let mode_range = int(args, "matchOpt");
    RuleError::reject_if(
        !(0..=1).contains(&mode_range) || address.is_empty(),
        "卫戍协议队伍配置无效",
    )?;
    if super::super::data::is_regulation_version(version) {
        let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
        let protect = season::state_path(activity, &["protectTs"]);
        if state.get_i64(&protect).unwrap_or(0) > phase_now {
            return Ok(json!({"result": 1, "team": empty_team()}));
        }
    }
    let mut run = compose_run(
        state, package, data, uid, now, activity, version, season, config, args, identity, false,
    )?;
    // 规程单人需在首次下发情报时才开始选择计时，不能把进房等待算进盟约选择。
    if run.opening_bonds.is_some() {
        run.deadline = 0;
    }
    // The reload protection begins when a fresh regulation run is created;
    // retries returning the same existing run do not extend it.
    if run.is_regulation() {
        let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
        state.set_value(
            &season::state_path(activity, &["protectTs"]),
            json!(phase_now.saturating_add(20)),
        )?;
    }
    season::set_team(state, activity, run.team_info())?;
    run.save(state)?;
    Ok(json!({"result": 0, "team": run.team_info()}))
}

pub(super) fn regulation_opening_bonds(
    package: &Package,
    data: &AutoChessData,
    version: &str,
    season: &Value,
    config: &Value,
    stage_seed: i32,
) -> Option<opening_bonds::Draft> {
    if !super::super::data::is_regulation_version(version)
        || !enum_is(
            package,
            &config["modeType"],
            super::super::data::MODE_TYPE_ENUM,
            "SINGLE",
        )
    {
        return None;
    }
    opening_bonds::Draft::draw(&data.shared, season, config, stage_seed as u32 as u64)
}

pub(super) fn compose_run(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    uid: &str,
    now: i64,
    activity: &str,
    version: &str,
    season: &Value,
    config: &Value,
    args: &Value,
    identity: RunIdentity,
    cooperative: bool,
) -> RuleResult<Run> {
    let mode = text(args, "modeId");
    let address = text(args, "serverAddress");
    let mode_range = int(args, "matchOpt");
    let mut rng = StdRng::seed_from_u64(identity.seed);
    let (stage_id, boss_id, rounds) = schedule(data, season, mode, &mut rng)?;
    let mut enemy_types = vec!["SPECIAL".to_owned()];
    let count_key = if cooperative {
        "specialEnemyNum"
    } else {
        "specialEnemyNumSingle"
    };
    let enemy_count = int(&data.shared["constData"], count_key);
    RuleError::internal_if(
        !(0..=8).contains(&enemy_count),
        "invalid AutoChess enemy type count",
    )?;
    let types = rows(&data.shared, "enemyTypeDatas")?;
    let random_types = rows(season, "specialEnemyRandomTypeDict")?;
    for _ in 0..enemy_count {
        let candidates = random_types.iter().filter(|(id, _)| {
            !enemy_types.contains(id)
                && !types
                    .get(*id)
                    .is_some_and(|row| row["involveRandom"] == false)
        });
        let id = draw_weighted(
            candidates,
            &mut rng,
            "AutoChess enemy weight overflow",
            "missing AutoChess random enemy type",
        )?;
        enemy_types.push(id.clone());
    }
    let mut squad = state
        .get(&season::state_path(activity, &["chessSquad"]))
        .or_internal("missing AutoChess squad")?;
    let squad_slots = squad
        .as_object_mut()
        .or_internal("invalid AutoChess squad")?;
    if data.is_legacy() {
        squad_slots.retain(|_, slot| !text(slot, "charId").is_empty());
    }
    for (id, slot) in squad_slots {
        slot["bonds"] = season["charChessDataDict"][id]["bondIds"].clone();
    }
    let skin_id = state
        .get_str(&["autochessPerm", "skinSelect"])
        .unwrap_or_default();
    let phase_now = args["phaseNow"].as_i64().unwrap_or(now).max(now);
    let deadline = phase_now.saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
    let stage_seed = rng.gen();
    let available_bands =
        (data.is_legacy() || super::super::data::is_regulation_version(version)).then(|| {
            let bands = if data.is_legacy() {
                state.get(&season::state_path(activity, &["band"]))
            } else {
                state.get(&["autochessPerm", "band"])
            };
            bands
                .unwrap_or_default()
                .object_entries()
                .filter(|(_, row)| {
                    if data.is_legacy() {
                        row["state"] == 1
                    } else {
                        row.i64_or_zero() > 0
                    }
                })
                .map(|(id, _)| id.clone())
                .collect()
        });
    Ok(Run {
        content_hash: data.content_hash.clone(),
        activity_id: activity.to_owned(),
        version_id: version.to_owned(),
        mode_id: mode.to_owned(),
        team_id: identity.team_id,
        team_token: identity.team_token,
        scene_id: identity.scene_id,
        scene_token: identity.scene_token,
        battle_id: identity.battle_id,
        address: address.to_owned(),
        uid: uid.to_owned(),
        profile: crate::social_profile::social_profile_with_package(state, uid, Some(package)),
        skin_id,
        stage_id,
        stage_seed,
        enemy_types,
        rounds,
        boss_id,
        band_id: String::new(),
        available_bands,
        opening_bonds: if cooperative {
            None
        } else {
            regulation_opening_bonds(package, data, version, season, config, stage_seed)
        },
        round: 1,
        pass_round: 0,
        hp: 0,
        unchanged_rounds: 0,
        damaged_rounds: 0,
        start_ts: now,
        end_ts: 0,
        phase_end_ts: None,
        deadline,
        pause_remaining: 0,
        paused_preparation_phase: None,
        resume_check: None,
        legacy_reconnect_until: None,
        solo_battle_start: None,
        terminal_self_report: None,
        phase: Phase::Briefing,
        game_code: 0,
        mode_range,
        match_flag: args["matchFlag"] == true,
        squad,
        diy: Vec::new(),
        economy: Economy::new(
            rng.gen(),
            cooperative || super::super::data::is_regulation_version(version),
        ),
        login_time: None,
        finished_log: false,
        boss_record: Vec::new(),
        purchases: BTreeMap::new(),
        specialist_acquisitions: 0,
        settlement: settlement::Terms::from_content(data, season, config)?,
        enemy_plan: Vec::new(),
        boss: None,
        effects: EffectState::new(stage_seed),
        special_preparation: None,
        bounties: Vec::new(),
        hidden_boss_gate: if data.is_legacy() {
            super::super::hidden_boss::HiddenBossGate::historical(activity)
        } else {
            data.hidden_boss_gate
        },
    })
}
