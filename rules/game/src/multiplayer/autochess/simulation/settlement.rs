use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use super::{
    super::{
        data::{is_regulation_version, ACTIVITY_ID},
        legacy::{self, LegacyOutcome}, medals, progression::{self, MissionFacts}, AutoChessData,
    },
    enum_is, int, text, Phase, Run,
};

const ROOT: &str = "autochessPerm";
const COOPERATIVE_ORIGIN: &str = "cooperativeWireOrigin";

// HTTP settlement presentation, not Run.game_code or the TCP status.
#[repr(i32)]
enum NativeSettleGamePlayerStatus {
    Interrupt = 0,
    Dead = 1,
    Pass = 2,
    Battling = 3,
}

impl NativeSettleGamePlayerStatus {
    fn from_internal(code: &Value, allow_battling: bool) -> Option<Self> {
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
                super::super::data::MODE_TYPE_ENUM, "MULTI",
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

pub(super) fn native_response(mut response: Value, proven: bool, cooperative: bool) -> Value {
    if !proven || response.field_i64("result") != Some(0) {
        return response;
    }
    let finished = some_or!(response["gameSettleData"].field_bool("gameFinished"), return response);
    let team = some_or!(response.pointer_mut("/gameSettleData/teamInfo").and_then(Value::as_array_mut), return response);
    if cooperative || (finished && team.len() == 1) {
        for code in team.iter_mut().filter_map(|member| member.get_mut("gameCode")) {
            if let Some(status) = NativeSettleGamePlayerStatus::from_internal(code, !finished) {
                *code = json!(status as i32);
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
        Some(value) => CooperativeWireOrigin::deserialize(value)
            .ok().is_some_and(|origin| binds(&origin) && accepts_marker(&origin)),
        None => same_room.is_some_and(binds),
    };
    Some(native_response(response, proven, true))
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
    pub(super) fn from_content(data: &AutoChessData, season: &Value, mode: &Value) -> RuleResult<Self> {
        if data.is_legacy() {
            return Ok(Self { factor_percent: 0, cap: 0, shop_id: String::new() });
        }
        let factor = mode["factor"]
            .as_f64()
            .filter(|factor| (0.0..=100.0).contains(factor)).or_internal("无效的卫戍协议认证倍率")?;
        let cap = season["constData"]["itemMaxCount"]
            .as_i64()
            .filter(|cap| (0..=i64::from(i32::MAX)).contains(cap)).or_internal("无效的卫戍协议认证上限")?;
        let shop_id = text(&season["seasonShop"], "shopId");
        RuleError::internal_if(shop_id.is_empty(), "缺少卫戍协议序列商店")?;
        // 序列 I 的难度倍率精确到百分位，从 FBO 浮点数还原后计算。
        Ok(Self {
            factor_percent: (factor * 100.0).round() as i64,
            cap,
            shop_id: shop_id.to_owned(),
        })
    }
}

pub(super) struct Participation {
    pub eligible: bool,
    pub violation: bool,
}

fn mission_facts<'a>(run: &'a Run, active_bonds: &'a [(&'a str, i64)]) -> MissionFacts<'a> {
    MissionFacts {
        mode_id: &run.mode_id,
        pass_round: run.pass_round,
        cleared: run.game_code == 3,
        active_bonds,
    }
}

