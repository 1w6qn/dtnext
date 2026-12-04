# 路由语义审计：历史批次汇总

> 2026-11-17：`/mission` 6 条与 `/medal` 2 条已完成本轮原生模型、数字实例发奖、失败原子性及新旧 WAL 闭环复核；见 [当前专题报告](../audit/mission-medal-2026-11-17.md)。下文阶段记录继续保留历史判据与当时缺口。

> 本批次核对了当时已实现的 333 条路由，不能据此判断后续新增或变更的路由。当前实现见[端点契约](../../contracts/endpoints.json)，行为依据及各专题入口见[审计导航](../audit/README.md)。

## 一、总体结论

| 审计面 | 覆盖路由 | OK | WEAK | DEV | BUG | MISSING |
| --- | --- | --- | --- | --- | --- | --- |
| battle（战斗/关卡/危机/活动） | 76 | 42 | 26 | 0 | 0 | 8 |
| economy（商店/抽卡/支付/仓库/时装回廊） | 66 | 37 | 28 | 0 | 0 | 1 |
| building（基建 + 4 条跨模块展示） | 67 | 54 | 11 | 0 | 0 | 2 |
| session（账号/社交/邮件/邀请/名片） | 58 | 32 | 23 | 1 | 0 | 2 |
| mission（任务确认 + 勋章） | 8 | 8 | 0 | 0 | 0 | 0 |
| storyreview（剧情回顾） | 5 | 2 | 3 | 0 | 0 | 0 |
| charBuild（干员养成/模组/专精） | 24 | 19 | 5 | 0 | 0 | 0 |
| misc（reslock 补审；admin/templateTrap/performanceStory/survey 复核维持原判） | 4 | 2 | 2 | 0 | 0 | 0 |
| rlv2（原 17 条 + shopBattleStart/readEndingChange/setPinned/chooseInitialExploreTool/confirmZoneReward/rerollNode 6 条） | 23 | 3 | 20 | 0 | 0 | 0 |
| retro（回溯 3 条） | 3 | 1 | 2 | 0 | 0 | 0 |
| char（/char/changeMarkStar） | 1 | 1 | 0 | 0 | 0 | 0 |
| **合计** | **335** | **201** | **120** | **1** | **0** | **13** |

335 行判定中，misc 的 admin×2、templateTrap、performanceStory 也计入了 battle；按路径去重后，本批覆盖 333 条。

判定档定义：OK=语义与权威依据一致；WEAK=方向对但缺校验/字段/边界；DEV=偏离权威依据；
BUG=会造成可见错误结果（多发/少发/永久不可用）；MISSING=整块语义或数据源缺失。

## 二、跨族根因（比单点 bug 更重要）

1. **商店族 0 引用内容包 `shop_client_table`**：全部 34 条 shop 路由读 `data/shop/*.json` 静态夹具（2021 年数据），
   于是限定商店 / 信用商店 / 礼包目录 / 限购轮转全部失真。修法不是逐条打补丁，而是先补「内容包商店数据源 + 惰性周期轮转」。
2. **战斗结算没有「事件总线」**：任务（mission）与勋章（medal）的进度只能靠登录时按存档回算，
   战斗/掉落/解谜类事件无法推进。修法是结算层统一 emit（CompleteStage/Kill/…）+ mission/medal 订阅。
3. **掉落实为固定金币，`StageDropInfo` 未结算**：battleFinish 的 rewards/unusual/additional/furniture 四表恒空，
   首通奖励只看 3/4 星。修法是按 DropType（1=固定 / 2=额外 / 3=罕见 / 4=家具）+ ZoneDrop 权重结算。
4. **参考实现的「简化」被原样继承**：首充按 diamondNum×2 而非 doubleCount、勋章模板目标位取列表长度、
   自动兑换按存档键而非当前奖励组、限购记录不轮转。审计要求每条语义都回到内容包/公告核对。
5. **跨玩家语义缺失**：邀请（inviteList 不写）、好友上限/信用上限、线索投递、助战报告都只有本玩家空壳。

## 三、修复优先级

### P0：可见错误 / 可被利用（下一轮优先）

> **状态更新（2026-11 第二/三轮修正后）**：1、2、4、5 已在更早切片修复（第八十六/一百一十六等；本轮回归探针固化）；3 部分修复（资质 LS/高级 HS/通用 CLASSIC 月度轮转已补，采购 ES/情报 REP 批次缺数据保留）；6 本轮修复（crisisV2 战报验证计分）。逐项状态见行内标注与「四之四十三」。

1. ~~`templateShop/getGoodList` 读端点把商店币抬到「购全店总额」并写档（`template_shop.rs:97-101`）——免费货币漏洞。~~ **已修（commit 56a6612；本轮回归：真实档首同步/两次 getGoodList `tshop` 逐字节不变）**
2. ~~首充倍率改用 `doubleCount`（`shop_buy.rs:636-644`），并剔除夹具里的测试礼包 `CS_6`（diamondNum=99999）。~~ **已修（口径裁决：doubleCount=首充总量，不叠加 plusNum；本轮补 CS_6 双入口 fail-closed + pay fake 模式配置门控）**
3. ~~商店 7 个 buy 端点的限购/购买记录按官方「每月 1 日 4:00」惰性轮转（清 info/progressInfo + 记 WAL 轮转事件）。~~ **部分已修（LS 既有；本轮补 HS/CLASSIC；采购 ES/情报 REP 缺批次数据保留，见「四之四十二」）**
4. ~~`saveBattleReplay` 成功后写 `hasBattleReplay=1`（`battle.rs:1110`）；`unlockStageFog` 不再空操作。~~ **已修（`hasBattleReplay` live/replay 同函数写入；`unlockStageFog` 经证据改判协议边界 no-op 正确）**
5. ~~`recalRune/battleFinish` 空战报即通关（`recal_rune.rs:460-496`）——解密失败拒收，只有 completeState>=3 计分。~~ **已修（缺/坏 data 400 且不消费 pending、cs=3 才计分、record 单调；本轮回归）**
6. ~~`crisisV2/battleFinish` 忽略 battleLog 且不校验通关，需解析 stats 后计分。~~ **已修（以 `data` AES 战报校验 completeState>=3 才计分、runeCount 实填、WAL `cleared` 兼容；crisisV1 奖励因数据源缺失保留，见「四之四十三」）**


### P1：数据源缺失（成块补，别逐条补）

7. shop 改读内容包 `shop_client_table`（LimitedShopSchedule 27 / ShopGPDataDict 880 / ShopUnlockDict 880 / TabDisplayData 183），
   信用商店按日期种子从 credit-shop-rows 取 10 件，限购轮转与活动时间窗一起做。
8. `StageDropInfo` 概率掉落 + 家具掉落 + 首通奖励口径（2 星首通是否给奖按 PRTS 复核）。
9. 战斗事件总线：CompleteStage/击杀/演习等事件 → mission `on_*` 与 medal 模板订阅（含 CampaignsComplete/PassStageSome 等 396+ 模板族）。
10. 基建效率公式读内容包 `BasicSpeedBuff`（Manufact/Trading=0.01，Hire/Meeting/Training/Power=0.05）替代硬编码 +0.03/+0.05；
    `buildRoom` 校验 `Rooms[].MaxCount` 并回写相位 OutputCapacity；`workshopDecomposition` 按 ProcessedByProductPercentage 出副产物。

### P2：边界与校验

11. gacha：`getFreeChar` 读 `LimitParam{hasFreeChar,freeCount,limitedCharId}`（井 300 硬编码）、限定十连券 `LimitTenGachaItem`、
    联动 120 井 + `attain6Count`；`buyRecruitSlot` 按办公室等级校验招募位上限。
12. 邀请族：sendInvite 写目标 `inviteList` + 双方 delta，processInvite 结算；`getFriendAndRequestSendList` 改成客户端 wire
    `{friendsList:[{uid,friendAlias}], requestSendIdList}`；好友上限 115 / 添加上限 100 / 信用上限 300。
13. 月卡订阅：`checkin.rs:140` 读的 `MonthlySubItem.Value` 不存在（类只有 Items），改读 `Items`；签到组只到 2026-12，补兜底。
14. battleStart 校验 `StageTable.unlockCondition`（state 门槛）与 `stageStartConds`；`unlockStages` 回填。
15. 危机 V1 三兑奖端点按 `data/crisis` 的 reward 字段真正发奖（现在只写时间戳）。

## 四、已在本轮修复（第八十四切片）

- DAILY/WEEKLY 自动兑换改为**按内容包当前奖励组逐层消耗点数**（旧实现按存档旧组键，当前周期奖励永久不可领）；
  周常重叠窗口取 BeginTime 最大；星期按本地时区判定。
- 新增勋章进度引擎（11 类可回算模板族 + 集齐章），进度只增不减、按目标位夹取；`MissionCompleteSome` 目标取 `UnlockParam[1]`。
- 验证：29 项断言全绿、纯 WAL kill -9 重启快照 sha 一致；syncData p50 10.07ms（第一版无共享快照 93.88ms）。


## 四之二、第八十五切片已修（P0 第二批）

- `battleStart` 校验 `StageData.UnlockCondition`（`{StageId, CompleteState}` 列表）：不满足回 `result:1`，不扣理智、不写凭证；
  主线普通关多数无条件，保持不拦截。`unlockStages` 回填仍未做（需 3658 关反向索引）。
- `saveBattleReplay` 成功后写 `dungeon.stages[id].hasBattleReplay=1`（WAL 重放同路径），客户端「查看回放」入口可用。
- `recalRune/battleFinish` 必须有可解密战报：缺 data / 解密失败 400 且不消费上下文，通关只看 `completeState==3`。
- 验证：17 项断言全绿、纯 WAL kill -9 重启快照 sha 一致、battleStart p50 0.72ms。

## 四之三、第八十六切片已修（经济 P0 三处）

- `templateShop/getGoodList` 不再补币写档（参考实现的私服便利），恢复只读返回配置 + `allPriceDict`。
- 现金商店首充改发内容包 `doubleCount`（PRTS 源石交易所：6 元 1+2=3、30 元 6+6=12……），非首充 `diamondNum+plusNum`；记账键剥 `_r<版本>`。
- 资质凭证区（`shop.LS`）按 PRTS「每月 1 日 4:00 清空购买记录并重置库存」实现月重置（`dnExt.shop.lsResetMonth`，syncData + 买入口幂等）。
- 验证：26 项断言 + 纯 WAL 重放逐值一致；getGoodList 0.96ms / buyLowGood 0.51ms。
## 四之四、第八十七切片已修（经济 P0 第四处：寻访井参数）

- `getFreeChar` 的井门槛与目标干员改读内容包卡池 `LimitParam`（`hg__internal__JObject` 自定义二进制 JSON 解码）：
  `LIMITED_14..47` 为 `hasFreeChar=false/freeCount=0`（不再发限定六星），`LIMITED_50` 起 `freeCount=300` 且目标取 `limitedCharId`。
- `LinkageParam`/`DynMeta` 已解析进 `PoolInfo`（联动 120 井、经典/ATTAIN 池选人规则），保底逻辑留待下一批。
- 验证：21 项断言（含 299→单抽→300 边界）+ 纯 WAL kill -9 重放分区 sha 一致；getFreeChar 0.49ms。

## 四之五、第八十八切片已修（building DEV-1：房间基础效率）

- 基础系数从硬编码改为内容包 `building_data.<Room>Data.BasicSpeedBuff`：制造/贸易按「在岗人数 × 0.01」，
  POWER/HIRE/TRAINING「有在岗时一次 0.05」（审计原结论「全部乘人数」对训练室是误读，实测 2 人为 0.05 不是 0.10）。
- 验证：19 项断言（1/2 人制造站 0.01/0.02，旧实现 0.03）+ 纯 WAL 重放 9 项；assignChar 0.87ms。
## 四之六、第八十九切片已修（building DEV-2/DEV-4）

- `buildRoom` 现在校验房型上限（CONTROL 1 / POWER 3 / MANUFACTURE 5 / TRADING 5 / DORMITORY 4 / PRIVATE 8 / 其余 1），
  不再能建出第 6 个制造站；建造/升级完成/降级三处把 `OutputCapacity`（24/36/54）投影到 `rooms.MANUFACTURE.<slot>.capacity`。
- 制造业加速单位改为读内容包 `ManufactReduceTimeUnit`（180），活路径与 WAL 重放同源；47 项断言 + 重放 sha 一致。
## 四之七、第九十切片已修（building DEV-3）

- 配方解锁条件改为内容包驱动：`RequireRooms`（RoomType 位标志 + 曾达等级 + 房间数）与 `RequireStages`（通关星数），
  制造站与加工站共用 `formula_unlock`；曾达等级落 `dnExt.building.maxLevelReached`（降级不回退、不下发客户端）。
- `changeManufactureSolution` 未解锁时 no-op（不结算已产出、不切换配方）；加工站合成复用同一判定，拒绝形态保持 `results:null`。
- 验证：44 项断言（含「升满 L3 → 降回 L1 → 仍可排 L3 配方」）+ 纯 WAL 重放 6 项，sha `f9f5ed6f2fc00b3d` 一致。
- 剩余 building 审计项：DEV-5（加工站资源点/&bd 倍率）、DEV-6（分解副产物）。
## 四之八、第九十一切片已修（building DEV-7）

- 会客室线索不再是「每日固定 1 条」：新增 accrue_meeting，按 20 小时/份推进 processPoint，
  效率 = 等级 107/109/111% + 宿舍氛围档 + 每名在岗干员（稀有度/精英/非涣散）+ 后勤技能；
  满库时第 11 份滞留、腾位后下一 tick 自动入库，每张线索 +20 信用。
- 每日线索边界修正：dailyReward 按 UTC+8 4:00 重置（dnExt.clue.day），真实存档 dailyReward=null 为证；
  getDailyClue 先落边界再判已领/空房/满库。
- 勋章稀有度读取修正：character_table.Rarity 为整数枚举，medal_progress 原按 "TIER_N" 解析恒失败，改 0 基 i64。
- 验证：49 项断言（3 次 kill -9 纯 WAL 重启逐值一致）；syncData 16.66ms / building/sync 2.72ms / getDailyClue 0.96ms。
- 未修：FriendSlotInc（需好友图）、hasClues 粗粒度。

## 四之九、第九十二切片已修（battle DEV-1 解锁链，部分）

- battleStart 的解锁前置校验改为按 `PlayerBattleRank` 枚举口径（PASS=2/COMPLETE=3）；PRTS 1-2「2星通关 1-1」为证，
  **参考实现 requiredStateOf（PASS→1/COMPLETE→2）是错的**（其「满配存档零违约」验证无区分度）。
- battleFinish / finishStoryStage 的 `unlockStages` 实现：进程级 `UnlockIndex` 反向索引 + 锚点式 `scan_unlock_chain`，
  写入默认关卡条目（`noCostCnt` 按 `#f#`/`hard_`/`tr_` 标记），五条标准结算响应（quest/campaignV2/rune/charBuild/vecBreak）接线；
  WAL 重放同位置复算。
- 有意不做：无条件关卡播种（203 个未开放活动玩法关卡，官方在活动开放时播种）、`unlockStagesObject`；
  `StageType` 全为 null 故 `mainStageProgress` 不推进。
- 另：building DEV-6（分解副产物）经内容包实测为「字段存在但全 0/全空」→ 无需实现，已关闭。
- 验证：44+6 项断言、WAL sha `3885a090cc47a5c9` 一致；延迟 battleStart 0.82/1.87ms、battleFinish 4.11/6.08ms。
## 四之十、第九十三切片已修（勋章模板扩展）

- `medal_progress.rs` 新增四族模板：`PassStageSome`（205 枚，`dungeon.stages[].state` 达标计数）、`CampaignsComplete`（37 枚，
  `campaignsV2.instances[].maxKills >= 400`，PRTS 剿灭满击杀）、`CharStoryUnlock`（396 枚，`troop.addon.<char>.story.<story>.fts > 0`）、
  `UnlockStoryGroup`（21 枚，`storyreview.groups[g].stories` 条数、目标沿用存档）。
- 引擎结构改为 `enum Derived { Progress { progress, target }, Flag(bool) }`：`Flag` 只点亮 `fts`（`val` 保持官方 `[]`）；
  进度只增不减且**不夹到目标位**（修掉第八十四切片 `.min(target)` 把 `66/30` 压成 `30/30` 的问题）；
  `fts>0` 的勋章整条跳过（官方达成后冻结 `val`）。
- 对拍（真实存档 1190 枚 / 694 枚已达成）：`PassStageSome` 112/143、`CampaignsComplete` 37/37、`CharStoryUnlock` 310/310、
  `UnlockStoryGroup` 17/17 一致。
- 运行时：种子 A 15 处变化（12 枚新达成 = 11 枚活动 `PassStageSome` 按状态补发 + `joingame_06`、3 枚推进）、
  种子 B（回退 5 枚）19 处变化逐项命中；kill -9 重放 `medal` 分区 sha 一致、重放后无 medal 增量；syncData p50 24.25 / p95 32.70ms。
- 仍缺数据源、暂不做的模板：`PassTower`（59，best 与 `fts` 关系未定论）、`Building*`（需生产计数器）、`RecruitCount`（无累计计数）、
  `Activity*`、`Crisis*`（旧赛季可查、新赛季缺数据）。
## 四之十一、第九十四切片已修（勋章 PassTower 模板）

- `medal_progress.rs` 新增 `PassTower` 模板，覆盖 59 枚保全派驻勋章：普通通关章（`best >= Levels 长度`）、
  应急通关章（`hardBest >= HardLevels 长度`）、隐藏章（要求「整局零失误」，读 `dnExt.tower.noMistake.<towerId>`）。
- 数据来源是内容包 `climb_tower_table.towers[tower]` 的 `MedalId` / `HardModeMedalId` / `HiddenMedalId` 三字段，
  `UnlockParam = [塔 id, 类别, 困难标记]` 只是索引——不用猜「隐藏章是什么」。
- 隐藏条件在官方存档没有持久位：由塔结算路径维护 `dnExt.tower.runFailures` / `dnExt.tower.noMistake`（服务端分区，不下发）。
- 顺手修正 `settleGame`：应急模式通关只写 `hardBest`，不再抬高普通 `best`。
- 验证：两条完整 6 层对局（干净 vs 先失败一层）+ kill -9 同 WAL 重启；干净局普通章与隐藏章都发、失败局只发普通章；syncData 24.37/34.98ms。
## 四之十二、第九十五切片已修（勋章模板二期 + 全量回算）

- 新增三个模板族并逐枚对拍：`GotCharsBeforeTime`（57 枚，`troop.chars[].gainTime` ≤ 截止时间，57/57 一致）、
  `GotItemBeforeTime`（51 枚，`skin.skinTs` / `background.bgs[].unlock` / `avatar.avatar_icon[].ts`，21/21 一致，家具类无时间戳不回算）、
  `CrisisStageScoreSome`（36 枚，常驻 `permanent.point` 24/24 一致、轮换 `temporary.point` 12 枚里 8 枚历史分数已清空）。
- 引擎改为遍历内容包全部 1679 枚勋章（不再只遍历存档已有条目），只在达成时补建官方形状条目；勋章表解析按内容包指针缓存。
- 验证：真实存档种子首次同步 16 处变化（15 既有补发 + 1 集齐章补建）；构造种子四类章全发放、两类反例不入账；
  kill -9 重放 medal sha 一致；syncData 13.97/18.87ms。
- 仍缺数据源：`RecruitCount`（12，缺累计招募计数）、`Building*`（18，缺生产计数器）、`ActivityCoinCost`（45，缺活动代币消耗记录）。
## 四之十三、第九十六切片已修（任务进度事件总线：经济/基建类日常任务）

- 修复面：日常任务 `BuyShopItem` / `NormalGacha` / `BoostNormalGacha` / `ManufactureItem` / `DeliveryOrder` /
  `WorkshopSynthesis` 六个模板此前从不推进（任务引擎只有登录刷新与战斗胜利两个来源）。
- 实现：`mission.rs` 新增 `add_progress_where` / `add_progress_branch` 与 5 个事件入口；接线 `recruit::normal_gacha`、
  `shop_buy::buy_store_good`（普通 + PROGRESS 档位）、`workshop_synth::workshop_synthesis`，以及 shard 的
  `settle_manufacture` / `delivery_order` / `delivery_batch`（live + WAL replay 两处）。
- 验证：真实存档 + 冻结时钟 27 项断言（链式解锁 + 封顶）全绿；kill -9 后同日志重放 `pending_records=23`、stderr 0、逐值一致。
- 仍未接线：`RecoverCharBaseAp`、`VisitBuilding`、`ReceiveSocialPoint`、`GainIntimacy`、`UpgradeChar`、`CharIntimacy`、
  `UpgradeSkill`、`EvolveChar`、`DiyComfort`、`HasRoom`（建造事件）、`StageWithAssistChar`（战斗助战）等模板。

## 四之十四、第九十七切片已修（任务事件：干员养成 / 社交 / 信赖）

第九十六切片接了经建类五族后，日常任务还有五族模板从不推进。本切片按参考实现 `mission/templates/char.ts` 口径接线：

- `UpgradeChar` 分支 0/1（分支 1 读升级后的 `evolvePhase`/`level`）、`EvolveChar` 分支 1、`UpgradeSkill` 分支 0/1；
  接线 `char_growth::upgrade_char` / `evolve_char` 与 `char_ops::upgrade_skill`。
- `ReceiveSocialPoint` 分支 0/1：`social_ops::receive_social_point` 新增 `package` 参数，shard 的 live 与 WAL 重放两处同步传包。
- `GainIntimacy` 分支 0：`battle.rs` 胜利结算与重放的出战干员信赖循环，按 `favor_gain × 出战人数` 累加。

验证：真实存档 + 冻结时钟，A 段 30 项 / B 段 13 项断言全绿（升级 → 5814、精英化 → guide_28、技能 → guide_2、
社交点 → 5815、战斗信赖 → 5819），kill -9 后同日志重放 `pending_records=13`、stderr 0 逐值一致。

仍未接线：`UpgradeChar` 分支 2（累计经验）、`BoostPotential`、`CharIntimacy`、`HasEquipment`、`SquadFormation`、
`EditBusinessCard`、`SetAssistCharList`、`ChangeSquadName`、`RecoverCharBaseAp`、`VisitBuilding`、`DiyComfort`、
建造事件、`StageWithAssistChar`。
## 四之十五、第九十八切片已修（任务模板二期：CharIntimacy + 八个状态事件模板）

- `CharIntimacy`：`mission.rs` 新增 `favor_percent_of`（`favor_table.FavorFrames` → 0-200 百分比）与 `char_intimacy_value`，
  挂到 `evaluate_value`；真实存档 317 名干员可在首同步回算出 `guide_12` = 1/1。
- 九个事件入口：`on_boost_potential` / `on_squad_formation` / `on_change_squad_name` / `on_edit_business_card` /
  `on_set_assist_char_list` / `on_set_building_assist` / `on_send_clue` / `on_visit_building` / `on_recover_char_base_ap`，
  接在 `char_ops::boost_potential`、`quest::{squad_formation,change_squad_name}`、`business_card::edit_name_card`、
  `social_ops::set_assist_char_list`、`settings::set_building_assist`、`clue::send_clue`、`meeting_board::visit_building`、
  `building::tick`；`sendClueAuto` 不计、`editNameCard` 仅在内容变化时计。
- 验证：A 段 36 项 + B 段 17 项全绿，WAL `pending_records=19` 逐值一致；syncData 14.01 / 15.40ms。
- 仍未接：`StageWithAssistChar`（需先给战斗内核加 `assistFriend`）、`DiyComfort`、`CompleteStage` 分支 2-4、`CostAp`、
  `StartInfoShare`、`TakeOverReplay`、`StageWithReplay`、`CompleteBreakReward`、`WorkshopExBonus`、`AccelerateOrder`、
  `GainTeamChar`、`HasEquipment`、`UpgradeSpecialization`、`Rlv2*`。
## 四之十六、第九十九切片已修（战斗任务模板族）

- `mission.rs` 新增 `BattleMissionCtx` + `on_battle_finish` / `on_cost_ap`（替换旧的 `on_battle_win`），覆盖
  `CompleteStage` 分支 0/2/3/4、`StageWithAssistChar`、`StageWithReplay`、`TakeOverReplay`、`CompleteCampaign`、
  `CostAp`、`StageWithEnemyKill`（两种参数形状，按单场最大击杀）。
- 战斗内核：`BattleStartOptions`（usePracticeTicket/assistFriend/isReplay）；凭证 `dnExt.battle.pendingBattle` 增
  `assistFriend`/`isReplay`；`battle_start_replay` 增加 package 与两字段参数；五条标准结算响应/WAL payload 同步。
- 演习分支也派发任务事件（参考实现的 CompleteStage/CompleteStageAnyType 不受 isPractice 门控）。
- 验证：A 段 35 项 + B 段 21 项全绿，kill -9 后 pending_records=26 逐值一致；contract 310/309；build 0 warning。
- 仍未接：`DiyComfort`、`StartInfoShare`、`CompleteBreakReward`、`WorkshopExBonus`、`AccelerateOrder`、
  `GainTeamChar`、`HasEquipment`、`UpgradeSpecialization`、`Rlv2*`。
## 四之十七、第一百切片已修（剩余任务模板族）

- 新增回算：HasEquipment（精二干员装备稀有度/等级命中件数）、UpgradePlayer（status.level）。
- 新增事件：DiyComfort（分支 0 阈值计数 / 分支 1 累计舒适度，按内容包参数）、UpgradeSpecialization（分支 0 +1 / 分支 1 等级门槛）、
  AccelerateOrder、StartInfoShare、WorkshopExBonus、CompleteBreakReward、BattleWithEnemyKill（关卡列表 + 单场击杀 max）。
- 修 bug：加工站实时与重放都绕过 rules 包装 → 切片九十六的 WorkshopSynthesis 事件此前从未派发；已在 shard 两处补齐。
- 仍未做：GainTeamChar（缺势力全员收集/team power 数据）、Rlv2SettleGame*（rlv2 未实现）。
- 验证：A 20 项 + WAL 重启 B 6 项（pending_records=64、stderr 0）+ 专精二次结算 C 3 项全绿；契约 310/309；全仓 build 0 warning。
<a id="medal-counters"></a>
## 四之十八、第一百零一切片已修（勋章事件计数器：招募 / 制造 / 加工族 / 家具主题 / 活动代币）

- 勋章侧最后 34 枚「事件累计」类模板（`RecruitCount` 12、`BuildingManufactureProductTimes` 5、`BuildingRecycleProductCount` 4、
  `BuildingGotFurnitureThemeCount` 5、`BuildingWorkshopSynthesisGroupByID` 4、`ActivityCoinCost` 45 中的模板实现）改为服务端计数器驱动：
  `dnExt.medal.counters.<key>` 累计、`dnExt.medal.baseline.<key>` 冻结基线（避免重放翻倍）。
- 钩子：settleManufacture、applyWorkshopSynthesis（新增 `formula_type`，区分 F_EVOLVE 等族）、finishNormalGacha、templateShop buyGood/buyGoodReplay；
  家具主题改为按 `ThemeId` 回算。
