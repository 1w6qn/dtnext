pub enum ArkOdcCommand {
    BattleStart {
        group_id: String,
        topic_id: String,
        stage_id: String,
    },
    BattleFinish {
        data: String,
        battle_data: serde_json::Value,
        operation_id: String,
        actor_id: String,
    },
    SavePosition {
        group_id: String,
        topic_id: String,
        x: f64,
        y: f64,
        z: f64,
    },
    TriggerInteraction {
        group_id: String,
        topic_id: String,
        operation_id: String,
        actor_id: String,
        avg_id: Option<String>,
        award_id: Option<String>,
    },
    Restart {
        group_id: String,
        topic_id: String,
    },
}

player_operation! {
    impl ArkOdcCommand [Ordinary]
    |worker, uid, now, command| worker.arkodc_command(uid, now, command)
}
