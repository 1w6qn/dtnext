use super::*;

impl<H: Host> Bridge<H> {
    pub(super) fn safe_network(&self, request: &Request) -> Result<serde_json::Value> {
        let action = request.name.as_deref().unwrap_or("safe-status");
        if !matches!(
            action,
            "safe-status" | "safe-start" | "safe-list" | "safe-stop"
        ) {
            bail!("DTNEXT_SAFE_OBSERVATION_V1: invalid safe observation action")
        }
        #[cfg(windows)]
        {
            if action == "safe-start"
                && crate::plugin::safe_observation::policy()
                && !crate::plugin::safe_observation::active()
            {
                crate::runtime::tcp::clear_pending();
                crate::runtime::hgsdk::clear_pending();
            }
            if (action == "safe-list" || action == "safe-stop")
                && crate::plugin::safe_observation::policy()
            {
                if action == "safe-stop" {
                    crate::runtime::tcp::drain_all();
                } else {
                    crate::runtime::tcp::drain();
                }
                crate::runtime::hgsdk::drain();
            }
        }
        crate::plugin::safe_observation::dispatch(
            action,
            &request.args.first().cloned().unwrap_or_else(|| json!({})),
        )
    }

    /// Capture data stays native; plugin lifecycle changes run on the Lua thread.
    pub(super) fn network(&self, request: &Request) -> Result<serde_json::Value> {
        let action = request.name.as_deref().unwrap_or("status");
        if matches!(action, "start" | "stop") {
            #[cfg(any(windows, target_os = "android"))]
            {
                let enabled = action == "start";
                let code = format!(
                    "local m=assert(DTNEXT_MANAGER_READY==1 and DTNEXT_MANAGER,'插件管理器尚未加载'); local ok,err=m:SetEnabled('network-monitor',{enabled}); assert(ok,err); return 'network {action}'"
                );
                crate::runtime::lua::install(true)?;
                let pending = crate::runtime::lua::enqueue_user(code, "network-control".into())?;
                return Ok(json!({"queued":true,"pending":pending,"enabledRequested":enabled}));
            }
            #[cfg(not(any(windows, target_os = "android")))]
            bail!("客户端网络插件需要 Windows 或 Android 游戏运行时");
        }
        if !matches!(action, "status" | "list" | "detail" | "clear" | "export") {
            bail!("未知网络命令：{action}");
        }
        #[cfg(any(windows, target_os = "android"))]
        if action == "clear" {
            crate::runtime::tcp::clear_pending();
            crate::runtime::hgsdk::clear_pending();
        } else {
            crate::runtime::tcp::drain();
            crate::runtime::hgsdk::drain();
        }
        let result = crate::plugin::network::dispatch(
            action,
            request.args.first().cloned().unwrap_or_else(|| json!({})),
        )?;
        #[cfg(any(windows, target_os = "android"))]
        let result = {
            let mut value = result;
            if matches!(action, "status" | "list") {
                value["tcpCapture"] = crate::runtime::tcp::status();
                value["hgsdkCapture"] = crate::runtime::hgsdk::status();
            }
            value
        };
        Ok(result)
    }
}