- 覆盖缺口：`BuildingRecycleProductCount` 依赖尚未实现的回收站生产；`ActivityCoinCost` 仅 13/45 个活动有对应模板商店（其余活动商店端点未实现）。
- 验证：42 项断言（A25/B9/C5/D3）全绿，含 kill -9 重放不翻倍、换种子从零计数；syncData 17.16/22.45ms。

## 四之十九、第一百零二切片已修（任务模板 GainTeamChar，势力全员收集）

- 覆盖模板：`GainTeamChar`（`guide_43` / `guide_48`），至此 mission 侧仅剩 `Rlv2SettleGame*`（依赖未实现的 rlv2）无实现路径。
- 语义：势力归属 = 干员 `mainPower` 的 nationId/groupId/teamId 命中 `handbook_team_table`（47 势力、1403 干员中 441 名有归属）；
  获得干员时对「成员全部已拥有」的势力各 +1；目标取 `Param[1]`（1 / 3）。
- 纠错：官方该模板 `progress.target` 恒为 1、value 可到 3，通用写节点把 value 夹到 target 会让进度永远停在 1；
  新增 `set_team_char_node` 保留官方形状。
- 验证：25 项断言（17 live + 7 WAL 重启 + 3 oracle）全绿；oracle 用未裁剪真实存档回算得 1/1、3/1，与官服存档一致；
  kill -9 重启 `pending_records=6`、stderr 0。
- 被否掉的候选（同轮调研结论，避免后人重复踩坑）：`GUIDE_V3` 在 contracts 里没有任何端点、参考实现也无实现；
  战斗掉落四表在本内容包里 `PassRewards/CompleteRewards` 全为 null、`DisplayDetailRewards` 无 `Count`，
  三个参考实现都靠硬编码掉落表猜数量 —— 数据不足以做到「还原官服」，暂不做。
## 四之二十、第一百零三切片已修（信用商店每日轮换，economy D1）

- 审计 economy D1：`/shop/getSocialGoodList` 之前下发 2021-11-06 的静态 10 件（`SOCIAL20211106_`），当日买完不补、跨日不换。
- 语义：官方信用交易所每日 4:00 刷新 10 件 = 1 件干员合同（换满 6 信物后为 10 件物资）+ 9 件随机物资；每件当日限购 1 次；
  折扣 -50%/-75% 为主，仅允许特价的物资可出 -95%/-99%；合同价格按**累计信用消费**升档。
- 实现：新增 `credit_shop.rs`（7 行候选池按日期种子抽选、LCG 确定性、折扣分配、干员合同取 `CreditUnlockGroup` 组序第一个未满 6 信物干员、
  `dnExt.shop.socialDay` 每日重置）；`ShopTables` 加载 `credit-shop-rows.json`；`buySocialGood` 先重置再按当日商品校验，
  合同总限购按 `charPurchase`（`info` 只作当日展示）；`syncData` 与重放都跑 `refresh_daily`。
- 纠错：参考实现用「已购信物档位」推导合同价格（买入即顶到下一档），但官方依据是累计信用消费；本仓以存档 `costSocialPoint` 为准，
  推导只在缺字段时兜底。合同限购若用 `info + count > 剩余量` 会把同日第二次合法购买误拒。
- 验证：64 项断言全绿（A42 live / B9 kill -9 同 WAL 重启 `pending_records=11`、stderr 0 / C13 次日配置重启后 10 件全部换新且零重复）；
  getSocialGoodList p50 1.05 / p95 2.26ms、buySocialGood 1.19 / 6.58ms、syncData 33.76 / 45.30ms（1.31MB）。

## 四之二十一、第一百零四切片已修（限定商店当期卡池生成，economy D2）

- 审计 economy D2：`/shop/getLMTGSGoodList` 下发 2021 年静态夹具 5 件（`LIMITED_23_0_1_*`，代币 `LMTGS_COIN_2301`），
  内容包 `shop_client_table.LimitedShopSchedule`（27 条池→`LMTGSId`/`StartTime`/`EndTime`）0 引用 → 当期池契约买不到东西。
- 语义：限定商店只展示当期 LIMITED 池商品，商品代币 = 当期池寻访数据契约；内容包只给「池 → 契约」映射，商品清单需按卡池详情生成。
  当期池取窗口覆盖 now 的一期、空档回退最近已开放一期；本池 UP 六星各 300 契约、UP 五星各 75 契约、历史限定六星最多 4 个各 300 契约。
- 实现：新增 `crates/dtnext-rules/src/economy/limited_shop.rs`；`GachaTables` 加 `limited_pools`/`current_limited_pool`；
  `/shop/getLMTGSGoodList` 与 `buyLMTGSGood` 共用同一份清单（列表与购买同源），静态表只保留当期池前缀并按 goodId 去重。
- 验证：真实存档 + 冻结 1762500000（`LIMITED_67` 窗口内）38 项断言全绿（A25 + WAL 重放 4 `pending_records=8`、stderr 0 + 空档回退 `LIMITED_64` 9）；
  getLMTGSGoodList p50 0.83 / p95 1.88ms、buyLMTGSGood 0.87 / 3.05ms。

## 四之二十二、第一百零五切片已修（签到月卡订阅奖励 + 改名卡昵称校验，session DEV #4/#5）

- 审计 session #4：`/user/checkIn` 的 `subscriptionRewards` 恒空。根因是内容包 `checkin_table.MonthlySubItem["mCard_1"]` 的值类型
  是 `dict<string, list<MonthlyDailyBonusGroup>>`（class `clz_Torappu_MonthlyDailyBonusGroup`），主键索引的 offset 指向**值向量的长度字段位置**，
  不是记录表也不是字段 soffset；原代码按「记录表 + Value 字段」读 → `has("Value")/has("Items")` 全 false。
- 数据层新增 `List::from_vector(buf, vec_pos, class, schema)` + `Package::record_list(table, field, key)`（containers meta 取 class、索引 offset、
  按类 schema 解 list）；`checkin.rs` 用它读档位列表，取 `StartTime<=now<=EndTime` 的一档（`mCard_1_2`：4003×200 + `ap_supply_lt_80`×1），
  都不覆盖回退最后一档；参考实现硬编码下标 1 只是碰巧命中当前档，不作为语义依据。
- 审计 session #5：`/user/useRenameCard` 先扣卡再 `bind_nick_name` 且忽略返回值、`result` 恒 0。修为：先物品类型白名单
  （`RENAMING_CARD`/`RENAMING_CARD_2`）→ `evaluate_nick_name`，非 0 直接回 `result` 且不写任何状态（不扣卡/不改名），通过后才 `use_item` 扣 1 张并写 `status.nickName`。
- 验证：真实存档种子 + 冻结 1762500000（活跃月卡窗口 + 2020 年过期月卡对照组），40 项断言全绿——A 9（订阅奖励 2 条、delta 落
  `status.diamondShard` 与 `consumable.ap_supply_lt_80`、同日二次空）、B 10（昵称码 2/1/3 且卡不动、非改名卡 400、合法改名 result0 + 扣卡、无卡 400）、
  C 6（kill -9 重启不重复消耗/不发钱、stderr 0）、D 3（过期月卡订阅奖励为空、签到奖励仍发）。延迟 checkIn 0.54/2.61ms、useRenameCard(非法) 0.46/0.61ms；
  契约 310/348/309/348、全仓 build 0 warning。

## 四之二十三、第一百零六切片已修（保全派驻报酬周期 / tally / 扫荡入库，battle DEV #7/#8）

- 审计 battle DEV #7：`/tower/battleFinish` 的 `drop` 恒 `[]`、`isNewRecord` 恒 false、`reward` 不回；DEV #8：`/tower/sweepGame` 不把扫荡报酬入库。
  两者共同缺口是 `climb_tower_table.DetailConst` 的「派驻周期 + 报酬存放上限」语义，参考实现完全未实现（tower-spec R9/R14/R17）。
- 语义：`season.period` = 本月 16 日 04:00（+8）起、共 4 个周期；`cur = cycles_since(season.start) % 4 + 1`，`items = {mod_update_token_1:60, mod_update_token_2:24}`，
  换期重置 `items`，`cur` 4→1 回绕才清 `outer.towers[*].reward[]`（`best/hardBest` 保留）。层报酬取 `levels[layerId].DropInfo.DisplayDropInfo`，
  逐层累加进 `current.reward`，`battleFinish` 回 `drop[{itemId,before,after,max}]`（层内累计值）与 `reward` 区间、`isNewRecord=(coord+1)>best/hardBest`；
  `settleGame` 按本期剩余额度把 tally 入库（首通奖另发、不共用额度），`sweepGame` 逐层累加同一份 drops 后按额度入库。
- 实现：`crates/dtnext-rules/src/game_modes/tower.rs` 新增 `period_start/period_end/cycles_since`（Hinnant 日期换算）、`ensure_period`、`level_drops`/`accumulate_level_drops`、
  `settle_tally`/`sweep_tally`（后者纯计算，避免与调用方双发）、`TallyDrop`；`claim_layer_rewards` 去掉 60/24 库存封顶；新增 `refresh_period` 挂 `syncData` 与 WAL 重放；
  `contracts/endpoints.json` 的 `tower/battleFinish` 响应布局补 `reward/offer/show`；WAL payload 的 `trap` 改存 `[[id,alias],...]`（原先存对象、重放解析恒空）。
- 验证：真实存档 + 冻结 1760000000（season_9 第 2 期，`termTs=1760558399/items 60/24/cur 2`）125 项断言全绿（A 111 六层 drop 累计 20/10 + settle 429/202 + 三次 sweep；
  B 8 额度截断只发 5/3；C 6 周期刷新（4→2 与首期都判为派驻周期回绕并清周期清理记录、`best` 保留）；kill -9 重启 stderr 0；syncData 22.69/25.85ms、sweepGame 0.54/1.14ms。
- 计数校正：按 §二 逐行重算后 battle 为 **35/28/4/1/8**（本次 DEV 6→4、OK 33→35；表头原有的 WEAK/DEV 偏差一并校正），economy 为 **28/16/10/9/3**（第一百零三/一百零四切片改表未同步表头），
  总览合计 **135/83/24/10/15 = 267**。

## 四之二十四、第一百零七切片已修（battleStart 开局条件 / 理智保护期 / 战力提示 + unlockStageFog 协议边界）

- 审计 battle DEF #1：`/quest/battleStart` 只校验解锁链，未用 `stage_table.StageStartConds`（4 条：`main_08-16`/`main_14-19`/`easy_14-19`/`tough_14-19`，
  均 `requireChars=精英二阿米娅`、`excludeAssists=阿米娅`、`isNotPass=true`）与 `ApProtectZoneInfo`（6 条 `TimeRanges` 窗口），`DangerLevel` 也未解析进关卡模型。
- 语义：开局条件要求编队干员 charId 匹配且 `evolvePhase>=need`，`IsNotPass` 只在未通关时校验；保护期 zone 覆盖 now 则不扣理智
  （`isApProtect=1`/`inApProtectPeriod=true`，`apFailReturn` 仍回 21、实退 0）；战力提示按「精英1/精英2 LV.n」与编队 `evolvePhase/level` 比较，
  只置 `notifyPowerScoreNotEnoughIfFailed` 不拒绝。
- 实现：`crates/dtnext-rules/src/combat/battle.rs` 新增 `STAGE_START_CONDS_CONTAINER`/`AP_PROTECT_ZONE_CONTAINER`、`StandardBattleStage.danger_level` 与
  `stage_start_cond`/`squad_char_stats`/`ap_protect_period`/`danger_level_number`/`power_score_not_enough`；`battle_start` 被拒零副作用；shard 侧三字段已透传。
- 审计 battle MISSING-2 改判 OK：CS `UnlockStageFogResponse` 只继承 `PlayerDeltaResponse` 无字段、`PlayerDungeon` 无迷雾字段
  （`D:/develop/DoctorateTs/docs/cs-annotations/types/Torappu-协议与数据-字段类型契约.md:15775-15778`），迷雾由客户端本地维护，参考实现同为 no-op，空 delta 即正确。
- 验证：真实存档种子 + 冻结 1760000000（保护期用 1715000000）66 项断言全绿（A 开局条件与已通关短路、拒绝后重试、kill -9；B 无门槛关卡；C 保护期不扣与窗口外对照；D 战力提示）；
  battleStart p50 0.50 / p95 1.04–1.22ms。
- 计数：battle `35/28/4/1/8` → **37/27/4/1/7**；总览合计 **137/82/24/10/14 = 267**（OK+2、WEAK−1、MISSING−1）。

## 四之二十五、第一百零八切片已修（mission / medal 路由语义：confirmMultiGroup 双字段、活动任务兜底、勋章推送）

- 审计面：`mission` 6 条 + `medal` 2 条此前属「未覆盖」，本轮逐条核对（详见 [mission.md](../audit/mission.md)）。
- **BUG** `/mission/confirmMultiGroupMissionList`：官服抓包（参考实现 `mission-batch.ts:46-58` 注释记录的 R-1786877191677-0085）客户端传 `missionIds`，我们的契约只解析 `missionGroupIds`
  → 批量领取整批静默空转。修法：请求体拆 `mission_ids`(missionIds) + `mission_group_ids`(missionGroupIds, compat)，net/shard/WAL 重放全部透传；
  语义改为「先逐条确认任务、再逐组确认组」，响应 `items` 只含任务奖励（组奖励只进 delta）。
- **MISSING** `confirmMission` 无活动/特勤干员任务兜底：`activity_table.MissionData`（3701 条，如 `55sideActivity_1` 发 `act55side_token_record`、`1arkhubActivity_1` 发 `act1arkhub_token_seal`）
  与 `special_operator_table.NodeUnlockMissionData`（60 条，如 `t_evolve_1`）都不在 `mission_table`，原实现直接空返回 → 奖励永久领不到。修法：查不到 mission_table 时走
  `confirm_data_only_mission`——活动任务发 `Rewards` 并置 `state=3`、奖励含 `act1arkhub_token_seal` 时同步 `activity.ARK_HUB.act1arkhub.coin` 与 `tshop.shop_act1arkhub.coin`；特勤干员任务只置 `state=3`。
- **WEAK** `/medal/rewardMedal` 缺 `medalFinish` 推送：参考实现发奖后推 `pushMessage("medalFinish",{idList:[medalId]})` 让客户端刷新勋章界面；修法：`reward_medal` 返回 `MedalRewardOutcome{items,finished}`，
  shard 在 `finished` 时把 `[{"path":"medalFinish","payload":{"idList":[medalId]}}]` 放进响应 `pushMessage` 字段（与 addonStory/unlock 同通道）。
- 验证：真实存档种子 + 冻结 1760000000，68 项断言全绿（A 活动任务/特勤任务/双字段批量/混合请求/重复幂等/枢纽币双写/勋章推送/setCustomData/kill -9 重放不翻倍；
  B 未知 id 与坏 secret 等协议边界）；confirmMission 0.52/0.75ms、setCustomData 0.40/0.49ms。
- 计数：新增 mission 面 **8** 条判定 **8/0/0/0/0**；总览合计 **137/82/24/10/14 = 267** → **145/82/24/10/14 = 275**，未覆盖 43 → 35 条。
- 遗留（已记入 mission.md）：任务不做登录播种；活动任务只防重复不校验进度（与参考一致）；勋章进度达成（fts 点亮）仍不推 medalFinish；`setCustomData` index 校验严于参考。

## 四之二十六、第一百零九切片已修（任务播种与周期刷新语义：SPECIAL_OPERATOR / 特勤周任务 / DAILY 换组 / WEEKLY 全量）

- 审计面：第一百零八切片遗留 #1「任务不做登录播种」（见 [mission.md](../audit/mission.md) 细节 4）。判定计数不变——mission 面 8 条此前已全 OK，本轮补的是参考实现里登录必做的**实现缺口**。
- 参考语义（DoctorateTs `mission/logic.ts` init/dailyRefresh/weeklyRefresh、`user/status.ts` refreshTime）：init 幂等补 `SPECIAL_OPERATOR`（`NodeUnlockMissionData` 60 条，`state=1`/`progress=[]`）
  与 `SPECIAL_OPERATOR_WEEKLY`（`SoCharMissionGroupInfo` 当期组，gate 为 `ConstData.WeeklyTaskBoardUnlock` 关卡已通关）；dailyRefresh 删旧组、按当期组整桶重建（链头 `state=2`）；
  weeklyRefresh 播种全部 `type=WEEKLY` 并整体重建特勤周任务桶，同时清点数与里程碑标记；驱动锚是 `status.lastRefreshTs`（04:00 边界）。
- 旧实现问题：自造 dnExt `mission.dailyDay/weeklyWeek` 判周期，`reset_bucket` 只重置**已有**条目 → 新号不播种、跨天换组后旧组残留、特勤两桶永不出现。
- 修法：`mission.rs` 改为以 `status.lastRefreshTs` 为锚（判完写回 now，客户端可见）；新增 `daily_period_groups`（任务组+奖励组一次取，星期几按 UTC+8）、`seed_target`/`seed_node`、
  `reseed_group_bucket`/`reseed_daily`/`reseed_weekly`、`special_operator_board_unlocked`/`active_special_operator_weekly_ids`/`seed_special_operator_weekly`/`seed_special_operator`。
  目标值取模板 `Param[1]`（`CompleteStageAnyType` 的 `Param[2]` 是星数）、`NormalGacha`/`StageWithAssistChar` 取 `Param[2]`、未知模板兜底最大正整数；链头 = `PreMissionIds` 空。
- 数据实测：`daily_g_66` 29 条 / `weekly_g_7` 32 条（13 条链）/ 当期特勤周任务 3 条（目标 500/1000/1）/ `NodeUnlockMissionData` 60 条 / `Missions` 1208 条。
- 验证：真实存档种子 + 冻结 1760000000，58 项断言全绿（首同步四桶条数与目标多重集、任务板未解锁清桶、同日只补缺失、跨天换组且 WEEKLY 不变、跨周重建与点数清零、
  链式解锁、kill -9 重放不重复播种、四次运行 stderr 0）；syncData p50 21.27 / p95 32.00ms。
- 仍未做：`ACTIVITY` 桶不播种（官方初始为空）；`status.lastOnlineTs` 不随刷新更新。

## 四之二十七、第一百一十切片（勋章模板回算：危机合约族 81 枚）

- 审计面：mission 6 + medal 2 的判定**不变**（仍 **145/82/24/10/14 = 275**，未覆盖 35）；本切片补的是勋章引擎的**模板覆盖**，属实现缺口而非路由判定变更。
  详见 [mission.md](../audit/mission.md) 细节 5。
- 现状：`crates/dtnext-rules/src/progression/medal_progress.rs` 原覆盖 23 个 `template`；内容包 1679 枚勋章共 175 个标签，未覆盖里最大的一族是危机合约——
  `CrisisV2NodeSome` 25 / `CrisisTaskSome` 24 / `CrisisV2DimScoreTotal` 15 / `CrisisUnlockPermRuneSome` 12 / `CrisisV2DimScoreSome` 5（81 枚进度恒 0）。
- 口径（参考 DoctorateTs `medal/handlers/crisis.ts`、`crisis/crisis-v2.ts`、`crisis/crisis-v2-score.ts`、`crisis/crisis-v1-claims.ts:136-160`，官服存档对拍校准）：
  节点族达成 = 存档 `state ≥ 1`（主测试地 `permanent.{challenge,runePack,reward.<id>.state}`、轮换图 `temporary.<map>.challenge`，主测试地 mapId 由 `pack_*`/`reward_*` 节点反推）；
  分数族比「单局六维之和」（`DimScoreTotal` 门槛 300/600/620）与 `max(scoreSingle)`（`DimScoreSome` 100）；`CrisisTaskSome` 看 `taskList.<id>.fts > 0`；
  `CrisisUnlockPermRuneSome` 数「清单内等级 ≥ 1 的词条条数」（官服已达成样本 6/5/4/6/4 全 ≥ 4，未达成 0；按「等级 = 3」会全部误判）。
- 验证：39 项断言全绿——A 官服存档 81 枚 done 全对拍 0 差异/0 缺失/0 虚构/0 回退、已达成 `val` 逐字节不变、二次同步稳定；
  B 合成档 present 12 / absent 10、超额进度保留（3/1、7/1）、kill -9 后逐字节稳定；C 删 `crisis`/`crisisV2` 分区后 81 枚不建条目；四组 stderr 均 0 字节；syncData p50 23.31 / p95 26.48ms。
- 仍未做：`TotalSimpleTokenCount`/`PassStageWithSimpleToken*`/`PassStageKilled` 等依赖战斗过程累积的族（需在结算时记账）；`Rlv2*/Sbv2*/Sbv3*` 肉鸽/沙盒族需要各自分区语义。

## 四之二十八、第一百一十一切片（勋章单场战斗统计族 7 个模板 89 枚）

- 审计面：mission 6 + medal 2 的判定**不变**（仍 **145/82/24/10/14 = 275**，未覆盖 35）；本切片补的是勋章引擎的**模板覆盖与结算记账**，属实现缺口而非路由判定变更。
  详见 [mission.md](../audit/mission.md) 细节 6。
- 现状：`medal_progress.rs` 在第一百一十切片后覆盖 28 个 `template`；内容包 1679 枚勋章里数量最多的未覆盖族是单场战斗统计——
  `PassStageKilled` 14 / `PassStageKilledLess` 4 / `PassStageWithSimpleCountMore` 17 / `PassStageWithSimpleCountLess` 15 /
  `PassStageWithSimpleTokenCountMore` 16 / `PassStageWithSimpleTokenCountLess` 21 / `PassStageWithSimpleTokenCountMax` 2（89 枚，官服存档已达成 51），进度此前恒 0。
- 判据：89 枚已达成样本全部 `val=[]` 只有 `fts`（无进度条的即时章）⇒ 达成型「本场满足即点亮」——
  本场 `completeState >= param[0]` 且 `stageId == param[1]`，再比统计量：`PassStageKilled` 是 `enemyStats` 中 `param[2]` 清单求和 ≥ `param[3]`（`…Less` 为 ≤）、
  `PassStageWithSimpleCountMore/Less` 按 `(enemyId, counterType)` 求和比 `param[4]`、`TokenCountMore/Less` 与 `TokenCountMax` 按 `extraBattleInfo` token 求和比阈值。
  统计两路来源不同：`enemyStats` 是数组（`Key.enemyId/counterType`）、`extraBattleInfo` 是对象 map（非数值 token 按出现 1 次计）。
- 与参考实现的分歧：DoctorateTs `stage.ts` 把 `…Less` 族实现成「累计场次、目标 = 最后一个参数」、`CountMore` 也按场次累加；
  官服 `val=[]` 形状与「完成一次且至多/至少 N」的描述都指向单场阈值，未照抄。`TotalSimpleTokenCount` / `PassStageKilledTotal` 等活动累计型族目标值不等于 `unlockParam`，目标推导不明，本轮不做。
- 修法：`medal_progress.rs` 新增 `BATTLE_MEDAL_TEMPLATES`、`BattleMedalStats`、`enemy_stat_value`/`token_stat_value`/`stage_in_spec`/`battle_template_done`、
  `record_battle_stats`（未达成且达标才写 `{id,val:[],fts:now,rts:-1}`，进 delta）与 `apply_battle_medals`（重放幂等补 `fts`）；
  `battle.rs` 的 `StandardBattleFinishOutcome` 增 `medals`、胜利分支调记账；shard 新增 WAL op **210 `OP_MEDAL_BATTLE_ACHIEVE`**（5 个结算 route 各记一条 + 重放臂），不扩 5 个 finish payload。
- 验证：真实存档种子 + 冻结 1760000000，435 项断言全绿（击杀/0 击杀、重复 battleId 被拒、门槛与关卡不符、六族阈值两侧、已达成不覆盖、kill -9 靠 op 210 重放恢复、
  官服存档 51 枚与全部条目逐字节不变、四组 stderr 0）；battleStart p50 2.03 / p95 2.47ms、battleFinish p50 3.97 / p95 6.29ms。
- 仍未做：`Rlv2`/`Sbv2`/`Sbv3` 肉鸽与沙盒族（需各自分区/局内事件语义）；勋章进度达成（`fts` 点亮）仍不推 `medalFinish`（见 mission.md 遗留 3）。

## 四之二十九、第一百一十二切片（社交 wire：getFriendAndRequestSendList / getFriendList alias）

- 审计面：session #30 `/social/getFriendAndRequestSendList` DEV→OK、#31 `/social/getFriendList` 仍 WEAK（alias 部分已修）；session 由 `25/29/2/0/2` 变为 **27/28/1/0/2**，总览合计仍 **145/82/24/10/14 = 275**。详见 [session.md](../audit/session.md)。
- 判据：客户端 `GetFriendAndRequestSendListResponse` 不继承 `PlayerDeltaResponse`（只有 `friendsList:[{uid,friendAlias}]` + `requestSendIdList`）、请求类零字段；未改动的 `contracts/type-map.json` 本就如此声明 ⇒ 原实现多塞 `friends/friendAlias/resultIdList` + 完整 profile + delta 是硬错。
- 修法：`server.rs` 该路由改为 plain envelope、严格两键、`requestSendIdList` 取 `SocialState::sent_request_targets`（非好友且目标收件箱仍有我，ts 升序去重）；`getFriendList` 的 `friendAlias` 按请求 `idList` 顺序逐项取、`resultIdList` 回显。`contracts` 清空请求体、envelope 改 plain、type_source 改 client；`contract-gen` 放宽非 delta envelope 的 delta 个数（0..1）并把布局校验改比 wire 名。
- 验证：独立探针 39 项 + QA 复核 69 项全绿；延迟 p50 0.80 / p95 1.39ms；契约 310/348/309/348、build 0 warning。

## 四之三十、第一百一十三切片（/user/buyAp 数据驱动 + mailCollection 审计纠正）

- 审计面：session #4 `/user/buyAp` WEAK→OK；#47 `/mailCollection/getList` 保留 DEV 但改判因由（`collections`/`extra` 的 wire 键被客户端 `[JsonProperty]` 证实正确，原判字段名错是假阳性）；session 计数见四之二十九。
- 判据：内容包 `gamedata_const` 有 `BuyApTimeNoLimitFlag=true` / `ApBuyThreshold=999` / `OneDiamondAp=135`（PascalCase，slot 68/70/90/134）；PRTS 理智页「最多恢复至 999 点理智，若有溢出 999 点理智的可能性则无法使用」且无每日次数限制。
- 修法：`user_profile.rs::buy_ap` 先按阈值判溢出（`ap+OneDiamondAp > ApBuyThreshold` ⇒ result:1 空增量、不扣石），flag=true 时跳过每日额度（旧包 false 保留 10 次+跨天惰性重置），源石不足仍 400；#47 零代码改动。
- 验证：探针 70 项 + QA 复核全绿（真实档 853→988、二买 result:1、kill -9 后仍 result:1、ap=864 恰 999 允许、diamond=0 双 400）；延迟 p50 0.58 / p95 1.22ms。

