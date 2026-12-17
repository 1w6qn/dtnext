//! 动态注入 Lua：把 Lua 源码送进游戏自己的 xLua 状态里执行。
//!
//! 客户端用 xLua（`Arknights_Data/Plugins/x86_64/xlua.dll`），`XLua.LuaEnv` 内部
//! 持有 `lua_State*`（私有字段 `rawL`，类型 `IntPtr`）。这里不调
//! `XLua.LuaEnv.DoString`（它有 `string` / `byte[]` 两个 3 参重载，按名字取
//! MethodInfo 分不清），而是直接走 Lua C API：
//!
//! 1. hook `XLua.LuaEnv.Tick()`：由 `Torappu.Lua.LuaManager.Update` 调用，
//!    实例方法入口 `rcx` 就是 `LuaEnv`，从 `rawL` 读出 `lua_State*`；
//! 2. 在**游戏主线程**里执行队列中的源码：`xLua.dll` 导出的
//!    `luaL_loadbufferx` + `lua_pcallk`。chunk 在游戏真实的 Lua 全局环境里跑
//!    （`CS` / `print` / `require` 都是现成的），等价于正常加载的 Lua 插件；
//! 3. 结果或错误经插件事件环回报（`events --plugin lua`）。
//!
//! `eval_now`（CLI `lua-eval --now`）在**调用线程**直接执行，只给独立宿主
//! 调试用；游戏里跨线程碰 Lua 状态会崩，不要用。
//!
//! `install()` 同时会注册给 Lua 的 `dtnext.*` API，并把编进 DLL 的 Lua 插件
//! （叠加层、unity-log、enemy-hp、friend-login-time）排队执行——插件逻辑都在 Lua 里，Rust 只提供
//! trace hook / 字符串读取 / 事件上报这几个原语。

#![cfg(any(windows, target_os = "android"))]

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use super::{api, cstr, install_static4_trace_hook, unhook_trace_hook, Ptr};

const ENV_NAMESPACE: &str = "XLua";
const ENV_CLASS: &str = "LuaEnv";
/// `XLua.LuaEnv` 里放 `lua_State*` 的字段（`IntPtr`）。
const ENV_STATE_FIELD: &str = "rawL";
/// 每帧被调用、`this` 就是 `LuaEnv` 的方法。
const HOOK_METHOD: &str = "Tick";

const LUA_MULTRET: c_int = -1;
const MAX_RESULTS: c_int = 32;
/// 每帧最多执行几条（防止一次排队太多卡住画面）。
const DRAIN_PER_TICK: usize = 8;
const MAX_PENDING_JOBS: usize = 4096;
// Native callbacks can retain up to four managed objects per entry. Keep
// headroom for explicit automation/control jobs even during a callback burst.
const CALLBACK_BACKLOG_LIMIT: usize = 512;

type LuaState = *mut c_void;

/// xLua.dll 里用到的 Lua C API。函数指针只在同一个进程内有效。
#[derive(Clone, Copy)]
struct LuaFfi {
    load_buffer:
        unsafe extern "C" fn(LuaState, *const c_char, usize, *const c_char, *const c_char) -> c_int,
    pcall: unsafe extern "C" fn(LuaState, c_int, c_int, c_int, isize, *mut c_void) -> c_int,
    tolstring: unsafe extern "C" fn(LuaState, c_int, *mut usize) -> *const c_char,
    gettop: unsafe extern "C" fn(LuaState) -> c_int,
    checkstack: unsafe extern "C" fn(LuaState, c_int) -> c_int,
    settop: unsafe extern "C" fn(LuaState, c_int),
    // Lua 插件 API 所需的栈/表操作（Lua 5.3）：
    lua_type: unsafe extern "C" fn(LuaState, c_int) -> c_int,
    pushvalue: unsafe extern "C" fn(LuaState, c_int),
    pushnil: unsafe extern "C" fn(LuaState),
    pushinteger: unsafe extern "C" fn(LuaState, i64),
    pushnumber: unsafe extern "C" fn(LuaState, f64),
    pushboolean: unsafe extern "C" fn(LuaState, c_int),
    pushlstring: unsafe extern "C" fn(LuaState, *const c_char, usize) -> *const c_char,
    tointegerx: unsafe extern "C" fn(LuaState, c_int, *mut c_int) -> i64,
    toboolean: unsafe extern "C" fn(LuaState, c_int) -> c_int,
    createtable: unsafe extern "C" fn(LuaState, c_int, c_int),
    setfield: unsafe extern "C" fn(LuaState, c_int, *const c_char),
    setglobal: unsafe extern "C" fn(LuaState, *const c_char),
    getglobal: unsafe extern "C" fn(LuaState, *const c_char) -> c_int,
    rawgeti: unsafe extern "C" fn(LuaState, c_int, i64) -> c_int,
    rawseti: unsafe extern "C" fn(LuaState, c_int, i64),
    tothread: unsafe extern "C" fn(LuaState, c_int) -> LuaState,
    pushcclosure: unsafe extern "C" fn(LuaState, unsafe extern "C" fn(LuaState) -> c_int, c_int),
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Ptr;
    fn LoadLibraryW(name: *const u16) -> Ptr;
    fn GetProcAddress(module: Ptr, name: *const c_char) -> Ptr;
    fn GetCurrentThreadId() -> u32;
}

static FFI: Mutex<Option<LuaFfi>> = Mutex::new(None);
/// `rawL` 字段偏移（0 = 还没解析）。
static STATE_OFFSET: AtomicUsize = AtomicUsize::new(0);
/// 当前插件宿主所属的 LuaEnv。
static ENV: AtomicUsize = AtomicUsize::new(0);
// 只比较候选地址，不解引用。允许多个 LuaEnv 交替 Tick。
static STARTING_ENVS: Mutex<VecDeque<(usize, usize)>> = Mutex::new(VecDeque::new());
static QUEUE_FIRST: AtomicBool = AtomicBool::new(false);
static BUDGET_OVERRUNS: AtomicU64 = AtomicU64::new(0);
static HOOK_CODE: AtomicUsize = AtomicUsize::new(0);
static FRAME_CODE: AtomicUsize = AtomicUsize::new(0);
static LUA_THREAD: AtomicUsize = AtomicUsize::new(0);
static ENV_ROOT: Mutex<Option<Arc<GcRoot>>> = Mutex::new(None);
static LAST_FRAME: Mutex<Option<Instant>> = Mutex::new(None);
static IN_CALLBACK: AtomicBool = AtomicBool::new(false);
static EXECUTED: AtomicU64 = AtomicU64::new(0);
/// LuaEnv.Tick 被调用的次数（判断驱动频率用）。
static TICKS: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
static QUEUE: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static LAST_PLUGIN_UPDATE: Mutex<Option<Instant>> = Mutex::new(None);
static CONTROL: Mutex<()> = Mutex::new(());
static UNINSTALLING: Mutex<()> = Mutex::new(());
static RUNNING: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(1);
static ACTIVE_STATE: AtomicUsize = AtomicUsize::new(0);
static LUA_STARTED: AtomicBool = AtomicBool::new(false);
static BINDING_ID: AtomicU64 = AtomicU64::new(1);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static CALLBACK_BACKPRESSURE: AtomicU64 = AtomicU64::new(0);
static RETIRED_CALLBACKS: AtomicU64 = AtomicU64::new(0);
static EVERY_FRAME: AtomicBool = AtomicBool::new(false);

enum Job {
    Shutdown(Arc<ShutdownRequest>),
    Automation {
        id: u64,
    },
    Code {
        generation: u64,
        code: String,
        chunk: String,
    },
    Callback {
        slot: usize,
        owner: usize,
        binding: u64,
        generation: u64,
        captured_ms: u64,
        battle_time: Option<f64>,
        args: [CapturedArg; 4],
    },
}

#[derive(Default)]
struct ShutdownRequest {
    progress: Mutex<ShutdownProgress>,
    ready: Condvar,
}

