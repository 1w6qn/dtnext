use dtnext_rules_core::prelude::*;
use super::super::{
    avail_chars, char_rarity, dynamic_value, string_list, SIX_STAR,
};

// PC 2.8.01 的 RecruitSpecified6GachaItemView 仅声明 TEN，名单来自本池 DynMeta。
fn specified_six(package: &Package, meta: &Value) -> Option<Vec<String>> {
    let ids = meta.get("charIdList")?;
    if ids.as_array()?.len() != 10 {
        return None;
    }
    let candidates = valid_candidates(package, string_list(Some(ids)), SIX_STAR);
    (candidates.len() == 10).then_some(candidates)
}

pub(in super::super) fn matches_specified_six(package: &Package, id: &str, detail: &Value) -> bool {
    let Some(expected) = package.gacha_pool(id)
        .and_then(|row| dynamic_value(&row, "DynMeta"))
        .and_then(|meta| specified_six(package, &meta))
    else {
        return false;
    };
    let mut actual = avail_chars(detail, SIX_STAR);
    actual.sort_unstable();
    actual == expected
        && string_list(super::super::per_char_entry(detail, SIX_STAR).and_then(|row| row.get("charIdList")))
            .iter().all(|id| expected.contains(id))
        && detail["weightUpCharInfoList"].array_items()
            .filter(|row| row["rarityRank"] == SIX_STAR)
            .all(|row| row["charId"].as_str().is_some_and(|id| expected.iter().any(|s| s == id)))
}

fn valid_candidates(package: &Package, mut ids: Vec<String>, rank: i64) -> Vec<String> {
    ids.retain(|id| char_rarity(package, id) == Some(rank));
    ids.sort_unstable();
    ids.dedup();
    ids
}
