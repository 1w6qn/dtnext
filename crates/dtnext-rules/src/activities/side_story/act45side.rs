use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use crate::activities::shared::window::ActivityPeriod;
use crate::activities::shared::sidestory::{self, stage_cleared as passed};
use crate::PlayerEdit;

pub(crate) const ID: &str = "act45side";
pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const SHOP_ID: &str = "shop_act45side";
pub(crate) const COIN: &str = "act45side_token_puzzlepieces";
const TYPE: &str = "TYPE_ACT45SIDE";
const COIN_PATH: [&str; 4] = ["activity", TYPE, ID, "coin"];
const SHOP_COIN_PATH: [&str; 3] = ["tshop", SHOP_ID, "coin"];
const PLATFORM_PATH: [&str; 4] = ["activity", TYPE, ID, "platformUnlock"];
const LOCKED: i64 = 0;
const UNLOCK: i64 = 1;
const ACCEPTED: i64 = 2;

pub struct ConfirmChar {
    pub activity_id: String,
}

pub struct ConfirmMail {
    pub activity_id: String,
}

pub struct MailRewards {
    pub rewards: Vec<GrantedItem>,
}

#[derive(Clone, Copy)]
enum Action {
    ConfirmChar,
    ConfirmMail,
}

fn detail(package: &Package) -> Option<Record<'_>> {
    crate::activities::shared::tables::first_detail(package, "TypeAct45SideData", ID)
}

