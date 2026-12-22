use crate::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::prelude::*;
use dtnext_state::WalletCurrency;

const REGEN_FIELD: &str = "PlayerApRegenSpeed";
const AP: &[&str] = &["status", "ap"];
const MAX: &[&str] = &["status", "maxAp"];
const AT: &[&str] = &["status", "lastApAddTime"];
const PERIOD: &[&str] = &["apClock", "periodSeconds"];

#[derive(Clone, Copy)]
struct PackagePeriod(Option<i64>);

fn seconds_from_minutes(minutes: i64) -> Option<i64> {
    minutes.checked_mul(60).filter(|&seconds| seconds > 0)
}

fn configured_period(package: &Package) -> Option<i64> {
    package.cached_projection(|| PackagePeriod(
        package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|row| row.i64(REGEN_FIELD))
            .and_then(seconds_from_minutes),
    )).0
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
        let Some(period) = self.period.filter(|_| self.regenerating()) else { return self };
        let ticks = now.saturating_sub(self.at).max(0).div_euclid(period);
        let balance = self.balance.saturating_add(ticks).min(self.cap);
        let elapsed = balance.saturating_sub(self.balance).saturating_mul(period);
        Self { balance, at: self.at.saturating_add(elapsed), ..self }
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
        Self { at, period: Some(next), ..previous }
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
        let time_changed = self.content_period.is_some() && clock.at != self.raw.at;
        let period_changed = self.content_period.filter(|&seconds| Some(seconds) != self.raw.period);
        if !balance_changed && !time_changed && period_changed.is_none() {
            return Ok(());
        }
        state.try_update(|candidate| {
            if balance_changed {
                candidate.wallet_set(WalletCurrency::Ap, clock.balance)?;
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

pub fn refresh_ap_clock(state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
    let mut reading = Reading::read(state, package, now);
    if reading.content_period.is_none() { return Ok(()) }
    let clock = &mut reading.effective;
    if clock.at <= 0 && clock.cap > 0 && now > 0 {
        clock.at = now;
    } else if reading.raw.period == clock.period {
        // 周期未切换时客户端自行计算自然恢复。
        return Ok(());
    }
    reading.write(state)
}

pub fn debit_ap(
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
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
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
) -> RuleResult {
    let mut reading = Reading::read(state, package, now);
    let clock = &mut reading.effective;
    clock.balance = clock.balance.checked_add(amount).or_bad_request("理智返还溢出")?;
    if clock.at <= 0 {
        clock.at = now;
    }
    reading.write(state)
}

pub fn grant_ap(
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
) -> RuleResult<i64> {
    let mut reading = Reading::read(state, package, now);
    let clock = &mut reading.effective;
    clock.balance = clock.balance.checked_add(amount).or_bad_request("理智数量溢出")?;
    clock.at = now.max(clock.at);
    reading.write(state)?;
    Ok(reading.effective.balance)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(balance: i64, at: i64, period: i64) -> Clock {
        Clock { balance, cap: 20, at, period: Some(period) }
    }

    #[test]
    fn rate_cutover_settles_old_ticks_then_scales_partial_progress() {
        let old = clock(4, 1000, 360);
        let fast = old.convert(1540, 120);
        assert_eq!(fast, clock(5, 1480, 120));
        assert_eq!(fast.settle(1599).balance, 5);
        assert_eq!(fast.settle(1600).balance, 6);
        let slow = fast.convert(1660, 360);
        assert_eq!(slow, clock(6, 1480, 360));
        assert_eq!(slow.settle(1840).balance, 7);
    }

    #[test]
    fn untracked_import_cannot_backfill_at_a_new_rate() {
        assert_eq!(Clock { period: None, ..clock(4, 1000, 360) }.convert(1540, 120), clock(4, 1540, 120));
        assert_eq!(Clock { period: None, ..clock(4, 1800, 360) }.convert(1540, 120), clock(4, 1800, 120));
        assert_eq!(clock(4, 0, 360).convert(1540, 120), clock(4, 1540, 120));
    }

    #[test]
    fn cutover_does_not_bank_time_at_or_above_cap() {
        assert_eq!(clock(19, 1000, 360).convert(3000, 120), clock(20, 3000, 120));
        assert_eq!(clock(25, 1000, 360).convert(3000, 120), clock(25, 3000, 120));
        assert_eq!(seconds_from_minutes(6), Some(360));
        assert_eq!(seconds_from_minutes(0), None);
        assert_eq!(seconds_from_minutes(i64::MAX), None);
    }

    struct PackageFixture(std::path::PathBuf);

    impl PackageFixture {
        fn new(minutes: i32) -> (Self, Package) {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let root = std::env::temp_dir().join(format!(
                "dtnext-ap-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            std::fs::create_dir(&root).expect("create isolated temporary package");
            let fixture = Self(root);
            std::fs::write(fixture.0.join("manifest.json"),
                br#"{"tables":[{"name":"gamedata_const","file":"gamedata_const.fbo"}]}"#)
                .expect("write fixture manifest");
            let schema = serde_json::json!({"version": 1, "classes": {
                (GAME_DATA_CLASS): [{"name": REGEN_FIELD, "ty": "int", "slot": 4}],
            }});
            std::fs::write(fixture.0.join("schema.json"), serde_json::to_vec(&schema).unwrap())
                .expect("write fixture schema");
            // Root table at 12, vtable at 4, one int field four bytes into the table.
            let mut buf = vec![12, 0, 0, 0, 6, 0, 8, 0, 4, 0, 0, 0, 8, 0, 0, 0];
            buf.extend_from_slice(&minutes.to_le_bytes());
            std::fs::write(fixture.0.join("gamedata_const.fbo"), buf).expect("write fixture FBO");
            let package = Package::open_tables(&fixture.0, &[GAME_DATA_TABLE]).expect("open fixture");
            (fixture, package)
        }
    }

    impl Drop for PackageFixture {
        fn drop(&mut self) {
            for name in ["manifest.json", "schema.json", "gamedata_const.fbo"] {
                let _ = std::fs::remove_file(self.0.join(name));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    fn player() -> PlayerState {
        PlayerState::from_save_str(r#"{"status":{"ap":4,"maxAp":20,"lastApAddTime":1000}}"#)
            .expect("synthetic player")
    }

    #[test]
    fn package_rate_is_shared_across_preview_debit_refund_reload_and_switch_back() {
        let (_old, legacy) = PackageFixture::new(6);
        let (_new, fast) = PackageFixture::new(2);
        assert_eq!(configured_period(&legacy), Some(360));
        assert_eq!(configured_period(&fast), Some(120));
        let mut state = player();
        refresh_ap_clock(&mut state, Some(&legacy), 1000).unwrap();
        let initial = state.storage_bytes();
        assert_eq!(current_ap(&mut state, Some(&fast), 1540), 5);
        assert!(!debit_ap(&mut state, Some(&fast), 1540, 6).unwrap());
        assert_eq!(state.storage_bytes(), initial);
        refresh_ap_clock(&mut state, Some(&fast), 1540).unwrap();
        assert_eq!(state.get_i64(AT), Some(1480));
        assert_eq!(ext_get_i64(&mut state, PERIOD), Some(120));
        let mut state = PlayerState::from_save_json(&state.storage_bytes()).unwrap();
        assert_eq!(current_ap(&mut state, None, 1600), 5);
        assert_eq!(current_ap(&mut state, Some(&fast), 1600), 6);
        assert!(debit_ap(&mut state, Some(&fast), 1600, 2).unwrap());
        refund_ap(&mut state, Some(&fast), 1600, 1).unwrap();
        assert_eq!(current_ap(&mut state, Some(&fast), 1600), 5);
        refresh_ap_clock(&mut state, Some(&legacy), 1660).unwrap();
        assert_eq!(state.get_i64(AT), Some(1480));
        assert_eq!(ext_get_i64(&mut state, PERIOD), Some(360));
        assert_eq!(current_ap(&mut state, Some(&legacy), 1839), 5);
        assert_eq!(current_ap(&mut state, Some(&legacy), 1840), 6);
    }

    #[test]
    fn imported_state_starts_at_cutover_and_rewards_can_exceed_cap_without_banking_time() {
        let (_hold, fast) = PackageFixture::new(2);
        let mut state = player();
        assert_eq!(current_ap(&mut state, Some(&fast), 1540), 4);
        refresh_ap_clock(&mut state, Some(&fast), 1540).unwrap();
        assert_eq!(state.get_i64(AT), Some(1540));
        assert_eq!(current_ap(&mut state, Some(&fast), 1660), 5);
        assert_eq!(grant_ap(&mut state, Some(&fast), 1660, 20).unwrap(), 25);
        refund_ap(&mut state, Some(&fast), 1720, 1).unwrap();
        assert_eq!(current_ap(&mut state, Some(&fast), 1780), 26);
        assert!(debit_ap(&mut state, Some(&fast), 1780, 7).unwrap());
        assert_eq!(current_ap(&mut state, Some(&fast), 1899), 19);
        assert_eq!(current_ap(&mut state, Some(&fast), 1900), 20);
        let before = state.storage_bytes();
        assert!(refund_ap(&mut state, Some(&fast), 1900, i64::MAX).is_err());
        assert_eq!(state.storage_bytes(), before);
    }

    #[test]
    fn diagnostic_distinguishes_content_invalid_and_no_package() {
        let (_valid, fast) = PackageFixture::new(2);
        let (_unavailable, unavailable) = PackageFixture::new(0);
        let rules = [
            (Some(&fast), "content", Some(120)),
            (Some(&unavailable), "unavailable", None),
            (None, "missing", None),
        ];
        for (package, source, seconds) in rules {
            let summary = ap_regeneration_summary(package);
            assert_eq!(summary["secondsPerPoint"].as_i64(), seconds);
            assert_eq!(summary["source"], source);
            assert_eq!(summary["scope"], "unrecordedPlayerDefault");
            assert!(summary["playerSecondsPerPoint"].is_null());
        }
        let mut state = player();
        refresh_ap_clock(&mut state, Some(&fast), 1000).unwrap();
        let before = state.storage_bytes();
        for package in [Some(&unavailable), None] {
            refresh_ap_clock(&mut state, package, 1540).unwrap();
            assert_eq!(current_ap(&mut state, package, 1540), 4);
            assert_eq!(state.storage_bytes(), before);
        }
        assert_eq!(grant_ap(&mut state, Some(&unavailable), 1540, 3).unwrap(), 7);
        assert_eq!(state.get_i64(AT), Some(1000));
        assert_eq!(ext_get_i64(&mut state, PERIOD), Some(120));
    }

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from the CN 2.8.01 release"]
    fn official_resource_rate_reads_as_six_minutes() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE")
            .expect("set DTNEXT_REGRESSION_PACKAGE to the CN 2.8.01 resource package");
        let package = Package::open_tables(path, &[GAME_DATA_TABLE]).expect("open gamedata_const FBO");
        assert_eq!(configured_period(&package), Some(360));
        let summary = ap_regeneration_summary(Some(&package));
        assert_eq!(summary["source"], "content");
        assert_eq!(summary["secondsPerPoint"], 360);
    }
}
