//! Version-bound, read-only input. Only anonymous TextAssets containing a LevelData grid
//! are retained; no client dependency, login, service or player database is needed.
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{
    Package, Record, fbo,
    resources::{self, sha256},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::roster::{OperatorPool, Roster};

const BUNDLE_LIMIT: u64 = 64 * 1024 * 1024;
const LIST_LIMIT: u64 = 32 * 1024 * 1024;
const MAX_BUNDLES: usize = 4096;
const MAX_LEVELS: usize = 32_768;
const MAX_LEVEL_BYTES: usize = 512 * 1024 * 1024;
const LEVEL_HEADER_SIZE: usize = 128;
const LEVEL: &str = "clz_Torappu_LevelData";
const ACTION: &str = "clz_Torappu_LevelData_WaveData_FragmentData_ActionData";
pub const MODEL: &str = "dtnext/grid-replay-v5";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub model: String,
    pub release: String,
    pub package: String,
    pub version: String,
    pub stage: String,
    pub asset: String,
    pub level_hash: String,
    pub roster_hash: String,
    /// Mixed-radix scenario index, only on explicitly bound random maps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<u64>,
}

pub struct Settings<'a> {
    pub resources: &'a Path,
    pub release: Option<&'a str>,
    pub cache: &'a Path,
    pub game: Option<&'a Path>,
    pub roster: Option<&'a Path>,
    pub maxed: bool,
    pub rogue: bool,
}

#[derive(Default, Debug, Serialize)]
pub struct Inventory {
    pub anonymous: usize,
    pub from_cache: usize,
    pub from_install: usize,
    pub missing: usize,
    pub stale: usize,
    pub levels: usize,
    pub challenges: usize,
    pub rogue_records: usize,
    pub playable_records: usize,
    pub indexed_records: usize,
    pub story_only: usize,
    pub operators: usize,
    pub unsupported_operators: usize,
    pub route_layout: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub id: String,
    pub code: String,
    pub name: String,
    pub asset: String,
    pub difficulty: i64,
    pub slots: usize,
    pub predefined: bool,
    pub available: bool,
    pub script_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

#[derive(Debug)]
pub(crate) struct LevelBlob {
    script: Vec<u8>,
    hash: OnceLock<String>,
}

impl LevelBlob {
    fn data(&self) -> &[u8] {
        &self.script[LEVEL_HEADER_SIZE..]
    }
}

pub struct Catalog {
    pub(crate) pkg: Package,
    pub(crate) client_version: Option<String>,
    pub(crate) roster: OperatorPool,
    pub release: String,
    pub version: String,
    pub inventory: Inventory,
    pub entries: BTreeMap<String, Entry>,
    pub(crate) levels: BTreeMap<String, LevelBlob>,
    pub(crate) layout: ActionLayout,
}

pub fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let f = File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
    let meta = f.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "不是普通文件或超过大小限制: {}",
        path.display()
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 == meta.len(), "资源读取时发生变化");
    Ok(bytes)
}

fn local(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = path.canonicalize()?;
    ensure!(file.starts_with(root), "资源路径越界");
    read_file(&file, limit)
}

fn entries(bytes: &[u8]) -> Result<BTreeMap<String, Value>> {
    let mut value: Value = dtnext_json::from_slice(bytes)?;
    let mut entries = BTreeMap::new();
    let rows = value.get_mut("abInfos").and_then(Value::as_array_mut)
        .context("热更新清单缺少 abInfos")?;
    for meta in std::mem::take(rows) {
        let Some(stem) = meta["name"].as_str().and_then(|s| s.strip_prefix("anon/")) else {
            continue;
        };
        let stem = stem.strip_suffix(".bin").context("匿名资源扩展名错误")?;
        ensure!(
            stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit()),
            "匿名资源名错误"
        );
        ensure!(
            entries.len() < MAX_BUNDLES && entries.insert(stem.to_owned(), meta).is_none(),
            "匿名资源过多或重复"
        );
    }
    ensure!(!entries.is_empty(), "没有匿名资源清单");
    Ok(entries)
}

// The same content may be republished with a different download ordering (cid).
// Ignore it only when matching two actual manifests, never infer it from a filename.
fn same_bundle(left: &Value, right: &Value) -> bool {
    let (Some(a), Some(b)) = (left.as_object(), right.as_object()) else {
        return left == right;
    };
    a.len() - usize::from(a.contains_key("cid")) == b.len() - usize::from(b.contains_key("cid"))
        && a.iter().all(|(key, value)| key == "cid" || b.get(key) == Some(value))
}

