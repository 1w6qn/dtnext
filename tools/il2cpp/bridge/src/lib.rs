#[cfg(all(target_os = "android", not(target_arch = "aarch64")))]
compile_error!(
    "The Android client bridge currently supports only arm64-v8a (aarch64-linux-android)"
);

mod diagnostics;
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
pub mod windows;

pub use host::{Arg, FieldInfo, FieldValue, Host, HostInfo, InvokeResult, MethodInfo, TypeKind};
pub use ops::Bridge;
pub use plugin::{Event, EventFilter, PluginHost};
pub use protocol::{Request, Response};
pub use runtime::RuntimeHost;

pub const DEFAULT_PIPE: &str = r"\\.\pipe\dtnext-il2cpp-bridge";
