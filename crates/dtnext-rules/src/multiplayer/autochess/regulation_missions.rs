use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::{ACTIVITY_CLASS, ACTIVITY_TABLE};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_rules_core::mission::{
    activity_missions, complete_rewardless_activity_group, ActivityClaim, MissionOutcome,
    MISSION_STATE_CLAIMED,
};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::data::{ACTIVITY_ID, is_regulation_version};
use super::legacy::{MissionFacts, claimable_node, mission_path, update_missions};
use super::season::state_path;
use crate::{GrantedItem, RuleError};

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    update_missions(state, package, ACTIVITY_ID, now, None)
}

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mode_id: &str,
    pass_round: u8,
    cleared: bool,
    active_bonds: &[(&str, i64)],
) -> Result<(), RuleError> {
    update_missions(
        state,
        package,
        ACTIVITY_ID,
        now,
        Some(MissionFacts {
            mode_id,
            pass_round,
            cleared,
            active_bonds,
        }),
    )
}

// 任务确认走通用活动入口，直接按业务时间定位当期奖励，避免重建完整棋局目录。
fn open_season(package: &Package, now: i64) -> Option<Record<'_>> {
    let root = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let version = root
        .table("AutoChessData")?
        .records("VersionInfoDict")
        .filter_map(|pair| pair.table("Value"))
        .filter(|row| {
            row.str("ActivityId") == Some(ACTIVITY_ID)
                && row.i64("StartTime").is_some_and(|start| start <= now)
                && row.i64("EndTime").is_some_and(|end| now <= end)
        })
        .max_by_key(|row| (row.i64("StartTime"), row.i64("SortId")))?;
    let id = version.str("VersionId")?;
    if !is_regulation_version(id)
        || package.enum_name(
            "enum__Torappu_AutoChessPeriodType",
            version.i64("PeriodType").unwrap_or(0),
        ) != Some("SEASON")
    {
        return None;
    }
    root.table("Activity")?
        .list("DefaultAutoChessData")?
        .find_by_str("Key", ACTIVITY_ID)?
        .dict_record("Value", id)
}

fn add_count(previous: i64, amount: i64) -> Result<i64, RuleError> {
    previous
        .checked_add(amount)
        .filter(|&n| previous >= 0 && amount > 0 && n <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("卫戍协议节点或认证计数无效"))
}

fn append_reward(out: &mut MissionOutcome, reward: &RewardBundle) {
    merge_items(
        &mut out.items,
        vec![GrantedItem {
            id: reward.id.clone(),
            ty: reward.item_type.clone(),
            count: reward.count,
        }],
    );
    out.reward_items.push(json!({
        "id": reward.id, "type": reward.item_type, "count": reward.count, "charGet": null,
    }));
}

pub(crate) fn confirm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some(season) = open_season(package, now) else {
        return Ok(out);
    };
    let Some((group, missions)) = activity_missions(package, ACTIVITY_ID) else {
        return Ok(out);
    };
    let path = state_path(ACTIVITY_ID, &["missionPoint"]);
    if now < group.start_ts || (group.end_ts > 0 && now > group.end_ts) || !state.contains(&path) {
        return Ok(out);
    }
    let mut next = state.fork();
    let mut points = next.get(&path).unwrap_or_default();
    for mission in &missions {
        let Some(mut node) = claimable_node(&mut next, ACTIVITY_ID, mission, &claim) else {
            continue;
        };
        let [reward] = mission.rewards.as_slice() else {
            return Err(RuleError::internal("卫戍协议目标奖励缺失"));
        };
        if reward.item_type != "AUTOCHESS_MISSION_POINT" || reward.id != "autochess_mission_point" {
            return Err(RuleError::internal("卫戍协议目标奖励类型无效"));
        }
        points["point"] = json!(add_count(
            points["point"].as_i64().unwrap_or(-1),
            reward.count
        )?);
        append_reward(&mut out, reward);
        node["state"] = json!(MISSION_STATE_CLAIMED);
        next.set_value(&mission_path(&mission.id), node)?;
        out.changed = true;
    }
    if out.changed {
        grant_tiers(&mut next, package, season, &mut points, &mut out)?;
        next.set_value(&path, points)?;
        complete_rewardless_activity_group(&mut next, ACTIVITY_ID, &group)?;
        super::medals::record_perm_objectives(&mut next, package, now, ACTIVITY_ID)?;
        *state = next;
    }
    Ok(out)
}

