use crate::{anyhow_to_shard, persist};
use dtnext_contract::response;

player_operation! { |uid, now|
    SetDefaultSkill { char_inst_id: i64, default_skill_index: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_DEFAULT_SKILL, |player, _|
            player.set_default_skill_response(char_inst_id, default_skill_index));
    UpgradeSkill { char_inst_id: i64, target_level: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_SKILL, |player, package|
            player.upgrade_skill_response(now, char_inst_id, target_level, package));
    ChangeCharSkin { char_inst_id: i64, skin_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_CHAR_SKIN, |player, package|
            player.change_char_skin_response(char_inst_id, &skin_id, package));
    ChangeCharTemplate { char_inst_id: i64, template_id: String } [Ordinary] =>
        commit_building_scope_request(persist::OP_CHANGE_CHAR_TEMPLATE, Some(char_inst_id), |player, package|
            player.change_char_template_response(char_inst_id, &template_id, package));
    ChangeSkinSpState { skin_id: String, is_special: bool } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SKIN_SP_STATE, |player, package|
            player.change_skin_sp_state_response(&skin_id, is_special, package));
    BoostPotential { char_inst_id: i64, item_id: String, target_rank: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_BOOST_POTENTIAL, |player, package|
            player.boost_potential_response(now, char_inst_id, &item_id, target_rank, package));
    SetCharVoiceLan { char_list: Vec<i64>, voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_CHAR_VOICE_LAN, |player, package|
            player.set_char_voice_lan_response(&char_list, &voice_lan, package));
    BatchSetCharVoiceLan { voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_BATCH_SET_CHAR_VOICE_LAN, |player, package|
            player.batch_set_char_voice_lan_response(&voice_lan, package));
    ChangeMarkStar { marks: serde_json::Map<String, serde_json::Value> } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_MARK_STAR, |player, _|
            player.change_mark_star_response(&marks));
}

player_operation! {
    LockChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?
            .validated_char_delta(&char_inst_ids, response::lock_char_body)
}

player_operation! {
    SellChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?
            .validated_char_delta(&char_inst_ids, response::sell_char_body)
}

player_operation! { |uid, now|
    UpgradeChar { char_inst_id: i64, exp_mats: Vec<(String, i64)> } [Ordinary] =>
        commit_building_scope_request(persist::OP_UPGRADE_CHAR, Some(char_inst_id), |player, package|
            player.upgrade_char_response(now, char_inst_id, &exp_mats, package));
    EvolveChar { char_inst_id: i64, dest_evolve_phase: i64 } [Ordinary] =>
        commit_building_scope_request(persist::OP_EVOLVE_CHAR, Some(char_inst_id), |player, package|
            player.evolve_char_response(now, char_inst_id, dest_evolve_phase, package));
    EvolveCharUseItem { char_inst_id: i64, item_id: String, inst_id: String } [Ordinary] =>
        commit_building_scope_request(persist::OP_EVOLVE_CHAR_USE_ITEM, Some(char_inst_id), |player, package|
            player.evolve_char_use_item_response(char_inst_id, &item_id, &inst_id, now, package));
    UpgradeCharLevelMaxUseItem { char_inst_id: i64, item_id: String, inst_id: String } [Ordinary] =>
        commit_building_scope_request(
            persist::OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, Some(char_inst_id),
            |player, package| player.upgrade_char_level_max_use_item_response(
                char_inst_id, &item_id, &inst_id, now, package,
            ),
        );
    UpgradeSpecializedSkillUseItem {
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM, |player, package| {
            player.upgrade_specialized_skill_use_item_response(
                char_inst_id, skill_index, &item_id, &inst_id, now, package,
            )
        });
    SetEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_EQUIPMENT, |player, package|
            player.set_equipment_response(char_inst_id, template_id.as_deref(), &equip_id, package));
    UnlockEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_UNLOCK_EQUIPMENT, |player, package|
            player.unlock_equipment_response(now, char_inst_id, template_id.as_deref(), &equip_id, package));
    UpgradeEquipment {
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_EQUIPMENT, |player, package| {
            player.upgrade_equipment_response(
                now, char_inst_id, template_id.as_deref(), &equip_id, target_level, package,
            )
        });
    SquadFormation { squad_id: i64, slots: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_SQUAD_FORMATION, |player, _|
            player.squad_formation_response(squad_id, &slots));
    ChangeSquadName { squad_id: i64, name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SQUAD_NAME, |player, _|
            player.change_squad_name_response(squad_id, &name));
}
