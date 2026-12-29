use super::*;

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

pub fn captured_this() -> (usize, u64) {
    (
        CAPTURED_THIS.load(Ordering::SeqCst),
        CAPTURED_HITS.load(Ordering::Relaxed),
    )
}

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

#[cfg(not(any(windows, target_os = "android")))]
pub fn hook_unity_log_callback(_call_original: bool) -> Result<Option<u64>> {
    bail!("trace hook 只在 Windows 上实现")
}

#[cfg(not(any(windows, target_os = "android")))]
pub fn hook_capture_this(
    _class: Ptr,
    _method: &str,
    _argc: i32,
    _call_original: bool,
) -> Result<Option<u64>> {
    bail!("trace hook 只在 Windows 上实现")
}
