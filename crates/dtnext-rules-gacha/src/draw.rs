//! Draw command: validate price and pool before applying pity and real grants.

use super::*;
use dtnext_rules_core::{random, reset};

struct LinkageWell {
    threshold: i64,
    target: String,
    looping: bool,
}

/// 不同期新人名单共用一个存档名额。首次确定后保留原名单和累计次数。
fn newbee_cnt(state: &mut PlayerState) -> i64 {
    state.get_i64_or_zero(&["gacha", "newbee", "cnt"])
}

fn assert_newbee_quota(state: &mut PlayerState, pool: &PoolInfo, count: i64) -> RuleResult {
    if pool.rule_type != "NEWBEE" {
        return Ok(());
    }
    let limit = pool
        .times
        .or_internal("内容包缺少有效的新手寻访次数 GachaTimes")?;
    let used = newbee_cnt(state);
    let assigned = state
        .get_str(&["gacha", "newbee", "poolId"])
        .filter(|id| !id.is_empty());
    if assigned.as_ref().is_some_and(|id| *id != pool.pool_id)
        || ((assigned.is_some() || used > 0)
            && state.get_i64(&["gacha", "newbee", "openFlag"]) == Some(0))
    {
        return Err(RuleError::bad_request("该新人寻访未开放或已关闭"));
    }
    if used < 0 || used > limit - count {
        return Err(RuleError::bad_request(format!(
            "新手池抽取次数已用完（{used}/{limit}）"
        )));
    }
    Ok(())
}

fn advance_newbee(state: &mut PlayerState, pool: &PoolInfo) -> RuleResult<bool> {
    if pool.rule_type != "NEWBEE" {
        return Ok(false);
    }
    let next = newbee_cnt(state) + 1;
    let limit = pool
        .times
        .or_internal("内容包缺少有效的新手寻访次数 GachaTimes")?;
    state.set_value(
        &["gacha", "newbee", "poolId"],
        Value::String(pool.pool_id.clone()),
    )?;
    state.set_i64(&["gacha", "newbee", "cnt"], next)?;
    let last = next >= limit;
    state.set_i64(&["gacha", "newbee", "openFlag"], if last { 0 } else { 1 })?;
    // Only force the final six-star if this account has not already obtained a six-star here.
    // Older/imported histories without a trustworthy counter retain the existing minimum guarantee.
    let non_hit = ext_get_i64(state, &["gacha", "normal", &pool.pool_id, "nonHit"]);
    let previous_count = state.get_i64_or_zero(&["gacha", "normal", &pool.pool_id, "cnt"]);
    Ok(last
        && !non_hit.is_some_and(|misses| {
            previous_count == next - 1 && misses >= 0 && misses < previous_count
        }))
}

/// 限定池每日免费次数按国服游戏日刷新，窗口与实际抽取共用最后开放秒。
fn refresh_limit_free(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool_id: &str,
    now: i64,
) -> RuleResult {
    let free = some_or!(tables.free.get(pool_id), return Ok(()));
    let day = reset::game_day_key(now);
    if ext_get_i64(state, &["gacha", "limit", pool_id, "freeDay"]) == Some(day) {
        return Ok(());
    }
    let count = if free.available(now) { free.count } else { 0 };
    ext_set_i64(state, &["gacha", "limit", pool_id, "freeDay"], day)?;
    state.set_i64(&["gacha", "limit", pool_id, "leastFree"], count)?;
    Ok(())
}

fn advance_limit_cnt(state: &mut PlayerState, pool_id: &str) -> RuleResult {
    let cnt = state.get_i64_or_zero(&["gacha", "limit", pool_id, "poolCnt"]) + 1;
    state.set_i64(&["gacha", "limit", pool_id, "poolCnt"], cnt)?;
    Ok(())
}

