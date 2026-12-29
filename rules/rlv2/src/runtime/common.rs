use dtnext_rules_core::prelude::*;

pub(crate) trait RunState {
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

pub(crate) fn refresh_missions(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Some(refresh) = current_theme(state)
        .as_deref().and_then(crate::runtime::profile::Topic::parse)
        .and_then(|topic| topic.profile().refresh_mission)
    {
        refresh(state, pkg)?;
    }
    Ok(())
}

pub(crate) fn save_missions(state: &mut PlayerState, missions: Value) -> RuleResult {
    let path = ["rlv2", "current", "player", "innerMission"];
    if state.get(&path).as_ref() != Some(&missions) {
        state.set_value(&path, missions)?;
    }
    Ok(())
}

pub(crate) fn resolve_event<T>(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<T> {
    crate::runtime::RunTxn::resolve(state, pkg, |candidate| {
        let result = apply(candidate)?;
        crate::endbook::note_current_scene(candidate, pkg, now)?;
        Ok(result)
    })
}

/// The e79 handbook supplies race labels but omits its EnemyTags vector.
/// Use the original combat definition's defined tag value. The accepted
/// report identifies the enemy, not its level, so disagreeing authored
/// values must not be attributed to the wrong variant.
pub(crate) fn native_enemy_races<'p>(pkg: &'p Package, id: &str) -> Option<std::collections::BTreeSet<&'p str>> {
    let levels = pkg.list("enemy_database", "Enemies", id)?;
    let mut known = None;
    for row in levels.records() {
        let Some(tags) = row.table("EnemyData").and_then(|data| data.table("EnemyTags"))
            .filter(|tag| tag.bool("MDefined") == Some(true))
        else { continue; };
        let set: std::collections::BTreeSet<_> = tags.list("MValue").into_iter()
            .flat_map(|list| (0..list.len()).filter_map(move |index| list.str(index)))
            .collect();
        if known.as_ref().is_some_and(|before| *before != set) { return None; }
        known = Some(set);
    }
    known
}

pub(crate) fn member_form_id(member: &Value) -> Option<&str> {
    member["currentTmpl"]
        .as_str()
        .filter(|id| !id.is_empty())
        .or_else(|| member["tmplId"].as_str().filter(|id| !id.is_empty()))
        .or_else(|| member["charId"].as_str())
}

pub(crate) fn member_profession(pkg: &Package, member: &Value) -> Option<String> {
    dtnext_rules_core::character::char_profession(pkg, member_form_id(member)?)
}

pub(crate) const TACTICAL_PROFESSIONS: [&[&str]; 4] = [
    &["PIONEER", "WARRIOR"],
    &["TANK", "SUPPORT"],
    &["MEDIC", "SNIPER"],
    &["CASTER", "SPECIAL"],
];

pub(crate) fn count_professions(professions: &[String], group: &[&str]) -> i64 {
    professions.iter().filter(|role| group.contains(&role.as_str())).count() as i64
}

pub(crate) fn settle_standard_bands(
    state: &mut PlayerState, pkg: &Package, theme: &str, outer: &mut Value, current: &Value,
    brief: &Value, success: bool,
) {
    let (gold, roster_target) = match theme {
        "rogue_1" => ("goldGained", 20),
        "rogue_2" => ("goldEarned", 20),
        "rogue_3" => ("samiGold", 15),
        _ => return,
    };
    let zone3 = crate::ext::ext_get_i64(state, &["rlv2", "run", "clearedZones", "zone_3"]).unwrap_or(0);
    let gold_gained = run_count(state, gold);
    let exp = "expEarned";
    let exp_earned = run_count(state, exp);
    let bands = &mut outer["collect"]["band"];
    let mut track = |id: i64, value: i64, target: i64, cumulative: Option<&str>| {
        let slot = &mut bands[format!("{theme}_band_{id}")];
        if slot["state"].i64_or_zero() > 0 {
            return;
        }
        let saved = slot["progress"][0].i64_or_zero();
        let progress = match cumulative {
            Some(field) => {
                let total = crate::ext::ext_get_i64(state, &["rlv2", "progress", theme, field]).unwrap_or(0);
                saved.max(total).saturating_add(value)
            }
            None => saved.max(value),
        };
        *slot = if progress >= target {
            json!({"state":1,"progress":null})
        } else {
            json!({"state":0,"progress":[progress,target]})
        };
    };
    track(2, zone3, 1, None);
    track(3, gold_gained, 200, Some(gold));
    track(9, exp_earned, 1000, Some(exp));
    if success {
        let hp = brief["endProperty"]["hp"].as_i64()
            .unwrap_or_else(|| current["player"]["property"]["hp"]["current"].i64_or_zero());
        track(4, hp, 10, None);
        let chars = &current["troop"]["chars"];
        let roles: Vec<_> = chars.object_values()
            .filter_map(|member| member_profession(pkg, member)).collect();
        for (id, group) in (5..).zip(TACTICAL_PROFESSIONS) {
            track(id, count_professions(&roles, group), 5, None);
        }
        track(10, chars.object_values().count() as i64, roster_target, None);
    }
}

