use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{List, Package, Record};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_state::PlayerState;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};

use super::{entries, rows, strings, Content, Progress, Upgrade};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::random::next_u64;
use crate::RuleError;

const AMIYA: &str = "char_002_amiya";
const PITY: &[&str] = &["halfidle", "normalPity"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Troop {
    #[serde(rename = "char", alias = "chars")]
    pub(super) chars: BTreeMap<String, Operator>,
    pub(super) trap: Vec<String>,
    pub(super) npc: Vec<String>,
    pub(super) assist: Vec<Value>,
    #[serde(deserialize_with = "bool_from_save")]
    pub(super) extra_assist: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Operator {
    pub(super) inst_id: i64,
    pub(super) char_id: String,
    pub(super) level: i64,
    #[serde(alias = "skillLvlWithSpec")]
    pub(super) skill_lvl: i64,
    pub(super) evolve_phase: i64,
    #[serde(deserialize_with = "bool_from_save")]
    pub(super) is_assist: bool,
    pub(super) default_skill_id: String,
    pub(super) default_equip_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Recruit {
    pub(super) pool_gain: BTreeMap<String, Vec<String>>,
    pub(super) pool_times: BTreeMap<String, i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PoolKind {
    Normal,
    Special,
    Pack,
    Direct,
}

impl PoolKind {
    fn read(pool: Record<'_>) -> Option<Self> {
        match pool.i64("PoolType")? {
            1 => Some(Self::Normal),
            2 => Some(Self::Special),
            3 => Some(Self::Pack),
            4 => Some(Self::Direct),
            _ => None,
        }
    }

    fn mobile(self) -> bool {
        matches!(self, Self::Special | Self::Pack)
    }
}

fn bool_from_save<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    match Value::deserialize(deserializer)? {
        Value::Bool(value) => Ok(value),
        Value::Number(value) if value.as_i64() == Some(0) => Ok(false),
        Value::Number(value) if value.as_i64() == Some(1) => Ok(true),
        _ => Err(serde::de::Error::custom("次生预案布尔值无效")),
    }
}

fn dictionary<'a>(parent: Record<'a>, field: &str, id: &str) -> Option<Record<'a>> {
    entries(parent.list(field)).find_map(|(key, record)| (key == id).then_some(record))
}

fn character<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
}

fn rarity(package: &Package, id: &str) -> Option<i64> {
    character(package, id).map(|row| row.i64("Rarity").unwrap_or(0))
}

fn owned(player: &mut PlayerState) -> BTreeMap<String, Value> {
    player
        .get(&["troop", "chars"])
        .and_then(|value| match value {
            Value::Object(chars) => Some(chars),
            _ => None,
        })
        .into_iter()
        .flat_map(|chars| chars.into_values())
        .filter_map(|value| Some((value.get("charId")?.as_str()?.to_owned(), value)))
        .collect()
}

fn by_char_id<'a>(troop: &'a Troop, id: &str) -> Option<&'a Operator> {
    troop.chars.values().find(|operator| operator.char_id == id)
}

fn recorded(recruit: &Recruit, id: &str) -> bool {
    recruit
        .pool_gain
        .values()
        .flatten()
        .any(|gained| gained == id)
}

fn appointed(troop: &Troop, recruit: &Recruit, id: &str) -> bool {
    recorded(recruit, id)
        || troop.npc.iter().any(|npc| npc == id)
        || by_char_id(troop, id).is_some_and(|operator| !operator.is_assist)
}

fn assist_id(assist: &Value) -> Option<&str> {
    assist.get("charId")?.as_str()
}

fn can_deploy_owned(
    owned: &BTreeMap<String, Value>,
    progress: &Progress,
    operator: &Operator,
) -> bool {
    let id = &operator.char_id;
    if progress.troop.npc.contains(id) {
        return true;
    }
    if operator.is_assist {
        return progress
            .troop
            .assist
            .iter()
            .any(|assist| assist_id(assist) == Some(id.as_str()));
    }
    owned.contains_key(id)
}

pub(super) fn can_deploy(
    player: &mut PlayerState,
    progress: &Progress,
    operator: &Operator,
) -> bool {
    can_deploy_owned(&owned(player), progress, operator)
}

