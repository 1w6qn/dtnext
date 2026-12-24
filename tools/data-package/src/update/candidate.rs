use super::*;

use crate::official::resources as official_resources;

pub(super) fn build(
    update: &Update,
    expected_res: Option<&str>,
    installed: Option<&installed::Installed>,
    archive: Option<resources::Release>,
) -> Result<Candidate> {
    // 与发布库同盘，失败时清理本次未发布的半成品。
    let staging = tempfile::Builder::new()
        .prefix(".staging-")
        .tempdir_in(&update.root)
        .context("create resource staging directory")?;
    let stage = staging.path();
    let mut manifest = if let Some(source) = archive {
        stage_archive(update, stage, source, expected_res)?
    } else {
        let mut manifest = Manifest {
            format_version: 1,
            res_version: None,
            client_version: None,
            package: None,
            config_keys: Vec::new(),
            files: BTreeMap::new(),
        };
        stage_package(update, stage, &mut manifest, expected_res, installed)?;
        stage_configs(update, stage, &mut manifest)?;
        manifest
    };
    eprintln!("DTNEXT-PHASE 正在核对配置与资源指纹…");
    if manifest.package.is_none() && manifest.config_keys.is_empty() {
        bail!("no resources configured; enable Excel or configure JSON/official sources");
    }
    hash_missing_files(stage, stage, &mut manifest.files)?;
    if let Some(game) = installed {
        game.verify_snapshot()?;
    }
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let id = resources::sha256(&bytes);
    fs::write(stage.join("release.json"), bytes)?;
    Ok(Candidate { stage: staging, id })
}

fn stage_archive(
    update: &Update,
    stage: &Path,
    source: resources::Release,
    expected_res: Option<&str>,
) -> Result<Manifest> {
    let mut manifest = source.manifest;
    let version = manifest
        .res_version
        .as_deref()
        .context("source release has no resource version")?;
    anyhow::ensure!(
        expected_res.is_none_or(|expected| expected == version),
        "source release resource version does not match --expect-res-version"
    );
    anyhow::ensure!(
        manifest.client_version == update.config.client_version && manifest.package.is_some(),
        "source release requires a matching client_version and a content package"
    );
    let hot_file = "hot_update_list.json";
    anyhow::ensure!(
        manifest.files.contains_key(hot_file),
        "source release has no resource list"
    );
    let hot: Value = dtnext_json::from_slice(&installed::read_file(
        &source.root.join(hot_file),
        MAX_JSON,
    )?)?;
    anyhow::ensure!(
        hot["versionId"].as_str() == Some(version),
        "source release resource list does not match its declared version"
    );
    // Preserve the source edition and its genuine resources, not obsolete rule sidecars.
    manifest
        .config_keys
        .retain(|key| !resources::archived_rule_key(key));
    manifest
        .files
        .retain(|path, _| !path.starts_with("configs/rule-data/"));
    for name in manifest.files.keys() {
        let dest = stage.join(name);
        fs::create_dir_all(dest.parent().context("invalid staged artifact path")?)?;
        fs::copy(source.root.join(name), &dest)
            .with_context(|| format!("copy verified source release file {name}"))?;
    }
    Ok(manifest)
}

fn excel_inputs(
    schemas: &Path,
    hot_hash: &str,
    installed: Option<&installed::Installed>,
) -> Result<Vec<u8>> {
    let mut hashes = BTreeMap::new();
    hash_missing_files(schemas, schemas, &mut hashes)?;
    let mut inputs = serde_json::json!({
        "hot_update_sha256": hot_hash, "schemas": hashes,
        "schema_resolution": "gamedata_const_layout_v1",
    });
    // 旧版安装目录构建可能误选残留热包；同一清单在出厂和热更模式下也不能互用。
    if let Some(game) = installed {
        inputs["installed_v3"] = serde_json::json!({
            "client_version": game.version["clientVersion"],
            "hot": game.manifest.hot,
            "bundles_sha256": resources::sha256(&serde_json::to_vec(&game.bundle_hashes)?),
        });
    }
    Ok(serde_json::to_vec(&inputs)?)
}

fn matching_installed(
    update: &Update,
    game: &installed::Installed,
    hot_hash: &str,
    fingerprint: &str,
) -> Option<resources::Release> {
    let dir = update.root.join("releases");
    let entries = fs::read_dir(&dir).ok()?;
    let mut paths = entries
        .take(256)
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.file_type().ok()?.is_dir().then(|| entry.path())
        })
        .collect::<Vec<_>>();
    paths.sort();
    for path in paths {
        let Some(id) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if update
            .baseline
            .as_ref()
            .is_some_and(|baseline| baseline.id == id)
        {
            continue;
        }
        let Ok(manifest) = resources::read_release_manifest(&path, id) else {
            continue;
        };
        if manifest.client_version.as_deref() == game.version["clientVersion"].as_str()
            && manifest.res_version.as_deref() == game.version["resVersion"].as_str()
            && manifest
                .files
                .get("hot_update_list.json")
                .map(String::as_str)
                == Some(hot_hash)
            && excel_inputs_match(&path, &manifest, fingerprint, true)
            && manifest.package.is_some()
        {
            if let Ok(release) = resources::load_release(&update.root, id) {
                return Some(release);
            }
        }
    }
    None
}

