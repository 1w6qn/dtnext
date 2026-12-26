use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::{Digest, Md5};
use rand::{rngs::OsRng, RngCore};

const PIXELS: &str = "arkhub:pixel:";
const UPLOAD: &[&str] = &["dnExt", "arkhub", "pixelUpload"];
const SHARD_BITS: u32 = 12;

pub fn arkhub_pixel_shard(id: u64) -> usize {
    (id & ((1 << SHARD_BITS) - 1)) as usize
}

fn random_key(rng: &mut OsRng) -> String {
    format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64())
}

fn require_draft(row: &Value, uid: &str) -> ShardResult<()> {
    if row["uid"] != uid || row["published"] == true {
        return Err(invalid());
    }
    Ok(())
}

impl ShardWorker {
    pub(super) fn arkhub_pixel_reply(
        &self,
        id: u64,
        public_only: bool,
        metadata_only: bool,
    ) -> ShardResult {
        let Some(mut row) = self.arkhub_pixel(id)? else {
            return missing();
        };
        if public_only && !arkhub::pixel_public(&row) {
            return missing();
        }
        if metadata_only {
            row.as_object_mut().expect("pixel record").remove("data");
        }
        ShardReply::json(&row)
    }

    pub(super) fn arkhub_allocate_pixel(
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
            require_draft(&row, uid)?;
            id
        };
        let token = random_key(&mut rng);
        self.commit_user_request_checked(uid, now, persist::OP_ARKHUB, |player, _| {
            let value = json!({"id": id, "token": token, "md5": md5.to_ascii_lowercase(), "expires": now.saturating_add(300)});
            player.player.set_value(UPLOAD, &value).map_err(anyhow_to_shard)?;
            ShardReply::json(&value)
        })
    }

    pub(super) fn arkhub_save_pixel(
        &mut self,
        uid: &str,
        now: i64,
        token: &str,
        data: &[u8],
    ) -> ShardResult {
        if !data.chunks_exact(3).all(valid_color) {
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
            require_draft(&row, uid)?;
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
        row["downloadKey"] = json!(random_key(&mut OsRng));
        let mut staged = PlayerWorker::new(prepared, self.resources.package.clone());
        let delta = staged.take_delta_part();
        let result = response::arkhub_save_pixel_art_body(id as i64, delta.as_bytes());
        self.arkhub_commit_pixel(uid, id, staged.player, &row)?;
        Ok(ShardReply::plain(result))
    }

    pub(super) fn arkhub_publish_or_delete(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        let id = args["id"].as_u64().ok_or_else(invalid)?;
        let mut row = self.arkhub_pixel(id)?.ok_or_else(invalid)?;
        if row["uid"] != uid {
            return Err(invalid());
        }
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let result = arkhub::execute(
            &mut prepared,
            self.resources.package.as_deref(),
            now,
            action,
            args,
        )?;
        let bytes = encode(&result)?;
        if action == "deletePixelArt" {
            row = json!(null);
        } else {
            row["published"] = result["published"].clone();
            row["publishedAt"] = result["publishedAt"].clone();
            if let Some(status) = result.get("reviewStatus") {
                row["reviewStatus"] = status.clone();
            }
        }
        self.arkhub_commit_pixel(uid, id, prepared, &row)?;
        Ok(ShardReply::plain(bytes))
    }

    pub(super) fn arkhub_review_pixel(
        &mut self,
        uid: &str,
        id: u64,
        status: u64,
        check_only: bool,
    ) -> ShardResult {
        let mut pixel = self
            .arkhub_pixel(id)?
            .filter(|row| row["uid"] == uid && row["published"] == true)
            .ok_or_else(invalid)?;
        let mut player = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let image = arkhub::review_pixel_art(&mut player, uid, id, status)?;
        if check_only {
            return Ok(ShardReply::plain(b"{}".to_vec()));
        }
        let previous = arkhub::pixel_status(&pixel);
        if previous != status {
            if previous == 3 || status == 3 {
                pixel["wasPublic"] = json!(true);
            }
            pixel["reviewStatus"] = json!(status);
            // 改变审核结论时撤销已发链接，以后重新核准也不会恢复旧链接。
            pixel["downloadKey"] = json!(random_key(&mut OsRng));
        }
        self.arkhub_commit_pixel(uid, id, player, &pixel)?;
        ShardReply::json(&json!({"image": image, "changed": previous != status}))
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
            .commit_player_aux(
                uid,
                &mut self.players.get_mut(uid).expect("prepared player").player,
                &mut state,
                &[(format!("{PIXELS}{id}"), encode(row)?)],
            )
            .map_err(anyhow_to_shard)?;
        self.players
            .get_mut(uid)
            .expect("player was prepared")
            .publish_state(state);
        Ok(())
    }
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
