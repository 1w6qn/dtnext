use dtnext_rules_core::prelude::*;

pub(super) trait RunState {
    fn run_part(&mut self, section: &str) -> Option<Value>;
    fn save_part(&mut self, section: &str, value: impl std::borrow::Borrow<Value>) -> RuleResult;
    fn save_present(&mut self, current: &Value, sections: &[&str]) -> RuleResult;
    fn save_changed(&mut self, current: &Value, section: &str, before: &Option<Value>) -> RuleResult;
}

impl RunState for PlayerState {
    fn run_part(&mut self, section: &str) -> Option<Value> {
        self.get(&["rlv2", "current", section])
    }

    fn save_part(&mut self, section: &str, value: impl std::borrow::Borrow<Value>) -> RuleResult {
        self.set_value(&["rlv2", "current", section], value)?;
        Ok(())
    }

    fn save_present(&mut self, current: &Value, sections: &[&str]) -> RuleResult {
        for &key in sections {
            if let Some(value) = current.get(key) {
                self.save_part(key, value)?;
            }
        }
        Ok(())
    }

    fn save_changed(&mut self, current: &Value, section: &str, before: &Option<Value>) -> RuleResult {
        if current.get(section) != before.as_ref() {
            self.save_present(current, &[section])?;
        }
        Ok(())
    }
}

pub(super) fn transaction<T>(
    state: &mut PlayerState,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<T> {
    let mut candidate = state.fork();
    let outcome = apply(&mut candidate)?;
    *state = candidate;
    Ok(outcome)
}

pub(super) fn refresh_missions(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    super::sami_modes::refresh_investigation_tasks(state, pkg)?;
    super::jiyuan_progress::update_challenge(state, pkg)?;
    super::sarkaz_challenge::update(state, pkg)
}

pub(super) fn resolve_event<T>(
    state: &mut PlayerState,
    pkg: &Package,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<T> {
    transaction(state, |candidate| {
        let result = apply(candidate)?;
        refresh_missions(candidate, pkg)?;
        Ok(result)
    })
}

pub(super) fn member_form_id(member: &Value) -> Option<&str> {
    member["currentTmpl"]
        .as_str()
        .filter(|id| !id.is_empty())
        .or_else(|| member["tmplId"].as_str().filter(|id| !id.is_empty()))
        .or_else(|| member["charId"].as_str())
}

pub(super) fn member_profession(pkg: &Package, member: &Value) -> Option<String> {
    dtnext_rules_core::character::char_profession(pkg, member_form_id(member)?)
}

pub(super) const TACTICAL_PROFESSIONS: [&[&str]; 4] = [
    &["PIONEER", "WARRIOR"],
    &["TANK", "SUPPORT"],
    &["MEDIC", "SNIPER"],
    &["CASTER", "SPECIAL"],
];

pub(super) fn count_professions(professions: &[String], group: &[&str]) -> i64 {
    professions.iter().filter(|role| group.contains(&role.as_str())).count() as i64
}

pub(super) fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get_str(&["rlv2", "current", "game", "theme"])
        .filter(|theme| !theme.is_empty())
}

pub(super) fn topic_open(state: &mut PlayerState, pkg: &Package, theme: &str, now: i64) -> bool {
    let stage = pkg
        .root_record(super::RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"));
    stage.is_some_and(|stage| dtnext_rules_core::activity::stage_cleared(state, stage)) && pkg
        .record(super::RLV2_TABLE, "Topics", theme)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now >= start)
}

pub(super) fn enrollment_open(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        detail.dict_record("Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

pub(super) fn mode_grades<'a>(
    detail: &Record<'a>,
    mode: &str,
) -> impl Iterator<Item = (i64, Record<'a>)> {
    let mode = mode_id(mode);
    detail.records("Difficulties").filter_map(move |row| {
        (row.i64("ModeDifficulty") == Some(mode)).then(|| (row.i64_or_zero("Grade"), row))
    })
}

pub(super) fn difficulty_open(detail: &Record<'_>, mode: &str, grade: i64, now: i64) -> bool {
    mode_grades(detail, mode).any(|(id, row)| {
        id == grade && enrollment_open(detail, row.str("EnrollId"), now)
    })
}

pub(super) fn band_grades(outer: &Value) -> impl Iterator<Item = (&str, i64)> {
    outer["record"]["bandGrade"].object_values()
        .filter_map(Value::as_object)
        .flat_map(|grades| grades.iter())
        .filter_map(|(ending, grade)| Some((ending.as_str(), grade.as_i64()?)))
}

pub(super) fn best_grade_with_history(outer: &Value, ending_prefix: &str) -> Option<i64> {
    let bands = band_grades(outer)
        .filter(|(ending, _)| ending.starts_with(ending_prefix))
        .map(|(_, grade)| grade);
    let history = outer["record"]["history"].array_items()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64());
    bands.chain(history).max()
}

pub(super) fn increment(value: &mut Value, delta: i64) {
    *value = json!(value.as_i64().unwrap_or(0).saturating_add(delta));
}

pub(super) fn record_won_stages(state: &mut PlayerState, outer: &mut Value) {
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            increment(&mut outer["record"]["stageCnt"][stage], count.i64_or_zero());
        }
    }
}

