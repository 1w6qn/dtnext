# rlv2（集成战略）端点全集与 pending 类型映射

> **当前对照（2026-12-09）**：此页旧版本目录与切片记录不作缺口计数。现有 63 条 `/rlv2/*` 契约标为 implemented，`gameSettle`、`moveTo`、`diceChoice` 和四个商店端点已接；见[当前对照](../roadmap.md#文档未接项复核)。

- 生成日期：2026-11-13（工作区 HEAD 当日；本仓状态按当时契约与源码，不含未提交改动）
- 范围：主题 roguelike_2..roguelike_6（rlv2）HTTP 端点全量、pending 事件全量、缺失端点的阻塞分级与串行实现建议
- 证据等级：A＝抓包实测或源码可逐行核对；B＝参考实现/文档结论，与抓包不冲突；C＝按命名/枚举/客户端类推断，未实测
- 并行提示：写作时 task-137（diceChoice 取证）、task-139（招募链实现）等切片在并行推进；本表「本仓状态」是写作时快照，后续提交可能改变（尤其 P0-1 招募族）。
- **状态增补（2026-11-23）**：rogue_3/4/5/6 Portal 基础流程已实现；`specialZone/leave` 与四条 `/rlv2/gridZone/*` 进入契约、WAL 和重放。本文计数和结论先行均是 2026-11-13 的历史快照，不代表当前源码覆盖率。
- 结论先行：客户端 2.7.71 共 63 条 rlv2 路由，线上 2.7.91 再拆出 2 条，合计 65 条；本仓写作时仅实现 12 条。**后续进展（第一百八十四/一百八十五/一百八十六切片）**：招募链 3 条与 `/rlv2/diceChoice`（LEAVE/REROLL）已实现（**16 条 implemented、49 条未实现，契约 326 endpoints/322 covered**），`gameSettle` 规则核心已交付但端点未接网；商店族（shopAction/buyGoods/leaveShop/refreshShop）仍未实现。Lead 的 e2e 探针实测：新局第二场战斗后的 wish 场景 `selectChoice` 会立刻压入 `[DICE, SCENE]`；diceChoice 落地后该卡点已通（LEAVE 消费 DICE、SCENE 保留），**下一卡点是商店族与 gameSettle 接线**。详见 §3。

- **助战列表增补（2026-11-27）**：两个原生类型及 RoguelikeFriendAssistSearchModel 确认列表经招募券职业字典 assistList／starFriendAssistList 下发；归档 14 个官服响应均只含 delta，普通列表均为 9 项，允许同一提供者的不同助战槽。精二候选默认按精一满级投影并重置专精，在此不把普通关卡不降练度规则套到集成战略。只有可用的初始券可查询，按职业及对局状态筛选，招募只消费查询冻结的选择。推荐使用本服真实提供者，官服推荐排序、历史 powerScore 公式无可靠判据。新写入使用通用分区 WAL；部署替换旧版本前，须用旧版本先完成含旧 284 帧的分片检查点。

## 0 计数对账

| 口径 | 数量 | 说明 |
| --- | --- | --- |
| 客户端 2.7.71 路由 | 63 | ServiceCode.cs 37 + RoguelikeTopicService 9 + RL06Service 7 + RL05Service 3 + RL04Service 5 + RL03Service 2 |
| 线上 2.7.91 新增路由 | 2 | /rlv2/buyGoods、/rlv2/leaveShop（2.7.71 只有 /rlv2/shopAction） |
| 路由合计 | 65 | §1 全表 |
| 本仓已实现 | 16 | createGame、giveUpGame、confirmPredict、chooseInitialRelic、chooseInitialRecruitSet、finishEvent、chooseBattleReward、finishBattleReward、moveAndBattleStart、moveTo、selectChoice、battleFinish、activeRecruitTicket、recruitChar、closeRecruitTicket、diceChoice |
| 本仓未实现 | 49 | 其中 16 条有抓包正样本，33 条只有类/schema |
| pending 枚举（非 NONE） | 27 | dump.cs:143124-143156，值 0..26 |
| 有 content 的 pending 类型 | 26 | 27 减去无 content 的 GAME_INIT_END；其中 PREDICT 是 2.7.91 客户端新增（2.7.71 dump 的 Content 无 predict 字段） |
| 抓包实测出现的 pending 类型 | 14 | §2 标注；787 响应/803 pending 口径（docs/research/rlv2-combat-loop.md:286） |

补充：contracts/endpoints.json 当前 322 条端点，rlv2 仅 12 条；generated.rs 的 ServiceCode 表 39 条只对应 ServiceCode.cs 的 39 个常量（37 条 rlv2 + 2 条旧版 roguelike/*），Topic/RL03-RL06 六个 service 文件里的 26 条路由完全不在 contracts/service-codes 覆盖范围。这是端点全集调研必须先指出的契约缺口（不是本次改动项）。

## 1 端点全表（65 条）

列说明：响应类的「（delta）」＝基类为 Torappu.PlayerDeltaResponse（标准 playerDataDelta 包络），括号内另标额外顶层字段（+chars、+items、+battleId、+game/outer 等），其它基类显式写出（如 CommonFinishBattleResponse）；抓包＝D:/develop/DoctorateTs/reference/tmp 下 rlv2 相关 json 的文件计数（req/res/裸响应）；本仓状态＝当前契约/源码（未实现即 planned 之外无第三态）；阻塞主循环＝缺它是否会把一局卡在某个界面（是＝必然经过且无法跳过；条件＝该 pending/UI 出现时才卡；否＝可选操作或元流程）。

### 1.1 开局与初始招募（13 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/createGame | RoguelikeTopicCreateGameRequest{theme,mode,modeGrade,predefinedId,activityId} | RoguelikeTopicCreateGameResponse（delta） | 10/10/1 | 已实现 | 产生开局链：GAME_INIT_RELIC、GAME_INIT_GIFT（可选）、GAME_INIT_SUPPORT（可选）、GAME_INIT_RECRUIT_SET、GAME_INIT_RECRUIT | 是 |
| /rlv2/chooseInitialRelic | RoguelikeSelectInitialRelicRequest{select} | RoguelikeSelectInitialRelicResponse（delta） | 10/10/1 | 已实现 | 消费 GAME_INIT_RELIC | 是 |
| /rlv2/chooseInitialRecruitSet | RoguelikeSelectInitialRecruitSetRequest{select} | RoguelikeSelectInitialRecruitSetResponse（delta） | 10/10/1 | 已实现 | 消费 GAME_INIT_RECRUIT_SET；生成 3 张初始招募券并回写 GAME_INIT_RECRUIT.tickets（本仓 rlv2.rs:469-522） | 是 |
| /rlv2/chooseInitialExploreTool | RoguelikeSelectInitialExploreToolRequest{select} | RoguelikeSelectInitialExploreToolResponse（delta） | 0/0/0 | 已实现（WEAK） | 消费 GAME_INIT_EXPLORE_TOOL，写入 inventory.exploreTool | 条件 |
| /rlv2/activeRecruitTicket | RoguelikeActivateTicketRequest{id} | RoguelikeActivateTicketResponse（delta） | 28/28/1 | 已实现（WEAK） | 初始招募第一步：ticket.state=1、list=可选干员，并（参考实现）插入 RECRUIT pending | 是（P0-1） |
| /rlv2/getTicketAssistList | RoguelikeGetTicketAssistListRequest{ticketIndex,profession} | RoguelikeGetTicketAssistListResponse（delta） | 14/14/0 | 未实现 | UI：助战干员列表（无 pending） | 否（可选） |
| /rlv2/recruitAssistChar | RoguelikeRecruitAssistCharRequest{ticketIndex,profession,assistUid,assistCharId} | RoguelikeRecruitAssistCharResponse（delta+chars） | 6/6/0 | 未实现 | UI：选助战并写入 ticket | 否（可选） |
| /rlv2/recruitChar | RoguelikeRecruitCharRequest{ticketIndex,optionId} | RoguelikeRecruitCharResponse（delta+chars） | 87/87/1 | 已实现（WEAK） | 消费 GAME_INIT_RECRUIT / RECRUIT；写 troop.chars 与 ticket.result | 是（P0-1） |
| /rlv2/closeRecruitTicket | RoguelikeCloseTicketRequest{id} | RoguelikeCloseTicketResponse（delta） | 2/2/0 | 已实现（WEAK） | UI：取消招募（ticket 置空） | 否（可选） |
| /rlv2/stashRecruitTicket | RoguelikeStashTicketRequest{index} | RoguelikeStashTicketResponse（delta） | 0/0/0 | 未实现 | 存券（招募票收纳，跨招募使用） | 否（可选） |
| /rlv2/useStashedTicket | RoguelikeStashedTicketUseRequest{id} | RoguelikeStashedTicketUseResponse（delta） | 0/0/0 | 未实现 | 消费 USE_STASHED_TICKET（推断） | 否（可选） |
| /rlv2/finishEvent | RoguelikeFinishEventRequest（空体） | RoguelikeFinishEventResponse（delta） | 11/11/1 | 已实现（WEAK） | 消费 GAME_INIT_GIFT / GAME_INIT_END / 残留 RECRUIT；进第 1 层并生成地图 | 是 |
| /rlv2/confirmPredict | RL03ConfirmPredict*（契约内部名 RoguelikeConfirmPredictRequest/Response，空体） | delta | 15/15/0 | 已实现 | 清 PREDICT（rogue_3 每层推进必发） | 是 |

### 1.2 移动、战斗与层推进（8 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/moveTo | RoguelikeMoveToRequest{to} | RoguelikeMoveToResponse（delta） | 51/51/1 | 已实现（WEAK） | 产生 SCENE / BATTLE_SHOP（SHOP 未观测）；落战斗节点不可用此接口 | 是 |
| /rlv2/moveAndBattleStart | RoguelikeStartBattleRequest{to?,stageId,squad}（客户端无 Response 类，用 DefaultStartBattleResponse；契约内部名 RoguelikeStartBattleResponse） | delta + 顶层 battleId | 56/56/1 | 已实现 | 移动并产生 BATTLE；目的地为空时在原地启动队首战斗 | 是 |
| /rlv2/battleFinish | RoguelikeFinishBattleRequest{data,battleLog,battleData} | RoguelikeFinishBattleResponse（: CommonFinishBattleResponse） | 56/56/1 | 已实现（WEAK） | 普通胜利产生 BATTLE_REWARD；boss/失败产生 GAME_SETTLE | 是 |
| /rlv2/finishBattleReward | 空体（契约内部名 RoguelikeFinishRewardRequest/Response；客户端无专类，死类 RoguelikeFinishNode* 无调用点） | delta | 51/51/1 | 已实现（WEAK） | 清 BATTLE_REWARD 回 WAIT_MOVE；2/51 样本清完转 DICE/PREDICT | 是（层末例外未实现） |
| /rlv2/gridZone/moveTo | RoguelikeStepMoveToRequest{route[]} | RoguelikeStepMoveToResponse（delta、pushMessage） | 0/0/0 | 已实现（步行与载具） | RL06 主题的移动路径（替代 /rlv2/moveTo） | 条件（仅 rogue_6） |
| /rlv2/gridZone/moveAndBattleStart | RoguelikeStepMoveToAndStartBattleRequest{route,stageId,squad} | RoguelikeStepMoveToAndStartBattleResponse（: DefaultStartBattleResponse）+ battleId、pushMessage | 0/0/0 | 已实现（WEAK） | RL06 移动并产生 BATTLE | 条件（仅 rogue_6） |
| /rlv2/gridZone/emptyStep | RoguelikeEmptyStepRequest（空体） | RoguelikeEmptyStepResponse（delta） | 0/0/0 | 已实现（WEAK） | 消耗 1 行动力，耗尽时检查回黑潭入口或生成追猎 | 条件（仅 rogue_6） |
| /rlv2/gridZone/readStepZero | RoguelikeReadStepZeroRequest（空体） | RoguelikeReadStepZeroResponse（delta） | 0/0/0 | 已实现（WEAK） | 确认行动力耗尽提示。普通区域初始化时清除提示标志，客户端 `CheckIsNeedShowStepZeroDialog` 在 `WAIT_MOVE` 直接读取该标志。 | 条件（仅 rogue_6） |

### 1.3 战斗奖励与商店（10 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/chooseBattleReward | RoguelikeSelectRewardRequest{index,sub} | RoguelikeSelectRewardResponse（delta） | 186/186/1 | 已实现（WEAK） | 消费 BATTLE_REWARD 的奖励组；招募券组会插入 RECRUIT | 是 |
| /rlv2/shopAction | RoguelikeShopActionRequest{buy[],recycle[],leave} | RoguelikeShopActionResponse（delta） | 0/0/0（2.7.71 路由；线上不再使用） | 已实现 | 2.7.71 商店统一入口（买/卖/离开） | 否（2.7.91 已拆分，见下两行） |
| /rlv2/buyGoods | RoguelikeShopActionRequest 同型（{select[],leave}） | RoguelikeShopActionResponse 同型（delta） | 36/36/1 | 未实现 | 购买商品（招募票/藏品/主动道具/探索工具） | 否（可选购买；离开必须下一行） |
| /rlv2/leaveShop | 空体 | delta | 10/10/1 | 未实现 | 清商店 pending；触发层推进（x>1 换层）或回起点 | 是（P0-3） |
| /rlv2/refreshShop | RoguelikeShopRefreshRequest（空体） | RoguelikeShopRefreshResponse（delta） | 8/8/1 | 未实现 | 刷新 goods | 否（可选） |
| /rlv2/shopBattleStart | RoguelikeShopBattleRequest（空体） | RoguelikeShopBattleResponse（delta） | 0/0/1 | 已实现（WEAK） | 商店打劫：BATTLE 前插并把商店冻结为战后零价拾取态 | 否（可选） |
| /rlv2/bankPut | RoguelikeBankInvestRequest（空体） | RoguelikeBankInvestResponse（delta） | 3/3/1 | 已实现（WEAK） | 银行存钱 | 否（可选） |
| /rlv2/bankWithdraw | RoguelikeBankWithdrawRequest（2.7.71 空体；旧版 count） | RoguelikeBankWithdrawResponse（delta） | 1/1/0 + r4 47 对 | 已实现（WEAK） | 银行取钱 | 否（可选） |
| /rlv2/confirmTraderReturn | RoguelikeTraderReturnRequest（空体） | RoguelikeTraderReturnResponse（delta） | 0/0/0 | 已实现（WEAK，无抓包） | 交易者/商店节点返回 | 条件（节点出现时） |

### 1.4 场景与节点交互（12 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/selectChoice | RoguelikeSelectChoiceRequest{choice} | RoguelikeSelectChoiceResponse（delta+items） | 89/89/1 | 已实现（WEAK） | 消费 SCENE / GAME_INIT_SUPPORT；战斗类 choice 插 BATTLE，事件类可链式生成 SCENE | 是 |
| /rlv2/diceChoice | RoguelikeDiceChoiceRequest{choice} | RoguelikeDiceChoiceResponse（delta） | 19/19/1 | 已实现（WEAK） | 消费 DICE（主题骰子/战斗判定） | 条件（DICE 出现时，实测 19 例） |
| /rlv2/sacrificeChoice | RoguelikeSacrificeRequest{choice,leave} | RoguelikeSacrificeResponse（delta、pushMessage） | 0/0/0 | 仅 rogue_6 零件 | 按实例交换零件或离开 | 条件（节点出现时） |
| /rlv2/expeditionChoice | RoguelikeExpeditionRequest{choice,leave} | RoguelikeExpeditionResponse（delta） | 2/2/1 | rogue_5/6 | 选择一名干员派遣、引烛、入卷或离开 | 条件 |
| /rlv2/game/confirmExpeditonReturn | RoguelikeExpedReturnRequest（空体） | RoguelikeExpedReturnResponse（delta） | 2/2/1 | 仅 rogue_6 | 确认下一层的归队结果 | 条件 |
| /rlv2/nodeMission/confirm | RoguelikeConfirmNodeMissionRequest（空体） | delta | 1/1/0 | 未实现 | 任务节点确认 | 条件 |
| /rlv2/nodeMission/giveUp | RoguelikeGiveUpNodeMissionRequest（空体） | delta | 0/0/0 | 未实现 | 放弃任务 | 否（可选） |
| /rlv2/nodeMission/closeTip | RoguelikeReadMissionTipRequest（空体） | delta | 1/1/0 | 未实现 | 关闭任务提示 | 否 |
| /rlv2/rerollNode | RoguelikeRollNodeRequest{nodeIndex} | RoguelikeRollNodeResponse（delta） | 0/0/0 | 已实现（rogue_4，WEAK） | 节点重抽；内容包 rollNodeData + 构想成本 | 条件（地图带 refresh 时） |
| /rlv2/upgradeNode | RoguelikeUpgradeNodeRequest{nodeType} | RoguelikeUpgradeNodeResponse（delta） | 5 份国服配对样本 | 已接入 | RL04 印象固化与加深 | 否（可选） |
| /rlv2/confirmZoneReward | RoguelikeZoneRewardRequest{itemType} | RoguelikeZoneRewardResponse（delta） | 2/2/0 | 已实现 | 区域奖励展示通知消费（不发奖） | 条件（zoneReward 界面出现时） |
| /rlv2/specialZone/leave | RoguelikeSpecialZoneLeaveRequest（空体） | delta | 0/0/0 | 已实现（WEAK） | 离开 rogue_3/4/5/6 特殊区 | 条件 |

### 1.5 结算与元流程（10 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/giveUpGame | RoguelikeTopicGiveUpGameRequest（空体） | RoguelikeTopicGiveUpGameResponse（delta + result:ok） | 4/4/1 | 已实现（WEAK） | 弃局；对局中应先产生并结算 GAME_SETTLE（本仓缺失） | 是（放弃流程） |
| /rlv2/gameSettle | 空体 | RoguelikeTopicGameSettleResponse（delta + 顶层 game,outer） | 6/6/1 | 未实现 | 消费 GAME_SETTLE，写 outer/record，清 current | 是（P0-2） |
| /rlv2/finishGame | 空体（客户端无专类） | delta | 0/0/0 | 未实现 | 结束主题/关闭结局（未观测） | 否 |
| /rlv2/battlePass/getReward | RoguelikeTopicBpGetRewardRequest{theme,rewards} | delta + items | 1/1/1 | 已实现 | 结算后领战令奖励 | 否（待验证是否阻断新开） |
| /rlv2/battlePass/buyReward | RoguelikeTopicBattlePassPurchaseRequest{theme,reward,cost} | delta + items | 0/0/0 | 已实现 | 购买战令奖励 | 否 |
| /rlv2/setSeed | {theme,activityId,seed}（类名未取证） | delta | 0/0/0 | 未实现 | 设置对局种子（每日种子/自选种子） | 否 |
| /rlv2/setPinned | RoguelikePinTopicRequest{id:string\|null} | RoguelikePinTopicResponse（delta） | 0/0/0 | 已实现（WEAK） | 设置/取消全局置顶主题 | 否 |
| /rlv2/normal/unlockBuff | RoguelikeTopicUnlockBuffRequest{theme,buff} | delta | 0/0/0 | 仅 rogue_6 | 点亮生命游戏节点 | 否 |
| /rlv2/normal/refreshMission | RoguelikeTopicRefreshMissionRequest{theme,index} | delta | 0/0/0 | 仅 rogue_6 | 刷新主题任务 | 否 |
| /rlv2/readEndingChange | RoguelikeReadEndingChangeRequest（空体） | RoguelikeReadEndingChangeResponse（delta） | 4/4/0 | 已实现（WEAK） | 清 chgEnding 并回 WAIT_MOVE | 否 |

### 1.6 主题专属（RL03-RL06，13 条）

| 路由 | 请求类 | 响应类（额外顶层） | 抓包 req/res/裸 | 本仓 | 触发的 pending / UI 动作 | 阻塞主循环 |
| --- | --- | --- | --- | --- | --- | --- |
| /rlv2/useTotem | RL03UseTotemRequest/Response | delta | 7/7/0 | 未实现 | 使用图腾（rogue_3） | 否（可选） |
| /rlv2/alchemy | RL04StartAlchemyRequest{fragmentIndex[],leave} | delta | 29 份国服配对样本 | 已接入 | 在 ALCHEMY 开始解读或离开 | 条件 |
| /rlv2/alchemyReward | RL04ClaimAlchemyRewardRequest{index} | delta | 24 份国服配对样本 | 已接入 | 领取 ALCHEMY_REWARD 后回到解读 | 条件 |
| /rlv2/loseFragment | RL04LoseFragmentRequest{fragmentIndex} | delta | 6 份国服配对样本 | 已接入 | 丢弃一缕思绪 | 否（可选） |
| /rlv2/useInspiration | RL04UseInspirationRequest{fragmentIndex} | delta | 7 份国服配对样本 | 已接入 | 激活一缕灵感 | 否（可选） |
| /rlv2/setTroopCarry | RL04SetFragmentCharRequest{troopCarry[]} | delta + 可选 pushMessage | 23 份国服配对样本 | 已接入 | 配置负荷干员 | 否（配置类） |
| /rlv2/copper/change | RoguelikeChangeCopperRequest/Response{index} | delta | 0/0/0 | 未实现 | 换通宝（产生 CHANGE_COPPER） | 否（可选） |
| /rlv2/copper/confirmDraw | RoguelikeConfirmDrawCopperRequest/Response（空体） | delta | 0/0/0 | 未实现 | 确认投币（消费 DRAW_COPPER） | 条件（投钱检定必确认） |
| /rlv2/copper/redraw | RoguelikeRedrawCopperRequest/Response（空体） | delta + copper[],divineEventId | 0/0/0 | 未实现 | 重投通宝（产生 DRAW_COPPER） | 否（可选） |
| /rlv2/copper/gild | RoguelikeGildRequest/Response{choice,leave} | delta | 0/0/0 | 未实现 | 镀通宝（产生 GILD_COPPER） | 否（可选） |
| /rlv2/scrap/changeVehicle | RoguelikeChangeVehicleRequest{scrapInstId,toWalk} | delta、pushMessage | 0/0/0 | 已实现 | 搭载加工品或切回步行 | 否（可选） |
| /rlv2/scrap/loseScrap | RoguelikeDiscardScrapRequest{instId} | delta、pushMessage | 0/0/0 | 已实现 | 丢弃零件；具备回收权限时在店内出售 | 否（可选） |
| /rlv2/scrap/identify | RoguelikeSeedIdentifyRequest{count} | delta、pushMessage、scrap[]、legacy[] | 0/0/0 | 已实现 | 秘境行商培育种子 | 否（可选） |

注：客户端还存在 RoguelikeCloseRecruitCharRequest/Response 两个类文件，但全仓无调用点、也无路由字面量——按死类处理，不计入 65 条。

## 2 pending 类型逐条（26 类，含 2.7.91 新增 PREDICT）

wire 上 pending 是数组，元素 {index,type,content}：index 为 e_<n> 全局事件创建计数（wire 无计数字段，服务端必须私有持久化），数组顺序即客户端处理顺序，同一响应里新事件排在前。type 是枚举名字符串（非数字）。

| wire type（enum 值） | content 键 / 结构 | 产生端点 | 消费端点（证据等级） | 抓包实例数 | 未实现阻塞什么 |
| --- | --- | --- | --- | --- | --- |
| GAME_INIT_MODE_RELIC(0) | initModeRelic{step,items[]} | createGame（模式/难度藏品） | 观测下一调用 finishEvent(1)；机制未定（B） | 2（旧口径）/1（本次口径） | 开局：本仓未发此 pending，若接入需 finishEvent 消费 |
| GAME_INIT_TEAM(1) | initTeam{step,chars,team} | createGame（预定义队伍） | 未观测；推测无需请求、finishEvent 自动消费（C） | 0 | 仅预定义/月队伍主题 |
| GAME_INIT_RELIC(2) | initRelic{step,items{dict}} | createGame | chooseInitialRelic（A，8 例） | 9-12 | 开局硬卡（本仓已实现） |
| GAME_INIT_GIFT(3) | initGift{step,items[]} | createGame（有开局赠礼的主题） | 无请求；finishEvent 自动入包并移除（B：slice1-behavior.md:193 参考实现 E.1） | 0 | 若服务端发而 finishEvent 不消费：客户端停在开局赠礼页 |
| GAME_INIT_SUPPORT(4) | initSupport{step,scene{id,choices}} | createGame（支援开局） | selectChoice（A，4 例） | 9 | 开局硬卡（本仓已实现） |
| GAME_INIT_SUPPORT_MULTI(5) | initSupportMulti{step,scene{id,choices,chance}} | 未观测（支援多选主题） | selectChoice（C 推断） | 0 | 该主题开局 |
| GAME_INIT_RECRUIT_SET(6) | initRecruitSet{step,option[]} | createGame | chooseInitialRecruitSet（A，8 例） | 21-26 | 开局硬卡（本仓已实现） |
| GAME_INIT_RECRUIT(7) | initRecruit{step,tickets[],showChar[],team} | createGame；chooseInitialRecruitSet 回写 tickets | activeRecruitTicket→recruitChar→finishEvent（A，22 例） | 73-95 | 开局硬卡；本仓当前就卡在这里（P0-1） |
| GAME_INIT_EXPLORE_TOOL(8) | initExploreTool{step,items{}} | createGame（深入调查主题） | chooseInitialExploreTool（B：rlv2-slice1-behavior.md:60） | 0 | 该主题开局 |
| GAME_INIT_END(9) | 无 content | 未观测 | finishEvent 自动消费（C） | 0 | 标记位，不影响 |
| RECRUIT(10) | recruit{ticket} | activeRecruitTicket；战斗奖励招募券组 | recruitChar（A，37 例）；可选 getTicketAssistList/recruitAssistChar/closeRecruitTicket | 59-98 | 招募界面卡死（P0-1） |
| BATTLE(11) | battle{state,chestCnt,goldTrapCnt,diceRoll,boxInfo,tmpChar,sanity,...} | moveAndBattleStart / gridZone/moveAndBattleStart / shopBattleStart / gridZone/readStepZero | battleFinish（A） | 35-59 | 战斗无法结算（本仓已实现） |
| BATTLE_REWARD(12) | battleReward{rewards[],earn{},show,state,isPerfect} | battleFinish（普通胜）；chooseBattleReward 可再产 | chooseBattleReward；finishBattleReward 清空；招募券组插 RECRUIT（A） | 168-293 | 战斗后卡在奖励页（本仓已实现，WEAK） |
| SCENE(13) | scene{id,choices{dict},choiceAdditional?} | moveTo / selectChoice 链 | selectChoice（A，41 例） | 43-95 | 移动后卡在场景页（本仓已实现，WEAK） |
| SHOP(14) | shop{ShopContent，与 battleShop 同构} | 未观测（参考实现按节点 type=8 生成） | shopAction；2.7.91 为 buyGoods/leaveShop/refreshShop（C） | 0 | rogue_1 类主题进店 |
| GAME_SETTLE(15) | {success,result{brief{},record{}},detailStr{},popReport{}} | battleFinish（boss 胜/失败）；giveUpGame（对局中） | gameSettle（A，4 例）；之后 battlePass/getReward | 4-6 | 结算页卡死、无法开新局（P0-2） |
| DICE(16) | dice{result{diceRoll,diceEventId,diceRuleGroupId},rerollCount,_history...} | 未观测（参考 battle.ts DICE 模块） | diceChoice（B） | 19 | 骰子判定界面卡死（主题机制） |
| SACRIFICE(17) | sacrifice{type,priceId,cost,_choiceId} | 未观测 | sacrificeChoice（B） | 0 | rogue_6 零件交换已接入；其它献祭类型未实现 |
| EXPEDITION(18) | expedition{_originEventIndex,_choiceId} | 未观测 | expeditionChoice（A，2 例）；game/confirmExpeditonReturn 归位 | 2 | 远征节点卡死 |
| BATTLE_SHOP(19) | battleShop{bank{...},id,goods[],canBattle,hasBoss,showRefresh,refreshCnt,...} | moveTo（落商店节点） | shopAction / buyGoods+leaveShop+refreshShop；shopBattleStart、bankPut/bankWithdraw、confirmTraderReturn（A） | 50-72 | 进商店即卡死（P0-3） |
| PREDICT(20) | predict{} | 层推进（rogue_3）；finishBattleReward 层末 2 例 | confirmPredict（A，15 例） | 15 | 层推进卡死（本仓已实现） |
| ALCHEMY(21) | alchemy{canAlchemy} | 未观测（rogue_4 节点） | alchemy（C） | 0 | rogue_4 炼金节点 |
| ALCHEMY_REWARD(22) | alchemyReward{items[],isSSR,isFail} | 未观测 | alchemyReward（B：modules/fragment.ts:266） | 0 | rogue_4 炼金奖励 |
| CHANGE_COPPER(23) | changeCopper{newCopper} | copper/change（B：modules/copper.ts:1051/1067） | 无请求/展示性（C） | 0 | rogue_5 换币展示 |
| DRAW_COPPER(24) | drawCopper{copper[],divineEventId,hitReason,exchangeInfo} | copper/redraw（B：modules/copper.ts:974） | copper/confirmDraw（B：rlv2-reference.md:92 路由表） | 0 | rogue_5 投钱检定 |
| USE_STASHED_TICKET(25) | useStashedTicket{count,recruitCostAdd} | 未观测 | useStashedTicket（C） | 0 | 存券使用流程 |
| GILD_COPPER(26) | gildCopper{type,cost,priceId} | copper/gild（B：modules/copper.ts:1026） | 无请求/展示性（C） | 0 | rogue_5 镀币展示 |

对账说明：enum 27 个非 NONE 值中，GAME_INIT_END 不携带 content（或仅 done 标记），其余 26 类各对应 Content 的一个 typed 字段；2.7.71 的 dump Content 有 25 个 typed 字段（缺 PREDICT），2.7.91 抓包补上 predict 字段，故口径为 26 类。抓包实测出现 14 类（BATTLE_REWARD、RECRUIT、GAME_INIT_RECRUIT、BATTLE_SHOP、SCENE、BATTLE、GAME_INIT_RECRUIT_SET、GAME_INIT_SUPPORT、GAME_INIT_RELIC、GAME_INIT_MODE_RELIC、GAME_SETTLE、PREDICT、DICE、EXPEDITION）；本报告另按首 pending→下一调用统计，13 类有强证据（见 §5）。


## 3 阻塞严重度：缺失端点如何让一局走不到结算

### 3.1 一局的最小请求链路（抓包实测的必经路径）

~~~text
createGame -> chooseInitialRelic -> chooseInitialRecruitSet -> activeRecruitTicket -> recruitChar x N
  -> finishEvent（进第 1 层） -> moveTo / moveAndBattleStart -> battleFinish
  -> chooseBattleReward x N -> [finishBattleReward] -> moveTo ...（逐层推进）
  -> 层末/战斗后：selectChoice / confirmPredict / finishBattleReward
  -> boss 战或失败：battleFinish 产生 GAME_SETTLE -> gameSettle -> battlePass/getReward -> createGame
对局中放弃：giveUpGame（应先产生并结算 GAME_SETTLE）
中途遇商店：moveTo 落 BATTLE_SHOP -> buyGoods/refreshShop/bankPut -> leaveShop -> 继续
~~~

本仓当前断点：第 4 步 activeRecruitTicket 未实现。choose_initial_recruit_set 已把 3 张 t_N 券写进 inventory.recruit（state=0，from=initial）并回写 GAME_INIT_RECRUIT.tickets（crates/dtnext-rules-rlv2/src/rlv2.rs:469-522），客户端必然调用 activeRecruitTicket；该路由未注册（未实现端点统一 404，crates/dtnext-net/src/server.rs:105-110），招募页面无法继续，连第 1 层都进不去。

### 3.2 严重度分级

| 级别 | 族 | 路由数 | 证据 | 缺了会怎样 |
| --- | --- | --- | --- | --- |
| P0-1 | 招募族：activeRecruitTicket、recruitChar、getTicketAssistList、recruitAssistChar、closeRecruitTicket、stashRecruitTicket、useStashedTicket | 7 | 抓包 init 链每次 run 必走；RECRUIT pending 59 实例；本仓已写券。其中 activeRecruitTicket/recruitChar 为硬卡，另 5 条同族一并实现 | 开局第 4 个请求即卡死；战斗奖励招募券也会在奖励流程中卡死 |
| P0-2 | gameSettle（并补齐 giveUpGame 对局中结算、battleFinish 的 GAME_SETTLE 真实 brief/record） | 1 | GAME_SETTLE 4-6 实例；失败分支与 boss 胜必产；docs/research/rlv2-game-settle.md §0/§1 | 失败/终战停在结算页；弃局后状态不干净，无法开下一局 |
| P0-3 | 商店族：buyGoods、leaveShop、shopAction（2.7.71 兼容别名）、refreshShop、shopBattleStart、bankPut、bankWithdraw、confirmTraderReturn | 8 | BATTLE_SHOP pending 50-72 实例；leaveShop 10 份请求 | 进商店即卡死，无法离开/换层；这是 moveTo 之后最常见的第二类 pending |
| P1-1 | finishBattleReward 层末分支（无新路由） | 0 | 51 样本中 2 例清奖励后立刻转 DICE/PREDICT，本仓 WEAK | 层末战斗后 pending 不空，地图不展开，客户端停在奖励层 |
| P1-2 | 地图交互族：diceChoice、sacrificeChoice、expeditionChoice、game/confirmExpeditonReturn、nodeMission/confirm+giveUp+closeTip、upgradeNode、specialZone/leave | 9 | DICE pending 19 例、EXPEDITION pending 2 例；nodeMission 有 2-4 份响应 | 出现对应节点/pending 时卡死；不出现时可继续 |
| P2-1 | 元流程：battlePass/getReward+buyReward、finishGame、setSeed、normal/unlockBuff、normal/refreshMission | 6 | battlePass 1 实例；其余未观测 | 不阻断对局，阻断元进度/领奖/换主题 |
| P2-2 | 主题专属：useTotem、alchemy+alchemyReward、loseFragment、useInspiration、setTroopCarry、copper/change+confirmDraw+redraw+gild、scrap/changeVehicle+loseScrap+identify、gridZone/moveTo+moveAndBattleStart+emptyStep+readStepZero | 17 | 多数 0 样本（C 级） | 只在对应主题（rogue_3/4/5/6）或深入调查主题中阻断 |

### 3.3 结论与「一局走不到结算」的准确表述

1. 本仓现在不是「走到结算缺端点」，而是连第 1 层都进不去：P0-1 的 activeRecruitTicket 是第一个缺口。
2. 补齐 P0-1 后，一局最短链路只还缺 P0-2（gameSettle）；普通层的 SCENE/BATTLE/BATTLE_REWARD 已有实现，但质量是 WEAK（初版语义、样本覆盖低）。
3. 只要该局经过商店节点（moveTo 实测 50 个 BATTLE_SHOP 实例、10 份商店样本），P0-3 就是第二个必卡点；商店不是可选支线，leaveShop 是离开该 pending 的唯一出口。
4. 层末战斗（P1-1）与骰子/节点事件（P1-2）是「出现即卡」的条件阻塞；实现顺序应把 P0 三族排在前面，否则任何一次完整试玩都会在 1-2 分钟内卡住。
5. P2 只在元流程/特定主题生效，可在 P0/P1 全绿后再做。

## 4 串行实现顺序建议

约束：每条路由都要同步改 contracts/endpoints.json、crates/dtnext-contract/src/generated.rs、crates/dtnext-net 的 Handler+分发、crates/dtnext-shard（WAL op 与 dispatch）、crates/dtnext-rules；这些文件被所有切片共用，且当前另有 rlv2 迷雾/交互端点调研任务在并行。必须串行、每片完成即跑 `cargo xtask contract --check` 与探针，再开下一片。WAL 下一个可用 op 为 226（persist.rs:1220-1244，当前最大 225）。

| 顺序 | 切片 | 路由 | 关键实现点 | 完成判据 |
| --- | --- | --- | --- | --- |
| S1 | 招募族 | 7 条（§3.2 P0-1） | ticket 状态机（state 0/1/2、list、result）、必须与 chooseInitialRecruitSet 的 t_N 对齐；getTicketAssistList/recruitAssistChar 可先返回空列表/400 保底；finishEvent 补 GAME_INIT_GIFT、残留 RECRUIT 的自动消费 | 新建对局能走完 3 次招募并进入 finishEvent→第 1 层；WAL 重放后 ticket 不重复发 |
| S2 | 结算 | gameSettle（1 条）+ giveUpGame 对局中分支 + battleFinish GAME_SETTLE 内容 | brief/record 从 pending.result 取；outer/record 写回（跨局）；current 清空；giveUp 对局中先生成 GAME_SETTLE 再走同一逻辑 | 失败局/弃局后 current 为 null、outer 有记录、可立即 createGame 新局 |
| S3 | 商店族 | 8 条（§3.2 P0-3） | 先定协议口径：2.7.91 客户端发 buyGoods/leaveShop，2.7.71 发 shopAction；建议同时注册 3 条（shopAction 作为兼容别名），内容共用 ShopContent 改写函数；leaveShop 触发层推进（x>1 换层） | moveTo 落商店→买/刷新/存钱→leaveShop→继续移动；重放不重复扣钱 |
| S4 | 层末奖励收尾 | 0 新路由（改 finishBattleReward） | 清 BATTLE_REWARD 后按样本分支转 DICE/PREDICT 或展开地图；补 map 展开/节点 fts | 层末清奖励后 pending 为空或转到正确下一 pending，地图更新 |
| S5 | 地图交互族 | 12 条（§3.2 P1-2） | 事件 pending 的 content 改写（choices 子集、奖励预 roll、DICE 判定）、节点任务/特殊区状态 | 对应节点出现时能结算并回 WAIT_MOVE |
| S6 | 元流程 | 7 条（§3.2 P2-1） | battlePass 领取/购买、种子、钉选、主题任务刷新；均不写 current.player | 结算后领奖、换主题、每日种子可用 |
| S7 | 主题专属 | 18 条（§3.2 P2-2） | RL03/RL04/RL05 模块与 RL06 gridZone/scrap 状态机；rogue_6 需同时覆盖 /rlv2/gridZone/* 与 /rlv2/moveTo 的分流 | 四个主题各自开局→移动→战斗→结算闭环 |

并行建议：S1 与 S2 不共用 rules 文件（建议 S1 落 rlv2_recruit.rs、S2 落 rlv2_settle.rs，rlv2.rs 只加薄分发），可两人并行；S3 起再串行。contract 与 generated 文件必须单片独占修改。


## 5 证据与方法

### 5.1 来源

| 证据 | 位置 | 用途 |
| --- | --- | --- |
| 客户端路由常量 | D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/Torappu.Network/ServiceCode.cs:848-962（37+2 条）；同文件在 reference/arknights-2.7.71-csharp/Assembly-CSharp 下也有一份，可交叉复核 | 路由名与大小写基准 |
| 客户端服务类 | 同目录 Torappu.UI.RoguelikeTopic/RoguelikeTopicService.cs:9-30（9 条）、Torappu.UI.Roguelike/RL06Service.cs（7 条）、RL05Service.cs（3 条）、RL04Service.cs（5 条）、RL03Service.cs（2 条） | 补齐 63 条路由全集 |
| 请求/响应类 | 同目录 Torappu/Roguelike*Request.cs、*Response.cs（59 Req + 57 Res，含 2 个死类）；reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu 下有同名文件可复核 | 字段与响应基类 |
| pending 枚举 | D:/develop/DoctorateTs/reference/Arknights_timer/Ark_data/Il2CppDumper_current/dump.cs:143124-143156（enum）、:143734-143770（Content 字段）、:143159-:143696（各 content 子类） | 26 类口径与 content 结构 |
| 抓包 | D:/develop/DoctorateTs/reference/tmp 下 1599 个含 rlv2 的 json（1597 个可归到 32 条路由，另 2 个为 rlv2/request_rlv2 残片） | 份数、pending 分布、首 pending→下一调用链 |
| 契约 | contracts/endpoints.json（322 条，rlv2 12 条）；crates/dtnext-contract/src/generated.rs:918-929（Endpoint）、:1294-1332（ServiceCode 39 条） | 本仓状态与类型名 |
| 本仓源码 | crates/dtnext-rules-rlv2/src/rlv2.rs:85/293/427/532/563/643/719/956/1666/3582/3681/4045；crates/dtnext-shard/src/persist.rs:1220-1244（WAL op 214-225）；crates/dtnext-net/src/server.rs:105-110（未实现端点统一 404）；crates/dtnext-contract/src/generated.rs:459-482（Handler::Rlv2* 12 个变体） | 已实现行号、下一条 WAL op、缺路由行为 |
| 既有文档 | docs/audit/rlv2.md、docs/research/rlv2-reference.md、rlv2-combat-loop.md、rlv2-move-scene.md、rlv2-game-settle.md、rlv2-battle-reward.md、rlv2-slice1-behavior.md | 状态机、pending 形状、参考实现语义 |

### 5.2 统计方法

1. 路由全集：对 client-src 全量 grep 字符串字面量 rlv2/，去重后得 63 条（含 5 条无前导斜杠的旧写法）；标题按 ServiceCode/Topic/RL03-RL06 六个文件分组。线上 2.7.91 的 buyGoods/leaveShop 只出现在抓包请求体形状与路由名中（2.7.71 客户端与 dump 均无这两个字面量），故单列为版本漂移。
2. 抓包份数：全库 4257 个 json 中 1599 个文件名含 rlv2（另有 2 个残片 rlv2、request_rlv2 无法归路由，已排除）。按最长路由名匹配文件名（rlv2_<route>requestN、rlv2_<route>_res_N、rlv2_<route>.json 三种命名）归并；文件名余段含 request 记 req、含 _res_/response 记 res、其余记裸。因此 req/res 基本成对（每份请求对应一份响应），表中三列是文件计数，不是会话数或玩家比例。
3. pending 分布：解析所有响应文件（部分文件是 double-encoded，需要 JSON.parse 两次），取 playerDataDelta.modified.rlv2.current.player.pending 数组，统计 type 实例数。口径一（docs/research/rlv2-combat-loop.md:286）为 787 响应/803 pending、14 类；本次整理口径为 13 类（差异来自对响应文件解析覆盖的子集，两套数字都保留，不强行合并）。
4. 首 pending→下一调用：对每个响应取 pending[0].type，按文件名序号找紧随其后的请求文件，统计配对次数；本文引用 n≥1 的配对（如 SCENE→selectChoice 41、BATTLE_REWARD→chooseBattleReward 110、BATTLE_SHOP→buyGoods 26）。这是「消费端点」的主要 A 级证据；未观测类型只能按参考实现/命名推断（B/C）。
5. 本仓状态：以 contracts/endpoints.json 的 state=implemented 与 generated.rs 的 Handler 枚举为准，并逐条核对 net 分发与 rules 入口；「已实现（WEAK）」沿用 docs/audit/rlv2.md 的判定（12 条中 OK 3 / WEAK 9）。

### 5.3 证据分级

| 等级 | 含义 | 本报告例子 |
| --- | --- | --- |
| A | 抓包直接观测或源码逐行可核对 | 65 条路由名；12 条已实现；pending 分布；首 pending→下一调用配对；本仓当前断点 |
| B | 参考实现/既有文档结论，与抓包不冲突 | GAME_INIT_GIFT 由 finishEvent 自动消费（slice1-behavior.md:193）；DRAW_COPPER 由 copper/redraw 产生（modules/copper.ts:974）；DICE→diceChoice |
| C | 按命名/枚举/客户端类推断，未实测 | SHOP 的消费端点；USE_STASHED_TICKET/GILD_COPPER/CHANGE_COPPER 的消费；多数主题专属路由的 pending 关系 |

### 5.4 已知局限（重要）

1. 抓包全部来自客户端侧：只有请求/响应文件，没有服务端日志与时间戳；「份数」是文件数，不能当调用次数或玩家比例。
2. 版本双轨：客户端字面量来自 2.7.71（dump 同版本），商店请求形状来自线上 2.7.91 抓包；shopAction 与 buyGoods/leaveShop 的关系已在 §1.3 标出，实施时建议三路由共存。
3. 未观测不等于不存在：65 条中 33 条 0 样本（多为主题专属/元流程），其 pending 与消费关系只能按参考实现推断；PREDICT 在 2.7.71 dump 的 Content 无字段，说明客户端类型也会随版本增删。
4. pending 实例数有两套口径（803/14 类 与 本次 13 类），差异来自语料子集；文档引用时保留两套数字，不强行合并。
5. 服务端行为未测：本报告只做静态端点/pending 映射，未启动服务验证 404 后客户端实际表现（「卡死」是按客户端流程推断的强结论，但未做端到端复现）。

### 5.5 附录 A：pending 枚举值（dump.cs:143124-143156）

~~~text
NONE=-1, GAME_INIT_MODE_RELIC=0, GAME_INIT_TEAM=1, GAME_INIT_RELIC=2, GAME_INIT_GIFT=3,
GAME_INIT_SUPPORT=4, GAME_INIT_SUPPORT_MULTI=5, GAME_INIT_RECRUIT_SET=6, GAME_INIT_RECRUIT=7,
GAME_INIT_EXPLORE_TOOL=8, GAME_INIT_END=9, RECRUIT=10, BATTLE=11, BATTLE_REWARD=12, SCENE=13,
SHOP=14, GAME_SETTLE=15, DICE=16, SACRIFICE=17, EXPEDITION=18, BATTLE_SHOP=19, PREDICT=20,
ALCHEMY=21, ALCHEMY_REWARD=22, CHANGE_COPPER=23, DRAW_COPPER=24, USE_STASHED_TICKET=25, GILD_COPPER=26
~~~

### 5.6 附录 B：63 条路由的来源分组

| 来源 | 数量 | 路由 |
| --- | --- | --- |
| ServiceCode.cs | 37（+2 legacy） | chooseInitialRelic, chooseInitialRecruitSet, chooseInitialExploreTool, moveTo, finishBattleReward, shopAction, bankPut, bankWithdraw, chooseBattleReward, selectChoice, nodeMission/confirm, nodeMission/giveUp, nodeMission/closeTip, activeRecruitTicket, closeRecruitTicket, recruitChar, readEndingChange, rerollNode, upgradeNode, getTicketAssistList, recruitAssistChar, moveAndBattleStart, battleFinish, finishEvent, diceChoice, sacrificeChoice, copper/gild, expeditionChoice, game/confirmExpeditonReturn, shopBattleStart, refreshShop, setPinned, confirmZoneReward, confirmTraderReturn, useStashedTicket, stashRecruitTicket, specialZone/leave（另 legacy: roguelike/chooseInitialScene, roguelike/upgradeChar） |
| RoguelikeTopicService.cs | 9 | createGame, finishGame, giveUpGame, normal/unlockBuff, gameSettle, normal/refreshMission, battlePass/getReward, battlePass/buyReward, setSeed |
| RL06Service.cs | 7 | scrap/changeVehicle, gridZone/emptyStep, gridZone/moveTo, gridZone/moveAndBattleStart, scrap/loseScrap, gridZone/readStepZero, scrap/identify |
| RL05Service.cs | 3 | copper/redraw, copper/change, copper/confirmDraw |
| RL04Service.cs | 5 | loseFragment, useInspiration, setTroopCarry, alchemy, alchemyReward |
| RL03Service.cs | 2 | useTotem, confirmPredict |
| 2.7.91 线上新增 | 2 | buyGoods, leaveShop |

### 5.7 附录 C：与本报告相关的既有结论索引

- 12 条已实现路由的判定与行号：docs/audit/rlv2.md（9-45 行）。
- 状态机（NONE/INIT/PENDING/WAIT_MOVE）与逐路由迁移：docs/research/rlv2-combat-loop.md §1.3。
- moveTo 只产 SCENE/BATTLE_SHOP、层推进判据、BATTLE_SHOP 生成规则：docs/research/rlv2-move-scene.md §0/§2/§3/§4。
- GAME_SETTLE 形状、gameSettle 响应与接入建议：docs/research/rlv2-game-settle.md §0/§1/§9。
- 参考实现 64 路由、已实现 24 条的事实表：docs/research/rlv2-reference.md §3。
- 初始招募券生成、finishEvent 初始分支消费顺序：docs/research/rlv2-slice1-behavior.md §D/§E。
