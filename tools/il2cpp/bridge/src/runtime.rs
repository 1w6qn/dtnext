//! * 值类型（`VALUETYPE`）字段的大小用 `il2cpp_class_from_type` + `il2cpp_class_value_size`
//!   现算；结构体按整块字节读写，不认识内部布局。
//! * `Il2CppType` 布局（v29 x64）里 `type` 在偏移 10，来自本仓对 `global-metadata.dat`
//!   的实测；其它版本要重新核对。

#[cfg(any(windows, target_os = "android"))]
mod adapter;
mod callbacks;
#[cfg(any(windows, target_os = "android"))]
mod host;
mod tracing;

pub use callbacks::{
    capture_this_callback, captured_this, clear_captured, hook_capture_this,
    hook_unity_log_callback,
};
pub use tracing::{
    trace_hook_is_installed, trace_hook_matches, trace_hooks, unhook_all_trace_hooks,
    unhook_trace_hook,
};
#[cfg(any(windows, target_os = "android"))]
use tracing::install_trace_hook_at;
#[cfg(any(windows, target_os = "android"))]
pub use tracing::install_static4_trace_hook;
#[cfg(any(windows, target_os = "android"))]
pub(super) use tracing::install_around4_hook;

#[cfg(not(any(windows, target_os = "android")))]
use anyhow::anyhow;
use anyhow::{bail, Context, Result};
#[cfg(windows)]
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::host::{Arg, FieldInfo, FieldValue, Host, HostInfo, InvokeResult, MethodInfo, TypeKind};
use crate::ops::{decode_scalar, hex_encode};

#[cfg(target_os = "android")]
pub(crate) mod arm64_hook;

#[cfg(any(windows, target_os = "android"))]
mod owned_thread;

#[cfg(windows)]
pub mod hgsdk;
#[cfg(target_os = "android")]
#[path = "runtime/unsupported.rs"]
pub mod hgsdk;
#[cfg(any(windows, target_os = "android"))]
pub(crate) mod lua;
#[cfg(windows)]
pub(crate) mod tcp;
#[cfg(target_os = "android")]
#[path = "runtime/unsupported.rs"]
pub(crate) mod tcp;

/// Kept for existing PC consumers; new code should use `RuntimeHost`.
pub type WinHost = RuntimeHost;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn SetDllDirectoryW(path: *const u16) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn VirtualProtect(
        address: *mut c_void,
        size: usize,
        new_protect: u32,
        old_protect: *mut u32,
    ) -> i32;
    fn VirtualAlloc(
        address: *mut c_void,
        size: usize,
        alloc_type: u32,
        protect: u32,
    ) -> *mut c_void;
    fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    fn FlushInstructionCache(process: *mut c_void, address: *const c_void, size: usize) -> i32;
}

type Ptr = *mut c_void;

