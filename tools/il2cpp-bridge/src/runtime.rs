//! Shared in-process IL2CPP host. Windows resolves GameAssembly.dll exports;
//! Android resolves already-loaded libil2cpp.so exports through Bionic dlsym.
//!
//! 这里不注入任何代码——本模块假设「当前线程已经在游戏进程里」（由注入载体负责）。
//! 指针语义：`Il2CppClass*` / `Il2CppField*` / `MethodInfo*` / 对象指针都按 `u64` 处理，
//! Android uses public type/string/field APIs rather than PC layout offsets.
//!
//! 已知限制：
//! * 值类型（`VALUETYPE`）字段的大小用 `il2cpp_class_from_type` + `il2cpp_class_value_size`
//!   现算；结构体按整块字节读写，不认识内部布局。
//! * `Il2CppType` 布局（v29 x64）里 `type` 在偏移 10，来自本仓对 `global-metadata.dat`
//!   的实测；其它版本要重新核对。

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

#[cfg(any(test, target_os = "android"))]
#[path = "arm64_hook.rs"]
pub(crate) mod arm64_hook;

#[cfg(any(test, windows, target_os = "android"))]
#[path = "owned_thread.rs"]
mod owned_thread;

// 战斗内血量文本插件（hook `Torappu.Battle.UI.UIUnitHUD.Attach` 后补 UIKit 文本）。
#[cfg(windows)]
#[path = "windows/hgsdk.rs"]
pub mod hgsdk;
#[cfg(target_os = "android")]
#[path = "runtime_unsupported_capture.rs"]
pub mod hgsdk;
#[cfg(any(windows, target_os = "android"))]
#[path = "windows/lua.rs"]
pub(crate) mod lua;
#[cfg(windows)]
#[path = "windows/tcp.rs"]
pub(crate) mod tcp;
#[cfg(target_os = "android")]
#[path = "runtime_unsupported_capture.rs"]
pub(crate) mod tcp;
#[cfg(windows)]
#[path = "windows/worker.rs"]
pub mod worker;

/// Kept for existing PC consumers; new code should use `RuntimeHost`.
pub type WinHost = RuntimeHost;

// ---- kernel32 ------------------------------------------------------------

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

// ---- il2cpp C API --------------------------------------------------------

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
    // 供后续 Lua 侧按类拿 Il2CppType 的探针使用；当前内置插件不读它。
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
/// hook 模式：0 = 直接返回固定文本；1 = 先调原方法，原方法返回非空就原样返回。
#[cfg(windows)]
static HOOK_MODE: AtomicUsize = AtomicUsize::new(0);
/// 当前 hook 的跳板地址（0 表示没有跳板）。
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
    /// 被 hook 的方法入口（`MethodInfo->methodPointer`）。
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
    /// 谁装的（`unity-log` / `enemy-hp` / `lua` / `capture-this`），用于诊断。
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

/// 一次 hook 的原始状态：被覆盖的字节（长度 = 补丁覆盖长度）与跳板地址。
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

