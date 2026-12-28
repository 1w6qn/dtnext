use super::source::{File, Token, walk, word};
use super::{BTreeMap, BTreeSet, Report, Result};

pub(super) fn write_source(ts: &[Token], i: usize) -> Option<String> {
    let name = word(ts, i);
    if name == "AppendDurability" && word(ts, i + 1) == ":" {
        return Some(format!("AppendDurability::{}", word(ts, i + 3)));
    }
    if word(ts, i + 1) == "(" {
        if name == "request" && word(ts, i + 2) == "." {
            // 带策略的请求以调用处指定的耐久级别为准。
            return match word(ts, i + 3) {
                "durability" | "with_rows" | "commit_snapshot" => None,
                _ => Some("PlayerWrite::ordinary".into()),
            };
        }
        if i >= 3 && word(ts, i - 3) == "PlayerWrite" {
            return Some(format!("PlayerWrite::{name}"));
        }
        if i > 0 && word(ts, i - 1) == "." {
            match name {
                "with_rows" | "add_rows" => return Some("PlayerWrite::add_rows".into()),
                "add_counter" => return Some("PlayerWrite::add_counter".into()),
                _ => {}
            }
        }
    }
    (name.starts_with(char::is_uppercase)
        && !name.starts_with("OP_")
        && name.contains('_')
        && !name.contains(char::is_lowercase))
    .then(|| name.into())
}

// 同一个函数可能分支提交不同请求，每个入口只使用自己的策略和回执。
pub(super) fn request_inputs(ts: &[Token], commit: usize) -> Option<BTreeSet<String>> {
    let mut start = commit;
    while start >= 3 && word(ts, start - 1) == "." && word(ts, start - 2) == "(" {
        start -= 3;
        if word(ts, start) != "request" {
            continue;
        }
        let mut inputs = BTreeSet::new();
        walk(&ts[start..=commit + 1], "", &mut |chain, i, _| {
            if let Some(source) = write_source(chain, i) {
                inputs.insert(source);
            }
        });
        return (!inputs.is_empty()).then_some(inputs);
    }
    None
}

// 共享入口接收调用方构造的 PlayerWrite。只从本次定位到的调用点补充来源。
pub(super) fn resolve(
    policies: &BTreeSet<String>,
    inputs: &BTreeMap<String, BTreeSet<String>>,
    action_symbols: &BTreeSet<String>,
    operations: &mut BTreeSet<String>,
    files: &[File],
    report: &mut Report,
) -> Result<()> {
    if policies.is_empty() && action_symbols.is_empty() {
        return Ok(());
    }
    let mut aliases = BTreeMap::new();
    let mut default_requests = BTreeSet::new();
    let mut definitions = BTreeMap::new();
    let mut calls = BTreeMap::<String, BTreeSet<String>>::new();
    let mut durability = BTreeMap::new();
    for file in files {
        if !file.text.contains("commit_") && !file.text.contains("AppendDurability") {
            continue;
        }
        let tokens = file.tokens()?;
        walk(tokens, "", &mut |ts, i, scope| {
            let token = &ts[i];
            if token.word == "macro_rules"
                && let Some(alias) = policies.get(word(ts, i + 2))
                && let Some(body) = ts.get(i + 3)
            {
                walk(&body.inner, "", &mut |row, j, _| {
                    if row[j].word.starts_with("OP_") {
                        operations.insert(row[j].word.clone());
                    }
                    if row[j].word == "request" {
                        default_requests.insert(alias.clone());
                    }
                    if row[j].word.starts_with("commit_") && word(row, j + 1) == "(" {
                        aliases.insert(alias.clone(), row[j].word.clone());
                    }
                });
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
                    calls
                        .entry(scope.into())
                        .or_default()
                        .insert(token.word.clone());
                } else if let Some(source) = write_source(ts, i) {
                    calls.entry(scope.into()).or_default().insert(source);
                }
            }
        });
    }
    let mut sources = BTreeSet::new();
    let default = String::from("PlayerWrite::ordinary");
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
        if found.is_empty()
            && let Some(arguments) = inputs.get(method)
        {
            found.extend(
                arguments
                    .iter()
                    .filter(|s| s.starts_with("AppendDurability::") || durability.contains_key(*s)),
            );
            if found.iter().any(|s| action_symbols.contains(*s)) {
                found.retain(|s| action_symbols.contains(*s));
            }
        }
        if found.is_empty() && default_requests.contains(policy) {
            found.insert(&default);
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