pub(crate) fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get_str(&["rlv2", "current", "game", "theme"])
        .filter(|theme| !theme.is_empty())
}

pub(crate) fn settlement_pending(state: &mut PlayerState) -> bool {
    state.get(&["rlv2", "current", "record", "brief"]).is_some_and(|brief| brief.is_object())
        || state.get(&["rlv2", "current", "player", "pending"]).is_some_and(|events| {
            events.array_items().any(|event| event["type"] == "GAME_SETTLE")
        })
}

pub(crate) fn topic_open(state: &mut PlayerState, pkg: &Package, theme: &str, now: i64) -> bool {
    let stage = pkg.rogue_root()
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"));
    stage.is_some_and(|stage| dtnext_rules_core::activity::stage_cleared(state, stage)) && pkg.rogue_topic(theme)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now >= start)
}

pub(crate) fn enrollment_open(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        detail.dict_record("Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

pub(crate) fn difficulty_rows(data: Record<'_>) -> impl Iterator<Item = ((i64, i64), Record<'_>)> {
    data.records("Difficulties")
        .filter_map(|row| Some(((row.enum_value("ModeDifficulty")?, row.i64("Grade")?), row)))
}

pub(crate) fn mode_grades<'a>(
    detail: &Record<'a>,
    mode: &str,
) -> impl Iterator<Item = (i64, Record<'a>)> {
    let mode = mode_id(mode);
    difficulty_rows(*detail).filter_map(move |((id, grade), row)| {
        (id == mode).then_some((grade, row))
    })
}

pub(crate) fn difficulty<'a>(detail: &Record<'a>, mode: &str, grade: i64) -> Option<Record<'a>> {
    mode_grades(detail, mode).find_map(|(id, row)| (id == grade).then_some(row))
}

pub(crate) fn non_battle_node(pkg: &Package, kind: i64) -> bool {
    const EVENT: &str = "enum__Torappu_RoguelikeEventType";
    match pkg.enum_name(EVENT, kind) {
        None | Some("NONE" | "ALL" | "CHOICES" | "EVENTS" | "UNKNOWN" | "EMPTY") => false,
        Some(_) => pkg.enum_value(EVENT, "BATTLES").is_some_and(|mask| kind & mask == 0),
    }
}

pub(crate) fn can_unlock_item(detail: &Record<'_>, game: &Value) -> bool {
    game["modeGrade"].as_i64()
        .and_then(|grade| difficulty(detail, game["mode"].str_or_empty(), grade))
        .is_some_and(|row| row.bool("CanUnlockItem") == Some(true))
}

pub(crate) fn difficulty_open(detail: &Record<'_>, mode: &str, grade: i64, now: i64) -> bool {
    difficulty(detail, mode, grade).is_some_and(|row| enrollment_open(detail, row.str("EnrollId"), now))
}

pub(crate) fn normal_grade_state(grade: i64, highest: Option<i64>) -> i64 {
    match highest {
        Some(best) if grade <= best => 2,
        Some(best) if grade <= best.saturating_add(1) => 1,
        _ => i64::from(grade == 0),
    }
}

pub(crate) fn normal_available(outer: &Value, grade: i64, highest: Option<i64>) -> bool {
    normal_grade_state(grade, highest) > 0
        || outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"].i64_or_zero() > 0
}

pub(crate) fn sync_grade(outer: &mut Value, mode: &str, grade: i64, status: i64) {
    let slot = &mut outer["collect"]["modeGrade"][mode][grade.to_string()];
    if slot.is_null() || slot["state"].i64_or_zero() < status {
        *slot = json!({"state":status});
    }
}

pub(crate) fn sync_random_group(outer: &mut Value, played: bool) {
    let slot = &mut outer["collect"]["recruitSet"]["recruit_group_random"];
    if slot.is_null() || played && slot["state"].i64_or_zero() == 0 {
        *slot = json!({"state":i64::from(played),"progress":[i64::from(played),1]});
    }
}

