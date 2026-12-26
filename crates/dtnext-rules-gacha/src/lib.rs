use dtnext_rules_core::character::{
    character_rarity, CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_TABLE,
};
use dtnext_rules_core::ext::{ext_get_i64, ext_set_i64};
use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::item::{is_consumable_type, Resource, ITEM_TYPE_ENUM};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::CharGetOutcome;
use dtnext_rules_core::tables::{
    ITEMS_CONTAINER, ITEM_TABLE, SHOP_CLIENT_TABLE,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

mod details;
mod draw;
mod history;
mod native_text;
mod pity;
mod published;

use details::{generated_detail, kernel_target};
pub use draw::{draw, Draw};
use draw::{incomplete_pool_detail, validate_pool_window, Rng};
use pity::guarantee;
use pity::shared::{
    advance_pity_v3, fresh_origin_v3, live_gacha_pity_scope, prepare_pity_v3, read_pity,
    read_pity_record_v3, store_pity_record, write_pity, GachaPityRecord,
};
pub use pity::shared::{gacha_pity_scope, initialize_fresh_gacha_pity, reset_return_pity};
pub use published::historical_regular_union;

pub use dtnext_data::enums::GACHA_RULE_TYPE as RULE_TYPE_ENUM;
pub use dtnext_rules_core::tables::GACHA_TABLE;

pub type GrantChar = fn(&mut PlayerState, &Package, i64, &str, &str) -> RuleResult<CharGetOutcome>;

const SPECIFIED_SIX: &str = "GACHAWITHSPECIFIED6";

const DIAMOND_SHARD_ID: &str = "4003";
const SIX_STAR: i64 = 5;
const FIVE_STAR: i64 = 4;
pub mod gacha_type {
    pub const DIAMOND: i64 = 0;
    pub const SINGLE_TICKET: i64 = 1;
    pub const TEN_TICKET: i64 = 2;
    pub const LIMIT_SINGLE: i64 = 3;
    pub const USE_ITEM: i64 = 4;
    pub const TEN_SINGLE_TKT: i64 = 5;
    pub const CLASSIC_SINGLE: i64 = 6;
    pub const CLASSIC_TEN: i64 = 7;
    pub const CLASSIC_TEN_SINGLE: i64 = 8;
    pub const COMBINE_TEN: i64 = 9;
}

fn dynamic_value(rec: &Record<'_>, field: &str) -> Option<Value> {
    dtnext_rules_core::activity::dyn_act::decode_gacha_value(rec.table(field)?.str("Base64")?)
}

#[derive(Debug)]
struct SelectionRank {
    rank: i64,
    candidates: Vec<String>,
    count: usize,
    /// 已选列表合计概率，直接来自 DynMeta / SpecialGachaPercentDict。
    percent: f64,
}

#[derive(Debug)]
struct BoundTicket {
    pool_id: String,
    end_time: i64,
    ten: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PoolInfo {
    pub pool_id: String,
    pub rule_type: String,
    pub open_time: i64,
    pub end_time: i64,
    pub lmtgsid: String,
    pub price: Option<i64>,
    pub times: Option<i64>,
    pub has_free_char: bool,
    pub free_count: i64,
    pub limited_char_id: String,
    pub linkage_rule_id: String,
    pub guarantee_target_6_count: i64,
    pub loop_target_6_count: i64,
    pub guarantee_target_6_char: String,
    pub main_6_rarity_char_id: String,
    pub sub_6_rarity_char_id: String,
    pub attain_rare_6_num: i64,
    guarantee_name: String,
    guarantee_five: bool,
    guarantee_five_count: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub struct FreeEntry {
    pub open_time: i64,
    pub end_time: i64,
    pub count: i64,
}

impl FreeEntry {
    fn available(&self, now: i64) -> bool {
        self.count > 0 && now >= self.open_time && now <= self.end_time
    }
}

pub struct GachaTables {
    pools: BTreeMap<String, PoolInfo>,
    free: HashMap<String, FreeEntry>,
    limit_ten: Vec<(String, i64)>,
    bound_tickets: HashMap<String, BoundTicket>,
    /// 精确限定商店档期：(卡池, 契约币) → EndTime；0 表示配置冲突。
    limited_coin_end: HashMap<(String, String), i64>,
    selections: HashMap<String, Vec<SelectionRank>>,
    details: Map<String, Value>,
    published: HashMap<String, published::Published>,
    timed_details: HashMap<String, BTreeMap<i64, Value>>,
    six_star_rules: HashMap<String, SixStarRule>,
    kernel_target_rules: HashMap<String, kernel_target::Rule>,
}

impl fmt::Debug for GachaTables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GachaTables")
            .field("pools", &self.pools.len())
            .field("free", &self.free.len())
            .field("limit_ten", &self.limit_ten.len())
            .field("details", &self.details.len())
            .finish()
    }
}

fn selection_ranks(
    package: &Package,
    rule: &str,
    meta: &Value,
    percents: &HashMap<i64, f64>,
) -> Option<Vec<SelectionRank>> {
    selection_container(rule)?;
    [FIVE_STAR, SIX_STAR]
        .into_iter()
        .map(|rank| {
            let tier = format!("TIER_{}", rank + 1);
            let candidates = meta["rarityPickCharDict"].get(&tier)?.as_array()?.iter()
                .map(|id| id.as_str().filter(|id| char_rarity(package, id) == Some(rank)).map(str::to_owned))
                .collect::<Option<Vec<_>>>()?;
            // 中坚甄选选两个六星、三个五星，定向与归航各选三个。
            let count = if rule == "FESCLASSIC" && rank == SIX_STAR {
                2
            } else {
                3
            };
            let percent = match rule {
                "BACKFLOW" => {
                    if rank == SIX_STAR {
                        1.0
                    } else {
                        0.6
                    }
                }
                "FESCLASSIC" => meta["pickUpPerCharPercent"][&tier].as_f64()? * count as f64,
                _ => *percents.get(&rank)?,
            };
            (candidates.len() >= count && percent > 0.0 && percent <= 1.0).then_some(
                SelectionRank {
                    rank,
                    candidates,
                    count,
                    percent,
                },
            )
        })
        .collect()
}

impl GachaTables {
    pub fn native(package: &Package) -> RuleResult<std::sync::Arc<Self>> {
        package.cached_projection(|| Self::load_with_detail(package, None).map(std::sync::Arc::new))
            .as_ref().clone()
    }

    pub fn load_with_detail(package: &Package, detail: Option<&Value>) -> RuleResult<Self> {
        let root = package.root(GACHA_TABLE).or_internal("内容包缺少寻访表")?;
        let percents = root.list("SpecialGachaPercentDict").or_internal("缺少定向甄选概率")?;
        let mut special_percents = HashMap::new();
        for i in 0..percents.len() {
            let entry = percents.table(i).or_internal("定向甄选概率记录无效")?;
            special_percents.insert(entry.require_i64("Key")?, f64::from(entry.require_f32("Value")?));
        }
        let standard_price = package.root(GAME_DATA_TABLE)
            .and_then(|row| row.i64("AdvancedGachaCrystalCost"))
            .filter(|v| *v > 0).or_internal("标准寻访价格无效")?;
        let mut pools = BTreeMap::new();
        let mut selections = HashMap::new();
        let records = |field| package.record_entries(GACHA_TABLE, field)
            .ok_or_else(|| RuleError::internal(format!("缺少寻访索引 {field}")));
        for (pool_id, rec) in records("GachaPoolClient")? {
            let rec = rec.or_internal("寻访池记录无效")?;
            let rule_type = rec.require_enum("GachaRuleType", RULE_TYPE_ENUM)?;
            let mut pool = PoolInfo {
                pool_id: pool_id.to_owned(),
                rule_type: rule_type.to_owned(),
                price: Some(standard_price),
                open_time: rec.require_i64("OpenTime")?,
                end_time: rec.require_i64("EndTime")?,
                guarantee_five: rec.require_i64("Guarantee5Avail")? != 0,
                guarantee_five_count: Some(rec.require_i64("Guarantee5Count")?).filter(|n| *n > 0),
                ..Default::default()
            };
            if matches!(rule_type, "DOUBLE" | "CLASSIC_DOUBLE" | "SINGLE") {
                pool.guarantee_name = rec.require_str("GuaranteeName")?.to_owned();
            }
            let dynamic = |field| dynamic_value(&rec, field)
                .ok_or_else(|| RuleError::internal(format!("寻访池 {pool_id} 缺少有效的 {field}")));
            match rule_type {
                "LIMITED" => {
                    let limit = dynamic("LimitParam")?;
                    pool.lmtgsid = rec.nonempty_str("LMTGSID").or_internal("限定池缺少兑换货币")?.to_owned();
                    pool.has_free_char = limit["hasFreeChar"].as_bool().or_internal("限定池赠送标志无效")?;
                    pool.free_count = limit.field_i64("freeCount").or_internal("限定池赠送门槛无效")?;
                    pool.limited_char_id = limit.field_str("limitedCharId").or_internal("限定池干员编号无效")?.to_owned();
                }
                "LINKAGE" => {
                    let linkage = dynamic("LinkageParam")?;
                    pool.linkage_rule_id = rec.nonempty_str("LinkageRuleId").or_internal("联动池缺少规则编号")?.to_owned();
                    // 循环保底指定目标，早期一次性保底只给出次数。
                    if linkage.get("loopTarget6Count").is_some() {
                        pool.loop_target_6_count = linkage.field_i64("loopTarget6Count")
                            .or_internal("联动池循环保底次数无效")?;
                        pool.guarantee_target_6_char = linkage.field_str("guaranteeTarget6Char")
                            .filter(|id| !id.is_empty()).or_internal("联动池循环保底目标无效")?.to_owned();
                    } else {
                        pool.guarantee_target_6_count = linkage.field_i64("guaranteeTarget6Count")
                            .or_internal("联动池保底次数无效")?;
                    }
                }
                "CLASSIC" | "CLASSIC_DOUBLE" => {
                    let meta = dynamic("DynMeta")?;
                    pool.main_6_rarity_char_id = meta.field_str("main6RarityCharId")
                        .or_internal("中坚池主选干员无效")?.to_owned();
                    pool.sub_6_rarity_char_id = meta.field_str("sub6RarityCharId")
                        .or_internal("中坚池副选干员无效")?.to_owned();
                }
                "ATTAIN" | "CLASSIC_ATTAIN" => {
                    pool.attain_rare_6_num = dynamic("DynMeta")?.field_i64("attainRare6Num")
                        .or_internal("跨年寻访保底数无效")?;
                }
                rule if selection_container(rule).is_some() => {
                    let ranks = selection_ranks(package, rule, &dynamic("DynMeta")?, &special_percents)
                        .or_internal("自选寻访候选干员或概率无效")?;
                    selections.insert(pool_id.to_owned(), ranks);
                }
                _ => {}
            }
            pools.insert(pool_id.to_owned(), pool);
        }
        for (pool_id, rec) in records("NewbeeGachaPoolClient")? {
            let rec = rec.or_internal("新手寻访池记录无效")?;
            pools.insert(
                pool_id.to_owned(),
                PoolInfo {
                    pool_id: pool_id.to_owned(),
                    rule_type: "NEWBEE".to_owned(),
                    price: Some(rec.require_i64("GachaPrice")?).filter(|v| *v > 0),
                    times: Some(rec.require_i64("GachaTimes")?).filter(|v| *v > 0),
                    ..Default::default()
                },
            );
        }
        let mut free = HashMap::new();
        for (id, rec) in records("FreeGacha")? {
            let rec = rec.or_internal("免费寻访记录无效")?;
            free.insert(id.to_owned(), FreeEntry {
                open_time: rec.require_i64("OpenTime")?,
                end_time: rec.require_i64("EndTime")?,
                count: rec.require_i64("FreeCount")?,
            });
        }
        let tickets = root.list("LimitTenGachaItem").or_internal("缺少限定十连券列表")?;
        let mut limit_ten = Vec::with_capacity(tickets.len());
        for i in 0..tickets.len() {
            let rec = tickets.table(i).or_internal("限定十连券记录无效")?;
            let id = rec.nonempty_str("ItemId").or_internal("限定十连券编号无效")?;
            limit_ten.push((id.to_owned(), rec.require_i64("EndTime")?));
        }
        // 重复 ItemId 沿用原来的末行覆盖；不同券按内容包行序尝试。
        let mut seen = HashSet::new();
        limit_ten.reverse();
        limit_ten.retain(|(id, _)| seen.insert(id.clone()));
        limit_ten.reverse();
        let mut bound_tickets = HashMap::new();
        for field in ["LinkageGachaItem", "NormalGachaItem"] {
            for (id, rec) in records(field)? {
                let rec = rec.or_internal("专用寻访券记录无效")?;
                let pool = rec.nonempty_str("GachaPoolId").or_internal("专用寻访券缺少对应卡池")?;
                bound_tickets.insert(id.to_owned(), BoundTicket {
                    pool_id: pool.to_owned(),
                    end_time: rec.require_i64("EndTime")?,
                    ten: rec.require_bool("IsTen")?,
                });
            }
        }
        let mut limited_coin_end = HashMap::new();
        if let Some(root) = package.root(SHOP_CLIENT_TABLE) {
            let schedules = root.list("LimitedShopSchedule").or_internal("缺少限定兑换排期")?;
            for i in 0..schedules.len() {
                let rec = schedules.table(i).or_internal("限定兑换排期记录无效")?;
                let pool = rec.require_str("GachaPoolId")?;
                let item = rec.require_str("LMTGSId")?;
                let end = rec.require_i64("EndTime")?;
                limited_coin_end
                    .entry((pool.to_owned(), item.to_owned()))
                    .and_modify(|previous| {
                        if *previous != end {
                            *previous = 0;
                        }
                    })
                    .or_insert(end);
            }
        }
        let history = published::HistoricalRules::read();
        let mut published = HashMap::new();
        let mut timed_details = HashMap::new();
        let mut details = Map::new();
        let mut six_star_rules = HashMap::new();
        let mut kernel_target_rules = HashMap::new();
        let sources = detail.and_then(|root| root.field_object("details"));
        for pool in pools.values() {
            let id = &pool.pool_id;
            let authored = sources.and_then(|rows| rows.get(id));
            let mut audited = None;
            let authored = authored.cloned().or_else(|| {
                (pool.rule_type == "NORMAL")
                    .then(|| native_text::from_standard_text(package, id))
                    .flatten()
            });
            let detail = match authored {
                Some(row) => row,
                None if pool.rule_type == "NEWBEE" => {
                    let Some(row) = native_text::from_newbee_text(package, id) else {
                        continue;
                    };
                    row
                }

                None => {
                    let Some((row, facts)) = history
                        .as_ref()
                        .and_then(|history| history.detail(package, pool, pool.open_time))
                    else {
                        continue;
                    };
                    audited = Some(facts);
                    row
                }
            };
            if pool.rule_type == SPECIFIED_SIX
                && !generated_detail::matches_specified_six(package, id, &detail)
            {
                continue;
            }
            let Some(base) = validate_detail(package, pool, &detail) else {
                continue;
            };
            let rate = match audited {
                Some(_) if (base - 0.02).abs() < 1e-9 => SixStarRule {
                    base,
                    ramp: Some((50, 0.02)),
                },
                Some(_) => continue,
                None => {
                    let Some(rate) = SixStarRule::from_detail(pool, &detail, base) else {
                        continue;
                    };
                    rate
                }
            };
            let target = match audited {
                Some(facts) if matches!(facts.kind, published::Kind::Double) => {
                    kernel_target::with_thresholds(package, pool, &detail, 150, 300)
                }
                Some(_) => None,
                None => kernel_target::from_capture(package, pool, &detail),
            };
            if matches!(pool.guarantee_name.as_str(), "标准选调" | "中坚选调")
                && matches!(pool.rule_type.as_str(), "DOUBLE" | "CLASSIC_DOUBLE")
                && target.is_none()
            {
                continue;
            }
            if let Some(rule) = target {
                kernel_target_rules.insert(id.clone(), rule);
            }
            if let Some(facts) = audited {
                if selection_container(&pool.rule_type).is_some()
                    && !selections.get(id).is_some_and(|rows| {
                        rows.iter().all(|r| {
                            let available = avail_chars(&detail, r.rank);
                            let expected = match (pool.rule_type.as_str(), r.rank) {
                                ("FESCLASSIC", _) => 0.5,
                                (_, SIX_STAR) => 1.0,
                                (_, FIVE_STAR) => 0.6,
                                _ => return false,
                            };
                            (r.percent - expected).abs() < 0.001
                                && r.candidates.iter().all(|c| available.contains(c))
                        })
                    })
                {
                    continue;
                }
                if pool.rule_type == "LIMITED"
                    && (pool.lmtgsid.is_empty()
                        || !limited_coin_end
                            .get(&(id.clone(), pool.lmtgsid.clone()))
                            .is_some_and(|v| *v >= pool.end_time))
                {
                    continue;
                }
                if let Some(e) = history.as_ref() {
                    let Some(periods) = e
                        .changes(pool)
                        .into_iter()
                        .map(|t| {
                            let (row, _) = e.detail(package, pool, t)?;
                            validate_detail(package, pool, &row)?;
                            Some((t, row))
                        })
                        .collect::<Option<BTreeMap<_, _>>>()
                    else {
                        continue;
                    };
                    if !periods.is_empty() {
                        timed_details.insert(id.clone(), periods);
                    }
                }
                published.insert(id.clone(), facts);
            }
            details.insert(id.clone(), detail);
            six_star_rules.insert(id.clone(), rate);
        }
        Ok(Self {
            pools,
            free,
            limit_ten,
            bound_tickets,
            limited_coin_end,
            selections,
            published,
            timed_details,
            details,
            six_star_rules,
            kernel_target_rules,
        })
    }

    pub fn active_pools(&self, now: i64) -> impl Iterator<Item = &PoolInfo> {
        self.pools
            .values()
            .filter(move |p| p.open_time <= now && now <= p.end_time)
    }

    pub fn limited_pools(&self) -> Vec<&PoolInfo> {
        let mut pools: Vec<&PoolInfo> = self
            .pools
            .values()
            .filter(|pool| pool.rule_type == "LIMITED")
            .collect();
        // Package indexes enumerate pool IDs in key order; retain that order for simultaneous starts.
        pools.sort_by_key(|pool| pool.open_time);
        pools
    }

    // 限定商店在卡池空窗期仍需展示最近一期的内容。
    pub fn current_limited_pool(&self, now: i64) -> Option<&PoolInfo> {
        let pools = self.limited_pools();
        if let Some(active) = pools
            .iter()
            .find(|pool| pool.open_time <= now && now <= pool.end_time)
        {
            return Some(active);
        }
        pools
            .iter()
            .rev()
            .find(|pool| pool.open_time <= now)
            .copied()
    }

    /// 限定兑换商店的到期与寻访池关闭时间不同；价格币与排期必须精确匹配。
    pub fn limited_shop_end(&self, pool: &PoolInfo) -> Option<i64> {
        self.limited_coin_end
            .get(&(pool.pool_id.clone(), pool.lmtgsid.clone()))
            .copied()
            .filter(|end| *end > 0)
    }

    /// Contracts are the featured five/six-stars and eligible older limited six-stars, not the general draw roster.
    pub fn limited_contract_members(&self, pool: &PoolInfo) -> Option<Vec<(String, i64)>> {
        published::contract_members(pool)
    }

    pub fn pool(&self, pool_id: &str) -> Option<&PoolInfo> {
        self.pools.get(pool_id)
    }

    pub fn pool_count(&self) -> usize {
        self.pools.len()
    }

    fn accepts_limited_ticket(pool: &PoolInfo, item: &str) -> bool {
        pool.rule_type == "LIMITED"
            && pool
                .lmtgsid
                .strip_prefix("LMTGS_COIN_")
                .is_some_and(|coin| !coin.is_empty() && item.rsplit('_').next() == Some(coin))
    }

    fn check_limited_ticket(&self, pool: &PoolInfo, item: &str, now: i64) -> RuleResult {
        let (_, end) = self
            .limit_ten
            .iter()
            .find(|(id, _)| id == item)
            .ok_or_else(|| RuleError::bad_request(format!("限定寻访凭证不存在：{item}")))?;
        RuleError::reject_if(now > *end, &format!("限定寻访凭证已过期：{item}"))?;
        RuleError::reject_if(
            !Self::accepts_limited_ticket(pool, item),
            &format!("限定寻访凭证与当前卡池不匹配：{item}"),
        )
    }

    fn limited_ten_tickets<'a>(
        &'a self,
        pool: &'a PoolInfo,
        now: i64,
    ) -> impl Iterator<Item = &'a str> + 'a {
        self.limit_ten
            .iter()
            .filter(move |(id, end)| now <= *end && Self::accepts_limited_ticket(pool, id))
            .map(|(id, _)| id.as_str())
    }

    /// Cross-checked derivations are not a literal detail supplied by the client package.
    pub fn uses_published_rules(&self, id: &str) -> bool {
        self.published.contains_key(id)
    }

    /// Partial native facts remain useful to the catalog even when they cannot authorize a draw.
    pub fn native_evidence(&self, package: &Package, id: &str) -> Value {
        let Some(row) = package.record(GACHA_TABLE, "GachaPoolClient", id) else {
            return Value::Null;
        };
        let mut facts = Map::new();
        for field in ["DynMeta", "LimitParam", "LinkageParam"] {
            if let Some(v) =
                dynamic_value(&row, field).filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
            {
                facts.insert(field.to_string(), v);
            }
        }
        if let Some(ranks) = self.selections.get(id) {
            facts.insert(
                "selectedRankRates".to_string(),
                json!(ranks
                    .iter()
                    .map(|r| json!({"rank":r.rank,
                "selectCount":r.count,"groupShare":r.percent}))
                    .collect::<Vec<_>>()),
            );
        }
        Value::Object(facts)
    }

    pub fn detail_count(&self) -> usize {
        self.details.len()
    }

    pub fn detail_at(&self, pool_id: &str, now: i64) -> Option<&Value> {
        // The evergreen return pool still needs a dated ordinary roster. Unknown future
        // releases of that roster cannot be inferred from a long native availability window.
        if self.published.contains_key(pool_id)
            && self
                .pool(pool_id)
                .is_some_and(|p| p.rule_type == "BACKFLOW")
            && now > published::known_ordinary_end()
        {
            return None;
        }
        self.timed_details
            .get(pool_id)
            .and_then(|v| v.range(..=now).next_back())
            .map(|(_, v)| v)
            .or_else(|| self.detail(pool_id))
    }
    pub fn detail(&self, pool_id: &str) -> Option<&Value> {
        self.details.get(pool_id)
    }
}

