//! syncData 的周期性刷新门控（切片 173）。
//!
//! `refresh_missions` + `refresh_medals` 的稳态成本是「逐条回算」：1679 枚勋章全部按存档
//! 回算一遍约 12ms，而 syncData 每次请求都要跑到它们（客户端每 15~30s 一次同步）。但这两步
//! 在「没有状态变化、也没有跨过时间边界」时是纯幂等的：不写存档、不产生 delta。
//!
//! 因此这里加一层门控：把上一次完整刷新后的**状态版本号**、刷新时刻、游戏日记在 `dnExt`，
//! 下一次 syncData 若版本号与日记都对得上、且距上次刷新不超过 [`GATE_TTL_SECS`]，就整段跳过。
//!
//! 正确性依赖两点：
//! 1. `PlayerState::version()` 在任何真实写入（战斗结算、领取、基建 tick、`dnExt` marker）
//!    时都会 +1（见 `dtnext-state` 的 `mark_dirty`），所以「有变化」一定不会跳过；
//! 2. TTL 只影响**纯时间窗**语义（例：`xxxBeforeTime` 截止、周期性任务刷新）：最多晚
//!    [`GATE_TTL_SECS`] 秒生效，换来重复同步 12ms → ~0ms。
//!
//! 进程重启后 `version()` 从 0 重新开始，必然与存档里的门控版本号不一致 ⇒ 至少完整刷新一次。
//! 账号同步的 WAL 保存已提交的分区，恢复时直接应用结果。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use crate::ext::{ext_get, ext_set};
use crate::medal_progress::{refresh_medals, MedalRefresh};
use crate::mission::refresh_missions;
use crate::RuleError;

/// 门控记录所在的 `dnExt` 路径。
const GATE_PATH: &[&str] = &["sync", "refreshGate"];

/// 两次完整刷新之间的最短间隔（秒）：时间窗类勋章/任务最多晚这么久生效。
const GATE_TTL_SECS: i64 = 60;

/// 游戏日序号（官服 04:00 换日）：跨日后门控失效，让每日重置类逻辑先跑。
fn gate_day(now: i64) -> i64 {
    (now + 4 * 3600).div_euclid(86_400)
}

/// 一轮 syncData 刷新的结果。
#[derive(Debug, Clone, Default)]
pub struct SyncRefresh {
    /// 勋章刷新结果（跳过时是默认值，`finished_ids` 为空）。
    pub medals: MedalRefresh,
    /// 本轮是否命中门控、整段跳过。
    pub skipped: bool,
}

/// syncData 的刷新入口：命中门控直接返回，否则做一次完整回算并更新门控。
pub fn refresh_sync(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<SyncRefresh, RuleError> {
    crate::progression::favor::reconcile_import(state, pkg)?;
    crate::char_rotation::initialize_preset(state, pkg)?;
    crate::checkin::refresh_daily(state, pkg, now)?;
    crate::open_server::refresh_daily(state, pkg, now)?;
    crate::open_server::v3::refresh_daily(state, pkg, now)?;
    crate::campaign::refresh(state, pkg, now)?;
    if gate_allows_skip(state, now) {
        return Ok(SyncRefresh {
            medals: MedalRefresh::default(),
            skipped: true,
        });
    }
    // 刷新本身可能在末尾（`clear_pending_finished`、首次写 fts）改状态。
    crate::rlv2::blackstream::progress::sync(state, pkg, now)?;
    crate::rlv2::jiyuan::progress::sync(state, pkg, now)?;
    crate::rlv2::sarkaz::progress::sync(state, pkg, now)?;
    crate::rlv2::sami::progress::sync(state, pkg, now)?;
    refresh_missions(state, pkg, now)?;
    crate::equipment_mission::seed_owned_missions(state, pkg)?;
    let medals = refresh_medals(state, pkg, now)?;
    // 记下「刷新后的版本号」：紧接着的写门控会让版本 +1，下次判定用 `stored.v + 1`。
    let version = state.version() as i64;
    ext_set(
        state,
        GATE_PATH,
        json!({ "v": version, "ts": now, "day": gate_day(now) }),
    )?;
    Ok(SyncRefresh {
        medals,
        skipped: false,
    })
}

/// 命中门控的条件：版本号吻合（门控写入自身 +1）、同一游戏日、TTL 内、时钟没有倒流。
fn gate_allows_skip(state: &mut PlayerState, now: i64) -> bool {
    let Some(gate) = ext_get(state, GATE_PATH) else {
        return false;
    };
    let stored_version = gate
        .get("v")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    let ts = gate
        .get("ts")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let day = gate
        .get("day")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(i64::MIN);
    state.version() as i64 == stored_version.saturating_add(1)
        && day == gate_day(now)
        && now >= ts
        && now - ts <= GATE_TTL_SECS
}