pub(crate) fn band_grades(outer: &Value) -> impl Iterator<Item = (&str, i64)> {
    outer["record"]["bandGrade"].object_values()
        .filter_map(Value::as_object)
        .flat_map(|grades| grades.iter())
        .filter_map(|(ending, grade)| Some((ending.as_str(), grade.as_i64()?)))
}

// PlayerRoguelikeDifficultyStatus.USED 只表示使用过该难度，不能证明达成了结局。
pub fn completed_grade(outer: &Value, ending_prefix: &str, counts: &crate::ExplorationCounts) -> Option<i64> {
    let bands = band_grades(outer)
        .filter(|(id, _)| id.starts_with(ending_prefix) && *id != "ro3_ending_c")
        .map(|(_, n)| n);
    bands.max().max(counts.normal_grade())
}

pub(crate) fn best_grade_with_history(outer: &Value, ending_prefix: &str) -> Option<i64> {
    let bands = band_grades(outer)
        .filter(|(ending, _)| ending.starts_with(ending_prefix))
        .map(|(_, grade)| grade);
    let history = outer["record"]["history"].array_items()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64());
    bands.chain(history).max()
}

pub(crate) fn increment(value: &mut Value, delta: i64) {
    *value = json!(value.as_i64().unwrap_or(0).saturating_add(delta));
}

pub(crate) fn record_band(outer: &mut Value, band: &str, ending: &str, grade: i64, initial: i64) {
    increment(&mut outer["record"]["bandCnt"][band][ending], 1);
    let best = &mut outer["record"]["bandGrade"][band][ending];
    *best = json!(best.as_i64().unwrap_or(initial).max(grade));
}

pub(crate) fn record_history(
    outer: &mut Value, detail: &Record<'_>, theme: &str,
    brief: &Value, success: bool, now: i64,
) {
    let Some(constants) = detail.table("DetailConst") else { return };
    let count = constants.i64("HistoricalRecordsCount");
    let start = constants.i64("HistoricalRecordsStartTime");
    let mode = brief["mode"].as_str().unwrap_or("NORMAL");
    if constants.enum_value("HistoricalRecordsMode").is_some_and(|expected| expected != mode_id(mode)) {
        return;
    }
    let limit = match (count, start) {
        (Some(n), Some(ts)) if ts > 0 && now >= ts => usize::try_from(n).ok(),
        _ => None,
    };
    let Some(limit) = limit.filter(|&n| n > 0) else { return };
    if start.is_some_and(|ts| brief["startTs"].i64_or_zero() < ts) { return; }
    let mut row = json!({
        "seed":brief["seed"], "bandId":brief["band"].str_or_empty(), "mode":mode,
        "modeGrade":brief["modeGrade"].i64_or_zero(), "ending":brief["ending"].str_or_empty(),
    });
    match theme {
        "rogue_5" => row["failEnding"] = brief["failEnding"].clone(),
        "rogue_6" => row["failEnding"] = json!(brief["failEnding"].str_or_empty()),
        _ => {}
    }
    row["result"] = json!(i64::from(success));
    row["endTs"] = brief["endTs"].clone();
    let history = &mut outer["record"]["history"];
    if !history.is_array() {
        *history = json!([]);
    }
    let rows = history.as_array_mut().expect("history array");
    rows.push(row);
    rows.drain(..rows.len().saturating_sub(limit));
}

// 官服结算 706、2233、2403 的 stageCnt 同时包含挑战关卡和探索失败的最后一战。
pub(crate) fn record_played_stages(state: &mut PlayerState, outer: &mut Value) {
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "playedStages"]) {
        for (stage, count) in stages {
            increment(&mut outer["record"]["stageCnt"][stage], count.i64_or_zero());
        }
    }
}

pub(crate) fn challenge_number<T: std::str::FromStr>(game: &Value, theme: &str) -> Option<T> {
    if game["theme"].as_str() != Some(theme) || game["mode"] != "CHALLENGE" {
        return None;
    }
    game["predefined"].as_str()?.strip_prefix(theme)?.strip_prefix("_challenge_")?.parse().ok()
}

pub(crate) fn default_task<'a>(challenge: &Record<'a>) -> Option<Record<'a>> {
    challenge.dict_record("ChallengeTasks", challenge.str("DefaultTaskId")?)
}

pub(crate) struct ChallengeTask<'a> {
    pub kind: &'a str,
    pub target: i64,
    pub param: &'a str,
}

