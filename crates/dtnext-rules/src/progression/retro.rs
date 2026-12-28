use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::activity::retro::{archive_open, block_open, flag};
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::tables::{ITEM_TABLE, RETRO_ACT_LIST};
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
        || !state.contains(&["retro", "block", retro_id])
        || (retro_id == crate::act25side::content::RETRO
            && (crate::act25side::content::edition_at(package, now, false).is_some()
                || !crate::act25side::content::stage_clear(state, crate::act25side::content::ENTRY_STAGE)))
        || (retro_id == crate::act44side::RETRO
            && (crate::act44side::edition_at(package, now, false).is_some()
                || !crate::act44side::passed(state, crate::act44side::MAIN_ENTRY)))
        || (retro_id == crate::act38side::RETRO
            && (crate::act38side::edition_at(package, now, false).is_some()
                || !crate::act38side::entry_unlocked(state)))
        || (retro_id == crate::act46side::battle::RETRO
            && (crate::act46side::edition_at(package, now, false).is_some()
                || !crate::act46side::battle::entry_unlocked(state)))
    {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin: state.get_i64_or_zero(&["retro", "coin"]),
        });
    }
    if retro_id == crate::act46side::battle::RETRO {
        crate::act46side::refresh(state, package, now, None)?;
    }
    let open = block_open(state, retro_id);
    let coin = state.get_i64_or_zero(&["retro", "coin"]);
    if open {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let cost = retro_unlock_cost(package)?;
    if cost > 0 && coin < cost {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let left = coin - cost;
    state.set_i64(&["retro", "coin"], left)?;
    state.set_i64(&["retro", "block", retro_id, "locked"], 0)?;
    state.set_i64(&["retro", "block", retro_id, "open"], 1)?;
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
    let stage = package.record(RETRO_TABLE, "StageList", stage_id).or_internal("记录修复缺少关卡配置")?;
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
fn unique_item_cap(package: &Package, item_id: &str) -> Option<i64> {
    package.root(ITEM_TABLE)?.list("UniqueInfo")?
        .find_by_str("Key", item_id)?.i64("Value").map(|cap| cap.max(0))
}

fn owns_char(state: &mut PlayerState, char_id: &str) -> bool {
    for key in state.object_keys(&["troop", "chars"]).unwrap_or_default() {
        if state
            .get_str(&["troop", "chars", &key, "charId"])
            .as_deref()
            == Some(char_id)
        {
            return true;
        }
    }
    false
}

/// 客户端 ItemUtil.CheckTrailItemAvail：已有干员/皮肤不可重复领，唯一家具只补足缺少的份数。
/// 家具包按 UniCollectionInfo / UniqueInfo 展开为缺额，已齐集时不消耗领取标记。
fn trail_reward_bundles(
    state: &mut PlayerState,
    package: &Package,
    mut reward: RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    match reward.item_type.as_str() {
        "CHAR" if owns_char(state, &reward.id) => return Ok(Vec::new()),
        "CHAR_SKIN" if flag(state, &["skin", "characterSkins", &reward.id]) => return Ok(Vec::new()),
        "UNI_COLLECTION" => {
            let list = package
                .record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
                .and_then(|record| record.list("UniqueItem"))
                .filter(|list| !list.is_empty())
                .or_internal("记录修复收藏包缺少物品")?;
            let mut bundles = Vec::new();
            for index in 0..list.len() {
                let item = list.table(index).or_internal("记录修复收藏包条目无效")?;
                let id = item.require_str("Id")?;
                let ty = item.require_enum("Type", ITEM_TYPE_ENUM)?;
                RuleError::internal_if(ty != "FURN", "记录修复收藏包包含非家具物品")?;
                let target = item.i64("Count").filter(|n| *n > 0)
                    .or_internal("记录修复收藏包物品数量无效")?
                    .saturating_mul(reward.count)
                    .min(9999);
                let target = unique_item_cap(package, id).map_or(target, |cap| target.min(cap));
                let owned = state.get_i64_or_zero(&["building", "furniture", id, "count"])
                    .max(0);
                let count = target.saturating_sub(owned);
                if count > 0 {
                    bundles.push(RewardBundle::new(id, count, ty));
                }
            }
            return Ok(bundles);
        }
        "FURN" => {
            if let Some(cap) = unique_item_cap(package, &reward.id) {
                let owned = state.get_i64_or_zero(&["building", "furniture", &reward.id, "count"])
                    .max(0);
                reward.count = reward.count.min(cap.saturating_sub(owned));
            }
        }
        _ => {}
    }
    Ok(if reward.count <= 0 {
        Vec::new()
    } else {
        vec![reward]
    })
}

/// A no-op grant is only settled if the entire authoritative reward is
/// already owned. Missing or malformed contents are not a receipt.
fn restore_already_owned(state: &mut PlayerState, package: &Package, reward: &RewardBundle) -> bool {
    match reward.item_type.as_str() {
        "CHAR" => owns_char(state, &reward.id),
        "CHAR_SKIN" => flag(state, &["skin", "characterSkins", &reward.id]),
        "FURN" => unique_item_cap(package, &reward.id).is_some_and(|cap| {
            cap > 0 && state.get_i64(&["building", "furniture", &reward.id, "count"])
                .is_some_and(|count| count >= cap)
        }),
        "UNI_COLLECTION" => package.record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
            .and_then(|row| row.list("UniqueItem")).is_some_and(|items| {
                !items.is_empty() && (0..items.len()).all(|index| {
                    let Some(item) = items.table(index) else { return false; };
                    let Some(id) = item.nonempty_str("Id") else { return false; };
                    if item.enum_name("Type", ITEM_TYPE_ENUM) != Some("FURN") { return false; }
                    let count = some_or!(item.i64("Count").filter(|count| *count > 0), return false);
                    let target = count.saturating_mul(reward.count).min(9999);
                    let target = unique_item_cap(package, id).map_or(target, |cap| target.min(cap));
                    target > 0 && state.get_i64(&["building", "furniture", id, "count"])
                        .is_some_and(|owned| owned >= target)
                })
            }),
        _ => false,
    }
}

pub fn claim_earned_retro_trails(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult<usize> {
    let mut settled = 0;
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
                retro_trail_reward(state, package, now, &archive, reward)?;
                settled += usize::from(flag(state, &path));
            }
        }
    }
    Ok(settled)
}

