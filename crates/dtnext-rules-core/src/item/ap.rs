use crate::character::GAME_DATA_TABLE;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::prelude::*;
use dtnext_state::WalletCurrency;

const REGEN_FIELD: &str = "PlayerApRegenSpeed";
const AP: &[&str] = &["status", "ap"];
const MAX: &[&str] = &["status", "maxAp"];
const AT: &[&str] = &["status", "lastApAddTime"];
const PERIOD: &[&str] = &["apClock", "periodSeconds"];
const EDITED_CAP: &[&str] = &["apClock", "editedCap"];

pub fn record_edited_ap_cap(state: &mut PlayerState, cap: i64) -> RuleResult {
    ext_set_i64(state, EDITED_CAP, cap)?;
    Ok(())
}

// 版本已经在官服导入入口核对，快照中的 lastApAddTime 与当前周期配套。
pub fn record_imported_ap_period(state: &mut PlayerState, package: &Package) -> RuleResult {
    let period = configured_period(package).or_internal("官服快照缺少对应的理智恢复周期")?;
    ext_set_i64(state, PERIOD, period)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct PackagePeriod(Option<i64>);

fn seconds_from_minutes(minutes: i64) -> Option<i64> {
    minutes.checked_mul(60).filter(|&seconds| seconds > 0)
}

fn configured_period(package: &Package) -> Option<i64> {
    package
        .cached_projection(|| {
            PackagePeriod(
                package
                    .root(GAME_DATA_TABLE)
                    .and_then(|row| row.i64(REGEN_FIELD))
                    .and_then(seconds_from_minutes),
            )
        })
        .0
}

/// 展示当前包是否能提供恢复周期，不借用旧版本速率。
pub fn ap_regeneration_summary(package: Option<&Package>) -> serde_json::Value {
    let (source, seconds) = match package {
        Some(package) => match configured_period(package) {
            Some(seconds) => ("content", Some(seconds)),
            None => ("unavailable", None),
        },
        None => ("missing", None),
    };
    serde_json::json!({
        "source": source,
        "secondsPerPoint": seconds,
        "scope": "unrecordedPlayerDefault",
        "playerSecondsPerPoint": null,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Clock {
    balance: i64,
    cap: i64,
    at: i64,
    period: Option<i64>,
}

impl Clock {
    fn regenerating(self) -> bool {
        self.at > 0 && self.cap > 0 && self.balance < self.cap
    }

    fn settle(self, now: i64) -> Self {
        let Some(period) = self.period.filter(|_| self.regenerating()) else {
            return self;
        };
        let ticks = now.saturating_sub(self.at).max(0).div_euclid(period);
        let balance = self.balance.saturating_add(ticks).min(self.cap);
        let elapsed = balance.saturating_sub(self.balance).saturating_mul(period);
        Self {
            balance,
            at: self.at.saturating_add(elapsed),
            ..self
        }
    }

    fn convert(self, now: i64, next: i64) -> Self {
        if self.period == Some(next) {
            return self.settle(now);
        }
        let previous = self.settle(now);
        let at = if previous.at > now {
            // 时钟回拨不重复计算恢复时间。
            previous.at
        } else if let Some(period) = previous.period.filter(|_| previous.regenerating()) {
            // 只用实际记下的旧周期换算不足一点的进度。
            let elapsed = now.saturating_sub(previous.at).clamp(0, period - 1);
            let carried = (i128::from(elapsed) * i128::from(next) / i128::from(period)) as i64;
            now.saturating_sub(carried)
        } else {
            // 无历史周期不能用当前版本回填旧时间。
            now
        };
        Self {
            at,
            period: Some(next),
            ..previous
        }
    }
}

struct Reading {
    raw: Clock,
    effective: Clock,
    content_period: Option<i64>,
}

impl Reading {
    fn read(state: &mut PlayerState, package: Option<&Package>, now: i64) -> Self {
        let content_period = package.and_then(configured_period);
        let raw = Clock {
            balance: state.get_i64_or_zero(AP),
            cap: state.get_i64_or_zero(MAX),
            at: state.get_i64_or_zero(AT),
            period: ext_get_i64(state, PERIOD).filter(|&x| x > 0),
        };
        Self {
            raw,
            effective: content_period.map_or(raw, |period| raw.convert(now, period)),
            content_period,
        }
    }

    fn write(&self, state: &mut PlayerState) -> RuleResult {
        let clock = self.effective;
        let balance_changed = clock.balance != self.raw.balance;
        let cap_changed = clock.cap != self.raw.cap;
        let time_changed = self.content_period.is_some() && clock.at != self.raw.at;
        let period_changed = self
            .content_period
            .filter(|&seconds| Some(seconds) != self.raw.period);
        if !balance_changed && !cap_changed && !time_changed && period_changed.is_none() {
            return Ok(());
        }
        state.try_update(|candidate| {
            if balance_changed {
                candidate.wallet_set(WalletCurrency::Ap, clock.balance)?;
            }
            if cap_changed {
                candidate.set_i64(MAX, clock.cap)?;
            }
            if time_changed {
                candidate.set_i64(AT, clock.at)?;
            }
            if let Some(seconds) = period_changed {
                ext_set_i64(candidate, PERIOD, seconds)?;
            }
            Ok(())
        })
    }
}

pub fn current_ap(state: &mut PlayerState, package: Option<&Package>, now: i64) -> i64 {
    Reading::read(state, package, now).effective.balance
}

pub fn refresh_ap_clock(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> RuleResult {
    let mut reading = Reading::read(state, package, now);
    if reading.content_period.is_none() {
        return Ok(());
    }
    let clock = &mut reading.effective;
    let level = state.get_i64_or_zero(&["status", "level"]);
    let corrected = package.and_then(|package| {
        let levels = crate::gamedata::player_levels(package);
        let curve = levels.as_ref().as_ref()?;
        if clock.cap > 0 {
            let before_anniversary = curve.previous_max_ap(level) == Some(clock.cap)
                && package.activity_info("act4mainss").and_then(|row| row.i64("StartTime"))
                    .is_some_and(|start| (1..start).contains(&reading.raw.at));
            if (!before_anniversary && curve.level_up_ap(level) != Some(clock.cap))
                || ext_get_i64(state, EDITED_CAP) == Some(clock.cap)
            {
                return None;
            }
        }
        curve.max_ap(level)
    });
    if let Some(cap) = corrected {
        // 只纠正旧默认值。旧上限已经停表的时间不能按新上限重复结算。
        if clock.balance >= clock.cap {
            clock.at = now.max(clock.at);
        }
        clock.cap = cap;
    }
    if clock.at <= 0 && clock.cap > 0 && now > 0 {
        clock.at = now;
    } else if reading.raw.period == clock.period && reading.raw.cap == clock.cap {
        // 周期未切换时客户端自行计算自然恢复。
        return Ok(());
    }
    reading.write(state)
}

pub fn debit_ap(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    amount: i64,
) -> RuleResult<bool> {
    let mut reading = Reading::read(state, package, now);
    let clock = &mut reading.effective;
    if amount < 0 || clock.balance < amount {
        return Ok(false);
    }
    if amount > 0 {
        if clock.cap > 0 && clock.balance >= clock.cap {
            // 满理智期间不累计下一点的恢复进度。
            clock.at = now.max(clock.at);
        } else if clock.at <= 0 {
            clock.at = now;
        }
        clock.balance -= amount;
    }
    reading.write(state)?;
    Ok(true)
}

pub fn refund_ap(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    amount: i64,
) -> RuleResult {
    let mut reading = Reading::read(state, package, now);
    let clock = &mut reading.effective;
    clock.balance = clock
        .balance
        .checked_add(amount)
        .or_bad_request("理智返还溢出")?;
    if clock.at <= 0 {
        clock.at = now;
    }
    reading.write(state)
}

pub fn grant_ap(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    amount: i64,
) -> RuleResult<i64> {
    let mut reading = Reading::read(state, package, now);
    let clock = &mut reading.effective;
    clock.balance = clock
        .balance
        .checked_add(amount)
        .or_bad_request("理智数量溢出")?;
    clock.at = now.max(clock.at);
    reading.write(state)?;
    Ok(reading.effective.balance)
}
