//! 回溯（retro）域：事相结晶解锁插曲、回溯轨迹奖励、复刻通关奖励补领。
//!
//! 依据官方 retro_table 与客户端 Retro* DTO / StageDataUtil / ItemUtil：
//! - unlockRetroBlock：只允许官方已开放块，消耗 RetroUnlockCost 个事相结晶并置 locked=0/open=1；
//! - getRetroTrailReward：按 retro_table.RetroTrailList[retroId].TrailRewardList 找奖励，
//!   普通关二/三星计 2/3，突袭关完成计 1；PLAYED 不计星。校验开放时间、块开放与唯一奖励余量，
//!   已领（兼容数字与布尔标记）幂等；
//! - getRetroPassReward：按原生待领权限、关联复刻与活动时间校验；缺失权威奖励内容时保留权限。
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::grant::RewardBundle;
use crate::item::{item_type_name, ITEM_TYPE_ENUM};
use crate::{GrantedItem, RuleError};

/// 回溯表名。
pub const RETRO_TABLE: &str = "retro_table";
/// 回溯表根记录类名（顶层标量：InitRetroCoin / RetroCoinPerWeek / RetroUnlockCost 等）。
pub const RETRO_ROOT_CLASS: &str = "clz_Torappu_RetroStageTable";
/// 轨迹奖励容器字段。
pub const RETRO_TRAIL_LIST: &str = "RetroTrailList";
/// 官方回溯块容器。
const RETRO_ACT_LIST: &str = "RetroActList";

const DEFAULT_UNLOCK_COST: i64 = 1;

/// 解锁插曲的结果。
#[derive(Debug, Clone)]
pub struct RetroUnlockOutcome {
    pub unlocked: bool,
    pub coin: i64,
}

/// 读解锁成本（缺表回退 1）。
pub fn retro_unlock_cost(package: &Package) -> i64 {
    package
        .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
        .and_then(|root| root.i64("RetroUnlockCost"))
        .map(|v| v.max(0))
        .unwrap_or(DEFAULT_UNLOCK_COST)
}

/// 解锁一个回溯插曲（消耗事相结晶）。
pub fn unlock_retro_block(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
) -> Result<RetroUnlockOutcome, RuleError> {
    let available = package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|record| record.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start);
    if !available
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
            coin: state.get_i64(&["retro", "coin"]).unwrap_or(0),
        });
    }
    if retro_id == crate::act46side::battle::RETRO {
        crate::act46side::refresh(state, package, now, None)?;
    }
    let open = flag(state, &["retro", "block", retro_id, "open"]);
    let coin = state.get_i64(&["retro", "coin"]).unwrap_or(0);
    if open {
        return Ok(RetroUnlockOutcome {
            unlocked: false,
            coin,
        });
    }
    let cost = retro_unlock_cost(package);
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

/// 官方 DTO 的 bool 在旧档中也可能以 0/1 保存；读取两种形态以免重复扣费或发奖。
pub(crate) fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
    match state.get(path) {
        Some(serde_json::Value::Bool(value)) => value,
        Some(serde_json::Value::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
        _ => false,
    }
}

/// 官方 StageList 中 NORMAL 最高 3 星、FOUR_STAR 最高 1 星；失败过的 PLAYED=1 不计星。
fn stage_stars(state: &mut PlayerState, package: &Package, stage_id: &str) -> i64 {
    let progress = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    if progress < 2 {
        return 0;
    }
    let Some(stage) = package.record(RETRO_TABLE, "StageList", stage_id) else {
        return 0;
    };
    if stage.bool("IsStoryOnly").unwrap_or(false)
        || stage.i64("AppearanceStyle").unwrap_or(0) == 3
    {
        return 0;
    }
    match stage.i64("Difficulty").unwrap_or(0) {
        1 => progress.min(3),
        2 => 1,
        _ => 0,
    }
}

/// 取轨迹奖励定义：(starCount, itemId, count, typeName)。
fn trail_reward(
    package: &Package,
    retro_id: &str,
    reward_id: &str,
) -> Option<(i64, String, i64, String)> {
    let record = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id)?;
    let list = record.list("TrailRewardList")?;
    for i in 0..list.len() {
        let Some(item) = list.table(i) else { continue };
        if item.str("TrailRewardId") != Some(reward_id) {
            continue;
        }
        let star = item.i64("StarCount").unwrap_or(0).max(0);
        let reward = item.table("RewardItem")?;
        let id = reward.str("Id")?.to_string();
        let count = reward.i64("Count").unwrap_or(1).max(1);
        let ty_num = reward.i64("Type").unwrap_or(0);
        let ty = item_type_name(package, &id)
            .or_else(|| {
                package
                    .enum_name(ITEM_TYPE_ENUM, ty_num)
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "MATERIAL".to_string());
        return Some((star, id, count, ty));
    }
    None
}

