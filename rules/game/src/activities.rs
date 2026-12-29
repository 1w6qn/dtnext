pub(super) mod attendance {
    pub mod activity_checkin;
    pub mod backflow;
    pub mod open_server;
}
pub(super) mod events;
pub(crate) mod missions;
pub(crate) mod shared {
    pub(super) mod content;
    pub(crate) mod battle;
    pub(crate) mod medals;
    pub(crate) mod stages;
    pub(crate) mod favor;
    pub(crate) mod currency;
    pub(crate) mod sidestory;
    pub(crate) use sidestory::battle::SingleEditionCurrency;
    pub(crate) use dtnext_rules_core::activity::tables;
    pub mod template_trap;
    pub(super) use dtnext_rules_core::activity::window;
    mod native_settlement;
    pub(crate) use native_settlement::{apply_native_settlement, require_native_settlement};
}
pub(super) mod side_story;
pub(super) mod standalone {
    pub mod april_fool;
    pub mod arcade;
    pub mod arkodc;
    pub mod default_activity;
    pub mod halfidle;
}

fn activity_seed(state: &mut dtnext_state::PlayerState, id: &str, salt: u64) -> u64 {
    activity_seed_from(state, id, crate::random::FNV_OFFSET ^ salt)
}

fn activity_seed_from(state: &mut dtnext_state::PlayerState, id: &str, initial: u64) -> u64 {
    let uid = state.uid().unwrap_or_default();
    crate::random::fnv1a_from(initial, &[uid.as_bytes(), id.as_bytes()])
}

fn sample_without_replacement<T>(
    mut pool: Vec<T>,
    count: usize,
    mut index: impl FnMut(usize) -> usize,
) -> impl Iterator<Item = T> {
    (0..count.min(pool.len())).map(move |_| pool.swap_remove(index(pool.len())))
}
