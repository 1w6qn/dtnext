use super::*;

pub(super) fn offers(facts: &Value, pkg: &Package) -> RuleResult<BTreeMap<(String, i64), Value>> {
    let mut skins = BTreeMap::new();
    let avatar = pkg
        .root("display_meta_table")
        .and_then(|r| r.table("PlayerAvatarData"));
    let timelines = skin_windows(facts);
    for (id, windows) in &timelines {
        let Some(raw) = pkg.record(SKIN_TABLE, SKIN_CONTAINER, id) else {
            continue;
        };
        let Some(display) = raw.table("DisplaySkin") else {
            continue;
        };
        let Some(name) = display.nonempty_str("SkinName") else {
            continue;
        };
        let first = display.require_i64("GetTime")?;
        let sort = display.require_i64("SortId")?;
        let char_id = raw.require_str("CharId")?;
        let redeemable = display.str("DisplayTagId") != Some("联动获得")
            && raw.nonempty_str("DynIllustId").is_none()
            && raw.nonempty_str("SpDynIllustId").is_none();
        for &[start, end, price] in windows {
            if start <= 0 || end != -1 && end < start || price < 0 || first > start {
                continue;
            }
            let mut row = json!({
                "goodId": format!("SS_{id}"),
                "skinId": id,
                "charId": char_id,
                "skinName": name,
                "price": price,
                "originPrice": price,
                "discount": 0,
                "isRedeem": redeemable && price > 0,
                "slotId": sort,
                "startDateTime": start,
                "endDateTime": end,
                "currencyUnit": "DIAMOND",
                "desc1": null,
                "desc2": null,
            });
            if first == start {
                if let Some(bonus) = first_sale_avatar(avatar, name, start) {
                    row["firstSaleAvatar"] = json!(bonus);
                }
            }
            skins.insert((id.to_owned(), start), row);
        }
    }
    Ok(skins)
}

fn first_sale_avatar<'a>(avatar: Option<Record<'a>>, name: &str, start: i64) -> Option<&'a str> {
    let desc = format!("购买首次发售时装【{name}】获得");
    avatar?
        .records("AvatarList")
        .find(|row| {
            row.str("AvatarDesc") == Some(desc.as_str()) && row.i64("AvatarStartTs") == Some(start)
        })?
        .nonempty_str("AvatarId")
}

fn skin_windows(facts: &Value) -> BTreeMap<String, Vec<[i64; 3]>> {
    let mut direct = BTreeMap::<String, Vec<[i64; 3]>>::new();
    for (id, rows) in facts["windows"].object_entries() {
        for r in rows.array_items() {
            if let (Some(start), Some(end), Some(price)) =
                (r[0].as_i64(), r[1].as_i64(), r[2].as_i64())
            {
                if start > 0 && (end == -1 || end >= start) && price >= 0 {
                    direct
                        .entry(id.clone())
                        .or_default()
                        .push([start, end, price]);
                }
            }
        }
    }
    let periods: Vec<_> = facts["recall"]["periods"]
        .array_items()
        .map(|r| r[0].as_i64().zip(r[1].as_i64()))
        .collect();
    for (id, entry) in facts["recall"]["members"].object_entries() {
        let Some((index, price)) = entry[0]
            .as_u64()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| usize::try_from(i).ok())
            .zip(entry[1].as_i64())
        else {
            continue;
        };
        if price < 0 || index >= periods.len() {
            continue;
        }
        let rows = direct.entry(id.clone()).or_default();
        let base = rows.clone();
        for &(start, end) in periods[index..].iter().flatten() {
            if start <= 0 || end < start {
                continue;
            }
            rows.extend(
                uncovered_spans(start, end, &base)
                    .into_iter()
                    .map(|(a, b)| [a, b, price]),
            );
        }
    }
    for rows in direct.values_mut() {
        rows.sort_unstable();
        rows.dedup();
    }
    direct
}

fn uncovered_spans(start: i64, end: i64, direct: &[[i64; 3]]) -> Vec<(i64, i64)> {
    let mut spans = vec![(start, end)];
    for &[a, b, _] in direct {
        let b = if b == -1 { i64::MAX } else { b };
        let mut remaining = Vec::new();
        for (lo, hi) in spans {
            if b < lo || a > hi {
                remaining.push((lo, hi));
                continue;
            }
            if lo < a {
                remaining.push((lo, a - 1));
            }
            if b < hi {
                remaining.push((b + 1, hi));
            }
        }
        spans = remaining;
    }
    spans
}
