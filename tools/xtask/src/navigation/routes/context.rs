use super::{BTreeMap, BTreeSet, Contracts, File, Path, Report, Result, Route, Token};
use super::{Locations, ensure, find, function, source, trace, walk, word};
use source::StatePath;
use std::collections::VecDeque;

pub(super) fn collect(key: &str, report: &mut Report) -> Result<()> {
    let contracts = Contracts::from_directory(Path::new("contracts"))?;
    let route = find(&contracts, key)?;
    let mut locations = Locations::default();
    if let Some(route) = &route {
        let files = report.trace_paths(|chain| trace(route, chain, true, &mut locations))?;
        let (packages, dependents) = crate::check::package_impact(&files, false)?;
        for name in packages {
            report.add("package", name, "", 0);
        }
        for name in dependents {
            report.add("dependent", name, "", 0);
        }
        if report.findings.contains_key("rule") {
            if !report.findings.contains_key("read") && !report.findings.contains_key("write") {
                report
                    .notes
                    .push("未解析到分区读写，不能据此判定无状态变更。".into());
            }
            report.notes.push("状态线索覆盖规则入口或匹配分支、直接调用及同文件内可唯一定位的后续调用。动态路径、同名方法和跨模块转发需核对。".into());
        }
    } else {
        report
            .notes
            .push(format!("未登记契约 {key}，仅列相似端点供参考。"));
    }
    if route.as_ref().is_none_or(|r| !r.implemented) {
        report
            .checks
            .insert("cargo xtask check --plan contracts".into());
    }
    similar(&contracts, route.as_ref(), key, report, &mut locations)
}

fn similar(
    contracts: &Contracts,
    target: Option<&Route<'_>>,
    key: &str,
    report: &mut Report,
    locations: &mut Locations,
) -> Result<()> {
    let query = key
        .trim()
        .split_once(' ')
        .map_or(key.trim(), |(_, name)| name);
    let path = target.map_or(query, |r| r.path).trim_start_matches('/');
    let (parent, action) = path.rsplit_once('/').unwrap_or(("", path));
    let domain = target
        .and_then(|r| r.handler)
        .unwrap_or(query)
        .split_once("::")
        .map(|(d, _)| d);
    let mut hits = Vec::new();
    for candidate in contracts.routes().filter(|r| r.implemented) {
        if target.is_some_and(|r| r.path == candidate.path && r.method == candidate.method) {
            continue;
        }
        let path = candidate.path.trim_start_matches('/');
        let (group, name) = path.rsplit_once('/').unwrap_or(("", path));
        let rank = if !parent.is_empty() && parent == group {
            0
        } else if domain.is_some_and(|d| {
            candidate
                .handler
                .and_then(|h| h.split_once("::"))
                .is_some_and(|(other, _)| d == other)
        }) {
            1
        } else if action == name {
            2
        } else if target.is_some_and(|r| r.request.is_some() && r.request == candidate.request) {
            3
        } else {
            continue;
        };
        hits.push((rank, candidate));
    }
    ensure!(
        target.is_some() || !hits.is_empty(),
        "未找到端点 {key} 或同类实现，可用 examples 搜索关键词"
    );
    hits.sort_by_key(|(rank, candidate)| (*rank, candidate.path, candidate.method));
    for (_, candidate) in report.ranked("example", hits) {
        locations.add("example", &candidate, report)?;
    }
    Ok(())
}

struct Helper<'a> {
    file: &'a File,
    line: usize,
    params: &'a [Token],
    body: &'a [Token],
}

#[derive(Default)]
struct Module<'a> {
    helpers: BTreeMap<&'a str, Option<Helper<'a>>>,
    constants: BTreeMap<&'a str, &'a str>,
}

