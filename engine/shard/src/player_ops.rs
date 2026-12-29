#[macro_use]
mod binding;

pub mod activity;
pub mod building;
pub mod mail;
pub mod side_story;
pub mod web_portal;
pub use activity::{arcade, halfidle};
pub use web_portal::rhodes_channel;

mod account {
    pub mod operators;
    pub mod profile;
    pub mod social;
    pub mod sync;
}
pub use account::*;

mod combat {
    pub mod battle;
    pub mod campaign;
    pub mod mainline;
}
pub use combat::*;

mod economy {
    pub mod gacha;
    pub mod inventory;
    pub mod pay;
    pub mod recruit;
    pub mod shop;
}
pub use economy::*;

mod modes {
    pub mod boss_rush;
    pub mod crisis;
    pub mod rlv2;
    pub mod rune;
    pub mod sandbox;
    pub mod tower;
}
pub use modes::*;

mod multiplayer {
    pub mod arkhub;
    pub mod autochess;
    pub mod enemy_duel;
    pub mod football;
    pub mod interlock;
    pub mod multiplay;
    pub mod team_quest;
    pub mod vec_break;
}
pub use multiplayer::*;

mod progression {
    pub mod collection;
    pub mod gallery;
    pub mod mission;
}
pub use progression::*;