#[derive(Default)]
enum ShutdownProgress {
    #[default]
    Queued,
    Started,
    Finished(Result<()>),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureKind {
    Raw,
    Scalar {
        bits: u8,
        signed: bool,
    },
    String,
    Object,
    Value {
        class: usize,
        size: u32,
        indirect: bool,
    },
}

#[derive(Clone, Copy)]
struct ManagedFfi {
    method_get_param: unsafe extern "C" fn(Ptr, u32) -> Ptr,
    type_is_byref: unsafe extern "C" fn(Ptr) -> bool,
    class_is_enum: unsafe extern "C" fn(Ptr) -> bool,
    class_get_methods: unsafe extern "C" fn(Ptr, *mut Ptr) -> Ptr,
    method_get_name: unsafe extern "C" fn(Ptr) -> *const c_char,
    enum_basetype: unsafe extern "C" fn(Ptr) -> Ptr,
    value_box: unsafe extern "C" fn(Ptr, Ptr) -> Ptr,
    gchandle_new: unsafe extern "C" fn(Ptr, bool) -> u32,
    gchandle_target: unsafe extern "C" fn(u32) -> Ptr,
    gchandle_free: unsafe extern "C" fn(u32),
}

static MANAGED_FFI: OnceLock<ManagedFfi> = OnceLock::new();

fn il2cpp_module() -> Result<Ptr> {
    #[cfg(windows)]
    {
        let module = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
        if module.is_null() {
            bail!("GameAssembly.dll 尚未加载");
        }
        Ok(module)
    }
    #[cfg(target_os = "android")]
    {
        crate::android_native::loaded_module("libil2cpp.so")
    }
}

unsafe fn current_thread_id() -> usize {
    #[cfg(windows)]
    {
        GetCurrentThreadId() as usize
    }
    #[cfg(target_os = "android")]
    {
        extern "C" {
            fn pthread_self() -> usize;
        }
        pthread_self()
    }
}

fn managed_ffi() -> Result<ManagedFfi> {
    if let Some(ffi) = MANAGED_FFI.get() {
        return Ok(*ffi);
    }
    let module = il2cpp_module()?;
    if module.is_null() {
        bail!("GameAssembly.dll 尚未加载");
    }
    let ffi = unsafe {
        ManagedFfi {
            method_get_param: std::mem::transmute(proc(module, "il2cpp_method_get_param")?),
            type_is_byref: std::mem::transmute(proc(module, "il2cpp_type_is_byref")?),
            class_is_enum: std::mem::transmute(proc(module, "il2cpp_class_is_enum")?),
            class_get_methods: std::mem::transmute(proc(module, "il2cpp_class_get_methods")?),
            method_get_name: std::mem::transmute(proc(module, "il2cpp_method_get_name")?),
            enum_basetype: std::mem::transmute(proc(module, "il2cpp_class_enum_basetype")?),
            value_box: std::mem::transmute(proc(module, "il2cpp_value_box")?),
            gchandle_new: std::mem::transmute(proc(module, "il2cpp_gchandle_new")?),
            gchandle_target: std::mem::transmute(proc(module, "il2cpp_gchandle_get_target")?),
            gchandle_free: std::mem::transmute(proc(module, "il2cpp_gchandle_free")?),
        }
    };
    let _ = MANAGED_FFI.set(ffi);
    Ok(ffi)
}

struct GcRoot {
    handle: u32,
    ffi: ManagedFfi,
}
impl Drop for GcRoot {
    fn drop(&mut self) {
        unsafe { (self.ffi.gchandle_free)(self.handle) };
    }
}
enum CapturedArg {
    Raw(usize),
    Null,
    String(Option<String>),
    Object(GcRoot),
}

fn capture_arg(kind: CaptureKind, value: usize) -> Option<CapturedArg> {
    match kind {
        CaptureKind::Raw => Some(CapturedArg::Raw(value)),
        CaptureKind::Scalar { bits, signed } => {
            let shift = 64 - bits;
            let v = if signed {
                (((value as i64) << shift) >> shift) as usize
            } else {
                (value << shift) >> shift
            };
            Some(CapturedArg::Raw(v))
        }
        CaptureKind::String if value == 0 => Some(CapturedArg::String(None)),
        CaptureKind::String => {
            let api = api()?;
            unsafe { super::read_string_with_api(&api, value as Ptr) }
                .map(|text| CapturedArg::String(Some(text)))
        }
        CaptureKind::Object if value == 0 => Some(CapturedArg::Null),
        CaptureKind::Value {
            class,
            size,
            indirect,
        } => {
            let ffi = managed_ffi().ok()?;
            // Win64 passes 1/2/4/8 byte structures in the register itself;
            // larger structures are caller-owned temporaries. Copy before returning.
            let mut inline = value;
            let data = if !indirect && matches!(size, 1 | 2 | 4 | 8) {
                &mut inline as *mut usize as Ptr
            } else {
                if value == 0 {
                    return None;
                }
                value as Ptr
            };
            let boxed = unsafe { (ffi.value_box)(class as Ptr, data) };
            root_object(ffi, boxed)
        }
        CaptureKind::Object => {
            let ffi = managed_ffi().ok()?;
            root_object(ffi, value as Ptr)
        }
    }
}

fn root_object(ffi: ManagedFfi, object: Ptr) -> Option<CapturedArg> {
    if object.is_null() {
        return None;
    }
    let handle = unsafe { (ffi.gchandle_new)(object, false) };
    (handle != 0).then_some(CapturedArg::Object(GcRoot { handle, ffi }))
}

#[derive(Clone, Copy)]
struct TranslatorMethods {
    instance: usize,
    find: usize,
    push: usize,
}
static TRANSLATOR: OnceLock<TranslatorMethods> = OnceLock::new();

// Use xLua's own translator; never manufacture userdata from an unmanaged address.
fn push_managed(state: LuaState, object: Ptr) -> Result<()> {
    let api = api().context("IL2CPP API 尚未就绪")?;
    let methods = if let Some(m) = TRANSLATOR.get() {
        *m
    } else {
        let method = |class, name: &str, argc| -> Result<usize> {
            let m = unsafe { (api.class_get_method_from_name)(class, cstr(name)?.as_ptr(), argc) };
            if m.is_null() {
                bail!("缺少 xLua translator 方法 {name}");
            }
            Ok(m as usize)
        };
        let pool = find_class("XLua", "ObjectTranslatorPool")?;
        let managed = managed_ffi()?;
        let translator_class = find_class("XLua", "ObjectTranslator")?;
        let mut iter = std::ptr::null_mut();
        let mut push = 0;
        loop {
            let candidate = unsafe { (managed.class_get_methods)(translator_class, &mut iter) };
            if candidate.is_null() {
                break;
            }
            if unsafe { CStr::from_ptr((managed.method_get_name)(candidate)) }.to_bytes() != b"Push"
                || unsafe { (api.method_get_param_count)(candidate) } != 2
            {
                continue;
            }
            let ty = unsafe { (managed.method_get_param)(candidate, 1) };
            let name = unsafe { (api.type_get_name)(ty) };
            let matches =
                !name.is_null() && unsafe { CStr::from_ptr(name) }.to_bytes() == b"System.Object";
            if let Some(free) = api.free {
                unsafe { free(name as Ptr) };
            }
            if matches {
                push = candidate as usize;
                break;
            }
        }
        if push == 0 {
            bail!("缺少 xLua Push(IntPtr, Object)");
        }
        let m = TranslatorMethods {
            instance: method(pool, "get_Instance", 0)?,
            find: method(pool, "Find", 1)?,
            push,
        };
        let _ = TRANSLATOR.set(m);
        m
    };
    unsafe {
        let invoke = |method: usize, this: Ptr, args: &mut [Ptr]| -> Result<Ptr> {
            let mut exception = std::ptr::null_mut();
            let result =
                (api.runtime_invoke)(method as Ptr, this, args.as_mut_ptr(), &mut exception);
            if !exception.is_null() {
                bail!("xLua translator 调用失败");
            }
            Ok(result)
        };
        let pool = invoke(methods.instance, std::ptr::null_mut(), &mut [])?;
        if pool.is_null() {
            bail!("xLua translator pool 未初始化");
        }
        let mut l = state;
        let translator = invoke(methods.find, pool, &mut [&mut l as *mut LuaState as Ptr])?;
        if translator.is_null() {
            bail!("Lua 状态没有匹配的 xLua translator");
        }
        let ffi = resolve_ffi()?;
        let top = (ffi.gettop)(state);
        if let Err(e) = invoke(
            methods.push,
            translator,
            &mut [&mut l as *mut LuaState as Ptr, object],
        ) {
            (ffi.settop)(state, top);
            return Err(e);
        }
        if (ffi.gettop)(state) != top + 1 {
            (ffi.settop)(state, top);
            bail!("xLua translator 栈增量异常");
        }
    }
    Ok(())
}

/// `lua_status` 的快照。
pub struct Status {
    pub installed: bool,
    pub hook_code: u64,
    pub env: u64,
    pub state: u64,
    pub executed: u64,
    pub ticks: u64,
    pub failed: u64,
    pub pending: usize,
    pub last_error: Option<String>,
    pub dropped: u64,
}

fn emit(kind: &str, text: impl AsRef<str>) {
    if let Some(host) = crate::plugin::global() {
        host.emit("lua", kind, text);
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn proc(module: Ptr, name: &str) -> Result<Ptr> {
    let name_c = cstr(name)?;
    #[cfg(windows)]
    let address = unsafe { GetProcAddress(module, name_c.as_ptr()) };
    #[cfg(target_os = "android")]
    let address = unsafe { crate::android_native::symbol(module, name_c.as_ptr()) };
    if address.is_null() {
        bail!("xLua / IL2CPP 运行库没有导出 {name}");
    }
    Ok(address)
}

/// 取 xlua.dll 的函数表；已解析过就直接复用。
fn resolve_ffi() -> Result<LuaFfi> {
    if let Some(ffi) = *FFI.lock().unwrap_or_else(|poison| poison.into_inner()) {
        return Ok(ffi);
    }
    #[cfg(windows)]
    let mut module = unsafe { GetModuleHandleW(wide("xlua.dll").as_ptr()) };
    #[cfg(windows)]
    if module.is_null() {
        // 独立宿主/测试进程里 LuaEnv 还没创建时，xlua.dll 可能还没按名字加载；
        // 按系统搜索路径再试一次（测试会把游戏 Plugins 目录加进 PATH）。
        module = unsafe { LoadLibraryW(wide("xlua.dll").as_ptr()) };
    }
    #[cfg(target_os = "android")]
    let module = crate::android_native::loaded_module("libxlua.so")?;
    if module.is_null() {
        bail!("xLua 没有加载（LuaEnv 尚未创建，或 DLL 不在搜索路径里）");
    }
    let ffi = unsafe {
        LuaFfi {
            load_buffer: std::mem::transmute(proc(module, "luaL_loadbufferx")?),
            pcall: std::mem::transmute(proc(module, "lua_pcallk")?),
            tolstring: std::mem::transmute(proc(module, "lua_tolstring")?),
            gettop: std::mem::transmute(proc(module, "lua_gettop")?),
            checkstack: std::mem::transmute(proc(module, "lua_checkstack")?),
            settop: std::mem::transmute(proc(module, "lua_settop")?),
            lua_type: std::mem::transmute(proc(module, "lua_type")?),
            pushvalue: std::mem::transmute(proc(module, "lua_pushvalue")?),
            pushnil: std::mem::transmute(proc(module, "lua_pushnil")?),
            pushinteger: std::mem::transmute(proc(module, "lua_pushinteger")?),
            pushnumber: std::mem::transmute(proc(module, "lua_pushnumber")?),
            pushboolean: std::mem::transmute(proc(module, "lua_pushboolean")?),
            pushlstring: std::mem::transmute(proc(module, "lua_pushlstring")?),
            tointegerx: std::mem::transmute(proc(module, "lua_tointegerx")?),
            toboolean: std::mem::transmute(proc(module, "lua_toboolean")?),
            createtable: std::mem::transmute(proc(module, "lua_createtable")?),
            setfield: std::mem::transmute(proc(module, "lua_setfield")?),
            setglobal: std::mem::transmute(proc(module, "lua_setglobal")?),
            getglobal: std::mem::transmute(proc(module, "lua_getglobal")?),
            rawgeti: std::mem::transmute(proc(module, "lua_rawgeti")?),
            rawseti: std::mem::transmute(proc(module, "lua_rawseti")?),
            tothread: std::mem::transmute(proc(module, "lua_tothread")?),
            pushcclosure: std::mem::transmute(proc(module, "lua_pushcclosure")?),
        }
    };
    *FFI.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(ffi);
    Ok(ffi)
}

/// 按命名空间 + 类名在全部镜像里找类（xLua 可能编进 `Assembly-CSharp`，也可能
/// 在独立的 `XLua.dll` 里）。
pub(super) fn find_class(namespace: &str, name: &str) -> Result<Ptr> {
    let api = api().context("IL2CPP 宿主尚未 attach（没有 il2cpp API 表）")?;
    let ns = cstr(namespace)?;
    let class_name = cstr(name)?;
    let domain = unsafe { (api.domain_get)() };
    if domain.is_null() {
        bail!("IL2CPP domain 未初始化（先让游戏完成启动，或独立宿主里 il2cpp_init 之后）");
    }
    #[cfg(target_os = "android")]
    super::attach_current_thread(&api, domain)?;
    #[cfg(windows)]
    let _registration = super::scope_current_thread(&api, domain)?;
    let mut count = 0usize;
    let assemblies = unsafe { (api.domain_get_assemblies)(domain, &mut count) };
    if !assemblies.is_null() {
        for i in 0..count {
            let assembly = unsafe { *assemblies.add(i) };
            if assembly.is_null() {
                continue;
            }
            let image = unsafe { (api.assembly_get_image)(assembly) };
            if image.is_null() {
                continue;
            }
            let class = unsafe { (api.class_from_name)(image, ns.as_ptr(), class_name.as_ptr()) };
            if !class.is_null() {
                return Ok(class);
            }
        }
    }
    bail!("找不到类 {namespace}.{name}（游戏版本不匹配，或 xLua 尚未初始化）");
}

pub(super) fn find_field(class: Ptr, name: &str) -> Result<Option<Ptr>> {
    let api = api().context("IL2CPP 宿主尚未 attach（没有 il2cpp API 表）")?;
    let mut iter: Ptr = std::ptr::null_mut();
    loop {
        let field = unsafe { (api.class_get_fields)(class, &mut iter) };
        if field.is_null() {
            return Ok(None);
        }
        let field_name = unsafe { (api.field_get_name)(field) };
        if !field_name.is_null() && unsafe { CStr::from_ptr(field_name) }.to_string_lossy() == name
        {
            return Ok(Some(field));
        }
    }
}

/// 解析 `LuaEnv.rawL` 偏移并缓存；返回失败时不会留下半初始化状态。
fn ensure_layout() -> Result<usize> {
    let cached = STATE_OFFSET.load(Ordering::SeqCst);
    if cached != 0 {
        return Ok(cached);
    }
    let api = api().context("IL2CPP 宿主尚未 attach（没有 il2cpp API 表）")?;
    let env_class = find_class(ENV_NAMESPACE, ENV_CLASS)?;
    let field = find_field(env_class, ENV_STATE_FIELD)?
        .context("XLua.LuaEnv 没有 rawL 字段（xLua 版本不匹配）")?;
    let offset = unsafe { (api.field_get_offset)(field) };
    if offset <= 0 || offset > 0x1000 {
        bail!("XLua.LuaEnv.rawL 的偏移异常：{offset}");
    }
    resolve_ffi()?;
    STATE_OFFSET.store(offset as usize, Ordering::SeqCst);
    Ok(offset as usize)
}

/// 从 `LuaEnv` 对象上读 `lua_State*`。
fn state_of(env: Ptr, offset: usize) -> LuaState {
    if env.is_null() || offset == 0 {
        return std::ptr::null_mut();
    }
    unsafe { *((env as *const u8).add(offset) as *const usize) as LuaState }
}

fn last_error_string() -> Option<String> {
    LAST_ERROR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

fn set_last_error(text: Option<String>) {
    *LAST_ERROR
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = text;
}

fn report_dispatch_error(text: String) {
    FAILED.fetch_add(1, Ordering::Relaxed);
    let mut last = LAST_ERROR.lock().unwrap_or_else(|p| p.into_inner());
    if last.as_ref() == Some(&text) {
        return;
    }
    *last = Some(text.clone());
    drop(last);
    emit("error", text);
}

/// 安装 hook：捕获 `LuaEnv`，并在游戏主线程执行排队中的 Lua。返回被 hook 的
/// `Tick` 入口地址。
pub fn install(call_original: bool) -> Result<Option<u64>> {
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    if UNINSTALLING.try_lock().is_err() {
        bail!("Lua 运行时正在卸载");
    }
    let existing = HOOK_CODE.load(Ordering::SeqCst) as u64;
    if existing != 0 && super::trace_hook_matches(existing, tick_callback) {
        RUNNING.store(true, Ordering::SeqCst);
        return Ok(Some(existing));
    }
    invalidate_runtime();
    #[cfg(windows)]
    let _registration = super::scope_api(&api().context("IL2CPP API 尚未就绪")?)?;
    let offset = ensure_layout()?;
    let _ = offset;
    let env_class = find_class(ENV_NAMESPACE, ENV_CLASS)?;

    match install_static4_trace_hook(
        env_class,
        HOOK_METHOD,
        0,
        tick_callback,
        call_original,
        "lua",
    ) {
        Ok(Some(code)) => {
            if !super::trace_hook_matches(code, tick_callback) {
                bail!("LuaEnv.Tick 已由其他原生回调占用");
            }
            HOOK_CODE.store(code as usize, Ordering::SeqCst);
            RUNNING.store(true, Ordering::SeqCst);
            if std::env::var_os("DTNEXT_STANDALONE").is_none() {
                let result = find_class("UnityEngine", "Canvas").and_then(|class| {
                    install_static4_trace_hook(
                        class,
                        "SendWillRenderCanvases",
                        0,
                        frame_callback,
                        true,
                        "lua-frame",
                    )
                });
                match result {
                    Ok(Some(frame)) if super::trace_hook_matches(frame, frame_callback) => {
                        FRAME_CODE.store(frame as usize, Ordering::SeqCst);
                    }
                    other => emit(
                        "warning",
                        format!("UI 帧驱动不可用，保留 Tick 驱动：{other:?}"),
                    ),
                }
            }
            emit(
                "status",
                format!("已 hook XLua.LuaEnv.Tick（{code:#x}），Lua 注入队列已就绪"),
            );
            Ok(Some(code))
        }
        Ok(None) => {
            STATE_OFFSET.store(0, Ordering::SeqCst);
            bail!("XLua.LuaEnv 没有 Tick()（xLua 版本不匹配）");
        }
        Err(err) => {
            STATE_OFFSET.store(0, Ordering::SeqCst);
            Err(err.context("安装 Lua 注入 hook 失败"))
        }
    }
}

fn pending_count() -> usize {
    QUEUE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .len()
}

/// Lua 代码入队；返回当前待执行条数。
pub fn enqueue_user(code: String, chunk: String) -> Result<usize> {
    let mut queue = QUEUE.lock().unwrap_or_else(|poison| poison.into_inner());
    if !RUNNING.load(Ordering::SeqCst) {
        bail!("Lua 运行时已卸载");
    }
    if queue.len() >= MAX_PENDING_JOBS {
        if let Some(index) = queue
            .iter()
            .position(|job| matches!(job, Job::Callback { .. }))
        {
            queue.remove(index);
            DROPPED.fetch_add(1, Ordering::Relaxed);
        } else {
            bail!("Lua 任务队列已满（{MAX_PENDING_JOBS}）");
        }
    }
    queue.push_back(Job::Code {
        generation: GENERATION.load(Ordering::SeqCst),
        code,
        chunk,
    });
    Ok(queue.len())
}

/// Submit without waiting on the serial pipe thread. Execution stays on the
/// captured Lua thread, and status/cancel remain available while waiting.
pub fn automation(action: &str, payload: serde_json::Value) -> Result<serde_json::Value> {
    if action != "submit" {
        return crate::plugin::automation::control(action, payload);
    }
    let submission = crate::plugin::automation::Submission::parse(payload)?;
    install(true)?;
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut queue = QUEUE.lock().unwrap_or_else(|poison| poison.into_inner());
    if !RUNNING.load(Ordering::SeqCst) {
        bail!("Lua 运行时已卸载");
    }
    if queue.len() >= MAX_PENDING_JOBS {
        bail!("Lua 任务队列已满");
    }
    let result = crate::plugin::automation::submit(
        submission,
        GENERATION.load(Ordering::SeqCst),
        ACTIVE_STATE.load(Ordering::SeqCst),
    )?;
    if result["state"] == "pending" {
        let id = result["jobId"].as_u64().context("自动化任务缺少序号")?;
        if !queue
            .iter()
            .any(|job| matches!(job, Job::Automation { id: existing } if *existing == id))
        {
            queue.push_back(Job::Automation { id });
        }
    }
    Ok(result)
}

/// 立即在调用线程执行（独立宿主调试用；游戏里请用排队模式）。
pub fn eval_now(env: Ptr, code: &str, chunk: &str) -> Result<Vec<String>> {
    if cfg!(target_os = "android") {
        bail!("Android 游戏中禁止跨线程立即执行 Lua；请使用排队模式");
    }
    if env.is_null() {
        bail!("lua-eval --now 需要 --object <LuaEnv 对象指针>");
    }
    #[cfg(windows)]
    let _registration = super::scope_api(&api().context("IL2CPP API 尚未就绪")?)?;
    let offset = ensure_layout()?;
    let state = state_of(env, offset);
    if state.is_null() {
        bail!("LuaEnv 的 rawL 是空指针（Lua 状态尚未创建）");
    }
    exec_on_state(state, code, chunk)
}

/// 在游戏主线程清理 Lua 插件，随后撤销原生 hook。
pub fn uninstall() -> Result<bool> {
    let _uninstalling = UNINSTALLING
        .try_lock()
        .map_err(|_| anyhow!("Lua 运行时正在卸载"))?;
    let shutdown = {
        let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
        if RUNNING.load(Ordering::SeqCst) && !stop_before_lua_start() {
            let request = Arc::new(ShutdownRequest::default());
            QUEUE
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push_front(Job::Shutdown(Arc::clone(&request)));
            Some(request)
        } else {
            None
        }
    };
    // 插件的 disable 会调用需要 CONTROL 的原生 API。
    if let Some(request) = shutdown {
        wait_for_shutdown(&request)?;
    }
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    let code = HOOK_CODE.load(Ordering::SeqCst) as u64;
    let frame = FRAME_CODE.load(Ordering::SeqCst) as u64;
    let owned: Vec<u64> = HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .enumerate()
        .filter_map(|(index, slot)| {
            slot.as_ref()
                .filter(|slot| super::trace_hook_matches(slot.code as u64, SLOT_DISPATCHERS[index]))
                .map(|slot| slot.code as u64)
        })
        .collect();
    invalidate_runtime();
    let mut restored = false;
    let mut failures = Vec::new();
    for target in owned
        .into_iter()
        .chain((code != 0 && super::trace_hook_matches(code, tick_callback)).then_some(code))
        .chain((frame != 0 && super::trace_hook_matches(frame, frame_callback)).then_some(frame))
    {
        match unhook_trace_hook(target) {
            Ok(value) => restored |= value,
            Err(err) => {
                // Keep the addresses of driver hooks whose restoration can be retried.
                if target == code {
                    HOOK_CODE.store(code as usize, Ordering::SeqCst);
                }
                if target == frame {
                    FRAME_CODE.store(frame as usize, Ordering::SeqCst);
                }
                failures.push(format!("{target:#x}：{err:#}"));
            }
        }
    }
    if !failures.is_empty() {
        bail!("Lua 调度已停止，以下原生 hook 未撤销：{}", failures.join("；"));
    }
    Ok(restored)
}

fn stop_before_lua_start() -> bool {
    if IN_CALLBACK.swap(true, Ordering::SeqCst) {
        return false;
    }
    // A disposed LuaEnv can leave Unity objects behind. Only skip cleanup if
    // this generation has never entered a Lua state.
    let can_stop = !LUA_STARTED.load(Ordering::SeqCst);
    if can_stop {
        RUNNING.store(false, Ordering::SeqCst);
    }
    IN_CALLBACK.store(false, Ordering::SeqCst);
    can_stop
}

fn wait_for_shutdown(request: &Arc<ShutdownRequest>) -> Result<()> {
    let progress = request.progress.lock().unwrap_or_else(|p| p.into_inner());
    let (mut progress, _) = request
        .ready
        .wait_timeout_while(progress, Duration::from_secs(3), |value| {
            matches!(value, ShutdownProgress::Queued | ShutdownProgress::Started)
        })
        .unwrap_or_else(|p| p.into_inner());
    let result = std::mem::replace(&mut *progress, ShutdownProgress::Cancelled);
    drop(progress);
    match result {
        ShutdownProgress::Finished(result) => {
            result.context("Lua 主线程清理失败，原生 hook 仍在运行")
        }
        ShutdownProgress::Started => {
            bail!("Lua 主线程清理超时，清理可能仍在进行，原生 hook 仍在运行");
        }
        ShutdownProgress::Queued | ShutdownProgress::Cancelled => {
            QUEUE
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .retain(|job| !matches!(job, Job::Shutdown(queued) if Arc::ptr_eq(queued, request)));
            bail!("未等到有效 LuaEnv 执行主线程清理，原生 hook 仍在运行");
        }
    }
}

fn shutdown_on_main_thread(state: LuaState, request: &ShutdownRequest) -> bool {
    {
        let mut progress = request.progress.lock().unwrap_or_else(|p| p.into_inner());
        if !matches!(*progress, ShutdownProgress::Queued) {
            return false;
        }
        *progress = ShutdownProgress::Started;
    }
    let result = if ACTIVE_STATE.load(Ordering::SeqCst) != state as usize {
        Err(anyhow!("当前帧的 LuaEnv 已更换，请重试"))
    } else {
        cleanup_lua(state)
    };
    let mut progress = request.progress.lock().unwrap_or_else(|p| p.into_inner());
    if matches!(*progress, ShutdownProgress::Started) {
        if result.is_ok() {
            RUNNING.store(false, Ordering::SeqCst);
        }
        *progress = ShutdownProgress::Finished(result);
        request.ready.notify_one();
    }
    true
}

fn cleanup_lua(state: LuaState) -> Result<()> {
    exec_on_state(
        state,
        r#"
            if DTNEXT_MANAGER and DTNEXT_MANAGER.Shutdown then
                local ok, err = DTNEXT_MANAGER:Shutdown()
                if not ok then error(err, 0) end
            elseif next(DTNEXT_PLUGINS or {}) or (DTNEXT_MANAGER and next(DTNEXT_MANAGER.localPlugins or {})) then
                error('插件管理器不可用', 0)
            end
            if DTNEXT_OVERLAY then
                DTNEXT_OVERLAY:Destroy()
                DTNEXT_OVERLAY = nil
            end
        "#,
        "shutdown",
    )
    .map(|_| ())
}

fn invalidate_runtime() {
    RUNNING.store(false, Ordering::SeqCst);
    crate::plugin::hotkeys::release_ui();
    crate::plugin::automation::cancel_all("Lua 运行时已卸载或重新安装，未完成的自动化任务已取消");
    let _ = super::tcp::stop();
    let _ = super::hgsdk::stop();
    crate::plugin::recording::close_active();
    crate::plugin::battle_video::close_active();
    let _ = crate::plugin::network::dispatch("stop", serde_json::json!({}));
    EVERY_FRAME.store(false, Ordering::Relaxed);
    GENERATION.fetch_add(1, Ordering::SeqCst);
    HOOK_CODE.store(0, Ordering::SeqCst);
    FRAME_CODE.store(0, Ordering::SeqCst);
    LUA_THREAD.store(0, Ordering::SeqCst);
    *ENV_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = None;
    STARTING_ENVS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clear();
    *LAST_FRAME.lock().unwrap_or_else(|p| p.into_inner()) = None;
    ENV.store(0, Ordering::SeqCst);
    ACTIVE_STATE.store(0, Ordering::SeqCst);
    LUA_STARTED.store(false, Ordering::SeqCst);
    for slot in HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter_mut()
        .flatten()
    {
        slot.bindings.clear();
        slot.managed.clear();
    }
    QUEUE_FIRST.store(false, Ordering::Relaxed);
    let pending = std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|p| p.into_inner()));
    let cancelled = pending
        .iter()
        .filter(|job| matches!(job, Job::Code { .. }))
        .count();
    if cancelled > 0 {
        DROPPED.fetch_add(cancelled as u64, Ordering::Relaxed);
        emit(
            "warning",
            format!("Lua 运行时重置，已取消 {cancelled} 条排队命令"),
        );
    }
    *LAST_PLUGIN_UPDATE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = None;
}

pub fn status() -> Status {
    let env = ENV.load(Ordering::SeqCst);
    let code = HOOK_CODE.load(Ordering::SeqCst) as u64;
    let installed = code != 0
        && RUNNING.load(Ordering::SeqCst)
        && super::trace_hook_matches(code, tick_callback);
    let state = ACTIVE_STATE.load(Ordering::SeqCst);
    Status {
        installed,
        hook_code: if installed { code } else { 0 },
        env: env as u64,
        state: state as u64,
        executed: EXECUTED.load(Ordering::Relaxed),
        ticks: TICKS.load(Ordering::Relaxed),
        failed: FAILED.load(Ordering::Relaxed),
        pending: QUEUE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len(),
        last_error: last_error_string(),
        dropped: DROPPED.load(Ordering::Relaxed),
    }
}

fn host_ready(env: usize, state: usize, offset: usize) -> bool {
    let owner = ACTIVE_STATE.load(Ordering::SeqCst);
    if owner != 0 {
        if owner == state && ENV.load(Ordering::SeqCst) == env {
            return true;
        }
        // A secondary LuaEnv must not install a second set of process-wide plugins.
        let root = ENV_ROOT.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let still_active = match root {
            Some(root) => {
                let previous = unsafe { (root.ffi.gchandle_target)(root.handle) };
                state_of(previous, offset) as usize == owner
            }
            // Without a handle, only a new rawL on the original env proves disposal.
            None => ENV.load(Ordering::SeqCst) != env,
        };
        if still_active {
            return false;
        }
        release_active_state();
    }
    candidate_ready(env, state)
}

fn candidate_ready(env: usize, state: usize) -> bool {
    if !cfg!(windows) || std::env::var_os("DTNEXT_STANDALONE").is_some() {
        return true;
    }
    let mut candidates = STARTING_ENVS.lock().unwrap_or_else(|p| p.into_inner());
    if !candidates.contains(&(env, state)) {
        if candidates.len() >= 16 {
            candidates.pop_front();
        }
        candidates.push_back((env, state));
        return false;
    }
    candidates.clear();
    true
}

unsafe extern "C" fn tick_callback(a: usize, _b: usize, _c: usize, _d: usize) {
    let env = a as Ptr;
    if env.is_null() || !RUNNING.load(Ordering::SeqCst) {
        return;
    }
    if IN_CALLBACK.swap(true, Ordering::SeqCst) {
        return;
    }
    if !RUNNING.load(Ordering::SeqCst) {
        IN_CALLBACK.store(false, Ordering::SeqCst);
        return;
    }
    TICKS.fetch_add(1, Ordering::Relaxed);
    let offset = STATE_OFFSET.load(Ordering::SeqCst);
    let state = state_of(env, offset);
    if state.is_null() {
        STARTING_ENVS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|&(env, _)| env != a);
        if ENV.load(Ordering::SeqCst) == a {
            release_active_state();
        }
        IN_CALLBACK.store(false, Ordering::SeqCst);
        return;
    }
    if !host_ready(a, state as usize, offset) {
        IN_CALLBACK.store(false, Ordering::SeqCst);
        return;
    }
    ENV.store(a, Ordering::SeqCst);
    LUA_THREAD.store(current_thread_id(), Ordering::SeqCst);
    {
        let mut root = ENV_ROOT.lock().unwrap_or_else(|p| p.into_inner());
        if root.is_none() {
            if let Ok(ffi) = managed_ffi() {
                let handle = (ffi.gchandle_new)(env, false);
                if handle != 0 {
                    *root = Some(Arc::new(GcRoot { handle, ffi }));
                }
            }
        }
    }
    LUA_STARTED.store(true, Ordering::SeqCst);
    ACTIVE_STATE.store(state as usize, Ordering::SeqCst);
    if let Err(err) = ensure_plugins(state) {
        EVERY_FRAME.store(false, Ordering::Relaxed);
        if let Err(reset) = mark_state(state, "DTNEXT_MANAGER_READY", 0) {
            report_dispatch_error(format!("清除 Lua 管理器状态失败：{reset:#}"));
        }
        report_dispatch_error(format!("Lua 插件初始化失败：{err:#}"));
    }
    if !canvas_active() {
        dispatch_frame(state, true);
    } else {
        drain(state);
    }
    IN_CALLBACK.store(false, Ordering::SeqCst);
}

fn release_active_state() {
    let previous = ACTIVE_STATE.swap(0, Ordering::SeqCst);
    if previous != 0 {
        GENERATION.fetch_add(1, Ordering::SeqCst);
        ENV.store(0, Ordering::SeqCst);
        *ENV_ROOT.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *LAST_FRAME.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *LAST_PLUGIN_UPDATE.lock().unwrap_or_else(|p| p.into_inner()) = None;
        QUEUE_FIRST.store(false, Ordering::Relaxed);
        for slot in HOOK_SLOTS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter_mut()
            .flatten()
        {
            slot.bindings.remove(&previous);
            slot.managed.remove(&previous);
        }
        EVERY_FRAME.store(false, Ordering::Relaxed);
        crate::plugin::hotkeys::release_ui();
        crate::plugin::automation::cancel_owner(previous);
    }
}

fn canvas_active() -> bool {
    FRAME_CODE.load(Ordering::SeqCst) != 0
        && LAST_FRAME
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|at| at.elapsed() < Duration::from_millis(100))
}

