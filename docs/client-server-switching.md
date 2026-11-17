# PC 客户端官服／私服切换

适用于已安装当前 il2cpp-bridge 的 PC 客户端。

## 游戏内切换

1. 在大厅或登录界面按 **F8**（或自定义面板快捷键）打开插件面板。
2. 选择 **官服／私服切换**，确认“本机私服端口”（默认 8443）。
3. 点击 **切换到官服并检查资源** 或 **切换到私服并检查资源**。
4. 同一游戏进程返回 `hot_update` 资源更新阶段；更新完成后按原界面继续登录。

顶部模式按钮与上述按钮走相同流程；设置即时保存，正常启动游戏也会沿用所选模式。
私服必须事先运行，面板不代为启动服务。游戏内切换不要求退出客户端，
但战斗中、其它业务场景、原生切场中、网络请求处理中和前一次切换尚未进入资源更新时会拒绝，
不会先写入被拒绝的目标模式。官服模式下只修改备用私服端口无需结束官服会话；
私服会话中修改端口会走完整重置与资源更新流程。“恢复默认配置”也受相同检查。

原生切场本身不清认证。切换入口先调用 `_ResetBeforeLoginStart()` 清理 UI/Lua 请求上下文、
登录作用域和战斗进出状态，再通过 `Networker.InitLoginInfo(default LoginInfo)` 清空 uid/secret，
将空闲网络对象的请求序号、成功序号、失败标志和服务计数恢复为构造初值，
撤销自身的最高优先级路由与登录 hook，最后调用 `GameFlowController.StartScene("hot_update")`。
到达资源更新场景后才应用新连接。不会调用官方 SDK `PublicLogout()` 或清理官方缓存。

玩家数据对象与 Lua 监听桥保持绑定；新账号的原生 `syncData` 完整替换模型后才记为切换完成，
不直接 Reset 玩家单例。资源、SDK 和 CDN 地址沿用原生网络配置。
路由归属不符或有未受管的最高优先级覆盖时拒绝切换；hook 撤销失败不会报告成功。
若已保存目标后原生重置／切场失败，连接保持停用并显示错误；目标配置已保存，重启可重试。
现有 `plugin_list` 结构化快照中的 `serverSwitch` 可查看阶段、资源更新经过标志、
登录／序号清理与玩家模型替换结果。

## 游戏外启动入口

`scripts/start-client.ps1` 继续保留；该脚本要求正常退出 Arknights 后运行，
发现游戏运行会拒绝修改配置，不结束游戏或现有服务。

```powershell
# 切回官服并启动客户端，不需要种子存档、内容包或 Rust 工具链
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Official

# 切到本机 DoctorateNext，完成服务就绪检查后启动客户端
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private

# 只保存模式，随后从原游戏入口启动；此命令不启动私服服务
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -Port 8443 -ConfigureOnly
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Official -ConfigureOnly
```

省略 `Mode` 时默认为 `Private`。游戏目录默认取桥的 `loader/install.state.json`；
自定义 `-GameDir` 时同时传入对应的 `-InstallStatePath`。
`-WorkDir` 默认为 `run/client-service`，保存配置备份和本次离线切换的 `switch.state.json`。

官服模式将 `dtnext-plugins.json` 中的 `local-service.enabled` 设为 `false`，
保留本机端口、其它插件、快捷键及未知配置项；原生登录和网络路由在新进程中正常初始化。
配置不存在或已是官服模式时，不重写配置。此模式不构建、不启动或停止私服服务，
不修改官方 SDK 缓存、登录令牌或协议同意状态。

私服模式复用 [原接入流程](client-service-2026-11-16.md)，保留 `-Port`、`-ManagePort`、
`-SeedSave`、`-Package`、`-BuildTargetDir`、`-ServerExe`、`-BridgeDll`、`-BridgeExe`、
`-SkipBuild` 和 `-StartupTimeoutSeconds` 参数。私服仍使用本地测试身份与独立存档，
不导入官服登录态。`-ConfigureOnly` 只写启用状态和本机端口，不代表服务已就绪。
只用于构建和启动私服的参数不能与官服模式或 `-ConfigureOnly` 混用。

模式持久化在游戏目录的插件配置中。正常游戏启动沿用该模式；
显式运行原 `start-client-service.ps1` 会重新启用私服模式。
游戏运行时使用上述面板入口；游戏外脚本的退出检查保持不变。