impl LinkageWell {
    fn for_pool(package: &Package, pool: &PoolInfo, detail: &Value) -> Option<Self> {
        if pool.rule_type != "LINKAGE" || pool.linkage_rule_id.is_empty() {
            return None;
        }
        let (threshold, looping) = if pool.loop_target_6_count > 0 {
            (pool.loop_target_6_count, true)
        } else if pool.guarantee_target_6_count > 0 {
            (pool.guarantee_target_6_count, false)
        } else {
            return None;
        };
        let target = if pool.guarantee_target_6_char.is_empty() {
            // 旧联动没有独立目标字段，以详情中的首个 UP 六星为准。
            string_list(per_char_entry(detail, SIX_STAR)?.get("charIdList"))
                .into_iter()
                .next()?
        } else {
            pool.guarantee_target_6_char.clone()
        };
        if target.is_empty() || !char_exists(package, &target) {
            return None;
        }
        Some(Self {
            threshold,
            target,
            looping,
        })
    }

    fn reset(&self, state: &mut PlayerState, pool: &PoolInfo, active: bool) -> RuleResult {
        let id = pool.pool_id.as_str();
        let rule = pool.linkage_rule_id.as_str();
        let target = if active { self.target.as_str() } else { "" };
        let remaining = if active { self.threshold } else { 0 };
        state.set_value(&["gacha", "linkage", id, rule, "must6"], json!(active))?;
        state.set_value(&["gacha", "linkage", id, rule, "must6Char"], json!(target))?;
        state.set_i64(&["gacha", "linkage", id, rule, "must6Count"], remaining)?;
        Ok(())
    }

    fn before(&self, state: &mut PlayerState, pool: &PoolInfo, ordinal: i64) -> LinkageDraw<'_> {
        let id = pool.pool_id.as_str();
        let rule = pool.linkage_rule_id.as_str();
        if self.looping {
            let count = state
                .get_i64(&["gacha", "linkage", id, rule, "must6Count"])
                .unwrap_or(self.threshold);
            let target = (count <= 1).then(|| {
                state
                    .get_str(&["gacha", "linkage", id, rule, "must6Char"])
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| self.target.clone())
            });
            LinkageDraw {
                well: self,
                target,
                remaining_if_missed: Some(count.saturating_sub(1).max(1)),
            }
        } else {
            let active = state
                .get(&["gacha", "linkage", id, rule, "must6"])
                .and_then(|value| value.as_bool())
                .unwrap_or(true);
            LinkageDraw {
                well: self,
                target: (active && ordinal >= self.threshold).then(|| self.target.clone()),
                remaining_if_missed: active.then(|| (self.threshold - ordinal).max(0)),
            }
        }
    }
}

struct LinkageDraw<'a> {
    well: &'a LinkageWell,
    target: Option<String>,
    remaining_if_missed: Option<i64>,
}

impl LinkageDraw<'_> {
    fn finish(self, state: &mut PlayerState, pool: &PoolInfo, char_id: &str) -> RuleResult {
        let id = pool.pool_id.as_str();
        let rule = pool.linkage_rule_id.as_str();
        if !state.contains(&["gacha", "linkage", id, rule]) {
            self.well.reset(state, pool, true)?;
        }
        if char_id == self.well.target {
            self.well.reset(state, pool, self.well.looping)?;
        } else if let Some(remaining) = self.remaining_if_missed {
            state.set_i64(&["gacha", "linkage", id, rule, "must6Count"], remaining)?;
        }
        Ok(())
    }
}

pub(super) struct Rng {
    state: u64,
}

impl Rng {
    fn from_seed(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_f64(&mut self) -> f64 {
        random::next_f64(&mut self.state)
    }

    pub(super) fn pick<'a>(&mut self, items: &'a [String]) -> Option<&'a String> {
        if items.is_empty() {
            return None;
        }
        let index = random::next_u64(&mut self.state) % items.len() as u64;
        items.get(index as usize)
    }

    fn weighted(&mut self, weights: &[(i64, f64)]) -> Option<i64> {
        let (&(last, _), rest) = weights.split_last()?;
        let total: f64 = weights.iter().map(|(_, weight)| *weight).sum();
        let mut point = self.next_f64() * total;
        for &(rank, weight) in rest {
            if point < weight {
                return Some(rank);
            }
            point -= weight;
        }
        Some(last)
    }
}

