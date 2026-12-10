use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops;

pub(crate) async fn use_item(ctx: PostContext<'_>, req: request::UseItemRequest) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::UseItem {
            item_id: req.item_id,
            inst_id: req.inst_id,
            count: req.count.unwrap_or(0),
        })
        .await
}

pub(crate) async fn change_secretary(
    ctx: PostContext<'_>,
    req: request::ChangeSecretaryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::ChangeSecretary {
            char_inst_id: req.char_inst_id,
            skin_id: Some(req.skin_id),
        })
        .await
}

pub(crate) async fn change_avatar(
    ctx: PostContext<'_>,
    req: request::ChangeAvatarRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::ChangeAvatar {
            avatar_type: req.avatar_type,
            avatar_id: req.avatar_id,
        })
        .await
}

pub(crate) async fn change_resume(
    ctx: PostContext<'_>,
    req: request::ChangeResumeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::ChangeResume { resume: req.resume })
        .await
}

pub(crate) async fn bind_nick_name(
    ctx: PostContext<'_>,
    req: request::BindNickNameRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::BindNickName {
            nick_name: req.nick_name,
        })
        .await
}

pub(crate) async fn use_rename_card(
    ctx: PostContext<'_>,
    req: request::UseRenameCardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::UseRenameCard {
            item_id: req.item_id,
            inst_id: req.inst_id,
            nick_name: req.nick_name,
        })
        .await
}

pub(crate) async fn buy_ap(ctx: PostContext<'_>, _: request::BuyApRequest) -> PlayerResponse {
    ctx.player().execute(player_ops::inventory::BuyAp {}).await
}

pub(crate) async fn exchange_diamond_shard(
    ctx: PostContext<'_>,
    req: request::ExchangeDiamondShardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::inventory::ExchangeDiamondShard { count: req.count })
        .await
}

pub(crate) async fn use_items(
    ctx: PostContext<'_>,
    req: request::UseItemsRequest,
) -> PlayerResponse {
    // 与规则层同口径的整批校验：items 必须是数组，每项 cnt 为正整数。
    let Some(items) = req.items.as_array() else {
        return bad_request();
    };
    if items.iter().any(|item| {
        item.get("cnt")
            .and_then(serde_json::Value::as_i64)
            .map_or(true, |count| count <= 0)
    }) {
        return bad_request();
    }
    ctx.player()
        .execute(player_ops::inventory::UseItems { items: req.items })
        .await
}

pub(crate) async fn home_theme_change(
    ctx: PostContext<'_>,
    req: request::HomeThemeChangeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::SetHomeTheme {
            theme_id: req.theme_id,
        })
        .await
}

pub(crate) async fn set_background(
    ctx: PostContext<'_>,
    req: request::SetBackgroundRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::SetBackground { bg_id: req.bg_id })
        .await
}

pub(crate) async fn bind_birthday(
    ctx: PostContext<'_>,
    req: request::BirthdaySettingRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::BindBirthday {
            month: req.month,
            day: req.day,
        })
        .await
}

pub(crate) async fn set_friend_private(
    ctx: PostContext<'_>,
    req: request::SetFriendPrivateRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::SetFriendPrivate {
            enabled: req.new_value != 0,
        })
        .await
}

pub(crate) async fn set_low_power(
    ctx: PostContext<'_>,
    req: request::SetLowPowerRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::SetLowPower {
            new_value: req.new_value,
        })
        .await
}

pub(crate) async fn npc_audio_change_lan(
    ctx: PostContext<'_>,
    req: request::NpcAudioChangeLanRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::NpcAudioChangeLan {
            char_id: req.id,
            voice_lan: req.voice_lan,
        })
        .await
}

pub(crate) async fn char_rotation_set_current(
    ctx: PostContext<'_>,
    req: request::CharRotationSetCurrentRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::CharRotationSetCurrent {
            preset_id: req.inst_id,
        })
        .await
}

pub(crate) async fn char_rotation_set_preset_random(
    ctx: PostContext<'_>,
    req: request::CharRotationSetPresetRandomizedRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::CharRotationSetPresetRandom {
            enabled: req.enabled,
            preset_id: req.inst_id.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn char_rotation_create_preset(
    ctx: PostContext<'_>,
    _: request::CharRotationCreatePresetRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::CharRotationCreatePreset {})
        .await
}

pub(crate) async fn char_rotation_delete_preset(
    ctx: PostContext<'_>,
    req: request::CharRotationDeletePresetRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::profile::CharRotationDeletePreset {
            preset_id: req.inst_id,
        })
        .await
}

pub(crate) async fn char_rotation_update_preset(
    ctx: PostContext<'_>,
    req: request::CharRotationUpdatePresetRequest,
) -> PlayerResponse {
    if !req.data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(player_ops::profile::CharRotationUpdatePreset {
            preset_id: req.inst_id,
            flag: req.flag,
            data: req.data,
        })
        .await
}

pub(crate) async fn user_receive_team_collection_reward(
    ctx: PostContext<'_>,
    req: request::ReceiveTeamCollectionRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::collection::TeamCollectionReward {
            reward_id: req.reward_id,
        })
        .await
}
