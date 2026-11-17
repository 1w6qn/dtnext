# Android 客户端桥与插件兼容层

本实现把现有桥和 Lua 插件接入 Android 游戏进程，目标为 **arm64-v8a、Android API 28+**。
它复用游戏已经初始化的 IL2CPP/xLua；不构造第二个运行时，不使用 Windows/Wine worker。
`windows::WinHost` API 保持兼容，实际宿主代码移到 `runtime::RuntimeHost`。

## 构建

需要现有 Rust 工具链、NDK r27+；从 Dobby 源码构建还需要 Git、CMake 和 Ninja。
`android/build.py` 不下载 SDK、不重打包游戏，输出目录必须尚不存在。

```powershell
. ./scripts/env.ps1
rustup target add aarch64-linux-android

# 准备官方 Dobby 源码，固定本次审核的版本。
git clone https://github.com/jmpews/Dobby.git tmp/android-bridge-build/dobby
git -C tmp/android-bridge-build/dobby checkout 21f07a5ce184cda9346afb8009c07fe7e47390d0

python tools/il2cpp-bridge/android/build.py `
  --ndk C:/Android/ndk/27.3.13750724 `
  --dobby-source tmp/android-bridge-build/dobby `
  --output target/android-client-package
```

也可传 `--dobby-library <已构建的 libdobby.so>`，与 `--dobby-source` 互斥。
预编译库只记录实际摘要/ELF 信息，不推断其源码版本或构建选项。
NDK 路径可以通过 `ANDROID_NDK_HOME` 提供；CMake/Ninja 可用 `--cmake`、`--ninja` 指定。
API 默认为 28；构建设置 16 KiB ELF 对齐，并在报告中记录两份库实际的 PT_LOAD 对齐结果。

输出：

```text
android-client-package/
  jniLibs/arm64-v8a/libil2cpp_bridge.so
  jniLibs/arm64-v8a/libdobby.so
  java/org/doctoratenext/bridge/Bridge.java
  consumer-rules.pro
  bridge.h
  build.json