fn add_operator(
    troop: &mut Troop,
    package: &Package,
    id: &str,
    is_assist: bool,
) -> Result<(), RuleError> {
    if by_char_id(troop, id).is_some() {
        return Ok(());
    }
    let rarity = rarity(package, id)
        .ok_or_else(|| RuleError::internal(format!("次生预案缺少干员配置 {id}")))?;
    // 活动干员使用独立实例编号，包括尚未持有的已任命干员。
    let inst_id = troop
        .chars
        .values()
        .map(|operator| operator.inst_id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("次生预案干员实例编号超限"))?;
    troop.chars.insert(
        inst_id.to_string(),
        Operator {
            char_id: id.to_owned(),
            inst_id,
            level: 1,
            skill_lvl: i64::from(rarity >= 2),
            is_assist,
            ..Operator::default()
        },
    );
    Ok(())
}

pub(super) fn init(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
) -> Result<(), RuleError> {
    let owned = owned(player);
    for (id, pool) in entries(content.detail.list("GachaPoolData")) {
        progress
            .recruit
            .pool_times
            .entry(id.to_owned())
            .or_default();
        if PoolKind::read(pool).is_some_and(PoolKind::mobile) {
            let gained = progress.recruit.pool_gain.entry(id.to_owned()).or_default();
            for id in gained.iter() {
                if !progress.troop.npc.contains(id) {
                    progress.troop.npc.push(id.clone());
                }
            }
        }
    }
    for id in progress.troop.npc.clone() {
        add_operator(&mut progress.troop, package, &id, false)?;
    }
    for id in owned.keys() {
        if id == AMIYA || rarity(package, id).is_some_and(|rarity| rarity <= 2) {
            add_operator(&mut progress.troop, package, id, false)?;
        }
    }
    let slots = super::tech::assist_slots(&progress.tech, content);
    if progress.troop.assist.len() < slots {
        progress.troop.assist.resize(slots, Value::Null);
    }
    Ok(())
}

fn cost_for_pool(pool: Record<'_>, used: i64, count: i64) -> Result<i64, RuleError> {
    let mut tiers = rows(pool.list("ConsumeData"))
        .filter_map(|row| Some((row.i64("GachaTimes")?, row.i64("Consume")?)))
        .collect::<Vec<_>>();
    tiers.sort_unstable_by_key(|(times, _)| *times);
    let &(_, last) = tiers
        .last()
        .ok_or_else(|| RuleError::internal("次生预案缺少任命消耗配置"))?;
    let cost = (1..=count)
        .map(|draw| {
            tiers
                .iter()
                .find(|(times, _)| *times >= used.saturating_add(draw))
                .map_or(last, |(_, cost)| *cost)
        })
        .sum();
    Ok(cost)
}

fn spend_balance(
    inventory: &BTreeMap<String, i64>,
    item: &str,
    cost: i64,
) -> Result<i64, RuleError> {
    if cost < 0 {
        return Err(RuleError::internal("次生预案道具消耗配置无效"));
    }
    let balance = *inventory.get(item).unwrap_or(&0);
    if balance < cost {
        return Err(RuleError::bad_request(format!(
            "次生预案道具 {item} 数量不足"
        )));
    }
    Ok(balance - cost)
}

fn pool_item(pool: Record<'_>) -> Result<&str, RuleError> {
    pool.str("ItemId")
        .ok_or_else(|| RuleError::internal("次生预案缺少任命道具配置"))
}

fn upcoming_draws(progress: &Progress, pool: &str) -> i64 {
    progress
        .recruit
        .pool_times
        .get(pool)
        .copied()
        .unwrap_or(0)
        .max(0)
}

fn ticket_item<'a>(content: &Content<'a>) -> Option<&'a str> {
    rows(content.detail.list("GachaPoolData"))
        .find(|pool| PoolKind::read(*pool) == Some(PoolKind::Direct))?
        .str("ItemId")
}

fn eligible_char(content: &Content<'_>, owned: &BTreeMap<String, Value>, id: &str) -> bool {
    dictionary(content.detail, "GachaCharData", id)
        .is_some_and(|row| !row.bool("IsLinkageChar").unwrap_or(false) || owned.contains_key(id))
}