/// 真实宿主。
#[cfg(any(windows, target_os = "android"))]
pub struct RuntimeHost {
    module: Ptr,
    api: Api,
    api_count: usize,
    attached: OnceLock<()>,
    /// 已安装 hook 的代码地址 → 原始字节与跳板（用于恢复）。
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

#[cfg(any(windows, target_os = "android"))]
macro_rules! api_fn {
    ($module:expr, $name:literal, $ty:ty) => {{
        let p = unsafe { resolve($module, $name)? };
        // SAFETY: 导出签名与 il2cpp C API 一致，由 `il2cpp-metadata api` 子命令核对过。
        unsafe { std::mem::transmute::<*mut c_void, $ty>(p) }
    }};
}

#[cfg(any(windows, target_os = "android"))]
impl RuntimeHost {
    /// 在**当前进程**里查找已加载的 `GameAssembly.dll` 并解析 C API。
    ///
    /// 不在游戏进程里时返回错误（`GameAssembly.dll` 未加载）。
    #[cfg(any(windows, target_os = "android"))]
    pub fn attach() -> Result<RuntimeHost> {
        #[cfg(windows)]
        let module = unsafe { GetModuleHandleW(wide("GameAssembly.dll").as_ptr()) };
        #[cfg(target_os = "android")]
        let module = crate::android_native::loaded_module("libil2cpp.so")?;
        if module.is_null() {
            bail!("当前进程没有加载 GameAssembly.dll（本程序必须注入到游戏进程里运行）");
        }
        let mut api_count = 0;
        macro_rules! count {
            () => {
                api_count += 1;
            };
        }
        let api = Api {
            domain_get: {
                count!();
                api_fn!(module, "il2cpp_domain_get", FnDomainGet)
            },
            domain_assembly_open: {
                count!();
                api_fn!(module, "il2cpp_domain_assembly_open", FnDomainAssemblyOpen)
            },
            domain_get_assemblies: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_domain_get_assemblies",
                    FnDomainGetAssemblies
                )
            },
            assembly_get_image: {
                count!();
                api_fn!(module, "il2cpp_assembly_get_image", FnAssemblyGetImage)
            },
            image_get_name: {
                count!();
                api_fn!(module, "il2cpp_image_get_name", FnImageGetName)
            },
            class_from_name: {
                count!();
                api_fn!(module, "il2cpp_class_from_name", FnClassFromName)
            },
            class_get_name: {
                count!();
                api_fn!(module, "il2cpp_class_get_name", FnClassGetName)
            },
            class_get_namespace: {
                count!();
                api_fn!(module, "il2cpp_class_get_namespace", FnClassGetNamespace)
            },
            class_get_fields: {
                count!();
                api_fn!(module, "il2cpp_class_get_fields", FnClassGetFields)
            },
            class_get_type: {
                count!();
                api_fn!(module, "il2cpp_class_get_type", FnClassGetType)
            },
            class_get_method_from_name: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_class_get_method_from_name",
                    FnClassGetMethodFromName
                )
            },
            field_get_name: {
                count!();
                api_fn!(module, "il2cpp_field_get_name", FnFieldGetName)
            },
            field_get_offset: {
                count!();
                api_fn!(module, "il2cpp_field_get_offset", FnFieldGetOffset)
            },
            field_get_flags: {
                count!();
                api_fn!(module, "il2cpp_field_get_flags", FnFieldGetFlags)
            },
            field_get_type: {
                count!();
                api_fn!(module, "il2cpp_field_get_type", FnFieldGetType)
            },
            type_get_name: {
                count!();
                api_fn!(module, "il2cpp_type_get_name", FnTypeGetName)
            },
            field_get_value: {
                count!();
                api_fn!(module, "il2cpp_field_get_value", FnFieldGetValue)
            },
            field_set_value: {
                count!();
                api_fn!(module, "il2cpp_field_set_value", FnFieldSetValue)
            },
            field_static_get_value: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_field_static_get_value",
                    FnFieldStaticGetValue
                )
            },
            field_static_set_value: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_field_static_set_value",
                    FnFieldStaticSetValue
                )
            },
            runtime_invoke: {
                count!();
                api_fn!(module, "il2cpp_runtime_invoke", FnRuntimeInvoke)
            },
            method_get_param_count: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_method_get_param_count",
                    FnMethodGetParamCount
                )
            },
            method_get_return_type: {
                count!();
                api_fn!(
                    module,
                    "il2cpp_method_get_return_type",
                    FnMethodGetReturnType
                )
            },
            method_get_flags: unsafe { resolve(module, "il2cpp_method_get_flags") }
                .ok()
                .map(|p| unsafe { std::mem::transmute::<*mut c_void, FnMethodGetFlags>(p) }),
            string_new: {
                count!();
                api_fn!(module, "il2cpp_string_new", FnStringNew)
            },
            object_new: {
                count!();
                api_fn!(module, "il2cpp_object_new", FnObjectNew)
            },
            class_from_type: {
                count!();
                api_fn!(module, "il2cpp_class_from_type", FnClassFromType)
            },
            class_value_size: {
                count!();
                api_fn!(module, "il2cpp_class_value_size", FnClassValueSize)
            },
            class_is_valuetype: {
                count!();
                api_fn!(module, "il2cpp_class_is_valuetype", FnClassIsValueType)
            },
            object_unbox: {
                count!();
                api_fn!(module, "il2cpp_object_unbox", FnObjectUnbox)
            },
            string_chars: {
                count!();
                api_fn!(module, "il2cpp_string_chars", FnStringChars)
            },
            #[cfg(target_os = "android")]
            string_length: {
                count!();
                api_fn!(module, "il2cpp_string_length", FnStringLength)
            },
            #[cfg(target_os = "android")]
            type_get_type: {
                count!();
                api_fn!(module, "il2cpp_type_get_type", FnTypeGetType)
            },
            thread_attach: {
                count!();
                api_fn!(module, "il2cpp_thread_attach", FnThreadAttach)
            },
            thread_current: {
                count!();
                api_fn!(module, "il2cpp_thread_current", FnThreadCurrent)
            },
            thread_detach: {
                count!();
                api_fn!(module, "il2cpp_thread_detach", FnThreadDetach)
            },
            free: unsafe { resolve(module, "il2cpp_free") }
                .ok()
                .map(|p| unsafe { std::mem::transmute::<*mut c_void, FnFree>(p) }),
        };
        // 插件层的 hook 安装器/日志回调没有 `RuntimeHost` 实例，把 API 表放进全局。
        #[cfg(target_os = "android")]
        if unsafe { (api.domain_get)() }.is_null() {
            bail!("IL2CPP domain 尚未初始化；请等待客户端自身初始化完成");
        }
        let _ = API.set(api);
        let host = RuntimeHost {
            #[cfg(windows)]
            module,
            #[cfg(target_os = "android")]
            module: crate::android_native::module_base(module)? as Ptr,
            api,
            api_count,
            attached: OnceLock::new(),
            #[cfg(windows)]
            hooks: Mutex::new(HashMap::new()),
        };
        #[cfg(target_os = "android")]
        host.domain()?;
        Ok(host)
    }

    /// 当前进程里没有 Windows 实现。
    #[cfg(not(any(windows, target_os = "android")))]
    pub fn attach() -> Result<RuntimeHost> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    /// 独立宿主：加载 `GameAssembly.dll` 并调用 `il2cpp_init`。
    ///
    /// 不经过游戏/Unity，也能得到完整的 IL2CPP 运行时（domain、程序集、类型、GC），
    /// 用来在**没有注入、没有游戏账号**的环境里验证桥的读写/调用路径。
    /// 关键一步是 `il2cpp_set_data_dir`：单独加载时 GameAssembly 默认去
    /// `<cwd>\Data\Metadata\global-metadata.dat` 找元数据，不设置会 init 失败。
    ///
    /// 必须在最终会持续服务管道的那个线程上调用（`il2cpp_init` 会把当前线程当成
    /// 主线程）。
    #[cfg(windows)]
    pub fn load_and_init(dll: &std::path::Path) -> Result<RuntimeHost> {
        let dir = dll
            .parent()
            .with_context(|| format!("{} 没有父目录", dll.display()))?;
        let dir_wide = wide(&dir.to_string_lossy());
        unsafe {
            SetDllDirectoryW(dir_wide.as_ptr());
        }
        let dll_wide = wide(&dll.to_string_lossy());
        let module = unsafe { LoadLibraryW(dll_wide.as_ptr()) };
        if module.is_null() {
            bail!(
                "LoadLibraryW({}) 失败：{}",
                dll.display(),
                std::io::Error::last_os_error()
            );
        }
        let host = RuntimeHost::attach()?;

        // 官方客户端布局：<游戏目录>\Arknights_Data\il2cpp_data\Metadata\global-metadata.dat
        let il2cpp_data = dir.join("Arknights_Data").join("il2cpp_data");
        let data_dir = if il2cpp_data.is_dir() {
            il2cpp_data
        } else {
            dir.to_path_buf()
        };
        let set_data_dir: unsafe extern "system" fn(*const c_char) =
            unsafe { std::mem::transmute(resolve(module, "il2cpp_set_data_dir")?) };
        let init: unsafe extern "system" fn(*const c_char) =
            unsafe { std::mem::transmute(resolve(module, "il2cpp_init")?) };
        let data = cstr(&data_dir.to_string_lossy())?;
        let version = cstr("v4.0.30319")?;
        unsafe {
            set_data_dir(data.as_ptr());
            init(version.as_ptr());
        }
        if unsafe { (host.api.domain_get)() }.is_null() {
            bail!(
                "il2cpp_init 之后 domain 仍为空（元数据路径：{}）",
                data_dir.display()
            );
        }
        Ok(host)
    }

    /// 非 Windows 平台没有独立宿主。
    #[cfg(not(any(windows, target_os = "android")))]
    pub fn load_and_init(_dll: &std::path::Path) -> Result<RuntimeHost> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    /// 把桥 DLL 加载进当前进程：`DllMain` 会起自己的服务线程（验证注入载体路径）。
    ///
    /// 调用前当前进程必须已经加载 `GameAssembly.dll`（`load_and_init` 之后即可）；
    /// 管道名用环境变量 `DTNEXT_IL2CPP_PIPE` 指定，未设置时用 [`crate::DEFAULT_PIPE`]。
    #[cfg(windows)]
    pub fn load_bridge_dll(dll: &std::path::Path) -> Result<()> {
        let path = wide(&dll.to_string_lossy());
        let module = unsafe { LoadLibraryW(path.as_ptr()) };
        if module.is_null() {
            bail!("加载桥 DLL 失败：{}", dll.display());
        }
        Ok(())
    }

    /// 非 Windows 平台没有 DLL 加载。
    #[cfg(not(any(windows, target_os = "android")))]
    pub fn load_bridge_dll(_dll: &std::path::Path) -> Result<()> {
        bail!("RuntimeHost 只在 Windows 上实现")
    }

    #[cfg(target_os = "android")]
    pub fn load_and_init(_dll: &std::path::Path) -> Result<RuntimeHost> {
        bail!("Android 桥仅附着游戏已初始化的 libil2cpp.so，不支持独立初始化")
    }

    #[cfg(target_os = "android")]
    pub fn load_bridge_dll(_dll: &std::path::Path) -> Result<()> {
        bail!("Android 桥应由授权载体加载 libil2cpp_bridge.so")
    }

    /// 在 `near` 附近分配可执行内存：搬移 RIP 相对指令要求跳板离原方法 < 2 GiB。
    #[cfg(windows)]
    unsafe fn alloc_near(near: usize, size: usize) -> Option<usize> {
        const GRANULARITY: usize = 0x10000;
        for step in 1..=32i64 {
            for delta in [step * 0x1000000, -step * 0x1000000] {
                let hint = near as i64 + delta;
                if hint < 0x10000 {
                    continue;
                }
                let hint = (hint as usize) & !(GRANULARITY - 1);
                let memory = unsafe {
                    VirtualAlloc(
                        hint as *mut c_void,
                        size,
                        MEM_COMMIT | MEM_RESERVE,
                        PAGE_EXECUTE_READWRITE,
                    )
                };
                if memory.is_null() {
                    continue;
                }
                if (memory as usize).abs_diff(near) < 0x7000_0000 {
                    return Some(memory as usize);
                }
                unsafe {
                    VirtualFree(memory, 0, MEM_RELEASE);
                }
            }
        }
        // 兜底：让系统随便挑（之后重定位可能报错，不会踩坏进程）。
        let memory = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            )
        };
        (!memory.is_null()).then_some(memory as usize)
    }

    fn domain(&self) -> Result<Ptr> {
        let domain = unsafe { (self.api.domain_get)() };
        if domain.is_null() {
            bail!("il2cpp_domain_get() 返回空（IL2CPP 还没初始化）");
        }
        // Android serves more than one native thread. thread_attach is per-thread,
        // so an instance-wide OnceLock cannot stand in for a thread attachment.
        #[cfg(target_os = "android")]
        attach_current_thread(&self.api, domain)?;
        #[cfg(target_os = "android")]
        self.attached.get_or_init(|| ());
        Ok(domain)
    }

    #[cfg(windows)]
    fn attach_scope(&self) -> Result<owned_thread::Scope> {
        let registration = scope_api(&self.api)?;
        self.attached.get_or_init(|| ());
        Ok(registration)
    }

    /// 往代码页写字节（见 [`patch_code`]）。
    #[cfg(windows)]
    unsafe fn write_code(&self, address: usize, bytes: &[u8]) -> Result<()> {
        unsafe { patch_code(address, bytes) }
    }

    fn image_name(&self, image: Ptr) -> String {
        unsafe {
            let p = (self.api.image_get_name)(image);
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    fn class_name(&self, class: Ptr) -> String {
        unsafe {
            let name = (self.api.class_get_name)(class);
            let ns = (self.api.class_get_namespace)(class);
            let name = if name.is_null() {
                "?".to_string()
            } else {
                std::ffi::CStr::from_ptr(name)
                    .to_string_lossy()
                    .into_owned()
            };
            let ns = if ns.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(ns).to_string_lossy().into_owned()
            };
            if ns.is_empty() {
                name
            } else {
                format!("{ns}.{name}")
            }
        }
    }

    fn type_kind(&self, ty: Ptr) -> TypeKind {
        if ty.is_null() {
            return TypeKind::Unknown;
        }
        // Il2CppType v29 x64：data u64 @0、attrs u16 @8、type u8 @10。
        #[cfg(windows)]
        let raw = unsafe { *(ty as *const u8).add(10) };
        #[cfg(target_os = "android")]
        let raw = unsafe { (self.api.type_get_type)(ty) as u8 };
        kind_from_il2cpp(raw)
    }

    /// `Il2CppType*` → 类指针（引用类型与值类型都适用）。
    fn class_of_type(&self, ty: Ptr) -> Result<Ptr> {
        let class = unsafe { (self.api.class_from_type)(ty) };
        if class.is_null() {
            bail!("无法从 Il2CppType {ty:p} 解析出类");
        }
        Ok(class)
    }

    /// 值类型的实例字节数（`il2cpp_class_value_size` 只回大小，对齐值丢弃）。
    fn value_class_size(&self, class: Ptr) -> Result<usize> {
        let mut align = 0u32;
        let size = unsafe { (self.api.class_value_size)(class, &mut align) } as usize;
        if size == 0 || size > (1 << 20) {
            bail!("值类型 {} 的大小异常：{size}", self.class_name(class));
        }
        Ok(size)
    }

    /// 字段/返回值类型的字节数：基础类型查表，值类型与泛型实例去运行时问。
    fn size_of_type(&self, ty: Ptr) -> Result<usize> {
        let kind = self.type_kind(ty);
        if let Some(size) = kind.size() {
            return Ok(size);
        }
        let class = self.class_of_type(ty)?;
        if unsafe { (self.api.class_is_valuetype)(class) } {
            self.value_class_size(class)
        } else {
            // 泛型实例可能是引用类型（`List<int>` 等），按对象指针处理。
            Ok(8)
        }
    }

    fn type_name(&self, ty: Ptr) -> String {
        if ty.is_null() {
            return "?".to_string();
        }
        unsafe {
            let p = (self.api.type_get_name)(ty);
            if p.is_null() {
                return "?".to_string();
            }
            let name = std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned();
            if let Some(free) = self.api.free {
                free(p as Ptr);
            }
            name
        }
    }

    fn read_bytes(&self, address: Ptr, len: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        if !address.is_null() && len > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(address as *const u8, bytes.as_mut_ptr(), len);
            }
        }
        bytes
    }

    fn read_il2cpp_string(&self, object: Ptr) -> Result<String> {
        if object.is_null() {
            bail!("字符串对象指针为空");
        }
        // Il2CppString: Il2CppObject(16B) + length i32 @16 + chars @20。
        #[cfg(windows)]
        let length = {
            let len = self.read_bytes(object, 20);
            i32::from_le_bytes(len[16..20].try_into().expect("4 bytes"))
        };
        #[cfg(target_os = "android")]
        let length = unsafe { (self.api.string_length)(object) };
        if !(0..=1_000_000).contains(&length) {
            bail!("字符串长度异常：{length}");
        }
        let chars = unsafe { (self.api.string_chars)(object) };
        if chars.is_null() {
            return Ok(String::new());
        }
        let mut buffer = vec![0u16; length as usize];
        unsafe {
            std::ptr::copy_nonoverlapping(chars, buffer.as_mut_ptr(), length as usize);
        }
        Ok(String::from_utf16_lossy(&buffer))
    }

    fn class_iterate(&self, namespace: &str, name: &str, image: Option<&str>) -> Option<Ptr> {
        let domain = self.domain().ok()?;
        let ns = cstr(namespace).ok()?;
        let cn = cstr(name).ok()?;
        if let Some(image_filter) = image {
            let mut count = 0usize;
            let assemblies = unsafe { (self.api.domain_get_assemblies)(domain, &mut count) };
            if !assemblies.is_null() {
                for i in 0..count {
                    let assembly = unsafe { *assemblies.add(i) };
                    if assembly.is_null() {
                        continue;
                    }
                    let img = unsafe { (self.api.assembly_get_image)(assembly) };
                    if img.is_null() {
                        continue;
                    }
                    let image_name = self.image_name(img);
                    if !image_name
                        .to_ascii_lowercase()
                        .starts_with(&image_filter.to_ascii_lowercase())
                    {
                        continue;
                    }
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            // 也试一下直接按程序集名打开（有些实现名带/不带 .dll）。
            let trimmed = image_filter.trim_end_matches(".dll");
            let asm_name = cstr(trimmed).ok()?;
            let assembly = unsafe { (self.api.domain_assembly_open)(domain, asm_name.as_ptr()) };
            if !assembly.is_null() {
                let img = unsafe { (self.api.assembly_get_image)(assembly) };
                if !img.is_null() {
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            None
        } else {
            let mut count = 0usize;
            let assemblies = unsafe { (self.api.domain_get_assemblies)(domain, &mut count) };
            if !assemblies.is_null() {
                for i in 0..count {
                    let assembly = unsafe { *assemblies.add(i) };
                    if assembly.is_null() {
                        continue;
                    }
                    let img = unsafe { (self.api.assembly_get_image)(assembly) };
                    if img.is_null() {
                        continue;
                    }
                    let class =
                        unsafe { (self.api.class_from_name)(img, ns.as_ptr(), cn.as_ptr()) };
                    if !class.is_null() {
                        return Some(class);
                    }
                }
            }
            None
        }
    }

    fn field_info(&self, field: Ptr) -> FieldInfo {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let name = unsafe {
            let p = (self.api.field_get_name)(field);
            if p.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let flags = unsafe { (self.api.field_get_flags)(field) };
        FieldInfo {
            name,
            offset: unsafe { (self.api.field_get_offset)(field) },
            is_static: flags & FIELD_STATIC != 0,
            kind: self.type_kind(ty),
            type_name: self.type_name(ty),
        }
    }

    fn field_pointer(&self, class: Ptr, name: &str) -> Result<Option<Ptr>> {
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let field = unsafe { (self.api.class_get_fields)(class, &mut iter) };
            if field.is_null() {
                return Ok(None);
            }
            let field_name = unsafe {
                let p = (self.api.field_get_name)(field);
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            if field_name == name {
                return Ok(Some(field));
            }
        }
    }

    fn instance_value(&self, field: Ptr, object: Ptr) -> Result<Vec<u8>> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        #[cfg(target_os = "android")]
        {
            let mut bytes = vec![0u8; size];
            unsafe { (self.api.field_get_value)(object, field, bytes.as_mut_ptr().cast()) };
            return Ok(bytes);
        }
        #[cfg(windows)]
        {
            // 与写路径同理：`il2cpp_field_get_value` 在独立宿主里同样会 ACCESS_VIOLATION，
            // 直接按 `object + field_get_offset` 读内存。Boehm GC 不移动对象，读是安全的。
            let offset = unsafe { (self.api.field_get_offset)(field) };
            if offset < 0 {
                bail!("字段 {field:p} 的 offset 是负数（{offset}），不能按实例字段读");
            }
            let address = (object as usize)
                .checked_add(offset as usize)
                .with_context(|| format!("对象 {object:p} + offset {offset:#x} 溢出"))?;
            let mut bytes = vec![0u8; size];
            unsafe {
                std::ptr::copy_nonoverlapping(address as *const u8, bytes.as_mut_ptr(), size);
            }
            Ok(bytes)
        }
    }

    fn instance_store(&self, field: Ptr, object: Ptr, bytes: &[u8]) -> Result<usize> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        if bytes.len() != size {
            bail!("字节数不匹配：字段需要 {size} 字节，给了 {}", bytes.len());
        }
        #[cfg(target_os = "android")]
        {
            // Use IL2CPP's field API so managed references receive the runtime's
            // GC write barrier. Never infer GC safety from a non-moving collector.
            let mut value = bytes.to_vec();
            unsafe { (self.api.field_set_value)(object, field, value.as_mut_ptr().cast()) };
            return Ok(size);
        }
        #[cfg(windows)]
        {
            // 不走 `il2cpp_field_set_value`：它会调用 GC 的写屏障，而在「独立宿主」
            // （LoadLibrary + il2cpp_init，没有游戏主循环/Unity 线程上下文）里实测会
            // ACCESS_VIOLATION（0xC0000005）。IL2CPP 用的 Boehm GC 不移动对象，直接按
            // `object + field_get_offset` 写内存是安全的，也是同类工具（Il2CppDumper/
            // MelonLoader 一类）常用做法。静态字段仍走 `field_static_set_value`。
            let offset = unsafe { (self.api.field_get_offset)(field) };
            if offset < 0 {
                bail!("字段 {field:p} 的 offset 是负数（{offset}），不能按实例字段写");
            }
            let address = (object as usize)
                .checked_add(offset as usize)
                .with_context(|| format!("对象 {object:p} + offset {offset:#x} 溢出"))?;
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, size);
            }
            Ok(size)
        }
    }

    fn static_value(&self, field: Ptr) -> Result<Vec<u8>> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("静态字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        let mut bytes = vec![0u8; size.max(8)];
        unsafe {
            (self.api.field_static_get_value)(field, bytes.as_mut_ptr() as *mut c_void);
        }
        bytes.truncate(size);
        Ok(bytes)
    }

    fn static_store(&self, field: Ptr, bytes: &[u8]) -> Result<usize> {
        let ty = unsafe { (self.api.field_get_type)(field) };
        let size = self
            .size_of_type(ty)
            .with_context(|| format!("静态字段类型 {} 的大小无法确定", self.type_name(ty)))?;
        if bytes.len() != size {
            bail!("字节数不匹配：字段需要 {size} 字节，给了 {}", bytes.len());
        }
        let mut buffer = vec![0u8; size.max(8)];
        buffer[..size].copy_from_slice(bytes);
        unsafe {
            (self.api.field_static_set_value)(field, buffer.as_mut_ptr() as *mut c_void);
        }
        Ok(size)
    }
}

