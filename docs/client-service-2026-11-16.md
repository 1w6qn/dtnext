# PC 客户端接入本机服务

本入口将游戏业务 API 接到本机 DoctorateNext，资源更新保留原通道。local-service 使用本地测试身份，不读取或转发官方账号登录令牌；本地登录不变更官方协议同意状态。

## 从游戏外启动

[独立桌面包](operations/github-release.md#windows-桌面版)可直接启动 EXE，无需 PowerShell。源码开发从仓库根目录的 [start-gui.vbs](../start-gui.vbs) 进入，不打开命令行窗口。需要查看构建错误或传入调试参数时，在仓库根目录执行 `cargo xtask gui`。首次构建需要 x64 MSVC Rust、VC 工具和 Windows SDK。用 `cargo xtask gui --build-only --offline` 可用本地缓存构建桌面程序。桌面存档、资源发布与诊断见[原生桌面控制台](gui-design.md#windows-原生桌面控制台)。

可从[鹰角官网下载页](https://ak.hypergryph.com/download)安装国服 PC 游戏。完整版打开后进入工具箱，按 `Ctrl+K` 搜「开始游戏」即可选择服务器与存档。程序会在后台自动检测安装目录。检测依次查看已登记安装、运行中的游戏、鹰角启动器注册信息和常见非 C 盘路径，仅接受文件完整且主程序签名有效的安装。在「设置 → 游戏安装」可查看命中结果、重新检测或选目录；同一来源命中多个安装时不会擅自选择。

接入本机服务需要匹配的[客户端桥](../tools/il2cpp/bridge/README.md)和资源。在「开始游戏」选择本机私服和独立存档，按提示检查安装与服务状态；检测到原版客户端时可安装客户端桥，已有安装可更新桥 DLL。也可在「设置 → 游戏安装」或「客户端 → 连接配置」完成同样操作，源码目录用 `cargo xtask client-bridge build|install|update`。缺少桥工具或代理加载器时先在「项目维护」构建客户端桥。只运行服务时，可按[配置说明](configuration.md)指定内容包、种子和监听地址。

## 游戏内切换与恢复官服

游戏已运行时，在主页设置入口旁打开“工具箱”，进入“官服／私服切换”，在允许切换的空闲状态选择模式；私服须预先就绪。具体场景限制见[切换说明](client-server-switching.md)。

游戏关闭时，可在桌面端「开始游戏」选择官服并启动。详见[开始游戏与服务](gui-design.md#开始游戏与服务)。

## 漫游历史活动

Windows 已有匹配客户端、运行时桥和 `dtnext.exe` 时，可从 GPUI 的「历史活动」页进入。运行 `cargo xtask gui --history` 可直接打开历史页。页面自动读取所选发布的活动目录。按名称或 ID 搜索，选中原版或复刻，再选择存档槽和时段。自动模式使用新槽首日或已有槽上次停留的时间，也可指定作战日或领奖期。找不到期次时可用 `cargo xtask gui --history --package <目录>` 打开另一内容包。

在「历史活动 → 已有存档」按来源、活动期次、槽名、内容哈希和上次业务时间辨认原档。默认只读查找 `run/activity-history` 和 `run/native-gui/history`，显式指定历史根目录时只查该目录。缺少原包时，点「打开本机资源」恢复或导入对应发布，返回「历史活动」会自动刷新已有存档。在外部补回文件后，点「刷新存档与原包」。时钟不可读时先检查存档占用和完整性。「选回原包」只核对期次和原档时钟，不会启动游戏或改写存档。

点「检查资源与存档」只读核对存档时钟、该期次的历史清单和同版本地缓存。没有对应清单、清单或索引校验失败、本地对象缺少／尺寸异常、清单列出的对象均有同尺寸缓存，分别显示。缺档时仍保留期次及已核验的清单信息，可补回后重新检查。同尺寸不代表对象内容正确或游戏可玩，缺档后续也不保证能从原 CDN 获取。

命令行可在原 `--history-check --history-cache-only` 上加 `--history-local-availability`；JSON 的 `assets.availability` 报告上述状态及清单对象总数、尺寸相符、缺少和异常数量。这个诊断模式报告缺失选项时仍正常输出 JSON，不代表启动成功。已有预检参数的返回契约不变。

选择尝试进入时固定预检的期次、时钟和版本，并检查已安装 PC 游戏。漫游服务启动时还会复核内容包哈希和资源清单 SHA-256。未知布局、版本不匹配或归档缺失时不会改客户端。游戏需要的 bundle 在请求时加载，不使用别版同名对象。

首次进入新槽，默认从当前窗口所选档位的本机服务读取拥有的干员名单。显式提供 `--main-work-dir` 时按指定目录读取命令行私服的阵容。主档不可用时可选择初始干员。名单用于初始化旧内容包所含干员的基础养成。新槽在服务就绪时一次保存阵容和时钟，启动中断后可以用同样的选择重试。已有槽继续原进度。正常退出游戏后，启动器会停服保存并还原进入前的插件配置；游戏运行时请保持启动器打开。如果配置已被外部修改，不覆盖它。漫游不改主服存档与发布指针。

漫游使用独立的本机服务和历史时钟，不修改普通私服的时钟、账号存档、社交库或支付配置。准备所选期次的内容包，在仓库根目录运行：

```sh
cargo xtask run --offline server --package "data/pkg/<content_hash>" --history-list
cargo xtask run --offline server --package "data/pkg/<content_hash>" --history-activity act29sre
```

列表按活动开始时间从新到旧排列，可查活动 ID、原作战窗口和领奖截止 Unix 秒。选中活动后默认从首日开场启动；省略日期再次启动时沿用该槽上次的历史时间。停服后可以加 `--history-day 2` 前进到第 2 个 24 小时区间，`--history-at <Unix秒>` 选择原时段内的精确时间，或加 `--history-rewards` 进入作战关停后的领奖期（没有单独领奖期的活动会拒绝）。时钟在每次启动期间固定，日常刷新和活动前置仍使用原规则。

同一内容包、活动 ID 和存档槽共用 `run/activity-history/<content_hash>/act-<activity_id>/slot-<slot>` 下的独立进度。默认槽只允许向前推进；想从更早节点重玩，加 `--history-slot <新名称>`，不会覆盖原槽。可加 `--seed-save <旧存档.json>` 新建同一期的种子档，种子刷新时间不得晚于所选时刻。不同包之间不自动迁移存档。

命令行启动的漫游服务默认监听 `127.0.0.1:18444`，可用 `--listen` 调整。需要联动 PC 客户端时，使用上文的桌面「历史活动」入口。

时间表来自所选内容包，不是玩法完成度清单。已移除的旧玩法仍需规则实现及对应客户端和资源。手动分发仍可用 `--asset-profile <文件.toml>`，不能与自动匹配同时启用。

### 自动补齐活动资源

加 `--history-assets windows` 启用 Windows 热更；也可按归档与客户端分别选 `android` 或 `ios`：

```sh
cargo xtask run --offline server --package "data/pkg/<content_hash>" --history-activity act55side --history-assets windows
```

服务器使用 `data/resource-cache/resource-history/<Platform>/index.csv`。可用 `--history-asset-root` 指定另一份归档。自动选择只考虑同平台国服、原活动开场前七天到所选时间（领奖期不越过原作战截止）的已验证清单，且清单必须包含该活动的资源标识。已有原版只需归档一次；可通过 `--history-resource-version` 精确指定已登记版本，但不能越过所选时点。没有合适版本时明确失败，不混用其他平台、不拼接其他活动、不伪造资源。

清单本地缺失或损坏时尝试从该版本的原 CDN 恢复，按归档记录验证 SHA-256。客户端实际请求的资源优先从同版缓存读取；小于等于 64 MiB 的缺档下载完成并核对大小后才写入共享档位 `<Platform>/CN/<resVersion>/objects`；更大的包走原 CDN 流式传输，不预拉整包。源站已撤档不会回退到别的版本。普通私服和不带 `--history-assets` 的漫游保持原行为。

要增加 Windows 或 iOS 期次，使用对应平台成对保存的原始 `version.json` 与 `hot_update_list.json` [登记国服 CDN 清单](../tools/data-package/history/README.md#登记国服-cdn-清单)。

PC 端需要匹配的原客户端版本和支持历史资源的桥。服务器不会安装或降级客户端程序，也不会绕过其校验。

## 存档、日志和接入状态

在桌面端查看[存档与恢复](gui-design.md#存档与恢复)和服务日志。启动失败时，按[日志配置](configuration.md)区分桌面、服务和客户端桥的诊断信息。

服务就绪、游戏进程已启动和客户端已完成登录是不同状态。仅在排查接入时查看 `game_state.localService` 的 phase、synced、endpoint、error 以及服务日志，不把完整进大厅检查设为每次启动的附加步骤。

密录首次授章仍由服务端发送 `medalFinish`。无官服 SDK 身份的本机登录无法把此提示放进原生队列；本机接入插件仅在当前存档确认章已获得后，用原生组件显示密录章提示。切回官服不启用该补偿，不改 SDK 身份或授章记录。

不要将管理令牌或完整认证抓包写入公开记录。
