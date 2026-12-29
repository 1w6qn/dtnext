use super::bindings::{api_trace_hook, api_trace_unhook};
use super::slots::{arg_str, LUA_TSTRING};
use super::*;

unsafe extern "C" fn api_find_class(state: LuaState) -> c_int {
    let ffi = match resolve_ffi() {
        Ok(ffi) => ffi,
        Err(_) => return 0,
    };
    let Some(namespace) = arg_str(&ffi, state, 1) else {
        return 0;
    };
    let Some(name) = arg_str(&ffi, state, 2) else {
        return 0;
    };
    match find_class(&namespace, &name) {
        Ok(ptr) if !ptr.is_null() => (ffi.pushinteger)(state, ptr as usize as i64),
        _ => (ffi.pushnil)(state),
    }
    1
}

unsafe extern "C" fn api_string(state: LuaState) -> c_int {
    let ffi = match resolve_ffi() {
        Ok(ffi) => ffi,
        Err(_) => return 0,
    };
    if (ffi.lua_type)(state, 1) == LUA_TSTRING {
        (ffi.pushvalue)(state, 1);
        return 1;
    }
    let Some(raw) = arg_int(&ffi, state, 1) else {
        (ffi.pushnil)(state);
        return 1;
    };
    let ptr = raw as usize as Ptr;
    if ptr.is_null() {
        (ffi.pushnil)(state);
        return 1;
    }
    match super::super::api().and_then(|api| super::super::read_string_with_api(&api, ptr)) {
        Some(text) => {
            (ffi.pushlstring)(state, text.as_ptr() as *const c_char, text.len());
        }
        None => {
            (ffi.pushnil)(state);
        }
    }
    1
}

unsafe extern "C" fn api_emit(state: LuaState) -> c_int {
    let ffi = match resolve_ffi() {
        Ok(ffi) => ffi,
        Err(_) => return 0,
    };
    let plugin = arg_str(&ffi, state, 1).unwrap_or_else(|| "lua-plugin".to_string());
    let kind = arg_str(&ffi, state, 2).unwrap_or_else(|| "log".to_string());
    let text = arg_str(&ffi, state, 3).unwrap_or_default();
    if let Some(host) = crate::plugin::global() {
        host.emit(&plugin, &kind, &text);
    }
    0
}

pub(super) unsafe fn push_json(ffi: &LuaFfi, state: LuaState, value: &serde_json::Value) {
    match value {
        serde_json::Value::Bool(b) => (ffi.pushboolean)(state, *b as c_int),
        serde_json::Value::Number(n) => {
            if let Some(n) = n.as_i64() {
                (ffi.pushinteger)(state, n);
            } else {
                (ffi.pushnumber)(state, n.as_f64().unwrap_or(0.0));
            }
        }
        serde_json::Value::String(s) => {
            (ffi.pushlstring)(state, s.as_ptr() as *const c_char, s.len());
        }
        serde_json::Value::Object(map) => {
            (ffi.createtable)(state, 0, map.len() as c_int);
            for (key, value) in map {
                push_json(ffi, state, value);
                if let Ok(key) = cstr(key) {
                    (ffi.setfield)(state, -2, key.as_ptr());
                }
            }
        }
        serde_json::Value::Array(items) => {
            (ffi.createtable)(state, items.len() as c_int, 0);
            for (i, item) in items.iter().enumerate() {
                push_json(ffi, state, item);
                (ffi.rawseti)(state, -2, i as i64 + 1);
            }
        }
        _ => (ffi.pushnil)(state),
    }
}

pub(super) unsafe fn config_result(state: LuaState, result: Result<serde_json::Value>) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    match result {
        Ok(value) => {
            push_json(&ffi, state, &value);
            1
        }
        Err(e) => {
            (ffi.pushnil)(state);
            let s = format!("{e:#}");
            (ffi.pushlstring)(state, s.as_ptr() as *const c_char, s.len());
            2
        }
    }
}

unsafe extern "C" fn api_config_get(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let (data, error) = crate::plugin::config::snapshot();
    push_json(&ffi, state, &data);
    if let Some(error) = error {
        (ffi.pushlstring)(state, error.as_ptr() as *const c_char, error.len());
    } else {
        (ffi.pushnil)(state);
    }
    push_json(&ffi, state, &crate::plugin::config::describe_schema());
    3
}

