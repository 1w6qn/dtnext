use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::RLV2_TABLE;

pub(super) trait RogueTables {
    fn rogue_root(&self) -> Option<Record<'_>>;
    fn rogue_topic(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_detail(&self, theme: &str) -> Option<Record<'_>>;
    fn rogue_module(&self, theme: &str) -> Option<Record<'_>>;
}

impl RogueTables for Package {
    fn rogue_root(&self) -> Option<Record<'_>> {
        self.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
    }

    fn rogue_topic(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Topics", theme)
    }

    fn rogue_detail(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Details", theme)
    }

    fn rogue_module(&self, theme: &str) -> Option<Record<'_>> {
        self.record(RLV2_TABLE, "Modules", theme)
    }
}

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
    pub(super) fn into_rune(self) -> Value {
        let blackboard: Vec<_> = self.entries.into_iter().map(|(key, value, text)| {
            json!({"key":key,"value":value.unwrap_or_default(),"valueStr":text})
        }).collect();
        json!({"key":self.key,"blackboard":blackboard})
    }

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
            band_level: value.i64_or_zero("BandLevel"),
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
    let detail = pkg.rogue_detail(theme)?;
    let relics = detail.list("Relics")?;
    for i in 0..relics.len() {
        let entry = relics.table(i)?;
        if entry.str("Key") == Some(relic_id) {
            return entry.table("Value");
        }
    }
    None
}

pub(super) fn inventory_buffs<'a>(
    pkg: &'a Package, current: &'a Value, theme: &'a str, include_used: bool,
) -> impl Iterator<Item = RelicBuff> + 'a {
    current["inventory"]["relic"].object_values()
        .filter(move |item| include_used || item["used"].as_bool() != Some(true))
        .filter_map(|item| relic_buffs(pkg, theme, item["id"].as_str()?))
        .flatten()
}

pub(super) fn slot_effects(
    pkg: &Package, current: &Value, theme: &str, keys: &[&str],
) -> Vec<(String, RelicBuff)> {
    active_relic_buffs(pkg, current, theme).flat_map(|(slot, buffs)| {
        buffs.into_iter()
            .filter(|buff| keys.contains(&buff.key.as_str()))
            .map(move |buff| (slot.clone(), buff))
    }).collect()
}

pub(super) fn active_relic_buffs<'a>(
    pkg: &'a Package, current: &'a Value, theme: &'a str,
) -> impl Iterator<Item = (&'a String, Vec<RelicBuff>)> {
    let mut relics: Vec<_> = current["inventory"]["relic"].object_entries().collect();
    relics.sort_by(|left, right| left.0.cmp(right.0));
    relics.into_iter()
        .filter(|(_, relic)| relic["used"].as_bool() != Some(true))
        .filter_map(move |(slot, relic)| Some((slot, relic_buffs(pkg, theme, relic["id"].as_str()?)?)))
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
    let kind = detail.dict_record("Items", item_id)?.i64_or_zero("Type");
    pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_owned)
}
