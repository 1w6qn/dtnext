//! 玩家与基建同步响应的投影、压缩和缓存。

use super::{BodyCache, PlayerWorker};
use crate::ShardReply;
use anyhow::Result;
use bytes::Bytes;
use dtnext_contract::response;
use std::io::Write;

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
                if cache.ts == ts && cache.version == version && cache.gzip == accept_gzip {
                    return ShardReply { bytes: cache.bytes.clone(), gzip: cache.gzip };
                }
            }
        }
        let mut body = Vec::with_capacity(self.player.user_size_hint() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"user\":");
        self.player.write_user_into(&mut body);
        if let Some(push) = push {
            body.extend_from_slice(b",\"pushMessage\":");
            body.extend_from_slice(push);
        }
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        self.player.clear_dirty();
        let reply = encoded_reply(body, accept_gzip);
        if push.is_none() {
            self.cache_response(BodyCache {
                ts, version, bytes: reply.bytes.clone(), gzip: reply.gzip,
            }, false);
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
            if cache.ts == ts && cache.version == version && cache.gzip == accept_gzip {
                return ShardReply { bytes: cache.bytes.clone(), gzip: cache.gzip };
            }
        }
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{");
        let reusable = self.player.write_building_delta_fields(&mut body);
        body.extend_from_slice(b"}}");
        let reply = encoded_reply(body, accept_gzip);
        if reusable {
            self.cache_response(BodyCache {
                ts, version, bytes: reply.bytes.clone(), gzip: reply.gzip,
            }, true);
        } else {
            self.building_cache = None;
        }
        reply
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

fn encoded_reply(body: Vec<u8>, accept_gzip: bool) -> ShardReply {
    if accept_gzip {
        if let Ok(gzip) = gzip_compress(&body) {
            return ShardReply { bytes: Bytes::from(gzip), gzip: true };
        }
    }
    ShardReply { bytes: Bytes::from(body), gzip: false }
}
fn gzip_compress(input: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(
        // 实测压缩比约 1:6.4（building/sync 192KB→30KB、syncData 1.3MB→232KB），
        // 一次留够，避免输出扩容时的整体拷贝。
        Vec::with_capacity(input.len() / 6 + 64),
        flate2::Compression::fast(),
    );
    encoder.write_all(input)?;
    Ok(encoder.finish()?)
}
