mod worker;

player_operation! {
    SetDefaultSkill { char_inst_id: i64, default_skill_index: i64 }
    [Ordinary] |worker, uid, now|
        worker.set_default_skill(uid, now, char_inst_id, default_skill_index)
}

player_operation! {
    UpgradeSkill { char_inst_id: i64, target_level: i64 }
    [Ordinary] |worker, uid, now| worker.upgrade_skill(uid, now, char_inst_id, target_level)
}

player_operation! {
    ChangeCharSkin { char_inst_id: i64, skin_id: String }
    [Ordinary] |worker, uid, now| worker.change_char_skin(uid, now, char_inst_id, &skin_id)
}

player_operation! {
    ChangeCharTemplate { char_inst_id: i64, template_id: String }
    [Ordinary] |worker, uid, now| worker.change_char_template(uid, now, char_inst_id, &template_id)
}

player_operation! {
    ChangeSkinSpState { skin_id: String, is_special: bool }
    [Ordinary] |worker, uid, now| worker.change_skin_sp_state(uid, now, &skin_id, is_special)
}

player_operation! {
    BoostPotential { char_inst_id: i64, item_id: String, target_rank: i64 }
    [Ordinary] |worker, uid, now|
        worker.boost_potential(uid, now, char_inst_id, &item_id, target_rank)
}

player_operation! {
    SetCharVoiceLan { char_list: Vec<i64>, voice_lan: String }
    [Ordinary] |worker, uid, now| worker.set_char_voice_lan(uid, now, &char_list, &voice_lan)
}

player_operation! {
    BatchSetCharVoiceLan { voice_lan: String }
    [Ordinary] |worker, uid, now| worker.batch_set_char_voice_lan(uid, now, &voice_lan)
}

player_operation! {
    ChangeMarkStar { marks: serde_json::Map<String, serde_json::Value> }
    [Ordinary] |worker, uid, now| worker.change_mark_star(uid, now, &marks)
}

player_operation! {
    LockChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now| worker.lock_char(uid, &char_inst_ids)
}

player_operation! {
    SellChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now| worker.sell_char(uid, &char_inst_ids)
}

player_operation! {
    UpgradeChar { char_inst_id: i64, exp_mats: Vec<(String, i64)> }
    [Ordinary] |worker, uid, now| worker.upgrade_char(uid, now, char_inst_id, &exp_mats)
}

player_operation! {
    EvolveChar { char_inst_id: i64, dest_evolve_phase: i64 }
    [Ordinary] |worker, uid, now| worker.evolve_char(uid, now, char_inst_id, dest_evolve_phase)
}

player_operation! {
    EvolveCharUseItem { char_inst_id: i64, item_id: String, inst_id: String }
    [Ordinary] |worker, uid, now|
        worker.evolve_char_use_item(uid, now, char_inst_id, &item_id, &inst_id)
}

player_operation! {
    UpgradeCharLevelMaxUseItem { char_inst_id: i64, item_id: String, inst_id: String }
    [Ordinary] |worker, uid, now|
        worker.upgrade_char_level_max_use_item(uid, now, char_inst_id, &item_id, &inst_id)
}

player_operation! {
    UpgradeSpecializedSkillUseItem {
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
    }
    [Ordinary] |worker, uid, now|
        worker.upgrade_specialized_skill_use_item(
            uid,
            now,
            char_inst_id,
            skill_index,
            &item_id,
            &inst_id,
        )
}

player_operation! {
    SetEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String }
    [Ordinary] |worker, uid, now|
        worker.set_equipment(uid, now, char_inst_id, template_id.as_deref(), &equip_id)
}

player_operation! {
    UnlockEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String }
    [Ordinary] |worker, uid, now|
        worker.unlock_equipment(uid, now, char_inst_id, template_id.as_deref(), &equip_id)
}

player_operation! {
    UpgradeEquipment {
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
    }
    [Ordinary] |worker, uid, now|
        worker.upgrade_equipment(
            uid,
            now,
            char_inst_id,
            template_id.as_deref(),
            &equip_id,
            target_level,
        )
}

player_operation! {
    SquadFormation { squad_id: i64, slots: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.squad_formation(uid, now, squad_id, &slots)
}

player_operation! {
    ChangeSquadName { squad_id: i64, name: String }
    [Ordinary] |worker, uid, now| worker.change_squad_name(uid, now, squad_id, &name)
}
