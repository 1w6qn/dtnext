use super::slots::{write_i64, DeltaNode, Obj, Val};
use super::snapshot::{CHAR_ROTATION, CLIENT_PRESET_RANDOM, STORED_PRESET_RANDOM};
use super::{DeletedValue, PlayerState, EXT_PARTITION};
use std::sync::Arc;

const BUILDING_FIELDS: &[&[&str]] = &[&["building"], &["event", "building"]];

impl PlayerState {
    /// 整档替换后客户端仍持有旧档。只准备投递标记，不改变待提交的快照。
    pub fn prepare_replacement_delta(&mut self, previous: &Self) -> anyhow::Result<()> {
        self.deleted.extend(previous.deleted.iter().cloned());
        let mut missing = Vec::new();
        for old in previous.parts.iter().filter(|p| p.key.name != EXT_PARTITION) {
            let key = &old.key.name;
            let before = old.encoded();
            let after = if let Some(&index) = self.index.get(key) {
                let part = &mut self.parts[index];
                let after = part.encoded();
                let changed = before != after;
                if changed || old.dirty {
                    part.dirty = true;
                    part.whole = true;
                }
                if !changed { continue; }
                after
            } else {
                // deleted 在分区内列出键名，整区消失时清空旧对象。
                b"{}".to_vec()
            };
            if before.trim_ascii_start().starts_with(b"{") && after.trim_ascii_start().starts_with(b"{") {
                missing_children(&Obj::parse_object(&before)?, &Obj::parse_object(&after)?,
                    &mut vec![key.clone()], &mut missing);
            }
        }
        self.deleted.extend(missing.into_iter().map(|(_, removed)| removed));
        for part in &mut self.parts {
            if part.key.name != EXT_PARTITION && !previous.index.contains_key(&part.key.name) {
                part.dirty = true;
                part.whole = true;
            }
        }
        Ok(())
    }

    /// 在线导入一整个分区时，客户端合并 modified 后还需删除旧对象里缺失的键。
    pub fn import_partition_with_delta(&mut self, key: &str, value: serde_json::Value) -> anyhow::Result<()> {
        anyhow::ensure!(key != EXT_PARTITION && value.is_object(), "invalid public partition");
        let Some(&index) = self.index.get(key) else {
            anyhow::bail!("missing partition {key}");
        };
        let before = Arc::clone(self.parts[index].tree_ref()?);
        self.restore_partition(key, value)?;
        let after = self.parts[index].tree_ref()?;
        let mut missing = Vec::new();
        missing_children(&before, after, &mut vec![key.to_owned()], &mut missing);
        self.deleted.extend(missing.into_iter().map(|(_, removed)| removed));
        Ok(())
    }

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

