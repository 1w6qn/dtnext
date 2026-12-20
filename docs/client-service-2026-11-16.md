# PC 客户端接入本机服务

本入口将游戏业务 API 接到本机 DoctorateNext，资源更新保留原通道。local-service 使用本地测试身份，不读取或转发官方账号登录令牌；本地登录不变更官方协议同意状态。

## 从游戏外启动

[原生桌面端](gui-design.md#windows-原生桌面控制台)仅保留空白窗口。首次构建需要 x64 MSVC Rust、VC 工具和 Windows SDK。运行 `cargo xtask gui --build-only --offline` 后可用 [start-gui.vbs](../start-gui.vbs) 打开窗口。

接入本机服务需要已安装的国服 PC 游戏、匹配的[客户端桥](../tools/il2cpp/bridge/README.md)和资源。只运行服务时，可按[配置说明](configuration.md)指定内容包、种子和监听地址。

## 游戏内切换与恢复官服

游戏已运行时，在主页设置入口旁打开“工具箱”，进入“官服／私服切换”，在允许切换的空闲状态选择模式；私服须预先就绪。具体场景限制见[切换说明](client-server-switching.md)。

## 漫游历史活动

命令行可在 `--history-check --history-cache-only` 上加 `--history-local-availability`；JSON 的 `assets.availability` 报告资源可用性、清单对象总数、尺寸相符、缺少和异常数量。这个诊断模式报告缺失选项时仍正常输出 JSON，不代表启动成功。已有预检参数的返回契约不变。

漫游使用独立的本机服务和历史时钟，不修改普通私服的时钟、账号存档、社交库或支付配置。准备所选期次的内容包，在仓库根目录运行：

```sh
cargo xtask run --offline server --package "data/pkg/<content_hash>" --history-list
cargo xtask run --offline server --package "data/pkg/<content_hash>" --history-activity act29sre
```

列表按活动开始时间从新到旧排列，可查活动 ID、原作战窗口和领奖截止 Unix 秒。选中活动后默认从首日开场启动；省略日期再次启动时沿用该槽上次的历史时间。停服后可以加 `--history-day 2` 前进到第 2 个 24 小时区间，`--history-at <Unix秒>` 选择原时段内的精确时间，或加 `--history-rewards` 进入作战关停后的领奖期（没有单独领奖期的活动会拒绝）。时钟在每次启动期间固定，日常刷新和活动前置仍使用原规则。

同一内容包、活动 ID 和存档槽共用 `run/activity-history/<content_hash>/act-<activity_id>/slot-<slot>` 下的独立进度。默认槽只允许向前推进；想从更早节点重玩，加 `--history-slot <新名称>`，不会覆盖原槽。可加 `--seed-save <旧存档.json>` 新建同一期的种子档，种子刷新时间不得晚于所选时刻。不同包之间不自动迁移存档。

命令行启动的漫游服务默认监听 `127.0.0.1:18444`，可用 `--listen` 调整。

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

启动失败时，按[日志配置](configuration.md)区分桌面、服务和客户端桥的诊断信息。

服务就绪、游戏进程已启动和客户端已完成登录是不同状态。仅在排查接入时查看 `game_state.localService` 的 phase、synced、endpoint、error 以及服务日志，不把完整进大厅检查设为每次启动的附加步骤。

密录首次授章仍由服务端发送 `medalFinish`。无官服 SDK 身份的本机登录无法把此提示放进原生队列；本机接入插件仅在当前存档确认章已获得后，用原生组件显示密录章提示。切回官服不启用该补偿，不改 SDK 身份或授章记录。

不要将管理令牌或完整认证抓包写入公开记录。
