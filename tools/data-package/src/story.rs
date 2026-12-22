//! 只读本机安装的 AVG 文本，不启动客户端。

mod catalogue;
mod rift_orders {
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
                    let (name, requires) =
                        c.strip_prefix('!').map_or((c, true), |name| (name, false));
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
            let when_reserved =
                when_reserved.context("AVG order is not gated by reservation state")?;
            ensure!(
                cases.insert((when_reserved, path.clone())),
                "duplicate complete AVG path"
            );
            output.push(json!({"whenReserved":when_reserved,"path":path,"rift":rift}));
        }
        Ok(json!({(script_id):{"topic":topic,"orders":output}}))
    }
}
use dtnext_data::resources::sha256;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use crate::update::installed::{ManifestSource, ResourcePaths};
use anyhow::{Context, Result, bail, ensure};
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::json;

const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_BUNDLE: u64 = 64 * 1024 * 1024;
const MAX_STORY: usize = 2 * 1024 * 1024;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// 列出本机已安装资源里的剧情；没有回顾记录时分类为空。
    List {
        #[arg(long)]
        game_dir: PathBuf,
        /// 匹配安装原包时才读取剧情标题和分类。
        #[arg(long, value_name = "DIR")]
        package: Option<PathBuf>,
        /// 按剧情 ID、章节名、标题或关卡编号筛选。
        #[arg(long)]
        search: Option<String>,
    },
    /// 阅读单条剧情；默认输出整理后的对白与旁白。
    Read {
        #[arg(long)]
        game_dir: PathBuf,
        /// 匹配安装原包时才读取剧情标题和分类。
        #[arg(long, value_name = "DIR", conflicts_with_all = ["plain", "rift_revisits"])]
        package: Option<PathBuf>,
        #[arg(long)]
        id: String,
        /// list 返回的可选资源包定位信息。
        #[arg(long)]
        bundle: Option<String>,
        /// 目录返回的脚本摘要；用于同名脚本或检测刷新后的内容变化。
        #[arg(long)]
        sha256: Option<String>,
        /// 复用已扫描的目录；和 --bundle 同用时，不跨包读取标题或分类。
        #[arg(long, requires = "sha256")]
        source_id: Option<String>,
        /// 不整理对白，保留原始 AVG 脚本。
        #[arg(long)]
        raw: bool,
        /// 只输出文本，便于重定向到用户选择的位置。
        #[arg(long)]
        plain: bool,
        /// 从固有陌域 AVG 提取完整选项路径的规则 JSON，不输出本地化文本。
        #[arg(long, conflicts_with_all = ["raw", "plain"])]
        rift_revisits: bool,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version_id: String,
    ab_infos: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    ab_size: u64,
    #[serde(default)]
    md5: String,
}

struct Bundle {
    path: PathBuf,
    length: u64,
    hot: bool,
}

struct Inventory {
    paths: ResourcePaths,
    manifest: ManifestSource,
    manifest_bytes: Vec<u8>,
    version_id: String,
    bundles: BTreeMap<String, Bundle>,
    missing_bundles: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Story<'a> {
    id: String,
    title: String,
    sha256: String,
    category: Option<&'static str>,
    category_source: Option<&'static str>,
    bundle: &'a str,
    bytes: usize,
}

fn read_local(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let path = path.canonicalize()?;
    ensure!(path.starts_with(root), "资源文件越过游戏安装目录");
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "资源文件不是普通文件或超过大小限制"
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "资源超过大小限制");
    Ok(bytes)
}

