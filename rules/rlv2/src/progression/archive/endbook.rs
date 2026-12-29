use dtnext_rules_core::{prelude::{PlayerState, RuleResult}, some_or};
use dtnext_rules_core::tables::STORY_REVIEW_META_TABLE;
use dtnext_data::{Package, Record, record::key_values};
use crate::common::enrollment_open;
use serde_json::{json, Value};

fn witness_progress(slot: &Value, clears: i64, goal: i64) -> Value {
    // 官服导入档可能只保留图鉴进度。累计记录已经包含本次结局，不能再重复相加。
    let previous = slot["progress"][0].as_i64().unwrap_or(0);
    let count = clears.max(previous.saturating_add(1));
    if count >= goal {
        json!({"state": 1, "progress": null})
    } else {
        json!({"state": 0, "progress": [count, goal]})
    }
}

/// The native archive table may supply an additional release boundary.
/// It never supplies the player's unlock condition.
pub(crate) fn released(
    pkg: &Package, detail: &Record<'_>, archive_type: &str, id: &str,
    local_enroll: Option<&str>, now: i64,
) -> bool {
    let authored = detail.table("ArchiveUnlockCond").and_then(|rows| rows.dict_record("Enroll", id))
        .filter(|row| row.i64("ArchiveType")
            .and_then(|value| pkg.enum_name("enum__Torappu_ActArchiveType", value)) == Some(archive_type))
        .and_then(|row| row.nonempty_str("EnrollId"));
    enrollment_open(detail, local_enroll, now) && enrollment_open(detail, authored, now)
}

fn witness_goal(detail: &Record<'_>, item: &Record<'_>, ending: &str) -> Option<i64> {
    let title = detail.dict_record("Endings", ending)?.nonempty_str("Name")?;
    let (digits, goal_title) = item.str("UnlockDesc")?.strip_prefix("见证")?.split_once("次“")?;
    if goal_title.strip_suffix('”')? != title || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok().filter(|n| *n > 0)
}

fn book<'p>(detail: &Record<'p>, ending: &str) -> Option<Record<'p>> {
    let archive = detail.table("ArchiveComp")?.table("Endbook")?;
    archive.records("Endbook").filter_map(|row| row.table("Value"))
        .find(|row| row.str("EndingId") == Some(ending))
}

/// Picture ids are the keys of a theme's archive. They are not necessarily the
/// resource paths (which can even be reused from another theme).
fn native_picture<'a>(
    pkg: &'a Package, theme: &str, kind: &str, matches: impl Fn(&str, &Record<'_>) -> bool,
) -> Option<&'a str> {
    let root = pkg.root(STORY_REVIEW_META_TABLE)?;
    let components = root.table("ActArchiveData")?.dict_record("Components", theme)?.table("Pic")?;
    let resources = root.table("ActArchiveResData")?;
    let mut candidates = key_values(resources.list("Pics")).filter_map(|(id, row)| {
        if row.str("Id") != Some(id)
            || row.i64("Type").and_then(|value| pkg.enum_name("enum__Torappu_ActArchivePicType", value))
                != Some(kind)
            || !matches(id, &row)
        { return None; }
        let component = components.dict_record("Pics", id)?;
        (component.str("PicId") == Some(id)).then_some(id)
    });
    let found = candidates.next()?;
    candidates.next().is_none().then_some(found)
}

pub(crate) fn project_ending_picture(
    pkg: &Package, detail: &Record<'_>, theme: &str, outer: &mut Value, ending: &str, now: i64,
) {
    let Some(row) = detail.dict_record("Endings", ending) else { return; };
    let Some((_, variant)) = ending.split_once("_ending_") else { return; };
    let subtype = format!("{theme}_ending_{variant}");
    let background = row.nonempty_str("BgId");
    let cg = book(detail, ending).and_then(|book| book.nonempty_str("CgId"));
    let Some(id) = native_picture(pkg, theme, "ENDING_IMAGE", |id, picture| {
        picture.str("SubType") == Some(subtype.as_str())
            && [background, cg].into_iter().flatten().any(|reference| {
                reference == id || picture.nonempty_str("AssetPath") == Some(reference)
            })
    }) else { return; };
    if released(pkg, detail, "PIC", id, None, now) && outer["collect"]["pic"][id].as_i64().unwrap_or(0) < 1 {
        outer["collect"]["pic"][id] = json!(1);
    }
}

