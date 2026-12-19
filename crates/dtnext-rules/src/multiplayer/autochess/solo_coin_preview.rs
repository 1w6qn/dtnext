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
