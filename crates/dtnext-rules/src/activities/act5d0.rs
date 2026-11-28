use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::{self, COMPLETE_STATE};
use crate::grant::{RewardBundle, grant_rewards_with_chars, replicate_furniture};

pub const ORIGINAL: &str = "act5d0";
pub const RERUN: &str = "act14d7";
pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const RETRO: &str = "permanent_sidestory_3_Code_Of_Brawl";
const KIND: &str = "TYPE_ACT5D0";
const MILESTONE: &str = "point_reward";

pub fn stage_belongs(stage_id: &str) -> bool {
    stage_id.starts_with("act5d0_")
}

pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    let end = if rewards { "RewardEndTime" } else { "EndTime" };
    [ORIGINAL, RERUN].into_iter().find(|id| {
        package
            .record("activity_table", "BasicInfo", id)
            .is_some_and(|row| {
                row.i64("StartTime")
                    .zip(row.i64(end))
                    .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
            })
    })
}

pub(crate) fn accessible(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn retro_stage(package: &Package, stage_id: &str, now: i64) -> bool {
    stage_belongs(stage_id)
        && edition_at(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
}

pub(crate) fn stage_open(package: &Package, stage_id: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage_id) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, stage_id, now));
    };
    let zone = package
        .record("stage_table", "Stages", stage_id)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        });
    Some(
        zone.and_then(|zone| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{zone}"))
        })
        .is_some_and(|range| {
            range
                .i64("StartTs")
                .zip(range.i64("EndTs"))
                .is_some_and(|(start, end)| (start..=end).contains(&now))
        }),
    )
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> bool {
    !stage_belongs(stage_id)
        || (accessible(state) && (!retro_stage(package, stage_id, now) || retro_open(state)))
}

