//! 生日绑定只保存原生月日；日期计算和生日邮件是独立流程。

use dtnext_state::PlayerState;
use serde_json::json;

use crate::RuleError;

pub(crate) fn valid_birthday(month: i64, day: i64) -> bool {
    // 原生日期选择器使用样本闰年，2 月 29 日是合法生日。
    let days = match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    (1..=days).contains(&day)
}

pub fn bind_birthday(state: &mut PlayerState, month: i64, day: i64) -> Result<bool, RuleError> {
    if !valid_birthday(month, day) {
        return Err(RuleError::bad_request("无效的生日日期"));
    }

    let old_month = state.get_i64(&["status", "birthday", "month"]);
    let old_day = state.get_i64(&["status", "birthday", "day"]);
    if let (Some(old_month), Some(old_day)) = (old_month, old_day) {
        if valid_birthday(old_month, old_day) {
            if (old_month, old_day) == (month, day) {
                return Ok(false);
            }
            return Err(RuleError::bad_request("生日已绑定，不可修改"));
        }
    }

    Ok(state.set_value(
        &["status", "birthday"],
        json!({ "month": month, "day": day }),
    )?)
}
