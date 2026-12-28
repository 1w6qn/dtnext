use super::*;
use dtnext_ops::stronghold::{SaveEdit, SaveError, valid_key};
use dtnext_rules::autochess::simulation::solo_coin_preview::{CoinEditError, edit_preparation, round_action};
use dtnext_store::wal::AppendDurability;

impl ShardWorker {
    pub(super) fn edit_stronghold_round(
        &mut self, uid: &str, now: i64, phase_now: i64, edit: &SaveEdit, request_id: &str,
    ) -> Result<Option<Value>, SaveError> {
        let revision = edit.round_revision.as_deref()
            .filter(|r| r.len() == 64 && r.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(SaveError::Invalid)?;
        if !self.store.as_ref().is_some_and(ShardStore::wal_usable)
            || self.resources.autochess_rooms_unavailable
        {
            return Err(SaveError::Unavailable);
        }
        if !valid_key(&edit.activity) || !valid_key(&edit.version) || !edit.edits_round() {
            return Err(SaveError::Invalid);
        }
        let rooms = self.resources.autochess_rooms.clone().ok_or(SaveError::Unavailable)?;
        let data = self.resources.autochess.clone().ok_or(SaveError::Unavailable)?;
        let package = self.resources.package.clone().ok_or(SaveError::Unavailable)?;
        rooms.while_solo_editor_idle(uid, phase_now, || {
            let mut candidate = self.player_mut(uid).map_err(|_| SaveError::Unavailable)?.player.fork();
            let translate = |error| match error {
                CoinEditError::Unauthorized | CoinEditError::InvalidCoin => SaveError::Invalid,
                CoinEditError::Missing => SaveError::Missing,
                CoinEditError::UnsafePhase => SaveError::Rejected("当前已不在普通整备阶段，请刷新回合状态".into()),
                CoinEditError::WrongContent | CoinEditError::Stale => SaveError::Stale,
                CoinEditError::Rejected(reason) => SaveError::Rejected(reason),
            };
            if edit.field == "roundAction" {
                let action = edit.action.as_ref().ok_or(SaveError::Invalid)?;
                let proof = match (edit.value, edit.candidate.as_deref()) {
                    (0, None) => None,
                    (1, Some(proof)) => Some(proof),
                    _ => return Err(SaveError::Invalid),
                };
                let result = round_action(
                    &mut candidate, &package, &data, uid, &edit.activity, &edit.version,
                    edit.expected, revision, action, proof, now,
                ).map_err(translate)?;
                if proof.is_none() { return Ok(Some(result)); }
            } else {
                edit_preparation(
                    &mut candidate, &package, &data, uid, &edit.activity, &edit.version,
                    revision, &edit.field, edit.expected, edit.value, now,
                ).map_err(translate)?;
            }
            self.request(uid, now, persist::OP_OPERATOR_STRONGHOLD_SAVE)
                .durability(AppendDurability::Sync)
                .commit_action(|staged, _| {
                    staged.player = candidate;
                    Ok(())
                },
            ).map_err(|_| SaveError::Unavailable)?;
            let _ = self.resources.autochess_edits.send(uid.to_owned());
            tracing::info!(uid, request_id, activity=%edit.activity, field=%edit.field,
                action=?edit.action.as_ref().and_then(|v| v["kind"].as_str()), "local operator edited Stronghold preparation");
            Ok(None)
        })
    }
}
