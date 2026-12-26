use super::*;

mod bundles;
mod reuse;

pub(super) fn stage_package(
    update: &Update,
    stage: &Path,
    manifest: &mut Manifest,
    expected_res: Option<&str>,
    installed: Option<&installed::Installed>,
) -> Result<()> {
    let cfg = &update.config;
    let client = &update.client;
    let base = &update.base;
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
    let res = validate_version(cfg, version, expected_res)?;
    let source = bundles::Source::read(update, res, installed)?;
    let hot_bytes = source.bytes();
    let hot_hash = resources::sha256(hot_bytes);
    let mut inputs = reuse::excel_inputs(&schemas, &hot_hash, installed)?;
    let fingerprint = resources::sha256(&inputs);
    let hot_path = stage.join("hot_update_list.json");
    fs::write(&hot_path, hot_bytes)?;
    let reused = reuse::try_reuse(update, stage, manifest, installed, &hot_hash, &fingerprint)?;
    if !reused {
        manifest.package = Some(source.build(update, stage, &hot_path, res)?);
    }
    let rel = manifest
        .package
        .as_deref()
        .context("missing staged package")?;
    let package = stage.join(rel);
    check_complete_package(&package)?;
    if !reused {
        crate::package::index_package(&package, &schemas)?;
    }
    let changed = match installed {
        Some(game) => native_schema::ensure_installed_catalog(
            &package,
            game.game_root(),
            version["clientVersion"].as_str(),
        )?,
        None => false,
    };
    if reused {
        inputs = fs::read(stage.join("excel-input.json"))?;
    }
    if changed {
        inputs = record_native_schema(&package, &inputs)?;
    }
    if reused && !changed {
        dtnext_log::info!("excel: unchanged res_version={res}; reused verified package");
    } else {
        if changed {
            dtnext_log::info!("excel: rebuilt Stronghold native type schema res_version={res}");
        }
        let artifacts = crate::package::verify(&package)?;
        record_artifacts(&mut manifest.files, rel, artifacts);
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
    Ok(())
}

fn validate_version<'a>(
    cfg: &Config,
    version: &'a Value,
    expected_res: Option<&str>,
) -> Result<&'a str> {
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
    Ok(res)
}

fn record_native_schema(package: &Path, inputs: &[u8]) -> Result<Vec<u8>> {
    let schema = dtnext_data::manifest::PackageManifest::load(package)?
        .schema_file()
        .to_owned();
    let mut input: Value = dtnext_json::from_slice(inputs)?;
    input["native_rules_schema"] =
        serde_json::json!(resources::sha256(&fs::read(package.join(schema))?));
    Ok(serde_json::to_vec(&input)?)
}
