use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::rlv2::{development, ensure_outer_theme};
use crate::RuleError;

const TABLE: &str = "roguelike_topic_table";

fn rows<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    record
        .list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn entries<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    rows(record, field).filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
}

fn ids<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = &'a str> {
    record
        .list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.str(index)))
}

fn enrolled(releases: &BTreeMap<&str, i64>, id: Option<&str>, now: i64) -> bool {
    id.filter(|id| !id.is_empty())
        .is_none_or(|id| releases.get(id).is_some_and(|&start| now >= start))
}

fn at_least(slot: &mut Value, minimum: i64) {
    if slot.as_i64().is_none_or(|current| current < minimum) {
        *slot = json!(minimum);
    }
}

fn open(slot: &mut Value, status: i64) {
    if slot["state"].as_i64().unwrap_or(0) < status {
        slot["state"] = json!(status);
        slot["progress"] = Value::Null;
    }
}

pub(super) fn complete_roguelike(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let active_theme = state.get(&["rlv2", "current", "game", "theme"]);
    for theme in package.keys(TABLE, "Topics").unwrap_or_default() {
        // 局中仍有规则读取局外成长和资格，等待该主题的探索结束后再补齐。
        if active_theme.as_ref().and_then(Value::as_str) == Some(theme.as_str()) {
            continue;
        }
        let Some(topic) = package.record(TABLE, "Topics", &theme) else {
            continue;
        };
        if topic.i64("StartTime").is_none_or(|start| now < start) {
            continue;
        }
        let Some(detail) = package.record(TABLE, "Details", &theme) else {
            continue;
        };
        let Some(init) = rows(detail, "Init").find(|row| row.i64("ModeId") == Some(2)) else {
            continue;
        };
        let path = ["rlv2", "outer", &theme];
        if state.get(&path).is_none_or(|outer| !outer.is_object()) {
            ensure_outer_theme(state, package, &theme, &detail, &init)?;
        }
        let mut outer = state.get(&path).unwrap_or_default();
        let releases = entries(detail, "Enrolls")
            .filter_map(|(id, row)| Some((id, row.i64("EnrollTime")?)))
            .collect::<BTreeMap<_, _>>();
        let grade = complete_modes(&mut outer, package, detail, &releases, now);
        let bands = complete_bands(&mut outer, detail, init);
        complete_development(
            &mut outer["buff"]["unlocked"],
            package,
            &theme,
            &releases,
            now,
        );
        complete_archive(&mut outer["collect"], detail, topic, &theme, &releases, now);
        complete_stages(&mut outer["record"], detail);
        complete_bank(&mut outer["bank"], detail, &theme);
        complete_endings(
            state, &mut outer, detail, &theme, &bands, grade, &releases, now,
        )?;
        state.set_value(&path, outer)?;
    }
    Ok(())
}

fn complete_modes(
    outer: &mut Value,
    package: &Package,
    detail: Record<'_>,
    releases: &BTreeMap<&str, i64>,
    now: i64,
) -> i64 {
    let mut best_normal = 0;
    for row in
        rows(detail, "Difficulties").filter(|row| enrolled(releases, row.str("EnrollId"), now))
    {
        let Some(mode @ ("NORMAL" | "EASY" | "MONTH_TEAM" | "CHALLENGE")) = row
            .i64("ModeDifficulty")
            .and_then(|id| package.enum_name("enum__Torappu_RoguelikeTopicMode", id))
        else {
            continue;
        };
        let grade = row.i64("Grade").unwrap_or(0);
        open(&mut outer["collect"]["mode"][mode], 1);
        open(
            &mut outer["collect"]["modeGrade"][mode][grade.to_string()],
            if matches!(mode, "NORMAL" | "EASY") {
                2
            } else {
                1
            },
        );
        if mode == "NORMAL" {
            best_normal = grade.max(best_normal);
        } else if mode == "CHALLENGE" {
            for (id, _) in entries(detail, "Challenges") {
                at_least(&mut outer["challenge"]["grade"][id], 1);
            }
        }
    }
    best_normal
}

