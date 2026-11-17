# 卫戍协议等 SocketNetwork TCP 消息抓包

## 使用

按 F8，打开「网络监控与抓包」并启用插件。「采集 TCP 消息」默认打开；
「采集 TCP 原始正文（不脱敏）」默认关闭。不开正文仍记录收发方向、
UTC 毫秒时间、来源、消息 ID、连接标识、配置目标与有效 payload 字节数。

TCP 正文与 HTTP 正文是两个独立开关。TCP 二进制不经过 JSON／form 脱敏；
只有明确打开 TCP 正文才会复制并保存 HEX 前缀。正文／TCP 前缀上限默认
16 KiB，可设 1–64 KiB；超限 TCP 消息保留前缀、完整观测长度与截断标记。
调低上限或关闭正文时，尚未入库的快照也按新策略截短／移除正文。

记录页复用原有列表和详情控件，显示 TCP 的方向、应用层来源、mainID:subID、
连接、端点和 HEX。发送、接收累计字节是观测到的应用层 payload 字节数，
不含协议头、TCP/IP 头与重传。缺失的关联或端点明确显示未知。

「导出 JSON（含 TCP）」导出 HTTP 与 TCP 两类记录，schemaVersion=2。
「导出 HAR（仅 HTTP）」只包含 HTTP，log._dtnext.omittedTcpEntries
记录排除的 TCP 条目数，不把 TCP 伪装成 HTTP 请求。
两种文件仍在后台写入 dtnext-captures；CLI 的 network
status/list/detail/clear/export 操作共用同一仓库，filter 可匹配方向、
消息 ID、来源、连接和端点。

## 原生覆盖

当前客户端 2.7.91 的 metadata／反汇编确认，卫戍相关的
AutoChessBattleServer、AutoChessTeamServer、AutoChessService 使用通用
SocketNetwork 服务栈。本实现接入两种 serializer，覆盖使用相同栈的其他功能：

| 类型 | 发送观察点 | 接收观察点 |
| --- | --- | --- |
| Torappu.SocketNetwork.ServerBase.ServerNetMsgSerializer | Serialize(ByteArray, NetMsg) | TryDeserialize(ByteArray, ref int leftSize) |
| Torappu.LongServiceKit.Server.LongServiceNetMsgSerializer | Serialize(ByteArray, NetMsg) | TryDeserialize(ByteArray, ref int leftSize) |

不同时挂两个 SendMsg 入队重载，避免重复记录，也避免把未通过 epoch 校验的入队尝试
当作已发送。Serialize 入口表示消息已进入序列化阶段，不证明底层写入成功或服务器已收到。
TryDeserialize 入口只在已有完整帧时记录；这同样不是处理成功的确认。
所有原函数照常执行，不修改、拦截或重放消息。

解析合同：

- Server：u32 payloadLength + u32 mainID + payload，头长 8 字节。
- LongService：u32 totalLength + u32 mainID + u64 subID + payload，
  头长 16 字节，totalLength 包含头。
- 按 ByteArray.m_inc 选择大小端，不假定网络流为小端。
- 发送 payload 取 NetMsg.data 的 buffer[0..size)。
- 接收从 ByteArray.position 起，联合检查 leftSize、size、数组长度与完整帧长；
  不完整帧不记录，后续补齐后由原生解析循环再次进入。
- 主／子消息 ID 保持整数精度，详情以字符串 mainID:subID 表示。

通过 Connection._TryFillSendData 与 _TryParseReceivedData 建立
serializer → connection 关联，以对象身份和 m_sendEpoch 区分代次。
TCPConnection／ThreadedTCPConnection.OnStart 读取配置的 IP 地址和端口，
同时支持 IPv4、IPv6 与 scope。这个地址是配置目标，不是连接成功证明；
本地端点没有可靠入口，因此不伪造。关联钩子不可用时保留 serializer 身份、
显示未知端点与诊断原因。

这是客户端应用层消息观测，不是覆盖整个进程任意 TCP 库的网卡抓包：
不提供 SYN/ACK、TCP 序列号、重传、分片、DNS 或 TLS 握手，不生成合成 PCAP。
绕过这两类 serializer 的其他 TCP 实现不在当前自动覆盖范围。
当前实现保存 payload 和消息 ID，不自动推测 protobuf 字段或活动业务语义。

## 生命周期和开销

对象字段、值类型子字段、方法参数类型及引用参数合同在安装时动态验证，
不将本次 RVA 或对象字段偏移写死成运行入口。原生 hook 保留完整原调用链。
已被其他 hook 占用的入口拒绝接管，卸载只摘自己的回调，失败时保留记录供重试。

收发入口立即拷贝有效 payload 前缀，延迟队列不保存 NetMsg、ByteArray
或 byte[] 托管指针，避免对象池回收／复用后读到下一条消息。
回调不进入 Lua、不读写磁盘，不等待队列锁；队列最多 256 条且正文合计最多
4 MiB，拥塞时计数丢弃。消费每轮最多 64 条／256 KiB，再进入已有有界仓库。
关闭时停止接收新观察，清理钩子并处理队尾；Lua 卸载也有原生停采兜底。

HTTP 和 TCP 安装独立，某一路失败仍保留另一路，并显示部分覆盖原因。
TCP 原生诊断提供 observed、dropped、invalid、pending 和 warnings。
插件总开关默认关闭，空闲不会主动建立连接、登录或发送测试流量。

## 验证与部署

验证分三层：

1. Rust 单测覆盖大小端、完整／不完整／非法帧、单次只取一帧、
   队列内存／数量上限、锁竞争丢弃及快照独立性。
2. 仓库与 Lua／界面夹具覆盖 TCP 正文独立授权、二进制 HEX、截断、
   HTTP/TCP 隔离、过滤、导出、启停／降级／清理重试与控件复用。
3. 独立 IL2CPP/xLua 宿主创建自有 serializer、NetMsg、ByteArray，
   执行真实 Serialize／TryDeserialize 原方法，核对头、ID、有效字节与回收后快照。
   这些测试不启动真实游戏会话、不建立 TCP 连接。

本次完整回归 98 项通过、0 失败、0 忽略，其中既有独立运行时 40 项
（48.79 秒），新增真实 TCP 运行时 4 项（2.06 秒）。
新增测试还验证 100 条待处理消息清空后不复现、清空后仍可抓新包、
待处理正文撤销授权／调低限额、停止后原方法继续执行，以及外部 hook 所有权保留。
格式检查和构建通过；仍有已有的 Cargo bin/lib PDB 同名警告。

真实卫戍会话的收发验收需要加载新版 DLL 后进行；本次没有自动登录、
加入匹配或修改正在进行的游戏。运行中的旧 DLL 不做热替换。

~~~powershell
cargo test -p il2cpp-bridge -- --test-threads=1
cargo fmt -p il2cpp-bridge -- --check
cargo build -p il2cpp-bridge

# 正常退出游戏后更新，再启动客户端
& 'D:/develop/DoctorateNext/tools/il2cpp-bridge/loader/update-bridge.ps1'
~~~

本次 target/debug/il2cpp_bridge.dll SHA256：

~~~text
7ab53f778f4727c673d64ecf6cf8361110748ff66336baeca815050a407760a8
~~~

本次检查时运行中的客户端仍安装旧 DLL（SHA256
aa11209b26493b09b379ff51a7088e4fc04078fa2de589d7a5250abfed63aca0），
没有为了替换 DLL 终止进程。更新脚本会拒绝仍在运行的游戏。
