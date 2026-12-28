//! Special reward sources: activity ledgers and original gallery rewards continue to resolve separately.

pub(super) mod activity {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::activity::story_collection;
    use dtnext_rules_core::mission::collection;
    use crate::activities::shared::sidestory::SideStory;

    // 自走棋测试期只有批量发放会走活动积分账本。
    pub(in super::super) enum Receipt {
        Single,
        Batch,
    }

    #[track_caller]
    pub(in super::super) fn try_grant_points(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        reward: &RewardBundle,
        receipt: Receipt,
    ) -> RuleResult<Option<Vec<GrantedItem>>> {
        let Some(package) = package.filter(|_| reward.item_type == "ACTIVITY_ITEM" && reward.count > 0)
        else {
            return Ok(None);
        };
        let mut granted = match receipt {
            Receipt::Batch => crate::autochess_verify1::progression::grant_points(state, package, now, reward)?,
            Receipt::Single => None,
        };
        if granted.is_none() {
            granted = crate::multiplay_verify2::grant_points(state, package, now, reward)?;
        }
        if granted.is_none() {
            granted = crate::multiplay_v3::grant_points(state, package, now, reward)?;
        }
        // 自动里程碑已经通过通用发放入口记账，积分以封顶后的实际数量为准。
        if let Some(item) = granted.as_ref().and_then(|items| items.iter().find(|i| i.id == reward.id)) {
            state.record_rule("活动积分入账");
            state.record_grant(&item.id, &item.ty, item.count);
        }
        Ok(granted)
    }

