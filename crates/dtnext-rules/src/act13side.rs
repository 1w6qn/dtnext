//! 长夜临光的博士办公桌、阵营声望与城市霓虹。

pub(crate) mod battle;
mod content;
mod daily;
mod long_term;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::activity_checkin::game_day_key;
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::mission::{MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED};
use crate::RuleError;

use self::content::Activity;
use self::daily::{BoardMission, Desk};

pub(crate) const ORIGINAL: &str = "act13side";
pub(crate) const RERUN: &str = "act13sre";
const TYPE: &str = "TYPE_ACT13SIDE";
const EXT: &str = "act13side";
pub(crate) const FAVOR_CHARS: &[&str] = &[
    "char_1014_nearl2",
    "char_420_flamtl",
    "char_489_serum",
    "char_496_wildmn",
    "char_4000_jnight",
];

pub enum Action {
    Search {
        org_id: Option<String>,
        reward_id: Option<String>,
        reward_type: Option<String>,
    },
    Accept {
        pool_idx: i64,
    },
    Cancel {
        board_idx: i64,
    },
    Replace {
        board_idxs: Vec<i64>,
        pool_idx: i64,
    },
    CommitDaily {
        board_idx: i64,
    },
    CommitLong {
        mission_id: String,
    },
    CommitGroup {
        group_id: String,
    },
    ClearFlag {
        flag: String,
    },
}

fn stage_state(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn activity_id(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        content::open_window(package, id).is_some_and(|(start, end, reward_end)| {
            (start..=if reward_period { reward_end } else { end }).contains(&now)
        })
    })
}

pub(crate) fn reward_period_id(package: &Package, now: i64) -> Option<&'static str> {
    activity_id(package, now, true)
}

pub(crate) fn playing_id(package: &Package, now: i64) -> Option<&'static str> {
    activity_id(package, now, false)
}

pub(crate) fn playing(package: &Package, now: i64) -> bool {
    playing_id(package, now).is_some()
}

pub(crate) fn zone_open(package: &Package, now: i64, stage_id: &str) -> Option<bool> {
    if !stage_id.starts_with("act13side_") {
        return None;
    }
    let id = activity_id(package, now, true)?;
    if playing_id(package, now) != Some(id) {
        return Some(false);
    }
    let zone = package
        .record("stage_table", "Stages", stage_id)?
        .str("ZoneId")?;
    let (_, suffix) = zone.split_once('_')?;
    let zone = format!("{id}_{suffix}");
    let start = package
        .record("zone_table", "ZoneValidInfo", &zone)?
        .i64("StartTs")?;
    Some(now >= start)
}