impl<'a> Module<'a> {
    fn index(&mut self, file: &'a File, tokens: &'a [Token]) {
        walk(tokens, "", &mut |ts, i, _| {
            if word(ts, i) == "const"
                && let Some((name, [value])) = source::binding(ts, i)
                && value.word.starts_with('"')
            {
                self.constants.insert(name, &value.word);
            }
            if word(ts, i) == "fn"
                && i + 2 < ts.len()
                && let Some(body) = function(&ts[i + 2..])
                && let Some(args) = ts[i + 2..].iter().find(|t| t.word == "(")
            {
                let helper = Helper {
                    file,
                    line: ts[i].line,
                    params: &args.inner,
                    body,
                };
                self.helpers
                    .entry(word(ts, i + 1))
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(helper));
            }
        });
    }

    // 仅代入返回单个路径数组的函数，保留无法静态求值的路径段。
    fn path(&self, arg: &[Token]) -> Option<String> {
        let mut params = BTreeMap::new();
        let values = match arg {
            [function, args] if args.word == "(" => {
                let helper = self.helpers.get(function.word.as_str())?.as_ref()?;
                for (param, actual) in helper
                    .params
                    .split(|t| t.word == ",")
                    .zip(args.inner.split(|t| t.word == ","))
                {
                    if let [value] = actual {
                        params.insert(word(param, 0), value.word.as_str());
                    }
                }
                helper.body
            }
            _ => arg,
        };
        let [token] = values else { return None };
        let parts = if token.word == "[" {
            &token.inner[..]
        } else {
            values
        };
        let mut path = Vec::new();
        for part in parts.split(|t| t.word == ",").filter(|s| !s.is_empty()) {
            let name = part.iter().map(|t| t.word.as_str()).collect::<String>();
            let key = params.get(name.as_str()).copied().unwrap_or(&name);
            let key = self.constants.get(key).copied().unwrap_or(key);
            if key.starts_with('"') {
                path.push(key.trim_matches('"').to_owned());
            } else if path.is_empty() {
                return None;
            } else {
                path.push(format!("{{{key}}}"));
            }
        }
        (!path.is_empty()).then(|| path.join("/"))
    }

    fn accesses(&self, file: &File, body: &[Token], name: &str, report: &mut Report) {
        let mut aliases = BTreeMap::new();
        walk(body, name, &mut |ts, i, scope| {
            if let Some((key, value)) = source::binding(ts, i) {
                aliases.insert(key, value);
            }
            let Some((kind, path)) = source::access(ts, i) else {
                return;
            };
            let path = match path {
                StatePath::Partition(partition) => partition.to_owned(),
                StatePath::Argument(args) => {
                    let args = &args[usize::from(word(args, 0) == "&")..];
                    let arg = match args {
                        [key] => aliases.get(key.word.as_str()).copied().unwrap_or(args),
                        _ => args,
                    };
                    let Some(path) = self.path(arg) else { return };
                    path
                }
            };
            report.add(
                kind,
                format!("{path}  {scope} · {}", ts[i].word),
                &file.path,
                ts[i].line,
            );
        });
    }
}

fn calls_in(body: &[Token], include_qualified: bool) -> Vec<&str> {
    let mut calls = Vec::new();
    let mut seen = BTreeSet::new();
    walk(body, "", &mut |ts, i, _| {
        let previous = word(ts, i.wrapping_sub(1));
        let name = word(ts, i);
        if word(ts, i + 1) == "("
            && !matches!(previous, "." | "fn")
            && (include_qualified || previous != ":" || word(ts, i.wrapping_sub(2)) != ":")
            && name.starts_with(char::is_lowercase)
            && seen.insert(name)
        {
            calls.push(name);
        }
    });
    calls
}

pub(super) fn rule_state(
    name: &str,
    body: &[Token],
    file: &File,
    tokens: &[Token],
    files: &[File],
    report: &mut Report,
) -> Result<()> {
    let prefix = match file
        .path
        .strip_suffix("lib.rs")
        .or_else(|| file.path.strip_suffix("mod.rs"))
    {
        Some(dir) => dir.to_owned(),
        None => format!("{}/", file.path.trim_end_matches(".rs")),
    };
    let calls = calls_in(body, true);
    let definitions: Vec<_> = calls.iter().map(|name| format!("fn {name}(")).collect();
    let mut module = Module::default();
    module.index(file, tokens);
    for child in files
        .iter()
        .filter(|f| f.path != file.path && f.path.starts_with(&prefix))
    {
        if definitions.iter().any(|needle| child.text.contains(needle)) {
            module.index(child, child.tokens()?);
        }
    }
    module.accesses(file, body, name, report);
    let mut pending = VecDeque::from(calls);
    let mut visited = BTreeSet::from([name]);
    while let Some(call) = pending.pop_front() {
        let Some(Some(helper)) = module.helpers.get(call) else {
            continue;
        };
        if !visited.insert(call) {
            continue;
        }
        report.add("definition", call, &helper.file.path, helper.line);
        module.accesses(helper.file, helper.body, call, report);
        for nested in calls_in(helper.body, false) {
            if let Some(Some(next)) = module.helpers.get(nested)
                && next.file.path == helper.file.path
            {
                pending.push_back(nested);
            }
        }
    }
    Ok(())
}
