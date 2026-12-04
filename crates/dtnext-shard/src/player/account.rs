//! 玩家资料、展示设置与道具消费响应。

use super::PlayerWorker;
use crate::{anyhow_to_shard, ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;

impl PlayerWorker {
    /// 模块 #7：/homeTheme/change 的规则处理。
    pub(crate) fn set_home_theme_response(
        &mut self,
        theme_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::set_home_theme(&mut self.player, package, theme_id)
            .map_err(ShardError::from)?;
        tracing::info!(theme = %theme_id, changed, "homeThemeChange");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::home_theme_change_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/background/setBackground 的规则处理。
    pub(crate) fn set_background_response(
        &mut self,
        bg_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::set_background(&mut self.player, package, bg_id)
            .map_err(ShardError::from)?;
        tracing::info!(background = %bg_id, changed, "setBackground");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_background_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/setting/perf/setLowPower 的规则处理。
    pub(crate) fn set_low_power_response(&mut self, new_value: i64) -> ShardResult {
        let changed =
            dtnext_rules::set_low_power(&mut self.player, new_value).map_err(ShardError::from)?;
        tracing::info!(new_value, changed, "setLowPower");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_low_power_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/npcAudio/changeLan 的规则处理（未知干员回 result:1）。
    pub(crate) fn npc_audio_change_lan_response(
        &mut self,
        char_id: &str,
        voice_lan: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::npc_audio_change_lan(&mut self.player, package, char_id, voice_lan)
                .map_err(ShardError::from)?;
        tracing::info!(char_id = %char_id, voice_lan = %voice_lan, result = outcome.result, changed = outcome.changed, "npcAudioChangeLan");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::npc_audio_change_lan_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    pub(crate) fn char_rotation_set_preset_random_response(
        &mut self, enabled: bool, preset_id: &str, package: Option<&Package>,
    ) -> ShardResult {
        dtnext_rules::set_preset_random(&mut self.player, package, enabled, preset_id)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_set_preset_random_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/setCurrent 的规则处理。
    pub(crate) fn char_rotation_set_current_response(
        &mut self,
        preset_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::set_current(&mut self.player, package, preset_id)
            .map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed, "charRotationSetCurrent");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_set_current_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/createPreset 的规则处理（回新 instId）。
    pub(crate) fn char_rotation_create_preset_response(
        &mut self,
        package: Option<&Package>,
    ) -> ShardResult {
        let inst_id =
            dtnext_rules::create_preset(&mut self.player, package).map_err(ShardError::from)?;
        tracing::info!(inst_id = %inst_id, "charRotationCreatePreset");
        let part = self.take_delta_part();
        let inst_bytes = serde_json::to_vec(&inst_id).unwrap_or_default();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_create_preset_body(
                &inst_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/deletePreset 的规则处理。
    pub(crate) fn char_rotation_delete_preset_response(&mut self, preset_id: &str) -> ShardResult {
        let changed =
            dtnext_rules::delete_preset(&mut self.player, preset_id).map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed, "charRotationDeletePreset");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_delete_preset_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/updatePreset 的规则处理。
    pub(crate) fn char_rotation_update_preset_response(
        &mut self,
        preset_id: &str,
        flag: i64,
        data: &serde_json::Value,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::update_preset(&mut self.player, package, preset_id, flag, data)
            .map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed = outcome.changed, result = outcome.result, "charRotationUpdatePreset");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_update_preset_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/businessCard/editNameCard 的规则处理（仅 delta）。
    pub(crate) fn edit_name_card_response(
        &mut self,
        flag: i64,
        content: &serde_json::Value,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::edit_name_card(&mut self.player, package, flag, content)
            .map_err(ShardError::from)?;
        tracing::info!(flag, changed, "editNameCard");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::business_card_edit_name_card_body(part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn use_item_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
        let req = dtnext_rules::UseItemRequest::new(item_id, inst_id.map(str::to_owned), count);
        let outcome = dtnext_rules::use_item(&package, &mut self.player, now, &req)?;
        self.item_receipt(outcome, response::use_item_body)
    }

    /// 社交：写 pushFlags[key] 并回传 delta 内层（好友申请红点）。
    pub(crate) fn set_push_flag_response(&mut self, key: &str, value: i64) -> ShardResult {
        self.player
            .set_i64(&["pushFlags", key], value)
            .map_err(anyhow_to_shard)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(part.into_bytes()),
            gzip: false,
        })
    }

    /// 社交：写 social.assistCharList 并回传 delta 信封（setAssistCharList）。
    pub(crate) fn set_assist_char_list_response(
        &mut self,
        assist_char_list: &[serde_json::Value],
    ) -> ShardResult {
        let package = self.package.clone();
        let outcome = dtnext_rules::set_assist_char_list(
            &mut self.player,
            package.as_deref(),
            assist_char_list,
        )
        .map_err(ShardError::from)?;
        tracing::info!(count = outcome.count, "setAssistCharList");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_assist_char_list_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 社交：写勋章展示列表并回传 delta 信封。
    pub(crate) fn set_card_show_medal_response(
        &mut self,
        boards: &[dtnext_rules::MedalBoardChoice],
        package: Option<&Package>,
    ) -> ShardResult {
        dtnext_rules::set_card_show_medals(&mut self.player, package, boards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_card_show_medal_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 社交：领取昨日信用并返回原生 RewardItemModel 列表。
    pub(crate) fn receive_social_point_response(&mut self) -> ShardResult {
        let package = self.package.clone();
        let outcome = dtnext_rules::receive_social_point(&mut self.player, package.as_deref())
            .map_err(ShardError::from)?;
        tracing::info!(point = outcome.point, "receiveSocialPoint");
        let reward = if outcome.point > 0 {
            serde_json::json!([{"id":"SOCIAL_PT","type":"SOCIAL_PT","count":outcome.point}])
        } else {
            serde_json::json!([])
        };
        let reward =
            serde_json::to_vec(&reward).map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::receive_social_point_body(
                &reward,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeSecretary 响应（只回 delta）。
    pub(crate) fn change_secretary_response(
        &mut self,
        char_inst_id: i64,
        skin_id: Option<&str>,
    ) -> ShardResult {
        let applied = dtnext_rules::change_secretary(
            &mut self.player,
            self.package.as_deref(),
            char_inst_id,
            skin_id.unwrap_or_default(),
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            applied = applied,
            char_inst_id = char_inst_id,
            "changeSecretary"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_secretary_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeAvatar 响应（只回 delta）。
    pub(crate) fn change_avatar_response(
        &mut self,
        avatar_type: &str,
        avatar_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        dtnext_rules::change_avatar(&mut self.player, package, avatar_type, avatar_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            avatar_type = avatar_type,
            avatar_id = avatar_id,
            "changeAvatar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_avatar_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeResume 响应（result 恒 0 + delta）。
    pub(crate) fn change_resume_response(&mut self, resume: &str) -> ShardResult {
        dtnext_rules::change_resume(&mut self.player, resume).map_err(ShardError::from)?;
        tracing::info!(resume = resume, "changeResume");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_resume_body(0, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/bindNickName 响应（result = evaluateNickName，非 0 不写）。
    pub(crate) fn bind_nick_name_response(&mut self, nick_name: &str) -> ShardResult {
        let result =
            dtnext_rules::bind_nick_name(&mut self.player, nick_name).map_err(ShardError::from)?;
        tracing::info!(result = result, nick_name = nick_name, "bindNickName");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::bind_nick_name_body(result, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/useRenameCard 响应（昵称被拒时 result 非 0 且不消耗改名卡）。
    pub(crate) fn use_rename_card_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        nick_name: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用改名卡"))?;
        let outcome = dtnext_rules::use_rename_card(
            package,
            &mut self.player,
            now,
            item_id,
            inst_id,
            nick_name,
        )
        .map_err(ShardError::from)?;
        tracing::info!(item_id = item_id, nick_name = nick_name, "useRenameCard");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_rename_card_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #3：/user/buyAp 响应（额度耗尽回 result:1 + 空增量）。
    pub(crate) fn buy_ap_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let outcome =
            dtnext_rules::buy_ap(package, &mut self.player, now).map_err(ShardError::from)?;
        let result = if outcome.allowed { 0 } else { 1 };
        tracing::info!(allowed = outcome.allowed, ap = outcome.ap, "buyAp");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::buy_ap_body(result, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/exchangeDiamondShard 响应（余额不足回业务 result，不写增量）。
    pub(crate) fn exchange_diamond_shard_response(
        &mut self,
        count: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::exchange_diamond_shard(package, &mut self.player, count)
            .map_err(ShardError::from)?;
        match outcome {
            dtnext_rules::DiamondShardOutcome::Insufficient => {
                tracing::info!(count = count, "exchangeDiamondShard insufficient");
                let body = serde_json::json!({
                    "result": 1,
                    "errMsg": dtnext_rules::DIAMOND_SHARD_INSUFFICIENT_MSG,
                });
                let bytes = serde_json::to_vec(&body)
                    .map_err(|err| ShardError::internal(err.to_string()))?;
                Ok(ShardReply {
                    bytes: Bytes::from(bytes),
                    gzip: false,
                })
            }
            dtnext_rules::DiamondShardOutcome::Ok { shard } => {
                tracing::info!(count = count, shard = shard, "exchangeDiamondShard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::exchange_diamond_shard_body(part.as_bytes())),
                    gzip: false,
                })
            }
        }
    }

    pub(crate) fn use_items_response(
        &mut self,
        items: &serde_json::Value,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用物品"))?;
        let requests = parse_use_item_requests(items)
            .ok_or_else(|| ShardError::from(dtnext_rules::RuleError::bad_request("非法参数")))?;
        let outcome = dtnext_rules::use_items(package, &mut self.player, now, &requests)?;
        tracing::info!(count = outcome.items.len(), "useItems");
        self.item_receipt(outcome, response::use_items_body)
    }

    fn item_receipt(
        &mut self,
        outcome: dtnext_rules::UseItemOutcome,
        body: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let granted = serde_json::to_vec(&outcome.items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(body(&granted, part.as_bytes())),
            gzip: false,
        })
    }
}

/// 解析 useItems 请求体里的 items 数组；非法结构返回 None（调用方转 400）。
fn parse_use_item_requests(items: &serde_json::Value) -> Option<Vec<dtnext_rules::UseItemRequest>> {
    let array = items.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for entry in array {
        let item_id = entry.get("itemId")?.as_str()?.to_string();
        let count = entry.get("cnt")?.as_i64()?;
        if count <= 0 || count > i64::from(i32::MAX) {
            return None;
        }
        let inst_id = match entry.get("instId") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(text)) => Some(text.parse::<i32>().ok()?.to_string()),
            Some(serde_json::Value::Number(number)) => {
                Some(i32::try_from(number.as_i64()?).ok()?.to_string())
            }
            _ => return None,
        };
        out.push(dtnext_rules::UseItemRequest::new(item_id, inst_id, count));
    }
    Some(out)
}