type FnDomainGet = unsafe extern "C" fn() -> Ptr;
type FnDomainAssemblyOpen = unsafe extern "C" fn(Ptr, *const c_char) -> Ptr;
type FnDomainGetAssemblies = unsafe extern "C" fn(Ptr, *mut usize) -> *mut Ptr;
type FnAssemblyGetImage = unsafe extern "C" fn(Ptr) -> Ptr;
type FnImageGetName = unsafe extern "C" fn(Ptr) -> *const c_char;
type FnClassFromName = unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> Ptr;
type FnClassGetName = unsafe extern "C" fn(Ptr) -> *const c_char;
type FnClassGetNamespace = unsafe extern "C" fn(Ptr) -> *const c_char;
type FnClassGetFields = unsafe extern "C" fn(Ptr, *mut Ptr) -> Ptr;
/// `Il2CppClass* -> Il2CppReflectionType*`（即托管侧的 `System.Type` 对象）。
type FnClassGetType = unsafe extern "C" fn(Ptr) -> Ptr;
type FnClassGetMethodFromName = unsafe extern "C" fn(Ptr, *const c_char, i32) -> Ptr;
type FnFieldGetName = unsafe extern "C" fn(Ptr) -> *const c_char;
type FnFieldGetOffset = unsafe extern "C" fn(Ptr) -> i32;
type FnFieldGetFlags = unsafe extern "C" fn(Ptr) -> u32;
type FnFieldGetType = unsafe extern "C" fn(Ptr) -> Ptr;
type FnTypeGetName = unsafe extern "C" fn(Ptr) -> *mut c_char;
type FnFieldGetValue = unsafe extern "C" fn(Ptr, Ptr, *mut c_void);
type FnFieldSetValue = unsafe extern "C" fn(Ptr, Ptr, *mut c_void);
type FnFieldStaticGetValue = unsafe extern "C" fn(Ptr, *mut c_void);
type FnFieldStaticSetValue = unsafe extern "C" fn(Ptr, *mut c_void);
type FnRuntimeInvoke = unsafe extern "C" fn(Ptr, Ptr, *mut Ptr, *mut Ptr) -> Ptr;
type FnMethodGetParamCount = unsafe extern "C" fn(Ptr) -> u32;
type FnMethodGetReturnType = unsafe extern "C" fn(Ptr) -> Ptr;
type FnMethodGetFlags = unsafe extern "C" fn(Ptr, *mut u32) -> u32;
type FnStringNew = unsafe extern "C" fn(*const c_char) -> Ptr;
type FnObjectNew = unsafe extern "C" fn(Ptr) -> Ptr;
type FnClassFromType = unsafe extern "C" fn(Ptr) -> Ptr;
type FnClassValueSize = unsafe extern "C" fn(Ptr, *mut u32) -> u32;
type FnClassIsValueType = unsafe extern "C" fn(Ptr) -> bool;
type FnObjectUnbox = unsafe extern "C" fn(Ptr) -> Ptr;
type FnStringChars = unsafe extern "C" fn(Ptr) -> *const u16;
#[cfg(target_os = "android")]
type FnStringLength = unsafe extern "C" fn(Ptr) -> i32;
#[cfg(target_os = "android")]
type FnTypeGetType = unsafe extern "C" fn(Ptr) -> i32;
type FnThreadAttach = unsafe extern "C" fn(Ptr) -> Ptr;
type FnThreadCurrent = unsafe extern "C" fn() -> Ptr;
type FnThreadDetach = unsafe extern "C" fn(Ptr);
type FnFree = unsafe extern "C" fn(Ptr);

#[derive(Clone, Copy)]
struct Api {
    domain_get: FnDomainGet,
    domain_assembly_open: FnDomainAssemblyOpen,
    domain_get_assemblies: FnDomainGetAssemblies,
    assembly_get_image: FnAssemblyGetImage,
    image_get_name: FnImageGetName,
    class_from_name: FnClassFromName,
    class_get_name: FnClassGetName,
    class_get_namespace: FnClassGetNamespace,
    class_get_fields: FnClassGetFields,
    #[allow(dead_code)]
    class_get_type: FnClassGetType,
    class_get_method_from_name: FnClassGetMethodFromName,
    field_get_name: FnFieldGetName,
    field_get_offset: FnFieldGetOffset,
    field_get_flags: FnFieldGetFlags,
    field_get_type: FnFieldGetType,
    type_get_name: FnTypeGetName,
    // 下面两个 API 仍解析并计入 `api_count`，但实例字段读写已改为直接内存访问：
    // `il2cpp_field_get_value` / `il2cpp_field_set_value` 在「独立宿主」（只
    // LoadLibrary + il2cpp_init）里实测都会 ACCESS_VIOLATION。
    #[allow(dead_code)]
    field_get_value: FnFieldGetValue,
    #[allow(dead_code)]
    field_set_value: FnFieldSetValue,
    field_static_get_value: FnFieldStaticGetValue,
    field_static_set_value: FnFieldStaticSetValue,
    runtime_invoke: FnRuntimeInvoke,
    method_get_param_count: FnMethodGetParamCount,
    method_get_return_type: FnMethodGetReturnType,
    method_get_flags: Option<FnMethodGetFlags>,
    string_new: FnStringNew,
    object_new: FnObjectNew,
    class_from_type: FnClassFromType,
    class_value_size: FnClassValueSize,
    class_is_valuetype: FnClassIsValueType,
    object_unbox: FnObjectUnbox,
    string_chars: FnStringChars,
    #[cfg(target_os = "android")]
    string_length: FnStringLength,
    #[cfg(target_os = "android")]
    type_get_type: FnTypeGetType,
    thread_attach: FnThreadAttach,
    thread_current: FnThreadCurrent,
    thread_detach: FnThreadDetach,
    free: Option<FnFree>,
}

