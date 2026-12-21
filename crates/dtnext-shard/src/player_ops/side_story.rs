//! Side Story 按原始活动 ID 命名，首开与复刻共用对应处理器。

mod act12side;
mod act13side;
mod act17side;
mod act20side;
mod act21side;
mod act24side;
mod act25side;
mod act27side;
mod act29side;
mod act35side;
mod act36side;
mod act38side;
mod act42side;
mod act44side;
mod act45side;
mod act46side;
mod act54side;
pub(crate) mod act55side;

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

mod commands;
pub use commands::*;

player_operation! {
    Act20SideExhibitionProfile { activity_id: String }
    [Skip] |worker, uid, now| worker.act20side_exhibition_profile(uid, &activity_id, now)
}
