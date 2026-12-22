mod queue {
    //! 主线程任务的唯一入口。出队后释放锁，再进入 Lua 或释放托管句柄。
    use super::{
        diagnostics, environment, install, shutdown, shutdown::ShutdownRequest, CapturedArg,
        CONTROL, HOOK_SLOTS,
    };
    use anyhow::{bail, Context, Result};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, MutexGuard};

    const MAX_PENDING_JOBS: usize = 4096;
    // 每条回调最多持有四个托管对象，为显式命令和自动化保留空间。
    pub(super) const CALLBACK_BACKLOG_LIMIT: usize = 512;

    static QUEUE: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());

    pub(super) enum Job {
        Shutdown(Arc<ShutdownRequest>),
        Automation {
            id: u64,
        },
        Code {
            generation: u64,
            code: String,
            chunk: String,
        },
        Callback {
            slot: usize,
            owner: usize,
            binding: u64,
            generation: u64,
            captured_ms: u64,
            battle_time: Option<f64>,
            args: [CapturedArg; 4],
        },
    }

    fn queue() -> MutexGuard<'static, VecDeque<Job>> {
        QUEUE.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(super) fn pending_count() -> usize {
        queue().len()
    }

    pub(super) fn take() -> Option<Job> {
        queue().pop_front()
    }

    pub(super) fn stopping() -> bool {
        matches!(queue().front(), Some(Job::Shutdown(_)))
    }

    pub(super) fn request_shutdown(request: Arc<ShutdownRequest>) -> Result<bool> {
        let mut jobs = queue();
        if !request.needs_main_thread()? {
            return Ok(false);
        }
        jobs.push_front(Job::Shutdown(request));
        Ok(true)
    }

    pub(super) fn cancel_shutdown(request: &Arc<ShutdownRequest>) {
        queue().retain(|job| !matches!(job, Job::Shutdown(other) if Arc::ptr_eq(other, request)));
    }

    fn accepting_jobs() -> Result<MutexGuard<'static, VecDeque<Job>>> {
        let jobs = queue();
        if shutdown::in_progress() {
            bail!("Lua 运行时正在卸载");
        }
        if !environment::running() {
            bail!("Lua 运行时已卸载");
        }
        Ok(jobs)
    }

    pub fn enqueue_user(code: String, chunk: String) -> Result<usize> {
        let mut jobs = accepting_jobs()?;
        let mut evicted = None;
        if jobs.len() >= MAX_PENDING_JOBS {
            let index = jobs
                .iter()
                .position(|job| matches!(job, Job::Callback { .. }))
                .with_context(|| format!("Lua 任务队列已满（{MAX_PENDING_JOBS}）"))?;
            evicted = jobs.remove(index);
            diagnostics::dropped(1);
        }
        jobs.push_back(Job::Code {
            generation: environment::identity().generation,
            code,
            chunk,
        });
        let pending = jobs.len();
        drop(jobs);
        drop(evicted);
        Ok(pending)
    }

    /// Submit without waiting on the serial pipe thread. Execution stays on the
    /// captured Lua thread, and status/cancel remain available while waiting.
    pub fn automation(action: &str, payload: serde_json::Value) -> Result<serde_json::Value> {
        if action != "submit" {
            return crate::plugin::automation::control(action, payload);
        }
        let submission = crate::plugin::automation::Submission::parse(payload)?;
        install(true)?;
        let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut queue = accepting_jobs()?;
        if queue.len() >= MAX_PENDING_JOBS {
            bail!("Lua 任务队列已满");
        }
        let owner = environment::identity();
        let result = crate::plugin::automation::submit(submission, owner.generation, owner.state)?;
        if result["state"] == "pending" {
            let id = result["jobId"].as_u64().context("自动化任务缺少序号")?;
            if !queue
                .iter()
                .any(|job| matches!(job, Job::Automation { id: existing } if *existing == id))
            {
                queue.push_back(Job::Automation { id });
            }
        }
        Ok(result)
    }

    fn has_room(pending: usize) -> bool {
        if pending >= CALLBACK_BACKLOG_LIMIT {
            diagnostics::backpressure();
            return false;
        }
        true
    }

    // 捕获参数前先筛一次，入队时在锁内复查其他生产者新增的任务。
    pub(super) fn accepts_callback() -> bool {
        has_room(pending_count())
    }

    pub(super) fn enqueue_callback(
        slot: usize,
        owner: usize,
        binding: u64,
        generation: u64,
        battle_time: Option<f64>,
        args: [CapturedArg; 4],
    ) {
        // 与撤销绑定保持相同锁序，禁止清理完毕后重新投递旧绑定。
        let slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        if slots[slot]
            .as_ref()
            .and_then(|meta| meta.bindings.get(&owner))
            != Some(&binding)
        {
            return;
        }
        let mut queue = queue();
        if !environment::running() || generation != environment::identity().generation {
            return;
        }
        if !has_room(queue.len()) {
            return;
        }
        queue.push_back(Job::Callback {
            slot,
            owner,
            binding,
            generation,
            captured_ms: crate::plugin::recording::now_ms(),
            battle_time,
            args,
        });
    }

    pub(super) fn retire_callbacks(index: usize, owner: usize, binding: u64) {
        let mut retired = Vec::new();
        let mut jobs = queue();
        for _ in 0..jobs.len() {
            let Some(job) = jobs.pop_front() else { break };
            if matches!(&job, Job::Callback { slot, owner: job_owner, binding: job_binding, .. }
            if *slot == index && *job_owner == owner && *job_binding == binding)
            {
                retired.push(job);
            } else {
                jobs.push_back(job);
            }
        }
        drop(jobs);
        diagnostics::retired(retired.len());
    }

    pub(super) fn clear() {
        let pending = std::mem::take(&mut *queue());
        let cancelled = pending
            .iter()
            .filter(|job| matches!(job, Job::Code { .. }))
            .count();
        if cancelled > 0 {
            diagnostics::dropped(cancelled);
            diagnostics::emit(
                "warning",
                format!("Lua 运行时重置，已取消 {cancelled} 条排队命令"),
            );
        }
    }
}

mod scheduler {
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
}
