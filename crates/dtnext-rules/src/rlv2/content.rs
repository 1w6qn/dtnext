//! 内容包条目读取：主题藏品、物品类型和分队升级关系。

use dtnext_data::{Package, Record};

use super::{RLV2_DETAILS, RLV2_TABLE};

/// Filter Stages keys without sorting: package order is part of deterministic generation.
pub(super) fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Stages") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if key.starts_with(prefix) {
            out.push(key.to_string());
        }
    }
    out
}

/// 内容包 Relics 条目里的一个 buff：Key 是效果名，Blackboard 是键值对表。
pub(super) struct RelicBuff {
    pub(super) key: String,
    pub(super) entries: Vec<(String, Option<f64>, Option<String>)>,
}

impl RelicBuff {
    pub(super) fn num(&self, key: &str) -> Option<f64> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, num, _)| *num)
    }

    pub(super) fn text(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(k, _, _)| k == key)
            .and_then(|(_, _, text)| text.clone())
    }
}

/// 内容包里 band 升级组的一行（BandRef）。
#[derive(Clone)]
pub(super) struct BandRefRow {
    pub(super) band_level: i64,
    pub(super) normal_band_id: String,
}

/// 读 record 里的 vec:string 字段（缺失返回空）。
pub(super) fn vec_strings(record: &Record<'_>, field: &str) -> Vec<String> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i).map(str::to_string))
        .collect()
}

/// BandRef（band 升级组）：ItemId → (BandLevel, NormalBandId)。没有 Bands 表，这是唯一来源。
pub(super) fn band_ref_rows(detail: &Record<'_>) -> Vec<(String, BandRefRow)> {
    let Some(rows) = detail.list("BandRef") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..rows.len() {
        let Some(entry) = rows.table(i) else { continue };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(item_id) = value.str("ItemId").map(str::to_string) else {
            continue;
        };
        out.push((
            item_id,
            BandRefRow {
                band_level: value.i64("BandLevel").unwrap_or(0),
                normal_band_id: value.str("NormalBandId").unwrap_or("").to_string(),
            },
        ));
    }
    out
}

/// 在 Details.<theme>.Relics 里按 id 找藏品记录。
pub(super) fn find_relic<'a>(pkg: &'a Package, theme: &str, relic_id: &str) -> Option<Record<'a>> {
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)?;
    let relics = detail.list("Relics")?;
    for i in 0..relics.len() {
        let entry = relics.table(i)?;
        if entry.str("Key") == Some(relic_id) {
            return entry.table("Value");
        }
    }
    None
}

/// 藏品效果表：Buffs 每行 Key 是效果名，Blackboard 是 list<Blackboard_DataPair>。
pub(super) fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    let relic = find_relic(pkg, theme, relic_id)?;
    let buffs = relic.list("Buffs")?;
    let mut out = Vec::new();
    for i in 0..buffs.len() {
        let Some(buff) = buffs.table(i) else { continue };
        let Some(key) = buff.str("Key").map(str::to_string) else {
            continue;
        };
        let mut entries = Vec::new();
        if let Some(pairs) = buff.list("Blackboard") {
            for j in 0..pairs.len() {
                let Some(pair) = pairs.table(j) else { continue };
                let Some(pkey) = pair.str("Key").map(str::to_string) else {
                    continue;
                };
                // Value 是 float 字段：数值型 blackboard 用它；文本型用 ValueStr。
                let num = pair.f32("Value").map(f64::from);
                let text = pair.str("ValueStr").map(str::to_string);
                entries.push((pkey, num, text));
            }
        }
        out.push(RelicBuff { key, entries });
    }
    Some(out)
}

/// 逐行全表扫描的开销说明：Relics 每个主题最多 576 行，开局只调 1~2 次，不做索引。

const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

/// 内容包 Items 字典里某件集成战略物品的类型枚举名（未收录 → None，按 NONE 处理）。
///
/// Items 是 Detail 上的 dict<string, RoguelikeGameItemData>，dtnext-data 只暴露 list 视图
/// （List 元素是 {Key, Value}），故逐行线性查找；每个主题最多 366 行，领取一次最多查 2 件。
pub(super) fn roguelike_item_type(pkg: &Package, detail: &Record<'_>, item_id: &str) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        if entry.str("Key") != Some(item_id) {
            continue;
        }
        let value = entry.table("Value")?;
        let kind = value.i64("Type").unwrap_or(0);
        return pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_string);
    }
    None
}
