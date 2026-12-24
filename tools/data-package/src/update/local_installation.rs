pub(crate) mod installed {
    use super::*;

    pub(super) struct Installed {
        pub(super) manifest: ManifestSource,
        paths: ResourcePaths,
        index: installed_index::Index,
        pub(super) bytes: Vec<u8>,
        pub(super) version: Value,
        bundles: Vec<(PathBuf, u64)>,
        pub(super) bundle_hashes: BTreeMap<String, String>,
    }

    pub(super) fn ensure_output_outside(install: &Path, output: &Path) -> Result<()> {
        // Resolve the nearest existing ancestor, including junctions, before creating directories.
        for path in output.ancestors() {
            match path.canonicalize() {
                Ok(path) => {
                    anyhow::ensure!(
                        !path.starts_with(install),
                        "资源库或缓存不能写入游戏安装目录"
                    );
                    return Ok(());
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).context("无法确认资源输出目录"),
            }
        }
        bail!("无法确认资源输出目录")
    }

    fn inside(root: &Path, path: &Path) -> Result<PathBuf> {
        let file = path
            .canonicalize()
            .with_context(|| format!("读取本机资源 {}", path.display()))?;
        anyhow::ensure!(file.starts_with(root), "本机资源路径越过安装目录");
        Ok(file)
    }

    pub(super) fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        anyhow::ensure!(meta.is_file() && meta.len() <= limit, "本机资源大小异常");
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(limit + 1).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() as u64 <= limit, "本机资源大小异常");
        Ok(bytes)
    }

    #[derive(PartialEq, Eq)]
    pub(crate) struct ManifestSource {
        pub(crate) path: PathBuf,
        pub(crate) hot: bool,
    }

    pub(crate) struct ResourcePaths {
        pub(crate) root: PathBuf,
        pub(crate) factory: PathBuf,
        pub(crate) hot: PathBuf,
    }

    impl ResourcePaths {
        pub(crate) fn open(game: &Path) -> Result<Self> {
            let game = game.canonicalize().context("本机游戏安装目录不可读")?;
            anyhow::ensure!(
                inside(&game, &game.join("Arknights.exe"))?.is_file(),
                "找不到游戏客户端"
            );
            let data = game.join("Arknights_Data");
            let factory = data.join("StreamingAssets/AB/Windows");
            let hot = data.join("PersistentData/Bundles");
            Ok(Self {
                root: game,
                factory,
                hot,
            })
        }

        // An unreadable or invalid hot manifest must not silently fall back to factory.
        pub(crate) fn active_manifest(&self) -> Result<ManifestSource> {
            let hot_path = self.hot.join("hot_update_list.json");
            let (path, hot) = match hot_path.symlink_metadata() {
                Ok(_) => (hot_path, true),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    (self.factory.join("hot_update_list.json"), false)
                }
                Err(e) => return Err(e).context("cannot inspect installed hot-update manifest"),
            };
            Ok(ManifestSource {
                path: inside(&self.root, &path)?,
                hot,
            })
        }
    }

    fn resource_id(list: &Value) -> Result<&str> {
        let res = list["versionId"]
            .as_str()
            .context("installed manifest is missing versionId")?;
        anyhow::ensure!(
            (1..=96).contains(&res.len())
                && res
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "本机资源版本格式无效"
        );
        Ok(res)
    }

    pub(super) fn resource_version(game: &Path) -> Result<String> {
        let path = ResourcePaths::open(game)?.active_manifest()?.path;
        let list = dtnext_json::from_slice(&read_file(&path, MAX_JSON)?)?;
        Ok(resource_id(&list)?.to_owned())
    }

    impl Installed {
        pub(super) fn game_root(&self) -> &Path {
            &self.paths.root
        }

        pub(super) fn open(
            game: &Path,
            client: &str,
            expected: Option<&str>,
            cache: &Path,
        ) -> Result<Self> {
            let canonical = game.canonicalize().context("本机游戏安装目录不可读")?;
            let installed = Self::read_indexed(
                &canonical,
                client,
                expected,
                installed_index::Index::open(cache, &canonical),
            )?;
            // Cache only file identities, not a release. An unrelated missing schema
            // must not cause all installed bundles to be hashed again on retry.
            installed.index.commit()?;
            Ok(installed)
        }

        fn read_indexed(
            game: &Path,
            client: &str,
            expected: Option<&str>,
            index: installed_index::Index,
        ) -> Result<Self> {
            let paths = ResourcePaths::open(game)?;
            let manifest = paths.active_manifest()?;
            let bytes = read_file(&manifest.path, MAX_JSON)?;
            let list = dtnext_json::from_slice(&bytes)?;
            let res = resource_id(&list)?;
            anyhow::ensure!(
                expected.is_none_or(|x| x == res),
                "本机资源版本与请求不一致"
            );
            let version = serde_json::json!({"clientVersion": client, "resVersion": res});
            let mut installed = Self {
                index,
                manifest,
                paths,
                bytes,
                version,
                bundles: Vec::new(),
                bundle_hashes: BTreeMap::new(),
            };
            installed.collect_bundles(&list)?;
            installed.ensure_unchanged()?;
            Ok(installed)
        }

        pub(super) fn ensure_unchanged(&self) -> Result<()> {
            anyhow::ensure!(
                self.paths.active_manifest()? == self.manifest
                    && read_file(&self.manifest.path, MAX_JSON)? == self.bytes,
                "游戏正在更新资源，请等更新结束后重试"
            );
            Ok(())
        }

        pub(super) fn verify_snapshot(&self) -> Result<()> {
            // 即使复用已有包，安装器也可能在读取期间替换同名文件或改变回退来源。
            let client = self.version["clientVersion"]
                .as_str()
                .context("缺少客户端版本")?;
            let current = Self::read_indexed(
                &self.paths.root,
                client,
                self.version["resVersion"].as_str(),
                self.index.clone(),
            )?;
            anyhow::ensure!(
                self.manifest == current.manifest
                    && self.bytes == current.bytes
                    && self.bundles == current.bundles
                    && self.bundle_hashes == current.bundle_hashes,
                "准备期间游戏资源已变化，请等更新结束后重试"
            );
            Ok(())
        }

        fn collect_bundles(&mut self, list: &Value) -> Result<()> {
            let game = &self.paths.root;
            let factory_list: Value;
            let factory = if self.manifest.hot {
                let path = inside(game, &self.paths.factory.join("hot_update_list.json"))?;
                factory_list = dtnext_json::from_slice(&read_file(&path, MAX_JSON)?)?;
                &factory_list
            } else {
                list
            };
            let base: BTreeMap<_, _> = factory["abInfos"]
                .as_array()
                .context("安装包缺少资源目录")?
                .iter()
                .filter_map(|x| Some((x["name"].as_str()?, x)))
                .collect();
            let rows = list["abInfos"].as_array().context("本机资源清单缺少条目")?;
            let total = rows
                .iter()
                .filter(|r| r["name"].as_str().is_some_and(|n| n.starts_with("anon/")))
                .count();
            anyhow::ensure!(total > 0, "安装目录没有可读取的表包");
            eprintln!("DTNEXT-PHASE 正在核对本机表包 0 / {total}");
            for row in rows {
                let Some(key) = row["name"].as_str() else {
                    continue;
                };
                let Some(name) = key.strip_prefix("anon/") else {
                    continue;
                };
                let stem = name.strip_suffix(".bin").context("表包名称不合法")?;
                anyhow::ensure!(
                    stem.len() == 32
                        && stem.bytes().all(|c| c.is_ascii_hexdigit())
                        && !self.bundle_hashes.contains_key(name),
                    "本机清单存在非法或重复的表包名"
                );
                let len = row["abSize"]
                    .as_u64()
                    .filter(|x| *x > 0 && *x <= MAX_BUNDLE)
                    .context("本机表包大小不合法")?;
                let cid = row["cid"]
                    .as_u64()
                    .context("安装包尚未生成带表版本的热更新清单，请先让游戏完成资源更新")?;
                let verified_file = |p: &Path| -> Option<PathBuf> {
                    let p = inside(game, p).ok()?;
                    let m = p.metadata().ok()?;
                    (m.is_file() && m.len() == len).then_some(p)
                };
                let factory_file = || verified_file(&self.paths.factory.join(key));
                let path = if self.manifest.hot {
                    verified_file(&self.paths.hot.join(key)).or_else(|| {
                        let old = base.get(key)?;
                        let hash = row["md5"].as_str().filter(|h| !h.is_empty())?;
                        if old["md5"].as_str() != Some(hash) || old["abSize"].as_u64() != Some(len)
                        {
                            return None;
                        }
                        factory_file()
                    })
                } else {
                    // 没有热更清单时，同名同大小的残留文件也不能覆盖安装包。
                    factory_file()
                }
                .with_context(|| {
                    format!("安装目录缺少匹配的表包 {name}，请先在游戏里完成资源更新")
                })?;
                // anon 的短令牌不等于文件摘要。复用前也要核对本次真正选中的内容。
                let digest = self
                    .index
                    .digest(&path, len)
                    .with_context(|| format!("本机表包读取失败：{name}"))?;
                self.bundle_hashes.insert(name.to_owned(), digest);
                self.bundles.push((path, cid));
                let done = self.bundles.len();
                if done % 4 == 0 || done == total {
                    eprintln!("DTNEXT-PHASE 正在核对本机表包 {done} / {total}");
                }
            }
            self.bundles
                .sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
            Ok(())
        }

        pub(super) fn build(&self, hot_path: &Path, stage: &Path) -> Result<()> {
            let total = self.bundles.len();
            let mut done = 0;
            let scanned =
                crate::package::build_from_bundles(&self.bundles, hot_path, stage, 0, |path| {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .context("读取表包名称")?;
                    let bytes = read_file(path, MAX_BUNDLE)?;
                    anyhow::ensure!(
                        self.bundle_hashes.get(name) == Some(&resources::sha256(&bytes)),
                        "读取时安装表包已改变：{name}"
                    );
                    done += 1;
                    if done % 4 == 0 || done == total {
                        eprintln!("DTNEXT-PHASE 正在读取本机表包 {done} / {total}");
                    }
                    Ok(bytes)
                })?;
            anyhow::ensure!(
                scanned == total,
                "本机表包未能完整读取或解析（{scanned}/{total}）"
            );
            self.ensure_unchanged()
        }
    }
}