fn roll_rank(
    rng: &mut Rng,
    draw: &DrawPool<'_>,
    non_hit: i64,
    guaranteed_five: bool,
) -> RuleResult<i64> {
    if rng.next_f64() < draw.six_star.rate(non_hit) {
        return Ok(SIX_STAR);
    }
    match rng.weighted(&draw.non_six_weights) {
        Some(rank) if !guaranteed_five || rank >= FIVE_STAR => Ok(rank),
        _ if guaranteed_five => Ok(FIVE_STAR),
        _ => Err(RuleError::internal(format!(
            "卡池 {} 缺少非六星抽取权重",
            draw.pool.pool_id
        ))),
    }
}

fn choose_char(rng: &mut Rng, draw: &DrawPool<'_>, rank: i64) -> RuleResult<String> {
    let detail = draw.detail;
    let pool = draw.pool;
    if let Some(up) = &draw.up {
        if let Some(selection) = draw
            .tables
            .selections
            .get(&pool.pool_id)
            .and_then(|ranks| ranks.iter().find(|entry| entry.rank == rank))
        {
            let chosen = up_for_rank(up, rank);
            let candidates = if rng.next_f64() < selection.percent {
                chosen
            } else {
                avail_chars(detail, rank)
                    .into_iter()
                    .filter(|id| !chosen.contains(id))
                    .collect()
            };
            return rng
                .pick(&candidates)
                .cloned()
                .or_internal("自选卡池候选列表为空");
        }
    }
    let static_entry = per_char_entry(detail, rank);
    let candidates: Vec<String> = if let Some(entry) = static_entry {
        let percent = entry["percent"]
            .as_f64()
            .or_internal("当期寻访缺少 UP 概率")?;
        let count = entry
            .field_i64("count")
            .or_internal("当期寻访缺少 UP 数量")?;
        let up_set = string_list(entry.get("charIdList"));
        if rng.next_f64() < percent * count as f64 {
            up_set
        } else {
            let candidates = avail_chars(detail, rank)
                .into_iter()
                .filter(|id| !up_set.contains(id));
            let weights = detail
                .field_array("weightUpCharInfoList")
                .into_iter()
                .flatten()
                .filter(|row| row.field_i64("rarityRank") == Some(rank))
                .filter_map(|row| {
                    Some((
                        row.field_str("charId")?,
                        u64::try_from(row.field_i64("weight")?).ok()?,
                    ))
                })
                .collect::<HashMap<_, _>>();
            // 抓包中的 500 对应公告“五倍权值”；普通非 UP 干员为单位权重 100。
            let options: Vec<_> = candidates
                .map(|id| {
                    let weight = weights.get(id.as_str()).copied().unwrap_or(100);
                    (id, weight)
                })
                .collect();
            let range = options
                .iter()
                .try_fold(0_u64, |sum, (_, weight)| sum.checked_add(*weight))
                .filter(|total| *total > 0)
                .or_internal("本期寻访缺少非 UP 候选或权重无效")?;
            let mut point = random::next_u64(&mut rng.state) % range;
            for (id, weight) in options {
                if point < weight {
                    return Ok(id);
                }
                point -= weight;
            }
            return Err(RuleError::internal("非 UP 权重抽样越界"));
        }
    } else {
        avail_chars(detail, rank)
    };
    rng.pick(&candidates).cloned().ok_or_else(|| {
        RuleError::internal(format!("卡池 {} 稀有度 {rank} 没有可用干员", pool.pool_id))
    })
}

