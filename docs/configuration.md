# DoctorateNext 配置入口

从仓库根目录启动。日常可直接使用 [本机开发配置](../config/dtnext.toml)；长期自用请复制为 `config/dtnext.local.toml` 后编辑。该文件会被 Git 忽略，实际启动时要显式传入 `--config`。密钥、管理 token 和真实账号凭据请通过专用文件或环境变量提供，不写进样例。

| 配置 | 谁读取 | 相对路径基准 |
| --- | --- | --- |
| [dtnext.toml](../config/dtnext.toml) | `dtnext --config`；省略参数使用程序内置默认，不自动读取该文件 | 服务进程工作目录 |
| [自备生产配置](operations/production.md) | 自管账号配置；按部署要求编写并完成[部署检查](operations/production.md) | 服务进程工作目录 |
| [resources.toml](../config/resources.toml) | `data-package update / prepare`，也由主配置的 `[resource_update].config` 指定 | 更新器 TOML 所在目录 |
| 自备资源分发配置 | `dtnext --asset-profile`；覆盖整段 `[asset_distribution]`，不是新主配置 | 服务进程工作目录 |
| [外部支付配置](operations/external-pay.md) | 配置片段，按需合并进主配置；不单独加载 | 服务进程工作目录 |
| PC 启动器生成的 `dtnext.client.toml` | `scripts/start-client-service.ps1` 生成并加载；从脚本参数调整，不手改生成物 | 启动器所选工作目录 |
| 客户端的 `dtnext-plugins.json` | IL2CPP 桥；和服务端 TOML 独立 | 见[客户端接入](client-service-2026-11-16.md)与[桥文档](../tools/il2cpp-bridge/README.md) |

主配置的顶层键须位于第一个 TOML 表之前。小节是可选的，通常删掉整个选用小节就会恢复默认；功能片段不能用重复的表头覆盖。主配置、日志、管理和资源更新小节会拒绝未知字段。修改配置后需要用对应配置重启，且不会改变独立历史档的时间。

## 在启动前检查

```powershell
./target/debug/dtnext.exe --config config/dtnext.toml --check-config
./target/debug/data-package.exe check-config --config config/resources.toml
```

这两条命令只读取指定 TOML，检查字段、类型和本地可判断的约束，不创建存档、不占用端口、不读凭据、不访问上游。要校验版本组合或分发清单，用[资源准备工作流](resource-updates.md)的 `--prepare-resources` 或 `--check-asset-distribution`；是否能连接外部依赖和完成客户端登录仍需运行验证。

