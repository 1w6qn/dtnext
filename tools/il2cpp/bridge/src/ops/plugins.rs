use super::*;

impl<H: Host> Bridge<H> {
    pub(super) fn plugin_lifecycle(&self, request: &Request) -> Result<serde_json::Value> {
        use crate::plugin::catalog::{catalog_call, local_call};
        let code = match request.op.as_str() {
            "plugin_sync" => {
                if request.args.len() != 1 {
                    bail!("plugin_sync requires the locally pinned key");
                }
                let pin: [u8; 32] = serde_json::from_value(request.args[0].clone())?;
                catalog_call(
                    request
                        .code
                        .as_deref()
                        .context("missing catalog envelope")?
                        .as_bytes(),
                    pin,
                )?
            }
            "plugin_unload" | "plugin_reload" => {
                let id = request.name.as_deref().context("missing plugin id")?;
                if request.code.is_some() {
                    bail!("local reload requires a Lua package, not raw source");
                }
                match (request.op.as_str(), request.args.as_slice()) {
                    ("plugin_reload", [bundle]) => {
                        let bundle: crate::plugin::lua_package::Bundle =
                            serde_json::from_value(bundle.clone())
                                .context("invalid local Lua package bundle")?;
                        bundle.reload_call(id)?
                    }
                    ("plugin_reload", []) => local_call(id, false)?,
                    ("plugin_unload", []) => local_call(id, true)?,
                    _ => bail!("invalid Lua plugin lifecycle arguments"),
                }
            }
            _ => unreachable!("only plugin request modes"),
        };
        #[cfg(any(windows, target_os = "android"))]
        {
            crate::runtime::lua::install(true)?;
            let pending = crate::runtime::lua::enqueue_user(code, request.op.clone())?;
            Ok(json!({"queued":true,"pending":pending}))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = code;
            bail!("plugin activation requires the Windows or Android game runtime")
        }
    }

    /// 列出已加载插件（内置 + 动态）。
    pub(super) fn plugins(&self) -> Result<serde_json::Value> {
        let host = crate::plugin::global().context("插件系统未启动（桥没有初始化插件宿主）")?;
        let list: Vec<serde_json::Value> = host
            .plugin_list()
            .into_iter()
            .map(|(name, kind, _)| json!({ "name": name, "kind": kind }))
            .collect();
        Ok(json!({
            "sampledAtMs": sampled_at_ms(),
            "bridgeVersion": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
            "plugins": list,
            "count": list.len(),
            "eventCapacity": host.event_capacity(),
        }))
    }

    /// 读取插件事件环：`limit`/`since`/`name`（按插件）/`kind` 过滤。
    pub(super) fn events(&self, request: &Request) -> Result<serde_json::Value> {
        let host = crate::plugin::global().context("插件系统未启动（桥没有初始化插件宿主）")?;
        let filter = crate::plugin::EventFilter {
            limit: request.limit.map(|value| value as usize),
            since: request.since,
            plugin: request.name.clone(),
            kind: request.kind.clone(),
        };
        let (events, last_seq, dropped, emitted) = host.events(filter);
        Ok(json!({
            "events": events,
            "count": events.len(),
            "lastSeq": last_seq,
            "dropped": dropped,
            "emitted": emitted,
        }))
    }
}
