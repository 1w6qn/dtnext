//! 玩家的公开投影与持久化快照分别编码。

use crate::slots::write_key_json;
use crate::{EXT_PARTITION, Partition, PlayerState};

pub(super) const CHAR_ROTATION: &str = "charRotation";
pub(super) const STORED_PRESET_RANDOM: &str = "presetRandomized";
pub(super) const CLIENT_PRESET_RANDOM: &str = "presetRandom";

impl Partition {
    // Only the native appearance contract differs from the saved JSON.
    fn write_client_into(&mut self, out: &mut Vec<u8>) {
        if self.key.name == CHAR_ROTATION {
            if let Ok(tree) = self.tree_ref() {
                if tree.get(STORED_PRESET_RANDOM).is_some() {
                    out.push(b'{');
                    let mut first = true;
                    for (key, value) in tree.entries() {
                        if key == CLIENT_PRESET_RANDOM {
                            continue; // if both are present, the live local setting wins
                        }
                        if !first {
                            out.push(b',');
                        }
                        first = false;
                        if key == STORED_PRESET_RANDOM {
                            out.extend_from_slice(br#""presetRandom""#);
                        } else {
                            write_key_json(out, key);
                        }
                        out.push(b':');
                        value.encode(out);
                    }
                    out.push(b'}');
                    return;
                }
            }
        }
        self.write_into(out);
    }

    // Older saves can omit the native PlayerMainlineRecord dictionary.
    // Project it on full sync without adding any claim markers to the save.
    fn write_mainline_sync_into(&self, out: &mut Vec<u8>) {
        let mut view = self.clone();
        if let Ok(tree) = view.tree_ref() {
            let needs_record = match tree.get("record") {
                None => true,
                Some(crate::slots::Val::Raw(value)) => value.as_ref() == b"null",
                _ => false,
            };
            if needs_record {
                out.extend_from_slice(br#"{"record":{}"#);
                for (key, value) in tree.entries() {
                    if key == "record" {
                        continue;
                    }
                    out.push(b',');
                    write_key_json(out, key);
                    out.push(b':');
                    value.encode(out);
                }
                out.push(b'}');
                return;
            }
        }
        self.write_into(out);
    }

    pub(super) fn client_encoded(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size_hint);
        self.write_client_into(&mut out);
        out
    }
}

impl PlayerState {
    /// 完整 user 对象的预估字节数，不物化缓存。
    pub fn user_size_hint(&self) -> usize {
        2 + self.parts.iter()
            .filter(|part| part.key.name != EXT_PARTITION)
            .map(|part| part.key.json.len() + 2 + part.size_hint)
            .sum::<usize>()
    }

    /// 把公开分区直接写入调用者的响应缓冲，不额外持有一份完整 user。
    pub fn write_user_into(&mut self, out: &mut Vec<u8>) {
        self.write_user_projection_into(out, false);
    }

    /// Client-only user projection; does not change save imports, storage, or full save cache.
    pub fn write_client_user_into(&mut self, out: &mut Vec<u8>) {
        self.write_user_projection_into(out, true);
    }

    fn write_user_projection_into(&mut self, out: &mut Vec<u8>, client: bool) {
        if !client {
            if let Some(full) = self.full.take() {
                out.extend_from_slice(&full);
                return;
            }
        }
        out.push(b'{');
        let mut first = true;
        for part in &mut self.parts {
            if part.key.name == EXT_PARTITION {
                continue;
            }
            if !first {
                out.push(b',');
            }
            first = false;
            out.extend_from_slice(&part.key.json);
            out.push(b':');
            if client && part.key.name == CHAR_ROTATION {
                part.write_client_into(out);
            } else if client && part.key.name == "mainline" {
                part.write_mainline_sync_into(out);
            } else {
                part.write_into(out);
            }
        }
        out.push(b'}');
    }

    /// 全量 user 对象字节（拼接一次，之后复用缓存）。
    pub fn user_bytes(&mut self) -> &[u8] {
        if self.full.is_none() {
            let mut out = Vec::with_capacity(self.user_size_hint());
            self.write_user_into(&mut out);
            self.full = Some(out);
        }
        self.full.as_deref().unwrap_or(b"{}")
    }

    pub fn user_json(&mut self) -> String {
        String::from_utf8_lossy(self.user_bytes()).into_owned()
    }

    /// 导出完整 user 对象字节（多玩家种子/快照用）；顺带刷新全量缓存。
    pub fn to_bytes(&mut self) -> Vec<u8> {
        self.user_bytes().to_vec()
    }

    /// 仍以原始/共享字节保存的分区数（诊断与内存预算用）。
    pub fn raw_partitions(&self) -> usize {
        self.parts.iter().filter(|part| part.raw.is_some()).count()
    }

    /// 已解析成类型化槽树的分区数。
    pub fn parsed_partitions(&self) -> usize {
        self.parts.iter().filter(|part| part.tree.is_some()).count()
    }

    pub fn dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|part| part.dirty)
            .map(|part| part.key.name.as_str())
            .collect()
    }

    /// 编码快照候选。分片在数据库提交后单独确认，失败可用同一份状态重试。
    pub fn snapshot_partitions(&self, full: bool) -> Vec<(String, Vec<u8>)> {
        self.parts
            .iter()
            .filter(|part| full || part.persist_dirty)
            .map(|part| (part.key.name.clone(), part.encoded()))
            .collect()
    }

    pub fn acknowledge_snapshot(&mut self) {
        for part in &mut self.parts {
            part.persist_dirty = false;
        }
    }

    /// 仍有未落库分区的分区名（诊断/日志用）。
    pub fn persist_dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|part| part.persist_dirty)
            .map(|part| part.key.name.as_str())
            .collect()
    }

    /// 全量内部字节（含仅服务端字段；落库/迁移用，不发客户端）。
    pub fn storage_bytes(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.push(b'{');
        for (n, part) in self.parts.iter().enumerate() {
            if n > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&part.key.json);
            out.push(b':');
            part.write_into(&mut out);
        }
        out.push(b'}');
        out
    }
}
