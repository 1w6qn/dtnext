use super::super::*;
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use std::sync::{Arc, Weak};

const THEME: &str = "rogue_4";
const OUTER: &[&str] = &["rlv2", "outer", THEME];

pub(crate) fn run_count(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", key]).unwrap_or(0)
}

fn constant(pkg: &Package) -> Option<Record<'_>> {
    pkg.root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")?
        .table("Constant")
}

pub(in crate::rlv2) fn topic_open(state: &mut PlayerState, pkg: &Package, now: i64) -> bool {
    let stage = constant(pkg).and_then(|row| row.str("RogueSystemUnlockStage"));
    stage.is_some_and(|stage| {
        state
            .get_i64(&["dungeon", "stages", stage, "state"])
            .unwrap_or(0)
            >= 2
    }) && pkg
        .record(RLV2_TABLE, "Topics", THEME)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now >= start)
}

fn opened(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        scrap::row(detail, "Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

fn normal_cleared(outer: &Value) -> bool {
    outer
        .pointer("/record/endingCnt/NORMAL")
        .and_then(Value::as_object)
        .is_some_and(|rows| rows.values().any(|count| count.as_i64().unwrap_or(0) > 0))
        || best_normal_grade(outer).is_some()
}

pub(crate) fn best_normal_grade(outer: &Value) -> Option<i64> {
    let bands = outer
        .pointer("/record/bandGrade")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|bands| bands.values())
        .filter_map(Value::as_object)
        .flat_map(|grades| grades.iter())
        .filter(|(ending, _)| ending.starts_with("ro4_ending_"))
        .filter_map(|(_, grade)| grade.as_i64());
    let history = outer["record"]["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64());
    bands.chain(history).max()
}

fn has_explored(outer: &Value) -> bool {
    outer["record"]["modeCnt"]["NORMAL"].as_i64().unwrap_or(0) > 0
        || normal_cleared(outer)
        || outer["collect"]["mode"]["MONTH_TEAM"]["state"]
            .as_i64()
            .unwrap_or(0)
            > 0
}

fn challenge_rows<'a>(detail: &Record<'a>) -> Vec<Record<'a>> {
    let mut rows = detail.records("Challenges").filter_map(|row| row.table("Value"))
        .collect::<Vec<_>>();
    rows.sort_by_key(|row| (row.i64("ChallengeGroup"), row.i64("ChallengeGroupSortId")));
    rows
}

fn sync_challenges(outer: &mut Value, detail: &Record<'_>, now: i64) {
    if !normal_cleared(outer) || !difficulty_open(detail, "CHALLENGE", 0, now) {
        return;
    }
    let mut completed_groups = std::collections::BTreeSet::new();
    let mut ready_groups = std::collections::BTreeSet::new();
    for row in challenge_rows(detail) {
        let Some(id) = row.str("ChallengeId") else {
            continue;
        };
        let group = row.i64("ChallengeGroup").unwrap_or(1);
        if outer["challenge"]["grade"][id].as_i64() == Some(2) {
            completed_groups.insert(group);
        } else if (group == 1 || completed_groups.contains(&(group - 1)))
            && ready_groups.insert(group)
        {
            outer["challenge"]["grade"][id] = json!(1);
        }
    }
}

