use super::{BodyCache, PlayerWorker};
use crate::ShardReply;
use bytes::Bytes;
use dtnext_contract::response;

fn sync_prefix(ts: i64) -> String {
    format!(r#"{{"result":0,"ts":{ts},"user":"#)
}

#[derive(Clone)]
pub(super) struct PackedUser {
    bytes: Bytes,
    length: usize,
}

impl PackedUser {
    fn new(suffix: &[u8]) -> Option<Self> {
        let bytes = lz4_flex::block::compress(suffix);
        (bytes.len() <= super::MAX_RESPONSE_CACHE_BYTES).then(|| Self {
            bytes: Bytes::from(bytes.into_boxed_slice()),
            length: suffix.len(),
        })
    }

    pub(super) fn size(&self) -> usize {
        self.bytes.len()
    }

    fn reply(&self, ts: i64) -> Option<ShardReply> {
        let prefix = sync_prefix(ts);
        let start = prefix.len();
        let mut out = Vec::with_capacity(start.checked_add(self.length)?);
        out.extend_from_slice(prefix.as_bytes());
        out.resize(start + self.length, 0);
        (lz4_flex::block::decompress_into(&self.bytes, &mut out[start..]).ok()? == self.length)
            .then(|| ShardReply::plain(out))
    }
}

impl PlayerWorker {
    pub(crate) fn account_settled(&self, ts: i64) -> bool {
        self.cache.as_ref().is_some_and(|cache| {
            cache.settled && cache.ts == ts && cache.version == self.player.version()
                && cache.matches_user(&self.player)
        })
    }

    /// 推送只发一次；含推送的响应不进入缓存。
    pub(crate) fn sync_data_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        push: Option<&[u8]>,
        settled: bool,
    ) -> ShardReply {
        // pushFlags.status 仍只由登录/周期规则推进，不在响应缓存路径改写。
        let version = self.player.version();
        if push.is_none() {
            if let Some(cache) = self
                .cache
                .as_mut()
                .filter(|cache| cache.matches_user(&self.player))
            {
                cache.settled = settled;
                cache.version = version;
                if !accept_gzip {
                    if let Some(reply) = cache.packed_user.as_ref().and_then(|body| body.reply(ts))
                    {
                        cache.ts = ts;
                        self.player.clear_dirty();
                        return reply;
                    }
                }
                if cache.ts != ts && accept_gzip {
                    if let Some(slot) = cache.compressed.as_ref()
                        .and_then(|slot| slot.with_prefix(sync_prefix(ts).as_bytes()))
                    {
                        cache.compressed = Some(slot.into());
                        cache.ts = ts;
                    }
                }
                if cache.ts == ts {
                    if let Some(reply) = cache.reply(accept_gzip) {
                        self.player.clear_dirty();
                        return reply;
                    }
                }
            }
        }
        let mut body = Vec::with_capacity(self.player.user_size_hint() + 96);
        body.extend_from_slice(sync_prefix(ts).as_bytes());
        let prefix_len = body.len();
        if let Some(mut view) = self.own_medal_boards_wire_view() {
            view.write_client_user_into(&mut body);
        } else {
            self.player.write_client_user_into(&mut body);
        }
        if let Some(push) = push {
            body.extend_from_slice(b",\"pushMessage\":");
            body.extend_from_slice(push);
        }
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        self.player.clear_dirty();
        let reply = ShardReply::plain(body);
        if push.is_none() {
            let entry = self.sync_cache_entry(ts, &reply.bytes, accept_gzip, prefix_len, settled);
            self.cache_response(entry, false);
        } else {
            self.cache = None;
        }
        reply
    }

    /// 同一秒内，只有已验证时间线和线索刷新均无变更的版本才能跳过候选态。
    pub(crate) fn settled_building_reply(&self, ts: i64, gzip: bool) -> Option<ShardReply> {
        let cache = self.building_cache.as_ref()?;
        if cache.settled && cache.ts == ts && cache.version == self.player.version() {
            return cache.reply(gzip);
        }
        None
    }

    /// 客户端用完整 building 和 event.building 更新倒计时并调度下次同步。
    pub(crate) fn building_sync_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        settled: bool,
    ) -> ShardReply {
        let version = self.player.version();
        if let Some(cache) = &mut self.building_cache {
            if cache.ts == ts && cache.version == version {
                cache.settled = settled;
                if let Some(reply) = cache.reply(accept_gzip) { return reply; }
            }
        }
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        serde_json::to_writer(&mut body, &ts).expect("encode timestamp");
        body.extend_from_slice(b",\"playerDataDelta\":{");
        let reusable = self.player.write_building_delta_fields(&mut body);
        body.extend_from_slice(b"}}");
        let reply = ShardReply::plain(body);
        if reusable {
            let cache = self.sync_cache_entry(ts, &reply.bytes, accept_gzip, 0, settled);
            self.cache_response(cache, true);
        } else {
            self.building_cache = None;
        }
        reply
    }

    fn sync_cache_entry(
        &mut self, ts: i64, body: &Bytes, gzip: bool, prefix_len: usize, settled: bool,
    ) -> BodyCache {
        let building = prefix_len == 0;
        let compressed = gzip.then(|| {
            self.sync_gzip_slot(building, ts)
                .unwrap_or_else(|| crate::reply::gzip::GzipSlot::new(prefix_len).into())
        });
        // The stored suffix is independent of the clock and only reusable for the same client stamp.
        let limit = super::MAX_RESPONSE_CACHE_BYTES;
        let packed_user = (!building && !gzip && body.len() > limit && body.len() <= 4 * limit)
            .then(|| PackedUser::new(&body[prefix_len..]))
            .flatten();
        BodyCache {
            ts,
            version: self.player.version(),
            user: (!building).then(|| self.player.client_stamp()),
            settled,
            bytes: if gzip || packed_user.is_some() {
                Bytes::new()
            } else {
                body.clone()
            },
            packed_user,
            compressed,
        }
    }

    pub(crate) fn sync_status_reply(&mut self, ts: i64, push: Option<&[u8]>, project_friend_assist: bool) -> ShardReply {
        let part = if project_friend_assist {
            self.take_delta_part_with_forced(&[&["social", "assistCharList"]])
        } else {
            self.take_delta_part()
        };
        ShardReply::plain(response::account_sync_status_body(ts, push, part.as_bytes()))
    }

    pub(crate) fn sync_push_message_reply(&mut self, ts: i64, push: Option<&[u8]>) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply::plain(response::account_sync_push_message_body(
            ts,
            ts + 60,
            push,
            part.as_bytes(),
        ))
    }
}
