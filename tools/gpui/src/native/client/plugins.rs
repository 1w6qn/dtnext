use super::{
    Args, backend, bridge, bridge_status, create_file, directory, os, path_text, resolve, same_path,
};
use crate::native::with_plugin_lock;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};

const MAX: u64 = 512 << 10;
const GAME: &str = "请在游戏内插件面板调整。";
const CONNECTION: &str = "请在启动台选择服务器。";
type Options = &'static [(&'static str, &'static str)];
// 仅列出允许离线编辑的字段。默认值与取值范围由当前桥工具提供。
const PLUGINS: &[(&str, &str, &str, Options)] = &[
    (
        "friend-login-time",
        "好友登录时间",
        "",
        &[
            ("showSeconds", "显示秒数"),
            ("dateFormat", "日期格式"),
            ("scanIntervalMs", "扫描间隔（毫秒）"),
        ],
    ),
    (
        "frame-rate",
        "帧率设置",
        "",
        &[("targetFps", "目标帧率"), ("disableVSync", "关闭垂直同步")],
    ),
    (
        "postprocess",
        "泛光后处理",
        "",
        &[("intensity", "泛光强度"), ("thresholdTenths", "阈值 × 10")],
    ),
    (
        "maa",
        "MAA 集成",
        "",
        &[
            ("copilotEnabled", "启用作业模块"),
            ("recruitOverlay", "显示公招建议"),
            ("fightTimes", "代理重复次数"),
            ("maaIntervalMs", "作业观察间隔（毫秒）"),
            ("maaWaitTimeoutSeconds", "单步等待上限（秒，0 为不限）"),
            ("maaAutoSquad", "自动开刷时按作业编队"),
            ("maaSquadIndex", "自动编队使用的队伍"),
            ("maaRunCount", "自动开刷次数"),
            ("fontSize", "公招字号"),
            ("maxRows", "公招推荐组数"),
            ("showCandidates", "显示候选干员"),
        ],
    ),
    (
        "stronghold-helper",
        "卫戍协议辅助",
        "",
        &[
            ("autoRefresh", "看板自动刷新"),
            ("refreshMs", "刷新间隔（毫秒）"),
            ("horizonSeconds", "推演时间上限（秒）"),
        ],
    ),
    ("battle", "战斗辅助", "", &[]),
    (
        "enemy-hp",
        "敌方血量",
        "",
        &[("fontSize", "字号"), ("scanIntervalMs", "扫描间隔（毫秒）")],
    ),
    (
        "enemy-inspector",
        "敌方详情",
        "",
        &[
            ("showRoute", "显示路线"),
            ("highlight", "高亮敌人"),
            ("refreshMs", "刷新间隔（毫秒）"),
            ("position", "面板位置"),
        ],
    ),
    (
        "battle-camera",
        "自由相机",
        "",
        &[("cameraSpeedPercent", "相机速度（%）")],
    ),
    ("battle-stats", "战斗统计", "", &[]),
    ("battle-buffs", "入场增益", "", &[]),
    ("battle-timeline", "帧存档", "", &[]),
    ("battle-tools", "战斗快捷键", GAME, &[]),
    ("battle-truth", "战斗记录", GAME, &[]),
    ("battle-rng", "随机序列", GAME, &[]),
    ("battle-training", "战斗训练", GAME, &[]),
    ("local-service", "本地游戏服务", CONNECTION, &[]),
    ("unity-log", "游戏日志", "", &[("level", "收集级别")]),
    ("network-monitor", "网络监控", GAME, &[]),
];

struct Config {
    doc: Value,
    bytes: Option<Vec<u8>>,
    revision: String,
}

fn read(path: &Path) -> Result<Config> {
    if let Some(custom) = std::env::var_os("DTNEXT_PLUGIN_CONFIG").filter(|s| !s.is_empty()) {
        ensure!(
            same_path(&std::path::absolute(custom)?, path),
            "客户端使用自定义插件配置路径，本页不会读取或改写该文件。"
        );
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config {
                doc: json!({"version":1,"plugins":{}}),
                bytes: None,
                revision: "default".into(),
            });
        }
        meta => ensure!(
            meta?.is_file() && os::plain(path),
            "插件配置不是可安全读取的普通 JSON。"
        ),
    }
    let bytes = backend::read_limit(path, MAX)?;
    let revision = format!("{:x}", Sha256::digest(&bytes));
    let doc: Value = dtnext_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .context("插件配置不是有效的 UTF-8 JSON，未改动配置。")?;
    ensure!(
        doc["version"] == 1 && doc["plugins"].is_object(),
        "插件配置不是 v1，未改文件。"
    );
    Ok(Config {
        doc,
        bytes: Some(bytes),
        revision,
    })
}

pub(super) fn summary(dir: &Path) -> Result<Vec<Value>> {
    let config = read(&dir.join("dtnext-plugins.json"))?;
    Ok(config.doc["plugins"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, v)| {
            let enabled = if v.is_boolean() { v } else { &v["enabled"] };
            let label = PLUGINS.iter().find(|entry| entry.0 == id).map_or(id.as_str(), |entry| entry.1);
            json!({"id":id,"label":label,"enabled":enabled})
        })
        .collect())
}

