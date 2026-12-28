use super::{seeded_stage_drop, StageDropEntry, StandardBattleStage};
use dtnext_rules_core::prelude::*;
pub(crate) use dtnext_rules_drops::{draw_mode, fixed, mode_pool, Window};
pub use dtnext_rules_drops::{DropCoverage, DropPatterns};
use rand::{rngs::StdRng, Rng, SeedableRng};
use std::collections::{BTreeMap, BTreeSet};

type Groups = (
    Vec<RewardBundle>,
    Vec<RewardBundle>,
    Vec<RewardBundle>,
    Vec<RewardBundle>,
);

pub(super) fn sample_zone<'a>(pkg: &Package, stage: &'a StandardBattleStage) -> &'a str {
    // 主线样本按章节归档，限时与常驻分区都沿用相同的关卡 ID。
    if let Some((chapter, _)) = stage.stage_id.split_once('-') {
        if chapter.starts_with("main_") && crate::mainss::is_stage(pkg, &stage.stage_id) {
            return chapter;
        }
    }
    &stage.zone_id
}

fn sample_window<'a>(
    p: &'a DropPatterns,
    pkg: &Package,
    stage: &StandardBattleStage,
    now: i64,
) -> Result<&'a Window, &'static str> {
    let zone = sample_zone(pkg, stage);
    match p.window(pkg, &stage.stage_id, zone, now) {
        Err("missingSamples") => {
            let regular = super::compatibility::sample_source(pkg, stage, now).ok_or("missingSamples")?;
            p.window(pkg, &regular, zone, now)
        }
        result => result,
    }
}

pub fn inspect(patterns: &DropPatterns, pkg: &Package, id: &str, now: i64) -> Value {
    let Some(stage) = super::resolve_stage_at(pkg, id, now) else {
        return json!({"stageId":id,"status":"missingStage"});
    };
    let w = match sample_window(patterns, pkg, &stage, now) {
        Ok(w) => w,
        Err(status) => {
            return json!({"stageId":id,"zone":sample_zone(pkg, &stage),"status":status});
        }
    };
    let projection = Projection::new(pkg, patterns, &stage, w);
    let (patterns_len, projection_weight) = projection.histogram(w);
    let mut hits = vec![(0u64, 0u128); w.items.len()];
    let mut prev = 0;
    for (until, items) in &w.outcomes {
        let n = until - prev;
        prev = *until;
        for (i, count) in items {
            hits[*i].0 += n;
            hits[*i].1 += u128::from(n) * (*count as u128);
        }
    }
    let items:Vec<_>=w.items.iter().enumerate().map(|(i,id)| json!({"id":id,
        "hits":hits[i].0,"units":u64::try_from(hits[i].1).ok(),"awarded":projection.entries[i].is_some()})).collect();
    let status = if projection.entries.iter().all(Option::is_none) {
        "noResolvedTracked"
    } else if projection.missing.is_empty() {
        "completeTracked"
    } else {
        "partialTracked"
    };
    json!({"stageId":id,"zone":w.zone,"rank":3,"status":status,
        "estimatedQuantities":estimated_quantities(pkg, id),
        "startMs":w.start,"endMs":w.end,"samples":w.samples,"minimumSamples":w.minimum_samples.unwrap_or(patterns.sample_minimum()),"combinations":w.outcomes.len(),
        "projectedCombinations":patterns_len,"projectedWeight":projection_weight,
        "handledAsFixed":projection.fixed,"notResolved":projection.missing, "reported":items})
}

pub fn explain(patterns: &DropPatterns, pkg: &Package, id: &str, now: i64) -> Value {
    let mut v = inspect(patterns, pkg, id, now);
    if let Some(s) = super::resolve_stage_at(pkg, id, now) {
        let zone = sample_zone(pkg, &s);
        let edition = zone
            .split_once("_zone")
            .map(|(e, _)| e)
            .unwrap_or(zone);
        let mut fixed_rows = Vec::new();
        {
            let scopes = BTreeSet::from([edition, zone]);
            for scope in scopes {
                for (rank, first, id, n) in patterns.fixed_rows(pkg, scope, &s.stage_id) {
                    fixed_rows
                        .push(json!({"edition":scope,"rank":rank,"first":first,"id":id,"count":n}));
                }
            }
        }
        v["fixed"] = json!(fixed_rows);
        v["nativeFirstPass"] = json!(s.first_pass_rewards.iter()
            .filter(|b| b.count > 0)
            .collect::<Vec<_>>());
        v["nativeFirst"] = json!(s
            .first_rewards
            .iter()
            .filter(|b| b.count > 0)
            .collect::<Vec<_>>());
        v["activityCoinPreflight"] = json!(match crate::act9d0::require_battle_coins(
            pkg, &s, now, true, None
        ) {
            Ok(()) => "pass".to_owned(),
            Err(e) => e.to_string(),
        });
    }
    v
}

