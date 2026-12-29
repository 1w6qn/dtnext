use std::collections::{BTreeMap, BTreeSet};
use anyhow::{Context, ensure};
use dtnext_rules_core::mission::{
    saved_value_at, state_of, write_mission_node, ACTIVITY_MISSION_TYPE as BUCKET,
    MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MISSION_STATE_LOCKED,
};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;
use super::{balance, check_entry, currency_bundle, is_unlocked, rune_bits, set_balance};
use super::{COIN_ID, DAY_SECONDS, PT_ID};
use super::native::{Window, number, rows, text};
use crate::mission::ActivityClaim;
use crate::reward_claim::Selection;
use crate::rune::{Rotation, Stage, StageKind, Tables, ACTIVITY_ID, LAST_BATTLE_DAY};

const PERMANENT_GROUP: &str = "archive:beta:missions:season";
pub(super) const RUNE_MISSION_TEMPLATE: &str = "ArchiveRuneStageWithRunes";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::modes::rune) struct Progression {
    pub(in crate::modes::rune) unlock_costs: [i64; 3],
    daily_challenge: Rewards,
    daily_attempt: Rewards,
    daily_clear: Rewards,
    daily_risk: Vec<Tier>,
    permanent_risk: Vec<Tier>,
    permanent_unlocks: Vec<Tier>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::modes::rune) struct Challenge {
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
            Self::Unlock(target) => *target,
            Self::Attempt | Self::Clear | Self::Risk(_) | Self::Runes { .. } => 1,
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
    previous: Vec<String>,
}

impl Mission {
    fn active(&self, day: u8) -> bool {
        (self.from..=self.through).contains(&day)
    }
}

