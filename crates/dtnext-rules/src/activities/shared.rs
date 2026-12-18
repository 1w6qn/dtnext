//! 各活动共用的内容表、时间窗、关卡进度与奖励能力。

pub(crate) mod battle;
pub(crate) mod medals;
pub(crate) mod rewards;
pub(crate) mod stages;
pub(crate) mod currency;
pub(super) mod milestone;
pub(crate) mod sidestory;
pub(crate) use dtnext_rules_core::activity::tables;
pub mod template_trap;
pub(super) use dtnext_rules_core::activity::window;
