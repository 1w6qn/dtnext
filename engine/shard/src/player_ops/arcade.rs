pub enum ArcadeCommand {
    Start {
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: Option<String>,
    },
    Finish {
        activity_id: String,
        data: String,
        battle_data: serde_json::Value,
    },
    Claim {
        activity_id: String,
        milestone_id: Option<String>,
    },
}

player_operation! {
    impl ArcadeCommand [Ordinary]
    |worker, uid, now, command| worker.arcade_command(uid, now, command)
}
