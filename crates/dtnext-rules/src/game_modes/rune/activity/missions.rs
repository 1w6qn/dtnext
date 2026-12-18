use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::mission::{
    write_mission_node, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{balance, check_entry, currency_bundle, is_unlocked, set_balance};
use super::{COIN_ID, DAY_SECONDS, PT_ID};
use crate::mission::ActivityClaim;
use crate::rune::{Rotation, Stage, StageKind, Tables, ACTIVITY_ID, LAST_BATTLE_DAY};
use crate::RuleError;

const BUCKET: &str = "ACTIVITY";
const PERMANENT_GROUP: &str = "archive:beta:missions:season";
pub(super) const RUNE_MISSION_TEMPLATE: &str = "ArchiveRuneStageWithRunes";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::game_modes::rune) struct Progression {
    pub(super) unlock_costs: [i64; 3],
    daily_challenge: Rewards,
    daily_attempt: Rewards,
    daily_clear: Rewards,
    daily_risk: Vec<Tier>,
    permanent_risk: Vec<Tier>,
    permanent_unlocks: Vec<Tier>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::game_modes::rune) struct Challenge {
    id: String,
    stage_id: String,
    rune_ids: Vec<String>,
    unlock_day: u8,
    reward: ChallengeReward,
}

#[derive(Debug, Deserialize)]
struct ChallengeReward {
    count: i64,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct Rewards {
    #[serde(default)]
    coin: i64,
    #[serde(default)]
    pt: i64,
}

impl Rewards {
    fn valid(self) -> bool {
        (0..=i64::from(i32::MAX)).contains(&self.coin)
            && (0..=i64::from(i32::MAX)).contains(&self.pt)
            && (self.coin > 0 || self.pt > 0)
    }

    fn items(self) -> Vec<Value> {
        [(PT_ID, self.pt), (COIN_ID, self.coin)]
            .into_iter()
            .filter(|(_, count)| *count > 0)
            .map(|(id, count)| currency_bundle(id, count))
            .collect()
    }
}

#[derive(Debug, Deserialize)]
struct Tier {
    target: i64,
    #[serde(flatten)]
    reward: Rewards,
}

#[derive(Debug, Clone)]
enum Goal {
    Attempt,
    Clear,
    Risk(i64),
    Unlock(i64),
    Runes {
        ids: Vec<String>,
        allow_support: bool,
    },
}

impl Goal {
    fn target(&self) -> i64 {
        match self {
            Self::Risk(target) | Self::Unlock(target) => *target,
            Self::Attempt | Self::Clear | Self::Runes { .. } => 1,
        }
    }

