pub mod pass;
pub mod refresh;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{main_entry_cleared, stage_state};
use dtnext_rules_core::activity::retro::{archive_open, block_open, edition_playing, flag};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_rules_core::item::{full_potential_target, FULL_POTENTIAL_TYPE};

pub use dtnext_rules_core::tables::RETRO_TABLE;
pub const RETRO_TRAIL_LIST: &str = "RetroTrailList";

#[derive(Debug, Clone)]
pub struct RetroUnlockOutcome {
    pub unlocked: bool,
    pub coin: i64,
}

pub fn retro_unlock_cost(package: &Package) -> RuleResult<i64> {
    package
        .root(RETRO_TABLE)
        .and_then(|root| root.i64("RetroUnlockCost"))
        .filter(|&cost| cost >= 0)
        .or_internal("别传解锁消耗配置无效")
}

pub fn unlock_retro_block(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
) -> RuleResult<RetroUnlockOutcome> {
    if !archive_open(package, retro_id, now)
        || crate::mainss::is_permanent_block(package, retro_id)
        || !flag(state, &["retro", "block", retro_id, "open"])
        || !flag(state, &["retro", "block", retro_id, "locked"])
        || !main_entry_cleared(state)
        || edition_playing(package, retro_id, now)
    {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin: state.get_i64_or_zero(&["retro", "coin"]),
        });
    }
    let coin = state.get_i64_or_zero(&["retro", "coin"]);
    let cost = retro_unlock_cost(package)?;
    if cost > 0 && coin < cost {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let left = coin - cost;
    state.set_i64(&["retro", "coin"], left)?;
    state.set_value(&["retro", "block", retro_id], json!({"locked":0, "open":1}))?;
    crate::act9d0::seed_retro_stages(state, package, retro_id, now)?;
    if retro_id == crate::act12side::ARCHIVE_ID {
        crate::act12side::refresh(state, package, now)?;
    }
    if retro_id == crate::act17side::RETRO {
        crate::act17side::refresh(state, package, now)?;
    }
    if retro_id == crate::act19side::RETRO {
        crate::act19side::seed_stage_entries(state, package, now)?;
    }
    if retro_id == crate::act5d0::RETRO {
        crate::act5d0::seed_stage_entries(state, package, now)?;
    }
    if retro_id == crate::act25side::content::RETRO {
        crate::act25side::content::seed_stage_entries(state, package, now)?;
    }
    if retro_id == crate::act29side::RETRO {
        crate::act29side::seed_stage_entries(state, package, now)?;
    }
    if retro_id == crate::act44side::RETRO {
        crate::act44side::seed_stage_entries(state, package, now)?;
    }
    if retro_id == crate::act38side::RETRO {
        crate::act38side::refresh(state, package, now, None)?;
    }
    if retro_id == crate::act46side::battle::RETRO {
        crate::act46side::battle::seed_stage_entries(state, package, now)?;
        crate::act46side::battle::refresh_traps(state, package, now)?;
    }
    Ok(RetroUnlockOutcome {
        unlocked: true,
        coin: left,
    })
}

/// 官方 StageList 中 NORMAL 最高 3 星、FOUR_STAR 最高 1 星；失败过的 PLAYED=1 不计星。
fn stage_stars(state: &mut PlayerState, package: &Package, stage_id: &str) -> RuleResult<i64> {
    let progress = stage_state(state, stage_id);
    if progress < 2 {
        return Ok(0);
    }
    let stage = package.retro_stage(stage_id).or_internal("记录修复缺少关卡配置")?;
    if stage.require_bool("IsStoryOnly")? || stage.require_enum_value("AppearanceStyle")? == 3 {
        return Ok(0);
    }
    Ok(match stage.require_enum_value("Difficulty")? {
        1 => progress.min(3),
        2 => 1,
        _ => 0,
    })
}

/// 唯一物品上限。该标量字典必须遍历根向量，不能把索引偏移当成记录或整数值。
fn unique_item_cap(package: &Package, item_id: &str) -> RuleResult<i64> {
    package.root(ITEM_TABLE)
        .and_then(|table| table.list("UniqueInfo"))
        .and_then(|rows| rows.find_by_str("Key", item_id))
        .and_then(|row| row.i64("Value"))
        .filter(|cap| *cap > 0)
        .or_internal("记录修复家具上限缺失或无效")
}

// 记录修复只补足缺少的份数。空列表表示奖励已齐集，缺失或损坏的配置不能据此记为已领。
fn missing_restore_items(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    let mut items = match reward.item_type.as_str() {
        "CHAR" if state.owns_character(&reward.id) => return Ok(Vec::new()),
        "CHAR_SKIN" if state.owns_skin(&reward.id) => return Ok(Vec::new()),
        "PLAYER_AVATAR" if state.contains(&["avatar", "avatar_icon", &reward.id]) => return Ok(Vec::new()),
        "UNI_COLLECTION" => reward.unpack(package)?,
        "FURN" => vec![reward.clone()],
        _ => return Ok(vec![reward.clone()]),
    };
    for item in &mut items {
        RuleError::internal_if(item.item_type != "FURN", "记录修复收藏包包含非家具物品")?;
        let available = unique_item_cap(package, &item.id)?.min(item.count);
        item.count = available.saturating_sub(state.furniture_count(&item.id));
    }
    items.retain(|item| item.count > 0);
    Ok(items)
}

