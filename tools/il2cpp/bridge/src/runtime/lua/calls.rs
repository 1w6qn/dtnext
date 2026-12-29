use super::api::push_json;
use super::managed::push_managed;
use super::slots::LUA_TFUNCTION;
use super::*;

pub fn eval_now(env: Ptr, code: &str, chunk: &str) -> Result<Vec<String>> {
    if cfg!(target_os = "android") {
        bail!("Android 游戏中禁止跨线程立即执行 Lua；请使用排队模式");
    }
    if env.is_null() {
        bail!("lua-eval --now 需要 --object <LuaEnv 对象指针>");
    }
    #[cfg(windows)]
    let _registration = super::super::scope_api(&api().context("IL2CPP API 尚未就绪")?)?;
    let offset = ensure_layout()?;
    let state = state_of(env, offset);
    if state.is_null() {
        bail!("LuaEnv 的 rawL 是空指针（Lua 状态尚未创建）");
    }
    exec_on_state(state, code, chunk)
}

pub(super) fn invalidate_runtime() {
    environment::stop();
    environment::reset_runtime();
    crate::plugin::automation::cancel_all("Lua 运行时已卸载或重新安装，未完成的自动化任务已取消");
    let _ = super::super::tcp::stop();
    let _ = super::super::hgsdk::stop();
    crate::plugin::recording::close_active();
    crate::plugin::battle_video::close_active();
    let _ = crate::plugin::network::dispatch("stop", serde_json::json!({}));
    HOOK_CODE.store(0, Ordering::SeqCst);
    FRAME_CODE.store(0, Ordering::SeqCst);
    queue::clear();
}

pub(super) fn call_global(state: LuaState, name: &str, deadline: Option<f64>) -> Result<()> {
    let ffi = resolve_ffi()?;
    let key = cstr(name)?;
    unsafe {
        let top = (ffi.gettop)(state);
        if (ffi.getglobal)(state, key.as_ptr()) != LUA_TFUNCTION {
            (ffi.settop)(state, top);
            bail!("缺少 Lua 回调 {name}");
        }
        if let Some(end) = deadline {
            (ffi.pushnumber)(state, end);
        }
        if (ffi.pcall)(
            state,
            i32::from(deadline.is_some()),
            0,
            0,
            0,
            std::ptr::null_mut(),
        ) != 0
        {
            bail!("{}", take_error(state, top, &ffi));
        }
        (ffi.settop)(state, top);
    }
    Ok(())
}

pub(super) fn call_automation(
    state: LuaState,
    command: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value> {
    let ffi = resolve_ffi()?;
    let name = cstr("DTNEXT_AUTOMATION_CALL")?;
    unsafe {
        let top = (ffi.gettop)(state);
        let result = (|| -> Result<serde_json::Value> {
            if (ffi.checkstack)(state, 512) == 0 {
                bail!("Lua 栈空间不足");
            }
            if (ffi.getglobal)(state, name.as_ptr()) != LUA_TFUNCTION {
                bail!("结构化自动化模块尚未加载；请检查插件加载错误");
            }
            (ffi.pushlstring)(state, command.as_ptr() as *const c_char, command.len());
            push_json(&ffi, state, params);
            let rc = (ffi.pcall)(state, 2, 1, 0, 0, std::ptr::null_mut());
            let mut len = 0usize;
            let ptr = (ffi.tolstring)(state, -1, &mut len);
            if rc != 0 {
                let message = if ptr.is_null() {
                    "Lua 自动化操作失败".into()
                } else {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        ptr as *const u8,
                        len.min(8192),
                    ))
                    .into_owned()
                };
                bail!("{message}");
            }
            if ptr.is_null() {
                bail!("自动化操作没有返回 JSON 字符串");
            }
            if len > crate::plugin::automation::MAX_RESULT {
                bail!("自动化结果超过 1 MiB，请缩小查询范围");
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
            dtnext_json::from_slice(bytes).context("自动化操作返回了无效 JSON")
        })();
        (ffi.settop)(state, top);
        result
    }
}

