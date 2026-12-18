use dtnext_data::Package;
use serde_json::{json, Value};

use super::{
    avail_chars, char_rarity, dynamic_value, string_list, PoolInfo, SelectionRank, CHARACTER_TABLE,
    CHARS_CONTAINER, FIVE_STAR, GACHA_TABLE, SIX_STAR,
};

pub(super) fn from_package(
    package: &Package,
    pool: &PoolInfo,
    roster: &Value,
    selection: Option<&[SelectionRank]>,
) -> Option<Value> {
    let id = &pool.pool_id;
    let meta = package
        .record(GACHA_TABLE, "GachaPoolClient", id)
        .and_then(|record| dynamic_value(&record, "DynMeta"))
        .unwrap_or(Value::Null);
    let mut ranks = Vec::new();
    let newbee = package
        .record(GACHA_TABLE, "NewbeeGachaPoolClient", id)
        .and_then(|record| record.str("GachaPoolDetail"))
        .map(|text| text.replace("\\n", "\n"));
    for (rank, weight) in [(5, 0.02), (4, 0.08), (3, 0.50), (2, 0.40)] {
        let roster = avail_chars(roster, rank);
        if roster.is_empty() {
            continue;
        }
        let candidates = if let Some(newbee) = newbee.as_deref() {
            newbee_candidates(package, newbee, rank, &roster)
        } else if rank == SIX_STAR && matches!(pool.rule_type.as_str(), "ATTAIN" | "CLASSIC_ATTAIN")
        {
            valid_candidates(package, string_list(meta.get("attainRare6CharList")), rank)
        } else {
            Vec::new()
        };
        let mut candidates = if candidates.is_empty() {
            headhunting_candidates(package, pool, rank, roster)
        } else {
            candidates
        };
        if let Some(selection) = selection
            .into_iter()
            .flatten()
            .find(|entry| entry.rank == rank)
        {
            if rank == SIX_STAR && selection.percent == 1.0 {
                candidates.clone_from(&selection.candidates);
            } else {
                candidates.extend(selection.candidates.iter().cloned());
            }
            candidates.sort_unstable();
            candidates.dedup();
            if selection.percent < 1.0 && candidates.len() <= selection.count {
                return None;
            }
        }
        ranks.push((rank, weight, candidates));
    }

    let mut up = Vec::new();
    for (rank, _, candidates) in &ranks {
        let rank = *rank;
        let (ids, percent): (Vec<_>, f64) = match (pool.rule_type.as_str(), rank) {
            ("CLASSIC" | "CLASSIC_DOUBLE", SIX_STAR) => (
                vec![
                    pool.main_6_rarity_char_id.clone(),
                    pool.sub_6_rarity_char_id.clone(),
                ],
                0.25,
            ),
            ("CLASSIC" | "CLASSIC_DOUBLE", FIVE_STAR) => {
                (string_list(meta.get("rare5CharList")), 0.5 / 3.0)
            }
            ("LIMITED", SIX_STAR) => (vec![pool.limited_char_id.clone()], 0.35),
            ("LINKAGE", SIX_STAR) => (vec![pool.guarantee_target_6_char.clone()], 0.50),
            _ => continue,
        };
        let ids = valid_candidates(package, ids, rank);
        if !ids.is_empty() {
            // 如果内容包只有 UP 干员能进入这一档，则没有可供抽取的非 UP 分支。
            let percent = if candidates.iter().all(|id| ids.contains(id)) {
                1.0 / ids.len() as f64
            } else {
                percent.min(1.0 / ids.len() as f64)
            };
            up.push(json!({
                "rarityRank": rank, "count": ids.len(), "percent": percent, "charIdList": ids,
            }));
        }
    }
    for (rank, _, candidates) in &mut ranks {
        for entry in up
            .iter()
            .filter(|entry| entry["rarityRank"].as_i64() == Some(*rank))
        {
            candidates.extend(string_list(entry.get("charIdList")));
        }
        candidates.sort_unstable();
        candidates.dedup();
    }
    let limited = if pool.rule_type == "LIMITED" {
        valid_candidates(package, vec![pool.limited_char_id.clone()], SIX_STAR)
    } else {
        Vec::new()
    };
    let notice = match pool.rule_type.as_str() {
        "SINGLE" => "本池使用私服生成的概率和候选。当前内容包缺少 UP 目标，本池暂停定向选调。",
        _ => "本池详情由内容包生成。候选、概率和 UP 以此页显示的私服配置为准。",
    };
    let total: f64 = ranks.iter().map(|(_, weight, _)| weight).sum();
    let rows: Vec<_> = ranks
        .into_iter()
        .map(|(rank, weight, candidates)| {
            json!({
                "rarityRank": rank, "charIdList": candidates, "totalPercent": weight / total,
            })
        })
        .collect();
    let mut detail = json!({
        "gachaObjGroups": null,
        "availCharInfo": {"perAvailList": rows},
        "upCharInfo": {"perCharList": up},
        "limitedChar": limited,
        "weightUpCharInfoList": [],
    });
    let mut objects = Vec::new();
    if let Some(selection) = selection {
        let (kind, available, chosen, group) = match pool.rule_type.as_str() {
            "FESCLASSIC" => ("FES_CLASSIC_CHAR", "AVAIL_CHAR", "FES_CLASSIC_UP_CHAR", 1),
            _ => (
                "SPECIAL_PICKUP_CHAR",
                "SPECIAL_PICKUP_AVAIL_CHAR",
                "SPECIAL_PICKUP_SELECT_CHAR",
                3,
            ),
        };
        let count = |rank| {
            selection
                .iter()
                .find(|entry| entry.rank == rank)
                .map(|entry| entry.count)
        };
        objects.extend([
            text(0, "本期可选干员"),
            text(
                5,
                &format!(
                    "可选择并锁定 {} 名六星和 {} 名五星干员作为 UP。",
                    count(SIX_STAR)?,
                    count(FIVE_STAR)?
                ),
            ),
            render(kind),
            text(4, notice),
        ]);
        let start = objects.len();
        objects.extend([
            text(0, "卡池干员列表"),
            text(2, "出现概率上升"),
            render(chosen),
            text(1, "全部可能出现的干员"),
            render(available),
            text(4, notice),
        ]);
        detail["gachaObjGroups"] = json!([
            {"groupType": group, "startIndex": 0, "endIndex": start},
            {"groupType": group + 1, "startIndex": start, "endIndex": objects.len()},
        ]);
    } else {
        objects.extend([text(0, "卡池干员列表"), text(4, notice)]);
        if !up.is_empty() {
            objects.extend([text(2, "出现概率上升"), render("UP_CHAR")]);
        }
        objects.extend([text(1, "全部可能出现的干员"), render("AVAIL_CHAR")]);
    }
    detail["gachaObjList"] = json!(objects);
    Some(detail)
}

