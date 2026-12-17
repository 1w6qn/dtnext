use crate::*;
use crate::persist::{
    OP_BATCH_SET_CHAR_VOICE_LAN, OP_BOOST_POTENTIAL, OP_CHANGE_CHAR_SKIN, OP_CHANGE_CHAR_TEMPLATE,
    OP_CHANGE_MARK_STAR, OP_CHANGE_SKIN_SP_STATE, OP_CHANGE_SQUAD_NAME, OP_EVOLVE_CHAR,
    OP_EVOLVE_CHAR_USE_ITEM, OP_SET_CHAR_VOICE_LAN, OP_SET_DEFAULT_SKILL, OP_SET_EQUIPMENT,
    OP_SQUAD_FORMATION, OP_UNLOCK_EQUIPMENT, OP_UPGRADE_CHAR, OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM,
    OP_UPGRADE_EQUIPMENT, OP_UPGRADE_SKILL, OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM,
};

impl ShardWorker {
    pub(crate) fn set_default_skill(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        default_skill_index: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_DEFAULT_SKILL, |p, _| p.set_default_skill_response(char_inst_id, default_skill_index))
    }

    pub(crate) fn upgrade_skill(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_UPGRADE_SKILL, |player, package| {
            player.upgrade_skill_response(now, char_inst_id, target_level, package)
        })
    }

    pub(crate) fn change_char_skin(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skin_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_CHAR_SKIN, |p, package| p.change_char_skin_response(char_inst_id, skin_id, package))
    }

    pub(crate) fn change_char_template(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: &str,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_CHANGE_CHAR_TEMPLATE,
            Some(char_inst_id),
            |player, package| {
                player.change_char_template_response(char_inst_id, template_id, package)
            },
        )
    }

    pub(crate) fn change_skin_sp_state(
        &mut self,
        uid: &str,
        now: i64,
        skin_id: &str,
        is_special: bool,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_SKIN_SP_STATE, |p, package| p.change_skin_sp_state_response(skin_id, is_special, package))
    }

    pub(crate) fn boost_potential(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        target_rank: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BOOST_POTENTIAL, |p, package| p.boost_potential_response(now, char_inst_id, item_id, target_rank, package))
    }

    pub(crate) fn set_char_voice_lan(
        &mut self,
        uid: &str,
        now: i64,
        char_list: &[i64],
        voice_lan: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_CHAR_VOICE_LAN, |p, package| p.set_char_voice_lan_response(char_list, voice_lan, package))
    }

    pub(crate) fn batch_set_char_voice_lan(&mut self, uid: &str, now: i64, voice_lan: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BATCH_SET_CHAR_VOICE_LAN, |p, package| p.batch_set_char_voice_lan_response(voice_lan, package))
    }

    pub(crate) fn change_mark_star(
        &mut self,
        uid: &str,
        now: i64,
        marks: &serde_json::Map<String, serde_json::Value>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_MARK_STAR, |p, _| p.change_mark_star_response(marks))
    }

    pub(crate) fn upgrade_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        exp_mats: &[(String, i64)],
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_UPGRADE_CHAR,
            Some(char_inst_id),
            |player, package| player.upgrade_char_response(now, char_inst_id, exp_mats, package),
        )
    }

    pub(crate) fn evolve_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_EVOLVE_CHAR,
            Some(char_inst_id),
            |player, package| {
                player.evolve_char_response(now, char_inst_id, dest_evolve_phase, package)
            },
        )
    }

    pub(crate) fn evolve_char_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_EVOLVE_CHAR_USE_ITEM,
            Some(char_inst_id),
            |player, package| {
                player.evolve_char_use_item_response(char_inst_id, item_id, inst_id, now, package)
            },
        )
    }

    pub(crate) fn upgrade_char_level_max_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM,
            Some(char_inst_id),
            |player, package| {
                player.upgrade_char_level_max_use_item_response(
                    char_inst_id,
                    item_id,
                    inst_id,
                    now,
                    package,
                )
            },
        )
    }

    pub(crate) fn upgrade_specialized_skill_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skill_index: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM, |p, package| p.upgrade_specialized_skill_use_item_response(char_inst_id, skill_index, item_id, inst_id, now, package))
    }

    pub(crate) fn set_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_EQUIPMENT, |p, package| p.set_equipment_response(char_inst_id, template_id, equip_id, package))
    }

    pub(crate) fn unlock_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_UNLOCK_EQUIPMENT,
            |player, package| {
                player.unlock_equipment_response(now, char_inst_id, template_id, equip_id, package)
            },
        )
    }

    pub(crate) fn upgrade_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        target_level: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_UPGRADE_EQUIPMENT,
            |player, package| {
                player.upgrade_equipment_response(
                    now,
                    char_inst_id,
                    template_id,
                    equip_id,
                    target_level,
                    package,
                )
            },
        )
    }

    pub(crate) fn squad_formation(
        &mut self,
        uid: &str,
        now: i64,
        squad_id: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SQUAD_FORMATION, |player, _| {
            player.squad_formation_response(squad_id, slots)
        })
    }

    pub(crate) fn change_squad_name(&mut self, uid: &str, now: i64, squad_id: i64, name: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_SQUAD_NAME, |player, _| {
            player.change_squad_name_response(squad_id, name)
        })
    }

    pub(super) fn lock_char(&mut self, uid: &str, char_inst_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.lock_char_response(char_inst_ids)
    }

    pub(super) fn sell_char(&mut self, uid: &str, char_inst_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.sell_char_response(char_inst_ids)
    }
}
