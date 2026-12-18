//! 「火蓝之心」首开和复刻的活动状态、里程碑与扭蛋机。

pub(crate) mod battle;
mod content;

use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::activities::shared::rewards::ActivityRewards;
use crate::random::next_u64;
use crate::RuleError;

use content::GoodReward;

pub(crate) const ORIGINAL: &str = "act3d0";
pub(crate) const RERUN: &str = "act11d7";
const TYPE: &str = "TYPE_ACT3D0";
const FIRST_BOX: &str = "gachabox1";

pub(crate) const ORIGINAL_FAVOR: [&str; 4] = [
    "char_340_shwaz",
    "char_348_ceylon",
    "char_326_glacus",
    "char_298_susuro",
];

#[derive(Default)]
pub struct DrawOutcome {
    pub items: Vec<Value>,
    pub unlock: Vec<String>,
    pub clues: Vec<String>,
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    [RERUN, ORIGINAL]
        .into_iter()
        .find(|id| content::schedule(package, id).is_some_and(|s| (s.start..=s.end).contains(&now)))
}

fn within_reward_window(package: &Package, now: i64, id: &str) -> bool {
    content::schedule(package, id).is_some_and(|s| (s.start..=s.reward_end).contains(&now))
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    [ORIGINAL, RERUN]
        .into_iter()
        .any(|id| within_reward_window(package, now, id))
}

fn accessible(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", "main_01-10", "state"])
        .unwrap_or(0)
        >= 2
}

fn available<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    id: &str,
) -> Result<Record<'a>, RuleError> {
    if !within_reward_window(package, now, id) || !accessible(state) {
        return Err(RuleError::bad_request("火蓝之心尚未解锁或领奖已结束"));
    }
    content::detail(package, id).ok_or_else(|| RuleError::internal("缺少火蓝之心活动配置"))
}

