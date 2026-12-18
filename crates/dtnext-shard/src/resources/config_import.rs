use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use dtnext_config::Config;
use dtnext_store::{ConfigStore, ConfigWrite};

use super::{parse_switch_releases, SWITCH_RELEASES_KEY};
use crate::server_notice;

const MARQUEE: &str = "system/marquee.json";
const VOUCHER: &str = "depot/voucher.json";
const GACHA_DETAIL: &str = "gacha/gacha_detail_table.json";
const MAIL: &str = "mail/seed.json";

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
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("读取配置目录 {}", path.display())),
    };
    for entry in entries {
        let path = entry?.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.ends_with(".json") && path.is_file() {
                files.insert(format!("{prefix}/{name}"), path);
            }
        }
    }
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

/// 首次导入的业务配置只补缺；由文件维护的后端公告等配置按内容更新。
pub fn import_startup_configs(store: &ConfigStore, cfg: &Config) -> Result<usize> {
    let existing: BTreeSet<_> = store.config_keys("")?.into_iter().collect();
    let mut defaults = BTreeMap::new();
    for (prefix, path) in [
        ("shop", cfg.shop_path.as_deref().unwrap_or("data/shop")),
        (
            "crisis",
            cfg.crisis_v1_path.as_deref().unwrap_or("data/crisis"),
        ),
        (
            "crisisV2",
            cfg.crisis_v2_path.as_deref().unwrap_or("data/crisisV2"),
        ),
    ] {
        directory(&mut defaults, Path::new(path), prefix)?;
    }
    defaults.insert(
        VOUCHER.into(),
        cfg.voucher_path
            .as_deref()
            .unwrap_or("data/depot/voucher.json")
            .into(),
    );
    defaults.insert(
        GACHA_DETAIL.into(),
        cfg.gacha_detail_path
            .as_deref()
            .unwrap_or("data/gacha/gacha_detail_table.json")
            .into(),
    );
    if let Some(path) = &cfg.mail_seed_file {
        defaults.insert(MAIL.into(), PathBuf::from(path));
    }

    let mut rows = Vec::new();
    for (key, path) in defaults {
        if !existing.contains(&key) {
            if let Some(bytes) = validated_file(&key, &path)? {
                rows.push((key, ConfigWrite::IfMissing(bytes)));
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
        if let Some(bytes) = validated_file(key, path)? {
            rows.push((key.to_owned(), ConfigWrite::Replace(bytes)));
        }
    }
    store.apply(rows)
}
