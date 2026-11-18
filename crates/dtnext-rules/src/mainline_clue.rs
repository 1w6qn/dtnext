//! 七周年主线线索（`/mainlineClue/unlockClue`、`readClue`、`getRewards`）。
//!
//! 权威表是 `activity_table.Anniv7thData`：`ClueData` 登记线索 id，
//! `ClueRewardData` 定义按已解锁线索数发放的奖励档。存档落点为
//! `mainline.clue.state.<id> = 2` 与 `mainline.clue.reward.<recordId> = 1`。
//! 未知线索整笔拒绝；重复解锁/重复领奖幂等。

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const ACTIVITY_TABLE: &str = "activity_table";
pub const ACTIVITY_ROOT_CLASS: &str = "clz_Torappu_ActivityTable";
pub const ANNIV7TH_FIELD: &str = "Anniv7thData";

fn is_known_clue(package: &Package, clue_id: &str) -> bool {
    let Some(root) = package.root_record(ACTIVITY_TABLE, ACTIVITY_ROOT_CLASS) else {
        return false;
    };
    let Some(data) = root.table(ANNIV7TH_FIELD) else {
        return false;
    };
    let Some(list) = data.list("ClueData") else {
        return false;
    };
    (0..list.len()).any(|index| {
        list.table(index)
            .and_then(|entry| entry.table("Value"))
            .and_then(|record| record.str("ClueId"))
            == Some(clue_id)
    })
}

/// 将线索标记为已解锁/已阅读（`state = UNLOCK(2)`）。
pub fn mark_mainline_clue_read(
    state: &mut PlayerState,
    package: &Package,
    clue_id: &str,
) -> Result<(), RuleError> {
    let clue_id = clue_id.trim();
    if clue_id.is_empty() {
        return Err(RuleError::bad_request("缺少线索 id"));
    }
    if !is_known_clue(package, clue_id) {
        return Err(RuleError::bad_request("未知线索"));
    }
    state.set_i64(&["mainline", "clue", "state", clue_id], 2)?;
    Ok(())
}

/// 按已解锁线索数领取奖励档；`ids` 是奖励记录 id（`clueActivity_*`）。
pub fn claim_mainline_clue_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    record_ids: &[String],
) -> Result<Vec<GrantedItem>, RuleError> {
    if record_ids.is_empty() {
        return Ok(Vec::new());
    }
    let Some(root) = package.root_record(ACTIVITY_TABLE, ACTIVITY_ROOT_CLASS) else {
        return Ok(Vec::new());
    };
    let Some(data) = root.table(ANNIV7TH_FIELD) else {
        return Ok(Vec::new());
    };
    let Some(configs) = data.list("ClueRewardData") else {
        return Ok(Vec::new());
    };
    let unlocked = state
        .get(&["mainline", "clue", "state"])
        .and_then(|value| value.as_object().cloned())
        .map(|map| {
            map.values()
                .filter(|value| value.as_i64().unwrap_or(0) >= 2)
                .count() as i64
        })
        .unwrap_or(0);
    let mut prepared = state.fork();
    let mut items = Vec::new();
    let mut changed = false;
    let mut seen = std::collections::BTreeSet::new();
    for record_id in record_ids {
        if record_id.is_empty() || !seen.insert(record_id.as_str()) {
            continue;
        }
        let mut found = None;
        for index in 0..configs.len() {
            let Some(config) = configs.table(index) else {
                continue;
            };
            if config.str("ClueRecordId") == Some(record_id.as_str()) {
                found = Some(config);
                break;
            }
        }
        let Some(config) = found else {
            continue;
        };
        if unlocked < config.i64("ClueRecord").unwrap_or(0) {
            continue;
        }
        let reward_path = ["mainline", "clue", "reward", record_id.as_str()];
        if prepared.get_i64(&reward_path).unwrap_or(0) != 0 {
            continue;
        }
        prepared.set_i64(&reward_path, 1)?;
        changed = true;
        if let Some(rewards) = config.list("Rewards") {
            let bundles = RewardBundle::from_list(package, rewards);
            if !bundles.is_empty() {
                items.extend(grant_rewards(&mut prepared, Some(package), now, &bundles)?);
            }
        }
    }
    if changed {
        *state = prepared;
    }
    Ok(items)
}

/// 当前已解锁线索数（供响应/调试复用）。
pub fn unlocked_clue_count(state: &mut PlayerState) -> i64 {
    state
        .get(&["mainline", "clue", "state"])
        .and_then(|value| value.as_object().cloned())
        .map(|map| {
            map.values()
                .filter(|value| value.as_i64().unwrap_or(0) >= 2)
                .count() as i64
        })
        .unwrap_or(0)
}
