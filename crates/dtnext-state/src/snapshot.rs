use crate::slots::write_key_json;
use crate::{EXT_PARTITION, Partition, PlayerState};

pub(super) const CHAR_ROTATION: &str = "charRotation";
pub(super) const STORED_PRESET_RANDOM: &str = "presetRandomized";
pub(super) const CLIENT_PRESET_RANDOM: &str = "presetRandom";

impl Partition {
    fn write_client_into(&mut self, out: &mut Vec<u8>) {
        if self.key.name != CHAR_ROTATION {
            return self.write_into(out);
        }
        let Ok(tree) = self.tree_ref() else {
            return self.write_into(out);
        };
        if tree.get(STORED_PRESET_RANDOM).is_none() {
            return self.write_into(out);
        }

        // 存档同时含有新旧键时，以本地设置为准，客户端只接收一次 presetRandom。
        let entries = tree.entries().filter(|(key, _)| *key != CLIENT_PRESET_RANDOM);
        out.push(b'{');
        for (index, (key, value)) in entries.enumerate() {
            if index > 0 {
                out.push(b',');
            }
            let client_key = if key == STORED_PRESET_RANDOM { CLIENT_PRESET_RANDOM } else { key };
            write_key_json(out, client_key);
            out.push(b':');
            value.encode(out);
        }
        out.push(b'}');
    }

    // 旧档可能缺少 PlayerMainlineRecord，只在全量同步时补空字典，不能写入领奖标记。
    fn write_mainline_sync_into(&self, out: &mut Vec<u8>) {
        let mut view = self.clone();
        let Ok(tree) = view.tree_ref() else {
            return self.write_into(out);
        };
        match tree.get("record") {
            None => {}
            Some(crate::slots::Val::Raw(value)) if value.as_ref() == b"null" => {}
            Some(_) => return self.write_into(out),
        }

        out.extend_from_slice(br#"{"record":{}"#);
        for (key, value) in tree.entries() {
            if key != "record" {
                out.push(b',');
                write_key_json(out, key);
                out.push(b':');
                value.encode(out);
            }
        }
        out.push(b'}');
    }

    pub(super) fn client_encoded(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size_hint);
        self.write_client_into(&mut out);
        out
    }
}

impl PlayerState {
    pub fn user_size_hint(&self) -> usize {
        2 + self.parts.iter()
            .filter(|part| part.key.name != EXT_PARTITION)
            .map(|part| part.key.json.len() + 2 + part.size_hint)
            .sum::<usize>()
    }

    pub fn write_user_into(&mut self, out: &mut Vec<u8>) {
        if let Some(full) = self.cached_user_bytes.take() {
            out.extend_from_slice(&full);
            return;
        }
        self.write_public_partitions(out, |part, out| part.write_into(out));
    }

    pub fn write_client_user_into(&mut self, out: &mut Vec<u8>) {
        self.write_public_partitions(out, |part, out| {
            if part.key.name == "mainline" {
                part.write_mainline_sync_into(out);
            } else {
                part.write_client_into(out);
            }
        });
    }

    fn write_public_partitions(
        &mut self,
        out: &mut Vec<u8>,
        encode: impl Fn(&mut Partition, &mut Vec<u8>),
    ) {
        out.push(b'{');
        let public = self.parts.iter_mut().filter(|part| part.key.name != EXT_PARTITION);
        for (index, part) in public.enumerate() {
            if index > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&part.key.json);
            out.push(b':');
            encode(part, out);
        }
        out.push(b'}');
    }

    pub fn user_bytes(&mut self) -> &[u8] {
        if self.cached_user_bytes.is_none() {
            let mut out = Vec::with_capacity(self.user_size_hint());
            self.write_user_into(&mut out);
            self.cached_user_bytes = Some(out);
        }
        self.cached_user_bytes.as_deref().expect("cached public partitions")
    }

    pub fn user_json(&mut self) -> String {
        String::from_utf8_lossy(self.user_bytes()).into_owned()
    }

    pub fn to_bytes(&mut self) -> Vec<u8> {
        self.user_bytes().to_vec()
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

    pub fn persist_dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|part| part.persist_dirty)
            .map(|part| part.key.name.as_str())
            .collect()
    }

    /// 包含仅服务端字段，不发往客户端。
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
