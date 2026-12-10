pub use dtnext_rules::act12d6::Command as Act12D6Command;

pub enum ActivityMissionClaim {
    Single(String),
    List(Vec<String>),
    Group(String),
}

pub enum Act5D1Action {
    GetInfo {
        activity_id: String,
        keys: Vec<String>,
    },
    GetGoodsList {
        activity_id: String,
    },
    BuyRune {
        activity_id: String,
        stage_id: String,
        rune_id: String,
    },
    BuyGoods {
        activity_id: String,
        good_id: String,
        count: i64,
    },
}

pub enum MainlineBpClaim {
    Milestone(String),
    All(i64),
    Infinite(i64),
}

pub enum Act3D0Command {
    SelectFaction { faction: String },
    ClaimMilestone { reward_id: String },
    Draw { pool_id: String, count: i64 },
}

pub enum StoryCollectionLegacyCommand {
    ClaimReward { reward_id: String },
    UnlockStory { reward_id: String },
    FinishStory { story_id: String },
}

pub enum Act42D0Command {
    Start {
        stage_id: String,
        challenge: bool,
        buffs: Vec<String>,
        squad: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        challenge: bool,
        data: String,
        battle_data: serde_json::Value,
    },
    Claim {
        milestones: Vec<String>,
    },
}

pub enum ActDpCommand {
    Start {
        stage_id: String,
        squad: serde_json::Value,
        assist_friend: serde_json::Value,
    },
    Finish {
        data: String,
        battle_data: serde_json::Value,
        one_click_activation: serde_json::Value,
        trap_status: serde_json::Value,
    },
}
