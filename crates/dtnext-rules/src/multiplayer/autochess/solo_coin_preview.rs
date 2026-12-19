use super::*;

/// Supplied by a future trusted local caller, never deserialized from a request.
/// Room status includes pending commits; unknown status must not authorize.
pub struct LocalSoloOwner<'a> {
    pub owner: &'a str,
    pub is_local_own_session: bool,
    pub cooperative_idle: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinEditPin {
    pub activity: String,
    pub version: String,
    pub content_hash: String,
    pub mode: String,
    pub round: u8,
    pub coin: i32,
    pub run_digest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoinEditError {
    Unauthorized,
    Missing,
    UnsafePhase,
    WrongContent,
    Stale,
    InvalidCoin,
}

/// Immutable intent; does not contain private run tokens and has no write API.
#[derive(Debug, PartialEq, Eq)]
pub struct PreparedCoinEdit {
    pub before: CoinEditPin,
    pub new_coin: i32,
    pub candidate_run_digest: String,
}

fn decode(raw: &Value) -> Result<Run, CoinEditError> {
    serde_json::from_value(raw.clone()).map_err(|_| CoinEditError::Missing)
}

fn digest(raw: &Value) -> Result<String, CoinEditError> {
    let mut ordered = raw.clone();
    ordered.sort_all_objects();
    let bytes = serde_json::to_vec(&ordered).map_err(|_| CoinEditError::Missing)?;
    Ok(dtnext_data::resources::sha256(&bytes))
}

fn check_local_owner(auth: &LocalSoloOwner<'_>, run: &Run) -> Result<(), CoinEditError> {
    if !auth.is_local_own_session
        || auth.owner.is_empty()
        || auth.owner != run.uid
        || auth.cooperative_idle != Some(true)
    {
        return Err(CoinEditError::Unauthorized);
    }
    Ok(())
}

fn check_rest_phase(run: &Run, now: i64) -> Result<(), CoinEditError> {
    if run.phase != Phase::Paused
        || run.deadline != 0
        || run.pause_remaining == 0
        || run.pause_remaining < -1
        || run.hp <= 0
        || run.paused_preparation_phase.is_some()
        || run.special_preparation.is_some()
        || run.solo_battle_start.is_some()
        || run.boss.is_some()
        || run.finished_log
        || run.terminal_self_report.is_some()
        || run.legacy_reconnect_until.is_some_and(|end| end <= now)
    {
        return Err(CoinEditError::UnsafePhase);
    }
    let check = run
        .resume_check
        .as_ref()
        .ok_or(CoinEditError::UnsafePhase)?;
    let before = run
        .resume_fingerprint()
        .map_err(|_| CoinEditError::UnsafePhase)?;
    if check.round != run.round || check.unchanged.is_some() || check.fingerprint != before {
        return Err(CoinEditError::UnsafePhase);
    }
    Ok(())
}

pub fn preview_solo_coin_edit(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    authority: &LocalSoloOwner<'_>,
    activity: &str,
    now: i64,
) -> Result<CoinEditPin, CoinEditError> {
    inspect(state, package, data, authority, activity, now).map(|(pin, _)| pin)
}

fn inspect(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    authority: &LocalSoloOwner<'_>,
    activity: &str,
    now: i64,
) -> Result<(CoinEditPin, Value), CoinEditError> {
    if !authority.is_local_own_session
        || authority.owner.is_empty()
        || authority.cooperative_idle != Some(true)
    {
        return Err(CoinEditError::Unauthorized);
    }
    let raw = state
        .get(&[ROOT[0], ROOT[1], ROOT[2], activity])
        .ok_or(CoinEditError::Missing)?;
    let run = decode(&raw)?;
    check_local_owner(authority, &run)?;
    if run.activity_id != activity
        || run.content_hash != data.content_hash
        || data.content_hash != package.content_hash
        || data.is_legacy()
        || !super::super::data::is_regulation_version(&run.version_id)
        || data.active_version(now) != Some((activity, run.version_id.as_str()))
    {
        return Err(CoinEditError::WrongContent);
    }
    let mode = data
        .season(activity, &run.version_id)
        .and_then(|row| row["modeDataDict"].get(&run.mode_id))
        .ok_or(CoinEditError::WrongContent)?;
    if season::regulation_solo_level(package, &run.mode_id, mode).is_none() {
        return Err(CoinEditError::WrongContent);
    }
    check_rest_phase(&run, now)?;
    if run.economy.coin < 0 || run.economy.coin > i32::from(u8::MAX) {
        return Err(CoinEditError::InvalidCoin);
    }
    let pin = CoinEditPin {
        activity: run.activity_id,
        version: run.version_id,
        content_hash: run.content_hash,
        mode: run.mode_id,
        round: run.round,
        coin: run.economy.coin,
        run_digest: digest(&raw)?,
    };
    Ok((pin, raw))
}

pub fn prepare_solo_coin_edit(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    authority: &LocalSoloOwner<'_>,
    expected: &CoinEditPin,
    value: u8,
    now: i64,
) -> Result<PreparedCoinEdit, CoinEditError> {
    let (before, mut raw) = inspect(state, package, data, authority, &expected.activity, now)?;
    if &before != expected {
        return Err(CoinEditError::Stale);
    }
    // Use only the conservative native byte-size coin bound. Never modify the
    // original pause receipt, and never claim the resulting resume is unchanged.
    let coin = raw
        .pointer_mut("/economy/coin")
        .ok_or(CoinEditError::Missing)?;
    *coin = json!(value);
    Ok(PreparedCoinEdit {
        before,
        new_coin: i32::from(value),
        candidate_run_digest: digest(&raw)?,
    })
}

/// Verify a candidate separately from the original pause receipt. This does
/// not commit it or authorize the caller to resume or write a real save.
pub fn verify_prepared_coin_candidate(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    authority: &LocalSoloOwner<'_>,
    prepared: &PreparedCoinEdit,
    candidate: &Value,
    now: i64,
) -> Result<(), CoinEditError> {
    let (current, original) = inspect(
        state,
        package,
        data,
        authority,
        &prepared.before.activity,
        now,
    )?;
    if current != prepared.before {
        return Err(CoinEditError::Stale);
    }
    let value = u8::try_from(prepared.new_coin).map_err(|_| CoinEditError::InvalidCoin)?;
    if candidate.pointer("/economy/coin").and_then(Value::as_u64) != Some(u64::from(value))
        || digest(candidate)? != prepared.candidate_run_digest
    {
        return Err(CoinEditError::Stale);
    }
    let mut reversed = candidate.clone();
    *reversed
        .pointer_mut("/economy/coin")
        .ok_or(CoinEditError::Missing)? = json!(current.coin);
    if reversed != original {
        return Err(CoinEditError::UnsafePhase);
    }
    Ok(())
}

// The trusted desktop management route accepts only a paused round; the
// original resume receipt remains untouched and a deliberate edit is auditable.
pub struct PausedRoundValues {
    pub round: u8,
    pub revision: String,
    pub coin: i64,
    pub hp: i64,
    pub max_hp: i64,
    pub lineup: Vec<Value>,
    pub ai_plan: Option<Value>,
    pub companion: Option<Value>,
    pub companion_available: bool,
}

fn editable_round(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<(Run, PausedRoundValues), CoinEditError> {
    let raw = state.get(&Run::path(activity)).ok_or(CoinEditError::Missing)?;
    let run = decode(&raw)?;
    if uid.is_empty() || run.uid != uid {
        return Err(CoinEditError::Unauthorized);
    }
    if run.activity_id != activity || run.content_hash != data.content_hash
        || data.content_hash != package.content_hash || data.is_legacy()
        || !super::super::data::is_regulation_version(&run.version_id)
        || data.active_version(now) != Some((activity, run.version_id.as_str()))
    {
        return Err(CoinEditError::WrongContent);
    }
    let season = data.season(activity, &run.version_id).ok_or(CoinEditError::WrongContent)?;
    if season::regulation_solo_level(package, &run.mode_id, &season["modeDataDict"][&run.mode_id]).is_none() {
        return Err(CoinEditError::WrongContent);
    }
    if run.phase != Phase::Paused || run.deadline != 0 || run.pause_remaining == 0
        || run.pause_remaining < -1 || run.hp <= 0 || run.round == 0
        || run.paused_preparation_phase.is_some() || run.special_preparation.is_some()
        || run.solo_battle_start.is_some() || run.boss.is_some() || run.finished_log
        || run.terminal_self_report.is_some() || run.legacy_reconnect_until.is_some()
        || !run.resume_check.as_ref().is_some_and(|check| check.round == run.round && check.unchanged.is_none())
    {
        return Err(CoinEditError::UnsafePhase);
    }
    let base_hp = season["bandDataListDict"][&run.band_id]["totalHp"].as_i64()
        .filter(|&hp| (1..=i64::from(i16::MAX)).contains(&hp)).ok_or(CoinEditError::WrongContent)?;
    let coin = i64::from(run.economy.coin);
    if !(0..=i64::from(u8::MAX)).contains(&coin) || run.hp > i64::from(i16::MAX) {
        return Err(CoinEditError::InvalidCoin);
    }
    let values = PausedRoundValues {
        round: run.round, revision: digest(&raw)?, coin, hp: run.hp,
        max_hp: base_hp.max(run.hp),
        lineup: run.economy.local_lineup(season, package), ai_plan: None,
        companion: run.local_companion.as_ref().filter(|agent| agent.enabled)
            .map(local_companion::Companion::view),
        companion_available: local_companion::Companion::enable(&run, data).is_some(),
    };
    Ok((run, values))
}

fn ai_used_this_round(state: &mut PlayerState, run: &Run) -> bool {
    let receipt = state.get(&["dnExt", "autochess", "lastLocalRoundAiApply"]);
    receipt.is_some_and(|row| {
        row["teamId"].as_str() == Some(run.team_id.as_str())
            && row["activity"].as_str() == Some(run.activity_id.as_str())
            && row["round"].as_u64() == Some(u64::from(run.round))
    })
}

pub fn paused_round_values(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<PausedRoundValues, CoinEditError> {
    let (mut run, mut values) = editable_round(state, package, data, uid, activity, now)?;
    if values.companion.is_some() || ai_used_this_round(state, &run) { return Ok(values); }
    let season = data.season(activity, &run.version_id).ok_or(CoinEditError::WrongContent)?;
    run.refresh_solo_diy_bonds(package, data, season);
    values.ai_plan = serde_json::to_value(super::ai_teammate::prepare_plan(
        &run, package, data, season, &BTreeSet::new(), &BTreeSet::new(),
    )).ok();
    Ok(values)
}

pub fn edit_paused_round(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, version: &str, revision: &str,
    field: &str, expected: i64, value: i64, now: i64,
) -> Result<(), CoinEditError> {
    let (mut run, current) = editable_round(state, package, data, uid, activity, now)?;
    if run.version_id != version || current.revision != revision
        || (field != "roundAiPrepare" && value == expected) {
        return Err(CoinEditError::Stale);
    }
    if field == "roundCompanion" {
        if value != 0 && value != 1 {
            return Err(CoinEditError::InvalidCoin);
        }
        if i64::from(run.local_companion.as_ref().is_some_and(|agent| agent.enabled)) != expected {
            return Err(CoinEditError::Stale);
        }
        if value == 1 {
            let new = local_companion::Companion::enable(&run, data).ok_or(CoinEditError::UnsafePhase)?;
            match &mut run.local_companion {
                Some(prior) => prior.enabled = true,
                None => run.local_companion = Some(new),
            }
        } else if let Some(prior) = &mut run.local_companion {
            // Preserve the round receipt across a toggle, not its control of pieces.
            prior.disable();
        }
        let mut staged = state.fork();
        run.save(&mut staged).map_err(|_| CoinEditError::Missing)?;
        staged.set_value(&["dnExt","autochess","lastLocalRoundEdit"], json!({
            "activity":activity, "version":version, "round":run.round, "at":now,
            "field":field, "before":expected, "after":value,
        })).map_err(|_| CoinEditError::Missing)?;
        *state = staged;
        return Ok(());
    }
    if field == "roundAiPrepare" {
        if run.local_companion.as_ref().is_some_and(|agent| agent.enabled) || current.coin != expected || ai_used_this_round(state, &run) {
            return Err(CoinEditError::Stale);
        }
        let season = data.season(activity, version).ok_or(CoinEditError::WrongContent)?;
        run.refresh_solo_diy_bonds(package, data, season);
        let plan = super::ai_teammate::prepare_plan(
            &run, package, data, season, &BTreeSet::new(), &BTreeSet::new(),
        );
        if i64::from(plan.after_visible_actions_coin) != value {
            return Err(CoinEditError::Stale);
        }
        let count = plan.apply_economy(&mut run, package, data, season)
            .map_err(|_| CoinEditError::Stale)?;
        if count == 0 { return Err(CoinEditError::InvalidCoin); }
        let mut staged = state.fork();
        run.save(&mut staged).map_err(|_| CoinEditError::Missing)?;
        staged.set_value(&["dnExt","autochess","lastLocalRoundAiApply"], json!({
            "teamId": run.team_id, "activity":activity, "round":run.round,
        })).map_err(|_| CoinEditError::Missing)?;
        staged.set_value(&["dnExt","autochess","lastLocalRoundEdit"], json!({
            "activity":activity, "version":version, "round":run.round, "at":now,
            "field":field, "before":expected, "after":value, "actions":count,
        })).map_err(|_| CoinEditError::Missing)?;
        *state = staged;
        return Ok(());
    }
    if field == "roundSwap" {
        let deployed = i32::try_from(expected).map_err(|_| CoinEditError::InvalidCoin)?;
        let reserve = i32::try_from(value).map_err(|_| CoinEditError::InvalidCoin)?;
        let season = data.season(activity, version).ok_or(CoinEditError::WrongContent)?;
        run.refresh_solo_diy_bonds(package, data, season);
        run.economy.swap_local_owned_lineup(data, season, &run.mode_id, &run.squad, deployed, reserve)
            .map_err(|_| CoinEditError::InvalidCoin)?;
        let [a,b,c,d] = Run::path(activity);
        let mut staged = state.fork();
        for id in [deployed, reserve] {
            let key = id.to_string();
            let position = run.economy.positions.get(&id).ok_or(CoinEditError::Missing)?;
            staged.set_i64(&[a,b,c,d,"economy","positions",&key,"position"], i64::from(position.position))
                .map_err(|_| CoinEditError::Missing)?;
            staged.set_i64(&[a,b,c,d,"economy","positions",&key,"direction"], i64::from(position.direction))
                .map_err(|_| CoinEditError::Missing)?;
        }
        staged.set_value(&[a,b,c,d,"economy","bonds"], json!(run.economy.bonds))
            .map_err(|_| CoinEditError::Missing)?;
        staged.set_value(&["dnExt","autochess","lastLocalRoundEdit"], json!({
            "activity": activity, "version": version, "round": current.round, "at": now,
            "field": field, "deployed": deployed, "reserve": reserve,
        })).map_err(|_| CoinEditError::Missing)?;
        *state = staged;
        return Ok(());
    }
    let (before, bounds) = match field {
        "roundCoin" => (current.coin, 0..=i64::from(u8::MAX)),
        "roundHp" => (current.hp, 1..=current.max_hp),
        _ => return Err(CoinEditError::InvalidCoin),
    };
    if before != expected {
        return Err(CoinEditError::Stale);
    }
    if !bounds.contains(&value) {
        return Err(CoinEditError::InvalidCoin);
    }
    let mut staged = state.fork();
    let [a,b,c,d] = Run::path(activity);
    if field == "roundCoin" {
        staged.set_i64(&[a,b,c,d,"economy","coin"], value).map_err(|_| CoinEditError::Missing)?;
    } else {
        staged.set_i64(&[a,b,c,d,"hp"], value).map_err(|_| CoinEditError::Missing)?;
    }
    // Journal only the last explicit action; never claim an untouched resume.
    staged.set_value(&["dnExt","autochess","lastLocalRoundEdit"], json!({
        "activity": activity, "version": version, "round": current.round, "at": now,
        "field": field, "before": before, "after": value,
    })).map_err(|_| CoinEditError::Missing)?;
    *state = staged;
    Ok(())
}

#[cfg(test)]
#[test]
#[ignore = "requires the installed regulation package"]
fn frozen_solo_coin_intent_preserves_state_and_pause_check() {
    let path = std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap();
    let package = Package::open(path).unwrap();
    let data = AutoChessData::load(&package).unwrap();
    let now = 1_797_616_273;
    let (activity, version) = data.active_version(now).unwrap();
    let season = data.season(activity, version).unwrap();
    let mode = &season["modeDataDict"]["mode_single_20"];
    let mut state = PlayerState::default_minimal();
    state
        .set_value(&season::state_path(activity, &["chessSquad"]), json!({}))
        .unwrap();
    let mut run = compose_run(
        &mut state,
        &package,
        &data,
        "solo-test",
        now,
        activity,
        version,
        season,
        mode,
        &json!({"modeId":"mode_single_20"}),
        RunIdentity {
            seed: 13,
            team_id: "test-t".into(),
            team_token: "test-token".into(),
            scene_id: "test-s".into(),
            scene_token: "test-token-2".into(),
            battle_id: "test-b".into(),
        },
        false,
    )
    .unwrap();
    run.phase = Phase::Paused;
    run.deadline = 0;
    run.pause_remaining = -1;
    run.hp = 25;
    run.economy.coin = 10;
    run.resume_check = Some(ResumeCheck {
        round: run.round,
        fingerprint: run.resume_fingerprint().unwrap(),
        unchanged: None,
    });
    run.save(&mut state).unwrap();
    let snapshot = state.snapshot_partitions(true);
    let owner = LocalSoloOwner {
        owner: "solo-test",
        is_local_own_session: true,
        cooperative_idle: Some(true),
    };
    let pin = preview_solo_coin_edit(&mut state, &package, &data, &owner, activity, now).unwrap();
    assert_eq!(pin.coin, 10);
    let candidate =
        prepare_solo_coin_edit(&mut state, &package, &data, &owner, &pin, 12, now).unwrap();
    assert_ne!(candidate.candidate_run_digest, pin.run_digest);
    assert_eq!(candidate.before, pin);
    assert_eq!(snapshot, state.snapshot_partitions(true));
    let original = state.get(&Run::path(activity)).unwrap();
    let mut edited = original.clone();
    edited["economy"]["coin"] = json!(12);
    verify_prepared_coin_candidate(
        &mut state, &package, &data, &owner, &candidate, &edited, now,
    )
    .unwrap();
    for key in ["hp", "resumeCheck", "round"] {
        let mut forged = edited.clone();
        forged[key] = json!(777);
        let forged_event = PreparedCoinEdit {
            before: pin.clone(),
            new_coin: 12,
            candidate_run_digest: digest(&forged).unwrap(),
        };
        assert_eq!(
            verify_prepared_coin_candidate(
                &mut state,
                &package,
                &data,
                &owner,
                &forged_event,
                &forged,
                now
            ),
            Err(CoinEditError::UnsafePhase),
        );
    }
    let args = json!({"serverId":"test-s", "serverToken":"test-token-2"});
    for (paused, coin, unchanged) in [(original, 10, true), (edited, 12, false)] {
        let mut fork = PlayerState::from_parts(snapshot.clone()).unwrap();
        fork.set_value(&Run::path(activity), paused).unwrap();
        let view = socket_command(&mut fork, &package, &data, now, "resume", &args).unwrap();
        assert_eq!(view["phase"], "preparation");
        assert_eq!(view["economy"]["coin"], coin);
        let resumed = decode(&fork.get(&Run::path(activity)).unwrap()).unwrap();
        let receipt = resumed.resume_check.unwrap();
        assert_eq!(receipt.unchanged, Some(unchanged));
        assert_eq!(
            receipt.fingerprint,
            run.resume_check.as_ref().unwrap().fingerprint
        );
    }
    assert_eq!(snapshot, state.snapshot_partitions(true));
    let mut stale = pin.clone();
    stale.round = stale.round.saturating_add(1);
    assert_eq!(
        prepare_solo_coin_edit(&mut state, &package, &data, &owner, &stale, 4, now),
        Err(CoinEditError::Stale)
    );
    for authority in [
        LocalSoloOwner {
            owner: "other",
            is_local_own_session: true,
            cooperative_idle: Some(true),
        },
        LocalSoloOwner {
            owner: "solo-test",
            is_local_own_session: false,
            cooperative_idle: Some(true),
        },
        LocalSoloOwner {
            owner: "solo-test",
            is_local_own_session: true,
            cooperative_idle: Some(false),
        },
        LocalSoloOwner {
            owner: "solo-test",
            is_local_own_session: true,
            cooperative_idle: None,
        },
    ] {
        assert_eq!(
            preview_solo_coin_edit(&mut state, &package, &data, &authority, activity, now),
            Err(CoinEditError::Unauthorized)
        );
    }
    run.phase = Phase::Preparation;
    assert_eq!(check_rest_phase(&run, now), Err(CoinEditError::UnsafePhase));
    run.phase = Phase::Paused;
    run.paused_preparation_phase = Some(Phase::SpecialPreparation);
    assert_eq!(check_rest_phase(&run, now), Err(CoinEditError::UnsafePhase));
    run.paused_preparation_phase = None;
    run.economy.coin += 1;
    assert_eq!(check_rest_phase(&run, now), Err(CoinEditError::UnsafePhase));
    assert_eq!(snapshot, state.snapshot_partitions(true));
}

#[cfg(test)]
#[test]
#[ignore = "requires the installed regulation package"]
fn local_round_editor_updates_only_paused_owned_round() {
    let package = Package::open(std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap()).unwrap();
    let data = AutoChessData::load(&package).unwrap();
    let now = 1_797_616_273;
    let (activity, version) = data.active_version(now).unwrap();
    let season = data.season(activity, version).unwrap();
    let mut state = PlayerState::default_minimal();
    let _ = state.set_value(&season::state_path(activity, &["chessSquad"]), json!({}));
    let mut run = compose_run(
        &mut state, &package, &data, "1", now, activity, version, season,
        &season["modeDataDict"]["mode_single_20"], &json!({"modeId":"mode_single_20"}),
        RunIdentity {
            seed: 13, team_id: "test-t".into(), team_token: "test-token".into(),
            scene_id: "test-s".into(), scene_token: "test-token-2".into(), battle_id: "test-b".into(),
        }, false,
    ).unwrap();
    let (band, hp) = season["bandDataListDict"].as_object().unwrap().iter()
        .find_map(|(id, row)| row["totalHp"].as_i64().filter(|&hp| hp > 3).map(|hp| (id, hp)))
        .unwrap();
    run.band_id.clone_from(band);
    run.round = 11;
    run.phase = Phase::Paused;
    run.deadline = 0;
    run.pause_remaining = -1;
    run.hp = hp - 2;
    run.economy.coin = 10;
    run.economy.use_solo_normal_board(false);
    let board_cell = *run.economy.board_cells.battlefield.iter().next().unwrap();
    let bench_cell = *run.economy.board_cells.character_bench.iter().next().unwrap();
    let units: Vec<_> = season["charChessDataDict"].as_object().unwrap().keys().take(2).cloned().collect();
    let [a,b] = units.as_slice() else { panic!("missing regulation chess data") };
    for (id, chess, pos) in [(201, a, board_cell), (202, b, bench_cell)] {
        run.economy.characters.insert(id, serde_json::from_value(json!({
            "instId":id,"chessId":chess,"chessIdentifier":id,"equipInstIds":[],"soldPrice":1,
        })).unwrap());
        run.economy.positions.insert(id, serde_json::from_value(json!({
            "instId":id,"position":pos,"chessType":0,"direction":1,
        })).unwrap());
    }
    run.resume_check = Some(ResumeCheck {
        round: run.round, fingerprint: run.resume_fingerprint().unwrap(), unchanged: None,
    });
    run.save(&mut state).unwrap();
    let original = state.get(&Run::path(activity)).unwrap();
    let guard = paused_round_values(&mut state, &package, &data, "1", activity, now).unwrap();
    assert_eq!((guard.round, guard.coin, guard.hp, guard.max_hp), (11, 10, hp - 2, hp));
    let plan = guard.ai_plan.as_ref().unwrap();
    assert_eq!(plan["policy"], "coverage-v1");
    assert!(plan["afterVisibleActionsCoin"].as_i64().unwrap() >= plan["reserve"].as_i64().unwrap());
    let actions = plan["actions"].as_array().unwrap();
    assert!(actions.iter().any(|a| a["action"] == "changePosition"));
    assert!(actions.iter().all(|a|
        matches!(a["action"].as_str(), Some("shopBuy" | "shopUpgrade" | "shopRefresh" | "changePosition"))));
    let repeat = paused_round_values(&mut state, &package, &data, "1", activity, now).unwrap();
    assert_eq!(repeat.ai_plan, guard.ai_plan);
    let mut test_apply = state.fork();
    let after = plan["afterVisibleActionsCoin"].as_i64().unwrap();
    assert_eq!(edit_paused_round(&mut test_apply, &package, &data, "other", activity, version,
        &guard.revision, "roundAiPrepare", guard.coin, after, now), Err(CoinEditError::Unauthorized));
    assert_eq!(edit_paused_round(&mut test_apply, &package, &data, "1", activity, version,
        &guard.revision, "roundAiPrepare", guard.coin, after + 1, now), Err(CoinEditError::Stale));
    assert_eq!(test_apply.get(&Run::path(activity)).unwrap(), original);
    edit_paused_round(&mut test_apply, &package, &data, "1", activity, version,
        &guard.revision, "roundAiPrepare", guard.coin, after, now).unwrap();
    let prepared = test_apply.get(&Run::path(activity)).unwrap();
    assert_eq!(prepared["economy"]["coin"], after);
    assert_eq!(prepared["phase"], "paused");
    assert_eq!(prepared["bossRecord"], original["bossRecord"]);
    assert_ne!(prepared["economy"]["positions"], original["economy"]["positions"]);
    let new_guard = paused_round_values(&mut test_apply, &package, &data, "1", activity, now).unwrap();
    assert!(new_guard.ai_plan.is_none());
    assert_eq!(edit_paused_round(&mut test_apply, &package, &data, "1", activity, version,
        &new_guard.revision, "roundAiPrepare", new_guard.coin, new_guard.coin, now), Err(CoinEditError::Stale));
    let args = json!({"serverId":"test-s", "serverToken":"test-token-2"});
    let resumed = socket_command(&mut test_apply, &package, &data, now, "resume", &args).unwrap();
    assert_eq!(resumed["phase"], "preparation");
    assert_eq!(resumed["economy"]["coin"], after);

    let mut shared = state.fork();
    let mut training = decode(&original).unwrap();
    training.round = training.rounds.iter().find_map(|(&round, row)| row.boss_id.is_empty().then_some(round))
        .expect("a normal round exists in the verified package");
    let family = |chess: &str| season["chessNormalIdLookupDict"][chess].as_str().unwrap_or(chess).to_owned();
    let player_families: BTreeSet<_> = training.economy.characters.values().map(|unit| family(&unit.chess_id)).collect();
    let item = season["charChessDataDict"].as_object().unwrap().iter().find(|(id, row)| {
        family(id) == **id && !player_families.contains(&family(id))
            && row["identifier"].as_i64().is_some()
            && season["charShopChessDatas"][id.as_str()]["chessLevel"] == 1
    }).unwrap();
    let existing = training.economy.characters.get(&201).unwrap().chess_id.clone();
    training.economy.goods.insert(0, serde_json::from_value(json!({
        "slotId":0,"chessId":existing,"chessIdentifier":0,"chessType":0,"price":1,"isFrozen":false,
    })).unwrap());
    training.economy.goods.insert(1, serde_json::from_value(json!({
        "slotId":1,"chessId":item.0,"chessIdentifier":item.1["identifier"],"chessType":0,"price":1,"isFrozen":false,
    })).unwrap());
    training.resume_check = Some(ResumeCheck {
        round: training.round, fingerprint:training.resume_fingerprint().unwrap(), unchanged:None,
    });
    training.save(&mut shared).unwrap();
    let pin = paused_round_values(&mut shared, &package, &data, "1", activity, now).unwrap();
    assert!(pin.companion.is_none() && pin.companion_available);
    assert_eq!(edit_paused_round(&mut shared, &package, &data, "else", activity, version,
        &pin.revision, "roundCompanion", 0, 1, now), Err(CoinEditError::Unauthorized));
    edit_paused_round(&mut shared, &package, &data, "1", activity, version,
        &pin.revision, "roundCompanion", 0, 1, now).unwrap();
    let mut remote = shared.fork();
    socket_command(&mut remote, &package, &data, now, "resume", &args).unwrap();
    assert_eq!(remote.get_i64(&[ROOT[0],ROOT[1],ROOT[2],activity,"economy","coin"]), Some(10));
    let mut local_args = args.clone();
    local_args["nativeLocalCompanion"] = json!(true);
    let resumed = socket_command(&mut shared, &package, &data, now, "resume", &local_args).unwrap();
    assert_eq!(resumed["phase"], "preparation");
    let coin = resumed["economy"]["coin"].as_i64().unwrap();
    assert!((8..=9).contains(&coin), "{coin}");
    let board = shared.get(&Run::path(activity)).unwrap();
    let spent = board["localCompanion"]["spent"].as_i64().unwrap();
    assert!((10 - coin..=2).contains(&spent));
    assert_eq!(board["localCompanion"]["assigned"].as_array().unwrap().len(), 1);
    assert_eq!(board["economy"]["positions"]["201"]["position"], board_cell);
    assert_eq!(board["economy"]["positions"]["202"]["position"], bench_cell);
    assert!(board["economy"]["goods"].get("0").is_some());
    assert!(board["economy"]["goods"].get("1").is_none());
    assert_eq!(board["bossRecord"], original["bossRecord"]);
    socket_command(&mut shared, &package, &data, now, "tick", &local_args).unwrap();
    assert_eq!(shared.get(&Run::path(activity)).unwrap(), board);
    let owned = board["localCompanion"]["assigned"].as_array().unwrap()[0].as_i64().unwrap().to_string();
    let mut rotated = board["economy"]["positions"][&owned].clone();
    rotated["direction"] = json!(2);
    let mut move_args = local_args.clone();
    move_args["positions"] = json!([rotated]);
    move_args["deployCount"] = json!(2);
    socket_command(&mut shared, &package, &data, now, "changePosition", &move_args).unwrap();
    let board = shared.get(&Run::path(activity)).unwrap();
    assert!(board["localCompanion"]["assigned"].as_array().unwrap().is_empty());
    assert_eq!(board["economy"]["positions"][&owned]["direction"], 2);
    socket_command(&mut shared, &package, &data, now, "pause", &local_args).unwrap();
    let pin = paused_round_values(&mut shared, &package, &data, "1", activity, now).unwrap();
    assert!(pin.companion.is_some() && pin.ai_plan.is_none());
    edit_paused_round(&mut shared, &package, &data, "1", activity, version,
        &pin.revision, "roundCompanion", 1, 0, now).unwrap();
    let disabled = shared.get(&Run::path(activity)).unwrap();
    assert_eq!(disabled["localCompanion"]["enabled"], false);
    assert!(disabled["localCompanion"]["assigned"].as_array().unwrap().is_empty());
    assert_eq!(disabled["economy"], board["economy"]);
    let pin = paused_round_values(&mut shared, &package, &data, "1", activity, now).unwrap();
    edit_paused_round(&mut shared, &package, &data, "1", activity, version,
        &pin.revision, "roundCompanion", 0, 1, now).unwrap();
    let resumed = socket_command(&mut shared, &package, &data, now, "resume", &local_args).unwrap();
    assert_eq!(resumed["economy"]["coin"], coin);
    assert_eq!(state.get(&Run::path(activity)).unwrap(), original);
    let picked = actions.iter().find(|a| a["action"] == "changePosition").unwrap()
        ["args"]["positions"].as_array().unwrap().last().unwrap()["position"].as_i64().unwrap() as i32;
    let ally_cells = BTreeSet::from([picked]);
    let ally_probe = serde_json::to_value(super::ai_teammate::prepare_plan(
        &run, &package, &data, season, &ally_cells, &BTreeSet::new(),
    )).unwrap();
    assert!(ally_probe["actions"].as_array().unwrap().iter().filter(|a| a["action"] == "changePosition")
        .all(|action| !action["args"]["positions"].as_array().unwrap().iter()
            .any(|p| p["position"].as_i64() == Some(i64::from(picked)))));
    assert_eq!(edit_paused_round(&mut state, &package, &data, "other", activity, version,
        &guard.revision, "roundCoin", 10, 12, now), Err(CoinEditError::Unauthorized));
    assert_eq!(edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &guard.revision, "roundHp", hp - 2, hp + 1, now), Err(CoinEditError::InvalidCoin));
    assert_eq!(state.get(&Run::path(activity)).unwrap(), original);
    edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &guard.revision, "roundCoin", 10, 12, now).unwrap();
    assert_eq!(edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &guard.revision, "roundHp", hp - 2, hp, now), Err(CoinEditError::Stale));
    let updated = paused_round_values(&mut state, &package, &data, "1", activity, now).unwrap();
    edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &updated.revision, "roundHp", hp - 2, hp, now).unwrap();
    let saved = state.get(&Run::path(activity)).unwrap();
    let mut expected = original.clone();
    expected["hp"] = json!(hp);
    expected["economy"]["coin"] = json!(12);
    assert_eq!(saved, expected);
    let updated = paused_round_values(&mut state, &package, &data, "1", activity, now).unwrap();
    assert_eq!(updated.lineup.len(), 2);
    for (board, reserve) in [(201, 999), (202, 201)] {
        assert_eq!(edit_paused_round(&mut state, &package, &data, "1", activity, version,
            &updated.revision, "roundSwap", board, reserve, now), Err(CoinEditError::InvalidCoin));
    }
    assert_eq!(state.get(&Run::path(activity)).unwrap(), saved);
    edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &updated.revision, "roundSwap", 201, 202, now).unwrap();
    assert_eq!(edit_paused_round(&mut state, &package, &data, "1", activity, version,
        &updated.revision, "roundSwap", 202, 201, now), Err(CoinEditError::Stale));
    let arranged = state.get(&Run::path(activity)).unwrap();
    assert_eq!(arranged["economy"]["positions"]["201"]["position"], bench_cell);
    assert_eq!(arranged["economy"]["positions"]["202"]["position"], board_cell);
    let mut comparison = saved.clone();
    comparison["economy"]["positions"] = arranged["economy"]["positions"].clone();
    comparison["economy"]["bonds"] = arranged["economy"]["bonds"].clone();
    assert_eq!(arranged, comparison);
    let resumed = socket_command(&mut state, &package, &data, now, "resume",
        &json!({"serverId":"test-s","serverToken":"test-token-2"})).unwrap();
    assert_eq!((resumed["phase"].as_str(), resumed["round"].as_u64(),
        resumed["economy"]["coin"].as_i64(), resumed["hp"].as_i64()),
        (Some("preparation"), Some(11), Some(12), Some(hp)));
    assert_eq!(resumed["economy"]["positions"]["202"]["position"], board_cell);
    assert_eq!(resumed["economy"]["positions"]["201"]["position"], bench_cell);
    let persisted = decode(&state.get(&Run::path(activity)).unwrap()).unwrap();
    assert_eq!(persisted.economy.positions[&202].position, board_cell);
    assert_eq!(persisted.economy.positions[&201].position, bench_cell);
    assert!(matches!(paused_round_values(&mut state, &package, &data, "1", activity, now),
        Err(CoinEditError::UnsafePhase)));
}
