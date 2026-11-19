//! 玩家与基建同步响应的投影、压缩和缓存。

use super::{delta_part, BodyCache, PlayerWorker};
use crate::building_report::{assist_report_favor_snapshot, assist_report_record_favor};
use crate::{building, ShardReply};
use anyhow::Result;
use bytes::Bytes;
use dtnext_contract::{encode::EMPTY_DELTA, response};
use dtnext_rules::{BuildingConstants, ClueConstants, ManufactFormula, TradingConstants};
use std::collections::HashMap;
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
    ) -> ShardReply {
        // pushFlags.status 不在这里推进：官服只在登录（新会话）时写，由 rules 的
        // reset_periodic（refresh_missions）按 60s 会话间隔判定后写，会话内同步保持原值。
        let version = self.player.version();
        if push_medals.is_empty() {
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
        if !push_medals.is_empty() {
            let push = serde_json::json!([{
                "path": "medalFinish",
                "payload": { "idList": push_medals },
            }]);
            body.extend_from_slice(b",\"pushMessage\":");
            body.extend_from_slice(&serde_json::to_vec(&push).unwrap_or_default());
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
        self.cache = if push_medals.is_empty() {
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

    /// building/sync 的单遍装配：直接把响应字节拼进一个缓冲。
    ///
    /// 通用 forced-delta 要经历「分区树编码 → DeltaNode → 整段 197KB JSON String →
    /// delta_part 再拷一次 → body 再拷一次」；这里改成 building 分区 JSON 直接写进
    /// 响应缓冲（一次编码 + 一次拼接），其它脏分区的小路径用 DeltaNode 追加。
    /// 其它分区整体替换（whole）、event 分区有 building 之外的脏路径时返回 None，
    /// 退回通用路径。
    fn building_sync_fast(&mut self, ts: i64) -> Option<Vec<u8>> {
        let dirty = self.player.dirty_partitions();
        let mut event_dirty = false;
        for key in &dirty {
            match *key {
                "building" => {}
                "event" => event_dirty = true,
                _ => {
                    if self.player.partition_is_whole(key) {
                        return None;
                    }
                }
            }
        }
        if self.player.partition_is_whole("event") {
            return None;
        }
        if event_dirty {
            let paths = self.player.dirty_paths("event")?;
            if paths
                .iter()
                .any(|path| path.len() != 1 || path[0] != "building")
            {
                return None;
            }
        }
        let event_ts = self.player.get_i64(&["event", "building"])?;
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{\"building\":");
        if !self.player.append_partition_json("building", &mut body) {
            return None;
        }
        body.extend_from_slice(b",\"event\":{\"building\":");
        body.extend_from_slice(event_ts.to_string().as_bytes());
        body.push(b'}');
        let mut tail = Vec::new();
        self.player
            .append_other_dirty_entries(&["building", "event"], &mut tail)?;
        if !tail.is_empty() {
            body.push(b',');
            body.extend_from_slice(&tail);
        }
        body.extend_from_slice(b"},\"deleted\":{}}}");
        self.player.clear_dirty();
        Some(body)
    }

    /// 模块 #2：/building/sync —— 推进时间线 + 恒下发完整 building + 独立缓存。
    ///
    /// 响应形状对齐旧实现：{ts, playerDataDelta:{modified,deleted}}，其中 modified.building
    /// 恒为完整分区（客户端据此渲染房间倒计时并调度下一次 sync，只给增量会触发无限 sync）。
    pub(crate) fn building_sync_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        formulas: &HashMap<String, ManufactFormula>,
        constants: &BuildingConstants,
        trading: &TradingConstants,
        clue: &ClueConstants,
    ) -> Result<ShardReply> {
        if self.building_ticked_ts != Some(ts) {
            // 副手报告日聚合：tick 内 accrue_favor 会给在岗+副手加信赖，tick 前后各抓一次快照，
            // 写入当前游戏日 `cur` 的首次/最近值；只有跨 04:00 才结算成已结束日桶。
            let favor_before = assist_report_favor_snapshot(&mut self.player);
            let package = self.package.clone();
            building::tick(
                &mut self.player,
                formulas,
                constants,
                trading,
                clue,
                package.as_deref(),
                ts,
            )?;
            let favor_after = assist_report_favor_snapshot(&mut self.player);
            assist_report_record_favor(&mut self.player, ts, &favor_before, &favor_after);
            self.building_ticked_ts = Some(ts);
        }
        let version = self.player.version();
        if let Some(cache) = &self.building_cache {
            if cache.ts == ts && cache.version == version {
                if accept_gzip {
                    if let Some(gz) = &cache.gzip {
                        return Ok(ShardReply {
                            bytes: gz.clone(),
                            gzip: true,
                        });
                    }
                } else {
                    return Ok(ShardReply {
                        bytes: cache.identity.clone(),
                        gzip: false,
                    });
                }
            }
        }
        // 无论 tick 是否改动，modified.building（完整分区）与 modified.event.building
        // 都必须随响应下发：客户端据此渲染房间倒计时并调度下一次 sync。
        let forced: [&[&str]; 2] = [&["building"], &["event", "building"]];
        let fast = self.building_sync_fast(ts);
        let identity = match fast {
            Some(bytes) => Bytes::from(bytes),
            None => {
                let part = match self.player.take_delta_json_with_forced(&forced) {
                    Some(json) => delta_part(&json).unwrap_or_else(|| {
                        tracing::warn!(
                            "unexpected forced delta shape; falling back to empty delta"
                        );
                        String::from_utf8_lossy(EMPTY_DELTA).into_owned()
                    }),
                    None => String::from_utf8_lossy(EMPTY_DELTA).into_owned(),
                };
                Bytes::from(response::building_sync_body(ts, part.as_bytes()))
            }
        };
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
        self.building_cache = Some(BodyCache {
            ts,
            version,
            identity,
            gzip,
        });
        Ok(reply)
    }

    pub(crate) fn sync_status_reply(&mut self, ts: i64) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_status_body(ts, b"{}", part.as_bytes())),
            gzip: false,
        }
    }

    pub(crate) fn sync_push_message_reply(&mut self, ts: i64) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_push_message_body(
                ts,
                ts + 60,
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
