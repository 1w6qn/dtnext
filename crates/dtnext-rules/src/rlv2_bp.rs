//! 集成战略源石锭里程碑领奖（`/rlv2/battlePass/getReward`，切片 195）。
//!
//! 官方语义（抓包 `rlv2_battlePass_getReward_request267.json` / `..._response266.json`，
//! 参考实现 `D:/develop/DoctorateTs/app/game/modules/roguelike/battle-nav.ts:893-923`）：
//! **逐条处理、逐条跳过，没有整批失败**。请求 `{"theme":"rogue_2","rewards":["bp_level_165"]}`，
//! 响应 `items` 只含真正发放的条目（顺序=请求顺序），`playerDataDelta.modified.rlv2.outer.<theme>.bp`
//! 是全量 `{point, reward}`（point 不变、reward 为已领 id→1 的完整 map）。
//!
//! 逐条跳过规则（任一命中即跳过该条，不影响其它条）：
//! - 主题为空 / `rlv2.outer.<theme>` 不存在 / 该主题无 `bp`：整单返回空 items（200）；
//! - id 为空、批内重复（同 id 第二次起）、`bp.reward[id]` 已存在（幂等）；
//! - id 不在内容包 `Milestones`、`TokenNum` 缺失或非有限数、`bp.point < TokenNum`；
//! - `ItemID` 为空 / `ItemCount <= 0` / `ItemType` 无法映射为枚举名（fail-closed 只影响该条）。
//!
//! 不再有 400 分支（请求体解析失败由 net 层返回 400）；空 rewards / 全部跳过 → 200 + `items: []`，
//! 不改档、不写 WAL。
//!
//! 未覆盖 / WEAK：官方错误码与文案无抓包（本来就没有错误分支）；`bp.reward[id]` 以“键存在”判已领
//! （官方值恒 1）；`IsGoodPrize` / `IsGrandPrize` 只影响客户端展示，不参与校验。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::item::ITEM_TYPE_ENUM;
use crate::{GrantedItem, RuleError};

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";

/// 一次领奖的结果：主题、本次真正发放的物品、当前 `bp.point`、是否改档（决定是否写 WAL）。
#[derive(Debug, Clone)]
pub struct BattlePassRewardOutcome {
    pub theme: String,
    pub items: Vec<GrantedItem>,
    pub point: i64,
    /// 是否真的改了存档（发放了至少一条并写入 bp.reward）。
    pub changed: bool,
}

/// `Milestones` 行的 `TokenNum`：优先整数，回落 f32；非有限数返回 None（调用方跳过该条）。
fn token_num(row: &Record<'_>) -> Option<f64> {
    if let Some(value) = row.i64("TokenNum") {
        return Some(value as f64);
    }
    row.f32("TokenNum")
        .map(|value| value as f64)
        .filter(|value| value.is_finite())
}

/// 在 `Milestones` 里按 `Id` 找行（170 行量级，线性扫描足够）。
fn milestone_row<'a>(rows: &'a dtnext_data::List<'a>, id: &str) -> Option<Record<'a>> {
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
        if row.str("Id") == Some(id) {
            return Some(row);
        }
    }
    None
}

fn empty_outcome(theme: &str, point: i64) -> BattlePassRewardOutcome {
    BattlePassRewardOutcome {
        theme: theme.to_string(),
        items: Vec::new(),
        point,
        changed: false,
    }
}

/// `/rlv2/battlePass/getReward`：按主题逐条发放源石锭里程碑奖励（跳过非法/已领条目）。
pub fn get_battle_pass_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    theme: &str,
    rewards: &[String],
) -> Result<BattlePassRewardOutcome, RuleError> {
    let outer = state
        .get(&["rlv2", "outer", theme])
        .and_then(|value| value.as_object().cloned());
    let Some(outer) = outer else {
        return Ok(empty_outcome(theme, 0));
    };
    let bp = outer.get("bp").and_then(Value::as_object).cloned();
    let Some(bp) = bp else {
        return Ok(empty_outcome(theme, 0));
    };
    let point = bp
        .get("point")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if rewards.is_empty() {
        return Ok(empty_outcome(theme, point));
    }
    let Some(milestones) = package
        .record(RLV2_TABLE, RLV2_DETAILS, theme)
        .and_then(|detail| detail.list("Milestones"))
    else {
        return Ok(empty_outcome(theme, point));
    };

    let mut claimed: Map<String, Value> = bp
        .get("reward")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut items: Vec<GrantedItem> = Vec::new();
    let mut seen: Vec<&str> = Vec::with_capacity(rewards.len());
    let mut changed = false;
    for id in rewards {
        if id.is_empty() || seen.iter().any(|seen_id| *seen_id == id.as_str()) {
            continue;
        }
        seen.push(id.as_str());
        // 已领（幂等）：键存在即视为已领。
        if claimed.contains_key(id.as_str()) {
            continue;
        }
        let Some(row) = milestone_row(&milestones, id) else {
            continue;
        };
        let Some(token) = token_num(&row).filter(|value| value.is_finite()) else {
            continue;
        };
        if (point as f64) < token {
            continue;
        }
        let item_id = row.str("ItemID").unwrap_or("").to_string();
        let count = row.i64("ItemCount").unwrap_or(0);
        if item_id.is_empty() || count <= 0 {
            continue;
        }
        let Some(type_id) = row.i64("ItemType") else {
            continue;
        };
        let Some(item_type) = package.enum_name(ITEM_TYPE_ENUM, type_id).map(str::to_string) else {
            continue;
        };
        let bundle = RewardBundle::new(item_id, count, item_type);
        let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(&bundle))?;
        items.extend(granted);
        claimed.insert(id.clone(), json!(1));
        changed = true;
    }

    if changed {
        let mut bp_after = bp;
        bp_after.insert("reward".into(), Value::Object(claimed));
        bp_after.insert("point".into(), json!(point));
        let mut outer_after = outer;
        outer_after.insert("bp".into(), Value::Object(bp_after));
        state.set_value(&["rlv2", "outer", theme], Value::Object(outer_after))?;
    }

    tracing::info!(
        theme = theme,
        requested = rewards.len(),
        granted = items.len(),
        changed,
        "rlv2 battlePass getReward"
    );
    Ok(BattlePassRewardOutcome {
        theme: theme.to_string(),
        items,
        point,
        changed,
    })
}
