use super::*;
use dtnext_contract::handler::Operators as Handler;
use dtnext_shard::player_ops;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::SetDefaultSkill => {
            let Some(req) = dtnext_contract::request::SetDefaultSkillRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::SetDefaultSkill {
                char_inst_id: req.char_inst_id,
                default_skill_index: req.default_skill_index,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSkill => {
            let Some(req) = dtnext_contract::request::UpgradeSkillRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::UpgradeSkill {
                char_inst_id: req.char_inst_id,
                target_level: req.target_level,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeCharSkin => {
            let Some(req) = dtnext_contract::request::ChangeCharSkinRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::ChangeCharSkin {
                char_inst_id: req.char_inst_id,
                skin_id: req.skin_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeCharTemplate => {
            let Some(req) = dtnext_contract::request::ChangeCharTemplateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::ChangeCharTemplate {
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeSkinSpState => {
            let Some(req) =
                dtnext_contract::request::ChangeCharSkinSpStateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::ChangeSkinSpState {
                skin_id: req.skin_id,
                is_special: req.is_special,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BoostPotential => {
            let Some(req) = dtnext_contract::request::BoostPotentialRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::BoostPotential {
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                target_rank: req.target_rank,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetCharVoiceLan => {
            let Some(req) = dtnext_contract::request::SetCharVoiceLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::SetCharVoiceLan {
                char_list: req.char_list,
                voice_lan: req.voice_lan,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchSetCharVoiceLan => {
            let Some(req) =
                dtnext_contract::request::BatchSetCharVoiceLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::operators::BatchSetCharVoiceLan { voice_lan: req.voice_lan },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeMarkStar => {
            let Some(req) = dtnext_contract::request::ChangeMarkStarRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(marks) = req.set.as_object().cloned() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::ChangeMarkStar { marks }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeChar => {
            let Some(req) = dtnext_contract::request::UpgradeCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let exp_mats = match parse_exp_mats(&req.exp_mats) {
                Some(mats) => mats,
                None => return Ok(bad_request()),
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::UpgradeChar {
                char_inst_id: req.char_inst_id,
                exp_mats,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EvolveChar => {
            let Some(req) = dtnext_contract::request::EvolveCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::EvolveChar {
                char_inst_id: req.char_inst_id,
                dest_evolve_phase: req.dest_evolve_phase,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EvolveCharUseItem => {
            let Some(req) = dtnext_contract::request::EvolveCharUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::EvolveCharUseItem {
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeCharLevelMaxUseItem => {
            let Some(req) =
                dtnext_contract::request::UpgradeCharLevelMaxUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::UpgradeCharLevelMaxUseItem {
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSpecializedSkillUseItem => {
            let Some(req) =
                dtnext_contract::request::UpgradeSpecializedSkillUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(skill_index) = req.skill_index else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::operators::UpgradeSpecializedSkillUseItem {
                char_inst_id: req.char_inst_id,
                skill_index,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetEquipment => {
            let Some(req) = dtnext_contract::request::SetEquipmentRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::operators::SetEquipment {
                    char_inst_id: req.char_inst_id,
                    template_id: req.template_id,
                    equip_id: req.equip_id,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UnlockEquipment => {
            let Some(req) = dtnext_contract::request::UnlockEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::operators::UnlockEquipment {
                    char_inst_id: req.char_inst_id,
                    template_id: req.template_id,
                    equip_id: req.equip_id,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeEquipment => {
            let Some(req) = dtnext_contract::request::UpgradeEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::operators::UpgradeEquipment {
                    char_inst_id: req.char_inst_id,
                    template_id: req.template_id,
                    equip_id: req.equip_id,
                    target_level: req.target_level,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TroopUnlockSpecialOperatorNode => {
            let Ok(req) = dtnext_contract::request::SpecialOperatorBoardUnlockNodeRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::UnlockSpecialOperatorNode {
                inst_id: req.inst_id,
                node_id: req.node_id,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TroopPinSpecialOperator => {
            let Some(req) =
                dtnext_contract::request::ChangePinnedSpecialOperatorRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(inst_id) = req.inst_id else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::PinSpecialOperator { inst_id })
                .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::LockChar => {
            let Some(req) = dtnext_contract::request::LockCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::operators::LockChar {
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SellChar => {
            let Some(req) = dtnext_contract::request::SellCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::operators::SellChar {
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildGetSpCharMissionReward => {
            let Some(req) =
                dtnext_contract::request::GetSpCharMissionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::SpCharMissionReward {
                char_id: req.char_id,
                mission_id: req.mission_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonStoryUnlock => {
            let Some(req) =
                dtnext_contract::request::HandBookUnlockStoryCharBuildRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::collection::AddonStoryUnlock {
                char_id: req.char_id,
                story_id: req.story_id,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildUpgradeSpecialization => {
            let Some(req) =
                dtnext_contract::request::CharBuildUpgradeSpecializationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::building::UpgradeSpecialization {
                char_inst_id: req.char_inst_id,
                skill_index: req.skill_index,
                target_level: req.target_level,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildCompleteUpgradeSpecialization => {
            let Some(_req) =
                dtnext_contract::request::CharBuildCompleteUpgradeSpecializationRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::building::CompleteUpgradeSpecialization {
                char_inst_id: None,
                target_skill: None,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
}

/// 解析 upgradeChar 的 expMats（`[{id,count}]`；非数组视为畸形，返回 None）。
fn parse_exp_mats(value: &serde_json::Value) -> Option<Vec<(String, i64)>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let items = value.as_array()?;
    let mut out: Vec<(String, i64)> = Vec::new();
    for item in items {
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let count = item
            .get("count")
            .and_then(serde_json::Value::as_i64)?;
        if count <= 0 {
            return None;
        }
        match out.iter_mut().find(|(existing, _)| existing == id) {
            Some((_, total)) => *total = total.checked_add(count)?,
            None => out.push((id.to_string(), count)),
        }
    }
    Some(out)
}
