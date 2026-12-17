# rlv2（集成战略）剩余未实现端点盘点：A 两条完整 spec + B 十一条形状/语义/切片

- 生成日期：2026-11-15
- 工作区：D:/develop/DoctorateNext（本清单为只读调查，未改任何产品代码）
- 调查对象：A 两条「有官方抓包但未实现」端点；B 十一条「有客户端 ServiceCode/客户端路由常量但无抓包」端点；C 已派发的 13 条只作边界说明，不重复盘点。
- 主要证据：客户端 2.7.71 反编译树 D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp、抓包 D:/develop/DoctorateTs/reference/tmp、内容包 D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json、参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike/、D:/develop/ref/。
- 证据等级：A＝抓包实测或客户端源码逐行可核对；B＝参考实现或既有文档结论，与抓包不冲突；C＝按客户端类/命名/枚举推断，未实测。每条都标了等级，不把推断写成事实。

## 0. 结论先行

1. **源流堆栈与生命游戏已实现**，当前行为与证据见 §1.1；此处其余条目保留为历史调研。
2. **A2 /rlv2/useTotem 是中等切片，不能只按「消耗两块板」实现**：请求固定是 2 个图腾实例（1 布局 + 1 本因），响应顶层 `nodeIndex` 是本次实际命中的节点；布局决定选点规则，本因决定挂什么效果；还要处理协语、世相板对、坍缩值、used/affix 消耗。可先做「校验 + 选点 + 挂效果 + 消耗 + 回 nodeIndex」，节点效果由客户端按 mark 表现，不需要在服务端跑战斗数值。
3. **B 十一条里，对 e2e 主线最有价值的是 `confirmZoneReward` 与 `specialZone/leave`**；但本仓 Rust 当前没有 `zoneReward` / 特殊区运行时状态（crates 下 grep 只命中契约生成物），完整语义要同时补状态生产者，不只是加 handler。若只为解除客户端卡 pending，可先做「清 pending + 回 WAIT_MOVE」的最小实现并在代码里标 TODO。
4. **低风险快赢**：`setPinned`（写 `rlv2.pinned`，校验主题存在）、`nodeMission/giveUp`（nodeMission.state=3，回 WAIT_MOVE）、`chooseInitialExploreTool`（消费 GAME_INIT_EXPLORE_TOOL pending，发一件调查装备）。
5. **当前 e2e 的 EXPEDITION 卡点仍应由 194 切片解除**（`/rlv2/expeditionChoice` + `/rlv2/game/confirmExpeditonReturn`）。本清单不建议重复做 EXPEDITION；194 之后下一批按 §3 的优先级取。
6. 基线差异：派发说明写「当前 17 条已实现」；本次读取主工作区 `contracts/endpoints.json` 时 /rlv2 已有 **19 条 state=implemented**（17 条 + 2.7.91 的 `/rlv2/buyGoods`、`/rlv2/leaveShop`，应是其它切片已加入）。A/B 的 13 条仍全部不在契约，计数不受影响。

## 1. 有客户端证据的端点

### 1.1 源流堆栈、生命游戏与更新期任务（当前实现）

