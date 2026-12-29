use super::*;

/// 桩的调用约定（x64）：第 1/3 个参数分别在 `rcx`/`r8`，桩把它们（按整数/指针）
/// 传给 `callback`，然后恢复全部参数寄存器、跳到跳板执行被覆盖的原入口指令。
/// 方法可以是静态或实例方法（实例方法的 `this` 在 `rcx`，即 `callback` 的第 1 参），
/// 但入口前 12 字节必须能被 [`crate::hook::relocate_prologue`] 搬移。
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
pub(super) fn install_trace_hook_at(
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
pub(in super::super) fn install_around4_hook(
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
pub(super) fn install_trace_hook_at(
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
pub(in super::super) fn install_around4_hook(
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
