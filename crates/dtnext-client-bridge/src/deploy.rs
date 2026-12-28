use super::{
    files::{hash_backup, hash_game_file, optional_hash, GameFiles, Source},
    plain_metadata,
    record::{inspect_facts, Action, Hashes, Registration},
    require_closed, Outcome, PROXY_NAME,
};
use anyhow::{ensure, Context, Result};
use std::path::Path;

pub fn install(
    game: &Path,
    bridge_dll: &Path,
    proxy_dll: &Path,
    state_path: &Path,
) -> Result<Outcome> {
    let files = GameFiles::new(game);
    plain_metadata(game, true)?;
    plain_metadata(&game.join("Arknights.exe"), false)
        .with_context(|| format!("游戏目录里没有 Arknights.exe：{}", game.display()))?;
    plain_metadata(&files.proxy, false)
        .with_context(|| format!("游戏目录里没有 {PROXY_NAME}：{}", game.display()))?;
    let state_path = std::path::absolute(state_path)?;
    let state_dir = state_path.parent().context("安装记录缺少上级目录")?;
    plain_metadata(state_dir, true)?;
    let proxy = Source::open(proxy_dll, "代理 DLL 为空")?;
    let bridge = Source::open(bridge_dll, "客户端桥 DLL 为空")?;
    ensure!(proxy.sha != bridge.sha, "代理 DLL 与客户端桥 DLL 不能相同");
    require_closed()?;

    let registration = Registration::open(game, &state_path)?;
    let current = hash_game_file(&files.proxy)?;
    let copy = optional_hash(&files.original)?;
    let old_bridge = optional_hash(&files.bridge)?;
    let original = match (&registration.previous, copy) {
        (Some(record), copy) => {
            let original = copy.context("安装记录缺少原 DLL 备份，无法继续安装")?;
            ensure!(original == record.original, "原 DLL 副本与安装记录不符");
            ensure!(
                current == record.proxy || current == proxy.sha || current == record.original,
                "当前 {PROXY_NAME} 不属于此安装记录"
            );
            if let Some(old) = &old_bridge {
                ensure!(
                    *old == record.bridge || *old == bridge.sha,
                    "桥 DLL 已被其它版本替换，请先恢复"
                );
            }
            ensure!(original != proxy.sha, "代理 DLL 与原文件摘要相同");
            original
        }
        (None, Some(original)) => {
            ensure!(
                current == original || current == proxy.sha,
                "游戏目录里已有其它代理/orig 组合，请先恢复原文件"
            );
            ensure!(original != proxy.sha, "当前代理与原始 DLL 摘要相同");
            if let Some(old) = &old_bridge {
                ensure!(
                    *old == bridge.sha,
                    "游戏目录里已有不同的桥 DLL，请先恢复原文件"
                );
            }
            original
        }
        (None, None) => {
            ensure!(
                current != proxy.sha,
                "缺少原始 DLL 副本且目标已是代理，请先恢复原文件"
            );
            files.save_original(&state_dir.join("backup"), &current)?;
            current.clone()
        }
    };

    let facts = inspect_facts(game, &bridge.path);
    let backup = match (&registration.previous, &old_bridge) {
        (Some(_), Some(old)) if *old != bridge.sha => Some(files.backup_bridge(old, hash_backup)?),
        _ => None,
    };
    let proxy_changed = proxy.apply(&files.proxy, Some(&current), "代理 DLL 安装后摘要不符")?;
    let bridge_changed = bridge.apply(
        &files.bridge,
        old_bridge.as_deref(),
        "桥 DLL 安装后摘要不符",
    )?;
    ensure!(
        hash_game_file(&files.original)? == original,
        "原始 DLL 副本摘要不符"
    );

    registration.commit(
        Action::Install,
        Hashes {
            proxy: proxy.sha,
            original,
            bridge: bridge.sha,
        },
        proxy_changed || bridge_changed,
        backup,
        facts,
    )
}

pub fn update(game: &Path, bridge_dll: &Path, state_path: &Path) -> Result<Outcome> {
    plain_metadata(game, true)?;
    let state_path = std::path::absolute(state_path)?;
    plain_metadata(&state_path, false)
        .context("无法读取已有客户端桥登记，请检查本地文件权限和安装目录")?;
    let registration = Registration::open(game, &state_path)?;
    let record = registration
        .previous
        .as_ref()
        .context("未找到已有客户端桥登记，请在客户端页核对安装状态")?;
    let bridge = Source::open(bridge_dll, "客户端桥 DLL 为空")?;
    require_closed()?;

    let files = GameFiles::new(game);
    let proxy = hash_game_file(&files.proxy)?;
    let original = hash_game_file(&files.original)?;
    ensure!(
        proxy == record.proxy,
        "代理 DLL 与安装记录不符，请先恢复或重新安装"
    );
    ensure!(
        original == record.original,
        "原始 DLL 副本与安装记录不符，请先恢复或重新安装"
    );
    let old_bridge = optional_hash(&files.bridge)?;
    let backup = match &old_bridge {
        Some(old) if *old != bridge.sha => {
            ensure!(
                *old != proxy && *old != original,
                "桥 DLL 路径被其它文件占用"
            );
            Some(files.backup_bridge(old, hash_game_file)?)
        }
        _ => None,
    };
    let changed = bridge.apply(
        &files.bridge,
        old_bridge.as_deref(),
        "桥 DLL 更新后摘要不符",
    )?;
    let facts = inspect_facts(game, &bridge.path);
    registration.commit(
        Action::Update,
        Hashes {
            proxy,
            original,
            bridge: bridge.sha,
        },
        changed,
        backup,
        facts,
    )
}
