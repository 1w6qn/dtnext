pub mod cache {
    //! 全名索引缓存。磁盘仅保存按 (全名哈希, 定义下标) 排序的下标排列。
    //! 每次加载从元数据取得查找键，同时用它们校验缓存，无须信任缓存里的名字或记录数。
    use crate::{index::name_parts, Metadata};
    use anyhow::{ensure, Context, Result};
    use sha2::{Digest, Sha256};
    use std::{
        fs::{self, File, OpenOptions},
        io::{ErrorKind, Read, Write},
        path::Path,
        time::{SystemTime, UNIX_EPOCH},
    };

    const MAGIC: &[u8; 8] = b"IL2NAME1";
    type Key = [u8; 8];
    type Slot = [u8; 4];

    pub struct PersistentIndex {
        keys: Vec<Key>,
        order: Vec<Slot>,
    }

    // FNV-1a 仅用于缩小候选范围。分段计算与拼接 Namespace.Name 后一次计算相同。
    fn key(namespace: &str, name: &str) -> Key {
        let mut hash = 0xcbf29ce484222325u64;
        let dot = (!namespace.is_empty()).then_some(b'.');
        for b in namespace.bytes().chain(dot).chain(name.bytes()) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
        hash.to_be_bytes()
    }

    fn index(slot: &Slot) -> usize {
        u32::from_le_bytes(*slot) as usize
    }

    impl PersistentIndex {
        pub fn lookup(&self, md: &Metadata, name: &str) -> Vec<usize> {
            let pool = md.strings();
            let target = key("", name);
            let start = self.order.partition_point(|s| self.keys[index(s)] < target);
            self.order[start..]
                .iter()
                .map(index)
                .take_while(|&i| self.keys[i] == target)
                .filter(|&i| {
                    let Some((namespace, short)) =
                        md.types().get(i).and_then(|ty| name_parts(pool, ty))
                    else {
                        return false;
                    };
                    if namespace.is_empty() {
                        name == short
                    } else {
                        name.strip_prefix(namespace)
                            .and_then(|s| s.strip_prefix('.'))
                            == Some(short)
                    }
                })
                .collect()
        }

        fn restore(&mut self, path: &Path, fingerprint: &[u8]) -> Result<bool> {
            let info = match fs::symlink_metadata(path) {
                Ok(info) => info,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
                Err(e) => return Err(e.into()),
            };
            ensure!(info.is_file(), "索引路径不是普通文件 {}", path.display());
            let mut header = [0u8; MAGIC.len() + 32];
            let body = self.order.as_flattened_mut();
            if info.len() != (header.len() + body.len()) as u64 {
                return Ok(false);
            }
            let mut file = File::open(path)?;
            if let Err(e) = file
                .read_exact(&mut header)
                .and_then(|_| file.read_exact(body))
            {
                if e.kind() == ErrorKind::UnexpectedEof {
                    return Ok(false);
                }
                return Err(e.into());
            }
            if !header.starts_with(MAGIC) || &header[MAGIC.len()..] != fingerprint {
                return Ok(false);
            }
            // N 个范围内且严格递增的 (key, index) 对恰好覆盖全部 N 个定义。
            let mut last = None;
            for slot in &self.order {
                let i = index(slot);
                let Some(&hash) = self.keys.get(i) else {
                    return Ok(false);
                };
                if last.is_some_and(|prev| prev >= (hash, i)) {
                    return Ok(false);
                }
                last = Some((hash, i));
            }
            Ok(true)
        }

        fn write(&self, path: &Path, fingerprint: &[u8]) -> Result<()> {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let temp = path.with_extension(format!("{stamp}.tmp"));
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            let result = (|| {
                file.write_all(MAGIC)?;
                file.write_all(fingerprint)?;
                file.write_all(self.order.as_flattened())?;
                drop(file);
                fs::rename(&temp, path)
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temp);
            }
            Ok(result?)
        }
    }

    pub fn load(md: &Metadata, dir: &Path) -> Result<(PersistentIndex, bool)> {
        let pool = md.strings();
        let count = md.types().len();
        ensure!(u32::try_from(count).is_ok(), "类型定义数超过索引容量");
        // 非法短名也保留下标占位，查找时统一由 name_parts 过滤。
        let keys: Vec<Key> = md
            .types()
            .iter()
            .map(|ty| name_parts(pool, ty).map_or([0; 8], |(ns, name)| key(ns, name)))
            .collect();
        let fingerprint = Sha256::new()
            .chain_update(MAGIC)
            .chain_update(md.version().to_le_bytes())
            .chain_update(keys.as_flattened())
            .finalize();
        let path = dir.join(format!("il2cpp-names-{fingerprint:x}.idx"));
        let mut cache = PersistentIndex {
            keys,
            order: vec![[0; 4]; count],
        };
        if cache
            .restore(&path, &fingerprint)
            .with_context(|| format!("读取索引 {}", path.display()))?
        {
            return Ok((cache, true));
        }
        for (i, slot) in cache.order.iter_mut().enumerate() {
            *slot = (i as u32).to_le_bytes();
        }
        cache.order.sort_unstable_by_key(|slot| {
            let i = index(slot);
            (cache.keys[i], i)
        });
        fs::create_dir_all(dir).with_context(|| format!("创建索引目录 {}", dir.display()))?;
        cache
            .write(&path, &fingerprint)
            .with_context(|| format!("写入索引 {}", path.display()))?;
        Ok((cache, false))
    }
}

pub mod index {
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
}
