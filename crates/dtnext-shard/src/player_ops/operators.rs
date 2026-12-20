use crate::{anyhow_to_shard, persist};
use dtnext_contract::response;

player_operation! {
    SetDefaultSkill { char_inst_id: i64, default_skill_index: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_DEFAULT_SKILL, |player, _| {
            player.set_default_skill_response(char_inst_id, default_skill_index)
        })
}

player_operation! {
    UpgradeSkill { char_inst_id: i64, target_level: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UPGRADE_SKILL, |player, package| {
            player.upgrade_skill_response(now, char_inst_id, target_level, package)
        })
}

player_operation! {
    ChangeCharSkin { char_inst_id: i64, skin_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_CHAR_SKIN, |player, package| {
            player.change_char_skin_response(char_inst_id, &skin_id, package)
        })
}

player_operation! {
    ChangeCharTemplate { char_inst_id: i64, template_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_CHANGE_CHAR_TEMPLATE, Some(char_inst_id), |player, package| {
            player.change_char_template_response(char_inst_id, &template_id, package)
        })
}

player_operation! {
    ChangeSkinSpState { skin_id: String, is_special: bool }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_SKIN_SP_STATE, |player, package| {
            player.change_skin_sp_state_response(&skin_id, is_special, package)
        })
}

player_operation! {
    BoostPotential { char_inst_id: i64, item_id: String, target_rank: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_BOOST_POTENTIAL, |player, package| {
            player.boost_potential_response(now, char_inst_id, &item_id, target_rank, package)
        })
}

player_operation! {
    SetCharVoiceLan { char_list: Vec<i64>, voice_lan: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_CHAR_VOICE_LAN, |player, package| {
            player.set_char_voice_lan_response(&char_list, &voice_lan, package)
        })
}

player_operation! {
    BatchSetCharVoiceLan { voice_lan: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_BATCH_SET_CHAR_VOICE_LAN, |player, package| {
            player.batch_set_char_voice_lan_response(&voice_lan, package)
        })
}

player_operation! {
    ChangeMarkStar { marks: serde_json::Map<String, serde_json::Value> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_MARK_STAR, |player, _| {
            player.change_mark_star_response(&marks)
        })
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

player_operation! {
    UpgradeChar { char_inst_id: i64, exp_mats: Vec<(String, i64)> }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_UPGRADE_CHAR, Some(char_inst_id), |player, package| {
            player.upgrade_char_response(now, char_inst_id, &exp_mats, package)
        })
}

player_operation! {
    EvolveChar { char_inst_id: i64, dest_evolve_phase: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_EVOLVE_CHAR, Some(char_inst_id), |player, package| {
            player.evolve_char_response(now, char_inst_id, dest_evolve_phase, package)
        })
}

player_operation! {
    EvolveCharUseItem { char_inst_id: i64, item_id: String, inst_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_EVOLVE_CHAR_USE_ITEM, Some(char_inst_id), |player, package| {
            player.evolve_char_use_item_response(char_inst_id, &item_id, &inst_id, now, package)
        })
}

player_operation! {
    UpgradeCharLevelMaxUseItem { char_inst_id: i64, item_id: String, inst_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, Some(char_inst_id), |player, package| {
            player.upgrade_char_level_max_use_item_response(char_inst_id, &item_id, &inst_id, now, package)
        })
}

player_operation! {
    UpgradeSpecializedSkillUseItem {
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
    }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM, |player, package| {
            player.upgrade_specialized_skill_use_item_response(
                char_inst_id, skill_index, &item_id, &inst_id, now, package,
            )
        })
}

player_operation! {
    SetEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_EQUIPMENT, |player, package| {
            player.set_equipment_response(char_inst_id, template_id.as_deref(), &equip_id, package)
        })
}

player_operation! {
    UnlockEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UNLOCK_EQUIPMENT, |player, package| {
            player.unlock_equipment_response(now, char_inst_id, template_id.as_deref(), &equip_id, package)
        })
}

player_operation! {
    UpgradeEquipment {
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
    }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UPGRADE_EQUIPMENT, |player, package| {
            player.upgrade_equipment_response(
                now, char_inst_id, template_id.as_deref(), &equip_id, target_level, package,
            )
        })
}

player_operation! {
    SquadFormation { squad_id: i64, slots: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SQUAD_FORMATION, |player, _| {
            player.squad_formation_response(squad_id, &slots)
        })
}

player_operation! {
    ChangeSquadName { squad_id: i64, name: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_SQUAD_NAME, |player, _| {
            player.change_squad_name_response(squad_id, &name)
        })
}
