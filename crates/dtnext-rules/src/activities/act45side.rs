//! 无忧梦呓的演出大厅和活动关卡。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::battle::{
    self, StandardBattleStage, COMPLETE_STATE, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER,
};
use crate::grant::{grant_rewards, RewardBundle};
use crate::item::{GrantedItem, ITEM_TYPE_ENUM};
use crate::RuleError;

pub(crate) const ID: &str = "act45side";
pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const SHOP_ID: &str = "shop_act45side";
pub(crate) const COIN: &str = "act45side_token_puzzlepieces";
const TYPE: &str = "TYPE_ACT45SIDE";
const ACTIVITY_TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";
const COIN_PATH: [&str; 4] = ["activity", TYPE, ID, "coin"];
const SHOP_COIN_PATH: [&str; 3] = ["tshop", SHOP_ID, "coin"];
const PLATFORM_PATH: [&str; 4] = ["activity", TYPE, ID, "platformUnlock"];
const LOCKED: i64 = 0;
const UNLOCK: i64 = 1;
const ACCEPTED: i64 = 2;

#[derive(Clone, Copy, Debug)]
pub enum Action {
    ConfirmChar,
    ConfirmMail,
}

fn detail(package: &Package) -> Option<Record<'_>> {
    let activity = package
        .root_record(ACTIVITY_TABLE, ROOT)?
        .table("Activity")?;
    let rows = activity.list("TypeAct45SideData")?;
    (0..rows.len())
        .filter_map(|index| rows.table(index))
        .find(|row| row.str("Key") == Some(ID))?
        .table("Value")
}

fn ordered_rows(list: List<'_>) -> Option<Vec<Record<'_>>> {
    let mut rows = (0..list.len())
        .map(|index| list.table(index)?.table("Value"))
        .collect::<Option<Vec<_>>>()?;
    rows.sort_by_key(|row| row.i64("SortId").unwrap_or_default());
    Some(rows)
}

pub fn active(package: &Package, now: i64, reward_period: bool) -> bool {
    package
        .record(ACTIVITY_TABLE, "BasicInfo", ID)
        .is_some_and(|row| {
            let end_key = if reward_period {
                "RewardEndTime"
            } else {
                "EndTime"
            };
            matches!((row.i64("StartTime"), row.i64(end_key)), (Some(start), Some(end))
            if start > 0 && (start..=end).contains(&now))
        })
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act45side_")
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    active(package, now, false)
        && package
            .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage)
            .is_some_and(|row| {
                matches!((row.i64("StartTs"), row.i64("EndTs")), (Some(start), Some(end))
                if (start..=end).contains(&now))
            })
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
        >= 2
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

pub(crate) fn favor_bonus(package: &Package, now: i64, char_id: &str) -> bool {
    if !active(package, now, false) {
        return false;
    }
    let Some(chars) = detail(package).and_then(|row| row.list("CharData")) else {
        return false;
    };
    (0..chars.len()).any(|index| {
        chars
            .table(index)
            .is_some_and(|row| row.str("Key") == Some(char_id))
    })
}

fn write_currency(state: &mut PlayerState, balance: i64) -> Result<(), RuleError> {
    if !state.contains(&["tshop", SHOP_ID]) {
        state.set_value(&["tshop", SHOP_ID, "info"], json!([]))?;
        state.set_value(&["tshop", SHOP_ID, "progressInfo"], json!({}))?;
    }
    state.set_i64(&SHOP_COIN_PATH, balance)?;
    state.set_i64(&COIN_PATH, balance)?;
    Ok(())
}

fn balance(state: &mut PlayerState) -> Result<i64, RuleError> {
    match (state.get_i64(&COIN_PATH), state.get_i64(&SHOP_COIN_PATH)) {
        (Some(activity), Some(shop)) if activity != shop => {
            Err(RuleError::internal("无忧梦呓活动与商店余额不一致"))
        }
        (activity, shop) => Ok(activity.or(shop).unwrap_or_default()),
    }
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN {
        return Ok(false);
    }
    let balance = balance(state)?.saturating_add(reward.count);
    write_currency(state, balance)?;
    Ok(true)
}

fn seed_stages(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for stage_id in ["act45side_st01", "act45side_ex01"] {
        let path = ["dungeon", "stages", stage_id];
        if !state.contains(&path)
            && stage_open(package, stage_id, now)
            && battle::resolve_stage(package, stage_id).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(stage_id))?;
        }
    }
    Ok(())
}

fn advance_entry(
    state: &mut PlayerState,
    kind: &str,
    id: &str,
    unlocked: bool,
) -> Result<bool, RuleError> {
    let path = ["activity", TYPE, ID, kind, id];
    let previous = state.get_i64(&path);
    let new = if unlocked { UNLOCK } else { LOCKED }.max(previous.unwrap_or(LOCKED));
    if previous != Some(new) {
        state.set_i64(&path, new)?;
    }
    Ok(previous.unwrap_or(LOCKED) < UNLOCK && new == UNLOCK)
}

