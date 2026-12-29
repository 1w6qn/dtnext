mod actions;
mod battle;
mod creation;
mod http;
mod preparation;
mod strategy;
mod view;

use actions::{
    apply_bond_packet, apply_boss_bonds, apply_directive_choice, apply_player_skill,
    operate_economy, skill_target, submit_boss_actions,
};
use battle::{
    battle_report_key, BattleReport, can_enter_hidden, credit_boss_treasures, end_round,
    finish_after_boss, finished_boss_replay, finished_boss_round, load_enemies,
    record_boss_outcome, remaining_life, round_enemy_ranges,
};
use creation::{compose_run, regulation_opening_bonds, schedule};
pub use creation::{create_team, RunIdentity};
use http::validate_finish_report;
pub use http::http_command;
use preparation::{
    apply_mystery_customer, begin_battle, begin_round, boss_force_end_ts, complete_special,
    end_preparation, enter_preparation, prepare_round_economy, round_special, set_round_board,
    start_combat,
};
use strategy::{band_allowed, choose_strategy, select_diy, timeout_strategy};
use view::{attach_golden_char_broadcasts, attach_scene_notice, SceneNotice, solo_view};

use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::character::record_profession;
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use super::{
    boss::{BossSimulation, StepAction},
    data::REGULATION_EXPANSION_ID,
    economy::{normal_id, BondStatus, CharacterMerge, Economy, SOLO_BOSS_MOVE_OFFSET},
    effects::{mystery_customer, BondLayerChange, EffectContext, EffectState, MysteryCustomer},
    equipment_stock::EquipmentStock,
    season,
    special_preparation::{BountyEffect, SpecialPreparation},
    AutoChessData,
};

mod opening_bonds;
mod socket;

pub use socket::socket_command;

pub(super) mod settlement;

pub mod cooperative;

pub mod solo_coin_preview;

