mod context;

use super::source::{self, File, Token, walk, word};
use super::{BTreeMap, BTreeSet, Path, Report, Result, ensure};
use anyhow::Context;
use contract_gen::{Contracts, Route};
use std::fs;

fn contract(
    kind: &'static str,
    route: &Route<'_>,
    report: &mut Report,
    sources: &mut BTreeMap<String, String>,
) -> Result<()> {
    let path = route.file.to_string_lossy().replace('\\', "/");
    if !sources.contains_key(&path) {
        sources.insert(path.clone(), fs::read_to_string(route.file)?);
    }
    let key = format!("\"{}\"", route.path);
    let line = sources[&path]
        .lines()
        .position(|s| s.contains("\"path\"") && s.contains(&key));
    let detail = format!(
        "{} {}  {}  {} → {}  {}",
        route.method,
        route.path,
        route.handler.unwrap_or("未实现"),
        route.request.unwrap_or("—"),
        route.response,
        route.envelope
    );
    report.add(kind, detail, &path, line.map_or(0, |n| n + 1));
    Ok(())
}

pub(super) fn examples(keyword: &str, report: &mut Report) -> Result<()> {
    let keyword = keyword.trim().to_lowercase();
    ensure!(!keyword.is_empty(), "请指定关键词");
    let contracts = Contracts::from_directory(Path::new("contracts"))?;
    let mut sources = BTreeMap::new();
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
    for (_, route) in hits {
        contract("contract", &route, report, &mut sources)?;
    }
    Ok(())
}

fn find<'a>(contracts: &'a Contracts, key: &str) -> Result<Option<Route<'a>>> {
    let (method, name) = key.trim().split_once(' ').unwrap_or(("", key.trim()));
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
    let contracts = Contracts::from_directory(Path::new("contracts"))?;
    let route = find(&contracts, key)?
        .with_context(|| format!("未找到端点 {key}，可用 examples 搜索关键词"))?;
    trace(&route, report, false)
}

pub(super) fn context(key: &str, report: &mut Report) -> Result<()> {
    context::collect(key, report)
}

fn trace(route: &Route<'_>, report: &mut Report, with_state: bool) -> Result<()> {
    contract("contract", route, report, &mut BTreeMap::new())?;
    let Some((domain, action)) = route.handler.and_then(|h| h.split_once("::")) else {
        report.notes.push("契约尚无处理器。".into());
        return Ok(());
    };
    let mut trace = Trace::default();
    let operations = source::operations()?;
    if let Some(op) = operations
        .iter()
        .find(|op| op.domain.as_deref() == Some(domain) && !op.except.iter().any(|name| name == action))
    {
        let binding = "crates/dtnext-net/src/bindings/ordinary.rs";
        let line = fs::read_to_string(binding)?
            .lines()
            .position(|s| s.contains("for_each_delta_handler!"))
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
        let net = source::files(
            &[
                "crates/dtnext-net/src/server",
                "crates/dtnext-net/src/bindings",
            ],
            &[],
        )?;
        for file in net.iter().filter(|f| {
            f.path.ends_with(&format!("/{domain}.rs"))
                || (f.text.contains(domain)
                    && f.text.contains(action)
                    && f.text.contains("commands!"))
        }) {
            trace.handler(file, route, domain, action, report)?;
        }
        trace.update_policies(&net, report)?;
    }
    if !report.findings.contains_key("handler") {
        report
            .notes
            .push("处理器由间接绑定生成或未定位到，请按契约处理器名核对。".into());
    }
    trace.shard(report, route.variant)?;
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
    let bound_action = trace
        .variants
        .get("Action")
        .filter(|actions| !trace.updates.is_empty() && actions.len() == 1)
        .and_then(|actions| actions.first());
    trace.rules(
        report,
        bound_action.map(String::as_str).or(route.variant),
        with_state,
    )?;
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
    updates: BTreeSet<String>,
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

// 动作来自绑定表达式或契约。找不到对应分支时保留函数入口。
fn action_arm<'a>(body: &'a [Token], variant: &str) -> Option<(usize, &'a [Token])> {
    let mut found = None;
    walk(body, "", &mut |ts, i, _| {
        if word(ts, i) != "match" {
            return;
        }
        let action = if word(ts, i + 2) == "." { i + 3 } else { i + 1 };
        if word(ts, action) != "action" || word(ts, action + 1) != "{" {
            return;
        }
        let arms = &ts[action + 1].inner;
        for (j, t) in arms.iter().enumerate() {
            if t.word != variant || j < 3 || word(arms, j - 3) != "Action" {
                continue;
            }
            let mut n = j + 1 + usize::from(matches!(word(arms, j + 1), "{" | "("));
            while word(arms, n) == "|" && word(arms, n + 1) == "Action" {
                n += 5;
            }
            if word(arms, n) != "=" || word(arms, n + 1) != ">" {
                continue;
            }
            let expr = &arms[n + 2..];
            let len = if word(expr, 0) == "{" {
                1
            } else {
                expr.iter()
                    .position(|t| t.word == ",")
                    .unwrap_or(expr.len())
            };
            let scope = if len == 1 && word(expr, 0) != "{" {
                body
            } else {
                &expr[..len]
            };
            found = Some((t.line, scope));
        }
    });
    found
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

fn exports(file: &File) -> Result<BTreeMap<String, String>> {
    let mut names = BTreeMap::new();
    let ts = file.tokens()?;
    for (i, token) in ts.iter().enumerate() {
        if token.word != "pub" || word(&ts, i + 1) != "use" {
            continue;
        }
        let item = statement(&ts[i + 2..]);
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
            let path = prefix.iter().chain(target).map(|t| t.word.as_str()).collect();
            names.insert(name.word.clone(), path);
        }
    }
    Ok(names)
}