## 四之三十一、第一百一十四切片（`status.lastOnlineTs` 同事务推进 + ACTIVITY 桶结论）

- 审计面：mission 族遗留 3（`status.lastOnlineTs` 不更新）；遗留 1（ACTIVITY 桶不播种）复核为**误判**并结案。
- 证据：`D:/develop/dts-perf-base-r2/lua/server/rules/user/status.lua` 的 `refreshTime` 同一事务写 `lastRefreshTs`/`lastOnlineTs`；真实官服档两字段相等 `1786248546`；参考实现 `timerefresh.lua:155-205` 用 `lastOnlineTs` 做 60s 节流。ACTIVITY 桶在真实存档为 0 条（DAILY 29/WEEKLY 32/GUIDE 72/MAIN 82/SUB 262），活动任务由活动路由按需写入。
- 修法：`mission.rs` 的 `reset_periodic` 在 `last != now` 分支里与 `lastRefreshTs` 同事务写 `lastOnlineTs`。**（第一百五十七切片按官服证据改判：只在登录/新会话时写 `lastOnlineTs`、只在跨天时写 `lastRefreshTs`，见四之七十七）**
- 验证：18 项断言（首同步同写、二次同步稳定、换冻结时间重启推进、kill -9 持久、stderr 0 字节）。
- 计数：mission 面仍 `8/0/0/0/0`；总览合计 **145/82/24/10/14 = 275**（不变）。

## 四之三十二、第一百一十五切片（社交限额与助战校验：好友 115 / 每日申请 100 / 星标 5 / 助战 3 槽）

- 审计面：session #37 `/social/sendFriendRequest` WEAK→OK、#38 `/social/setAssistCharList` WEAK→OK、#34 `/social/processFriendRequest` 补「接受时校验双方好友数上限」；social 族 `6/7/0/0/0` → **8/5/0/0/0**。
- 证据：`gamedata_const` 实测 `BaseMaxFriendNum=115`、`FriendAddUidLimit=100`、`MaxStarFriendNum=5`、`RequestSameFriendCd=14400`、`FriendAssistRarityLimit=[4,-1,-1]`；**助战可设置槽位 = 3 不是 9**（官服存档 `assistCharList` 恰 3 项、槽 0 = TIER_5、槽 1/2 = TIER_6 与 `[4,-1,-1]` 逐槽吻合）；`MaxSquadAssistDisplayNum=9` 是客户端 `FriendAssistState.cs:99-138` 展示的提供者数上限。
- 修法：每日申请数按 `request_log` 当日 04:00 日界的不同目标计数（同目标重发不占额）；好友数在接受时校验双方（超限 400、申请保留）；星标上限参数化；助战校验槽位数/逐槽稀有度/重复/归属（缺包回退实测值）；拒绝统一 400 + 中文 msg。
- 验证：实现者 40 项 + QA2 独立 148 项断言全绿（115/116 边界、100/101 边界、04:00 日界、14400 冷却边界、星标截断、助战 9 组反向用例、SIGKILL 重启持久、WAL 重放 warn+skip）。
- 计数：session `27/28/1/0/2` → **29/26/1/0/2**；总览合计 **147/80/24/10/14 = 275**（不变）。
- 遗留：官方拒绝语义是否走业务 `result` 未能取证；`friendAddUidLimit` 精确语义；常量仍编译期硬编码；信用上限 300 未实现。

## 四之三十三、第一百一十六切片（勋章首次达成的 `medalFinish` 推送，口径收紧）

- 审计面：medal 2 条判定不变（仍 **147/80/24/10/14 = 275**）；本切片补的是「勋章达成时的推送」这一实现缺口，并为第一百零八切片已实现的 `rewardMedal` 推送补上达成侧时机。
- 证据：客户端 `SyncDataResponse : PlayerInitResponse` 有基类字段 `pushMessage`；官方 Lua `D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua` 的 `Medal.PushCompleted` 注释：`medalFinish` 只写在 `rewardMedal` 里、`rewardMedal` 只被 `onMedalComplete` 在勋章**有 `medalRewardGroup`** 时调用 ⇒ 无奖励组的章完成时不推；金本 syncData 的 `pushMessage` 只有 `serverNotice`。
- 修法：`MedalDef.has_reward_group`（内容包 1679 枚仅 `medal_player_recruitcount_03/_05` 两枚非空），首次写 `fts` 时只把带奖励组的章收进推送列表；syncData 响应追加 `pushMessage:{medalFinish:{idList}}`，带推送响应不写缓存、WAL 重放不重推。
- 验证：实现者 16 项 + QA2 独立 45 项断言全绿（推送集合/无奖励组不推/gzip 一致/最小存档无键/重放不重推/真实档不误推）。
- 遗留：推送时机差（官服完成瞬间 vs 本仓下次 syncData）、battleFinish 路径不推、断连丢提示、`type-map.json` 未列 `pushMessage`。

## 四之三十四、第一百一十七切片（累计型战斗统计勋章 2 族 32 枚）

- 审计面：medal 2 条判定不变（仍 **147/80/24/10/14 = 275**，未覆盖 35）；本切片补的是勋章引擎的模板覆盖（累计型），属实现缺口。
- 证据：`medal_table.MedalPerData.GetMethod` 官方文案定义两族语义；客户端 `data_buff_templates.json` 的 `LogExtraBattleInfo._key` 证实统计键来自战报 `extraBattleInfo`；真实官服档对拍发现**目标位「首次写入冻结」**（`37side_10`=100 vs 现包 75、`40side_10/105`=15/30 vs 现包 10/20、`38side_07`=200 vs 现包 150），param 第 4 段是排除关卡清单。
- 修法：结算时把本场增量记账到 `dnExt.medal.counters.<key>`（模板|活动|统计键），刷新按「存档基线 + 计数器」判达标；WAL op 210 payload 扩为 `{medalIds,counters,vals}`。
- 验证：真实档 32 枚 `val/fts/rts` 与官服零差异、19→20 跨目标、排除关/失败/演习不计数、kill -9 重放不翻倍（46 项断言全绿）。
- 覆盖：引擎模板 35 → **37**，覆盖勋章 1249 → **1281**（76.3%）；剩余族盘点见 `docs/research/medal-template-roadmap.md`。

## 四之三十五、第一百一十八切片（`/charBuild/upgradeSkill` 精英化前置 + 条件链对拍）

- 审计面：charBuild 属**未覆盖**的 24 条（未覆盖 35 之一），本切片不在既有判定表内新增行；其余条件链（battle/roster 已审部分）判定不变，合计仍 **275**。
- 真实缺陷（已修）：`upgrade_skill` 未校验 `AllSkillLvlup.UnlockCond` —— E0 干员可把技能从 4 级升到 5/6/7 级（数据实测 5/6/7 级各 506 条要求 `PHASE_1`，2/3/4 级无门槛，**无任何档位要求 PHASE_2**；参考实现注释「7 级需精二」与数据不符，以数据为准）。
- 对拍矩阵：49 项断言 / 11 个冷启动实例 / 11 份构造种子——技能档位（E0 封顶 4 级、E1 全放行、非法/未知拒绝）、`battleStart` 的 `UnlockCondition` PASS=2/COMPLETE=3（含 `#f#`、活动关、k=0..3 边界）、`finishStoryStage` 锚点链（`st_08-03`→`main_08-05`、`noCostCnt` 幂等、未知关 result 1、无条件关不播种）、`campaignV2` 关卡闸门；修复前 45/47，修复后 49/49。
- 已排查未改（记入 `docs/audit/mission.md`/NOTES）：无条件关不播种、battleStart 不校验 presence、`mainStageProgress` 不推进（`StageType` None）、`finishStoryStage` 不校验 `st_` 前缀、storyreview 无播种；数据侧 `CLIMB_TOWER` 0 条 `UnlockCondition`、`ExtraCondition` 全表空。
- 风险：拒绝口径 200 空 delta（参考实现抛 400）；WAL 重放路径未覆盖该拒绝；内容包 2/1/1 个技能档位缺 `UnlockCond`（按 0 放行）。

## 四之三十六、第一百一十九切片（单场战斗统计勋章 39 枚 / 14 模板 + WAL 重放顺序缺陷）

- 审计面：medal 判定不变（仍 **147/80/24/10/14 = 275**，未覆盖 35）；本切片补勋章引擎模板覆盖（单场战斗统计族）。
- 数据判据：14 个模板的 `unlockParam` 形状与判定全部对齐参考实现 `stage.ts` handler；`extraBattleInfo` 复合键按参数子串聚合（与 DoctoratePy `mission.py:380-399` 同口径）；`enemyStats` 精确/宽松两种匹配口径分别实现；`LessDeploy` 是严格 `<`；写档形状按真实档分两类（多数 `[[1,1]]`，LessDeploy 与 DetailDiffCountMore 写 `[]`）。
- 跳过：3 模板 6 枚（ReedResidue 3、DeadInLess 2、WithoutBossShield 1）——参考实现是占位、无战报统计键 wire 证据；跳过不产生对拍差异。
- 跨切片缺陷修复：WAL op 210 重放顺序「先 val 后 fts」导致 `entry_done` 判真后 fts 补不回（kill -9 后累计型勋章有进度没点亮），改为 counters→medals（补 fts）→vals，第一百一十七切片两族同时修复。
- 验证：真实档 26 枚零差异 + 12 模板正反例 + 写档形状 + SIGKILL 恢复（49 项断言全绿）；battleFinish p50 2.88ms / p95 4.43ms。
- 覆盖：引擎模板 37 → **51**，覆盖 1281 → **1320** 枚（78.6%）；剩余 122 模板 279 枚。

## 四之三十七、第一百二十切片（危机 V1 分数章 / 复刻轮换 / 签到累计 / 战役消费 32 枚）

- 审计面：medal 判定不变（仍 **147/80/24/10/14 = 275**）；本切片补勋章引擎模板覆盖 4 个族。
- 判据：`CrisisStageScoreBeforeTime` 用 `point≥18` + 同步时刻 ≤ deadline（不用 pointList 领奖时间）；`RecalRuneStageScoreSome` 读 recalRune record；`TotalCheckinCount` 取 `max(showCount, 冻结基线+计数器)`；`CampaignsDiamondLimit` 需分区+参战记录+`campaignTotalFee>=1800`。跳过 `CrisisTempClearSome` 12（依赖本仓不写的事件）与 2 枚无源章。
- 验证：真实档 32 枚零差异、危机/复刻/战役三态、签到双计防护与 SIGKILL 重放（30 项断言全绿）。
- 重要偏差（第一百二十三切片已逐族修正）：修前实测真实档首同步有 **15 枚**差异（不是 16/17）：`PassStageSome` 13 + `CharPotential` 1 + `JoinGameDays` 1；12 枚点亮 `fts`、3 枚仅改写 `val`，`stage_complete_02` 自第一百二十一 切片后已不补建。根因：PassStageSome 官服事件驱动（活动期通关才累加）、CharPotential 潜能换算判据错（官方「满潜」= `potentialRank>=5`，旧实现 `rank+1`）、JoinGameDays 时间驱动（官方登录按日历日差推进，真实档 1729/1825 是导入冻结值）。修法与验证见「四之四十」。
- 覆盖：引擎模板 51 → **55**，覆盖 1320 → **1352** 枚（80.5%）。

## 四之三十八、第一百二十一 切片（集齐章 `PreMedalIdList` 事件驱动）

- 审计面：medal 判定不变（仍 **147/80/24/10/14 = 275**）；本切片补「空 `Template` 80 枚」通路。
- 证据：空 `Template` 集合 == `PreMedalIdList` 非空集合（80/80 重合）；官服 17 枚已达成章的 `fts` 与最后前置章 `fts` 逐秒相等，`stage_complete_02` 至今未达成 ⇒ 事件驱动、登录不回溯；客户端无发章入口。
- 修法：`refresh_medals` 记录本轮首次点亮集合，第二轮逐枚门控「任一前置章本轮首次点亮」；修掉原实现每次 syncData 补建 `stage_complete_02` 的偏差。
- 验证：真实档 80 枚逐键对拍一致 + relight 同轮点亮 + 稳定/重启/缺前置不点亮（26 项断言全绿）。
- 覆盖：1352 → **1432** 枚（85.3%）；剩余 118 模板 167 枚（活动 120、rlv2/sbv 89 中的剩余部分等）。

## 四之三十九、第一百二十二切片（mission 引擎数据口径对齐）

- 审计面：mission 判定不变（仍 8/8 OK）；本切片修的是**引擎口径**（判定依据从「猜」改为内容包+真实档对拍）。
- 目标位：`target_of` 按模板参数位取 target（内容包 1208 条参数 + 真实档 477 条节点 **0 差异**），播种/链式/回算共用；旧「最大正整数」会把 `sub_163` 写成 5000（官方 2）。
- 回算：`HasChar` 补精英阶段门槛并返回计数；`Profession` 是 int 枚举（旧实现按字符串读恒空 ⇒ 带职业筛选任务永不完成）；`HasRoom`/`HasEquipment` 计数口径。
- 事件/领取不夹取：真实档已领取条目存在 `value>target`（`guide_66`=22795/500 等），事件 `+=`、领取 `max(value,target)`、回算只增不减。
- 周期：`rewards.DAILY/WEEKLY` 整表替换为当期奖励组档位 id（真实档形状），旧期 id 不保留；兑换只接受当期组。
- 解锁链：内容包 `UnlockCondition` 只有 `StageCondition`（59 条），通关后补扫 state1→2 + 补跑 SUB 组解锁（组头索引缓存）。
- 特勤干员播种：两桶改为按「拥有对应特勤干员」播种（真实档无 SO 干员也无这两桶）；旧桶不删。
- ACTIVITY 盲发按证据保留（`CountEndTs` 3673/3701 为 -1、无进度源；收紧需与活动播种+新端点一起落地）。
- 验证：87 断言全绿；build 0 warning；contract 310/348/309/348；syncData 无回退、battleFinish +0.5ms（解锁 sweep）。

## 四之四十、第一百二十三切片（勋章事件驱动与回算误点亮逐族修正）

- 审计面：medal 判定不变（仍 2/2 OK）；本切片修**回算误点亮**与**事件丢失**。
- 修前真实档首同步实测 **15 枚**差异（不是 16/17）：`PassStageSome` 13 + `CharPotential` 1 + `JoinGameDays` 1（12 枚点亮 fts、3 枚仅改写 val；`stage_complete_02` 已由切片 121 门控）。
- `PassStageSome`：官服活动期按通关事件累加、活动外复刻/重打不推进（真实档 13d5_06=3/8 而 8 关全 state=3）。改事件驱动，窗口取 `activity_table.BasicInfo.StartTime/EndTime`，半程进度进 WAL op210 `vals`。
- `CharPotential`：「满潜」= `potentialRank>=param[1]`（旧 `rank+1` 误计 rank4；`_01/_02/_03` 三枚官服 val 交叉验证）。
- `JoinGameDays`：官方 syncData 按 **1-based UTC+8 日历日差**推进（官服 `joingame_01..05` fts 5/5 证据），只推进存档已有条目；真实档 1729/1825 是 2025-04 导入冻结值。
- 集齐章事件丢失（QA4 M1）：直写 fts 路径落 `dnExt.medal.pendingFinished`，refresh 并入 `newly_finished` 后清空，WAL 重放臂同样落 pending；补嵌套前置不动点。
- 覆盖扩展：`SimpleTokenCountMoreInManyStages` 1 枚；模板 55→56、覆盖 1432→**1433**（85.4%）。
- 保留：`CrisisUseAssist`/`CrisisV2UseAssist` 17（危机自带结算内核+外部赛季映射）、`FullPotentialOverflow`/`PermUpgrade` 2（无数据源）、`medalFinish` 事件时机（完成事件端点契约无 pushMessage）。
- 验证：54 断言全绿（真实档 PassStageSome 13 + CharPotential 1 零差异、694 枚已达成不变、dual-clock 双口径、M1 live/WAL/SIGKILL、活动窗口内外）；qa4 反向探针 B4 转 PASS。

## 四之四十一、第一百二十四切片（解锁/条件链门控）

- 审计面：条件链读写两侧系统盘点（26 行证据表见 `tmp/slice-unlock/NOTES.md`）。
- **BUG 已修（免费源石）**：`finishStoryStage` 只查关卡存在 → 任意一关可置 state=3 并白拿 4002×1。改为要求 `StageData.IsStoryOnly==true`（208 关，不用 `st_` 前缀以免误杀活动剧情关），奖励改读 `StageDropInfo.DisplayDetailRewards` DropType∈{1,8}（197/208 剧情关恰为 4002×1，`spst_*` 走 getCowLevelReward 不重复发）。
- **DEV 已修（未开放关卡可玩）**：`battleStart`/`finishStoryStage` 增加 `stage_table.StageValidInfo` 开放窗口门，只拒绝「窗口整段仍在未来」的关（未上线活动/新章节/突袭关），拒绝口径与 UnlockCondition 一致（result=1、不扣理智、不转凭证、不写档、不落 WAL）；**有意不校验 EndTs**（私服「已结束活动仍可游玩」定位，Lead 裁决保留）。
- **DEV 已修（解锁链免理智次数）**：解锁链新条目 `noCostCnt` 恒 0（旧照抄参考实现 noCostByMarker 写 1 ⇒ 每关多一次免理智；真实档 276 个「已解锁未打过」条目里 271 个为 0）。
- **DEV 已修（非法 state/重复首通）**：`completeState` 边界按 CS 枚举收敛（`PlayerBattleRank` 无 4、`PlayerStageState` 0..3），落档夹到 3、首通只看首次 3 星、`completeTimes` 只按 2/3 累加——旧实现会把 state 写成 4 并可用 3/4 星交替反复触发首通奖励。
- **DEV 已修（剧情回顾绕过）**：`unlockStoryByCoin` 按 `StoryReviews[group].InfoUnlockDatas[].UnLockType` 门控，只允许 `USE_ITEM`（132 条）并按数据 `CostItemId/Count` 扣（实测恒事相碎片×1）；旧实现任意剧情 1 碎片可解，绕过 STAGE_CLEAR/BY_START_TIME 进度。shard live/WAL 重放同源传 package。
- 保留/已修后续：**模组任务引擎已由第一百二十七切片补上**（`uniequip_table.MissionList` 978 条 → 30 模板/962 条可推进，op211 WAL；见「四之四十四」）；storyreview 播种仍 MISSING、tower 困难解锁（无数据字段/证据）、`getCowLevelReward` 的 `[1,1]` 变体。
- 验证：47 断言全绿（真实档 dungeon/storyreview/diamond 逐字节不变、身份/奖励/幂等/WAL、窗口放行拒绝、解锁链 noCostCnt、cs=4 边界、storyreview 门控、UnlockCondition 枚举口径不回退）；build 0 warning、contract 310/348/309/348。



## 四之四十二、第一百二十五切片（economy 剩余项：异常礼包/首充口径/templateShop 窗口/凭证区轮转）

- 审计面：economy 判定按表逐行重算不变；本切片修 audit P0 的**剩余部分**（1/2 已由更早切片修复，本轮补防护；3 补 HS/CLASSIC；新增 D3）。
- **异常礼包双入口 fail-closed**：夹具 `CS_6`（diamondNum=doubleCount=99999，测试礼包）加载期剔除 + `buy_cash_good` 购买/发货前复核（`diamondNum∈1..=1000`、`doubleCount∈{0,2×diamondNum}` 或特例 `(1,3)`）；`/shop/buyCashGood` 与 `/pay/confirmOrder` 同源拦截。pay 的免支付 fake 模式改受 `shop_free_cash` 配置门控（默认 real，未 paid 订单拒发）。
- **首充口径裁决**：PRTS 源石交易所原文证明 `doubleCount` = 首充到手总量（￥6=3、￥30=12、￥648=260；非首充 `diamondNum+plusNum`），audit 初稿「doubleCount+plusNum」被否。
- **templateShop/getGoodList 只读回归** + **buyGood 营业窗口/分组解锁**：窗口以内容包 `activity_table.BasicInfo.TemplateShopId → [StartTime, RewardEndTime]` 权威（115 条），外置表兜底；`preGroup` 前一组买完才解锁；窗口外/未解锁 `result:1` 零副作用。
- **凭证区轮转**：LS（既有）+ 本轮 HS（info/progressInfo）、CLASSIC（progressInfo）每月 1 日 04:00 惰性轮转（dnExt 月键、幂等、WAL 一致）；ES/REP 批次缺数据保留；**D3**：Extra 列表不再顺移过期窗口（`goodEndTime=-1` 无期限），购买侧按原始窗口拒绝。
- 验证：`tmp/slice-economy-p0/probe.mjs` **55 断言全绿**（双入口 CS_6、CS_1/2 首充、pay 两配置、窗口/解锁、跨月轮转+SIGKILL、Extra 窗口）；真实档首同步预期差异仅 `shop.LS/HS/CLASSIC` 跨月轮转与 SOCIAL 日刷新，`tshop` 逐字节不变；build 0 warning、contract 310/348/309/348。

## 四之四十三、第一百二十六切片（crisisV2 战报验证计分；crisisV1 奖励保留）

- 审计面：battle 判定按表重算后 1 条 BUG 与 1 条 DEV 收口（`hasBattleReplay`/`recalRune` 已在更早切片修复，本轮回归）。
- **DEV 已修 crisisV2**：客户端 `CommonFinishBattleRequest.data` 是 AES 战报（含 completeState），`battleLog` 只是 BattleLogger.Journal（无星级，不能计分）；net 从原始 body 提取 `data` 透传（契约形状不变），rules 先验后算：缺/坏 data 400 且不消费 `v2Pending`，仅 `completeState>=3` 计分，合法非通关消费上下文不写分；`runeCount` 按非空 runeId 数；WAL 增 `cleared` 兼容旧记录。
- **MISSING 保留 crisisV1 兑奖**：外置 `data/crisis` 无 reward/items、内容包 `crisis_table` 无 challenge 奖励定义、参考实现也只写时间戳 ⇒ 保留「只写时间戳、items 恒空」，不臆造（后续需补奖励表）。
- 验证：`tmp/slice-battle-p0/probe.mjs` **43 断言全绿**（cs=3 计分与独立复算、cs=2 不计分、坏/缺 data 400+pending 保留、已结算再 finish 400、SIGKILL 重放、saveReplay/recalRune 回归、真实档 crisis/crisisV2 不变）；build 0 warning、contract 不变。

## 四之四十四、第一百二十七切片（模组 uniequip 任务引擎：MissionList 978 条可推进）

- 审计面：解锁/条件链遗留 MISSING「模组任务引擎」收口——`equipment.missions` 此前全仓无写入点，新模组永远解锁不了。
- 实现：内容包 `uniequip_table.MissionList` 978 条 / 32 模板 → **30 模板 / 962 条（98.4%）**（SUM 8 族 358 条、FIELD 8 族 119 条、ONCE 14 族 485 条）；战报统计 `totalDamage/charAdvancedStats/charStats/skillTrigStats/extraBattleInfo`（逐干员 `KILL_COUNT` 归因）在标准战斗结算推进未完成任务，SUM 不夹取、FIELD 计场次、ONCE 要求指定关三星+干员上场+统计阈值；缺统计 fail-closed，不写未命中/未拥有/已完成/已解锁模组条目（真实档 329 已解锁模组而 `equipment.missions={}` 的证据）。
- WAL：新增 op **211** `OP_EQUIP_MISSION_PROGRESS`（payload `{missions:[[id,value,target]]}`，5 个标准结算 route 与 op210 同款），live/replay 共用 `apply_advances`、旧 WAL 兼容。
- 跳过 2 模板 16 条（`EquipmentDeployCharOrder`/`EquipmentDeployOneNoEvac`，依赖「第一位部署干员」顺序，战报无 wire 字段，不伪造）。
- 验证：`tmp/slice-equip-mission/probe.mjs` **37 断言全绿**（真实档首同步 equipment 仍 `{}`、SUM/FIELD/ONCE/击杀正反例、演习/失败/缺统计不推进、op211 SIGKILL 重放不丢不重、两任务完成→`unlockEquipment` 成功扣 ItemCost、已解锁模组不推进）；build 0 warning、contract 不变。



## 四之四十五、第一百二十八切片（storyreview 播种与解锁链语义对齐）

- 审计面：未覆盖族 `storyreview` 5 条（现补 [storyreview.md](../audit/storyreview.md)，判定 2 OK / 3 WEAK）；此前 `readStory` 对未入档条目只回空、不落档，`UnlockStoryGroup` 类 21 枚勋章没有进度源。
- 证据：真实官服档 58 组 / 906 条；`finishStoryStage` 的 `story_table.storyId` 与 `StoryReviews.InfoUnlockDatas[].StoryId` **零重叠**（通关不能当播种入口）；官方 `uts` 成对同秒=通关时按关写入；`USE_ITEM`（132 条）只能碎片解锁；`CharStoryUnlock` 源是 `troop.addon.story.fts`，与 storyreview 无关。
- 修法：`package_story_group` 按内容包 `InfoUnlockDatas` 反查组；`read_story` 未命中且有配置时补建最小组并幂等追加 `{id,uts,rc:1}`（`USE_ITEM` 拒绝播种）；`unlock_story_by_coin` 组缺失时补建；不做登录期回算/按关反补。WAL op102–106 先写后处理、重放用 `record.ts` 保 `uts`。
- 验证：`tmp/slice-storyreview/probe.mjs` **22 断言全绿**（真实档 58 组 906 条逐字节不变、播种幂等、`USE_ITEM` 门控、碎片补组后 `medal_hidden_13mini_01` 0/6→1/6、`STAGE_CLEAR` 反例、SIGKILL 重放不双写）。
- 未验证：BY_START_TIME 活动组仍靠首次 `readStory` 入档；官服写入时机是「通关按关」，本实现为事件代理口径（WEAK）。

## 四之四十六、第一百二十九切片（charBuild 24 条路由审计 + 5 处条件链修复）

- 审计面：`charBuild` 24 条（新增 [charbuild.md](../audit/charbuild.md)），判定 **OK 14 / WEAK 5 / BUG 5（全修） / DEV 0 / MISSING 0**——24 条均有真实实现，5 个 BUG 都是「条件链可绕过/跳过中间消耗」。
- 修复：① `addonStage` 悖论模拟门控（`mem_` 只能走 addon 入口，且持有干员 + `AWAKE` 阶段/等级 + `StageGetTime`，堵 316 关直开白嫖首通）；② `evolveChar` 逐阶（E0 直跳 E2 只付精二材料）；③ `completeUpgradeSpecialization` 校验训练室在训实例 `state==2` 且技能一致（堵零材料专精）；④ `changeCharTemplate` 校验 `char_patch_table.UnlockConds`（阿米娅 `main_08-16`/`main_14-20`）；⑤ `upgradeCharLevelMaxUseItem` 满级先拒、不扣券。
- 验证：`tmp/slice-charbuild/probe.mjs` **34 断言全绿**（真实档 `troop.chars`/`building.rooms` 逐字节不变、跳阶/模板/专精/持有/AWAKE/直开门控正反例、SIGKILL WAL 重放）。
- WEAK 未修：`addonStage` 传非 `mem_` 关退化为普通开战（无害）；`setCharVoiceLan`/`batchSetCharVoiceLan`/skinSp 缺枚举与持有校验（需改 shard 签名，P2）；`upgradeChar` 满级仍耗经验卡。

