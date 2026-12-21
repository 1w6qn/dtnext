use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;

use crate::{record::validate_json_record, resources::sha256, Package, Record};

pub const CUSTOM_CONTENT_MAX_BYTES: usize = 8 * 1024 * 1024;
const CHARACTER: (&str, &str) = ("character_table", "Characters");
const SKILL: (&str, &str) = ("skill_table", "Skills");
const SKIN: (&str, &str) = ("skin_table", "CharSkins");
const STAGE: (&str, &str) = ("stage_table", "Stages");
const STAGE_WINDOW: (&str, &str) = ("stage_table", "StageValidInfo");
const STAGE_START: (&str, &str) = ("stage_table", "StageStartConds");
const ZONE: (&str, &str) = ("zone_table", "Zones");
const STORY: (&str, &str) = ("story_table", "Stories");
const REVIEW: (&str, &str) = ("story_review_table", "StoryReviews");

type Rows = BTreeMap<String, usize>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    base_content_hash: String,
    records: Vec<CustomContentEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomContentEntry {
    pub table: String,
    pub container: String,
    pub id: String,
    pub fields: Value,
}

pub struct CustomContent {
    hash: String,
    records: Vec<CustomContentEntry>,
    tables: BTreeMap<String, BTreeMap<String, Rows>>,
}

impl CustomContent {
    pub(super) fn load(package: &Package, bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= CUSTOM_CONTENT_MAX_BYTES,
            "自定义内容超过 8 MiB"
        );
        let json = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        let mut manifest: Manifest = dtnext_json::from_slice(json).context("解析自定义内容 JSON")?;
        ensure!(
            manifest.version == 1,
            "不支持的自定义内容版本 {}",
            manifest.version
        );
        ensure!(
            !package.content_hash.is_empty() && manifest.base_content_hash == package.content_hash,
            "自定义内容要求基础包 {}，当前为 {}",
            manifest.base_content_hash,
            package.content_hash,
        );
        ensure!(!manifest.records.is_empty(), "自定义内容没有记录");
        let mut tables = BTreeMap::<String, BTreeMap<String, Rows>>::new();
        for (index, entry) in manifest.records.iter_mut().enumerate() {
            let label = || format!("{}.{}[{}]", entry.table, entry.container, entry.id);
            if (entry.table.as_str(), entry.container.as_str()) == CHARACTER {
                if let Some(value) = entry.fields.get_mut("Profession") {
                    *value = crate::enums::custom_profession(value)
                        .with_context(|| format!("{}: 无效的职业序号或名称 {value}", label()))?
                        .into();
                }
            }
            Self::validate_entry(package, entry).with_context(label)?;
            let rows = tables
                .entry(entry.table.clone())
                .or_default()
                .entry(entry.container.clone())
                .or_default();
            ensure!(
                rows.insert(entry.id.clone(), index).is_none(),
                "{}: 自定义记录 ID 重复",
                label()
            );
        }
        Ok(Self {
            hash: sha256(bytes),
            records: manifest.records,
            tables,
        })
    }

    fn validate_entry(package: &Package, entry: &CustomContentEntry) -> Result<()> {
        let identity = match (entry.table.as_str(), entry.container.as_str()) {
            CHARACTER => None,
            SKILL => Some("SkillId"),
            SKIN => Some("SkinId"),
            STAGE => Some("StageId"),
            STAGE_WINDOW | STAGE_START => None,
            ZONE => Some("ZoneID"),
            STORY | REVIEW => Some("Id"),
            _ => bail!("不支持在此容器新增记录"),
        };
        ensure!(
            !entry.id.is_empty()
                && entry.id.len() <= 256
                && entry
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.#/".contains(&b)),
            "无效的记录 ID",
        );
        let table = package.table(&entry.table).context("基础包缺表")?;
        let index = table
            .indexes
            .get(&entry.container)
            .context("基础包缺容器索引")?;
        let meta = table
            .containers
            .get(&entry.container)
            .context("基础包缺容器定义")?;
        let class_name = meta.class.as_deref().context("容器值缺记录类型")?;
        ensure!(
            table.fbo().is_some()
                && meta.key_kind == "utf8"
                && meta.value_type.strip_prefix("dict__string__") == Some(class_name),
            "容器必须是带索引的字符串键记录字典",
        );
        ensure!(
            index.find(entry.id.as_bytes()).is_none(),
            "ID 已存在于基础包"
        );
        let class = package.class(class_name).context("基础包缺记录 schema")?;
        validate_json_record(&entry.fields, class, &package.schema)?;
        if let Some(field) = identity {
            ensure!(
                entry.fields[field].as_str() == Some(&entry.id),
                "{field} 必须与记录 ID 一致"
            );
        }
        Ok(())
    }

    pub fn sha256(&self) -> &str {
        &self.hash
    }

    /// 已校验的记录，保持原清单顺序。
    pub fn records(&self) -> &[CustomContentEntry] {
        &self.records
    }

    pub(super) fn fields(&self, table: &str, container: &str, key: &str) -> Option<&Value> {
        let index = *self.rows(table, container)?.get(key)?;
        Some(&self.records[index].fields)
    }

    pub(super) fn rows(&self, table: &str, container: &str) -> Option<&Rows> {
        self.tables.get(table)?.get(container)
    }

    pub(super) fn validate_references(&self, package: &Package) -> Result<()> {
        let mut review_ids = BTreeSet::new();
        if self.rows(REVIEW.0, REVIEW.1).is_some() {
            let index = &package.tables[REVIEW.0].indexes[REVIEW.1];
            for (key, _) in index.iter() {
                let Some(group) = std::str::from_utf8(key)
                    .ok()
                    .and_then(|id| package.record(REVIEW.0, REVIEW.1, id))
                else {
                    continue;
                };
                for item in list_rows(group, "InfoUnlockDatas") {
                    if let Some(id) = item.str("StoryId") {
                        review_ids.insert(id);
                    }
                }
            }
        }
        for (table, containers) in &self.tables {
            for (container, rows) in containers {
                for id in rows.keys() {
                    let kind = (table.as_str(), container.as_str());
                    let record = package
                        .record(kind.0, kind.1, id)
                        .context("读取自定义记录")?;
                    self.validate_row(package, kind, id, record, &mut review_ids)
                        .with_context(|| format!("{table}.{container}[{id}]"))?;
                }
            }
        }
        Ok(())
    }

    fn validate_row<'a>(
        &self,
        package: &Package,
        kind: (&str, &str),
        id: &str,
        row: Record<'a>,
        review_ids: &mut BTreeSet<&'a str>,
    ) -> Result<()> {
        match kind {
            CHARACTER => {
                required_string(row, "Name")?;
                let first_phase = row.list("Phases").and_then(|phases| phases.table(0));
                ensure!(
                    first_phase
                        .and_then(|phase| phase.i64("MaxLevel"))
                        .is_some_and(|level| level > 0),
                    "Phases[0].MaxLevel 必须大于 0"
                );
                for skill in list_rows(row, "Skills") {
                    require_reference(package, SKILL, skill, "SkillId")?;
                }
            }
            SKIN => require_reference(package, CHARACTER, row, "CharId")?,
            STAGE => {
                required_string(row, "Code")?;
                require_reference(package, ZONE, row, "ZoneId")?;
                if row.bool("IsStoryOnly") != Some(true) {
                    required_string(row, "LevelId")?;
                }
                for condition in list_rows(row, "UnlockCondition") {
                    ensure!(condition.str("StageId") != Some(id), "前置关卡指向自身");
                    require_reference(package, STAGE, condition, "StageId")?;
                }
                if let Some(drops) = row.table("StageDropInfo") {
                    validate_character_rewards(package, drops, "DisplayDetailRewards")?;
                }
            }
            STAGE_WINDOW | STAGE_START => {
                ensure!(
                    self.rows(STAGE.0, STAGE.1)
                        .is_some_and(|stages| stages.contains_key(id)),
                    "附属记录只能用于同一文件中的自定义关卡"
                );
            }
            STORY => {
                if let Some(condition) = row.table("Condition") {
                    validate_required_stages(package, condition)?;
                }
                validate_character_rewards(package, row, "CompletedRewards")?;
            }
            REVIEW => {
                for item in list_rows(row, "InfoUnlockDatas") {
                    let story_id = required_string(item, "StoryId")?;
                    ensure!(review_ids.insert(story_id), "回顾剧情 ID {story_id} 重复");
                    required_string(item, "StoryTxt")?;
                    validate_required_stages(package, item)?;
                }
                validate_character_rewards(package, row, "Rewards")?;
            }
            _ => {}
        }
        Ok(())
    }
}

