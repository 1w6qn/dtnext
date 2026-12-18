use super::*;

pub enum ComponentKind {
    Loader,
    Capture,
}

fn hash(path: &Path) -> Result<String> {
    hash_game_file(path, true)?.context("缺少待核验文件")
}

fn if_present(path: &Path, expected: &str) -> Result<bool> {
    let Some(actual) = hash_game_file(path, false)? else {
        return Ok(false);
    };
    ensure!(actual == expected, "文件已变化，保留 {}", path.display());
    Ok(true)
}

fn backup(dir: &Path, expected: &str) -> Result<PathBuf> {
    plain_metadata(dir, true)?;
    let mut paths = fs::read_dir(dir)?
        .map(|r| r.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("d3dcompiler_47.")
            && name.ends_with(".original.dll")
            && hash(&path)? == expected
        {
            return Ok(path);
        }
    }
    bail!("未找到与安装记录 SHA-256 一致的原文件备份")
}

pub fn restore(
    repo: &Path,
    component: ComponentKind,
    game: &Path,
    apply: bool,
    mut report: impl FnMut(&str),
) -> Result<()> {
    let root = repo.join(match component {
        ComponentKind::Loader => LOADER_DIR,
        ComponentKind::Capture => "tools/il2cpp/bridge/capture",
    });
    let record = root.join(STATE_NAME);
    let (state, record_hash) = read_record(&record).context("安装记录不可用")?;
    let registered = Path::new(state["gameDir"].as_str().context("记录缺少 gameDir")?);
    plain_metadata(registered, true)?;
    plain_metadata(game, true)?;
    ensure!(game.canonicalize()? == registered.canonicalize()?, "客户端目录与安装记录不一致");
    let original = state_field(&state, "originalSha256")?;
    let proxy = state_field(&state, "proxySha256")?;
    let target = game.join(PROXY_NAME);
    let current = hash(&target)?;
    ensure!(
        original != proxy && (current == original || current == proxy),
        "当前文件不属于此安装记录，已停止"
    );
    let copy = game.join(ORIGINAL_NAME);
    let mut cleanup = Vec::new();
    if matches!(component, ComponentKind::Loader) {
        let bridge = game.join(BRIDGE_NAME);
        let expected = state_field(&state, "bridgeSha256")?;
        if if_present(&bridge, &expected)? {
            cleanup.push((bridge, expected));
        }
    }
    let source = if if_present(&copy, &original)? {
        cleanup.push((copy.clone(), original.clone()));
        Some(copy)
    } else if current != original {
        Some(backup(&root.join("backup"), &original)?)
    } else {
        None
    };
    report(&format!("{}  原始 SHA-256 {original}", target.display()));
    if current == original {
        report("原文件已经恢复");
    } else {
        report(&format!("将从 {} 恢复", source.as_ref().context("缺少原文件")?.display()));
    }
    for (path, _) in &cleanup {
        report(&format!("恢复后移除 {}", path.display()));
    }
    report(&format!("最后移除安装记录 {}", record.display()));
    if !apply {
        report("仅检查，未写入。确认恢复请加 --apply。");
        return Ok(());
    }
    require_closed()?;
    let pending = if current != original {
        let mut file = tempfile::NamedTempFile::new_in(game)?;
        io::copy(&mut File::open(source.context("缺少原文件")?)?, file.as_file_mut())?;
        file.as_file().sync_all()?;
        let path = file.into_temp_path();
        ensure!(hash(&path)? == original, "原文件备份已变化");
        Some(path)
    } else {
        None
    };
    require_closed()?;
    ensure!(
        hash(&record)? == record_hash && hash(&target)? == current,
        "恢复前文件或安装记录已变化"
    );
    for (path, expected) in &cleanup {
        ensure!(hash(path)? == *expected, "恢复前文件已变化 {}", path.display());
    }
    if let Some(pending) = pending {
        replace_file(&target, &pending)?;
    }
    // 可中断后重试。恢复并核验原文件后才清理副本，安装记录始终最后删除。
    ensure!(hash(&target)? == original, "恢复后的原文件摘要不符，保留记录");
    for (path, expected) in cleanup {
        ensure!(
            hash(&record)? == record_hash && hash(&path)? == expected,
            "文件已变化，保留安装记录"
        );
        fs::remove_file(path)?;
    }
    ensure!(hash(&record)? == record_hash, "安装记录已变化，未删除");
    fs::remove_file(record)?;
    report("已恢复原文件，备份与配置保留。");
    Ok(())
}
