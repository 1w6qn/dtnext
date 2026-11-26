use dtnext_rules::act25side::{self, Command};

use super::{persist, response, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_act25side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT25SIDE, |player, package| {
            if let Some(package) = package {
                act25side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn act25side_command(
        &mut self,
        uid: &str,
        now: i64,
        edition: &str,
        command: Command,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ACT25SIDE, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("孤星内容包不可用"))?;
            let encode: fn(act25side::Response, &[u8]) -> Result<Vec<u8>, ShardError> =
                match &command {
                    Command::DailyRefresh => |out, delta| {
                        Ok(response::act25side_daily_refresh_body(
                            out.token_delta,
                            out.reach_recv_max,
                            delta,
                        ))
                    },
                    Command::Harvest => |out, delta| {
                        Ok(response::act25side_harvest_body(
                            &Self::granted_items_json(&out.items)?,
                            &Self::granted_items_json(&out.additional_items)?,
                            delta,
                        ))
                    },
                    Command::Investigate(_) => {
                        |_, delta| Ok(response::act25side_investigate_body(delta))
                    }
                    Command::FinishInvestigation(_) => |out, delta| {
                        Ok(response::act25side_finish_investigation_body(
                            &Self::granted_items_json(&out.items)?,
                            delta,
                        ))
                    },
                };
            let result = act25side::execute(&mut player.player, package, now, edition, command)?;
            Self::tower_bytes(encode(result, player.take_delta_part().as_bytes())?)
        })
    }
}