// The full workspace enables serde_json/preserve_order whereas the standalone
// binary may not. Accept only the exact metadata or its canonical sorted form.
// Never drop fields or weaken the independent bundle length/hash checks.
fn metadata_stamps(meta: &Value) -> impl Iterator<Item = String> {
    let bytes = serde_json::to_vec(meta).expect("JSON value");
    let canonical = std::iter::once_with(move || {
        let mut sorted = meta.clone();
        sorted.sort_all_objects();
        serde_json::to_vec(&sorted).expect("JSON value")
    });
    std::iter::once(sha256(&bytes))
        .chain(canonical.filter(move |b| *b != bytes).map(|b| sha256(&b)))
}

fn verified_history(
    root: &Path,
    active_id: &str,
    active_hash: &str,
    active: &BTreeMap<String, Value>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut stamps = BTreeMap::<String, BTreeSet<String>>::new();
    let mut seen = BTreeSet::from([active_hash.to_owned()]);
    let Ok(dirs) = fs::read_dir(root.join("releases")) else {
        return stamps;
    };
    for dir in dirs.flatten() {
        let Some(id) = dir.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if id == active_id || id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(m) = resources::read_release_manifest(&dir.path(), &id) else {
            continue;
        };
        let Some(hash) = m.files.get("hot_update_list.json") else {
            continue;
        };
        if seen.contains(hash) {
            continue;
        }
        let Ok(bytes) = read_file(&dir.path().join("hot_update_list.json"), LIST_LIMIT) else {
            continue;
        };
        if sha256(&bytes) != *hash {
            continue;
        }
        seen.insert(hash.clone());
        let Ok(old) = entries(&bytes) else { continue };
        for (stem, meta) in old {
            if active.get(&stem).is_some_and(|now| same_bundle(&meta, now)) {
                stamps
                    .entry(stem)
                    .or_default()
                    .extend(metadata_stamps(&meta));
            }
        }
    }
    stamps
}

struct Installed {
    root: PathBuf,
    /// The install contains both base data and replacements; only read a file if its
    /// own directory manifest matches the selected release.
    sources: Vec<(PathBuf, BTreeMap<String, Value>)>,
}

impl Installed {
    fn open(game: &Path) -> Result<Self> {
        let root = game.canonicalize().context("无法访问游戏目录")?;
        let data = root.join("Arknights_Data");
        let mut sources = vec![];
        for dir in [
            data.join("PersistentData/Bundles"),
            data.join("StreamingAssets/AB/Windows"),
        ] {
            let path = dir.join("hot_update_list.json");
            if !path.try_exists()? {
                continue;
            }
            let manifest = local(&root, &path, LIST_LIMIT)?;
            sources.push((dir, entries(&manifest)?));
        }
        ensure!(!sources.is_empty(), "游戏目录内缺少资源清单");
        Ok(Self { root, sources })
    }
    fn get(&self, stem: &str, meta: &Value) -> Result<Option<Vec<u8>>> {
        for (dir, items) in &self.sources {
            if !items.get(stem).is_some_and(|old| same_bundle(old, meta)) {
                continue;
            }
            let path = dir.join("anon").join(format!("{stem}.bin"));
            if !path.try_exists()? {
                continue;
            }
            let bytes = local(&self.root, &path, BUNDLE_LIMIT)?;
            ensure!(
                Some(bytes.len() as u64) == meta["abSize"].as_u64(),
                "游戏资源大小不符: {stem}"
            );
            return Ok(Some(bytes));
        }
        Ok(None)
    }
}

fn cached(
    root: &Path,
    stem: &str,
    meta: &Value,
    known: impl FnOnce(&str) -> bool,
) -> Result<Option<Vec<u8>>> {
    let p = root.join(format!("anon_{stem}.dat"));
    let mark = p.with_extension("json");
    if !p.try_exists()? || !mark.try_exists()? {
        return Ok(None);
    }
    let saved: Value = dtnext_json::from_slice(&local(root, &mark, 4096)?)?;
    let stamp = saved["metadata"].as_str().context("缓存缺少来源戳")?;
    if !metadata_stamps(meta).any(|s| s == stamp) && !known(stamp) {
        return Ok(None);
    }
    let bytes = local(root, &p, BUNDLE_LIMIT)?;
    ensure!(
        Some(bytes.len() as u64) == meta["totalSize"].as_u64() && saved["sha256"] == sha256(&bytes),
        "资源缓存哈希或长度不符: {stem}"
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() == 1, "资源缓存条目数量错误");
    let entry = zip.by_index(0)?;
    ensure!(
        Some(entry.size()) == meta["abSize"].as_u64() && entry.size() <= BUNDLE_LIMIT,
        "资源包展开长度不符"
    );
    let mut b = Vec::with_capacity(entry.size() as usize);
    entry.take(BUNDLE_LIMIT + 1).read_to_end(&mut b)?;
    ensure!(
        Some(b.len() as u64) == meta["abSize"].as_u64(),
        "资源展开不完整"
    );
    Ok(Some(b))
}

