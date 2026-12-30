use super::{Entry, Inventory, LEVEL_HEADER_SIZE, LevelBlob, bundles::Bundles, modes, record};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record};
use dtnext_unityfs::TextAsset;
use std::{collections::BTreeMap, sync::OnceLock};

const MAX_LEVELS: usize = 32_768;
const MAX_LEVEL_BYTES: usize = 512 * 1024 * 1024;

#[derive(Default)]
struct LevelIndex {
    levels: BTreeMap<String, LevelBlob>,
    total_bytes: usize,
}

impl LevelIndex {
    fn insert(&mut self, pkg: &Package, mut asset: TextAsset) -> Result<()> {
        // 脚本、过场和地图可能同名，只收录实际含地图网格的关卡。
        asset.name.make_ascii_lowercase();
        if !asset.name.starts_with("level_") {
            return Ok(());
        }
        let Some(bytes) = asset.script.get(LEVEL_HEADER_SIZE..) else {
            return Ok(());
        };
        let Some(root) = record(pkg, bytes) else {
            return Ok(());
        };
        if root
            .table("MapData")
            .and_then(|m| m.table("Map"))
            .is_none_or(|m| !m.has("MatrixData"))
        {
            return Ok(());
        }
        let name = asset.name;
        if let Some(prev) = self.levels.get(&name) {
            ensure!(prev.data() == bytes, "同名关卡内容冲突: {name}");
            return Ok(());
        }
        self.total_bytes += bytes.len();
        ensure!(
            self.total_bytes <= MAX_LEVEL_BYTES && self.levels.len() < MAX_LEVELS,
            "关卡数据超过内存限制"
        );
        self.levels.insert(
            name,
            LevelBlob {
                script: asset.script,
                hash: OnceLock::new(),
            },
        );
        Ok(())
    }
}

pub(super) fn load(
    bundles: &Bundles<'_>,
    pkg: &Package,
    inventory: &mut Inventory,
) -> Result<BTreeMap<String, LevelBlob>> {
    inventory.anonymous = bundles.entries.len();
    let mut index = LevelIndex::default();
    for (stem, meta) in &bundles.entries {
        let Some(blob) = bundles.read(stem, meta, inventory)? else {
            continue;
        };
        let assets = dtnext_unityfs::extract_text_assets(&blob)
            .with_context(|| format!("解析匿名资源包 {stem}"))?;
        for asset in assets {
            index.insert(pkg, asset)?;
        }
    }
    let levels = index.levels;
    ensure!(
        !levels.is_empty(),
        "没有发现匹配的关卡资源（已校验 {} 包，来源不符 {} 包，缺少 {} 包）；请核对 --cache 或提供同版本 --game",
        inventory.from_install + inventory.from_cache,
        inventory.stale,
        inventory.missing.saturating_sub(inventory.stale)
    );
    inventory.levels = levels.len();
    Ok(levels)
}

impl Inventory {
    fn count_stage(&mut self, entry: &Entry) {
        self.story_only += usize::from(entry.script_only);
        self.playable_records += usize::from(!entry.script_only);
        self.indexed_records += usize::from(entry.available && !entry.script_only);
        self.rogue_records += usize::from(entry.topic.is_some() && !entry.script_only);
        self.mode_records += usize::from(entry.mode.is_some() && !entry.script_only);
        self.challenges += usize::from(entry.difficulty > 1);
    }
}

impl Entry {
    pub(crate) fn rogue_topic(&self) -> Option<&str> {
        self.topic.as_deref().or_else(|| {
            self.mode
                .as_ref()?
                .path
                .strip_prefix("roguelike_topic_table/Details/")?
                .split('/')
                .next()
        })
    }

    pub(super) fn from_record(id: &str, row: Record<'_>, topic: Option<&str>) -> Self {
        let level = row.str("LevelId").unwrap_or_default();
        let script_only = row.bool("IsStoryOnly").unwrap_or_default();
        let difficulty = row.i64("Difficulty").unwrap_or(0);
        Self {
            id: id.to_owned(),
            code: row.str("Code").unwrap_or_default().to_string(),
            name: row.str("Name").unwrap_or_default().to_string(),
            asset: asset_name(level),
            difficulty,
            slots: row.i64("MaxSlot").filter(|v| *v > 0).unwrap_or(12).min(12) as usize,
            predefined: row.bool("IsPredefined").unwrap_or_default()
                || difficulty > 1 && row.bool("IsHardPredefined").unwrap_or_default(),
            available: false,
            script_only,
            topic: topic.map(str::to_owned),
            mode: None,
        }
    }
}

pub(super) fn asset_name(level: &str) -> String {
    level
        .rsplit('/')
        .next()
        .unwrap_or(level)
        .to_ascii_lowercase()
}

pub(super) fn index_stages(
    pkg: &Package,
    levels: &BTreeMap<String, LevelBlob>,
    rogue: bool,
    include_modes: bool,
    inventory: &mut Inventory,
) -> Result<BTreeMap<String, Entry>> {
    let mut entries = BTreeMap::new();
    let mut insert = |mut entry: Entry| -> Result<()> {
        entry.available = levels.contains_key(&entry.asset);
        inventory.count_stage(&entry);
        let id = entry.id.clone();
        ensure!(
            entries.insert(id.clone(), entry).is_none(),
            "关卡键冲突: {id}"
        );
        Ok(())
    };
    for id in pkg.keys("stage_table", "Stages").context("缺少关卡表")? {
        let row = pkg.stage(&id).context("关卡记录无效")?;
        insert(Entry::from_record(&id, row, None))?;
    }
    // 集成战略关卡独立于 stage_table，不能从显示编号推断资源。
    if rogue {
        const TOPIC: &str = "roguelike_topic_table";
        for theme in pkg.keys(TOPIC, "Details").context("缺少主题数据")? {
            let cfg = pkg
                .record(TOPIC, "Details", &theme)
                .context("缺少集成战略主题")?;
            for rec in cfg.records("Stages") {
                let id = rec.str("Key").context("缺少主题关卡 ID")?;
                let row = rec.table("Value").context("主题关卡记录缺失")?;
                let mut entry = Entry::from_record(id, row, Some(&theme));
                // RoguelikeDataUtil.GetStageFinalLevelId 取替换列表末项，只有空表才用原图。
                if let Some(alternatives) = row.list("LevelReplaceIds").filter(|v| !v.is_empty()) {
                    let level = alternatives
                        .str(alternatives.len() - 1)
                        .filter(|s| !s.is_empty())
                        .with_context(|| format!("无法读取主题关卡 {id} 的最终替换项"))?;
                    entry.asset = asset_name(level);
                }
                insert(entry)?;
            }
        }
    }
    if include_modes {
        for table in modes::tables() {
            if let Some(records) = modes::read(pkg, pkg, table)? {
                for entry in records {
                    insert(entry)?;
                }
            }
        }
    }
    Ok(entries)
}