mod installed_index {
    //! Read-through cache, not a replacement for release verification. Trust a
    //! cached digest only for an unchanged local file identity and change time.
    //! FAT and other filesystems lacking these signals fall back to hashing.
    use super::{
        installed::read_file, resources, write_atomic, BTreeMap, File, Path, PathBuf, Read, Result,
    };
    use anyhow::ensure;
    use serde::{Deserialize, Serialize};
    use sha2::{Digest, Sha256};

    #[derive(Clone, Serialize, Deserialize)]
    struct Entry {
        stamp: String,
        digest: String,
    }

    #[derive(Clone)]
    pub(super) struct Index {
        location: PathBuf,
        rows: BTreeMap<String, Entry>,
        hits: usize,
        checked: usize,
    }

    impl Index {
        pub(super) fn open(cache: &Path, game: &Path) -> Self {
            let key = resources::sha256(game.as_os_str().as_encoded_bytes());
            let location = cache.join(format!("installed-{key}.json"));
            let rows = read_file(&location, 8 * 1024 * 1024)
                .ok()
                .and_then(|bytes| dtnext_json::from_slice(&bytes).ok())
                .unwrap_or_default();
            Self {
                location,
                rows,
                hits: 0,
                checked: 0,
            }
        }

        pub(super) fn digest(&mut self, path: &Path, len: u64) -> Result<String> {
            let file = File::open(path)?;
            let original = stamp(&file);
            let key = resources::sha256(path.as_os_str().as_encoded_bytes());
            if let Some(id) = &original {
                if let Some(old) = self.rows.get(&key) {
                    if &old.stamp == id
                        && old.digest.len() == 64
                        && old.digest.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        self.hits += 1;
                        return Ok(old.digest.clone());
                    }
                }
            }
            let mut reader = (&file).take(len + 1);
            let mut header = [0; 8];
            if let Err(error) = reader.read_exact(&mut header) {
                ensure!(
                    error.kind() != std::io::ErrorKind::UnexpectedEof,
                    "安装表包不完整"
                );
                return Err(error.into());
            }
            ensure!(&header == b"UnityFS\0", "安装表包不完整");
            let mut hash = Sha256::new();
            hash.update(header);
            let count = std::io::copy(&mut reader, &mut hash)?;
            ensure!(header.len() as u64 + count == len, "安装表包不完整");
            let digest = format!("{:x}", hash.finalize());
            if let Some(id) = original {
                ensure!(
                    stamp(&file).as_ref() == Some(&id),
                    "本机表包在读取期间发生变化"
                );
                self.rows.insert(
                    key,
                    Entry {
                        stamp: id,
                        digest: digest.clone(),
                    },
                );
            }
            self.checked += 1;
            Ok(digest)
        }