fn difficulty_open(detail: &Record<'_>, mode: &str, grade: i64, now: i64) -> bool {
    detail.list("Difficulties").is_some_and(|rows| {
        rows.records().any(|row| {
            row.i64("ModeDifficulty") == Some(mode_id(mode))
                && row.i64("Grade").unwrap_or(0) == grade
                && opened(detail, row.str("EnrollId"), now)
        })
    })
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> Result<(), RuleError> {
    if current_theme(state).is_some() {
        return Err(RuleError::bad_request("请先结算当前集成战略对局"));
    }
    let constants = constant(pkg);
    if !topic_open(state, pkg, now) {
        return Err(RuleError::bad_request("萨卡兹的无终奇语尚未开放"));
    }
    if !difficulty_open(detail, mode, args.mode_grade, now) {
        return Err(RuleError::bad_request("该探索难度尚未开放"));
    }

    let mut outer = state.get(OUTER).unwrap_or(Value::Null);
    let id = args.predefined_id.as_deref().unwrap_or_default();
    let available = match mode {
        "NORMAL" => {
            id.is_empty()
                && (args.mode_grade == 0
                    || best_normal_grade(&outer)
                        .is_some_and(|best| args.mode_grade <= best.saturating_add(1))
                    || outer["collect"]["modeGrade"][mode][args.mode_grade.to_string()]["state"]
                        .as_i64()
                        .unwrap_or(0)
                        > 0)
        }
        "MONTH_TEAM" => has_explored(&outer) && monthly::narrator(pkg, detail, id, now).is_some(),
        "CHALLENGE" => {
            sync_challenges(&mut outer, detail, now);
            scrap::row(detail, "Challenges", id).is_some()
                && outer["challenge"]["grade"][id].as_i64().unwrap_or(0) > 0
        }
        _ => false,
    };
    if !available {
        return Err(RuleError::bad_request("尚未解锁该探索难度或模式"));
    }
    let cooldown = match mode {
        "NORMAL" => constants.and_then(|row| row.i64("OrdiModeReOpenCoolDown")),
        "MONTH_TEAM" => constants.and_then(|row| row.i64("MonthModeReOpenCoolDown")),
        _ => None,
    }
    .unwrap_or(0);
    if let Some(last) = outer["record"]["last"].as_i64().filter(|&last| last > 0) {
        if now < last.saturating_add(cooldown) {
            return Err(RuleError::bad_request("探索重开冷却尚未结束"));
        }
    }
    Ok(())
}

fn sync_unlocks(outer: &mut Value, pkg: &Package, detail: &Record<'_>, now: i64) {
    let completed = best_normal_grade(outer);
    let month_open = has_explored(outer);
    let challenge_open = normal_cleared(outer) && difficulty_open(detail, "CHALLENGE", 0, now);
    outer["collect"]["mode"]["NORMAL"] = json!({"state":1,"progress":null});
    if month_open {
        let monthly_grade = &mut outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"];
        if monthly_grade["state"].as_i64().unwrap_or(0) == 0 {
            *monthly_grade = json!({"state":1,"progress":null});
        }
    }
    for (mode, unlocked) in [("MONTH_TEAM", month_open), ("CHALLENGE", challenge_open)] {
        let row = &mut outer["collect"]["mode"][mode];
        let state = i64::from(unlocked);
        if row.is_null() || row["state"].as_i64().unwrap_or(0) < state {
            *row = json!({"state":state,"progress":[state,1]});
        }
    }
    let grades = &mut outer["collect"]["modeGrade"]["NORMAL"];
    if let Some(rows) = detail.list("Difficulties") {
        for row in rows.records() {
            if row.i64("ModeDifficulty") != Some(mode_id("NORMAL"))
                || !opened(detail, row.str("EnrollId"), now)
            {
                continue;
            }
            let grade = row.i64("Grade").unwrap_or(0);
            let entry = &mut grades[grade.to_string()];
            let unlock = match completed {
                Some(best) if grade <= best => 2,
                Some(best) if grade <= best.saturating_add(1) => 1,
                _ => i64::from(grade == 0),
            };
            if entry.is_null() || entry["state"].as_i64().unwrap_or(0) < unlock {
                *entry = json!({"state":unlock,"progress":null});
            }
        }
    }
    let teams = detail.records("MonthSquad").filter_map(|row| row.str("Key"))
        .filter(|id| monthly::narrator(pkg, detail, id, now).is_some())
        .collect::<Vec<_>>();
    outer["monthTeam"]["valid"] = json!(teams);
    sync_challenges(outer, detail, now);
}

pub(crate) struct CheckedSarkaz {
    package: Weak<Package>,
    outer: dtnext_state::ObjectStamp,
    checked_at: i64,
    next_change: Option<i64>,
}

// 难度与挑战取决于 Enrolls，月度队伍在各自的起止时间及全部常驻时切换。
fn next_unlock_change(pkg: &Package, detail: &Record<'_>, now: i64) -> Option<i64> {
    let stored = pkg.record(RLV2_TABLE, "Topics", THEME)
        .and_then(|topic| topic.i64("FullStoredTime"))
        .filter(|&time| time > 0);
    let teams = dtnext_data::record::key_values(detail.list("MonthSquad"))
        .flat_map(|(_, row)| [row.i64("StartTime"), row.i64("EndTime")])
        .flatten();
    dtnext_data::record::key_values(detail.list("Enrolls"))
        .filter_map(|(_, row)| row.i64("EnrollTime"))
        .chain(teams)
        .chain(stored)
        .filter(|&time| time > now)
        .min()
}

pub(crate) fn sync(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    checked: &mut Option<Arc<CheckedSarkaz>>,
) -> Result<(), RuleError> {
    if !topic_open(state, pkg, now) {
        return Ok(());
    }
    if checked.as_ref().is_some_and(|last| {
        last.package.as_ptr() == Arc::as_ptr(pkg)
            && now >= last.checked_at
            && last.next_change.is_none_or(|time| now < time)
            && state.object_stamp(OUTER).is_some_and(|outer| last.outer.matches(&outer))
    }) {
        return monthly::initialise_theme_missions(state, pkg, THEME, now);
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let version = state.version();
    if state.object_len(OUTER).is_none() {
        let Some(init) = find_init_row(&detail, "NORMAL", 0, None) else {
            return Ok(());
        };
        ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    initialise_outer(state, pkg, &detail, now)?;
    if state.version() == version {
        *checked = state.object_stamp(OUTER).map(|outer| Arc::new(CheckedSarkaz {
            package: Arc::downgrade(pkg),
            outer,
            checked_at: now,
            next_change: next_unlock_change(pkg, &detail, now),
        }));
    }
    Ok(())
}

pub(in crate::rlv2) fn initialise_outer(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    now: i64,
) -> Result<(), RuleError> {
    let before = state.get(OUTER).unwrap_or_else(|| json!({}));
    let mut outer = before.clone();
    for (section, keys) in [
        ("monthTeam", &["mission", "reward"][..]),
        ("challenge", &["reward", "grade", "collect"]),
        ("collect", &["fragment", "disaster", "nodeUpgrade"]),
    ] {
        for &key in keys {
            if outer[section][key].is_null() {
                outer[section][key] = json!({});
            }
        }
    }
    sync_unlocks(&mut outer, pkg, detail, now);
    if outer != before {
        state.set_value(OUTER, outer)?;
    }
    monthly::initialise_theme_missions(state, pkg, THEME, now)
}

pub(crate) fn sample_efficiency(pkg: &Package, current: &Value, unlocked: Option<&Value>) -> i64 {
    let Some(common) = super::super::development::sarkaz_development(pkg) else {
        return 100;
    };
    let points =
        super::super::development::theme_display_values(pkg, THEME, unlocked, "display_grow_point")
            .sum::<i64>();
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    let tier_bonus = common.records("DevelopmentsDifficultyNodeInfos").filter_map(|row| row.table("Value"))
        .filter(|row| {
            row.i64("EnableGrade")
                .is_some_and(|required| grade >= required)
        })
        .filter(|row| {
            row.str("BuffId")
                .is_some_and(|id| buff_unlocked(unlocked, id))
        })
        .count() as i64
        * 2;
    100 + points + tier_bonus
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
    let mode = brief["mode"].as_str().unwrap_or_default();
    if !matches!(mode, "NORMAL" | "MONTH_TEAM") {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let ending = brief["ending"].as_str().unwrap_or_default();
    let grade = brief["modeGrade"].as_i64().unwrap_or(0);
    let band = brief["band"].as_str().unwrap_or_default();
    increment(&mut outer["record"]["modeCnt"][mode], 1);
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            increment(
                &mut outer["record"]["stageCnt"][stage],
                count.as_i64().unwrap_or(0),
            );
        }
    }
    if success && scrap::row(&detail, "Endings", ending).is_some() {
        increment(&mut outer["record"]["endingCnt"][mode][ending], 1);
        if let Some(cg) = scrap::row(&detail, "Endings", ending).and_then(|row| row.str("BgId")) {
            outer["collect"]["pic"][cg] = json!(1);
        }
        if mode == "NORMAL" && !band.is_empty() {
            let root = band_ref_rows(&detail)
                .into_iter()
                .find(|(id, _)| id == band)
                .map(|(_, row)| row.normal_band_id)
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| band.to_owned());
            increment(&mut outer["record"]["bandCnt"][&root][ending], 1);
            let mark = &mut outer["record"]["bandGrade"][&root][ending];
            *mark = json!(mark.as_i64().unwrap_or(0).max(grade));
        }
    }
    if mode == "NORMAL" {
        let inventory = current
            .pointer("/inventory/relic")
            .and_then(Value::as_object);
        let mut obtained = crate::ext::ext_get(state, &["rlv2", "run", "sarkaz", "relics"])
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        for item in inventory.into_iter().flat_map(|rows| rows.values()) {
            if let Some(id) = item["id"].as_str() {
                obtained.insert(id.to_owned(), Value::Null);
            }
        }
        let archive = detail
            .table("ArchiveComp")
            .and_then(|arc| arc.table("Relic"));
        for id in obtained.keys() {
            if archive
                .as_ref()
                .is_some_and(|arc| scrap::row(arc, "Relic", id).is_some())
            {
                outer["collect"]["relic"][id] = json!({"state":2,"progress":null});
            }
        }
        let constants = detail.table("DetailConst");
        let count = constants
            .as_ref()
            .and_then(|row| row.i64("HistoricalRecordsCount"))
            .unwrap_or(6);
        let start = constants
            .and_then(|row| row.i64("HistoricalRecordsStartTime"))
            .unwrap_or(0);
        if count > 0 && now >= start {
            let history = &mut outer["record"]["history"];
            if !history.is_array() {
                *history = json!([]);
            }
            let history = history.as_array_mut().expect("history array");
            history.push(json!({"seed":brief["seed"],"bandId":band,"mode":mode,
                "modeGrade":grade,"ending":ending,"result":i64::from(success),"endTs":brief["endTs"]}));
            let excess = history.len().saturating_sub(count as usize);
            history.drain(..excess);
        }
    } else {
        settle_narrator_chat(outer, &detail, current);
    }
    sync_unlocks(outer, pkg, &detail, now);
    Ok(())
}

fn increment(slot: &mut Value, count: i64) {
    if count > 0 {
        *slot = json!(slot.as_i64().unwrap_or(0).saturating_add(count));
    }
}

fn visited_zone(current: &Value, id: &str) -> bool {
    let zones = &current["map"]["zones"];
    let is_zone = |key: String| zones[&key]["id"].as_str() == Some(id);
    current
        .pointer("/player/cursor/zone")
        .and_then(Value::as_i64)
        .is_some_and(|zone| is_zone(zone.to_string()))
        || current
            .pointer("/player/trace")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|row| row["zone"].as_i64())
            .any(|zone| is_zone(zone.to_string()))
}

