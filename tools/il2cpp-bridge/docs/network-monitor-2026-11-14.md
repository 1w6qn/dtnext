# 客户端网络监控与 HTTP 抓包

本文记录最初的 HTTP 版本。后续已加入 SocketNetwork 应用层 TCP 抓包，
新开关、JSON schema 2、原生快照和覆盖范围见 [TCP 抓包支持](tcp-capture-2026-11-14.md)。
HGSDK 使用的原生 Qt HTTP 另见 [HGSDK 抓包支持](hgsdk-capture-2026-11-15.md)。

## 使用

按 F8 打开插件管理，选择「网络监控与抓包」并启用。默认关闭此插件；启用后仅记录
HTTP 元数据，游戏请求不改写、不重放，不修改代理、证书或 TLS 校验。

记录页显示最近五条请求、状态、耗时及请求/等待/失败/淘汰计数。点击请求查看详情。
「网络设置」切换到正文开关、保留数量和单侧正文上限；配置即时保存。
清空只删除进程内的观测记录，不影响游戏和已导出的文件。

HAR / JSON 导出在后台写入游戏 exe 同目录的 dtnext-captures；进度、成功路径和错误显示在记录页。
DTNEXT_NETWORK_DIR 可覆盖输出目录。文件名由程序生成，界面隐藏后不轮询列表或更新文本。

默认保留 200 条，允许 20–500 条；正文默认不采集，启用后单侧限额为 1–64 KiB，默认 16 KiB。
超限正文整段省略，保留观测到的字节数与标识。无法获得长度的流或 Unity 上传标为未知。
JSON / form 正文按结构脱敏；未知格式不保存正文。认证头、Cookie、签名、URL 查询参数、
Location / Referer 等 URL 型头中的凭证在入库前脱敏，界面、详情与导出共用这份数据。
导出不能恢复被省略或脱敏的内容。

### 完整 HTTP 正文与自选保存位置

「网络设置」的「完整 HTTP 正文」默认关闭。主动开启后，对 BestHTTP、UnityWebRequest 和进程内 HGSDK/Qt 已能读到的 HTTP 正文，单侧上限提高至 **4 MiB**；普通模式仍默认 16 KiB。正文仍仅保存已识别且脱敏的 JSON/form，不保存未知格式、未提供的流式正文或凭证原文。超限仍整段省略；HTTP/TCP 正文合计最多保留 32 MiB，达到时淘汰最早的记录。Qt 只观察完成时仍可读取的缓冲区；这不是线速 PCAP，也不会重组 TCP 连接。TCP 二进制前缀的单独开关和上限不变。

将本机绝对目录复制到剪贴板，在记录列表点「粘贴导出目录」，随后点 HAR 或 JSON；「默认目录」恢复原行为。CLI 可用 `--directory` 指定目录，或用 `--output` 指定完整文件名（二选一，扩展名须与格式一致）。导出异步，已存在的文件不会被覆盖。界面和 CLI 详情使用受限预览；导出包含本次实际保留的全部正文。导出物仍可能包含玩家数据，请谨慎分享。

## CLI 与管道

在仓库根目录的 PowerShell：

~~~powershell
& ./target/debug/il2cpp-bridge.exe network start
& ./target/debug/il2cpp-bridge.exe network status
& ./target/debug/il2cpp-bridge.exe network list --limit 30 --filter battle
& ./target/debug/il2cpp-bridge.exe network detail 1
& ./target/debug/il2cpp-bridge.exe network export --format har --directory "D:\调试\抓包"
& ./target/debug/il2cpp-bridge.exe network export --format json --output "D:\调试\syncData.json"
& ./target/debug/il2cpp-bridge.exe network stop
& ./target/debug/il2cpp-bridge.exe network clear
~~~

start / stop 返回 queued，表示主线程生命周期操作已排队；随后查看 status 确认 enabled。
安装错误可在插件页与 Lua 事件查看。export 也是异步操作，通过 status.export 的 busy/path/error 查询结果。

管道：op=network，name=status/list/detail/clear/export/start/stop；
args[0] 携带操作参数。list 的 since 按 updatedSeq 过滤，使已存在请求的完成更新仍能被增量读取；
detail 使用稳定的原始 seq。lastSeq 单调递增，clear 不复用序号。

Lua 插件使用 dtnext.network(action,jsonString)。请求与完成以同一 HTTPRequest 对象关联，
不是按 URL 或对象哈希匹配；重复完成不计数，容量淘汰与对象重用不会误删新请求关联。
停止时结束 pending，观察满 60 秒仍未完成的记录标为 timeout。

## 覆盖范围与时间

- BestHTTP：HTTPManager.SendRequest(HTTPRequest) 入口记录请求，
  HTTPRequest.CallCallback() 过滤 Finished / Error / Aborted / 超时等终态并关联响应。
  使用独立钩子，不占用战斗采集的 Networker._PostWithProperNetworkUtil。
- UnityWebRequest：只挂 SendWebRequest，避免 Send 同地址重复安装。通过 250 ms 轮询观察完成，
  timing=observed-poll；句柄可能在观察前被游戏释放，此时 error=response_unavailable，
  不将缺失数据伪装成成功响应或空正文。公开 API 无法枚举全部发出头。
- BestHTTP 的时间来自原生入口 UTC 毫秒；对象字段在随后 Lua 主线程读取，是延迟观察值。
  句柄保活不等于字段快照。流式/表单上传中 RawData 为空时无法获得完整上传正文。
- 这是客户端 HTTP 应用层观测，不是网卡 TCP/UDP PCAP。没有采集 DNS、握手、逐包 TCP、
  HTTP 协议版本或分阶段 DNS/TLS 耗时；HAR 的未知 httpVersion 留空。
  HAR 总耗时按观测填入 wait，不能用于网络层精确性能分析。

## 验证与部署

完整回归 81 项通过，包括真实 IL2CPP / xLua 独立宿主 35 项。另验证：

- 开关、正文限额、同 URL 独立对象关联、对象复用、容量淘汰、终态去重、失效响应与卸载清理。
- 真实 BestHTTP 托管对象经原生完成钩子到 Lua 再入 Rust 仓库，GC 后仍可完成关联。
  独立宿主不发送 HTTP：请求观察由测试注入，void 完成方法使用测试专用的无原方法钩子。
- CLI 同一路径的主线程排队启停、单条详情、HAR 与 JSON 后台导出，文件实际读取并解析，
  核对无测试凭证。未以夹具通过宣称已经捕获真实游戏流量。
- 网络页控件预建、隐藏不轮询、重复刷新无新增控件、无变化不写 Text。
- Rust 仓库有界、timeout/stopped、URL/头/JSON/form 脱敏、UTF-8、超限、异步导出失败可见。

当前游戏进程仍加载旧桥 DLL，本轮不为安装而结束游戏或退出战斗。
新原生 API 不能靠仅热载 Lua 加进旧 DLL；退出游戏后运行：

~~~powershell
& ./tools/il2cpp-bridge/loader/update-bridge.ps1
~~~

再启动客户端即可使用新入口。当前会话未进行新网络页截图验收或真实游戏流量抓取；
上述边界需在新 DLL 启动后继续验证。

cargo build 与 cargo fmt --check 已通过。最终桥 DLL 的 SHA256：

    aa11209b26493b09b379ff51a7088e4fc04078fa2de589d7a5250abfed63aca0
