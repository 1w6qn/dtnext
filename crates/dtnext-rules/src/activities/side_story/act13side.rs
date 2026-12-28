//! 长夜临光的博士办公桌、阵营声望与城市霓虹。

pub(crate) mod battle;
mod content;
mod daily;
mod long_term;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::PlayerEdit;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::mission::{MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED};
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{stage_cleared, stage_state};
use crate::reset::game_day_key;
use crate::grant::grant_rewards_with_chars;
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
        .record(STAGE_TABLE, STAGES_CONTAINER, stage_id)?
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
            Some(state.inventory_count(key) > 0 || stage_cleared(state, stage))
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

fn prepare(state: &mut PlayerState, package: &Package, activity: &Activity, now: i64) -> RuleResult {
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
        state.set_if_missing(&path, || value)?;
    }
    if now <= activity.end && stage_cleared(state, &activity.unlock_stage) {
        let day = game_day_key(now);
        let day_path = ["dnExt", EXT, id, "agendaDay"];
        let previous = state
            .get_i64(&day_path)
            .unwrap_or_else(|| game_day_key(activity.start) - 1);
        if day > previous {
            let path = ["activity", TYPE, id, "agenda"];
            let current = state.get_i64_or_zero(&path);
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let id = some_or!(activity_id(package, now, true), return Ok(()));
    let activity = content::load(package, id)?;
    prepare(state, package, &activity, now)?;
    long_term::refresh(state, &activity, now, None)?;
    settle_activity_medals(state, package, now, ActivityScope::Act13Side)?;
    Ok(())
}

fn update_desk<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    activity_id: &str,
    accepting: bool,
    action: impl FnOnce(&mut PlayerState, &Activity) -> RuleResult<T>,
) -> RuleResult<T> {
    let state = player.state;
    let (start, end, reward_end) = content::open_window(package, activity_id)
        .or_bad_request("未知的长夜临光活动")?;
    RuleError::reject_if(!(start..=reward_end).contains(&now), "长夜临光不在开放期")?;
    let activity = content::load(package, activity_id)?;
    RuleError::reject_if(!stage_cleared(state, &activity.unlock_stage), "博士的办公桌尚未解锁")?;
    RuleError::reject_if(accepting && now > end, "每日事务已停止接取")?;
    prepare(state, package, &activity, now)?;
    let result = action(state, &activity)?;
    settle_activity_medals(state, package, now, ActivityScope::Act13Side)?;
    Ok(result)
}

#[derive(Default, serde::Deserialize)]
pub struct SearchReward {
    id: Option<String>,
    #[serde(rename = "type")]
    item_type: Option<String>,
}

pub struct DailyMissionRandom {
    pub activity_id: String,
    pub org_id: Option<String>,
    pub reward: SearchReward,
}

pub fn daily_mission_random(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyMissionRandom,
) -> RuleResult {
    update_desk(player, package, now, &command.activity_id, true, |state, activity| {
        daily::search(
            state, package, activity, now,
            command.org_id, command.reward.id, command.reward.item_type,
        )
    })
}

pub struct DailyMissionAccept {
    pub activity_id: String,
    pub pool_idx: i64,
}

pub fn daily_mission_accept(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyMissionAccept,
) -> RuleResult {
    update_desk(player, package, now, &command.activity_id, true, |state, activity| {
        daily::accept(state, activity, command.pool_idx, &[])
    })
}

pub struct DailyMissionReplace {
    pub activity_id: String,
    pub board_idxs: Vec<i64>,
    pub pool_idx: i64,
}

pub fn daily_mission_replace(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyMissionReplace,
) -> RuleResult {
    update_desk(player, package, now, &command.activity_id, true, |state, activity| {
        daily::accept(state, activity, command.pool_idx, &command.board_idxs)
    })
}

pub struct DailyMissionCancel {
    pub activity_id: String,
    pub board_idx: i64,
}

pub fn daily_mission_cancel(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyMissionCancel,
) -> RuleResult {
    update_desk(player, package, now, &command.activity_id, false, |state, activity| {
        daily::cancel(state, activity, command.board_idx)
    })
}

pub struct DailyMissionCommit {
    pub activity_id: String,
    pub board_idx: i64,
}

pub struct DailyReward {
    pub items: Vec<Value>,
    pub prestige: Value,
    pub random: [i64; 2],
}

pub fn daily_mission_commit(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyMissionCommit,
) -> RuleResult<DailyReward> {
    update_desk(player, package, now, &command.activity_id, false, |state, activity| {
        daily::commit(state, package, activity, now, command.board_idx)
    })
}

pub struct LongMissionCommit {
    pub activity_id: String,
    pub mission_id: String,
}

pub struct LongReward {
    pub items: Vec<Value>,
    pub prestige: Value,
}

pub fn long_mission_commit(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: LongMissionCommit,
) -> RuleResult<LongReward> {
    update_desk(player, package, now, &command.activity_id, false, |state, activity| {
        long_term::commit(state, package, activity, now, &command.mission_id)
    })
}

pub struct LongMissionCommitBatch {
    pub activity_id: String,
    pub group_id: String,
}

pub struct GroupReward {
    pub items: Vec<Value>,
    pub prestige: Value,
    pub each: Vec<Value>,
}

pub fn long_mission_commit_batch(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: LongMissionCommitBatch,
) -> RuleResult<GroupReward> {
    update_desk(player, package, now, &command.activity_id, false, |state, activity| {
        long_term::commit_group(state, package, activity, now, &command.group_id)
    })
}

pub struct ClearFlag {
    pub activity_id: String,
    pub flag: String,
}

pub fn clear_flag(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ClearFlag,
) -> RuleResult {
    update_desk(player, package, now, &command.activity_id, false, |state, activity| {
        let flag = command.flag.as_str();
        RuleError::reject_if(!matches!(flag, "agenda" | "mission"), "未知的办公桌提示")?;
        state.set_value(&["activity", TYPE, &activity.id, "flag", flag], json!(false))?;
        Ok(())
    })
}

pub(crate) fn on_win(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stars: i64,
    daily_match: impl Fn(&[String]) -> bool,
) -> RuleResult {
    let id = some_or!(playing_id(package, now), return Ok(()));
    let activity = content::load(package, id)?;
    prepare(state, package, &activity, now)?;
    long_term::refresh(state, &activity, now, Some((stage_id, stars)))?;
    let mut desk = Desk::read(state, id)?;
    for BoardMission { mission, progress } in &mut desk.board {
        if progress.value >= progress.target {
            continue;
        }
        if let Some(definition) = activity.daily.get(&mission.mission_id) {
            if daily_match(&definition.params) {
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
) -> RuleResult<(Vec<Value>, [i64; 2])> {
    let org = activity
        .orgs
        .get(org_id).or_internal("长夜临光阵营配置缺失")?;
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
        dtnext_rules_core::item::Resource::Inventory(&org.prestige_id).credit(state, after - before)?;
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
    state.get_i64_or_zero(&["dnExt", EXT, id, "agendaSpent"])
}

crate::activities::shared::currency::edition_shops! {
    grant_activity_item;
    [
        (ORIGINAL, "shop_act13side", "act13side_token_model"),
        (RERUN, "shop_act13sre", "act13side_token_model_rep_1"),
    ]
    => |state, id, shop, _item, gain| ShopCoin::new(shop, ["activity", TYPE, id, "token"]).credit_mirrors(state, gain)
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
