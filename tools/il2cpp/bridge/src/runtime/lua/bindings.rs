use super::api::config_result;
use super::slots::{arg_str, hook_signature, HookSlot, LUA_TFUNCTION};
use super::*;

fn main_state(state: LuaState) -> Result<LuaState> {
    let ffi = resolve_ffi()?;
    let top = unsafe { (ffi.gettop)(state) };
    // Lua 5.3 的 registry[1] 为主线程；协程与主线程共享回调的全局环境。
    let main = unsafe {
        (ffi.rawgeti)(state, -1_001_000, 1);
        let main = (ffi.tothread)(state, -1);
        (ffi.settop)(state, top);
        main
    };
    if main.is_null() {
        bail!("无法取得 Lua 主线程");
    }
    Ok(main)
}

fn combat_clock_field() -> Option<usize> {
    let api = api()?;
    let controller = find_class("Torappu.Battle", "BattleController").ok()?;
    let field = find_field(controller, "s_fixedPlayTime").ok()??;
    let fp = find_class("Torappu", "FP").ok()?;
    unsafe {
        let ty = (api.field_get_type)(field);
        if ty.is_null()
            || (api.field_get_flags)(field) & super::super::FIELD_STATIC == 0
            || (api.class_from_type)(ty) != fp
            || (api.class_value_size)(fp, std::ptr::null_mut()) != 8
        {
            return None;
        }
    }
    Some(field as usize)
}

fn register_hook(
    state: LuaState,
    class: Ptr,
    method: &str,
    argc: c_int,
    call_original: bool,
    battle_clock: Option<usize>,
) -> Result<(usize, u64)> {
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    if !environment::running() {
        bail!("Lua 运行时已卸载");
    }
    let state = main_state(state)?;
    if environment::identity().state != state as usize {
        bail!("非当前 Lua 宿主不能注册回调");
    }
    let (code, kinds) = hook_signature(class, method, argc, call_original)?;
    let mut slots = HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let existing = slots
        .iter()
        .position(|slot| slot.as_ref().is_some_and(|slot| slot.code == code));
    let slot = existing
        .or_else(|| slots.iter().position(Option::is_none))
        .context("Lua trace hook 槽位已用完（最多 32 个不同目标，重载复用原槽）")?;
    if super::super::trace_hook_is_installed(code as u64)
        && !super::super::trace_hook_matches(code as u64, SLOT_DISPATCHERS[slot])
    {
        bail!("目标方法已由其他原生 hook 占用");
    }
    if slots[slot].as_ref().is_some_and(|slot| slot.kinds != kinds) {
        bail!("共享方法入口的参数类型不一致，不能安全复用 trace hook");
    }
    let installed = install_static4_trace_hook(
        class,
        method,
        argc,
        SLOT_DISPATCHERS[slot],
        call_original,
        "lua-plugin",
    )?
    .context("找不到 trace hook 目标方法")?;
    let meta = slots[slot].get_or_insert_with(|| HookSlot {
        filter_log: method == "CallLogCallback" && argc == 4,
        filter_battle: method == "_PostWithProperNetworkUtil" && argc == 7,
        battle_clock,
        code,
        kinds,
        bindings: HashMap::new(),
        managed: std::collections::HashSet::new(),
    });
    meta.bindings
        .insert(state as usize, BINDING_ID.fetch_add(1, Ordering::SeqCst));
    Ok((slot, installed))
}

pub(super) unsafe extern "C" fn api_trace_hook(state: LuaState) -> c_int {
    let ffi = match resolve_ffi() {
        Ok(ffi) => ffi,
        Err(_) => return 0,
    };
    let (Some(namespace), Some(class_name), Some(method)) = (
        arg_str(&ffi, state, 1),
        arg_str(&ffi, state, 2),
        arg_str(&ffi, state, 3),
    ) else {
        (ffi.pushnil)(state);
        return 1;
    };
    let argc = arg_int(&ffi, state, 4).unwrap_or(0) as c_int;
    let call_original = (ffi.toboolean)(state, 5) != 0;
    if (ffi.lua_type)(state, 6) != LUA_TFUNCTION {
        (ffi.pushnil)(state);
        return 1;
    }
    let Ok(class) = find_class(&namespace, &class_name) else {
        (ffi.pushnil)(state);
        return 1;
    };
    let combat_event = namespace == "Torappu.Battle"
        && matches!(
            (class_name.as_str(), method.as_str(), argc),
            ("BattleLogger", "LogModifier", 1)
                | ("BattleController", "StartGame" | "OnDestroy", 0)
                | (
                    "Character",
                    "OnSkillStart" | "OnSkillFinish" | "OnToggleSkillStart" | "OnSkillRetriggered",
                    0
                )
                | ("Character", "OnFinish", 1)
                | ("Entity", "OnTargetKilled", 1)
        );
    let battle_clock = (cfg!(windows) && combat_event)
        .then(combat_clock_field)
        .flatten();
    match register_hook(state, class, &method, argc, call_original, battle_clock) {
        Ok((slot, code)) => {
            let owner = main_state(state).unwrap_or(state) as usize;
            let mut slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
            let meta = slots[slot].as_mut().unwrap();
            if (ffi.toboolean)(state, 7) != 0 {
                meta.managed.insert(owner);
            } else {
                meta.managed.remove(&owner);
            }
            let global = format!("DTNEXT_HOOK_{slot}\0");
            (ffi.pushvalue)(state, 6);
            (ffi.setglobal)(state, global.as_ptr() as *const c_char);
            (ffi.pushinteger)(state, code as i64);
            1
        }
        Err(err) => {
            emit("error", format!("安装 trace hook 失败：{err:#}"));
            (ffi.pushnil)(state);
            let error = format!("{err:#}");
            (ffi.pushlstring)(state, error.as_ptr() as *const c_char, error.len());
            2
        }
    }
}

pub(super) unsafe extern "C" fn api_trace_unhook(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<bool> {
        let _control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
        let code = arg_int(&ffi, state, 1).context("需要 hook 地址")? as u64;
        let owner = main_state(state)? as usize;
        let mut slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        let Some((index, meta)) = slots
            .iter_mut()
            .enumerate()
            .find_map(|(i, s)| s.as_mut().filter(|s| s.code as u64 == code).map(|s| (i, s)))
        else {
            return Ok(false);
        };
        if !super::super::trace_hook_matches(code, SLOT_DISPATCHERS[index]) {
            return Ok(false);
        }
        let Some(&binding) = meta.bindings.get(&owner) else {
            return Ok(false);
        };
        if meta.bindings.len() == 1 {
            unhook_trace_hook(code)?;
        }
        meta.bindings.remove(&owner);
        meta.managed.remove(&owner);
        drop(slots);
        queue::retire_callbacks(index, owner, binding);
        let name = cstr(&format!("DTNEXT_HOOK_{index}"))?;
        (ffi.pushnil)(state);
        (ffi.setglobal)(state, name.as_ptr());
        Ok(true)
    })();
    config_result(state, result.map(serde_json::Value::Bool))
}
