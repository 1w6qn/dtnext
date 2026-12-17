//! 主线程只负责 Lua 清理。请求方超时离开后，已开始的卸载仍由同一工作线程收尾。
use super::{
    api, emit, exec_on_state, frame_callback, invalidate_runtime, set_last_error, tick_callback,
    unhook_trace_hook, Job, LuaState, ACTIVE_STATE, CONTROL, FRAME_CODE, HOOK_CODE, HOOK_SLOTS,
    IN_CALLBACK, LUA_STARTED, QUEUE, RUNNING, SLOT_DISPATCHERS,
};
use crate::runtime;
use anyhow::{anyhow, bail, Context, Result};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::Duration;

static UNINSTALLING: AtomicBool = AtomicBool::new(false);

struct UninstallGuard;

impl Drop for UninstallGuard {
    fn drop(&mut self) {
        UNINSTALLING.store(false, Ordering::SeqCst);
    }
}

pub(super) fn in_progress() -> bool {
    UNINSTALLING.load(Ordering::SeqCst)
}

// 只有一个地方能取走发送端。超时先取走则取消排队，主线程先取走则必须完成清理。
pub(super) struct ShutdownRequest(Mutex<Option<mpsc::Sender<Result<()>>>>);

impl ShutdownRequest {
    fn take(&self) -> Option<mpsc::Sender<Result<()>>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).take()
    }

    pub(super) fn run(&self, state: LuaState) -> bool {
        let Some(done) = self.take() else {
            return false;
        };
        let result = if ACTIVE_STATE.load(Ordering::SeqCst) != state as usize {
            Err(anyhow!("当前帧的 LuaEnv 已更换，请重试"))
        } else {
            cleanup_lua(state)
        };
        if result.is_ok() {
            RUNNING.store(false, Ordering::SeqCst);
        }
        let _ = done.send(result);
        true
    }
}

pub fn uninstall() -> Result<bool> {
    if UNINSTALLING.swap(true, Ordering::SeqCst) {
        bail!("Lua 运行时正在卸载");
    }
    let guard = UninstallGuard;
    let (done, cleaned) = mpsc::channel();
    let request = Arc::new(ShutdownRequest(Mutex::new(Some(done))));
    let pending = request.clone();
    let (reply, result) = mpsc::channel();
    std::thread::Builder::new()
        .name("lua-shutdown".into())
        .spawn(move || {
            let outcome = shutdown(pending, cleaned);
            if let Err(err) = &outcome {
                let message = format!("Lua 卸载失败：{err:#}");
                set_last_error(Some(message.clone()));
                emit("error", message);
            } else {
                emit("status", "Lua 运行时已卸载");
            }
            drop(guard);
            let _ = reply.send(outcome);
        })
        .context("启动 Lua 卸载线程失败")?;
    match result.recv_timeout(Duration::from_secs(3)) {
        Ok(outcome) => outcome,
        Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Lua 卸载线程意外结束"),
        Err(mpsc::RecvTimeoutError::Timeout) if request.take().is_some() => {
            QUEUE.lock().unwrap_or_else(|p| p.into_inner()).retain(
                |job| !matches!(job, Job::Shutdown(queued) if Arc::ptr_eq(queued, &request)),
            );
            bail!("未等到有效 LuaEnv，已取消排队的卸载")
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            bail!("Lua 卸载仍在进行，请通过 lua-status 或事件查看结果")
        }
    }
}

fn shutdown(request: Arc<ShutdownRequest>, cleaned: mpsc::Receiver<Result<()>>) -> Result<bool> {
    let wait = {
        let _control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
        let mut queue = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
        let mut sender = request.0.lock().unwrap_or_else(|p| p.into_inner());
        if sender.is_none() {
            bail!("卸载请求已取消");
        }
        if RUNNING.load(Ordering::SeqCst) && !stop_before_lua_start() {
            queue.push_front(Job::Shutdown(request.clone()));
            true
        } else {
            sender.take();
            false
        }
    };
    if wait {
        cleaned
            .recv()
            .context("卸载请求已取消")?
            .context("Lua 主线程清理失败，原生回调仍在运行")?;
    }
    // 只在释放托管对象时注册线程，等待主线程期间不能持有 IL2CPP 注册。
    let api = api().context("IL2CPP API 尚未就绪")?;
    #[cfg(windows)]
    let _registration = runtime::scope_api(&api)?;
    #[cfg(target_os = "android")]
    runtime::attach_current_thread(&api, unsafe { (api.domain_get)() })?;
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    let code = HOOK_CODE.load(Ordering::SeqCst) as u64;
    let frame = FRAME_CODE.load(Ordering::SeqCst) as u64;
    let owned: Vec<u64> = HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| {
            slot.as_ref()
                .filter(|slot| {
                    runtime::trace_hook_matches(slot.code as u64, SLOT_DISPATCHERS[index])
                })
                .map(|slot| slot.code as u64)
        })
        .collect();
    invalidate_runtime();
    let mut restored = false;
    let mut failures = Vec::new();
    for target in owned
        .into_iter()
        .chain((code != 0 && runtime::trace_hook_matches(code, tick_callback)).then_some(code))
        .chain((frame != 0 && runtime::trace_hook_matches(frame, frame_callback)).then_some(frame))
    {
        match unhook_trace_hook(target) {
            Ok(value) => restored |= value,
            Err(err) => {
                // Keep the addresses of driver hooks whose restoration can be retried.
                if target == code {
                    HOOK_CODE.store(code as usize, Ordering::SeqCst);
                }
                if target == frame {
                    FRAME_CODE.store(frame as usize, Ordering::SeqCst);
                }
                failures.push(format!("{target:#x}：{err:#}"));
            }
        }
    }
    if !failures.is_empty() {
        bail!(
            "Lua 调度已停止，以下原生 hook 未撤销：{}",
            failures.join("；")
        );
    }
    Ok(restored)
}

fn stop_before_lua_start() -> bool {
    if IN_CALLBACK.swap(true, Ordering::SeqCst) {
        return false;
    }
    // A disposed LuaEnv can leave Unity objects behind. Only skip cleanup if
    // this generation has never entered a Lua state.
    let can_stop = !LUA_STARTED.load(Ordering::SeqCst);
    if can_stop {
        RUNNING.store(false, Ordering::SeqCst);
    }
    IN_CALLBACK.store(false, Ordering::SeqCst);
    can_stop
}

fn cleanup_lua(state: LuaState) -> Result<()> {
    exec_on_state(
        state,
        r#"
            if DTNEXT_MANAGER and DTNEXT_MANAGER.Shutdown then
                local ok, err = DTNEXT_MANAGER:Shutdown()
                if not ok then error(err, 0) end
            elseif next(DTNEXT_PLUGINS or {}) or (DTNEXT_MANAGER and next(DTNEXT_MANAGER.localPlugins or {})) then
                error('插件管理器不可用', 0)
            end
            if DTNEXT_OVERLAY then
                DTNEXT_OVERLAY:Destroy()
                DTNEXT_OVERLAY = nil
            end
        "#,
        "shutdown",
    )
    .map(|_| ())
}