fn settle_narrator_chat(outer: &mut Value, detail: &Record<'_>, current: &Value) {
    let Some(team) = current["game"]["predefined"].as_str() else {
        return;
    };
    let Some(chat) = scrap::row(detail, "MonthSquad", team).and_then(|row| row.str("ChatId"))
    else {
        return;
    };
    let archive = detail
        .table("ArchiveComp")
        .and_then(|arc| arc.table("Chat"));
    let rows = archive
        .and_then(|arc| scrap::row(&arc, "Chat", chat))
        .and_then(|row| row.list("ChatItemList"));
    let mut visited = outer["collect"]["chatV2"][chat]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut floors = 0;
    if let Some(rows) = rows {
        for row in rows.records() {
            if let Some(zone) = row
                .str("ChatZoneId")
                .filter(|zone| visited_zone(current, zone))
            {
                let zone = json!(zone);
                if !visited.contains(&zone) {
                    visited.push(zone);
                }
                floors = floors.max(row.i64("Floor").unwrap_or(0));
            }
        }
    }
    if !visited.is_empty() {
        outer["collect"]["chatV2"][chat] = json!(visited);
        let floor = &mut outer["collect"]["chat"][chat];
        *floor = json!(floor.as_i64().unwrap_or(0).max(floors));
    }
}

