# DoctorateNext 架构约束与源码导航

开发流程、检查与提交约定见 [AGENTS.md](../AGENTS.md)。本项目不新增自动化测试。历史方案与基准见[设计归档](archive/common-docs-2026-11-17/design.md)和[性能实测](perf/)。

## 1. 设计约束

- 客户端契约决定 API 方法、路径、字段、响应信封和错误语义。游戏数值以当前内容包为准，机制按同版本客户端、官服实测和 [PRTS 知识库](kb/index.md) 核对。第三方服务端提供行为线索。
- 玩家状态由所属分片独占。网络层负责协议和投递，规则层负责业务变更，分片协调状态发布与持久化。
- 实时执行与 WAL 重放遵守同一业务语义。规则显式接收状态、内容包和业务时间，随机种子或结果可从 WAL 恢复。

## 2. 分层架构

| 职责 | 入口 |
| --- | --- |
| 进程启动、配置和时钟 | `dtnext-bin`、`dtnext-core` |
| Tokio/HTTP 接入、鉴权、契约路由 | [dtnext-net](../crates/dtnext-net/src/server.rs) |
| 按 uid 投递、执行玩家命令 | [router.rs](../crates/dtnext-shard/src/router.rs)、[request.rs](../crates/dtnext-shard/src/request.rs)、[runtime.rs](../crates/dtnext-shard/src/runtime.rs) |
| 业务规则、玩家分区、redb | `dtnext-rules`、`dtnext-state`、`dtnext-store` |
| 只读内容包、协议契约 | `dtnext-data`、`dtnext-contract` |

分片在各自的 OS 线程内打开状态库和 WAL。网络与管理投递走有界通道，共用 UID 分片选择。内容包、基建配方、家具索引和邮件种子等只读数据在启动分片前加载，实时请求和重放共享资源。见 [resources.rs](../crates/dtnext-shard/src/resources.rs)。

## 3. 请求生命周期

1. 网络层按生成契约完成鉴权与解码，再投递到玩家所属分片。
2. 分片按需恢复玩家。写操作先完成校验，再扣费、发奖或推进状态。
3. 准备态流程依次执行 `fork → 规则与响应 → WAL → 发布候选状态`。检查式追加失败时不发布候选状态。旧分支仍存在先记日志的流程，失败处理由各提交入口决定。见 [commit.rs](../crates/dtnext-shard/src/commit.rs)。
4. 分片返回响应并消费本次客户端 delta，持久化脏位留给快照。见 [player/](../crates/dtnext-shard/src/player)。

## 4. 玩家状态与 JSON 投影

`PlayerState` 保留实际 JSON 形状和未知字段，共享原始分区字节，按需解析。准备态按分区写时复制。状态修改走 `dtnext-state` 接口，同时维护 delta、投影缓存和独立的持久化脏位。`dnExt` 保存服务端扩展，从客户端全量和 delta 中排除。大响应复用分区字节和缓存，全量与基建缓存还受时间和版本影响。见[玩家状态](data/02-player-state.md)。

## 5. 协议与契约生成

在 `contracts/` 更新端点声明，通过 `tools/contract-gen` 生成 `dtnext-contract/src/generated.rs`，并同步更新分发、规则及写操作的恢复分支。见[协议文档](data/03-protocol.md)。

## 6. 内容包与资源发布

构建期提取官方资源并生成 schema 和索引，运行期 mmap 读取 FBO 与索引，JSON 载荷按各自格式读取。资源发布 ID、内容包 hash 和客户端资源版本分别标识不同对象。见[内容包](data/01-tables.md)和[资源更新](resource-updates.md)。

## 7. 管理面与配置

`dtnext-core::Config` 定义配置，TOML 通过 `--config` 加载。管理面使用独立监听、线程和凭据，经分片控制通道读取玩家状态。新增运营写命令经分片执行并记录 WAL。见[管理面约束](gui-design.md)。

## 8. 持久化：日志即事实

- 配置 `log_dir` 后，各分片在自身目录保存 WAL 和 `state.redb`。默认不配置日志目录，存储打开失败也可能降级为无持久化。以启动日志确认实际模式。
- redb 按 uid 和顶层分区保存基线，首次写全量，之后写持久化脏分区。分区和检查点持久化后才回收覆盖的 WAL。恢复时按分片检查点和玩家基线序号惰性重放日志尾部。`snapshot.bin` 和 `cold.log` 仅用于旧存档导入。见 [storage.rs](../crates/dtnext-shard/src/storage.rs) 和 [replay.rs](../crates/dtnext-shard/src/replay.rs)。
- 常规 WAL 追加使用 `flush`，整档导入在回包前使用 `sync_all`。`append` 记录失败告警，`append_checked` 将错误交给调用者。写入失败后关闭写入器，等待恢复。见 [persist.rs](../crates/dtnext-shard/src/persist.rs) 和 [storage.rs](../crates/dtnext-shard/src/storage.rs)。
- 邮件领取把玩家分区、恢复序号与邮箱行写入同一 redb 事务，成功后发布候选态。独立发放附件走 `OP_GRANT_MAIL_ITEMS`。支付确认通过 `OP_PAY_CONFIRM` 记录发货结果，恢复时同时更新玩家状态与订单行。见 [mail.rs](../crates/dtnext-shard/src/mail.rs) 和 [pay.rs](../crates/dtnext-shard/src/pay.rs)。
- 奇象巡展画像和二进制记录由所属分片事务保存。跨分片生物交换先预留双方并校验候选态，再写 `arkhub-exchanges.redb` 的提交决定。双方各自提交分区与幂等标记，启动或后续请求可补做已决定的交换。两条路径都要求状态库可用。见 [arkhub.rs](../crates/dtnext-shard/src/arkhub.rs) 和 [交换提交](../crates/dtnext-shard/src/arkhub/exchange.rs)。

## 9. 规则层

规则层不做 IO、不直接读取系统时钟，影响结果的遍历保持确定顺序。新增写操作使用未占用 WAL op，并维护实时与恢复路径。

### 基建

分片协调时钟、内容包、WAL 和下次事件时间，实时同步与版本化 WAL 重放共用 `tick_elapsed`。规则按业务秒分段，首次接管导入档沿用房间基线，之后先以旧速率结算到变化边界，再重新计算技能。`dnExt.building.elapsedThrough` 防止重复或逆序结算。独立基建同步有状态变更时追加带版本的 `OP_BUILDING_ELAPSED_RECYCLE`，再发布候选态。见[分片时钟](../crates/dtnext-shard/src/building.rs)、[时间推进](../crates/dtnext-rules/src/accrue/elapsed.rs)和[旧记录入口](../crates/dtnext-shard/src/replay/building_legacy.rs)。

`building_skills.rs` 负责技能解析、档位与作用域，效果在各设施规则中计算。资源点先汇总原始产出，再按无环依赖派生新点数并保留来源。信赖气泡模式启用后，进驻气泡每日 04:00 生成，副手和活动室气泡每日 04:00、16:00 生成。版本差异、字段投影和概率的证据边界见[基建技能审计](audit/building-skills-2026-11-22.md)和[版本定义](../crates/dtnext-shard/src/persist.rs)。源码见[技能解析](../crates/dtnext-rules/src/building_skills.rs)与[资源点](../crates/dtnext-rules/src/resource_points.rs)。

### 常驻玩法

