mod automation;
mod network;
mod objects;
mod plugins;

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
