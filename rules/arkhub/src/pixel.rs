mod npc;

pub use npc::grant_npc_duel_pixel;
use super::*;

pub const PIXEL_BYTES: usize = 24 * 24 * 3;
pub const PIXEL_PUBLISH_LIMIT: u64 = 50;

pub fn pixel_publish_period(now: i64) -> &'static str {
    if now < PHASE_TWO {
        "1"
    } else {
        "2"
    }
}

fn publish_path(now: i64) -> [&'static str; 4] {
    [
        "dnExt",
        "arkhub",
        "pixelPublishPeriod",
        pixel_publish_period(now),
    ]
}

pub(super) fn creator(state: &mut PlayerState) -> Value {
    let display = display(state);
    json!({
        "showNickname": display["showNickname"],
        "nickname": state.get(&["status", "nickName"]),
        "nickNumber": state.get(&["status", "nickNumber"]),
    })
}

pub(super) fn settings(state: &mut PlayerState, now: i64) -> Value {
    let mut display = display(state);
    let used = state.get_i64_or_zero(&publish_path(now));
    display["remainingPublishCount"] =
        json!(PIXEL_PUBLISH_LIMIT.saturating_sub(used.max(0) as u64));
    display
}

pub(super) struct Artwork<'a> {
    id: String,
    args: &'a Value,
    now: i64,
}

impl<'a> Artwork<'a> {
    pub(super) fn from_request(args: &'a Value, now: i64) -> RuleResult<Self> {
        let id = args["id"].as_u64().ok_or_else(invalid)?.to_string();
        Ok(Self { id, args, now })
    }

    fn album(&self) -> [&str; 4] {
        ["dnExt", "arkhub", "album", &self.id]
    }

    fn collection(&self) -> [&str; 4] {
        ["dnExt", "arkhub", "pixelCollection", &self.id]
    }

    pub(super) fn save(&self, state: &mut PlayerState) -> RuleResult<Value> {
        let mut image = state
            .get(&self.album())
            .unwrap_or_else(|| json!({"created": self.now, "published": false}));
        RuleError::reject_if(
            image["published"].as_bool() == Some(true),
            "不能覆盖已发布的画像",
        )?;
        let count = state.object_len(&private("album")).unwrap_or_default();
        RuleError::reject_if(image["md5"].is_null() && count >= 30, "画像册已满")?;
        let md5 = text(self.args, "md5")?;
        if md5.len() != 32 || !md5.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        if image["md5"] != md5 {
            let revision = image["revision"].as_u64().unwrap_or(0) + 1;
            image["md5"] = json!(md5);
            image["updated"] = json!(self.now);
            image["revision"] = json!(revision);
            write(state, &self.album(), image.clone())?;
        }
        Ok(image)
    }

    pub(super) fn publish(&self, state: &mut PlayerState) -> RuleResult<Value> {
        let mut image = state.get(&self.album()).ok_or_else(invalid)?;
        if let Some(md5) = self.args["md5"].as_str().filter(|md5| !md5.is_empty()) {
            if image["md5"] != md5.to_ascii_lowercase() {
                return Err(invalid());
            }
        }
        if image["published"].as_bool() != Some(true) {
            let count = state.get_i64_or_zero(&private("pixelPublished"));
            let path = publish_path(self.now);
            let used = state.get_i64_or_zero(&path);
            RuleError::reject_if(used >= PIXEL_PUBLISH_LIMIT as i64, "画像发布次数已用完")?;
            image["published"] = json!(true);
            image["reviewStatus"] = json!(1);
            image["publishedAt"] = json!(self.now);
            write(state, &self.album(), image.clone())?;
            write(
                state,
                &private("pixelPublished"),
                json!(count.saturating_add(1)),
            )?;
            write(state, &path, json!(used + 1))?;
        }
        let used = state.get_i64_or_zero(&publish_path(self.now));
        image["remainingPublishCount"] = json!((PIXEL_PUBLISH_LIMIT as i64).saturating_sub(used));
        Ok(image)
    }

    pub(super) fn delete(&self, state: &mut PlayerState) -> RuleResult<Value> {
        state.remove_value(&self.album()).map_err(internal)?;
        state
            .remove_value_with_delta(&[
                "activity",
                "ARK_HUB",
                ACTIVITY_ID,
                "reviewedPixelArts",
                &self.id,
            ])
            .map_err(internal)?;
        clear_pixel_selection(state, "setPixelArtDisplay", &self.id)?;
        clear_pixel_selection(state, "setPixelArtAlbumDisplay", &self.id)?;
        Ok(display(state))
    }

    pub(super) fn collect(&self, state: &mut PlayerState) -> RuleResult<Value> {
        if state.get(&self.collection()).is_none() {
            let uid = text(self.args, "uid")?;
            let count = state
                .object_len(&private("pixelCollection"))
                .unwrap_or_default();
            RuleError::reject_if(uid.is_empty() || count >= 30, "画像收藏无效或已满")?;
            let mut item = json!({"uid": uid, "collectedAt": self.now, "anonymous": true});
            if self.args["showNickname"] == true {
                item["anonymous"] = json!(false);
                item["nickname"] = json!(text(self.args, "nickname")?);
                item["nickNumber"] = json!(text(self.args, "nickNumber")?);
            }
            write(state, &self.collection(), item)?;
            let seen = ["dnExt", "arkhub", "collectedOnce", self.id.as_str()];
            if state.get(&seen).is_none() {
                let total = state.get_i64_or_zero(&private("pixelCollected"));
                write(state, &seen, json!(true))?;
                write(
                    state,
                    &private("pixelCollected"),
                    json!(total.saturating_add(1)),
                )?;
            }
        }
        Ok(state.get(&self.collection()).unwrap_or_default())
    }

