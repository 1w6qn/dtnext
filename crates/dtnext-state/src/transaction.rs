//! 候选状态的共享与隔离。

use std::sync::{Arc, Weak};

use crate::{Obj, PlayerState, Val};

/// 不持有槽树的对象标记。嵌套写入经过 Arc::make_mut，旧弱引用会失效或指向旧树。
pub struct ObjectStamp(Weak<Obj>);

impl ObjectStamp {
    pub fn matches(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

impl PlayerState {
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
