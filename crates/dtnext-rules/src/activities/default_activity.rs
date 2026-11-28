use std::{borrow::Cow, sync::OnceLock};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::battle::{self, StandardBattleStage, COMPLETE_STATE};
use crate::grant::grant_rewards;
use crate::{GrantedItem, RewardBundle, RuleError};

pub const ID: &str = "1stact";
pub const MAIN_ENTRY: &str = "main_01-10";
const PLAYER: [&str; 3] = ["activity", "DEFAULT", ID];
const HISTORY: [&str; 3] = ["dnExt", "defaultActivity", ID];
const COIN: [&str; 4] = ["activity", "DEFAULT", ID, "coin"];
const SHOP: [&str; 4] = ["activity", "DEFAULT", ID, "shop"];
const RERUN_COIN: &str = "act1d0_token_gold_rep_1";
const HX_START_DELAY: i64 = 7 * 86_400;
const MAIN_STAGES: [&str; 6] = [
    "a001_01", "a001_02", "a001_03", "a001_04", "a001_05", "a001_06",
];
const EX_STAGES: [&str; 3] = ["a001_ex01", "a001_ex02", "a001_ex03"];
const HX_STAGES: [&str; 6] = [
    "a001_ex04",
    "a001_ex04#f#",
    "a001_ex05",
    "a001_ex05#f#",
    "a001_ex06",
    "a001_ex06#f#",
];

fn basic(package: &Package) -> Option<Record<'_>> {
    let record = package.record("activity_table", "BasicInfo", ID)?;
    let activity_type = record.i64("Type").unwrap_or_default();
    (package.enum_name("enum__Torappu_ActivityType", activity_type) == Some("DEFAULT"))
        .then_some(record)
}

fn in_window(package: &Package, end_field: &str, now: i64) -> bool {
    basic(package).is_some_and(|row| {
        row.i64("StartTime")
            .zip(row.i64(end_field))
            .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
    })
}

pub fn playing(package: &Package, now: i64) -> bool {
    in_window(package, "EndTime", now)
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    in_window(package, "RewardEndTime", now)
}

pub fn entered(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or_default()
        >= 2
}

pub fn stage_belongs(stage: &str) -> bool {
    MAIN_STAGES.contains(&stage) || EX_STAGES.contains(&stage) || HX_STAGES.contains(&stage)
}

pub fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) || !playing(package, now) {
        return None;
    }
    let start = basic(package)?.i64("StartTime")?;
    Some(!HX_STAGES.contains(&stage) || now >= start.saturating_add(HX_START_DELAY))
}

pub fn limited_zone(package: &Package, stage: &str, now: i64) -> Option<&'static str> {
    if stage_open(package, stage, now) != Some(true) {
        return None;
    }
    Some(if MAIN_STAGES.contains(&stage) {
        "A001_zone1"
    } else {
        "A001_zone2"
    })
}

fn seedable_stages<'a>(
    state: &'a mut PlayerState,
    package: &'a Package,
    now: i64,
) -> impl Iterator<Item = &'static str> + 'a {
    MAIN_STAGES
        .into_iter()
        .chain(EX_STAGES)
        .chain(HX_STAGES)
        .filter(move |id| {
            !state.contains(&["dungeon", "stages", id])
                && stage_open(package, id, now) == Some(true)
                && battle::resolve_stage(package, id).is_some_and(|stage| {
                    battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
                })
        })
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    if !rewarding(package, now) {
        return state.contains(&PLAYER);
    }
    entered(state)
        && (state.get_i64(&COIN).is_none()
            || !state.get(&SHOP).is_some_and(|shop| shop.is_object())
            || (playing(package, now) && seedable_stages(state, package, now).next().is_some()))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !rewarding(package, now) {
        if let Some(value) = state.get(&PLAYER) {
            state.set_value(&HISTORY, value)?;
            state.remove_value_with_delta(&PLAYER)?;
        }
        return Ok(());
    }
    if !entered(state) {
        return Ok(());
    }
    if !state.contains(&PLAYER) {
        if let Some(value) = state.get(&HISTORY) {
            state.set_value(&PLAYER, value)?;
            state.remove_value(&HISTORY)?;
        }
    }
    if state.get_i64(&COIN).is_none() {
        state.set_i64(&COIN, 0)?;
    }
    if !state.get(&SHOP).is_some_and(|shop| shop.is_object()) {
        state.set_value(&SHOP, json!({}))?;
    }
    if playing(package, now) {
        let stages: Vec<_> = seedable_stages(state, package, now).collect();
        for id in stages {
            battle::write_stage_entry(state, id, &battle::default_stage_state(id))?;
        }
    }
    Ok(())
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != ID || reward.item_type != "ACTIVITY_COIN" {
        return Ok(false);
    }
    refresh(state, package, now)?;
    let path = if rewarding(package, now) {
        COIN
    } else {
        ["dnExt", "defaultActivity", ID, "coin"]
    };
    let balance = state.get_i64(&path).unwrap_or_default();
    let total = balance
        .saturating_add(reward.count)
        .min(i64::from(i32::MAX));
    state.set_i64(&path, total)?;
    Ok(true)
}

pub(crate) fn battle_favor(package: &Package, stage: &str, now: i64) -> Vec<&'static str> {
    if stage_open(package, stage, now) == Some(true) {
        vec!["char_220_grani", "char_263_skadi"]
    } else {
        Vec::new()
    }
}

