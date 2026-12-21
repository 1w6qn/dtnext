mod worker;
mod commands;
pub use commands::*;

use crate::{persist, ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use dtnext_contract::response;

player_operation! { |uid, now|
    ConfirmActivityMission { activity_id: String, claim: ActivityMissionClaim } [Ordinary] =>
        confirm_activity_mission(&activity_id, claim);
    DefaultActivityShopInfo { activity_id: String } [Ordinary] => default_activity_shop_info(&activity_id);
    DefaultActivityExchangeShop { activity_id: String, good_id: String, count: i64 } [Ordinary] =>
        default_activity_exchange_shop(&activity_id, &good_id, count);
    ClaimCollectionRewards { activity_id: String, index: i64 } [Ordinary] =>
        claim_collection_rewards(&activity_id, index);
    MainlineBp { activity_id: String, claim: MainlineBpClaim } [Ordinary] =>
        claim_mainline_bp(&activity_id, claim);
}

player_operation! {
    impl dtnext_rules::fifth_anniv::Command [Ordinary]
    |worker, uid, now, command| worker.fifth_anniv(uid, now, &command)
}

player_operation! { |uid, now|
    CheckIn {} [Ordinary] =>
        commit_event_request(persist::OP_CHECK_IN, |player, package|
            player.check_in_response(now, package));
    UserRecvLongTermCheckInReward { group_id: String } [Ordinary] =>
        commit_event_request(persist::OP_LONG_TERM_CHECK_IN_REWARD, |player, package|
            player.long_term_check_in_reward_response(now, &group_id, package));
    Act5D1 { action: Act5D1Action } [Skip] => act5d1(action);
    Act42D0 { activity_id: String, command: Act42D0Command } [Ordinary] => act42d0_command(&activity_id, command);
    Act12D6 { activity_id: String, command: Act12D6Command } [Ordinary] => act12d6_command(&activity_id, command);
}

player_operation! {
    impl ActDpCommand [Ordinary]
    |worker, uid, now, command| worker.act_dp_command(uid, now, command)
}

player_operation! { |uid, now|
    Act9D0ReadNews { activity_id: String, news_ids: Vec<String> } [Ordinary] =>
        act9d0_read_news(&activity_id, &news_ids);
    Act3D0 { activity_id: String, command: Act3D0Command } [Ordinary] => act3d0_command(&activity_id, command);
    Act3D0GachaInfo { activity_id: String } [Skip] => act3d0_gacha_info(&activity_id);
    Act5D0ClaimReward { activity_id: String, reward_id: String } [Ordinary] =>
        act5d0_claim_reward(&activity_id, &reward_id);
    StoryCollectionLegacy { activity_id: String, command: StoryCollectionLegacyCommand } [Ordinary] =>
        story_collection_legacy(&activity_id, command);
    ActivityChainLogInReward { index: i64 } [Ordinary] =>
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package|
            player.chain_login_reward_response(now, index, package));
    ActivityChainLogInFinalRewards {} [Ordinary] =>
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package|
            player.chain_login_final_rewards_response(now, package));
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

player_operation! { |uid, now|
    BackflowNativeReward { action: dtnext_rules::backflow::NativeRewardClaim } [Ordinary] =>
        backflow_claim(
            |state, package| dtnext_rules::backflow::claim_native(state, package, now, &action),
            response::backflow_v2_get_disposable_reward_body,
        );
    BackflowClaim { kind: String, id: Option<String>, index: Option<i64> } [Ordinary] =>
        backflow_claim(
            |state, package| dtnext_rules::backflow::claim(state, package, now, &kind, id.as_deref(), index),
            response::backflow_claim_body,
        );
    ActivityOpenServerCheckInReward { index: i64 } [Ordinary] =>
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package|
            player.open_server_checkin_reward_response(now, index, package));
    /// 活动登录与签到领取；响应字段按契约路由路径决定。
    ActivityCheckin { action: dtnext_rules::activity_checkin::CheckinAction } [Ordinary] =>
        activity_checkin(&action);
    InviteSwitchAccept { invite_type: String, invite_id: String, operate: i64 } [Ordinary] =>
        invite_switch_accept(&invite_type, &invite_id, operate);
    TemplateTrapSetSquad { trap_domain_id: Option<String>, trap_squad: Option<Vec<String>> } [Ordinary] =>
        template_trap_set_trap_squad(trap_domain_id.as_deref(), trap_squad.as_deref());
    AprilFoolCommand { family: String, action: String, args: serde_json::Value } [Ordinary] =>
        april_fool_command(&family, &action, &args);
    PerformanceStoryStart { story_id: String } [Ordinary] => performance_story_start(&story_id);
}