fn validate_detail(package: &Package, pool: &PoolInfo, detail: &Value) -> Option<f64> {
    let mut candidates: HashMap<i64, HashSet<&str>> = HashMap::new();
    let mut probability_sum = 0.0;
    let mut six_star = None;
    for row in detail.pointer("/availCharInfo/perAvailList")?.as_array()? {
        let rank = row
            .field_i64("rarityRank")
            .filter(|n| (0..=SIX_STAR).contains(n))?;
        let weight = row["totalPercent"]
            .as_f64()
            .filter(|n| (0.0..=1.0).contains(n))?;
        let list = row.field_array("charIdList")?;
        let ids: HashSet<_> = list
            .iter()
            .map(|id| {
                id.as_str()
                    .filter(|id| char_rarity(package, id) == Some(rank))
            })
            .collect::<Option<_>>()?;
        if ids.is_empty() || ids.len() != list.len() || candidates.insert(rank, ids).is_some() {
            return None;
        }
        if rank == SIX_STAR {
            six_star = Some(weight)
        }
        probability_sum += weight;
    }
    let base = six_star?;
    if (probability_sum - 1.0).abs() > 1e-6
        || base <= 0.0
        || (pool.guarantee_five
            && (pool.guarantee_five_count.is_none() || !candidates.contains_key(&FIVE_STAR)))
    {
        return None;
    }

    let mut up_ranks = HashSet::new();
    let ups = match detail
        .pointer("/upCharInfo/perCharList")
        .filter(|v| !v.is_null())
    {
        Some(rows) => rows.as_array()?.as_slice(),
        None => &[],
    };
    for row in ups {
        let rank = row.field_i64("rarityRank")?;
        let available = candidates.get(&rank)?;
        let percent = row["percent"].as_f64().filter(|n| *n > 0.0)?;
        let count = usize::try_from(row.field_i64("count")?).ok()?;
        let ids = row.field_array("charIdList")?;
        let featured: HashSet<_> = ids
            .iter()
            .map(|id| id.as_str().filter(|id| available.contains(id)))
            .collect::<Option<_>>()?;
        let total = percent * count as f64;
        if !up_ranks.insert(rank)
            || count == 0
            || count != ids.len()
            || count != featured.len()
            || total > 1.000_001
            || (total < 1.0 - 1e-12 && count == available.len())
        {
            return None;
        }
    }
    let mut weight_ids = HashSet::new();
    for row in detail
        .field_array("weightUpCharInfoList")
        .into_iter()
        .flatten()
    {
        let rank = row.field_i64("rarityRank")?;
        let id = row.field_str("charId")?;
        row.field_i64("weight").filter(|weight| *weight > 0)?;
        if !candidates.get(&rank)?.contains(id) || !weight_ids.insert((rank, id)) {
            return None;
        }
    }
    for id in detail.field_array("limitedChar").into_iter().flatten() {
        if !candidates.get(&SIX_STAR)?.contains(id.as_str()?) {
            return None;
        }
    }
    Some(base)
}