fn complete_bands<'a>(
    outer: &mut Value,
    detail: Record<'a>,
    init: Record<'a>,
) -> BTreeSet<&'a str> {
    let collect = &mut outer["collect"];
    let mut roots: BTreeSet<_> = ids(init, "InitialBandRelic").collect();
    for id in &roots {
        open(&mut collect["band"][*id], 1);
    }
    for (id, row) in entries(detail, "BandRef") {
        open(&mut collect["band"][id], 1);
        if let Some(root) = row.str("NormalBandId").filter(|id| !id.is_empty()) {
            roots.remove(id);
            roots.insert(root);
        }
    }
    for id in ids(init, "InitialRecruitGroup") {
        open(&mut collect["recruitSet"][id], 1);
    }
    roots
}

fn complete_development(
    unlocked: &mut Value,
    package: &Package,
    theme: &str,
    releases: &BTreeMap<&str, i64>,
    now: i64,
) {
    let Some(nodes) = development::theme_developments(package, theme) else {
        return;
    };
    for row in (0..nodes.len()).filter_map(|index| nodes.table(index)) {
        let Some((id, node)) = row.str("Key").zip(row.table("Value")) else {
            continue;
        };
        if node.i64("TokenCost").is_some_and(|cost| cost > 0)
            && enrolled(releases, node.str("EnrollId"), now)
            && unlocked[id].as_i64().unwrap_or(0) <= 0
            && unlocked[id].as_bool() != Some(true)
            && !unlocked[id].is_object()
        {
            unlocked[id] = json!(1);
        }
    }
    development::unlock_difficulty_links(nodes, unlocked);
}

fn complete_stages(record: &mut Value, detail: Record<'_>) {
    for (stage, row) in entries(detail, "Stages") {
        if row.str("LevelId").is_some_and(|id| !id.is_empty()) {
            at_least(&mut record["stageCnt"][stage], 1);
        }
    }
    at_least(&mut record["modeCnt"]["NORMAL"], 1);
}

fn complete_bank(bank: &mut Value, detail: Record<'_>, theme: &str) {
    for row in rows(detail, "BankRewards") {
        let Some((id, threshold)) = row.str("RewardId").zip(row.i64("UnlockGoldCnt")) else {
            continue;
        };
        at_least(&mut bank["reward"][id], 1);
        let peak_balance = theme == "rogue_1"
            || matches!(theme, "rogue_2" | "rogue_6") && row.i64("RewardType") == Some(1);
        at_least(
            &mut bank[if peak_balance { "record" } else { "totalPut" }],
            threshold,
        );
        bank["show"] = json!(true);
    }
}

fn complete_endings(
    state: &mut PlayerState,
    outer: &mut Value,
    detail: Record<'_>,
    theme: &str,
    bands: &BTreeSet<&str>,
    grade: i64,
    releases: &BTreeMap<&str, i64>,
    now: i64,
) -> Result<(), RuleError> {
    let enrollment = detail
        .table("ArchiveUnlockCond")
        .into_iter()
        .flat_map(|table| entries(table, "Enroll"))
        .filter_map(|(id, row)| Some((id, row.str("EnrollId")?)))
        .collect::<BTreeMap<_, _>>();
    for (ending, row) in entries(detail, "Endings") {
        if !enrolled(
            releases,
            row.str("BgId").and_then(|id| enrollment.get(id).copied()),
            now,
        ) {
            continue;
        }
        if ending == "ro3_ending_c" {
            continue; // 这是深入调查结局，常规难度通关记录不使用它。
        }
        for band in bands {
            at_least(&mut outer["record"]["bandCnt"][*band][ending], 1);
            at_least(&mut outer["record"]["bandGrade"][*band][ending], grade);
        }
        match theme {
            "rogue_2" | "rogue_3" | "rogue_4" => {
                let count = match theme {
                    "rogue_2" => 3,
                    "rogue_3" => 5,
                    _ => 1,
                };
                at_least(&mut outer["record"]["endingCnt"]["NORMAL"][ending], count);
            }
            "rogue_5" => {
                crate::rlv2::jiyuan::mechanics::record_ending(state, &json!({"ending":ending}))?
            }
            _ => {}
        }
    }
    Ok(())
}

