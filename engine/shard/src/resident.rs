use crate::*;
use std::collections::BTreeMap;

/// 热玩家是常驻玩家中最近访问的一段。两份顺序共用访问序号，UID 只索引一次。
pub(super) struct Residency {
    limit: usize,
    hot_limit: usize,
    clock: u64,
    residents: BTreeMap<u64, String>,
    hot: BTreeSet<u64>,
}

impl Residency {
    pub(super) fn new(limit: usize, hot_limit: usize) -> Self {
        Self {
            limit,
            hot_limit,
            clock: 0,
            residents: BTreeMap::new(),
            hot: BTreeSet::new(),
        }
    }

    fn touch(&mut self, uid: &str, last_used: &mut u64) -> Option<&str> {
        if *last_used != 0 && *last_used == self.clock {
            return None;
        }
        let indexed = self
            .residents
            .remove(last_used)
            .unwrap_or_else(|| uid.to_owned());
        self.clock += 1;
        self.residents.insert(self.clock, indexed);
        let previous = std::mem::replace(last_used, self.clock);
        if self.hot_limit == 0 {
            return None;
        }
        self.hot.remove(&previous);
        self.hot.insert(self.clock);
        if self.hot.len() <= self.hot_limit {
            return None;
        }
        let cold = self.hot.pop_first().expect("over hot limit");
        Some(&self.residents[&cold])
    }
}

#[derive(Debug)]
pub(super) struct InMemoryShardFull {
    shard: usize,
    limit: usize,
}

impl std::fmt::Display for InMemoryShardFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "内存分片 {} 已达 {} 名玩家上限，请调高 max_players_per_shard 或配置 log_dir",
            self.shard, self.limit
        )
    }
}

impl std::error::Error for InMemoryShardFull {}

impl ShardWorker {
    pub(super) fn known_player(&self, uid: &str) -> Result<bool> {
        self.known_player_timed(uid, None)
    }

    pub(super) fn known_player_timed(
        &self,
        uid: &str,
        database: Option<&mut ReadPhase>,
    ) -> Result<bool> {
        if self.players.contains_key(uid) {
            return Ok(true);
        }
        match self.store.as_ref() {
            Some(store) => store.has_player_timed(uid, database),
            None => Ok(false),
        }
    }

    pub(super) fn find_player_mut(&mut self, uid: &str) -> ShardResult<Option<&mut PlayerWorker>> {
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Ok(None);
        }
        self.player_mut(uid).map(Some).map_err(anyhow_to_shard)
    }

    pub(super) fn player_mut(&mut self, uid: &str) -> Result<&mut PlayerWorker> {
        self.player_mut_timed(uid, None)
    }

    pub(super) fn player_mut_timed(
        &mut self,
        uid: &str,
        database: Option<&mut ReadPhase>,
    ) -> Result<&mut PlayerWorker> {
        if self.players.contains_key(uid) {
            return Ok(self.touch_player(uid));
        }
        self.reserve_player_room()?;
        let state = match self.store.as_mut() {
            Some(store) => store
                .materialize(&self.seed, self.resources.package.as_deref(), uid, database)
                .with_context(|| format!("load player state for uid {uid}"))?,
            None => {
                let mut state = self.seed.instantiate();
                let repair = dtnext_rules::save_repair::prepare(
                    &mut state,
                    self.resources.package.as_deref(),
                    uid,
                )?;
                repair.apply(&mut state)?;
                state.clear_dirty();
                state
            }
        };
        Ok(self.insert_resident(uid, state))
    }

    pub(super) fn reserve_player_room(&mut self) -> Result<()> {
        if self.players.len() < self.residency.limit {
            return Ok(());
        }
        let store = self.store.as_mut().ok_or(InMemoryShardFull {
            shard: self.shard_id,
            limit: self.residency.limit,
        })?;
        let (&seq, uid) = self
            .residency
            .residents
            .first_key_value()
            .expect("full shard has a resident");
        store
            .save_evicted(uid, &self.players[uid].player)
            .with_context(|| format!("save evicted player {uid}"))?;
        self.players.remove(uid);
        self.residency.hot.remove(&seq);
        tracing::debug!(%uid, players = self.players.len(), "evict player state");
        self.residency.residents.remove(&seq);
        Ok(())
    }

    pub(super) fn insert_resident(
        &mut self,
        uid: &str,
        mut state: PlayerState,
    ) -> &mut PlayerWorker {
        state.clear_evidence();
        self.social_directory.observe_name(
            self.shard_id,
            uid,
            dtnext_rules::social_profile::nickname(&mut state),
        );
        self.players.insert(
            uid.to_owned(),
            PlayerWorker::new(state, self.resources.package.clone()),
        );
        self.touch_player(uid)
    }

    fn touch_player(&mut self, uid: &str) -> &mut PlayerWorker {
        let player = self.players.get_mut(uid).expect("resident player");
        if let Some(cold) = self.residency.touch(uid, &mut player.last_used) {
            self.players
                .get_mut(cold)
                .expect("hot player must be resident")
                .compact_memory();
        }
        self.players.get_mut(uid).expect("resident player")
    }
}
