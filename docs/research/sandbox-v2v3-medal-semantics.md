# 生息演算 Sbv2 / Sbv3 勋章语义调研

> 对应共享任务：task-71（只读调研，唯一交付本文件；未改代码、未改契约、未 git）。
> 范围：medal_table.json 中模板前缀为 `Sbv2*`、`Sbv3*`、`ActivitySandbox*` 的 26 枚勋章。
> 口径：内容包 > 官方真实存档 / 客户端反编译 > 参考实现（参考实现仅作线索）。
> 版本时点：2026-11，内容包 `data/excel`（main_text 与 sandbox_perm_table 同批）。

## 0. 结论速览

26 枚 = Sbv2「沙洲遗闻」12 枚（含进阶 1）+ Sbv3「重启锚点」11 枚（含进阶 1）+ 沙中之火 3 枚。

| 可判定性 | 枚数 | 说明 |
| --- | --- | --- |
| 静态存档可判（强） | 14 | 读现成存档字段即可，公式三方一致 |
| 静态可判但需口径修正/桥接（中） | 5 | V3 QuestFinish / PassDungeon / BattleTaskCount / ElectricScore + V2 CatchAnimal |
| 只能事件计数（弱） | 4 | Sbv2BattleFinishWithChar、Sbv2PassRiftCount、Sbv3DungeonKillEnemyType ×2 |
| 无存档数据源（不做） | 3 | 沙中之火 ActivitySandbox 3 枚 |

TOP 结论（按重要性）：

1. **Sbv2SurviveDays 现实现读错字段**：本仓读 `main.game.day`，应读 `challenge.best.day` 与当前险途局 `main.game.day` 的较大值（真实伪档 best.day=99999，当前码只会算出 1）。
2. **Sbv2PassRiftLevel 必须按陌域根域过滤**：`difficulty_3` 的 `riftId` 是 `random_dungeon_1`（百变陌域）；`hunt_difficulty_3` 属于 `hunt_dungeon_1`（狩猎陌域），不能参与。现实现「任一键值 >= 等级」会误放行。
3. **Sbv2CatchAnimal 现实现只读 `build.animal` 会漏真实档**：真实官服档把已捕获动物放在 `main.stage.node[*].animal[].enemy[]`（兽栏），`build.animal` 全 0；应两者合计（仍只是下界，精确值需事件）。
4. **Sbv2FinishQuest 应精确匹配** `quest.complete` 元素（真实档恰含 `mainline3c`）；现实现的前缀匹配（`id.starts_with(cond) && id[len]=='_'`）过宽。
5. **Sbv3QuestFinish 现实现匹配错**：V3 `quest.complete` 存的是 **questLine id**（客户端默认档为 `mainline1..4`），不是任务 id `mainline4_7`；需先经 `questData[mainline4_7].questLine=mainline4` 映射再判。
6. **无累计存档源的 4 枚只能事件计数**：`Sbv2BattleFinishWithChar`（携带红隼战斗 10 次）、`Sbv2PassRiftCount`（完成 3 次陌域）、`Sbv3DungeonKillEnemyType`（难度≥0/3 的待开发区累计击败 3 领袖）。V3 的 `enemyDeathCountByLevel/Tag` 只在 `current.save`（单局）内，且难度与敌人等级是两个维度，无法静态还原。
7. **官服把成就进度持久化在 `collect.pending.achievement`**（真实官服档实测），可作为部分同源指标的桥接证据（阈值与勋章不同，只能折算/上下界，不能直接当勋章进度）。

## 1. 方法与证据分级

等级定义：

- **强**：官方客户端反编译字段（语义明确）+ 真实官服抓包存档实测 + 内容包三方互证。
- **中**：客户端字段 + 内容表语义成立，但没有真实该主题进度存档对拍（**全部 V3 结论均止步于此**）。
- **弱**：只有内容表 / 参考实现推断，或字段语义不可复现。

证据源清单：

| 编号 | 证据 | 路径 |
| --- | --- | --- |
| E1 | 官方客户端反编译（V2/V3 存档类） | `D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/Torappu/PlayerSandboxV2.cs`、`PlayerSandboxV3*.cs` |
| E2 | 官方客户端反编译（UI 语义） | `.../Torappu.UI.SandboxPerm.SandboxV2/*.cs`、`.../Torappu.UI.SandboxPerm.SandboxV3/*.cs` |
| E3 | 真实官服抓包（16 份，含 V2 真实进度） | `D:/develop/DoctorateTs/reference/tmp/account/syncData/*.json`（如 `1002.json`、`0120.json`） |
| E4 | 拉满伪档（结构参考，数值不可信） | `D:/develop/ref/LocalArknights/user.json` |
| E5 | 客户端默认档（唯一 V3 存档样本，非真实进度） | `D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/defaultSyncData_1.json` |
| E6 | 内容表（主题/任务/难度/建筑/成就） | `D:/develop/DoctorateTs/data/excel/sandbox_perm_table.json` |
| E7 | 勋章表 | `D:/develop/DoctorateTs/data/excel/medal_table.json`（medalList，1679 条） |
| E8 | 参考实现（Python 私服，只作线索） | `D:/develop/ref/OpenBachelorS/src/openbachelors/bp/bp_sandboxPerm.py` |
| E9 | 参考实现（TS 勋章 handler，不可作放行依据） | `D:/develop/DoctorateTs/app/game/modules/medal/handlers/sandbox.ts` |

## 2. 存档结构（判定所需的字段与行号）

### 2.1 Sbv2（沙洲遗闻，`sandboxPerm.template.SANDBOX_V2.<topic>`）

客户端类与关键行号（E1）：

