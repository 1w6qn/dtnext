use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::RuleError;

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
const ADD_BOND_LAYER: u8 = 12;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepAction {
    pub operation: u8,
    pub params: Vec<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BossSimulation {
    pub hp: i32,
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
            team_hp: team_hp.max(0),
            history: BTreeMap::new(),
            enemy_finished: BTreeSet::new(),
            enemy_ids,
            summoned_enemies_escaped: BTreeSet::new(),
            receipts: BTreeMap::new(),
            reduce_time_seconds: reduce_time_seconds.max(0),
            overtime_hp_lost: 0,
            last_rule_step: 0,
            groups: BTreeMap::new(),
            enemy_groups: BTreeMap::new(),
            multiplayer_receipts: BTreeMap::new(),
            recipient_sequences: BTreeMap::new(),
            damage_by_seat: None,
        }
    }

    pub fn finished(&self) -> bool {
        self.hp == 0 || self.team_hp == 0
    }

    pub fn last_saved_step(&self) -> i32 {
        self.last_rule_step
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

    pub fn publish(
        &mut self,
        step_sequence: i32,
        actions: Vec<StepAction>,
    ) -> Result<(), RuleError> {
        self.check_step(step_sequence)?;
        self.append_actions(step_sequence, actions);
        Ok(())
    }

    pub fn apply(
        &mut self,
        player_index: u8,
        client_sequence: i32,
        step_sequence: i32,
        actions: &[StepAction],
    ) -> Result<(), RuleError> {
        let group = if self.groups.is_empty() {
            (player_index == 0).then_some(SOLO_GROUP)
        } else {
            self.groups.get(&player_index).copied()
        };
        if group.is_none() || client_sequence < 0 || client_sequence >= step_sequence {
            return Err(RuleError::bad_request("卫戍协议领袖战帧序号或座位无效"));
        }
        if actions.len() > 256 {
            return Err(RuleError::bad_request("卫戍协议领袖战单帧动作过多"));
        }
        let group = group.expect("validated boss group");
        let existing = if self.groups.is_empty() {
            self.receipts.get(&client_sequence)
        } else {
            self.multiplayer_receipts
                .get(&player_index)
                .and_then(|rows| rows.get(&client_sequence))
        };
        if let Some(received) = existing {
            return if received == actions {
                Ok(())
            } else {
                Err(RuleError::bad_request("卫戍协议领袖战帧与已接收内容冲突"))
            };
        }
        self.check_step(step_sequence)?;
        if self.finished() {
            return Err(RuleError::bad_request("卫戍协议领袖战已结束"));
        }
        for action in actions {
            self.validate_action(action, group)?;
        }

        let previous_hp = self.hp;
        let previous_team_hp = self.team_hp;
        let previous_finished_count = self.enemy_finished.len();
        let mut published = Vec::new();
        for action in actions {
            if self.finished() {
                break;
            }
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
                ENEMY_KILLED | ENEMY_ESCAPED if self.enemy_finished.insert(target) => {
                    if action.operation == ENEMY_ESCAPED {
                        self.team_hp -= 1;
                    }
                    published.push(StepAction {
                        operation: ENEMY_FINISHED,
                        params: vec![target],
                    });
                }
                SUMMONED_ENEMY_ESCAPED if self.summoned_enemies_escaped.insert(target) => {
                    self.team_hp -= 1;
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
        Ok(())
    }

    pub fn timeout(&mut self, step_sequence: i32) -> Result<bool, RuleError> {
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

    fn check_step(&self, step_sequence: i32) -> Result<(), RuleError> {
        if step_sequence < self.last_rule_step {
            return Err(RuleError::bad_request("卫戍协议领袖战推送序号无效"));
        }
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

    fn validate_action(&self, action: &StepAction, group: i32) -> Result<(), RuleError> {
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
        let belongs = |id| {
            self.enemy_ids.contains(id)
                && self
                    .enemy_groups
                    .get(id)
                    .is_none_or(|&owner| owner == group)
        };
        let valid = match (action.operation, action.params.as_slice()) {
            (COST_BOSS_HP, [damage, attacker, source, player]) => {
                *damage > 0 && attacker_in_group(*attacker, *source, *player)
            }
            (ENEMY_KILLED, [id, escape_count, attacker, source, player]) => {
                belongs(id) && *escape_count == 0 && attacker_in_group(*attacker, *source, *player)
            }
            (ENEMY_ESCAPED, [id, escape_count]) => belongs(id) && *escape_count == 0,
            (SUMMONED_ENEMY_ESCAPED, [id, escape_count]) => {
                // The client packs the enemy identifier, summon ordinal, then group.
                *id > 0
                    && (*id & 0xff) == group
                    && ((*id >> 8) & 0xff) > 0
                    && !self.enemy_ids.contains(id)
                    && *escape_count == 0
            }
            (CHARACTER_BATTLE_STATUS, [id, _, _]) => *id > 0,
            (ADD_BOND_LAYER, [id, bond, persistent, _, _]) => {
                *id > 0 && *bond >= 0 && (0..=1).contains(persistent)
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
