pub enum BossRushCommand {
    Start {
        stage_id: String,
        team_id: String,
        own_slots: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
    },
    SelectRelic {
        relic_id: String,
    },
    UpgradeRelic {
        relic_id: String,
    },
    ClaimMilestone {
        milestone_id: Option<String>,
    },
}

player_operation! {
    BossRush { activity_id: String, command: BossRushCommand }
    [Ordinary] |worker, uid, now| worker.boss_rush_command(uid, now, &activity_id, command)
}