pub const BOSS_STEP_MS: u64 = super::boss::STEP_DURATION_MS as u64;
const REGULATION_BOSS_SECONDS: i64 = 120;
const ROOT: [&str; 3] = ["dnExt", "autochess", "runs"];
const ECONOMY_ACTIONS: &[&str] = &[
    "shopRefresh",
    "shopBuy",
    "shopFrozen",
    "shopUpgrade",
    "useEquip",
    "destroyChess",
    "changePosition",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Briefing,
    Strategy,
    Diy,
    Loading,
    SpecialPreparation,
    Preparation,
    Battle,
    Paused,
    Finished,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Round {
    level_id: String,
    boss_id: String,
    preparation_seconds: i64,
    boss_reduce_seconds: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    content_hash: String,
    activity_id: String,
    version_id: String,
    mode_id: String,
    team_id: String,
    team_token: String,
    scene_id: String,
    scene_token: String,
    battle_id: String,
    address: String,
    uid: String,
    profile: Value,
    skin_id: String,
    stage_id: String,
    stage_seed: i32,
    enemy_types: Vec<String>,
    rounds: BTreeMap<u8, Round>,
    boss_id: String,
    band_id: String,
    #[serde(default)]
    available_bands: Option<BTreeSet<String>>,
    #[serde(default)]
    opening_bonds: Option<opening_bonds::Draft>,
    round: u8,
    pass_round: u8,
    hp: i64,
    #[serde(default)]
    unchanged_rounds: u8,
    #[serde(default)]
    damaged_rounds: u8,
    start_ts: i64,
    end_ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase_end_ts: Option<i64>,
    deadline: i64,
    pause_remaining: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paused_preparation_phase: Option<Phase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resume_check: Option<ResumeCheck>,
    #[serde(default)]
    legacy_reconnect_until: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    solo_battle_start: Option<SoloBattleStart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_self_report: Option<String>,
    phase: Phase,
    game_code: i64,
    mode_range: i64,
    match_flag: bool,
    squad: Value,
    diy: Vec<i16>,
    economy: Economy,
    login_time: Option<i64>,
    finished_log: bool,
    boss_record: Vec<Value>,
    settlement: settlement::Terms,
    purchases: BTreeMap<i32, Purchase>,
    #[serde(default)]
    specialist_acquisitions: i64,
    enemy_plan: Vec<EnemyPlan>,
    boss: Option<BossSimulation>,
    #[serde(default)]
    effects: EffectState,
    #[serde(default)]
    special_preparation: Option<SpecialPreparation>,
    #[serde(default)]
    bounties: Vec<ActiveBounty>,
    #[serde(default)]
    hidden_boss_gate: super::hidden_boss::HiddenBossGate,
}

#[derive(Serialize, Deserialize)]
struct SoloBattleStart {
    hp: i64,
    bonds: BTreeMap<String, BondStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bond_peaks: Option<BTreeMap<String, i64>>,
}

#[derive(Serialize, Deserialize)]
struct ActiveBounty {
    start_round: u8,
    effect_instance_id: i32,
    effect: BountyEffect,
    #[serde(default)]
    fixed_position: Option<i32>,
    #[serde(default)]
    removed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EnemyPlan {
    enemy_type: u8,
    enemy_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced_enemy_key: Option<String>,
    action_index: u8,
    count: u8,
    round: u8,
    #[serde(default)]
    effect_instance_id: i32,
    #[serde(default)]
    fixed_position: Option<i32>,
}

impl EnemyPlan {
    fn is_treasure(&self) -> bool {
        self.fixed_position.is_some()
    }

    fn bounty<'a>(&self, bounties: &'a [ActiveBounty]) -> Option<&'a BountyEffect> {
        if self.effect_instance_id == 0 || self.is_treasure() {
            return None;
        }
        bounties
            .iter()
            .find(|row| {
                row.effect_instance_id == self.effect_instance_id
                    && row.active(self.round)
                    && row.effect.enemy_id == self.enemy_key
            })
            .map(|row| &row.effect)
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
struct Purchase {
    slot_id: u8,
    is_special: bool,
}

impl Phase {
    fn is_lobby(self) -> bool {
        matches!(self, Self::Briefing | Self::Strategy | Self::Diy)
    }
}

#[derive(Serialize, Deserialize)]
struct ResumeCheck {
    round: u8,
    fingerprint: String,
    unchanged: Option<bool>,
}

impl Run {
    fn effect_parts<'a>(
        &'a mut self,
        data: &'a AutoChessData,
        season: &'a Value,
    ) -> (EffectContext<'a>, &'a mut EffectState, &'a mut Economy) {
        let context = EffectContext {
            data,
            season,
            mode_id: &self.mode_id,
            squad: &self.squad,
            band_id: &self.band_id,
            round: self.round,
        };
        (context, &mut self.effects, &mut self.economy)
    }

    fn record_battle_bond_peaks(&mut self) {
        // 暂离会还原战斗前的峰值，首次收到叠层回报时才需要备份。
        if let Some(start) = &mut self.solo_battle_start {
            start
                .bond_peaks
                .get_or_insert_with(|| self.economy.bond_peaks.clone());
        }
        self.economy.record_bond_peaks();
    }

    // 只比较持久化的玩家可见状态。战斗从回合边界恢复，无法据此证明原生客户端已重启。
    fn resume_fingerprint(&self) -> RuleResult<String> {
        let e = &self.economy;
        let identity = (
            &self.activity_id,
            &self.version_id,
            &self.content_hash,
            &self.mode_id,
            self.start_ts,
        );
        let board = (&e.characters, &e.equipment, &e.positions, &e.bonds);
        let shop = (
            e.coin,
            e.shop_level,
            e.refresh_seq,
            &e.goods,
            &e.special_goods,
        );
        let bytes = serde_json::to_vec(&(
            identity,
            self.round,
            self.hp,
            &self.band_id,
            &self.diy,
            board,
            shop,
        ))?;
        Ok(dtnext_data::resources::sha256(&bytes))
    }

    fn is_regulation(&self) -> bool {
        super::data::is_regulation_version(&self.version_id)
    }

    fn refresh_equipment_stock(&mut self, mut other_seats: EquipmentStock) {
        if self.is_regulation() {
            other_seats.expansion = self.version_id == REGULATION_EXPANSION_ID;
            self.effects.count_deferred_equipment(&mut other_seats);
            self.economy.set_equipment_stock(other_seats);
        }
    }

    fn refresh_solo_diy_bonds(&mut self, package: &Package, data: &AutoChessData, season: &Value) {
        let mut resolved = BTreeMap::new();
        if self.is_regulation() && self.content_hash == data.content_hash {
            if let Some(squad) = self.squad.as_object_mut() {
                if let Some(entries) = season["diyChessDict"].as_object() {
                    for chess_id in entries.keys() {
                        let Some(slot) = squad.get_mut(chess_id) else {
                            continue;
                        };
                        if let Some(bond) = opening_bonds::owned_diy_bond(
                            package,
                            &data.shared,
                            season,
                            chess_id,
                            slot,
                        ) {
                            slot["bonds"] = json!([bond]);
                            resolved.insert(chess_id.clone(), bond.to_owned());
                        }
                    }
                }
            }
        }
        self.economy.set_solo_diy_bonds(resolved);
    }

    fn count_equipment_stock(&self, used: &mut EquipmentStock) {
        self.economy.count_equipment(used);
        self.effects.count_deferred_equipment(used);
    }

    fn path(activity: &str) -> [&str; 4] {
        [ROOT[0], ROOT[1], ROOT[2], activity]
    }

    fn read(state: &mut PlayerState, activity: &str) -> RuleResult<Option<Self>> {
        state
            .get(&Self::path(activity))
            .map(|value| {
                serde_json::from_value(value)
                    .map_err(|error| RuleError::internal(format!("invalid AutoChess run: {error}")))
            })
            .transpose()
    }

    fn save(&self, state: &mut PlayerState) -> RuleResult {
        let value = serde_json::to_value(self)?;
        state.set_value(&Self::path(&self.activity_id), value)?;
        Ok(())
    }

    fn season<'a>(&self, data: &'a AutoChessData) -> RuleResult<&'a Value> {
        RuleError::reject_if(
            self.content_hash != data.content_hash,
            "卫戍协议模拟所需内容版本不可用",
        )?;
        data.season(&self.activity_id, &self.version_id)
            .or_internal("missing AutoChess simulation season")
    }

    fn stale_lobby(&self, data: &AutoChessData, version: &str) -> bool {
        self.phase.is_lobby()
            && (self.content_hash != data.content_hash || self.version_id != version)
    }

    fn refresh_report_login(&mut self, state: &mut PlayerState) -> bool {
        if self.phase == Phase::Finished {
            return false;
        }
        let login_time = dtnext_rules_core::report::login_time_of(state);
        if self.login_time == Some(login_time) {
            return false;
        }
        self.login_time = Some(login_time);
        true
    }

    fn next_round(&mut self) -> RuleResult {
        self.pass_round = self.round;
        self.round = self
            .round
            .checked_add(1)
            .or_internal("AutoChess round overflow")?;
        Ok(())
    }

    fn record_boss_win(&mut self, hidden: bool) {
        self.pass_round = self.round;
        let id = &self.rounds[&self.round].boss_id;
        self.boss_record
            .push(json!({"bossId": id, "isHiddenBoss": hidden}));
    }

    fn charge_round(&mut self, charged: i64) {
        self.hp = remaining_life(self.hp, charged);
        if charged == 0 {
            self.unchanged_rounds = self.unchanged_rounds.saturating_add(1);
            self.damaged_rounds = 0;
        } else {
            self.damaged_rounds = self.damaged_rounds.saturating_add(1);
            self.unchanged_rounds = 0;
        }
    }
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].str_or_empty()
}

