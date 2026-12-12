//! 单玩家工作区、响应缓存与增量投影。

mod account;
mod building;
mod operators;
mod progression;
mod sync;



use crate::ShardError;
use anyhow::Result;
use bytes::Bytes;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use std::sync::Arc;

/// 单玩家工作区。
pub(super) struct PlayerWorker {
    pub(super) player: PlayerState,
    /// 共享只读内容包（mmap + schema）；分片内解码记录零拷贝。
    pub(super) package: Option<Arc<Package>>,
    cache: Option<BodyCache>,
    /// /building/sync 响应缓存（与 syncData 缓存独立，318 号测例口径）。
    building_cache: Option<BodyCache>,
    pub(super) mail_meta_cache: Option<crate::mail::CachedMailMeta>,
    pub(super) account_squads: dtnext_rules::autochess::season::AccountSquads,
    pub(super) checked_retro: Option<dtnext_rules::retro_refresh::CheckedRetro>,
    pub(super) checked_blackstream: Option<Arc<dtnext_rules::sync_refresh::CheckedBlackstream>>,
    /// 最近一次访问序号（LRU）。
    pub(super) last_used: u64,
    /// Informational notice is sent at most once per resident player, not persisted in the save.
    pub(super) sent_server_notice: bool,
}

#[derive(Clone)]
struct BodyCache {
    ts: i64,
    version: u64,
    user: Option<dtnext_state::ClientStamp>,
    building_settled: bool,
    bytes: Bytes,
    compressed: Option<Arc<crate::response_gzip::GzipSlot>>,
}

impl BodyCache {
    fn matches_user(&self, player: &PlayerState) -> bool {
        self.user.as_ref().is_some_and(|stamp| stamp.matches(player))
    }

    fn size(&self) -> usize {
        self.compressed.as_ref().map_or(self.bytes.len(), |_| crate::response_gzip::CACHE_LIMIT)
    }

    fn reply(&self, gzip: bool) -> Option<crate::ShardReply> {
        match (gzip, self.compressed.as_ref()) {
            (true, Some(slot)) => Some(crate::ShardReply { bytes: slot.bytes()?, gzip: true }),
            (false, None) => Some(crate::ShardReply::plain(self.bytes.clone())),
            _ => None,
        }
    }
}

const MAX_RESPONSE_CACHE_BYTES: usize = 1024 * 1024;

impl PlayerWorker {
    fn cache_response(&mut self, cache: BodyCache, building: bool) {
        let size = cache.size();
        if size > MAX_RESPONSE_CACHE_BYTES {
            if building {
                self.building_cache = None;
            } else {
                self.cache = None;
            }
            return;
        }
        let other = if building { &mut self.cache } else { &mut self.building_cache };
        if other.as_ref().is_some_and(|other| other.size() + size > MAX_RESPONSE_CACHE_BYTES) {
            *other = None;
        }
        if building {
            self.building_cache = Some(cache);
        } else {
            self.cache = Some(cache);
        }
    }

    pub(super) fn sync_gzip_slot(&self, building: bool, ts: i64) -> Option<Arc<crate::response_gzip::GzipSlot>> {
        let cache = if building { &self.building_cache } else { &self.cache };
        let cache = cache.as_ref()?;
        let valid = if building { cache.version == self.player.version() } else { cache.matches_user(&self.player) };
        if cache.ts != ts || !valid {
            return None;
        }
        cache.compressed.clone()
    }

    pub(super) fn fork_request(&self) -> Self {
        let mut candidate = Self::new(self.player.fork(), self.package.clone());
        candidate.sent_server_notice = self.sent_server_notice;
        candidate.account_squads = self.account_squads.clone();
        candidate.checked_blackstream = self.checked_blackstream.clone();
        candidate.cache = self.cache.clone();
        candidate.building_cache = self.building_cache.clone();
        candidate
    }

    pub(super) fn publish_request(&mut self, candidate: Self) {
        self.publish_state(candidate.player);
        self.sent_server_notice = candidate.sent_server_notice;
        self.account_squads = candidate.account_squads;
        self.checked_blackstream = candidate.checked_blackstream;
        self.cache = candidate.cache.filter(|cache| cache.matches_user(&self.player));
        self.building_cache = candidate.building_cache.filter(|cache| cache.version == self.player.version());
    }

    /// 接受已准备的状态；不重置 LRU。
    pub(super) fn publish_state(&mut self, prepared: PlayerState) {
        self.player = prepared;
        self.cache = self.cache.take().filter(|cache| cache.matches_user(&self.player));
        self.building_cache = None;
    }

    pub(super) fn invalidate_responses(&mut self) {
        self.invalidate_user_response();
        self.building_cache = None;
    }

    pub(super) fn invalidate_user_response(&mut self) {
        self.cache = None;
    }

    pub(super) fn compact_memory(&mut self) {
        self.invalidate_responses();
        self.mail_meta_cache = None;
        self.account_squads = Default::default();
        self.checked_retro = None;
        self.checked_blackstream = None;
        self.player.compact_memory();
    }

    pub(super) fn new(player: PlayerState, package: Option<Arc<Package>>) -> Self {
        Self {
            player,
            package,
            cache: None,
            building_cache: None,
            mail_meta_cache: None,
            account_squads: Default::default(),
            checked_retro: None,
            checked_blackstream: None,
            last_used: 0,
            sent_server_notice: false,
        }
    }

    /// 任务奖励列表序列化（响应里的 items 字段）。
    pub(super) fn granted_items_json(
        items: &[dtnext_rules::GrantedItem],
    ) -> Result<Vec<u8>, ShardError> {
        let values: Vec<serde_json::Value> = items.iter().map(|item| item.to_json()).collect();
        serde_json::to_vec(&values).map_err(|err| ShardError::internal(err.to_string()))
    }

    /// Prepare a client-only view; the original candidate still goes to WAL.
    fn own_medal_boards_wire_view(&mut self) -> Option<PlayerState> {
        let list = dtnext_rules::social_profile::own_medal_boards_for_wire(&mut self.player)?;
        let mut view = self.player.fork();
        view.set_value(&["social", "medalBoardList"], list).ok()?.then_some(view)
    }

    pub(super) fn delta_reply(&mut self, encode: fn(&[u8]) -> Vec<u8>) -> crate::ShardReply {
        crate::ShardReply::plain(encode(self.take_delta_part().as_bytes()))
    }

    pub(super) fn take_delta_part(&mut self) -> String {
        self.player.take_delta_fields(&[])
    }

    pub(super) fn take_delta_part_with_forced(&mut self, forced: &[&[&str]]) -> String {
        self.player.take_delta_fields(forced)
    }
}

/// 从 `{"playerDataDelta":{...}}` 里取出 brace-less 内层（`"modified":...,"deleted":...`）。
pub(super) fn delta_part(json: &str) -> Option<String> {
    const PREFIX: &str = "{\"playerDataDelta\":{";
    json.strip_prefix(PREFIX)?
        .strip_suffix("}}")
        .map(|inner| inner.to_string())
}