fn settle_legacy(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
    eligible: bool,
    violation: bool,
    cooperative: bool,
) -> RuleResult<Value> {
    let season = run.season(data)?;
    let eligible = eligible && data.reward_version(run.end_ts)
        .is_some_and(|(activity, _)| activity == run.activity_id);
    let active_bonds: Vec<_> = run.economy.active_bonds().collect();
    let deployed = deployed_chars(run);
    let deployed_bonds: Vec<_> = deployed.iter()
        .filter_map(|row| row["chessId"].as_str())
        .filter_map(|id| season["charChessDataDict"][id]["bondIds"].as_array())
        .flatten().filter_map(Value::as_str).collect();
    let progress = legacy::settle(state, package, season, &run.activity_id, run.end_ts,
        &LegacyOutcome {
            mission: mission_facts(run, &active_bonds),
            band_id: &run.band_id,
            eligible,
            cooperative,
            hidden_boss_defeated: run.boss_record.iter().any(|boss| boss["isHiddenBoss"] == true),
            deployed_bonds: &deployed_bonds,
            specialist_acquisitions: run.specialist_acquisitions,
        },
    )?;
    if violation {
        let ban = super::season::state_path(&run.activity_id, &["match", "bannedUntilTs"]);
        let until = state.get_i64_or_zero(&ban).max(run.phase_end_ts.unwrap_or(run.end_ts).saturating_add(120));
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
fn count_band_pass(state: &mut PlayerState, run: &Run) -> RuleResult {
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

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    run: &Run,
    participation: Option<Participation>,
) -> RuleResult<Value> {
    RuleError::reject_if(run.phase != Phase::Finished, "卫戍协议模拟尚未结束")?;
    let cooperative = participation.is_some();
    let Participation { eligible, violation } = participation.unwrap_or(Participation { eligible: true, violation: false });
    if data.is_legacy() {
        return settle_legacy(state, package, data, run, eligible, violation, cooperative);
    }
    let trophy_gain = if cooperative && eligible { trophy_points(run) } else { 0 };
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
            .filter(|amount| *amount <= i64::from(i32::MAX)).or_internal("卫戍协议认证余额超出范围")?;
        next.set_value(&earned_path, json!(earned + award))?;
        next.set_value(&balance_path, json!(balance))?;
    }
    // 换包后仍按开局保存的结算条款发放认证，不能用新表推算旧局任务。
    let regulation = run.season(data).ok().filter(|_| run.is_regulation());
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
            if !cooperative && run.boss_record.iter().any(|boss| boss["isHiddenBoss"] == true) {
                super::season::record_hidden_victory(
                    &mut next, package, &run.activity_id, season, &run.mode_id,
                )?;
            }
            let band = &season["bandDataListDict"][&run.band_id];
            if !run.band_id.is_empty() && super::band_allowed(run, &run.band_id, band) {
                count_band_pass(&mut next, run)?;
            }
        }
    }
    if let Some(season) = regulation.filter(|_| eligible && data.regulation_open(package, run.end_ts)) {
        let active_bonds: Vec<_> = run.economy.active_bonds().collect();
        let mut peaks = run.economy.bond_peaks.clone();
        for &(id, layers) in &active_bonds {
            let peak = peaks.entry(id.to_owned()).or_default();
            *peak = (*peak).max(layers);
        }
        let bond_layers: Vec<_> = peaks.iter().map(|(id, &layers)| (id.as_str(), layers)).collect();
        let mission = mission_facts(run, &active_bonds);
        progression::update_missions(&mut next, package, ACTIVITY_ID, run.end_ts, Some(&mission))?;
        medals::record_simulation(
            &mut next, package, run.end_ts, &run.activity_id, season, &mission,
            medals::Simulation::Permanent {
                upgrades: run.economy.title_counters().map_or(0, |c| c.character_promotions as i64),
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

fn counter(state: &mut PlayerState, path: &[&str]) -> RuleResult<i64> {
    match state.get(path) {
        None | Some(Value::Null) => Ok(0),
        Some(value) => value
            .as_i64()
            .filter(|amount| (0..=i64::from(i32::MAX)).contains(amount))
            .ok_or_else(|| RuleError::internal(format!("无效的卫戍协议计数 {}", path.join(".")))),
    }
}

fn deployed_chars(run: &Run) -> Vec<Value> {
    run.economy.positions.values()
        .filter(|position| run.economy.board_cells.battlefield.contains(&position.position))
        .filter_map(|position| {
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

pub(in crate::multiplayer::autochess) mod titles {
    use std::cmp::Reverse;
    use std::collections::BTreeSet;

    use serde_json::Value;

    const TITLE_IDS: [&str; 6] = [
        "comment_1",
        "comment_2",
        "comment_3",
        "comment_4",
        "comment_5",
        "comment_6",
    ];

    #[derive(Clone, Copy)]
    pub(in super::super::super) struct Candidate {
        pub boss_damage: u64,
        pub active_layers: u64,
        pub lp_lost: u64,
        pub promotions: u64,
        pub equipment_uses: u64,
        pub funds_spent: u64,
        pub cleared: bool,
    }

    impl Candidate {
        fn scores(self) -> [Option<u64>; 6] {
            [
                positive(self.boss_damage).filter(|_| self.cleared),
                positive(self.active_layers),
                self.cleared.then_some(u64::MAX - self.lp_lost),
                positive(self.promotions),
                positive(self.equipment_uses),
                positive(self.funds_spent),
            ]
        }
    }

    fn positive(value: u64) -> Option<u64> {
        (value > 0).then_some(value)
    }

    pub(in super::super::super) fn award(catalogue: &Value, seats: &[Option<Candidate>]) -> Vec<Option<&'static str>> {
        let scores: Vec<_> = seats
            .iter()
            .map(|candidate| candidate.map(Candidate::scores))
            .collect();
        let mut ranked = Vec::new();
        for (category, &id) in TITLE_IDS.iter().enumerate() {
            if catalogue[id]["id"].as_str() != Some(id) {
                continue;
            }
            let mut standings: Vec<_> = scores
                .iter()
                .enumerate()
                .filter_map(|(seat, scores)| Some((Reverse(scores.as_ref()?[category]?), seat)))
                .collect();
            standings.sort_unstable();
            let mut previous = None;
            let mut rank = 0;
            for (position, (score, seat)) in standings.into_iter().enumerate() {
                if previous != Some(score) {
                    rank = position;
                    previous = Some(score);
                }
                ranked.push((rank, category, seat));
            }
        }
        ranked.sort_unstable();
        let mut awards = vec![None; seats.len()];
        let mut awarded = [false; TITLE_IDS.len()];
        for (_, category, seat) in ranked {
            if !awarded[category] && awards[seat].is_none() {
                awarded[category] = true;
                awards[seat] = Some(TITLE_IDS[category]);
            }
        }
        awards
    }

    #[derive(Default)]
    pub(in super::super::super) struct RegulationCandidate {
        pub active_layers: u64,
        pub balanced_bonds: bool,
        pub help_kills: u64,
        pub equipment_obtained: u64,
        pub equipped_elite_items: usize,
        pub funds_spent: u64,
        pub funds_lost: u64,
        pub promotions: u64,
        pub elite_lineup: bool,
        pub boss_damage: u64,
        pub boss_max_hp: u64,
        pub lifesavers: BTreeSet<usize>,
    }

    pub(in super::super::super) fn award_regulation<'a>(
        catalogue: &'a Value,
        seats: &[Option<RegulationCandidate>],
    ) -> Vec<Vec<&'a str>> {
        let total_layers = seats.iter().flatten().map(|seat| seat.active_layers).sum();
        let damage_tier = |seat: &RegulationCandidate| {
            rank(percentage(seat.boss_damage, seat.boss_max_hp), 20, 35)
        };
        let supported_leaders: BTreeSet<_> = seats.iter().flatten()
            .filter(|seat| damage_tier(seat).and_then(|tier| regulation_title(catalogue, "DAMAGE", tier)).is_some())
            .flat_map(|seat| seat.lifesavers.iter().copied())
            .collect();
        let best_helper = seats
            .iter()
            .enumerate()
            .filter_map(|(index, seat)| Some((seat.as_ref()?.help_kills, Reverse(index))))
            .max()
            .filter(|(kills, _)| *kills > 0)
            .map(|(_, Reverse(index))| index);

        seats
            .iter()
            .enumerate()
            .map(|(index, seat)| {
                let Some(seat) = seat else { return Vec::new() };
                // The catalogue names the tiers. Normal-tier thresholds are local.
                let tiers = [
                    (
                        "BOND",
                        rank(percentage(seat.active_layers, total_layers), 20, 35),
                        seat.balanced_bonds,
                        false,
                    ),
                    (
                        "KILL",
                        rank(seat.help_kills, 5, 15),
                        best_helper == Some(index),
                        false,
                    ),
                    (
                        "EQUIP",
                        rank(seat.equipment_obtained, 8, 16),
                        (3..=5).contains(&seat.equipped_elite_items),
                        true,
                    ),
                    (
                        "COIN",
                        rank(seat.funds_spent, 60, 100),
                        seat.funds_lost >= 3,
                        false,
                    ),
                    ("CHAR", rank(seat.promotions, 3, 6), seat.elite_lineup, true),
                    (
                        "DAMAGE",
                        damage_tier(seat),
                        supported_leaders.contains(&index),
                        false,
                    ),
                ];
                let mut awards = Vec::new();
                for (category, tier, special, requires_no_tier) in tiers {
                    if let Some(id) =
                        tier.and_then(|value| regulation_title(catalogue, category, value))
                    {
                        awards.push(id);
                    }
                    if special && (!requires_no_tier || tier.is_none()) {
                        if let Some(id) = regulation_title(catalogue, category, 0) {
                            awards.push(id);
                        }
                    }
                }
                awards
            })
            .collect()
    }

    fn rank(value: u64, first: u64, second: u64) -> Option<u8> {
        if value >= second {
            Some(2)
        } else if value >= first {
            Some(1)
        } else {
            None
        }
    }

    fn percentage(value: u64, total: u64) -> u64 {
        u128::from(value.min(total))
            .saturating_mul(100)
            .checked_div(u128::from(total))
            .unwrap_or(0) as u64
    }

    fn regulation_title<'a>(catalogue: &'a Value, category: &str, rank: u8) -> Option<&'a str> {
        catalogue.as_object()?.iter().find_map(|(id, row)| {
            (row["id"] == id.as_str()
                && row["type"] == category
                && row["rank"].as_u64() == Some(u64::from(rank))
                && row["point"].as_u64() == Some(u64::from(rank != 0)))
            .then_some(id.as_str())
        })
    }
}
