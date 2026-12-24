use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::forward_commands! {
    profile;
    [player_ops::building] {
        use_item,
    }
    [player_ops::profile] {
        change_avatar, change_resume, bind_nick_name, use_rename_card,
        home_theme_change as SetHomeTheme, set_background, bind_birthday, set_low_power,
    }
    [player_ops::inventory] {
        exchange_diamond_shard, use_items,
    }
    [player_ops::collection] {
        user_receive_team_collection_reward as TeamCollectionReward,
    }
}

crate::bindings::player_commands! {
    change_secretary(req: request::ChangeSecretaryRequest) =>
        player_ops::profile::ChangeSecretary {
            char_inst_id: req.char_inst_id,
            skin_id: Some(req.skin_id),
        };
    buy_ap(_: request::BuyApRequest) => player_ops::inventory::BuyAp {};
    set_friend_private(req: request::SetFriendPrivateRequest) =>
        player_ops::profile::SetFriendPrivate {
            enabled: req.new_value != 0,
        };
    npc_audio_change_lan(req: request::NpcAudioChangeLanRequest) =>
        player_ops::profile::NpcAudioChangeLan {
            char_id: req.id,
            voice_lan: req.voice_lan,
        };
    char_rotation_set_current(req: request::CharRotationSetCurrentRequest) =>
        player_ops::profile::CharRotationSetCurrent {
            preset_id: req.inst_id,
        };
    char_rotation_set_preset_random(req: request::CharRotationSetPresetRandomizedRequest) =>
        player_ops::profile::CharRotationSetPresetRandom {
            enabled: req.enabled,
            preset_id: req.inst_id.unwrap_or_default(),
        };
    char_rotation_create_preset(_: request::CharRotationCreatePresetRequest) =>
        player_ops::profile::CharRotationCreatePreset {};
    char_rotation_delete_preset(req: request::CharRotationDeletePresetRequest) =>
        player_ops::profile::CharRotationDeletePreset {
            preset_id: req.inst_id,
        };
    char_rotation_update_preset(req: request::CharRotationUpdatePresetRequest) => player_ops::profile::CharRotationUpdatePreset {
        preset_id: req.inst_id,
        flag: req.flag,
        data: req.data,
    };
}