pub fn retro_open(state: &mut PlayerState) -> bool {
    crate::retro::flag(state, &["retro", "block", RETRO, "open"])
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for id in ["act5d0_01", "act5d0_ex01"] {
        if state.contains(&["dungeon", "stages", id])
            || stage_open(package, id, now) != Some(true)
            || !player_stage_open(state, package, id, now)
        {
            continue;
        }
        if let Some(stage) = battle::resolve_stage_at(package, id, now) {
            if battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
                battle::write_stage_entry(state, id, &battle::default_stage_state(id))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn token_id(id: &str) -> Option<&'static str> {
    match id {
        ORIGINAL => Some("act5d0_point_medal"),
        RERUN => Some("act5d0_point_medal_rep_1"),
        _ => None,
    }
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let list = package
        .root_record("activity_table", "clz_Torappu_ActivityTable")?
        .table("Activity")?
        .list("TypeAct5d0Data")?;
    (0..list.len())
        .filter_map(|index| list.table(index))
        .find(|entry| entry.str("Key") == Some(id))?
        .table("Value")
}

fn init_points(state: &mut PlayerState, id: &str, token: &str) -> Result<(), RuleError> {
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !accessible(state) {
        return Ok(());
    }
    seed_stage_entries(state, package, now)?;
    if let Some(id) = edition_at(package, now, true) {
        if let Some(token) = detail(package, id).and_then(|row| row.str("MileStoneTokenId")) {
            init_points(state, id, token)?;
        }
        crate::mission::refresh_act5d0(state, package, now)?;
    }
    Ok(())
}

pub(crate) fn add_points(state: &mut PlayerState, id: &str, amount: i64) -> Result<(), RuleError> {
    let token = token_id(id).ok_or_else(|| RuleError::internal("未知的喧闹法则期次"))?;
    init_points(state, id, token)?;
    let path = ["activity", KIND, id, MILESTONE, "points", token];
    let total = state.get_i64(&path).unwrap_or(0).saturating_add(amount);
    state.set_i64(&path, total)?;
    Ok(())
}

pub fn claim_milestone(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    reward_id: &str,
) -> Result<Vec<Value>, RuleError> {
    if edition_at(package, now, true) != Some(id) || !accessible(state) {
        return Err(RuleError::bad_request("喧闹法则尚未解锁或领奖已结束"));
    }
    let detail = detail(package, id).ok_or_else(|| RuleError::internal("缺少喧闹法则活动配置"))?;
    let token = detail
        .str("MileStoneTokenId")
        .filter(|token| Some(*token) == token_id(id))
        .ok_or_else(|| RuleError::internal("缺少终极企鹅勋章配置"))?;
    let milestones = detail
        .list("MileStoneInfo")
        .ok_or_else(|| RuleError::internal("缺少喧闹法则里程碑配置"))?;
    let milestone = (0..milestones.len())
        .filter_map(|index| milestones.table(index))
        .find(|row| row.str("MileStoneId") == Some(reward_id))
        .ok_or_else(|| RuleError::bad_request("未知的喧闹法则里程碑"))?;
    let mark = ["activity", KIND, id, MILESTONE, "got", reward_id];
    if state.contains(&mark) {
        return Ok(Vec::new());
    }
    let target = milestone
        .i64("TokenNum")
        .filter(|&count| count > 0)
        .ok_or_else(|| RuleError::internal("缺少喧闹法则里程碑目标"))?;
    if state
        .get_i64(&["activity", KIND, id, MILESTONE, "points", token])
        .unwrap_or(0)
        < target
    {
        return Err(RuleError::bad_request("终极企鹅勋章数量不足"));
    }
    let reward = milestone
        .table("NormalItem")
        .map(|row| RewardBundle::from_record(package, row))
        .filter(|reward| !reward.id.is_empty() && reward.count > 0)
        .ok_or_else(|| RuleError::internal("缺少喧闹法则里程碑奖励"))?;
    let rewards = if id == RERUN && reward.item_type == "FURN" {
        replicate_furniture(state, package, id, &reward)?
    } else {
        vec![reward]
    };
    let mut draft = state.fork();
    let outcome = grant_rewards_with_chars(&mut draft, package, now, &rewards)?;
    draft.set_value(&mark, json!({"ts": now, "count": 1}))?;
    *state = draft;
    Ok(outcome.reward_items)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage_id: &str,
    battle_id: &str,
    rank: i64,
    drops: &mut Vec<RewardBundle>,
) {
    let roll = battle::seeded_stage_drop(battle_id, stage_id, 0);
    let (gold, frontline, tactical) =
        match stage_id {
            "act5d0_01" | "act5d0_03" => (1_000, 0, 0),
            "act5d0_05" | "act5d0_07" => (2_000, 0, 0),
            "act5d0_09" => (3_000, 0, 0),
            "act5d0_02" | "act5d0_04" => (0, 3, 0),
            "act5d0_06" | "act5d0_08" => (0, 5, 0),
            // 企鹅物流国服首开与复刻的样本各自保留联合掉落；常驻沿用复刻分布。
            "act5d0_10" if edition_at(package, started_at, false) == Some(ORIGINAL) => {
                if roll % 7 < 5 { (0, 2, 3) } else { (0, 1, 2) }
            }
            "act5d0_10" => match roll % 8 {
                0 => (0, 1, 3),
                1 => (0, 3, 2),
                2 => (0, 2, 2),
                _ => (0, 2, 3),
            },
            _ => return,
        };
    drops.retain(|reward| !matches!(reward.id.as_str(), battle::GOLD_ID | "2002" | "2003"));
    let divisor = if rank == COMPLETE_STATE { 1 } else { 2 };
    for (id, count, kind) in [
        (battle::GOLD_ID, gold, battle::GOLD_TYPE),
        ("2002", frontline, "CARD_EXP"),
        ("2003", tactical, "CARD_EXP"),
    ] {
        if count >= divisor {
            drops.push(RewardBundle::new(id, count / divisor, kind));
        }
    }
}
