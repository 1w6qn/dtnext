pub(crate) mod stages;

use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use super::{
    activity_row_type, activity_state, activity_window, bad_request, detail, granted_json,
    require_type, write_activity, ITEM_ENUM, TABLE,
};
use crate::activities::shared::rewards::ActivityRewards;
use crate::RuleError;
use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

pub(crate) const ID: &str = "act1mainss";
pub(crate) const TYPE: &str = "YEAR_5_GENERAL";
pub(crate) const EG6: &str = "spst_14-01";
pub(crate) const ZONE_ID: &str = "main_14";
pub(crate) const COIN_ID: &str = "act1mainss_token_medi";
pub(crate) const SHOP_ID: &str = "shop_act1mainss";
const SHOP_COIN: &[&str] = &["tshop", SHOP_ID, "coin"];
pub(crate) const LIMITED_ENTRY: &str = "main_01-10";
pub(crate) const PERMANENT_ENTRY: &str = "st_13-03";
const FIRST_STAGE: &str = "st_14-01";
const FAVOR: &[&str] = &[
    "char_1035_wisdel",
    "char_4133_logos",
    "char_4134_cetsyr",
    "char_1036_fang2",
];

pub(crate) fn active(package: &Package, now: i64) -> bool {
    package.record(TABLE, "BasicInfo", ID).is_some_and(|row| {
        row.str("Id") == Some(ID)
            && activity_row_type(package, row) == Some(TYPE)
            && row
                .i64("StartTime")
                .is_some_and(|start| start > 0 && now >= start)
            && row.i64("EndTime").is_some_and(|end| now <= end)
    })
}

fn eligible_stage(package: &Package, stage_id: &str) -> bool {
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
        .is_some_and(|stage| {
            let kind = package.enum_name(
                "enum__Torappu_StageType",
                stage.i64("StageType").unwrap_or(0),
            );
            matches!(kind, Some("MAIN" | "DAILY"))
                || (kind == Some("SUB")
                    && stage
                        .str("ZoneId")
                        .is_some_and(|zone| zone.starts_with("main_")))
        })
}

pub(crate) fn chapter_stage(package: &Package, stage_id: &str) -> bool {
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)
        .and_then(|stage| stage.str("ZoneId"))
        == Some(ZONE_ID)
}

