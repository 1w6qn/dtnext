use crate::*;
use crate::persist::{
    OP_CHECK_IN, OP_INVITE_SWITCH_ACCEPT, OP_LONG_TERM_CHECK_IN_REWARD, OP_PERFORMANCE_STORY_START,
    OP_TEMPLATE_TRAP_SET_SQUAD,
};

impl ShardWorker {
    pub(super) fn backflow_claim(
        &mut self,
        uid: &str,
        now: i64,
        apply: impl FnOnce(&mut PlayerState, &Package) -> Result<dtnext_rules::backflow::GrantOutcome, dtnext_rules::RuleError>,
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

    pub(crate) fn check_in(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_CHECK_IN, |player, package| {
            player.check_in_response(now, package)
        })
    }

    pub(crate) fn long_term_check_in_reward(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_event_request(uid, now, OP_LONG_TERM_CHECK_IN_REWARD, |player, package| {
            player.long_term_check_in_reward_response(now, group_id, package)
        })
    }

    pub(crate) fn chain_login_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_reward_response(now, index, package)
        })
    }

    pub(crate) fn chain_login_final_rewards(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_final_rewards_response(now, package)
        })
    }

    pub(crate) fn open_server_checkin_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        self.commit_event_request(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.open_server_checkin_reward_response(now, index, package)
        })
    }

    pub(super) fn invite_switch_accept(
        &mut self,
        uid: &str,
        now: i64,
        invite_type: &str,
        invite_id: &str,
        operate: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_INVITE_SWITCH_ACCEPT,
            |player, _| {
                let changed = dtnext_rules::switch_invite_accept(
                    &mut player.player, invite_type, invite_id, operate,
                )?;
                tracing::info!(
                    invite_type,
                    invite_id,
                    operate,
                    changed,
                    "switchInviteAccept"
                );
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::invite_switch_accept_body(0, part.as_bytes())))
            },
        )
    }

    pub(super) fn template_trap_set_trap_squad(
        &mut self,
        uid: &str,
        now: i64,
        trap_domain_id: Option<&str>,
        trap_squad: Option<&[String]>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_TEMPLATE_TRAP_SET_SQUAD, |player, package| {
            let outcome = dtnext_rules::template_trap::submit_trap_squad(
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
            tracing::info!(?trap_domain_id, applied = outcome.applied, changed = outcome.changed, "setTrapSquad");
            Ok(ShardReply::plain(response))
        })
    }

    pub(super) fn performance_story_start(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_PERFORMANCE_STORY_START, |staged, package| {
            let changed = dtnext_rules::start_story(&mut staged.player, package, story_id)?;
            tracing::info!(story_id, changed, "startPerformanceStory");
            Ok(ShardReply::plain(response::performance_story_start_story_body(
                staged.take_delta_part().as_bytes(),
            )))
        })
    }
}