fn complete_archive(
    collect: &mut Value,
    detail: Record<'_>,
    topic: Record<'_>,
    theme: &str,
    releases: &BTreeMap<&str, i64>,
    now: i64,
) {
    let enrollment = detail
        .table("ArchiveUnlockCond")
        .into_iter()
        .flat_map(|table| entries(table, "Enroll"))
        .collect::<BTreeMap<_, _>>();
    for (&id, row) in &enrollment {
        if !enrolled(releases, row.str("EnrollId"), now) {
            continue;
        }
        match row.i64("ArchiveType") {
            Some(2) => at_least(&mut collect["bgm"][id], 1),
            Some(3) => at_least(&mut collect["pic"][id], 1),
            _ => {}
        }
    }
    let Some(archive) = detail.table("ArchiveComp") else {
        return;
    };
    for (component, field, slot) in [
        ("Relic", "Relic", "relic"),
        ("Capsule", "Capsule", "capsule"),
        ("Trap", "Trap", "activeTool"),
        ("Buff", "Buff", "buff"),
        ("Chaos", "Chaos", "chaos"),
        ("Fragment", "Fragment", "fragment"),
        ("Disaster", "Disasters", "disaster"),
        ("Copper", "Coppers", "copper"),
        ("Copper", "Gilds", "copper"),
        ("Wrath", "Wraths", "wrath"),
        ("Scrap", "Scraps", "scrap"),
    ] {
        if let Some(section) = archive.table(component) {
            for (id, row) in entries(section, field) {
                if enrolled(
                    releases,
                    row.str("EnrollId").or_else(|| row.str("EnrollConditionId")),
                    now,
                ) {
                    open(&mut collect[slot][id], 2);
                }
            }
        }
    }
    if let Some(totems) = archive.table("Totem") {
        for (id, row) in entries(totems, "Totem") {
            if enrolled(releases, row.str("EnrollConditionId"), now) {
                let kind = if row.i64("Type") == Some(2) {
                    "affix"
                } else {
                    "totem"
                };
                open(&mut collect["totem"][kind][id], 2);
            }
        }
    }
    if let Some(books) = archive.table("Endbook") {
        for (_, book) in entries(books, "Endbook") {
            if let Some(cg) = book.str("CgId").filter(|id| !id.is_empty()) {
                if enrolled(
                    releases,
                    enrollment.get(cg).and_then(|row| row.str("EnrollId")),
                    now,
                ) {
                    at_least(&mut collect["pic"][cg], 1);
                }
            }
            for item in rows(book, "ClientEndbookItemDatas") {
                let Some(id) = item.str("EndBookId") else {
                    continue;
                };
                let enroll = enrollment
                    .get(id)
                    .and_then(|row| row.str("EnrollId"))
                    .or_else(|| item.str("EnrollId"));
                if enrolled(releases, enroll, now) {
                    open(&mut collect["endBook"][id], 1);
                }
            }
        }
    }
    if let Some(chats) = archive.table("Chat") {
        complete_chats(collect, detail, topic, theme, chats, now);
    }
}

fn complete_chats(
    collect: &mut Value,
    detail: Record<'_>,
    topic: Record<'_>,
    theme: &str,
    chats: Record<'_>,
    now: i64,
) {
    let available = entries(detail, "MonthSquad")
        .filter(|(_, team)| team.i64("StartTime").unwrap_or(0) <= now)
        .filter_map(|(_, team)| team.str("ChatId"))
        .collect::<BTreeSet<_>>();
    let stored = topic
        .i64("FullStoredTime")
        .is_some_and(|time| time > 0 && now >= time);
    for (id, chat) in entries(chats, "Chat") {
        if !stored && !available.contains(id) {
            continue;
        }
        let mut floor = 0;
        for item in rows(chat, "ChatItemList") {
            floor = floor.max(item.i64("Floor").unwrap_or_default());
            if theme == "rogue_4" {
                let slot = &mut collect["chatV2"][id];
                if let Some(zone) = item.str("ChatZoneId") {
                    if slot.is_null() {
                        *slot = json!([]);
                    }
                    if let Some(zones) = slot.as_array_mut() {
                        let zone = json!(zone);
                        if !zones.contains(&zone) {
                            zones.push(zone);
                        }
                    }
                }
            }
        }
        at_least(&mut collect["chat"][id], floor);
    }
}
