use anyhow::{Context as _, Result};
use dtnext_data::Package;
use serde_json::{Map, Value};

const TABLE: &str = "sandbox_perm_table";
const ROOT: &str = "clz_Torappu_SandboxPermTable";
const ITEM_TYPE: &str = "enum__Torappu_SandboxPermItemType";

pub struct Content {
    pub(super) topics: Value,
    pub(super) basic: Value,
    pub(super) items: Value,
}

impl Content {
    pub fn load(package: &Package) -> Result<Option<Self>> {
        let Some(table) = package.table(TABLE) else {
            return Ok(None);
        };
        if let Some(bytes) = &table.json {
            let root: Value = dtnext_json::from_slice(bytes)?;
            return Ok(Some(Self {
                topics: root["detail"]["sandboxV2TemplateData"].clone(),
                basic: root["basicInfo"].clone(),
                items: root["itemData"].clone(),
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
        let mut items = read_rows("ItemData")?;
        for row in items.values_mut() {
            if let Some(label) = row["itemType"]
                .as_i64()
                .and_then(|value| package.enum_name(ITEM_TYPE, value))
            {
                row["itemType"] = Value::from(label);
            }
        }
        Ok(Some(Self {
            topics: Value::Object(topics),
            basic: Value::Object(basic),
            items: Value::Object(items),
        }))
    }
}
