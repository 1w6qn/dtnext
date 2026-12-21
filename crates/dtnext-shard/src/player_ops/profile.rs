use crate::persist;
use dtnext_contract::response;

player_operation! { |uid, now|
    ChangeSecretary { char_inst_id: i64, skin_id: Option<String> } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SECRETARY, |player, _|
            player.change_secretary_response(char_inst_id, skin_id.as_deref()));
    ChangeAvatar { avatar_type: String, avatar_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_AVATAR, |player, package|
            player.change_avatar_response(&avatar_type, &avatar_id, package));
    ChangeResume { resume: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_RESUME, |player, _|
            player.change_resume_response(&resume));
    BindNickName { nick_name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_BIND_NICK_NAME, |player, _|
            player.bind_nick_name_response(&nick_name));
    UseRenameCard { item_id: String, inst_id: Option<i64>, nick_name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_USE_RENAME_CARD, |player, package| {
            let inst = inst_id.map(|id| id.to_string());
            player.use_rename_card_response(now, &item_id, inst.as_deref(), &nick_name, package)
        });
    SetHomeTheme { theme_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_HOME_THEME, |player, package|
            player.set_home_theme_response(&theme_id, package));
    SetBackground { bg_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_BACKGROUND, |player, package|
            player.set_background_response(&bg_id, package));
    BindBirthday { month: i64, day: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_BIND_BIRTHDAY, |player, _| {
            dtnext_rules::birthday::bind_birthday(&mut player.player, month, day)?;
            Ok(player.delta_reply(response::bind_birthday_body))
        });
    ConfirmShareMission { share_mission_id: String } [Ordinary] =>
        commit_package_request(persist::OP_CONFIRM_SHARE_MISSION, "分享任务数据未加载", |player, package| {
            let items = dtnext_rules::share::confirm_share_mission(
                &mut player.player, package, now, &share_mission_id,
            )?;
            let items = serde_json::to_vec(&items)?;
            let part = player.take_delta_part();
            Ok(response::confirm_share_mission_body(&items, part.as_bytes()))
        });
    SetFriendPrivate { enabled: bool } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_FRIEND_PRIVATE, |player, _| {
            dtnext_rules::social_profile::set_friend_private(&mut player.player, enabled)?;
            Ok(player.delta_reply(response::set_friend_private_body))
        });
    SetLowPower { new_value: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_LOW_POWER, |player, _|
            player.set_low_power_response(new_value));
    NpcAudioChangeLan { char_id: String, voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_NPC_AUDIO_CHANGE_LAN, |player, package|
            player.npc_audio_change_lan_response(&char_id, &voice_lan, package));
    CharRotationSetPresetRandom { enabled: bool, preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_SET_PRESET_RANDOM, |player, package|
            player.char_rotation_set_preset_random_response(enabled, &preset_id, package));
    CharRotationSetCurrent { preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_SET_CURRENT, |player, package|
            player.char_rotation_set_current_response(&preset_id, package));
    CharRotationCreatePreset {} [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_CREATE_PRESET, |player, package|
            player.char_rotation_create_preset_response(package));
    CharRotationDeletePreset { preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_DELETE_PRESET, |player, _|
            player.char_rotation_delete_preset_response(&preset_id));
    CharRotationUpdatePreset { preset_id: String, flag: i64, data: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_UPDATE_PRESET, |player, package|
            player.char_rotation_update_preset_response(&preset_id, flag, &data, package));
    EditNameCard { flag: i64, content: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_NAME_CARD, |player, package|
            player.edit_name_card_response(flag, &content, package));
}
