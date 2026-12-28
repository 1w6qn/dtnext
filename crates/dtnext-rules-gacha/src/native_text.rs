use super::{character_rarity, CHARACTER_TABLE, CHARS_CONTAINER, FIVE_STAR, GACHA_TABLE, SIX_STAR};
use dtnext_rules_core::prelude::*;

pub(super) fn from_newbee_text(package: &Package, pool_id: &str) -> Option<Value> {
    let record = package.record(GACHA_TABLE, "NewbeeGachaPoolClient", pool_id)?;
    let detail = record.nonempty_str("GachaPoolDetail")?.replace("\\n", "\n");
    let ranks = available_ranks(&native_roster(package)?, &detail, false)?;
    Some(json!({
        "gachaObjGroups": null, "availCharInfo": {"perAvailList": rank_rows(ranks)},
        "upCharInfo": {"perCharList": []}, "limitedChar": [], "weightUpCharInfoList": [],
        "gachaObjList": [
            text(3, "卡池干员列表"), text(4, "只包含为新人特别挑选的干员"),
            text(1, "全部可能出现的干员"), render("AVAIL_CHAR"),
            text(3, "该寻访为【新人特惠寻访】"),
            text(5, "【新人特惠寻访】中，每次寻访的价格低于【标准寻访】，能够获得的干员为特别指定，如上所列。"),
        ],
    }))
}

pub(super) fn from_standard_text(package: &Package, pool_id: &str) -> Option<Value> {
    let row = package.gacha_pool(pool_id)?;
    let original = row.nonempty_str("GachaPoolDetail")?;
    let detail = original.replace("\\n", "\n");
    let (title, rest) = detail.split_once("<@ga.up>※出现率上升※</>")?;
    title
        .trim()
        .strip_prefix("<@ga.title>")?
        .strip_suffix("</>")?;
    let (featured, rest) = rest.split_once("<@ga.subtitle>※全部可能出现的干员※</>")?;
    let (available, guarantees) = rest.split_once("该寻访为【标准寻访】")?;
    let rules: Vec<_> = guarantees
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    // Only this native template describes the ordinary rank draw. Unknown modifiers must not
    // be discarded to turn an incomplete description into an executable pool.
    let [ramp, shared, reset] = rules.as_slice() else {
        return None;
    };
    if !ramp.starts_with("在所有【标准寻访】中，如果连续")
        || !ramp.ends_with("直至达到100%时必定获得6星干员。")
        || *shared
            != "在任何一个【标准寻访】中，没有获得6星干员时，都会累积次数，该次数不会因为【标准寻访】的结束而清零。因为累积次数而增加的获得概率，也会应用于接下来任意一次【标准寻访】。"
    {
        return None;
    }
    let roster = native_roster(package)?;
    let ranks = available_ranks(&roster, available, true)?;
    let mut lines = featured.lines().map(str::trim).filter(|s| !s.is_empty());
    let mut ups = Vec::new();
    while let Some(stars) = lines.next() {
        let rank = star_rank(stars)?;
        let (names, rate) = lines.next()?.split_once("（占")?;
        let prefix = format!("{}★出率的", rank + 1);
        let percent = native_percent(rate.strip_prefix(&prefix)?.strip_suffix("%）")?)?;
        let ids = roster_ids(&roster, rank, names)?;
        // The protocol stores the group's declared share as count × per-member percent.
        ups.push(
            json!({"rarityRank":rank, "charIdList":ids, "count":ids.len(),
                "percent":percent / 100.0 / ids.len() as f64}),
        );
    }
    if ups.is_empty() {
        return None;
    }
    let reset_percent = reset.strip_prefix("【注意】任何时候在任意一个【标准寻访】中获得6星干员，后续在【标准寻访】中获得6星干员的概率将恢复到")?.strip_suffix("%。")?;
    let six = ranks.iter().find(|(rank, _, _)| *rank == SIX_STAR)?.1;
    if (native_percent(reset_percent)? - six).abs() > 1e-8 || !standard_ramp(ramp, six)? {
        return None;
    }
    Some(json!({
        "gachaObjGroups": null, "availCharInfo": {"perAvailList": rank_rows(ranks)},
        "upCharInfo": {"perCharList": ups}, "limitedChar": [], "weightUpCharInfoList": [],
        "gachaObjList": [text(0, "卡池干员列表"), rate_up_six("标准寻访"),
            text(2, "出现概率上升"), render("UP_CHAR"), text(1, "全部可能出现的干员"), render("AVAIL_CHAR"),
            text(0, "该寻访为【标准寻访】"), text(5, ramp), text(5, shared), text(5, reset)],
    }))
}

