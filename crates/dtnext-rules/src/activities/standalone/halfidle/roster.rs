use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, character_rarity};
use serde::{Deserialize, Deserializer, Serialize};
use super::{entries, rows, strings, Content, Progress, Upgrade};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::random::next_u64;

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

fn character<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
}

fn rarity(package: &Package, id: &str) -> Option<i64> {
    character_rarity(&character(package, id)?)
}

type OwnedInstances = BTreeMap<String, Arc<str>>;

pub(super) fn owned(player: &mut PlayerState) -> OwnedInstances {
    player
        .object_rows(&["troop", "chars"])
        .into_iter()
        .flatten()
        .filter_map(|(inst, row)| Some((row.get_str("charId")?.into_owned(), Arc::clone(inst))))
        .collect()
}

fn initial_operator(package: &Package, id: &str) -> bool {
    id == AMIYA || rarity(package, id).is_some_and(|rank| rank <= 2)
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
        || troop.chars.values().any(|operator| operator.char_id == id && !operator.is_assist)
}

fn assist_id(assist: &Value) -> Option<&str> {
    assist.get("charId")?.as_str()
}

impl Troop {
    fn has_assist(&self, id: &str) -> bool {
        self.assist.iter().any(|slot| assist_id(slot) == Some(id))
    }
}

pub(super) fn can_deploy(
    owned: &OwnedInstances,
    progress: &Progress,
    operator: &Operator,
) -> bool {
    let id = &operator.char_id;
    if progress.troop.npc.contains(id) {
        return true;
    }
    if operator.is_assist {
        return progress.troop.has_assist(id);
    }
    owned.contains_key(id)
}

fn add_operator(
    chars: &mut BTreeMap<String, Operator>,
    package: &Package,
    id: &str,
    is_assist: bool,
) -> RuleResult {
    if let Some(operator) = chars.values_mut().find(|operator| operator.char_id == id) {
        operator.is_assist |= is_assist;
        return Ok(());
    }
    let rarity = rarity(package, id)
        .ok_or_else(|| RuleError::internal(format!("次生预案缺少干员配置 {id}")))?;
    // 活动干员使用独立实例编号，包括尚未持有的已任命干员。
    let inst_id = chars
        .values()
        .map(|operator| operator.inst_id)
        .max().unwrap_or(0).checked_add(1).or_internal("次生预案干员实例编号超限")?;
    chars.insert(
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
) -> RuleResult {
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
    for id in &progress.troop.npc {
        add_operator(&mut progress.troop.chars, package, id, false)?;
    }
    for id in owned(player).keys() {
        if initial_operator(package, id) {
            add_operator(&mut progress.troop.chars, package, id, false)?;
        }
    }
    super::tech::sync_assists(progress, content)
}

fn cost_for_pool(pool: Record<'_>, used: i64, count: i64) -> RuleResult<i64> {
    let mut tiers = rows(pool.list("ConsumeData"))
        .filter_map(|row| Some((row.i64("GachaTimes")?, row.i64("Consume")?)))
        .collect::<Vec<_>>();
    tiers.sort_unstable_by_key(|(times, _)| *times);
    let &(_, last) = tiers
        .last().or_internal("次生预案缺少任命消耗配置")?;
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

fn spend_balance(inventory: &BTreeMap<String, i64>, item: &str, cost: i64) -> RuleResult<i64> {
    RuleError::internal_if(cost < 0, "次生预案道具消耗配置无效")?;
    let balance = *inventory.get(item).unwrap_or(&0);
    if balance < cost {
        return Err(RuleError::bad_request(format!(
            "次生预案道具 {item} 数量不足"
        )));
    }
    Ok(balance - cost)
}

fn pool_item(pool: Record<'_>) -> RuleResult<&str> {
    pool.str("ItemId").or_internal("次生预案缺少任命道具配置")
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

fn pools<'a>(content: &Content<'a>) -> impl Iterator<Item = Record<'a>> {
    entries(content.detail.list("GachaPoolData")).map(|(_, pool)| pool)
}

fn ticket_item<'a>(content: &Content<'a>) -> Option<&'a str> {
    pools(content)
        .find(|pool| PoolKind::read(*pool) == Some(PoolKind::Direct))?
        .str("ItemId")
}

