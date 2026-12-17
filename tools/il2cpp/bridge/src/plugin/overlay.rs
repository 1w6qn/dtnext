//! 内置插件 `overlay`：原位信息与设置工具箱的 Rust 侧驱动器。
//!
//! 界面由 `lua/ui/overlay.lua` 与 `lua/ui/inline_hud.lua` 在主线程驱动。
//! 状态与按钮直接挂在当前场景的原生控件下，管理页只借用游戏设置的内容区。
//!
//! 1. Win32 轮询快捷键与指针，不依赖客户端是否启用了 Unity 的旧输入后端。
//!    Lua 将客户区坐标映射到 Unity 屏幕坐标（左下原点）。
//! 2. 批量传递插件事件与状态。F8 显隐场景信息，或从工具箱返回原设置页。
//!
//! 默认启用；独立宿主（`DTNEXT_STANDALONE=1`，没有 Unity 引擎）自动跳过，
//! `DTNEXT_OVERLAY=0` 可关闭，`DTNEXT_OVERLAY_INPUT=0` 可只关输入轮询。

#[cfg(windows)]
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;

use crate::plugin::{BuiltinPlugin, EventFilter, PluginHost};

/// 窗口前台时，快捷键与指针使用相同的输入轮询。
const TICK_MS: u64 = 16;
/// 每 12 个 tick 喂一次事件。
const FEED_EVERY: u64 = 12;
/// 每 60 个 tick（约 1s）刷新一次底栏状态。
const STATUS_EVERY: u64 = 60;
/// 等 IL2CPP/LuaEnv 就绪的重试间隔。
const RETRY_MS: u64 = 500;
/// 每次喂几行日志，避免刷屏时把 Lua 队列塞爆。
const MAX_FEED_PER_TICK: usize = 24;
/// 单行日志最大字符数（超出截断）。
const MAX_LINE_CHARS: usize = 240;

#[cfg(windows)]
const VK_LBUTTON: i32 = 0x01;

pub struct OverlayPlugin;

static ENABLED: AtomicBool = AtomicBool::new(false);
static FED: AtomicU64 = AtomicU64::new(0);
static PULSES: AtomicU64 = AtomicU64::new(0);
pub fn record_pulse() {
    PULSES.fetch_add(1, Ordering::Relaxed);
}
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

/// 叠加层当前状态（给 `overlay` op 用）。
pub struct OverlayStatus {
    pub enabled: bool,
    pub fed: u64,
    pub pulses: u64,
    pub error: Option<String>,
}

pub fn status() -> OverlayStatus {
    OverlayStatus {
        enabled: ENABLED.load(Ordering::Relaxed),
        fed: FED.load(Ordering::Relaxed),
        pulses: PULSES.load(Ordering::Relaxed),
        error: LAST_ERROR
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone(),
    }
}

fn clear_error() {
    *LAST_ERROR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = None;
}

fn set_error(message: String) {
    *LAST_ERROR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(message);
}