#[cfg(any(windows, target_os = "android"))]
impl Host for RuntimeHost {
    fn info(&self) -> HostInfo {
        // 不要在 `info` 里调 `il2cpp_domain_get`：进程还没走 `il2cpp_init`（例如刚
        // LoadLibrary 完、游戏主循环没起来）时调用会直接崩。这里只报告「已解析到 API」
        // 与「本桥是否已经做过 il2cpp_thread_attach」。
        HostInfo {
            game_assembly_base: self.module as u64,
            api_count: self.api_count,
            domain_ready: self.attached.get().is_some(),
            detail: format!(
                "{} @ {:#x}",
                if cfg!(target_os = "android") {
                    "Android ARM64 libil2cpp.so"
                } else {
                    "GameAssembly.dll"
                },
                self.module as u64
            ),
        }
    }

    fn find_class(&self, image: Option<&str>, namespace: &str, name: &str) -> Result<Option<u64>> {
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        Ok(self.class_iterate(namespace, name, image).map(|p| p as u64))
    }

    fn list_fields(&self, class: u64) -> Result<Vec<FieldInfo>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let mut out = Vec::new();
        let mut iter: Ptr = std::ptr::null_mut();
        loop {
            let field = unsafe { (self.api.class_get_fields)(class, &mut iter) };
            if field.is_null() {
                break;
            }
            out.push(self.field_info(field));
        }
        Ok(out)
    }

    fn find_field(&self, class: u64, name: &str) -> Result<Option<(u64, FieldInfo)>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, name)? else {
            return Ok(None);
        };
        Ok(Some((field as u64, self.field_info(field))))
    }

    fn read_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
    ) -> Result<Option<FieldValue>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, field)? else {
            return Ok(None);
        };
        let info = self.field_info(field);
        let bytes = match object {
            Some(object) if !info.is_static => self.instance_value(field, object as Ptr)?,
            _ => self.static_value(field)?,
        };
        let mut text = decode_scalar(info.kind, &bytes);
        let mut object_ptr = None;
        if info.kind.size() == Some(8) || info.kind.is_reference() {
            if bytes.len() >= 8 {
                let pointer = u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes"));
                if pointer != 0 {
                    object_ptr = Some(pointer);
                    if info.kind == TypeKind::String {
                        text = self.read_il2cpp_string(pointer as Ptr).ok();
                    }
                }
            }
        }
        Ok(Some(FieldValue {
            bytes,
            kind: info.kind,
            text,
            object: object_ptr,
        }))
    }

    fn write_field(
        &self,
        class: u64,
        field: &str,
        object: Option<u64>,
        bytes: &[u8],
    ) -> Result<Option<usize>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let class = class as Ptr;
        let Some(field) = self.field_pointer(class, field)? else {
            return Ok(None);
        };
        let info = self.field_info(field);
        let written = match object {
            Some(object) if !info.is_static => self.instance_store(field, object as Ptr, bytes)?,
            _ => self.static_store(field, bytes)?,
        };
        Ok(Some(written))
    }

    fn find_method(&self, class: u64, name: &str, argc: i32) -> Result<Option<MethodInfo>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let method = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(name)?.as_ptr(), argc)
        };
        if method.is_null() {
            return Ok(None);
        }
        let param_count = unsafe { (self.api.method_get_param_count)(method) };
        let flags = match self.api.method_get_flags {
            Some(get) => unsafe { get(method, std::ptr::null_mut()) },
            None => 0,
        };
        Ok(Some(MethodInfo {
            name: name.to_string(),
            param_count,
            pointer: method as u64,
            is_static: flags & METHOD_STATIC != 0,
        }))
    }

    fn invoke(
        &self,
        class: u64,
        method: &str,
        argc: i32,
        object: Option<u64>,
        args: &[Arg],
    ) -> Result<Option<InvokeResult>> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(None);
        }
        if args.len() != argc as usize {
            bail!("参数个数不匹配：方法需要 {argc} 个，给了 {}", args.len());
        }

        trace_debug(&format!(
            "invoke {method}: methodPtr={method_ptr:p} code={:#x} argc={argc}",
            unsafe { *(method_ptr as *const usize) }
        ));
        // `il2cpp_runtime_invoke` 的约定：`params[i]` 对**值类型/标量**是「指向值的
        // 指针」，对**引用类型**则直接就是对象指针（不再一层间接）。所以字符串、对象
        // 指针直接放进 params；只有标量/布尔才分配 16 字节槽并把槽地址放进去。
        let mut slots: Vec<Box<[u8; 16]>> = Vec::with_capacity(args.len());
        let mut params: Vec<Ptr> = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                Arg::Null => params.push(std::ptr::null_mut()),
                Arg::Ptr(v) => params.push(*v as Ptr),
                Arg::Str(text) => {
                    let c = cstr(text)?;
                    let object = unsafe { (self.api.string_new)(c.as_ptr()) };
                    trace_debug(&format!("  arg str {text:?} -> {object:p}"));
                    params.push(object);
                }
                scalar => {
                    let mut slot = Box::new([0u8; 16]);
                    match scalar {
                        Arg::Bool(b) => slot[0] = u8::from(*b),
                        Arg::I4(v) => slot[..4].copy_from_slice(&v.to_le_bytes()),
                        Arg::I8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        Arg::U8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        Arg::R4(v) => slot[..4].copy_from_slice(&v.to_le_bytes()),
                        Arg::R8(v) => slot[..8].copy_from_slice(&v.to_le_bytes()),
                        _ => unreachable!("引用类型已在上面处理"),
                    }
                    params.push(slot.as_mut_ptr() as Ptr);
                    slots.push(slot);
                }
            }
        }
        let mut exception: Ptr = std::ptr::null_mut();
        let result = unsafe {
            (self.api.runtime_invoke)(
                method_ptr,
                object.unwrap_or(0) as Ptr,
                params.as_mut_ptr(),
                &mut exception,
            )
        };
        // 字符串/对象由 IL2CPP 的 GC 管理，这里不释放。

        if !exception.is_null() {
            let exception_class = unsafe { *(exception as *const Ptr) };
            let name = self.class_name(exception_class);
            return Ok(Some(InvokeResult {
                object: None,
                text: None,
                exception: Some(format!("{name} @ {:#x}", exception as u64)),
            }));
        }
        let mut text = None;
        let mut object_pointer = None;
        if !result.is_null() {
            // `il2cpp_runtime_invoke` 对引用类型返回对象指针；对值类型返回的是
            // **装箱对象**（klass@0、monitor@8、值在 GC 头之后），不能直接当值读。
            let return_type = unsafe { (self.api.method_get_return_type)(method_ptr) };
            let return_kind = self.type_kind(return_type);
            object_pointer = Some(result as u64);
            if return_kind.is_reference() || return_kind == TypeKind::String {
                let klass = unsafe { *(result as *const Ptr) };
                if !klass.is_null() && self.class_name(klass) == "System.String" {
                    text = self.read_il2cpp_string(result).ok();
                }
            } else {
                // 值类型：先 unbox 拿数据指针，再按类型大小解码（标量转文本，
                // 结构体回 hex 字节）。
                if let Ok(size) = self.size_of_type(return_type) {
                    let data = unsafe { (self.api.object_unbox)(result) };
                    if !data.is_null() {
                        let bytes = self.read_bytes(data, size);
                        text =
                            decode_scalar(return_kind, &bytes).or_else(|| Some(hex_encode(&bytes)));
                    }
                }
            }
        }
        Ok(Some(InvokeResult {
            object: object_pointer,
            text,
            exception: None,
        }))
    }

    #[cfg(windows)]
    fn hook_method(
        &self,
        class: u64,
        method: &str,
        argc: i32,
        text: &str,
        call_original: bool,
    ) -> Result<Option<u64>> {
        let _registration = self.attach_scope()?;
        if call_original && argc != 0 {
            bail!(
                "call_original 跳板目前只支持 0 参数方法（{method} 需要 {argc} 个参数）；\
                 仅替换返回值（不带 --call-original）可以 hook 任意参数个数"
            );
        }
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(None);
        }
        // 桩返回的是字符串对象指针，只对引用类型返回值安全（值类型会把它当值用）。
        let return_type = unsafe { (self.api.method_get_return_type)(method_ptr) };
        let kind = self.type_kind(return_type);
        if !(kind.is_reference() || kind == TypeKind::String) {
            bail!("hook 只支持返回引用类型的方法（{method} 返回 {kind:?}）");
        }
        // Il2CppMethodInfo 的第一个字段就是 `methodPointer`：直接调用代码地址。
        let code = unsafe { *(method_ptr as *const usize) };
        if code == 0 {
            bail!("方法 {method} 的 methodPointer 是空指针");
        }

        let mut hooks = self
            .hooks
            .lock()
            .map_err(|_| anyhow::anyhow!("hook 表锁中毒"))?;
        if hooks.contains_key(&code) {
            bail!("方法 {method}（{code:#x}）已经 hook 过，先 unhook_method");
        }
        let flags = match self.api.method_get_flags {
            Some(get) => unsafe { get(method_ptr, std::ptr::null_mut()) },
            None => 0,
        };
        let stub = if flags & METHOD_STATIC != 0 {
            hook_string_static as *const () as usize
        } else {
            hook_string_instance as *const () as usize
        };
        *HOOK_TEXT
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = text.to_string();
        HOOK_STRING_NEW.store(self.api.string_new as usize, Ordering::Relaxed);

        // `mov rax, imm64; jmp rax` 补丁。
        let mut jump = Vec::with_capacity(HOOK_LEN);
        jump.push(0x48);
        jump.push(0xB8);
        jump.extend_from_slice(&(stub as u64).to_le_bytes());
        jump.extend_from_slice(&[0xFF, 0xE0]);

        let (original, trampoline_address, patch) = if call_original {
            // 先把入口字节抄出来，按跳板地址重定位（rip 相对/相对跳转都要改），
            // 再把跳板写进可执行内存，最后用补丁覆盖 `consumed` 字节。
            let mut head = [0u8; 32];
            unsafe {
                std::ptr::copy_nonoverlapping(code as *const u8, head.as_mut_ptr(), head.len());
            }
            let trampoline_address = match unsafe { Self::alloc_near(code, 128) } {
                Some(address) => address,
                None => bail!("VirtualAlloc 跳板内存失败"),
            };
            let memory = trampoline_address as *mut c_void;
            let relocated =
                match crate::hook::relocate_prologue(&head, code, trampoline_address, HOOK_LEN) {
                    Ok(relocated) => relocated,
                    Err(err) => {
                        unsafe {
                            VirtualFree(memory, 0, MEM_RELEASE);
                        }
                        return Err(err.context(format!(
                            "方法 {method} 的入口指令无法搬移，不能 call 原方法"
                        )));
                    }
                };
            if relocated.bytes.len() > 128 {
                unsafe {
                    VirtualFree(memory, 0, MEM_RELEASE);
                }
                bail!("跳板需要 {} 字节，超过 128 字节上限", relocated.bytes.len());
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    relocated.bytes.as_ptr(),
                    memory as *mut u8,
                    relocated.bytes.len(),
                );
            }
            let mut original = vec![0u8; relocated.consumed];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    code as *const u8,
                    original.as_mut_ptr(),
                    relocated.consumed,
                );
            }
            let mut patch = vec![0x90u8; relocated.consumed];
            patch[..jump.len()].copy_from_slice(&jump);
            HOOK_TRAMPOLINE.store(trampoline_address, Ordering::Relaxed);
            HOOK_MODE.store(1, Ordering::Relaxed);
            (original, trampoline_address, patch)
        } else {
            let mut original = vec![0u8; HOOK_LEN];
            unsafe {
                std::ptr::copy_nonoverlapping(code as *const u8, original.as_mut_ptr(), HOOK_LEN);
            }
            HOOK_TRAMPOLINE.store(0, Ordering::Relaxed);
            HOOK_MODE.store(0, Ordering::Relaxed);
            (original, 0, jump)
        };

        unsafe {
            self.write_code(code, &patch)?;
        }
        hooks.insert(
            code,
            HookRecord {
                original,
                trampoline: trampoline_address,
            },
        );
        Ok(Some(code as u64))
    }

    #[cfg(windows)]
    fn unhook_method(&self, class: u64, method: &str, argc: i32) -> Result<bool> {
        let _registration = self.attach_scope()?;
        let method_ptr = unsafe {
            (self.api.class_get_method_from_name)(class as Ptr, cstr(method)?.as_ptr(), argc)
        };
        if method_ptr.is_null() {
            return Ok(false);
        }
        let code = unsafe { *(method_ptr as *const usize) };

        let mut hooks = self
            .hooks
            .lock()
            .map_err(|_| anyhow::anyhow!("hook 表锁中毒"))?;
        let Some(record) = hooks.remove(&code) else {
            return Ok(false);
        };
        unsafe {
            self.write_code(code, &record.original)?;
            if record.trampoline != 0 {
                VirtualFree(record.trampoline as *mut c_void, 0, MEM_RELEASE);
            }
        }
        if hooks.is_empty() {
            HOOK_TRAMPOLINE.store(0, Ordering::Relaxed);
            HOOK_MODE.store(0, Ordering::Relaxed);
        }
        Ok(true)
    }

    #[cfg(target_os = "android")]
    fn hook_method(
        &self,
        _class: u64,
        _method: &str,
        _argc: i32,
        _text: &str,
        _call_original: bool,
    ) -> Result<Option<u64>> {
        bail!("Android 不支持固定字符串替换；请使用具有独立生命周期的 Lua trace hook")
    }

    #[cfg(target_os = "android")]
    fn unhook_method(&self, _class: u64, _method: &str, _argc: i32) -> Result<bool> {
        bail!("Android 不支持固定字符串替换；请使用 Lua trace hook")
    }

    fn read_string(&self, object: u64) -> Result<String> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        self.read_il2cpp_string(object as Ptr)
    }

    fn new_object(&self, class: u64) -> Result<u64> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        // 类初始化（cctor）由 il2cpp_object_new 自己负责。
        let object = unsafe { (self.api.object_new)(class as Ptr) };
        if object.is_null() {
            bail!("il2cpp_object_new 返回空（类指针 {class:#x}）");
        }
        Ok(object as u64)
    }

    fn new_string(&self, text: &str) -> Result<u64> {
        #[cfg(target_os = "android")]
        self.domain()?;
        #[cfg(windows)]
        let _registration = self.attach_scope()?;
        let c = cstr(text)?;
        let object = unsafe { (self.api.string_new)(c.as_ptr()) };
        if object.is_null() {
            bail!("il2cpp_string_new 返回空");
        }
        Ok(object as u64)
    }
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