const FIELD_STATIC: u32 = 0x10;
const METHOD_STATIC: u32 = 0x10;

/// 绝对跳转桩的字节数：`mov rax, imm64`（10B）+ `jmp rax`（2B）。
#[cfg(windows)]
const HOOK_LEN: usize = 12;
#[cfg(windows)]
const PAGE_EXECUTE_READ: u32 = 0x20;
#[cfg(windows)]
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
#[cfg(windows)]
const MEM_COMMIT: u32 = 0x1000;
#[cfg(windows)]
const MEM_RESERVE: u32 = 0x2000;
#[cfg(windows)]
const MEM_RELEASE: u32 = 0x8000;

/// 当前 hook 要返回的字符串，以及 `il2cpp_string_new` 的地址（桩函数没有 `self`，
/// 只能从全局静态变量取这两样东西）。
#[cfg(windows)]
static HOOK_TEXT: Mutex<String> = Mutex::new(String::new());
#[cfg(windows)]
static HOOK_STRING_NEW: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
static HOOK_MODE: AtomicUsize = AtomicUsize::new(0);
#[cfg(windows)]
static HOOK_TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

/// `attach()` 解析出的 API 表。插件层的 trace hook 安装器与日志回调拿不到
/// `RuntimeHost` 实例（它们在另一个线程里被调用），只能从全局表取函数指针。
static API: OnceLock<Api> = OnceLock::new();

#[cfg(target_os = "android")]
fn attach_current_thread(api: &Api, domain: Ptr) -> Result<()> {
    owned_thread::attach(domain, api.thread_current, api.thread_attach, api.thread_detach)
}

// A native pipe thread can live for the whole process. Do not leave it
// registered while waiting for I/O: Unity joins IL2CPP threads on shutdown.
#[cfg(windows)]
fn scope_current_thread(api: &Api, domain: Ptr) -> Result<owned_thread::Scope> {
    owned_thread::scope(domain, api.thread_current, api.thread_attach, api.thread_detach)
}

#[cfg(windows)]
fn scope_api(api: &Api) -> Result<owned_thread::Scope> {
    scope_current_thread(api, unsafe { (api.domain_get)() })
}

/// 一个已发布的 trace hook：入口地址、跳板/桩内存、被覆盖的原始字节、回调标签。
///
/// 回调和跳板地址在生成桩代码时就烧进去了，运行期的回调路径不查这张表；
/// 表只在安装/卸载/查询时用，所以游戏线程上没有任何锁竞争。
struct TraceHookEntry {
    code: usize,
    /// `VirtualAlloc` 出来的 256 字节块：跳板在前 128 字节，桩在后 128 字节。
    #[cfg(windows)]
    memory: usize,
    /// 桩地址（入口补丁跳到这里）。
    #[cfg(windows)]
    stub: usize,
    /// 跳板地址（原始入口指令的副本 + 跳回原方法）。
    trampoline: usize,
    /// 被入口补丁覆盖的原始字节，`unhook` 时原样写回。
    original: Vec<u8>,
    label: &'static str,
    callback: usize,
    call_original: bool,
    installed: bool,
}

