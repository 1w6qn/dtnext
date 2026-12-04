use bytes::Bytes;
use dtnext_rules::fifth_anniv::{self, Command, Outcome};
use serde_json::to_vec;

use super::{anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_fifth_anniv(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !fifth_anniv::needs_refresh(&mut player.player, &package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_FIFTH_ANNIV, |player, _| {
            fifth_anniv::refresh(&mut player.player, &package, now)?;
            Ok(ShardReply {
                bytes: Bytes::new(),
                gzip: false,
            })
        })?;
        Ok(())
    }

    pub(super) fn fifth_anniv(
        &mut self,
        uid: &str,
        now: i64,
        command: &Command,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_FIFTH_ANNIV, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("慈悲灯塔内容包不可用"))?;
            let seed = rand::random::<u64>();
            let outcome = fifth_anniv::handle(&mut player.player, package, now, command, seed)?;
            let delta = player.take_delta_part();
            let bytes = encode(outcome, delta.as_bytes())
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let bytes = super::activity_push::attach(&mut player.player, bytes, |path| {
                matches!(path, "exploreUnlock" | "exploreUnlockNewStage")
            })?;
            Ok(ShardReply {
                bytes: Bytes::from(bytes),
                gzip: false,
            })
        })
    }
}

fn encode(outcome: Outcome, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
    Ok(match outcome {
        Outcome::ArchiveEntered(reward) => {
            response::fifth_anniv_archive_enter_body(&to_vec(&reward)?, delta)
        }
        Outcome::ArchiveNodeClaimed(reward) => {
            response::fifth_anniv_archive_claim_body(&to_vec(&reward)?, delta)
        }
        Outcome::MissionClaimed(reward) => {
            response::fifth_anniv_explore_single_body(&to_vec(&reward)?, delta)
        }
        Outcome::MissionsClaimed(reward) => {
            response::fifth_anniv_explore_all_body(&to_vec(&reward)?, delta)
        }
        Outcome::GroupSelected => response::fifth_anniv_explore_init_body(delta),
        Outcome::EventSelected { success, abilities_delta, choice_id } => {
            response::fifth_anniv_explore_event_body(
                success,
                &to_vec(&abilities_delta)?,
                &to_vec(&choice_id)?,
                delta,
            )
        }
        Outcome::TargetSelected => response::fifth_anniv_explore_target_body(delta),
        Outcome::TargetPassed => response::fifth_anniv_explore_pass_body(delta),
        Outcome::Settled => response::fifth_anniv_explore_settle_body(delta),
        Outcome::GaveUp => response::fifth_anniv_explore_give_up_body(delta),
    })
}