/// 把字符串安全地嵌进 Lua 双引号字面量。
pub fn lua_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// 单行文本截断（按字符，不按字节，避免切坏 UTF-8）。
fn truncate_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_LINE_CHARS * 3));
    for (index, ch) in text.chars().enumerate() {
        if index >= MAX_LINE_CHARS {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn enqueue_internal(code: String, chunk: &str) -> bool {
    if let Err(err) = crate::runtime::lua::enqueue_user(code, chunk.into()) {
        set_error(format!("{chunk} 入队失败：{err:#}"));
        return false;
    }
    clear_error();
    true
}

impl BuiltinPlugin for OverlayPlugin {
    fn name(&self) -> &'static str {
        "overlay"
    }

    fn spawn(&self, host: Arc<PluginHost>, stop: Arc<AtomicBool>) -> Result<()> {
        if std::env::var("DTNEXT_OVERLAY")
            .map(|value| value == "0")
            .unwrap_or(false)
        {
            host.emit("overlay", "status", "已禁用（DTNEXT_OVERLAY=0）");
            return Ok(());
        }
        if std::env::var_os("DTNEXT_STANDALONE").is_some() {
            host.emit(
                "overlay",
                "status",
                "独立宿主没有 Unity 引擎，叠加层跳过（真实客户端注入时才启用）",
            );
            return Ok(());
        }
        ENABLED.store(true, Ordering::Relaxed);
        let thread_host = host.clone();
        std::thread::Builder::new()
            .name("dtnext-overlay".into())
            .spawn(move || run(thread_host, stop))?;
        Ok(())
    }
}

/// Android touch is sampled in Lua on the Unity main thread. A native background
/// thread must not access Unity Input or invent desktop keyboard state.
#[cfg(target_os = "android")]
pub fn battle_input() -> serde_json::Value {
    serde_json::json!({"focused":false,"supported":false,"inputMode":"touch"})
}

// ===== Win32 输入轮询 =====

#[cfg(windows)]
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[cfg(windows)]
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ScreenToClient(window: *mut c_void, point: *mut Point) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetClientRect(window: *mut c_void, rect: *mut Rect) -> i32;
    fn GetWindowThreadProcessId(window: *mut c_void, pid: *mut u32) -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
}

#[cfg(windows)]
#[derive(Default)]
struct InputState {
    // None 表示上次投递失败或尚未同步，下一次采样按当前焦点重置指针。
    focused: Option<bool>,
    left: bool,
    x: i32,
    y: i32,
}

/// Read-only input for opt-in battle tools; ignores every other foreground process.
#[cfg(windows)]
pub fn battle_input() -> serde_json::Value {
    let mut pid = 0;
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        super::hotkeys::sample_native(false);
        return serde_json::json!({"focused":false});
    }
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pid != unsafe { GetCurrentProcessId() } {
        super::hotkeys::sample_native(false);
        return serde_json::json!({"focused":false});
    }
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut point = Point { x: 0, y: 0 };
    if unsafe { GetClientRect(window, &mut rect) } == 0
        || unsafe { GetCursorPos(&mut point) } == 0
        || unsafe { ScreenToClient(window, &mut point) } == 0
        || rect.right <= 0
        || rect.bottom <= 0
    {
        super::hotkeys::sample_native(false);
        return serde_json::json!({"focused":false});
    }
    let mut value = serde_json::json!({"focused":true,"x":point.x,"y":point.y,"width":rect.right,"height":rect.bottom});
    super::hotkeys::sample_native(true);
    if let serde_json::Value::Object(keys) = super::hotkeys::legacy_keys() {
        for (name, pressed) in keys {
            value[name] = pressed;
        }
    }
    value["left"] = InputState::pressed(VK_LBUTTON).into();
    let p = InputState::pressed;
    // Shift with Num Lock on turns keypad digits into navigation keys on Windows.
    let clean = ![0x10, 0x12, 0x5b, 0x5c].into_iter().any(p); // Shift/Alt/Win
    let fast = p(0x11); // Ctrl preserves keypad virtual keys.
    if clean {
        value["camera"] = serde_json::json!({
            "toggle": !fast && p(0x79), "reset": !fast && p(0x24),
            "movement": true, "fast": fast,
            "forward": p(0x68), "back": p(0x62), "left": p(0x64), "right": p(0x66),
            "up": p(0x69), "down": p(0x63),
            "pitchUp": p(0x26), "pitchDown": p(0x28), "yawLeft": p(0x25), "yawRight": p(0x27),
            "rollLeft": p(0x67), "rollRight": p(0x61),
            "zoomIn": p(0x6b), "zoomOut": p(0x6d),
        });
    }
    value
}

#[cfg(windows)]
impl InputState {
    fn blur(&mut self) {
        super::hotkeys::sample_native(false);
        if self.focused != Some(false) {
            self.focused = enqueue_internal(
                "if DTNEXT_OVERLAY then DTNEXT_OVERLAY:CancelPointer() end".into(),
                "overlay:blur",
            )
            .then_some(false);
        }
        self.left = false;
    }
    fn pressed(key: i32) -> bool {
        // GetAsyncKeyState 的返回值高 16 位是「当前按下」：i16 为负数即按下。
        unsafe { GetAsyncKeyState(key) < 0 }
    }

