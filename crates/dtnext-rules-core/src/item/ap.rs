//! Server-owned natural sanity clock; the client-facing fields remain status.ap/lastApAddTime.

use crate::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::ext::{ext_get_i64, ext_set_i64, ONBOARDING_PHASE, ONBOARDING_STARTED};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::{PlayerState, WalletCurrency};

const REGEN_FIELD: &str = "PlayerApRegenSpeed";
// Compatibility clock from DTNext before the field was consumed.
const LEGACY_SECONDS: i64 = 360;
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

/// Default for an account without a recorded clock period. Existing accounts
/// can carry their own period across missing content, so do not infer a player rate here.
pub fn ap_regeneration_summary(package: Option<&Package>) -> serde_json::Value {
    let (source, seconds) = match package {
        Some(package) => match configured_period(package) {
            Some(seconds) => ("content", Some(seconds)),
            None => ("legacyFallback", Some(LEGACY_SECONDS)),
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
    period: i64,
}

impl Clock {
    fn settle(self, now: i64) -> Self {
        if self.cap <= 0 || self.balance >= self.cap || self.at <= 0 {
            return self;
        }
        let ticks = now.saturating_sub(self.at).max(0).div_euclid(self.period);
        let balance = self.balance.saturating_add(ticks).min(self.cap);
        let elapsed = balance.saturating_sub(self.balance).saturating_mul(self.period);
        Self { balance, at: self.at.saturating_add(elapsed), ..self }
    }

    fn convert(self, now: i64, next: i64, known: bool) -> Self {
        if self.period == next {
            return self.settle(now);
        }
        let previous = if known { self.settle(now) } else { self };
        let at = if previous.at > now {
            // A backwards server clock must not award elapsed time.
            previous.at
        } else if !known || previous.at <= 0 || previous.cap <= 0 || previous.balance >= previous.cap {
            now
        } else {
            // Carry a fraction of one tick forward, rounding down so cutover alone never grants AP.
            let elapsed = now.saturating_sub(previous.at).clamp(0, previous.period - 1);
            let carried = (i128::from(elapsed) * i128::from(next) / i128::from(previous.period)) as i64;
            now.saturating_sub(carried)
        };
        Self { at, period: next, ..previous }
    }
}

struct Reading {
    raw: Clock,
    effective: Clock,
    recorded_period: Option<i64>,
    configured_period: Option<i64>,
}

impl Reading {
    fn read(state: &mut PlayerState, package: Option<&Package>, now: i64) -> Self {
        let configured_period = package.and_then(configured_period);
        let recorded_period = ext_get_i64(state, PERIOD).filter(|&x| x > 0);
        let period = recorded_period.unwrap_or(LEGACY_SECONDS);
        let next = configured_period.unwrap_or(period);
        // Full JSON save imports discard dnExt. Only a previously recorded period or a
        // completed local onboarding proves the legacy clock when moving to a new rate.
        let known = recorded_period.is_some()
            || (next != period && ext_get_i64(state, ONBOARDING_PHASE) == Some(ONBOARDING_STARTED));
        let raw = Clock {
            balance: state.get_i64(AP).unwrap_or(0),
            cap: state.get_i64(MAX).unwrap_or(0),
            at: state.get_i64(AT).unwrap_or(0),
            period,
        };
        Self { raw, effective: raw.convert(now, next, known), recorded_period, configured_period }
    }

    fn write(self, state: &mut PlayerState, clock: Clock) -> Result<(), RuleError> {
        let configured = self.configured_period.is_some() || self.recorded_period.is_some();
        let save_period = configured && self.recorded_period != Some(clock.period);
        if clock.balance == self.raw.balance && clock.at == self.raw.at && !save_period {
            return Ok(());
        }
        let mut candidate = state.fork();
        if clock.balance != self.raw.balance {
            candidate.wallet_set(WalletCurrency::Ap, clock.balance)?;
        }
        if clock.at != self.raw.at {
            candidate.set_i64(AT, clock.at)?;
        }
        if save_period {
            ext_set_i64(&mut candidate, PERIOD, clock.period)?;
        }
        *state = candidate;
        Ok(())
    }
}

/// Read without moving the stored AP clock, for gates and live previews.
pub fn current_ap(state: &mut PlayerState, package: Option<&Package>, now: i64) -> i64 {
    Reading::read(state, package, now).effective.balance
}

/// Settle a policy cutover before the client applies the loaded resource rate to status.
pub fn refresh_ap_clock(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
) -> Result<(), RuleError> {
    let reading = Reading::read(state, package, now);
    let mut effective = reading.effective;
    if effective.at <= 0 && effective.cap > 0 && now > 0 {
        effective.at = now;
    } else if reading.raw.period == effective.period {
        // On a steady, already mapped clock the client can calculate natural regen itself.
        return Ok(());
    }
    reading.write(state, effective)
}

pub fn debit_ap(
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
) -> Result<bool, RuleError> {
    let reading = Reading::read(state, package, now);
    let mut clock = reading.effective;
    if amount < 0 || clock.balance < amount {
        return Ok(false);
    }
    if amount > 0 && clock.cap > 0 && clock.balance >= clock.cap {
        // Time already spent at/above cap cannot be banked for the next tick.
        clock.at = now.max(clock.at);
    } else if clock.at <= 0 && amount > 0 {
        clock.at = now;
    }
    clock.balance -= amount;
    reading.write(state, clock)?;
    Ok(true)
}

pub fn refund_ap(
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
) -> Result<(), RuleError> {
    let reading = Reading::read(state, package, now);
    let mut clock = reading.effective;
    clock.balance = clock.balance.checked_add(amount)
        .ok_or_else(|| RuleError::bad_request("理智返还溢出"))?;
    if clock.at <= 0 {
        clock.at = now;
    }
    reading.write(state, clock)
}

pub fn grant_ap(
    state: &mut PlayerState, package: Option<&Package>, now: i64, amount: i64,
) -> Result<i64, RuleError> {
    let reading = Reading::read(state, package, now);
    let mut clock = reading.effective;
    clock.balance = clock.balance.checked_add(amount)
        .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
    clock.at = now.max(clock.at);
    reading.write(state, clock)?;
    Ok(clock.balance)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(balance: i64, at: i64, period: i64) -> Clock {
        Clock { balance, cap: 20, at, period }
    }

    #[test]
    fn rate_cutover_settles_old_ticks_then_scales_partial_progress() {
        let old = clock(4, 1000, 360);
        let fast = old.convert(1540, 120, true);
        assert_eq!(fast, clock(5, 1480, 120));
        assert_eq!(fast.settle(1599).balance, 5);
        assert_eq!(fast.settle(1600).balance, 6);
        let slow = fast.convert(1660, 360, true);
        assert_eq!(slow, clock(6, 1480, 360));
        assert_eq!(slow.settle(1840).balance, 7);
    }

    #[test]
    fn untracked_import_cannot_backfill_at_a_new_rate() {
        assert_eq!(clock(4, 1000, 360).convert(1540, 120, false), clock(4, 1540, 120));
        assert_eq!(clock(4, 1800, 360).convert(1540, 120, false), clock(4, 1800, 120));
        assert_eq!(clock(4, 0, 360).convert(1540, 120, true), clock(4, 1540, 120));
    }

    #[test]
    fn cutover_does_not_bank_time_at_or_above_cap() {
        assert_eq!(clock(19, 1000, 360).convert(3000, 120, true), clock(20, 3000, 120));
        assert_eq!(clock(25, 1000, 360).convert(3000, 120, true), clock(25, 3000, 120));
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

    fn player(local: bool) -> PlayerState {
        let mut state = PlayerState::from_save_str(
            r#"{"status":{"ap":4,"maxAp":20,"lastApAddTime":1000}}"#,
        ).expect("synthetic player");
        if local {
            ext_set_i64(&mut state, ONBOARDING_PHASE, ONBOARDING_STARTED).unwrap();
        }
        state
    }

    #[test]
    fn package_rate_is_shared_across_preview_debit_refund_reload_and_switch_back() {
        let (_old, legacy) = PackageFixture::new(6);
        let (_new, fast) = PackageFixture::new(2);
        assert_eq!(configured_period(&legacy), Some(360));
        assert_eq!(configured_period(&fast), Some(120));
        let mut state = player(true);
        let initial = state.storage_bytes();
        assert_eq!(current_ap(&mut state, Some(&fast), 1540), 5);
        assert!(!debit_ap(&mut state, Some(&fast), 1540, 6).unwrap());
        assert_eq!(state.storage_bytes(), initial);
        refresh_ap_clock(&mut state, Some(&fast), 1540).unwrap();
        assert_eq!(state.get_i64(AT), Some(1480));
        assert_eq!(ext_get_i64(&mut state, PERIOD), Some(120));
        let mut state = PlayerState::from_save_json(&state.storage_bytes()).unwrap();
        assert_eq!(current_ap(&mut state, None, 1600), 6);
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
        let mut state = player(false);
        assert_eq!(current_ap(&mut state, Some(&fast), 1540), 4);
        refresh_ap_clock(&mut state, Some(&fast), 1540).unwrap();
        assert_eq!(state.get_i64(AT), Some(1540));
        assert_eq!(current_ap(&mut state, Some(&fast), 1660), 5);
        assert_eq!(grant_ap(&mut state, Some(&fast), 1660, 20).unwrap(), 25);
        refund_ap(&mut state, Some(&fast), 1720, 1).unwrap();
        assert_eq!(current_ap(&mut state, None, 1780), 26);
        assert!(debit_ap(&mut state, Some(&fast), 1780, 7).unwrap());
        assert_eq!(current_ap(&mut state, Some(&fast), 1899), 19);
        assert_eq!(current_ap(&mut state, Some(&fast), 1900), 20);
        let before = state.storage_bytes();
        assert!(refund_ap(&mut state, Some(&fast), 1900, i64::MAX).is_err());
        assert_eq!(state.storage_bytes(), before);
    }

    #[test]
    fn diagnostic_rate_distinguishes_content_legacy_and_no_package() {
        let (_valid, fast) = PackageFixture::new(2);
        let (_unavailable, unavailable) = PackageFixture::new(0);
        let rules = [
            (Some(&fast), "content", Some(120)),
            (Some(&unavailable), "legacyFallback", Some(360)),
            (None, "missing", None),
        ];
        for (package, source, seconds) in rules {
            let summary = ap_regeneration_summary(package);
            assert_eq!(summary["secondsPerPoint"].as_i64(), seconds);
            assert_eq!(summary["source"], source);
            assert_eq!(summary["scope"], "unrecordedPlayerDefault");
            assert!(summary["playerSecondsPerPoint"].is_null());
        }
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
