use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;

/// Closed set of native single-run partitions. Never materialize a second authoritative Run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum RunSection { Game, Player, Map, Troop, Inventory, Module, Buff, Record }
impl RunSection {
    pub(in crate::rlv2) const fn key(self)->&'static str {
        match self { Self::Game=>"game",Self::Player=>"player",Self::Map=>"map",Self::Troop=>"troop",
            Self::Inventory=>"inventory",Self::Module=>"module",Self::Buff=>"buff",Self::Record=>"record" }
    }
}

/// Apply only the fields changed by the caller's domain. A nested reward or
/// movement can already have changed another key in this same public section.
/// Arrays are published ordered values, not positional object patches.
fn reconcile_part(live:&mut Value,before:&Value,after:&Value){
    if before==after{return}
    if live==before{live.clone_from(after);return}
    if let (Some(l),Some(b),Some(a))=(live.as_object_mut(),before.as_object(),after.as_object()){
        for k in b.keys().filter(|k|!a.contains_key(*k)){l.remove(k);}
        for (k,v) in a {match b.get(k){
            Some(old) if old==v=>{},
            Some(old)=>reconcile_part(l.entry(k.clone()).or_insert(Value::Null),old,v),
            None=>{l.insert(k.clone(),v.clone());}
        }}
    }else{live.clone_from(after);}
}


/// Reconcile a pending list only by published event identity, never by slot
/// number. Children queued by a nested grant follow the same next surviving
/// anchor. An event already consumed in the nested action is not resurrected.
fn reconcile_pending(live:&mut Value,before:&Value,after:&Value)->RuleResult{
    use std::collections::{BTreeMap};
    if before==after||live==after{return Ok(())}
    if live==before{live.clone_from(after);return Ok(())}
    let b=before.as_array().or_internal("原待办队列格式错误")?;
    let a=after.as_array().or_internal("待办队列格式错误")?;
    let l=live.as_array().or_internal("当前待办队列格式错误")?;
    fn by_id(rows:&[Value])->RuleResult<BTreeMap<&str,&Value>>{
        let mut index=BTreeMap::new();
        for row in rows{let key=row.field_str("index").filter(|k|!k.is_empty()).or_internal("并行待办变更缺少事件编号")?;
            RuleError::internal_if(index.insert(key,row).is_some(),"待办事件编号重复")?}
        Ok(index)
    }
    let (base,desired,active)=(by_id(b)?,by_id(a)?,by_id(l)?);
    let mut before_anchor=BTreeMap::new();
    let mut children=Vec::new();
    for e in l{let id=e["index"].str_or_empty();
        if desired.contains_key(id){before_anchor.insert(id,std::mem::take(&mut children));}
        else if !base.contains_key(id){children.push(e.clone());}
    }
    let mut merged=Vec::with_capacity(l.len().max(a.len()));
    for posted in a {let id=posted["index"].str_or_empty();
        if let Some(prefix)=before_anchor.remove(id){merged.extend(prefix)}
        match (base.get(id),active.get(id)){
            (Some(original),Some(current))=>{let mut event=(*current).clone();reconcile_part(&mut event,original,posted);merged.push(event);}
            (Some(_),None)=>continue,
            (None,Some(current))=>{
                RuleError::internal_if(*current!=posted,"新发布事件与同号事件冲突")?;merged.push(posted.clone());
            }
            (None,None)=>merged.push(posted.clone()),
        }
    }
    debug_assert!(before_anchor.is_empty());
    merged.extend(children);*live=Value::Array(merged);Ok(())
}

pub(super) trait RunState {
    fn run_part(&mut self, section: RunSection) -> Option<Value>;
    fn save_part(&mut self, section: RunSection, value: impl std::borrow::Borrow<Value>) -> RuleResult;
    fn save_present(&mut self, current: &Value, sections: &[RunSection]) -> RuleResult;
    fn save_changed(&mut self, current: &Value, section: RunSection, before: &Option<Value>) -> RuleResult;
}

impl RunState for PlayerState {
    fn run_part(&mut self, section: RunSection) -> Option<Value> {
        self.get(&["rlv2", "current", section.key()])
    }