#[derive(Default)]
pub struct RestoreRewardOutcome {
    pub items: Vec<GrantedItem>,
    pub push_messages: Vec<serde_json::Value>,
}

pub(crate) fn grant_restore_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Option<RestoreRewardOutcome>> {
    let ranks = (reward.item_type == FULL_POTENTIAL_TYPE && reward.count > 0)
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
            items: vec![crate::grant::granted_item(reward)],
            push_messages: vec![message],
        }
    } else {
        let bundles = trail_reward_bundles(state, package, reward.clone())?;
        RestoreRewardOutcome {
            items: crate::grant::grant_rewards(state, Some(package), now, &bundles)?,
            push_messages: Vec::new(),
        }
    };
    if outcome.items.is_empty() {
        return Ok(restore_already_owned(state, package, reward).then_some(outcome));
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
    let Some(act) = package.record(RETRO_TABLE, RETRO_ACT_LIST, retro_id) else {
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

pub use super::retro_pass::retro_pass_reward;

pub mod retro_pass {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::activity::tables::dictionary;
    use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
    use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
    use dtnext_rules_core::tables::{
        ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, RETRO_ACT_LIST, RETRO_STAGE_LIST, RETRO_TABLE,
    };

    use crate::act9d0::{self, retro_pass::HISTORY};

    /// 有效权限需有逐关首通来源记录，发奖与消费权限在同一候选状态完成。
    pub fn retro_pass_reward(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        retro_id: &str,
        activity_id: &str,
    ) -> RuleResult<Vec<GrantedItem>> {
        if retro_id.is_empty() || activity_id.is_empty() {
            return Ok(Vec::new());
        }
        // get() 的对象解析失败可能消费坏分区原始缓冲；只读复制原字节后校验。
        let mut bytes = Vec::new();
        if !state.append_partition_json("retro", &mut bytes) {
            return Ok(Vec::new());
        }
        let value: serde_json::Value = dtnext_json::from_slice(&bytes)
            .map_err(|_| RuleError::internal("retro partition JSON is malformed"))?;
        let object = value.as_object().or_internal("retro partition root must be an object")?;
        let permissions = some_or!(object.get("rewardPerm"), return Ok(Vec::new()));
        let permissions = permissions.as_array().or_internal("retro.rewardPerm must be a string array")?;
        RuleError::internal_if(
            permissions.iter().any(|value| !value.is_string()),
            "retro.rewardPerm must contain only strings",
        )?;
        let permitted = permissions
            .iter()
            .any(|value| value.as_str() == Some(retro_id));
        if !permitted {
            return Ok(Vec::new());
        }
        let retro = some_or!(package.record(RETRO_TABLE, RETRO_ACT_LIST, retro_id), return Ok(Vec::new()));
        let linked = retro
            .list("LinkedActId")
            .is_some_and(|ids| (0..ids.len()).any(|index| ids.str(index) == Some(activity_id)));
        if !linked {
            return Ok(Vec::new());
        }
        let activity = some_or!(package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity_id), return Ok(Vec::new()));
        if activity.bool("IsReplicate") != Some(true)
            || !act9d0::is_activity(package, activity_id)
            || !act9d0::rewarding(package, activity_id, now)
        {
            return Ok(Vec::new());
        }
        if state
            .get_i64(&["dnExt", HISTORY, "claimed", activity_id])
            .is_some()
        {
            return Ok(Vec::new());
        }
        let unavailable = || {
            RuleError::internal(format!(
                "回溯补领奖励缺少首通来源或数量：{retro_id}/{activity_id}"
            ))
        };
        let start = activity.i64("StartTime").ok_or_else(unavailable)?;
        let coin = act9d0::token(package, activity_id).ok_or_else(unavailable)?;
        let stages = state
            .get(&["dnExt", HISTORY, "stages", retro_id])
            .ok_or_else(unavailable)?;
        let stages = stages.as_object().ok_or_else(unavailable)?;
        let mut bundles = Vec::new();
        let mut total = 0i64;
        for (stage, ts) in stages {
            let ts = ts
                .as_i64()
                .filter(|&ts| ts < start)
                .ok_or_else(unavailable)?;
            if act9d0::retro_id(package, stage, ts) != Some(retro_id) {
                return Err(unavailable());
            }
            if let Some(count) = act9d0::first_coin_count(package, activity_id, stage) {
                total = total.checked_add(count).ok_or_else(unavailable)?;
                let furniture =
                    supplemental_furniture(package, activity_id, stage).ok_or_else(unavailable)?;
                bundles.extend(furniture.into_iter().map(|id| RewardBundle::new(id, 1, "FURN")));
            } else if act9d0::coin_display(package, activity_id, stage).is_none_or(|(first, _)| first) {
                return Err(unavailable());
            }
        }
        if total == 0 {
            return Err(unavailable());
        }
        bundles.push(RewardBundle::new(coin, total, "ACTIVITY_ITEM"));

        let mut draft = state.fork();
        let items = crate::grant::grant_rewards(&mut draft, Some(package), now, &bundles)?;
        if items.len() != bundles.len() {
            return Err(unavailable());
        }
        let remaining = permissions
            .iter()
            .filter(|item| item.as_str() != Some(retro_id))
            .cloned()
            .collect();
        draft.set_value(&["retro", "rewardPerm"], Value::Array(remaining))?;
        draft.set_i64(&["dnExt", HISTORY, "claimed", activity_id], now)?;
        *state = draft;
        Ok(items)
    }

    // The live and archived stage records independently declare their first-clear furniture.
    // As in normal first-clear settlement, one unambiguous furniture card is one item.
    fn first_clear_furniture(stage: dtnext_data::Record<'_>) -> Option<std::collections::BTreeSet<&str>> {
        let rewards = stage.table("StageDropInfo")?.list("DisplayDetailRewards")?;
        let mut furniture = std::collections::BTreeSet::new();
        for i in 0..rewards.len() {
            let reward = rewards.table(i)?;
            let drop = reward.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE)?;
            if !matches!(drop, "ONCE" | "COMPLETE") {
                continue;
            }
            if reward.enum_name("Type", ITEM_TYPE_ENUM)? == "FURN" {
                let id = reward.nonempty_str("Id")?;
                if !furniture.insert(id) {
                    return None;
                }
            }
        }
        Some(furniture)
    }

    fn supplemental_furniture<'a>(
        package: &'a Package,
        activity_id: &str,
        stage: &str,
    ) -> Option<Vec<&'a str>> {
        let live = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?;
        let live_zone = live.str("ZoneId")?;
        let edition = act9d0::detail(package, activity_id)?;
        if !dictionary(edition, "ZoneDescList").any(|(id, _)| id == live_zone) {
            return None;
        }
        let archived = package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage)?;
        let live = first_clear_furniture(live)?;
        let archived = first_clear_furniture(archived)?;
        Some(live.difference(&archived).copied().collect())
    }
}
