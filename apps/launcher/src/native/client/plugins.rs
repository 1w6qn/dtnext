mod catalog;
mod storage;

use super::{Args, BridgeStatus, Tool, bridge_status, directory, os, path_text};
use crate::native::with_plugin_lock;
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;
use storage::{Config, Storage};

pub(super) fn summary(dir: &Path) -> Result<Vec<Value>> {
    let config = Config::read(&dir.join("dtnext-plugins.json"))?;
    Ok(config.doc["plugins"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, v)| {
            let enabled = if v.is_boolean() { v } else { &v["enabled"] };
            let label = catalog::label(id);
            json!({"id":id,"label":label,"enabled":enabled})
        })
        .collect())
}

#[derive(Serialize)]
struct Recovery {
    mode: &'static str,
    ids: Vec<&'static str>,
}

fn recovery(schema: &Value, config: &Config, storage: &Storage) -> Option<Recovery> {
    let active = catalog::active_modules(schema, &config.doc);
    if !active.is_empty() {
        return Some(Recovery {
            mode: "pause",
            ids: active,
        });
    }
    // 恢复范围只从同一安装、同一次停用的原始备份中推导。
    let (original, modules) = storage.paused(config)?;
    let ids = catalog::active_modules(schema, &original);
    (!ids.is_empty() && modules == ids.join(",")).then_some(Recovery {
        mode: "restore",
        ids,
    })
}

fn set_option(group: &mut Value, key: &str, value: Value) -> Result<()> {
    if let Some(enabled) = group.as_bool() {
        *group = json!({"enabled":enabled});
    }
    ensure!(
        group.is_null() || group.is_object(),
        "插件配置格式不支持编辑。"
    );
    group[key] = value;
    Ok(())
}

enum Change {
    Read,
    Unchanged,
    Option { undo: Value },
    Paused(Vec<&'static str>),
    Restored,
}

impl Change {
    fn response(&self) -> (&'static str, Option<&Value>) {
        match self {
            Self::Read => ("", None),
            Self::Unchanged => ("配置没有变化。", None),
            Self::Option { undo } => ("已保存，下次启动游戏时生效。", Some(undo)),
            Self::Paused(_) => ("已停用所列可选模块，下次启动生效，可在此恢复。", None),
            Self::Restored => ("已恢复此前暂停的模块，下次启动生效。", None),
        }
    }
}

fn edit(args: &Args, schema: &Value, config: &mut Config, storage: &Storage) -> Result<Change> {
    let value: Value = dtnext_json::from_str(args.req("ValueJson")?)?;
    if let Some(mode) = args.get("Recovery") {
        ensure!(
            args.get("PluginId").is_none() && args.get("Key").is_none(),
            "安全模式不能混合其他配置修改。"
        );
        let expected =
            recovery(schema, config, storage).context("恢复范围已变化，请重新读取插件列表。")?;
        ensure!(
            expected.mode == mode && value == json!(expected.ids),
            "恢复范围与预览不符，未改写。"
        );
        for &id in &expected.ids {
            set_option(
                &mut config.doc["plugins"][id],
                "enabled",
                json!(mode == "restore"),
            )?;
        }
        return Ok(if mode == "pause" {
            Change::Paused(expected.ids)
        } else {
            Change::Restored
        });
    }
    let id = args.req("PluginId")?;
    let key = args.req("Key")?;
    let rule = catalog::edit_rule(schema, id, key)?;
    let group = &mut config.doc["plugins"][id];
    let old = catalog::current(group, key, rule);
    if old == &value {
        return Ok(Change::Unchanged);
    }
    let undo = json!({"id":id, "key":key, "value":old});
    set_option(group, key, value)?;
    Ok(Change::Option { undo })
}

fn settings_data(args: &Args, storage: &Storage, tool: &Tool) -> Result<(Config, Change)> {
    let write = [
        "PluginId",
        "Key",
        "ValueJson",
        "Revision",
        "BackupDir",
        "Recovery",
    ]
    .iter()
    .any(|k| args.get(k).is_some());
    if !write {
        return Ok((Config::checked(&storage.path, tool)?, Change::Read));
    }
    with_plugin_lock(&storage.path, || {
        let mut config = storage.begin(args, tool)?;
        let change = edit(args, &tool.schema, &mut config, storage)?;
        let paused = match &change {
            Change::Unchanged => return Ok((config, change)),
            Change::Paused(ids) => Some(ids.join(",")),
            _ => None,
        };
        storage.commit(args.repo(), tool, &mut config, paused)?;
        Ok((config, change))
    })
}

pub(super) fn settings(args: &Args) -> Result<Value> {
    if args.flag("CheckOnly") {
        let dir = super::game(args)?;
        let path = dir.join("dtnext-plugins.json");
        ensure!(
            Config::read(&path)?.exists(),
            "没有插件配置文件，未创建或修改文件。"
        );
        let tool = Tool::plugins(args.repo())?;
        return Ok(json!({"status":"valid","validator":path_text(&tool.path),
            "config":path_text(&path),"groups":tool.validate(&path)?}));
    }
    let game =
        directory(args.req("GameDir")?).context("请先在「客户端」选择可验证的本机游戏目录。")?;
    ensure!(
        bridge_status(args.repo(), &game) == BridgeStatus::Registered,
        "当前游戏没有通过校验的客户端桥，不能读取或修改插件配置。"
    );
    let storage = Storage::new(&game, args.repo());
    let tool = Tool::plugins(args.repo())?;
    let (config, outcome) = settings_data(args, &storage, &tool)?;
    let (change, undo) = outcome.response();
    let preset = recovery(&tool.schema, &config, &storage);
    Ok(json!({
        "path": path_text(&game),
        "running": !os::processes("Arknights").is_empty(),
        "recovery": preset,
        "undo": undo,
        "rows": catalog::rows(&tool.schema, &config.doc),
        "revision": config.revision,
        "change": change,
    }))
}
