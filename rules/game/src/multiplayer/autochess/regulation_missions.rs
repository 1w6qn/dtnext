use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::ACTIVITY_TABLE;
use dtnext_rules_core::mission::{
    activity_missions, complete_rewardless_activity_group, state_of, ActivityClaim, MissionDef,
    MissionOutcome, ACTIVITY_MISSION_TYPE, MISSION_STATE_CLAIMED,
};

use super::data::{ACTIVITY_ID, is_regulation_version};
use super::progression::{append_reward, claim_missions};
use super::season::state_path;

// 任务确认走通用活动入口，直接按业务时间定位当期奖励，避免重建完整棋局目录。
fn open_season(package: &Package, now: i64) -> Option<Record<'_>> {
    let root = package.root(ACTIVITY_TABLE)?;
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
        || version.enum_name("PeriodType", dtnext_data::enums::AUTOCHESS_PERIOD)? != "SEASON"
    {
        return None;
    }
    root.table("Activity")?
        .list("DefaultAutoChessData")?
        .find_by_str("Key", ACTIVITY_ID)?
        .dict_record("Value", id)
}

fn add_count(previous: i64, amount: i64) -> RuleResult<i64> {
    previous
        .checked_add(amount)
        .filter(|&n| previous >= 0 && amount > 0 && n <= i64::from(i32::MAX))
        .or_internal("卫戍协议节点或认证计数无效")
}

// 同版同步样本在领取 15 档后 point 为 0。已有存档若仍记着领取过的
// 全部任务点数，按实际已发档位还原余额，避免下一次领取重复兑换。
pub(super) fn reconcile_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    missions: &[MissionDef],
) -> RuleResult {
    let path = state_path(ACTIVITY_ID, &["missionPoint", "point"]);
    let balance = state.get_i64_or_zero(&path);
    if balance == 0 {
        return Ok(());
    }
    let received = state.get(&state_path(ACTIVITY_ID, &["missionPoint", "recv"]));
    let Some(received) = received.as_ref().and_then(Value::as_array).filter(|ids| !ids.is_empty()) else {
        return Ok(());
    };
    let Some(season) = open_season(package, now) else { return Ok(()) };
    let mut spent = 0;
    let mut all_received = true;
    for pair in season.records("PeriodicalRewards") {
        let row = pair.table("Value").or_internal("卫戍协议节点奖励配置无效")?;
        let id = row.str("Id").or_internal("卫戍协议节点编号缺失")?;
        if !received.iter().any(|saved| saved == id) {
            all_received = false;
            continue;
        }
        let cost = row.i64("PeriodicalPointCost").or_internal("卫戍协议节点费用缺失")?;
        spent = add_count(spent, cost)?;
        if spent > balance {
            return Ok(());
        }
    }
    let earned: i64 = missions.iter()
        .filter(|meta| state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED)
        .flat_map(|meta| &meta.rewards)
        .filter(|reward| reward.item_type == "AUTOCHESS_MISSION_POINT")
        .map(|reward| reward.count)
        .sum();
    if spent > 0 && (balance == earned || (all_received && balance == spent)) {
        state.set_i64(&path, balance - spent)?;
    }
    Ok(())
}

pub(crate) fn confirm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> RuleResult<MissionOutcome> {
    let out = MissionOutcome::default();
    let season = some_or!(open_season(package, now), return Ok(out));
    let (group, missions) = some_or!(activity_missions(package, ACTIVITY_ID), return Ok(out));
    let path = state_path(ACTIVITY_ID, &["missionPoint"]);
    if !group.is_open(now) || !state.contains(&path) {
        return Ok(out);
    }
    let mut next = state.fork();
    reconcile_points(&mut next, package, now, &missions)?;
    let mut points = next.get(&path).unwrap_or_default();
    let mut out = claim_missions(&mut next, ACTIVITY_ID, claim, &missions, |_, out, rewards| {
        let [reward] = rewards else {
            return Err(RuleError::internal("卫戍协议目标奖励缺失"));
        };
        if reward.item_type != "AUTOCHESS_MISSION_POINT" || reward.id != "autochess_mission_point" {
            return Err(RuleError::internal("卫戍协议目标奖励类型无效"));
        }
        points["point"] = json!(add_count(
            points["point"].as_i64().unwrap_or(-1),
            reward.count
        )?);
        append_reward(out, reward, reward.count);
        Ok(())
    })?;
    if out.changed {
        grant_tiers(&mut next, package, season, &mut points, &mut out)?;
        next.set_value(&path, points)?;
        complete_rewardless_activity_group(&mut next, ACTIVITY_ID, &group)?;
        super::medals::record_perm_objectives(&mut next, package, now, ACTIVITY_ID)?;
        *state = next;
    }
    Ok(out)
}

/// Seed only the authored track shortfall not payable by selected ordinary
/// objectives. Their native claim adds those points and grants all tiers once.
pub(crate) fn seed_template_base_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    native_points: i64,
) -> RuleResult {
    let Some(season) = open_season(package, now) else { return Ok(()) };
    let path = state_path(ACTIVITY_ID, &["missionPoint"]);
    let Some(mut points) = state.get(&path) else { return Ok(()) };
    if native_points <= 0 || points["point"].as_i64() != Some(0)
        || !points["recv"].as_array().is_some_and(Vec::is_empty)
    {
        return Ok(());
    }
    let invalid = || RuleError::internal("Invalid AutoChess mission point tier");
    let mut target = 0;
    for pair in season.records("PeriodicalRewards") {
        let cost = pair.table("Value").and_then(|row| row.i64("PeriodicalPointCost"))
            .ok_or_else(invalid)?;
        target = add_count(target, cost)?;
    }
    let initial = target.saturating_sub(native_points).max(0);
    if initial > 0 {
        points["point"] = json!(initial);
        state.set_value(&path, points)?;
    }
    Ok(())
}

fn grant_tiers(
    state: &mut PlayerState,
    package: &Package,
    season: Record<'_>,
    points: &mut Value,
    out: &mut MissionOutcome,
) -> RuleResult {
    let invalid = || RuleError::internal("卫戍协议节点奖励配置无效");
    let mut remaining = points["point"].as_i64().ok_or_else(invalid)?;
    let received = points["recv"].as_array_mut().or_internal("卫戍协议节点领取记录无效")?;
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
    let mut gained = 0;
    for row in tiers {
        let id = row.str("Id").ok_or_else(invalid)?;
        if received.iter().any(|saved| saved == id) {
            continue;
        }
        let cost = row.i64("PeriodicalPointCost").filter(|cost| *cost > 0).ok_or_else(invalid)?;
        if remaining < cost {
            break;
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
        remaining -= cost;
        received.push(json!(id));
        append_reward(out, reward, reward.count);
    }
    if gained > 0 {
        points["point"] = json!(remaining);
        // 两个商店共享余额，节点认证不累加对局上限计数 farmCoin。
        let coin = state.get_i64(&balance).or_internal("卫戍协议认证余额无效")?;
        let updated = add_count(coin, gained)?;
        state.set_i64(&balance, updated)?;
        state.set_i64(&["autochessPerm", "shop", "permShop", "coin"], updated)?;
    }
    Ok(())
}