fn normal_candidates<'a>(
    content: &Content<'a>,
    owned: &BTreeMap<String, Value>,
    package: &Package,
) -> [Vec<&'a str>; 4] {
    let reserved: BTreeSet<_> = rows(content.detail.list("GachaPoolData"))
        .filter(|pool| PoolKind::read(*pool).is_some_and(PoolKind::mobile))
        .flat_map(|pool| strings(pool.list("CharData")))
        .collect();
    let mut candidates: [Vec<&str>; 4] = std::array::from_fn(|_| Vec::new());
    for (id, row) in entries(content.detail.list("GachaCharData")) {
        if reserved.contains(id)
            || (row.bool("IsLinkageChar").unwrap_or(false) && !owned.contains_key(id))
        {
            continue;
        }
        if let Some(rank @ 2..=5) = rarity(package, id) {
            candidates[(rank - 2) as usize].push(id);
        }
    }
    for candidates in &mut candidates {
        candidates.sort_unstable();
    }
    candidates
}

fn roll_normal<'a>(
    candidates: &[Vec<&'a str>; 4],
    pity: i64,
    seed: &mut u64,
) -> Option<(usize, &'a str)> {
    // 活动帮助只公布保底规则。基础星级权重沿用标准寻访口径。
    let six_star = (2 + 2 * (pity - 49).clamp(0, 49)) as u64;
    let weights = [
        40 * (100 - six_star),
        50 * (100 - six_star),
        8 * (100 - six_star),
        six_star * 98,
    ];
    let total = weights
        .iter()
        .zip(candidates)
        .filter(|(_, group)| !group.is_empty())
        .map(|(weight, _)| *weight)
        .sum::<u64>();
    if total == 0 {
        return None;
    }
    let mut roll = next_u64(seed) % total;
    for (index, (weight, group)) in weights.into_iter().zip(candidates).enumerate() {
        if group.is_empty() {
            continue;
        }
        if roll < weight {
            let member = (next_u64(seed) % group.len() as u64) as usize;
            return Some((index, group[member]));
        }
        roll -= weight;
    }
    None
}

pub(super) fn recruit_normal(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    pool_id: &str,
    count: i64,
    mut seed: u64,
) -> Result<Value, RuleError> {
    let pool = dictionary(content.detail, "GachaPoolData", pool_id)
        .ok_or_else(|| RuleError::bad_request("次生预案任命池不存在"))?;
    let kind = PoolKind::read(pool)
        .filter(|kind| *kind != PoolKind::Direct)
        .ok_or_else(|| RuleError::bad_request("该任命池不支持随机任命"))?;
    let max = content.constants.i64("GachaNumMax").unwrap_or(99);
    if !(1..=max).contains(&count) || (kind == PoolKind::Pack && count != 1) {
        return Err(RuleError::bad_request("次生预案任命次数无效"));
    }
    let used = upcoming_draws(progress, pool_id);
    let item = pool_item(pool)?;
    let balance = spend_balance(&progress.inventory, item, cost_for_pool(pool, used, count)?)?;
    let mut pity = ext_get_i64(player, PITY).unwrap_or(0).clamp(0, 98);
    let mut targets = Vec::new();
    let mut tickets = 0;
    let mut troop = progress.troop.clone();
    let mut recruit = progress.recruit.clone();
    match kind {
        PoolKind::Normal => {
            let candidates = normal_candidates(content, &owned(player), package);
            for _ in 0..count {
                let (rank, id) = roll_normal(&candidates, pity, &mut seed)
                    .ok_or_else(|| RuleError::internal("次生预案随机任命池为空"))?;
                pity = if rank == 3 { 0 } else { pity + 1 };
                targets.push((id, [1, 1, 5, 10][rank]));
            }
        }
        PoolKind::Special => {
            let mut remaining: Vec<_> = strings(pool.list("CharData"))
                .filter(|id| !appointed(&troop, &recruit, id))
                .collect();
            if remaining.len() < count as usize {
                return Err(RuleError::bad_request("专项任命池中的剩余干员不足"));
            }
            for _ in 0..count {
                let index = (next_u64(&mut seed) % remaining.len() as u64) as usize;
                targets.push((remaining.remove(index), 0));
            }
        }
        PoolKind::Pack => {
            if used != 0 {
                return Err(RuleError::bad_request("该机动密令已使用"));
            }
            targets.extend(strings(pool.list("CharData")).map(|id| (id, 0)));
            if targets.is_empty() {
                return Err(RuleError::internal("机动密令的干员名单为空"));
            }
        }
        PoolKind::Direct => unreachable!(),
    }
    let mut new = Vec::new();
    let mut old = Vec::new();
    for (id, rebate) in targets {
        if appointed(&troop, &recruit, id) {
            old.push(id);
            tickets += rebate;
        } else {
            add_operator(&mut troop, package, id, false)?;
            recruit
                .pool_gain
                .entry(pool_id.to_owned())
                .or_default()
                .push(id.to_owned());
            new.push(id);
        }
        if kind.mobile() && !troop.npc.iter().any(|npc| npc == id) {
            troop.npc.push(id.to_owned());
        }
    }
    let rebate = if tickets > 0 {
        let ticket = ticket_item(content)
            .ok_or_else(|| RuleError::internal("次生预案缺少特约邀请函配置"))?;
        let stock = progress.inventory.get(ticket).copied().unwrap_or(0);
        Some((
            ticket,
            stock
                .checked_add(tickets)
                .ok_or_else(|| RuleError::internal("次生预案特约邀请函数量超限"))?,
        ))
    } else {
        None
    };
    recruit
        .pool_times
        .insert(pool_id.to_owned(), used.saturating_add(count));
    if kind == PoolKind::Normal {
        ext_set_i64(player, PITY, pity)?;
    }
    if let Some((ticket, _)) = rebate {
        super::notify_items(
            player,
            &progress.inventory,
            &BTreeMap::from([(ticket.to_owned(), tickets)]),
        )?;
    }
    progress.inventory.insert(item.to_owned(), balance);
    if let Some((ticket, stock)) = rebate {
        progress.inventory.insert(ticket.to_owned(), stock);
    }
    progress.troop = troop;
    progress.recruit = recruit;
    Ok(json!({"newChar": new, "oldChar": old, "ticketCount": tickets}))
}

