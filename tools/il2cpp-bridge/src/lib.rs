//! 进程内 IL2CPP 运行时桥。
//!
//! 目标：把 `tools/il2cpp-metadata` 离线算出来的类型/字段/方法信息接到真实游戏进程里，
//! 做到「读写游戏数据字段、调用托管方法」。实现分两层：
//!
//! * **核心（本 crate 的 `host` / `ops` / `protocol`）**：与平台无关的 JSON-RPC 语义。
//!   `Host` trait 抽象出「查找类 / 枚举字段 / 读字段 / 写字段 / 找方法 / 调用方法」，
//!   单元测试用内存里的假 IL2CPP（`tests/bridge_ops.rs`）验证全部操作。
//! * **Windows 运行时（`windows`）**：`GameAssembly.dll` 里导出了 241 个 `il2cpp_*`
//!   C API，注入后按名字 `GetProcAddress` 直接调用，不需要复刻 `Il2CppClass` 布局。
//!   传输用命名管道 `\\.\pipe\dtnext-il2cpp-bridge`（一行一个 JSON 请求/响应）。
//! * **注入载体（`dll`）**：本 crate 同时编译成 `cdylib`。DLL 被加载后启动线程，
//!   等待客户端的 `Ping`，然后按请求操作游戏对象。
//! * **Android ARM64**：共享 [`runtime::RuntimeHost`] 绑定已加载的 `libil2cpp.so`，
//!   [`android`] 提供显式 Java/C 启动入口，复用 xLua 插件；RPC 使用带令牌的回环 TCP。
//!   Windows 的 [`windows`] 模块保留为兼容入口。
//!
//! 边界：不内置注入方式。官方客户端有 ACE，注入路线按之前验证过的
//! d3dcompiler_47 代理 DLL 转发（或其它能让 ACE 接受的方式）单独做；本 crate 只负责
//! 「一旦代码进入进程，怎么安全地读写和调用」。
//!
//! # 客户端用法
//!
//! ```text
//! il2cpp-bridge ping
//! il2cpp-bridge find-class --namespace Torappu --name PlayerData
//! il2cpp-bridge fields --class 0x...
//! il2cpp-bridge read-field --class 0x... --field m_data --object 0x...
//! ```

#[cfg(all(target_os = "android", not(target_arch = "aarch64")))]
compile_error!(
    "The Android client bridge currently supports only arm64-v8a (aarch64-linux-android)"
);

mod diagnostics;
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

/// 命名管道的默认名字（DLL 服务端与 CLI 客户端共用）。
pub const DEFAULT_PIPE: &str = r"\\.\pipe\dtnext-il2cpp-bridge";
