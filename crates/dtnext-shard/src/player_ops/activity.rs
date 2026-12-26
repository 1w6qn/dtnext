mod act3d0;
mod act42d0;
mod act5d0;
mod act9d0;
mod act_dp;
mod act12d6;

pub use act12d6::Act12D6;
pub use act3d0::Act3D0;
pub use act42d0::Act42D0;
pub use act5d0::Act5D0ClaimReward;
pub use act9d0::Act9D0ReadNews;

mod commands {
    pub use dtnext_rules::act12d6::Command as Act12D6Command;

    pub enum ActivityMissionClaim {
        Single(String),
        List(Vec<String>),
        Group(String),
    }

    pub enum Act5D1Action {
        GetInfo {
            activity_id: String,
            keys: Vec<String>,
        },
        GetGoodsList {
            activity_id: String,
        },
        BuyRune {
            activity_id: String,
            stage_id: String,
            rune_id: String,
        },
        BuyGoods {
            activity_id: String,
            good_id: String,
            count: i64,
        },
    }

    pub enum MainlineBpClaim {
        Milestone(String),
        All(i64),
        Infinite(i64),
    }

    pub enum Act3D0Command {
        SelectFaction { faction: String },
        ClaimMilestone { reward_id: String },
        Draw { pool_id: String, count: i64 },
    }

    pub enum StoryCollectionLegacyCommand {
        ClaimReward { reward_id: String },
        UnlockStory { reward_id: String },
        FinishStory { story_id: String },
    }

    pub enum Act42D0Command {
        Start {
            stage_id: String,
            challenge: bool,
            buffs: Vec<String>,
            squad: serde_json::Value,
            assist_friend: serde_json::Value,
        },
        Finish {
            challenge: bool,
            data: String,
            battle_data: serde_json::Value,
        },
        Claim {
            milestones: Vec<String>,
        },
    }

    pub enum ActDpCommand {
        Start {
            stage_id: String,
            squad: serde_json::Value,
            assist_friend: serde_json::Value,
        },
        Finish {
            data: String,
            battle_data: serde_json::Value,
            one_click_activation: serde_json::Value,
            trap_status: serde_json::Value,
        },
    }
}
pub use commands::*;

use crate::*;
use dtnext_rules as rules;

player_rules! { |now, player|
    UserRecvLongTermCheckInReward(req: ReceiveLongTermCheckInRewardRequest) [event OP_LONG_TERM_CHECK_IN_REWARD]
        |package: "内容包未加载，无法处理累计签到领奖"| items = rules::long_term_check_in_reward(package, now, &req.group_id)
        log("player::progression", group_id = req.group_id, rewards = items.len(), "recvLongTermCheckInReward")
        => user_recv_long_term_check_in_reward_body[items];
    ActivityChainLogInReward(req: GetChainLogInRewardRequest) [event OP_ACTIVITY_CHECKIN]
        |package: "内容包未加载，无法处理开服签到请求"| reward = rules::chain_login_reward(package, now, req.index)
        log("player::progression", index = req.index, claimed = reward.is_some(), "getChainLogInReward")
        => activity_get_chain_log_in_reward_body[reward];
    ActivityChainLogInFinalRewards(_req: GetChainLogInFinalRewardsRequest) [event OP_ACTIVITY_CHECKIN]
        |package: "内容包未加载，无法处理开服签到请求"| rewards = rules::chain_login_final_rewards(package, now)
        log("player::progression", items = rewards.len(), "getChainLogInFinalRewards")
        => activity_get_chain_log_in_final_rewards_body[rewards];
    ActivityOpenServerCheckInReward(req: GetOpenServerCheckInRewardRequest) [event OP_ACTIVITY_CHECKIN]
        |package: "内容包未加载，无法处理开服签到请求"| reward = rules::open_server_checkin_reward(package, now, req.index)
        log("player::progression", index = req.index, claimed = reward.is_some(), "getOpenServerCheckInReward")
        => activity_get_open_server_check_in_reward_body[reward];
    InviteSwitchAccept { invite_type: String, invite_id: String, operate: i64 } [user OP_INVITE_SWITCH_ACCEPT]
        |_| changed = rules::switch_invite_accept(&invite_type, &invite_id, operate)
        log(worker, invite_type, invite_id, operate, changed, "switchInviteAccept") => invite_switch_accept_body(0);
    PerformanceStoryStart(req: PerformanceStoryRequest) [user OP_PERFORMANCE_STORY_START]
        |package| changed = rules::start_story(package, &req.story_id)
        log(worker, story_id = req.story_id, changed, "startPerformanceStory") => performance_story_start_story_body;
}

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
    impl rules::fifth_anniv::Command [Ordinary]
    |worker, uid, now, command| worker.fifth_anniv(uid, now, &command)
}