/// 非 Windows 平台的占位（编译期保留 API）。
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

/// 十六进制编码供调试输出使用。
#[allow(dead_code)]
pub(crate) fn debug_bytes(bytes: &[u8]) -> String {
    hex_encode(bytes)
}

// ---- trace hook（拦截任意静态方法的前 4 个参数）----------------------------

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

/// 安装「静态 4 参方法」trace hook（可以同时装多个：按方法入口地址登记）。
///
/// 桩的调用约定（x64）：第 1/3 个参数分别在 `rcx`/`r8`，桩把它们（按整数/指针）
/// 传给 `callback`，然后恢复全部参数寄存器、跳到跳板执行被覆盖的原入口指令。
/// 方法可以是静态或实例方法（实例方法的 `this` 在 `rcx`，即 `callback` 的第 1 参），
/// 但入口前 12 字节必须能被 [`crate::hook::relocate_prologue`] 搬移。
///
/// 同一入口重复安装直接返回已有 hook（幂等，不会二次打补丁）；摘掉某个 hook 用
/// [`unhook_trace_hook`]，全部摘掉用 [`unhook_all_trace_hooks`]。
#[cfg(any(windows, target_os = "android"))]
pub fn install_static4_trace_hook(
    class: Ptr,
    method: &str,
    argc: i32,
    callback: TraceHook,
    call_original: bool,
    label: &'static str,
) -> Result<Option<u64>> {
    let api = api().context("RuntimeHost 尚未 attach（没有可用的 il2cpp API 表）")?;
    #[cfg(windows)]
    let _registration = scope_api(&api)?;
    let method_ptr =
        unsafe { (api.class_get_method_from_name)(class, cstr(method)?.as_ptr(), argc) };
    if method_ptr.is_null() {
        return Ok(None);
    }
    let code = unsafe { *(method_ptr as *const usize) };
    if code == 0 {
        bail!("方法 {method} 的 methodPointer 是空指针");
    }
    install_trace_hook_at(code, method, callback, call_original, label)?;
    Ok(Some(code as u64))
}

