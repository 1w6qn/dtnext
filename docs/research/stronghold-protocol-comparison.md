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
| 客户端与线协议 | Node 和浏览器通过 JSON WebSocket 交换房间、公开／私有视图及战斗消息。房间级内容身份（`cs`）绑定战斗 spec，浏览器可运行同一 JS 战斗逻辑，服务端也有自己的模拟、结果归并和对局状态机。 [master 协议](https://github.com/sganggs/Stronghold-Protocol/blob/55f528e9fc4872388360ee85e13eca8594856204/docs/design/network.md) · [dev 协议](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/docs/design/network.md) | 原生客户端走 `/autoChessPerm/*` HTTP 与独立二进制 TCP 场景/队伍协议，原生战斗执行和战报由实际客户端契约决定。服务端管阶段、棋盘、资金、联防与结果验证及推进；不能互换协议、JS 战报或浏览器序列号。[HTTP](../../crates/dtnext-net/src/autochess_routes.rs) · [TCP 编解码](../../crates/dtnext-net/src/autochess/codec.rs) |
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

## 下一轮复核顺序

1. **先测可区分的经营行为**：三种指挥刷新各测一次，记录驻守队列、刷新序号、特殊行标志及下回合首刷；对照原生 2.7.92、严格锁定序列。
2. **再测规程层数与战后继承**：无层数与可叠层同时激活，分别跑普通、联防、最终攻势和隐秘回合；检查选层目标、永久/临时层、结算回执和重连，再用旧盟约同样用例确认不可跨期套规则。
3. **最后测同盟终极投影与结算**：R10–R14 锁定地图、难度及领袖，逐轮比对波次与攻速；分开验证隐藏触发条件、认证和奖杯。网页复刻可以做差分参考，实际原生战报仍是修正依据。

上游代码为 GPL-3.0-or-later，游戏素材不在该代码许可内。这里只记录观察和验证建议，不搬实现、素材或整套数据。上游 [NOTICE](https://github.com/sganggs/Stronghold-Protocol/blob/4c623070f76b0c892d612e19263a0b30e01ff03d/NOTICE.md)。