fn record<'a>(pkg: &'a Package, buf: &'a [u8]) -> Option<Record<'a>> {
    Record::new(buf, fbo::root_table(buf)?, pkg.class(LEVEL)?, &pkg.schema)
}

#[derive(Debug, Copy, Clone)]
pub(crate) struct ActionLayout {
    route: usize,
    extra: Option<usize>,
    flags: SpawnLayout,
}

#[derive(Debug, Copy, Clone)]
struct SpawnLayout {
    hidden: usize,
    group: usize,
    pack: usize,
    dont_block: usize,
    weight: usize,
    unharmful: usize,
    block: usize,
    not_count: Option<usize>,
}

pub(crate) struct ActionFlags<'a> {
    pub hidden: Option<&'a str>,
    pub group: Option<&'a str>,
    pub pack: Option<&'a str>,
    pub random: bool,
    pub gate: bool,
    pub unharmful: bool,
    pub nonstandard: bool,
    pub block: bool,
}

impl SpawnLayout {
    fn read<'a>(self, buf: &'a [u8], a: Record<'_>) -> Result<ActionFlags<'a>> {
        let field = |k| fbo::field_pos(buf, a.pos(), k);
        let word = |k| -> Result<Option<&'a str>> {
            field(k)
                .map(|p| -> Result<&'a str> {
                    ensure!(p % 4 == 0, "unaligned_action_group");
                    let raw = fbo::string_bytes(buf, p).context("invalid_action_group")?;
                    ensure!(raw.len() <= 4096 && !raw.contains(&0), "invalid_action_tag");
                    Ok(std::str::from_utf8(raw)?)
                })
                .transpose()
                .map(|s| s.filter(|v| !v.is_empty()))
        };
        let flag = |k| -> Result<bool> {
            let v = field(k).map_or(0, |p| buf[p]);
            ensure!(v <= 1, "invalid_action_flag");
            Ok(v == 1)
        };
        let hidden = word(self.hidden)?;
        let group = word(self.group)?;
        let pack = word(self.pack)?;
        let random = group.is_some() || pack.is_some();
        let gate = !flag(self.dont_block)?;
        let unharmful = flag(self.unharmful)?;
        let nonstandard = match self.not_count {
            Some(k) => flag(k)?,
            None => false,
        };
        let block = flag(self.block)?;
        Ok(ActionFlags {
            hidden,
            group,
            pack,
            random,
            gate,
            nonstandard,
            unharmful,
            block,
        })
    }
}

impl ActionLayout {
    pub fn flags<'a>(self, buf: &'a [u8], a: Record<'_>) -> Result<ActionFlags<'a>> {
        self.flags.read(buf, a)
    }
    pub fn weight(self, buf: &[u8], a: Record<'_>) -> Result<i64> {
        let Some(offset) = fbo::field_pos(buf, a.pos(), self.flags.weight) else {
            return Ok(0);
        };
        fbo::read_int(buf, offset, 4)
            .filter(|n| *n >= 0)
            .context("invalid_choice_weight")
    }
    pub fn route(self, buf: &[u8], a: Record<'_>) -> Result<(usize, bool)> {
        let index = fbo::field_pos(buf, a.pos(), self.route)
            .map(|p| {
                fbo::read_int(buf, p, 4)
                    .and_then(|x| usize::try_from(x).ok())
                    .context("路径索引不是非负整数")
            })
            .transpose()?
            .unwrap_or_default();
        let ext = self
            .extra
            .and_then(|k| fbo::field_pos(buf, a.pos(), k))
            .map(|p| buf.get(p).copied().context("路径类型字段截断"))
            .transpose()?
            .unwrap_or_default();
        ensure!(ext <= 1, "路径类型字段不是布尔值");
        Ok((index, ext == 1))
    }
}