pub fn char_exists(package: &Package, char_id: &str) -> bool {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .is_some()
}

pub fn char_rarity(package: &Package, char_id: &str) -> Option<i64> {
    character_rarity(&package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?)
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .into_iter()
        .flat_map(Value::array_items)
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

fn avail_ranks(detail: &Value) -> std::slice::Iter<'_, Value> {
    detail["availCharInfo"]["perAvailList"].array_items()
}

fn avail_entry(detail: &Value, rank: i64) -> Option<&Value> {
    avail_ranks(detail).find(|entry| entry.field_i64("rarityRank") == Some(rank))
}

fn per_char_entry(detail: &Value, rank: i64) -> Option<&Value> {
    detail["upCharInfo"]["perCharList"]
        .array_items()
        .find(|entry| entry.field_i64("rarityRank") == Some(rank))
}

fn avail_chars(detail: &Value, rank: i64) -> Vec<String> {
    avail_entry(detail, rank)
        .map(|entry| string_list(entry.get("charIdList")))
        .unwrap_or_default()
}

fn non_six_weights(detail: &Value) -> Vec<(i64, f64)> {
    avail_ranks(detail)
        .filter_map(|entry| {
            let rank = entry.get("rarityRank")?.as_i64()?;
            let weight = entry.get("totalPercent")?.as_f64()?;
            (rank != SIX_STAR && weight > 0.0).then_some((rank, weight))
        })
        .collect()
}