fn init(state: &mut PlayerState, detail: Record<'_>, id: &str) -> Result<(), RuleError> {
    let root = ["activity", TYPE, id];
    if !state.get(&root).is_some_and(|v| v.is_object()) {
        state.set_value(&root, json!({}))?;
    }
    let mut favor: Vec<_> = content::dict(detail, "FavorUpList")
        .map(|(key, _)| key)
        .collect();
    if favor.is_empty() && id == ORIGINAL {
        favor.extend(ORIGINAL_FAVOR);
    }
    for (key, value) in [
        ("faction", json!("")),
        ("ticket", json!(0)),
        ("gachaCoin", json!(0)),
        ("clue", json!({})),
        ("box", json!({})),
        ("favorList", json!(favor)),
    ] {
        let path = ["activity", TYPE, id, key];
        if !state.get(&path).is_some_and(|value| !value.is_null()) {
            state.set_value(&path, value)?;
        }
    }
    let points = ["activity", TYPE, id, "milestone", "point"];
    if state.get_i64(&points).is_none() {
        state.set_i64(&points, 0)?;
    }
    let claimed = ["activity", TYPE, id, "milestone", "rewards"];
    if !state.get(&claimed).is_some_and(|value| value.is_object()) {
        state.set_value(&claimed, json!({}))?;
    }
    if !faction(state, id).is_empty() {
        open_box(state, id, FIRST_BOX)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !accessible(state) {
        return Ok(());
    }
    for id in [ORIGINAL, RERUN] {
        if within_reward_window(package, now, id) {
            if let Some(detail) = content::detail(package, id) {
                init(state, detail, id)?;
            }
        }
    }
    Ok(())
}

fn faction(state: &mut PlayerState, id: &str) -> String {
    state
        .get(&["activity", TYPE, id, "faction"])
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn open_box(state: &mut PlayerState, id: &str, pool: &str) -> Result<bool, RuleError> {
    let path = ["activity", TYPE, id, "box", pool];
    if state.get(&path).is_some_and(|value| value.is_object()) {
        return Ok(false);
    }
    Ok(state.set_value(&path, json!({"content": {}}))?)
}

pub fn select_faction(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    selection: &str,
) -> Result<(), RuleError> {
    let detail = available(state, package, now, id)?;
    if !content::dict(detail, "CampBasicInfo").any(|(camp, _)| camp == selection) {
        return Err(RuleError::bad_request("未知的火蓝之心阵营"));
    }
    let selected = faction(state, id);
    if !selected.is_empty() && selected != selection {
        return Err(RuleError::bad_request("火蓝之心阵营已经选定"));
    }
    init(state, detail, id)?;
    state.set_value(&["activity", TYPE, id, "faction"], json!(selection))?;
    open_box(state, id, FIRST_BOX)?;
    Ok(())
}

pub fn gacha_info(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Value, RuleError> {
    let detail = available(state, package, now, id)?;
    let info: BTreeMap<_, _> = content::boxes(detail)
        .filter(|row| row.i64("BoxType") == Some(1))
        .filter_map(|row| row.str("GachaBoxId"))
        .map(|pool| {
            (
                pool,
                json!({"percentDict": content::percentages(detail, pool)}),
            )
        })
        .collect();
    Ok(json!(info))
}

pub fn claim_milestone(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    reward_id: &str,
) -> Result<Value, RuleError> {
    let detail = available(state, package, now, id)?;
    let milestone = content::milestones(detail)
        .find(|row| row.str("MileStoneId") == Some(reward_id))
        .ok_or_else(|| RuleError::bad_request("未知的火蓝之心里程碑"))?;
    let mark = ["activity", TYPE, id, "milestone", "rewards", reward_id];
    if state.contains(&mark) {
        return Err(RuleError::bad_request("该里程碑已经领取"));
    }
    let points = state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(0);
    let target = milestone
        .i64("TokenNum")
        .filter(|&value| value > 0)
        .ok_or_else(|| RuleError::internal("缺少火蓝之心里程碑目标"))?;
    if points < target {
        return Err(RuleError::bad_request("汐斯塔的黑曜石数量不足"));
    }
    let bundle = content::milestone_item(milestone, &faction(state, id))
        .and_then(|row| content::reward(package, row))
        .ok_or_else(|| RuleError::bad_request("该里程碑的奖励不可领取"))?;
    let rewards = convert_reward(state, package, id, &bundle, 0);
    if rewards.len() != 1 {
        return Err(RuleError::internal("火蓝之心里程碑奖励不能分批转换"));
    }
    init(state, detail, id)?;
    let item = state.grant_rewards_with_chars(package, now, &rewards)?
        .reward_items
        .into_iter()
        .next()
        .ok_or_else(|| RuleError::internal("火蓝之心里程碑奖励未入账"))?;
    state.set_i64(&mark, 1)?;
    Ok(item)
}

fn remaining(state: &mut PlayerState, id: &str, pool: &str, good: &str, stock: i64) -> i64 {
    state
        .get_i64(&["activity", TYPE, id, "box", pool, "content", good])
        .unwrap_or(stock)
        .clamp(0, stock)
}

fn select_weighted(weights: &[u64], seed: &mut u64) -> Option<usize> {
    let total = weights
        .iter()
        .try_fold(0_u64, |sum, &weight| sum.checked_add(weight))?;
    if total == 0 {
        return None;
    }
    let mut roll = ((u128::from(next_u64(seed)) * u128::from(total)) >> 64) as u64;
    weights.iter().position(|&weight| {
        if roll < weight {
            true
        } else {
            roll -= weight;
            false
        }
    })
}

pub fn draw(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    pool_id: &str,
    count: i64,
    mut seed: u64,
) -> Result<DrawOutcome, RuleError> {
    if !(1..=10).contains(&count) {
        return Err(RuleError::bad_request("火蓝之心单次最多抽取十次"));
    }
    let detail = available(state, package, now, id)?;
    let faction = faction(state, id);
    if !content::dict(detail, "CampBasicInfo").any(|(camp, _)| camp == faction) {
        return Err(RuleError::bad_request("请先选择火蓝之心阵营"));
    }
    if pool_id != FIRST_BOX
        && !state
            .get(&["activity", TYPE, id, "box", pool_id])
            .is_some_and(|v| v.is_object())
    {
        return Err(RuleError::bad_request("该扭蛋池尚未解锁"));
    }
    let row = content::boxes(detail)
        .find(|row| row.str("GachaBoxId") == Some(pool_id))
        .ok_or_else(|| RuleError::bad_request("未知的火蓝之心扭蛋池"))?;
    let config = content::box_config(package, detail, row, &faction)?;
    let coin_path = ["activity", TYPE, id, "gachaCoin"];
    let balance = state.get_i64(&coin_path).unwrap_or(0);
    let price = config
        .price
        .checked_mul(count)
        .ok_or_else(|| RuleError::internal("火蓝之心扭蛋价格溢出"))?;
    if balance < price {
        return Err(RuleError::bad_request("黑曜石节抽奖代币不足"));
    }
    let mut stock: Vec<_> = config
        .goods
        .iter()
        .map(|good| {
            if config.infinite {
                1
            } else {
                remaining(state, id, pool_id, good.id, good.count)
            }
        })
        .collect();
    if !config.infinite && stock.iter().sum::<i64>() < count {
        return Err(RuleError::bad_request("火蓝之心扭蛋池剩余物品不足"));
    }
    let percentages = content::percentages(detail, pool_id);
    let categories: Vec<_> = percentages.keys().collect();
    let category_weights: Vec<_> = percentages.values().copied().collect();
    let mut picked = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let category = if config.infinite {
            select_weighted(&category_weights, &mut seed).map(|index| categories[index].as_str())
        } else {
            None
        };
        let weights: Vec<_> = config
            .goods
            .iter()
            .zip(&stock)
            .map(|(good, &left)| {
                if category.is_some_and(|category| category != good.category) {
                    0
                } else {
                    (left as u64).saturating_mul(good.weight as u64)
                }
            })
            .collect();
        let index = select_weighted(&weights, &mut seed)
            .ok_or_else(|| RuleError::internal("火蓝之心扭蛋池没有可抽取的物品"))?;
        picked.push(index);
        if !config.infinite {
            stock[index] -= 1;
        }
    }
    let mut outcome = DrawOutcome::default();
    let mut rewards = Vec::new();
    let mut drawn_counts = BTreeMap::new();
    init(state, detail, id)?;
    for &index in &picked {
        let good = &config.goods[index];
        match &good.reward {
            GoodReward::Item(item) => {
                let previous = drawn_counts.entry(item.id.as_str()).or_insert(0);
                rewards.extend(convert_reward(state, package, id, item, *previous));
                *previous += item.count;
            }
            GoodReward::Clue(clue) => {
                let path = ["activity", TYPE, id, "clue", clue];
                if !state.contains(&path) {
                    state.set_i64(&path, 1)?;
                    outcome.clues.push(clue.clone());
                }
            }
        }
        if config.key == Some(good.id) {
            if let Some(next) = config.next {
                if open_box(state, id, next)? {
                    outcome.unlock.push(next.to_owned());
                }
            }
        }
    }
    if !config.infinite {
        for index in picked {
            let path = [
                "activity",
                TYPE,
                id,
                "box",
                pool_id,
                "content",
                config.goods[index].id,
            ];
            state.set_i64(&path, stock[index])?;
        }
    }
    state.set_i64(&coin_path, balance - price)?;
    outcome.items = state.grant_rewards_with_chars(package, now, &rewards)?.reward_items;
    if id == ORIGINAL {
        dtnext_rules_core::mission::on_act3d0_draw(state, package, now, count)?;
    }
    Ok(outcome)
}

fn earned(state: &mut PlayerState, package: &Package, id: &str, item_id: &str) -> i64 {
    let Some(detail) = content::detail(package, id) else {
        return 0;
    };
    let selection = faction(state, id);
    let milestones: i64 = content::milestones(detail)
        .filter_map(|row| {
            let mark = row.str("MileStoneId")?;
            if !state.contains(&["activity", TYPE, id, "milestone", "rewards", mark]) {
                return None;
            }
            let item = content::milestone_item(row, &selection)?;
            (item.str("Id") == Some(item_id)).then(|| item.i64("Count").unwrap_or(0))
        })
        .sum();
    let lottery: i64 = content::dict(detail, "LimitedPoolList")
        .filter_map(|(pool, row)| {
            let stock: i64 = row.list("PoolItemInfo")?.records()
                .filter_map(|good| {
                    let item = good.table("ItemInfo")?;
                    if item.str("Id") != Some(item_id) {
                        return None;
                    }
                    let total = good.i64("TotalCount")?;
                    let left = remaining(state, id, pool, good.str("GoodId")?, total);
                    Some((total - left).saturating_mul(item.i64("Count")?))
                })
                .sum();
            Some(stock)
        })
        .sum();
    milestones + lottery
}

fn convert_reward(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    reward: &RewardBundle,
    drawn_so_far: i64,
) -> Vec<RewardBundle> {
    if id != RERUN {
        return vec![reward.clone()];
    }
    let Some((cap, mut token)) = content::replication(package, &reward.id) else {
        return vec![reward.clone()];
    };
    let earned_in_original = earned(state, package, ORIGINAL, &reward.id).min(cap);
    let earned_in_rerun = earned(state, package, RERUN, &reward.id) + drawn_so_far;
    let convertible = (earned_in_original - earned_in_rerun).clamp(0, reward.count);
    let mut items = Vec::with_capacity(2);
    if convertible > 0 {
        token.count = token.count.saturating_mul(convertible);
        items.push(token);
    }
    if convertible < reward.count {
        let mut item = reward.clone();
        item.count -= convertible;
        items.push(item);
    }
    items
}

pub(crate) fn ticket(state: &mut PlayerState, activity_id: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, activity_id, "ticket"])
        .unwrap_or(0)
}