/// 已发布过的 trace hook（含退役块）。入口恢复后仍可能有线程在回调里，随后要
/// 返回桩/跳板；没有线程静止协议便不能安全释放或改写这些代码。因此已发布内存
/// 保留至进程退出，并保持只读可执行。相同入口/回调/模式且原始字节一致时复用，
/// 普通反复启停不会继续增长；新的组合各保留一份 VirtualAlloc 分配。
///
/// 这把锁串行化安装、恢复及状态变更；游戏线程执行桩时不查表、不拿锁。
static TRACE_HOOKS: Mutex<Vec<TraceHookEntry>> = Mutex::new(Vec::new());

/// trace 回调签名：原方法入口的 4 个参数寄存器（rcx/rdx/r8/r9）原样传出。
pub type TraceHook = unsafe extern "C" fn(a: usize, b: usize, c: usize, d: usize);

/// `CallLogCallback` 被调用时正在回调里：防止回调里再触发日志造成递归。
static TRACE_IN_CALLBACK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
struct HookRecord {
    original: Vec<u8>,
    trampoline: usize,
}

/// 实例方法桩：0 参数实例方法的 ABI 是 `(this, method)`。
#[cfg(windows)]
unsafe extern "C" fn hook_string_instance(this: Ptr, method: Ptr) -> Ptr {
    if HOOK_MODE.load(Ordering::Relaxed) == 1 {
        let result = call_original(this, method, false);
        if !result.is_null() {
            return result;
        }
    }
    new_hook_string()
}

/// 静态方法桩：0 参数静态方法的 ABI 只有 `(method)`。
#[cfg(windows)]
unsafe extern "C" fn hook_string_static(method: Ptr) -> Ptr {
    if HOOK_MODE.load(Ordering::Relaxed) == 1 {
        let result = call_original(std::ptr::null_mut(), method, true);
        if !result.is_null() {
            return result;
        }
    }
    new_hook_string()
}

/// 经跳板执行原方法开头被覆盖的指令，再跳回方法体继续执行。
#[cfg(windows)]
unsafe fn call_original(this: Ptr, method: Ptr, is_static: bool) -> Ptr {
    let address = HOOK_TRAMPOLINE.load(Ordering::Relaxed);
    if address == 0 {
        return std::ptr::null_mut();
    }
    if is_static {
        let original: unsafe extern "C" fn(Ptr) -> Ptr = std::mem::transmute(address);
        original(method)
    } else {
        let original: unsafe extern "C" fn(Ptr, Ptr) -> Ptr = std::mem::transmute(address);
        original(this, method)
    }
}

