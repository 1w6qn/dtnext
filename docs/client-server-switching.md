# PC 客户端官服／私服切换

适用于已安装当前 il2cpp-bridge 的 PC 客户端。

## 游戏内切换

1. 在游戏主页的设置入口旁打开「工具箱」。默认 **F8** 只切换场景信息显隐或退出工具箱。
2. 选择 **连接与诊断 → 官服／私服切换**，确认“本机私服端口”（默认 8443）。
3. 点击 **切换到官服并检查资源** 或 **切换到私服并检查资源**。
4. 同一游戏进程返回 `hot_update` 资源更新阶段；更新完成后按原界面继续登录。

顶部模式按钮与上述按钮走相同流程；设置即时保存，正常启动游戏也会沿用所选模式。
在资源更新界面（包括下载失败或重试时），从私服点击任一官服按钮可保存官服模式；
退出并重新启动游戏后生效。当前进程不会更换下载地址、强制结束或清除缓存，
也不支持在此阶段直接切到私服。

私服必须事先运行，面板不代为启动服务。大厅、登录界面切换不要求退出客户端，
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

从命令行启动、保存下次连接模式以及选择种子和端口的步骤见[客户端接入](client-service-2026-11-16.md#从游戏外启动)。切换配置使用的游戏目录默认取自桥的 `loader/install.state.json`，自定义 `-GameDir` 时需提供对应的 `-InstallStatePath`。配置备份和本次切换状态保存在 `<WorkDir>/backups` 与 `<WorkDir>/switch.state.json`。

官服模式将 `dtnext-plugins.json` 中的 `local-service.enabled` 设为 `false`，
保留本机端口、其它插件、快捷键及未知配置项；原生登录和网络路由在新进程中正常初始化。
配置不存在或已是官服模式时，不重写配置。此模式不构建、不启动或停止私服服务，
不修改官方 SDK 缓存、登录令牌或协议同意状态。

私服使用独立的本地测试身份和存档。游戏的插件配置保存上次选择的模式。构建和服务启动参数只适用于启动私服的请求。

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

## 现行源码

接入已合并。切换模块与本地服务插件同目录，参见 [本地服务插件](../tools/il2cpp-bridge/lua/builtin/local-service/main.lua) 和 [切换模块](../tools/il2cpp-bridge/lua/builtin/local-service/lua/server_switch.lua)。