const RULES: &str = "crates/dtnext-rules/src";

fn rule_exports(files: &[File]) -> Result<BTreeMap<String, String>> {
    let root = files.iter().find(|f| f.path == "crates/dtnext-rules/src/lib.rs")
        .context("找不到 dtnext-rules 的公开入口")?;
    exports(root)
}

fn rule_file<'a>(
    files: &'a [File],
    exports_by_name: &BTreeMap<String, String>,
    domain: &str,
    action: &str,
) -> Result<Option<&'a File>> {
    let rules = files.iter().filter(|f| f.path.starts_with(RULES));
    let mut target = exports_by_name.get(domain).map_or(domain, String::as_str).to_owned();
    let alias = format!(" as {domain}");
    for file in rules.clone().filter(|f| f.text.contains(&alias)) {
        if let Some(path) = exports(file)?.remove(domain) {
            target = path;
            break;
        }
    }
    let find = |module: &str| {
        let path = format!("/{}.rs", module.trim_start_matches("crate::").replace("::", "/"));
        rules.clone().find(|f| f.path.ends_with(&path))
    };
    let module = find(&target).or_else(|| {
        let (parent, nested) = target.rsplit_once("::")?;
        find(parent).filter(|f| f.text.contains(&format!("pub mod {nested} {{")))
    });
    // 一个域可以从相邻模块重导出动作，新动作仍落到域本身。
    if let Some(file) = module
        && file.text.contains(action)
        && !file.text.contains(&format!("pub fn {action}("))
        && let Some(reexport) = exports(file)?.get(action)
        && let Some((owner, _)) = reexport.rsplit_once("::")
        && let Some(source) = find(owner)
    {
        return Ok(Some(source));
    }
    Ok(module)
}

impl source::Operation {
    pub(crate) fn rule_path(&self, action: &str) -> Result<Option<String>> {
        let Some(domain) = self.domain.as_deref() else { return Ok(None) };
        let files = source::files(&[RULES], &[])?;
        Ok(rule_file(&files, &rule_exports(&files)?, domain, action)?.map(|file| file.path.clone()))
    }
}