pub(crate) fn stage_available(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Option<bool> {
    let open = zone_open(package, now, stage_id)?;
    if !open {
        return Some(false);
    }
    let stage = stage_id.strip_suffix("#f#").unwrap_or(stage_id);
    match stage {
        "act13side_s01" | "act13side_s02" => {
            let key = if stage == "act13side_s01" {
                "act13side_token_card"
            } else {
                "act13side_token_key"
            };
            Some(state.inventory_count(key) > 0 || stage_state(state, stage) >= 2)
        }
        "act13side_s03" | "act13side_s04" | "act13side_s05" => {
            let id = playing_id(package, now)?;
            let activity = content::load(package, id).ok()?;
            Some(
                now >= activity.hidden_start
                    && activity
                        .hidden_prerequisites
                        .iter()
                        .all(|(id, need)| stage_state(state, id) >= *need),
            )
        }
        _ => Some(true),
    }
}

fn prepare(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
) -> Result<(), RuleError> {
    let id = activity.id.as_str();
    let shop = format!("shop_{id}");
    let shop_coin = ["tshop", &shop, "coin"];
    let token = ["activity", TYPE, id, "token"];
    if let Some(balance) = state.get_i64(&shop_coin) {
        state.set_i64(&token, balance)?;
    } else if let Some(balance) = state.get_i64(&token).filter(|&balance| balance > 0) {
        state.set_i64(&shop_coin, balance)?;
    }
    for (field, value) in [
        ("token", json!(0)),
        ("favorList", json!(FAVOR_CHARS)),
        ("milestone", json!({"point": 0, "got": []})),
        ("agenda", json!(0)),
        ("flag", json!({"agenda": false, "mission": false})),
        ("mission", json!(Desk::default())),
    ] {
        let path = ["activity", TYPE, id, field];
        if !state.contains(&path) {
            state.set_value(&path, value)?;
        }
    }
    if now <= activity.end && stage_state(state, &activity.unlock_stage) >= 2 {
        let day = game_day_key(now);
        let day_path = ["dnExt", EXT, id, "agendaDay"];
        let previous = state
            .get_i64(&day_path)
            .unwrap_or_else(|| game_day_key(activity.start) - 1);
        if day > previous {
            let path = ["activity", TYPE, id, "agenda"];
            let current = state.get_i64(&path).unwrap_or_default();
            let earned = (day - previous).saturating_mul(activity.agenda_recover);
            let next = current.saturating_add(earned).min(activity.agenda_max);
            state.set_i64(&path, next)?;
            if next > current || next >= activity.agenda_hint {
                state.set_value(&["activity", TYPE, id, "flag", "agenda"], json!(true))?;
            }
            state.set_i64(&day_path, day)?;
        }
        daily::refresh_pool(state, package, activity, now, day)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(id) = activity_id(package, now, true) else {
        return Ok(());
    };
    let activity = content::load(package, id)?;
    prepare(state, package, &activity, now)?;
    long_term::refresh(state, &activity, now, None)?;
    crate::medal_progress::settle_act13side_medals(state, package, now)?;
    Ok(())
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action,
) -> Result<Value, RuleError> {
    let (start, end, reward_end) = content::open_window(package, activity_id)
        .ok_or_else(|| RuleError::bad_request("未知的长夜临光活动"))?;
    if !(start..=reward_end).contains(&now) {
        return Err(RuleError::bad_request("长夜临光不在开放期"));
    }
    let activity = content::load(package, activity_id)?;
    if stage_state(state, &activity.unlock_stage) < 2 {
        return Err(RuleError::bad_request("博士的办公桌尚未解锁"));
    }
    if now > end
        && matches!(
            action,
            Action::Search { .. } | Action::Accept { .. } | Action::Replace { .. }
        )
    {
        return Err(RuleError::bad_request("每日事务已停止接取"));
    }
    prepare(state, package, &activity, now)?;
    let result = match action {
        Action::Search {
            org_id,
            reward_id,
            reward_type,
        } => {
            daily::search(
                state,
                package,
                &activity,
                now,
                org_id,
                reward_id,
                reward_type,
            )?;
            json!({})
        }
        Action::Accept { pool_idx } => {
            daily::accept(state, &activity, pool_idx, &[])?;
            json!({})
        }
        Action::Replace {
            board_idxs,
            pool_idx,
        } => {
            daily::accept(state, &activity, pool_idx, &board_idxs)?;
            json!({})
        }
        Action::Cancel { board_idx } => {
            daily::cancel(state, &activity, board_idx)?;
            json!({})
        }
        Action::CommitDaily { board_idx } => {
            daily::commit(state, package, &activity, now, board_idx)?
        }
        Action::CommitLong { mission_id } => {
            long_term::commit(state, package, &activity, now, &mission_id)?
        }
        Action::CommitGroup { group_id } => {
            long_term::commit_group(state, package, &activity, now, &group_id)?
        }
        Action::ClearFlag { flag } => {
            if !matches!(flag.as_str(), "agenda" | "mission") {
                return Err(RuleError::bad_request("未知的办公桌提示"));
            }
            state.set_value(
                &["activity", TYPE, activity_id, "flag", &flag],
                json!(false),
            )?;
            json!({})
        }
    };
    crate::medal_progress::settle_act13side_medals(state, package, now)?;
    Ok(result)
}

pub(super) fn on_win(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stars: i64,
    mut daily_match: impl FnMut(&str, &[String]) -> bool,
) -> Result<(), RuleError> {
    let Some(id) = playing_id(package, now) else {
        return Ok(());
    };
    let activity = content::load(package, id)?;
    prepare(state, package, &activity, now)?;
    long_term::refresh(state, &activity, now, Some((stage_id, stars)))?;
    let mut desk = Desk::read(state, id)?;
    for BoardMission { mission, progress } in &mut desk.board {
        if progress.value >= progress.target {
            continue;
        }
        if let Some(definition) = activity.daily.get(&mission.mission_id) {
            if daily_match(&mission.mission_id, &definition.params) {
                progress.value = progress.target;
            }
        }
    }
    desk.write_board(state, id)?;
    Ok(())
}

fn give_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &Activity,
    org_id: &str,
    rewards: &[RewardBundle],
) -> Result<(Vec<Value>, [i64; 2]), RuleError> {
    let org = activity
        .orgs
        .get(org_id)
        .ok_or_else(|| RuleError::internal("长夜临光阵营配置缺失"))?;
    let before = state.inventory_count(&org.prestige_id).max(0);
    let mut after = before;
    let mut items = Vec::new();
    for reward in rewards {
        if reward.id == org.prestige_id {
            after = after.saturating_add(reward.count).min(
                org.ranks
                    .iter()
                    .map(|rank| rank.threshold)
                    .max()
                    .unwrap_or(before)
                    .max(before),
            );
        } else {
            items.push(reward.clone());
        }
    }
    if after > before {
        state.inventory_add(&org.prestige_id, after - before)?;
        items.extend(
            org.ranks
                .iter()
                .filter(|rank| before < rank.threshold && rank.threshold <= after)
                .filter_map(|rank| rank.reward.clone()),
        );
    }
    Ok((
        grant_rewards_with_chars(state, package, now, &items)?.reward_items,
        [before, after],
    ))
}

pub(crate) fn agenda_spent(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["dnExt", EXT, id, "agendaSpent"])
        .unwrap_or_default()
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let id = match reward.id.as_str() {
        "act13side_token_model" => ORIGINAL,
        "act13side_token_model_rep_1" => RERUN,
        _ => return Ok(false),
    };
    let shop = format!("shop_{id}");
    let shop_coin = ["tshop", &shop, "coin"];
    let token = ["activity", TYPE, id, "token"];
    let balance = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&token))
        .unwrap_or_default();
    let next = balance.saturating_add(reward.count);
    state.set_i64(&shop_coin, next)?;
    state.set_i64(&token, next)?;
    Ok(true)
}

pub(crate) fn prestige_count(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    rank: &str,
) -> Option<i64> {
    let rank = match rank {
        "D" => 0,
        "C" => 1,
        "B" => 2,
        "A" => 3,
        "S" => 4,
        _ => return None,
    };
    let activity = content::load(package, id).ok()?;
    Some(
        activity
            .orgs
            .values()
            .filter(|org| {
                org.ranks.iter().any(|entry| {
                    entry.rank == rank && state.inventory_count(&org.prestige_id) >= entry.threshold
                })
            })
            .count() as i64,
    )
}