- `PlayerSandboxV2.Status`：`state`、`ts`、`isRift`、`isGuide`、**`isChallenge`（:66）**、`mode`（:70）。
- `BaseInfo`：**`baseLv`（:84）**、`portableUnlock`、`outpostUnlock`、`trapLimit`、`upgradeProgress`、`repairDiscount`、**`bossKill`（:108，List<string>）**。
- `Dungeon.Game`：`mapId`、**`day`（:129）**、`maxDay`、`ap`、`maxAp`。
- `Main`：`map`、`game`、`stage`、`npc`、`enemy`、`event`、`report`。
- `Stage.NodeStage`：`id`、`state`；**`building`（:741，List<Building{key,pos,hpRatio,dir}>）**；**`animal`（:753，List<CatchAnimal{room,enemy:[{id,count}]}>）**。
- `Cook.book`（:1241，Dict<string,int>，已解锁调和配方）；`Build.book`（:1259）、`build.building`、`build.tactical`、`build.animal`（均为 Dict<string,int>）。
- `QuestGroup`：`pending`（List<Quest{id,state,progress}>）、**`complete`（:1371，List<string>）**。
- `RiftInfo`（:1613-1656）：`isUnlocked`、`randomRemain`、`reserveTimes`（**字段名 = `reserveTimes`，属性名 = `reservedRifts`，:1623-1624**）、**`difficultyLvMax`（JSON 名；属性 `completedDifficultyLevel`，:1628-1629，Dict<string,int>）**、`teamLv`、**`fixFinish`（:1637，List<string> 固定陌域已通关）**、`reservation`、`gameInfo`、`settleInfo`。
- `Challenge`（:2097-2135）：`unlock`（Dict<string,List<int>>）、`status`、`cur`、**`best`（:2111，History{startDay,startLoadTimes,ts,day}）**、`last`、`reward`、`hasSettleDayDoc`、`hasEnteredOnce`。
- `PlayerSandboxPerm` 汇总：`template.SANDBOX_V2`、`summary.SANDBOX_V2.<topic>{day,inChallenge}`（轻量镜像，非权威）。

真实官服档（E3，`1002.json` 的 `user.sandboxPerm.template.SANDBOX_V2.sandbox_1`）：

- `base.baseLv=6`、`base.bossKill` 7 项、`cook.book` 29 键、`tech.unlock` 54 项、`build.book` 87 键。
- `quest.complete` 49 项，**精确含 `mainline3c`**（同列表还有 `mainline3a/3b`、`rift_fixed_line` 等）。
- `status={ver:3,state:1,ts:...,isRift:false,isGuide:false,exploreMode:true,isChallenge:false,mode:2}`。
- `riftInfo.difficultyLvMax={"hunt_dungeon_1":1}`，`fixFinish` 5 个固定陌域，`challenge.best=null`。
- `main.stage.node["nB32E"]`（`id=sandbox_1_27`，HOME 驻扎地）：
  `building=[{key:"sandbox_1_building_1",pos:[22,11],hpRatio:10000,dir:0}, ...（23+ 条，含 `sandbox_1_building_31` pos [3,15]）]`；
  `animal=[{room:30008,enemy:[{id:"sandbox_1_animal_7",count:1}]}, {room:30011,enemy:[{id:"sandbox_1_animal_5",count:1}]}, ...]`（23~24 个节点 building 非空）。
- 同档 `build.building` 25 键、仅 8 键非零（`building_13:25` 等），**`building_31` 不在其中**；`build.animal` 6 键（`animal_5/25/33/24/7/23`）**值全 0**。
  ⇒ `node.building/node.animal` 是「已摆放/已入兽栏」；`build.building/build.animal` 是「库存数量」。真实档 building_31 已摆放消耗，故库存没有。
- 真实档成就进度（E3 同档 `collect`）：`pending.achievement` 形如 `{achieve_2_20:[6,7], achieve_3_16:[0,1], achieve_2_23:[3,10], achieve_3_9:[8,10], ...}`（`[当前,目标]`），`complete.achievement` 为已完成 id 列表。
  - `achieve_2_20`「驻扎地等级升级至7级」进度 `[6,7]` 与 `base.baseLv=6` 完全一致；
  - `achieve_3_16`「完成1次百变陌域探访」`[0,1]` 与 `riftInfo` 无 random 难度记录一致；
  - 注意 `achieve_2_23`「兽栏中放入10只猎获动物」进度 `[3,10]` 与 `node.animal` 场上的 9 只**不一致** ⇒ 成就计数另有口径，不能把 pending 进度直接当兽栏/捕捉数。
  ⇒ 官服有成就级计数器（如 `achieve_2_20` 与 baseLv 严格一致），但它只覆盖成就条件、阈值与勋章不同、达成后从 pending 移除，**不能当通用勋章进度源**。

拉满伪档（E4，结构参考）：`baseLv=8`、`bossKill` 17、`cook.book` 53、`tech.unlock` 54、`build.book` 96、`build.building` 43 键全 99999、`build.animal` 30 键全 99999、`riftInfo.difficultyLvMax={"hunt_dungeon_1":7,"random_dungeon_1":7}`、`challenge.best.day=99999`、`summary.SANDBOX_V2.sandbox_1={day:1,inChallenge:false}`；节点 building/animal 全空。

### 2.2 Sbv3（重启锚点，`sandboxPerm.template.SANDBOX_V3.<topic>`）

客户端类与关键行号（E1）：