/// A committed scene, not the list of possible scenes or future outcomes.
pub(crate) fn note_scene_entered(
    state: &mut PlayerState, pkg: &Package, theme: &str, detail: &Record<'_>,
    scene_id: &str, now: i64,
) -> RuleResult {
    let Some(background) = detail.dict_record("ChoiceScenes", scene_id)
        .and_then(|row| row.nonempty_str("Background")) else { return Ok(()); };
    let Some(conditions) = detail.table("ArchiveUnlockCond") else { return Ok(()); };
    let Some(id) = native_picture(pkg, theme, "ROGUE_IMAGE", |id, picture| {
        picture.nonempty_str("AssetPath") == Some(background)
            && conditions.dict_record("UnlockCondDesc", id).is_some_and(|row| {
                row.str("Description") == Some("继续探索以解锁")
                    && row.i64("ArchiveType").and_then(|value| pkg.enum_name("enum__Torappu_ActArchiveType", value))
                        == Some("PIC")
            })
    }) else { return Ok(()); };
    let path = ["rlv2", "outer", theme, "collect", "pic", id];
    if released(pkg, detail, "PIC", id, None, now) && state.get_i64_or_zero(&path) < 1 {
        state.set_i64(&path, 1)?;
    }
    Ok(())
}

/// Called by successful exploration reducers after installing the actual
/// scene. A continuation is not opened while it is behind a pending event.
pub(crate) fn note_current_scene(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if state.get_str(&["rlv2", "current", "player", "state"]).as_deref() != Some("PENDING")
        || state.get_i64_or_zero(&["rlv2", "current", "player", "cursor", "zone"]) <= 0
    { return Ok(()); }
    let Some(pending) = state.get(&["rlv2", "current", "player", "pending"]) else { return Ok(()); };
    let Some(scene) = pending.get(0).filter(|event| event["type"] == "SCENE")
        .and_then(|event| event.pointer("/content/scene/id")).and_then(Value::as_str)
    else { return Ok(()); };
    let Some(theme) = crate::current_theme(state) else { return Ok(()); };
    let Some(detail) = pkg.rogue_detail(&theme) else { return Ok(()); };
    note_scene_entered(state, pkg, &theme, &detail, scene, now)
}

pub(crate) fn project_witnessed_clear(
    pkg: &Package, detail: &Record<'_>, theme: &str, outer: &mut Value, ending: &str, count: i64, now: i64,
) {
    project_ending_picture(pkg, detail, theme, outer, ending, now);
    let Some(book) = book(detail, ending) else { return; };
    for row in book.records("ClientEndbookItemDatas") {
        let Some(id) = row.nonempty_str("EndBookId") else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now) { continue; }
        let Some(goal) = witness_goal(detail, &row, ending) else { continue; };
        let slot = &mut outer["collect"]["endBook"][id];
        if slot["state"].as_i64().unwrap_or(0) < 1 {
            *slot = witness_progress(slot, count, goal);
        }
    }
}

fn carried_relic(detail: &Record<'_>, current: &Value, display: &str) -> bool {
    let mut candidates = key_values(detail.list("Items"))
        .filter(|(id, item)| item.str("Name") == Some(display) && detail.dict_record("Relics", id).is_some());
    let Some((id, _)) = candidates.next() else { return false; };
    candidates.next().is_none() && crate::has_relic(current, id)
}

// 第五结局本身也要求再次通关，必须在写入本局累计和历史前查询。
pub(crate) fn project_clear(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, theme: &str,
    outer: &mut Value, current: &Value, ending: &str, now: i64,
) -> RuleResult {
    if !crate::seed_mode::enabled(&current["game"]) {
        project_ending_picture(pkg, detail, theme, outer, ending, now);
    }
    let Some(book) = book(detail, ending) else { return Ok(()); };
    for row in book.records("ClientEndbookItemDatas") {
        let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc"))
        else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
            || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
        { continue; }
        let with_relic = condition.strip_prefix("携带").and_then(|s| s.strip_suffix("通过结局"))
            .is_some_and(|display| !display.is_empty() && carried_relic(detail, current, display));
        let after_ending = condition.strip_prefix("通过结局")
            .and_then(|s| s.strip_suffix("的情况下通过结局"))
            .is_some_and(|name| key_values(detail.list("Endings")).any(|(required, row)| {
                if row.nonempty_str("Name") != Some(name) { return false; }
                if theme == "rogue_5" {
                    return crate::rogue_5::mechanics::ended(state, required);
                }
                let counts = crate::ExplorationCounts::load(state, theme);
                counts.cleared(outer, required) || counts.ending_count("MONTH_TEAM", required) > 0
            }));
        let chose_shadow = id == "endbook_rogue_5_5_3"
            && crate::ending_details::chose(state, "scene_ro5_end4_enter", "choice_ro5_end4_1")?;
        if !with_relic && !after_ending && !chose_shadow { continue; }
        outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null});
    }
    Ok(())
}

