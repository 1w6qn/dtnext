use crate::ShardWorker;
use dtnext_ops::gold::{GoldEdit, GoldError, GoldResult};
use serde_json::json;

impl ShardWorker {
    pub(super) fn control_operator_gold(
        &mut self,
        uid: &str,
        edit: GoldEdit,
        request_id: &str,
    ) -> GoldResult {
        if !(0..=999_999_999).contains(&edit.gold)
            || uid.is_empty()
            || uid.chars().count() > 64
            || uid.chars().any(char::is_control)
        {
            return Err(GoldError::Invalid);
        }
        if self.store.is_none() {
            return Err(GoldError::Storage);
        }
        if !self.known_player(uid).map_err(|_| GoldError::Storage)? {
            return Err(GoldError::Missing);
        }
        let mut candidate = self
            .player_mut(uid)
            .map_err(|_| GoldError::Storage)?
            .player
            .fork();
        let before = candidate
            .get_i64(&["status", "gold"])
            .ok_or(GoldError::Invalid)?;
        let Some(expected) = edit.expected else {
            return Ok(json!({"uid":uid,"before":before,"after":edit.gold,"applied":false}));
        };
        if expected != before {
            return Err(GoldError::Conflict);
        }
        if before != edit.gold {
            candidate
                .wallet_set(dtnext_state::WalletCurrency::Gold, edit.gold)
                .map_err(|_| GoldError::Storage)?;
            let audit = serde_json::to_vec(
                &json!({"uid":uid,"before":before,"after":edit.gold,"requestId":request_id}),
            )
            .map_err(|_| GoldError::Storage)?;
            let write = crate::commit::PlayerWrite::joint(0, crate::persist::OP_OPERATOR_GOLD)
                .with_rows([(format!("ops-gold:{request_id}"), audit)], "运营操作需要持久化");
            self.commit_state(uid, write, candidate).map_err(|err| {
                tracing::warn!(?err,"commit operator gold");
                GoldError::Storage
            })?;
            tracing::info!(
                uid,
                before,
                after = edit.gold,
                request_id,
                "operator gold updated"
            );
        }
        Ok(json!({"uid":uid,"before":before,"after":edit.gold,"applied":true}))
    }
}
