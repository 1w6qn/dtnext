pub mod calendar {
    /// 公历 (年, 月, 日) ← 1970-01-01 起的天数（Howard Hinnant 算法）。
    pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let mut year = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        if month <= 2 {
            year += 1;
        }
        (year, month, (doy - (153 * mp + 2) / 5 + 1))
    }

    pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
        let year = year - if month <= 2 { 1 } else { 0 };
        let era = year.div_euclid(400);
        let yoe = year - era * 400;
        let mp = if month > 2 { month - 3 } else { month + 9 };
        let doy = (153 * mp + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

pub mod reset {
    pub const GAME_RESET_UTC_OFFSET_SECONDS: i64 = 8 * 3600;
    const GAME_DAY_OFFSET: i64 = GAME_RESET_UTC_OFFSET_SECONDS - 4 * 3600;

    /// 本地 04:00 起算的游戏日序号。
    pub fn game_day_key(ts: i64) -> i64 {
        ts.saturating_add(GAME_DAY_OFFSET).div_euclid(86_400)
    }

    // 1970-01-01 是周四，周一为每周第一个游戏日。
    const EPOCH_WEEKDAY_OFFSET: i64 = 3;

    pub fn game_week_key(ts: i64) -> i64 {
        (game_day_key(ts) + EPOCH_WEEKDAY_OFFSET).div_euclid(7)
    }

    pub fn game_week_start_day(ts: i64) -> i64 {
        game_week_key(ts) * 7 - EPOCH_WEEKDAY_OFFSET
    }

    pub fn weekday_from_game_day(day: i64) -> i64 {
        (day + EPOCH_WEEKDAY_OFFSET).rem_euclid(7) + 1
    }

    pub fn game_day_start_from_key(day: i64) -> i64 {
        day.saturating_mul(86_400).saturating_sub(GAME_DAY_OFFSET)
    }

    /// 含边界本身，基建每日在 UTC+8 的 04:00 和 16:00 重置。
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

    /// 04:00 刷新进驻信赖，16:00 只刷新副手和活动室信赖。
    pub fn latest_game_day_start(ts: i64) -> i64 {
        game_day_start_from_key(game_day_key(ts))
    }

    /// 恰在重置点时返回该点本身。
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
}
