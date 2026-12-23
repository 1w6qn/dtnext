use super::*;

#[path = "round_actions.rs"]
mod round_actions;
pub use round_actions::round_action;

// 只采信本地房间状态，含待提交操作。状态未知时不得授权。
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoinEditError {
    Unauthorized,
    Missing,
    UnsafePhase,
    WrongContent,
    Stale,
    InvalidCoin,
    Rejected(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct PreparedCoinEdit {
    pub before: CoinEditPin,
    pub new_coin: i32,
    pub candidate_run_digest: String,
}

fn decode(raw: &Value) -> Result<Run, CoinEditError> {
    Run::deserialize(raw).map_err(|_| CoinEditError::Missing)
}

fn digest(raw: &Value) -> Result<String, CoinEditError> {
    let mut ordered = raw.clone();
    ordered.sort_all_objects();
    let bytes = serde_json::to_vec(&ordered).map_err(|_| CoinEditError::Missing)?;
    Ok(dtnext_data::resources::sha256(&bytes))
}

fn read_solo<'a>(
    state: &mut PlayerState, package: &Package, data: &'a AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<(Value, Run, &'a Value), CoinEditError> {
    let raw = state.get(&Run::path(activity)).ok_or(CoinEditError::Missing)?;
    let run = decode(&raw)?;
    if uid.is_empty() || run.uid != uid {
        return Err(CoinEditError::Unauthorized);
    }
    if run.activity_id != activity || run.content_hash != data.content_hash
        || data.content_hash != package.content_hash || data.is_legacy()
        || !run.is_regulation()
        || data.active_version(now) != Some((activity, run.version_id.as_str()))
    {
        return Err(CoinEditError::WrongContent);
    }
    let season = data.season(activity, &run.version_id).ok_or(CoinEditError::WrongContent)?;
    if season::regulation_solo_level(package, &run.mode_id, &season["modeDataDict"][&run.mode_id]).is_none() {
        return Err(CoinEditError::WrongContent);
    }
    Ok((raw, run, season))
}

fn check_preparation(run: &Run) -> Result<(), CoinEditError> {
    // 单人规程整备没有计时。机变结束后仍保留已完成的选择记录。
    if run.deadline != 0
        || run.hp <= 0
        || run.paused_preparation_phase.is_some()
        || run.special_preparation.as_ref().is_some_and(|s| s.curr_queue_index != -1)
        || run.solo_battle_start.is_some()
        || run.boss.as_ref().is_some_and(|boss| !boss.finished())
        || run.finished_log
        || run.terminal_self_report.is_some()
    {
        return Err(CoinEditError::UnsafePhase);
    }
    Ok(())
}

fn paused_check(run: &Run) -> Result<&ResumeCheck, CoinEditError> {
    check_preparation(run)?;
    if run.phase != Phase::Paused || run.pause_remaining == 0 || run.pause_remaining < -1 {
        return Err(CoinEditError::UnsafePhase);
    }
    run.resume_check.as_ref()
        .filter(|check| check.round == run.round && check.unchanged.is_none())
        .ok_or(CoinEditError::UnsafePhase)
}

fn check_rest_phase(run: &Run, now: i64) -> Result<(), CoinEditError> {
    let check = paused_check(run)?;
    if run.legacy_reconnect_until.is_some_and(|end| end <= now) {
        return Err(CoinEditError::UnsafePhase);
    }
    let before = run
        .resume_fingerprint()
        .map_err(|_| CoinEditError::UnsafePhase)?;
    if check.fingerprint != before {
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
    let (raw, run, _) = read_solo(state, package, data, authority.owner, activity, now)?;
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
    // 按原生字节范围限制金币，保留原始暂停回执。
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

// 预览只校验副本，不授权恢复或写入存档。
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

pub struct PreparationValues {
    pub round: u8,
    pub revision: String,
    pub coin: i64,
    pub hp: i64,
    pub max_hp: i64,
    pub lineup: Vec<Value>,
    pub editor: Value,
}

fn editable_round(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<(Run, PreparationValues), CoinEditError> {
    let (raw, run, season) = read_solo(state, package, data, uid, activity, now)?;
    match run.phase {
        Phase::Preparation => check_preparation(&run)?,
        Phase::Paused => { paused_check(&run)?; }
        _ => return Err(CoinEditError::UnsafePhase),
    }
    if run.round == 0 || run.legacy_reconnect_until.is_some() {
        return Err(CoinEditError::UnsafePhase);
    }
    let base_hp = season["bandDataListDict"][&run.band_id]["totalHp"].as_i64()
        .filter(|&hp| (1..=i64::from(i16::MAX)).contains(&hp)).ok_or(CoinEditError::WrongContent)?;
    let coin = i64::from(run.economy.coin);
    if !(0..=i64::from(u8::MAX)).contains(&coin) || run.hp > i64::from(i16::MAX) {
        return Err(CoinEditError::InvalidCoin);
    }
    let values = PreparationValues {
        round: run.round, revision: digest(&raw)?, coin, hp: run.hp,
        max_hp: base_hp.max(run.hp),
        lineup: run.economy.local_lineup(season, package),
        editor: Value::Null,
    };
    Ok((run, values))
}

pub fn preparation_values(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<PreparationValues, CoinEditError> {
    let (mut run, mut values) = editable_round(state, package, data, uid, activity, now)?;
    let season = data.season(activity, &run.version_id).ok_or(CoinEditError::WrongContent)?;
    values.editor = round_actions::view(&mut run, package, data, season);
    Ok(values)
}

pub fn edit_preparation(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, version: &str, revision: &str,
    field: &str, expected: i64, value: i64, now: i64,
) -> Result<(), CoinEditError> {
    let (mut run, current) = editable_round(state, package, data, uid, activity, now)?;
    if run.version_id != version || current.revision != revision || value == expected {
        return Err(CoinEditError::Stale);
    }
    if field == "roundSwap" {
        let deployed = i32::try_from(expected).map_err(|_| CoinEditError::InvalidCoin)?;
        let reserve = i32::try_from(value).map_err(|_| CoinEditError::InvalidCoin)?;
        let season = data.season(activity, version).ok_or(CoinEditError::WrongContent)?;
        run.refresh_solo_diy_bonds(package, data, season);
        let (context, _, economy) = run.effect_parts(data, season);
        economy.swap_local_owned_lineup(&context, deployed, reserve)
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
    staged.set_value(&["dnExt","autochess","lastLocalRoundEdit"], json!({
        "activity": activity, "version": version, "round": current.round, "at": now,
        "field": field, "before": before, "after": value,
    })).map_err(|_| CoinEditError::Missing)?;
    *state = staged;
    Ok(())
}
