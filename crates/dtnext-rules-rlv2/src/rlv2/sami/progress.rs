//! 萨米局外文化比较、分队资格与冬夜展览馆。

use super::super::{buff_unlocked, development, mode_id, scrap, RLV2_DETAILS, RLV2_TABLE};
use crate::ext::{ext_get, ext_get_i64, ext_set};
use dtnext_rules_core::{character::{CHARACTER_TABLE, CHARS_CONTAINER}, RuleError};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

const THEME: &str = "rogue_3";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const SNAPSHOT: &[&str] = &["rlv2", "run", "samiCulture"];
const CULTURE_BANDS: [(i64, &str); 3] = [
    (33, "rogue_3_band_12"),
    (34, "rogue_3_band_11"),
    (35, "rogue_3_band_13"),
];

fn culture(state: &mut PlayerState) -> Option<Value> {
    ext_get(state, SNAPSHOT).or_else(|| state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]))
}

pub(in crate::rlv2) fn unlocked(state: &mut PlayerState, node: i64) -> bool {
    buff_unlocked(culture(state).as_ref(), &format!("rogue_3_outbuff_{node}"))
}

fn culture_value(pkg: &Package, unlocked: Option<&Value>, key: &str) -> i64 {
    development::theme_display_values(pkg, THEME, unlocked, key).sum()
}

pub(crate) fn sample_efficiency(state: &mut PlayerState, pkg: &Package) -> i64 {
    100 + culture_value(pkg, culture(state).as_ref(), "display_grow_point")
}

pub(in crate::rlv2) fn difficulty_active(
    pkg: &Package,
    state: &mut PlayerState,
    game: &Value,
    index: i64,
) -> bool {
    let id = format!("rogue_3_difficulty_{index}");
    game["mode"].as_str() == Some("NORMAL")
        && buff_unlocked(culture(state).as_ref(), &id)
        && development::sami(pkg)
            .and_then(|row| scrap::row(&row, "DevelopmentsDifficultyNodeInfos", &id))
            .and_then(|row| row.i64("EnableGrade"))
            .zip(game["modeGrade"].as_i64())
            .is_some_and(|(min, grade)| grade >= min)
}

