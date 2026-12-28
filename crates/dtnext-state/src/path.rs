use std::sync::Arc;

use crate::slots::{Obj, Val};
use crate::{DeletedValue, Partition, PendingModification, PlayerState, Raw, Replacement, EXT_PARTITION};
use anyhow::{anyhow, Result};
use serde_json::Value;

fn ensure_unowned_write(path: &[&str]) -> Result<()> {
    crate::economy::ensure_unowned_write(path)?;
    crate::dungeon::ensure_unowned_write(path)
}

/// 跨分区查询或写入时保留读取时的对象，后续写入沿用槽树的写时复制。
pub struct ObjectSnapshot(Arc<Obj>);

impl Default for ObjectSnapshot {
    fn default() -> Self {
        Self(Arc::new(Obj::empty()))
    }
}

impl ObjectSnapshot {
    pub fn get(&self, key: &str) -> Option<ObjectRow<'_>> {
        self.0.get(key).map(ObjectRow)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, ObjectRow<'_>)> {
        self.0.entries().map(|(key, value)| (key, ObjectRow(value)))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 对象成员的只读视图。非对象成员保留键，各字段按缺失处理。
#[derive(Clone, Copy)]
pub struct ObjectRow<'a>(pub(super) &'a Val);

impl<'a> ObjectRow<'a> {
    pub fn to_value(&self) -> Value {
        self.0.to_value()
    }

    pub fn member(&self, name: &str) -> Option<ObjectRow<'a>> {
        self.field(name).map(ObjectRow)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&'a str, ObjectRow<'a>)> + 'a {
        self.0.as_object().into_iter()
            .flat_map(|row| row.entries())
            .map(|(key, value)| (key, ObjectRow(value)))
    }

    pub fn as_str(&self) -> Option<std::borrow::Cow<'a, str>> {
        self.0.string_value()
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.0 {
            Val::Raw(bytes) if bytes.as_ref() == b"true" => Some(true),
            Val::Raw(bytes) if bytes.as_ref() == b"false" => Some(false),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self.0, Val::Raw(bytes) if bytes.as_ref() == b"null")
    }

    pub fn is_array(&self) -> bool {
        matches!(self.0, Val::Raw(bytes) if bytes.first() == Some(&b'['))
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.0.as_i64()
    }

    pub fn is_object(&self) -> bool {
        matches!(self.0, Val::Obj(_))
    }

    pub fn field_count(&self) -> Option<usize> {
        Some(self.0.as_object()?.len())
    }

    /// 整对象写入会比较编码顺序，跳过写入前也要排除额外字段或不同键序。
    pub fn has_ordered_fields(&self, fields: &[&str]) -> bool {
        let Val::Obj(row) = self.0 else { return false };
        row.len() == fields.len() && row.entries().map(|(key, _)| key).eq(fields.iter().copied())
    }

    /// 仅展开选中的字段，其余成员保留在槽树中。
    pub fn get_value(&self, name: &str) -> Option<Value> {
        self.field(name).map(Val::to_value)
    }

    fn field(&self, name: &str) -> Option<&'a Val> {
        self.0.as_object()?.get(name)
    }

    /// 借用数组的 JSON 字节，供调用方按所需字段解码。
    pub fn array_json(&self, name: &str) -> Option<&[u8]> {
        match self.field(name)? {
            Val::Raw(bytes) if bytes.first() == Some(&b'[') => Some(bytes),
            _ => None,
        }
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        self.member(name)?.as_bool()
    }

    pub fn get_i64(&self, name: &str) -> Option<i64> {
        self.field(name)?.as_i64()
    }

    pub fn get_i64_or_zero(&self, name: &str) -> i64 {
        self.get_i64(name).unwrap_or_default()
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        self.field(name)?.as_f64()
    }

    /// 数值缺失与存档中存在非数值的字段含义不同。
    pub fn try_f64(&self, name: &str) -> Result<Option<f64>> {
        self.0.as_object().map_or(Ok(None), |row| row.leaf_f64(name))
    }

    pub fn get_str(&self, name: &str) -> Option<std::borrow::Cow<'a, str>> {
        self.field(name)?.string_value()
    }
}

