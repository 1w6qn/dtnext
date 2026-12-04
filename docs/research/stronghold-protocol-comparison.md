# Stronghold-Protocol / DoctorateNext 对照

静态调研，2026-11-29。上游是独立的浏览器同人复刻，不是官方服务端；比较主要以规程 `act3autochess / V3_1` 为交集，单列旧「盟约」差异。Next 基线为本机 `4920de57` 的卫戍协议代码；本轮未改玩法，也未运行上游程序或用真实客户端回归。

| 基准 | 固定版本 | 结论 |
| --- | --- | --- |
| Stronghold-Protocol `master` | [55f528e9](https://github.com/sganggs/Stronghold-Protocol/commit/55f528e9fc4872388360ee85e13eca8594856204)，2026-11-15 | v0.4.0 发布线之后的 Windows CI 修正，不是仅支持旧盟约的分支。 |
| Stronghold-Protocol `dev` | [4c623070](https://github.com/sganggs/Stronghold-Protocol/commit/4c623070f76b0c892d612e19263a0b30e01ff03d)，2026-11-28 | [相对 master](https://github.com/sganggs/Stronghold-Protocol/compare/55f528e9fc4872388360ee85e13eca8594856204...4c623070f76b0c892d612e19263a0b30e01ff03d) 超前 378、落后 0。两个完整树按文件路径与 blob SHA 对比：新增 177、内容变化 501、删除 0。GitHub compare 只返回 300 文件记录，不用于全量计数。 |
| DoctorateNext | `4920de57` | 接原生客户端。当前实现范围及官服证据见 [卫戍协议专题](stronghold-spec.md)；训练工具的 JS 实验不是生产战斗服务。 |

## 架构和版本边界

| 主题 | Stronghold-Protocol 两分支 | DoctorateNext |
| --- | --- | --- |
| 客户端与线协议 | Node 和浏览器通过 JSON WebSocket 交换房间、公开／私有视图及战斗消息。房间级内容身份（`cs`）绑定战斗 spec，浏览器可运行同一 JS 战斗逻辑，服务端也有自己的模拟、结果归并和对局状态机。 [master 协议](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/docs/design/network.md) · [dev 协议](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/design/network.md) | 原生客户端走 `/autoChessPerm/*` HTTP 与独立二进制 TCP 场景/队伍协议，原生战斗执行和战报由实际客户端契约决定。服务端管阶段、棋盘、资金、联防与结果验证及推进；不能互换协议、JS 战报或浏览器序列号。[HTTP](../../crates/dtnext-net/src/server/multiplayer/autochess.rs) · [TCP 编解码](../../crates/dtnext-net/src/autochess/codec.rs) |
| 历史时期 | 两分支同一注册表：两期「盟约」各分上下半，另有 `act3autochess@V3_1`；大厅预选规程，不带版本的旧数据仍以 `act2autochess` 为默认。 [master 注册表](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/shared/versions.js) · [dev 注册表](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/shared/versions.js) | 生产以对应客户端活动/内容包为准：规程 `autochessPerm`；旧盟约有旧接线；2024 首期 `act1vautochess` 属 `AUTOCHESS_VERIFY1`，不是上游 `act1autochess`。不要把上游五个选择项映射成 Next 的五个已验收活动。 |
| 数据源 | 由固定官方表快照和上游 `docs/research` 合成 JS JSON；同一运行时可按房间切数据。dev 增加跨期名片目录与部分规程社区译文。 [master 构建说明](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/docs/DATA.md) · [dev 构建说明](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/DATA.md) | 验证过的官方 FBO/schema、索引和少量固定历史快照；玩家实际拥有、培养与真实好友助战生成入局数据。浏览器的跨期名片和社区翻译不是原生棋池来源。 |
| 房间与重连 | 普通掉线保留约 10 分钟；正在进行的单人局可按规则保留 24 小时。大厅、房间、对局在内存，服务重启不续局。dev 扩充浏览器自己的观战席（默认 2，可配到 8）和异常断开的请求处理。 [dev 协议](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/design/network.md) | 个人局、联合席位/匹配索引和局内历史分别进入玩家分片和房间库；终局收据由分片原子入账再确认，可跨进程恢复。原生观战是已有场景视角切换/阵亡后跟随，不等同为浏览器普通大厅观战新增座位。 |
| 结算边界 | 对局阶段、生命损耗、过关结果和本局叠层由 Match/模拟层处理；不提供 Next 原生账号的赛季兑换、奖励、勋章、任务、WAL 和跨分片提交接口。 [master 结算](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/server/match/match/settle.js) · [dev 结算](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/settle.js) | 原生回合事实和局外运营结算分开。认证按回合分数加普通领袖分，再乘固定倍率取整并裁到赛季上限；奖杯、完成次数和原生收据独立。当前取整和部分公式是本服实现，仍待官服对照。[结算](../../crates/dtnext-rules/src/multiplayer/autochess/settlement.rs) |

## master → dev 的实质变化及 Next 差异

| 范围 | 上游 master → dev | Next 排查结论 |
| --- | --- | --- |
| 驻守特殊刷新与指挥刷新 | dev 给雅拉、杜遥夜、渡桥相关指挥刷新走 `skipBondRefresh`：不消耗驻守队列，也不标特殊行；普通手动刷新和回合开始仍走原路径。佩佩充能另算。这里上游源码明确写了该行为是推定，不是直接官服证据。[master 商店](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/server/match/player/economy.js) · [dev 商店](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/player/economy.js#L95-L134) | 指挥刷新传 `manual=false`，同样不消费队列；但 Next 的 `restock` 仅在 `manual=true` 时读取驻守队列。因此差异在**跨回合是否消费**，不是“需要移植指挥刷新修复”。建议抓“驻守充能→指挥刷新→直接开下一回合”验证，再裁决。 |
| `noStack` 与联防排序 | dev 在规程从写入、回填、最高层选择、总层数和联防排序排除无层数盟约；激活数量仍计入。旧盟约四期沿用内部隐藏层数，来源弱于规程录像。 [录像与适用范围](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/research/no-hidden-bond-layers-20261125.md) | 检查到 Next 的 `effects.rs`、`economy.rs`、`garrison.rs` 已对 `bondInfoDict.noStack` 跳过部分准备、结算与选取路径，不是全缺。Next 这些函数未按版本家族分支；是否真的影响旧盟约要先核对各历史包的标志，再做双版本同用例。 |
| 普通/最终/隐秘回合叠层 | master 0.4.0 的最终攻势、隐秘核心限制战中叠层。dev 在规程允许战斗中计入及随层数变化，普通和 Boss 结算共用永久增量提交函数；到 999 不再派发增层，盟约各期仍按旧规则。[dev 变更日志](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/CHANGELOG.md) · [提交函数](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/common.js#L44-L63) | Next 也有 999 层上限和战报层数回填；尚未证明分普通／最终／隐秘的实时效果、进入下一休整后的永久值及临时层转换逐项一致。不能把上游 JS 显示值当原生回执。 |
| 同盟终极敌人强化 | dev 记录两局国服录像后重校逐轮生命、攻击、移速及累计攻速，例如规程 R14 生命由旧 7.85× 改为 12.28×，R11 开始攻速 +25、R13 开始 +30；领袖技能型出手也应用攻速。 [dev 记录](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/CHANGELOG.md#L45) | Next 同版本内容表、敌波和原生战斗输入是权威接口。应把相同难度 R10–R14 的实际投影与原生测得结果对照；未证明 Next 当前值等于 master 或 dev，也不能直接复制该倍率到其他版本/难度。 |
| 临时层、装备、技能与波次 | dev 还修正乌萨斯叠层在联防继承/休整转换、伊比利亚 3/6 人效果门槛、奥术削抗取场上最大值、深巡和乌尔比安部署一刻取快照等；这是多个独立触发顺序变化，不是统一数值调参。[dev 变更日志](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/CHANGELOG.md#L60-L108) | 区分原生客户端计算的战斗内机制和服务端持久化/结算。优先补能观察服务端结果的用例：临时层继承与转换、部署序、最终回执。上游只有呈现层变化的内容不应迁入服务器。 |
| 队友速查与观战数据范围 | dev 新增 `g.peek / m.peek`：只在当前相位订阅、只给原席位、只推队友 ID/精英状态；战斗旁观视图不含他人资金。[dev 速查](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/peek.js) · [旁观 spec](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/clientCombat.js#L95-L109) | Next 原生客户端视图用二进制协议按席投影，不新增浏览器专有消息。可借鉴订阅范围及最小字段，先确认原生客户端是否已声明对应命令与字段。 |
| 呈现与提取 | dev 增加画布商店、队友名片、炮台/弹道/落点、分段场景、主题文档与时装提取等；多数是让浏览器渲染接近原版。 [dev 变更日志](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/CHANGELOG.md) | 原生客户端已有自己的模型、UI 和热更。只有经核对的原生字段、资源定位和战斗规则才有迁移价值；不复用上游的画布、主题素材或端点。 |

## 深入复核：可区分的输入与输出

以下是源码、绑定版本的生成数据和边界演算，不是本轮官服实测。Next 路径均以本文基线为准；建议用干净的新局、同一序列/难度、无策略加成或固定加成的样本重放。

### 1. 休整资金与驻守刷新

- **基础资金，序列 I**：Next `simulation::begin_round` 在策略/待结算资金前固定 `min(3+r, 12)`，与 master 一致。dev 的普通规程改为 `min(3+r, 11)`、极速 `mode_single_funny` 改为 `min(5+r, 11)`，旧盟约配置不变。无其它加成的极速 R1／R6／R9，Next 与 master 是 **4／9／12**，dev 是 **6／11／11**，九轮累计 72 对 84。普通规程从 R9 起 Next 每轮多 1；R1–R14 合计多 6。dev 上游测试指向其国服录像记录，仍应以同版原生休整资金确认。[Next 开场](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs#L733) · [master 配置](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/data/versions/act3autochess-v3_1/config.json) · [dev 回归](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/test/match/economy.test.js#L39-L53)
- **刷新队列**：Next 的 `Economy::restock` 把驻守队列消耗绑在 `manual`；`begin_round` 和 `refresh_for_skill` 都传 false。master 的 `PlayerEconomy::rollShop` 原本无跳过选项；dev 为指挥刷新加上 `skipBondRefresh`，继续允许手动和回合开场消费。当冻结格已经满足驻守保底、仅剩部分空格或候选为空时，不能只看余额，应同时记录充能、有效刷出格子、刷新序号和特殊状态，区分消耗和展示。[Next 商店](../../crates/dtnext-rules/src/multiplayer/autochess/economy.rs#L716) · [dev 商店](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/player/economy.js#L95-L134)

### 2. `noStack`、联防与领袖叠层

- **已核实的规程标志**：本机固定原始活动表快照中，V3_1 赛季层 `bondInfoDict` 的 `noStack=true` 是 `emptyShip`、`maniShip`、`soloShip`、`suntShip`。Next 拒绝对它们写新战中层，部分准备增层也跳过；但 `refresh_bonds` 直接保留已有永久/临时余额，`active_bond_layers` 只看是否激活后求和，不再检查标志。dev 则还会净化旧余额、读取按零、保留激活身份。复核用例：人为保留旧的无层数余额 5、激活一个正常盟约 3 层，检查重算、最高层目标和总层数。不能据此断言历史盟约一定受影响：还须按期核对实际包字段和行为。[Next 重算](../../crates/dtnext-rules/src/multiplayer/autochess/economy.rs#L599) · [Next 汇总](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs#L365) · [dev 录像及清理路径](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/research/no-hidden-bond-layers-20261125.md)
- **联防候选与迎敌侧是两步**：Next 候选按部署数、场上存活数、原席号选前两席，再按原生左右约定反转投影顺序；没有激活盟约或层数作为并列条件。master/dev 上游先按部署数、是否激活盟约、存活数、席号选人，然后在入选席中按部署数、是否激活、盟约层数、存活数、席号决定谁在迎敌侧；dev 对规程的排序排除无层数余额。可区分例：两名候选都部署 5，A 无激活且存活 5，B 已激活且存活 4；Next 优先 A，上游优先 B。再让两人都激活但层数相反，验证是否仅改变迎敌侧。Next 已带原生 HP/SP/再部署比例及实例号重编，不能说它没有联防状态继承。[Next 候选](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1010-L1078) · [Next 继承投影](../../crates/dtnext-net/src/autochess/projection.rs#L615-L642) · [dev 候选与承接](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/unite.js#L92-L154)
- **有普通回执不等于领袖也接收**：Next 的 TCP `addBondLayers` 已接入，普通局按来源干员实例、序号和汇报后值验证，完全相同的重试不重复入账；但个人和联合规则入口都要求 `boss.is_none()`，联合还要求 `RoomPhase::Battle` 且该席尚未提交普通报告。因此这条入口在最终攻势/隐秘核心被相位拦截，联防独立阶段也不能直接复用。master 0.4.0 的领袖战屏蔽战中增层；dev 在规程战斗和 Boss 终局保留永久增量，临时层另存并在休整转换，不让旧盟约套新规则。应先抓原生最终攻势／隐秘核心的客户端帧检查它走同一命令还是别的来源，避免只删相位守卫。[Next 个人](../../crates/dtnext-rules/src/multiplayer/autochess/simulation.rs#L1180) · [Next 联合](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1344) · [dev Boss 回执](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/bossRounds.js#L561-L621) · [dev 上限和相位用例](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/test/match/boss-layer-gains.test.js)
- **临时余额的观察时点**：Next 已有 `finish_battle → convert_temporary_bonds`，并在下一次 `Economy::begin_round` 清临时池。dev 普通/联防保留临时池用于 SETTLE 显示和接战，在下一休整的 `onPrepStart` 解析再清除。测试应分别看自己普通战结束、联防接战投影、结算画面、下一休整四个快照；即使最终余额一样，转换时点也可能影响领袖门槛、动画和叠层触发。[Next 转换](../../crates/dtnext-rules/src/multiplayer/autochess/effects.rs#L266) · [dev 休整](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/prep.js#L29-L49)

### 3. 终局边界、敌人倍率与结算

**隐藏门槛（默认）**：上游 master/dev 的 V3_1 默认配置相同，且确实使用严格大于：个人 ≥351 层、联合 ≥1201 层，两者剩余生命 ≥2，并要求原难度/隐藏回合有效。Next 规程默认个人与联合均 ≥1200 层、≥1 HP，可被运营配置覆盖；旧盟约另用该期阈值。例：单人 400 层、HP2 上游通过/Next 默认不通过；联合 1200 层、HP2 或 1201 层、HP1 则相反。还存在**冻结时点**差异：dev 在最终攻势开战前冻结 `hiddenLayerSum`，结束再判断；Next 则在领袖结束读层数，个人在战后转换之后读，联合在逐席转换之前读。建议用跨边界的末战叠层、只剩 1 HP、恰等阈值三组分别打点。不把上游阈值视为 V3_1 官服已证实。[Next 阈值](../../crates/dtnext-rules/src/multiplayer/autochess/hidden_boss.rs#L13-L57) · [Next 联合终局](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1540) · [dev 快照](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/match/prep.js#L205-L220) · [dev 判断](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/server/match/finalAssault.js#L142-L151)

**同盟终极对照卡**：以下为上游生成配置 `modes.mode_multi_abyss.enemyScale`，保留三位小数；攻速为 dev 该层显式累加值，空白的 master 字段不等于官方实战无任何攻速效果。dev 这些轮的移速仍为 1.30×。Next 需要在原生敌波/黑板和同对局实际战斗结果核同一单位，不应从这两份网页配置推定服务端缺失整张倍率表。[master 生成配置](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/data/versions/act3autochess-v3_1/config.json) · [dev 生成配置](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/data/versions/act3autochess-v3_1/config.json)

| 轮 | 生命 master → dev | 攻击 master → dev | dev 攻速 |
| --- | ---: | ---: | ---: |
| R10 | 5.467 → 6.308 | 1.685 → 1.772 | +15 |
| R11 | 6.560 → 7.569 | 1.870 → 1.949 | +25 |
| R12 | 8.528 → 9.840 | 1.870 → 1.949 | +25 |
| R13 | 8.502 → 10.234 | 2.076 → 1.949 | +30 |
| R14 | 7.848 → 12.281 | 2.305 → 2.144 | +30 |

**基础分与奖杯是两套账**：官方活动快照共享 `roundScoreDataList` R10/R12/R14 为 **170/230/300**，上游两分支序列 I 数据与之相同；Next 认证结算自身的 `round_score` 为 **100/140/200**，再加普通领袖击倒分 50、按倍率向下取整并受序列上限裁剪。这里是查到**不同数据源/计算**，不是已经证实官服认证应直接用共享回合分。奖杯两边多数分段一致；12–13 回合在 Next 固定 3，上游两分支的联合 `FUNNY` 只有 2，其他联合档 3。第一批官服结算样本应分开记录基础分呈现、认证到账与奖杯，含 R12 趣味难度及有/无领袖击倒、隐秘失败。[固定官方表快照](https://github.com/Kengxxiao/ArknightsGameData/blob/6f63c14e27b847ef74b53b00fe51fc322b3cd7ff/zh_CN/gamedata/excel/activity_table.json) · [Next 结算](../../crates/dtnext-rules/src/multiplayer/autochess/settlement.rs#L241-L270)

## 下一轮复核顺序

1. **先测可区分的经营行为**：抓极速 R1/R6/R9 与普通 R9 的无加成资金，再测三种指挥刷新和回合首刷的驻守队列、刷新序号、特殊行标志；对照原生 2.7.92、严格锁定序列。
2. **再测规程层数与战后继承**：无层数与可叠层同时激活，分别跑普通、联防、最终攻势和隐秘回合；检查选层目标、永久/临时层、结算回执和重连，再用旧盟约同样用例确认不可跨期套规则。
3. **最后测同盟终极投影与结算**：R10–R14 锁定地图、难度及领袖，逐轮比对波次与攻速；分开验证隐藏触发条件、认证和奖杯。网页复刻可以做差分参考，实际原生战报仍是修正依据。

## 本地原生参考：`2845086683/Stronghold-Protocol main`

用户指定的 `D:/develop/DoctorateTs/reference/Stronghold-Protocol/src/server` 是另一套实现：本地 `main` 为 `3a0907a6a77be06d3c2edc29ac7f50b436b7881c`，原生服代码首次导入于 `07b65a5`。它是面向国服 Windows 原生客户端的 Python 活动服务，配套插件以私有 HTTP 适配原生状态与回调，活动 ID 为 `act2autochess`（「盟约」下半）。**不是前文 `sganggs` 的 master/dev JS 浏览器服，也不是规程 V3_1 的官方实现。** 它的原生字段值得参考；私服自订策略、数值以及旧期玩法不能直接推广到规程。以下对照 Next `c4ed6811`，仅静态阅读。

| 优先级 | 本地原生参考 | Next 当前实际差异 |
| --- | --- | --- |
| 高：断线与 Unity 场景丢失 | `multiplayer_reconnect.py:48–87` 区分普通网络重连与带 `fromRejoin` 的原生结束握手；`multiplayer_reconstruction.py:14–68` 保存战前检查点，按私服规则处理未提交的场地：保留休整、回滚本轮未确认战斗收益、以等待视图推进，不声称重放原生战斗现场；已提交的场地不重复结算。 | [TCP](../../crates/dtnext-net/src/autochess/transport.rs#L705-L746) 个人结束帧未向规则层转交 `fromRejoin`，联防转交但 [规则层](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1419-L1443) 对重连帧只返回视图。Next 有 [阶段超时](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L609-L637)，不是完全没有恢复；差的是连接/Unity 重载分流和未提交场地的恢复语义。 |
| 高：联防击杀归属和赏金 | `multiplayer_help_rewards.py:15–77` 保留敌人来源席与最后一击席两套身份：漏怪扣来源席生命，已确认的本体击杀给击杀席赏金，召唤物不复用本体资格；普通道具赏金下轮发，策略金币在当前结算发，仅记一次。 | [Next 联防](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1081-L1105) 已有击杀者归属，用于称号统计；[击杀明细](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1872-L1933) 被汇总成按席计数，联防结束没有把合格击杀接到击杀席赏金发放。本地参考区分来源与收款人的做法可用作需求参照，具体赏金类型和时点需按赛季确认。 |
| 中：有限棋池 | `finite_pool.py:40–120` 按玩家当前持有量折算基础棋子库存（金色干员三份、升级道具两份），已展示商品不预占，普通购买再查库存；干员抽取按可用副本数加权，道具只受库存门槛。注释明确常量有上游参考及私服规则，不是官方概率证明。 | [Next 对局商店](../../crates/dtnext-rules/src/multiplayer/autochess/economy.rs#L702-L799) 从候选向量抽样，购买校验相位、格位、价格等，不按此参考的有限副本账本重查余量。不要把本地参考的库存数直接填进规程或混称为所有席位共用牌库。 |
| 中：道具触发跨席送棋 | `item_effects.py:307` 与 `multiplayer_item_gifts.py:22–123` 将成功装备产生的送棋意图绑定房间、对局、发送席、道具实例；按羁绊选收件人，下轮提交；收件方满手则延后，自选棋只在实际配置匹配的格子映射，避免换成不同干员。 | [Next 联合准备](../../crates/dtnext-rules/src/multiplayer/autochess/cooperative.rs#L1464-L1474) 把 `useEquip` 交给当前席自己的经济状态；这条路径没有房间送棋队列或跨席交付。如果要补，先核对哪期哪些实际道具产生意图，再验证重试、满手和席位退出。 |
| 设计边界：幂等与结算 | `storage.py:30–47` 对单人局按 `(run, request_id)` 保存请求指纹与原回执；`multiplayer_completion.py:29–80` 单独记多人终局指纹；`multiplayer_native_settlement.py:8–32` 绑定房间、对局序号、席位的 run，终局后只读投影，返回空玩家差量。 | Next 已有玩家分片持久化与房间终局收据，[分片消费终局](../../crates/dtnext-shard/src/autochess.rs#L406-L469) 还须承担玩家奖励写入。建议验证重试重放、乱序、跨局旧终局，而不是照搬私有 HTTP 的请求 ID、SQLite 方案或空 delta。 |

**先核两组原生用例**：①同一联合局分别短断网与杀掉 Unity 后重入，覆盖个人战/联防、未报/已报、重复重入，并记录重连前后相位、生命和收益；②A 放出的赏金本体由 B 在联防击杀，同场带同编号的召唤物与重复回执，分别核 A 的扣血、B 的金币及生效轮次。用旧盟约同版本比对；若要改规程，再单独取规程原生证据。本轮没有运行参考服、修改玩法或接入桥接协议。


### 晋升差异，仍待同版本客户端复核

检查本地 Next 的 `Economy::buy_character`，普通购买先判断是否能直接晋升，仅未晋升分支判断备战区容量；晋升位置沿用按部署及实例号排序的首枚被消耗棋子。晋升奖励共用 `special_goods`，从同一组格位写起，选择或结束休整清空。可分别用“备战区满且已持两枚”“低实例号棋子放在右列”“同一休整连续触发两次晋升”区分行为。网页服 dev 分别采用购买前容量检查、按格位排序（其精确排序为假设）和按次排队；其中满手拒购有[上游实机玩家记录](https://github.com/sganggs/Stronghold-Protocol/issues/82#issuecomment-5977883573)，但不是同一盟约客户端的验证，不据此更改旧版玩法。


上游代码为 GPL-3.0-or-later，游戏素材不在该代码许可内。这里只记录观察和验证建议，不搬实现、素材或整套数据。上游 [NOTICE](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/NOTICE.md)。