    /// 轮询一次；只把「有变化」的输入排成 Lua 调用，避免刷爆队列。
    fn poll(&mut self, host: &PluginHost) {
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() {
            self.blur();
            return;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid != unsafe { GetCurrentProcessId() } {
            // 游戏不在前台：不处理输入（免得点桌面/别的窗口也触发拖动）。
            self.blur();
            return;
        }
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetClientRect(window, &mut rect) } == 0 {
            self.blur();
            return;
        }
        let mut point = Point { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0 {
            self.blur();
            return;
        }
        if unsafe { ScreenToClient(window, &mut point) } == 0 {
            self.blur();
            return;
        }
        // 直接把 Win32 客户区坐标（左上原点）和客户区尺寸送进 Lua：
        // 游戏内部的 `Screen.width/height` 和客户区像素并不等（实测 DPI 175% 下
        // 2195x1373 vs 1254x784），只有 Lua 侧拿得到 Unity 的坐标系，所以换算在那边做。
        let x = point.x;
        let y = point.y;
        let client_width = rect.right;
        let client_height = rect.bottom;

        super::hotkeys::sample_native(true);
        let command = super::hotkeys::take_overlay_action();
        let left = Self::pressed(VK_LBUTTON);
        let resync = self.focused != Some(true);
        if resync {
            self.focused = enqueue_internal(
                format!("if DTNEXT_OVERLAY then DTNEXT_OVERLAY:CancelPointer({left}) end"),
                "overlay:focus",
            )
            .then_some(true);
        }
        if let Some(command) = command {
            // 按下沿不能跨焦点或场景重放。overlay 自身的事件不会被 feed_events 回灌。
            if self.focused.is_none()
                || !enqueue_internal(
                    format!(
                        "assert(DTNEXT_OVERLAY, '叠加层未就绪'):Shortcut({})",
                        lua_quote(command)
                    ),
                    "overlay:hotkey",
                )
            {
                host.emit(
                    "overlay",
                    "warning",
                    format!("快捷键 {command} 未能入队，已丢弃"),
                );
            }
        }
        if self.focused.is_none() {
            return;
        }

        let moved = x != self.x || y != self.y;
        if !resync && (left != self.left || (left && moved)) {
            if !enqueue_internal(
                format!(
                    "if DTNEXT_OVERLAY then DTNEXT_OVERLAY:Pointer({x}, {y}, {}, {client_width}, {client_height}) end",
                    left
                ),
                "overlay:pointer",
            ) {
                self.focused = None;
                host.emit("overlay", "warning", "指针输入未能入队，已取消本次操作");
                return;
            }
        }

        self.left = left;
        self.x = x;
        self.y = y;
    }
}

/// 把新事件喂给叠加层。
fn feed_events(host: &PluginHost, seq: &mut u64) {
    let (events, _last_seq, _dropped, _emitted) = host.events(EventFilter {
        since: Some(*seq),
        limit: Some(MAX_FEED_PER_TICK * 2),
        ..Default::default()
    });
    let mut fed = 0usize;
    let mut fed_seq = *seq;
    let mut batch = Vec::new();
    for event in &events {
        if event.plugin.eq_ignore_ascii_case("overlay") {
            fed_seq = event.seq;
            continue;
        }
        if !matches!(
            event.kind.as_str(),
            "log" | "warning" | "error" | "status" | "lua"
        ) {
            fed_seq = event.seq;
            continue;
        }
        if fed >= MAX_FEED_PER_TICK {
            break;
        }
        batch.push(format!(
            "{{{}, {}}}",
            lua_quote(&event.kind),
            lua_quote(&truncate_line(&event.text))
        ));
        fed += 1;
        fed_seq = event.seq;
    }
    // 只推进到「真正喂过」的事件：被 MAX_FEED_PER_TICK 截断的那些下一轮再喂，
    // 否则开启瞬间的一批日志会永远丢掉。
    if !batch.is_empty() {
        if !enqueue_internal(
            format!(
                "if DTNEXT_OVERLAY then DTNEXT_OVERLAY:AppendBatch({{{}}}) end",
                batch.join(",")
            ),
            "overlay:feed",
        ) {
            return;
        }
        FED.fetch_add(fed as u64, Ordering::Relaxed);
    }
    *seq = fed_seq;
}

fn run(host: Arc<PluginHost>, stop: Arc<AtomicBool>) {
    // 共享 Lua 注入由 PluginHost 启动；叠加层只等帧泵可用，不负责安装它。
    while !crate::runtime::lua::status().installed {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        set_error("等待共享 Lua 运行时就绪".into());
        std::thread::sleep(Duration::from_millis(RETRY_MS));
    }
    clear_error();

    host.emit(
        "overlay",
        "status",
        if cfg!(target_os = "android") {
            "叠加层驱动器已启动（Unity 主线程触摸／浮动入口）"
        } else {
            "叠加层驱动器已启动（Win32 可配置快捷键／鼠标拖动）"
        },
    );

    let mut seq = 0u64;
    let mut tick = 0u64;
    #[cfg(windows)]
    let mut input = InputState::default();
    #[cfg(windows)]
    let input_enabled = std::env::var("DTNEXT_OVERLAY_INPUT")
        .map(|value| value != "0")
        .unwrap_or(true);
    let mut lua_warned = false;

    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if !crate::runtime::lua::status().installed {
            if !lua_warned {
                lua_warned = true;
                #[cfg(windows)]
                if input_enabled {
                    input = InputState::default();
                    super::hotkeys::sample_native(false);
                }
                set_error("共享 Lua 运行时已卸载，叠加层驱动暂停".into());
                host.emit("overlay", "warning", "Lua 注入 hook 不可用，叠加层驱动暂停");
            }
            std::thread::sleep(Duration::from_millis(TICK_MS));
            continue;
        }
        if lua_warned {
            lua_warned = false;
            clear_error();
        }
        tick += 1;

        // F8 是按下沿，轮询慢了会漏掉短按。
        #[cfg(windows)]
        if input_enabled {
            input.poll(&host);
        }

        if tick % FEED_EVERY == 0 {
            feed_events(&host, &mut seq);
        }

        if tick % STATUS_EVERY == 0 {
            let hooks = crate::runtime::trace_hooks().len();
            let lua_status = crate::runtime::lua::status();
            let chunk = format!(
                "if DTNEXT_OVERLAY then DTNEXT_OVERLAY:SetStatus({}, {}, {}) end",
                hooks,
                lua_status.installed,
                FED.load(Ordering::Relaxed)
            );
            enqueue_internal(chunk, "overlay:status");
        }

        std::thread::sleep(Duration::from_millis(TICK_MS));
    }
}

/// 让叠加层显示/隐藏（`overlay-toggle` op 用）。
pub fn toggle() -> Result<()> {
    if !ENABLED.load(Ordering::Relaxed) {
        anyhow::bail!("叠加层未启用（独立宿主或 DTNEXT_OVERLAY=0）");
    }
    crate::runtime::lua::enqueue_user(
        "assert(DTNEXT_OVERLAY, '叠加层未就绪'):Toggle()".into(),
        "overlay:toggle".into(),
    )?;
    Ok(())
}

/// 清空叠加层日志（`overlay-clear` op 用）。
pub fn clear() -> Result<()> {
    if !ENABLED.load(Ordering::Relaxed) {
        anyhow::bail!("叠加层未启用（独立宿主或 DTNEXT_OVERLAY=0）");
    }
    crate::runtime::lua::enqueue_user(
        "assert(DTNEXT_OVERLAY, '叠加层未就绪'):Clear()".into(),
        "overlay:clear".into(),
    )?;
    Ok(())
}
