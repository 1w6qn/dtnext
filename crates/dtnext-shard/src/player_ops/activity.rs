mod commands;
pub use commands::*;

use crate::*;
use dtnext_rules as rules;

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
    UserRecvLongTermCheckInReward { group_id: String } [Ordinary] =>
        commit_event_request(persist::OP_LONG_TERM_CHECK_IN_REWARD, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理累计签到领奖"))?;
            let items = rules::long_term_check_in_reward(&mut player.player, package, now, &group_id)?;
            operation_info!("player::progression", group_id, rewards = items.len(), "recvLongTermCheckInReward");
            player.json_delta_reply(&items, response::user_recv_long_term_check_in_reward_body)
        });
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
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
            let reward = rules::chain_login_reward(&mut player.player, package, now, index)?;
            operation_info!("player::progression", index, claimed = reward.is_some(), "getChainLogInReward");
            player.json_delta_reply(&reward, response::activity_get_chain_log_in_reward_body)
        });
    ActivityChainLogInFinalRewards {} [Ordinary] =>
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
            let rewards = rules::chain_login_final_rewards(&mut player.player, package, now)?;
            operation_info!("player::progression", items = rewards.len(), "getChainLogInFinalRewards");
            player.json_delta_reply(&rewards, response::activity_get_chain_log_in_final_rewards_body)
        });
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
    ActivityOpenServerCheckInReward { index: i64 } [Ordinary] =>
        commit_event_request(persist::OP_ACTIVITY_CHECKIN, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
            let reward = rules::open_server_checkin_reward(&mut player.player, package, now, index)?;
            operation_info!("player::progression", index, claimed = reward.is_some(), "getOpenServerCheckInReward");
            player.json_delta_reply(&reward, response::activity_get_open_server_check_in_reward_body)
        });
    /// 活动登录与签到领取；响应字段按契约路由路径决定。
    ActivityCheckin { action: rules::activity_checkin::CheckinAction } [Ordinary] =>
        activity_checkin(&action);
    InviteSwitchAccept { invite_type: String, invite_id: String, operate: i64 } [Ordinary] =>
        commit_user_request_checked(persist::OP_INVITE_SWITCH_ACCEPT, |player, _| {
            let changed = rules::switch_invite_accept(
                &mut player.player, &invite_type, &invite_id, operate,
            )?;
            operation_info!(worker, invite_type, invite_id, operate, changed, "switchInviteAccept");
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::invite_switch_accept_body(0, part.as_bytes())))
        });
    TemplateTrapSetSquad { trap_domain_id: Option<String>, trap_squad: Option<Vec<String>> } [Ordinary] =>
        template_trap_set_trap_squad(trap_domain_id.as_deref(), trap_squad.as_deref());
    AprilFoolCommand { family: String, action: String, args: serde_json::Value } [Ordinary] =>
        april_fool_command(&family, &action, &args);
    PerformanceStoryStart { story_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_PERFORMANCE_STORY_START, |staged, package| {
            let changed = rules::start_story(&mut staged.player, package, &story_id)?;
            operation_info!(worker, story_id, changed, "startPerformanceStory");
            Ok(ShardReply::plain(response::performance_story_start_story_body(
                staged.take_delta_part().as_bytes(),
            )))
        });
}

impl ShardWorker {
    fn backflow_claim(
        &mut self,
        uid: &str,
        now: i64,
        apply: impl FnOnce(&mut PlayerState, &Package) -> Result<rules::backflow::GrantOutcome, rules::RuleError>,
        response_body: fn(i64, &[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        self.commit_event_request(uid, now, persist::OP_BACKFLOW, |worker, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let out = apply(&mut worker.player, package)?;
            let result = i64::from(out.reward_items.is_empty());
            let reward = serde_json::to_vec(&out.reward_items)?;
            let delta = worker.take_delta_part();
            Ok(ShardReply::plain(response_body(result, &reward, delta.as_bytes())))
        })
    }

    fn template_trap_set_trap_squad(
        &mut self,
        uid: &str,
        now: i64,
        trap_domain_id: Option<&str>,
        trap_squad: Option<&[String]>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_TEMPLATE_TRAP_SET_SQUAD, |player, package| {
            let outcome = rules::template_trap::submit_trap_squad(
                &mut player.player, package, now, trap_domain_id, trap_squad,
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
            operation_info!(worker, ?trap_domain_id, applied = outcome.applied, changed = outcome.changed, "setTrapSquad");
            Ok(ShardReply::plain(response))
        })
    }
}
