use super::*;

pub(super) fn excel_inputs(
    schemas: &Path,
    hot_hash: &str,
    installed: Option<&installed::Installed>,
) -> Result<Vec<u8>> {
    let mut hashes = BTreeMap::new();
    hash_missing_files(schemas, schemas, &mut hashes)?;
    let mut inputs = serde_json::json!({
        "hot_update_sha256": hot_hash, "schemas": hashes,
        "schema_resolution": SCHEMA_RESOLUTION,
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

pub(super) fn try_reuse(
    update: &Update,
    stage: &Path,
    manifest: &mut Manifest,
    installed: Option<&installed::Installed>,
    hot_hash: &str,
    fingerprint: &str,
) -> Result<bool> {
    if reuse_excel(
        update.baseline.as_ref(),
        stage,
        fingerprint,
        manifest,
        installed.is_some(),
    )? {
        return Ok(true);
    }
    let Some(previous) =
        installed.and_then(|game| matching_installed(update, game, hot_hash, fingerprint))
    else {
        return Ok(false);
    };
    reuse_excel(Some(&previous), stage, fingerprint, manifest, true)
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
