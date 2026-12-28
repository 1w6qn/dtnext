use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::activity::dyn_act::require_dyn_act_config;
use dtnext_rules_core::stage::{StandardBattleStage, STAGE_TABLE};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_rules_core::mission::{
    activity_missions_for_group, write_mission_node, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
    MissionDef,
};
use serde::Deserialize;
use crate::grant::grant_activity_rewards;
use crate::mission::{ActivityClaim, MissionOutcome};
use crate::reward_claim::Selection;

pub const ID: &str = "act1mainlinebp";
const KIND: &str = "MAINLINE_BP";
const TOKEN: &str = "act1mainlinebp_token_star";
const TIMELY_DROP: &str = "exDrop_act1mainlinebp";
const ACTIVITY_PATH: &[&str] = &["activity", KIND, ID];
const ARCHIVE_PATH: &[&str] = &["dnExt", "mainlineBp", ID];
const ENTRY_STAGE: &str = "main_01-10";
const EP11_FAVOR_STAGE: &str = "st_11-01";
const EP13_FAVOR_STAGE: &str = "st_13-01";
const PHASE_ONE_OPERATORS: &[&str] = &[
    "char_4039_horn",
    "char_4072_ironmn",
    "char_4087_ines",
    "char_4040_rockr",
    "char_4071_peper",
    "char_464_cement",
    "char_4041_chnut",
    "char_4062_totter",
    "char_491_humus",
];
const PHASE_TWO_OPERATORS: &[&str] = &[
    "char_4088_hodrer",
    "char_494_vendla",
    "char_4110_delphn",
    "char_4107_vrdant",
];

