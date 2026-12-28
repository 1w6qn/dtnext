use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::reward::replicate_furniture;
use crate::PlayerEdit;
use crate::activities::shared::window;
use crate::activities::shared::sidestory;
use crate::grant::grant_rewards_with_chars;

pub const ORIGINAL: &str = "act5d0";
pub const RERUN: &str = "act14d7";
pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const RETRO: &str = "permanent_sidestory_3_Code_Of_Brawl";
const KIND: &str = "TYPE_ACT5D0";
const MILESTONE: &str = "point_reward";

crate::activities::shared::sidestory::story_stages! {
    "act5d0_", [RERUN, ORIGINAL], sidestory::Archive::Activity(RETRO);
    active: |pkg, now| edition_at(pkg, now, false),
    entered: accessible,
    allowed: |state, _, archived| !archived || retro_open(state),
    entries: ["act5d0_01", "act5d0_ex01"],
}

pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    window::edition_at(package, now, rewards, [ORIGINAL, RERUN])
}

pub(crate) fn accessible(state: &mut PlayerState) -> bool {
    sidestory::stage_cleared(state, MAIN_ENTRY)
}

pub fn retro_open(state: &mut PlayerState) -> bool {
    retro::block_open(state, RETRO)
}

pub(crate) fn token_id(id: &str) -> Option<&'static str> {
    match id {
        ORIGINAL => Some("act5d0_point_medal"),
        RERUN => Some("act5d0_point_medal_rep_1"),
        _ => None,
    }
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activities::shared::tables::first_detail(package, "TypeAct5d0Data", id)
}

