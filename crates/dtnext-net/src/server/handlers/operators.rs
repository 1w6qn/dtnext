use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetDefaultSkill {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                default_skill_index: req.default_skill_index,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSkill => {
            let Some(req) = dtnext_contract::request::UpgradeSkillRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeSkill {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                target_level: req.target_level,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeCharSkin {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skin_id: req.skin_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeCharTemplate {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSkinSpState {
                uid: uid_for_shard,
                now,
                skin_id: req.skin_id,
                is_special: req.is_special,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BoostPotential {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                target_rank: req.target_rank,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetCharVoiceLan {
                uid: uid_for_shard,
                now,
                char_list: req.char_list,
                voice_lan: req.voice_lan,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchSetCharVoiceLan {
                uid: uid_for_shard,
                now,
                voice_lan: req.voice_lan,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeMarkStar {
                uid: uid_for_shard,
                now,
                marks,
                reply,
            })
            .await;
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeChar {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                exp_mats,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EvolveChar => {
            let Some(req) = dtnext_contract::request::EvolveCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EvolveChar {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                dest_evolve_phase: req.dest_evolve_phase,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EvolveCharUseItem {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UpgradeCharLevelMaxUseItem {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    item_id: req.item_id,
                    inst_id: req.inst_id.unwrap_or_default(),
                    reply,
                }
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UpgradeSpecializedSkillUseItem {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    skill_index,
                    item_id: req.item_id,
                    inst_id: req.inst_id.unwrap_or_default(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetEquipment => {
            let Some(req) = dtnext_contract::request::SetEquipmentRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UnlockEquipment => {
            let Some(req) = dtnext_contract::request::UnlockEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeEquipment => {
            let Some(req) = dtnext_contract::request::UpgradeEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TroopUnlockSpecialOperatorNode => {
            let Ok(req) = dtnext_contract::request::SpecialOperatorBoardUnlockNodeRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockSpecialOperatorNode {
                uid: uid_for_shard, now, inst_id: req.inst_id, node_id: req.node_id, reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PinSpecialOperator {
                uid: uid_for_shard,
                now,
                inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::LockChar => {
            let Some(req) = dtnext_contract::request::LockCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::LockChar {
                uid: uid_for_shard,
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SellChar => {
            let Some(req) = dtnext_contract::request::SellCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SellChar {
                uid: uid_for_shard,
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SpCharMissionReward {
                uid: uid_for_shard,
                now,
                char_id: req.char_id,
                mission_id: req.mission_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AddonStoryUnlock {
                uid: uid_for_shard,
                now,
                char_id: req.char_id,
                story_id: req.story_id,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeSpecialization {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skill_index: req.skill_index,
                target_level: req.target_level,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CompleteUpgradeSpecialization {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: None,
                    target_skill: None,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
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
