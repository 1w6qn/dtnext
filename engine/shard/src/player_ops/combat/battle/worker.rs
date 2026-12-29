use crate::*;

impl ShardWorker {
    pub(super) fn quest_assist_plan(
        &mut self, uid: &str, now: i64, squad: Option<&str>, ask: bool,
    ) -> ShardResult<dtnext_rules::social::QuestAssistPlan> {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        Ok(dtnext_rules::social::quest_assist_plan(&mut player.player, player.package.as_deref(), now, ask, squad)?)
    }
}