fn detect_layout(
    pkg: &Package,
    levels: &BTreeMap<String, LevelBlob>,
) -> Result<(ActionLayout, String)> {
    let c = pkg.class(ACTION).context("缺少波次 schema")?;
    let slot = |name| {
        c.field(name)
            .map(|x| x.slot)
            .context("missing_action_field")
    };
    let route = slot("RouteIndex")?;
    let extra = c.field("UseExtraRoute").map(|v| v.slot);
    // LevelData's in-memory declaration can contain [NonSerialized]
    // useExtraRoute and notCountInTotal. Omitting the former shifts *all*
    // following fields by one vtable entry. In particular the next boolean
    // is blockFragment, not an ExtraRoutes selector. Derive both candidates
    // from the package and validate them against the whole release.
    let offset = usize::from(extra.is_some()) * 2;
    ensure!(
        extra.is_none_or(|n| n + offset == route),
        "unsupported_action_layout"
    );
    let candidate = |compact: bool| -> Result<ActionLayout> {
        let field = |name| {
            slot(name)?
                .checked_sub(if compact { offset } else { 0 })
                .context("bad_action_offset")
        };
        Ok(ActionLayout {
            route: field("RouteIndex")?,
            extra: if compact { None } else { extra },
            flags: SpawnLayout {
                hidden: field("HiddenGroup")?,
                group: field("RandomSpawnGroupKey")?,
                pack: field("RandomSpawnGroupPackKey")?,
                dont_block: field("DontBlockWave")?,
                weight: field("Weight")?,
                unharmful: field("IsUnharmfulAndAlwaysCountAsKilled")?,
                block: field("BlockFragment")?,
                not_count: if compact {
                    None
                } else {
                    c.field("NotCountInTotal").map(|k| k.slot)
                },
            },
        })
    };
    let layouts = [candidate(false)?, candidate(true)?];
    let mut votes = [0u64; 2];
    let mut tags = [0usize; 2];
    for l in levels.values() {
        let data = l.data();
        let Some(row) = record(pkg, data) else {
            continue;
        };
        let cap = [
            row.list("Routes").map_or(0, |v| v.len()),
            row.list("ExtraRoutes").map_or(0, |v| v.len()),
        ];
        for a in row
            .records("Waves")
            .flat_map(|w| w.records("Fragments"))
            .flat_map(|f| f.records("Actions"))
        {
            if a.i64("ActionType").unwrap_or_default() != 0 {
                continue;
            }
            let mut valid = [false; 2];
            for (i, layout) in layouts.iter().enumerate() {
                if fbo::field_pos(data, a.pos(), layout.route).is_some_and(|p| p % 4 != 0) {
                    continue;
                }
                if !layout
                    .route(data, a)
                    .is_ok_and(|(j, x)| j < cap[x as usize])
                {
                    continue;
                }
                if let Ok(flags) = layout.flags(data, a) {
                    valid[i] = true;
                    tags[i] += usize::from(flags.hidden.is_some())
                }
            }
            match valid {
                [true, false] => votes[0] += 1,
                [false, true] => votes[1] += 1,
                _ => {}
            }
        }
    }
    ensure!(
        votes[0] == 0 || votes[1] == 0,
        "资源包中的波次二进制布局不一致: {votes:?}"
    );
    ensure!(extra.is_none() || votes != [0; 2], "无法区分关卡动作布局");
    let i = usize::from(extra.is_none() || votes[1] != 0);
    let layout = layouts[i];
    let name = if i == 0 {
        "declared"
    } else {
        "serialized-only"
    };
    Ok((
        layout,
        format!(
            "{name} ({} unambiguous actions); hidden slot {} ({} UTF-8 group tags)",
            votes[i], layout.flags.hidden, tags[i]
        ),
    ))
}

