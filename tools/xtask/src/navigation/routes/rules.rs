use super::{
    BTreeMap, BTreeSet, File, Report, Result, Token, Trace, action_arm, context, function, path,
    source, statement, walk, word,
};
use anyhow::Context;

fn exports(file: &File) -> Result<BTreeMap<String, String>> {
    let mut names = BTreeMap::new();
    let ts = file.tokens()?;
    for (i, token) in ts.iter().enumerate() {
        if token.word != "pub" || word(ts, i + 1) != "use" {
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
            let path = prefix
                .iter()
                .chain(target)
                .map(|t| t.word.as_str())
                .collect();
            names.insert(name.word.clone(), path);
        }
    }
    Ok(names)
}

const RULES: &str = "crates/dtnext-rules/src";

fn rule_exports(files: &[File]) -> Result<BTreeMap<String, String>> {
    let root = files
        .iter()
        .find(|f| f.path == "crates/dtnext-rules/src/lib.rs")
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
    let mut target = exports_by_name
        .get(domain)
        .map_or(domain, String::as_str)
        .to_owned();
    let alias = format!(" as {domain}");
    for file in rules.clone().filter(|f| f.text.contains(&alias)) {
        if let Some(path) = exports(file)?.remove(domain) {
            target = path;
            break;
        }
    }
    let find = |module: &str| {
        let module = module.trim_start_matches("crate::").replace("::", "/");
        let file = format!("/{module}.rs");
        let nested = format!("/{module}/mod.rs");
        rules
            .clone()
            .find(|f| f.path.ends_with(&file) || f.path.ends_with(&nested))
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
        let Some(domain) = self.domain.as_deref() else {
            return Ok(None);
        };
        let files = source::files(&[RULES], &[])?;
        Ok(
            rule_file(&files, &rule_exports(&files)?, domain, action)?
                .map(|file| file.path.clone()),
        )
    }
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
            let source = if let Some((domain, action)) =
                export.map_or(public, String::as_str).rsplit_once("::")
                && (export.is_some() || aliases.contains_key(domain) || !self.updates.is_empty())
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
                walk(tokens, "", &mut |ts, i, _| {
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
                        context::rule_state(name, body, file, tokens, &files, report)?;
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
