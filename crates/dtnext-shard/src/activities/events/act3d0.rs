use crate::player_ops::activity::Act3D0Command;
use dtnext_rules::act3d0;

use crate::{
    anyhow_to_shard, persist, response, ShardError, ShardReply, ShardResult, ShardWorker,
};

impl ShardWorker {
    pub(crate) fn refresh_act3d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self
            .resources
            .package
            .as_deref()
            .is_some_and(|package| act3d0::has_open_rewards(package, now))
        {
            return Ok(());
        }
        self.commit_activity_refresh(uid, now, persist::OP_ACT3D0, act3d0::refresh)
    }

    pub(crate) fn act3d0_gacha_info(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
    ) -> ShardResult {
        let package = self
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("火蓝之心内容包不可用"))?;
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = act3d0::gacha_info(&mut player.player, &package, now, activity_id)?;
        let info = serde_json::to_vec(&info)?;
        Ok(ShardReply::plain(response::act3d0_get_gacha_info_body(&info)))
    }

    pub(crate) fn act3d0_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: Act3D0Command,
    ) -> ShardResult {
        self.commit_package_request(uid, now, persist::OP_ACT3D0, "火蓝之心内容包不可用", |player, package| {
            let state = &mut player.player;
            let body = match command {
                Act3D0Command::SelectFaction { faction } => {
                    act3d0::select_faction(state, package, now, activity_id, &faction)?;
                    let delta = player.take_delta_part();
                    response::act3d0_select_faction_body(delta.as_bytes())
                }
                Act3D0Command::ClaimMilestone { reward_id } => {
                    let item =
                        act3d0::claim_milestone(state, package, now, activity_id, &reward_id)?;
                    let item = serde_json::to_vec(&item)?;
                    let delta = player.take_delta_part();
                    response::act3d0_get_milestone_reward_body(&item, delta.as_bytes())
                }
                Act3D0Command::Draw { pool_id, count } => {
                    let outcome = act3d0::draw(
                        state,
                        package,
                        now,
                        activity_id,
                        &pool_id,
                        count,
                        rand::random(),
                    )?;
                    let items = serde_json::to_vec(&outcome.items)?;
                    let unlock = serde_json::to_vec(&outcome.unlock)?;
                    let clues = serde_json::to_vec(&outcome.clues)?;
                    let delta = player.take_delta_part();
                    response::act3d0_gacha_body(&items, &unlock, &clues, delta.as_bytes())
                }
            };
            Ok(body)
        })
    }
}