/// Fill the active season's ordinary personal point track for a new
/// template. Its tier grants use the same function as an ordinary claim.
pub(crate) fn seed_template_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(season) = open_season(package, now) else { return Ok(()) };
    let path = state_path(ACTIVITY_ID, &["missionPoint"]);
    let Some(mut points) = state.get(&path) else { return Ok(()) };
    let previous = points["point"].as_i64()
        .filter(|point| *point >= 0)
        .ok_or_else(|| RuleError::internal("Invalid AutoChess mission point track"))?;
    let invalid = || RuleError::internal("Invalid AutoChess mission point tier");
    let mut target = 0;
    for pair in season.records("PeriodicalRewards") {
        let cost = pair.table("Value").and_then(|row| row.i64("PeriodicalPointCost"))
            .ok_or_else(invalid)?;
        target = add_count(target, cost)?;
    }
    if target == 0 {
        return Ok(());
    }
    points["point"] = json!(previous.max(target));
    let mut out = MissionOutcome::default();
    grant_tiers(state, package, season, &mut points, &mut out)?;
    state.set_value(&path, points)?;
    Ok(())
}

fn grant_tiers(
    state: &mut PlayerState,
    package: &Package,
    season: Record<'_>,
    points: &mut Value,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    let invalid = || RuleError::internal("卫戍协议节点奖励配置无效");
    let total = points["point"].as_i64().ok_or_else(invalid)?;
    let received = points["recv"]
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("卫戍协议节点领取记录无效"))?;
    let shop = season
        .table("SeasonShop")
        .and_then(|row| row.str("ShopId"))
        .ok_or_else(invalid)?;
    let balance = ["autochessPerm", "shop", "seasonShop", shop, "coin"];
    let mut tiers = season
        .records("PeriodicalRewards")
        .map(|pair| pair.table("Value").ok_or_else(invalid))
        .collect::<Result<Vec<_>, _>>()?;
    if tiers.is_empty() {
        return Err(invalid());
    }
    tiers.sort_by_key(|row| row.i64("SortIndex"));
    let mut threshold = 0;
    let mut gained = 0;
    for row in tiers {
        threshold = add_count(
            threshold,
            row.i64("PeriodicalPointCost").ok_or_else(invalid)?,
        )?;
        if threshold > total {
            break;
        }
        let id = row.str("Id").ok_or_else(invalid)?;
        if received.iter().any(|saved| saved == id) {
            continue;
        }
        let rewards =
            RewardBundle::try_from_list(package, row.list("Rewards").ok_or_else(invalid)?)
                .map_err(|_| invalid())?;
        let [reward] = rewards.as_slice() else {
            return Err(invalid());
        };
        if reward.item_type != "ACTIVITY_ITEM" || reward.id != "act3autochess_token_chess" {
            return Err(invalid());
        }
        gained = add_count(gained, reward.count)?;
        received.push(json!(id));
        append_reward(out, reward);
    }
    if gained > 0 {
        // 两个商店共享余额，节点认证不累加对局上限计数 farmCoin。
        let coin = state
            .get_i64(&balance)
            .ok_or_else(|| RuleError::internal("卫戍协议认证余额无效"))?;
        let updated = add_count(coin, gained)?;
        state.set_i64(&balance, updated)?;
        state.set_i64(&["autochessPerm", "shop", "permShop", "coin"], updated)?;
    }
    Ok(())
}