impl<'a> ChallengeTask<'a> {
    pub fn read(task: &Record<'a>) -> Option<Self> {
        let params = task.list("CompletionParams")?;
        Some(Self {
            kind: task.str("CompletionClass")?,
            target: params.str(0)?.parse().ok()?,
            param: params.str(1).unwrap_or_default(),
        })
    }

    pub fn single_mission(&self, value: i64) -> Value {
        json!([{"tmpl":self.kind,"progress":[value,self.target]}])
    }

    pub fn basic_count(&self, state: &mut PlayerState) -> Option<i64> {
        let key = match (self.kind, self.param) {
            ("ITEM_COST", "GOLD") => "goldSpent",
            ("ITEM_GET", "GOLD") => "goldGained",
            ("ENEMY_ESCAPE", _) => "enemyEscapes",
            _ => return None,
        };
        Some(run_count(state, key))
    }
}

pub(crate) fn challenge_completed(outer: &Value, id: &str) -> bool {
    outer["challenge"]["grade"][id].as_i64() == Some(2)
        || outer["challenge"]["reward"][id].as_i64() == Some(1)
}

pub(crate) fn sync_challenge_grade(outer: &mut Value, id: &str, open: bool) -> bool {
    let done = challenge_completed(outer, id);
    let field = &mut outer["challenge"]["grade"][id];
    *field = json!(if done { 2 } else { field.i64_or_zero().max(i64::from(open)) });
    done
}

/// Match the authored prerequisite, not the visual order of its entries.
pub(crate) fn challenge_requirement_met(
    detail: &Record<'_>, row: &Record<'_>, outer: &Value,
) -> bool {
    let cleared = |id: &str| challenge_completed(outer, id);
    let Some(text) = row.nonempty_str("ChallengeUnlockDesc") else { return true };
    let Some((target, suffix)) = text.strip_prefix("完成<").or_else(|| text.strip_prefix("通过<"))
        .and_then(|rest| rest.split_once('>')) else { return false };
    let entries = detail.records("Challenges").filter_map(|entry| entry.table("Value"));
    if matches!(suffix, "解锁" | "后解锁") {
        let mut candidates = entries.filter(|entry| entry.str("ChallengeName") == Some(target));
        return candidates.next().and_then(|entry| entry.nonempty_str("ChallengeId")).is_some_and(cleared)
            && candidates.next().is_none();
    }
    let count = suffix.strip_prefix("中任意").and_then(|text| {
        text.strip_suffix("个调查目标解锁").or_else(|| text.strip_suffix("个探索条目后解锁"))
    }).and_then(|n| match n {
        "一" => Some(1), "二" | "两" => Some(2), "三" => Some(3),
        _ => n.parse::<usize>().ok().filter(|&n| n > 0),
    });
    count.is_some_and(|n| entries
        .filter(|entry| entry.str("ChallengeGroupName") == Some(target))
        .filter_map(|entry| entry.nonempty_str("ChallengeId"))
        .filter(|id| cleared(id)).take(n).count() == n)
}

pub(crate) fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

pub(crate) fn require_theme(state: &mut PlayerState) -> RuleResult<String> {
    current_theme(state).ok_or_else(no_run)
}

fn require_theme_settlement_policy(
    state: &mut PlayerState, pkg: &Package, theme: &str,
) -> RuleResult {
    if let Some(topic) = crate::runtime::profile::Topic::parse(theme) {
        let mode = state.get_str(&["rlv2", "current", "game", "mode"]);
        topic.profile().opening.require_policy(pkg, mode.as_deref())?;
    }
    Ok(())
}

pub(crate) fn require_current_settlement_policy(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Some(theme) = current_theme(state) {
        require_theme_settlement_policy(state, pkg, &theme)?;
    }
    Ok(())
}

pub(crate) fn require_playable_theme(state: &mut PlayerState, pkg: &Package) -> RuleResult<String> {
    let theme = require_theme(state)?;
    require_theme_settlement_policy(state, pkg, &theme)?;
    Ok(theme)
}

pub(crate) fn theme_detail<'a>(pkg: &'a Package, theme: &str) -> RuleResult<Record<'a>> {
    pkg.rogue_detail(theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))
}

pub(crate) fn require_current(state: &mut PlayerState) -> RuleResult<Value> {
    state.get(&["rlv2", "current"]).ok_or_else(no_run)
}

pub(crate) fn require_player(state: &mut PlayerState) -> RuleResult<Value> {
    state.run_part("player").ok_or_else(no_run)
}

