//! Reconstruct period rosters from introductions, the four native kernel cohorts, and pool-specific featured IDs.
//! These are local historical projections, not a recovered server probability table.
use super::history::{FEATURED, INTRODUCTIONS, NATIVE_WINDOWS};
use super::*;
use std::collections::{BTreeMap, BTreeSet};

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
fn declared_ids(package: &Package, value: Option<&Value>, rank: i64) -> Option<Vec<String>> {
    let rows = value?.as_array()?;
    let ids = string_list(value);
    let unique: BTreeSet<_> = ids.iter().collect();
    if rows.len() != ids.len()
        || unique.len() != ids.len()
        || ids.iter().any(|id| char_rarity(package, id) != Some(rank))
    {
        return None;
    }
    Some(ids)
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
    match ts {
        ..=1680119999 => None,
        ..=1712779199 => Some(0),
        ..=1743019199 => Some(1),
        ..=1774468799 => Some(2),
        _ => Some(3),
    }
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
impl HistoricalRules {
    pub(super) fn read() -> Option<Self> {
        // A candidate added to a later content package does not join an earlier cohort.
        // Missing or changed candidate records are checked only when that candidate is used.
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
        let first = FEATURED.iter().find(|x| x.0 .0 == "NORM_6_0_4")?;
        limited.push((first.0 .1, "char_2014_nian".to_owned()));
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
    // The current standard retentions are checked by core token groups, not by present-day labels alone.
    fn standard(&self, ts: i64, admission: bool) -> Members {
        let removed = standard_removed(ts).map(|i| &self.core[i]);
        let mut m = Members::new();
        for (debut, admitted, rank, id) in &self.introductions {
            if ts < if admission { *admitted } else { *debut }
                || (*rank >= 4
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
            .map(|x| x.1)
            .chain([1680120000, 1712779200, 1743019200, 1774468800])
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
        let mut scope = Scope::Standard;
        let mut kind = Kind::Plain;
        let mut members = self.standard(ts, true);
        let mut ups = Vec::new();
        let mut weights = Vec::new();
        let mut limited = Vec::new();
        let mut texts = Vec::new();
        let id = pool.pool_id.as_str();
        let f = FEATURED.iter().find(|x| x.0 .0 == id);
        let mut featured = if let Some((_, [a, b, c], _)) = f {
            vec![a.to_vec(), b.to_vec(), c.to_vec()]
        } else {
            vec![Vec::new(); 3]
        };
        let mut shares = [0.5, 0.5, 0.2];
        let mut strict = [false; 3];
        match pool.rule_type.as_str() {
            "CLASSIC" | "CLASSIC_DOUBLE" => {
                let meta = meta?;
                scope = Scope::Classic;
                members = self.cohort(pool.open_time)?.clone();
                featured = vec![
                    vec![
                        pool.main_6_rarity_char_id.as_str(),
                        pool.sub_6_rarity_char_id.as_str(),
                    ],
                    vec![],
                    vec![],
                ];
                let five = declared_ids(package, meta.get("rare5CharList"), 4)?;
                if five.len() != 3 || featured[0].iter().any(|x| x.is_empty()) {
                    return None;
                }
                // Kernel metadata supplies the exact rate-up members; the historical regular rule is 50% per rank.
                ups.push(up(FIVE_STAR, &five, 0.5)?);
                if pool.rule_type == "CLASSIC_DOUBLE" {
                    if pool.guarantee_name != "中坚选调" {
                        return None;
                    }
                    kind = Kind::Double;
                }
                for (i, ids) in featured.iter().enumerate() {
                    if !ids.is_empty() {
                        ups.push(up(
                            5 - i as i64,
                            &ids.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>(),
                            shares[i],
                        )?);
                    }
                }
            }
            "FESCLASSIC" => {
                let meta = meta?;
                scope = Scope::Classic;
                members = self.cohort(pool.open_time)?.clone();
                for rank in [4, 5] {
                    let list = declared_ids(
                        package,
                        meta["rarityPickCharDict"].get(format!("TIER_{}", rank + 1)),
                        rank,
                    )?;
                    if list.len() < if rank == 5 { 2 } else { 3 }
                        || list
                            .iter()
                            .any(|id| !members.get(&rank).is_some_and(|m| m.contains(id)))
                    {
                        return None;
                    }
                }
                texts.push(native_text::text(
                    5,
                    "先选定两名六星和三名五星；选定后本期不变。",
                ));
            }
            "SPECIAL" | "BACKFLOW" => {
                let meta = meta?;
                if pool.rule_type == "BACKFLOW" {
                    scope = Scope::Pool;
                }
                let m6 = declared_ids(package, meta["rarityPickCharDict"].get("TIER_6"), 5)?;
                let m5 = declared_ids(package, meta["rarityPickCharDict"].get("TIER_5"), 4)?;
                let dated = self.standard(pool.open_time, false);
                if m6.len() < 3
                    || m5.len() < 3
                    || m6
                        .iter()
                        .any(|id| !dated.get(&5).is_some_and(|v| v.contains(id)))
                    || m5
                        .iter()
                        .any(|id| !dated.get(&4).is_some_and(|v| v.contains(id)))
                {
                    return None;
                }
                members.insert(5, m6);
                for id in m5 {
                    join(&mut members, 4, &id);
                }
                texts.push(native_text::text(
                    5,
                    "先锁定三名六星和三名五星；六星仅出锁定目标，锁定五星合计占五星出率60%。",
                ));
            }
            "ATTAIN" | "CLASSIC_ATTAIN" => {
                let meta = meta?;
                let six = declared_ids(package, meta.get("attainRare6CharList"), 5)?;
                if pool.attain_rare_6_num != 1 || six.is_empty() {
                    return None;
                }
                scope = Scope::Pool;
                members = if pool.rule_type == "CLASSIC_ATTAIN" {
                    self.cohort(pool.open_time)?.clone()
                } else {
                    let cutoff = self
                        .introductions
                        .iter()
                        .filter(|x| six.contains(&x.3))
                        .map(|x| x.0)
                        .max()?;
                    let mut m = self.standard(cutoff, false);
                    // Retirements apply at this celebration's actual date, not its content cutoff.
                    if let Some(i) = standard_removed(pool.open_time) {
                        for r in [4, 5] {
                            m.get_mut(&r)?
                                .retain(|x| !self.core[i].get(&r).is_some_and(|v| v.contains(x)));
                        }
                    }
                    m
                };
                if six
                    .iter()
                    .any(|id| !members.get(&5).is_some_and(|v| v.contains(id)))
                {
                    return None;
                }
                members.insert(5, six);
                texts.push(native_text::text(
                    5,
                    "首次六星优先本池尚未获得的六星；全已拥有时从本池六星中随机获得。",
                ));
            }
            SPECIFIED_SIX => {
                let meta = meta?;
                let six = declared_ids(package, meta.get("charIdList"), 5)?;
                let dated = self.standard(pool.open_time, false);
                if six.len() != 10
                    || six
                        .iter()
                        .any(|id| !dated.get(&5).is_some_and(|v| v.contains(id)))
                {
                    return None;
                }
                members.insert(5, six);
            }
            "NORMAL" | "SINGLE" | "DOUBLE" | "LIMITED" | "LINKAGE" => {
                f?;
                if pool.rule_type == "NORMAL" && featured[0].len() == 4 && featured[1].len() == 6 {
                    strict = [true, true, false];
                    shares = [1.0, 1.0, 0.2];
                } else if pool.rule_type == "NORMAL"
                    && featured[0].len() == 3
                    && featured[1].len() == 3
                    && featured[2].len() == 3
                {
                    strict = [true, false, false];
                    shares = [1.0, 0.6, 0.45];
                }
                if pool.rule_type == "SINGLE" {
                    if featured[0].len() != 1 || pool.guarantee_name != "定向选调" {
                        return None;
                    }
                    kind = Kind::Single;
                }
                if pool.rule_type == "DOUBLE" {
                    if featured[0].len() != 2 || pool.guarantee_name != "标准选调" {
                        return None;
                    }
                    kind = Kind::Double;
                }
                if pool.rule_type == "LINKAGE" {
                    scope = Scope::Pool;
                    if featured[0].len() != 1
                        || featured[1].is_empty()
                        || featured[1].len() > 2
                        || pool.linkage_rule_id.is_empty()
                        || if pool.open_time >= 1777564800 {
                            pool.loop_target_6_count != 120
                                || pool.guarantee_target_6_count != 0
                                || pool.guarantee_target_6_char.is_empty()
                        } else {
                            pool.guarantee_target_6_count != 120 || pool.loop_target_6_count != 0
                        }
                    {
                        return None;
                    }
                    if !pool.guarantee_target_6_char.is_empty()
                        && featured[0][0] != pool.guarantee_target_6_char
                    {
                        return None;
                    }
                    if featured[1].len() == 2 {
                        texts.push(native_text::text(5,"首次获得任意一名当期概率上升的5星干员后，下一次获得5星干员时必定是另一名，仅一次。"));
                    }
                    if pool.loop_target_6_count == 120 {
                        texts.push(native_text::text(5,"每120次内获得联动六星，获得后重新累计。前50次寻访没有获得本期出率上升的5星干员，则下一次五星为本期UP，仅一次。"));
                    } else {
                        texts.push(native_text::text(5, "前120次内必得本期联动六星，仅一次。"));
                    }
                }
                if pool.rule_type == "LIMITED" || id == "NORM_6_0_4" {
                    scope = Scope::Pool;
                    shares[0] = 0.7;
                    if featured[0].len() != 2 || featured[1].is_empty() {
                        return None;
                    }
                    if id != "NORM_6_0_4" {
                        if f?.2 != pool.limited_char_id
                            || !featured[0].contains(&pool.limited_char_id.as_str())
                            || (pool.open_time >= 1714492800
                                && (!pool.has_free_char || pool.free_count != 300))
                            || (pool.open_time < 1714492800
                                && (pool.has_free_char || pool.free_count != 0))
                            || pool.lmtgsid.is_empty()
                        {
                            return None;
                        }
                        limited.push(pool.limited_char_id.clone());
                        let mut old: Vec<_> = self
                            .limited
                            .iter()
                            .filter(|(start, c)| {
                                *start < pool.open_time
                                    && season(*start) == season(pool.open_time)
                                    && unlimit(*start) <= pool.open_time
                                    && !featured[0].contains(&c.as_str())
                            })
                            .cloned()
                            .collect();
                        old.sort_by(|a, b| b.0.cmp(&a.0));
                        let mut seen = BTreeSet::new();
                        old.retain(|x| seen.insert(x.1.clone()));
                        for (i, (_, c)) in old.into_iter().enumerate() {
                            join(&mut members, 5, &c);
                            limited.push(c.clone());
                            if i < 3 {
                                weights.push(json!({"rarityRank":5,"charId":c,"weight":500}));
                            }
                        }
                        texts.push(native_text::text(5,"当期双六星合占70%；已解限的同系列旧限定可出，最近三名非UP旧限定权重为普通候选五倍。每抽一份数据契约。"));
                        if pool.has_free_char && pool.free_count == 300 {
                            texts.push(native_text::text(
                                5,
                                "累计300次可额外领取当期限定一次，不增加契约，不改变六星保底。",
                            ));
                        }
                    }
                }
                // The debut issue includes the whole release cohort immediately, even when
                // an accompanying low-rarity operator has no UP slot. Other pools use admission.
                if self.introductions.iter().any(|(debut, _, _, id)| {
                    (*debut - pool.open_time).abs() <= 43200
                        && featured.iter().flatten().any(|x| *x == id)
                }) {
                    for (debut, _, rank, id) in &self.introductions {
                        if (*debut - pool.open_time).abs() <= 43200 && *debut <= ts + 43200 {
                            join(&mut members, *rank, id);
                        }
                    }
                }
                for (i, ids) in featured.iter().enumerate() {
                    let rank = 5 - i as i64;
                    if strict[i] {
                        members.insert(rank, ids.iter().map(|id| (*id).to_owned()).collect());
                    } else {
                        for id in ids {
                            join(&mut members, rank, id);
                        }
                    }
                    if !ids.is_empty() {
                        ups.push(up(
                            rank,
                            &ids.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>(),
                            shares[i],
                        )?);
                    }
                }
            }
            _ => return None,
        }
        for (rank, ids) in &mut members {
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty()
                || ids.iter().any(|id| {
                    let Some(row) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id) else {
                        return true;
                    };
                    if character_rarity(&row) != Some(*rank)
                        || row.bool("IsNotObtainable") == Some(true)
                    {
                        return true;
                    }
                    if pool.rule_type.starts_with("CLASSIC") || pool.rule_type == "FESCLASSIC" {
                        return row
                            .nonempty_str("ClassicPotentialItemId")
                            .and_then(|token| package.record(ITEM_TABLE, ITEMS_CONTAINER, token))
                            .is_none();
                    }
                    false
                })
            {
                return None;
            }
        }
        if members.len() != 4 {
            return None;
        }
        let family = match scope {
            Scope::Standard => "标准",
            Scope::Classic => "中坚",
            Scope::Pool => "本期独立",
        };
        let mut objects = vec![
            native_text::text(0, "本地历史规则推导"),
            native_text::render("UP_CHAR"),
            native_text::render("AVAIL_CHAR"),
            native_text::text(
                5,
                &format!(
                    "六星基础出率2%；连续50抽未出六星，从第51抽起每抽增加2个百分点，上限100%。{family}保底，获得六星即重置。"
                ),
            ),
        ];
        if pool.guarantee_five {
            objects.push(native_text::text(5, "前10抽至少获得一名五星或以上干员。"));
        }
        match kind{Kind::Double=>objects.push(native_text::text(5,"本期累计150抽以后，下一个六星为本期双UP之一；累计300抽以后，下一个六星为另一名，各一次。")),Kind::Single=>objects.push(native_text::text(5,"连续150抽未获六星UP后，下一名六星为本期UP，仅一次。")),Kind::Plain=>{}}
        objects.extend(texts);
        Some((
            json!({"gachaObjGroups":null,"availCharInfo":{"perAvailList":tier_rows(&members)},"upCharInfo":{"perCharList":ups},"limitedChar":limited,"weightUpCharInfoList":weights,"gachaObjList":objects}),
            Published { scope, kind },
        ))
    }
}
fn tier_rows(m: &Members) -> Vec<Value> {
    m.iter().rev().map(|(rank,ids)|json!({"rarityRank":rank,"charIdList":ids,"totalPercent":match rank{5=>0.02,4=>0.08,3=>0.5,_=>0.4}})).collect()
}
fn up(rank: i64, ids: &[String], share: f64) -> Option<Value> {
    if ids.is_empty() {
        return None;
    }
    Some(
        json!({"rarityRank":rank,"charIdList":ids,"count":ids.len(),"percent":share/ids.len() as f64}),
    )
}

pub(super) fn contract_members(pool: &PoolInfo) -> Option<Vec<(String, i64)>> {
    if pool.rule_type != "LIMITED" || pool.lmtgsid.is_empty() {
        return None;
    }
    let (w, [six, five, _], limited) = FEATURED.iter().find(|r| {
        r.0 .0 == pool.pool_id
            && r.0 .1 == pool.open_time
            && r.0 .2 == pool.end_time
            && r.0 .3 == pool.rule_type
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
        if *start < w.1
            && season(*start) == season(w.1)
            && unlimit(*start) <= w.1
            && !six.contains(&id.as_str())
        {
            members.push((id.to_owned(), 5));
        }
    }
    members.extend(five.iter().map(|id| (id.to_string(), 4)));
    Some(members)
}

pub fn historical_regular_union(pkg: &Package, through: &str) -> Option<[Vec<String>; 3]> {
    let native = pkg.record(GACHA_TABLE, "GachaPoolClient", through)?;
    let w = FEATURED.iter().map(|r| &r.0).find(|w| w.0 == through)?;
    if native.str("GachaPoolId") != Some(w.0)
        || native.i64("OpenTime") != Some(w.1)
        || native.i64("EndTime") != Some(w.2)
    {
        return None;
    }
    let hist = HistoricalRules::read()?;
    let regular = hist.standard(w.1, true);
    let selected = FEATURED.iter().find(|r| r.0 .0 == through)?;
    let kernel = hist.cohort(w.1);
    let mut out: [Vec<String>; 3] = Default::default();
    for (index, rank) in (2..=4).enumerate() {
        let mut ids = BTreeSet::new();
        ids.extend(regular.get(&rank)?.iter().cloned());
        if (3..=4).contains(&rank) {
            ids.extend(
                selected.1[(5 - rank) as usize]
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
