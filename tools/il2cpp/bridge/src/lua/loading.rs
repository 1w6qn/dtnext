mod bootstrap {
    //! Load modules in manifest order and publish a single, complete generation.
    use super::{
        arg_int, cstr,
        diagnostics::{emit, report_dispatch_error},
        environment, exec_on_state, register_api, resolve_ffi, LuaState,
    };
    use crate::lua_sources::{Kind, LUA_SOURCES};
    use anyhow::{bail, Context, Result};

    pub(super) fn manager_ready(state: LuaState) -> bool {
        environment::running() && state_generation(state, "DTNEXT_MANAGER_READY").unwrap_or(0) == 1
    }

    fn state_generation(state: LuaState, key: &str) -> Result<u64> {
        let ffi = resolve_ffi()?;
        let top = unsafe { (ffi.gettop)(state) };
        let key = cstr(key)?;
        unsafe {
            (ffi.getglobal)(state, key.as_ptr());
            let value = arg_int(&ffi, state, -1).unwrap_or(0) as u64;
            (ffi.settop)(state, top);
            Ok(value)
        }
    }

    pub(super) fn mark_state(state: LuaState, key: &str, generation: u64) -> Result<()> {
        let ffi = resolve_ffi()?;
        let key = cstr(key)?;
        unsafe {
            (ffi.pushinteger)(state, generation as i64);
            (ffi.setglobal)(state, key.as_ptr());
        }
        Ok(())
    }

    /// 每个 Lua 状态、每代运行时只尝试一次，避免逐帧重放已有副作用的初始化代码。
    pub(super) fn ensure_plugins(state: LuaState) -> Result<()> {
        let generation = environment::identity().generation;
        if state_generation(state, "DTNEXT_BRIDGE_GENERATION")? == generation {
            return Ok(());
        }
        mark_state(state, "DTNEXT_BRIDGE_GENERATION", generation)?;
        mark_state(state, "DTNEXT_MANAGER_READY", 0)?;
        register_api(state).context("注册 Lua 插件 API 失败")?;
        exec_on_state(
            state,
            include_str!("../../lua/runtime/plugins/bootstrap.lua"),
            "lua-bootstrap",
        )?;
        let overlay = !std::env::var("DTNEXT_OVERLAY").is_ok_and(|value| value == "0");
        let mut entries = Vec::new();
        for source in LUA_SOURCES {
            if !environment::running() {
                return Ok(());
            }
            if source.kind == Kind::Overlay && !overlay {
                continue;
            }
            let name = source.name;
            let code = source
                .code()
                .with_context(|| format!("内置 Lua 源包缺少模块 {name}"))?;
            match exec_on_state(state, code.as_ref(), &format!("lua-bootstrap:{name}")) {
                Ok(_) if matches!(source.kind, Kind::Entry | Kind::Session) => entries.push(name),
                Ok(_) => {}
                Err(err) if source.kind == Kind::Core => {
                    return Err(err).with_context(|| format!("加载核心模块 {name} 失败"));
                }
                Err(err) => report_dispatch_error(format!(
                    "加载 {} 的模块 {name} 失败：{err:#}",
                    source.owner()
                )),
            }
        }
        exec_on_state(state, "DTNEXT_RUNTIME.publish()", "lua-publish")?;
        if !manager_ready(state) {
            bail!("插件管理器未就绪");
        }
        emit("status", format!("Lua 插件已加载：{}", entries.join("、")));
        crate::plugin::set_lua_names(entries);
        Ok(())
    }
}