## 四之四十七、第一百三十切片（medalFinish 推送信封调研，不落代码）

- 结论：`pushMessage` 是 `PlayerDeltaResponse`/`PlayerInitResponse` 基类字段，12 个 battleFinish 变体与 gacha/checkin/charBuild/medal 相关响应类都支持；生成器加 `{name:push_message,wire:pushMessage,kind:json,source:compat}` 即可，无需改生成器，310 端点仅 `/medal/rewardMedal`、`/charBuild/addonStory/unlock` 已声明 push。
- 阻塞点：官方无一手抓包，Lua 移植只对 rewardPending（2 枚招募奖励组章）推、Express 额外推集齐章与 addonStory，口径冲突 ⇒ 本轮只固化 `docs/research/medal-finish-push-spec.md` §11 Phase1 清单（`/gacha/finishNormalGacha` 完成事件即时推 2 枚，契约 1 字段 + 1 调用点 + 定向结算 `RecruitCount`），下一轮执行。

## 四之四十八、第一百三十一切片（medalFinish 完成事件即时推送，Phase 1 公开招募）

- 审计面：medal 面遗留「推送时机」（历史遗留 #3）收敛第一步——`pushMessage` 仅在 `syncData` 回算时补推，toast 迟一拍；按 `docs/research/medal-finish-push-spec.md` §11 Phase1 落到事件侧。
- 对象：内容包 1679 枚中「累计型 + 非空 `MedalRewardGroup`」仅 2 枚（`medal_player_recruitcount_03` 300 次 / `_05` 1000 次），事件端点 `/gacha/finishNormalGacha`。
- 实现：`medal_progress::settle_event_counter_medals(state,pkg,now,"RecruitCount")` 事件内定向结算（冻结基线 + 计数器 → 仅 `fts<=0` 且达标者写 `val=[[progress,target]]`/`fts=now`，新达成 id 落 `pendingFinished`，返回带奖励组 id）；`recruit::FinishOutcome` 增 `finished_medals`；shard 组装 `[{"path":"medalFinish","payload":{"idList":[...]}}]`；契约 `finishNormalGacha` 增 `pushMessage`（310/348/309/348 不变）。WAL op115 payload 不变，重放重算且 `fts>0` 跳过、不推。
- 验证：`tmp/slice-medal-push/probe.mjs` **23 断言全绿**（基线 299 一次招募 → `[[300,300]]`/`fts=1760000000`/`rts=-1` 且同响应 push 恰一条；`_05` 基线 999；已达成/二次招募/syncData 均无 push；未同步直接 finish 也冻结基线；无奖励组章只写状态；真实档零差异；SIGKILL 保持）。
- 判定计数不变（medal 面仍 147/80/24/10/14 = 275）；遗留 #3 改指向「细节 14」，Phase 2（5 个已有 `outcome.medals` 的 battleFinish 加推）待真机抓包。
## 四之四十九、第一百三十二切片（活动/沙盒可回算勋章 5 模板）

- 审计面：medal 面「活动/沙盒模板」第一步。按 [activity-medal-implementation.md](../research/activity-medal-implementation.md) 的精确判定（未支持 118 模板 / 255 枚 / 已达成 108；其中 `Act*`/`Activity*` 64 / 109 / 36，可回算 6 / 8 / 6），先落真实档可零差异对拍的 5 个模板。
- 实现：`medal_progress.rs::evaluate_progress` 新增 5 个分支——`ActivityUnlockSiracusaArea`（`siracusaMap.area` 值 > 0 计数）、`ActivityLikeOperaComment`（`opera.like` 键数）、`ActivityTechTreeActive`（求交 `deepSea.techTrees`）、`ActivityTreasureGain`（参数 `_rep` 归一后求交 `deepSea.treasures`）、`CharmUnlock`（求交 `charm.charms`）；约 120 行，无事件/WAL/契约改动。
- 验证：`tmp/slice-medal-area/probe.mjs` **55 断言全绿**（真实档 5 枚逐字节不变 + 键集不变；半程档 5/9、3/10、3/5、30/36、40/48 只增不减且不点亮；缺失条目按达成补建 [[目标,目标]]/`fts=冻结时间`；kill -9 保持；stderr 空）。
- 引擎模板 56 → **61**、覆盖 1344 → **1349** 枚（+集齐章 80 = 1429，85.1%）；判定计数不变（medal 面仍 147/80/24/10/14 = 275）。保留：`ActivityFinishCharCardTask` / `GainCarAccessories` 待 val 口径裁决，`ActVecBreakV2PassStageBeforeTime` 缺首通时间戳。

## 四之五十、第一百三十二切片配套调研（活动/沙盒勋章模板可行性）

- 产出 [activity-medal-implementation.md](../research/activity-medal-implementation.md)（332 行）+ 过程证据：逐模板判定表（可回算 / 需事件 / 无数据源）、精确口径纠正 roadmap 漂移（旧 166/117 → 实测 118 模板 / 255 枚）、按数据源分组与优先级 P0-P3、rlv2/sbv 单列（39 / 89 / 53，玩法与写盘均未实现）、`ActivityFinishCharCardTask` 双口径（7 vs 10）与 `GainCarAccessories`（34 vs 20/30）的裁决请求。
- 结论：P0 已由四之四十九落地；P1 需事件族 10 模板 / 18 枚（复用战报管线，补 `totalHeal` 透传与累计键）；P2 4 模板 / 6 枚（口径与落盘件）；P3 46 模板 / 81 枚无数据源，不造桩。
## 四之五十一、第一百三十三切片（misc 族 9 路由审计：reslock / admin / templateTrap / performanceStory / survey）

- 审计面：本批剩余 9 条路由的判定见 [misc.md](../audit/misc.md)：**OK 4 / WEAK 5 / DEV 0 / BUG 0 / MISSING 0**，0 代码改动。
- reslock 4（新增面）：`lockInventory`/`unlockInventory` OK（资格 578 件与客户端 `canReslock` 同源、归零保留与官服库存惯例一致、SIGKILL WAL 重放全绿）；`lockConsumable`/`unlockConsumable` WEAK（官方 reslock 容器无样本，ts 复制/缺失实例重建语义未取证）。
- 复核 5（battle.md 已判）：`templateTrap`/`performanceStory` OK、`survey`/`admin/cheat`/`admin/getVersion` WEAK，维持原判。
- 验证：`tmp/slice-misc/probe.mjs` **87 断言全绿**（A 22 / B 17 / C 15 / D 12 / E 9 / F 8 / G 4）。
- 计数：新增 misc 面 4 条（2 OK / 2 WEAK），总览合计 304 → **308 = 167/88/24/15/14**；未覆盖 6 → **0**。发现契约元数据缺口 1 项（type-map.json 与 endpoints.json 不一致，未改契约）、WAL 垃圾记录模式 1 项（被拒 reslock 先写后校验，与助战同模式，记 R1）。
## 四之五十二、第一百三十四切片（活动/矢量突破勋章 10 模板 18 枚，事件族 P1）

- 审计面：medal 面「需事件族」第一批。按 [activity-medal-implementation.md](../research/activity-medal-implementation.md) §P1 的清单落地 10 模板 18 枚：单场 Flag 4 模板 8 枚（`ActivityPassStageWithSimpleTokenCountMore` 2、`ActVecBreakV2LevelSimpleEventAtLeast` 4、`ActVecBreakV2PassStageWithEnemyKilled` 1、`ActVecBreakV2PassStageWithSkillUsed` 1）+ 累计 6 模板 10 枚（`ActivityKilledTotal` 3、`ActivityBattleHeal` 1、`ActivityCutTree` 1、`ActivityConfinementTotal` 1、`Act25SideSimpleEventAtLeast` 1、`ActVecBreakV2SimpleEventAtLeast` 3）。
- 语义：Flag 族 `param[0]` 是活动 id 而非门槛，`battle_template_done` 头部按模板分流；累计族 `counter_key=模板|活动[|统计键]`，`cumulative_battle_delta` 增 `pkg/now` 两参并以 `activity_cumulative_gate`（关卡属于该活动 + 活动窗口 + `completeState>=2`）门控；`ActivityKilledTotal` 只数 `HP_ZERO`（`DoctoratePy/server/mission.py:877` 同口径）、`ActivityBattleHeal` 读 `battleData.stats.totalHeal`。
- 验证：`tmp/s134/probe.mjs` **63 断言全绿**（A act35side / B act3break / C act1break / D act48side 含非活动关反例与 20→50 杀半程、E 窗口外不创建、F 真实档旧半程条目逐字节不变；kill -9 重放稳定、stderr 空）；PERF syncData p50 20.13 / p95 25.30ms。
- 引擎模板 61 → **71**、覆盖 1429 → **1447** 枚（86.2%）；判定计数不变（medal/mission 面仍 8/0/0/0/0，总览 308 = 167/88/24/15/14）。未验证 3 模板（活动关卡已从现内容包移除，只能静态核对）+ `param[1]` 含义未明 + Flag 族不做窗口门控，均记 WEAK。
## 四之五十三、第一百三十五切片（活动/沙盒勋章 P2 三模板 6 枚）

- 审计面：medal 面 P2 剩余的三个「只读存档」模板——`ActivityFinishCharCardTask`（2 枚）、`GainCarAccessories`（2 枚）、`ActVecBreakV2PassStageBeforeTime`（2 枚）。
- 口径裁决：两族官服 val 是**事件时点冻结值**（`[[7,7]]`/`[[10,10]]`、`[[20,20]]`/`[[30,30]]`），静态计数为 10/34，说明官方在达成瞬间写值冻结；本仓只有快照，口径定为「保证达成判定正确、不复刻事件时点数值」，真实档靠 `fts>0` 冻结实现零差异。`ActivityFinishCharCardTask` 用「所有 taskRing.state==3」而非 task.state==2（后者只得 7，与第二枚矛盾）。`ActVecBreakV2PassStageBeforeTime` 目标位 = 12 关清单长度，`now > deadline` 直接不处理。
- 验证：`tmp/s135/probe.mjs` **50 断言全绿**（真实档 6 枚零差异 / 三模板半程→达标→幂等 / 已有半程条目更新 / 缺分区不 panic / 截止边界 / kill -9 保持）；PERF syncData p50 39.18 / p95 66.11ms。
- 引擎模板 71 → **74**、覆盖 1447 → **1453 枚（86.5%）**；判定计数不变（medal 面仍 8/0/0/0/0，总览 308 = 167/88/24/15/14，未覆盖 0）。
## 四之五十四、第一百三十六切片（`/activity/vecBreakV2/changeBuffList` 校验对象修正）

- 审计面：battle 面 `activity` 组的 `changeBuffList`（原判定 WEAK「写激活 buff（未深挖）」）。参与 P2 勋章调研时发现这是一处**真错**：旧实现按 `stage_table` 关卡 id 校验 `buffList`，而客户端 `activatedBuff` 的元素是战备 rune id（`VecBreakV2SquadBuffItemModel` 按 `activity_table.TypeActVecBreakV2Data[<season>].BattleBuffDict` 反查），`changeBuffList` 正是写这份列表的端点 ⇒ 客户端所有合法请求都会被 400。
- 证据：三赛季 `BattleBuffDict` 各 16 个 rune（`actNbreak_rune01..16`），与 `act3break_055` 勋章参数 `act3break_rune01..08` 同一套 id；契约 wire `{activityId, buffList}` 未变。
- 修法：`vec_break.rs` 新增 `season_buff_ids`（`season_detail` → `BattleBuffDict` 键）+ 常量 `BATTLE_BUFF_FIELD`；`change_buff` 改按本赛季 rune 集合逐项校验（「未知战备补给: …」），整表覆盖语义、WAL op207、契约均不变。不做法「同时接受关卡 id」的兼容分支——旧行为是错的那一侧。
- 验证：`tmp/s136/probe.mjs` **22 断言全绿**（落档/整表覆盖/空列表清空/未知 rune、关卡 id、未知活动、部分非法整体拒绝且不改档/旧赛季合法跨赛季拒绝/kill -9 WAL 重放/快照模式/stderr 空）；PERF changeBuffList p50 0.38 / p95 0.77ms。
- 计数：battle `37/27/4/1/7` → **38/26/4/1/7**；总览合计 **308 = 168/87/24/15/14**（OK+1、WEAK−1）。未动项：`defend_finish` 首通仍把 `stage_id` push 进 `activatedBuff`（旧建模，参考实现同错），记 WEAK 待单独裁决。
- 附带研究结论（[medal-p2 调研](../research/activity-medal-implementation.md)）：`ActivityHoldTaichi`（`medal_activity_16d5_02`）**无法用现有战报实现**——`charStats` 无坐标/地块，晦明之印是关卡 tile（`stage_table.TileInfo`），布局只在 level AB 资源；`ActVecBreakV2PassStageWithBuff`（`act3break_055`）可做但需在 `offense_start` marker 快照 `activatedBuff` 并写 dnExt，留待下一轮。
## 四之五十五、第一百三十九切片（`/gacha/buyRecruitSlot` 招募位解锁条件）

- 审计面：economy 面 D6（原判定 DEV「不受办公室等级约束、可无限扩建」）。
- 证据：内容包 `gamedata_const.normalRecruitLockedString` 恰好 4 条——`["通关0-2后解锁","通关0-2后解锁","人力办公室2级后解锁","人力办公室3级后解锁"]`，与 4 个招募位一一对应：上限 4；前两槽靠通关 `main_00-02` 解锁；第 3/4 槽分别靠办公室（`HIRE`）2/3 级。同时说明**扩展招募位不收费**，原判「不扣费」不成立为缺陷。
- 修法：`recruit.rs` 新增 `MAX_RECRUIT_SLOTS=4`、`RECRUIT_UNLOCK_STAGE="main_00-02"`、`RECRUIT_SLOT_HIRE_LEVEL=[2,3]` 与 `hire_room_level`（取 `building.roomSlots[*].roomId=="HIRE"` 的最高 `level`）；`buy_recruit_slot` 在 `tags.is_none()`（live）时走 `check_recruit_slot_unlock`：越界 → 400「招募位已达上限」，0/1 要求 `dungeon.stages[main_00-02].state>=2`，2/3 要求办公室等级达标；原有「槽位必须连续」校验保留。WAL 重放（`tags` 为 `Some`）跳过新校验，避免重放时建筑等级/关卡状态与记录时刻不一致导致重放失败。
- 验证：`tmp/s139/probe.mjs` **78 断言全绿**（真实官服档 4 槽全部可买 / 0-2 未通关拒前两槽 / 无办公室拒后两槽 / 办公室 2 级放开第 3 槽、3 级放开第 4 槽 / 乱序与越界拒且不建槽 / 缺 `slotId`、负数 400 / kill -9 WAL 重放与 200ms 快照模式均保持 / stderr 空）；PERF buyRecruitSlot p50 0.72ms / p95 4.07ms。
- 计数：economy `28/16/10/9/3` → **29/16/9/9/3**；总览合计 **308 = 169/87/23/15/14**（OK+1、DEV−1）。

## 四之五十六、第一百三十七切片（危机合约助战勋章 `CrisisUseAssist` 12 + `CrisisV2UseAssist` 5）

- 审计面：medal 面「需战斗事件」的最后一组——危机族 17 枚 `*UseAssist`（参数 `[rune_season_<n>_1 / crisis_v2_season_<n>_1, 目标次数]`）。
- 数据源突破：客户端 `CrisisV1/V2BattleStartRequest` 继承 `CrisisStartBattleBaseRequest`，含 `squad`/`assistFriend`，而契约只声明 `stageId`/`rune`（V2 `mapId`/`runeSlots`）⇒ 与 V2 battleFinish 同一先例，从 raw body 只读 `assistFriend`（非 null / 非空串），不改契约形状。
- 实现：`net/server.rs::battle_assist_used`；`crisis.rs` 写进 v1Pending/v2Pending（WAL start payload 带 `usedAssist`）；V1 finish 有 pending 即计数、V2 仅 `completeState>=3` 计数；`medal_progress.rs::record_crisis_assist` 落 `dnExt.medal.counters`（键 `模板|赛季`），evaluate 目标取 `param[1]`，沿用基线 + 只增不减 + `fts>0` 冻结。
- 验证：`tmp/s137/probe.mjs` **171 断言全绿**（真实档 17 枚逐枚零差异、4 次不亮/5 次点亮/6 次冻结、未用助战不亮、V2 失败战不计数、kill -9 不翻倍、两次 sync 稳定）；PERF syncData avg 16.9ms。
- 已知偏差（WEAK）：V1 无战报，带助战失败战也 +1（官方条件含通关）；V2 2 星不计；`assistFriend` 未抓真实包。
- 计数：medal/mission 面判定不变（8/0/0/0/0），总览合计 **308 = 169/87/23/15/14**；引擎模板 74 → 76、覆盖 1453 → 1470 枚。

## 四之五十七、第一百三十八切片（活动勋章 `ActVecBreakV2PassStageWithBuff` 1 枚 + 开战战备快照）

- 语义：12 个核心突破关全部首通，且**首通那一场**携带的战备补给都在允许的 8 个 rune 内（参数 `[门槛, 12 关清单, 目标数, 允许 rune 清单]`）。
- 难点：客户端 `activatedBuff` 是 `BattleBuffDict` 的 rune id、只保留最新一份，battleStart/finish 都不带列表 ⇒ 开战快照。
- 实现：`vec_break.rs` 在 `offense_start` 把 `activatedBuff ∩ season_buff_ids` 写进 dnExt marker（顺带过滤 `defend_finish` 注入的 stageId 脏元素），首通（首次 3 星）落逐关快照 `dnExt.vecBreak.medalClear.<stageId>`（永不下发）；`medal_progress.rs` 逐关判 subset；WAL start/finish payload 带 `buffSnapshot`/`firstClear`/`medal_clear_snapshot`，旧 WAL 缺字段不回填。
- 验证：`tmp/s138/probe.mjs` **54 断言全绿**（真实档首同步零变更、12 关 `[[12,12]]`、重复通关不计数、非法 rune 不可补救、半程不建条目、坏档不 panic、kill -9 重放不翻倍、dnExt 不泄漏、存档脏元素保留）；12 关首通 57ms。
- 未验证（WEAK）：只信开战快照（战报 buff 口径未证）；「完成」按首次 3 星；旧档不回算；模板不校验活动窗口。
- 计数：引擎模板 76 → **77**、覆盖 1470 → **1471 枚（87.6%）**；未支持 226 → **208 枚 / 97 模板**；判定计数不变。

## 四之五十八、本轮附带调研（未改代码）：`CrisisTempClearSome` 12 枚判定「不做」

- 结论：忠实实现不可行，且无法从现有端点事件回算。证据见 [mission.md](../audit/mission.md) 细节 20：内容包 12 枚只有 `unlockParam=[赛季, "rg1..rg13", "10"]`、无任务条件；官服档 `temporary.challenge.taskList` 只保留最后一天 `dailyTask_N`（rts 与 pointList["8"] 逐秒相等）、12 枚 `fts` 全 -1；2.7.71 客户端已无 V1 协议/UI 入口；Lua/参考实现均无权威实现（DoctorateTs 把 `permanent.normalTask` 当每日任务属错误建模）。
- 处理：维持跳过；已导入官服档的既有 `val` 由 `fts>0` 冻结，不会回退。

## 四之五十九、第一百四十切片（抽卡井参数复核 + 联动 120 井账本，economy D4/D5）

- 审计面：economy D4`/gacha/getFreeChar` 井参数标 DEV、D5`/gacha/advancedGacha` 联动池标 MISSING。复核后 **D4 改判 OK（陈旧结论）**、**D5 降为 WEAK（主语义已修）**；economy `29/16/9/9/3` → `30/17/8/9/2`。
- D4 证据：`gacha.rs` 早在 42802c2 起就按内容包 `LimitParam{hasFreeChar,freeCount,limitedCharId}` 判定（11 个 LIMITED 池 `hasFreeChar=true`/`freeCount=300`；老池 `hasFreeChar=false` 但 `limitedCharId` 非空 ⇒ 两字段必须同判），原判「硬编码 300」是文档没跟着代码改。
- D5 证据：内容包 9 个 LINKAGE 池（老式 6：`guaranteeTarget6Count=120`、命中即收尾；新式 3：`LINKAGE_LOOP6_NEW5`/`loopTarget6Count=120`、命中后 `count` 重置）+ 8 个 ATTAIN 池 `attainRare6Num=1`；官服档铁证 `gacha.linkage[pool][rule].must6Count = 120 - gacha.normal[pool].cnt`（48_0_3 cnt=10/count=110、54_0_1 cnt=61/count=59）⇒ 井按「第 120 抽」而不是「再抽 120 次」。
- 实现：仅 `gacha.rs`（+277/-3）——`LinkageWell` + `linkage_well/linkage_read/linkage_force_target/finish_linkage/advance_attain_count`；`pull_one` 按 `ordinal=pity.cnt+1` 先强制目标 6★ 再结算，`write_pity` 后推进账本，recorded 回放同套推进；`pool_detail` 透传井参数与兜底文案。shard/net/契约零改动。
- 验证：`tmp/s140/probe.mjs` 116 断言全绿（真实档 gacha 零差异、119 不强制/120 强制 `char_456_ash`、循环井重置、ATTAIN 上限、getFreeChar 299/300/重复、kill -9 不翻倍）；getPoolDetail 0.52/0.60ms、advancedGacha 0.56/0.71ms。
- 残留（WEAK）：ATTAIN 只计数不强制定名单；`next5/next5Char/must6Level` 只保留字段；老式池缺账本时 `must6Count` 初始化为 120 而非 `120-cnt`（导入档首抽展示可能差一抽，强制点仍按 ordinal 正确，QA8 记为 S1 非阻塞）。

## 四之六十、第一百四十一切片（商店过期窗口：整体顺移 → 按窗口过滤，economy D3）

- 审计面：`/shop/getHighGoodList`/`getExtraGoodList`/`buyExtraGood` 相关窗口语义。**D3 已修**；`getExtraGoodList` DEV→WEAK、`buyExtraGood` BUG→WEAK（`getHighGoodList` 仍 DEV：缺官方时段数据）；economy `30/17/8/9/2` → `30/19/7/8/2`。
- 问题：第六十九切片为让夹具商品在冻结时刻可见，把 High/Classic/Extra 的 `goodStartTime`/`goodEndTime` 整体顺移到 now-60..now+90 天 ⇒ 过期商品永久在售、真实上架窗口被抹平。
- 修法：`shop.rs` 新增 `good_window_open`（`-1`/`0`/缺失 = 无期限，`now==end` 仍开放）与 `retain_open_goods`，High/Classic/Extra 三条列表改为过滤；`shop_buy.rs` 的两条直购路径（普通/Extra）共用同一判定，过期 `result=1` + 空 `items`；删 `shift_expired_windows`/`extra_good_window_open`。
- 代价（fail-closed）：内容包 63 张表无 `shop_table`，High/Classic/Extra 没有官方清单与周期，只能信夹具窗口字段 ⇒ 冻结时刻 high 19→0、classic 3→0、extra 17→16、low 28→28。宁可少发也不卖过期商品，等补到官方清单再换数据源。
- 验证：`tmp/s142/probe.mjs` 66 断言全绿（过期不下发、窗口内与静态表逐项一致、两次列表逐字节一致、过期直购拒绝、合法购买扣费发货、`now==end` 边界、kill -9 持久）；high 0.67-0.76/0.90-0.95ms、extra 0.41-0.47/0.56-0.62ms。

## 四之六十一、第一百四十二切片（家具分解副产物实现 + 加速单位复核，building DEV-4/DEV-6）

- 审计面：building DEV-4「加速单位硬编码 180」经复核为**陈旧判定**（第八十九切片起已从内容包取数：`manufacture.rs:33-39`/`trading.rs:94`，活路径与 WAL 重放同源）⇒ 改判 OK；DEV-6「分解只发主产物」本轮**实现** ⇒ 改判 OK。building `47/10/8/0/2` → `50/10/5/0/2`。
- 数据：内容包 2.7.71 的 `building_data.CustomData.Furnitures` 2918 条中 `ProcessedByProductPercentage` 全为 0、`ProcessedByProductGroup` 全为空 ⇒ 现网没有分解副产物语义；实现属「防御性 + 换包即生效」。
- 实现：`furniture.rs`（+135/-2）——`FurnitureInfo` 增 `byproduct_percentage`（clamp 0..=100）/`byproduct_group`（`ItemId` 必需、`ItemCount`/`Weight` 缺省 1）；`decompose_furniture` 成功后逐件掷 `pct/100`，命中按 Weight 加权只出组内一件并入包（同 id 合并）。随机源 = `dnExt.building.decomposeSeq` + FNV-1a(counter, furniId, times) 播种 `SeededRng`，活/重放同一前置状态 ⇒ 同序同结果，shard 零改动；官方数据下不建 dnExt。
- 验证：`tmp/s143/probe.mjs` 193 断言全绿（真实档 building/inventory 零差异 + 无 dnExt；制造加速边界/满仓/无人机不足；制造与贸易隔离；真实包分解 + SIGKILL 重放一致；合成索引互斥/3:1 加权/50% 命中/`ItemCount`/确定性）；syncData 23-40ms。
- 未验证：真实包无非零副产物样本；百分比 0..100 为推断；「逐件掷、每命中一件」为推断口径；换包启用后旧 WAL 重放会重掷（上线需版本门控/清 WAL）。

## 四之六十二、第一百四十三切片（成长静态族勋章 3 模板 15 枚）

- 审计面：medal 判定不变（mission 面仍 8/0/0/0/0）；本切片补勋章引擎模板覆盖，依据 `docs/research/medal-batch3-feasibility.md` A 档第一批（纯回算、零事件、零新增落盘）。
- 模板：`CharSkillCount` 7 枚（数 `mainSkillLvl>=param[1]` 的干员数，参数 `[目标人数, 7]`）、`CharEvolvePhase` 2 枚（持有 `char_4195_radian`/`char_4230_mcnist` 且 `evolvePhase>=2`）、`GainSixStarGroupPoint` 6 枚（读 `dungeon.sixStar.groups.<group>.point`，参数 `[main_15/16/17, 7 或 15]`）。
- 对拍锚点：真实档 `troop.chars` 317 人、`mainSkillLvl>=7` 恰 134，与官服 `medal_growth_skill_06` 的 `val=[[134,200]]` 精确吻合 ⇒ 官服写「达成时进度值」且不夹目标，与引擎既有框架一致。
- 验证：`tmp/s144/probe.mjs` 54 断言全绿（真实档 1190 枚零差异 + 5 枚已达成冻结；删条目重建 5 枚 `[[134,1..100]]`；全员 7 级点亮 06/07；进化 E1/E2 与 sixStar point 7/15 分界；kill -9 稳定）；syncData p50 22ms/p95 36ms。
- 覆盖：引擎模板 77 → **80**、覆盖 1471 → **1486 枚（88.5%）**、未支持 208 → **193 枚 / 94 模板**。

