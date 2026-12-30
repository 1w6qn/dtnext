//! 模式关卡的资源引用只从当前内容包读取。来源路径保留多次引用同一地图的差异。
use super::{Entry, levels::asset_name};
use anyhow::{Context, Result};
use dtnext_data::{FieldType, Kind, Package, Record, record::JsonFormat, resources::sha256};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) const TABLES: &[&str] = &[
    "retro_table",
    "handbook_info_table",
    "climb_tower_table",
    "crisis_v2_table",
    "sandbox_perm_table",
    "activity_table",
    "story_review_meta_table",
    "roguelike_table",
    "sandbox_table",
];

pub(crate) fn tables() -> impl Iterator<Item = &'static str> {
    TABLES.iter().copied().chain(["roguelike_topic_table"])
}

#[derive(Clone, Debug, Serialize)]
pub struct ModeSource {
    pub path: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_id: Option<String>,
    pub requires_context: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
    #[serde(skip)]
    pub(crate) hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_stage: Option<String>,
}

impl ModeSource {
    fn new(
        path: String,
        kind: &str,
        stage_id: Option<&str>,
        value: Option<&impl Serialize>,
    ) -> Result<Self> {
        let hash = value
            .map(serde_json::to_vec)
            .transpose()?
            .map(|v| sha256(&v));
        let mut gaps = Vec::new();
        if hash.is_none() {
            gaps.push("incomplete_record".into());
        }
        let gap = match kind {
            "HandbookStoryStageData" => Some("memory_roster_unverified"),
            "TrainingCampStageData" => Some("training_script_not_simulated"),
            "ActAutoChessData_ActAutoChessBattleData" => Some("auto_chess_rules_not_simulated"),
            "FireworkData_LevelData" => Some("firework_actions_not_simulated"),
            "roguelike_table" | "sandbox_table" => Some("legacy_mode_rules_not_simulated"),
            _ => None,
        };
        if let Some(gap) = gap {
            gaps.push(gap.into());
        }
        Ok(Self {
            path,
            kind: kind.into(),
            stage_id: stage_id.map(str::to_owned),
            requires_context: !matches!(
                kind,
                "StageData" | "HandbookStoryStageData" | "TrainingCampStageData"
            ),
            gaps,
            hash,
            linked_stage: None,
        })
    }

    pub(crate) fn table(&self) -> &str {
        self.path.split('/').next().unwrap_or_default()
    }

    fn bind(self, mut entry: Entry) -> Entry {
        let table = self.table().trim_end_matches("_table");
        let label: String = self
            .stage_id
            .as_deref()
            .unwrap_or(&entry.asset)
            .chars()
            .take(64)
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let suffix = sha256(self.path.as_bytes());
        entry.id = format!("mode_{table}_{label}_{}", &suffix[..16]);
        entry.mode = Some(self);
        entry
    }
}

pub(crate) fn read(pkg: &Package, stages: &Package, table: &str) -> Result<Option<Vec<Entry>>> {
    let Some(data) = pkg.table(table) else {
        return Ok(None);
    };
    let mut result = Vec::new();
    if matches!(table, "roguelike_table" | "sandbox_table") {
        let Some(bytes) = data.json() else {
            return Ok(None);
        };
        legacy(pkg, &dtnext_json::from_slice(bytes)?, table, &mut result)?;
    } else {
        let Some(root) = pkg.root(table) else {
            return Ok(None);
        };
        if table == "roguelike_topic_table" {
            replacements(root, &mut result)?;
        } else {
            let mut paths = BTreeMap::new();
            reaches_stage(pkg, root.class_name(), &mut paths);
            visit(stages, root, &paths, table, &mut result)?;
        }
    }
    Ok(Some(result))
}

fn replacements(root: Record<'_>, result: &mut Vec<Entry>) -> Result<()> {
    for topic in root.records("Details") {
        let theme = topic.nonempty_str("Key").context("缺少主题标识")?;
        let detail = topic.table("Value").context("缺少主题内容")?;
        for stage in detail.records("Stages") {
            let id = stage.nonempty_str("Key").context("缺少主题关卡标识")?;
            let row = stage.table("Value").context("缺少主题关卡")?;
            let Some(alternatives) = row.list("LevelReplaceIds") else {
                continue;
            };
            if alternatives.is_empty() {
                continue;
            }
            let value = JsonFormat::Strict.record(row);
            let mut add = |field: &str, level: &str, manual: bool| -> Result<()> {
                let path = format!(
                    "roguelike_topic_table/Details/{theme}/Value/Stages/{id}/Value/{field}"
                );
                let selected = value.as_ref().map(|row| (row, field, level));
                let mut source =
                    ModeSource::new(path, "RoguelikeGameStageData", Some(id), selected.as_ref())?;
                if manual {
                    source.gaps.push("manual_level_replacement".into());
                }
                source.linked_stage = Some(id.into());
                let mut entry = Entry::from_record("", row, None);
                entry.asset = asset_name(level);
                result.push(source.bind(entry));
                Ok(())
            };
            if let Some(base) = row.nonempty_str("LevelId") {
                add("LevelId", base, true)?;
            }
            for i in 0..alternatives.len() {
                let level = alternatives.str(i).context("无法读取主题关卡替换项")?;
                add(
                    &format!("LevelReplaceIds/{i}"),
                    level,
                    i + 1 != alternatives.len(),
                )?;
            }
        }
    }
    Ok(())
}

