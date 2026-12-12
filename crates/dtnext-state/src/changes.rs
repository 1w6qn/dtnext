//! 持久化变更视图。只持有分区根，生成客户端 delta 后仍可编码同一份结果。
use std::borrow::Cow;
use std::sync::Arc;

use anyhow::Result;
use crate::{Obj, PartitionKey, PlayerState};

pub struct ChangedPartitions {
    entries: Vec<(Arc<PartitionKey>, Arc<Obj>)>,
    depth: usize,
}

impl PlayerState {
    pub fn changed_partitions(&mut self, current: &mut Self, depth: usize) -> Result<ChangedPartitions> {
        let mut entries = Vec::new();
        for part in self.parts.iter_mut().filter(|p| p.persist_dirty) {
            let old = current.index.get(&part.key.name).map(|&i| &mut current.parts[i]);
            if let Some(old) = old {
                if part.shares_content(old) || old.tree_ref()?.same_content(part.tree_ref()?) {
                    continue;
                }
            } else {
                part.tree_ref()?;
            }
            let tree = part.tree.as_ref().expect("parsed partition");
            Self::validate_partition_with(&part.key.name, || Cow::Owned(tree.to_value()))?;
            entries.push((Arc::clone(&part.key), Arc::clone(tree)));
        }
        Ok(ChangedPartitions { entries, depth })
    }
}

impl ChangedPartitions {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 追加完整分区表。编码失败时调用方丢弃尚未提交的收据。
    pub fn append_json(&self, out: &mut Vec<u8>) -> Result<()> {
        out.push(b'{');
        for (i, (key, tree)) in self.entries.iter().enumerate() {
            if i != 0 {
                out.push(b',');
            }
            out.extend_from_slice(&key.json);
            out.push(b':');
            tree.encode_changes(out, self.depth)?;
        }
        out.push(b'}');
        Ok(())
    }
}