impl Trace {
    fn handler(
        &mut self,
        file: &File,
        route: &Route<'_>,
        domain: &str,
        action: &str,
        report: &mut Report,
    ) -> Result<()> {
        let own = file.path.ends_with(&format!("/{domain}.rs"));
        let tokens = file.tokens()?;
        let mut line = None;
        for (i, token) in tokens.iter().enumerate() {
            if own && token.word == "fn" && word(&tokens, i + 1) == action {
                line = Some(token.line);
                if let Some(body) = function(&tokens[i + 2..]) {
                    self.find_constructors(body, &tokens, file, report);
                }
                break;
            }
            if own && token.word == "macro_rules" && word(&tokens, i + 2) == "bind_purchase"
                && let Some(body) = tokens.get(i + 3)
                && word(&body.inner, 0) == "(" && word(&body.inner[0].inner, 0) == action
            {
                line = Some(token.line);
                self.purchase(domain, token.line, file, report);
                break;
            }
            if word(&tokens, i + 1) != "!" || word(&tokens, i + 2) != "{" {
                continue;
            }
            let args = &tokens[i + 2].inner;
            match token.word.as_str() {
                "forward_commands" if word(args, 0) == domain => {
                    let header = statement(args);
                    if let Some(block) = header.last().filter(|t| t.word == "{")
                        && let Some(row) = block.inner.split(|t| t.word == ";")
                            .find(|row| word(row, 0) == action)
                    {
                        line = Some(row[0].line);
                        self.find_constructors(row, &tokens, file, report);
                        continue;
                    }
                    let mut scope = header.get(3);
                    let mut name = route.variant;
                    for group in args[header.len() + 1..].chunks_exact(2) {
                        let list = &group[1].inner;
                        if let Some(index) = list.iter().position(|t| t.word == action) {
                            scope = Some(&group[0]);
                            line = Some(list[index].line);
                            if word(list, index + 1) == "as" {
                                name = Some(word(list, index + 2));
                            }
                            break;
                        }
                    }
                    let Some(scope) = scope.filter(|s| s.word != "manual") else { continue };
                    line.get_or_insert(scope.line);
                    if scope.word == "request" {
                        if let Some(input) = route.request {
                            self.requests.insert(input.into());
                        }
                    } else if word(&scope.inner, 1) == "{" {
                        self.commands.insert(word(&scope.inner, 0).into());
                    } else if let Some(parent) = scope.inner.last() {
                        self.constructor(&parent.word, name.context("转发缺少契约变体")?);
                    }
                }
                "social_handlers" if own => {
                    if let Some(entry) = args.chunks_exact(3).find(|row| row[0].word == action) {
                        line = Some(entry[0].line);
                    }
                }
                "bind_purchases" if own => {
                    if let Some(row) = args.split(|t| t.word == ";").find(|row| word(row, 0) == action) {
                        line = Some(row[0].line);
                        self.inspect(row, file);
                        self.purchase("shop", row[0].line, file, report);
                    }
                }
                "player_commands" if own => {
                    for row in args.split(|t| t.word == ";") {
                        if word(row, 0) == action {
                            line = Some(row[0].line);
                            self.find_constructors(row, &tokens, file, report);
                        }
                    }
                }
                "scoped_commands" if own => {
                    if let Some(block) = args.last()
                        && let Some(entry) = block.inner.iter().find(|t| t.word == action)
                    {
                        line = Some(entry.line);
                        let name = if word(args, 0) == "contract" {
                            word(args, 4)
                        } else {
                            word(args, 0)
                        };
                        self.commands.insert(name.into());
                    }
                }
                "json_commands" | "lobby_commands" if word(args, 0) == domain => {
                    let index = args.iter().position(|t| t.word == action);
                    line = Some(index.map_or(token.line, |n| args[n].line));
                    if token.word == "lobby_commands" && word(args, 4) == "(" {
                        self.commands.insert(word(&args[4].inner, 0).into());
                    } else if word(args, 3) == "operation" {
                        self.commands.insert(word(args, 4).into());
                    }
                }
                _ => {}
            }
        }
        if let Some(line) = line {
            report.add("handler", format!("{domain}::{action}"), &file.path, line);
        }
        Ok(())
    }