// 仅沿 schema 中可能到达关卡记录的字段遍历，避免展开整张大型活动表。
fn reaches_stage(pkg: &Package, name: &str, paths: &mut BTreeMap<String, bool>) -> bool {
    if let Some(&yes) = paths.get(name) {
        return yes;
    }
    paths.insert(name.into(), false);
    let Some(class) = pkg.class(name) else {
        return false;
    };
    let mut yes = class.field("LevelId").is_some();
    for next in class
        .fields
        .iter()
        .filter_map(|field| field.class.as_deref())
    {
        yes |= reaches_stage(pkg, next, paths);
    }
    paths.insert(name.into(), yes);
    yes
}

fn visit(
    stages: &Package,
    row: Record<'_>,
    paths: &BTreeMap<String, bool>,
    path: &str,
    result: &mut Vec<Entry>,
) -> Result<()> {
    if row.class().field("LevelId").is_some() {
        let id = ["StageId", "SubStageId", "Id"]
            .into_iter()
            .find_map(|k| row.nonempty_str(k));
        let level = row.nonempty_str("LevelId");
        let kind = row.class_name().trim_start_matches("clz_Torappu_");
        let path = format!("{path}/{}", id.or(level).unwrap_or("?"));
        let mut source = ModeSource::new(path, kind, id, JsonFormat::Strict.record(row).as_ref())?;
        // 烟花活动的 LevelId 存放 stage_table 的原始键，不能把它直接当作地图文件名。
        let linked = if kind == "FireworkData_LevelData" {
            level.and_then(|id| stages.stage(id).map(|stage| (id, stage)))
        } else {
            None
        };
        let entry = if let Some((id, stage)) = linked {
            source.stage_id = Some(id.to_owned());
            source.linked_stage = Some(id.to_owned());
            Entry::from_record("", stage, None)
        } else {
            let mut entry = Entry::from_record("", row, None);
            if entry.code.is_empty() {
                entry.code = row
                    .nonempty_str("LevelCode")
                    .or_else(|| row.nonempty_str("StageCode"))
                    .unwrap_or_default()
                    .into();
            }
            if entry.name.is_empty() {
                entry.name = row.nonempty_str("LevelName").unwrap_or_default().into();
            }
            if row.class().field("Difficulty").is_none() {
                source.gaps.push("mode_normal_difficulty_assumed".into());
                entry.difficulty = 1;
            }
            if row.class().field("MaxSlot").is_none() {
                source.gaps.push("mode_squad_limit_unverified".into());
            }
            entry
        };
        result.push(source.bind(entry));
        return Ok(());
    }
    for field in &row.class().fields {
        if !field
            .class
            .as_ref()
            .is_some_and(|class| paths.get(class) == Some(&true))
        {
            continue;
        }
        let name = field.name.as_str();
        match field.kind {
            FieldType::Scalar(Kind::Table) => {
                if let Some(child) = row.table(name) {
                    visit(stages, child, paths, &format!("{path}/{name}"), result)?;
                }
            }
            FieldType::List(Kind::Table) => {
                for (i, child) in row.record_positions(name) {
                    let key = child
                        .nonempty_str("Key")
                        .map_or_else(|| i.to_string(), str::to_owned);
                    visit(
                        stages,
                        child,
                        paths,
                        &format!("{path}/{name}/{key}"),
                        result,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn legacy(pkg: &Package, value: &Value, path: &str, result: &mut Vec<Entry>) -> Result<()> {
    match value {
        Value::Object(row) => {
            if let Some(level) = row.get("levelId").and_then(Value::as_str) {
                let text = |key: &str| {
                    row.get(key)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                };
                let id = text("stageId").or_else(|| text("id"));
                let kind = path.split('/').next().unwrap_or(path);
                let mut source = ModeSource::new(path.to_owned(), kind, id, Some(value))?;
                let difficulty = match text("difficulty") {
                    Some(name) => pkg
                        .enum_value("enum__Torappu_LevelData_Difficulty", name)
                        .unwrap_or(0),
                    None => {
                        source.gaps.push("mode_normal_difficulty_assumed".into());
                        1
                    }
                };
                source.gaps.push("mode_squad_limit_unverified".into());
                result.push(source.bind(Entry {
                    id: String::new(),
                    code: text("code").unwrap_or_default().into(),
                    name: text("name").unwrap_or_default().into(),
                    asset: asset_name(level),
                    difficulty,
                    slots: 12,
                    predefined: false,
                    available: false,
                    script_only: false,
                    topic: None,
                    mode: None,
                }));
            }
            for (key, child) in row {
                if child.is_object() || child.is_array() {
                    legacy(pkg, child, &format!("{path}/{key}"), result)?;
                }
            }
        }
        Value::Array(rows) => {
            for (i, child) in rows.iter().enumerate() {
                legacy(pkg, child, &format!("{path}/{i}"), result)?;
            }
        }
        _ => {}
    }
    Ok(())
}
