//! DLL 入口：被注入游戏进程后启动管道服务线程。
//!
//! `DllMain(PROCESS_ATTACH)` 里不能做重活（还在 loader lock 里），所以只
//! `CreateThread` 一个线程去解析 `GameAssembly.dll`、建桥、循环服务请求。
//! 如果注入方式不方便直接 LoadLibrary（例如代理 DLL 转发），也可以在被转发的
//! 导出里调用 [`start_bridge`] 手动启动（幂等）。
//!
//! 诊断日志：游戏目录 dtnext-recordings/logs/bridge-<pid>.log。

#[cfg(windows)]
use anyhow::Result;

#[cfg(windows)]
mod imp {
    use super::*;
    use crate::host::Host;
    use crate::ops::Bridge;
    use crate::pipe;
    use crate::windows::WinHost;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    type Ptr = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateThread(
            attributes: *mut c_void,
            stack_size: usize,
            start: unsafe extern "system" fn(*mut c_void) -> u32,
            parameter: *mut c_void,
            flags: u32,
            thread_id: *mut u32,
        ) -> *mut c_void;
        fn GetEnvironmentVariableW(name: *const u16, buffer: *mut u16, size: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const PROCESS_ATTACH: u32 = 1;

    static STARTED: OnceLock<()> = OnceLock::new();

    pub fn log(message: &str) {
        crate::diagnostics::log("bridge", message);
    }

    /// 启动管道服务线程（幂等；重复调用只启动一次）。
    pub fn start_bridge() {
        if STARTED.set(()).is_err() {
            return;
        }
        unsafe {
            let thread = CreateThread(
                std::ptr::null_mut(),
                0,
                thread_main,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
            );
            if !thread.is_null() { CloseHandle(thread); }
        }
    }

    unsafe extern "system" fn thread_main(_: *mut c_void) -> u32 {
        log("bridge: start requested");
        match run() {
            Ok(()) => log("bridge: pipe server exited"),
            Err(err) => log(&format!("bridge: 启动失败：{err:#}")),
        }
        0
    }

    fn run() -> Result<()> {
        // 先 attach：unity-log 插件优先 hook `Application.CallLogCallback`，需要
        // GameAssembly 已加载且 IL2CPP 已初始化；装不上时插件自己会回退到 tail 文件。
        let host = WinHost::attach()?;
        let plugins = crate::plugin::start_default();
        log(&format!(
            "bridge: attached GameAssembly @ {:#x}, {} APIs, {} plugins",
            host.info().game_assembly_base,
            host.info().api_count,
            plugins.plugin_list().len()
        ));
        let bridge = Bridge::new(host);
        // 允许宿主进程在加载 DLL 前用 `DTNEXT_IL2CPP_PIPE` 指定管道名；没设置就用默认名。
        // 测试/多实例场景必须用不同名字，否则 `PIPE_UNLIMITED_INSTANCES` 会让两个
        // 服务端实例抢同一个客户端连接。
        let configured = env_or_empty("DTNEXT_IL2CPP_PIPE");
        let pipe_name = if configured.is_empty() {
            crate::DEFAULT_PIPE.to_string()
        } else {
            configured
        };
        log(&format!("bridge: serving on {pipe_name}"));
        pipe::serve(bridge, &pipe_name, u64::MAX)
    }

    #[no_mangle]
    pub extern "system" fn DllMain(_instance: Ptr, reason: u32, _reserved: Ptr) -> i32 {
        if reason == PROCESS_ATTACH {
            start_bridge();
        }
        1
    }

    /// 供代理 DLL 等外部载体手动启动（幂等）。
    #[no_mangle]
    pub extern "C" fn il2cpp_bridge_start() {
        start_bridge();
    }

    /// 读环境变量（宿主进程可以用它在 `LoadLibrary` 前指定管道名）。
    fn env_or_empty(name: &str) -> String {
        let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut buffer = vec![0u16; 1024];
        let len = unsafe { GetEnvironmentVariableW(wide.as_ptr(), buffer.as_mut_ptr(), 1024) };
        if len == 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buffer[..len as usize])
        }
    }
}

#[cfg(windows)]
pub use imp::{il2cpp_bridge_start, start_bridge};

/// 进程内启动桥（非 Windows 平台是空操作）。
pub fn start() {
    #[cfg(windows)]
    imp::start_bridge();
    #[cfg(not(windows))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {});
    }
}