/// 读轨迹关卡列表（retro_table.RetroTrailList[retroId].StageList）。
fn trail_stages(package: &Package, retro_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(record) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id) else {
        return out;
    };
    if let Some(list) = record.list("StageList") {
        for i in 0..list.len() {
            if let Some(stage) = list.str(i) {
                out.push(stage.to_string());
            }
        }
    }
    out
}

/// 唯一物品上限。该标量字典必须遍历根向量，不能把索引偏移当成记录或整数值。
fn unique_item_cap(package: &Package, item_id: &str) -> Option<i64> {
    let list = package
        .root_record("item_table", "clz_Torappu_InventoryData")?
        .list("UniqueInfo")?;
    for index in 0..list.len() {
        let Some(record) = list.table(index) else {
            continue;
        };
        if record.str("Key") == Some(item_id) {
            return Some(record.i64("Value").unwrap_or(0).max(0));
        }
    }
    None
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
) -> Vec<RewardBundle> {
    match reward.item_type.as_str() {
        "CHAR" if owns_char(state, &reward.id) => return Vec::new(),
        "CHAR_SKIN" if flag(state, &["skin", "characterSkins", &reward.id]) => return Vec::new(),
        "UNI_COLLECTION" => {
            let Some(list) = package
                .record("item_table", "UniCollectionInfo", &reward.id)
                .and_then(|record| record.list("UniqueItem"))
            else {
                return Vec::new();
            };
            let mut bundles = Vec::new();
            for index in 0..list.len() {
                let Some(item) = list.table(index) else {
                    return Vec::new();
                };
                let Some(id) = item.str("Id") else {
                    return Vec::new();
                };
                let Some(ty) = item
                    .i64("Type")
                    .and_then(|ty| package.enum_name(ITEM_TYPE_ENUM, ty))
                else {
                    return Vec::new();
                };
                // 当前官方全部收藏包均为家具；新类型需要明确其持有量口径后再放行。
                if ty != "FURN" {
                    return Vec::new();
                }
                let target = item
                    .i64("Count")
                    .unwrap_or(0)
                    .max(0)
                    .saturating_mul(reward.count)
                    .min(9999);
                let target = unique_item_cap(package, id).map_or(target, |cap| target.min(cap));
                let owned = state
                    .get_i64(&["building", "furniture", id, "count"])
                    .unwrap_or(0)
                    .max(0);
                let count = target.saturating_sub(owned);
                if count > 0 {
                    bundles.push(RewardBundle::new(id, count, ty));
                }
            }
            return bundles;
        }
        "FURN" => {
            if let Some(cap) = unique_item_cap(package, &reward.id) {
                let owned = state
                    .get_i64(&["building", "furniture", &reward.id, "count"])
                    .unwrap_or(0)
                    .max(0);
                reward.count = reward.count.min(cap.saturating_sub(owned));
            }
        }
        _ => {}
    }
    if reward.count <= 0 {
        Vec::new()
    } else {
        vec![reward]
    }
}

pub(crate) fn grant_restore_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: RewardBundle,
) -> Result<Vec<GrantedItem>, RuleError> {
    let ranks = (reward.item_type == crate::char_ops::FULL_POTENTIAL_VOUCHER
        && reward.count > 0)
        .then(|| crate::depot::full_potential_target(state, Some(package), &reward.id, None))
        .flatten()
        .and_then(|inst| crate::char_ops::potential_ranks(state, package, inst));
    let items = if ranks.is_some_and(|(current, maximum)| current >= maximum) {
        // 获得时已满潜的私人信件立即启封，信物和原有仓库余额保持原样。
        vec![GrantedItem {
            id: reward.id,
            count: reward.count,
            ty: reward.item_type,
        }]
    } else {
        let bundles = trail_reward_bundles(state, package, reward);
        crate::grant::grant_rewards(state, Some(package), now, &bundles)?
    };
    if !items.is_empty() && ranks.is_some_and(|(current, _)| current > 0) {
        crate::medal_progress::record_full_potential_overflow(state, package, now)?;
    }
    Ok(items)
}