// Canvas invokes on the Unity main thread. A GC root keeps the managed env valid;
// rawL is checked every time so a disposed LuaEnv is never entered again.
unsafe extern "C" fn frame_callback(_: usize, _: usize, _: usize, _: usize) {
    if !RUNNING.load(Ordering::SeqCst) || current_thread_id() != LUA_THREAD.load(Ordering::SeqCst) {
        return;
    }
    if IN_CALLBACK.swap(true, Ordering::SeqCst) {
        return;
    }
    let root = ENV_ROOT.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(root) = root.filter(|_| RUNNING.load(Ordering::SeqCst)) {
        let state = state_of(
            (root.ffi.gchandle_target)(root.handle),
            STATE_OFFSET.load(Ordering::SeqCst),
        );
        if state.is_null() || state as usize != ACTIVE_STATE.load(Ordering::SeqCst) {
            release_active_state();
        } else {
            let slow_frame = {
                let mut last = LAST_FRAME.lock().unwrap_or_else(|p| p.into_inner());
                let due = !last.is_some_and(|at| at.elapsed() < Duration::from_millis(33));
                if due {
                    *last = Some(Instant::now());
                }
                due
            };
            if slow_frame || EVERY_FRAME.load(Ordering::Relaxed) {
                dispatch_frame(state, slow_frame);
            }
        }
    }
    IN_CALLBACK.store(false, Ordering::SeqCst);
}