#[cfg(target_os = "android")]
fn install_trace_hook_at(
    code: usize,
    method: &str,
    callback: TraceHook,
    call_original: bool,
    label: &'static str,
) -> Result<()> {
    install_android_trace(code, method, callback, call_original, label, None)
}

#[cfg(target_os = "android")]
#[allow(dead_code)] // Shared adapter entry point; PC-native capture is unavailable on Android.
pub(super) fn install_around4_hook(
    code: usize,
    callback: unsafe extern "C" fn(usize, usize, usize, usize) -> usize,
    original: &AtomicUsize,
    label: &'static str,
) -> Result<()> {
    let callback: TraceHook = unsafe { std::mem::transmute(callback) };
    install_android_trace(code, label, callback, false, label, Some(original))
}

#[cfg(target_os = "android")]
fn install_android_trace(
    code: usize,
    _method: &str,
    callback: TraceHook,
    call_original: bool,
    label: &'static str,
    original_out: Option<&AtomicUsize>,
) -> Result<()> {
    let mut hooks = TRACE_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = hooks
        .iter()
        .find(|hook| hook.code == code && hook.installed)
    {
        if let Some(out) = original_out {
            if existing.callback != callback as usize || existing.call_original != call_original {
                bail!("原生入口已由其他回调占用");
            }
            out.store(existing.trampoline, Ordering::Release);
        }
        return Ok(());
    }
    let native =
        crate::android_native::install(code, callback as usize, call_original, original_out)?;
    if let Some(retired) = hooks.iter_mut().find(|hook| {
        hook.code == code
            && hook.callback == callback as usize
            && hook.call_original == call_original
    }) {
        retired.installed = true;
        retired.label = label;
        return Ok(());
    }
    hooks.push(TraceHookEntry {
        code,
        trampoline: native.trampoline,
        original: native.original_bytes,
        label,
        callback: callback as usize,
        call_original,
        installed: true,
    });
    Ok(())
}

