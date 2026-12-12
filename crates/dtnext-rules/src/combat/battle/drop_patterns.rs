//! 国服逐局掉落观察的抽样器。资料来自运营配置；本模块无网络或文件访问。
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use super::{seeded_stage_drop, StandardBattleStage, StageDropEntry};
use crate::{RewardBundle, RuleError};

type Groups = (Vec<RewardBundle>, Vec<RewardBundle>, Vec<RewardBundle>, Vec<RewardBundle>);
type WindowKey = (i64, Option<i64>);
const MIN_SAMPLES: u64 = 100;

#[derive(Deserialize)]
struct Snapshot {
    pattern_matrix: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    stage_id: String,
    pattern: Pattern,
    times: u64,
    quantity: u64,
    start: i64,
    end: Option<i64>,
}

#[derive(Deserialize)]
struct Pattern {
    drops: Vec<Drop>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Drop {
    item_id: String,
    quantity: i64,
}

#[derive(Default)]
pub struct DropPatterns {
    stages: BTreeMap<String, BTreeMap<WindowKey, Window>>,
}

/// 一次结算内的实际取样次数，含多倍代理。仅在提交后供分片记录。
#[derive(Debug, Clone, Default)]
pub struct DropCoverage {
    pub sampled: u64,
    pub unconfigured: u64,
    pub unavailable: u64,
    pub uncovered: u64,
    pub incompatible: u64,
}

struct Window {
    times: u64,
    covered: u64,
    entries: Vec<(u64, Vec<Drop>)>,
}

#[derive(Default)]
struct ItemTotals {
    reported: u64,
    units: u128,
    usable: u64,
    usable_units: u128,
}

fn ordinary_stage_id(id: &str) -> bool {
    ["main_", "sub_", "wk_"].iter().any(|prefix| id.starts_with(prefix))
}

impl DropPatterns {
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuleError> {
        let out = Self::for_inspection(bytes)?;
        if !out.stages.values().any(|windows| windows.values().any(|w| w.times >= MIN_SAMPLES)) {
            return Err(RuleError::internal("掉落模式快照没有可用普通关样本"));
        }
        Ok(out)
    }

