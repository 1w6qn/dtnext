use dtnext_ops::earned_progress::{Claim, Error, Result};
use serde_json::json;

use crate::{persist, ShardError, ShardWorker};

impl ShardWorker {
    pub(super) fn control_earned_progress(
        &mut self, uid: &str, now: i64, input: Option<Claim>,
    ) -> Result {
        if crate::validate_control_token(uid, "uid").is_err() {
            return Err(Error::Missing);
        }
        if self.store.is_none() || self.resources.package.is_none() {
            return Err(Error::Unavailable);
        }
        if !self.known_player(uid).map_err(|_| Error::Unavailable)? {
            return Err(Error::Missing);
        }
        let Some(claim) = input else {
            let package = self.resources.package.clone().ok_or(Error::Unavailable)?;
            let player = &self.player_mut(uid).map_err(|_| Error::Unavailable)?.player;
            let revision = player.version();
            let (_, counts) = dtnext_rules::earned_progress::prepare(player, &package, now)
                .map_err(|_| Error::Unavailable)?;
            return Ok(json!({"revision":revision, "published":false, "claims":counts}));
        };
        self.commit_user_request_checked(uid, now, persist::OP_OPERATOR_EARNED_PROGRESS, |actor, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("未加载内容包"))?;
            if claim.expected_revision != actor.player.version() {
                return Err(ShardError { status: 409, body: Default::default() });
            }
            let (ready, counts) = dtnext_rules::earned_progress::prepare(&actor.player, package, now)?;
            let published = !counts.empty();
            if published { actor.player = ready; }
            Ok(json!({"revision":actor.player.version(), "published":published, "claims":counts}))
        }).map_err(|error| if error.status == 409 { Error::Conflict } else { Error::Unavailable })
    }
}
