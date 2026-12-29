use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy)]
pub struct Clock {
    frozen: Option<FrozenClock>,
}

// 同一进程的所有连接共享阶段起点，冻结业务时间后倒计时仍随单调时钟推进。
#[derive(Debug, Clone, Copy)]
struct FrozenClock {
    business: i64,
    phase_start: i64,
    started: Instant,
}

impl Clock {
    pub fn new(frozen: Option<i64>) -> Self {
        match frozen {
            Some(business) => Self::resume_frozen(business, business),
            None => Self { frozen: None },
        }
    }

    pub fn resume_frozen(business: i64, phase: i64) -> Self {
        Self {
            frozen: Some(FrozenClock {
                business,
                phase_start: phase.max(business),
                started: Instant::now(),
            }),
        }
    }

    pub fn server_time_seconds(&self) -> i64 {
        self.frozen.map_or_else(unix_seconds, |clock| clock.business)
    }

    pub fn phase_time_seconds(&self) -> i64 {
        let Some(clock) = self.frozen else { return unix_seconds() };
        let elapsed = clock.started.elapsed().as_secs().min(i64::MAX as u64) as i64;
        clock.phase_start.saturating_add(elapsed)
    }
}

// 账号、支付和诊断时间戳使用真实时间，不受业务时钟冻结影响。
fn wall_time() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

pub fn wall_seconds() -> u64 {
    wall_time().as_secs()
}

pub fn wall_millis() -> u64 {
    wall_time().as_millis() as u64
}

fn unix_seconds() -> i64 {
    wall_seconds() as i64
}