pub(super) fn add_verified_single_group(
    detail: &mut Value, rank: i64, ids: &[String], group_percent: f64,
) -> bool {
    let roster = avail_chars(detail, rank);
    if !(0.0 < group_percent && group_percent < 1.0)
        || ids.is_empty()
        || !ids.iter().enumerate().all(|(i, id)| roster.contains(id) && !ids[..i].contains(id))
        || !roster.iter().any(|id| !ids.contains(id))
    {
        return false;
    }
    let (Some(up), Some(objects)) = (
        detail.pointer("/upCharInfo/perCharList").and_then(Value::as_array),
        detail.get("gachaObjList").and_then(Value::as_array),
    ) else {
        return false;
    };
    if up.iter().any(|entry| entry["rarityRank"].as_i64() == Some(rank)) || objects.len() < 2 {
        return false;
    }
    if up.is_empty() {
        let mut objects = objects.clone();
        objects.splice(2..2, [text(2, "已核实的出现概率上升"), render("UP_CHAR")]);
        detail["gachaObjList"] = json!(objects);
    }
    if let Some(up) = detail.pointer_mut("/upCharInfo/perCharList").and_then(Value::as_array_mut) {
        up.push(json!({
            "rarityRank": rank, "count": ids.len(), "percent": group_percent / ids.len() as f64,
            "charIdList": ids,
        }));
    }
    true
}

