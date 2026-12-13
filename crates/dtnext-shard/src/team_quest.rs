use crate::player_ops::team_quest::TeamQuestCommand;
use dtnext_rules::{
    team_quest::{self as rules, Content},
    RuleError,
};
use dtnext_state::PlayerState;
use dtnext_store::wal::AppendDurability;
use serde_json::Value;

use crate::{
    anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker, };

mod journal;
pub(crate) use journal::Journal;


pub(super) fn refresh_player(
    state: &mut PlayerState,
    resources: &crate::resources::ShardResources,
    uid: &str,
    now: i64,
) -> Result<(), ShardError> {
    for content in resources.team_quest_contents.values() {
        if (content.start..=content.reward_end).contains(&now) && rules::eligible(state, content) {
            project(
                state,
                resources,
                content,
                uid,
                now,
                &TeamQuestCommand::Refresh,
            )?;
        }
    }
    Ok(())
}

pub(super) fn public_view(
    state: &mut PlayerState,
    resources: &crate::resources::ShardResources,
    id: &str,
    uid: &str,
    now: i64,
) -> Option<Value> {
    let content = resources.team_quest_contents.get(id)?;
    if !(content.start..=content.reward_end).contains(&now) || !rules::eligible(state, content) {
        return None;
    }
    resources
        .team_quest_journal
        .as_ref()?
        .public_view(id, uid, now)
        .ok()
}

fn project(
    state: &mut PlayerState,
    resources: &crate::resources::ShardResources,
    content: &Content,
    uid: &str,
    now: i64,
    command: &TeamQuestCommand,
) -> Result<journal::Outcome, ShardError> {
    let journal = resources
        .team_quest_journal
        .as_ref()
        .ok_or_else(|| ShardError::unavailable("共竞目标小队状态暂不可用"))?;
    let (mut stats, mut share) = rules::progress::read(state, &content.target_id);
    let (imported_stats, imported_share) = rules::imported_stats(state, content);
    for (value, imported) in stats.iter_mut().zip(imported_stats) {
        *value = (*value).max(imported);
    }
    for (value, imported) in share.iter_mut().zip(imported_share) {
        *value = (*value).max(imported);
    }
    let invite_path = ["invite", "ACTIVITY", content.id.as_str()];
    let imported_closed = state
        .get(&invite_path)
        .is_some_and(|entry| entry["closeAccept"] == true);
    let receipt_path = [
        "dnExt",
        "teamQuest",
        content.id.as_str(),
        "lastProcessedInvite",
    ];
    let personal = journal::Personal {
        progress: journal::Progress { stats, share },
        imported_closed,
        applied_invite: state.get_i64(&receipt_path),
    };
    let mut apply = |view: journal::View| {
        rules::project(
            state,
            content,
            view.team,
            view.progress.stats,
            view.progress.share,
        )?;
        state
            .set_value(&invite_path, view.inbox)
            .map_err(anyhow_to_shard)?;
        if let Some(index) = view.outcome.invite {
            state
                .set_i64(&receipt_path, index)
                .map_err(anyhow_to_shard)?;
        }
        Ok(view.outcome)
    };
    if matches!(command, TeamQuestCommand::ProcessInvite { .. }) {
        // 收件箱和裁决先一同落库，个人投影或 WAL 失败时可以按原裁决继续。
        let view = journal.update(content, uid, now, personal, command, Ok)?;
        apply(view)
    } else {
        journal.update(content, uid, now, personal, command, apply)
    }
}

