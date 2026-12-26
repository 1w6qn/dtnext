//! Side Story 按原始活动 ID 命名，首开与复刻共用对应处理器。

mod act12side;
mod act20side;
mod act24side;
mod act38side;
mod act45side;
mod act54side;

pub use act24side::Act24Side;
pub use dtnext_rules::act12side::Action as Act12SideCommand;
pub use dtnext_rules::act20side::Act20SideCommand;

pub enum Act24SideCommand {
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

player_operation! {
    Act20SideExhibitionProfile { activity_id: String }
    [Skip] |worker, uid, now| worker.act20side_exhibition_profile(uid, &activity_id, now)
}