## 四之六十三、第一百四十四切片（集成战略静态族勋章 5 模板 28 枚）

- 审计面：medal 判定不变（mission 面仍 8/0/0/0/0）；本切片补勋章引擎模板覆盖，依据 `docs/research/medal-batch3-feasibility.md` A 档 TOP5 第 2 项（只读 `rlv2.outer` 现存分区、零事件、零新增落盘）。
- 模板：`Rlv2PassNode` 4（`record.stageCnt` 合计）、`Rlv2EndingCollect` 6（NORMAL+MONTH_TEAM 结局去重并集）、`Rlv2CollectRelic` 6（`collect.relic` state==2 计数）、`Rlv2GetTeamReward` 6（`monthTeam.reward` 键数）、`Rlv2BpLevel` 6（`bp.point` 经 `roguelike_topic_table.Milestones[].tokenNum` 阈值换算等级）。
- 对拍锚点：rogue_1..4 `bp.reward` 键数 155/170/155/140 与换算等级逐枚相等（`point`=55000/61000/55000/49000）；真实档 20 枚已达成冻结、rogue_5/6 八枚无数据不建。
- 验证：`tmp/s144/probe.mjs` 99 断言全绿（真实档勋章分区逐字节不变、零进度不建、五模板半程/达标分界、既有条目只更新 val、SIGKILL 持久、无奖励组不推）；syncData p50 18-21ms/p95 21-26ms（三次 fresh 复跑）。
- 覆盖：引擎模板 80 → **85**、覆盖 1486 → **1514 枚（90.2%）**、未支持 193 → **165 枚 / 89 模板**。

## 四之六十四、第一百四十五切片（生息演算 Sbv2 静态勋章 9 模板 10 枚）

- 审计面：medal 判定不变（mission 面仍 8/0/0/0/0）；本切片补勋章引擎模板覆盖，依据 `docs/research/medal-batch3-feasibility.md` B 档沙盒族（只读 `sandboxPerm.template.SANDBOX_V2` 现存分区、零事件、零新增落盘）。
- 模板：`Sbv2UpgradeBase`（base.baseLv）、`Sbv2FinishQuest`（quest.complete 精确匹配）、`Sbv2UnlockCook`（cook.book 键数）、`Sbv2PlaceBuilding`（node.building）、`Sbv2PassRiftLevel`（difficultyLvMax 值 >= 参数难度）、`Sbv2CatchAnimal`（build.animal 已捕获库存）、`Sbv2UnlockTech`（tech.unlock）、`Sbv2SurviveDays`（main.game.day，challenge 门槛）、`Sbv2KillBoss`（base.bossKill）。
- 字段 oracle：参考存档 `D:/develop/ref/LocalArknights/user.json` 的 `sandboxPerm.template.SANDBOX_V2.sandbox_1`（127 节点/baseLv 8/bossKill 17/cook.book 53/tech.unlock 54/quest.complete 含 mainline3c/build.animal 满仓/riftInfo.difficultyLvMax 两张图各 7），补上了真实档分区为空时的口径校准。
- 跳过：`Sbv2BattleFinishWithChar`（无按干员战斗计数）与 `Sbv2PassRiftCount`（riftInfo 无探索次数，参考实现求和会误点亮）按无数据源处理，不伪造进度。
- 验证：临时 Rust example 探针 61 断言全绿（真实档 26 枚沙盒章零差异、全场变更仅 JoinGameDays、九模板正反例、无分区不 panic、二次同步稳定、半程条目只改 val）；syncData release first 28.9ms/steady 14.1ms（debug 284/183ms）。
- 覆盖：引擎模板 85 → **94**、覆盖 1514 → **1524 枚（90.8%）**、未支持 165 → **155 枚 / 89 → 80 模板**。

## 四之六十五、第一百四十六切片（危机 V1 兑奖 / V1·V2 商店取证：无权威数据源，维持 MISSING）

- 审计面：`/crisis/*Claim*` 三个 V1 兑奖端点与 V1/V2 的 `getGoodList` / `buy`。
- 结论：V1 兑奖「只写时间戳不发奖」与 V1/V2 商店「恒空」都是**数据源缺失**，不是实现偷懒——内容包 63 张表无危机商品表、整包 323 个文件扫描 `good_rs_`/`good_cs_` **0 命中**、`data/crisis*` 无 `price`/`availCount`/`itemSupplyTime`；唯一危机商品目录来自无授权抓包仓库（`ref/opendoctoratepy-ex-public/data/shop/shop.json`），按取证口径不采用。
- 证据探针：`tmp/s146/probe.mjs` **119 断言全绿**（D 组 25 内容包取证 / A 组 20 真实档首同步零差异 + 列表恒空只读 / B 组 40 三个兑奖 `items` 恒空、`buy` 只记购买、非法 body 400、kill -9 不双记 / C 组 34 V2 `confirmMissions` 发奖、幂等、未知任务 fail-closed、kill -9 不双发）；syncData p50 24.4ms / p95 28.4ms。
- 附带发现（BUG-1，已由第一百四十九切片修复）：`crisisV2 confirmMissions` 的币 bundle 被重复 push 进 `grant` 管线，响应币数翻倍（600 vs 实到 300）且 inventory 多出 300 假币。
- `crates/dtnext-rules/src/game_modes/crisis.rs` 本轮零改动；判定计数不变（battle 38/26/4/1/7）。

## 四之六十六、第一百四十七切片（生息演算 Sbv3 静态勋章 6 模板 6 枚）

- 审计面：medal 判定不变（mission 面仍 8/0/0/0/0）；依据 `docs/research/medal-batch3-feasibility.md` B 档沙盒族，只读 `sandboxPerm.template.SANDBOX_V3` 现存分区。
- 数据源：真实档该分区为空；字段 oracle = 参考存档 `D:/develop/ref/LocalArknights/user.json` 的 `SANDBOX_V3.sandbox_2`（`base.level=12`、`base.debris` 43、`inventory.cookbook` 21、`tech.unlock` 57、`dungeon.difficulty_0..5` 全 `state=2`、`quest.complete` 为 questLine id `mainline1..4`）。
- 模板：`Sbv3BaseUpgrade` / `Sbv3QuestFinish` / `Sbv3GainCookbook` / `Sbv3ClearDebris` / `Sbv3PassDungeon` / `Sbv3TechUnlock`；跳过 `Sbv3BattleTaskCount` / `Sbv3ElectricScore` / `Sbv3DungeonKillEnemyType`（只有当前局 `current.save`，需事件驱动）。
- 验证：临时 Rust example 探针（跑完已删）覆盖六模板正反例；与第一百四十八切片合并后 **54 断言全绿**；release syncData first 35.9ms / steady 15.9ms。
- 覆盖：引擎模板 94 → **100**、覆盖 1524 → **1530 枚（91.1%）**、未支持 155 → **149 枚 / 74 模板**。

## 四之六十七、第一百四十八切片（沙盒勋章语义按官方存档修正 + Sbv3 装饰建筑）

- 触发：QA9（`tmp/qa9/REPORT.md`，独立探针 173 断言）+ `docs/research/sandbox-v2v3-medal-semantics.md`，用官方客户端类、官方真实抓包 `1002.json`、内容表三方对拍，指出第一百四十五切片 4 处 Sbv2 口径错误与 Sbv3 主线判定错误。
- 修正：① `Sbv2SurviveDays` 改读 `challenge.best.day` 与「当前挑战局 `main.game.day`」的较大值；② `Sbv2PassRiftLevel` 只认 `random_dungeon_*`（`hunt_dungeon_*` 是狩猎陌域）；③ `Sbv2CatchAnimal` 并入 `main.stage.node[*].animal[].enemy[]`（兽栏）与 `build.animal`（库存）两处；④ `Sbv2FinishQuest` 精确匹配；⑤ `Sbv3QuestFinish` 按 questLine 语义（`quest.complete` 存 line id，任务 id 去末段数字映射，兼容 `pending`）；⑥ 新增 `Sbv3DeployBuilding`（装饰建筑计数）。
- 验证：探针 **54 断言全绿**——真实档 1190 枚零差异、官方真实抓包 `1002.json` 勋章分区逐字节不变且 `medal_sandbox_1_09` 保持已达成、险途 99999/6 天分界、`hunt_dungeon_1=7` 不亮 / `random_dungeon_1=3` 亮、兽栏 `animal_7` 亮而清单外 `animal_99` 不计、任务前缀不亮而精确 id 亮、Sbv3 line/pending 亮、装饰建筑 2/3 分界；release 54/0、build 0 warning、contract 310/348/309/348。
- 覆盖：引擎模板 100 → **101**、覆盖 1530 → **1531 枚（91.2%）**、未支持 149 → **148 枚 / 73 模板**；剩余 Sbv3 4 枚（3 模板）只能事件驱动。
- 教训：真实档 `fts>0` 冻结会完全隐藏错误口径，必须用「带真进度的官方抓包 + 参考存档删条目重算」才能暴露；审计文档的语义描述必须与代码同步。
<a id="crisis-missions"></a>
## 四之六十八、第一百四十九切片（危机 V2 confirmMissions 重复发币修复，BUG-1）

- 审计面：battle 面 `/crisisV2/confirmMissions`（第一百四十六切片取证发现 BUG-1，判定仍为 OK）。
- 根因：币 bundle 先 `coin += count`，又被 `others.push(bundle)` 送进 `grant_rewards`；`grant_rewards` 对未知物品类型走默认 `state.inventory_add`（`grant.rs:109-111`）⇒ 同一份币写两次。响应把合成币条目与发放结果按 id+type 合并成 600，而 `shop.coin` 只 +300、`inventory` 多 300 个假币。
- 修法：`crates/dtnext-rules/src/game_modes/crisis.rs::v2_confirm_missions`（+7/−2）——`CRISIS_V2_COIN_TYPE` bundle 只累加 `coin`、不进 `others`；响应组装保持单条聚合币（多笔币合成一条 600）；`store_crisis_v2` 改 `claimed` 门控（无节点迁移不写回、不产生 delta）。`shard/lib.rs`、WAL 格式、契约均未改。
- 验证：`tmp/s149/probe.mjs` **106 断言全绿**（F 30 / N 11 / M 23 / O 28 / K 14；Lead 独立 fresh 复跑 106/0）——单币响应 300 且 `shop.coin` +300、`inventory` 无假币、响应 == 状态增量、状态差异恰 5 路径、二次调用幂等；两笔 300 聚合单条 600；真实档空调用 `rewards=[]`/delta 空/逐字节零差异；`getInfo`/`getSnapshot`/`getGoodList`/`buyGood` 回归；kill -9 WAL 重放不双发；PERF syncData p50 31.8ms / p95 33.2ms。
- 判定计数不变（battle 38/26/4/1/7）；教训：同一份奖励「记档」与「发放」必须二选一，两个通道都写就是双发；「无变化」的写回也要门控，否则 `ensure_*` 的缺省键会伪造 delta。
## 四之六十九、第一百五十切片（商店凭证区月度轮转：LS/HS/CLASSIC/ES） <a id="shop-monthly"></a>

- 审计面：economy 面「B1 限购/购买记录永不重置」——`/shop/buyLowGood`、`/shop/buyHighGood`、`/shop/buyClassicGood`、`/shop/buyExtraGood`、`/shop/buyEPGSGood`、`/shop/buyRepGood` 6 行判定重审。
- 权威依据（PRTS 采购中心/凭证交易所原文）：LS 每月 1 日 4:00 清空购买记录并重置库存；HS 的寻访/中坚凭证、加急许可、模组数据块每月 1 日 4:00 刷新；CLASSIC 的中坚凭证每月 4:00 清除；ES 的模组数据块每月月初重置 4 次；EPGS 无限库存（`avail=-1`）；REP 按活动批次。
- 数据源：内容包 63 张表无 `shop_table`，`shop_client_table` 14 容器与 `item_table.ShopRelateInfoList` 只有开售排期，**没有任何限购周期字段** ⇒ 只能全局规则 + goodId 前缀族实现，无法逐商品数据化。
- 修法：`shop_buy.rs` 新增 `ls_shop_month`（`lggShdShopnumber<N>` 反推月份）、`reset_es_month_purchases`（只清 `ES_xShdShopMonth*`）、重写 `refresh_monthly_shop`（`dnExt.shop.lsResetMonth` 基线；同月/回拨 no-op；基线缺失时同月只记基线、落后才清、无法反推保守不清；跨月清 LS.info / HS.info+progressInfo / CLASSIC.progressInfo / ES 月度条目）；`buy_store_good` 触发点扩到 Extra。
- 判定变化：buyLowGood BUG→**OK**、buyEPGSGood BUG→**OK**（旧判定前提有误：无限库存本就不需轮转）、buyHighGood BUG→**WEAK**（合同/信物/T4 按月近似）、buyClassicGood BUG→**WEAK**（仅 progressInfo 有官方周期）、buyRepGood BUG→**WEAK**（批次无数据源）；buyExtraGood 保持 WEAK（补 ES 月度清理说明）。
- 计数：economy `30/19/7/8/2` → **32/22/7/3/2**；总览合计 **308 = 175/93/18/9/13**（BUG−5、WEAK+3、OK+2）。
- 验证：`tmp/s150/probe.mjs` 241 断言全绿（真实档同月首同步逐字节不变、跨月按官方重置、04:00 前后 1s 边界、回拨 no-op、kill -9 重放不翻倍）。
- 未验证/取舍：首次见存档的月份反推是启发式（`curShopId` 长期不活跃的导入档可能落后 → 误清 ES 当月记录的边缘风险）；HS 合同/信物/T4 精确刷新依赖卡池数据（未接）；ES 信物与 REP 批次无批次表不做。
## 四之七十、性能优化轮（building/sync 结算与编码快路径） <a id="building-sync"></a>

- 性质：非审计切片（无路由判定变化），只记录「性能优化如何验证不改变语义」的方法，审计计数不变：**308 = 175/93/18/9/13**。
- 动机与剖面：`/building/sync` 每玩家每秒下发完整 building（body 192,103B / gzip 29,502B），服务端约 956µs/请求（tick 310 + encode 357 + gzip 289）；热点是 `accrue_trading`（131µs，整对象克隆/重建）与 JSON 编码。
- 改动：trading 标量快路径 + `array_len`、`write_i64` 两位 LUT、对象编码前缀缓存、`encoded_eq` 的 Int/Float 等值判定——全部为输出等价变换；不上新端点、不改契约、不新增依赖。
- 撤掉的两项：值归一 `Val::Int`（改变 `get_i64` 语义，QA10 复现会客室 speed 220→160）、整值浮点写整数文本（1344 处 wire 字面量漂移，逐字节回归门失效）。
- 验证：frozen 响应逐字节等价 4/4 PASS（干净 HEAD vs 定稿）；realtime 交错 B/A/A/B 服务端 CPU/请求 723.6µs → 604.2µs（−16.5%，两对同向），syncData p99 −21%，真实时钟 buildingSync gzip p50 −11.7%；failed 全 0。
- 方法论教训：frozen 口径下 BodyCache 命中使优化不在关键路径（测不出收益）；凡改 wire 字节或状态值类型的「优化」都必须单独裁决，等价性用响应逐字节相同来证明。

## 四之七十一、第一百五十一切片（官服真实存档对拍修正勋章口径）

- 性质：非审计切片（无路由判定变化），但首次用**官服真实存档**做「删档重算」对拍，方法论与 medal 面语义均有更新；审计计数不变 **308 = 175/93/18/9/13**。
- 来源：用户授权的 checkin 云端账号（zhu1w6qn / uid 230847132）抓取官服存档 971,634B（60 分区、medal 1204 枚 / 48 枚 `fts>0`），抓档链路（`GameSession.login` + 5 个只读 CGI）与对拍脚本见 [official-save-medal-recalc.md](../research/official-save-medal-recalc.md)。
- 对拍结果：修复前回算 35 枚已达成、其中 **5 枚官服未达成**；修复后 30 枚，与旧输出相差恰好这 5 枚（无新增漏达成、无 val 回退）。官服原样导入 1204 枚仅 `medal_player_joingame_08` 进度差 19 天（官服最后一次同步停在 19 天前，JoinGameDays 时间驱动）。
- 修正 ① 家具勋章 `BuildingGotFurnitureThemeCount` 改「集齐的主题数」：官服档 142 件家具 / 13 个主题、集齐 4 个（15/15、19/19、18/18、12/12）== 官服 val `[[4,5]]`/`[[4,10]]`；旧实现按去重主题数 13 误点亮。`FurnitureIndex` 增 `theme_totals` / `complete_theme_count()`。
- 修正 ② `CharmUnlock`（1 枚）/ `GainCarAccessories`（2 枚）退出回算：官服档持满 48 个标志物 / 34 件装备，官服 val 却是 `[[1,48]]`/`[[0,20]]`/`[[0,30]]` `fts=-1` ⇒ 官方口径是活动期内新获取事件计数；存档无获得时间、本仓无对应事件端点，回算必然误达成。
- 修正 ③ `Sbv3BaseUpgrade` 去掉 `summary.SANDBOX_V3.<主题>.baseLv` 回退：官服 `SANDBOX_V3.sandbox_2=null`、`summary.baseLv=1`，官服 val `[[0,5]]` ⇒ 只认主题档 `base.level`（无档 0）。
- 覆盖：引擎模板 101 → **99**、覆盖 1531 → **1528 枚（91.0%）**、未支持 148 → **151 枚 / 75 模板**。
- 验证：`tmp/s151/probe.mjs` 28 断言全绿（A 原样导入零差异、B 删分区重算恰少 5 枚、C 半程条目逐字节保留、D 集齐主题数 4）+ `tmp/s151/probe-real.mjs` 5 断言全绿（真实档 1190 枚只剩 JoinGameDays 推进）；build 0 warning、contract 310/348/309/348。
- 方法论教训：「真实档零差异」对 `fts>0` 冻结章是弱检查，错误口径被冻结完全掩盖；必须用「带真进度的官服档 + 删档重算」暴露确定性误达成。删档实验会连带丢 `dnExt` 计数器基线（18 枚计数器族无法重建），对拍时要区分「实验固有损失」与「回归」。

## 四之七十二、第一百五十二切片（官服存档全分区对拍：首同步不清档 + tower 奖励周期语义）

- 性质：非审计切片（无路由判定变化），审计计数不变 **308 = 175/93/18/9/13**；但首次把对拍面从 medal 扩到**全部 60 个存档分区**，并修掉两处会在首同步产生不可逆数据删除/口径错误的实现。
- 方法：官服存档（`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`，971,594B / 60 分区 / 抓取 2026-11-11T17:52:58Z）作 `seed_save`，`frozen_time`=抓取时刻，跑 `/account/syncData` 后逐分区 deep-diff（`tmp/s152/probe.mjs`，配置必须用 `--config` 传入否则会静默用默认 shards/auth_mode）。
- 结果：修复前 60 分区中 55 个**逐字节一致**（mission/building/troop/inventory 等），仅 5 个分区 55 条差异：medal 1（JoinGameDays 时间）、pushFlags 1、status 2（时间）、shop 47（HS.info 31 被清）、tower 4。修复后**总差异 4 条纯时间驱动**，shop/tower 与官服逐字节一致，二次同步幂等。
- 根因 A（shop 首同步清档）：`refresh_monthly_shop` 用 `shop.LS.curShopId` 反推存档月份（`N=(year-2019)*12+month-4`），官服 `lggShdShopnumber90` 被判跨月 ⇒ 清 HS.info 31 条。调研 [shop-monthly-rotation-notes.md](../research/shop-monthly-rotation-notes.md) 用官方 `getLowGoodList` 抓包（2026-11-08 返回 `number91`、`shopEndTime=2026-12-01 03:59:59+08`）+ 参考实现 `DoctoratePy/server/shop.py:216-320` 证明编号只在列表请求时生成、syncData 不推进，90 是「落后一期」。修法：删反推、首见存档只记基线不清档；轮转移到 `shop_list`（Low/High/Classic/Extra）与购买端点。
- 根因 B（tower period）：`items` 官方=本周期已入库累计数（`DoctoratePy/server/tower.py:122/507-523`、客户端 `ZoneHomeClimbTowerToDoModel`、PRTS），旧实现当剩余额度并预置 60/24；`cur` 0 基且锚点=赛季内第一个 16 日 04:00 边界（官服 season_12 cur=2、season_1/7 mid-cycle 档 cur=1）；无编队不预建 `outer.squad`。实现改为 `take=min(pending, limit-used)`/`used+=take`/周期 `items={}`/锚点 cur/不写 squad（[tower-period-semantics.md](../research/tower-period-semantics.md)）。
- 附带修正：信用商店首见存档按 `shop.SOCIAL.curShopId=SOCIALYYYYMMDD` 判同日，不再无条件清 `SOCIAL.info`；HS/CLASSIC 月度重置从「整块清数组」改为「只归零当月 progress key（`12*(year-2019)-5+month`）」，常驻皮肤结构项与旧 key 保留。
- 验证：`tmp/s152/verify.mjs` 40 断言（首同步逐字节、跨月列表轮转与首次列表 delta 形状、当月 AAA90 归零/旧 AAA17·OLD1 保留、syncData 只读、真实档 1.json 保留 LS 14/HS 34/ES 22/CLASSIC 8、kill -9 重启、轮转后 SIGKILL 由 WAL op=212 重放补回）+ `tmp/s152/verify-tower.mjs` 18 断言（period 逐字节、跨期清空、扫荡累计封顶、满额零发放、squad 不预建）；build 0 warning、contract 310/348/309/348。
- 残留（记 WEAK）：HS 寻访/加急/模组数据块的 `info.count` 归零缺商品级数据；CLASSIC 中坚凭证 ladder 无当月编号规律；tower 旧档「剩余额度」形状的 `items` 会被读成已入库满额（至多等到下一奖励周期）；赛季结束后 termTs/cur 无官服样本。

## 四之七十三、第一百五十三切片（战斗掉落体系：DisplayDetailRewards 结算 + WAL 按结果重放）

- 性质：审计切片，修 battle DEV-2；判定变化 `/quest/battleFinish` WEAK→OK、`/campaignV2/battleFinish` DEV→OK；battle 计数 39/26/4/0/7 → **41/26/2/0/7**，合计 177/94/16/8/13 → **179/94/14/8/13**。
- 数据实测（内容包 3658 关）：`StageDropInfo` 的 `FirstPassRewards` / `FirstCompleteRewards` / `PassRewards` / `CompleteRewards` **整包全空**（0 关非空）；唯一可用数据是 `DisplayDetailRewards`（3101 关 / 13098 条，DropType 分布 ONCE 257 / NORMAL 2542 / SPECIAL 399 / ADDITIONAL 5410 / COMPLETE 4485 / CONDITION 5，无 `FUNITURE_DROP` 条目）。
- 实现（`battle.rs::resolve_stage` → `StageDropEntry`）：dt1/dt8 仍走 `first_rewards`（dt8 DIAMOND 入 `status.androidDiamond`）；dt2→`rewards`、dt3→`unusualRewards`、dt4→`additionalRewards`；`Type=FURN` 一律 `furnitureRewards`；每命中固定 1 件（内容包无 Count 字段）。
- WAL：campaign/quest/addon/rune/vecBreak 五个 finish payload 新增四类「已入账」结果，重放按 payload 发放**不重掷** ⇒ kill -9 不重复不丢失；响应端把四个 `b"[]"` 换成实际数组（alert 仍空）。
- 概率口径（**WEAK，非官服证据**）：ALWAYS=100%、ALMOST=75%、USUAL=40%、OFTEN dt2=15%/dt4=20%、SOMETIMES dt2=3%/dt3=4%/dt4=1%，取自 DoctoratePy `quest.py` / DoctorateTs `battle.ts` 的社区反推；随机源 = battleId+stageId+条目序号哈希（FNV-1a + splitmix64，无新依赖）。官服非空四数组抓包仍未找到，概率数值若要严格只能保留 ALWAYS（会丢概率掉落）。
- 验证：`tmp/s153/probe.mjs` **109 PASS / 0 FAIL** —— 真实档同步不产生掉落（inventory/gold/dungeon 逐字节一致、二次同步稳定）；main_01-07 必发 dt2 `30012` + dt4 `2001` 且不跨类；main_02-07 GOLD 必发；main_04-10 连打 12 局概率档分类边界无污染；演习/失败零掉落；重复 finish `result=1` 不重发；kill -9 重放存档逐字节一致且掉落恰好 +1；首通 dt8 `4002` 仅一次。
- 未做（WEAK）：掉落数量 >1、稀有度/addPercent 加成、`pro_` 50/50、全空重试；dt7 家具掉落整包无条目。

## 四之七十四、第一百五十四切片（buildRoom MaxCount/capacity 复核：无代码改动）

- 性质：复核切片，无路由判定变化、无代码改动（线计数不变，已含在 **179/94/14/8/13**）。任务来源是 `docs/audit/building.md` 早期「DEV-2 未修」旧正文，而同一文件上文已有「DEV-2 已修（第八十九切片）」记录。
- 实现复核（commit `a16748d`，2026-11-09）：`construction.rs:223-240` MaxCount 校验、`:351-359` room_max_count、`:361-376` count_room_id、`:549-582` write_manufacture_capacity（调用点 :315 建造 / :822 完成升级 / :950 降级）；`manufacture.rs:45-55` 读 `ManufactData.Phases.OutputCapacity`。
- 数据：Rooms MaxCount CONTROL 1 / MANUFACTURE 5 / DORMITORY 4 / TRADING 5 / POWER 3 / PRIVATE 8 / 其余 1 / ELEVATOR·CORRIDOR −1；OutputCapacity = [24, 36, 54]。
- 验证：`tmp/s154/probe.mjs` **60 PASS / 0 FAIL** —— CONTROL/DORMITORY 超限拒绝且 delta 空、快照完全不变；第 4/5 台制造站 capacity=24、建满 5 台后第 6 台空 delta；L3 54→降级 L2 36→L1 24、升级回 36/54、满级 upgrade 空 delta；SIGKILL 两次重放状态逐字节一致。
- 文档清理：`building.md:110-114` 旧「未修」正文改为「重复条目，以 :105-109 为准」，避免再派重复任务。

## 四之七十五、第一百五十五切片（加工站资源点生产端与 &bd 倍率族）