impl ShardWorker {
    pub(super) fn refresh_team_quest(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let resources = self.resources.clone();
        if !resources
            .team_quest_contents
            .values()
            .any(|content| (content.start..=content.reward_end).contains(&now))
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_TEAM_QUEST, |player, _| {
            refresh_player(&mut player.player, &resources, uid, now)?;
            Ok(())
        })
    }

    pub(super) fn team_quest_command(
        &mut self,
        uid: &str,
        now: i64,
        id: &str,
        command: TeamQuestCommand,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let content = resources
            .team_quest_contents
            .get(id)
            .ok_or_else(|| RuleError::bad_request("无效的共竞目标活动"))?;
        let end = match command {
            TeamQuestCommand::Refresh
            | TeamQuestCommand::Confirm { .. }
            | TeamQuestCommand::Claim { .. } => content.reward_end,
            _ => content.end,
        };
        if !(content.start..=end).contains(&now) {
            return Err(RuleError::bad_request("共竞目标活动未开放").into());
        }

        let durability = if matches!(command, TeamQuestCommand::ProcessInvite { .. }) {
            if resources
                .team_quest_journal
                .as_ref()
                .is_some_and(|journal| journal.is_durable())
                && self.store.is_none()
            {
                return Err(ShardError::unavailable("共竞目标邀请的玩家存档暂不可写"));
            }
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        let mut processed_invite = None;
        let claim = matches!(command, TeamQuestCommand::Claim { .. });
        let apply =
            |player: &mut super::PlayerWorker, package: Option<&dtnext_data::Package>| {
                if !rules::eligible(&mut player.player, content) {
                    return Err(RuleError::bad_request("共竞目标活动尚未解锁").into());
                }
                let outcome = project(&mut player.player, &resources, content, uid, now, &command)?;
                processed_invite = outcome.invite;
                let result = outcome.result;
                let bytes = match command {
                    TeamQuestCommand::Refresh => {
                        response::team_quest_refresh_info_body(player.take_delta_part().as_bytes())
                    }
                    TeamQuestCommand::Confirm { mission_ids } => {
                        let items = rules::confirm(&mut player.player, content, &mission_ids)?;
                        response::team_quest_confirm_mission_list_body(
                            &serde_json::to_vec(&items)?,
                            player.take_delta_part().as_bytes(),
                        )
                    }
                    TeamQuestCommand::Claim { milestone_id } => {
                        let package = package
                            .ok_or_else(|| ShardError::unavailable("共竞目标活动内容不可用"))?;
                        let claim = rules::claim(
                            &mut player.player,
                            package,
                            content,
                            milestone_id.as_deref(),
                            now,
                        )?;
                        let items = serde_json::to_vec(&claim.items)?;
                        let delta = player.take_delta_part();
                        if milestone_id.is_some() {
                            response::activity_reward_milestone_body(&items, None, delta.as_bytes())
                        } else {
                            response::activity_reward_all_milestone_body(
                                &serde_json::to_vec(&claim.milestones)?,
                                &items,
                                None,
                                delta.as_bytes(),
                            )
                        }
                    }
                    TeamQuestCommand::Join { .. } => response::team_quest_join_team_body(
                        result,
                        player.take_delta_part().as_bytes(),
                    ),
                    TeamQuestCommand::Leave { .. } => response::team_quest_leave_team_body(
                        result,
                        player.take_delta_part().as_bytes(),
                    ),
                    TeamQuestCommand::RefreshInvites => {
                        response::invite_refresh_list_body(player.take_delta_part().as_bytes())
                    }
                    TeamQuestCommand::SendInvite { .. } => {
                        response::invite_send_body(result, player.take_delta_part().as_bytes())
                    }
                    TeamQuestCommand::ProcessInvite { .. } => {
                        response::invite_process_body(result, player.take_delta_part().as_bytes())
                    }
                    TeamQuestCommand::SwitchInvite { .. } => response::invite_switch_accept_body(
                        result,
                        player.take_delta_part().as_bytes(),
                    ),
                };
                Ok(ShardReply::plain(bytes))
            };
        let reply = if claim {
            self.commit_event_request(uid, now, persist::OP_TEAM_QUEST, apply)
        } else {
            self.commit_user_partitions(uid, now, persist::OP_TEAM_QUEST, durability, apply)
        }?;
        if let (Some(index), Some(journal)) = (processed_invite, &resources.team_quest_journal) {
            if let Err(error) = journal.acknowledge_invite(id, uid, index) {
                tracing::warn!(
                    uid,
                    activity = id,
                    index,
                    ?error,
                    "deferred team quest invite acknowledgement"
                );
            }
        }
        Ok(reply)
    }
}
