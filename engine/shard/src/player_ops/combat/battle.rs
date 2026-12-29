mod worker {
    use crate::*;

    impl ShardWorker {
        pub(super) fn quest_assist_plan(
            &mut self, uid: &str, now: i64, squad: Option<&str>, ask: bool,
        ) -> ShardResult<dtnext_rules::social::QuestAssistPlan> {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            Ok(dtnext_rules::social::quest_assist_plan(&mut player.player, player.package.as_deref(), now, ask, squad)?)
        }
    }
}

pub struct NativeQuestAssist {
    pub request_key: String,
    pub stale: bool,
    pub build: Option<dtnext_rules::battle::journey::BorrowedOperator>,
}

player_operation! {
    QuestAssistPlan { squad_id: Option<String>, ask: bool }
    [Skip -> dtnext_rules::social::QuestAssistPlan] |worker, uid, now|
        worker.quest_assist_plan(uid, now, squad_id.as_deref(), ask)
}

player_operation! {
    FinishQuestAssist {
        profession: String, expected: dtnext_rules::social::QuestAssistPlan,
        profiles: Vec<serde_json::Value>, local: Vec<serde_json::Value>,
    }
    [Skip -> Option<crate::ShardReply>] |worker, uid, now| {
        worker.request(uid, now, crate::persist::OP_SOCIAL_COMMIT).commit_action(|player, pkg| {
            let Some((allow, normal, stars)) = expected.finish(&mut player.player, pkg, now, &profession, profiles, local)?
                else { return Ok(None) };
            Ok(Some(crate::ShardReply::plain(dtnext_contract::response::social_quest_get_assist_list_body(
                allow.to_string().as_bytes(), &serde_json::to_vec(&normal)?, &serde_json::to_vec(&stars)?,
            ))))
        })
    }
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
        quest_battle_start(crate::combat::quest::StartEntry {
            stage: stage_id.as_deref().unwrap_or(""),
            start_ts,
            squad: &squad,
            options: dtnext_rules::BattleStartOptions {
                use_practice_ticket,
                assist_friend: assist_friend.as_deref(),
                is_replay,
                is_retro,
            },
            provider_uid: provider_uid.as_deref(),
            provider_is_friend,
            native_assist: native_assist.as_ref(),
            six_star_tags: six_star_tags.as_deref(),
            act24_id: None,
            auto_deploy,
        });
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
