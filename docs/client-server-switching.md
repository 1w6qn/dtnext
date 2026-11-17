# PC 客户端官服／私服切换

统一入口为 `scripts/start-client.ps1`，适用于已安装 il2cpp-bridge 的 PC 客户端。
切换前必须正常退出 Arknights；脚本发现游戏运行会拒绝修改配置，不结束游戏或现有服务。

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
开始登录后不支持在同一进程中热切换；退出游戏后再次运行统一入口即可。

写入前验证 JSON 结构、桥代理与原始转发 DLL 的安装哈希，并按原文件完整哈希备份到
`<WorkDir>/backups/dtnext-plugins.<sha256>.json`。发现未完成的 HGSDK 更新、
外部插件配置环境变量或并发配置修改时拒绝切换。启动失败仅回滚本次写入，
前提是游戏未运行且配置仍与本次写入一致。官服启动状态只表示进程已创建，
不代表官服账号认证成功；不自动操作官服账号或进行游戏业务。

## 2026-11-17 验证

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
