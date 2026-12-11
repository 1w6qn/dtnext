//! 多索雷斯假日的标志物、调查手册和荣誉陈列区。

mod battle;
mod content;
mod mission;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::activities::shared::sidestory::stage_state;
use crate::RuleError;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::{RewardBundle, grant_rewards, grant_rewards_with_chars};
use crate::item::GrantedItem;

use content::{CHARM_LIST, CHARMS, IDS, MAIN_ENTRY, ORIGINAL, RERUN, TYPE};

pub(crate) use battle::{
    adjust_drops, battle_charms, on_battle, on_battle_start, record_replay_charms, stage_available,
};
pub(crate) use mission::Battle as MissionBattle;
pub(crate) use mission::grant_activity_item;

const EXT: &str = "act12side";
const ORIGINAL_COIN: &str = "act12side_token_coupon";
const RERUN_COIN: &str = "act12side_token_coupon_rep_1";
pub(crate) const ARCHIVE_ID: &str = "permanent_sidestory_9_Dossoles_Holiday";
pub(crate) const FAVOR: [&str; 4] = [
    "char_1013_chen2",
    "char_437_mizuki",
    "char_421_crow",
    "char_486_takila",
];

pub enum Action {
    FirstReward {
        activity_id: String,
    },
    Recycle {
        activity_id: String,
    },
    SetSquad {
        squad: Vec<String>,
    },
    ClaimMilestone {
        activity_id: String,
        milestone_id: Option<String>,
    },
    UnlockFog {
        stage_id: String,
    },
}

pub enum Outcome {
    FirstReward {
        settles: BTreeMap<String, i64>,
        coin_got: Vec<GrantedItem>,
    },
    Recycle {
        settles: BTreeMap<String, i64>,
        coin_got: Vec<GrantedItem>,
        items: Vec<GrantedItem>,
    },
    Squad,
    Milestone {
        items: Vec<Value>,
        claimed: Vec<String>,
    },
    Fog,
}

pub fn is_stage(stage: &str) -> bool {
    stage.starts_with("act12side_")
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    IDS.into_iter().find(|id| {
        content::window(package, id)
            .is_some_and(|window| (window.start..=window.end).contains(&now))
    })
}

fn reward_id(package: &Package, now: i64) -> Option<&'static str> {
    IDS.into_iter().find(|id| {
        content::window(package, id)
            .is_some_and(|window| (window.start..=window.reward_end).contains(&now))
    })
}

pub(crate) fn archived(package: &Package, now: i64) -> bool {
    package
        .record("retro_table", "RetroActList", ARCHIVE_ID)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now >= start)
}

fn archive_open(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    archived(package, now)
        && state
            .get(&["retro", "block", ARCHIVE_ID, "open"])
            .is_some_and(|open| open.as_bool() == Some(true) || open.as_i64() == Some(1))
}

fn owned(state: &mut PlayerState, id: &str) -> i64 {
    state.get_i64(&["charm", "charms", id]).unwrap_or(0).max(0)
}