以下命令使用显式指定的基础内容包离线校验[自定义内容](data/01-tables.md#自定义内容)。

```powershell
./target/debug/dtnext.exe --check-custom-content --package 'data/pkg/<content_hash>' --custom-content config/custom-content.json
```

也可以传入 `--config`，从 `custom_content_path` 读取文件路径。校验成功后输出基础内容包哈希、自定义文件 SHA-256 和条数。此命令只读配置、基础内容包与自定义内容文件。

## 历史玩法数据

资源包已有的活动、物品、期限、任务等仍直接从资源表读取。缺少原始版本数据时，项目的 `data/rule-data/` 保存带来源的补充数据；它不替换或改写官方资源。

可选地在主配置首个 `[段名]` 之前设置 `rule_data_dir = "config/rule-data"`。该目录相对于服务工作目录；把需要调整的 JSON 以相同文件名放进去，重启后覆盖对应内置数据。未提供的文件仍使用各域默认值。启动只读取目录第一层的常规 JSON 文件，名称使用小写字母、数字和短横线；超过大小限制或 JSON 无法解析时拒绝启动。具体合法字段以各域同名示例为准。请对外部数据变更做隔离服回归后再应用到使用中的配置。

## 主配置字段

以下列的是代码缺省行为，不一定等于开发样例的显式设置。可选字段省略即不启用或使用所列回退。

| 分类 | 字段与行为 |
| --- | --- |
| 监听与身份 | `listen` 默认 `127.0.0.1:8443`。 `auth_mode` 默认 `single`；`single` 使用 `server_uid`（默认 `1`），`dev` 以登录 token 作为 UID，两者都是本机开发模式。`dev_secret` 默认 `1`，不是管理 token。发布给真实用户请另看 [managed 模式](data/user-accounts.md)，仅绑定回环并用可信 TLS 反代。 |
| 协议与诊断 | `major_version` 默认 `446`，仅为登录响应字段。`client_lua_console` 默认 false；仅 IPv4 回环实例可提供客户端诊断。 `[log].filter` 默认 `info`。 |
| 版本测试账号 | `version_test_account_dir` 默认不启用。指定测试专用绝对目录，仅允许回环 `single`；详见[资源发布](resource-updates.md#版本测试账号)。 |
| 玩家与仓库 | `log_dir` 未设则不持久化玩家分片；`seed_save` 仅用于新玩家。 `config_path` 默认 `data/config.redb`；`social_path` 默认 `data/social.redb`。 `mail_path` 和 `pay_orders_path` 是一次性旧数据迁移源，默认 `data/mails.json` 和 `data/pay/orders.json`；`mail_seed_file` 可选邮件种子。 |
| 分片与时钟 | `shards` 默认 0，自动取可用并行度；`max_players_per_shard` 默认 512，运行时最少 1；`max_hot_players_per_shard` 默认 0，不限热缓存；`snapshot_interval_ms` 默认 60000，0 仅关闭周期快照。 `frozen_time` 以 Unix 秒冻结业务时钟，正常服省略。 |
| 内容与玩法 | `package` 指向独立内容包；启用 `[resource_update]` 后优先用发布里的包。 `custom_content_path` 按需加载[自定义内容](data/01-tables.md#自定义内容)，要求有基础内容包，并与版本测试账号互斥。 `stage_drop_patterns_path`、`rlv2_map_path`、`rlv2_pool_path`、`autochess_season_path` 为按需加载的 JSON。 集成战略的[地图与随机池配置](operations/rlv2.md)列出这两种覆盖文件的结构与取值。 `specialization_time_zero` 默认 false，只建议联调使用。 |
| 默认静态源 | `shop_path` → `data/shop`；`voucher_path` → `data/depot/voucher.json`；`gacha_detail_path` → `data/gacha/gacha_detail_table.json`； `crisis_v1_path`／`crisis_v2_path` → `data/crisis`／`data/crisisV2`。商店等配置首次导入后以库内值为准，新的资源发布只覆盖发布列出的键。 |
| 危机合约 | `crisis_v1_season`、`crisis_v2_season` 默认 `cc1`；`crisis_v2_start_ts` 可给归档赛期另设起始 Unix 秒；`rune_archive_day` 选初代归档日（1–14 作战，15–21 只开放商店）。 |
| 联机 | `arkhub_listen`、`autochess_listen`、`enemy_duel_listen`、`multiplay_listen`、`multiplay_v3_listen` 可单独设 TCP 地址；省略时使用游戏监听 IP，端口按各网关规则分配。`arkhub_host`、`autochess_host`、`enemy_duel_host`、`multiplay_host`、`multiplay_v3_host` 可指定返回给客户端的主机名；否则取请求 Host。 `autochess_hidden_boss` 为选用的隐藏首领配置。 |
| 运营 | `shop_free_cash_purchase` 默认 false，仅用于本地验证。 `[purchase_restrictions."<UID>"]` 或 `[purchase_restrictions."*"]` 支持 `shop`、`gacha` ID 列表。 `[survey_urls]` 映射问卷 ID 到 HTTPS 地址；`[building_emoji_catalog]` 映射表情 ID 到解锁物品列表（空列表代表基础表情）。 |
| 奇象巡展 | `arkhub_pixel_review_token_env` 为审核凭据的环境变量名称，不设则不开放审核；`arkhub_pixel_public_origin` 可指定反代后的画像下载源。 |
| 联机运营 | `[multiplay_policy]` 的 `close` 和 `match_close` 默认 false；`forbidden_until` 以 UID 映射停用截止 Unix 秒；`client_log_dir` 不设则不保留客户端诊断包。旧版多维合作的已完成结算先存到 `log_dir/multiplay-outbox.redb` 再分发；不配置 `log_dir` 时仅在内存重试。同一个库也保存 V1 房间、重连凭据和可重放操作帧；由主服统一启动，无需另起进程。 |

公告、跑马灯与开关签到是运营数据，主配置只指定来源文件。它们在启动时导入配置库；源不存在会沿用库里的内容，不等于停用。公告的固定项目声明仍会追加。

### 可选小节

| 小节 | 用途 |
| --- | --- |
| `[storage]` | `shard_database` 可选 `"redb"`（默认）或 `"sqlite"`。`config_cache_mib` 默认 8 MiB。`shard_cache_mib` 按分片设置，省略时热缓存不限为 32 MiB，否则为 8 MiB。两项缓存的显式值范围均为 1–1024 MiB。SQLite 和启用 `require_shard_storage_on_start` 的 redb 必须设置 `log_dir`。指定 `log_dir` 后任一分片无法打开就拒绝启动，不降级到内存。旧库及 WAL 格式不迁移；格式标记和恢复约束见[持久化约束](design.md#8-持久化日志即事实)。 |
| `[capture]` | `capacity` 默认 200、最大 4096。设 0 同时停用服务端采集及导入入环。 `max_body_bytes` 默认 16384、最大 262144；0 只保留元数据，元数据仍可能包含路径、查询串与 UID。条数乘正文上限不可超过 64 MiB（按每个方向计算，不是进程总内存上限）。不影响敏感路径排除。 |
| `[system_content]` | `notice_path` → `data/system/server-notice.json`；`marquee_path` → `data/system/marquee.json`；`switch_releases_path` → `data/activity/switch-releases.json`。公告 JSON 包含 `title`、`content`，开关签到结构见[玩法说明](design.md)。 |
| `[manage]` | `listen` 不设即不监听。 `readonly` 默认 true；`token_file` 默认 `run/admin-token`；`session_ttl_sec` 默认 3600（运行时最少 60 秒）；`allowed_origins` 是逗号分隔的额外 Origin，空仍检查同源与 Host。 `enable_console`、`health_public` 默认 true，后者仅控制健康端点是否匿名；`max_body_bytes` 默认 65536。 `lua_console_write` 默认 false，授权条件见 [Lua 控制台](gui-design.md#游戏内-lua-控制台)。 |
| `[resource_update]` | 更新器、缓存与不可变发布的接线，详见 [配置与回退](resource-updates.md)。 |
| `[asset_distribution]` | 给客户端分发当前、历史或补丁资源；默认关闭。分发与业务内容包独立，详见 [平台和 profile](resource-updates.md#客户端资源分发与历史配置)。 |
| `[plugin_delivery]` | 指向预先签名的公告或插件仓库：`public_key`、`catalog`、`repository`，详见[桥文档](../tools/il2cpp-bridge/README.md)。 |
| `[user_accounts]` | `managed` 时必需，同时设置 `log_dir`；配置项、环境变量和短信/实名网关约束见 [账号模式](data/user-accounts.md)。 |
| `[external_pay]` | 默认关闭；只配置获准使用的渠道，见[外部支付](operations/external-pay.md)。 |

启用 SQLite 时，把 `log_dir = "run/sqlite-shards"` 放在 TOML 的顶层，在已有或新建的 `[storage]` 下设置 `shard_database = "sqlite"`。新目录会创建 `shard-<id>/state.sqlite3`；已有 redb、SQLite 或恢复日志不完整的目录不会被静默当空档打开。不要直接复用另一后端的分片目录。变更只影响玩家分片及同库邮件等辅助行，账号、社交、配置等独立库仍用 redb。备份时先停服，再完整复制分片目录（含应用 WAL 和任何 SQLite sidecar）；不要只复制运行中的 `state.sqlite3`。

旧配置的顶层 `admin_listen` 暂时保留且仍优先于 `[manage].listen`。关闭管理端口要移除两个位置；新配置只使用 `[manage].listen`。 `[manage].audit_path`、`[manage].control_db` 当前未接线，旧文件仍可读，但校验及启动会提示移除。操作自身的审计或持久化由对应业务实现负责，不受这两个旧字段控制。

## 诊断日志

`dtnext-log` 统一服务端、原生工具、GPUI 与客户端桥的诊断格式及脱敏。HTTP、TCP、分片与管理面现有 tracing 事件都由服务入口收集；不改变玩家 WAL、管理审计、网络抓包、战斗采集或 RPC 数据。工具结果仍写 stdout；诊断写 stderr，`DTNEXT-PHASE` 进度行保留原协议。

```toml
[log]
filter = "info,dtnext_net=debug"
format = "text"         # text 或 json；JSON 每行一个完整事件
console = "stderr"      # stderr 或 off
ansi = "auto"           # auto / always / never；文件与 JSON 始终无 ANSI
# file = "run/diagnostics/server.log"
rotate_bytes = 10485760 # 单个活动文件默认 10 MiB，最小 65536
keep_files = 5          # 轮转归档数量 1..100，不含活动文件
queue_capacity = 1024   # 文件队列上限 1..65536
```

时间为 UTC RFC3339；文本和 JSON 都包含级别、组件、目标、消息与结构化字段（有 span 时保留 span 字段）。默认不落文件、不写 stdout；文本只在 stderr 是终端时自动着色，`NO_COLOR` 可关闭自动颜色。非法过滤器或输出参数会报错，不会悄悄回退。

`DTNEXT_LOG_FILTER`（优先于 `RUST_LOG`）、`DTNEXT_LOG_FORMAT=text|json` 和 `DTNEXT_LOG_FILE` 可覆盖服务与工具默认值。环境由子进程继承，因此环境指定的文件名会追加 `.<component>.<pid>`，避免父子进程共用轮转文件。配置中的 `[log].file` 使用精确路径，并通过 sidecar 独占锁拒绝第二个写者。Windows 文件输出只允许非 C 盘的本机路径，并检查现有父目录的真实指向。

文件通过有界后台队列写入；拥塞不阻塞业务线程，丢弃数可通过 Guard 查询且会在 stderr 限频报告。正常退出会停止接收、排空已接受队列并 flush 后等待写线程结束。flush 不是 fsync，断电或强杀不保证最后一批诊断日志。轮转失败会保留活动文件、可写时继续追加并延后重试；I/O 失败会报告，不会把文件问题当成业务 WAL 成功。

GPUI 自身写 `run/native-gpui/logs/gui-<pid>.log`，日志不可写时提示并继续启动；服务页继续读本次服务的 stderr 文件。启动脚本的 `diagnosticLog` 指向 `server.stderr.log`，stdout 单独保留。客户端桥和插件诊断共用游戏目录 `dtnext-recordings/logs/bridge-<pid>.log`；Android 使用应用私有日志目录，logcat 也使用相同脱敏文本。桥内不安装宿主全局 subscriber，也不遗留额外日志线程。各文件最多保留上述数量的轮转归档，**不代表所有 PID、运行会话或旧运行报告的全局数量上限**。

结构化敏感字段会替换为 `[REDACTED]`；消息中的凭据赋值、Bearer/Basic、JWT 形态、URL 用户信息也会隐藏，控制序列和换行会清理，超长记录截断。GUI 复用同一日志解析、等级与脱敏规则，兼容旧文本以及 JSON 行。此保护不是任意秘密识别器，调用方仍不得记录密码、令牌、请求正文或完整账号响应。

## 启动覆盖

- `--listen`、`--seed-save`、`--frozen-time` 优先于主配置对应字段；没有 `--admin-listen` 参数。
- `--package` 优先选择内容包；如果已加载的资源发布包含包，必须与其指向同一目录。 `--resource-release <ID>` 固定不可变发布，不读取 `current.json` 或执行启动更新。
- `--custom-content` 优先于 `custom_content_path`，与历史活动模式互斥。
- `--asset-profile` 替换整个资源分发区段。历史活动启动器使用隔离端口、历史业务时钟和专用存档，不继承常规主配置；参见[历史活动](client-service-2026-11-16.md#漫游历史活动)。
