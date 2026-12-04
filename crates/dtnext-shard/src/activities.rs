//! 分片层的活动适配。这里连接客户端请求、规则执行、玩家状态提交与响应；规则本身由 dtnext-rules 提供。

pub(crate) mod checkin;
mod default_activity;
mod events;
mod mission;
pub(crate) mod push;
mod refresh;
pub(crate) mod side_story;