fn manager_ready(state: LuaState) -> bool {
    RUNNING.load(Ordering::SeqCst)
        && state_generation(state, "DTNEXT_MANAGER_READY").unwrap_or(0) == 1
}

fn dispatch_frame(state: LuaState, slow_frame: bool) {
    if EVERY_FRAME.load(Ordering::Relaxed) && manager_ready(state) {
        if let Err(err) = call_global(state, "DTNEXT_EVERY_FRAME", None) {
            report_dispatch_error(format!("战斗帧回调失败：{err:#}"));
        }
    }
    if slow_frame {
        // 即使核心模块加载失败，也要允许主线程处理卸载和诊断请求。
        drain(state);
        if manager_ready(state) {
            crate::plugin::overlay::record_pulse();
            if let Err(err) = call_global(state, "DTNEXT_FRAME", None) {
                report_dispatch_error(format!("UI 帧回调失败：{err:#}"));
            }
        }
    }
}

fn call_global(state: LuaState, name: &str, deadline: Option<f64>) -> Result<()> {
    let ffi = resolve_ffi()?;
    let key = cstr(name)?;
    unsafe {
        let top = (ffi.gettop)(state);
        if (ffi.getglobal)(state, key.as_ptr()) != LUA_TFUNCTION {
            (ffi.settop)(state, top);
            bail!("缺少 Lua 回调 {name}");
        }
        if let Some(end) = deadline {
            (ffi.pushnumber)(state, end);
        }
        if (ffi.pcall)(state, i32::from(deadline.is_some()), 0, 0, 0, std::ptr::null_mut()) != 0 {
            bail!("{}", take_error(state, top, &ffi));
        }
        (ffi.settop)(state, top);
    }
    Ok(())
}

