# DoctorateNext 架构约束与源码导航

开发流程、检查与提交约定见 [AGENTS.md](../AGENTS.md)。本项目不新增自动化测试。

## 1. 设计约束

- 客户端契约决定 API 方法、路径、字段、响应信封和错误语义。游戏数值以当前内容包为准，机制按同版本客户端、官服实测和 [PRTS 知识库](kb/index.md) 核对。第三方服务端提供行为线索。
- 玩家状态由所属分片独占。网络层负责协议和投递，规则层负责业务变更，分片协调状态发布与持久化。
- 规则显式接收状态、内容包和业务时间。分片记录实际产生的状态，包括已确定的随机结果和后续仍需使用的种子。恢复只应用快照或变更分区。

### 客户端设计取舍

客户端的类型定义和调用点能说明它需要哪些输入、如何读取回包，但不能反推出官服的存储方式、随机权重或事务语义。以下以仓库现有的国服 2.7.91 专题核对为主，类型名用于在本地客户端参考树定位；不把反编译的类结构当作服务端实现模板。

| 客户端设计与证据 | DoctorateNext 现状与取舍 |
| --- | --- |
| **活动公共生命周期 + 类型专属规则。** `ActivityTable.BasicData` 有 `startTime`、`endTime` 和 `rewardEndTime`；`ActivityDetailTable` 按活动类型提供独立数据。 | 活动共用[时间窗](../crates/dtnext-rules/src/activities/shared/window.rs)和[关卡归属查询](../crates/dtnext-rules/src/activities/shared/sidestory/stages.rs)。具体入口选择期次、校验阶段和例外，独立处理解锁、发奖与存档。 |
| **权威状态与一次性表现分开。** `PlayerInitResponse` 接收全量；`PlayerDeltaResponse` 分开承载 `modified/deleted` 和 `pushMessage`；`UIPushMessageHandler` 按路径分发通知。 | **已采用，值得收口。** [状态接口](data/02-player-state.md)计算 delta，`dnExt` 留在服务端。黑流树海的 [节点揭示](../crates/dtnext-rules/src/rlv2/blackstream/mechanics.rs)和[载具移动](../crates/dtnext-rules/src/rlv2/portal/grid.rs)仍分别拼接推送 JSON。可先把跨调用点复用的节点提示收口到少量类型化构造器，保持原路径、载荷、顺序与判定条件。重登只靠状态也能还原地图；不要把通知当存档或 WAL 的业务输入。 |
| **共用流程 + 局部扩展。** 界园选择场景中，客户端的 `RoguelikeChoiceState._SelectChoice` 提交选项 ID，回包后从 `pending.scene` 读取后续；`RoguelikeModuleType` 表示主题模块，例如黑流树海的 `GRID_ZONE`、`WEATHER`、`SCRAP`。见[界园核对](research/rlv2-meta-flow.md#rl05-界园志异)。 | **沿用现有分层，不再加框架。** [规则门面](../crates/dtnext-rules/src/rlv2.rs)复用开局、移动、场景与结算；主题模块只管差异。以后新主题先找需要扩展的阶段；确有多处重复时，再提取窄接口。协议继续接受选项 ID，分岔、可用性判断和随机结果由服务端决定。客户端的战斗插件、UI 状态机不搬进规则层。 |
| **时间快照 + 本地显示。** `PlayerBuildingManufacture` 给出 `lastUpdateTime`、`processPoint`、`saveTime` 等字段，`ManufactInfoViewModel` 另有面向目标时间的快照计算。 | **已采用。** [服务端时间推进](../crates/dtnext-rules/src/base/accrue/elapsed.rs)负责跨边界结算，客户端只需要基线和进度显示。换人、变速、停工等先结算到该边界，再切换条件；不照搬 UI 计时或以客户端进度发货，也不为显示逐秒写盘。 |
| **内容版本与运行状态分离。** 客户端资源按 `resVersion` 取得清单和资源，活动表用稳定标识关联内容。 | **已采用。** [资源发布](resource-updates.md)区分客户端资源版本、发布 ID 和内容包 hash。以后对会跨重启恢复、且新包可能改变结果的长局命令，先确认可恢复的输入是原内容、必要快照还是已确定的结果，再选择最小持久化范围；不要因为客户端更新了资源就用新规则重算旧局，也不为所有模式一律保存整包。 |

集成战略还应保持**确认已读、消费行动、结算发奖**的语义边界：`readEndingChange` 不替代 `gameSettle`，`nodeMission/closeTip` 不替代 `nodeMission/confirm`。后者开启独立领奖场景，而非关闭提示时直接发奖。若后续整理 [`selectChoice`](../crates/dtnext-rules/src/rlv2/choice.rs)，只把前置阻塞条件及其优先级提取到该流程的共用入口；当前从待处理列表定位场景，再按主题判断前方的招募券、远征、收藏品交换或通宝事件，不能改成一律只看队首，也不改存档字符串和事件索引。证据见[地区委托](research/rlv2-meta-flow.md)和[结局提示核对](research/rlv2-recruit-dice-shop.md)。

后续整理黑流树海节点通知时，核对回包和重登看到的地图是否一致。其余三项保留现有做法，等新增主题或跨版本恢复出现明确需求再改。验收重点是客户端可见行为和重放结果不变，而不是抽象覆盖了多少模块。

## 2. 分层架构

| 职责 | 入口 |
| --- | --- |
| 进程启动、配置和时钟 | `dtnext-bin`、`dtnext-config`、`dtnext-clock` |
| Tokio/HTTP 接入、鉴权、契约路由 | [dtnext-net](../crates/dtnext-net/src/server.rs) |
| 按 uid 投递、执行玩家命令 | [分片句柄](../crates/dtnext-shard/src/router.rs)、[执行器](../crates/dtnext-shard/src/execution.rs)、[领域操作](../crates/dtnext-shard/src/player_ops)、[事件循环](../crates/dtnext-shard/src/runtime.rs) |
| 业务规则、玩家状态模型、数据库与 WAL | `dtnext-rules`、`dtnext-state`、`dtnext-store` |
| 只读内容包、协议契约 | `dtnext-data`、`dtnext-contract` |
| 社交与邮件 | [好友关系和红点投递](../crates/dtnext-social/src/lib.rs)、[社交规则](../crates/dtnext-rules/src/social.rs)、[邮件规则](../crates/dtnext-rules/src/mail.rs)，玩家分区写入由 `dtnext-shard` 执行 |
| 管理 HTTP 与 Web 控制台 | [dtnext-manage](../crates/dtnext-manage)，通过分片控制通道访问玩家 |
| 内容打包、契约生成、基准与本机启动 | [tools](../tools)、[scripts](../scripts) |

管理命令及回执从 `dtnext-ops` 引入；抓包 DTO 属于 `dtnext-capture`，插件目录与签名属 `dtnext-plugins`。管理适配仍由 `dtnext-bin` 装配，HTTP 与数据库各自独立。`dtnext-state` 的路径访问、候选态和快照编码分属 `path.rs`、`transaction.rs` 和 `snapshot.rs`，共享现有脏位与底层槽，不将数据库或玩法事务引入状态 crate。

存储层由 [玩家分片后端入口](../crates/dtnext-store/src/player.rs)、[redb](../crates/dtnext-store/src/redb_backend.rs)、[SQLite](../crates/dtnext-store/src/sqlite.rs)和[业务 WAL 文件](../crates/dtnext-store/src/wal.rs)组成。配置通过[配置库](../crates/dtnext-store/src/config_store.rs)读写，独立的社交、账号和房间库使用[辅助行库](../crates/dtnext-store/src/aux_store.rs)。玩家快照与相关业务行仍由分片在同一数据库事务中写入。分片决定何时记日志、落快照和重放。玩家状态模型不依赖数据库，管理面监听及鉴权也不并入游戏 HTTP 接入。

离线[基建规划 CLI](../tools/dtnext-base-plan/usage.md)独立构建，只依赖内容包、玩家内存状态和规则层。实时基建与规划器共用规则层的时间推进。

[卫戍协议离线休整期工具](../tools/stronghold-lab)单独构建，由自身的 Cargo 特性启用实验入口，不从正式服务包开启实验规则。

领域改动按 HTTP 契约、分片执行和规则分层追踪，例如危机合约从 `server/handlers/crisis.rs` 进入分片 `crisis.rs`，规则仍在 `game_modes/crisis/`。旧版多人模式由 `dtnext-match` 独立持有匹配与房间生命周期，`dtnext-net` 只保留连接、线协议和场景同步适配。场景仍是进程态，已冻结的结算通过待发送队列交给玩家分片，不把房间生命周期写入玩家存档。内容包只提供读取和版本范围内的投影缓存；提货券选项池的类型筛选与排序由经济规则持有。

协议契约默认只提供解析、编码、错误与结果。HTTP 接入显式启用 routes；客户端服务码与类型映射放进可选 catalog，分片和默认服务构建都不编译审计索引。服务器时间值由核心时钟提供，两个不同的响应外层在契约层编码。

服务端先打开各分片的状态库并验证 WAL 恢复范围，再把存储交给对应的分片线程。网络与管理投递走有界通道，共用 UID 分片选择。内容包、基建配方、家具索引和邮件种子等只读数据用于实时规则与新角色初始化；应用 WAL 恢复只应用已记录结果，不读取当前内容包。见 [resources.rs](../crates/dtnext-shard/src/resources.rs)。

诊断输出由 dtnext-log 统一：服务入口安装一次 subscriber，既有 HTTP/TCP/分片事件继续使用 tracing；独立工具保留 stdout 结果和进度协议。共享格式、脱敏及轮转适配不负责业务 WAL 或玩家审计。配置与退出边界见[诊断日志](configuration.md#诊断日志)。

玩家库与应用 WAL 有独立的格式边界。运行时启动只读检查已有分片格式；缺少或不匹配的格式标记拒绝启动，不把旧实例当新实例打开。新版用独立 `log_dir`；用于初始化的玩家 JSON 与线上协议形状并不等于数据库内部编码。见[生产切换说明](operations/production.md#检查与切换)。

### 服务端重构方案

游戏 POST 由端点契约绑定到各域的网络函数。玩家操作按领域定义命令、返回类型和周期策略，共用所属分片的执行器。游戏与管理端共用好友编辑模块，普通战斗按阶段调用愚人号和众生行记的活动规则。

```mermaid
flowchart LR
    game[玩家 HTTP POST] --> bind[契约绑定函数]
    bind --> exec[玩家所属分片的执行器]
    admin[管理控制通道] --> worker[分片线程]
    exec --> worker
    room[房间的待结算记录] -->|按玩家投递| exec
    worker -->|在候选态求值| rule[纯规则和领域状态视图]
    worker -->|提交实际结果| store[DTL3 或同库收据事务]
    worker -->|成功后发布并答复| reply[调用方]
```

#### 从烟花委托找到规则

`/activity/act38side/completePuzzle` 的 `handler` 是 `act38side::complete_puzzle`。生成器静态配对请求解析器和同名绑定，绑定把请求转为 `CompletePuzzle`，交给玩家分片。规则在同一个候选态上校验拼图、首次发奖、清除提示并结算勋章。重复提交正确解法返回空奖励。回包函数填充客户端展示字段 `charGet: null`，执行器提供本次 delta。改拼图判定只动活动规则，改协议字段才动契约或绑定。[端点声明](../contracts/endpoints/activity-side-stories.json) · [网络绑定](../crates/dtnext-net/src/bindings/act38side.rs) · [规则](../crates/dtnext-rules/src/activities/side_story/act38side.rs) · [委托进度](../crates/dtnext-rules/src/activities/side_story/act38side/progress.rs)

| 要改的东西 | 目标位置与公开接口 |
| --- | --- |
| 路径、鉴权、请求字段、响应布局 | `contracts/endpoints/`。委托端点的 `handler` 指向绑定函数，生成器将请求解析器与该函数配对，在网络 crate 编译时检查签名。 |
| 客户端数据与领域类型的转换 | `dtnext-net/src/bindings/act38side.rs`。只处理烟花委托的输入、业务拒绝与输出。不同版本的客户端入口可以调用同一个领域动作。 |
| 这期活动能做什么、改哪些字段 | `dtnext-rules/src/activities/side_story/act38side/`。动作、结果、期次选择、存档访问放在一起。内容包查询和纯规则也可供离线工具直接调用。 |
| 排队、物化玩家、周期准备、提交与回执 | `dtnext-shard` 的玩家执行器。它只按执行方式调度。活动 ID、拼图 ID 和奖励结构均由绑定和规则解释。 |

#### 从商店购买找到扣款和发货

`/shop/buyExtraGood` 的绑定选择凭证商店、诊断操作号和协议回包。分片检查账号停售配置，规则在同一个候选态中校验商品、扣除货币、更新限购与库存。执行器用领域结果和该候选态的 delta 准备回包，追加实际变化的分区后发布。模板商店沿用这条提交路径，用自己的目录和规则生成 `itemList`。[购买绑定](../crates/dtnext-net/src/bindings/shop.rs) · [普通购买规则](../crates/dtnext-rules/src/economy/shop_buy/purchase.rs) · [模板购买规则](../crates/dtnext-rules/src/economy/template_shop.rs)

提交方式也取决于商品。正常支付模式下，现金商品和付费礼包按本账号同商品的待领取订单发货，支付事务一起保存玩家状态和收据。商品停售后仍可领取此前已付款的订单。零元限领礼包、票券兑换和开发模式直购走普通玩家提交。[分片购买入口](../crates/dtnext-shard/src/update/shop.rs) · [订单领取](../crates/dtnext-shard/src/pay.rs)

#### 玩家执行器

`ShardHandle::execute(uid, now, operation)` 接收类型化操作，并返回该操作声明的结果。领域操作的业务字段和执行代码位于 `player_ops/<领域>.rs`，较大的领域命令定义在同目录下的 `<领域>/commands.rs`。例如社交操作可直接返回好友数量上限，HTTP 游戏操作通常返回已编码的 `ShardReply`。[分片句柄](../crates/dtnext-shard/src/router.rs) · [执行器](../crates/dtnext-shard/src/execution.rs) · [社交操作](../crates/dtnext-shard/src/player_ops/social.rs)

烟花和购买绑定用 `PlayerUpdate` 配对命令、规则和回包函数。`bind(command)` 将三者组合为同一执行器接受的操作。烟花绑定声明操作号和内容包缺失时的错误，购买绑定选择商店所需的资源与提交方式。普通购买和活动写入都支持内存模式，有存储时按 `Flush` 追加。[类型化更新](../crates/dtnext-shard/src/update.rs)

```rust
let update = PlayerUpdate::new(FIREWORK_UPDATE, act38side::complete_puzzle, encode_completed);
shard.execute(uid, now, update.bind(command)).await
```

普通写入规则接收 `PlayerEdit`、所需的只读资源、业务时间和有类型的命令。对接入层而言，`PlayerEdit` 隐藏底层玩家状态。投影函数只接收领域结果与已经准备好的 delta 字节。执行器用现有候选态提交函数一起准备响应与实际变更。

周期策略按玩家动作声明。`Ordinary` 顺序推进社交和任务周期，烟花 `getInfo` 在此前置刷新后还会初始化进度。`SocialOnly` 只前置提交社交周期，任务领奖在自己的候选态内处理任务跨期。`Skip` 直接进入领域执行体，例如读取好友数量上限。[烟花初始化](../crates/dtnext-rules/src/activities/side_story/act38side.rs) · [任务领奖](../crates/dtnext-shard/src/player_ops/mission.rs) · [社交查询](../crates/dtnext-shard/src/player_ops/social.rs)

入队时，分片句柄将玩家操作、UID、业务时间和回执封装成一个任务。外部支付回调按订单号选择分片，`ExternalPayCommand::try_execute` 向同一有界队列投递支付任务。任务直接执行订单事务，付款账号从分片内的订单记录取得，跳过玩家周期准备。[支付回调](../crates/dtnext-net/src/server/external_pay/mod.rs) · [支付任务](../crates/dtnext-shard/src/player_ops/pay.rs)

分片线程串行执行任务、处理独立的管理控制队列和到期维护，并负责关停。全量同步与基建同步沿用大回包的共享字节和 gzip 缓存，可将压缩与回复交给后台队列。[分片循环](../crates/dtnext-shard/src/runtime.rs) · [同步回包](../crates/dtnext-shard/src/player_ops/sync.rs) · [压缩队列](../crates/dtnext-shard/src/response_gzip.rs)

普通写入按以下顺序完成。执行器以现有 `commit_staged_request` 和 `PlayerWorker::fork_request` 为基础。[现有提交](../crates/dtnext-shard/src/commit.rs) · [玩家候选态](../crates/dtnext-shard/src/player.rs)

1. 按需物化玩家，按绑定的策略处理周期。烟花操作沿用独立的前置刷新。任务领奖把任务跨期与发奖放进同一候选态，社交周期仍沿用原提交边界。
2. 取得候选态，运行规则。响应函数在候选态上准备业务回包、有序推送和客户端 delta。规则拒绝或编码失败时丢弃本次候选态，已经独立提交的前置刷新仍然有效。
3. 计算相对已发布状态的实际分区变化，按端点需要追加 DTL3。普通追加沿用 `Flush`，需要同步落盘的回执沿用 `Sync`。允许纯内存运行的动作和有变更就要求存储的动作分别声明。追加失败时停用故障写入端，保留已发布状态。
4. 提交成功后发布候选态与相应缓存，再交付已准备好的回包。如果本次唯一变化是消费待发增量，也要发布这次消费，可跳过空 WAL。队列拒收可以明确报告未受理。入队后丢失回执则结果待确认。烟花首通可凭完成标记防重。允许重复购买的商品若没有请求级收据，自动重发会再扣款，应先查询订单或同步玩家状态。

#### 玩家状态由谁写

保留一份真实玩家状态和现有分区写时复制。给规则暴露按用途借用的视图，给分片保留候选态提交权。玩法私有视图放在玩法目录，例如 `FireworkProgress` 只负责按期次读取委托、保存提示和标记完成。活动借用奖励、勋章接口修改其各自拥有的数据。操作同一玩家的多个领域顺序借用同一候选态，任何一步拒绝都能整体丢弃。[钱包与库存](../crates/dtnext-state/src/economy.rs) · [候选态共享方式](../crates/dtnext-state/src/transaction.rs)

[资源收支](../crates/dtnext-rules/src/economy/item.rs)按钱包币种、库存物品或消耗品实例定位余额。多项成本按实际余额合并后校验，到账溢出或余额不足时丢弃候选态。龙门币实扣推进回流和限时任务，制造站在收货时按实际产出结算，预扣和退款不计。依赖来源的事件由业务入口触发，例如领取昨日信用、干员养成和作战消耗理智。

| 一次提交可以产生的结果 | 所有者与寿命 |
| --- | --- |
| 玩家分区的最终值 | 分片以 DTL3 变更分区或完整快照恢复。未识别的存档字段沿原分区透传。快照按持久化脏位写库，检查点持久化后才回收覆盖的日志。 |
| 客户端全量、修改和删除 | 状态投影维护单独的客户端脏位和待发删除，按实际响应消费。`dnExt` 可持久化，只对服务端可见。 |
| 奖励展示、按序推送、业务结果码 | 领域返回有类型的结果，绑定按契约编码。一次性展示随本次响应交付，重登所需的进度另有对应的玩家字段。 |
| 本地业务收据 | 邮件领取、付款发货等仍用同分片数据库事务提交玩家变更与业务记录。收据决定是否已入账，重复请求的响应由各自契约决定。已领邮件返回空奖励，支付还区分发货与收据是否已展示。[邮件](../crates/dtnext-shard/src/mail.rs) · [订单](../crates/dtnext-shard/src/pay.rs) |

这一区分允许淘汰玩法自行调用 `take_delta_part`、自行构造 WAL JSON 和直接发布玩家的路径。新视图只为真实的第二个调用方或必须保护的不变量引入。动态活动字段可通过有范围的子树借用访问，保留缺字段、显式 null 和未知字段的区别。[客户端增量](data/02-player-state.md) · [DTL3 结果格式](../crates/dtnext-shard/src/partition_wal.rs) · [分片快照](../crates/dtnext-shard/src/storage.rs)

#### 超过一个玩家或一种玩法时

| 真实用例 | 修改应落在哪里 |
| --- | --- |
| 一场普通战斗影响多个活动 | 扣费前冻结本场活动输入。愚人号保存期次和已装备组件，众生行记保存期次和已接订单。发奖前，各活动按原有顺序调整掉落。发奖后，活动从同一候选态和已到账的奖励更新节点、任务与有序推送。旧的众生行记无订单凭证可按开战时间还原期次。扩展沿用普通战斗的 DTL3 提交和恢复。[开战凭证与结算输入](../crates/dtnext-rules/src/combat/battle/activity.rs) · [愚人号](../crates/dtnext-rules/src/activities/side_story/act17side/battle.rs) · [众生行记](../crates/dtnext-rules/src/activities/side_story/act42side.rs) |
| 游戏和管理面都能编辑好友 | 启动层将同一个 `dtnext-social` 实例注入两个入口。游戏和管理端各自鉴权、解析参数并映射领域拒绝。申请、处理、删除、备注和星标由一个写入者校验并提交双方涉及的关系行。管理名单通过分片控制通道读取可选昵称。[好友编辑](../crates/dtnext-social/src/lib.rs) · [管理适配](../crates/dtnext-bin/src/management/backend/friends.rs) · [游戏适配](../crates/dtnext-net/src/server/social.rs) |
| 联机结算、双人交换 | 房间模块拥有房间和冻结的结算，交换协调方拥有已经持久化的决定。参与者以结算或交换身份在自己的分片提交状态和防重记录，确认后协调方才清理待办。后台重启从未确认项续投。TCP 连接、房间状态、双边决定各有自己的生命周期。[联机待投递队列](../crates/dtnext-match/src/outbox.rs) · [交换提交](../crates/dtnext-shard/src/arkhub/exchange.rs) |

服务器启动负责装配这些所有者。普通玩家调用的依赖方向是 `net → shard → state/store`，绑定引用纯规则，规则只依赖状态与内容等基础类型。管理面沿独立控制通道访问玩家。单玩家动作没有社交库、房间锁或网络句柄；确需跨所有者时，由对应的协调模块安排提交和补投。

#### 迁移范围

| 批次 | 实现范围 |
| --- | --- |
| 1 · 烟花委托，已迁移 | 三个端点共用玩家执行器，已移除旧的委托命令、分片枚举项、周期表项和专属分发分支。烟花装配工坊继续使用自己的命令和入口。 |
| 2 · 商店购买，已迁移 | 15 个 `/shop/buy*` 和 `/templateShop/buyGood` 已接入玩家执行器。普通购买按实际变更提交 DTL3，付费直购沿用订单收据事务。商店列表由查询操作按需触发轮转。 |
| 3 · 战斗活动扩展与好友编辑，已迁移 | 愚人号和众生行记持有各自的结算规则，普通战斗结果共用有序活动推送。游戏端和管理端使用同一组好友命令，关系库负责红点续投。 |
| 4 · 全部玩家操作，已迁移 | 各域的类型化玩家操作共用分片执行器。跨玩家协调方按参与者投递操作，同库业务收据由各自的事务处理。八个支线活动的 35 个端点在这一批接入类型化绑定。[支线活动绑定](../crates/dtnext-net/src/bindings/side_story.rs) |
| 5 · 全部游戏 POST，已迁移 | 824 个 POST 均由契约声明输入和绑定函数，覆盖账号、支付回调、媒体上传及玩家操作。[端点清单](../contracts/endpoints/) |
| 6 · 全部游戏 GET，已迁移 | 两个服务器时间端点、图库缩略图和 ArkHub 像素画下载均由契约绑定到所属领域。图片查询的字段与解码规则在端点清单中维护。[查询契约](data/03-protocol.md#请求体与路由) |
| 7 · 签到与图库的 POST 请求类型，已迁移 | 24 个活动签到及开服领奖端点、5 个图库端点使用具体请求类型。网络绑定向玩家执行器投递领域动作，签到投票计数、重试时的状态补发和图库图片提交均按动作处理。[签到动作](../crates/dtnext-rules/src/activities/attendance/activity_checkin/action.rs) · [图库操作](../crates/dtnext-shard/src/player_ops/gallery.rs) |

这次入口迁移沿用客户端协议、玩家分区、DTL3 格式以及完成标记、收据和辅助行的键与含义。两版均能读取对方的存储结果时，可停收新写入、排空已受理消息并正常关服，再切换构建。改变持久化语义需要单独的切换设计。

新增玩法动作时，从契约定位网络适配，在对应领域声明玩家操作和提交方式。恢复按已提交的分区结果进行。

## 3. 请求生命周期

1. 网络层按契约鉴权并解析请求，再投递到玩家所属分片。`execute` 异步等待有界队列容量。卫戍 TCP 用 `enqueue_operation` 在同一截止时间内分别等待入队和回执。ArkHub 交换用 `try_execute` 区分队列拒收与受理后丢失回执。基建同步、制造、贸易与回收共用基建命令。[基建路由](../crates/dtnext-net/src/server/building.rs) · [基建命令](../crates/dtnext-shard/src/player_ops/building/commands.rs)
2. 分片按需恢复玩家。写操作先完成校验，再扣费、发奖或推进状态。
3. 准备态流程依次执行 `fork → 规则与响应 → WAL → 发布候选状态`。检查式追加失败时不发布候选状态。见 [commit.rs](../crates/dtnext-shard/src/commit.rs)。WAL 只保存经过校验的分区结果或全部状态，不保存需要调用规则的旧指令。普通作战仍由所属域准备候选结果，和其他玩法共用恢复协议。
4. 账号全量、在线状态与推送同步共用[推送汇集与提交](../crates/dtnext-shard/src/sync.rs)。分片在请求候选态收集各入口对应的通知。三个入口都读取报纸解锁，全量和推送同步还读取基建、保全及系统通知。分片编码响应，再将本次分区变更写入 WAL 并发布。编码或 WAL 失败可重取待发通知。普通与集成战略助战按请求玩家串行刷新，成功获取并组装候选后才推进冷却与轮换。候选共用有序账号目录，启动从分片库和 WAL 恢复，物化、导入及内存模式淘汰即时更新；只有成员变化后才重建共享快照。候选轮换仍按原来的全局顺序，陌生人先按索引截取，不为每次查询扫描分片库。见[玩家响应](../crates/dtnext-shard/src/player)。

`server.rs` 查到端点后，把公开 GET 的查询字符串和本次业务时间交给生成的 GET 分发函数。POST 按端点鉴权，在大小与时间限制内读完正文，再将 `PostContext` 与请求字节交给 POST 分发函数。两个入口都按契约准备输入并静态调用 `域::动作`，绑定签名由编译器校验。单玩家 POST 绑定通过 `ctx.player()` 取得当前玩家的分片、业务时间和响应状态码，跨玩家绑定按实际参与者投递操作。[网络入口](../crates/dtnext-net/src/server.rs) · [分发生成器](../tools/contract-gen/src/contract/render.rs)

路由表按路径与 HTTP 方法排序，精确二分查找；已注册和已实现的判定不变。没有轮转或写入的商店查询直接借用玩家状态，只在生成响应时复制可见的商品项；可能触发轮转的分支仍走原候选态和 WAL。同步中的角色模板通知仅按存档顺序读取需要的字符串字段，不展开整个干员列表。

## 4. 玩家状态与 JSON 投影

`PlayerState` 保留实际 JSON 形状和未知字段，共享原始分区字节，按需解析。准备态按分区写时复制。状态修改走 `dtnext-state` 接口，同时维护 delta、投影缓存和独立的持久化脏位。钱包、顶层库存与 `dungeon.stages` 使用类型化写入；整分区恢复只在持久化、种子和明确的数据修复边界使用。`dnExt` 保存服务端扩展，从客户端全量和 delta 中排除。大响应复用分区字节和缓存，全量与基建缓存还受时间和版本影响。见[玩家状态](data/02-player-state.md)。

账号同步只复用输入未变的计算。回溯活动和轨迹清单跟随内容包实例缓存。分片只记住无变更的回溯检查，内容包、`retro` 或 `dnExt` 分区变化、时间早于检查时刻、跨游戏周或到达下一次活动或轨迹开放时间时重新计算。签到领取始终独立检查。分区标记按槽树或原始字节及范围比较，不解析存档，不参与持久化。

卫戍协议先推进赛季，再核对棋池。仅当前一次核对没有改写阵容，且内容包、活动数据、活动与版本标识、干员名册和阵容对象均未变化时，才跳过棋池重算。对象标记使用弱引用，随候选态发布，不写入存档。房间、商店和直接操作棋池的请求继续执行各自的检查。

拥有数据的 JSON 文本解码统一走 [dtnext-json](../crates/dtnext-json/src/lib.rs)，由 Rust 移植版 `simd-json` 解析；PRTS 快照工具仍使用独立的官方 C++ simdjson。解码使用临时缓冲，不改抓包、验签或持久化可能复用的原始字节。超过 64 KiB 的类型化输入直接读入目标类型，避免同时构造 SIMD Tape 和整棵中间 JSON 树；动态 Value 的路径不变。涉及浮点舍入、部分转义、深度限制、类型及错误位置兼容时回退原解码器。序列化、`Value` 数据模型、正式签名解析及借用原片的路径继续使用 `serde_json`；浏览器、Lua 与脚本的原生 JSON 接口不接入这一 Rust 层。不能由选用 SIMD 推断整条路由响应变快。

## 5. 协议与契约生成

在 `contracts/endpoints/` 的相应文件维护端点，新增清单文件时将其路径加入 `contracts/endpoints.json` 的 `files` 数组。生成器校验各清单后生成路由表、输入解析、GET 与 POST 绑定分发以及响应编码。字段声明和修改步骤见[协议契约](data/03-protocol.md)。

## 6. 内容包与资源发布

构建期提取官方资源并生成 schema 和索引，运行期 mmap 读取 FBO 与索引，JSON 载荷按各自格式读取。启动时沿用所选发布在校验阶段打开的内容包，再叠加配置指定的自定义内容。资源发布 ID、内容包 hash 和客户端资源版本分别标识不同对象。见[内容包](data/01-tables.md)和[资源更新](resource-updates.md)。

## 7. 管理面与配置

`dtnext-config::Config` 定义配置，TOML 通过 `--config` 加载。本地业务配置首次导入前先校验待补缺的文件，公告、跑马灯与签到开关按文件内容更新。这批变更在同一个配置库事务中提交。管理面使用独立监听、线程和凭据，经分片控制通道读取玩家状态。管理 CLI 归入管理面包，只作为回环 HTTP 客户端，不链接游戏网络、分片或数据库。新增运营写命令经分片执行并记录 WAL。见[管理面约束](gui-design.md)。

## 8. 持久化：日志即事实

- 配置 `log_dir` 后，玩家状态库与应用日志各有格式边界；redb 和 SQLite 共用玩家分区接口。启动先只读核对格式标记、数据库结构和应用 WAL 帧格式。旧格式不迁移、不改写，也不当作空档。离线快照读取和正常物化使用同一行解码器。
- 钱包、顶层库存与待结算战斗数据在库内采用各自的版本化投影；其他分区也有明确的行版本。客户端全量、增量与人工 JSON 导入、导出仍走原有 JSON 边界，不能把磁盘行直接发给客户端。
- 玩家写操作在候选态执行。应用 WAL 使用 `DTL3` 帧和版本化结果：首次物化的玩家先记录初始化快照，其后记录变更分区。恢复只应用快照和分区结果，不调用当前规则、不重抽随机数、不查询当前内容包，也不从当前种子补旧局。旧帧与未知版本不进入恢复。普通追加和强制落盘保持各提交入口指定的耐久级别。
- 分区比较跳过共享的槽树，按 JSON 值判断差异。变更视图持有候选态的分区根，生成客户端 delta 不影响视图。分片复用 JSON 和 LZ4 缓冲区，按存档键序写入已规范化的字段名前缀和简单值。含转义的字符串、非规范数字和非空数组按 JSON 值重新编码，不能直接拼接原始分区。钱包与库存沿用恢复校验，编码时计入外层容器和数组的嵌套深度。分区解析或编码失败时不追加日志、不发布状态。
- DTL3 帧内的结果可为 JSON 原文或 `LZ4\0`、小端 u32 原文长度和 LZ4 块。仅在压缩后连同头部更小且原文大小处于编码器限定范围内时压缩。帧 CRC 覆盖实际写入的载荷，预检与恢复共用长度检查、解压和结果解码。仅识别 JSON 原文的程序无法读取含压缩帧的日志，回退时使用切换前的一致备份。
- 从检查点验证连续序号及完整帧校验，按玩家惰性恢复。快照按脏分区写入，同批覆盖序号落盘后才回收已覆盖的日志；未覆盖部分和原始坏日志均不当作成功。见 [应用帧](../crates/dtnext-store/src/wal.rs)、[分片快照](../crates/dtnext-shard/src/storage.rs)、[结果编解码](../crates/dtnext-shard/src/partition_wal.rs)。
- 写入前检查完整结果帧的 JSON 嵌套深度。启动预检顺序读取并校验每一帧，取得状态库检查点后建立待恢复索引。物化时按玩家基线解码尾部结果，遇到缺失的初始快照或非法分区即丢弃整份候选态，并保留待恢复记录。
- 正常关停会等待全部分片退出。最终快照失败时仍尝试同步并关闭 WAL，任一分片失败都会使进程以非零状态退出。未配置 `log_dir` 时可以在内存中建档、刷新周期和进行普通作战，退出后进度不保留。跨玩家收据仍需持久化。
- 邮件领取和付款发货可在所属分片库内一次提交玩家变更与业务收据。跨分片交换和联机结算使用各自的提交决定或待发送队列，参与方按身份独立提交并防重；不宣称跨玩家的数据库事务。断线重连不能代替持久化收据。见 [邮件](../crates/dtnext-shard/src/mail.rs)、[订单](../crates/dtnext-shard/src/pay.rs)、[交换提交](../crates/dtnext-shard/src/arkhub/exchange.rs) 和 [多人待发送队列](../crates/dtnext-match/src/outbox.rs)。

战斗的共用部分按职责集中：[战报解析与统计投影](../crates/dtnext-rules/src/combat/battle/report.rs) 归规则层，[普通关卡事务](../crates/dtnext-shard/src/quest_battle.rs) 和 [战役、密录、回放及训练接线](../crates/dtnext-shard/src/combat.rs) 归分片，[战斗请求辅助](../crates/dtnext-net/src/server/handlers/battle_support.rs) 归接入层。共用解析和回包不合并各玩法的开战条件、失败返还、奖励或重放记录。

## 9. 规则层

规则源码按领域分组：`activities` 放限时活动及其专属状态，`multiplayer` 放多人玩法与协作规则，`game_modes` 放危机合约、演算等独立模式。常驻规则分为 `base`（基建）、`combat`（关卡与战斗）、`economy`（物品、商店及寻访）、`progression`（任务、勋章及剧情进度）、`account`（玩家、干员及社交）。集成战略继续沿用 `rlv2` 的主题目录，共用基础模块留在 crate 根。目前 `lib.rs` 仍向分片和工具重导出原有路径。

规则层不做 IO、不直接读取系统时钟，影响结果的遍历保持确定顺序。新增写操作经分片的候选态提交；业务标识仅供诊断，恢复不根据标识重新执行规则。

普通关卡结算与剧情通关共用[关卡进度](../crates/dtnext-rules/src/combat/stage_progress.rs)中的开放条件与解锁链。战斗勋章的计数与授予归入[战斗勋章](../crates/dtnext-rules/src/progression/medal_progress/battle.rs)。

### 基建

分片协调业务时间、内容包、WAL 和下次事件时间。实时同步调用 `tick_elapsed`。版本开关由[激活表](../crates/dtnext-rules/src/base/building_timeline/activation.rs)统一声明；先读全部启用条件，再按原顺序在时间推进前后执行，最后按需重算技能投影。规则按业务秒分段，首次接管导入档沿用房间基线，之后先以旧速率结算到变化边界，再重新计算技能。`dnExt.building.elapsedThrough` 防止重复或逆序结算。制造与贸易的 10 条[计时命令](../crates/dtnext-shard/src/building/timed.rs)共用候选态提交。独立基建同步以 `OP_BUILDING_ELAPSED_RECYCLE` 标识本次操作，将实际变更分区追加到 DTL3 后发布。见[共享基建时钟](../crates/dtnext-rules/src/base/building_timeline.rs)、[时间推进](../crates/dtnext-rules/src/base/accrue/elapsed.rs)。旧格式实例的处置见[生产切换说明](operations/production.md#检查与切换)。

客户端[响应适配](../crates/dtnext-shard/src/player/building.rs)按制造、贸易、设施、人员、加工、社交和专精划分，共用结算前的时间推进。制造收取、换配方和取消按实际收取的产物更新任务、勋章与工作日志。贸易的三种交付入口共用逐单回执，统计只消费成功交付的订单。

`building_skills.rs` 负责技能解析、档位与作用域，效果在各设施规则中计算。资源点先汇总原始产出，再按无环依赖派生新点数并保留来源。信赖气泡模式启用后，进驻气泡每日 04:00 生成，副手和活动室气泡每日 04:00、16:00 生成。版本差异、字段投影和概率的证据边界见[基建技能审计](audit/building-skills-2026-11-22.md)和[版本定义](../crates/dtnext-rules/src/base/building_timeline/activation.rs)。源码见[技能解析](../crates/dtnext-rules/src/base/building_skills.rs)与[资源点](../crates/dtnext-rules/src/base/resource_points.rs)。

基建资源点可以从已解析的在岗技能或存档收集，人员分组、原始产出和技能转化共用同一套计算。按 PC 2.7.91 的设施类型，工作成员统计排除宿舍、活动室、走廊和电梯。PRTS 将舱室、走廊及电梯间区分为三种区域，只有舱室可以建造功能设施。[资源点实现](../crates/dtnext-rules/src/base/resource_points.rs) · [PRTS 罗德岛基建 r440697](https://prts.wiki/w/罗德岛基建?oldid=440697)

### 常驻玩法

| 玩法 | 状态与执行入口 |
| --- | --- |
| 连续代理 | 2024 年国服协议通过 `battleType=1` 开始连续作战；当前服务端接受 2 至 10 场。通关 TR-6 后，可在支持代理的已三星关卡使用。开战扣不可退的理智，通关时扣余款。续战复用单场结算并创建下一张凭证，每场的奖励和进度即时入账。终局汇总已结算奖励。当前场次、历史奖励和最近的重试回执保存在 `dnExt.battle.pendingBattle.continuous`，与玩家分区同批写入 WAL。见[连战规则](../crates/dtnext-rules/src/combat/battle/continuous.rs)及[初版官宣](https://ak.hypergryph.com/news/2023105399.html)。 |
| 隐秘战线与尘封密室 | 通关 14-5 和 14-23 分别开放两套玩法。战线在 `mainline.explore` 保存小队、在局决策、历史、继承和 27 项任务。密室在 `mainline.charVoiceRecord` 保存入场及五条留言的领奖状态，首次进入发放魔王。EG-6 读取关卡表的特殊条件，记录自有阿米娅的两次三星通关和 14-23 的剧情进度，领取地图源石后可播放。战线任务、EP14 战斗和剧情通关可解锁留言。进度与奖励随玩家分区提交，限时开放与常驻共用存档。见[规则入口](../crates/dtnext-rules/src/combat/fifth_anniv.rs)、[隐秘战线](https://prts.wiki/w/关卡一览/主题曲/隐秘战线)和[尘封密室](https://prts.wiki/w/关卡一览/主题曲/尘封密室)。 |
| 集成战略 | 分片通过 `rlv2` 执行集成战略的实时规则。开局、探索、战斗、特殊区域和结算各自管理生命周期。通用阶段模块位于规则门面下：开局投影见 `opening`，场景与选项见 `scene`，内容表读取、抽样和背包状态写入分别见 `content`、`random` 和 `inventory`；主题专属规则按 RL01–RL06 分别归入 `phantom`、`caerula`、`sami`、`sarkaz`、`jiyuan` 和 `blackstream`，地图生成仍由 `rlv2_map` 负责。客户端状态写入 `current` 与 `outer`，随机状态和探索控制信息留在 `dnExt`。见 [规则门面](../crates/dtnext-rules/src/rlv2.rs)、[局外与黑流树海](research/rlv2-meta-flow.md)、[区域与零件](research/rlv2-zone-reward.md)、[商店与应急助力](research/rlv2-shop-data.md)。 |
| 傀影与猩红孤钻 | RL01 复用 `/rlv2` 的开局、移动、战斗、商店和结算请求。地图按层生成，事件和已取得的路线藏品决定第五层首领、是否续行和第六层首领。开局、分队、深入调查目标及幕后筹备读取主题内容包。分片根据战报结算，并将已确定的分区结果写入 WAL。盲目节点真值、未领取剧目的真实 ID 及本局投资故障放在 `dnExt`。规则按重返古堡更新后的国服口径，事件基准权重和投资故障概率采用本地取值。[规则与数值](https://prts.wiki/w/傀影与猩红孤钻) · [重返古堡公告](https://ak.hypergryph.com/news/8506) |
| 岁的界园志异 | 主地图、岁兽残识和五条结局沿用集成战略节点、待处理事件和战斗结算流程。钱盒、投钱、岁时、残识节点与局外进度按客户端结构投影。重投次数、事件检定、筹谋后续事件、残识返回点、祸乱战斗种子和累计动作快照及挑战计数留在 `dnExt`。投钱确认、开局和区域切换保存各自的分区结果，战斗结算记录本次动作快照及所需计数。见[界园规则与证据](research/rlv2-meta-flow.md#rl05-界园志异)。 |
| 保全派驻 | `tower` 投影对局与赛季，`dnExt.tower` 保存战斗凭证、待入库报酬和独立的无助战纪录。规则按对局、编队与奖励组织，分片通过检查式分区 WAL 原子提交状态和物品，重放恢复已生成的候选与发放结果。见[保全派驻](research/tower-spec.md)。 |
| 卫戍协议 | 个人局固定开局内容包并将局内状态保存在所属分片的 `dnExt`。联合换房在一次房间事务中更新席位与匹配索引。从联合排队转入个人局时，房间库暂存旧席位与队列，分片同步写入开局回执后确认切换。中断后按回执完成切换或恢复排队。分片同步落盘进度、余额与结算收据后，房间库才确认席位入账。HTTP 与独立 TCP 处理契约和投递。见[卫戍协议专题](research/stronghold-spec.md)。 |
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

种子或导入邮箱可给普通收藏邮件附 `archiveExtra`（原生 `MailArchiveItemData`，`id` 必须与 `collectionId` 一致）。玩家实际读领后将详情随邮箱一并持久化，只通过 `/mailCollection/getList` 的 `extra` 发给本人；删除原邮件不会丢失详情。未配置不生成官服历史邮件。

国服 2024 年二连、三连、六连抓包用于核对 `/quest/battleContinue` 和普通 `battleFinish` 的响应。续战的可返理智为当前场可免的部分加未开战场次的费用。按 DT-7 二连样本，已有理智盾在开战时占用，成功后归还。连续代理的失败与主动放弃缺少同期回包，服务端按终止本串、保留已完成奖励处理。2025 年推出的代理指挥+使用 `battleType=2` 和 `multiple.battleTimes`：一次战报结算，三星且未接管时按所选倍数扣理智、独立抽样发奖；两星或接管按一场处理，战败或中途放弃不扣理智。与连续代理共用已解锁、关卡范围及开战时全部理智检查；多倍开战凭证和结算按分区写入 WAL，不改变旧连续代理的失败扣费规则。[连续代理前瞻](https://www.bilibili.com/read/cv27409411/) · [六周年公告](https://ak.hypergryph.com/news/3062) · [PRTS 代理指挥](https://prts.wiki/w/新人入门)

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

隐藏访客任务 `basenpcline_8/9/14/16/19` 的内容表记录只有标识和展示配置。基地 5 级样本中第 8、9、14、16 项尚未完成，历史参考档中这四项已完成，但该档 29 个关卡也已全部通关。第 19 项见于上线日内容表，在这两份进度样本中均未出现。各项的首次触发仍需对应操作的官服前后 delta。待开发区拼图、跨天派遣场景和奖池配对、临时招募池仍需国服实战对拍。 [官方基地建设说明](https://web-news.hypergryph.com/api/bulletin/8522?code=sandbox_2) · [历史参考档](https://github.com/pfyy/OpenBachelorS/blob/1d577f2/data/sandbox_tmpl.json) · [上线日内容表](https://github.com/pfyy/OpenBachelorS/blob/71cbe6e/res/excel/sandbox_perm_table.json)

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

好友隐私写入原生 `setting.friendPrivate`，开启时拒绝新的好友申请，不删除已有申请或好友。扫码名片使用真实目标账号和请求者视角的关系状态；读取不改关系或发申请。其他玩家的公开名片按 `showBirthday` 决定是否显示实际生日。见[扫码加好友官宣](https://ak.hypergryph.com/news/5101)和[社交协议](data/03-protocol.md)。

生日只绑定真实月日（接受 2 月 29 日），同值重试不重新写入，已绑定后不能改值；不记录出生年份或在绑定时发礼。分享确认读取内容包的分享任务、开放时间、次数上限和奖励，合并提交计数与发奖；当前名片分享没有配置奖励。只处理客户端确认，不代发到第三方应用。

### 剿灭与回流训练

公共全开和轮换由 `campaign_table` 投影。回流专属全开使用可信存档中已生效的原生 `backflow.currentV2.campaignFullOpen` 权益。首次按存档最近登录所在游戏日和 `remain` 换算截止时间，无可靠登录时刻则使用回流起始游戏日，并以 `finishTs` 为上限。截止时间冻结在隐藏分区；全量与状态同步刷新客户端的 `today/remain` 和 `campaignsV2.open.training`。已结束轮换图按训练开放，保留主线和关卡前置，不发周合成玉、不授权扫荡；当前委托与未来轮换不受影响。公共全开优先展示原有组号，不为回流伪造公共组，也不猜测公共全开是否暂停专属倒计时。开战时记录关卡类型，过期后已开始的对局仍按训练结算。

导入时可在服务端信任的玩家快照中保留 `backflow.open=true`、`currentV2.start/finishTs` 及 `campaignFullOpen.today=true/remain`。这条链路不实现整套回归任务，也不把达到某个离线天数等同于获得剿灭权益：公告未公开该专属权益的准确授予门槛。见[剿灭规则](../crates/dtnext-rules/src/combat/campaign.rs)、[回归系统官宣](https://ak.hypergryph.com/news/6252)及[历史剿灭审计](audit/campaignV2-2026-11-16.md)。

## 限时活动

活动玩法和领奖分别遵守 `activity_table` 的开放期、奖励期。登录与签到由分片按北京时间 04:00 推进。活动进度、奖励与领取标记随玩家分区一同提交，全服计数和玩家状态落同一分片事务后再汇总。业务覆盖见[审计导航](audit/README.md)，活动勋章见[模板实现](research/activity-medal-implementation.md)。

### 活动基础层（设计）

「活动基类」采用普通数据类型与可选能力组合，不规定全活动共用的玩法状态，不用带大量空钩子的基类。首批覆盖 Side Story；签到、联机、跨玩家或全服计数继续由各自领域处理，只复用适合它们的时间窗等纯规则。

| 层 | 职责 | 归属 |
| --- | --- | --- |
| 活动定义 | 识别活动家族与实际期次，读取内容包类型和开放／领奖窗口，按活动声明的策略选择期次 | `dtnext-rules::activities` |
| 活动能力 | 按需接入关卡初始化、钱包、任务、商店、战报和推送；每项能力只交给原有的业务入口调用 | 现有通用模块及各期规则 |
| 生命周期与提交 | 按既有入口和顺序初始化／刷新，以候选状态执行规则，检查式追加 WAL 成功后发布状态和响应 | `dtnext-shard` |
| 协议 | 保持现有路由、请求校验、响应编码和推送字段；不把传输细节交给规则层 | `dtnext-net`、`dtnext-contract` 及分片响应适配 |

**核心类型。** `ActivityKey { family, edition_id }` 区分玩法家族和实际期次；复刻 ID 不能被归并成首开 ID。 `ActivityContext` 借用内容包、当前期次和调用方显式传入的业务时间；规则不读系统时钟、不做 IO。 `ActivityPeriod` 按 `Play` 或 `Claim` 读取对应截止时间，秒级区间包含两端。要求正起点的入口使用 `*_with_positive_start`。需要三个字段时，`ActivityWindow::from_fields` 仅读取，`ActivityWindow::validated` 额外校验 `0 < start <= end <= reward_end`。常驻是独立入口，按常驻开放时间、关卡资格和玩家解锁状态判定，不等同于活动结束。

**期次与阶段。** 有显式活动 ID 的命令校验该 ID、玩法类型和入口资格，不改选其他期次。自动选择才由活动声明策略：如 `act38side` 按首开、复刻顺序取首个匹配，`act44side` 按开放时间、再按 ID 取最大匹配项。关卡的分区解锁、前置资格和复刻开放表不写入时间窗判定。战斗结算沿用开战凭证锁定的期次；过期后是否继续结算沿用该玩法已有规则，不靠当前期次回退。归档和清理不是默认操作：部分活动要保留历史状态，且关卡进度可能跨首开、复刻和常驻共用。

活动内容的 `TypeAct*Data` 字典使用统一只读查询，区分首个键命中与仅迭代有效键值行两种策略。分片活动刷新复用检查式提交，原登录刷新顺序和各自前置检查不变。网络层可用 [player_commands!](../crates/dtnext-net/src/bindings.rs) 将仅需组装玩家命令的端点绑定到类型化执行器。特殊校验、前置查找或多阶段调用仍走专用适配。

**最小扩展接口。** 通常只需一个具体的定义值和已有规则函数，不必实现 trait。确需共用调度时，只为签名一致的刷新能力定义窄接口；其余能力接入自己的入口，不要求每期提供开战、结算或领奖方法。示意签名（非现有 API）：

```rust
trait ActivityRefresh {
    type Output;

    fn refresh(
        &self,
        state: &mut PlayerState,       // 分片候选状态
        ctx: &ActivityContext<'_>,
        cause: RefreshCause<'_>,       // 已有入口：登录、同步或特定战斗后
    ) -> Result<Self::Output, RuleError>;
}
```

`Output` 可为空，或返回有类型的解锁结果，由适配层决定是否生成通知。不集中注册每个动作，也不把登录刷新、同步拉推送和战斗前后刷新混成一个无序广播。相同业务时间重复刷新不应重复发奖或产生新解锁；推送保留原入口、先后顺序与消费方式。对需要随机数的动作，沿用既有可恢复的种子或保存实际结果，重放不重新抽取。玩家状态路径、钱包镜像、`dnExt`、响应字段和 WAL 操作号保持不变；失败不得提交部分状态或给客户端返回成功。

**共用规则与期次差异**

- [关卡开放](../crates/dtnext-rules/src/activities/shared/sidestory/stages.rs)先判断所属活动，再按各期策略选取开放分区。没有限时期次时才查常驻资格。`Archive::Activity` 只检查常驻开放时间，`Archive::ListedStage` 还要求关卡出现在常驻名单。阵地足球与次生预案通过[关卡解锁](../crates/dtnext-rules/src/combat/stage_progress.rs)按配置顺序补齐缺失或为空的记录，后续关卡可见本次已解锁的进度。资格、额外有效期和推送仍由活动决定。
- [战斗掉落](../crates/dtnext-rules/src/activities/shared/sidestory/battle.rs)按开战时间判断信赖加成和代币期次。需要替换展示掉落的活动先清除占位货币，再按本期配置追加首通与普通奖励。特殊关卡、评级条件和附加代币由活动处理。
- [商店余额](../crates/dtnext-rules/src/activities/shared/currency.rs)按各活动的入账方式维护镜像。`ShopCoin` 优先读商店余额，缺失时读取活动镜像。需要补齐商店购买记录的活动使用 `write`，只同步余额的活动使用 `write_mirrors`。余额上限、溢出处理和库存迁入沿用各活动规则。复刻家具按实际期次查询 [ReplicateList](../crates/dtnext-rules/src/economy/grant.rs)，各商店保留无效条目、兑换上限和凭证校验规则。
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
- 罗德岛防御协议（`MULTIPLAY`，国服 2021 年 `act17d1`）要求通关 2-10 与 OD-1。三个区域各有普通、高压和危急测试，危急测试由同区域高压通关解锁。区域、难度和前置取国服 1.4.01 活动表，作战期按公告采用 03-09 16:00 至 03-23 03:59，兑换至 03-30 03:59（北京时间）。22 项测试指标与奖励读取内容包，罗德岛物资配给证书计入源石尘行动战备补给处。活动编队和关卡进度投影至 `activity.MULTIPLAY`。分片把进度、任务与对局回执写入检查式 WAL，重复结算沿用回执。V1 房间、重连身份和可重放操作帧保存在房间检查点，连接句柄不持久化；进程重启后由客户端重新连接。主服进程内的联机模块持有 V1 客户端 TCP 和房间检查点。未收到玩家分片的持久回执，不移除待发结果；这不等于跨玩家数据库事务，也不保证客户端输入包重发恰好执行一次。一小时内累计三次主动退出或断线超时，触发五分钟匹配冷却。项目编号采用八位数字，编号长度与匹配惩罚阈值采用本地规则。[玩家规则](../crates/dtnext-rules/src/multiplayer/multiplay.rs) · [历史活动表](https://github.com/Kengxxiao/ArknightsGameData/blob/8d3590076d293b2039357ea43411dd41a21b7522/zh_CN/gamedata/excel/activity_table.json) · [鹰角公告](https://ak.hypergryph.com/news/2021037111.html) · [PRTS 玩法 r311503](https://prts.wiki/w/多维合作?oldid=311503)
- 促融共竞（`MULTIPLAY_V3`，2025 年国服 `act1multi` 与 `act2multi`）由内容包提供两季关卡、时限、组队条件、奖励、任务和收集配置。独立 TCP 网关管理两人房间、匹配、操作帧与重连历史，按两席战报校验联机结果。双方分片均提交结算后发送 TCP 完成确认，玩家进度、奖励和幂等回执随分区写 WAL。房间与未结算战斗使用进程内状态。活动每天北京时间 04:00 重置每日活跃。历史赛季需要相应业务时间和客户端资源。[玩家规则](../crates/dtnext-rules/src/multiplayer/multiplay_v3.rs) · [会话网关](../crates/dtnext-net/src/multiplay_v3.rs) · [PRTS 第一期](https://prts.wiki/w/促融共竞/01) · [PRTS 第二期](https://prts.wiki/w/促融共竞/02)
- 罗德岛促融共竞（`MULTIPLAY_VERIFY2`，2024 年国服 `act2vmulti`）使用独立的编队、教学、项目成绩、每日活跃和赛事热度。现行内容包提供活动窗口、关卡记录、26 项参赛目标和勋章。2024 年 Android 2.2.61 的历史数据补齐 21 个关卡的项目设置、比赛奖励和 45 档热度配置。每日活跃在北京时间 04:00 重置，由匹配或随机组队的常规比赛推进，达到 150 点当场追加 200 点热度。热度奖励在领奖期单领或全领。房间和帧同步复用双人网关，两席结果通过校验后由各自分片提交成绩、奖励和回执，WAL 恢复已提交分区。[历史内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/3a73ee8456e28f3608f901aa697b8b9e467f49c2/zh_CN/gamedata/excel/activity_table.json) · [五周年公告](https://ak.hypergryph.com/news/2024041632) · [PRTS 首开 r431336](https://prts.wiki/index.php?title=罗德岛促融共竞&oldid=431336)

- 争锋频道（国服青草城、蜜果城、绿藤城）从内容包读取活动与领赏窗口、五种模式、回合参数、每日活跃和里程碑。单人战报绑定已登记的战斗编号，校验回合与礼物点变化后结算。多人 TCP 房间串行推进观赛，客户端用同一回合种子播放战斗，服务端按真人的多数结果结算。匹配最多等待 15 秒聚集本服玩家，随后用内容表 NPC 补位。分片保存各玩家的会话结算凭证，发放积分、活跃奖励与勋章时通过 WAL 同批提交领取状态。连接配置见[协议契约](data/03-protocol.md#请求体与路由)。规则参见[青草城](https://prts.wiki/w/争锋频道：青草城)、[蜜果城](https://prts.wiki/w/争锋频道：蜜果城)、[绿藤城](https://prts.wiki/w/争锋频道：绿藤城)和[国服七周年公告](https://ak.hypergryph.com/news/3046)。

- 500 万下载纪念限时任务（2019 年国服 `MISSION_ONLY`／`0D5act`）在奖励窗口内同步活动入口、任务和组状态。16 项任务的条件、阈值和奖励取内容包。战斗结算按参考模板在真实通关时累计理智净消耗和击杀，其他计数取实际扣除的龙门币和干员获得的经验。单项奖励中省略的类型由物品表和干员表解析。全部单项奖励领取后，组领奖接口一次性发放阿米娅「报童」。奖励期满后移除入口，保留任务进度和领取标记。见[活动规则](../crates/dtnext-rules/src/progression/mission/mission_only.rs)、[官方公告](https://ak.hypergryph.com/news/201905193.html)和[PRTS 任务表 r430441](https://prts.wiki/w/下载人数突破500万纪念活动?oldid=430441)。
- 限时积分活动（`COLLECTION`）读取 PC 2.7.91 内容包的 11 期任务、里程碑及理智补给期限。活动进度取业务事件，集成战略的计数按活动和当局保存，到探索结算时入账。梦城堡模拟训练按活动期内跨越养成门槛的干员计数，同一干员每项任务计一次。任务通过已有列表接口领取，积分和里程碑历史保存于 `activity.COLLECTION[活动 ID].point/history`。里程碑按累计积分发奖，重返古堡达标时自动领取。分片将积分、领取标记和奖励一次提交。活动结束后，公告指定的溢出积分按 1:20 生成龙门币折返邮件，待发记录和邮箱原子结清。见[活动规则](../crates/dtnext-rules/src/progression/mission/collection.rs)、[梦城堡模拟训练](https://prts.wiki/w/梦城堡模拟训练)、[重返古堡](https://prts.wiki/w/重返古堡)、[元宵公告](https://ak.hypergryph.com/news/2020022469.html)和[界园志异公告](https://ak.hypergryph.com/news/1478.html)。

  2019 至 2020 年四期的日常总额为每日 150。2020 年同期表在累计日常点数 6／10／20 时发放 40／50／60 点，服务端映射到现行任务组的最近可达档位，现行终档不足 20 时在终档发完。2019 年两期沿用该分配。重返古堡的公告提到每日任务，当期表和玩法资料缺少相应点数档位。补给 VIII 的 25 个候选取国服详情抓包，默认权重按同候选的补给 IX 估计为蓝色 25%、绿色 75%，组内等权。里程碑记录的 `ts` 按业务秒写成字符串。沙洲遗闻限时任务随生息日、区块、制作、竞赛、陌域及捕获事件推进。银凇止境预设探索和界园留钱任务依赖本仓尚缺的玩法入口。见[火蓝之心首开](https://ak.hypergryph.com/news/2019084798.html)、[肯德基积分](https://prts.wiki/w/明日方舟×肯德基合作活动)、[元宵同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/99476bdc57937ba7df06fcb622ad0bd35f14cb48/zh_CN/gamedata/excel/mission_table.json)、[一周年同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/dd8d210e03c8a62b550dbaa56e34d0fa418747f7/zh_CN/gamedata/excel/mission_table.json)、[重返古堡公告](https://ak.hypergryph.com/news/8506.html)及[预设探索公告](https://ak.hypergryph.com/news/0738)。
- 引航者试炼（`BOSS_RUSH`，国服 #01–#06）由 `activity_table.Activity.DefaultBossRushData` 提供赛季关卡、编队、波次奖励、遏制单元和试炼之路档位。`dungeon.stages` 保存通关进度，`activity.BOSS_RUSH` 保存各难度最高波次、试炼经验和黑盒余额。战斗结算按完成的最高波次发放当场经验，并在首次通关时追加奖励。`dnExt.bossRush` 保存开战凭证和当场编队、遏制单元。分片经检查式 WAL 一并提交结算、任务、勋章和发奖。技能与部署累计采用活动任务文字口径，计入有相应战报统计的败局。见[规则](../crates/dtnext-rules/src/game_modes/boss_rush.rs)、[官服 #06 公告](https://ak.hypergryph.com/news/2837.html)及 [PRTS 机制 r444337](https://prts.wiki/w/引航者试炼?oldid=444337)。
- 逐影集趣（`ACT_DP`，2026 年国服 `act1dp`）由 2.7.91 内容包的 `Activity.ActVasebreakerData` 提供编队人数、积分、50 档逐影之礼和 5 项贴纸，关卡表提供 21 个关卡的前置条件和固定编队标记。过关评价写入 `dungeon.stages`，积分、贴纸与领取标记写入 `activity.ACT_DP`。专用战斗路由通过 `dnExt.actDp` 保存开战凭证及最近的结算回执，单项和批量领奖沿用通用里程碑路由。分片通过同一 WAL 事务提交结算和发奖。限时贴纸优先取客户端全云团开启耗时，缺该统计时用逐个云团的开启时间，排除风暴吹散。扬风奖章按活动文字累计有效战报中的吹散数，包含败局并排除教学关。风暴吹散是否计入限时贴纸缺少官服结算样本。历史游玩需要包含活动界面和关卡的当期客户端资源。[活动规则](../crates/dtnext-rules/src/activities/events/act_dp.rs) · [官方公告](https://ak.hypergryph.com/news/2819.html) · [PRTS r431438](https://prts.wiki/w/逐影集趣?oldid=431438)


- 第十二章战备支援（2023 年国服 `MAIN_BUFF`）从关卡存档回算十项限时任务，单领及一键领取沿用客户端通用任务接口，理智补给有效期取内容包。两期干员名单同步至 `activity.MAIN_BUFF.*.favorList`，活动结束后移除入口并保留领奖记录。主题曲与资源收集在有效战斗中按开战期与关卡解锁状态累计信赖加成。全员加成的 30% 和 50% 以及当期干员的额外 50% 取内容表，EP12 新干员登场采用额外 50%，叠加按百分点相加。PC 2.7.91 内容表在北京时间 4 月 6 日 12:00 切换二期，公告与新干员登场为 16:00。任务、实际发奖和信赖变更随玩家分区写入 WAL。[活动规则](../crates/dtnext-rules/src/progression/mission/main_buff.rs) · [国服预热公告](https://ak.hypergryph.com/news/2023033398) · [国服 EP12 公告](https://ak.hypergryph.com/news/2023033313.html) · [PRTS r434450](https://prts.wiki/w/主题曲第十二章预热?oldid=434450)
- 战备支援（2023 国服 `MAINLINE_BP`）从关卡存档回算支援备忘录，二期开启固定里程碑和循环荣耀奖励。任务、里程碑、理智补给有效期及碎片激励读取当期内容表，11-1 任务按表要求标准实战或以上。二期主题曲和资源收集的三星通关按实耗理智和最高已解锁激励发放碎片。二星掉落缺少国服样本。两期信赖比例采用 BWiki 记载，EP13 新干员登场额外信赖采用 50%。客户端进度位于 `activity.MAINLINE_BP`，结算和领取随玩家分区写入 WAL，活动结束后将活动节点归档到 `dnExt`。2023 年 10 月的里程碑补发为一次性运营邮件。[活动规则](../crates/dtnext-rules/src/progression/mainline_bp.rs) · [国服一期](https://ak.hypergryph.com/news/2023095008) · [国服二期](https://ak.hypergryph.com/news/2023095609) · [国服 2.1.01 内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/55f346be8344763d05608148255c9551e3c1e77f/zh_CN/gamedata/excel/activity_table.json) · [PRTS r402076](https://prts.wiki/w/主题曲第十三章预热?oldid=402076) · [BWiki 信赖提升](https://wiki.biligame.com/arknights/战备支援2309#信赖提升) · [补发公告](https://ak.hypergryph.com/news/2023105361.html)
- 2025 年国服特别公开招募（`RECRUIT_ONLY`）按 `BasicInfo` 同步活动状态，保底标签、次数和生效时间取 `RecruitOnlyData.RecruitData`。每期首次成功使用办公室联络次数手动刷新时加入保底标签，分别对应资深干员和高级资深干员。活动用量记录在 `activity.RECRUIT_ONLY[活动 ID].used`，与标签和联络次数一同写入 WAL。响应按 PC 2.7.71 客户端声明发送 `recruitOnlyChangeTag`。选中标签后按常规 9 小时公招规则结算。[特别公开招募规则](../crates/dtnext-rules/src/economy/recruit/recruit_only.rs) · [2025 国服公告](https://ak.hypergryph.com/news/2830) · [国服一期刷新实录](https://www.reddit.com/r/arknights/comments/1ofqyi2/comment/nlkew7g/) · [PRTS 公开招募 r430506](https://prts.wiki/w/公开招募?oldid=430506)

- 主题曲限时纪念活动（`TYPE_MAINSS`）覆盖国服 EP15「离解复合」、EP16「反常光谱」和 EP17「相变临界」。限时入口要求通关 3-8，常驻入口按章节前置开放，通关、首通和沙盘推演进度沿用原关卡 ID。绝境作战同时校验关卡开放时间、前置关及推演分数。活动期按内容包的限时掉落名单在三星结算时发放实耗理智等量代币，当期指定关卡首次三星另发 40 枚。限时任务在战斗期推进，已达成任务可在兑换期领取。常驻任务独立领取，EP17 的共享终端以关卡评级和战报中的两个泄漏源计数解锁 19 条线索。`activity.TYPE_MAINSS` 投影信赖名单及 `tshop` 余额，分片的检查式 WAL 一并记录关卡、任务、奖励和线索变化。[活动规则](../crates/dtnext-rules/src/combat/mainss.rs) · [国服 EP15](https://ak.hypergryph.com/news/6274.html) · [国服 EP16](https://ak.hypergryph.com/news/9609.html) · [国服 EP17](https://ak.hypergryph.com/news/3046) · [PRTS 主题曲与推演](https://prts.wiki/w/关卡一览/主题曲) · [PRTS 共享终端](https://prts.wiki/w/关卡一览/主题曲/共享终端)

  三期窗口使用 PC 2.7.91 内容包，活动起点早于对应公告的实际上线时间。EP15 再战激励在开战时正常扣除理智，未通关关卡失败时全额返还。信赖按 PRTS 记录在消耗理智的主题曲及资源收集关卡增加 50%，线索战报计数在胜利结算时累计。EG-7 至 EG-11 校验章节通关与纪念物，剧情完成和一次性领奖写入 `dungeon.cowLevel`。离解复合商店按公开货单恢复，历史存档核对了前 13 个商品键，其余商品键与分组采用同类商店结构。罗德岛物资补给 IX 使用 3,838 次国服实测频数，VIII 和 X 沿用 IX 的稀有度比例并在各稀有度内等权，部署目录可覆盖。[PRTS 离解复合](https://prts.wiki/w/离解复合) · [PRTS 反常光谱](https://prts.wiki/w/反常光谱) · [PRTS 相变临界](https://prts.wiki/w/相变临界) · [PRTS EG-11](https://prts.wiki/w/EG-11_时间之后) · [企鹅物流国服补给 IX](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_12)

  EG-11 当前使用存档已有的「AMa-10」。17-18 的隐藏掉落要求击碎「终始」阶段的全部防火墙漏洞。两份本地内容包仅在展示奖励列出该道具，`ConditionalDropInfo` 均为空。PC 2.7.91 的原生 `DestroyWallTile` 更新墙体与地块，标准 `/quest/battleFinish` 读取聚合战报，`Mainline17BattleUIPlugin` 继承空的原生 `HookBattleData`。17-18 的限时与常驻关卡均设置 `CanBattleReplay=false`。自动发放仍缺成功掉落时的原版结算证据，尤其是客户端运行期热修的行为。[PRTS 17-18](https://prts.wiki/w/17-18)
- 哗啦啦祈愿牌（2023 国服 `act1flip`）每日首次可翻一张，当日未触发幸运翻牌则次日首翻保底。16 张普通奖励按当期奖品表复原并等权、不放回抽取，未触发保底时的幸运概率采用本地 50%，普通奖励的内部编号按本地顺序分配，两个展示家具沿用客户端编号。配置中的牌位、大奖礼包与理智过期时间来自 `DynActs`，联动券使用寻访表的有效期。翻牌结果及奖励随玩家分区提交，未触发幸运的日期保存在 `dnExt`。[官方活动公告](https://ak.hypergryph.com/news/2023033669.html) · [PRTS 奖品表 r402161](https://prts.wiki/w/哗啦啦祈愿牌?oldid=402161)
- 开关签到（`SWITCH_ONLY`）按内容包原始奖励 ID 发放。全平台 PV 达标时间由运营写入 `data/activity/switch-releases.json`，格式为活动 ID 到「奖励 ID → Unix 秒」的映射。比如 `{"act1switch":{"act1switch_reward_50W":1688112000}}` 中的时间是配置示例。重启读取文件并更新配置库，文件缺席时沿用库中配置。历史活动缺少可核实的达标时间，未配置的档位保持锁定。登录、在线状态同步和领奖都在领奖窗口内推进到期档位。客户端 `rewards` 使用 0 锁定、1 可领、2 已领，状态随玩家分区写入 WAL。国服 2025 年「星语共愿」的兔兔礼品盒每盒抽取一种材料，候选取 PRTS r430519 的 19 种，每次 1 个。官服权重未公开，默认等权，部署侧可用 `materialGacha` 覆盖。[国服宿于繁星公告](https://ak.hypergryph.com/news/2023065436.html) · [国服星语共愿公告](https://ak.hypergryph.com/news/3058.html) · [PRTS 兔兔礼品盒 r430519](https://prts.wiki/w/兔兔礼品盒?oldid=430519)
- 产业合作洽谈会（`FLOAT_PARADE`，2022 国服 `act1float`、2023 国服 `act2float`）按北京时间 04:00 推进日程，每日一次，错过的次数失效。服务端按 PC 2.7.91 内容表的时间开放，两期首日均为北京时间 12:00，公告均标为 16:00。行业、日签奖池、策略变化量和赞助取 `activity_table.Activity.FloatParadeData`。签齐当期同行业所有企业时，最后一天一并发放赞助。客户端读取 `activity.FLOAT_PARADE` 的当日进度和结果，`dnExt` 保留签约记录，分片将结果和余额同时写入 WAL。同日以相同策略重试时返回原奖励明细。内容包只给出概率变化量，本地按 `1 + RewardVar` 加权抽取。[活动规则](../crates/dtnext-rules/src/activities/attendance/activity_checkin/float_parade.rs) · [2022 国服公告](https://ak.hypergryph.com/news/2022103870.html) · [2023 国服公告](https://ak.hypergryph.com/news/2023105399.html) · [PRTS 策略表](https://prts.wiki/w/感谢庆典2023/活动公告)
- 联锁竞赛「荷谟伊智境」（2021 年国服 `INTERLOCK`）通过 1-10 后开放。训练关沿用普通战斗，据点与最终试炼使用活动战斗入口。通关据点后，确认出战编队才会驻守。最终试炼按开战时的驻守扣除理智，按实击败的特殊假想敌返还多扣部分。驻守变化时清除最终试炼代理。内容包提供开放期、关卡前置、专项援助、最终试炼增量、13 个任务和 58 档里程碑，首通及固定奖章数取首开记录。二星固定奖章缺少历史证据，按零结算。战报中重复敌人 ID 的击杀按已启用波的表顺序分配。客户端读取 `activity.INTERLOCK`，`dnExt` 保存待确认编队、开战凭证和活动归档。分片一次提交战斗、任务与钱包变更，奖励期满后按 1:100 兑换超出最高档位的奖章。PC 2.7.91 内容表的首日开放时刻为北京时间 12:00，国服公告为 16:00。[活动规则](../crates/dtnext-rules/src/multiplayer/interlock.rs) · [国服首开公告](https://ak.hypergryph.com/news/2021069036.html) · [PRTS r431373](https://prts.wiki/w/荷谟伊智境?oldid=431373)

| 玩法 | 状态与证据入口 |
| --- | --- |
| 故事集 | PC 2.7.91 内容包含 21 部，18 部使用 `activity.MINISTORY` 和 `tshop`，战地秘闻、洪炉示岁、午间逸话使用 `activity.TYPE_ACT4D0` 的累计里程碑。作战按开战时的活动及区域结算，兑换和领奖遵守各自窗口。分片将实际战斗奖励、钱包、进度和勋章一起写入 WAL。现代故事集的首通代币和货单依照各期 PRTS 明细，历史三期的首通代币量按相近活动推定。十字路口和丛林症结的 PC 内容表开放时间为北京时间 07:00，公告为 12:00，服务器采用内容表。归档后按展示期解锁剧情和领取记录修复奖励，好久不见只在限时活动开放。历史限时页面依赖当期客户端资源包。见[活动规则](../crates/dtnext-rules/src/progression/story_collection.rs)、[归档规则](../crates/dtnext-rules/src/progression/story_review.rs)、[PRTS 活动一览](https://prts.wiki/w/活动一览?oldid=403840)、[情报处理室](https://prts.wiki/w/情报处理室)、[十字路口公告](https://ak.hypergryph.com/news/6252.html)和[丛林症结公告](https://ak.hypergryph.com/news/9686)。 |
| 喧闹法则 | 国服 2019 首开 `act5d0`、2020 复刻 `act14d7` 和常驻别传共享关卡与首通记录，常驻奖励采用记录修复。分区与开战时间取 PC 2.7.91 内容表，两期分别完成 20 项评定并领取 35 枚终极企鹅勋章。指挥终端与便携式补给站按客户端战报中的技能触发和部署统计判定。勋章写入 `activity.TYPE_ACT5D0.*.point_reward.points`，35 档累计奖励写入 `got`，复刻重复取得的七件限定家具按内容表兑换情报凭证。情报凭证区叠加当期补货，并按后续批次补足两项当期新上架材料。分片将关卡、任务进度和实际奖励写入同一 WAL 提交。CB-10 的掉落比例取企鹅物流国服样本，常驻沿用复刻的样本分布，二星掉落按三星数量减半向下取整。历史限时页面依赖当期客户端资源。见[活动规则](../crates/dtnext-rules/src/activities/events/act5d0.rs)、[评定规则](../crates/dtnext-rules/src/progression/mission/act5d0.rs)、[首开公告](https://ak.hypergryph.com/news/2019114364.html)、[复刻公告](https://ak.hypergryph.com/news/2020117056)、[PRTS 首开 r430628](https://prts.wiki/index.php?oldid=430628)、[PRTS 复刻 r430629](https://prts.wiki/index.php?oldid=430629)、[PRTS 情报凭证区 r451223](https://prts.wiki/w/采购中心/凭证交易所?oldid=451223)及[企鹅物流样本](https://penguin-stats.io/PenguinStats/api/v2/result/pattern?server=CN&show_closed_zones=true&stageFilter=act5d0_10)。 |
| 沃伦姆德的薄暮 | 首开 `act11d0`、复刻 `act5sre` 和常驻别传共用关卡进度。规则按开战时刻选择限时掉落或常驻关卡表。两期焦朽事记各自计数，复刻继承五条古旧日记。领取搜查令写入背包，开启迷雾与扣令一并提交。常驻通过回溯区块开放，记录修复沿用 `retro` 规则。首通币和八月集市货单据 [PRTS 首开 r431174](https://prts.wiki/index.php?title=沃伦姆德的薄暮&oldid=431174) 与 [2021 复刻](https://prts.wiki/w/沃伦姆德的薄暮复刻)，复刻继承与情报凭证见[官方公告](https://ak.hypergryph.com/news/2021069089.html)。商店商品编号按历史存档和货单顺序复原。留声机阵营转换取自两期 `config_buff_template_holder`，战报键形状来自 PC 2.7.91 的 `LogExtraBattleInfo`。日记检查占领事件，勋章按装置实例计算期末归属。见[活动规则](../crates/dtnext-rules/src/activities/events/act11d0.rs)与[任务规则](../crates/dtnext-rules/src/progression/mission/act11d0.rs)。 |
| 绿野幻梦 | 2022 首开 `act19side`、2023 复刻 `act19sre` 和常驻别传共享关卡、首通与解密进度。活动要求通关主线 1-10，首开实验基地按公告自北京时间 16:00 开放，莱茵总部第二周开放。两期各有 24 项数据采集任务，并分别维护试剂与商店。三星战报中的装甲击毁和多萝西存活推进四条实验记录，确认后开放 DV-S-1、DV-S-2。记录修复沿用 `retro` 的星数奖励。两期战斗按开战时间选择活动掉落，分片将实际掉落、任务、解密和勋章同时写入 WAL。常规掉落采用国服样本的单项产率，家具在对应主题内等权抽取。两星试剂暂按理智的一半向下取整。商店商品编号根据历史存档和货单次序复原。见[规则](../crates/dtnext-rules/src/activities/side_story/act19side.rs)、[隐藏关](../crates/dtnext-rules/src/activities/side_story/act19side/hidden.rs)、[首开公告](https://ak.hypergryph.com/news/2022066973)、[复刻公告](https://ak.hypergryph.com/news/2023075237.html)、[PRTS 首开 r431323](https://prts.wiki/w/绿野幻梦?oldid=431323)、[复刻 r431328](https://prts.wiki/w/绿野幻梦2023?oldid=431328)和[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act19side_zone1/act19side_06)。 |
| 多索雷斯假日 | 首开和复刻按各自窗口结算。标志物收藏和定制方案共用 `charm`，调查手册进度、照片里程碑、待领取首次收集奖励和回收进度按活动保存。开战凭证和代理记录保存实际方案。关卡、商店与奖励写通过分片提交和恢复。常驻别传使用回溯表掉落并解锁全部标志物。随机掉落按国服样本的关卡和稀有度频率抽样，同稀有度候选等权。见 [规则](../crates/dtnext-rules/src/activities/side_story/act12side.rs)、[首开公告](https://ak.hypergryph.com/news/2021079658.html)、[复刻公告](https://ak.hypergryph.com/news/2022076042)、[首开机制](https://m.prts.wiki/w/多索雷斯假日)、[国服掉落样本](https://penguin-stats.io/result/stage/act12side_zone1/act12side_01)。 |
| 落叶逐火 | 2023 首开 `act24side` 和 2026 复刻 `act24sre` 共用关卡进度及首通标记。各期保存任务、用餐次数、工具配置、炼金素材、余值和奖池库存。战斗凭证固定开战期次与工具，复刻的委托柜台关卡重新生成代理记录。分片一次提交战斗结果、任务和素材，恢复时直接应用已提交的分区。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act24side.rs)、[任务规则](../crates/dtnext-rules/src/progression/mission/act24side.rs)、[首开公告](https://ak.hypergryph.com/news/2023033669.html)和[复刻公告](https://ak.hypergryph.com/news/9699)。 |
| 泡影苍霆 | 2026 年 `act50side` 共用怪猎联动协议并独立保存翔虫技、炼金及猎人笔记。遭遇写入敌人图鉴，调查奖励更新秘密线索，领取群兽入侵委托奖励并通关 TD-8 后开放 TD-P-1。分片随战斗或领奖提交状态分区。开放时间及 TD-8 委托等级门槛以 PC 2.7.91 内容包为准。包内首日为 07:00，公告为 12:00，TD-8 委托参数为二星，文案为三星。首通素材数量按 PRTS 记录，常规素材组合与无限炼金权重按企鹅物流国服样本估计。见[共享规则](../crates/dtnext-rules/src/activities/side_story/act24side.rs)、[任务规则](../crates/dtnext-rules/src/progression/mission/act24side.rs)、[活动公告](https://ak.hypergryph.com/news/0701.html)、[PRTS r439137](https://prts.wiki/index.php?title=泡影苍霆&oldid=439137)、[关卡样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_08)和[炼金样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_gacha)。 |
| 火山旅梦 | 2023 首开 `act27side`、2024 复刻 `act27sre` 和常驻别传共用关卡进度及首通标记。多利的任务单、商店余额、风情街营业和里程碑分期保存。营业按北京时间 04:00 推进，商品组固定于开店时。`activity.TYPE_ACT27SIDE` 保存客户端续局状态，`dnExt` 保存营业日、竞争对手库存和随机种子。战斗与营业奖励、勋章和状态由分片提交，恢复直接应用已提交的分区。见[营业规则](../crates/dtnext-rules/src/activities/side_story/act27side.rs)、[关卡与代币](../crates/dtnext-rules/src/activities/side_story/act27side/event.rs)、[PRTS 首开](https://prts.wiki/w/火山旅梦)和[复刻](https://prts.wiki/w/火山旅梦2024)。 |
| 水晶箭行动 | `act32side` 按 2024 年国服首开实现。关卡开放与领奖使用内容包各自的窗口，集章卡同时写入 `tshop.shop_act32side.coin` 和 `activity.TYPE_ACT9D0.act32side.coin`。任务进度保存在 `mission.missions.ACTIVITY`，CR-MO-1 的最高单场击杀保存在 `campaignCnt`。通关 CR-3 至 CR-5 按陷阱任务表解锁装置，最多编入两种。录制时的配置由客户端随代理记录保存。战斗、任务及装置变化由分片提交并经 WAL 恢复。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act32side.rs)和[任务规则](../crates/dtnext-rules/src/progression/mission/act32side.rs)。 |
| 玛莉娅·临光 | 首开 `act13d5` 与复刻 `act7sre` 共用关卡进度，各自在 `activity.TYPE_ACT9D0` 保存新闻阅读时间和证券余额镜像。战斗和剧情解锁新闻，任务按期结算。后续常驻时间取 `retro_table`。首开勋章参数取国服 1.1.90，复刻参数沿用现行表。商店优先使用部署目录，缺失时用两期货架记录。样本未覆盖的商品编号按目录顺序补齐，两星证券暂按理智的一半向下取整。见[规则](../crates/dtnext-rules/src/activities/events/act13d5.rs)、[首开内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/a6bc8d1458ea4e49bddda4bdd96c54ccb6fc39d7/zh_CN/gamedata/excel)、[PRTS 首开 r431258](https://prts.wiki/w/玛莉娅临光?oldid=431258)、[PRTS 复刻](https://prts.wiki/w/玛莉娅临光2021)和[官方复刻公告](https://ak.hypergryph.com/news/2021090846.html)。 |
| 长夜临光 | `activity.TYPE_ACT13SIDE` 保存议程提案、候选和接取栏，`mission.missions.ACTIVITY` 保存两期各自的长期事务。声望和城市霓虹钥匙沿用库存，复刻继承声望及既有通关状态。分片冻存事务提交后的分区，战斗 WAL 记录实际掉落与每日事务命中。客户端按库存声望和通关记录解锁信息端口。当前内容包省略阵营和报酬抽取权重，服务端按事务发布方、开放阵营及玩家偏好抽取。商业展销优先使用外置目录，内置目录按当期公开价格与库存还原，部分商品编号为本地推定。见[规则](../crates/dtnext-rules/src/activities/side_story/act13side.rs)、[原版（2021）](https://prts.wiki/w/长夜临光)和[复刻（2022）](https://prts.wiki/w/长夜临光复刻)。 |
| 奇象巡展 | 网关处理会场、信息素、交换与拟合，分片结算捕捉、道具和奖励。会场和进行中的拟合保存在进程内。国服 2026 年夏日嘉年华的成功扫描和拟合胜利均有机会掉落道具，确切奖池和权重尚待取证。本地暂用 20% 概率，在标准级和专业级诱引剂、信息素中等权抽取一件，跳过持有量已达内容包上限的候选。抽取以玩家和战斗标识为种子，奖励与背包变更由分片同时提交。见[网关](../crates/dtnext-net/src/arkhub/mod.rs)和 [PRTS r430656](https://prts.wiki/index.php?title=奇象巡展&oldid=430656)。 |
| 愚人号 | 首开、复刻、插曲读取各自的地图和开放期，共享 `deepSea` 探索和关卡进度。复刻按本期宝箱与任务 ID 单独领奖，插曲的限定奖励由记录修复发放。战斗 WAL 保存开战时选用的组件、结算统计及实际掉落。现行内容包省略了部分地图前置，规则按主线索引、公开流程与历史存档恢复。苦鳞酒馆优先使用外置目录，内置目录按公开兑换表和历史购买记录恢复。依据为 2022 首开、2023 复刻和 PC 2.7.91 客户端契约。见[规则](../crates/dtnext-rules/src/activities/side_story/act17side.rs)、[首开公告](https://ak.hypergryph.com/news/2022046448.html)、[复刻公告](https://ak.hypergryph.com/news/2023043553.html)、[PRTS 首开](https://prts.wiki/w/愚人号)和[复刻](https://prts.wiki/w/愚人号2023)。 |
| 揭幕者们 | 2024 首开 `act38side`、2025 复刻 `act38sre` 与常驻曲谱继承关卡和首通记录。关卡与奖励按开战时点选用对应期次，日程单、集市余额和委托各期独立。装配工坊按内容包开放样片与装药，配置持久保存在 `firework`。关卡、奖励和活动进度在所属分片同时提交。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act38side.rs)。 |
| 众生行记 | 2025 首开 `act42side`、2026 复刻 `act42sre` 和常驻别传共用关卡及首通状态。两期限时订单、哄睡指标和甜梦会堂各自结算。`activity.TYPE_ACT42SIDE` 投影订单、日志及可领取标记，`dnExt` 保存北京时间 04:00 的咖啡与赠品档位，以及开战时已接的订单。部署和唤醒按 PC 2.7.91 的 `LogExtraBattleInfo` 与 `buff_template_holder` 判定。分片将结算后的进度与发奖分区一并写入 WAL。工坊入口在关卡结束后的领奖期继续开放，日刷新沿用该窗口。赠品盒默认按已知候选等权抽取，首开货单编号按分组顺序重建。见[规则](../crates/dtnext-rules/src/activities/side_story/act42side.rs)、[PRTS 首开 r448226](https://prts.wiki/index.php?title=众生行记&oldid=448226)、[复刻 r448229](https://prts.wiki/index.php?title=众生行记2026&oldid=448229)和[赠品盒 r431456](https://prts.wiki/index.php?title=铳械工坊赠品盒&oldid=431456)。 |
| 宝石铭刻 | 原版和复刻各按内容包结算，公开活动分区保存续局状态，`dnExt` 保留抽样与过程数据，分片同时提交进度与奖励。见[宝石铭刻规则](../crates/dtnext-rules/src/activities/side_story/act35side.rs)。 |
| 雪山降临1101 | 2025 首开 `act46side`、2026 复刻 `act46sre` 和常驻曲谱共享 OS 关卡、首通记录和积雪清理系统装备。限时战斗按开战时刻选择对应关卡与代币，神谕谜题、观测站后勤处和重建进度分别按期次保存。重建续局状态写入 `activity.TYPE_ACT46SIDE`，随机状态和资源统计保存在 `dnExt`。分片将进度、消耗和实际奖励一并写入 WAL。情报凭证区按配置增加复刻补货，沿用已购记录。关卡和场地依据 PC 2.7.91 内容包与国服两期机制。重建任务抽样、二星代币数量、复刻货号、首件装备自动编入和应急救援包等权是服务端取值。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act46side.rs)、[首开公告](https://ak.hypergryph.com/news/2830)、[复刻公告](https://ak.hypergryph.com/news/2808)、[PRTS 首开](https://prts.wiki/w/雪山降临1101)和[PRTS 复刻 r451253](https://prts.wiki/index.php?title=雪山降临1101_2026&oldid=451253)。 |
| 墟 | 2025 首开 `act44side`、2026 复刻 `act44sre` 和常驻别传共用关卡进度与首通标记，关卡按开战时刻选择各期窗口和掉落表。两期御机便览、相谈室和市场各自结算。相谈室状态保存在 `activity.TYPE_ACT44SIDE.*.game`，随机进度保存在 `dnExt`，分片将关卡、道具、任务和奖励的变更分区一并写入 WAL。相谈室数值取内容表与御影手记，特殊客人出现率、快讯抽样权重和选择结束页的主动结单使用服务端规则。市场优先使用外置目录，内置首开货单的商品编号按同类活动与公开顺序推定。常驻开放时间取 `retro_table`，记录修复随内容包配置开放。见[活动规则](../crates/dtnext-rules/src/activities/side_story/act44side.rs)、[首开公告](https://ak.hypergryph.com/news/6277.html)、[复刻公告](https://ak.hypergryph.com/news/7369)、[PRTS 首开](https://prts.wiki/w/墟)、[PRTS 复刻](https://prts.wiki/w/墟2026)和[御影手记 r402566](https://prts.wiki/w/墟/PRTS御影手记?oldid=402566)。 |
| 崔林特尔梅之金 | 首开 `act29side`、复刻 `act29sre` 和常驻别传共享关卡与首通进度，两个活动期分别保存集谱、查访、任务和商店。战斗按开战期次结算活动掉落、信赖和战报条件，分片将实际奖励和进度一并写入 WAL。常驻关卡和记录修复读取回溯表。见[循心觅迹](../crates/dtnext-rules/src/activities/side_story/act29side.rs)、[任务](../crates/dtnext-rules/src/progression/mission/act29side.rs)和[首开商店](../crates/dtnext-rules/src/economy/template_shop/act29side.rs)。 |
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
| 直到大地变成一颗酸橙 | `act53side` 实现 2026 年国服首开。活动关卡按内容包分三段开放，TO-3、TO-5、TO-ST-3 分别开放旅行小记及后续章节，TO-MO-1 保存单场最高击败数。愿望清单按内容包结算 39 项任务，关卡与任务获得的「沿途的点滴」共用旅行者的背包余额。旅行小记在 `arkodc` 保存剧情变量、位置和奖励领取状态，剧情战评级保存在 `dungeon`，待结算凭证留在 `dnExt`。重置保留已领取奖励。分片将战斗实得奖励、进度和蚀刻章作为一次事务写入 WAL。见[活动与旅行小记规则](../crates/dtnext-rules/src/activities/standalone/arkodc.rs)和[愿望清单](../crates/dtnext-rules/src/progression/mission/act53side.rs)。 |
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