```

`build.json` 记录 NDK、API、Dobby 来源、文件哈希和 ELF 信息，`deviceVerified` 固定为 false。
构建产物不是可安装 APK，接入应用的加载载体由调用方提供。

## 在应用进程中启动

将 `jniLibs`、Java 源码与保留规则纳入你控制的加载载体，在拥有真实应用 `Context` 时调用：

```java
org.doctoratenext.bridge.Bridge.start(context);        // 默认端口 18791
// 或 Bridge.start(context, 18792);
```

Java 入口依次加载 Dobby、桥库，再传入 `Context.getFilesDir()`。
`JNI_OnLoad` 只报告 JNI 版本；单独加载 `.so` 不会安装 hook 或启动监听。
原生载体可包含 `android/bridge.h`，在加载两份库后调用：

```c
int result = il2cpp_bridge_android_start(application_files_directory, 18791, NULL);
```

返回 0 只表示启动请求被接受。后台线程最多等待 120 秒，绑定已有的 `libil2cpp.so` 和 domain，
再启动共享插件与鉴权监听；不主动加载游戏原生库或调用 `il2cpp_init`。
状态经 logcat 的 `DTNextBridge` 标签报告；连接成功后 `info.android.phase` 应为 `serving`。
同目录、端口和令牌的重复启动幂等；不同参数需要退出进程后重新启动。

应用私有 `files/dtnext/` 下保存：

- `bridge-token`：首次启动生成的随机 256 位令牌，0600；再次启动复用。
- `dtnext-plugins.json`：与桌面共用的配置结构。
- `plugins/*.so`：与桌面插件相同的版本化 C ABI；只加载此私有目录的普通文件。
- `dtnext-captures/`、`dtnext-recordings/`：显式导出的网络观察和战斗记录。

令牌写入完成后才原子发布，写盘失败不留下半个有效凭据。C 载体也可显式提供
32–256 个 ASCII 字母、数字、`-` 或 `_` 组成的令牌；与已有凭据不一致时拒绝启动。
令牌不进入 RPC 状态和日志；加载载体应通过自己的受控调试通道提供给桌面工具。

## CLI 与 MCP

先由应用加载载体启动桥，再给对应设备配置端口转发。以下命令中的令牌文件由你的加载载体导出，
不要把实际令牌写进命令历史、版本库或公开日志。

```powershell
adb -s <设备序列号> forward tcp:18791 tcp:18791
$env:DTNEXT_BRIDGE_TOKEN = (Get-Content -Raw <本机私有令牌文件>).Trim()

target/debug/il2cpp-bridge.exe --pipe tcp://127.0.0.1:18791 info
target/debug/il2cpp-bridge.exe --pipe tcp://127.0.0.1:18791 lua-status
target/debug/il2cpp-bridge.exe --pipe tcp://127.0.0.1:18791 plugins
target/debug/il2cpp-bridge.exe --pipe tcp://127.0.0.1:18791 mcp
```

JSON 请求/响应及 MCP 工具保持现有格式。TCP 客户端自动注入令牌，服务端在 dispatch 前校验并去掉
`auth`；Windows 命名管道保持原样。TCP 只接受数字回环地址，有总连接/读写超时和帧大小限制；
无效、断连、超长和慢连接不会结束监听。

## 插件和输入

同一组 Lua 插件在游戏自己的 Lua 主线程中加载，保留 GCHandle、队列限制、LuaEnv 重载和回调释放逻辑。
桥自建线程退出时通过 RAII 清理自己的 IL2CPP 注册，已注册的游戏线程只借用、不分离。
Android 通过 `libxlua.so` 的 Lua 5.3 C API 执行源码，缺少模块/API 时明确报错并等待，不猜测地址。
`DTNEXT_PLATFORM` 与 `dtnext.capabilities()` 提供平台和能力；RPC `info.capabilities` 提供同样信息。

触屏模式有常驻 DT 浮动入口。点击打开面板，拖动入口或标题栏移动；手势按 `fingerId` 跟踪，
取消、失焦、触点丢失和旋转会取消旧手势，多指重排不会接管旧拖动。
布局按屏幕安全区限制，继续使用自有 ScreenSpaceOverlay，不替换游戏逐帧 Update。

ARM64 hook 由预加载的 Dobby 负责原始指令重定位。生成的观察桩保存 x0–x8、q0–q7、LR、NZCV 和
原始栈参数。卸载采用永久 gateway 的逻辑切换，已发布代码、原始跳板和动态插件模块保留到进程结束；
不要热卸载桥/Dobby `.so`。插件停止时仍会逆序、幂等地通知动态插件 shutdown。

当前差异均明确报告，不冒充桌面覆盖：

| 功能 | Android 状态 |
| --- | --- |
| 字段读写、托管方法调用、对象/字符串创建 | 共享 Host；使用运行时类型和字符串 API，实例字段写入经过运行时 |
| Lua 插件、配置、事件、结构化自动化、触屏浮窗 | 已接入共同执行路径，具体客户端类/方法仍需设备验证 |
| Lua 层 HTTP 监控 | 复用现有插件 |
| Windows 原生 TCP/HGSDK Qt 采集 | `supported:false`，不会输出假采集结果 |
| Windows 快捷键录制、MAA 在线下载 | 不支持；本地作业 JSON 导入继续走共用逻辑 |
| 固定字符串 `hook_method` / `unhook_method` | 明确不支持；不复用 Windows 的全局字符串替换槽 |
| trace 参数 | 支持现有四标量/引用回调；拒绝按值结构体与浮点参数的错误 ABI 解码 |
| `lua_eval now:true` | 拒绝；Android 游戏内只允许主线程队列执行 |
| armeabi-v7a / x86 Android | 编译时明确拒绝，本轮仅 ARM64 |

## 验证与未完成验收

本轮验证覆盖 NDK r27d / API 28 的 ARM64 release 构建与严格链接、Android Rust 全目标交叉检查、
Windows 协议/插件/MCP 回归和真实独立 IL2CPP/xLua 宿主。两份原生库均检查了真实导出与 16 KiB PT_LOAD 对齐。
Rust 完整测试集 197 项通过，构建器 fixture 11 项通过，ARM64 指令执行验证 3 项通过。
触屏测试在真实 xLua 解释器中使用模拟 Unity 对象；不是 Android 设备输入证据。
`android/tests/arm64_stubs.py` 通过 Unicorn 执行仓库实际 Rust encoder 产出的 ARM64 指令，
检查寄存器/栈恢复、原函数尾调和 gateway 发布；不是 Dobby 在真实游戏上的安装证据。

```powershell
. ./scripts/env.ps1
cargo check -p il2cpp-bridge --all-targets --target aarch64-linux-android
cargo test -p il2cpp-bridge
python tools/il2cpp-bridge/android/build_test.py
# 可选开发依赖：unicorn==2.1.4
python tools/il2cpp-bridge/android/tests/arm64_stubs.py
```

Android 真机/模拟器上的 `.so` 加载、客户端实际导出、Lua 主线程帧泵、浮窗可见/触摸、进战斗及场景重建
尚需逐项验收。不能由编译、API ping 或模拟输入推出插件已经在真实 Android 客户端工作。
