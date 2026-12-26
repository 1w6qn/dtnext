use super::{BTreeMap, BTreeSet, Report, Result, ensure};
use anyhow::Context;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::fs;

pub(super) struct File {
    pub path: String,
    pub text: String,
}

pub(super) fn files(roots: &[&str], needle: &str) -> Result<Vec<File>> {
    let mut args = vec![
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
    ];
    args.extend_from_slice(roots);
    let paths = String::from_utf8(crate::git(&args)?)?;
    let mut files = Vec::new();
    for path in paths.split_terminator('\0').collect::<BTreeSet<_>>() {
        if !path.ends_with(".rs") || path.ends_with("/generated.rs") {
            continue;
        }
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).context(format!("无法读取 {path}")),
        };
        if text.contains(needle) {
            files.push(File {
                path: path.into(),
                text,
            });
        }
    }
    Ok(files)
}

// 只分词，不展开宏。分组保留了跨行的调用、函数体和宏参数边界。
pub(super) struct Token {
    pub word: String,
    pub line: usize,
    pub inner: Vec<Token>,
}

fn tokens(stream: TokenStream) -> Vec<Token> {
    stream
        .into_iter()
        .map(|t| {
            let line = t.span().start().line;
            let (word, inner) = match t {
                TokenTree::Group(g) => {
                    let open = match g.delimiter() {
                        Delimiter::Parenthesis => "(",
                        Delimiter::Brace => "{",
                        Delimiter::Bracket => "[",
                        Delimiter::None => "",
                    };
                    (open.into(), tokens(g.stream()))
                }
                other => (other.to_string(), Vec::new()),
            };
            Token { word, line, inner }
        })
        .collect()
}

impl File {
    pub fn tokens(&self) -> Result<Vec<Token>> {
        self.text
            .parse()
            .map(tokens)
            .map_err(|e: proc_macro2::LexError| {
                anyhow::anyhow!("{}:{} 无法分词，{e}", self.path, e.span().start().line)
            })
    }
}

pub(super) fn word(tokens: &[Token], index: usize) -> &str {
    tokens.get(index).map_or("", |t| t.word.as_str())
}

pub(super) fn walk<'a>(
    tokens: &'a [Token],
    scope: &'a str,
    visit: &mut impl FnMut(&'a [Token], usize, &'a str),
) {
    let mut function = None;
    for (i, token) in tokens.iter().enumerate() {
        visit(tokens, i, scope);
        match token.word.as_str() {
            "fn" => function = Some(word(tokens, i + 1)),
            ";" => function = None,
            "{" => walk(&token.inner, function.take().unwrap_or(scope), visit),
            _ if !token.inner.is_empty() => walk(&token.inner, scope, visit),
            _ => {}
        }
    }
}

pub(super) fn references(symbol: &str, report: &mut Report) -> Result<Vec<String>> {
    let name = symbol.rsplit("::").next().unwrap();
    ensure!(
        !name.is_empty() && name.chars().all(|c| c == '_' || c.is_alphanumeric()),
        "请指定 Rust 符号、包或已有文件"
    );
    let mut paths = Vec::new();
    for file in files(&["crates", "tools"], name)? {
        let tokens = file.tokens()?;
        let mut seen = BTreeSet::new();
        walk(&tokens, "", &mut |ts, i, scope| {
            let t = &ts[i];
            if t.word != name {
                return;
            }
            let prev = word(ts, i.wrapping_sub(1));
            let kind = match prev {
                "fn" | "struct" | "enum" | "const" | "static" | "trait" | "type" | "mod" => {
                    "definition"
                }
                _ if word(ts, i + 1) == "(" => "call",
                _ => "reference",
            };
            if seen.insert((t.line, kind)) {
                let label = if scope.is_empty() {
                    name.to_owned()
                } else {
                    format!("{scope} → {name}")
                };
                report.add(kind, label, &file.path, t.line);
            }
        });
        if !seen.is_empty() {
            paths.push(file.path);
        }
    }
    ensure!(!paths.is_empty(), "没有找到 Rust 标识符 {name}");
    report.notes.push(format!(
        "按标识符 {name} 查找，包含宏参数及同名符号，不展开宏。"
    ));
    Ok(paths)
}

