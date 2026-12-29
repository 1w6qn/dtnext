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
        include_str!("../../../lua/runtime/plugins/bootstrap.lua"),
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