    pub(super) fn record_collector(&self, state: &mut PlayerState) -> RuleResult<Value> {
        let collector = text(self.args, "collector")?;
        let seen = [
            "dnExt",
            "arkhub",
            "album",
            self.id.as_str(),
            "collectors",
            collector,
        ];
        if !state
            .get(&self.album())
            .is_some_and(|row| pixel_public(&row))
        {
            return Err(invalid());
        }
        if state.get(&seen).is_none() {
            write(state, &seen, json!(true))?;
            let path = [
                "dnExt",
                "arkhub",
                "album",
                self.id.as_str(),
                "collectedCount",
            ];
            let count = state.get_i64_or_zero(&path).saturating_add(1);
            state.set_i64(&path, count)?;
        }
        Ok(state.get(&self.album()).unwrap_or_default())
    }

    pub(super) fn remove_collection(&self, state: &mut PlayerState) -> RuleResult<Value> {
        state.remove_value(&self.collection()).map_err(internal)?;
        clear_pixel_selection(state, "setPixelArtAlbumDisplay", &self.id)?;
        Ok(display(state))
    }

    pub(super) fn select(&self, state: &mut PlayerState, action: &str) -> RuleResult<Value> {
        let valid = match action {
            "setPixelArtDisplay" => {
                self.id == "0"
                    || state
                        .get(&self.album())
                        .is_some_and(|row| pixel_public(&row))
            }
            "setPixelArtAlbumDisplay" => {
                self.id == "0"
                    || state.get(&self.album()).is_some()
                    || state.get(&self.collection()).is_some()
            }
            _ => self.id == "0" || self.id == "1",
        };
        if !valid {
            return Err(invalid());
        }
        write(state, &private(action), self.args.clone())?;
        Ok(display(state))
    }
}

/// 客户端 PixelMapStatus：0 草稿、1 审核中、2 未通过、3 已通过。
pub fn pixel_status(row: &Value) -> u64 {
    row["reviewStatus"]
        .as_u64()
        .filter(|status| *status <= 3)
        .unwrap_or(if row["published"] == true { 3 } else { 0 })
}

pub fn pixel_public(row: &Value) -> bool {
    row["published"] == true && pixel_status(row) == 3
}

/// 分片须将作者存档的审核结果和画像二进制记录原子提交。
pub fn review_pixel_art(
    state: &mut PlayerState,
    uid: &str,
    id: u64,
    status: u64,
) -> RuleResult<Value> {
    if !matches!(status, 2 | 3) {
        return Err(invalid());
    }
    let key = id.to_string();
    let path = ["dnExt", "arkhub", "album", key.as_str()];
    let mut row = state
        .get(&path)
        .filter(|row| row["published"] == true)
        .ok_or_else(invalid)?;
    row["reviewStatus"] = json!(status);
    write(state, &path, row.clone())?;
    write(
        state,
        &[
            "activity",
            "ARK_HUB",
            ACTIVITY_ID,
            "reviewedPixelArts",
            &key,
        ],
        json!({"uid": uid, "status": status}),
    )?;
    if status == 2 {
        clear_pixel_selection(state, "setPixelArtDisplay", &key)?;
        clear_pixel_selection(state, "setPixelArtAlbumDisplay", &key)?;
    }
    Ok(row)
}

fn clear_pixel_selection(state: &mut PlayerState, action: &str, id: &str) -> RuleResult {
    let path = private(action);
    let selected = state.get(&path).and_then(|row| row["id"].as_u64());
    if selected.is_some_and(|selected| selected.to_string() == id) {
        state.remove_value(&path).map_err(internal)?;
    }
    Ok(())
}

pub(super) fn display(state: &mut PlayerState) -> Value {
    let selection = |state: &mut PlayerState, action: &str| {
        state
            .get(&private(action))
            .and_then(|row| row["id"].as_u64())
            .unwrap_or_default()
    };
    let stored = selection(state, "setPixelArtDisplay");
    let album = selection(state, "setPixelArtAlbumDisplay");
    let show_nickname = selection(state, "setPixelArtNicknameVisible") != 0;
    let hide_display = selection(state, "setPixelArtShowDisplay") != 0;
    let published = stored != 0
        && state
            .get(&["dnExt", "arkhub", "album", &stored.to_string()])
            .is_some_and(|row| pixel_public(&row));
    let display = if published { stored } else { 0 };
    json!({
        "displayPixelArtId": display,
        "visiblePixelArtId": if hide_display { 0 } else { display },
        "albumDisplayId": album,
        "showNickname": show_nickname,
        "hideDisplay": hide_display,
    })
}