pub fn claim_earned_retro_trails(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult<usize> {
    let (settled, messages) = settle_retro_trails(state, package, now)?;
    crate::system_push::enqueue_messages(state, messages)?;
    Ok(settled)
}

pub(crate) fn settle_retro_trails(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult<(usize, Vec<Value>)> {
    let mut settled = 0;
    let mut messages = Vec::new();
    let mut archives = package.keys(RETRO_TABLE, RETRO_TRAIL_LIST).unwrap_or_default();
    archives.sort_unstable();
    for archive in archives {
        if !block_open(state, &archive) { continue; }
        let Some(rewards) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, &archive)
            .and_then(|trail| trail.list("TrailRewardList"))
        else { continue; };
        for reward in rewards.records().filter_map(|row| row.str("TrailRewardId")) {
            let path = ["retro", "trail", &archive, reward];
            if !flag(state, &path) {
                messages.extend(retro_trail_reward(state, package, now, &archive, reward)?.push_messages);
                settled += usize::from(flag(state, &path));
            }
        }
    }
    Ok((settled, messages))
}

#[derive(Default)]
pub struct RestoreRewardOutcome {
    pub items: Vec<RewardBundle>,
    pub push_messages: Vec<serde_json::Value>,
}

pub(crate) fn grant_restore_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<RestoreRewardOutcome>> {
    if reward.count <= 0 || reward.id.is_empty() {
        return Ok(None);
    }
    let ranks = (reward.item_type == FULL_POTENTIAL_TYPE)
        .then(|| full_potential_target(state, Some(package), &reward.id, None))
        .flatten()
        .and_then(|inst| crate::char_ops::potential_ranks(state, package, inst));
    let outcome = if ranks.is_some_and(|(current, maximum)| current >= maximum) {
        // 领奖界面展示自动启封的信件，仓库及原有信物余额不变。
        let message = serde_json::json!({
            "path": "itemDestroyed",
            "payload": {"itemId": reward.id, "count": reward.count, "reason": "FULL_POTENTIAL"},
        });
        RestoreRewardOutcome {
            items: vec![reward.clone()],
            push_messages: vec![message],
        }
    } else {
        let bundles = missing_restore_items(state, package, reward)?;
        if bundles.is_empty() {
            return Ok(Some(RestoreRewardOutcome::default()));
        }
        RestoreRewardOutcome {
            items: crate::grant::grant_rewards(state, Some(package), now, &bundles)?,
            push_messages: Vec::new(),
        }
    };
    if outcome.items.is_empty() {
        return Ok(None);
    }
    if ranks.is_some_and(|(current, _)| current > 0) {
        crate::medal_progress::record_full_potential_overflow(state, package, now)?;
    }
    Ok(Some(outcome))
}

#[derive(Default)]
pub struct RetroTrailRewardOutcome {
    pub items: Vec<serde_json::Value>,
    pub push_messages: Vec<serde_json::Value>,
}

pub fn retro_trail_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
    reward_id: &str,
) -> RuleResult<RetroTrailRewardOutcome> {
    let Some(act) = package.retro_activity(retro_id) else {
        return Ok(RetroTrailRewardOutcome::default());
    };
    let Some(trail) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id) else {
        return Ok(RetroTrailRewardOutcome::default());
    };
    if !act.require_bool("HaveTrail")?
        || [
            act.require_i64("StartTime")?,
            act.require_i64("TrailStartTime")?,
            trail.require_i64("TrailStartTime")?,
        ]
        .into_iter()
        .any(|start| start <= 0 || now < start)
        || !block_open(state, retro_id)
    {
        return Ok(RetroTrailRewardOutcome::default());
    }
    let Some(tier) = trail.list("TrailRewardList")
        .and_then(|rows| rows.find_by_str("TrailRewardId", reward_id))
    else {
        return Ok(RetroTrailRewardOutcome::default());
    };
    let star_need = tier.i64("StarCount").or_internal("记录修复奖励缺少星数要求")?;
    if star_need > 0 {
        let mut stars: i64 = 0;
        let stages = trail.list("StageList").or_internal("记录修复缺少关卡清单")?;
        for index in 0..stages.len() {
            let stage = stages.str(index).or_internal("记录修复关卡编号无效")?;
            stars += stage_stars(state, package, stage)?;
        }
        if stars < star_need {
            return Ok(RetroTrailRewardOutcome::default());
        }
    }
    let path = ["retro", "trail", retro_id, reward_id];
    if flag(state, &path) {
        return Ok(RetroTrailRewardOutcome::default());
    }
    let item = tier.table("RewardItem").or_internal("记录修复奖励缺少物品")?;
    let reward = RewardBundle::try_from_record(package, item, |id| !id.is_empty())
        .map_err(|_| RuleError::internal("记录修复奖励物品无效"))?;
    let mut draft = state.fork();
    let outcome = if reward.item_type == "ACTIVITY_POTENTIAL" {
        // 活动文件夹领取即入职/升潜；原生 ItemGet 携带 charGet，而不是仓库消耗品。
        RetroTrailRewardOutcome {
            items: vec![crate::grant::grant_activity_potential(&mut draft, package, now, &reward)?],
            push_messages: Vec::new(),
        }
    } else {
        let Some(restored) = grant_restore_reward(&mut draft, package, now, &reward)? else {
            return Ok(RetroTrailRewardOutcome::default());
        };
        RetroTrailRewardOutcome {
            items: restored.items.into_iter().map(|item| item.to_json()).collect(),
            push_messages: restored.push_messages,
        }
    };
    crate::reward_claim::mark(&mut draft, &path, 1, "按关卡星数领取记录修复奖励")?;
    *state = draft;
    Ok(outcome)
}

pub use pass::retro_pass_reward;