- `PlayerSandboxV3`（`PlayerSandboxV3.cs`）：`current`（:12）、`game{modeId}`（:16）、`map{unlockZones→JSON zone, unlockNodes→JSON node}`（:20-24）、`npc`（:28）、`quest`（:32）、**`basement`（JSON 名 `base`，:36-37）**、`dungeon`（:41）、**`development`（JSON 名 `tech`，:48-49）**、`band`（:53）、`inventory`（:57）、`collect`（:61）。
- `PlayerSandboxV3Node`：`State` 枚举 `UNLOCK=0, PLAYED=1, PASSED=2`（:9-16），字段仅 `state`（:21）。
- `PlayerSandboxV3QuestGroup`：`pending`（JSON 名 `pending`，List<Quest{id,state,progress}>，:45-46）、`complete`（List<string>，:50）；`Quest.State` = `UNCOMPLETE=0, COMPLETED=1, CLOSED=2`（:14-21）。
- `PlayerSandboxV3Difficulty`：`State` = `LOCK=0, UNLOCK=1, PASSED=2`（:10-17）；`dungeon.difficulty: Dict<string, Difficulty>`（`PlayerSandboxV3Dungeon.cs:11`）。
- `PlayerSandboxV3Basement`（JSON `base`）：**`level`（:12）**、`cond`、`wonder`、`shop`、**`building`（:28，Dict<string, List<{pos,dir}>>，键 = 建筑 itemId）**、**`animal`（:32，List<{pos, enemy:Dict<string,int>}>）**、**`debris`（:36，List<List<int>>，每条 = 已清理地块坐标）**、`score`、`harvest`（JSON 名 `production`：`{unlock, rate, refreshTs, harvestTs}`，`PlayerSandboxV3Harvest.cs:7-23`）。
- `PlayerSandboxV3Development`（JSON `tech`）：`token`、**`unlock: string[]`（:14）**。
- `PlayerSandboxV3Inventory`：`coin`、`trap`、**`cookbook: List<string>`（:19）**。
- `PlayerSandboxV3Collect`：**`pending.achievement: Dict<string, List<int>>`（:14）**、`complete.achievement/quest/music`（:28-36）。
- `PlayerSandboxV3CurrentGame`：`nodeId`（:11）、`state`（:15）、`game: CurrentInfo`（:19）、`map`（:23）、`band`（:27）、`troop`（:31）、`dailyReport`（:39）、`bag`（:43）、`event`（:48）、`effect`（:52）、**`save: CurrentSave`（:56）**。
- `CurrentInfo`（`PlayerSandboxV3CurrentInfo.cs`）：`idx`（:10）、`openTs`（:14）、**`difficultyId`（:18）**、`npcInstId`（:22）、`day`（:26）、`weather`（:30）、`windDir`（:34）、`power`（:38）、`pros`（:42）、`aesth`（:46）。**注意 `game.power` 是单局能量，不是基地能源产能。**
- `PlayerSandboxV3CurrentSave`：`roomSave`（:23）、`animalSaves`（:43）、**`powerValue`（:47）**、`day`（:55）、`milestoneSave`（:59）、**`taskSave`（:63）**、`relicSaves`（:71）、`prosperity`（:83）、`aesthetics`（:87）、**`enemyDeathCountByLevel: Dict<int,int>`（:91）**、**`enemyDeathCountByTag: Dict<string,int>`（:95）**。
- `SandboxV3TaskSave`（`SandboxV3TaskSave.cs`）：`current`（:13）、`options`（:17）、**`finished: List<string>`（:21，仅当前局）**、`refreshTimes`（:25）。
- `PlayerSandboxV3Summary`：`baseLv`（:10）、`inCurrent`（:14）。

V3 存档唯一样本（E5，`defaultSyncData_1.json` 内 `sandboxPerm.template.SANDBOX_V3.sandbox_2`，约 83928-84848 行）：

- 顶层键：`current, game, map, quest, npc, base, dungeon, band, inventory, tech, collect`（`current=null`、`game={modeId:"sandbox_2_mode_normal"}`）。
- `base={level:12, cond:[], wonder:[wonder_1..4], building:{}, animal:[], debris:43 条, production:{...}, score:0}`。
- `quest={pending:[], complete:["mainline1","mainline2","mainline3","mainline4","sideline_xb2smy","sideline_xb2tex","sideline_xb2amy","basenpcline"]}`。
- `tech.unlock` 57 项；`inventory.cookbook` 21 项。
- `map.node` 30 项：`sandbox_2_node_home.state=0`，其余（`sandbox_2_node_01..29`）全 `state=2`（PASSED）。
- `dungeon.difficulty`：`difficulty_0..difficulty_5` 全 `{state:2,cond:[]}`。
- `collect.complete.achievement` 59 项，`collect.pending.achievement={}`。
- `summary.SANDBOX_V3.sandbox_2={baseLv:12,inCurrent:false}`。

内容表语义（E6，`sandbox_perm_table.json` 的 `detail.sandboxV3TemplateData.sandbox_2`）：

- `nodeTypeData`：`HOME{trapType:1, 罗德岛新基地}`、`STORY{2, 主线关卡}`、`EXPLORE{3, 待开发区}`；`mainMapData.nodes` 30 个 = HOME 1 + STORY 25 + EXPLORE 4（`sandbox_2_node_20..23`，关卡 `sandbox_2_20..23`，zone `z_2_5`）。
- `exploreStageData` 4 条：`{stageId, subStagePoolId, stageDifficultyMax, displayEnemyIdList}`；`exploreStageDifficultyData` 6 条 `difficulty_0..5`：`{difficultyId, difficultyLevel(0..5), unlockCondDescList, difficultyDesc, difficultyFactor, runeIdList}`；`gameConst.defaultDifficultyId=difficulty_0`、`hardDifficultyLevel=3`。
- 建筑映射：`baseTrapItemListMap` 把 `trapCfgId` 映射到 `[itemId]`（如 `trap_588_xb2ord → [sandbox_2_building_base_path_1]`）；`baseTrapData` 以 `trapCfgId_phase` 为键，含 `{itemId,trapType,buildType,buildScore,upgradeItemId,...}`。
  客户端枚举 `SandboxV3BaseTrapType` = `NONE=0, PATH=1, AGRICULTURE=2, SETTLEMENT=3, PDLINE=4, DECORATION=5, OTHER=6`（E1）；`baseTrapTypeData` 与之一致（`DECORATION.trapType=5 装饰`）。样本：`sandbox_2_building_base_decoration_1..5` 的 `trapType=5`。
- 成就数据 59 条与勋章同源（例：`achieve_2_3` 能源产能达到 4000、`achieve_2_5` 累计部署 30 建筑、`achieve_2_6` 累计清理 20 地块、`achieve_2_12` 累计获得 15 食谱、`achieve_3_26` 累计完成 50 个关卡内任务、`achieve_3_8/3_9` 累计击败 3 精英 / 1 领袖、`achieve_3_5/3_6/3_7` 完成一次 0/3/5 级难度待开发区建设）。