pub(crate) fn chapter_ready(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    if package
        .record(TABLE, "BasicInfo", ID)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now < start)
    {
        return false;
    }
    let prerequisite = if active(package, now) {
        LIMITED_ENTRY
    } else {
        PERMANENT_ENTRY
    };
    state
        .get_i64(&["dungeon", "stages", prerequisite, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn lift_prerequisite(package: &Package, now: i64, prerequisite: &str) -> bool {
    matches!(prerequisite, "main_13-19" | "easy_13-19") && active(package, now)
}

pub(crate) fn open_chapter(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Option<&'static str>, RuleError> {
    let path = ["dungeon", "stages", FIRST_STAGE];
    if state.contains(&path)
        || !chapter_ready(state, package, now)
        || !chapter_stage(package, FIRST_STAGE)
    {
        return Ok(None);
    }
    state.seed_dungeon_stage(FIRST_STAGE)?;
    Ok(Some(FIRST_STAGE))
}

pub(crate) fn favor_bonus(package: &Package, stage_id: &str, now: i64) -> &'static [&'static str] {
    if active(package, now) && eligible_stage(package, stage_id) {
        FAVOR
    } else {
        &[]
    }
}

fn activity(state: &mut PlayerState, id: &str) -> Result<Map<String, Value>, RuleError> {
    let mut activity = activity_state(state, TYPE, id)?;
    activity.entry("unconfirmedPoints").or_insert(json!(0));
    activity.entry("nextRewardIndex").or_insert(json!(1));
    let shop_coin = state.get_i64(SHOP_COIN);
    let coin = shop_coin
        .or_else(|| activity.get("coin").and_then(Value::as_i64))
        .unwrap_or(0);
    activity.insert("coin".into(), json!(coin));
    activity.insert("favorList".into(), json!(FAVOR));
    Ok(activity)
}

pub(crate) fn refresh(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    if id != ID {
        return Ok(());
    }
    let activity = activity(state, id)?;
    state.set_value(SHOP_COIN, activity["coin"].clone())?;
    write_activity(state, TYPE, id, activity)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN_ID {
        return Ok(false);
    }
    let mut activity = activity(state, ID)?;
    let next = activity["coin"]
        .as_i64()
        .filter(|coin| *coin >= 0)
        .and_then(|coin| coin.checked_add(reward.count))
        .filter(|coin| *coin <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("战略仓库代币余额无效"))?;
    activity.insert("coin".into(), json!(next));
    state.set_i64(SHOP_COIN, next)?;
    write_activity(state, TYPE, ID, activity)?;
    Ok(true)
}

fn unconfirmed_points(activity: &Map<String, Value>) -> Result<i64, RuleError> {
    activity["unconfirmedPoints"]
        .as_i64()
        .filter(|points| (0..=i64::from(i32::MAX)).contains(points))
        .ok_or_else(|| RuleError::internal("战备物资理智进度无效"))
}

pub(crate) fn record_ap(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    stage_id: &str,
    ap: i64,
    is_retro: bool,
) -> Result<bool, RuleError> {
    if ap <= 0 || !active(package, started_at) {
        return Ok(false);
    }
    if !eligible_stage(package, stage_id)
        && !(is_retro
            && package
                .record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
                .is_some())
    {
        return Ok(false);
    }
    let mut activity = activity(state, ID)?;
    let points = unconfirmed_points(&activity)?
        .saturating_add(ap)
        .min(i64::from(i32::MAX));
    activity.insert("unconfirmedPoints".into(), json!(points));
    write_activity(state, TYPE, ID, activity)?;
    Ok(true)
}

fn reward_cycle(
    package: &Package,
    config: dtnext_data::Record<'_>,
) -> Result<Vec<RewardBundle>, RuleError> {
    let list = config
        .list("UnlimitedApRewards")
        .filter(|list| !list.is_empty())
        .ok_or_else(|| RuleError::internal("战备物资奖励列表缺失"))?;
    let mut rewards = vec![None; list.len()];
    for index in 0..list.len() {
        let row = list
            .table(index)
            .ok_or_else(|| RuleError::internal("战备物资奖励档无效"))?;
        let slot = row
            .i64("RewardIndex")
            .filter(|index| (1..=list.len() as i64).contains(index))
            .and_then(|index| rewards.get_mut((index - 1) as usize))
            .filter(|slot| slot.is_none())
            .ok_or_else(|| RuleError::internal("战备物资奖励档索引无效"))?;
        let item = row
            .table("RewardItem")
            .ok_or_else(|| RuleError::internal("战备物资奖励缺失"))?;
        let reward = RewardBundle::from_record(package, item);
        if reward.id.is_empty()
            || reward.count <= 0
            || item
                .i64("Type")
                .and_then(|ty| package.enum_name(ITEM_ENUM, ty))
                .is_none()
        {
            return Err(RuleError::internal("战备物资奖励配置无效"));
        }
        *slot = Some(reward);
    }
    rewards
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| RuleError::internal("战备物资奖励档缺失"))
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    count: i64,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, TYPE)?;
    if id != ID {
        return Err(bad_request("未知战备物资活动"));
    }
    activity_window(package, id, now)?;
    if !(1..=i64::from(i32::MAX)).contains(&count) {
        return Err(bad_request("rewardCount 必须是正整数"));
    }
    let config = detail(package, "Year5GeneralData", id)
        .ok_or_else(|| RuleError::internal("战备物资配置缺失"))?;
    let step = config
        .table("ConstData")
        .and_then(|row| row.i64("RewPoint"))
        .filter(|step| *step > 0)
        .ok_or_else(|| RuleError::internal("战备物资理智门槛无效"))?;
    let mut activity = activity(state, id)?;
    let points = unconfirmed_points(&activity)?;
    let items = if points < step {
        Vec::new()
    } else {
        if count > points / step {
            return Err(bad_request("战备物资可领取份数不足"));
        }
        let cycle = reward_cycle(package, config)?;
        let length = cycle.len() as i64;
        let next = activity["nextRewardIndex"]
            .as_i64()
            .filter(|index| (1..=length).contains(index))
            .ok_or_else(|| RuleError::internal("战备物资奖励索引无效"))?;
        let mut rewards = Vec::with_capacity(cycle.len());
        for offset in 0..count.min(length) {
            let mut reward = cycle[((next - 1 + offset) % length) as usize].clone();
            let turns = count / length + i64::from(offset < count % length);
            reward.count = reward
                .count
                .checked_mul(turns)
                .ok_or_else(|| RuleError::internal("战备物资奖励数量溢出"))?;
            rewards.push(reward);
        }
        // 2024 国服活动文案 ConstData.RewApDesc 记载 05-27 03:59，表内没有独立的到期字段。
        let expiries = json!({"ap_supply_lt_010": 1716753599_i64});
        let items = state.grant_activity_rewards(package, now, id, &rewards, Some(&expiries))?;
        activity.insert("unconfirmedPoints".into(), json!(points - count * step));
        activity.insert(
            "nextRewardIndex".into(),
            json!((next - 1 + count) % length + 1),
        );
        items
    };
    write_activity(state, TYPE, id, activity)?;
    Ok(Map::from_iter([("reward".into(), granted_json(&items))]))
}

pub(crate) fn hidden_story_open(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "cowLevel", EG6, "rts"])
        .is_some_and(|ts| ts > 0)
        || state
            .get_i64(&["dungeon", "stages", EG6, "state"])
            .is_some_and(|rank| rank >= 2)
}
