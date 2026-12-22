#[cfg(all(target_os = "android", not(target_arch = "aarch64")))]
compile_error!(
    "The Android client bridge currently supports only arm64-v8a (aarch64-linux-android)"
);

mod diagnostics {
    use std::sync::{Mutex, OnceLock};
    use dtnext_log::{Appender, Config, Level};

    static FILE: Mutex<Option<Appender>> = Mutex::new(None);
    static FAILED: OnceLock<()> = OnceLock::new();

    pub(crate) fn log(target: &str, message: &str) {
        let message = dtnext_log::sanitize(message);
        let result = (|| -> std::io::Result<()> {
            let mut state = FILE.lock().unwrap_or_else(|error| error.into_inner());
            if state.is_none() {
                #[cfg(target_os = "android")]
                let directory = crate::android::data_dir().join("logs");
                #[cfg(not(target_os = "android"))]
                let directory = std::env::current_exe()?
                    .parent()
                    .ok_or_else(|| std::io::Error::other("host directory unavailable"))?
                    .join("dtnext-recordings/logs");
                let config = Config {
                    file: Some(directory.join(format!("bridge-{}.log", std::process::id()))),
                    ..Default::default()
                };
                *state = Some(Appender::new(&config, "bridge")?);
            }
            state.as_mut().unwrap().write(
                dtnext_log::level(&message).unwrap_or(Level::Info),
                target,
                &message,
            )
        })();
        if let Err(error) = result {
            if FAILED.set(()).is_ok() {
                dtnext_log::report_error("bridge-log", &error);
            }
        }
        #[cfg(target_os = "android")]
        crate::android::log(&message);
    }
}
#[path = "lua/sources.rs"]
mod lua_sources;
pub mod android;
#[cfg(target_os = "android")]
pub mod android_native;
pub mod dll;
pub mod hook;
pub mod host;
pub mod mcp;
pub mod ops;
pub mod pipe;
pub mod plugin;
pub mod protocol;
pub mod runtime;
pub mod windows {
    //! Backwards-compatible Windows API facade. Runtime logic is shared with Android.
    pub use crate::runtime::*;
    #[cfg(any(windows, target_os = "android"))]
    #[allow(unused_imports)]
    pub(crate) use crate::runtime::{lua, tcp};
}

pub use host::{Arg, FieldInfo, FieldValue, Host, HostInfo, InvokeResult, MethodInfo, TypeKind};
pub use ops::Bridge;
pub use plugin::{Event, EventFilter, PluginHost};
pub use protocol::{Request, Response};
pub use runtime::RuntimeHost;

pub const DEFAULT_PIPE: &str = r"\\.\pipe\dtnext-il2cpp-bridge";
