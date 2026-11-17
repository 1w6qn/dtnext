//! V2 领奖的严格入口；旧命令 WAL 必须继续走冻结的 legacy 实现。
//!
//! 先在隔离状态中完成整批节点核验、数量检查和发奖，全部成功才替换调用方状态。
//! 显式空奖励数组是合法定义；缺字段、坏条目与不支持的类型都不能消费 READY。
//! 本域礼包走数字消耗品实例；干员奖励尚无本域内容与协议明细证据，明确拒绝。

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    child, json_str, map_stage_type, read_crisis_v2, store_crisis_v2, CrisisEmptyOutcome,
    CrisisTables, CRISIS_V2_STATE_CLAIMED, CRISIS_V2_STATE_READY,
};
use crate::ext::{ext_get, ext_set_i64};
use crate::grant::{grant_rewards, merge_item, RewardBundle};
use crate::{GrantedItem, RuleError};

const COIN_TYPE: &str = "CRS_SHOP_COIN_V2";
const COIN_ID: &str = "CRISIS_SHOP_COIN_V2";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MissionKind {
    RunePack,
    Challenge,
    Treasure,
}

impl MissionKind {
    fn parse(mission: &Value) -> Option<Self> {
        match mission.get("type")? {
            Value::Number(number) => match number.as_i64()? {
                0 => Some(Self::RunePack),
                1 => Some(Self::Challenge),
                2 => Some(Self::Treasure),
                _ => None,
            },
            Value::String(name) => match name.as_str() {
                "RUNEPACK" => Some(Self::RunePack),
                "CHALLENGE" => Some(Self::Challenge),
                "TREASURE" => Some(Self::Treasure),
                _ => None,
            },
            _ => None,
        }
    }

    fn state_key(self) -> &'static str {
        match self {
            Self::RunePack => "runePack",
            Self::Challenge => "challenge",
            Self::Treasure => "reward",
        }
    }

    fn definition_key(self) -> &'static str {
        match self {
            Self::RunePack => "bagDataMap",
            Self::Challenge => "challengeNodeDataMap",
            Self::Treasure => "rewardNodeDataMap",
        }
    }
}

fn invalid_reward() -> RuleError {
    RuleError::internal("危机合约 V2 奖励定义缺失、无效或暂不支持")
}

/// 只接受发奖管线有明确存储语义的类型，不能落到未知类型的 inventory 兜底分支。
fn direct_reward_type(ty: &str) -> bool {
    crate::item::status_field(ty).is_some()
        || crate::item::is_consumable_type(ty)
        || matches!(
            ty,
            COIN_TYPE
                | "MATERIAL"
                | "CARD_EXP"
                | "ACTIVITY_COIN"
                | "ACTIVITY_ITEM"
                | "PLOT_ITEM"
                | "TKT_GACHA_PRSV"
                | "EPGS_COIN"
                | "REP_COIN"
                | "VOUCHER_FULL_POTENTIAL"
                | "SO_CHAR_EXP"
                | "AP_GAMEPLAY"
                | "FURN"
                | "CHAR_SKIN"
                | "HOME_BACKGROUND"
                | "PLAYER_AVATAR"
        )
}

fn decode_reward(
    value: &Value,
    package: Option<&Package>,
    out: &mut Vec<RewardBundle>,
) -> Result<(), RuleError> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(invalid_reward)?;
    let count = value
        .get("count")
        .and_then(Value::as_i64)
        .filter(|count| *count > 0)
        .ok_or_else(invalid_reward)?;
    let ty = match value.get("type") {
        Some(Value::String(name)) => name.as_str(),
        Some(Value::Number(number)) => number
            .as_i64()
            .and_then(|value| {
                package.and_then(|pkg| pkg.enum_name(crate::item::ITEM_TYPE_ENUM, value))
            })
            .ok_or_else(invalid_reward)?,
        _ => return Err(invalid_reward()),
    };
    append_reward(RewardBundle::new(id, count, ty), package, 0, out)
}

