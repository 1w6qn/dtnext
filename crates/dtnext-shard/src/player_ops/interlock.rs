pub enum InterlockCommand {
    Claim {
        milestone_id: Option<String>,
    },
    RefreshSquad {
        stage_id: String,
    },
    SetSquad {
        stage_id: String,
        squad: serde_json::Value,
    },
    SetDefend {
        stage_id: String,
        is_defend: bool,
    },
    Start {
        stage_id: String,
        use_special: bool,
        practice: bool,
        replay: bool,
        final_trial: bool,
    },
    Finish {
        data: String,
        battle_data: Option<serde_json::Value>,
        final_trial: bool,
    },
}

player_operation! {
    Interlock { activity_id: String, command: InterlockCommand }
    [Ordinary] |worker, uid, now| worker.interlock_command(uid, now, &activity_id, command)
}