player_operation! { |uid, now|
    CheckIn {} [Ordinary] =>
        commit_event_request(persist::OP_CHECK_IN, |player, package|
            player.check_in_response(now, package));
    Act5D1 { action: Act5D1Action } [Skip] => act5d1(action);
}

player_operation! { |uid, now|
    Act3D0GachaInfo { activity_id: String } [Skip] => act3d0_gacha_info(&activity_id);
    StoryCollectionLegacy { activity_id: String, command: StoryCollectionLegacyCommand } [Ordinary] =>
        story_collection_legacy(&activity_id, command);
}

player_operation! {
    /// 商店预览只读取内容包和商店配置。
    BackflowV2ShopPreview { shop_ids: Vec<String> } [Skip] |worker, _uid, now| {
        let preview = rules::backflow::news_shop_preview(
            worker.resources.package.as_deref(),
            Some(worker.resources.template_shop.as_ref()),
            now,
            &shop_ids,
        );
        let body = serde_json::to_vec(&preview)?;
        Ok(ShardReply::plain(response::backflow_v2_get_show_detail_body(0, &body)))
    }
}

player_operation! { |uid, now|
    BackflowNativeReward { action: rules::backflow::NativeRewardClaim } [Ordinary] =>
        backflow_claim(
            |state, package| rules::backflow::claim_native(state, package, now, &action),
            response::backflow_v2_get_disposable_reward_body,
        );
    BackflowClaim { kind: String, id: Option<String>, index: Option<i64> } [Ordinary] =>
        backflow_claim(
            |state, package| rules::backflow::claim(state, package, now, &kind, id.as_deref(), index),
            response::backflow_claim_body,
        );
    /// 活动登录与签到领取；响应字段按契约路由路径决定。
    ActivityCheckin { action: rules::activity_checkin::CheckinAction } [Ordinary] =>
        activity_checkin(&action);
    TemplateTrapSetSquad { trap_domain_id: Option<String>, trap_squad: Option<Vec<String>> } [Ordinary] =>
        template_trap_set_trap_squad(trap_domain_id.as_deref(), trap_squad.as_deref());
    AprilFoolCommand { family: String, action: String, args: serde_json::Value } [Ordinary] =>
        april_fool_command(&family, &action, &args);
}

impl ShardWorker {
    fn backflow_claim(
        &mut self,
        uid: &str,
        now: i64,
        apply: impl FnOnce(
            &mut PlayerState,
            &Package,
        ) -> Result<rules::backflow::GrantOutcome, rules::RuleError>,
        response_body: fn(i64, &[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        self.commit_event_request(uid, now, persist::OP_BACKFLOW, |worker, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let out = apply(&mut worker.player, package)?;
            let result = i64::from(out.reward_items.is_empty());
            let reward = serde_json::to_vec(&out.reward_items)?;
            Ok(worker.delta_reply(|delta| response_body(result, &reward, delta)))
        })
    }

    fn template_trap_set_trap_squad(
        &mut self,
        uid: &str,
        now: i64,
        trap_domain_id: Option<&str>,
        trap_squad: Option<&[String]>,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_TEMPLATE_TRAP_SET_SQUAD,
            |player, package| {
                let outcome = rules::template_trap::submit_trap_squad(
                    &mut player.player,
                    package,
                    now,
                    trap_domain_id,
                    trap_squad,
                )?;
                let part = player.take_delta_part();
                let mut response = Vec::new();
                if outcome.applied {
                    let payload = serde_json::to_vec(&serde_json::json!({
                        "trapDomainId": trap_domain_id.unwrap_or_default(),
                        "trapSquad": trap_squad.unwrap_or_default(),
                    }))?;
                    response.extend_from_slice(&payload[..payload.len() - 1]);
                } else {
                    response.extend_from_slice(b"{\"result\":1");
                }
                response.extend_from_slice(b",\"playerDataDelta\":{");
                response.extend_from_slice(part.as_bytes());
                response.extend_from_slice(b"}}");
                operation_info!(
                    worker,
                    ?trap_domain_id,
                    applied = outcome.applied,
                    changed = outcome.changed,
                    "setTrapSquad"
                );
                Ok(ShardReply::plain(response))
            },
        )
    }
}
