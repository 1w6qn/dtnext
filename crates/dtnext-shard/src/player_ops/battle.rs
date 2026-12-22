mod worker {
    use crate::*;

    impl ShardWorker {
        pub(super) fn quest_assist_context(
            &mut self,
            uid: &str,
            squad_id: Option<&str>,
            now: i64,
        ) -> ShardResult {
            let worker = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let epoch = worker
                .package
                .as_deref()
                .and_then(|package| dtnext_rules::social::quest_assist_epoch(package, now));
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
                .and_then(|package| {
                    package.root_record("gamedata_const", "clz_Torappu_GameDataConsts")
                })
                .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
                .and_then(|limit| usize::try_from(limit).ok())
                .unwrap_or(0);
            let bytes = serde_json::to_vec(&(professions, display_limit))?;
            Ok(ShardReply::plain(bytes))
        }
    }
}

pub struct NativeQuestAssist {
    pub request_key: String,
    pub stale: bool,
    pub build: Option<dtnext_rules::battle::journey::BorrowedOperator>,
}

player_operation! {
    QuestAssistContext { squad_id: Option<String> }
    [Skip] |worker, uid, now| worker.quest_assist_context(uid, squad_id.as_deref(), now)
}

player_operation! {
    QuestCharProfessions { char_ids: Vec<String> }
    [Skip] |worker, _uid, _now| worker.quest_char_professions(&char_ids)
}

player_operation! { |uid, now|
    QuestBattleStart {
        stage_id: Option<String>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        native_assist: Option<NativeQuestAssist>,
        is_replay: bool,
        is_retro: bool,
        six_star_tags: Option<Vec<String>>,
        auto_deploy: Option<dtnext_rules::battle::continuous::AutoDeploy>,
    } [Ordinary] =>
        quest_battle_start(
            stage_id.as_deref(),
            start_ts,
            use_practice_ticket,
            &squad,
            assist_friend.as_deref(),
            provider_uid.as_deref(),
            provider_is_friend,
            native_assist.as_ref(),
            is_replay,
            is_retro,
            six_star_tags.as_deref(),
            None,
            auto_deploy,
        );
    QuestBattleContinue { data: String, battle_data: Option<serde_json::Value> } [Ordinary] =>
        quest_battle_finish(Some(&data), None, battle_data.as_ref(), false, true);
    QuestBattleFinish {
        data: Option<String>,
        battle_data: Option<serde_json::Value>,
        lone_trail_entry: bool,
    } [Ordinary] =>
        quest_battle_finish(data.as_deref(), None, battle_data.as_ref(), lone_trail_entry, false);
    CharBuildAddonBattleStart { char_id: String, stage_id: String, squad: serde_json::Value } [Ordinary] =>
        char_build_addon_battle_start(&char_id, &stage_id, &squad);
    CharBuildAddonBattleFinish { data: Option<String> } [Ordinary] =>
        char_build_addon_battle_finish(data.as_deref());
}

player_operation! {
    QuestGetBattleReplay { stage_id: String }
    [Skip] |worker, uid, _now| worker.quest_get_battle_replay(uid, &stage_id)
}

player_operation! { |uid, now|
    QuestSaveBattleReplay { battle_id: String, battle_replay: String } [Ordinary] =>
        quest_save_battle_replay(&battle_id, &battle_replay);
    TrainingGroundBattleStart { stage_id: Option<String> } [Ordinary] =>
        training_ground_battle_start(stage_id.as_deref());
    TrainingGroundBattleFinish { data: Option<String>, is_cheat: Option<String> } [Ordinary] =>
        training_ground_battle_finish(data.as_deref(), is_cheat.as_deref());
}
