use super::{
    dynamic_value, selection_container, selection_ranks, BoundTicket, FreeEntry, GachaTables,
    PoolInfo, SelectionRank, GACHA_TABLE, RULE_TYPE_ENUM,
};
use dtnext_rules_core::{character::GAME_DATA_TABLE, prelude::*, tables::SHOP_CLIENT_TABLE};
use std::collections::{BTreeMap, HashMap, HashSet};

mod diagnostics;
mod projection;

pub use diagnostics::PoolDiagnostics;

const STANDARD_POOLS: &str = "GachaPoolClient";
const NEWBEE_POOLS: &str = "NewbeeGachaPoolClient";
const LIMIT_TEN: &str = "LimitTenGachaItem";
const LINKAGE: &str = "LinkageGachaItem";
const EXCLUSIVE: &str = "NormalGachaItem";

#[derive(Clone, Copy)]
pub enum TicketSource {
    LimitedTen,
    Bound { container: &'static str, ten: bool },
}

impl TicketSource {
    pub fn for_kind(kind: &str) -> Option<Self> {
        let (container, ten) = match kind {
            "LIMITED_TKT_GACHA_10" => return Some(Self::LimitedTen),
            "LINKAGE_TKT_GACHA" => (LINKAGE, false),
            "LINKAGE_TKT_GACHA_10" => (LINKAGE, true),
            "EXCLUSIVE_TKT_GACHA" => (EXCLUSIVE, false),
            "EXCLUSIVE_TKT_GACHA_10" => (EXCLUSIVE, true),
            _ => return None,
        };
        Some(Self::Bound { container, ten })
    }

    pub fn expiry(self, package: &Package, id: &str) -> Option<i64> {
        let container = match self {
            Self::LimitedTen => LIMIT_TEN,
            Self::Bound { container, .. } => container,
        };
        let row = package.record(GACHA_TABLE, container, id)?;
        if row.str("ItemId") != Some(id) {
            return None;
        }
        if let Self::Bound { ten, .. } = self {
            if row.bool("IsTen")? != ten {
                return None;
            }
            let pool = row.nonempty_str("GachaPoolId")?;
            package.record(GACHA_TABLE, STANDARD_POOLS, pool)?;
        }
        row.i64("EndTime").filter(|expiry| *expiry > 0)
    }
}

struct Pools {
    entries: BTreeMap<String, PoolInfo>,
    selections: HashMap<String, Vec<SelectionRank>>,
}

impl GachaTables {
    pub fn load_with_detail(package: &Package, detail: Option<&Value>) -> RuleResult<Self> {
        let root = package.root(GACHA_TABLE).or_internal("内容包缺少寻访表")?;

        let pools = Pools::load(package, &root)?;
        let mut tables = Self {
            pools: pools.entries,
            selections: pools.selections,
            free: free_entries(package)?,
            limit_ten: limited_tickets(&root)?,
            bound_tickets: bound_tickets(package)?,
            limited_coin_end: coin_schedule(package)?,
            rules: HashMap::new(),
        };
        tables.project_details(package, detail);
        Ok(tables)
    }
}

fn records<'a>(
    package: &'a Package,
    field: &str,
) -> RuleResult<impl Iterator<Item = (&'a str, Option<Record<'a>>)>> {
    package
        .record_entries(GACHA_TABLE, field)
        .ok_or_else(|| RuleError::internal(format!("缺少寻访索引 {field}")))
}