pub(super) fn exec_on_state(state: LuaState, code: &str, chunk: &str) -> Result<Vec<String>> {
    let ffi = resolve_ffi()?;
    let code_c = CString::new(code).context("Lua 源码里不能包含 NUL 字节")?;
    // 以 `=` 开头才是「文件名式」chunk 名；否则 Lua 会把源码片段本身当名字，
    // 报错信息里就会是一大段 `[string "..."]`。
    let chunk_label = if chunk.starts_with('=') || chunk.starts_with('@') {
        chunk.to_string()
    } else {
        format!("={chunk}")
    };
    let chunk_c = cstr(&chunk_label)?;
    let top = unsafe { (ffi.gettop)(state) };

    let load_rc = unsafe {
        (ffi.load_buffer)(
            state,
            code_c.as_ptr(),
            code.len(),
            chunk_c.as_ptr(),
            std::ptr::null(),
        )
    };
    if load_rc != 0 {
        let err = unsafe { take_error(state, top, &ffi) };
        return Err(anyhow!("Lua 语法错误：{err}"));
    }

    let status = unsafe { (ffi.pcall)(state, 0, LUA_MULTRET, 0, 0, std::ptr::null_mut()) };
    if status != 0 {
        let err = unsafe { take_error(state, top, &ffi) };
        return Err(anyhow!("Lua 运行错误：{err}"));
    }

    // `lua_pcallk` 的返回值是状态码（0 = LUA_OK），不是结果个数；
    // 结果个数要看调用前后的栈顶差。
    let after = unsafe { (ffi.gettop)(state) };
    let count = (after - top).clamp(0, MAX_RESULTS);
    let mut values = Vec::with_capacity(count as usize);
    for i in 0..count {
        let index = top + 1 + i;
        let mut len = 0usize;
        let ptr = unsafe { (ffi.tolstring)(state, index, &mut len) };
        if ptr.is_null() {
            values.push("<非字符串值>".to_string());
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
            values.push(String::from_utf8_lossy(bytes).into_owned());
        }
    }
    unsafe { (ffi.settop)(state, top) };
    Ok(values)
}

pub(super) fn exec_callback(
    state: LuaState,
    slot: usize,
    args: &[CapturedArg; 4],
    captured_ms: u64,
    battle_time: Option<f64>,
) -> Result<Vec<String>> {
    let ffi = resolve_ffi()?;
    let managed = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner())[slot]
        .as_ref()
        .is_some_and(|s| s.managed.contains(&(state as usize)));
    let top = unsafe { (ffi.gettop)(state) };
    unsafe {
        let global = cstr(&format!("DTNEXT_HOOK_{slot}"))?;
        if (ffi.getglobal)(state, global.as_ptr()) != LUA_TFUNCTION {
            (ffi.settop)(state, top);
            return Ok(Vec::new());
        }
        for arg in args {
            match arg {
                CapturedArg::Raw(value) => (ffi.pushinteger)(state, *value as i64),
                CapturedArg::Null if managed => (ffi.pushnil)(state),
                CapturedArg::Null => (ffi.pushinteger)(state, 0),
                CapturedArg::String(None) => (ffi.pushnil)(state),
                CapturedArg::String(Some(text)) => {
                    (ffi.pushlstring)(state, text.as_ptr() as *const c_char, text.len());
                }
                CapturedArg::Object(root) if managed => {
                    if let Err(e) = push_managed(state, (root.ffi.gchandle_target)(root.handle)) {
                        (ffi.settop)(state, top);
                        return Err(e);
                    }
                }
                CapturedArg::Object(root) => (ffi.pushinteger)(
                    state,
                    (root.ffi.gchandle_target)(root.handle) as usize as i64,
                ),
            }
        }
        (ffi.pushinteger)(state, captured_ms as i64);
        let nargs = if let Some(time) = battle_time {
            (ffi.pushnumber)(state, time);
            6
        } else {
            5
        };
        let result = (ffi.pcall)(state, nargs, 0, 0, 0, std::ptr::null_mut());
        if result != 0 {
            return Err(anyhow!(
                "Lua hook 回调失败：{}",
                take_error(state, top, &ffi)
            ));
        }
        (ffi.settop)(state, top);
    }
    Ok(Vec::new())
}

unsafe fn take_error(state: LuaState, top: c_int, ffi: &LuaFfi) -> String {
    let mut len = 0usize;
    let ptr = (ffi.tolstring)(state, -1, &mut len);
    let message = if ptr.is_null() {
        "（错误对象不是字符串，无法读取）".to_string()
    } else {
        let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(bytes).into_owned()
    };
    (ffi.settop)(state, top);
    message
}
