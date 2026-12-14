# PC 客户端接入本机服务

本入口将游戏业务 API 接到本机 DoctorateNext，资源更新保留原通道。local-service 使用本地测试身份，不读取或转发官方账号登录令牌；本地登录不变更官方协议同意状态。

## 从游戏外启动

桌面操作从仓库根目录的 [start-gui.vbs](../start-gui.vbs) 进入，不打开命令行窗口。需要查看构建错误或传入调试参数时，在仓库根目录用 PowerShell 7 执行 `pwsh -NoProfile -File scripts/start-gpui.ps1`，并按需加上参数。首次构建需要 x64 MSVC Rust、VC 工具和 Windows SDK。用 `pwsh -NoProfile -File scripts/start-gpui.ps1 -BuildOnly -Offline` 可用本地缓存构建桌面程序。桌面存档、资源发布与诊断见[原生桌面控制台](gui-design.md#windows-原生桌面控制台)。

可从[鹰角官网下载页](https://ak.hypergryph.com/download)安装国服 PC 游戏。GUI 打开后自动检测安装目录。检测依次查看已登记安装、运行中的游戏、鹰角启动器注册信息和常见非 C 盘路径，仅接受文件完整且主程序签名有效的安装。在「设置 → 游戏安装」可查看命中结果、重新检测或选目录；同一来源命中多个安装时不会擅自选择。

通过命令行启动时先正常退出游戏，在仓库根目录使用 PowerShell 7。PC 客户端需要匹配的运行时桥与代理。例如，指定内容包和种子存档后启动私服：

```powershell
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -SeedSave "<player.json>" -Package "data/pkg/<content_hash>"
```

`Private` 复用 `start-client-service.ps1`：构建服务与桥、备份配置、启动隔离服务，就绪后启动游戏。游戏端口默认 8443，管理端口默认 8444，监听本机回环；已有合适产物可追加 `-SkipBuild` 复用。

省略 `-Package` 时优先使用 `data/resources/current.json` 指向的已发布内容包及配套配置。没有发布时从 `data/pkg` 选择最近修改的内容包。显式指定 `-Package` 可使用独立内容包。

内部私服脚本 `pwsh -NoProfile -File scripts/start-client-service.ps1` 仍可用。未指定 `-SeedSave` 时，新建档使用内置初始进度；仅在需要导入指定进度时显式传入种子，不会自动读取其它仓库的个人存档。

## 游戏内切换与恢复官服

游戏已运行时，按 F8 打开“官服／私服切换”面板，在允许切换的空闲状态选择模式；私服须预先就绪。具体场景限制见[切换说明](client-server-switching.md)。

游戏关闭时可用：

```powershell
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Official
```

`-ConfigureOnly` 只保存下次启动使用的模式。例如 `pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -Port 8443 -ConfigureOnly` 会保存私服端口，服务需要另行启动。游戏正在运行时请使用 F8 面板。

## 常用参数

| 参数 | 用途 |
| --- | --- |
| `SeedSave`、`Package` | 可选玩家种子和内容包；省略种子时，新建档使用内置初始进度。未指定包时优先使用当前资源发布，缺少发布时从 `data/pkg` 选择 |
| `CustomContent` | 为本机私服加载[自定义干员、关卡和剧情](data/01-tables.md#自定义内容)，使用配套客户端资产 |
| `VoucherPath` | 凭证配置源文件，在新配置库首次导入。调试自定义凭证时可与显式 `Package` 一起使用，当前资源发布会覆盖发布中同名的配置 |
| `WorkDir` | 隔离目录，默认 `run/client-service`；切换到另一份存档时使用新目录 |
| `Port`、`ManagePort` | 不同的可用本机端口 |
| `AuthMode` | 默认 `single`。用 `dev` 为同一隔离服务准备多个测试账号 |
| `ServiceOnly` | 只启动隔离服务的游戏 API 和管理面，用于准备场景夹具 |
| `FrozenTime` | 固定隔离服务的时间，传 Unix 秒。核对历史开放窗口时同时指定新的 `WorkDir` 和对应种子。 |
| `AutoChessRegulationPath` | 传给 `start-client-service.ps1` 的可选 V3_1 活动表 JSON。当发布包未映射规程活动结构时，只补充服务器的规程数据，不替换客户端资源或旧盟约数据。 |
| `EnableSaveImport` | 开启管理面的[存档导入](data/02-player-state.md#官服存档导入)。未传 `SeedSave` 时，新建档使用内置初始进度 |
| `GameDir`、`InstallStatePath` | 匹配的游戏目录与桥安装状态 |
| `BuildTargetDir` | 构建输出，默认 `target/client-service-build` |
| `SkipBuild`、`ServerExe`、`BridgeDll`、`BridgeExe` | 复用指定产物 |

其余参数以 `scripts/start-client.ps1` 与 `scripts/start-client-service.ps1` 的 `param` 为准。

准备好友互操作时，可先在独立 `WorkDir` 用 `-AuthMode dev -ServiceOnly` 启动服务，调用 `New-ClientAuditSession -Uid` 为每个测试账号建立本机会话。夹具就绪后用 `Stop-ClientAuditServer` 正常停服。沿用目录、种子和时钟参数，以默认 `single` 启动 PC，主账号即为 UID `1`。需要数字发件人 UID 的线索投递可以复用这套流程。


## 漫游历史活动

Windows 已有匹配客户端、运行时桥和 `dtnext.exe` 时，可从 GPUI 的「历史活动」页进入。直接打开历史页可运行 `pwsh -NoProfile -File scripts/start-client.ps1 -Mode History`。页面自动读取所选发布的活动目录。按名称或 ID 搜索，选中原版或复刻，再选择存档槽和时段。自动模式使用新槽首日或已有槽上次停留的时间，也可指定作战日或领奖期。找不到期次时可用 `-Package <目录>` 打开另一内容包。

在「历史活动 → 已有存档」按来源、活动期次、槽名、内容哈希和上次业务时间辨认原档。默认只读查找 `run/activity-history` 和 `run/native-gui/history`，显式指定历史根目录时只查该目录。缺少原包时，点「打开本机资源」恢复或导入对应发布，返回「历史活动」会自动刷新已有存档。在外部补回文件后，点「刷新存档与原包」。时钟不可读时先检查存档占用和完整性。「选回原包」只核对期次和原档时钟，不会启动游戏或改写存档。

点「检查资源与存档」只读核对存档时钟、该期次的历史清单和同版本地缓存。没有对应清单、清单或索引校验失败、本地对象缺少／尺寸异常、清单列出的对象均有同尺寸缓存，分别显示。缺档时仍保留期次及已核验的清单信息，可补回后重新检查。同尺寸不代表对象内容正确或游戏可玩，缺档后续也不保证能从原 CDN 获取。

命令行可在原 `--history-check --history-cache-only` 上加 `--history-local-availability`；JSON 的 `assets.availability` 报告上述状态及清单对象总数、尺寸相符、缺少和异常数量。这个诊断模式报告缺失选项时仍正常输出 JSON，不代表启动成功。已有预检参数的返回契约不变。

选择尝试进入时固定预检的期次、时钟和版本，并检查已安装 PC 游戏。漫游服务启动时还会复核内容包哈希和资源清单 SHA-256。未知布局、版本不匹配或归档缺失时不会改客户端。游戏需要的 bundle 在请求时加载，不使用别版同名对象。

首次进入新槽，默认从当前窗口所选档位的本机服务读取拥有的干员名单。显式提供 `-MainWorkDir` 时按指定目录读取命令行私服的阵容。主档不可用时可选择初始干员。名单用于初始化旧内容包所含干员的基础养成。新槽在服务就绪时一次保存阵容和时钟，启动中断后可以用同样的选择重试。已有槽继续原进度。正常退出游戏后，启动器会停服保存并还原进入前的插件配置；游戏运行时请保持启动器打开。如果配置已被外部修改，不覆盖它。漫游不改主服存档与发布指针。

漫游使用独立的本机服务和历史时钟，不修改普通私服的时钟、账号存档、社交库或支付配置。先在仓库根目录运行 `. ./scripts/env.ps1`，并准备所选期次的内容包：

```powershell
$pkg = 'data/pkg/<content_hash>'
cargo run --offline -p dtnext-bin -- --package $pkg --history-list
cargo run --offline -p dtnext-bin -- --package $pkg --history-activity act29sre
```

列表按活动开始时间从新到旧排列，可查活动 ID、原作战窗口和领奖截止 Unix 秒。选中活动后默认从首日开场启动；省略日期再次启动时沿用该槽上次的历史时间。停服后可以加 `--history-day 2` 前进到第 2 个 24 小时区间，`--history-at <Unix秒>` 选择原时段内的精确时间，或加 `--history-rewards` 进入作战关停后的领奖期（没有单独领奖期的活动会拒绝）。时钟在每次启动期间固定，日常刷新和活动前置仍使用原规则。

同一内容包、活动 ID 和存档槽共用 `run/activity-history/<content_hash>/act-<activity_id>/slot-<slot>` 下的独立进度。默认槽只允许向前推进；想从更早节点重玩，加 `--history-slot <新名称>`，不会覆盖原槽。可加 `--seed-save <旧存档.json>` 新建同一期的种子档，种子刷新时间不得晚于所选时刻。不同包之间不自动迁移存档。

PC 客户端已安装桥时，关闭游戏后运行 `pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -ConfigureOnly -Port 18444`，然后手动启动匹配该期的客户端。漫游服务默认监听 `127.0.0.1:18444`；选择其他端口时，`--listen` 和上述 `-Port` 保持一致。退出客户端后可用相同命令把 `-Port` 改回普通私服端口，或按上文恢复官服。

时间表来自所选内容包，不是玩法完成度清单。已移除的旧玩法仍需规则实现及对应客户端和资源。手动分发仍可用 `--asset-profile <文件.toml>`，不能与自动匹配同时启用。

### 自动补齐活动资源

加 `--history-assets windows` 启用 Windows 热更；也可按归档与客户端分别选 `android` 或 `ios`：

```powershell
cargo run --offline -p dtnext-bin -- --package $pkg --history-activity act55side --history-assets windows
pwsh -NoProfile -File scripts/start-client.ps1 -Mode Private -ConfigureOnly -Port 18444 -HistoryResources
```

服务器使用 `data/resource-cache/resource-history/<Platform>/index.csv`。可用 `--history-asset-root` 指定另一份归档。自动选择只考虑同平台国服、原活动开场前七天到所选时间（领奖期不越过原作战截止）的已验证清单，且清单必须包含该活动的资源标识。已有原版只需归档一次；可通过 `--history-resource-version` 精确指定已登记版本，但不能越过所选时点。没有合适版本时明确失败，不混用其他平台、不拼接其他活动、不伪造资源。

清单本地缺失或损坏时尝试从该版本的原 CDN 恢复，按归档记录验证 SHA-256。客户端实际请求的资源优先从同版缓存读取；小于等于 64 MiB 的缺档下载完成并核对大小后才写入共享档位 `<Platform>/CN/<resVersion>/objects`；更大的包走原 CDN 流式传输，不预拉整包。源站已撤档不会回退到别的版本。普通私服和不带 `--history-assets` 的漫游保持原行为。

要增加 Windows 或 iOS 期次，使用对应平台成对保存的原始 `version.json` 与 `hot_update_list.json` 登记：

```powershell
python tools/resource-history/register_cdn_snapshot.py --root data/resource-cache/resource-history --platform Windows --version-file "<version.json>" --manifest "<hot_update_list.json>"
```

PC 使用更新后的桥，版本和资源地址才会跟随 `-HistoryResources` 指定的本机服务。需要匹配原客户端版本；服务器不会安装或降级客户端程序，也不会绕过其校验。改回普通私服时，重新运行不带 `-HistoryResources` 的配置命令。


## 存档、日志和接入状态

- `run/client-service/dtnext.client.toml`：生成的服务配置。
- `launch.state.json`：本次进程、构建、配置和日志位置。
- `state/`：隔离的状态库、WAL 与管理认证文件。
- `logs/`、`backups/`、`bin/`：服务日志、修改前配置与构建副本。

种子只参与首次初始化，原文件只读；目录已有状态会继续使用本地进度。端口被占用或配置归属不符时脚本拒绝继续，不结束无关进程。

服务就绪、游戏进程已启动和客户端已完成登录是不同状态。仅在排查接入时查看 `game_state.localService` 的 phase、synced、endpoint、error 以及服务日志，不把完整进大厅检查设为每次启动的附加步骤。

密录首次授章仍由服务端发送 `medalFinish`。无官服 SDK 身份的本机登录无法把此提示放进原生队列；本机接入插件仅在当前存档确认章已获得后，用原生组件显示密录章提示。切回官服不启用该补偿，不改 SDK 身份或授章记录。

管理凭据从本次生成配置定位，勿将 token 或完整认证抓包写入公开记录。切回官服保留其它插件配置，必要时从 `backups/` 找回原配置。