/// 收藏包必须完整展开；公共发奖函数会跳过坏的内容行，因此不能直接交给它消费节点。
fn append_reward(
    reward: RewardBundle,
    package: Option<&Package>,
    depth: usize,
    out: &mut Vec<RewardBundle>,
) -> Result<(), RuleError> {
    if depth > 8 || out.len() >= 4096 {
        return Err(invalid_reward());
    }
    if reward.item_type == "UNI_COLLECTION" {
        let package = package.ok_or_else(invalid_reward)?;
        let list = package
            .record("item_table", "UniCollectionInfo", &reward.id)
            .and_then(|row| row.list("UniqueItem"))
            .filter(|list| !list.is_empty())
            .ok_or_else(invalid_reward)?;
        for index in 0..list.len() {
            let row = list.table(index).ok_or_else(invalid_reward)?;
            let id = row
                .str("Id")
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(invalid_reward)?;
            let count = row
                .i64("Count")
                .filter(|count| *count > 0)
                .and_then(|count| count.checked_mul(reward.count))
                .ok_or_else(invalid_reward)?;
            let ty = row
                .i64("Type")
                .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
                .ok_or_else(invalid_reward)?;
            append_reward(
                RewardBundle::new(id, count, ty),
                Some(package),
                depth + 1,
                out,
            )?;
        }
        return Ok(());
    }
    if reward.item_type == "CHAR" {
        return Err(RuleError::internal("危机合约 V2 暂不支持干员奖励"));
    }
    if !direct_reward_type(&reward.item_type)
        || ((reward.item_type == COIN_TYPE) != (reward.id == COIN_ID))
    {
        return Err(invalid_reward());
    }
    out.push(reward);
    Ok(())
}

fn node_rewards(
    kind: MissionKind,
    node: &Value,
    package: Option<&Package>,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = Vec::new();
    match kind {
        MissionKind::Challenge => {
            let list = node
                .get("rewardList")
                .and_then(Value::as_array)
                .ok_or_else(invalid_reward)?;
            for entry in list {
                decode_reward(
                    entry.get("reward").ok_or_else(invalid_reward)?,
                    package,
                    &mut rewards,
                )?;
            }
        }
        MissionKind::RunePack => {
            let list = node
                .get("slotPackRewards")
                .and_then(Value::as_array)
                .ok_or_else(invalid_reward)?;
            for entry in list {
                decode_reward(entry, package, &mut rewards)?;
            }
        }
        MissionKind::Treasure => decode_reward(
            node.get("reward").ok_or_else(invalid_reward)?,
            package,
            &mut rewards,
        )?,
    }
    Ok(rewards)
}

/// 当前四季唯一的消耗品奖励是模组数据整合块；只支持这个已核对的永久礼包。
///
/// 实际包 7b477e… / 690cf0… 的 ITEM_PACK=63、PackId 与内容配置一致，
/// ItemTimeLimit 没有本物品，危机奖励节点也没有来源期限字段。已有永久消耗品以
/// 数字实例 + ts=-1 表示；未获得本礼包同物品的官服实例样本，因此不将此规则推广到别的礼包。
fn consumable_expiry(package: Option<&Package>, reward: &RewardBundle) -> Result<i64, RuleError> {
    let package = package.ok_or_else(invalid_reward)?;
    let item_type = package
        .record("item_table", "Items", &reward.id)
        .and_then(|item| item.i64("ItemType"))
        .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value));
    let pack = package.record("item_table", "ItemPackInfos", &reward.id);
    let timed_items = package
        .keys("item_table", "ItemTimeLimit")
        .ok_or_else(invalid_reward)?;
    if reward.item_type != "ITEM_PACK"
        || reward.id != "itempack_mod_4"
        || item_type != Some("ITEM_PACK")
        || !pack.is_some_and(|pack| {
            pack.str("PackId") == Some(reward.id.as_str())
                && pack.list("Content").is_some_and(|list| !list.is_empty())
        })
        || timed_items.iter().any(|id| id == &reward.id)
    {
        return Err(RuleError::internal(
            "危机合约 V2 消耗品缺少已核验的永久期限定义",
        ));
    }
    Ok(-1)
}