    /// 离线检查允许仅包含小样本窗口，仍核对时间、行格式与计数。
    pub fn for_inspection(bytes: &[u8]) -> Result<Self, RuleError> {
        let snapshot: Snapshot = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("掉落模式快照格式无效：{err}")))?;
        let mut out = Self::default();
        for row in snapshot.pattern_matrix {
            if !ordinary_stage_id(&row.stage_id) || row.quantity == 0 {
                continue;
            }
            if row.stage_id.len() > 64
                || row.start < 0
                || row.end.is_some_and(|end| end <= row.start)
                || row.pattern.drops.len() > 64
                || row.pattern.drops.iter().any(|drop| {
                    drop.item_id.is_empty() || drop.item_id.len() > 64
                        || !(1..=64).contains(&drop.quantity)
                })
            {
                return Err(RuleError::internal("掉落模式快照含非法时间窗或掉落项"));
            }
            let window = out.stages.entry(row.stage_id).or_default()
                .entry((row.start, row.end)).or_insert_with(|| Window {
                    times: row.times,
                    covered: 0,
                    entries: Vec::new(),
                });
            if window.times != row.times {
                return Err(RuleError::internal("同一掉落时间窗的样本总数不一致"));
            }
            window.covered = window.covered.checked_add(row.quantity)
                .filter(|covered| *covered <= window.times)
                .ok_or_else(|| RuleError::internal("掉落模式次数超过总样本数"))?;
            window.entries.push((window.covered, row.pattern.drops));
        }
        Ok(out)
    }

    fn window(&self, id: &str, started_at: i64) -> Option<(&WindowKey, &Window)> {
        let timestamp = started_at.checked_mul(1000)?;
        self.stages.get(id)?.iter().rev()
            .find(|((start, end), _)| *start <= timestamp && end.is_none_or(|end| timestamp < end))
    }

    /// 以样本原始次数为权重，保留未上报概率，不能把可匹配部分归一到 100%。
    pub fn inspect(&self, package: &dtnext_data::Package, id: &str, now: i64) -> serde_json::Value {
        use serde_json::json;
        if !ordinary_stage_id(id) {
            return json!({"stageId": id, "status": "unsupported"});
        }
        let Some(stage) = super::resolve_stage_at(package, id, now) else {
            return json!({"stageId": id, "status": "missingStage"});
        };
        let Some(((start, end), window)) = self.window(id, now) else {
            let reason = if self.stages.contains_key(id) { "outsideWindow" } else { "missingSamples" };
            return json!({"stageId": id, "status": reason});
        };
        if window.times < MIN_SAMPLES {
            return json!({
                "stageId": id, "status": "insufficientSamples",
                "startMs": start, "endMs": end, "samples": window.times, "minimum": MIN_SAMPLES,
            });
        }
        let mut previous = 0;
        let mut usable = 0;
        let mut reasons = BTreeMap::new();
        let mut items = BTreeMap::<&str, ItemTotals>::new();
        for (upto, pattern) in &window.entries {
            let weight = *upto - previous;
            // 同一局可能缺多个物品。原因按项去重，整局只计一次回退。
            let failures: BTreeSet<_> = pattern.iter()
                .filter_map(|drop| Self::materialize(&stage, std::slice::from_ref(drop), "").err())
                .collect();
            let compatible = failures.is_empty();
            if compatible {
                usable += weight;
            }
            for cause in failures {
                *reasons.entry(cause).or_insert(0u64) += weight;
            }
            // 同局同一物品可以分多行上报。命中局数只计一次，件数按整局累计。
            let mut counts = BTreeMap::<&str, u64>::new();
            for drop in pattern {
                *counts.entry(&drop.item_id).or_default() += drop.quantity as u64;
            }
            for (item, count) in counts {
                let totals = items.entry(item).or_default();
                let units = u128::from(count) * u128::from(weight);
                totals.reported += weight;
                totals.units += units;
                if compatible {
                    totals.usable += weight;
                    totals.usable_units += units;
                }
            }
            previous = *upto;
        }
        let failures: Vec<_> = reasons.into_iter().map(|((reason, item), samples)| {
            json!({"reason": reason, "itemId": item, "samples": samples})
        }).collect();
        let items: Vec<_> = items.into_iter().map(|(item, totals)| {
            json!({
                "itemId": item,
                "reportedHits": totals.reported, "reportedUnits": u64::try_from(totals.units).ok(),
                "usableHits": totals.usable, "usableUnits": u64::try_from(totals.usable_units).ok(),
            })
        }).collect();
        json!({
            "stageId": id, "status": if usable == window.times { "complete" }
                else if usable == 0 { "incompatible" } else { "partial" },
            "startMs": start, "endMs": end, "samples": window.times, "usable": usable,
            "uncovered": window.times - window.covered, "incompatible": window.covered - usable,
            "failures": failures, "items": items,
        })
    }

    pub(super) fn roll(
        patterns: Option<&Self>,
        stage: &StandardBattleStage,
        battle_id: &str,
        started_at: i64,
        stats: &mut Option<DropCoverage>,
    ) -> Option<Groups> {
        if !ordinary_stage_id(&stage.stage_id) {
            return None;
        }
        let stats = stats.get_or_insert_with(DropCoverage::default);
        let Some(patterns) = patterns else {
            stats.unconfigured += 1;
            return None;
        };
        let Some((_, window)) = patterns.window(&stage.stage_id, started_at)
            .filter(|(_, window)| window.times >= MIN_SAMPLES)
        else {
            stats.unavailable += 1;
            return None;
        };
        let selected = seeded_stage_drop(battle_id, &stage.stage_id, usize::MAX / 2) % window.times;
        let Some((_, pattern)) = window.entries.get(window.entries.partition_point(|row| row.0 <= selected)) else {
            stats.uncovered += 1;
            return None;
        };
        let groups = Self::materialize(stage, pattern, battle_id).ok();
        if groups.is_some() {
            stats.sampled += 1;
        } else {
            stats.incompatible += 1;
        }
        groups
    }

    fn materialize<'a>(
        stage: &StandardBattleStage, pattern: &'a [Drop], battle_id: &str,
    ) -> Result<Groups, (&'static str, &'a str)> {
        let mut normal = Vec::new();
        let mut unusual = Vec::new();
        let mut additional = Vec::new();
        let mut furniture = Vec::new();
        for drop in pattern {
            if drop.item_id == "furni" {
                let mut candidates: Vec<_> = stage.drop_entries.iter()
                    .filter(|entry| entry.item_type == "FURN")
                    .collect();
                candidates.sort_by(|a, b| a.item_id.cmp(&b.item_id));
                candidates.dedup_by(|a, b| a.item_id == b.item_id);
                if candidates.is_empty() {
                    return Err(("missingFurniture", &drop.item_id));
                }
                for index in 0..drop.quantity as usize {
                    let roll = seeded_stage_drop(battle_id, &stage.stage_id, (usize::MAX / 2) + 1 + index);
                    let entry = candidates[(roll % candidates.len() as u64) as usize];
                    furniture.push(bundle(entry, 1));
                }
                continue;
            }
            let mut entries = stage.drop_entries.iter().filter(|entry| {
                entry.item_id == drop.item_id && matches!(entry.drop_type, 2..=4)
            });
            let entry = entries.next().ok_or(("missingItem", drop.item_id.as_str()))?;
            if entries.any(|other| (other.drop_type, &other.item_type) != (entry.drop_type, &entry.item_type)) {
                return Err(("ambiguousGroup", &drop.item_id));
            }
            let rewards = match entry.drop_type {
                2 => &mut normal,
                3 => &mut unusual,
                4 => &mut additional,
                _ => return Err(("unsupportedGroup", &drop.item_id)),
            };
            rewards.push(bundle(entry, drop.quantity));
        }
        Ok((normal, unusual, additional, furniture))
    }
}

fn bundle(entry: &StageDropEntry, count: i64) -> RewardBundle {
    RewardBundle::new(entry.item_id.clone(), count, entry.item_type.clone())
}