fn add_ticket(state: &mut PlayerState, id: &str, quantity: i64) -> Result<(), RuleError> {
    let next = ticket(state, id)
        .checked_add(quantity)
        .filter(|&next| next >= 0)
        .ok_or_else(|| RuleError::bad_request("黑曜石节门票不足"))?;
    state.set_i64(&["activity", TYPE, id, "ticket"], next)?;
    Ok(())
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (id, item) = reward
        .id
        .strip_suffix("_rep_1")
        .map_or((ORIGINAL, reward.id.as_str()), |item| (RERUN, item));
    let path: &[&str] = match (reward.item_type.as_str(), item) {
        ("ET_STAGE", "et_ObsidianPass") => {
            add_ticket(state, id, reward.count)?;
            return Ok(true);
        }
        ("ACTIVITY_ITEM" | "ACTIVITY_COIN", "token_Obsidian") => {
            &["activity", TYPE, id, "milestone", "point"]
        }
        ("ACTIVITY_ITEM" | "ACTIVITY_COIN", "token_ObsidianCoin") => {
            &["activity", TYPE, id, "gachaCoin"]
        }
        _ => return Ok(false),
    };
    let next = state
        .get_i64(path)
        .unwrap_or(0)
        .saturating_add(reward.count);
    state.set_i64(path, next)?;
    if id == ORIGINAL && item == "token_Obsidian" {
        if let Some(package) = package {
            dtnext_rules_core::mission::on_act3d0_obsidian_gain(state, package, now, reward.count)?;
        }
    }
    Ok(true)
}
