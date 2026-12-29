use std::sync::{Arc, Weak};

use crate::{Obj, PlayerState, Raw};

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
    /// 比较全部分区（含隐藏分区）的有序业务值。未解析且未共享的分区保守判异。
    /// 不比较版本、投递和持久化标记，只适用于不读取这些元数据的规则。
    pub fn same_ordered_values(&self, other: &Self) -> bool {
        self.parts.len() == other.parts.len()
            && self.parts.iter().zip(&other.parts).all(|(a, b)| {
                a.key.name == b.key.name && (a.shares_content(b)
                    || matches!((&a.tree, &b.tree), (Some(x), Some(y)) if x.same_ordered_values(y)))
            })
    }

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
        let obj = self.slot_at(path)?.as_object()?;
        Some(ObjectStamp(Arc::downgrade(obj)))
    }

    /// 仅用于所有 Ok 结果都应提交的规则。返回 Ok 也可能表示业务拒绝时由调用方决定是否采用候选态。
    pub fn try_update<T, E>(&mut self, apply: impl FnOnce(&mut Self) -> Result<T, E>) -> Result<T, E> {
        let mut candidate = self.fork();
        let result = apply(&mut candidate)?;
        *self = candidate;
        Ok(result)
    }

    /// 调用方必须先完成校验/持久化，再用准备好的状态替换原状态。
    pub fn fork(&self) -> Self {
        Self {
            parts: self.parts.clone(),
            index: Arc::clone(&self.index),
            version: self.version,
            client_stamp: self.client_stamp.clone(),
            cached_user_bytes: None,
            deleted: self.deleted.clone(),
            evidence: self.evidence.clone(),
        }
    }

    /// 两个状态是否仍共享此分区的同一份内容，可在比较候选状态时跳过该分区。
    pub fn shares_partition(&self, other: &Self, key: &str) -> bool {
        let (Some(&left), Some(&right)) = (self.index.get(key), other.index.get(key)) else {
            return false;
        };
        self.parts[left].shares_content(&other.parts[right])
    }
}

impl crate::Partition {
    pub(crate) fn shares_content(&self, other: &Self) -> bool {
        let same_tree = matches!((&self.tree, &other.tree),
            (Some(left), Some(right)) if Arc::ptr_eq(left, right));
        same_tree || matches!((&self.raw, &other.raw),
            (Some(left), Some(right)) if left.shares_bytes(right))
    }
}