    fn purchase(&mut self, factory: &str, line: usize, file: &File, report: &mut Report) {
        report.add("command", format!("PlayerUpdate::{factory}"), &file.path, line);
        self.methods.insert((factory.into(), Some("crates/dtnext-shard/src/update/shop.rs".into())));
    }

    fn find_constructors(
        &mut self,
        tokens: &[Token],
        declarations: &[Token],
        file: &File,
        report: &mut Report,
    ) {
        walk(tokens, "", &mut |ts, i, _| {
            if word(ts, i) == "PlayerUpdate" && word(ts, i + 3) == "new" && word(ts, i + 4) == "(" {
                let mut args = ts[i + 4].inner.split(|t| t.word == ",");
                if let (Some([.., policy]), Some(rule @ [.., _])) = (args.next(), args.next()) {
                    let rule = path(rule, rule.len() - 1);
                    self.updates.insert(policy.word.clone());
                    report.add(
                        "command",
                        format!("PlayerUpdate::new({}, {rule}, …)", policy.word),
                        &file.path,
                        ts[i].line,
                    );
                    self.rules.push(rule);
                }
                return;
            }
            if word(ts, i + 1) == "."
                && word(ts, i + 2) == "bind"
                && let Some(index) = declarations
                    .windows(2)
                    .position(|pair| pair[0].word == "const" && pair[1].word == ts[i].word)
                && let Some((_, value)) = source::binding(declarations, index)
            {
                self.find_constructors(value, &[], file, report);
                return;
            }
            if !ts[i].word.starts_with(char::is_uppercase) {
                return;
            }
            let parent = if i >= 3 && word(ts, i - 1) == ":" && word(ts, i - 2) == ":" {
                word(ts, i - 3)
            } else {
                ""
            };
            if word(ts, i + 1) == "{" || parent.starts_with(char::is_uppercase) {
                self.constructor(parent, &ts[i].word);
            }
        });
    }

    fn update_policies(&mut self, files: &[File], report: &mut Report) -> Result<()> {
        if self.updates.is_empty() {
            return Ok(());
        }
        for file in files.iter().filter(|f| f.text.contains("UpdatePolicy")) {
            let tokens = file.tokens()?;
            walk(&tokens, "", &mut |ts, i, _| {
                if word(ts, i) != "const" || !self.updates.contains(word(ts, i + 1)) {
                    return;
                }
                let decl = statement(&ts[i..]);
                if let Some(index) = decl.iter().position(|t| t.word == "(") {
                    let factory = path(decl, index - 1);
                    report.add(
                        "policy",
                        format!("{} → {factory}", decl[1].word),
                        &file.path,
                        decl[0].line,
                    );
                    self.inspect(&decl[index].inner, file);
                }
            });
        }
        Ok(())
    }

    fn constructor(&mut self, parent: &str, name: &str) {
        if parent.starts_with(char::is_uppercase) {
            self.variants
                .entry(parent.into())
                .or_default()
                .insert(name.into());
        } else {
            self.commands.insert(name.into());
            if !parent.is_empty() {
                self.command_modules.insert(name.into(), parent.into());
            }
        }
    }

