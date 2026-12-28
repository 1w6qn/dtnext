mod building;
mod progression;
mod sync;

use bytes::Bytes;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use std::sync::Arc;

pub(super) struct PlayerWorker {
    pub(super) player: PlayerState,
    pub(super) package: Option<Arc<Package>>,
    cache: Option<BodyCache>,
    /// building/sync 与 syncData 的投影和缓存独立。
    building_cache: Option<BodyCache>,
    pub(super) mail_meta_cache: Option<crate::mail::CachedMailMeta>,
    pub(super) account_squads: dtnext_rules::autochess::season::AccountSquads,
    pub(super) checked_retro: Option<dtnext_rules::retro_refresh::CheckedRetro>,
    pub(super) checked_activities: Option<(i64, u64)>,
    pub(super) sync_cache: dtnext_rules::sync_refresh::SyncCache,
    pub(super) last_used: u64,
    /// Informational notice is sent at most once per resident player, not persisted in the save.
    pub(super) sent_server_notice: bool,
}

#[derive(Clone)]
struct BodyCache {
    ts: i64,
    version: u64,
    user: Option<dtnext_state::ClientStamp>,
    settled: bool,
    bytes: Bytes,
    packed_user: Option<sync::PackedUser>,
    compressed: Option<Arc<crate::reply::gzip::GzipSlot>>,
}

impl BodyCache {
    fn matches_user(&self, player: &PlayerState) -> bool {
        self.user.as_ref().is_some_and(|stamp| stamp.matches(player))
    }

    fn size(&self) -> usize {
        self.packed_user.as_ref().map_or_else(
            || {
                self.compressed
                    .as_ref()
                    .map_or(self.bytes.len(), |_| crate::reply::gzip::CACHE_LIMIT)
            },
            |packed| packed.size(),
        )
    }

    fn reply(&self, gzip: bool) -> Option<crate::ShardReply> {
        match (gzip, self.compressed.as_ref()) {
            (true, Some(slot)) => Some(crate::ShardReply {
                bytes: slot.bytes()?,
                gzip: true,
            }),
            (false, None) if self.packed_user.is_none() => {
                Some(crate::ShardReply::plain(self.bytes.clone()))
            }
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

    pub(super) fn sync_gzip_slot(&self, building: bool, ts: i64) -> Option<Arc<crate::reply::gzip::GzipSlot>> {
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
        candidate.sync_cache = self.sync_cache.clone();
        candidate.cache = self.cache.clone();
        candidate.building_cache = self.building_cache.clone();
        candidate
    }

    pub(super) fn publish_request(&mut self, candidate: crate::commit::Committed<Self>) {
        let candidate = candidate.into_inner();
        self.player = candidate.player;
        self.sent_server_notice = candidate.sent_server_notice;
        self.account_squads = candidate.account_squads;
        self.sync_cache = candidate.sync_cache;
        self.cache = candidate.cache.filter(|cache| cache.matches_user(&self.player));
        self.building_cache = candidate.building_cache.filter(|cache| cache.version == self.player.version());
    }

    pub(super) fn publish_state(&mut self, prepared: crate::commit::Committed<PlayerState>) {
        self.player = prepared.into_inner();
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

    pub(super) fn clear_derived_caches(&mut self) {
        self.invalidate_responses();
        self.mail_meta_cache = None;
        self.account_squads = Default::default();
        self.checked_retro = None;
        self.checked_activities = None;
        self.sync_cache = Default::default();
    }

    pub(super) fn compact_memory(&mut self) {
        self.clear_derived_caches();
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
            checked_activities: None,
            sync_cache: Default::default(),
            last_used: 0,
            sent_server_notice: false,
        }
    }

    /// Prepare a client-only view; the original candidate still goes to WAL.
    pub(super) fn own_medal_boards_wire_view(&mut self) -> Option<PlayerState> {
        let list = dtnext_rules::social_profile::own_medal_boards_for_wire(&mut self.player)?;
        let mut view = self.player.fork();
        view.set_value(&["social", "medalBoardList"], list).ok()?.then_some(view)
    }

    pub(super) fn delta_reply(&mut self, encode: impl FnOnce(&[u8]) -> Vec<u8>) -> crate::ShardReply {
        crate::ShardReply::plain(encode(self.take_delta_part().as_bytes()))
    }

    pub(super) fn json_delta_body(
        &mut self,
        field: &(impl serde::Serialize + ?Sized),
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> crate::ShardResult<Vec<u8>> {
        let json = serde_json::to_vec(field)?;
        Ok(encode(&json, self.take_delta_part().as_bytes()))
    }

    pub(super) fn json_delta_reply(
        &mut self,
        field: &(impl serde::Serialize + ?Sized),
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> crate::ShardResult {
        self.json_delta_body(field, encode).map(crate::ShardReply::plain)
    }

    pub(super) fn social_point_reply(
        &mut self,
        count: i64,
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> crate::ShardResult {
        let rewards = if count > 0 {
            serde_json::json!([{"id": "SOCIAL_PT", "type": "SOCIAL_PT", "count": count}])
        } else {
            serde_json::json!([])
        };
        self.json_delta_reply(&rewards, encode)
    }

    pub(super) fn take_delta_part(&mut self) -> String {
        self.player.take_delta_fields(&[])
    }

    pub(super) fn take_delta_part_with_forced(&mut self, forced: &[&[&str]]) -> String {
        self.player.take_delta_fields(forced)
    }
}

pub(super) fn delta_fields_from_envelope(json: &str) -> Option<&str> {
    const PREFIX: &str = "{\"playerDataDelta\":{";
    json.strip_prefix(PREFIX)?
        .strip_suffix("}}")
}