pub fn read_custom_content_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take((CUSTOM_CONTENT_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= CUSTOM_CONTENT_MAX_BYTES, "自定义内容超过 8 MiB");
    Ok(bytes)
}

fn list_rows<'a>(row: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    let list = row.list(field);
    (0..list.map_or(0, |list| list.len())).filter_map(move |i| list?.table(i))
}

fn required_string<'a>(row: Record<'a>, field: &str) -> Result<&'a str> {
    row.str(field)
        .filter(|value| !value.trim().is_empty())
        .with_context(|| format!("{field} 必须为非空字符串"))
}

fn require_reference(
    package: &Package,
    target: (&str, &str),
    row: Record<'_>,
    field: &str,
) -> Result<()> {
    let id = required_string(row, field)?;
    ensure!(
        package.record(target.0, target.1, id).is_some(),
        "{field} 引用不存在的 ID {id}"
    );
    Ok(())
}

fn validate_required_stages(package: &Package, row: Record<'_>) -> Result<()> {
    for stage in list_rows(row, "RequiredStages") {
        require_reference(package, STAGE, stage, "StageId")?;
    }
    Ok(())
}

fn validate_character_rewards(package: &Package, row: Record<'_>, field: &str) -> Result<()> {
    for item in list_rows(row, field) {
        if item
            .i64("Type")
            .and_then(|value| package.enum_name(crate::enums::ITEM_TYPE, value))
            == Some("CHAR")
        {
            require_reference(package, CHARACTER, item, "Id").with_context(|| field.to_owned())?;
        }
    }
    Ok(())
}
