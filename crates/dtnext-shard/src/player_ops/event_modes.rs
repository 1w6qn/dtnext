pub mod arcade {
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
}

pub mod arkodc {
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
}

pub mod football {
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
}

pub mod interlock {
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
}

pub mod team_quest {
    pub enum TeamQuestCommand {
        Refresh,
        Confirm {
            mission_ids: Vec<String>,
        },
        Claim {
            milestone_id: Option<String>,
        },
        Join {
            team_id: String,
        },
        Leave {
            operate: i64,
        },
        RefreshInvites,
        SendInvite {
            to_uid: String,
            is_friend: bool,
        },
        ProcessInvite {
            from_uid: String,
            from_idx: i64,
            operate: i64,
            can_accept: bool,
        },
        SwitchInvite {
            operate: i64,
        },
    }

    player_operation! {
        TeamQuest { activity_id: String, command: TeamQuestCommand }
        [Ordinary] |worker, uid, now| worker.team_quest_command(uid, now, &activity_id, command)
    }
}