pub(in crate::rlv2) fn prepare(
    state: &mut PlayerState,
    pkg: &Package,
    game: &Value,
    player: &mut Value,
) -> Result<(), RuleError> {
    let mut unlocked = state
        .get(&["rlv2", "outer", THEME, "buff", "unlocked"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let Some(nodes) = development::sami(pkg).and_then(|row| row.list("Developments")) {
        development::unlock_difficulty_links(nodes, &mut unlocked);
    }
    for (display, property) in [
        ("display_gold", "gold"),
        ("display_squad_capacity", "capacity"),
    ] {
        super::super::add_property_i64(
            player,
            property,
            culture_value(pkg, Some(&unlocked), display),
        );
    }
    let hp = culture_value(pkg, Some(&unlocked), "display_hp");
    super::super::add_hp(player, "max", hp);
    super::super::add_hp(player, "current", hp);
    ext_set(state, SNAPSHOT, unlocked)?;
    if difficulty_active(pkg, state, game, 1) {
        super::super::add_property_i64(player, "gold", 2);
    }
    Ok(())
}

pub(in crate::rlv2) fn battle_runes(state: &mut PlayerState, pkg: &Package, current: &Value) -> Vec<Value> {
    if current["game"]["theme"].as_str() != Some(THEME) {
        return Vec::new();
    }
    let unlocked = culture(state);
    let attrs = [
        ("atk", "display_bat_attack", 2),
        ("def", "display_bat_def", 3),
        ("max_hp", "display_bat_max_hp", 1),
    ];
    let blackboard: Vec<_> = attrs
        .into_iter()
        .filter_map(|(key, display, difficulty)| {
            let value = culture_value(pkg, unlocked.as_ref(), display)
                + 3 * i64::from(difficulty_active(pkg, state, &current["game"], difficulty));
            (value != 0).then(|| json!({"key":key,"value":value as f64 / 100.0,"valueStr":null}))
        })
        .collect();
    let mut runes = Vec::new();
    if !blackboard.is_empty() {
        runes.push(json!({"key":"char_attribute_mul","blackboard":blackboard}));
    }
    let limit = culture_value(pkg, unlocked.as_ref(), "display_bat_char_limit");
    if limit != 0 {
        runes.push(json!({"key":"level_char_limit_add","blackboard":[{"key":"value","value":limit,"valueStr":null}]}));
    }
    runes
}

pub(in crate::rlv2) fn battle_exp(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    base_exp: i64,
) -> i64 {
    let percent = 100
        + super::chaos::chaos_exp_bonus(pkg, current)
        + culture_value(pkg, culture(state).as_ref(), "display_exp")
        + 5 * i64::from(difficulty_active(pkg, state, &current["game"], 1));
    base_exp.saturating_mul(percent) / 100
}

pub(in crate::rlv2) fn perfect_battle(
    state: &mut PlayerState,
    pkg: &Package,
    game: &Value,
    player: &mut Value,
) {
    let hp = player
        .pointer("/property/hp/current")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let heal_threshold = [(40, 3), (23, 2), (16, 1)]
        .into_iter()
        .find_map(|(node, threshold)| unlocked(state, node).then_some(threshold))
        .unwrap_or(0);
    if hp > 0 && hp <= heal_threshold {
        super::super::add_hp(player, "current", 1);
        super::super::clamp_hp_current(player);
    }
    if hp > 10 && difficulty_active(pkg, state, game, 3) {
        super::super::add_property_i64(player, "shield", 1);
    }
}

pub(in crate::rlv2) fn enter_zone(state: &mut PlayerState, pkg: &Package, current: &mut Value, zone: i64) {
    if zone == 3 && unlocked(state, 21) {
        super::chaos::change_vision(current, pkg, 1);
    }
}

fn opened(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        scrap::row(detail, "Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|time| now >= time)
    })
}

fn grade_rows<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail.records("Difficulties")
}

fn highest_clear(outer: &Value) -> Option<i64> {
    outer["record"]["bandGrade"]
        .as_object()
        .into_iter()
        .flat_map(|bands| bands.values())
        .filter_map(Value::as_object)
        .flat_map(|endings| endings.iter())
        .filter(|(id, _)| id.starts_with("ro3_ending_") && *id != "ro3_ending_c")
        .filter_map(|(_, grade)| grade.as_i64())
        .max()
}

fn normal_played(state: &mut PlayerState, outer: &Value) -> bool {
    ext_get_i64(state, &["rlv2", "progress", THEME, "played"]) == Some(1)
        || outer["record"]["modeCnt"]["NORMAL"].as_i64().unwrap_or(0) > 0
        || outer["record"]["stageCnt"]
            .as_object()
            .is_some_and(|stages| !stages.is_empty())
        || outer["buff"]["score"].as_i64().unwrap_or(0) > 0
}

fn normal_available(outer: &Value, grade: i64) -> bool {
    grade == 0
        || highest_clear(outer).is_some_and(|clear| grade <= clear.saturating_add(1))
        || outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"]
            .as_i64()
            .unwrap_or(0)
            > 0
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &super::super::CreateGameArgs,
    mode: &str,
    now: i64,
) -> Result<(), RuleError> {
    if super::super::current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    let grade = args.mode_grade;
    if !grade_rows(detail).any(|row| {
        row.i64("ModeDifficulty") == Some(mode_id(mode))
            && row.i64("Grade").unwrap_or(0) == grade
            && opened(detail, row.str("EnrollId"), now)
    }) {
        return Err(RuleError::bad_request("该行动难度尚未开放"));
    }
    let outer = state.get(OUTER).unwrap_or(Value::Null);
    if mode == "NORMAL" && !normal_available(&outer, grade) {
        return Err(RuleError::bad_request("请先完成上一级挑战自然"));
    }
    // A previously projected native unlock is permanent, including when
    // importing a save whose detailed old run journal was not retained.
    if mode != "NORMAL" && !normal_played(state, &outer)
        && outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].as_i64() != Some(2)
    {
        return Err(RuleError::bad_request("请先完成一次常规行动"));
    }
    super::super::sami_modes::check_entry(
        state,
        pkg,
        detail,
        mode,
        args.predefined_id.as_deref().unwrap_or_default(),
        now,
    )?;
    let field = match mode {
        "NORMAL" => "OrdiModeReOpenCoolDown",
        "MONTH_TEAM" => "MonthModeReOpenCoolDown",
        _ => return Ok(()),
    };
    let cooldown = pkg
        .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.i64(field))
        .unwrap_or(0);
    let last = outer["record"]["last"].as_i64().unwrap_or(0);
    if cooldown > 0 && last > 0 && now < last.saturating_add(cooldown) {
        return Err(RuleError::bad_request("萨米探索尚在开局冷却中"));
    }
    Ok(())
}

