mod bindings;
mod context;
mod rules;
mod shard;

use super::source::{self, File, Token, walk, word};
use super::{BTreeMap, BTreeSet, Path, Report, Result, ensure};
use anyhow::Context;
use contract_gen::{Contracts, Route};
pub(crate) use rules::rule_path;
use std::fs;

// 同一清单的相似端点共享一次行号索引。源文件按 path 字段定位，路径不存在时只显示文件。
#[derive(Default)]
struct Locations(BTreeMap<String, BTreeMap<String, usize>>);

impl Locations {
    fn add(&mut self, kind: &'static str, route: &Route<'_>, report: &mut Report) -> Result<()> {
        let path = route.file.to_string_lossy().replace('\\', "/");
        let lines = match self.0.entry(path.clone()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut lines = BTreeMap::new();
                for (index, line) in fs::read_to_string(route.file)?.lines().enumerate() {
                    let Some((_, rest)) = line.split_once("\"path\"") else {
                        continue;
                    };
                    let Some(rest) = rest.trim_start().strip_prefix(':') else {
                        continue;
                    };
                    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<String>();
                    if let Some(Ok(name)) = values.next() {
                        lines.entry(name).or_insert(index + 1);
                    }
                }
                entry.insert(lines)
            }
        };
        let line = lines.get(route.path).copied().unwrap_or_default();
        let detail = format!(
            "{} {}  {}  {} → {}  {}",
            route.method,
            route.path,
            route.handler.unwrap_or("未实现"),
            route.request.unwrap_or("—"),
            route.response,
            route.envelope
        );
        report.add(kind, detail, &path, line);
        Ok(())
    }
}

pub(super) fn examples(keyword: &str, report: &mut Report) -> Result<()> {
    let keyword = keyword.trim().to_lowercase();
    ensure!(!keyword.is_empty(), "请指定关键词");
    let contracts = Contracts::from_directory(Path::new("protocol"))?;
    let mut sources = Locations::default();
    let mut hits = contracts
        .routes()
        .filter(|r| r.implemented)
        .filter_map(|r| {
            let rank = [r.path, r.service, r.handler?, r.request.unwrap_or("")]
                .into_iter()
                .filter_map(|s| s.to_lowercase().find(&keyword).map(|at| (at, s.len())))
                .min()?;
            Some((rank, r))
        })
        .collect::<Vec<_>>();
    hits.sort_by_key(|(rank, _)| *rank);
    ensure!(!hits.is_empty(), "未找到匹配 {keyword} 的已实现端点");
    for (_, route) in report.ranked("contract", hits) {
        sources.add("contract", &route, report)?;
    }
    Ok(())
}

fn endpoint_key(key: &str) -> (&str, &str) {
    let key = key.trim();
    key.split_once(' ').unwrap_or(("", key))
}

fn find<'a>(contracts: &'a Contracts, key: &str) -> Result<Option<Route<'a>>> {
    let (method, name) = endpoint_key(key);
    let mut matches = contracts.routes().filter(|r| {
        (method.is_empty() || r.method.eq_ignore_ascii_case(method))
            && (r.path == name
                || r.service.trim_start_matches('/') == name.trim_start_matches('/')
                || r.handler == Some(name))
    });
    let route = matches.next();
    ensure!(
        matches.next().is_none(),
        "多个端点匹配 {key}，请用带方法的路径，如 \"POST /...\""
    );
    Ok(route)
}

pub(super) fn locate(key: &str, report: &mut Report) -> Result<()> {
    let contracts = Contracts::from_directory(Path::new("protocol"))?;
    let route = find(&contracts, key)?
        .with_context(|| format!("未找到端点 {key}，可用 examples 搜索关键词"))?;
    trace(&route, report, false, &mut Locations::default())
}

pub(super) fn context(key: &str, report: &mut Report) -> Result<()> {
    context::collect(key, report)
}

