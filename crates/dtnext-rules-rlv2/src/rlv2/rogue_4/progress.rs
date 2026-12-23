use dtnext_rules_core::prelude::*;
use super::super::*;
use std::sync::{Arc, Weak};

const THEME: &str = "rogue_4";
const OUTER: &[&str] = &["rlv2", "outer", THEME];

pub fn run_count(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", key]).unwrap_or(0)
}

fn constant(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_root()?
        .table("Constant")
}

fn normal_cleared(state: &mut PlayerState, outer: &Value) -> bool {
    outer["record"]["endingCnt"]["NORMAL"].as_object()
        .is_some_and(|rows| rows.values().any(|count| count.i64_or_zero() > 0))
        || best_normal_grade(state, outer).is_some()
}

pub fn best_normal_grade(state: &mut PlayerState, outer: &Value) -> Option<i64> {
    runtime::opening::activity::eligible_grade(state, outer, THEME, "ro4_ending_")
}

fn has_explored(state: &mut PlayerState, outer: &Value) -> bool {
    outer["record"]["modeCnt"]["NORMAL"].i64_or_zero() > 0
        || normal_cleared(state, outer)
        || outer["collect"]["mode"]["MONTH_TEAM"]["state"].i64_or_zero()
            > 0
}

fn challenge_rows<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail.records("Challenges").filter_map(|row| row.table("Value"))
}

