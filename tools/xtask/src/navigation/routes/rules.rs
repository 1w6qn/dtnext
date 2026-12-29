use super::{
    BTreeMap, BTreeSet, File, Report, Result, Token, Trace, action_arm, context, export_entries,
    exports, function, path, source, walk, word,
};
use anyhow::Context;

const RULES: &str = "rules/game/src";

fn rule_exports(files: &[File]) -> Result<BTreeMap<String, String>> {
    let root = files
        .iter()
        .find(|f| f.path == "rules/game/src/lib.rs")
        .context("找不到 dtnext-rules 的公开入口")?;
    Ok(exports(root.tokens()?, false))
}

pub(super) fn module_file<'a>(files: &'a [File], from: &File, owner: &str) -> Option<&'a File> {
    let (package, source) = from.path.split_once("/src/")?;
    let mut parts: Vec<_> = source.strip_suffix(".rs")?.split('/').collect();
    if parts.last() == Some(&"lib") {
        parts.pop();
    }
    for part in owner.split("::") {
        match part {
            "crate" => parts.clear(),
            "self" => {}
            "super" => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    if parts.is_empty() {
        parts.push("lib");
    }
    let path = format!("{package}/src/{}.rs", parts.join("/"));
    files.iter().find(|f| f.path == path)
}

fn rule_file<'a>(
    files: &'a [File],
    exports_by_name: &BTreeMap<String, String>,
    domain: &str,
    action: &str,
) -> Result<Option<(&'a File, String)>> {
    let rules = files.iter().filter(|f| f.path.starts_with(RULES));
    let target = exports_by_name.get(domain).map_or(domain, String::as_str);
    let find = |module: &str| {
        let module = module.trim_start_matches("crate::").replace("::", "/");
        let file = format!("/{module}.rs");
        rules.clone().find(|f| f.path.ends_with(&file))
    };
    let mut module = find(target);
    if module.is_none()
        && let Some((parent, name)) = target.rsplit_once("::")
        && let Some(owner) = find(parent)
        && let Some(path) = exports(owner.tokens()?, false).get(name)
    {
        module = module_file(files, owner, path).or_else(|| find(path));
    }
    if module.is_none() {
        // Rust 允许同名模块和函数分别导出，按名称合并会丢失其中一个路径。
        let alias = format!(" as {domain}");
        for file in rules.clone().filter(|f| f.text.contains(&alias)) {
            if let Some(source) = export_entries(file.tokens()?, false)
                .into_iter()
                .filter(|(name, _)| name == domain)
                .find_map(|(_, path)| module_file(files, file, &path).or_else(|| find(&path)))
            {
                module = Some(source);
                break;
            }
        }
    }
    let Some(mut file) = module else {
        return Ok(None);
    };
    if file.text.contains(&format!("pub use dtnext_rules_{domain}::*;")) {
        let entry = format!("rules/{domain}/src/lib.rs");
        if let Some(lib) = files.iter().find(|f| f.path == entry)
            && (lib.text.contains(&format!("pub fn {action}("))
                || exports(lib.tokens()?, false).contains_key(action))
        {
            file = lib;
        }
    }

    // 每次重导出都相对当前模块解析，同时跟踪 as 改写的函数名。
    let mut name = action.to_owned();
    let mut seen = BTreeSet::new();
    while file.text.contains(&name)
        && !file.text.contains(&format!("pub fn {name}("))
        && seen.insert((&file.path, name.clone()))
        && let Some(target) = exports(file.tokens()?, false).remove(&name)
        && let Some((owner, symbol)) = target.rsplit_once("::")
        && let Some(next) = module_file(files, file, owner)
    {
        file = next;
        name = symbol.to_owned();
    }
    Ok(Some((file, name)))
}

pub(crate) fn rule_path(domain: &str, action: &str, registered: bool) -> Result<Option<String>> {
    let files = source::files(&[RULES, &format!("rules/{domain}/src")], &[])?;
    let aliases = rule_exports(&files)?;
    // 手写处理器的域名可能恰好是私有子模块名，只有公开导出才能用作绑定入口。
    if !registered && !aliases.contains_key(domain) {
        return Ok(None);
    }
    Ok(rule_file(&files, &aliases, domain, action)?.map(|(file, _)| file.path.clone()))
}

impl Trace {
    pub(super) fn rules(
        &self,
        report: &mut Report,
        variant: Option<&str>,
        with_state: bool,
    ) -> Result<()> {
        if self.rules.is_empty() {
            return Ok(());
        }
        let files = source::files(&["rules"], &[])?;
        let aliases = rule_exports(&files)?;
        let mut rule_files = BTreeSet::new();
        let mut matched_action = false;
        for rule in &self.rules {
            let public = rule
                .strip_prefix("dtnext_rules::")
                .or_else(|| rule.strip_prefix("rules::"))
                .unwrap_or(rule);
            let export = aliases.get(public);
            let resolved = export.filter(|path| path.rsplit("::").next() != Some(public));
            let source = if let Some((domain, action)) =
                export.map_or(public, String::as_str).rsplit_once("::")
                && (export.is_some() || aliases.contains_key(domain) || !self.updates.is_empty())
            {
                rule_file(&files, &aliases, domain, action)?
            } else {
                None
            };
            let mut parts = resolved.unwrap_or(rule).rsplit("::");
            let requested = parts.next().unwrap();
            let name = source.as_ref().map_or(requested, |(_, name)| name.as_str());
            let module = parts
                .next()
                .filter(|m| !matches!(*m, "rules" | "dtnext_rules"));
            let definition = format!("pub fn {name}(");
            for file in files.iter().filter(|f| f.text.contains(&definition)) {
                if let Some((source, _)) =
                    source.as_ref().filter(|(f, _)| f.text.contains(&definition))
                {
                    if source.path != file.path {
                        continue;
                    }
                } else if let Some(module) = module
                    && !file.path.ends_with(&format!("/{module}.rs"))
                    && !file.path.contains(&format!("/{module}/"))
                {
                    continue;
                }
                let tokens = file.tokens()?;
                let mut bodies = Vec::new();
                walk(tokens, "", &mut |ts, i, _| {
                    if i > 0
                        && word(ts, i - 1) == "pub"
                        && word(ts, i) == "fn"
                        && word(ts, i + 1) == name
                    {
                        let Some(body) = function(&ts[i + 2..]) else {
                            return;
                        };
                        if let Some(arm) = action_arm(body, variant, file, report) {
                            matched_action = true;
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
                        rule_files.insert(file.path.as_str());
                    }
                });
                for body in bodies {
                    related(body, file, report);
                    if with_state {
                        context::rule_state(name, body, file, tokens, &files, report)?;
                    }
                }
            }
        }
        if !rule_files.is_empty() {
            let workspace = crate::check::WorkspacePackages::primary()?;
            let mut packages = BTreeSet::new();
            for file in rule_files {
                let package = workspace
                    .owner(file)
                    .with_context(|| format!("找不到 {file} 所属的包"))?;
                packages.insert(package);
            }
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
    super::walk_calls(body, |ts, i| {
        let t = &ts[i];
        if matches!(
            t.word.as_str(),
            "if" | "while" | "match" | "return" | "let" | "for" | "in" | "else" | "as" | "mut"
                | "move"
        ) {
            return;
        }
        let call = path(ts, i);
        if !call.starts_with(char::is_uppercase)
            && !call.starts_with("std::")
            && seen.insert(call.clone())
        {
            report.add("related", call, &file.path, t.line);
        }
    });
}
