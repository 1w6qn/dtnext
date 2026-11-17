//! `global-metadata.dat` 的字符串池。
//!
//! 元数据里的名字（类型名、命名空间、方法名、字段名等）都是字符串池中的
//! `u32` 下标；字符串以 `NUL` 结尾，池本身不做长度索引，所以取第 `i` 个字符串
//! 就是从偏移 `i` 读到下一个 `NUL`。

use crate::error::{Error, Result};

/// 只读字符串池视图。
#[derive(Debug, Clone, Copy)]
pub struct StringPool<'a> {
    data: &'a [u8],
}

impl<'a> StringPool<'a> {
    /// 在给定字节上构造池。
    pub fn new(data: &'a [u8]) -> Self {
        StringPool { data }
    }

    /// 池的原始字节数。
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// 池是否为空。
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// 取字符串；下标越界、缺少终止符或不是 UTF-8 都返回可读错误。
    pub fn get(&self, index: u32) -> Result<&'a str> {
        let start = index as usize;
        if start >= self.data.len() {
            return Err(Error::BadStringIndex {
                index,
                pool: self.data.len(),
            });
        }
        let tail = &self.data[start..];
        let Some(nul) = tail.iter().position(|b| *b == 0) else {
            return Err(Error::UnterminatedString { index });
        };
        std::str::from_utf8(&tail[..nul]).map_err(|_| Error::InvalidUtf8String { index })
    }

    /// 取字符串，失败时返回 `None`（查询场景用）。
    pub fn get_opt(&self, index: u32) -> Option<&'a str> {
        self.get(index).ok()
    }

    /// 取字符串，忽略 UTF-8 错误（用于展示不可信数据）。
    pub fn get_lossy(&self, index: u32) -> String {
        let start = index as usize;
        if start >= self.data.len() {
            return format!("<bad string {index:#x}>");
        }
        let tail = &self.data[start..];
        let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
        String::from_utf8_lossy(&tail[..end]).into_owned()
    }

    /// 按名字线性扫描池，返回第一个完全匹配的下标（调试/测试用，元数据里没有名字索引）。
    pub fn find(&self, name: &str) -> Option<u32> {
        let needle = name.as_bytes();
        let mut start = 0usize;
        while start < self.data.len() {
            let Some(nul) = self.data[start..].iter().position(|b| *b == 0) else {
                break;
            };
            if &self.data[start..start + nul] == needle {
                return Some(start as u32);
            }
            start += nul + 1;
        }
        None
    }

    /// 顺序遍历池里的全部字符串（`(下标, 内容)`），非法 UTF-8 的条目被跳过。
    pub fn all(&self) -> Vec<(u32, &'a str)> {
        let mut out = Vec::new();
        let mut start = 0usize;
        while start < self.data.len() {
            let Some(nul) = self.data[start..].iter().position(|b| *b == 0) else {
                break;
            };
            if let Ok(text) = std::str::from_utf8(&self.data[start..start + nul]) {
                out.push((start as u32, text));
            }
            start += nul + 1;
        }
        out
    }
}
