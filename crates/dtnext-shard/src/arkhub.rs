use super::*;
use dtnext_rules::arkhub;
use serde_json::{json, to_vec as encode, Value};

pub use dtnext_rules::arkhub::{
    pixel_publish_period as arkhub_pixel_publish_period, ACTIVITY_ID as ARKHUB_ACTIVITY_ID,
    PIXEL_BYTES as ARKHUB_PIXEL_BYTES, PIXEL_PUBLISH_LIMIT as ARKHUB_PIXEL_PUBLISH_LIMIT,
};

mod exchange;
mod pixel;
pub(super) use exchange::{ExchangeJournal, SaveReplacement};
pub use pixel::arkhub_pixel_shard;

pub enum ArkhubCommand {
    Http {
        action: &'static str,
        args: Value,
    },
    Gateway {
        action: &'static str,
        args: Value,
    },
    Exchange {
        action: &'static str,
        args: Value,
    },
    AllocatePixel {
        shard_id: usize,
        md5: String,
        id: u64,
    },
    SavePixel {
        token: String,
        data: Vec<u8>,
    },
    Pixel {
        id: u64,
        public_only: bool,
        metadata_only: bool,
    },
    ReviewPixel {
        id: u64,
        status: u64,
        check_only: bool,
    },
}

enum Transport {
    Http,
    Gateway,
}

impl ShardWorker {
    pub(super) fn recover_arkhub_exchanges(&mut self, shard_id: usize, shards: usize) {
        if let Some(journal) = self.resources.arkhub_exchanges.clone() {
            for uid in journal.players() {
                if super::router::shard_id_for(&uid, shards) == shard_id {
                    if let Err(error) = self.arkhub_recover_exchange(&uid, &journal) {
                        tracing::warn!(uid, error = ?error, "ArkHub exchange recovery deferred");
                    }
                }
            }
        }
    }

    pub(super) fn arkhub_command(
        &mut self,
        uid: &str,
        now: i64,
        command: ArkhubCommand,
    ) -> ShardResult {
        if !matches!(command, ArkhubCommand::Exchange { .. }) {
            self.finish_pending_exchange(uid)?;
        }
        match command {
            ArkhubCommand::Exchange { action, args } => {
                self.arkhub_exchange(uid, now, action, &args)
            }
            ArkhubCommand::Pixel {
                id,
                public_only,
                metadata_only,
            } => self.arkhub_pixel_reply(id, public_only, metadata_only),
            ArkhubCommand::ReviewPixel {
                id,
                status,
                check_only,
            } => self.arkhub_review_pixel(uid, id, status, check_only),
            ArkhubCommand::AllocatePixel { shard_id, md5, id } => {
                self.arkhub_allocate_pixel(uid, now, shard_id, &md5, id)
            }
            ArkhubCommand::SavePixel { token, data } => {
                self.arkhub_save_pixel(uid, now, &token, &data)
            }
            ArkhubCommand::Gateway {
                action: action @ ("publishPixelArt" | "deletePixelArt"),
                args,
            } => self.arkhub_publish_or_delete(uid, now, action, &args),
            ArkhubCommand::Gateway { action, args } => {
                self.arkhub_action(uid, now, action, &args, Transport::Gateway)
            }
            ArkhubCommand::Http { action, args } => {
                self.arkhub_action(uid, now, action, &args, Transport::Http)
            }
        }
    }

    fn finish_pending_exchange(&mut self, uid: &str) -> ShardResult<()> {
        if let Some(journal) = self.resources.arkhub_exchanges.clone() {
            if journal.preparing(uid) {
                return Err(ShardError::unavailable("奇象交换正在提交"));
            }
            self.arkhub_recover_exchange(uid, &journal)?;
        }
        Ok(())
    }

    fn arkhub_action(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        transport: Transport,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ARKHUB, |player, package| {
            let value = arkhub::execute(&mut player.player, package, now, action, args)?;
            match transport {
                // 网关自行投影结果，保留玩家尚未投递的 HTTP 增量。
                Transport::Gateway => ShardReply::json(&value),
                Transport::Http => http_reply(player, action, args, &value),
            }
        })
    }
}

fn http_reply(player: &mut PlayerWorker, action: &str, args: &Value, value: &Value) -> ShardResult {
    use crate::reply::required_i64;
    let delta = match action {
        "syncInfo" => player.take_delta_part_with_forced(&[
            arkhub::HUB,
            &["mission", "missions", "ACTIVITY"],
            &["medal", "medals"],
        ]),
        "refreshHallInvites" | "processHallInvite" => {
            player.take_delta_part_with_forced(&[&["invite"]])
        }
        _ => player.take_delta_part(),
    };
    let delta = delta.as_bytes();
    let bytes = match action {
        "enterHall" => response::arkhub_enter_hall_body(
            0,
            &encode(&args["endpoint"])?,
            required_i64(args, action, "port")?,
            delta,
        ),
        "syncInfo" => response::arkhub_sync_info_body(&encode(args)?, delta),
        "getFriendUidList" => {
            response::arkhub_get_friend_uid_list_body(&encode(&args["friendUidList"])?, delta)
        }
        "getPixelArt" => response::arkhub_get_pixel_art_body(&encode(&args["pixelArts"])?, delta),
        "setSecretary" => response::arkhub_set_secretary_body(0, delta),
        "setSquad" => response::arkhub_set_squad_body(delta),
        "report" => response::arkhub_report_body(delta),
        "refreshHallInvites" => response::invite_refresh_list_body(delta),
        "processHallInvite" => {
            response::invite_process_body(required_i64(value, action, "result")?, delta)
        }
        _ => return Err(ShardError::internal("unknown ArkHub HTTP command")),
    };
    Ok(ShardReply::plain(bytes))
}
