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