fn read_list(state: &mut PlayerState, path: &[&str]) -> Vec<String> {
    state
        .get(path)
        .and_then(|value| {
            value.as_array().map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn charm_ids(package: &Package) -> Result<Vec<String>, RuleError> {
    let mut ids = package
        .keys(CHARMS, CHARM_LIST)
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| RuleError::internal("多索雷斯假日缺少标志物表"))?;
    ids.sort_unstable();
    Ok(ids)
}

fn default_value(state: &mut PlayerState, path: &[&str], value: Value) -> Result<(), RuleError> {
    if state.get(path).is_none_or(|value| value.is_null()) {
        state.set_value(path, value)?;
    }
    Ok(())
}

fn initialize(state: &mut PlayerState, package: &Package, id: &str) -> Result<(), RuleError> {
    let window = content::window(package, id)
        .ok_or_else(|| RuleError::internal("多索雷斯假日缺少活动窗口"))?;
    let coin_path = ["activity", TYPE, id, "coin"];
    let shop_path = ["tshop", window.shop, "coin"];
    let coin = state
        .get_i64(&shop_path)
        .or_else(|| state.get_i64(&coin_path))
        .unwrap_or(0);
    state.set_i64(&shop_path, coin)?;
    state.set_i64(&coin_path, coin)?;
    default_value(state, &["activity", TYPE, id, "campaignCnt"], json!(0))?;
    default_value(state, &["activity", TYPE, id, "favorList"], json!(FAVOR))?;
    default_value(
        state,
        &["activity", TYPE, id, "milestone", "point"],
        json!(0),
    )?;
    default_value(
        state,
        &["activity", TYPE, id, "milestone", "got"],
        json!([]),
    )?;
    default_value(
        state,
        &["activity", TYPE, id, "charm", "recycleStack"],
        json!(0),
    )?;
    default_value(
        state,
        &["activity", TYPE, id, "charm", "firstGotReward"],
        json!([]),
    )?;
    default_value(state, &["charm", "charms"], json!({}))?;
    default_value(state, &["charm", "squad"], json!([]))?;
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if stage_state(state, MAIN_ENTRY) < 2 {
        return Ok(());
    }
    if let Some(id) = reward_id(package, now) {
        initialize(state, package, id)?;
        if repo_unlocked(state, package, id) {
            grant_tutorial_charm(state, package, now, id)?;
        }
    } else if archive_open(state, package, now)
        && ext_get_i64(state, &[EXT, "archiveCharmsUnlocked"]) != Some(1)
    {
        for charm in charm_ids(package)? {
            if owned(state, &charm) == 0 {
                state.set_i64(&["charm", "charms", &charm], 1)?;
            }
        }
        default_value(state, &["charm", "squad"], json!([]))?;
        ext_set_i64(state, &[EXT, "archiveCharmsUnlocked"], 1)?;
    }
    Ok(())
}

fn repo_unlocked(state: &mut PlayerState, package: &Package, id: &str) -> bool {
    content::constants(package, id)
        .and_then(|row| row.str("CharmRepoUnlockStageId"))
        .is_some_and(|stage| stage_state(state, stage) >= 2)
}

pub(crate) fn grant_tutorial_charm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<(), RuleError> {
    let charm = content::constants(package, id)
        .and_then(|row| row.str("AutoGetCharmId"))
        .ok_or_else(|| RuleError::internal("多索雷斯假日缺少教学关标志物"))?;
    if owned(state, charm) == 0 {
        grant_charm(
            state,
            Some(package),
            now,
            &RewardBundle::new(charm, 1, "CHARM"),
        )?;
    }
    Ok(())
}

pub(crate) fn grant_charm(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let before = owned(state, &reward.id);
    let after = before.saturating_add(reward.count).min(i64::from(i32::MAX));
    state.set_i64(&["charm", "charms", &reward.id], after)?;
    if before == 0 && after > 0 {
        if let Some(id) = package.and_then(|package| reward_id(package, now)) {
            let path = ["activity", TYPE, id, "charm", "firstGotReward"];
            let mut pending = read_list(state, &path);
            if !pending.contains(&reward.id) {
                pending.push(reward.id.clone());
                state.set_value(&path, json!(pending))?;
            }
            ext_set_i64(state, &[EXT, id, "newCharms", &reward.id], 1)?;
        }
    }
    Ok(true)
}

fn coin_id(id: &str) -> &'static str {
    if id == ORIGINAL {
        ORIGINAL_COIN
    } else {
        RERUN_COIN
    }
}

fn grant_coins(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    amount: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    if amount == 0 {
        return Ok(Vec::new());
    }
    let window = content::window(package, id)
        .ok_or_else(|| RuleError::internal("多索雷斯假日缺少商店配置"))?;
    let path = ["tshop", window.shop, "coin"];
    let before = state.get_i64(&path).unwrap_or_default();
    let balance = before
        .checked_add(amount)
        .filter(|&value| value <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::bad_request("代金券超过可持有数量"))?;
    state.set_i64(&path, balance)?;
    state.set_i64(&["activity", TYPE, id, "coin"], balance)?;
    Ok(vec![GrantedItem {
        id: coin_id(id).to_owned(),
        count: amount,
        ty: "ACTIVITY_ITEM".to_owned(),
    }])
}

fn first_reward(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
) -> Result<Outcome, RuleError> {
    let path = ["activity", TYPE, id, "charm", "firstGotReward"];
    let mut settles = BTreeMap::new();
    let mut coins = 0;
    let pending: BTreeSet<_> = read_list(state, &path).into_iter().collect();
    for charm in pending {
        if owned(state, &charm) == 0 {
            continue;
        }
        let price = content::charm(package, &charm)
            .and_then(|row| content::price(row, id))
            .filter(|&price| price >= 0)
            .ok_or_else(|| RuleError::internal("多索雷斯假日标志物价格无效"))?;
        coins += price;
        settles.insert(charm, 1);
    }
    let coin_got = grant_coins(state, package, id, coins)?;
    if !settles.is_empty() {
        state.set_value(&path, json!([]))?;
    }
    Ok(Outcome::FirstReward { settles, coin_got })
}

fn recycle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Outcome, RuleError> {
    let threshold = content::constants(package, id)
        .and_then(|row| row.i64("RecycleRewardThreshold"))
        .filter(|&threshold| threshold > 0)
        .ok_or_else(|| RuleError::internal("多索雷斯假日回收阈值无效"))?;
    let mut settles = BTreeMap::new();
    let mut coins = 0_i64;
    let mut gifts = Vec::new();
    let mut missing = Vec::new();
    for charm in charm_ids(package)? {
        let row = content::charm(package, &charm)
            .ok_or_else(|| RuleError::internal("多索雷斯假日标志物配置无效"))?;
        let count = owned(state, &charm);
        if count > 1 {
            let excess = count - 1;
            let price = content::price(row, id)
                .filter(|&price| price >= 0)
                .ok_or_else(|| RuleError::internal("多索雷斯假日标志物价格无效"))?;
            coins = coins.saturating_add(excess.saturating_mul(price));
            settles.insert(charm.clone(), excess);
        }
        if row.bool("ObtainInRandom") == Some(true) {
            if count == 0 {
                missing.push(charm.clone());
            }
            gifts.push(charm);
        }
    }
    let path = ["activity", TYPE, id, "charm", "recycleStack"];
    let stack = state
        .get_i64(&path)
        .unwrap_or_default()
        .max(0)
        .saturating_add(coins);
    let gift_count = stack / threshold;
    if coins > i64::from(i32::MAX) {
        return Err(RuleError::bad_request("本次回收数量超限"));
    }
    if gift_count > 0 && gifts.is_empty() {
        return Err(RuleError::internal("多索雷斯假日缺少回收礼物"));
    }
    let mut items = BTreeMap::<&str, i64>::new();
    if coins > 0 {
        let received_path = &[EXT, id, "recycleGifts"];
        let received = ext_get_i64(state, received_path).unwrap_or_default();
        let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
        let mut seed = random_seed(&uid, id, received as u64);
        let mut unowned: Vec<_> = missing.iter().map(String::as_str).collect();
        for _ in 0..gift_count {
            let pool_len = if unowned.is_empty() {
                gifts.len()
            } else {
                unowned.len()
            };
            let index = (crate::random::next_u64(&mut seed) % pool_len as u64) as usize;
            let chosen = if unowned.is_empty() {
                &gifts[index]
            } else {
                unowned.swap_remove(index)
            };
            *items.entry(chosen).or_default() += 1;
        }
        state.set_i64(&path, stack % threshold)?;
        ext_set_i64(state, received_path, received.saturating_add(gift_count))?;
    }
    let coin_got = grant_coins(state, package, id, coins)?;
    for charm in settles.keys() {
        state.set_i64(&["charm", "charms", charm], 1)?;
    }
    let rewards: Vec<_> = items
        .into_iter()
        .map(|(charm, count)| RewardBundle::new(charm, count, "CHARM"))
        .collect();
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    crate::medal_progress::settle_dossoles_medals(state, package, now)?;
    Ok(Outcome::Recycle {
        settles,
        coin_got,
        items,
    })
}

fn random_seed(first: &str, second: &str, salt: u64) -> u64 {
    first
        .bytes()
        .chain(second.bytes())
        .fold(salt ^ 0xcbf29ce484222325, |seed, byte| {
            (seed ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        })
}

fn set_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: Vec<String>,
) -> Result<Outcome, RuleError> {
    let active = reward_id(package, now).is_some_and(|id| repo_unlocked(state, package, id));
    if !active && !archive_open(state, package, now) {
        return Err(RuleError::bad_request("多索雷斯防卫精品尚未开放"));
    }
    refresh(state, package, now)?;
    validate_squad(state, package, &squad)?;
    // 收藏稀有度不代表有改造效果；仅限制新保存的方案，不改读档和回收。
    if squad.iter().any(|id| {
        !content::charm(package, id)
            .and_then(|row| row.table("RuneData"))
            .and_then(|row| row.list("Runes"))
            .is_some_and(|runes| {
                (0..runes.len())
                    .filter_map(|index| runes.table(index))
                    .filter_map(|rune| rune.str("Key"))
                    .any(|key| !key.trim().is_empty())
            })
    }) {
        return Err(RuleError::bad_request("标志物不可用或未持有"));
    }
    state.set_value(&["charm", "squad"], json!(squad))?;
    Ok(Outcome::Squad)
}

fn validate_squad(
    state: &mut PlayerState,
    package: &Package,
    squad: &[String],
) -> Result<(), RuleError> {
    if squad.len() > 5 {
        return Err(RuleError::bad_request("最多配置五个标志物"));
    }
    let mut used = BTreeSet::new();
    for id in squad {
        let class = content::charm(package, id)
            .filter(|row| row.i64("Rarity").unwrap_or_default() > 0)
            .and_then(|row| row.str("CharmType"))
            .filter(|class| !class.is_empty() && owned(state, id) > 0)
            .ok_or_else(|| RuleError::bad_request("标志物不可用或未持有"))?;
        if !used.insert(class) {
            return Err(RuleError::bad_request("不可配置同类标志物"));
        }
    }
    Ok(())
}

fn claim_milestone(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    requested: Option<&str>,
) -> Result<Outcome, RuleError> {
    let progress = state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(0);
    let path = ["activity", TYPE, id, "milestone", "got"];
    let mut already = read_list(state, &path);
    let mut claimed = Vec::new();
    let mut rewards = Vec::new();
    let rows = content::milestones(package, id)?;
    if let Some(requested) = requested {
        if !rows.iter().any(|row| {
            row.id == requested
                && (row.points <= progress || already.iter().any(|key| key == requested))
        }) {
            return Err(RuleError::bad_request("未知或尚未达成的荣誉陈列区奖励"));
        }
    }
    let originally_claimed = if id == RERUN {
        let got = read_list(state, &["activity", TYPE, ORIGINAL, "milestone", "got"]);
        content::milestones(package, ORIGINAL)?
            .into_iter()
            .filter(|row| got.iter().any(|key| key == row.id))
            .map(|row| row.reward.id)
            .collect::<BTreeSet<_>>()
    } else {
        BTreeSet::new()
    };
    for row in rows {
        if requested.is_some_and(|wanted| wanted != row.id)
            || row.points > progress
            || already.iter().any(|key| key == row.id)
        {
            continue;
        }
        claimed.push(row.id.to_owned());
        let converted = if originally_claimed.contains(&row.reward.id) {
            content::repeat_reward(package, &row.reward.id, row.reward.count)
        } else {
            None
        };
        rewards.push(converted.unwrap_or(row.reward));
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !claimed.is_empty() {
        already.extend(claimed.iter().cloned());
        state.set_value(&path, json!(already))?;
        crate::medal_progress::settle_dossoles_medals(state, package, now)?;
    }
    Ok(Outcome::Milestone { items, claimed })
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    action: Action,
) -> Result<Outcome, RuleError> {
    let action = match action {
        Action::SetSquad { squad } => return set_squad(state, package, now, squad),
        Action::UnlockFog { stage_id } => return unlock_fog(state, package, now, &stage_id),
        action => action,
    };
    let id = match &action {
        Action::FirstReward { activity_id }
        | Action::Recycle { activity_id }
        | Action::ClaimMilestone { activity_id, .. } => activity_id,
        _ => unreachable!(),
    };
    if reward_id(package, now) != Some(id.as_str()) || stage_state(state, MAIN_ENTRY) < 2 {
        return Err(RuleError::bad_request("多索雷斯假日领奖尚未开放"));
    }
    initialize(state, package, id)?;
    if matches!(action, Action::FirstReward { .. } | Action::Recycle { .. }) {
        if !repo_unlocked(state, package, id) {
            return Err(RuleError::bad_request("多索雷斯防卫精品尚未开放"));
        }
        grant_tutorial_charm(state, package, now, id)?;
    }
    match &action {
        Action::FirstReward { .. } => first_reward(state, package, id),
        Action::Recycle { .. } => recycle(state, package, now, id),
        Action::ClaimMilestone { milestone_id, .. } => {
            claim_milestone(state, package, now, id, milestone_id.as_deref())
        }
        _ => unreachable!(),
    }
}

fn unlock_fog(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<Outcome, RuleError> {
    let (_, row) = battle::fog_config(package, stage_id)
        .ok_or_else(|| RuleError::bad_request("未知的多索雷斯假日隐藏关卡"))?;
    let stage = crate::battle::resolve_stage(package, stage_id)
        .filter(|stage| stage_available(state, package, now, stage))
        .ok_or_else(|| RuleError::bad_request("多索雷斯假日隐藏关卡尚未开放"))?;
    if !row
        .str("PreposedStageId")
        .is_some_and(|pre| stage_state(state, pre) >= 2)
        || !crate::battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
    {
        return Err(RuleError::bad_request(
            "多索雷斯假日隐藏关卡的前置条件未达成",
        ));
    }
    if !state.contains(&["dungeon", "stages", stage_id]) {
        state.seed_dungeon_stage(stage_id)?;
    }
    Ok(Outcome::Fog)
}

pub(crate) fn manual_fog_stage(package: &Package, now: i64, stage: &str) -> bool {
    active_id(package, now).is_some() && battle::fog_config(package, stage).is_some()
}

pub(crate) fn medal_edition(package: &Package, now: i64) -> Option<&'static str> {
    IDS.into_iter()
        .rev()
        .find(|id| content::window(package, id).is_some_and(|window| now >= window.start))
}

pub(crate) fn is_shop(shop: &str) -> bool {
    matches!(shop, "shop_act12side" | "shop_act12sre")
}

pub(crate) fn original_edition(id: &str) -> bool {
    id == ORIGINAL
}

pub(crate) fn medal_progress(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    medal: &str,
    params: &[String],
    claimed_missions: &std::collections::HashSet<String>,
) -> Option<(i64, i64)> {
    match medal {
        "medal_activity_12side_03" => {
            let rows = package
                .record("activity_table", "MissionGroup", id)?
                .list("MissionIds")?;
            let completed = (0..rows.len())
                .filter_map(|index| rows.str(index))
                .filter(|mission| claimed_missions.contains(*mission))
                .count();
            Some((completed as i64, rows.len() as i64))
        }
        "medal_activity_12side_04" => {
            let claimed: BTreeSet<_> =
                read_list(state, &["activity", TYPE, id, "milestone", "got"])
                    .into_iter()
                    .collect();
            let photos: Vec<_> = content::photos(package, id)
                .filter_map(|row| row.str("MileStoneId"))
                .collect();
            Some((
                photos
                    .iter()
                    .filter(|photo| claimed.contains(**photo))
                    .count() as i64,
                photos.len() as i64,
            ))
        }
        "medal_activity_12side_11" => {
            let charms = crate::ext::ext_get(state, &[EXT, id, "newCharms"])?;
            let count = params
                .first()?
                .split(';')
                .filter(|charm| charms.get(*charm).and_then(Value::as_i64) == Some(1))
                .count() as i64;
            Some((count, params.get(1)?.parse().ok()?))
        }
        "medal_activity_12side_12" => {
            let count = ext_get_i64(state, &[EXT, id, "recycleGifts"])?;
            let target = if id == ORIGINAL {
                10
            } else {
                params.get(1)?.parse().ok()?
            };
            Some((count, target))
        }
        _ => None,
    }
}