fn project_grades(state: &mut PlayerState, outer: &mut Value, detail: &Record<'_>, now: i64) {
    let played = normal_played(state, outer);
    for (mode, name) in [("NORMAL", 2), ("MONTH_TEAM", 5), ("CHALLENGE", 6)] {
        for row in grade_rows(detail).filter(|row| {
            row.i64("ModeDifficulty") == Some(name) && opened(detail, row.str("EnrollId"), now)
        }) {
            let grade = row.i64("Grade").unwrap_or(0);
            let known = if mode == "NORMAL" {
                normal_available(outer, grade)
            } else {
                played
            };
            let slot = &mut outer["collect"]["modeGrade"][mode][grade.to_string()];
            if slot.is_null() || known && slot["state"].as_i64().unwrap_or(0) < 2 {
                *slot = json!({"state": if known {2} else {0}, "progress": if grade == 0 && mode == "NORMAL" {Value::Null} else {json!([0,1])}});
            }
        }
    }
}

fn progress_band(outer: &mut Value, band: &str, value: i64, target: i64, count_sum: bool) {
    let slot = &mut outer["collect"]["band"][band];
    if slot["state"].as_i64().unwrap_or(0) > 0 {
        return;
    }
    let old = slot["progress"][0].as_i64().unwrap_or(0);
    let progress = if count_sum {
        old.saturating_add(value)
    } else {
        old.max(value)
    }
    .min(target);
    *slot = if progress >= target {
        json!({"state":1,"progress":null})
    } else {
        json!({"state":0,"progress":[progress,target]})
    };
}

fn unlock_band(outer: &mut Value, id: &str) {
    let slot = &mut outer["collect"]["band"][id];
    if slot["state"].as_i64().unwrap_or(0) == 0 {
        *slot = json!({"state":1,"progress":null});
    }
}

pub(in crate::rlv2) fn unlock_culture_band(state: &mut PlayerState, buff: &str) -> Result<(), RuleError> {
    for (node, band) in CULTURE_BANDS {
        if buff == format!("rogue_3_outbuff_{node}") {
            let path = ["rlv2", "outer", THEME, "collect", "band", band];
            if state
                .get_i64(&[&path[..], &["state"]].concat())
                .unwrap_or(0)
                == 0
            {
                state.set_value(&path, json!({"state":1,"progress":null}))?;
            }
            break;
        }
    }
    Ok(())
}