- 性质：审计切片，修 building DEV-5；判定 `/building/workshopSynthesis` DEV→OK；building 计数 50/11/4/0/2 → **51/11/3/0/2**，合计 177/94/16/8/13 → **179/94/14/8/13**（与第一百五十三切片合并后口径）。
- 修法（`crates/dtnext-rules/src/base/resource_points.rs` +295/−27、`workshop_synth.rs` +19/−7）：补齐办公室「每个招募位（额外位 = 办公室等级）」与控制中枢「每个 `<$cc.g.sui>` 岁干员进驻在宿舍/活动室以外设施 → `bd_b1+5`，最多 5 名」两族生产端；重写消费句式识别（富文本步长 / 纯数字 / 「每拥有」/关键词包裹），修掉 6 条把消费或阈值误判为产出的技能（`manu_prod_bd[000]`、`manu_prod_spd&limit&bd`、`trade_ord_spd&limit&bd`、`meet_spd_bd[001]`、`manu_prod_spd_bd[100]`、frost 阈值段），补齐 `，同时` 分句；新增通用 `resource_point_scaled_percent` 供加工站与概率副产物复用。
- `&bd` 倍率族：内容包 778 条 buff 中 19 条含 `&bd`，**全部不是 WORKSHOP 配方技能**（WORKSHOP 109 条内 0 实例）⇒ 按「数据无实例不发明」跳过；加工站唯一资源点消费是 frost，静态探针实测倍率 1.5/1.55/1.6/1.65/1.7 五档。
- 任务事件：分片层实时（`lib.rs:10884/10892`）与 WAL 重放（`:20184/20192`）本就接线，本切片只补探针证据（`guide_31=1`、`sub_30=300`，事件不夹 target）。
- 验证：`tmp/s155/probe.mjs` **90 PASS / 0 FAIL**（静态语义 43 + 服务端 A/B/C）——真实档首同步 building/inventory 逐字节零差异且不产生 `dnExt`；HIRE Lv3/Lv1 投影 `bd_a1_a1`=30/10 且 unassign 归 0；霜华+战车+4 名 ussg 跑 `times=300` → `guide_31=1`/`sub_30=300`、gold −240000、ap −108000000、副产物 47/300（rate 0.157）；kill -9 重启 building/inventory/mission 全一致不双发；PERF sync p50 23ms/p95 26ms、assign p95≤10ms、单次合成 p95 3ms。
- 跳过（WEAK/无数据源）：MEETING `&bd` 未投影、中枢跨设施 `&bd`（`control_prod_bd_spd` 等）与办公室联络速度已在第二百零二切片接入、仓库容量 `&bd` 未实现、活动室 `maxStationed=0` 无需生产。

## 四之七十六、第一百五十六切片（Sbv3 成就桥接勋章 2 模板 2 枚）

- 性质：非审计切片（无路由判定变化），勋章引擎覆盖 +2；审计计数不变 **179/94/14/8/13**。
- 背景：生息演算 V3 的 `Sbv3BattleTaskCount`（`medal_sandbox_2_05`，param `["sandbox_2","20"]`）与 `Sbv3ElectricScore`（`medal_sandbox_2_07`，param `["sandbox_2","3000"]`）此前因「只有当前局字段」跳过；新增只读桥接 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`：`complete.achievement` 含成就 → 取内容表成就阈值（`achieve_3_26`=50 个关卡内任务 / `achieve_2_3`=4000 能源产能）为下界；否则取 `pending.achievement[id][0]`；无条目或 0 进度不建档。
- 版本陷阱：同名成就 id 在 V2/V3 含义不同（V2 `achieve_3_26` 是「参加 7 次庆典比赛」、`achieve_2_3` 是「部署 8 个种植箱集群」），只能按 V3 内容表解释。
- 边界：桥接只服务导入档；本仓无 sbv 玩法路由，自建进度仍需任务领奖事件（未实现）。成就阈值 50/4000 高于勋章阈值 20/3000，桥接给的是「已完成」下界。
- 覆盖：引擎模板 99 → **101**、覆盖 1528 → **1530 枚（91.1%）**、未支持 151 → **149 枚 / 73 模板**。
- 验证：`tmp/s156/probe.mjs` **21 PASS / 0 FAIL** —— 真实档（无 SANDBOX_V3 档）不新增两枚（唯一新增是时间驱动 `medal_player_joingame_07`）；pending 半程更新既有条目 `[[7,20]]`/`[[1200,3000]]` 不点亮；pending 超阈值 `[[25,20]]`/`[[3300,3000]]` 点亮；complete 取 50/4000 下限并点亮；0 进度/无关成就不建档；既有 `fts>0` 冻结；二次同步幂等；kill -9 后条目逐字节一致。

## 四之七十七、第一百五十七切片（syncData 会话语义：三个时间戳只在登录时推进）

- 性质：非审计切片（无路由判定变化），修的是「首同步/每次同步响应永不重复」的会话语义；审计计数不变 **179/94/14/8/13**。
- 观察（用户要求）：本机真实档每 1s 连续 8 分钟 476 次 syncData，每次固定变 3 个叶子（`status.lastRefreshTs`、`status.lastOnlineTs`、`pushFlags.status`），响应字节数恒 1,312,399B；官服同一账号 10s 间隔 36 次用户对象**零变化**（`avgChangedLeaves=0`、`avgBytes=971,918`、`avgMs=279.7`）。
- 官服语义（两份跨会话抓档）：`lastOnlineTs == pushFlags.status == 登录时刻`（1794419570→1794444213）；`lastRefreshTs` 只在「跨天后首次登录」推进（1794344437→1794430811）。参考实现 `DoctoratePy/server/account.py:142-143/194-195` 是每请求写，本仓此前跟参考实现、与官服不一致。
- 修法：`mission.rs::reset_periodic` 只在 `day_due` 推 `lastRefreshTs`；`lastOnlineTs`/`pushFlags.status` 只在「新会话」（`lastOnlineTs<=0 || now-lastOnlineTs>=60`）写；shard live 与 `OP_SYNC_DATA` 重放删掉无条件置位（共用同一判定），删 state 未用 setter。
- 效果：真实档连续同步的用户对象与除顶层 `ts` 外响应体逐字节相同（顶层 `ts` 每请求都变，官服亦然）；官服档冻结导入首同步全分区 diff **4→1**（仅已知 `medal_player_joingame` 口径差）、dirty 分区 **3→1**；`tmp/s152/probe.mjs` 1 路径、`verify.mjs` 40/40、`verify-tower.mjs` 18/18 全绿。
- 验证：`tmp/s157probe/probe.mjs` **38 PASS / 0 FAIL**（同会话幂等 / 10s-61s 阈值 / 跨天只推锚并重建 DAILY / kill -9 重放不推进 / 官服档冻结导入三字段不变且除 medal 外逐路径一致 / 真实时钟新会话推进且二次同步幂等）。
- 取舍/未验证：服务端无登录事件，用 60s 间隔近似新会话（证据区间 10s~15h）；崩溃后 60s 内重连少写一次 `lastOnlineTs`（只影响名片展示时刻）；官服跨 04:00 的连续同步时序未直接观察。
## 四之七十八、审计过期行清理（2026-11 第二轮）

- 性质：文档复核（无代码改动、无路由判定实质变化），只把三处**已被后续切片修掉但表行未更新**的判定改回真相，避免后人据此生成重复任务。
- 改判 ① `/shop/buyCashGood` BUG→OK：第一百五十九切片复核 `shop_buy.rs:883-888` 首充取 `doubleCount`、非首充 `diamondNum+plusNum`、按商品各一次，118 断言覆盖 CS_1/CS_2/CS_3 与重复首充；默认 `free_cash=false` 是产品 fail-closed（`config.rs:53-55`）。
- 改判 ② `/pay/confirmOrder` BUG→OK：`pay.rs:368` 的 deliver 走同一个 `buy_cash_good` ⇒ 与直购共用首充账本，倍率自动正确；订单状态机/复核未变。
- 改判 ③ `/templateShop/getGoodList` BUG→OK：`template_shop.rs:82-125` 已改为只读（只拼 `allPriceDict` 与静态配置，`changed:false`，不补币不写档）；`nextSyncTime` 仍 -1（客户端不消费）。
- 顺带修正 ④ `battle.md` 的 `/quest/saveBattleReplay` 行：表行仍写 BUG「未置 hasBattleReplay=1」，实际 `battle.rs:1837-1875` live 与 WAL 重放均已置位、`getBattleReplay` 可回读（文件头计数早已是 BUG 0，行与计数不一致）。
- 顺带修正 ⑤ `/shop/getClassicGoodList` DEV 说明改为「第一百四十一切片已做窗口过滤，仍无官方时段轮换数据」，不再写「窗口顺移后常驻」。
- 计数：economy `32/22/7/3/2` → **35/22/7/0/2**；battle 行改正但计数不变（`41/26/2/0/7`，文件头已是 BUG 0）；总览合计 **308 = 179/94/14/8/13 → 182/94/14/5/13**（后被四之八十二对账修正为 **191/96/8/0/13**）。
- 教训：切片修完代码后必须同步表行，否则「已修」只存在于正文，后来者只读表格就会重复派活；本轮三处全是这类漂移。
## 四之七十九、第一百五十八切片（危机 V1 四个领奖端点取证：数据源不存在，不实现）

- 性质：取证切片，`crisis.rs` 零改动；四行判定保持 MISSING 但根因从「实现漏了」改写为「官服 live-ops 数据源不存在」，计数不变（**308 = 182/94/14/5/13**，与四之七十八的过期行清理合并后口径；后被四之八十二对账修正为 **191/96/8/0/13**）。
- 内容包：2.7.71 `crisis_table` 只有 `seasonInfo`（13 季）+ `mapRankInfo`（rank 奖励 `CRISIS_SHOP_COIN` 20/30/50，与三兑奖端点无关）；`activity.typeAct5d1Data={}`；`shop_client_table` 无 crisis 商品；`good_rs_`/`shopGoods`/`coinItemId`/`stagePointLevelInfo`/`stageChallengeInfo`/`normalTask`/`dailyTask` 七个 token 全 0 命中。
- 官方客户端 4 个历史版本（2020-07 Client1.1.50、2022-05 Client1.8.01、2023-04-01 即 CC#12 赛季内、2023-05 Client2.0.01）同样 0 命中；4 份真实 `/crisis/getInfo` 抓包 `data` 只有 `seasonInfo/trainingInfo/runeInfoList/stageRune` 且 `seasonInfo=[]`。
- 官服档：`crisis.shop` 26 条全 `count0`、四季 `taskList`/`pointList` 全 -1、`current=""`、`activity.TYPE_ACT5D1={}` ⇒ 无在季样本。
- 裁决：价格/奖励属于 live-ops 的 `/crisis/getInfo`+`/crisis/getGoodList` 载荷，包内没有；参考实现五仓均未实现；第三方 `opendoctoratepy` 的 `shop.json` 有 GPL-3.0 但无版本/来源标注且缺任务/积分数据 ⇒ 不采用。
- 交付：`tmp/s158/NOTES.md`（13.7KB）+ `tmp/s158/probe.mjs` **174 PASS / 0 FAIL**（静态证据 123 + 服务端现状 51：领奖不改 inventory/coin、kill -9 后 rts/pointList/购买记录持久且不双写）；Lead 独立复跑 174/0。
- 教训：MISSING 要先分辨「实现缺失」与「数据源缺失」；后者写清根因即可，硬编数值是发明。
## 四之八十、第一百六十切片（`/gacha/tenAdvancedGacha` 限定十连券识别）

- 性质：审计切片，修 economy DEV `/gacha/tenAdvancedGacha`（固定扣 `TKT_GACHA_10`、不识别限定券）；判定 DEV→OK。
- 数据：`gacha_table.LimitTenGachaItem` 26 条（只有 `ItemId`/`EndTime`），26/26 券唯一映射一个 LIMITED 池且券 `EndTime` 与池 `EndTime` 逐值相等（`LIMITED_TKT_GACHA_10_6701`↔`LIMITED_67_0_1`↔1763150399）；`LIMITED_16_0_1` 无券回退；9 个 LINKAGE 池 `LMTGSID` 为空。官方客户端 `RecruitSlideState.cs:957-981` 十连一律 `useTkt=CombineTenTicket(9)+itemList`。
- 修法（仅 `crates/dtnext-rules/src/economy/gacha.rs` +129/−6）：`GachaTables.limit_ten` 读表；`limited_ten_ticket` 按池 `LMTGSID` 去 `LMTGS_COIN_` 后缀匹配券 + `now<=EndTime`；`useTkt=2` 优先限定券、无则回退普通券；`useTkt=9/4` 的 itemList 逐项白名单（只放行抽卡货币；限定券须表内+未过期+匹配当前池），整单价值校验 ≥10 抽；live 与 WAL 重放共用同一函数。
- 验证：`tmp/s160/probe.mjs` **79 PASS / 0 FAIL**（10 case：真实档零差异、限定券优先/回退、跨池/过期/非货币/少付 400、`now==EndTime` 边界、普通池、WAL kill -9 不翻倍不丢）；Lead 独立复跑 79/0；build 0 warning、契约不变。
- 未验证：无券时 `useTkt=2` 扣普通券的官服口径未知；同窗口多限池可能 400（当前包单限池）；LINKAGE 券不做时间窗。

## 四之八十一、第一百六十三切片（危机合约 V2 存档字段形状：`current` 键与 -1 初值）

- 性质：非审计切片（无路由判定变化），修 `/crisisV2/getInfo`/`buyGood` 落档字段形状；来源是 task-94 调研（`docs/research/crisis-v2-shop-and-finish.md`）。
- 官服形状（`tmp/off/8c3d577f-…/syncData.json`）：`crisisV2` 顶层恰好 `current`/`seasons`/`shop`/`newRecordTs`/`nst` 五键；`newRecordTs=-1`、`nst=-1`、`current=""`、`shop={coin:1000,info:[23 条 count],progressInfo:{4 条}}`。
- 修法（`crates/dtnext-rules/src/game_modes/crisis.rs`）：`ensure_crisis_v2_root` 只保证 `current`，旧档 `currentSeason` 在 `current` 为空时继承后删除（一次性迁移）；`v2_get_info` 改写 `current`；`newRecordTs`/`nst` 初值 0→-1。
- 验证：`tmp/s163/probe.mjs` **48 PASS / 0 FAIL**（5 case：全新档键集恰五个 wire 键 + `current` 为 `crisis_v2_season_x_y` + 初值 -1 + 二次幂等；旧档迁移后键集正确；官服档导入 `shop.info` 23 条/`coin=1000`/`progressInfo` 4 条原样保留；`buyGood` 计数落档 + kill -9 重放不翻倍 + 初值仍 -1；WAL 重放保留迁移结果）；Lead 独立复跑 48/0。
- 未做：`getGoodList` 仍空壳、`buyGood` 仍不扣币不发奖（价格/内容物属 live-ops 或 B 级第三方夹具，需单独裁决）；`runeCount`/`commentNew` 需官服抓包；契约仍缺 `data`/`battleData` 字段声明（服务端已从原始 body 只读提取，不改契约形状）。
## 四之八十二、审计计数对账（2026-11 第二轮，机械复核）

- 性质：文档对账（无代码改动）。发现「逐路由表行判定 / 文件头统计 / summary 表格 / audit/README 表格」四来源长期手算漂移，用可复跑脚本 `tmp/audit-reconcile/count.mjs`（+`count.json`/`counts.txt`）机械重算，以**表行为权威**重排计数。
- 改判（均有代码行证据，见 `tmp/audit-reconcile/REPORT.md`）：① `battle` `/recalRune/battleFinish` DEV→OK（坏/缺 `data` 已 400、`completeState==3` 才计分、hp 落盘、record 单调、重放同口径）；② `battle` `/crisisV2/battleFinish` DEV→WEAK（战报通关校验与计分已在位，`runeCount` 为 `[n,n]`；残留 `commentNew/Old` 恒空、`battleLog` 不参与）；③ `economy` `/gacha/tenAdvancedGacha` DEV→OK（第一百六十切片）；④ `economy` `/templateShop/buyGood` DEV→WEAK（营业窗口/分组解锁/限购/PROGRESS 已实现，残留仅夹具数值）；⑤ `charBuild` 5 个「BUG→已修」行按统一口径计入 OK（19/5/0/0/0）。
- 已修的人为错误：summary/README 原合计 `182/94/14/5/13` 与其逐行和 `182/95/13/5/13` 不符（WEAK/DEV 各差 1）；`building` 头行按表行应为 53/11/1/0/2（原 51/11/3/0/2）。
- 本对账时刻计数：**308 = 191 OK / 96 WEAK / 8 DEV / 0 BUG / 13 MISSING**（battle 42/26/1/0/7、economy 36/23/5/0/2、building 53/11/1/0/2、session 29/26/1/0/2、mission 8/0/0/0/0、storyreview 2/3/0/0/0、charBuild 19/5/0/0/0、misc 2/2/0/0/0）；此后四之八十三～八十六继续改判（GP 列表 MISSING→OK、rune 取证 DEV→MISSING、商店六端点 DEV→WEAK、助战报告 DEV→WEAK），当前值见 audit/README 合计行 **191/103/1/0/13**。
- 教训：四来源靠手算必有漂移；每次改判定后必须跑脚本重算，且「已修」的行要同步改判定（否则正文说修了、表还记 BUG，后来者重复派活）。
## 四之八十三、第一百六十一切片：`/shop/getGPGoodList` 官方载荷数据化（经济 MISSING→OK）

- 问题：只回放静态夹具 12 条礼包，无窗口/等级/目录校验，月卡可被 `free_cash` 无限购买（每次 6 源石）。
- 证据：内容包 `ShopGPDataDict` 880 只存 goodId/展示名/条件类型，价格/items/限购/等级/窗口均来自 live-ops；官方真实响应抓包（`LocalArknights/data/shop/GPGoodList.json`，2026-11-08）36 件中 35 件在目录内，唯一例外月卡由根字段 `ShopMonthlySubGoodId` 指定；`AllProductList` 价格档与抓包逐项一致。
- 实现：`shop.rs::gp_list`/`gp_pack_sellable`/`refresh_gp_shop` + `shop_buy.rs` 两条购买路径共用判定 + `data/shop/GPGoodList.json`（37 件）+ WAL `OP_SHOP_REFRESH_GP=213`（`persist.rs`/`shard/lib.rs`）。
- 验证：`tmp/s161/probe.mjs` **87 断言全绿**（真实档 GP 子树零差异、官服档整 shop 零差异、未知/过期/等级/月卡拒绝、限购边界、票券正价、轮转持久 + kill -9 不双发）。
- 计数：economy MISSING 2→1、OK 36→37；总览 191/96/8/0/13 → **192/96/8/0/12**。

## 四之八十四、第一百六十二切片：`/rune/battleFinish` 取证（battle DEV→MISSING）

- 取证：63 表无 `rune_table`；`stage_table.RuneStageGroups` 无索引且 2.7.91 excel dump 为空；真实档/官服档无 `rune` 分区；客户端 `PlayerData` 无 Rune 字段；`/rune` 为退役旧模式；net `server.rs:4470-4487` 丢弃 `req.rune`；shard 把 score/from/to 置 0。
- 裁决：数据源不存在，不实现；`tmp/s162/NOTES.md`（含将来实现清单）+ `probe.mjs` **72 断言**，源码零改动。
- 计数：battle DEV 1→0、MISSING 7→8；总览 192/96/8/0/12 → **192/96/7/0/13**。
## 四之八十五、第一百六十四切片：商店列表载荷官服化（High/Classic/Low/EPGS/Rep/Social）

- 数据：同账号 2026-11-12 11:4x 官服真实响应替换 `data/shop/{High,Classic,Low,EPGS,Rep,Social}GoodList.json`（High 54/Classic 38/Low 37/EPGS 54/Rep 24/Social 10，均删 `playerDataDelta`），GP 刷 11-12 版（oneTime 30 + 目录内 GP_Once_1）；旧夹具专有批次 id 清除。
- 实现：`shop.rs` 六端点官方字段透传（High/Classic 不再裁剪窗口，含未来窗口；`newFlag/groups/groupsInfo/shopEndTime/type` 透传）+ `refresh_ls_shop`（Low 期次轮转，WAL `OP_SHOP_REFRESH_MONTHLY {"ls":true}`，过期不轮转、幂等）；`shop_buy.rs` Low 购买先轮转再校验截止窗口、High/Classic 按窗口拒绝；shard 接入列表/购买与重放。
- 验证：`tmp/s164/probe.mjs` **52 断言**（官服档 shop 分区严格零差异、六端点形状、Low 轮转 `…90→…91` + 二次空 delta、真实档 `…69→…91`、未来/未知/上期 goodId 拒绝、EPGS 无限库存复购、SIGKILL 重放不双扣不双发）。
- 计数：High/Classic/Low/EPGS/Rep 五条 DEV→WEAK、Social OK→WEAK ⇒ economy **36/29/0/0/1**，总览 192/96/7/0/13 → **191/102/2/0/13**。
- 参考：`docs/research/official-shop-payloads.md`（task-98）给出 7 端点完整形状、窗口语义、与内容包/夹具对照；`docs/research/cross-player-endpoints.md` 覆盖 invite/clue/assist 等跨玩家语义。
## 四之八十六、第一百六十五切片：`/building/getAssistReport` 时间桶对齐官服 04:00 日界

- 问题：响应恒 4 条空报告，`ts = now + [0,-86400,-172800,-345600]`——非本地 04:00 日界且跳过 -3 天用了 -4 天（4 桶跨 4 天不连续）；审计按 DEV 记。
- 官服证据（2026-11-12 抓包 `tmp/off2/…/assistReport.json`）：4 桶 `ts`=1794427200/1794340800/1794254400/1794168000 = UTC+8 04:00 日界当天/-1/-2/-3 天；`manufacture` **物品 id**→{count,time}（2002/3003）、`trading` 4001→{count,order}、`favor`→[{charInstId,favorChange:[a,b]}]（本账号 5 副手）。
- 修法：`crates/dtnext-shard/src/lib.rs` 新增 `local_day_boundary(now)`（与签到/开放平台/信用商店同口径），`get_assist_report_response` 用 `boundary + [0,-86400,-172800,-259200]`；三类统计仍为空（单账号无好友助战源，不伪造）。
- 验证：`tmp/s165/probe.mjs` **48 断言**（4 桶逐值一致、跨零点/04:00 稳定、二次请求逐字节相同、`playerDataDelta` 空、kill -9 不变）；Lead 独立复跑 48/0。
- 计数：building DEV 1→0、WEAK 11→12 ⇒ building **53/12/0/0/2**，总览 191/102/2/0/13 → **191/103/1/0/13**。
- 残留（WEAK）：跨玩家调研（`docs/research/cross-player-endpoints.md` §5）纠正——这是玩家**自己**基建最近 4 个游戏日的副手报告，数据全在本账号；缺的是日聚合点（制造产出/生产秒、贸易金条/订单数、副手信赖日增量 × 4 天环形桶，M–L），非跨玩家账本。
## 四之八十七、第一百六十七切片：`/building/getAssistReport` 自身基建 4 天副手报告日聚合（building WEAK→OK）

- 问题：165 只对齐 4 个 `ts` 桶，`manufacture`/`trading`/`favor` 恒空；跨玩家调研纠正为「玩家自己基建最近 4 个游戏日的副手报告」，数据全在本账号。
- 官服受控实验（授权账号 8c3d577f，云端场景执行器 + 每 20 分钟采样）：结算 11 份 3003（库存 2152→2163）+ 交付 1 单后 `getAssistReport` 响应**逐字节不变（1224B）** ⇒ 日内冻结、只在本地 04:00 日界结算；`time=77760=18×4320`（已结算方案数×`CostPoint`）精确；`favor` 只列 `building.assist` 有效槽、clamp 到 25570。
- 修法：`dnExt.building.assistReport` 两层——`cur`（当前游戏日累计，不下发）+ `days.<ts>`（已结算桶，`ts`=该游戏日结束的 04:00）；跨 04:00 后首次写/读把 `cur` 结算进 `days[cur.dayStart+86400]` 再开新 `cur`，窗口只留 `boundary(now)..-3d`；读端固定 4 桶、缺桶空对象（不伪造）。制造/贸易/信赖三源均来自自身存档，无 WAL 载荷改动、重放幂等。
- 验证：`tmp/s167/probe.mjs` **82 断言**（8 实例）；Lead 独立复跑 82/0；回归 s152（仅已知 medal 口径差 1 路径）、s157 38/0；build all-targets 0 warning、契约 310/348/309/348。
- 计数：building WEAK 12→11、OK 53→54 ⇒ building **54/11/0/0/2**，总览 191/103/1/0/13 → **192/102/1/0/13**。
- 残留：离线跨多日只结算成 1 个桶（中间日空）；`favor.before`=当日首次观测；官服档导入无 `dnExt` 历史 ⇒ 4 桶为空（不伪造）。
## 四之八十八、第一百六十九切片：邮件库迁入分片状态库 aux 行

- 问题：邮件库在 reactor 侧 `data/mails.json`（`MailStore` + Mutex + 原子 tmp+rename），与玩家存档不同源；领取要先改文件再投 WAL，崩溃窗口靠 `revert_claim` 兜，且文件不在分片快照/WAL 体系内。
- 改法：`crates/dtnext-rules/src/mail.rs` 只保留纯状态机 + 种子模板；分片新增 aux 行 `mail:<uid>`（该账号邮件数组 JSON）、`mail:seq`（mailId 计数器）、`mail:imported`（旧文件导入标记）；5 个 handler 改为 `ShardRequest::{MailMeta,MailList,MailReceive,MailReceiveAll,MailRemoveAll}`；响应由分片拼（`getMetaInfoList` 手拼 `{"result":[...]}`，其余复用 `mail_grant_items_response` / `remove_all_received_mail_body`）。新增 `Store::aux_set_durable`（redb `Durability::Immediate`）专供 aux 持久写。
- 关键教训：`Durability::None` 提交在下一次 Immediate 提交前不落盘；分区行有 WAL 重放兜底、aux 行没有 ⇒ 首版用 None 时 kill -9 后邮件行整段丢失并重新播种重复发奖（探针 A/C 抓到），改 durable 后全绿。
- 迁移：启动时若旧文件存在且未置 `mail:imported`，按 uid 一次性导入（重算 max mailId）；之后 `mail_path` 不再读写（config 注释已改）。
- 验证：`tmp/s169/probe.mjs` **37 断言**（种子/领取入账/一键领取/删除后不重播种/旧档导入/kill -9 后 claim 与库存一致不双计/无 seed 不伪造）；build all-targets 与 release 0 warning、契约 310/348/309/348 不变。
- 计数：session 的 mail 5 条行为不变仍 OK ⇒ 总览保持 **192/102/1/0/13**（308 条）。
- 取舍：多分片时 mailId 计数器各分片独立（单账号内唯一、跨账号可重号）；邮件读写依赖分片可用（无 `log_dir` 时 503）；legacy 导入把旧文件所有账号行复制进每个分片库（仅测试/迁移场景）；领取两阶段的极端崩溃窗口仍在（标记已 durable、入账未落盘时可 `revert_claim` 复位）。

## 四之八十九、第一百七十切片：非内容包配置与状态迁入 redb（配置库 / pay aux / social）

- 指令：用户要求「除了数据表以外的配置都迁移到数据库」；口径 = 内容包 `data/pkg` 的表是数据表，`data/` 下其余 JSON（shop 15、crisis 13、crisisV2 4、depot/voucher.json、gacha_detail_table.json、mail seed、pay orders、social）都是配置/状态。
- 分层：① `data/config.redb`（reactor 独占打开、`config` 表；启动一次性导入 34 行，带 mail seed 35 行；之后库是唯一来源，分片只拿解析后的静态表）；② pay 订单进玩家所属分片 `state.redb` aux 行 `pay:orders`（durable；旧文件一次性导入）；③ 社交独立 `data/social.redb`（aux 行 `social:state`）。
- 加载层：`dtnext-rules` 新增 `blob_source.rs`（`BlobSource`/`DirSource`/`MemorySource`），shop/credit/templateShop/pay/crisis/gacha/mail 增 `from_source`/`load_with_detail`/`load_seed_bytes`；`ShardOptions` 删 6 个路径字段改为 `config: Option<Arc<Store>>`。
- 验证：s170 28 断言（34 行导入/重启 imported=0/删源目录仍服务/mail seed 35 行）；s172 56 断言（旧文件导入、create→confirm、kill -9 不双发、无 log_dir 降级）；回归 s169 37、s161 87、s160 79、s162 72、s163 48、s164 52、s167 82；s152 仅已知 medal 口径差 1 路径。
- 计数：`/pay/getUnconfirmedOrderIdList` 的并发丢单风险随订单迁入单分片 durable aux 消除，economy WEAK→OK ⇒ economy **37/28/0/0/1**、总览 192/102/1/0/13 → **193/101/1/0/13**（308 条）。
- 教训：配置库无副本，写入必须 `Durability::Immediate`；「一次性导入 + 已存在跳过」才可重启（否则覆盖运维改库）；探针不隔离 `config_path` 会串到仓库 `data/config.redb`（s169 的「无 seed 邮箱应为空」假失败即此，已改每 case 独立库）；运行时 redb 必须进 `.gitignore`。

## 四之九十、第一百七十一切片：用户系统 wire 打磨（`/user/login` 独立 HGSDK 响应）

- 问题：`/user/login` 复用 `/account/login` 的 `login_body`（`Torappu.LoginResponse` 的 `secret/majorVersion`），客户端该类是 `HGSDK.LoginResponse`，`token` 是必读字段 ⇒ 登录后 token 拿不到；契约把请求体映射成 `token`，account/password/deviceId/platform 全丢。`sendSmsCode` 少 `code`，`guestLogin` 恒回 `{result:3}`（游客入口不可用），`changePassword`/`changePhone` 请求体带客户端不发的 `oldPassword`、缺 `phoneCode`。
- 依据：2.7.71 反编译树 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp`（`HGSDK/LoginRequest.cs`、`LoginResponse.cs`、`UserSendSmsCodeResponse.cs`、`ChangePhoneCheckRequest.cs`、`ChangePwdRequest.cs`、`ChangePhoneRequest.cs`、`UserGuestLoginResponse.cs`）逐字段比对；参考实现 SDK 会话层。
- 修法：契约 `endpoints.json` 11 条路由请求体改客户端字段（`sendSmsCode.type` 内部名 `sms_type`、wire 仍 `type`）；`type-map.json` mappings 按 CS 类重写，`/user/checkIn` 响应改 `CheckInResponse : PlayerDeltaResponse`（`playerDataDelta`/`signInRewards`/`subscriptionRewards`）。`server.rs` 新增 `user_sdk_login_body`（空账号 result4、空密码 result1）与 `user_guest_login_body`（成功体 + `issueAt/expiresIn/captchaTips`，token 可过 `/user/auth`）；短信/注册补 `role/issuedAt/expiresIn`；改密改绑补 `errMsg`/`code`；`state.rs` Single 模式 `login_body` 接受空 token；`item.rs` AP_SUPPLY 不再把 `AP_GAMEPLAY` 塞进响应 `items`。
- 验证：`tmp/s173/probe.mjs` **38 断言**（真实档登录字段、空账号/空密码、短信与注册、游客登录 token 过 `/user/auth`、改密改绑成功/失败体、合成档 AP_SUPPLY items 空且 delta ap 120、dev 模式 result3/任意 token）；契约 310/348/309/348、build all-targets 与 release 0 warning。
- 计数：session user 面 3 条 WEAK→OK（`/user/login`、`/user/sendSmsCode`、`/user/v1/guestLogin`；`/user/changePhoneCheck` 请求只有 token、单账号恒已登录，实际无待校验项，一并升 OK）⇒ session **32/23/1/0/2**、总览 193/101/1/0/13 → **196/98/1/0/13**（308 条）。
- 取舍：无账号库 ⇒ 不校验旧密码/手机号占用/密码未变，secret 不轮换；canonical `/user/auth/v1/*` 与 `/auth` 前缀未做（需真机抓包）；`checkIdCard/authenticateUserIdentity/updateAgreement` 仍忽略请求体。