fn anonymous(name: &str) -> Option<&str> {
    let file = name.strip_prefix("anon/")?;
    let stem = file.strip_suffix(".bin")?;
    (stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(file)
}

impl Inventory {
    fn open(game: &Path) -> Result<Self> {
        let paths = ResourcePaths::open(game)?;
        let root = &paths.root;
        let base = &paths.factory;
        let hot = &paths.hot;
        let base_path = base.join("hot_update_list.json");
        let base_bytes =
            read_local(root, &base_path, MAX_MANIFEST).context("无法读取游戏安装资源清单")?;
        let factory: Manifest =
            dtnext_json::from_slice(&base_bytes).context("游戏安装资源清单格式无效")?;
        let manifest = paths.active_manifest()?;
        let prefer_hot = manifest.hot;
        let (manifest_bytes, hot_manifest) = if prefer_hot {
            let bytes =
                read_local(root, &manifest.path, MAX_MANIFEST).context("无法读取热更新资源清单")?;
            let list: Manifest =
                dtnext_json::from_slice(&bytes).context("热更新资源清单格式无效")?;
            (bytes, Some(list))
        } else {
            (base_bytes, None)
        };
        let active = hot_manifest.as_ref().unwrap_or(&factory);
        let factory: BTreeMap<_, _> = factory
            .ab_infos
            .iter()
            .filter_map(|entry| Some((anonymous(&entry.name)?, entry)))
            .collect();
        let mut bundles = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut missing_bundles = 0;
        for entry in &active.ab_infos {
            let Some(name) = anonymous(&entry.name) else {
                continue;
            };
            ensure!(seen.insert(name), "资源清单中存在重复的匿名资源包");
            ensure!(seen.len() <= 4096, "匿名资源包数量超过限制");
            let locate = |dir: &Path| {
                let file = dir.join("anon").join(name).canonicalize().ok()?;
                let meta = file.metadata().ok()?;
                (file.starts_with(root)
                    && meta.is_file()
                    && meta.len() == entry.ab_size
                    && (1..=MAX_BUNDLE).contains(&entry.ab_size))
                .then_some(file)
            };
            let local = prefer_hot
                .then(|| locate(&hot))
                .flatten()
                .map(|p| (p, true))
                .or_else(|| {
                    let old = factory.get(name)?;
                    if !prefer_hot
                        || (!entry.md5.is_empty()
                            && old.md5 == entry.md5
                            && old.ab_size == entry.ab_size)
                    {
                        locate(&base).map(|p| (p, false))
                    } else {
                        None
                    }
                });
            if let Some((path, hot)) = local {
                bundles.insert(
                    name.to_owned(),
                    Bundle {
                        path,
                        length: entry.ab_size,
                        hot,
                    },
                );
            } else {
                missing_bundles += 1;
            }
        }
        ensure!(
            !bundles.is_empty(),
            "没有可读取的本机资源包，请先完成游戏资源更新"
        );
        Ok(Self {
            paths,
            manifest,
            manifest_bytes,
            version_id: active.version_id.clone(),
            bundles,
            missing_bundles,
        })
    }

    fn source_id(&self) -> String {
        format!("{}:{}", self.manifest.hot, sha256(&self.manifest_bytes))
    }

    fn verify_manifest(&self) -> Result<()> {
        ensure!(
            self.paths.active_manifest()? == self.manifest
                && read_local(&self.paths.root, &self.manifest.path, MAX_MANIFEST)?
                    == self.manifest_bytes,
            "游戏资源正在更新，更新结束后请重试"
        );
        Ok(())
    }

    fn assets(&self, bundle: &Bundle) -> Result<Vec<dtnext_unityfs::TextAsset>> {
        let bytes = read_local(&self.paths.root, &bundle.path, MAX_BUNDLE)
            .with_context(|| format!("无法读取本机资源包 {}", bundle.path.display()))?;
        ensure!(
            bytes.len() as u64 == bundle.length,
            "资源文件大小已变化，请重新载入目录"
        );
        dtnext_unityfs::extract_text_assets(&bytes)
    }

    fn ordered(&self) -> Vec<(&String, &Bundle)> {
        let mut entries: Vec<_> = self.bundles.iter().collect();
        entries
            .sort_by_key(|(name, bundle)| (!bundle.hot, std::cmp::Reverse(bundle.length), *name));
        entries
    }
}

fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-' | b'#' | b'.'))
}

