//! Tick 与 Canvas 共用一个调度器。调度锁只保护时间和优先级，在进入 Lua 前释放。
use super::{
    binding_current, bootstrap::manager_ready, call_automation, call_global, diagnostics,
    diagnostics::report_dispatch_error, environment, exec_callback, exec_on_state, queue,
    queue::Job, LuaState, FRAME_CODE,
};
use anyhow::anyhow;
use std::sync::{atomic::Ordering, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const DRAIN_PER_TICK: usize = 64;
pub(super) const UPDATE_BUDGET_MS: u64 = 4;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const UI_INTERVAL: Duration = Duration::from_millis(33);
const CANVAS_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Default)]
struct Timing {
    last_frame: Option<Instant>,
    last_update: Option<Instant>,
    queue_first: bool,
    every_frame: bool,
}

fn timing() -> MutexGuard<'static, Timing> {
    static TIMING: OnceLock<Mutex<Timing>> = OnceLock::new();
    TIMING
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

pub(super) fn reset_timing() {
    *timing() = Timing::default();
}

pub(super) fn enable_frames(enabled: bool) {
    timing().every_frame = enabled;
}

pub(super) fn monotonic_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

pub(super) fn canvas_active() -> bool {
    FRAME_CODE.load(Ordering::SeqCst) != 0
        && timing()
            .last_frame
            .is_some_and(|at| at.elapsed() < CANVAS_TIMEOUT)
}

pub(super) fn tick(state: LuaState) {
    if canvas_active() {
        drain(state);
    } else {
        dispatch_frame(state, true);
    }
}

pub(super) fn canvas_frame(state: LuaState) {
    let slow_frame = {
        let mut clock = timing();
        let due = !clock
            .last_frame
            .is_some_and(|at| at.elapsed() < UI_INTERVAL);
        if due {
            clock.last_frame = Some(Instant::now());
        }
        due
    };
    dispatch_frame(state, slow_frame);
}

fn dispatch_frame(state: LuaState, slow_frame: bool) {
    let every_frame = timing().every_frame;
    if every_frame && manager_ready(state) {
        if let Err(err) = call_global(state, "DTNEXT_EVERY_FRAME", None) {
            report_dispatch_error(format!("战斗帧回调失败：{err:#}"));
        }
    }
    if slow_frame {
        // 即使核心模块加载失败，也要允许主线程处理卸载和诊断请求。
        drain(state);
        if manager_ready(state) {
            crate::plugin::overlay::record_pulse();
            if let Err(err) = call_global(state, "DTNEXT_FRAME", None) {
                report_dispatch_error(format!("UI 帧回调失败：{err:#}"));
            }
        }
    }
}

fn drain(state: LuaState) {
    // 卸载请求始终优先。轮询耗尽预算后，下一轮保证至少处理一条排队任务。
    let deadline = monotonic_seconds() + UPDATE_BUDGET_MS as f64 / 1000.0;
    let stopping = queue::stopping();
    let queue_first = stopping || std::mem::take(&mut timing().queue_first);
    if !queue_first {
        update_plugins(state, deadline);
    }
    let mut handled = 0usize;
    while handled < DRAIN_PER_TICK && environment::running() {
        if (handled > 0 || !queue_first) && monotonic_seconds() >= deadline {
            break;
        }
        let Some(job) = queue::take() else { break };
        handled += 1;
        let result = match job {
            Job::Shutdown(request) => {
                if request.run(state) {
                    return;
                }
                continue;
            }
            Job::Automation { id } => {
                let Some(work) = crate::plugin::automation::take(
                    id,
                    environment::identity().generation,
                    state as usize,
                ) else {
                    continue;
                };
                let outcome = call_automation(state, &work.command, &work.params);
                crate::plugin::automation::finish(id, outcome);
                diagnostics::executed();
                continue;
            }
            Job::Code {
                generation,
                code,
                chunk,
            } => {
                if generation != environment::identity().generation {
                    Err(anyhow!("Lua 环境已切换，取消旧环境的排队命令"))
                } else {
                    exec_on_state(state, &code, &chunk)
                }
            }
            Job::Callback {
                slot,
                owner,
                binding,
                generation,
                captured_ms,
                battle_time,
                args,
            } => {
                if owner != state as usize
                    || generation != environment::identity().generation
                    || !binding_current(slot, owner, binding)
                {
                    continue;
                }
                exec_callback(state, slot, &args, captured_ms, battle_time)
            }
        };
        diagnostics::record(result);
    }
    if queue_first && !stopping && monotonic_seconds() < deadline {
        update_plugins(state, deadline);
    }
    if monotonic_seconds() >= deadline {
        diagnostics::overrun();
        if handled == 0 && queue::pending_count() > 0 {
            timing().queue_first = true;
        }
    }
}

fn update_plugins(state: LuaState, deadline: f64) {
    if !manager_ready(state) {
        return;
    }
    {
        let mut clock = timing();
        if clock
            .last_update
            .is_some_and(|at| at.elapsed() < POLL_INTERVAL)
        {
            return;
        }
        clock.last_update = Some(Instant::now());
    }
    if let Err(err) = call_global(state, "DTNEXT_UPDATE", Some(deadline)) {
        report_dispatch_error(format!("插件调度失败：{err:#}"));
    }
}