规则以国服 2.7.91 内容包、2.7.71/2.7.91 客户端 DTO 及 [PRTS 黑流树海快照 r450683](https://prts.wiki/w/沉沦者的黑流树海) 为依据。快照与包更新进度不一致时，以实际加载的包为准。下文其余节仍为 2026-11-15 调查记录，不代表当前覆盖率。

| POST 路由 | 请求体 | 响应与记账 |
| --- | --- | --- |
| `/rlv2/battlePass/getReward` | `{theme,rewards:[bp_level_N,...]}` | `items + playerDataDelta`；批量只发达标、开放、未领的档位，`bp.reward[id]=1`，不扣累计样本。 |
| `/rlv2/battlePass/buyReward` | `{theme,reward:bp_level_N,cost}` | `items + playerDataDelta`；服务端按当前/目标等级重算价格，扣 `status.androidDiamond`，保留已有档内样本并发放此次跨过的未领奖励。 |
| `/rlv2/normal/unlockBuff` | `{theme,buff}` | `playerDataDelta`；RL03、RL06 局外可点亮，校验开放批次、前置与成长资源余额。 |
| `/rlv2/normal/refreshMission` | `{theme,index}` | `playerDataDelta`；RL06 初始化当前期，或按槽位刷新一条未完成的同级委托。 |

- `MilestoneUpdates` 的 `UpdateTime/MaxBpCount` 控制累计和领奖；领取内容读 `Milestones.ItemID/ItemType/ItemCount`，不读展示用的 `GrandPrizes`。当前包预载 2026-12-01 04:00（北京时间）的 Lv125／43,000，上线前仍按 Lv110／37,000。RL06 购买开放时间为 2027-03-01 04:00（北京时间，`Topics.FullStoredTime`）。
- 官服 `rlv2_battlePass_getReward_request267/response266` 确认请求为主题及档位列表，样本不扣除；另一份同路由响应确认一次可领多档。发奖走通用入账：干员带 `charGet`，家具收藏包展开，界面主题写 `homeTheme.themes[id].unlock`，时装、技巧集、模组箱按各自类型发放。购买按客户端确认页 `dstBpId` 与跨档预览实现，暂没有官服购买响应，未验证预先达标但未领的旧档是否会同时下发。
- 常规行动累计通过层数（含走出黑潭）、网格步数、胜场、非开局招募／进阶及得到的物品。失去物品不倒扣；初始库存和培育的襁褓生灵不计入物品分。结算先乘难度，再乘生命游戏的样本转换效率。算子使用转换前探索分，内容包比率为 200:1，不足部分留待下一局，已持有与当次所得合计不超过当前开放未点亮节点的总消耗。
- 生命游戏读取 `CommonDevelopment` 及 `Enrolls`，黑流树海普通节点按内容包 `NeedAllFrontNode=false` 接通；三个溯游节点任一前置接通、无需算子，分别仅在常规行动的 3／6／9 级以上生效。开局冻结解锁表，投影初始资源、种子、分队、战斗属性／部署、经验、地图和商店、休息回血／留存券、过层生命及通关投资到账。
- 更新期从 `Updates` 取月委托有效期，按 `MonthMission` 等级内权重抽 1A、1B、2C；月初覆盖，最多刷新 4 次。当前内容包中的任务模板均有对应的本局进度来源；“获得干员”累计招募（包括临时招募）与应急助力。常规行动先入账探索样本，未封顶时另结算 `outer.missionBp`。实践者按 `MonthSquad` 的开放时间和指定部署／技能触发跨局累计，首次达标按内容包发放报酬；常驻后不再发其中的样本。不把实践者对局算作常规行动；实践随行录和各期专属开局藏品不在这条报酬实现内。
- `bp`、`buff`、`mission`、`monthTeam` 保持客户端原生结构。开局成长快照、算子余数及本局计数位于隐藏分区。领奖／购买／刷新分别使用 WAL op 300／301／302；战报部署次数、技能触发及有效击杀的聚合值写入战斗 WAL，实时与重放共用规则。

### RL03 探索者的银凇止境

国服 PC 2.7.91 的客户端类型 `RL03` 对应 `rogue_3`。规则按探索阶段接入共用入口。文化比较的局外节点、结局和收藏记录进入 `outer`。开局冻结已选增益，地图真实节点、结局事件定位及交换中的原场景保存在 `dnExt`。每步使用业务时间和事件编号派生随机结果。密文宣告使用独立 WAL，其他操作沿原有分片写入和重放。

- 国服 690cf020 的[深入调查](https://m.prts.wiki/w/探索者的银凇止境/深入调查)单独生成主层。04、06 和 13 的指定路线采用单线，07 从层末倒排战斗与非战斗列并禁用同列连线，12 按楼层奇偶筛选随机节点。未公布的地图参数暂按 02 战斗权重翻倍、05 和 09 紧急权重三倍、08 跨层关卡概率 25%、10 每列最多两行且纵向连线概率 50% 估算。
- 调查 03 不生成自然商店，按开局后实际获得的源石锭推进任务，每场固定两个宝箱。水月、萨米和萨卡兹的常规宝箱按双精度读取各槽概率，三种箱型的相对权重暂共用 9∶3∶1。调查 05 使用坍缩表 rule_3，其他调查使用 rule_1，13 开局增加 12 坍缩值。06 的普通节点护卫战胜利按三倍熟练度结算。非终局首领奖励按 boss_extra_3_in_1 从未持有的调查工具中最多抽三件供选择。
- 挑战自然按当局难度结算层间与漏怪的坍缩增长。范式深化、净化消退、抗干扰指数、远见和密文修辞分别写入原生模块状态。密文宣告以布局、本因和当前地图校验目标，写回地图与已使用的密文板。涉及风雪与战斗的效果随开战符文发送。
- 失与得以库存实例和稀有度选择兑换分支。先行一步在换层生成归来回执，确认后发放抗干扰指数、进阶及额外报酬。深埋迷境映射内容包区域 ID，应用区域环境并沿入口返回原图。
- 深埋迷境的三项战斗环境随 `BATTLE.unKeepBuff` 下发，作用域限定于 `zone_s_` 区域。距离环境使我方攻击力降低 40%，距离至少两格时敌方承伤翻倍。国服 PC 2.7.91 的 `damage_scale[type]` 在半径检查失败时生效，检查比较包含等于半径的坐标，因而将半径设为 2 的前一个单精度值。技能环境通过 `AutoSkillTrigger` 接管手动技能，技力消耗为原来的 70%。敌方重装环境在既有移速 −50%、防御 +800 与法抗 +30 的基础上增加一级重量。符文依据 PC 2.7.91 战斗模板、集成战略内容表及客户端比较逻辑。 [PRTS 深埋迷境](https://prts.wiki/w/探索者的银凇止境#深埋迷境)
- 第三层胜利后继续探索。木裂前兆、悲观者囚笼和黄沙幻境分别提供结局关键品。第五层按花与维度流质进入后续区域，终局按实际完成的首领登记。文化比较的资源、树节点和拓展开启日期读取主题内容包。

地图布局与抽样权重中缺少实包的分支采用确定性近似。战斗符文和特殊事件客户端表现仍需按各分支实测。参见[主题规则](https://prts.wiki/w/探索者的银凇止境)、[事件一览](https://prts.wiki/w/探索者的银凇止境/事件一览)、[密文板研究](https://prts.wiki/w/探索者的银凇止境/密文板研究)及下文抓包证据。

### RL02 水月与深蓝之树

- 常规行动使用内容包的初始参数、难度档位和认知塑造。成长节点在局外解锁，开局保存当局生效的节点，结算记录分队、实达结局和深蓝记录仪。首领战按实际关卡结算。第三层首领完成后继续探索，绀碧摇篮在独立的第 7 区，击败首领后返回传送节点。
- 地区委托在地图节点按稀有度提供三档。战报、编队、移动、招募和资源变动推进已接取的委托。空闲时通过 `nodeMission/confirm` 开启独立领奖场景。`nodeMission/closeTip` 确认提示，`nodeMission/giveUp` 清除委托。三个端点共用 WAL 操作 368。状态与领奖场景参照国服 2.7.91 `moveTo` 462、`selectChoice` 464 及 552–562 的响应。
- 灯火结算使用战报剩余生命，消耗性护盾先抵扣。新区域按灯火检定应用启示和排异。漂流秘匣支持钥匙、骰子和砸碎，骰子结果进入战斗奖励组。交换按持有实例和内容包资格校验，紧急调遣的干员到下一层灯火检定结束后归队。
- 波涛迭起·18 下发国服 PC 2.7.91 原生符文 `rogue_2_enroll_3_difficulty_18`。精英和领袖各自登场计时 20 秒，期间物理和法术承伤减半、攻击力提高 30%。参数与客户端 `rogue_2_dangerous_buff` 及复用同一模板的内容包条目核对。
- 战术分队选定时，按对应职业、星级和账号已精二的干员生成当局直升名单，初始和后续招募共用。四星最多抽两名、五星最多抽三名并逐人判定，六星最多抽六名并统一判定。名单位于 `dnExt`，旧对局首次激活新券时生成，已激活券保留原候选。
- 生物制品陈设按内容包条目、拓展开放时间、结局和达成条件投影。常规行动结算累计实际事件、资源和战报计数，抽取、商店与交换共用资格。前瞻性投资按历史最高余额解锁抽取资格，专属事件、分队及难度藏品从各自入口取得。排异抑制券复用客户端定制券选角，历史战报中尚缺抑制券专用回包。
- 现买现印、部分战斗掉落、大群的呼唤、交换及派遣报酬使用确定性抽样，指路鳞在符合掷骰条件的刷新中按估计权重上架。平台客户端的完整对局待实测。[主题 r441598](https://prts.wiki/index.php?oldid=441598) · [生物制品陈设 r443414](https://prts.wiki/index.php?oldid=443414)

#### 刻时碑林

同一结局的三篇故事分别在首次达成、累计达成三次和满足专属战斗条件时登记。服务端按内容包的 `ArchiveComp.Endbook`、`ArchiveUnlockCond` 和实际击败的关卡判断，拓展二收录的第四结局遵循该拓展的开放条件。规则依据[深蓝记录仪 r441601](https://prts.wiki/index.php?oldid=441601)。

| 结局关卡 | 第三篇故事条件 | 战报依据 |
| --- | --- | --- |
| 认知即重担 | 未击破“偏执泡影”的近地悬浮 | `SIMPLE,enemy_2037_sygirl,fell` 为零 |
| “命运的宠儿” | 保留至少一块碎石 | 当局三块 `trap_027_stone` 的死亡次数少于三次 |
| 大群所向 | “伊莎玛拉，腐化之心”的斗争之面容没有导致干员退场 | `SIMPLE,enemy_2039_syskad,withdraw` 为零 |
| 人之光辉 | 无敌人进入保护目标 | `REACH_EXIT` 和 `DEADLIKE_REACH_EXIT` 均为零 |

国服 PC 2.7.91 的 `config/buff_template_holder.ab` 定义海沫和伊莎玛拉的 `SIMPLE` 计数，`battle/enm_pfb_19.ab` 将对应模板绑定到两名首领。`enemy_sygirl_fly` 仅在首领存活且处于非重生状态时记录悬浮击破，`enemy_syskad_log_extra` 由对应的国度效果在干员退场时记录。`BattleLogger` 将动态字符串作为键计入 `extraBattleInfo`，该集合存在时缺少计数键按零处理。缺失所需集合的战报无法验证对应条件。专属条件的判定结果随战斗 WAL 写入，并在结算时登记。现有国服抓包尚未覆盖这四场战斗对应的刻时碑林解锁响应。

#### 追忆映射与深入探索

以国服 2.7.91 内容包的 `MonthSquad`、`Challenges` 和 `Init` 为数值来源。官服 `createGame_response268`、`finishEvent_response270` 与 `gameSettle_response706` 覆盖深入探索条目 07 的开局确认、局内目标进度和重复结算。追忆映射的局外 `valid`、奖励标记及追忆层数可在同版本前的真实存档中核对。机制依据 [主题 r441598](https://prts.wiki/index.php?oldid=441598)、[追忆映射 r441604](https://prts.wiki/index.php?oldid=441604)和[深入探索 r441600](https://prts.wiki/index.php?oldid=441600)。

- 完成第一次常规探索后开放追忆映射。开局读取当期 `MonthSquad` 的映射对象与 `Init` 的初始资源及分队，按映射对象的职业安排从对应票池抽两张券，可重复。同一期只有首次到达目标层才发材料，更新期读取当期开放时间发放生机细胞，主题收录后所有期可选并保留领奖记录。抵达层数写入 `outer.collect.chat`，由内容包决定各篇追忆的开启层数。
- 首次完成常规行动结局后开放深入探索。各组按 `ChallengeGroup`、`SortId` 独立逐项解锁。当局依据 `CompletionClass` 与 `CompletionParams` 记录到达层数、招募、所得资源、花费、作战节点或终战携带职业，结算只发一次调查奖励。强制初始藏品通过 `finishEvent` 领取。倾听呼唤使用专属骰组，并按条目追加初始启示。抓取胜利的战斗券组按 50% 的本地估计补入指定职业候选。
- 两种模式均停用投资，不增加常规探索得分与认知塑造点数。深入探索复用现行开局、战斗与结算 WAL，终战职业由已提交的出战编队核验。追忆映射的结算形状依据客户端 DTO，尚无首领奖励回包可核对。
### RL06 开局（当前实现）

依据国服 2.7.91 内容包和客户端 DTO、2026-08-11 官服 `createGame` 与 `finishEvent` 样本、[PRTS 黑流树海 r450683](https://prts.wiki/index.php?oldid=450683)及[实践者列表](https://prts.wiki/w/沉沦者的黑流树海/实践者列表)。

- `createGame` 校验行动模式、开放期、保密等级和内容包规定的重开冷却。初始地图为空，`gridZone.stepRemain=0`。常规行动冻结分队、遗留礼物、行动奖励和招募组选项。只有上一局常规行动通过两层才有行动奖励，襁褓生灵可追加选项与次数。多选携带剩余次数，选过的选项立即移除。
- `finishEvent` 逐次确认队首的模式藏品、理想践行者或培育礼物，奖励入账后继续准备。普通招募组合固定三张职业券，「随心所欲」包含一张带五星临时招募的高级券及近战、远程职业券各一张。实践者按 `MonthSquad` 开放，携带当期固定干员及已核实的固定藏品，使用两张初始券。初始招募复用希望成本、职业和稀有度校验，并允许好友助战或放弃。
- 所有初始券处理完毕后，`finishEvent` 才从浅文明之地进入首层，首条 `trace` 与真实起点一致，并应用入层行动力、分队、培训及零件效果。准备阶段放弃会结束当前对局并恢复尚未消耗的上局遗留，无探索结算。正式入层后沿用已开始探索的放弃结算。
- 首次常规探索结算时下发实践者列表的解锁状态 `collect.modeGrade.MONTH_TEAM.0.state`。PC 2.7.91 的主题页用这一字段控制入口。登录同步和服务端开局按同一资格判断补齐已有进度。
- 实践者的队列时机沿用客户端 DTO 推定，系统助战的候选来源尚未核实。第六期在当前包预载，固定开局藏品暂无来源。

### RL06 结局路线与结算（当前实现）

规则依据国服 2.7.91 内容包和客户端 DTO，以及 PRTS [黑流树海 r451372](https://prts.wiki/index.php?oldid=451372)、[事件一览 r447127](https://prts.wiki/index.php?oldid=447127)、[黑流数据库 r451083](https://prts.wiki/index.php?oldid=451083)。

| 结局 | 路线与终战 |
|---|---|
| 强制重启 | 第Ⅴ层通过永无安宁或其追猎版；持怦然信标或祭日之契则继续探索，不结算本结局。 |
| 维度重构 | 常规行动完成强制重启后，Ⅱ–Ⅳ层从「线人与线索」取沙盘α，或Ⅰ–Ⅲ层从行商购沙盘β。任一沙盘生成Ⅴ层三个命运所指，双沙盘、付费或从「窥视箱中」暂退均可标记真点；暂退后可重访。进入混沌源阶理论，持祭日之契时另可选择失恒常量并续往第Ⅵ层。 |
| 纠缠，调和 | 首结局后，在Ⅱ–Ⅳ层从「先行一步」派干员探索树的源头；下一层带回怦然信标、不进阶。在Ⅲ–Ⅴ层可从泪之聚落、无效验尸和失与得获得仪式藏品；Ⅵ层调谐仪式逐项扣除藏品或源私钥，投影对应弱化效果。完成畸症才结算。 |
| 旧日重燃 | 拓展开放后完成一次常规结局，Ⅰ–Ⅱ层出口以 10 源石锭取得谒日之祈。Ⅲ层首领和追猎升级；Ⅲ–Ⅴ层追加只能乘加工品抵达的熄日余径。首度倒下后，下一次未标记不期而遇可在手术祭坛救回探险者。大红按钮开启灰坑，按内容包指定单位的战报离场事件授予祭日之契；持有后后续区域无余径、加工品用即损毁。第Ⅵ层进入盲目者所见，生命蓝图切换熄日强化版。 |

- 各路线共享地图、场景、战斗、换层和最终结算入口；真点、余径节点、仪式及探险者状态只存 `dnExt`。战斗 WAL 保存探险者倒下和灰坑离场的归并事实，实时与重放使用同一规则。
- 局内提示不作通关凭据。仅成功终战冻结实际结局；局外持久记录按模式和结局累加，不依赖最近百局历史。常规行动继续更新最高难度、分队勋章和机械师培训；结局 CG、三次见证条目及账号结局蚀刻章从通关事实投影。
- PC 2.7.91 的结局档案为未解锁条目读取 `progress[0]` 和 `progress[1]`。黑流数据库和水月刻时碑林的重复见证条目下发 `[已见证次数, 3]`，加载旧档时为已存在的单元素记录补齐目标次数。
- 余径几何采用路标档案馆构造；内容包无Ⅵ层 `_dlc1` 作战池，Ⅴ层余径用Ⅴ层 DLC 池。沙盘β货架与制图桌概率缺少实包，采用确定性抽样；分形索引前两篇的剧情触发条件未确认，未擅自发放。灰坑与弱化提示未进行真实客户端验证。

### RL06 收藏品（当前实现）

规则依据国服 2.7.91 内容包与客户端 DTO、[PRTS 拟造物质编目 r450947](https://prts.wiki/index.php?oldid=450947)及[黑流树海 r451372](https://prts.wiki/index.php?oldid=451372)。`pools.json` 是[路标档案馆拓展一期](https://www.lubiao.wiki/pools/rogue_6)的成员与观测频次投影，以 2026-10-25 的常见来源汇总为基线；不是官服概率表。结局与分队专属藏品仍从各自事件获得，不混入普通随机池。

- **图鉴与抽取资格**：内容包 `ArchiveComp.Relic` 是编目条目来源，拓展按 `EnrollTime` 开放；`UnlockCondDesc` 的可执行条件由规则层接入战斗、结局、分队、养成及投资事实。局外只持久化必要计数，常规行动开局冻结抽取资格，真实取得时登记已获得。多元奇物以基础品登记图鉴，以当局等价保密等级决定库存形态。
- **来源与消费**：战斗奖励按同组候选选择一次，开局、奇遇、得偿所愿和行商按各自来源抽取并排除本局仍持有的同名品。收藏品交换沿用 `sacrificeChoice`，验证投入实例与可交换性、先确定奖励再扣除，结果场景通过 `selectChoice` 入手；生命游戏允许额外一次。前瞻性投资解锁金酒之杯的抽取资格，不直接发货。
- **专属奇遇**：黑诞持有笼控器时可直接领取猎印，不消耗零件；作战路线由该事件的待战实例绑定奖励，不在同名追猎关误发。独活与和平守卫者分别发放同行者、厄运火杆。小八界可在Ⅰ–Ⅳ层触发地图外的安眠一隅，入手源私钥并获取资源，结束后换层并排入美丽新大地；呼吸的红苔已安排的希望的沃土优先。源私钥可在愈创之心或调谐仪式中消耗。流程见 [PRTS 事件一览 r447127](https://prts.wiki/index.php?oldid=447127)。
- **效果**：统一入手逻辑处理资源、零件、招募券和定向干员增益。地图、商店与战后规则处理叠层、一次性保命、追猎、标记奖励和指挥等级返利；常驻战斗规则由客户端按实际收藏品 ID、层数和干员 `charBuff` 执行。战报专用计数及剩余生命通过现有 battleFinish WAL 保存，实时与重放共用规则。生命扣除按开战生命加护盾与战报 leftHp 的净差，护盾先抵扣；口径以国服低主题的解密实包和 2.7.91 DTO 为证，尚未取得 RL06 实包。
- **边界**：普通战掉落率、部分货架与奖励候选权重是样本近似；安眠一隅的触发率暂定为千分之一，结果分支等权，均非官服实测。失与得结果幕编号、战斗属性投影及仇名录专用字段未做真实客户端对拍。

### RL06 保密等级与分队（当前实现）

- 难度 0 默认开放，常规行动通关后才解锁下一档。16 档和拓展分队按 `Enrolls.EnrollTime` 门控；结局勋章按基础分队和结局记次数及最高保密等级。职业分队按同一次成功探索的局内职业人数解锁；团结阵线、踏足遍历在拓展开放后完成结局解锁，生命游戏及特勤分队变体仍按原节点和当局条件投影。
- 初始生命取 `Init`；常规等级的增量从 `Difficulties.RuleDesc` 解释，实托邦阶段取 `CustomizeData.Rl06.Difficulties`。低难度敌方削弱不叠加；高难度敌方成长按 `BossValue` 每新区域叠乘，黑潭不增加计数。换层扣金、部署上限、非初始招募希望、猎犬漏怪扣行动力、两类行商刷新以及 16 档出口选项均在对应阶段结算。0–3 档实际探索失败后，下次相符档位获得特勤任务影像。多元奇物按 `DifficultyUpgradeRelicGroups` 及等价难度选形态，兑现即时资源和开战效果。
- 战术分队扣减希望、首招直升和替换商店职业券：预览不消耗次数，只有成功招募才记账；先开多张券不能重复直升。团结阵线进层发应急干员，踏足遍历使用加工品后揭露节点、全图揭露时每区发一次金币；地质调查按探访的不同节点类型叠层。普通作战基础指挥经验和金币按 [PRTS r450683](https://prts.wiki/index.php?oldid=450683) 的区域和战斗类型表，不按击杀数随机。
- 当前依据国服 2.7.91 内容包与 PRTS r450683；地质追加掉率、职业货架候选池的服务器抽样属近似，团结阵线进层入队以队伍 delta 下发，未确认专用提示。未做真实客户端对拍；13–15 档专用战斗效果仍需验证原生实际生效。猎犬专用／有效漏怪战报摘要记录在既有 battleFinish WAL，等级、分队和区域计数随实时规则一起重放。

### RL05 界园志异

范围为国服 2.7.91 内容包、2.7.71 与 2.7.91 客户端契约及 PRTS 记录的内容拓展Ⅲ。常规行动从洪陆楼进入界园，三层首领取对应关卡池。终战按实际关卡结算。追忆仪、录忆和小磨唧连接第五结局，来去处按抉择和持有物选择首领。

- 通宝使用 `module.copper.bag` 保存实例。主层与残识切换投钱，同一主层共享首次免费重投机会。重投一次提交留钱、票券成本、投出结果及确认事件。换钱由待处理奖励提供候选，筹谋由场景提供品相和费用。岁时按层级和难度触发，已遭遇的岁时、通宝和品相写入各自图鉴。
- 国服内容包 `690cf020` 中，得见繁花在回盒时转换本次收回的通宝，诸灾有迹在投出后转换未投出的通宝。留钱不参与回盒。两类回盒效果冲突时暂以批量转换优先。备用梁按交换效果的数量额外抽取两件收藏品。己任重按每次非升级奖励加成，银行一次提取按一笔处理。商路难行只在持有时允许走向同列相邻未访问节点。以上冲突顺序和取款口径尚缺客户端样本。
- [安全的角落](https://prts.wiki/w/岁的界园志异)抽取三个增益，投出衡·庆丰收时追加回复生命并提升上限的选项。进入岁兽残识的选项先结算燃烛或烛火，再显示进入选项。
- 普通和秉烛派遣在换层时按实际到账填写回执，确认归队只清提示。入卷归队只结算进阶。精英、祸乱、擂台、场景、投钱和交换的随机藏品统一按图鉴解锁状态和配置权重筛选，批量交换候选不足时整笔拒绝。国服内容包 690cf020 未查到基础数量表，暂按每人 5 源石锭、2 票券。花·界园行的额外奖励池按普通和秉烛分别有 50% 概率追加 4、6 票券解释，待实测。
- 岁兽残识地图在同一探索中复用。玩家可探索已探明节点，完成节点后揭示相邻位置。最后一烛的事件结束后返回界园，层尾返回时进入下一主层。故肆、易与、拾遗、杂疑和祸乱使用对应的场景或战斗，商店保留购买及刷新结果。
- 局外推进包含常规难度、古今学识、游园纪念更新期、游览者及深入探索。业务时间和当局战斗摘要参与持久化，结算奖励仅发放一次。
- 祸乱败退时按生成动作和击溃数量合并战斗快照，下次进入复用同一关卡种子；通关后删除快照。地图进度由本场剩余敌人与累计击溃更新，协议细节见[岁兽残识](rlv2-zone-reward.md#41-官方线格式客户端强证据)。战报摘要同战斗结算一起写 WAL。
- 投钱检定读取当前钱盒，按事件所需的花、衡、厉组合决定结果；确认只执行当前事件的资源、奖励或后续场景，通宝数量、层数和投出状态仍由常规投钱管理。结果与候选绑定到待办编号，重放使用同一规则。
- 战斗使用区域和关卡类型对应的指挥经验与源石锭、古今学识和追忆仪乘数。葫芦击破和逃逸取原生战报，雕伥存活计入无封长盒扣血；额外源石锭按内容包的掉落组显示。通宝、藏品的原生战斗效果由客户端从钱盒／藏品加载，服务端负责叠层、无经验规则与战后资源。难度敌人倍率、18 档追加敌人和已核对的岁时原生效果通过两个开战入口的 `unKeepBuff` 下发。擂台以原生分组和胜负结算左、中、右三档。
- 狭路相逢平局按单人、双人擂发放基础指挥经验 13／16 和 3 源石锭，另有一组双选招募券。初级额外得一组通宝，中级及单人高级得两组通宝，双人高级得一组通宝和一张职业券。双选券使用已有电台扩展，通宝组按《识币篇》加候选。通宝效果掉落单独标记为通宝馈赠，依据录像 P8、P22 及客户端 `COPPER_EXTRA` 映射。依据 2025-10-12 国服录屏 P7–P9、P11、P14–P16、P22，已含夕江诀和南武约。 [原版擂台结算](https://www.bilibili.com/video/BV1qW4TzPEL5/)
- 高难首领招式使用原生技能和天赋黑板及关卡隐藏组。13 档提升易的晦明屏障，14 档使遭岁／岁躯拍击的干员再部署时间为 90 秒。16 档在《末狩》切换拓展关卡内后兽的召唤组，17 档提高朔壳／妄躯交付的卡片数量，18 档开启朔壳的非阻挡物理与法术闪避。依据 2.7.91 敌人表、Windows 的 `ESkillBlackboardAssign` 及 [DLC2 末狩关卡数据](https://raw.githubusercontent.com/Kengxxiao/ArknightsGameData/08ba2aea0e8dba88eff0ec0d2c87e24b4db626f8/zh_CN/gamedata/levels/obt/roguelike/ro5/dlc2/level_rogue5_b-7_dlc2.json)。
- 代理人分队抵达符合掩码的非战斗节点时，按 2.7.91 内容包 `rogue_5_band_24` 的四条 `node_into_reward` 独立判定，希望、源石锭、目标生命上限和留存券上限分别有 50%、80%、30%、5% 的概率各加 1。进节点的既有 WAL 同步重放。内容包残识掩码 `NOBAT_EXCLUDE_TRAIL_GATE` 排除杂疑，PRTS 导览记为包含杂疑。现按内容包掩码执行，杂疑尚无官服动作样本。
- 相会先抽取两种场景分支，币制条件控制对应的花钱／厉钱检定选项能否点击。投钱数量上下限复用钱盒内容常量。存形失意的四名炎国干员分支在领取藏品时触发亥食。
- 2.7.91 内容包的 `Choices`、`ChoiceScenes` 和 `CopperDivineData` 提供选项、场景和检定结果标识。Windows 2.7.91 的 `RoguelikeChoiceState._SelectChoice` 仅发送选择 ID，`RoguelikeChoiceStateBean.TryUpdateData` 在应答后读取 `pending.scene` 的场景和选项。客户端不抽取 `NEXT_PROB` 结果。现有资料只确认了相会有两个分支、掷地有声失败后随机邀请重试、榆蝶可概率取得隐蝶墨。相会分支、掷地有声重试、普通作战掉通宝、品相和杂疑场景的官服权重均待证实，已有近似值沿用。榆蝶的自由随机取得分支仍缺精确配置。岁兽残识低难度专属衰减仍有待核实。Windows 2.7.91 的 `RoguelikeInput` 与符文注册表未找到辰岁时的渲染开关。当前查到的既有隐藏模板为其他玩法使用，其中部分会改变战斗选中规则，无法确认与辰岁时相同。醒觉的初始费用 +3 已沿用。未做真机回归。

依据 [PRTS 界园专题](https://prts.wiki/w/岁的界园志异)、[藏钱木盒](https://prts.wiki/w/岁的界园志异/藏钱木盒)、[秉烛岁谱](https://prts.wiki/w/岁的界园志异/见字图册#秉烛岁谱)、[深入探索](https://prts.wiki/w/岁的界园志异/深入探索)及[事件一览](https://prts.wiki/w/岁的界园志异/事件一览)。

### 招募与进阶的干员特例

- 依据 [PRTS《集成战略》r448680](https://prts.wiki/w/集成战略?oldid=448680) 和国服内容包 `690cf020`，预备干员（`THIRD_LOW`）允许同名多人入队。临时招募干员进阶至精二后才装备模组。普通券从 `CanBeFree` 且符合职业和稀有度、尚未入队的干员中抽取临招候选，可出现本人未持有的干员。
- 自然临招概率和 `recruit_extra_prob` 公式缺少官服实测值。[招募规则](../../crates/dtnext-rules-rlv2/src/rlv2/recruit.rs) 暂按普通券 10%、水月「抓取胜利」30% 抽取，取内容包 `pa` 最大值作为倍率（「影子」×5，襁褓白泽×3），上限 100%。保底、精英临招与萨米密文指定稀有度优先，不叠加自然临招。

- 阿米娅的希望减免匹配术师和已解锁的近卫、医疗形态，不要求切换当前形态。职业减免只取最优惠的一条（同价优先用常驻减免），不跨职业相加；招募券按已解锁形态判断资格，单职业券显示对应形态；不重排已经生成的候选名单。
- 萨卡兹的无终奇语（RL04）中，锡人招募时精零减 1 希望，精一或精二减 2，希望最低为 0，进阶不套用该天赋。进入携带队列后才提供相应负荷临界点，精零没有该额外天赋加成。精二的持续伤害增幅由 2.7.91 客户端原生战斗天赋结算，服务端不重复乘算。

### 特勤培训（当前实现）

国服 2.7.91 的 `SpecialOperatorTable` 将电弧（RL05）和机械师（RL06）绑定到各自主题。节点由 `OperatorDetailData` 规定阶段、等级、前置、任务及目标值；没有材料消费，也没有独立详情或重置端点。已持有干员才累计培训进度。

- 常规行动每分换 27 经验，未到当前精英阶段上限的经验按 `SpecialOperatorExpMap` 升级；满级溢出丢弃。从 `gameSettle.outer.spOperatorInfo[]` 发送前后等级、经验。周任务在任务板开放后，按 `SoCharMissionGroupInfo` 及周周期维护；单领、批领复用现行任务端点，奖励直接进入置顶特勤干员，不进仓库，满级时可切换对象再领。机制依据：[电弧](https://prts.wiki/w/Raidian#特勤培训)、[机械师](https://prts.wiki/w/机械师#特勤培训)、[任务列表](https://prts.wiki/w/任务列表)。
- `POST /troop/SpecialOperatorUnlockNode {instId,nodeId}` 校验节点所属、前置和任务实际完成值；满进度的进行中任务也可点亮。记录写入 `troop.spOperator[charId][type][nodeId]`，等级、精英化、技能、模组和 `master` 投影写回干员原有字段。`/troop/pinSpecialOperator {instId}` 写 `mission.pinnedSpecialOperator=charId`。协议形状以 2.7.91 DTO 以及点亮回包 R-1787477989284-0439 为准。
- 局内事实以实际模式、难度、结局和分队记录，不能用高难度的不同结局串联完成定向条件。精通随新局冻结：战斗型用 `master` 投影；招募、后备、层数效果按对应内容包规则兑现。任务累计与快照存 `dnExt`，节点点亮走用户分区 WAL；探索及战报事实沿 RLV2 WAL 重放。
- 机械师点亮 `master_mcnist_6` 后，进入黑流树海首层时以精二满级应急入队。等级按 2.7.91 内容包 `MaxLevel`，技能专精和已选模组沿用开局快照。应急离队沿用 [黑流树海的应急雇佣规则](https://prts.wiki/w/沉沦者的黑流树海#机制)，出战后移除该局内实例。
- 界园任务的真实来源：留存券、借用司岁台库存、引烛归队、明烛试炼和以战伺烛都会记录首次燃烛。借库只改现有干员，不消耗希望，也不记为招募或进阶。依据 2.7.91 Windows 客户端，明烛试炼认 `survive_candle_battle`；以战伺烛只认 `rlv2_duel_result=3` 和 `duel_candle_battle` 的正式上擂名单，平局即使战报标为 WIN 也不发。名单与本场编队核对，摘要进入战斗结算 WAL。
- 定向结局按 [PRTS 界园专题 r442918](https://prts.wiki/index.php?oldid=442918) 和 [事件表 r447233](https://prts.wiki/index.php?oldid=447233) 接入：依律镇抚后可在抉择付 30 源石锭取隐蝶墨；岁躯剩余比例用 `ATTRIBUTE,...,HP_RATIO` 上报并投影到下场 `BATTLE.enemyHpInfo`，仅 `fifty_percent_hp` / `be_killed` 触发换墨化残碑。奉碑行仪改写长卷留痕战斗。长卷留痕后可从执棋取忘生珍珑，打分明、领云与漆、进入始末陵；无封长盒从首个易与购买，入卷取无墨长卷后转进明灭顶。终战仅按允许参战的局内编队开战，最终以实际首领记结局。
- 上述流转未作客户端端到端对拍；榆蝶的概率／投钱替代分支、今昔境的额外入卷机会和岁兽残识的生成权重不视为官服完整覆盖。

### 1.2 /rlv2/useTotem（萨米「密文板」宣告）

#### 1.2.1 路由与客户端类【A】

| 项 | 值 |
| --- | --- |
| path / method | `/rlv2/useTotem`，POST |
| 客户端路由常量 | `Torappu.UI.Roguelike.RL03/RL03Service.cs:9 USE_TOTEM` |
| 请求类 | `Torappu.UI.Roguelike.RL03/RL03UseTotemRequest`：`public List<string> totemIndex;`、`public List<string> nodeIndex;` |
| 响应类 | `RL03UseTotemResponse : PlayerDeltaResponse`：额外 `public List<string> nodeIndex;` |
| ServiceCode | 不在 `ServiceCode.cs` 的 348 常量表；只在 RL03Service 与抓包出现 |
| 契约状态 | `contracts/endpoints.json` 无此 path；`generated.rs` 无对应 ServiceCode/TypeMapping |

#### 1.2.2 抓包样本（7 组请求/响应）【A】

目录：`D:/develop/DoctorateTs/reference/tmp/`，请求 `rlv2_useTotem_req_<n>.json`，响应 `rlv2_useTotem_res_<n>.json`。

| 响应 | 请求 | totemIndex（布局 + 本因） | 请求 nodeIndex | 响应 nodeIndex | 说明 |
| --- | --- | --- | --- | --- | --- |
| res_1815 | req_1816 | t_2 = A_L1（布局，manual） + t_7 = G_E2（本因） | `["2"]` | `["2"]` | 手动选点，原样回显 |
| res_1889 | req_1890 | t_1 = B_L4（布局，auto） + t_3 = B_E5（本因） | `null` | `["100","101"]` | 自动选「右侧 1 列内节点」 |
| res_1953 | req_1954 | t_2 = A_L1（布局，manual） + t_4 = G_E2（本因） | `["402"]` | `["402"]` | 手动选点回显 |
| res_1991 | req_1992 | t_5 = R_L5（布局，auto） + t_11 = R_E3（本因） | `null` | `["300","302","203"]` | 随机 3 处战斗节点 |
| res_2011 | req_2012 | t_8 = boss2_a（布局） + t_9 = boss2_b（本因） | `["101"]` | `["101"]` | 世相板对 |
| res_2019 | req_2020 | t_6 = B_L2（布局，manual） + t_13 = B_E7（本因） | `["102"]` | `["102"]` | 手动选点；B_E7 无效果物品 |
| res_2391 | req_2392 | t_4 = R_L6（布局，auto） + t_3 = R_E6（本因） | `null` | `["201","202","400","102","200","0","301"]` | 自动选「所有战斗节点」 |

请求全部是 **2 个 totemIndex**；7 份里 `nodeIndex` 为 null 或单元素数组，没有多选手动样本。响应全部有顶层 `nodeIndex`，其中 2011 还带 `pushMessage`。

#### 1.2.3 状态模型

玩家当前状态（抓包与客户端类）：

- `current.module.totem.totemPiece[]`：每项 `{id, index, used, ts, affix?}`。
  - `id` = 板 id（如 `rogue_3_totem_A_L1`），来自内容包；
  - `index` = 实例 id（`t_1`、`t_2`…），**请求 `totemIndex` 用的是这个**；
  - `used` = 是否已消耗；
  - `ts` = 获得时间；
  - `affix` = 修辞（subBuff）id，可空；如抓包 `t_10` 带 `affix:"rogue_3_totem_enchant_4"`。
- `current.module.totem.predictTotemId`（可选）：部分响应出现，客户端用于预测下一块板；本端点可不主动改。
- `current.module.chaos`：`{level,value,curMaxValue,chaosList,deltaChaos?,lastBattleGain,predict?}`。
- `current.module.vision`：`{value,isMax}`，useTotem 不改它（响应里出现是 current 整体 delta 的一部分）。

#### 1.2.4 请求语义

```json
{"totemIndex":["t_2","t_7"],"nodeIndex":["2"]}
```

- `totemIndex`：长度必须为 2（抓包 7/7），元素是**实例 index**，不是板 id；两个必须分别是「布局（pos=0）」与「本因（pos=EFFECT）」，顺序按参考实现可互换，抓包样本恰好都是布局在前。
- `nodeIndex`：
  - 布局 `isManual=true`：客户端把玩家选中的节点实例 id 传上来；服务端校验/过滤后原样返回并挂效果。
  - 布局 `isManual=false`：客户端传 `null`（或空数组）；服务端按布局规则自动选点，返回实际命中节点。
  - 抓包中 `null` 只出现在 auto 布局，手动布局都传了 1 个节点；没有多选手动样本。

#### 1.2.5 布局/本因数据（内容包）

文件：`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`，路径 `modules.rogue_3.totemBuff`。

- `totemBuffDatas`：43 条 = 21 布局（`pos=0`）+ 22 本因（`pos="EFFECT"`）。
- 每条字段：`totemId,color,pos,rhythm,normalDesc,synergyDesc,archiveDesc,combineGroupName,bgIconId,isManual,linkedNodeTypeData{effectiveNodeTypes,blurNodeTypes},distanceMin,distanceMax,vertPassable,expandLength,onlyForVert,portalLinkedNodeTypeData`。
- 颜色：`RED/GREEN/BLUE/ALL`，以及 `0`（世相）。世相板对：`combineGroupName="boss"` 且必须 `rogue_3_totem_boss2_a` + `rogue_3_totem_boss2_b`。
- `subBuffs`：4 条修辞（延续/自足/循环/广阔），实例上的 `affix` 指向这里。
- `moduleConsts`：如 `maxChaosLevel/maxChaosSlot/chaosPredictDescription`。
- 效果物品：`details.rogue_3.items` 里的 `node_effect_<后缀>_a` / `_b` / `_c`。本因 id `rogue_3_totem_<X>` → `node_effect_<X>_a`（基础）、`_b`（协语强化）；例外：`G_E6` 与 `B_E7` 没有效果物品，`boss2_b` 用 `node_effect_boss`。

#### 1.2.6 可判定语义（参考实现 + 抓包）

参考实现：`D:/develop/DoctorateTs/app/game/modules/roguelike/modules/totem.ts:145-321 RoguelikeTotemManager.use`。

1. **主题门控**：只有持有 `totem` 模块的主题（rogue_3）可用；否则参考实现抛 400「当前主题不支持图腾结社」。【B】
2. **实例校验**：两个 index 必须都找到 totemPiece、不是同一个、都未 used；否则失败（不消耗、不改状态）。【B】
3. **角色判定**：按板数据的 `pos` 识别布局/本因，各一；顺序无关。【B】
4. **世相板对**：任一板 `combineGroupName="boss"` 时，必须恰好 `boss2_a` + `boss2_b`，否则失败。【B】
5. **选点**：
   - 参考实现先按当前区域构造可达距离；`distanceMax<=0` 视为只对本节点（distance=0）；否则要求 distance 在 `[distanceMin,distanceMax]`；
   - `linkedNodeTypeData.effectiveNodeTypes` 为空表示不限制类型；否则节点类型名必须命中；节点类型名到数值的映射见 `ROGUE3_NODE`（BATTLE_NORMAL=1/ELITE=2/BOSS=4/REST=16/INCIDENT=32/ENTERTAINMENT=128/UNKNOWN=256/WISH=512/SACRIFICE=1024/EXPEDITION=2048/SHOP=4096/PORTAL=8192/STORY=32768/STORY_HIDDEN=65536）。【B】
   - 手动布局：过滤请求 nodeIndex，只保留合法节点并去重；过滤后为空 → 失败（NO_TARGET）。【B】
   - 自动布局：参考实现当前会用空请求 list 过滤后失败，但抓到自动布局返回 100/101、300/302/203、7 个战斗节点 ⇒ **官方 auto 布局是服务端选点，不是要求客户端传 null 后失败**；Rust 实现必须补 auto 选点。【A 反证 B】
6. **效果挂载**：
   - 对每个命中节点，按本因解析 effectId，并给节点 `attach` 数组追加 `node_effect_...`（去重）；抓包：1815 节点 2 挂 `node_effect_G_E2_a`；1889 节点 100/101 挂 `node_effect_B_E5_a`；1953 节点 402 挂 `node_effect_G_E2_a`；1991 节点 300/302/203 挂 `node_effect_R_E3_a`。【A】
   - 协语：同色或含 `ALL` → 用 `_b` 档；抓包 2391（R_L6 + R_E6 同 RED）在节点上同时挂 `node_effect_R_E6_a` 与 `node_effect_R_E6_b`。B_E7 无效果物品，2019 节点不挂 attach，与「无效果」一致。【A】
   - 世相：抓包 2011 节点 101 挂 `node_effect_boss`，且节点 `type` 变成 **32768（STORY，命运所指）**；参考实现写的是 `STORY_HIDDEN=65536`，二者冲突，需真机/更多抓包确认。【A 抓包 vs B 参考实现冲突】
   - 修辞「广阔」：参考实现在选中节点之外再随机一处合法节点并挂效果，并把它加入响应 nodeIndex；抓包无该修辞样本。【B/未验证】
7. **消耗**：
   - 两个请求实例的 `used=true`（抓包 7/7）；其他实例不动。
   - 参考实现还清空两块实例的 `affix`；修辞「延续」首次宣告不消耗（抓包无样本）。【B/未验证】
8. **坍缩值**：参考实现 `chaos.reduceChaos(1)`，协语 + 修辞「循环」再 -1；抓包各次 `chaos.value` 在两次 useTotem 之间被其它事件推高，无法单端点归因，故只能标「参考实现口径」。【B/未验证】
9. **计数/事件**：参考实现 `runProgress.totemsUsed++`，协语发 `Rlv2TotemResonance`（对应勋章），每次成功宣告发月度委托 `UseTotem` 计数；本仓是否已有这些计数器需实现时核对。【B】
10. **状态**：抓包响应 `current.player.state` 仍为 `WAIT_MOVE`，没有新建 pending；本端点不消费 PREDICT/SACRIFICE 等其它 pending。【A】

#### 1.2.7 响应形状

```json
{
  "nodeIndex": ["2"],
  "playerDataDelta": {"modified": {"rlv2": {"current": {"module": {"chaos": {}, "totem": {}, "vision": {}}, "map": {}, "record": {}}}}},
  "pushMessage": {"..."}
}
```

- 顶层 `nodeIndex`：本次实际命中节点 id 列表；手动布局回显过滤后的请求，自动布局返回服务端选点。
- `playerDataDelta`：抓包 `modified.rlv2.current` 至少含 `module`（chaos/totem/vision）+ `map` + `record`，部分含 `player`/`buff`。这是 current 整体 delta 的表现，不要据此推断 useTotem 改了 vision。
- `pushMessage` 在 res_2011 出现；响应类继承 `PlayerDeltaResponse`，布局里应允许可选 pushMessage。

#### 1.2.8 校验失败语义

- 参考实现 `use()` 返回 `{ok:false,reason}`，**不抛错、不消耗、不改状态**；路由层是否把 `ok:false` 变成 400 需看 TS 路由包装（本调查未找到 RL03 路由包装，标未验证）。
- 对本仓建议：结构错误（totemIndex 长度≠2、实例不存在/已用、角色不匹配、boss 板对不匹配）→ 400 + 中文 msg；无合法目标节点 → 400 或空操作，需按客户端行为二选一，先按「400」fail-closed 并在 NOTES 标未验证。
- 客户端本地已过滤不可用板/节点，服务端只做兜底；不要因为客户端重复点击导致重复消耗（used 校验即可幂等拒绝）。

#### 1.2.9 数据表/引用清单

- 内容包：`modules.rogue_3.totemBuff.totemBuffDatas`、`.subBuffs`、`.moduleConsts`；`details.rogue_3.items`（node_effect_*）；`details.rogue_3.nodeTypeData/subTypeData`（节点类型名与数值）；`modules.rogue_3.chaos`（坍缩值上限/等级）。
- 客户端：`Torappu/PlayerRoguelikeV2.cs:849 affix`、`:867 List<InventoryTotem> totemPiece`；`RL03TotemBuffView.cs:400-459 _OnConfirmBtnClick/_SendUseTotemRequest`；`RL03TotemBuffViewModel.cs:344 GetCurTotemIndexList`、`:372 GetCurSelectNodeList`（只回 MANUAL_SELECT 且 isManualSelected 的 node.instId）。
- 参考实现：`modules/totem.ts:145-321`；`sami.ts:43-101 ROGUE3_NODE`；`sami.ts:88 ROGUE3_NODE_NAME`。
- 抓包：`rlv2_useTotem_req_1816/1890/1954/1992/2012/2020/2392.json` 与对应 res。

#### 1.2.10 建议切片

中等 P1/P2 切片，可按两阶段：
- 阶段 1（最小可玩）：theme/totem 模块门控 + 2 实例校验 + 布局/本因角色 + 世相板对 + 手动/自动选点 + attach 效果 + used/affix 消耗 + nodeIndex 响应；不做 chaos/计数/勋章。
- 阶段 2：chaos -1、协语计数、runProgress.totemsUsed、勋章/月度委托事件、修辞四类效果（尤其「广阔」额外节点）。
依赖：需要 `current.module.totem` 状态与内容包读取；若 Rust 当前 rlv2 current 尚未保留 module.totem，需先补状态字段。

## 2. B 类：有 ServiceCode/客户端路由、无抓包（11 条）

说明：以下 11 条在 `contracts/endpoints.json` 均不存在；在 `crates/dtnext-contract/src/generated.rs` 中能看到 ServiceCode 但 `implemented:false`（除特别说明外），响应类型在客户端均为 `PlayerDeltaResponse` 子类（即服务端回 `playerDataDelta`，通常无顶层业务字段）。全部 **无抓包样本**，语义等级以 B/C 为主，禁止把参考实现当官方事实。

### 2.1 /rlv2/chooseInitialExploreTool

- 请求类：`RoguelikeSelectInitialExploreToolRequest { string select; }`；响应：`RoguelikeSelectInitialExploreToolResponse : PlayerDeltaResponse`。
- 请求字段：`select` 为**选项下标字符串**（"0"…），不是物品 id；客户端按 `event.content.initExploreTool.items[select]` 取项。
- 参考实现：`D:/develop/DoctorateTs/app/game/modules/roguelike/game-init.ts:639-649`；事件生产 `events.ts:95-108 challengeExploreToolItems`（仅 `mode=CHALLENGE` 且 `details.<theme>.exploreTools` 非空时追加 GAME_INIT_EXPLORE_TOOL）。
- 语义：找 pending `GAME_INIT_EXPLORE_TOOL`；无事件/无该项 → 直接返回（不报错）；有则移除该 pending、发物品、state=WAIT_MOVE。
- 数据表：`details.<theme>.exploreTools`（键为物品 id，值含 `trapId/trapDesc`）；当前只有 rogue_3 有 6 条。
- 风险：`select` 的下标顺序由服务端生成 items 的顺序决定，若服务端表遍历顺序与客户端不一致，会选错；参考实现用对象键顺序，Rust 需固定排序（建议按表 JSON 键序 + 下标映射）。
- 建议：P1 快赢；实现成本低，但要与 createGame 的 pending 生产者一起改。

### 2.2 /rlv2/confirmZoneReward

- 请求类：`RoguelikeZoneRewardRequest { string itemType; }`；响应 delta。
- 请求字段：`itemType` 客户端可空；TS 参考实现**完全不看**该字段，只消费当前 `status.zoneReward` 并发放全部。
- 参考实现：`battle-nav.ts:850-861`。
- 语义：若 `current.status.zoneReward` 非空 → 逐个发物品、清空；state=WAIT_MOVE；无 zoneReward 也回 WAIT_MOVE。
- 数据表：没有一张「区域奖励表」；奖励由层末逻辑从 `details.<theme>.relics` 的 `pool_relic_all` 取一件（TS `event.ts:389-400`），存进 `current.status.zoneReward`（键 z0，`{id,count,instId}`）。区域元数据在 `details.<theme>.zones`。
- 现状风险：Rust crates 中 grep `zoneReward|zone_reward` 只命中 `generated.rs` 契约条目，**没有运行时状态与生产者**。所以「加一个 handler」只能让客户端不 404；要真正发奖，必须补 current.status.zoneReward 字段和层末填充逻辑（类似 TS event.ts）。
- 建议：P0 主线切片；最小实现可先「清 pending + WAIT_MOVE」，完整实现需带状态生产者，否则客户端可能显示空奖励但至少不卡死。

### 2.3 /rlv2/copper/gild

- 请求类：`RoguelikeGildRequest { string choice; bool leave; }`；响应 delta。
- 参考实现：`logic.ts:632-642 copperGild` → `modules/copper.ts:1016-1035 gild`。
- 语义：`leave!=0` → 清 pending、state=WAIT_MOVE；否则 `choice` 是铜钱袋键，`cm.gild(choice)`：该铜钱 layer+1、isDrawn=1，并生成 `GILD_COPPER` pending 事件 `{type,cost,priceId}`；成功与否都回 WAIT_MOVE。
- 数据表：`modules.<theme>.copper.copperData`、`copperGildTypeData`、`changeCopperMap`、`moduleConsts`；仅持有 copper 模块的主题（rogue_5/6）。
- 风险：`gild` 不带 gildIndex，只加层不给品相变体；官方可能通过后续 pending 选择品相，本端点只做「升级一次」，参考实现口径需真机核对。
- 建议：P2 主题专属；rogue_5/6 铜钱系统整体可后置。

### 2.4 /rlv2/nodeMission/giveUp

- 请求类：`RoguelikeGiveUpNodeMissionRequest`（空体）；响应 delta。
- 参考实现：`logic.ts:539-543`。
- 语义：若 `current.status.nodeMission` 存在 → `state=3`（放弃）；全局 state=WAIT_MOVE；无 nodeMission 也回 WAIT_MOVE。
- 数据表：`details.<theme>.taskData`（任务定义）；nodeMission 运行时在 current.status。
- 风险：`state` 枚举值需与客户端一致（3=放弃，参考实现口径）；本仓是否已有 nodeMission 状态/任务生产者需先 grep。
- 建议：P1 快赢，但依赖 nodeMission 生产者；若当前 Rust 未实现 nodeMission 整体，可延后。

### 2.5 /rlv2/rerollNode

- 请求类：`RoguelikeRollNodeRequest { string nodeIndex; }`；响应 delta。
- 参考实现：`grid-nav.ts:26-183 rerollNode`（较长，含主题分支）。
- 语义：按 `current.cursor.zone` 找节点；无节点 → 返回；有 `refresh` 才处理：`usedCount >= maxCount` 拒绝；消耗 `details.<theme>.gameConst.refreshNodeItemId`（如 rogue_4 的「一缕构想」）；`refresh.usedCount++`；按 `details.<theme>.rollNodeData[zoneId]` 重抽节点类型/关卡；部分节点类型（险路恶敌/去伪存真等）不可刷新，不扣费。
- 数据表：`details.<theme>.rollNodeData`（按 zoneId 分组）、`gameConst.refreshNodeItemId`；主题差异大，rogue_4 有官方基础次数 1 的明确依据，其它主题次数/消耗无官方记载。
- 风险：参考实现代码含大量 ROGUE4/ROGUE6 特判；不要按「所有主题统一 refresh.count」实现。
- 建议：P2；先只做 rogue_4（有数据依据），其它主题等抓包/主题专切片。

### 2.6 /rlv2/sacrificeChoice

- 请求类：`RoguelikeSacrificeRequest { string choice; bool leave; }`；响应 delta。
- 参考实现：`modules/sacrifice.ts:58-137`；入口 `logic.ts:591-597`。
- 语义：`leave!=0` → 移除 SACRIFICE/SCENE 中的 sacrifice pending，WAIT_MOVE；否则 `choice` 是「被选中那一件的键」：
  - 零件（scrap）：命中 `module.scrap.inventory` 的实例键 → 删除该零件（若是 activeVehicle 则下车），按 `module.scrap.scrapItemToType` 同稀有度随机回一件；
  - 藏品：`choice` 为 `r_N`，删除该藏品，从 `pool_relic_all` 随机未拥有藏品，池空回金币；
  - 成功时发 `gift_on_sacrifice` 藏品 buff 物品；最后 checkZoneEnd、WAIT_MOVE。
- 数据表：`details.<theme>.items`（`canSacrifice`、`value` 8/12 才可献祭）、`modules.<theme>.scrap.scrapItemToType`、buff 黑板 `gift_on_sacrifice`、`details.<theme>.relics`。
- 抓包：0；参考文档（D:/develop/ref/openbachelors-roguelike/docs/ROGUELIKE_NOTES_full.md:463）有 `{"choice":"r_9","leave":0}` 的格式记载，但该仓库对 sacrificeChoice 也只是空壳转发（`bp_rlv2.py:11851-11862` 调 manager 的 hasattr 方法），不能当语义证据。
- 建议：P2；零件/藏品双分支 + pending 生命周期较复杂，适合主题专切片。

### 2.7 /rlv2/setPinned

- 请求类：`RoguelikePinTopicRequest { string id; }`；响应 delta。
- 参考实现：`game-init.ts:37-48`；另有 `D:/develop/ref/OpenBachelorS/src/openbachelors/bp/bp_rlv2.py:1623-1633` 直接写 `rlv2.pinned`（不校验）。
- 语义：`id` 必须是 `details` 中登记的主题 id；写顶层 `rlv2.pinned=id`；无 current 依赖。
- 数据表：`details.<theme>` 只用于主题存在性校验；`rlv2.pinned` 是玩家顶层字段（基线存档示例 rogue_4）。
- 风险：不校验会接受任意字符串（参考实现注释明确说原实现有该缺陷）；建议按 TS 做主题校验。
- 建议：P1 快赢；实现成本最低，可作为「外层字段写」样板。

### 2.8 /rlv2/specialZone/leave

- 请求类：`RoguelikeSpecialZoneLeaveRequest`（空体）；响应 delta。
- 参考实现：`battle-nav.ts:876-891`。
- 语义：先清 pending；然后：
  - rogue_5「岁兽残识」SKY：若 `module.sky.activeZone != null` 且主题是界园 → `sky.leave(true)`（清烛火、回界园原位置），WAIT_MOVE；
  - 若 `module.gridZone.portal.active` → `leavePortal()` 并返回；
  - 否则 `checkZoneEnd()`，state=WAIT_MOVE。
- 数据表：`modules.<theme>.sky`（rogue_5）、`modules.<theme>.gridZone`（rogue_6/网格区）、`details.<theme>.zones`（区域结束判定）。
- 现状风险：Rust crates 中无 specialZone/sky/gridZone 运行时状态（grep 只命中契约/rlv2_map 的静态数据），完整实现需先有特殊区/网格区模块；若只为 e2e 解卡，先做「清 pending + WAIT_MOVE」。
- 建议：P0 主线切片（与 confirmZoneReward 同批）；但要注意它可能掩盖“特殊区未真正进入”的状态缺口，需要和 e2e 路径确认。

### 2.9 /rlv2/stashRecruitTicket

- 请求类：`RoguelikeStashTicketRequest { string index; }`；响应 delta。
- 参考实现：`recruit-flow.ts:92-108`。
- 当前实现：`index` 是招募票实例 id；已招募、已关闭、初始票及已存票拒绝。留存上限读取本局快照和 `GameConst`，票映射读取 `StashableTickets`，缺项时仅在对应 `_candle` 变体存在时采用该后缀。成功后原票 state=3/list=[]，并移除同票 RECRUIT pending。一次性招募效果在存票时释放。
- 数据表：`details.<theme>.stashableTickets`（仅 rogue_5=43 条、rogue_6=47 条非空；rogue_1-4 为空）、`gameConst.recruitStashMaxNum`（rogue_5/6=15）、`recruitTickets/upgradeTickets`。
- WAL op=286；真实存票端点仍缺少配对抓包，按参考实现和内容包标为 WEAK。

### 2.10 /rlv2/useStashedTicket

- 请求类：`RoguelikeStashedTicketUseRequest { string id; }`；响应 delta。
- 参考实现：`recruit-flow.ts:110-167`。
- 当前实现：`id` 可为旧票实例键或存票变体 id；在 `inventory.stashRecruit` 找到并消费一张，校验变体存在对应普通票定义后创建新票、生成并冻结候选、插入 RECRUIT pending。候选的时间种子使用 WAL `record.ts`，重放不重抽。玩家命令由所属分片串行处理。
- 黑流树海按 2.7.91 的 `USE_STASHED_TICKET` 选项类型判定库存。险路尽头的「召集同伴」在无留存券时保留为禁用选项，读档时也校正已经打开的场景。有券时先选择该选项打开留存券列表，再提交取券请求。
- 数据表：同 2.9；只 rogue_5/6 非空。
- WAL op=287；真实取票端点仍缺少配对抓包，按参考实现和内容包标为 WEAK。

### 界园逐层留存招募券

`zone_into_reward_stash_recruit` 在每次进入新层时检查 `inventory.stashRecruitLimit`，从 buff 指定的券池抽取并追加 `_candle` 变体，达到上限后停止。`pool_recruit_1` 使用 `StashableTickets` 全池，`pool_recruit_band_23_2` 与 `pool_recruit_spband` 仅使用 `_sp` 券。抽取按业务时间、目标层、藏品槽、buff 序号及抽取序号派生确定性种子，消费已有的 `RecruitTicket` 权重配置。开局进入第 1 层及后续层推进均复用该规则，WAL 重放产生相同留存券。池概率没有官方表，属于内容包受限的 WEAK 实现。

### 2.11 /rlv2/upgradeNode

- 请求类：`RoguelikeUpgradeNodeRequest { RoguelikeEventType nodeType; }`；响应 delta。
- wire 注意：`RoguelikeEventType` 上有 `[JsonConverter(typeof(StringEnumConverter))]`，wire 是枚举名（如 `"REST"`、`"BATTLE_SHOP"`、`"ALCHEMY"`），不是数字；客户端请求类没有 JsonProperty 覆盖。
- 参考实现：`modules/node_upgrade.ts:115-177`；入口 `grid-nav.ts:185-188`。
- 语义：只对 rogue_4 `modules.rogue_4.nodeUpgrade.nodeUpgradeDataMap` 有意义；按 `outer[theme].collect.nodeUpgrade[nodeType].unlockList` 与 `currUpgradeIndex` 状态机：
  - `currUpgradeIndex<5`：取 `permItemList[nodeLevel=curr+1]`，push upgradeId 到 unlockList，消耗 `costItemId/costItemCount`，执行即时效果，发 `PermUpgrade` 勋章事件；
  - `==5`：执行一次 `tempItemList` 加深，push temp upgradeId，消耗，计数；`>=6` 无操作。
- 数据表：`modules.<theme>.nodeUpgrade.nodeUpgradeDataMap.<nodeType>.permItemList/tempItemList`（字段 `upgradeId,nodeLevel,costItemId,costItemCount,desc`）；当前只有 rogue_4 有该模块。
- 风险：即时效果依赖具体 upgradeId（发构想/藏品/消除年代等），不能只写 unlockList；参考实现有一张硬编码效果表，Rust 需按表实现或先只做状态/消耗。
- 建议：P2；rogue_4 主题专属，优先级低于主线收尾。

## 3. 已派发 13 条边界（C 类，本清单不重复）

以下 13 条已有任务在做，本清单只列名字，避免重复：

- 191 商店族（6）：`/rlv2/refreshShop`、`/rlv2/shopAction`、`/rlv2/shopBattleStart`、`/rlv2/bankPut`、`/rlv2/bankWithdraw`、`/rlv2/confirmTraderReturn`。
- 193 地图交互（5）：`/rlv2/readEndingChange`、`/rlv2/nodeMission/closeTip`、`/rlv2/nodeMission/confirm`、`/rlv2/getTicketAssistList`、`/rlv2/recruitAssistChar`。
- 194 远征（2）：`/rlv2/expeditionChoice`、`/rlv2/game/confirmExpeditonReturn`。

另外：`/rlv2/buyGoods`、`/rlv2/leaveShop` 已在当前契约中（2.7.91 商店拆分入口），也不在本清单的 11 条里。

## 4. 与 e2e 主线的关系及下一批 2-3 个切片建议

### 4.1 e2e 现状

- 当前 e2e 卡在 pending `EXPEDITION`；194 的 `expeditionChoice` + `confirmExpeditonReturn` 落地后应解除，不需要把 194 再做一遍。
- 194 之后，普通主题主线继续走层末/特殊区时，客户端可能调用 `confirmZoneReward`、`specialZone/leave`；二者当前 404，因此是下一批最直接的阻塞点。但本仓 Rust 还没有这两个端点所需的运行时状态（见 2.2/2.8），必须把「状态生产」纳入切片，否则只能做空壳。
- `chooseInitialExploreTool` 只在 `mode=CHALLENGE`（深入调查）开局出现，不影响普通 e2e；适合作为独立小切片，不要把它排到主线收尾之前。
- `setPinned`、`nodeMission/giveUp` 是低风险独立项，适合搭车做，不阻塞 e2e。

### 4.2 建议下一批三个切片（优先级从高到低）

**切片 A（P0，主线收尾，建议与 194 之后立刻做）：confirmZoneReward + specialZone/leave**

- 范围：两个端点 + 最小状态字段；先实现「清 pending / 回 WAIT_MOVE / 发已有 zoneReward」，再做层末奖励生产者和特殊区真实离开。
- 理由：194 解除 EXPEDITION 后，层末与特殊区是客户端最容易继续卡住的两个 pending 出口；两者都是「收尾型」端点，失败会直接卡 UI。
- 风险：Rust 无 zoneReward/sky/gridZone 运行时状态；完整语义需要新增状态，工作量比「加两个 handler」大，切片描述里要写清楚阶段。

**切片 B（P1，快赢，可并行）：chooseInitialExploreTool + setPinned + nodeMission/giveUp**

- 范围：三个独立小端点；都有客户端类、参考实现和内容包依据；除 chooseInitialExploreTool 依赖 createGame 的 GAME_INIT_EXPLORE_TOOL pending 外，其余互不依赖。
- 理由：改动小、可分别探针验证；setPinned 可以顺手补官方主题校验，nodeMission/giveUp 只改状态，chooseInitialExploreTool 只消费一个 pending。
- 风险：nodeMission 状态生产者是否已存在需先核；chooseInitialExploreTool 的 index 顺序要与服务端 items 生成顺序绑定。

**切片 C（P1/P2，功能补齐）：stashRecruitTicket + useStashedTicket**

- 范围：成对实现，仅 rogue_5/6 有内容包数据（stashableTickets 43/47 条，recruitStashMaxNum=15）。
- 理由：两条端点必须一起做才闭合（存票不取回没有意义）；参考实现完整，客户端类简单；不影响普通主题 e2e，适合主线之外的并行功能切片。
- 风险：需要 inventory.stashRecruit、招募票状态机、RECRUIT pending；并发/重复请求的幂等要专门测。

### 4.3 剩余 P2（不进下一批，排主题专切片）

- `copper/gild`（rogue_5/6 铜钱系统的一部分，需 copper 模块与 GILD_COPPER pending）
- `sacrificeChoice`（scrap/relic 双分支 + gift_on_sacrifice + pending 生命周期）
- `rerollNode`（主题差异大，建议先只做 rogue_4）
- `upgradeNode`（仅 rogue_4，需 nodeUpgrade 状态机 + 即时效果表）
- A2 `useTotem` 若按两阶段做，也可放在这一批之后（但它有 7 组抓包，证据最强，实际可提前到 A 类切片之后）。

## 5. 证据与局限

- 抓包是 2.7.x 时期的历史样本，不是 2.7.71 真机新抓；A1 的请求/响应样本来自同一份 tmp 目录，无法确认客户端版本与服务器版本。A2 的 7 组样本时间戳集中在 1714613xxx-1714619xxx（2024-05），主题是 rogue_3，能确认机制形状，但不能确认当前线上数值。
- B 类全部无抓包：请求/响应类来自 2.7.71 反编译树，语义来自 TS 参考实现或客户端 UI 推断，等级 B/C；实现前应先用真机或工具抓一条样本确认 wire（尤其 `nodeType` 枚举字符串、`select` 下标、`itemType` 是否可空）。
- 内容包版本：本清单读的是 D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json；字段名按官方 PascalCase（TS 侧是 camelCase 生成类型），Rust 读表时注意大小写与 `itemID/itemId` 差异。
- 本清单只盘点端点，不包含以下既有问题：rlv2 pending 状态机、WAL 语义、delta 生成器对 current/outer 的差分策略、客户端 pushMessage 白名单。实现切片时需另做代码审计。
- 本清单未改任何产品代码、未 git add/commit；仅写本文件。
