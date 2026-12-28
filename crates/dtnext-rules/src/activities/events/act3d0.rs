pub(crate) mod battle;
mod content;

use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use crate::PlayerEdit;
use crate::grant::grant_rewards_with_chars;
use crate::random::next_u64;
use content::GoodReward;

pub(crate) const ORIGINAL: &str = "act3d0";
pub(crate) const RERUN: &str = "act11d7";
const TYPE: &str = "TYPE_ACT3D0";
const FIRST_BOX: &str = "gachabox1";

#[derive(Default)]
pub struct DrawOutcome {
    pub items: Vec<Value>,
    pub unlock: Vec<String>,
    pub clues: Vec<String>,
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    [RERUN, ORIGINAL]
        .into_iter()
        .find(|id| content::schedule(package, id).is_some_and(|s| s.playing(now)))
}

fn within_reward_window(package: &Package, now: i64, id: &str) -> bool {
    content::schedule(package, id).is_some_and(|s| s.rewarding(now))
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    [ORIGINAL, RERUN]
        .into_iter()
        .any(|id| within_reward_window(package, now, id))
}

fn accessible(state: &mut PlayerState) -> bool {
    stage_cleared(state, "main_01-10")
}

fn available<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    id: &str,
) -> RuleResult<Record<'a>> {
    RuleError::reject_if(!within_reward_window(package, now, id) || !accessible(state), "火蓝之心尚未解锁或领奖已结束")?;
    content::detail(package, id).or_internal("缺少火蓝之心活动配置")
}

