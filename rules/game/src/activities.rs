pub(super) mod attendance;
pub(super) mod events;
pub(crate) mod missions;
pub(crate) mod shared;
pub(super) mod side_story;
pub(super) mod standalone;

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