fn story_text(asset: dtnext_unityfs::TextAsset) -> Option<(String, String)> {
    if !valid_id(&asset.name) || asset.script.len() > MAX_STORY {
        return None;
    }
    let text = String::from_utf8(asset.script).ok()?;
    let meaningful = text.trim_start_matches('\u{feff}').trim_start();
    let structured = meaningful.starts_with('[')
        && meaningful.lines().take(12).any(|line| {
            line.trim_start().strip_prefix('[').is_some_and(|cue| {
                matches!(
                    cue_key(cue).as_str(),
                    "header"
                        | "dialog"
                        | "name"
                        | "background"
                        | "charslot"
                        | "blocker"
                        | "decision"
                        | "voicewithin"
                        | "narration"
                        | "tutorial"
                        | "popupdialog"
                        | "title"
                        | "multiline"
                        | "sticker"
                        | "subtitle"
                )
            })
        });
    (structured
        && !text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t')))
    .then_some((asset.name, text))
}

fn cue_key(cue: &str) -> String {
    cue.split(|ch: char| matches!(ch, '(' | '=' | ']') || ch.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn header_title(text: &str) -> Option<&str> {
    let line = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .lines()
        .next()?;
    let end = cue_end(line)?;
    let cue = &line[1..end];
    if cue_key(cue) != "header" {
        return None;
    }
    [
        attribute(cue, "name"),
        attribute(cue, "title"),
        Some(&line[end + 1..]),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty())
}

fn cue_end(line: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        } else if ch == ']' {
            return Some(index);
        }
    }
    None
}

fn attribute<'a>(cue: &'a str, key: &str) -> Option<&'a str> {
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in cue.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(delimiter) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        }
        if ch != '=' {
            continue;
        }
        let lhs = cue[..i].trim_end();
        let start = lhs
            .char_indices()
            .rev()
            .find(|(_, ch)| !ch.is_ascii_alphanumeric() && *ch != '_')
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        if !lhs[start..].eq_ignore_ascii_case(key) {
            continue;
        }
        let data = cue[i + 1..].trim_start();
        let q = data.chars().next()?;
        if !matches!(q, '"' | '\'') {
            continue;
        }
        let mut escaped = false;
        for (end, ch) in data[1..].char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                return Some(&data[1..1 + end]);
            }
        }
    }
    None
}

fn transcript(text: &str) -> String {
    let mut view = String::new();
    // Long tutorial cues continue onto the next line with a backslash.
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    for line in joined
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Some(end) = line.starts_with('[').then(|| cue_end(line)).flatten() {
            let cue = &line[1..end];
            let key = cue_key(cue);
            let body = line[end + 1..].trim();
            match key.as_str() {
                "name" | "multiline" => {
                    if let (Some(speaker), false) = (attribute(cue, "name"), body.is_empty()) {
                        view.push_str(speaker);
                        view.push_str("：");
                    }
                }
                "sticker" | "subtitle" => {
                    if let Some(text) = attribute(cue, "text").filter(|s| !s.trim().is_empty()) {
                        view.push_str(text);
                        view.push('\n');
                    }
                }
                "decision" => {
                    if let Some(options) = attribute(cue, "options") {
                        view.push_str("【选项】");
                        view.push_str(&options.replace(';', " / "));
                        view.push('\n');
                    }
                }
                "predicate" => {
                    if let Some(reference) =
                        attribute(cue, "references").filter(|ref_| !ref_.is_empty())
                    {
                        view.push_str("【分支 ");
                        view.push_str(reference);
                        view.push_str("】\n");
                    }
                }
                "header" => continue,
                _ => {}
            }
            if !body.is_empty() {
                view.push_str(body);
                view.push('\n');
            }
        } else if !line.starts_with("//") {
            view.push_str(line);
            view.push('\n');
        }
    }
    view
}

fn print_json(value: &serde_json::Value) -> Result<()> {
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    out.write_all(b"\n")?;
    Ok(())
}

