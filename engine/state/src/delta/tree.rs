use crate::slots::write_key_json;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct DeltaNode {
    entries: Vec<(String, DeltaNode)>,
    // 索引只加速查找，编码始终按路径首次写入的顺序。
    index: Option<Box<HashMap<String, usize>>>,
    leaf: Option<Vec<u8>>,
}

impl DeltaNode {
    const INDEX_THRESHOLD: usize = 32;

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn insert(&mut self, segments: impl IntoIterator<Item = String>, value: Vec<u8>) {
        let mut node = self;
        for key in segments {
            node = node.child(key);
        }
        node.leaf = Some(value);
    }

    pub(super) fn child(&mut self, head: String) -> &mut Self {
        let found = match &self.index {
            Some(index) => index.get(&head).copied(),
            None => self.entries.iter().position(|(key, _)| *key == head),
        };

        let idx = found.unwrap_or_else(|| self.append(head));
        &mut self.entries[idx].1
    }

    fn append(&mut self, head: String) -> usize {
        let idx = self.entries.len();
        self.entries.push((head, DeltaNode::default()));
        if let Some(index) = &mut self.index {
            index.insert(self.entries[idx].0.clone(), idx);
        } else if self.entries.len() == Self::INDEX_THRESHOLD {
            let index = self
                .entries
                .iter()
                .enumerate()
                .map(|(i, (key, _))| (key.clone(), i))
                .collect();
            self.index = Some(Box::new(index));
        }
        idx
    }

    /// 只写条目（不带外层花括号与前导逗号），供手工续写已开头的 modified 对象。
    pub(super) fn encode_entries(&self, out: &mut Vec<u8>) {
        for (n, (key, node)) in self.entries.iter().enumerate() {
            if n > 0 {
                out.push(b',');
            }
            write_key_json(out, key);
            out.push(b':');
            match &node.leaf {
                Some(bytes) => out.extend_from_slice(bytes),
                None => node.encode(out),
            }
        }
    }

    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        self.encode_entries(out);
        out.push(b'}');
    }
}
