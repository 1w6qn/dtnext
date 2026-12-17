use crate::*;
use crate::persist::{
    OP_BIND_NICK_NAME, OP_CHANGE_AVATAR, OP_CHANGE_RESUME, OP_CHANGE_SECRETARY,
    OP_CHAR_ROTATION_CREATE_PRESET, OP_CHAR_ROTATION_DELETE_PRESET, OP_CHAR_ROTATION_SET_CURRENT,
    OP_CHAR_ROTATION_UPDATE_PRESET, OP_EDIT_NAME_CARD, OP_NPC_AUDIO_CHANGE_LAN, OP_SET_BACKGROUND,
    OP_SET_HOME_THEME, OP_SET_LOW_POWER, OP_USE_RENAME_CARD,
};

impl ShardWorker {
    pub(crate) fn set_home_theme(&mut self, uid: &str, now: i64, theme_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_HOME_THEME, |p, package| p.set_home_theme_response(theme_id, package))
    }

    pub(crate) fn set_background(&mut self, uid: &str, now: i64, bg_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_BACKGROUND, |p, package| p.set_background_response(bg_id, package))
    }

    pub(super) fn bind_birthday(&mut self, uid: &str, now: i64, month: i64, day: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_BIND_BIRTHDAY, |player, _| {
            dtnext_rules::birthday::bind_birthday(&mut player.player, month, day)?;
            Ok(player.delta_reply(response::bind_birthday_body))
        })
    }

    pub(super) fn confirm_share_mission(&mut self, uid: &str, now: i64, share_mission_id: &str) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_CONFIRM_SHARE_MISSION, "分享任务数据未加载", |player, package| {
            let items = dtnext_rules::share::confirm_share_mission(
                &mut player.player, package, now, share_mission_id,
            )?;
            let items = serde_json::to_vec(&items)?;
            let part = player.take_delta_part();
            Ok(response::confirm_share_mission_body(&items, part.as_bytes()))
        })
    }

    pub(super) fn set_friend_private(&mut self, uid: &str, now: i64, enabled: bool) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_SET_FRIEND_PRIVATE, |player, _| {
            dtnext_rules::social_profile::set_friend_private(&mut player.player, enabled)?;
            Ok(player.delta_reply(response::set_friend_private_body))
        })
    }

    pub(crate) fn set_low_power(&mut self, uid: &str, now: i64, new_value: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_SET_LOW_POWER, |p, _| p.set_low_power_response(new_value))
    }

    pub(crate) fn npc_audio_change_lan(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        voice_lan: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_NPC_AUDIO_CHANGE_LAN, |p, package| p.npc_audio_change_lan_response(char_id, voice_lan, package))
    }

    pub(super) fn char_rotation_set_preset_random(
        &mut self, uid: &str, now: i64, enabled: bool, preset_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_CHAR_ROTATION_SET_PRESET_RANDOM, |player, package| {
            player.char_rotation_set_preset_random_response(enabled, preset_id, package)
        })
    }

    /// 先校验完整外观，再冻结构成界面所需的实际状态。
    pub(super) fn char_rotation_set_current(&mut self, uid: &str, now: i64, preset_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHAR_ROTATION_SET_CURRENT, |player, package| {
            player.char_rotation_set_current_response(preset_id, package)
        })
    }

    pub(super) fn char_rotation_create_preset(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHAR_ROTATION_CREATE_PRESET, |p, package| p.char_rotation_create_preset_response(package))
    }

    pub(super) fn char_rotation_delete_preset(&mut self, uid: &str, now: i64, preset_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHAR_ROTATION_DELETE_PRESET, |p, _| p.char_rotation_delete_preset_response(preset_id))
    }

    pub(super) fn char_rotation_update_preset(
        &mut self,
        uid: &str,
        now: i64,
        preset_id: &str,
        flag: i64,
        data: &serde_json::Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHAR_ROTATION_UPDATE_PRESET, |p, package| p.char_rotation_update_preset_response(preset_id, flag, data, package))
    }

    pub(crate) fn edit_name_card(
        &mut self,
        uid: &str,
        now: i64,
        flag: i64,
        content: &serde_json::Value,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EDIT_NAME_CARD, |p, package| p.edit_name_card_response(flag, content, package))
    }

    pub(crate) fn change_secretary(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skin_id: Option<&str>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_SECRETARY, |player, _| {
            player.change_secretary_response(char_inst_id, skin_id)
        })
    }

    pub(crate) fn change_avatar(
        &mut self,
        uid: &str,
        now: i64,
        avatar_type: &str,
        avatar_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_AVATAR, |player, package| {
            player.change_avatar_response(avatar_type, avatar_id, package)
        })
    }

    pub(crate) fn change_resume(&mut self, uid: &str, now: i64, resume: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHANGE_RESUME, |player, _| {
            player.change_resume_response(resume)
        })
    }

    pub(crate) fn bind_nick_name(&mut self, uid: &str, now: i64, nick_name: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BIND_NICK_NAME, |player, _| {
            player.bind_nick_name_response(nick_name)
        })
    }

    pub(crate) fn use_rename_card(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<i64>,
        nick_name: &str,
    ) -> ShardResult {
        let inst = inst_id.map(|value| value.to_string());
        self.commit_user_request_checked(uid, now, OP_USE_RENAME_CARD, |player, package| {
            player.use_rename_card_response(now, item_id, inst.as_deref(), nick_name, package)
        })
    }
}