    fn enum_command(&mut self, file: &File, ts: &[Token], i: usize, report: &mut Report) {
        let family = &ts[i].word;
        let Some(variants) = self.variants.get(family).cloned() else {
            return;
        };
        if i > 0 && word(ts, i - 1) == "impl" && word(ts, i + 1) == "[" {
            report.add("command", family, &file.path, ts[i].line);
            self.inspect(&ts[i + 1..], file);
        } else if i == 0 && word(ts, 1) == "[" {
            // player_commands! 的枚举分发。
            for body in ts.iter().filter(|t| t.word == "{") {
                for row in body.inner.split(|t| t.word == ";") {
                    let Some(name) = row.iter().find(|t| t.word.starts_with(char::is_uppercase))
                    else {
                        continue;
                    };
                    if !variants.contains(&name.word) {
                        continue;
                    }
                    report.add(
                        "command",
                        format!("{family}::{}", name.word),
                        &file.path,
                        name.line,
                    );
                    self.inspect(row, file);
                    if let Some(n) = row.iter().position(|t| t.word == ">") {
                        let method = word(row, n + 1);
                        if !method.starts_with("commit_") && word(row, n + 2) == "(" {
                            self.methods.insert((method.into(), None));
                        }
                    }
                }
            }
        } else if i >= 2
            && word(ts, i - 2) == "Operation"
            && word(ts, i - 1) == "for"
            && word(ts, i + 1) == "{"
        {
            walk(&ts[i + 1].inner, "", &mut |arm, j, scope| {
                if scope != "run" || word(arm, j) != "Self" || !variants.contains(word(arm, j + 3))
                {
                    return;
                }
                let pattern = &arm[j + 3..];
                let next = 1 + usize::from(matches!(word(pattern, 1), "{" | "("));
                if word(pattern, next) == "="
                    && word(pattern, next + 1) == ">"
                    && word(pattern, next + 3) == "."
                {
                    report.add(
                        "command",
                        format!("{family}::{}", pattern[0].word),
                        &file.path,
                        pattern[0].line,
                    );
                    self.methods.insert((word(pattern, next + 4).into(), None));
                }
            });
        }
    }

    fn shard(&mut self, report: &mut Report, variant: Option<&str>) -> Result<()> {
        if self.requests.is_empty()
            && self.commands.is_empty()
            && self.variants.is_empty()
            && self.updates.is_empty()
            && self.methods.is_empty()
        {
            return Ok(());
        }
        let files = source::files(&["crates/dtnext-shard/src"], &[])?;
        let via_player_ops = self.updates.is_empty();
        if !via_player_ops {
            self.update_policies(&files, report)?;
            if !report.findings.contains_key("policy") {
                report
                    .notes
                    .push(format!("未定位 PlayerUpdate 的策略声明 {:?}", self.updates));
            }
            for file in files
                .iter()
                .filter(|f| f.text.contains("Operation for BoundUpdate"))
            {
                self.methods.insert(("run".into(), Some(file.path.clone())));
            }
        }
        for file in files
            .iter()
            .filter(|f| via_player_ops && f.path.contains("/player_ops/"))
        {
            if !self
                .commands
                .iter()
                .chain(&self.requests)
                .chain(self.variants.keys())
                .any(|s| file.text.contains(s))
            {
                continue;
            }
            let tokens = file.tokens()?;
            walk(&tokens, "", &mut |ts, i, _| {
                self.enum_command(file, ts, i, report);
                if let Some(module) = self.command_modules.get(&ts[i].word)
                    && !file.path.ends_with(&format!("/{module}.rs"))
                    && !file.path.contains(&format!("/{module}/"))
                {
                    return;
                }
                if self.commands.contains(&ts[i].word) && word(ts, i + 1) == "{"
                    && file.text.contains("tower_rules!")
                {
                    let row = statement(&ts[i..]);
                    if let Some(run) = row.iter().position(|t| t.word == "run")
                        && word(row, run + 2) == "="
                    {
                        report.add("command", &ts[i].word, &file.path, ts[i].line);
                        self.rules.push(format!("tower::{}", word(row, run + 3)));
                        self.methods.insert(("commit_tower_request".into(), Some(file.path.clone())));
                        return;
                    }
                }
                if !matches!(word(ts, i + 1), "(" | "{") || word(ts, i + 2) != "[" {
                    return;
                }
                let input = &ts[i + 1].inner;
                if !self.commands.contains(&ts[i].word)
                    && !(word(ts, i + 1) == "(" && self.requests.contains(word(input, 2)))
                {
                    return;
                }
                report.add("command", &ts[i].word, &file.path, ts[i].line);
                let row =
                    if word(ts, i + 3) == "=" && word(ts, i + 4) == ">" && word(ts, i + 5) == "{" {
                        &ts[i..i + 6]
                    } else {
                        statement(&ts[i..])
                    };
                let policy = word(&row[2].inner, 0);
                if matches!(policy, "user" | "event" | "building" | "timed") {
                    self.policies.insert(policy.into());
                }
                self.inspect(row, file);
                if word(row, 3) == "="
                    && word(row, 4) == ">"
                    && word(row, 6) == "("
                    && !word(row, 5).starts_with("commit_")
                {
                    self.methods.insert((word(row, 5).into(), None));
                }
                if policy.starts_with("OP_") && word(row, 4) == "(" {
                    self.rules.push(word(row, 3).into());
                    if let Some(line) = file.text.lines().find(|s| s.contains("persist::$op"))
                        && let Some((method, _)) = line.trim().split_once('(')
                        && method.starts_with("commit_")
                    {
                        self.policies.insert(method.into());
                    }
                }
            });
        }
        let mut visited = BTreeSet::new();
        let mut parsed = BTreeMap::new();
        let mut action_symbols = BTreeSet::new();
        while let Some((method, local)) = self.methods.pop_first() {
            let definition = format!("fn {method}(");
            for file in files.iter().filter(|f| {
                local.as_ref().is_none_or(|path| path == &f.path) && f.text.contains(&definition)
            }) {
                if !visited.insert((&file.path, method.clone())) {
                    continue;
                }
                if !parsed.contains_key(&file.path) {
                    parsed.insert(&file.path, file.tokens()?);
                }
                walk(&parsed[&file.path], "", &mut |ts, i, _| {
                    if word(ts, i) == "fn"
                        && word(ts, i + 1) == method
                        && let Some(body) = function(&ts[i + 2..])
                    {
                        let label =
                            if method == "run" && file.text.contains("Operation for BoundUpdate") {
                                "BoundUpdate::run"
                            } else {
                                &method
                            };
                        report.add("shard", label, &file.path, ts[i].line);
                        if let Some(variant) = variant
                            && let Some((line, arm)) = action_arm(body, variant)
                        {
                            report.add("branch", format!("Action::{variant}"), &file.path, line);
                            walk(arm, "", &mut |branch, k, _| {
                                action_symbols.insert(branch[k].word.clone());
                            });
                        }
                        self.inspect(body, file);
                    }
                });
            }
        }
        super::commit::resolve(&self.policies, &action_symbols, &files, report)?;
        Ok(())
    }

