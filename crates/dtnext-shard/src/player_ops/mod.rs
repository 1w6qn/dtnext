#[macro_use]
mod binding;

pub mod activity;
include!("event_modes.rs");
include!("lobbies.rs");
pub mod battle;
include!("modes.rs");
pub mod building;
pub mod campaign;
pub mod collection;
pub mod crisis;
pub mod gacha;
include!("account_services.rs");
pub mod inventory;
pub mod mainline;
pub mod mission;
pub mod operators;
pub mod pay;
pub mod profile;
pub mod recruit;
pub mod rlv2;
pub mod rune;
pub mod shop;
pub mod side_story;
pub mod social;
pub mod sync;
pub mod tower;
pub mod vec_break;
