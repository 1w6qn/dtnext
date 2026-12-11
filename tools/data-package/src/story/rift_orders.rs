//! Project the native fixed-rift AVG into the server's data-only complete-path representation.
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

fn directive(line: &str) -> Result<(&str, BTreeMap<&str, &str>)> {
    let inner = line
        .strip_prefix('[')
        .and_then(|line| line.strip_suffix(']'))
        .context("AVG control must fit on one bracketed line")?;
    let Some((op, rest)) = inner.split_once('(') else {
        return Ok((inner.trim(), BTreeMap::new()));
    };
    let mut rest = rest
        .strip_suffix(')')
        .context("AVG control has malformed parentheses")?
        .trim();
    let mut args = BTreeMap::new();
    while !rest.is_empty() {
        let (name, value) = rest
            .split_once('=')
            .context("AVG directive argument requires =")?;
        let name = name.trim();
        let quoted = value
            .trim_start()
            .strip_prefix('"')
            .context("AVG directive argument is not quoted")?;
        let mut escaped = false;
        let close = quoted
            .char_indices()
            .find_map(|(i, c)| {
                if escaped {
                    escaped = false;
                    None
                } else if c == '\\' {
                    escaped = true;
                    None
                } else {
                    (c == '"').then_some(i)
                }
            })
            .context("unterminated AVG directive argument")?;
        let value = &quoted[..close];
        ensure!(
            args.insert(name, value).is_none(),
            "duplicate AVG argument {name}"
        );
        let tail = quoted[close + 1..].trim();
        if tail.is_empty() {
            break;
        }
        rest = tail
            .strip_prefix(',')
            .context("AVG directive argument separator is invalid")?
            .trim();
        ensure!(!rest.is_empty(), "trailing comma in AVG directive");
    }
    Ok((op.trim(), args))
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'#'))
}

pub(super) fn projection(script_id: &str, source: &str) -> Result<Value> {
    ensure!(token(script_id), "invalid native AVG script ID");
    let mut topic = None;
    let mut parent = BTreeMap::new();
    let mut predicates = BTreeMap::new();
    let mut conditions = BTreeMap::new();
    let mut current = None;
    let mut terminal = BTreeMap::new();
    let mut root_seen = false;
    for line in source.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if !line.starts_with('[') || line.starts_with("[//") {
            continue;
        }
        let (op, args) = directive(line)?;
        let str_arg = |key| {
            args.get(key)
                .copied()
                .filter(|v| token(v))
                .with_context(|| format!("missing or invalid {op}.{key}"))
        };
        match op {
            "header" => {
                ensure!(
                    topic.replace(str_arg("actId")?).is_none(),
                    "multiple AVG headers"
                );
            }
            "decision" => {
                let choices: Vec<_> = args
                    .iter()
                    .filter_map(|(key, value)| {
                        key.strip_prefix("value")
                            .filter(|suffix| {
                                !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                            })
                            .map(|_| *value)
                    })
                    .collect();
                ensure!(!choices.is_empty(), "AVG decision has no native values");
                if current.is_none() {
                    ensure!(!root_seen, "multiple root decisions in the same AVG");
                    root_seen = true;
                }
                for choice in choices {
                    ensure!(
                        token(choice) && parent.insert(choice, current).is_none(),
                        "duplicate or invalid AVG decision value {choice}"
                    );
                }
            }
            "predicate" => {
                let selected = str_arg("references")?;
                ensure!(
                    parent.contains_key(selected),
                    "AVG predicate references an unknown decision"
                );
                ensure!(
                    predicates
                        .insert(selected, args.get("visibleCondition").copied())
                        .is_none(),
                    "duplicate AVG predicate {selected}"
                );
                current = Some(selected);
            }
            "condition" => {
                ensure!(
                    str_arg("key")? == "checkriftordered",
                    "unsupported AVG condition"
                );
                ensure!(
                    conditions.insert(str_arg("references")?, ()).is_none(),
                    "duplicate AVG condition"
                );
            }
            "orderrift" => {
                let branch = current.context("AVG order has no decision predicate")?;
                ensure!(
                    terminal.insert(branch, str_arg("riftId")?).is_none(),
                    "multiple AVG orders in the same branch"
                );
            }
            "end" => {
                ensure!(args.is_empty(), "AVG end has unexpected arguments");
                current = None;
            }
            _ => bail!("unsupported AVG control: {op}"),
        }
    }
    let topic = topic.context("AVG requires a native actId")?;
    ensure!(
        root_seen && !terminal.is_empty() && terminal.len() <= 64,
        "empty or oversized AVG order graph"
    );
    let mut output = Vec::new();
    let mut cases = BTreeSet::new();
    for (leaf, rift) in terminal {
        ensure!(
            !parent.values().any(|branch| *branch == Some(leaf)),
            "AVG order must terminate its branch"
        );
        let mut path = vec![];
        let mut cursor = Some(leaf);
        let mut when_reserved = None;
        while let Some(step) = cursor {
            ensure!(
                path.len() < 16 && !path.contains(&step),
                "cyclic or oversized AVG order path"
            );
            path.push(step);
            if let Some(c) = predicates.get(step).copied().flatten() {
                let (name, requires) = c.strip_prefix('!').map_or((c, true), |name| (name, false));
                ensure!(conditions.contains_key(name), "unknown AVG condition {c}");
                ensure!(
                    when_reserved.is_none_or(|v| v == requires),
                    "conflicting AVG conditions"
                );
                when_reserved = Some(requires);
            }
            cursor = parent.get(step).copied().flatten();
        }
        path.reverse();
        let when_reserved = when_reserved.context("AVG order is not gated by reservation state")?;
        ensure!(
            cases.insert((when_reserved, path.clone())),
            "duplicate complete AVG path"
        );
        output.push(json!({"whenReserved":when_reserved,"path":path,"rift":rift}));
    }
    Ok(json!({(script_id):{"topic":topic,"orders":output}}))
}