    fn inspect(&mut self, row: &[Token], file: &File) {
        walk(row, "", &mut |ts, i, _| {
            let name = &ts[i].word;
            if name.starts_with("OP_") {
                self.operations.insert(name.clone());
            }
            if name == "WithShardResources" && word(ts, i + 1) == "("
                && let Some(method) = ts[i + 1].inner.last()
            {
                self.methods.insert((method.word.clone(), Some(file.path.clone())));
            }
            if word(ts, i + 1) != "(" {
                return;
            }
            let commit = name.starts_with("commit_");
            if commit {
                self.policies.insert(name.clone());
            }
            if commit || (i >= 2 && word(ts, i - 2) == "self" && word(ts, i - 1) == ".") {
                if file.text.contains(&format!("fn {name}(")) {
                    self.methods.insert((name.clone(), Some(file.path.clone())));
                }
            } else if i >= 2
                && word(ts, i - 2) == "worker"
                && word(ts, i - 1) == "."
                && name.ends_with("_command")
            {
                self.methods.insert((name.clone(), None));
            } else if i >= 3 && word(ts, i - 1) == ":" {
                let call = path(ts, i);
                if (call.starts_with("rules::")
                    || call.starts_with("dtnext_rules::")
                    || file.text.contains(&format!("use dtnext_rules::{};", word(ts, i - 3)))
                    || file.text.contains(&format!("{}::{{self", word(ts, i - 3)))
                    || file
                        .text
                        .contains(&format!("use dtnext_rules::{}::", word(ts, i - 3))))
                    && !self.rules.contains(&call)
                {
                    self.rules.push(call);
                }
            }
        });
    }