- 领取/结算链路（E8 参考实现，作为「哪些字段由哪条写路径产生」的旁证）：`sandboxPerm_sandboxV3_homeSave:926-1007` 写 `base.building[itemId]`、`base.animal=request.catchedAnimals`；`sandboxPerm_sandboxV3_battleFinish:1398-1474` 把客户端 `saveData` 整包写入 `current.save`，并把 `save.powerValue → current.game.power`；`sandboxPerm_sandboxV3_createGame:1088-1260` 建 `current` 并把 `summary.SANDBOX_V3[topic].inCurrent=true`。
- 客户端死亡统计（E2）：`SandboxV3BattleSaveManager.cs:4389-4451 RecordOppositeEnemyDeath` —— `enemyDeathCountByLevel[data.levelType]++`、`enemyDeathCountByTag[enemy.enemyTags]+=...`；`4151-4166 GetKilledEnemyCountByLevel`。`EnemyLevelType` = `NORMAL=0, ELITE=1, BOSS=2`（`Torappu/EnemyLevelType.cs`）。这两个计数都在 `current.save` 内，只覆盖当前局。
- 能源：`SandboxV3BuildHudViewModel.cs:219-220 maxElectric = gameConst.electricPowerMax`（上限常量，不是存档值）；`SandboxV3BuildHudViewModel.cs:3335-3345` 与 `BattleSaveManager` 只处理单局 `powerValue`。**存档里没有「基地能源产能」字段。**

## 3. 逐模板证据表

### 3.1 Sbv2（沙洲遗闻，12 枚）

| 勋章 | 模板 / 参数 | 权威数据源（E1/E3/E6） | 判定公式 | 置信度 | 本仓现状（`crates/dtnext-rules/src/progression/medal_progress.rs`） |
| --- | --- | --- | --- | --- | --- |
| medal_sandbox_1_02 | `Sbv2UpgradeBase` `[sandbox_1,2]` | `PlayerSandboxV2.cs:84 base.baseLv`；真档 baseLv=6 | `base.baseLv >= 2` | 强 | 已实现 :1690-1704，正确 |
| medal_sandbox_1_03 | `Sbv2FinishQuest` `[sandbox_1,mainline3c]` | `quest.complete`（:1371）；真档精确含 `mainline3c` | `quest.complete` 中存在 **等于** `mainline3c` 的元素 | 强 | 已实现 :1705-1724，但允许 `cond_*` 前缀 → 应收紧为精确 |
| medal_sandbox_1_04 | `Sbv2BattleFinishWithChar` `[sandbox_1,char_4023_rfalcn,10]` | 无静态字段：`troop.squad` 每局覆盖；全仓无按干员累计战斗计数 | 事件：沙洲遗闻战斗结束时编队含 `char_4023_rfalcn`，计 10 次 | 弱（无静态源） | 未实现 |
| medal_sandbox_1_05 | `Sbv2UnlockCook` `[sandbox_1,20]` | `PlayerSandboxV2.cs:1241 cook.book` 键数；真档 29 | `len(cook.book) >= 20` | 强 | 已实现 :1725-1740，正确 |
| medal_sandbox_1_06 | `Sbv2PlaceBuilding` `[sandbox_1,sandbox_1_building_31]` | `main.stage.node[*].building[].key`（:741）；真档 node 含 key=sandbox_1_building_31 | 任一节点 building[].key == 参数建筑 id | 强 | 已实现 :1741-1766，正确（空参退化「任一建筑」可保留） |
| medal_sandbox_1_07 | `Sbv2PassRiftLevel` `[sandbox_1,difficulty_3]` | `riftInfo.difficultyLvMax`（:1628-1629）；内容表 `riftDifficultyData.difficulty_3={riftId:"random_dungeon_1",difficultyLevel:3}`；客户端 `SandboxV2RiftDifficultySelectViewModel.cs:50-58 completedDifficultyLevel` | 先由 `riftDifficultyData[difficulty_3]` 取 `riftId=random_dungeon_1` 与 `difficultyLevel=3`；`difficultyLvMax[riftId] >= difficultyLevel` | 强 | 已实现 :1767-1791，但「任一键值 >= 等级」→ 需限定 random_dungeon_* |
| medal_sandbox_1_08 | `Sbv2PassRiftCount` `[sandbox_1,3]` | 无静态源：`RiftInfo` 只有 teamLv/fixFinish/reserveTimes/difficultyLvMax/reservation/gameInfo/settleInfo；`archive.save` 只是 2 个存档槽；成就有「5 次固有/1 次百变」计数（`collect.pending.achievement`）但无「3 次」计数器 | 事件：陌域结算时 +1（random + fixed 合计），累计 3；也可用成就进度做下界桥接 | 弱 | 未实现 |
| medal_sandbox_1_09 | `Sbv2CatchAnimal` `[sandbox_1,1,"sandbox_1_animal_17;sandbox_1_animal_7"]` | `node.animal[].enemy[].id/count`（:753）是入兽栏的猎获动物（真档含 animal_7 count1）；`build.animal` 是动物库存（真档全 0）；成就 `achieve_2_4/2_23` 描述「兽栏中放入 N 只猎获动物」印证 | 静态下界 = Σ(`node.animal[].enemy[].count` where id∈参数清单) + Σ(`build.animal[id]`)；>=1 即达成；精确累计需在获得动物道具时事件计数 | 中（下界强，累计不可还原） | 已实现 :1792-1822，只读 build.animal → 漏真档，应加 node.animal |
| medal_sandbox_1_10 | `Sbv2UnlockTech` `[sandbox_1,54]` | `tech.unlock` 数组长度；真档 54 | `len(tech.unlock) >= 54` | 强 | 已实现 :1823-1838，正确 |
| medal_sandbox_1_11 | `Sbv2SurviveDays` `[sandbox_1,challenge,6]` | `challenge.best.day`（:2111）为历史最佳险途天数；当前险途局用 `main.game.day`（:129）；客户端 `SandboxV2ChallengeSettleViewModel.cs:45-82`（challengeDay=main.game.day；hasNewRecord=challengeDay>best.day）与 `SandboxV2ChallengeRewardDialog.cs`（按 best day 发奖） | `max(challenge.best?.day ?? 0, status.isChallenge ? main.game.day : 0) >= 6`；`summary.day/inChallenge` 只是镜像 | 强 | 已实现 :1839-1876，但只读 main.game.day 且跨全部主题 → 需重写 |
| medal_sandbox_1_12 | `Sbv2KillBoss` `[sandbox_1,3]` | `base.bossKill` 长度（:108）；真档 7 | `len(base.bossKill) >= 3`（陌域区块不计入，由写路径保证） | 强 | 已实现 :1877-1897，正确 |
| medal_sandbox_1_125 | `Sbv2KillBoss` `[sandbox_1,6]` | 同上 | `len(base.bossKill) >= 6` | 强 | 同上，正确 |