pub(super) fn add_verified_single_five(
    package: &Package, detail: &mut Value, group: &super::audit_rules::FeaturedGroup,
) {
    let roster = avail_chars(detail, FIVE_STAR);
    let ids = group.names.iter().map(|name| {
        let mut matching = roster.iter().filter(|id| {
            char_rarity(package, id) == Some(FIVE_STAR)
                && package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
                    .and_then(|record| record.str("Name")) == Some(name.as_str())
        });
        let id = matching.next()?;
        matching.next().is_none().then(|| id.clone())
    }).collect::<Option<Vec<_>>>();
    if let Some(ids) = ids {
        add_verified_single_group(detail, FIVE_STAR, &ids, group.group_percent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_single_weight_updates_display_and_draw_data_once() {
        let mut detail = json!({
            "gachaObjList": [text(0, "roster"), text(4, "notice"), render("AVAIL_CHAR")],
            "upCharInfo": {"perCharList": []},
            "availCharInfo": {"perAvailList": [
                {"rarityRank": SIX_STAR, "charIdList": ["target", "other"]},
                {"rarityRank": FIVE_STAR, "charIdList": ["first", "second", "off"]},
            ]},
        });
        let unchanged = detail.clone();
        let target = ["target".to_owned()];
        assert!(!add_verified_single_group(&mut detail, SIX_STAR, &target, 1.0));
        assert_eq!(detail, unchanged);
        assert!(add_verified_single_group(&mut detail, SIX_STAR, &target, 0.5));
        assert_eq!(detail["upCharInfo"]["perCharList"][0], json!({
            "rarityRank": SIX_STAR, "count": 1, "percent": 0.5, "charIdList": ["target"]
        }));
        assert!(detail["gachaObjList"].as_array().unwrap().contains(&render("UP_CHAR")));
        assert!(!add_verified_single_group(&mut detail, SIX_STAR, &target, 0.5));
        let five = ["first".to_owned(), "second".to_owned()];
        assert!(add_verified_single_group(&mut detail, FIVE_STAR, &five, 0.5));
        assert_eq!(detail["upCharInfo"]["perCharList"][1]["percent"], 0.25);
    }
}

/// Keep the generated roster and its probabilities visibly separate from the
/// announcement's verified scope and target guarantee.
pub(super) fn describe_verified_single(
    detail: &mut Value,
    standard: bool,
    threshold: i64,
    target_name: &str,
) {
    let five = super::per_char_entry(detail, FIVE_STAR);
    let ordinary = if let Some(five) = five {
        let count = five["count"].as_f64().unwrap_or(0.0);
        let total = five["percent"].as_f64().unwrap_or(0.0) * count * 100.0;
        format!("六星UP占比按本期公告。五星UP干员合计占五星{total}%，组内等权为本服设置，官服未公布各自占比。其余名单及出率为私服生成，不代表官服。")
    } else if super::per_char_entry(detail, SIX_STAR).is_some() {
        "六星UP占比按本期公告。其余名单及出率为私服生成，五星UP未实现，不代表官服。".to_owned()
    } else {
        "本池普通候选名单和普通出率使用私服生成数据，不代表官服。".to_owned()
    };
    let Some(objects) = detail.get_mut("gachaObjList").and_then(Value::as_array_mut) else {
        return;
    };
    let Some(notice) = objects.iter_mut().find(|row| row["gachaObject"] == "TEXT" && row["type"] == 4) else {
        return;
    };
    notice["param"] = json!(if standard {
        format!("{ordinary}本池与标准寻访共享六星保底。按公告，连续{threshold}抽未获{target_name}后，下次获得的六星为{target_name}（仅一次；未核实的旧计数不会补发）。")
    } else {
        format!("{ordinary}账号已有本池旧版隔离保底记录，暂沿用；不会与标准寻访计数合并，也不追溯定向选调。")
    });
}

fn valid_candidates(package: &Package, mut ids: Vec<String>, rank: i64) -> Vec<String> {
    ids.retain(|id| char_rarity(package, id) == Some(rank));
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn headhunting_candidates(
    package: &Package,
    pool: &PoolInfo,
    rank: i64,
    roster: Vec<String>,
) -> Vec<String> {
    let classic = matches!(
        pool.rule_type.as_str(),
        "CLASSIC" | "CLASSIC_DOUBLE" | "CLASSIC_ATTAIN" | "FESCLASSIC"
    );
    let candidates = roster
        .iter()
        .filter(|id| {
            package
                .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
                .is_some_and(|operator| {
                    operator
                        .str("ItemObtainApproach")
                        .is_some_and(|text| text.contains("招募寻访"))
                        && (rank < FIVE_STAR
                            || classic
                                == operator
                                    .str("ClassicPotentialItemId")
                                    .is_some_and(|id| !id.is_empty()))
                })
        })
        .cloned()
        .collect::<Vec<_>>();
    // 旧包可能不带获取方式或中坚信物字段。缺档时仍要能完成保底。
    if candidates.is_empty() {
        roster
    } else {
        candidates
    }
}

fn newbee_candidates(package: &Package, detail: &str, rank: i64, roster: &[String]) -> Vec<String> {
    let heading = format!("{}(", "★".repeat(rank as usize + 1));
    let Some(names) = detail
        .lines()
        .skip_while(|line| !line.trim_start().starts_with(&heading))
        .nth(1)
    else {
        return Vec::new();
    };
    names
        .split('/')
        .map(|name| {
            roster.iter().find_map(|id| {
                let operator = package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?;
                (operator.str("Name")? == name.trim()).then(|| id.clone())
            })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

fn text(kind: i64, param: &str) -> Value {
    json!({"gachaObject": "TEXT", "type": kind, "imageType": 0, "param": param})
}

fn render(kind: &str) -> Value {
    json!({"gachaObject": kind, "type": 0, "imageType": 0, "param": null})
}
