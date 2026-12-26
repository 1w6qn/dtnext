use super::*;

use crate::official::resources as official_resources;

mod excel;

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

fn stage_package(
    update: &Update,
    stage: &Path,
    manifest: &mut Manifest,
    expected_res: Option<&str>,
    installed: Option<&installed::Installed>,
) -> Result<()> {
    if update.config.excel {
        return excel::stage_package(update, stage, manifest, expected_res, installed);
    }
    if let Some(package) = &update.config.package {
        let source = relative(&update.base, package).canonicalize()?;
        let artifacts = crate::package::verify(&source)?;
        check_complete_package(&source)?;
        let pkg = dtnext_data::Package::open(&source)?;
        let rel = format!("pkg/{}", pkg.content_hash);
        copy_tree(&source, &stage.join(&rel))?;
        record_artifacts(&mut manifest.files, &rel, artifacts);
        manifest.package = Some(rel);
    }
    Ok(())
}

fn record_artifacts(
    files: &mut BTreeMap<String, String>,
    rel: &str,
    artifacts: BTreeMap<String, String>,
) {
    files.extend(
        artifacts
            .into_iter()
            .map(|(file, hash)| (format!("{rel}/{file}"), hash)),
    );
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