### 3.2 Sbv3（重启锚点，11 枚）

| 勋章 | 模板 / 参数 | 权威数据源 | 判定公式 | 置信度 | 本仓现状 |
| --- | --- | --- | --- | --- | --- |
| medal_sandbox_2_03 | `Sbv3BaseUpgrade` `[sandbox_2,5]` | `PlayerSandboxV3Basement.cs:12 base.level`；default 档 12 | `base.level >= 5`（缺失时可回退 `summary.SANDBOX_V3[topic].baseLv`） | 强 | 已实现 :1898-1919，正确 |
| medal_sandbox_2_04 | `Sbv3QuestFinish` `[sandbox_2,mainline4_7]` | `quest.complete`（`PlayerSandboxV3QuestGroup.cs:50`）存 **questLine id**（default 档为 mainline1..4）；`sandbox_perm_table` 中 `questData[mainline4_7].questLine=mainline4`（sortId 29，主线最后一节） | 取 `questData[param].questLine` → 若 `quest.complete` 含该 line id 即达成；否则 `quest.pending` 中 id==param 且 state>=1（COMPLETED）也算 | 中（无真实 V3 档对拍） | 已实现 :1920-1935，直接找 `mainline4_7` → 与 default 档语义不符，应改 |
| medal_sandbox_2_05 | `Sbv3BattleTaskCount` `[sandbox_2,20]` | 无终身静态字段：`SandboxV3TaskSave.finished`（:21）仅当前局；官服成就 `achieve_3_26`「累计完成50个关卡内任务」进度可桥接（`collect.pending.achievement["achieve_3_26"]=[cur,50]` 或 complete） | 桥接：achievement 完成→50≥20；pending→cur；否则事件（任务领奖时 +1） | 弱-中 | 未实现 |
| medal_sandbox_2_06 | `Sbv3GainCookbook` `[sandbox_2,10]` | `PlayerSandboxV3Inventory.cs:19 inventory.cookbook`；default 档 21 | `len(cookbook) >= 10` | 强 | 已实现 :1936-1951，正确 |
| medal_sandbox_2_07 | `Sbv3ElectricScore` `[sandbox_2,3000]` | 存档无「能源产能」字段（`game.power` 是单局能量；`maxElectric` 是常量上限）；官服成就 `achieve_2_3`「能源产能达到4000」同源，可桥接 | 桥接：`collect.complete` 含 `achieve_2_3` → ≥4000；否则 pending `[cur,4000]` → cur；>=3000 达成。否则事件（homeBuildSave/结算时按电力系统计算并记最大值；`electricTransferData` 聚合公式未证实） | 中（桥接）/ 弱（自算） | 未实现 |
| medal_sandbox_2_08 | `Sbv3ClearDebris` `[sandbox_2,43]` | `PlayerSandboxV3Basement.cs:36 base.debris` 长度；default 档 43 | `len(base.debris) >= 43` | 强 | 已实现 :1952-1967，正确 |
| medal_sandbox_2_09 | `Sbv3PassDungeon` `[sandbox_2,3,0]` | `dungeon.difficulty`（`PlayerSandboxV3Dungeon.cs:11` + `PlayerSandboxV3Difficulty.cs:10-17 PASSED=2`）；content 6 档 difficulty_0..5；EXPLORE 关卡仅 4 个 | `count(state==PASSED && difficultyLevel >= 参数难度下限) >= 3`；难度逐级解锁保证 PASSED 数≈完成次数（中） | 中 | 已实现 :1968-1999，语义与上述一致，保留 |
| medal_sandbox_2_10 | `Sbv3DeployBuilding` `[sandbox_2,DECORATION,3]` | `base.building` 键 = itemId（:28）；`baseTrapItemListMap`(trapCfgId→[itemId]) + `baseTrapData[].trapType`；`SandboxV3BaseTrapType.DECORATION=5` | `count(distinct itemId in base.building where trapType(itemId)==5) >= 3` | 强（内容表映射）/中（无真实档对拍） | 未实现 |
| medal_sandbox_2_11 | `Sbv3TechUnlock` `[sandbox_2,30]` | `tech.unlock` 数组（`PlayerSandboxV3Development.cs:14`）；default 档 57 | `len(tech.unlock) >= 30` | 强 | 已实现 :2000-2015，正确 |
| medal_sandbox_2_12 | `Sbv3DungeonKillEnemyType` `[sandbox_2,0,BOSS,3]` | 无累计源：`current.save.enemyDeathCountByLevel[2]`（:91）只当前局；难度在 `current.game.difficultyId`（:18）且与敌人等级维度不同；成就 `achieve_3_9` 只 1 个领袖且无难度过滤 | 事件：待开发区战斗结算时，按 `enemyDeathCountByLevel[BOSS=2]` 差额累计，且该局 `difficultyId` 的 `difficultyLevel >= 参数难度`；累计 3 | 弱 | 未实现 |
| medal_sandbox_2_125 | `Sbv3DungeonKillEnemyType` `[sandbox_2,3,BOSS,3]` | 同上 | 同上，难度下限 3 | 弱 | 未实现 |

### 3.3 沙中之火（3 枚）

| 勋章 | 模板 / 参数 | 数据源核查 | 结论 |
| --- | --- | --- | --- |
| medal_activity_1sandbox_02 | `ActivitySandboxCreateItem` `[act1sandbox,60,FOOD]` | 客户端无 `PlayerActivitySandbox/SandboxAct/act1sandbox` 类（全仓 grep 0）；16 份真实官服抓包 `activity.SANDBOX` 全为 `{}`；`LocalArknights/user.json` 无 `activity.SANDBOX` 键；`activity_table.basicInfo.act1sandbox` 只有活动窗口/勋章列表配置 | 无存档数据源，建议不做 |
| medal_activity_1sandbox_03 | `ActivitySandboxCreateItem` `[act1sandbox,100,BUILDING]` | 同上 | 不做 |
| medal_activity_1sandbox_04 | `ActivitySandboxAchieveEnding` `[act1sandbox,1,VICTORY]` | 同上 | 不做 |

## 4. Lead 八问逐条回答

### 4.1 riftInfo.difficultyLvMax 语义与 PassRiftLevel 口径

