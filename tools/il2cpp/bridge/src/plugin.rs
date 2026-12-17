//! 插件系统：把「观测/扩展」从桥核心里拆出来。
//!
//! 设计目标：核心只负责 IL2CPP 读写，任何额外的采集、上报、UI 都由插件提供。
//!
//! * **内置驱动器**：实现 [`BuiltinPlugin`]，编译进桥 DLL（当前有叠加层驱动器）。
//! * **Lua 插件**：由共享 Lua 运行时在游戏的 `LuaEnv.Tick` 中加载。
//! * **动态插件**：插件目录下的 `.dll`（Windows）或 `.so`（Android），导出 C ABI：
//!
//!   ```c
//!   // 可选，返回插件名（UTF-8，NUL 结尾）
//!   const char *il2cpp_plugin_name(void);
//!   // 必须，返回 0 表示成功；api 在插件生命周期内有效
//!   int il2cpp_plugin_init(const struct PluginApi *api);
//!   // 可选
//!   void il2cpp_plugin_shutdown(void);
//!   ```
//!
//!   [`PluginApi`] 是版本化的 C 结构体，只暴露函数指针（`log` / `emit`），
//!   因此插件可以用任意语言写，不需要和 Rust 的 `dyn` 布局兼容。
//!
//! 插件产生的事件进入一个有界环（默认 512 条），通过管道的 `events` 操作读取，
//! 这样「监控 Unity 日志」不需要额外的 IPC。

use std::collections::VecDeque;
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::Serialize;

use crate::plugin::loader::load_dynamic;
#[cfg(any(windows, target_os = "android"))]
use crate::plugin::overlay::OverlayPlugin;

pub mod automation;
pub(crate) mod battle_video;
pub mod config;
mod config_schema;
pub mod catalog;
pub mod lua_package;
pub mod repository;
pub mod copilot_import;
pub mod hotkeys;
pub mod loader;
pub mod network;
#[cfg(any(windows, target_os = "android"))]
pub mod overlay;
pub mod recording;

/// 动态插件 ABI 版本。新增字段时递增，加载器会拒绝不认识的版本。
pub const PLUGIN_API_VERSION: u32 = 1;

/// 事件环默认容量（可用 `DTNEXT_PLUGIN_EVENTS` 覆盖）。
pub const DEFAULT_EVENT_CAPACITY: usize = 512;

/// 传给动态插件宿主的函数表。字段顺序/类型属于 ABI，只允许在末尾追加。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PluginApi {
    pub version: u32,
    /// 写一行日志（桥日志文件）。
    pub log: unsafe extern "C" fn(*const c_char),
    /// 发一个事件：`plugin`、`kind`、`text`（UTF-8，NUL 结尾）。
    pub emit: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char),
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    pub at_ms: u64,
    pub plugin: String,
    pub kind: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct EventFilter {
    pub limit: Option<usize>,
    pub since: Option<u64>,
    pub plugin: Option<String>,
    pub kind: Option<String>,
}

struct Inner {
    events: VecDeque<Event>,
    seq: u64,
    dropped: u64,
}

/// 插件宿主：事件环 + 插件生命周期。
pub struct PluginHost {
    inner: Mutex<Inner>,
    api: PluginApi,
    dir: PathBuf,
    capacity: usize,
    lua_names: Mutex<Vec<&'static str>>,
    dynamic: Mutex<Vec<String>>,
    stop: Arc<AtomicBool>,
    started: AtomicBool,
    dynamic_shutdowns: Mutex<Vec<unsafe extern "C" fn()>>,
}

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();

/// 全局插件宿主（桥进程内只有一个）。
pub fn global() -> Option<&'static Arc<PluginHost>> {
    HOST.get()
}

/// 用默认目录启动插件系统：`DTNEXT_PLUGIN_DIR` 优先，否则用当前进程 exe 目录下的
/// `plugins`（游戏进程里就是游戏目录）。
pub fn start_default() -> &'static Arc<PluginHost> {
    #[cfg(target_os = "android")]
    let base = Some(crate::android::data_dir());
    #[cfg(not(target_os = "android"))]
    let base = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_path_buf()));
    start_once(default_dir(base.as_deref()))
}

/// 启动一次插件系统；重复调用返回同一个宿主。
pub fn start_once(dir: impl Into<PathBuf>) -> &'static Arc<PluginHost> {
    if let Some(host) = global() {
        return host;
    }
    let dir = dir.into();
    let capacity = std::env::var("DTNEXT_PLUGIN_EVENTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_EVENT_CAPACITY);
    let host = Arc::new(PluginHost::new(dir, capacity));
    let _ = HOST.set(host.clone());
    host.start();
    global().expect("插件宿主已初始化")
}

