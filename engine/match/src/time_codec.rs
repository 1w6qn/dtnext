//! Serialize monotonic timestamps against a stable per-process wall anchor.
//! Downtime counts toward deadlines, independent of the game's virtual clock.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

fn anchor() -> (Instant, i64) {
    *ANCHOR.get_or_init(|| {
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        (Instant::now(), unix.as_millis() as i64)
    })
}
static ANCHOR: OnceLock<(Instant, i64)> = OnceLock::new();

fn encode(value: Instant) -> i64 {
    let (instant, unix) = anchor();
    if value >= instant {
        unix.saturating_add(value.duration_since(instant).as_millis() as i64)
    } else {
        unix.saturating_sub(instant.duration_since(value).as_millis() as i64)
    }
}

fn decode(value: i64) -> Instant {
    let (instant, unix) = anchor();
    // Out-of-window checkpoints are already expired; cap pathological offsets.
    let delta = value.saturating_sub(unix).clamp(-7 * 86400_000, 86400_000);
    let offset = Duration::from_millis(delta.unsigned_abs());
    if delta >= 0 {
        instant.checked_add(offset).unwrap_or(instant)
    } else {
        instant.checked_sub(offset).unwrap_or_else(|| {
            // A reboot can reset the native monotonic counter. Saturate to
            // the oldest representable instant rather than panic on restore.
            let (mut low, mut high) = (0, offset.as_millis() as u64);
            while low < high {
                let midpoint = low + (high - low).div_ceil(2);
                if instant
                    .checked_sub(Duration::from_millis(midpoint))
                    .is_some()
                {
                    low = midpoint;
                } else {
                    high = midpoint - 1;
                }
            }
            instant
                .checked_sub(Duration::from_millis(low))
                .unwrap_or(instant)
        })
    }
}

pub fn serialize<S: Serializer>(value: &Instant, s: S) -> Result<S::Ok, S::Error> {
    encode(*value).serialize(s)
}
pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Instant, D::Error> {
    i64::deserialize(d).map(decode)
}
pub mod option {
    use super::*;
    pub fn serialize<S: Serializer>(value: &Option<Instant>, s: S) -> Result<S::Ok, S::Error> {
        value.map(encode).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Instant>, D::Error> {
        Option::<i64>::deserialize(d).map(|value| value.map(decode))
    }
}
pub mod pause {
    use super::*;
    pub fn serialize<S: Serializer>(
        value: &Option<(String, Instant)>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        value
            .as_ref()
            .map(|(uid, at)| (uid, encode(*at)))
            .serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<(String, Instant)>, D::Error> {
        Option::<(String, i64)>::deserialize(d)
            .map(|value| value.map(|(uid, at)| (uid, decode(at))))
    }
}
