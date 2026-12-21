use crate::{anyhow_to_shard, persist, PlayerWorker, ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_rules::{self as rules, char_growth::with_building_growth};

player_operation! { |uid, now|
    SetDefaultSkill { char_inst_id: i64, default_skill_index: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_DEFAULT_SKILL, |player, _| {
            let outcome = rules::set_default_skill(&mut player.player, char_inst_id, default_skill_index)?;
            operation_info!("player::operators", char_inst_id, default_skill_index, changed = outcome.changed, "setDefaultSkill");
            Ok(player.delta_reply(response::set_default_skill_body))
        });
    UpgradeSkill { char_inst_id: i64, target_level: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_SKILL, |player, package| {
            let outcome = rules::upgrade_skill(&mut player.player, package, now, char_inst_id, target_level)?;
            operation_info!("player::operators", char_inst_id, target_level, changed = outcome.changed, "upgradeSkill");
            Ok(player.delta_reply(response::upgrade_skill_body))
        });
    ChangeCharSkin { char_inst_id: i64, skin_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_CHAR_SKIN, |player, package| {
            let outcome = rules::change_char_skin(&mut player.player, package, char_inst_id, &skin_id)?;
            operation_info!("player::operators", char_inst_id, skin = %skin_id, changed = outcome.changed, "changeCharSkin");
            Ok(player.delta_reply(response::change_char_skin_body))
        });
    ChangeCharTemplate { char_inst_id: i64, template_id: String } [Ordinary] =>
        commit_building_scope_request(persist::OP_CHANGE_CHAR_TEMPLATE, Some(char_inst_id), |player, package| {
            let state = &mut player.player;
            let changed = rules::change_char_template(state, package, char_inst_id, &template_id)?.changed;
            if changed {
                if let (Some(package), Some(clock)) = (package, rules::accrue::building_clock(state)) {
                    rules::recompute_char_scales_at(state, Some(package), clock)?;
                }
            }
            operation_info!("player::operators", char_inst_id, template = %template_id, changed, "changeCharTemplate");
            Ok(player.delta_reply(response::change_char_template_body))
        });
    ChangeSkinSpState { skin_id: String, is_special: bool } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SKIN_SP_STATE, |player, package| {
            let outcome = rules::change_skin_sp_state(&mut player.player, package, &skin_id, is_special)?;
            operation_info!("player::operators", skin = %skin_id, is_special, changed = outcome.changed, "changeSkinSpState");
            Ok(player.delta_reply(response::change_skin_sp_state_body))
        });
    BoostPotential { char_inst_id: i64, item_id: String, target_rank: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_BOOST_POTENTIAL, |player, package| {
            let outcome = rules::boost_potential(
                &mut player.player,
                package,
                now,
                char_inst_id,
                &item_id,
                target_rank,
            )?;
            operation_info!("player::operators", char_inst_id, item = %item_id, changed = outcome.changed, "boostPotential");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::boost_potential_body(outcome.result, part.as_bytes())))
        });
    SetCharVoiceLan { char_list: Vec<i64>, voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_CHAR_VOICE_LAN, |player, package| {
            let outcome = rules::set_char_voice_lan(&mut player.player, package, &char_list, &voice_lan)?;
            operation_info!("player::operators", count = char_list.len(), voice_lan = %voice_lan, changed = outcome.changed, "setCharVoiceLan");
            Ok(player.delta_reply(response::set_char_voice_lan_body))
        });
    BatchSetCharVoiceLan { voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_BATCH_SET_CHAR_VOICE_LAN, |player, package| {
            let outcome = rules::batch_set_char_voice_lan(&mut player.player, package, &voice_lan)?;
            operation_info!("player::operators", voice_lan = %voice_lan, changed = outcome.changed, "batchSetCharVoiceLan");
            Ok(player.delta_reply(response::batch_set_char_voice_lan_body))
        });
    ChangeMarkStar { marks: serde_json::Map<String, serde_json::Value> } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_MARK_STAR, |player, _| {
            let outcome = rules::change_mark_star(&mut player.player, &marks)?;
            operation_info!("player::operators", count = marks.len(), changed = outcome.changed, "changeMarkStar");
            Ok(player.delta_reply(response::change_mark_star_body))
        });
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
        commit_building_scope_request(persist::OP_UPGRADE_CHAR, Some(char_inst_id), |player, package| {
            let outcome = with_building_growth(&mut player.player, package, char_inst_id, now, |state| {
                rules::upgrade_char(state, package, now, char_inst_id, &exp_mats)
            })?;
            operation_info!("player::operators", char_inst_id, mats = exp_mats.len(), changed = outcome.changed, "upgradeChar");
            Ok(player.delta_reply(response::upgrade_char_body))
        });
    EvolveChar { char_inst_id: i64, dest_evolve_phase: i64 } [Ordinary] =>
        commit_building_scope_request(persist::OP_EVOLVE_CHAR, Some(char_inst_id), |player, package| {
            let outcome = with_building_growth(&mut player.player, package, char_inst_id, now, |state| {
                rules::evolve_char(state, package, now, char_inst_id, dest_evolve_phase)
            })?;
            operation_info!("player::operators", char_inst_id, dest_evolve_phase, changed = outcome.changed, "evolveChar");
            Ok(player.delta_reply(response::evolve_char_body))
        });
    EvolveCharUseItem { char_inst_id: i64, item_id: String, inst_id: String } [Ordinary] =>
        commit_building_scope_request(persist::OP_EVOLVE_CHAR_USE_ITEM, Some(char_inst_id), |player, package| {
            let outcome = with_building_growth(&mut player.player, package, char_inst_id, now, |state| {
                rules::evolve_char_use_item(state, package, char_inst_id, &item_id, &inst_id, now)
            })?;
            operation_info!("player::operators", char_inst_id, item = %item_id, changed = outcome.changed, "evolveCharUseItem");
            Ok(player.delta_reply(response::evolve_char_use_item_body))
        });
    UpgradeCharLevelMaxUseItem { char_inst_id: i64, item_id: String, inst_id: String } [Ordinary] =>
        commit_building_scope_request(persist::OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, Some(char_inst_id), |player, package| {
            let outcome = with_building_growth(&mut player.player, package, char_inst_id, now, |state| {
                rules::upgrade_char_level_max_use_item(
                    state, package, char_inst_id, &item_id, &inst_id, now,
                )
            })?;
            operation_info!("player::operators", char_inst_id, item = %item_id, changed = outcome.changed, "upgradeCharLevelMaxUseItem");
            Ok(player.delta_reply(response::upgrade_char_level_max_use_item_body))
        });
    UpgradeSpecializedSkillUseItem {
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM, |player, package| {
            let outcome = rules::upgrade_specialized_skill_use_item(
                &mut player.player,
                package,
                char_inst_id,
                skill_index,
                &item_id,
                &inst_id,
                now,
            )?;
            operation_info!("player::operators", char_inst_id, skill_index, item = %item_id, changed = outcome.changed, "upgradeSpecializedSkillUseItem");
            Ok(player.delta_reply(response::upgrade_specialized_skill_use_item_body))
        });
    SetEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_EQUIPMENT, |player, package| {
            let outcome = rules::set_equipment(
                &mut player.player,
                package,
                char_inst_id,
                template_id.as_deref(),
                &equip_id,
            )?;
            operation_info!("player::operators", char_inst_id, equip = %equip_id, changed = outcome.changed, "setEquipment");
            Ok(player.delta_reply(response::set_equipment_body))
        });
    UnlockEquipment { char_inst_id: i64, template_id: Option<String>, equip_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_UNLOCK_EQUIPMENT, |player, package| {
            let outcome = rules::unlock_equipment(
                &mut player.player,
                package,
                now,
                char_inst_id,
                template_id.as_deref(),
                &equip_id,
            )?;
            operation_info!("player::operators", char_inst_id, equip = %equip_id, changed = outcome.changed, "unlockEquipment");
            if outcome.result != 0 {
                return Err(rules::RuleError::bad_request("无法解锁该模组：请检查干员、解锁条件与材料").into());
            }
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::unlock_equipment_body(outcome.result, part.as_bytes())))
        });
    UpgradeEquipment {
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_EQUIPMENT, |player, package| {
            let outcome = rules::upgrade_equipment(
                &mut player.player,
                package,
                now,
                char_inst_id,
                template_id.as_deref(),
                &equip_id,
                target_level,
            )?;
            operation_info!("player::operators", char_inst_id, equip = %equip_id, target_level, changed = outcome.changed, "upgradeEquipment");
            if outcome.result != 0 {
                return Err(rules::RuleError::bad_request("无法升级该模组：请检查目标等级、信赖与材料").into());
            }
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::upgrade_equipment_body(outcome.result, part.as_bytes())))
        });
    SquadFormation { squad_id: i64, slots: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_SQUAD_FORMATION, |player, _| {
            let changed = rules::squad_formation(&mut player.player, player.package.as_deref(), squad_id, &slots)?;
            operation_info!("player::progression", squad_id, changed, "squadFormation");
            Ok(player.delta_reply(response::quest_squad_formation_body))
        });
    ChangeSquadName { squad_id: i64, name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SQUAD_NAME, |player, _| {
            let changed = rules::change_squad_name(&mut player.player, player.package.as_deref(), squad_id, &name)?;
            operation_info!("player::progression", squad_id, changed, "changeSquadName");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::quest_change_squad_name_body(
                b"0",
                part.as_bytes(),
            )))
        });
}

impl PlayerWorker {
    fn validated_char_delta(&mut self, char_inst_ids: &[i64], encode: fn(&[u8]) -> Vec<u8>) -> ShardResult {
        rules::validate_char_instances(&mut self.player, char_inst_ids)?;
        Ok(self.delta_reply(encode))
    }
}
