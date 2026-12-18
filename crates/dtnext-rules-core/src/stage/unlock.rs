//! 按内容包缓存关卡前置反向索引与主线顺序。两种查询都保留原表顺序。

use std::collections::HashMap;
use std::sync::Arc;

use dtnext_data::Package;

use super::{prerequisites, STAGES_CONTAINER, STAGE_TABLE};

pub struct UnlockIndex {
    /// 关卡表顺序的关卡 id。
    ids: Vec<String>,
    /// 每关的解锁前置（空 = 无条件关卡）；已按 required_state 换算成 state 下限。
    conditions: Vec<Vec<(String, i64)>>,
    /// 前置关卡 id → 依赖它的关卡下标（表序）。
    dependents: HashMap<String, Vec<usize>>,
    /// 仅官方给定正 SlProgress 的关卡参与主线排序；零值不推测为某个普通难度节点。
    progress_by_stage: HashMap<String, i64>,
    /// 同一序号可能有多条记录，必须保留歧义而不能按字典遍历顺序选一条。
    stages_by_progress: HashMap<i64, Vec<usize>>,
}

impl UnlockIndex {
    pub fn load(package: &Package) -> Arc<Self> {
        package.cached_projection(|| build_unlock_index(package))
    }

    /// 仅查本次结算关卡的直接后继，不把所有无前置的活动关一次性写进存档。
    pub fn dependents(&self, anchor: &str) -> impl Iterator<Item = (&str, &[(String, i64)])> {
        self.dependents
            .get(anchor)
            .into_iter()
            .flatten()
            .map(|&i| (self.ids[i].as_str(), self.conditions[i].as_slice()))
    }

    /// 未知或更靠后的主线指针保持原样。序号重复或跳号时不推测下一关。
    pub fn next_main_stage(&self, cleared: &str, current: &str) -> Option<(&str, &[(String, i64)])> {
        let progress = *self.progress_by_stage.get(cleared)?;
        if !current.is_empty() && *self.progress_by_stage.get(current)? > progress {
            return None;
        }
        let [position] = self.stages_by_progress.get(&progress.checked_add(1)?)?.as_slice() else {
            return None;
        };
        Some((&self.ids[*position], &self.conditions[*position]))
    }
}

fn build_unlock_index(package: &Package) -> UnlockIndex {
    let mut index = UnlockIndex {
        ids: Vec::new(),
        conditions: Vec::new(),
        dependents: HashMap::new(),
        progress_by_stage: HashMap::new(),
        stages_by_progress: HashMap::new(),
    };
    let Some(keys) = package.keys(STAGE_TABLE, STAGES_CONTAINER) else {
        return index;
    };
    for key in keys {
        let mut conditions = Vec::new();
        let mut progress = 0;
        if let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, &key) {
            progress = record.i64("SlProgress").unwrap_or(0);
            conditions = prerequisites(package, &record)
                .map(|(stage, need)| (stage.trim().to_owned(), need))
                .collect();
        }
        let position = index.ids.len();
        if progress > 0 {
            index.progress_by_stage.insert(key.clone(), progress);
            index
                .stages_by_progress
                .entry(progress)
                .or_default()
                .push(position);
        }
        for (prerequisite, _) in &conditions {
            index
                .dependents
                .entry(prerequisite.clone())
                .or_default()
                .push(position);
        }
        index.ids.push(key);
        index.conditions.push(conditions);
    }
    index
}