fn int(row: &Value, key: &str) -> i64 {
    row[key].i64_or_zero()
}

fn integer_arg<T: TryFrom<i64>>(args: &Value, key: &str, invalid: &str) -> RuleResult<T> {
    T::try_from(int(args, key)).ok().or_bad_request(invalid)
}

fn list_has(row: &Value, value: &str) -> bool {
    row.array_items().any(|item| item == value)
}

fn enum_is(package: &Package, row: &Value, kind: &str, name: &str) -> bool {
    package.enum_text(kind, row) == Some(name)
}

fn draw_weighted<'a, T>(
    rows: impl Iterator<Item = (T, &'a Value)>,
    rng: &mut StdRng,
    overflow: &str,
    empty: &str,
) -> RuleResult<T> {
    let mut total = 0_u64;
    let mut selected = None;
    for (item, row) in rows {
        let weight = int(row, "weight").max(0) as u64;
        if weight > 0 {
            total = total.checked_add(weight).or_internal(overflow)?;
            if rng.gen_range(0..total) < weight {
                selected = Some(item);
            }
        }
    }
    selected.or_internal(empty)
}

fn random_row<'a>(
    rows: impl Iterator<Item = &'a Value>,
    rng: &mut StdRng,
) -> RuleResult<&'a Value> {
    draw_weighted(
        rows.map(|row| (row, row)),
        rng,
        "AutoChess selection weight overflow",
        "empty AutoChess selection",
    )
}

fn rows<'a>(data: &'a Value, key: &str) -> RuleResult<&'a serde_json::Map<String, Value>> {
    data.field_object(key)
        .ok_or_else(|| RuleError::internal(format!("missing AutoChess {key}")))
}

fn enter_seconds(package: &Package, data: &AutoChessData, step: &str) -> RuleResult<i64> {
    data.shared["enterStepList"]
        .array_items()
        .find(|row| {
            enum_is(
                package,
                &row["stepType"],
                "enum__Torappu_AutoChessPrepareStepType",
                step,
            )
        })
        .and_then(|row| row["time"].as_i64())
        .filter(|&time| time > 0)
        .ok_or_else(|| RuleError::internal(format!("missing AutoChess time for {step}")))
}