/// 已解析入口后的安装路径；合成机器码回归与实际 IL2CPP 入口共用它。
#[cfg(windows)]
fn install_trace_hook_at(
    code: usize,
    method: &str,
    callback: TraceHook,
    call_original: bool,
    label: &'static str,
) -> Result<()> {
    install_trace_hook_at_inner(code, method, callback, call_original, label, None)
}

/// Four scalar arguments and a scalar return, with the original trampoline
/// published before any caller can enter the replacement. Retired pages stay live.
#[cfg(windows)]
pub(super) fn install_around4_hook(
    code: usize,
    callback: unsafe extern "C" fn(usize, usize, usize, usize) -> usize,
    original: &AtomicUsize,
    label: &'static str,
) -> Result<()> {
    let callback: TraceHook = unsafe { std::mem::transmute(callback) };
    install_trace_hook_at_inner(code, label, callback, false, label, Some(original))
}

#[cfg(windows)]
fn install_trace_hook_at_inner(
    code: usize,
    method: &str,
    callback: TraceHook,
    call_original: bool,
    label: &'static str,
    original_out: Option<&AtomicUsize>,
) -> Result<()> {
    let mut hooks = TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(existing) = hooks
        .iter()
        .find(|hook| hook.code == code && hook.installed)
    {
        if let Some(slot) = original_out {
            if existing.callback != callback as usize || existing.call_original != call_original {
                bail!("原生入口已由其他回调占用");
            }
            let _ =
                slot.compare_exchange(0, existing.trampoline, Ordering::SeqCst, Ordering::SeqCst);
        }
        trace_debug(&format!(
            "trace hook 已存在：{} @ {code:#x}（请求方 {label}）",
            existing.label
        ));
        return Ok(());
    }

    let mut head = [0u8; 32];
    unsafe {
        std::ptr::copy_nonoverlapping(code as *const u8, head.as_mut_ptr(), head.len());
    }
    if let Some(retired) = hooks.iter_mut().find(|hook| {
        hook.code == code
            && !hook.installed
            && hook.callback == callback as usize
            && hook.call_original == call_original
            && head.starts_with(&hook.original)
    }) {
        if let Some(slot) = original_out {
            let _ =
                slot.compare_exchange(0, retired.trampoline, Ordering::SeqCst, Ordering::SeqCst);
        }
        // 不重写旧块：另一线程仍可能正在执行它。
        unsafe {
            patch_code(
                code,
                &trace_entry_patch(retired.stub, retired.original.len()),
            )?
        };
        retired.installed = true;
        retired.label = label;
        trace_debug(&format!(
            "trace hook 已复用退役块：{label} @ {code:#x}（memory {:#x}）",
            retired.memory
        ));
        return Ok(());
    }
    let memory = match unsafe { RuntimeHost::alloc_near(code, 256) } {
        Some(address) => address,
        None => bail!("VirtualAlloc trace 跳板内存失败"),
    };
    let trampoline = memory;
    let stub = memory + 128;
    let relocated = match crate::hook::relocate_prologue(&head, code, trampoline, HOOK_LEN) {
        Ok(relocated) => relocated,
        Err(err) => {
            unsafe {
                VirtualFree(memory as *mut c_void, 0, MEM_RELEASE);
            }
            return Err(err.context(format!(
                "方法 {method} 的入口指令无法搬移，不能安装 trace hook"
            )));
        }
    };
    if relocated.bytes.len() > 128 {
        unsafe {
            VirtualFree(memory as *mut c_void, 0, MEM_RELEASE);
        }
        bail!(
            "trace 跳板需要 {} 字节，超过 128 字节上限",
            relocated.bytes.len()
        );
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            relocated.bytes.as_ptr(),
            trampoline as *mut u8,
            relocated.bytes.len(),
        );
    }

    // 桩：push rcx,rdx,r8,r9; sub rsp,0x28;
    //     mov rcx,[rsp+0x40]（第 1 参）; mov rdx,[rsp+0x38]（第 2 参）;
    //     mov r8,[rsp+0x30]（第 3 参）; mov r9,[rsp+0x28]（第 4 参）;
    //     mov rax, callback; call rax; add rsp,0x28; pop r9,r8,rdx,rcx;
    //     mov rax, trampoline; jmp rax（或者直接 ret）
    let mut stub_bytes = Vec::with_capacity(80);
    stub_bytes.extend_from_slice(&[0x51, 0x52, 0x41, 0x50, 0x41, 0x51]);
    stub_bytes.extend_from_slice(&[0x48, 0x83, 0xEC, 0x28]);
    stub_bytes.extend_from_slice(&[0x48, 0x8B, 0x4C, 0x24, 0x40]);
    stub_bytes.extend_from_slice(&[0x48, 0x8B, 0x54, 0x24, 0x38]);
    stub_bytes.extend_from_slice(&[0x4C, 0x8B, 0x44, 0x24, 0x30]);
    stub_bytes.extend_from_slice(&[0x4C, 0x8B, 0x4C, 0x24, 0x28]);
    stub_bytes.push(0x48);
    stub_bytes.push(0xB8);
    stub_bytes.extend_from_slice(&(callback as usize as u64).to_le_bytes());
    stub_bytes.extend_from_slice(&[0xFF, 0xD0]);
    stub_bytes.extend_from_slice(&[0x48, 0x83, 0xC4, 0x28]);
    stub_bytes.extend_from_slice(&[0x41, 0x59, 0x41, 0x58, 0x5A, 0x59]);
    if call_original {
        stub_bytes.push(0x48);
        stub_bytes.push(0xB8);
        stub_bytes.extend_from_slice(&(trampoline as u64).to_le_bytes());
        stub_bytes.extend_from_slice(&[0xFF, 0xE0]);
    } else {
        // 回调自行决定是否调原跳板；保留其标量返回值 RAX（HGSDK createRequest）。
        stub_bytes.push(0xC3);
    }
    debug_assert!(stub_bytes.len() <= 128);
    unsafe {
        std::ptr::copy_nonoverlapping(stub_bytes.as_ptr(), stub as *mut u8, stub_bytes.len());
    }
    // 只在发布入口之前写这块代码；发布后即使退役也不再改写或释放。
    let mut old_protect = 0u32;
    let executable = unsafe {
        VirtualProtect(
            memory as *mut c_void,
            256,
            PAGE_EXECUTE_READ,
            &mut old_protect,
        )
    };
    if executable == 0 {
        let error = std::io::Error::last_os_error();
        unsafe { VirtualFree(memory as *mut c_void, 0, MEM_RELEASE) };
        return Err(error).context("VirtualProtect trace 代码页失败");
    }
    if unsafe { FlushInstructionCache(GetCurrentProcess(), memory as *const c_void, 256) } == 0 {
        let error = std::io::Error::last_os_error();
        unsafe { VirtualFree(memory as *mut c_void, 0, MEM_RELEASE) };
        return Err(error).context("FlushInstructionCache trace 代码页失败");
    }

    let mut original = vec![0u8; relocated.consumed];
    unsafe {
        std::ptr::copy_nonoverlapping(code as *const u8, original.as_mut_ptr(), relocated.consumed);
    }
    let patch = trace_entry_patch(stub, relocated.consumed);
    if let Some(slot) = original_out {
        let _ = slot.compare_exchange(0, trampoline, Ordering::SeqCst, Ordering::SeqCst);
    }
    if let Err(err) = unsafe { patch_code(code, &patch) } {
        // patch_code 只在首次 VirtualProtect 失败、尚未写入口时返回 Err，
        // 所以这里的代码块尚未发布，可以释放。
        if !original_out.is_some_and(|slot| slot.load(Ordering::SeqCst) == trampoline) {
            unsafe {
                VirtualFree(memory as *mut c_void, 0, MEM_RELEASE);
            }
        }
        return Err(err);
    }

    hooks.push(TraceHookEntry {
        code,
        memory,
        stub,
        trampoline,
        original,
        label,
        callback: callback as usize,
        call_original,
        installed: true,
    });
    trace_debug(&format!(
        "trace hook 已安装：{label} @ {code:#x}（stub {stub:#x}, trampoline {trampoline:#x}）"
    ));
    Ok(())
}

