use dtnext_rules_core::prelude::*;
use crate::opening::sync_months;
use crate::*;

const THEME: &str = "rogue_2";
const MONTH_TEAM: &str = "MONTH_TEAM";
const CHALLENGE: &str = "CHALLENGE";

fn challenges<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail.records("Challenges").filter_map(|row| row.table("Value"))
}

pub(crate) fn sync_outer(state: &mut PlayerState, pkg: &Package, outer: &mut Value, now: i64) {
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let counts = ExplorationCounts::load(state, THEME);
    let normal_ending = rogue_2_story::any_clear(&outer["record"], &counts);
    let normal_run = normal_ending
        || counts.played_normal()
        || outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64()
            == Some(1);
    let has_saved_access = outer["collect"]["mode"][CHALLENGE]["state"].as_i64() == Some(1);
    let challenge_open = (normal_ending || has_saved_access)
        && common::mode_grades(&detail, CHALLENGE)
            .any(|(_, row)| common::enrollment_open(&detail, row.str("EnrollId"), now));
    for (mode, open) in [(MONTH_TEAM, normal_run), (CHALLENGE, challenge_open)] {
        let entry = &mut outer["collect"]["mode"][mode];
        if open || entry.is_null() {
            *entry = json!({"state":i64::from(open),"progress":[0,1]});
        }
    }
    if normal_run {
        sync_months(outer, &detail, |row| monthly::month_available(pkg, THEME, row, now));
    }
    if challenge_open {
        if !outer["challenge"].is_object() {
            outer["challenge"] = json!({"reward":{},"grade":{},"collect":{},"highScore":{}});
        }
        let mut rows: Vec<_> = challenges(&detail).collect();
        rows.sort_by_key(|row| (row.i64("ChallengeGroup"), row.i64("SortId")));
        let mut previous_group = None;
        let mut previous_complete = false;
        for row in rows {
            let id = some_or!(row.str("ChallengeId"), continue);
            let group = row.i64("ChallengeGroup");
            let open = group != previous_group || previous_complete;
            previous_group = group;
            previous_complete = common::sync_challenge_grade(outer, id, open);
        }
    }
}

pub(crate) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    mode: &str,
    id: Option<&str>,
    grade: i64,
    now: i64,
) -> RuleResult<Option<Value>> {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    RuleError::reject_if(authored_reopen_cooldown_active(state, pkg, THEME, mode, now), "水月与深蓝之树仍在重返陆地冷却中")?;
    let mut outer = state
        .get(&["rlv2", "outer", THEME])
        .unwrap_or_else(|| json!({}));
    sync_outer(state, pkg, &mut outer, now);
    let id = id.unwrap_or_default();
    let character = match mode {
        MONTH_TEAM if grade == 0 => {
            let allowed = outer["monthTeam"]["valid"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)));
            let row = detail.dict_record("MonthSquad", id)
                .filter(|_| {
                    allowed && outer["collect"]["mode"][MONTH_TEAM]["state"].as_i64() == Some(1)
                }).or_bad_request("该追忆映射尚未开放")?;
            let member = row.list("TeamChars").and_then(|chars| chars.table(0))
                .and_then(crate::starting_character::Member::from_month)
                .or_internal("追忆映射干员内容缺失")?;
            Some(monthly::build_character(pkg, THEME, member)?)
        }
        CHALLENGE if grade == 0 => {
            if outer["collect"]["mode"][CHALLENGE]["state"].as_i64() != Some(1)
                || outer["challenge"]["grade"][id].i64_or_zero() < 1
            {
                return Err(RuleError::bad_request("该深入探索条目尚未开放"));
            }
            None
        }
        MONTH_TEAM | CHALLENGE => return Err(RuleError::bad_request("集成战略模式不支持该难度")),
        _ => None,
    };
    state.set_value(&["rlv2", "outer", THEME], outer)?;
    Ok(character)
}