pub(super) fn recruit_direct(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    pool_id: &str,
    char_id: &str,
) -> Result<Value, RuleError> {
    let pool = dictionary(content.detail, "GachaPoolData", pool_id)
        .filter(|pool| PoolKind::read(*pool) == Some(PoolKind::Direct))
        .ok_or_else(|| RuleError::bad_request("次生预案特约任命池不存在"))?;
    if !strings(pool.list("CharData")).any(|id| id == char_id)
        || rarity(package, char_id) != Some(5)
        || !eligible_char(content, &owned(player), char_id)
        || appointed(&progress.troop, &progress.recruit, char_id)
    {
        return Err(RuleError::bad_request("该干员无法特约任命"));
    }
    let used = upcoming_draws(progress, pool_id);
    let item = pool_item(pool)?;
    let balance = spend_balance(&progress.inventory, item, cost_for_pool(pool, used, 1)?)?;
    add_operator(&mut progress.troop, package, char_id, false)?;
    progress.inventory.insert(item.to_owned(), balance);
    progress
        .recruit
        .pool_times
        .insert(pool_id.to_owned(), used.saturating_add(1));
    progress
        .recruit
        .pool_gain
        .entry(pool_id.to_owned())
        .or_default()
        .push(char_id.to_owned());
    Ok(json!({"charId": char_id}))
}

fn tier(rarity: i64) -> String {
    format!("TIER_{}", rarity + 1)
}

fn phase_key(phase: i64) -> String {
    format!("PHASE_{phase}")
}

fn rank_cap<'a>(content: &Content<'a>, rank: i64, phase: i64) -> Option<Record<'a>> {
    let tier = dictionary(content.detail, "CharMaxRankData", &tier(rank))?;
    dictionary(tier, "MaxRankData", &phase_key(phase))
}

pub(super) fn battle_level_cap(
    package: &Package,
    content: &Content<'_>,
    operator: &Operator,
) -> Option<i64> {
    let rank = rarity(package, &operator.char_id)?;
    rank_cap(content, rank, operator.evolve_phase)?.i64("MaxLevel")
}

fn accumulated(
    list: Option<List<'_>>,
    level_field: &str,
    total_field: &str,
    level: i64,
) -> Result<i64, RuleError> {
    rows(list)
        .find(|row| row.i64(level_field) == Some(level))
        .and_then(|row| row.i64(total_field))
        .ok_or_else(|| {
            RuleError::internal(format!("次生预案缺少 {level_field} {level} 的培训消耗配置"))
        })
}

struct TrainingDiscount {
    phase: Option<i64>,
    skill: i64,
}

