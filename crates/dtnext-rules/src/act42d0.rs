use std::collections::BTreeSet;

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::{merge_activity_battle_stats, report_fields};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{RewardBundle, grant_rewards_with_chars};
use crate::tower::{decrypt_battle_data, login_time_of};

mod challenge;
mod normal;

const TABLE: &str = "activity_table";
const TYPE: &str = "TYPE_ACT42D0";
const EXT: &str = "act42d0";
pub const MAIN_ENTRY: &str = "main_03-08";

#[derive(Clone, Copy)]
struct Activity<'a> {
    id: &'a str,
    detail: Record<'a>,
    start: i64,
    end: i64,
    reward_end: i64,
}

fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn activities(package: &Package) -> impl Iterator<Item = Activity<'_>> {
    let details = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("TypeAct42D0Data"));
    rows(details).filter_map(|row| {
        let id = row.str("Key")?;
        let basic = package.record(TABLE, "BasicInfo", id)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        (basic
            .i64("Type")
            .and_then(|ty| package.enum_name("enum__Torappu_ActivityType", ty))
            == Some(TYPE)
            && start > 0
            && start <= end
            && end <= reward_end)
            .then_some(Activity {
                id,
                detail: row.table("Value")?,
                start,
                end,
                reward_end,
            })
    })
}

impl<'a> Activity<'a> {
    fn entries(self, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> + use<'a> {
        rows(self.detail.list(field)).filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
    }

    fn entry(self, field: &str, key: &str) -> Option<Record<'a>> {
        self.entries(field)
            .find_map(|(id, row)| (key == id).then_some(row))
    }

    fn milestones(self) -> impl Iterator<Item = Record<'a>> + use<'a> {
        rows(self.detail.list("MilestoneData"))
    }

    fn path(self) -> [&'a str; 3] {
        ["activity", TYPE, self.id]
    }
}

pub(crate) fn stage_belongs(package: &Package, stage_id: &str) -> bool {
    let Some((activity_id, _)) = stage_id.split_once('_') else {
        return false;
    };
    activity_id.starts_with("act")
        && package
            .record(TABLE, "BasicInfo", activity_id)
            .and_then(|row| package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?))
            == Some(TYPE)
}

fn unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