pub(crate) fn run(command: Command) -> Result<()> {
    match command {
        Command::List {
            game_dir,
            package,
            search,
        } => {
            let inventory = Inventory::open(&game_dir)?;
            let query = search.unwrap_or_default().trim().to_ascii_lowercase();
            let mut stories = BTreeMap::new();
            let mut review = catalogue::Review::default();
            let mut unreadable_bundles = 0;
            for (name, bundle) in inventory.ordered() {
                match inventory.assets(bundle) {
                    Ok(assets) => {
                        for mut asset in assets {
                            if review.observe(&mut asset) {
                                continue;
                            }
                            let Some((id, text)) = story_text(asset) else {
                                continue;
                            };
                            stories
                                .entry((id, sha256(text.as_bytes())))
                                .or_insert_with(|| {
                                    (name, text.len(), header_title(&text).map(str::to_owned))
                                });
                        }
                    }
                    Err(_) => unreadable_bundles += 1,
                }
            }
            inventory.verify_manifest()?;
            let entries = review.entries(package.as_deref())?;
            let mut counts = BTreeMap::new();
            for (id, _) in stories.keys() {
                *counts.entry(id.to_ascii_lowercase()).or_insert(0) += 1;
            }
            let stories: Vec<_> = stories
                .into_iter()
                .filter_map(|((id, hash), (bundle, bytes, header))| {
                    let key = id.to_ascii_lowercase();
                    let duplicates = counts[&key] > 1;
                    let entry = if duplicates {
                        None
                    } else {
                        entries.get(&key).and_then(Option::as_ref)
                    };
                    let mut title = entry
                        .and_then(|row| row.title.clone())
                        .or(header)
                        .unwrap_or_else(|| id.clone());
                    if duplicates {
                        title.push_str(&format!(" · {}", &hash[..8]));
                    }
                    let category = entry.and_then(|row| row.category);
                    (key.contains(&query)
                        || title.to_ascii_lowercase().contains(&query)
                        || category.is_some_and(|label| label.contains(&query)))
                    .then_some(Story {
                        id,
                        title,
                        sha256: hash,
                        category,
                        category_source: category.map(|_| "storyReview"),
                        bundle,
                        bytes,
                    })
                })
                .collect();
            print_json(
                &json!({"versionId":inventory.version_id,"stories":stories,"sourceId":inventory.source_id(),"missingBundles":inventory.missing_bundles,"unreadableBundles":unreadable_bundles}),
            )
        }
        Command::Read {
            game_dir,
            package,
            id,
            bundle,
            sha256: expected,
            source_id,
            raw,
            plain,
            rift_revisits,
        } => {
            let id = id.trim();
            ensure!(valid_id(id), "剧情 ID 格式不合法，请从列表选择");
            let inventory = Inventory::open(&game_dir)?;
            if let Some(expected) = &source_id {
                ensure!(
                    *expected == inventory.source_id(),
                    "游戏资源已变化，请刷新剧情目录"
                );
            }
            if let Some(name) = bundle.as_ref() {
                ensure!(
                    inventory.bundles.contains_key(name),
                    "剧情资源包未安装或已更新，请重新读取目录"
                );
            }
            let lookup_review = package.is_some();
            let mut matches = BTreeMap::new();
            let mut named_versions = BTreeSet::new();
            let mut review = catalogue::Review::default();
            for (name, current) in inventory.ordered() {
                let selected = bundle.as_ref().is_none_or(|wanted| wanted == name);
                if !selected && !lookup_review {
                    continue;
                }
                let assets = match inventory.assets(current) {
                    Ok(assets) => assets,
                    Err(_) if !selected || bundle.is_none() => continue,
                    Err(error) => return Err(error),
                };
                for mut asset in assets {
                    if (lookup_review && review.observe(&mut asset))
                        || !asset.name.eq_ignore_ascii_case(id)
                    {
                        continue;
                    }
                    let Some((name, source)) = story_text(asset) else {
                        continue;
                    };
                    let hash = sha256(source.as_bytes());
                    if lookup_review {
                        named_versions.insert((name.clone(), hash.clone()));
                    }
                    if selected
                        && expected
                            .as_ref()
                            .is_none_or(|wanted| wanted.eq_ignore_ascii_case(&hash))
                    {
                        matches.entry((name, hash)).or_insert(source);
                    }
                }
            }
            inventory.verify_manifest()?;
            if matches.keys().any(|(name, _)| name == id) {
                matches.retain(|(name, _), _| name == id);
            }
            ensure!(
                matches.len() <= 1,
                "存在多份同名剧情，请从目录选择对应的 --bundle 和 --sha256"
            );
            let Some(((name, hash), source)) = matches.into_iter().next() else {
                if expected.is_some() {
                    bail!("所选剧情已变化或不再可用，请刷新目录");
                }
                bail!("本机资源找不到剧情 {id}，请从目录选择或更新游戏资源");
            };
            let source = source.as_str();
            if rift_revisits {
                return print_json(&rift_orders::projection(&name, source)?);
            }
            let rendered;
            let view = if raw {
                source
            } else {
                rendered = transcript(source);
                &rendered
            };
            if plain {
                let mut out = std::io::stdout().lock();
                out.write_all(view.as_bytes())?;
                if !view.ends_with('\n') {
                    out.write_all(b"\n")?;
                }
                Ok(())
            } else {
                let entries = review.entries(package.as_deref())?;
                let entry = if named_versions.len() == 1 {
                    entries
                        .get(&name.to_ascii_lowercase())
                        .and_then(Option::as_ref)
                } else {
                    None
                };
                let category = entry.and_then(|row| row.category);
                let title = entry
                    .and_then(|row| row.title.as_deref())
                    .or_else(|| header_title(source))
                    .unwrap_or(&name);
                let current_source = source_id.unwrap_or_else(|| inventory.source_id());
                print_json(
                    &json!({"id":name,"title":title,"sha256":hash,"sourceId":current_source,"category":category,"categorySource":category.map(|_| "storyReview"),"text":view,"raw":raw,"versionId":inventory.version_id}),
                )
            }
        }
    }
}