fn refresh_hall(
    state: &mut PlayerState,
    data: Record<'_>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let invalid = || RuleError::internal("无忧梦呓演出大厅内容缺失");
    let entry_stage = data
        .table("ConstData")
        .and_then(|row| row.str("EntryStageId"))
        .ok_or_else(invalid)?;
    let characters = data
        .list("CharData")
        .and_then(ordered_rows)
        .ok_or_else(invalid)?;
    let letters = data
        .list("MailData")
        .and_then(ordered_rows)
        .ok_or_else(invalid)?;
    let was_open = state.get(&PLATFORM_PATH);
    let opened = passed(state, entry_stage);
    let is_open = opened || was_open == Some(Value::Bool(true));
    if was_open != Some(json!(is_open)) {
        state.set_value(&PLATFORM_PATH, json!(is_open))?;
    }
    let mut unlocked_chars = Vec::new();
    for row in characters {
        let id = row.str("CharId").ok_or_else(invalid)?;
        let unlock_stage = row.str("UnlockStageId").ok_or_else(invalid)?;
        let cleared = is_open && passed(state, unlock_stage);
        if advance_entry(state, "charState", id, cleared)? {
            unlocked_chars.push(id);
        }
    }
    for row in letters {
        let id = row.str("MailId").ok_or_else(invalid)?;
        let send_time = row.i64("SendTime").ok_or_else(invalid)?;
        advance_entry(state, "mailState", id, now >= send_time)?;
    }
    let mut push = Vec::new();
    if opened && was_open != Some(Value::Bool(true)) {
        push.push(json!({"path": "act45sideUnlockPlatform", "payload": {"actId": ID}}));
    }
    if !unlocked_chars.is_empty() {
        push.push(json!({"path": "act45sideUnlockChar", "payload": {"actId": ID, "charList": unlocked_chars}}));
    }
    Ok(push)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    if !active(package, now, true) || !entered(state) {
        return Ok(Vec::new());
    }
    let Some(data) = detail(package) else {
        return Ok(Vec::new());
    };
    let balance = balance(state)?;
    write_currency(state, balance)?;
    if !state.contains(&["activity", TYPE, ID, "favorList"]) {
        let favor = data
            .list("CharData")
            .and_then(ordered_rows)
            .ok_or_else(|| RuleError::internal("无忧梦呓信赖干员内容缺失"))?;
        let favor: Vec<_> = favor
            .into_iter()
            .filter_map(|row| row.str("CharId"))
            .collect();
        state.set_value(&["activity", TYPE, ID, "favorList"], json!(favor))?;
    }
    if !active(package, now, false) {
        return Ok(Vec::new());
    }
    seed_stages(state, package, now)?;
    refresh_hall(state, data, now)
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    action: Action,
) -> Result<Vec<GrantedItem>, RuleError> {
    if id != ID || !active(package, now, false) || !entered(state) {
        return Err(RuleError::bad_request("无忧梦呓演出大厅当前未开放"));
    }
    let invalid = || RuleError::internal("无忧梦呓演出大厅内容缺失");
    let data = detail(package).ok_or_else(invalid)?;
    refresh_hall(state, data, now)?;
    if state.get(&PLATFORM_PATH) != Some(Value::Bool(true)) {
        return Err(RuleError::bad_request("演出大厅需通关 SS-1"));
    }
    let (field, key, kind) = match action {
        Action::ConfirmChar => ("CharData", "CharId", "charState"),
        Action::ConfirmMail => ("MailData", "MailId", "mailState"),
    };
    let rows = data
        .list(field)
        .and_then(ordered_rows)
        .ok_or_else(invalid)?;
    let mut confirmed = Vec::new();
    let mut rewards = Vec::new();
    for row in rows {
        let id = row.str(key).ok_or_else(invalid)?;
        if state.get_i64(&["activity", TYPE, ID, kind, id]) != Some(UNLOCK) {
            continue;
        }
        if matches!(action, Action::ConfirmMail) {
            let items = row.list("Rewards").ok_or_else(invalid)?;
            for index in 0..items.len() {
                let item = items.table(index).ok_or_else(invalid)?;
                let id = item.str("Id").ok_or_else(invalid)?;
                let count = item
                    .i64("Count")
                    .filter(|count| *count > 0)
                    .ok_or_else(invalid)?;
                let item_type = item
                    .i64("Type")
                    .and_then(|ty| package.enum_name(ITEM_TYPE_ENUM, ty))
                    .ok_or_else(invalid)?;
                rewards.push(RewardBundle::new(id, count, item_type));
            }
        }
        confirmed.push(id);
    }
    let rewards = grant_rewards(state, Some(package), now, &rewards)?;
    for id in confirmed {
        state.set_i64(&["activity", TYPE, ID, kind, id], ACCEPTED)?;
    }
    Ok(rewards)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    regular: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act45side_") else {
        return;
    };
    first.retain(|reward| reward.id != COIN);
    regular.retain(|reward| reward.id != COIN);
    if !stage_open(package, &stage.stage_id, started_at) {
        return;
    }
    let first_count = match suffix {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" | "ex05" | "ex06" => 60,
        "06" | "07" | "08" | "ex07" | "ex08" => 80,
        _ => return,
    };
    if rank == COMPLETE_STATE {
        first.push(RewardBundle::new(COIN, first_count, "ACTIVITY_ITEM"));
    }
    if suffix.len() == 2 && rank >= 2 {
        let count = if rank == COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        regular.push(RewardBundle::new(COIN, count, "ACTIVITY_ITEM"));
    }
}