fn initialize(state: &mut PlayerState, activity: Activity<'_>, now: i64) -> Result<(), RuleError> {
    let defaults = [
        ("milestone", json!(0)),
        ("areas", json!({})),
        ("spStages", json!({})),
        ("milestoneRecv", json!([])),
        ("theHardestStage", json!("")),
    ];
    if !state
        .get(&activity.path())
        .is_some_and(|value| value.is_object())
    {
        state.set_value(
            &activity.path(),
            Value::Object(
                defaults
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect(),
            ),
        )?;
    } else {
        for (field, value) in defaults {
            let path = ["activity", TYPE, activity.id, field];
            if !state.contains(&path) {
                state.set_value(&path, value)?;
            }
        }
    }
    if let Some((first, _)) = normal::areas(activity).first() {
        normal::open_area(state, activity, first)?;
    }
    challenge::refresh(state, activity, now)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if unlocked(state) {
        for activity in activities(package).filter(|a| (a.start..=a.reward_end).contains(&now)) {
            initialize(state, activity, now)?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Battle {
    id: String,
    stage_id: String,
    challenge: bool,
    started_at: i64,
    login_time: i64,
    buffs: Vec<String>,
    rating: i64,
    has_assist: bool,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    battle: Battle,
    outcome: Finish,
}

pub struct Start<'a> {
    pub activity_id: &'a str,
    pub battle_id: &'a str,
    pub stage_id: &'a str,
    pub challenge: bool,
    pub buffs: &'a [String],
    pub squad: &'a Value,
    pub assist_friend: &'a Value,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Finish {
    pub stage_id: String,
    pub rating: i64,
    pub progress: i64,
    pub is_new: bool,
    pub milestone_got: i64,
    pub milestone_after: i64,
    pub buffs: Vec<String>,
    pub finish_ts: i64,
    pub push: Vec<Value>,
}

pub struct Claim {
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

fn validate_squad(
    state: &mut PlayerState,
    package: &Package,
    squad: &Value,
    assist: Option<&str>,
) -> Result<(), RuleError> {
    let mut chars = BTreeSet::new();
    chars.extend(assist.map(str::to_owned));
    for slot in crate::quest::parse_slots(&squad["slots"])?
        .into_iter()
        .flatten()
    {
        let inst = slot.char_inst_id.to_string();
        let char_id = state
            .get_str(&["troop", "chars", &inst, "charId"])
            .filter(|id| slot.char_inst_id > 0 && !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("纷争演绎编队包含未拥有的干员"))?;
        if !chars.insert(char_id) {
            return Err(RuleError::bad_request("纷争演绎编队包含重复干员"));
        }
        if let Some(tmpl) = slot.current_tmpl {
            if !state.contains(&["troop", "chars", &inst, "tmpl", &tmpl])
                || !crate::char_ops::template_unlocked(state, package, &tmpl)
            {
                return Err(RuleError::bad_request("纷争演绎编队干员形态未解锁"));
            }
        }
    }
    if chars.is_empty() {
        return Err(RuleError::bad_request("纷争演绎编队为空"));
    }
    Ok(())
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: Start<'_>,
) -> Result<bool, RuleError> {
    let Some(activity) = activities(package)
        .find(|a| a.id == request.activity_id && (a.start..=a.end).contains(&now))
        .filter(|_| unlocked(state))
    else {
        return Ok(false);
    };
    let rating = if request.challenge {
        if challenge::open_stage(activity, request.stage_id, now).is_none() {
            return Ok(false);
        }
        0
    } else {
        let Some(rating) =
            normal::start_rating(state, activity, request.stage_id, request.buffs, now)?
        else {
            return Ok(false);
        };
        rating
    };
    let assist = request.assist_friend.get("charId").and_then(Value::as_str);
    validate_squad(state, package, request.squad, assist)?;
    initialize(state, activity, now)?;
    let battle = Battle {
        id: request.battle_id.to_owned(),
        stage_id: request.stage_id.to_owned(),
        challenge: request.challenge,
        started_at: now,
        login_time: login_time_of(state),
        buffs: request.buffs.to_vec(),
        rating,
        has_assist: assist.is_some(),
    };
    ext_set(state, &[EXT, activity.id, "pending"], encode(&battle)?)?;
    Ok(true)
}

fn encode(value: &impl Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn battle_report(battle: &Battle, challenge: bool, data: &str) -> Option<Value> {
    if battle.challenge != challenge {
        return None;
    }
    let report = decrypt_battle_data(data, battle.login_time).ok()?;
    let (id, rank, _) = report_fields(&report);
    (id == battle.id
        && (1..=3).contains(&rank)
        && report
            .get("stageId")
            .and_then(Value::as_str)
            .is_none_or(|id| id == battle.stage_id))
    .then_some(report)
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    challenge: bool,
    data: &str,
    battle_data: &Value,
) -> Result<Finish, RuleError> {
    let activity = activities(package)
        .find(|a| a.id == activity_id)
        .ok_or_else(|| RuleError::bad_request("纷争演绎活动不存在"))?;
    let pending = [EXT, activity.id, "pending"];
    let receipt = [
        EXT,
        activity.id,
        if challenge {
            "challengeReceipt"
        } else {
            "battleReceipt"
        },
    ];
    let Some((battle, mut report)) = ext_get(state, &pending)
        .and_then(|value| serde_json::from_value::<Battle>(value).ok())
        .and_then(|battle| battle_report(&battle, challenge, data).map(|report| (battle, report)))
    else {
        return ext_get(state, &receipt)
            .and_then(|value| serde_json::from_value::<Receipt>(value).ok())
            .filter(|receipt| battle_report(&receipt.battle, challenge, data).is_some())
            .map(|receipt| receipt.outcome)
            .ok_or_else(|| RuleError::bad_request("纷争演绎战报与开战记录不匹配"));
    };
    if !(activity.start..=activity.end).contains(&battle.started_at)
        || !(battle.started_at..=activity.reward_end).contains(&now)
    {
        return Err(RuleError::bad_request("纷争演绎战斗已过期"));
    }
    merge_activity_battle_stats(&mut report, Some(battle_data));
    let (_, rank, kills) = report_fields(&report);
    let mut outcome = Finish {
        stage_id: battle.stage_id.clone(),
        finish_ts: now,
        ..Finish::default()
    };
    let passed = if challenge {
        let Some(passed) = challenge::settle(state, activity, &battle, &report, &mut outcome)?
        else {
            return Err(RuleError::bad_request("创伤干预战报缺少有效波次统计"));
        };
        passed
    } else {
        let passed = rank >= 2;
        normal::settle(state, activity, &battle, passed, &mut outcome)?;
        passed
    };
    let milestone = ["activity", TYPE, activity.id, "milestone"];
    outcome.is_new = outcome.milestone_got > 0;
    outcome.milestone_after = state
        .get_i64(&milestone)
        .unwrap_or(0)
        .saturating_add(outcome.milestone_got);
    if outcome.is_new {
        state.set_i64(&milestone, outcome.milestone_after)?;
    }
    if passed {
        crate::mission::on_battle_finish(
            state,
            package,
            now,
            &crate::mission::BattleMissionCtx {
                stage_id: battle.stage_id.clone(),
                complete_state: rank,
                kills,
                assist_friend: battle.has_assist,
                complete_times: 1,
                ..Default::default()
            },
        )?;
    }
    let completed = challenge::completed_stages(state, activity);
    let medals = crate::medal_progress::settle_act42d0_medals(
        state,
        package,
        now,
        activity.id,
        completed,
        passed && battle.has_assist,
    )?;
    if !medals.is_empty() {
        outcome
            .push
            .push(json!({"path":"medalFinish","payload":{"idList":medals}}));
    }
    let settled = Receipt { battle, outcome };
    ext_set(state, &receipt, encode(&settled)?)?;
    ext_remove(state, &pending)?;
    Ok(settled.outcome)
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestones: &[String],
) -> Result<Claim, RuleError> {
    let activity = activities(package)
        .find(|a| a.id == activity_id && (a.start..=a.reward_end).contains(&now))
        .filter(|_| unlocked(state))
        .ok_or_else(|| RuleError::bad_request("思维下潜未开放"))?;
    let points = state
        .get_i64(&["activity", TYPE, activity.id, "milestone"])
        .unwrap_or(0);
    let got_path = ["activity", TYPE, activity.id, "milestoneRecv"];
    let mut got = state
        .get(&got_path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let requested: BTreeSet<_> = milestones.iter().map(String::as_str).collect();
    let mut selected: Vec<_> = activity
        .milestones()
        .filter_map(|row| Some((row.str("MilestoneId")?, row)))
        .filter(|(id, _)| requested.contains(id))
        .collect();
    if selected.len() != requested.len() {
        return Err(RuleError::bad_request("思维下潜奖励不存在"));
    }
    selected.sort_by_key(|(id, row)| (row.i64("OrderId").unwrap_or(0), *id));
    let mut bundles = Vec::new();
    for (id, row) in selected {
        if got.iter().any(|value| value.as_str() == Some(id)) {
            continue;
        }
        if !row
            .i64("TokenNum")
            .is_some_and(|needed| (1..=points).contains(&needed))
        {
            return Err(RuleError::bad_request("思维下潜奖励尚未达成"));
        }
        let bundle = row
            .table("Item")
            .map(|item| RewardBundle::from_record(package, item))
            .filter(|bundle| !bundle.id.is_empty() && bundle.count > 0)
            .ok_or_else(|| RuleError::internal("思维下潜奖励配置无效"))?;
        bundles.push(bundle);
        got.push(json!(id));
    }
    if bundles.is_empty() {
        return Ok(Claim {
            items: Vec::new(),
            medals: Vec::new(),
        });
    }
    let items = grant_rewards_with_chars(state, package, now, &bundles)?.reward_items;
    state.set_value(&got_path, Value::Array(got))?;
    let medals =
        crate::medal_progress::settle_act42d0_claim_medals(state, package, now, activity_id)?;
    Ok(Claim { items, medals })
}
