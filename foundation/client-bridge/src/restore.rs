use super::{
    files::{hash_game_file, optional_hash, GameFiles},
    plain_metadata,
    record::Record,
    replace_file, require_closed, LOADER_DIR, STATE_NAME,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub enum ComponentKind {
    Loader,
    Capture,
}

struct Snapshot {
    path: PathBuf,
    sha256: String,
}

impl Snapshot {
    fn if_present(path: PathBuf, expected: &str) -> Result<Option<Self>> {
        let Some(sha256) = optional_hash(&path)? else {
            return Ok(None);
        };
        ensure!(sha256 == expected, "文件已变化，保留 {}", path.display());
        Ok(Some(Self { path, sha256 }))
    }

    fn unchanged(&self) -> Result<bool> {
        Ok(hash_game_file(&self.path)? == self.sha256)
    }
}

fn backup(dir: &Path, expected: &str) -> Result<PathBuf> {
    plain_metadata(dir, true)?;
    let mut paths = fs::read_dir(dir)?
        .map(|r| r.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        if name.starts_with("d3dcompiler_47.")
            && name.ends_with(".original.dll")
            && hash_game_file(&path)? == expected
        {
            return Ok(path);
        }
    }
    bail!("未找到与安装记录 SHA-256 一致的原文件备份")
}

struct RestorePlan<'a> {
    game: &'a Path,
    record: Snapshot,
    target: Snapshot,
    original: String,
    source: Option<PathBuf>,
    cleanup: Vec<Snapshot>,
}

impl<'a> RestorePlan<'a> {
    fn inspect(repo: &Path, component: ComponentKind, game: &'a Path) -> Result<Self> {
        let root = repo.join(match component {
            ComponentKind::Loader => LOADER_DIR,
            ComponentKind::Capture => "tools/il2cpp/bridge/capture",
        });
        let path = root.join(STATE_NAME);
        let state = Record::read(&path).context("安装记录不可用")?;
        let registered = state.game_dir().context("记录缺少 gameDir")?;
        plain_metadata(registered, true)?;
        plain_metadata(game, true)?;
        ensure!(
            game.canonicalize()? == registered.canonicalize()?,
            "客户端目录与安装记录不一致"
        );

        let original = state.original_sha()?;
        let proxy = state.proxy_sha()?;
        let files = GameFiles::new(game);
        let current = hash_game_file(&files.proxy)?;
        ensure!(
            original != proxy && (current == original || current == proxy),
            "当前文件不属于此安装记录，已停止"
        );
        let mut cleanup = Vec::new();
        if matches!(component, ComponentKind::Loader) {
            cleanup.extend(Snapshot::if_present(files.bridge, &state.bridge_sha()?)?);
        }
        let copy = Snapshot::if_present(files.original, &original)?;
        let source = if current == original {
            None
        } else if let Some(copy) = &copy {
            Some(copy.path.clone())
        } else {
            Some(backup(&root.join("backup"), &original)?)
        };
        cleanup.extend(copy);
        Ok(Self {
            game,
            record: Snapshot {
                path,
                sha256: state.sha256,
            },
            target: Snapshot {
                path: files.proxy,
                sha256: current,
            },
            original,
            source,
            cleanup,
        })
    }

    fn report(&self, report: &mut impl FnMut(&str)) {
        report(&format!(
            "{}  原始 SHA-256 {}",
            self.target.path.display(),
            self.original
        ));
        if let Some(source) = &self.source {
            report(&format!("将从 {} 恢复", source.display()));
        } else {
            report("原文件已经恢复");
        }
        for file in &self.cleanup {
            report(&format!("恢复后移除 {}", file.path.display()));
        }
        report(&format!("最后移除安装记录 {}", self.record.path.display()));
    }

    fn apply(self) -> Result<()> {
        require_closed()?;
        let pending = if let Some(source) = self.source {
            let mut file = tempfile::NamedTempFile::new_in(self.game)?;
            io::copy(&mut File::open(source)?, file.as_file_mut())?;
            file.as_file().sync_all()?;
            let path = file.into_temp_path();
            ensure!(hash_game_file(&path)? == self.original, "原文件备份已变化");
            Some(path)
        } else {
            None
        };
        require_closed()?;
        ensure!(
            self.record.unchanged()? && self.target.unchanged()?,
            "恢复前文件或安装记录已变化"
        );
        for file in &self.cleanup {
            ensure!(
                file.unchanged()?,
                "恢复前文件已变化 {}",
                file.path.display()
            );
        }
        if let Some(pending) = pending {
            replace_file(&self.target.path, &pending)?;
        }
        // 保留记录到最后，清理中断后仍可按同一记录重试。
        ensure!(
            hash_game_file(&self.target.path)? == self.original,
            "恢复后的原文件摘要不符，保留记录"
        );
        for file in self.cleanup {
            ensure!(
                self.record.unchanged()? && file.unchanged()?,
                "文件已变化，保留安装记录"
            );
            fs::remove_file(file.path)?;
        }
        ensure!(self.record.unchanged()?, "安装记录已变化，未删除");
        fs::remove_file(self.record.path)?;
        Ok(())
    }
}

pub fn restore(
    repo: &Path,
    component: ComponentKind,
    game: &Path,
    apply: bool,
    mut report: impl FnMut(&str),
) -> Result<()> {
    let plan = RestorePlan::inspect(repo, component, game)?;
    plan.report(&mut report);
    if !apply {
        report("仅检查，未写入。确认恢复请加 --apply。");
        return Ok(());
    }
    plan.apply()?;
    report("已恢复原文件，备份与配置保留。");
    Ok(())
}