#[cfg(windows)]
fn trace_entry_patch(stub: usize, length: usize) -> Vec<u8> {
    let mut patch = vec![0x90u8; length];
    patch[0] = 0x48;
    patch[1] = 0xB8;
    patch[2..10].copy_from_slice(&(stub as u64).to_le_bytes());
    patch[10] = 0xFF;
    patch[11] = 0xE0;
    patch
}

/// 摘掉指定入口地址上的 trace hook：恢复原始字节，保留退役桩/跳板至进程退出。
/// 没有装过这个入口时返回 `false`。
#[cfg(windows)]
pub fn unhook_trace_hook(code: u64) -> Result<bool> {
    let mut hooks = TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Some(entry) = hooks
        .iter_mut()
        .find(|hook| hook.code == code as usize && hook.installed)
    else {
        return Ok(false);
    };
    // 恢复失败时保留活动登记和全部代码；成功后也不能释放正在执行的桩。
    unsafe { patch_code(entry.code, &entry.original)? };
    entry.installed = false;
    trace_debug(&format!(
        "trace hook 已卸载：{} @ {:#x}",
        entry.label, entry.code
    ));
    Ok(true)
}

/// Android unhook changes the permanent gateway to its retained original.
/// Restoring physical instructions would free Dobby-owned relocation state
/// while an in-flight callback could still use it.
#[cfg(target_os = "android")]
pub fn unhook_trace_hook(code: u64) -> Result<bool> {
    let mut hooks = TRACE_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = hooks
        .iter_mut()
        .find(|hook| hook.code == code as usize && hook.installed)
    else {
        return Ok(false);
    };
    crate::android_native::disable(code as usize);
    entry.installed = false;
    Ok(true)
}

