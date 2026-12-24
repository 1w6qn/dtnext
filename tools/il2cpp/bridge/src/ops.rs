use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::host::{FieldInfo, Host, TypeKind};
use crate::protocol::{parse_hex_u64, Request, Response};

fn sampled_at_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
}

pub struct Bridge<H: Host> {
    host: H,
    started: Instant,
    requests: u64,
}

impl<H: Host> Bridge<H> {
    pub fn new(host: H) -> Bridge<H> {
        Bridge {
            host,
            started: Instant::now(),
            requests: 0,
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn handle_line(&mut self, line: &str) -> String {
        let line = line.trim();
        if line.is_empty() {
            return Response::err(0, "空请求").to_line();
        }
        self.requests += 1;
        let response = match Request::from_line(line) {
            Ok(request) => {
                let id = request.id;
                match self.dispatch(&request) {
                    Ok(data) => Response::ok(id, data),
                    Err(err) => Response::err(id, format!("{err:#}")),
                }
            }
            Err(err) => Response::err(0, format!("{err:#}")),
        };
        response.to_line()
    }

    fn dispatch(&self, request: &Request) -> Result<serde_json::Value> {
        match request.op.as_str() {
            "ping" => Ok(json!({ "pong": true })),
            "help" => Ok(json!({
                "ops": [
                    "ping", "info", "find_class", "fields", "find_field",
                    "read_field", "write_field", "find_method", "invoke",
                    "read_string", "object_new", "string_new",
                    "hook_method", "unhook_method", "hook_capture", "captured",
                    "read_object", "plugins", "events", "enemy_hp", "enemy_hp_uninstall",
                    "lua_eval", "lua_status", "lua_uninstall", "trace_hooks", "trace_unhook_all",
                    "overlay", "overlay_toggle", "overlay_clear", "network", "automation",
                    "plugin_reload", "plugin_unload", "plugin_sync",
                ]
            })),
            "info" => {
                let info = self.host.info();
                Ok(json!({
                    "sampledAtMs": sampled_at_ms(),
                    "bridgeVersion": env!("CARGO_PKG_VERSION"),
                    "gameAssemblyBase": format!("{:#x}", info.game_assembly_base),
                    "apiCount": info.api_count,
                    "domainReady": info.domain_ready,
                    "detail": info.detail,
                    "capabilities": crate::android::capabilities(),
                    "android": crate::android::startup_status(),
                    "requests": self.requests,
                    "uptimeMs": self.started.elapsed().as_millis() as u64,
                }))
            }
            "find_class" => self.find_class(request),
            "plugins" => self.plugins(),
            "plugin_reload" | "plugin_unload" | "plugin_sync" => self.plugin_lifecycle(request),
            "events" => self.events(request),
            "fields" => self.fields(request),
            "find_field" => self.find_field(request),
            "read_field" => self.read_field(request),
            "write_field" => self.write_field(request),
            "find_method" => self.find_method(request),
            "invoke" => self.invoke(request),
            "read_string" => self.read_string(request),
            "object_new" => self.object_new(request),
            "string_new" => self.string_new(request),
            "hook_method" => self.hook_method(request),
            "unhook_method" => self.unhook_method(request),
            "hook_capture" => self.hook_capture(request),
            "captured" => self.captured(),
            "read_object" => self.read_object(request),
            "enemy_hp" => self.enemy_hp(true),
            "enemy_hp_uninstall" => self.enemy_hp(false),
            "lua_eval" => self.lua_eval(request),
            "lua_status" => self.lua_status(),
            "lua_uninstall" => self.lua_uninstall(),
            "trace_hooks" => self.trace_hooks(),
            "trace_unhook_all" => self.trace_unhook_all(),
            "overlay" => self.overlay(),
            "overlay_toggle" => self.overlay_toggle(),
            "overlay_clear" => self.overlay_clear(),
            "network" => self.network(request),
            "safe_network" => self.safe_network(request),
            "automation" => self.automation(request),
            other => bail!("未知操作：{other}（用 help 列全部）"),
        }
    }

    fn automation(&self, request: &Request) -> Result<serde_json::Value> {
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

    fn safe_network(&self, request: &Request) -> Result<serde_json::Value> {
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
    fn network(&self, request: &Request) -> Result<serde_json::Value> {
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

    /// Run immediately only in a standalone host; otherwise queue on the Lua thread.
    fn lua_eval(&self, request: &Request) -> Result<serde_json::Value> {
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

    fn lua_status(&self) -> Result<serde_json::Value> {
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

    fn lua_uninstall(&self) -> Result<serde_json::Value> {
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

    fn overlay(&self) -> Result<serde_json::Value> {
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
    fn overlay_toggle(&self) -> Result<serde_json::Value> {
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
    fn overlay_clear(&self) -> Result<serde_json::Value> {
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

    /// 列出当前同时生效的 trace hook（不同插件各自独立登记）。
    fn trace_hooks(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let hooks = crate::runtime::trace_hooks();
            let items: Vec<serde_json::Value> = hooks
                .iter()
                .map(|hook| {
                    json!({
                        "code": format!("{:#x}", hook.code),
                        "label": hook.label,
                        "trampoline": format!("{:#x}", hook.trampoline),
                        "originalBytes": hook.original_bytes,
                        "callOriginal": hook.call_original,
                    })
                })
                .collect();
            Ok(json!({ "count": items.len(), "hooks": items }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("trace hook 需要 Windows 或 Android 游戏运行时")
        }
    }

    /// 摘掉全部 trace hook（恢复所有被覆盖的方法入口字节）。
    fn trace_unhook_all(&self) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let restored = crate::runtime::unhook_all_trace_hooks();
            crate::runtime::clear_captured();
            Ok(json!({ "restored": restored }))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            bail!("trace hook 需要 Windows 或 Android 游戏运行时")
        }
    }

    fn class_arg(&self, request: &Request) -> Result<u64> {
        request.class.context("缺少 class 指针")
    }

    fn plugin_lifecycle(&self, request: &Request) -> Result<serde_json::Value> {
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
    fn plugins(&self) -> Result<serde_json::Value> {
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
    fn events(&self, request: &Request) -> Result<serde_json::Value> {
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

    fn find_class(&self, request: &Request) -> Result<serde_json::Value> {
        let name = request.name.as_deref().context("缺少 name（类型名）")?;
        let namespace = request.namespace.as_deref().unwrap_or("");
        let image = request.image.as_deref();
        match self.host.find_class(image, namespace, name)? {
            Some(class) => Ok(json!({
                "class": format!("{class:#x}"),
                "namespace": namespace,
                "name": name,
            })),
            None => bail!("找不到类型 {namespace}.{name}（image={image:?}）"),
        }
    }

    fn fields(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let fields = self.host.list_fields(class)?;
        Ok(json!({
            "class": format!("{class:#x}"),
            "count": fields.len(),
            "fields": fields.iter().map(field_json).collect::<Vec<_>>(),
        }))
    }

    fn find_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        match self.host.find_field(class, field)? {
            Some((pointer, info)) => {
                let mut value = field_json(&info);
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("pointer".into(), json!(format!("{pointer:#x}")));
                }
                Ok(value)
            }
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    fn read_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        match self.host.read_field(class, field, request.object)? {
            Some(value) => {
                let mut out = json!({
                    "class": format!("{class:#x}"),
                    "field": field,
                    "static": request.object.is_none(),
                    "kind": value.kind,
                    "bytes": hex_encode(&value.bytes),
                    "size": value.bytes.len(),
                });
                if let Some(text) = value.text {
                    out["value"] = json!(text);
                }
                if let Some(object) = value.object {
                    out["object"] = json!(format!("{object:#x}"));
                }
                Ok(out)
            }
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    fn write_field(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let field = request.field.as_deref().context("缺少 field")?;
        let hex = request.hex.as_deref().context("缺少 hex（十六进制字节）")?;
        let bytes = hex_decode(hex)?;
        match self
            .host
            .write_field(class, field, request.object, &bytes)?
        {
            Some(written) => Ok(json!({
                "class": format!("{class:#x}"),
                "field": field,
                "static": request.object.is_none(),
                "written": written,
            })),
            None => bail!("类 {class:#x} 上找不到字段 {field}"),
        }
    }

    fn find_method(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let argc = request.argc.unwrap_or(0);
        match self.host.find_method(class, method, argc)? {
            Some(info) => Ok(json!({
                "class": format!("{class:#x}"),
                "method": info.name,
                "paramCount": info.param_count,
                "pointer": format!("{:#x}", info.pointer),
                "static": info.is_static,
            })),
            None => bail!("类 {class:#x} 上找不到方法 {method}/{argc}"),
        }
    }

    fn invoke(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let args = request.parse_args()?;
        let argc = request.argc.unwrap_or(args.len() as i32);
        match self
            .host
            .invoke(class, method, argc, request.object, &args)?
        {
            Some(result) => {
                let mut out = json!({
                    "class": format!("{class:#x}"),
                    "method": method,
                    "static": request.object.is_none(),
                });
                if let Some(object) = result.object {
                    out["object"] = json!(format!("{object:#x}"));
                }
                if let Some(text) = result.text {
                    out["value"] = json!(text);
                }
                if let Some(exception) = result.exception {
                    bail!("调用 {method} 抛出托管异常：{exception}");
                }
                Ok(out)
            }
            None => bail!("类 {class:#x} 上找不到方法 {method}/{argc}"),
        }
    }

    fn read_string(&self, request: &Request) -> Result<serde_json::Value> {
        let object = request
            .object
            .or(request.class)
            .context("缺少 object 指针")?;
        let text = self.host.read_string(object)?;
        Ok(json!({ "object": format!("{object:#x}"), "value": text }))
    }

    fn object_new(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let object = self.host.new_object(class)?;
        Ok(json!({
            "class": format!("{class:#x}"),
            "object": format!("{object:#x}"),
        }))
    }

    fn string_new(&self, request: &Request) -> Result<serde_json::Value> {
        // `string_new` 用 `name` 字段承载文本（缺省空串）。
        let text = request.name.as_deref().unwrap_or("");
        let object = self.host.new_string(text)?;
        Ok(json!({
            "text": text,
            "object": format!("{object:#x}"),
        }))
    }

    fn hook_method(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let argc = request.argc.unwrap_or(0);
        let text = request.name.as_deref().unwrap_or("");
        let call_original = request.call_original.unwrap_or(false);
        match self
            .host
            .hook_method(class, method, argc, text, call_original)?
        {
            Some(code) => Ok(json!({
                "class": format!("{class:#x}"),
                "method": method,
                "argc": argc,
                "code": format!("{code:#x}"),
                "returns": text,
                "callOriginal": call_original,
            })),
            None => bail!("宿主不支持 hook_method，或类 {class:#x} 上找不到方法 {method}/{argc}"),
        }
    }

    fn unhook_method(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let argc = request.argc.unwrap_or(0);
        let restored = self.host.unhook_method(class, method, argc)?;
        if !restored {
            bail!("方法 {method}/{argc} 没有被 hook 过（或找不到）");
        }
        Ok(json!({
            "class": format!("{class:#x}"),
            "method": method,
            "restored": true,
        }))
    }

    /// 在实例方法上装 trace hook，只捕获 `this` 指针（适合找没有静态引用的单例对象）。
    fn hook_capture(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let method = request.method.as_deref().context("缺少 method")?;
        let argc = request.argc.unwrap_or(-1);
        let call_original = request.call_original.unwrap_or(true);
        match crate::runtime::hook_capture_this(
            class as *mut std::ffi::c_void,
            method,
            argc,
            call_original,
        )? {
            Some(code) => {
                crate::runtime::clear_captured();
                Ok(json!({
                    "class": format!("{class:#x}"),
                    "method": method,
                    "argc": argc,
                    "code": format!("{code:#x}"),
                    "callOriginal": call_original,
                    "hint": "等游戏调用该实例方法后，用 captured 取 this；再用 read_field --object <地址> 读字段",
                }))
            }
            None => bail!("找不到方法 {method}(argc={argc})"),
        }
    }

    /// 最近一次捕获到的实例指针（`hook_capture` 用）。
    fn captured(&self) -> Result<serde_json::Value> {
        let (address, hits) = crate::runtime::captured_this();
        Ok(json!({
            "address": format!("{address:#x}"),
            "hits": hits,
        }))
    }

    /// 读一个对象的全部字段（标量给值、字符串给文本、引用给指针）。
    ///
    /// 典型用法：`hook_capture` 拿到 `PlayerData` 实例后，一次读出 30 个字段；
    /// 再把 `m_data` 的指针传给下一条 `read_object` 读 `PlayerDataModel`。
    fn read_object(&self, request: &Request) -> Result<serde_json::Value> {
        let class = self.class_arg(request)?;
        let object = request.object;
        let fields = self.host.list_fields(class)?;
        let mut rows = Vec::with_capacity(fields.len());
        for field in &fields {
            let value = self.host.read_field(class, &field.name, object)?;
            rows.push(json!({
                "name": field.name,
                "offset": format!("{:#x}", field.offset),
                "static": field.is_static,
                "kind": field.kind,
                "type": field.type_name,
                "bytes": value.as_ref().map(|value| hex_encode(&value.bytes)),
                "value": value.as_ref().and_then(|value| value.text.clone()),
                "object": value
                    .as_ref()
                    .and_then(|value| value.object)
                    .map(|pointer| format!("{pointer:#x}")),
            }));
        }
        Ok(json!({
            "class": format!("{class:#x}"),
            "object": object.map(|pointer| format!("{pointer:#x}")),
            "count": rows.len(),
            "fields": rows,
        }))
    }

    fn enemy_hp(&self, enabled: bool) -> Result<serde_json::Value> {
        #[cfg(any(windows, target_os = "android"))]
        {
            let action = if enabled { "enable" } else { "disable" };
            let code = format!(
                r#"local m=assert(DTNEXT_MANAGER_READY==1 and DTNEXT_MANAGER,'插件管理器尚未加载')
if {enabled} then assert(m:Get('battle').enabled,'请先开启战斗辅助总开关') end
local ok,err=m:SetEnabled('enemy-hp',{enabled})
assert(ok,err)
return 'enemy-hp {action}'"#
            );
            crate::runtime::lua::install(true)?;
            let pending = crate::runtime::lua::enqueue_user(code, format!("enemy-hp:{action}"))?;
            Ok(json!({"queued":true,"pending":pending,"enabledRequested":enabled}))
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = enabled;
            bail!("enemy-hp 需要 Windows 或 Android 游戏运行时")
        }
    }
}

fn field_json(field: &FieldInfo) -> serde_json::Value {
    json!({
        "name": field.name,
        "offset": format!("{:#x}", field.offset),
        "static": field.is_static,
        "kind": field.kind,
        "type": field.type_name,
    })
}

/// 十六进制编码（小写、无分隔）。
pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 十六进制解码，允许 `0x` 前缀、空白和 `_`。
pub fn hex_decode(text: &str) -> Result<Vec<u8>> {
    let mut cleaned = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '_' || ch.is_ascii_whitespace() {
            continue;
        }
        cleaned.push(ch);
    }
    let cleaned = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
        .unwrap_or(&cleaned);
    if cleaned.len() % 2 != 0 {
        bail!("十六进制字节串长度必须是偶数：{text}");
    }
    let mut out = Vec::with_capacity(cleaned.len() / 2);
    let bytes = cleaned.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let high = hex_digit(pair[0])?;
        let low = hex_digit(pair[1])?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_digit(byte: u8) -> Result<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        other => bail!("非法的十六进制字符：{:?}", other as char),
    }
}

/// 把字段原始字节解码成可读文本（标量类型）。
pub fn decode_scalar(kind: TypeKind, bytes: &[u8]) -> Option<String> {
    let slice = |n: usize| bytes.get(..n);
    match kind {
        TypeKind::Boolean if bytes.len() >= 1 => Some((bytes[0] != 0).to_string()),
        TypeKind::I1 if bytes.len() >= 1 => Some((bytes[0] as i8).to_string()),
        TypeKind::U1 if bytes.len() >= 1 => Some(bytes[0].to_string()),
        TypeKind::I2 => Some(i16::from_le_bytes(slice(2)?.try_into().ok()?).to_string()),
        TypeKind::U2 => Some(u16::from_le_bytes(slice(2)?.try_into().ok()?).to_string()),
        TypeKind::I4 => Some(i32::from_le_bytes(slice(4)?.try_into().ok()?).to_string()),
        TypeKind::U4 => Some(u32::from_le_bytes(slice(4)?.try_into().ok()?).to_string()),
        TypeKind::I8 => Some(i64::from_le_bytes(slice(8)?.try_into().ok()?).to_string()),
        TypeKind::U8 => Some(u64::from_le_bytes(slice(8)?.try_into().ok()?).to_string()),
        TypeKind::R4 => Some(f32::from_le_bytes(slice(4)?.try_into().ok()?).to_string()),
        TypeKind::R8 => Some(f64::from_le_bytes(slice(8)?.try_into().ok()?).to_string()),
        _ => None,
    }
}

/// 便捷：解析十六进制指针（CLI 用）。
pub fn parse_ptr(text: &str) -> Result<u64> {
    parse_hex_u64(text).with_context(|| format!("不是合法指针：{text}"))
}
