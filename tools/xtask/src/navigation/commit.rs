use super::source::{File, Token, walk, word};
use super::{BTreeMap, BTreeSet, Report, Result};

pub(super) fn write_source(ts: &[Token], i: usize) -> Option<String> {
    let name = word(ts, i);
    if name == "AppendDurability" && word(ts, i + 1) == ":" {
        return Some(format!("AppendDurability::{}", word(ts, i + 3)));
    }
    if word(ts, i + 1) == "("
        && ((i >= 3 && word(ts, i - 3) == "PlayerWrite")
            || (i > 0 && word(ts, i - 1) == "." && name.starts_with("with")))
    {
        return Some(format!("PlayerWrite::{name}"));
    }
    (name.starts_with(char::is_uppercase)
        && !name.starts_with("OP_")
        && name.contains('_')
        && !name.contains(char::is_lowercase))
    .then(|| name.into())
}

// 共享入口接收调用方构造的 PlayerWrite。只从本次定位到的调用点补充来源。
pub(super) fn resolve(
    policies: &BTreeSet<String>,
    inputs: &BTreeMap<String, BTreeSet<String>>,
    action_symbols: &BTreeSet<String>,
    files: &[File],
    report: &mut Report,
) -> Result<()> {
    if policies.is_empty() && action_symbols.is_empty() {
        return Ok(());
    }
    let mut aliases = BTreeMap::new();
    let mut definitions = BTreeMap::new();
    let mut calls = BTreeMap::<String, BTreeSet<String>>::new();
    let mut durability = BTreeMap::new();
    for file in files {
        let bindings = file.path.ends_with("/player_ops/binding.rs");
        if !bindings && !file.text.contains("fn commit_") && !file.text.contains("AppendDurability") {
            continue;
        }
        let tokens = file.tokens()?;
        walk(tokens, "", &mut |ts, i, scope| {
            let token = &ts[i];
            if bindings && token.word == "macro_rules" && word(ts, i + 2) == "activity_operation"
                && let Some(body) = ts.get(i + 3)
            {
                walk(&body.inner, "", &mut |row, j, _| {
                    if row[j].word.starts_with("commit_") && word(row, j + 1) == "(" {
                        aliases.insert("activity_operation".into(), row[j].word.clone());
                    }
                });
            }
            if bindings
                && token.word == "("
                && word(&token.inner, 0) == "@"
                && word(&token.inner, 1) == "commit"
                && let Some(body) = ts.get(i + 3)
                && let Some(call) = body.inner.iter().find(|t| t.word.starts_with("commit_"))
            {
                aliases.insert(word(&token.inner, 2).to_owned(), call.word.clone());
            }
            if token.word == "impl" && word(ts, i + 1) == "PlayerWrite" && word(ts, i + 2) == "{" {
                walk(&ts[i + 2].inner, "", &mut |body, j, method| {
                    if word(body, j) == "AppendDurability" && word(body, j + 1) == ":" {
                        durability.insert(
                            format!("PlayerWrite::{method}"),
                            (word(body, j + 3), &file.path, body[j].line),
                        );
                    }
                });
            } else if token.word == "const"
                && word(ts, i + 3) == "AppendDurability"
                && word(ts, i + 5) == "AppendDurability"
            {
                durability.insert(
                    word(ts, i + 1).to_owned(),
                    (word(ts, i + 8), &file.path, token.line),
                );
            } else if token.word == "fn" && word(ts, i + 1).starts_with("commit_") {
                definitions.insert(word(ts, i + 1).to_owned(), (&file.path, token.line));
            } else if scope.starts_with("commit_") {
                if token.word.starts_with("commit_") && word(ts, i + 1) == "(" {
                    calls.entry(scope.into()).or_default().insert(token.word.clone());
                } else if let Some(source) = write_source(ts, i) {
                    calls.entry(scope.into()).or_default().insert(source);
                }
            }
        });
    }
    let mut sources = BTreeSet::new();
    for policy in policies {
        let method = aliases.get(policy).unwrap_or(policy);
        let Some(&(path, line)) = definitions.get(method) else {
            report.notes.push(format!("未定位提交入口 {policy}"));
            continue;
        };
        let mut pending = vec![method];
        let mut visited = BTreeSet::new();
        let mut found = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if !visited.insert(next) {
                continue;
            }
            if next.starts_with("AppendDurability::") || durability.contains_key(next) {
                found.insert(next);
            } else if let Some(more) = calls.get(next) {
                pending.extend(more);
            }
        }
        if found.is_empty() && let Some(arguments) = inputs.get(method) {
            found.extend(arguments.iter().filter(|s| {
                s.starts_with("AppendDurability::") || durability.contains_key(*s)
            }));
            if found.iter().any(|s| action_symbols.contains(*s)) {
                found.retain(|s| action_symbols.contains(*s));
            }
        }
        let mut levels = BTreeSet::new();
        for source in found {
            if let Some(level) = source.strip_prefix("AppendDurability::") {
                levels.insert(level);
            } else if let Some(&(level, _, _)) = durability.get(source) {
                sources.insert(source);
                levels.insert(level);
            }
        }
        let mut label = if policy == method {
            method.clone()
        } else {
            format!("{policy} → {method}")
        };
        if !levels.is_empty() {
            label.push_str(&format!(
                " / {}",
                levels.into_iter().collect::<Vec<_>>().join(" | ")
            ));
        }
        report.add("commit", label, path, line);
    }
    for source in sources {
        let (level, path, line) = durability[source];
        report.add("commit", format!("{source} / {level}"), path, line);
    }
    Ok(())
}