#[derive(Clone, Copy)]
struct SixStarRule {
    base: f64,
    ramp: Option<(i64, f64)>,
}

impl SixStarRule {
    fn from_detail(pool: &PoolInfo, detail: &Value, base: f64) -> Option<Self> {
        if pool.rule_type == "NEWBEE" || base == 1.0 {
            return Some(Self { base, ramp: None });
        }
        let mut text = String::new();
        guarantee::plain_text(detail.get("gachaObjList")?, &mut text);
        let text = text.replace("六星", "6星");
        let mut rates = text
            .lines()
            .filter(|line| {
                line.contains("达") && line.contains("100%") && line.contains("必定获得6星干员")
            })
            .filter_map(|line| {
                let misses = guarantee::number_between(line, "如果连续", "次没有获得6星干员")?;
                let initial =
                    percentage_before(line.split_once("概率将从原本")?.1.trim_start_matches('的'))?;
                let first = percentage_before(line.split_once("提升至")?.1)?;
                let step = percentage_before(line.split_once("每次提高")?.1)?;
                ((initial - base).abs() < 1e-6 && (first - base - step).abs() < 1e-6 && step > 0.0)
                    .then_some((misses, step))
            });
        let ramp = rates.next()?;
        rates.all(|next| next == ramp).then_some(Self {
            base,
            ramp: Some(ramp),
        })
    }

