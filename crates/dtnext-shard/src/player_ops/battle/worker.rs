use crate::*;

impl ShardWorker {
    pub(super) fn quest_assist_context(&mut self, uid: &str, squad_id: Option<&str>, now: i64) -> ShardResult {
        let worker = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let epoch = worker.package.as_deref().and_then(|package| dtnext_rules::social::quest_assist_epoch(package, now));
        let player = &mut worker.player;
        let excluded = dtnext_rules::quest::squad_operator_ids(player, squad_id)?;
        let last_battle = player.get(&["dnExt", "socialAssistLastBattle"]);
        let bytes = serde_json::to_vec(&(excluded, last_battle, epoch))?;
        Ok(ShardReply::plain(bytes))
    }

    pub(super) fn quest_char_professions(&mut self, char_ids: &[String]) -> ShardResult {
        let professions: Vec<Option<String>> = match self.resources.package.as_deref() {
            Some(package) => char_ids
                .iter()
                .map(|char_id| dtnext_rules::char_profession(package, char_id))
                .collect(),
            None => vec![None; char_ids.len()],
        };
        let display_limit = self
            .resources
            .package
            .as_deref()
            .and_then(|package| package.root_record("gamedata_const", "clz_Torappu_GameDataConsts"))
            .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
            .and_then(|limit| usize::try_from(limit).ok())
            .unwrap_or(0);
        let bytes = serde_json::to_vec(&(professions, display_limit))?;
        Ok(ShardReply::plain(bytes))
    }
}