fn init(state: &mut PlayerState, detail: Record<'_>, id: &str) -> RuleResult {
    let root = ["activity", TYPE, id];
    if !state.get(&root).is_some_and(|v| v.is_object()) {
        state.set_value(&root, json!({}))?;
    }
    let favor: Vec<_> = content::dict(detail, "FavorUpList")
        .map(|(key, _)| key)
        .collect();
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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

fn open_box(state: &mut PlayerState, id: &str, pool: &str) -> RuleResult<bool> {
    let path = ["activity", TYPE, id, "box", pool];
    if state.get(&path).is_some_and(|value| value.is_object()) {
        return Ok(false);
    }
    Ok(state.set_value(&path, json!({"content": {}}))?)
}

pub struct SelectFaction {
    pub activity_id: String,
    pub faction: String,
}

pub fn select_faction(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SelectFaction,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let selection = command.faction.as_str();
    let detail = available(state, package, now, id)?;
    RuleError::reject_if(!content::dict(detail, "CampBasicInfo").any(|(camp, _)| camp == selection), "未知的火蓝之心阵营")?;
    let selected = faction(state, id);
    RuleError::reject_if(!selected.is_empty() && selected != selection, "火蓝之心阵营已经选定")?;
    init(state, detail, id)?;
    state.set_value(&["activity", TYPE, id, "faction"], json!(selection))?;
    open_box(state, id, FIRST_BOX)?;
    Ok(())
}

pub fn gacha_info(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> RuleResult<Value> {
    let detail = available(state, package, now, id)?;
    let info: BTreeMap<_, _> = content::boxes(detail)
        .filter(|row| row.i64("BoxType") == Some(1))
        .filter_map(|row| row.str("GachaBoxId"))
        .map(|pool| {
            (
                pool,
                json!({"percentDict": content::percentages(detail, id, pool)}),
            )
        })
        .collect();
    Ok(json!(info))
}

pub struct GetMilestoneReward {
    pub activity_id: String,
    pub reward_id: String,
}

pub struct MilestoneReward {
    pub item: Value,
}

pub fn get_milestone_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetMilestoneReward,
) -> RuleResult<MilestoneReward> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let reward_id = command.reward_id.as_str();
    let detail = available(state, package, now, id)?;
    let milestone = content::milestones(detail)
        .find(|row| row.str("MileStoneId") == Some(reward_id)).or_bad_request("未知的火蓝之心里程碑")?;
    let mark = ["activity", TYPE, id, "milestone", "rewards", reward_id];
    RuleError::reject_if(state.contains(&mark), "该里程碑已经领取")?;
    let points = state.get_i64_or_zero(&["activity", TYPE, id, "milestone", "point"]);
    let target = milestone
        .i64("TokenNum").filter(|&value| value > 0).or_internal("缺少火蓝之心里程碑目标")?;
    RuleError::reject_if(points < target, "汐斯塔的黑曜石数量不足")?;
    let bundle = content::milestone_item(milestone, &faction(state, id))
        .and_then(|row| content::reward(package, row)).or_bad_request("该里程碑的奖励不可领取")?;
    let rewards = convert_reward(state, package, id, &bundle, 0)?;
    RuleError::internal_if(rewards.len() != 1, "火蓝之心里程碑奖励不能分批转换")?;
    init(state, detail, id)?;
    let item = grant_rewards_with_chars(state, package, now, &rewards)?
        .reward_items
        .into_iter().next().or_internal("火蓝之心里程碑奖励未入账")?;
    crate::reward_claim::mark(state, &mark, 1, "汐斯塔的黑曜石达到领奖档位")?;
    Ok(MilestoneReward { item })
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

pub struct Gacha {
    pub activity_id: String,
    pub pool_id: String,
    pub count: i64,
}

pub fn gacha(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Gacha,
    mut seed: u64,
) -> RuleResult<DrawOutcome> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let pool_id = command.pool_id.as_str();
    let count = command.count;
    RuleError::reject_if(!(1..=10).contains(&count), "火蓝之心单次最多抽取十次")?;
    let detail = available(state, package, now, id)?;
    let faction = faction(state, id);
    RuleError::reject_if(!content::dict(detail, "CampBasicInfo").any(|(camp, _)| camp == faction), "请先选择火蓝之心阵营")?;
    if pool_id != FIRST_BOX
        && !state
            .get(&["activity", TYPE, id, "box", pool_id])
            .is_some_and(|v| v.is_object())
    {
        return Err(RuleError::bad_request("该扭蛋池尚未解锁"));
    }
    let row = content::boxes(detail)
        .find(|row| row.str("GachaBoxId") == Some(pool_id)).or_bad_request("未知的火蓝之心扭蛋池")?;
    let mut config = content::box_config(package, detail, row, &faction)?;
    let coin_path = ["activity", TYPE, id, "gachaCoin"];
    let balance = state.get_i64_or_zero(&coin_path);
    let price = config
        .price
        .checked_mul(count).or_internal("火蓝之心扭蛋价格溢出")?;
    RuleError::reject_if(balance < price, "黑曜石节抽奖代币不足")?;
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
    RuleError::reject_if(!config.infinite && stock.iter().sum::<i64>() < count, "火蓝之心扭蛋池剩余物品不足")?;
    let percentages = content::percentages(detail, id, pool_id);
    if config.infinite {
        if id == ORIGINAL && pool_id == "gachabox6" {
            content::infinite_weights(package, now, &mut config.goods)?;
        }
        RuleError::reject_if(
            percentages.is_empty()
                || config.goods.iter().any(|good| !percentages.contains_key(good.category))
                || percentages.keys().any(|category| !config.goods.iter().any(|good| good.category == category)),
            "当前原包缺少该无限扭蛋池的完整分类概率",
        )?;
    }
    let categories: Vec<_> = percentages.keys().collect();
    let category_weights: Vec<_> = percentages.values().copied().collect();
    let mut picked = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let category = if config.infinite {
            Some(select_weighted(&category_weights, &mut seed)
                .map(|index| categories[index].as_str())
                .or_bad_request("当前原包缺少有效的无限扭蛋池分类概率")?)
        } else {
            None
        };
        let mut eligible = config.goods.iter().zip(&stock).enumerate()
            .filter(|(_, (good, left))| **left > 0 && category.is_none_or(|value| value == good.category));
        let (first, _) = eligible.next().or_bad_request("火蓝之心扭蛋池没有可抽取的物品")?;
        let index = if eligible.next().is_none() {
            first
        } else {
            let weights: Vec<_> = config.goods.iter().zip(&stock)
                .map(|(good, &left)| {
                    if left <= 0 || category.is_some_and(|value| value != good.category) {
                        return Ok(0);
                    }
                    RuleError::reject_if(good.weight == 0, "当前原包缺少该扭蛋池的物品权重")?;
                    (left as u64).checked_mul(good.weight)
                        .or_internal("火蓝之心扭蛋池权重溢出")
                })
                .collect::<RuleResult<_>>()?;
            select_weighted(&weights, &mut seed).or_internal("火蓝之心扭蛋池权重无效")?
        };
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
                rewards.extend(convert_reward(state, package, id, item, *previous)?);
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
    outcome.items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if id == ORIGINAL {
        dtnext_rules_core::mission::on_act3d0_draw(state, package, now, count)?;
    }
    Ok(outcome)
}