/// 领取一个回溯轨迹奖励；未达标/已领/未知奖励回空列表。
pub fn retro_trail_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
    reward_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(act) = package.record(RETRO_TABLE, RETRO_ACT_LIST, retro_id) else {
        return Ok(Vec::new());
    };
    let Some(trail) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id) else {
        return Ok(Vec::new());
    };
    if !act.bool("HaveTrail").unwrap_or(false)
        || [
            act.i64("StartTime"),
            act.i64("TrailStartTime"),
            trail.i64("TrailStartTime"),
        ]
        .iter()
        .any(|start| !start.is_some_and(|start| start > 0 && now >= start))
        || !flag(state, &["retro", "block", retro_id, "open"])
    {
        return Ok(Vec::new());
    }
    let Some((star_need, item_id, count, ty)) = trail_reward(package, retro_id, reward_id) else {
        return Ok(Vec::new());
    };
    if star_need > 0 {
        let mut stars: i64 = 0;
        for stage in trail_stages(package, retro_id) {
            stars += stage_stars(state, package, &stage);
        }
        if stars < star_need {
            return Ok(Vec::new());
        }
    }
    let path = ["retro", "trail", retro_id, reward_id];
    if flag(state, &path) {
        return Ok(Vec::new());
    }
    // 家具包已按唯一物品缺额展开，响应 items 与实际发放条目保持一致。
    let items = grant_restore_reward(state, package, now, RewardBundle::new(item_id, count, ty))?;
    if items.is_empty() {
        return Ok(Vec::new());
    }
    state.set_i64(&path, 1)?;
    Ok(items)
}

/// 历史复刻通关奖励补领；不是 battle pass，rewardPerm 也不是已领奖记录。
pub fn retro_pass_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
    activity_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    crate::retro_pass::retro_pass_reward(state, package, now, retro_id, activity_id)
}

/// 历史 WAL 回放使用本轮修改前的精确规则，避免新校验改变既有日志语义。
pub mod legacy {
    //! 回溯（retro）域：事相结晶解锁插曲、回溯轨迹奖励、通行证奖励。
    //!
    //! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/retro/retro-manager.ts：
    //! - unlockRetroBlock：消耗 RetroUnlockCost 个事相结晶（retro.coin），把块置 locked=0/open=1；
    //!   未知块、已解锁、结晶不足均拒绝（响应 result=1，不写档）；
    //! - getRetroTrailReward：按 retro_table.RetroTrailList[retroId].TrailRewardList 找奖励，
    //!   用「StageList 各关 dungeon.stages[stageId].state 之和（单关封顶 3 星）」校验 StarCount 门槛，
    //!   已领（retro.trail[retroId][rewardId] 非 0）幂等；
    //! - getRetroPassReward：官方内容包没有 retroData.rewards 这份手工数据，恒回空列表（已知缺口）。
    use dtnext_data::Package;
    use dtnext_state::PlayerState;

    use crate::grant::RewardBundle;
    use crate::item::{item_type_name, ITEM_TYPE_ENUM};
    use crate::{GrantedItem, RuleError};

    /// 回溯表名。
    pub const RETRO_TABLE: &str = "retro_table";
    /// 回溯表根记录类名（顶层标量：InitRetroCoin / RetroCoinPerWeek / RetroUnlockCost 等）。
    pub const RETRO_ROOT_CLASS: &str = "clz_Torappu_RetroStageTable";
    /// 轨迹奖励容器字段。
    pub const RETRO_TRAIL_LIST: &str = "RetroTrailList";

    const DEFAULT_UNLOCK_COST: i64 = 1;

    /// 解锁插曲的结果。
    #[derive(Debug, Clone)]
    pub struct RetroUnlockOutcome {
        pub unlocked: bool,
        pub coin: i64,
    }

    /// 读解锁成本（缺表回退 1）。
    pub fn retro_unlock_cost(package: &Package) -> i64 {
        package
            .root_record(RETRO_TABLE, RETRO_ROOT_CLASS)
            .and_then(|root| root.i64("RetroUnlockCost"))
            .map(|v| v.max(0))
            .unwrap_or(DEFAULT_UNLOCK_COST)
    }

