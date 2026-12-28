//! 持久化变更视图。只持有分区根，生成客户端 delta 后仍可编码同一份结果。
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Weak};

use anyhow::Result;
use crate::{Obj, PartitionKey, PlayerState, Val};
use serde_json::Value;

pub struct ChangedPartitions {
    entries: Vec<ChangedPartition>,
    depth: usize,
    evidence: Option<Arc<crate::ExecutionEvidence>>,
}

pub struct ChangedPartition {
    key: Arc<PartitionKey>,
    previous: Option<Arc<Obj>>,
    last_write: Option<&'static std::panic::Location<'static>>,
    tree: Arc<Obj>,
}

/// 大小子树分别按写入顺序淘汰，避免小对象挤出重编码成本高的大对象。
#[derive(Default)]
pub struct PartitionEncodeCache {
    encoded: HashMap<(usize, usize), Box<[u8]>>,
    small: EncodeQueue,
    large: EncodeQueue,
}

#[derive(Default)]
struct EncodeQueue {
    order: VecDeque<(Weak<Obj>, usize)>,
    bytes: usize,
}

impl PartitionEncodeCache {
    pub(crate) fn append(&mut self, tree: &Arc<Obj>, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        // 弱引用保留分配地址，写时复制会分离对象。深度不同须重新校验。
        let key = (Arc::as_ptr(tree) as usize, depth);
        if let Some(bytes) = self.encoded.get(&key) {
            out.extend_from_slice(bytes);
            return Ok(());
        }
        let start = out.len();
        tree.encode_changes(out, depth, None)?;
        let bytes = &out[start..];
        let (queue, limit) = match bytes.len() {
            4_096..16_384 => (&mut self.small, 1024 * 1024),
            16_384..=262_144 => (&mut self.large, 8 * 1024 * 1024),
            _ => return Ok(()),
        };
        while queue.bytes + bytes.len() > limit {
            let (old, depth) = queue.order.pop_front().unwrap();
            queue.bytes -= self.encoded.remove(&(old.as_ptr() as usize, depth)).unwrap().len();
        }
        queue.bytes += bytes.len();
        queue.order.push_back((Arc::downgrade(tree), depth));
        self.encoded.insert(key, bytes.into());
        Ok(())
    }
}

impl PlayerState {
    pub fn changed_partitions(&mut self, current: &mut Self, depth: usize) -> Result<ChangedPartitions> {
        let mut entries = Vec::new();
        for part in self.parts.iter_mut().filter(|p| p.persist_dirty) {
            let old = current.index.get(&part.key.name).map(|&i| &mut current.parts[i]);
            if old.as_ref().is_some_and(|old| part.shares_content(old)) {
                continue;
            }
            let key = Arc::clone(&part.key);
            let last_write = part.last_write;
            let tree = part.tree_ref()?;
            let previous = old.map(|old| old.tree_ref()).transpose()?;
            if previous.is_some_and(|old| old.same_ordered_values(tree)) {
                continue;
            }
            Self::validate_partition_with(&key.name, || Cow::Owned(tree.to_value()))?;
            entries.push(ChangedPartition {
                key,
                previous: previous.cloned(),
                tree: Arc::clone(tree),
                last_write,
            });
        }
        Ok(ChangedPartitions { entries, depth, evidence: self.evidence.clone() })
    }
}

impl ChangedPartitions {
    pub fn evidence(&self) -> Option<&crate::ExecutionEvidence> {
        self.evidence.as_deref()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ChangedPartition> {
        self.entries.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 追加完整分区表。编码失败时调用方丢弃尚未提交的收据。
    pub fn append_json(&self, out: &mut Vec<u8>, cache: &mut PartitionEncodeCache) -> Result<()> {
        out.push(b'{');
        for (i, ChangedPartition { key, tree, .. }) in self.entries.iter().enumerate() {
            if i != 0 {
                out.push(b',');
            }
            out.extend_from_slice(&key.json);
            out.push(b':');
            let children = (key.name == crate::EXT_PARTITION).then_some(&mut *cache);
            tree.encode_changes(out, self.depth, children)?;
        }
        out.push(b'}');
        Ok(())
    }
}

impl ChangedPartition {
    pub fn key(&self) -> &str {
        &self.key.name
    }

    pub fn last_write(&self) -> Option<&'static std::panic::Location<'static>> {
        self.last_write
    }

    /// 对象按键比较，数组作为单个值。返回 false 时调用方应舍弃整个分区的差异。
    pub fn visit_changes(
        &self,
        mut visit: impl FnMut(&[&str], Option<Value>, Option<Value>) -> bool,
    ) -> bool {
        let mut path = vec![self.key()];
        match &self.previous {
            Some(before) => visit_object(before, &self.tree, &mut path, &mut visit),
            None => visit(&path, None, Some(self.tree.to_value())),
        }
    }
}

fn visit_object<'a>(
    before: &'a Obj,
    after: &'a Obj,
    path: &mut Vec<&'a str>,
    visit: &mut impl FnMut(&[&str], Option<Value>, Option<Value>) -> bool,
) -> bool {
    for (key, new) in after.entries() {
        let old = before.get(key);
        path.push(key);
        let keep = match (old, new) {
            (Some(Val::Obj(a)), Val::Obj(b)) => {
                Arc::ptr_eq(a, b) || visit_object(a, b, path, visit)
            }
            (Some(Val::Int(a)), Val::Int(b)) if a == b => true,
            (Some(Val::Float(a)), Val::Float(b)) if a.to_bits() == b.to_bits() => true,
            (Some(Val::Raw(a)), Val::Raw(b)) if Arc::ptr_eq(a, b) || a == b => true,
            _ => visit(path, old.map(Val::to_value), Some(new.to_value())),
        };
        path.pop();
        if !keep {
            return false;
        }
    }
    for (key, old) in before.entries() {
        if after.get(key).is_none() {
            path.push(key);
            let keep = visit(path, Some(old.to_value()), None);
            path.pop();
            if !keep {
                return false;
            }
        }
    }
    true
}