fn earned(state: &mut PlayerState, package: &Package, id: &str, item_id: &str) -> RuleResult<i64> {
    let Some(detail) = content::detail(package, id) else { return Ok(0) };
    let selection = faction(state, id);
    let mut earned = 0;
    for row in content::milestones(detail) {
        let mark = row.require_str("MileStoneId")?;
        if !state.contains(&["activity", TYPE, id, "milestone", "rewards", mark]) {
            continue;
        }
        let item = content::milestone_item(row, &selection).or_internal("火蓝之心里程碑奖励缺失")?;
        if item.require_str("Id")? == item_id {
            earned += item.require_i64("Count")?;
        }
    }
    for (pool, row) in content::dict(detail, "LimitedPoolList") {
        let goods = row.list("PoolItemInfo").or_internal("火蓝之心扭蛋池内容不完整")?;
        for good in goods.records() {
            if good.require_enum("GoodType", "enum__Torappu_Act3D0Data_GoodType")? == "SPECIAL" {
                continue;
            }
            let item = good.table("ItemInfo").or_internal("火蓝之心扭蛋池缺少物品")?;
            if item.require_str("Id")? == item_id {
                let total = good.require_i64("TotalCount")?;
                let left = remaining(state, id, pool, good.require_str("GoodId")?, total);
                earned += (total - left).saturating_mul(item.require_i64("Count")?);
            }
        }
    }
    Ok(earned)
}

fn convert_reward(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    reward: &RewardBundle,
    drawn_so_far: i64,
) -> RuleResult<Vec<RewardBundle>> {
    if id != RERUN {
        return Ok(vec![reward.clone()]);
    }
    let (cap, mut token) = some_or!(content::replication(package, &reward.id), return Ok(vec![reward.clone()]));
    let earned_in_original = earned(state, package, ORIGINAL, &reward.id)?.min(cap);
    let earned_in_rerun = earned(state, package, RERUN, &reward.id)? + drawn_so_far;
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
    Ok(items)
}

pub(crate) fn ticket(state: &mut PlayerState, activity_id: &str) -> i64 {
    state.get_i64_or_zero(&["activity", TYPE, activity_id, "ticket"])
}

fn add_ticket(state: &mut PlayerState, id: &str, quantity: i64) -> RuleResult {
    let next = ticket(state, id)
        .checked_add(quantity).filter(|&next| next >= 0).or_bad_request("黑曜石节门票不足")?;
    state.set_i64(&["activity", TYPE, id, "ticket"], next)?;
    Ok(())
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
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
    let next = state.get_i64_or_zero(path)
        .saturating_add(reward.count);
    state.set_i64(path, next)?;
    if id == ORIGINAL && item == "token_Obsidian" {
        if let Some(package) = package {
            dtnext_rules_core::mission::on_act3d0_obsidian_gain(state, package, now, reward.count)?;
        }
    }
    Ok(true)
}

pub(crate) mod mission_rules {
    use dtnext_data::Package;
    use dtnext_rules_core::mission::{param_at, MissionDef};
    use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};

    pub(crate) fn stage_matches(package: &Package, meta: &MissionDef, stage_id: &str, now: i64) -> bool {
        let stages = param_at(meta, 1);
        if stages.split('^').any(|id| id == stage_id) { return true; }
        let available = if super::active_id(package, now) == Some(super::ORIGINAL) {
            super::battle::original_open(stage_id, now)
        } else {
            package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id).is_some_and(|row| {
                row.i64("StartTs").is_some_and(|ts| ts <= now)
                    && row.i64("EndTs").is_some_and(|ts| ts <= 0 || now <= ts)
            })
        };
        available && stages.split('^').any(|base| {
            package.record(STAGE_TABLE, STAGES_CONTAINER, base).is_some_and(|row| {
                row.nonempty_str("HardStagedId") == Some(stage_id)
            })
        })
    }
}
