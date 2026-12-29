mod format;

use format::Layout;
pub use format::{encode_index, validate_index_for_table, KeyKind};

use std::path::Path;

use anyhow::{Context, Result};
use memmap2::Mmap;

use crate::manifest::PackageIndex;

use crate::schema::FieldSpec;

pub struct Pair<'a> {
    pub key_kind: KeyKind,
    pub key_slot: usize,
    pub value: &'a FieldSpec,
}

impl<'a> Pair<'a> {
    pub fn from_fields(ty: &str, fields: &'a [FieldSpec]) -> Result<Option<Self>> {
        let field = |name: &str| {
            fields
                .iter()
                .find(|f| f.name == name)
                .with_context(|| format!("{ty} has no {name}"))
        };
        let key = field("Key")?;
        let key_kind = match key.ty.as_str() {
            "string" => KeyKind::Utf8,
            "int" | "enum" => KeyKind::U32,
            _ => return Ok(None),
        };
        Ok(Some(Self {
            key_kind,
            key_slot: key.slot,
            value: field("Value")?,
        }))
    }
}

pub struct Index {
    data: Mmap,
    layout: Layout,
}

impl Index {
    pub fn open(path: &Path, fbo_size: usize, registration: &PackageIndex) -> Result<Self> {
        let file =
            std::fs::File::open(path).with_context(|| format!("open index {}", path.display()))?;
        let data = unsafe { Mmap::map(&file) }
            .with_context(|| format!("mmap index {}", path.display()))?;
        let layout = Layout::parse(&data, Some(fbo_size), registration)?;
        Ok(Self { data, layout })
    }

    pub fn key_kind(&self) -> KeyKind {
        self.layout.key_kind
    }

    pub fn len(&self) -> usize {
        self.layout.count
    }

    pub fn is_empty(&self) -> bool {
        self.layout.count == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[u8], u32)> + '_ {
        let bytes = &self.data;
        (0..self.len()).map(move |i| {
            (
                self.layout.key(bytes, i),
                self.layout.record_offset(bytes, i),
            )
        })
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        self.iter().map(|(key, offset)| {
            (
                std::str::from_utf8(key).expect("validated DPI1 key"),
                offset,
            )
        })
    }

    pub fn find(&self, key: &[u8]) -> Option<u32> {
        let bytes = &self.data;
        let mut lo = 0usize;
        let mut hi = self.layout.count;
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.layout.key(bytes, mid).cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(self.layout.record_offset(bytes, mid)),
            }
        }
        None
    }
}
