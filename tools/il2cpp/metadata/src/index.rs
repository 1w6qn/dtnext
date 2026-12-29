//! 不同镜像可声明相同全名，同一短名也可能来自多个命名空间，索引须保留所有匹配。

use crate::error::Result;
use crate::header::Header;
use crate::model::TypeDef;
use crate::strings::StringPool;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodOwner {
    /// 归属某个类型定义（`typeDefinitions` 下标）。
    Type(usize),
    /// 归属某个方法定义（`methods` 下标）。
    Method(usize),
}

impl MethodOwner {
    pub fn index(self) -> usize {
        match self {
            MethodOwner::Type(i) | MethodOwner::Method(i) => i,
        }
    }

    pub fn is_method(self) -> bool {
        matches!(self, MethodOwner::Method(_))
    }
}

pub(crate) type NameIndex = HashMap<String, Vec<usize>>;

pub struct Lookup {
    by_full_name: NameIndex,
    by_name: NameIndex,
}

impl Lookup {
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

    pub fn type_by_full_name(&self, full_name: &str) -> Option<&Vec<usize>> {
        self.by_full_name.get(full_name)
    }

    pub fn type_by_name(&self, name: &str) -> Option<&Vec<usize>> {
        self.by_name.get(name)
    }

    pub fn full_name_count(&self) -> usize {
        self.by_full_name.len()
    }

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
