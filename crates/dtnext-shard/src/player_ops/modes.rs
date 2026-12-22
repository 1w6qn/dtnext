pub mod boss_rush {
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
}

pub mod halfidle {
    player_operation! {
        Halfidle { activity_id: String, command: dtnext_rules::halfidle::Action }
        [Ordinary] |worker, uid, now| worker.halfidle_command(uid, now, &activity_id, command)
    }
}

pub mod sandbox {
    player_operation! { |uid, now|
        SandboxV2 { action: dtnext_rules::sandbox_v2::Action, args: serde_json::Value } [Ordinary] =>
            sandbox_v2_command(action, &args);
        SandboxV3 { action: dtnext_rules::sandbox_v3::Action, args: serde_json::Value } [Ordinary] =>
            sandbox_v3_command(action, &args);
    }
}