mod diagnostics {
    //! Lua 诊断计数按进程累计，切换 LuaEnv 时保留。
    use super::{environment, queue, scheduler, shutdown, tick_callback, HOOK_CODE};
    use std::sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    };

    static EXECUTED: AtomicU64 = AtomicU64::new(0);
    /// LuaEnv.Tick 被调用的次数（判断驱动频率用）。
    static TICKS: AtomicU64 = AtomicU64::new(0);
    static FAILED: AtomicU64 = AtomicU64::new(0);
    static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
    static DROPPED: AtomicU64 = AtomicU64::new(0);
    static CALLBACK_BACKPRESSURE: AtomicU64 = AtomicU64::new(0);
    static RETIRED_CALLBACKS: AtomicU64 = AtomicU64::new(0);
    static BUDGET_OVERRUNS: AtomicU64 = AtomicU64::new(0);

    /// `lua_status` 的快照。
    pub struct Status {
        pub installed: bool,
        pub uninstalling: bool,
        pub hook_code: u64,
        pub env: u64,
        pub state: u64,
        pub executed: u64,
        pub ticks: u64,
        pub failed: u64,
        pub pending: usize,
        pub last_error: Option<String>,
        pub dropped: u64,
    }

    pub(super) fn emit(kind: &str, text: impl AsRef<str>) {
        if let Some(host) = crate::plugin::global() {
            host.emit("lua", kind, text);
        }
    }

    fn last_error_string() -> Option<String> {
        LAST_ERROR
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    pub(super) fn set_last_error(text: Option<String>) {
        *LAST_ERROR
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = text;
    }

    pub(super) fn report_dispatch_error(text: String) {
        FAILED.fetch_add(1, Ordering::Relaxed);
        let mut last = LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner());
        if last.as_ref() == Some(&text) {
            return;
        }
        *last = Some(text.clone());
        drop(last);
        emit("error", text);
    }

    pub(super) fn tick() {
        TICKS.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn dropped(count: usize) {
        DROPPED.fetch_add(count as u64, Ordering::Relaxed);
    }

    pub(super) fn backpressure() {
        CALLBACK_BACKPRESSURE.fetch_add(1, Ordering::Relaxed);
        dropped(1);
    }

    pub(super) fn retired(count: usize) {
        RETIRED_CALLBACKS.fetch_add(count as u64, Ordering::Relaxed);
    }

    pub(super) fn overrun() {
        BUDGET_OVERRUNS.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn executed() {
        EXECUTED.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn record(result: anyhow::Result<Vec<String>>) {
        match result {
            Ok(results) => {
                executed();
                // 无返回值的叠加层任务若产生事件，会被面板反复回灌。
                if !results.is_empty() {
                    emit(
                        "lua",
                        format!(
                            "Lua 执行成功，返回 {} 条：{}",
                            results.len(),
                            results.join(" | ")
                        ),
                    );
                }
            }
            Err(err) => {
                FAILED.fetch_add(1, Ordering::Relaxed);
                let text = format!("Lua 执行失败：{err:#}");
                set_last_error(Some(text.clone()));
                emit("error", text);
            }
        }
    }

    pub(super) fn status() -> Status {
        let owner = environment::identity();
        let code = HOOK_CODE.load(Ordering::SeqCst) as u64;
        let installed = code != 0
            && environment::running()
            && crate::runtime::trace_hook_matches(code, tick_callback);
        Status {
            installed,
            uninstalling: shutdown::in_progress(),
            hook_code: if installed { code } else { 0 },
            env: owner.env as u64,
            state: owner.state as u64,
            executed: EXECUTED.load(Ordering::Relaxed),
            ticks: TICKS.load(Ordering::Relaxed),
            failed: FAILED.load(Ordering::Relaxed),
            pending: queue::pending_count(),
            last_error: last_error_string(),
            dropped: DROPPED.load(Ordering::Relaxed),
        }
    }

    pub(super) fn metrics() -> serde_json::Value {
        serde_json::json!({
            "pid": std::process::id(),
            "pending": queue::pending_count(),
            "dropped": DROPPED.load(Ordering::Relaxed),
            "callbackBacklogLimit": queue::CALLBACK_BACKLOG_LIMIT,
            "callbackBackpressure": CALLBACK_BACKPRESSURE.load(Ordering::Relaxed),
            "retiredCallbacks": RETIRED_CALLBACKS.load(Ordering::Relaxed),
            "framePump": scheduler::canvas_active(),
            "updateBudgetMs": scheduler::UPDATE_BUDGET_MS,
            "budgetOverruns": BUDGET_OVERRUNS.load(Ordering::Relaxed),
        })
    }
}
