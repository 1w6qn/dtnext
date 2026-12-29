use super::super::{Args, Tool, backend, create_file, os, path_text, same_path};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const MAX: u64 = 512 << 10;
const DEFAULT: &str = "default";
const RECEIPT_LIMIT: u64 = 2048;

#[derive(Deserialize, Serialize)]
struct Receipt {
    version: u32,
    before: String,
    after: String,
    modules: String,
}

pub(super) struct Config {
    pub doc: Value,
    original: Option<Vec<u8>>,
    pub revision: String,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn parse(bytes: &[u8]) -> Result<Value> {
    let doc: Value = dtnext_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .context("插件配置不是有效的 UTF-8 JSON，未改动配置。")?;
    ensure!(
        doc["version"] == 1 && doc["plugins"].is_object(),
        "插件配置不是 v1，未改文件。"
    );
    Ok(doc)
}

impl Config {
    fn empty() -> Self {
        Self {
            doc: json!({"version":1,"plugins":{}}),
            original: None,
            revision: DEFAULT.to_owned(),
        }
    }

    pub fn read(path: &Path) -> Result<Self> {
        if let Some(custom) = std::env::var_os("DTNEXT_PLUGIN_CONFIG").filter(|s| !s.is_empty()) {
            ensure!(
                same_path(&std::path::absolute(custom)?, path),
                "客户端使用自定义插件配置路径，本页不会读取或改写该文件。"
            );
        }
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::empty());
            }
            meta => ensure!(
                meta?.is_file() && os::plain(path),
                "插件配置不是可安全读取的普通 JSON。"
            ),
        }

        let bytes = backend::read_limit(path, MAX)?;
        Ok(Self {
            doc: parse(&bytes)?,
            revision: digest(&bytes),
            original: Some(bytes),
        })
    }

    pub fn exists(&self) -> bool {
        self.original.is_some()
    }

    pub fn checked(path: &Path, tool: &Tool) -> Result<Self> {
        let config = Self::read(path)?;
        if config.exists() {
            tool.validate(path)?;
        }
        Ok(config)
    }
}

pub(super) struct Storage {
    pub path: PathBuf,
    backup: PathBuf,
}

impl Storage {
    pub fn new(game: &Path, repo: &Path) -> Self {
        Self {
            path: game.join("dtnext-plugins.json"),
            backup: repo.join("run/native-gpui/plugin-backups"),
        }
    }

    fn receipt_path(&self) -> Result<PathBuf> {
        let backup = self.backup.as_path();
        ensure!(
            backup.is_dir() && os::plain(backup) && backup.canonicalize()? == backup,
            "插件配置备份目录不安全，未改写。"
        );
        let dir = self.path.parent().context("插件目录无效")?;
        let key = digest(path_text(dir).to_uppercase().as_bytes());
        Ok(backup.join(format!("paused-{key}.json")))
    }

    pub fn paused(&self, config: &Config) -> Option<(Value, String)> {
        let receipt = self.receipt_path().ok()?;
        if !os::plain(&receipt) {
            return None;
        }
        let bytes = backend::read_limit(&receipt, RECEIPT_LIMIT).ok()?;
        let receipt: Receipt = dtnext_json::from_slice(&bytes).ok()?;
        if receipt.version != 1 || receipt.after != config.revision {
            return None;
        }
        let before = receipt.before;
        let doc = if before == DEFAULT {
            Config::empty().doc
        } else {
            if !backend::hex64(&before) {
                return None;
            }
            let file = self.backup.join(format!("plugins-{before}.json"));
            if !os::plain(&file) {
                return None;
            }
            let bytes = backend::read_limit(&file, MAX).ok()?;
            if digest(&bytes) != before {
                return None;
            }
            parse(&bytes).ok()?
        };
        Some((doc, receipt.modules))
    }

    pub fn begin(&self, args: &Args, tool: &Tool) -> Result<Config> {
        let revision = args.req("Revision")?;
        ensure!(
            (revision == DEFAULT || backend::hex64(revision))
                && same_path(Path::new(args.req("BackupDir")?), &self.backup),
            "插件配置请求无效。"
        );
        ensure!(
            os::processes("Arknights").is_empty(),
            "请先退出游戏，未改动插件配置。"
        );
        let config = Config::checked(&self.path, tool)?;
        ensure!(
            config.revision == revision,
            "配置已变化。请重新读取插件列表再修改。"
        );
        Ok(config)
    }

    fn backup(&self, config: &Config) -> Result<()> {
        let Some(original) = &config.original else {
            return Ok(());
        };
        let revision = &config.revision;
        let backup = &self.backup;
        ensure!(
            backup.is_dir() && os::plain(backup),
            "插件配置备份目录不安全，未改写。"
        );
        let file = backup.join(format!("plugins-{revision}.json"));
        if !file.try_exists()? {
            create_file(&file, original)?;
        }
        ensure!(
            file.is_file() && os::plain(&file) && backend::read_limit(&file, MAX)? == *original,
            "备份与原配置不符，未改写。"
        );

        Ok(())
    }

    fn save_receipt(path: &Path, receipt: Receipt) -> Result<()> {
        ensure!(
            !path.try_exists()?
                || (path.is_file() && os::plain(path) && path.metadata()?.len() <= RECEIPT_LIMIT),
            "无法验证安全模式回执，未改写。"
        );
        crate::native::atomic(path, &serde_json::to_vec(&receipt)?)
    }

    pub fn commit(
        &self,
        repo: &Path,
        tool: &Tool,
        config: &mut Config,
        paused: Option<String>,
    ) -> Result<()> {
        let path = &self.path;
        backend::subdirs(repo, &["run", "native-gpui", "plugin-backups"])?;
        let receipt = self.receipt_path()?;
        ensure!(
            dtnext_json::fits_depth(&config.doc, 100),
            "插件配置嵌套层数超过上限。"
        );
        let bytes = serde_json::to_vec_pretty(&config.doc)?;
        ensure!(bytes.len() as u64 <= MAX, "插件配置超过大小上限。");
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("插件目录无效")?)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        tool.validate(temp.path())?;

        self.backup(config)?;
        let after = digest(&bytes);
        if let Some(modules) = paused {
            Self::save_receipt(
                &receipt,
                Receipt {
                    version: 1,
                    before: config.revision.clone(),
                    after: after.clone(),
                    modules,
                },
            )?;
        }
        ensure!(
            os::processes("Arknights").is_empty()
                && Config::read(path)?.revision == config.revision,
            "配置或客户端状态已变化，未改写。"
        );
        if config.exists() {
            temp.persist(path)
        } else {
            temp.persist_noclobber(path)
        }
        .map_err(|e| e.error)?;
        config.original = Some(bytes);
        config.revision = after;
        Ok(())
    }
}