| 玩法 | 状态与执行入口 |
| --- | --- |
| 集成战略 | `rlv2` 是分片实时执行和重放的共同入口。开局、探索、战斗、特殊区域和结算各自管理生命周期。客户端状态写入 `current` 与 `outer`，随机状态和探索控制信息留在 `dnExt`。见 [规则门面](../crates/dtnext-rules/src/rlv2.rs)、[局外与黑流树海](research/rlv2-meta-flow.md)、[区域与零件](research/rlv2-zone-reward.md)、[商店与应急助力](research/rlv2-shop-data.md)。 |
| 保全派驻 | `tower` 保存客户端状态，`dnExt.tower` 保存助战事实与待入库报酬。分片先准备状态与响应，再记录 WAL，重放复用规则和已记录种子。见[保全派驻规则](../crates/dtnext-rules/src/tower.rs)和[周期调研](research/tower-period-semantics.md)。 |
| 卫戍协议 | 个人局固定开局内容包并将局内状态保存在所属分片的 `dnExt`。联合房间串行保存席位、匹配索引和场景，分片先原子提交进度、余额与结算收据，再确认席位入账。HTTP 与独立 TCP 处理契约和投递。见[卫戍协议专题](research/stronghold-spec.md)。 |
| 公开招募 | 规则管理空闲、进行中和可领取三态。内容包提供候选和费用，WAL 保存抽取结果，刷新标签前先结算办公室。见[招募规则](../crates/dtnext-rules/src/recruit.rs)。 |

### 限时活动

活动玩法和领奖分别遵守 `activity_table` 的开放期、奖励期。登录与签到由分片按北京时间 04:00 推进。活动进度、奖励与领取标记随玩家分区一同提交，全服计数和玩家状态落同一分片事务后再汇总。业务覆盖见[审计导航](audit/README.md)，活动勋章见[模板实现](research/activity-medal-implementation.md)。

- 初代危机合约（`TYPE_ACT5D1`）从显式配置的归档日选择作战轮换和商店期。规则层维护合约、分期最高分、任务、旧货币和库存，分片验证战报并原子提交活动进度和发货分区。[归档配置与数据依据](../data/rune/README.md)

