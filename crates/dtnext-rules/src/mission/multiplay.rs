use super::*;
use crate::battle::COMPLETE_STATE;
use crate::multiplay::content::{catalog, BattleCounters, Floor, KillScope, Stage, FAMILY, ID};

enum Objective<'a> {
    Clear {
        stage: &'a str,
        target: i64,
    },
    ClearWithEvent {
        stage: &'a str,
        units: &'a str,
        event: &'a str,
        count: i64,
    },
    KillEnemies {
        scope: &'a KillScope,
        enemies: &'a str,
        target: i64,
    },
}

impl<'a> Objective<'a> {
    fn from_mission(meta: &'a MissionDef) -> Option<Self> {
        let param = |i| param_at(meta, i);
        let positive = |i| param(i).parse::<i64>().ok().filter(|&count| count > 0);
        Some(match (meta.template.as_str(), param(0)) {
            ("CompleteAnyMulStage", "0") if param(2) == "3" && param(3) == ID => Self::Clear {
                stage: param(1),
                target: 1,
            },
            ("CompleteStageAct", "0") => Self::Clear {
                stage: param(1),
                target: positive(2)?,
            },
            ("CompleteStageCondition", "8") if param(1) == "3" => Self::ClearWithEvent {
                stage: param(2),
                units: param(3),
                event: param(4),
                count: positive(5)?,
            },
            ("StageWithEnemyKill", "2") => Self::KillEnemies {
                scope: catalog().kill_scopes.get(&meta.id)?,
                enemies: param(2),
                target: positive(1)?,
            },
            _ => return None,
        })
    }

    fn target(&self) -> i64 {
        match *self {
            Self::Clear { target, .. } | Self::KillEnemies { target, .. } => target,
            Self::ClearWithEvent { .. } => 1,
        }
    }

    fn battle_delta(
        &self,
        stage: &Stage,
        floor: Floor,
        won: bool,
        counters: &BattleCounters,
    ) -> i64 {
        match *self {
            Self::ClearWithEvent {
                stage: id,
                units,
                event,
                count,
            } => i64::from(won && stage.id == id && counters.count(units, event) >= count),
            Self::KillEnemies { scope, enemies, .. } if scope.matches(stage, floor, won) => {
                counters.count(enemies, "killed")
            }
            Self::Clear { .. } | Self::KillEnemies { .. } => 0,
        }
    }

    fn progress(&self, state: &mut PlayerState, previous: i64, battle_delta: i64) -> i64 {
        let value = match *self {
            Self::Clear { stage, .. } => {
                let cleared = state.get_i64(&["activity", FAMILY, ID, "stages", stage, "state"])
                    == Some(COMPLETE_STATE);
                state
                    .get_i64(&["activity", FAMILY, ID, "stages", stage, "completeTimes"])
                    .unwrap_or(0)
                    .max(i64::from(cleared))
            }
            _ => previous.saturating_add(battle_delta),
        };
        value.min(self.target()).max(previous)
    }
}

fn sync_missions(
    state: &mut PlayerState,
    pkg: &Package,
    progress: impl Fn(&Objective<'_>) -> i64,
) -> Result<(), RuleError> {
    let (group, missions) = activity_missions(pkg, ID)
        .ok_or_else(|| RuleError::internal("罗德岛防御协议缺少活动任务配置"))?;
    if !group_unlocked(state, &group) {
        return Ok(());
    }
    let group_path = ["mission", "missionGroups", ID];
    if !state.contains(&group_path) {
        state.set_i64(&group_path, 0)?;
    }
    for meta in &missions {
        if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
            || !conditions_met(state, pkg, meta)
        {
            continue;
        }
        let Some(objective) = Objective::from_mission(meta) else {
            continue;
        };
        let prior = progress_of(state, meta)
            .first()
            .map_or(0, |&(_, value)| value.max(0));
        let value = objective.progress(state, prior, progress(&objective));
        write_node(state, meta, MISSION_STATE_ACTIVE, objective.target(), value)?;
    }
    complete_rewardless_activity_group(state, ID, &group)
}

pub(crate) fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let catalog = catalog();
    if catalog.rewards_open(now) && catalog.entry_unlocked(state) {
        sync_missions(state, pkg, |_| 0)?;
    }
    Ok(())
}

pub(crate) fn record_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    stage: &Stage,
    floor: Floor,
    won: bool,
    counters: &BattleCounters,
) -> Result<(), RuleError> {
    let catalog = catalog();
    if catalog.battle_open(started_at) && catalog.entry_unlocked(state) {
        sync_missions(state, pkg, |objective| {
            objective.battle_delta(stage, floor, won, counters)
        })?;
    }
    Ok(())
}

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    request: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let catalog = catalog();
    if !catalog.rewards_open(now) || !catalog.entry_unlocked(state) {
        return Ok(out);
    }
    let (group, missions) = activity_missions(pkg, ID)
        .ok_or_else(|| RuleError::internal("罗德岛防御协议缺少活动任务配置"))?;
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, request, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            claim_one(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(super) fn claim_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    let catalog = catalog();
    if meta.mission_group != ID
        || !catalog.rewards_open(now)
        || !catalog.entry_unlocked(state)
        || !group.mission_ids.iter().any(|id| id == &meta.id)
        || !group_unlocked(state, group)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    let Some(objective) = Objective::from_mission(meta) else {
        return Ok(());
    };
    let previous = match state_of(state, &meta.ty, &meta.id) {
        MISSION_STATE_CLAIMED => return Ok(()),
        MISSION_STATE_ACTIVE => progress_of(state, meta)
            .first()
            .map_or(0, |&(_, value)| value.max(0)),
        _ => 0,
    };
    let target = objective.target();
    let value = objective.progress(state, previous, 0);
    if value < target {
        return Ok(());
    }

    let linked = catalog.linked_activity.as_str();
    let wallet_token = crate::act9d0::token(pkg, linked);
    let wallet_shop = pkg
        .record(ACTIVITY_TABLE, "BasicInfo", linked)
        .and_then(|row| row.str("TemplateShopId"));
    if meta.rewards.iter().any(|reward| {
        reward.item_type == "ACTIVITY_ITEM"
            && (wallet_token != Some(reward.id.as_str())
                || wallet_shop.is_none_or(str::is_empty)
                || !crate::act9d0::rewarding(pkg, linked, now))
    }) {
        return Err(RuleError::internal(
            "罗德岛防御协议缺少关联活动商店代币配置",
        ));
    }
    grant_mission_rewards(state, pkg, now, &meta.rewards, out, &meta.ty, v2)?;
    write_node(state, meta, MISSION_STATE_CLAIMED, target, value)?;
    out.changed = true;
    complete_rewardless_activity_group(state, ID, group)
}
