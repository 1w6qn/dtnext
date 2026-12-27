mod endpoint;
mod plan;

use crate::navigation::operations;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use contract_gen::Contracts;
use plan::{Mode, Plan};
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
    let contracts = Contracts::from_directory(Path::new("contracts"))?;
    let ops = operations()?;
    let plan = Plan::resolve(&options, &contracts, &ops)?;
    let mut registration =
        String::from("// 按目标文件合并片段。已有模块或处理器只作参考，避免重复注册。\n");
    plan.register_operation(&ops, &mut registration)?;
    let rules = plan
        .registered
        .map(|op| op.rule_path(&plan.action))
        .transpose()?
        .flatten()
        .unwrap_or_else(|| register_rules(&mut registration, &plan.domain, plan.group));
    let mut rule = format!("// {rules}\nuse dtnext_rules_core::prelude::*;\n");
    if let Some(id) = &plan.activity_id
        && (plan.mode == Mode::Window || !Path::new(&rules).is_file())
    {
        add_refresh(
            &mut registration,
            &mut rule,
            id,
            &plan.domain,
            &plan.operation,
        );
    }

    let mut draft = Draft::default();
    if plan.mode == Mode::Window {
        let prefix = format!("{}::", plan.domain);
        println!("按活动 ID 生成窗口和刷新骨架。提供完整路径可一并生成命令、绑定及策略。");
        for r in contracts
            .routes()
            .filter(|r| r.handler.is_some_and(|h| h.starts_with(&prefix)))
        {
            println!("  cargo xtask scaffold activity {}", r.path);
        }
    } else {
        let contract = endpoint::contract(&contracts, &plan, options.from.as_deref(), &mut draft)?;
        let domain = &plan.domain;
        let op = &plan.operation;
        if plan.mode == Mode::Ordinary {
            endpoint::render(&contract, domain, &plan.action, None, &mut rule)?;
            registration.push_str(&format!(
                "\n// {domain} 的 POST 共用 {op}。命令字段和结果字段按契约同名绑定，网络层无需逐项登记。\n"
            ));
        } else {
            let (net, policy) = register_binding(&mut registration, domain, plan.group, op)?;
            let binding =
                endpoint::render(&contract, domain, &plan.action, Some(&policy), &mut rule)?;
            draft
                .files
                .push(("binding.rs", format!("// {net}\n{binding}")));
        }
        plan.contract_notes(&mut registration);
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
    .unwrap_or_else(|| format!("{}_UPDATE", operation.strip_prefix("OP_").unwrap_or(operation)));
    let policy_file = format!("crates/dtnext-shard/src/{shard}.rs");
    if !fs::read_to_string(&policy_file)?.contains(&format!("const {policy}:")) {
        registration.push_str(&format!(
            r#"
// {policy_file}
pub const {policy}: crate::UpdatePolicy =
    crate::UpdatePolicy::ordinary(crate::persist::{operation}, "{domain} 内容包不可用");
"#
        ));
    }
    let policy = format!("dtnext_shard::{}::{policy}", shard.replace('/', "::"));
    Ok((net, policy))
}