/// 同物品同到期复用最小数字实例，否则分配大于全消耗品最大 Int32 编号的新实例。
fn grant_consumable(
    state: &mut PlayerState,
    reward: &RewardBundle,
    expiry: i64,
) -> Result<(), RuleError> {
    if reward.count <= 0 || reward.count > i64::from(i32::MAX) {
        return Err(RuleError::internal("危机合约 V2 消耗品奖励数量无效"));
    }
    let item = reward.id.as_str();
    let mut existing: Option<(i32, String)> = None;
    let mut seen = BTreeSet::new();
    let keys = state.object_keys(&["consumable", item]);
    if keys.is_none() && state.contains(&["consumable", item]) {
        return Err(RuleError::internal("危机合约 V2 消耗品实例表无效"));
    }
    for key in keys.unwrap_or_default() {
        // 旧发奖产生的空键等历史记录没有可靠期限，不修复、不复用，也不把它当作编号。
        let Ok(id) = key.parse::<i32>() else {
            continue;
        };
        if !seen.insert(id) {
            return Err(RuleError::internal("危机合约 V2 消耗品实例编号重复"));
        }
        if state.get_i64(&["consumable", item, &key, "ts"]) == Some(expiry)
            && existing
                .as_ref()
                .map(|(previous, _)| id < *previous)
                .unwrap_or(true)
        {
            existing = Some((id, key));
        }
    }
    let key = if let Some((_, key)) = existing {
        key
    } else {
        let mut maximum = match ext_get(state, &["crisisV2", "consumableCursorV2"]) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|id| *id >= 0 && *id <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("危机合约 V2 消耗品实例游标无效"))?,
        };
        let items = state.object_keys(&["consumable"]);
        if items.is_none() && state.contains(&["consumable"]) {
            return Err(RuleError::internal("危机合约 V2 消耗品分区无效"));
        }
        for other in items.unwrap_or_default() {
            for key in state
                .object_keys(&["consumable", &other])
                .unwrap_or_default()
            {
                if let Ok(id) = key.parse::<i32>() {
                    maximum = maximum.max(i64::from(id));
                }
            }
        }
        let id = maximum
            .checked_add(1)
            .filter(|id| *id <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
        ext_set_i64(state, &["crisisV2", "consumableCursorV2"], id)?;
        let key = id.to_string();
        state.set_value(
            &["consumable", item, &key],
            json!({ "ts": expiry, "count": 0 }),
        )?;
        key
    };
    let count = state
        .get_i64(&["consumable", item, &key, "count"])
        .ok_or_else(|| RuleError::internal("危机合约 V2 消耗品实例数量缺失或无效"))?;
    let next = count
        .checked_add(reward.count)
        .filter(|next| count >= 0 && *next <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("危机合约 V2 消耗品实例数量溢出或无效"))?;
    state.set_i64(&["consumable", item, &key, "count"], next)?;
    Ok(())
}

/// 校验合并后的数量与加法，避免通用发奖管道的 saturating_add 静默截断奖励。
fn check_reward_capacity(
    state: &mut PlayerState,
    rewards: &[RewardBundle],
) -> Result<(), RuleError> {
    let mut totals: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut balances: BTreeMap<Vec<String>, i64> = BTreeMap::new();
    for reward in rewards {
        let total = totals
            .entry((reward.id.clone(), reward.item_type.clone()))
            .or_default();
        *total = total.checked_add(reward.count).ok_or_else(invalid_reward)?;
        let ty = reward.item_type.as_str();
        let id = reward.id.as_str();
        let path = if let Some(field) = crate::item::status_field(ty) {
            vec!["status", field]
        } else if ty == "FURN" {
            vec!["building", "furniture", id, "count"]
        } else if crate::item::is_consumable_type(ty) {
            // 本域消耗品走下方真实实例入口，数量上限由选中的实例统一核验。
            continue;
        } else if matches!(
            ty,
            COIN_TYPE | "CHAR_SKIN" | "PLAYER_AVATAR" | "HOME_BACKGROUND" | "AP_GAMEPLAY"
        ) {
            continue;
        } else {
            vec!["inventory", id]
        };
        let total = balances
            .entry(path.into_iter().map(str::to_string).collect())
            .or_default();
        *total = total.checked_add(reward.count).ok_or_else(invalid_reward)?;
    }
    for (path, count) in balances {
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let current = state.get_i64(&path).unwrap_or(0);
        if current.checked_add(count).is_none() {
            return Err(RuleError::internal("危机合约 V2 奖励库存溢出"));
        }
    }
    Ok(())
}