impl TrainingDiscount {
    fn for_operator(content: &Content<'_>, owned: Option<&Value>, mobile: bool) -> Self {
        if mobile {
            return Self {
                phase: content.constants.i64("MaxEvolvePhase"),
                skill: content
                    .constants
                    .i64("NpcMaxDiscountSkillLevel")
                    .unwrap_or(0),
            };
        }
        let Some(owned) = owned else {
            return Self {
                phase: None,
                skill: 0,
            };
        };
        let max_spec = std::iter::once(owned)
            .chain(
                owned
                    .get("tmpl")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|templates| templates.values()),
            )
            .filter_map(|profile| profile.get("skills").and_then(Value::as_array))
            .flatten()
            .filter_map(|skill| skill.get("specializeLevel").and_then(Value::as_i64))
            .max()
            .unwrap_or(0)
            .clamp(0, 3);
        let main_skill = owned
            .get("mainSkillLvl")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let minimum = content
            .constants
            .i64("DefaultMaxDiscountSkillLevel")
            .unwrap_or(0);
        Self {
            phase: Some(
                owned
                    .get("evolvePhase")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            ),
            skill: (main_skill.saturating_add(max_spec)).max(minimum),
        }
    }
}

fn discounted_cost(content: &Content<'_>, full: i64, eligible: i64) -> Result<i64, RuleError> {
    if eligible <= 0 {
        return Ok(full);
    }
    let ratio = content
        .constants
        .list("Discount")
        .and_then(|ratio| Some((ratio.i64(0)?, ratio.i64(1)?)))
        .filter(|(numerator, denominator)| {
            *denominator > 0 && (0..=*denominator).contains(numerator)
        })
        .ok_or_else(|| RuleError::internal("次生预案缺少培训折扣配置"))?;
    Ok(full - eligible + eligible * ratio.0 / ratio.1)
}

fn level_cost(
    content: &Content<'_>,
    operator: &Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> Result<i64, RuleError> {
    let phase = dictionary(
        content.detail,
        "CharRankData",
        &phase_key(operator.evolve_phase),
    )
    .ok_or_else(|| RuleError::internal("次生预案缺少等级培训表"))?;
    let list = phase.list("ExpData");
    // 等级档表示从该级升到下一级，最高等级本身没有经验档。
    let total_to = |level| {
        if level == 1 {
            Ok(0)
        } else {
            accumulated(list, "Level", "AccumulatedExp", level - 1)
        }
    };
    let full = total_to(dest)? - total_to(operator.level)?;
    let eligible = if discount
        .phase
        .is_some_and(|phase| phase >= operator.evolve_phase)
    {
        full
    } else {
        0
    };
    discounted_cost(content, full, eligible)
}

fn skill_cost(
    content: &Content<'_>,
    operator: &Operator,
    rank: i64,
    dest: i64,
    discount: &TrainingDiscount,
) -> Result<i64, RuleError> {
    let tier = dictionary(content.detail, "CharSkillRankData", &tier(rank))
        .ok_or_else(|| RuleError::internal("次生预案缺少技能培训表"))?;
    let list = tier.list("SkillRankData");
    let total_to = |level| {
        if level <= 1 {
            Ok(0)
        } else {
            accumulated(list, "SkillLevel", "AccumulatedCost", level)
        }
    };
    let current = total_to(operator.skill_lvl)?;
    let full = total_to(dest)? - current;
    let eligible = (total_to(dest.min(discount.skill))? - current).max(0);
    discounted_cost(content, full, eligible)
}

fn evolve_row<'a>(
    content: &Content<'a>,
    rank: i64,
    profession: i64,
    phase: i64,
) -> Option<Record<'a>> {
    let tier = dictionary(content.detail, "CharEvolveData", &tier(rank))?;
    let profession = rows(tier.list("ProfessionEvolveData"))
        .find(|row| row.i64("Profession") == Some(profession))?;
    dictionary(profession, "EvolveData", &phase_key(phase))
}