#[cfg(windows)]
fn new_hook_string() -> Ptr {
    let address = HOOK_STRING_NEW.load(Ordering::Relaxed);
    if address == 0 {
        return std::ptr::null_mut();
    }
    // SAFETY: 地址在安装 hook 时由 `self.api.string_new as usize` 写入。
    let string_new: FnStringNew = unsafe { std::mem::transmute(address) };
    let text = HOOK_TEXT
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    match CString::new(text) {
        Ok(c) => unsafe { string_new(c.as_ptr()) },
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(any(windows, target_os = "android"))]
pub struct RuntimeHost {
    module: Ptr,
    api: Api,
    api_count: usize,
    attached: OnceLock<()>,
    #[cfg(windows)]
    hooks: Mutex<HashMap<usize, HookRecord>>,
}

// SAFETY: 桥的管道服务按请求串行处理（一次只有一个线程调 il2cpp API），
// 且 `RuntimeHost` 只在注入后的游戏进程里构造一次、之后只读访问函数指针表。
// `il2cpp_*` API 的线程约束由 `il2cpp_thread_attach` 满足。
#[cfg(any(windows, target_os = "android"))]
unsafe impl Send for RuntimeHost {}
#[cfg(any(windows, target_os = "android"))]
unsafe impl Sync for RuntimeHost {}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[cfg(any(windows, target_os = "android"))]
fn cstr(text: &str) -> Result<CString> {
    CString::new(text).with_context(|| format!("字符串里有 NUL：{text:?}"))
}

#[cfg(any(windows, target_os = "android"))]
unsafe fn resolve(module: Ptr, name: &str) -> Result<Ptr> {
    let c = cstr(name)?;
    #[cfg(windows)]
    let p = unsafe { GetProcAddress(module, c.as_ptr()) };
    #[cfg(target_os = "android")]
    let p = unsafe { crate::android_native::symbol(module, c.as_ptr()) };
    if p.is_null() {
        let library = if cfg!(target_os = "android") {
            "libil2cpp.so"
        } else {
            "GameAssembly.dll"
        };
        bail!("{library} 缺少导出 {name}");
    }
    Ok(p)
}

/// `Il2CppTypeEnum` → 本 crate 的类型分类。
fn kind_from_il2cpp(raw: u8) -> TypeKind {
    match raw {
        0x02 => TypeKind::Boolean,
        0x03 => TypeKind::U2, // CHAR
        0x04 => TypeKind::I1,
        0x05 => TypeKind::U1,
        0x06 => TypeKind::I2,
        0x07 => TypeKind::U2,
        0x08 => TypeKind::I4,
        0x09 => TypeKind::U4,
        0x0a => TypeKind::I8,
        0x0b => TypeKind::U8,
        0x0c => TypeKind::R4,
        0x0d => TypeKind::R8,
        0x0e => TypeKind::String,
        0x0f => TypeKind::Pointer,
        0x10 => TypeKind::Pointer, // BYREF
        0x11 => TypeKind::ValueType,
        0x12 => TypeKind::Object, // CLASS
        0x13 => TypeKind::Generic,
        0x14 => TypeKind::Array,
        0x15 => TypeKind::Generic, // GENERICINST
        0x18 => TypeKind::Pointer, // I
        0x19 => TypeKind::Pointer, // U
        0x1b => TypeKind::Object,
        0x1c => TypeKind::Array,   // SZARRAY
        0x1d => TypeKind::Generic, // MVAR
        _ => TypeKind::Unknown,
    }
}

#[cfg(not(any(windows, target_os = "android")))]
impl RuntimeHost {
    pub fn attach() -> Result<Self> {
        bail!("当前平台没有 IL2CPP 运行时实现")
    }
    pub fn load_and_init(_: &std::path::Path) -> Result<Self> {
        Self::attach()
    }
    pub fn load_bridge_dll(_: &std::path::Path) -> Result<()> {
        bail!("当前平台没有 IL2CPP 运行时实现")
    }
}

#[cfg(not(any(windows, target_os = "android")))]
pub struct RuntimeHost {
    _private: (),
}

#[cfg(not(any(windows, target_os = "android")))]
impl Host for RuntimeHost {
    fn info(&self) -> HostInfo {
        HostInfo {
            game_assembly_base: 0,
            api_count: 0,
            domain_ready: false,
            detail: "非 Windows 平台没有运行时实现".into(),
        }
    }
    fn find_class(&self, _: Option<&str>, _: &str, _: &str) -> Result<Option<u64>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn list_fields(&self, _: u64) -> Result<Vec<FieldInfo>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn find_field(&self, _: u64, _: &str) -> Result<Option<(u64, FieldInfo)>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn read_field(&self, _: u64, _: &str, _: Option<u64>) -> Result<Option<FieldValue>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn write_field(&self, _: u64, _: &str, _: Option<u64>, _: &[u8]) -> Result<Option<usize>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn find_method(&self, _: u64, _: &str, _: i32) -> Result<Option<MethodInfo>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn invoke(
        &self,
        _: u64,
        _: &str,
        _: i32,
        _: Option<u64>,
        _: &[Arg],
    ) -> Result<Option<InvokeResult>> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn read_string(&self, _: u64) -> Result<String> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn new_object(&self, _: u64) -> Result<u64> {
        Err(anyhow!("非 Windows 平台"))
    }
    fn new_string(&self, _: &str) -> Result<u64> {
        Err(anyhow!("非 Windows 平台"))
    }
}

/// `attach()` 之后解析出的 API 表；没有 attach 过时为 `None`。
#[cfg(any(windows, target_os = "android"))]
fn api() -> Option<Api> {
    API.get().copied()
}

/// 往代码页写字节：改保护 → 写 → 还原 → 刷新指令缓存。
#[cfg(windows)]
unsafe fn patch_code(address: usize, bytes: &[u8]) -> Result<()> {
    let mut old = 0u32;
    let ok = unsafe {
        VirtualProtect(
            address as *mut c_void,
            bytes.len(),
            PAGE_EXECUTE_READWRITE,
            &mut old,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error()).context("VirtualProtect 失败");
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
        VirtualProtect(address as *mut c_void, bytes.len(), old, &mut old);
        FlushInstructionCache(GetCurrentProcess(), address as *const c_void, bytes.len());
    }
    Ok(())
}

/// trace 回调的诊断日志：只在 `DTNEXT_TRACE_DEBUG` 设置时写文件（默认零开销）。
#[cfg(any(windows, target_os = "android"))]
fn trace_debug(text: &str) {
    use std::io::Write;
    if std::env::var_os("DTNEXT_TRACE_DEBUG").is_none() {
        return;
    }
    #[cfg(target_os = "android")]
    let path = crate::android::data_dir().join("dtnext-trace-debug.log");
    #[cfg(not(target_os = "android"))]
    let path = std::env::temp_dir().join("dtnext-trace-debug.log");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "[{}] {text}", std::process::id());
    }
}