fn access(method: &str) -> Option<&'static str> {
    match method {
        "set_value"
        | "set_i64"
        | "set_f64"
        | "set_leaf"
        | "set_if_missing"
        | "set_if_missing_or_null"
        | "remove_value"
        | "remove_value_with_delta"
        | "remove_value_inner"
        | "replace_partition"
        | "mark_partition_whole"
        | "ext_set"
        | "ext_set_i64"
        | "ext_write"
        | "ext_remove" => Some("write"),
        "get"
        | "get_i64"
        | "get_i64_or_zero"
        | "get_str"
        | "get_f64"
        | "contains"
        | "array_len"
        | "object_row"
        | "object_rows"
        | "object_keys"
        | "object_len"
        | "object_stamp"
        | "find_map_str_field"
        | "partition_stamp"
        | "append_partition_json"
        | "shares_partition"
        | "slot_at"
        | "ext_read"
        | "ext_get"
        | "ext_get_str"
        | "ext_get_i64"
        | "ext_object_keys" => Some("read"),
        _ => None,
    }
}

fn first_key(args: &[Token]) -> &str {
    let index = usize::from(word(args, 0) == "&");
    if word(args, index) == "[" {
        word(&args[index].inner, 0)
    } else {
        word(args, index)
    }
}

pub(super) fn state(partition: &str, report: &mut Report) -> Result<()> {
    ensure!(!partition.is_empty(), "请指定分区名");
    let literal = format!("{partition:?}");
    let ext = partition == "dnExt";
    let ext_call = regex::Regex::new(r"\bext_(?:get|read|object_keys|set|write|remove)")?;
    for file in files(&["crates"], if ext { "" } else { &literal })? {
        if ext && !file.text.contains(&literal) && !ext_call.is_match(&file.text) {
            continue;
        }
        let tokens = file.tokens()?;
        let mut aliases = BTreeMap::new();
        walk(&tokens, "", &mut |ts, i, scope| {
            if i + 2 < ts.len() && matches!(word(ts, i), "let" | "const" | "static") {
                let name = word(ts, i + 1);
                let declaration = &ts[i + 2..];
                let mut value = declaration.iter().take_while(|t| t.word != ";");
                if value.any(|t| t.word == "=") {
                    let path = value
                        .next()
                        .filter(|t| t.word != "&")
                        .or_else(|| value.next());
                    if let Some(t) = path.filter(|t| t.word == "[") {
                        aliases.insert((scope, name), word(&t.inner, 0));
                    }
                }
            }
            let t = &ts[i];
            let Some(kind) = access(&t.word) else { return };
            if word(ts, i.wrapping_sub(1)) == "fn" {
                return;
            }
            let mut next = i + 1;
            if word(ts, next) == ":" && word(ts, next + 2) == "<" {
                while next < ts.len() && word(ts, next) != ">" {
                    next += 1;
                }
                next += 1;
            }
            if word(ts, next) != "(" {
                return;
            }
            if t.word.starts_with("ext_") {
                if !ext {
                    return;
                }
            } else {
                let args = &ts[next].inner;
                if !matches!(
                    t.word.as_str(),
                    "partition_stamp"
                        | "append_partition_json"
                        | "mark_partition_whole"
                        | "replace_partition"
                ) && word(args, 0).starts_with('"')
                {
                    return;
                }
                let key = if t.word == "shares_partition" {
                    word(
                        args,
                        args.iter()
                            .position(|a| a.word == ",")
                            .unwrap_or(args.len())
                            + 1,
                    )
                } else {
                    first_key(args)
                };
                let root = aliases
                    .get(&(scope, key))
                    .or_else(|| aliases.get(&("", key)))
                    .copied()
                    .unwrap_or(key);
                if root != literal {
                    return;
                }
            }
            report.add(kind, format!("{scope} · {}", t.word), &file.path, t.line);
        });
    }
    report.notes.push(format!(
        "分区 {partition}，按字面量、局部路径和扩展接口查找。动态路径、间接调用和同名方法需确认。"
    ));
    Ok(())
}
