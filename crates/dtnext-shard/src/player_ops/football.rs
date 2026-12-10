pub enum FootballCommand {
    Start {
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: Option<String>,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
    ClaimMilestone {
        milestone_id: Option<String>,
    },
}

player_operation! {
    Football { activity_id: String, command: FootballCommand }
    [Ordinary] |worker, uid, now| worker.football_command(uid, now, &activity_id, command)
}