- 别传模板 `TYPE_ACT9D0` 覆盖国服 PC 2.7.91 内容包的 61 期。关卡和首通状态跨首开、复刻及常驻沿用，限时区使用当期 `ZoneValidInfo`，战斗按开战时的期次结算。任务和货币分期保存。活动钱包镜像、信赖名单、新闻与迷你剿灭最高击杀数投影到 `activity.TYPE_ACT9D0`，兑换期结束后将活动节点移入 `dnExt`。复刻任务与商店按 `ReplicateList` 转换重复家具。四项已有专用玩法的活动见下表。
- 首通代币与信赖名单按[逐期 PRTS 修订](../data/act9d0/sources.tsv)和内容包的关卡、道具及干员 ID 核对。常规三星代币按理智等量发放，骑兵与猎人复刻 GT-1 至 GT-6 为十倍。二星使用三星数量的一半并向下取整。内置货单覆盖部署目录缺失的 41 家，其余由部署目录和玛莉娅·临光内置货架提供。昨日海的商品与分组编号取客户端响应样本，其余补录货单按对应 PRTS 修订取售价、限购与数量，编号按货单顺序推定。
- 常驻使用 `retro_table` 结算。本服完成过对应限时关卡的玩家在常驻开放后自动获得回溯块。先常驻后复刻的插曲记录期间首次三星通关的来源，复刻期间通过 `retro.rewardPerm` 投影待领权限。补领同时提交逐关限定奖励和权限消费。只有待领 ID 的导入存档保留权限，缺逐关来源时返回错误。部分时期的国服公告记载为邮件补发，本服使用客户端回溯补领入口。见[活动规则](../crates/dtnext-rules/src/act9d0.rs)、[遗尘漫步复刻](https://prts.wiki/w/遗尘漫步2022)、[覆潮之下复刻](https://prts.wiki/w/覆潮之下2022)和[巴别塔复刻公告](https://ak.hypergryph.com/news/7397.html)。
- 画中人、遗尘漫步和照我以火的七枚特殊勋章按战报中的晦明布置、护盾破裂、国度处决及芦苇末态结算。统计来自客户端 `buff_template_holder`、关卡地块及 `LogExtraBattleInfoForTile`。芦苇按 0／1／2 的模式编号读取聚合计数，只有覆盖全场 29／33 格的战报才判定达成，模式键的完整线上载荷和晦明之印战败计数尚待实战核对。见[勋章规则](../crates/dtnext-rules/src/medal_progress.rs)和[光荣之路存档](https://prts.wiki/w/光荣之路/存档)。

- 纷争演绎（`TYPE_ACT42D0`，2023 年国服 `act42d0`）通关主线 3-8 后开放。PC 2.7.91 内容包的 `Activity.TypeAct42D0Data` 提供四个交战区域、20 项增益、两种作战共 17 关和 65 档思维下潜奖励。拟构战场按增益成本评定拟真等级，补齐同关低等级与同区低难度奖励，满拟真通关转折点作战后解锁下一区域。创伤干预使用 PC 2.7.91 战报 `DETAILED,<完成波数>,<总波数>,strife_finish_wave` 结算实际完成的目标。客户端任务以 `state > 0` 显示完成，服务端用 `target: 1` 和 `value: 0/1` 表示每波目标。进度、领奖和勋章写入客户端分区，开战凭证及最近的结算回执存于 `dnExt`，分片经检查式 WAL 同批提交。历史游玩需要包含当期界面和关卡的客户端资源。[活动规则](../crates/dtnext-rules/src/act42d0.rs) · [官方公告](https://ak.hypergryph.com/news/2023095012) · [PRTS r441623](https://prts.wiki/w/纷争演绎?oldid=441623)

- 共竞目标（`TEAM_QUEST`，2025 年国服 `act1teamquest`）在通关 3-8 后开放。PC 2.7.91 内容包提供开放期、两人小队、27 项任务的积分和 20 档里程碑，任务阈值取当期任务表。组队码、邀请收件箱、队员索引和个人统计镜像由各分片共享的 `team-quest.redb` 原子更新。申请退队于次日北京时间 04:00 生效，生效前可撤回。未领取的任务按当前队员重新累计，领取标记、已得积分和奖励随玩家分区写入 WAL。
- 共竞目标读取 `act2multi` 的个人赛季统计。导入档可回算通关、嘉奖印章、称号和选手影集的可证下界，分享可读取已完成比赛、收到的点赞和协助玩家数。其余指标由服务端私有累计值 `dnExt.teamQuestStats.act2multi` 提供。当前 `MULTIPLAY_V3` 对局结算尚未接入，新比赛无法自动更新这些统计。组队窗口、退队后的计数、任务阈值和领奖口径见[国服公告](https://ak.hypergryph.com/news/0715.html)及 [PRTS 共竞目标](https://prts.wiki/w/促融共竞2共竞目标)。[玩家规则](../crates/dtnext-rules/src/team_quest.rs) · [统计读取](../crates/dtnext-rules/src/team_quest/progress.rs) · [小队持久化](../crates/dtnext-shard/src/team_quest/journal.rs)

- 争锋频道（国服青草城、蜜果城、绿藤城）从内容包读取活动与领赏窗口、五种模式、回合参数、每日活跃和里程碑。单人战报绑定已登记的战斗编号，校验回合与礼物点变化后结算。多人 TCP 房间串行推进观赛，客户端用同一回合种子播放战斗，服务端按真人的多数结果结算。匹配最多等待 15 秒聚集本服玩家，随后用内容表 NPC 补位。分片保存各玩家的会话结算凭证，发放积分、活跃奖励与勋章时通过 WAL 同批提交领取状态。连接配置见[协议契约](data/03-protocol.md#请求体与路由)。规则参见[青草城](https://prts.wiki/w/争锋频道：青草城)、[蜜果城](https://prts.wiki/w/争锋频道：蜜果城)、[绿藤城](https://prts.wiki/w/争锋频道：绿藤城)和[国服七周年公告](https://ak.hypergryph.com/news/3046)。

- 500 万下载纪念限时任务（2019 年国服 `MISSION_ONLY`／`0D5act`）在奖励窗口内同步活动入口、任务和组状态。16 项任务的条件、阈值和奖励取内容包。战斗结算按参考模板在真实通关时累计理智净消耗和击杀，其他计数取实际扣除的龙门币和干员获得的经验。单项奖励中省略的类型由物品表和干员表解析。全部单项奖励领取后，组领奖接口一次性发放阿米娅「报童」。奖励期满后移除入口，保留任务进度和领取标记。见[活动规则](../crates/dtnext-rules/src/mission/mission_only.rs)、[官方公告](https://ak.hypergryph.com/news/201905193.html)和[PRTS 任务表 r430441](https://prts.wiki/w/下载人数突破500万纪念活动?oldid=430441)。
- 限时积分活动（`COLLECTION`）读取 PC 2.7.91 内容包的 11 期任务、里程碑及理智补给期限。活动进度取业务事件，集成战略的计数按活动和当局保存，到探索结算时入账。梦城堡模拟训练按活动期内跨越养成门槛的干员计数，同一干员每项任务计一次。任务通过已有列表接口领取，积分和里程碑历史保存于 `activity.COLLECTION[活动 ID].point/history`。里程碑按累计积分发奖，重返古堡达标时自动领取。分片将积分、领取标记和奖励一次提交。活动结束后，公告指定的溢出积分按 1:20 生成龙门币折返邮件，待发记录和邮箱原子结清。见[活动规则](../crates/dtnext-rules/src/mission/collection.rs)、[梦城堡模拟训练](https://prts.wiki/w/梦城堡模拟训练)、[重返古堡](https://prts.wiki/w/重返古堡)、[元宵公告](https://ak.hypergryph.com/news/2020022469.html)和[界园志异公告](https://ak.hypergryph.com/news/1478.html)。

  2019 至 2020 年四期的日常总额为每日 150。2020 年同期表在累计日常点数 6／10／20 时发放 40／50／60 点，服务端映射到现行任务组的最近可达档位，现行终档不足 20 时在终档发完。2019 年两期沿用该分配。重返古堡的公告提到每日任务，当期表和玩法资料缺少相应点数档位。补给 VIII 的 25 个候选取国服详情抓包，默认权重按同候选的补给 IX 估计为蓝色 25%、绿色 75%，组内等权。里程碑记录的 `ts` 按业务秒写成字符串。生息演算任务、银凇止境预设探索和界园留钱任务依赖本仓尚缺的玩法入口。见[火蓝之心首开](https://ak.hypergryph.com/news/2019084798.html)、[肯德基积分](https://prts.wiki/w/明日方舟×肯德基合作活动)、[元宵同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/99476bdc57937ba7df06fcb622ad0bd35f14cb48/zh_CN/gamedata/excel/mission_table.json)、[一周年同期表](https://github.com/Kengxxiao/ArknightsGameData/blob/dd8d210e03c8a62b550dbaa56e34d0fa418747f7/zh_CN/gamedata/excel/mission_table.json)、[重返古堡公告](https://ak.hypergryph.com/news/8506.html)及[预设探索公告](https://ak.hypergryph.com/news/0738)。
- 引航者试炼（`BOSS_RUSH`，国服 #01–#06）由 `activity_table.Activity.DefaultBossRushData` 提供赛季关卡、编队、波次奖励、遏制单元和试炼之路档位。`dungeon.stages` 保存通关进度，`activity.BOSS_RUSH` 保存各难度最高波次、试炼经验和黑盒余额。战斗结算按完成的最高波次发放当场经验，并在首次通关时追加奖励。`dnExt.bossRush` 保存开战凭证和当场编队、遏制单元。分片经检查式 WAL 一并提交结算、任务、勋章和发奖。技能与部署累计采用活动任务文字口径，计入有相应战报统计的败局。见[规则](../crates/dtnext-rules/src/boss_rush.rs)、[官服 #06 公告](https://ak.hypergryph.com/news/2837.html)及 [PRTS 机制 r444337](https://prts.wiki/w/引航者试炼?oldid=444337)。
- 逐影集趣（`ACT_DP`，2026 年国服 `act1dp`）由 2.7.91 内容包的 `Activity.ActVasebreakerData` 提供编队人数、积分、50 档逐影之礼和 5 项贴纸，关卡表提供 21 个关卡的前置条件和固定编队标记。过关评价写入 `dungeon.stages`，积分、贴纸与领取标记写入 `activity.ACT_DP`。专用战斗路由通过 `dnExt.actDp` 保存开战凭证及最近的结算回执，单项和批量领奖沿用通用里程碑路由。分片通过同一 WAL 事务提交结算和发奖。限时贴纸优先取客户端全云团开启耗时，缺该统计时用逐个云团的开启时间，排除风暴吹散。扬风奖章按活动文字累计有效战报中的吹散数，包含败局并排除教学关。风暴吹散是否计入限时贴纸缺少官服结算样本。历史游玩需要包含活动界面和关卡的当期客户端资源。[活动规则](../crates/dtnext-rules/src/act_dp.rs) · [官方公告](https://ak.hypergryph.com/news/2819.html) · [PRTS r431438](https://prts.wiki/w/逐影集趣?oldid=431438)


- 第十二章战备支援（2023 年国服 `MAIN_BUFF`）从关卡存档回算十项限时任务，单领及一键领取沿用客户端通用任务接口，理智补给有效期取内容包。两期干员名单同步至 `activity.MAIN_BUFF.*.favorList`，活动结束后移除入口并保留领奖记录。主题曲与资源收集在有效战斗中按开战期与关卡解锁状态累计信赖加成。全员加成的 30% 和 50% 以及当期干员的额外 50% 取内容表，EP12 新干员登场采用额外 50%，叠加按百分点相加。PC 2.7.91 内容表在北京时间 4 月 6 日 12:00 切换二期，公告与新干员登场为 16:00。任务、实际发奖和信赖变更随玩家分区写入 WAL。[活动规则](../crates/dtnext-rules/src/mission/main_buff.rs) · [国服预热公告](https://ak.hypergryph.com/news/2023033398) · [国服 EP12 公告](https://ak.hypergryph.com/news/2023033313.html) · [PRTS r434450](https://prts.wiki/w/主题曲第十二章预热?oldid=434450)
- 战备支援（2023 国服 `MAINLINE_BP`）从关卡存档回算支援备忘录，二期开启固定里程碑和循环荣耀奖励。任务、里程碑、理智补给有效期及碎片激励读取当期内容表，11-1 任务按表要求标准实战或以上。二期主题曲和资源收集的三星通关按实耗理智和最高已解锁激励发放碎片。二星掉落缺少国服样本。两期信赖比例采用 BWiki 记载，EP13 新干员登场额外信赖采用 50%。客户端进度位于 `activity.MAINLINE_BP`，结算和领取随玩家分区写入 WAL，活动结束后将活动节点归档到 `dnExt`。2023 年 10 月的里程碑补发为一次性运营邮件。[活动规则](../crates/dtnext-rules/src/mainline_bp.rs) · [国服一期](https://ak.hypergryph.com/news/2023095008) · [国服二期](https://ak.hypergryph.com/news/2023095609) · [国服 2.1.01 内容表](https://github.com/Kengxxiao/ArknightsGameData/blob/55f346be8344763d05608148255c9551e3c1e77f/zh_CN/gamedata/excel/activity_table.json) · [PRTS r402076](https://prts.wiki/w/主题曲第十三章预热?oldid=402076) · [BWiki 信赖提升](https://wiki.biligame.com/arknights/战备支援2309#信赖提升) · [补发公告](https://ak.hypergryph.com/news/2023105361.html)
- 2025 年国服特别公开招募（`RECRUIT_ONLY`）按 `BasicInfo` 同步活动状态，保底标签、次数和生效时间取 `RecruitOnlyData.RecruitData`。每期首次成功使用办公室联络次数手动刷新时加入保底标签，分别对应资深干员和高级资深干员。活动用量记录在 `activity.RECRUIT_ONLY[活动 ID].used`，与标签和联络次数一同写入 WAL。响应按 PC 2.7.71 客户端声明发送 `recruitOnlyChangeTag`。选中标签后按常规 9 小时公招规则结算。[特别公开招募规则](../crates/dtnext-rules/src/recruit/recruit_only.rs) · [2025 国服公告](https://ak.hypergryph.com/news/2830) · [国服一期刷新实录](https://www.reddit.com/r/arknights/comments/1ofqyi2/comment/nlkew7g/) · [PRTS 公开招募 r430506](https://prts.wiki/w/公开招募?oldid=430506)

- 主题曲限时纪念活动（`TYPE_MAINSS`）覆盖国服 EP15「离解复合」、EP16「反常光谱」和 EP17「相变临界」。限时入口要求通关 3-8，常驻入口按章节前置开放，通关、首通和沙盘推演进度沿用原关卡 ID。绝境作战同时校验关卡开放时间、前置关及推演分数。活动期按内容包的限时掉落名单在三星结算时发放实耗理智等量代币，当期指定关卡首次三星另发 40 枚。限时任务在战斗期推进，已达成任务可在兑换期领取。常驻任务独立领取，EP17 的共享终端以关卡评级和战报中的两个泄漏源计数解锁 19 条线索。`activity.TYPE_MAINSS` 投影信赖名单及 `tshop` 余额，分片的检查式 WAL 一并记录关卡、任务、奖励和线索变化。[活动规则](../crates/dtnext-rules/src/mainss.rs) · [国服 EP15](https://ak.hypergryph.com/news/6274.html) · [国服 EP16](https://ak.hypergryph.com/news/9609.html) · [国服 EP17](https://ak.hypergryph.com/news/3046) · [PRTS 主题曲与推演](https://prts.wiki/w/关卡一览/主题曲) · [PRTS 共享终端](https://prts.wiki/w/关卡一览/主题曲/共享终端)

  三期窗口使用 PC 2.7.91 内容包，活动起点早于对应公告的实际上线时间。EP15 再战激励在开战时正常扣除理智，未通关关卡失败时全额返还。信赖按 PRTS 记录在消耗理智的主题曲及资源收集关卡增加 50%，线索战报计数在胜利结算时累计。EG-7 至 EG-11 校验章节通关与纪念物，剧情完成和一次性领奖写入 `dungeon.cowLevel`。离解复合商店按公开货单恢复，历史存档核对了前 13 个商品键，其余商品键与分组采用同类商店结构。罗德岛物资补给 IX 使用 3,838 次国服实测频数，VIII 和 X 沿用 IX 的稀有度比例并在各稀有度内等权，部署目录可覆盖。[PRTS 离解复合](https://prts.wiki/w/离解复合) · [PRTS 反常光谱](https://prts.wiki/w/反常光谱) · [PRTS 相变临界](https://prts.wiki/w/相变临界) · [PRTS EG-11](https://prts.wiki/w/EG-11_时间之后) · [企鹅物流国服补给 IX](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_12)

  EG-11 当前使用存档已有的「AMa-10」。17-18 的隐藏掉落要求击碎「终始」阶段的全部防火墙漏洞。两份本地内容包仅在展示奖励列出该道具，`ConditionalDropInfo` 均为空。PC 2.7.91 的原生 `DestroyWallTile` 更新墙体与地块，标准 `/quest/battleFinish` 读取聚合战报，`Mainline17BattleUIPlugin` 继承空的原生 `HookBattleData`。17-18 的限时与常驻关卡均设置 `CanBattleReplay=false`。自动发放仍缺成功掉落时的原版结算证据，尤其是客户端运行期热修的行为。[PRTS 17-18](https://prts.wiki/w/17-18)
- 哗啦啦祈愿牌（2023 国服 `act1flip`）每日首次可翻一张，当日未触发幸运翻牌则次日首翻保底。16 张普通奖励按当期奖品表复原并等权、不放回抽取，未触发保底时的幸运概率采用本地 50%，普通奖励的内部编号按本地顺序分配，两个展示家具沿用客户端编号。配置中的牌位、大奖礼包与理智过期时间来自 `DynActs`，联动券使用寻访表的有效期。翻牌结果及奖励随玩家分区提交，未触发幸运的日期保存在 `dnExt`。[官方活动公告](https://ak.hypergryph.com/news/2023033669.html) · [PRTS 奖品表 r402161](https://prts.wiki/w/哗啦啦祈愿牌?oldid=402161)
- 开关签到（`SWITCH_ONLY`）按内容包原始奖励 ID 发放。全平台 PV 达标时间由运营写入 `data/activity/switch-releases.json`，格式为活动 ID 到「奖励 ID → Unix 秒」的映射。比如 `{"act1switch":{"act1switch_reward_50W":1688112000}}` 中的时间是配置示例。重启读取文件并更新配置库，文件缺席时沿用库中配置。历史活动缺少可核实的达标时间，未配置的档位保持锁定。同步与领奖都会推进到期档位，已开放或领取的档位保留在玩家存档中。[国服宿于繁星公告](https://ak.hypergryph.com/news/2023065436.html) · [PRTS 登览锦绣规则](https://prts.wiki/w/明日方舟×中国国家地理合作活动)
- 产业合作洽谈会（`FLOAT_PARADE`，2022 国服 `act1float`、2023 国服 `act2float`）按北京时间 04:00 推进日程，每日一次，错过的次数失效。服务端按 PC 2.7.91 内容表的时间开放，两期首日均为北京时间 12:00，公告均标为 16:00。行业、日签奖池、策略变化量和赞助取 `activity_table.Activity.FloatParadeData`。签齐当期同行业所有企业时，最后一天一并发放赞助。客户端读取 `activity.FLOAT_PARADE` 的当日进度和结果，`dnExt` 保留签约记录，分片将结果和余额同时写入 WAL。同日以相同策略重试时返回原奖励明细。内容包只给出概率变化量，本地按 `1 + RewardVar` 加权抽取。[活动规则](../crates/dtnext-rules/src/activity_checkin/float_parade.rs) · [2022 国服公告](https://ak.hypergryph.com/news/2022103870.html) · [2023 国服公告](https://ak.hypergryph.com/news/2023105399.html) · [PRTS 策略表](https://prts.wiki/w/感谢庆典2023/活动公告)

| 玩法 | 状态与证据入口 |
| --- | --- |
| 故事集 | PC 2.7.91 内容包含 21 部，18 部使用 `activity.MINISTORY` 和 `tshop`，战地秘闻、洪炉示岁、午间逸话使用 `activity.TYPE_ACT4D0` 的累计里程碑。作战按开战时的活动及区域结算，兑换和领奖遵守各自窗口。分片将实际战斗奖励、钱包、进度和勋章一起写入 WAL。现代故事集的首通代币和货单依照各期 PRTS 明细，历史三期的首通代币量按相近活动推定。十字路口和丛林症结的 PC 内容表开放时间为北京时间 07:00，公告为 12:00，服务器采用内容表。归档后按展示期解锁剧情和领取记录修复奖励，好久不见只在限时活动开放。历史限时页面依赖当期客户端资源包。见[活动规则](../crates/dtnext-rules/src/story_collection.rs)、[归档规则](../crates/dtnext-rules/src/story_review.rs)、[PRTS 活动一览](https://prts.wiki/w/活动一览?oldid=403840)、[情报处理室](https://prts.wiki/w/情报处理室)、[十字路口公告](https://ak.hypergryph.com/news/6252.html)和[丛林症结公告](https://ak.hypergryph.com/news/9686)。 |
| 喧闹法则 | 国服 2019 首开 `act5d0`、2020 复刻 `act14d7` 和常驻别传共享关卡与首通记录，常驻奖励采用记录修复。分区与开战时间取 PC 2.7.91 内容表，两期分别完成 20 项评定并领取 35 枚终极企鹅勋章。指挥终端与便携式补给站按客户端战报中的技能触发和部署统计判定。勋章写入 `activity.TYPE_ACT5D0.*.point_reward.points`，35 档累计奖励写入 `got`，复刻重复取得的七件限定家具按内容表兑换情报凭证。情报凭证区叠加当期补货，并按后续批次补足两项当期新上架材料。分片将关卡、任务进度和实际奖励写入同一 WAL 提交。CB-10 的掉落比例取企鹅物流国服样本，常驻沿用复刻的样本分布，二星掉落按三星数量减半向下取整。历史限时页面依赖当期客户端资源。见[活动规则](../crates/dtnext-rules/src/act5d0.rs)、[评定规则](../crates/dtnext-rules/src/mission/act5d0.rs)、[首开公告](https://ak.hypergryph.com/news/2019114364.html)、[复刻公告](https://ak.hypergryph.com/news/2020117056)、[PRTS 首开 r430628](https://prts.wiki/index.php?oldid=430628)、[PRTS 复刻 r430629](https://prts.wiki/index.php?oldid=430629)、[PRTS 情报凭证区 r451223](https://prts.wiki/w/采购中心/凭证交易所?oldid=451223)及[企鹅物流样本](https://penguin-stats.io/PenguinStats/api/v2/result/pattern?server=CN&show_closed_zones=true&stageFilter=act5d0_10)。 |
| 沃伦姆德的薄暮 | 首开 `act11d0`、复刻 `act5sre` 和常驻别传共用关卡进度。规则按开战时刻选择限时掉落或常驻关卡表。两期焦朽事记各自计数，复刻继承五条古旧日记。领取搜查令写入背包，开启迷雾与扣令一并提交。常驻通过回溯区块开放，记录修复沿用 `retro` 规则。首通币和八月集市货单据 [PRTS 首开 r431174](https://prts.wiki/index.php?title=沃伦姆德的薄暮&oldid=431174) 与 [2021 复刻](https://prts.wiki/w/沃伦姆德的薄暮复刻)，复刻继承与情报凭证见[官方公告](https://ak.hypergryph.com/news/2021069089.html)。商店商品编号按历史存档和货单顺序复原。留声机阵营转换取自两期 `config_buff_template_holder`，战报键形状来自 PC 2.7.91 的 `LogExtraBattleInfo`。日记检查占领事件，勋章按装置实例计算期末归属。见[活动规则](../crates/dtnext-rules/src/act11d0.rs)与[任务规则](../crates/dtnext-rules/src/mission/act11d0.rs)。 |
| 绿野幻梦 | 2022 首开 `act19side`、2023 复刻 `act19sre` 和常驻别传共享关卡、首通与解密进度。活动要求通关主线 1-10，首开实验基地按公告自北京时间 16:00 开放，莱茵总部第二周开放。两期各有 24 项数据采集任务，并分别维护试剂与商店。三星战报中的装甲击毁和多萝西存活推进四条实验记录，确认后开放 DV-S-1、DV-S-2。记录修复沿用 `retro` 的星数奖励。两期战斗按开战时间选择活动掉落，分片将实际掉落、任务、解密和勋章同时写入 WAL。常规掉落采用国服样本的单项产率，家具在对应主题内等权抽取。两星试剂暂按理智的一半向下取整。商店商品编号根据历史存档和货单次序复原。见[规则](../crates/dtnext-rules/src/act19side.rs)、[隐藏关](../crates/dtnext-rules/src/act19side/hidden.rs)、[首开公告](https://ak.hypergryph.com/news/2022066973)、[复刻公告](https://ak.hypergryph.com/news/2023075237.html)、[PRTS 首开 r431323](https://prts.wiki/w/绿野幻梦?oldid=431323)、[复刻 r431328](https://prts.wiki/w/绿野幻梦2023?oldid=431328)和[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act19side_zone1/act19side_06)。 |
| 多索雷斯假日 | 首开和复刻按各自窗口结算。标志物收藏和定制方案共用 `charm`，调查手册进度、照片里程碑、待领取首次收集奖励和回收进度按活动保存。开战凭证和代理记录保存实际方案。关卡、商店与奖励写通过分片提交和恢复。常驻别传使用回溯表掉落并解锁全部标志物。随机掉落按国服样本的关卡和稀有度频率抽样，同稀有度候选等权。见 [规则](../crates/dtnext-rules/src/act12side.rs)、[首开公告](https://ak.hypergryph.com/news/2021079658.html)、[复刻公告](https://ak.hypergryph.com/news/2022076042)、[首开机制](https://m.prts.wiki/w/多索雷斯假日)、[国服掉落样本](https://penguin-stats.io/result/stage/act12side_zone1/act12side_01)。 |
| 落叶逐火 | 2023 首开 `act24side` 和 2026 复刻 `act24sre` 共用关卡进度及首通标记。各期保存任务、用餐次数、工具配置、炼金素材、余值和奖池库存。战斗凭证固定开战期次与工具，复刻的委托柜台关卡重新生成代理记录。分片一次提交战斗结果、任务和素材，恢复时直接应用已提交的分区。见[活动规则](../crates/dtnext-rules/src/act24side.rs)、[任务规则](../crates/dtnext-rules/src/mission/act24side.rs)、[首开公告](https://ak.hypergryph.com/news/2023033669.html)和[复刻公告](https://ak.hypergryph.com/news/9699)。 |
| 泡影苍霆 | 2026 年 `act50side` 共用怪猎联动协议并独立保存翔虫技、炼金及猎人笔记。遭遇写入敌人图鉴，调查奖励更新秘密线索，领取群兽入侵委托奖励并通关 TD-8 后开放 TD-P-1。分片随战斗或领奖提交状态分区。开放时间及 TD-8 委托等级门槛以 PC 2.7.91 内容包为准。包内首日为 07:00，公告为 12:00，TD-8 委托参数为二星，文案为三星。首通素材数量按 PRTS 记录，常规素材组合与无限炼金权重按企鹅物流国服样本估计。见[共享规则](../crates/dtnext-rules/src/act24side.rs)、[任务规则](../crates/dtnext-rules/src/mission/act24side.rs)、[活动公告](https://ak.hypergryph.com/news/0701.html)、[PRTS r439137](https://prts.wiki/index.php?title=泡影苍霆&oldid=439137)、[关卡样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_08)和[炼金样本](https://penguin-stats.io/zh/result/cn/stage/act50side_zone1/act50side_gacha)。 |
| 火山旅梦 | 2023 首开 `act27side`、2024 复刻 `act27sre` 和常驻别传共用关卡进度及首通标记。多利的任务单、商店余额、风情街营业和里程碑分期保存。营业按北京时间 04:00 推进，商品组固定于开店时。`activity.TYPE_ACT27SIDE` 保存客户端续局状态，`dnExt` 保存营业日、竞争对手库存和随机种子。战斗与营业奖励、勋章和状态由分片提交，恢复直接应用已提交的分区。见[营业规则](../crates/dtnext-rules/src/act27side.rs)、[关卡与代币](../crates/dtnext-rules/src/act27side/event.rs)、[PRTS 首开](https://prts.wiki/w/火山旅梦)和[复刻](https://prts.wiki/w/火山旅梦2024)。 |
| 水晶箭行动 | `act32side` 按 2024 年国服首开实现。关卡开放与领奖使用内容包各自的窗口，集章卡同时写入 `tshop.shop_act32side.coin` 和 `activity.TYPE_ACT9D0.act32side.coin`。任务进度保存在 `mission.missions.ACTIVITY`，CR-MO-1 的最高单场击杀保存在 `campaignCnt`。通关 CR-3 至 CR-5 按陷阱任务表解锁装置，最多编入两种。录制时的配置由客户端随代理记录保存。战斗、任务及装置变化由分片提交并经 WAL 恢复。见[活动规则](../crates/dtnext-rules/src/act32side.rs)和[任务规则](../crates/dtnext-rules/src/mission/act32side.rs)。 |
| 玛莉娅·临光 | 首开 `act13d5` 与复刻 `act7sre` 共用关卡进度，各自在 `activity.TYPE_ACT9D0` 保存新闻阅读时间和证券余额镜像。战斗和剧情解锁新闻，任务按期结算。后续常驻时间取 `retro_table`。首开勋章参数取国服 1.1.90，复刻参数沿用现行表。商店优先使用部署目录，缺失时用两期货架记录。样本未覆盖的商品编号按目录顺序补齐，两星证券暂按理智的一半向下取整。见[规则](../crates/dtnext-rules/src/act13d5.rs)、[首开内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/a6bc8d1458ea4e49bddda4bdd96c54ccb6fc39d7/zh_CN/gamedata/excel)、[PRTS 首开 r431258](https://prts.wiki/w/玛莉娅临光?oldid=431258)、[PRTS 复刻](https://prts.wiki/w/玛莉娅临光2021)和[官方复刻公告](https://ak.hypergryph.com/news/2021090846.html)。 |
| 长夜临光 | `activity.TYPE_ACT13SIDE` 保存议程提案、候选和接取栏，`mission.missions.ACTIVITY` 保存两期各自的长期事务。声望和城市霓虹钥匙沿用库存，复刻继承声望及既有通关状态。分片冻存事务提交后的分区，战斗 WAL 记录实际掉落与每日事务命中。客户端按库存声望和通关记录解锁信息端口。当前内容包省略阵营和报酬抽取权重，服务端按事务发布方、开放阵营及玩家偏好抽取。商业展销优先使用外置目录，内置目录按当期公开价格与库存还原，部分商品编号为本地推定。见[规则](../crates/dtnext-rules/src/act13side.rs)、[原版（2021）](https://prts.wiki/w/长夜临光)和[复刻（2022）](https://prts.wiki/w/长夜临光复刻)。 |
| 奇象巡展 | 网关处理会场、信息素、交换与拟合，分片结算捕捉、道具和奖励。会场和进行中的拟合保存在进程内。国服 2026 年夏日嘉年华的成功扫描和拟合胜利均有机会掉落道具，确切奖池和权重尚待取证。本地暂用 20% 概率，在标准级和专业级诱引剂、信息素中等权抽取一件，跳过持有量已达内容包上限的候选。抽取以玩家和战斗标识为种子，奖励与背包变更由分片同时提交。见[网关](../crates/dtnext-net/src/arkhub/mod.rs)和 [PRTS r430656](https://prts.wiki/index.php?title=奇象巡展&oldid=430656)。 |
| 愚人号 | 首开、复刻、插曲读取各自的地图和开放期，共享 `deepSea` 探索和关卡进度。复刻按本期宝箱与任务 ID 单独领奖，插曲的限定奖励由记录修复发放。战斗 WAL 保存开战时选用的组件、结算统计及实际掉落。现行内容包省略了部分地图前置，规则按主线索引、公开流程与历史存档恢复。苦鳞酒馆优先使用外置目录，内置目录按公开兑换表和历史购买记录恢复。依据为 2022 首开、2023 复刻和 PC 2.7.91 客户端契约。见[规则](../crates/dtnext-rules/src/act17side.rs)、[首开公告](https://ak.hypergryph.com/news/2022046448.html)、[复刻公告](https://ak.hypergryph.com/news/2023043553.html)、[PRTS 首开](https://prts.wiki/w/愚人号)和[复刻](https://prts.wiki/w/愚人号2023)。 |
| 揭幕者们 | 2024 首开 `act38side`、2025 复刻 `act38sre` 与常驻曲谱继承关卡和首通记录。关卡与奖励按开战时点选用对应期次，日程单、集市余额和委托各期独立。装配工坊按内容包开放样片与装药，配置持久保存在 `firework`。关卡、奖励和活动进度在所属分片同时提交。见[活动规则](../crates/dtnext-rules/src/act38side.rs)。 |
| 众生行记 | 2025 首开 `act42side`、2026 复刻 `act42sre` 和常驻别传共用关卡及首通状态。两期限时订单、哄睡指标和甜梦会堂各自结算。`activity.TYPE_ACT42SIDE` 投影订单、日志及可领取标记，`dnExt` 保存北京时间 04:00 的咖啡与赠品档位，以及开战时已接的订单。部署和唤醒按 PC 2.7.91 的 `LogExtraBattleInfo` 与 `buff_template_holder` 判定。分片将结算后的进度与发奖分区一并写入 WAL。工坊入口在关卡结束后的领奖期继续开放，日刷新沿用该窗口。赠品盒默认按已知候选等权抽取，首开货单编号按分组顺序重建。见[规则](../crates/dtnext-rules/src/act42side.rs)、[PRTS 首开 r448226](https://prts.wiki/index.php?title=众生行记&oldid=448226)、[复刻 r448229](https://prts.wiki/index.php?title=众生行记2026&oldid=448229)和[赠品盒 r431456](https://prts.wiki/index.php?title=铳械工坊赠品盒&oldid=431456)。 |
| 宝石铭刻 | 原版和复刻各按内容包结算，公开活动分区保存续局状态，`dnExt` 保留抽样与过程数据，分片同时提交进度与奖励。见[宝石铭刻规则](../crates/dtnext-rules/src/act35side.rs)。 |
| 雪山降临1101 | 2025 首开 `act46side`、2026 复刻 `act46sre` 和常驻曲谱共享 OS 关卡、首通记录和积雪清理系统装备。限时战斗按开战时刻选择对应关卡与代币，神谕谜题、观测站后勤处和重建进度分别按期次保存。重建续局状态写入 `activity.TYPE_ACT46SIDE`，随机状态和资源统计保存在 `dnExt`。分片将进度、消耗和实际奖励一并写入 WAL。情报凭证区按配置增加复刻补货，沿用已购记录。关卡和场地依据 PC 2.7.91 内容包与国服两期机制。重建任务抽样、二星代币数量、复刻货号、首件装备自动编入和应急救援包等权是服务端取值。见[活动规则](../crates/dtnext-rules/src/act46side.rs)、[首开公告](https://ak.hypergryph.com/news/2830)、[复刻公告](https://ak.hypergryph.com/news/2808)、[PRTS 首开](https://prts.wiki/w/雪山降临1101)和[PRTS 复刻 r451253](https://prts.wiki/index.php?title=雪山降临1101_2026&oldid=451253)。 |
| 墟 | 2025 首开 `act44side`、2026 复刻 `act44sre` 和常驻别传共用关卡进度与首通标记，关卡按开战时刻选择各期窗口和掉落表。两期御机便览、相谈室和市场各自结算。相谈室状态保存在 `activity.TYPE_ACT44SIDE.*.game`，随机进度保存在 `dnExt`，分片将关卡、道具、任务和奖励的变更分区一并写入 WAL。相谈室数值取内容表与御影手记，特殊客人出现率、快讯抽样权重和选择结束页的主动结单使用服务端规则。市场优先使用外置目录，内置首开货单的商品编号按同类活动与公开顺序推定。常驻开放时间取 `retro_table`，记录修复随内容包配置开放。见[活动规则](../crates/dtnext-rules/src/act44side.rs)、[首开公告](https://ak.hypergryph.com/news/6277.html)、[复刻公告](https://ak.hypergryph.com/news/7369)、[PRTS 首开](https://prts.wiki/w/墟)、[PRTS 复刻](https://prts.wiki/w/墟2026)和[御影手记 r402566](https://prts.wiki/w/墟/PRTS御影手记?oldid=402566)。 |
| 崔林特尔梅之金 | 首开 `act29side`、复刻 `act29sre` 和常驻别传共享关卡与首通进度，两个活动期分别保存集谱、查访、任务和商店。战斗按开战期次结算活动掉落、信赖和战报条件，分片将实际奖励和进度一并写入 WAL。常驻关卡和记录修复读取回溯表。见[循心觅迹](../crates/dtnext-rules/src/act29side.rs)、[任务](../crates/dtnext-rules/src/mission/act29side.rs)和[首开商店](../crates/dtnext-rules/src/template_shop/act29side.rs)。 |
| 泰拉饭 | `activity.TYPE_ACT36SIDE` 保存涂写本、今日食谱与信赖名单。作战和领奖遵守内容包各自的开放期，森西迷宫食堂读取 23 条活动任务，罗德岛健康市集使用模板商店。涂写本按战报记录遭遇的敌人和 `act36side_gain` 食材，满 27 条后可领取 1 枚至纯源石。分片将战斗结算、领奖及进度的变更分区写入 WAL。首通与三星的食谱数量取自 2024 年国服资料。三星常规材料按国服统计的单项产率抽取，历史家具掉落存有总量统计，具体奖池待证实。战败时保留已报告的发现，演习不计入涂写本，两种情形暂无官服样本。见[规则](../crates/dtnext-rules/src/act36side.rs)、[官方公告](https://ak.hypergryph.com/news/0732.html)、[PRTS 活动 r439070](https://prts.wiki/w/泰拉饭?oldid=439070)、[涂写本 r439069](https://prts.wiki/w/泰拉饭/小刻的吃吃涂写本?oldid=439069)和[国服掉落样本](https://penguin-stats.io/en/result/cn/stage/act36side_zone1/act36side_01)。 |
| 无忧梦呓 | 2025 年首开 `act45side` 按内容表开放两批关卡。演出大厅从 `activity.TYPE_ACT45SIDE` 读取人偶、来信与信赖名单。通关 SS-1 解锁大厅，每次确认领取全部已送达且未领取的来信。关卡、任务与信件共用梦境拼图余额，活动状态与实际战斗掉落随分片提交记录恢复。任务和商店开放至兑换期结束，之后按内容表开放情报处理室。卡尔顿美术馆按当期货单恢复，18 个商品编号有历史存档佐证，分组与信物阶梯键按同类商店约定。二星常规拼图采用理智折半向下取整。见[活动规则](../crates/dtnext-rules/src/act45side.rs)、[官方公告](https://ak.hypergryph.com/news/1488)及 [PRTS 首开 r438905](https://prts.wiki/w/无忧梦呓?oldid=438905)。 |
| 叙拉古人 | 2022 首开 `act21side`、2023 复刻 `act21sre` 和常驻别传共享关卡、人物事项和艺术评论进度。两期宴会菜单和食品安全部独立结算，`activity.TYPE_ACT21SIDE` 反映各期开放标记、通行证余额与信赖名单。别传限定奖励走记录修复。护卫战斗的任务凭证留在 `dnExt`，结算推进 `siracusaMap`，分片将凭证、进度和奖励以变更分区记录到 WAL。见[地图与人物规则](../crates/dtnext-rules/src/act21side.rs)、[护卫战斗](../crates/dtnext-rules/src/act21side/battle.rs)、[PRTS 首开 r430601](https://prts.wiki/w/叙拉古人?oldid=430601)和[复刻 r430607](https://prts.wiki/w/叙拉古人2023?oldid=430607)。 |
| 孤星 | 2023 首开 `act25side`、2024 复刻 `act25sre` 和常驻插曲共享关卡进度。两期专项调查、指令目录和代币分别结算，限时秘密区块消耗两枚对应作战许可，常驻在 CW-10 后开放。客户端从 `activity.TYPE_ACT25SIDE` 读取区域进度、转化时间线和指令，`dnExt` 记录游戏日与开战时已接委托。分片将进度和发奖后的分区同时写入 WAL。转化周期取两期内容表，变速时按完成比例延续。历史货单按公开价格、库存和存档编号恢复，缺少样本的商品编号按顺序补齐。技术调查补给默认池使用企鹅物流国服实测权重，二星芯片按理智的一半向下取整。见[规则](../crates/dtnext-rules/src/act25side.rs)、[首开内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/329840ccabb2d51c5369bd0a68c5293ba2d72a24/zh_CN/gamedata/excel)、[复刻内容表](https://github.com/Kengxxiao/ArknightsGameData/tree/88602c1932bda77950b6f7a0e2df81f5c57119de/zh_CN/gamedata/excel)、[PRTS 首开](https://prts.wiki/w/孤星)、[PRTS 复刻](https://prts.wiki/w/孤星2024)及[企鹅物流样本](https://penguin-stats.io/PenguinStats/api/v2/result/matrix?server=CN&show_closed_zones=true&stageFilter=randomMaterial_rhine2)。 |
| 火蓝之心 | 首开 `act3d0` 与复刻 `act11d7` 共用关卡进度，在 `activity.TYPE_ACT3D0` 各自保存阵营、门票、扭蛋币、黑曜石里程碑和扭蛋库存。战斗 WAL 固定开战版本与门票费用，结算记录实际掉落、返票和信赖加成。常驻别传按 `retro_table` 结算。见[活动规则](../crates/dtnext-rules/src/act3d0.rs)与[战斗规则](../crates/dtnext-rules/src/act3d0/battle.rs)。 |
| 理想城：长夏狂欢季 | 首开 `act20side` 和复刻 `act20sre` 分期开放，继承普通关卡、首通状态和车库装备，各自保存圆形广场、复印本与赛道成绩。常驻别传通过回溯区块进入，工坊按装备回收阈值补齐未持有部件。赛道凭证、车友会候选与代理装配快照保存在 `dnExt`。分片提交奖品和活动状态，跨玩家评选复用持久化社交投递。赛道统计、评级阈值以及后两轮评选和补充包的掉率采用服务端规则。见[活动规则](../crates/dtnext-rules/src/act20side.rs)、[首开 r431266](https://prts.wiki/index.php?title=理想城长夏狂欢季&oldid=431266)及[复刻 r431269](https://prts.wiki/index.php?title=理想城长夏狂欢季2023&oldid=431269)。 |
| 视相博物馆 | 校验开战凭证和战报，按历史最佳分跨过的评级发放卡券，按珐琅层级推进殿堂勋章。`activity.ARCADE` 保存项目、珐琅和兑换台进度，`dnExt.arcade` 保存待结算凭证与最近回执。见[规则](../crates/dtnext-rules/src/arcade.rs)与 [PRTS 演化](https://prts.wiki/w/视相博物馆：演化)。 |
| 矢量突破 | 按 2.7.71、2.7.91 客户端契约接入 V2。赛季战斗期、领奖期、关卡前置、驻防分组与里程碑取自内容表。`activity.VEC_BREAK_V2` 保存驻防、装配和已领奖励，`dungeon.stages` 保存通关档位，`dnExt.vecBreak` 保存开战凭证、待替换编队和成果快照。分片在战报通过规则层校验后一次提交变更分区，持久化积分、勋章、发奖与凭证。拟生态 VEC-01 官服录像显示首通 100 分、复通 25 分。驻防点编号与人数上限以当前内容包为准。见[活动规则](../crates/dtnext-rules/src/vec_break.rs)、[官方拟生态公告](https://ak.hypergryph.com/news/1455)、[PRTS 玩法说明](https://prts.wiki/w/矢量突破)及[首通录像](https://www.bilibili.com/video/BV1qjap6kE1E/?p=1&t=101)。 |
| 时间啊，向前！ | `act55side` 按关卡表分三段开放。战时新闻委员会保留五份报纸各自的最高销量与版面，合计销量决定自爆榴弹的费用减免档位。关卡及任务发放的失效的记录与商店共用余额。任务和商店开放至兑换期结束，战斗按开战时刻结算，分片保存实际奖励和进度。见[活动规则](../crates/dtnext-rules/src/act55side.rs)、[官方公告](https://ak.hypergryph.com/news/0787.html)与 [PRTS r450528](https://prts.wiki/index.php?title=时间啊，向前！&oldid=450528)。 |
| 月行水上 | 两段关卡按内容包窗口开放。今日答案！按活动日、通关和前序牌阵解锁，固定阵与家具单次领奖，日常占卜无限次且无奖励。旅行计划使用关卡星级与有效通关次数，旧磁带余额与校园商店同步。分片将实际牌阵、奖励、任务和勋章随玩家分区提交。见[活动规则](../crates/dtnext-rules/src/act54side.rs)。 |
| 祈愿与矿区 | `PRAY_ONLY` 按内容包签位数选签，每日取最高档发奖，低于 400 合成玉时仅次日加一签。兔子谷 `GRID_GACHA` 每日开采一次，未中追加矿脉，最后一日保底。`GRID_GACHA_V2` 从三处矿脉开始，未中追加两处，命中移除一处并保留最后一处，第 5、10、14 日分别结算阶段保底。三类活动均按北京时间 04:00 换日，随活动状态和余额一次写入 WAL。同日重试补发奖励回执、当前状态与余额。见[祈愿规则](../crates/dtnext-rules/src/activity_checkin/login_variants.rs)和[矿区规则](../crates/dtnext-rules/src/activity_checkin/grid_gacha.rs)。 |
| 慈悲灯塔五周年活动 | `YEAR_5_GENERAL.act1mainss` 复用 EP14 关卡进度。活动期以 1-10 为章节入口，常驻期以 13-22 为入口。限时关卡掉落由 `TimelyTable` 覆盖，急性感染抑制剂与战略仓库余额同步。战备物资积累实扣理智，按内容包十档循环领取，活动结束后保留一周领奖期。符合条件的战斗、领奖和兑换分别按此次提交的分区恢复。见[活动规则](../crates/dtnext-rules/src/activity_checkin/year5.rs)。 |
| 直到大地变成一颗酸橙 | `act53side` 实现 2026 年国服首开。活动关卡按内容包分三段开放，TO-3、TO-5、TO-ST-3 分别开放旅行小记及后续章节，TO-MO-1 保存单场最高击败数。愿望清单按内容包结算 39 项任务，关卡与任务获得的「沿途的点滴」共用旅行者的背包余额。旅行小记在 `arkodc` 保存剧情变量、位置和奖励领取状态，剧情战评级保存在 `dungeon`，待结算凭证留在 `dnExt`。重置保留已领取奖励。分片将战斗实得奖励、进度和蚀刻章作为一次事务写入 WAL。见[活动与旅行小记规则](../crates/dtnext-rules/src/arkodc.rs)和[愿望清单](../crates/dtnext-rules/src/mission/act53side.rs)。 |
| 四月辑录 | 国服 `APRIL_FOOL` 覆盖 `act3fun` 至 `act7fun`。大厅按内容包显示当期主入口，往期玩法在后续已配置的愚人节窗口复刻，2021 说唱关沿用普通关卡接口。狂弹要塞随战斗结算首通和个人成绩，客户端合并静态榜。主播 U 以战报取得的素材推进直播结局、相机等级和任务，重试返回上次结局。泰拉投资大师课完成教学后开放挑战，达到内容包资金门槛发放奖励。ARKnoNIGHTS 分别记录通关、最快用时和 22 项评价星，AK-4 与 AK-7 通关后开放隐藏关。黑色博士坠落按通关逐关开放，首通奖励取 `StageRewardList`。战斗和直播凭证留在 `dnExt`，进度、实得道具及领取标记由分片一次写入 WAL。见[活动规则](../crates/dtnext-rules/src/april_fool.rs)。 |
| 断罪者的挑战状 | 国服 `AVG_ONLY` 的 `act8d2` 在 2020 年首开期间由登录和状态同步下发 `activity.AVG_ONLY.act8d2.isOpen`，供大厅触发首读。内容包 `story_table` 确定剧情与条件，客户端通过 `/story/finishStory` 提交，分片写入 WAL，`status.flags` 保留首读记录。活动结束移除入口。2021 年复刻同步说唱之夜入口，2022 年起复用四月辑录窗口。剧情表没有游戏内完读奖励，原版断罪者由网页兑换。规则使用国服 2.7.91 内容包及 2.7.71 客户端契约。见[活动规则](../crates/dtnext-rules/src/activity_checkin/avg_only.rs)、[官方活动页](https://ak.hypergryph.com/whysomysterious)和[PRTS 四月辑录](https://prts.wiki/w/四月辑录#2020)。 |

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

`activity.ACT_FOOTBALL` 保存最高净胜球对应的比分、奖杯积分和领取记录，关卡状态位于 `dungeon.stages`。开战凭证与最近结算回执保存于 `dnExt.football`。结算核对解密战报中的战斗编号，取消或中断的比赛不计分，正式比赛用双方比分判胜，教学关采用战报评级。分片通过检查式 WAL 一并提交进度、实际发奖和勋章。PC 安装版将常规进球与点球分别写入 `extraBattleInfo`。本服按 PRTS 的净胜球口径将两者相加，用于结算显示和锦标攻势奖章，官服响应的比分字段缺少抓包样本。[活动规则](../crates/dtnext-rules/src/football.rs) · [国服活动公告](https://ak.hypergryph.com/news/0701) · [第二段开放公告](https://ak.hypergryph.com/news/7364) · [PRTS r434049](https://prts.wiki/w/阵地足球锦标?oldid=434049)

#### 次生预案

国服 2025 年 `HALFIDLE_VERIFY1` 使用 `act1vhalfidle`。PC 2.7.91 内容包提供 15 个前哨支点、9 个任命池、33 个营建策略节点、106 条加急指标和 60 档建设促进计划奖励。主线 1-10、关卡前置和日期共同控制开放。作战结算按单关上限发放资源并记录击败领袖的进度。普通支点首建立即启用产线，复战可选择替换。险地只发作战资源。生产每 15 分钟交付，最多积存 48 小时，关卡关闭后仍可在兑换期最后收仓。

`activity.HALFIDLE_VERIFY1` 投影战备、产线、科技和奖励。战斗凭证、结算回执、计时余量、累计任务与任命保底留在 `dnExt.halfidle`。分片在写入检查式 WAL 后发布变更，重复提交相同战报复用回执。任命基础星级权重沿用标准寻访，活动保底按国服说明实现。营建策略即时奖励取当期内容描述与公开节点表。 [规则](../crates/dtnext-rules/src/halfidle.rs) · [国服首开公告](https://ak.hypergryph.com/news/0716.html) · [PRTS 次生预案帮助 r370059](https://prts.wiki/w/次生预案/帮助?oldid=370059) · [PRTS 营建策略 r431159](https://prts.wiki/w/次生预案?oldid=431159#营建策略)

### 模组任务

任务将开战编队、职业形态和胜利战报与 `uniequip_table.MissionList` 匹配。进度归属自有干员，编成限制纳入助战。所需战报统计缺失时保留原值。结算上限取任务目标，进度写入 `equipment.missions` 与 WAL，首次达标发送 `equipmentMission`。见[规则](../crates/dtnext-rules/src/equipment_mission.rs)与[机制索引](kb/index.md#progression)。