pub(super) fn challenge_completed(outer: &Value, id: &str) -> bool {
    outer["challenge"]["grade"][id].as_i64() == Some(2)
        || outer["challenge"]["reward"][id].as_i64() == Some(1)
}

pub(super) fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

pub(super) fn require_theme(state: &mut PlayerState) -> RuleResult<String> {
    current_theme(state).ok_or_else(no_run)
}

pub(super) fn theme_detail<'a>(pkg: &'a Package, theme: &str) -> RuleResult<Record<'a>> {
    pkg.record(super::RLV2_TABLE, super::RLV2_DETAILS, theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))
}

pub(super) fn require_current(state: &mut PlayerState) -> RuleResult<Value> {
    state.get(&["rlv2", "current"]).ok_or_else(no_run)
}

pub(super) fn require_player(state: &mut PlayerState) -> RuleResult<Value> {
    state.run_part("player").ok_or_else(no_run)
}

pub(super) fn player_from_current(current: &Value) -> RuleResult<Value> {
    current.get("player").cloned().ok_or_else(no_run)
}

// 无对局的存档仍可含默认 player。仅在入口要求非空闲时校验，保留各阶段自己的状态错误。
pub(super) fn ensure_active(player: &Value) -> RuleResult {
    match player.field_str("state") {
        None | Some("") | Some("NONE") => Err(no_run()),
        Some(_) => Ok(()),
    }
}

pub(super) fn pending_slice(player: &Value) -> &[Value] {
    player.field_array("pending").map_or(&[], Vec::as_slice)
}

pub(super) fn pending_events(player: &Value) -> Vec<Value> {
    pending_slice(player).to_vec()
}

pub(super) fn pending_event(event_type: &str, index: i64, content: Value) -> Value {
    json!({
        "index": format!("e_{index}"),
        "type": event_type,
        "content": content,
    })
}

pub(super) fn next_event_index(state: &mut PlayerState) -> RuleResult<i64> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current + 1)?;
    Ok(current)
}

fn event_seq_from_pending(state: &mut PlayerState) -> Option<i64> {
    let pending = state.get(&["rlv2", "current", "player", "pending"])?;
    let max = pending
        .as_array()?
        .iter()
        .filter_map(|event| event.field_str("index"))
        .filter_map(|index| index.strip_prefix("e_"))
        .filter_map(|digits| digits.parse::<i64>().ok())
        .max()?;
    Some(max + 1)
}

pub(super) fn set_event_seq(state: &mut PlayerState, value: i64) -> RuleResult {
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], value)?;
    Ok(())
}

pub(super) fn seed(now: i64, theme: &str, key: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        theme.as_bytes(),
        key.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

pub(crate) fn mode_id(mode: &str) -> i64 {
    match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "HARD" => 3,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => 2,
    }
}

pub(crate) fn default_ending(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    let num: i64 = num.parse().unwrap_or(1);
    if num <= 1 {
        "ro_ending_1".to_string()
    } else {
        format!("ro{num}_ending_1")
    }
}

pub(crate) fn run_counter_add(state: &mut PlayerState, path: &[&str], delta: i64) {
    let mut full: Vec<&str> = vec!["rlv2", "run"];
    full.extend_from_slice(path);
    let current = crate::ext::ext_get_i64(state, &full).unwrap_or(0);
    let _ = crate::ext::ext_set_i64(state, &full, current.saturating_add(delta));
}
