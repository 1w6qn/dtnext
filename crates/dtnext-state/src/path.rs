//! 按路径访问槽树；保持增量与落库脏位语义。

use std::sync::Arc;

use crate::slots::{Obj, Val};
use crate::{DeletedValue, Partition, PlayerState, Raw, EXT_PARTITION};
use anyhow::{anyhow, Result};
use serde_json::Value;

fn ensure_unowned_write(path: &[&str]) -> Result<()> {
    crate::economy::ensure_unowned_write(path)?;
    crate::dungeon::ensure_unowned_write(path)
}

/// 对象成员的只读视图。非对象成员保留键，各字段按缺失处理。
pub struct ObjectRow<'a>(&'a Val);

impl ObjectRow<'_> {
    pub fn member(&self, name: &str) -> Option<ObjectRow<'_>> {
        self.field(name).map(ObjectRow)
    }

    pub fn is_object(&self) -> bool {
        matches!(self.0, Val::Obj(_))
    }

    fn field(&self, name: &str) -> Option<&Val> {
        let Val::Obj(row) = self.0 else { return None };
        row.get(name)
    }

    pub fn get_i64(&self, name: &str) -> Option<i64> {
        self.field(name)?.as_i64()
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        self.field(name)?.as_f64()
    }

    pub fn get_str(&self, name: &str) -> Option<std::borrow::Cow<'_, str>> {
        self.field(name)?.string_value()
    }
}

