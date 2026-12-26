mod endpoint;

use crate::navigation::{OPERATIONS, operations};
use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use contract_gen::Contracts;
use regex::Regex;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(bin_name = "cargo xtask scaffold", no_binary_name = true)]
/// 预览单玩家普通写入骨架。新路径的协议须按客户端核对，生成物不会自动接入服务端
struct Options {
    #[command(subcommand)]
    target: Target,
    /// 新路径借用已实现 POST delta 端点的字段布局，已规划路径保留原请求、仅借用响应
    #[arg(long, global = true, value_name = "路径")]
    from: Option<String>,
    /// 分文件写入新目录，例如 tmp/act99side。目录已存在时拒绝写入
    #[arg(long, global = true, value_name = "新目录")]
    out: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Target {
    /// 从契约生成命令与规则。新域默认使用契约绑定，已有手写域保留独立适配
    Endpoint { path: String },
    /// 按 ID（如 act99side）生成活动窗口与刷新入口。给出完整端点路径时同时生成绑定
    Activity { id_or_path: String },
}

#[derive(Default)]
struct Draft {
    files: Vec<(&'static str, String)>,
}

impl Draft {
    fn emit(self, out: Option<PathBuf>) -> Result<()> {
        if let Some(dir) = out {
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::create_dir(&dir)
                .with_context(|| format!("请指定未使用的新目录 {}", dir.display()))?;
            for (name, source) in self.files {
                let path = dir.join(name);
                fs::write(&path, source)?;
                println!("{}", path.display());
            }
        } else {
            for (name, source) in self.files {
                println!("--- {name}\n{source}");
            }
        }
        Ok(())
    }
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = Options::parse_from(args);
    let (target, activity) = match &options.target {
        Target::Endpoint { path } => (path, false),
        Target::Activity { id_or_path } => (id_or_path, true),
    };
    let parts: Vec<_> = target.trim_start_matches('/').split('/').collect();
    for part in &parts {
        ensure!(
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "路径段须以英文字母开头，只能含字母、数字和下划线，收到 {part:?}"
        );
    }
    ensure!(activity || parts.len() >= 2, "请给出包含域和动作的端点路径");
    let path = format!("/{}", parts.join("/"));
    let contracts = Contracts::from_directory(Path::new("contracts"))?;
    let route = contracts
        .routes()
        .find(|r| r.path == path && r.method == "POST");
    ensure!(
        route.is_some() || !contracts.routes().any(|r| r.path == path),
        "只适用于鉴权的单玩家 POST delta 写入"
    );
    let bare_id = activity
        && (parts.len() == 1 || (route.is_none() && matches!(parts.as_slice(), ["activity", _])));
    ensure!(
        !bare_id || options.from.is_none(),
        "使用 --from 时请给出活动端点的完整路径"
    );
    let handler = route.as_ref().and_then(|r| r.handler?.split_once("::"));
    let stem = match parts.as_slice() {
        ["activity", id, ..] if bare_id || parts.len() >= 3 => *id,
        [first, ..] => *first,
        _ => unreachable!(),
    };
    let domain = handler
        .map(|(domain, _)| domain.to_string())
        .unwrap_or_else(|| snake(stem));
    let action = handler
        .map(|(_, action)| action.to_owned())
        .unwrap_or_else(|| snake(parts.last().unwrap()));
    let side = domain.starts_with("act") && domain.ends_with("side");
    let group = if side {
        Some("side_story")
    } else if activity {
        Some("events")
    } else {
        None
    };
    let ops = operations()?;
    let registered = ops
        .iter()
        .find(|op| op.domain.as_deref() == Some(domain.as_str()));
    ensure!(
        bare_id || !registered.is_some_and(|op| op.except.contains(&action)),
        "{path} 使用专用处理流程，请用 cargo xtask locate {path} 查看现有入口"
    );
    let prefix = format!("{domain}::");
    let has_handlers = contracts
        .routes()
        .any(|r| r.method == "POST" && r.handler.is_some_and(|h| h.starts_with(&prefix)));
    let automatic = !bare_id && (registered.is_some() || !has_handlers);
    let operation = if group.is_some() || automatic {
        domain.to_uppercase()
    } else {
        format!("{domain}_{action}").to_uppercase()
    };
    let mut draft = Draft::default();
    let mut registration =
        String::from("// 按目标文件合并片段。已有模块或处理器只作参考，避免重复注册。\n");
    let op = registered.map_or_else(|| format!("OP_{operation}"), |op| op.name.clone());
    let existing = ops.iter().find(|entry| entry.name == op);
    if registered.is_none() && (automatic || existing.is_none()) {
        let number = if let Some(existing) = existing {
            ensure!(existing.domain.is_none(), "{op} 已由其他写入域使用");
            registration.push_str(&format!(
                "\n// {OPERATIONS}，移入下表时删除原 {op} 常量，保留操作号\n"
            ));
            existing.number
        } else {
            registration.push_str(&format!("\n// {OPERATIONS}，合入前复核操作号未占用\n"));
            ops.iter()
                .map(|op| op.number)
                .max()
                .and_then(|n| n.checked_add(1))
                .context("无法推导下一操作号")?
        };
        if automatic {
            registration.push_str(&format!(
                "// 加入 ordinary_update_domains!\n{domain}: {op} = {number}, \"{domain} 内容包不可用\";\n"
            ));
        } else {
            registration.push_str(&format!("pub const {op}: u16 = {number};\n"));
        }
    }
    let rules = registered
        .map(|op| op.rule_path(&action))
        .transpose()?
        .flatten()
        .unwrap_or_else(|| register_rules(&mut registration, &domain, group));
    let mut rule = format!("// {rules}\nuse dtnext_rules_core::prelude::*;\n");
    if activity && (bare_id || !Path::new(&rules).is_file()) {
        let id = if side { domain.as_str() } else { stem };
        add_refresh(&mut registration, &mut rule, id, &domain, &op);
    }
    if bare_id {
        println!("按活动 ID 生成窗口和刷新骨架。提供完整路径可一并生成命令、绑定及策略。");
        for r in contracts
            .routes()
            .filter(|r| r.handler.is_some_and(|h| h.starts_with(&prefix)))
        {
            println!("  cargo xtask scaffold activity {}", r.path);
        }
    } else {
        let contract = endpoint::contract(
            &contracts,
            &path,
            route.as_ref(),
            options.from.as_deref(),
            &domain,
            &action,
            &mut draft,
        )?;
        if automatic {
            endpoint::render(&contract, &domain, &action, None, &mut rule)?;
            registration.push_str(&format!(
                "\n// {domain} 的 POST 共用 {op}。命令字段和结果字段按契约同名绑定，网络层无需逐项登记。\n"
            ));
        } else {
            let (net, policy) = register_binding(&mut registration, &domain, group, &operation)?;
            let binding = endpoint::render(&contract, &domain, &action, Some(&policy), &mut rule)?;
            draft
                .files
                .push(("binding.rs", format!("// {net}\n{binding}")));
        }
        if let Some(route) = route {
            registration.push_str(&format!(
                "\n// 已有契约位于 {}，请勿重复添加。\n",
                route.file.display()
            ));
            if !route.implemented {
                registration.push_str(
                    "// 保留已规划的请求。业务规则完成后将 activation.json 合入同一条契约。\n",
                );
            }
        } else {
            let manifest = match group {
                Some("side_story") => "contracts/endpoints/activity-side-stories.json",
                Some(_) => "contracts/endpoints/activity.json",
                None => "contracts/endpoints/ 对应领域清单",
            };
            registration.push_str(&format!("\n// 按服务码、客户端类型和抓包核对 contract.json，合入 {manifest}。\n// 完成业务规则后再将 activation.json 合并至同一条契约。\n"));
        }
        registration.push_str(
            "// 核对普通写入策略及 JSON 字段的领域类型，修改契约后运行 cargo xtask contract。\n",
        );
    }
    draft.files.push(("rules.rs", rule));
    draft.files.push(("registration.rs", registration));
    draft.emit(options.out)
}

fn register_rules(registration: &mut String, domain: &str, group: Option<&str>) -> String {
    let root = "crates/dtnext-rules/src";
    let (parent, path) = match group {
        Some(group) => (
            format!("{root}/activities/{group}.rs"),
            format!("{root}/activities/{group}/{domain}.rs"),
        ),
        None => (format!("{root}/lib.rs"), format!("{root}/{domain}.rs")),
    };
    if !Path::new(&path).is_file() {
        registration.push_str(&format!("\n// {parent}\npub mod {domain};\n"));
    }
    path
}

fn add_refresh(registration: &mut String, rule: &mut String, stem: &str, domain: &str, op: &str) {
    rule.push_str(&format!(
        r#"use dtnext_rules_core::activity::window::ActivityPeriod;

pub const ID: &str = "{stem}";

pub fn rewarding(package: &Package, now: i64) -> bool {{
    ActivityPeriod::Claim.is_open(package, ID, now)
}}

pub fn refresh(_state: &mut PlayerState, _package: &Package, _now: i64) -> RuleResult {{
    Err(RuleError::internal("TODO 核对 {stem} 周期、解锁与活动状态刷新"))
}}
"#
    ));
    registration.push_str(&format!(r#"
// 如需在线刷新，完成 refresh 后再加入 crates/dtnext-shard/src/activities/refresh.rs 的 refresh_personal_activities
self.refresh_open_activity(
    uid, now, {op}, rules::{domain}::rewarding, rules::{domain}::refresh,
)?;
"#));
}

fn register_binding(
    registration: &mut String,
    domain: &str,
    group: Option<&str>,
    operation: &str,
) -> Result<(String, String)> {
    let (parent, shard) = match group {
        Some("side_story") => ("bindings/side_story", "player_ops/side_story"),
        Some(_) => ("bindings", "player_ops/activity"),
        None => ("bindings", "player_ops"),
    };
    let net = format!("crates/dtnext-net/src/{parent}/{domain}.rs");
    let policy = if group.is_some() && Path::new(&net).is_file() {
        let source = fs::read_to_string(&net)?;
        Regex::new(r"PlayerUpdate::new\(\s*([A-Z][A-Z_0-9]*),")?
            .captures(&source)
            .map(|m| m[1].to_string())
    } else {
        registration.push_str(&format!(
            "\n// {domain} 已有手写处理器。用 cargo xtask locate 定位现有入口，按原有模块合并 binding.rs。\n"
        ));
        None
    }
    .unwrap_or_else(|| format!("{operation}_UPDATE"));
    let policy_file = format!("crates/dtnext-shard/src/{shard}.rs");
    if !fs::read_to_string(&policy_file)?.contains(&format!("const {policy}:")) {
        registration.push_str(&format!(
            r#"
// {policy_file}
pub const {policy}: crate::UpdatePolicy =
    crate::UpdatePolicy::ordinary(crate::persist::OP_{operation}, "{domain} 内容包不可用");
"#
        ));
    }
    let policy = format!("dtnext_shard::{}::{policy}", shard.replace('/', "::"));
    Ok((net, policy))
}

fn snake(s: &str) -> String {
    let mut name = String::new();
    let mut previous_lower = false;
    for c in s.chars() {
        if previous_lower && c.is_ascii_uppercase() {
            name.push('_');
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        name.push(c.to_ascii_lowercase());
    }
    name
}
