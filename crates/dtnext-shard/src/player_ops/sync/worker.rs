use crate::*;

impl ShardWorker {
    pub(crate) fn refresh_retro(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let Some(mut prepared) = dtnext_rules::retro_refresh::prepare_refresh(
            &mut player.player, &package, now, &mut player.checked_retro,
        )? else {
            return Ok(());
        };
        self.append_player_result(uid, now, persist::OP_RETRO_REFRESH, &mut prepared)?;
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(prepared);
        Ok(())
    }

    pub(crate) fn refresh_story_collections(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self.resources.package.as_deref().is_some_and(|package| {
            dtnext_rules::story_collection::has_open_rewards(package, now)
        }) {
            return Ok(());
        }
        self.commit_activity_refresh(
            uid, now, persist::OP_STORY_COLLECTION, dtnext_rules::story_collection::refresh,
        )
    }

    pub(crate) fn refresh_backflow(&mut self, uid: &str, now: i64, login: bool) -> Result<(), ShardError> {
        if self.resources.package.is_none() { return Ok(()); }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !login && !dtnext_rules::backflow::needs_status_refresh(&mut player.player, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_BACKFLOW, |worker, package| {
            let Some(package) = package else { return Ok(()); };
            let before = worker.player.version();
            dtnext_rules::backflow::refresh_online(&mut worker.player, package, now, login)?;
            if before != worker.player.version() && dtnext_rules::backflow::projects_campaign(&mut worker.player) {
                dtnext_rules::campaign::refresh(&mut worker.player, package, now)?;
            }
            Ok(())
        })
    }

    pub(crate) fn refresh_campaign_return_training(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if dtnext_rules::campaign::needs_return_training_refresh(&mut player.player, &package, now) {
            self.commit_user_request_checked(
                uid,
                now,
                persist::OP_CAMPAIGN_RETURN_TRAINING,
                |player, _| {
                    dtnext_rules::campaign::refresh(&mut player.player, &package, now)?;
                    Ok(())
                },
            )?;
        }
        Ok(())
    }

    pub(crate) fn refresh_mainss(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, persist::OP_MAINSS, dtnext_rules::mainss::refresh)
    }
}