fn init_points(state: &mut PlayerState, id: &str, token: &str) -> RuleResult {
    let points = ["activity", KIND, id, MILESTONE, "points", token];
    if state.get_i64(&points).is_none() {
        state.set_i64(&points, 0)?;
    }
    let got = ["activity", KIND, id, MILESTONE, "got"];
    if !state.get(&got).is_some_and(|value| value.is_object()) {
        state.set_value(&got, json!({}))?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !accessible(state) {
        return Ok(());
    }
    seed_stage_entries(state, package, now)?;
    if let Some(id) = edition_at(package, now, true) {
        if let Some(token) = detail(package, id).and_then(|row| row.str("MileStoneTokenId")) {
            init_points(state, id, token)?;
        }
        crate::activities::missions::refresh_act5d0(state, package, now)?;
    }
    Ok(())
}

pub(crate) fn add_points(state: &mut PlayerState, id: &str, amount: i64) -> RuleResult {
    let token = token_id(id).or_internal("未知的喧闹法则期次")?;
    init_points(state, id, token)?;
    let path = ["activity", KIND, id, MILESTONE, "points", token];
    let total = state.get_i64_or_zero(&path).saturating_add(amount);
    state.set_i64(&path, total)?;
    Ok(())
}

pub struct GetReward {
    pub activity_id: String,
    pub reward_id: String,
}

pub struct MilestoneReward {
    pub reward: Vec<Value>,
}

pub fn get_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetReward,
) -> RuleResult<MilestoneReward> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let reward_id = command.reward_id.as_str();
    RuleError::reject_if(edition_at(package, now, true) != Some(id) || !accessible(state), "喧闹法则尚未解锁或领奖已结束")?;
    let detail = detail(package, id).or_internal("缺少喧闹法则活动配置")?;
    let token = detail
        .str("MileStoneTokenId")
        .filter(|token| Some(*token) == token_id(id)).or_internal("缺少终极企鹅勋章配置")?;
    let milestones = detail.list("MileStoneInfo").or_internal("缺少喧闹法则里程碑配置")?;
    let milestone = milestones.records()
        .find(|row| row.str("MileStoneId") == Some(reward_id)).or_bad_request("未知的喧闹法则里程碑")?;
    let mark = ["activity", KIND, id, MILESTONE, "got", reward_id];
    if state.contains(&mark) {
        return Ok(MilestoneReward { reward: Vec::new() });
    }
    let target = milestone
        .i64("TokenNum").filter(|&count| count > 0).or_internal("缺少喧闹法则里程碑目标")?;
    if state.get_i64_or_zero(&["activity", KIND, id, MILESTONE, "points", token])
        < target
    {
        return Err(RuleError::bad_request("终极企鹅勋章数量不足"));
    }
    let reward = milestone
        .table("NormalItem")
        .map(|row| RewardBundle::from_record(package, row)).transpose()?
        .filter(|reward| !reward.id.is_empty() && reward.count > 0).or_internal("缺少喧闹法则里程碑奖励")?;
    let rewards = if id == RERUN && reward.item_type == "FURN" {
        replicate_furniture(state, package, id, &reward)?
    } else {
        vec![reward]
    };
    state.try_update(|draft| {
        let outcome = grant_rewards_with_chars(draft, package, now, &rewards)?;
        crate::reward_claim::mark(draft, &mark, json!({"ts": now, "count": 1}), "终极企鹅勋章达到领奖档位")?;
        Ok(MilestoneReward { reward: outcome.reward_items })
    })
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act5d0::{accessible, edition_at};

    pub fn refresh_act5d0(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let id = some_or!(edition_at(pkg, now, true), return Ok(()));
        if !accessible(state) {
            return Ok(());
        }
        for meta in &unlocked_missions(state, pkg, id) {
            if state_of(state, &meta.ty, &meta.id) < MISSION_STATE_ACTIVE
                && conditions_met(state, pkg, meta)
            {
                write_node(state, meta, MISSION_STATE_ACTIVE, 1, 0)?;
            }
        }
        Ok(())
    }

    pub(crate) fn record_act5d0_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage_id: &str,
        rank: i64,
        stats: &Value,
    ) -> RuleResult {
        if !matches!(rank, 2 | 3) || !crate::act5d0::stage_belongs(stage_id) {
            return Ok(());
        }
        let id = some_or!(edition_at(pkg, started_at, false), return Ok(()));
        if !accessible(state) {
            return Ok(());
        }
        // 两期关卡存档共用，评定只根据本期实际发生的战斗推进。
        for meta in &unlocked_missions(state, pkg, id) {
            if achieved(meta, stage_id, rank, stats)
                && state_of(state, &meta.ty, &meta.id) != MISSION_STATE_CLAIMED
                && !progress_full(state, meta)
                && conditions_met(state, pkg, meta)
            {
                write_node(state, meta, MISSION_STATE_ACTIVE, 1, 1)?;
            }
        }
        Ok(())
    }

    fn achieved(meta: &MissionDef, stage_id: &str, rank: i64, stats: &Value) -> bool {
        let param = |i| param_at(meta, i);
        let rank_at_least = |i| {
            param(i)
                .parse::<i64>()
                .is_ok_and(|required| rank >= required)
        };
        match (meta.template.as_str(), param(0)) {
            ("CompleteAnyStage", "0") => param(1) == stage_id && rank_at_least(2),
            ("CompleteStageAct", "1") => param(1) == stage_id && rank_at_least(3),
            ("CompleteStageCondition", condition) if param(2) == stage_id && rank_at_least(1) => {
                let Ok(required) = param(4).parse::<i64>() else {
                    return false;
                };
                let key = param(3);
                let count = match condition {
                    "0" | "4" => stat_count(&stats["skillTrigStats"], |row| row["skillId"] == key),
                    "2" | "3" => deployments(stats, key),
                    _ => None,
                };
                count.is_some_and(|count| match condition {
                    "0" | "2" => count >= required,
                    _ => count <= required,
                })
            }
            _ => false,
        }
    }

    fn stat_count(rows: &Value, matches: impl Fn(&Value) -> bool) -> Option<i64> {
        rows.as_array()?
            .iter()
            .filter(|row| matches(&row["Key"]))
            .try_fold(0i64, |sum, row| {
                Some(sum.saturating_add(nonnegative(&row["Value"])?))
            })
    }

    fn nonnegative(value: &Value) -> Option<i64> {
        value
            .as_i64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|&count| count >= 0)
    }

    fn deployments(stats: &Value, id: &str) -> Option<i64> {
        let deployed = stat_count(&stats["charStats"], |key| {
            key["counterType"] == "SPAWN" && key["charId"] == id
        });
        // 手动部署与装置卡生成的统计可能同时出现，取较大值避免重复计数。
        let spawned = nonnegative(&stats["extraBattleInfo"][format!("SPAWN,{id}")]);
        deployed.into_iter().chain(spawned).max()
    }
}
