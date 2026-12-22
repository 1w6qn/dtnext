pub(super) mod account {
    use super::*;
    use crate::bindings::PlayerResponse;
    use dtnext_contract::{request, time_response::ServerTimeRoute, BodyError};
    use dtnext_shard::player_ops::sync::AccountSync;

    pub(crate) async fn server_time(ctx: GetContext<'_>) -> PlayerResponse {
        json_ok(ServerTimeRoute::Game.body(ctx.now))
    }

    pub(crate) async fn server_time_auth(ctx: GetContext<'_>) -> PlayerResponse {
        json_ok(ServerTimeRoute::Auth.body(ctx.now))
    }

    pub(crate) async fn login(
        ctx: PostContext<'_>,
        req: Result<request::LoginRequest, BodyError>,
    ) -> PlayerResponse {
        let request = req.unwrap_or_default();
        json_ok(ctx.state.login_with_build(
            request.token.as_deref().unwrap_or_default(),
            request.client_version.as_deref(),
            request.assets_version.as_deref(),
        ))
    }

    pub(crate) async fn captcha_register(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        json_status(
            StatusCode::SERVICE_UNAVAILABLE,
            dtnext_contract::errors::body_with_msg(
                dtnext_contract::errors::SHARD_ERROR,
                "本机服务未配置游客注册人机验证",
            ),
        )
    }

    async fn sync(ctx: PostContext<'_>, op: AccountSync) -> PlayerResponse {
        let player = ctx.player();
        match ctx.state.social.try_sync(player.uid, player.now, op).await {
            Ok(Some(result)) => return shard_reply(Some(result), player.status),
            Err(_) => return shard_reply(None, player.status),
            Ok(None) => {}
        }
        social::social_reconcile(&ctx.state, &ctx.uid, player.now).await;
        player.execute(op).await
    }

    pub(crate) async fn sync_data(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        let accept_gzip = ctx.accept_gzip;
        let phase_now = ctx.clock.phase_time_seconds();
        sync(
            ctx,
            AccountSync::Data {
                accept_gzip,
                phase_now,
            },
        )
        .await
    }
    pub(crate) async fn sync_status(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        sync(ctx, AccountSync::Status).await
    }
    pub(crate) async fn sync_push_message(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        sync(ctx, AccountSync::Push).await
    }
    pub(crate) async fn online_ping(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        json_ok(r#"{"alertTime":600,"interval":120,"message":"OK","result":0,"timeLeft":-1}"#)
    }

    pub(crate) async fn online_loginout(
        ctx: PostContext<'_>,
        req: Result<request::OnlineLoginoutRequest, BodyError>,
    ) -> PlayerResponse {
        if ctx.state.auth_mode == crate::AuthMode::Managed {
            let Ok(req) = req else {
                return bad_request();
            };
            // HGSDK uses type 1 on login and type 0 on logout.
            let logout = match req.transition {
                0 => true,
                1 => false,
                _ => return bad_request(),
            };
            let Some(accounts) = &ctx.state.accounts else {
                return service_unavailable();
            };
            let secret = ctx.loginout_secret.as_ref().and_then(|v| v.to_str().ok());
            if !secret.is_some_and(|secret| {
                accounts.notify_game_session(&ctx.uid, secret, &req.token, logout)
            }) {
                return unauthorized();
            }
        }
        json_ok(r#"{"result":0}"#)
    }

    pub(crate) async fn admin_cheat(
        _ctx: PostContext<'_>,
        _: request::CheatRequest,
    ) -> PlayerResponse {
        json_ok(r#"{"status":0,"result":0}"#)
    }
    pub(crate) async fn admin_get_version(_ctx: PostContext<'_>, _: ()) -> PlayerResponse {
        json_ok(concat!(
            r#"{"status":0,"result":0,"version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""}"#
        ))
    }

    pub(crate) fn is_account_capture_path(path: &str) -> bool {
        dtnext_contract::find_endpoint(dtnext_contract::Method::Post, path)
            .and_then(|endpoint| endpoint.post_route())
            .is_some_and(is_account_handler)
    }

    pub(in crate::server) fn is_account_handler(post: PostRoute) -> bool {
        use dtnext_contract::handler::Account::*;
        matches!(
            post,
            PostRoute::Sdk(_)
                | PostRoute::Account(CaptchaRegister | Login | OnlineLoginout | OnlinePing)
        )
    }
}

mod checkin {
    use dtnext_contract::request;
    use dtnext_rules::activity_checkin::CheckinAction;
    use dtnext_shard::player_ops::activity::ActivityCheckin;

    use super::{PlayerResponse, PostContext};

    macro_rules! checkin_bindings {
    ($( $handler:ident: $request:ident => $variant:ident { $( $field:ident ),+ }; )+) => {
        $(pub(crate) async fn $handler(ctx: PostContext<'_>, req: request::$request) -> PlayerResponse {
            let action = CheckinAction::$variant { $( $field: req.$field ),+ };
            ctx.player().execute(ActivityCheckin { action }).await
        })+
    };
}

    checkin_bindings! {
        check_in: ActivityCheckInRequest => CheckIn { activity_id, index, dyn_opt };
        login_reward: ActivityLoginOnlyRewardRequest => LoginReward { activity_id };
        unique_login_reward: ActivityLoginOnlyUniqueRewardRequest => UniqueLoginReward { activity_id };
        pray_reward: ActivityPrayOnlyRewardRequest => PrayReward { activity_id, pray_array };
        grid_gacha: ActivityGridGachaRequest => GridGacha { activity_id };
        grid_gacha_v2: ActivityGridGachaV2Request => GridGachaV2 { activity_id };
        flip_raffle: ActivityFlipRaffleRequest => FlipRaffle { activity_id, position };
        flip_grand_reward: ActivityFlipGetGrandRewardRequest => FlipGrandReward { activity_id };
        float_parade_raffle: ActivityFloatParadeRaffleRequest => FloatParade { activity_id, strategy };
        switch_reward: ActivitySwitchCheckInRequest => SwitchReward { activity_id, reward };
        all_player_check_in: ActivityAllPlayerCheckInRequest => AllPlayerCheckIn { activity_id, index };
        all_player_sync: ActivityAllPlayerBehaviorSyncRequest => AllPlayerSync { activity_id };
        all_player_behavior_reward: ActivityAllPlayerBehaviorRewardRequest =>
            AllPlayerBehaviorReward { activity_id, all_behavior_id };
        versus_root_sign: ActivityCheckInVsRootSignRequest => VersusSign { act_id, taste_choice };
        versus_sign: ActivityCheckInVsSignRequest => VersusSign { act_id, taste_choice };
        video_reward: ActivityCheckInVideoRewardRequest => VideoReward { activity_id, index };
        check_in_reward: ActivityCheckInAccessRequest =>
            CheckInReward { activity_id, index, is_festival };
        access_reward: ActivityAccessCheckInRequest => AccessReward { activity_id };
        bless_reward: ActivityBlessingCheckInRequest => BlessReward { activity_id, index, is_festival };
        change_festival_char: ActivityFestivalCharRequest =>
            ChangeFestivalChar { activity_id, index, new_char };
        bless_change_festival_char: ActivityBlessingFestivalCharRequest =>
            ChangeFestivalChar { activity_id, index, new_char };
        reward_only_claim: ActivityRewardOnlyGetRewardRequest => RewardOnlyClaim { activity_id, pool_id };
        reward_only_choice: ActivityRewardOnlySetChoiceRequest => RewardOnlyChoice { activity_id, pool_id };
        year5_reward: Act1MainSSGetInfRewardRequest => Year5Reward { activity_id, reward_count };
        open_server_check_in: OpenServerV3GetCheckInRewardRequest => OpenServerCheckIn { index };
        open_server_milestone: OpenServerV3GetMilestoneRewardRequest => OpenServerMilestone { levels };
    }
}

mod profile {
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
}