fn ordered_rows(list: List<'_>) -> Option<Vec<Record<'_>>> {
    let mut rows = (0..list.len())
        .map(|index| {
            let row = list.table(index)?.table("Value")?;
            Some((row.i64("SortId")?, row))
        })
        .collect::<Option<Vec<_>>>()?;
    rows.sort_by_key(|(order, _)| *order);
    Some(rows.into_iter().map(|(_, row)| row).collect())
}

pub fn active(package: &Package, now: i64, reward_period: bool) -> bool {
    ActivityPeriod::from_rewards(reward_period).is_open_with_positive_start(package, ID, now)
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act45side_")
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    active(package, now, false) && sidestory::stage_valid(package, stage, now)
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

pub(crate) fn favor_bonus(package: &Package, now: i64, char_id: &str) -> bool {
    if !active(package, now, false) {
        return false;
    }
    let chars = some_or!(detail(package).and_then(|row| row.list("CharData")), return false);
    (0..chars.len()).any(|index| {
        chars
            .table(index)
            .is_some_and(|row| row.str("Key") == Some(char_id))
    })
}

fn write_currency(state: &mut PlayerState, balance: i64) -> RuleResult {
    if !state.contains(&["tshop", SHOP_ID]) {
        state.set_value(&["tshop", SHOP_ID, "info"], json!([]))?;
        state.set_value(&["tshop", SHOP_ID, "progressInfo"], json!({}))?;
    }
    state.set_i64(&SHOP_COIN_PATH, balance)?;
    state.set_i64(&COIN_PATH, balance)?;
    Ok(())
}

fn balance(state: &mut PlayerState) -> RuleResult<i64> {
    match (state.get_i64(&COIN_PATH), state.get_i64(&SHOP_COIN_PATH)) {
        (Some(activity), Some(shop)) if activity != shop => {
            Err(RuleError::internal("无忧梦呓活动与商店余额不一致"))
        }
        (activity, shop) => Ok(activity.or(shop).unwrap_or_default()),
    }
}

pub(crate) fn grant_currency(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    if reward.id != COIN {
        return Ok(false);
    }
    let balance = balance(state)?.saturating_add(reward.count);
    write_currency(state, balance)?;
    Ok(true)
}

fn seed_stages(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    sidestory::seed_static_entries(
        state, package, now, ["act45side_st01", "act45side_ex01"], stage_open,
    )
}

fn advance_entry(state: &mut PlayerState, kind: &str, id: &str, unlocked: bool) -> RuleResult<bool> {
    let path = ["activity", TYPE, ID, kind, id];
    let previous = state.get_i64(&path);
    let new = if unlocked { UNLOCK } else { LOCKED }.max(previous.unwrap_or(LOCKED));
    if previous != Some(new) {
        state.set_i64(&path, new)?;
    }
    Ok(previous.unwrap_or(LOCKED) < UNLOCK && new == UNLOCK)
}

fn refresh_hall(state: &mut PlayerState, data: Record<'_>, now: i64) -> RuleResult<Vec<Value>> {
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Vec<Value>> {
    if !active(package, now, true) || !entered(state) {
        return Ok(Vec::new());
    }
    let data = some_or!(detail(package), return Ok(Vec::new()));
    let balance = balance(state)?;
    write_currency(state, balance)?;
    if !state.contains(&["activity", TYPE, ID, "favorList"]) {
        let favor = data.list("CharData").and_then(ordered_rows).or_internal("无忧梦呓信赖干员内容缺失")?;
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

pub fn refresh_for_sync(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let initialized = state.contains(&PLATFORM_PATH);
    let messages = refresh(state, package, now)?;
    if initialized {
        crate::system_push::enqueue_messages(state, messages)?;
    }
    Ok(())
}

pub fn confirm_char(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ConfirmChar,
) -> RuleResult {
    confirm(player.state, package, now, &command.activity_id, Action::ConfirmChar)?;
    Ok(())
}

pub fn confirm_mail(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ConfirmMail,
) -> RuleResult<MailRewards> {
    let rewards = confirm(player.state, package, now, &command.activity_id, Action::ConfirmMail)?;
    Ok(MailRewards { rewards })
}

fn confirm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action,
) -> RuleResult<Vec<GrantedItem>> {
    RuleError::reject_if(activity_id != ID || !active(package, now, false) || !entered(state), "无忧梦呓演出大厅当前未开放")?;
    let invalid = || RuleError::internal("无忧梦呓演出大厅内容缺失");
    let data = detail(package).ok_or_else(invalid)?;
    let initialized = state.contains(&PLATFORM_PATH);
    let messages = refresh_hall(state, data, now)?;
    RuleError::reject_if(state.get(&PLATFORM_PATH) != Some(Value::Bool(true)), "演出大厅需通关 SS-1")?;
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
    let rewards = crate::grant_rewards(state, Some(package), now, &rewards)?;
    for id in confirmed {
        state.set_i64(&["activity", TYPE, ID, kind, id], ACCEPTED)?;
    }
    if initialized {
        crate::system_push::enqueue_messages(state, messages)?;
    }
    Ok(rewards)
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.single_edition_currency(round, "act45side_", COIN, stage_open);
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act45side::{active, entered, stage_belongs, ID};

    pub fn refresh_act45side_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        if !active(pkg, now, true) || !entered(state) {
            return Ok(());
        }
        for meta in &unlocked_missions(state, pkg, ID) {
            update(state, pkg, meta)?;
        }
        Ok(())
    }

    pub(crate) fn record_act45side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
    ) -> RuleResult {
        if matches!(rank, 2 | 3) && stage_belongs(stage) && active(pkg, started_at, false) {
            refresh_act45side_missions(state, pkg, started_at)?;
        }
        Ok(())
    }

    pub(crate) fn update(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let target = target_of(meta);
        if target <= 0 {
            return Ok(false);
        }
        let value = match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") => stage_progress(state, meta),
            // 活动只有一期，任务关卡清单中的成功场次可从关卡存档重建。
            ("CompleteStageAct", "0") => stage_completions(state, meta),
            _ => return Ok(false),
        };
        let saved = saved_value(state, meta);
        write_node(state, meta, MISSION_STATE_ACTIVE, target, value.max(saved))
    }

    pub(crate) fn claim_open(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> bool {
        active(pkg, now, true) && entered(state)
    }
}