impl Catalog {
    pub fn open(settings: Settings<'_>) -> Result<Self> {
        ensure!(!settings.maxed || settings.roster.is_none(), "满配试算与自有阵容不能同时使用");
        let id = match settings.release {
            Some(id) => id.to_owned(),
            None => resources::current_id_if_present(settings.resources)?
                .context("missing resource current pointer")?,
        };
        let mut tables = vec![
            "character_table",
            "stage_table",
            "enemy_database",
            "enemy_handbook_table",
            "range_table",
            "skill_table",
        ];
        if settings.maxed || settings.roster.is_some() {
            tables.extend(["uniequip_table", "battle_equip_table", "favor_table", "char_patch_table"]);
        }
        if settings.rogue {
            tables.push("roguelike_topic_table")
        }
        let opened = resources::OpenedRelease::open_local(settings.resources, &id, Some(&tables))?;
        let r = opened.release;
        let pkg = opened.package.context("当前发布缺少内容包")?;
        let version = r
            .manifest
            .res_version
            .context("当前发布没有资源版本")?;
        let active_hash = r
            .manifest
            .files
            .get("hot_update_list.json")
            .context("资源清单未绑定发布")?;
        let manifest = read_file(&r.root.join("hot_update_list.json"), LIST_LIMIT)?;
        ensure!(sha256(&manifest) == *active_hash, "资源清单未绑定发布");
        let active = entries(&manifest)?;
        drop(manifest);
        let install = settings.game.map(Installed::open).transpose()?;
        let cache = settings.cache.canonicalize().ok();
        ensure!(
            install.is_some() || cache.is_some(),
            "未找到本地资源缓存，请设置 --game 或 --cache"
        );
        let mut inventory = Inventory {
            anonymous: active.len(),
            ..Inventory::default()
        };
        let mut levels = BTreeMap::<String, LevelBlob>::new();
        let mut total_bytes = 0;
        let mut historical = None;
        for (stem, meta) in &active {
            let mut blob = None;
            if let Some(install) = &install {
                blob = install.get(stem, meta)?;
                inventory.from_install += usize::from(blob.is_some());
            }
            if blob.is_none()
                && let Some(cache) = &cache
            {
                blob = cached(cache, stem, meta, |stamp| {
                    historical
                        .get_or_insert_with(|| {
                            verified_history(settings.resources, &r.id, active_hash, &active)
                        })
                        .get(stem)
                        .is_some_and(|known| known.contains(stamp))
                })?;
                if blob.is_none() && cache.join(format!("anon_{stem}.dat")).is_file() {
                    inventory.stale += 1;
                }
                inventory.from_cache += usize::from(blob.is_some());
            }
            let Some(blob) = blob else {
                inventory.missing += 1;
                continue;
            };
            let assets = dtnext_unityfs::extract_text_assets(&blob)
                .with_context(|| format!("解析匿名资源包 {stem}"))?;
            for mut a in assets {
                // Scripts, cutscenes and maps can share the same basename.
                a.name.make_ascii_lowercase();
                if !a.name.starts_with("level_") {
                    continue;
                }
                let Some(bytes) = a.script.get(LEVEL_HEADER_SIZE..) else {
                    continue;
                };
                let Some(root) = record(&pkg, bytes) else {
                    continue;
                };
                if root
                    .table("MapData")
                    .and_then(|m| m.table("Map"))
                    .is_none_or(|m| !m.has("MatrixData"))
                {
                    continue;
                }
                let name = a.name;
                if let Some(prev) = levels.get(&name) {
                    ensure!(prev.data() == bytes, "同名关卡内容冲突: {name}");
                    continue;
                }
                total_bytes += bytes.len();
                ensure!(
                    total_bytes <= MAX_LEVEL_BYTES && levels.len() < MAX_LEVELS,
                    "关卡数据超过内存限制"
                );
                levels.insert(
                    name,
                    LevelBlob {
                        script: a.script,
                        hash: OnceLock::new(),
                    },
                );
            }
        }
        ensure!(
            !levels.is_empty(),
            "没有发现匹配的关卡资源（已校验 {} 包，来源不符 {} 包，缺少 {} 包）；请核对 --cache 或提供同版本 --game",
            inventory.from_install + inventory.from_cache, inventory.stale, inventory.missing.saturating_sub(inventory.stale)
        );
        inventory.levels = levels.len();
        let (layout, layout_name) = detect_layout(&pkg, &levels)?;
        inventory.route_layout = layout_name;
        let mut entries = BTreeMap::new();
        for id in pkg.keys("stage_table", "Stages").context("缺少关卡表")? {
            let row = pkg
                .record("stage_table", "Stages", &id)
                .context("关卡记录无效")?;
            let level = row.str("LevelId").unwrap_or_default();
            let script_only = row.bool("IsStoryOnly").unwrap_or_default() || level.is_empty();
            let asset = level
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let available = levels.contains_key(&asset);
            let difficulty = row.i64("Difficulty").unwrap_or(0);
            inventory.story_only += usize::from(script_only);
            inventory.playable_records += usize::from(!script_only);
            inventory.indexed_records += usize::from(available && !script_only);
            inventory.challenges += usize::from(difficulty > 1);
            let slot_limit = row.i64("MaxSlot").unwrap_or(-1);
            let e = Entry {
                id: id.clone(),
                code: row.str("Code").unwrap_or_default().to_string(),
                name: row.str("Name").unwrap_or_default().to_string(),
                asset,
                difficulty,
                slots: if slot_limit > 0 {
                    slot_limit.min(12) as usize
                } else {
                    12
                },
                predefined: row.bool("IsPredefined").unwrap_or_default()
                    || row.bool("IsHardPredefined").unwrap_or_default() && difficulty > 1,
                available,
                script_only,
                topic: None,
            };
            entries.insert(id, e);
        }
        // Roguelike variants use their own resource records, independent of
        // stage_table. Never infer an encounter by translating its display code.
        if settings.rogue {
            const TOPIC: &str = "roguelike_topic_table";
            for theme in pkg.keys(TOPIC, "Details").context("缺少主题数据")? {
                let cfg = pkg
                    .record(TOPIC, "Details", &theme)
                    .context("缺少集成战略主题")?;
                for rec in cfg.records("Stages") {
                    let id = rec.str("Key").context("缺少主题关卡 ID")?;
                    let row = rec.table("Value").context("主题关卡记录缺失")?;
                    let level = row.str("LevelId").unwrap_or_default();
                    let asset = level
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let difficulty = row.i64("Difficulty").unwrap_or_default();
                    let available = levels.contains_key(&asset);
                    let script_only =
                        level.is_empty() || row.bool("IsStoryOnly").unwrap_or_default();
                    let slots =
                        row.i64("MaxSlot").filter(|v| *v > 0).unwrap_or(12).min(12) as usize;
                    let e = Entry {
                        id: id.to_owned(),
                        code: row.str("Code").unwrap_or_default().into(),
                        name: row.str("Name").unwrap_or_default().into(),
                        asset,
                        difficulty,
                        slots,
                        predefined: row.bool("IsPredefined").unwrap_or_default()
                            || difficulty > 1 && row.bool("IsHardPredefined").unwrap_or_default(),
                        available,
                        script_only,
                        topic: Some(theme.clone()),
                    };
                    ensure!(
                        entries.insert(id.to_string(), e).is_none(),
                        "主题关卡键冲突: {id}"
                    );
                    inventory.story_only += usize::from(script_only);
                    inventory.playable_records += usize::from(!script_only);
                    inventory.indexed_records += usize::from(available && !script_only);
                    inventory.rogue_records += usize::from(!script_only);
                    inventory.challenges += usize::from(difficulty > 1);
                }
            }
        }
        let source = if settings.maxed { Roster::Maxed } else { Roster::read(settings.roster)? };
        let roster = OperatorPool::load(&pkg, source)?;
        inventory.operators = roster.ops.len();
        inventory.unsupported_operators = roster.omitted.len();
        Ok(Self {
            pkg,
            roster,
            release: r.id,
            client_version: r.manifest.client_version,
            version,
            inventory,
            entries,
            levels,
            layout,
        })
    }

