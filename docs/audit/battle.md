# battle / quest / 活动结算族 语义对齐审计（battle.md）

> 审计人：arkbattle-research（task-32）；范围：76 条 implemented 路由（quest 13 / campaignV2 5 / activity 13 / rune 2 / trainingGround 2 / tower 12 / crisis 11 / crisisV2 7 / recalRune 3 / vecBreakV2 1 / templateTrap / performanceStory / survey / general+auth server_time / admin 2）。
> 判据优先级：内容包 data/pkg/7b477e… 表值 > PRTS Wiki > 参考实现（D:/develop/DoctorateTs，只作线索）。判定档：OK / WEAK / DEV / BUG / MISSING。
> 实现路径缩写：NET=`crates/dtnext-net/src/server.rs`，SHARD=`crates/dtnext-shard/src/lib.rs`，RULES=`crates/dtnext-rules/src/`。

> 近期复核：`/campaignV2` 五路由已于 2026-11-16 重新检查、修复并完成原生网络及新旧 WAL 验证，见[专项报告](campaignV2-2026-11-16.md)。本文件全族统计与历史切片记录保留；下列五行说明已更新，最终 CostAp 定向验证及环境收尾见专项报告。
> 2026-11-26 已实现两期视相博物馆和阵地足球锦标。本报告中 `/activity/arcade/*` 和 `/activity/football/*` 的判定对应原有桩端点。现行流程见[限时活动](../design.md#限时活动)及[阵地足球锦标](../design.md#阵地足球锦标)。

## 一、结论先行

统计：**OK 43 / WEAK 25 / DEV 0 / BUG 0 / MISSING 8**（表见 §二，按逐行判定重算；2026-11-17 `/rune/battleStart` WEAK→OK（退役入口明确拒绝），`battleFinish` 保留 MISSING（历史计分无内容依据），见[本轮报告](rune-2026-11-17.md)；第一百六十二切片取证把 `/rune/battleFinish` DEV→MISSING（数据源不存在：内容包 63 表无 `rune_table`、`stage_table.RuneStageGroups` 空、真实档/官服档无 `rune` 分区、客户端 `PlayerData` 无 Rune 字段，`/rune` 为退役模式）；第一百六十轮对账把 `/recalRune/battleFinish` DEV→OK（坏 data 已 400、`completeState==3` 才计分、hp 落盘、重放同口径）、`/crisisV2/battleFinish` DEV→WEAK（战报通关校验与计分已在位，残留 `commentNew/Old` 恒空与 battleLog 不参与）；第一百零六切片修 tower DEV #7/#8，第一百零七切片修 battleStart 开局条件/理智保护期/战力提示并把 unlockStageFog 关为「协议边界」：OK 35→37、WEAK 28→27、MISSING 8→7；第一百三十六切片修 changeBuffList 校验对象：OK 37→38、WEAK 27→26；第一百四十六切片为危机 V1 兑奖/商店取证（维持 MISSING）并修复 V2 confirmMissions 重复发币；第一百五十三切片实现战斗掉落并把 `/quest/battleFinish` WEAK→OK、`/campaignV2/battleFinish` DEV→OK；`/quest/saveBattleReplay` BUG-1 复核为已修（判定陈旧））。真正影响官服语义的是结算内核与"奖励/进度/事件"三层，逐层结论如下：

1. **战斗结算内核基本正确，但只结算"金币+经验+首通"**。AP 开战即扣、失败返还（上限 apCharged）、演习不扣 AP、exp/gold 星级系数（3 星 1.2 / 2 星 1.0）、干员信赖、剿灭合成玉、悖论模拟 addon、任务进度均已实现（RULES/battle.rs:603-992）。**缺整块：概率掉落 dropReward、区域掉落、家具掉落、assist 助战结算**——响应 rewards/additionalRewards/unusualRewards/furnitureRewards 恒空（NET 传 `b"[]"`，SHARD:8542-8556）。这是本族最大 DEV（经济/养成偏差）。
2. **解锁链**（第九十二切片已修）：battleStart 原先把 `CompleteState` 枚举原值当 state 下限（数值上恰好正确，但缺注释与 FAIL 处理），battleFinish 的 unlockStages 恒空。现已按 `PlayerBattleRank` 枚举（PASS=2/COMPLETE=3）校验 + 锚点式解锁链扫描并回传 unlockStages（quest/campaignV2/rune/charBuild/vecBreak 五条标准结算）。**参考实现 `requiredStateOf`（PASS→1/COMPLETE→2）是错的**：PRTS 1-2 写「2星通关 1-1」= PASS(2)，且其「满配存档零违约」验证无区分度。第一百零七切片补齐 `stageStartConds`（8-16/14-19 需精英二阿米娅，按 `IsNotPass` 只在未通关时校验）、`apProtectZoneInfo`（新主线开放期理智保护，回 `isApProtect/inApProtectPeriod`）与 `notifyPowerScoreNotEnoughIfFailed`；仍未实现：`unlockStagesObject`、无条件关卡播种（有意不做）。
3. **任务/勋章"事件总线"不存在**：只有 battleFinish 直接调用 `mission::on_battle_win`（RULES/battle.rs:989）；无 CompleteStage/CompleteStageAnyType 等事件派发，勋章除 sp_char 干员密录外无任何发放来源（RULES/medal.rs 只有领奖）。参考实现 emit 十余种战斗事件（battle.ts:1009-1027、crisis-v1.ts:265-274、crisis-v2.ts:264-284）。MISSING（全族通病）。
4. **首通奖励只在 3 星（completeState=3）或 4 星（=4）发放**；2 星首次通关 first_clear=false → 无首通奖励（RULES/battle.rs:817 附近 first_clear 判定）。官服口径待证（Wiki 待查），参考实现亦只按 completeState>=2 结算但不发首通；需与「首次通关」定义核对。DEV 待证。
5. **战斗回放写档缺 hasBattleReplay 标记**：saveBattleReplay 只写 `dnExt.battle.replays[stageId]`（RULES/battle.rs:1110-1145），从不置 `dungeon.stages[stageId].hasBattleReplay=1`（全仓 grep 无写入），客户端"回放"入口可能不显示。BUG（候选，需客户端验证）。
6. **故事关结算可被任意关卡刷奖励**：finishStoryStage 仅查 stage 存在于 stage_table，随后 state=3 并发放 `SixStarDisplayRewardList`（RULES/quest.rs），不校验是否 st_ 剧情关；unlockStages 恒空。DEV。
7. **unlockStageFog 是协议边界（第一百零七切片改判 OK）**：客户端 CS 的 `UnlockStageFogResponse` 只有构造器、无任何字段（继承 `PlayerDeltaResponse`，见 D:/develop/DoctorateTs/docs/cs-annotations/types/Torappu-协议与数据-字段类型契约.md:15775-15778），`PlayerDungeon` 也无迷雾持久字段——迷雾是客户端本地状态，服务端无可落档字段；参考实现（DoctorateTs `quest/routes.ts:231-236`、opendoctoratepy `server/quest.py:421-422`）同为 no-op。故 NET:2632-2640 的空增量即正确行为，不是缺失。
8. **危机合约 V1 兑奖三端点不发奖**：challengeRewardTask/Point/All 只把 rts/-1 改 now，items 恒空（RULES/crisis.rs:446-539）；商店 getGoodList 恒空、buyGoods 只记购买不扣币不发货（crisis.rs:407-428）。MISSING（进度与奖励缺失，无经济风险）。
9. **危机合约 V2 battleFinish 忽略战报**：请求体 `battleLog:string` 被丢弃（NET:3968-3982 解析后不取字段），不校验通关/completeState，score 仅由 battleStart 存的 runeSlots + data/crisisV2/cc1.json 静态 map 计算；响应 runeCount 回 `[0,0]`、commentNew/commentOld 恒空（SHARD:7674-7686）。DEV。
10. **小游戏计分缺整块**：football battleFinish 固定回 0 分（result=0, enemyScore/selfScore 传 0，SHARD:9001-9024），不写 activity 分数、不发里程碑奖励；且内容包 activity_table 的 Activity 容器中 **TypeActFootballData 不存在**（探针），足球活动静态数据缺失 → 无法按数据结算。MISSING（需先补数据源）。arcade battleFinish 仅空 delta（契约也只有 playerDataDelta，WEAK）。
11. **重构符文可空提交通关**：recalRune battleFinish 在 data 为空/解密失败时按 completeState=3 处理（RULES/recal_rune.rs:13 文档与 460-496 实现），不校验实际战果。DEV（可刷 record/奖章分）。
12. **剿灭周上限 1800 为硬编码默认值**（RULES/campaign.rs:39），内容包无该字段（探针 campaign_table 只有 Campaigns/BreakLadders/CampaignMissions）；需以官服存档/参考实现常量核对。

## 二、全族 76 路由快速判定表

> "权威依据"列：数据表=内容包字段；契约=contracts/endpoints.json response_layout；参考=DoctorateTs 文件。实现位置只给主入口。

### quest（13）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /quest/battleStart | stage_table.Stages/StageStartConds/ApProtectZoneInfo | NET:4248；RULES/battle.rs | OK | 解锁条件按枚举口径校验（第九十二切片）；开局条件 `stageStartConds`（requireChars/evolvePhase + `IsNotPass`）、`apProtectZoneInfo` 时段、`notifyPowerScoreNotEnoughIfFailed` 已实现（第一百零七切片）；未知关卡直接 result=1（参考容错回 0，有意更严） |
| /quest/battleFinish | 契约 14 字段；battle.ts:820-1055 | NET:4266；RULES/battle.rs | OK | 第一百五十三切片：四类掉落按 DisplayDetailRewards 结算（dt2/3/4 + FURN）并写 WAL 重放；alert/pryResult 恒空（无抓包证据，结构完整）；unlockStages 锚点式已实现（第九十二切片）；其余核心正确 |
| /quest/getAssistList | 普通、星标列表及刷新时刻 | NET assist_routes.rs | OK（本地） | 排除本人及同编队干员，按职业及实际助战槽筛选，读取内容包的展示上限；保留非好友原练度，不回填非原生的固定战力。刷新冷却数值为本服策略，见下文。 |
| /quest/unlockStageFog | 契约仅 delta；`StageFogInfo` | [多索雷斯假日](../design.md#限时活动) | OK | 多索雷斯 DH-S 校验相片道具和前置关卡，解锁写入 `dungeon.stages`。其他关卡沿用空 delta。 |
| /quest/unlockHideStage | stage_table 存在性 | RULES/quest.rs | OK | 写 dungeon.hideStages[id].unlock=1 |
| /quest/finishStoryStage | 契约 rewards/unlockStages | RULES/quest.rs | WEAK | 仍不校验剧情关身份；unlockStages 已实现（第九十二切片） |
| /quest/getCowLevelReward | StageTable.S_extraInfo[0] | RULES/quest.rs | WEAK | 固定取第 0 组，多期数据可能错组；幂等 OK |
| /quest/getMainlineRecordRewards | zone_table.ZoneRecordGroupedData | RULES/quest.rs | WEAK | 条件为 BindStageId 全部 state>=1，官服口径待证 |
| /quest/getMainlineCache | 契约 items | RULES/quest.rs | OK | 发完清空；脏条目静默跳过 |
| /quest/saveBattleReplay | 契约仅 delta；参考同样只存 | RULES/battle.rs:1837-1875 | OK | 第一百五十五轮复核（判定陈旧）：live 与 WAL 重放均置 `hasBattleReplay=1`，`getBattleReplay` 可回读 |
| /quest/getBattleReplay | 契约 battleReplay | RULES/battle.rs:1124 | OK | 缺省空串 |
| /quest/squadFormation | 契约 slots | RULES/quest.rs | OK | 校验 squad/干员实例存在并归一化 |
| /quest/changeSquadName | 契约 name | RULES/quest.rs | OK | 幂等写 |

### campaignV2（5）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /campaignV2/battleStart | 官方开放时间表／主线前置；原生契约 | NET `CampaignV2BattleStart`；RULES `campaign_battle_start` | WEAK | 2026-11-16：校验常驻／轮换／训练身份与开放条件，凭证绑定剿灭域及阶段类型；原生开战覆盖三种模式，旧判定档保留，详见专项报告 |
| /campaignV2/battleFinish | CampaignData.DropGains／GainLadders；原生响应 | RULES `campaign_battle_finish`；SHARD | OK | 2026-11-16：按官方阶梯结算玉／金币／经验／信赖与 AP；训练无玉，扫荡授权独立；拒绝跨域凭证、非法 rank 与越界击杀，补齐 fee 前后值及奖励响应；随机浮动仍待官服证据 |
| /campaignV2/battleSweep | GainLadders；sweepMaxKills；EXTERMINATION_AGENT | RULES `campaign::battle_sweep` | WEAK | 2026-11-16：扫荡纪录、开放前置、卡实例／有效期、周剩额与 AP 先校验；按收益档和 AP 返还结算，拒绝不写档；补净耗 AP 的 CostAp 事件，最低封顶档细节仍属推断 |
| /campaignV2/getBreakReward | Campaigns.BreakLadders；CampaignFeeViewModel | RULES `campaign::break_reward` | OK | 2026-11-16：重复 index 去重、重领幂等；BreakFeeAdd 增加周上限，不增本周已获量、不即时发玉；初始上限按官方 1200 |
| /campaignV2/getExMissionReward | 当前轮换记录；CampaignMissions.Param[0]/[1] | RULES `campaign::ex_mission_reward` | OK | 2026-11-16：仅用当前轮换刷新 0/1/2 状态；Param 为常规／小型门槛，领取增加周上限；实际包无小型图，第二阈值运行分支未验证 |

### tower（12）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /tower/createGame | climb_tower_table.Towers | RULES/tower.rs:580 | OK | 状态机 + 校验 |
| /tower/initGodCard | Towers | RULES/tower.rs:619 | OK | 神卡合法性校验 |
| /tower/initGame | Towers/DetailConst | RULES/tower.rs:636 | OK | — |
| /tower/initCard | Cards/Equip | RULES/tower.rs:669 | OK | 编队卡校验 |
| /tower/battleStart | 对局层数据 | RULES/tower.rs:758 | OK | 校验 STANDBY/层坐标，写 pending |
| /tower/battleFinish | 契约 drop/isNewRecord/trap/reward | RULES/tower.rs:777-871 | OK | 第一百零六切片：drop 累计层报酬、isNewRecord 比 best/hardBest、reward 区间与 trap 均已回；offer/show 恒空（客户端不消费，见 DEV-7） |
| /tower/recruit | DetailConst.charRecruitTimes=2 | RULES/tower.rs:1009 | OK | 显式轮次，修参考实现只增不减 |
| /tower/chooseSubGodCard | detailConst | RULES/tower.rs:1059 | OK | 幂等 |
| /tower/settleGame | 契约 ts | RULES/tower.rs:1095-1207 | WEAK | 结算时合并领层奖（幂等）+ 第一百零六切片按本期额度入库 tally、第一百五十二切片改「已入库累计」口径（`take=min(pending, limit-used)`），失败也清空对局（参考语义） |
| /tower/layerReward | 契约 items | RULES/tower.rs:1210-1282 | OK | 只允许已通关层或 best 内层 |
| /tower/seasonMissonsAward | MissionData/MissionGroup | RULES/tower.rs:1285-1319 | OK | 达标才发、hasRecv 幂等 |
| /tower/sweepGame | canSweep/canSweepHard；SweepCostCount | RULES/tower.rs:1322-1393 | OK | 第一百零六切片：扫荡报酬按周期额度入库（原先不入库）、第一百五十二切片改累计口径封顶；itemId 缺省不扣扫荡费保留「代理卡」语义（官方无对应卡池，见 DEV-8） |

### crisis（11）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /crisis/getInfo | data/crisis/cc*.json + crisis_table | RULES/crisis.rs:283 | OK | 每次克隆只读数据，不污染缓存 |
| /crisis/battleStart | stageRune points | RULES/crisis.rs:312-347 | WEAK | battleId/sign/signStr 硬编码常量（SHARD:7379,7414-7416） |
| /crisis/battleFinish | 契约 result/score/updateInfo | RULES/crisis.rs:350-400 | WEAK | 请求体无字段（契约 body={}），score 来自 start；updateInfo 只回 point before/after |
| /crisis/getGoodList | 契约三空列表 | RULES/crisis.rs:407-409 | WEAK | 无商品定义表，恒空商店 |
| /crisis/buyGoods | 契约 items | RULES/crisis.rs:412-428 | MISSING | 只记购买计数，不扣币不发奖；**根因是数据侧**：商品价格/物品定义由官服 live-ops 的 `/crisis/getGoodList`（permanent/season 列表）下发，客户端包与 4 个官方历史版本的 activity_table/crisis_table/shop_client_table 全 0 命中（第一百五十八切片取证 `tmp/s158/NOTES.md`），硬编即发明数值 |
| /crisis/challengeRewardTask | 契约 items | RULES/crisis.rs:446-473 | MISSING | 只写 rts，不发奖励；同属数据侧：任务奖励定义由 live-ops 的 `/crisis/getInfo.stageChallengeInfo` 下发，包内无数据源（第一百五十八切片） |
| /crisis/challengeRewardPoint | 契约 items | RULES/crisis.rs:476-506 | MISSING | 只写 pointList，不发奖励；积分档奖励定义由 live-ops 的 `/crisis/getInfo.stagePointLevelInfo` 下发，包内无数据源（第一百五十八切片） |
| /crisis/challengeRewardAll | 契约 items | RULES/crisis.rs:509-539 | MISSING | 只写时间戳，不发奖励；同上，属 live-ops 数据缺失（第一百五十八切片），官服档 4 季 task/point 全 -1、`current=""` 无在季样本 |
| /crisis/getAllItems | 契约 shop/box | RULES/crisis.rs:542 | OK | 只读投影 |
| /crisis/unlockMapRank | 契约 delta | RULES/crisis.rs:551 | OK | 写 confirmed=1 |
| /crisis/unlockRune | 契约 delta | RULES/crisis.rs:574 | OK | rune=3 幂等 |

### crisisV2（7）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /crisisV2/getInfo | crisis_v2_table + data/crisisV2/cc*.json | RULES/crisis.rs:862 | OK | 补齐赛季记录，脏才落 WAL |
| /crisisV2/battleStart | mapDetailDataMap | RULES/crisis.rs:882 | OK | 校验地图/赛季并落 pending |
| /crisisV2/battleFinish | 契约 12 字段；battleLog | RULES/crisis.rs:916-1090 | WEAK | 第一百六十轮复核（旧判定部分陈旧）：已按 `data`（AES 战报）解 `completeState`，`>=3` 才计分、缺/坏 data 400 且不消费 pending；`runeCount` 现为 `[n,n]`（本局 rune 非空数）；WAL 重放同口径。残留：`commentNew/Old` 恒空（需 `battleData.stats` + `commentDataMap` 逐条件映射，无可靠源）、`battleLog` 仅记长度不参与计分 |
| /crisisV2/getSnapshot | 契约 simple/detail | RULES/crisis.rs:1072 | WEAK | 恒空对象（参考同） |
| /crisisV2/getGoodList | 契约三列表 | RULES/crisis.rs:1077 | MISSING | 恒空商店 |
| /crisisV2/confirmMissions | mapDetailDataMap 奖励节点 | RULES/crisis.rs:1158-1316 | OK | 挑战/RUNE包/TREASURE 状态机 + 发奖 + V2 商店币入 shop.coin |
| /crisisV2/buyGood | 契约 items | RULES/crisis.rs:1082 | MISSING | 只记购买 |

### recalRune（3）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /recalRune/battleStart | crisis_v2_table.RecalRuneData | RULES/recal_rune.rs:353 | OK | 校验季/关并落 pending |
| /recalRune/battleFinish | 契约 9 字段 | RULES/recal_rune.rs:406-495 | OK | 第一百六十轮复核（旧判定陈旧）：坏/缺 `data` 已 400 拒绝，`completeState==3` 才计分，hp 有落盘，record 单调严格，WAL 重放同口径 |
| /recalRune/gainSeasonReward | RecalRuneData 奖励 | RULES/recal_rune.rs:498-573 | OK | 奖章门槛 + 幂等 + grant_rewards |

### rune（2，符文活动）
| /rune/battleStart | PRTS 2019 重建目录；原生 Rune DTO | NET→RULES/rune.rs | OK | 默认关闭；显式归档日启用，校验 1-10、当日地图和选约，独立凭证且无理智消耗；见[报告](rune-restore-2026-11-17.md) |
| /rune/battleFinish | 原生 score 显示与 to>from；归档本期最高分 | RULES/rune.rs | MISSING | 归档 AES 校验、计分和进度保存已恢复；原始 ID／效果、奖励与客户端内容仍缺。新 op270，旧201重放保留；见[报告](rune-restore-2026-11-17.md) |

### trainingGround（2）
| /trainingGround/battleStart | story_review_meta_table.TrainingCampData.StageData | RULES/training_ground.rs:207 | OK | ch_1..ch_7 收录校验；奖励 4003×200 已探针确认 |
| /trainingGround/battleFinish | Consts.RewardItem | RULES/training_ground.rs:239 | WEAK | 只认凭证不解析战报（context-only，对齐参考）；首通幂等 |

### activity（13）
| 路由 | 权威依据 | 实现 | 判定 | 说明 |
|---|---|---|---|---|
| /activity/getChainLogInReward | open_server_table.Schedule/DataMap | RULES/open_server.rs:292 | OK | 惰性日刷新，reward 回单条对象（契约） |
| /activity/getChainLogInFinalRewards | 同上 | RULES/open_server.rs:323 | OK | 终奖数组 |
| /activity/getOpenServerCheckInReward | 同上 | RULES/open_server.rs:350 | OK | 累计签到 14 档 |
| /activity/arcade/battleStart | 契约开战 7 字段 | SHARD:8882-8897 | WEAK | 最小开战骨架，不落档；无计分上下文 |
| /activity/arcade/battleFinish | 契约仅 playerDataDelta | SHARD:8995-8998 | WEAK | 空 delta（契约无字段，合规但无小游戏结算） |
| /activity/football/battleStart | 契约开战 7 字段 | SHARD:8900-8944 | WEAK | 走 mini_battle_start，关卡不在 stage_table 时仅最小骨架 |
| /activity/football/battleFinish | 契约 enemyScore/selfScore/isNewRecord/milestone* | SHARD:9001-9024 | MISSING | 固定 0 分、不写档不发奖；activity_table 无 TypeActFootballData |
| /activity/vecBreakV2/changeBuffList | TypeActVecBreakV2Data.BattleBuffDict | RULES/vec_break.rs:463+ | OK | 写激活 buff；按赛季 `BattleBuffDict` 的 rune id 校验（第一百三十六切片，修前按 stage_table 关卡 id 校验会 400 掉合法请求） |
| /activity/vecBreakV2/setDefend | 同上 | RULES/vec_break.rs:467 | WEAK | 写防守编队 |
| /activity/vecBreakV2/defendBattleStart | 同上 | RULES/vec_break.rs:486 | WEAK | marker 机制防并局 |
| /activity/vecBreakV2/defendBattleFinish | 契约 msBefore/msAfter/finTs | RULES/vec_break.rs:578 | WEAK | 未验证毫秒分/里程碑发放（时间不足） |
| /activity/vecBreakV2/battleStart | 同上 | RULES/vec_break.rs:521 | WEAK | 同上 |
| /activity/vecBreakV2/battleFinish | 契约 scores/ms* | RULES/vec_break.rs:675+ | WEAK | 里程碑写点逻辑未端到端验证 |

### vecBreakV2 / 模板 / 其它（10）
| /vecBreakV2/getSeasonRecord | activity_table.TypeActVecBreakV2Data | RULES/vec_break.rs:109 | WEAK | 只读投影；bestRecord 取 state>=3 最高核心层 |
| /templateTrap/setTrapSquad | 契约同形 | RULES/template_trap.rs:34 | OK | 缺失/未建模领域 fail-closed，成功回显 |
| /performanceStory/startStory | DisplayMetaTable.storyVariantData | RULES/performance_story.rs:61 | OK | 未登记 id 400，成功写 unlock |
| /survey/startSurvey | 契约 null | NET:3157-3162 | WEAK | 恒 `{}`，不记问卷状态 |
| /general/v1/server_time | 契约 null | NET:65 | OK | ts 正常回包 |
| /auth/general/v1/server_time | 同上 | NET:66 | OK | 同上 |
| /admin/cheat | 契约 null | NET:3164-3168 | WEAK | 恒 status/result 0，不执行任何作弊命令（开发用可接受） |
| /admin/getVersion | 契约 null | NET:3170 | WEAK | 恒 0（无版本语义） |

> 合计核对：OK 37 / WEAK 27 / DEV 4 / BUG 1 / MISSING 7 = 76（§二 逐行重算：OK 6+2+11+4+3+2+1+3+5、WEAK 5+2+1+3+1+1+1+9+4、DEV 1+1+1+1）。

## 三、DEV / BUG / MISSING 细节与修法

### BUG-1 已修（复核判定「陈旧」，第一百五十三轮）：/quest/saveBattleReplay 置 hasBattleReplay
复现：任意关卡通关后调用 saveBattleReplay → dnExt.battle.replays[stageId] 有数据，但 dungeon.stages[stageId] 无 hasBattleReplay。客户端 PlayerStage 的 hasBattleReplay 决定回放入口显隐（CS 字段；参考实现同样写该标记，待对照）。
修法：save_battle_replay 成功后 `state.set_i64(&["dungeon","stages",stage_id,"hasBattleReplay"],1)`；WAL 重放路径同写。

### DEV-1 解锁链 / 开局条件（**第九十二切片部分已修**）
证据：RULES/battle.rs 的 `battle_start` 在 resolve_stage 之后按 `unlock_conditions` 拒绝未达标关卡（本仓早已有该字段，但下限直接取枚举原值、无 FAIL 语义注释）；battleFinish 的 unlockStages 恒空。参考实现 battle.ts:421-457 的 `requiredStateOf` 把 PASS→1/COMPLETE→2，**经 PRTS 与枚举语义核对是错的**（见 §三第 2 条），本仓按枚举值本身（PASS=2/COMPLETE=3）判定。
已做（第九十二切片）：`required_state` 枚举名→下限（FAIL/ERR_ZERO 不参与）、进程级 `UnlockIndex`（dependents 反向索引，首建约 18ms）、`scan_unlock_chain` 锚点式扫描写默认条目并回传 `unlockStages`（battle_finish/battle_finish_replay/quest finishStoryStage，五条标准结算响应接线）。
已做（第一百零七切片）：`stageStartConds`（`stage_table.StageStartConds` 4 条：requireChars=精英二阿米娅、excludeAssists、isNotPass；编队槽位只引用本玩家 troop.chars ⇒ 助战天然不满足）、`apProtectZoneInfo`（zone 的 TimeRanges 覆盖 now 时不扣理智、`isApProtect=1/inApProtectPeriod=true`）、`notifyPowerScoreNotEnoughIfFailed`（按 `StageData.DangerLevel`「精英1/精英2 LV.n」与编队干员 evolvePhase/level 比较，只提示不拒绝）；`battle_start` 被拒时零副作用（不扣理智、不写凭证）。
未做：`unlockStagesObject`、无条件关卡播种（有意不做，见 design）。
验证：第九十二切片（44+6 项断言、WAL sha 一致）；第一百零七切片 66 项断言（8-16/14-19 编队条件、已通关短路、拒绝后重试、保护期内不扣理智、窗口外正常扣、战力提示、kill -9 重放），见 [当期实测](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md) 第一百零七切片。

### DEV-2 已修（第一百五十三切片）：掉落体系（battle_finish 四类奖励恒空）
原证据：SHARD 传 `b"[]"` 四个奖励数组；RULES/battle.rs 模块注释自述未实现 dropReward。内容包 `stage_table.Stages[].StageDropInfo.DisplayDetailRewards` 含 DropType 1/8（首通）与 2/3/4（概率/固定），探针 main_01-07 共 11 条；另四个奖励表（FirstPass/FirstComplete/Pass/CompleteRewards）在整包 3658 关**全部为空**，只有 DisplayDetailRewards 有数据。
实现（RULES/battle.rs `resolve_stage` → `StageDropEntry`，SHARD 5 条 finish + WAL 重放）：dt1/dt8 仍走 `first_rewards`（dt8 DIAMOND 进 `status.androidDiamond`），dt2→`rewards`、dt3→`unusualRewards`、dt4→`additionalRewards`，`Type=FURN` 一律 `furnitureRewards`；数量固定 1（内容包无 Count 字段）；OccurPercent 概率桶取参考实现口径（ALWAYS=100%、ALMOST=75%、USUAL=40%、OFTEN dt2=15%/dt4=20%、SOMETIMES dt2=3%/dt3=4%/dt4=1%，**非官服证据，标 WEAK**），随机源 = battleId+stageId+条目序号哈希（FNV-1a + splitmix64，无新依赖）。WAL payload 新增四类「已入账」结果，重放按载荷发放不重掷 ⇒ kill -9 不重复不丢失；campaign/quest/addon/rune/vecBreak 五个 finish 响应端把四个 `b"[]"` 换成实际数组（alert 仍空）。

验证：`tmp/s153/probe.mjs` **109 PASS / 0 FAIL** —— 真实档同步不产生掉落（inventory/gold/dungeon 逐字节一致、二次同步稳定）；main_01-07 必发 dt2 `30012` + dt4 `2001` 且不跨类；main_02-07 GOLD 必发（该关 GoldGain=0）；main_04-10 连打 12 局概率档分类边界无污染；演习/失败零掉落；重复 finish `result=1` 不重发；kill -9 重放存档逐字节一致且掉落恰好 +1；首通 dt8 `4002` 仅一次。质量门 workspace all-targets 0 warning、contract 310/348/309/348。

**2026-12-12 逐局样本覆盖复核。** [同一 2.8.01 内容包](quest-squad-client-route-ui-2026-11-30.md#2026-12-12-无种子档补充)，业务时间 1797033600，企鹅物流国服模式快照 SHA-256 `a4ab0a5a328b5aa63ddf90b212c0eb09da29809746fc9d2f195369012a59f38f`。按[离线统计口径](../design.md#9-规则层)，1-7 可用 745,926,217 局，未覆盖 63,739,188 局。0-1 的 55,236 局均无法区分 2001 属于普通或额外奖励，另有 1,007 局未覆盖。4-6 可用 157/253 局，余下含 30013 分组冲突、缺家具和未上报。该快照用于检查匹配范围，不作为官服概率或实际抽取记录。
证据：RULES/battle.rs first_clear=(state_before!=3 && cs==3)||(state_before==3 && cs==4)。内容包无"通关星数→首通"字段；PRTS 待证。
修法：以 PRTS/官服存档反推（参考实现按 completeState>=2 结算，但不发首通奖）。若官方 2 星即算首次通关，应改为 (state_before==0||1) && cs>=2；同时 completeTimes 计数应覆盖 cs==2/3/4。

### DEV-4 任务/勋章事件总线缺失
证据：全仓无 `emit("CompleteStage"|"CompleteStageAnyType"|"CrisisStageScoreSome"…)`；RULES/medal.rs 只有 rewardMedal/setCustomData；sp_char.rs:344-351 是唯一写 medal.medals 的路径。参考实现 battle.ts:1009-1027 与 crisis-v1.ts:265-274。
修法：在结算层加事件派发点（battle_finish → CompleteStage/CompleteStageAnyType；危机/重构符文 → Crisis*/RecalRune*；小游戏 → 对应事件），由 mission/medal 订阅；先补 mission.rs 的模板覆盖，再补 medal_table.Template→unlockParam 匹配的发放器。

### DEV-5 危机合约 V1/V2 结算与兑奖
- V2 battleFinish 忽略 battleLog（NET:3968-3982），不校验 completeState；契约 response 的 runeCount/commentNew/commentOld 恒空。
- V1 三兑奖端点不发奖（crisis.rs:446-539）；V1/V2 商店恒空、buyGood(s) 只记录（crisis.rs:407-428/1077-1104）。
修法：V2 解析 battleLog 中 stats（kills/completeState）校验通关再计分；补 runeCount（runeSlots 中非空 runeId 数）；comment 字段留空但注释；V1 奖励从 data/crisis JSON 的 reward 字段读（该 JSON 为参考仓库外置数据，需补入内容包或 data/ 正式目录），或按官方存档表补 rewardList；商店需要商品表（内容包缺失，标记为数据缺口）。

### MISSING-1 危机合约 V2 商店
内容包无商品定义；参考实现同缺。修法：短期保持空店（客户端不崩），长期从 PRTS/官服存档提取 shop good 表入 data/，buyGood 扣 CRISIS_SHOP_COIN 后发货。

### /quest/unlockStageFog

多索雷斯假日的四个 DH-S 迷雾由 `StageFogInfo` 配置。客户端 2.7.71 的 `Act12sideStageFog` 按关卡 ID 发起解锁，`StageDataUtil.CheckIfPlayerStageAvail` 读取 `dungeon.stages`。解锁成功即通过标准关卡状态返回 delta。[多索雷斯假日实现](../design.md#限时活动)

### DEV-6 重构符文空战报通关
证据：RULES/recal_rune.rs:13 注释与 apply_finish（460-496）在 data 空/解密失败时直接 completeState=3。修法：与 quest 一致——解密失败回 400/空增量，仅 completeState>=3 才通关；hp 从战报读。

### DEV-7 tower battleFinish drop/isNewRecord 恒空（**第一百零六切片已修**）
证据：SHARD 原先传 `b"[]"`, false。修复：按 `levels[layerId].DropInfo.DisplayDropInfo` 累加层报酬写 `current.reward`，回 `drop[{itemId,before,after,max}]`，并与 `best/hardBest` 比较生成 `isNewRecord`；`reward{low,high}.{from,to}` 同步回包。剩 `offer/show` 恒空（客户端不消费，待真机确认）。验证：[当期实测](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md) 第一百零六切片（125 项断言）。

### DEV-8 tower sweepGame 扫荡不入库 / 免扣费（**报酬入库已修，扣费语义保留**）
证据：RULES/tower.rs 原先扫荡只返回区间不把报酬写库存；itemId 缺省不 deduct。修复（第一百零六切片）：`sweep_tally` 逐层累加 `DisplayDropInfo` 后按本期剩余额度入库（与 settleGame 同一份周期额度），同时校出并修掉「settle 后首次 sweep 双发」；**扣费**仍只在 itemId 提供时扣 `SweepCostCount`——官方内容包无对应代理卡物品，itemId 缺省即「代理卡」语义，属有意保留（审计原判定如此，非漏实现）。

### 第一百五十二切片：tower 奖励周期语义按官服存档修正（period.items / cur / outer.squad）

证据：官服档（`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`，2026-11-11）`season.period={termTs:1794772799,items:{},cur:2,len:4}`、`outer` 无 `squad`；真实档 season_7 `period.items={token1:60,token2:24},cur:1`。语义依据：参考实现 `D:/develop/ref/DoctoratePy/server/tower.py:122-123`（`items.setdefault(token,0)`）与 `:507-523`（结算 `items[token] += reward[token]`）、客户端 `ZoneHomeClimbTowerToDoModel`（用 items/limit 画进度条 ⇒ items 是已获得数）、PRTS 保全派驻（每周期可入库 60/24，达上限不再获得；周期清理记录不计入），详见 [tower-period-semantics.md](docs/research/tower-period-semantics.md)。

修正三处：① `period.items` 改为「本周期已入库累计数」——掉落 `reward = min(reward+gain, limit-used)`，结算/扫荡 `take=min(pending, limit-used)` 后写 `used+take`，周期刷新清空为 `{}`（不再预置 60/24）；② `cur` 改 0 基并换锚点：赛季内第一个「16 日 04:00」边界，`season1`（2022-12-15 12:00）与 `season7`（2024-12-05 10:00）中途开赛不再多 1；③ `ensure_tower_value` 不再预建 `outer.squad=[]`（官方无编队时省略字段，只在 `/tower/initCard` 写）。

验证：首同步 tower 分区与官服逐字节一致（period 三字段 + 无 squad），跨期清空 items、扫荡累计封顶、满额零发放、二次同步幂等——`tmp/s152/verify-tower.mjs` 18 断言；官服档全 60 分区 diff 55→4（tower 4→0）。残留：本仓旧档若带旧「剩余额度」形状的 items（60/24）会被读成已入库满额（至多等到下一奖励周期）。

### /rune：服务端归档已恢复，原生内容与经济仍待补

2026-11-17 续补已根据 PRTS 和官方公告恢复独立归档选约、风险计分及最高分持久化；默认仍关闭。原生只显示已证的 scores 和 to>from 新纪录。当前官方包的活动／关卡组仍为空，原始合约 ID、效果、经济与客户端内容未恢复，因此保留历史玩法 MISSING；见[恢复报告](rune-restore-2026-11-17.md)。

### MISSING-3 football 小游戏结算
证据：SHARD:9001-9024 固定 0 分；探针 activity_table.Activity 无 TypeActFootballData（只有 TypeActArcadeData: act1museum/act1arcade、TypeActVecBreakV2Data: act3break/act2break/act1break）。修法：先确认足球活动数据表名（可能为 TypeActFootballData 的变体或活动外置 JSON），再从 battleData 读 selfScore/enemyScore，按 milestone 表发奖励并写 activity 存档；无数据时保持空壳但返回 result=0 并注释。

### 普通助战列表

国服[助战改造前瞻](https://www.taptap.cn/moment/131051055327741825)确认每职业最多展示 9 人，手动刷新和使用助战通关均更新列表，连续刷新递增，停止 10 分钟后重置。[2025 年 12 月优化](https://ak.hypergryph.com/news/9605)确认普通借用不再按好友关系或己方最高练度降等级、专精和模组。实现使用真实服务器账号作为推荐来源，优先星标、再普通好友、再推荐；刷新冷却阶梯未见官服具体数值，本服取 3／6／12／24／48／60 秒。刷新会话缓存不落盘，通关刷新依据随结算写入的隐藏标记。系统推荐不伪造角色或账号。

### MISSING-4 var 助战结算
契约 assistList 已实现；战斗内助战（assistFriend）不消耗/不发助战奖励。参考实现有 `_accumulateAssistReward`（battle.ts:1653）。修法：battleStart 存 assistFriend，finish 时按活动/每日上限计入社交点。

## 四、数据表数值核对（探针实际输出）

探针：`crates/dtnext-data/examples/tmp_battle_probe.rs`（已按纪律删除；输出摘录如下，可复跑同款）。
- stage_table.Stages["main_01-07"]：ApCost=6、ApFailReturn=6、ExpGain=60、GoldGain=60、PassFavor=6、CompleteFavor=6、PracticeTicketCost=1；StageDropInfo.DisplayDetailRewards 11 条：DropType=1（char_278_orchid）、2/4（材料 30012/30011/…）、8（type=11 id=4002 源石）→ 与 FIRST_CLEAR_DROP_TYPES=[1,8] 一致；main_04-10：AP21/exp210/gold210/favor21；main_08-17(JT8-3)：AP18/180/180/18。**所有样本 ApFailReturn=ApCost、PassFavor=CompleteFavor=ApCost**（兜底读法无害）。
- gamedata_const（clz_Torappu_GameDataConsts）：PlayerExpMap 长度 120（首 5 项 500/800/1240/1320/1400，末 100000），PlayerApMap 长度 120（首 82/84/86/88/90，末 135）→ battle.rs 的 level_maps/满级 AP 逻辑与数据吻合。
- campaign_table：Campaigns=37、CampaignMissions=4；camp_01 BreakLadders 8 档（KillCnt=100/200/250…，Rewards=3 项，BreakFeeAdd 前几档省略=0）；委托 exterminateActivity_1 Param=["200","100"]、BreakFeeAdd=25。
- activity_table（clz_Torappu_ActivityTable.Activity）：TypeActVecBreakV2Data 3 季（act3break/act2break/act1break）；TypeActArcadeData 2 个（act1museum、act1arcade）；**TypeActFootballData 缺失**。
- story_review_meta_table.TrainingCampData：StageData=7（ch_1..ch_7）、Consts.RewardItem=4003×200 → training_ground.rs 文档与实现一致。
- climb_tower_table.DetailConst：CharRecruitTimes=2、SweepCostCount=2、LowerItemId=`mod_update_token_1`/HigherItemId=`mod_update_token_2`、LowerItemLimit=60/HigherItemLimit=24、SweepStartTime=1733364000 —— **第一百零六切片已按真实 schema 名取到全部字段**（原先探针按猜测字段名读不到；实现读 `DetailConst` 真实键名 `LowerItemId/HigherItemId/LowerItemLimit/HigherItemLimit/SweepCostCount/SquadMemStartTime/CharRecruitTimes/CharRecruitChoiceCount`，缺表时仍以官方常量 60/24/2/2/5 兜底）；`towers[tower_n_07].levels` 六层 DropInfo.DisplayDropInfo 累计 20/10。
- crisis_v2_table.RecalRuneData：ConstData 有（Junior/SeniorRewardMedalCount=3）、Seasons=2 → recal_rune.rs 读法成立。

## 五、未验证 / 风险

- **未完成深挖**：vecBreakV2 四个结算端点（offense/defend finish 的 msBefore/msAfter/finIn 与里程碑发奖）、arcade/football 计分数据源、crisis V2 站点地图节点语义。均标 WEAK 待端到端验证。
- **外置数据依赖**：危机 V1/V2 的场景/地图/节点/奖励来自 D:/develop/DoctorateNext/data/crisis（14 个 cc*.json）与 data/crisisV2（4 个）——不在内容包内，违反"内容包第一权威"；需在文档中登记数据来源与版本，且 config 缺省赛季 cc1。
- **契约 envelope 待验**：trainingGround 两端点契约 envelope=plain 但布局含 playerDataDelta；需实机抓包确认 body 是否包 delta（SHARD 用 tower_bytes 拼接）。
- **官服口径待证**：2 星是否算首通（影响首通奖）；unlockCondition→state 映射；危机 V1 是否应校验通关。已标"待证"，未臆造。
- 临时探针已删除；本轮未修改任何代码/契约/其他文档。

## 细节（2026-11 第二轮：crisisV2 战报验证计分 / crisisV1 奖励保留 / P0 已修项复核）

> 依据：官方客户端 CS（`CrisisV2BattleFinishRequest : CommonFinishBattleRequest, IFinishBattleWithLog`）、
> 契约 `CrisisV2BattleFinishRequest.battle_log`、外置 `data/crisis*` 与内容包 `crisis_table`/`crisis_v2_table`、真实档。
> 探针：`tmp/slice-battle-p0/probe.mjs`（43 断言全绿，含独立复算脚本 `expected-score.js`）。

### DEV（已修）：`/crisisV2/battleFinish` 忽略战报、非通关也计分

- 证据：`CommonFinishBattleRequest` 有 `data`/`battleData`（其中 `data` 是 AES-128-CBC 战报，含 `completeState`，与 quest battleFinish/recalRune 同源）；`battleLog` 是 `BattleLogger.Journal` 的 base64+zip，`Journal.Metadata` 只有 `gameResult(NOT_YET/WIN/LOSE)/killedEnemiesCnt/remainingLifePoint/stageId`，**没有 completeState/星级**（LocalArknights `rlv2.java:2360 parseBattleLog` 实证格式）。
- 改前：`v2_battle_finish(state,tables,now)` 不接收战报，主测试地 `scoreSingle` 直接按 battleStart 的 `runeSlots` 写；QA6 基线实测「垃圾 battleLog → HTTP 200 且 scoreSingle 被写」、响应 `runeCount` 恒 `[0,0]`。
- 修法：net 从原始 body 只读提取 `data`（契约未声明的继承字段，不改契约形状）→ shard 透传 → rules **先验后算**：缺/坏 `data` 一律 400 且**不消费 `crisisV2.pendingBattle`**（客户端可重试）；只有 `completeState >= 3`（`PlayerBattleRank.COMPLETE`）才写 `scoreSingle/runePack/challenge/reward`；合法非通关（cs=2）结算即消费 pending、不写分、`scoreCurrent=[0×6]`；`runeCount` 两元都填「本局 runeSlots 中非空 runeId 数」；`battleLog` 只透传记录（不参与判定、不引入 zip 依赖，避免把二星按 WIN 误判为三星）。
- WAL：op=177 payload 增 `cleared`；旧记录缺字段 → `None` → 按旧行为计分（兼容）。
- 验证：cs=3 → `scoreSingle=[40,0,0,0,0,0]`（`expected-score.js` 按 cc1 独立复算一致）、`runeCount=[2,2]`；cs=2 不计分；坏 data 400 + pending 保留 + 正确载荷可结算；已结算再 finish 400；SIGKILL 重放 scoreSingle 一致；真实档首同步 crisis/crisisV2 分区逐字节不变。

### MISSING（保留，数据源缺失）：crisisV1 三兑奖端点只写时间戳、不发奖

- 外置 `data/crisis/cc0..cc12.json` 全部无 `reward/items` 字段（`seasonInfo[].permStageGroup[].stageChallengeInfo` 全为 `[]`）；内容包 `crisis_table` 的 `CrisisClientData.SeasonInfo` 只有 `SeasonId/StartTs/EndTs/Name/CrisisRuneCoinUnlockItem/PermBgm/MedalGroupId/BgmHardPoint/PermBgmHard`，没有 challenge 任务/积分奖励定义；参考实现 `crisis-v1-claims.ts` 也只写时间戳。
- 裁决：**保留现状（只写 rts/pointList 时间戳、items 恒空）**，不臆造奖励；后续需补「危机合约挑战任务/积分奖励表」再接 `grant_rewards` + WAL 幂等。
- 探针固化行为（Point/All/Task 三端点写时间戳、items=[]、库存不变），防止未来误改。

### P0 已修项复核（本轮只加回归探针）

- `/quest/saveBattleReplay`：`write_replay` 已写 `dungeon.stages[stageId].hasBattleReplay=1`（live 与 WAL 重放共用；基线实测 0→1）。回归：保存后标记=1、`getBattleReplay` 回读、未知 battleId 400 不覆盖、覆盖写后标记仍 1、SIGKILL 重放一致。
- `/recalRune/battleFinish`：已拒收空/坏 `data`（400 且不消费 pending、不写 record）；只有 `completeState==3` 计分，record 单调不减（5→8 不回退），cs=2 建 state=0/record=0 条目。本轮只回归。
- `/quest/unlockStageFog`：协议边界（CS 响应无字段、PlayerDungeon 无迷雾持久字段、参考实现同为 no-op），维持 OK 判定，不改。

## 第一百三十六切片修正：`/activity/vecBreakV2/changeBuffList` 校验对象

- 证据：客户端 `activatedBuff` 的元素是**战备 rune id**——`VecBreakV2SquadBuffItemModel` 取到列表后按 `activity_table.TypeActVecBreakV2Data[<season>].BattleBuffDict` 反查展示；`changeBuffList` 正是写这份列表的端点（契约 wire `{activityId, buffList}`）。内容包三个赛季的 `BattleBuffDict` 各有 16 个 rune（`act1break_rune01..16` / `act2break_rune01..16` / `act3break_rune01..16`），与活动勋章 `unlockParam` 里的 `act3break_rune01..08` 同一套 id。
- 修法：`RULES/vec_break.rs` 新增 `season_buff_ids`（`season_detail` → `BattleBuffDict` 键集合）与常量 `BATTLE_BUFF_FIELD`；`change_buff` 由 `known_stage(stage_table)` 改为按本赛季 rune 集合逐项校验（错误文案「未知战备补给: …」），仍整表覆盖 `write_activated_buff`，WAL op207 与契约不变。修前会把客户端所有合法请求 400 掉 ⇒ 由 WEAK 改判 OK。
- 验证：`tmp/s136/probe.mjs` **22 断言全绿**（合法 rune 落档与整表覆盖 / 空列表清空 / 未知 rune、关卡 id、未知活动、部分非法整体拒绝且不改档 / 旧赛季 rune 合法而跨赛季拒绝 / kill -9 WAL 重放 / 快照模式保持 / stderr 空）；PERF changeBuffList p50 0.38 / p95 0.77ms。
- 未动项（记 WEAK，待单独裁决）：`defend_finish` 首通仍把 `stage_id` push 进 `activatedBuff`——按新证据这是把关卡 id 混进 rune 列表的旧建模（参考实现同错），改动会影响后续 buff 判定口径，需先确认官服 defend 流程再改。

## 第一百四十六切片取证：危机 V1 兑奖 / V1·V2 商店维持 MISSING + V2 confirmMissions 发币缺陷
## 第一百五十八切片取证：crisisV1 四端点判定保持 MISSING，根因改为「live-ops 数据源不存在」

- 对象：`/crisis/buyGoods`、`/crisis/challengeRewardTask`、`/crisis/challengeRewardPoint`、`/crisis/challengeRewardAll`（`crates/dtnext-rules/src/game_modes/crisis.rs:412-539`）。现状只记购买计数 / 写 `rts` / `pointList` / 时间戳，响应 `items` 恒空、不扣币不发奖。
- 内容包取证：2.7.71 `crisis_table` 只有 `seasonInfo`（13 季区间）与 `mapRankInfo`（rank 奖励为 `CRISIS_SHOP_COIN` 20/30/50，与三兑奖端点无关）；`activity.typeAct5d1Data={}`；`shop_client_table` 无 crisis 商品；全表 0 命中 `good_rs_` / `shopGoods` / `coinItemId` / `stagePointLevelInfo` / `stageChallengeInfo` / `normalTask` / `dailyTask`。
- 官方客户端历史版本取证：2020-07（Client 1.1.50）、2022-05（Client 1.8.01）、2023-04-01（数据即 CC#12 赛季内）、2023-05（Client 2.0.01）四个版本的 `activity.TYPE_ACT5D1` 全 0 条、上述 7 个 token 全 0 命中。
- 抓包与官服档：4 份真实 `/crisis/getInfo` 的 `data` 只有 `seasonInfo/trainingInfo/runeInfoList/stageRune` 且 `seasonInfo=[]`，无奖励字段；官服档（`tmp/off/8c3d577f-…/syncData.json`）`crisis.shop` 26 条全 `count0`、四季 `taskList`/`pointList` 全 -1、`current=""` 无在季、`activity.TYPE_ACT5D1={}`。
- 裁决：价格与任务/积分档奖励定义都由官服 live-ops 的 `/crisis/getInfo`（`stagePointLevelInfo`/`stageChallengeInfo`）与 `/crisis/getGoodList`（`permanent`/`season`）下发，客户端包从未携带 ⇒ 硬编即发明数值。参考实现五仓均未实现；第三方 `opendoctoratepy` 的 `shop.json` 虽有 GPL-3.0 LICENSE，但无版本/来源标注且缺任务/积分奖励数据，不采用。四行判定保持 **MISSING**，根因改写为「数据源不存在」，计数不变。
- 交付与验证：`tmp/s158/NOTES.md`（13.7KB 证据链）+ `tmp/s158/probe.mjs` **174 PASS / 0 FAIL**（静态证据 123 + 服务端现状 51：领奖不改 inventory/coin、kill -9 后 `rts`/`pointList`/购买记录持久且不双写）；`crisis.rs` 零改动。

- 审计面：`/crisis/*Claim*`（3 个 V1 兑奖端点）、V1/V2 `getGoodList` 与 `buy`、V2 `confirmMissions`。
- V1 兑奖：三端点只把 `rts`/`pointList` 时间戳写成 now、`items` 恒空（`RULES/crisis.rs:446-539`）。**维持 MISSING（无奖励数据）**：内容表无危机奖励表，唯一候选目录来自无授权抓包，不采用；不扣玩家资源，无经济风险。
- V1/V2 商店：`getGoodList` 恒空、`buy` 只累加购买计数（不扣币不发货）。**维持 MISSING（无商品目录）**：63 张表无危机商品表、整包 323 个文件扫 `good_rs_`/`good_cs_` **0 命中**、`data/crisis*` 无 `price`/`availCount`/`itemSupplyTime`/`progressGoodId`。
- V2 `confirmMissions`：**维持 OK（确实发奖）**，但取证发现 BUG-1——币 bundle 同时被 push 进 `others`，`grant_rewards` 又发一次：响应币数翻倍（实测 600，实到 300），`inventory` 多出 300 假币。修复与回归见第一百四十九切片。
- 基线探针：`tmp/s146/probe.mjs` **119 断言全绿**（真实档首同步零差异、列表恒空且只读、三兑奖 `items` 恒空、`buy` 只记购买、非法 body 400、kill -9 不双记、`confirmMissions` 未知任务 fail-closed、重放不双发）；syncData p50 24.4ms / p95 28.4ms。
- 修复（第一百四十九切片）：币只记 `crisisV2.shop.coin`、不进 `grant_rewards`，响应保持单条聚合币，`store_crisis_v2` 改 `claimed` 门控；`tmp/s149/probe.mjs` **106 断言全绿**（单币 300/多币 600 单条/无假币/二次幂等/真实档空调用零差异/kill -9 重放不双发，Lead 独立复跑 106/0）。
- 判定计数不变：**OK 38 / WEAK 26 / DEV 4 / BUG 1 / MISSING 7**（V2 `confirmMissions` 的缺陷同轮修复，不改变最终判定）。
