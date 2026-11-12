//! 静态配置的字节源抽象：加载器只依赖 `BlobSource`，不再直接碰文件系统。
//!
//! 两种实现：
//! - [`DirSource`]：从目录读同名文件（分片在「配置目录」模式下继续可用）；
//! - [`MemorySource`]：内存表（启动器把 `data/config.redb` 里的配置行读成字节后注入）。
//!
//! 约定：`blob(name)` 缺失或读取失败都返回 `None`，文件存在性判断交给调用方
//! （各加载器原本对「缺文件」的语义不同：shop/pay/templateShop 视为错误或空对象，
//! credit-shop/crisis 视为空池/None，迁移时逐一对齐）。

use std::collections::BTreeMap;
use std::path::Path;

/// 命名 blob 的只读字节源（name 为配置库里的相对键，如 `shop/LowGoodList.json`）。
pub trait BlobSource {
    /// 取一份配置的完整字节；不存在或读取失败返回 `None`。
    fn blob(&self, name: &str) -> Option<Vec<u8>>;
}

/// 目录源：`blob(name)` = `std::fs::read(dir.join(name))`，缺失/失败 = None。
pub struct DirSource<'a> {
    dir: &'a Path,
}

impl<'a> DirSource<'a> {
    pub fn new(dir: &'a Path) -> Self {
        Self { dir }
    }
}

impl BlobSource for DirSource<'_> {
    fn blob(&self, name: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(name)).ok()
    }
}

/// 内存源：启动器/测试把配置库行塞进来，加载器与目录源走同一条解析路径。
#[derive(Clone, Default)]
pub struct MemorySource {
    entries: BTreeMap<String, Vec<u8>>,
}

impl MemorySource {
    pub fn new() -> Self {
        Self::default()
    }

    /// 插入/覆盖一份配置字节。
    pub fn insert(&mut self, name: impl Into<String>, bytes: Vec<u8>) {
        self.entries.insert(name.into(), bytes);
    }

    /// 已装载的配置份数。
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl BlobSource for MemorySource {
    fn blob(&self, name: &str) -> Option<Vec<u8>> {
        self.entries.get(name).cloned()
    }
}
