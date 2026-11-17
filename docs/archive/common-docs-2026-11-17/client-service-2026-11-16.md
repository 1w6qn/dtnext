> 2026-11-17 改写前快照。本文保留原文，仅调整本地 Markdown 链接。当前入口见[重写后文档](../../client-service-2026-11-16.md)；旧章节号、阶段状态与统计仅供追溯。普通路径仍按原文件位置或仓库根目录解读。

---

# PC 客户端接入本机 DoctorateNext

本入口把已安装客户端的游戏业务 API 接到本机服务，复用现有资源更新通道。
local-service 插件使用本地测试身份 1，不读取或转发官方账号的登录令牌；
它不改写原生 HGSDK、支付或资源 CDN 域名。
本次本地登录跳过官方 SDK 认证，向游戏登录接口只提交本地测试凭据，
不读取或改写官方 SDK 缓存。
本地开发会话在进入大厅前走本地协议流程，不向官方 SDK 查询或提交协议确认；
这不表示已接受官方条款，也不会写入或变更原有官方协议同意状态。

## 一键启动

先正常退出 Arknights，再在仓库根目录运行 PowerShell 7：

~~~powershell
pwsh -NoProfile -File ./scripts/start-client-service.ps1
~~~

脚本会构建当前服务与桥源码、校验已安装代理、备份插件配置，再启动独立本机服务。
游戏端口默认 8443，管理端口默认 8444，仅监听 127.0.0.1。
游戏与管理健康检查均成功后才启动客户端，不会为了更新而结束任何现有游戏进程。

默认读取本机现有种子存档：

    D:/develop/DoctorateTs/data/user/databases/1.json

原种子只读；运行中的存档和配置库写到独立目录 run/client-service，
不会复用仓库原来的 run/logs 或 data/*.redb。
内容包从 data/pkg 下带 manifest.json 的最新目录选择，亦可显式指定。
不冻结游戏时钟，不自动进入战斗、购买商品或消耗游戏资源。

使用已经验证好的构建时：

~~~powershell
pwsh -NoProfile -File ./scripts/start-client-service.ps1 -SkipBuild -ServerExe "D:/path/dtnext.exe" -BridgeDll "D:/path/il2cpp_bridge.dll" -BridgeExe "D:/path/il2cpp-bridge.exe"
~~~

自定义可用参数：

| 参数 | 默认值或行为 |
| --- | --- |
| Port / ManagePort | 8443 / 8444，均为 1024–65535 且不可相同 |
| GameDir / InstallStatePath | 从现有桥 loader/install.state.json 读取，二者必须匹配 |
| SeedSave | 上述本机完整种子路径 |
| Package | data/pkg 下最新的有效内容包目录 |
| WorkDir | run/client-service，全部运行状态隔离在此 |
| BuildTargetDir | target/client-service-build，避免覆盖其它任务的构建输出 |
| SkipBuild | 仅使用已有构建，不运行编译 |
| ServerExe / BridgeDll / BridgeExe | 可显式指定已验证的三份产物 |
| StartupTimeoutSeconds | 45 秒，允许 5–180 秒 |

## 配置与运行状态

脚本保留其它插件设置，只启用 local-service 并设置本机端口，
以及启用网络监控元数据、关闭 HTTP 正文采集以便验收。
修改前的 dtnext-plugins.json 保存到 run/client-service/backups，
新桥 DLL 由现有安全更新器备份。
游戏内按 F8 打开“官服／私服切换”，可在空闲大厅或登录界面更换连接并返回资源更新阶段；
修改正在使用的私服端口也会清理旧会话。流程与验证见[切换说明](../../client-server-switching.md)。
本启动脚本仍要求游戏已退出，不支持对运行中的客户端直接改写配置。

主要产物：

- run/client-service/dtnext.client.toml：本次服务配置。
- run/client-service/launch.state.json：服务和游戏 PID、固定构建副本、日志及备份路径。
- run/client-service/logs/server.stdout.log 与 server.stderr.log：服务日志。
- run/client-service/state：独立玩家日志、状态库及管理认证文件。
- run/client-service/bin：按内容哈希命名的构建副本。

种子只用于隔离存档首次初始化，之后沿用该目录中的本地进度；切换存档时请指定新的 WorkDir。

管理控制台为 http://127.0.0.1:8444/console。
管理认证文件不会由脚本打印；不要将其中内容或完整抓包凭证贴到公共日志。

如果端口已被其它服务占用，脚本会停止接入流程，不结束占用进程。
上次由该脚本启动的服务只有在进程路径、启动时间、监听端口与配置完全一致时才复用。
遇到未结束的 HGSDK 延后更新任务会拒绝继续，避免两个更新器互相覆盖。

## 验收边界

脚本状态 game-started-awaiting-client-verification 只表示服务已就绪且客户端已启动，
不代表客户端已完成登录。应继续用结构化桥接口确认：

1. game_state.localService 返回 ready、phase、endpoint、synced 与 error，
   local-service 已启用且没有插件错误，业务目标为本机端口。
2. 客户端实际请求 /account/login、/account/syncData 并得到成功响应。
3. 服务端抓包记录来自真实客户端，随后客户端反序列化本地存档并进入大厅。
4. 资源和原生 HGSDK 请求未被误重定向到游戏端口。

只用 HTTP 探活或直接请求 syncData，不能替代真实客户端进大厅验收。
2026-11-16 已通过真实 PC 2.7.91 客户端验证：本机 /account/login、
/account/syncData、/account/syncStatus、/account/syncPushMessage 均返回 200，
客户端 scene=home，本地存档等级与种子一致。game_state.localService 返回
ready=true、synced=true、localLicense=true，未出现官方 SDK 协议版本弹窗。
结构化证据保存在 run/client-service/verification.json；本轮没有执行战斗或购买。

另修复并覆盖了原生网络配置整份替换导致资源地址丢失、xLua 的可调用 System.Action
没有 Invoke 成员，以及首次启动无监听端口误报占用三种接入问题。

## 恢复原连接

游戏运行时使用面板中的“切换到官服并检查资源”；也可正常退出客户端后，
运行 `scripts/start-client.ps1 -Mode Official` 再启动。不要使用会重新启用本地模式的本脚本。
其它插件设置可以保留，之前的配置备份位于上述 backups 目录。
