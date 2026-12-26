use super::source::{File, walk, word};
use super::{BTreeMap, BTreeSet, Report, Result};

// @commit 的策略名和实际耐久级别均从分片实现读取，遇到由调用方决定的参数就停止。
pub(super) fn resolve(
    policies: &BTreeSet<String>,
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
    let mut durability = BTreeMap::<String, BTreeSet<String>>::new();
    for file in files {
        let bindings = file.path.ends_with("/player_ops/binding.rs");
        if !bindings && !file.text.contains("fn commit_") {
            continue;
        }
        let tokens = file.tokens()?;
        walk(&tokens, "", &mut |ts, i, scope| {
            let token = &ts[i];
            if bindings
                && token.word == "("
                && word(&token.inner, 0) == "@"
                && word(&token.inner, 1) == "commit"
                && let Some(body) = ts.get(i + 3)
                && let Some(call) = body.inner.iter().find(|t| t.word.starts_with("commit_"))
            {
                aliases.insert(word(&token.inner, 2).to_owned(), call.word.clone());
            }
            if token.word == "const"
                && word(ts, i + 3) == "AppendDurability"
                && word(ts, i + 5) == "AppendDurability"
            {
                let name = word(ts, i + 1);
                if action_symbols.contains(name) {
                    report.add(
                        "commit",
                        format!("{name} / {}", word(ts, i + 8)),
                        &file.path,
                        token.line,
                    );
                }
            } else if token.word == "fn" {
                definitions.insert(word(ts, i + 1).to_owned(), (&file.path, token.line));
            } else if token.word == "AppendDurability" && word(ts, i + 1) == ":" {
                durability
                    .entry(scope.into())
                    .or_default()
                    .insert(word(ts, i + 3).into());
            } else if (token.word.starts_with("commit_") || token.word == "append_player_result")
                && word(ts, i + 1) == "("
            {
                calls
                    .entry(scope.into())
                    .or_default()
                    .insert(token.word.clone());
            }
        });
    }
    for policy in policies {
        let method = aliases.get(policy).unwrap_or(policy);
        let Some(&(path, line)) = definitions.get(method) else {
            report.notes.push(format!("未定位提交入口 {policy}"));
            continue;
        };
        let mut pending = vec![method];
        let mut visited = BTreeSet::new();
        let mut levels = BTreeSet::new();
        while let Some(next) = pending.pop() {
            if !visited.insert(next) {
                continue;
            }
            if let Some(level) = durability.get(next) {
                levels.extend(level.iter().map(String::as_str));
            } else if let Some(more) = calls.get(next) {
                pending.extend(more);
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
    Ok(())
}