    pub fn write_delta_fields(&mut self, out: &mut Vec<u8>, forced: &[&[&str]]) {
        let deleted = self.deleted_entries();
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
            // 整分区已覆盖该路径的所有子字段。
            if part.whole {
                continue;
            }
            let mut full: Vec<String> = path.iter().map(|key| (*key).to_owned()).collect();
            if rest.is_empty() {
                modified.insert(full, part.client_encoded());
            } else if let Some(bytes) = part
                .tree_ref()
                .ok()
                .and_then(|tree| tree.value_bytes(&full[1..]))
            {
                project_appearance_path(&mut full);
                modified.insert(full, bytes);
            }
        }
        out.extend_from_slice(b"\"modified\":");
        modified.encode(out);
        self.finish_delta(out, &deleted);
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
        if !reusable {
            let other = self.dirty_entries(&["building", "event"]);
            if !other.is_empty() {
                out.push(b',');
                other.encode_entries(out);
            }
        }
        out.push(b'}');
        self.finish_delta(out, &DeltaNode::default());
        reusable
    }

    // 选定投影后才消费脏路径，通用回退仍能看到完整的 modified 与 deleted。
    fn building_projection(&mut self) -> Option<(usize, i64, bool)> {
        if !self.deleted.is_empty() {
            return None;
        }
        let mut reusable = true;
        for part in self.parts.iter().filter(|part| part.dirty) {
            match part.key.name.as_str() {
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
            if !part.dirty || part.key.name == EXT_PARTITION || exclude.contains(&part.key.name.as_str()) {
                continue;
            }
            if part.whole {
                let bytes = part.client_encoded();
                node.insert([part.key.name.clone()], bytes);
                continue;
            }
            let section = part.key.name.clone();
            let paths = std::mem::take(&mut part.paths);
            let Ok(tree) = part.tree_ref() else { continue };
            let mut fields = paths.into_iter().filter_map(|segments| {
                tree.value_bytes(&segments).map(|bytes| (segments, bytes))
            }).peekable();
            // 已删除的路径可能没有对应值，避免输出空的 modified 分区。
            if fields.peek().is_none() {
                continue;
            }
            let appearance = section == CHAR_ROTATION;
            let target = node.child(section);
            for (mut segments, bytes) in fields {
                if appearance {
                    project_appearance_field(&mut segments);
                }
                target.insert(segments, bytes);
            }
        }
        node
    }

    fn deleted_entries(&mut self) -> DeltaNode {
        let mut missing = Vec::new();
        for mut removed in std::mem::take(&mut self.deleted) {
            let (part, segments) = removed.path.split_first().expect("deleted state path");
            let Some(&idx) = self.index.get(part) else {
                missing.push((2, removed));
                continue;
            };
            let Ok(root) = self.parts[idx].tree_ref() else {
                continue;
            };
            let mut parent = root.as_ref();
            let mut current = None;
            let mut depth = 1;
            for key in segments {
                depth += 1;
                current = parent.get(key);
                match current {
                    Some(Val::Obj(child)) => parent = child,
                    _ => break,
                }
            }
            match current {
                // 上层对象也被替换掉时，删除客户端仍可能保有的最外层缺失键。
                None => missing.push((depth, removed)),
                Some(Val::Obj(current)) => {
                    if let Some(old) = removed.object {
                        missing_children(&old, current, &mut removed.path, &mut missing);
                    }
                }
                Some(_) => {}
            }
        }
        let mut groups: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        for (depth, mut removed) in missing {
            if let [section, field] = &removed.path[..depth] {
                if section == CHAR_ROTATION
                    && (field == STORED_PRESET_RANDOM || field == CLIENT_PRESET_RANDOM)
                    && (self.contains(&[CHAR_ROTATION, STORED_PRESET_RANDOM])
                        || self.contains(&[CHAR_ROTATION, CLIENT_PRESET_RANDOM]))
                {
                    continue; // 另一个存档键仍会投影成同一客户端字段。
                }
            }
            project_appearance_path(&mut removed.path[..depth]);
            let (key, parent) = removed.path[..depth].split_last().expect("deleted field");
            if let Some((_, keys)) = groups.iter_mut().find(|(path, _)| path == parent) {
                if !keys.contains(key) {
                    keys.push(key.clone());
                }
            } else if groups
                .iter()
                .any(|(path, _)| path.starts_with(parent) || parent.starts_with(path))
            {
                // deleted 的同一节点只能是路径对象或键名数组。把冲突的删除留到下次增量，
                // 重新检查届时的终态；客户端合并 modified 后才执行删除。
                self.deleted.push(removed);
            } else {
                groups.push((parent.to_vec(), vec![key.clone()]));
            }
        }
        let mut deleted = DeltaNode::default();
        for (parent, keys) in groups {
            deleted.insert(
                parent,
                serde_json::to_vec(&keys).expect("string keys are JSON"),
            );
        }
        deleted
    }

    fn finish_delta(&mut self, out: &mut Vec<u8>, deleted: &DeltaNode) {
        out.extend_from_slice(b",\"deleted\":");
        deleted.encode(out);
        self.clear_modified();
    }

    fn clear_modified(&mut self) {
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
    }

    /// 全量响应已包含终态，也可以丢弃尚未发送的删除。持久化脏位留给快照。
    pub fn clear_dirty(&mut self) {
        self.clear_modified();
        self.deleted.clear();
    }
}

fn project_appearance_path(path: &mut [String]) {
    if let [section, rest @ ..] = path {
        if section == CHAR_ROTATION {
            project_appearance_field(rest);
        }
    }
}

fn project_appearance_field(path: &mut [String]) {
    if let [field] = path {
        if field == STORED_PRESET_RANDOM {
            CLIENT_PRESET_RANDOM.clone_into(field);
        }
    }
}

fn missing_children(
    old: &Obj,
    current: &Obj,
    path: &mut Vec<String>,
    missing: &mut Vec<(usize, DeletedValue)>,
) {
    for key in old.keys() {
        path.push(key.to_owned());
        match current.get(key) {
            None => {
                let object = match old.get(key) {
                    Some(Val::Obj(obj)) => Some(Arc::clone(obj)),
                    _ => None,
                };
                missing.push((
                    path.len(),
                    DeletedValue {
                        path: path.clone(),
                        object,
                    },
                ));
            }
            Some(Val::Obj(child)) => {
                if let Some(Val::Obj(previous)) = old.get(key) {
                    missing_children(previous, child, path, missing);
                }
            }
            Some(_) => {}
        }
        path.pop();
    }
}