fn validate(cli: &Path, path: &Path) -> Result<usize> {
    bridge::output(cli, &["plugin-config", "--check", &path_text(path)], true)
        .ok()
        .and_then(|b| dtnext_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["plugins"].as_object().map(|p| p.len()))
        .context("插件配置未通过客户端桥的校验，未改写配置。")
}

fn supported(rule: &Value) -> bool {
    matches!(rule["type"].as_str(), Some("bool" | "int" | "enum"))
}

fn current<'a>(group: &'a Value, key: &str, rule: &'a Value) -> &'a Value {
    if group.is_boolean() && key == "enabled" {
        group
    } else {
        group.get(key).unwrap_or(&rule["default"])
    }
}

fn rows(schema: &Value, config: &Config) -> Vec<Value> {
    let mut rows = Vec::new();
    for &(id, label, explanation, options) in PLUGINS {
        let group = &schema["plugins"][id];
        if group["enabled"]["type"] != "bool" {
            continue;
        }
        let section = if id == "battle"
            || schema["battleChildren"]
                .as_array()
                .is_some_and(|children| children.iter().any(|c| c["id"] == id))
        {
            "battle"
        } else if matches!(id, "local-service" | "unity-log" | "network-monitor") {
            "diagnostics"
        } else {
            "general"
        };
        let fields: Vec<_> = group
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(key, rule)| {
                if !supported(rule) {
                    return None;
                }
                let label = if key == "enabled" {
                    None
                } else {
                    Some(options.iter().find(|(k, _)| *k == key)?.1)
                };
                let value = current(&config.doc["plugins"][id], key, rule);
                Some(json!({"key":key,"label":label,"value":value,"rule":rule}))
            })
            .collect();
        rows.push(json!({"id":id,"label":label,"section":section,"fields":fields,"explanation":explanation}));
    }
    rows
}

fn active_modules(schema: &Value, doc: &Value) -> Vec<&'static str> {
    [
        "friend-login-time",
        "frame-rate",
        "postprocess",
        "maa",
        "stronghold-helper",
        "battle",
    ]
    .into_iter()
    .filter(|&id| {
        let rule = &schema["plugins"][id]["enabled"];
        rule["type"] == "bool" && current(&doc["plugins"][id], "enabled", rule) == true
    })
    .collect()
}

fn pause_receipt(path: &Path, backup: &Path) -> Result<std::path::PathBuf> {
    ensure!(
        backup.is_dir() && os::plain(backup) && backup.canonicalize()? == backup,
        "插件配置备份目录不安全，未改写。"
    );
    let dir = path.parent().context("插件目录无效")?;
    let digest = Sha256::digest(path_text(dir).to_uppercase().as_bytes());
    Ok(backup.join(format!("paused-{digest:x}.json")))
}

fn recovery(schema: &Value, config: &Config, path: &Path, backup: &Path) -> Option<Value> {
    let active = active_modules(schema, &config.doc);
    if !active.is_empty() {
        return Some(json!({"mode":"pause","ids":active}));
    }
    // 仅允许恢复同一安装、同一次停用的模块，范围从校验过的原配置重新推导。
    let receipt = pause_receipt(path, backup).ok()?;
    if !os::plain(&receipt) {
        return None;
    }
    let receipt = backend::read_json(&receipt, 2048).ok()?;
    if receipt["version"] != 1 || receipt["after"] != config.revision {
        return None;
    }
    let before = receipt["before"].as_str()?;
    let doc = if before == "default" {
        json!({"version":1,"plugins":{}})
    } else {
        if !backend::hex64(before) {
            return None;
        }
        let file = backup.join(format!("plugins-{before}.json"));
        if !os::plain(&file) {
            return None;
        }
        let bytes = backend::read_limit(&file, MAX).ok()?;
        if format!("{:x}", Sha256::digest(&bytes)) != before {
            return None;
        }
        dtnext_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)).ok()?
    };
    if doc["version"] != schema["version"] || !doc["plugins"].is_object() {
        return None;
    }
    let ids = active_modules(schema, &doc);
    (!ids.is_empty() && receipt["modules"] == ids.join(","))
        .then(|| json!({"mode":"restore","ids":ids}))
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

