use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    super::{data::is_regulation_version, legacy::{self, LegacyOutcome}, AutoChessData},
    cooperative::MODE_KIND_ENUM, enum_is, int, text, Phase, Run,
};
use crate::RuleError;

const ROOT: &str = "autochessPerm";
const COOPERATIVE_ORIGIN: &str = "cooperativeWireOrigin";

// HTTP settlement presentation, not Run.game_code or the TCP status.
#[repr(i32)]
pub(super) enum NativeSettleGamePlayerStatus {
    Interrupt = 0,
    Dead = 1,
    Pass = 2,
    Battling = 3,
}

impl NativeSettleGamePlayerStatus {
    pub(super) fn from_internal(code: &Value, allow_battling: bool) -> Option<Self> {
        match code.as_i64()? {
            1 => Some(Self::Interrupt),
            2 => Some(Self::Dead),
            3 => Some(Self::Pass),
            4 if allow_battling => Some(Self::Battling),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct CooperativeWireOrigin {
    content_hash: String,
    version_id: String,
    mode_id: String,
    room_id: String,
    game_id: String,
}

fn known_cooperative_summary(
    package: &Package, data: &AutoChessData, activity: &str, version: &str, mode: &str,
) -> bool {
    !data.is_legacy()
        && data.content_hash == package.content_hash
        && is_regulation_version(version)
        && data.version(version).and_then(|row| row["activityId"].as_str()) == Some(activity)
        && data.season(activity, version).is_some_and(|season| {
            enum_is(
                package, &season["modeDataDict"][mode]["modeType"],
                MODE_KIND_ENUM, "MULTI",
            )
        })
}

pub(super) fn cooperative_wire_origin(
    package: &Package, data: &AutoChessData, run: &Run, room_id: &str, game_id: &str,
) -> Option<CooperativeWireOrigin> {
    if room_id.is_empty() || game_id.is_empty() || run.team_id != room_id || run.scene_id != game_id
        || run.season(data).is_err()
        || !known_cooperative_summary(package, data, &run.activity_id, &run.version_id, &run.mode_id)
    {
        return None;
    }
    Some(CooperativeWireOrigin {
        content_hash: run.content_hash.clone(),
        version_id: run.version_id.clone(),
        mode_id: run.mode_id.clone(),
        room_id: room_id.to_owned(),
        game_id: game_id.to_owned(),
    })
}

pub(super) fn cooperative_receipt(
    response: &Value, room_id: &str, game_id: &str, origin: Option<&CooperativeWireOrigin>,
) -> Value {
    let mut receipt = json!({"gameId":game_id, "roomId":room_id, "response":response});
    if let Some(origin) = origin {
        receipt[COOPERATIVE_ORIGIN] = json!(origin);
    }
    receipt
}

pub(super) fn native_cooperative_response(mut response: Value, proven: bool) -> Value {
    if !proven || response.get("result").and_then(Value::as_i64) != Some(0) {
        return response;
    }
    let Some(finished) = response.pointer("/gameSettleData/gameFinished").and_then(Value::as_bool)
    else {
        return response;
    };
    if let Some(team) = response.pointer_mut("/gameSettleData/teamInfo").and_then(Value::as_array_mut) {
        for member in team {
            if let Some(code) = member.get_mut("gameCode") {
                if let Some(status) = NativeSettleGamePlayerStatus::from_internal(code, !finished) {
                    *code = json!(status as i32);
                }
            }
        }
    }
    response
}

pub(super) fn is_cooperative_receipt(receipt: &Value) -> bool {
    receipt.get("roomId").is_some() || receipt.get(COOPERATIVE_ORIGIN).is_some()
}

fn cached_cooperative_response(
    receipt: &Value,
    same_room: Option<&CooperativeWireOrigin>,
    accepts_marker: impl FnOnce(&CooperativeWireOrigin) -> bool,
) -> Option<Value> {
    let response = receipt.get("response")?.clone();
    let binds = |origin: &CooperativeWireOrigin| {
        !origin.room_id.is_empty()
            && !origin.game_id.is_empty()
            && !origin.mode_id.is_empty()
            && receipt["roomId"].as_str() == Some(origin.room_id.as_str())
            && receipt["gameId"].as_str() == Some(origin.game_id.as_str())
            && response.pointer("/gameSettleData/modeId").and_then(Value::as_str)
                == Some(origin.mode_id.as_str())
    };
    let proven = match receipt.get(COOPERATIVE_ORIGIN) {
        Some(value) => serde_json::from_value::<CooperativeWireOrigin>(value.clone())
            .ok().is_some_and(|origin| binds(&origin) && accepts_marker(&origin)),
        None => same_room.is_some_and(binds),
    };
    Some(native_cooperative_response(response, proven))
}

pub(super) fn same_room_cooperative_response(
    receipt: &Value, origin: Option<&CooperativeWireOrigin>,
) -> Value {
    cached_cooperative_response(receipt, origin, |marker| origin == Some(marker))
        .unwrap_or(Value::Null)
}

pub(super) fn evicted_cooperative_response(
    receipt: &Value, package: &Package, data: &AutoChessData, activity: &str,
) -> Option<Value> {
    cached_cooperative_response(receipt, None, |origin| {
        origin.content_hash == data.content_hash
            && known_cooperative_summary(package, data, activity, &origin.version_id, &origin.mode_id)
    })
}

#[derive(Serialize, Deserialize)]
pub(super) struct Terms {
    factor_percent: i64,
    cap: i64,
    shop_id: String,
}

impl Terms {
    pub(super) fn from_content(
        data: &AutoChessData,
        season: &Value,
        mode: &Value,
    ) -> Result<Self, RuleError> {
        if data.is_legacy() {
            return Ok(Self { factor_percent: 0, cap: 0, shop_id: String::new() });
        }
        let factor = mode["factor"]
            .as_f64()
            .filter(|factor| (0.0..=100.0).contains(factor))
            .ok_or_else(|| RuleError::internal("无效的卫戍协议认证倍率"))?;
        let cap = season["constData"]["itemMaxCount"]
            .as_i64()
            .filter(|cap| (0..=i64::from(i32::MAX)).contains(cap))
            .ok_or_else(|| RuleError::internal("无效的卫戍协议认证上限"))?;
        let shop_id = text(&season["seasonShop"], "shopId");
        if shop_id.is_empty() {
            return Err(RuleError::internal("缺少卫戍协议序列商店"));
        }
        // 序列 I 的难度倍率精确到百分位，从 FBO 浮点数还原后计算。
        Ok(Self {
            factor_percent: (factor * 100.0).round() as i64,
            cap,
            shop_id: shop_id.to_owned(),
        })
    }
}

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
) -> Result<Value, RuleError> {
    if data.is_legacy() {
        return settle_legacy(state, package, data, run, true, false, false);
    }
    settle_with(state, package, data, run, true, false, 0)
}

pub(super) fn settle_cooperative(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
    eligible: bool,
    violation: bool,
) -> Result<Value, RuleError> {
    if data.is_legacy() {
        return settle_legacy(state, package, data, run, eligible, violation, true);
    }
    let trophy = if eligible { trophy_points(run) } else { 0 };
    settle_with(state, package, data, run, eligible, violation, trophy)
}

fn settle_legacy(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
    eligible: bool,
    violation: bool,
    cooperative: bool,
) -> Result<Value, RuleError> {
    if run.phase != Phase::Finished {
        return Err(RuleError::bad_request("卫戍协议模拟尚未结束"));
    }
    let season = run.season(data)?;
    let eligible = eligible && data.reward_version(run.end_ts)
        .is_some_and(|(activity, _)| activity == run.activity_id);
    let active_bonds: Vec<_> = run.economy.bonds.iter()
        .filter(|(_, bond)| bond.is_active)
        .map(|(id, bond)| {
            (id.as_str(), i64::from(bond.stack_persist_cnt) + i64::from(bond.stack_tmp_cnt))
        })
        .collect();
    let deployed = deployed_chars(run);
    let deployed_bonds: Vec<_> = deployed.iter()
        .filter_map(|row| row["chessId"].as_str())
        .filter_map(|id| season["charChessDataDict"][id]["bondIds"].as_array())
        .flatten().filter_map(Value::as_str).collect();
    let progress = legacy::settle(state, package, season, &run.activity_id, run.end_ts,
        &LegacyOutcome {
            mode_id: &run.mode_id,
            band_id: &run.band_id,
            pass_round: run.pass_round,
            cleared: run.game_code == 3,
            eligible,
            cooperative,
            hidden_boss_defeated: run.boss_record.iter().any(|boss| boss["isHiddenBoss"] == true),
            active_bonds: &active_bonds,
            deployed_bonds: &deployed_bonds,
            specialist_acquisitions: Some(run.specialist_acquisitions),
        },
    )?;
    if violation {
        let ban = super::season::state_path(&run.activity_id, &["match", "bannedUntilTs"]);
        let until = state.get_i64(&ban).unwrap_or(0).max(run.phase_end_ts.unwrap_or(run.end_ts).saturating_add(120));
        state.set_value(&ban, json!(until))?;
    }
    Ok(settlement_response(run, violation, progress.trophy, json!({
        "trophyRecord": progress.trophy_gain,
        "normalMilestone": progress.normal_milestone,
        "dailyMilestone": progress.daily_milestone,
        "dailyProcessAdd": progress.daily_process_add,
    })))
}

/// Keep badge progression local to the selected strategy. Imported malformed
/// values are not silently repaired or allowed to fail the rest of settlement.
fn count_band_pass(state: &mut PlayerState, run: &Run) -> Result<(), RuleError> {
    let path = [ROOT, "seasons", &run.activity_id, "band", &run.band_id, "passCnt"];
    let count = match state.get(&path[..5]) {
        Some(row) => {
            let Some(fields) = row.as_object() else { return Ok(()) };
            match fields.get("passCnt") {
                None => 0,
                Some(value) => match value.as_i64().and_then(|value| i32::try_from(value).ok()) {
                    Some(value) if value >= 0 => value,
                    _ => return Ok(()),
                },
            }
        }
        None => {
            if state.get(&path[..4]).is_some_and(|value| !value.is_object()) {
                return Ok(());
            }
            0
        }
    };
    if count < i32::MAX {
        state.set_value(&path, json!(count + 1))?;
    }
    Ok(())
}

fn settle_with(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
    eligible: bool,
    violation: bool,
    trophy_gain: i64,
) -> Result<Value, RuleError> {
    if run.phase != Phase::Finished {
        return Err(RuleError::bad_request("卫戍协议模拟尚未结束"));
    }
    let Terms {
        factor_percent,
        cap,
        shop_id,
    } = &run.settlement;
    let earned_path = [ROOT, "seasons", run.activity_id.as_str(), "farmCoin"];
    let balance_path = [ROOT, "shop", "seasonShop", shop_id.as_str(), "coin"];
    let complete_path = [
        ROOT,
        "seasons",
        run.activity_id.as_str(),
        "mode",
        run.mode_id.as_str(),
        "completeCnt",
    ];
    let trophy_path = [ROOT, "seasons", run.activity_id.as_str(), "trophyNum"];
    let earned = counter(state, &earned_path)?;
    let trophy = counter(state, &trophy_path)?;
    let defeated_final_boss = run.boss_record.iter().any(|boss| {
        !run.boss_id.is_empty()
            && text(boss, "bossId") == run.boss_id
            && boss["isHiddenBoss"] == false
    });
    let score = i64::from(round_score(run.pass_round)) + if defeated_final_boss { 50 } else { 0 };
    // 官服取整待用实测确认。
    let reward = score.saturating_mul(*factor_percent) / 100;
    let award = if eligible {
        reward.min(cap.saturating_sub(earned).max(0))
    } else {
        0
    };

    let mut next = state.fork();
    if award > 0 {
        let balance = counter(state, &balance_path)?;
        let balance = balance
            .checked_add(award)
            .filter(|amount| *amount <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("卫戍协议认证余额超出范围"))?;
        next.set_value(&earned_path, json!(earned + award))?;
        next.set_value(&balance_path, json!(balance))?;
    }
    // 换包后仍按开局保存的结算条款发放认证，不能用新表推算旧局任务。
    let regulation = run.season(data).ok().filter(|_| is_regulation_version(&run.version_id));
    if let Some(season) = regulation.filter(|_| eligible) {
        super::super::season::record_regulation_bands(
            &mut next, &run.activity_id, season, &run.economy, run.game_code == 3,
        )?;
    }
    if eligible && run.game_code == 3 {
        let complete = counter(state, &complete_path)?;
        next.set_value(
            &complete_path,
            json!((complete + 1).min(i64::from(i32::MAX))),
        )?;
        if let Some(season) = regulation {
            let band = &season["bandDataListDict"][&run.band_id];
            if !run.band_id.is_empty() && super::band_allowed(run, &run.band_id, band) {
                count_band_pass(&mut next, run)?;
            }
            if let Some(level) = super::super::season::regulation_solo_level(
                package, &run.mode_id, &season["modeDataDict"][&run.mode_id],
            ).filter(|_| defeated_final_boss) {
                let hidden_victory = run.rounds.last_key_value().is_some_and(|(&last, round)| {
                    run.pass_round == last && run.round == last && !round.boss_id.is_empty()
                        && run.boss_record.iter().any(|boss| {
                            boss["isHiddenBoss"] == true && text(boss, "bossId") == round.boss_id
                        })
                });
                super::super::season::record_challenge_bonus(
                    &mut next, package, &run.activity_id, level, hidden_victory,
                    run.hp, int(band, "totalHp"),
                )?;
            }
        }
    }
    if let Some(season) = regulation.filter(|_| eligible && data.regulation_open(package, run.end_ts)) {
        let active_bonds: Vec<_> = run.economy.bonds.iter()
            .filter(|(_, bond)| bond.is_active)
            .map(|(id, bond)| (id.as_str(), i64::from(bond.stack_persist_cnt) + i64::from(bond.stack_tmp_cnt)))
            .collect();
        let mut peaks = run.economy.bond_peaks.clone();
        for &(id, layers) in &active_bonds {
            let peak = peaks.entry(id.to_owned()).or_default();
            *peak = (*peak).max(layers);
        }
        let bond_layers: Vec<_> = peaks.iter().map(|(id, &layers)| (id.as_str(), layers)).collect();
        let cleared = run.game_code == 3;
        super::super::regulation_missions::settle(
            &mut next, package, run.end_ts, &run.mode_id, run.pass_round, cleared, &active_bonds,
        )?;
        crate::medal_progress::record_autochess_perm_medals(
            &mut next, package, run.end_ts, &run.activity_id, season,
            crate::medal_progress::AutoChessPermMedals {
                cleared_mode: if cleared { &run.mode_id } else { "" },
                upgrades: run.economy.title_counters().map_or(0, |c| c.character_promotions as i64),
                active_bonds: &active_bonds,
                bond_layers: &bond_layers,
            },
        )?;
    }
    let updated_trophy = trophy.saturating_add(trophy_gain).min(i64::from(i32::MAX));
    if updated_trophy != trophy {
        next.set_value(&trophy_path, json!(updated_trophy))?;
    }
    if violation {
        let ban = [
            ROOT,
            "seasons",
            run.activity_id.as_str(),
            "match",
            "bannedUntilTs",
        ];
        // 本服递增规则。最近一次违规满一天后恢复首档，以对局结束时间计。
        let phase_end = run.phase_end_ts.unwrap_or(run.end_ts);
        let history = ["dnExt", "autochess", "penalties", &run.activity_id];
        let previous = next.get(&history).unwrap_or_default();
        let level = if previous["at"].as_i64().is_some_and(|at| phase_end.saturating_sub(at) < 86_400) {
            previous["level"].as_u64().unwrap_or(0).saturating_add(1).min(4)
        } else {
            0
        };
        let until = next.get_i64(&ban).unwrap_or(0).max(phase_end.saturating_add(120 << level));
        next.set_value(&history, json!({"at": phase_end, "level":level}))?;
        next.set_value(&ban, json!(until))?;
    }

    let result = settlement_response(run, violation, updated_trophy, json!({
        "trophy": updated_trophy - trophy, "farmCoinDelta": award, "farmCoin": earned + award,
    }));
    *state = next;
    Ok(result)
}

fn settlement_response(run: &Run, violation: bool, trophy: i64, records: Value) -> Value {
    json!({
        "result": 0,
        "gameSettleData": {
            "modeId": run.mode_id,
            "bandId": run.band_id,
            "startTs": run.start_ts,
            "endTs": run.end_ts,
            "gameFinished": true,
            "isViolation": violation,
            "bossRecord": run.boss_record,
            "onStageChars": deployed_chars(run),
            "onStageBond": run.economy.bonds.iter().filter(|(_, bond)| bond.is_active)
                .map(|(id, bond)| json!({"bondId": id, "layer": bond.stack_persist_cnt + bond.stack_tmp_cnt}))
                .collect::<Vec<_>>(),
            "teamInfo": [{
                "uid": run.uid,
                "uidIndex": 0,
                "channel": 0,
                "passRound": run.pass_round,
                "gameCode": run.game_code,
                "card": player_card(run, trophy, &[]),
            }],
            "recordInfos": records,
        },
    })
}

fn trophy_points(run: &Run) -> i64 {
    // V3_1 contains the four reward bands. The point values use the published
    // predecessor table until a matching V3_1 settlement sample is available.
    match run.pass_round {
        0..=4 => 0,
        5..=8 => 1,
        9..=11 => 2,
        12..=13 => 3,
        _ => match (run.mode_id.as_str(), run.pass_round > 14) {
            ("mode_multi_abyss", true) => 8,
            ("mode_multi_abyss", false) => 6,
            ("mode_multi_hard", true) => 7,
            ("mode_multi_normal", true) => 5,
            ("mode_multi_hard", false) => 5,
            ("mode_multi_normal", false) => 4,
            _ => 3,
        },
    }
}

// PRTS《卫戍协议·规程》序列 I 的对局认证表。
fn round_score(round: u8) -> u16 {
    match round {
        0..=10 => u16::from(round) * 10,
        11 => 120,
        12 => 140,
        13 => 160,
        _ => 200,
    }
}

fn counter(state: &mut PlayerState, path: &[&str]) -> Result<i64, RuleError> {
    match state.get(path) {
        None | Some(Value::Null) => Ok(0),
        Some(value) => value
            .as_i64()
            .filter(|amount| (0..=i64::from(i32::MAX)).contains(amount))
            .ok_or_else(|| RuleError::internal(format!("无效的卫戍协议计数 {}", path.join(".")))),
    }
}

fn deployed_chars(run: &Run) -> Vec<Value> {
    run.economy
        .positions
        .values()
        .filter_map(|position| {
            if !run
                .economy
                .board_cells
                .battlefield
                .contains(&position.position)
            {
                return None;
            }
            let character = run.economy.characters.get(&position.inst_id)?;
            let slot = run.squad.get(&character.chess_id)?;
            let equip_ids: Vec<_> = character
                .equip_inst_ids
                .iter()
                .filter_map(|id| run.economy.equipment.get(id))
                .map(|equipment| &equipment.chess_id)
                .collect();
            Some(json!({
                "chessId": character.chess_id,
                "equipId": equip_ids,
                "type": int(slot, "type"),
                "charId": text(slot, "charId"),
                "tmplId": text(slot, "tmplId"),
                "skin": text(slot, "skin"),
            }))
        })
        .collect()
}

pub(super) fn player_card(run: &Run, trophy: i64, titles: &[&str]) -> Value {
    let profile = &run.profile;
    let avatar = &profile["avatar"];
    let skin = &profile["skin"];
    let skin_id = text(skin, "selected");
    let mut card = json!({
        "nickname": text(profile, "nickName"),
        "nicknameNumber": text(profile, "nickNumber"),
        "level": int(profile, "level"),
        "trophyNum": trophy,
        "secretary": text(profile, "secretary"),
        "secretarySkinId": text(profile, "secretarySkinId"),
        "secretarySkinSp": profile["secretarySkinSp"] == true,
        "avatarType": avatar["type"].as_str().unwrap_or("NONE"),
        "avatarId": text(avatar, "id"),
        "nameCardSkinId": skin_id,
        "nameCardSkinTmpl": int(&skin["tmpl"], skin_id),
    });
    if super::super::data::is_legacy_activity(&run.activity_id) {
        card["title"] = json!(titles.first().copied().unwrap_or_default());
    } else {
        card["titleList"] = json!(titles);
    }
    card
}
