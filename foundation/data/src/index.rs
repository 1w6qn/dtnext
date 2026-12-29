mod format {
    //! DPI1 小端头部后依次存放记录偏移、键偏移和键字节池。两张偏移表各有 count 个 u32。

    use std::ops::Range;

    use anyhow::{bail, ensure, Context, Result};

    use crate::manifest::PackageIndex;

    const HEADER_LEN: usize = 32;
    const MAGIC: &[u8; 4] = b"DPI1";
    const VERSION: u16 = 1;
    const VERSION_FIELD: Range<usize> = 4..6;
    const KEY_KIND: usize = 6;
    const FLAGS: usize = 7;
    const SORTED_KEYS: u8 = 1;
    const COUNT: Range<usize> = 8..12;
    const KEY_BYTES: Range<usize> = 12..16;
    const FBO_BYTES: Range<usize> = 16..24;
    const OFFSET_BYTES: usize = size_of::<u32>();

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u8)]
    pub enum KeyKind {
        /// DPI1 沿用 u32 标识，实际键为有符号 32 位整数的十进制文本。
        U32 = 0,
        Utf8 = 1,
    }

    impl KeyKind {
        pub fn name(self) -> &'static str {
            match self {
                Self::U32 => "u32",
                Self::Utf8 => "utf8",
            }
        }

        fn validate(self, key: &[u8]) -> Result<()> {
            let text = std::str::from_utf8(key).context("invalid UTF-8 index key")?;
            if self == Self::U32 {
                text.parse::<i32>().context("invalid decimal index key")?;
            }
            Ok(())
        }
    }

    pub(super) struct Layout {
        pub(super) count: usize,
        pub(super) key_kind: KeyKind,
        fbo_bytes: u64,
        key_offsets_start: usize,
        key_pool_start: usize,
        len: usize,
    }

    impl Layout {
        fn new(count: u32, key_bytes: u32, key_kind: KeyKind, fbo_bytes: u64) -> Result<Self> {
            let table_bytes = u64::from(count) * OFFSET_BYTES as u64;
            let key_offsets_start = HEADER_LEN as u64 + table_bytes;
            let key_pool_start = key_offsets_start + table_bytes;
            let len = usize::try_from(key_pool_start + u64::from(key_bytes))
                .context("index exceeds addressable size")?;
            Ok(Self {
                count: count as usize,
                key_kind,
                fbo_bytes,
                key_offsets_start: key_offsets_start as usize,
                key_pool_start: key_pool_start as usize,
                len,
            })
        }

        pub(super) fn parse(
            bytes: &[u8],
            fbo_size: Option<usize>,
            registration: &PackageIndex,
        ) -> Result<Self> {
            ensure!(
                bytes.len() >= HEADER_LEN && bytes.starts_with(MAGIC),
                "bad index magic"
            );
            let version = u16::from_le_bytes(bytes[VERSION_FIELD].try_into().unwrap());
            ensure!(version == VERSION, "unsupported index version {version}");
            ensure!(
                bytes[FLAGS] == SORTED_KEYS,
                "unsupported index flags {}",
                bytes[FLAGS]
            );
            let key_kind = match bytes[KEY_KIND] {
                0 => KeyKind::U32,
                1 => KeyKind::Utf8,
                other => bail!("unknown index key kind {other}"),
            };
            let layout = Self::new(
                u32::from_le_bytes(bytes[COUNT].try_into().unwrap()),
                u32::from_le_bytes(bytes[KEY_BYTES].try_into().unwrap()),
                key_kind,
                u64::from_le_bytes(bytes[FBO_BYTES].try_into().unwrap()),
            )?;
            ensure!(
                bytes.len() == layout.len,
                "index size mismatch: need {}, got {}",
                layout.len,
                bytes.len()
            );
            if let Some(size) = fbo_size {
                ensure!(
                    layout.fbo_bytes == size as u64,
                    "index FBO size {} differs from actual {size}",
                    layout.fbo_bytes
                );
            }
            if let Some(kind) = &registration.key_kind {
                ensure!(
                    kind == key_kind.name(),
                    "registered index key kind {kind} differs from actual {}",
                    key_kind.name()
                );
            }
            if let Some(count) = registration.count {
                ensure!(
                    count == layout.count,
                    "registered index count {count} differs from actual {}",
                    layout.count
                );
            }
            layout.validate_entries(bytes)?;
            Ok(layout)
        }

        fn validate_entries(&self, bytes: &[u8]) -> Result<()> {
            let pool = &bytes[self.key_pool_start..];
            let mut start = self.key_offset(bytes, 0);
            ensure!(start == 0, "invalid index key pool start");
            let mut previous: &[u8] = &[];
            for i in 0..self.count {
                ensure!(
                    u64::from(self.record_offset(bytes, i)) < self.fbo_bytes,
                    "index record offset exceeds FBO at entry {i}"
                );
                let end = self.key_offset(bytes, i + 1);
                let key = pool
                    .get(start..end)
                    .context("invalid index key boundaries")?;
                self.key_kind.validate(key)?;
                ensure!(previous <= key, "index keys must be sorted at entry {i}");
                previous = key;
                start = end;
            }
            Ok(())
        }

        fn write_header(&self, bytes: &mut [u8]) {
            bytes[..MAGIC.len()].copy_from_slice(MAGIC);
            bytes[VERSION_FIELD].copy_from_slice(&VERSION.to_le_bytes());
            bytes[KEY_KIND] = self.key_kind as u8;
            bytes[FLAGS] = SORTED_KEYS;
            bytes[COUNT].copy_from_slice(&(self.count as u32).to_le_bytes());
            let key_bytes = (self.len - self.key_pool_start) as u32;
            bytes[KEY_BYTES].copy_from_slice(&key_bytes.to_le_bytes());
            bytes[FBO_BYTES].copy_from_slice(&self.fbo_bytes.to_le_bytes());
        }

        fn offset_field(start: usize, index: usize) -> Range<usize> {
            let start = start + index * OFFSET_BYTES;
            start..start + OFFSET_BYTES
        }

        pub(super) fn record_offset(&self, bytes: &[u8], index: usize) -> u32 {
            u32::from_le_bytes(
                bytes[Self::offset_field(HEADER_LEN, index)]
                    .try_into()
                    .unwrap(),
            )
        }

        fn key_offset(&self, bytes: &[u8], index: usize) -> usize {
            if index == self.count {
                return self.len - self.key_pool_start;
            }
            let field = Self::offset_field(self.key_offsets_start, index);
            u32::from_le_bytes(bytes[field].try_into().unwrap()) as usize
        }

        pub(super) fn key<'a>(&self, bytes: &'a [u8], index: usize) -> &'a [u8] {
            let pool = &bytes[self.key_pool_start..];
            &pool[self.key_offset(bytes, index)..self.key_offset(bytes, index + 1)]
        }
    }

    pub fn encode_index(
        entries: &[(Vec<u8>, u32)],
        key_kind: KeyKind,
        fbo_bytes: u64,
    ) -> Result<Vec<u8>> {
        let count = u32::try_from(entries.len()).context("index record count exceeds u32")?;
        let key_bytes = entries
            .iter()
            .try_fold(0u32, |total, (key, _)| {
                total.checked_add(u32::try_from(key.len()).ok()?)
            })
            .context("index key pool exceeds u32")?;
        let layout = Layout::new(count, key_bytes, key_kind, fbo_bytes)?;
        let mut bytes = vec![0; layout.len];
        layout.write_header(&mut bytes);
        let mut offset = 0usize;
        for (i, (key, record)) in entries.iter().enumerate() {
            bytes[Layout::offset_field(HEADER_LEN, i)].copy_from_slice(&record.to_le_bytes());
            bytes[Layout::offset_field(layout.key_offsets_start, i)]
                .copy_from_slice(&(offset as u32).to_le_bytes());
            let start = layout.key_pool_start + offset;
            bytes[start..start + key.len()].copy_from_slice(key);
            offset += key.len();
        }
        Ok(bytes)
    }

    pub fn validate_index_for_table(
        bytes: &[u8],
        fbo_size: Option<usize>,
        registration: &PackageIndex,
    ) -> Result<()> {
        Layout::parse(bytes, fbo_size, registration).map(|_| ())
    }
}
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
