use super::*;

impl Purchase<'_> {
    fn convert_furniture(
        &self,
        state: &mut PlayerState,
        reward: &RewardBundle,
    ) -> RuleResult<Option<Vec<RewardBundle>>> {
        let shop_id = self.request.shop_id.as_str();
        let package = self.package;
        let content = || package.or_internal("复刻商店家具需要内容包");
        Ok(match shop_id {
            ACT5SRE_SHOP_ID => Some(crate::act11d0::replicate_furniture(
                state,
                content()?,
                reward,
            )?),
            "shop_act20sre" => Some(crate::act20side::replicate_furniture(
                state,
                content()?,
                reward,
            )?),
            RERUN_SHOP => Some(crate::act21side::economy::replicate_furniture(
                state,
                content()?,
                reward,
            )?),
            lone_trail::RERUN_SHOP => Some(crate::act25side::replicate_furniture(
                state,
                content()?,
                reward,
            )?),
            volcano_event::RERUN_SHOP => {
                Some(volcano_event::convert_furniture(state, content()?, reward)?)
            }
            ACT44_RERUN_SHOP_ID => Some(crate::act44side::replicate_reward(
                state,
                content()?,
                crate::act44side::RERUN,
                reward,
            )?),
            _ => {
                let edition = match shop_id {
                    ACT19_RERUN_SHOP_ID => Some(crate::act19side::RERUN),
                    ACT29_RERUN_SHOP_ID => Some(crate::act29side::RERUN),
                    act42side_economy::RERUN_SHOP => Some(act42side_economy::RERUN),
                    act46side::RERUN_SHOP => Some(crate::act46side::RERUN),
                    _ if shop_id != ACT12_RERUN_SHOP_ID
                        && shop_id != act13d5::RERUN_SHOP
                        && shop_id != crate::act17side::REISSUE_SHOP
                        && shop_id != "shop_act13sre"
                        && self.act9d0_edition.is_none() =>
                    {
                        self.edition.filter(|edition| {
                            package.is_some_and(|p| {
                                dtnext_rules_core::reward::has_furniture_conversion(
                                    p, edition, &reward.id,
                                )
                            })
                        })
                    }
                    _ => None,
                };
                edition
                    .map(|id| {
                        dtnext_rules_core::reward::replicate_furniture(
                            state,
                            content()?,
                            id,
                            reward,
                        )
                    })
                    .transpose()?
            }
        })
    }

    pub(super) fn convert_rewards(
        &self,
        state: &mut PlayerState,
        mut rewards: Vec<RewardBundle>,
    ) -> RuleResult<Vec<RewardBundle>> {
        let shop_id = self.request.shop_id.as_str();
        let package = self.package;
        if let [reward] = rewards.as_slice() {
            if reward.item_type == "FURN" {
                if let Some(converted) = self.convert_furniture(state, reward)? {
                    rewards = converted;
                }
            }
        }
        if shop_id == act13d5::RERUN_SHOP {
            if let Some(package) = package {
                rewards = rewards
                    .into_iter()
                    .flat_map(|reward| crate::act13d5::rerun_rewards(package, state, reward))
                    .collect();
            }
        }
        if let Some((package, edition)) = self.act9d0_edition {
            let mut converted = Vec::with_capacity(rewards.len());
            for reward in rewards {
                if reward.item_type == "FURN"
                    && dtnext_rules_core::reward::has_furniture_conversion(
                        package, edition, &reward.id,
                    )
                {
                    converted.extend(dtnext_rules_core::reward::replicate_furniture(
                        state, package, edition, &reward,
                    )?);
                } else {
                    converted.push(reward);
                }
            }
            rewards = converted;
        }
        act13side::convert_rewards(
            state,
            package,
            shop_id,
            self.tables.shops.get(act13side::ORIGINAL),
            &mut rewards,
        )?;
        if shop_id == crate::act17side::REISSUE_SHOP
            && rewards.iter().any(|reward| reward.item_type == "FURN")
        {
            let package = package.or_internal("苦鳞酒馆的复刻家具需要内容包")?;
            rewards = rewards
                .iter()
                .flat_map(|reward| {
                    crate::act17side::convert_repeat_reward(
                        state,
                        package,
                        crate::act17side::REISSUE,
                        reward,
                    )
                })
                .collect();
        }
        Ok(rewards)
    }

    pub(super) fn act12sre_furniture_conversion(
        &self,
        state: &mut PlayerState,
        furniture: &RewardBundle,
        bought: i64,
        amount: i64,
    ) -> RuleResult<Option<(i64, RewardBundle)>> {
        let Some(Value::Object(history)) = state.get(&[ROOT, ACT12_ORIGINAL_SHOP_ID]) else {
            return Ok(None);
        };
        let groups = self.tables
            .shops
            .get(ACT12_ORIGINAL_SHOP_ID)
            .and_then(|shop| shop.get("shopGroup"))
            .and_then(Value::as_object)
            .or_internal("多索雷斯假日原版商店目录缺失")?;
        let original = groups
            .values()
            .filter_map(|group| group.field_object("shopGood"))
            .flat_map(|goods| goods.iter())
            .find_map(|(good_id, good)| {
                let item = good.get("item")?;
                (item.field_str("id") == Some(furniture.id.as_str())
                    && item.field_str("type") == Some("FURN"))
                .then_some((good_id, item))
            });
        let (good_id, original_item) = some_or!(original, return Ok(None));
        let historical = bought_count(&history, good_id)
            .min(i64::from(i32::MAX))
            .max(0)
            * item_bundle(original_item)?.count;
        let rerun_units = bought * furniture.count;
        if historical <= rerun_units {
            return Ok(None);
        }

        let package = self.package.or_internal("多索雷斯复刻家具兑换需要内容包")?;
        let entries =
            replication_entries(package, "act12sre").or_internal("多索雷斯复刻兑换配置缺失")?;
        let (row, item) = some_or!(
            matching_replication_items(entries, &furniture.id).next(),
            return Ok(None)
        );
        // 兑换表的家具数量是可转换上限，每件单独使用表中对应的情报凭证数量。
        let max_units = item
            .i64("Count")
            .filter(|count| *count > 0)
            .or_internal("多索雷斯复刻家具兑换数量无效")?;
        let converted = (historical.min(max_units) - rerun_units).clamp(0, amount);
        if converted == 0 {
            return Ok(None);
        }
        let token = row
            .table("ReplicateTokenItem")
            .or_internal("多索雷斯复刻情报凭证配置缺失")?;
        let mut tokens =
            replication_voucher(package, token).or_internal("多索雷斯复刻情报凭证配置无效")?;
        tokens.count = tokens
            .count
            .checked_mul(converted)
            .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
            .or_internal("多索雷斯复刻情报凭证配置无效")?;
        Ok(Some((converted, tokens)))
    }
}
