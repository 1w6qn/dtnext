use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PoolKind {
    Normal,
    Special,
    Pack,
    Direct,
}

impl PoolKind {
    pub(super) fn read(pool: Record<'_>) -> Option<Self> {
        match pool.i64("PoolType")? {
            1 => Some(Self::Normal),
            2 => Some(Self::Special),
            3 => Some(Self::Pack),
            4 => Some(Self::Direct),
            _ => None,
        }
    }

    pub(super) fn mobile(self) -> bool {
        matches!(self, Self::Special | Self::Pack)
    }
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

pub(super) fn spend_balance(inventory: &BTreeMap<String, i64>, item: &str, cost: i64) -> RuleResult<i64> {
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

pub(super) fn pools<'a>(content: &Content<'a>) -> impl Iterator<Item = Record<'a>> {
    entries(content.detail.list("GachaPoolData")).map(|(_, pool)| pool)
}

fn ticket_item<'a>(content: &Content<'a>) -> Option<&'a str> {
    pools(content)
        .find(|pool| PoolKind::read(*pool) == Some(PoolKind::Direct))?
        .str("ItemId")
}

pub(super) fn eligible_char(row: Record<'_>, owned: &OwnedInstances, id: &str) -> bool {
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
        if let Some(rank @ 2..=5) = char_rarity(package, id) {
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
    let groups = weights.into_iter().enumerate().filter(|&(i, _)| !candidates[i].is_empty());
    let total = groups.clone().map(|(_, weight)| weight).sum::<u64>();
    if total == 0 {
        return None;
    }
    let rank = random::weighted_at(random::uniform(seed, total), groups)?;
    let group = &candidates[rank];
    Some((rank, group[random::index(seed, group.len())]))
}

pub(in super::super) fn recruit_normal(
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
                let index = random::index(&mut seed, remaining.len());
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
        super::super::notify_items(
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

pub(in super::super) fn recruit_direct(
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
        || char_rarity(package, char_id) != Some(5)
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
