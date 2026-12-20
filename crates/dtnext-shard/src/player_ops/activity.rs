mod worker;
mod commands;
pub use commands::*;

use crate::{persist, ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use dtnext_contract::response;

player_operation! {
    ConfirmActivityMission { activity_id: String, claim: ActivityMissionClaim }
    [Ordinary] |worker, uid, now| worker.confirm_activity_mission(uid, now, &activity_id, claim)
}

player_operation! {
    DefaultActivityShopInfo { activity_id: String }
    [Ordinary] |worker, uid, now| worker.default_activity_shop_info(uid, now, &activity_id)
}

player_operation! {
    DefaultActivityExchangeShop { activity_id: String, good_id: String, count: i64 }
    [Ordinary] |worker, uid, now|
        worker.default_activity_exchange_shop(uid, now, &activity_id, &good_id, count)
}

player_operation! {
    ClaimCollectionRewards { activity_id: String, index: i64 }
    [Ordinary] |worker, uid, now| worker.claim_collection_rewards(uid, now, &activity_id, index)
}

player_operation! {
    MainlineBp { activity_id: String, claim: MainlineBpClaim }
    [Ordinary] |worker, uid, now| worker.claim_mainline_bp(uid, now, &activity_id, claim)
}

player_operation! {
    impl dtnext_rules::fifth_anniv::Command [Ordinary]
    |worker, uid, now, command| worker.fifth_anniv(uid, now, &command)
}

player_operation! {
    CheckIn {}
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_CHECK_IN, |player, package| {
            player.check_in_response(now, package)
        })
}

player_operation! {
    UserRecvLongTermCheckInReward { group_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_LONG_TERM_CHECK_IN_REWARD, |player, package| {
            player.long_term_check_in_reward_response(now, &group_id, package)
        })
}

player_operation! {
    Act5D1 { action: Act5D1Action }
    [Skip] |worker, uid, now| worker.act5d1(uid, now, action)
}

player_operation! {
    Act42D0 { activity_id: String, command: Act42D0Command }
    [Ordinary] |worker, uid, now| worker.act42d0_command(uid, now, &activity_id, command)
}

player_operation! {
    Act12D6 { activity_id: String, command: Act12D6Command }
    [Ordinary] |worker, uid, now| worker.act12d6_command(uid, now, &activity_id, command)
}

player_operation! {
    impl ActDpCommand [Ordinary]
    |worker, uid, now, command| worker.act_dp_command(uid, now, command)
}

player_operation! {
    Act9D0ReadNews { activity_id: String, news_ids: Vec<String> }
    [Ordinary] |worker, uid, now| worker.act9d0_read_news(uid, now, &activity_id, &news_ids)
}

player_operation! {
    Act3D0 { activity_id: String, command: Act3D0Command }
    [Ordinary] |worker, uid, now| worker.act3d0_command(uid, now, &activity_id, command)
}

player_operation! {
    Act3D0GachaInfo { activity_id: String }
    [Skip] |worker, uid, now| worker.act3d0_gacha_info(uid, now, &activity_id)
}

player_operation! {
    Act5D0ClaimReward { activity_id: String, reward_id: String }
    [Ordinary] |worker, uid, now| worker.act5d0_claim_reward(uid, now, &activity_id, &reward_id)
}

player_operation! {
    StoryCollectionLegacy { activity_id: String, command: StoryCollectionLegacyCommand }
    [Ordinary] |worker, uid, now| worker.story_collection_legacy(uid, now, &activity_id, command)
}

player_operation! {
    ActivityChainLogInReward { index: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_reward_response(now, index, package)
        })
}

player_operation! {
    ActivityChainLogInFinalRewards {}
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_final_rewards_response(now, package)
        })
}

/// 商店预览只读取内容包和商店配置。
pub struct BackflowV2ShopPreview {
    pub shop_ids: Vec<String>,
}

impl Operation for BackflowV2ShopPreview {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Skip;

    fn run(self, worker: &mut ShardWorker, _uid: &str, now: i64) -> ShardResult {
        let preview = dtnext_rules::backflow::news_shop_preview(
            worker.resources.package.as_deref(),
            Some(worker.resources.template_shop.as_ref()),
            now,
            &self.shop_ids,
        );
        let body = serde_json::to_vec(&preview)?;
        Ok(ShardReply::plain(response::backflow_v2_get_show_detail_body(0, &body)))
    }
}

player_operation! {
    BackflowNativeReward { action: dtnext_rules::backflow::NativeRewardClaim }
    [Ordinary] |worker, uid, now|
        worker.backflow_claim(
            uid, now,
            |state, package| dtnext_rules::backflow::claim_native(state, package, now, &action),
            response::backflow_v2_get_disposable_reward_body,
        )
}

player_operation! {
    BackflowClaim { kind: String, id: Option<String>, index: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.backflow_claim(
            uid, now,
            |state, package| dtnext_rules::backflow::claim(state, package, now, &kind, id.as_deref(), index),
            response::backflow_claim_body,
        )
}

player_operation! {
    ActivityOpenServerCheckInReward { index: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_ACTIVITY_CHECKIN, |player, package| {
            player.open_server_checkin_reward_response(now, index, package)
        })
}

player_operation! {
    /// 活动登录与签到领取；响应字段按契约路由路径决定。
    ActivityCheckin { action: dtnext_rules::activity_checkin::CheckinAction }
    [Ordinary] |worker, uid, now| worker.activity_checkin(uid, now, &action)
}

player_operation! {
    InviteSwitchAccept { invite_type: String, invite_id: String, operate: i64 }
    [Ordinary] |worker, uid, now|
        worker.invite_switch_accept(uid, now, &invite_type, &invite_id, operate)
}

player_operation! {
    TemplateTrapSetSquad { trap_domain_id: Option<String>, trap_squad: Option<Vec<String>> }
    [Ordinary] |worker, uid, now|
        worker.template_trap_set_trap_squad(
            uid,
            now,
            trap_domain_id.as_deref(),
            trap_squad.as_deref(),
        )
}

player_operation! {
    AprilFoolCommand { family: String, action: String, args: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.april_fool_command(uid, now, &family, &action, &args)
}

player_operation! {
    PerformanceStoryStart { story_id: String }
    [Ordinary] |worker, uid, now| worker.performance_story_start(uid, now, &story_id)
}