pub fn audit(patterns: &DropPatterns, pkg: &Package, now: i64) -> Value {
    let mut current = BTreeMap::<String, usize>::new();
    let mut history = BTreeMap::<String, usize>::new();
    let mut active_ids = BTreeSet::new();
    for (id, w) in patterns.all_windows() {
        if active_ids.insert(id) {
            let v = inspect(patterns, pkg, id, now);
            *current
                .entry(v["status"].as_str().unwrap_or("unknown").into())
                .or_default() += 1;
        }
        let lo = (w.start + 999) / 1000;
        let t = w.end.map_or(now.max(lo), |e| lo + ((e / 1000 - lo) / 2));
        let v = inspect(patterns, pkg, id, t);
        let mut status = v["status"].as_str().unwrap_or("unknown");
        if v.get("zone")
            .and_then(Value::as_str)
            .is_some_and(|z| z != w.zone)
        {
            status = "otherNativeZone";
        }
        *history.entry(status.into()).or_default() += 1;
    }
    json!({"currentByStage":current,"atSampleEpoch":history,"minimumSamples":patterns.sample_minimum()})
}

pub(super) fn roll(
    patterns: Option<&DropPatterns>,
    pkg: &Package,
    stage: &StandardBattleStage,
    battle_id: &str,
    started_at: i64,
    stats: &mut Option<DropCoverage>,
) -> Option<Groups> {
    let stats = stats.get_or_insert_with(DropCoverage::default);
    let Some(p) = patterns else {
        stats.unconfigured += 1;
        return None;
    };
    let w = match sample_window(p, pkg, stage, started_at) {
        Ok(w) => w,
        Err("unmatchedRelease" | "zoneOrWindowMismatch") => {
            stats.incompatible += 1;
            return None;
        }
        Err(_) => {
            stats.unavailable += 1;
            return None;
        }
    };
    let pr = Projection::new(pkg, p, stage, w);
    if !pr.missing.is_empty() {
        stats.uncovered += 1;
    }
    if pr.entries.iter().all(Option::is_none) {
        return None;
    }
    // Sampling the complete distribution before projection preserves dependencies and empty outcomes.
    let items = sample_items(w, battle_id, &stage.stage_id);
    let mut result = Groups::default();
    for &(i, n) in items {
        if let Some(e) = pr.entries[i] {
            add(
                &mut result,
                e.drop_type,
                RewardBundle::new(&e.item_id, n, &e.item_type),
            );
        }
    }
    stats.sampled += 1;
    Some(result)
}

fn sample_items<'a>(w: &'a Window, battle_id: &str, stage: &str) -> &'a [(usize, i64)] {
    let draw = StdRng::seed_from_u64(seeded_stage_drop(battle_id, stage, 0x44524f50))
        .gen_range(0..w.samples);
    &w.outcomes[w.outcomes.partition_point(|(end, _)| *end <= draw)].1
}

pub(crate) fn event_items(
    pkg: &Package, edition: &str, stage: &str, now: i64, ids: &[&str], battle_id: Option<&str>,
) -> RuleResult<Vec<RewardBundle>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let patterns = pkg.rule_input::<DropPatterns>().or_internal("缺少活动逐局掉落目录")?;
    let w = patterns.window(pkg, stage, &format!("{edition}_zone1"), now)
        .map_err(|why| RuleError::internal(format!("活动逐局掉落不可用：{edition}/{stage}/{why}")))?;
    let mut mapped = BTreeMap::new();
    for &id in ids {
        let base = id.strip_suffix("_rep_1").unwrap_or(id);
        let index = w.items.iter().position(|item| item == base)
            .ok_or_else(|| RuleError::internal(format!("逐局掉落缺少活动道具：{edition}/{stage}/{id}")))?;
        mapped.insert(index, id);
    }
    let items = if edition == "act50side" {
        // TD 后五关大量记录只上报普通掉落。炼金材料在有炼金记录的局内按原组合频数抽取。
        let mut total = 0;
        let mut previous = 0;
        let mut recorded = Vec::new();
        for (end, row) in &w.outcomes {
            if row.iter().any(|(i, _)| mapped.contains_key(i)) {
                total += end - previous;
                recorded.push((total, row.as_slice()));
            }
            previous = *end;
        }
        if total == 0 {
            return Err(RuleError::internal(format!("缺少炼金逐局组合：{edition}/{stage}")));
        }
        let Some(battle_id) = battle_id else { return Ok(Vec::new()) };
        let draw = StdRng::seed_from_u64(seeded_stage_drop(battle_id, stage, 0x4d454c44))
            .gen_range(0..total);
        recorded[recorded.partition_point(|(end, _)| *end <= draw)].1
    } else {
        // 额外道具与本局关卡素材使用同一条样本。
        let Some(battle_id) = battle_id else { return Ok(Vec::new()) };
        sample_items(w, battle_id, stage)
    };
    Ok(items.iter().filter_map(|&(i, n)| {
        Some(RewardBundle::new(*mapped.get(&i)?, n, "ACTIVITY_ITEM"))
    }).collect())
}

