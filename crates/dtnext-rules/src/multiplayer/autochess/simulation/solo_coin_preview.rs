use super::*;

mod round_actions;
pub use round_actions::round_action;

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

fn digest(raw: &Value) -> Result<String, CoinEditError> {
    let mut ordered = raw.clone();
    ordered.sort_all_objects();
    let bytes = serde_json::to_vec(&ordered).map_err(|_| CoinEditError::Missing)?;
    Ok(dtnext_data::resources::sha256(&bytes))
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

struct EditableRound<'a> {
    run: Run,
    season: &'a Value,
    revision: String,
    max_hp: i64,
}

fn editable_round<'a>(
    state: &mut PlayerState, package: &Package, data: &'a AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<EditableRound<'a>, CoinEditError> {
    let raw = state.get(&Run::path(activity)).ok_or(CoinEditError::Missing)?;
    let run = Run::deserialize(&raw).map_err(|_| CoinEditError::Missing)?;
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
    match run.phase {
        Phase::Preparation => {}
        Phase::Paused if run.pause_remaining != 0 && run.pause_remaining >= -1
            && run.resume_check.as_ref().is_some_and(|check| {
                check.round == run.round && check.unchanged.is_none()
            }) => {}
        _ => return Err(CoinEditError::UnsafePhase),
    }
    // 单人规程整备没有计时。机变结束后仍保留已完成的选择记录。
    if run.deadline != 0
        || run.hp <= 0
        || run.paused_preparation_phase.is_some()
        || run.special_preparation.as_ref().is_some_and(|s| s.curr_queue_index != -1)
        || run.solo_battle_start.is_some()
        || run.boss.as_ref().is_some_and(|boss| !boss.finished())
        || run.finished_log
        || run.terminal_self_report.is_some()
        || run.round == 0
        || run.legacy_reconnect_until.is_some()
    {
        return Err(CoinEditError::UnsafePhase);
    }
    let base_hp = season["bandDataListDict"][&run.band_id]["totalHp"].as_i64()
        .filter(|&hp| (1..=i64::from(i16::MAX)).contains(&hp)).ok_or(CoinEditError::WrongContent)?;
    if u8::try_from(run.economy.coin).is_err() || run.hp > i64::from(i16::MAX) {
        return Err(CoinEditError::InvalidCoin);
    }
    Ok(EditableRound { max_hp: base_hp.max(run.hp), run, season, revision: digest(&raw)? })
}

pub fn preparation_values(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, now: i64,
) -> Result<PreparationValues, CoinEditError> {
    let EditableRound { mut run, season, revision, max_hp } =
        editable_round(state, package, data, uid, activity, now)?;
    Ok(PreparationValues {
        round: run.round, revision, coin: i64::from(run.economy.coin), hp: run.hp, max_hp,
        lineup: run.economy.local_lineup(season, package),
        editor: round_actions::view(&mut run, package, data, season),
    })
}

pub fn edit_preparation(
    state: &mut PlayerState, package: &Package, data: &AutoChessData,
    uid: &str, activity: &str, version: &str, revision: &str,
    field: &str, expected: i64, value: i64, now: i64,
) -> Result<(), CoinEditError> {
    let EditableRound { mut run, season, revision: current, max_hp } =
        editable_round(state, package, data, uid, activity, now)?;
    if run.version_id != version || current != revision || value == expected {
        return Err(CoinEditError::Stale);
    }
    let [a, b, c, d] = Run::path(activity);
    let mut staged = state.fork();
    let mut edit = json!({
        "activity": activity, "version": version, "round": run.round, "at": now, "field": field,
    });
    if field == "roundSwap" {
        let deployed = i32::try_from(expected).map_err(|_| CoinEditError::InvalidCoin)?;
        let reserve = i32::try_from(value).map_err(|_| CoinEditError::InvalidCoin)?;
        run.refresh_solo_diy_bonds(package, data, season);
        let (context, _, economy) = run.effect_parts(data, season);
        economy.swap_local_owned_lineup(&context, deployed, reserve)
            .map_err(|_| CoinEditError::InvalidCoin)?;
        for id in [deployed, reserve] {
            let key = id.to_string();
            let position = run.economy.positions.get(&id).ok_or(CoinEditError::Missing)?;
            for (field, value) in [("position", i64::from(position.position)), ("direction", i64::from(position.direction))] {
                staged.set_i64(&[a, b, c, d, "economy", "positions", &key, field], value)
                    .map_err(|_| CoinEditError::Missing)?;
            }
        }
        staged.set_value(&[a, b, c, d, "economy", "bonds"], json!(run.economy.bonds))
            .map_err(|_| CoinEditError::Missing)?;
        edit["deployed"] = json!(deployed);
        edit["reserve"] = json!(reserve);
    } else {
        let coin = [a, b, c, d, "economy", "coin"];
        let hp = [a, b, c, d, "hp"];
        let (before, bounds, path) = match field {
            "roundCoin" => (i64::from(run.economy.coin), 0..=i64::from(u8::MAX), coin.as_slice()),
            "roundHp" => (run.hp, 1..=max_hp, hp.as_slice()),
            _ => return Err(CoinEditError::InvalidCoin),
        };
        if before != expected {
            return Err(CoinEditError::Stale);
        }
        if !bounds.contains(&value) {
            return Err(CoinEditError::InvalidCoin);
        }
        staged.set_i64(path, value).map_err(|_| CoinEditError::Missing)?;
        edit["before"] = json!(before);
        edit["after"] = json!(value);
    }
    staged.set_value(&["dnExt", "autochess", "lastLocalRoundEdit"], edit)
        .map_err(|_| CoinEditError::Missing)?;
    *state = staged;
    Ok(())
}
