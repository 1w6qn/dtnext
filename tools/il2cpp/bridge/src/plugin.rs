//! 外部插件共享版本化的 C ABI，不能跨动态库传递 Rust trait 对象。

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;

use crate::plugin::loader::load_dynamic;
#[cfg(any(windows, target_os = "android"))]
use crate::plugin::overlay::OverlayPlugin;

pub mod automation;
pub(crate) mod battle_video;
pub mod catalog;
pub mod config;
mod events;
pub use events::{Event, EventFilter};
pub mod copilot_import;
pub mod hotkeys;
pub mod loader;
pub mod lua_package;
pub mod network;
#[cfg(any(windows, target_os = "android"))]
pub mod overlay;
pub mod recording;
pub mod repository;
pub(crate) mod safe_observation;

/// 动态插件 ABI 版本。新增字段时递增，加载器会拒绝不认识的版本。
pub const PLUGIN_API_VERSION: u32 = 1;

/// 事件环默认容量（可用 `DTNEXT_PLUGIN_EVENTS` 覆盖）。
pub const DEFAULT_EVENT_CAPACITY: usize = 512;

/// 传给动态插件宿主的函数表。字段顺序/类型属于 ABI，只允许在末尾追加。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PluginApi {
    pub version: u32,
    pub log: unsafe extern "C" fn(*const c_char),
    /// 发一个事件：`plugin`、`kind`、`text`（UTF-8，NUL 结尾）。
    pub emit: unsafe extern "C" fn(*const c_char, *const c_char, *const c_char),
}

type Shutdown = unsafe extern "C" fn();

struct DynamicPlugin {
    name: String,
    shutdown: Option<Shutdown>,
}

#[derive(Default)]
struct Registry {
    builtin: Vec<&'static str>,
    dynamic: Vec<DynamicPlugin>,
}

pub struct PluginHost {
    events: events::EventLog,
    api: PluginApi,
    dir: PathBuf,
    registry: Mutex<Registry>,
    stop: Arc<AtomicBool>,
    started: AtomicBool,
}

static HOST: OnceLock<Arc<PluginHost>> = OnceLock::new();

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
    let host = HOST.get_or_init(|| {
        let capacity = std::env::var("DTNEXT_PLUGIN_EVENTS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_EVENT_CAPACITY);
        Arc::new(PluginHost::new(dir.into(), capacity))
    });
    // 启动期间插件可能通过 ABI 回调宿主，先发布实例再启动。
    host.start();
    host
}

impl PluginHost {
    pub fn new(dir: PathBuf, capacity: usize) -> PluginHost {
        Self {
            events: events::EventLog::new(capacity),
            api: PluginApi {
                version: PLUGIN_API_VERSION,
                log: api_log,
                emit: api_emit,
            },
            dir,
            registry: Mutex::default(),
            stop: Arc::new(AtomicBool::new(false)),
            started: AtomicBool::new(false),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// 共享 Lua 运行时独立启动，不受叠加层开关影响。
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

        if self.dir.is_dir() {
            unsafe { load_dynamic(self, &self.dir) };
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

    pub fn api(&self) -> *const PluginApi {
        &self.api
    }

    pub fn log(&self, text: &str) {
        crate::diagnostics::log("plugin", text);
    }

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn plugin_list(&self) -> Vec<(String, &'static str, u64)> {
        let registry = self.registry();
        let builtin = registry
            .builtin
            .iter()
            .map(|name| (name.to_string(), "builtin", 0));
        let dynamic = registry
            .dynamic
            .iter()
            .map(|plugin| (plugin.name.clone(), "dynamic", 0));
        builtin.chain(dynamic).collect()
    }

    fn register_dynamic(&self, name: String, shutdown: Option<Shutdown>) {
        let mut registry = self.registry();
        if !self.stop.load(Ordering::Acquire) {
            registry.dynamic.push(DynamicPlugin { name, shutdown });
            return;
        }
        // 初始化返回前可能已经停机。任何外部回调都必须在释放注册表锁后执行。
        drop(registry);
        if let Some(shutdown) = shutdown {
            unsafe { shutdown() };
        }
    }

    pub fn shutdown(&self) {
        if self.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        // 进程退出前保留动态库，避免使仍在运行的回调地址失效。
        let shutdowns: Vec<_> = self
            .registry()
            .dynamic
            .iter_mut()
            .rev()
            .filter_map(|plugin| plugin.shutdown.take())
            .collect();
        for shutdown in shutdowns {
            unsafe { shutdown() };
        }
    }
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

/// 只发布完整一代的内置入口，动态插件由独立的加载器管理。
#[cfg(any(windows, target_os = "android"))]
pub(crate) fn set_lua_names(names: Vec<&'static str>) {
    if let Some(host) = global() {
        host.registry().builtin = names;
    }
}
