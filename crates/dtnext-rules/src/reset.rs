//! 基建重置/事件边界（04:00 与 16:00，UTC+8）。
//!
//! 客户端用 event.building 调度下一次 /building/sync；参考实现见
//! DoctorateTs app/game/modules/building/logic/accrue.ts:442（_nextDailyBoundary）。

/// 游戏重置边界时区：UTC+8（客户端 04:00 / 16:00 基建重置）。
pub const GAME_RESET_UTC_OFFSET_SECONDS: i64 = 8 * 3600;

/// 最近的 04:00 / 16:00（UTC+8）基建重置边界，含边界本身。
///
/// 与 `next_daily_boundary` 互为反向：便于按「已过去的重置点」结算信赖气泡等被动产出。
pub fn latest_daily_boundary(ts: i64) -> i64 {
    let local = ts.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS);
    let day = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let target_local = if secs >= 16 * 3600 {
        day * 86_400 + 16 * 3600
    } else if secs >= 4 * 3600 {
        day * 86_400 + 4 * 3600
    } else {
        (day - 1) * 86_400 + 16 * 3600
    };
    target_local.saturating_sub(GAME_RESET_UTC_OFFSET_SECONDS)
}

/// 最近的 04:00（UTC+8）游戏日边界，含边界本身。
///
/// 04:00 刷新进驻信赖；16:00 只刷新副手/活动室信赖。
pub fn latest_game_day_start(ts: i64) -> i64 {
    let local = ts.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS);
    let day = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let target_local = if secs >= 4 * 3600 {
        day * 86_400 + 4 * 3600
    } else {
        (day - 1) * 86_400 + 4 * 3600
    };
    target_local.saturating_sub(GAME_RESET_UTC_OFFSET_SECONDS)
}

/// 下一个 04:00 / 16:00（UTC+8）基建重置边界。
///
/// ts 恰在边界上时返回该边界本身（与参考实现 ms <= t4 取 t4、ms <= t16 取 t16 一致）。
pub fn next_daily_boundary(ts: i64) -> i64 {
    let local = ts.saturating_add(GAME_RESET_UTC_OFFSET_SECONDS);
    let day = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let four = 4 * 3600;
    let sixteen = 16 * 3600;
    let target_local = if secs <= four {
        day * 86_400 + four
    } else if secs <= sixteen {
        day * 86_400 + sixteen
    } else {
        (day + 1) * 86_400 + four
    };
    target_local.saturating_sub(GAME_RESET_UTC_OFFSET_SECONDS)
}