    fn rate(self, misses: i64) -> f64 {
        let extra = self
            .ramp
            .filter(|(start, _)| misses >= *start)
            .map_or(0.0, |(start, step)| (misses - start + 1) as f64 * step);
        (self.base + extra).min(1.0)
    }
}

fn percentage_before(text: &str) -> Option<f64> {
    let (number, _) = text.split_once('%')?;
    if number.is_empty() || !number.bytes().all(|ch| ch.is_ascii_digit() || ch == b'.') {
        return None;
    }
    let n: f64 = number.parse().ok()?;
    (0.0..=100.0).contains(&n).then_some(n / 100.0)
}

fn selection_container(rule_type: &str) -> Option<&'static str> {
    Some(match rule_type {
        "FESCLASSIC" => "fesClassic",
        "SPECIAL" => "special",
        "BACKFLOW" => "backflow",
        _ => return None,
    })
}

fn selection_matches(ranks: &[SelectionRank], up: &Value) -> bool {
    let map = some_or!(up.as_object(), return false);
    map.len() == ranks.len()
        && ranks.iter().all(|entry| {
            let list = some_or!(
                map.get(&entry.rank.to_string()).and_then(Value::as_array),
                return false
            );
            list.len() == entry.count
                && list.iter().enumerate().all(|(index, value)| {
                    let id = some_or!(value.as_str(), return false);
                    entry.candidates.iter().any(|candidate| candidate == id)
                        && !list[..index].iter().any(|previous| previous == value)
                })
        })
}

