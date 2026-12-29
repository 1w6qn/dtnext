//! Evaluate the same package definitions against account state and derived snapshots.

pub(super) mod conditions;
mod crisis;
pub(super) mod progress;
mod roguelike;
pub(super) mod snapshot;
mod stages;

// 这类勋章需记录 0/1 进度，Derived::Flag 仅更新达成时间。
fn binary_progress(done: bool) -> super::Derived {
    super::Derived::Progress {
        progress: i64::from(done),
        target: 1,
    }
}
