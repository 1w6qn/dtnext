use dtnext_rules_core::prelude::*;
use super::{
    avail_chars, char_rarity, dynamic_value, string_list, CHARACTER_TABLE,
    CHARS_CONTAINER, FIVE_STAR, GACHA_TABLE, SIX_STAR,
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

pub(super) fn matches_specified_six(package: &Package, id: &str, detail: &Value) -> bool {
    let Some(expected) = package.record(GACHA_TABLE, "GachaPoolClient", id)
        .and_then(|row| dynamic_value(&row, "DynMeta"))
        .and_then(|meta| specified_six(package, &meta))
    else {
        return false;
    };
    let mut actual = avail_chars(detail, SIX_STAR);
    actual.sort_unstable();
    actual == expected
        && string_list(super::per_char_entry(detail, SIX_STAR).and_then(|row| row.get("charIdList")))
            .iter().all(|id| expected.contains(id))
        && detail["weightUpCharInfoList"].array_items()
            .filter(|row| row["rarityRank"] == SIX_STAR)
            .all(|row| row["charId"].as_str().is_some_and(|id| expected.iter().any(|s| s == id)))
}

pub(super) fn from_newbee_text(package: &Package, pool_id: &str) -> Option<Value> {
    let record = package.record(GACHA_TABLE, "NewbeeGachaPoolClient", pool_id)?;
    let ranks = newbee_ranks(package, record.str("GachaPoolDetail")?)?;
    let rows = ranks.into_iter().map(|(rank, weight, candidates)| json!({
        "rarityRank": rank, "charIdList": candidates, "totalPercent": weight / 100.0,
    })).collect::<Vec<_>>();
    Some(json!({
        "gachaObjGroups": null,
        "availCharInfo": {"perAvailList": rows},
        "upCharInfo": {"perCharList": []},
        "limitedChar": [],
        "weightUpCharInfoList": [],
        "gachaObjList": [
            text(0, "新人寻访干员列表"),
            text(4, "本期名单和基础出率取自内容包说明。"),
            render("AVAIL_CHAR"),
        ],
    }))
}

fn valid_candidates(package: &Package, mut ids: Vec<String>, rank: i64) -> Vec<String> {
    ids.retain(|id| char_rarity(package, id) == Some(rank));
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn newbee_ranks(package: &Package, detail: &str) -> Option<Vec<(i64, f64, Vec<String>)>> {
    let mut roster = std::collections::HashMap::new();
    for id in package.keys(CHARACTER_TABLE, CHARS_CONTAINER)? {
        let Some(row) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else { continue };
        if !id.starts_with("char_") || row.bool("IsNotObtainable") == Some(true) { continue }
        let Some(name) = row.nonempty_str("Name") else { continue };
        roster.entry((row.i64_or_zero("Rarity"), name)).and_modify(|result| *result = None).or_insert(Some(id));
    }
    // 已知两种排版仅换行转义不同；不能把未知分档或名字悄悄补成全角色池。
    let detail = detail.replace("\\n", "\n");
    let mut lines = detail.lines().map(str::trim);
    let mut ranks = Vec::new();
    let mut total = 0.0f64;
    while let Some(header) = lines.next() {
        if !header.starts_with('★') { continue; }
        let (stars, label) = header.split_once('(')?;
        if !stars.chars().all(|ch| ch == '★') { return None; }
        let rank = i64::try_from(stars.chars().count()).ok()?.checked_sub(1)?;
        if !(0..=SIX_STAR).contains(&rank) || ranks.iter().any(|(other, _, _)| *other == rank) {
            return None;
        }
        let label = label.strip_suffix("%)")?;
        if !label.bytes().all(|ch| ch.is_ascii_digit() || ch == b'.') { return None; }
        let percent: f64 = label.parse().ok()?;
        if !(percent > 0.0 && percent <= 100.0) { return None; }
        let mut ids = Vec::new();
        for name in lines.next()?.split('/').map(str::trim) {
            let id = roster.get(&(rank, name))?.as_ref()?;
            if ids.contains(id) { return None }
            ids.push(id.clone());
        }
        total += percent;
        ranks.push((rank, percent, ids));
    }
    ((total - 100.0).abs() < 1e-8
        && [FIVE_STAR, SIX_STAR].iter().all(|required| ranks.iter().any(|(rank, _, _)| rank == required)))
        .then_some(ranks)
}

fn text(kind: i64, param: &str) -> Value {
    json!({"gachaObject": "TEXT", "type": kind, "imageType": 0, "param": param})
}

fn render(kind: &str) -> Value {
    json!({"gachaObject": kind, "type": 0, "imageType": 0, "param": null})
}
