//! 持久化变更视图。只持有分区根，生成客户端 delta 后仍可编码同一份结果。
use std::borrow::Cow;
use std::sync::Arc;

use anyhow::Result;
use serde::ser::{Error, SerializeMap};
use serde::{Serialize, Serializer};

use crate::{Obj, PartitionKey, PlayerState, Val};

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
}

impl Serialize for ChangedPartitions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (key, tree) in &self.entries {
            map.serialize_entry(&key.name, &Object(tree, self.depth))?;
        }
        map.end()
    }
}

struct Object<'a>(&'a Obj, usize);

impl Serialize for Object<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let depth = self.1.checked_sub(1).ok_or_else(|| S::Error::custom("partition too deep"))?;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in self.0.entries() {
            match value {
                Val::Obj(child) => map.serialize_entry(key, &Object(child, depth))?,
                Val::Int(n) => map.serialize_entry(key, n)?,
                Val::Float(n) => map.serialize_entry(key, n)?,
                Val::Raw(bytes) if bytes.first() == Some(&b'"') => {
                    map.serialize_entry(key, &value.string_value())?;
                }
                Val::Raw(_) => {
                    // 数组可能嵌套对象，数字与转义沿用原有 JSON 值转换。
                    let leaf = value.to_value();
                    if !dtnext_json::fits_depth(&leaf, depth) {
                        return Err(S::Error::custom("partition too deep"));
                    }
                    map.serialize_entry(key, &leaf)?;
                }
            }
        }
        map.end()
    }
}