pub(crate) fn player_from_current(current: &Value) -> RuleResult<Value> {
    current.get("player").cloned().ok_or_else(no_run)
}

// 无对局的存档仍可含默认 player。仅在入口要求非空闲时校验，保留各阶段自己的状态错误。
pub(crate) fn ensure_active(player: &Value) -> RuleResult {
    match player.field_str("state") {
        None | Some("") | Some("NONE") => Err(no_run()),
        Some(_) => Ok(()),
    }
}

pub(crate) fn pending_slice(player: &Value) -> &[Value] {
    crate::runtime::pending::PendingQueue::view(player)
}

pub(crate) fn pending_event(event_type: &str, index: i64, content: Value) -> Value {
    json!({
        "index": format!("e_{index}"),
        "type": event_type,
        "content": content,
    })
}

pub(crate) fn sacrifice_rarity(detail: &Record<'_>, id: &str, kind: i64) -> Option<i64> {
    let item = detail.dict_record("Items", id)?;
    if item.i64("Type") != Some(kind) || item.bool("CanSacrifice") != Some(true) {
        return None;
    }
    item.i64("Rarity").filter(|rarity| (2..=4).contains(rarity))
}

pub(crate) fn sacrifice_event(state: &mut PlayerState, totem: bool, choice: Option<&str>) -> RuleResult<Value> {
    let seq = next_event_index(state)?;
    let mut content = json!({"sacrifice":{"type":i64::from(totem),"priceId":"","cost":0}});
    if let Some(choice) = choice {
        content["sacrifice"]["_choiceId"] = json!(choice);
    }
    Ok(pending_event("SACRIFICE", seq, content))
}

pub(crate) fn exchange_result(
    state: &mut PlayerState, scene: &str, choice: &str, ids: impl IntoIterator<Item = String>,
) -> RuleResult<Value> {
    let rewards: Vec<_> = ids.into_iter().map(|id| json!({"id":id,"type":"ITEM","count":1})).collect();
    let seq = next_event_index(state)?;
    Ok(pending_event("SCENE", seq, json!({"scene":{
        "id":scene, "choices":{(choice):1},
        "choiceAdditional":{(choice):{"rewards":rewards}}, "independent":false,
    }})))
}

const EVENT_SEQ: &[&str] = &["rlv2", "run", "eventSeq"];

pub(crate) fn next_event_index(state: &mut PlayerState) -> RuleResult<i64> {
    let current = match crate::ext::ext_get_i64(state, EVENT_SEQ) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, EVENT_SEQ, current + 1)?;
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

pub(crate) fn reserve_opening_events(state: &mut PlayerState, count: i64) -> RuleResult {
    let allocated = crate::ext::ext_get_i64(state, EVENT_SEQ).unwrap_or_default();
    if count > allocated {
        crate::ext::ext_set_i64(state, EVENT_SEQ, count)?;
    }
    Ok(())
}

pub(crate) fn seed(root: i64, theme: &str, key: &str) -> u64 {
    dtnext_rules_core::random::fnv1a(&[&root.to_le_bytes(), theme.as_bytes(), key.as_bytes()])
}

pub(crate) fn mode_id(mode: &str) -> i64 {
    match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "HARD" => 3,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => 0,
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

pub(crate) fn sum_counts(value: &Value) -> i64 {
    value.object_values()
        .filter_map(Value::as_i64)
        .filter(|n| *n > 0)
        .fold(0, i64::saturating_add)
}

pub(crate) fn run_count(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
}

pub(crate) fn run_counts<'a>(
    state: &'a mut PlayerState, branch: &'a str, ids: impl Iterator<Item = &'a str> + 'a,
) -> impl Iterator<Item = i64> + 'a {
    ids.map(move |id| crate::ext::ext_get_i64(state, &["rlv2", "run", branch, id]).unwrap_or(0))
}

pub(crate) fn record_max(state: &mut PlayerState, key: &str, amount: i64) -> RuleResult {
    if amount > run_count(state, key) {
        crate::ext::ext_set_i64(state, &["rlv2", "run", key], amount)?;
    }
    Ok(())
}

pub(crate) fn run_counter_add(state: &mut PlayerState, path: &[&str], delta: i64) {
    let mut full: Vec<&str> = vec!["rlv2", "run"];
    full.extend_from_slice(path);
    let current = crate::ext::ext_get_i64(state, &full).unwrap_or(0);
    let _ = crate::ext::ext_set_i64(state, &full, current.saturating_add(delta));
}