pub(in crate::rlv2) fn sync_challenges(state: &mut PlayerState, outer: &mut Value, detail: &Record<'_>, now: i64) {
    let has_saved_access = outer["collect"]["mode"]["CHALLENGE"]["state"].as_i64() == Some(1);
    if !(normal_cleared(state, outer) || has_saved_access)
        || !common::difficulty_open(detail, "CHALLENGE", 0, now)
    {
        return;
    }
    for row in challenge_rows(detail) {
        let id = some_or!(row.str("ChallengeId"), continue);
        if common::challenge_completed(outer, id) {
            outer["challenge"]["grade"][id] = json!(2);
        } else if outer["challenge"]["grade"][id].i64_or_zero() == 0
            && common::challenge_requirement_met(detail, &row, |prerequisite| {
                common::challenge_completed(outer, prerequisite)
            })
        {
            outer["challenge"]["grade"][id] = json!(1);
        }
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    let constants = constant(pkg);
    RuleError::reject_if(!common::difficulty_open(detail, mode, args.mode_grade, now), "该探索难度尚未开放")?;

    let mut outer = state.get(OUTER).unwrap_or(Value::Null);
    let id = args.predefined_id.as_deref().unwrap_or_default();
    let available = match mode {
        "NORMAL" => {
            id.is_empty()
                && (args.mode_grade == 0
                    || best_normal_grade(state, &outer)
                        .is_some_and(|best| args.mode_grade <= best.saturating_add(1))
                    || outer["collect"]["modeGrade"][mode][args.mode_grade.to_string()]["state"]
                        .i64_or_zero()
                        > 0)
        }
        "MONTH_TEAM" => has_explored(state, &outer) && monthly::narrator(pkg, detail, id, now).is_some(),
        "CHALLENGE" => {
            sync_challenges(state, &mut outer, detail, now);
            detail.dict_record("Challenges", id).is_some()
                && outer["challenge"]["grade"][id].i64_or_zero() > 0
        }
        _ => false,
    };
    RuleError::reject_if(!available, "尚未解锁该探索难度或模式")?;
    let cooldown = match mode {
        "NORMAL" => constants.and_then(|row| row.i64("OrdiModeReOpenCoolDown")),
        "MONTH_TEAM" => constants.and_then(|row| row.i64("MonthModeReOpenCoolDown")),
        _ => None,
    }
    .unwrap_or(0);
    if let Some(last) = outer["record"]["last"].as_i64().filter(|&last| last > 0) {
        RuleError::reject_if(now < last.saturating_add(cooldown), "探索重开冷却尚未结束")?;
    }
    Ok(())
}

fn sync_unlocks(state: &mut PlayerState, outer: &mut Value, pkg: &Package, detail: &Record<'_>, now: i64) {
    let completed = best_normal_grade(state, outer);
    let month_open = has_explored(state, outer);
    let challenge_open = normal_cleared(state, outer) && common::difficulty_open(detail, "CHALLENGE", 0, now);
    outer["collect"]["mode"]["NORMAL"] = json!({"state":1,"progress":null});
    if month_open {
        let monthly_grade = &mut outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"];
        if monthly_grade["state"].i64_or_zero() == 0 {
            *monthly_grade = json!({"state":1,"progress":null});
        }
    }
    for (mode, unlocked) in [("MONTH_TEAM", month_open), ("CHALLENGE", challenge_open)] {
        let row = &mut outer["collect"]["mode"][mode];
        let state = i64::from(unlocked);
        if row.is_null() || row["state"].i64_or_zero() < state {
            *row = json!({"state":state,"progress":[state,1]});
        }
    }
    let grades = &mut outer["collect"]["modeGrade"]["NORMAL"];
    for (grade, row) in common::mode_grades(detail, "NORMAL") {
        if !common::enrollment_open(detail, row.str("EnrollId"), now) {
            continue;
        }
        let entry = &mut grades[grade.to_string()];
        let unlock = match completed {
            Some(best) if grade <= best => 2,
            Some(best) if grade <= best.saturating_add(1) => 1,
            _ => i64::from(grade == 0),
        };
        if entry.is_null() || entry["state"].i64_or_zero() < unlock {
            *entry = json!({"state":unlock,"progress":null});
        }
    }
    let teams = detail.records("MonthSquad").filter_map(|row| row.str("Key"))
        .filter(|id| monthly::narrator(pkg, detail, id, now).is_some())
        .collect::<Vec<_>>();
    outer["monthTeam"]["valid"] = json!(teams);
    sync_challenges(state, outer, detail, now);
}

pub struct CheckedRogue4 {
    package: Weak<Package>,
    outer: dtnext_state::ObjectStamp,
    checked_at: i64,
    next_change: Option<i64>,
}

// 难度与挑战取决于 Enrolls，月度队伍在各自的起止时间及全部常驻时切换。
fn next_unlock_change(pkg: &Package, detail: &Record<'_>, now: i64) -> Option<i64> {
    let stored = pkg.rogue_topic(THEME)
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

pub fn sync(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    checked: &mut Option<Arc<CheckedRogue4>>,
) -> RuleResult {
    if !common::topic_open(state, pkg, THEME, now) {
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
    let detail = some_or!(pkg.rogue_detail(THEME), return Ok(()));
    let version = state.version();
    if state.object_len(OUTER).is_none() {
        let init = some_or!(find_init_row(&detail, "NORMAL", 0, None), return Ok(()));
        ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    initialise_outer(state, pkg, &detail, now)?;
    if state.version() == version {
        *checked = state.object_stamp(OUTER).map(|outer| Arc::new(CheckedRogue4 {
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
) -> RuleResult {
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
    sync_unlocks(state, &mut outer, pkg, detail, now);
    // Old successful results can repair missing gallery keys. A previously
    // stored picture is neither evidence of a clear nor something to revoke.
    for (ending, _) in dtnext_data::record::key_values(detail.list("Endings")) {
        if ["NORMAL", "MONTH_TEAM"].into_iter()
            .any(|mode| outer["record"]["endingCnt"][mode][ending].i64_or_zero() > 0)
        {
            crate::rlv2::endbook::project_ending_picture(pkg, detail, THEME, &mut outer, ending, now);
        }
    }
    super::super::growth_bands::for_package(pkg).sync_outer(THEME, detail, &mut outer, now);
    if outer != before {
        state.set_value(OUTER, outer)?;
    }
    monthly::initialise_theme_missions(state, pkg, THEME, now)
}

pub(crate) fn sample_efficiency(pkg: &Package, current: &Value, unlocked: Option<&Value>) -> i64 {
    100 + super::super::development::theme_display_total(pkg, THEME, unlocked, "display_grow_point")
        + crate::rlv2::development::effects::linked(pkg, THEME, unlocked, &current["game"],
            crate::rlv2::development::effects::Effect::GrowthPoints, None)
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    let mode = brief["mode"].str_or_empty();
    if !matches!(mode, "NORMAL" | "MONTH_TEAM") {
        return Ok(());
    }
    let detail = some_or!(pkg.rogue_detail(THEME), return Ok(()));
    let ending = brief["ending"].str_or_empty();
    let grade = brief["modeGrade"].i64_or_zero();
    let band = brief["band"].str_or_empty();
    increment(&mut outer["record"]["modeCnt"][mode], 1);
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            increment(
                &mut outer["record"]["stageCnt"][stage],
                count.i64_or_zero(),
            );
        }
    }
    if success && detail.dict_record("Endings", ending).is_some() {
        let seeded = runtime::opening::activity::is_seeded(state);
        let open = runtime::opening::activity::ending_open(outer, ending);
        if !seeded {
            increment(&mut outer["record"]["endingCnt"][mode][ending], 1);
            if mode == "NORMAL" { runtime::opening::activity::note_unrestricted_win(state, THEME, grade)?; }
        }
        if !seeded || open {
            crate::rlv2::endbook::project_clear(pkg, &detail, THEME, outer, current, ending, now);
            crate::rlv2::endbook::project_battle_conditions(state, pkg, &detail, outer, ending, now);
        }
        if !seeded && mode == "NORMAL" && !band.is_empty() {
            let root = content::normal_band_id(&detail, band);
            common::record_band(outer, root, ending, grade, 0);
        }
    }
    if mode == "NORMAL" {
        let inventory = current["inventory"]["relic"].as_object();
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
                .is_some_and(|arc| arc.dict_record("Relic", id).is_some())
            {
                outer["collect"]["relic"][id] = json!({"state":2,"progress":null});
            }
        }
        common::record_history(outer, &detail, THEME, brief, success, now);
    }
    sync_unlocks(state, outer, pkg, &detail, now);
    Ok(())
}

fn increment(slot: &mut Value, count: i64) {
    if count > 0 {
        *slot = json!(slot.as_i64().unwrap_or(0).saturating_add(count));
    }
}

pub(in crate::rlv2) fn opening_relics(
    pkg: &Package, detail: &Record<'_>, mode: &str, id: &str,
) -> RuleResult<Vec<String>> {
    if mode == "CHALLENGE" {
        let items = super::super::opening::challenge_holdings(pkg, detail, THEME, id)?.items;
        if id == "rogue_4_challenge_03" && items.is_empty() {
            // The original description specifies four cursed relics, not their identities.
            return Ok(["rogue_4_relic_curse_1", "rogue_4_relic_curse_3",
                "rogue_4_relic_curse_4", "rogue_4_relic_curse_5"].map(str::to_owned).to_vec());
        }
        return Ok(items);
    }
    let monthly: &[&str] = if mode == "MONTH_TEAM" {
        match id {
            "month_team_1" => &["rogue_4_relic_fight_11"],
            "month_team_2" => &["rogue_4_relic_fight_5"],
            "month_team_3" => &["rogue_4_relic_fight_2"],
            "month_team_4" => &["rogue_4_relic_legacy_149"],
            "month_team_5" => &["rogue_4_relic_legacy_76"],
            "month_team_6" => &["rogue_4_relic_fight_19"],
            "month_team_7" => &["rogue_4_relic_fight_3"],
            "month_team_8" => &["rogue_4_relic_fight_15"],
            _ => &[],
        }
    } else {
        &[]
    };
    Ok(monthly.iter().map(|id| (*id).to_owned()).collect())
}

pub(in crate::rlv2) fn finish_initial_holdings(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    mut current: Value,
) -> RuleResult {
    let queue = current["player"]["pending"]
        .as_array_mut()
        .filter(|queue| {
            queue
                .first()
                .is_some_and(|event| event["type"].as_str() == Some("GAME_INIT_MODE_RELIC"))
        }).or_bad_request("当前没有待确认的初始持有物")?;
    let event = queue.remove(0);
    let mut player = current["player"].take();
    super::super::opening::grant_mode_relics(state, pkg, now, THEME, &mut current, &mut player, &event)?;
    current["player"] = player;
    super::super::rogue_4_mechanics::write_current(state, current)
}
