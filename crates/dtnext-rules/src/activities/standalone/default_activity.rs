use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::activities::shared::window::ActivityPeriod;
use dtnext_rules_core::stage::{COMPLETE_STATE, resolve_stage, stage_conditions_satisfied};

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
    let record = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ID)?;
    (record.enum_name("Type", dtnext_data::enums::ACTIVITY_TYPE) == Some("DEFAULT"))
        .then_some(record)
}

fn in_window(package: &Package, period: ActivityPeriod, now: i64) -> bool {
    basic(package).is_some_and(|row| period.contains_with_positive_start(row, now))
}

pub fn playing(package: &Package, now: i64) -> bool {
    in_window(package, ActivityPeriod::Play, now)
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    in_window(package, ActivityPeriod::Claim, now)
}

pub fn entered(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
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
                && resolve_stage(package, id).is_some_and(|stage| {
                    stage_conditions_satisfied(state, &stage.unlock_conditions)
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
            state.seed_dungeon_stage(id)?;
        }
    }
    Ok(())
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    if reward.id != ID || reward.item_type != "ACTIVITY_COIN" {
        return Ok(false);
    }
    refresh(state, package, now)?;
    let path = if rewarding(package, now) {
        COIN
    } else {
        ["dnExt", "defaultActivity", ID, "coin"]
    };
    let balance = state.get_i64_or_zero(&path);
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
    DropRound { package, started_at: now, stage, rank, .. }: DropRound<'_>,
    Drops { first, normal, .. }: &mut Drops,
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

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShopGood {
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
    let (_, detail) = crate::activities::shared::tables::detail_entries(package, "DefaultActivityData")
        .find(|(id, _)| *id == ID)?;
    let Some(list) = detail.list("ShopList").filter(|list| !list.is_empty()) else {
        // PRTS 骑兵与猎人首开货单（修订 431508）。原包未保留货号，本服按历史槽位编号。
        return serde_json::from_str(include_str!("../../../../../data/shop/1stact.json")).ok();
    };
    (0..list.len())
        .map(|index| {
            let row = list.table(index)?;
            Some(ShopGood {
                good_id: row.str("GoodId")?.to_owned(),
                slot: row.i64("SlotId")?,
                reward: RewardBundle::from_record(package, row.table("Item")?).ok()?,
                limit: row.i64("AvailCount")?,
                price: row.i64("Price")?,
                override_name: row.str("OverrideName").unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

fn check_shop(state: &mut PlayerState, package: &Package, now: i64, activity_id: &str) -> RuleResult {
    RuleError::reject_if(activity_id != ID, "未知活动商店")?;
    RuleError::reject_if(!rewarding(package, now) || !entered(state), "活动商店尚未开放")?;
    Ok(())
}

pub fn get_shop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult<Value> {
    check_shop(state, package, now, activity_id)?;
    let goods = configured_goods(package).or_bad_request("当前内容包没有骑兵与猎人首开货单")?;
    Ok(Value::Array(goods.iter().map(|good| json!({
        "goodId": good.good_id,
        "slotId": good.slot,
        "price": good.price,
        "availCount": good.limit,
        "overrideName": good.override_name,
        "item": { "id": good.reward.id, "count": good.reward.count, "type": good.reward.item_type }
    })).collect()))
}

pub struct ExchangeShop {
    pub activity_id: String,
    pub good_id: String,
    pub count: i64,
}

pub struct Exchange {
    pub item: Value,
}

pub fn exchange_shop(
    player: crate::PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExchangeShop,
) -> RuleResult<Exchange> {
    let state = player.state;
    let activity_id = command.activity_id.as_str();
    let good_id = command.good_id.as_str();
    let count = command.count;
    check_shop(state, package, now, activity_id)?;
    RuleError::reject_if(!(1..=i64::from(i32::MAX)).contains(&count), "兑换数量无效")?;
    let goods = configured_goods(package).or_bad_request("当前内容包没有骑兵与猎人首开货单")?;
    let good = goods.iter().find(|good| good.good_id == good_id).or_bad_request("未知货品")?;
    RuleError::internal_if(good.price <= 0 || good.reward.count <= 0, "活动货品内容无效")?;
    let cost = good
        .price
        .checked_mul(count).or_bad_request("兑换数量无效")?;
    let mut reward = good.reward.clone();
    reward.count = reward
        .count
        .checked_mul(count).filter(|&n| n <= i64::from(i32::MAX)).or_bad_request("兑换数量无效")?;

    state.try_update(|draft| {
        refresh(draft, package, now)?;
        let path = ["activity", "DEFAULT", ID, "shop", good_id];
        let bought = draft
            .get_i64(&path)
            .unwrap_or_default().max(0).checked_add(count).or_bad_request("兑换数量无效")?;
        RuleError::reject_if(good.limit >= 0 && bought > good.limit, "超过兑换上限")?;
        let coin = draft.get_i64(&COIN).unwrap_or_default();
        RuleError::reject_if(coin < cost, "猎人金币不足")?;
        let item = crate::grant_rewards(draft, Some(package), now, &[reward])?
            .into_iter().next().or_internal("兑换物品发放失败")?;
        draft.set_i64(&COIN, coin - cost)?;
        if good.limit >= 0 {
            draft.set_i64(&path, bought)?;
        }
        let mut item = item.to_json();
        item["charGet"] = Value::Null;
        Ok(Exchange { item })
    })
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::default_activity as event;

    pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        if event::rewarding(package, now) && event::entered(state) {
            update_group(state, package, event::playing(package, now), None)?;
        }
        Ok(())
    }

    pub(crate) fn record_battle(
        state: &mut PlayerState,
        package: &Package,
        battle: &BattleMissionCtx,
    ) -> RuleResult {
        if matches!(battle.complete_state, 2 | 3) && !battle.is_practice {
            update_group(state, package, true, Some(battle))?;
        }
        Ok(())
    }

    fn update_group(
        state: &mut PlayerState,
        package: &Package,
        playing: bool,
        battle: Option<&BattleMissionCtx>,
    ) -> RuleResult {
        for meta in &unlocked_missions(state, package, event::ID) {
            act9d0::update_mission(state, package, meta, playing, battle)?;
        }
        Ok(())
    }

    pub(crate) fn rewards(meta: &MissionDef) -> Vec<RewardBundle> {
        let mut rewards = meta.rewards.clone();
        for reward in &mut rewards {
            if reward.id == event::ID {
                reward.item_type = "ACTIVITY_COIN".to_owned();
            } else if reward.item_type == "NONE" && reward.id.starts_with("furni_") {
                reward.item_type = "FURN".to_owned();
            }
        }
        rewards
    }
}