fn battle_condition(
    pkg: &Package, battle: &crate::ending_details::ObservedBattle, condition: &str,
) -> bool {
    if condition == "未损失任何目标生命值的状态下通过结局" {
        return battle.life_lost == Some(0);
    }
    let threshold = |prefix: &str| condition.strip_prefix(prefix)?
        .strip_suffix("次的情况下通过结局")?.parse::<i64>().ok();
    if let Some(minimum) = threshold("弗莱蒙特，诸思之解答召唤黑棺不小于") {
        return battle.coffin_encounters.is_some_and(|count| count >= minimum);
    }
    if let Some(maximum) = threshold("特蕾西娅，黑冠圣贤释放“意志震荡”不大于") {
        return battle.will_shocks.is_some_and(|count| count <= maximum);
    }
    let Some(targets) = condition.strip_prefix("使<").and_then(|text| text.strip_suffix(">进入目标点并通过结局"))
    else { return false; };
    let wanted: Vec<_> = targets.split(">或<").collect();
    if wanted.iter().any(|name| name.is_empty() || name.contains(['<', '>'])) { return false; }
    battle.enemy_exits.iter().any(|(enemy, &count)| {
        count > 0 && pkg.enemy_data(enemy)
            .and_then(|row| row.nonempty_str("Name")).is_some_and(|name| {
                wanted.iter().any(|target| {
                    name == *target || name.split_once('，').is_some_and(|(base, _)| base == *target)
                })
            })
    })
}

pub(crate) fn project_battle_conditions(
    state: &mut dtnext_rules_core::prelude::PlayerState, pkg: &Package, detail: &Record<'_>,
    outer: &mut Value, ending: &str, now: i64,
) {
    let Some(book) = book(detail, ending) else { return; };
    let battles = crate::ending_details::observed_battles(state);
    for row in book.records("ClientEndbookItemDatas") {
        let (Some(id), Some(condition)) = (row.nonempty_str("EndBookId"), row.nonempty_str("UnlockDesc")) else { continue; };
        if !released(pkg, detail, "ENDBOOK", id, row.str("EnrollId"), now)
            || outer["collect"]["endBook"][id]["state"].as_i64().unwrap_or(0) >= 1
        { continue; }
        let witnessed = battles.iter().any(|battle| {
            battle.victory && battle.ending.as_deref() == Some(ending)
                && battle_condition(pkg, battle, condition)
        });
        if witnessed { outer["collect"]["endBook"][id] = json!({"state": 1, "progress": null}); }
    }
}

pub(super) fn sync_entries(pkg: &Package, detail: &Record<'_>, collect: &mut Value, now: i64) {
    let Some(archive) = detail.table("ArchiveComp").and_then(|archive| archive.table("Endbook")) else { return; };
    for book in archive.records("Endbook").filter_map(|row| row.table("Value")) {
        let Some(ending) = book.nonempty_str("EndingId") else { continue; };
        for item in book.records("ClientEndbookItemDatas") {
            let Some(id) = item.nonempty_str("EndBookId") else { continue; };
            if !collect["endBook"][id].is_null()
                || !released(pkg, detail, "ENDBOOK", id, item.str("EnrollId"), now)
            { continue; }
            let goal = witness_goal(detail, &item, ending).unwrap_or(1);
            collect["endBook"][id] = json!({"state": 0, "progress": [0, goal]});
        }
    }
}

pub fn repair_ending_progress(pkg: &Package, theme: &str, outer: &mut Value) {
    let entries = some_or!(outer.pointer_mut("/collect/endBook").and_then(Value::as_object_mut), return);
    if entries.is_empty() {
        return;
    }
    let Some(detail) = pkg.rogue_detail(theme) else { return };
    let Some(books) = detail.table("ArchiveComp")
        .and_then(|archive| archive.table("Endbook"))
        .and_then(|archive| archive.list("Endbook"))
    else {
        return;
    };
    for book in (0..books.len()).filter_map(|i| books.table(i)?.table("Value")) {
        let Some(ending) = book.nonempty_str("EndingId") else { continue };
        for item in book.records("ClientEndbookItemDatas") {
            let entry = some_or!(item.str("EndBookId").and_then(|id| entries.get_mut(id)), continue);
            if entry["state"].as_i64() != Some(0) {
                continue;
            }
            // PC 2.7.91 的 EndbookModel 无条件读取未解锁条目的 progress[0] 和 progress[1]。
            if let Some(progress) = entry.get_mut("progress").and_then(Value::as_array_mut) {
                if matches!(progress.as_slice(), [count] if count.is_i64()) {
                    if let Some(goal) = witness_goal(&detail, &item, ending) {
                        progress.push(json!(goal));
                    }
                }
            }
        }
    }
}