impl Pools {
    fn load(package: &Package, root: &Record<'_>) -> RuleResult<Self> {
        let percents = root
            .list("SpecialGachaPercentDict")
            .or_internal("缺少定向甄选概率")?;
        let mut special_percents = HashMap::new();
        for i in 0..percents.len() {
            let entry = percents.table(i).or_internal("定向甄选概率记录无效")?;
            special_percents.insert(
                entry.require_i64("Key")?,
                f64::from(entry.require_f32("Value")?),
            );
        }
        let standard_price = package
            .root(GAME_DATA_TABLE)
            .and_then(|row| row.i64("AdvancedGachaCrystalCost"))
            .filter(|v| *v > 0)
            .or_internal("标准寻访价格无效")?;
        let mut pools = BTreeMap::new();
        let mut selections = HashMap::new();

        for (pool_id, rec) in records(package, STANDARD_POOLS)? {
            let rec = rec.or_internal("寻访池记录无效")?;
            let pool = read_pool(
                package,
                pool_id,
                rec,
                standard_price,
                &special_percents,
                &mut selections,
            )?;
            pools.insert(pool_id.to_owned(), pool);
        }
        for (pool_id, rec) in records(package, NEWBEE_POOLS)? {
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

        Ok(Self {
            entries: pools,
            selections,
        })
    }
}

fn read_pool(
    package: &Package,
    pool_id: &str,
    rec: Record<'_>,
    standard_price: i64,
    special_percents: &HashMap<i64, f64>,
    selections: &mut HashMap<String, Vec<SelectionRank>>,
) -> RuleResult<PoolInfo> {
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
    let dynamic = |field| {
        dynamic_value(&rec, field)
            .ok_or_else(|| RuleError::internal(format!("寻访池 {pool_id} 缺少有效的 {field}")))
    };
    match rule_type {
        "LIMITED" => {
            let limit = dynamic("LimitParam")?;
            pool.lmtgsid = rec
                .nonempty_str("LMTGSID")
                .or_internal("限定池缺少兑换货币")?
                .to_owned();
            pool.has_free_char = limit["hasFreeChar"]
                .as_bool()
                .or_internal("限定池赠送标志无效")?;
            pool.free_count = limit
                .field_i64("freeCount")
                .or_internal("限定池赠送门槛无效")?;
            pool.limited_char_id = limit
                .field_str("limitedCharId")
                .or_internal("限定池干员编号无效")?
                .to_owned();
        }
        "LINKAGE" => {
            let linkage = dynamic("LinkageParam")?;
            pool.linkage_rule_id = rec
                .nonempty_str("LinkageRuleId")
                .or_internal("联动池缺少规则编号")?
                .to_owned();
            // 循环保底指定目标，早期一次性保底只给出次数。
            if linkage.get("loopTarget6Count").is_some() {
                pool.loop_target_6_count = linkage
                    .field_i64("loopTarget6Count")
                    .or_internal("联动池循环保底次数无效")?;
                pool.guarantee_target_6_char = linkage
                    .field_str("guaranteeTarget6Char")
                    .filter(|id| !id.is_empty())
                    .or_internal("联动池循环保底目标无效")?
                    .to_owned();
            } else {
                pool.guarantee_target_6_count = linkage
                    .field_i64("guaranteeTarget6Count")
                    .or_internal("联动池保底次数无效")?;
            }
        }
        "CLASSIC" | "CLASSIC_DOUBLE" => {
            let meta = dynamic("DynMeta")?;
            pool.main_5_rarity_char_id = meta["rare5CharList"][0]
                .as_str()
                .or_internal("中坚池五星主选干员无效")?
                .to_owned();
            pool.main_6_rarity_char_id = meta
                .field_str("main6RarityCharId")
                .or_internal("中坚池主选干员无效")?
                .to_owned();
            pool.sub_6_rarity_char_id = meta
                .field_str("sub6RarityCharId")
                .or_internal("中坚池副选干员无效")?
                .to_owned();
        }
        "ATTAIN" | "CLASSIC_ATTAIN" => {
            pool.attain_rare_6_num = dynamic("DynMeta")?
                .field_i64("attainRare6Num")
                .or_internal("跨年寻访保底数无效")?;
        }
        rule if selection_container(rule).is_some() => {
            let ranks = selection_ranks(package, rule, &dynamic("DynMeta")?, special_percents)
                .or_internal("自选寻访候选干员或概率无效")?;
            selections.insert(pool_id.to_owned(), ranks);
        }
        _ => {}
    }

    Ok(pool)
}

fn free_entries(package: &Package) -> RuleResult<BTreeMap<String, FreeEntry>> {
    let mut free = BTreeMap::new();
    for (id, rec) in records(package, "FreeGacha")? {
        let rec = rec.or_internal("免费寻访记录无效")?;
        free.insert(
            id.to_owned(),
            FreeEntry {
                open_time: rec.require_i64("OpenTime")?,
                end_time: rec.require_i64("EndTime")?,
                count: rec.require_i64("FreeCount")?,
            },
        );
    }

    Ok(free)
}

fn limited_tickets(root: &Record<'_>) -> RuleResult<Vec<(String, i64)>> {
    let tickets = root
        .list(LIMIT_TEN)
        .or_internal("缺少限定十连券列表")?;
    let mut limit_ten = Vec::with_capacity(tickets.len());
    for i in 0..tickets.len() {
        let rec = tickets.table(i).or_internal("限定十连券记录无效")?;
        let id = rec
            .nonempty_str("ItemId")
            .or_internal("限定十连券编号无效")?;
        limit_ten.push((id.to_owned(), rec.require_i64("EndTime")?));
    }
    // 重复 ItemId 沿用原来的末行覆盖；不同券按内容包行序尝试。
    let mut seen = HashSet::new();
    limit_ten.reverse();
    limit_ten.retain(|(id, _)| seen.insert(id.clone()));
    limit_ten.reverse();

    Ok(limit_ten)
}

fn bound_tickets(package: &Package) -> RuleResult<HashMap<String, BoundTicket>> {
    let mut bound_tickets = HashMap::new();
    for field in [LINKAGE, EXCLUSIVE] {
        for (id, rec) in records(package, field)? {
            let rec = rec.or_internal("专用寻访券记录无效")?;
            let pool = rec
                .nonempty_str("GachaPoolId")
                .or_internal("专用寻访券缺少对应卡池")?;
            bound_tickets.insert(
                id.to_owned(),
                BoundTicket {
                    pool_id: pool.to_owned(),
                    end_time: rec.require_i64("EndTime")?,
                    ten: rec.require_bool("IsTen")?,
                },
            );
        }
    }

    Ok(bound_tickets)
}

fn coin_schedule(package: &Package) -> RuleResult<HashMap<(String, String), i64>> {
    let mut limited_coin_end = HashMap::new();
    if let Some(root) = package.root(SHOP_CLIENT_TABLE) {
        let schedules = root
            .list("LimitedShopSchedule")
            .or_internal("缺少限定兑换排期")?;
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

    Ok(limited_coin_end)
}
