use dtnext_rules_core::tables::SANDBOX_TABLE as TABLE;
use anyhow::{Context as _, Result};
use dtnext_data::Package;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const ROOT: &str = "clz_Torappu_SandboxPermTable";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RacingBoxRule {
    minimum_base_level: i64,
    pub(super) capture_box_capacity: i64,
    pub(super) unlock_achievement: String,
    rearing_box_capacities: Vec<RacingTier>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RacingTier {
    base_level: i64,
    capacity: i64,
}

impl RacingBoxRule {
    pub(super) fn rearing_capacity(&self, level: i64) -> Option<i64> {
        self.rearing_box_capacities.iter()
            .filter(|tier| tier.base_level <= level)
            .max_by_key(|tier| tier.base_level)
            .map(|tier| tier.capacity)
    }

    fn load(package: &Package) -> Result<BTreeMap<String, Self>> {
        let Some(bytes) = package.rule_data("sandbox-racing") else { return Ok(BTreeMap::new()) };
        let rules: BTreeMap<String, Self> =
            dtnext_json::from_slice(bytes).context("解码源石虫箱补充规则")?;
        for (topic, rule) in &rules {
            let levels: BTreeSet<_> = rule.rearing_box_capacities.iter()
                .map(|tier| tier.base_level)
                .collect();
            anyhow::ensure!(
                !topic.is_empty()
                    && !rule.unlock_achievement.is_empty()
                    && rule.minimum_base_level > 0
                    && rule.capture_box_capacity > 0
                    && levels.contains(&rule.minimum_base_level)
                    && levels.len() == rule.rearing_box_capacities.len()
                    && rule.rearing_box_capacities.iter().all(|tier| {
                        tier.base_level >= rule.minimum_base_level && tier.capacity > 0
                    }),
                "源石虫箱补充规则无效：{topic}",
            );
        }
        Ok(rules)
    }
}

pub struct Content {
    pub(super) topics: Value,
    pub(super) basic: Value,
    pub(super) items: Value,
    pub(super) racing: BTreeMap<String, RacingBoxRule>,
}

impl Content {
    pub fn load(package: &Package) -> Result<Option<Self>> {
        let Some(table) = package.table(TABLE) else {
            return Ok(None);
        };
        let racing = RacingBoxRule::load(package).unwrap_or_else(|error| {
            tracing::warn!(%error, "源石虫箱补充配置无效，未启用新解锁与扩容");
            BTreeMap::new()
        });
        if let Some(bytes) = table.json() {
            let mut root: Value = dtnext_json::from_slice(bytes)?;
            return Ok(Some(Self {
                topics: root["detail"]["sandboxV2TemplateData"].take(),
                basic: root["basicInfo"].take(),
                items: Value::Object(super::super::sandbox::items(package, root["itemData"].take())?),
                racing,
            }));
        }

        let root = package
            .root_record(TABLE, ROOT)
            .context("读取生息演算内容表根记录")?;
        let detail = root.table("Detail").context("读取生息演算主题表")?;
        let mut topics = Map::new();
        if let Some(list) = detail.list("SandboxV2TemplateData") {
            for index in 0..list.len() {
                let row = list.table(index).context("读取沙洲遗闻主题记录")?;
                let id = row.str("Key").context("读取沙洲遗闻主题 ID")?;
                let content = row
                    .table("Value")
                    .and_then(|record| record.json())
                    .with_context(|| format!("解码沙洲遗闻主题 {id}"))?;
                topics.insert(id.to_owned(), content);
            }
        }
        if topics.is_empty() {
            return Ok(None);
        }

        let read_rows = |field: &str| -> Result<Map<String, Value>> {
            let keys = package
                .keys(TABLE, field)
                .with_context(|| format!("缺少 {TABLE}.{field}"))?;
            keys.into_iter()
                .map(|key| {
                    let row = package
                        .record(TABLE, field, &key)
                        .and_then(|record| record.json())
                        .with_context(|| format!("解码 {TABLE}.{field}[{key}]"))?;
                    Ok((key, row))
                })
                .collect()
        };
        let basic = read_rows("BasicInfo")?;
        let items = super::super::sandbox::items(package, Value::Object(read_rows("ItemData")?))?;
        Ok(Some(Self {
            topics: Value::Object(topics),
            basic: Value::Object(basic),
            items: Value::Object(items),
            racing,
        }))
    }
}