fn call_automation(
    state: LuaState,
    command: &str,
    params: &serde_json::Value,
) -> Result<serde_json::Value> {
    let ffi = resolve_ffi()?;
    let name = cstr("DTNEXT_AUTOMATION_CALL")?;
    unsafe {
        let top = (ffi.gettop)(state);
        let result = (|| -> Result<serde_json::Value> {
            if (ffi.checkstack)(state, 512) == 0 {
                bail!("Lua 栈空间不足");
            }
            if (ffi.getglobal)(state, name.as_ptr()) != LUA_TFUNCTION {
                bail!("结构化自动化模块尚未加载；请检查插件加载错误");
            }
            (ffi.pushlstring)(state, command.as_ptr() as *const c_char, command.len());
            push_json(&ffi, state, params);
            let rc = (ffi.pcall)(state, 2, 1, 0, 0, std::ptr::null_mut());
            let mut len = 0usize;
            let ptr = (ffi.tolstring)(state, -1, &mut len);
            if rc != 0 {
                let message = if ptr.is_null() {
                    "Lua 自动化操作失败".into()
                } else {
                    String::from_utf8_lossy(std::slice::from_raw_parts(
                        ptr as *const u8,
                        len.min(8192),
                    ))
                    .into_owned()
                };
                bail!("{message}");
            }
            if ptr.is_null() {
                bail!("自动化操作没有返回 JSON 字符串");
            }
            if len > crate::plugin::automation::MAX_RESULT {
                bail!("自动化结果超过 1 MiB，请缩小查询范围");
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
            dtnext_json::from_slice(bytes).context("自动化操作返回了无效 JSON")
        })();
        (ffi.settop)(state, top);
        result
    }
}

/// 把队列里最近的几条拿去执行（在游戏主线程）。
fn monotonic_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

fn drain(state: LuaState) {
    // Reserve progress for periodic work under sustained queue pressure. A shutdown
    // request always takes precedence. Running callbacks cannot be preempted.
    let deadline = monotonic_seconds() + 0.004;
    let stopping = matches!(
        QUEUE.lock().unwrap_or_else(|p| p.into_inner()).front(),
        Some(Job::Shutdown(_))
    );
    let queue_first = stopping || QUEUE_FIRST.swap(false, Ordering::Relaxed);
    if !queue_first {
        update_plugins(state, deadline);
    }
    let mut handled = 0usize;
    while handled < DRAIN_PER_TICK * 8 {
        if !RUNNING.load(Ordering::SeqCst) {
            break;
        }
        if (handled > 0 || !queue_first) && monotonic_seconds() >= deadline {
            break;
        }
        let next = {
            let mut queue = QUEUE.lock().unwrap_or_else(|poison| poison.into_inner());
            queue.pop_front()
        };
        let Some(job) = next else {
            break;
        };
        handled += 1;
        let result = match job {
            Job::Shutdown(request) => {
                if shutdown_on_main_thread(state, &request) {
                    return;
                }
                continue;
            }
            Job::Automation { id } => {
                let Some(work) = crate::plugin::automation::take(
                    id,
                    GENERATION.load(Ordering::SeqCst),
                    state as usize,
                ) else {
                    continue;
                };
                let outcome = call_automation(state, &work.command, &work.params);
                crate::plugin::automation::finish(id, outcome);
                EXECUTED.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            Job::Code {
                generation,
                code,
                chunk,
            } => {
                if generation != GENERATION.load(Ordering::SeqCst) {
                    Err(anyhow!("Lua 环境已切换，取消旧环境的排队命令"))
                } else {
                    exec_on_state(state, &code, &chunk)
                }
            }
            Job::Callback {
                slot,
                owner,
                binding,
                generation,
                captured_ms,
                battle_time,
                args,
            } => {
                if owner != state as usize
                    || generation != GENERATION.load(Ordering::SeqCst)
                    || !binding_current(slot, owner, binding)
                {
                    continue;
                }
                exec_callback(state, slot, &args, captured_ms, battle_time)
            }
        };
        match result {
            Ok(results) => {
                EXECUTED.fetch_add(1, Ordering::Relaxed);
                // 没有返回值的 chunk（叠加层 Pulse/喂日志等内部驱动）不产生事件，
                // 否则每 100ms 一条会把事件环刷爆、还会被叠加层再喂回来。
                if results.is_empty() {
                    continue;
                }
                let text = format!(
                    "Lua 执行成功，返回 {} 条：{}",
                    results.len(),
                    results.join(" | ")
                );
                emit("lua", text);
            }
            Err(err) => {
                FAILED.fetch_add(1, Ordering::Relaxed);
                let text = format!("Lua 执行失败：{err:#}");
                set_last_error(Some(text.clone()));
                emit("error", text);
            }
        }
    }
    if queue_first && !stopping && monotonic_seconds() < deadline {
        update_plugins(state, deadline);
    }
    if monotonic_seconds() >= deadline {
        BUDGET_OVERRUNS.fetch_add(1, Ordering::Relaxed);
        if handled == 0 && pending_count() > 0 {
            QUEUE_FIRST.store(true, Ordering::Relaxed);
        }
    }
}

/// 插件轮询独立于叠加层的显隐和启用状态。
fn update_plugins(state: LuaState, deadline: f64) {
    if !manager_ready(state) {
        return;
    }
    let mut last = LAST_PLUGIN_UPDATE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if last.is_some_and(|at| at.elapsed() < Duration::from_millis(100)) {
        return;
    }
    *last = Some(Instant::now());
    drop(last);
    if let Err(err) = call_global(state, "DTNEXT_UPDATE", Some(deadline)) {
        report_dispatch_error(format!("插件调度失败：{err:#}"));
    }
}

/// 在给定 Lua 状态上执行一段源码，返回字符串化后的返回值。
fn exec_on_state(state: LuaState, code: &str, chunk: &str) -> Result<Vec<String>> {
    let ffi = resolve_ffi()?;
    let code_c = CString::new(code).context("Lua 源码里不能包含 NUL 字节")?;
    // 以 `=` 开头才是「文件名式」chunk 名；否则 Lua 会把源码片段本身当名字，
    // 报错信息里就会是一大段 `[string "..."]`。
    let chunk_label = if chunk.starts_with('=') || chunk.starts_with('@') {
        chunk.to_string()
    } else {
        format!("={chunk}")
    };
    let chunk_c = cstr(&chunk_label)?;
    let top = unsafe { (ffi.gettop)(state) };

    let load_rc = unsafe {
        (ffi.load_buffer)(
            state,
            code_c.as_ptr(),
            code.len(),
            chunk_c.as_ptr(),
            std::ptr::null(),
        )
    };
    if load_rc != 0 {
        let err = unsafe { take_error(state, top, &ffi) };
        return Err(anyhow!("Lua 语法错误：{err}"));
    }

    let status = unsafe { (ffi.pcall)(state, 0, LUA_MULTRET, 0, 0, std::ptr::null_mut()) };
    if status != 0 {
        let err = unsafe { take_error(state, top, &ffi) };
        return Err(anyhow!("Lua 运行错误：{err}"));
    }

    // `lua_pcallk` 的返回值是状态码（0 = LUA_OK），不是结果个数；
    // 结果个数要看调用前后的栈顶差。
    let after = unsafe { (ffi.gettop)(state) };
    let count = (after - top).clamp(0, MAX_RESULTS);
    let mut values = Vec::with_capacity(count as usize);
    for i in 0..count {
        let index = top + 1 + i;
        let mut len = 0usize;
        let ptr = unsafe { (ffi.tolstring)(state, index, &mut len) };
        if ptr.is_null() {
            values.push("<非字符串值>".to_string());
        } else {
            let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
            values.push(String::from_utf8_lossy(bytes).into_owned());
        }
    }
    unsafe { (ffi.settop)(state, top) };
    Ok(values)
}

fn exec_callback(
    state: LuaState,
    slot: usize,
    args: &[CapturedArg; 4],
    captured_ms: u64,
    battle_time: Option<f64>,
) -> Result<Vec<String>> {
    let ffi = resolve_ffi()?;
    let managed = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner())[slot]
        .as_ref()
        .is_some_and(|s| s.managed.contains(&(state as usize)));
    let top = unsafe { (ffi.gettop)(state) };
    unsafe {
        let global = cstr(&format!("DTNEXT_HOOK_{slot}"))?;
        if (ffi.getglobal)(state, global.as_ptr()) != LUA_TFUNCTION {
            (ffi.settop)(state, top);
            return Ok(Vec::new());
        }
        for arg in args {
            match arg {
                CapturedArg::Raw(value) => (ffi.pushinteger)(state, *value as i64),
                CapturedArg::Null if managed => (ffi.pushnil)(state),
                CapturedArg::Null => (ffi.pushinteger)(state, 0),
                CapturedArg::String(None) => (ffi.pushnil)(state),
                CapturedArg::String(Some(text)) => {
                    (ffi.pushlstring)(state, text.as_ptr() as *const c_char, text.len());
                }
                CapturedArg::Object(root) if managed => {
                    if let Err(e) = push_managed(state, (root.ffi.gchandle_target)(root.handle)) {
                        (ffi.settop)(state, top);
                        return Err(e);
                    }
                }
                CapturedArg::Object(root) => (ffi.pushinteger)(
                    state,
                    (root.ffi.gchandle_target)(root.handle) as usize as i64,
                ),
            }
        }
        (ffi.pushinteger)(state, captured_ms as i64);
        let nargs = if let Some(time) = battle_time {
            (ffi.pushnumber)(state, time);
            6
        } else {
            5
        };
        let result = (ffi.pcall)(state, nargs, 0, 0, 0, std::ptr::null_mut());
        if result != 0 {
            return Err(anyhow!(
                "Lua hook 回调失败：{}",
                take_error(state, top, &ffi)
            ));
        }
        (ffi.settop)(state, top);
    }
    Ok(Vec::new())
}

/// 读栈顶错误信息并恢复栈。
unsafe fn take_error(state: LuaState, top: c_int, ffi: &LuaFfi) -> String {
    let mut len = 0usize;
    let ptr = (ffi.tolstring)(state, -1, &mut len);
    let message = if ptr.is_null() {
        "（错误对象不是字符串，无法读取）".to_string()
    } else {
        let bytes = std::slice::from_raw_parts(ptr as *const u8, len);
        String::from_utf8_lossy(bytes).into_owned()
    };
    (ffi.settop)(state, top);
    message
}

// ===== Lua 插件 API =====
//
// 注册给 Lua 的全局表 `dtnext`：
//   dtnext.trace_hook(ns, cls, method, argc, call_original, cb) -> code|nil
//       在 managed 方法入口装 trace hook；回调（在游戏主线程、下一次 Tick 时）
//       调用 cb(a,b,c,d)：字符串现场复制，其他托管对象 GCHandle 保活；数值原样传递。
//   dtnext.string(obj) -> string|nil    接受已复制字符串或回调期间有效的对象指针
//   dtnext.emit(plugin, kind, text)     往事件环发一条事件（会显示在叠加层）
//   dtnext.find_class(ns, cls) -> ptr|nil
//   DTNEXT_CONFIG = { skipOriginal = bool }
//
// 32 个固定 dispatcher 分配给不同方法入口，发布后保留签名，同目标重载复用原槽。
// 第七参 true 使用 xLua 托管对象；第五个回调参数是原生入口的 UTC 毫秒时间。
// 字符串副本/托管句柄作为有界队列的所有权数据，不再把裸地址拼成待执行源码。
// 回调保存在各 LuaEnv 的全局 `DTNEXT_HOOK_<槽号>`，协程归一到同一主状态。

const LUA_TFUNCTION: c_int = 6;
const LUA_TSTRING: c_int = 4;
const LUA_HOOK_SLOTS: usize = 32;

struct HookSlot {
    filter_log: bool,
    filter_battle: bool,
    battle_clock: Option<usize>,
    // Published native dispatchers keep this slot's signature for process life.
    // This prevents a late retired callback from interpreting a new target's arguments.
    code: usize,
    kinds: [CaptureKind; 4],
    bindings: HashMap<usize, u64>,
    managed: std::collections::HashSet<usize>,
}
static HOOK_SLOTS: Mutex<[Option<HookSlot>; LUA_HOOK_SLOTS]> =
    Mutex::new([const { None }; LUA_HOOK_SLOTS]);

#[path = "../lua/sources.rs"]
mod lua_sources;

unsafe fn arg_str(ffi: &LuaFfi, state: LuaState, index: c_int) -> Option<String> {
    let mut len = 0usize;
    let ptr = (ffi.tolstring)(state, index, &mut len);
    if ptr.is_null() {
        return None;
    }
    Some(String::from_utf8_lossy(std::slice::from_raw_parts(ptr as *const u8, len)).into_owned())
}

unsafe fn arg_int(ffi: &LuaFfi, state: LuaState, index: c_int) -> Option<i64> {
    let mut isnum: c_int = 0;
    let value = (ffi.tointegerx)(state, index, &mut isnum);
    if isnum == 0 {
        None
    } else {
        Some(value)
    }
}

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
    match super::api().and_then(|api| super::read_string_with_api(&api, ptr)) {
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

fn binding_current(slot: usize, owner: usize, binding: u64) -> bool {
    HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(slot)
        .and_then(Option::as_ref)
        .and_then(|slot| slot.bindings.get(&owner))
        == Some(&binding)
}

fn dispatch_slot(slot: usize, a: usize, b: usize, c: usize, d: usize) {
    if !RUNNING.load(Ordering::SeqCst) {
        return;
    }
    let owner = ACTIVE_STATE.load(Ordering::SeqCst);
    let generation = GENERATION.load(Ordering::SeqCst);
    let (kinds, binding, filter_log, filter_battle, battle_clock) = {
        let slots = HOOK_SLOTS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let Some(meta) = slots[slot].as_ref() else {
            return;
        };
        let Some(binding) = meta.bindings.get(&owner) else {
            return;
        };
        (meta.kinds, *binding, meta.filter_log, meta.filter_battle, meta.battle_clock)
    };
    if filter_log && !crate::plugin::config::accepts_log(c) {
        return;
    }
    if filter_battle {
        let Some(api) = api() else { return };
        let Some(url) = (unsafe { super::read_string_with_api(&api, b as Ptr) }) else {
            return;
        };
        let path = url.split('?').next().unwrap_or("");
        if !path.ends_with("/quest/battleStart") && !path.ends_with("/quest/battleFinish") {
            return;
        }
        #[cfg(windows)]
        let oversized = c == 0 || unsafe { *((c as *const u8).add(16) as *const i32) } > 256 * 1024;
        #[cfg(target_os = "android")]
        let oversized =
            c == 0 || !(0..=256 * 1024).contains(&unsafe { (api.string_length)(c as Ptr) });
        if oversized {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }
    // Check backpressure before pinning managed objects or copying value
    // argument structs. The final locked check still covers concurrent producers.
    if QUEUE.lock().unwrap_or_else(|p| p.into_inner()).len() >= CALLBACK_BACKLOG_LIMIT {
        CALLBACK_BACKPRESSURE.fetch_add(1, Ordering::Relaxed);
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let battle_time = battle_clock.and_then(|field| {
        let api = api()?;
        let mut raw: i64 = 0;
        unsafe { (api.field_static_get_value)(field as Ptr, (&mut raw as *mut i64).cast()) };
        // Torappu.FP is one signed Q32.32 value.
        let time = raw as f64 / 4_294_967_296.0;
        (0.0..86_400.0).contains(&time).then_some(time)
    });
    let [Some(a), Some(b), Some(c), Some(d)] = [
        capture_arg(kinds[0], a),
        capture_arg(kinds[1], b),
        capture_arg(kinds[2], c),
        capture_arg(kinds[3], d),
    ] else {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    };
    // Use the same lock order as unhook, so retired callbacks cannot be
    // enqueued again after the owner has purged its pending jobs.
    let slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
    if slots[slot].as_ref().and_then(|meta| meta.bindings.get(&owner)) != Some(&binding) {
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|poison| poison.into_inner());
    if !RUNNING.load(Ordering::SeqCst) || generation != GENERATION.load(Ordering::SeqCst) {
        return;
    }
    if queue.len() >= CALLBACK_BACKLOG_LIMIT {
        CALLBACK_BACKPRESSURE.fetch_add(1, Ordering::Relaxed);
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    queue.push_back(Job::Callback {
        slot,
        owner,
        binding,
        generation,
        captured_ms: crate::plugin::recording::now_ms(),
        battle_time,
        args: [a, b, c, d],
    });
}

unsafe extern "C" fn lua_hook_slot_0(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(0, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_1(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(1, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_2(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(2, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_3(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(3, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_4(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(4, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_5(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(5, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_6(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(6, a, b, c, d);
}
unsafe extern "C" fn lua_hook_slot_7(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(7, a, b, c, d);
}

unsafe extern "C" fn lua_hook_slot<const N: usize>(a: usize, b: usize, c: usize, d: usize) {
    dispatch_slot(N, a, b, c, d);
}
static SLOT_DISPATCHERS: [super::TraceHook; LUA_HOOK_SLOTS] = [
    lua_hook_slot_0,
    lua_hook_slot_1,
    lua_hook_slot_2,
    lua_hook_slot_3,
    lua_hook_slot_4,
    lua_hook_slot_5,
    lua_hook_slot_6,
    lua_hook_slot_7,
    lua_hook_slot::<8>,
    lua_hook_slot::<9>,
    lua_hook_slot::<10>,
    lua_hook_slot::<11>,
    lua_hook_slot::<12>,
    lua_hook_slot::<13>,
    lua_hook_slot::<14>,
    lua_hook_slot::<15>,
    lua_hook_slot::<16>,
    lua_hook_slot::<17>,
    lua_hook_slot::<18>,
    lua_hook_slot::<19>,
    lua_hook_slot::<20>,
    lua_hook_slot::<21>,
    lua_hook_slot::<22>,
    lua_hook_slot::<23>,
    lua_hook_slot::<24>,
    lua_hook_slot::<25>,
    lua_hook_slot::<26>,
    lua_hook_slot::<27>,
    lua_hook_slot::<28>,
    lua_hook_slot::<29>,
    lua_hook_slot::<30>,
    lua_hook_slot::<31>,
];

fn hook_signature(
    class: Ptr,
    method: &str,
    argc: c_int,
    call_original: bool,
) -> Result<(usize, [CaptureKind; 4])> {
    let api = api().context("IL2CPP API 尚未就绪")?;
    let managed = managed_ffi()?;
    let method = unsafe { (api.class_get_method_from_name)(class, cstr(method)?.as_ptr(), argc) };
    if method.is_null() {
        bail!("找不到 trace hook 目标方法");
    }
    let ret = unsafe { (api.method_get_return_type)(method) };
    if !call_original {
        let name = unsafe { (api.type_get_name)(ret) };
        let is_void =
            !name.is_null() && unsafe { CStr::from_ptr(name) }.to_bytes() == b"System.Void";
        if let Some(free) = api.free {
            if !name.is_null() {
                unsafe { free(name as Ptr) };
            }
        }
        if !is_void {
            bail!("非 void trace 必须保留原方法，不能返回未定义寄存器值");
        }
    }
    let ret_class = unsafe { (api.class_from_type)(ret) };
    if !ret_class.is_null()
        && unsafe { (api.class_is_valuetype)(ret_class) }
        && unsafe { (api.class_value_size)(ret_class, std::ptr::null_mut()) } > 8
    {
        bail!("trace 不支持隐藏返回缓冲区的结构体返回值");
    }
    let code = unsafe { *(method as *const usize) };
    if code == 0 {
        bail!("trace hook 方法入口为空");
    }
    let flags = api
        .method_get_flags
        .context("缺少 il2cpp_method_get_flags，无法安全识别参数")?;
    let mut impl_flags = 0;
    let is_static = unsafe { flags(method, &mut impl_flags) } & super::METHOD_STATIC != 0;
    let mut kinds = [CaptureKind::Raw; 4];
    let offset = if is_static {
        0
    } else {
        if unsafe { (api.class_is_valuetype)(class) } {
            bail!("异步 trace 暂不支持值类型实例的 this 指针");
        }
        kinds[0] = CaptureKind::Object;
        1
    };
    let count = unsafe { (api.method_get_param_count)(method) } as usize;
    for index in 0..count.min(4 - offset) {
        let ty = unsafe { (managed.method_get_param)(method, index as u32) };
        if ty.is_null() {
            bail!("无法识别 trace 参数类型");
        }
        let byref = unsafe { (managed.type_is_byref)(ty) };
        let name_ptr = unsafe { (api.type_get_name)(ty) };
        if name_ptr.is_null() {
            bail!("无法解析 trace 参数类型");
        }
        let name = unsafe { CStr::from_ptr(name_ptr) }
            .to_string_lossy()
            .into_owned();
        if let Some(free) = api.free {
            unsafe { free(name_ptr as Ptr) };
        }
        let name = name.trim_end_matches('&');
        if name.contains('*') {
            bail!("异步 trace 暂不支持裸指针参数");
        }
        if byref {
            let class = unsafe { (api.class_from_type)(ty) };
            if class.is_null()
                || !unsafe { (api.class_is_valuetype)(class) }
                || unsafe { (managed.class_is_enum)(class) }
                || name.starts_with("System.")
            {
                bail!("异步 trace 仅支持按引用传递的自定义值类型快照");
            }
            let size = unsafe { (api.class_value_size)(class, std::ptr::null_mut()) };
            if size == 0 || size > 65536 {
                bail!("trace 值类型大小异常");
            }
            kinds[index + offset] = CaptureKind::Value {
                class: class as usize,
                size,
                indirect: true,
            };
            continue;
        }
        kinds[index + offset] = if name == "System.String" {
            CaptureKind::String
        } else {
            let parameter_class = unsafe { (api.class_from_type)(ty) };
            if parameter_class.is_null() {
                bail!("无法识别 trace 参数的托管类型");
            }
            if matches!(name, "System.Single" | "System.Double") {
                bail!("trace 不支持 XMM 浮点参数");
            } else if unsafe { (api.class_is_valuetype)(parameter_class) } {
                let enum_type = if unsafe { (managed.class_is_enum)(parameter_class) } {
                    let ty = unsafe { (managed.enum_basetype)(parameter_class) };
                    let ptr = unsafe { (api.type_get_name)(ty) };
                    if ptr.is_null() {
                        bail!("无法识别枚举基础类型");
                    }
                    let name = unsafe { CStr::from_ptr(ptr) }
                        .to_string_lossy()
                        .into_owned();
                    if let Some(free) = api.free {
                        unsafe { free(ptr as Ptr) };
                    }
                    Some(name)
                } else {
                    None
                };
                if let Some(scalar) = scalar_kind(enum_type.as_deref().unwrap_or(name)) {
                    scalar
                } else {
                    if cfg!(target_os = "android") {
                        // AAPCS64 aggregates may consume several X registers or
                        // SIMD registers. The four-scalar callback cannot decode
                        // them using the Windows x64 by-value/indirect rule.
                        bail!("Android trace 不支持按值结构体参数，请使用托管对象或标量目标");
                    }
                    let size =
                        unsafe { (api.class_value_size)(parameter_class, std::ptr::null_mut()) };
                    if size == 0 || size > 65536 {
                        bail!("trace 值类型大小异常");
                    }
                    CaptureKind::Value {
                        class: parameter_class as usize,
                        size,
                        indirect: !matches!(size, 1 | 2 | 4 | 8),
                    }
                }
            } else {
                CaptureKind::Object
            }
        };
    }
    Ok((code, kinds))
}
fn scalar_kind(name: &str) -> Option<CaptureKind> {
    let (bits, signed) = match name {
        "System.Boolean" | "System.Byte" => (8, false),
        "System.SByte" => (8, true),
        "System.Char" | "System.UInt16" => (16, false),
        "System.Int16" => (16, true),
        "System.UInt32" => (32, false),
        "System.Int32" => (32, true),
        "System.Int64" | "System.UInt64" | "System.IntPtr" | "System.UIntPtr" => {
            return Some(CaptureKind::Raw)
        }
        _ => return None,
    };
    Some(CaptureKind::Scalar { bits, signed })
}

fn main_state(state: LuaState) -> Result<LuaState> {
    let ffi = resolve_ffi()?;
    let top = unsafe { (ffi.gettop)(state) };
    // Lua 5.3 的 registry[1] 为主线程；协程与主线程共享回调的全局环境。
    let main = unsafe {
        (ffi.rawgeti)(state, -1_001_000, 1);
        let main = (ffi.tothread)(state, -1);
        (ffi.settop)(state, top);
        main
    };
    if main.is_null() {
        bail!("无法取得 Lua 主线程");
    }
    Ok(main)
}

fn combat_clock_field() -> Option<usize> {
    let api = api()?;
    let controller = find_class("Torappu.Battle", "BattleController").ok()?;
    let field = find_field(controller, "s_fixedPlayTime").ok()??;
    let fp = find_class("Torappu", "FP").ok()?;
    unsafe {
        let ty = (api.field_get_type)(field);
        if ty.is_null()
            || (api.field_get_flags)(field) & super::FIELD_STATIC == 0
            || (api.class_from_type)(ty) != fp
            || (api.class_value_size)(fp, std::ptr::null_mut()) != 8
        {
            return None;
        }
    }
    Some(field as usize)
}

fn register_hook(
    state: LuaState,
    class: Ptr,
    method: &str,
    argc: c_int,
    call_original: bool,
    battle_clock: Option<usize>,
) -> Result<(usize, u64)> {
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    if !RUNNING.load(Ordering::SeqCst) {
        bail!("Lua 运行时已卸载");
    }
    let state = main_state(state)?;
    if ACTIVE_STATE.load(Ordering::SeqCst) != state as usize {
        bail!("非当前 Lua 宿主不能注册回调");
    }
    let (code, kinds) = hook_signature(class, method, argc, call_original)?;
    let mut slots = HOOK_SLOTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let existing = slots
        .iter()
        .position(|slot| slot.as_ref().is_some_and(|slot| slot.code == code));
    let slot = existing
        .or_else(|| slots.iter().position(Option::is_none))
        .context("Lua trace hook 槽位已用完（最多 32 个不同目标，重载复用原槽）")?;
    if super::trace_hook_is_installed(code as u64)
        && !super::trace_hook_matches(code as u64, SLOT_DISPATCHERS[slot])
    {
        bail!("目标方法已由其他原生 hook 占用");
    }
    if slots[slot].as_ref().is_some_and(|slot| slot.kinds != kinds) {
        bail!("共享方法入口的参数类型不一致，不能安全复用 trace hook");
    }
    let installed = install_static4_trace_hook(
        class,
        method,
        argc,
        SLOT_DISPATCHERS[slot],
        call_original,
        "lua-plugin",
    )?
    .context("找不到 trace hook 目标方法")?;
    let meta = slots[slot].get_or_insert_with(|| HookSlot {
        filter_log: method == "CallLogCallback" && argc == 4,
        filter_battle: method == "_PostWithProperNetworkUtil" && argc == 7,
        battle_clock,
        code,
        kinds,
        bindings: HashMap::new(),
        managed: std::collections::HashSet::new(),
    });
    meta.bindings
        .insert(state as usize, BINDING_ID.fetch_add(1, Ordering::SeqCst));
    Ok((slot, installed))
}

unsafe extern "C" fn api_trace_hook(state: LuaState) -> c_int {
    let ffi = match resolve_ffi() {
        Ok(ffi) => ffi,
        Err(_) => return 0,
    };
    let (Some(namespace), Some(class_name), Some(method)) = (
        arg_str(&ffi, state, 1),
        arg_str(&ffi, state, 2),
        arg_str(&ffi, state, 3),
    ) else {
        (ffi.pushnil)(state);
        return 1;
    };
    let argc = arg_int(&ffi, state, 4).unwrap_or(0) as c_int;
    let call_original = (ffi.toboolean)(state, 5) != 0;
    if (ffi.lua_type)(state, 6) != LUA_TFUNCTION {
        (ffi.pushnil)(state);
        return 1;
    }
    let Ok(class) = find_class(&namespace, &class_name) else {
        (ffi.pushnil)(state);
        return 1;
    };
    let combat_event = namespace == "Torappu.Battle"
        && matches!(
            (class_name.as_str(), method.as_str(), argc),
            ("BattleLogger", "LogModifier", 1)
                | ("BattleController", "StartGame" | "OnDestroy", 0)
                | ("Character", "OnSkillStart" | "OnSkillFinish" | "OnToggleSkillStart" | "OnSkillRetriggered", 0)
                | ("Character", "OnFinish", 1)
                | ("Entity", "OnTargetKilled", 1)
        );
    let battle_clock = (cfg!(windows) && combat_event).then(combat_clock_field).flatten();
    match register_hook(state, class, &method, argc, call_original, battle_clock) {
        Ok((slot, code)) => {
            let owner = main_state(state).unwrap_or(state) as usize;
            let mut slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
            let meta = slots[slot].as_mut().unwrap();
            if (ffi.toboolean)(state, 7) != 0 {
                meta.managed.insert(owner);
            } else {
                meta.managed.remove(&owner);
            }
            let global = format!("DTNEXT_HOOK_{slot}\0");
            (ffi.pushvalue)(state, 6);
            (ffi.setglobal)(state, global.as_ptr() as *const c_char);
            (ffi.pushinteger)(state, code as i64);
            1
        }
        Err(err) => {
            emit("error", format!("安装 trace hook 失败：{err:#}"));
            (ffi.pushnil)(state);
            let error = format!("{err:#}");
            (ffi.pushlstring)(state, error.as_ptr() as *const c_char, error.len());
            2
        }
    }
}

unsafe fn push_json(ffi: &LuaFfi, state: LuaState, value: &serde_json::Value) {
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
unsafe fn config_result(state: LuaState, result: Result<serde_json::Value>) -> c_int {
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
unsafe extern "C" fn api_trace_unhook(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let result = (|| -> Result<bool> {
        let _control = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
        let code = arg_int(&ffi, state, 1).context("需要 hook 地址")? as u64;
        let owner = main_state(state)? as usize;
        let mut slots = HOOK_SLOTS.lock().unwrap_or_else(|p| p.into_inner());
        let Some((index, meta)) = slots
            .iter_mut()
            .enumerate()
            .find_map(|(i, s)| s.as_mut().filter(|s| s.code as u64 == code).map(|s| (i, s)))
        else {
            return Ok(false);
        };
        if !super::trace_hook_matches(code, SLOT_DISPATCHERS[index]) {
            return Ok(false);
        }
        let Some(&binding) = meta.bindings.get(&owner) else {
            return Ok(false);
        };
        if meta.bindings.len() == 1 {
            unhook_trace_hook(code)?;
        }
        meta.bindings.remove(&owner);
        meta.managed.remove(&owner);
        let mut retired = Vec::new();
        {
            let mut queue = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
            let queued = queue.len();
            for _ in 0..queued {
                let Some(job) = queue.pop_front() else { break };
                if matches!(&job, Job::Callback { slot, owner: job_owner, binding: job_binding, .. }
                    if *slot == index && *job_owner == owner && *job_binding == binding)
                {
                    retired.push(job);
                } else {
                    queue.push_back(job);
                }
            }
        }
        drop(slots);
        // Managed handles are released outside both queue and hook locks.
        RETIRED_CALLBACKS.fetch_add(retired.len() as u64, Ordering::Relaxed);
        drop(retired);
        let name = cstr(&format!("DTNEXT_HOOK_{index}"))?;
        (ffi.pushnil)(state);
        (ffi.setglobal)(state, name.as_ptr());
        Ok(true)
    })();
    config_result(state, result.map(serde_json::Value::Bool))
}
unsafe extern "C" fn api_monotonic(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    (ffi.pushnumber)(state, monotonic_seconds());
    1
}

unsafe extern "C" fn api_metrics(state: LuaState) -> c_int {
    let Ok(ffi) = resolve_ffi() else { return 0 };
    let value = serde_json::json!({
        "pid": std::process::id(),
        "pending": pending_count(),
        "dropped": DROPPED.load(Ordering::Relaxed),
        "callbackBacklogLimit": CALLBACK_BACKLOG_LIMIT,
        "callbackBackpressure": CALLBACK_BACKPRESSURE.load(Ordering::Relaxed),
        "retiredCallbacks": RETIRED_CALLBACKS.load(Ordering::Relaxed),
        "framePump": canvas_active(),
        "budgetOverruns": BUDGET_OVERRUNS.load(Ordering::Relaxed),
    });
    push_json(&ffi, state, &value);
    1
}
unsafe extern "C" fn api_frame_enabled(state: LuaState) -> c_int {
    if let Ok(ffi) = resolve_ffi() {
        EVERY_FRAME.store((ffi.toboolean)(state, 1) != 0, Ordering::Relaxed);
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
        let writer = if stronghold { recording::stronghold() } else { recording::global() };
        match action.strip_prefix("stronghold-").unwrap_or(action.as_str()) {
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
                let max = if action == "frame64" { 700 * 1024 } else { 512 * 1024 };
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
            super::tcp::clear_pending();
            super::hgsdk::clear_pending();
        } else {
            super::tcp::drain();
            if action != "start" {
                super::hgsdk::drain();
            }
        }
        let mut result = crate::plugin::network::dispatch(&action, payload)?;
        if action == "start" {
            super::hgsdk::drain();
        }
        if matches!(action.as_str(), "status" | "list") {
            result["hgsdkCapture"] = super::hgsdk::status();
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
        super::tcp::dispatch(&action, dtnext_json::from_str(&payload)?)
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
        super::hgsdk::dispatch(&action, dtnext_json::from_str(&payload)?)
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
fn register_api(state: LuaState) -> Result<()> {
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

fn mark_state(state: LuaState, key: &str, generation: u64) -> Result<()> {
    let ffi = resolve_ffi()?;
    let key = cstr(key)?;
    unsafe {
        (ffi.pushinteger)(state, generation as i64);
        (ffi.setglobal)(state, key.as_ptr());
    }
    Ok(())
}

/// 每个 Lua 状态、每代运行时只尝试一次，避免逐帧重放已有副作用的初始化代码。
fn ensure_plugins(state: LuaState) -> Result<()> {
    let generation = GENERATION.load(Ordering::SeqCst);
    if state_generation(state, "DTNEXT_BRIDGE_GENERATION")? == generation {
        return Ok(());
    }
    mark_state(state, "DTNEXT_BRIDGE_GENERATION", generation)?;
    mark_state(state, "DTNEXT_MANAGER_READY", 0)?;
    register_api(state).context("注册 Lua 插件 API 失败")?;
    emit("status", "Lua 插件 API 已注册");

    for &lua_sources::Source { name, code, is_entry } in lua_sources::LUA_SOURCES {
        if !RUNNING.load(Ordering::SeqCst) {
            return Ok(());
        }
        if name == "overlay" && std::env::var("DTNEXT_OVERLAY").is_ok_and(|value| value == "0") {
            continue;
        }
        match exec_on_state(state, code, &format!("lua-bootstrap:{name}")) {
            Ok(_) if name == "manager" && !manager_ready(state) => {
                bail!("插件管理器未就绪");
            }
            Ok(_) => {
                if is_entry {
                    crate::plugin::register_lua(name);
                    emit("status", format!("Lua 插件已加载：{name}"));
                }
            }
            Err(err) if matches!(name, "plugin-host" | "manager" | "plugin-lifecycle") => {
                return Err(err).with_context(|| format!("加载核心模块 {name} 失败"));
            }
            Err(err) => report_dispatch_error(format!("加载 Lua 源码 {name} 失败：{err:#}")),
        }
    }
    Ok(())
}