#[derive(Clone, Copy)]
pub enum Draw<'a> {
    Single(Option<&'a str>),
    Ten(&'a [(String, i64)]),
}

struct Cost<'a> {
    id: &'a str,
    ty: &'a str,
    count: i64,
}

impl<'a> Cost<'a> {
    fn ticket(ty: &'a str, count: i64) -> Self {
        Self { id: ty, ty, count }
    }

    fn item(package: &'a Package, id: &'a str, count: i64) -> RuleResult<Self> {
        let ty = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, id)
            .and_then(|record| record.enum_name("ItemType", ITEM_TYPE_ENUM))
            .ok_or_else(|| RuleError::bad_request(format!("物品不存在或不可用于抽卡：{id}")))?;
        Ok(Self { id, ty, count })
    }
}

fn combined_costs<'a>(
    package: &'a Package,
    tables: &GachaTables,
    pool: &PoolInfo,
    now: i64,
    items: &'a [(String, i64)],
) -> RuleResult<Vec<Cost<'a>>> {
    RuleError::reject_if(items.is_empty(), "使用组合券或道具十连时必须提供 itemList")?;
    // 按首次出现顺序合并，避免同一物品分项校验通过后总余额不足。
    let mut merged: Vec<(&str, i64)> = Vec::with_capacity(items.len());
    for (id, count) in items {
        RuleError::reject_if(*count <= 0, "抽卡道具数量必须为正")?;
        if let Some((_, total)) = merged.iter_mut().find(|(key, _)| *key == id.as_str()) {
            *total = total.saturating_add(*count);
        } else {
            merged.push((id, *count));
        }
    }
    let mut tickets = 0i64;
    let mut shards = 0i64;
    let mut costs = Vec::with_capacity(merged.len());
    for (id, count) in merged {
        let cost = Cost::item(package, id, count)?;
        match cost.ty {
            "DIAMOND_SHD" => shards = shards.saturating_add(count),
            "TKT_GACHA" | "CLASSIC_TKT_GACHA" | "LINKAGE_TKT_GACHA" | "EXCLUSIVE_TKT_GACHA" => {
                tickets = tickets.saturating_add(count);
            }
            "TKT_GACHA_10"
            | "CLASSIC_TKT_GACHA_10"
            | "LINKAGE_TKT_GACHA_10"
            | "EXCLUSIVE_TKT_GACHA_10"
            | "LIMITED_TKT_GACHA_10" => {
                if cost.ty == "LIMITED_TKT_GACHA_10" {
                    tables.check_limited_ticket(pool, id, now)?;
                }
                tickets = tickets.saturating_add(count.saturating_mul(10));
            }
            _ => return Err(RuleError::bad_request(format!("物品不可用于抽卡：{id}"))),
        };
        costs.push(cost);
    }
    let missing = 10_i64.saturating_sub(tickets).max(0);
    let enough = if shards == 0 {
        missing == 0
    } else {
        let price = pool.price.or_internal("内容包缺少有效的寻访单价")?;
        i128::from(shards) >= i128::from(missing) * i128::from(price)
    };
    RuleError::reject_if(!enough, "十连所付抽卡券不足 10 抽")?;
    Ok(costs)
}

fn valid_tickets(
    state: &mut PlayerState,
    item_id: &str,
    now: i64,
) -> RuleResult<Vec<consumable::Instance>> {
    let mut seen = HashSet::new();
    let mut instances = Vec::new();
    for key in state
        .object_keys(&["consumable", item_id])
        .unwrap_or_default()
    {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::bad_request("寻访券实例键不是有效 Int32"))?;
        RuleError::reject_if(!seen.insert(id), "寻访券实例编号重复")?;
        let count = state.get_i64_or_zero(&["consumable", item_id, &key, "count"]);
        let ts = state.get_i64_or_zero(&["consumable", item_id, &key, "ts"]);
        if count > 0 && (ts < 0 || ts > now) {
            instances.push(consumable::Instance { id, key, ts, count });
        }
    }
    // 客户端按 ts 升序使用有效实例，同期限按实例编号排序。
    instances.sort_unstable_by_key(|instance| (instance.ts, instance.id));
    Ok(instances)
}