pub(crate) fn investigation(current: &Value) -> Option<i64> {
    common::challenge_number(&current["game"], THEME)
}

pub(crate) fn opening_virtues(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let (fixed, count) = match investigation(current) {
        Some(6) => (Some("rogue_2_virtue_12"), 0),
        Some(7) => (Some("rogue_2_virtue_13"), 1),
        Some(8) => (None, 4),
        _ => return Ok(Vec::new()),
    };
    let mut virtues: Vec<String> = fixed.into_iter().map(str::to_owned).collect();
    current["buff"]["squadBuff"] = json!(virtues);
    virtues.extend(crate::dice::grant_immediate_virtues(
        state, detail, current, "investigation-start", count,
    ));
    let mut player = current["player"].take();
    let pushes = RunRewards::new(pkg, THEME, detail, now).virtues(state, &mut player, current, virtues)?;
    current["player"] = player;
    Ok(pushes)
}

fn default_task<'a>(detail: &Record<'a>, id: &str) -> Option<Record<'a>> {
    common::default_task(&detail.dict_record("Challenges", id)?)
}

pub(crate) fn opening_mission(detail: &Record<'_>, mode: &str, id: &str) -> Option<Value> {
    if mode != CHALLENGE {
        return None;
    }
    Some(common::ChallengeTask::read(&default_task(detail, id)?)?.single_mission(0))
}

pub(crate) fn progress(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    event: &str,
    argument: &str,
    amount: i64,
) {
    if investigation(current).is_none()
        || amount <= 0
        || player["innerMission"][0]["tmpl"].as_str() != Some(event)
    {
        return;
    }
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let id = current["game"]["predefined"].str_or_empty();
    let params = some_or!(default_task(&detail, id).and_then(|task| task.list("CompletionParams")), return);
    if params
        .str(1)
        .is_some_and(|allowed| !allowed.split(',').any(|item| item == argument))
    {
        return;
    }
    let before = player["innerMission"][0]["progress"][0].i64_or_zero();
    let after = if event == "ZONE_ENTER" {
        before.max(amount)
    } else {
        before.saturating_add(amount)
    };
    player["innerMission"][0]["progress"][0] = json!(after);
}

pub(crate) fn recruit(pkg: &Package, current: &Value, player: &mut Value, member: &Value) {
    if investigation(current) == Some(2) {
        if let Some(profession) = common::member_profession(pkg, member) {
            progress(pkg, current, player, "CHAR_RECRUIT", &profession, 1);
        }
    }
}

pub(crate) fn record_squad(state: &mut PlayerState, squad: &Value) -> RuleResult {
    let current = state.get(&["rlv2", "current"]).unwrap_or_default();
    if matches!(investigation(&current), Some(11 | 12)) {
        let ids = crate::rogue_5_mechanics::squad_members(squad);
        crate::ext::ext_set(state, &["rlv2", "battle", "investigationSquad"], json!(ids))?;
    }
    Ok(())
}

pub(crate) fn finish_investigation(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    battle: &Value,
    ending: &str,
) {
    let id = some_or!(investigation(current), return);
    if id == 8 {
        progress(pkg, current, player, "ENDING_PASS", ending, 1);
        return;
    }
    if !matches!(id, 11 | 12) {
        return;
    }
    let detail = some_or!(pkg.rogue_detail(THEME), return);
    let id = current["game"]["predefined"].str_or_empty();
    let params = some_or!(default_task(&detail, id).and_then(|task| task.list("CompletionParams")), return);
    let required = some_or!(params.str(3).and_then(|num| num.parse::<usize>().ok()), return);
    let actual = battle["investigationSquad"].array_items()
        .filter_map(Value::as_str)
        .filter_map(|id| common::member_profession(pkg, &current["troop"]["chars"][id]))
        .filter(|role| Some(role.as_str()) == params.str(2))
        .count();
    if actual >= required {
        progress(pkg, current, player, "ENDING_PROFESSION_PASS", ending, 1);
    }
}