    fn save_part(&mut self, section: RunSection, value: impl std::borrow::Borrow<Value>) -> RuleResult {
        self.set_value(&["rlv2", "current", section.key()], value)?;
        Ok(())
    }

    fn save_present(&mut self, current: &Value, sections: &[RunSection]) -> RuleResult {
        for &section in sections {
            if let Some(value) = current.get(section.key()) {
                self.save_part(section, value)?;
            }
        }
        Ok(())
    }

    fn save_changed(&mut self, current: &Value, section: RunSection, before: &Option<Value>) -> RuleResult {
        let Some(after)=current.get(section.key()) else{return Ok(())};
        if Some(after)==before.as_ref(){return Ok(())}
        let mut live=self.run_part(section).unwrap_or(Value::Null);
        let original=before.as_ref().unwrap_or(&Value::Null);
        let mut merged=None;
        if section==RunSection::Player && live!=*original && original.get("pending")!=after.get("pending"){
            if let (Some(b),Some(a),Some(q))=(original.get("pending"),after.get("pending"),live.get("pending")){
                let mut active=q.clone(); reconcile_pending(&mut active,b,a)?; merged=Some(active);
            }
        }
        reconcile_part(&mut live,original,after);
        if let Some(q)=merged{live["pending"]=q;}
        self.save_part(section,live)
    }
}


/// Wide actions such as paying and claiming a cross-domain reward may need a
/// public working view. The baseline is a COW reader, not another writer. Only
/// changed domain fields are reconciled; independently committed nested facts,
/// newly-issued children and opaque protocol fields remain on the candidate.
pub(in crate::rlv2) struct RunFrame { base:PlayerState, pub(in crate::rlv2) current:Value }
impl RunFrame {
    pub(in crate::rlv2) fn from_working(state:&PlayerState,current:Value)->Self{Self{base:state.fork(),current}}
    pub(in crate::rlv2) fn open(state:&mut PlayerState)->RuleResult<Self>{
        let current=require_current(state)?;Ok(Self::from_working(state,current))
    }
    pub(in crate::rlv2) fn commit(mut self,state:&mut PlayerState)->RuleResult{
        for section in [RunSection::Game,RunSection::Player,RunSection::Map,RunSection::Troop,RunSection::Inventory,
            RunSection::Module,RunSection::Buff,RunSection::Record] {
            if self.current.get(section.key()).is_none(){continue}
            let before=self.base.run_part(section);
            state.save_changed(&self.current,section,&before)?;
        }
        Ok(())
    }
}
/// Local native object keys remain opaque (old saves do not have to use a
/// numeric spelling). These types prevent using a ticket as an operator or a
/// map position as a relic slot. ObjectRow borrows only for the lookup.
pub(in crate::rlv2) struct TicketId<'a>(pub(in crate::rlv2) &'a str);
pub(in crate::rlv2) struct MemberId<'a>(pub(in crate::rlv2) &'a str);
pub(in crate::rlv2) struct RelicSlot<'a>(pub(in crate::rlv2) &'a str);
#[derive(Clone,Copy,PartialEq,Eq)]
pub(in crate::rlv2) struct ZoneId(pub(in crate::rlv2) i64);
impl ZoneId {
    pub(in crate::rlv2) fn current(s:&mut PlayerState)->Option<Self>{s.get_i64(&["rlv2","current","player","cursor","zone"]).map(Self)}
    pub(in crate::rlv2) fn definition(self,s:&mut PlayerState)->Option<String>{s.get_str(&["rlv2","current","map","zones",&self.0.to_string(),"id"])}
}
pub(in crate::rlv2) struct MapNode<'a>{pub(in crate::rlv2) zone:ZoneId,pub(in crate::rlv2) node:&'a str}
impl TicketId<'_>{
    pub(in crate::rlv2) fn definition(self,s:&mut PlayerState)->Option<String>{
        s.object_row(&["rlv2","current","inventory","recruit",self.0])?.get_str("id").map(|v|v.into_owned())
    }
}
impl MemberId<'_>{
    pub(in crate::rlv2) fn read<'s>(self,s:&'s mut PlayerState)->Option<dtnext_state::ObjectRow<'s>>{
        s.object_row(&["rlv2","current","troop","chars",self.0])
    }
}
impl RelicSlot<'_>{
    pub(in crate::rlv2) fn mark_used(self,s:&mut PlayerState)->RuleResult{
        // A previously consumed/removed source cannot create an empty instance again.
        let valid=s.object_row(&["rlv2","current","inventory","relic",self.0]).is_some_and(|r|r.get_str("id").is_some());
        RuleError::reject_if(!valid,"藏品实例已不存在")?;
        s.set_value(&["rlv2","current","inventory","relic",self.0,"used"],json!(true))?;
        Ok(())
    }
}
impl MapNode<'_>{
    pub(in crate::rlv2) fn read<'s>(self,s:&'s mut PlayerState)->Option<dtnext_state::ObjectRow<'s>>{
        s.object_row(&["rlv2","current","map","zones",&self.zone.0.to_string(),"nodes",self.node])
    }
}