    /// 活动明确拒绝发放时返回 Some(false)，不能继续写入背包。
    pub(in super::super) fn try_grant(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        reward: &RewardBundle,
    ) -> RuleResult<Option<bool>> {
        let id = reward.id.as_str();
        let ty = reward.item_type.as_str();
        if matches!(ty, "ACTIVITY_ITEM" | "ACT1VHALFIDLE_ITEM") && id.starts_with("act1vhalfidle_") {
            let package = some_or!(package, return Ok(Some(false)));
            return crate::halfidle::grant_activity_item(state, package, now, reward).map(Some);
        }
        if ty == "ITEM_PACK" && id == crate::halfidle::ELITE_PACK {
            let package = some_or!(package, return Ok(Some(false)));
            for item in crate::halfidle::elite_pack_contents(package, reward)? {
                if !crate::halfidle::grant_activity_item(state, package, now, &item)? {
                    return Err(RuleError::internal("次生预案精英进阶信物内容无法发放"));
                }
            }
            return Ok(Some(true));
        }
        if matches!(ty, "FLOAT_PARADE" | "ACTIVITY_ITEM") {
            if let Some(pkg) = package {
                if let Some(granted) = collection::grant_points(state, pkg, now, reward)? {
                    return Ok(Some(granted));
                }
            }
        }
        Ok(match ty {
            "ACTIVITY_ITEM" | "ACTIVITY_COIN" | "ET_STAGE"
                if crate::act3d0::grant_activity_item(state, package, now, reward)? => Some(true),
            "ACTIVITY_COIN" | "ACTIVITY_ITEM" if crate::act11d0::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if story_collection::grant_currency(state, package, reward)? => Some(true),
            "CHARM" => Some(crate::act12side::grant_charm(state, package, now, reward)?),
            "ACTIVITY_ITEM" if crate::act12side::grant_activity_item(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act13d5::grant_securities(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act24side::grant_activity_item(state, package, now, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act27side::event::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act45side::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act46side::currency::grant(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act13side::grant_activity_item(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act17side::grant_compass(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act19side::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_COIN" | "ACTIVITY_ITEM" | "ACT_CART_COMPONENT"
                if crate::act20side::grant_item(state, package, now, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act21side::economy::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act25side::grant_currency(state, reward)? => {
                Some(true)
            }
            "ACTIVITY_ITEM" if crate::act29side::grant_activity_item(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act32side::grant_currency(state, package, now, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act36side::grant_recipe(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act42side::economy::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act38side::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::act44side::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if SideStory::grant(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::multiplayer::interlock::grant_points(state, package, now, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::activity_checkin::year5::grant_currency(state, reward)? => Some(true),
            "ACTIVITY_ITEM" if crate::mainss::grant_currency(state, package, reward)? => Some(true),
            "ACTIVITY_COIN"
                if match package {
                    Some(package) => crate::default_activity::grant_currency(state, package, now, reward)?,
                    None => false,
                } =>
            {
                Some(true)
            }
            "ACTIVITY_ITEM" | "ACTIVITY_COIN"
                if match package {
                    Some(package) => crate::act9d0::grant_currency(state, package, now, reward)?,
                    None => false,
                } =>
            {
                Some(true)
            }
            _ => None,
        })
    }
}

pub(crate) mod gallery {
    use super::super::grant_reward;
    use dtnext_rules_core::prelude::*;
    use dtnext_data::List;
    use dtnext_rules_core::gallery::{initialize, item_definition, leaf_definition};
    use dtnext_rules_core::reward::RewardDecodeError;
    use dtnext_rules_core::tables::ITEM_TABLE;

    const MAX_PACK_DEPTH: usize = 8;

    pub(crate) fn rewards_from_list(package: &Package, list: List<'_>) -> RuleResult<Vec<RewardBundle>> {
        let out = RewardBundle::try_from_list(package, list).map_err(|error| {
            RuleError::internal(match error {
                RewardDecodeError::InvalidRecord => "形艺奖励记录损坏",
                RewardDecodeError::MissingId => "形艺奖励 id 缺失",
                RewardDecodeError::InvalidCount => "形艺奖励数量无效",
                RewardDecodeError::InvalidType => "形艺奖励类型无效",
            })
        })?;
        RuleError::internal_if(out.is_empty(), "形艺奖励配置为空")?;
        Ok(out)
    }

    fn expand_reward(
        package: &Package,
        reward: &RewardBundle,
        depth: usize,
        out: &mut Vec<RewardBundle>,
    ) -> RuleResult {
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
                .checked_mul(reward.count).or_internal("形艺礼包内容数量溢出")?;
            expand_reward(package, &nested, depth + 1, out)?;
        }
        Ok(())
    }

    #[track_caller]
    pub(crate) fn grant_bundles(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        rewards: &[RewardBundle],
    ) -> RuleResult<Vec<GrantedItem>> {
        let mut expanded = Vec::new();
        for reward in rewards {
            expand_reward(package, reward, 0, &mut expanded)?;
        }
        let mut granted = Vec::new();
        for reward in expanded {
            match reward.item_type.as_str() {
                "MAGAZINE_LEAF" | "STICKER" => {
                    grant_gallery_item(state, Some(package), now, &reward)?;
                    state.record_grant(&reward.id, &reward.item_type, reward.count);
                }
                _ => {
                    RuleError::internal_if(!grant_reward(state, Some(package), now, &reward)?, "形艺奖励未实际发放")?;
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

    // 重复授予唯一物品时不能重置获得时间或版本。
    fn grant_gallery_item(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        reward: &crate::RewardBundle,
    ) -> RuleResult<bool> {
        if !matches!(reward.item_type.as_str(), "MAGAZINE_LEAF" | "STICKER") {
            return Ok(false);
        }
        RuleError::internal_if(reward.count != 1, "特辑封面和收藏贴是唯一物品")?;
        let package = package.or_internal("形艺唯一物品发放缺少内容包")?;
        state.try_update(|draft| {
            initialize(draft)?;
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
                    RuleError::internal_if(item_definition(package, "STICKER", &reward.id).is_none(), "形艺收藏贴配置无效")?;
                    if draft.get(&["gallery", "stickerMap", &reward.id]).is_none() {
                        draft.set_i64(&["gallery", "stickerMap", &reward.id], now)?;
                    }
                }
                _ => unreachable!(),
            }
            Ok(true)
        })
    }
}