pub fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let Some(start) = pkg
        .record(RLV2_TABLE, "Topics", THEME)
        .and_then(|topic| topic.i64("StartTime"))
    else {
        return Ok(());
    };
    if now < start {
        return Ok(());
    }
    if state.object_len(OUTER).is_none() {
        let Some(init) = super::super::find_init_row(&detail, "NORMAL", 0, None) else {
            return Ok(());
        };
        super::super::ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    let Some(mut outer) = state.get(OUTER) else {
        return Ok(());
    };
    let before = outer.clone();
    unlock_band(&mut outer, "rogue_3_band_1");
    for (node, band) in CULTURE_BANDS {
        if buff_unlocked(
            outer.pointer("/buff/unlocked"),
            &format!("rogue_3_outbuff_{node}"),
        ) {
            unlock_band(&mut outer, band);
        }
    }
    project_grades(state, &mut outer, &detail, now);
    let played = normal_played(state, &outer);
    super::super::sami_modes::sync_outer(pkg, &detail, &mut outer, played, now);
    for section in ["collect", "monthTeam", "challenge"] {
        if outer[section] != before[section] {
            state.set_value(&["rlv2", "outer", THEME, section], outer[section].take())?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn has_clear(state: &mut PlayerState, ending: &str) -> bool {
    if state
        .get_i64(&[
            "rlv2",
            "outer",
            THEME,
            "record",
            "endingCnt",
            "NORMAL",
            ending,
        ])
        .unwrap_or(0)
        > 0
    {
        return true;
    }
    state
        .get(&["rlv2", "outer", THEME, "record", "bandCnt"])
        .and_then(|rows| {
            rows.as_object().map(|bands| {
                bands
                    .values()
                    .any(|band| band[ending].as_i64().unwrap_or(0) > 0)
            })
        })
        .unwrap_or(false)
}

pub(in crate::rlv2) fn has_clear_since(state: &mut PlayerState, release: i64) -> bool {
    ext_get_i64(state, &["rlv2", "progress", THEME, "lastClear"])
        .is_some_and(|time| time >= release)
        || state
            .get_i64(&[
                "rlv2",
                "outer",
                THEME,
                "record",
                "endingCnt",
                "NORMAL",
                "ro3_ending_4",
            ])
            .unwrap_or(0)
            > 0
}

fn increment(value: &mut Value, count: i64) -> i64 {
    let next = value.as_i64().unwrap_or(0).saturating_add(count);
    *value = json!(next);
    next
}

fn ending_archive(outer: &mut Value, detail: &Record<'_>, ending: &str, now: i64) {
    let Some(books) = detail
        .table("ArchiveComp")
        .and_then(|row| row.table("Endbook")?.list("Endbook"))
    else {
        return;
    };
    let Some(book) = (0..books.len())
        .filter_map(|i| books.table(i)?.table("Value"))
        .find(|book| book.str("EndingId") == Some(ending))
    else {
        return;
    };
    if let Some(id) = book.str("CgId").filter(|id| !id.is_empty()) {
        let pic = &mut outer["collect"]["pic"][id];
        if pic.as_i64().unwrap_or(0) < 1 {
            *pic = json!(1);
        }
    }
    let count = ["NORMAL", "MONTH_TEAM"]
        .into_iter()
        .map(|mode| {
            outer["record"]["endingCnt"][mode][ending]
                .as_i64()
                .unwrap_or(0)
        })
        .sum::<i64>()
        .clamp(0, 5);
    if let Some(items) = book.list("ClientEndbookItemDatas") {
        for item in items.records() {
            if item.i64("SortId") != Some(3) || !opened(detail, item.str("EnrollId"), now) {
                continue;
            }
            let Some(id) = item.str("EndBookId") else {
                continue;
            };
            let slot = &mut outer["collect"]["endBook"][id];
            if slot["state"].as_i64().unwrap_or(0) == 0 {
                *slot = if count >= 5 {
                    json!({"state":1,"progress":null})
                } else {
                    json!({"state":0,"progress":[count,5]})
                };
            }
        }
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> Result<(), RuleError> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let mode = brief["mode"].as_str().unwrap_or_default();
    let ending = brief["ending"].as_str().unwrap_or_default();
    if success && !ending.is_empty() {
        increment(&mut outer["record"]["modeCnt"][mode], 1);
        increment(&mut outer["record"]["endingCnt"][mode][ending], 1);
        ending_archive(outer, &detail, ending, now);
    }
    if mode != "NORMAL" {
        return Ok(());
    }
    if !normal_played(state, outer) {
        // 失败的正式探索也会开放后续模式；modeCnt 只记录成功结局。
        ext_set(state, &["rlv2", "progress", THEME, "played"], json!(1))?;
    }
    if let Some(Value::Object(stages)) = ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            increment(
                &mut outer["record"]["stageCnt"][&stage],
                count.as_i64().unwrap_or(0),
            );
        }
    }
    let zone = current
        .pointer("/player/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if zone > 3 || success {
        unlock_band(outer, "rogue_3_band_2");
    }
    progress_band(
        outer,
        "rogue_3_band_3",
        ext_get_i64(state, &["rlv2", "run", "samiGold"]).unwrap_or(0),
        200,
        true,
    );
    progress_band(
        outer,
        "rogue_3_band_9",
        ext_get_i64(state, &["rlv2", "run", "samiExp"]).unwrap_or(0),
        1000,
        true,
    );
    if success && !ending.is_empty() {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            let grade = brief["modeGrade"].as_i64().unwrap_or(0);
            increment(&mut outer["record"]["bandCnt"][band][ending], 1);
            let best = &mut outer["record"]["bandGrade"][band][ending];
            *best = json!(best.as_i64().unwrap_or(0).max(grade));
        }
        ext_set(state, &["rlv2", "progress", THEME, "lastClear"], json!(now))?;
        let hp = brief
            .pointer("/endProperty/hp")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        progress_band(outer, "rogue_3_band_4", hp, 11, false);
        let chars = current["troop"]["chars"].as_object();
        progress_band(
            outer,
            "rogue_3_band_10",
            chars.map_or(0, |chars| chars.len() as i64),
            15,
            false,
        );
        for (band, mask) in [
            ("rogue_3_band_5", 513),
            ("rogue_3_band_6", 20),
            ("rogue_3_band_7", 10),
            ("rogue_3_band_8", 96),
        ] {
            let count = chars
                .into_iter()
                .flat_map(|chars| chars.values())
                .filter(|op| {
                    op["charId"]
                        .as_str()
                        .and_then(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
                        .and_then(|row| row.i64("Profession"))
                        .is_some_and(|profession| profession & mask != 0)
                })
                .count() as i64;
            progress_band(outer, band, count, 5, false);
        }
    }
    project_grades(state, outer, &detail, now);
    super::super::sami_modes::sync_outer(pkg, &detail, outer, true, now);
    Ok(())
}

pub(in crate::rlv2) fn mark_collected(
    state: &mut PlayerState,
    pkg: &Package,
    kind: &str,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if state
        .get(&["rlv2", "current", "game", "mode"])
        .as_ref()
        .and_then(Value::as_str)
        != Some("NORMAL")
    {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let Some(archive) = detail.table("ArchiveComp") else {
        return Ok(());
    };
    let path = if kind == "chaos" {
        let module = pkg
            .record(RLV2_TABLE, "Modules", THEME)
            .and_then(|row| row.table("Chaos"));
        let id = module
            .and_then(|row| scrap::row(&row, "ChaosDatas", id))
            .and_then(|row| row.str("PrevChaosId"))
            .filter(|id| !id.is_empty())
            .unwrap_or(id);
        let Some(row) = archive
            .table("Chaos")
            .and_then(|row| scrap::row(&row, "Chaos", id))
        else {
            return Ok(());
        };
        if !opened(&detail, row.str("EnrollId"), now) {
            return Ok(());
        }
        vec!["rlv2", "outer", THEME, "collect", "chaos", id]
    } else if matches!(kind, "totem" | "affix") {
        let Some(row) = archive
            .table("Totem")
            .and_then(|row| scrap::row(&row, "Totem", id))
        else {
            return Ok(());
        };
        if !opened(&detail, row.str("EnrollConditionId"), now) {
            return Ok(());
        }
        vec!["rlv2", "outer", THEME, "collect", "totem", kind, id]
    } else {
        return Ok(());
    };
    if state
        .get_i64(&[&path[..], &["state"]].concat())
        .unwrap_or(0)
        < 2
    {
        state.set_value(&path, json!({"state":2,"progress":null}))?;
    }
    Ok(())
}
