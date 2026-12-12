//! 候选状态的共享与隔离。

use std::sync::{Arc, Weak};

use crate::{Obj, PlayerState, Raw, Val};

/// 记录分区当前的存储表示，不触发解析，也不延长快照缓冲的生命周期。
pub struct PartitionStamp(PartitionSource);

enum PartitionSource {
    Tree(Weak<Obj>),
    Bytes(Weak<Vec<u8>>, std::ops::Range<usize>),
    Packed(Weak<[u8]>),
}

impl PartitionStamp {
    pub fn matches(&self, other: &Self) -> bool {
        use PartitionSource::*;
        match (&self.0, &other.0) {
            (Tree(a), Tree(b)) => a.ptr_eq(b),
            (Bytes(a, x), Bytes(b, y)) => x == y && a.ptr_eq(b),
            (Packed(a), Packed(b)) => a.ptr_eq(b),
            _ => false,
        }
    }
}

/// 不持有槽树的对象标记。嵌套写入经过 Arc::make_mut，旧弱引用会失效或指向旧树。
pub struct ObjectStamp(Weak<Obj>);

impl ObjectStamp {
    pub fn matches(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl PlayerState {
    pub fn partition_stamp(&self, key: &str) -> Option<PartitionStamp> {
        use PartitionSource::*;
        let part = &self.parts[*self.index.get(key)?];
        Some(PartitionStamp(match &part.raw {
            Some(Raw::Shared(bytes, range)) => Bytes(Arc::downgrade(bytes), range.clone()),
            Some(Raw::Owned(bytes)) => Bytes(Arc::downgrade(bytes), 0..bytes.len()),
            Some(Raw::Packed { bytes, .. }) => Packed(Arc::downgrade(bytes)),
            None => Tree(Arc::downgrade(part.tree.as_ref()?)),
        }))
    }

    /// 仅标识分区内的对象，缺失或非对象时不能复用计算结果。
    pub fn object_stamp(&mut self, path: &[&str]) -> Option<ObjectStamp> {
        let (head, rest) = path.split_first()?;
        let index = *self.index.get(*head)?;
        let Val::Obj(obj) = self.parts[index].tree_ref().ok()?.get_at(rest)? else {
            return None;
        };
        Some(ObjectStamp(Arc::downgrade(obj)))
    }

    /// 准备一次可回滚的业务操作；保留版本、delta 和持久化脏位，写入互不影响。
    /// 调用方必须先完成校验/持久化，再用准备好的状态替换原状态。
    /// 已解析的分区直接共享槽树，未解析的分区共享原始字节。
    pub fn fork(&self) -> Self {
        Self {
            parts: self.parts.clone(),
            index: Arc::clone(&self.index),
            version: self.version,
            full: None,
            deleted: self.deleted.clone(),
        }
    }

    /// 只为确实有变化的分区构造一次持久化结果。
    pub fn changed_partition(&mut self, current: &mut Self, key: &str) -> Option<serde_json::Value> {
        if self.shares_partition(current, key) {
            return None;
        }
        let staged = self.parts[*self.index.get(key)?].tree_ref().ok()?;
        if let Some(&index) = current.index.get(key) {
            if current.parts[index].tree_ref().is_ok_and(|old| old.same_content(staged)) {
                return None;
            }
        }
        Some(staged.to_value())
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