pub(super) fn native(
    data: &Value,
    window: Window,
    stages: &BTreeMap<String, Stage>,
) -> anyhow::Result<Vec<Mission>> {
    let mut groups = BTreeMap::new();
    for group in rows(data, "missionGroup")? {
        let group_id = text(group, "id")?;
        let (from, through) = window.days(number(group, "startTs")?, number(group, "endTs")?)?;
        for id in rows(group, "missionIds")? {
            let id = id.as_str().context("初代合约任务组成员标识非法")?;
            ensure!(groups.insert(id, (group_id, from, through)).is_none(), "初代合约任务重复入组 {id}");
        }
    }
    let mut missions = Vec::new();
    for row in rows(data, "missionData")? {
        let id = text(row, "id")?;
        let (group, from, through) = groups.remove(id)
            .with_context(|| format!("初代合约任务 {id} 未编入任务组"))?;
        ensure!(row.field_str("missionGroup").filter(|v| !v.is_empty()).is_none_or(|v| v == group),
            "初代合约任务 {id} 与任务组不匹配");
        let params = rows(row, "param")?;
        let description = text(row, "description")?;
        let unlock = description.contains("解锁") && description.contains("合约");
        let stage = params.get(1).and_then(Value::as_str).and_then(|s| stages.get(s))
            .or_else(|| stages.values().find(|s| unlock && s.kind == StageKind::Permanent))
            .with_context(|| format!("初代合约任务 {id} 的关卡不存在"))?;
        let threshold = |index: usize| -> anyhow::Result<i64> {
            params.get(index).and_then(Value::as_str).and_then(|n| n.parse().ok())
                .filter(|n| *n > 0).with_context(|| format!("初代合约任务 {id} 缺少目标值"))
        };
        // 客户端用 showRuneMissionList 识别指定合约任务，param[1] 为关卡，后续为组合。
        let goal = if data["showRuneMissionList"].as_array().is_some_and(|list| list.contains(&row["template"])) {
            let ids: Vec<_> = params.iter().skip(2).filter_map(Value::as_str)
                .flat_map(|value| value.split('^')).map(str::to_owned).collect();
            validate_runes(stage, from, &ids)?;
            Goal::Runes {
                ids,
                allow_support: !data["useBenefitMissionDict"][id].as_bool()
                    .with_context(|| format!("初代合约指定任务 {id} 缺少支援限制"))?,
            }
        } else if unlock {
            Goal::Unlock(threshold(0)?)
        } else if description.contains("危机等级") {
            Goal::Risk(threshold(if params.len() > 2 { 2 } else { 0 })?)
        } else if description.contains("尝试") {
            Goal::Attempt
        } else if description.contains("完成") || description.contains("通关") {
            Goal::Clear
        } else {
            anyhow::bail!("无法识别初代合约任务 {id} 的目标：{description}");
        };
        let mut reward = Rewards { coin: 0, pt: 0 };
        for bundle in rows(row, "rewards")? {
            let amount = number(bundle, "count")?;
            let balance = match text(bundle, "id")? {
                COIN_ID => &mut reward.coin,
                PT_ID => &mut reward.pt,
                other => anyhow::bail!("初代合约任务 {id} 奖励币种非法 {other}"),
            };
            ensure!(amount > 0, "初代合约任务 {id} 奖励数量非法");
            *balance = balance.checked_add(amount).context("初代合约奖励溢出")?;
        }
        ensure!(reward.valid(), "初代合约任务 {id} 奖励无效");
        let previous = row["preMissionIds"].as_array().into_iter().flatten()
            .map(|v| v.as_str().map(str::to_owned).context("初代合约前置任务标识非法"))
            .collect::<anyhow::Result<_>>()?;
        missions.push(Mission {
            id: id.into(), group: group.into(), stage: stage.stage_id.clone(), from, through,
            goal, reward, previous,
        });
    }
    ensure!(groups.is_empty() && !missions.is_empty(), "初代合约原生任务表不完整");
    // 同一批领取允许前置和后继一同完成，不能依赖内容表的物理行序。
    let mut ordered = Vec::with_capacity(missions.len());
    let mut known = BTreeSet::new();
    while !missions.is_empty() {
        let index = missions.iter().position(|m| m.previous.iter().all(|id| known.contains(id)))
            .context("初代合约前置任务缺失或成环")?;
        let mission = missions.remove(index);
        known.insert(mission.id.clone());
        ordered.push(mission);
    }
    Ok(ordered)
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
                previous: (name == "clear").then(|| format!("{group}:attempt")).into_iter().collect(),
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
            previous: Vec::new(),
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
    let mut previous = Vec::new();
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
        previous = vec![id];
    }
    Ok(())
}

fn mission_value(state: &mut PlayerState, mission: &Mission) -> i64 {
    let Goal::Risk(level) = mission.goal else {
        return saved_value_at(state, BUCKET, &mission.id);
    };
    let Some(rows) = state.get(&["mission", "missions", BUCKET, &mission.id, "progress"]) else {
        return 0;
    };
    let value = rows[0].field_i64("value").unwrap_or(0);
    // 旧自定义目录以危机等级计进度，低于门槛的分数不能当成一次达标。
    if rows[0].field_i64("target").is_some_and(|target| target > 1) {
        return i64::from(value >= level);
    }
    value
}

fn available(state: &mut PlayerState, mission: &Mission) -> bool {
    mission
        .previous
        .iter()
        .all(|id| state_of(state, BUCKET, id) == MISSION_STATE_CLAIMED)
}