fn eligible_char(row: Record<'_>, owned: &OwnedInstances, id: &str) -> bool {
    row.bool("IsLinkageChar") != Some(true) || owned.contains_key(id)
}

fn normal_candidates<'a>(
    content: &Content<'a>,
    owned: &OwnedInstances,
    package: &Package,
) -> [Vec<&'a str>; 4] {
    let reserved: BTreeSet<_> = pools(content)
        .filter(|pool| PoolKind::read(*pool).is_some_and(PoolKind::mobile))
        .flat_map(|pool| strings(pool.list("CharData")))
        .collect();
    let mut candidates: [Vec<&str>; 4] = std::array::from_fn(|_| Vec::new());
    for (id, row) in entries(content.detail.list("GachaCharData")) {
        if reserved.contains(id) || !eligible_char(row, owned, id) {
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
) -> RuleResult<Value> {
    let pool = content.detail.dict_record("GachaPoolData", pool_id).or_bad_request("次生预案任命池不存在")?;
    let kind = PoolKind::read(pool)
        .filter(|kind| *kind != PoolKind::Direct).or_bad_request("该任命池不支持随机任命")?;
    let max = content.constants.i64("GachaNumMax").or_internal("次生预案缺少任命次数上限")?;
    RuleError::reject_if(!(1..=max).contains(&count) || (kind == PoolKind::Pack && count != 1), "次生预案任命次数无效")?;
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
                    .or_internal("次生预案随机任命池为空")?;
                pity = if rank == 3 { 0 } else { pity + 1 };
                targets.push((id, [1, 1, 5, 10][rank]));
            }
        }
        PoolKind::Special => {
            let mut remaining: Vec<_> = strings(pool.list("CharData"))
                .filter(|id| !appointed(&troop, &recruit, id))
                .collect();
            RuleError::reject_if(remaining.len() < count as usize, "专项任命池中的剩余干员不足")?;
            for _ in 0..count {
                let index = (next_u64(&mut seed) % remaining.len() as u64) as usize;
                targets.push((remaining.remove(index), 0));
            }
        }
        PoolKind::Pack => {
            RuleError::reject_if(used != 0, "该机动密令已使用")?;
            targets.extend(strings(pool.list("CharData")).map(|id| (id, 0)));
            RuleError::internal_if(targets.is_empty(), "机动密令的干员名单为空")?;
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
            add_operator(&mut troop.chars, package, id, false)?;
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
        let ticket = ticket_item(content).or_internal("次生预案缺少特约邀请函配置")?;
        let stock = progress.inventory.get(ticket).copied().unwrap_or(0);
        Some((
            ticket,
            stock.checked_add(tickets).or_internal("次生预案特约邀请函数量超限")?,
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
) -> RuleResult<Value> {
    let pool = content.detail.dict_record("GachaPoolData", pool_id)
        .filter(|pool| PoolKind::read(*pool) == Some(PoolKind::Direct))
        .or_bad_request("次生预案特约任命池不存在")?;
    if !strings(pool.list("CharData")).any(|id| id == char_id)
        || rarity(package, char_id) != Some(5)
        || !content.detail.dict_record("GachaCharData", char_id)
            .is_some_and(|row| eligible_char(row, &owned(player), char_id))
        || appointed(&progress.troop, &progress.recruit, char_id)
    {
        return Err(RuleError::bad_request("该干员无法特约任命"));
    }
    let used = upcoming_draws(progress, pool_id);
    let item = pool_item(pool)?;
    let balance = spend_balance(&progress.inventory, item, cost_for_pool(pool, used, 1)?)?;
    add_operator(&mut progress.troop.chars, package, char_id, false)?;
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

struct RankCap {
    level: i64,
    skill: i64,
}

fn rank_cap(content: &Content<'_>, rank: i64, phase: i64) -> Option<RankCap> {
    let tier = content.detail.dict_record("CharMaxRankData", &tier(rank))?;
    let cap = tier.dict_record("MaxRankData", &phase_key(phase))?;
    Some(RankCap {
        level: cap.i64("MaxLevel")?,
        skill: cap.i64("MaxSkillRank")?,
    })
}

pub(super) fn battle_level_cap(
    package: &Package,
    content: &Content<'_>,
    operator: &Operator,
) -> Option<i64> {
    let rank = rarity(package, &operator.char_id)?;
    Some(rank_cap(content, rank, operator.evolve_phase)?.level)
}

fn accumulated(
    list: Option<List<'_>>,
    level_field: &str,
    total_field: &str,
    level: i64,
) -> RuleResult<i64> {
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
    fn for_operator(content: &Content<'_>, owned: Option<&Value>, mobile: bool) -> RuleResult<Self> {
        if mobile {
            return Ok(Self {
                phase: Some(content.constants.require_i64("MaxEvolvePhase")?),
                skill: content.constants.require_i64("NpcMaxDiscountSkillLevel")?,
            });
        }
        let Some(owned) = owned else {
            return Ok(Self {
                phase: None,
                skill: 0,
            });
        };
        let max_spec = std::iter::once(owned)
            .chain(
                owned.field_object("tmpl")
                    .into_iter()
                    .flat_map(|templates| templates.values()),
            )
            .filter_map(|profile| profile.field_array("skills"))
            .flatten()
            .filter_map(|skill| skill.field_i64("specializeLevel"))
            .max()
            .unwrap_or(0)
            .clamp(0, 3);
        let main_skill = owned.field_i64("mainSkillLvl")
            .unwrap_or(0);
        let minimum = content.constants.require_i64("DefaultMaxDiscountSkillLevel")?;
        Ok(Self {
            phase: Some(
                owned.field_i64("evolvePhase")
                    .unwrap_or(0),
            ),
            skill: (main_skill.saturating_add(max_spec)).max(minimum),
        })
    }
}

fn discounted_cost(content: &Content<'_>, full: i64, eligible: i64) -> RuleResult<i64> {
    if eligible <= 0 {
        return Ok(full);
    }
    let ratio = content
        .constants
        .list("Discount")
        .and_then(|ratio| Some((ratio.i64(0)?, ratio.i64(1)?)))
        .filter(|(numerator, denominator)| {
            *denominator > 0 && (0..=*denominator).contains(numerator)
        }).or_internal("次生预案缺少培训折扣配置")?;
    Ok(full - eligible + eligible * ratio.0 / ratio.1)
}

fn level_cost(
    content: &Content<'_>,
    operator: &Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> RuleResult<i64> {
    let phase = content.detail.dict_record("CharRankData", &phase_key(operator.evolve_phase))
        .or_internal("次生预案缺少等级培训表")?;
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
) -> RuleResult<i64> {
    let tier = content.detail.dict_record("CharSkillRankData", &tier(rank))
        .or_internal("次生预案缺少技能培训表")?;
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
    profession: &str,
    phase: i64,
) -> Option<Record<'a>> {
    let tier = content.detail.dict_record("CharEvolveData", &tier(rank))?;
    let profession = tier.dict_record("ProfessionEvolveData", profession)?;
    profession.dict_record("EvolveData", &phase_key(phase))
}

fn evolve(
    progress: &mut Progress,
    content: &Content<'_>,
    character: Record<'_>,
    rank: i64,
    cap: RankCap,
    operator: &mut Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> RuleResult<Value> {
    if operator.evolve_phase.checked_add(1) != Some(dest)
        || rank_cap(content, rank, dest).is_none()
        || operator.level != cap.level
    {
        return Err(RuleError::bad_request("干员尚未满足本次精英化条件"));
    }
    let profession = character.enum_name("Profession", dtnext_data::enums::PROFESSION_CATEGORY)
        .or_internal("次生预案缺少干员职业配置")?;
    let row = evolve_row(content, rank, profession, dest).or_internal("次生预案缺少精英化消耗配置")?;
    let item = row.str("ItemId").or_internal("次生预案缺少精英化道具配置")?;
    let full = row.i64("ItemCount").or_internal("次生预案缺少精英化道具数量配置")?;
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
            let balance = stock.checked_add(count).or_internal("次生预案精英化奖励数量超限")?;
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
) -> RuleResult<Value> {
    let owned = owned(player);
    let (key, mut operator) = progress
        .troop
        .chars
        .iter()
        .find(|(_, operator)| {
            operator.char_id == char_id && can_deploy(&owned, progress, operator)
        }).map(|(key, operator)| (key.clone(), operator.clone())).or_bad_request("干员尚未加入战备")?;
    let character =
        character(package, char_id).or_internal("次生预案缺少干员配置")?;
    let rank = character_rarity(&character).or_internal("次生预案缺少干员稀有度配置")?;
    let cap = rank_cap(content, rank, operator.evolve_phase).or_internal("次生预案缺少干员培训上限配置")?;
    let profile = owned.get(char_id).and_then(|inst| player.get(&["troop", "chars", inst]));
    let discount = TrainingDiscount::for_operator(
        content,
        profile.as_ref(),
        progress.troop.npc.iter().any(|id| id == char_id),
    )?;
    let (item_field, cost) = match kind {
        Upgrade::Level => {
            RuleError::reject_if(dest <= operator.level || dest > cap.level, "次生预案目标培训等级无效")?;
            let cost = level_cost(content, &operator, dest, &discount)?;
            operator.level = dest;
            ("LevelExpItemId", cost)
        }
        Upgrade::Skill => {
            RuleError::reject_if(dest <= operator.skill_lvl.max(1) || dest > cap.skill, "次生预案目标技能等级无效")?;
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
        .str(item_field).or_internal("次生预案缺少培训道具配置")?;
    let balance = spend_balance(&progress.inventory, item, cost)?;
    progress.inventory.insert(item.to_owned(), balance);
    progress.troop.chars.insert(key, operator);
    Ok(json!({"charId": char_id, "currentLvl": dest}))
}

fn remove_assist(
    troop: &mut Troop,
    recruit: &Recruit,
    owned: &OwnedInstances,
    package: &Package,
    char_id: &str,
) {
    let mobile = troop.npc.iter().any(|id| id == char_id);
    let owned = owned.contains_key(char_id);
    let keep_appointment = recorded(recruit, char_id)
        || mobile
        || (owned && initial_operator(package, char_id));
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
    if !owned && !mobile {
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
) -> RuleResult<Value> {
    let slots = super::tech::assist_slots(&progress.tech, content)?;
    let index = usize::try_from(index)
        .ok().filter(|index| *index < slots).or_bad_request("次生预案助战槽位尚未解锁")?;
    let selected = if assist_friend.is_null() {
        None
    } else {
        let assist = &assist_friend["assistChar"];
        let id = assist_id(assist).or_bad_request("次生预案助战干员缺少编号")?;
        Some((id, assist))
    };
    let owned = owned(player);
    let troop = &mut progress.troop;
    let recruit = &mut progress.recruit;
    let old = assist_id(&troop.assist[index]).map(str::to_owned);
    if let Some((id, assist)) = selected {
        let is_appointed = appointed(troop, recruit, id);
        let is_pack = pools(content)
            .filter(|pool| PoolKind::read(*pool) == Some(PoolKind::Pack))
            .any(|pool| strings(pool.list("CharData")).any(|char_id| char_id == id));
        if strings(content.constants.list("ForbiddenAssistCharIds")).any(|char_id| char_id == id)
            || is_pack
            || !content.detail.dict_record("GachaCharData", id)
                .is_some_and(|row| eligible_char(row, &owned, id))
            || troop.npc.iter().any(|npc| npc == id)
            || (!troop.extra_assist && !is_appointed)
            || (is_appointed && owned.contains_key(id) && !troop.has_assist(id))
        {
            return Err(RuleError::bad_request("该干员无法加入助战"));
        }
        add_operator(&mut troop.chars, package, id, true)?;
        if is_appointed && !recorded(recruit, id) {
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
        for slot in &mut troop.assist {
            if assist_id(slot) == Some(id) {
                *slot = Value::Null;
            }
        }
        troop.assist[index] = assist.clone();
    } else {
        troop.assist[index] = Value::Null;
    }
    if let Some(old) = old.filter(|id| !troop.has_assist(id)) {
        remove_assist(troop, recruit, &owned, package, &old);
    }
    Ok(json!({}))
}