fn trace(
    route: &Route<'_>,
    report: &mut Report,
    with_state: bool,
    locations: &mut Locations,
) -> Result<()> {
    locations.add("contract", route, report)?;
    let Some((domain, action)) = route.handler.and_then(|h| h.split_once("::")) else {
        report.notes.push("契约尚无处理器。".into());
        return Ok(());
    };
    let mut trace = Trace::default();
    let operations = source::operations()?;
    if let Some(op) = operations.iter().find(|op| op.domain.as_deref() == Some(domain)) {
        let binding = "engine/net/src/server/bindings/ordinary.rs";
        let line = fs::read_to_string(binding)?
            .lines()
            .position(|s| s.contains("for_each_delta_handler!($domain, emit)"))
            .map_or(0, |i| i + 1);
        report.add(
            "handler",
            format!("{domain}::{action} · 契约绑定"),
            binding,
            line,
        );
        let command = route.variant.context("契约缺少动作类型")?;
        report.add(
            "command",
            format!("PlayerUpdate → {domain}::{command}"),
            binding,
            line,
        );
        report.add(
            "policy",
            format!("{domain} → UpdatePolicy::ordinary"),
            source::OPERATIONS,
            op.line,
        );
        if with_state {
            report.notes.push(format!(
                "{domain} 的普通写入从契约生成转发和响应编码。新增同类动作只需补契约、同名规则及其命令类型，再运行 cargo xtask contract。"
            ));
        }
        trace.updates.insert(op.name.clone());
        trace.operations.insert(op.name.clone());
        trace.rules.push(format!("{domain}::{action}"));
    } else {
        let handler = handler_path(domain)?;
        let mut roots = vec!["engine/net/src/server"];
        if let Some(path) = handler.as_deref() {
            roots.push(path);
        }
        let net = source::files(&roots, &[])?;
        for file in &net {
            let own = handler.as_deref() == Some(&file.path);
            if own || (file.text.contains(domain)
                && file.text.contains(action)
                && (file.text.contains("commands!") || file.text.contains("bind_update!")))
            {
                trace.handler(file, own, route, domain, action, report)?;
            }
        }
        trace.update_policies(&net, report)?;
    }
    if !report.findings.contains_key("handler") {
        report
            .notes
            .push("处理器由间接绑定生成或未定位到，请按契约处理器名核对。".into());
    }
    let bound_action = trace
        .variants
        .get("Action")
        .filter(|actions| actions.len() == 1)
        .and_then(|actions| actions.first().cloned());
    let variant = bound_action.as_deref().or(route.variant);
    trace.shard(report, variant)?;
    for op in operations
        .iter()
        .filter(|op| trace.operations.contains(&op.name))
    {
        report.add(
            "operation",
            format!("{} = {}", op.name, op.number),
            source::OPERATIONS,
            op.line,
        );
    }
    trace.rules(report, variant, with_state)?;
    if !report.findings.contains_key("rule") {
        report
            .notes
            .push("未解析到直接业务规则，手写处理器或间接调用需沿上述入口确认。".into());
        if report.findings.contains_key("command") || report.findings.contains_key("shard") {
            report
                .checks
                .insert("cargo xtask check --plan dtnext-shard".into());
        } else if report.findings.contains_key("handler") {
            report
                .checks
                .insert("cargo xtask check --plan dtnext-net".into());
        }
    }
    if trace.operations.len() > 1 || trace.policies.len() > 1 {
        report
            .notes
            .push("共享分发函数含多个分支，列出候选操作或提交入口，请按动作核对。".into());
    }
    Ok(())
}

#[derive(Default)]
struct Trace {
    commands: BTreeSet<String>,
    command_modules: BTreeMap<String, String>,
    variants: BTreeMap<String, BTreeSet<String>>,
    requests: BTreeSet<String>,
    methods: BTreeSet<(String, Option<String>)>,
    rules: Vec<String>,
    operations: BTreeSet<String>,
    policies: BTreeSet<String>,
    refreshes: BTreeSet<String>,
    write_inputs: BTreeMap<String, BTreeSet<String>>,
    updates: BTreeSet<String>,
}

fn exports(ts: &[Token], include_restricted: bool) -> BTreeMap<String, String> {
    export_entries(ts, include_restricted).into_iter().collect()
}

