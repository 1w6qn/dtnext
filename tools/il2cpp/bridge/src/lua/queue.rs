//! 主线程任务的唯一入口。出队后释放锁，再进入 Lua 或释放托管句柄。
use super::{
    diagnostics, environment, install, shutdown, shutdown::ShutdownRequest, CapturedArg, CONTROL,
    HOOK_SLOTS,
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