fn add(groups: &mut Groups, kind: i64, b: RewardBundle) {
    match kind {
        2 => groups.0.push(b),
        3 => groups.1.push(b),
        4 | 9 => groups.2.push(b),
        7 => groups.3.push(b),
        _ => {}
    }
}

// 采购凭证缺少逐局频数。AP-5 用社区估计的 1:3:1，前四关只确认范围，档内等权。
fn estimated_quantities<'a>(pkg: &'a Package, stage: &str) -> Option<&'a [(u64, Option<String>, i64)]> {
    mode_pool(pkg, "stage.quantityEstimate", stage)
}

struct Projection<'a> {
    entries: Vec<Option<&'a StageDropEntry>>,
    missing: BTreeSet<String>,
    fixed: BTreeSet<String>,
}

impl<'a> Projection<'a> {
    fn histogram(&self, w: &Window) -> (usize, u64) {
        let mut entries = BTreeMap::<Vec<(usize, i64)>, u64>::new();
        let mut previous = 0;
        for (until, picks) in &w.outcomes {
            let key = picks
                .iter()
                .filter(|(i, _)| self.entries[*i].is_some())
                .copied()
                .collect();
            *entries.entry(key).or_default() += until - previous;
            previous = *until;
        }
        (entries.len(), entries.values().sum())
    }

    fn new(
        pkg: &Package,
        catalog: &DropPatterns,
        stage: &'a StandardBattleStage,
        w: &Window,
    ) -> Self {
        let edition = w
            .zone
            .split_once("_zone")
            .map(|(id, _)| id)
            .unwrap_or(&w.zone);
        let quantities = estimated_quantities(pkg, &stage.stage_id);
        let estimated = |id: &str| quantities.is_some_and(|rows| {
            rows.iter().any(|(_, item, _)| item.as_deref() == Some(id))
        });
        let is_fixed = |id: &str| {
            [edition, w.zone.as_str()].into_iter().any(|e| {
                catalog
                    .fixed_count(pkg, e, &stage.stage_id, super::COMPLETE_STATE, false, id)
                    .is_some()
            })
        };
        let mut fixed = BTreeSet::new();
        let mut missing = BTreeSet::new();
        let entries = w
            .items
            .iter()
            .map(|id| {
                if estimated(id) {
                    return None;
                }
                if is_fixed(id) {
                    fixed.insert(id.clone());
                    return None;
                }
                let mut matches = stage.drop_entries.iter().filter(|e| {
                    matches!(e.drop_type, 2 | 3 | 4 | 7 | 9)
                        && if id == "furni" {
                            e.drop_type == 7 && e.item_type == "FURN"
                        } else {
                            e.item_id == *id
                                || (e.drop_type == 9 && e.item_id.strip_suffix("_rep_1") == Some(id.as_str()))
                        }
                });
                let result = matches.next().and_then(|first| {
                    matches.try_fold(first, |entry, other| {
                        if entry.item_id != other.item_id || entry.item_type != other.item_type {
                            return None;
                        }
                        // 联合样本只有总数。同一道具兼有常规与额外掉落时只展示一次。
                        match (entry.drop_type, other.drop_type) {
                            (a, b) if a == b => Some(entry),
                            (2, 4) => Some(entry),
                            (4, 2) => Some(other),
                            _ => None,
                        }
                    })
                });
                if result.is_none() {
                    missing.insert(id.clone());
                }
                result
            })
            .collect::<Vec<_>>();
        for e in &stage.drop_entries {
            if estimated(&e.item_id) {
                continue;
            }
            if is_fixed(&e.item_id) {
                fixed.insert(e.item_id.clone());
                continue;
            }
            if !entries
                .iter()
                .flatten()
                .any(|mapped| mapped.item_id == e.item_id && mapped.item_type == e.item_type)
            {
                missing.insert(e.item_id.clone());
            }
        }
        Self {
            entries,
            missing,
            fixed,
        }
    }
}