impl PlayerState {
    /// 按存档顺序扫描子对象；需要修改状态时，先筛选键再按业务顺序写入。
    pub fn object_rows<'a>(
        &'a mut self,
        path: &[&str],
    ) -> Option<impl ExactSizeIterator<Item = (&'a Arc<str>, ObjectRow<'a>)> + 'a> {
        let (head, rest) = path.split_first()?;
        let tree = self.parts[*self.index.get(*head)?].tree_ref().ok()?;
        let rows = if rest.is_empty() {
            tree
        } else {
            let Val::Obj(rows) = tree.get_at(rest)? else { return None };
            rows.as_ref()
        };
        Some(rows.shared_entries().map(|(key, value)| (key, ObjectRow(value))))
    }

    /// 删除一条状态路径（不存在返回 false）；只标持久化脏位，不产生 delta（迁移用）。
    pub fn remove_value(&mut self, path: &[&str]) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.remove_value_inner(path, false)
    }

    /// 删除一条状态路径并把删除投影到下一次 delta 的 `deleted` 段。
    pub fn remove_value_with_delta(&mut self, path: &[&str]) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.remove_value_inner(path, true)
    }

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
        if part.has_reusable_content() && !part.tree_ref()?.contains_at(rest) {
            return Ok(false);
        }
        let Some(removed) = part.tree_mut()?.remove_at(rest) else {
            return Ok(false);
        };
        part.persist_dirty = true;
        if record_delta && part.key.name != EXT_PARTITION {
            let full: Vec<String> = path.iter().map(|segment| (*segment).to_string()).collect();
            if !self.deleted.iter().any(|deleted| deleted.path == full) {
                let object = match removed {
                    Val::Obj(obj) => Some(obj),
                    _ => None,
                };
                self.deleted.push(DeletedValue { path: full, object });
            }
        }
        self.full = None;
        self.version += 1;
        Ok(true)
    }

    /// 读一个路径的当前值（返回克隆的 Value；热路径请用 get_i64）。
    pub fn get(&mut self, path: &[&str]) -> Option<Value> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_ref().ok()?;
        if rest.is_empty() {
            return Some(tree.to_value());
        }
        tree.value_at(rest)
    }

    pub fn get_i64(&mut self, path: &[&str]) -> Option<i64> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        let tree = self.parts[idx].tree_ref().ok()?;
        tree.i64_at(rest)
    }

    /// 读一个路径上的字符串字段。
    pub fn get_str(&mut self, path: &[&str]) -> Option<String> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let value = self.parts[idx].tree_ref().ok()?.get_at(rest)?;
        Some(value.string_value()?.into_owned())
    }

    /// 按存档键序查找子对象的字符串字段。只读取指定列，首个返回 Some 的成员胜出。
    pub fn find_map_str_field<T>(
        &mut self,
        path: &[&str],
        field: &str,
        mut select: impl FnMut(&str, &str) -> Option<T>,
    ) -> Option<T> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let root = self.parts[idx].tree_ref().ok()?;
        let rows = if rest.is_empty() {
            root
        } else {
            let Val::Obj(rows) = root.get_at(rest)? else {
                return None;
            };
            rows
        };
        rows.entries().find_map(|(key, value)| {
            let Val::Obj(row) = value else { return None };
            let text = row.get(field)?.string_value()?;
            select(key, &text)
        })
    }

    /// 只看名册中是否出现指定干员或模板，不校验实例号与皮肤所有权。
    pub fn has_character_or_template(&mut self, char_id: &str) -> bool {
        let Some(&index) = self.index.get("troop") else { return false };
        let Ok(troop) = self.parts[index].tree_ref() else { return false };
        let Some(Val::Obj(chars)) = troop.get("chars") else { return false };
        chars.entries().any(|(_, value)| {
            let Val::Obj(row) = value else { return false };
            row.get("charId").and_then(Val::string_value).as_deref() == Some(char_id)
                || row.contains_at(&["tmpl", char_id])
        })
    }

    /// 读取对象中的成员数，不克隆对象、键名或内容。
    pub fn object_len(&mut self, path: &[&str]) -> Option<usize> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_ref().ok()?;
        if rest.is_empty() {
            return Some(tree.len());
        }
        let Val::Obj(object) = tree.get_at(rest)? else {
            return None;
        };
        Some(object.len())
    }

    /// 对象路径下的键名列表（返回排序后的键；避免为取键名克隆整棵子树）。
    pub fn object_keys(&mut self, path: &[&str]) -> Option<Vec<String>> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_ref().ok()?;
        let obj = if rest.is_empty() {
            tree
        } else {
            let mut cur = tree;
            for seg in rest {
                cur = match cur.get(seg)? {
                    Val::Obj(obj) => obj,
                    _ => return None,
                };
            }
            cur
        };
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

    /// 路径是否存在（只查键，不克隆值；热路径的存在性判断用）。
    pub fn contains(&mut self, path: &[&str]) -> bool {
        let Some((head, rest)) = path.split_first() else {
            return false;
        };
        let Some(&idx) = self.index.get(*head) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        let Ok(tree) = self.parts[idx].tree_ref() else {
            return false;
        };
        tree.contains_at(rest)
    }

    /// 读数组路径的元素个数（只扫描原始字节，不构造 Value；贸易站库存上限判断每 tick 用）。
    pub fn array_len(&mut self, path: &[&str]) -> Option<usize> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        self.parts[idx].tree_ref().ok()?.array_len_at(rest)
    }

    /// 读一个浮点字段（生产进度等 processPoint；整数同样可读）。
    ///
    /// 直接读槽树，不构造 serde_json::Value（AP/信赖结算每 tick 读数百次）。
    pub fn get_f64(&mut self, path: &[&str]) -> Option<f64> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        self.parts[idx].tree_ref().ok()?.f64_at(rest)
    }

    /// 设置路径值，返回是否真的发生了变化（同值写入不标脏）。
    pub fn set_value(&mut self, path: &[&str], value: Value) -> Result<bool> {
        ensure_unowned_write(path)?;
        if let [key] = path {
            return self.replace_partition(key, serde_json::to_vec(&value)?);
        }
        self.set_leaf(path, Val::from_json(&value))
    }

    /// 写一个浮点标量（不构造 serde_json::Value；浮点以 Val::Float 存储）。
    pub fn set_f64(&mut self, path: &[&str], value: f64) -> Result<bool> {
        ensure_unowned_write(path)?;
        self.set_leaf(path, Val::from_f64(value))
    }

    pub(crate) fn set_leaf(&mut self, path: &[&str], next: Val) -> Result<bool> {
        let (head, rest) = path
            .split_first()
            .ok_or_else(|| anyhow!("empty state path"))?;
        if rest.is_empty() {
            let mut bytes = Vec::new();
            next.encode(&mut bytes);
            return self.replace_partition(head, bytes);
        }
        let idx = self.ensure_partition(head)?;
        let part = &mut self.parts[idx];
        let unchanged = part.has_reusable_content()
            && part
                .tree_ref()?
                .get_at(rest)
                .is_some_and(|old| old.matches_write(&next));
        let changed = !unchanged && part.tree_mut()?.set_at(rest, next)?;
        if changed {
            self.mark_dirty(idx, rest);
        }
        Ok(changed)
    }

    pub(super) fn replace_partition(&mut self, key: &str, bytes: Vec<u8>) -> Result<bool> {
        let idx = self.ensure_partition(key)?;
        let part = &mut self.parts[idx];
        let unchanged = match &part.raw {
            Some(Raw::Shared(buffer, range)) => buffer[range.clone()] == bytes,
            Some(Raw::Owned(old)) => old.as_slice() == bytes,
            Some(Raw::Packed { json_len, .. }) if *json_len != bytes.len() => false,
            _ => part.encoded() == bytes,
        };
        if unchanged {
            return Ok(false);
        }
        part.tree = None;
        part.size_hint = bytes.len();
        part.raw = Some(Raw::Owned(Arc::new(bytes)));
        self.mark_dirty(idx, &[]);
        Ok(true)
    }

    pub fn set_i64(&mut self, path: &[&str], value: i64) -> Result<bool> {
        self.set_value(path, Value::from(value))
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
        self.full = None;
        Ok(idx)
    }
}
