use super::{Contracts, Options, Target};
use crate::navigation::{OPERATIONS, Operation};
use anyhow::{Context, Result, ensure};
use contract_gen::Route;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Window,
    Ordinary,
    Manual,
}

pub(super) struct Plan<'a> {
    pub path: String,
    pub route: Option<Route<'a>>,
    pub domain: String,
    pub action: String,
    pub group: Option<&'static str>,
    pub activity_id: Option<String>,
    pub mode: Mode,
    pub operation: String,
    pub registered: Option<&'a Operation>,
}

impl<'a> Plan<'a> {
    pub(super) fn resolve(
        options: &Options,
        contracts: &'a Contracts,
        ops: &'a [Operation],
    ) -> Result<Self> {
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
        let route = contracts
            .routes()
            .find(|r| r.path == path && r.method == "POST");
        ensure!(
            route.is_some() || !contracts.routes().any(|r| r.path == path),
            "只适用于鉴权的单玩家 POST delta 写入"
        );
        let bare_id = activity
            && (parts.len() == 1
                || (route.is_none() && matches!(parts.as_slice(), ["activity", _])));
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
            .or_else(|| {
                if bare_id {
                    return None;
                }
                let parent = path.rsplit_once('/')?.0;
                let mut siblings = contracts
                    .routes()
                    .filter(|r| r.method == "POST")
                    .filter(|r| r.path.rsplit_once('/').is_some_and(|(p, _)| p == parent))
                    .filter_map(|r| Some(r.handler?.split_once("::")?.0));
                let domain = siblings.next()?;
                (ops.iter().any(|op| op.domain.as_deref() == Some(domain))
                    && siblings.all(|other| other == domain))
                .then(|| domain.to_owned())
            })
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
        let registered = ops
            .iter()
            .find(|op| op.domain.as_deref() == Some(domain.as_str()));
        let prefix = format!("{domain}::");
        let has_handlers = contracts
            .routes()
            .any(|r| r.method == "POST" && r.handler.is_some_and(|h| h.starts_with(&prefix)));
        let mode = if bare_id {
            Mode::Window
        } else if registered.is_some() || !has_handlers {
            Mode::Ordinary
        } else {
            Mode::Manual
        };
        let operation = if let Some(op) = registered {
            op.name.clone()
        } else if group.is_some() || mode == Mode::Ordinary {
            format!("OP_{}", domain.to_uppercase())
        } else {
            format!("OP_{domain}_{action}").to_uppercase()
        };
        let activity_id = activity.then(|| {
            if side {
                domain.clone()
            } else {
                stem.to_owned()
            }
        });
        Ok(Self {
            path,
            route,
            domain,
            action,
            group,
            activity_id,
            mode,
            operation,
            registered,
        })
    }

    pub(super) fn register_operation(
        &self,
        ops: &[Operation],
        registration: &mut String,
    ) -> Result<()> {
        if self.registered.is_some() {
            return Ok(());
        }
        let op = &self.operation;
        let domain = &self.domain;
        let existing = ops.iter().find(|entry| entry.name == *op);
        if self.mode != Mode::Ordinary && existing.is_some() {
            return Ok(());
        }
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
        if self.mode == Mode::Ordinary {
            registration.push_str(&format!(
                "// 加入 ordinary_update_domains!\n{domain}: {op} = {number}, \"{domain} 内容包不可用\";\n"
            ));
        } else {
            registration.push_str(&format!(
                "// 加入 operations!\npub const {op}: u16 = {number};\n"
            ));
        }
        Ok(())
    }

    pub(super) fn contract_notes(&self, registration: &mut String) {
        if let Some(route) = &self.route {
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
            let manifest = match self.group {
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