- 客户端把 JSON `difficultyLvMax` 反序列化到 `RiftInfo.completedDifficultyLevel`（`PlayerSandboxV2.cs:1628-1629`），字段名即「**各陌域已完成/最高难度**」；UI `SandboxV2RiftDifficultySelectViewModel` 有 `completedDifficultyLevel` / `canSelectDifficultyLevel`（:50-58）。
- 内容表：`riftDifficultyData.difficulty_3 = {riftId:"random_dungeon_1", difficultyLevel:3}`；`hunt_difficulty_3 = {riftId:"hunt_dungeon_1", difficultyLevel:3}`。勋章参数 `difficulty_3` 只给难度 id，必须查表拿 `riftId`。
- 结论：判定 = `difficultyLvMax[random_dungeon_1] >= 3`（更一般：对 `difficultyLvMax` 的 **random_dungeon_*** 键取最大，>= 参数 `difficultyLevel`）。**hunt_dungeon 是狩猎陌域，不计入**（其难度描述为「精英和领袖敌人攻击力/生命值+30%」，与「百变陌域」体系不同）。
- 伪档 `{hunt_dungeon_1:7, random_dungeon_1:7}` 两边都是 7；真实档只有 `{hunt_dungeon_1:1}`，random 无记录 ⇒ 若按「任一键 >= 3」会误判。**置信度：强。**

### 4.2 PassRiftCount 是否有次数源？结论：没有，建议跳过或事件计数

全面核查结果：

- `RiftInfo` 全字段（`PlayerSandboxV2.cs:1613-1656`）：`isUnlocked`、`randomRemain`、`reserveTimes`（=保留门券数量）、`difficultyLvMax`、`teamLv`、`fixFinish`、`reservation`、`gameInfo`、`settleInfo`。没有「探索次数/已结算次数」。
- `archive.save`（:1690 附近）只有 2 个存档槽：`{slot, day, maxAp, season{type,remain,total}, ts}`，不是次数。
- `challenge` 只有险途局数据，不是常规陌域。
- 客户端 C# 中未发现「陌域完成次数」字段；真实档 `fixFinish` 恰为 5 个不同固定陌域（fixed_dungeon_1..5），是「集合」非次数；`reserveTimes={}`。
- 唯一旁证：成就 `achieve_3_15`「完成5次固有陌域探访」（真档已完成）、`achieve_3_16`「完成1次百变陌域探访」（真档 pending `[0,1]`），说明官服内部有访问次数计数器、并把它持久化在 `collect.pending.achievement`，但没有一个「3 次」的成就条目可供稳定复用；达成后进度会从 pending 移除。
- 建议：**不做静态实现**；若必须点亮，用「陌域结算」事件计数（random + fixed 均算，累计 3），不要瞎猜存档字段。**置信度：强（结论为无源）；事件方案=中。**

### 4.3 CatchAnimal 权威计数来自节点动物还是 build.animal

- `main.stage.node[*].animal[].enemy[].id/count`（`PlayerSandboxV2.cs:753`）：真实官服档 HOME 节点有 `{room:30008,enemy:[{id:"sandbox_1_animal_7",count:1}]}`、`animal_5` 等；伪档为拉满把节点清空。
- `build.animal`（`PlayerSandboxV2.cs` Build 类）：真实档 6 键 `animal_5/25/33/24/7/23` **值全 0**，说明它是「动物道具库存」（捕获后在背包，放入兽栏/屠宰后归零）。
- 旁证：参考实现 V2 `sandboxPerm_sandboxV2_homeBuildSave`（`bp_sandboxPerm.py:279-324`）把 `catchedAnimals:{roomId:{enemyId:count}}` 写到 `main.stage.node[nodeId].animal=[{room,enemy:[{id,count}]}]`；客户端该类即 `CatchAnimal{room, enemy:[CatchAnimalInfo{id,count}]}`（`PlayerSandboxV2.cs:753` 附近）⇒ **node.animal = 已捕获并放入兽栏的动物**（不是野外待捕敌人）。
- 结论：**两个都不是严格意义的「累计捕捉数」**。静态可判下界 = `Σ node.animal[].enemy[].count`（按参数 id 过滤）+ `Σ build.animal[id]`；真实档 `animal_7` 在 node.animal（count 1）⇒ 能正确点亮「捕捉一只」。精确累计（捕捉后又被消耗）只能事件计数（获得 animal 道具 / 兽栏放入时 +1）。
- 真实档效果：若只读 build.animal 会得 0（漏）；读 node.animal 可得 1（命中）。**置信度：结构语义强；累计口径弱。**

### 4.4 PlaceBuilding 摆放读哪里

- 读 `main.stage.node[<nodeId>].building[].key`（`PlayerSandboxV2.cs:741`）。真实官服档 HOME 节点 `nB32E`（`id=sandbox_1_27`）有 23+ 条 building，且含 `{key:"sandbox_1_building_31",pos:[3,15]}`（作战中心）。
- `build.building`（Dict<string,int>）是「已制作建筑库存数」：真实档 25 键、`building_31` 不在其中（已摆放消耗），8 个非零项如 `building_13:25`、`building_10:17`；伪档 43 键全 99999（拉满）。
- `build.book`（96 键）是制作配方解锁清单，与摆放无关。
- 结论：**摆放看 node.building[].key**；真实档效果 = key 命中即已摆放。可选加强：若节点被清空但建筑在 build.building 中，可视为「制作过但未摆放」，不能算摆放。**置信度：强。**

### 4.5 SurviveDays 数据源与 challenge 分支

- 权威：`challenge.best.day` 是历史最佳险途天数；当前进行中的险途局为 `main.game.day`。客户端 `SandboxV2ChallengeSettleViewModel.LoadData`（`SandboxV2ChallengeSettleViewModel.cs:45-82`）：仅在 `status.isChallenge==true` 且 `challenge.status==CHALLENGE_SETTLE` 且 `challenge.cur!=null` 时计算 `challengeDay = main.game.day`、`hasNewRecord = challengeDay > best.day`；`SandboxV2ChallengeRewardDialog` 按「最佳天数」发奖（`LoadData(..., playerBestChallengeDay)`）。
- `summary.SANDBOX_V2.<topic>.day/inChallenge` 是轻量镜像：伪档 `{day:1,inChallenge:false}` 与 `main.game.day=1` 一致；真实官服档没有 summary（由服务器按需下发）。
- 结论：进度 = `max(challenge.best?.day ?? 0, status.isChallenge ? main.game.day : 0)`；达到 6 即点亮。`medal_activity_13side_11` 的 `mode=="challenge"` 分支等价于「只统计险途局」，读 `status.isChallenge`（`summary.inChallenge` 是镜像，可作回退）。**置信度：强。**