fn stage_package(
    update: &Update,
    stage: &Path,
    manifest: &mut Manifest,
    expected_res: Option<&str>,
    installed: Option<&installed::Installed>,
) -> Result<()> {
    let cfg = &update.config;
    let client = &update.client;
    let base = &update.base;
    if cfg.excel {
        let schemas = relative(base, &cfg.schemas);
        if !schemas.join("gacha_table.json").is_file() {
            bail!(
                "缺少客户端表结构：{}。请选择匹配版本的完整资源发布，或补齐 schemas 目录。",
                schemas.join("gacha_table.json").display()
            );
        }
        let remote_version;
        let version: &Value = if let Some(game) = installed {
            &game.version
        } else {
            eprintln!("DTNEXT-PHASE 正在检查官方资源版本。");
            remote_version =
                dtnext_json::from_slice(&get(client, &cfg.version_url, MAX_JSON, cfg.retries)?)?;
            &remote_version
        };
        let observed = version["clientVersion"].as_str();
        if let Some(expected) = &cfg.client_version {
            if observed != Some(expected) {
                bail!("upstream clientVersion {observed:?} differs from configured {expected:?}; verify schemas and client compatibility before changing the pin");
            }
        }
        let res = version["resVersion"]
            .as_str()
            .context("version has no resVersion")?;
        if res.is_empty()
            || !res
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            bail!("invalid resVersion");
        }
        if let Some(expected) = expected_res {
            if res != expected {
                bail!("upstream resVersion {res:?} differs from requested {expected:?}");
            }
        }
        let assets = cfg.assets_url.replace("{resVersion}", res);
        enum BundleSource<'a> {
            Installed(&'a installed::Installed),
            Remote(Value),
        }
        let downloaded;
        let (hot_bytes, source) = if let Some(game) = installed {
            (game.bytes.as_slice(), BundleSource::Installed(game))
        } else {
            eprintln!("DTNEXT-PHASE 正在读取资源清单。");
            downloaded = get(
                client,
                &format!("{}/hot_update_list.json", assets.trim_end_matches('/')),
                MAX_JSON,
                cfg.retries,
            )?;
            let hot: Value = dtnext_json::from_slice(&downloaded)?;
            if hot["versionId"].as_str().is_some_and(|v| v != res) {
                bail!("hot_update_list version does not match resVersion");
            }
            (downloaded.as_slice(), BundleSource::Remote(hot))
        };
        let hot_hash = resources::sha256(hot_bytes);
        let mut inputs = excel_inputs(&schemas, &hot_hash, installed)?;
        let fingerprint = resources::sha256(&inputs);
        let hot_path = stage.join("hot_update_list.json");
        fs::write(&hot_path, hot_bytes)?;
        let mut reused = reuse_excel(
            update.baseline.as_ref(),
            stage,
            &fingerprint,
            manifest,
            installed.is_some(),
        )?;
        if !reused {
            if let Some(previous) =
                installed.and_then(|game| matching_installed(update, game, &hot_hash, &fingerprint))
            {
                reused = reuse_excel(Some(&previous), stage, &fingerprint, manifest, true)?;
            }
        }
        if !reused {
            match source {
                BundleSource::Installed(game) => {
                    game.build(&hot_path, stage)?;
                    eprintln!("DTNEXT-PHASE 已读完安装表包，正在构建和校验。");
                }
                BundleSource::Remote(hot) => {
                    let bundle_dir = update.cache.join("bundles");
                    let (count, cached) =
                        cache_bundles(client, &bundle_dir, &hot, &assets, cfg.retries)?;
                    eprintln!("DTNEXT-PHASE 下载和缓存校验完成，正在构建和校验内容包。");
                    crate::package::build(&bundle_dir, &hot_path, stage)?;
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
            manifest.package = Some(format!(
                "pkg/{}",
                package.file_name().unwrap().to_string_lossy()
            ));
        }
        let rel = manifest
            .package
            .as_deref()
            .context("missing staged package")?;
        let package = stage.join(rel);
        check_complete_package(&package)?;
        if !reused {
            crate::package::index_package(&package, &schemas)?.require_complete()?;
        }
        let changed = match installed {
            Some(game) => {
                native_schema::ensure_installed_catalog(&package, game.game_root(), observed)?
            }
            None => false,
        };
        if reused {
            inputs = fs::read(stage.join("excel-input.json"))?;
        }
        if changed {
            let schema = dtnext_data::manifest::PackageManifest::load(&package)?
                .schema_file()
                .to_owned();
            let mut input: Value = dtnext_json::from_slice(&inputs)?;
            input["native_rules_schema"] =
                serde_json::json!(resources::sha256(&fs::read(package.join(schema))?));
            inputs = serde_json::to_vec(&input)?;
        }
        if reused && !changed {
            dtnext_log::info!("excel: unchanged res_version={res}; reused verified package");
        } else {
            if changed {
                dtnext_log::info!("excel: rebuilt Stronghold native type schema res_version={res}");
            }
            let artifacts = crate::package::verify(&package)?;
            manifest.files.extend(
                artifacts
                    .into_iter()
                    .map(|(file, hash)| (format!("{rel}/{file}"), hash)),
            );
        }
        manifest.res_version = Some(res.into());
        manifest.client_version = version["clientVersion"].as_str().map(str::to_owned);
        fs::write(
            stage.join("version.json"),
            serde_json::to_vec_pretty(version)?,
        )?;
        manifest
            .files
            .insert("excel-input.json".into(), resources::sha256(&inputs));
        fs::write(stage.join("excel-input.json"), inputs)?;
        manifest
            .files
            .insert("hot_update_list.json".into(), hot_hash);
    } else if let Some(package) = &cfg.package {
        let source = relative(base, package).canonicalize()?;
        let artifacts = crate::package::verify(&source)?;
        check_complete_package(&source)?;
        let pkg = dtnext_data::Package::open(&source)?;
        let rel = format!("pkg/{}", pkg.content_hash);
        copy_tree(&source, &stage.join(&rel))?;
        manifest.files.extend(
            artifacts
                .into_iter()
                .map(|(file, hash)| (format!("{rel}/{file}"), hash)),
        );
        manifest.package = Some(rel);
    }
    Ok(())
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

fn stage_configs(update: &Update, stage: &Path, manifest: &mut Manifest) -> Result<()> {
    let cfg = &update.config;
    let client = &update.client;
    let base = &update.base;
    let mut configs = BTreeMap::new();
    for source in &cfg.directory {
        let dir = relative(base, &source.source);
        let entries = match fs::read_dir(&dir) {
            Err(error) if source.optional && error.kind() == std::io::ErrorKind::NotFound => {
                continue;
            }
            result => {
                result.with_context(|| format!("无法读取必需的资源目录 {}", dir.display()))?
            }
        };
        let mut count = 0;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file()
                || path.extension().and_then(|s| s.to_str()) != Some("json")
            {
                continue;
            }
            if entry.metadata()?.len() > MAX_JSON {
                bail!("JSON source too large");
            }
            let key = format!("{}/{}", source.prefix, entry.file_name().to_string_lossy());
            resources::validate_key(&key)?;
            let value = dtnext_json::from_slice::<Value>(&fs::read(&path)?)
                .with_context(|| format!("invalid resource source {}", path.display()))?;
            if configs.insert(key, value).is_some() {
                bail!("duplicate directory resource key");
            }
            count += 1;
        }
        if count == 0 && !source.optional {
            bail!("资源目录缺少 JSON 文件：{}", dir.display());
        }
    }
    if let Some(session) = &cfg.official_session {
        let package = manifest
            .package
            .as_ref()
            .map(|p| dtnext_data::Package::open(stage.join(p)))
            .transpose()?;
        configs.extend(official_resources::fetch(
            client,
            &relative(base, session),
            package.as_ref(),
        )?);
    }
    for source in &cfg.json {
        let bytes = if source.source.starts_with("https://") || source.source.starts_with("http://")
        {
            get(client, &source.source, MAX_JSON, cfg.retries)?
        } else {
            let path = relative(base, Path::new(&source.source));
            if fs::metadata(&path)?.len() > MAX_JSON {
                bail!("JSON source too large");
            }
            fs::read(path)?
        };
        if let Some(want) = &source.sha256 {
            if resources::sha256(&bytes) != want.to_ascii_lowercase() {
                bail!("JSON source hash mismatch: {}", source.key);
            }
        }
        let value: Value = dtnext_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON source: {}", source.key))?;
        configs.insert(source.key.clone(), value);
    }
    for (key, mut value) in configs {
        // 官服响应信封中的玩家 delta 不能成为资源库的一部分。
        if let Some(obj) = value.as_object_mut() {
            obj.remove("playerDataDelta");
        }
        resources::validate_config(&key, &value)?;
        let path = stage.join("configs").join(&key);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, serde_json::to_vec(&value)?)?;
        manifest.config_keys.push(key);
    }
    Ok(())
}