impl PluginHost {
    pub fn new(dir: PathBuf, capacity: usize) -> PluginHost {
        let capacity = capacity.max(1);
        PluginHost {
            inner: Mutex::new(Inner {
                events: VecDeque::with_capacity(capacity.min(64)),
                seq: 0,
                dropped: 0,
            }),
            api: PluginApi {
                version: PLUGIN_API_VERSION,
                log: api_log,
                emit: api_emit,
            },
            dir,
            capacity,
            lua_names: Mutex::new(Vec::new()),
            dynamic: Mutex::new(Vec::new()),
            stop: Arc::new(AtomicBool::new(false)),
            started: AtomicBool::new(false),
            dynamic_shutdowns: Mutex::new(Vec::new()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn event_capacity(&self) -> usize {
        self.capacity
    }

    /// 启动内置插件，然后扫描插件目录里的动态原生插件。
    ///
    /// `unity-log` / `enemy-hp` 已经改成 Lua 插件（由 `runtime::lua` 在 Lua 就绪后
    /// 加载并在 `plugins` 列表里登记）。共享 Lua 运行时独立启动，不受叠加层开关
    /// 影响；叠加层的 Rust 侧驱动器负责 Win32 键盘/鼠标轮询和把事件喂给 Lua 面板。
    pub fn start(self: &Arc<Self>) {
        if self.stop.load(Ordering::Acquire) || self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(any(windows, target_os = "android"))]
        self.start_lua_runtime();

        #[cfg(any(windows, target_os = "android"))]
        let overlay = OverlayPlugin;
        #[cfg(any(windows, target_os = "android"))]
        let plugins: [&dyn BuiltinPlugin; 1] = [&overlay];
        #[cfg(not(any(windows, target_os = "android")))]
        let plugins: [&dyn BuiltinPlugin; 0] = [];
        for plugin in plugins {
            let host = self.clone();
            let stop = self.stop.clone();
            if let Err(err) = plugin.spawn(host, stop) {
                self.log(&format!("插件 {} 启动失败：{err}", plugin.name()));
            }
        }

        let dir = self.dir.clone();
        if dir.is_dir() {
            unsafe { load_dynamic(self, &dir) };
        }
    }

    /// 等运行时就绪后安装共享 Lua 帧泵。独立宿主没有 Unity 引擎，必须由调用者
    /// 显式安装并驱动测试 LuaEnv，不能在后台自动 hook 游戏方法。
    #[cfg(any(windows, target_os = "android"))]
    fn start_lua_runtime(self: &Arc<Self>) {
        if std::env::var_os("DTNEXT_STANDALONE").is_some() {
            return;
        }
        let host = self.clone();
        let stop = self.stop.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("dtnext-lua-runtime".into())
            .spawn(move || {
                let mut last_error = None;
                while !stop.load(Ordering::Relaxed) {
                    let error = match crate::runtime::lua::install(true) {
                        Ok(Some(_)) => return,
                        Ok(None) => "XLua.LuaEnv 没有 Tick()（版本不匹配？）".to_string(),
                        Err(err) => format!("{err:#}"),
                    };
                    if last_error.as_ref() != Some(&error) {
                        host.log(&format!("等待共享 Lua 运行时：{error}"));
                        last_error = Some(error);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            })
        {
            self.log(&format!("共享 Lua 运行时启动失败：{err}"));
        }
    }

    /// 登记一个 Lua 插件（名字来自 `runtime::lua` 的脚本表），只影响 `plugins`
    /// 列表的展示，不启动 Rust 线程。
    pub fn register_lua_name(&self, name: &'static str) {
        let mut names = self
            .lua_names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !names.contains(&name) {
            names.push(name);
        }
    }

    pub fn api(&self) -> *const PluginApi {
        &self.api
    }

    /// 追加一条事件；环满时丢最旧的那条并计数。
    pub fn emit(&self, plugin: &str, kind: &str, text: impl AsRef<str>) {
        let text = text.as_ref();
        let text = if text.len() > 4000 {
            let mut end = 4000;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            let mut line = String::with_capacity(end + '…'.len_utf8());
            line.push_str(&text[..end]);
            line.push('…');
            line
        } else {
            text.to_owned()
        };
        let plugin = plugin.to_owned();
        let kind = kind.to_owned();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        inner.seq += 1;
        let seq = inner.seq;
        let evicted = if inner.events.len() >= self.capacity {
            inner.dropped += 1;
            inner.events.pop_front()
        } else {
            None
        };
        inner.events.push_back(Event {
            seq,
            at_ms: now_ms(),
            plugin,
            kind,
            text,
        });
        drop(inner);
        drop(evicted);
    }

    /// 插件诊断与桥共用日志格式及文件。
    pub fn log(&self, text: &str) {
        crate::diagnostics::log("plugin", text);
    }

    pub fn events(&self, filter: EventFilter) -> (Vec<Event>, u64, u64, u64) {
        let limit = filter.limit.unwrap_or(100).min(1000);
        self.event_page(filter.since, limit, |event| {
            filter
                .plugin
                .as_deref()
                .map_or(true, |plugin| event.plugin.eq_ignore_ascii_case(plugin))
                && filter
                    .kind
                    .as_deref()
                    .map_or(true, |kind| event.kind.eq_ignore_ascii_case(kind))
        })
    }

    fn event_page(
        &self,
        since: Option<u64>,
        limit: usize,
        matches: impl Fn(&Event) -> bool,
    ) -> (Vec<Event>, u64, u64, u64) {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(since) = since {
            let start = inner.events.partition_point(|event| event.seq <= since);
            let events: Vec<Event> = inner
                .events
                .range(start..)
                .filter(|event| matches(event))
                .take(limit)
                .cloned()
                .collect();
            // 满页时后面可能还有匹配项，不能把游标推进到环尾。
            let cursor = if events.len() == limit {
                events.last().map_or(since, |event| event.seq)
            } else {
                inner.seq
            };
            return (events, cursor, inner.dropped, inner.seq);
        }

        let mut out: Vec<Event> = inner
            .events
            .iter()
            .rev()
            .filter(|event| matches(event))
            .take(limit)
            .cloned()
            .collect();
        let (seq, dropped) = (inner.seq, inner.dropped);
        drop(inner);
        out.reverse();
        (out, seq, dropped, seq)
    }

    pub fn plugin_list(&self) -> Vec<(String, &'static str, u64)> {
        let mut out = Vec::new();
        for name in self
            .lua_names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
        {
            out.push((name.to_string(), "builtin", 0));
        }
        for name in self
            .dynamic
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
        {
            out.push((name.clone(), "dynamic", 0));
        }
        out
    }

    pub(crate) fn add_dynamic(&self, name: String) {
        self.dynamic
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(name);
    }

    pub(crate) fn add_dynamic_shutdown(&self, shutdown: unsafe extern "C" fn()) {
        self.dynamic_shutdowns
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(shutdown);
    }

    pub fn shutdown(&self) {
        if self.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        // Plugin code and API pointers remain valid until process exit. Never dlclose
        // a published plugin while its worker threads or callbacks may be in flight.
        let shutdowns = std::mem::take(
            &mut *self
                .dynamic_shutdowns
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        );
        for shutdown in shutdowns.into_iter().rev() {
            unsafe { shutdown() };
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

unsafe fn c_str<'a>(text: *const c_char) -> &'a str {
    if text.is_null() {
        return "";
    }
    CStr::from_ptr(text).to_str().unwrap_or("")
}

unsafe extern "C" fn api_log(text: *const c_char) {
    let text = unsafe { c_str(text) };
    if let Some(host) = global() {
        host.log(text);
    }
}

unsafe extern "C" fn api_emit(plugin: *const c_char, kind: *const c_char, text: *const c_char) {
    let (plugin, kind, text) = unsafe { (c_str(plugin), c_str(kind), c_str(text)) };
    if let Some(host) = global() {
        host.emit(plugin, kind, text);
    }
}

/// 插件目录的默认位置：`DTNEXT_PLUGIN_DIR`，否则游戏/宿主目录下的 `plugins`。
pub fn default_dir(base: Option<&Path>) -> PathBuf {
    #[cfg(target_os = "android")]
    {
        let _ = base;
        return crate::android::data_dir().join("plugins");
    }
    #[cfg(not(target_os = "android"))]
    default_desktop_dir(base)
}

#[cfg(not(target_os = "android"))]
fn default_desktop_dir(base: Option<&Path>) -> PathBuf {
    if let Ok(dir) = std::env::var("DTNEXT_PLUGIN_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    match base {
        Some(base) => base.join("plugins"),
        None => PathBuf::from("plugins"),
    }
}

/// 内置插件：编译进桥，由宿主直接 spawn。
pub trait BuiltinPlugin: Send + Sync {
    fn name(&self) -> &'static str;
    fn spawn(&self, host: Arc<PluginHost>, stop: Arc<AtomicBool>) -> Result<()>;
}

/// 供宿主/CLI 复用的、把错误转成字符串的小工具。
pub fn emit_host(host: &PluginHost, kind: &str, text: impl AsRef<str>) {
    host.emit("host", kind, text);
}


/// 登记一个 Lua 插件名（供 `runtime::lua` 在加载脚本时调用）。
pub fn register_lua(name: &'static str) {
    if let Some(host) = global() {
        host.register_lua_name(name);
    }
}

pub fn clear_lua_names() {
    if let Some(host) = global() {
        host.lua_names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }
}
