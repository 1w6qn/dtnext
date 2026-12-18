# DoctorateNext 架构约束与源码导航

开发流程、检查与提交约定见 [AGENTS.md](../AGENTS.md)。本项目不新增自动化测试。

## 1. 设计约束

- 客户端契约决定 API 方法、路径、字段、响应信封和错误语义。游戏数值以当前内容包为准，机制按同版本客户端、官服实测和 [PRTS 知识库](kb/index.md) 核对。第三方服务端提供行为线索。
- 玩家状态由所属分片独占。网络层负责协议和投递，规则层负责业务变更，分片协调状态发布与持久化。
- 规则显式接收状态、内容包和业务时间。分片记录实际产生的状态，包括已确定的随机结果和后续仍需使用的种子。恢复只应用快照或变更分区。

### 客户端设计取舍

国服 2.7.91 的客户端类型和调用点用于核对输入、回包和显示。存储、随机权重与事务语义另需证据。

- [限时活动](#限时活动)共用时间窗和关卡查询，各期独立决定解锁、奖励和存档。
- [基建时间推进](../crates/dtnext-rules-base/src/accrue/elapsed.rs)在换人、变速或停工前结算到变更时刻。客户端按基线显示进度，服务端无需逐秒写盘。
- [资源发布](resource-updates.md)区分 `resVersion`、发布 ID 和内容包 hash。跨版本长局须保存足以恢复的输入或已确定的结果，避免用新规则重算旧局。

#### 集成战略的场景与推送

地图游标决定节点类型，待处理事件的 `e_N` 只标识事件实例。续幕使用本次结算确定的场景 ID，主题过滤后若没有可选项则提供离开选项。开局与清空探索共用 `clear_run_context`，同时清理 `dnExt.rlv2.portal` 中的隐藏层返回点、固定场景和 `dnExt.rlv2.run` 中的单局数据。助战入队时按队内实例保存进阶所需的助战快照，后续招募券不依赖玩家持有同名干员。

[场景选择](../crates/dtnext-rules-rlv2/src/rlv2/choice.rs)接收选项 ID，由服务端校验并决定分支和随机结果。主题专属开局支援优先处理。其余情况定位首个 `SCENE` 或 `GAME_INIT_SUPPORT`，缺失即报错。只检查它之前的事件，按招募券、先行一步、黑流树海收藏品交换、界园事件的优先级报告适用的阻塞项。发奖可能插入事件，移除原场景须按事件索引定位。

`readEndingChange` 只确认已读，结算由 `gameSettle` 执行。地区委托的 `nodeMission/closeTip` 关闭提示，`nodeMission/confirm` 开启领奖场景。见[地区委托与界园](research/rlv2-meta-flow.md)和[结局提示](research/rlv2-recruit-dice-shop.md)。

[阶段推送](../crates/dtnext-rules-rlv2/src/rlv2/push.rs)由各入口决定触发条件和顺序。分片按完整消息判重，节点列表顺序也参与比较。黑流树海开局按节点 ID 倒序，移动沿用有序集合顺序，空列表按入口规则发送。重登从玩家状态还原地图，通知不参与恢复。

## 2. 分层架构

| 职责 | 入口 |
| --- | --- |
| 进程启动、配置和时钟 | `dtnext-bin`、`dtnext-config`、[业务时钟](../crates/dtnext-config/src/clock.rs) |
| Tokio/HTTP 接入、鉴权、契约路由 | [dtnext-net](../crates/dtnext-net/src/server.rs) |
| 按 uid 投递、执行玩家命令 | [分片句柄](../crates/dtnext-shard/src/router.rs)、[执行器](../crates/dtnext-shard/src/execution.rs)、[领域操作](../crates/dtnext-shard/src/player_ops)、[事件循环](../crates/dtnext-shard/src/runtime.rs) |
| 业务规则、玩家状态模型、数据库与 WAL | `dtnext-rules`、`dtnext-state`、`dtnext-store` |
| 只读内容包、协议契约 | `dtnext-data`、`dtnext-contract` |
| 社交与邮件 | [好友关系和红点投递](../crates/dtnext-social/src/lib.rs)、[社交规则](../crates/dtnext-rules/src/social.rs)、[邮件规则](../crates/dtnext-rules/src/mail.rs)，玩家分区写入由 `dtnext-shard` 执行 |
| 管理 HTTP 与 Web 控制台 | [dtnext-manage](../crates/dtnext-manage)，通过分片控制通道访问玩家 |
| 内容打包、契约生成、基准与本机启动 | [cargo xtask](../tools/xtask/src/main.rs)、[工具清单](../tools/xtask/catalog.json) |

管理命令、回执及[抓包查询类型](../crates/dtnext-ops/src/capture.rs)由 `dtnext-ops` 共享，插件目录与签名属 `dtnext-plugins`。管理适配由 `dtnext-bin` 装配，HTTP 与数据库各自独立。`dtnext-state` 的路径访问、候选态和快照编码分属 `path.rs`、`transaction.rs` 和 `snapshot.rs`，共享现有脏位与底层槽，不将数据库或玩法事务引入状态 crate。

存储层由 [玩家分片后端入口](../crates/dtnext-store/src/player.rs)、[redb](../crates/dtnext-store/src/redb_backend.rs)、[SQLite](../crates/dtnext-store/src/sqlite.rs)和[业务 WAL 文件](../crates/dtnext-store/src/wal.rs)组成。配置通过[配置库](../crates/dtnext-store/src/config_store.rs)读写，独立的社交、账号和房间库使用[辅助行库](../crates/dtnext-store/src/aux_store.rs)。玩家快照与相关业务行仍由分片在同一数据库事务中写入。分片决定何时记日志、落快照和重放。玩家状态模型不依赖数据库，管理面监听及鉴权也不并入游戏 HTTP 接入。

离线[基建规划 CLI](../tools/base-plan/usage.md)在规则层只依赖 `dtnext-rules-base` 和 `dtnext-rules-core`。规划器在内存中试算，与服务端共用时间推进、换班、收货和无人机加速逻辑，保留这些操作引起的任务、勋章及回流进度变化。联合排班证明用规则层的仓容和订单上限做分支定界，技能排序只改变试算顺序。只复用同一班次已穷尽或已由上界排除的等价后缀。判断等价时比较含 `dnExt` 在内的全部有序业务值和影响后续约束、排名的累计量，避免客户端投影丢失隐藏时钟。规则不读取版本、投递和持久化标记。

领域改动按 HTTP 契约、分片执行和规则分层追踪，例如危机合约从 `server/handlers/crisis.rs` 进入分片 `crisis.rs`，规则仍在 `game_modes/crisis/`。旧版多人模式由 `dtnext-match` 独立持有匹配与房间生命周期，`dtnext-net` 只保留连接、线协议和场景同步适配。场景仍是进程态，已冻结的结算通过待发送队列交给玩家分片，不把房间生命周期写入玩家存档。内容包只提供读取和版本范围内的投影缓存；提货券选项池的类型筛选与排序由经济规则持有。

协议契约默认只提供解析、编码、错误与结果。HTTP 接入显式启用 routes；客户端服务码与类型映射放进可选 catalog，分片和默认服务构建都不编译审计索引。服务器时间值由核心时钟提供，两个不同的响应外层在契约层编码。启用玩家持久化且业务时间冻结时，配置库的 `clock/realtime_phases` 保存阶段时钟起点和当时的系统时间。重启时按系统时间差接续，包含停机时长，运行期间使用单调时钟。指定的业务时间早于原起点或晚于推算出的阶段时间时，重新建立起点。

服务端先打开各分片的状态库并验证 WAL 恢复范围，再把存储交给对应的分片线程。网络与管理投递走有界通道，共用 UID 分片选择。内容包、基建配方、家具索引和邮件种子等只读数据用于实时规则与新角色初始化；应用 WAL 恢复只应用已记录结果，不读取当前内容包。见 [resources.rs](../crates/dtnext-shard/src/resources.rs)。

诊断输出由 dtnext-log 统一：服务入口安装一次 subscriber，既有 HTTP/TCP/分片事件继续使用 tracing；独立工具保留 stdout 结果和进度协议。共享格式、脱敏及轮转适配不负责业务 WAL 或玩家审计。配置与退出边界见[诊断日志](configuration.md#诊断日志)。

存储格式和恢复约束见[持久化](#8-持久化日志即事实)。切换构建前确认存储互读，停收新写入并排空队列。持久化语义变化需单独设计切换流程。见[生产切换说明](operations/production.md#检查与切换)。

### 玩家执行器

[分片句柄](../crates/dtnext-shard/src/router.rs)的 `execute(uid, now, operation)` 返回操作声明的结果。[领域操作](../crates/dtnext-shard/src/player_ops)定义参数、返回类型和周期策略。[执行器](../crates/dtnext-shard/src/execution.rs)按策略准备玩家，再调用领域规则。领域内的 `worker.rs` 负责分片侧提交与回包。[玩家驻留](../crates/dtnext-shard/src/resident.rs)管理物化和淘汰，[管理命令](../crates/dtnext-shard/src/control.rs)负责控制通道。

| 周期策略 | 前置处理 |
| --- | --- |
| `Ordinary` | 依次推进社交、任务周期。烟花 `getInfo` 随后初始化进度。 |
| `SocialOnly` | 单独提交社交周期。[任务领奖](../crates/dtnext-shard/src/player_ops/mission.rs)在同一候选态处理任务跨期与发奖。 |
| `Skip` | 直接执行，例如[查询好友上限](../crates/dtnext-shard/src/player_ops/social.rs)。 |

[类型化更新](../crates/dtnext-shard/src/update.rs)通过 `PlayerUpdate::bind` 组合命令、规则和回包函数。规则通过 `PlayerEdit` 修改候选态，回包函数接收领域结果和 delta 字节。仅组装命令的端点可用 [player_commands!](../crates/dtnext-net/src/bindings.rs)，特殊校验和多阶段调用保留专用适配。接入步骤见[修改一个端点](data/03-protocol.md#修改一个端点)。

- [烟花委托](../crates/dtnext-rules/src/activities/side_story/act38side.rs)在同一候选态校验拼图、首次发奖、清除提示并结算勋章。[完成标记](../crates/dtnext-rules/src/activities/side_story/act38side/progress.rs)防止重复发奖，重复提交正确解法返回空奖励，回包保留 `charGet: null`。
- [普通商店](../crates/dtnext-rules/src/economy/shop_buy/purchase.rs)和[模板商店](../crates/dtnext-rules/src/economy/template_shop.rs)一次提交扣款、发货和限购变化。零元限领、票券兑换和开发模式直购走[普通提交](../crates/dtnext-shard/src/update/shop.rs)。现金商品和付费礼包按本账号同商品的[已付订单](../crates/dtnext-shard/src/pay.rs)发货，停售后仍可领取。发货和收据展示分别记录。
- [支付回调](../crates/dtnext-net/src/server/external_pay/mod.rs)按订单号选分片，`ExternalPayCommand::try_execute` 投递[支付任务](../crates/dtnext-shard/src/player_ops/pay.rs)。账号取自订单，跳过玩家周期准备。[邮件领取](../crates/dtnext-shard/src/mail.rs)与支付发货均在同库事务中提交状态和收据，已领邮件返回空奖励。

[分片线程](../crates/dtnext-shard/src/runtime.rs)串行处理玩家任务、管理控制队列、维护和关停。两个队列均可唤醒空闲分片；优先检查玩家请求，卫戍房间和奇象交换的恢复共用单调时钟期限，每次处理玩家任务后也检查是否到期，持续有流量时仍能推进。[全量与基建同步](../crates/dtnext-shard/src/player_ops/sync.rs)复用共享字节和 gzip 缓存，可交给[后台队列](../crates/dtnext-shard/src/response_gzip.rs)压缩并回复。

### 跨领域与跨玩家操作

- [普通战斗](../crates/dtnext-rules/src/combat/battle/activity.rs)扣费前冻结活动输入。[愚人号](../crates/dtnext-rules/src/activities/side_story/act17side/battle.rs)记录期次和组件，[众生行记](../crates/dtnext-rules/src/activities/side_story/act42side.rs)记录期次和订单，无订单凭证时按开战时间还原期次。各活动依次调整掉落，到账后在同一候选态更新进度和推送。
- [游戏端](../crates/dtnext-net/src/server/social.rs)和[管理端](../crates/dtnext-bin/src/management/backend/friends.rs)分别鉴权，共用[好友关系写入者](../crates/dtnext-social/src/lib.rs)提交双方关系。管理名单通过分片控制通道读取昵称。
- [联机结算](../crates/dtnext-match/src/outbox.rs)和[双人交换](../crates/dtnext-shard/src/arkhub/exchange.rs)由协调方保留冻结结果或持久化决定。各玩家分片提交状态与防重记录，确认后清理待办，重启续投未确认项。奇象交换预留和存档替换在同一把锁下按 UID 互斥。存档导入及备份恢复先核对卫戍房间提交，再取得奇象替换占位并持有至发布完成。缺少奇象内容时仍读取已有交换库以保护待办，待内容恢复后再投递。

旧版多人模式的大厅由独立线程持有。HTTP、TCP、定时推进和结算确认经有界队列串行处理，连接在加入前预留断线清理容量。启用持久化时，检查点写入成功后才发布消息，失败则停止大厅处理。玩家结算仍异步投递给所属分片。

## 3. 请求生命周期

1. 网络层按契约鉴权并解析请求，再投递到玩家所属分片。`execute` 异步等待有界队列容量。卫戍 TCP 用 `enqueue_operation` 在同一截止时间内分别等待入队和回执。ArkHub 交换用 `try_execute` 区分队列拒收与受理后丢失回执。基建同步、制造、贸易与回收共用基建命令。[基建路由](../crates/dtnext-net/src/server/building.rs) · [基建命令](../crates/dtnext-shard/src/player_ops/building/commands.rs)
2. 分片按需物化玩家并执行周期策略。[候选态](../crates/dtnext-shard/src/player.rs)通过 `fork_request` 创建。规则或回包编码失败时丢弃候选态，已独立提交的前置刷新仍有效。
3. [提交入口](../crates/dtnext-shard/src/commit.rs)按实际分区变化追加 DTL3。普通追加用 `Flush`，同步落盘用 `Sync`。操作声明是否允许内存模式。写入或同步失败时停用故障写入端，保留已发布状态。本次追加只有截回原文件尾并同步成功后才可确认未提交。回滚未获确认时返回结果未知，存档导入使用 `ADMIN_SAVE_OUTCOME_UNKNOWN`，恢复后核对再决定是否重试。成功后发布状态与缓存，再交付回包。只消费待发增量时仍发布消费结果，可跳过空 WAL。社交命令和危机合约归档使用 `commit_required_request`，存在变更时必须有日志。社交命令在候选态生成增量字段，网络层直接用这些字节组装响应。
4. 账号全量、在线状态与推送同步共用[推送汇集与提交](../crates/dtnext-shard/src/sync.rs)。分片在请求候选态收集各入口对应的通知。三个入口都读取报纸解锁，全量和推送同步还读取基建、保全及系统通知。分片编码响应，再将本次分区变更写入 WAL 并发布。编码或 WAL 失败可重取待发通知。普通与集成战略助战按请求玩家串行刷新，成功获取并组装候选后才推进冷却与轮换。候选共用有序账号目录，启动从分片库和 WAL 恢复，物化、导入及内存模式淘汰即时更新；只有成员变化后才重建共享快照。候选轮换仍按原来的全局顺序，陌生人先按索引截取，不为每次查询扫描分片库。见[玩家响应](../crates/dtnext-shard/src/player)。

队列拒收表示未受理，入队后丢失回执则结果待确认。可重复购买且无请求级收据的商品应先查订单或同步状态，直接重试可能再次扣款。GET、POST 分发与请求限制见[请求体与路由](data/03-protocol.md#请求体与路由)。

路由表按路径与 HTTP 方法排序，精确二分查找；已注册和已实现的判定不变。没有轮转或写入的商店查询直接借用玩家状态，只在生成响应时复制可见的商品项；可能触发轮转的分支仍走原候选态和 WAL。同步中的角色模板通知仅按存档顺序读取需要的字符串字段，不展开整个干员列表。

## 4. 玩家状态与 JSON 投影

`PlayerState` 保留实际 JSON 形状和未知字段，区分缺失字段与显式 null，共享原始分区字节，按需解析。准备态按分区写时复制。状态修改走 `dtnext-state` 接口，同时维护 delta、投影缓存和独立的持久化脏位。钱包、顶层库存与 `dungeon.stages` 使用类型化写入；整分区恢复只在持久化、种子和明确的数据修复边界使用。`dnExt` 保存服务端扩展，从客户端全量和 delta 中排除。见[玩家状态](data/02-player-state.md)。

基建响应按业务秒和状态版本复用。全量同步在规则刷新后检查公开状态标记，公开分区的写入和删除必须使标记失效。单独修改 `dnExt` 仍推进持久化所用的状态版本，保留公开标记。无推送且标记相同时，跨秒可复用 gzip 中的用户数据，重写时间戳前缀和校验尾部。含推送的全量响应不进入缓存。

账号同步只复用输入未变的计算。回溯活动和轨迹清单跟随内容包实例缓存。分片只记住无变更的回溯检查，内容包、`retro` 分区、`dnExt.retro` 或 `dnExt.act9d0.participated` 对象变化、时间早于检查时刻、跨游戏周或到达下一次活动或轨迹开放时间时重新计算。签到领取始终独立检查。分区标记按槽树或原始字节及范围比较，嵌套对象标记按槽树节点比较，两者均不参与持久化。

黑流树海只复用上次未产生状态变更的局外进度检查结果。内容包实例、`rlv2` 或 `troop` 分区、`dnExt.rlv2` 对象变化，业务时间回退或到达下一次 `EnrollTime` 时重新检查。标记随候选态发布，压缩玩家内存时释放。

账号同步按需读取干员名册。仅依赖名册和内容包的勋章模板，在 `troop.chars` 对象与勋章定义实例都未变化时复用推导结果。活动临时覆盖参数时独立计算。完成时间、存档进度、奖励通知和集齐章仍按本次状态结算。缓存随候选态发布，在压缩玩家内存时释放，不写入存档。

卫戍协议先推进赛季，再核对棋池。仅当前一次核对没有改写阵容，且内容包、活动数据、活动与版本标识、干员名册和阵容对象均未变化时，才跳过棋池重算。对象标记使用弱引用，随候选态发布，不写入存档。房间、商店和直接操作棋池的请求继续执行各自的检查。

拥有数据的 JSON 文本解码统一走 [dtnext-json](../crates/dtnext-json/src/lib.rs)，由 Rust 移植版 `simd-json` 解析；PRTS 快照工具仍使用独立的官方 C++ simdjson。解码使用临时缓冲，不改抓包、验签或持久化可能复用的原始字节。超过 64 KiB 的类型化输入直接读入目标类型，避免同时构造 SIMD Tape 和整棵中间 JSON 树；动态 Value 的路径不变。涉及浮点舍入、部分转义、深度限制、类型及错误位置兼容时回退原解码器。序列化、`Value` 数据模型、正式签名解析及借用原片的路径继续使用 `serde_json`；浏览器、Lua 与脚本的原生 JSON 接口不接入这一 Rust 层。不能由选用 SIMD 推断整条路由响应变快。

## 5. 协议与契约生成

在 `contracts/endpoints/` 的相应文件维护端点，新增清单文件时将其路径加入 `contracts/endpoints.json` 的 `files` 数组。生成器校验各清单后生成路由表、输入解析、GET 与 POST 绑定分发以及响应编码。字段声明和修改步骤见[协议契约](data/03-protocol.md)。

## 6. 内容包与资源发布

构建期提取官方资源并生成 schema 和索引，运行期 mmap 读取 FBO 与索引，JSON 载荷按各自格式读取。启动时沿用所选发布在校验阶段打开的内容包，再叠加配置指定的自定义内容。资源发布 ID、内容包 hash 和客户端资源版本分别标识不同对象。见[内容包](data/01-tables.md)和[资源更新](resource-updates.md)。

## 7. 管理面与配置

`dtnext-config::Config` 定义配置，TOML 通过 `--config` 加载。本地业务配置首次导入前先校验待补缺的文件，公告、跑马灯与签到开关按文件内容更新。这批变更在同一个配置库事务中提交。管理面使用独立监听、线程和凭据，经分片控制通道读取玩家状态。管理 CLI 归入管理面包，只作为回环 HTTP 客户端，不链接游戏网络、分片或数据库。新增运营写命令经分片执行并记录 WAL。见[管理面约束](gui-design.md)。

## 8. 持久化：日志即事实

- UID 路由取决于分片数。启动核对[分片布局](../crates/dtnext-shard/src/router/layout.rs)、已有基线集合与玩家归属，包含合法的空分片库。预检读取可见元数据和应用 WAL，redb 修复或 SQLite 内部 WAL 恢复后再核对实际玩家目录；不自动迁移、合并或覆盖错位分片。见[配置与备份](configuration.md)。
- 配置 `log_dir` 后，玩家状态库与应用日志各有格式边界；redb 和 SQLite 共用玩家分区接口。启动先只读核对格式标记、数据库结构和应用 WAL 帧格式。旧格式不迁移、不改写，也不当作空档。离线快照读取和正常物化使用同一行解码器。
- 钱包、顶层库存与待结算战斗数据在库内采用各自的版本化投影；其他分区也有明确的行版本。客户端全量、增量与人工 JSON 导入、导出仍走原有 JSON 边界，不能把磁盘行直接发给客户端。
- 玩家写操作在候选态执行。应用 WAL 使用 `DTL3` 帧和版本化结果。首次物化的玩家先记录初始化快照，其后记录变更分区。恢复只应用快照和分区结果，不调用当前规则、不重抽随机数、不查询当前内容包，也不从当前种子补旧局。旧帧与未知版本不进入恢复。普通追加和强制落盘保持各提交入口指定的耐久级别。写入玩家基线（包括逐出、收据与恢复）或推进检查点前，先同步尚未落盘的应用 WAL；同一日志尾只需同步一次。冷启续写前也同步未被检查点覆盖的旧段。
- 持久化分片在种子和内容包固定的生命周期内，可复用一份已校验的建档快照。仅无存档且无待恢复日志的账号可用。每次独立编码 `status.uid`，种子原 UID 本人单独修复，避免生成多余的原值备份。若初始化引入其他账号相关数据、时间或随机结果，须同步调整模板边界。
- 分区比较跳过共享的槽树。对象写入和 WAL 分区筛选共用有序槽值比较，保留规则可观察的键序、值类型与浮点位模式。变更视图持有候选态的分区根，生成客户端 delta 不影响视图。分片复用 JSON 和 LZ4 缓冲区，按存档键序写入已规范化的字段名前缀和简单值。含转义的字符串、非规范数字和非空数组按 JSON 值重新编码，不能直接拼接原始分区。钱包与库存沿用恢复校验，编码时计入外层容器和数组的嵌套深度。分区解析或编码失败时不追加日志、不发布状态。
- DTL3 帧内的结果可为 JSON 原文或 `LZ4\0`、小端 u32 原文长度和 LZ4 块。仅在压缩后连同头部更小且原文大小处于编码器限定范围内时压缩。两种缓冲区都按 UID 字节数预留帧头，存储层原地补齐后整帧追加。当前帧标识为 `DTL3HDR1`。44 字节固定头包含 UID 和实际载荷各自的 CRC32，末尾的 CRC32 校验前 40 字节。先验证固定头再使用长度，分别核对 UID 和载荷。压缩判定排除预留区。预检与恢复共用长度检查、解压和结果解码。含旧帧的日志不能直接续写，按[生产切换说明](operations/production.md#检查与切换)隔离旧数据。
- Windows 上持续增长的 WAL 段按需预留磁盘空间。预留只调整物理分配量，逻辑文件尾仍由追加写入推进。预留失败时该段继续普通追加，写入与刷盘的失败处理保持不变。
- 从检查点验证连续序号及完整帧校验，按玩家惰性恢复。只接受规范的 `wal-<起始序号>.log` 普通文件。逐出与增量快照可使玩家基线领先于分片检查点；若最高玩家基线超过检查点与完整日志能确认的下一序号，启动在裁尾、回收及续写前拒绝恢复，须还原一致备份。快照按脏分区写入，同批覆盖序号落盘后才回收已覆盖的日志；未覆盖部分和原始坏日志均不当作成功。见 [应用帧](../crates/dtnext-store/src/wal.rs)、[分片快照](../crates/dtnext-shard/src/storage.rs)、[结果编解码](../crates/dtnext-shard/src/partition_wal.rs)。
- 写入前检查完整结果帧的 JSON 嵌套深度。启动预检顺序读取并校验每一帧，取得状态库检查点后建立待恢复索引。全部分片完成恢复范围与实际玩家归属校验后，才允许裁剪末段尾部的半帧、开新段或回收已覆盖段。非末段半帧和校验错误一律拒绝恢复；数据库自身的修复和内部日志恢复不在此边界内。物化时按玩家基线解码尾部结果，遇到缺失的初始快照或非法分区即丢弃整份候选态，并保留待恢复记录。
- 正常关停会等待全部分片退出。最终快照失败时仍尝试同步并关闭 WAL，任一分片失败都会使进程以非零状态退出。未配置 `log_dir` 时可以在内存中建档、刷新周期和进行普通作战，退出后进度不保留。跨玩家收据仍需持久化。
- 邮件领取和付款发货可在所属分片库内一次提交玩家变更与业务收据。跨分片交换和联机结算使用各自的提交决定或待发送队列，参与方按身份独立提交并防重；不宣称跨玩家的数据库事务。断线重连不能代替持久化收据。见 [邮件](../crates/dtnext-shard/src/mail.rs)、[订单](../crates/dtnext-shard/src/pay.rs)、[交换提交](../crates/dtnext-shard/src/arkhub/exchange.rs) 和 [多人待发送队列](../crates/dtnext-match/src/outbox.rs)。

战斗的共用部分按职责集中：[战报解析与统计投影](../crates/dtnext-rules-core/src/report.rs) 归规则层，[普通关卡事务](../crates/dtnext-shard/src/quest_battle.rs) 和 [战役、密录、回放及训练接线](../crates/dtnext-shard/src/combat.rs) 归分片，[战斗请求辅助](../crates/dtnext-net/src/server/handlers/battle_support.rs) 归接入层。共用解析和回包不合并各玩法的开战条件、失败返还、奖励或重放记录。

## 9. 规则层

分片通过 [dtnext-rules](../crates/dtnext-rules/src/lib.rs) 调用规则。包内按源码依赖从下到上依次为基建、账号、多人玩法、限时活动、经济、进度。关卡战斗、独立模式和集成战略入口并列在上层。各域只直接引用下层规则，需要反向触发结算时通过小接口同步调用。接口实现在当前候选态上运行，调用顺序由业务入口决定。

[社交收件](../crates/dtnext-rules/src/social_events.rs)、[联锁竞赛开战和结算](../crates/dtnext-rules/src/interlock.rs)及[测试服存档构造](../crates/dtnext-rules/src/version_test_save.rs)在各域之外组合规则。各域可以写入[玩家历程回执](../crates/dtnext-rules/src/journey_receipts.rs)和[推送队列](../crates/dtnext-rules/src/system_push.rs)。[推送刷新](../crates/dtnext-rules/src/push_refresh.rs)负责跨域检查新解锁内容和提取待发消息。

| 规则包 | 具体边界 |
|---|---|
| [dtnext-rules-core](../crates/dtnext-rules-core/src/lib.rs) | 共享错误和奖励类型、时间边界、确定性随机数、[共用表键](../crates/dtnext-rules-core/src/tables.rs)、战报解析、[编队槽位解析](../crates/dtnext-rules-core/src/squad.rs)、干员数据查询及 `dnExt` 访问。共用的状态变更包括物品扣款、干员养成、信赖、任务推进、勋章累计和回流进度。玩法负责校验编队资格、选择抽样方式与种子。奖励的实际发放、[业务存档迁移](../crates/dtnext-rules/src/extension_migration.rs)留在上层。 |
| [dtnext-rules-base](../crates/dtnext-rules-base/src/lib.rs) | 基建设施、技能、房间速度、心情、[时间推进](../crates/dtnext-rules-base/src/accrue/elapsed.rs)、换班和产出结算。需要跨领域发奖的回收操作由[服务端入口](../crates/dtnext-rules/src/base/recycle.rs)传入发奖逻辑。 |
| [dtnext-rules-rlv2](../crates/dtnext-rules-rlv2/src/rlv2.rs) | 集成战略各阶段及主题规则。[入口](../crates/dtnext-rules/src/rlv2.rs)将内容包与奖励、收集活动、勋章和任务操作一起传入。跨域操作同步使用当前候选玩家，失败随本次操作丢弃。 |

两个玩法包都依赖公共规则，互不依赖，也不引用上层 `dtnext-rules`。分片仍独占玩家并负责提交。只读进度查询供勋章和存档工具共用，新增主题时由玩法包提供对应查询。

读取奖励、合并回执和计算复刻补偿直接使用[公共奖励规则](../crates/dtnext-rules-core/src/reward.rs)。[发奖入口](../crates/dtnext-rules/src/economy/grant.rs)按顺序处理活动专属奖励、干员、收藏包和[普通物品](../crates/dtnext-rules/src/economy/grant/standard.rs)。只有活动未接管时才继续分发，活动拒绝或返回空明细均视为已处理。干员入职产生的信物和凭证直接记入背包或钱包。

基建、账号、多人玩法和活动通过 [RewardGrants](../crates/dtnext-rules/src/rewards.rs) 在当前候选态上同步发奖，按需取得单件入账结果、合并明细或干员获取回执。活动专属的消耗品、潜能和形艺特辑礼包由 [ActivityRewards](../crates/dtnext-rules/src/activities/shared/rewards.rs) 提供。经济域实现这两个接口，在[分发活动物品](../crates/dtnext-rules/src/economy/grant/activity.rs)时调用各玩法的积分和货币规则。批量发奖优先尝试首期卫戍协议积分，单件和批量入口都处理协作积分。联锁竞赛保留独立的分发顺序。

回归新闻和卫戍协议常驻商店通过 [ShopPreview](../crates/dtnext-rules/src/shop_goods.rs) 只读查询商品目录。卫戍商店自行处理主题和表情套组，其余商品通过 `ShopRewards` 逐件发放，保留模板商店的专属回执。回归活动通过 `ReturnPity` 重置回归池保底。[回归资格与礼包窗口](../crates/dtnext-rules-core/src/backflow.rs)、[理智与礼包展开](../crates/dtnext-rules-core/src/item.rs)及[消耗品实例](../crates/dtnext-rules-core/src/item/consumable.rs)由公共规则维护。

[任务索引](../crates/dtnext-rules-core/src/mission.rs)随内容包缓存定义、类型化模板、递增目标链、按桶分组的解锁候选及各周常任务组成员。业务入口提交编队、理智或招募等事实，公共执行器按模板与任务 ID 顺序从候选玩家读取激活状态和前置条件。活动独有的模板仍由活动解析。事件返回增量、战报累计量、最高值或技能等级，由 `ProgressUpdate` 统一归并，实际写入才计作变更。同步与解锁回算沿用最高值规则。普通累计达标后停计，连续档位保留后继所需的累计量，战报可保留超额值。独立活动计数由所属玩法维护。

[任务生命周期](../crates/dtnext-rules/src/progression/mission_progress.rs)负责周期切换、播种和解锁。周中只处理跨过边界的周常组，保留当周点数、档位和其他组的进度；普通周常播种和领取核对同一任务组窗口，兑换另查奖励组窗口。GUIDE 组领取后按前置组索引播种后继。内容包 `bd79885` 的 `weekly_g_7` 有 32 项，与 [PRTS 任务列表 r457423](https://prts.wiki/index.php?title=任务列表&oldid=457423#周常任务)对应。作战 `CostAp` 在[结算](../crates/dtnext-rules/src/combat/battle.rs)时按退款后的净消耗推进，计入结算周期。[PRTS 理智 r410557](https://prts.wiki/w/理智?oldid=410557)未说明跨周任务归属，此处采用本服结算口径。

[公共领取判定](../crates/dtnext-rules-core/src/mission/execution.rs)从存档状态、前置、窗口与目标派生 `MissionStatus`；普通、活动通用和特勤领取共用判定骨架，业务各自决定活动开放、干员归属、实发奖励等规则。客户端仍使用原有的三种状态。[领奖入口](../crates/dtnext-rules/src/progression/mission/claims.rs)区分周期点数单领与批量兑换。显式列表逐项隔离失败，按类型一键领取保留逐桶和字典序，只复用未发生变化的桶键；每轮仍重验资格，直至没有新增领取。不只遍历显式后继，因为发奖和播种也能改变可领取的任务。发奖、里程碑与解锁写入同一候选态，由[分片](../crates/dtnext-shard/src/commit.rs)提交实际变更。

[活动任务](../crates/dtnext-rules/src/activities/missions.rs)按期次计算进度、判定领奖窗口并选择奖励。[活动任务领取](../crates/dtnext-rules/src/progression/mission/activity_claims.rs)按入口处理重复 ID、发奖、联动勋章和生成回执。[活动勋章](../crates/dtnext-rules/src/activities/shared/medals.rs)提供期次、模板条件和战报判定，[勋章进度](../crates/dtnext-rules/src/progression/medal_progress.rs)负责累计、缓存和达成写回。

账号通过 [AccountProgress](../crates/dtnext-rules/src/account_events.rs) 通知干员获取、养成、助战编队和签到变更。[进度域](../crates/dtnext-rules/src/progression/account.rs)区分普通养成和直升券，按事件依次推进任务与收集记录。基建分享和访客收件归入[账号社交](../crates/dtnext-rules/src/account/building_events.rs)，宿舍舒适度通过[公共任务事件](../crates/dtnext-rules-core/src/mission/events.rs)回算。

活动域定义 `BattleMissions` 和 `ActivityMedals` 接口，进度域为候选玩家 `PlayerState` 实现这两个接口。专属战斗推进通用任务、首次获得配件计数和活动领奖结算均在原调用点同步完成，需要推送的勋章随当次回执返回。跨域共用的回溯、故事集关卡和活动窗口查询放在[公共活动规则](../crates/dtnext-rules-core/src/activity.rs)。引航者试炼与任务领取共用[赛季数据、试炼经验和遏制单元解锁规则](../crates/dtnext-rules-core/src/activity/boss_rush.rs)。

联锁竞赛和协作模式在各自的 `missions.rs` 中处理任务刷新、战报累计与领取条件。[任务入口](../crates/dtnext-rules/src/progression/mission/activity_claims.rs)按玩法分派领取请求，和多人玩法共用[领取范围与回执类型](../crates/dtnext-rules-core/src/mission.rs)。卫戍协议各期独立判定模板和目标值，共用[勋章写入与集齐处理](../crates/dtnext-rules/src/multiplayer/autochess/medals.rs)。

活动、多人玩法和经济域通过 [MedalEvents](../crates/dtnext-rules/src/medal_events.rs) 同步结算战报、未分组勋章、勋章组、公开招募和商店消费。[进度域](../crates/dtnext-rules/src/progression/medal_progress/scope.rs)在同一候选态上返回本次达成的勋章 ID，调用方按原协议写入回执或加入推送队列。

公开招募完成后先推进任务，再累计招募次数并返回本次达成的勋章。模板商店在扣款和余额同步后记录实际消费，缺少内容包时保留计数，留待后续刷新。[故事集货币规则](../crates/dtnext-rules-core/src/activity/story_collection.rs)统一识别代币、校验商店开放条件并同步钱包。故事集商店先结算消费勋章，再按通过校验的活动 ID 结算未分组勋章。

静态配置由分片从配置库装入 `ConfigBlobs`，规则借用内存字节解析。规则层不做 IO、不直接读取系统时钟，影响结果的遍历保持确定顺序。新增写操作经分片的候选态提交；业务标识仅供诊断，恢复不根据标识重新执行规则。

[公共关卡规则](../crates/dtnext-rules-core/src/stage.rs)解析关卡配置、掉落条目和前置条件，按内容包保存[解锁索引](../crates/dtnext-rules-core/src/stage/unlock.rs)。[活动关卡](../crates/dtnext-rules/src/activities/shared/stages.rs)按业务时间选取限时或常驻记录，应用期次覆盖并判断玩家准入。活动刷新直接使用这些规则。普通战斗与剧情通关共用[关卡进度](../crates/dtnext-rules/src/combat/stage_progress.rs)，先推进主线推荐，再按[活动解锁条件](../crates/dtnext-rules/src/activities/shared/stages/unlock.rs)补建本关的直接后继。

[普通开战](../crates/dtnext-rules/src/combat/battle/start/activity.rs)在扣费前校验专属入口和编队，冻结活动输入。[战后结算](../crates/dtnext-rules/src/combat/battle/activity.rs)读取开战凭证，分别处理战报、失败返还、解锁前后进度、逐轮掉落、信赖与入账后的活动更新。活动只接收本阶段所需的编队、战报和实际奖励等数据。战斗勋章的计数与授予归入[战斗勋章](../crates/dtnext-rules/src/progression/medal_progress/battle.rs)。

### 基建

分片协调业务时间、内容包、WAL 和下次事件时间。实时同步调用 `tick_elapsed`。版本开关由[激活表](../crates/dtnext-rules-base/src/building_timeline/activation.rs)统一声明；先读全部启用条件，再按原顺序在时间推进前后执行，最后按需重算技能投影。规则按业务秒分段，首次接管导入档沿用房间基线，之后先以旧速率结算到变化边界，再重新计算技能。`dnExt.building.elapsedThrough` 防止重复或逆序结算。制造与贸易的 10 条[计时命令](../crates/dtnext-shard/src/building/timed.rs)共用候选态提交。独立基建同步以 `OP_BUILDING_ELAPSED_RECYCLE` 标识本次操作，将实际变更分区追加到 DTL3 后发布。见[共享基建时钟](../crates/dtnext-rules-base/src/building_timeline.rs)、[时间推进](../crates/dtnext-rules-base/src/accrue/elapsed.rs)。旧格式实例的处置见[生产切换说明](operations/production.md#检查与切换)。

客户端[响应适配](../crates/dtnext-shard/src/player/building.rs)按制造、贸易、设施、人员、加工、社交和专精划分，共用结算前的时间推进。制造收取、换配方和取消按实际收取的产物更新任务、勋章与工作日志。贸易的三种交付入口共用逐单回执，统计只消费成功交付的订单。

`building_skills.rs` 负责技能解析、档位与作用域，效果在各设施规则中计算。资源点先汇总原始产出，再按无环依赖派生新点数并保留来源。信赖气泡模式启用后，进驻气泡每日 04:00 生成，副手和活动室气泡每日 04:00、16:00 生成。版本差异、字段投影和概率的证据边界见[基建技能审计](audit/building-skills-2026-11-22.md)和[版本定义](../crates/dtnext-rules-base/src/building_timeline/activation.rs)。源码见[技能解析](../crates/dtnext-rules-base/src/building_skills.rs)与[资源点](../crates/dtnext-rules-base/src/resource_points.rs)。

基建资源点可以从已解析的在岗技能或存档收集，人员分组、原始产出和技能转化共用同一套计算。按 PC 2.7.91 的设施类型，工作成员统计排除宿舍、活动室、走廊和电梯。PRTS 将舱室、走廊及电梯间区分为三种区域，只有舱室可以建造功能设施。[资源点实现](../crates/dtnext-rules-base/src/resource_points.rs) · [PRTS 罗德岛基建 r440697](https://prts.wiki/w/罗德岛基建?oldid=440697)

### 常驻玩法

| 玩法 | 状态与执行入口 |
| --- | --- |
| 连续代理 | 2024 年国服协议通过 `battleType=1` 开始连续作战；当前服务端接受 2 至 10 场。通关 TR-6 后，可在支持代理的已三星关卡使用。开战扣不可退的理智，通关时扣余款。续战复用单场结算并创建下一张凭证，每场的奖励和进度即时入账。终局汇总已结算奖励。当前场次、历史奖励和最近的重试回执保存在 `dnExt.battle.pendingBattle.continuous`，与玩家分区同批写入 WAL。见[连战规则](../crates/dtnext-rules/src/combat/battle/continuous.rs)及[初版官宣](https://ak.hypergryph.com/news/2023105399.html)。 |
| 隐秘战线与尘封密室 | 通关 14-5 和 14-23 分别开放两套玩法。战线在 `mainline.explore` 保存小队、在局决策、历史、继承和 27 项任务。密室在 `mainline.charVoiceRecord` 保存入场及五条留言的领奖状态，首次进入发放魔王。EG-6 读取关卡表的特殊条件，记录自有阿米娅的两次三星通关和 14-23 的剧情进度，领取地图源石后可播放。战线任务、EP14 战斗和剧情通关可解锁留言。进度与奖励随玩家分区提交，限时开放与常驻共用存档。见[规则入口](../crates/dtnext-rules/src/combat/fifth_anniv.rs)、[隐秘战线](https://prts.wiki/w/关卡一览/主题曲/隐秘战线)和[尘封密室](https://prts.wiki/w/关卡一览/主题曲/尘封密室)。 |
| 集成战略 | 分片通过 `rlv2` 执行集成战略的实时规则。开局、探索、战斗、特殊区域和结算各自管理生命周期。通用阶段模块位于规则门面下：开局投影见 `opening`，场景与选项见 `scene`，内容表读取、抽样和背包状态写入分别见 `content`、`random` 和 `inventory`；主题专属规则按 RL01–RL06 分别归入 `phantom`、`caerula`、`sami`、`sarkaz`、`jiyuan` 和 `blackstream`，地图生成仍由 `rlv2_map` 负责。客户端状态写入 `current` 与 `outer`，随机状态和探索控制信息留在 `dnExt`。见 [规则门面](../crates/dtnext-rules-rlv2/src/rlv2.rs)、[局外与黑流树海](research/rlv2-meta-flow.md)、[区域与零件](research/rlv2-zone-reward.md)、[商店与应急助力](research/rlv2-shop-data.md)。 |
| 傀影与猩红孤钻 | RL01 复用 `/rlv2` 的开局、移动、战斗、商店和结算请求。地图按层生成，事件和已取得的路线藏品决定第五层首领、是否续行和第六层首领。开局、分队、深入调查目标及幕后筹备读取主题内容包。分片根据战报结算，并将已确定的分区结果写入 WAL。盲目节点真值、未领取剧目的真实 ID 及本局投资故障放在 `dnExt`。规则按重返古堡更新后的国服口径，事件基准权重和投资故障概率采用本地取值。[规则与数值](https://prts.wiki/w/傀影与猩红孤钻) · [重返古堡公告](https://ak.hypergryph.com/news/8506) |
| 岁的界园志异 | 主地图、岁兽残识和五条结局沿用集成战略节点、待处理事件和战斗结算流程。钱盒、投钱、岁时、残识节点与局外进度按客户端结构投影。重投次数、事件检定、筹谋后续事件、残识返回点、祸乱战斗种子和累计动作快照及挑战计数留在 `dnExt`。投钱确认、开局和区域切换保存各自的分区结果，战斗结算记录本次动作快照及所需计数。见[界园规则与证据](research/rlv2-meta-flow.md#rl05-界园志异)。 |
| 保全派驻 | `tower` 投影对局与赛季，`dnExt.tower` 保存战斗凭证、待入库报酬和独立的无助战纪录。规则按对局、编队与奖励组织，分片通过检查式分区 WAL 原子提交状态和物品，重放恢复已生成的候选与发放结果。见[保全派驻](research/tower-spec.md)。 |
| 卫戍协议 | 个人局固定开局内容包并将局内状态保存在所属分片的 `dnExt`。入队、换房、排队切单人和结算确认等跨库操作，先在房间库暂存房间、成员与匹配索引的实际变更，再将提交序号和玩家变更同步写入玩家 WAL。房间库按玩家回执原子发布或丢弃暂存变更。日志结果不明时暂停相关房间写入，在分片启动、空闲或玩家下次请求时恢复。HTTP 与独立 TCP 处理契约和投递。见[卫戍协议专题](research/stronghold-spec.md)。 |
| 2024 首期卫戍协议 | `AUTOCHESS_VERIFY1` 由玩家分片串行处理对局、好友助战快照和领奖。旧客户端从活动分区读取对局投影，服务端校验和重试所需的数据保存在 `dnExt.autochessVerify1`。局内变化与结算通过通用分区 WAL 提交。见[首期卫戍协议](research/stronghold-spec.md#2024-首期卫戍协议)。 |
| 公开招募 | 进入公招页时同步槽位。通关 0-2 开放前两格，办公室完工至 2、3 级分别开放第三、四格。新槽使用内容包生成首组标签，并由分片把实际槽位和标签写入 WAL。刷新标签前先结算办公室。解锁条件按 2.8.01 客户端内容和 PRTS 核对。[招募规则](../crates/dtnext-rules/src/economy/recruit.rs) · [公开招募 r430506](https://prts.wiki/w/公开招募?oldid=430506) · [办公室](https://prts.wiki/w/办公室) |

RL01 战斗开场通过 `BATTLE.unKeepBuff` 启用客户端原生效果。PC 2.7.91 热更的 36 个常规关卡资产均预置 `extra` 敌人组，猩红《赫里亚之辉》和怒想症按内容表在紧急作战共享该组，敌人和出场路线由关卡配置决定。同期说明将怒想症写为紧急作战，PRTS 的附注另列普通作战，尚无普通作战的官服回包证实。慎敏症使用原生随时间叠攻击的预制体，慎存症给敌我单位附加出场冻结，生存幻觉使用原生持续伤害预制体。偏敏症将战斗与宝箱所得的源石锭加倍，仍按实际失去的目标生命扣除源石锭。[猩红珍藏](https://prts.wiki/w/傀影与猩红孤钻/猩红珍藏) · [追加敌人路线修正公告](https://ak.hypergryph.com/news/5136)

萨卡兹的无终奇语（`rogue_4`）按 PC 2.7.71 协议、2.7.91 内容包和 2025-01-20 国服抓包接入。思绪按实例保存，解读先消耗两缕思绪并生成可领取的候选，领奖后可继续解读。地图共用探索和战斗入口，剧情分支负责五个结局及诡谲断章，历史重构与印象重建分别维护局外成长和节点效果。讲述者、深入探索、委托与勋章在既有结算流程入账。服务端随机与计数留在 `dnExt`。六个 RL04 写端点通过检查式分区 WAL 保存已经确定的结果。[国服首开公告](https://ak.hypergryph.com/news/8635) · [国服拓展二公告](https://ak.hypergryph.com/news/0735)

年代以离开节点为结算点，统一维护持续步数、档案和事件推送。年代、藏品改变负荷时按内容包基础值重算未使用思绪。刷新节点读取 `RollNodeData` 和藏品黑板，得偿所愿将候选和全选奖励写入事件，战斗结算使用从战报提取的宝箱、年代之刺与漏怪统计。繁荣的宝箱概率倍率暂用 2，结绳线头暂用 10 个百分点加成，哲学的节点失效和额外解读失败率分别暂用 5/10/15%，普通解读失败率暂用 5%，固化后暂用 2%。自然年代基础率沿用 30%，同阶段候选采用等权。魔王禁撤与悖论外观使用 PC 2.7.71 的印痕标记和动态能力。[PRTS 年代追忆](https://prts.wiki/w/萨卡兹的无终奇语/巫仪档案库) · [PRTS 想象实体图鉴](https://prts.wiki/w/萨卡兹的无终奇语/想象实体图鉴)

抽样使用去重的 14 份货架、23 场战斗和 24 次解读。货架的 87 件藏品按 `NORMAL`、`RARE`、`SUPER_RARE` 的 32/20/35 次观测分档。战斗按节点抽取思绪数量、构想和同组藏品选项，内容包内的合格藏品保留基础权重。解读先应用固定公式或分队配方覆盖，再按配方概率与对应候选档抽取，稀有奖励的 30 个藏品选项中有 12 件 `RARE`、18 件 `SUPER_RARE`。高级解读池缺独立样本，等权抽取相应稀有度的合格项。样本权重适用于上述记录范围，未取证的权重为服务端估计。[战斗奖励样本](research/rlv2-battle-reward-gen.md) · [货架与价格样本](research/rlv2-shop-data.md)

萨卡兹的古地树实按内容包配置的次数，从未持有的候选中逐次等权发放。候选不足时发完剩余项，效果取本主题内容表。候选来源及其适用版本见[古地树实取证](research/lubiao-wiki.md#sarkaz-small-gift)。

PC 2.7.71/2.7.91 的败北保护由战前 `battle.isFailProtect` 提示，触发后在原藏品实例写 `used`，两件保护独立按获得顺序使用。PC 2.7.91 的战斗符文枚举不读取 `used`，因此实相的持续战斗符文仍有效。区域终点、领袖战与决斗不进入保护分支。主动退出沿用原结算，现有客户端提示不足以核实其国服行为。符合条件的败北先恢复一点目标生命，再让战利品与节点后续事件正常收尾，待传送目的地由 WAL 重放恢复。已在断章时保留当前位置。拱门按内容表映射进入复兴断章，在温暖余韵收尾后回到原节点。终结的实相进入无终安息，三段消失事件后的命运所指排入 `ro4_b_9`，结算为无迹可寻。断章使用客户端的游标、区域奖励与图鉴藏品增量。2025-01-20 的官服证据包含普通断章进出，以及持拱门败于 `ro4_b_8` 时直接结算的反例。保护实际触发的过渡待办仍需正例回包确认。[拱门与呼救](https://prts.wiki/w/拱门与呼救) · [终结的实相](https://prts.wiki/w/终结的实相) · [萨卡兹区域说明](https://prts.wiki/w/无终奇语)

好友邀请排序只投影明确请求的活动及公开的 `inBattle/battleExpire`。旧版卫戍协议·盟约读所属活动的联合房间日志，奇象巡展读网关正在进行的对战；申请人和昵称搜索不展示这些新字段，不返回房间 ID 或票据。

加工站房间刷新自基建计时 WAL v41 起投影晶体和异铁组的配方限定技能。现行 PC 的结算展示把 `costFormula.reduction` 加到基础 raw AP，`frate.rate` 先减去中性的 1 再转换为百分数；服务端从合成规则和实际配方派生这两项。不影响旧 WAL、实际合成判定或未证实的 `fFix` 客户端展示。

普通主线、支线与资源关的三星结算可用 `stage_drop_patterns_path` 指向 [企鹅物流国服逐局模式快照](https://penguin-stats.cn/PenguinStats/api/v2/result/pattern?server=CN&showAllPatterns=true)（数据来源：Penguin Statistics，CC BY-NC 4.0）。按开战时间选择样本窗，以每个模式的出现次数抽取整套材料数量，不把 API 未覆盖的概率重新摊到已上报的掉落。样本不足、过期、未覆盖或与当前内容包不匹配的部分仍走旧估算；非三星、活动特装掉落及首通规则不变。发放结果写入 WAL，重放不读取快照。资源文件不随仓库分发。

离线用 `dtnext --inspect-stage-drops <逐局快照> --package <内容包目录> --drop-stage main_00-01,main_01-07 --frozen-time <业务时间秒>` 核对。先按开战时间匹配左闭右开的样本窗口。窗口外显示 `outsideWindow`，窗口内不足 100 局显示 `insufficientSamples` 及局数，均回退到估算。离线检查可以单独读取小样本快照。对足量窗口统计可用次数 `usable`、未上报次数 `uncovered` 和无法匹配次数 `incompatible`，三者之和等于 `samples`。`failures` 按原因和物品分别统计不匹配的局数。同局不同原因可以重叠，不能加总为回退局数。`items` 分别统计上报模式与可用模式中的命中局数和物品总件数。同一局的多行同类物品合为一次命中。未上报部分未知，不能把覆盖比例解释为物品掉率。成功提交后，`stage drop coverage` 日志记录实际抽样和回退次数，另分未配置及无可用窗口。

干员养成、基建设施和专精的同一批材料按实际扣款位置合计后校验。龙门币合并检查钱包余额，其他材料按库存物品 ID 合并。重复费用溢出或余额不足时不提交，成功扣款沿用原有任务计数。

好友确认申请时分别读取双方的 `gamedata_const.BaseMaxFriendNum` 与当前会客室相位的 `building_data.MeetingData.Phases[].FriendSlotInc`；任一方满员会保留申请。未建会客室只用基础上限。见[国服扩容公告](https://ak.hypergryph.com/news/8571)。

可选时装回顾展目录配置在 `SkinGoodList.json`。 `gachaGoodList` 各行沿用原生展示字段，需明确 `currencyUnit=DIAMOND_SHD`、价格、开售与结束时间、限购次数、`gachaItemInfo.skins` 和按时装 ID 的正整数 `weights`；权重不发给客户端。仅从尚未拥有的池内抽取，全有时改发不失效的回顾入场券。 `reviewVoucherPeriods` 为 `[{startTs, skinIds, description}]`，使用最近已生效的一期校验指定凭证实例与白名单。未配置不出售，也不从普通服装目录推测兑换资格。见[官方回顾展规则](https://ak.hypergryph.com/news/5101.html)。

部署可在 TOML 的 `[survey_urls]` 下按问卷 ID 配置 HTTPS URL。未配置的 ID 仍拒绝；客户端直接打开配置的地址，服务端不附带 UID、令牌等玩家数据。未复原官服问卷服务。

常规月卡只认已付款订单，初始奖励取组合包目录，按游戏日续期 30 日（当前包剩余不超过 60 日可再买 30 日）。订单发货标记、奖励和有效期同一事务提交；当天已签到且此前无当天月卡时，支付确认回包补发当日奖励。服务不接收客户端自报付款状态。微信 Native 和支付宝电脑网站支付可按[外部支付部署说明](operations/external-pay.md)启用；默认关闭。

#### 收藏邮件详情

种子或导入邮箱可给普通收藏邮件附 `archiveExtra`（原生 `MailArchiveItemData`，`id` 必须与 `collectionId` 一致）。玩家实际读领后将详情随邮箱一并持久化，只通过 `/mailCollection/getList` 的 `extra` 发给本人；删除原邮件不会丢失详情。未配置不生成官服历史邮件。

#### 代理指挥与续战

国服 2024 年二连、三连、六连抓包用于核对 `/quest/battleContinue` 和普通 `battleFinish` 的响应。续战的可返理智为当前场可免的部分加未开战场次的费用。按 DT-7 二连样本，已有理智盾在开战时占用，成功后归还。连续代理的失败与主动放弃缺少同期回包，服务端按终止本串、保留已完成奖励处理。2025 年推出的代理指挥+使用 `battleType=2` 和 `multiple.battleTimes`：一次战报结算，三星且未接管时按所选倍数扣理智、独立抽样发奖；两星或接管按一场处理，战败或中途放弃不扣理智。与连续代理共用已解锁、关卡范围及开战时全部理智检查；多倍开战凭证和结算按分区写入 WAL，不改变旧连续代理的失败扣费规则。[连续代理前瞻](https://www.bilibili.com/read/cv27409411/) · [六周年公告](https://ak.hypergryph.com/news/3062) · [PRTS 代理指挥](https://prts.wiki/w/新人入门)

#### EP14 探索与档案

EP14 的探索和档案协议按 PC 2.7.91 声明及 2024 年国服状态核对。危机阈值、结局前置和任务奖励读取内容包。普通事件的属性需求、收益和概率在首节点有存档样本，缺少样本的选项按阶段拟合，路线图按本地种子生成。[五周年公告](https://ak.hypergryph.com/news/2024041632.html) · [EG-6 前置](https://prts.wiki/w/EG-6_慈悲遗愿)

### 生息演算·沙洲遗闻

`/sandboxPerm/sandboxV2/*` 按 PC 2.7.91 客户端声明和 2024 年 5 月国服抓包接入。主地图的区块、连接及开局配置取自同期抓包。素材、关卡、配方、成长条件、陌域和险途配置读取 `sandbox_perm_table`。世界规则推进决断、生息日、季节、量定、事件及任务，经营规则处理驻扎地、工坊、厨房和补给，战斗规则负责出击凭证、敌袭、陌域、战争浪潮、险途和环廊竞赛。 [沙洲遗闻](https://prts.wiki/w/沙洲遗闻) · [陌域](https://prts.wiki/w/沙洲遗闻/陌域) · [环廊源石虫庆典](https://prts.wiki/w/沙洲遗闻/环廊源石虫庆典?oldid=431193)

`sandboxPerm.template.SANDBOX_V2` 保存客户端可见的主题进度，`summary` 镜像生息日、季节和险途状态。`dnExt.sandboxV2` 保存读档快照、战斗凭证及竞赛记录。量定、陌域及奖励档发放的繁荣点数存入 `tshop`，模板商店根据在售档期的 `maxPrice`、历史购买和余额限制新增点数。分片在候选状态完成校验、规则、奖励和 delta 编码，使用 `DTL3` 记录实际变更分区后发布结果。恢复直接应用已记录的分区，保留当时的随机结果、取数版本和业务时间。 [规则入口](../crates/dtnext-rules/src/game_modes/sandbox_v2.rs)

三幕主线通过任务、关隘、指定首领与剧情敌袭推进，后段条件依据国服内容包和剧情链核对。读档同时恢复剧情校验记录和敌袭触发标记。第 25、60、100 日的固定敌袭、集结回补和流寇、窃贼条件按敌袭记录实现，常规敌袭的周期、随机起点与稀有掉落仍缺少同期回包。 [剧情链](https://prts.wiki/w/沙洲遗闻/剧情链) · [敌袭记录](https://prts.wiki/w/沙洲遗闻/敌袭记录)

陌域依据内容包的区块、距离、天气和关卡规则生成，地形限制房车出口数与邻接结构，核心目标决定关键区块和探访限时。固定图的坐标、连线和随机关卡权重仍使用本地重建规则。 [陌域](https://prts.wiki/w/陌域)

环廊开战响应通过 `skill.learned` 下发 23 项习得天赋的 Blackboard，原生物种特性继续由客户端单位资源提供。能力键和动作模板核对 PC 2.7.91 资源版本 `26-11-13-06-34-18-84612175` 的 `dynamicabilities` 和 `buff_template_holder`。公开资料未给出的中后段时间、恢复强度、部分范围和推拉力度使用本地参数，部分奖品数量仍为估算。 [环廊源石虫庆典](https://prts.wiki/w/沙洲遗闻/环廊源石虫庆典?oldid=431193)

### 生息演算·重启锚点

`/sandboxPerm/sandboxV3/*` 按 PC 客户端声明接入。主题存档关卡、模式、难度、区块邻接、商品、科技、配方和奖励取自 `sandbox_perm_table`。普通关卡沿固定区块开局，待开发区按可重放的随机序列从区块池拼图。外勤依次经过倾向选择、招募、建设、跨天日报、派遣和休整，达成总目标、未过当日指标或用完天数时进入局终结算。基地经营与外勤分开存储，建设元件、建设装置和统筹点数由结算写入主题存档，采购平台验收单写入 `tshop` 并沿用档期上限。计分和资源换算以 2026 年 5 月上线的规则及当前内容包为准。 [重启锚点](https://prts.wiki/w/重启锚点?oldid=444288) · [后勤部](https://prts.wiki/w/重启锚点/后勤部) · [餐食](https://prts.wiki/w/重启锚点/餐食?oldid=428070)

`sandboxPerm.template.SANDBOX_V3` 保存客户端投影，`summary` 镜像基地等级和在局状态。`dnExt.sandboxV3` 保存建设序号、当日战斗凭证、结算回执及按难度累计的领袖击杀。分片在同一候选状态应用消耗、发奖、勋章进度和 delta，使用 `DTL3` 记录实际变更分区。复登重开同一建设日复用战斗凭证，重复结算沿用已持久化的回执。 [规则入口](../crates/dtnext-rules/src/game_modes/sandbox_v3.rs)

基地布局以玩家手动摆放的建筑和已清理残骸保存。建造和升级按官方蓝图的地块范围、占地朝向、通道与交叉枢纽重算。补给车轨道需从出发站连到终点，渠道兼作道路。设施、动物和布局分别计分，能源按实际占地判定增幅范围，供给站、兽栏和农田的加成在下一次外勤开局时计入。待开发区结算将每个建设日取得的幸运掉落兑换为景观建筑。 [官方蓝图](https://ak.hypergryph.com/ra/relaunchanchor) · [后勤部](https://prts.wiki/w/重启锚点/后勤部) · [信息记录中心](https://prts.wiki/w/重启锚点/信息记录中心?oldid=441624)

基地第 9–12 级按内容表校验直行轨道、建造评分、RA-19 和两类建设货币。主支线来访、常驻和留声机进度随基地与外勤推进。PC 地图页在基地达到 `gameConst.highBgmBaseLevel` 后改播《荒原黎明》，当前配置为 10 级。服务端在升级和存档同步时补记留声机第 2 首。 [游戏内音乐](https://prts.wiki/w/音乐鉴赏/游戏内音乐一览#sys_sandbox_2_main2) · [主支线日志](https://prts.wiki/w/重启锚点/日志)

隐藏访客任务 `basenpcline_8/9/14/16/19` 的内容表记录只有标识和展示配置。基地 5 级样本中第 8、9、14、16 项尚未完成，历史参考档中这四项已完成，但该档 29 个关卡也已全部通关。第 19 项见于上线日内容表，在这两份进度样本中均未出现。当前按已进入存档的访客任务判定任务线完成。第 19 项仅在存档已有该项时参与判定，缺失时不补建，也不发送该项完成提示。各项的首次触发仍需对应操作的官服前后 delta。待开发区拼图、跨天派遣场景和奖池配对、临时招募池仍需国服实战对拍。 [官方基地建设说明](https://web-news.hypergryph.com/api/bulletin/8522?code=sandbox_2) · [历史参考档](https://github.com/pfyy/OpenBachelorS/blob/1d577f2/data/sandbox_tmpl.json) · [上线日内容表](https://github.com/pfyy/OpenBachelorS/blob/71cbe6e/res/excel/sandbox_perm_table.json)

### 经典危机合约

`/crisis` 按旧客户端的关卡类型处理常驻、日替和训练。常驻保存最高风险、合约解锁与完成位，以及任务和积分档的领取时间。日替进度跟随 `runeGroupId` 切换，日替和训练共用地图开放等级，逐级确认后可选择对应等级的合约。支援合约将本场风险记为零，允许使用支援的任务仍可完成。赛季协议的可用余额和累计所得分别记入 `coin`、`tCoin`。领奖期结束后按累计数生成待领取补给，`getAllItems` 发放补给并消费待领记录。分片在候选状态验证战报、计算进度、扣费和发奖，使用检查式 WAL 提交实际结果。开战凭证及最近结算回执存于 `dnExt.crisis`。 [V1 规则](../crates/dtnext-rules/src/game_modes/crisis/v1.rs) · [黄铁行动官方公告](https://ak.hypergryph.com/news/2020062365.html) · [经典赛季资料](https://prts.wiki/w/危机合约/存档：经典赛季?oldid=430591)

`crisis_v1_season` 选择 `crisis_v1_path` 下的赛季 JSON。`serverRules.startTs`、`battleEndTs`、`rewardEndTs` 使用 Unix 秒，结束端点不含当秒。省略结束时间时按常开归档处理。日替在 `data.seasonInfo[0].tempStageGroup` 定义合约组，`serverRules.rotations` 各项以 `id` 引用 `runeGroupId` 并给出 `startTs`、`endTs`。训练可直接使用赛季目录的 `trainingInfo`，也可把已有原生训练目录放在同目录的 `training.json`。读取训练关、合约数据和展示条目，玩家进度从实际存档读取。`serverRules.training` 各项以 `stages`、`startTs`、`endTs` 指定开放安排，省略时先用作战期的 `trainStageGroup`，否则按北京时间 04:00 从目录有序轮换。训练档位和奖励可用 `serverRules.ranks` 配置。

退役后的原生训练响应可直接作为独立目录。把已有响应放在 `crisis_v1_path` 下并用 `crisis_v1_season` 选择文件名，例如 `training`。当 `data.seasonInfo` 为空时，训练和地图确认沿用玩家已有状态。若需开放常设兑换，可用 `serverRules.permanentShopSeasonId` 选择库存来源，例如 `rune_season_12_1`。该模式只有常设库存，训练奖励不会产生赛季行动协议。加载时只保留目录数据，账号快照中的 `playerDataDelta` 被丢弃。

随仓的 `cc1` 黄铁与 `cc12` 起源各含 18 个积分档及 8 个常驻挑战。两季的任务键均来自历史存档，起源的任务编号与组合按 PRTS 行序对应。起源沿用外置表的合约完成数门槛，第二周 10 条合约和后两项挑战在北京时间 2023 年 3 月 28 日 04:00 追加。黄铁的 `char_def_3` 使用实机记载的完成 22 条和 2 个协议，其他二、三级完成数采用本服归档值 6、10，可在 `serverRules.runeUnlocks` 调整。赛季日替需要同期合约组目录。 [黄铁配置](../data/crisis/cc1.json) · [起源配置](../data/crisis/cc12.json) · [起源行动官方公告](https://ak.hypergryph.com/news/2023033345.html) · [起源合约组合](https://prts.wiki/w/危机合约/起源行动/合约详情#挑战任务合约组合)

旧客户端携带 `seed` 发起签名开战。此类请求需要匹配的战斗签名服务，目前在创建凭证前返回 503。无 `seed` 的服务端接口会回传战斗号，`sign` 为空。

### 危机合约 V2

通关主线 2-10 后开放。登录与状态同步按业务时钟投影当前赛季和下次刷新时间。轮换测试地从各自的开放时刻起持续可作战，限时晶体合约赏金独立到期。所选指标必须经路径连通到可用起点，路径可以经过阵眼，达成后的阵眼还可作为独立起点。互斥组至多选择一项。完成对应轮换地的全部阵眼任务后解锁主图的追加指标。指标集按各互斥组的最高分选择计算加分，晶块陈列要求同一场达到目录中的指标集组合。 [PRTS 规则 r448688](https://prts.wiki/w/危机合约?oldid=448688) · [指标图规则](../crates/dtnext-rules/src/game_modes/crisis/v2/graph.rs)

开战保存本人编队、已发布的助战、指标和战报加密锚点。胜利更新单局最高总分对应的六维分数和各维独立历史峰值，同时记录完成过的指标、评喻和任务。评喻来自本局得分、编队职业和客户端战斗统计。最高总分刷新时保存回顾焦点，按赛季 ID 投影简要快照；战报包含剩余生命时同时提供详细快照。分片以结果收据提交进度、勋章、发奖和商店扣费，回顾快照、开战凭证和最近的结算回执保存在 `dnExt.crisis`。 [结算规则](../crates/dtnext-rules/src/game_modes/crisis/v2/battle.rs) · [历史数据投影](../crates/dtnext-rules/src/game_modes/crisis/v2/history.rs)

`crisis_v2_season` 选择 `crisis_v2_path` 下的文件名，默认 `cc1`，随仓目录包含浊燃、潮曦、净罪、弧光和涤墨五季。每季 `serverRules.startTs`、`battleEndTs` 和 `rewardEndTs` 使用 Unix 秒，结束点不含当秒。未配置时从最早轮换开场与最后一轮奖励截止计算赛期。通过 `crisis_v2_start_ts` 可整体平移选中归档的赛期和各轮时间，玩法与赛季进度仍沿用原赛季标识。更新既有配置库可通过资源发布同步目录。 [赛季目录](../data/crisisV2) · [资源更新](resource-updates.md) · [涤墨官方公告](https://ak.hypergryph.com/news/2816)

结晶圣所使用固定修订目录，包含特设、常设和阶梯商品。旧货按生效时间进入结晶圣所，已知常设商品在两代间共用限购。旧赏金从指定生效时刻起一次性按 1:1 转换。干员阶梯依据实际拥有、信物、潜能及历史兑换记录推进，赛季瑰宝在赛后开放购买。部分历史特设商品使用本服 ID，官服购买记录缺少对应关系时保留该季有限库存保护。 [常设目录](../data/crisis-shop/prts-v2-permanent.json) · [旧货迁入公告](https://ak.hypergryph.com/news/2023115187.html) · [赏金迁移公告](https://ak.hypergryph.com/news/4080)

#限定寻访的累计赠送（`/gacha/getFreeChar`）按内容包的 `LimitParam` 校验卡池时间、门槛及指定干员，只发放干员一次，不产出寻访数据契约，也不改变保底。领赠结束时间以卡池为准，不沿用交换所截止时间。op185 自 v4 使用此规则，之前的历史记录按原账目回放。[将雪投火官方公告](https://ak.hypergryph.com/news/4916.html)

### 全息作战矩阵

登录同步按当前内容包补齐已开始批次的关卡和领奖状态，已有战绩与领奖记录随原档保留。2.8.01 客户端从 `recalRune.seasons` 读取批次，入口要求通关 H5-1、H9-1、H15-1 中任一关。[玩法规则](../crates/dtnext-rules/src/game_modes/recal_rune.rs) · [国服开放公告](https://ak.hypergryph.com/news/4954.html) · [PRTS 全息作战矩阵](https://prts.wiki/w/全息作战矩阵)

### 好友关系、红点与扫码名片

收件箱发生变化时，关系库在提交关系的同一事务中标记待投递的接收者。分片按当前收件箱设置 `pushFlags.hasFriendRequest`，持久化分片按 `Sync` 写入 DTL3，成功后关系库才确认该值。服务启动即重试待投记录，运行期间定期重试，账号同步也会校正红点。同一接收者的投递串行，确认时重新核对收件箱。只有接收者自己在游戏中处理最后一条申请时才在该响应中取走玩家增量。[关系事务](../crates/dtnext-social/src/store.rs) · [红点投递](../crates/dtnext-social/src/lib.rs)

投递锁按接收者 UID 散列分配。全量、状态和推送同步在关系库无待投记录时，先由分片核对驻留玩家的红点和发件箱。红点一致且发件箱为空时，在同一任务中继续同步，分片确认后释放投递锁，后台压缩独立完成。需要回退时，检查阶段不推进周期或消费增量，仍按红点校正、发件箱投递、账号同步的顺序处理。

赠送线索时同步提交扣除和发件箱记录。分片交出非空发件箱批次前统一同步源 WAL，覆盖助战、投票等其他业务入口。收件方将变更和防重收据一起同步后，发送方才能清除对应事件。清除记录丢失时沿用原事件 ID 重投。

好友隐私写入原生 `setting.friendPrivate`，开启时拒绝新的好友申请，不删除已有申请或好友。扫码名片使用真实目标账号和请求者视角的关系状态；读取不改关系或发申请。其他玩家的公开名片按 `showBirthday` 决定是否显示实际生日。见[扫码加好友官宣](https://ak.hypergryph.com/news/5101)和[社交协议](data/03-protocol.md)。

生日只绑定真实月日（接受 2 月 29 日），同值重试不重新写入，已绑定后不能改值；不记录出生年份或在绑定时发礼。分享确认读取内容包的分享任务、开放时间、次数上限和奖励，合并提交计数与发奖；当前名片分享没有配置奖励。只处理客户端确认，不代发到第三方应用。

### 剿灭与回流训练

剿灭按关卡能力、持有编队和本关录像判定演习与普通代理，退役图的「剿灭战模拟」不等于演习。手动作战和普通代理开战时预扣理智，结算按歼灭数返还，消耗任务只计净额。[全权委托](https://prts.wiki/w/常态事务代理卡)独立依据无助战歼灭纪录，不要求保存普通录像。

最近一局的开战与结算回执随 `dnExt.battle.pendingBattle` 写入。相同登录期内，未结算的同一开战请求返回原战斗号；结算后，仅能以正数 `startTs` 识别迟到的开战重发。结算按原战报摘要补回结果，不重复入账；若存档已变化，不重发失效的绝对值增量。

公共全开和轮换由 `campaign_table` 投影。回流专属全开使用可信存档中已生效的原生 `backflow.currentV2.campaignFullOpen` 权益。首次按存档最近登录所在游戏日和 `remain` 换算截止时间，无可靠登录时刻则使用回流起始游戏日，并以 `finishTs` 为上限。截止时间冻结在隐藏分区；全量与状态同步刷新客户端的 `today/remain` 和 `campaignsV2.open.training`。已结束轮换图按训练开放，保留主线和关卡前置，不发周合成玉、不授权扫荡；当前委托与未来轮换不受影响。公共全开优先展示原有组号，不为回流伪造公共组，也不猜测公共全开是否暂停专属倒计时。开战时记录关卡类型，过期后已开始的对局仍按训练结算。

导入时可在服务端信任的玩家快照中保留 `backflow.open=true`、`currentV2.start/finishTs` 及 `campaignFullOpen.today=true/remain`。这条链路不实现整套回归任务，也不把达到某个离线天数等同于获得剿灭权益：公告未公开该专属权益的准确授予门槛。见[剿灭规则](../crates/dtnext-rules/src/combat/campaign.rs)、[回归系统官宣](https://ak.hypergryph.com/news/6252)及[历史剿灭审计](audit/campaignV2-2026-11-16.md)。

## 限时活动

活动玩法和领奖分别遵守 `activity_table` 的开放期、奖励期。登录与签到由分片按北京时间 04:00 推进。活动进度、奖励与领取标记随玩家分区一同提交，全服计数和玩家状态落同一分片事务后再汇总。业务覆盖见[审计导航](audit/README.md)，活动勋章见[模板实现](research/activity-medal-implementation.md)。

### 活动基础层

- **战报与勋章。** [关卡归属](../crates/dtnext-rules/src/activities/shared/battle.rs)集中声明普通战报的统计方式、勋章使用的时间和窗口、未达标进度的记录策略。开战凭证留在战斗入口，勋章组和具体模板条件留在勋章模块。
- **固定商店与关卡。** [Side Story 登记表](../crates/dtnext-rules/src/activities/shared/sidestory.rs)集中维护关卡归属、开放与进入条件、记录修复资格、信赖加成和钱包。代币发放、购买和余额镜像查找共用这份登记。故事集仍按内容包动态构造钱包。
- **时间窗。** [ActivityPeriod](../crates/dtnext-rules-core/src/activity/window.rs) 按 `Play` 或 `Claim` 读取秒级闭区间，要求正起点的入口使用 `*_with_positive_start`。`ActivityWindow::from_fields` 只读三个字段，`validated` 另校验 `0 < start <= end <= reward_end`。
- **期次。** 显式 ID 须校验类型和资格，首开与复刻分开保存。自动选择时，[act38side](../crates/dtnext-rules/src/activities/side_story/act38side/content.rs) 按首开、复刻顺序取首个匹配，[act44side](../crates/dtnext-rules/src/activities/side_story/act44side/content.rs) 取 `(开放时间, ID)` 最大者。战斗按开战凭证锁定期次，过期结算由各玩法决定。跨期共用的关卡进度不得自动清理。
- **内容与刷新。** [活动表](../crates/dtnext-rules-core/src/activity/tables.rs)区分首个键命中与遍历有效行。[分片刷新](../crates/dtnext-shard/src/activities/refresh.rs)缺包或预检无需刷新时跳过。`commit_activity_refresh` 沿用入口的 WAL 操作号，只返回成功或错误。依赖解锁结果生成通知的入口单独处理。登录、同步和战斗各自保留刷新顺序，同一时刻重复刷新不得重复发奖或解锁。
- [关卡开放](../crates/dtnext-rules/src/activities/shared/sidestory/stages.rs)先判断所属活动，再按各期策略选取开放分区。没有限时期次时才查常驻资格。`Archive::Activity` 只检查常驻开放时间，`Archive::ListedStage` 还要求关卡出现在常驻名单。阵地足球与次生预案通过[关卡解锁](../crates/dtnext-rules-core/src/stage.rs)按配置顺序补齐缺失或为空的记录，后续关卡可见本次已解锁的进度。资格、额外有效期和推送仍由活动决定。
- [战斗掉落](../crates/dtnext-rules/src/activities/shared/sidestory/battle.rs)按开战时间判断信赖加成和代币期次。需要替换展示掉落的活动先清除占位货币，再按本期配置追加首通与普通奖励。特殊关卡、评级条件和附加代币由活动处理。
- [商店余额](../crates/dtnext-rules/src/activities/shared/currency.rs)按各活动的入账方式维护镜像。`ShopCoin` 优先读商店余额，缺失时读取活动镜像。需要补齐商店购买记录的活动使用 `write`，只同步余额的活动使用 `write_mirrors`。余额上限、溢出处理和库存迁入沿用各活动规则。复刻家具按实际期次查询 [ReplicateList](../crates/dtnext-rules-core/src/reward/replication.rs)，各商店保留无效条目、兑换上限和凭证校验规则。
- 任务、购买和里程碑领取记录按期次保存。任务在各期入口校验后复用任务组领取。里程碑共用阈值和已领取过滤，各期定义积分、档位、货币、奖励及存储路径。蚀刻章共用期限、活动币与任务组参数构造，保留历史记录与镀层规则。

### 已实现的活动

- 刻俄柏的灰蕈迷境（`ROGUELIKE`，国服 1.1.80 的 `act12d6`）按首开活动表区分冒险期、收藏品全开期和领奖期。冒险要求通关 3-8 与 RI-1，全开期只要求 3-8。外围保存蘑菇、蜜饼进度和 50 档领取记录。规则层以 `roguelike_table` 管理开局、招募进阶、节点、作战、分队与收藏品解锁及三个结局。客户端读取 `activity.ROGUELIKE.act12d6` 和 `roguelike`，分片将随机状态、作战凭证和回执写入 `dnExt`，和奖励分区一同检查式追加 WAL。正常结束后确认结算，活动结束时清除未结算的对局。楼层拓扑、随机池权重、战斗掉落和初始资源使用本服参数。收藏品全开期按结算时刻处理首次解锁奖励。旧客户端游玩需要当期客户端和资源。[规则](../crates/dtnext-rules/src/activities/events/act12d6.rs) · [历史活动表](https://github.com/Kengxxiao/ArknightsGameData/blob/d6ccbc84529755429fd58d75d6d82df76c974efb/zh_CN/gamedata/excel/activity_table.json) · [首开公告](https://ak.hypergryph.com/news/2020087452.html) · [PRTS 灰蕈迷境](https://prts.wiki/w/刻俄柏的灰蕈迷境)

- `DEFAULT` 的专用活动数据对应 2019 年《骑兵与猎人》首开 `1stact`。通关 1-10 后开启活动，GT 与 EX 关随活动开放，HX 与突袭于第八天开放。关卡战报和任务向 `activity.DEFAULT.1stact.coin` 发放猎人金币，兑换扣费、奖励及限购与玩家分区一同提交。奖励期结束后保存余额和兑换记录。首开和复刻共用关卡进度，分别保存代币和兑换记录。现行包缺首开商店清单，物品和数量取 PRTS 首开记录，货号与槽位按清单顺序编排。三星代币按首开掉落表，二星沿用活动的折半规则。原版地图入口依赖同期客户端的分区配置与资源。 [规则](../crates/dtnext-rules/src/activities/standalone/default_activity.rs) · [首开公告](https://ak.hypergryph.com/news/2019054881.html) · [PRTS 首开记录 r431508](https://prts.wiki/index.php?title=骑兵与猎人&oldid=431508)
- 现行包的另外四条 `DEFAULT` 基本信息保留历史活动标识。两期《卫戍协议：盟约》原属 `AUTOCHESS_SEASON`，《尖灭测试作战》原属 `TYPE_ACT38D1`，《沙中之火》原属 `SANDBOX`。 [盟约历史内容](https://github.com/Kengxxiao/ArknightsGameData/blob/86da4cfa3a4b958c3615fccf5afbc10b5c7f1bfb/zh_CN/gamedata/excel/activity_table.json) · [尖灭历史内容](https://github.com/Kengxxiao/ArknightsGameData/blob/e786d0db648b3eef55be18984ea908f27cbf646c/zh_CN/gamedata/excel/activity_table.json) · [沙中之火历史内容](https://github.com/Kengxxiao/ArknightsGameData/blob/7c3f2b5769414d488e7261890bcc49fbcc67e598/zh_CN/gamedata/excel/activity_table.json#L3-L5)

- 初代危机合约（`TYPE_ACT5D1`）从显式配置的归档日选择作战轮换和商店期。规则层维护合约、分期最高分、任务、旧货币和库存，分片验证战报并原子提交活动进度和发货分区。[归档配置与数据依据](../data/rune/README.md)

- 别传模板 `TYPE_ACT9D0` 覆盖国服 PC 2.7.91 内容包的 61 期。关卡和首通状态跨首开、复刻及常驻沿用，限时区使用当期 `ZoneValidInfo`，战斗按开战时的期次结算。任务和货币分期保存。活动钱包镜像、信赖名单、新闻与迷你剿灭最高击杀数投影到 `activity.TYPE_ACT9D0`，兑换期结束后将活动节点移入 `dnExt`。复刻任务与商店按 `ReplicateList` 转换重复家具。四项已有专用玩法的活动见下表。
- 首通代币与信赖名单按[逐期 PRTS 修订](../data/act9d0/sources.tsv)和内容包的关卡、道具及干员 ID 核对。常规三星代币按理智等量发放，骑兵与猎人复刻 GT-1 至 GT-6 为十倍。二星使用三星数量的一半并向下取整。内置货单覆盖部署目录缺失的 41 家，其余由部署目录和玛莉娅·临光内置货架提供。昨日海的商品与分组编号取客户端响应样本，其余补录货单按对应 PRTS 修订取售价、限购与数量，编号按货单顺序推定。
- 常驻使用 `retro_table` 结算。本服完成过对应限时关卡的玩家在常驻开放后自动获得回溯块。先常驻后复刻的插曲记录期间首次三星通关的来源，复刻期间通过 `retro.rewardPerm` 投影待领权限。补领同时提交逐关限定奖励和权限消费。只有待领 ID 的导入存档保留权限，缺逐关来源时返回错误。部分时期的国服公告记载为邮件补发，本服使用客户端回溯补领入口。见[活动规则](../crates/dtnext-rules/src/activities/events/act9d0.rs)、[遗尘漫步复刻](https://prts.wiki/w/遗尘漫步2022)、[覆潮之下复刻](https://prts.wiki/w/覆潮之下2022)和[巴别塔复刻公告](https://ak.hypergryph.com/news/7397.html)。
- 画中人、遗尘漫步和照我以火的七枚特殊勋章按战报中的晦明布置、护盾破裂、国度处决及芦苇末态结算。统计来自客户端 `buff_template_holder`、关卡地块及 `LogExtraBattleInfoForTile`。芦苇按 0／1／2 的模式编号读取聚合计数，只有覆盖全场 29／33 格的战报才判定达成，模式键的完整线上载荷和晦明之印战败计数尚待实战核对。见[勋章规则](../crates/dtnext-rules/src/progression/medal_progress.rs)和[光荣之路存档](https://prts.wiki/w/光荣之路/存档)。

- 纷争演绎（`TYPE_ACT42D0`，2023 年国服 `act42d0`）通关主线 3-8 后开放。PC 2.7.91 内容包的 `Activity.TypeAct42D0Data` 提供四个交战区域、20 项增益、两种作战共 17 关和 65 档思维下潜奖励。拟构战场按增益成本评定拟真等级，补齐同关低等级与同区低难度奖励，满拟真通关转折点作战后解锁下一区域。创伤干预使用 PC 2.7.91 战报 `DETAILED,<完成波数>,<总波数>,strife_finish_wave` 结算实际完成的目标。客户端任务以 `state > 0` 显示完成，服务端用 `target: 1` 和 `value: 0/1` 表示每波目标。进度、领奖和勋章写入客户端分区，开战凭证及最近的结算回执存于 `dnExt`，分片经检查式 WAL 同批提交。历史游玩需要包含当期界面和关卡的客户端资源。[活动规则](../crates/dtnext-rules/src/activities/events/act42d0.rs) · [官方公告](https://ak.hypergryph.com/news/2023095012) · [PRTS r441623](https://prts.wiki/w/纷争演绎?oldid=441623)

- 共竞目标（`TEAM_QUEST`，2025 年国服 `act1teamquest`）在通关 3-8 后开放。PC 2.7.91 内容包提供开放期、两人小队、27 项任务的积分和 20 档里程碑，任务阈值取当期任务表。组队码、邀请收件箱、队员索引和个人统计镜像由各分片共享的 `team-quest.redb` 原子更新。申请退队于次日北京时间 04:00 生效，生效前可撤回。未领取的任务按当前队员重新累计，领取标记、已得积分和奖励随玩家分区写入 WAL。
- 共竞目标读取 `act2multi` 的个人赛季统计。导入档可回算通关、嘉奖印章、称号和选手影集的可证下界，分享可读取已完成比赛、收到的点赞和协助玩家数。点赞随发送方状态持久化到待投递队列。接收方按原场景与队友去重入账，发送方收到持久化确认后清理待投递项。促融共竞结算、建档与点赞同时更新 `dnExt.teamQuestStats.act2multi` 的个人累计值。处理邀请时，共享库在移除邀请的同一事务内记下发送者、索引、操作和裁决结果。玩家分片将投影与已处理索引同步写入 WAL 后确认该回执。中断后的同一操作可补完，已完成邀请再次处理仍返回 2。组队窗口、退队后的计数、任务阈值和领奖口径见[国服公告](https://ak.hypergryph.com/news/0715.html)及 [PRTS 共竞目标](https://prts.wiki/w/促融共竞2共竞目标)。[玩家规则](../crates/dtnext-rules/src/multiplayer/team_quest.rs) · [统计读取](../crates/dtnext-rules/src/multiplayer/team_quest/progress.rs) · [小队持久化](../crates/dtnext-shard/src/team_quest/journal.rs)
- 罗德岛防御协议（`MULTIPLAY`，国服 2021 年 `act17d1`）要求通关 2-10 与 OD-1。三个区域各有普通、高压和危急测试，危急测试由同区域高压通关解锁。区域、难度和前置取国服 1.4.01 活动表，作战期按公告采用 03-09 16:00 至 03-23 03:59，兑换至 03-30 03:59（北京时间）。22 项测试指标与奖励读取内容包，罗德岛物资配给证书计入源石尘行动战备补给处。活动编队和关卡进度投影至 `activity.MULTIPLAY`。分片把进度、任务与对局回执写入检查式 WAL，重复结算沿用回执。V1 房间、重连身份和可重放操作帧保存在房间检查点，连接句柄不持久化。重启后，房间和待匹配队列使用新的监听端口，主机名优先取当前配置，否则沿用原地址的主机。客户端需重新获取地址并连接；未开战的队伍保留编队，双方重新准备。V1 匹配大厅仅为在线席共用一份持久心跳，恢复时从最后一次心跳计算断线时长；未接入或已掉线的席位保留各自的计时起点，房间总期限不变。主服进程内的联机模块持有 V1 客户端 TCP 和房间检查点。未收到玩家分片的持久回执，不移除待发结果；这不等于跨玩家数据库事务，也不保证客户端输入包重发恰好执行一次。一小时内累计三次主动退出或断线超时，触发五分钟匹配冷却。项目编号采用八位数字，编号长度与匹配惩罚阈值采用本地规则。[玩家规则](../crates/dtnext-rules/src/multiplayer/multiplay.rs) · [历史活动表](https://github.com/Kengxxiao/ArknightsGameData/blob/8d3590076d293b2039357ea43411dd41a21b7522/zh_CN/gamedata/excel/activity_table.json) · [鹰角公告](https://ak.hypergryph.com/news/2021037111.html) · [PRTS 玩法 r311503](https://prts.wiki/w/多维合作?oldid=311503)
- 促融共竞（`MULTIPLAY_V3`，2025 年国服 `act1multi` 与 `act2multi`）由内容包提供两季关卡、时限、组队条件、奖励、任务和收集配置。独立 TCP 网关管理两人房间、匹配、操作帧与重连历史，按两席战报校验联机结果。匹配总倒计时结束时按当前选人顺序分配剩余争议干员；对局重连时只向重连席补发已经双方确认的暂停状态。双方分片均提交结算后发送 TCP 完成确认，玩家进度、奖励和幂等回执随分区写 WAL。房间与未结算战斗使用进程内状态。活动每天北京时间 04:00 重置每日活跃。历史赛季需要相应业务时间和客户端资源。[玩家规则](../crates/dtnext-rules/src/multiplayer/multiplay_v3.rs) · [会话网关](../crates/dtnext-net/src/multiplay_v3.rs) · [PRTS 第一期](https://prts.wiki/w/促融共竞/01) · [PRTS 第二期](https://prts.wiki/w/促融共竞/02)
- 罗德岛促融共竞（`MULTIPLAY_VERIFY2`，2024 年国服 `act2vmulti`）使用独立的编队、教学、项目成绩、每日活跃和赛事热度。现行内容包提供活动窗口、关卡记录、26 项参赛目标和勋章。2024 年 Android 2.2.61 的历史数据补齐 21 个关卡的项目设置、比赛奖励和 45 档热度配置。每日活跃在北京时间 04:00 重置，由匹配或随机组队的常规比赛推进，达到 150 点当场追加 200 点热度。热度奖励在领奖期单领或全领。房间和帧同步复用双人网关，两席结果通过校验后由各自分片提交成绩、奖励和回执，WAL 恢复已提交分区。[历史内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/3a73ee8456e28f3608f901aa697b8b9e467f49c2/zh_CN/gamedata/excel/activity_table.json) · [五周年公告](https://ak.hypergryph.com/news/2024041632) · [PRTS 首开 r431336](https://prts.wiki/index.php?title=罗德岛促融共竞&oldid=431336)

- 争锋频道（国服青草城、蜜果城、绿藤城）从内容包读取活动与领赏窗口、五种模式、回合参数、每日活跃和里程碑。各模式的 `StageIds` 按 `stage_table.StageValidInfo` 选取当前关卡，跨期时更新存档与候场房间，已开局仍沿用原关卡。单人战报绑定已登记的战斗编号，校验回合与礼物点变化后结算。多人 TCP 房间串行推进观赛，客户端用同一回合种子播放战斗，服务端按真人的多数结果结算。超时无多数仅推进回放，不改变礼物、连胜或有效轮数；贡献积分保留有效轮在原表中的序号，全场无结果不计排名奖励、纪录或勋章。匹配最多等待 15 秒聚集本服玩家，随后用内容表 NPC 补位。分片保存各玩家的会话结算凭证，发放积分、活跃奖励与勋章时通过 WAL 同批提交领取状态。连接配置见[协议契约](data/03-protocol.md#请求体与路由)。规则参见[青草城](https://prts.wiki/w/争锋频道：青草城)、[蜜果城](https://prts.wiki/w/争锋频道：蜜果城)、[绿藤城](https://prts.wiki/w/争锋频道：绿藤城)和[国服七周年公告](https://ak.hypergryph.com/news/3046)。

- 500 万下载纪念限时任务（2019 年国服 `MISSION_ONLY`／`0D5act`）在奖励窗口内同步活动入口、任务和组状态。16 项任务的条件、阈值和奖励取内容包。战斗结算按参考模板在真实通关时累计理智净消耗和击杀，其他计数取实际扣除的龙门币和干员获得的经验。单项奖励中省略的类型由物品表和干员表解析。全部单项奖励领取后，组领奖接口一次性发放阿米娅「报童」。奖励期满后移除入口，保留任务进度和领取标记。见[活动规则](../crates/dtnext-rules/src/progression/mission/mission_only.rs)、[官方公告](https://ak.hypergryph.com/news/201905193.html)和[PRTS 任务表 r430441](https://prts.wiki/w/下载人数突破500万纪念活动?oldid=430441)。
- 限时积分活动（`COLLECTION`）读取 PC 2.7.91 内容包的 11 期任务、里程碑及理智补给期限。活动进度取业务事件，集成战略的计数按活动和当局保存，到探索结算时入账。梦城堡模拟训练按活动期内跨越养成门槛的干员计数，同一干员每项任务计一次。任务通过已有列表接口领取，积分和里程碑历史保存于 `activity.COLLECTION[活动 ID].point/history`。里程碑按累计积分发奖，重返古堡达标时自动领取。分片将积分、领取标记和奖励一次提交。活动结束后，公告指定的溢出积分按 1:20 生成龙门币折返邮件，待发记录和邮箱原子结清。见[活动规则](../crates/dtnext-rules/src/progression/mission/collection.rs)、[梦城堡模拟训练](https://prts.wiki/w/梦城堡模拟训练)、[重返古堡](https://prts.wiki/w/重返古堡)、[元宵公告](https://ak.hypergryph.com/news/2020022469.html)和[界园志异公告](https://ak.hypergryph.com/news/1478.html)。

  2019 至 2020 年四期的日常总额为每日 150。2020 年同期表在累计日常点数 6／10／20 时发放 40／50／60 点，服务端映射到现行任务组的最近可达档位，现行终档不足 20 时在终档发完。2019 年两期沿用该分配。重返古堡的公告提到每日任务，当期表和玩法资料缺少相应点数档位。补给 VIII 的 25 个候选取国服详情抓包，默认权重按同候选的补给 IX 估计为蓝色 25%、绿色 75%，组内等权。里程碑记录的 `ts` 按业务秒写成字符串。沙洲遗闻限时任务随生息日、区块、制作、竞赛、陌域及捕获事件推进。银凇止境预设探索和界园留钱任务依赖本仓尚缺的玩法入口。见[火蓝之心首开](https://ak.hypergryph.com/news/2019084798.html)、[肯德基积分](https://prts.wiki/w/明日方舟×肯德基合作活动)、[元宵同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/99476bdc57937ba7df06fcb622ad0bd35f14cb48/zh_CN/gamedata/excel/mission_table.json)、[一周年同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/dd8d210e03c8a62b550dbaa56e34d0fa418747f7/zh_CN/gamedata/excel/mission_table.json)、[重返古堡公告](https://ak.hypergryph.com/news/8506.html)及[预设探索公告](https://ak.hypergryph.com/news/0738)。
- 引航者试炼（`BOSS_RUSH`，国服 #01–#06）由 `activity_table.Activity.DefaultBossRushData` 提供赛季关卡、编队、波次奖励、遏制单元和试炼之路档位。`dungeon.stages` 保存通关进度，`activity.BOSS_RUSH` 保存各难度最高波次、试炼经验和黑盒余额。战斗结算按完成的最高波次发放当场经验，并在首次通关时追加奖励。`dnExt.bossRush` 保存开战凭证和当场编队、遏制单元。分片经检查式 WAL 一并提交结算、任务、勋章和发奖。技能与部署累计采用活动任务文字口径，计入有相应战报统计的败局。见[规则](../crates/dtnext-rules/src/game_modes/boss_rush.rs)、[官服 #06 公告](https://ak.hypergryph.com/news/2837.html)及 [PRTS 机制 r444337](https://prts.wiki/w/引航者试炼?oldid=444337)。
- 逐影集趣（`ACT_DP`，2026 年国服 `act1dp`）由 2.7.91 内容包的 `Activity.ActVasebreakerData` 提供编队人数、积分、50 档逐影之礼和 5 项贴纸，关卡表提供 21 个关卡的前置条件和固定编队标记。过关评价写入 `dungeon.stages`，积分、贴纸与领取标记写入 `activity.ACT_DP`。专用战斗路由通过 `dnExt.actDp` 保存开战凭证及最近的结算回执，单项和批量领奖沿用通用里程碑路由。分片通过同一 WAL 事务提交结算和发奖。限时贴纸优先取客户端全云团开启耗时，缺该统计时用逐个云团的开启时间，排除风暴吹散。扬风奖章按活动文字累计有效战报中的吹散数，包含败局并排除教学关。风暴吹散是否计入限时贴纸缺少官服结算样本。历史游玩需要包含活动界面和关卡的当期客户端资源。[活动规则](../crates/dtnext-rules/src/activities/events/act_dp.rs) · [官方公告](https://ak.hypergryph.com/news/2819.html) · [PRTS r431438](https://prts.wiki/w/逐影集趣?oldid=431438)


- 第十二章战备支援（2023 年国服 `MAIN_BUFF`）从关卡存档回算十项限时任务，单领及一键领取沿用客户端通用任务接口，理智补给有效期取内容包。两期干员名单同步至 `activity.MAIN_BUFF.*.favorList`，活动结束后移除入口并保留领奖记录。主题曲与资源收集在有效战斗中按开战期与关卡解锁状态累计信赖加成。全员加成的 30% 和 50% 以及当期干员的额外 50% 取内容表，EP12 新干员登场采用额外 50%，叠加按百分点相加。PC 2.7.91 内容表在北京时间 4 月 6 日 12:00 切换二期，公告与新干员登场为 16:00。任务、实际发奖和信赖变更随玩家分区写入 WAL。[活动规则](../crates/dtnext-rules/src/progression/mission/main_buff.rs) · [国服预热公告](https://ak.hypergryph.com/news/2023033398) · [国服 EP12 公告](https://ak.hypergryph.com/news/2023033313.html) · [PRTS r434450](https://prts.wiki/w/主题曲第十二章预热?oldid=434450)
- 战备支援（2023 国服 `MAINLINE_BP`）从关卡存档回算支援备忘录，二期开启固定里程碑和循环荣耀奖励。任务、里程碑、理智补给有效期及碎片激励读取当期内容表，11-1 任务按表要求标准实战或以上。二期主题曲和资源收集的三星通关按实耗理智和最高已解锁激励发放碎片。二星掉落缺少国服样本。两期信赖比例采用 BWiki 记载，EP13 新干员登场额外信赖采用 50%。客户端进度位于 `activity.MAINLINE_BP`，结算和领取随玩家分区写入 WAL，活动结束后将活动节点归档到 `dnExt`。2023 年 10 月的里程碑补发为一次性运营邮件。[活动规则](../crates/dtnext-rules/src/progression/mainline_bp.rs) · [国服一期](https://ak.hypergryph.com/news/2023095008) · [国服二期](https://ak.hypergryph.com/news/2023095609) · [国服 2.1.01 内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/55f346be8344763d05608148255c9551e3c1e77f/zh_CN/gamedata/excel/activity_table.json) · [PRTS r402076](https://prts.wiki/w/主题曲第十三章预热?oldid=402076) · [BWiki 信赖提升](https://wiki.biligame.com/arknights/战备支援2309#信赖提升) · [补发公告](https://ak.hypergryph.com/news/2023105361.html)
- 2025 年国服特别公开招募（`RECRUIT_ONLY`）按 `BasicInfo` 同步活动状态，保底标签、次数和生效时间取 `RecruitOnlyData.RecruitData`。每期首次成功使用办公室联络次数手动刷新时加入保底标签，分别对应资深干员和高级资深干员。活动用量记录在 `activity.RECRUIT_ONLY[活动 ID].used`，与标签和联络次数一同写入 WAL。响应按 PC 2.7.71 客户端声明发送 `recruitOnlyChangeTag`。选中标签后按常规 9 小时公招规则结算。[特别公开招募规则](../crates/dtnext-rules/src/economy/recruit/recruit_only.rs) · [2025 国服公告](https://ak.hypergryph.com/news/2830) · [国服一期刷新实录](https://www.reddit.com/r/arknights/comments/1ofqyi2/comment/nlkew7g/) · [PRTS 公开招募 r430506](https://prts.wiki/w/公开招募?oldid=430506)

- 主题曲限时纪念活动（`TYPE_MAINSS`）覆盖国服 EP15「离解复合」、EP16「反常光谱」和 EP17「相变临界」。限时入口要求通关 3-8，常驻入口按章节前置开放，通关、首通和沙盘推演进度沿用原关卡 ID。绝境作战同时校验关卡开放时间、前置关及推演分数。活动期按内容包的限时掉落名单在三星结算时发放实耗理智等量代币，当期指定关卡首次三星另发 40 枚。限时任务在战斗期推进，已达成任务可在兑换期领取。常驻任务独立领取，EP17 的共享终端以关卡评级和战报中的两个泄漏源计数解锁 19 条线索。`activity.TYPE_MAINSS` 投影信赖名单及 `tshop` 余额，分片的检查式 WAL 一并记录关卡、任务、奖励和线索变化。[活动规则](../crates/dtnext-rules/src/activities/events/mainss.rs) · [国服 EP15](https://ak.hypergryph.com/news/6274.html) · [国服 EP16](https://ak.hypergryph.com/news/9609.html) · [国服 EP17](https://ak.hypergryph.com/news/3046) · [PRTS 主题曲与推演](https://prts.wiki/w/关卡一览/主题曲) · [PRTS 共享终端](https://prts.wiki/w/关卡一览/主题曲/共享终端)

  三期窗口使用 PC 2.7.91 内容包，活动起点早于对应公告的实际上线时间。EP15 再战激励在开战时正常扣除理智，未通关关卡失败时全额返还。信赖按 PRTS 记录在消耗理智的主题曲及资源收集关卡增加 50%，线索战报计数在胜利结算时累计。EG-7 至 EG-11 校验章节通关与纪念物，剧情完成和一次性领奖写入 `dungeon.cowLevel`。离解复合商店按公开货单恢复，历史存档核对了前 13 个商品键，其余商品键与分组采用同类商店结构。罗德岛物资补给 IX 使用 3,838 次国服实测频数，VIII 和 X 沿用 IX 的稀有度比例并在各稀有度内等权，部署目录可覆盖。[PRTS 离解复合](https://prts.wiki/w/离解复合) · [PRTS 反常光谱](https://prts.wiki/w/反常光谱) · [PRTS 相变临界](https://prts.wiki/w/相变临界) · [PRTS EG-11](https://prts.wiki/w/EG-11_时间之后) · [企鹅物流国服补给 IX](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_12)

  EG-11 当前使用存档已有的「AMa-10」。17-18 的隐藏掉落要求击碎「终始」阶段的全部防火墙漏洞。两份本地内容包仅在展示奖励列出该道具，`ConditionalDropInfo` 均为空。PC 2.7.91 的原生 `DestroyWallTile` 更新墙体与地块，标准 `/quest/battleFinish` 读取聚合战报，`Mainline17BattleUIPlugin` 继承空的原生 `HookBattleData`。17-18 的限时与常驻关卡均设置 `CanBattleReplay=false`。自动发放仍缺成功掉落时的原版结算证据，尤其是客户端运行期热修的行为。[PRTS 17-18](https://prts.wiki/w/17-18)
- 哗啦啦祈愿牌（2023 国服 `act1flip`）每日首次可翻一张，当日未触发幸运翻牌则次日首翻保底。16 张普通奖励按当期奖品表复原并等权、不放回抽取，未触发保底时的幸运概率采用本地 50%，普通奖励的内部编号按本地顺序分配，两个展示家具沿用客户端编号。配置中的牌位、大奖礼包与理智过期时间来自 `DynActs`，联动券使用寻访表的有效期。翻牌结果及奖励随玩家分区提交，未触发幸运的日期保存在 `dnExt`。[官方活动公告](https://ak.hypergryph.com/news/2023033669.html) · [PRTS 奖品表 r402161](https://prts.wiki/w/哗啦啦祈愿牌?oldid=402161)
- 开关签到（`SWITCH_ONLY`）按内容包原始奖励 ID 发放。全平台 PV 达标时间由运营写入 `data/activity/switch-releases.json`，格式为活动 ID 到「奖励 ID → Unix 秒」的映射。比如 `{"act1switch":{"act1switch_reward_50W":1688112000}}` 中的时间是配置示例。重启读取文件并更新配置库，文件缺席时沿用库中配置。历史活动缺少可核实的达标时间，未配置的档位保持锁定。登录、在线状态同步和领奖都在领奖窗口内推进到期档位。客户端 `rewards` 使用 0 锁定、1 可领、2 已领，状态随玩家分区写入 WAL。国服 2025 年「星语共愿」的兔兔礼品盒每盒抽取一种材料，候选取 PRTS r430519 的 19 种，每次 1 个。官服权重未公开，默认等权，部署侧可用 `materialGacha` 覆盖。[国服宿于繁星公告](https://ak.hypergryph.com/news/2023065436.html) · [国服星语共愿公告](https://ak.hypergryph.com/news/3058.html) · [PRTS 兔兔礼品盒 r430519](https://prts.wiki/w/兔兔礼品盒?oldid=430519)
- 产业合作洽谈会（`FLOAT_PARADE`，2022 国服 `act1float`、2023 国服 `act2float`）按北京时间 04:00 推进日程，每日一次，错过的次数失效。服务端按 PC 2.7.91 内容表的时间开放，两期首日均为北京时间 12:00，公告均标为 16:00。行业、日签奖池、策略变化量和赞助取 `activity_table.Activity.FloatParadeData`。签齐当期同行业所有企业时，最后一天一并发放赞助。客户端读取 `activity.FLOAT_PARADE` 的当日进度和结果，`dnExt` 保留签约记录，分片将结果和余额同时写入 WAL。同日以相同策略重试时返回原奖励明细。内容包只给出概率变化量，本地按 `1 + RewardVar` 加权抽取。[活动规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/float_parade.rs) · [2022 国服公告](https://ak.hypergryph.com/news/2022103870.html) · [2023 国服公告](https://ak.hypergryph.com/news/2023105399.html) · [PRTS 策略表](https://prts.wiki/w/感谢庆典2023/活动公告)
- 联锁竞赛「荷谟伊智境」（2021 年国服 `INTERLOCK`）通过 1-10 后开放。训练关沿用普通战斗，据点与最终试炼使用活动战斗入口。通关据点后，确认出战编队才会驻守。最终试炼按开战时的驻守扣除理智，按实击败的特殊假想敌返还多扣部分。驻守变化时清除最终试炼代理。内容包提供开放期、关卡前置、专项援助、最终试炼增量、13 个任务和 58 档里程碑，首通及固定奖章数取首开记录。二星固定奖章缺少历史证据，按零结算。战报中重复敌人 ID 的击杀按已启用波的表顺序分配。客户端读取 `activity.INTERLOCK`，`dnExt` 保存待确认编队、开战凭证和活动归档。分片一次提交战斗、任务与钱包变更，奖励期满后按 1:100 兑换超出最高档位的奖章。PC 2.7.91 内容表的首日开放时刻为北京时间 12:00，国服公告为 16:00。[活动规则](../crates/dtnext-rules/src/multiplayer/interlock.rs) · [国服首开公告](https://ak.hypergryph.com/news/2021069036.html) · [PRTS r431373](https://prts.wiki/w/荷谟伊智境?oldid=431373)

| 玩法 | 状态与证据入口 |
| --- | --- |
| 故事集 | PC 2.7.91 内容包含 21 部，18 部使用 `activity.MINISTORY` 和 `tshop`，战地秘闻、洪炉示岁、午间逸话使用 `activity.TYPE_ACT4D0` 的累计里程碑。作战按开战时的活动及区域结算，兑换和领奖遵守各自窗口。分片将实际战斗奖励、钱包、进度和勋章一起写入 WAL。现代故事集的首通代币和货单依照各期 PRTS 明细，历史三期的首通代币量按相近活动推定。十字路口和丛林症结的 PC 内容表开放时间为北京时间 07:00，公告为 12:00，服务器采用内容表。归档后按展示期解锁剧情和领取记录修复奖励，好久不见只在限时活动开放。历史限时页面依赖当期客户端资源包。见[活动规则](../crates/dtnext-rules/src/progression/story_collection.rs)、[归档规则](../crates/dtnext-rules/src/progression/story_review.rs)、[PRTS 活动一览](https://prts.wiki/w/活动一览?oldid=403840)、[情报处理室](https://prts.wiki/w/情报处理室)、[十字路口公告](https://ak.hypergryph.com/news/6252.html)和[丛林症结公告](https://ak.hypergryph.com/news/9686)。 |
| 喧闹法则 | 国服 2019 首开 `act5d0`、2020 复刻 `act14d7` 和常驻别传共享关卡与首通记录，常驻奖励采用记录修复。分区与开战时间取 PC 2.7.91 内容表，两期分别完成 20 项评定并领取 35 枚终极企鹅勋章。指挥终端与便携式补给站按客户端战报中的技能触发和部署统计判定。勋章写入 `activity.TYPE_ACT5D0.*.point_reward.points`，35 档累计奖励写入 `got`，复刻重复取得的七件限定家具按内容表兑换情报凭证。情报凭证区叠加当期补货，并按后续批次补足两项当期新上架材料。分片将关卡、任务进度和实际奖励写入同一 WAL 提交。CB-10 的掉落比例取企鹅物流国服样本，常驻沿用复刻的样本分布，二星掉落按三星数量减半向下取整。历史限时页面依赖当期客户端资源。见[活动规则](../crates/dtnext-rules/src/activities/events/act5d0.rs)、[评定规则](../crates/dtnext-rules/src/activities/missions/act5d0.rs)、[首开公告](https://ak.hypergryph.com/news/2019114364.html)、[复刻公告](https://ak.hypergryph.com/news/2020117056)、[PRTS 首开 r430628](https://prts.wiki/index.php?oldid=430628)、[PRTS 复刻 r430629](https://prts.wiki/index.php?oldid=430629)、[PRTS 情报凭证区 r451223](https://prts.wiki/w/采购中心/凭证交易所?oldid=451223)及[企鹅物流样本](https://penguin-stats.io/PenguinStats/api/v2/result/pattern?server=CN&show_closed_zones=true&stageFilter=act5d0_10)。 |
| 沃伦姆德的薄暮 | 首开 `act11d0`、复刻 `act5sre` 和常驻别传共用关卡进度。规则按开战时刻选择限时掉落或常驻关卡表。两期焦朽事记各自计数，复刻继承五条古旧日记。领取搜查令写入背包，开启迷雾与扣令一并提交。常驻通过回溯区块开放，记录修复沿用 `retro` 规则。首通币和八月集市货单据 [PRTS 首开 r431174](https://prts.wiki/index.php?title=沃伦姆德的薄暮&oldid=431174) 与 [2021 复刻](https://prts.wiki/w/沃伦姆德的薄暮复刻)，复刻继承与情报凭证见[官方公告](https://ak.hypergryph.com/news/2021069089.html)。商店商品编号按历史存档和货单顺序复原。留声机阵营转换取自两期 `config_buff_template_holder`，战报键形状来自 PC 2.7.91 的 `LogExtraBattleInfo`。日记检查占领事件，勋章按装置实例计算期末归属。见[活动规则](../crates/dtnext-rules/src/activities/events/act11d0.rs)与[任务规则](../crates/dtnext-rules/src/activities/missions/act11d0.rs)。 |
| 绿野幻梦 | 2022 首开 `act19side`、2023 复刻 `act19sre` 和常驻别传共享关卡、首通与解密进度。活动要求通关主线 1-10，首开实验基地按公告自北京时间 16:00 开放，莱茵总部第二周开放。两期各有 24 项数据采集任务，并分别维护试剂与商店。三星战报中的装甲击毁和多萝西存活推进四条实验记录，确认后开放 DV-S-1、DV-S-2。记录修复沿用 `retro` 的星数奖励。两期战斗按开战时间选择活动掉落，分片将实际掉落、任务、解密和勋章同时写入 WAL。常规掉落采用国服样本的单项产率，家具在对应主题内等权抽取。两星试剂暂按理智的一半向下取整。商店商品编号根据历史存档和货单次序复原。见[规则](../crates/dtnext-rules/src/activities/side_story/act19side.rs)、[隐藏关](../crates/dtnext-rules/src/activities/side_story/act19side/hidden.rs)、[首开公告](https://ak.hypergryph.com/news/2022066973)、[复刻公告](https://ak.hypergryph.com/news/2023075237.html)、[PRTS 首开 r431323](https://prts.wiki/w/绿野幻梦?oldid=431323)、[复刻 r431328](https://prts.wiki/w/绿野幻梦2023?oldid=431328)和[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act19side_zone1/act19side_06)。 |
| 多索雷斯假日 | 首开和复刻按各自窗口结算。标志物收藏和定制方案共用 `charm`，调查手册进度、照片里程碑、待领取首次收集奖励和回收进度按活动保存。开战凭证和代理记录保存实际方案。关卡、商店与奖励写通过分片提交和恢复。常驻别传使用回溯表掉落并解锁全部标志物。随机掉落按国服样本的关卡和稀有度频率抽样，同稀有度候选等权。见 [规则](../crates/dtnext-rules/src/activities/side_story/act12side.rs)、[首开公告](https://ak.hypergryph.com/news/2021079658.html)、[复刻公告](https://ak.hypergryph.com/news/2022076042)、[首开机制](https://m.prts.wiki/w/多索雷斯假日)、[国服掉落样本](https://penguin-stats.io/result/stage/act12side_zone1/act12side_01)。 |
| 落叶逐火 | 2023 首开 `act24side` 和 2026 复刻 `act24sre` 共用关卡进度及首通标记。各期保存任务、用餐次数、工具配置、炼金素材、余值和奖池库存。战斗凭证固定开战期次与工具，复刻的委托柜台关卡重新生成代理记录。分片一次提交战斗结果、任务和素材，恢复时直接应用已提交的分区。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act24side.rs)、[任务规则](../crates/dtnext-rules/src/activities/missions/act24side.rs)、[首开公告](https://ak.hypergryph.com/news/2023033669.html)和[复刻公告](https://ak.hypergryph.com/news/9699)。 |
| 泡影苍霆 | 2026 年 `act50side` 共用怪猎联动协议并独立保存翔虫技、炼金及猎人笔记。遭遇写入敌人图鉴，调查奖励更新秘密线索，领取群兽入侵委托奖励并通关 TD-8 后开放 TD-P-1。分片随战斗或领奖提交状态分区。开放时间及 TD-8 委托等级门槛以 PC 2.7.91 内容包为准。包内首日为 07:00，公告为 12:00，TD-8 委托参数为二星，文案为三星。首通素材数量按 PRTS 记录，常规素材组合与无限炼金权重按企鹅物流国服样本估计。见[共享规则](../crates/dtnext-rules/src/activities/side_story/act24side.rs)、[任务规则](../crates/dtnext-rules/src/activities/missions/act24side.rs)、[活动公告](https://ak.hypergryph.com/news/0701.html)、[PRTS r439137](https://prts.wiki/index.php?title=泡影苍霆&oldid=439137)、[关卡样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_08)和[炼金样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_gacha)。 |
| 火山旅梦 | 2023 首开 `act27side`、2024 复刻 `act27sre` 和常驻别传共用关卡进度及首通标记。多利的任务单、商店余额、风情街营业和里程碑分期保存。营业按北京时间 04:00 推进，商品组固定于开店时。`activity.TYPE_ACT27SIDE` 保存客户端续局状态，`dnExt` 保存营业日、竞争对手库存和随机种子。战斗与营业奖励、勋章和状态由分片提交，恢复直接应用已提交的分区。见[营业规则](../crates/dtnext-rules/src/activities/side_story/act27side.rs)、[关卡与代币](../crates/dtnext-rules/src/activities/side_story/act27side/event.rs)、[PRTS 首开](https://prts.wiki/w/火山旅梦)和[复刻](https://prts.wiki/w/火山旅梦2024)。 |
| 水晶箭行动 | `act32side` 按 2024 年国服首开实现。关卡开放与领奖使用内容包各自的窗口，集章卡同时写入 `tshop.shop_act32side.coin` 和 `activity.TYPE_ACT9D0.act32side.coin`。任务进度保存在 `mission.missions.ACTIVITY`，CR-MO-1 的最高单场击杀保存在 `campaignCnt`。通关 CR-3 至 CR-5 按陷阱任务表解锁装置，最多编入两种。录制时的配置由客户端随代理记录保存。战斗、任务及装置变化由分片提交并经 WAL 恢复。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act32side.rs)和[任务规则](../crates/dtnext-rules/src/activities/missions/act32side.rs)。 |
| 玛莉娅·临光 | 首开 `act13d5` 与复刻 `act7sre` 共用关卡进度，各自在 `activity.TYPE_ACT9D0` 保存新闻阅读时间和证券余额镜像。战斗和剧情解锁新闻，任务按期结算。后续常驻时间取 `retro_table`。首开勋章参数取国服 1.1.90，复刻参数沿用现行表。商店优先使用部署目录，缺失时用两期货架记录。样本未覆盖的商品编号按目录顺序补齐，两星证券暂按理智的一半向下取整。见[规则](../crates/dtnext-rules/src/activities/events/act13d5.rs)、[首开内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/a6bc8d1458ea4e49bddda4bdd96c54ccb6fc39d7/zh_CN/gamedata/excel)、[PRTS 首开 r431258](https://prts.wiki/w/玛莉娅临光?oldid=431258)、[PRTS 复刻](https://prts.wiki/w/玛莉娅临光2021)和[官方复刻公告](https://ak.hypergryph.com/news/2021090846.html)。 |
| 长夜临光 | `activity.TYPE_ACT13SIDE` 保存议程提案、候选和接取栏，`mission.missions.ACTIVITY` 保存两期各自的长期事务。声望和城市霓虹钥匙沿用库存，复刻继承声望及既有通关状态。分片冻存事务提交后的分区，战斗 WAL 记录实际掉落与每日事务命中。客户端按库存声望和通关记录解锁信息端口。当前内容包省略阵营和报酬抽取权重，服务端按事务发布方、开放阵营及玩家偏好抽取。商业展销优先使用外置目录，内置目录按当期公开价格与库存还原，部分商品编号为本地推定。见[规则](../crates/dtnext-rules/src/activities/side_story/act13side.rs)、[原版（2021）](https://prts.wiki/w/长夜临光)和[复刻（2022）](https://prts.wiki/w/长夜临光复刻)。 |
| 奇象巡展 | 网关处理会场、信息素、交换与拟合，分片结算捕捉、道具和奖励。会场和进行中的拟合保存在进程内。国服 2026 年夏日嘉年华的成功扫描和拟合胜利均有机会掉落道具，确切奖池和权重尚待取证。本地暂用 20% 概率，在标准级和专业级诱引剂、信息素中等权抽取一件，跳过持有量已达内容包上限的候选。抽取以玩家和战斗标识为种子，奖励与背包变更由分片同时提交。见[网关](../crates/dtnext-net/src/arkhub/mod.rs)和 [PRTS r430656](https://prts.wiki/index.php?title=奇象巡展&oldid=430656)。 |
| 愚人号 | 首开、复刻、插曲读取各自的地图和开放期，共享 `deepSea` 探索和关卡进度。复刻按本期宝箱与任务 ID 单独领奖，插曲的限定奖励由记录修复发放。战斗 WAL 保存开战时选用的组件、结算统计及实际掉落。现行内容包省略了部分地图前置，规则按主线索引、公开流程与历史存档恢复。苦鳞酒馆优先使用外置目录，内置目录按公开兑换表和历史购买记录恢复。依据为 2022 首开、2023 复刻和 PC 2.7.91 客户端契约。见[规则](../crates/dtnext-rules/src/activities/side_story/act17side.rs)、[首开公告](https://ak.hypergryph.com/news/2022046448.html)、[复刻公告](https://ak.hypergryph.com/news/2023043553.html)、[PRTS 首开](https://prts.wiki/w/愚人号)和[复刻](https://prts.wiki/w/愚人号2023)。 |
| 揭幕者们 | 2024 首开 `act38side`、2025 复刻 `act38sre` 与常驻曲谱继承关卡和首通记录。关卡与奖励按开战时点选用对应期次，日程单、集市余额和委托各期独立。装配工坊按内容包开放样片与装药，配置持久保存在 `firework`。关卡、奖励和活动进度在所属分片同时提交。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act38side.rs)。 |
| 众生行记 | 2025 首开 `act42side`、2026 复刻 `act42sre` 和常驻别传共用关卡及首通状态。两期限时订单、哄睡指标和甜梦会堂各自结算。`activity.TYPE_ACT42SIDE` 投影订单、日志及可领取标记，`dnExt` 保存北京时间 04:00 的咖啡与赠品档位，以及开战时已接的订单。部署和唤醒按 PC 2.7.91 的 `LogExtraBattleInfo` 与 `buff_template_holder` 判定。分片将结算后的进度与发奖分区一并写入 WAL。工坊入口在关卡结束后的领奖期继续开放，日刷新沿用该窗口。赠品盒默认按已知候选等权抽取，首开货单编号按分组顺序重建。见[规则](../crates/dtnext-rules/src/activities/side_story/act42side.rs)、[PRTS 首开 r448226](https://prts.wiki/index.php?title=众生行记&oldid=448226)、[复刻 r448229](https://prts.wiki/index.php?title=众生行记2026&oldid=448229)和[赠品盒 r431456](https://prts.wiki/index.php?title=铳械工坊赠品盒&oldid=431456)。 |
| 宝石铭刻 | 原版和复刻各按内容包结算，公开活动分区保存续局状态，`dnExt` 保留抽样与过程数据，分片同时提交进度与奖励。见[宝石铭刻规则](../crates/dtnext-rules/src/activities/side_story/act35side.rs)。 |
| 雪山降临1101 | 2025 首开 `act46side`、2026 复刻 `act46sre` 和常驻曲谱共享 OS 关卡、首通记录和积雪清理系统装备。限时战斗按开战时刻选择对应关卡与代币，神谕谜题、观测站后勤处和重建进度分别按期次保存。重建续局状态写入 `activity.TYPE_ACT46SIDE`，随机状态和资源统计保存在 `dnExt`。分片将进度、消耗和实际奖励一并写入 WAL。情报凭证区按配置增加复刻补货，沿用已购记录。关卡和场地依据 PC 2.7.91 内容包与国服两期机制。重建任务抽样、二星代币数量、复刻货号、首件装备自动编入和应急救援包等权是服务端取值。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act46side.rs)、[首开公告](https://ak.hypergryph.com/news/2830)、[复刻公告](https://ak.hypergryph.com/news/2808)、[PRTS 首开](https://prts.wiki/w/雪山降临1101)和[PRTS 复刻 r451253](https://prts.wiki/index.php?title=雪山降临1101_2026&oldid=451253)。 |
| 墟 | 2025 首开 `act44side`、2026 复刻 `act44sre` 和常驻别传共用关卡进度与首通标记，关卡按开战时刻选择各期窗口和掉落表。两期御机便览、相谈室和市场各自结算。相谈室状态保存在 `activity.TYPE_ACT44SIDE.*.game`，随机进度保存在 `dnExt`，分片将关卡、道具、任务和奖励的变更分区一并写入 WAL。相谈室数值取内容表与御影手记，特殊客人出现率、快讯抽样权重和选择结束页的主动结单使用服务端规则。市场优先使用外置目录，内置首开货单的商品编号按同类活动与公开顺序推定。常驻开放时间取 `retro_table`，记录修复随内容包配置开放。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act44side.rs)、[首开公告](https://ak.hypergryph.com/news/6277.html)、[复刻公告](https://ak.hypergryph.com/news/7369)、[PRTS 首开](https://prts.wiki/w/墟)、[PRTS 复刻](https://prts.wiki/w/墟2026)和[御影手记 r402566](https://prts.wiki/w/墟/PRTS御影手记?oldid=402566)。 |
| 崔林特尔梅之金 | 首开 `act29side`、复刻 `act29sre` 和常驻别传共享关卡与首通进度，两个活动期分别保存集谱、查访、任务和商店。战斗按开战期次结算活动掉落、信赖和战报条件，分片将实际奖励和进度一并写入 WAL。常驻关卡和记录修复读取回溯表。见[循心觅迹](../crates/dtnext-rules/src/activities/side_story/act29side.rs)、[任务](../crates/dtnext-rules/src/activities/missions/act29side.rs)和[首开商店](../crates/dtnext-rules/src/economy/template_shop/act29side.rs)。 |
| 泰拉饭 | `activity.TYPE_ACT36SIDE` 保存涂写本、今日食谱与信赖名单。作战和领奖遵守内容包各自的开放期，森西迷宫食堂读取 23 条活动任务，罗德岛健康市集使用模板商店。涂写本按战报记录遭遇的敌人和 `act36side_gain` 食材，满 27 条后可领取 1 枚至纯源石。分片将战斗结算、领奖及进度的变更分区写入 WAL。首通与三星的食谱数量取自 2024 年国服资料。三星常规材料按国服统计的单项产率抽取，历史家具掉落存有总量统计，具体奖池待证实。战败时保留已报告的发现，演习不计入涂写本，两种情形暂无官服样本。见[规则](../crates/dtnext-rules/src/activities/side_story/act36side.rs)、[官方公告](https://ak.hypergryph.com/news/0732.html)、[PRTS 活动 r439070](https://prts.wiki/w/泰拉饭?oldid=439070)、[涂写本 r439069](https://prts.wiki/w/泰拉饭/小刻的吃吃涂写本?oldid=439069)和[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act36side_zone1/act36side_01)。 |
| 无忧梦呓 | 2025 年首开 `act45side` 按内容表开放两批关卡。演出大厅从 `activity.TYPE_ACT45SIDE` 读取人偶、来信与信赖名单。通关 SS-1 解锁大厅，每次确认领取全部已送达且未领取的来信。关卡、任务与信件共用梦境拼图余额，活动状态与实际战斗掉落随分片提交记录恢复。任务和商店开放至兑换期结束，之后按内容表开放情报处理室。卡尔顿美术馆按当期货单恢复，18 个商品编号有历史存档佐证，分组与信物阶梯键按同类商店约定。二星常规拼图采用理智折半向下取整。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act45side.rs)、[官方公告](https://ak.hypergryph.com/news/1488)及 [PRTS 首开 r438905](https://prts.wiki/w/无忧梦呓?oldid=438905)。 |
| 叙拉古人 | 2022 首开 `act21side`、2023 复刻 `act21sre` 和常驻别传共享关卡、人物事项和艺术评论进度。两期宴会菜单和食品安全部独立结算，`activity.TYPE_ACT21SIDE` 反映各期开放标记、通行证余额与信赖名单。别传限定奖励走记录修复。护卫战斗的任务凭证留在 `dnExt`，结算推进 `siracusaMap`，分片将凭证、进度和奖励以变更分区记录到 WAL。见[地图与人物规则](../crates/dtnext-rules/src/activities/side_story/act21side.rs)、[护卫战斗](../crates/dtnext-rules/src/activities/side_story/act21side/battle.rs)、[PRTS 首开 r430601](https://prts.wiki/w/叙拉古人?oldid=430601)和[复刻 r430607](https://prts.wiki/w/叙拉古人2023?oldid=430607)。 |
| 孤星 | 2023 首开 `act25side`、2024 复刻 `act25sre` 和常驻插曲共享关卡进度。两期专项调查、指令目录和代币分别结算，限时秘密区块消耗两枚对应作战许可，常驻在 CW-10 后开放。客户端从 `activity.TYPE_ACT25SIDE` 读取区域进度、转化时间线和指令，`dnExt` 记录游戏日与开战时已接委托。分片将进度和发奖后的分区同时写入 WAL。转化周期取两期内容表，变速时按完成比例延续。历史货单按公开价格、库存和存档编号恢复，缺少样本的商品编号按顺序补齐。技术调查补给默认池使用企鹅物流国服实测权重，二星芯片按理智的一半向下取整。见[规则](../crates/dtnext-rules/src/activities/side_story/act25side.rs)、[首开内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/329840ccabb2d51c5369bd0a68c5293ba2d72a24/zh_CN/gamedata/excel)、[复刻内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/88602c1932bda77950b6f7a0e2df81f5c57119de/zh_CN/gamedata/excel)、[PRTS 首开](https://prts.wiki/w/孤星)、[PRTS 复刻](https://prts.wiki/w/孤星2024)及[企鹅物流样本](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_rhine2)。 |
| 火蓝之心 | 首开 `act3d0` 与复刻 `act11d7` 共用关卡进度，在 `activity.TYPE_ACT3D0` 各自保存阵营、门票、扭蛋币、黑曜石里程碑和扭蛋库存。战斗 WAL 固定开战版本与门票费用，结算记录实际掉落、返票和信赖加成。常驻别传按 `retro_table` 结算。见[活动规则](../crates/dtnext-rules/src/activities/events/act3d0.rs)与[战斗规则](../crates/dtnext-rules/src/activities/events/act3d0/battle.rs)。 |
| 理想城：长夏狂欢季 | 首开 `act20side` 和复刻 `act20sre` 分期开放，继承普通关卡、首通状态和车库装备，各自保存圆形广场、复印本与赛道成绩。常驻别传通过回溯区块进入，工坊按装备回收阈值补齐未持有部件。赛道凭证、车友会候选与代理装配快照保存在 `dnExt`。分片提交奖品和活动状态，跨玩家评选复用持久化社交投递。赛道统计、评级阈值以及后两轮评选和补充包的掉率采用服务端规则。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act20side.rs)、[首开 r431266](https://prts.wiki/index.php?title=理想城长夏狂欢季&oldid=431266)及[复刻 r431269](https://prts.wiki/index.php?title=理想城长夏狂欢季2023&oldid=431269)。 |
| 视相博物馆 | 校验开战凭证和战报，按历史最佳分跨过的评级发放卡券，按珐琅层级推进殿堂勋章。`activity.ARCADE` 保存项目、珐琅和兑换台进度，`dnExt.arcade` 保存待结算凭证与最近回执。见[规则](../crates/dtnext-rules/src/activities/standalone/arcade.rs)与 [PRTS 演化](https://prts.wiki/w/视相博物馆：演化)。 |
| 矢量突破 | 首期 `act1vecb` 使用国服 2.3.61 的 `VEC_BREAK` 契约，通关 3-8 后解锁。八个核心层级与八个控制点的开放时间、前置、驻防人数、积分及 65 档里程碑取自[首开内容表存档](https://github.com/Kengxxiao/ArknightsGameData/tree/a6ef2955a570b2b1d270562543320b7c4c0d30c0/zh_CN/gamedata/excel)，服务端所需字段保存在[首期配置](../data/vec-break/act1vecb.json)。核心 VEC-01 首次结算 230 分、重复结算 50 分，控制点首次结算 60 分。分阶段积分上限为 1600 和 2600，超额积分丢弃。`activity.VEC_BREAK` 保存里程碑、驻防队伍与补给状态。驻防自动激活补给，撤离解除限制，更换需要新队伍重新通过控制点。活动领奖结束后清理活动状态，关卡与勋章记录保留。[国服首开公告](https://ak.hypergryph.com/news/3074.html) · [PRTS 首开规则](https://prts.wiki/w/矢量突破/2024) |
| 矢量突破 V2 | 按 2.7.71、2.7.91 客户端契约接入。赛季战斗期、领奖期、关卡前置、驻防分组与里程碑取自内容表。`activity.VEC_BREAK_V2` 保存驻防、装配和已领奖励。两代共用 `dungeon.stages` 保存通关档位，开战凭证和待替换编队留在 `dnExt.vecBreak`，V2 同时保存成果快照。分片校验战报后以检查式 WAL 一次提交积分、勋章、发奖与凭证。拟生态 VEC-01 官服录像显示首通 100 分、复通 25 分。驻防点编号与人数上限以当前内容包为准。[活动规则](../crates/dtnext-rules/src/multiplayer/vec_break.rs) · [官方拟生态公告](https://ak.hypergryph.com/news/1455) · [PRTS 玩法说明](https://prts.wiki/w/矢量突破) · [首通录像](https://www.bilibili.com/video/BV1qjap6kE1E/?p=1&t=101) |
| 时间啊，向前！ | `act55side` 按关卡表分三段开放。战时新闻委员会保留五份报纸各自的最高销量与版面，合计销量决定自爆榴弹的费用减免档位。关卡及任务发放的失效的记录与商店共用余额。任务和商店开放至兑换期结束，战斗按开战时刻结算，分片保存实际奖励和进度。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act55side.rs)、[官方公告](https://ak.hypergryph.com/news/0787.html)与 [PRTS r450528](https://prts.wiki/index.php?title=时间啊，向前！&oldid=450528)。 |
| 月行水上 | 两段关卡按内容包窗口开放。今日答案！按活动日、通关和前序牌阵解锁，固定阵与家具单次领奖，日常占卜无限次且无奖励。旅行计划使用关卡星级与有效通关次数，旧磁带余额与校园商店同步。分片将实际牌阵、奖励、任务和勋章随玩家分区提交。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act54side.rs)。 |
| 祈愿与矿区 | `PRAY_ONLY` 按内容包签位数选签，每日取最高档发奖，低于 400 合成玉时仅次日加一签。兔子谷 `GRID_GACHA` 每日开采一次，未中追加矿脉，最后一日保底。`GRID_GACHA_V2` 从三处矿脉开始，未中追加两处，命中移除一处并保留最后一处，第 5、10、14 日分别结算阶段保底。三类活动均按北京时间 04:00 换日，随活动状态和余额一次写入 WAL。同日重试补发奖励回执、当前状态与余额。见[祈愿规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/login_variants.rs)和[矿区规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/grid_gacha.rs)。 |
| 慈悲灯塔五周年活动 | `YEAR_5_GENERAL.act1mainss` 复用 EP14 关卡进度。活动期以 1-10 为章节入口，常驻期以 13-22 为入口。限时关卡掉落由 `TimelyTable` 覆盖，急性感染抑制剂与战略仓库余额同步。战备物资积累实扣理智，按内容包十档循环领取，活动结束后保留一周领奖期。符合条件的战斗、领奖和兑换分别按此次提交的分区恢复。见[活动规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/year5.rs)。 |
| 直到大地变成一颗酸橙 | `act53side` 实现 2026 年国服首开。活动关卡按内容包分三段开放，TO-3、TO-5、TO-ST-3 分别开放旅行小记及后续章节，TO-MO-1 保存单场最高击败数。愿望清单按内容包结算 39 项任务，关卡与任务获得的「沿途的点滴」共用旅行者的背包余额。旅行小记在 `arkodc` 保存剧情变量、位置和奖励领取状态，剧情战评级保存在 `dungeon`，待结算凭证留在 `dnExt`。重置保留已领取奖励。分片将战斗实得奖励、进度和蚀刻章作为一次事务写入 WAL。见[活动与旅行小记规则](../crates/dtnext-rules/src/activities/standalone/arkodc.rs)和[愿望清单](../crates/dtnext-rules/src/activities/missions/act53side.rs)。 |
| 四月辑录 | 国服 `APRIL_FOOL` 覆盖 `act3fun` 至 `act7fun`。大厅按内容包显示当期主入口，往期玩法在后续已配置的愚人节窗口复刻，2021 说唱关沿用普通关卡接口。狂弹要塞随战斗结算首通和个人成绩，客户端合并静态榜。主播 U 以战报取得的素材推进直播结局、相机等级和任务，重试返回上次结局。泰拉投资大师课完成教学后开放挑战，达到内容包资金门槛发放奖励。ARKnoNIGHTS 分别记录通关、最快用时和 22 项评价星，AK-4 与 AK-7 通关后开放隐藏关。黑色博士坠落按通关逐关开放，首通奖励取 `StageRewardList`。战斗和直播凭证留在 `dnExt`，进度、实得道具及领取标记由分片一次写入 WAL。见[活动规则](../crates/dtnext-rules/src/activities/standalone/april_fool.rs)。 |
| 断罪者的挑战状 | 国服 `AVG_ONLY` 的 `act8d2` 在 2020 年首开期间由登录和状态同步下发 `activity.AVG_ONLY.act8d2.isOpen`，供大厅触发首读。2021 年复刻下发说唱之夜入口，2022 年起下发当期四月辑录入口，在线跨过窗口边界时同步开放或移除入口。内容包 `story_table` 确定剧情与条件，断罪者、说唱之夜及四月辑录的活动公告剧情按各自首开与复刻窗口提交，分片通过 WAL 保存 `status.flags` 中的首读记录。剧情表没有游戏内完读奖励，原版断罪者由网页兑换。规则使用国服 2.7.91 内容包及 2.7.71 客户端契约。[活动规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/avg_only.rs) · [官方活动页](https://ak.hypergryph.com/whysomysterious) · [PRTS 四月辑录](https://prts.wiki/w/四月辑录#2020) |

四月辑录使用国服 2.7.91 内容包和客户端协议。狂弹要塞计分按歼敌数和耗时拟合，固定榜和首通道具取内容包。主播 U 普通照片强度取客户端样例范围，粉丝增量按存档场均拟合。泰拉投资大师课的连胜字段取本场最长连胜。[PRTS 四月辑录](https://prts.wiki/w/四月辑录) · [主播 U 修炼手册](https://prts.wiki/w/愚人节活动/2023) · [泰拉投资课](https://prts.wiki/w/愚人节活动/2024) · [ARKnoNIGHTS 目标手册](https://prts.wiki/w/愚人节活动/2025)

国服 2.7.91 内容包把首段开放时间标为 8 月 1 日 07:00，北京时间。公告写 12:00，运行以包内窗口为准。首通代币取 PRTS 国服关卡表，两星代币暂按理智的一半向下取整。三星材料按国服样本的单项均值抽取，幸运家具在祥苑冰室主题内等权抽取。补给包权重使用部署配置，缺省等权。剧情战推进采用 TO-P-1 可自然失败、TO-P-2 需至少两星的规则，两场物资箱均需三星。剧情战的推进档位仍待官服战报核对。[官方首开公告](https://ak.hypergryph.com/news/8571) · [PRTS r446979](https://prts.wiki/w/直到大地变成一颗酸橙?oldid=446979) · [国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act53side_zone1/act53side_06) · [幸运家具记录](https://prts.wiki/w/家具一览/幸运掉落历史记录?oldid=430679)

祈愿覆盖内容包中的 2021 至 2026 年各期，签面档位按 2021 龙门幸运墙及 2026 感谢庆典公告，`insureCount` 的更新按存档样本推定。矿区覆盖 2021 兔子谷和 2021 至 2024 年四期 V2，按各期内容包时间开采。V2 奖额取 `DynActs`，字段形状和一基活动日取 2024 卡钳谷抓包。兔子谷的中档奖额、初始两处矿脉、未中新增一处及 `addGrandPosition` 的坐标格式按现有证据拟合，跨日锚点和累计命中保存在 `dnExt.gridGacha`。祈愿签面和两版矿区未中后的普通／中档抽取采用本地权重。[PRTS 画中人公告](https://prts.wiki/w/画中人/活动公告) · [2026 感谢庆典公告](https://ak.hypergryph.com/news/0787) · [PRTS 二周年公告](https://prts.wiki/w/二周年庆典/活动公告) · [PRTS 三周年公告](https://prts.wiki/w/三周年庆典/活动公告) · [PRTS 四周年公告](https://prts.wiki/w/四周年庆典/活动公告) · [PRTS 五周年公告](https://prts.wiki/w/五周年庆典/活动公告)

慈悲灯塔采用 2024 年国服首开规则和 2.7.91 内容包。官服单场结算确认常驻别传计入战备、EP14 三星常规代币等于实扣理智，以及两处余额同步。首三代币和四名干员的 50% 信赖加成按 PRTS，关卡材料概率按内容包展示档位换算。二星代币暂按零结算，绝境战备按主线分类计入。战斗跨活动时点按开战时间归属。补给 VII 的 24 个候选取官服开箱详情，默认抽样按同候选的补给 VI 国服实测拟合为 25% 三级材料和 75% 二级材料，组内等权，部署可覆盖。[官方首开公告](https://ak.hypergryph.com/news/2024041632.html) · [PRTS 慈悲灯塔](https://prts.wiki/w/慈悲灯塔) · [PRTS 五周年公告](https://prts.wiki/w/五周年庆典/活动公告) · [补给 VI 样本](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_9)

火蓝之心以 2019 年 0.7.52 首开、2020 年 8 月复刻为准。扭蛋池、里程碑和复刻情报凭证读取内容包，扭蛋提交冻结发奖后的库存与资产。首开限定日常沿用原任务及领奖 ID，现行包缺表时取 2019 客户端归档。现行客户端的每日任务页面仍依赖本地任务表。有限池按剩余件数加权，无限池按当期公开分类比例抽取，同类奖品按配置权重抽取，权重缺失时等权。嘉年华调整前的 OF-F1 和 OF-F2 代币数量按历史倍率回推。关卡活动货币按三星通关结算，二星数量缺少历史数据。[首开公告](https://ak.hypergryph.com/news/2019084752.html) · [8 月 29 日更新](https://ak.hypergryph.com/news/2019084946.html) · [复刻公告](https://ak.hypergryph.com/news/2020087812.html) · [PRTS 首开 r431710](https://prts.wiki/w/火蓝之心?oldid=431710) · [PRTS 复刻 r434765](https://prts.wiki/w/火蓝之心2020?oldid=434765) · [2019 客户端任务表](https://github.com/barnett2010/ArknightsGameData/blob/7dfa6b30e6c258275b99dea7e5c78ca635aec098/excel/mission_table.json)

落叶逐火的首通素材数量取 PRTS 两期关卡表。CF-1 至 CF-8 三星常规素材按企鹅物流国服样本拟合，两期共用抽样规则，素材 ID 由当期内容包给出。二星常规素材数量待证实。炼金有限池按剩余份数加权，有限池抽完后使用配置的无限池，缺失权重按等权处理。两期内容包均未配置狩猎图鉴收集奖。见 [PRTS 首开](https://prts.wiki/w/落叶逐火)、[PRTS 复刻](https://prts.wiki/w/落叶逐火2026)与[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act24sre_zone1/act24side_01_rep)。

火山旅梦的开放窗口、新品时间、售价档、询价次数和里程碑取内容包。2023 首开表在北京时间 8 月 1 日 12:00 开放，原公告列为 16:00。风情街进货和销量按名次分配，由两期国服营业抓包核对。第三天起的客流增幅及竞争对手出价分布按本地规则拟合。峯联贸易物流补给权重取 488 份国服样本，部署目录可覆盖。汽水瓶任务及镀层所用 `SIMPLE,trap_123_stmbot,be_killed` 根据战报结构推定。活动代币按已确认的三星掉落发放，二星数量待核对。首开商店价格和库存取当期货单，未见于历史购买记录的商品编号按货单顺序恢复。见[首开公告](https://ak.hypergryph.com/news/2023075795.html)、[复刻公告](https://ak.hypergryph.com/news/2976.html)、[补给掉落样本](https://penguin-stats.io/en/result/cn/stage/gachabox/randomMaterial_siesta2)及[首开勋章配置存档](https://github.com/Kengxxiao/ArknightsGameData/blob/00413d0ebb9c765f2d21f80740144f8e35dee2de/zh_CN/gamedata/excel/medal_table.json)。

崔林特尔梅之金采用 2023 首开、2024 复刻和 PC 2.7.91 内容包。循心觅迹与复刻查访追踪按客户端 `EndTime` 截止，任务领奖与商店按 `RewardEndTime` 截止。首开首区起点采用内容包的 12:00，公告记为 16:00。首通数量和首开货单取两期 PRTS 记录，历史商店商品 ID 以存档对照，复刻家具根据内容包转换情报凭证。三星常规素材和重复节符按企鹅物流国服样本拟合，查访补给权重采用本地规则。[首开公告](https://ak.hypergryph.com/news/2023105399.html) · [复刻公告](https://ak.hypergryph.com/news/5147.html) · [PRTS 首开 r430700](https://prts.wiki/w/崔林特尔梅之金?oldid=430700) · [复刻 r430703](https://prts.wiki/w/崔林特尔梅之金2024?oldid=430703) · [查访记录 r441621](https://prts.wiki/w/崔林特尔梅之金/PRTS金律记录?oldid=441621) · [企鹅物流国服样本](https://penguin-stats.io/en/result/cn/stage/act29side_zone1/act29side_09)

月行水上采用 2026 年首开与 PC 2.7.91 内容包，普通区起点为北京时间 9 月 4 日 07:00，公告记为 12:00。今日答案！、旅行计划及校园商店使用奖励截止时间。D1–D5 已到且满足前置条件时可接续补完固定牌阵。塔罗牌按有效重复通关 50% 抽取，阵内优先选未出现的已解锁牌。二星旧磁带按关卡理智的一半向下取整。首通磁带数量、货单价格和库存由 PRTS 核对，商店协议商品键取公开参考目录。三星普通素材按企鹅物流国服样本拟合。[首开公告](https://ak.hypergryph.com/news/9681) · [PRTS r440192](https://prts.wiki/index.php?title=月行水上&oldid=440192) · [PRTS 今日答案！r439393](https://prts.wiki/index.php?title=月行水上/今日答案！&oldid=439393) · [企鹅物流国服样本](https://penguin-stats.io/en/result/cn/stage/act54side_zone1/act54side_03)

水晶箭行动首区采用 PC 2.7.91 内容包保留的 2024 年 3 月 7 日 12:00 开放时间，首开公告为 16:00。集章卡首通及三星常规数量取 PRTS，二星代币数量缺历史样本。CR-1 至 CR-8 三星素材按企鹅物流国服单件均值拟合，信赖倍率采用标准活动的 1.5 倍。陷阱首次解锁提示依据 PC 客户端字段及同模板行为推定。[首开公告](https://ak.hypergryph.com/news/2024021796.html) · [首开内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/c924e11b679b9d2df3a4897eab7d91236b9cf3f2/zh_CN/gamedata/excel/activity_table.json) · [PRTS 水晶箭行动](https://prts.wiki/w/水晶箭行动) · [企鹅物流国服样本](https://penguin-stats.io/en/result/cn/stage/act32side_zone1/act32side_07)

揭幕者们的活动窗口、区域、委托日程与奖励数量使用 PC 2.7.91 内容包。装配工坊在通关 PV-TR-1 后解锁，样片上限及装药前置取 `FireworkData`。战斗及代理读取客户端装配配置。委托使用样片生成可解的本地题面，烟花桶使用内容包奖池及本地奖池回退。首通邀请函数量取两期 PRTS 表，PV-6 的三星常规邀请函按两期记载发 12 张。复刻限定家具由 `replicate_table` 决定凭证转换，期满后使用 `retro_table` 的常驻掉落与回溯轨迹。[2024 首开公告](https://ak.hypergryph.com/news/7306.html) · [2025 复刻公告](https://ak.hypergryph.com/news/5127.html) · [PRTS 首开](https://prts.wiki/w/揭幕者们) · [PRTS 复刻](https://prts.wiki/w/揭幕者们2025)

时间啊，向前！使用 PC 2.7.91 内容包的活动与关卡时间，首日表值为 07:00，公告为 12:00。三批关卡需使用包含 39 条活动关卡记录的完整内容包。三星常规材料和家具出现率取企鹅物流国服样本，TL-1 至 TL-3 使用单项频数，TL-4 至 TL-9 保留联合抽样。家具在当期两套幸运家具内逐件等权，二星代币按理智折半向下取整。乌萨斯汇编集默认在 21 种常规 T3 材料中等权抽取，部署目录可覆盖。商店库存与价格取首开货单，商品键及分组键按同类商店推定。见[关卡样本](https://penguin-stats.io/en/result/cn/stage/act55side_zone1/act55side_04)、[官方公告](https://ak.hypergryph.com/news/0787.html)和 [PRTS 首开货单](https://prts.wiki/index.php?title=时间啊，向前！&oldid=450528#炮火所掩埋的)。

#### 阵地足球锦标

国服 2026 年 `ACT_FOOTBALL` 从 PC 2.7.91 内容包的 `Activity.ActFootballData` 读取 14 关、6 名可入队的预设干员及 55 档奖杯奖励。主线 1-10、关卡前置和 `StageValidInfo` 共同控制晋级赛、淘汰赛和特训赛开放。两种训练效果随特训通关解锁，通过 `/templateTrap/setTrapSquad` 最多装备一种。锦标积分券由非教学关获胜及首胜获取，按当期可用档位封顶为 1500 或 2750，玩家在奖励期通过通用里程碑接口单领或全领。

`activity.ACT_FOOTBALL` 保存最高净胜球对应的比分、奖杯积分和领取记录，关卡状态位于 `dungeon.stages`。开战凭证与最近结算回执保存于 `dnExt.football`。结算核对解密战报中的战斗编号，取消或中断的比赛不计分，正式比赛用双方比分判胜，教学关采用战报评级。分片通过检查式 WAL 一并提交进度、实际发奖和勋章。PC 安装版将常规进球与点球分别写入 `extraBattleInfo`。本服按 PRTS 的净胜球口径将两者相加，用于结算显示和锦标攻势奖章，官服响应的比分字段缺少抓包样本。[活动规则](../crates/dtnext-rules/src/multiplayer/football.rs) · [国服活动公告](https://ak.hypergryph.com/news/0701) · [第二段开放公告](https://ak.hypergryph.com/news/7364) · [PRTS r434049](https://prts.wiki/w/阵地足球锦标?oldid=434049)

#### 次生预案

国服 2025 年 `HALFIDLE_VERIFY1` 使用 `act1vhalfidle`。PC 2.7.91 内容包提供 15 个前哨支点、9 个任命池、33 个营建策略节点、106 条加急指标和 60 档建设促进计划奖励。主线 1-10、关卡前置和日期共同控制开放。作战结算按单关上限发放资源并记录击败领袖的进度。普通支点首建立即启用产线，复战可选择替换。险地只发作战资源。生产每 15 分钟交付，最多积存 48 小时，关卡关闭后仍可在兑换期最后收仓。

`activity.HALFIDLE_VERIFY1` 投影战备、产线、科技和奖励。战斗凭证、结算回执、计时余量、累计任务与任命保底留在 `dnExt.halfidle`。分片在写入检查式 WAL 后发布变更，重复提交相同战报复用回执。任命基础星级权重沿用标准寻访，活动保底按国服说明实现。营建策略即时奖励取当期内容描述与公开节点表。 [规则](../crates/dtnext-rules/src/activities/standalone/halfidle.rs) · [国服首开公告](https://ak.hypergryph.com/news/0716.html) · [PRTS 次生预案帮助 r370059](https://prts.wiki/w/次生预案/帮助?oldid=370059) · [PRTS 营建策略 r431159](https://prts.wiki/w/次生预案?oldid=431159#营建策略)

### 模组任务

任务将开战编队、职业形态和胜利战报与 `uniequip_table.MissionList` 匹配。进度归属自有干员，编成限制纳入助战。所需战报统计缺失时保留原值。结算上限取任务目标，进度写入 `equipment.missions` 与 WAL，首次达标发送 `equipmentMission`。见[规则](../crates/dtnext-rules/src/progression/equipment_mission.rs)与[机制索引](kb/index.md#progression)。

### 奇象巡展画像审核

- 配置 arkhub_pixel_review_token_env 指向保存独立随机 Bearer 凭据的环境变量（至少 32 字符，只允许字母、数字、下划线、连字符）；默认关闭 /pixelArt/review。部署使用反向代理时可设置 arkhub_pixel_public_origin 为实际 HTTP(S) 源站。
- 审核服务对 POST /pixelArt/review 发送 Authorization: Bearer 凭据和 JSON：{"items":[{"uid":"作者 UID","pixel_art_id":123,"status":3}]}。原生 PixelMapStatus 为 0 草稿、1 审核中、2 打回、3 通过；接口只接受审核结论 2 或 3。游戏账号无权调用，无自动内容审核。
- 每批最多 100 个不同 ID，先校验全批归属和已提交状态；各画像与作者状态同一分片事务提交。跨分片不承诺批次事务，临时失败可重试，重复结论不会旋转链接或重复提示。
- POST /activity/arkhub/getPixelArt 最多 100 个 uint64 ID，忽略无权访问或不存在的条目；作者可查看草稿及待审原图。可见的打回条目返回 isBanned=true 和空 URL；下载以当前状态核验，已经颁发的旧链接不会因重新审核而恢复。不回退到外部 CDN。
