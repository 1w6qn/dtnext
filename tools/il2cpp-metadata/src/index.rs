//! 名字索引。
//!
//! 元数据里没有「名字 → 下标」的索引表，查询只能线性扫描。为了不让每次按全名
//! 查类型都扫 5 万条记录，[`Lookup`] 可显式建立两张哈希表：
//!
//! * 全名（`Namespace.Name`）→ 类型定义下标列表；
//! * 短名（`Name`）→ 类型定义下标列表。
//!
//! 两者都允许重复：同一个类型名可以出现在多个镜像里（Unity 常见于
//! `mscorlib.dll` 与 `Assembly-CSharp.dll`），也可能来自不同命名空间。
//!
//! 子串查询（`--filter`）仍然走线性扫描，因为元数据规模（5 万类型）在交互式
//! CLI 里完全够用，没必要再维护前缀树。

use crate::error::Result;
use crate::header::Header;
use crate::model::TypeDef;
use crate::strings::StringPool;
use std::collections::HashMap;

/// 泛型容器/泛型参数的归属。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodOwner {
    /// 归属某个类型定义（`typeDefinitions` 下标）。
    Type(usize),
    /// 归属某个方法定义（`methods` 下标）。
    Method(usize),
}

impl MethodOwner {
    /// 原始下标。
    pub fn index(self) -> usize {
        match self {
            MethodOwner::Type(i) | MethodOwner::Method(i) => i,
        }
    }

    /// 是否是方法归属。
    pub fn is_method(self) -> bool {
        matches!(self, MethodOwner::Method(_))
    }
}

pub(crate) type NameIndex = HashMap<String, Vec<usize>>;

/// 类型名索引。
pub struct Lookup {
    by_full_name: NameIndex,
    by_name: NameIndex,
}

impl Lookup {
    /// 从元数据字节与类型定义表建索引。
    ///
    /// `data` 必须与 `header` 来自同一份文件；这里只读 `string` 区段。
    pub fn build(data: &[u8], header: &Header, types: &[TypeDef]) -> Result<Lookup> {
        let pool_bytes = header.bytes(data, "string").unwrap_or(&[]);
        let pool = StringPool::new(pool_bytes);
        let mut by_name = NameIndex::with_capacity(types.len());
        let by_full_name = full_names(pool, types, Some(&mut by_name));
        Ok(Lookup {
            by_full_name,
            by_name,
        })
    }

    /// 按全名取类型定义下标列表。
    pub fn type_by_full_name(&self, full_name: &str) -> Option<&Vec<usize>> {
        self.by_full_name.get(full_name)
    }

    /// 按短名取类型定义下标列表。
    pub fn type_by_name(&self, name: &str) -> Option<&Vec<usize>> {
        self.by_name.get(name)
    }

    /// 索引里的全名条目数（不同名字，不是类型数）。
    pub fn full_name_count(&self) -> usize {
        self.by_full_name.len()
    }

    /// 索引里的短名条目数。
    pub fn name_count(&self) -> usize {
        self.by_name.len()
    }
}

// 内存和磁盘索引共用同一规则。短名非法时跳过该记录，命名空间非法时按全局类型处理。
pub(crate) fn name_parts<'a>(pool: StringPool<'a>, ty: &TypeDef) -> Option<(&'a str, &'a str)> {
    let name = pool.get_opt(ty.name_index)?;
    let namespace = pool.get_opt(ty.namespace_index).unwrap_or("");
    Some((namespace, name))
}

// Metadata 只按全名精确查询。独立构造 Lookup 时顺便收集短名，避免重复扫描。
pub(crate) fn full_names(
    pool: StringPool<'_>,
    types: &[TypeDef],
    mut short_names: Option<&mut NameIndex>,
) -> NameIndex {
    let mut by_full_name = NameIndex::with_capacity(types.len());
    for (idx, ty) in types.iter().enumerate() {
        let Some((namespace, name)) = name_parts(pool, ty) else {
            continue;
        };
        let full = if namespace.is_empty() {
            name.to_string()
        } else {
            format!("{namespace}.{name}")
        };
        by_full_name.entry(full).or_default().push(idx);
        if let Some(short) = &mut short_names {
            short.entry(name.to_owned()).or_default().push(idx);
        }
    }

    by_full_name
}
