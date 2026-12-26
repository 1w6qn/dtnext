mod worker {
    use crate::*;

    impl ShardWorker {
        pub(crate) fn refresh_retro(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            let Some(package) = self.resources.package.clone() else {
                return Ok(());
            };
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let Some(mut prepared) = dtnext_rules::retro_refresh::prepare_refresh(
                &mut player.player,
                &package,
                now,
                &mut player.checked_retro,
            )?
            else {
                return Ok(());
            };
            self.append_player_result(uid, now, persist::OP_RETRO_REFRESH, &mut prepared)?;
            let player = self.players.get_mut(uid).expect("player was prepared");
            player.publish_state(prepared);
            Ok(())
        }

        pub(crate) fn refresh_backflow(
            &mut self,
            uid: &str,
            now: i64,
            login: bool,
        ) -> Result<(), ShardError> {
            if self.resources.package.is_none() {
                return Ok(());
            }
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if !login && !dtnext_rules::backflow::needs_status_refresh(&mut player.player, now) {
                return Ok(());
            }
            self.commit_user_request_checked(uid, now, persist::OP_BACKFLOW, |worker, package| {
                let Some(package) = package else {
                    return Ok(());
                };
                let before = worker.player.version();
                dtnext_rules::backflow::refresh_online(&mut worker.player, package, now, login)?;
                if before != worker.player.version()
                    && dtnext_rules::backflow::projects_campaign(&mut worker.player)
                {
                    dtnext_rules::campaign::refresh(&mut worker.player, package, now)?;
                }
                Ok(())
            })
        }

        pub(crate) fn refresh_campaign_return_training(
            &mut self,
            uid: &str,
            now: i64,
        ) -> Result<(), ShardError> {
            let Some(package) = self.resources.package.clone() else {
                return Ok(());
            };
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if dtnext_rules::campaign::needs_return_training_refresh(
                &mut player.player,
                &package,
                now,
            ) {
                self.commit_user_request_checked(
                    uid,
                    now,
                    persist::OP_CAMPAIGN_RETURN_TRAINING,
                    |player, _| {
                        dtnext_rules::campaign::refresh(&mut player.player, &package, now)?;
                        Ok(())
                    },
                )?;
            }
            Ok(())
        }
    }
}

use crate::execution::{Operation, Periods};
use crate::{ShardReply, ShardResult, ShardWorker};
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
pub enum AccountSync {
    Data { accept_gzip: bool, phase_now: i64 },
    Status,
    Push,
}

impl Operation for AccountSync {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        match self {
            Self::Data {
                accept_gzip,
                phase_now,
            } => worker.sync_data(uid, now, accept_gzip, phase_now),
            Self::Status => worker.sync_status(uid, now),
            Self::Push => worker.sync_push_message(uid, now),
        }
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = matches!(
            self,
            Self::Data {
                accept_gzip: true,
                ..
            }
        );
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip && matches!(&result, Ok(response) if !response.gzip) {
            worker
                .players
                .get(uid)
                .and_then(|p| p.sync_gzip_slot(false, now))
        } else {
            None
        };
        crate::reply::gzip::send(reply, result, accept_gzip, slot);
    }
}

player_operation! {
    SyncIfReady { flag: bool, sync: AccountSync }
    [Skip -> Option<oneshot::Receiver<ShardResult>>] |worker, uid, now| {
        // 回退前不能推进周期或消费 delta。
        if !worker.social_ready(uid, flag) {
            return Ok(None);
        }
        AccountSync::PERIODS.prepare(worker, uid, now)?;
        // None 只表示尚未执行同步。已执行的请求通过独立通道接收后台 gzip 结果。
        let (reply, response) = oneshot::channel();
        sync.deliver(worker, uid, now, reply);
        Ok(Some(response))
    }
}
