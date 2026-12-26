use crate::{persist, ShardError};
use dtnext_contract::response;
use dtnext_rules as rules;

player_rules! { |now, player|
    ChangeSecretary { char_inst_id: i64, skin_id: Option<String> } [user OP_CHANGE_SECRETARY]
        |_| applied = rules::change_secretary(player.package.as_deref(), char_inst_id, skin_id.as_deref().unwrap_or_default())
        log("player::account", applied, char_inst_id, "changeSecretary") => change_secretary_body;
    ChangeAvatar(req: ChangeAvatarRequest) [user OP_CHANGE_AVATAR]
        |package| _ = rules::change_avatar(package, &req.avatar_type, &req.avatar_id)
        log("player::account", avatar_type = req.avatar_type, avatar_id = req.avatar_id, "changeAvatar")
        => change_avatar_body;
    ChangeResume(req: ChangeResumeRequest) [user OP_CHANGE_RESUME]
        |_| _ = rules::change_resume(&req.resume)
        log("player::account", "changeResume") => change_resume_body(0);
    BindNickName(req: BindNickNameRequest) [user OP_BIND_NICK_NAME]
        |_| result = rules::bind_nick_name(&req.nick_name)
        log("player::account", result, "bindNickName") => bind_nick_name_body(result);
    SetHomeTheme(req: HomeThemeChangeRequest) [user OP_SET_HOME_THEME]
        |package| changed = rules::set_home_theme(package, &req.theme_id)
        log("player::account", theme = %req.theme_id, changed, "homeThemeChange") => home_theme_change_body;
    SetBackground(req: SetBackgroundRequest) [user OP_SET_BACKGROUND]
        |package| changed = rules::set_background(package, &req.bg_id)
        log("player::account", background = %req.bg_id, changed, "setBackground") => set_background_body;
    BindBirthday(req: BirthdaySettingRequest) [user OP_BIND_BIRTHDAY]
        |package| _ = rules::birthday::bind_birthday(package, req.month, req.day) => bind_birthday_body;
    SetFriendPrivate { enabled: bool } [user OP_SET_FRIEND_PRIVATE]
        |_| _ = rules::social_profile::set_friend_private(enabled) => set_friend_private_body;
    SetLowPower(req: SetLowPowerRequest) [user OP_SET_LOW_POWER]
        |_| changed = rules::set_low_power(req.new_value)
        log("player::account", new_value = req.new_value, changed, "setLowPower") => set_low_power_body;
    NpcAudioChangeLan { char_id: String, voice_lan: String } [user OP_NPC_AUDIO_CHANGE_LAN]
        |package| outcome = rules::npc_audio_change_lan(package, &char_id, &voice_lan)
        log("player::account", char_id = %char_id, voice_lan = %voice_lan, result = outcome.result, changed = outcome.changed, "npcAudioChangeLan")
        => npc_audio_change_lan_body(outcome.result);
    CharRotationSetPresetRandom { enabled: bool, preset_id: String } [user OP_CHAR_ROTATION_SET_PRESET_RANDOM]
        |package| _ = rules::set_preset_random(package, enabled, &preset_id) => char_rotation_set_preset_random_body;
    CharRotationSetCurrent { preset_id: String } [user OP_CHAR_ROTATION_SET_CURRENT]
        |package| changed = rules::set_current(package, &preset_id)
        log("player::account", inst_id = %preset_id, changed, "charRotationSetCurrent")
        => char_rotation_set_current_body;
    CharRotationCreatePreset(_req: CharRotationCreatePresetRequest) [user OP_CHAR_ROTATION_CREATE_PRESET]
        |package| inst_id = rules::create_preset(package)
        log("player::account", inst_id = %inst_id, "charRotationCreatePreset")
        => char_rotation_create_preset_body[inst_id];
    CharRotationDeletePreset { preset_id: String } [user OP_CHAR_ROTATION_DELETE_PRESET]
        |_| changed = rules::delete_preset(&preset_id)
        log("player::account", inst_id = %preset_id, changed, "charRotationDeletePreset")
        => char_rotation_delete_preset_body;
    CharRotationUpdatePreset { preset_id: String, flag: i64, data: serde_json::Value }
        [user OP_CHAR_ROTATION_UPDATE_PRESET]
        |package| outcome = rules::update_preset(package, &preset_id, flag, &data)
        log("player::account", inst_id = %preset_id, changed = outcome.changed, result = outcome.result, "charRotationUpdatePreset")
        => char_rotation_update_preset_body(outcome.result);
    EditNameCard { flag: i64, content: serde_json::Value } [user OP_EDIT_NAME_CARD]
        |package| changed = rules::edit_name_card(package, flag, &content)
        log("player::account", flag, changed, "editNameCard") => business_card_edit_name_card_body;
}

player_operation! { |uid, now|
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
            Ok(player.delta_reply(|delta| response::use_rename_card_body(outcome.result, delta)))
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
}
