use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::reward::replicate_furniture;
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

pub fn claim_milestone(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    reward_id: &str,
) -> RuleResult<Vec<Value>> {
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
        return Ok(Vec::new());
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
        .map(|row| RewardBundle::from_record(package, row))
        .filter(|reward| !reward.id.is_empty() && reward.count > 0).or_internal("缺少喧闹法则里程碑奖励")?;
    let rewards = if id == RERUN && reward.item_type == "FURN" {
        replicate_furniture(state, package, id, &reward)?
    } else {
        vec![reward]
    };
    state.try_update(|draft| {
        let outcome = grant_rewards_with_chars(draft, package, now, &rewards)?;
        draft.set_value(&mark, json!({"ts": now, "count": 1}))?;
        Ok(outcome.reward_items)
    })
}