    fn rules(&self, report: &mut Report, variant: Option<&str>, with_state: bool) -> Result<()> {
        if self.rules.is_empty() {
            return Ok(());
        }
        let files = source::files(&["crates/dtnext-rules*"], &[])?;
        let aliases = rule_exports(&files)?;
        let mut packages = BTreeSet::new();
        let mut matched_action = false;
        for rule in &self.rules {
            let public = rule
                .strip_prefix("dtnext_rules::")
                .or_else(|| rule.strip_prefix("rules::"))
                .unwrap_or(rule);
            let export = aliases.get(public);
            let resolved = export.filter(|path| path.rsplit("::").next() != Some(public));
            let source = if let Some((domain, action)) = export.map_or(public, String::as_str).rsplit_once("::")
                && (export.is_some() || !self.updates.is_empty())
            {
                rule_file(&files, &aliases, domain, action)?
            } else {
                None
            };
            let mut parts = resolved.unwrap_or(rule).rsplit("::");
            let name = parts.next().unwrap();
            let module = parts
                .next()
                .filter(|m| !matches!(*m, "rules" | "dtnext_rules"));
            let definition = format!("pub fn {name}(");
            for file in files.iter().filter(|f| {
                f.path.starts_with("crates/dtnext-rules") && f.text.contains(&definition)
            }) {
                if let Some(source) = source.filter(|f| f.text.contains(&definition)) {
                    if source.path != file.path {
                        continue;
                    }
                } else if let Some(module) = module
                    && !file.path.ends_with(&format!("/{module}.rs"))
                    && !file.path.contains(&format!("/{module}/"))
                    && !file.path.contains(&format!("-{module}/"))
                {
                    continue;
                }
                let tokens = file.tokens()?;
                let mut bodies = Vec::new();
                walk(&tokens, "", &mut |ts, i, _| {
                    if i > 0
                        && word(ts, i - 1) == "pub"
                        && word(ts, i) == "fn"
                        && word(ts, i + 1) == name
                    {
                        let Some(body) = function(&ts[i + 2..]) else {
                            return;
                        };
                        if let Some(variant) = variant
                            && let Some((line, arm)) = action_arm(body, variant)
                        {
                            matched_action = true;
                            report.add("branch", format!("Action::{variant}"), &file.path, line);
                            bodies.push(arm);
                        } else if matched_action {
                            report.add("shared", rule, &file.path, ts[i].line);
                            return;
                        } else {
                            bodies.push(body);
                        }
                        let label = export
                            .map_or_else(|| rule.clone(), |target| format!("{rule} → {target}"));
                        report.add("rule", label, &file.path, ts[i].line);
                        packages.insert(file.path.split('/').nth(1).unwrap());
                    }
                });
                for body in bodies {
                    related(body, file, report);
                    if with_state {
                        context::rule_state(name, body, file, &tokens, &files, report)?;
                    }
                }
            }
        }
        if !packages.is_empty() {
            if !self.updates.is_empty() {
                packages.insert("dtnext-net");
            }
            report.checks.insert(format!(
                "cargo xtask check --plan {}",
                packages.into_iter().collect::<Vec<_>>().join(" ")
            ));
        }
        Ok(())
    }
}

fn related(body: &[Token], file: &File, report: &mut Report) {
    let mut seen = BTreeSet::new();
    walk(body, "", &mut |ts, i, _| {
        let t = &ts[i];
        if word(ts, i + 1) == "("
            && t.word.starts_with(char::is_lowercase)
            && word(ts, i.wrapping_sub(1)) != "."
            && !matches!(
                t.word.as_str(),
                "if" | "while"
                    | "match"
                    | "return"
                    | "let"
                    | "for"
                    | "in"
                    | "else"
                    | "as"
                    | "mut"
                    | "move"
            )
        {
            let call = path(ts, i);
            if !call.starts_with(char::is_uppercase)
                && !call.starts_with("std::")
                && seen.insert(call.clone())
            {
                report.add("related", call, &file.path, t.line);
            }
        }
    });
}
