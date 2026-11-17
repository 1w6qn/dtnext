# HGSDK 原生 Qt HTTP 抓包

## 使用

在新版桥 DLL 中，打开插件管理 → 网络监控与抓包 → 网络设置，启用
「采集 HGSDK／Qt HTTP」。该选项默认开启，但整个网络插件仍默认关闭。
启用网络插件后开始观察后续请求，不补录启用前发生的登录或请求。
列表的 HGSDK 前缀和详情的 transport=hgsdk-qt 可区分来源。

SDK 模块尚未载入时显示等待，后台每两秒重试；不强制加载 SDK。
不兼容的 Qt 版本、缺失导出和 hook 冲突显示错误，不冒充等待或安装成功。
关闭 SDK 开关只结束 SDK 采集；关闭整个网络插件则结束所有适配器。
SDK 关闭时其未完成记录标记 stopped，清空后不会重新出现旧的排队事件。

默认仅记录 URL、方法、脱敏头、状态码及观测时间。需要正文时，另外开启
「采集 HTTP 正文」，与其他 HTTP 适配器共用 1–64 KiB 单侧限额，默认 16 KiB。
超限正文整段省略；JSON/form 按结构脱敏，未知或不能安全解析的正文不保存。
认证头、Cookie、token、cred、authCode、smsCode、verificationCode、captcha 等凭证
沿用统一脱敏处理，界面、MCP 与导出共用同一份记录。

## CLI 和 MCP

CLI 沿用现有入口：

~~~powershell
& ./target/debug/il2cpp-bridge.exe network start
& ./target/debug/il2cpp-bridge.exe network status
& ./target/debug/il2cpp-bridge.exe network list --filter hgsdk-qt --limit 30
& ./target/debug/il2cpp-bridge.exe network detail 1
& ./target/debug/il2cpp-bridge.exe network export --format har
& ./target/debug/il2cpp-bridge.exe network export --format json
~~~

start 是主线程排队操作，须随后读取 status 确认启用。状态的 hgsdkCapture 包含
enabled、installed、waitingForModules、qtVersion、error、observed、dropped、invalid、
pending、queued。export 同样异步，通过 status.export 查看输出路径和错误。

MCP 无须另接截图接口，直接调用以下工具：

| 工具 | 参数示例 |
| --- | --- |
| plugin_set_option | {"id":"network-monitor","key":"captureHgsdk","value":true} |
| plugin_set_enabled | {"id":"network-monitor","enabled":true} |
| network_monitor | {"action":"status"} |
| network_monitor | {"action":"list","payload":{"filter":"hgsdk-qt","limit":30}} |
| network_monitor | {"action":"detail","payload":{"seq":1}} |
| network_monitor | {"action":"export","payload":{"format":"har"}} |

## 采集边界

当前 PC 客户端 hgsdk.dll 1.30.0.2 的 PE 导入实际使用 Qt5Network，绕过
BestHTTP 和 UnityWebRequest。本适配器在进程内观察 QNetworkAccessManager::createRequest
与 QNetworkReply::finished，以同一 reply 指针关联请求和响应，继续执行原方法。
通过命名导出解析 Qt 5.15 MSVC x64 ABI，不使用旧版本 RVA，也不改代理、证书或 TLS。

- 目前验证的是随客户端分发的 Qt 5.15.8。其他 Qt 主/次版本拒绝安装。
- 来源标签表明经过 SDK 使用的同一 Qt 网络模块；共享模块的其他调用者也可能被观察，
  不代表已通过调用栈把每条请求独占归因给 HGSDK。
- 不跨进程采集独立 WebEngine 或启动器，也不提供 DNS、握手、TCP 分段或网卡 PCAP。
- 请求正文仅支持 QBuffer，按当前读取位置复制，不移动设备位置；流式上传不读取，
  标记长度未知/正文不可用。未知 Qt operation 显示 CUSTOM，不猜测具体自定义动词。
- 响应使用 peek，不消费游戏响应。finished 前已被调用方读取的数据无法恢复，故正文是
  「完成时未读缓冲区」，可能只是部分内容或为空，并不保证完整 HTTP 响应。
- JSON 详情携带 response.bodyScope=qt-unread-buffer、bodyBytesKnown=false；HAR 的
  _dtnext.responseBodyScope 保留同一边界，未知总长度写为 -1。
- 回调只做有界原生快照，不在 SDK 工作线程调用 Lua。事件队列上限为 512 条/4 MiB，
  未完成身份上限为 256，60 秒清理；超量及无效观测在状态计数中可见。

## 验证证据

tests/hgsdk_qt_runtime.rs 在独立进程加载客户端实际的 Qt5Core/Qt5Network，
只连接本机回环 HTTP 服务，覆盖正文与元数据采集、停止、重新开启、清空后丢弃旧事件。
每个请求完成后，调用方仍能完整读取原响应；测试同时核对凭证不进入记录。
另有 Rust 仓库的来源/脱敏/HAR 边界测试，以及 Lua 配置、模块等待与清理重试 fixture。

这证明实际 Qt 网络路径和桥采集链路可工作，不等同于已抓到真实 HGSDK 登录或支付流量。
测试没有登录、付款、进入战斗或消耗游戏资源。

本轮使用的本地二进制 SHA256：

- hgsdk.dll: 6049cca211192a7c799f127a9cb84cedc502cbb7980d0da941d3d5288a40ca92
- Qt5Core.dll: 8966411e8882de9b99368877062db4b2b09c77537f19207cec1152160285034f
- Qt5Network.dll: a945c01410c751fdd44307cba7d03c9e4ebf1b93ac230867472790e2e4f33da7

新原生入口需要更新桥 DLL 并正常重启游戏；仅热载 Lua 无法给旧 DLL 增加这些能力。