#[cfg(target_os = "android")]
pub fn unhook_all_trace_hooks() -> usize {
    let mut hooks = TRACE_HOOKS.lock().unwrap_or_else(|e| e.into_inner());
    let mut count = 0;
    for entry in hooks.iter_mut().filter(|hook| hook.installed) {
        crate::android_native::disable(entry.code);
        entry.installed = false;
        count += 1;
    }
    count
}

/// 摘掉全部 trace hook，返回成功恢复的个数。
#[cfg(windows)]
pub fn unhook_all_trace_hooks() -> usize {
    let mut hooks = TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let mut restored = 0usize;
    for entry in hooks.iter_mut().filter(|hook| hook.installed) {
        match unsafe { patch_code(entry.code, &entry.original) } {
            Ok(()) => {
                entry.installed = false;
                restored += 1;
            }
            Err(error) => trace_debug(&format!(
                "trace hook 恢复失败，保留活动登记：{} @ {:#x}：{error:#}",
                entry.label, entry.code
            )),
        }
    }
    trace_debug(&format!("已卸载全部 trace hook（{restored} 个入口复原）"));
    restored
}

/// 已安装 trace hook 的快照（给 `trace_hooks` op / CLI 用）。
pub struct TraceHookInfo {
    pub code: u64,
    pub label: &'static str,
    pub trampoline: u64,
    pub original_bytes: usize,
    pub call_original: bool,
}

#[cfg(any(windows, target_os = "android"))]
pub fn trace_hooks() -> Vec<TraceHookInfo> {
    TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .filter(|hook| hook.installed)
        .map(|hook| TraceHookInfo {
            code: hook.code as u64,
            label: hook.label,
            trampoline: hook.trampoline as u64,
            original_bytes: hook.original.len(),
            call_original: hook.call_original,
        })
        .collect()
}

/// 是否仍登记为已安装；恢复入口失败的 hook 也会保留活动登记，便于重试。
pub fn trace_hook_is_installed(code: u64) -> bool {
    TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .any(|hook| hook.code == code as usize && hook.installed)
}

/// 历史槽位的地址不能代替所有权：同一目标可能已由另一种回调接管。
pub fn trace_hook_matches(code: u64, callback: TraceHook) -> bool {
    TRACE_HOOKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .iter()
        .any(|hook| {
            hook.code == code as usize && hook.installed && hook.callback == callback as usize
        })
}

#[cfg(not(any(windows, target_os = "android")))]
pub fn unhook_trace_hook(_code: u64) -> Result<bool> {
    bail!("trace hook 只在 Windows 上实现")
}

#[cfg(not(any(windows, target_os = "android")))]
pub fn unhook_all_trace_hooks() -> usize {
    0
}

#[cfg(not(any(windows, target_os = "android")))]
pub fn trace_hooks() -> Vec<TraceHookInfo> {
    Vec::new()
}
/// trace hook 用来「抓实例指针」时保存的 `this`（rcx）与命中次数。
static CAPTURED_THIS: AtomicUsize = AtomicUsize::new(0);
static CAPTURED_HITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// trace 回调：把被 hook 的实例方法的 `this`（rcx）记下来。
///
/// 只写一个原子量，不做任何 IL2CPP 调用，避免在被 hook 的游戏线程里出问题。
pub unsafe extern "C" fn capture_this_callback(a: usize, _b: usize, _c: usize, _d: usize) {
    if a != 0 {
        CAPTURED_THIS.store(a, Ordering::SeqCst);
        CAPTURED_HITS.fetch_add(1, Ordering::Relaxed);
    }
}

/// 在任意实例方法上装 trace hook，只捕获它的 `this` 指针（不读参数、不改行为）。
///
/// 用途：像 `Torappu.PlayerData` 这种「没有静态字段直接持有实例」的对象，先 hook
/// 一个必然会被调用的实例方法，等游戏自己调用它时就能拿到活动对象地址，再用
/// `read_field --object <地址>` 读字段。
#[cfg(any(windows, target_os = "android"))]
pub fn hook_capture_this(
    class: Ptr,
    method: &str,
    argc: i32,
    call_original: bool,
) -> Result<Option<u64>> {
    // 只替换上一次 `hook-capture` 装的钩子；其它插件（unity-log / enemy-hp / Lua）的
    // trace hook 各自独立，不会被摘掉。
    static CAPTURE_HOOK: AtomicUsize = AtomicUsize::new(0);
    let previous = CAPTURE_HOOK.swap(0, Ordering::SeqCst);
    if previous != 0 {
        let _ = unhook_trace_hook(previous as u64);
    }
    let code = install_static4_trace_hook(
        class,
        method,
        argc,
        capture_this_callback,
        call_original,
        "capture-this",
    )?;
    if let Some(code) = code {
        CAPTURE_HOOK.store(code as usize, Ordering::SeqCst);
    }
    Ok(code)
}

/// 最近一次捕获到的实例指针与命中次数。
pub fn captured_this() -> (usize, u64) {
    (
        CAPTURED_THIS.load(Ordering::SeqCst),
        CAPTURED_HITS.load(Ordering::Relaxed),
    )
}

/// 清空捕获结果。
pub fn clear_captured() {
    CAPTURED_THIS.store(0, Ordering::SeqCst);
    CAPTURED_HITS.store(0, Ordering::Relaxed);
}

/// 在 `UnityEngine.Application` 上安装 `CallLogCallback` trace hook。
///
/// 由 `unity-log` 插件调用：`CallLogCallback(string logString, string stackTrace,
/// LogType type, bool invokedOnMainThread)`，桩只取 `logString` 与 `type`。
#[cfg(any(windows, target_os = "android"))]
pub fn hook_unity_log_callback(call_original: bool) -> Result<Option<u64>> {
    let api = api().context("RuntimeHost 尚未 attach（没有可用的 il2cpp API 表）")?;
    let domain = unsafe { (api.domain_get)() };
    let _registration = scope_current_thread(&api, domain)?;
    if domain.is_null() {
        bail!("il2cpp_domain_get() 返回空（IL2CPP 还没初始化）");
    }
    // 诊断/标定用：可以用环境变量临时改目标（默认 UnityEngine.Application.CallLogCallback）。
    let namespace = std::env::var("DTNEXT_TRACE_NS").unwrap_or_else(|_| "UnityEngine".into());
    let class_name = std::env::var("DTNEXT_TRACE_CLASS").unwrap_or_else(|_| "Application".into());
    let method_name =
        std::env::var("DTNEXT_TRACE_METHOD").unwrap_or_else(|_| "CallLogCallback".into());
    let argc: i32 = std::env::var("DTNEXT_TRACE_ARGC")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(4);
    let namespace = cstr(&namespace)?;
    let name = cstr(&class_name)?;
    let mut class: Ptr = std::ptr::null_mut();
    for assembly in ["UnityEngine.CoreModule.dll", "UnityEngine.dll"] {
        let assembly = unsafe { (api.domain_assembly_open)(domain, cstr(assembly)?.as_ptr()) };
        if assembly.is_null() {
            continue;
        }
        let image = unsafe { (api.assembly_get_image)(assembly) };
        if image.is_null() {
            continue;
        }
        let found = unsafe { (api.class_from_name)(image, namespace.as_ptr(), name.as_ptr()) };
        if !found.is_null() {
            class = found;
            break;
        }
    }
    if class.is_null() {
        bail!("找不到 UnityEngine.Application（UnityEngine.CoreModule.dll 未加载？）");
    }
    install_static4_trace_hook(
        class,
        &method_name,
        argc,
        unity_log_callback,
        call_original,
        "unity-log",
    )
}

/// 非 Windows 平台没有 trace hook。
#[cfg(not(any(windows, target_os = "android")))]
pub fn hook_unity_log_callback(_call_original: bool) -> Result<Option<u64>> {
    bail!("trace hook 只在 Windows 上实现")
}

/// 非 Windows 平台没有 trace hook。
#[cfg(not(any(windows, target_os = "android")))]
pub fn hook_capture_this(
    _class: Ptr,
    _method: &str,
    _argc: i32,
    _call_original: bool,
) -> Result<Option<u64>> {
    bail!("trace hook 只在 Windows 上实现")
}