fn pay_draw(
    state: &mut PlayerState,
    package: &Package,
    tables: &GachaTables,
    pool: &PoolInfo,
    now: i64,
    use_tkt: i64,
    draw: Draw<'_>,
) -> RuleResult {
    use Draw::{Single, Ten};
    let ten = matches!(draw, Ten(_));
    let costs = match (draw, use_tkt) {
        (_, gacha_type::DIAMOND) => vec![Cost {
            id: DIAMOND_SHARD_ID,
            ty: "DIAMOND_SHD",
            count: pool
                .price
                .or_internal("内容包缺少有效的寻访单价")?
                .checked_mul(if ten { 10 } else { 1 })
                .or_internal("寻访费用溢出")?,
        }],
        (Single(_), gacha_type::SINGLE_TICKET) => vec![Cost::ticket("TKT_GACHA", 1)],
        (Single(_), gacha_type::LIMIT_SINGLE) => vec![Cost::ticket("LIMITED_FREE_GACHA", 1)],
        (Single(_), gacha_type::CLASSIC_SINGLE) => vec![Cost::ticket("CLASSIC_TKT_GACHA", 1)],
        (Single(item_id), gacha_type::USE_ITEM) => {
            let id = item_id
                .filter(|id| !id.is_empty())
                .or_bad_request("使用道具抽卡时必须提供 itemId")?;
            vec![Cost::item(package, id, 1)?]
        }
        (Ten(_), gacha_type::TEN_TICKET) => vec![Cost::ticket("TKT_GACHA_10", 1)],
        (Ten(_), gacha_type::TEN_SINGLE_TKT) => vec![Cost::ticket("TKT_GACHA", 10)],
        (Ten(_), gacha_type::CLASSIC_TEN) => vec![Cost::ticket("CLASSIC_TKT_GACHA_10", 1)],
        (Ten(_), gacha_type::CLASSIC_TEN_SINGLE) => vec![Cost::ticket("CLASSIC_TKT_GACHA", 10)],
        (Ten(items), gacha_type::COMBINE_TEN | gacha_type::USE_ITEM) => {
            combined_costs(package, tables, pool, now, items)?
        }
        (Single(_), other) => {
            return Err(RuleError::bad_request(format!(
                "不支持的抽卡类型：{other}（单抽入口）"
            )));
        }
        (Ten(_), other) => {
            return Err(RuleError::bad_request(format!(
                "不支持的抽卡类型：{other}（十连入口）"
            )));
        }
    };
    validate_payment(tables, pool, now, use_tkt, &costs, ten)?;

    enum Debit<'a> {
        Free(i64),
        Ticket {
            item: &'a str,
            key: String,
            left: i64,
        },
        Resource(Resource<'a>, &'a str, i64),
    }

    let free_path = ["gacha", "limit", &pool.pool_id, "leastFree"];
    let mut plan = Vec::with_capacity(costs.len());
    for cost in costs {
        if cost.ty == "LIMITED_FREE_GACHA" {
            let available = state.get_i64_or_zero(&free_path);
            RuleError::reject_if(available < cost.count, "资源不足，无法抽卡")?;
            plan.push(Debit::Free(available - cost.count));
            continue;
        }
        // 自动十连优先用一张本池限定券，未指定实例且无可用限定券时再扣普通十连券。
        let auto_ten = use_tkt == gacha_type::TEN_TICKET;
        let ticket = if auto_ten {
            let mut held = None;
            for item in tables.limited_ten_tickets(pool, now) {
                let instances = valid_tickets(state, item, now)?;
                if !instances.is_empty() {
                    held = Some((item, instances));
                    break;
                }
            }
            held
        } else if is_consumable_type(cost.ty) {
            Some((cost.id, valid_tickets(state, cost.id, now)?))
        } else {
            None
        };
        if let Some((item, instances)) = ticket {
            let mut remaining = cost.count;
            for instance in instances {
                let take = instance.count.min(remaining);
                plan.push(Debit::Ticket {
                    item,
                    key: instance.key,
                    left: instance.count - take,
                });
                remaining -= take;
                if remaining == 0 {
                    break;
                }
            }
            if remaining == 0 {
                continue;
            }
            RuleError::reject_if(!auto_ten, "资源不足，无法抽卡")?;
        }
        let resource = Resource::of(cost.ty, cost.id, None);
        RuleError::reject_if(resource.balance(state) < cost.count, "资源不足，无法抽卡")?;
        plan.push(Debit::Resource(resource, cost.id, cost.count));
    }
    for debit in plan {
        match debit {
            Debit::Free(left) => {
                state.set_i64(&free_path, left)?;
            }
            Debit::Ticket { item, key, left } => {
                state.set_i64(&["consumable", item, &key, "count"], left)?;
            }
            Debit::Resource(resource, id, count) => {
                resource.debit(state, Some((package, now)), id, count)?;
            }
        }
    }
    Ok(())
}

