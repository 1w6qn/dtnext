use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::player_commands! {
    use_item(request::UseItemRequest => player_ops::building::UseItem { item_id, inst_id, count });
    change_secretary(req: request::ChangeSecretaryRequest) =>
        player_ops::profile::ChangeSecretary {
            char_inst_id: req.char_inst_id,
            skin_id: Some(req.skin_id),
        };
    change_avatar(request::ChangeAvatarRequest => player_ops::profile::ChangeAvatar { avatar_type, avatar_id });
    change_resume(request::ChangeResumeRequest => player_ops::profile::ChangeResume { resume });
    bind_nick_name(request::BindNickNameRequest => player_ops::profile::BindNickName { nick_name });
    use_rename_card(request::UseRenameCardRequest =>
        player_ops::profile::UseRenameCard { item_id, inst_id, nick_name });
    buy_ap(_: request::BuyApRequest) => player_ops::inventory::BuyAp {};
    exchange_diamond_shard(request::ExchangeDiamondShardRequest =>
        player_ops::inventory::ExchangeDiamondShard { count });
    use_items(request::UseItemsRequest => player_ops::inventory::UseItems { items });
    home_theme_change(request::HomeThemeChangeRequest => player_ops::profile::SetHomeTheme { theme_id });
    set_background(request::SetBackgroundRequest => player_ops::profile::SetBackground { bg_id });
    bind_birthday(request::BirthdaySettingRequest => player_ops::profile::BindBirthday { month, day });
    set_friend_private(req: request::SetFriendPrivateRequest) =>
        player_ops::profile::SetFriendPrivate {
            enabled: req.new_value != 0,
        };
    set_low_power(request::SetLowPowerRequest => player_ops::profile::SetLowPower { new_value });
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
    user_receive_team_collection_reward(request::ReceiveTeamCollectionRewardRequest =>
        player_ops::collection::TeamCollectionReward { reward_id });
}
