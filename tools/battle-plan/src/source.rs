//! 只读加载指定发布的资源，匿名包仅保留含地图网格的关卡数据。

use crate::roster::{OperatorPool, Roster};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{
    Package, Record, fbo,
    resources::{self, sha256},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::File, io::Read, path::Path, sync::OnceLock};

mod bundles;
mod layout;
mod levels;

use layout::ActionLayout;

const LEVEL_HEADER_SIZE: usize = 128;
const LEVEL: &str = "clz_Torappu_LevelData";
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
struct LevelBlob {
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
    levels: BTreeMap<String, LevelBlob>,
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

fn record<'a>(pkg: &'a Package, buf: &'a [u8]) -> Option<Record<'a>> {
    Record::new(buf, fbo::root_table(buf)?, pkg.class(LEVEL)?, &pkg.schema)
}

impl Settings<'_> {
    fn open_release(&self) -> Result<resources::OpenedRelease> {
        ensure!(
            !self.maxed || self.roster.is_none(),
            "满配试算与自有阵容不能同时使用"
        );
        let id = match self.release {
            Some(id) => id.to_owned(),
            None => resources::current_id_if_present(self.resources)?
                .context("missing resource current pointer")?,
        };
        let mut tables = vec![
            "character_table",
            "gamedata_const",
            "stage_table",
            "enemy_database",
            "enemy_handbook_table",
            "range_table",
            "skill_table",
        ];
        if self.maxed || self.roster.is_some() {
            tables.extend([
                "uniequip_table",
                "battle_equip_table",
                "favor_table",
                "char_patch_table",
            ]);
        }
        if self.roster.is_some() {
            tables.push("char_meta_table");
        }
        if self.rogue {
            tables.push("roguelike_topic_table")
        }
        resources::OpenedRelease::open_local(self.resources, &id, Some(&tables))
    }
}

impl Catalog {
    pub fn open(settings: Settings<'_>) -> Result<Self> {
        let opened = settings.open_release()?;
        let mut release = opened.release;
        let pkg = opened.package.context("当前发布缺少内容包")?;
        let version = release
            .manifest
            .res_version
            .take()
            .context("当前发布没有资源版本")?;

        let mut inventory = Inventory::default();
        let levels = levels::load(&settings, &release, &pkg, &mut inventory)?;
        let (layout, layout_name) = layout::detect(&pkg, &levels)?;
        inventory.route_layout = layout_name;
        let entries = levels::index_stages(&pkg, &levels, settings.rogue, &mut inventory)?;

        let source = if settings.maxed {
            Roster::Maxed
        } else {
            Roster::read(&pkg, settings.roster)?
        };
        let roster = OperatorPool::load(&pkg, source)?;
        inventory.operators = roster.ops.len();
        inventory.unsupported_operators = roster.omitted.len();
        Ok(Self {
            pkg,
            roster,
            release: release.id,
            client_version: release.manifest.client_version,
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