pub(super) fn validate_pool_window(
    state: &mut PlayerState,
    pool: &PoolInfo,
    now: i64,
) -> RuleResult {
    if pool.rule_type == "BACKFLOW"
        && !dtnext_rules_core::backflow::gacha_available(state, &pool.pool_id, now)
    {
        return Err(RuleError::bad_request("回归寻访未开放或已结束"));
    }
    // 内容包的 EndTime 是最后开放的一秒（如 03:59:59），此秒与详情页卡池窗口一致。
    RuleError::reject_if(
        pool.rule_type != "NEWBEE" && (now < pool.open_time || now > pool.end_time),
        "卡池未开放或已结束",
    )?;
    Ok(())
}

pub(super) fn incomplete_pool_detail(pool_id: &str) -> RuleError {
    RuleError::bad_request(format!(
        "卡池 {pool_id} 缺少已核实的本期干员名单或概率，暂不能寻访。未扣除资源。"
    ))
}

struct DrawPool<'a> {
    tables: &'a GachaTables,
    pool: &'a PoolInfo,
    detail: &'a Value,
    up: Option<Value>,
    linkage: Option<LinkageWell>,
    non_six_weights: Vec<(i64, f64)>,
    six_star: SixStarRule,
}

fn validate_draw<'a>(
    package: &Package,
    tables: &'a GachaTables,
    state: &mut PlayerState,
    pool: &'a PoolInfo,
    now: i64,
) -> RuleResult<DrawPool<'a>> {
    validate_pool_window(state, pool, now)?;
    let detail = tables
        .detail_at(&pool.pool_id, now)
        .ok_or_else(|| incomplete_pool_detail(&pool.pool_id))?;
    let up = selected_up(tables, state, pool);
    RuleError::reject_if(
        selection_container(&pool.rule_type).is_some() && up.is_none(),
        "请先完成当前卡池的干员选择",
    )?;
    Ok(DrawPool {
        tables,
        pool,
        detail,
        up,
        linkage: LinkageWell::for_pool(package, pool, detail),
        non_six_weights: non_six_weights(detail),
        six_star: *tables
            .six_star_rules
            .get(&pool.pool_id)
            .or_internal("当期寻访缺少六星概率")?,
    })
}

fn accepted_unbound_ticket(rule_type: &str, ticket_type: &str, ten: bool) -> bool {
    match ticket_type {
        "TKT_GACHA" => true,
        "TKT_GACHA_10" => ten,
        "CLASSIC_TKT_GACHA" | "CLASSIC_TKT_GACHA_10" => {
            matches!(
                rule_type,
                "CLASSIC" | "CLASSIC_ATTAIN" | "CLASSIC_DOUBLE" | "FESCLASSIC"
            ) && (ten || ticket_type == "CLASSIC_TKT_GACHA")
        }
        _ => false,
    }
}

