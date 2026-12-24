//! Side Story 按原始活动 ID 命名，首开与复刻共用对应处理器。

mod act12side;
mod act13side;
mod act17side;
mod act42side;
mod act54side;
pub(crate) mod act55side;
mod act20side;
mod act21side;
mod act36side;
mod act24side;
mod act35side;
mod act46side;
mod act25side;
mod act27side;
mod act29side;
mod act45side;
mod act38side;
mod act44side;

pub use act13side::Act13Side;
pub use act17side::Act17Side;
pub use act21side::Act21Side;
pub use act24side::Act24Side;
pub use act25side::Act25Side;
pub use act27side::Act27Side;
pub use act29side::Act29Side;
pub use act35side::Act35Side;
pub use act36side::Act36SideClaim;
pub use act42side::Act42Side;
pub use act44side::Act44Side;
pub use act45side::Act45Side;
pub use act54side::Act54Side;
pub use act55side::Act55SideSettleGame;

mod commands {
    pub use dtnext_rules::act12side::Action as Act12SideCommand;
    pub use dtnext_rules::act13side::Action as Act13SideAction;
    pub use dtnext_rules::act17side::{
        Action as Act17SideCommand, TechBranch as Act17SideTechBranch,
    };
    pub use dtnext_rules::act20side::{Act20SideCommand, Act20SideScope};
    pub use dtnext_rules::act21side::Command as Act21SideCommand;
    pub use dtnext_rules::act25side::Command as Act25SideCommand;
    pub use dtnext_rules::act27side::Action as Act27SideCommand;
    pub use dtnext_rules::act38side::PlateSlot as FireworkPlateSlot;
    pub use dtnext_rules::act45side::Action as Act45SideAction;

    pub enum Act24SideCommand {
        Eat {
            meal: String,
        },
        SetTool {
            tools: Vec<String>,
        },
        Alchemy {
            gacha_box: String,
            items: std::collections::BTreeMap<String, i32>,
        },
        GetHuntCollectRewards,
        BattleStart {
            stage_id: String,
            use_practice_ticket: bool,
            squad: serde_json::Value,
            assist_friend: Option<String>,
            provider_uid: Option<String>,
            provider_is_friend: bool,
            is_replay: bool,
        },
        BattleFinish {
            data: Option<String>,
            battle_data: Option<serde_json::Value>,
        },
    }

    pub enum Act35SideCommand {
        Create { challenge_id: String },
        ToBuy,
        RefreshShop,
        BuyCard { slot: i64 },
        BuySlot,
        ToProcess,
        Process { cards: Vec<String> },
        NextRound,
        Settle,
    }

    pub enum FireworkWorkshopCommand {
        ChangeAnimal(String),
        SaveSlots(Vec<FireworkPlateSlot>),
    }

    pub enum Act42SideCommand {
        GetDailyRewards,
        GetDailyTrustedItem,
        AcceptTask { task_id: String },
        ConfirmTask { task_id: String },
    }

    pub enum Act44SideCommand {
        StartGame,
        NextState { state: i64 },
        SelectChoice { index: i64 },
        UseInsight,
    }

    pub enum Act54SideCommand {
        Reading { spread_id: String },
        GetFinalReward,
    }

    pub enum Act46SideCommand {
        StartGame {
            activity_id: String,
            stage_id: String,
        },
        Move {
            activity_id: String,
            index: i32,
        },
        Mining {
            activity_id: String,
            index: i32,
        },
        EndRound {
            activity_id: String,
        },
        SettleGame {
            activity_id: String,
        },
    }

    pub enum Act29SideCommand {
        StartMajorInvest,
        Synthesise {
            fragments: Vec<String>,
            orche_id: Option<String>,
        },
        CommitMelody {
            melody_id: String,
            npc: String,
        },
    }
}
pub use commands::*;

player_operation! {
    Act20SideExhibitionProfile { activity_id: String }
    [Skip] |worker, uid, now| worker.act20side_exhibition_profile(uid, &activity_id, now)
}