/// 只使用该池有官方候选表、档位及数量全部合法的已确认选择；旧档越界值不参与出货或详情。
pub fn selected_up(
    tables: &GachaTables,
    state: &mut PlayerState,
    pool: &PoolInfo,
) -> Option<Value> {
    let ranks = tables.selections.get(&pool.pool_id)?;
    let container = selection_container(&pool.rule_type)?;
    state
        .get(&["gacha", container, &pool.pool_id, "upChar"])
        .filter(|up| selection_matches(ranks, up))
}

fn static_up_list(tables: &GachaTables, pool_id: &str, rank: i64) -> Vec<String> {
    tables
        .detail(pool_id)
        .and_then(|detail| per_char_entry(detail, rank))
        .map(|entry| string_list(entry.get("charIdList")))
        .unwrap_or_default()
}

pub fn up_for_rank(up: &Value, rank: i64) -> Vec<String> {
    string_list(match up {
        Value::Object(map) => map.get(&rank.to_string()),
        _ => Some(up),
    })
}

fn up_all_chars(up: &Value) -> Vec<String> {
    match up {
        Value::Object(map) => map
            .values()
            .flat_map(|value| string_list(Some(value)))
            .collect(),
        _ => string_list(Some(up)),
    }
}

fn ensure_pool_rule_detail(pool: &PoolInfo, detail: &mut Value) {
    let is_linkage = pool.rule_type == "LINKAGE";
    let is_attain = matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN");
    if !is_linkage && !is_attain {
        return;
    }
    let object = some_or!(detail.as_object_mut(), return);
    let list = object
        .entry("gachaObjList".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    let list = some_or!(list.as_array_mut(), return);
    if is_linkage {
        let threshold = if pool.loop_target_6_count > 0 {
            pool.loop_target_6_count
        } else {
            pool.guarantee_target_6_count
        };
        if threshold <= 0 {
            return;
        }
        let has_rule = list.iter().any(|entry| {
            entry.field_str("gachaObject") == Some("TEXT")
                && entry
                    .field_str("param")
                    .is_some_and(|text| text.contains("寻访"))
        });
        if has_rule {
            return;
        }
        let text = if pool.loop_target_6_count > 0 {
            format!("每累计{threshold}次寻访必定能获得当期联动6星干员，每次获得后重新累计次数。")
        } else {
            format!("前{threshold}次寻访必定能够获得当期联动6星干员，仅限一次。")
        };
        list.push(json!({
            "gachaObject": "TEXT",
            "type": 5,
            "imageType": 0,
            "param": text,
        }));
        return;
    }
    let has_attain = list
        .iter()
        .any(|entry| entry.field_str("gachaObject") == Some("ATTAIN_CHAR"));
    if !has_attain {
        list.push(json!({
            "gachaObject": "ATTAIN_CHAR",
            "type": 0,
            "imageType": 0,
            "param": "首次获得的6★干员必为以下干员之一（仅限一次）",
        }));
    }
}

/// 中坚甄选客户端还按索引读取展示分组。
fn ensure_kernel_selection_display(detail: &mut Value, ranks: &[SelectionRank]) {
    let Some(detail) = detail.as_object_mut() else {
        return;
    };
    if detail
        .field_array("gachaObjList")
        .is_some_and(|rows| !rows.is_empty())
    {
        return;
    }
    let selection = |rank| {
        ranks
            .iter()
            .find(|row| row.rank == rank)
            .map(|row| row.count)
    };
    let (Some(six), Some(five)) = (selection(SIX_STAR), selection(FIVE_STAR)) else {
        return;
    };
    let text =
        |ty, content: &str| json!({"gachaObject":"TEXT","type":ty,"imageType":0,"param":content});
    let render = |kind, param| json!({"gachaObject":kind,"type":0,"imageType":0,"param":param});
    let mut objects = vec![
        text(0, "中坚甄选卡池介绍"),
        text(
            5,
            &format!("本期可选择并锁定 {six} 名六星干员及 {five} 名五星干员作为出率提升干员。"),
        ),
        text(1, "本期可选干员列表"),
        render("FES_CLASSIC_CHAR", Value::Null),
    ];
    let chosen_index = objects.len();
    objects.extend([
        text(0, "卡池干员列表"),
        render("RATE_UP_6", json!("中坚寻访")),
        text(2, "出现概率上升"),
        render("FES_CLASSIC_UP_CHAR", Value::Null),
        text(1, "全部可能出现的干员"),
        render("AVAIL_CHAR", Value::Null),
        text(5, "本池的六星保底计数与中坚寻访共享。"),
    ]);
    detail.insert(
        "gachaObjGroups".into(),
        json!([
            {"groupType":1,"startIndex":0,"endIndex":chosen_index},
            {"groupType":2,"startIndex":chosen_index,"endIndex":objects.len()}
        ]),
    );
    detail.insert("gachaObjList".into(), json!(objects));
}

pub struct PoolDetail {
    pub detail: Value,
    pub has_rate_up: bool,
}

pub fn pool_detail(
    tables: Option<&GachaTables>,
    state: &mut PlayerState,
    pool_id: &str,
    now: i64,
) -> RuleResult<PoolDetail> {
    let tables = tables.or_internal("寻访静态表未加载")?;
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    let detail = tables
        .detail_at(pool_id, now)
        .ok_or_else(|| incomplete_pool_detail(pool_id))?;
    let scope = live_gacha_pity_scope(tables, state, pool_id)?;
    let mut out = detail.clone();
    ensure_pool_rule_detail(pool, &mut out);
    let selections = tables.selections.get(pool_id);
    if pool.rule_type == "FESCLASSIC" {
        if let Some(ranks) = selections {
            ensure_kernel_selection_display(&mut out, ranks);
        }
    }
    let object = out.as_object_mut().or_internal("卡池详情格式异常")?;
    let up = selected_up(tables, state, pool);
    // 未锁定时展示可选范围，锁定后只显示实际可抽的六星。
    if matches!(pool.rule_type.as_str(), "BACKFLOW" | "SPECIAL") {
        let six = selections.and_then(|ranks| {
            ranks
                .iter()
                .find(|entry| entry.rank == SIX_STAR && entry.percent == 1.0)
        });
        let rows = object
            .get_mut("availCharInfo")
            .and_then(|info| info.get_mut("perAvailList"))
            .and_then(Value::as_array_mut);
        if let (Some(six), Some(rows)) = (six, rows) {
            let ids = up.as_ref().map(|up| up_for_rank(up, SIX_STAR));
            let candidates = ids.as_ref().unwrap_or(&six.candidates);
            for row in rows
                .iter_mut()
                .filter(|row| row["rarityRank"].as_i64() == Some(SIX_STAR))
            {
                row["charIdList"] = json!(candidates);
            }
        }
    }
    object.entry("gachaObjGroups").or_insert(Value::Null);
    if let Some(up) = up {
        let info = object.entry("upCharInfo").or_insert(Value::Null);
        if info.is_null() {
            *info = json!({});
        }
        let per = info
            .as_object_mut()
            .or_internal("卡池 upCharInfo 格式异常")?
            .entry("perCharList")
            .or_insert(Value::Null);
        if per.is_null() {
            *per = json!([]);
        }
        let per = per
            .as_array_mut()
            .or_internal("卡池 perCharList 格式异常")?;
        let ranks: Vec<i64> = match &up {
            Value::Object(map) => map
                .keys()
                .filter_map(|key| key.parse::<i64>().ok())
                .collect(),
            _ => up_for_rank(&up, SIX_STAR)
                .first()
                .and_then(|id| char_rarity_in_detail(detail, id))
                .into_iter()
                .collect(),
        };
        for rank in ranks {
            let list = up_for_rank(&up, rank);
            if list.is_empty() {
                continue;
            }
            let Some(selection) =
                selections.and_then(|entries| entries.iter().find(|entry| entry.rank == rank))
            else {
                continue;
            };
            let index = per
                .iter()
                .position(|entry| entry["rarityRank"] == rank)
                .unwrap_or_else(|| {
                    per.push(json!({"rarityRank": rank}));
                    per.len() - 1
                });
            let entry = &mut per[index];
            entry["charIdList"] = json!(list);
            entry["count"] = json!(selection.count);
            entry["percent"] = json!(selection.percent / selection.count as f64);
        }
    }
    // RATE_UP_6 表示连续未中的出率提升，历史未知时展示本池计数。
    let non_hit = read_pity_record_v3(state, scope, pool_id)?
        .and_then(|record| record.non_hit_before)
        .unwrap_or_else(|| read_pity(state, pool).non_hit);
    let six_star = tables
        .six_star_rules
        .get(pool_id)
        .or_internal("当期寻访缺少六星概率")?;
    Ok(PoolDetail {
        detail: out,
        has_rate_up: six_star.rate(non_hit) > six_star.base,
    })
}

fn char_rarity_in_detail(detail: &Value, char_id: &str) -> Option<i64> {
    avail_ranks(detail)
        .find(|entry| {
            entry
                .field_array("charIdList")
                .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(char_id)))
        })
        .and_then(|entry| entry.field_i64("rarityRank"))
}

