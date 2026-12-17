mod worker;

player_operation! {
    ChangeSecretary { char_inst_id: i64, skin_id: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.change_secretary(uid, now, char_inst_id, skin_id.as_deref())
}

player_operation! {
    ChangeAvatar { avatar_type: String, avatar_id: String }
    [Ordinary] |worker, uid, now| worker.change_avatar(uid, now, &avatar_type, &avatar_id)
}

player_operation! {
    ChangeResume { resume: String }
    [Ordinary] |worker, uid, now| worker.change_resume(uid, now, &resume)
}

player_operation! {
    BindNickName { nick_name: String }
    [Ordinary] |worker, uid, now| worker.bind_nick_name(uid, now, &nick_name)
}

player_operation! {
    UseRenameCard { item_id: String, inst_id: Option<i64>, nick_name: String }
    [Ordinary] |worker, uid, now| worker.use_rename_card(uid, now, &item_id, inst_id, &nick_name)
}

player_operation! {
    SetHomeTheme { theme_id: String }
    [Ordinary] |worker, uid, now| worker.set_home_theme(uid, now, &theme_id)
}

player_operation! {
    SetBackground { bg_id: String }
    [Ordinary] |worker, uid, now| worker.set_background(uid, now, &bg_id)
}

player_operation! {
    BindBirthday { month: i64, day: i64 }
    [Ordinary] |worker, uid, now| worker.bind_birthday(uid, now, month, day)
}

player_operation! {
    ConfirmShareMission { share_mission_id: String }
    [Ordinary] |worker, uid, now| worker.confirm_share_mission(uid, now, &share_mission_id)
}

player_operation! {
    SetFriendPrivate { enabled: bool }
    [Ordinary] |worker, uid, now| worker.set_friend_private(uid, now, enabled)
}

player_operation! {
    SetLowPower { new_value: i64 }
    [Ordinary] |worker, uid, now| worker.set_low_power(uid, now, new_value)
}

player_operation! {
    NpcAudioChangeLan { char_id: String, voice_lan: String }
    [Ordinary] |worker, uid, now| worker.npc_audio_change_lan(uid, now, &char_id, &voice_lan)
}

player_operation! {
    CharRotationSetPresetRandom { enabled: bool, preset_id: String }
    [Ordinary] |worker, uid, now|
        worker.char_rotation_set_preset_random(uid, now, enabled, &preset_id)
}

player_operation! {
    CharRotationSetCurrent { preset_id: String }
    [Ordinary] |worker, uid, now| worker.char_rotation_set_current(uid, now, &preset_id)
}

player_operation! {
    CharRotationCreatePreset {}
    [Ordinary] |worker, uid, now| worker.char_rotation_create_preset(uid, now)
}

player_operation! {
    CharRotationDeletePreset { preset_id: String }
    [Ordinary] |worker, uid, now| worker.char_rotation_delete_preset(uid, now, &preset_id)
}

player_operation! {
    CharRotationUpdatePreset { preset_id: String, flag: i64, data: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.char_rotation_update_preset(uid, now, &preset_id, flag, &data)
}

player_operation! {
    EditNameCard { flag: i64, content: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.edit_name_card(uid, now, flag, &content)
}