    fn allows_support(&self) -> bool {
        matches!(
            self,
            Self::Attempt
                | Self::Clear
                | Self::Runes {
                    allow_support: true,
                    ..
                }
        )
    }
}

#[derive(Debug, Clone)]
pub(super) struct Mission {
    id: String,
    group: String,
    stage: String,
    from: u8,
    through: u8,
    goal: Goal,
    reward: Rewards,
    previous: Option<String>,
}

impl Mission {
    fn active(&self, day: u8) -> bool {
        (self.from..=self.through).contains(&day)
    }
}

pub(super) fn build(
    stages: &BTreeMap<String, Stage>,
    rotations: &[Rotation],
    challenges: Vec<Challenge>,
    progression: Progression,
) -> anyhow::Result<Vec<Mission>> {
    let mut out = Vec::new();
    for rotation in rotations {
        let from = *rotation.days.iter().min().expect("validated rotation");
        let through = *rotation.days.iter().max().expect("validated rotation");
        let stage = &stages[&rotation.stage_id];
        validate_runes(stage, from, &rotation.challenge_ids)?;
        let group = format!("archive:beta:missions:{from}");
        for (name, goal, reward) in [
            (
                "challenge",
                Goal::Runes {
                    ids: rotation.challenge_ids.clone(),
                    allow_support: true,
                },
                progression.daily_challenge,
            ),
            ("attempt", Goal::Attempt, progression.daily_attempt),
            ("clear", Goal::Clear, progression.daily_clear),
        ] {
            out.push(Mission {
                id: format!("{group}:{name}"),
                group: group.clone(),
                stage: stage.stage_id.clone(),
                from,
                through,
                goal,
                reward,
                previous: (name == "clear").then(|| format!("{group}:attempt")),
            });
        }
        add_tiers(
            &mut out,
            stage,
            &group,
            from,
            through,
            "risk",
            &progression.daily_risk,
            Goal::Risk,
        )?;
    }
    let permanent: Vec<_> = stages
        .values()
        .filter(|stage| stage.kind == StageKind::Permanent)
        .collect();
    anyhow::ensure!(permanent.len() == 1, "初代危机合约应有一张常驻关卡");
    let stage = permanent[0];
    add_tiers(
        &mut out,
        stage,
        PERMANENT_GROUP,
        1,
        LAST_BATTLE_DAY,
        "risk",
        &progression.permanent_risk,
        Goal::Risk,
    )?;
    add_tiers(
        &mut out,
        stage,
        PERMANENT_GROUP,
        1,
        LAST_BATTLE_DAY,
        "unlock",
        &progression.permanent_unlocks,
        Goal::Unlock,
    )?;
    for challenge in challenges {
        anyhow::ensure!(
            challenge.stage_id == stage.stage_id,
            "初代危机合约挑战关卡非法"
        );
        validate_runes(stage, challenge.unlock_day, &challenge.rune_ids)?;
        out.push(Mission {
            id: challenge.id,
            group: PERMANENT_GROUP.to_string(),
            stage: challenge.stage_id,
            from: challenge.unlock_day,
            through: LAST_BATTLE_DAY,
            goal: Goal::Runes {
                ids: challenge.rune_ids,
                allow_support: false,
            },
            reward: Rewards {
                coin: challenge.reward.count,
                pt: 0,
            },
            previous: None,
        });
    }
    let mut ids = BTreeSet::new();
    anyhow::ensure!(
        out.iter()
            .all(|mission| mission.reward.valid() && ids.insert(mission.id.as_str())),
        "初代危机合约任务奖励或标识非法"
    );
    Ok(out)
}

fn validate_runes(stage: &Stage, day: u8, ids: &[String]) -> anyhow::Result<()> {
    let mut groups = BTreeSet::new();
    anyhow::ensure!(
        !ids.is_empty()
            && ids.iter().all(|id| stage.runes.iter().any(|rune| {
                rune.id == *id
                    && !rune.assist
                    && super::is_released(rune, day)
                    && groups.insert(rune.group.as_str())
            })),
        "初代危机合约任务的指定合约非法"
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_tiers(
    out: &mut Vec<Mission>,
    stage: &Stage,
    group: &str,
    from: u8,
    through: u8,
    lane: &str,
    tiers: &[Tier],
    goal: fn(i64) -> Goal,
) -> anyhow::Result<()> {
    let mut previous = None;
    let mut target = 0;
    for tier in tiers {
        anyhow::ensure!(tier.target > target, "初代危机合约任务目标未递增");
        target = tier.target;
        let id = format!("{group}:{lane}:{target}");
        out.push(Mission {
            id: id.clone(),
            group: group.to_string(),
            stage: stage.stage_id.clone(),
            from,
            through,
            goal: goal(target),
            reward: tier.reward,
            previous,
        });
        previous = Some(id);
    }
    Ok(())
}

fn mission_state(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["mission", "missions", BUCKET, id, "state"])
        .unwrap_or(0)
}

fn mission_value(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get(&["mission", "missions", BUCKET, id, "progress"])
        .and_then(|progress| progress.get(0)?.get("value")?.as_i64())
        .unwrap_or(0)
}

fn available(state: &mut PlayerState, mission: &Mission) -> bool {
    mission
        .previous
        .as_deref()
        .is_none_or(|id| mission_state(state, id) == MISSION_STATE_CLAIMED)
}

fn write_progress(state: &mut PlayerState, mission: &Mission, value: i64) -> Result<(), RuleError> {
    if mission_state(state, &mission.id) == MISSION_STATE_CLAIMED {
        return Ok(());
    }
    let status = if available(state, mission) {
        MISSION_STATE_ACTIVE
    } else {
        1
    };
    let next = value
        .max(mission_value(state, &mission.id))
        .min(mission.goal.target());
    write_mission_node(
        state,
        BUCKET,
        &mission.id,
        status,
        mission.goal.target(),
        next,
    )?;
    Ok(())
}

pub(super) fn refresh(state: &mut PlayerState, tables: &Tables, day: u8) -> Result<(), RuleError> {
    for mission in tables
        .economy
        .missions
        .iter()
        .filter(|mission| mission.active(day))
    {
        write_progress(state, mission, 0)?;
    }
    Ok(())
}

pub(in crate::game_modes::rune) struct BattleProgress<'a> {
    pub day: u8,
    pub stage_id: &'a str,
    pub runes: &'a [String],
    pub complete_state: i64,
    pub score: Option<i64>,
    pub has_assist: bool,
}

pub(in crate::game_modes::rune) fn advance_battle(
    state: &mut PlayerState,
    tables: &Tables,
    progress: BattleProgress<'_>,
) -> Result<(), RuleError> {
    for mission in tables
        .economy
        .missions
        .iter()
        .filter(|mission| mission.stage == progress.stage_id && mission.active(progress.day))
    {
        if progress.has_assist && !mission.goal.allows_support() {
            continue;
        }
        let value = match &mission.goal {
            Goal::Attempt => 1,
            Goal::Clear => i64::from(progress.complete_state >= 2),
            Goal::Risk(_) => progress.score.unwrap_or(0),
            Goal::Runes { ids, .. } => i64::from(
                progress.complete_state == 3 && ids.iter().all(|id| progress.runes.contains(id)),
            ),
            Goal::Unlock(_) => continue,
        };
        write_progress(state, mission, value)?;
    }
    Ok(())
}

pub(super) fn record_unlock(
    state: &mut PlayerState,
    tables: &Tables,
    stage: &Stage,
    day: u8,
) -> Result<(), RuleError> {
    let count = stage
        .runes
        .iter()
        .filter(|rune| rune.needs_purchase && is_unlocked(state, stage, rune))
        .count() as i64;
    for mission in tables.economy.missions.iter().filter(|mission| {
        mission.stage == stage.stage_id
            && mission.active(day)
            && matches!(mission.goal, Goal::Unlock(_))
    }) {
        write_progress(state, mission, count)?;
    }
    Ok(())
}

pub fn claim(
    state: &mut PlayerState,
    tables: &Tables,
    claim: ActivityClaim<'_>,
) -> Result<Vec<Value>, RuleError> {
    let day = tables.battle_day()?;
    check_entry(state, ACTIVITY_ID)?;
    let active: Vec<_> = tables
        .economy
        .missions
        .iter()
        .filter(|mission| mission.active(day))
        .collect();
    let mut selected = BTreeSet::new();
    match claim {
        ActivityClaim::Single(mission_id) => {
            selected.insert(mission_id);
        }
        ActivityClaim::List(ids) => selected.extend(ids.iter().map(String::as_str)),
        ActivityClaim::Group(group) => {
            selected.extend(
                active
                    .iter()
                    .filter(|mission| mission.group == group)
                    .map(|mission| mission.id.as_str()),
            );
            if selected.is_empty() {
                return Err(RuleError::bad_request("初代危机合约任务组不在当前周期"));
            }
        }
    }
    if selected
        .iter()
        .any(|id| !active.iter().any(|mission| mission.id == *id))
    {
        return Err(RuleError::bad_request("初代危机合约任务不在当前周期"));
    }
    let mut totals = Rewards { coin: 0, pt: 0 };
    let mut receivable = BTreeSet::new();
    let mut earned = Vec::new();
    for mission in active
        .into_iter()
        .filter(|mission| selected.contains(mission.id.as_str()))
    {
        if mission_state(state, &mission.id) != MISSION_STATE_CLAIMED
            && (available(state, mission)
                || mission
                    .previous
                    .as_deref()
                    .is_some_and(|id| receivable.contains(id)))
            && mission_value(state, &mission.id) >= mission.goal.target()
        {
            totals.coin += mission.reward.coin;
            totals.pt += mission.reward.pt;
            receivable.insert(mission.id.as_str());
            earned.push(mission);
        }
    }
    if earned.is_empty() {
        return Ok(Vec::new());
    }
    let coin = balance(state, "coin")
        .checked_add(totals.coin)
        .ok_or_else(|| RuleError::internal("合约赏金余额溢出"))?;
    let pt = balance(state, "pt")
        .checked_add(totals.pt)
        .ok_or_else(|| RuleError::internal("行动协议余额溢出"))?;
    set_balance(state, "coin", coin)?;
    set_balance(state, "pt", pt)?;
    for mission in earned {
        write_mission_node(
            state,
            BUCKET,
            &mission.id,
            MISSION_STATE_CLAIMED,
            mission.goal.target(),
            mission.goal.target(),
        )?;
    }
    super::refresh(state, tables)?;
    let mut items = totals.items();
    for item in &mut items {
        item["charGet"] = Value::Null;
    }
    Ok(items)
}

pub(super) fn detail(
    missions: &[Mission],
    day_one: i64,
) -> (Vec<Value>, Vec<Value>, Map<String, Value>) {
    let mut data = Vec::new();
    let mut groups = BTreeMap::<&str, Vec<&Mission>>::new();
    let mut support = Map::new();
    for (index, mission) in missions.iter().enumerate() {
        groups.entry(&mission.group).or_default().push(mission);
        let mut params = vec![mission.goal.target().to_string(), mission.stage.clone()];
        let mut template = "";
        let description = match &mission.goal {
            Goal::Attempt => "在指定行动地点尝试一次行动".to_string(),
            Goal::Clear => "在指定行动地点完成一次行动".to_string(),
            Goal::Risk(level) => format!("在指定行动地点以至少危机等级 {level} 完成行动"),
            Goal::Unlock(count) => format!("累计解锁 {count} 个常驻合约"),
            Goal::Runes { ids, .. } => {
                template = RUNE_MISSION_TEMPLATE;
                params.push(ids.join("^"));
                "选用指定合约并完成行动".to_string()
            }
        };
        support.insert(mission.id.clone(), json!(!mission.goal.allows_support()));
        let pre: Vec<_> = mission.previous.iter().collect();
        data.push(json!({
            "id": mission.id, "type": BUCKET, "sortId": index, "description": description,
            "itemBgType": "COMMON", "missionGroup": mission.group, "param": params, "template": template,
            "preMissionIds": pre, "unlockParam": [], "rewards": mission.reward.items(),
            "countEndTs": day_one + i64::from(mission.through) * DAY_SECONDS,
        }));
    }
    let groups = groups.into_iter().map(|(id, missions)| {
        let first = missions[0];
        json!({
            "id": id, "title": if id == PERMANENT_GROUP { "长期危机任务" } else { "紧急危机任务" },
            "type": BUCKET, "missionIds": missions.iter().map(|mission| &mission.id).collect::<Vec<_>>(),
            "rewards": [], "period": [],
            "startTs": day_one + i64::from(first.from - 1) * DAY_SECONDS
                + if first.from == 1 { DAY_SECONDS / 2 } else { 0 },
            "endTs": day_one + i64::from(first.through) * DAY_SECONDS,
        })
    }).collect();
    (data, groups, support)
}