fn evolve(
    progress: &mut Progress,
    content: &Content<'_>,
    character: Record<'_>,
    rank: i64,
    cap: Record<'_>,
    operator: &mut Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> Result<Value, RuleError> {
    if operator.evolve_phase.checked_add(1) != Some(dest)
        || rank_cap(content, rank, dest).is_none()
        || Some(operator.level) != cap.i64("MaxLevel")
    {
        return Err(RuleError::bad_request("干员尚未满足本次精英化条件"));
    }
    let profession = character
        .i64("Profession")
        .ok_or_else(|| RuleError::internal("次生预案缺少干员职业配置"))?;
    let row = evolve_row(content, rank, profession, dest)
        .ok_or_else(|| RuleError::internal("次生预案缺少精英化消耗配置"))?;
    let item = row
        .str("ItemId")
        .ok_or_else(|| RuleError::internal("次生预案缺少精英化道具配置"))?;
    let full = row
        .i64("ItemCount")
        .ok_or_else(|| RuleError::internal("次生预案缺少精英化道具数量配置"))?;
    let eligible = if discount.phase.is_some_and(|phase| phase >= dest) {
        full
    } else {
        0
    };
    let cost = discounted_cost(content, full, eligible)?;
    let balance = spend_balance(&progress.inventory, item, cost)?;
    let rebate = row.str("RebateItemId").zip(row.i64("RebateItemCount"));
    let rebate_change = rebate
        .map(|(id, count)| {
            let stock = if id == item {
                balance
            } else {
                progress.inventory.get(id).copied().unwrap_or(0)
            };
            let balance = stock
                .checked_add(count)
                .ok_or_else(|| RuleError::internal("次生预案精英化奖励数量超限"))?;
            Ok::<_, RuleError>((id, balance))
        })
        .transpose()?;
    progress.inventory.insert(item.to_owned(), balance);
    if let Some((item, balance)) = rebate_change {
        progress.inventory.insert(item.to_owned(), balance);
    }
    operator.evolve_phase = dest;
    operator.level = 1;
    Ok(json!({
        "charId": operator.char_id,
        "currentEvolvePhase": dest,
        "item": rebate.map(|(item, count)| json!({"itemId": item, "count": count})),
    }))
}

pub(super) fn upgrade(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    char_id: &str,
    dest: i64,
    kind: Upgrade,
) -> Result<Value, RuleError> {
    let owned = owned(player);
    let (key, mut operator) = progress
        .troop
        .chars
        .iter()
        .find(|(_, operator)| {
            operator.char_id == char_id && can_deploy_owned(&owned, progress, operator)
        })
        .map(|(key, operator)| (key.clone(), operator.clone()))
        .ok_or_else(|| RuleError::bad_request("干员尚未加入战备"))?;
    let character =
        character(package, char_id).ok_or_else(|| RuleError::internal("次生预案缺少干员配置"))?;
    let rank = character.i64("Rarity").unwrap_or(0);
    let cap = rank_cap(content, rank, operator.evolve_phase)
        .ok_or_else(|| RuleError::internal("次生预案缺少干员培训上限配置"))?;
    let discount = TrainingDiscount::for_operator(
        content,
        owned.get(char_id),
        progress.troop.npc.iter().any(|id| id == char_id),
    );
    let (item_field, cost) = match kind {
        Upgrade::Level => {
            if dest <= operator.level || dest > cap.i64("MaxLevel").unwrap_or(0) {
                return Err(RuleError::bad_request("次生预案目标培训等级无效"));
            }
            let cost = level_cost(content, &operator, dest, &discount)?;
            operator.level = dest;
            ("LevelExpItemId", cost)
        }
        Upgrade::Skill => {
            if dest <= operator.skill_lvl.max(1) || dest > cap.i64("MaxSkillRank").unwrap_or(0) {
                return Err(RuleError::bad_request("次生预案目标技能等级无效"));
            }
            let cost = skill_cost(content, &operator, rank, dest, &discount)?;
            operator.skill_lvl = dest;
            ("SkillExpItemId", cost)
        }
        Upgrade::Evolve => {
            let response = evolve(
                progress,
                content,
                character,
                rank,
                cap,
                &mut operator,
                dest,
                &discount,
            )?;
            progress.troop.chars.insert(key, operator);
            return Ok(response);
        }
    };
    let item = content
        .constants
        .str(item_field)
        .ok_or_else(|| RuleError::internal("次生预案缺少培训道具配置"))?;
    let balance = spend_balance(&progress.inventory, item, cost)?;
    progress.inventory.insert(item.to_owned(), balance);
    progress.troop.chars.insert(key, operator);
    Ok(json!({"charId": char_id, "currentLvl": dest}))
}

fn remove_assist(
    troop: &mut Troop,
    recruit: &Recruit,
    owned: &BTreeMap<String, Value>,
    package: &Package,
    char_id: &str,
) {
    let keep_appointment = recorded(recruit, char_id)
        || troop.npc.iter().any(|id| id == char_id)
        || (owned.contains_key(char_id)
            && (char_id == AMIYA || rarity(package, char_id).is_some_and(|rank| rank <= 2)));
    let Some((key, operator)) = troop
        .chars
        .iter_mut()
        .find(|(_, operator)| operator.is_assist && operator.char_id == char_id)
    else {
        return;
    };
    if !keep_appointment {
        let key = key.clone();
        troop.chars.remove(&key);
        return;
    }
    operator.is_assist = false;
    if !owned.contains_key(char_id) && !troop.npc.iter().any(|id| id == char_id) {
        operator.level = 1;
        operator.evolve_phase = 0;
        operator.skill_lvl = i64::from(rarity(package, char_id).is_some_and(|rarity| rarity >= 2));
        operator.default_skill_id.clear();
        operator.default_equip_id.clear();
    }
}

pub(super) fn set_assist(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    index: i64,
    assist_friend: &Value,
) -> Result<Value, RuleError> {
    let slots = super::tech::assist_slots(&progress.tech, content);
    let index = usize::try_from(index)
        .ok()
        .filter(|index| *index < slots)
        .ok_or_else(|| RuleError::bad_request("次生预案助战槽位尚未解锁"))?;
    let selected = if assist_friend.is_null() {
        None
    } else {
        let assist = assist_friend
            .get("assistChar")
            .and_then(Value::as_object)
            .ok_or_else(|| RuleError::bad_request("次生预案助战干员数据无效"))?;
        let id = assist
            .get("charId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::bad_request("次生预案助战干员缺少编号"))?;
        Some((id, Value::Object(assist.clone())))
    };
    let owned = owned(player);
    let mut troop = progress.troop.clone();
    let mut recruit = progress.recruit.clone();
    if troop.assist.len() < slots {
        troop.assist.resize(slots, Value::Null);
    }
    let old = assist_id(&troop.assist[index]).map(str::to_owned);
    if let Some((id, assist)) = selected {
        let is_appointed = appointed(&troop, &recruit, id);
        let is_previous_assist = troop
            .assist
            .iter()
            .any(|assist| assist_id(assist) == Some(id));
        let is_pack = rows(content.detail.list("GachaPoolData"))
            .filter(|pool| PoolKind::read(*pool) == Some(PoolKind::Pack))
            .any(|pool| strings(pool.list("CharData")).any(|char_id| char_id == id));
        if strings(content.constants.list("ForbiddenAssistCharIds")).any(|char_id| char_id == id)
            || is_pack
            || !eligible_char(content, &owned, id)
            || troop.npc.iter().any(|npc| npc == id)
            || (!troop.extra_assist && !is_appointed)
            || (is_appointed && owned.contains_key(id) && !is_previous_assist)
        {
            return Err(RuleError::bad_request("该干员无法加入助战"));
        }
        if is_appointed && !recorded(&recruit, id) {
            // 导入存档可能只在活动编队中保存随机任命记录。
            if let Some((pool, _)) = entries(content.detail.list("GachaPoolData"))
                .find(|(_, pool)| PoolKind::read(*pool) == Some(PoolKind::Normal))
            {
                recruit
                    .pool_gain
                    .entry(pool.to_owned())
                    .or_default()
                    .push(id.to_owned());
            }
        }
        add_operator(&mut troop, package, id, true)?;
        if let Some(operator) = troop
            .chars
            .values_mut()
            .find(|operator| operator.char_id == id)
        {
            operator.is_assist = true;
        }
        for slot in &mut troop.assist {
            if assist_id(slot) == Some(id) {
                *slot = Value::Null;
            }
        }
        troop.assist[index] = assist;
    } else {
        troop.assist[index] = Value::Null;
    }
    if let Some(old) = old {
        if !troop
            .assist
            .iter()
            .any(|assist| assist_id(assist) == Some(&old))
        {
            remove_assist(&mut troop, &recruit, &owned, package, &old);
        }
    }
    progress.recruit = recruit;
    progress.troop = troop;
    Ok(json!({}))
}