fn save(
    args: &Args,
    path: &Path,
    cli: &Path,
    schema: &Value,
) -> Result<(&'static str, Option<Value>)> {
    let value: Value = dtnext_json::from_str(args.req("ValueJson")?)?;
    let revision = args.req("Revision")?;
    let backup = args.repo().join("run/native-gpui/plugin-backups");
    ensure!(
        (revision == "default" || backend::hex64(revision))
            && same_path(Path::new(args.req("BackupDir")?), &backup),
        "插件配置请求无效。"
    );
    ensure!(
        os::processes("Arknights").is_empty(),
        "请先退出游戏，未改动插件配置。"
    );
    let mut before = read(path)?;
    ensure!(
        before.revision == revision,
        "配置已变化。请重新读取插件列表再修改。"
    );

    backend::subdirs(args.repo(), &["run", "native-gpui", "plugin-backups"])?;
    let receipt = pause_receipt(path, &backup)?;
    let mut paused = None;
    let result = if let Some(mode) = args.get("Recovery") {
        ensure!(
            args.get("PluginId").is_none() && args.get("Key").is_none(),
            "安全模式不能混合其他配置修改。"
        );
        let expected = recovery(schema, &before, path, &backup)
            .context("恢复范围已变化，请重新读取插件列表。")?;
        ensure!(
            expected["mode"] == mode && expected["ids"] == value,
            "恢复范围与预览不符，未改写。"
        );
        let ids: Vec<String> = serde_json::from_value(value)?;
        for id in &ids {
            set_option(
                &mut before.doc["plugins"][id],
                "enabled",
                json!(mode == "restore"),
            )?;
        }
        if mode == "pause" {
            paused = Some(ids.join(","));
            ("已停用所列可选模块，下次启动生效，可在此恢复。", None)
        } else {
            ("已恢复此前暂停的模块，下次启动生效。", None)
        }
    } else {
        let id = args.req("PluginId")?;
        let key = args.req("Key")?;
        ensure!(
            PLUGINS
                .iter()
                .any(|&(plugin, _, hint, options)| plugin == id
                    && hint.is_empty()
                    && (key == "enabled" || options.iter().any(|&(k, _)| k == key))),
            "只能修改本页列出的插件选项。"
        );
        let rule = &schema["plugins"][id][key];
        ensure!(
            schema["plugins"][id]["enabled"]["type"] == "bool" && supported(rule),
            "当前客户端桥不支持此选项。"
        );
        let group = &mut before.doc["plugins"][id];
        let old = current(group, key, rule);
        if old == &value {
            return Ok(("配置没有变化。", None));
        }
        let undo = json!({"id":id, "key":key, "value":old});
        set_option(group, key, value)?;
        ("已保存，下次启动游戏时生效。", Some(undo))
    };
    ensure!(
        dtnext_json::fits_depth(&before.doc, 100),
        "插件配置嵌套层数超过上限。"
    );
    let bytes = serde_json::to_vec_pretty(&before.doc)?;
    ensure!(bytes.len() as u64 <= MAX, "插件配置超过大小上限。");
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("插件目录无效")?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    validate(cli, temp.path())?;
    if let Some(original) = &before.bytes {
        ensure!(
            backup.is_dir() && os::plain(&backup),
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
    }

    if let Some(ids) = paused {
        ensure!(
            !receipt.try_exists()?
                || (receipt.is_file() && os::plain(&receipt) && receipt.metadata()?.len() <= 2048),
            "无法验证安全模式回执，未改写。"
        );
        let after = format!("{:x}", Sha256::digest(&bytes));
        crate::native::atomic(
            &receipt,
            &serde_json::to_vec(
                &json!({"version":1,"before":revision,"after":after,"modules":ids}),
            )?,
        )?;
    }
    ensure!(
        os::processes("Arknights").is_empty() && read(path)?.revision == revision,
        "配置或客户端状态已变化，未改写。"
    );
    if before.bytes.is_some() {
        temp.persist(path)
    } else {
        temp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    Ok(result)
}

pub(super) fn settings(args: &Args) -> Result<Value> {
    if args.flag("CheckOnly") {
        let dir = super::game(args)?;
        let path = dir.join("dtnext-plugins.json");
        ensure!(
            read(&path)?.bytes.is_some(),
            "没有插件配置文件，未创建或修改文件。"
        );
        let (cli, _) = resolve(args.repo(), &dir, "plugins")?;
        return Ok(json!({"status":"valid","validator":path_text(&cli),
            "config":path_text(&path),"groups":validate(&cli,&path)?}));
    }
    let game = directory(args.req("GameDir")?)
        .context("请先在「客户端」选择可验证的本机游戏目录。")?;
    ensure!(
        bridge_status(args.repo(), &game) == "registered",
        "当前游戏没有通过校验的客户端桥，不能读取或修改插件配置。"
    );
    let path = game.join("dtnext-plugins.json");
    let (cli, schema) = resolve(args.repo(), &game, "plugins")?;
    let mut config = read(&path)?;
    if config.bytes.is_some() {
        validate(&cli, &path)?;
    }
    let (change, undo) = if [
        "PluginId",
        "Key",
        "ValueJson",
        "Revision",
        "BackupDir",
        "Recovery",
    ]
    .iter()
    .any(|k| args.get(k).is_some())
    {
        let changed = with_plugin_lock(&path, || save(args, &path, &cli, &schema))?;
        config = read(&path)?;
        changed
    } else {
        ("", None)
    };
    let preset = recovery(
        &schema,
        &config,
        &path,
        &args.repo().join("run/native-gpui/plugin-backups"),
    );
    Ok(
        json!({"path":path_text(&game),"running":!os::processes("Arknights").is_empty(),
        "recovery":preset,"undo":undo,"rows":rows(&schema,&config),"revision":config.revision,"change":change}),
    )
}