fn validate_payment(
    tables: &GachaTables,
    pool: &PoolInfo,
    now: i64,
    use_tkt: i64,
    costs: &[Cost<'_>],
    ten: bool,
) -> RuleResult {
    for cost in costs {
        match cost.ty {
            "DIAMOND_SHD" if ten || use_tkt == gacha_type::DIAMOND => {}
            // 中坚池也可使用普通券，包括组合十连。
            kind if accepted_unbound_ticket(&pool.rule_type, kind, ten) => {}
            "LIMITED_FREE_GACHA" if !ten && pool.rule_type == "LIMITED" => {
                let available = tables
                    .free
                    .get(&pool.pool_id)
                    .is_some_and(|entry| entry.available(now));
                RuleError::reject_if(!available, "当前卡池没有可用免费寻访")?;
            }
            // 组合支付已按当前卡池和时间匹配限定券。
            "LIMITED_TKT_GACHA_10" if ten => {}
            "LINKAGE_TKT_GACHA"
            | "LINKAGE_TKT_GACHA_10"
            | "EXCLUSIVE_TKT_GACHA"
            | "EXCLUSIVE_TKT_GACHA_10" => {
                let ticket = tables
                    .bound_tickets
                    .get(cost.id)
                    .or_bad_request("定向寻访券缺少有效配置")?;
                if ticket.pool_id != pool.pool_id || now > ticket.end_time || (!ten && ticket.ten) {
                    return Err(RuleError::bad_request("寻访券与当前卡池、次数或时间不匹配"));
                }
            }
            _ => return Err(RuleError::bad_request("该物品或券种不可用于本次寻访")),
        }
    }
    Ok(())
}

fn grant_extra_item_v3(
    state: &mut PlayerState,
    tables: &GachaTables,
    outcome: &mut CharGetOutcome,
    pool: &PoolInfo,
) -> RuleResult {
    let end = tables
        .limited_shop_end(pool)
        .filter(|_| !pool.lmtgsid.is_empty())
        .or_internal("限定寻访契约币缺少精确商店到期配置")?;
    consumable::grant(state, &pool.lmtgsid, 1, end, GrantSource::LimitedGacha)?;
    dtnext_rules_core::reward::merge_items(
        &mut outcome.items,
        vec![dtnext_rules_core::reward::GrantedItem {
            id: pool.lmtgsid.clone(),
            count: 1,
            ty: "LMTGS_COIN".to_string(),
        }],
    );
    Ok(())
}

struct DrawProgress {
    shared: GachaPityRecord,
    pity: pity::shared::PityState,
    target: Option<guarantee::TargetGuarantee>,
}

fn pull_one_v3(
    state: &mut PlayerState,
    package: &Package,
    draw: &DrawPool<'_>,
    now: i64,
    rng: &mut Rng,
    progress: &mut DrawProgress,
    grant_char: GrantChar,
) -> RuleResult<CharGetOutcome> {
    let pool = draw.pool;
    let tables = draw.tables;
    let pool_id = pool.pool_id.as_str();
    let force_six = advance_newbee(state, pool)?;
    if pool.rule_type == "LIMITED" {
        advance_limit_cnt(state, pool_id)?;
    }
    // 共享值只用于本次稀有度判定。历史未知时沿用本池计数，首次实际六星后立即建立共享基线。
    let DrawProgress { shared, pity, target } = progress;
    let ordinal = pity.cnt.checked_add(1).or_internal("寻访累计次数溢出")?;
    let kernel_draw = kernel_target::before(state, tables, pool, pity.cnt)?;
    let mut linkage = draw
        .linkage
        .as_ref()
        .map(|well| well.before(state, pool, ordinal));
    let linkage_target = linkage.as_mut().and_then(|draw| draw.target.take());
    let rank = if force_six || linkage_target.is_some() {
        SIX_STAR
    } else {
        let non_hit = shared.non_hit_before.unwrap_or(pity.non_hit);
        roll_rank(rng, draw, non_hit, pity.avail && ordinal == pity.max_cnt)?
    };
    let guaranteed = match target.as_ref() {
        Some(target) => target.candidates(state, package, tables, pool, rank)?,
        None => None,
    };
    let char_id = if let Some(char_id) = linkage_target {
        char_id
    } else if let Some(char_id) = kernel_draw.as_ref().and_then(|draw| draw.select(rank, rng)) {
        char_id
    } else if let Some(candidates) = guaranteed {
        rng.pick(&candidates)
            .cloned()
            .or_internal("寻访保证候选为空")?
    } else {
        choose_char(rng, draw, rank)?
    };
    RuleError::internal_if(
        char_rarity(package, &char_id) != Some(rank),
        "寻访保证候选的稀有度不匹配",
    )?;
    pity.cnt = ordinal;
    pity.non_hit = if rank == SIX_STAR {
        0
    } else {
        pity.non_hit
            .checked_add(1)
            .or_internal("寻访连续次数溢出")?
    };
    if rank >= FIVE_STAR {
        pity.avail = false;
    }
    write_pity(state, pool_id, pity)?;
    if let Some(target) = target {
        target.finish(state, pool, &char_id, rank, now)?;
    }
    if let Some(draw) = kernel_draw {
        draw.finish(state, pool, ordinal, rank, &char_id)?;
    }
    if let Some(linkage) = linkage {
        linkage.finish(state, pool, &char_id)?;
    }
    let classic = matches!(
        pool.rule_type.as_str(),
        "CLASSIC" | "CLASSIC_ATTAIN" | "CLASSIC_DOUBLE" | "FESCLASSIC"
    );
    let from = if classic {
        "CLASSIC"
    } else {
        pool.rule_type.as_str()
    };
    let mut outcome = grant_char(state, package, now, &char_id, from)?;
    if pool.rule_type == "LIMITED" {
        grant_extra_item_v3(state, tables, &mut outcome, pool)?;
    }
    advance_pity_v3(shared, rank, now)?;
    Ok(outcome)
}

pub fn draw(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    use_tkt: i64,
    draw: Draw<'_>,
    seed: u64,
    grant_char: GrantChar,
) -> RuleResult<Vec<CharGetOutcome>> {
    let tables = tables.or_internal("寻访静态表未加载")?;
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    let count = if matches!(draw, Draw::Ten(_)) { 10 } else { 1 };
    RuleError::reject_if(
        pool.rule_type == SPECIFIED_SIX && count != 10,
        "本期卫戍寻访仅开放十连",
    )?;
    let draw_pool = validate_draw(package, tables, state, pool, now)?;
    let shared = prepare_pity_v3(state, tables, pool_id, now)?;
    assert_newbee_quota(state, pool, count as i64)?;
    refresh_limit_free(state, tables, pool_id, now)?;
    pay_draw(state, package, tables, pool, now, use_tkt, draw)?;
    // 初始化目标保障时需要读取抽前的共享保底。
    store_pity_record(state, &shared)?;
    let mut progress = DrawProgress {
        shared,
        pity: read_pity(state, pool),
        target: guarantee::TargetGuarantee::prepare(state, package, tables, pool)?,
    };
    let mut rng = Rng::from_seed(seed);
    let mut chars = Vec::with_capacity(count);
    for _ in 0..count {
        chars.push(pull_one_v3(
            state,
            package,
            &draw_pool,
            now,
            &mut rng,
            &mut progress,
            grant_char,
        )?);
    }
    if let Some(target) = progress.target {
        target.store(state, pool)?;
    }
    store_pity_record(state, &progress.shared)?;
    Ok(chars)
}