pub(crate) fn settle_challenge(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    outer: &mut Value,
    brief: &Value,
    _record: &Value,
    success: bool,
    now: i64,
) -> Result<Value, RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("深入探索内容缺失"))?;
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let challenge = scrap::row(&detail, "Challenges", id)
        .ok_or_else(|| RuleError::bad_request("深入探索条目无效"))?;
    let ending = if success {
        brief["ending"].as_str()
    } else {
        None
    };
    let missions = super::super::sarkaz_challenge::tasks(state, pkg, current, ending)?;
    let tasks = missions
        .as_array()
        .into_iter()
        .flatten()
        .map(|mission| json!({"taskId":mission["id"],"progress":mission["progress"]}))
        .collect::<Vec<_>>();
    let before = outer["challenge"]["grade"][id].as_i64() == Some(2);
    let complete = before
        || (!tasks.is_empty()
            && tasks
                .iter()
                .all(|task| task["progress"][0].as_i64() == task["progress"][1].as_i64()));
    let mut items = Vec::new();
    if complete {
        outer["challenge"]["grade"][id] = json!(2);
        if outer["challenge"]["reward"][id].as_i64().unwrap_or(0) == 0 {
            let rewards = challenge
                .list("Rewards")
                .map(|list| RewardBundle::from_list(pkg, list))
                .unwrap_or_default();
            grant_rewards_with_chars(state, pkg, now, &rewards)?;
            items = rewards
                .iter()
                .map(|item| json!({"id":item.id,"count":item.count,"type":item.item_type}))
                .collect();
            outer["challenge"]["reward"][id] = json!(1);
        }
        sync_challenges(outer, &detail, now);
    }
    Ok(
        json!({"items":items,"before":before,"complete":complete,"tasks":tasks,"score":0,"isHighScore":false}),
    )
}
pub(in crate::rlv2) fn opening_relics(mode: &str, id: &str) -> &'static [&'static str] {
    match (mode, id) {
        ("MONTH_TEAM", "month_team_1") => &["rogue_4_relic_fight_11"],
        ("MONTH_TEAM", "month_team_2") => &["rogue_4_relic_fight_5"],
        ("MONTH_TEAM", "month_team_3") => &["rogue_4_relic_fight_2"],
        ("MONTH_TEAM", "month_team_4") => &["rogue_4_relic_legacy_149"],
        ("MONTH_TEAM", "month_team_5") => &["rogue_4_relic_legacy_76"],
        ("MONTH_TEAM", "month_team_6") => &["rogue_4_relic_fight_19"],
        ("MONTH_TEAM", "month_team_7") => &["rogue_4_relic_fight_3"],
        ("MONTH_TEAM", "month_team_8") => &["rogue_4_relic_fight_15"],
        ("CHALLENGE", "rogue_4_challenge_01") => &[
            "rogue_4_relic_legacy_54",
            "rogue_4_relic_legacy_53",
            "rogue_4_relic_legacy_173",
        ],
        ("CHALLENGE", "rogue_4_challenge_02") => &[
            "rogue_4_fragment_F_08",
            "rogue_4_relic_fight_4",
            "rogue_4_relic_legacy_26",
        ],
        ("CHALLENGE", "rogue_4_challenge_03") => &[
            "rogue_4_relic_curse_1",
            "rogue_4_relic_curse_3",
            "rogue_4_relic_curse_4",
            "rogue_4_relic_curse_5",
        ],
        ("CHALLENGE", "rogue_4_challenge_04") => &[
            "rogue_4_fragment_D_08",
            "rogue_4_fragment_D_08",
            "rogue_4_relic_fight_22",
        ],
        ("CHALLENGE", "rogue_4_challenge_05") => &["rogue_4_relic_fight_16"],
        ("CHALLENGE", "rogue_4_challenge_06") => {
            &["rogue_4_relic_legacy_176", "rogue_4_relic_legacy_183"]
        }
        ("CHALLENGE", "rogue_4_challenge_07") => &[
            "rogue_4_relic_hand_5",
            "rogue_4_relic_fight_19",
            "rogue_4_relic_fight_2",
        ],
        ("CHALLENGE", "rogue_4_challenge_08") => {
            &["rogue_4_relic_explore_7", "rogue_4_relic_fight_18"]
        }
        ("CHALLENGE", "rogue_4_challenge_09") => &[
            "rogue_4_relic_legacy_95",
            "rogue_4_relic_legacy_73",
            "rogue_4_relic_legacy_167",
        ],
        ("CHALLENGE", "rogue_4_challenge_10") => &[
            "rogue_4_relic_legacy_165",
            "rogue_4_relic_legacy_87",
            "rogue_4_relic_legacy_138",
        ],
        ("CHALLENGE", "rogue_4_challenge_11") => &[
            "rogue_4_relic_legacy_158",
            "rogue_4_relic_res_6",
            "rogue_4_relic_legacy_153",
        ],
        ("CHALLENGE", "rogue_4_challenge_12") => &[
            "rogue_4_relic_explore_10",
            "rogue_4_relic_res_16",
            "rogue_4_relic_legacy_173",
        ],
        _ => &[],
    }
}

pub(in crate::rlv2) fn finish_initial_holdings(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mut current: Value,
) -> Result<(), RuleError> {
    let mode = current["game"]["mode"].as_str().unwrap_or_default();
    let id = current["game"]["predefined"].as_str().unwrap_or_default();
    let items = opening_relics(mode, id);
    let queue = current["player"]["pending"]
        .as_array_mut()
        .filter(|queue| {
            queue
                .first()
                .is_some_and(|event| event["type"].as_str() == Some("GAME_INIT_MODE_RELIC"))
        })
        .ok_or_else(|| RuleError::bad_request("当前没有待确认的初始持有物"))?;
    queue.remove(0);
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("缺少萨卡兹主题内容"))?;
    let mut player = current["player"].take();
    for &item in items {
        if item.starts_with("rogue_4_fragment_") {
            super::super::sarkaz_mechanics::add_fragment(state, pkg, &mut current, item, now)?;
        } else {
            grant_reward_item(
                state, pkg, THEME, &detail, &mut player, &mut current,
                &json!({"id":item,"count":1}), now,
            )?;
        }
    }
    current["player"] = player;
    super::super::sarkaz_mechanics::write_current(state, current)
}
