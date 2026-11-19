# DoctorateNext 架构约束与源码导航

本文记录当前边界与修改入口。开发流程、按需检查和自动提交约定统一见 [AGENTS.md](../AGENTS.md)；旧方案、阶段指标与切片流水见[改写前归档](archive/common-docs-2026-11-17/design.md)。

## 0. 为什么重做

目标是让玩家状态、JSON 投影与持久化的成本可控。客户端协议和官方数据约束外部行为，[PRTS Wiki](https://prts.wiki/) 是游戏机制对齐的重要信源；服务端内部按自己的状态与执行模型组织。参考服务端提供行为线索，不决定架构。

## 1. 不可变约束

- 游戏 API 保持客户端所需的方法、路径、字段、信封和错误语义，依据见[协议入口](data/03-protocol.md)。
- 玩家存档保留未知字段和实际 JSON 形状，服务端扩展使用隐藏分区 `dnExt`。
- 规则的时间、随机源和数据输入必须可重放；实时与恢复路径执行同一业务语义。

## 2. 性能的第一性原理

大响应优先复用分区字节与响应缓存；查表复用内容包和索引；玩家状态避免跨分片共享可变引用。性能数字查 [perf/](perf/)，不把历史推算写成当前容量。

## 3. 架构

| 层 | 当前职责与入口 |
| --- | --- |
| 启动与配置 | `dtnext-bin` 组合各层，`dtnext-core` 提供配置、时钟和公共响应 |
| 网络 | `dtnext-net` 使用 Tokio/HTTP 接入；`server.rs` 处理公共前置流程，社交、商店与集成战略分发分别见 `social_routes.rs`、`shop_routes.rs`、`rlv2_routes.rs` |
| 分片 | `dtnext-shard` 按 uid 路由，每分片 OS 线程独占本片玩家状态；`request.rs` 定义通用玩家命令，`request/rlv2.rs` 定义集成战略类型化命令，`router.rs` 的 `ShardRouter`、`ControlRouter` 共用 UID 分片选择，`runtime.rs` 运行分片循环，`runtime/rlv2.rs` 负责集成战略命令分发，`persist.rs` 处理 WAL 与旧格式读取，`storage.rs` 封装状态库、WAL、物化恢复与快照生命周期，`commit.rs` 集中候选态提交入口并保留分支失败语义；`player/` 按同步、基建、进度、干员和资料职责实现 `PlayerWorker` 响应，`social.rs` 管理社交请求适配，`rlv2.rs`、`tower.rs` 分别处理集成战略与保全派驻，`building_report.rs` 聚合副手日报，`mail.rs` 管理邮箱行及领取事务，`pay.rs` 管理支付订单及端点，`replay/` 存放按领域拆分的 WAL 重放实现 |
| 规则 | `dtnext-rules` 处理业务状态变更，业务时间由调用方传入 |
| 状态与落库 | `dtnext-state` 管理分区、脏位和投影，`dtnext-store` 封装 redb |
| 共享数据 | `dtnext-data` 读取内容包，`dtnext-contract` 提供生成的契约 |
| 辅助业务与管理 | `dtnext-social`、`dtnext-mail` 维护相应业务；`dtnext-manage` 提供独立管理面 |

网络侧并非单线程 reactor，投递使用有界通道；不要把设计目标概括为所有层均无锁、永不阻塞。

分片启动前由 `dtnext-shard/src/resources.rs` 统一读取配置库和内容包，生成各分片共享的只读 `ShardResources`；基建与加工配方、家具索引、邮件种子等只加载一份。`ShardSettings` 单独携带存储路径、容量、快照间隔及开关。每个分片在线程内打开自己的状态库和 WAL；玩家物化与快照重放都通过 `replay::Context::from_resources` 取规则输入，与实时请求使用同一份资源。

## 4. 请求生命周期

1. 网络层定位生成的端点声明，处理鉴权和请求体。
2. 玩家请求按 uid 投递到所属分片；分片按需物化玩家。
3. 处理分支调用规则、准备响应，并按该分支的提交方式记录 WAL 和提交状态。
4. 输出契约规定的响应，消费本次 delta，后续由分片负责快照。

当前同时存在先记日志的旧分支和 `fork → 准备状态与响应 → WAL → 替换状态` 的准备态分支。新增写操作要明确失败边界并维护恢复路径；不能假定所有现存分支已经具备相同的原子提交语义。常用候选态提交入口集中在 `dtnext-shard/src/commit.rs`，仍有部分专用流程留在 `lib.rs`；规则响应与 delta 投影在 `dtnext-shard/src/player/`；WAL 解释与状态恢复见 `dtnext-shard/src/replay.rs` 和领域子模块。

## 5. 状态表示与 JSON 投影

`PlayerState` 保留共享原始分区字节，按需解析槽树。`fork` 共享不可变数据并按分区写时复制，用于准备态；避免为单次操作复制整份 JSON 树。

客户端 delta 脏位与持久化脏位独立。输出或清空 delta 不代表已经落库；修改必须经过状态接口以维护缓存和脏位。全量、building 响应缓存还受业务时间与版本影响。接口见[玩家状态](data/02-player-state.md)。

## 6. 协议契约生成

`contracts/` 是维护入口，`tools/contract-gen` 生成 `dtnext-contract/src/generated.rs`。网络分发与规则仍需对应实现；生成契约不等于业务已完成。变更方法见[协议文档](data/03-protocol.md)。

## 7. 数据：官方 FlatBuffers 直接零拷贝

构建期将官方资源提取为内容包并生成 schema、索引；运行期 mmap FBO 与索引，JSON 载荷按自身格式读取。字段名、数值与版本依据当前包，处理流程见[内容包文档](data/01-tables.md)。

## 8. 持久化：日志即事实

- 启用 `log_dir` 后，分片目录保存 WAL 和 `state.redb`；默认无日志配置，存储打开失败也可能降级为无持久化，关注实际日志。
- 快照按 uid 与顶层分区保存，首次基线写全量，后续写持久化脏分区。
- 快照先落分区及持久化检查点，再回收已覆盖 WAL；恢复结合快照序号、玩家基线和日志尾部惰性重放。
- `snapshot.bin`、`cold.log` 是旧格式迁移入口，保留它们不代表新路径仍写这些格式。
- WAL 常规追加是 `flush`，不是每请求 `fsync`。请求成功不等同断电不丢；`append` 与 `append_checked` 的失败处理也不同。
- 邮件领取不靠两次写入或 WAL 补偿：`mail.rs` 的 `mail_commit` 在同一 redb 事务保存玩家分区、恢复序号和邮箱行，成功后才发布候选状态。独立发放附件仍走 `OP_GRANT_MAIL_ITEMS`。
- 支付订单保存在状态库 aux 行；旧订单文件仅在启动时导入。确认发货通过 `OP_PAY_CONFIRM` 记录待重放结果，恢复时同步更新玩家状态和订单行。

入口：`dtnext-shard/src/storage.rs` 的 `ShardStore`、快照与物化恢复，`dtnext-shard/src/replay.rs` 的只读 `Context` 与分发器，`dtnext-shard/src/replay/` 下的支付、集成战略与保全派驻重放模块，以及 `dtnext-shard/src/persist.rs` 和 `dtnext-store/src/lib.rs`。恢复要求同一规则语义、可用的数据版本及已记录的时间／随机输入。

## 9. 规则层

规则显式接收状态、内容包与业务时间，不直接操作网络、磁盘或系统时钟。先完成业务校验再扣费、发奖或推进状态；有序输出与影响结果的遍历保持确定性。新实现同步接入实时处理和重放，替换完成后清理旧路径。

基建由 `dtnext-rules/src/accrue/elapsed.rs` 按业务秒推进，分片负责完整 building 响应和 WAL。`dnExt.building.elapsedThrough` 防止重复或逆序同步再次结算；无人机的小数进度也保留在隐藏分区。导入档首次同步按现有房间基线结算；之后在已知心情、暖机、订单完成及分享截止边界先耗用旧速率，再重算技能。已接入的换班入口先推进再换人。旧 `OP_BUILDING_SYNC` 和 `OP_BUILDING_ELAPSED` 仅供历史记录重放；当前使用带版本的 `OP_BUILDING_ELAPSED_RECYCLE`。机制参考 [PRTS 罗德岛基建 r440697](kb/index.md#progression)，技能数值从内容包读取。仍有未覆盖的技能和状态变化入口，不视为官服全机制对齐。

时钟启用后，技能按技能槽选取最高已解锁档，再匹配房间类型；否则旧 WAL 继续选取所有满足旧门槛的档位。办公室联络在 `accrue/hire.rs` 中消耗剩余工作量并填充刷新次数，速度和库存上限取 `HireData.Phases`；每次的基准工作量按参考的 12 小时，剩余量方向与官服导入样本的倒计时吻合。新标签刷新记录先推进时钟再消费记录的次数。

回收站由 `recycle.rs` 推进，首次启用记录使用 `OP_BUILDING_ELAPSED_RECYCLE`，不追补启用前的生产时间。效能、材料投入时间、产出池与权重取当前 2.7.91 内容包；`curPoint`、`speed` 按客户端 `PlayerBuildingRecycle` 的 JSON 字段投影。提效小数剩余时长与抽取序号只存在 `dnExt`，抽样由稳定的玩家、房间、奖池与序号导出。池内 `TargetTags` 的过滤语义、额外池计数规则及提效软／硬上限口径未取得官服请求或存档对照；当前支持权重与累积阈值，不宣称完全对齐。房间分类与涣散规则参考 [PRTS 罗德岛基建 r440697](kb/index.md#progression)。

会客室定时线索在新版 WAL 定时记录启用单人保底，累计实际心情扣减，并先结算到线索完成秒再判定派系；每日线索不消费保底。当前实现对已达标的保底跨班保留，满库滞留时按完成时的派系兑现；这些边界未取得官服实包。其余线索倾向权重不视为已实现。

制造站从 `OP_BUILDING_ELAPSED_RECYCLE` 载荷版本 2 起，在自然生产、无人机加速及倒计时中同时检查排产余量和仓容。仓容取房间基础值加当前技能修正，每份产物占用 `ManufactFormulas.Weight`；启用时不裁剪已有库存。

贸易站从同一操作的载荷版本 3 起，在开始计时时确定订单类型、交付物、奖励和基础时长。待产订单由 `dnExt` 保存并按订单 ID 校验；未附带该快照的导入订单保留既有进度。版本 5 为建成但还没有队列和待产订单的贸易站启动首单，不追补启用前的产出。特殊订单按内容包技能和 PRTS《罗德岛基建/贸易站》相变临界版本的机制处理；佩佩订单不随房间效率变化。

宿舍单体恢复从载荷版本 4 起在 `dnExt` 记录目标及参与干员的工位；保留仍有效且未回满的目标，再按目标的具名或阵营条件选取最高效果。换座与满心情会重新选择目标，依据 [PRTS 罗德岛基建 r440697](kb/index.md#progression) 的进驻机制。

集成战略保持 `dtnext-rules::rlv2` 的既有公开路径；场景选项与层推进见 `rlv2/choice.rs`，商店生成与交互见 `rlv2/shop.rs`，招募流程见 `rlv2/recruit.rs`，地图生成与局结算分别见 `rlv2_map.rs`、`rlv2_settle.rs`。

## 10. 资源面

资源发布 ID、内容包 hash 与客户端资源版本不是同一个标识。下载、发布和启动导入见[资源更新](resource-updates.md)，不要把游戏 API 的 JSON/gzip 处理直接套到资源请求。

## 11. 运维与可观测

配置以 `dtnext-core::Config` 和实际启动参数为准，TOML 通过 `--config` 显式加载。管理面使用独立监听、运行线程与凭据，读玩家状态走分片控制通道，详见[管理面约束](gui-design.md)。

## 12. 性能模型与验收

按本轮目标采用 [AGENTS.md](../AGENTS.md) 的最小必要检查。旧吞吐、内存预算和多轮验收保留在归档及 `perf/`，不再作为每次修改的必跑门槛。

## 13. 实施路线

以当前任务涉及的契约、规则、状态与恢复分支为边界完成修改。业务覆盖和缺口从[审计导航](audit/README.md)定位，不沿用 M0/M1/M2 阶段标签判断当前状态。

## 14. 风险与开放问题

已有准备态分支与旧提交分支、持久化降级、旧存档迁移和不同客户端版本仍需在相关任务中分别判断。规划中的完整类型生成、统一提交或运营写命令，只有源码已接入才能视为实现。