fn write_progress(state: &mut PlayerState, mission: &Mission, value: i64) -> RuleResult {
    if state_of(state, BUCKET, &mission.id) == MISSION_STATE_CLAIMED {
        if matches!(mission.goal, Goal::Risk(_)) {
            write_mission_node(state, BUCKET, &mission.id, MISSION_STATE_CLAIMED, 1, 1)?;
        }
        return Ok(());
    }
    let status = if available(state, mission) {
        MISSION_STATE_ACTIVE
    } else {
        MISSION_STATE_LOCKED
    };
    let next = value
        .max(mission_value(state, mission))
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

pub(super) fn refresh(state: &mut PlayerState, tables: &Tables, day: u8) -> RuleResult {
    let missions = &tables.economy.missions;
    let mut groups = BTreeSet::new();
    for mission in missions.iter().filter(|mission| mission.active(day)) {
        write_progress(state, mission, 0)?;
        groups.insert(mission.group.as_str());
    }
    for group in groups {
        // 常驻组含次周才开放的挑战，首周领完当前任务时仍未完成整组。
        let complete = missions.iter().filter(|mission| mission.group == group)
            .all(|mission| state_of(state, BUCKET, &mission.id) == MISSION_STATE_CLAIMED);
        state.set_i64(&["mission", "missionGroups", group], i64::from(complete))?;
    }
    Ok(())
}

pub(in crate::modes::rune) struct BattleProgress<'a> {
    pub day: u8,
    pub stage_id: &'a str,
    pub runes: &'a [String],
    pub complete_state: i64,
    pub score: Option<i64>,
    pub has_assist: bool,
}

pub(in crate::modes::rune) fn advance_battle(
    state: &mut PlayerState,
    tables: &Tables,
    progress: BattleProgress<'_>,
) -> RuleResult {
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
            Goal::Clear => i64::from(rank_passed(progress.complete_state)),
            Goal::Risk(level) => i64::from(progress.score.is_some_and(|score| score >= *level)),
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
) -> RuleResult {
    let bits = rune_bits(state, stage);
    let count = stage
        .runes
        .iter()
        .filter(|rune| rune.needs_purchase && is_unlocked(bits, stage, rune))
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
    now: i64,
    claim: ActivityClaim<'_>,
) -> RuleResult<Vec<Value>> {
    let day = tables.battle_day(now)?;
    check_entry(state, ACTIVITY_ID)?;
    let mut active: Vec<_> = tables.economy.missions.iter().filter(|mission| mission.active(day)).collect();
    let selection = match claim {
        ActivityClaim::Group(group) => {
            active.retain(|mission| mission.group == group);
            RuleError::reject_if(active.is_empty(), "初代危机合约任务组不在当前周期")?;
            Selection::All
        }
        claim => Selection::missions(ACTIVITY_ID, claim),
    };
    selection.require(|id| active.iter().any(|mission| mission.id == id), "初代危机合约任务不在当前周期")?;
    let mut totals = Rewards { coin: 0, pt: 0 };
    let mut receivable = BTreeSet::new();
    let mut earned = Vec::new();
    for mission in active
        .into_iter()
        .filter(|mission| selection.includes(&mission.id))
    {
        if state_of(state, BUCKET, &mission.id) != MISSION_STATE_CLAIMED
            && mission.previous.iter().all(|id| {
                receivable.contains(id.as_str()) || state_of(state, BUCKET, id) == MISSION_STATE_CLAIMED
            })
            && mission_value(state, mission) >= mission.goal.target()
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
    let coin = balance(state, "coin").checked_add(totals.coin).or_internal("合约赏金余额溢出")?;
    let pt = balance(state, "pt").checked_add(totals.pt).or_internal("行动协议余额溢出")?;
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
    super::refresh(state, tables, now)?;
    state.record_rule("领取当前周期已完成的危机合约任务奖励");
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
            Goal::Risk(level) => {
                params[0] = level.to_string();
                format!("在指定行动地点以至少危机等级 {level} 完成行动")
            }
            Goal::Unlock(count) => format!("累计解锁 {count} 个常驻合约"),
            Goal::Runes { ids, .. } => {
                template = RUNE_MISSION_TEMPLATE;
                params.push(ids.join("^"));
                "选用指定合约并完成行动".to_string()
            }
        };
        support.insert(mission.id.clone(), json!(!mission.goal.allows_support()));
        data.push(json!({
            "id": mission.id, "type": BUCKET, "sortId": index, "description": description,
            "itemBgType": "COMMON", "missionGroup": mission.group, "param": params, "template": template,
            "preMissionIds": mission.previous, "unlockParam": [], "rewards": mission.reward.items(),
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
