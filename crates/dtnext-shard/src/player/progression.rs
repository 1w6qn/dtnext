//! 任务、关卡、勋章与故事进度的规则调用和响应。

use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;

fn single_item_json(
    item: Option<&dtnext_rules::GrantedItem>,
) -> Result<Vec<u8>, ShardError> {
    match item {
        Some(item) => serde_json::to_vec(&item.to_json())
            .map_err(|error| ShardError::internal(error.to_string())),
        None => Ok(b"null".to_vec()),
    }
}

impl PlayerWorker {
    /// /mission/confirmMission：原生单领响应仅有增量；周期档位另由客户端发起兑换。
    pub(crate) fn confirm_mission_response(
        &mut self,
        now: i64,
        mission_id: &str,
        package: Option<&Package>,
        replay_period_exchange: bool,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome = if replay_period_exchange {
            dtnext_rules::mission::confirm_mission_v2(&mut self.player, package, now, mission_id)
        } else {
            dtnext_rules::mission::confirm_single_mission(&mut self.player, package, now, mission_id)
        }
        .map_err(ShardError::from)?;
        tracing::info!(
            mission = %mission_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMission"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/confirmMissionList 响应（批量领取，items 已按 id 合并）。
    pub(crate) fn confirm_mission_list_response(
        &mut self,
        now: i64,
        mission_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome = dtnext_rules::mission::confirm_mission_list_atomic(
            &mut self.player,
            package,
            now,
            mission_ids,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            count = mission_ids.len(),
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMissionList"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_list_body(&items, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/autoConfirmMissions 响应（按类型批量领取）。
    pub(crate) fn auto_confirm_missions_response(
        &mut self,
        now: i64,
        mission_type: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome = dtnext_rules::mission::auto_confirm_missions_v2(
            &mut self.player,
            package,
            now,
            mission_type,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            mission_type = %mission_type,
            items = outcome.items.len(),
            changed = outcome.changed,
            "autoConfirmMissions"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::auto_confirm_missions_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// /mission/confirmMissionGroup：items 对应 C# MissionGroupRewards（含 charGet）。
    pub(crate) fn confirm_mission_group_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务组奖励"))?;
        let outcome = dtnext_rules::mission::confirm_mission_group_v2(
            &mut self.player,
            package,
            now,
            group_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            group = %group_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMissionGroup"
        );
        let items = serde_json::to_vec(&outcome.group_rewards)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_group_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/confirmMultiGroupMissionList 响应（先逐条确认任务、再逐组领取，合并 items）。
    pub(crate) fn confirm_multi_group_mission_list_response(
        &mut self,
        now: i64,
        mission_ids: &[String],
        group_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务组奖励"))?;
        let outcome = dtnext_rules::mission::confirm_multi_group_missions_atomic(
            &mut self.player,
            package,
            now,
            mission_ids,
            group_ids,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            missions = mission_ids.len(),
            groups = group_ids.len(),
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMultiGroupMissionList"
        );
        let items = serde_json::to_vec(&outcome.reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_multi_group_mission_list_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// /mission/exchangeMissionRewards：C# ExchangeMissionRewardsResponse 只声明增量信封。
    pub(crate) fn exchange_mission_rewards_response(
        &mut self,
        now: i64,
        reward_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法兑换任务奖励"))?;
        let outcome = dtnext_rules::mission::exchange_mission_rewards_v2(
            &mut self.player,
            package,
            now,
            reward_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            reward = %reward_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "exchangeMissionRewards"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::exchange_mission_rewards_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #9：/reslock/* 的规则处理（四方向共用一个响应形状：仅 delta）。
    pub(crate) fn reslock_response(
        &mut self,
        kind: dtnext_rules::ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let moved = dtnext_rules::apply_reslock(
            &mut self.player,
            package,
            kind,
            item_id,
            inst_id,
            count,
            now,
        )
        .map_err(ShardError::from)?;
        tracing::info!(op = kind.wire(), item_id, count = moved, "reslock");
        let part = self.take_delta_part();
        let bytes = match kind {
            dtnext_rules::ReslockKind::LockInventory => {
                response::reslock_lock_inventory_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::UnlockInventory => {
                response::reslock_unlock_inventory_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::LockConsumable => {
                response::reslock_lock_consumable_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::UnlockConsumable => {
                response::reslock_unlock_consumable_body(part.as_bytes())
            }
        };
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #9：/medal/rewardMedal 的规则处理（items + delta）。
    pub(crate) fn medal_reward_response(
        &mut self,
        now: i64,
        medal_id: &str,
        group: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验勋章"))?;
        let outcome =
            dtnext_rules::medal::reward_medal_v2(&mut self.player, package, now, medal_id, group)
                .map_err(ShardError::from)?;
        tracing::info!(
            medal_id,
            items = outcome.items.len(),
            finished = outcome.finished,
            "rewardMedal"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        // 领取生效时随响应下发 medalFinish（官方信封的通用 pushMessage 通道，
        // 客户端据此刷新勋章界面；参考实现 medal.ts rewardMedal 同款）。
        let push = if outcome.finished {
            serde_json::to_vec(
                &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": [medal_id] } }]),
            )
            .unwrap_or_else(|_| b"[]".to_vec())
        } else {
            b"[]".to_vec()
        };
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::medal_reward_medal_body(
                &items,
                &push,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/medal/setCustomData 的规则处理（仅 delta）。
    pub(crate) fn medal_set_custom_data_response(
        &mut self,
        index: Option<&str>,
        data: &serde_json::Value,
    ) -> ShardResult {
        let changed = dtnext_rules::medal::set_custom_data_v2(&mut self.player, index, data)
            .map_err(ShardError::from)?;
        tracing::info!(changed, "setMedalCustomData");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::medal_set_custom_data_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #9：/user/checkIn 的规则处理（签到奖励 + 订阅奖励 + delta）。
    pub(crate) fn check_in_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法结算签到"))?;
        let outcome =
            dtnext_rules::check_in(&mut self.player, package, now).map_err(ShardError::from)?;
        tracing::info!(
            sign_in = outcome.sign_in.len(),
            subscription = outcome.subscription.len(),
            changed = outcome.changed,
            "checkIn"
        );
        // 勋章 TotalCheckinCount 只统计真实签到成功（subscriber 奖励不算）；
        // 与 WAL 重放同口径，保证重启后计数不漂移。
        if !outcome.sign_in.is_empty() {
            dtnext_rules::record_checkin(&mut self.player);
            dtnext_rules::medal_progress::settle_event_counter_medals(
                &mut self.player,
                package,
                now,
                "TotalCheckinCount",
            )
            .map_err(ShardError::from)?;
        }
        let sign_in = Self::granted_items_json(&outcome.sign_in)?;
        let subscription = Self::granted_items_json(&outcome.subscription)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_check_in_body(
                &sign_in,
                &subscription,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    pub(crate) fn chain_login_reward_response(
        &mut self,
        now: i64,
        index: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward = dtnext_rules::chain_login_reward(&mut self.player, package, now, index)
            .map_err(ShardError::from)?;
        tracing::info!(index, claimed = reward.is_some(), "getChainLogInReward");
        let reward = single_item_json(reward.as_ref())?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_chain_log_in_reward_body(
                &reward,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    pub(crate) fn chain_login_final_rewards_response(
        &mut self,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let rewards = dtnext_rules::chain_login_final_rewards(&mut self.player, package, now)
            .map_err(ShardError::from)?;
        tracing::info!(items = rewards.len(), "getChainLogInFinalRewards");
        let rewards = Self::granted_items_json(&rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_chain_log_in_final_rewards_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    pub(crate) fn open_server_checkin_reward_response(
        &mut self,
        now: i64,
        index: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward =
            dtnext_rules::open_server_checkin_reward(&mut self.player, package, now, index)
                .map_err(ShardError::from)?;
        tracing::info!(
            index,
            claimed = reward.is_some(),
            "getOpenServerCheckInReward"
        );
        let reward = single_item_json(reward.as_ref())?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_open_server_check_in_reward_body(
                &reward,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    pub(crate) fn activity_checkin_response(
        &mut self,
        now: i64,
        path: &str,
        body: &serde_json::Value,
        package: Option<&Package>,
        switch_releases: Option<&std::collections::BTreeMap<String, i64>>,
        totals: Option<&std::collections::BTreeMap<String, i64>>,
        seed: u64,
    ) -> ShardResult {
        let package = package.ok_or_else(|| {
            ShardError::internal("内容包未加载，无法处理活动登录或签到请求")
        })?;
        let fields = dtnext_rules::activity_checkin::claim(
            &mut self.player,
            package,
            now,
            path,
            body,
            switch_releases,
            totals,
            seed,
        )
        .map_err(ShardError::from)?;
        let activity_id = body.get("activityId").and_then(serde_json::Value::as_str);
        let lottery_type = match path {
            "/activity/prayOnly/getReward" => Some("PRAY_ONLY"),
            "/activity/gridGacha/gacha" => Some("GRID_GACHA"),
            "/activity/gridGachaV2/doTodayGacha" => Some("GRID_GACHA_V2"),
            "/activity/floatParade/raffle" => Some("FLOAT_PARADE"),
            _ => None,
        };
        let part = match (lottery_type, activity_id) {
            // 同日重试可能是首次领取的响应丢失，重送当前状态与余额。
            (Some(family), Some(id)) => self.take_delta_part_with_forced(&[
                &["activity", family, id],
                &["status", "diamondShard"],
            ]),
            // 首次响应丢失时，重试也能恢复客户端的牌面与领奖标记。
            (None, Some(id)) => match path {
                "/activity/actFlip/raffle" | "/activity/actFlip/getGrandReward" => {
                    self.take_delta_part_with_forced(&[&["activity", "FLIP_ONLY", id]])
                }
                "/activity/getSwitchOnlyReward" => {
                    self.take_delta_part_with_forced(&[&["activity", "SWITCH_ONLY", id]])
                }
                "/activity/year5General/getInfReward" => {
                    self.take_delta_part_with_forced(&[
                        &["activity", "YEAR_5_GENERAL", id],
                        &["consumable", "ap_supply_lt_010"],
                        &["consumable", "randomMaterial_10"],
                    ])
                }
                _ => self.take_delta_part(),
            },
            _ => self.take_delta_part(),
        };
        if path == "/activity/floatParade/raffle" {
            let encode = |key: &str| {
                serde_json::to_vec(&fields[key])
                    .map_err(|error| ShardError::internal(error.to_string()))
            };
            let awards = encode("awards")?;
            let zone_awards = encode("zoneAwards")?;
            return Ok(ShardReply {
                bytes: Bytes::from(response::activity_float_parade_raffle_body(
                    &awards,
                    &zone_awards,
                    part.as_bytes(),
                )),
                gzip: false,
            });
        }
        let serde_json::Value::Object(mut response) = fields else {
            return Err(ShardError::internal("活动签到规则返回了非对象响应"));
        };
        let delta = serde_json::from_str(&format!("{{{part}}}"))
            .map_err(|error| ShardError::internal(error.to_string()))?;
        response.insert("playerDataDelta".to_string(), delta);
        let bytes = serde_json::to_vec(&serde_json::Value::Object(response))
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #9：/user/recvLongTermCheckInReward 的规则处理（一次性奖励 + 领取记录）。
    pub(crate) fn long_term_check_in_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理累计签到领奖"))?;
        let items =
            dtnext_rules::long_term_check_in_reward(&mut self.player, package, now, group_id)
                .map_err(ShardError::from)?;
        tracing::info!(group_id, rewards = items.len(), "recvLongTermCheckInReward");
        let rewards = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_recv_long_term_check_in_reward_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/user/receiveTeamCollectionReward 的规则处理（items + delta）。
    pub(crate) fn team_collection_reward_response(
        &mut self,
        now: i64,
        reward_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验团队收集奖励"))?;
        let items = dtnext_rules::team_collection_reward(&mut self.player, package, now, reward_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            reward_id,
            items = items.len(),
            "receiveTeamCollectionReward"
        );
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_receive_team_collection_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/markStoryAcceKnown 的规则处理（只回增量）。
    pub(crate) fn story_review_mark_acce_known_response(&mut self) -> ShardResult {
        let changed =
            dtnext_rules::mark_story_acce_known(&mut self.player).map_err(ShardError::from)?;
        tracing::info!(changed, "markStoryAcceKnown");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_mark_acce_known_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/readStory 的规则处理（readCount + delta）。
    pub(crate) fn story_review_read_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let read_count = dtnext_rules::read_story(&mut self.player, package, now, story_id)
            .map_err(ShardError::from)?;
        tracing::info!(story_id, read_count, "readStory");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_read_story_body(
                read_count.unwrap_or(0),
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/unlockStoryByCoin 的规则处理（unlockTs + delta）。
    pub(crate) fn story_review_unlock_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let unlock_ts =
            dtnext_rules::unlock_story_by_coin(&mut self.player, package, now, story_id)
                .map_err(ShardError::from)?;
        tracing::info!(story_id, unlock_ts, "unlockStoryByCoin");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_unlock_story_by_coin_body(
                unlock_ts.unwrap_or(0),
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/rewardGroup 的规则处理（items + delta）。
    pub(crate) fn story_review_reward_group_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::reward_group(&mut self.player, package, now, group_id)
            .map_err(ShardError::from)?;
        tracing::info!(group_id, items = items.len(), "rewardGroup");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_reward_group_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/trailReward 的规则处理（items + delta）。
    pub(crate) fn story_review_trail_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let items =
            dtnext_rules::trail_reward(&mut self.player, package, now, group_id, reward_ids)
                .map_err(ShardError::from)?;
        tracing::info!(group_id, items = items.len(), "trailReward");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_trail_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/story/finishStory 的内容包奖励、引导进度与 delta。
    pub(crate) fn finish_story_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::finish_story(&mut self.player, package, now, story_id)
            .map_err(ShardError::from)?;
        tracing::info!(story_id, items = items.len(), "finishStory");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::story_finish_story_body(&items, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #11：/charBuild/getSpCharMissionReward 的规则处理（items + delta）。
    pub(crate) fn sp_char_mission_reward_response(
        &mut self,
        now: i64,
        char_id: &str,
        mission_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法领取异格干员任务奖励"))?;
        let outcome = dtnext_rules::get_sp_char_mission_reward(
            &mut self.player,
            package,
            now,
            char_id,
            mission_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_id,
            mission_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "getSpCharMissionReward"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_build_get_sp_char_mission_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #11：/charBuild/addonStory/unlock 的规则处理（rewards 恒 null + pushMessage + delta）。
    pub(crate) fn addon_story_unlock_response(
        &mut self,
        now: i64,
        char_id: &str,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法解锁密录"))?;
        let medals =
            dtnext_rules::addon_story_unlock(&mut self.player, package, now, char_id, story_id)
                .map_err(ShardError::from)?;
        tracing::info!(char_id, story_id, medals = ?medals, "addonStoryUnlock");
        let push = if medals.is_empty() {
            b"[]".to_vec()
        } else {
            serde_json::to_vec(
                &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": medals } }]),
            )
            .unwrap_or_else(|_| b"[]".to_vec())
        };
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_build_addon_story_unlock_body(
                b"null",
                &push,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/squadFormation 的规则处理（编队槽位覆盖）。
    pub(crate) fn squad_formation_response(
        &mut self,
        squad_id: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let changed =
            dtnext_rules::squad_formation(&mut self.player, package.as_deref(), squad_id, slots)
                .map_err(ShardError::from)?;
        tracing::info!(squad_id, changed, "squadFormation");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_squad_formation_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/changeSquadName 的规则处理。
    pub(crate) fn change_squad_name_response(&mut self, squad_id: i64, name: &str) -> ShardResult {
        let package = self.package.clone();
        let changed =
            dtnext_rules::change_squad_name(&mut self.player, package.as_deref(), squad_id, name)
                .map_err(ShardError::from)?;
        tracing::info!(squad_id, changed, "changeSquadName");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_change_squad_name_body(
                b"0",
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/unlockHideStage 的规则处理（未知关卡 400）。
    pub(crate) fn unlock_hide_stage_response(
        &mut self,
        stage_id: &str,
        package: Option<&Package>,
        now: i64,
    ) -> ShardResult {
        let changed = dtnext_rules::unlock_hide_stage(&mut self.player, package, now, stage_id)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, changed, "unlockHideStage");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_unlock_hide_stage_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/editStageSixStarTag 的规则处理（六星词条保存）。
    pub(crate) fn edit_stage_six_star_tag_response(
        &mut self,
        stage_id: &str,
        selected: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验六星关卡"))?;
        dtnext_rules::edit_stage_six_star_tag(&mut self.player, package, stage_id, selected)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, runes = selected.len(), "editStageSixStarTag");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_edit_stage_six_star_tag_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/confirmSixStarReward 的规则处理（里程碑发奖 + 解锁关卡）。
    pub(crate) fn confirm_six_star_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理六星里程碑"))?;
        let items = dtnext_rules::confirm_six_star_reward(
            &mut self.player,
            package,
            now,
            group_id,
            reward_ids,
        )
        .map_err(ShardError::from)?;
        tracing::info!(group_id, rewards = items.len(), "confirmSixStarReward");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_confirm_six_star_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/finishStoryStage 的规则处理（首通奖励 + result）。
    pub(crate) fn finish_story_stage_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> Result<(ShardReply, Option<&'static str>), ShardError> {
        let outcome = dtnext_rules::finish_story_stage(&mut self.player, package, now, stage_id)
            .map_err(ShardError::from)?;
        let counter = match package {
            Some(package) if outcome.changed => {
                dtnext_rules::activity_checkin::all_player::record_stage_clear(
                    &mut self.player,
                    package,
                    now,
                    stage_id,
                    false,
                )
                .map_err(ShardError::from)?
            }
            _ => None,
        };
        tracing::info!(
            stage_id,
            result = outcome.result,
            rewards = outcome.rewards.len(),
            changed = outcome.changed,
            "finishStoryStage"
        );
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let push = crate::act35side::with_unlock_push(None, outcome.carving_unlock.as_deref())?;
        let push = crate::act55side::with_unlock_push(push, &outcome.newspaper_unlocks)?;
        let volcano_unlocks = match package {
            Some(package) if outcome.changed
                && (dtnext_rules::act27side::stage_belongs(stage_id)
                    || stage_id == dtnext_rules::act27side::MAIN_ENTRY) =>
            {
                dtnext_rules::act27side::refresh(&mut self.player, package, now, Some(stage_id))?
            }
            _ => Vec::new(),
        };
        let push = crate::act27side::with_unlock_push(push, volcano_unlocks)?;
        let push = crate::act38side::with_unlock_push(push, &outcome.firework_unlocks)?;
        let push = crate::act44side::with_unlock_push(push, outcome.informant_unlock.as_deref())?;
        let push = crate::act54side::with_push(push, outcome.activity_push)?;
        let part = self.take_delta_part();
        Ok((
            ShardReply {
                bytes: Bytes::from(response::quest_finish_story_stage_body(
                    &rewards,
                    push.as_deref(),
                    part.as_bytes(),
                )),
                gzip: false,
            },
            counter,
        ))
    }

    /// 模块 #8：/quest/getMainlineCache 的规则处理（发缓存奖励并清空）。
    pub(crate) fn get_mainline_cache_response(
        &mut self,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::mainline_cache(&mut self.player, package, now)
            .map_err(ShardError::from)?;
        tracing::info!(items = items.len(), "getMainlineCache");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_mainline_cache_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/getCowLevelReward 的规则处理（幂等：已领不再发）。
    pub(crate) fn get_cow_level_reward_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let rewards = dtnext_rules::cow_level_reward(&mut self.player, package, now, stage_id)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, rewards = rewards.len(), "getCowLevelReward");
        let rewards = Self::granted_items_json(&rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_cow_level_reward_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/getMainlineRecordRewards，按绑定关卡发奖并保留实际 ItemGet.charGet。
    pub(crate) fn get_mainline_record_rewards_response(
        &mut self,
        now: i64,
        stage_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::mainline_record_rewards(&mut self.player, package, now, stage_ids)
                .map_err(ShardError::from)?;
        tracing::info!(items = outcome.items.len(), "getMainlineRecordRewards");
        let items = serde_json::to_vec(&outcome.reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_mainline_record_rewards_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
}