### 4.6 Sbv2FinishQuest 精确匹配

- 真实官服档 `quest.complete` 49 项中含 `mainline3c`（还有 `mainline3a/3b`、`sideline_*`、`trig_guide_*`），与勋章参数 `mainline3c` 完全一致（`questLineData.mainline3c` 是第三幕 line id；`questData` 无 `mainline3c` 任务）。
- `complete` 是 line id 集合（`trigger/guide/sideline/mainline` 都可能），不存在 `mainline3c_xxx` 形式。⇒ **精确匹配（==）即可**，不要前缀匹配（现实现 `starts_with` + 下划线会放宽到不存在的 id 族）。**置信度：强。**

### 4.7 Sbv3 各模板字段路径与参数位

- `Sbv3BaseUpgrade` `[topic,level]`：`base.level`（`PlayerSandboxV3Basement.cs:12`）；回退 `summary.SANDBOX_V3[topic].baseLv`（`PlayerSandboxV3Summary.cs:10`）。
- `Sbv3QuestFinish` `[topic,questId]`：`questData[questId].questLine`（E6）+ `quest.complete`（`PlayerSandboxV3QuestGroup.cs:50`）/ `quest.pending[].state`（:45-46，State: UNCOMPLETE0/COMPLETED1/CLOSED2）。
- `Sbv3BattleTaskCount` `[topic,count]`：无终身字段；`current.save.taskSave.finished`（`SandboxV3TaskSave.cs:21`）仅当前局。桥接成就 `achieve_3_26`（pending `[cur,50]`/complete）。
- `Sbv3GainCookbook` `[topic,count]`：`inventory.cookbook`（`PlayerSandboxV3Inventory.cs:19`）。
- `Sbv3ElectricScore` `[topic,score]`：无存档字段；桥接成就 `achieve_2_3`（pending `[cur,4000]`/complete）；否则事件。
- `Sbv3ClearDebris` `[topic,count]`：`base.debris` 长度（`PlayerSandboxV3Basement.cs:36`）。
- `Sbv3PassDungeon` `[topic,count,minDifficulty]`：`dungeon.difficulty[difficulty_n].state==PASSED(2)` 且 `n >= minDifficulty` 的个数（内容表 `exploreStageDifficultyData.difficultyLevel` 可校验 n）；注意待开发区只有 4 个 EXPLORE 节点（`mainMapData.nodes` nodeType 3），不要按 `map.node` 计数。
- `Sbv3DeployBuilding` `[topic,type,count]`：`base.building` 键（itemId）去重；映射 itemId→`baseTrapData[].trapType`（`baseTrapItemListMap` 是 trapCfgId→[itemId] 的逆索引；`DECORATION=5`）。
- `Sbv3TechUnlock` `[topic,count]`：`tech.unlock` 长度（`PlayerSandboxV3Development.cs:14`）。
- `Sbv3DungeonKillEnemyType` `[topic,minDifficulty,levelType,count]`：`BOSS` = `EnemyLevelType.BOSS=2`；只能事件：待开发区战斗结算时按 `current.save.enemyDeathCountByLevel[2]` 差额累计，并用 `current.game.difficultyId` 过滤难度。
- 关于 `quest.complete` 语义：default 档 `quest.complete` 只有 line id（`mainline1..4` 等），`mainline4_7` 是 `questData` 中的任务；V3 `questLineData.mainline4` 无 `completeQuestId` 字段，因此按「line 完成 = 该 line 全部任务完成」处理（服务端语义，未实机验证）。

### 4.8 沙中之火 3 枚是否确实无源

- 客户端全仓 grep：无 `PlayerActivitySandbox`、`SandboxAct`、`act1sandbox` 类；仅 `PlayerSandboxPerm` 的 `SANDBOX_V2/V3`。
- 16 份真实官服抓包（2024-05 至 2025-03）`activity.SANDBOX` 全为 `{}`；`LocalArknights/user.json` 无 `activity.SANDBOX` 键（连空对象都没有）。
- `activity_table.json` 的 `basicInfo.act1sandbox` 仅有活动时间（1674979200–1677959999）与 `ungroupedMedalIds`，没有任何玩家进度数据表。
- 结论：**无存档数据源，建议不做**（与 task-67 结论一致）。**置信度：强。**

## 5. 与本仓现有实现的差异清单（重要）

本仓已实现：Sbv2 9 个模板（`crates/dtnext-rules/src/progression/medal_progress.rs:1690-1897`）、Sbv3 6 个模板（:1898-2015）。按本报告需修正/补齐：

| # | 位置 | 现状 | 应改为 | 证据 |
| --- | --- | --- | --- | --- |
| 1 | `medal_progress.rs:1839-1876 Sbv2SurviveDays` | 只读 `main.game.day`，且遍历全部主题 | 限定 `param[0]` 主题；进度 = `max(challenge.best.day, isChallenge?main.game.day:0)` | §4.5 |
| 2 | `:1767-1791 Sbv2PassRiftLevel` | 任一陌域键值 >= 等级 | 用内容表 `riftDifficultyData[paramDifficulty]` 取 riftId+rDifficultyLevel，只查 random_dungeon_* | §4.1 |
| 3 | `:1792-1822 Sbv2CatchAnimal` | 只读 `build.animal` | 加 `main.stage.node[*].animal[].enemy[]`（按 id 清单过滤）合计；注释说明是下界 | §4.3 |
| 4 | `:1705-1724 Sbv2FinishQuest` | 允许前缀 `cond_*` | 精确 == | §4.6 |
| 5 | `:1920-1935 Sbv3QuestFinish` | 在 `quest.complete` 找任务 id `mainline4_7` | 经 `questData[questId].questLine` 映射；判 complete 含 line id 或 pending 该任务 state>=COMPLETED | §4.7 |
| 6 | 未实现 | `Sbv3DeployBuilding` | 静态可判（§3.2） | E1/E6 |
| 7 | 未实现 | `Sbv3BattleTaskCount` / `Sbv3ElectricScore` | 优先成就进度桥接（`achieve_3_26` / `achieve_2_3`），否则事件 | §4.7 + E3 |
| 8 | 未实现 | `Sbv2BattleFinishWithChar` / `Sbv2PassRiftCount` / `Sbv3DungeonKillEnemyType` | 事件计数（见 §6） | §4.2/§4.7 |
| 9 | 说明 | 文件头注释「本仓未实现 sbv 玩法路由，该分区只可能来自导入档」（:1450-1451、:1463-1464） | 若后续上线 sandboxPerm 路由，需要保证写路径产生的字段与本报告一致 | E8 |

