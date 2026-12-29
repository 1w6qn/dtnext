use super::{BTreeMap, BTreeSet, Report, Result, ensure};
use anyhow::Context;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::cell::OnceCell;
use std::fs;

pub(super) struct File {
    pub path: String,
    pub text: String,
    tokens: OnceCell<Vec<Token>>,
}

pub(crate) const OPERATIONS: &str = "engine/shard/src/persist.rs";

pub(crate) struct Operation {
    pub name: String,
    pub number: u16,
    pub line: usize,
    pub domain: Option<String>,
}

pub(crate) fn operations() -> Result<Vec<Operation>> {
    let file = File::new(OPERATIONS, fs::read_to_string(OPERATIONS)?);
    let tokens = file.tokens()?;
    let mut operations = Vec::new();
    let mut numbers = BTreeMap::new();
    walk(tokens, "", &mut |ts, i, _| {
        let op = &ts[i];
        if !op.word.starts_with("OP_") {
            return;
        }
        let (value, domain) = match (word(ts, i + 1), word(ts, i + 2), word(ts, i + 3)) {
            (":", "u16", "=") => (i + 4, None),
            ("=", _, ",") if i >= 2 && word(ts, i - 1) == ":" => {
                (i + 2, Some(ts[i - 2].word.clone()))
            }
            _ => return,
        };
        let raw = word(ts, value);
        if let Some(number) = raw
            .parse::<u16>()
            .ok()
            .or_else(|| numbers.get(raw).copied())
        {
            numbers.insert(op.word.as_str(), number);
            operations.push(Operation {
                name: op.word.clone(),
                number,
                line: op.line,
                domain,
            });
        }
    });
    Ok(operations)
}

