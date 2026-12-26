//! 按干员登场、常驻准入、中坚批次及当期 UP 名单推导历史卡池，概率为本地规则。

mod declared;
mod featured;
mod projection;

use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use super::history::{FEATURED, INTRODUCTIONS, NATIVE_WINDOWS};
use super::{char_rarity, dynamic_value, PoolInfo, FIVE_STAR, GACHA_TABLE, SPECIFIED_SIX};

const FIRST_LIMITED_POOL: &str = "NORM_6_0_4";
const STANDARD_REMOVALS: [i64; 4] = [1680120000, 1712779200, 1743019200, 1774468800];

type Members = BTreeMap<i64, Vec<String>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Standard,
    Classic,
    Pool,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Plain,
    Single,
    Double,
}

#[derive(Clone, Copy)]
pub(super) struct Published {
    pub scope: Scope,
    pub kind: Kind,
}

enum EntryDate {
    Debut,
    Admission,
}

struct Projection {
    rule: Published,
    members: Members,
    rate_ups: Vec<Value>,
    weights: Vec<Value>,
    limited: Vec<String>,
    notes: Vec<&'static str>,
}

pub(super) struct HistoricalRules {
    core: [Members; 4],
    introductions: Vec<(i64, i64, i64, String)>,
    limited: Vec<(i64, String)>,
}

pub(super) fn known_ordinary_end() -> i64 {
    FEATURED
        .iter()
        .filter(|(w, _, _)| matches!(w.3, "NORMAL" | "SINGLE" | "DOUBLE"))
        .map(|(w, _, _)| w.2)
        .max()
        .unwrap_or(0)
}

fn join(m: &mut Members, rank: i64, id: &str) {
    let ids = m.entry(rank).or_default();
    if !ids.iter().any(|x| x == id) {
        ids.push(id.to_owned());
    }
}

fn normal_date(ts: i64) -> (i64, i64, i64) {
    dtnext_rules_core::calendar::civil_from_days((ts + 28800).div_euclid(86400))
}

fn core_stage(ts: i64) -> Option<usize> {
    match ts {
        1680753600..=1713383999 => Some(0),
        1713384000..=1744833599 => Some(1),
        1744833600..=1776283199 => Some(2),
        1776283200.. => Some(3),
        _ => None,
    }
}

fn standard_removed(ts: i64) -> Option<usize> {
    STANDARD_REMOVALS.iter().rposition(|&start| ts >= start)
}

fn season(ts: i64) -> i64 {
    match normal_date(ts).1 {
        1 | 2 => 0,
        8 => 1,
        _ => 2,
    }
}

fn unlimit(ts: i64) -> i64 {
    let (year, month, _) = normal_date(ts);
    let month = match month {
        1 | 2 => 1,
        8 => 7,
        5 => 4,
        11 => 10,
        _ => month,
    };
    dtnext_rules_core::calendar::days_from_civil(year + 1, month, 1) * 86400 - 28800
}

fn returning_limited(open_time: i64, six: &[&str], start: i64, id: &str) -> bool {
    start < open_time
        && season(start) == season(open_time)
        && unlimit(start) <= open_time
        && !six.contains(&id)
}

impl HistoricalRules {
    pub(super) fn read() -> Option<Self> {
        // 包内记录只在对应干员实际入池时校验，后加入的干员不补入早期批次。
        let mut core: [Members; 4] = std::array::from_fn(|_| Members::new());
        let mut introductions = Vec::new();
        let mut seen = BTreeSet::new();
        for &(debut, admitted, rank, batch, ids) in INTRODUCTIONS {
            if !(2..=5).contains(&rank) || !(-1..=3).contains(&batch) || admitted < debut {
                return None;
            }
            for id in ids {
                if !seen.insert(*id) {
                    return None;
                }
                introductions.push((debut, admitted, rank, (*id).to_owned()));
                if batch >= 0 {
                    for cohort in core.iter_mut().skip(batch as usize) {
                        join(cohort, rank, id);
                    }
                }
            }
        }
        let mut limited: Vec<_> = FEATURED
            .iter()
            .filter(|(window, _, id)| window.3 == "LIMITED" && !id.is_empty())
            .map(|(window, _, id)| (window.1, (*id).to_owned()))
            .collect();
        let ((_, start, ..), ..) = FEATURED
            .iter()
            .find(|((id, ..), ..)| *id == FIRST_LIMITED_POOL)?;
        limited.push((*start, "char_2014_nian".to_owned()));
        limited.sort();
        let mut limited_seen = BTreeSet::new();
        limited.retain(|(_, c)| limited_seen.insert(c.clone()));
        Some(Self {
            core,
            introductions,
            limited,
        })
    }

    fn compatible(pool: &PoolInfo) -> bool {
        let window = FEATURED
            .iter()
            .map(|x| &x.0)
            .chain(NATIVE_WINDOWS.iter())
            .find(|w| w.0 == pool.pool_id);
        window
            .is_some_and(|w| w.1 == pool.open_time && w.2 == pool.end_time && w.3 == pool.rule_type)
            && pool.guarantee_five
            && pool.guarantee_five_count == Some(10)
            && pool.guarantee_name
                == match pool.rule_type.as_str() {
                    "SINGLE" => "定向选调",
                    "DOUBLE" => "标准选调",
                    "CLASSIC_DOUBLE" => "中坚选调",
                    _ => "",
                }
    }

