use crate::{persist, ShardError, ShardReply};
use dtnext_contract::response;
use dtnext_rules as rules;

player_operation! { |uid, now|
    ChangeSecretary { char_inst_id: i64, skin_id: Option<String> } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_SECRETARY, |player, _| {
            let applied = rules::change_secretary(
                &mut player.player,
                player.package.as_deref(),
                char_inst_id,
                skin_id.as_deref().unwrap_or_default(),
            )?;
            operation_info!("player::account", applied, char_inst_id, "changeSecretary");
            Ok(player.delta_reply(response::change_secretary_body))
        });
    ChangeAvatar { avatar_type: String, avatar_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_AVATAR, |player, package| {
            rules::change_avatar(&mut player.player, package, &avatar_type, &avatar_id)?;
            operation_info!("player::account", avatar_type, avatar_id, "changeAvatar");
            Ok(player.delta_reply(response::change_avatar_body))
        });
    ChangeResume { resume: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_RESUME, |player, _| {
            rules::change_resume(&mut player.player, &resume)?;
            operation_info!("player::account", "changeResume");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::change_resume_body(0, part.as_bytes())))
        });
    BindNickName { nick_name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_BIND_NICK_NAME, |player, _| {
            let result = rules::bind_nick_name(&mut player.player, &nick_name)?;
            operation_info!("player::account", result, "bindNickName");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::bind_nick_name_body(result, part.as_bytes())))
        });
    UseRenameCard { item_id: String, inst_id: Option<i64>, nick_name: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_USE_RENAME_CARD, |player, package| {
            let inst = inst_id.map(|id| id.to_string());
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用改名卡"))?;
            let outcome = rules::use_rename_card(
                package,
                &mut player.player,
                now,
                &item_id,
                inst.as_deref(),
                &nick_name,
            )?;
            operation_info!("player::account", item_id, result = outcome.result, "useRenameCard");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::use_rename_card_body(outcome.result, part.as_bytes())))
        });
    SetHomeTheme { theme_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_HOME_THEME, |player, package| {
            let changed = rules::set_home_theme(&mut player.player, package, &theme_id)?;
            operation_info!("player::account", theme = %theme_id, changed, "homeThemeChange");
            Ok(player.delta_reply(response::home_theme_change_body))
        });
    SetBackground { bg_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_BACKGROUND, |player, package| {
            let changed = rules::set_background(&mut player.player, package, &bg_id)?;
            operation_info!("player::account", background = %bg_id, changed, "setBackground");
            Ok(player.delta_reply(response::set_background_body))
        });
    BindBirthday { month: i64, day: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_BIND_BIRTHDAY, |player, _| {
            rules::birthday::bind_birthday(&mut player.player, month, day)?;
            Ok(player.delta_reply(response::bind_birthday_body))
        });
    ConfirmShareMission { share_mission_id: String } [Ordinary] =>
        commit_package_request(persist::OP_CONFIRM_SHARE_MISSION, "分享任务数据未加载", |player, package| {
            let items = rules::share::confirm_share_mission(
                &mut player.player, package, now, &share_mission_id,
            )?;
            let items = serde_json::to_vec(&items)?;
            let part = player.take_delta_part();
            Ok(response::confirm_share_mission_body(&items, part.as_bytes()))
        });
    SetFriendPrivate { enabled: bool } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_FRIEND_PRIVATE, |player, _| {
            rules::social_profile::set_friend_private(&mut player.player, enabled)?;
            Ok(player.delta_reply(response::set_friend_private_body))
        });
    SetLowPower { new_value: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_LOW_POWER, |player, _| {
            let changed = rules::set_low_power(&mut player.player, new_value)?;
            operation_info!("player::account", new_value, changed, "setLowPower");
            Ok(player.delta_reply(response::set_low_power_body))
        });
    NpcAudioChangeLan { char_id: String, voice_lan: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_NPC_AUDIO_CHANGE_LAN, |player, package| {
            let outcome = rules::npc_audio_change_lan(&mut player.player, package, &char_id, &voice_lan)?;
            operation_info!("player::account", char_id = %char_id, voice_lan = %voice_lan, result = outcome.result, changed = outcome.changed, "npcAudioChangeLan");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::npc_audio_change_lan_body(outcome.result, part.as_bytes())))
        });
    CharRotationSetPresetRandom { enabled: bool, preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_SET_PRESET_RANDOM, |player, package| {
            rules::set_preset_random(&mut player.player, package, enabled, &preset_id)?;
            Ok(player.delta_reply(response::char_rotation_set_preset_random_body))
        });
    CharRotationSetCurrent { preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_SET_CURRENT, |player, package| {
            let changed = rules::set_current(&mut player.player, package, &preset_id)?;
            operation_info!("player::account", inst_id = %preset_id, changed, "charRotationSetCurrent");
            Ok(player.delta_reply(response::char_rotation_set_current_body))
        });
    CharRotationCreatePreset {} [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_CREATE_PRESET, |player, package| {
            let inst_id = rules::create_preset(&mut player.player, package)?;
            operation_info!("player::account", inst_id = %inst_id, "charRotationCreatePreset");
            let part = player.take_delta_part();
            let inst_bytes = serde_json::to_vec(&inst_id)?;
            Ok(ShardReply::plain(response::char_rotation_create_preset_body(&inst_bytes, part.as_bytes())))
        });
    CharRotationDeletePreset { preset_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_DELETE_PRESET, |player, _| {
            let changed = rules::delete_preset(&mut player.player, &preset_id)?;
            operation_info!("player::account", inst_id = %preset_id, changed, "charRotationDeletePreset");
            Ok(player.delta_reply(response::char_rotation_delete_preset_body))
        });
    CharRotationUpdatePreset { preset_id: String, flag: i64, data: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHAR_ROTATION_UPDATE_PRESET, |player, package| {
            let outcome = rules::update_preset(&mut player.player, package, &preset_id, flag, &data)?;
            operation_info!("player::account", inst_id = %preset_id, changed = outcome.changed, result = outcome.result, "charRotationUpdatePreset");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::char_rotation_update_preset_body(outcome.result, part.as_bytes())))
        });
    EditNameCard { flag: i64, content: serde_json::Value } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_NAME_CARD, |player, package| {
            let changed = rules::edit_name_card(&mut player.player, package, flag, &content)?;
            operation_info!("player::account", flag, changed, "editNameCard");
            Ok(player.delta_reply(response::business_card_edit_name_card_body))
        });
}
