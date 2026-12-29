use crate::{anyhow_to_shard, persist, PlayerWorker, ShardResult};
use dtnext_contract::response;
use dtnext_rules::{self as rules, char_growth::with_building_growth};

player_rules! { |now, player|
    SetDefaultSkill(req: SetDefaultSkillRequest) [commit_action OP_SET_DEFAULT_SKILL]
        |_| outcome = rules::set_default_skill(req.char_inst_id, req.default_skill_index)
        log("player::operators", char_inst_id = req.char_inst_id,
            default_skill_index = req.default_skill_index, changed = outcome.changed, "setDefaultSkill")
        => operators_set_default_skill_body;
    UpgradeSkill(req: UpgradeSkillRequest) [commit_action OP_UPGRADE_SKILL]
        |package| outcome = rules::upgrade_skill(package, now, req.char_inst_id, req.target_level)
        log("player::operators", char_inst_id = req.char_inst_id, target_level = req.target_level,
            changed = outcome.changed, "upgradeSkill")
        => operators_upgrade_skill_body;
    ChangeCharSkin(req: ChangeCharSkinRequest) [commit_action OP_CHANGE_CHAR_SKIN]
        |package| outcome = rules::change_char_skin(package, req.char_inst_id, &req.skin_id)
        log("player::operators", char_inst_id = req.char_inst_id, skin = %req.skin_id,
            changed = outcome.changed, "changeCharSkin")
        => operators_change_char_skin_body;
    ChangeSkinSpState(req: ChangeCharSkinSpStateRequest) [commit_action OP_CHANGE_SKIN_SP_STATE]
        |package| outcome = rules::change_skin_sp_state(package, &req.skin_id, req.is_special)
        log("player::operators", skin = %req.skin_id, is_special = req.is_special,
            changed = outcome.changed, "changeSkinSpState")
        => operators_change_skin_sp_state_body;
    BoostPotential(req: BoostPotentialRequest) [commit_action OP_BOOST_POTENTIAL]
        |package| outcome = rules::boost_potential(package, now, req.char_inst_id, &req.item_id, req.target_rank)
        log("player::operators", char_inst_id = req.char_inst_id, item = %req.item_id,
            changed = outcome.changed, "boostPotential")
        => operators_boost_potential_body(outcome.result);
    SetCharVoiceLan(req: SetCharVoiceLanRequest) [commit_action OP_SET_CHAR_VOICE_LAN]
        |package| outcome = rules::set_char_voice_lan(package, &req.char_list, &req.voice_lan)
        log("player::operators", count = req.char_list.len(), voice_lan = %req.voice_lan,
            changed = outcome.changed, "setCharVoiceLan")
        => operators_set_char_voice_lan_body;
    BatchSetCharVoiceLan(req: BatchSetCharVoiceLanRequest) [commit_action OP_BATCH_SET_CHAR_VOICE_LAN]
        |package| outcome = rules::batch_set_char_voice_lan(package, &req.voice_lan)
        log("player::operators", voice_lan = %req.voice_lan, changed = outcome.changed, "batchSetCharVoiceLan")
        => operators_batch_set_char_voice_lan_body;
    ChangeMarkStar { marks: serde_json::Map<String, serde_json::Value> } [commit_action OP_CHANGE_MARK_STAR]
        |_| outcome = rules::change_mark_star(&marks)
        log("player::operators", count = marks.len(), changed = outcome.changed, "changeMarkStar")
        => operators_change_mark_star_body;
    UpgradeSpecializedSkillUseItem {
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
    }
        [commit_action OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM]
        |package| outcome = rules::upgrade_specialized_skill_use_item(package, char_inst_id, skill_index, &item_id, &inst_id, now)
        log("player::operators", char_inst_id, skill_index, item = %item_id, changed = outcome.changed, "upgradeSpecializedSkillUseItem")
        => operators_upgrade_specialized_skill_use_item_body;
    UnlockEquipment(req: UnlockEquipmentRequest) [commit_action OP_UNLOCK_EQUIPMENT]
        |package| outcome = rules::unlock_equipment(
            package, now, req.char_inst_id, req.template_id.as_deref(), &req.equip_id,
        )
        log("player::operators", char_inst_id = req.char_inst_id, equip = %req.equip_id,
            changed = outcome.changed, "unlockEquipment")
        reject(outcome.result != 0, "无法解锁该模组：请检查干员、解锁条件与材料")
        => operators_unlock_equipment_body(outcome.result);
    UpgradeEquipment(req: UpgradeEquipmentRequest) [commit_action OP_UPGRADE_EQUIPMENT]
        |package| outcome = rules::upgrade_equipment(
            package, now, req.char_inst_id, req.template_id.as_deref(), &req.equip_id, req.target_level,
        )
        log("player::operators", char_inst_id = req.char_inst_id, equip = %req.equip_id,
            target_level = req.target_level, changed = outcome.changed, "upgradeEquipment")
        reject(outcome.result != 0, "无法升级该模组：请检查目标等级、信赖与材料")
        => operators_upgrade_equipment_body(outcome.result);
    SetEquipment(req: SetEquipmentRequest) [commit_action OP_SET_EQUIPMENT]
        |package| outcome = rules::set_equipment(package, req.char_inst_id, req.template_id.as_deref(), &req.equip_id)
        log("player::operators", char_inst_id = req.char_inst_id, equip = %req.equip_id,
            changed = outcome.changed, "setEquipment")
        => operators_set_equipment_body;
    SquadFormation { squad_id: i64, slots: serde_json::Value } [commit_action OP_SQUAD_FORMATION]
        |_| changed = rules::squad_formation(player.package.as_deref(), squad_id, &slots)
        log("player::progression", squad_id, changed, "squadFormation") => progression_quest_squad_formation_body;
    ChangeSquadName { squad_id: i64, name: String } [commit_action OP_CHANGE_SQUAD_NAME]
        |_| changed = rules::change_squad_name(player.package.as_deref(), squad_id, &name)
        log("player::progression", squad_id, changed, "changeSquadName") => progression_quest_change_squad_name_body;
}