const LOCK: i64 = 0;
const UNLOCK: i64 = 1;
const OPEN: i64 = 2;
const CONFIRMED: i64 = 3;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Content {
    period_data_list: Vec<Period>,
    mission_group_map: BTreeMap<String, MissionGroup>,
    mile_stone_group_map: BTreeMap<String, MilestoneGroup>,
    bp_buff_data_list: Vec<Buff>,
    unlimit_bp_data_list: Vec<HonorReward>,
    ap_supply_out_of_date_dict: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Period {
    id: String,
    start_time: i64,
    end_time: i64,
    can_get_buff: bool,
    can_get_unlimit_bp: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MissionGroup {
    sort_id: i64,
    mission_id_list: Vec<String>,
    show_period_list: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MilestoneGroup {
    sort_id: i64,
    stage_id: Option<String>,
    get_period_list: Vec<String>,
    bp_data_list: Vec<Milestone>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Milestone {
    id: String,
    token_num: i64,
    reward: RewardBundle,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Buff {
    stage_id: Option<String>,
    bp_buff_percent: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HonorReward {
    token_num: i64,
    reward: Vec<RewardBundle>,
}

impl Content {
    fn load(package: &Package) -> RuleResult<Self> {
        serde_json::from_value(require_dyn_act_config(package, ID)?)
            .map_err(|error| RuleError::internal(format!("战备支援内容配置无效：{error}")))
    }

    fn period(&self, now: i64) -> Option<&Period> {
        self.period_data_list
            .iter()
            .find(|period| (period.start_time..=period.end_time).contains(&now))
    }

    fn missions(&self, package: &Package, period: &Period) -> RuleResult<Vec<MissionDef>> {
        let mut groups: Vec<_> = self.mission_group_map.values().collect();
        groups.sort_by_key(|group| group.sort_id);
        let mut definitions: BTreeMap<_, _> = activity_missions_for_group(package, ID)
            .into_iter()
            .map(|mission| (mission.id.clone(), mission))
            .collect();
        groups
            .into_iter()
            .filter(|group| group.show_period_list.contains(&period.id))
            .flat_map(|group| &group.mission_id_list)
            .map(|id| {
                definitions
                    .remove(id)
                    .ok_or_else(|| RuleError::internal(format!("战备支援任务缺少定义：{id}")))
            })
            .collect()
    }
}

pub fn active(package: &Package, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID)
        .is_some_and(|row| {
            row.i64("Type") == Some(37)
                && row.i64("StartTime").is_some_and(|start| now >= start)
                && row.i64("RewardEndTime").is_some_and(|end| now <= end)
        })
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    active(package, now) || (state.get(ACTIVITY_PATH).is_some() && ended(package, now))
}

fn ended(package: &Package, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID)
        .and_then(|row| row.i64("RewardEndTime"))
        .is_some_and(|end| end > 0 && now > end)
}

fn path(key: &str) -> [&str; 4] {
    ["activity", KIND, ID, key]
}

fn passed_standard(state: &mut PlayerState, stage: &str) -> bool {
    stage_cleared(state, stage)
        || stage
            .strip_prefix("main_")
            .is_some_and(|suffix| stage_cleared(state, &format!("tough_{suffix}")))
}

fn point_buff(state: &mut PlayerState, content: &Content) -> i64 {
    content
        .bp_buff_data_list
        .iter()
        .filter(|row| {
            row.stage_id
                .as_deref()
                .is_none_or(|stage| passed_standard(state, stage))
        })
        .map(|row| row.bp_buff_percent)
        .max()
        .unwrap_or(0)
}

fn mission_path(id: &str) -> [&str; 5] {
    ["mission", "missions", "ACTIVITY", id, "state"]
}

fn refresh_missions(state: &mut PlayerState, missions: &[MissionDef]) -> RuleResult {
    for mission in missions {
        if state.get_i64(&mission_path(&mission.id)) == Some(MISSION_STATE_CLAIMED) {
            continue;
        }
        let stage = mission
            .param
            .get(1)
            .ok_or_else(|| RuleError::internal(format!("战备支援任务缺少关卡：{}", mission.id)))?;
        let completed = match mission.template.as_str() {
            "CompleteMainStage" => passed_standard(state, stage),
            "CompleteAnyStage" => stage_cleared(state, stage),
            other => {
                return Err(RuleError::internal(format!(
                    "未知战备支援任务模板：{other}"
                )));
            }
        };
        write_mission_node(
            state,
            "ACTIVITY",
            &mission.id,
            MISSION_STATE_ACTIVE,
            1,
            i64::from(completed),
        )?;
    }
    Ok(())
}

fn reward_state(state: &mut PlayerState, id: &str) -> Option<i64> {
    state.get_i64(&["activity", KIND, ID, "rewardState", id])
}

fn set_reward_state(state: &mut PlayerState, id: &str, value: i64) -> RuleResult {
    state.set_i64(&["activity", KIND, ID, "rewardState", id], value)?;
    Ok(())
}

fn refresh_milestones(state: &mut PlayerState, content: &Content, period: &Period) -> RuleResult {
    let points = state.get_i64_or_zero(&path("milestonePoints"));
    let buff = if period.can_get_buff {
        point_buff(state, content)
    } else {
        0
    };
    state.set_i64(&path("milestoneBuff"), buff)?;
    for key in ["milestonePoints", "unconfirmedInfPoints", "nextRewardIndex"] {
        if state.get_i64(&path(key)).is_none() {
            state.set_i64(&path(key), 0)?;
        }
    }
    for group in content.mile_stone_group_map.values() {
        let in_claim = group.get_period_list.contains(&period.id);
        let stage_passed = group
            .stage_id
            .as_deref()
            .is_none_or(|stage| passed_standard(state, stage));
        for milestone in &group.bp_data_list {
            if reward_state(state, &milestone.id) == Some(CONFIRMED) {
                continue;
            }
            let value = if !in_claim {
                LOCK
            } else if stage_passed && points >= milestone.token_num {
                OPEN
            } else {
                UNLOCK
            };
            set_reward_state(state, &milestone.id, value)?;
        }
    }
    Ok(())
}

fn add_points(state: &mut PlayerState, count: i64) -> RuleResult {
    for key in ["milestonePoints", "unconfirmedInfPoints"] {
        let total = state.get_i64_or_zero(&path(key));
        state.set_i64(&path(key), total.saturating_add(count))?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !active(package, now) {
        if ended(package, now) {
            if let Some(activity) = state.get(ACTIVITY_PATH) {
                state.set_value(ARCHIVE_PATH, activity)?;
                state.remove_value_with_delta(ACTIVITY_PATH)?;
            }
        }
        return Ok(());
    }
    restore_activity(state)?;
    let content = Content::load(package)?;
    let period = some_or!(content.period(now), return Ok(()));
    refresh_missions(state, &content.missions(package, period)?)?;
    refresh_milestones(state, &content, period)
}

fn restore_activity(state: &mut PlayerState) -> RuleResult {
    if state.get(ACTIVITY_PATH).is_none() {
        if let Some(activity) = state.get(ARCHIVE_PATH) {
            state.set_value(ACTIVITY_PATH, activity)?;
            state.remove_value(ARCHIVE_PATH)?;
        }
    }
    Ok(())
}

pub(crate) fn on_story_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
) -> RuleResult {
    if stage.zone_id.starts_with("main_") {
        refresh(state, package, now)?;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct BattleBonus {
    pub active: bool,
    pub points: i64,
    favor_all: i64,
    favored: &'static [&'static str],
    new_operator_bonus: i64,
}

impl BattleBonus {
    pub(crate) fn favor_percent(&self, char_id: &str) -> i64 {
        self.favor_all
            + if self.favored.contains(&char_id) {
                50 + self.new_operator_bonus
            } else {
                0
            }
    }
}

fn drops_fragments(package: &Package, stage: &str) -> bool {
    let Some(list) = package
        .record(STAGE_TABLE, "TimelyTable", TIMELY_DROP)
        .and_then(|record| record.list("DropInfo"))
    else {
        return false;
    };
    (0..list.len()).any(|index| list.table(index).and_then(|row| row.str("Key")) == Some(stage))
}

pub(crate) fn settle_battle(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    now: i64,
    stage: &StandardBattleStage,
    ap: i64,
    three_stars: bool,
) -> RuleResult<BattleBonus> {
    if !(stage.zone_id.starts_with("main_") || stage.zone_id.starts_with("weekly_"))
        || !active(package, started_at)
    {
        return Ok(BattleBonus::default());
    }
    let content = Content::load(package)?;
    let period_at_start = some_or!(content.period(started_at), return Ok(BattleBonus::default()));
    let phase_two = period_at_start.can_get_buff;
    let eligible = stage.ap_cost > 0 && drops_fragments(package, &stage.stage_id);
    restore_activity(state)?;
    let mut bonus = BattleBonus {
        active: true,
        ..Default::default()
    };
    if eligible {
        if phase_two && three_stars && ap > 0 && stage_cleared(state, ENTRY_STAGE) {
            bonus.points = ap.saturating_mul(100 + point_buff(state, &content)) / 10;
            add_points(state, bonus.points)?;
        }
        if stage_cleared(state, EP11_FAVOR_STAGE) {
            bonus.favor_all = if phase_two { 50 } else { 30 };
        }
        if phase_two && stage_cleared(state, EP13_FAVOR_STAGE) {
            bonus.favor_all += 30;
        }
        bonus.favored = if phase_two {
            PHASE_TWO_OPERATORS
        } else {
            PHASE_ONE_OPERATORS
        };
        if phase_two {
            bonus.new_operator_bonus = 50;
        }
    }
    let period = content.period(now).unwrap_or(period_at_start);
    refresh_missions(state, &content.missions(package, period)?)?;
    refresh_milestones(state, &content, period)?;
    Ok(bonus)
}

pub(crate) fn fragment_item(count: i64) -> GrantedItem {
    GrantedItem {
        id: TOKEN.into(),
        count,
        ty: "ACTIVITY_ITEM".into(),
    }
}

pub(crate) fn claim_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    RuleError::reject_if(!active(package, now), "战备支援已关闭")?;
    let content = Content::load(package)?;
    let period = content.period(now).or_bad_request("战备支援未开放")?;
    let missions = content.missions(package, period)?;
    let mut prepared = state.fork();
    restore_activity(&mut prepared)?;
    refresh_missions(&mut prepared, &missions)?;
    let mut rewards = Vec::new();
    let mut claimed = Vec::new();
    let selection = Selection::missions(ID, claim);
    for mission in &missions {
        if selection.includes(&mission.id)
            && prepared.get_i64(&mission_path(&mission.id)) == Some(MISSION_STATE_ACTIVE)
            && prepared
                .get(&["mission", "missions", "ACTIVITY", &mission.id, "progress"])
                .and_then(|progress| progress[0]["value"].as_i64())
                == Some(1)
        {
            rewards.extend(mission.rewards.iter().cloned());
            claimed.push(&mission.id);
        }
    }
    let mut items = grant(&mut prepared, package, now, &content, &rewards)?;
    let points: i64 = rewards
        .iter()
        .filter(|row| row.id == TOKEN)
        .map(|row| row.count)
        .sum();
    if points > 0 {
        add_points(&mut prepared, points)?;
        items.insert(0, fragment_item(points));
    }
    if !claimed.is_empty() {
        prepared.record_rule("领取已完成的战备支援任务奖励");
    }
    for id in &claimed {
        prepared.set_i64(&mission_path(id), MISSION_STATE_CLAIMED)?;
    }
    refresh_milestones(&mut prepared, &content, period)?;
    *state = prepared;
    Ok(MissionOutcome {
        changed: !claimed.is_empty(),
        reward_items: items.iter().map(GrantedItem::to_json).collect(),
        items,
        ..MissionOutcome::default()
    })
}

fn grant(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    content: &Content,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<GrantedItem>> {
    RuleError::internal_if(
        rewards.iter().any(|row| row.id.is_empty() || row.count <= 0 || row.item_type == "NONE"),
        "战备支援奖励配置无效",
    )?;
    let items: Vec<_> = rewards
        .iter()
        .filter(|row| row.id != TOKEN)
        .cloned()
        .collect();
    grant_activity_rewards(
        state,
        package,
        now,
        ID,
        &items,
        Some(&content.ap_supply_out_of_date_dict),
    )
}

pub struct Rewards {
    pub reward: Vec<Value>,
}

pub struct RewardAll {
    pub activity_id: String,
    pub inf_milestone_cnt: i64,
}

pub fn reward_all(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RewardAll,
) -> RuleResult<Rewards> {
    claim(player.state, package, now, &command.activity_id, Claim::All(command.inf_milestone_cnt))
}

pub struct RewardInf {
    pub activity_id: String,
    pub inf_milestone_cnt: i64,
}

pub fn reward_inf(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RewardInf,
) -> RuleResult<Rewards> {
    claim(player.state, package, now, &command.activity_id, Claim::Infinite(command.inf_milestone_cnt))
}

pub struct RewardMilestone {
    pub activity_id: String,
    pub milestone_id: String,
}

pub fn reward_milestone(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RewardMilestone,
) -> RuleResult<Rewards> {
    claim(player.state, package, now, &command.activity_id, Claim::Milestone(&command.milestone_id))
}

enum Claim<'a> {
    Milestone(&'a str),
    All(i64),
    Infinite(i64),
}

fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    claim: Claim<'_>,
) -> RuleResult<Rewards> {
    RuleError::reject_if(activity_id != ID || !active(package, now), "战备支援未开放")?;
    let content = Content::load(package)?;
    let period = content.period(now).or_bad_request("战备支援未开放")?;
    RuleError::reject_if(!period.can_get_unlimit_bp, "战备支援里程碑尚未开放领取")?;
    let mut prepared = state.fork();
    restore_activity(&mut prepared)?;
    refresh_milestones(&mut prepared, &content, period)?;
    let mut rewards = Vec::new();
    let (selection, honor_count) = match claim {
        Claim::Milestone(id) => (Some(Selection::One(id)), None),
        Claim::All(count) => (Some(Selection::All), Some(count)),
        Claim::Infinite(count) => (None, Some(count)),
    };
    if let Some(selection) = selection {
        let mut groups: Vec<_> = content.mile_stone_group_map.values().collect();
        groups.sort_by_key(|group| group.sort_id);
        for row in groups.into_iter().flat_map(|group| &group.bp_data_list) {
            if selection.includes(&row.id) && reward_state(&mut prepared, &row.id) == Some(OPEN) {
                rewards.push(row.reward.clone());
                set_reward_state(&mut prepared, &row.id, CONFIRMED)?;
            }
        }
        if !rewards.is_empty() {
            prepared.record_rule("领取已开放的战备支援里程碑");
        }
    }
    if let Some(count) = honor_count {
        collect_honor_rewards(
            &mut prepared,
            &content.unlimit_bp_data_list,
            count,
            &mut rewards,
        )?;
    }
    let items = grant(&mut prepared, package, now, &content, &rewards)?;
    *state = prepared;
    Ok(Rewards { reward: items.iter().map(GrantedItem::to_json).collect() })
}

fn collect_honor_rewards(
    state: &mut PlayerState,
    cycle: &[HonorReward],
    count: i64,
    rewards: &mut Vec<RewardBundle>,
) -> RuleResult {
    if count == 0 {
        return Ok(());
    }
    RuleError::reject_if(count < 0, "战备支援荣耀奖励数量无效")?;
    RuleError::internal_if(
        cycle.is_empty() || cycle.iter().any(|row| row.token_num <= 0 || row.reward.is_empty()),
        "战备支援荣耀奖励周期无效",
    )?;
    let cycle_len = cycle.len() as i64;
    let start = state.get_i64_or_zero(&path("nextRewardIndex"))
        .rem_euclid(cycle_len);
    let points = state.get_i64_or_zero(&path("unconfirmedInfPoints"));
    let full_cycles = count.div_euclid(cycle_len);
    let tail = count.rem_euclid(cycle_len);
    let mut cost = 0i64;
    for offset in 0..cycle_len {
        let row = &cycle[((start + offset) % cycle_len) as usize];
        let quantity = full_cycles + i64::from(offset < tail);
        cost = cost.saturating_add(row.token_num.saturating_mul(quantity));
        if quantity > 0 {
            for reward in &row.reward {
                let mut reward = reward.clone();
                reward.count = reward.count.saturating_mul(quantity);
                rewards.push(reward);
            }
        }
    }
    RuleError::reject_if(cost > points, "战备支援荣耀奖励点数不足")?;
    state.set_i64(&path("unconfirmedInfPoints"), points - cost)?;
    state.set_i64(&path("nextRewardIndex"), (start + tail) % cycle_len)?;
    state.record_rule("扣除战备支援荣耀点数并推进奖励周期");
    Ok(())
}
