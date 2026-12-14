//! 内容包 DPI1 索引的读取、编码与离线校验。

mod format;
use format::Layout;
pub use format::{encode_index, validate_index_for_table};

use std::path::Path;

use anyhow::{Context, Result};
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
    layout: Layout,
}

impl Index {
    pub fn open(path: &Path) -> Result<Self> {
        let file =
            std::fs::File::open(path).with_context(|| format!("open index {}", path.display()))?;
        let mmap = unsafe { Mmap::map(&file) }
            .with_context(|| format!("mmap index {}", path.display()))?;
        Self::parse(Data::MMmap(mmap))
    }

    /// 测试/内存场景：从字节解析。
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::parse(Data::Owned(bytes))
    }

    fn parse(data: Data) -> Result<Self> {
        let layout = Layout::parse(data.as_ref())?;
        Ok(Self { data, layout })
    }

    pub fn len(&self) -> usize {
        self.layout.count
    }

    pub fn is_empty(&self) -> bool {
        self.layout.count == 0
    }

    pub fn key_kind(&self) -> u8 {
        self.layout.key_kind
    }

    /// 按索引顺序遍历 (主键字节, 记录在 FBO 内的绝对偏移)。
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], u32)> + '_ {
        let bytes = self.data.as_ref();
        (0..self.len()).map(move |i| {
            (
                self.layout.key(bytes, i),
                self.layout.record_offset(bytes, i),
            )
        })
    }

    /// 二分查找主键，返回记录在 FBO 内的绝对偏移。键按字节序排序（u32 键存十进制文本）。
    pub fn find(&self, key: &[u8]) -> Option<u32> {
        let bytes = self.data.as_ref();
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