fn export_entries(ts: &[Token], include_restricted: bool) -> Vec<(String, String)> {
    let mut names = Vec::new();
    for (i, token) in ts.iter().enumerate() {
        if token.word != "pub" {
            continue;
        }
        let keyword = match word(ts, i + 1) {
            "(" if !include_restricted => continue,
            "(" => i + 2,
            _ => i + 1,
        };
        if word(ts, keyword) != "use" {
            continue;
        }
        let item = statement(&ts[keyword + 1..]);
        let (prefix, entries) = match item {
            [prefix @ .., group] if group.word == "{" => (prefix, group.inner.as_slice()),
            _ => (&[][..], item),
        };
        for entry in entries.split(|t| t.word == ",") {
            let (target, name) = match entry {
                [target @ .., keyword, alias] if keyword.word == "as" => (target, alias),
                [.., name] if name.word != "*" => (entry, name),
                _ => continue,
            };
            let path = prefix
                .iter()
                .chain(target)
                .map(|t| t.word.as_str())
                .collect();
            names.push((name.word.clone(), path));
        }
    }
    names
}

pub(crate) fn handler_path(domain: &str) -> Result<Option<String>> {
    let path = "engine/net/src/server/dispatch.rs";
    let handlers = File::new(path, fs::read_to_string(path)?);
    let bindings = handlers
        .tokens()?
        .windows(3)
        .find(|ts| word(ts, 0) == "mod" && word(ts, 1) == "bindings" && word(ts, 2) == "{")
        .context("找不到网络层的 bindings 模块")?;
    let Some(target) = exports(&bindings[2].inner, true).remove(domain) else {
        return Ok(None);
    };
    let module = target.trim_start_matches("crate::").replace("::", "/");
    let file = format!("engine/net/src/{module}.rs");
    Ok(Path::new(&file).is_file().then_some(file))
}

fn statement(ts: &[Token]) -> &[Token] {
    &ts[..ts.iter().position(|t| t.word == ";").unwrap_or(ts.len())]
}

fn function(ts: &[Token]) -> Option<&[Token]> {
    statement(ts)
        .iter()
        .find(|t| t.word == "{")
        .map(|body| body.inner.as_slice())
}

fn walk_calls<'a>(body: &'a [Token], mut visit: impl FnMut(&'a [Token], usize)) {
    walk(body, "", &mut |ts, i, _| {
        if word(ts, i + 1) == "("
            && ts[i].word.starts_with(char::is_lowercase)
            && word(ts, i.wrapping_sub(1)) != "."
        {
            visit(ts, i);
        }
    });
}

// 动作来自绑定表达式或契约。找不到对应分支时保留函数入口。
fn action_arm<'a>(
    body: &'a [Token],
    variant: Option<&str>,
    file: &File,
    report: &mut Report,
) -> Option<&'a [Token]> {
    let variant = variant?;
    let mut found = None;
    walk(body, "", &mut |ts, i, _| {
        if word(ts, i) != "match" {
            return;
        }
        let action = if word(ts, i + 2) == "." { i + 3 } else { i + 1 };
        if word(ts, action) != "action" || word(ts, action + 1) != "{" {
            return;
        }
        if let Some((line, arm)) = variant_arm(&ts[action + 1].inner, "Action", variant) {
            let scope = if arm.len() == 1 && word(arm, 0) != "{" { body } else { arm };
            found = Some((line, scope));
        }
    });
    let (line, arm) = found?;
    report.add("branch", format!("Action::{variant}"), &file.path, line);
    Some(arm)
}

fn variant_arm<'a>(arms: &'a [Token], family: &str, variant: &str) -> Option<(usize, &'a [Token])> {
    for (j, t) in arms.iter().enumerate() {
        if t.word != variant || j < 3 || word(arms, j - 3) != family {
            continue;
        }
        let mut n = j + 1 + usize::from(matches!(word(arms, j + 1), "{" | "("));
        while word(arms, n) == "|" && word(arms, n + 1) == family {
            n += 5 + usize::from(matches!(word(arms, n + 5), "{" | "("));
        }
        if word(arms, n) != "=" || word(arms, n + 1) != ">" {
            continue;
        }
        let expr = &arms[n + 2..];
        let len = if word(expr, 0) == "{" {
            1
        } else {
            expr.iter().position(|t| t.word == ",").unwrap_or(expr.len())
        };
        return Some((t.line, &expr[..len]));
    }
    None
}

fn path(ts: &[Token], i: usize) -> String {
    let mut start = i;
    while start >= 3 && word(ts, start - 1) == ":" && word(ts, start - 2) == ":" {
        start -= 3;
    }
    ts[start..=i]
        .iter()
        .step_by(3)
        .map(|t| t.word.as_str())
        .collect::<Vec<_>>()
        .join("::")
}