/// 用 API 表读 `Il2CppString`（回调里没有 `RuntimeHost` 实例）。
#[cfg(any(windows, target_os = "android"))]
unsafe fn read_string_with_api(api: &Api, object: Ptr) -> Option<String> {
    if object.is_null() {
        return Some(String::new());
    }
    #[cfg(windows)]
    let length = unsafe { *((object as *const u8).add(16) as *const i32) };
    #[cfg(target_os = "android")]
    let length = unsafe { (api.string_length)(object) };
    if !(0..=1_000_000).contains(&length) {
        return None;
    }
    if length == 0 {
        return Some(String::new());
    }
    let chars = unsafe { (api.string_chars)(object) };
    if chars.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; length as usize];
    unsafe {
        std::ptr::copy_nonoverlapping(chars, buffer.as_mut_ptr(), length as usize);
    }
    Some(String::from_utf16_lossy(&buffer))
}

/// 桥内置的 `CallLogCallback` 回调：把 `logString` 与 `LogType` 转成 `unity-log` 事件。
///
/// 桩代码先保存参数寄存器再调这里，返回后恢复寄存器并跳回原方法；
/// 所以在回调里不能 panic、也不能再次触发游戏日志（用 `TRACE_IN_CALLBACK` 防重入）。
#[cfg(any(windows, target_os = "android"))]
pub unsafe extern "C" fn unity_log_callback(a: usize, b: usize, c: usize, d: usize) {
    if TRACE_IN_CALLBACK.swap(true, Ordering::SeqCst) {
        return;
    }
    trace_debug(&format!("hit a={a:#x} b={b:#x} c={c:#x} d={d:#x}"));
    let text = match api() {
        Some(api) => unsafe { read_string_with_api(&api, a as Ptr) },
        None => None,
    };
    TRACE_IN_CALLBACK.store(false, Ordering::SeqCst);
    let Some(text) = text else { return };
    let _ = (b, d);
    // UnityEngine.LogType: 0=Error, 1=Assert, 2=Warning, 3=Log, 4=Exception。
    let level = match c as i32 {
        0 | 1 | 4 => "error",
        2 => "warning",
        _ => "log",
    };
    trace_debug(&format!("emit {level} {text:?}"));
    if let Some(host) = crate::plugin::global() {
        host.emit("unity-log", level, text);
    }
}

pub struct TraceHookInfo {
    pub code: u64,
    pub label: &'static str,
    pub trampoline: u64,
    pub original_bytes: usize,
    pub call_original: bool,
}
