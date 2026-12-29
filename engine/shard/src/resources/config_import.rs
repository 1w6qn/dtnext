use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use dtnext_config::Config;
use dtnext_store::{ConfigStore, ConfigWrite};

use super::{parse_switch_releases, GACHA_DETAIL, MAIL, MARQUEE, SWITCH_RELEASES_KEY, VOUCHER};
use crate::server_notice;

fn validate(key: &str, bytes: &[u8]) -> Result<()> {
    match key {
        SWITCH_RELEASES_KEY => parse_switch_releases(bytes).map(drop),
        MARQUEE => dtnext_json::from_slice::<dtnext_rules::push_refresh::Marquee>(bytes)
            .map(drop)
            .map_err(Into::into),
        server_notice::KEY => server_notice::validate(bytes),
        MAIL => dtnext_rules::mail::load_seed_bytes(bytes)
            .map(drop)
            .map_err(Into::into),
        VOUCHER => dtnext_rules::VoucherTable::from_json(bytes)
            .map(drop)
            .map_err(Into::into),
        _ => dtnext_data::resources::validate_config(key, &dtnext_json::from_slice(bytes)?),
    }
}

fn directory(files: &mut BTreeMap<String, PathBuf>, path: &Path, prefix: &str) -> Result<()> {
    let previous = files.len();
    for entry in fs::read_dir(path).with_context(|| format!("读取显式内容配置目录 {}", path.display()))? {
        let path = entry?.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.ends_with(".json") && path.is_file() {
                files.insert(format!("{prefix}/{name}"), path);
            }
        }
    }
    anyhow::ensure!(files.len() > previous, "显式内容配置目录缺少 JSON：{}", path.display());
    Ok(())
}

fn validated_file(key: &str, path: &Path) -> Result<Option<Vec<u8>>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("读取配置 {}", path.display())),
    };
    validate(key, &bytes).with_context(|| format!("校验配置 {key} ({})", path.display()))?;
    Ok(Some(bytes))
}

pub fn load_standalone_content_configs(cfg: &Config) -> Result<dtnext_rules::ConfigBlobs> {
    anyhow::ensure!(cfg.custom_gameplay_inputs, "外部玩法目录仅用于显式自创玩法");
    let mut files = BTreeMap::new();
    for (prefix, path) in [
        ("shop", cfg.shop_path.as_deref()),
        ("crisis", cfg.crisis_v1_path.as_deref()),
        ("crisisV2", cfg.crisis_v2_path.as_deref()),
    ] {
        if let Some(path) = path {
            directory(&mut files, Path::new(path), prefix)?;
        }
    }
    for (key, path) in [(VOUCHER, &cfg.voucher_path), (GACHA_DETAIL, &cfg.gacha_detail_path)] {
        if let Some(path) = path {
            files.insert(key.into(), PathBuf::from(path));
        }
    }
    files
        .into_iter()
        .map(|(key, path)| {
            let bytes = validated_file(&key, &path)?
                .with_context(|| format!("缺少显式内容配置 {key}：{}", path.display()))?;
            Ok((key, bytes))
        })
        .collect()
}

/// 本机种子邮件与系统配置独立于玩法内容发布。
pub fn import_startup_configs(store: &ConfigStore, cfg: &Config) -> Result<usize> {
    let mut rows = Vec::new();
    if let Some(path) = &cfg.mail_seed_file {
        if store.config_get(MAIL)?.is_none() {
            if let Some(bytes) = validated_file(MAIL, Path::new(path))? {
                rows.push((MAIL.to_owned(), ConfigWrite::IfMissing(bytes)));
            }
        }
    }
    for (key, path) in [
        (
            SWITCH_RELEASES_KEY,
            &cfg.system_content.switch_releases_path,
        ),
        (MARQUEE, &cfg.system_content.marquee_path),
        (server_notice::KEY, &cfg.system_content.notice_path),
    ] {
        if key == SWITCH_RELEASES_KEY && !cfg.custom_gameplay_inputs {
            continue;
        }
        if let Some(bytes) = validated_file(key, path)? {
            rows.push((key.to_owned(), ConfigWrite::Replace(bytes)));
        }
    }
    store.apply(rows)
}
