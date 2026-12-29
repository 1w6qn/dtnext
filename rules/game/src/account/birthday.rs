use dtnext_rules_core::prelude::*;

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

pub fn birthday_enabled(package: &Package) -> bool {
    dtnext_rules_core::gamedata::root(package)
        .and_then(|root| root.bool("IsBirthdayFuncEnabled")) == Some(true)
}

pub fn bind_birthday(
    state: &mut PlayerState, package: Option<&Package>, month: i64, day: i64,
) -> RuleResult<bool> {
    RuleError::reject_if(!valid_birthday(month, day), "无效的生日日期")?;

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

    // BirthdaySettingShowStageId selects the native prompt, not a
    // permission check for an explicit bind from the profile.
    RuleError::reject_if(!package.is_some_and(birthday_enabled), "当前内容包未启用生日设置")?;
    Ok(state.set_value(
        &["status", "birthday"],
        json!({ "month": month, "day": day }),
    )?)
}