## 四之九十一、第一百七十二切片：集成战略 rlv2 首批 4 路由（新建 `/rlv2` 面）

- 范围：`contracts/endpoints.json` 新增 5 条 `/rlv2/*`（createGame / chooseInitialRelic / chooseInitialRecruitSet / giveUpGame 为 implemented，finishEvent 为 planned），implemented 路由从 310 条增至 **314 条**；本条 4 条是**新实现路由，尚未逐条审计**，审计面计数（308 行）不变。
- 实现：`crates/dtnext-rules/src/rlv2.rs` 新增（约 1450 行，内容包 `roguelike_topic_table` 驱动）+ shard WAL op 214-217 + net 4 臂；`current` 八节形状、pending 链、分队 Buff、招募券组均按官服抓包与内容包对齐。
- 验证：`tmp/s174/probe.mjs` **54 断言**（真实档建局/选分队/选招募组与官服抓包逐值一致；错误主题与难度 400 不改档；重复调用幂等；kill -9 重放一致；放弃八节 null 且无局 result=1；rogue_6 push `rlv2ScrapLimit`；syncData 幂等、重启差异只落在无 rlv2 调用也出现的 status/mission/medal/shop/tower）；契约 315/348/311/348、build all-targets 与 release 0 warning。
- 计数：审计面不变（308 行 = 196 OK / 98 WEAK / 1 DEV / 0 BUG / 13 MISSING）；本切片新增 4 条未审计路由，见第五节。
- 取舍：`finishEvent` + zone1 地图生成留第一百七十三切片（官方地图生成按主题 adapter，缺真机抓包无法定死 zone 键与列数）；不叠科技树/难度修正；giveUpGame 只做僵尸态清空，对局中结算页留给 gameSettle。
## 四之九十二、第一百七十三切片：syncData 刷新门控（性能，不改语义判定）

- 范围：不新增端点、不改契约；只改 `dtnext-rules`（新增 `sync_refresh.rs`）与分片 `sync_data` / `OP_SYNC_DATA` 重放臂。审计面计数不变（308 行 = 196 OK / 98 WEAK / 1 DEV / 0 BUG / 13 MISSING），本切片不涉及逐路由判定。
- 问题：`refresh_missions` + `refresh_medals` 是回算型刷新，状态没变时纯幂等；原来挂在每次 syncData 上（稳态 13ms，其中勋章 12ms），且 WAL 重放逐条记录各回算一次 ⇒ 崩溃恢复时间随同步次数线性增长（400 条 ≈ 3.4s）。
- 实现：`dnExt.sync.refreshGate {v,ts,day}` 记「刷新后版本号 / 时刻 / 04:00 游戏日」，下次同步版本号吻合（门控写入自身 +1）、同日、≤60s 就跳过；`PlayerState::version()` 在任何真实写入时 +1，因此状态变化必然重算；重启版本归零必然重算一次；live 与重放共用同一门控。
- 数据（真实官服档 release，N=150）：syncData p50 14.89→1.84ms、mean 15.41→2.91ms；gzip p50 13.01→0.53ms；kill -9 重放启动 3,404→306ms；冷启动 157→162ms（噪声内）；其余端点无变化。
- 验证：`tmp/s175/probe.mjs` 19 断言（重复同步字节稳定、真实写入后失效并再稳定、重放后首响应与死前逐字节相同、跨 04:00 只变 status/mission/shop 且再稳定、无 ERROR）；回归 `tmp/s174/probe.mjs` 54/0、`tmp/qa16/probe_rev.mjs` 32/0；build all-targets 与 release 0 warning、契约 315/348/311/348。
## 四之九十三、第一百七十四切片：rlv2 4 路由补审 + 契约元数据缺口修复

- 范围：补审第一百七十二切片新建的 4 条 `/rlv2/*`（createGame / chooseInitialRelic / chooseInitialRecruitSet / giveUpGame），新增 `docs/audit/rlv2.md`；同时修掉 `misc.md` 挂账的契约元数据缺口。审计面 308 → **312 行 = 199 OK / 99 WEAK / 1 DEV / 0 BUG / 13 MISSING**（按路径去重已审 310 条 / implemented 314 条）。
- 判定：4 条 **3 OK / 1 WEAK**。OK 三条以官方真实客户端抓包为 golden 逐值对拍（createGame `_response92` 的八节形状/pending 链/属性初值；chooseInitialRelic `_response94` 的 `r_0=rogue_2_band_22`+`dice=rogue_2_dice_5`+`maxLevel 11`；chooseInitialRecruitSet `_response96` 的 tank/caster/sniper 三券与 `GAME_INIT_RECRUIT.tickets` 回写）。WEAK = giveUpGame 对局中放弃只清空八节，缺官方 `_response262`（17,636B）的 `state=PENDING` + `GAME_SETTLE` pending + `record.brief`（依赖 `finishEvent`/`gameSettle`）。
- 代码/契约修正：`GiveUpOutcome::NoRun` 由 `result:1` 改字符串 `"ok"`（官方 474B/212B 两条僵尸态样本都是 `result:"ok"`；CS `RoguelikeTopicGiveUpGameResponse` 无自有字段）；`/rlv2/giveUpGame` 的 `result.source` client → compat；`contracts/type-overrides.json` 14 → 30 条（reslock lockInventory/lockConsumable、templateTrap/setTrapSquad、performanceStory/startStory 仅 request；另按 QA17 回归把切片171 的 12 条 `/user/*` 字段持久化），`tools/type-map-gen` 支持显式 `request_fields`/`response_fields`，重生成 type-map（185→192 both、155→147 unmatched、30 overrides）与 generated.rs；`/performanceStory/startStory` 响应保持 null（CS 树只有 abstract `ExaminResponse`）。**QA17 复核发现的回归**：切片171 手工改 type-map 未持久化，全量重生成会冲掉 12 条 `/user/*`；`-Check` 绿只说明自洽，不说明语义连续。
- 顺带发现（去重对账）：除 rlv2 4 条外，`/char/changeMarkStar` 与 `/retro/` 3 条也从未审计——已派补审（报告 `tmp/gapaudit/REPORT.md`），结果并入下一节，第五节据此改写。
- 验证：`tmp/s176/probe.mjs` 51 断言（无对局放弃回 `"ok"` 且不写 WAL/不改档、对局中放弃八节 null、重复幂等、未知主题/难度/模式 400 不写档、开局链形状、rogue_6 推送与模块、kill -9 两轮重放）；回归 s174 54/0、s175 19/0；`type-map.ps1 -Check` 与 `contract.ps1 -Check` up to date（315/348/311/348）；build all-targets 与 release 0 warning。

## 四之九十四、第一百七十四切片续：4 条漏审路由补审 + 奖励类型分派修复

- 范围：`/char/changeMarkStar` 与 `/retro/{unlockRetroBlock,getRetroTrailReward,getRetroPassReward}`（对账时发现 summary 旧口径只报 rlv2 4 条未覆盖，实际还漏了这 4 条）。新增审计文档 `gapaudit.md`。
- 判定：**2 OK / 2 WEAK / 0 DEV / 0 BUG / 0 MISSING**（retro 3 = 1 OK / 2 WEAK，char 1 = 1 OK）。OK = changeMarkStar（wire/delta/持久化/WAL 与官方抓包一致）、getRetroTrailReward（门槛/幂等/重放正确，M1 修复后奖励落点正确）；WEAK = unlockRetroBlock（成功响应多 `result:0`，客户端默认值无害）、getRetroPassReward（当前内容包无 `retroData` 数据源，恒空且无副作用）。审计面 312 → **316 行 = 201 OK / 101 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 314 条全部覆盖。
- 必须修 M1（已修）：`crates/dtnext-rules/src/economy/grant.rs` 的 `grant_reward` 缺 `UNI_COLLECTION` / `PLAYER_AVATAR` 分支，二者落到 `inventory_add` —— 回溯轨迹 1_3 的 `uni_set_pizza` 未展开 16 件家具、1_5 的头像未写 `avatar.avatar_icon`，且 inventory 被写脏。修法按参考实现 `inventory.ts:646-676`：PLAYER_AVATAR 写 `{ts,src:"other"}`；UNI_COLLECTION 读 `item_table.UniCollectionInfo[id].UniqueItem`（实测 55 条、`uni_set_pizza` 16 条 `FURN`）逐条递归发放并在响应 items 展开；`retro_trail_reward` 改走 `grant_rewards`。影响任务/邮件/活动等所有奖励管线。
- 契约元数据：overrides 30 → 34 条（补 changeMarkStar / retro 两条 / storyreview trailReward，修掉 storyreview.md R5 的后缀误配）；`/char/changeMarkStar` 的 `set` required false → true；重生成 type-map（348 paths / 195 both / 144 unmatched / 34 overrides）与 generated.rs。
- 关联缺口：**retro 初始化 seeding 缺失**（fresh 无 `user.retro`；内容包 `InitRetroCoin=2`/`RetroCoinPerWeek=3` 指明初值），建议另立 MISSING 切片。
- 验证：`tmp/gapaudit/probe.mjs` 92/0（修前 87 PASS + 5 缺陷确认）；回归 s176 51/0、s174 54/0、s175 19/0；build all-targets 与 release 0 warning；type-map/contract -Check up to date。

## 四之九十五、第一百七十五切片：rlv2 finishEvent 与 zone1 地图

- 范围：`/rlv2/finishEvent`（此前 planned，本切片实现并审计）。官方取证：12 份 `rlv2_finishEvent*.json`（`tmp/rlv2/zone1-captures.md`，254 份含地图响应统计）+ 参考实现算法通读（`tmp/rlv2/zone1-algorithm.md`，478 行）。
- 实现：新增 `crates/dtnext-rules/src/rlv2_map.rs`（800 行）六主题 zone1 生成；`rlv2.rs:550` `finish_event` 状态机；shard op=218 + 重放、net handler、契约 planned→implemented。
- 判定：**WEAK**。OK 的部分：`map.zones` 键 `"1"`/`zone.index=1`/节点 `index=x*100+y`/字段白名单/`next` 排序/终点 `next:[]`/`zone_end` 与抓包一致；rogue_1 6 列 13 节点、rogue_2 5 列 7/9 节点、rogue_3 4 列 9/10 节点 + 非起点 `type=256+visibility` 与五张 canonical 图同构；状态机 rogue_1/2 → `WAIT_MOVE`、rogue_3 → `PENDING`+`PREDICT`。WEAK：官方响应还写 `record` 节、rogue_3 改写 `module.totem.predictTotemId`/`vision` 并删 `module.chaos.predict`、`innerMission`/`population.cost`，本实现未写；rogue_4/5/6 无抓包（按参考实现投影，rogue_6 仅 single-exit 模板）；重复调用回 400（官方未抓包）。
- 关键裁决：**抓包优先于参考实现**——官方 rogue_1 zone1 是 6 列（参考实现硬编码 4 列）、rogue_2 中间列可 3 节点、rogue_3 起点 2 战 + 层末 2 个 BATTLE_SHOP，均按抓包实现。
- 契约/计数：endpoints 315（+1 implemented）、covered 311→312；审计面 316→**317 行 = 201 OK / 102 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 315 条全覆盖。
- 验证：`tmp/s177/probe.mjs` 158/0（六主题、kill -9 前后 zone 逐字节一致、WAL 重放、真实档 syncData 零差异、p50 0.4ms）；回归 s176 51/0、s174 54/0；build all-targets/release 0 warning；contract -Check 315/348/312/348。
## 四之九十七、第一百七十七切片：rlv2 moveAndBattleStart 与 battleFinish（战斗闭环入口）

- 范围：新增 `/rlv2/moveAndBattleStart` 与 `/rlv2/battleFinish`（此前均 planned；契约 316→318 endpoints、covered 312→314）。官方取证：`docs/research/rlv2-combat-loop.md`（420 行；56 份 `moveAndBattleStart` + 56 份 `battleFinish` 响应、2.7.71 客户端请求/响应类、参考实现 `battle.ts:552-1230`），以及把 479 份 rlv2 抓包按 seq 串出的 pending index 链。
- 实现：`crates/dtnext-rules/src/rlv2.rs` 新增 `move_and_battle_start`（`to` 权威、节点补 `stage`+`fts`、前插 `BATTLE`、事件创建计数器落 `dnExt["rlv2","eventSeq"]`）、`battle_finish_with_data`（复用 `tower.rs` 的 `login_time_of`/`decrypt_battle_data` 解 AES 战报）、`battle_finish`（胜且非终战 → `apply_battle_exp` + `BATTLE_REWARD` 骨架；败/终战 → `GAME_SETTLE`）、`apply_battle_exp`（`DetailConst.PlayerLevelTable` 循环升级，三星 +3 经验）；`crates/dtnext-shard/src/persist.rs` op=220/221 + worker/重放；`crates/dtnext-net/src/server.rs` 两个 handler。
- 判定：**2 WEAK**（rlv2 8 条合计 **3 OK / 5 WEAK**）。OK 的部分：响应顶层只有 `battleId`+`playerDataDelta`、delta 只写 `current{player,map}`、`cursor`/`trace`/`PENDING`/`BATTLE` 形状、`completeState>=2` 判定、三星经验与人口/容量的等级表口径、全部错误路径 400 不改档、op220/op221 重放幂等。WEAK：战斗奖励组固定空骨架（生成规则只有参考实现单源）、`earn.damage/hp/shield` 恒 0、`GAME_SETTLE.brief/record` 空、`diceRoll` 写 `[1]`（官方样本 `[2]`）、`boxInfo`/`tmpChar` 空、`stageId`/`squad` 不消费、胜利后不写 `map`（官方在 `finishBattleReward` 才展开）。
- 关键裁决：① pending 的 `index:"e_N"` 是**事件创建计数器**而非消费数（官方同一条链 `e_0..e_55`）⇒ wire 无该字段，必须服务端私有持久化，否则重放把新事件重编号成 `e_0`；② `data` 的 AES 战报是唯一判定源（`battleLog` 只是 base64+ZIP 的 Journal）；③ 终战判定 `zone_end || node.type&4`；④ 奖励组宁可留空骨架也不假造——假奖励会污染经济且难回溯。
- 契约/计数：endpoints 318（+2 implemented）、covered 314；审计面 318→**320 行 = 201 OK / 105 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 318 条全覆盖。
- 验证：`tmp/s179/probe.mjs` 90/0（真实档 syncData 零差异、开战 delta 节数与节点 `stage`/`fts`、三星/二星/败三分支、错误路径不写 WAL、op220/op221 两处 kill -9 重放、p50 0.7ms/0.9ms）；回归 `tmp/s177` 158/0（C4 索引改为按 createGame 的 pending 条数推导）、`tmp/s178` 43/0、`tmp/s176` 51/0、`tmp/s174` 54/0；build all-targets/release 0 warning；`contract.ps1 -Check` = 318/348/314/348。
## 四之九十六、第一百七十六切片：rlv2 confirmPredict（预测确认）

- 范围：新增 `/rlv2/confirmPredict`（此前无路由，契约 315→316 endpoints；`surface:"generic"` 不计 covered，312 不变）。官方取证：15 份 `rlv2_confirmPredict_response*.json`（空请求体；响应只含 `playerDataDelta`，`current.player` 从 `PENDING + pending=[PREDICT]` 到 `WAIT_MOVE + pending=[]`，其余字段逐值不变）+ 2.7.71 客户端 `RoguelikeConfirmPredictRequest/Response`（空体、只有基类 `PlayerDeltaResponse`）。
- 实现：`crates/dtnext-rules/src/rlv2.rs` `confirm_predict`（无局/无 PREDICT 双 400；只写 `current.player`）；`crates/dtnext-shard/src/persist.rs` op=219 + `lib.rs` worker/重放；`crates/dtnext-net/src/server.rs:5415` handler；契约 `surface:"generic"`（`service-codes.json` 348 条无该 code，与 createGame/giveUpGame 同属 topic 级）。
- 判定：**WEAK**。OK 的部分：状态迁移（`PENDING→WAIT_MOVE`、删 PREDICT）、请求空体、响应顶层只有 delta、无 `deleted`、幂等（二次 400 不回滚）、崩溃重放（op218 后确认、op219 后不重复消费）。WEAK 的原因：官方 delta 里还有内容未变的 `record`/`map`，本实现只写 `player`（客户端已持有，行为等价但不逐字节一致）。
- 关键坑：真实档无对局时 `current.player` 不是缺失而是 `state:"NONE"` 的默认对象，无局判据必须落在 `state` 上；第一版按「player 存在与否」判断，探针抓到错误文案「当前没有待确认的预测」。
- 契约/计数：endpoints 316（+1）、covered 312（generic 路由不计入 service-code 覆盖）；审计面 317→**318 行 = 201 OK / 103 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 316 条全覆盖。
- 验证：`tmp/s178/probe.mjs` 43/0（含两处 kill -9 重放、二次 400、rogue_2 无 PREDICT、p50 0.26ms/p95 0.33ms）；回归 s177 158/0、s176 51/0、s174 54/0；build all-targets/release 0 warning；contract -Check 316/348/312/348。
## 四之九十八、第一百七十八切片：rlv2 chooseBattleReward 与 finishBattleReward（战斗奖励消费）

- 范围：新增 `/rlv2/chooseBattleReward` 与 `/rlv2/finishBattleReward`（此前均 planned；契约 318→320 endpoints、covered 314→316）。官方取证：`docs/research/rlv2-battle-reward.md`（350 行；56 份 battleFinish = 51 组 `BATTLE_REWARD` + 5 份 `GAME_SETTLE`、183 组/224 项、组大小 1/2/3=147/31/5、多选组 36）+ 76 份 choose 响应 + 2.7.71 `RoguelikeSelectRewardRequest{index,sub}`/`RoguelikeFinishRewardRequest` 空体。
- 实现：`crates/dtnext-rules/src/rlv2.rs` `choose_battle_reward`（组/子项选择、`done` 幂等、按内容包 `Items.Type` 分发表发奖、招募券前插 RECRUIT）与 `finish_battle_reward`（清 BATTLE_REWARD → WAIT_MOVE）；`crates/dtnext-shard/src/persist.rs` op=222/223 + worker/重放；`crates/dtnext-net/src/server.rs` 两 handler；契约 planned→implemented。
- 判定：**2 WEAK**（rlv2 10 条合计 **3 OK / 7 WEAK**）。WEAK = 奖励生成仍是空骨架（只有参考实现单源）、招募券只写 `state=0/list=[]`（官方 `state=1` + 服务端候选）、`finishBattleReward` 不处理层终点立刻转 PENDING 的 2/51 样本。
- 关键坑：**`inventory`/`module`/`buff` 是 `rlv2.current` 的兄弟节**，第一版写进 `player` 导致钥匙/骰子全部读不到（探针 I1 立即失败）；修法是把 `current` 作为发奖上下文，`player` 单独传。
- 契约/计数：endpoints 320（+2 implemented）、covered 316；审计面 320→**322 行 = 201 OK / 107 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 320 条全覆盖。
- 验证：`tmp/s181/probe.mjs` 37/0（9 组奖励逐组断言、券/钥匙/骰子/HP 夹取、二次 finish 400、op222 kill -9 重放、两次 sync 逐字节相同、p50 0.34ms）；回归 s179 90/0、s178 43/0、s177 158/0、s176 51/0、s174 54/0；`contract.ps1 -Check` = 320/348/316/348。

## 四之九十九、第一百八十切片：rlv2 地图第 2..7 层生成

- 范围：`crates/dtnext-rules/src/rlv2_map.rs` 由 zone1 扩到 zone 2..7（rogue_1=6/rogue_2=7/rogue_3=7/rogue_4=8/rogue_5=8/rogue_6=6；超限 400）。非路由切片，审计面行数不变（仍 322 行）。
- 实现：`generate_zone` 按主题上限分派；zone≥2 先用 `fnv1a(seed,"map|zone|{theme}|{zone}")` 重派生种子；zone1 六个原生成器未动，全部 call site 仍传 zone=1。
- 判定：**扩展成立、未接线**（moveTo/层推进/持久化不在本片，属 WEAK 待后续切片；第一百八十一切片已接线 moveTo）；rogue_1/4/5/6 的 ≥2 层、rogue_6 模板选取、`zone_s_*` 特殊区均为参考实现投影（无抓包）。
- 验证：`tmp/s180/verify.mjs` **21212 断言/0 FAIL**（zone1 六主题×4 seeds 与 HEAD 逐字节相同 + 2..7 层形状/连通/稳定性/上限报错 + 抓包列数对齐）。

## 四之一百、第一百八十一切片：rlv2 moveTo（非战斗节点与 key 边）

- 范围：新增 `/rlv2/moveTo`（此前无契约、无实现；契约 320→321 endpoints、covered 316→317）。官方取证：`docs/research/rlv2-move-scene.md`（367 行；51 份 moveTo 响应 = SCENE 20 + BATTLE_SHOP 3 + 其余非事件节点）与 2.7.71 `RoguelikeMoveToRequest{to}`。
- 实现：`crates/dtnext-rules/src/rlv2.rs:879` `move_to`（WAIT_MOVE+空 pending、next 邻接/key 竖边扣 `UnlockRouteItemId×Count`、战斗节点 400、入口列 `position=null` 取该层最小 x）；SCENE/BATTLE_SHOP 生成 helper；delta 只写 `current{player,map}`（key 边加 `inventory`）；`persist.rs` op=224、shard worker/重放、net `Handler::Rlv2MoveTo`。
- 判定：**1 WEAK**（rlv2 11 条合计 **3 OK / 8 WEAK**）。WEAK = SCENE 选项子集/预 roll 为抓包拟合、`selectChoice` 未实现 ⇒ zone_end 层推进不接线（只产事件）、BATTLE_SHOP 商品无内容包来源属投影、rogue_1/4/5/6 无抓包按同规则投影。
- 同片修复 QA19 M1（`9ec41bb`）：`chooseBattleReward` 的 `sub` 改为精确匹配、不匹配 no-op（原先回退 `items.first()` 会「随机发一件奖励」）；`tmp/qa19/probe_rev.mjs` 73/0。
- 契约/计数：endpoints 321（+1 implemented）、covered 317；审计面 322→**323 行 = 201 OK / 108 WEAK / 1 DEV / 0 BUG / 13 MISSING**，implemented 321 条全覆盖。
- QA20 复核：切片181 首提交漏 WAL op224 重放臂、误纳入并行管理后台块，修正 `d3e848f`（干净 worktree build/release EXIT 0）；`chooseBattleReward` no-op 仍写 op222 待切片182 修。
- 验证：`tmp/s182/probe.mjs` **94/0**（真实档零差异、非法/非邻接/同点/战斗节点 400 不改档不写 WAL、SCENE 家族子集与 `choiceAdditional.rewards`、BATTLE_SHOP 形状、key 扣钥匙 5→4、kill -9 重放一致、p50 1.86ms/p95 2.14ms）；回归 `tmp/qa19/probe_rev.mjs` 73/0、`tmp/s181/probe.mjs` 37/0、`tmp/s179/probe.mjs` 90/0。


