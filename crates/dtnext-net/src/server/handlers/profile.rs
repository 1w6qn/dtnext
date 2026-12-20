use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use dtnext_contract::request;
use dtnext_shard::player_ops;

crate::bindings::player_commands! {
    use_item(req: request::UseItemRequest) => player_ops::building::UseItem {
        item_id: req.item_id,
        inst_id: req.inst_id,
        count: req.count,
    };
    change_secretary(req: request::ChangeSecretaryRequest) =>
        player_ops::profile::ChangeSecretary {
            char_inst_id: req.char_inst_id,
            skin_id: Some(req.skin_id),
        };
    change_avatar(req: request::ChangeAvatarRequest) => player_ops::profile::ChangeAvatar {
        avatar_type: req.avatar_type,
        avatar_id: req.avatar_id,
    };
    change_resume(req: request::ChangeResumeRequest) =>
        player_ops::profile::ChangeResume { resume: req.resume };
    bind_nick_name(req: request::BindNickNameRequest) => player_ops::profile::BindNickName {
        nick_name: req.nick_name,
    };
    use_rename_card(req: request::UseRenameCardRequest) => player_ops::profile::UseRenameCard {
        item_id: req.item_id,
        inst_id: req.inst_id,
        nick_name: req.nick_name,
    };
    buy_ap(_: request::BuyApRequest) => player_ops::inventory::BuyAp {};
    exchange_diamond_shard(req: request::ExchangeDiamondShardRequest) =>
        player_ops::inventory::ExchangeDiamondShard { count: req.count };
    use_items(req: request::UseItemsRequest) => player_ops::inventory::UseItems { items: req.items };
    home_theme_change(req: request::HomeThemeChangeRequest) => player_ops::profile::SetHomeTheme {
        theme_id: req.theme_id,
    };
    set_background(req: request::SetBackgroundRequest) =>
        player_ops::profile::SetBackground { bg_id: req.bg_id };
    bind_birthday(req: request::BirthdaySettingRequest) => player_ops::profile::BindBirthday {
        month: req.month,
        day: req.day,
    };
    set_friend_private(req: request::SetFriendPrivateRequest) =>
        player_ops::profile::SetFriendPrivate {
            enabled: req.new_value != 0,
        };
    set_low_power(req: request::SetLowPowerRequest) => player_ops::profile::SetLowPower {
        new_value: req.new_value,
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
    user_receive_team_collection_reward(req: request::ReceiveTeamCollectionRewardRequest) =>
        player_ops::collection::TeamCollectionReward {
            reward_id: req.reward_id,
        };
}
