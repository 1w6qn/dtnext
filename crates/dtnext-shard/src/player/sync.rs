//! 玩家与基建同步响应的投影、压缩和缓存。

use super::{BodyCache, PlayerWorker};
use crate::ShardReply;
use anyhow::Result;
use bytes::Bytes;
use dtnext_contract::response;
use std::io::Write;

impl PlayerWorker {
    /// push_medals 非空时在 user 之后追加 pushMessage（medalFinish）。
    ///
    /// 带推送的响应不写缓存：同 ts 重试必须静默（frozen_time 下 ts 不前进，
    /// 缓存了会把推送重放给客户端），而「推过一次」的状态已经落盘，不会再次点亮。
    pub(crate) fn sync_data_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        push_medals: &[String],
        activity_push: Option<&[u8]>,
    ) -> ShardReply {
        // pushFlags.status 不在这里推进：官服只在登录（新会话）时写，由 rules 的
        // reset_periodic（refresh_missions）按 60s 会话间隔判定后写，会话内同步保持原值。
        let version = self.player.version();
        let has_push = !push_medals.is_empty() || activity_push.is_some();
        if !has_push {
            if let Some(cache) = &self.cache {
                if cache.ts == ts && cache.version == version {
                    if accept_gzip {
                        if let Some(gz) = &cache.gzip {
                            return ShardReply {
                                bytes: gz.clone(),
                                gzip: true,
                            };
                        }
                    } else {
                        return ShardReply {
                            bytes: cache.identity.clone(),
                            gzip: false,
                        };
                    }
                }
            }
        }
        // 全量装配：prefix + 分区字节 + suffix（一次分配，无 Value 遍历）
        let user = self.player.user_bytes();
        let ts_text = ts.to_string();
        let mut body = Vec::with_capacity(user.len() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts_text.as_bytes());
        body.extend_from_slice(b",\"user\":");
        body.extend_from_slice(user);
        if has_push {
            body.extend_from_slice(b",\"pushMessage\":");
            match activity_push {
                Some(push) if push_medals.is_empty() => body.extend_from_slice(push),
                push => {
                    let mut messages: Vec<serde_json::Value> = push
                        .and_then(|bytes| serde_json::from_slice(bytes).ok())
                        .unwrap_or_default();
                    messages.push(serde_json::json!({
                        "path": "medalFinish",
                        "payload": { "idList": push_medals },
                    }));
                    body.extend_from_slice(&serde_json::to_vec(&messages).unwrap_or_default());
                }
            }
        }
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        // 全量状态已下发，脏位清空（后续 syncStatus 只报新改动）
        self.player.clear_dirty();
        let identity = Bytes::from(body);
        let gzip = if accept_gzip {
            gzip_compress(&identity).ok().map(Bytes::from)
        } else {
            None
        };
        let reply = match &gzip {
            Some(gz) => ShardReply {
                bytes: gz.clone(),
                gzip: true,
            },
            None => ShardReply {
                bytes: identity.clone(),
                gzip: false,
            },
        };
        // 推送只发一次：不缓存带 pushMessage 的响应，下一次同 ts 请求重建为静默响应。
        self.cache = if !has_push {
            Some(BodyCache {
                ts,
                version,
                identity,
                gzip,
            })
        } else {
            None
        };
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
                if accept_gzip {
                    if let Some(gz) = &cache.gzip {
                        return ShardReply {
                            bytes: gz.clone(),
                            gzip: true,
                        };
                    }
                } else {
                    return ShardReply {
                        bytes: cache.identity.clone(),
                        gzip: false,
                    };
                }
            }
        }
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{");
        let reusable = self.player.write_building_delta_fields(&mut body);
        body.extend_from_slice(b"}}");
        let identity = Bytes::from(body);
        let gzip = if accept_gzip {
            gzip_compress(&identity).ok().map(Bytes::from)
        } else {
            None
        };
        let reply = match &gzip {
            Some(gz) => ShardReply {
                bytes: gz.clone(),
                gzip: true,
            },
            None => ShardReply {
                bytes: identity.clone(),
                gzip: false,
            },
        };
        self.building_cache = reusable.then_some(BodyCache {
            ts,
            version,
            identity,
            gzip,
        });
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
