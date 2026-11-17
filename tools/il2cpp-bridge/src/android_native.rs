//! Android/Bionic native services. Only already-loaded game and hook libraries
//! may be resolved. This module never initializes a second IL2CPP runtime.
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

#[link(name = "dl")]
extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dladdr(address: *const c_void, info: *mut DlInfo) -> c_int;
}
extern "C" {
    fn mmap(
        address: *mut c_void,
        length: usize,
        protection: c_int,
        flags: c_int,
        fd: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(address: *mut c_void, length: usize, protection: c_int) -> c_int;
    fn munmap(address: *mut c_void, length: usize) -> c_int;
    fn getpagesize() -> c_int;
}
#[repr(C)]
struct DlInfo {
    filename: *const c_char,
    base: *mut c_void,
    symbol_name: *const c_char,
    symbol_address: *mut c_void,
}

fn loader_error() -> String {
    let error = unsafe { dlerror() };
    if error.is_null() {
        "unknown dynamic loader error".into()
    } else {
        unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned()
    }
}

/// RTLD_NOLOAD is essential: querying readiness must not run ELF constructors
/// early or bypass the original game's dependency/metadata initialization.
pub fn loaded_module(name: &str) -> Result<*mut c_void> {
    static MODULES: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    let mut modules = MODULES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(module) = modules.get(name) {
        return Ok(*module as *mut c_void);
    }
    let c_name = CString::new(name)?;
    let module = unsafe { dlopen(c_name.as_ptr(), 2 | 4) }; // NOW | NOLOAD
    if module.is_null() {
        bail!("已加载模块 {name} 不可见：{}", loader_error());
    }
    // Retain handles for process lifetime, including Dobby's executable pages.
    modules.insert(name.to_owned(), module as usize);
    Ok(module)
}

/// # Safety
/// `module` must be a live dlopen handle and `name` a NUL-terminated C string.
pub unsafe fn symbol(module: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { dlsym(module, name) }
}

pub fn resolve(module: *mut c_void, name: &str) -> Result<*mut c_void> {
    let name_c = CString::new(name)?;
    let address = unsafe { symbol(module, name_c.as_ptr()) };
    if address.is_null() {
        bail!("已加载模块缺少导出 {name}：{}", loader_error());
    }
    Ok(address)
}

/// Report the actual ELF load base, not Bionic's opaque dlopen handle.
pub fn module_base(module: *mut c_void) -> Result<usize> {
    let name = CString::new("il2cpp_domain_get")?;
    let address = unsafe { symbol(module, name.as_ptr()) };
    if address.is_null() {
        bail!("libil2cpp.so 缺少 il2cpp_domain_get");
    }
    let mut info = DlInfo {
        filename: std::ptr::null(),
        base: std::ptr::null_mut(),
        symbol_name: std::ptr::null(),
        symbol_address: std::ptr::null_mut(),
    };
    if unsafe { dladdr(address, &mut info) } == 0 || info.base.is_null() {
        bail!("无法解析 libil2cpp.so 的 ELF 加载基址");
    }
    Ok(info.base as usize)
}

type DobbyHook = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> c_int;
type DobbyDestroy = unsafe extern "C" fn(*mut c_void) -> c_int;
#[derive(Clone, Copy)]
struct Dobby {
    hook: DobbyHook,
    destroy: DobbyDestroy,
}
fn dobby() -> Result<Dobby> {
    static FUNCTION: OnceLock<Dobby> = OnceLock::new();
    if let Some(function) = FUNCTION.get() {
        return Ok(*function);
    }
    let module = loaded_module("libdobby.so")
        .context("Android ARM64 hooks require the authorized loader to preload libdobby.so")?;
    let name = CString::new("DobbyHook")?;
    let function = unsafe { symbol(module, name.as_ptr()) };
    if function.is_null() {
        bail!("libdobby.so 未导出 DobbyHook");
    }
    let destroy = resolve(module, "DobbyDestroy")?;
    let function = Dobby {
        hook: unsafe { std::mem::transmute(function) },
        destroy: unsafe { std::mem::transmute(destroy) },
    };
    let _ = FUNCTION.set(function);
    Ok(function)
}

/// Make newly generated instructions coherent without relying on a compiler-rt
/// helper being exported by Bionic. CTR_EL0 line sizes are expressed in words,
/// independently of the kernel's 4/16 KiB virtual-memory page size.
#[cfg(target_arch = "aarch64")]
unsafe fn synchronize_instruction_cache(start: usize, length: usize) -> Result<()> {
    let end = start.checked_add(length).context("指令缓存范围溢出")?;
    if start == end {
        return Ok(());
    }
    let ctr: u64;
    unsafe {
        core::arch::asm!("mrs {ctr}, ctr_el0", ctr = out(reg) ctr,
            options(nostack, preserves_flags));
    }
    let data_line = 4usize << ((ctr >> 16) & 0xf);
    let instruction_line = 4usize << (ctr & 0xf);
    let mut address = start & !(data_line - 1);
    while address < end {
        unsafe {
            core::arch::asm!("dc cvau, {address}", address = in(reg) address,
                options(nostack, preserves_flags));
        }
        address += data_line;
    }
    unsafe {
        core::arch::asm!("dsb ish", options(nostack, preserves_flags));
    }
    address = start & !(instruction_line - 1);
    while address < end {
        unsafe {
            core::arch::asm!("ic ivau, {address}", address = in(reg) address,
                options(nostack, preserves_flags));
        }
        address += instruction_line;
    }
    unsafe {
        core::arch::asm!("dsb ish", "isb", options(nostack, preserves_flags));
    }
    Ok(())
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn synchronize_instruction_cache(_start: usize, _length: usize) -> Result<()> {
    bail!("Android 原生代码缓存同步仅支持 ARM64")
}

/// Build immutable RX code from an unpublished RW mapping. Page size is queried
/// rather than hardcoded so Android's 16 KiB page-size devices are supported.
fn executable(bytes: &[u8]) -> Result<usize> {
    let page = unsafe { getpagesize() };
    if page <= 0 || !(page as usize).is_power_of_two() {
        bail!("无效系统页大小：{page}");
    }
    let size = bytes
        .len()
        .checked_add(page as usize - 1)
        .context("代码页大小溢出")?
        & !(page as usize - 1);
    let memory = unsafe { mmap(std::ptr::null_mut(), size, 1 | 2, 2 | 0x20, -1, 0) };
    if memory as isize == -1 {
        return Err(std::io::Error::last_os_error()).context("mmap hook code");
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
    }
    if unsafe { mprotect(memory, size, 1 | 4) } != 0 {
        let error = std::io::Error::last_os_error();
        unsafe {
            munmap(memory, size);
        }
        return Err(error).context("mprotect hook code RX");
    }
    if let Err(error) = unsafe { synchronize_instruction_cache(memory as usize, bytes.len()) } {
        unsafe {
            munmap(memory, size);
        }
        return Err(error);
    }
    // The mapping is intentionally retained once published.
    Ok(memory as usize)
}

struct Entry {
    route: &'static AtomicUsize,
    original: usize,
    original_bytes: Vec<u8>,
    wrappers: Vec<(usize, bool, usize)>,
    failure: Option<String>,
}
static HOOKS: OnceLock<Mutex<HashMap<usize, Entry>>> = OnceLock::new();

pub(crate) struct Hook {
    pub trampoline: usize,
    pub original_bytes: Vec<u8>,
}

/// A backend that reports success without an original trampoline has violated
/// its ABI. If its own rollback also fails, executing the patched target cannot
/// safely continue. Abort if (and only if) that corrupted target is called;
/// never leave callers spinning forever or fabricate the original's result.
unsafe extern "C" fn failed_backend() -> ! {
    std::process::abort()
}

/// Install once via Dobby and retain its trampoline. Later enable/disable uses
/// a single release-store to a permanent gateway, so an in-flight original or
/// callback never returns into freed/reused memory. DobbyDestroy is not called.
pub(crate) fn install(
    code: usize,
    callback: usize,
    call_original: bool,
    original_out: Option<&AtomicUsize>,
) -> Result<Hook> {
    if !cfg!(target_arch = "aarch64") {
        bail!("Android 原生 hook 仅支持 ARM64");
    }
    if code == 0 || code & 3 != 0 || callback == 0 {
        bail!("无效 ARM64 hook 地址");
    }
    let dobby = dobby()?;
    let mut hooks = HOOKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !hooks.contains_key(&code) {
        let route = Box::leak(Box::new(AtomicUsize::new(0)));
        let gateway = executable(&crate::runtime::arm64_hook::gateway(
            route as *const _ as usize,
        ))?;
        let mut original_bytes = vec![0u8; 16];
        unsafe {
            std::ptr::copy_nonoverlapping(code as *const u8, original_bytes.as_mut_ptr(), 16);
        }
        let mut original = std::ptr::null_mut();
        let result =
            unsafe { (dobby.hook)(code as *mut c_void, gateway as *mut c_void, &mut original) };
        if result != 0 || original.is_null() {
            // Never retry a partially/unsuccessfully installed entry. A nonzero
            // DobbyHook status means it did not install our target; do not call
            // DobbyDestroy then, as the target may belong to another consumer.
            let rollback = result == 0 && unsafe { (dobby.destroy)(code as *mut c_void) } == 0;
            let destination = if rollback {
                code
            } else {
                failed_backend as *const () as usize
            };
            route.store(destination, Ordering::Release);
            let failure = format!("DobbyHook({code:#x}) failed/returned no trampoline (status {result}, rollback {rollback}); entry is poisoned until process exit");
            hooks.insert(
                code,
                Entry {
                    route,
                    original: destination,
                    original_bytes,
                    wrappers: Vec::new(),
                    failure: Some(failure.clone()),
                },
            );
            bail!("{failure}");
        }
        // Always publish a valid bypass before any subsequent allocation can fail.
        route.store(original as usize, Ordering::Release);
        hooks.insert(
            code,
            Entry {
                route,
                original: original as usize,
                original_bytes,
                wrappers: Vec::new(),
                failure: None,
            },
        );
    }
    let entry = hooks.get_mut(&code).expect("inserted native hook");
    if let Some(failure) = &entry.failure {
        bail!("{failure}");
    }
    let active = entry.route.load(Ordering::Acquire);
    if active != entry.original
        && !entry
            .wrappers
            .iter()
            .any(|(cb, mode, stub)| *stub == active && *cb == callback && *mode == call_original)
    {
        bail!("原生入口 {code:#x} 已由其他 hook 占用");
    }
    if let Some(out) = original_out {
        let previous = out.load(Ordering::Acquire);
        if previous != 0 && previous != entry.original {
            bail!("原始跳板输出槽已由其他入口占用");
        }
        out.store(entry.original, Ordering::Release);
    }
    let stub = match entry
        .wrappers
        .iter()
        .find(|(cb, mode, _)| *cb == callback && *mode == call_original)
    {
        Some((_, _, stub)) => *stub,
        None => {
            let stub = executable(&crate::runtime::arm64_hook::trace(
                callback,
                entry.original,
                call_original,
            ))?;
            entry.wrappers.push((callback, call_original, stub));
            stub
        }
    };
    entry.route.store(stub, Ordering::Release);
    Ok(Hook {
        trampoline: entry.original,
        original_bytes: entry.original_bytes.clone(),
    })
}

pub(crate) fn disable(code: usize) -> bool {
    let Some(hooks) = HOOKS.get() else {
        return false;
    };
    let hooks = hooks.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = hooks.get(&code) else {
        return false;
    };
    entry.route.swap(entry.original, Ordering::AcqRel) != entry.original
}