unsafe extern "C" fn api_config_set(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| {
        let id = arg_str(&ffi, state, 1).context("需要插件 ID")?;
        let key = arg_str(&ffi, state, 2).context("需要配置键")?;
        let value = match (ffi.lua_type)(state, 3) {
            1 => serde_json::Value::Bool((ffi.toboolean)(state, 3) != 0),
            3 => serde_json::Value::from(arg_int(&ffi, state, 3).context("需要整数")?),
            4 => serde_json::Value::String(arg_str(&ffi, state, 3).context("需要字符串")?),
            _ => bail!("仅支持布尔、整数和字符串配置"),
        };
        crate::plugin::config::set(&id, &key, value)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_config_reset(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    config_result(
        state,
        arg_str(&ffi, state, 1)
            .context("需要插件 ID")
            .and_then(|id| crate::plugin::config::reset(&id)),
    )
}

unsafe extern "C" fn api_monotonic(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    (ffi.pushnumber)(state, scheduler::monotonic_seconds());
    1
}

unsafe extern "C" fn api_metrics(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    push_json(&ffi, state, &diagnostics::metrics());
    1
}

unsafe extern "C" fn api_frame_enabled(state: LuaState) -> c_int {
    if let Ok(ffi) = resolve_ffi() {
        scheduler::enable_frames((ffi.toboolean)(state, 1) != 0);
    }
    0
}

unsafe extern "C" fn api_input(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    push_json(&ffi, state, &crate::plugin::overlay::battle_input());
    1
}

unsafe extern "C" fn api_record(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        use crate::plugin::recording;
        let action = arg_str(&ffi, state, 1).context("需要记录命令")?;
        let stronghold = action.starts_with("stronghold-");
        let writer = if stronghold {
            recording::stronghold()
        } else {
            recording::global()
        };
        match action
            .strip_prefix("stronghold-")
            .unwrap_or(action.as_str())
        {
            "open" if stronghold => writer.open_stronghold(),
            "open" => writer.open(recording::directory()),
            "line" => {
                writer.line(
                    arg_int(&ffi, state, 2).context("需要会话 ID")? as u64,
                    arg_str(&ffi, state, 3).context("需要 JSON 行")?,
                )?;
                Ok(true.into())
            }
            "close" => {
                writer.close(arg_int(&ffi, state, 2).context("需要会话 ID")? as u64)?;
                Ok(true.into())
            }
            "status" => Ok(writer.status()),
            _ => bail!("未知记录命令"),
        }
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_battle_video(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| {
        use crate::plugin::battle_video;
        let action = arg_str(&ffi, state, 1).context("需要视频命令")?;
        let number = |index| arg_int(&ffi, state, index).context("缺少视频参数");
        match action.as_str() {
            "open" => battle_video::open(u16::try_from(number(2)?)?, u16::try_from(number(3)?)?),
            "frame" | "frame64" => {
                let id = u64::try_from(number(2)?)?;
                let slot = u32::try_from(number(3)?)?;
                anyhow::ensure!((ffi.lua_type)(state, 4) == LUA_TSTRING, "需要 JPEG 字节串");
                let mut len = 0;
                let ptr = (ffi.tolstring)(state, 4, &mut len);
                let max = if action == "frame64" {
                    700 * 1024
                } else {
                    512 * 1024
                };
                anyhow::ensure!(!ptr.is_null() && len <= max, "JPEG 帧超过预算");
                let bytes = std::slice::from_raw_parts(ptr.cast(), len);
                if action == "frame64" {
                    use base64::{Engine as _, engine::general_purpose::STANDARD};
                    battle_video::frame(id, slot, &STANDARD.decode(bytes)?)
                } else {
                    battle_video::frame(id, slot, bytes)
                }
            }
            "ready" => battle_video::ready(u64::try_from(number(2)?)?),
            "close" => battle_video::close(u64::try_from(number(2)?)?),
            "status" => Ok(battle_video::status()),
            _ => bail!("未知视频命令"),
        }
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_json_decode(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    config_result(
        state,
        (|| {
            let text = arg_str(&ffi, state, 1).context("需要 JSON")?;
            if text.len() > 512 * 1024 {
                bail!("JSON 超限");
            }
            if (ffi.checkstack)(state, 256) == 0 {
                bail!("Lua 栈空间不足");
            }
            Ok(dtnext_json::from_str(&text)?)
        })(),
    )
}

unsafe extern "C" fn api_copilot_import(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        let action = arg_str(&ffi, state, 1).context("需要 MAA 导入操作")?;
        let payload = arg_str(&ffi, state, 2).unwrap_or_else(|| "{}".to_owned());
        if payload.len() > 3 * 1024 * 1024 {
            bail!("MAA 导入参数超限");
        }
        if (ffi.checkstack)(state, 256) == 0 {
            bail!("Lua 栈空间不足");
        }
        crate::plugin::copilot_import::dispatch(&action, dtnext_json::from_str(&payload)?)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_network(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        let action = arg_str(&ffi, state, 1).context("需要网络命令")?;
        let payload = arg_str(&ffi, state, 2).unwrap_or_else(|| "{}".into());
        if payload.len() > 512 * 1024 {
            bail!("网络记录超限");
        }
        let payload = dtnext_json::from_str(&payload)?;
        if action == "clear" {
            super::super::tcp::clear_pending();
            super::super::hgsdk::clear_pending();
        } else {
            super::super::tcp::drain();
            if action != "start" {
                super::super::hgsdk::drain();
            }
        }
        let mut result = crate::plugin::network::dispatch(&action, payload)?;
        if action == "start" {
            super::super::hgsdk::drain();
        }
        if matches!(action.as_str(), "status" | "list") {
            result["hgsdkCapture"] = super::super::hgsdk::status();
        }
        Ok(result)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_tcp_capture(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        let action = arg_str(&ffi, state, 1).context("需要 TCP 采集命令")?;
        let payload = arg_str(&ffi, state, 2).unwrap_or_else(|| "{}".into());
        if payload.len() > 4096 {
            bail!("TCP 采集配置超限");
        }
        super::super::tcp::dispatch(&action, dtnext_json::from_str(&payload)?)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_hgsdk_capture(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        let action = arg_str(&ffi, state, 1).context("需要 HGSDK 采集命令")?;
        let payload = arg_str(&ffi, state, 2).unwrap_or_else(|| "{}".into());
        if payload.len() > 4096 {
            bail!("HGSDK 采集配置超限");
        }
        super::super::hgsdk::dispatch(&action, dtnext_json::from_str(&payload)?)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_hotkeys(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<serde_json::Value> {
        let action = arg_str(&ffi, state, 1).context("需要快捷键操作")?;
        let payload = arg_str(&ffi, state, 2).unwrap_or_else(|| "{}".to_owned());
        if payload.len() > 4096 {
            bail!("快捷键参数超限");
        }
        if (ffi.checkstack)(state, 256) == 0 {
            bail!("Lua 栈空间不足");
        }
        crate::plugin::hotkeys::dispatch(&action, dtnext_json::from_str(&payload)?)
    })();
    config_result(state, result)
}

unsafe extern "C" fn api_capabilities(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    push_json(&ffi, state, &crate::android::capabilities());
    1
}

/// 确认宿主归属后注册当前运行时代的 API 和配置。
pub(super) fn register_api(state: LuaState) -> Result<()> {
    let ffi = resolve_ffi()?;
    unsafe {
        (ffi.createtable)(state, 0, 4);
        let funcs: [(&str, unsafe extern "C" fn(LuaState) -> c_int); 21] = [
            ("trace_hook", api_trace_hook),
            ("string", api_string),
            ("emit", api_emit),
            ("find_class", api_find_class),
            ("config_get", api_config_get),
            ("config_set", api_config_set),
            ("config_reset", api_config_reset),
            ("trace_unhook", api_trace_unhook),
            ("metrics", api_metrics),
            ("monotonic", api_monotonic),
            ("frame_enabled", api_frame_enabled),
            ("input", api_input),
            ("record", api_record),
            ("battle_video", api_battle_video),
            ("network", api_network),
            ("tcp_capture", api_tcp_capture),
            ("hgsdk_capture", api_hgsdk_capture),
            ("json_decode", api_json_decode),
            ("copilot_import", api_copilot_import),
            ("hotkeys", api_hotkeys),
            ("capabilities", api_capabilities),
        ];
        for (name, func) in funcs {
            let name = cstr(name)?;
            (ffi.pushcclosure)(state, func, 0);
            (ffi.setfield)(state, -2, name.as_ptr());
        }
        let table = cstr("dtnext")?;
        (ffi.setglobal)(state, table.as_ptr());

        let platform = if cfg!(target_os = "android") {
            "android"
        } else {
            "windows"
        };
        (ffi.pushlstring)(state, platform.as_ptr().cast(), platform.len());
        (ffi.setglobal)(state, cstr("DTNEXT_PLATFORM")?.as_ptr());

        (ffi.createtable)(state, 0, 1);
        let skip_original = std::env::var_os("DTNEXT_TRACE_SKIP_ORIGINAL").is_some();
        (ffi.pushboolean)(state, skip_original as c_int);
        (ffi.setfield)(state, -2, cstr("skipOriginal")?.as_ptr());
        let config = cstr("DTNEXT_CONFIG")?;
        (ffi.setglobal)(state, config.as_ptr());
    }
    Ok(())
}