impl PlayerState {
    fn partition_tree(&mut self, key: &str) -> Option<&Arc<Obj>> {
        self.parts[*self.index.get(key)?].tree_ref().ok()
    }

    pub(super) fn slot_at(&mut self, path: &[&str]) -> Option<&Val> {
        match path {
            [head, _, ..] => self.partition_tree(head)?.get_at(&path[1..]),
            _ => None,
        }
    }

    fn object_at(&mut self, path: &[&str]) -> Option<&Arc<Obj>> {
        match path {
            [head] => Some(self.partition_tree(head)?),
            _ => Some(self.slot_at(path)?.as_object()?),
        }
    }

    pub fn object_snapshot(&mut self, path: &[&str]) -> Option<ObjectSnapshot> {
        self.object_at(path).map(|object| ObjectSnapshot(Arc::clone(object)))
    }

    /// 借用分区内的单个成员。非对象仍视为存在，字段读取返回 None。
    pub fn object_row(&mut self, path: &[&str]) -> Option<ObjectRow<'_>> {
        self.slot_at(path).map(ObjectRow)
    }

    /// 按存档顺序扫描子对象；需要修改状态时，先筛选键再按业务顺序写入。
    pub fn object_rows<'a>(
        &'a mut self,
        path: &[&str],
    ) -> Option<impl ExactSizeIterator<Item = (&'a Arc<str>, ObjectRow<'a>)> + 'a> {
        let rows = self.object_at(path)?;
        Some(rows.shared_entries().map(|(key, value)| (key, ObjectRow(value))))
    }

    #[track_caller]
    pub fn remove_value(&mut self, path: &[&str]) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.remove_value_inner(path, false)
    }

    /// 删除一条状态路径并把删除投影到下一次 delta 的 `deleted` 段。
    #[track_caller]
    pub fn remove_value_with_delta(&mut self, path: &[&str]) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.remove_value_inner(path, true)
    }

    #[track_caller]
    pub(crate) fn remove_value_inner(&mut self, path: &[&str], record_delta: bool) -> Result<bool> {
        let Some((head, rest)) = path.split_first() else {
            return Err(anyhow!("empty state path"));
        };
        let Some(&idx) = self.index.get(*head) else {
            return Ok(false);
        };
        if rest.is_empty() {
            return Ok(false);
        }
        let part = &mut self.parts[idx];
        if part.has_reusable_content() && part.tree_ref()?.get_at(rest).is_none() {
            return Ok(false);
        }
        let Some(removed) = part.tree_mut()?.remove_at(rest) else {
            return Ok(false);
        };
        let public = self.record_write(idx).is_some();
        if record_delta && public {
            let full: Vec<String> = path.iter().map(|segment| (*segment).to_string()).collect();
            if !self.deleted.iter().any(|deleted| deleted.path == full) {
                let object = match removed {
                    Val::Obj(obj) => Some(obj),
                    _ => None,
                };
                self.deleted.push(DeletedValue { path: full, object });
            }
        }
        Ok(true)
    }

    pub fn get(&mut self, path: &[&str]) -> Option<Value> {
        match path {
            [head] => Some(self.partition_tree(head)?.to_value()),
            _ => self.slot_at(path).map(Val::to_value),
        }
    }

    pub fn get_i64(&mut self, path: &[&str]) -> Option<i64> {
        self.slot_at(path)?.as_i64()
    }

    pub fn get_i64_or_zero(&mut self, path: &[&str]) -> i64 {
        self.get_i64(path).unwrap_or_default()
    }

    pub fn get_str(&mut self, path: &[&str]) -> Option<String> {
        self.slot_at(path)?.string_value().map(|text| text.into_owned())
    }

    /// 按存档键序查找子对象的字符串字段。只读取指定列，首个返回 Some 的成员胜出。
    pub fn find_map_str_field<T>(
        &mut self,
        path: &[&str],
        field: &str,
        mut select: impl FnMut(&str, &str) -> Option<T>,
    ) -> Option<T> {
        let rows = self.object_at(path)?;
        rows.entries().find_map(|(key, value)| {
            let text = value.as_object()?.get(field)?.string_value()?;
            select(key, &text)
        })
    }

    pub fn owns_skin(&mut self, id: &str) -> bool {
        self.object_row(&["skin", "characterSkins", id]).is_some_and(|value| {
            value.as_bool() == Some(true) || value.as_i64().is_some_and(|n| n > 0)
        })
    }

    pub fn furniture_count(&mut self, id: &str) -> i64 {
        self.get_i64_or_zero(&["building", "furniture", id, "count"]).max(0)
    }

    pub fn character_key(&mut self, char_id: &str) -> Option<String> {
        self.object_rows(&["troop", "chars"])?
            .filter(|(_, row)| row.get_str("charId").as_deref() == Some(char_id))
            .map(|(inst, _)| inst.as_ref())
            .min()
            .map(str::to_owned)
    }

    pub fn owns_character(&mut self, char_id: &str) -> bool {
        self.find_map_str_field(&["troop", "chars"], "charId", |_, id| {
            (id == char_id).then_some(())
        }).is_some()
    }

    /// 只看名册中是否出现指定干员或模板，不校验实例号与皮肤所有权。
    pub fn has_character_or_template(&mut self, char_id: &str) -> bool {
        let Some(chars) = self.object_at(&["troop", "chars"]) else { return false };
        chars.entries().any(|(_, value)| {
            let Val::Obj(row) = value else { return false };
            row.get("charId").and_then(Val::string_value).as_deref() == Some(char_id)
                || row.get_at(&["tmpl", char_id]).is_some()
        })
    }

    pub fn object_len(&mut self, path: &[&str]) -> Option<usize> {
        Some(self.object_at(path)?.len())
    }

    /// 对象路径下的键名列表（返回排序后的键；避免为取键名克隆整棵子树）。
    pub fn object_keys(&mut self, path: &[&str]) -> Option<Vec<String>> {
        let obj = self.object_at(path)?;
        let mut keys: Vec<String> = obj.keys().map(str::to_string).collect();
        keys.sort();
        Some(keys)
    }

    /// 把指定分区的完整 JSON 字节追加到 out（未改时直拷原始/共享字节）；
    /// 返回分区是否存在。用于恒下发整分区的端点（building/sync），省掉中间 String。
    pub fn append_partition_json(&self, key: &str, out: &mut Vec<u8>) -> bool {
        let Some(&idx) = self.index.get(key) else {
            return false;
        };
        self.parts[idx].write_into(out);
        true
    }

    pub fn contains(&mut self, path: &[&str]) -> bool {
        match path {
            [head] => self.index.contains_key(*head),
            _ => self.slot_at(path).is_some(),
        }
    }

    pub fn array_len(&mut self, path: &[&str]) -> Option<usize> {
        self.slot_at(path)?.array_len()
    }

    pub fn get_f64(&mut self, path: &[&str]) -> Option<f64> {
        self.slot_at(path)?.as_f64()
    }

    /// 保留显式 null，例如尚未选择的活动选项。
    #[track_caller]
    pub fn set_if_missing(&mut self, path: &[&str], default: impl FnOnce() -> Value) -> Result<()> {
        if !self.contains(path) {
            self.set_value(path, default())?;
        }
        Ok(())
    }

    /// 只在缺失或显式 null 时补值，避免为已有对象构造完整 JSON。
    #[track_caller]
    pub fn set_if_missing_or_null(
        &mut self,
        path: &[&str],
        default: impl FnOnce() -> Value,
    ) -> Result<()> {
        let missing = match path {
            [key] => self.partition_tree(key).is_none(),
            _ => self.object_row(path).is_none_or(|value| value.is_null()),
        };
        if missing {
            self.set_value(path, default())?;
        }
        Ok(())
    }

    #[track_caller]
    pub fn set_value(&mut self, path: &[&str], value: impl std::borrow::Borrow<Value>) -> Result<bool> {
        ensure_unowned_write(path)?;
        let value = value.borrow();
        if let [key] = path {
            return self.replace_partition(key, serde_json::to_vec(value)?, Replacement::Online);
        }
        self.set_leaf(path, Val::from_json(value)?)
    }

    /// 只改子字段，客户端仍按父对象整体接收增量。
    #[track_caller]
    pub fn set_value_with_delta_root(
        &mut self,
        delta_root: &[&str],
        relative_path: &[&str],
        value: impl std::borrow::Borrow<Value>,
    ) -> Result<bool> {
        anyhow::ensure!(!delta_root.is_empty(), "empty delta root");
        let path = [delta_root, relative_path].concat();
        ensure_unowned_write(&path)?;
        self.set_leaf_with_delta_root(&path, Val::from_json(value.borrow())?, delta_root)
    }

    #[track_caller]
    pub fn set_f64(&mut self, path: &[&str], value: f64) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.set_leaf(path, Val::from_f64(value)?)
    }

    #[track_caller]
    pub(crate) fn set_leaf(&mut self, path: &[&str], next: Val) -> Result<bool> {
        self.set_leaf_with_delta_root(path, next, path)
    }

    #[track_caller]
    fn set_leaf_with_delta_root(&mut self, path: &[&str], next: Val, delta_root: &[&str]) -> Result<bool> {
        let (head, rest) = path
            .split_first()
            .ok_or_else(|| anyhow!("empty state path"))?;
        let Some((&key, parents)) = rest.split_last() else {
            let mut bytes = Vec::new();
            next.encode(&mut bytes);
            return self.replace_partition(head, bytes, Replacement::Online);
        };
        let idx = self.ensure_partition(head)?;
        let part = &mut self.parts[idx];
        // 先比较再取得写权限，同值写入不分离共享树，也不让压缩缓存失效。
        if let Some(old) = part.tree_ref()?.get_at(rest) {
            if old.matches_write(&next) {
                return Ok(false);
            }
            if *head != EXT_PARTITION {
                if let Val::Obj(before) = old {
                    let path = path.iter().map(|s| (*s).to_owned()).collect();
                    match &next {
                        Val::Obj(after) => before.collect_deletions(after, path, &mut self.deleted),
                        _ => self.deleted.push(DeletedValue { path, object: Some(Arc::clone(before)) }),
                    }
                }
            }
        }
        part.tree_mut()?.set_at(parents, key, next)?;
        if let Some(modified) = self.record_write(idx) {
            if delta_root.len() == 1 {
                *modified = PendingModification::Whole;
            } else {
                modified.extend(std::iter::once_with(|| delta_root[1..].iter().map(|s| (*s).to_owned()).collect()));
            }
        }
        Ok(true)
    }

    #[track_caller]
    pub(super) fn replace_partition(&mut self, key: &str, bytes: Vec<u8>, mode: Replacement) -> Result<bool> {
        let previous_len = self.parts.len();
        let idx = self.ensure_partition(key)?;
        let part = &mut self.parts[idx];
        // 新槽的空对象只是占位，不能把从缺席到 {} 的写入或 WAL 重放判为同值。
        let unchanged = idx < previous_len && match &part.raw {
            Some(Raw::Packed { json_len, .. }) if *json_len != bytes.len() => false,
            _ => part.encoded_view().as_ref() == bytes,
        };
        if unchanged {
            return Ok(false);
        }
        if idx < previous_len && key != EXT_PARTITION && matches!(mode, Replacement::Online) {
            part.collect_deletions(&bytes, &mut self.deleted)?;
        }
        part.tree = None;
        part.size_hint = bytes.len();
        part.raw = Some(Raw::Owned(Arc::new(bytes)));
        if let Some(modified) = self.record_write(idx) {
            *modified = PendingModification::Whole;
        }
        Ok(true)
    }

    #[track_caller]
    pub fn set_i64(&mut self, path: &[&str], value: i64) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.set_leaf(path, Val::Int(value))
    }

    fn ensure_partition(&mut self, key: &str) -> Result<usize> {
        if let Some(&idx) = self.index.get(key) {
            return Ok(idx);
        }
        let idx = self.parts.len();
        Arc::make_mut(&mut self.index).insert(key.to_string(), idx);
        let mut part = Partition::new(key.to_string(), None);
        part.tree = Some(Arc::new(Obj::empty()));
        self.parts.push(part);
        Ok(idx)
    }
}
