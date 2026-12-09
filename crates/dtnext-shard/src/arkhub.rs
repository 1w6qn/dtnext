use base64::{engine::general_purpose::STANDARD, Engine};
use dtnext_contract::encode::{body as encode_body, Part};
use md5::{Digest, Md5};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::*;
use dtnext_rules::arkhub;
pub use dtnext_rules::arkhub::{
    pixel_publish_period as arkhub_pixel_publish_period, ACTIVITY_ID as ARKHUB_ACTIVITY_ID,
    PIXEL_BYTES as ARKHUB_PIXEL_BYTES, PIXEL_PUBLISH_LIMIT as ARKHUB_PIXEL_PUBLISH_LIMIT,
};

mod exchange;
pub(super) use exchange::ExchangeJournal;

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

const PIXELS: &str = "arkhub:pixel:";
const UPLOAD: &[&str] = &["dnExt", "arkhub", "pixelUpload"];
const SHARD_BITS: u32 = 12;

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
        if let ArkhubCommand::Exchange { action, args } = &command {
            return self.arkhub_exchange(uid, now, action, args);
        }
        if let Some(journal) = self.resources.arkhub_exchanges.clone() {
            if journal.preparing(uid) {
                return Err(ShardError::unavailable("奇象交换正在提交"));
            }
            self.arkhub_recover_exchange(uid, &journal)?;
        }
        match command {
            ArkhubCommand::Exchange { .. } => unreachable!(),
            ArkhubCommand::Pixel { id, public_only, metadata_only } => {
                let Some(mut row) = self.arkhub_pixel(id)? else {
                    return missing();
                };
                if public_only && !arkhub::pixel_public(&row) {
                    return missing();
                }
                if metadata_only {
                    row.as_object_mut().expect("pixel record").remove("data");
                }
                Self::tower_bytes(encode(&row)?)
            }
            ArkhubCommand::ReviewPixel { id, status, check_only } => {
                self.arkhub_review_pixel(uid, id, status, check_only)
            }
            ArkhubCommand::AllocatePixel { shard_id, md5, id } => {
                self.arkhub_allocate_pixel(uid, now, shard_id, &md5, id)
            }
            ArkhubCommand::SavePixel { token, data } => {
                self.arkhub_save_pixel(uid, now, &token, &data)
            }
            ArkhubCommand::Gateway {
                action: "publishPixelArt" | "deletePixelArt",
                args,
            } => {
                let delete = args["delete"].as_bool().unwrap_or_default();
                self.arkhub_publish_or_delete(uid, now, &args, delete)
            }
            ArkhubCommand::Gateway { action, args } => {
                self.commit_user_request_checked(uid, now, persist::OP_ARKHUB, |player, package| {
                    // TCP results have their own projection. Pending HTTP delta stays on the player.
                    let value = arkhub::execute(&mut player.player, package, now, action, &args)?;
                    Self::tower_bytes(encode(&value)?)
                })
            }
            ArkhubCommand::Http { action, args } => {
                self.commit_user_request_checked(uid, now, persist::OP_ARKHUB, |player, package| {
                    let value = arkhub::execute(&mut player.player, package, now, action, &args)?;
                    let forced = match action {
                        "syncInfo" => &[
                            arkhub::HUB,
                            &["mission", "missions", "ACTIVITY"],
                            &["medal", "medals"],
                        ][..],
                        "refreshHallInvites" | "processHallInvite" => &[&["invite"][..]][..],
                        _ => &[],
                    };
                    let delta = if forced.is_empty() {
                        player.take_delta_part()
                    } else {
                        player.take_delta_part_with_forced(forced)
                    };
                    let delta = delta.as_bytes();
                    let bytes = match action {
                        "enterHall" => response::arkhub_enter_hall_body(
                            0,
                            &encode(&args["endpoint"])?,
                            args["port"].as_i64().unwrap_or(0),
                            delta,
                        ),
                        "syncInfo" => response::arkhub_sync_info_body(&encode(&args)?, delta),
                        "getFriendUidList" => response::arkhub_get_friend_uid_list_body(
                            &encode(&args["friendUidList"])?,
                            delta,
                        ),
                        "getPixelArt" => {
                            response::arkhub_get_pixel_art_body(&encode(&args["pixelArts"])?, delta)
                        }
                        "setSecretary" => response::arkhub_set_secretary_body(0, delta),
                        "setSquad" => response::arkhub_set_squad_body(delta),
                        "report" => response::arkhub_report_body(delta),
                        "refreshHallInvites" => response::invite_refresh_list_body(delta),
                        "processHallInvite" => encode_body(&[
                            ("result", Part::I64(value["result"].as_i64().unwrap_or(2))),
                            ("playerDataDelta", Part::Delta(delta)),
                        ]),
                        _ => return Err(ShardError::internal("unknown ArkHub HTTP command")),
                    };
                    Self::tower_bytes(bytes)
                })
            }
        }
    }

    fn arkhub_allocate_pixel(
        &mut self,
        uid: &str,
        now: i64,
        shard_id: usize,
        md5: &str,
        id: u64,
    ) -> ShardResult {
        if self.store.is_none() {
            return Err(ShardError::unavailable("画像存储需要分片持久化"));
        }
        if shard_id >= 1 << SHARD_BITS
            || md5.len() != 32
            || !md5.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        let mut rng = OsRng;
        let id = if id == 0 {
            loop {
                // 53 位以内，保证 JSON 和客户端数字互转时保持精确。
                let id =
                    ((rng.next_u64() & ((1 << 40) - 1)).max(1) << SHARD_BITS) | shard_id as u64;
                if self.arkhub_pixel(id)?.is_none() {
                    break id;
                }
            }
        } else {
            let row = self.arkhub_pixel(id)?.ok_or_else(invalid)?;
            if row["uid"] != uid || row["published"] == true {
                return Err(invalid());
            }
            id
        };
        let token = format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64());
        self.commit_user_request_checked(uid, now, persist::OP_ARKHUB, |player, _| {
            let value = json!({"id": id, "token": token, "md5": md5.to_ascii_lowercase(), "expires": now.saturating_add(300)});
            player.player.set_value(UPLOAD, value.clone()).map_err(anyhow_to_shard)?;
            Self::tower_bytes(encode(&value)?)
        })
    }

    fn arkhub_save_pixel(&mut self, uid: &str, now: i64, token: &str, data: &[u8]) -> ShardResult {
        if data.len() != arkhub::PIXEL_BYTES || !data.chunks_exact(3).all(valid_color) {
            return Err(invalid());
        }
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let pending = prepared.get(UPLOAD).ok_or_else(invalid)?;
        let id = pending["id"].as_u64().ok_or_else(invalid)?;
        let md5 = format!("{:x}", Md5::digest(data));
        if pending["token"] != token
            || pending["md5"] != md5
            || pending["expires"]
                .as_i64()
                .is_none_or(|expires| now > expires)
        {
            return Err(invalid());
        }
        if let Some(row) = self.arkhub_pixel(id)? {
            if row["uid"] != uid || row["published"] == true {
                return Err(invalid());
            }
        }
        let mut row = arkhub::execute(
            &mut prepared,
            self.resources.package.as_deref(),
            now,
            "savePixelArt",
            &json!({"id": id, "md5": md5}),
        )?;
        prepared.remove_value(UPLOAD).map_err(anyhow_to_shard)?;
        row["data"] = json!(STANDARD.encode(data));
        row["uid"] = json!(uid);
        row["downloadKey"] = json!(format!(
            "{:016x}{:016x}",
            OsRng.next_u64(),
            OsRng.next_u64()
        ));
        let mut staged = PlayerWorker::new(prepared, self.resources.package.clone());
        let delta = staged.take_delta_part();
        let result = response::arkhub_save_pixel_art_body(id as i64, delta.as_bytes());
        self.arkhub_commit_pixel(uid, id, staged.player, &row)?;
        Self::tower_bytes(result)
    }

    fn arkhub_publish_or_delete(
        &mut self,
        uid: &str,
        now: i64,
        args: &Value,
        delete: bool,
    ) -> ShardResult {
        let id = args["id"].as_u64().ok_or_else(invalid)?;
        let mut row = self.arkhub_pixel(id)?.ok_or_else(invalid)?;
        if row["uid"] != uid {
            return Err(invalid());
        }
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let action = if delete {
            "deletePixelArt"
        } else {
            "publishPixelArt"
        };
        let result = arkhub::execute(
            &mut prepared,
            self.resources.package.as_deref(),
            now,
            action,
            args,
        )?;
        let bytes = encode(&result)?;
        if delete {
            row = json!(null);
        } else {
            row["published"] = result["published"].clone();
            row["publishedAt"] = result["publishedAt"].clone();
            if let Some(status) = result.get("reviewStatus") {
                row["reviewStatus"] = status.clone();
            }
        }
        self.arkhub_commit_pixel(uid, id, prepared, &row)?;
        Self::tower_bytes(bytes)
    }

    fn arkhub_review_pixel(
        &mut self, uid: &str, id: u64, status: u64, check_only: bool,
    ) -> ShardResult {
        let mut pixel = self.arkhub_pixel(id)?
            .filter(|row| row["uid"] == uid && row["published"] == true)
            .ok_or_else(invalid)?;
        let mut player = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let image = arkhub::review_pixel_art(&mut player, uid, id, status)?;
        if check_only {
            return Self::tower_bytes(b"{}".to_vec());
        }
        let previous = arkhub::pixel_status(&pixel);
        if previous != status {
            if previous == 3 || status == 3 {
                pixel["wasPublic"] = json!(true);
            }
            pixel["reviewStatus"] = json!(status);
            // 改变审核结论时撤销已发链接；以后重新核准也不会恢复旧链接。
            pixel["downloadKey"] = json!(format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64()));
        }
        self.arkhub_commit_pixel(uid, id, player, &pixel)?;
        Self::tower_bytes(encode(&json!({"image": image, "changed": previous != status}))?)
    }

    fn arkhub_pixel(&self, id: u64) -> Result<Option<Value>, ShardError> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        store
            .aux_get(&format!("{PIXELS}{id}"))
            .map_err(anyhow_to_shard)?
            .map(|row| {
                dtnext_json::from_slice::<Value>(&row)
                    .map_err(|error| ShardError::internal(error.to_string()))
            })
            .transpose()
            .map(|row| row.filter(Value::is_object))
    }

    fn arkhub_commit_pixel(
        &mut self,
        uid: &str,
        id: u64,
        mut state: PlayerState,
        row: &Value,
    ) -> Result<(), ShardError> {
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("画像存储需要分片持久化"))?
            .save_player_and_aux_durable(uid, &mut state, (format!("{PIXELS}{id}"), encode(row)?))
            .map_err(anyhow_to_shard)?;
        self.players
            .get_mut(uid)
            .expect("player was prepared")
            .publish_state(state);
        Ok(())
    }
}

