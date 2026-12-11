//! 玩家与基建同步响应的投影、压缩和缓存。

use super::{BodyCache, PlayerWorker};
use crate::ShardReply;
use bytes::Bytes;
use dtnext_contract::response;

impl PlayerWorker {
    /// 推送只发一次；含推送的响应不进入缓存。
    pub(crate) fn sync_data_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        push: Option<&[u8]>,
    ) -> ShardReply {
        // pushFlags.status 仍只由登录/周期规则推进，不在响应缓存路径改写。
        let version = self.player.version();
        if push.is_none() {
            if let Some(cache) = &self.cache {
                if cache.ts == ts && cache.version == version {
                    if let Some(reply) = cache.reply(accept_gzip) { return reply; }
                }
            }
        }
        let mut body = Vec::with_capacity(self.player.user_size_hint() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"user\":");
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
        let reply = ShardReply { bytes: body.into(), gzip: false };
        if push.is_none() {
            self.cache_response(self.sync_cache_entry(ts, version, &reply.bytes, accept_gzip, false), false);
        } else {
            self.cache = None;
        }
        reply
    }

    /// 客户端用完整 building 和 event.building 更新倒计时并调度下次同步。
    pub(crate) fn building_sync_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
    ) -> ShardReply {
        let version = self.player.version();
        if let Some(cache) = &self.building_cache {
            if cache.ts == ts && cache.version == version {
                if let Some(reply) = cache.reply(accept_gzip) { return reply; }
            }
        }
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{");
        let reusable = self.player.write_building_delta_fields(&mut body);
        body.extend_from_slice(b"}}");
        let reply = ShardReply { bytes: body.into(), gzip: false };
        if reusable {
            self.cache_response(self.sync_cache_entry(ts, version, &reply.bytes, accept_gzip, true), true);
        } else {
            self.building_cache = None;
        }
        reply
    }

    fn sync_cache_entry(
        &self, ts: i64, version: u64, body: &Bytes, gzip: bool, building: bool,
    ) -> BodyCache {
        let compressed = gzip.then(|| self.sync_gzip_slot(building, ts).unwrap_or_default());
        BodyCache {
            ts,
            version,
            bytes: if gzip { Bytes::new() } else { body.clone() },
            compressed,
        }
    }

    pub(crate) fn sync_status_reply(&mut self, ts: i64, push: Option<&[u8]>) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_status_body(ts, b"{}", push, part.as_bytes())),
            gzip: false,
        }
    }

    pub(crate) fn sync_push_message_reply(&mut self, ts: i64, push: Option<&[u8]>) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_push_message_body(
                ts,
                ts + 60,
                push,
                part.as_bytes(),
            )),
            gzip: false,
        }
    }
}
