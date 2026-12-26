use super::*;

pub(super) enum Source<'a> {
    Installed(&'a installed::Installed),
    Remote {
        assets: String,
        bytes: Vec<u8>,
        hot: Value,
    },
}

impl<'a> Source<'a> {
    pub(super) fn read(
        update: &Update,
        res: &str,
        installed: Option<&'a installed::Installed>,
    ) -> Result<Self> {
        if let Some(game) = installed {
            return Ok(Self::Installed(game));
        }
        let cfg = &update.config;
        let assets = cfg.assets_url.replace("{resVersion}", res);
        eprintln!("DTNEXT-PHASE 正在读取资源清单。");
        let bytes = get(
            &update.client,
            &format!("{}/hot_update_list.json", assets.trim_end_matches('/')),
            MAX_JSON,
            cfg.retries,
        )?;
        let hot: Value = dtnext_json::from_slice(&bytes)?;
        if hot["versionId"].as_str().is_some_and(|v| v != res) {
            bail!("hot_update_list version does not match resVersion");
        }
        Ok(Self::Remote { assets, bytes, hot })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Installed(game) => &game.bytes,
            Self::Remote { bytes, .. } => bytes,
        }
    }

    pub(super) fn build(
        self,
        update: &Update,
        stage: &Path,
        hot_path: &Path,
        res: &str,
    ) -> Result<String> {
        match self {
            Self::Installed(game) => {
                game.build(hot_path, stage)?;
                eprintln!("DTNEXT-PHASE 已读完安装表包，正在构建和校验。");
            }
            Self::Remote { hot, assets, .. } => {
                let bundle_dir = update.cache.join("bundles");
                let (count, cached) = cache_bundles(
                    &update.client,
                    &bundle_dir,
                    &hot,
                    &assets,
                    update.config.retries,
                )?;
                eprintln!("DTNEXT-PHASE 下载和缓存校验完成，正在构建和校验内容包。");
                crate::package::build(&bundle_dir, hot_path, stage)?;
                dtnext_log::diagnostic!(
                    "excel: downloaded={count} cached={cached} res_version={res}"
                );
            }
        }
        let mut packages: Vec<_> =
            fs::read_dir(stage.join("pkg"))?.collect::<std::io::Result<Vec<_>>>()?;
        if packages.len() != 1 {
            bail!("expected one generated content package");
        }
        let package = packages.remove(0).path();
        Ok(format!(
            "pkg/{}",
            package.file_name().unwrap().to_string_lossy()
        ))
    }
}

fn cache_bundles(
    client: &Client,
    bundle_dir: &Path,
    hot: &Value,
    assets: &str,
    retries: u32,
) -> Result<(usize, usize)> {
    let bundles = hot["abInfos"]
        .as_array()
        .context("hot update list has no abInfos")?;
    fs::create_dir_all(bundle_dir)?;
    let total = bundles
        .iter()
        .filter(|bundle| {
            bundle["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("anon/"))
        })
        .count();
    let mut count = 0;
    let mut names = BTreeSet::new();
    eprintln!("DTNEXT-PHASE 正在准备资源文件 0 / {total}");
    for bundle in bundles {
        let name = bundle["name"].as_str().context("bundle has no name")?;
        if !name.starts_with("anon/") {
            continue;
        }
        let stem = name
            .strip_prefix("anon/")
            .and_then(|s| s.strip_suffix(".bin"))
            .context("unexpected anon bundle name")?;
        if stem.len() != 32 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("invalid anon bundle name");
        }
        let file = format!("anon_{stem}.dat");
        if !names.insert(stem) {
            bail!("duplicate bundle name");
        }
        let size = bundle["totalSize"]
            .as_u64()
            .context("bundle has no totalSize")?;
        if size == 0 || size > MAX_BUNDLE {
            bail!("bundle size exceeds limit");
        }
        let dest = bundle_dir.join(&file);
        let stamp = resources::sha256(&serde_json::to_vec(bundle)?);
        if !valid_bundle(&dest, size, &stamp)? {
            let url = format!("{}/{file}", assets.trim_end_matches('/'));
            let (digest, identity) =
                transfer::download(client, &url, &dest, bundle, size, &stamp, retries)?;
            write_atomic(
                &dest.with_extension("json"),
                &serde_json::to_vec(&serde_json::json!({
                    "metadata": stamp, "sha256": digest, "fileStamp": identity
                }))?,
            )?;
            count += 1;
        }
        let done = names.len();
        if done % 4 == 0 || done == total {
            eprintln!(
                "DTNEXT-PHASE 正在准备资源文件 {done} / {total}（已下载 {count}，命中缓存 {}）",
                done - count
            );
        }
    }
    if names.is_empty() {
        bail!("hot update list has no anon bundles");
    }
    Ok((count, names.len() - count))
}
