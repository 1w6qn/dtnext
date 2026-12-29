use std::collections::{BTreeMap, BTreeSet};
use serde::{Deserialize, Serialize};
use dtnext_rules_core::prelude::*;

pub const STEP_DURATION_MS: i32 = 100;
pub const SOLO_GROUP: i32 = 1;

const ENEMY_KILLED: u8 = 1;
const ENEMY_ESCAPED: u8 = 2;
const COST_BOSS_HP: u8 = 3;
const SUMMONED_ENEMY_ESCAPED: u8 = 4;
const ENEMY_FINISHED: u8 = 7;
const BOSS_STATE_CHANGED: u8 = 8;
const BATTLE_STATE_CHANGED: u8 = 9;
const CHARACTER_BATTLE_STATUS: u8 = 11;
pub(super) const ADD_BOND_LAYER: u8 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepAction {
    pub operation: u8,
    pub params: Vec<i32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BossSimulation {
    pub hp: i32,
    #[serde(default)]
    pub initial_hp: i32,
    pub team_hp: i16,
    pub history: BTreeMap<i32, Vec<StepAction>>,
    pub enemy_finished: BTreeSet<i32>,
    enemy_ids: BTreeSet<i32>,
    summoned_enemies_escaped: BTreeSet<i32>,
    receipts: BTreeMap<i32, Vec<StepAction>>,
    reduce_time_seconds: i64,
    overtime_hp_lost: i64,
    last_rule_step: i32,
    #[serde(default)]
    groups: BTreeMap<u8, i32>,
    #[serde(default)]
    enemy_groups: BTreeMap<i32, i32>,
    #[serde(default)]
    transfers: BTreeMap<i32, (i32, i32)>,
    #[serde(default)]
    multiplayer_receipts: BTreeMap<u8, BTreeMap<i32, Vec<StepAction>>>,
    #[serde(default)]
    recipient_sequences: BTreeMap<i32, Vec<(u8, i32, i32)>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    damage_by_seat: Option<BTreeMap<u8, u64>>,
}

impl BossSimulation {
    pub fn new(hp: i32, team_hp: i16, reduce_time_seconds: i64, enemy_ids: BTreeSet<i32>) -> Self {
        Self {
            hp: hp.max(0),
            initial_hp: hp.max(0),
            team_hp: team_hp.max(0),
            enemy_ids,
            reduce_time_seconds: reduce_time_seconds.max(0),
            ..Self::default()
        }
    }

    pub(super) fn opening(
        hp: i32, team_hp: i16, reduce_time: i64, spawns: Vec<(i32, i32)>, groups: Option<&[Vec<usize>]>,
    ) -> RuleResult<Self> {
        RuleError::reject_if(groups.is_none() && spawns.is_empty(), "卫戍协议领袖敌波为空")?;
        let ids = spawns.iter().map(|&(id, _)| id).collect();
        let mut battle = Self::new(hp, team_hp, reduce_time, ids);
        if let Some(groups) = groups {
            let deployment = groups.iter().enumerate().flat_map(|(group, seats)| {
                seats.iter().map(move |&seat| (seat as u8, group as i32 + 1))
            }).collect();
            battle.set_groups(deployment, spawns.iter().copied().collect(), true);
        }
        let actions = spawns.into_iter().map(|(id, group)| StepAction {
            operation: 5, params: vec![id, 0, group],
        }).collect();
        battle.publish(0, actions)?;
        Ok(battle)
    }

    pub fn finished(&self) -> bool {
        self.hp == 0 || self.team_hp == 0
    }

    pub fn last_saved_step(&self) -> i32 {
        self.last_rule_step
    }

    pub(super) fn normal_deadline(&self, started_at: i64) -> Option<i64> {
        (started_at > 0 && self.reduce_time_seconds > 0)
            .then(|| started_at.saturating_add(self.reduce_time_seconds))
    }

    pub(super) fn expires_at(&self, started_at: i64) -> Option<i64> {
        self.normal_deadline(started_at).map(|deadline| {
            deadline.saturating_add(self.overtime_hp_lost)
                .saturating_add(i64::from(self.team_hp))
        })
    }

    pub(super) fn elapsed_step(&self, started_at: i64, now: i64) -> i32 {
        let end = some_or!(self.expires_at(started_at), return self.last_rule_step);
        // 离线时间超过全队生命耗尽时刻时，至多追到终局帧。
        let seconds = now.min(end).saturating_sub(started_at).max(0);
        let step = seconds.saturating_mul(1000) / i64::from(STEP_DURATION_MS);
        self.last_rule_step.max(i32::try_from(step).unwrap_or(i32::MAX))
    }

    pub fn damage_by_seat(&self, seat: u8) -> u64 {
        self.damage_by_seat.as_ref().and_then(|damage| damage.get(&seat)).copied().unwrap_or_default()
    }

    pub fn set_groups(
        &mut self,
        groups: BTreeMap<u8, i32>,
        enemy_groups: BTreeMap<i32, i32>,
        track_titles: bool,
    ) {
        self.groups = groups;
        self.enemy_groups = enemy_groups;
        self.damage_by_seat = track_titles.then(BTreeMap::new);
    }

    pub(super) fn group_of(&self, seat: usize) -> Option<i32> {
        self.groups.get(&u8::try_from(seat).ok()?).copied()
    }

    pub(super) fn deployment_groups(&self) -> Vec<Vec<u8>> {
        let mut groups = BTreeMap::<i32, Vec<u8>>::new();
        for (&seat, &group) in &self.groups {
            groups.entry(group).or_default().push(seat);
        }
        groups.into_values().collect()
    }

    pub fn history_for(&self, seat: u8) -> BTreeMap<i32, Vec<StepAction>> {
        self.history
            .keys()
            .map(|&step| (step, self.frame_for(step, seat)))
            .collect()
    }

    pub fn frame_for(&self, step: i32, seat: u8) -> Vec<StepAction> {
        let mut actions = self.history.get(&step).cloned().unwrap_or_default();
        if let Some(receipts) = self.recipient_sequences.get(&step) {
            let mut groups = BTreeSet::new();
            for action in actions.iter_mut().rev() {
                if action.operation != BOSS_STATE_CHANGED {
                    continue;
                }
                let group = action.params[1];
                action.params.truncate(2);
                if groups.insert(group) {
                    action.params.extend(
                        receipts
                            .iter()
                            .filter(|(uid, _, g)| *uid == seat && *g == group)
                            .map(|(_, seq, _)| *seq),
                    );
                }
            }
        }
        actions
    }

    pub fn publish(&mut self, step_sequence: i32, actions: Vec<StepAction>) -> RuleResult {
        self.check_step(step_sequence)?;
        self.append_actions(step_sequence, actions);
        Ok(())
    }

    pub(super) fn receipt(&self, player_index: u8, sequence: i32) -> Option<&[StepAction]> {
        let rows = if self.groups.is_empty() {
            (player_index == 0).then_some(&self.receipts)?
        } else {
            self.multiplayer_receipts.get(&player_index)?
        };
        rows.get(&sequence).map(Vec::as_slice)
    }

    // None 表示相同帧重传；首次空帧仍要记下序号并持久化，返回 Some(0)。
    pub fn apply(
        &mut self,
        player_index: u8,
        client_sequence: i32,
        step_sequence: i32,
        actions: &[StepAction],
        active: impl Fn(u8) -> bool,
    ) -> RuleResult<Option<usize>> {
        let group = if self.groups.is_empty() {
            (player_index == 0).then_some(SOLO_GROUP)
        } else {
            self.groups.get(&player_index).copied()
        };
        RuleError::reject_if(group.is_none() || client_sequence < 0 || client_sequence >= step_sequence, "卫戍协议领袖战帧序号或座位无效")?;
        RuleError::reject_if(actions.len() > 256, "卫戍协议领袖战单帧动作过多")?;
        let group = group.expect("validated boss group");
        if let Some(received) = self.receipt(player_index, client_sequence) {
            return if received == actions {
                Ok(None)
            } else {
                Err(RuleError::bad_request("卫戍协议领袖战帧与已接收内容冲突"))
            };
        }
        self.check_step(step_sequence)?;
        RuleError::reject_if(self.finished(), "卫戍协议领袖战已结束")?;
        for action in actions {
            self.validate_action(action, group)?;
        }

        let previous_hp = self.hp;
        let previous_team_hp = self.team_hp;
        let previous_finished_count = self.enemy_finished.len();
        let mut published = Vec::new();
        let mut applied = 0;
        for action in actions {
            if self.finished() {
                break;
            }
            applied += 1;
            let target = action.params[0];
            match action.operation {
                COST_BOSS_HP => {
                    let damage = target.min(self.hp);
                    self.hp -= damage;
                    if let (Some(by_seat), Ok(attacker_seat)) =
                        (&mut self.damage_by_seat, u8::try_from(action.params[3]))
                    {
                        let credited = by_seat.entry(attacker_seat).or_default();
                        *credited = credited.saturating_add(damage as u64);
                    }
                }
                ENEMY_KILLED | ENEMY_ESCAPED | SUMMONED_ENEMY_ESCAPED => {
                    // 同组成员可能上报同一次漏怪，原组重报不推进第二次。
                    if self.enemy_finished.contains(&target) || self.summoned_enemies_escaped.contains(&target)
                        || !self.at_group(target, group, action.params[1]) {
                        continue;
                    }
                    let summoned = !self.enemy_ids.contains(&target);
                    if action.operation != ENEMY_KILLED {
                        if action.params[1] == 0 {
                            if let Some(next) = self.groups.iter().find_map(|(&seat, &other)| {
                                (other != group && active(seat)).then_some(other)
                            }) {
                                self.transfers.insert(target, (next, 1));
                                published.push(StepAction {
                                    operation: if summoned { 6 } else { 5 },
                                    params: vec![target, 1, next],
                                });
                                continue;
                            }
                        }
                        self.team_hp -= 1;
                    }
                    if summoned {
                        self.summoned_enemies_escaped.insert(target);
                    } else {
                        self.enemy_finished.insert(target);
                    }
                    published.push(StepAction {
                        operation: ENEMY_FINISHED,
                        params: vec![target],
                    });
                }
                _ => {}
            }
        }
        if self.hp != previous_hp {
            if self.groups.is_empty() {
                published.push(StepAction {
                    operation: BOSS_STATE_CHANGED,
                    params: vec![self.hp, SOLO_GROUP, client_sequence],
                });
            } else {
                self.recipient_sequences
                    .entry(step_sequence)
                    .or_default()
                    .push((player_index, client_sequence, group));
                for group in self.groups.values().copied().collect::<BTreeSet<_>>() {
                    published.push(StepAction {
                        operation: BOSS_STATE_CHANGED,
                        params: vec![self.hp, group],
                    });
                }
            }
        }
        if self.team_hp != previous_team_hp || self.enemy_finished.len() != previous_finished_count
        {
            published.push(self.battle_state_action());
        }
        self.last_rule_step = step_sequence;
        if self.groups.is_empty() {
            self.receipts.insert(client_sequence, actions.to_vec());
        } else {
            self.multiplayer_receipts
                .entry(player_index)
                .or_default()
                .insert(client_sequence, actions.to_vec());
        }
        self.append_actions(step_sequence, published);
        Ok(Some(applied))
    }

    pub fn timeout(&mut self, step_sequence: i32) -> RuleResult<bool> {
        self.check_step(step_sequence)?;
        if self.finished() || self.reduce_time_seconds == 0 {
            return Ok(false);
        }
        let elapsed_seconds = i64::from(step_sequence) * i64::from(STEP_DURATION_MS) / 1000;
        let overtime = (elapsed_seconds - self.reduce_time_seconds).max(0);
        let loss = overtime - self.overtime_hp_lost;
        if loss > 0 {
            self.last_rule_step = step_sequence;
            self.overtime_hp_lost = overtime;
            self.team_hp -= loss.min(i64::from(self.team_hp)) as i16;
            self.append_actions(step_sequence, vec![self.battle_state_action()]);
        }
        Ok(loss > 0)
    }

    fn check_step(&self, step_sequence: i32) -> RuleResult {
        RuleError::reject_if(step_sequence < self.last_rule_step, "卫戍协议领袖战推送序号无效")?;
        Ok(())
    }

    fn append_actions(&mut self, step_sequence: i32, actions: Vec<StepAction>) {
        if !actions.is_empty() {
            self.history
                .entry(step_sequence)
                .or_default()
                .extend(actions);
        }
    }

    fn at_group(&self, id: i32, group: i32, count: i32) -> bool {
        if let Some(&(current, transfers)) = self.transfers.get(&id) {
            return (current, transfers) == (group, count);
        }
        count == 0 && if self.enemy_ids.contains(&id) {
            self.enemy_groups.get(&id).copied().unwrap_or(SOLO_GROUP) == group
        } else {
            id > 0 && id & 255 == group && (id >> 8) & 255 > 0
        }
    }

    fn validate_action(&self, action: &StepAction, group: i32) -> RuleResult {
        let attacker_in_group = |instance_id, source, player| {
            if self.groups.is_empty() {
                return valid_attacker(instance_id, source, player);
            }
            instance_id >= -1
                && (0..=3).contains(&source)
                && (player == -1
                    || u8::try_from(player)
                        .ok()
                        .and_then(|player| self.groups.get(&player).copied())
                        == Some(group))
        };
        let belongs = |id: i32, count: i32| {
            self.at_group(id, group, count) || (count == 0 && self.transfers.contains_key(&id)
                && self.enemy_groups.get(&id).copied().unwrap_or(id & 255) == group)
        };
        let valid = match (action.operation, action.params.as_slice()) {
            (COST_BOSS_HP, [damage, attacker, source, player]) => {
                *damage > 0 && attacker_in_group(*attacker, *source, *player)
            }
            (ENEMY_KILLED, [id, escape_count, attacker, source, player]) => {
                (self.enemy_ids.contains(id) || self.transfers.contains_key(id))
                    && belongs(*id, *escape_count) && attacker_in_group(*attacker, *source, *player)
            }
            (ENEMY_ESCAPED, [id, escape_count]) => self.enemy_ids.contains(id) && belongs(*id, *escape_count),
            (SUMMONED_ENEMY_ESCAPED, [id, escape_count]) => {
                !self.enemy_ids.contains(id) && belongs(*id, *escape_count)
            }
            (CHARACTER_BATTLE_STATUS, [id, _, _]) => *id > 0,
            (ADD_BOND_LAYER, [id, bond, flag, add, total]) => {
                *id > 0 && u8::try_from(*bond).is_ok() && (0..=1).contains(flag)
                    && i16::try_from(*add).is_ok() && i16::try_from(*total).is_ok()
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(RuleError::bad_request("卫戍协议领袖战动作无效"))
        }
    }

    fn battle_state_action(&self) -> StepAction {
        StepAction {
            operation: BATTLE_STATE_CHANGED,
            params: vec![
                i32::from(self.team_hp),
                i32::try_from(self.enemy_finished.len()).unwrap_or(i32::MAX),
            ],
        }
    }
}

fn valid_attacker(instance_id: i32, source: i32, player: i32) -> bool {
    instance_id >= -1 && (0..=3).contains(&source) && (-1..=0).contains(&player)
}

pub mod hidden_boss {
    use serde::{Deserialize, Serialize};

    /// V3_1 supplies the bonus-round templates but leaves the entry thresholds server-side.
    #[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    pub struct HiddenBossGate {
        pub solo_min_active_bond_layers: Option<u32>,
        pub solo_min_remaining_hp: Option<u32>,
        pub multi_min_active_bond_layers: Option<u32>,
        pub multi_min_remaining_hp: Option<u32>,
    }

    impl HiddenBossGate {
        pub(in super::super) fn regulation_default() -> Self {
            Self {
                solo_min_active_bond_layers: Some(1200),
                solo_min_remaining_hp: Some(1),
                multi_min_active_bond_layers: Some(1200),
                multi_min_remaining_hp: Some(1),
            }
        }

        pub(in super::super) fn historical(activity: &str) -> Self {
            // 阈值来自 PRTS 的盟约上下半期记录，对应第 14 回合领袖获胜之后。
            let (solo, multi) = if activity == "act2autochess" {
                (351, 1201)
            } else {
                (301, 1001)
            };
            Self {
                solo_min_active_bond_layers: Some(solo),
                solo_min_remaining_hp: Some(2),
                multi_min_active_bond_layers: Some(multi),
                multi_min_remaining_hp: Some(2),
            }
        }

        pub fn eligible(&self, multiplayer: bool, active_bond_layers: i64, remaining_hp: i64) -> bool {
            let (layers, hp) = if multiplayer {
                (
                    self.multi_min_active_bond_layers,
                    self.multi_min_remaining_hp,
                )
            } else {
                (self.solo_min_active_bond_layers, self.solo_min_remaining_hp)
            };
            match (layers, hp) {
                (Some(layers), Some(hp)) => {
                    remaining_hp > 0
                        && remaining_hp >= i64::from(hp)
                        && active_bond_layers >= i64::from(layers)
                }
                _ => false,
            }
        }
    }
}
