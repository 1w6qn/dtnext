//! 候选状态的共享与隔离。

use std::sync::Arc;

use crate::{Partition, PlayerState};

impl PlayerState {
    /// 准备一次可回滚的业务操作；保留版本、delta 和持久化脏位，写入互不影响。
    /// 调用方必须先完成校验/持久化，再用准备好的状态替换原状态。
    /// 已解析的分区直接共享槽树，未解析的分区共享原始字节。
    pub fn fork(&self) -> Self {
        Self {
            parts: self
                .parts
                .iter()
                .map(|part| Partition {
                    key: part.key.clone(),
                    key_json: part.key_json.clone(),
                    raw: part.raw.clone(),
                    tree: part.tree.clone(),
                    size_hint: part.size_hint,
                    dirty: part.dirty,
                    whole: part.whole,
                    paths: part.paths.clone(),
                    persist_dirty: part.persist_dirty,
                })
                .collect(),
            index: self.index.clone(),
            version: self.version,
            full: None,
            deleted: self.deleted.clone(),
        }
    }

    /// 两个状态是否仍共享此分区的同一份内容，可在比较候选状态时跳过该分区。
    pub fn shares_partition(&self, other: &Self, key: &str) -> bool {
        let (Some(&left), Some(&right)) = (self.index.get(key), other.index.get(key)) else {
            return false;
        };
        let (left, right) = (&self.parts[left], &other.parts[right]);
        let same_tree = matches!((&left.tree, &right.tree),
            (Some(left), Some(right)) if Arc::ptr_eq(left, right));
        same_tree || matches!((&left.raw, &right.raw),
            (Some(left), Some(right)) if left.shares_bytes(right))
    }
}