pub(super) fn stage_drops(
    patterns: Option<&DropPatterns>,
    package: &Package,
    stage: &StandardBattleStage,
    battle_id: &str,
    started_at: i64,
    outcome: &mut super::StandardBattleFinishOutcome,
) -> RuleResult<Groups> {
    let complete = outcome.complete_state == super::COMPLETE_STATE;
    let groups = if complete { &stage.complete_drops } else { &stage.pass_drops };
    if let Some(native) = native_roll(groups, &stage.stage_id, battle_id)? {
        outcome.evidence.hit("采用关卡原生掉落组");
        return Ok(native);
    }
    if stage.drop_entries.is_empty() {
        return Ok(Groups::default());
    }
    if !complete {
        outcome.drop_coverage.get_or_insert_with(Default::default).unavailable += 1;
        return Ok(Groups::default());
    }
    let rolled = roll(patterns, package, stage, battle_id, started_at, &mut outcome.drop_coverage);
    if rolled.is_some() {
        outcome.evidence.hit("采用关卡掉落样本");
    }
    let mut result = rolled.unwrap_or_default();
    if let Some(patterns) = patterns {
        if let Some(choices) = estimated_quantities(package, &stage.stage_id) {
            let seed = seeded_stage_drop(battle_id, &stage.stage_id, 0x5155414e);
            if let Some((id, count)) = draw_mode(choices, &mut StdRng::seed_from_u64(seed)) {
                let entry = stage.drop_entries.iter().find(|e| e.item_id == id)
                    .or_internal("数量奖池与关卡掉落不一致")?;
                add(&mut result, entry.drop_type, RewardBundle::new(id, count, &entry.item_type));
            }
        }
        let zone = sample_zone(package, stage);
        for (rank, first, id, count) in patterns.fixed_rows(package, zone, &stage.stage_id) {
            // 龙门币含基础收益，由基础结算统一发放。其余定额不依赖逐局样本。
            if first || rank != outcome.complete_state || count == 0 || id == super::GOLD_ID {
                continue;
            }
            if let Some(entry) = stage.drop_entries.iter().find(|e| e.item_id == id) {
                add(&mut result, entry.drop_type, RewardBundle::new(id, count, &entry.item_type));
            }
        }
    }
    Ok(result)
}

fn native_roll(
    groups: &dtnext_rules_core::stage::NativeDropGroups,
    stage: &str,
    battle_id: &str,
) -> RuleResult<Option<Groups>> {
    use dtnext_rules_core::stage::NativeDropGroups;
    let rows = match groups {
        NativeDropGroups::Absent => return Ok(None),
        NativeDropGroups::Malformed => {
            return Err(RuleError::internal(format!(
                "原包关卡掉落权重组无效：{stage}"
            )));
        }
        NativeDropGroups::Weighted(rows) => rows,
    };
    let mut result = Groups::default();
    let mut rng = StdRng::seed_from_u64(seeded_stage_drop(battle_id, stage, 0x4e415449));
    for row in rows {
        let total = row.last().or_internal("原包掉落权重组为空")?.0;
        let draw = rng.gen_range(0..total);
        let (_, kind, bundle) = &row[row.partition_point(|(end, _, _)| *end <= draw)];
        if let Some(b) = bundle {
            add(&mut result, *kind, b.clone());
        }
    }
    Ok(Some(result))
}

pub(crate) fn covers(pkg: &Package, stage_id: &str, now: i64, rank: i64, item: &str) -> bool {
    if rank != super::COMPLETE_STATE {
        return false;
    }
    let Some(stage) = super::resolve_stage_at(pkg, stage_id, now) else {
        return false;
    };
    let Some(p) = pkg.rule_input::<DropPatterns>() else {
        return false;
    };
    let Ok(w) = sample_window(p, pkg, &stage, now) else {
        return false;
    };
    Projection::new(pkg, p, &stage, w)
        .entries
        .into_iter()
        .flatten()
        .any(|e| e.item_id == item)
}

pub(crate) fn mode_bundle<'a>(
    pkg: &'a Package,
    mode: &str,
    key: &str,
    seed: u64,
) -> Option<&'a [(String, i64)]> {
    let choices = dtnext_rules_drops::bundle_pool(pkg, mode, key)?;
    let mut draw =
        StdRng::seed_from_u64(seed).gen_range(0..choices.iter().map(|(n, _)| n).sum::<u64>());
    for (n, items) in choices {
        if draw < *n {
            return Some(items);
        }
        draw -= *n;
    }
    None
}