pub(super) fn refresh_missions(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Some(refresh) = current_theme(state)
        .as_deref().and_then(super::runtime::profile::Topic::parse)
        .and_then(|topic| topic.profile().refresh_mission)
    {
        refresh(state, pkg)?;
    }
    Ok(())
}

pub(super) fn resolve_event<T>(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
) -> RuleResult<T> {
    super::runtime::ActionContext::new(state, pkg, now).resolve_scene(apply)
}

/// The e79 handbook supplies race labels but omits its EnemyTags vector.
/// Use the original combat definition's defined tag value. The accepted
/// report identifies the enemy, not its level, so disagreeing authored
/// values must not be attributed to the wrong variant.
pub(super) fn native_enemy_races<'p>(pkg: &'p Package, id: &str) -> Option<std::collections::BTreeSet<&'p str>> {
    let levels = pkg.record_list("enemy_database", "Enemies", id)?;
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
    let stage = pkg.rogue_root()
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"));
    stage.is_some_and(|stage| dtnext_rules_core::activity::stage_cleared(state, stage)) && pkg.rogue_topic(theme)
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

pub(super) fn cleared_normal_ending(state: &mut PlayerState, theme: &str, ending: &str) -> bool {
    if state
        .get_i64_or_zero(&[
            "rlv2",
            "outer",
            theme,
            "record",
            "endingCnt",
            "NORMAL",
            ending,
        ])
        > 0
    {
        return true;
    }
    state
        .get(&["rlv2", "outer", theme, "record", "bandCnt"])
        .and_then(|rows| {
            rows.as_object().map(|bands| {
                bands
                    .values()
                    .any(|band| band[ending].i64_or_zero() > 0)
            })
        })
        .unwrap_or(false)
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

pub(super) fn record_band(outer: &mut Value, band: &str, ending: &str, grade: i64, initial: i64) {
    increment(&mut outer["record"]["bandCnt"][band][ending], 1);
    let best = &mut outer["record"]["bandGrade"][band][ending];
    *best = json!(best.as_i64().unwrap_or(initial).max(grade));
}

pub(super) fn record_history(
    outer: &mut Value, detail: &Record<'_>, theme: &str,
    brief: &Value, success: bool, now: i64,
) {
    let Some(constants) = detail.table("DetailConst") else { return };
    let count = constants.i64("HistoricalRecordsCount");
    let start = constants.i64("HistoricalRecordsStartTime");
    let mode = brief["mode"].as_str().unwrap_or("NORMAL");
    if constants.i64("HistoricalRecordsMode").is_some_and(|expected| expected != mode_id(mode)) {
        return;
    }
    let limit = match (count, start) {
        (Some(n), Some(ts)) if ts > 0 && now >= ts => usize::try_from(n).ok(),
        _ => None,
    };
    let Some(limit) = limit.filter(|&n| n > 0) else { return };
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

/// Match the authored prerequisite, not the visual order of its entries.
pub(super) fn challenge_requirement_met(
    detail: &Record<'_>, row: &Record<'_>, cleared: impl Fn(&str) -> bool,
) -> bool {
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

pub(super) fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

pub(super) fn require_theme(state: &mut PlayerState) -> RuleResult<String> {
    current_theme(state).ok_or_else(no_run)
}

fn require_theme_settlement_policy(
    state: &mut PlayerState, pkg: &Package, theme: &str,
) -> RuleResult {
    if let Some(topic) = super::runtime::profile::Topic::parse(theme) {
        let mode = state.get_str(&["rlv2", "current", "game", "mode"]);
        topic.profile().opening.require_policy(pkg, mode.as_deref())?;
    }
    Ok(())
}

pub(super) fn require_current_settlement_policy(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Some(theme) = current_theme(state) {
        require_theme_settlement_policy(state, pkg, &theme)?;
    }
    Ok(())
}

pub(super) fn require_playable_theme(state: &mut PlayerState, pkg: &Package) -> RuleResult<String> {
    let theme = require_theme(state)?;
    require_theme_settlement_policy(state, pkg, &theme)?;
    Ok(theme)
}

pub(super) fn theme_detail<'a>(pkg: &'a Package, theme: &str) -> RuleResult<Record<'a>> {
    pkg.rogue_detail(theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))
}

