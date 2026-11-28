use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{RewardBundle, RuleError};

pub(crate) mod battle;

pub const ID: &str = "act32side";
pub const SHOP: &str = "shop_act32side";
pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const COIN: &str = "act32side_token_stamp";
pub(crate) const TYPE: &str = "TYPE_ACT9D0";
pub(crate) const FAVOR: [&str; 4] = [
    "char_4123_ela",
    "char_4125_rdoc",
    "char_4124_iana",
    "char_4126_fuze",
];
const TABLE: &str = "activity_table";
const DOMAIN: &[&str] = &["templateTrap", "domains", ID];
const SHOP_COIN: &[&str] = &["tshop", SHOP, "coin"];
const ACTIVITY_COIN: &[&str] = &["activity", TYPE, ID, "coin"];
const TRAP_UNLOCK_STAGES: [(&str, &str); 3] = [
    ("32sidetrap_1", "act32side_03"),
    ("32sidetrap_2", "act32side_04"),
    ("32sidetrap_3", "act32side_05"),
];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act32side_")
}

fn in_window(package: &Package, now: i64, end_field: &str) -> bool {
    package.record(TABLE, "BasicInfo", ID).is_some_and(|info| {
        matches!((info.i64("StartTime"), info.i64(end_field)),
            (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
    })
}

pub fn playing(package: &Package, now: i64) -> bool {
    in_window(package, now, "EndTime")
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    in_window(package, now, "RewardEndTime")
}

fn cleared(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub fn unlocked(state: &mut PlayerState) -> bool {
    cleared(state, MAIN_ENTRY)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN {
        return Ok(false);
    }
    credit_currency(
        state,
        reward.count,
        package.is_some_and(|package| playing(package, now)),
    )?;
    Ok(true)
}

pub(crate) fn sync_currency(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    credit_currency(state, 0, playing(package, now))
}

fn credit_currency(state: &mut PlayerState, gain: i64, active: bool) -> Result<(), RuleError> {
    let count = state
        .get_i64(SHOP_COIN)
        .or_else(|| state.get_i64(ACTIVITY_COIN))
        .unwrap_or(0);
    let balance = count
        .checked_add(gain)
        .filter(|&value| count >= 0 && value >= 0)
        .ok_or_else(|| RuleError::internal("艺术馆精品店余额无效"))?;
    if !state.contains(&["tshop", SHOP]) {
        state.set_value(
            &["tshop", SHOP],
            json!({"coin": balance, "info": [], "progressInfo": {}}),
        )?;
    } else if state.get_i64(SHOP_COIN) != Some(balance) {
        state.set_i64(SHOP_COIN, balance)?;
    }
    let favor: &[&str] = if active { &FAVOR } else { &[] };
    if !state.contains(&["activity", TYPE, ID]) {
        state.set_value(
            &["activity", TYPE, ID],
            json!({
                "coin": balance, "favorList": favor, "news": {}, "campaignCnt": 0,
            }),
        )?;
    } else {
        state.set_i64(ACTIVITY_COIN, balance)?;
        state.set_value(&["activity", TYPE, ID, "favorList"], json!(favor))?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if rewarding(package, now) && unlocked(state) {
        sync_currency(state, package, now)?;
        battle::seed_stage_entries(state, package, now)?;
        crate::mission::refresh_act32side_missions(state, package, now)?;
        refresh_traps(state, package, now)?;
    }
    Ok(())
}

fn trap_config(package: &Package) -> Option<Record<'_>> {
    let basic = package.record(TABLE, "BasicInfo", ID)?;
    (basic.str("TrapDomainId") == Some(ID)).then_some(())?;
    package.record(TABLE, "ActivityTraps", ID)
}

fn trap_count(node: &Value, id: &str) -> i64 {
    node.get("traps")
        .and_then(|traps| traps.get(id))
        .and_then(|trap| trap.get("count"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct TrapUnlock {
    pub id: String,
    pub is_first: bool,
}

pub(crate) fn refresh_traps(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<TrapUnlock>, RuleError> {
    if !playing(package, now) || !unlocked(state) || trap_config(package).is_none() {
        return Ok(Vec::new());
    }
    let Some(missions) = package
        .record(TABLE, "ActivityTrapMissions", ID)
        .and_then(|row| row.list("TrapMissions"))
    else {
        return Ok(Vec::new());
    };
    let current = state.get(DOMAIN);
    let mut next = current
        .clone()
        .unwrap_or_else(|| json!({"traps": {}, "squad": []}));
    let mut is_first = !next
        .get("traps")
        .and_then(Value::as_object)
        .is_some_and(|traps| {
            traps
                .values()
                .any(|trap| trap.get("count").and_then(Value::as_i64).unwrap_or(0) > 0)
        });
    let mut unlocked_traps = Vec::new();
    for (mission, stage) in TRAP_UNLOCK_STAGES {
        if !cleared(state, stage) {
            continue;
        }
        let Some(rewards) = (0..missions.len())
            .filter_map(|idx| missions.table(idx))
            .find(|row| row.str("Key") == Some(mission))
            .and_then(|row| row.table("Value"))
            .and_then(|row| row.list("Rewards"))
        else {
            continue;
        };
        for reward in (0..rewards.len()).filter_map(|idx| rewards.table(idx)) {
            let Some((id, count)) = reward.str("Id").zip(reward.i64("Count")) else {
                continue;
            };
            if count <= 0 || trap_count(&next, id) > 0 {
                continue;
            }
            let traps = next
                .get_mut("traps")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| RuleError::internal("水晶箭行动陷阱存档无效"))?;
            traps.insert(id.to_owned(), json!({"count": count}));
            unlocked_traps.push(TrapUnlock {
                id: id.to_owned(),
                is_first,
            });
            is_first = false;
        }
    }
    if current.as_ref() != Some(&next) {
        state.set_value(DOMAIN, next)?;
    }
    Ok(unlocked_traps)
}

pub(crate) fn valid_trap_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: &[String],
) -> bool {
    if !playing(package, now) || !unlocked(state) {
        return false;
    }
    let Some(config) = trap_config(package) else {
        return false;
    };
    let Some(consts) = config.table("TrapConstData") else {
        return false;
    };
    let Some(maximum) = consts
        .i64("TrapMaximum")
        .and_then(|value| usize::try_from(value).ok())
    else {
        return false;
    };
    if squad.len() > maximum || (squad.is_empty() && consts.bool("MustSelectTrap") == Some(true)) {
        return false;
    }
    let Some(traps) = config.list("TemplateTraps") else {
        return false;
    };
    let Some(node) = state.get(DOMAIN) else {
        return false;
    };
    squad.iter().enumerate().all(|(index, id)| {
        !squad[..index].contains(id)
            && trap_count(&node, id) > 0
            && (0..traps.len())
                .filter_map(|idx| traps.table(idx))
                .any(|row| row.str("Key") == Some(id))
    })
}
