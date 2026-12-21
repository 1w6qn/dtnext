use dtnext_data::{Package, Record};

use super::{RLV2_DETAILS, RLV2_TABLE};

// 内容包顺序决定随机抽取时的下标。
pub(super) fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    detail.records("Stages")
        .filter_map(|row| row.str("Key"))
        .filter(|key| key.starts_with(prefix))
        .map(str::to_owned)
        .collect()
}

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

#[derive(Clone)]
pub(super) struct BandRefRow {
    pub(super) band_level: i64,
    pub(super) normal_band_id: String,
}

pub(super) use dtnext_rules_core::str_list as vec_strings;

pub(super) fn band_ref_rows(detail: &Record<'_>) -> Vec<(String, BandRefRow)> {
    detail.records("BandRef").filter_map(|entry| {
        let value = entry.table("Value")?;
        let band = BandRefRow {
            band_level: value.i64("BandLevel").unwrap_or(0),
            normal_band_id: value.str("NormalBandId").unwrap_or_default().to_owned(),
        };
        Some((value.str("ItemId")?.to_owned(), band))
    }).collect()
}

pub(super) fn normal_band_id<'a>(detail: &Record<'a>, band: &'a str) -> &'a str {
    detail
        .records("BandRef")
        .filter_map(|row| row.table("Value"))
        .find(|row| row.str("ItemId") == Some(band))
        .and_then(|row| row.str("NormalBandId"))
        .filter(|id| !id.is_empty())
        .unwrap_or(band)
}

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

pub(super) fn relic_buffs(pkg: &Package, theme: &str, relic_id: &str) -> Option<Vec<RelicBuff>> {
    let relic = find_relic(pkg, theme, relic_id)?;
    let buffs = relic.list("Buffs")?;
    Some(buffs.records().filter_map(|buff| {
        let key = buff.str("Key")?.to_owned();
        let entries = buff.records("Blackboard").filter_map(|pair| {
            let name = pair.str("Key")?.to_owned();
            let num = pair.f32("Value").map(f64::from);
            let text = pair.str("ValueStr").map(str::to_owned);
            Some((name, num, text))
        }).collect();
        Some(RelicBuff { key, entries })
    }).collect())
}

const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

pub(super) fn roguelike_item_type(pkg: &Package, detail: &Record<'_>, item_id: &str) -> Option<String> {
    let kind = detail.dict_record("Items", item_id)?.i64("Type").unwrap_or(0);
    pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_owned)
}