    pub fn stage(&self, key: &str) -> Result<&Entry> {
        ensure!(!key.is_empty(), "关卡名为空");
        if let Some(row) = self.entries.get(key) {
            return Ok(row);
        }
        let mut matches = self
            .entries
            .values()
            .filter(|s| !s.script_only && s.difficulty <= 1 && s.code.eq_ignore_ascii_case(key));
        let Some(first) = matches.next() else {
            bail!("找不到关卡 {key}，请提供完整 stageId")
        };
        ensure!(
            matches.next().is_none(),
            "关卡代码 {key} 不唯一，请使用完整 stageId"
        );
        Ok(first)
    }

    pub(crate) fn root<'a>(&'a self, entry: &Entry) -> Result<(Record<'a>, &'a [u8], Identity)> {
        ensure!(!entry.script_only, "story_only");
        let l = self.levels.get(&entry.asset).context("missing_level")?;
        let identity = Identity {
            model: MODEL.into(),
            release: self.release.clone(),
            package: self.pkg.content_hash.clone(),
            version: self.version.clone(),
            stage: entry.id.clone(),
            asset: entry.asset.clone(),
            level_hash: l.hash.get_or_init(|| sha256(l.data())).clone(),
            roster_hash: self.roster.hash.clone(),
            variant: None,
        };
        Ok((
            record(&self.pkg, l.data()).context("invalid_level")?,
            l.data(),
            identity,
        ))
    }
}