    // 按历史中坚批次移出常驻干员，当前包内的标签无法反映早期归属。
    fn standard(&self, ts: i64, entry: EntryDate) -> Members {
        let removed = standard_removed(ts).map(|i| &self.core[i]);
        let mut m = Members::new();
        for (debut, admitted, rank, id) in &self.introductions {
            let available = match entry {
                EntryDate::Debut => *debut,
                EntryDate::Admission => *admitted,
            };
            if ts < available
                || (*rank >= FIVE_STAR
                    && removed.is_some_and(|c| c.get(rank).is_some_and(|ids| ids.contains(id))))
            {
                continue;
            }
            join(&mut m, *rank, id);
        }
        m
    }

    fn cohort(&self, ts: i64) -> Option<&Members> {
        self.core.get(core_stage(ts)?)
    }

    pub(super) fn changes(&self, pool: &PoolInfo) -> Vec<i64> {
        if !matches!(
            pool.rule_type.as_str(),
            "NORMAL"
                | "SINGLE"
                | "DOUBLE"
                | "SPECIAL"
                | "LINKAGE"
                | "LIMITED"
                | "BACKFLOW"
                | SPECIFIED_SIX
        ) {
            return Vec::new();
        }
        let mut times: Vec<_> = self
            .introductions
            .iter()
            .map(|(_, admitted, ..)| *admitted)
            .chain(STANDARD_REMOVALS)
            .filter(|t| *t > pool.open_time && *t <= pool.end_time)
            .collect();
        times.sort_unstable();
        times.dedup();
        times
    }

    pub(super) fn detail(
        &self,
        package: &Package,
        pool: &PoolInfo,
        ts: i64,
    ) -> Option<(Value, Published)> {
        if !Self::compatible(pool) {
            return None;
        }
        let native = package.record(GACHA_TABLE, "GachaPoolClient", &pool.pool_id)?;
        if native.str("GachaPoolId") != Some(pool.pool_id.as_str()) {
            return None;
        }
        let meta = dynamic_value(&native, "DynMeta");
        let projection = match pool.rule_type.as_str() {
            "CLASSIC" | "CLASSIC_DOUBLE" | "FESCLASSIC" => self.classic(package, pool, &meta?)?,
            "SPECIAL" | "BACKFLOW" => self.selection(package, pool, ts, &meta?)?,
            "ATTAIN" | "CLASSIC_ATTAIN" => self.attain(package, pool, &meta?)?,
            SPECIFIED_SIX => self.specified_six(package, pool, ts, &meta?)?,
            "NORMAL" | "SINGLE" | "DOUBLE" | "LIMITED" | "LINKAGE" => self.featured(pool, ts)?,
            _ => return None,
        };
        projection.publish(package, pool)
    }
}

pub(super) fn contract_members(pool: &PoolInfo) -> Option<Vec<(String, i64)>> {
    if pool.rule_type != "LIMITED" || pool.lmtgsid.is_empty() {
        return None;
    }
    let (_, [six, five, _], limited) = FEATURED.iter().find(|((id, open, end, rule), ..)| {
        *id == pool.pool_id
            && *open == pool.open_time
            && *end == pool.end_time
            && *rule == pool.rule_type
    })?;
    if *limited != pool.limited_char_id
        || six.len() != 2
        || !six.contains(limited)
        || five.is_empty()
    {
        return None;
    }
    static OLD: std::sync::OnceLock<Option<HistoricalRules>> = std::sync::OnceLock::new();
    let rules = OLD.get_or_init(HistoricalRules::read).as_ref()?;
    let mut members: Vec<_> = six.iter().map(|id| (id.to_string(), 5)).collect();
    for (start, id) in rules.limited.iter().rev() {
        if returning_limited(pool.open_time, six, *start, id) {
            members.push((id.to_owned(), 5));
        }
    }
    members.extend(five.iter().map(|id| (id.to_string(), 4)));
    Some(members)
}

pub fn historical_regular_union(pkg: &Package, through: &str) -> Option<[Vec<String>; 3]> {
    let native = pkg.record(GACHA_TABLE, "GachaPoolClient", through)?;
    let (w, featured, _) = FEATURED.iter().find(|((id, ..), ..)| *id == through)?;
    if native.str("GachaPoolId") != Some(w.0)
        || native.i64("OpenTime") != Some(w.1)
        || native.i64("EndTime") != Some(w.2)
    {
        return None;
    }
    let hist = HistoricalRules::read()?;
    let regular = hist.standard(w.1, EntryDate::Admission);
    let kernel = hist.cohort(w.1);
    let mut out: [Vec<String>; 3] = Default::default();
    for (index, rank) in (2..=4).enumerate() {
        let mut ids = BTreeSet::new();
        ids.extend(regular.get(&rank)?.iter().cloned());
        if (3..=4).contains(&rank) {
            ids.extend(
                featured[(5 - rank) as usize]
                    .iter()
                    .map(|s| (*s).to_owned()),
            );
        }
        if let Some(m) = kernel.and_then(|m| m.get(&rank)) {
            ids.extend(m.iter().cloned())
        }
        if ids.is_empty() || ids.iter().any(|id| char_rarity(pkg, id) != Some(rank)) {
            return None;
        }
        out[index] = ids.into_iter().collect();
    }
    Some(out)
}
