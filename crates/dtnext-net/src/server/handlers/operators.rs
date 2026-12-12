use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::player_commands! {
    set_default_skill(req: request::SetDefaultSkillRequest) =>
        player_ops::operators::SetDefaultSkill {
            char_inst_id: req.char_inst_id,
            default_skill_index: req.default_skill_index,
        };
    upgrade_skill(req: request::UpgradeSkillRequest) => player_ops::operators::UpgradeSkill {
        char_inst_id: req.char_inst_id,
        target_level: req.target_level,
    };
    change_char_skin(req: request::ChangeCharSkinRequest) =>
        player_ops::operators::ChangeCharSkin {
            char_inst_id: req.char_inst_id,
            skin_id: req.skin_id,
        };
    change_char_template(req: request::ChangeCharTemplateRequest) =>
        player_ops::operators::ChangeCharTemplate {
            char_inst_id: req.char_inst_id,
            template_id: req.template_id,
        };
    change_skin_sp_state(req: request::ChangeCharSkinSpStateRequest) =>
        player_ops::operators::ChangeSkinSpState {
            skin_id: req.skin_id,
            is_special: req.is_special,
        };
    boost_potential(req: request::BoostPotentialRequest) => player_ops::operators::BoostPotential {
        char_inst_id: req.char_inst_id,
        item_id: req.item_id,
        target_rank: req.target_rank,
    };
    set_char_voice_lan(req: request::SetCharVoiceLanRequest) =>
        player_ops::operators::SetCharVoiceLan {
            char_list: req.char_list,
            voice_lan: req.voice_lan,
        };
    batch_set_char_voice_lan(req: request::BatchSetCharVoiceLanRequest) =>
        player_ops::operators::BatchSetCharVoiceLan {
            voice_lan: req.voice_lan,
        };
}

pub(crate) async fn change_mark_star(
    ctx: PostContext<'_>,
    req: request::ChangeMarkStarRequest,
) -> PlayerResponse {
    let Some(marks) = req.set.as_object().cloned() else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::operators::ChangeMarkStar { marks })
        .await
}

pub(crate) async fn upgrade_char(
    ctx: PostContext<'_>,
    req: request::UpgradeCharRequest,
) -> PlayerResponse {
    let exp_mats = match parse_exp_mats(&req.exp_mats) {
        Some(mats) => mats,
        None => return bad_request(),
    };
    ctx.player()
        .execute(player_ops::operators::UpgradeChar {
            char_inst_id: req.char_inst_id,
            exp_mats,
        })
        .await
}

crate::bindings::player_commands! {
    evolve_char(req: request::EvolveCharRequest) => player_ops::operators::EvolveChar {
        char_inst_id: req.char_inst_id,
        dest_evolve_phase: req.dest_evolve_phase,
    };
    evolve_char_use_item(req: request::EvolveCharUseItemRequest) =>
        player_ops::operators::EvolveCharUseItem {
            char_inst_id: req.char_inst_id,
            item_id: req.item_id,
            inst_id: req.inst_id.unwrap_or_default(),
        };
    upgrade_char_level_max_use_item(req: request::UpgradeCharLevelMaxUseItemRequest) =>
        player_ops::operators::UpgradeCharLevelMaxUseItem {
            char_inst_id: req.char_inst_id,
            item_id: req.item_id,
            inst_id: req.inst_id.unwrap_or_default(),
        };
}

pub(crate) async fn upgrade_specialized_skill_use_item(
    ctx: PostContext<'_>,
    req: request::UpgradeSpecializedSkillUseItemRequest,
) -> PlayerResponse {
    let Some(skill_index) = req.skill_index else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::operators::UpgradeSpecializedSkillUseItem {
            char_inst_id: req.char_inst_id,
            skill_index,
            item_id: req.item_id,
            inst_id: req.inst_id.unwrap_or_default(),
        })
        .await
}

crate::bindings::player_commands! {
    set_equipment(req: request::SetEquipmentRequest) => player_ops::operators::SetEquipment {
        char_inst_id: req.char_inst_id,
        template_id: req.template_id,
        equip_id: req.equip_id,
    };
    unlock_equipment(req: request::UnlockEquipmentRequest) =>
        player_ops::operators::UnlockEquipment {
            char_inst_id: req.char_inst_id,
            template_id: req.template_id,
            equip_id: req.equip_id,
        };
    upgrade_equipment(req: request::UpgradeEquipmentRequest) =>
        player_ops::operators::UpgradeEquipment {
            char_inst_id: req.char_inst_id,
            template_id: req.template_id,
            equip_id: req.equip_id,
            target_level: req.target_level,
        };
    troop_unlock_special_operator_node(req: request::SpecialOperatorBoardUnlockNodeRequest) =>
        player_ops::collection::UnlockSpecialOperatorNode {
            inst_id: req.inst_id,
            node_id: req.node_id,
        };
}

pub(crate) async fn troop_pin_special_operator(
    ctx: PostContext<'_>,
    req: request::ChangePinnedSpecialOperatorRequest,
) -> PlayerResponse {
    let Some(inst_id) = req.inst_id else {
        return bad_request();
    };
    ctx.player()
        .execute(player_ops::collection::PinSpecialOperator { inst_id })
        .await
}

crate::bindings::player_commands! {
    lock_char(req: request::LockCharRequest) => player_ops::operators::LockChar {
        char_inst_ids: req.char_inst_ids.unwrap_or_default(),
    };
    sell_char(req: request::SellCharRequest) => player_ops::operators::SellChar {
        char_inst_ids: req.char_inst_ids.unwrap_or_default(),
    };
    char_build_get_sp_char_mission_reward(req: request::GetSpCharMissionRewardRequest) =>
        player_ops::collection::SpCharMissionReward {
            char_id: req.char_id,
            mission_id: req.mission_id,
        };
    char_build_addon_story_unlock(req: request::HandBookUnlockStoryCharBuildRequest) =>
        player_ops::collection::AddonStoryUnlock {
            char_id: req.char_id,
            story_id: req.story_id,
        };
    char_build_upgrade_specialization(req: request::CharBuildUpgradeSpecializationRequest) =>
        player_ops::building::UpgradeSpecialization {
            char_inst_id: req.char_inst_id,
            skill_index: req.skill_index,
            target_level: req.target_level,
        };
    char_build_complete_upgrade_specialization(_: request::CharBuildCompleteUpgradeSpecializationRequest) =>
        player_ops::building::CompleteUpgradeSpecialization {
            char_inst_id: None,
            target_skill: None,
        };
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
        let count = item.get("count").and_then(serde_json::Value::as_i64)?;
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