        pub(super) fn commit(&self) -> Result<()> {
            if self.checked > 0 {
                let bytes = serde_json::to_vec(&self.rows)?;
                if bytes.len() <= 8 * 1024 * 1024 {
                    write_atomic(&self.location, &bytes)?;
                }
            }
            eprintln!(
                "DTNEXT-PHASE 安装资源：复用 {} 份索引，重新校验 {} 个文件。",
                self.hits, self.checked
            );
            Ok(())
        }
    }

    #[cfg(windows)]
    pub(super) fn stamp(file: &File) -> Option<String> {
        use std::{mem::size_of, os::windows::io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_ID_INFO,
        };
        let mut basic = FILE_BASIC_INFO::default();
        let mut id = FILE_ID_INFO::default();
        // Each initialized output buffer matches the requested information class.
        // Both reads refer to the open handle, not to a path that could be swapped.
        let valid = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                std::ptr::from_mut(&mut basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
                && GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    FileIdInfo,
                    std::ptr::from_mut(&mut id).cast(),
                    size_of::<FILE_ID_INFO>() as u32,
                ) != 0
        };
        if !valid || basic.ChangeTime <= 0 || id.FileId.Identifier == [0; 16] {
            return None;
        }
        Some(format!(
            "{}:{:x?}:{}:{}:{}",
            id.VolumeSerialNumber,
            id.FileId.Identifier,
            basic.ChangeTime,
            basic.LastWriteTime,
            file.metadata().ok()?.len()
        ))
    }

    #[cfg(unix)]
    pub(super) fn stamp(file: &File) -> Option<String> {
        use std::os::unix::fs::MetadataExt;
        let m = file.metadata().ok()?;
        Some(format!(
            "{}:{}:{}:{}:{}:{}:{}",
            m.dev(),
            m.ino(),
            m.len(),
            m.ctime(),
            m.ctime_nsec(),
            m.mtime(),
            m.mtime_nsec()
        ))
    }

    #[cfg(not(any(windows, unix)))]
    pub(super) fn stamp(_: &File) -> Option<String> {
        None
    }
}
