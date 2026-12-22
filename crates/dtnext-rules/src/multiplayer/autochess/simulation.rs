use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use dtnext_rules_core::character::record_profession;
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use super::{
    boss::{BossSimulation, StepAction},
    data::REGULATION_EXPANSION_ID,
    economy::{normal_id, BondStatus, CharacterMerge, Economy, SOLO_BOSS_MOVE_OFFSET},
    equipment_stock::EquipmentStock,
    effects::{mystery_customer, BondLayerChange, EffectContext, EffectState, MysteryCustomer},
    season,
    special_preparation::{BountyEffect, SpecialPreparation},
    AutoChessData,
};

#[path = "opening_bonds.rs"]
mod opening_bonds;

#[path = "settlement.rs"]
mod settlement;

#[path = "cooperative.rs"]
pub mod cooperative;

#[path = "solo_coin_preview.rs"]
pub mod solo_coin_preview;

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
        bounties.iter().find(|row| {
            row.effect_instance_id == self.effect_instance_id
                && row.active(self.round)
                && row.effect.enemy_id == self.enemy_key
        }).map(|row| &row.effect)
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
        &'a mut self, data: &'a AutoChessData, season: &'a Value,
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
            start.bond_peaks.get_or_insert_with(|| self.economy.bond_peaks.clone());
        }
        self.economy.record_bond_peaks();
    }

    // 只比较持久化的玩家可见状态。战斗从回合边界恢复，无法据此证明原生客户端已重启。
    fn resume_fingerprint(&self) -> RuleResult<String> {
        let e = &self.economy;
        let identity = (&self.activity_id, &self.version_id, &self.content_hash, &self.mode_id, self.start_ts);
        let board = (&e.characters, &e.equipment, &e.positions, &e.bonds);
        let shop = (e.coin, e.shop_level, e.refresh_seq, &e.goods, &e.special_goods);
        let bytes = serde_json::to_vec(&(identity, self.round, self.hp, &self.band_id, &self.diy, board, shop))?;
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
        if self.is_regulation()
            && self.content_hash == data.content_hash
        {
            if let Some(squad) = self.squad.as_object_mut() {
                if let Some(entries) = season["diyChessDict"].as_object() {
                    for chess_id in entries.keys() {
                        let Some(slot) = squad.get_mut(chess_id) else { continue };
                        if let Some(bond) = opening_bonds::owned_diy_bond(package, &data.shared, season, chess_id, slot) {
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
        RuleError::reject_if(self.content_hash != data.content_hash, "卫戍协议模拟所需内容版本不可用")?;
        data.season(&self.activity_id, &self.version_id).or_internal("missing AutoChess simulation season")
    }

    fn stale_lobby(&self, data: &AutoChessData, version: &str) -> bool {
        self.phase.is_lobby() && (self.content_hash != data.content_hash || self.version_id != version)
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

    fn team_info(&self) -> Value {
        json!({"teamId": self.team_id, "serverAddress": self.address, "serverToken": self.team_token})
    }

    fn scene_info(&self) -> Value {
        json!({"sceneId": self.scene_id, "address": self.address, "token": self.scene_token})
    }

    fn battle_info(&self) -> Value {
        if super::data::is_legacy_activity(&self.activity_id) {
            let finished = self.phase == Phase::Finished;
            return json!({
                "sceneId": self.scene_id,
                "address": if finished { "" } else { self.address.as_str() },
                "token": if finished { "" } else { self.scene_token.as_str() },
                "modeId": self.mode_id, "endTime": self.legacy_reconnect_until.unwrap_or(0),
                "curRound": self.round,
            });
        }
        json!({
            "modeId": self.mode_id, "gameId": self.scene_id, "curRound": self.round,
            "status": if self.phase == Phase::Finished { 2 } else { 1 },
        })
    }

    fn next_round(&mut self) -> RuleResult {
        self.pass_round = self.round;
        self.round = self.round.checked_add(1).or_internal("AutoChess round overflow")?;
        Ok(())
    }

    fn record_boss_win(&mut self, hidden: bool) {
        self.pass_round = self.round;
        let id = &self.rounds[&self.round].boss_id;
        self.boss_record.push(json!({"bossId": id, "isHiddenBoss": hidden}));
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

    fn view(&self, team: bool, data: &AutoChessData) -> Value {
        self.view_with_solo_enemy_rounds(team, data, &[])
    }

    fn view_with_solo_enemy_rounds(&self, team: bool, data: &AutoChessData, enemy_rounds: &[Vec<String>]) -> Value {
        let current = self.rounds.get(&self.round);
        let scene = if team && !self.phase.is_lobby() && self.phase != Phase::Finished {
            self.scene_info()
        } else {
            json!({})
        };
        let season = data.season(&self.activity_id, &self.version_id);
        let boss_hp = current.zip(season).map_or(0, |(row, season)| row.health(season, &self.mode_id));
        let hidden_boss = self
            .rounds
            .values()
            .filter(|row| !row.boss_id.is_empty())
            .nth(1)
            .map_or("", |row| row.boss_id.as_str());
        let promotion_progress = season.filter(|_| !data.is_legacy()).and_then(|season| {
            let skill_id = self.effects.directive_id(season, &self.band_id, self.round, &self.economy);
            let info = season["effectInfoDataDict"].get(skill_id)?;
            let tag = info["showTag"].as_str()?;
            // PC value/target passive counters are separate from active directive
            // uses. Only project the promotion mechanic we can derive from play.
            if tag != "value_target" {
                return None;
            }
            let band = self.effects.directive_band(season, &self.band_id);
            let (limit, _) = super::effects::round_promotion_bonus(season, band).ok()??;
            let [used, limit] = self.economy.promotion_progress(limit)?;
            Some(json!({"tag":tag, "used":used, "limit":limit}))
        });
        let mut view = json!({
            "phase": self.phase, "uid": self.uid, "profile": self.profile,
            "bannedBonds": season.and_then(|season| season["modeDataDict"][&self.mode_id].get("inactiveBondIdList")),
            "modeId": self.mode_id, "versionId": self.version_id, "stageId": self.stage_id,
            "stageSeed": self.stage_seed, "skinId": self.skin_id,
            "sceneId": self.scene_id, "scene": scene, "bossId": self.boss_id,
            "enemyTypes": self.enemy_types, "bandId": self.band_id, "round": self.round,
            "passRound": self.pass_round, "gameCode": self.game_code, "hp": self.hp,
            "bossHp": boss_hp, "hiddenBossId": hidden_boss, "deadline": self.deadline,
            "startTs": self.start_ts, "endTs": self.end_ts,
            "modeRange": self.mode_range, "matchFlag": self.match_flag,
            "current": current, "squad": self.squad, "diy": self.diy, "economy": self.economy,
            "bossRecord": self.boss_record, "enemyPlan": self.enemy_plan,
            "specialPreparation": self.special_preparation,
            "bounties": self.bounties.iter().filter(|bounty| bounty.active(self.round)).map(|row| json!({
                "effectInstanceId":row.effect_instance_id,"enemyId":row.effect.enemy_id,
                "count":row.effect.count,"coin":row.effect.coin,"fixedPosition":row.fixed_position.unwrap_or(-1)
            })).collect::<Vec<_>>(),
            "playerSkill": season.map(|season| self.effects.skill_status(season, &self.band_id, &self.mode_id, self.round, &self.economy)),
            "skillBondMaxAdd": self.effects.skill_bond_max_add(),
            "battleSpecialEffects": self.effects.battle_skill_effects(),
            "roundCoinCost": self.effects.round_coin_cost(),
            "boss": self.boss.as_ref().map(|boss| json!({
                "history": boss.history, "lastSavedStep": boss.last_saved_step(),
            })),
            "maxDeployment": season.map_or(0, |row| self.economy.max_deployment(row)),
        });
        if !team && self.phase == Phase::Battle && self.boss.is_some()
            && self.mode_id.starts_with("mode_single_")
            && self.is_regulation()
        {
            if let Some(end) = boss_force_end_ts(data, &self.mode_id, self.round, self.deadline) {
                view["bossForceEndTs"] = json!(end);
            }
        }
        if let Some(season) = season.filter(|_| !data.is_legacy()) {
            let progress = self.effects.round_refresh_garrison_progress(season, &self.economy);
            if !progress.is_empty() {
                view["roundRefreshGarrisonProgress"] = json!(progress);
            }
        }
        if let Some(progress) = promotion_progress {
            view["effectProgress"] = progress;
        }
        view["streak"] = json!(self.unchanged_rounds);
        view["hpNotChangedStreak"] = json!(self.unchanged_rounds);
        view["hpChangedStreak"] = json!(self.damaged_rounds);
        view["bossDamage"] = json!(self.boss.as_ref().map_or(0, |b| b.initial_hp.saturating_sub(b.hp).max(0)));
        if let (Some(draft), Some(season)) = (&self.opening_bonds, season) {
            let mode = &season["modeDataDict"][&self.mode_id];
            view["currentOptionId"] = json!(draft.selected);
            view["bannedBonds"] = json!(draft.selected_bans(mode));
        }
        view["contentHash"] = json!(self.content_hash);
        let mut global_effects = self.effects.global_battle_effects();
        if let Some(rounds) = enemy_rounds.get(..usize::from(self.round)) {
            global_effects.extend(rounds.iter().flatten().map(String::as_str));
        }
        if !global_effects.is_empty() || !self.effects.battle_tactics.is_empty() {
            view["globalBattleEffects"] = json!(global_effects);
        }
        if self.phase == Phase::Preparation {
            if let Some(choice) = self.effects.directive_choice() {
                view["selfChoice"] = json!(choice);
            }
        }
        view
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SoloEnemySchedule {
    activity_id: String,
    version_id: String,
    mode_id: String,
    source: String,
    round_additions: Vec<Vec<String>>,
    #[serde(skip)]
    validated: OnceLock<RuleResult>,
}

#[derive(Deserialize)]
struct SoloEnemySchedules(BTreeMap<String, Vec<SoloEnemySchedule>>);

#[derive(Clone, Copy)]
struct SoloPolicyScope<'a> {
    content_hash: &'a str,
    activity_id: &'a str,
    version_id: &'a str,
    mode_id: &'a str,
}

impl<'a> From<&'a Run> for SoloPolicyScope<'a> {
    fn from(run: &'a Run) -> Self {
        Self {
            content_hash: &run.content_hash,
            activity_id: &run.activity_id,
            version_id: &run.version_id,
            mode_id: &run.mode_id,
        }
    }
}

impl SoloEnemySchedules {
    fn load(package: &Package) -> RuleResult<Option<Arc<Self>>> {
        package.cached_projection(|| {
            package.rule_data("stronghold-solo-enemy-effects").map(|bytes| {
                dtnext_json::from_slice::<Self>(bytes).map(Arc::new)
                    .map_err(|err| RuleError::internal(format!("卫戍协议单人敌方强化配置无效：{err}")))
            }).transpose()
        }).as_ref().clone()
    }

    fn for_solo_run(package: &Package, season: &Value, run: &Run) -> RuleResult<Option<Arc<Self>>> {
        if !run.is_regulation() || run.phase == Phase::Finished {
            return Ok(None);
        }
        Self::for_solo_mode(package, season, run.into())
    }

    fn for_solo_mode(
        package: &Package, season: &Value, scope: SoloPolicyScope<'_>,
    ) -> RuleResult<Option<Arc<Self>>> {
        let mode = &season["modeDataDict"][scope.mode_id];
        let Some(level) = season::regulation_solo_level(package, scope.mode_id, mode) else {
            return Ok(None);
        };
        let difficulty = mode["difficultyDesc"].as_str();
        let requires_effects = match difficulty {
            Some("0") if level == 1 => false,
            Some(text) if level > 1
                && text.strip_prefix('+').filter(|delta| !delta.starts_with('0') && delta.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|delta| delta.parse::<u8>().ok()) == Some(level - 1) => true,
            _ => return Err(RuleError::internal("卫戍协议单人强化档位配置无效")),
        };
        let schedules = Self::load(package)?;
        let rounds = schedules.as_deref().map(|rows| rows.for_mode(scope, season)).transpose()?.flatten();
        RuleError::reject_if(
            requires_effects && rounds.is_none_or(|rounds| rounds.iter().all(Vec::is_empty)),
            "当前内容包缺少该档位的逐回合敌方强化配置，无法开始或继续卫戍协议",
        )?;
        Ok(schedules)
    }

    fn for_run(&self, run: &Run, season: &Value) -> RuleResult<Option<&[Vec<String>]>> {
        self.for_mode(run.into(), season)
    }

    fn for_mode(&self, scope: SoloPolicyScope<'_>, season: &Value) -> RuleResult<Option<&[Vec<String>]>> {
        let mut matching = self.0.get(scope.content_hash).into_iter().flatten().filter(|s| {
            s.activity_id == scope.activity_id && s.version_id == scope.version_id && s.mode_id == scope.mode_id
        });
        let Some(schedule) = matching.next() else { return Ok(None) };
        RuleError::internal_if(matching.next().is_some(), "duplicate Stronghold solo enemy schedule")?;
        let additions = &schedule.round_additions;
        schedule.validated.get_or_init(|| {
            let levels = season["battleDataDict"][scope.mode_id].as_object();
            RuleError::internal_if(
                schedule.source.trim().is_empty() || additions.is_empty()
                    || !levels.is_some_and(|levels| levels.len() == additions.len()
                        && (1..=additions.len()).all(|round| levels.contains_key(&round.to_string())))
                    || additions.iter().flatten().any(|id| {
                        season["effectInfoDataDict"][id]["effectId"].as_str() != Some(id.as_str())
                            || !season["effectBuffInfoDataDict"][id].as_array().is_some_and(|rows| !rows.is_empty())
                    }),
                "invalid Stronghold solo enemy schedule for the selected package and mode",
            )
        }).as_ref().map_err(Clone::clone)?;
        // Deliver the native effect IDs, not recomputed multipliers: each has its own exclusions.
        Ok(Some(additions))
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

fn random_row<'a>(rows: impl Iterator<Item = &'a Value>, rng: &mut StdRng) -> RuleResult<&'a Value> {
    draw_weighted(rows.map(|row| (row, row)), rng,
        "AutoChess selection weight overflow", "empty AutoChess selection")
}

fn rows<'a>(data: &'a Value, key: &str) -> RuleResult<&'a serde_json::Map<String, Value>> {
    data.field_object(key)
        .ok_or_else(|| RuleError::internal(format!("missing AutoChess {key}")))
}

fn enter_seconds(package: &Package, data: &AutoChessData, step: &str) -> RuleResult<i64> {
    data.shared["enterStepList"].array_items()
        .find(|row| enum_is(package, &row["stepType"], "enum__Torappu_AutoChessPrepareStepType", step))
        .and_then(|row| row["time"].as_i64())
        .filter(|&time| time > 0)
        .ok_or_else(|| RuleError::internal(format!("missing AutoChess time for {step}")))
}

fn schedule(
    data: &AutoChessData,
    season: &Value,
    mode: &str,
    rng: &mut StdRng,
) -> RuleResult<(String, String, BTreeMap<u8, Round>)> {
    let stages = rows(season, "stageDatasDict")?.values().filter(|row| list_has(&row["mode"], mode));
    let stage = random_row(stages, rng)?;
    let levels = rows(&season["battleDataDict"], mode)?;
    let turns = rows(&data.shared["turnInfoDataDict"], mode)?;
    let bosses = rows(season, "bossInfoDict")?;
    let mut schedule = BTreeMap::new();
    let mut boss_id = String::new();
    for round in 1..=u8::MAX {
        let key = round.to_string();
        let levels = some_or!(levels.get(&key).and_then(Value::as_array), break);
        let turn = turns.get(&key).or_internal("missing AutoChess round timing")?;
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
        RuleError::internal_if(level_id.is_empty() || int(turn, "normalPhaseTime") <= 0, "invalid AutoChess round data")?;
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
    RuleError::internal_if(schedule.is_empty() || boss_id.is_empty(), "invalid AutoChess simulation schedule")?;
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SoloReloadPolicy {
    // The package's named version resolves the scope; this is a duration, not an epoch.
    reload_seconds: std::num::NonZeroU32,
    source: String,
}

fn regulation_solo_reload_seconds(package: &Package, version: &str) -> RuleResult<i64> {
    let policies = package.cached_projection(|| {
        let bytes = package.rule_data("stronghold-solo-reload")
            .or_bad_request("当前内容包缺少卫戍协议单人重载间隔配置")?;
        dtnext_json::from_slice::<BTreeMap<String, SoloReloadPolicy>>(bytes)
            .map_err(|err| RuleError::internal(format!("invalid Stronghold solo reload rule: {err}")))
    });
    let policy = policies.as_ref().as_ref().map_err(Clone::clone)?
        .get(version)
        .filter(|policy| !policy.source.trim().is_empty())
        .or_internal("missing audited Stronghold solo reload rule")?;
    Ok(i64::from(policy.reload_seconds.get()))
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
    if let Some(mut run) = Run::read(state, activity)?.filter(|run| !run.stale_lobby(data, version)) {
        if run.phase.is_lobby() && run.mode_id == mode {
            validate_solo_run_rules(package, run.season(data)?, &run)?;
            if run.address != address {
                run.address = address.to_owned();
                season::set_team(state, activity, run.team_info())?;
                run.save(state)?;
            }
            return Ok(json!({"result": 0, "team": run.team_info()}));
        }
        return Ok(json!({"result": 1, "team": empty_team()}));
    }
    let season = data.season(activity, version).or_internal("missing AutoChess season")?;
    let config = rows(season, "modeDataDict")?.get(mode).or_bad_request("无效的卫戍协议模式")?;
    let modes = state
        .get(&season::state_path(activity, &["mode", mode]))
        .unwrap_or_default();
    if !season::mode_open(data, config, &modes, now) || modes["unlock"] != true {
        return Ok(json!({"result": 2, "team": empty_team()}));
    }
    if !enum_is(
        package,
        &config["modeType"],
        super::data::MODE_TYPE_ENUM,
        "SINGLE",
    ) {
        return Ok(json!({"result": 3, "team": empty_team()}));
    }
    let mode_range = int(args, "matchOpt");
    RuleError::reject_if(!(0..=1).contains(&mode_range) || address.is_empty(), "卫戍协议队伍配置无效")?;
    let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
    let protect = super::data::is_regulation_version(version)
        .then(|| season::state_path(activity, &["protectTs"]));
    if protect.as_ref().is_some_and(|path| state.get_i64(path).unwrap_or(0) > phase_now) {
        // AutoChessServiceCommonResultType::TOO_FAST; the client displays protectTs.
        return Ok(json!({"result": 1, "team": empty_team()}));
    }
    let mut run = compose_run(
        state, package, data, uid, now, activity, version, season, config, args, identity, false,
    )?;
    validate_solo_run_rules(package, season, &run)?;
    // 仅新房间按当前包计算截止时间，重载须保留原有绝对时间。
    let protect = protect.map(|path| -> RuleResult<_> {
        let seconds = regulation_solo_reload_seconds(package, version)?;
        let deadline = phase_now.checked_add(seconds)
            .or_internal("Stronghold solo reload deadline overflow")?;
        Ok((path, deadline))
    }).transpose()?;
    // 规程单人需在首次下发情报时才开始选择计时，不能把进房等待算进盟约选择。
    if run.opening_bonds.is_some() {
        run.deadline = 0;
    }
    season::set_team(state, activity, run.team_info())?;
    run.save(state)?;
    if let Some((path, deadline)) = protect {
        state.set_value(&path, json!(deadline))?;
    }
    Ok(json!({"result": 0, "team": run.team_info()}))
}

fn regulation_opening_bonds(
    package: &Package,
    data: &AutoChessData,
    version: &str,
    season: &Value,
    config: &Value,
    stage_seed: i32,
) -> Option<opening_bonds::Draft> {
    if !super::data::is_regulation_version(version)
        || !enum_is(package, &config["modeType"], super::data::MODE_TYPE_ENUM, "SINGLE")
    {
        return None;
    }
    opening_bonds::Draft::draw(&data.shared, season, config, stage_seed as u32 as u64)
}

fn compose_run(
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
    let count_key = if cooperative { "specialEnemyNum" } else { "specialEnemyNumSingle" };
    let enemy_count = int(&data.shared["constData"], count_key);
    RuleError::internal_if(!(0..=8).contains(&enemy_count), "invalid AutoChess enemy type count")?;
    let types = rows(&data.shared, "enemyTypeDatas")?;
    let random_types = rows(season, "specialEnemyRandomTypeDict")?;
    for _ in 0..enemy_count {
        let candidates = random_types.iter().filter(|(id, _)| {
            !enemy_types.contains(id) && !types.get(*id).is_some_and(|row| row["involveRandom"] == false)
        });
        let id = draw_weighted(candidates, &mut rng,
            "AutoChess enemy weight overflow", "missing AutoChess random enemy type")?;
        enemy_types.push(id.clone());
    }
    let mut squad = state
        .get(&season::state_path(activity, &["chessSquad"])).or_internal("missing AutoChess squad")?;
    let squad_slots = squad.as_object_mut().or_internal("invalid AutoChess squad")?;
    if data.is_legacy() {
        squad_slots.retain(|_, slot| !text(slot, "charId").is_empty());
    }
    for (id, slot) in squad_slots {
        slot["bonds"] = season["charChessDataDict"][id]["bondIds"].clone();
    }
    let skin_id = state.get_str(&["autochessPerm", "skinSelect"]).unwrap_or_default();
    let phase_now = args["phaseNow"].as_i64().unwrap_or(now).max(now);
    let deadline = phase_now.saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
    let stage_seed = rng.gen();
    let available_bands = (data.is_legacy() || super::data::is_regulation_version(version)).then(|| {
        let bands = if data.is_legacy() {
            state.get(&season::state_path(activity, &["band"]))
        } else {
            state.get(&["autochessPerm", "band"])
        };
        bands.unwrap_or_default().object_entries().filter(|(_, row)| {
            if data.is_legacy() { row["state"] == 1 } else { row.i64_or_zero() > 0 }
        }).map(|(id, _)| id.clone()).collect()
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
        profile: crate::social_profile::social_profile(state, uid),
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
        economy: Economy::new(rng.gen(), cooperative || super::data::is_regulation_version(version)),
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
            super::hidden_boss::HiddenBossGate::historical(activity)
        } else {
            data.hidden_boss_gate
        },
    })
}

fn empty_team() -> Value {
    json!({"teamId": "", "serverAddress": "", "serverToken": ""})
}

pub(super) fn has_run(state: &mut PlayerState, activity: &str) -> bool {
    state.contains(&Run::path(activity))
}

pub(super) fn solo_blocks_invite(
    state: &mut PlayerState, data: &AutoChessData, activity: &str, now: i64,
) -> RuleResult<bool> {
    let (_, version) = some_or!(data.active_version(now).filter(|(id, _)| *id == activity), return Ok(true));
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
        Self { business: args["businessNow"].as_i64().unwrap_or(phase), phase }
    }

    fn http(args: &Value, business: i64) -> Self {
        Self { business, phase: args["phaseNow"].as_i64().unwrap_or(business) }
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

// 规程「战前选择」超时随机分配。按稳定顺序使用本局已保存的种子，重连不重抽。
fn timeout_strategy<'a>(
    run: &Run,
    seat: usize,
    candidates: impl Iterator<Item = (&'a String, &'a Value)>,
) -> Option<(&'a String, &'a Value)> {
    let mut candidates: Vec<_> = candidates.collect();
    candidates.sort_unstable_by_key(|(id, row)| (int(row, "sortId"), id.as_str()));
    if candidates.is_empty() {
        return None;
    }
    let index = if run.is_regulation() {
        let seed = (u64::from(run.stage_seed as u32) << 32) | seat as u64;
        StdRng::seed_from_u64(seed).gen_range(0..candidates.len())
    } else {
        0
    };
    Some(candidates[index])
}

fn choose_strategy(
    run: &mut Run,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    band: &str,
    now: i64,
) -> RuleResult {
    let choices = rows(season, "bandDataListDict")?;
    let banned = run.opening_bonds.as_ref().map(|draft| draft.selected_bans(&season["modeDataDict"][&run.mode_id]));
    let allowed = |id: &str, row: &Value| {
        band_allowed(run, id, row) && !banned.as_ref().is_some_and(|bans| {
            row["relateBondList"].as_array().is_some_and(|ids| {
                !ids.is_empty() && ids.iter().all(|id| id.as_str().is_some_and(|id| bans.contains(id)))
            })
        })
    };
    let selected = if band.is_empty() {
        timeout_strategy(run, 0, choices.iter().filter(|(id, row)| allowed(id, row)))
    } else {
        choices.get_key_value(band).filter(|(id, row)| allowed(id, row))
    }
    .or_bad_request("卫戍协议策略不可用")?;
    run.band_id = selected.0.clone();
    if let Some(draft) = &mut run.opening_bonds {
        let mode = &season["modeDataDict"][&run.mode_id];
        draft.lock_options(package, &data.shared, season, mode, &run.squad);
        let bans = draft.selected_bans(mode);
        if let Some(squad) = run.squad.as_object_mut() {
            squad.retain(|id, slot| !opening_bonds::slot_excluded(package, &data.shared, season, id, slot, &bans));
        }
        run.economy.set_opening_bans(bans);
    }
    super::chess_pool::add_strategy_reward_slots(package, data, season, &run.band_id, &mut run.squad)?;
    run.hp = int(selected.1, "totalHp");
    if data.is_legacy() {
        run.phase = Phase::Loading;
        run.deadline = 0;
    } else {
        run.phase = Phase::Diy;
        run.deadline = now.saturating_add(enter_seconds(package, data, "CUSTOM_CHECK")?);
    }
    Ok(())
}

fn band_allowed(run: &Run, id: &str, row: &Value) -> bool {
    !list_has(&row["inactiveModeIdList"], &run.mode_id)
        && int(row, "totalHp") > 0
        && run.available_bands.as_ref().is_none_or(|bands| bands.contains(id))
}

fn select_diy(run: &mut Run, season: &Value, ids: &Value) -> RuleResult {
    let ids = ids.as_array().filter(|ids| ids.len() <= 4).or_bad_request("无效的卫戍协议自选编队")?;
    let squad = run
        .squad
        .as_object().or_internal("invalid AutoChess squad")?;
    let options = rows(season, "diyChessDict")?;
    let chess = rows(season, "charChessDataDict")?;
    let mut selected = BTreeSet::new();
    let mut tier_counts = BTreeMap::<i64, i64>::new();
    for id in ids {
        let id = id
            .as_i64()
            .and_then(|id| i16::try_from(id).ok())
            .filter(|id| selected.insert(*id)).or_bad_request("无效或重复的卫戍协议自选干员")?;
        let tier = options
            .keys()
            .find(|key| {
                squad.contains_key(key.as_str())
                    && chess
                        .get(key.as_str())
                        .is_some_and(|row| int(row, "identifier") == i64::from(id))
            })
            .and_then(|key| season["charShopChessDatas"].get(key))
            .and_then(|row| row["chessLevel"].as_i64()).or_bad_request("卫戍协议自选干员未配置")?;
        let count = tier_counts.entry(tier).or_default();
        let limit = int(
            &season["constData"]["diyCharLimitForLevels"],
            &tier.to_string(),
        );
        RuleError::reject_if(*count >= limit, "该调度阶段自选干员已达上限")?;
        *count += 1;
    }
    run.diy = selected.into_iter().collect();
    run.squad
        .as_object_mut()
        .expect("validated squad")
        .retain(|key, _| {
            !options.contains_key(key)
                || chess
                    .get(key)
                    .and_then(|row| row["identifier"].as_i64())
                    .and_then(|id| i16::try_from(id).ok())
                    .is_some_and(|id| run.diy.contains(&id))
        });
    run.phase = Phase::Loading;
    run.deadline = 0;
    Ok(())
}

fn begin_round(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    now: i64,
) -> RuleResult {
    prepare_round_economy(run, data, season)?;
    let special = round_special(run, data, season, std::iter::once(&*run), now)?;
    enter_preparation(run, special, now);
    Ok(())
}

fn prepare_round_economy(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
) -> RuleResult {
    let round = run
        .rounds
        .get(&run.round).or_internal("missing AutoChess round")?;
    run.solo_battle_start = None;
    // The pinned content has round timings and strategy effects but no ordinary income table.
    let base_income = (3 + i32::from(run.round)).min(12);
    let income = run
        .effects
        .begin_round(season, &run.band_id, run.round, base_income)?;
    let boss = !round.boss_id.is_empty();
    set_round_board(run, boss, data.is_legacy());
    run.economy
        .begin_round(data, season, run.effects.directive_band(season, &run.band_id),
            &run.mode_id, &run.squad, run.round, income)?;
    let (context, effects, economy) = run.effect_parts(data, season);
    effects.grant_preparation_rewards(context, economy)
}

fn set_round_board(run: &mut Run, boss: bool, legacy: bool) -> bool {
    let changed = if boss {
        run.economy.use_solo_boss_board(legacy)
    } else {
        run.economy.use_solo_normal_board(legacy)
    };
    if legacy || !changed {
        return changed;
    }
    let cells = &run.economy.board_cells.battlefield;
    let offset = if boss { SOLO_BOSS_MOVE_OFFSET } else { -SOLO_BOSS_MOVE_OFFSET };
    let mut occupied = BTreeSet::new();
    let mut unmatched = Vec::new();
    for bounty in run.bounties.iter_mut().filter(|b| !b.removed) {
        let Some(position) = &mut bounty.fixed_position else { continue };
        if !cells.contains(position) {
            let target = position.saturating_add(offset);
            if !cells.contains(&target) {
                unmatched.push((position, target));
                continue;
            }
            *position = target;
        }
        occupied.insert(*position);
    }
    // 领袖专属格没有普通盘对应格，先保留其他宝藏的原位，再就近放置。
    for (position, target) in unmatched {
        let distance = |cell: i32| {
            (cell >> 16).abs_diff(target >> 16) + (cell & 0xffff).abs_diff(target & 0xffff)
        };
        if let Some(cell) = cells.iter().copied()
            .min_by_key(|&cell| (occupied.contains(&cell), distance(cell), cell))
        {
            *position = cell;
            occupied.insert(cell);
        }
    }
    changed
}

fn round_special<'a>(
    run: &Run,
    data: &AutoChessData,
    season: &Value,
    participants: impl Iterator<Item = &'a Run>,
    now: i64,
) -> RuleResult<Option<SpecialPreparation>> {
    let context = EffectContext {
        data, season, mode_id: &run.mode_id, squad: &run.squad, band_id: &run.band_id, round: run.round,
    };
    let seed = (u64::from(run.stage_seed as u32) << 8) | u64::from(run.round);
    let regulation = run.is_regulation();
    SpecialPreparation::open(
        &context, regulation.then_some(&run.economy),
        participants.map(|seat| (&seat.economy, &seat.squad)), seed, now,
    )
}

fn enter_preparation(run: &mut Run, special: Option<SpecialPreparation>, now: i64) {
    run.special_preparation = special;
    let regulation = run.is_regulation();
    if let Some(special) = &mut run.special_preparation {
        // Like ordinary preparation, Regulation solo choices wait for the player.
        // The native timer hides both preparation phases in SINGLE mode.
        if regulation && run.mode_id.starts_with("mode_single_") {
            special.fin_ts = 0;
        }
        run.phase = Phase::SpecialPreparation;
        run.deadline = special.fin_ts;
    } else {
        run.phase = Phase::Preparation;
        run.deadline = preparation_deadline(run, now, run.rounds[&run.round].preparation_seconds);
    }
    run.purchases.clear();
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SoloCombatPolicy {
    ordinary_round_seconds: Box<[std::num::NonZeroU32]>,
    fast_ordinary_rounds: std::num::NonZeroU8,
    boss_normal_seconds: std::num::NonZeroU32,
    source: String,
}

// 规程序列 I 的战斗倒计时独立于 turnInfo.normalPhaseTime 的休整预算，战斗仍由客户端执行。
fn regulation_solo_combat_seconds(
    package: &Package,
    season: &Value,
    version: &str,
    mode: &str,
    round: u8,
    boss: bool,
) -> RuleResult<Option<i64>> {
    if !super::data::is_regulation_version(version) {
        return Ok(None);
    }
    let groups = &season["modeGroupDataDict"];
    let contains_mode = |group: &str| -> RuleResult<bool> {
        let ids = groups[group]["modeIds"]
            .as_array()
            .filter(|ids| {
                !ids.is_empty()
                    && ids.iter().all(|id| id.as_str().is_some_and(|id| !id.is_empty()))
            })
            .ok_or_else(|| {
                RuleError::internal(format!("missing or invalid AutoChess mode group {group}"))
            })?;
        Ok(ids.iter().any(|id| id.as_str() == Some(mode)))
    };
    let fast = contains_mode("GROUP_FAST")?;
    let graded = contains_mode("GROUP_SINGLE")?;
    if !fast && !graded {
        return Ok(None);
    }
    RuleError::internal_if(
        (fast && graded)
            || !enum_is(package, &season["modeDataDict"][mode]["modeType"],
                super::data::MODE_TYPE_ENUM, "SINGLE"),
        "invalid AutoChess solo combat mode membership",
    )?;
    combat_limit(package, version, fast, round, boss)
}

pub(super) fn solo_mode_has_rules(
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    activity: &str,
    version: &str,
    mode: &str,
) -> bool {
    let validate = || -> RuleResult {
        SoloEnemySchedules::for_solo_mode(package, season, SoloPolicyScope {
            content_hash: &data.content_hash, activity_id: activity, version_id: version, mode_id: mode,
        })?;
        regulation_solo_reload_seconds(package, version)?;
        let rounds = rows(&season["battleDataDict"], mode)?;
        let count = u8::try_from(rounds.len()).ok().filter(|&count| count > 0)
            .or_internal("missing AutoChess solo rounds")?;
        for round in 1..=count {
            let levels = rounds.get(&round.to_string()).and_then(Value::as_array)
                .filter(|levels| !levels.is_empty()).or_internal("missing AutoChess solo round")?;
            for level in levels {
                regulation_solo_combat_seconds(
                    package, season, version, mode, round, !text(level, "bossId").is_empty(),
                )?.or_internal("missing AutoChess solo combat limit")?;
            }
        }
        Ok(())
    };
    validate().is_ok()
}

fn validate_solo_run_rules(package: &Package, season: &Value, run: &Run) -> RuleResult {
    if !run.is_regulation() || run.phase == Phase::Finished {
        return Ok(());
    }
    SoloEnemySchedules::for_solo_run(package, season, run)?;
    for (&round, data) in &run.rounds {
        regulation_solo_combat_seconds(
            package, season, &run.version_id, &run.mode_id, round, !data.boss_id.is_empty(),
        )?;
    }
    Ok(())
}

fn combat_limit(package: &Package, version: &str, fast: bool, round: u8, boss: bool) -> RuleResult<Option<i64>> {
    let policies = package.cached_projection(|| {
        let bytes = package.rule_data("stronghold-solo-combat")
            .or_bad_request("当前内容包缺少卫戍协议单人作战时限配置")?;
        dtnext_json::from_slice::<BTreeMap<String, SoloCombatPolicy>>(bytes)
            .map_err(|err| RuleError::internal(format!("invalid Stronghold solo combat rule: {err}")))
    });
    let policy = policies.as_ref().as_ref().map_err(Clone::clone)?
        .get(version)
        .filter(|p| {
            !p.source.trim().is_empty()
                && usize::from(p.fast_ordinary_rounds.get()) <= p.ordinary_round_seconds.len()
                && p.ordinary_round_seconds.len() <= usize::from(u8::MAX)
        }).or_internal("missing or invalid audited Stronghold solo combat rule")?;
    if boss {
        return Ok(Some(i64::from(policy.boss_normal_seconds.get())));
    }
    let index = round.checked_sub(1).map(usize::from).or_internal("无效的卫戍协议单人回合")?;
    let limits = &policy.ordinary_round_seconds;
    let usable = if fast {
        &limits[..usize::from(policy.fast_ordinary_rounds.get())]
    } else {
        &limits[..]
    };
    usable.get(index).map(|seconds| Some(i64::from(seconds.get())))
        .or_internal("卫戍协议单人作战时限缺少本回合配置")
}

// PC 从协议截止时间减去扣血段以展示常规作战结束时间，该值不能作为模拟截止时间。
fn boss_force_end_ts(data: &AutoChessData, mode: &str, round: u8, normal_end: i64) -> Option<i64> {
    let decay_seconds = data.shared["turnInfoDataDict"][mode][round.to_string()]["bossTurnHpReduceTime"]
        .as_i64()
        .filter(|&seconds| seconds > 0)?;
    (normal_end > 0).then(|| normal_end.saturating_add(decay_seconds))
}

fn begin_battle(run: &mut Run, package: &Package, season: &Value, now: i64) -> RuleResult {
    end_preparation(run, season)?;
    let customer = mystery_customer(season, std::iter::once(run.effects.directive_band(season, &run.band_id)));
    apply_mystery_customer(run, customer)?;
    if run.is_regulation() {
        // 暂离后从休整效果结算完毕的状态重开作战。
        run.solo_battle_start = Some(SoloBattleStart {
            hp: run.hp,
            bonds: run.economy.bonds.clone(),
            bond_peaks: None,
        });
    }
    start_combat(run, package, season, now)
}

impl Round {
    fn health(&self, season: &Value, mode: &str) -> i64 {
        season["bossInfoDict"][&self.boss_id]["bloodDataDict"][mode].i64_or_zero()
    }

    fn boss_health(&self, season: &Value, mode: &str, missing: &str) -> RuleResult<i32> {
        i32::try_from(self.health(season, mode)).ok().filter(|hp| *hp > 0).or_internal(missing)
    }
}

fn start_combat(run: &mut Run, package: &Package, season: &Value, now: i64) -> RuleResult {
    let round = run.rounds.get_mut(&run.round).or_internal("missing AutoChess round")?;
    let combat_seconds = regulation_solo_combat_seconds(
        package, season, &run.version_id, &run.mode_id, run.round, !round.boss_id.is_empty(),
    )?;
    if !round.boss_id.is_empty() {
        if let Some(seconds) = combat_seconds {
            // The transport and the boss state must start overtime together.
            round.boss_reduce_seconds = seconds;
        }
    }
    run.boss = if round.boss_id.is_empty() {
        None
    } else {
        let hp = round.boss_health(season, &run.mode_id, "missing AutoChess boss health")?;
        let spawns = round_enemy_ranges(&run.enemy_plan, run.round)
            .flat_map(|(range, _)| range.map(|id| (id, super::boss::SOLO_GROUP))).collect();
        Some(BossSimulation::opening(hp, run.hp as i16, round.boss_reduce_seconds, spawns, None)?)
    };
    run.phase = Phase::Battle;
    // 到达常规阶段截止时间仍须等待客户端上报战斗结果。
    run.deadline = match combat_seconds {
        Some(seconds) => now.saturating_add(seconds),
        None if run.boss.is_none() => now.saturating_add(round.preparation_seconds),
        None => 0,
    };
    Ok(())
}

fn apply_mystery_customer(run: &mut Run, customer: Option<MysteryCustomer<'_>>) -> RuleResult {
    let Some(customer) = customer else { return Ok(()) };
    let round = run.round;
    if !run.rounds[&round].boss_id.is_empty()
        || run.enemy_plan.iter().any(|row| row.round == round && row.replaced_enemy_key.is_some())
    {
        return Ok(());
    }
    let waves = run.enemy_plan.iter().enumerate()
        .filter(|(_, row)| row.round == round && row.effect_instance_id == 0)
        .map(|(index, row)| (index, row.enemy_key.as_str()));
    let (replacements, coin) = customer.replacements(round, run.stage_seed, waves)?;
    for (index, enemy) in replacements {
        let effect = BountyEffect {
            effect_id: customer.effect_id.to_owned(),
            enemy_id: enemy.to_owned(),
            count: run.enemy_plan[index].count,
            coin,
            rounds: 1,
            reward_on_victory: false,
        };
        let effect_instance_id = add_bounty(run, effect, None);
        let row = &mut run.enemy_plan[index];
        row.replaced_enemy_key = Some(std::mem::replace(&mut row.enemy_key, enemy.to_owned()));
        row.effect_instance_id = effect_instance_id;
    }
    Ok(())
}

fn end_preparation(run: &mut Run, season: &Value) -> RuleResult {
    run.effects.end_preparation(
        season, &run.version_id, &run.band_id, &mut run.economy, run.round,
    )?;
    run.enemy_plan.retain(|spawn| {
        spawn.round != run.round || spawn.effect_instance_id == 0 || spawn.replaced_enemy_key.is_some()
    });
    for bounty in run
        .bounties
        .iter()
        .filter(|bounty| bounty.active(run.round))
    {
        if run.enemy_plan.iter().any(|spawn| {
            spawn.round == run.round && spawn.effect_instance_id == bounty.effect_instance_id
        }) {
            continue;
        }
        run.enemy_plan.push(EnemyPlan {
            enemy_type: 6,
            enemy_key: bounty.effect.enemy_id.clone(),
            replaced_enemy_key: None,
            count: bounty.effect.count,
            action_index: 0,
            round: run.round,
            effect_instance_id: bounty.effect_instance_id,
            fixed_position: bounty.fixed_position,
        });
    }
    run.economy.record_bond_peaks();
    run.economy.end_preparation();
    Ok(())
}

impl ActiveBounty {
    fn active(&self, round: u8) -> bool {
        !self.removed
            && round >= self.start_round
            && (self.fixed_position.is_some() || round - self.start_round < self.effect.rounds)
    }
}

fn add_bounty(run: &mut Run, effect: BountyEffect, fixed_position: Option<i32>) -> i32 {
    let effect_instance_id = 1 + run.bounties.len() as i32;
    run.bounties.push(ActiveBounty {
        start_round: run.round,
        effect_instance_id,
        effect,
        fixed_position,
        removed: false,
    });
    effect_instance_id
}

fn complete_special(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    slot: Option<u8>,
    now: i64,
) -> RuleResult {
    let regulation = run.is_regulation();
    let special = run
        .special_preparation
        .as_mut().or_internal("缺少卫戍协议特殊休整")?;
    let effects = regulation.then_some(&mut run.effects);
    let context = EffectContext {
        data, season, mode_id: &run.mode_id, squad: &run.squad, band_id: &run.band_id, round: run.round,
    };
    let reward = match slot {
        Some(slot) => special.pick(&context, &mut run.economy, effects, slot)?,
        None => special.timeout(&context, &mut run.economy, effects)?,
    };
    run.economy.refresh_item_bonds(&context)?;
    if let Some(effect) = reward {
        add_bounty(run, effect, None);
    }
    run.phase = Phase::Preparation;
    run.deadline = preparation_deadline(run, now, run.rounds[&run.round].preparation_seconds);
    Ok(())
}

fn preparation_deadline(run: &Run, now: i64, seconds: i64) -> i64 {
    if run.mode_id.starts_with("mode_single_") {
        0
    } else {
        now.saturating_add(seconds)
    }
}

fn is_perfect_report(args: &Value, no_leaks: bool) -> bool {
    no_leaks && args["fromRejoin"] != true
        && args["escapedTokens"].as_array().is_none_or(Vec::is_empty)
}

const INVALID_ESCAPE: &str = "无效的卫戍协议漏怪实例";

struct BattleReport {
    escaped: Vec<i32>,
    tokens: Vec<i32>,
    has_enemies: bool,
    life_loss: i64,
}

impl BattleReport {
    fn read(run: &Run, data: &AutoChessData, args: &Value, seat: Option<usize>) -> RuleResult<Self> {
        RuleError::reject_if(int(args, "round") != i64::from(run.round), "卫戍协议战报回合不匹配")?;
        let mut count = 0;
        let mut treasures = BTreeSet::new();
        for (ids, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
            count = ids.end - 1;
            if spawn.is_treasure() {
                treasures.extend(ids);
            }
        }
        let invalid = if seat.is_some() { INVALID_ESCAPE } else { "卫戍协议战报敌方单位不匹配" };
        let raw = args["escaped"].as_array().or_bad_request("缺少卫戍协议战报")?;
        let escaped = read_escaped(raw, invalid, |id| (1..=count).contains(&id))?;
        let tokens = escaped_tokens(data, args, seat.unwrap_or(0), escaped.len())?;
        let life_loss = tokens.len() + escaped.iter().filter(|&id| !treasures.contains(id)).count();
        Ok(Self { escaped, tokens, has_enemies: count > 0, life_loss: life_loss as i64 })
    }

    fn apply(&self, run: &mut Run, season: &Value, args: &Value) -> RuleResult<bool> {
        let escaped: BTreeSet<_> = self.escaped.iter().copied().collect();
        let mut killed: BTreeSet<_> = args["killed"].array_items()
            .filter_map(|id| i32::try_from(id.as_i64()?).ok()).collect();
        // 漏怪仍可能进入联防，不能在各自行动阶段重复领取击杀赏金。
        killed.retain(|id| !escaped.contains(id));
        settle_treasures(run, |id| killed.contains(&id) || escaped.contains(&id))?;
        let perfect = is_perfect_report(args, self.life_loss == 0);
        let mut rewarded = BTreeSet::new();
        for (instances, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
            let effect = some_or!(spawn.bounty(&run.bounties), continue);
            let count = if effect.reward_on_victory {
                i32::from(perfect && rewarded.insert(spawn.effect_instance_id))
            } else {
                instances.filter(|id| killed.contains(id)).count() as i32
            };
            run.effects.credit_next_round(i32::from(effect.coin) * count)?;
        }
        run.effects.record_self_battle_survivors(season, &mut run.economy, &args["characters"])?;
        Ok(self.has_enemies && perfect)
    }
}

fn escaped_tokens(data: &AutoChessData, args: &Value, seat: usize, ordinary: usize) -> RuleResult<Vec<i32>> {
    let Some(tokens) = args["escapedTokens"].as_array().filter(|tokens| !tokens.is_empty()) else {
        return Ok(Vec::new());
    };
    let total = ordinary + tokens.len();
    let mut ordinals = BTreeSet::new();
    let identifiers: BTreeSet<_> = rows(&data.shared, "randomEnemyAttributeDict")?.values()
        .filter_map(|row| row["extraEnemyIdentifier"].as_i64().filter(|&id| id > 0)).collect();
    // 高 16 位是衍生敌人标识，低两字节分别是漏怪序号和原席。
    read_escaped(tokens, INVALID_ESCAPE, |id| {
        let ordinal = ((id >> 8) & 255) as usize;
        (id & 255) as usize == seat && total <= 255 && (1..=total).contains(&ordinal)
            && identifiers.contains(&i64::from(id >> 16)) && ordinals.insert(ordinal)
    })
}

fn read_escaped(raw: &[Value], invalid: &str, mut known: impl FnMut(i32) -> bool) -> RuleResult<Vec<i32>> {
    let mut ids = BTreeSet::new();
    raw.iter()
        .map(|value| {
            value.as_i64()
                .and_then(|id| i32::try_from(id).ok())
                .filter(|&id| known(id) && ids.insert(id)).or_bad_request(invalid)
        })
        .collect()
}

fn credit_boss_treasures(
    run: &mut Run,
    boss: &BossSimulation,
    instance_offset: i32,
) -> RuleResult {
    settle_treasures(run, |id| {
        boss.enemy_finished.contains(&(id + instance_offset))
    })
}

fn settle_treasures(run: &mut Run, disappeared: impl Fn(i32) -> bool) -> RuleResult {
    for (mut instances, spawn) in round_enemy_ranges(&run.enemy_plan, run.round) {
        if !spawn.is_treasure() {
            continue;
        }
        if let Some(row) = run
            .bounties
            .iter_mut()
            .find(|row| row.effect_instance_id == spawn.effect_instance_id && row.active(run.round))
        {
            row.removed = instances.any(&disappeared);
            if !row.removed {
                run.effects.credit_next_round(i32::from(row.effect.coin))?;
            }
        }
    }
    Ok(())
}

fn round_enemy_ranges(
    plan: &[EnemyPlan],
    round: u8,
) -> impl Iterator<Item = (std::ops::Range<i32>, &EnemyPlan)> {
    plan.iter()
        .filter(move |spawn| spawn.round == round)
        .scan(1, |next_id, spawn| {
            let end = *next_id + i32::from(spawn.count);
            let instances = *next_id..end;
            *next_id = end;
            Some((instances, spawn))
        })
}

// Original V3_1 scene plans also use types 8 and 9. They occur in
// ordinary waves as well as boss rounds and must retain their wire IDs.
fn valid_native_enemy_type(version: &str, enemy_type: u8) -> bool {
    enemy_type <= 7 || (super::data::is_regulation_version(version) && matches!(enemy_type, 8 | 9))
}

fn load_enemies(run: &mut Run, args: &Value) -> RuleResult {
    let plan = Vec::<EnemyPlan>::deserialize(&args["roundEnemies"])
        .map_err(|_| RuleError::bad_request("错误的卫戍协议敌波清单"))?;
    let mut actions = BTreeSet::new();
    let mut counts = BTreeMap::<u8, u32>::new();
    if plan.len() > 1024
        || plan.iter().any(|spawn| {
            let total = counts.entry(spawn.round).or_default();
            *total += u32::from(spawn.count);
            spawn.effect_instance_id != 0
                || spawn.replaced_enemy_key.is_some()
                || spawn.is_treasure()
                || !valid_native_enemy_type(&run.version_id, spawn.enemy_type)
                || spawn.enemy_key.len() > 128
                || spawn.enemy_key.is_empty()
                || spawn.count == 0
                || *total > 1024
                || !run.rounds.contains_key(&spawn.round)
                || !actions.insert((
                    spawn.round,
                    spawn.action_index,
                    spawn.enemy_type,
                    spawn.enemy_key.as_str(),
                ))
        })
    {
        return Err(RuleError::bad_request("卫戍协议敌波清单超出范围"));
    }
    run.enemy_plan = plan;
    Ok(())
}

fn remaining_life(hp: i64, life_loss: i64) -> i64 {
    hp.saturating_sub(life_loss).max(0)
}

// 战报只按客户端负载去重，不把重连时变化的时钟、观战视角或聊天游标算进去。
fn battle_report_key(args: &Value) -> RuleResult<String> {
    let round = args["round"].as_u64().filter(|&n| n > 0).or_bad_request("卫戍协议战报回合不匹配")?;
    Ok(dtnext_data::resources::sha256(&serde_json::to_vec(&(
        round, &args["fromRejoin"], &args["escaped"], &args["escapedTokens"],
        &args["killed"], &args["characters"],
    ))?))
}

// 终局后发送步号已复位。只读核对该席位已收的原动作，不再推进规则或重新结算。
fn finished_boss_round(boss: &BossSimulation, run: &Run) -> u8 {
    // 普通领袖获胜后可能已进入隐秘休整，round 已前进，胜利回执仍属于 pass_round。
    if boss.hp == 0 { run.pass_round } else { run.round }
}

fn finished_boss_replay(boss: &BossSimulation, seat: u8, round: u8, args: &Value) -> bool {
    if args["frameRound"].as_u64() != Some(u64::from(round))
        || args["playerIndex"].as_u64() != Some(u64::from(seat))
    {
        return false;
    }
    let seq = some_or!(args["sequence"].as_i64().and_then(|n| i32::try_from(n).ok()), return false);
    let actions = some_or!(boss.receipt(seat, seq), return false);
    Vec::<StepAction>::deserialize(&args["actions"])
        .is_ok_and(|incoming| incoming == actions)
}

fn end_round(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
    time: RunTime,
) -> RuleResult<bool> {
    let now = time.phase;
    let report = BattleReport::read(run, data, args, None)?;
    let life_loss = report.life_loss;
    // The Regulation cap applies to both sequence I versions; keep the full
    // reported escapes for bounty and native report processing.
    let charged = if run.is_regulation() {
        let cap = season["constData"]["costPlayerHpLimit"].as_i64()
            .filter(|&value| value > 0)
            .or_internal("missing or invalid AutoChess costPlayerHpLimit")?;
        life_loss.min(cap)
    } else {
        life_loss
    };
    run.charge_round(charged);
    let perfect = report.apply(run, season, args)?;
    run.effects.finish_battle(season, &mut run.economy)?;
    if run.hp == 0 {
        if !data.is_legacy() {
            // 失败回合不会增加 pass_round，需单独记住最后一份已受理战报。
            run.terminal_self_report = Some(battle_report_key(args)?);
        }
        finish(run, time, 2);
        return Ok(false);
    }
    run.next_round()?;
    begin_round(run, data, season, now)?;
    Ok(perfect)
}

fn record_boss_outcome(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    time: RunTime,
) -> RuleResult {
    let now = time.phase;
    let boss = some_or!(run.boss.as_ref(), return Ok(()));
    run.hp = i64::from(boss.team_hp);
    if !boss.finished() {
        return Ok(());
    }
    let victory = boss.hp == 0;
    let boss = run.boss.take().expect("checked boss phase");
    credit_boss_treasures(run, &boss, 0)?;
    run.boss = Some(boss);
    run.effects.finish_battle(season, &mut run.economy)?;
    if victory {
        let id = &run.rounds[&run.round].boss_id;
        let hidden = season["bossInfoDict"][id]["isHidingBoss"] == true;
        run.record_boss_win(hidden);
        let layers = i64::from(super::effects::active_bond_layers(&run.economy));
        if !hidden && can_enter_hidden(run, season, false, layers, run.hp) {
            run.round += 1;
            begin_round(run, data, season, now)?;
            return Ok(());
        }
    }
    finish_after_boss(run, time, 2);
    Ok(())
}

fn finish_after_boss(run: &mut Run, time: RunTime, fallback: i64) {
    finish(run, time, if run.boss_record.is_empty() { fallback } else { 3 });
}

fn can_enter_hidden(run: &Run, season: &Value, coop: bool, layers: i64, hp: i64) -> bool {
    run.round
        .checked_add(1)
        .and_then(|round| run.rounds.get(&round))
        .is_some_and(|next| season["bossInfoDict"][&next.boss_id]["isHidingBoss"] == true)
        && run.hidden_boss_gate.eligible(coop, layers, hp)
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
        Phase::Preparation => begin_battle(run, package, season, now)?,
        _ => {}
    }
    Ok(())
}

fn run_for_ticket(state: &mut PlayerState, args: &Value) -> RuleResult<(Run, bool)> {
    let server_id = text(args, "serverId");
    let server_token = text(args, "serverToken");
    RuleError::reject_if(server_id.is_empty() || server_token.is_empty(), "卫戍协议票据无效")?;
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

pub fn socket_command(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let time = RunTime::socket(args, now);
    let (mut run, team) = run_for_ticket(state, args)?;
    run.refresh_equipment_stock(EquipmentStock::default());
    RuleError::reject_if(!team && run.phase.is_lobby(), "卫戍协议场景尚未开启")?;
    let season = run.season(data)?;
    let schedules = if matches!(action, "leave" | "quit") {
        None
    } else {
        if matches!(action, "connect" | "backTeam") {
            validate_solo_run_rules(package, season, &run)?;
        }
        SoloEnemySchedules::for_solo_run(package, season, &run)?
    };
    let enemy_rounds = schedules.as_deref().map(|s| s.for_run(&run, season)).transpose()?.flatten().unwrap_or_default();
    run.refresh_solo_diy_bonds(package, data, season);
    let corrected_boss_board = !data.is_legacy()
        && matches!(run.phase, Phase::Preparation | Phase::SpecialPreparation | Phase::Paused | Phase::Battle)
        && run.rounds.get(&run.round).is_some_and(|round| !round.boss_id.is_empty())
        && set_round_board(&mut run, true, false);
    if !matches!(action, "connect" | "tick" | "leave" | "quit")
        && run.deadline > 0 && now >= run.deadline
    {
        let previous = run.phase;
        tick(&mut run, package, data, season, time)?;
        if previous != run.phase {
            run.save(state)?;
            let mut view = solo_view(&run, team, package, data, season, enemy_rounds);
            view["phaseExpired"] = json!(true);
            return Ok(view);
        }
    }
    let mut merge = None;
    let mut notice = None;
    let changed = match (team, action, run.phase) {
        (true, "connect", Phase::Briefing) if run.deadline == 0 || run.opening_bonds.is_none() => {
            // 旧大厅按冻结的种子和内容修复，简报后不能补选或替换已有选择。
            if run.opening_bonds.is_none() {
                run.opening_bonds = regulation_opening_bonds(
                    package, data, &run.version_id, season,
                    &season["modeDataDict"][&run.mode_id], run.stage_seed,
                );
            }
            if run.opening_bonds.is_some() {
                run.deadline = now.saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
                true
            } else {
                tick(&mut run, package, data, season, time)?;
                run.phase != Phase::Briefing
            }
        }
        (true, "backTeam", _) | (_, "connect" | "tick", _) => {
            let previous = run.phase;
            tick(&mut run, package, data, season, time)?;
            previous != run.phase
        }
        (true, "leave", phase) if phase.is_lobby() => {
            clear_team(state, &run.activity_id)?;
            state.remove_value(&Run::path(&run.activity_id))?;
            return Ok(json!({"left": true}));
        }
        (true, "changeBondGroup", Phase::Briefing) => {
            let id = args["optionId"].as_u64().filter(|id| *id < 2)
                .or_bad_request("invalid Regulation bond group")? as usize;
            let Some(draft) = &mut run.opening_bonds else { return Ok(run.view(team, data)); };
            let changed = draft.selected != id;
            draft.selected = id;
            changed
        }
        (true, "enemyAssignReady", Phase::Briefing) if args["ready"] == true => {
            run.phase = Phase::Strategy;
            run.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
            true
        }
        (true, "chooseStrategy", Phase::Strategy) if !text(args, "strategy").is_empty() => {
            choose_strategy(&mut run, package, data, season, text(args, "strategy"), now)?;
            true
        }
        (true, "diyChooseReady", Phase::Diy) => {
            if let Some(draft) = &run.opening_bonds {
                let bans = draft.selected_bans(&season["modeDataDict"][&run.mode_id]);
                let ids = args["identifiers"].as_array();
                for (id, slot) in run.squad.object_entries() {
                    let identifier = &season["charChessDataDict"][id]["identifier"];
                    if ids.is_some_and(|list| list.contains(identifier))
                        && opening_bonds::slot_excluded(package, &data.shared, season, id, slot, &bans)
                    {
                        return Err(RuleError::bad_request("所选自选干员受本局盟约限制，请重新选择"));
                    }
                }
            }
            select_diy(&mut run, season, &args["identifiers"])?;
            true
        }
        (false, "loadingReady", Phase::Loading) => {
            load_enemies(&mut run, args)?;
            begin_round(&mut run, data, season, now)?;
            true
        }
        (false, "loadingReady", _) => false,
        (false, "specialPreparationPick", Phase::SpecialPreparation) => {
            let slot = integer_arg(args, "slotId", "无效的卫戍协议机变槽位")?;
            complete_special(&mut run, data, season, Some(slot), now)?;
            true
        }
        (false, "addBondLayers", Phase::Battle) if run.boss.is_none() => {
            apply_bond_packet(&mut run, season, args)?
        }
        (false, "selfChoicePick", Phase::Preparation) => {
            apply_directive_choice(&mut run, data, season, args)?;
            true
        }
        (false, "useSkill", Phase::Preparation) => {
            apply_player_skill(&mut run, data, season, args)?;
            true
        }
        (false, "preparationReady", Phase::Preparation) if int(args, "readyType") == 1 => {
            begin_battle(&mut run, package, season, now)?;
            true
        }
        (false, "quit", phase) if phase != Phase::Finished => {
            finish(&mut run, time, 1);
            true
        }
        (false, "quit", Phase::Finished) if !data.is_legacy() && run.game_code == 1 => false,
        (false, "pause", Phase::Preparation) => {
            if data.is_legacy() {
                let timeout = int(&data.shared["constData"], "singleReconnectTime");
                RuleError::reject_if(timeout <= 0, "该卫戍协议赛季不可暂离")?;
                run.legacy_reconnect_until = Some(now.saturating_add(timeout));
            }
            run.pause_remaining = if run.deadline == 0 {
                -1
            } else {
                run.deadline.saturating_sub(now).max(0)
            };
            run.deadline = 0;
            run.phase = Phase::Paused;
            true
        }
        (false, "pause", Phase::SpecialPreparation)
            if run.is_regulation()
                && run.mode_id.starts_with("mode_single_") =>
        {
            let special = run.special_preparation.as_mut().filter(|special| {
                !special.is_coop_selection && special.curr_queue_index == 0
            }).or_bad_request("没有待选择的卫戍协议机变")?;
            // Regulation solo choices have no timer and must not be regenerated.
            special.fin_ts = 0;
            run.pause_remaining = -1;
            run.deadline = 0;
            run.paused_preparation_phase = Some(Phase::SpecialPreparation);
            run.phase = Phase::Paused;
            true
        }
        (false, "pause", Phase::Battle) if run.solo_battle_start.is_some() => {
            let start = run.solo_battle_start.as_mut().expect("checked solo battle start");
            run.hp = start.hp;
            run.economy.bonds.clone_from(&start.bonds);
            if let Some(peaks) = start.bond_peaks.take() {
                run.economy.bond_peaks = peaks;
            }
            run.effects.reset_battle_bond_receipts();
            run.boss = None;
            run.deadline = 0;
            run.phase = Phase::Paused;
            true
        }
        (false, "pause", Phase::Paused) if run.is_regulation() => false,
        (false, "resume", Phase::Paused) if run.solo_battle_start.is_some() => {
            start_combat(&mut run, package, season, now)?;
            true
        }
        (false, "resume", Phase::Paused)
            if run.legacy_reconnect_until.is_none_or(|end| now < end) => {
            run.legacy_reconnect_until = None;
            run.deadline = if run.pause_remaining < 0 {
                0
            } else {
                now.saturating_add(run.pause_remaining)
            };
            // Existing saves without a paused preparation phase resume normally.
            // The native client maps wire SpecialPreparation to its own restart state.
            run.phase = run.paused_preparation_phase.take().unwrap_or(Phase::Preparation);
            true
        }
        (false, "resume", Phase::Preparation | Phase::SpecialPreparation)
            if !data.is_legacy()
                && run.is_regulation()
                && run.mode_id.starts_with("mode_single_")
                && run.resume_check.as_ref().is_some_and(|check| {
                    check.round == run.round && check.unchanged.is_some()
                }) =>
        {
            // 其他连接可能已恢复本回合，须返回持久化结果，不能复用暂停缓存。
            false
        }
        (false, "selfBattleFinish", Phase::Battle) if run.boss.is_none() => {
            if int(args, "round") < i64::from(run.round) {
                false
            } else {
                if end_round(&mut run, data, season, args, time)? {
                    notice = Some(SceneNotice::PerfectBattle);
                }
                true
            }
        }
        (false, "selfBattleFinish", Phase::Finished)
            if run.terminal_self_report.is_some()
                && run.terminal_self_report.as_ref() == Some(&battle_report_key(args)?) => false,
        (false, "selfBattleFinish", _) if int(args, "round") <= i64::from(run.pass_round) => false,
        (false, "bossActions", _) if !data.is_legacy() && run.boss.as_ref().is_some_and(|boss| {
            boss.finished() && finished_boss_replay(boss, 0, finished_boss_round(boss, &run), args)
        }) => false,
        (false, "bossActions" | "bossAdvance", Phase::Battle)
            if run.boss.is_some() && int(args, "frameRound") == i64::from(run.round) =>
        {
            let step = integer_arg(args, "step", "卫戍协议领袖步进序号无效")?;
            let boss = run.boss.as_mut().expect("checked boss phase");
            if action == "bossActions" {
                if let Some((damage, actions)) = submit_boss_actions(boss, args, step, None, |_| true)? {
                    notice = Some(damage);
                    apply_boss_bonds(&mut run, season, &actions)?;
                }
            } else {
                boss.timeout(step)?;
            }
            record_boss_outcome(&mut run, data, season, time)?;
            true
        }
        (false, "bossAdvance", _) => false,
        (false, action, Phase::Preparation) if ECONOMY_ACTIONS.contains(&action) => {
            (merge, notice) = operate_economy(&mut run, package, data, season, action, args)?;
            true
        }
        _ => return Err(RuleError::bad_request("当前卫戍协议相位不接受该操作")),
    };
    if changed && !team && action == "pause" && run.phase == Phase::Paused {
        run.resume_check = Some(ResumeCheck {
            round: run.round, fingerprint: run.resume_fingerprint()?, unchanged: None,
        });
    }
    if changed && !team && action == "resume" && run.resume_check.is_some() {
        let check = run.resume_fingerprint()?;
        if let Some(receipt) = &mut run.resume_check {
            receipt.unchanged = Some(receipt.round == run.round && receipt.fingerprint == check);
        }
    }
    if changed || corrected_boss_board {
        run.save(state)?;
    }
    let mut view = solo_view(&run, team, package, data, season, enemy_rounds);
    attach_golden_char_broadcast(&mut view, data, merge);
    attach_scene_notice(&mut view, data, notice);
    Ok(view)
}

#[derive(Clone, Copy)]
enum SceneNotice {
    ShopLevel(i64),
    BossDamage { before: u64, after: u64, total: i32 },
    PerfectBattle,
}

fn scene_notice_code(shared: &Value, notice: SceneNotice) -> Option<i16> {
    shared["broadcastList"].as_array()?.iter().filter_map(|row| {
        let id = row["id"].as_str()?;
        let kind = row["type"].as_i64()?;
        let code = i16::try_from(row["idCode"].as_i64()?).ok().filter(|code| *code > 0)?;
        let param = row["paramList"][0].as_str();
        let priority = match notice {
            SceneNotice::ShopLevel(level) if kind == 2 && id.starts_with("comment_shop_level_")
                && param.and_then(|x| x.parse::<i64>().ok()) == Some(level) => 0.0,
            SceneNotice::BossDamage { before, after, total } if kind == 3
                && id.starts_with("comment_boss_hit_") && total > 0 && after > before =>
            {
                let threshold = param?.parse::<f64>().ok()
                    .filter(|x| *x > 0.0 && *x < 1.0)?;
                let hp = threshold * f64::from(total);
                if ((before as f64) > hp) || ((after as f64) <= hp) {
                    return None;
                }
                threshold
            }
            SceneNotice::PerfectBattle if kind == 8 && id == "comment_perfect_battle" => 0.0,
            _ => return None,
        };
        Some((priority, code))
    }).max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, code)| code)
}

fn attach_scene_notice(view: &mut Value, data: &AutoChessData, notice: Option<SceneNotice>) {
    let Some(notice) = notice.filter(|_| !data.is_legacy()) else { return; };
    if let Some(code) = scene_notice_code(&data.shared, notice) {
        let (kind, level) = match notice {
            SceneNotice::ShopLevel(level) => ("shopLevel", Some(level)),
            SceneNotice::BossDamage { .. } => ("bossDamage", None),
            SceneNotice::PerfectBattle => ("perfectBattle", None),
        };
        // Transient response, not persisted or returned by sync/rejoin.
        view["sceneNotice"] = json!({"code": code, "kind": kind, "level": level});
    }
}

fn attach_golden_char_broadcast(
    view: &mut Value, data: &AutoChessData, merge: Option<CharacterMerge>,
) {
    let Some(merge) = merge.filter(|_| !data.is_legacy()) else { return; };
    if let Some(code) = data.shared["broadcastList"].array_items()
        .find(|row| row["id"] == "comment_golden_char" && row["type"] == 1)
        .and_then(|row| row["idCode"].as_i64())
        .and_then(|code| i16::try_from(code).ok())
    {
        view["goldenCharBroadcast"] = json!({
            "code": code, "chessIdentifier": merge.chess_identifier, "positions": merge.positions,
        });
    }
}

fn solo_view(
    run: &Run, team: bool, package: &Package, data: &AutoChessData, season: &Value, enemy_rounds: &[Vec<String>],
) -> Value {
    let mut view = run.view_with_solo_enemy_rounds(team, data, enemy_rounds);
    if let Some(draft) = &run.opening_bonds {
        if run.phase.is_lobby() {
            view["bannedOptions"] = draft.options(
                package, &data.shared, season, &season["modeDataDict"][&run.mode_id], &run.squad,
            );
        } else if !team {
            view["bannedUnits"] = draft.selected_units();
        }
    }
    view
}

fn expire_reconnect(run: &mut Run, time: RunTime) -> bool {
    if run.phase == Phase::Paused && run.legacy_reconnect_until.is_some_and(|end| time.phase >= end) {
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
    let mut run = some_or!(Run::read(state, activity)?, return Ok(empty_battle(activity)));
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
    Ok(if run.phase.is_lobby() { empty_battle(activity) } else { run.battle_info() })
}

fn operate_economy(
    run: &mut Run,
    package: &Package,
    data: &AutoChessData,
    season: &Value,
    action: &str,
    args: &Value,
) -> RuleResult<(Option<CharacterMerge>, Option<SceneNotice>)> {
    let mut specialist = false;
    if action == "shopBuy" {
        let request_id = integer_arg(args, "requestId", "卫戍协议购买请求号无效")?;
        let purchase = Purchase {
            slot_id: integer_arg(args, "slotId", "卫戍协议商品槽位无效")?,
            is_special: args["isSpecial"] == true,
        };
        if let Some(previous) = run.purchases.get(&request_id) {
            if previous == &purchase {
                return Ok((None, None));
            }
            return Err(RuleError::bad_request("重复卫戍购买请求不一致"));
        }
        RuleError::reject_if(run.purchases.len() >= 256, "本回合卫戍协议购买次数超过限制")?;
        if data.is_legacy() {
            let goods = if purchase.is_special { &run.economy.special_goods } else { &run.economy.goods };
            if let Some(good) = goods.get(&i32::from(purchase.slot_id)) {
                let id = normal_id(season, &good.chess_id);
                let slot = &run.squad[id];
                specialist = super::chess_pool::definition(package, text(slot, "charId"), text(slot, "tmplId"))
                    .and_then(|row| record_profession(package, &row))
                    == Some("SPECIAL");
            }
        }
        run.purchases.insert(request_id, purchase);
    }
    let (context, effects, economy) = run.effect_parts(data, season);
    let before = economy.shop_level;
    let merge = effects.operate_economy(&context, economy, action, args)?;
    let notice = (action == "shopUpgrade" && economy.shop_level > before)
        .then_some(SceneNotice::ShopLevel(i64::from(economy.shop_level)));
    if specialist {
        run.specialist_acquisitions = run.specialist_acquisitions.saturating_add(1);
    }
    Ok((merge, notice))
}

fn submit_boss_actions(
    boss: &mut BossSimulation, args: &Value, step: i32, seat: Option<usize>, active: impl Fn(u8) -> bool,
) -> RuleResult<Option<(SceneNotice, Vec<StepAction>)>> {
    let (player, invalid_seq, invalid_actions) = match seat {
        Some(index) => (index as u8, "无效的卫戍协议动作序号", "无效的卫戍协议领袖动作"),
        None => (integer_arg(args, "playerIndex", "卫戍协议领袖席位无效")?,
            "卫戍协议领袖动作序号无效", "卫戍协议领袖动作无效"),
    };
    let sequence = integer_arg(args, "sequence", invalid_seq)?;
    let mut actions = Vec::<StepAction>::deserialize(&args["actions"])
        .map_err(|_| RuleError::bad_request(invalid_actions))?;
    let damage = |boss: &BossSimulation| match seat {
        Some(_) => boss.damage_by_seat(player),
        None => boss.initial_hp.saturating_sub(boss.hp).max(0) as u64,
    };
    let before = damage(boss);
    let applied = some_or!(boss.apply(player, sequence, step, &actions, active)?, return Ok(None));
    actions.truncate(applied);
    let notice = SceneNotice::BossDamage { before, after: damage(boss), total: boss.initial_hp };
    Ok(Some((notice, actions)))
}

fn apply_boss_bonds(run: &mut Run, season: &Value, actions: &[StepAction]) -> RuleResult {
    for action in actions.iter().filter(|a| a.operation == super::boss::ADD_BOND_LAYER) {
        // 操作 12 已按领袖帧去重。按 339 的 isTemp 口径处理分桶，并核对变化后的总数。
        let args = &action.params;
        let change = BondLayerChange {
            bond_identifier: args[1] as u8,
            temporary: args[2] == 1,
            add_count: args[3] as i16,
            total_count: args[4] as i16,
        };
        let mut bonds = run.economy.bonds.clone();
        super::effects::apply_bond_changes(season, &run.economy, &mut bonds, args[0], &[change])?;
        run.economy.bonds = bonds;
        run.record_battle_bond_peaks();
    }
    Ok(())
}

fn apply_bond_packet(run: &mut Run, season: &Value, args: &Value) -> RuleResult<bool> {
    let source = integer_arg(args, "source", "无效的盟约来源")?;
    let sequence = integer_arg(args, "sequence", "无效的盟约回报序号")?;
    let changes = Vec::<BondLayerChange>::deserialize(&args["changes"])
        .map_err(|_| RuleError::bad_request("无效的盟约回报"))?;
    let changed = run.effects.apply_bond_packet(season, &mut run.economy, source, sequence, &changes)?;
    if changed {
        run.record_battle_bond_peaks();
    }
    Ok(changed)
}

fn apply_directive_choice(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
) -> RuleResult {
    let (context, effects, economy) = run.effect_parts(data, season);
    effects.pick_directive(&context, economy, args)
}

fn skill_target(args: &Value) -> RuleResult<(u8, Vec<i32>)> {
    let target = integer_arg(args, "targetType", "无效的卫戍协议策略目标")?;
    let params = Vec::<i32>::deserialize(&args["params"])
        .map_err(|_| RuleError::bad_request("无效的卫戍协议策略参数"))?;
    Ok((target, params))
}

fn apply_player_skill(
    run: &mut Run,
    data: &AutoChessData,
    season: &Value,
    args: &Value,
) -> RuleResult {
    let (target, params) = skill_target(args)?;
    let (context, effects, economy) = run.effect_parts(data, season);
    let directive = effects.directive_id(season, context.band_id, context.round, economy);
    if season["skillInfoDataDict"][directive]["bandId"] != "band_treasure" {
        return effects.use_skill_with_context(&context, economy, target, &params);
    }
    let (enemy_id, position, coin) =
        effects.use_treasure_skill(&context, economy, target, &params)?;
    let effect = BountyEffect {
        effect_id: directive.to_owned(),
        enemy_id,
        count: 1,
        coin,
        rounds: 0,
        reward_on_victory: false,
    };
    add_bounty(run, effect, Some(position));
    Ok(())
}

fn regulation_summary_activity(versions: &Value, activity: &str) -> bool {
    // Old solo receipts have no version ID. Only project if every version of
    // this activity belongs to the known protocol family.
    let versions = some_or!(versions.as_object(), return false);
    let mut found = false;
    for (version, row) in versions {
        if row.get("activityId").and_then(Value::as_str) != Some(activity) {
            continue;
        }
        if !super::data::is_regulation_version(version) {
            return false;
        }
        found = true;
    }
    found
}

fn cached_solo_settlement_response(receipt: &Value, regulation: impl FnOnce() -> bool) -> Option<Value> {
    let response = receipt.get("response")?.clone();
    // 房间移除后联合回执也可能到达单人入口，带 roomId 的记录即使损坏也不能按单人解释。
    let solo = receipt.get("roomId").is_none() && !text(receipt, "gameId").is_empty();
    let regulation = solo && receipt["soloRegulationSummary"].as_bool().unwrap_or_else(regulation);
    Some(settlement::native_response(response, regulation, false))
}

pub fn http_command(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let activity = args
        .get("activityId")
        .or_else(|| args.get("actId"))
        .and_then(Value::as_str)
        .filter(|activity| !activity.is_empty()).or_bad_request("缺少卫戍协议活动 ID")?;
    let receipt = ["dnExt", "autochess", "settlements", activity];
    let cached = state.get(&receipt);
    let time = RunTime::http(args, now);
    let current = Run::read(state, activity)?;
    if action == "getSceneInfo" {
        let Some(mut run) = current.filter(|run| {
            run.scene_id == text(args, "gameId")
                && !run.phase.is_lobby()
                && run.phase != Phase::Finished
                && run.season(data).is_ok()
        }) else {
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        };
        validate_solo_run_rules(package, run.season(data)?, &run)?;
        if expire_reconnect(&mut run, time) {
            run.save(state)?;
            return Ok(json!({"result": 6, "sceneId": "", "address": "", "token": ""}));
        }
        let wanted_address = text(args, "serverAddress");
        if !wanted_address.is_empty() && wanted_address != run.address {
            run.address = wanted_address.to_owned();
            season::set_team(state, activity, run.team_info())?;
            run.save(state)?;
        }
        let mut scene = run.scene_info();
        scene["result"] = json!(0);
        return Ok(scene);
    }
    let is_regulation_summary = || !data.is_legacy() && regulation_summary_activity(&data.versions, activity);
    let Some(mut run) = current else {
        if action == "settleGame" {
            let value = cached.as_ref().and_then(|receipt| {
                if settlement::is_cooperative_receipt(receipt) {
                    settlement::evicted_cooperative_response(receipt, package, data, activity)
                } else {
                    cached_solo_settlement_response(receipt, is_regulation_summary)
                }
            });
            if let Some(value) = value {
                return Ok(value);
            }
            return Ok(json!({"result": 6, "gameSettleData": null}));
        }
        if action == "quitGame" && cached.as_ref().is_some_and(|value| value["gameId"] == args["gameId"]) {
            return Ok(json!({"result": 0, "battleInfo": empty_battle(activity)}));
        }
        if action == "quitSingleGame" {
            let result = if cached.is_some_and(|value| value["gameId"] == args["sceneId"]) {
                0
            } else {
                1
            };
            return Ok(json!({"result": result, "battleInfo": null}));
        }
        return Err(RuleError::bad_request("未找到对应卫戍协议模拟"));
    };
    match action {
        "quitGame" | "quitSingleGame" => {
            let id_field = if action == "quitSingleGame" { "sceneId" } else { "gameId" };
            if run.scene_id != text(args, id_field) {
                return Ok(json!({"result": 6, "battleInfo": run.battle_info()}));
            }
            if run.phase.is_lobby() {
                clear_team(state, activity)?;
                state.remove_value(&Run::path(activity))?;
                return Ok(json!({"result": 0, "battleInfo": empty_battle(activity)}));
            }
            if run.phase != Phase::Finished {
                finish(&mut run, time, 1);
                run.save(state)?;
            }
            Ok(json!({"result": 0, "battleInfo": run.battle_info()}))
        }
        "multiBattleStart" => {
            run.season(data)?;
            if run.scene_id != text(args, "sceneId") || run.phase.is_lobby() {
                return Ok(json!({"result": 1, "battleId": ""}));
            }
            if run.refresh_report_login(state) {
                run.save(state)?;
            }
            Ok(json!({"result": 0, "battleId": run.battle_id}))
        }
        "multiBattleFinish" => {
            if run.scene_id != text(args, "sceneId") || run.phase.is_lobby() {
                tracing::warn!(round = run.round, phase = ?run.phase, "卫戍战报拒绝：场景或阶段不匹配");
                return Err(RuleError::bad_request("卫戍协议战报场景不匹配"));
            }
            // 原生暂停退出只关闭战斗场景，HTTP 回调不能据此结算。
            if run.phase == Phase::Paused
                && run.is_regulation()
                && run.login_time.is_some()
            {
                return Ok(dtnext_rules_core::report::empty_battle_finish());
            }
            if let Err(error) = validate_finish_report(&run, args) {
                // 只记录校验器的固定错误文案，不能记录战报、场景标识或账号会话数据。
                tracing::warn!(round = run.round, phase = ?run.phase, reason = %error, "卫戍战报拒绝");
                return Err(error);
            }
            if !run.finished_log {
                run.finished_log = true;
                run.save(state)?;
            }
            Ok(dtnext_rules_core::report::empty_battle_finish())
        }
        "settleGame" => {
            if run.phase.is_lobby() {
                return Ok(json!({"result": 6, "gameSettleData": null}));
            }
            if run.phase != Phase::Finished {
                if args["quitBattle"] != true {
                    return Ok(json!({"result": 6, "gameSettleData": null}));
                }
                finish(&mut run, time, 1);
            }
            if run.game_code == 3 {
                if let Ok(season) = run.season(data) {
                    run.refresh_solo_diy_bonds(package, data, season);
                }
            }
            let result = settlement::settle(state, package, data, &run, None)?;
            if run.game_code == 3
                && season::active_version(data, now).is_ok_and(|(active, _)| active == activity)
            {
                season::refresh(state, package, data, now)?;
            }
            clear_team(state, activity)?;
            // 收据保留内部状态码，同时固定首个回执的映射，重启换包后不能重算映射。
            let regulation = is_regulation_summary() && run.is_regulation();
            state.set_value(
                &receipt,
                json!({"gameId": run.scene_id, "response": result, "soloRegulationSummary": regulation,
                    "resumeRound": run.resume_check.as_ref().map(|check| check.round),
                    "resumeMatched": run.resume_check.as_ref().and_then(|check| check.unchanged),
                    "settledAt": time.business, "version": run.version_id}),
            )?;
            state.remove_value(&Run::path(activity))?;
            Ok(settlement::native_response(result, regulation, false))
        }
        _ => Err(RuleError::bad_request("未知的卫戍协议模拟操作")),
    }
}

fn validate_finish_report(run: &Run, args: &Value) -> RuleResult {
    let login_time = run
        .login_time
        .or_bad_request("卫戍协议战斗尚未开始")?;
    let report = dtnext_rules_core::report::decrypt_battle_data(text(args, "data"), login_time)
        .map_err(|_| RuleError::bad_request("卫戍协议战报解密失败"))?;
    if report["battleId"].as_str() != Some(&run.battle_id)
        || args
            .pointer("/battleData/isCheat")
            .and_then(Value::as_str)
            .is_some_and(|flag| !flag.is_empty() && flag != "0")
    {
        return Err(RuleError::bad_request("卫戍协议战报校验失败"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn scene_notice_uses_table_levels_threshold_crossing_and_perfect_code() {
    let shared = json!({"broadcastList": [
        {"type":2,"id":"comment_shop_level_1","idCode":2,"paramList":["2"]},
        {"type":2,"id":"comment_shop_level_2","idCode":3,"paramList":["3"]},
        {"type":3,"id":"comment_boss_hit_1","idCode":7,"paramList":["0.2"]},
        {"type":3,"id":"comment_boss_hit_2","idCode":8,"paramList":["0.5"]},
        {"type":8,"id":"comment_perfect_battle","idCode":18,"paramList":[]}
    ]});
    assert_eq!(scene_notice_code(&shared, SceneNotice::ShopLevel(3)), Some(3));
    assert_eq!(scene_notice_code(&shared, SceneNotice::ShopLevel(1)), None);
    let damage = |before, after| {
        scene_notice_code(&shared, SceneNotice::BossDamage { before, after, total: 100 })
    };
    assert_eq!(damage(10, 20), None);
    assert_eq!(damage(20, 21), Some(7));
    assert_eq!(damage(21, 25), None);
    assert_eq!(damage(10, 51), Some(8));
    assert_eq!(scene_notice_code(&shared, SceneNotice::PerfectBattle), Some(18));
    assert!(is_perfect_report(&json!({}), true));
    assert!(!is_perfect_report(&json!({}), false));
    assert!(!is_perfect_report(&json!({"fromRejoin":true}), true));
    assert!(!is_perfect_report(&json!({"escapedTokens":[1]}), true));
}
