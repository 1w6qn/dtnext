//! 玩家与基建同步响应的投影、压缩和缓存。

use super::{BodyCache, PlayerWorker};
use crate::ShardReply;
use bytes::Bytes;
use dtnext_contract::response;

fn sync_prefix(ts: i64) -> String {
    format!(r#"{{"result":0,"ts":{ts},"user":"#)
}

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
        let mut preset = self.managed_progress_wire_view(ts);
        let has_preset = preset.is_some();
        if push.is_none() && !has_preset {
            if let Some(cache) = self.cache.as_mut().filter(|cache| cache.matches_user(&self.player)) {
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
        if let Some(view) = preset.as_mut() {
            if let Some(medals) = dtnext_rules::social_profile::own_medal_boards_for_wire(&mut self.player) {
                let _ = view.set_value(&["social", "medalBoardList"], medals);
            }
            view.write_client_user_into(&mut body);
        } else if let Some(mut view) = self.own_medal_boards_wire_view() {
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
        if push.is_none() && !has_preset {
            let entry = self.sync_cache_entry(ts, version, &reply.bytes, accept_gzip, prefix_len);
            self.cache_response(entry, false);
        } else {
            self.cache = None;
        }
        reply
    }

    /// 同一秒内，只有已验证时间线和线索刷新均无变更的版本才能跳过候选态。
    pub(crate) fn settled_building_reply(&self, ts: i64, gzip: bool) -> Option<ShardReply> {
        let cache = self.building_cache.as_ref()?;
        if cache.building_settled && cache.ts == ts && cache.version == self.player.version() {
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
                cache.building_settled = settled;
                if let Some(reply) = cache.reply(accept_gzip) { return reply; }
            }
        }
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{");
        let reusable = self.player.write_building_delta_fields(&mut body);
        body.extend_from_slice(b"}}");
        let reply = ShardReply::plain(body);
        if reusable {
            let mut cache = self.sync_cache_entry(ts, version, &reply.bytes, accept_gzip, 0);
            cache.building_settled = settled;
            self.cache_response(cache, true);
        } else {
            self.building_cache = None;
        }
        reply
    }

    fn sync_cache_entry(
        &mut self, ts: i64, version: u64, body: &Bytes, gzip: bool, prefix_len: usize,
    ) -> BodyCache {
        let building = prefix_len == 0;
        let compressed = gzip.then(|| self.sync_gzip_slot(building, ts)
            .unwrap_or_else(|| crate::response_gzip::GzipSlot::new(prefix_len).into()));
        BodyCache {
            ts,
            version,
            user: (!building).then(|| self.player.client_stamp()),
            building_settled: false,
            bytes: if gzip { Bytes::new() } else { body.clone() },
            compressed,
        }
    }

    pub(crate) fn sync_status_reply(&mut self, ts: i64, push: Option<&[u8]>, project_friend_assist: bool) -> ShardReply {
        let part = if let Some(mut view) = self.managed_progress_wire_view(ts) {
            let data = if project_friend_assist {
                view.take_delta_fields(&[&["social", "assistCharList"]])
            } else {
                view.take_delta_fields(&[])
            };
            self.player.clear_dirty();
            data
        } else if project_friend_assist {
            self.take_delta_part_with_forced(&[&["social", "assistCharList"]])
        } else {
            self.take_delta_part()
        };
        ShardReply::plain(response::sync_status_body(ts, b"{}", push, part.as_bytes()))
    }

    pub(crate) fn sync_push_message_reply(&mut self, ts: i64, push: Option<&[u8]>) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply::plain(response::sync_push_message_body(
            ts,
            ts + 60,
            push,
            part.as_bytes(),
        ))
    }
}
