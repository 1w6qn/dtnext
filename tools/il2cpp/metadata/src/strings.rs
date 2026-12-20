//! 字符串下标是池内的字节偏移，字符串以 NUL 结束。

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy)]
pub struct StringPool<'a> {
    data: &'a [u8],
}

impl<'a> StringPool<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        StringPool { data }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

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

    pub fn get_opt(&self, index: u32) -> Option<&'a str> {
        self.get(index).ok()
    }

    pub fn get_lossy(&self, index: u32) -> String {
        self.get_lossy_ref(index).into_owned()
    }

    /// 有效 UTF-8 直接借用池中内容，只有替换非法字节或展示错误时才分配。
    pub fn get_lossy_ref(&self, index: u32) -> std::borrow::Cow<'a, str> {
        let start = index as usize;
        if start >= self.data.len() {
            return format!("<bad string {index:#x}>").into();
        }
        let tail = &self.data[start..];
        let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
        String::from_utf8_lossy(&tail[..end])
    }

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

    pub fn all(&self) -> Vec<(u32, &'a str)> {
        self.iter().collect()
    }

    /// 惰性遍历以 NUL 结尾的有效字符串，保留原始字节偏移。
    pub fn iter(&self) -> impl Iterator<Item = (u32, &'a str)> + 'a {
        let data = self.data;
        let mut start = 0usize;
        std::iter::from_fn(move || {
            while start < data.len() {
                let offset = start;
                let len = data[offset..].iter().position(|&b| b == 0)?;
                start += len + 1;
                if let Ok(text) = std::str::from_utf8(&data[offset..offset + len]) {
                    return Some((offset as u32, text));
                }
            }
            None
        })
    }
}