pub(super) fn require_current(state: &mut PlayerState) -> RuleResult<Value> {
    state.get(&["rlv2", "current"]).ok_or_else(no_run)
}

pub(super) fn require_player(state: &mut PlayerState) -> RuleResult<Value> {
    state.run_part(RunSection::Player).ok_or_else(no_run)
}

pub(super) fn player_from_current(current: &Value) -> RuleResult<Value> {
    current.get("player").cloned().ok_or_else(no_run)
}

// 无对局的存档仍可含默认 player。仅在入口要求非空闲时校验，保留各阶段自己的状态错误。
pub(super) fn ensure_active(player: &Value) -> RuleResult {
    if super::runtime::pending::PlayerPhase::from_player(player) == super::runtime::pending::PlayerPhase::Inactive {
        Err(no_run())
    } else {
        Ok(())
    }
}

pub(super) fn pending_slice(player: &Value) -> &[Value] {
    super::runtime::pending::PendingQueue::view(player)
}

pub(super) fn pending_event(event_type: EventKind, index: i64, content: Value) -> Value {
    json!({
        "index": super::runtime::pending::EventId::sequence(index).as_str(),
        "type": event_type.key(),
        "content": content,
    })
}

pub(super) fn sacrifice_rarity(detail: &Record<'_>, id: &str, kind: i64) -> Option<i64> {
    let item = detail.dict_record("Items", id)?;
    if item.i64("Type") != Some(kind) || item.bool("CanSacrifice") != Some(true) {
        return None;
    }
    item.i64("Rarity").filter(|rarity| (2..=4).contains(rarity))
}

pub(super) fn sacrifice_event(state: &mut PlayerState, totem: bool, choice: Option<&str>) -> RuleResult<Value> {
    let seq = next_event_index(state)?;
    let mut content = json!({"sacrifice":{"type":i64::from(totem),"priceId":"","cost":0}});
    if let Some(choice) = choice {
        content["sacrifice"]["_choiceId"] = json!(choice);
    }
    Ok(pending_event(EventKind::Sacrifice, seq, content))
}

pub(super) fn exchange_result(
    state: &mut PlayerState, scene: &str, choice: &str, ids: impl IntoIterator<Item = String>,
) -> RuleResult<Value> {
    let rewards: Vec<_> = ids.into_iter().map(|id| json!({"id":id,"type":"ITEM","count":1})).collect();
    let seq = next_event_index(state)?;
    Ok(pending_event(EventKind::Scene, seq, json!({"scene":{
        "id":scene, "choices":{(choice):1},
        "choiceAdditional":{(choice):{"rewards":rewards}}, "independent":false,
    }})))
}

pub(super) fn next_event_index(state: &mut PlayerState) -> RuleResult<i64> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current.checked_add(1).or_internal("事件编号已用尽")?)?;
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
    max.checked_add(1)
}

pub(super) fn set_event_seq(state: &mut PlayerState, value: i64) -> RuleResult {
    let high_water = crate::ext::ext_get_i64(state, &["rlv2","eventSeq"]).unwrap_or(0);
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], high_water.max(value))?;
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