pub fn arkhub_pixel_shard(id: u64) -> usize {
    (id & ((1 << SHARD_BITS) - 1)) as usize
}

fn encode(value: &Value) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}

fn invalid() -> ShardError {
    RuleError::bad_request("无效的奇象巡展画像或上传凭据").into()
}

fn missing() -> ShardResult {
    Err(ShardError {
        status: 404,
        body: Bytes::from_static(r#"{"msg":"画像不存在"}"#.as_bytes()),
    })
}

fn valid_color(rgb: &[u8]) -> bool {
    const COLORS: [u32; 40] = [
        0x222222, 0xb4b4b4, 0xeae7df, 0xffffff, 0xd32f36, 0x9c0a00, 0xd60c4a, 0xe6968d, 0xfe9875,
        0xf7d0c0, 0xfcefea, 0xfbf6e8, 0xdcd2c8, 0xe2ceab, 0xd56322, 0xd48c42, 0xf29900, 0xf9c933,
        0xfce499, 0xb3b47a, 0xc2da72, 0x6c6e00, 0xb19155, 0xa98f74, 0xaa9228, 0x3f2b12, 0x74491f,
        0x534658, 0x2a2446, 0x394599, 0x5a459d, 0xbaa3d7, 0xb6bcdf, 0xa9acbe, 0x63abb9, 0xb4d2dc,
        0x91d8e6, 0x47aea0, 0xb6d3c8, 0x273864,
    ];
    COLORS.contains(&u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}