写入前验证 JSON 结构、桥代理与原始转发 DLL 的安装哈希，并按原文件完整哈希备份到
`<WorkDir>/backups/dtnext-plugins.<sha256>.json`。发现未完成的 HGSDK 更新、
外部插件配置环境变量或并发配置修改时拒绝切换。启动失败仅回滚本次写入，
前提是游戏未运行且配置仍与本次写入一致。官服启动状态只表示进程已创建，
不代表官服账号认证成功；不自动操作官服账号或进行游戏业务。

## 2026-11-17 游戏外入口验证

- PowerShell 语法解析及隔离配置手工检查通过：双向切换、重复切换、缺省配置、完整备份、
  未知设置保留、无效参数／损坏配置拒绝、启动失败回滚，以及 JSON 数值／布尔类型边界。
- 真实 PC 客户端经 `Official` 启动后，`local-service.enabled=false`、`installed=false`，
  原生游戏地址为 `https://ak-gs-gf.hypergryph.com`，场景进入 `home`。
  未通过桥执行官服登录、战斗或购买操作。
- 经 `Private -SkipBuild` 启动隔离服务 `127.0.0.1:18443` 后，客户端进入 `home`，
  `ready=true`、`synced=true`、`phase=synced`，业务地址与所选端口一致。
  本轮未修改 Rust／Lua 源码，复用已安装桥及已有服务产物，未重复构建。
- 游戏运行中切换被拒绝且配置哈希不变；客户端退出后切到官服，原私服进程与
  `launch.state.json` 中的复用信息保留。
- 验证结束已通过原生退出关闭客户端，以正常 Ctrl+C 关闭本轮隔离服务，
  原插件配置与原 `run/client-service/launch.state.json` 的完整哈希均恢复／保持一致。

本机详细证据位于 `run/client-server-switching-2026-11-17/` 的 `manual-checks.json`、
`official-client.json`、`private-client.json`、`server-preserved.json` 和 `restored.json`。

## 2026-11-17 游戏内切换验证

- 构建：`cargo build -p il2cpp-bridge --target-dir target/client-switch-build` 通过。
  最终桥 DLL 已通过安全更新器安装，安装文件与构建文件 SHA256 一致，Lua 无加载／运行错误。
- 真实 PC 2.7.91：在同一进程完成私服 → 资源更新 → 官服 → 资源更新 → 私服，
  双向均记录 `sawHotUpdate=true`、`loginCleared=true`、`sequenceCleared=true`。
  最终构建的双向切换保持 PID 38528 不变；官服地址恢复官方 HTTPS 域名，
  私服地址为隔离服务 `http://127.0.0.1:18443`。
- 原生更新完成后通过原界面的完成点击继续登录，未强推大厅场景。
  官服、私服均已观察到大厅与新玩家模型替换；最终构建再次验证私服 `synced=true`、
  `phase=complete`、`playerDataReplaced=true`。
- 面板标题、模式按钮及两条操作文字已用原生 UI 文本读回；私服方向通过面板行处理入口发起。
  重复点击被拒绝。无效端口、路由所有权异常均在落盘前拒绝，配置哈希不变。
- 保留 PlayerData 原实例与 Lua 绑定。原生静态证据确认 InitLoginInfo 不清请求序号，
  所以在空闲条件下额外归零；也确认默认回资源更新不要求重建 LuaEnv。
  未执行战斗、购买、协议同意提交；未实测战斗中拒绝、SDK 登录在途或断网超时恢复。
- 验证后正常关闭本轮客户端和隔离服务，原插件配置与原启动记录完整哈希恢复／保持一致。
  新桥保留安装，用户原有其它服务未被脚本终止。

原生依据、桥哈希和阶段证据保存在
`run/client-server-switching-ingame-2026-11-17/`：`native-evidence.md`、`final-artifacts.json`、
`official-home.json`、`private-home.json`、`final-to-official.json`、`final-official-after.json`、
`final-to-private.json`、`final-private-after.json`、`final-route-guard.json`、
`ui-and-invalid.json`、`to-private.json` 与 `restored.json`。

## 当前工作区的接入补丁

本轮开始时桥基础文件及旧接入说明尚未跟踪；沿用已有桥功能的交付方式，
本轮只提交新模块、文档及 `tools/il2cpp-bridge/patches/server-switch-integration.patch`，
不将整套已有桥纳入本轮提交。接入修改已应用在当前工作区：新模块加载注册、
原接管插件的路由归属／hook 撤销检查、按钮文案和旧说明更新。
补丁是相对本轮起始文件的最小差异，当前工作区不要重复应用；反向检查可核对是否已接入：

```powershell
git -c core.autocrlf=false apply --reverse --check -- tools/il2cpp-bridge/patches/server-switch-integration.patch
```
