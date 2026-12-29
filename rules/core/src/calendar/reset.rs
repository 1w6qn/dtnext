use dtnext_state::PlayerState;

const IMPORT_DAY: &[&str] = &["saveRepair", "importDay"];

// 首次普通请求会更新 lastRefreshTs，各分区的首次换日仍以导入时的游戏日为准。
pub fn record_import_day(state: &mut PlayerState, day: i64) -> crate::RuleResult {
    crate::ext::ext_set_i64(state, IMPORT_DAY, day)?;
    Ok(())
}

pub fn imported_day(state: &mut PlayerState) -> Option<i64> {
    crate::ext::ext_get_i64(state, IMPORT_DAY)
}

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

/// 月卡、周常理智药和日常代理卡的存档到期时间为下下周一 03:59:59。
pub fn following_game_week_end(ts: i64) -> i64 {
    game_day_start_from_key(game_week_start_day(ts) + 14).saturating_sub(1)
}

pub fn weekday_from_game_day(day: i64) -> i64 {
    (day + EPOCH_WEEKDAY_OFFSET).rem_euclid(7) + 1
}

pub fn game_day_start_from_key(day: i64) -> i64 {
    day.saturating_mul(86_400).saturating_sub(GAME_DAY_OFFSET)
}

pub fn latest_game_day_start(ts: i64) -> i64 {
    game_day_start_from_key(game_day_key(ts))
}

const HALF_DAY: i64 = 12 * 3600;

/// 04:00 刷新进驻信赖，副手和活动室信赖还在 16:00 刷新。
pub fn latest_daily_boundary(ts: i64) -> i64 {
    let dawn = latest_game_day_start(ts);
    let afternoon = dawn.saturating_add(HALF_DAY);
    if ts >= afternoon { afternoon } else { dawn }
}

/// 本次已结算到 ts，下一事件必须晚于本次结算。
pub fn next_daily_boundary(ts: i64) -> i64 {
    latest_daily_boundary(ts).saturating_add(HALF_DAY)
}