pub(crate) fn adjust_drops(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    if stage_open(package, &stage.stage_id, now) != Some(true) {
        return;
    }
    first.retain(|item| item.id != RERUN_COIN);
    normal.retain(|item| item.id != RERUN_COIN);
    if MAIN_STAGES.contains(&stage.stage_id.as_str()) && rank >= 2 {
        // 首开三星代币为理智的十倍。二星沿用现有活动的折半规则。
        let full = stage.ap_cost * 10;
        let count = if rank == COMPLETE_STATE {
            full
        } else {
            full / 2
        };
        normal.push(RewardBundle::new(ID, count, "ACTIVITY_COIN"));
    }
}

#[derive(Deserialize)]
struct ShopData {
    goods: Vec<ShopGood>,
}

#[derive(Clone, Deserialize)]
struct ShopGood {
    #[serde(default)]
    good_id: String,
    slot: i64,
    #[serde(flatten)]
    reward: RewardBundle,
    limit: i64,
    price: i64,
    #[serde(default)]
    override_name: String,
}

fn configured_goods(package: &Package) -> Option<Vec<ShopGood>> {
    let activity = package
        .root_record("activity_table", "clz_Torappu_ActivityTable")?
        .table("Activity")?;
    let (_, detail) =
        crate::act9d0::dictionary(activity, "DefaultActivityData").find(|(id, _)| *id == ID)?;
    let list = detail.list("ShopList")?;
    if list.is_empty() {
        return None;
    }
    (0..list.len())
        .map(|index| {
            let row = list.table(index)?;
            Some(ShopGood {
                good_id: row.str("GoodId")?.to_owned(),
                slot: row.i64("SlotId").unwrap_or_default(),
                reward: RewardBundle::from_record(package, row.table("Item")?),
                limit: row.i64("AvailCount").unwrap_or_default(),
                price: row.i64("Price").unwrap_or_default(),
                override_name: row.str("OverrideName").unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

fn goods(package: &Package) -> Cow<'static, [ShopGood]> {
    if let Some(goods) = configured_goods(package) {
        return Cow::Owned(goods);
    }
    static DATA: OnceLock<ShopData> = OnceLock::new();
    let goods = &DATA
        .get_or_init(|| {
            let mut data: ShopData =
                serde_json::from_str(include_str!("../../../../data/default-activity/shop.json"))
                    .expect("骑兵与猎人首开货单");
            for good in &mut data.goods {
                good.good_id = format!("{ID}_{:02}", good.slot);
            }
            data
        })
        .goods;
    Cow::Borrowed(goods)
}

fn check_shop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    if activity_id != ID {
        return Err(RuleError::bad_request("未知活动商店"));
    }
    if !rewarding(package, now) || !entered(state) {
        return Err(RuleError::bad_request("活动商店尚未开放"));
    }
    Ok(())
}

pub fn get_shop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<Value, RuleError> {
    check_shop(state, package, now, activity_id)?;
    Ok(Value::Array(goods(package).iter().map(|good| json!({
        "goodId": good.good_id,
        "slotId": good.slot,
        "price": good.price,
        "availCount": good.limit,
        "overrideName": good.override_name,
        "item": { "id": good.reward.id, "count": good.reward.count, "type": good.reward.item_type }
    })).collect()))
}

pub fn buy(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    good_id: &str,
    count: i64,
) -> Result<GrantedItem, RuleError> {
    check_shop(state, package, now, activity_id)?;
    if !(1..=i64::from(i32::MAX)).contains(&count) {
        return Err(RuleError::bad_request("兑换数量无效"));
    }
    let goods = goods(package);
    let good = goods
        .iter()
        .find(|good| good.good_id == good_id)
        .ok_or_else(|| RuleError::bad_request("未知货品"))?;
    if good.price <= 0 || good.reward.count <= 0 {
        return Err(RuleError::internal("活动货品内容无效"));
    }
    let cost = good
        .price
        .checked_mul(count)
        .ok_or_else(|| RuleError::bad_request("兑换数量无效"))?;
    let mut reward = good.reward.clone();
    reward.count = reward
        .count
        .checked_mul(count)
        .filter(|&n| n <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::bad_request("兑换数量无效"))?;

    let mut draft = state.fork();
    refresh(&mut draft, package, now)?;
    let path = ["activity", "DEFAULT", ID, "shop", good_id];
    let bought = draft
        .get_i64(&path)
        .unwrap_or_default()
        .max(0)
        .checked_add(count)
        .ok_or_else(|| RuleError::bad_request("兑换数量无效"))?;
    if good.limit >= 0 && bought > good.limit {
        return Err(RuleError::bad_request("超过兑换上限"));
    }
    let coin = draft.get_i64(&COIN).unwrap_or_default();
    if coin < cost {
        return Err(RuleError::bad_request("猎人金币不足"));
    }
    let item = grant_rewards(&mut draft, Some(package), now, &[reward])?
        .into_iter()
        .next()
        .ok_or_else(|| RuleError::internal("兑换物品发放失败"))?;
    draft.set_i64(&COIN, coin - cost)?;
    if good.limit >= 0 {
        draft.set_i64(&path, bought)?;
    }
    *state = draft;
    Ok(item)
}