player_operation! { |uid, now|
    ChangeCharTemplate { char_inst_id: i64, template_id: String } [Ordinary] =>
        request(persist::OP_CHANGE_CHAR_TEMPLATE).commit_building_scope(Some(char_inst_id), |player, package| {
            let state = &mut player.player;
            let changed = rules::change_char_template(state, package, char_inst_id, &template_id)?.changed;
            if changed {
                if let (Some(package), Some(clock)) = (package, rules::accrue::building_clock(state)) {
                    rules::recompute_char_scales_at(state, Some(package), clock)?;
                }
            }
            operation_info!("player::operators", char_inst_id, template = %template_id, changed, "changeCharTemplate");
            Ok(player.delta_reply(response::operators_change_char_template_body))
        });
}

player_operation! {
    LockChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?
            .validated_char_delta(&char_inst_ids, response::operators_lock_char_body)
}

player_operation! {
    SellChar { char_inst_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?
            .validated_char_delta(&char_inst_ids, response::operators_sell_char_body)
}

macro_rules! growth_operations {
    (|$now:ident, $id:ident, $outcome:ident| $(
        $command:ident { $($arg:ident: $ty:ty),+ } [$op:ident]
        $rule:ident($($param:expr),*) log($($log:tt)+) => $reply:ident;
    )+) => {
        player_operation! { |uid, $now|
            $($command { $id: i64, $($arg: $ty),+ } [Ordinary] =>
                request(persist::$op).commit_building_scope(Some($id), |player, package| {
                    player.player.record_rule(stringify!(rules::$rule));
                    let $outcome = with_building_growth(&mut player.player, package, $id, $now, |state| {
                        rules::$rule(state, package, $($param),*)
                    })?;
                    operation_info!("player::operators", $id, $($log)+);
                    Ok(player.delta_reply(response::$reply))
                });)+
        }
    };
}

growth_operations! { |now, char_inst_id, outcome|
    UpgradeChar { exp_mats: Vec<(String, i64)> } [OP_UPGRADE_CHAR]
        upgrade_char(now, char_inst_id, &exp_mats)
        log(mats = exp_mats.len(), changed = outcome.changed, "upgradeChar") => operators_upgrade_char_body;
    EvolveChar { dest_evolve_phase: i64 } [OP_EVOLVE_CHAR]
        evolve_char(now, char_inst_id, dest_evolve_phase)
        log(dest_evolve_phase, changed = outcome.changed, "evolveChar") => operators_evolve_char_body;
    EvolveCharUseItem { item_id: String, inst_id: String } [OP_EVOLVE_CHAR_USE_ITEM]
        evolve_char_use_item(char_inst_id, &item_id, &inst_id, now)
        log(item = %item_id, changed = outcome.changed, "evolveCharUseItem") => operators_evolve_char_use_item_body;
    UpgradeCharLevelMaxUseItem { item_id: String, inst_id: String } [OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM]
        upgrade_char_level_max_use_item(char_inst_id, &item_id, &inst_id, now)
        log(item = %item_id, changed = outcome.changed, "upgradeCharLevelMaxUseItem") => operators_upgrade_char_level_max_use_item_body;
}

impl PlayerWorker {
    fn validated_char_delta(&mut self, char_inst_ids: &[i64], encode: fn(&[u8]) -> Vec<u8>) -> ShardResult {
        rules::validate_char_instances(&mut self.player, char_inst_ids)?;
        Ok(self.delta_reply(encode))
    }
}
