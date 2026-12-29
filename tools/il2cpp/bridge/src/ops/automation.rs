use super::*;

impl<H: Host> Bridge<H> {
    pub(super) fn automation(&self, request: &Request) -> Result<serde_json::Value> {
        if request.args.len() != 1 {
            bail!("automation 需要唯一的参数对象");
        }
        let action = request
            .name
            .as_deref()
            .context("automation 缺少 name（submit/status/cancel）")?;
        let payload = request.args[0].clone();
        #[cfg(any(windows, target_os = "android"))]
        {
            crate::runtime::lua::automation(action, payload)
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = (action, payload);
            bail!("结构化游戏自动化需要 Windows 或 Android 游戏运行时")
        }
    }

    /// Run immediately only in a standalone host; otherwise queue on the Lua thread.
    pub(super) fn lua_eval(&self, request: &Request) -> Result<serde_json::Value> {
        let code = request.code.clone().context("lua_eval 缺少 code")?;
        if code.trim().is_empty() {
            bail!("lua_eval 的 code 是空的");
        }
        let chunk = request
            .chunk
            .clone()
            .unwrap_or_else(|| "dtnext-lua".to_string());
        #[cfg(any(windows, target_os = "android"))]
        {
            if request.now.unwrap_or(false) {
                let env = request.object.unwrap_or(0) as *mut std::ffi::c_void;
                let results = crate::runtime::lua::eval_now(env, &code, &chunk)?;
                return Ok(json!({
                    "mode": "now",
                    "executed": true,
                    "results": results,
                }));
            }
            let hook = crate::runtime::lua::install(true)?;
            let pending = crate::runtime::lua::enqueue_user(code, chunk)?;
            Ok(json!({
                "mode": "queued",
                "queued": true,
                "pending": pending,
                "hookCode": hook.map(|code| format!("{code:#x}")),
            }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = (code, chunk);
            bail!("Lua 注入需要 Windows 或 Android 游戏运行时")
        }
    }

    pub(super) fn lua_status(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let status = crate::runtime::lua::status();
            Ok(json!({
                "installed": status.installed,
                "uninstalling": status.uninstalling,
                "hookCode": format!("{:#x}", status.hook_code),
                "luaEnv": format!("{:#x}", status.env),
                "luaState": format!("{:#x}", status.state),
                "executed": status.executed,
                "ticks": status.ticks,
                "failed": status.failed,
                "pending": status.pending,
                "dropped": status.dropped,
                "lastError": status.last_error,
            }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("Lua 注入需要 Windows 或 Android 游戏运行时")
        }
    }

    pub(super) fn lua_uninstall(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let restored = crate::runtime::lua::uninstall()?;
            Ok(json!({ "restored": restored }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("Lua 注入需要 Windows 或 Android 游戏运行时")
        }
    }

    pub(super) fn overlay(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let status = crate::plugin::overlay::status();
            Ok(json!({
                "enabled": status.enabled,
                "fed": status.fed,
                "pulses": status.pulses,
                "script": "lua/ui/overlay.lua",
                "error": status.error,
            }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("叠加层需要 Windows 或 Android 游戏运行时")
        }
    }

    /// 让游戏内叠加层显示/隐藏（等价于在游戏里按 F8）。
    pub(super) fn overlay_toggle(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            crate::plugin::overlay::toggle()?;
            Ok(json!({ "queued": true }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("叠加层需要 Windows 或 Android 游戏运行时")
        }
    }

    /// 清空游戏内叠加层的日志。
    pub(super) fn overlay_clear(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            crate::plugin::overlay::clear()?;
            Ok(json!({ "queued": true }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("叠加层需要 Windows 或 Android 游戏运行时")
        }
    }
}
