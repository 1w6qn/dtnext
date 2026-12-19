//! Explicit local desktop edits of an already paused solo preparation.
use super::*;
use dtnext_ops::stronghold::{SaveEdit, SaveError, valid_key};
use dtnext_rules::autochess::simulation::solo_coin_preview::{CoinEditError, edit_paused_round};
use dtnext_store::wal::AppendDurability;

impl ShardWorker {
    pub(super) fn edit_paused_stronghold_round(
        &mut self, uid: &str, now: i64, phase_now: i64, edit: &SaveEdit, request_id: &str,
    ) -> Result<(), SaveError> {
        let revision = edit.round_revision.as_deref()
            .filter(|r| r.len() == 64 && r.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(SaveError::Invalid)?;
        if uid != "1" || !self.store.as_ref().is_some_and(ShardStore::wal_usable)
            || self.resources.autochess_rooms_unavailable
        {
            return Err(SaveError::Unavailable);
        }
        if !valid_key(&edit.activity) || !valid_key(&edit.version) || !edit.edits_round() {
            return Err(SaveError::Invalid);
        }
        let rooms = self.resources.autochess_rooms.clone().ok_or(SaveError::Unavailable)?;
        let data = self.resources.autochess.clone().ok_or(SaveError::Unavailable)?;
        rooms.while_solo_editor_idle(uid, phase_now, || {
            let applied = self.commit_user_partitions(
                uid, now, persist::OP_OPERATOR_STRONGHOLD_SAVE, AppendDurability::Sync,
                |staged, package| {
                    let package = package.ok_or_else(|| ShardError::unavailable("missing package"))?;
                    Ok(edit_paused_round(
                        &mut staged.player, package, &data, uid, &edit.activity, &edit.version,
                        revision, &edit.field, edit.expected, edit.value, now,
                    ))
                },
            ).map_err(|_| SaveError::Unavailable)?;
            applied.map_err(|error| match error {
                CoinEditError::Unauthorized | CoinEditError::InvalidCoin => SaveError::Invalid,
                CoinEditError::Missing => SaveError::Missing,
                CoinEditError::UnsafePhase => SaveError::Busy,
                CoinEditError::WrongContent | CoinEditError::Stale => SaveError::Stale,
            })?;
            tracing::info!(uid, request_id, activity=%edit.activity, field=%edit.field,
                old=edit.expected, new=edit.value, "local operator edited paused Stronghold round");
            Ok(())
        })
    }
}
