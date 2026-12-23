use crate::*;

impl ShardWorker {
    pub(super) fn known_player(&self, uid: &str) -> Result<bool> {
        self.known_player_timed(uid, None)
    }

    pub(super) fn known_player_timed(&self, uid: &str, database: Option<&mut ReadPhase>) -> Result<bool> {
        if self.players.contains_key(uid) {
            return Ok(true);
        }
        match self.store.as_ref() {
            Some(store) => store.has_player_timed(uid, database),
            None => Ok(false),
        }
    }

    /// 取玩家；不存在则从状态库或种子物化，并重放尾部 WAL。
    pub(super) fn player_mut(&mut self, uid: &str) -> Result<&mut PlayerWorker> {
        self.player_mut_timed(uid, None)
    }

    pub(super) fn player_mut_timed(&mut self, uid: &str, database: Option<&mut ReadPhase>) -> Result<&mut PlayerWorker> {
        let needs_load = !self.players.contains_key(uid);
        if needs_load && self.players.len() >= self.max_players {
            self.evict_lru()?;
        }
        let promote = self.make_hot_player_room(uid);
        if needs_load {
            let mut state = match self.store.as_mut() {
                Some(store) => store
                    .materialize(&self.seed, self.resources.package.as_deref(), uid, database)
                    .with_context(|| format!("load player state for uid {uid}"))?,
                None => {
                    let mut state = self.seed.instantiate();
                    let repair = dtnext_rules::save_repair::prepare(
                        &mut state, self.resources.package.as_deref(), uid,
                    )?;
                    repair.apply(&mut state)?;
                    state.clear_dirty();
                    if let Some(deletes) = self.evicted_deletes.remove(uid) {
                        state.restore_pending_deletes(deletes);
                    }
                    state
                }
            };
            self.social_directory.observe_name(self.shard_id, uid, dtnext_rules::social_profile::nickname(&mut state));
            self.players.insert(
                uid.to_owned(),
                PlayerWorker::new(state, self.resources.package.clone()),
            );
        }
        Ok(self.touch_player(uid, promote))
    }

    pub(super) fn reserve_template_room(&mut self) -> Result<()> {
        if self.players.len() >= self.max_players {
            self.evict_lru()?;
        }
        Ok(())
    }

    pub(super) fn publish_prepared_template(&mut self, uid: &str, mut state: PlayerState) {
        let promote = self.make_hot_player_room(uid);
        self.social_directory.observe_name(
            self.shard_id,
            uid,
            dtnext_rules::social_profile::nickname(&mut state),
        );
        self.players.insert(
            uid.to_owned(),
            PlayerWorker::new(state, self.resources.package.clone()),
        );
        self.touch_player(uid, promote);
    }

    fn make_hot_player_room(&mut self, uid: &str) -> bool {
        if self.max_hot_players == 0 || self.hot_players.contains(uid) {
            return false;
        }
        if self.hot_players.len() >= self.max_hot_players {
            let seq = self.hot_order.pop_first().expect("hot player limit requires a victim");
            let victim = &self.resident_order[&seq];
            self.hot_players.remove(victim);
            self.players
                .get_mut(victim)
                .expect("hot player must be resident")
                .compact_memory();
        }
        true
    }

    fn touch_player(&mut self, uid: &str, promote: bool) -> &mut PlayerWorker {
        if promote {
            self.hot_players.insert(uid.to_owned());
        }
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let old_seq = player.last_used;
        if !promote && old_seq != 0 && old_seq == self.access_seq {
            return player;
        }
        self.access_seq += 1;
        let indexed_uid = self.resident_order.remove(&old_seq).unwrap_or_else(|| uid.to_owned());
        self.resident_order.insert(self.access_seq, indexed_uid);
        if self.hot_players.contains(uid) {
            self.hot_order.remove(&old_seq);
            self.hot_order.insert(self.access_seq);
        }
        player.last_used = self.access_seq;
        player
    }
}