/// /crisisV2/confirmMissions：静态节点存在、奖励完整且发货成功后才提交 READY → CLAIMED。
///
/// 同批按任务类型和 id 去重；未知/未达成/已领取任务保持幂等。已达成节点的坏奖励使整批失败。
pub fn v2_confirm_missions(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    map_id: Option<&str>,
    missions: &Value,
) -> Result<CrisisEmptyOutcome, RuleError> {
    let mut outcome = CrisisEmptyOutcome::default();
    let map_id = map_id.unwrap_or("").trim();
    let Some(list) = missions.as_array().filter(|list| !list.is_empty()) else {
        return Ok(outcome);
    };
    let Some(info) = tables.v2_info() else {
        return Ok(outcome);
    };
    let season_id = tables.v2_season_id();
    if season_id.is_empty() || map_id.is_empty() {
        return Ok(outcome);
    }
    let permanent = match map_stage_type(info, map_id) {
        Some("PERMANENT") => true,
        Some("TEMPORARY") => false,
        _ => return Ok(outcome),
    };
    let Some(detail) = child(info, "mapDetailDataMap").and_then(|map| child(map, map_id)) else {
        return Ok(outcome);
    };
    let mut next = state.fork();
    let mut root = read_crisis_v2(&mut next);
    let Some(season) = root
        .get_mut("seasons")
        .and_then(|seasons| seasons.get_mut(&season_id))
    else {
        return Ok(outcome);
    };
    let record = if permanent {
        season.get_mut("permanent")
    } else {
        season
            .get_mut("temporary")
            .and_then(|temporary| temporary.get_mut(map_id))
    };
    let Some(record) = record else {
        return Ok(outcome);
    };
    let mut seen = BTreeSet::new();
    let mut rewards = Vec::new();
    for mission in list {
        let id = json_str(mission, "id");
        let Some(kind) = MissionKind::parse(mission) else {
            continue;
        };
        if id.is_empty()
            || (!permanent && kind != MissionKind::Challenge)
            || !seen.insert((kind, id))
        {
            continue;
        }
        // 存档中的 READY 不是静态节点存在的凭证，不能先迁移状态再尝试找奖励。
        let Some(node) = child(detail, kind.definition_key()).and_then(|nodes| nodes.get(id))
        else {
            continue;
        };
        let Some(entry) = record
            .get_mut(kind.state_key())
            .and_then(|entries| entries.get_mut(id))
        else {
            continue;
        };
        let ready = if kind == MissionKind::Treasure {
            entry.get("state").and_then(Value::as_i64) == Some(CRISIS_V2_STATE_READY)
        } else {
            entry.as_i64() == Some(CRISIS_V2_STATE_READY)
        };
        if !ready {
            continue;
        }
        rewards.extend(node_rewards(kind, node, package)?);
        if kind == MissionKind::Treasure {
            entry["state"] = json!(CRISIS_V2_STATE_CLAIMED);
        } else {
            *entry = json!(CRISIS_V2_STATE_CLAIMED);
        }
        outcome.changed = true;
    }
    if !outcome.changed {
        return Ok(outcome);
    }
    check_reward_capacity(&mut next, &rewards)?;
    let mut coin = 0i64;
    let mut others = Vec::new();
    for reward in rewards {
        if reward.item_type == COIN_TYPE {
            coin = coin
                .checked_add(reward.count)
                .ok_or_else(|| RuleError::internal("危机合约 V2 商店币奖励溢出"))?;
        } else {
            others.push(reward);
        }
    }
    if coin > 0 {
        let current = root
            .get("shop")
            .filter(|shop| shop.is_object())
            .ok_or_else(|| RuleError::internal("危机合约 V2 商店状态无效"))?
            .get("coin");
        let current = match current {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|count| *count >= 0)
                .ok_or_else(|| RuleError::internal("危机合约 V2 商店币余额无效"))?,
        };
        root["shop"]["coin"] = json!(current
            .checked_add(coin)
            .ok_or_else(|| RuleError::internal("危机合约 V2 商店币余额溢出"))?);
        outcome.items.push(GrantedItem {
            id: COIN_ID.to_string(),
            count: coin,
            ty: COIN_TYPE.to_string(),
        });
    }
    store_crisis_v2(&mut next, &root)?;
    for reward in others {
        if crate::item::is_consumable_type(&reward.item_type) {
            let expiry = consumable_expiry(package, &reward)?;
            grant_consumable(&mut next, &reward, expiry)?;
            merge_item(
                &mut outcome.items,
                GrantedItem {
                    id: reward.id,
                    count: reward.count,
                    ty: reward.item_type,
                },
            );
            continue;
        }
        let granted = grant_rewards(&mut next, package, now, std::slice::from_ref(&reward))?;
        if !matches!(granted.as_slice(), [item] if item.id == reward.id
            && item.ty == reward.item_type && item.count == reward.count)
        {
            return Err(RuleError::internal("危机合约 V2 奖励未完整发放"));
        }
        for item in granted {
            merge_item(&mut outcome.items, item);
        }
    }
    *state = next;
    Ok(outcome)
}
