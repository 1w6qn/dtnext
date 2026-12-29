//! 同一时刻只有一个 LuaEnv 驱动插件。环境、所属线程和代次一起发布，
//! 环境锁只用于读取或替换状态，不能带入 Lua、托管调用或队列操作。
use super::{
    bootstrap::{ensure_plugins, mark_state},
    current_thread_id, diagnostics, managed_ffi, scheduler, state_of, GcRoot, LuaState, Ptr,
    HOOK_SLOTS, STATE_OFFSET,
};
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard,
};

#[derive(Clone)]
struct Host {
    env: usize,
    state: usize,
    thread: usize,
    root: Option<Arc<GcRoot>>,
}

struct Environment {
    generation: u64,
    active: Option<Host>,
    // 即使原环境已经销毁，Unity 对象也可能仍需主线程清理。
    started: bool,
    // 只比较候选地址，不解引用。多个 LuaEnv 可能交替 Tick。
    candidates: VecDeque<(usize, usize)>,
}

static ENVIRONMENT: Mutex<Environment> = Mutex::new(Environment {
    generation: 1,
    active: None,
    started: false,
    candidates: VecDeque::new(),
});
static RUNNING: AtomicBool = AtomicBool::new(false);
static IN_CALLBACK: AtomicBool = AtomicBool::new(false);

fn environment() -> MutexGuard<'static, Environment> {
    ENVIRONMENT.lock().unwrap_or_else(|p| p.into_inner())
}

pub(super) fn running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

pub(super) fn start() {
    RUNNING.store(true, Ordering::SeqCst);
}

pub(super) fn stop() {
    RUNNING.store(false, Ordering::SeqCst);
}

#[derive(Clone, Copy)]
pub(super) struct Identity {
    pub env: usize,
    pub state: usize,
    pub generation: u64,
}

pub(super) fn identity() -> Identity {
    let current = environment();
    Identity {
        env: current.active.as_ref().map_or(0, |host| host.env),
        state: current.active.as_ref().map_or(0, |host| host.state),
        generation: current.generation,
    }
}

// Tick、Canvas 和跳过主线程清理的判定必须互斥。主线程允许回调重入，不能阻塞等待。
struct CallbackGuard;

impl CallbackGuard {
    fn enter() -> Option<Self> {
        if IN_CALLBACK.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(Self)
    }
}

impl Drop for CallbackGuard {
    fn drop(&mut self) {
        IN_CALLBACK.store(false, Ordering::SeqCst);
    }
}

pub(super) fn stop_before_lua_start() -> bool {
    let Some(_guard) = CallbackGuard::enter() else {
        return false;
    };
    if environment().started {
        return false;
    }
    stop();
    true
}

enum Reset {
    State,
    Runtime,
}

pub(super) fn reset_runtime() {
    reset(Reset::Runtime);
}

fn reset(reason: Reset) {
    let previous = {
        let mut current = environment();
        match reason {
            Reset::State if current.active.is_none() => return,
            Reset::State => {}
            Reset::Runtime => {
                current.started = false;
                current.candidates.clear();
            }
        }
        current.generation += 1;
        current.active.take()
    };
    crate::plugin::set_lua_names(Vec::new());
    crate::plugin::hotkeys::release_ui();
    scheduler::reset_timing();
    let owner = previous.map(|host| host.state);
    {
        let mut slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        for slot in slots.iter_mut().flatten() {
            match (&reason, owner) {
                (Reset::State, Some(state)) => {
                    slot.bindings.remove(&state);
                    slot.managed.remove(&state);
                }
                _ => {
                    slot.bindings.clear();
                    slot.managed.clear();
                }
            }
        }
    }
    if let (Reset::State, Some(state)) = (reason, owner) {
        crate::plugin::automation::cancel_owner(state);
    }
}

fn candidate_ready(env: usize, state: usize) -> bool {
    if !cfg!(windows) || std::env::var_os("DTNEXT_STANDALONE").is_some() {
        return true;
    }
    let mut current = environment();
    if !current.candidates.contains(&(env, state)) {
        if current.candidates.len() >= 16 {
            current.candidates.pop_front();
        }
        current.candidates.push_back((env, state));
        return false;
    }
    current.candidates.clear();
    true
}

fn rooted_state(root: &GcRoot, offset: usize) -> LuaState {
    let env = unsafe { (root.ffi.gchandle_target)(root.handle) };
    state_of(env, offset)
}

fn select_host(env: usize, thread: usize) -> Option<LuaState> {
    let offset = STATE_OFFSET.load(Ordering::SeqCst);
    let state = state_of(env as Ptr, offset);
    if state.is_null() {
        environment()
            .candidates
            .retain(|&(address, _)| address != env);
        if identity().env == env {
            reset(Reset::State);
        }
        return None;
    }

    let active = {
        let mut current = environment();
        if let Some(host) = current.active.as_mut() {
            if host.env == env && host.state == state as usize && host.root.is_some() {
                host.thread = thread;
                return Some(state);
            }
        }
        current.active.clone()
    };
    // 现有宿主尚未取得 GC 句柄时，每次 Tick 都可重试，无需重新确认候选。
    let retry = active
        .as_ref()
        .is_some_and(|host| host.env == env && host.state == state as usize);
    if !retry {
        if let Some(host) = active {
            // 无 GC 句柄时，仅原 LuaEnv 的 rawL 变化能证明旧环境已失效。
            let still_active = match host.root {
                Some(root) => rooted_state(&root, offset) as usize == host.state,
                None => host.env != env,
            };
            if still_active {
                return None;
            }
            reset(Reset::State);
        }
        if !candidate_ready(env, state as usize) {
            return None;
        }
    }

    let root = managed_ffi().ok().and_then(|ffi| {
        let handle = unsafe { (ffi.gchandle_new)(env as Ptr, false) };
        (handle != 0).then(|| Arc::new(GcRoot { handle, ffi }))
    });
    let mut current = environment();
    current.started = true;
    current.active = Some(Host {
        env,
        state: state as usize,
        thread,
        root,
    });
    Some(state)
}

pub(super) unsafe extern "C" fn tick_callback(env: usize, _: usize, _: usize, _: usize) {
    if env == 0 || !running() {
        return;
    }
    let Some(_guard) = CallbackGuard::enter() else {
        return;
    };
    if !running() {
        return;
    }
    diagnostics::tick();
    let Some(state) = select_host(env, current_thread_id()) else {
        return;
    };
    if let Err(err) = ensure_plugins(state) {
        scheduler::enable_frames(false);
        if let Err(reset) = mark_state(state, "DTNEXT_MANAGER_READY", 0) {
            diagnostics::report_dispatch_error(format!("清除 Lua 管理器状态失败：{reset:#}"));
        }
        diagnostics::report_dispatch_error(format!("Lua 插件初始化失败：{err:#}"));
    }
    scheduler::tick(state);
}

pub(super) unsafe extern "C" fn frame_callback(_: usize, _: usize, _: usize, _: usize) {
    if !running() {
        return;
    }
    let Some(_guard) = CallbackGuard::enter() else {
        return;
    };
    let Some(host) = environment().active.clone() else {
        return;
    };
    if host.thread != current_thread_id() || !running() {
        return;
    }
    let Some(root) = host.root else { return };
    let state = rooted_state(&root, STATE_OFFSET.load(Ordering::SeqCst));
    if state.is_null() || state as usize != host.state {
        reset(Reset::State);
        return;
    }
    scheduler::canvas_frame(state);
}
