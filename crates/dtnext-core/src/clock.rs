use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 业务时钟。
///
/// 服务端可见时间统一从这里取；frozen 用于单测/回放（旧实现用 VIRTUAL_TIME 冻结）。
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    frozen: Option<i64>,
    started: Instant,
    advancing: bool,
}

impl Clock {
    /// Use a continuously ticking time anchored to the same historical date.
    /// Create from the shared process clock, not a new clock per connection.
    pub fn for_realtime_phases(self) -> Self {
        Self { advancing: true, ..self }
    }

    pub fn new(frozen: Option<i64>) -> Self {
        Self { frozen, started: Instant::now(), advancing: false }
    }

    /// 当前服务端时间（Unix 秒）。
    pub fn server_time_seconds(&self) -> i64 {
        match self.frozen {
            Some(v) if self.advancing => {
                v.saturating_add(self.started.elapsed().as_secs().min(i64::MAX as u64) as i64)
            }
            Some(v) => v,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn advancing_copy_does_not_unfreeze_calendar() {
        let mut calendar = Clock::new(Some(500));
        calendar.started -= Duration::from_secs(9);
        assert_eq!(calendar.server_time_seconds(), 500);
        assert_eq!(calendar.for_realtime_phases().server_time_seconds(), 509);
        assert_eq!(calendar.server_time_seconds(), 500);
    }
}
