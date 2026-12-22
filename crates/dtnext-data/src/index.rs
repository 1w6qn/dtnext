mod format {
    //! DPI1 小端头部后依次存放记录偏移、键偏移和键字节池。两张偏移表各有 count 个 u32。

    use std::ops::Range;

    use anyhow::{ensure, Context, Result};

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

    pub(super) struct Layout {
        pub(super) count: usize,
        pub(super) key_kind: u8,
        fbo_bytes: u64,
        key_offsets_start: usize,
        key_pool_start: usize,
        len: usize,
    }

    impl Layout {
        fn new(count: u32, key_bytes: u32, key_kind: u8, fbo_bytes: u64) -> Result<Self> {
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

        pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
            ensure!(
                bytes.len() >= HEADER_LEN && bytes.starts_with(MAGIC),
                "bad index magic"
            );
            let version = u16::from_le_bytes(bytes[VERSION_FIELD].try_into().unwrap());
            ensure!(version == VERSION, "unsupported index version {version}");
            let layout = Self::new(
                u32::from_le_bytes(bytes[COUNT].try_into().unwrap()),
                u32::from_le_bytes(bytes[KEY_BYTES].try_into().unwrap()),
                bytes[KEY_KIND],
                u64::from_le_bytes(bytes[FBO_BYTES].try_into().unwrap()),
            )?;
            ensure!(
                bytes.len() == layout.len,
                "index size mismatch: need {}, got {}",
                layout.len,
                bytes.len()
            );
            Ok(layout)
        }

        fn write_header(&self, bytes: &mut [u8]) {
            bytes[..MAGIC.len()].copy_from_slice(MAGIC);
            bytes[VERSION_FIELD].copy_from_slice(&VERSION.to_le_bytes());
            bytes[KEY_KIND] = self.key_kind;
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

        pub(super) fn key<'a>(&self, bytes: &'a [u8], index: usize) -> &'a [u8] {
            let offset = |index| {
                let field = Self::offset_field(self.key_offsets_start, index);
                u32::from_le_bytes(bytes[field].try_into().unwrap()) as usize
            };
            let pool = &bytes[self.key_pool_start..];
            let end = if index + 1 < self.count {
                offset(index + 1)
            } else {
                pool.len()
            };
            &pool[offset(index)..end]
        }
    }

    pub fn encode_index(
        keys: &[Vec<u8>],
        record_offsets: &[u32],
        key_kind: u8,
        fbo_bytes: u64,
    ) -> Result<Vec<u8>> {
        ensure!(
            keys.len() == record_offsets.len(),
            "index key and record counts differ"
        );
        let count = u32::try_from(keys.len()).context("index record count exceeds u32")?;
        let key_bytes = keys
            .iter()
            .try_fold(0u32, |total, key| {
                total.checked_add(u32::try_from(key.len()).ok()?)
            })
            .context("index key pool exceeds u32")?;
        let layout = Layout::new(count, key_bytes, key_kind, fbo_bytes)?;
        let mut bytes = vec![0; layout.len];
        layout.write_header(&mut bytes);
        let mut offset = 0usize;
        for (i, (key, record)) in keys.iter().zip(record_offsets).enumerate() {
            bytes[Layout::offset_field(HEADER_LEN, i)].copy_from_slice(&record.to_le_bytes());
            bytes[Layout::offset_field(layout.key_offsets_start, i)]
                .copy_from_slice(&(offset as u32).to_le_bytes());
            let start = layout.key_pool_start + offset;
            bytes[start..start + key.len()].copy_from_slice(key);
            offset += key.len();
        }
        Ok(bytes)
    }

    pub fn validate_index_for_table(bytes: &[u8], fbo_size: Option<usize>) -> Result<(usize, u8)> {
        let layout = Layout::parse(bytes)?;
        ensure!(
            matches!(layout.key_kind, 0 | 1),
            "unknown index key kind {}",
            layout.key_kind
        );
        if let Some(size) = fbo_size {
            ensure!(
                layout.fbo_bytes == size as u64,
                "index FBO size {} differs from actual {size}",
                layout.fbo_bytes
            );
        }
        let pool_len = bytes.len() - layout.key_pool_start;
        let mut previous_offset = 0;
        for i in 0..layout.count {
            let off = layout.record_offset(bytes, i);
            ensure!(
                u64::from(off) < layout.fbo_bytes,
                "index record offset exceeds FBO"
            );
            let field = Layout::offset_field(layout.key_offsets_start, i);
            let offset = u32::from_le_bytes(bytes[field].try_into().unwrap()) as usize;
            ensure!(
                offset <= pool_len && offset >= previous_offset && (i != 0 || offset == 0),
                "invalid index key boundaries"
            );
            previous_offset = offset;
        }
        ensure!(
            (1..layout.count).all(|i| layout.key(bytes, i - 1) <= layout.key(bytes, i)),
            "index keys must be sorted"
        );
        Ok((layout.count, layout.key_kind))
    }
}
use format::Layout;
pub use format::{encode_index, validate_index_for_table};

use std::path::Path;

use anyhow::{Context, Result};
use memmap2::Mmap;

pub struct Index {
    data: Mmap,
    layout: Layout,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let file =
            std::fs::File::open(path).with_context(|| format!("open index {}", path.display()))?;
        let data = unsafe { Mmap::map(&file) }
            .with_context(|| format!("mmap index {}", path.display()))?;
        let layout = Layout::parse(&data)?;
        Ok(Self { data, layout })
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
