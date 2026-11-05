//! 索引文件读取（格式见 docs/data/04-assets.md §4.3）。

use std::path::Path;

use anyhow::{bail, Context, Result};
use memmap2::Mmap;

enum Data {
    MMmap(Mmap),
    Owned(Vec<u8>),
}

impl AsRef<[u8]> for Data {
    fn as_ref(&self) -> &[u8] {
        match self {
            Data::MMmap(m) => m.as_ref(),
            Data::Owned(v) => v.as_slice(),
        }
    }
}

pub struct Index {
    data: Data,
    count: usize,
    key_kind: u8,
    key_pool_start: usize,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)
            .with_context(|| format!("open index {}", path.display()))?;
        let mmap = unsafe { Mmap::map(&file) }
            .with_context(|| format!("mmap index {}", path.display()))?;
        Self::parse(Data::MMmap(mmap))
    }

    /// 测试/内存场景：从字节解析。
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::parse(Data::Owned(bytes))
    }

    fn parse(data: Data) -> Result<Self> {
        let bytes = data.as_ref();
        if bytes.len() < 32 || &bytes[0..4] != b"DPI1" {
            bail!("bad index magic");
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != 1 {
            bail!("unsupported index version {version}");
        }
        let key_kind = bytes[6];
        let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let key_bytes = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let need = 32 + count * 8 + key_bytes;
        if need != bytes.len() {
            bail!("index size mismatch: need {need}, got {}", bytes.len());
        }
        let key_pool_start = bytes.len() - key_bytes;
        Ok(Index {
            data,
            count,
            key_kind,
            key_pool_start,
        })
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn key_kind(&self) -> u8 {
        self.key_kind
    }

    fn bytes(&self) -> &[u8] {
        self.data.as_ref()
    }

    fn record_offset(&self, i: usize) -> u32 {
        let b = self.bytes();
        let start = 32 + i * 4;
        u32::from_le_bytes(b[start..start + 4].try_into().unwrap())
    }

    fn key_offset(&self, i: usize) -> usize {
        let b = self.bytes();
        let start = 32 + self.count * 4 + i * 4;
        u32::from_le_bytes(b[start..start + 4].try_into().unwrap()) as usize
    }

    fn key(&self, i: usize) -> &[u8] {
        let b = self.bytes();
        let start = self.key_pool_start + self.key_offset(i);
        let end = if i + 1 < self.count {
            self.key_pool_start + self.key_offset(i + 1)
        } else {
            b.len()
        };
        &b[start..end]
    }

    /// 按索引顺序遍历 (主键字节, 记录在 FBO 内的绝对偏移)。
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], u32)> + '_ {
        (0..self.count).map(move |i| (self.key(i), self.record_offset(i)))
    }

    /// 二分查找主键，返回记录在 FBO 内的绝对偏移。键按字节序排序（u32 键存十进制文本）。
    pub fn find(&self, key: &[u8]) -> Option<u32> {
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.key(mid).cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(self.record_offset(mid)),
            }
        }
        None
    }
}

