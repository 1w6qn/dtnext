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
