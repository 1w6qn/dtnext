//! `eval_now`（CLI `lua-eval --now`）在**调用线程**直接执行，只给独立宿主
//! 调试用；游戏里跨线程碰 Lua 状态会崩，不要用。

#![cfg(any(windows, target_os = "android"))]

mod api;
mod bindings;
mod calls;
mod managed;
mod slots;

use api::register_api;
use calls::{call_automation, call_global, exec_callback, exec_on_state, invalidate_runtime};
pub use calls::eval_now;
use managed::{CapturedArg, GcRoot, managed_ffi};
use slots::{arg_int, binding_current, HOOK_SLOTS, SLOT_DISPATCHERS};

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::{anyhow, bail, Context, Result};

use super::{api, cstr, install_static4_trace_hook, unhook_trace_hook, Ptr};

mod bootstrap;
mod diagnostics;
mod environment;
mod shutdown;
mod queue;
mod scheduler;

use diagnostics::emit;
pub use diagnostics::Status;
use environment::{frame_callback, tick_callback};
pub use queue::{automation, enqueue_user};
pub use shutdown::uninstall;

pub fn status() -> Status {
    diagnostics::status()
}

const ENV_NAMESPACE: &str = "XLua";
const ENV_CLASS: &str = "LuaEnv";
const ENV_STATE_FIELD: &str = "rawL";
/// 每帧被调用、`this` 就是 `LuaEnv` 的方法。
const HOOK_METHOD: &str = "Tick";

const LUA_MULTRET: c_int = -1;
const MAX_RESULTS: c_int = 32;

type LuaState = *mut c_void;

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
static HOOK_CODE: AtomicUsize = AtomicUsize::new(0);
static FRAME_CODE: AtomicUsize = AtomicUsize::new(0);
static CONTROL: Mutex<()> = Mutex::new(());
static BINDING_ID: AtomicU64 = AtomicU64::new(1);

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

fn state_of(env: Ptr, offset: usize) -> LuaState {
    if env.is_null() || offset == 0 {
        return std::ptr::null_mut();
    }
    unsafe { *((env as *const u8).add(offset) as *const usize) as LuaState }
}

/// 安装 hook：捕获 `LuaEnv`，并在游戏主线程执行排队中的 Lua。返回被 hook 的
/// `Tick` 入口地址。
pub fn install(call_original: bool) -> Result<Option<u64>> {
    let _control = CONTROL.lock().unwrap_or_else(|poison| poison.into_inner());
    if shutdown::in_progress() {
        bail!("Lua 运行时正在卸载");
    }
    let existing = HOOK_CODE.load(Ordering::SeqCst) as u64;
    if existing != 0 && super::trace_hook_matches(existing, tick_callback) {
        if !environment::running() {
            bail!("上次 Lua 卸载尚未完成，请重试卸载");
        }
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
            environment::start();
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

// 32 个固定 dispatcher 分配给不同方法入口，发布后保留签名，同目标重载复用原槽。
// 第七参 true 使用 xLua 托管对象；第五个回调参数是原生入口的 UTC 毫秒时间。
// 字符串副本/托管句柄作为有界队列的所有权数据，不再把裸地址拼成待执行源码。
// 回调保存在各 LuaEnv 的全局 `DTNEXT_HOOK_<槽号>`，协程归一到同一主状态。
