mod content;
mod missions;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantOutcome, RewardBundle};
use dtnext_state::{DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use self::content::{available_stage, unlocked, Activity, Kind};
use crate::battle::{
    self, BattleStartOptions, StandardBattleFinishOutcome, StandardBattleStartOutcome,
};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards_with_chars;
use crate::RuleError;
use dtnext_rules_core::squad;

pub const ID: &str = "act1lock";
pub use content::MAIN_ENTRY;
pub(crate) use content::POINT;
pub(crate) use missions::refresh_mission_nodes;

const SAVE: &[&str] = &["activity", "INTERLOCK", ID];
const POINTS: &[&str] = &["activity", "INTERLOCK", ID, "milestoneCoin"];
const CLAIMED: &[&str] = &["activity", "INTERLOCK", ID, "milestoneGot"];
const SPECIAL_DEFEND: &[&str] = &["activity", "INTERLOCK", ID, "specialDefendStageId"];
const REVISION: &[&str] = &["dnExt", "interlock", "defendRevision"];
const ARCHIVE: &[&str] = &["interlock", "archive"];

#[derive(Clone, Debug, Default)]
pub struct TrialDrops {
    pub basic: i64,
    pub stages: Vec<StageKeyDrop>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageKeyDrop {
    pub stage_key: String,
    pub count: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct BattleSetup {
    pub use_special: bool,
    pub revision: i64,
    pub lock_keys: Vec<String>,
}

pub struct Start<'a> {
    pub stage_id: &'a str,
    pub battle_id: &'a str,
    pub use_special: bool,
    pub practice: bool,
    pub replay: bool,
    pub final_trial: bool,
}

pub fn stage_belongs(stage_id: &str) -> bool {
    stage_id.starts_with("act1lock_")
}

pub(crate) fn training_open(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> bool {
    Activity::load(package).is_some_and(|activity| {
        activity.playing(now)
            && unlocked(state)
            && activity.stage_kind(stage_id) == Some(Kind::Training)
            && ext_get(state, ARCHIVE).is_none()
    })
}

fn ensure_save(state: &mut PlayerState) -> Result<(), RuleError> {
    if state.get(SAVE).is_none() {
        state.set_value(
            SAVE,
            json!({
                "milestoneCoin": 0,
                "milestoneGot": [],
                "specialDefendStageId": "",
                "defend": {},
                "squad": {},
            }),
        )?;
    }
    Ok(())
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    Activity::load(package).is_some_and(|activity| {
        can_receive(state, &activity, now) || (activity.ended(now) && state.get(SAVE).is_some())
    })
}

fn can_receive(state: &mut PlayerState, activity: &Activity<'_>, now: i64) -> bool {
    activity.rewarding(now) && unlocked(state) && ext_get(state, ARCHIVE).is_none()
}

pub(crate) fn missions_open(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    Activity::load(package).is_some_and(|activity| can_receive(state, &activity, now))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(activity) = Activity::load(package) else {
        return Ok(());
    };
    if can_receive(state, &activity, now) {
        ensure_save(state)?;
        if activity.playing(now) {
            crate::activities::shared::stages::scan_unlock_chain(state, package, MAIN_ENTRY, 2, now)?;
        }
        missions::refresh(state, package, now)?;
    } else if activity.ended(now) {
        if let Some(save) = state.get(SAVE) {
            if ext_get(state, ARCHIVE).is_none() {
                let max = activity
                    .milestones()
                    .filter_map(|row| row.i64("TokenNum"))
                    .max()
                    .ok_or_else(|| RuleError::bad_request("联锁竞赛缺少里程碑配置"))?;
                let excess = state
                    .get_i64(POINTS)
                    .unwrap_or(0)
                    .saturating_sub(max)
                    .max(0);
                if excess > 0 {
                    crate::grant::grant_reward(
                        state,
                        Some(package),
                        now,
                        &RewardBundle::new("4001", excess.saturating_mul(100), "GOLD"),
                    )?;
                }
                ext_set(state, ARCHIVE, save)?;
            }
            state.remove_value_with_delta(SAVE)?;
            ext_remove(state, &["interlock", "candidates"])?;
            invalidate_replays(state, &activity)?;
        }
    }
    Ok(())
}

fn activity_for_player<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    activity_id: &str,
    now: i64,
    reward: bool,
) -> Result<Activity<'a>, RuleError> {
    let activity = Activity::load(package)
        .filter(|activity| {
            if reward {
                activity.rewarding(now)
            } else {
                activity.playing(now)
            }
        })
        .filter(|_| activity_id == ID && unlocked(state) && ext_get(state, ARCHIVE).is_none())
        .ok_or_else(|| RuleError::bad_request("联锁竞赛未开放"))?;
    Ok(activity)
}

pub(crate) fn grant_points(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != content::POINT {
        return Ok(false);
    }
    if !package.is_some_and(|package| missions_open(state, package, now)) {
        return Err(RuleError::bad_request("联锁竞赛奖励期已关闭"));
    }
    ensure_save(state)?;
    let current = state.get_i64(POINTS).unwrap_or(0).max(0);
    state.set_i64(POINTS, current.saturating_add(reward.count))?;
    Ok(true)
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> Result<GrantOutcome, RuleError> {
    let activity = activity_for_player(state, package, activity_id, now, true)?;
    let balance = state.get_i64(POINTS).unwrap_or(0);
    let mut claimed: Vec<Value> = state
        .get(CLAIMED)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut rewards = Vec::new();
    let mut milestones: Vec<_> = activity.milestones().collect();
    milestones.sort_by_key(|row| row.i64("OrderId").unwrap_or(0));
    for row in milestones {
        let Some(id) = row.str("MileStoneId") else {
            continue;
        };
        if milestone_id.is_some_and(|requested| requested != id)
            || claimed.iter().any(|value| value.as_str() == Some(id))
            || row.i64("TokenNum").is_none_or(|need| balance < need)
        {
            continue;
        }
        let bundle = row
            .table("Item")
            .map(|item| RewardBundle::from_record(package, item))
            .filter(|item| !item.id.is_empty() && item.count > 0)
            .ok_or_else(|| RuleError::bad_request("联锁竞赛里程碑缺少奖励配置"))?;
        rewards.push(bundle);
        claimed.push(json!(id));
    }
    if rewards.is_empty() {
        return Ok(GrantOutcome::default());
    }
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    if granted.reward_items.len() != rewards.len() {
        return Err(RuleError::bad_request("联锁竞赛里程碑奖励不可用"));
    }
    state.set_value(CLAIMED, Value::Array(claimed))?;
    Ok(granted)
}

fn squad_path(stage_id: &str) -> [&str; 5] {
    ["activity", "INTERLOCK", ID, "squad", stage_id]
}

fn defend_path(stage_id: &str) -> [&str; 5] {
    ["activity", "INTERLOCK", ID, "defend", stage_id]
}

fn special_defend(state: &mut PlayerState) -> String {
    state.get_str(SPECIAL_DEFEND).unwrap_or_default()
}

fn stationed(state: &mut PlayerState, stage_id: &str, special: &str) -> bool {
    special == stage_id
        || state
            .get(&defend_path(stage_id))
            .and_then(|value| value.as_array().map(|slots| !slots.is_empty()))
            .unwrap_or(false)
}

fn reserved(state: &mut PlayerState, activity: &Activity<'_>, stage_id: &str) -> BTreeSet<i64> {
    activity
        .outposts()
        .filter(|(other, _)| *other != stage_id)
        .filter_map(|(other, _)| state.get(&defend_path(other)))
        .filter_map(|value| value.as_array().cloned())
        .flatten()
        .filter_map(|slot| slot["charInstId"].as_i64())
        .collect()
}

fn edit_stage(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity<'_>,
    now: i64,
    stage_id: &str,
) -> Result<(Kind, battle::StandardBattleStage), RuleError> {
    activity
        .stage_kind(stage_id)
        .filter(|kind| *kind != Kind::Training)
        .zip(available_stage(state, package, now, stage_id))
        .ok_or_else(|| RuleError::bad_request("联锁竞赛关卡未解锁或不支持活动编队"))
}

fn owned(state: &mut PlayerState, inst: i64) -> bool {
    inst > 0 && state.get(&["troop", "chars", &inst.to_string()]).is_some()
}

fn trim_slots(
    state: &mut PlayerState,
    activity: &Activity<'_>,
    stage_id: &str,
    slots: &mut Value,
) -> bool {
    let reserved = reserved(state, activity, stage_id);
    let mut trimmed = false;
    for slot in slots.as_array_mut().into_iter().flatten() {
        if let Some(inst) = slot["charInstId"].as_i64() {
            if reserved.contains(&inst) || !owned(state, inst) {
                *slot = Value::Null;
                trimmed = true;
            }
        }
    }
    trimmed
}

pub fn refresh_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    stage_id: &str,
) -> Result<bool, RuleError> {
    let activity = activity_for_player(state, package, activity_id, now, false)?;
    edit_stage(state, package, &activity, now, stage_id)?;
    let path = squad_path(stage_id);
    if let Some(mut slots) = state.get(&path) {
        if trim_slots(state, &activity, stage_id, &mut slots) {
            state.set_value(&path, slots)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn set_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    stage_id: &str,
    slots: &Value,
) -> Result<(), RuleError> {
    let activity = activity_for_player(state, package, activity_id, now, false)?;
    edit_stage(state, package, &activity, now, stage_id)?;
    let reserved = reserved(state, &activity, stage_id);
    let mut seen = BTreeSet::new();
    let mut squad = Vec::new();
    for slot in squad::parse_slots(slots)? {
        let Some(slot) = slot.filter(|slot| slot.char_inst_id != 0) else {
            squad.push(Value::Null);
            continue;
        };
        let inst = slot.char_inst_id;
        if !owned(state, inst) || reserved.contains(&inst) || !seen.insert(inst) {
            return Err(RuleError::bad_request("联锁竞赛编队包含不可用干员"));
        }
        squad.push(squad::slot_json(&slot));
    }
    ensure_save(state)?;
    state.set_value(&squad_path(stage_id), json!(squad))?;
    Ok(())
}

fn invalidate_replays(state: &mut PlayerState, activity: &Activity<'_>) -> Result<(), RuleError> {
    for stage_id in activity.final_stages() {
        battle::archive::retire(state, stage_id)?;
        ext_remove(state, &["battle", battle::BATTLE_REPLAYS, stage_id])?;
        ext_remove(state, &["interlock", "replay", stage_id])?;
        if state
            .get_i64(&["dungeon", "stages", stage_id, "hasBattleReplay"])
            .unwrap_or(0)
            != 0
        {
            state.set_dungeon_stage(stage_id, DungeonStageField::HasBattleReplay, 0)?;
        }
    }
    Ok(())
}

fn change_defense(state: &mut PlayerState, activity: &Activity<'_>) -> Result<(), RuleError> {
    let revision = state.get_i64(REVISION).unwrap_or(0).saturating_add(1);
    state.set_i64(REVISION, revision)?;
    invalidate_replays(state, activity)?;
    for stage_id in activity.final_stages() {
        let path = squad_path(stage_id);
        if let Some(mut slots) = state.get(&path) {
            if trim_slots(state, activity, stage_id, &mut slots) {
                state.set_value(&path, slots)?;
            }
        }
    }
    Ok(())
}

pub fn set_defend(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    stage_id: &str,
    defend: bool,
) -> Result<(), RuleError> {
    let activity = activity_for_player(state, package, activity_id, now, false)?;
    if edit_stage(state, package, &activity, now, stage_id)?.0 != Kind::Outpost {
        return Err(RuleError::bad_request("只有据点可驻守"));
    }
    let path = defend_path(stage_id);
    let candidate_path = ["interlock", "candidates", stage_id];
    let special = special_defend(state);
    let changed = if defend {
        let Some(candidate) = ext_get(state, &candidate_path) else {
            return if stationed(state, stage_id, &special) {
                Ok(())
            } else {
                Err(RuleError::bad_request("据点需要先完成作战"))
            };
        };
        let use_special = candidate["useSpecial"].as_bool() == Some(true);
        let mut slots = candidate["slots"].clone();
        if trim_slots(state, &activity, stage_id, &mut slots)
            || (use_special && !special.is_empty() && special != stage_id)
        {
            return Err(RuleError::bad_request("出战干员已驻守其他据点"));
        }
        let members: Vec<_> = slots
            .as_array()
            .into_iter()
            .flatten()
            .filter(|slot| !slot.is_null())
            .map(|slot| {
                json!({
                    "charInstId": slot["charInstId"],
                    "currentTmpl": slot["currentTmpl"],
                })
            })
            .collect();
        let mut changed = state.set_value(&path, json!(members))?;
        if use_special {
            changed |= state.set_value(SPECIAL_DEFEND, json!(stage_id))?;
        } else if special == stage_id {
            changed |= state.set_value(SPECIAL_DEFEND, json!(""))?;
        }
        ext_remove(state, &candidate_path)?;
        changed
    } else {
        ext_remove(state, &candidate_path)?;
        let mut changed = state.remove_value_with_delta(&path)?;
        if special == stage_id {
            changed |= state.set_value(SPECIAL_DEFEND, json!(""))?;
        }
        changed
    };
    if changed {
        change_defense(state, &activity)?;
    }
    Ok(())
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    request: Start<'_>,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let activity = activity_for_player(state, package, activity_id, now, false)?;
    let stage_id = request.stage_id;
    let (kind, mut stage) = edit_stage(state, package, &activity, now, stage_id)?;
    let rejected = || StandardBattleStartOutcome {
        result: 1,
        ..Default::default()
    };
    if (kind == Kind::Final) != request.final_trial
        || (!request.final_trial && (request.practice || request.replay))
    {
        return Ok(rejected());
    }
    let special = special_defend(state);
    let revision = state.get_i64(REVISION).unwrap_or(0);
    let (mut slots, use_special) = if request.replay {
        let replay = ext_get(state, &["interlock", "replay", stage_id]);
        let Some(replay) = replay.filter(|replay| replay["revision"].as_i64() == Some(revision))
        else {
            return Ok(rejected());
        };
        if request.practice || battle::load_battle_replay(state, stage_id).is_empty() {
            return Ok(rejected());
        }
        (
            replay["slots"].clone(),
            replay["useSpecial"].as_bool() == Some(true),
        )
    } else {
        (
            state
                .get(&squad_path(stage_id))
                .unwrap_or_else(|| json!([])),
            request.use_special,
        )
    };
    if trim_slots(state, &activity, stage_id, &mut slots)
        || (use_special
            && (activity.special_char().is_none() || (!special.is_empty() && special != stage_id)))
        || !slots
            .as_array()
            .is_some_and(|slots| slots.iter().any(|slot| !slot.is_null()))
    {
        return Ok(rejected());
    }
    let lock_keys: Vec<_> = if request.final_trial {
        activity
            .outposts()
            .filter(|(id, _)| stationed(state, id, &special))
            .map(|(_, key)| key.to_owned())
            .collect()
    } else {
        Vec::new()
    };
    if request.final_trial {
        let extra = activity
            .progress(stage_id, lock_keys.len())
            .ok_or_else(|| RuleError::bad_request("最终试炼缺少理智消耗配置"))?;
        stage.ap_cost += extra.ap;
        stage.ap_fail_return += extra.ap;
    }
    let options = BattleStartOptions {
        use_practice_ticket: request.practice,
        is_replay: request.replay,
        ..Default::default()
    };
    let outcome = battle::start_interlock(
        state,
        package,
        now,
        stage,
        &options,
        &json!({"slots": slots}),
        request.battle_id,
    )?;
    if outcome.result == 0 {
        let setup = BattleSetup {
            use_special,
            revision,
            lock_keys,
        };
        ext_set(
            state,
            &["battle", "pendingBattle", "entry"],
            json!("interlock"),
        )?;
        ext_set(
            state,
            &["battle", "pendingBattle", "interlock"],
            serde_json::to_value(setup)
                .map_err(|error| RuleError::bad_request(error.to_string()))?,
        )?;
        if !request.final_trial {
            ext_remove(state, &["interlock", "candidates", stage_id])?;
        }
    }
    Ok(outcome)
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    data: &str,
    stats: Option<&Value>,
    final_trial: bool,
) -> Result<StandardBattleFinishOutcome, RuleError> {
    let rejected = || StandardBattleFinishOutcome {
        result: 1,
        ..Default::default()
    };
    let Some(activity) = Activity::load(package).filter(|activity| activity.rewarding(now)) else {
        return Ok(rejected());
    };
    let Some(pending) = ext_get(state, &["battle", "pendingBattle"]) else {
        return Ok(rejected());
    };
    let kind = pending["stageId"]
        .as_str()
        .and_then(|id| activity.stage_kind(id));
    if activity_id != ID
        || data.is_empty()
        || pending["entry"] != "interlock"
        || kind
            != Some(if final_trial {
                Kind::Final
            } else {
                Kind::Outpost
            })
    {
        return Ok(rejected());
    }
    battle::battle_finish_with_stats(state, Some(package), now, data, stats)
}

pub(crate) struct Settlement<'a> {
    activity: Activity<'a>,
    kind: Kind,
    setup: Option<BattleSetup>,
    pub refund: i64,
    pub drops: TrialDrops,
}

impl<'a> Settlement<'a> {
    pub fn read(
        package: &'a Package,
        pending: &Value,
        stage_id: &str,
        started_at: i64,
        now: i64,
    ) -> Option<Self> {
        let activity = Activity::load(package)?;
        if !activity.playing(started_at) || !activity.rewarding(now) {
            return None;
        }
        let kind = activity.stage_kind(stage_id)?;
        let setup = match (kind, pending["entry"].as_str()) {
            (Kind::Training, Some("quest")) => None,
            (Kind::Final | Kind::Outpost, Some("interlock")) => {
                Some(serde_json::from_value(pending["interlock"].clone()).ok()?)
            }
            _ => return None,
        };
        Some(Self {
            activity,
            kind,
            setup,
            refund: 0,
            drops: TrialDrops::default(),
        })
    }

    pub fn configure_trial(
        &mut self,
        stage: &mut battle::StandardBattleStage,
        complete_state: i64,
        report: &Value,
    ) -> Result<(), RuleError> {
        let Some(setup) = self.setup.as_ref().filter(|_| self.kind == Kind::Final) else {
            return Ok(());
        };
        if complete_state < 2 {
            return Ok(());
        }
        let stats = &report["battleData"]["stats"];
        self.drops.basic = if complete_state == 3 { 3 } else { 0 };
        let mut unassigned = std::collections::BTreeMap::new();
        for key in &setup.lock_keys {
            if let Some(enemy) = self.activity.enemy(key) {
                unassigned.entry(enemy).or_insert_with(|| {
                    crate::activities::missions::activity_battle_event_count(
                        &stats["extraBattleInfo"],
                        &stats["enemyStats"],
                        enemy,
                        "killed",
                    )
                });
            }
        }
        // 常规战报按敌人 ID 汇总，两个同种敌人波按内容表顺序分配击杀。
        for (_, key) in self.activity.outposts() {
            let count = if setup.lock_keys.iter().any(|active| active == key) {
                self.activity
                    .enemy(key)
                    .and_then(|enemy| unassigned.get_mut(enemy))
                    .filter(|count| **count > 0)
                    .map_or(0, |count| {
                        *count -= 1;
                        1
                    })
            } else {
                -1
            };
            self.drops.stages.push(StageKeyDrop {
                stage_key: key.to_owned(),
                count,
            });
        }
        let killed = self
            .drops
            .stages
            .iter()
            .filter(|drop| drop.count > 0)
            .count();
        let progress = |count| {
            self.activity
                .progress(&stage.stage_id, count)
                .ok_or_else(|| RuleError::bad_request("最终试炼缺少结算配置"))
        };
        let charged = progress(setup.lock_keys.len())?;
        let earned = progress(killed)?;
        self.refund = charged.ap.saturating_sub(earned.ap).max(0);
        stage.ap_cost += earned.ap;
        stage.exp_gain += earned.exp;
        stage.gold_gain += earned.gold;
        stage.pass_favor += earned.favor;
        stage.complete_favor += earned.favor;
        Ok(())
    }

    pub fn rewards(
        &self,
        rank: i64,
        first: &mut Vec<RewardBundle>,
        regular: &mut Vec<RewardBundle>,
    ) {
        first.retain(|item| item.id != content::POINT);
        regular.retain(|item| item.id != content::POINT);
        if rank == 3 {
            let points = if self.kind == Kind::Final { 5 } else { 2 };
            first.push(RewardBundle::new(content::POINT, points, "ACTIVITY_ITEM"));
        }
        if self.kind == Kind::Training && rank == 3 {
            regular.push(RewardBundle::new(content::POINT, 2, "ACTIVITY_ITEM"));
        }
    }

    pub fn trial_points(&self) -> i64 {
        self.drops.basic
            + self
                .drops
                .stages
                .iter()
                .map(|drop| drop.count.max(0))
                .sum::<i64>()
    }

    pub fn on_clear(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        pending: &Value,
        stage_id: &str,
        outcome: &StandardBattleFinishOutcome,
    ) -> Result<(), RuleError> {
        ensure_save(state)?;
        if let Some(setup) = &self.setup {
            if self.kind == Kind::Outpost {
                ext_set(
                    state,
                    &["interlock", "candidates", stage_id],
                    json!({
                        "slots": pending["squad"]["slots"],
                        "useSpecial": setup.use_special,
                    }),
                )?;
            } else {
                missions::record_trial(
                    state,
                    package,
                    stage_id,
                    &setup.lock_keys,
                    self.activity.outposts().collect::<Vec<_>>().as_slice(),
                )?;
                if outcome.complete_state == 3
                    && !outcome.is_replay
                    && !outcome.auto_replay_cancelled
                    && setup.revision == state.get_i64(REVISION).unwrap_or(0)
                {
                    ext_set(
                        state,
                        &["battle", "pendingBattle", "canSaveInterlockReplay"],
                        json!(true),
                    )?;
                }
            }
        }
        missions::refresh(state, package, now)?;
        Ok(())
    }
}

pub(crate) fn favor_bonus(package: &Package, stage_id: &str, now: i64, char_id: &str) -> bool {
    stage_belongs(stage_id)
        && Activity::load(package).is_some_and(|activity| {
            activity.playing(now) && activity.special_char() == Some(char_id)
        })
}

pub(crate) fn save_replay_setup(
    state: &mut PlayerState,
    stage_id: &str,
    battle_id: &str,
) -> Result<bool, RuleError> {
    let Some(pending) = ext_get(state, &["battle", "pendingBattle"]) else {
        return Ok(false);
    };
    if pending["entry"] == "quest" {
        return Ok(pending["battleId"] == battle_id && pending["stageId"] == stage_id);
    }
    let Some(revision) = pending["interlock"]["revision"].as_i64() else {
        return Ok(false);
    };
    if pending["battleId"] != battle_id
        || pending["stageId"] != stage_id
        || pending["canSaveInterlockReplay"] != true
        || revision != state.get_i64(REVISION).unwrap_or(0)
        || ext_get(state, ARCHIVE).is_some()
    {
        return Ok(false);
    }
    ext_set(
        state,
        &["interlock", "replay", stage_id],
        json!({
            "revision": revision,
            "slots": pending["squad"]["slots"],
            "useSpecial": pending["interlock"]["useSpecial"],
        }),
    )?;
    Ok(true)
}