    /// 解锁一个回溯插曲（消耗事相结晶）。
    pub fn unlock_retro_block(
        state: &mut PlayerState,
        package: &Package,
        retro_id: &str,
    ) -> Result<RetroUnlockOutcome, RuleError> {
        if retro_id.is_empty() || !state.contains(&["retro", "block", retro_id]) {
            return Ok(RetroUnlockOutcome {
                unlocked: false,
                coin: state.get_i64(&["retro", "coin"]).unwrap_or(0),
            });
        }
        let open = state
            .get_i64(&["retro", "block", retro_id, "open"])
            .unwrap_or(0);
        let coin = state.get_i64(&["retro", "coin"]).unwrap_or(0);
        if open == 1 {
            return Ok(RetroUnlockOutcome {
                unlocked: false,
                coin,
            });
        }
        let cost = retro_unlock_cost(package);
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
        Ok(RetroUnlockOutcome {
            unlocked: true,
            coin: left,
        })
    }

    /// 读某关星级（dungeon.stages[stageId].state，缺省 0，封顶 3）。
    fn stage_stars(state: &mut PlayerState, stage_id: &str) -> i64 {
        state
            .get_i64(&["dungeon", "stages", stage_id, "state"])
            .unwrap_or(0)
            .clamp(0, 3)
    }

    /// 取轨迹奖励定义：(starCount, itemId, count, typeName)。
    fn trail_reward(
        package: &Package,
        retro_id: &str,
        reward_id: &str,
    ) -> Option<(i64, String, i64, String)> {
        let record = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id)?;
        let list = record.list("TrailRewardList")?;
        for i in 0..list.len() {
            let Some(item) = list.table(i) else { continue };
            if item.str("TrailRewardId") != Some(reward_id) {
                continue;
            }
            let star = item.i64("StarCount").unwrap_or(0).max(0);
            let reward = item.table("RewardItem")?;
            let id = reward.str("Id")?.to_string();
            let count = reward.i64("Count").unwrap_or(1).max(1);
            let ty_num = reward.i64("Type").unwrap_or(0);
            let ty = item_type_name(package, &id)
                .or_else(|| {
                    package
                        .enum_name(ITEM_TYPE_ENUM, ty_num)
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| "MATERIAL".to_string());
            return Some((star, id, count, ty));
        }
        None
    }

    /// 读轨迹关卡列表（retro_table.RetroTrailList[retroId].StageList）。
    fn trail_stages(package: &Package, retro_id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let Some(record) = package.record(RETRO_TABLE, RETRO_TRAIL_LIST, retro_id) else {
            return out;
        };
        if let Some(list) = record.list("StageList") {
            for i in 0..list.len() {
                if let Some(stage) = list.str(i) {
                    out.push(stage.to_string());
                }
            }
        }
        out
    }

    /// 领取一个回溯轨迹奖励；未达标/已领/未知奖励回空列表。
    pub fn retro_trail_reward(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        retro_id: &str,
        reward_id: &str,
    ) -> Result<Vec<GrantedItem>, RuleError> {
        let Some((star_need, item_id, count, ty)) = trail_reward(package, retro_id, reward_id) else {
            return Ok(Vec::new());
        };
        if star_need > 0 {
            let mut stars: i64 = 0;
            for stage in trail_stages(package, retro_id) {
                stars += stage_stars(state, &stage);
            }
            if stars < star_need {
                return Ok(Vec::new());
            }
        }
        let path = ["retro", "trail", retro_id, reward_id];
        if state.get_i64(&path).unwrap_or(0) != 0 {
            return Ok(Vec::new());
        }
        let bundle = RewardBundle::new(item_id.clone(), count, ty.clone());
        // 走 grant_rewards 而不是 grant_reward：UNI_COLLECTION 在响应里按内容物展开（16 条 FURN），
        // 与参考实现 `items:get` 的展开口径一致；其它类型等价于单条发放。
        let items =
            crate::grant::grant_rewards(state, Some(package), now, std::slice::from_ref(&bundle))?;
        if items.is_empty() {
            tracing::warn!(
                item = item_id.as_str(),
                ty = ty.as_str(),
                "retro trail reward: unsupported item type, reward not claimed"
            );
            return Ok(Vec::new());
        }
        state.set_i64(&path, 1)?;
        Ok(items)
    }

    /// 通行证奖励：官方内容包没有 retroData.rewards 数据源，恒回空列表。
    pub fn retro_pass_reward(
        _state: &mut PlayerState,
        _package: &Package,
        _now: i64,
        _retro_id: &str,
        _activity_id: &str,
    ) -> Result<Vec<GrantedItem>, RuleError> {
        Ok(Vec::new())
    }

}
