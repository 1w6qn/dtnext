//! 签到与形艺特辑共用的礼包展开、唯一物品与普通奖励发放。

use super::grant_reward;
use crate::{GrantedItem, RuleError};
use dtnext_data::{List, Package};
use dtnext_rules_core::gallery::{initialize, item_definition, leaf_definition};
use dtnext_rules_core::reward::{RewardBundle, RewardDecodeError};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_state::PlayerState;
use serde_json::json;

const MAX_PACK_DEPTH: usize = 8;

pub(crate) fn rewards_from_list(package: &Package, list: List<'_>) -> Result<Vec<RewardBundle>, RuleError> {
    let out = RewardBundle::try_from_list(package, list).map_err(|error| {
        RuleError::internal(match error {
            RewardDecodeError::InvalidRecord => "形艺奖励记录损坏",
            RewardDecodeError::MissingId => "形艺奖励 id 缺失",
            RewardDecodeError::InvalidCount => "形艺奖励数量无效",
            RewardDecodeError::InvalidType => "形艺奖励类型无效",
        })
    })?;
    if out.is_empty() {
        return Err(RuleError::internal("形艺奖励配置为空"));
    }
    Ok(out)
}

fn expand_reward(
    package: &Package,
    reward: &RewardBundle,
    depth: usize,
    out: &mut Vec<RewardBundle>,
) -> Result<(), RuleError> {
    if depth > MAX_PACK_DEPTH || reward.count <= 0 || reward.count > i32::MAX as i64 || reward.id.is_empty() {
        return Err(RuleError::internal("形艺奖励数量或礼包嵌套无效"));
    }
    if reward.item_type != "ITEM_PACK" {
        out.push(reward.clone());
        return Ok(());
    }
    let contents = package
        .record(ITEM_TABLE, "ItemPackInfos", &reward.id)
        .and_then(|record| record.list("Content"))
        .ok_or_else(|| RuleError::internal(format!("缺少形艺礼包内容：{}", reward.id)))?;
    for mut nested in rewards_from_list(package, contents)? {
        nested.count = nested
            .count
            .checked_mul(reward.count)
            .ok_or_else(|| RuleError::internal("形艺礼包内容数量溢出"))?;
        expand_reward(package, &nested, depth + 1, out)?;
    }
    Ok(())
}

pub(crate) fn grant_bundles(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut expanded = Vec::new();
    for reward in rewards {
        expand_reward(package, reward, 0, &mut expanded)?;
    }
    let mut granted = Vec::new();
    for reward in expanded {
        match reward.item_type.as_str() {
            "MAGAZINE_LEAF" | "STICKER" => {
                grant_gallery_item(state, Some(package), now, &reward)?;
            }
            _ => {
                if !grant_reward(state, Some(package), now, &reward)? {
                    return Err(RuleError::internal("形艺奖励未实际发放"));
                }
            }
        }
        dtnext_rules_core::reward::merge_item(
            &mut granted,
            GrantedItem {
                id: reward.id,
                count: reward.count,
                ty: reward.item_type,
            },
        );
    }
    Ok(granted)
}

/// 发放本域奖励中的特辑封面与收藏贴；不支持的类型返回 false。
/// 重复唯一物品不重置 getTs/version 或收藏贴获得时间。
fn grant_gallery_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &crate::RewardBundle,
) -> Result<bool, RuleError> {
    if !matches!(reward.item_type.as_str(), "MAGAZINE_LEAF" | "STICKER") {
        return Ok(false);
    }
    if reward.count != 1 {
        return Err(RuleError::internal("特辑封面和收藏贴是唯一物品"));
    }
    let package = package.ok_or_else(|| RuleError::internal("形艺唯一物品发放缺少内容包"))?;
    let mut draft = state.fork();
    initialize(&mut draft)?;
    match reward.item_type.as_str() {
        "MAGAZINE_LEAF" => {
            leaf_definition(package, &reward.id, now)?;
            if draft.get(&["gallery", "leafMap", &reward.id]).is_none() {
                draft.set_value(
                    &["gallery", "leafMap", &reward.id],
                    json!({
                        "leafId": reward.id, "decorList": [], "charSkin": null, "getTs": now, "version": 0,
                    }),
                )?;
            }
        }
        "STICKER" => {
            if item_definition(package, "STICKER", &reward.id).is_none() {
                return Err(RuleError::internal("形艺收藏贴配置无效"));
            }
            if draft.get(&["gallery", "stickerMap", &reward.id]).is_none() {
                draft.set_i64(&["gallery", "stickerMap", &reward.id], now)?;
            }
        }
        _ => unreachable!(),
    }
    *state = draft;
    Ok(true)
}