fn standard_ramp(ramp: &str, base: f64) -> Option<bool> {
    let rest = ramp.strip_prefix("在所有【标准寻访】中，如果连续")?;
    let (misses, rest) =
        rest.split_once("次没有获得6星干员，则下一次获得6星干员的概率将从原本的")?;
    let (initial, rest) = rest.split_once("%提升至")?;
    let (next, rest) =
        rest.split_once("%。如果该次还没有寻访到6星干员，则下一次寻访获得6星的概率由")?;
    let (again, rest) = rest.split_once("%提升到")?;
    let (second, rest) = rest.split_once("%。依此类推，每次提高")?;
    let step =
        native_percent(rest.strip_suffix("%获得6星干员的概率，直至达到100%时必定获得6星干员。")?)?;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-8;
    Some(
        misses.parse::<u32>().ok()? > 0
            && near(native_percent(initial)?, base)
            && near(native_percent(next)?, base + step)
            && near(native_percent(again)?, base + step)
            && near(native_percent(second)?, base + 2.0 * step),
    )
}

type Roster<'a> = std::collections::HashMap<(i64, &'a str), Option<String>>;
type NativeRank = (i64, f64, Vec<String>);

fn native_roster(package: &Package) -> Option<Roster<'_>> {
    let mut roster = Roster::new();
    for (id, row) in package.record_entries(CHARACTER_TABLE, CHARS_CONTAINER)? {
        let Some(row) = row else {
            continue;
        };
        if !row.is_obtainable_operator(id) {
            continue;
        }
        let (Some(name), Some(rarity)) = (row.nonempty_str("Name"), character_rarity(&row)) else {
            continue;
        };
        roster
            .entry((rarity, name))
            .and_modify(|result| *result = None)
            .or_insert_with(|| Some(id.to_owned()));
    }
    Some(roster)
}

fn star_rank(stars: &str) -> Option<i64> {
    if !stars.chars().all(|ch| ch == '★') {
        return None;
    }
    let rank = i64::try_from(stars.chars().count()).ok()?.checked_sub(1)?;
    (0..=SIX_STAR).contains(&rank).then_some(rank)
}

fn native_percent(label: &str) -> Option<f64> {
    if !label.bytes().all(|ch| ch.is_ascii_digit() || ch == b'.') {
        return None;
    }
    let percent: f64 = label.parse().ok()?;
    (percent > 0.0 && percent <= 100.0).then_some(percent)
}

fn roster_ids(roster: &Roster<'_>, rank: i64, names: &str) -> Option<Vec<String>> {
    let mut ids = Vec::new();
    for name in names.split('/').map(str::trim) {
        let id = roster.get(&(rank, name))?.as_ref()?;
        if ids.contains(id) {
            return None;
        }
        ids.push(id.clone());
    }
    Some(ids)
}

fn available_ranks(roster: &Roster<'_>, detail: &str, list_only: bool) -> Option<Vec<NativeRank>> {
    let mut lines = detail.lines().map(str::trim);
    let mut ranks = Vec::new();
    let mut total = 0.0f64;
    while let Some(header) = lines.next() {
        if !header.starts_with('★') {
            if list_only && !header.is_empty() && !header.bytes().all(|b| b == b'-') {
                return None;
            }
            continue;
        }
        let (stars, label) = header.split_once('(')?;
        let rank = star_rank(stars)?;
        if ranks.iter().any(|(other, _, _)| *other == rank) {
            return None;
        }
        let percent = native_percent(label.strip_suffix("%)")?)?;
        let ids = roster_ids(roster, rank, lines.next()?)?;
        total += percent;
        ranks.push((rank, percent, ids));
    }
    ((total - 100.0).abs() < 1e-8
        && [FIVE_STAR, SIX_STAR]
            .iter()
            .all(|required| ranks.iter().any(|(rank, _, _)| rank == required)))
    .then_some(ranks)
}

fn rank_rows(ranks: Vec<NativeRank>) -> Vec<Value> {
    ranks
        .into_iter()
        .map(|(rank, percent, ids)| {
            json!({
                "rarityRank":rank, "charIdList":ids, "totalPercent":percent / 100.0
            })
        })
        .collect()
}

pub(super) fn text(kind: i64, param: &str) -> Value {
    json!({"gachaObject": "TEXT", "type": kind, "imageType": 0, "param": param})
}

pub(super) fn render(kind: &str) -> Value {
    json!({"gachaObject": kind, "type": 0, "imageType": 0, "param": null})
}

pub(super) fn rate_up_six(family: &str) -> Value {
    json!({"gachaObject": "RATE_UP_6", "type": 0, "imageType": 0, "param": family})
}

pub(super) fn attain_char() -> Value {
    json!({
        "gachaObject": "ATTAIN_CHAR", "type": 0, "imageType": 0,
        "param": "首次获得的6★干员必为以下干员之一;<@attainGa.desc2>（仅限一次）</>",
    })
}
