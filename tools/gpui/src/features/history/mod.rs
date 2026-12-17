mod actions;
pub(crate) use actions::history_server;
mod slots;
mod state;
mod view;

pub(crate) use state::HistoryPage;
use state::{Activity, Category, Phase, beijing_time};
