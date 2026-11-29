# PC 客户端接入本机服务

本入口将游戏业务 API 接到本机 DoctorateNext，资源更新保留原通道。local-service 使用本地测试身份，不读取或转发官方账号登录令牌；本地登录不变更官方协议同意状态。

## 从游戏外启动

先正常退出游戏，在仓库根目录使用 PowerShell 7。客户端须已安装对应运行时桥与代理，并准备好内容包和种子存档：

```powershell
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -SeedSave "<player.json>" -Package "data/pkg/<content_hash>"
```

`Private` 复用 `start-client-service.ps1`：构建服务与桥、备份配置、启动隔离服务，就绪后启动游戏。游戏端口默认 8443，管理端口默认 8444，监听本机回环；已有合适产物可追加 `-SkipBuild` 复用。

省略 `-Package` 时优先使用 `data/resources/current.json` 指向的已发布内容包及配套配置。没有发布时从 `data/pkg` 选择最近修改的内容包。显式指定 `-Package` 可使用独立内容包。

原私服入口 `pwsh -NoProfile -File scripts/start-client-service.ps1` 仍可用，但它带有本机默认种子路径；换环境时显式传入 `-SeedSave`，不要依赖该路径。

## 游戏内切换与恢复官服

游戏已运行时，按 F8 打开“官服／私服切换”面板，在允许切换的空闲状态选择模式；私服须预先就绪。具体场景限制见[切换说明](client-server-switching.md)。

游戏关闭时可用：

```powershell
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Official
```

`-ConfigureOnly` 只保存模式，随后手动启动游戏；它不构建或启动私服。脚本方式要求游戏关闭，不能用它代替运行中的面板切换。

## 常用参数

| 参数 | 用途 |
| --- | --- |
| `SeedSave`、`Package` | 玩家种子和内容包。未指定包时优先使用当前资源发布，缺少发布时从 `data/pkg` 选择 |
| `VoucherPath` | 凭证配置源文件，在新配置库首次导入。调试自定义凭证时可与显式 `Package` 一起使用，当前资源发布会覆盖发布中同名的配置 |
| `WorkDir` | 隔离目录，默认 `run/client-service`；切换到另一份存档时使用新目录 |
| `Port`、`ManagePort` | 不同的可用本机端口 |
| `AuthMode` | 默认 `single`。用 `dev` 为同一隔离服务准备多个测试账号 |
| `ServiceOnly` | 只启动隔离服务的游戏 API 和管理面，用于准备场景夹具 |
| `FrozenTime` | 固定隔离服务的时间，传 Unix 秒。核对历史开放窗口时同时指定新的 `WorkDir` 和对应种子。 |
| `EnableSaveImport` | 开启管理面的[存档导入](data/02-player-state.md#官服存档导入)。未传 `SeedSave` 时使用内置初始存档 |
| `GameDir`、`InstallStatePath` | 匹配的游戏目录与桥安装状态 |
| `BuildTargetDir` | 构建输出，默认 `target/client-service-build` |
| `SkipBuild`、`ServerExe`、`BridgeDll`、`BridgeExe` | 复用指定产物 |

其余参数以 `scripts/start-client.ps1` 与 `scripts/start-client-service.ps1` 的 `param` 为准。

准备好友互操作时，可先在独立 `WorkDir` 用 `-AuthMode dev -ServiceOnly` 启动服务，调用 `New-ClientAuditSession -Uid` 为每个测试账号建立本机会话。夹具就绪后用 `Stop-ClientAuditServer` 正常停服。沿用目录、种子和时钟参数，以默认 `single` 启动 PC，主账号即为 UID `1`。需要数字发件人 UID 的线索投递可以复用这套流程。

## 存档、日志和接入状态

- `run/client-service/dtnext.client.toml`：生成的服务配置。
- `launch.state.json`：本次进程、构建、配置和日志位置。
- `state/`：隔离的状态库、WAL 与管理认证文件。
- `logs/`、`backups/`、`bin/`：服务日志、修改前配置与构建副本。

种子只参与首次初始化，原文件只读；目录已有状态会继续使用本地进度。端口被占用或配置归属不符时脚本拒绝继续，不结束无关进程。

服务就绪、游戏进程已启动和客户端已完成登录是不同状态。仅在排查接入时查看 `game_state.localService` 的 phase、synced、endpoint、error 以及服务日志，不把完整进大厅检查设为每次启动的附加步骤。

密录首次授章仍由服务端发送 `medalFinish`。无官服 SDK 身份的本机登录无法把此提示放进原生队列；本机接入插件仅在当前存档确认章已获得后，用原生组件显示密录章提示。切回官服不启用该补偿，不改 SDK 身份或授章记录。

管理凭据从本次生成配置定位，勿将 token 或完整认证抓包写入公开记录。切回官服保留其它插件配置，必要时从 `backups/` 找回原配置。

旧接入实验、实机结论与证据位置见[历史快照](archive/common-docs-2026-11-17/client-service-2026-11-16.md)。