fn empty_team() -> Value {
    json!({"teamId": "", "serverAddress": "", "serverToken": ""})
}

pub(super) fn has_run(state: &mut PlayerState, activity: &str) -> bool {
    state.contains(&Run::path(activity))
}

pub(super) fn solo_blocks_invite(
    state: &mut PlayerState,
    data: &AutoChessData,
    activity: &str,
    now: i64,
) -> RuleResult<bool> {
    let (_, version) = some_or!(
        data.active_version(now).filter(|(id, _)| *id == activity),
        return Ok(true)
    );
    Ok(Run::read(state, activity)?.is_some_and(|run| !run.stale_lobby(data, version)))
}

fn empty_battle(activity: &str) -> Value {
    if super::data::is_legacy_activity(activity) {
        return Value::Null;
    }
    json!({"modeId": "", "gameId": "", "status": 0, "curRound": 0})
}

fn clear_team(state: &mut PlayerState, activity: &str) -> RuleResult {
    season::set_team(state, activity, empty_team())
}

#[derive(Clone, Copy)]
struct RunTime {
    business: i64,
    phase: i64,
}

impl RunTime {
    fn socket(args: &Value, phase: i64) -> Self {
        Self {
            business: args["businessNow"].as_i64().unwrap_or(phase),
            phase,
        }
    }

    fn http(args: &Value, business: i64) -> Self {
        Self {
            business,
            phase: args["phaseNow"].as_i64().unwrap_or(business),
        }
    }
}

fn finish(run: &mut Run, time: RunTime, code: i64) {
    run.end_ts = time.business;
    run.phase_end_ts = Some(time.phase);
    run.deadline = 0;
    run.phase = Phase::Finished;
    run.game_code = code;
    run.paused_preparation_phase = None;
    run.solo_battle_start = None;
}

fn tick(
    run: &mut Run,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    time: RunTime,
) -> RuleResult {
    let now = time.phase;
    if expire_reconnect(run, time) {
        return Ok(());
    }
    if run.deadline == 0 || now < run.deadline {
        return Ok(());
    }
    match run.phase {
        Phase::Briefing => {
            run.phase = Phase::Strategy;
            run.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
        }
        Phase::Strategy => choose_strategy(run, package, data, season, "", now)?,
        Phase::Diy => select_diy(run, season, &json!([]))?,
        Phase::SpecialPreparation => complete_special(run, data, season, None, now)?,
        Phase::Preparation => begin_battle(run, season, now)?,
        _ => {}
    }
    Ok(())
}

fn run_for_ticket(state: &mut PlayerState, args: &Value) -> RuleResult<(Run, bool)> {
    let server_id = text(args, "serverId");
    let server_token = text(args, "serverToken");
    RuleError::reject_if(
        server_id.is_empty() || server_token.is_empty(),
        "卫戍协议票据无效",
    )?;
    for activity in state.object_keys(&ROOT).unwrap_or_default() {
        let run = some_or!(Run::read(state, &activity)?, continue);
        let team = run.team_id == server_id && run.team_token == server_token;
        let battle = run.scene_id == server_id && run.scene_token == server_token;
        if team || battle {
            return Ok((run, team));
        }
    }
    Err(RuleError::bad_request("卫戍协议票据无效"))
}

pub fn socket_activity(state: &mut PlayerState, args: &Value) -> RuleResult<String> {
    Ok(run_for_ticket(state, args)?.0.activity_id)
}

fn expire_reconnect(run: &mut Run, time: RunTime) -> bool {
    if run.phase == Phase::Paused
        && run
            .legacy_reconnect_until
            .is_some_and(|end| time.phase >= end)
    {
        finish(run, time, 1);
        return true;
    }
    false
}

pub(super) fn sync_run(
    state: &mut PlayerState,
    data: &AutoChessData,
    activity: &str,
    version: &str,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let mut run = some_or!(
        Run::read(state, activity)?,
        return Ok(empty_battle(activity))
    );
    if expire_reconnect(&mut run, RunTime::http(args, now)) {
        run.save(state)?;
    } else if run.phase != Phase::Finished && args.get("serverAddress").is_some() {
        // 地址随本次监听变化。无监听或原资源不可用时只隐藏入口，不能改写在途局。
        let address = text(args, "serverAddress");
        if address.is_empty() || run.stale_lobby(data, version) || run.season(data).is_err() {
            clear_team(state, activity)?;
        } else {
            if run.address != address {
                run.address = address.to_owned();
                run.save(state)?;
            }
            season::set_team(state, activity, run.team_info())?;
        }
    }
    Ok(if run.phase.is_lobby() {
        empty_battle(activity)
    } else {
        run.battle_info()
    })
}
