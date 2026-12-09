//! 国服逐局掉落观察的抽样器。资料来自运营配置；本模块无网络或文件访问。
use std::collections::BTreeMap;

use serde::Deserialize;

use super::{seeded_stage_drop, StandardBattleStage, StageDropEntry};
use crate::{RewardBundle, RuleError};

type Groups = (Vec<RewardBundle>, Vec<RewardBundle>, Vec<RewardBundle>, Vec<RewardBundle>);
type WindowKey = (i64, Option<i64>);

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

struct Window {
    times: u64,
    covered: u64,
    entries: Vec<(u64, Vec<Drop>)>,
}

fn ordinary_stage_id(id: &str) -> bool {
    ["main_", "sub_", "wk_"].iter().any(|prefix| id.starts_with(prefix))
}

impl DropPatterns {
    pub fn from_json(bytes: &[u8]) -> Result<Self, RuleError> {
        let snapshot: Snapshot = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("掉落模式快照格式无效：{err}")))?;
        let mut out = Self::default();
        for row in snapshot.pattern_matrix {
            if !ordinary_stage_id(&row.stage_id) || row.times < 100 || row.quantity == 0 {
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
        if out.stages.is_empty() {
            return Err(RuleError::internal("掉落模式快照没有可用普通关样本"));
        }
        Ok(out)
    }

    pub(super) fn roll(
        &self,
        stage: &StandardBattleStage,
        battle_id: &str,
        started_at: i64,
    ) -> Option<Groups> {
        let timestamp = started_at.checked_mul(1000)?;
        let windows = self.stages.get(&stage.stage_id)?;
        let (_, window) = windows.iter().rev()
            .find(|((start, end), _)| *start <= timestamp && end.is_none_or(|end| timestamp < end))?;
        let selected = seeded_stage_drop(battle_id, &stage.stage_id, usize::MAX / 2) % window.times;
        let (_, pattern) = window.entries.get(window.entries.partition_point(|row| row.0 <= selected))?;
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
                    return None;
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
            let entry = entries.next()?;
            if entries.any(|other| (other.drop_type, &other.item_type) != (entry.drop_type, &entry.item_type)) {
                return None;
            }
            let rewards = match entry.drop_type {
                2 => &mut normal,
                3 => &mut unusual,
                4 => &mut additional,
                _ => return None,
            };
            rewards.push(bundle(entry, drop.quantity));
        }
        Some((normal, unusual, additional, furniture))
    }
}

fn bundle(entry: &StageDropEntry, count: i64) -> RewardBundle {
    RewardBundle::new(entry.item_id.clone(), count, entry.item_type.clone())
}
