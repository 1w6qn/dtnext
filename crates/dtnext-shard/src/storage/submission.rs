//! 提交期间独占分片存储。只有成功追加的帧可以发布索引和辅助行。
use super::*;

struct Submission<'a, Phase> {
    store: &'a mut ShardStore,
    uid: &'a str,
    aux: AuxRows,
    flush_aux: bool,
    phase: Phase,
}

struct Prepared {
    write: PlayerWrite,
    state: PendingState,
    kind: u16,
}

struct Appended {
    record: PendingRecord,
    full: bool,
    player_changed: bool,
}

impl ShardStore {
    pub(crate) fn submit(
        &mut self,
        uid: &str,
        mut write: PlayerWrite,
        state: PendingState,
    ) -> Result<Option<PendingRecord>> {
        let aux = self.changed_aux(std::mem::take(&mut write.rows))?;
        let state = match state {
            PendingState::Partitions { partitions } if partitions.is_empty() => {
                PendingState::Auxiliary
            }
            other => other,
        };
        if matches!(state, PendingState::Auxiliary) && aux.is_empty() {
            return Ok(None);
        }
        if write.now == 0 {
            write.now = self.request.map_or(0, |request| request.now);
        }
        let prepared = Submission::prepare(self, uid, write, state, aux)?;
        Ok(Some(prepared.append()?.publish()))
    }

    pub(crate) fn commit_aux_only(&mut self, uid: &str, write: PlayerWrite) -> Result<()> {
        self.submit(uid, write, PendingState::Auxiliary).map(drop)
    }
}

impl<'a> Submission<'a, Prepared> {
    fn prepare(
        store: &'a mut ShardStore,
        uid: &'a str,
        mut write: PlayerWrite,
        state: PendingState,
        mut aux: AuxRows,
    ) -> Result<Self> {
        anyhow::ensure!(
            store.wal_usable(),
            "WAL append disabled after an earlier failure; recovery required"
        );
        if write.operation != persist::OP_ARKHUB_EXCHANGE_APPLY
            && !matches!(&state, PendingState::Auxiliary)
        {
            if let Some(journal) = store
                .exchange_guard
                .as_ref()
                .filter(|j| j.guards_player(uid))
            {
                let (full, changes) = state.guarded_values()?;
                journal.admit_player_write(uid, &changes, full)?;
            }
        }
        // 业务辅助行随 Sync 联合提交立即投影，时间轴本身由检查点批量刷盘。
        let flush_aux = !aux.is_empty();
        store.prepare_history(uid, &mut write, &state, &mut aux)?;
        let kind = state.frame_kind(!aux.is_empty())?;
        Ok(Self {
            store,
            uid,
            aux,
            flush_aux,
            phase: Prepared { write, state, kind },
        })
    }

    fn append(self) -> Result<Submission<'a, Appended>> {
        let Self {
            store,
            uid,
            aux,
            flush_aux,
            phase: Prepared { write, state, kind },
        } = self;
        let full = matches!(state, PendingState::Snapshot { .. });
        let frame = store.encoder.encode_frame(
            wal::frame_prefix_len(uid)?,
            write.operation,
            state,
            &aux,
        )?;
        let record = store
            .wal
            .append_frame(write.now, uid, kind, frame, write.durability)?;
        Ok(Submission {
            store,
            uid,
            aux,
            flush_aux,
            phase: Appended {
                record,
                full,
                player_changed: kind != OP_AUX_ONLY,
            },
        })
    }
}

impl Submission<'_, Appended> {
    fn publish(self) -> PendingRecord {
        let Self {
            store,
            uid,
            aux,
            flush_aux,
            phase,
        } = self;
        store.aux.publish(store.wal.seq(), aux);
        if phase.player_changed {
            if let Some(player) = store.pending.get_mut(uid) {
                player.full |= phase.full;
            } else {
                store.pending.insert(
                    uid.to_owned(),
                    PendingPlayer {
                        full: phase.full,
                        ..Default::default()
                    },
                );
            }
        }
        if flush_aux {
            if let Err(error) = store.aux.flush(&store.db) {
                tracing::warn!(shard = store.shard_id, %error, "deferred committed WAL auxiliary projection");
            }
        }
        phase.record
    }
}