pub fn choose_pool_up(
    tables: Option<&GachaTables>,
    package: &Package,
    state: &mut PlayerState,
    pool_id: &str,
    choose_char: &Value,
    now: i64,
) -> RuleResult<bool> {
    let tables = tables.or_internal("寻访静态表未加载")?;
    let pool = some_or!(tables.pool(pool_id), return Ok(false));
    if validate_pool_window(state, pool, now).is_err() {
        return Ok(false);
    }
    let container = some_or!(selection_container(&pool.rule_type), return Ok(false));
    tables
        .detail(pool_id)
        .ok_or_else(|| incomplete_pool_detail(pool_id))?;
    let ranks = some_or!(tables.selections.get(pool_id), return Ok(false));
    if !selection_matches(ranks, choose_char) || selected_up(tables, state, pool).is_some() {
        return Ok(false);
    }
    if up_all_chars(choose_char)
        .iter()
        .any(|id| !char_exists(package, id))
    {
        return Ok(false);
    }
    state.set_value(&["gacha", container, pool_id, "upChar"], choose_char)?;
    Ok(true)
}

/// 限定赠送与普通抽取分开：只发干员，不产出契约币，也不触碰保底。
pub fn claim_free_char_v4(
    state: &mut PlayerState,
    package: &Package,
    tables: Option<&GachaTables>,
    now: i64,
    pool_id: &str,
    grant_char: GrantChar,
) -> RuleResult<Option<CharGetOutcome>> {
    let tables = tables.or_internal("寻访静态表未加载")?;
    let pool = tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    if pool.rule_type != "LIMITED" || !pool.has_free_char || pool.free_count <= 0 {
        return Ok(None);
    }
    // 卡池结束时赠送计数失效；交换所的额外开放时间不延长此入口。
    if now < pool.open_time || now > pool.end_time {
        return Ok(None);
    }
    if pool.limited_char_id.is_empty() || !char_exists(package, &pool.limited_char_id) {
        return Err(RuleError::internal("限定赠送干员配置缺失或无效"));
    }
    let count = state.get_i64_or_zero(&["gacha", "limit", pool_id, "poolCnt"]);
    let recruited = state
        .get(&["gacha", "limit", pool_id, "recruitedFreeChar"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if count < pool.free_count || recruited {
        return Ok(None);
    }
    state.set_value(
        &["gacha", "limit", pool_id, "recruitedFreeChar"],
        json!(true),
    )?;
    grant_char(state, package, now, &pool.limited_char_id, "LIMITED").map(Some)
}