## 四之一百零一、第一百八十二切片：rlv2 selectChoice 与 QA20 修复

- 性质：实现切片（rlv2 第 12 条路由）+ QA20 两处修复（S1/M3），不改既有判定。
- 范围：`/rlv2/selectChoice`（`RoguelikeSelectChoiceRequest{choice}` / `RoguelikeSelectChoiceResponse : PlayerDeltaResponse{items:List<RoguelikeItemBundle{id,count}>}`）；同片把 `chooseBattleReward` 的 no-op 从「无条件写 op222」改为「changed 才写」，`moveTo`/`moveAndBattleStart` 的 `to` 规范化为 `{x,y}`。
- 实现：`crates/dtnext-rules/src/rlv2.rs` `select_choice`（LEAVE 按「本层最大 x 列」进层、WISH 奖励移入 DICE、EXPEDITION/BATTLE/链式 SCENE/INIT 支援）；`crates/dtnext-shard/src/persist.rs` op=225 + shard/net 接线；契约 321→322 endpoints、covered 317→318。
- 判定：**1 WEAK**（rlv2 12 条合计 **3 OK / 9 WEAK**）。WEAK = DICE 结算与骰值不追官方随机、链式场景 choices 按 family 拟合、独立场景/TELEPORT/特区/MISSION 未实现。
- 关键取证修正：层推进判据是「当前节点位于本层最大 x 列」而不是 `zone_end` 标志（n=243 停留节点是 WISH type=512；n=159/343 在 x<max 都是 WAIT_MOVE）——原 move-scene 调研的 `zone_end` 口径作废。
- 验证：`tmp/s183/probe.mjs` **66/0**（链式/进层/EXPEDITION/BATTLE/WISH/INIT 支援/坐标规范化；SIGKILL 重放 player/map/inventory 全等；p50 1.92ms/p95 3.46ms）；回归 `tmp/s182` 94/0、`tmp/s181` 37/0、`tmp/s179` 90/0、`tmp/qa19/probe_rev.mjs` 73/0；干净 worktree HEAD build all-targets/release EXIT 0。
- 同轮调研（未提交前随 docs）：`docs/research/rlv2-game-settle.md`（gameSettle 全链缺失，建议 A→D 四步）、`docs/research/rlv2-fog-nodes.md`（迷雾 shadow 模型、第二场战斗卡住根因、vision 口径与 7 步修法）。

## 四之一百零二、第一百八十三切片：rlv2 迷雾 shadow 与 vision

- 性质：实现切片（既有 12 条路由的语义补全，不新增端点），修 QA21 S1。
- 实现：`crates/dtnext-rules/src/rlv2_map.rs` 增 Grid shadow（`real_types/real_stages`）与 `generate_zone_with_truth`（仅 rogue_3 写 `dnExt.rlv2.truth`）；`rlv2.rs` 增 truth 读取、`vision_value`/`MaxVision` 上限、难度 `modeGrade>=12` 进 zone1/3/5 各 -1、`recompute_fog`（可回退）、`reveal_entry_layer`/`refresh_cursor_fog`、key 边扣 `module.vision`、moveTo/moveAndBattleStart 以 shadow 判真实 type/stage、`finishBattleReward` 预写邻接战斗节点 stage、VISION 奖励与分队初值 3；`next_event_index` 缺 `ext.rlv2.eventSeq` 时按 pending 最大 e_N+1（QA21 S1）。契约不变 322 endpoints / 318 covered。
- 判定：rlv2 仍 12 条 3 OK / 9 WEAK（迷雾/vision 从 WEAK 转为已实现，细节 13）；无 DEV/BUG/MISSING。
- 验证：`tmp/s184/probe.mjs` 71/0（真实档零差异、连续两场战斗打通、masked 不泄露真实 type/stage、vision 3→2、未访问列 re-hide、grade15 vision=2、旧档无 truth 400 禁猜且不写 WAL、导入官方档事件从 e_16 起、kill -9 两次重放 map/truth/vision 逐字节一致）；回归 s183 66/0、s182 94/0、s181 37/0、s179 90/0、s180 verify 21212/0；干净 worktree（HEAD+本切片）build all-targets/release EXIT 0。
- 遗留 WEAK：`vision_limitation_up`、`zone_s_*` 特区、请求 `stageId` 不信任、旧档无 truth 只能 400（R25-R27）。
<a id="rlv2-recruit"></a>
## 四之一百零三、第一百八十四切片：rlv2 招募链三端点

- 性质：实现切片（**新增 3 条端点**，rlv2 12→15 条；契约 322→325 endpoints、318→321 covered）。
- 实现：`crates/dtnext-rules/src/rlv2.rs` 新增 `active_recruit_ticket`（:3586）、`recruit_char`（:3736）、`close_recruit_ticket`（:3875）与辅助 `recruit_population_for`/`recruit_ticket_info`/`profession_mask`/`build_recruit_candidate`；`crates/dtnext-shard/src/persist.rs` 新增 `OP_RLV2_ACTIVE_RECRUIT_TICKET=226`/`OP_RLV2_RECRUIT_CHAR=227`/`OP_RLV2_CLOSE_RECRUIT_TICKET=228`，`lib.rs` 变体/dispatch/worker/重放；`crates/dtnext-net/src/server.rs` 三个 handler；契约三条 `planned→implemented`（active/close body `{id}`、recruit body `{ticketIndex,optionId}`，recruit response_layout 多 `chars(json)`）。
- 判定：rlv2 15 条 3 OK / 12 WEAK（新增三条均 WEAK），无 DEV/BUG/MISSING；细节 14 与 R28-R30。
- 关键实现事实：券 `ProfessionList` 是 `ProfessionID` 序号而 `character_table.Characters[].Profession` 是 `ProfessionCategory` 位掩码，必须 `1<<id` 按位匹配（第一版相等比较导致坦克票串狙击）；候选形状按抓包保留 `skills/equip/currentEquip`；`troop.chars` 的 key 是字符串、`instId` 是数字，response `chars[0].instId` 保留选项号字符串；希望成本 `population.cost += 候选 population`（曲线硬编码 WEAK）。
- 验证：`tmp/s185/probe.mjs` **106 断言 / 0 FAIL**（真实档零差异、三票全链、重复 active no-op、非法 option 不改档、close 三态、kill -9 重放、无局 400 不写 WAL）；回归 s179 90/0、s181 37/0、s182 94/0、s183 66/0、s184 71/0、s180 verify 21212/0；Lead 在干净 worktree 独立复跑 106/0；契约 325/348/321/348。
- 同轮调研（随本批 docs 提交）：`docs/research/rlv2-dice-choice.md`（353 行，diceChoice wire/LEAVE/REROLL/事件档位 19/19 对拍）与 `docs/research/rlv2-shop-data.md`（336 行，官方 wire 是 `/rlv2/shopAction`、价格公式 `ceil(origCost×_retainDiscount)`、r2 DICE 延迟换货）。

## 四之一百零四、第一百八十五切片：rlv2 gameSettle 规则核心（阶段1）

- 性质：规则层实现切片（**不接网**，路由仍 planned；不新增端点，契约不变 325/348/321/348）。
- 实现：新增 `crates/dtnext-rules/src/rlv2_settle.rs`（576 行）`pub fn game_settle(state,pkg,now)->GameSettleOutcome`（theme/game{brief,record,score[,challenge]}/outer 五节/current 八节 null/清 `dnExt.rlv2.truth`）与 `pub fn build_detail_str`（base64+zlib stored）；`rules/lib.rs` 加 `pub mod rlv2_settle;`。
- 判定：rlv2 行数不变（未接网不计路由），细节 15 与 R31。
- 关键公式：detail 7 行 → raw=Σ第二列 → `score=floor(raw×factor)`（factor 读 `Difficulties.ScoreFactor`，HARD 回退 (NORMAL,4) 单样本 WEAK）；`buff=1.2000000000000002` 字面量；`bp.cnt=floor(score×buff)`、`bp.to=min(TokenNum,from+cnt)`；accumulation 上限 rogue_2=22400/rogue_3=20000（真实档触顶实测 WEAK）；detailStr 用 zlib stored（rules 无 flate2），`zones[].steps` 留空。
- 验证：6 份官方抓包（2047/2125/2233/2403/706/264）逐字段 **48 PASS / 0 FAIL**；detailStr Node `zlib.inflate` 6/6 + 结构断言 **68 PASS / 0 FAIL**；`cargo build -p dtnext-rules --all-targets` 0 warning；Lead 复核并提交 740a368。
- 阶段2 已落地（见四之一百零六）。

## 四之一百零五、第一百八十六切片：rlv2 diceChoice（LEAVE/REROLL）

- 性质：新增端点切片（`POST /rlv2/diceChoice`），契约 326 endpoints / 348 codes / **322 covered** / 348 mappings。
- 实现：`crates/dtnext-rules/src/rlv2.rs` 新增 `dice_choice`（:3916）与 `apply_dice_mutation`/`dice_face_count`/`dice_reroll_result`；`crates/dtnext-shard/src/persist.rs` 新增 `OP_RLV2_DICE_CHOICE=229`，`lib.rs` 变体/dispatch/worker/重放；`crates/dtnext-net/src/server.rs` 新增 handler；契约新增一条（body `choice:string required`、response_layout 只有 `playerDataDelta`）。
- 判定：rlv2 16 条 3 OK / 13 WEAK（diceChoice 记 WEAK），无 DEV/BUG/MISSING；细节 16 与 R32-R35。
- 关键实现事实：LEAVE 应用 `result.mutation`→`troop.chars[instId].charBuff`、逐件 `grant_reward_item` 发奖，**发奖后重读 pending 再按事件 index 移除 DICE**（发奖可能前插 RECRUIT），剩余 pending 空→`WAIT_MOVE`；REROLL 扣 `module.dice.count`、旧 result 进 `_history`、按 `DicePointMax` 档位重投、`rerollCount-1`、保持 `PENDING`，面数读 `Dice.DiceFaceCount`（12/8 面实测）；种子 `seed(now,theme,"dice-reroll|index|history_len|group")` 保证实时/重放一致。
- 验证：`tmp/s187/probe.mjs` **109 断言 / 0 FAIL**（debug/隔离 release/干净 worktree patch release 三处一致）；Lead 在独立 worktree（HEAD b49eee9+补丁）构建并复跑 109/0，回归 s179 90/0、s181 37/0、s182 94/0、s183 66/0、s184 71/0、s185 106/0；PERF diceChoice p95 1-2ms。
- 遗留 WEAK：REROLL 不重生成 mutation/reward/virtue、组特异效果（group9 金币/group5 商店/VIRTUE）未实现、生成器仍占位（M 阶段）。

## 四之一百零六、第一百八十五切片（阶段2）：rlv2 gameSettle 接网

- 性质：端点接线切片（`POST /rlv2/gameSettle` 由 planned→implemented），契约 327 endpoints / 348 codes / **322 covered** / 348 mappings（该路由不在客户端 `ServiceCode.cs`，不计 covered，与 createGame/giveUpGame 同）。
- 实现：`rlv2_settle.rs:82` `game_settle` 消费 pending 头部 `GAME_SETTLE`（无 pending 400）；`rlv2.rs:537` `give_up_game` 对局中放弃写 `current.record={brief}` + `GAME_SETTLE{success:0,result,detailStr,popReport:false}`；`:1768` `battle_finish` 失败/终战写结算事件（success 0/1、popReport=success==1、detailStr 由 `build_detail_str` 生成），胜利非终战仍走 `BATTLE_REWARD`；`persist.rs` `OP_RLV2_GAME_SETTLE=230`；shard 变体/dispatch/worker/重放/`take_delta_part_with_forced`；net handler。
- 判定：rlv2 17 条 3 OK / 14 WEAK（gameSettle 记 WEAK），无 DEV/BUG/MISSING；细节 17 与 R31。
- 验证：`tmp/s186/probe.mjs` **108 断言 / 0 FAIL**（无局 400、giveUp 写 GAME_SETTLE、端点全响应形状与 forced delta（current 八节 null、outer 五节重发）、无 pending 400、battleFinish 失败/终战两阶段 crafted seed、真实档零差异、kill -9 重放 save/current 逐字节一致 4 处）；隔离 worktree all-targets/release 0 warning；Lead 独立复跑 108/0，回归 s182 94/0。
- 遗留 WEAK：CHALLENGE 的 `game.challenge` 只有 res706 单份、`detailStr` 未采集字段为结构性空值、`outer` 三点数恒同源、`record.items` 回退口径。

## 四之一百零七、第一百八十七切片：rlv2 BATTLE_SHOP 价格/折扣/回收口径

- 性质：规则口径修正切片（不新增端点、契约不变 327/348/322/348）。
- 实现：`rlv2.rs` `build_shop_content`——`priceCount=ceil(origCost×ratio)`（原 floor 半价，r3 半价店 boss 藏品 1 成本被算成 0）；半价店集合按主题（r3 `default_shop`/`zone_6_shop`、r4 `zone_6_shop`、r2 不按店半价而是每件 `rd∈{0.4,1,1.5}`）；`_retainDiscount` 与实付分离（r2 写 rd、r3/r4 恒 1 由 `displayPriceChg` 表达）；r4 新增 `recycleGoods`（f_1..N、fragment 池、`priceCount=origCost∈{1,2}`、count=1）与 `bank.withdrawLimit=20`；r1/r5/r6 无抓包沿用旧口径标 WEAK。
- 判定：rlv2 行数不变（无新路由）；细节见 [rlv2.md](../audit/rlv2.md) 附十与 R20。
- 验证：122 份商店快照离线复算 r2 141 条 3 违例（均为 0 元特殊快照）/r3 371 条 0 违例/r4 417 条 0 违例；`tmp/s188/probe.mjs` **224 断言 / 0 FAIL**（真实档 syncData 两次逐字节一致、r2/r3/r4 各店 goods 逐件核对、r3 半价店 boss 藏品 1→1 证明 ceil、r4 recycle/withdrawLimit 全核对）；Lead 在 settle+shop 合并树复跑 224/0、回归 s182 94/0。
- 遗留 WEAK：r4 goods 仍 5 件（抓包 9/10 且含 FRAGMENT）、recycle 售价 1/2 无包内来源、r2 rd 触发规则未知、r1/r5/r6 无抓包、baseCost 例外未做。

## 五、未覆盖路由

**未覆盖（按实现路径去重）：0 条 —— implemented 327 条全部已审。**

`/rlv2` 16 条：开局链 4 条由第一百七十四切片补审、`finishEvent` 由第一百七十五切片实现并审计、`confirmPredict` 由第一百七十六切片实现并审计、`moveAndBattleStart`/`battleFinish` 由第一百七十七切片实现并审计、`chooseBattleReward`/`finishBattleReward` 由第一百七十八切片实现并审计、`moveTo` 由第一百八十一、`selectChoice` 由第一百八十二、招募链 3 条（`activeRecruitTicket`/`recruitChar`/`closeRecruitTicket`）由第一百八十四切片实现并审计、`diceChoice` 由第一百八十六切片实现并审计、`gameSettle` 由第一百八十五切片阶段2 实现并审计（合计 3 OK / 14 WEAK，[rlv2.md](../audit/rlv2.md)）；`/char/changeMarkStar` 与 `/retro/{unlockRetroBlock,getRetroTrailReward,getRetroPassReward}` 由同切片续补审（2 OK / 2 WEAK，[gapaudit.md](../audit/gapaudit.md)），其中回溯轨迹奖励的 M1（UNI_COLLECTION / PLAYER_AVATAR 奖励落点错误）已修并验证。
`reslock` 4 条由第一百三十三切片补审（2 OK / 2 WEAK，[misc.md](../audit/misc.md)）；`admin` 2、`templateTrap` 1、`performanceStory` 1、`survey` 1 与 [battle.md](../audit/battle.md) 第八节「其它」逐行判定重复，[misc.md](../audit/misc.md) 复核维持原判，不重复计数。
`storyreview` 5 条由切片128 覆盖（2 OK / 3 WEAK）；`charBuild` 24 条由切片129 覆盖（14 OK / 5 WEAK / 5 BUG，修后按 19 OK / 5 WEAK 计）；`mission` 6 与 `medal` 2 由第一百零八切片覆盖。

`finishEvent` 已在第一百七十五切片实现（planned→implemented），纳入 [rlv2.md](../audit/rlv2.md) 审计（WEAK，缺 `record`/`module`/`innerMission` 节）。

剩余动作：**retro 初始化 seeding 缺失**（fresh 账号无 `user.retro`，unlock 恒 result=1、trail/pass 恒空；内容包已给 `InitRetroCoin=2`/`RetroCoinPerWeek=3`）建议另立切片；reslock consumable 的 ts 语义待官服样本；契约元数据缺口已在第一百七十四切片修复（`contracts/type-overrides.json` 34 条 overrides + 重生成）。
## 四之一百零八、第二百切片：基建招募位联动计算

- 审计面：building WEAK 备注中的「招募位（不含初始位）」条件此前没有稳定输入，涉及宿舍恢复、办公室联络速度、会客室线索速度与资源点产出。本次不改端点判定，仍为 **OK 54 / WEAK 11 / DEV 0 / BUG 0 / MISSING 2**。
- 口径：额外招募位数 = 办公室 HIRE 房间等级（L1=1、L2=2、L3=3；异常多办公室取最高）。宿舍 `dorm_hireToRecAll` 为固定恢复 + 每个额外位恢复后按同族取最高；办公室 `hire_spd_cost&extra` 为每份额外位百分比 × 数量，`hire_spd&clue` 只把基础联络速度计入房间 `buff.speed`；会客室同时计入本房间 `meet_spd&clue` 与办公室 `hire_spd&clue` 的全局线索速度。
- 实现：`resource_points.rs` 提供共享 `extra_recruit_slots`；`mood.rs` 新增 `DormConditionKind::RecruitSlots`；`room_speed.rs` 解析招募位 SKU；`clue.rs` 汇总办公室全局线索加成。
- 验证：临时 Rust example 探针通过——真实档 `changed=0/considered=312`、会客室速度 220 不变；乌有 L3 办公室 `buff.speed=0.40` 且会客室加成 +0.15；林固定 +20% 与 3 个额外位 ×10% → `0.55`；斥罪 E2 相对无技能档宿舍 `changeScale` +30；骋风办公室 L1→L3 线索技能加成 +0.10。探针跑完已删除。

## 四之一百零九、第二百零一切片：中枢全局生产系数回灌

- 审计面：`/building/assignChar` 等换班路径已有 `CONTROL.buff.{manufacture,trading,meeting,training}` 线格式投影，但房间 speed、线索倍率与训练叶子没有消费这些值。端点判定不变，仍为 **OK 54 / WEAK 11 / DEV 0 / BUG 0 / MISSING 2**。
- 口径：中枢制造/贸易/训练系数与房间 `buff.speed` 同单位直接相加；`meeting.speedUp` 加入会客室倍率；`trainee.speed = 1 + 房间 buff.speed`。
- 实现：`room_speed::write_from_active` 接收 `ControlProjection`；`mood` 先计算并写 CONTROL，再投影房间；`clue` 读取会客中枢加成；`specialization` 新增训练速度刷新并移除开始训练时的 `1.0` 硬编码。
- 验证：真实档 changed=0；凯尔希/阿米娅/老鲤/阿斯卡纶分别使制造 +0.02、贸易 +0.07、会客 +0.25、训练 +0.05，目标房间及训练叶子逐值符合；招募位回归通过。临时探针跑完已删除。

## 四之一百一十、第二百零二切片：中枢资源点生产系数与配方定向加成

- 审计面：`control_mp_bd&trade`、`control_prod_bd_spd`、`control_prod_tra_spd`、`control_hire_spd&bd`、`control_meeting_spd&bd` 的中枢生产效果；端点判定不变，仍为 **OK 54 / WEAK 11 / DEV 0 / BUG 0 / MISSING 2**。
- 修复：资源点步进按全基建实时池求值；贵金属专用制造加成只进入 `M_GOLD` 房间；外势/实地按池值二选一；办公室与会客中枢系数分别回灌 HIRE 房间速度与会客倍率。
- 验证：若叶睦 20 热情值 → 贸易 +0.02；丰川祥子叠加后贵金属制造 +0.01，而作战记录房间不变；望 → 贸易 +0.07；八幡海铃 → 人力 +0.10；祐天寺若麦 → 会客 +0.05；真实档基线零写入。临时探针已删除。

## 四之一百一十一、第二百零三切片：换班前旧速度结算与导入训练兜底

- 审计面：`assignChar`、`batchChangeWorkChar`、`batchRestChar`、`useOnePresetQueue`、`cleanRoomSlot` 都会改变房间 speed，但原实现没有先把旧速度区间推进到请求时刻，存在制造/贸易/训练历史被新速度追溯重算的 P1 错误；端点判定不变。
- 实现：新增 `accrue::accrue_building_outputs_to`，统一用旧 speed 推进三条生产链并写 `lastUpdateTime`；所有换班入口与 WAL 重放接入 `now/record.ts`；同值派驻保持 no-op；训练扩展上限缺失时以 `completeUpgradeTime` 兜底。
- 验证：制造 0.78→0.31 换班前后旧区间 `processPoint` 一致，贸易/训练同样一致且时间戳推进到请求时刻；同值派驻无副作用；无 `trainingMaxPoint` 的导入训练到点转 state=2。临时探针已删除。

## 四之一百一十二、第二百零四切片：贸易有效订单上限

- 审计面：`/building/changeSaleSolution` 写入的 `stockLimit` 在 `accrue_trading` 中被 `min(order_limit(level))` 钳回，官服导入档或订单上限技能产生的有效上限会在下次 tick 丢失。
- 修法：快慢路径都直接消费 `stockLimit`，缺失时才回退站级基础上限；最低为 1。
- 验证：L3 贸易站有效上限 12、库存 10，推进 20,000 秒后库存达到 12；真实档三站上限 10 保持不变。临时探针已删除。

## 四之一百一十三、第二百零五切片：训练速度与 ETA

- 审计面：起训 `completeUpgradeTime=now+LvlUpTime` 与实际按 `elapsed × trainee.speed` 推进不一致；换班改变速度时 ETA 不更新。
- 修法：`maxPoint` 保留基础训练点数，`trainee.speed = 1 + room.buff.speed`，`completeUpgradeTime = now + ceil(maxPoint/speed)`；速度变化后按剩余点数重算。
- 验证：剩余 600 点、速度 1.65 → ETA 364 秒；速度升至 1.70 → ETA 353 秒，房间 speed、trainee speed 与 troop skill 完成时间一致。临时探针已删除。

## 四之一百一十四、第二百零六切片：制造排产上限数据化

- 审计面：制造 `MANUFACT_INPUT_CAPACITY=99` 为编译期常量；当前内容包数值相同，但换包后 `settleManufacture` 补货与 `changeManufactureSolution` 会使用陈旧上限。
- 修法：读 `building_data.ManufactInputCapacity`，缺表/非法回退 99；ShardWorker 启动缓存，实时与 WAL 重放共用，规则函数显式接收容量。
- 验证：当前包读出 99；显式容量 7、结算 10 份免费配方后 `remainSolutionCnt=7`。临时探针已删除。

## 四之一百一十五、第二百零七切片：房间条件型速度技能

- 审计面：`trade_ord_spd&share`、`trade_ord_spd_par`、`manu_formula_spd&bd`、`manu_prod_spd&bd` 的条件计数与同房具名干员逻辑；端点判定不变。
- 修法：房间投影构造工作成员/全基建成员上下文；同站其他工作人数、同站派系、指定干员同站、全基建派系计数（可封顶）分别求值，并优先于通用百分比求和。
- 验证：真实档 changed=0；火哨 `0.33`、摩根 `0.21`、怒潮凛冬 `0.43`、结城理 `0.28`。临时探针已删除。

## 四之一百一十六、第二百零八切片：贸易全基建房间/等级/配方条件

- 审计面：`trade_ord_spd&tag`、`trade_ord_spd&meet`、`trade_ord_spd&formula` 的计数来源此前未接入，导致整间贸易速度跳过。
- 修法：全基建槽位按派系计算进驻设施数并封顶；会客室等级和驱动每级加成；制造站 `BuffType` 去重种类数驱动配方加成。
- 验证：真实档 changed=0；伺夜 `0.41`、石英 `0.33`、真言+煌两间精英设施 `0.30`。临时探针已删除。

## 四之一百一十七、第二百零九切片：贸易订单上限技能投影

- 审计面：上一轮只修复了 `stockLimit` 被钳回的问题，但没有主动计算订单上限技能；换班后有效上限不会更新。
- 修法：`apply_trade_limit_projection` 以站级基础上限加技能增量，写 `buff.limit` 与 `stockLimit`；同族取最高后求和，条件具名/等局限定/资源与派系家族按当前排班求值。
- 验证：真实档 changed=0；桃金娘 15、佩佩 13、四月 14、拉普兰德+德克萨斯 14、焰狐龙梓兰 13 且速度 0.21。临时探针已删除。

## 四之一百一十八、2026-11-16：rlv2 confirmZoneReward 与 deleted 投影

- 审计面：`/rlv2/confirmZoneReward` 是物品已入包后的展示通知消费接口；官方响应只写
  `current.player`，并用 `deleted...zoneReward=["RELIC"]` 清客户端展示键。
- 实现：状态层新增 `remove_value_with_delta` 与通用 `deleted` 编码；规则消费指定
  `itemType` 并把 state 回 `WAIT_MOVE`；shard WAL `op=260`、net handler、契约请求类型
  全部接通。
- 判定：WEAK。重复确认、多 key 连续确认与自然 zoneReward producer 仍缺官方样本/数据。
- 验证：state 1/1、rules 3/3、contract 2/2；目标 crate `--tests` 全绿，契约 339/332，
  type-map 348 paths / 49 overrides。

## 四之一百一十九、2026-11-16：rlv2 rerollNode（rogue_4）

- 审计面：`/rlv2/rerollNode` 无官方请求/响应抓包，但官方 syncData 与内容包共同确认
  `refresh={usedCount,count,cost}`、`rollNodeData` 候选组和构想成本。
- 实现：只对 rogue_4 `WAIT_MOVE` 且 pending 为空的当前 zone 节点开放；校验刷新次数/
  成本后换型、`usedCount+1`、扣未使用构想、按 Stages 前缀重选战斗关卡；失败零副作用。
- 判定：WEAK。权重 buff、通宝强制类型、其它主题及精确 delta 仍未取证。
- 验证：rules 3/3、contract 2/2；目标 crate `--tests` 全绿，契约 340/333，
  type-map 348 paths / 50 overrides。

## 六、审计纪律与已知局限

- 只读：审计不改代码/契约/数据；内容包探针跑完即删（见各文件末尾）。
- 官服 wire 细节以客户端 2.7.71 反编译类 + 内容包实测为准；**未在真机跑过的判定已标「未验证」**。
- 参考实现自身带历史 bug 修复注释，审计中多处发现「参考实现写错、我们照抄」——后续实现一律以内容包/公告为准。
