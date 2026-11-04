//! 基建重置/事件边界（04:00 与 16:00，UTC+8）。
//!
//! 客户端用 event.building 调度下一次 /building/sync；参考实现见
//! DoctorateTs app/game/modules/building/logic/accrue.ts:442（_nextDailyBoundary）。

/// 游戏重置边界时区：UTC+8（客户端 04:00 / 16:00 基建重置）。
pub const GAME_RESET_UTC_OFFSET_SECONDS: i64 = 8 * 3600;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_rounds_to_next_0400_or_1600() {
        // 2023-11-14 22:13:20 UTC = 次日 06:13:20 UTC+8 → 当日 16:00（UTC+8）
        assert_eq!(next_daily_boundary(1_700_000_000), 1_700_035_200);
        // 恰好 16:00→ 取该边界
        assert_eq!(next_daily_boundary(1_700_035_200), 1_700_035_200);
        // 15:59:59 → 16:00
        assert_eq!(next_daily_boundary(1_700_035_199), 1_700_035_200);
    }
}