pub(super) fn files(roots: &[&str], needles: &[&str]) -> Result<Vec<File>> {
    let mut args = vec![
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
    ];
    args.extend_from_slice(roots);
    let paths = crate::git(&args)?;
    let mut files = Vec::new();
    for path in crate::command::git_paths(&paths)?.collect::<BTreeSet<_>>() {
        if !path.ends_with(".rs") || path.ends_with("/generated.rs") {
            continue;
        }
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e).context(format!("无法读取 {path}")),
        };
        if needles.is_empty() || needles.iter().any(|s| text.contains(s)) {
            files.push(File::new(path, text));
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
    pub(super) fn new(path: &str, text: String) -> Self {
        Self {
            path: path.into(),
            text,
            tokens: OnceCell::new(),
        }
    }

    // 处理器、提交策略和规则引用可能命中同一文件。缓存只随本次命令的源码快照存活。
    pub fn tokens(&self) -> Result<&[Token]> {
        if let Some(parsed) = self.tokens.get() {
            return Ok(parsed);
        }
        let stream = self.text.parse().map_err(|e: proc_macro2::LexError| {
            anyhow::anyhow!("{}:{} 无法分词，{e}", self.path, e.span().start().line)
        })?;
        Ok(self.tokens.get_or_init(|| tokens(stream)))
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
    for file in files(crate::check::SOURCE_ROOTS, &[name])? {
        let tokens = file.tokens()?;
        let mut seen = BTreeSet::new();
        walk(tokens, "", &mut |ts, i, scope| {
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

const METHODS: &[(&str, &str, &str)] = &[
    ("status", "uid", "read"),
    ("status", "wallet_balance", "read"),
    ("status", "wallet_set", "write"),
    ("inventory", "inventory_count", "read"),
    ("inventory", "inventory_set", "write"),
    ("inventory", "inventory_remove", "write"),
    ("inventory", "inventory_remove_with_delta", "write"),
    ("dungeon", "dungeon_stage", "read"),
    ("dungeon", "dungeon_stage_entry", "read"),
    ("dungeon", "dungeon_stage_entry_with_defaults", "read"),
    ("dungeon", "set_dungeon_stage", "write"),
    ("dungeon", "set_dungeon_stage_id", "write"),
    ("dungeon", "put_dungeon_stage_entry", "write"),
    ("dungeon", "seed_dungeon_stage", "write"),
    ("troop", "character_key", "read"),
    ("troop", "owns_character", "read"),
    ("troop", "has_character_or_template", "read"),
    ("troop", "add_favor_point", "write"),
    ("skin", "owns_skin", "read"),
    ("building", "furniture_count", "read"),
    ("building", "update_building_char_ap", "write"),
    ("dnExt", "ext_read", "read"),
    ("dnExt", "ext_get", "read"),
    ("dnExt", "ext_get_str", "read"),
    ("dnExt", "ext_get_i64", "read"),
    ("dnExt", "ext_object_keys", "read"),
    ("dnExt", "ext_set", "write"),
    ("dnExt", "ext_set_i64", "write"),
    ("dnExt", "ext_write", "write"),
    ("dnExt", "ext_remove", "write"),
];

fn path_access(method: &str) -> Option<&'static str> {
    match method {
        "set_value"
        | "set_value_with_delta_root"
        | "set_i64"
        | "set_f64"
        | "set_leaf"
        | "set_leaf_with_delta_root"
        | "set_if_missing"
        | "set_if_missing_or_null"
        | "remove_value"
        | "remove_value_with_delta"
        | "remove_value_inner"
        | "restore_partition"
        | "import_partition_with_delta"
        | "replace_partition"
        | "mark_partition_whole" => Some("write"),
        "get"
        | "get_i64"
        | "get_i64_or_zero"
        | "get_str"
        | "get_f64"
        | "contains"
        | "array_len"
        | "object_snapshot"
        | "object_row"
        | "object_rows"
        | "object_keys"
        | "object_len"
        | "object_stamp"
        | "find_map_str_field"
        | "partition_stamp"
        | "append_partition_json"
        | "shares_partition"
        | "object_at"
        | "slot_at" => Some("read"),
        _ => None,
    }
}

pub(super) fn unborrowed(tokens: &[Token]) -> &[Token] {
    &tokens[usize::from(word(tokens, 0) == "&")..]
}

fn first_key(args: &[Token]) -> &str {
    if word(args, 0) == "[" {
        word(&args[0].inner, 0)
    } else {
        word(args, 0)
    }
}

pub(super) fn binding(ts: &[Token], i: usize) -> Option<(&str, &[Token])> {
    if !matches!(word(ts, i), "let" | "const" | "static") {
        return None;
    }
    let index = i + 1 + usize::from(word(ts, i + 1) == "mut");
    let declaration = ts.get(index + 1..)?;
    let end = declaration.iter().position(|t| t.word == ";")?;
    let eq = declaration[..end].iter().position(|t| t.word == "=")?;
    Some((word(ts, index), unborrowed(&declaration[eq + 1..end])))
}

pub(super) enum StatePath<'a> {
    Partition(&'static str),
    Argument(&'a [Token]),
}

pub(super) fn access(ts: &[Token], i: usize) -> Option<(&'static str, StatePath<'_>)> {
    let previous = word(ts, i.wrapping_sub(1));
    if previous == "fn" {
        return None;
    }
    let mut next = i + 1;
    if word(ts, next) == ":" && word(ts, next + 2) == "<" {
        while next < ts.len() && word(ts, next) != ">" {
            next += 1;
        }
        next += 1;
    }
    if word(ts, next) != "(" {
        return None;
    }
    let method = word(ts, i);
    if let Some(&(partition, _, kind)) = METHODS.iter().find(|(_, name, _)| *name == method) {
        return (partition == "dnExt"
            || previous == "."
            || word(ts, i.wrapping_sub(3)) == "PlayerState")
            .then_some((kind, StatePath::Partition(partition)));
    }
    let kind = path_access(method)?;
    let mut args = ts[next].inner.split(|t| t.word == ",");
    let arg = args.nth(usize::from(method == "shares_partition"))?;
    if word(arg, 0).starts_with('"')
        && !matches!(
            method,
            "partition_stamp"
                | "append_partition_json"
                | "mark_partition_whole"
                | "restore_partition"
                | "import_partition_with_delta"
                | "replace_partition"
                | "shares_partition"
        )
    {
        return None;
    }
    Some((kind, StatePath::Argument(unborrowed(arg))))
}

pub(super) fn state(partition: &str, path: Option<&str>, report: &mut Report) -> Result<()> {
    ensure!(!partition.is_empty(), "请指定分区名");
    let path = path.map(|p| p.replace('\\', "/"));
    let roots = if let Some(root) = path.as_deref() {
        ensure!(std::path::Path::new(root).exists(), "路径不存在「{root}」。");
        vec![root]
    } else {
        vec!["apps/console", "apps/server", "engine", "foundation", "protocol", "rules"]
    };
    let literal = format!("{partition:?}");
    let mut needles = vec![literal.as_str()];
    needles.extend(
        METHODS
            .iter()
            .filter(|(p, _, _)| *p == partition)
            .map(|(_, method, _)| method),
    );
    for file in files(&roots, &needles)? {
        let tokens = file.tokens()?;
        let mut aliases = BTreeMap::new();
        walk(tokens, "", &mut |ts, i, scope| {
            if let Some((name, value)) = binding(ts, i)
                && (word(value, 0) == "[" || word(value, 0).starts_with('"'))
            {
                aliases.insert((scope, name), first_key(value));
            }
            let Some((kind, path)) = access(ts, i) else {
                return;
            };
            match path {
                StatePath::Partition(name) if name != partition => return,
                StatePath::Argument(arg) => {
                    let key = first_key(arg);
                    let root = aliases
                        .get(&(scope, key))
                        .or_else(|| aliases.get(&("", key)))
                        .copied()
                        .unwrap_or(key);
                    if root != literal {
                        return;
                    }
                }
                _ => {}
            }
            let t = &ts[i];
            let label = if scope.is_empty() {
                t.word.clone()
            } else {
                format!("{scope} · {}", t.word)
            };
            report.add(kind, label, &file.path, t.line);
        });
    }
    report.notes.push(format!(
        "在 {} 按字面量、局部路径和专用接口查找分区 {partition}。动态路径、间接调用和同名方法需确认。",
        roots.join("、")
    ));
    Ok(())
}