补充：

- `sandboxPerm` 路由在本仓尚未实现（`crates/*` 仅勋章读取侧引用 `sandboxPerm`），因此当前只能服务导入档；若要从零推进 Sbv2/Sbv3 进度，必须先实现 sandboxPerm 存档写入方（本任务范围外）。
- 本仓 `collect.pending.achievement` 也未实现写入，桥接方案仅对「导入的官服档」有效；自建进度需要事件计数器。

## 6. 事件计数建议（无静态源模板）

| 模板 | 触发点 | 计数规则 | 目标 |
| --- | --- | --- | --- |
| Sbv2BattleFinishWithChar | 沙洲遗闻战斗结算（写 battle finish / `sandboxPerm` V2 战斗结算） | 出战编队含 `char_4023_rfalcn` 则 +1 | 10 |
| Sbv2PassRiftCount | 陌域结算（random/fixed 均计） | 完成一次陌域 +1 | 3 |
| Sbv3DungeonKillEnemyType | 重启锚点待开发区战斗结算 | `current.save.enemyDeathCountByLevel[BOSS=2]` 差额，且 `current.game.difficultyId` 对应 `exploreStageDifficultyData.difficultyLevel >= param[1]`，累加 | 3（难度 0/3 两种） |
| Sbv3BattleTaskCount（兜底） | V3 关卡任务完成/领奖 | 完成一个 task +1 | 20 |
| Sbv3ElectricScore（兜底） | homeBuildSave / 结算时 | 按电力系统计算当前能源产能，取历史最大 | 3000 |
| Sbv2CatchAnimal（精确） | 获得 animal 道具（狩猎战斗掉落/奖励） | id∈参数清单则 +count | 1 |

事件计数的落点建议复用本仓现有事件计数器基建（`medal_progress.rs` 的 `counter_key/bump_counter/settle_event_counter_medals` 一族），避免新增存档字段；但需注意这些计数器目前只服务部分模板，需要把模板名加入 `counter_key` 映射。

## 7. 未验证项 / 风险

1. **V3 无真实官服进度档**：16 份抓包 `template.SANDBOX_V3` 全空（`0120.json` 连 SANDBOX_V3 键都没有），唯一 V3 样本是客户端默认档（全满默认值），因此 §3.2 所有 V3 公式均未与真实 medal val 对拍，最高置信度「中」。
2. **V3 quest.complete 的 line/task 语义**：按客户端字段与默认档推断为 line id，但未实机验证「完成 mainline4_7 后 complete 是否出现 mainline4」；若服务端实际写入任务 id，则现实现反而正确、本报告建议需回退。需实机或官服抓包验证。
3. **V3 PassDungeon「建设 3 次」与难度 PASSED 数是否等价**：难度逐级解锁 => PASSED 数=至少完成次数，但若存在「同难度重复建设」不计入难度进度，则该口径会低估；置信中。
4. **V3 ElectricScore 无字段**：`electricTransferData` 的 `{calType,skillParam,powerOutput}` 聚合公式未从客户端取证（`SandboxV3BuildHudViewModel/SandboxV3Util` 的 IL 被剥离），自行计算只能作「弱」依据；优先走成就桥接或事件。
5. **Sbv2CatchAnimal 累计不可还原**：真实档只有「兽栏当前放置 + 库存」，捕获后消耗/屠宰的部分丢失；静态值只是下界（点亮门槛 1 通常够用，但不能当进度条满值）。
6. **Sbv2PassRiftCount 无源判断依赖全字段穷举**：已查 V2 全部 `RiftInfo/archive/challenge/collect`，若官服在未下发字段里另存计数则无法从存档读到；结论仍是「不做静态」。
7. **活动 v1 无客户端类**：只能证明当前客户端不再包含沙中之火逻辑，不能证明历史服务端从未存过；但 16 份真实抓包（活动结束后）均为空分区，且勋章参数里的活动 id 已无可读数据源，故结论「不做」。
8. **参考实现（E9）勘误**：`sandbox.ts` 的 Sbv2 handler 多处只做「非空判断」或错误计数（FinishQuest 用 complete 长度、PlaceBuilding 不看 key、PassRiftLevel 不看等级、SurviveDays 无 isChallenge 过滤），V3 10 个 handler 中只有 `Sbv3BaseUpgrade` 读存档，其余全是「每次 +1」盲计，**不能作为放行依据**。

## 8. 逐模板实现状态汇总（给下一轮的工单）

- 直接可用（无需改动）：Sbv2UpgradeBase、Sbv2UnlockCook、Sbv2PlaceBuilding、Sbv2UnlockTech、Sbv2KillBoss(×2)、Sbv3BaseUpgrade、Sbv3GainCookbook、Sbv3ClearDebris、Sbv3TechUnlock、Sbv3PassDungeon（保留现口径）。
- 需要小改（已实现但口径错）：Sbv2SurviveDays、Sbv2PassRiftLevel、Sbv2CatchAnimal、Sbv2FinishQuest、Sbv3QuestFinish。
- 需要新增静态实现：Sbv3DeployBuilding。
- 需要桥接成就进度或事件：Sbv3BattleTaskCount、Sbv3ElectricScore。
- 只能事件：Sbv2BattleFinishWithChar、Sbv2PassRiftCount、Sbv3DungeonKillEnemyType(×2)。
- 不做：沙中之火 3 枚。
