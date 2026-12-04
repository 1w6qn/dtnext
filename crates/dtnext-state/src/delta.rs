use super::slots::{write_i64, DeltaNode};
use super::{PlayerState, EXT_PARTITION};

const BUILDING_FIELDS: &[&[&str]] = &[&["building"], &["event", "building"]];

impl PlayerState {
    /// 消费当前增量，附上客户端的 playerDataDelta 信封。没有待下发的变化时返回 None。
    pub fn take_delta_json(&mut self) -> Option<String> {
        self.take_delta_json_with_forced(&[])
    }

    pub fn take_delta_json_with_forced(&mut self, forced: &[&[&str]]) -> Option<String> {
        if forced.is_empty() && self.deleted.is_empty() && !self.parts.iter().any(|part| part.dirty)
        {
            return None;
        }
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(b"{\"playerDataDelta\":{");
        self.write_delta_fields(&mut out, forced);
        out.extend_from_slice(b"}}");
        Some(String::from_utf8(out).expect("delta is utf8"))
    }

    /// 给已有响应信封提供 modified、deleted 两个字段。forced 中的可见路径恒下发。
    pub fn take_delta_fields(&mut self, forced: &[&[&str]]) -> String {
        let mut out = Vec::with_capacity(64);
        self.write_delta_fields(&mut out, forced);
        String::from_utf8(out).expect("delta is utf8")
    }

    fn write_delta_fields(&mut self, out: &mut Vec<u8>, forced: &[&[&str]]) {
        let mut modified = self.dirty_entries(&[]);
        for path in forced {
            let Some((&head, rest)) = path.split_first() else {
                continue;
            };
            if head == EXT_PARTITION {
                continue;
            }
            let Some(&index) = self.index.get(head) else {
                continue;
            };
            let part = &mut self.parts[index];
            if rest.is_empty() && part.whole {
                continue; // dirty_entries 已经投影了整个分区。
            }
            let full: Vec<String> = path.iter().map(|key| (*key).to_owned()).collect();
            if rest.is_empty() {
                modified.insert(&full, part.encoded());
            } else if let Some(bytes) = part
                .tree_ref()
                .ok()
                .and_then(|tree| tree.value_bytes(&full[1..]))
            {
                modified.insert(&full, bytes);
            }
        }
        out.extend_from_slice(b"\"modified\":");
        modified.encode(out);
        self.finish_delta(out);
    }

    /// 基建同步把完整 building 直接编码进响应缓冲。返回值表示此增量能否复用到同一版本的后续响应。
    pub fn write_building_delta_fields(&mut self, out: &mut Vec<u8>) -> bool {
        let Some((building, event_ts, reusable)) = self.building_projection() else {
            self.write_delta_fields(out, BUILDING_FIELDS);
            return false;
        };
        out.extend_from_slice(b"\"modified\":{\"building\":");
        self.parts[building].write_into(out);
        out.extend_from_slice(b",\"event\":{\"building\":");
        write_i64(out, event_ts);
        out.push(b'}');
        let other = self.dirty_entries(&["building", "event"]);
        if !other.is_empty() {
            out.push(b',');
            other.encode_entries(out);
        }
        out.push(b'}');
        self.finish_delta(out);
        reusable
    }

    // 选定投影后才消费脏路径，通用回退仍能看到完整的 modified 与 deleted。
    fn building_projection(&mut self) -> Option<(usize, i64, bool)> {
        let mut reusable = self.deleted.is_empty();
        for part in self.parts.iter().filter(|part| part.dirty) {
            match part.key.as_str() {
                "building" | EXT_PARTITION => {}
                "event" => {
                    if part.whole
                        || part
                            .paths
                            .iter()
                            .any(|path| !matches!(path.as_slice(), [key] if key == "building"))
                    {
                        return None;
                    }
                }
                _ if part.whole => return None,
                _ => reusable = false,
            }
        }
        let building = *self.index.get("building")?;
        let event_ts = self.get_i64(&["event", "building"])?;
        Some((building, event_ts, reusable))
    }

    fn dirty_entries(&mut self, exclude: &[&str]) -> DeltaNode {
        let mut node = DeltaNode::default();
        for part in &mut self.parts {
            if !part.dirty || part.key == EXT_PARTITION || exclude.contains(&part.key.as_str()) {
                continue;
            }
            if part.whole {
                node.insert(std::slice::from_ref(&part.key), part.encoded());
                continue;
            }
            let mut path = vec![part.key.clone()];
            let paths = std::mem::take(&mut part.paths);
            let Ok(tree) = part.tree_ref() else { continue };
            for segments in paths {
                if let Some(bytes) = tree.value_bytes(&segments) {
                    path.truncate(1);
                    path.extend(segments);
                    node.insert(&path, bytes);
                }
            }
        }
        node
    }

    fn finish_delta(&mut self, out: &mut Vec<u8>) {
        out.extend_from_slice(b",\"deleted\":");
        // 客户端按父路径接收被删的兄弟键数组，例如 {"inventory":["3003","3004"]}。
        let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        for path in &self.deleted {
            let Some((key, parent)) = path.split_last() else {
                continue;
            };
            if let Some((_, keys)) = groups.iter_mut().find(|(path, _)| path == parent) {
                keys.push(key.clone());
            } else {
                groups.push((parent.to_vec(), vec![key.clone()]));
            }
        }
        let mut deleted = DeltaNode::default();
        for (parent, keys) in groups {
            deleted.insert(
                &parent,
                serde_json::to_vec(&keys).expect("string keys are JSON"),
            );
        }
        deleted.encode(out);
        self.clear_dirty();
    }

    /// 全量响应已覆盖客户端，或增量已经写完。持久化脏位留给快照。
    pub fn clear_dirty(&mut self) {
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
        self.deleted.clear();
    }
}
