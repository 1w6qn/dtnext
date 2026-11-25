# 保全派驻（ClimbTower / tower 域）协议与规则规格

- 调研日期：2026-11-06（静态阅读，未运行客户端/服务端）
- 参考实现：`D:/develop/DoctorateTs`（只读）。客户端证据：CS 2.7.71 反编译 dump `reference/com.hypergryph.arknights_2.7.71.cs`；内容包：`data/excel/climb_tower_table.json` 与 FBO 包；存档实证：`data/user/databases/1.json`；仓库文档：`docs/data/01-tables.md`、`docs/data/02b-save-shape.md`、`docs/data/03-protocol.md`。
- 证据分级：【读码】= 参考实现 TS 源码；【文档】= CS 反编译 / 生成类型 / 官服存档 / 仓库 docs；【推断】= 由证据推导；【未验证】= 静态阅读无法确认、未跑客户端。
- 本文件只描述参考实现与客户端契约，不代表这些行为都“正确”；实现风险见 §6。

## 0. 结论先行

1. **12 个端点都是“读存档 → 内存修改 → 返回 playerDataDelta”**，没有独立的 tower 会话表/战斗表；除 `battleFinish`/`settleGame`/`layerReward`/`seasonMissonsAward`/`sweepGame` 的少量附加字段外，响应都是 `PlayerDeltaResponse`。【读码】
2. **参考实现没有服务端状态机校验**：任意顺序调用不会报“非法状态”，而是把存档写坏或产生“幻影对局”。Rust 侧必须自建状态守卫（见 §2.4）。【读码】
3. 状态机核心 = `tower.current.status.state`（8 值）+ `status.coord` + `current.layer[]` + `current.cards{}` + `current.halftime.count`；**层推进只发生在 `battleFinish`**（`coord += 1` 在状态判定之后）。【读码】
4. 奖励完全由 `climb_tower_table` 驱动：层首通 `rewardInfoList`/`rewardInfoListHardMode` 各 6 档；代币 `mod_update_token_1`/`mod_update_token_2` 持有上限 60/24；赛季任务 `missionData` 96 条、7 种模板；扫荡消耗 `sweepCostCount = 2`。【文档】
5. 幂等标记：层奖励 = `outer.towers[towerId].reward[]`（已领层号数组）；赛季任务 = `season.missions[id].hasRecv`；结算进度 = `outer.towers[id].best/hardBest` + `outer.hasTowerPass` + `season.passWithGodCard`；**没有 request-id 级幂等**。【读码】
6. 三个高危点：`layerReward` 无通关校验可凭空领代币；`sweepGame` 的 `itemId` 可省略=免费扫荡、扣费直写库存绕开物品管道；`battleFinish` 无战斗凭证，`completeState` 由客户端自述，且可重复提交推进层数（见 §6 R1–R7）。【读码】
7. 客户端真实路径是拼写错误的 `/tower/seasonMissonsAward`（少一个 `i`，来自 `ServiceCode.CLIMB_TOWER_SEASON_MISSION_AWARD`）；参考实现另有自造别名 `/tower/seasonMissionsAward`，客户端命中不到。【读码】【文档】
8. Rust 契约生成器对 `/tower/*` 的 TypeMapping 是错的（撞名到 `HandBookAddonStage*` / `Act12D6*` / `None`），且 12 条 ServiceCode 全为 `implemented: false`；实现时必须手工换成 `ClimbTower*` 类型。【读码】`crates/dtnext-contract/src/generated.rs:1012-1023,1398-1405`

## 1. 端点规格

### 1.0 通用约定

- 路由：`app/game/routes.ts:128` 挂载 `prefix: "/tower"` → `app/game/modules/tower/routes.ts:81-305`。全部 `POST`，请求/响应 `application/json`。
- 线上 bool 是 **0/1**（CS `BoolToIntJsonConverter`），响应是 `true/false`；服务端用 `wireBool = z.union([z.number(), z.boolean()]).transform(Boolean)` 双向放行（`app/game/kernel/http/wire-schema.ts`）。【读码】
- 响应基准 `PlayerDeltaResponse`：`{"playerDataDelta":{"modified":{...},"deleted":{...}},"pushMessage"?}`。`modified/deleted` 是嵌套树，数组路径整体替换；同值写入不产生 patch。【读码】`app/game/kernel/http/common.ts`、`app/core/utils/delta.ts`
- 失败分三层（客户端需分别处理）：
  - 结构校验失败：HTTP **422** `{"result":-1,"message":"..."}`（`app/core/http/validate-body.ts:47-51`）；
  - 业务失败（handler 返回 false）：HTTP **200** `{"result":1,...playerDataDelta}`，仅 `createGame/initCard/sweepGame` 使用；
  - 业务校验抛 `BadRequestError`：HTTP **400** `{"status":1,"msg":"...","code":"...","detail"?}`（`app/game/app.ts:178-197` gameErrorHandler）；
  - 未知异常：HTTP **500** `{"status":1,"msg":"服务器内部错误","code":"INTERNAL_ERROR"}`。
- “是否写档”：只要 handler 调了 `player.update` 并产生 patch，响应 delta 就非空；下表写“写档=是”指预期会产生 tower 分区 patch（失败分支通常 delta 为空）。

### 1.1 `/tower/createGame`（routes.ts:81-92 → tower-game.ts:119-179）

请求 wire：`tower: string` 必填；`isHard: bool(0/1)` 必填（schema `createGameSchema`，tower.schema.ts:21-25）。

响应：成功 `{"playerDataDelta":{...}}`；业务失败 `{"result":1,"playerDataDelta":{...}}`（`tower == null`、未知塔、该模式层列表为空，如训练塔请求困难模式）。

写档：**整体替换** `tower.current`（cards={}、godCard 空、halftime 空、layer=每层 {id,try:0,pass:0}、reward={high:0,low:0}、status=INIT_GOD_CARD、trap=[]）；不写 `outer/season`。

读表：`climb_tower_table.towers[tower].levels`（普通）/`.hardLevels`（困难），非数组按空处理（tower-reward.ts:528-534）。

备注：无“已在局中”守卫、无 ensure（若 `tower` 分区整体缺失会 500；官服存档恒有 tower，【推断】）。

### 1.2 `/tower/initGodCard`（routes.ts:100-106 → tower-game.ts:188-200）

请求：`godCardId: string` 必填。响应：`PlayerDeltaResponse`。

写档：`status.state = "INIT_BUFF"`；`godCard.id = godCardId`。

校验：`godCardId` 必须存在于 `climb_tower_table.mainCards`，否则 400 `TOWER_GOD_CARD_UNKNOWN`（`msg=未知神卡: <id>`）。无状态校验。

### 1.3 `/tower/initGame`（routes.ts:115-121 → tower-game.ts:210-229）

请求：`strategy: string` 必填（schema 仅正则 `/^[A-Z][A-Z0-9_]*$/`，不校验枚举）；`tactical: Record<职业, buffId>` 必填（schema `z.record(z.string(), z.string())`，允许空对象）。

响应：`PlayerDeltaResponse`。

写档：`status.state = "INIT_CARD"`；`status.strategy = strategy`；`status.tactical = tactical`（**整对象替换**，缺职业即丢）。

校验：每个 `(profession, buffId)` 必须命中 `climb_tower_table.tacticalBuffs[buffId]` 且其 `profession` 与键一致，否则 400 `TOWER_TACTICAL_UNKNOWN`。

历史坑：schema 原为 `z.json()`，裸字符串可通过并整段写进 `status.tactical` 破坏类型；现为 `z.record(string,string)`。【读码】tower.schema.ts:39-49

### 1.4 `/tower/initCard`（routes.ts:129-140 → tower-game.ts:240-293）

请求：`slots: Array<{charInstId: number 必填, skillIndex?: number, currentEquip?: string|null}>` 必填且业务上必须非空（空数组返回 `{"result":1,...}`，不 422）；CS 另有 `assist`，schema 剥掉、服务端不读。

响应：成功 `PlayerDeltaResponse`；失败 `{"result":1,"playerDataDelta":{...}}`。

写档：`ensureTowerState`；`status.state = "STANDBY"`；`outer.squad = [{charInstId,skillIndex:(skillIndex??0),currentEquip:(空串→null)}]`；`current.cards[String(1..N)]` = 干员快照 {charId,currentEquip,defaultSkillIndex(=slot.skillIndex??char.defaultSkillIndex??0),equip,evolvePhase,favorPoint,instId,level,mainSkillLvl,potentialRank,relation(=charInstId),skills,skin,type:"CHAR"}。客户端 `assist` 数组限 `DetailConst.AssistCharLimit`，助战占用标记存 `dnExt.tower.assistUsed`，不进入客户端投影。

校验：每个 `charInstId` 必须存在于 `troop.chars`，否则 400 `CHAR_INST_NOT_FOUND`；`currentEquip` 非空时必须命中 `uniequip_table.equipDict`，否则 400 `TOWER_EQUIP_UNKNOWN`。

### 1.5 `/tower/battleStart`（routes.ts:148-154 → tower-game.ts:302-322）

请求：`stageId: string` 必填（CS 另有 `squad`，服务端不读）。响应：`PlayerDeltaResponse`。

写档：`coord = layer.findIndex(l => l.id === stageId)`，找到才写 `status.coord`；再遍历 layer 找到同 id 的层 `try += 1`（break）。

备注：不改 `status.state`；不校验 state/stageId；不创建 battleId；未知 stageId 时静默成功（delta 为空）。

### 1.6 `/tower/battleFinish`（routes.ts:165-186 → tower-game.ts:339-417）

请求：`data: string`（hex 加密战斗数据；CS `CommonFinishBattleRequest` 另有 `battleData`，服务端不读）。

响应：成功 `{"drop":[],"isNewRecord":false,"trap":[{ "id":string,"alias":string }],"playerDataDelta":{...}}`；解密失败同形但 `trap: []` 且 delta 为空。

写档（`completeState !== 1` 且 `battleData` 可解出时）：
- `current.layer[coord].pass = 1`（coord 越界则跳过）；
- 状态：`layerCount >= 3 && coord === 2` → `"SUB_GOD_CARD_RECRUIT"` 并从 `battleData.battleData.stats.extraBattleInfo` 中解析 trap；否则 `coord === layerCount - 1` → `"END"`（记录 clearedTowerId/isHard 供勋章事件）；否则 `"RECRUIT"`；
- `status.coord += 1`；`halftime.count += 1`；`halftime.candidate = 随机抽 5 名未上阵干员`（见 §5）；
- 结束最后一层时在 update 之后 `emit("PassTower", [{stageId:tower,count:1,isHard}])`（勋章模板，`app/game/modules/medal/handlers/stage.ts:90-106`）。

`completeState === 1`（FAIL）时**不写档**直接返回（try 已在 battleStart 计入，避免双计）；`completeState` 为 0/2/3 都按通关处理（只判 `===1`）。解密失败等价于失败（无状态变化）。

### 1.7 `/tower/recruit`（routes.ts:195-201 → tower-game.ts:427-486）

请求：`groupId?: string`（服务端不用）；`charId: string` 必填；`giveUp: bool(0/1)` 必填。响应：`PlayerDeltaResponse`。

写档：`halftime.count === 1` → `state="RECRUIT"`、`count=0`（第一轮招募后保持招募态，等第二轮）；否则 `state="STANDBY"`。`!giveUp` 时在 `troop.chars` 找第一个 `char.charId === charId` 的实例，写入 `cards[String(Object.keys(cards).length + 2)]`（同 initCard 字段，relation=charInstId），并记录 `recruitedProfession`。总是刷新 `halftime.candidate`；有招募时 `ensureTowerSeasonMissions(now)` + `advanceTowerSeasonMissions({recruitProfession})`。

备注：`charId` 不存在时**不报错**，只跳过塞卡但仍刷新状态/候选；`giveUp=true` 不塞卡。

### 1.8 `/tower/chooseSubGodCard`（routes.ts:209-215 → tower-game.ts:496-518）

请求：`subGodCardId: string` 必填。响应：`PlayerDeltaResponse`。

写档：`ensureTowerState`；`state="STANDBY"`；`godCard.subGodCardId=id`；若 `godCard.id` 非空，则 `outer.pickedGodCard[godCard.id]` 数组不存在则建、id 未含则 push。

校验：必须命中 `climb_tower_table.subCards`，否则 400 `TOWER_SUB_GOD_CARD_UNKNOWN`。无“必须处于 SUB_GOD_CARD_RECRUIT”校验，且**不重置 halftime.count**（见 §6 R11）。

### 1.9 `/tower/settleGame`（routes.ts:225-235 → tower-settle.ts:44-145）

请求：空对象（schema `z.object({})`，未知字段剥掉）。响应：`{"ts": <秒>, "playerDataDelta":{...}}`（无奖励回显，客户端从 delta 推导）。

写档：先按已 pass 层发首通奖励（若 towerId 非空且 clearedLayers>0），再写 `outer/season`（§3.2），**无论是否 END 都清空 current 为 NONE 空局**（layer/cards/godCard/halftime/trap/reward 全重置）。奖励经 gainItem 管道在 update 之后发放。

备注：无 END/状态校验，可在任意时刻结算；`ts = Math.round(now())`，`now()` 是**秒**。CS 字段 `[JsonProperty("ts")] long finishTs`（属性不在 dump 中，行号证据见 tower.ts:157-166）。

### 1.10 `/tower/layerReward`（routes.ts:242-248 → tower-settle.ts:156-182）

请求：`tower?: string`、`layers?: (number|string)[]`，均非必填。响应：`{"items": ItemBundle[], "playerDataDelta":{...}}`。

写档：`towerId = body.tower || current.status.tower`，都空则直接返回空 items；`isHard = (runTower===towerId && current.status.isHard)`；`layers` 归一化：number 直接用，string 先查 `levels[levelId].layerNum` 再退化为数字，`>=1` 去重升序；为空时取本局已 pass 层。随后 `claimTowerLayerRewards`，写 `outer.towers[towerId].reward[]` 标记与 best 之外的数据不变。

校验：**没有通关/对局校验**；未知 towerId 也会建 `outer.towers[towerId]` 记录并按层号发奖（见 R2）。层奖励档按 `stageSort` 查表，与塔 id 无关。

### 1.11 `/tower/seasonMissionsAward` 与 `/tower/seasonMissonsAward`（routes.ts:255-277）

请求：`missionIds?: string[]`（缺省领取全部已建任务）。响应：`{"items": ItemBundle[], "playerDataDelta":{...}}`。

写档：ensure 当期任务；`wanted = missionIds非空 ? 请求 : Object.keys(season.missions)`；对每个 id：存在且 `!hasRecv` 且 `value >= target` → `hasRecv = true` 并 push `missionData[id].rewards`（`{id,count,type??"MATERIAL"}`）。之后 gainItem 发放。

备注：`/tower/seasonMissonsAward` 才是客户端真实路径（CS ServiceCode 拼写）；`/tower/seasonMissionsAward` 为参考实现自造别名，客户端命中不到。两条路由指向同一 handler。【读码】routes.ts:263-277

### 1.12 `/tower/sweepGame`（routes.ts:287-305 → tower-settle.ts:248-313）

请求：`tower?: string`、`isHard?: bool(0/1)`、`itemId?: string`、`instIds?: number[]`（instIds 不读）。

响应成功：`{"reward":{"low":{"from":n,"to":n},"high":{"from":n,"to":n}},"ts":<秒>,"tower":string,"isHard":bool,"best":n,"playerDataDelta":{...}}`；业务失败：`{"result":1,"playerDataDelta":{...}}`（**不含** reward/ts/tower/isHard/best，客户端可能读到 undefined）。

写档：`towerId = body.tower || current.status.tower`；`rec = outer.towers[towerId]`；`canSweep = isHard ? rec.canSweepHard : rec.canSweep`，无 rec/无 canSweep → 失败。`cost = detailConst.sweepCostCount`，**仅当 `body.itemId && cost>0`** 才校验库存并直接 `inventory[itemId] -= cost`（不经 items:use 管道、不触发事件）；随后领取该塔**全部层**（`1..towerLevelCount` = `towers[id].levels.length`，普通模式层数）的首通奖励，返回库存 from/to 区间；`best = rec.best`。

备注：无 `sweepStartTime`/`sweepOpenOrdinaryLayer`/`sweepOpenDifficultLayer` 校验；不校验编队；不校验是否为当期塔（canSweep 已在 settle 时门控）。

### 1.13 端点错误分支速查

| 端点 | 结构失败 422 | 业务失败 result:1 | 400 校验 | 备注 |
|---|---|---|---|---|
| createGame | tower/isHard 缺失或类型错 | 未知塔 / 无层 | — | 覆盖在局 |
| initGodCard | godCardId 缺失 | — | 未知神卡 | 不校验 state |
| initGame | strategy/tactical 缺失 | — | 未知战术/职业不符 | 不校验 strategy 枚举 |
| initCard | slots 非数组/元素类型错 | slots 空数组 | 未知实例/未知装备 | 空数组刻意 200 result:1 |
| battleStart | stageId 缺失 | — | — | 未知 stageId 静默成功 |
| battleFinish | data 缺失 | — | 解密失败→200 失败投影（非 400） | 无战斗凭证 |
| recruit | charId/giveUp 缺失 | — | — | charId 不存在静默 |
| chooseSubGodCard | subGodCardId 缺失 | — | 未知副神卡 | 不校验 state |
| settleGame | — | — | — | 无 END 要求 |
| layerReward | layers 非数组（z.json 元素任意） | — | — | 无通关校验 |
| seasonMissonsAward | missionIds 非 string[] | — | — | 未建任务/未达标跳过 |
| sweepGame | 字段类型错 | 无 canSweep / 无塔 / 库存不足 | — | itemId 可选=免费 |

## 2. 状态机

### 2.1 枚举与合法顺序

`tower.current.status.state` 取值（【文档】`app/game/excel/types-playerdata.ts`）：`NONE`、`INIT_GOD_CARD`、`INIT_BUFF`、`INIT_CARD`、`STANDBY`、`RECRUIT`、`SUB_GOD_CARD_RECRUIT`、`END`。

客户端预期流程：

```
NONE --createGame--> INIT_GOD_CARD --initGodCard--> INIT_BUFF --initGame--> INIT_CARD
     --initCard--> STANDBY
STANDBY --battleStart(不改state)--> battleFinish:
   layerCount>=3 && coord==2 --> SUB_GOD_CARD_RECRUIT --chooseSubGodCard--> STANDBY
   coord==layerCount-1       --> END
   其它                      --> RECRUIT --recruit--> RECRUIT/STANDBY（见下）
END --settleGame--> NONE（current 全清）
```

`halftime.count` 的招募轮次语义（【读码】tower-game.ts:438-443）：每次 `battleFinish` 成功 `count += 1`；`recruit` 时 `count === 1` → 保持 `RECRUIT` 且 `count = 0`（第一轮），否则 → `STANDBY`（第二轮）。配合 `detailConst.charRecruitTimes = 2`，正常是每层战后两轮招募；但 `chooseSubGodCard` 不重置 count，第 4 层起只会有一次 `STANDBY` 切换（R11）。

### 2.2 每步对 current 的写入值

| 步骤 | state 变化 | 其它写入 |
|---|---|---|
| createGame | → `INIT_GOD_CARD` | 整体替换：`status={tower,isHard,start=now秒,coord:0,strategy:"OPTIMIZE",tactical:{8职业:""}}`；`layer=[{id:<tower.levels[i]>,try:0,pass:0}]`；`cards={}`；`godCard={id:"",subGodCardId:""}`；`halftime={count:0,candidate:[],canGiveUp:false}`；`trap=[]`；`reward={high:0,low:0}`（官服无此键，见 R16） |
| initGodCard | → `INIT_BUFF` | `godCard.id` |
| initGame | → `INIT_CARD` | `status.strategy`、`status.tactical`（整对象替换；`outer.tactical/strategy` 不写，见 R15） |
| initCard | → `STANDBY` | `outer.squad`；`cards[1..N]`（见 §1.4） |
| battleStart | 不变 | `status.coord`（命中时）；`layer[i].try += 1`（命中时） |
| battleFinish（成功） | 见 §1.6 分支 | `layer[coord].pass=1`；`coord += 1`；`halftime.count += 1`；`halftime.candidate = 随机5`；coord==2 时 `trap=[{id,alias}]`；END 时 emit PassTower（不改 outer，勋章事件异步写） |
| recruit | 第一轮 `RECRUIT`/其余 `STANDBY` | `halftime.count=0`（仅第一轮）；`!giveUp` 且找到干员时 `cards[len+2]`；`halftime.candidate=随机5`；赛季任务 ensure+advance |
| chooseSubGodCard | → `STANDBY` | `godCard.subGodCardId`；`outer.pickedGodCard[godCard.id]` push |
| settleGame | → `NONE` | `outer.towers[tower].best/hardBest/unlockHard/canSweep*`；`outer.training[tower]=1`（训练塔全通）；`outer.hasTowerPass=1`（全通）；`season.passWithGodCard`、`season.slots`、`season.missions`；最后清空 current（§3.2） |

`current.layer[].try` 只在 battleStart 命中 `layer[].id === stageId` 时自增；`pass` 只在 battleFinish 成功时置 1；官方语义 `try`/`pass` 都是“该层尝试次数/是否通过”。

### 2.3 合法顺序的 Rust 守卫建议

| 端点 | 参考实现实际前置（无校验） | Rust 建议允许的 state | 建议失败形态 |
|---|---|---|---|
| createGame | 任意 | `NONE`（或缺失） | 400 `TOWER_STATE_INVALID`（或在局时先要求 settle） |
| initGodCard | 任意 | `INIT_GOD_CARD` | 400 |
| initGame | 任意 | `INIT_BUFF` | 400 |
| initCard | 任意 | `INIT_CARD` | 400（空 slots 可保留 result:1 兼容） |
| battleStart | 任意 | `STANDBY` 且 `stageId` 命中 layer | 400 `TOWER_STAGE_INVALID` |
| battleFinish | 任意 | 同 battleStart 且有未完成 battle 凭证 | 400/409 |
| recruit | 任意 | `RECRUIT`（count>0） | 400 |
| chooseSubGodCard | 任意 | `SUB_GOD_CARD_RECRUIT` | 400 |
| settleGame | 任意 | `END`（或至少 `STANDBY/END` 且有进度） | 400 |
| layerReward | 任意 | `END` 且 `tower === status.tower`，或按 `outer.towers[tower].best` 校验层号 ≤ best | 400/result:1 |
| seasonMissonsAward | 任意 | 无状态要求（幂等） | 保持宽松 |
| sweepGame | 任意 | `rec.canSweep/canSweepHard === true` | 400/result:1 |

### 2.4 非法顺序的参考实现实测行为（静态读码）

| 非法顺序 | 参考实现行为 |
|---|---|
| createGame 在局中重复 | 直接整体替换 current：旧局未结算、无补偿，已领/未领进度丢失 |
| initGodCard 未经 createGame | 把已有 current（上局 reset 后的 NONE 空对象）置 `INIT_BUFF` 并写 godCard.id，无 layer |
| initGame 未经 initGodCard | 直接置 `INIT_CARD`、写 strategy/tactical |
| initCard 未经 createGame | ensure 建档、`STANDBY`、写 outer.squad 与 cards，但 layer 为空 |
| battleStart 未 createGame | `findIndex=-1`，coord/try 不变，200 空 delta |
| battleStart 未知 stageId | 同上，静默成功 |
| battleFinish 未 battleStart | 用存档 `status.coord`（reset 后为 0）判定：若 layer 为空则 `layerCount=0`，进入 `RECRUIT` 并 `coord=1`；若有 layer 则把第 0 层 pass=1 |
| battleFinish 重复提交同一场 | 第一次已 `coord += 1`，第二次把**下一层** pass=1（无需真的打）；有 layer 时会持续推进 |
| battleFinish `completeState=0` | 非 1 即按通关（只判 `===1`） |
| recruit 未到招募阶段 | 按 count 逻辑改 state，可能往 current.cards 塞卡（键 `len+2`） |
| chooseSubGodCard 任意时刻 | 置 `STANDBY` 并写 `outer.pickedGodCard`（godCard.id 为空调过） |
| settleGame 任意时刻 | 有已 pass 层就发奖、写 best/任务，随后清空 current；无 END 要求 |
| layerReward 任意时刻 | 给 `tower`+`layers` 就按 6 档发奖，可无对局/无通关（R2） |
| seasonMissonsAward 任意时刻 | ensure 当期任务（value=0）→ 未达标不可领；幂等 |
| sweepGame 任意时刻 | 需要 `canSweep` 标记（仅 settle 全通当期塔时写入），否则 result:1 |

## 3. 奖励与进度

### 3.1 层首通奖励（数据源 + 封顶 + 幂等）

- 物品：`detailConst.lowerItemId = mod_update_token_1`（普通代币）、`higherItemId = mod_update_token_2`（高级代币）；持有上限 `lowerItemLimit=60`、`higherItemLimit=24`。【文档】`data/excel/climb_tower_table.json`
- 档位：`rewardInfoList`（普通）/`rewardInfoListHardMode`（困难）各 6 条，按 `stageSort` 1..6 取：

| stageSort | 普通 lower/higher | 困难 lower/higher |
|---|---|---|
| 1 | 2 / 0 | 4 / 0 |
| 2 | 3 / 1 | 6 / 2 |
| 3 | 3 / 2 | 6 / 4 |
| 4 | 4 / 2 | 8 / 4 |
| 5 | 4 / 2 | 8 / 4 |
| 6 | 4 / 3 | 8 / 6 |

- 算法（tower-reward.ts:343-382）：`lowCap = max(0, 60 - inventory[lowId])`、`highCap = max(0, 24 - inventory[highId])`；对去重升序的层号：跳过 `<=0`、已领（`rec.reward.includes`）、无档位；`rec.reward.push(sort)`；`low += min(row.lowerItemCount, lowCap)`、`high += min(row.higherItemCount, highCap)` 并递减 cap；最后 `granted = [{id:lowId,count:low,type:"MATERIAL"}, {id:highId,count:high,type:"MATERIAL"}]`（>0 才加）。**本函数不写 inventory**，由调用方经 `player.gainItem` 发放。
- 幂等标记：`outer.towers[towerId].reward` = 已领取层号数组（官服实证：`tower_n_01 best=8 reward=[1..8]`，`tower_n_07 best=4 reward=[1]`——通关 4 层但只领过第 1 层）。【文档】`docs/data/02b-save-shape.md:309-315`、`data/user/databases/1.json`
- 注意：`rec.reward.push(sort)` 发生在封顶计算之前，因此**达到持有上限时仍标记已领但实发 0**（R6）；`best` 不在此函数更新。

### 3.2 settleGame 的进度与赛季写入

`tower-settle.ts:44-145`（仅在 `towerId && clearedLayers > 0` 时执行）：

1. `claimTowerLayerRewards(draft, towerId, 已pass层号, isHard)` → granted；
2. `rec = ensureTowerOuterTower(towerId)`；`rec.best = max(rec.best, clearedLayers)`；困难另更新 `hardBest`；
3. `fullClear = totalLayers>0 && clearedLayers>=totalLayers`；`fullClear && !isHard` → `rec.unlockHard = true`（普通全通解锁困难）；
4. `fullClear && isTrainingTower(towerId)` → `outer.training[towerId] = 1`（训练塔完成标记；客户端逐训练塔查该字典）；
5. `season = currentTowerSeason(now秒)`；`inSeason = season.towers.includes(towerId)`；`inSeason && fullClear` → `rec.canSweep = true`（普通）/`rec.canSweepHard = true`（困难）；
6. `fullClear` → `outer.hasTowerPass = 1`，且 `season.passWithGodCard[godCardId].push(towerId)`；
7. 编队记忆：`godCardId && outer.squad.length>0 && now >= detailConst.squadMemStartTime(1733364000)` → `season.slots[towerId]` 按 `godCardId` 替换/追加 `{godCardId, squad:[...outer.squad]}`；
8. `ensureTowerSeasonMissions(now)` + `advanceTowerSeasonMissions({godCardId,towerId,clearedLayers,totalLayers,isHard})`；
9. 无条件把 current 重置为 NONE 空局（tactical 八职业 ""、strategy "OPTIMIZE"、state "NONE"、reward {0,0}、layer/cards/godCard/halftime/trap 全空）。

奖励在 update 之后逐条 `player.gainItem.add` → `await handle()`；响应只有 `ts`（秒），**没有 reward/items**。

### 3.3 layerReward（显式领取）

- `towerId = body.tower || current.status.tower`；`isHard` 只有在“本局塔 == 请求塔”且 `current.status.isHard` 时采信（避免把上一局困难状态用于其他塔）；
- `layers` 归一化见 §1.10；缺省取本局已 pass 层；若当前无局且未传 tower → 直接返回空 items（无 400）；
- 调 `claimTowerLayerRewards` 后经 gainItem 发放，响应 `{items, playerDataDelta}`；
- **无任何“该层确实通关”校验**；未知 towerId 也会创建 `outer.towers[towerId]` 记录；层档位与塔无关（R2）。

### 3.4 sweepGame（扫荡）

- 前置：`outer.towers[towerId]` 存在且（普通 `canSweep` / 困难 `canSweepHard`）为真；该标记只在 **settle 全通且该塔属于当前赛季** 时写入（§3.2 第 5 步）；
- 消耗：`detailConst.sweepCostCount = 2`；**只有请求带 `itemId` 且 cost>0 才校验库存并直接扣 `inventory[itemId]`**（无 canConsume、无 items:use 事件、无 `sweepStartTime`/开放层数校验）；不带 itemId = 免费；
- 奖励：领取该塔 `1..towerLevelCount(towerId)` 全部层的首通奖励（`towerLevelCount` 用 `towers[id].levels.length`，**普通模式层数**；普通/困难塔层数相同（6），训练塔 1，故当前数据下无差）；
- 响应区间：`low.from = 扣费后、领奖前 inventory[lowId]`，`low.to = low.from + claim.low`；high 同理；`best = rec.best`；`ts = now()`；
- 失败：`{"result":1,...delta}`，不返回 reward/ts/tower/isHard/best；`itemId` 带了的失败（库存不足）在扣费前返回，不扣。

### 3.5 赛季任务（missionData / missionGroup）

- 每赛季一组：`missionGroup["tower_season_N"].missionIds` = 8 条（`tower_seasonN_1..8`），`startTs/endTs` 与 `seasonInfos` 对应；`season.missions` 懒建立（`ensureTowerSeasonMissions`），只在 `season.id` 为空时按 `currentTowerSeason(now)` 设 `id/finishTs`，之后**不换代**（R9）。
- `target` 由 `towerMissionTarget` 给出：`TowerRecruit` → `max(1,param[1])`；`TowerSettleLayer` → `max(1,param[3])`；其余 1。

| Template | 条数 | param 语义（下标） | 推进条件（tower-reward.ts:435-515） |
|---|---|---|---|
| TowerCardPassLayer | 20 | [0, godCardId, 层数门槛] | 用该神卡通关层数 ≥ 门槛 → value=max(value,1) |
| TowerCardChallenge | 20 | [0, godCardId, towerId] | 用该神卡全通指定塔 → 1 |
| TowerCardSquad | 10 | [0, godCardId, 需求人数, 势力 powerId] | 全通且本局编队 mainPower 命中 powerId 的人数 ≥ 需求 → 1 |
| TowerCardSquadWithProfession | 10 | [0, godCardId, 需求人数, 职业("TANK^SPECIAL")] | 全通且编队职业命中数 ≥ 需求 → 1 |
| TowerSettlePass | 4 | [0, towerId] | 全通指定塔 → 1 |
| TowerSettleLayer | 12 | [0, "NORMAL,HARD", 起始层数, 目标次数] | 单次结算 clearedLayers ≥ 起始层数 → value=min(target,value+1) |
| TowerRecruit | 20 | [0, 目标次数, 职业] | 招募该职业干员 → value=min(target,value+1) |

- 推进时机：只出现在 **recruit**（TowerRecruit，带 recruits 干员职业）与 **settleGame**（其余模板，带 godCardId/towerId/clearedLayers/totalLayers）；`battleFinish`/`layerReward`/`sweepGame` 都不推进赛季任务。
- 领取（`grantTowerSeasonMissionAward`）：`missionIds` 缺省领全部已建任务；条件 `!hasRecv && value>=target`；置 `hasRecv=true` 后把 `missionData[id].rewards` 以 `{id,count,type??"MATERIAL"}` push；经 gainItem 发放；响应 `{items,...delta}`。
- 奖励示例（【文档】excel）：`TowerCardPassLayer` → MATERIAL `30084`×2 + GOLD `4001`×20000；`TowerCardSquad` → `30125`×1 + GOLD 60000；`TowerRecruit` → `30013`×5 + CARD_EXP `2004`×10；`TowerSettleLayer` → `30043`×5 + `2004`×10。

### 3.6 发放通道与类型

- 参考实现所有 tower 奖励统一经 `player.gainItem.add(bundle)` → `handle()`（emit `items:get`）→ `kernel/inventory.ts:159-196` 串行入账：`MATERIAL/CARD_EXP/SO_CHAR_EXP` → `inventory[id] += count`；`GOLD` → `status.gold += count`；未知 type 先查 item_table 补 type，查不到 WARN 跳过；负数先 canConsume。
- 入账会触发其他模块事件（TotalSimpleTokenCount / GotItemBeforeTime / GainCarAccessories / ActivityCoinGain 等），进而产生额外 delta——重放时必须连同这些事件一起确定性重算（§5.5）。
- tower 奖励物品类型实测为 `MATERIAL` / `CARD_EXP` / `GOLD`。

## 4. 内容包表清单（climb_tower_table）

根记录：`clz_Torappu_ClimbTowerTable`；FBO 容器名 TitleCase；excel JSON 容器名 camelCase。`docs/data/01-tables.md:43` 记 410 条记录 / 16 assets / tower 域。运行期零拷贝读表已由 `crates/dtnext-data/examples/tmp_tower_probe.rs` 验证：`Package::open("data/pkg/7b477e...")` → `root_record("climb_tower_table","clz_Torappu_ClimbTowerTable")` → `pkg.keys/record("climb_tower_table", 容器, key)`。

| JSON 容器 | FBO 容器 | 条数 | 键 | 关键字段 / 用途 |
|---|---|---|---|---|
| towers | Towers | 20 | 塔 id | `SortId/StageNum/Name/TowerType/Levels/HardLevels/PreTowerId/CardId/CurseCardIds/MedalId...`；id 实测 `tower_tr_01..03`、`tower_n_05..21`（无 n_01..04）；`towerType` 训练塔序列化为 0（NORMAL 为字符串）；普通塔 levels/hardLevels 各 6 层，训练塔 hardLevels 实测为 null（非数组） |
| levels | Levels | 207 | 关卡 id（如 `lt_tr_01`） | `LevelId/towerId/layerNum(1-based 层号)/code/levelType/loadingPicId/dropInfo`；`layerNum` 是首通奖励档的 sort 来源 |
| tacticalBuffs | TacticalBuffs | 16 | buffId | `profession/isDefaultActive/sortId/buffType/desc`；initGame 校验职业一致 |
| mainCards | MainCards | 24 | 主神卡 id | `type/linkedTowerId/sortId/name/desc/subCardIds/runeData/trapIds` |
| subCards | SubCards | 48 | 副神卡 id | `mainCardId/sortId/name/desc/runeData/trapIds`；chooseSubGodCard 校验 |
| curseCards | CurseCards | 2 | 诅咒卡 id | `towerIdList[33]/name/desc/trapId`；参考实现未使用 |
| seasonInfos | SeasonInfos | 12 | 赛季 id（`tower_season_1..12`） | `seasonNum/startTs/endTs/towers[2]/seasonCards/replicatedTowers`；`currentTowerSeason` 按 now 命中；`towers` 决定 canSweep |
| detailConst | DetailConst | 1 对象 | — | 见下（物品/上限/扫荡消耗/时间门控） |
| rewardInfoList | RewardInfoList | 6 | —（数组） | `stageSort/lowerItemCount/higherItemCount`（普通首通档） |
| rewardInfoListHardMode | RewardInfoListHardMode | 6 | — | 同上，困难档 |
| missionData | MissionData | 96 | 任务 id | `MissionGroup/Type/Template/TemplateType/Param/UnlockCondition/PeriodicalPoint/Rewards`；7 种 template 见 §3.5 |
| missionGroup | MissionGroup | 12 | 赛季 id | `missionIds[8]/startTs/endTs/type("TOWERSEASON")/preMissionGroup/period/rewards` |

`detailConst` 关键值（【文档】实测）：`lowerItemId=mod_update_token_1`、`lowerItemLimit=60`、`higherItemId=mod_update_token_2`、`higherItemLimit=24`、`sweepCostCount=2`、`squadMemStartTime=1733364000`、`sweepStartTime=1733364000`、`recordNoResetStartTime=1776283200`、`subcardStageSort=4`、`charRecruitTimes=2`、`charRecruitChoiceCount=5`、`initCharCount=20`、`unlockLevelId=main_01-05`、`sweepOpenOrdinaryLayer=1`、`sweepOpenDifficultLayer=1`。

赛季时间线（【文档】seasonInfos）：s1 1671076800–1681588799、s7 1733364000–1744747199、s11 1776283200–1786823999、s12 1786824000–1797364799；2026-11 落在 **s12**（服务器时钟决定当期，R10）。`recordNoResetStartTime` 与 s11 起点相同，参考实现未使用。

**缺表/缺容器的行为**（【读码】+【推断】）：参考实现直接读 excel 单例，**没有启动期强校验**；`detailConst` 缺失时用 fallback（token id/60/24 硬编码），`towers` 缺失 → `towerCreateLevels` 返回 [] → createGame 返回 result:1；`mainCards/subCards/tacticalBuffs` 缺失 → 对应 400；`seasonInfos` 缺失 → `season.id=""`、不建任务、canSweep 永不写入；`missionData/Group` 缺失 → 无任务；`rewardInfoList` 缺失 → 层奖励空（但仍会 push reward 标记？不会：取不到 row 时 `continue` 在 push 之前）。Rust 应在内容包加载期 fail-fast 校验：塔/层/奖励档/赛季/任务组/卡池/战术 buff 五张表齐全、`levels[levelId].towerId` 与 tower 层列表一致、`missionGroup[seasonId].missionIds` 都存在、`seasonInfos.towers` 都存在、每塔层数 ≤ 6（否则层奖励档越界）。

## 5. 确定性重放要点

### 5.1 随机源

- 招募候选 `buildRecruitCandidate` 用 `randomSample([...available], min(5,len))`；实现为 `arr.sort(() => 0.5 - Math.random()).slice(0,k)`（`app/core/utils/random.ts:73-75`）——**非均匀、不可注入、依赖数组长度与 sort 实现**。
- 调用点：`battleFinish` 成功时一次、`recruit` 每次一次；结果是 `current.halftime.candidate` 并随 delta 下发。
- 重放要求：命令上下文带 `rng_seed`（或直接记录 candidate 列表）；Rust 用可复现 PRNG，并保证 `troop.chars`/`cards` 的遍历顺序稳定（JS 对象插入序不可跨实现依赖，建议按 instId 数值排序）。

### 5.2 时间

- `now()` 为**秒**（`Math.round(now())`）。使用点：`createGame.status.start`；`settleGame` 的 `ts` 与赛季选择/任务推进；`recruit` 的 `ensureTowerSeasonMissions(now)`；`sweepGame` 的响应 `ts`；`grantTowerSeasonMissionAward` 的 ensure。
- 受 now 影响的存档写入：`currentTowerSeason(now)` 决定 `season.id/finishTs`、`canSweep*`、`season.slots` 的 `squadMemStartTime` 门控、任务推进。因此 WAL 必须记录命令时刻（毫秒或秒+时区无关，统一 unix ms 即可）。
- 跨赛季/跨时间回放风险：同一命令在不同 now 下会写不同 season；测试/回放应固定 `ctx.now()`。

### 5.3 客户端战斗数据

- `battleFinish.data` 是 hex：末尾 32 hex 字符=IV(16B)，其余为 AES-128-CBC 密文；key = `md5("pM6Umv*^hVQuB6t&" + loginTime)`，`loginTime = playerdata.pushFlags.status`（每次 syncData 刷新，`app/core/utils/crypt.ts:27-57`、`app/game/kernel/player-status.ts`）。
- 解密失败 → 200 失败投影（`drop:[],isNewRecord:false,trap:[]` + 空 delta），不报 400；服务端只读 `completeState`、`battleData.stats.extraBattleInfo`（trap）。
- 参考实现不存 battleId、不校验 battleStart 与 battleFinish 的对应关系 → 重放时仅凭 data 也能推进；Rust 必须保存 battle 凭证（stageId、开战时刻、编队 hash、battleId），并把 `data` 的 sha256 记入 WAL。

### 5.4 WAL payload 建议（op = 生成的 handler ID）

| 端点 | 必录 payload | 备注 |
|---|---|---|
| createGame | `{tower,isHard}` | 时间入 header；同时记录 now 用于 start |
| initGodCard | `{godCardId}` | — |
| initGame | `{strategy,tactical}` | tactical 键排序后序列化 |
| initCard | `{slots:[{charInstId,skillIndex,currentEquip}]}` | 按请求顺序；记录解析后的 outer.squad |
| battleStart | `{stageId}` | 记录解析出的 coord/try 增量 |
| battleFinish | `{data_sha256, completeState, trap[], rng_seed}` | 不记原始 data（体积/敏感），记 hash；如需审计可再记解密后关键字段 |
| recruit | `{charId,giveUp,rng_seed}` | — |
| chooseSubGodCard | `{subGodCardId}` | — |
| settleGame | `{now_ms}` | DURABLE（经济/结算/领奖，docs/design.md §8.2）；记录 granted 清单与任务推进 |
| layerReward | `{tower,layers[]}` | DURABLE；记录 granted 清单 |
| seasonMissonsAward | `{missionIds[]}` | DURABLE；记录 granted 清单 |
| sweepGame | `{tower,isHard,itemId}` | DURABLE；记录扣费与区间 |

### 5.5 级联事件与写入顺序

- 一次命令内的顺序固定为：业务 update（累积 patch）→ update 后发事件（如 PassTower）→ gainItem 入账（触发 items:get 与其他模块事件）→ 路由读取 `player.delta`（把累积 patch 序列化并清空）。delta 里同时包含业务写入与入账/事件写入。
- 重放不能只“重放 delta”，而要重放命令 + 相同事件序列；事件 handler 中若读时间/随机（如活动代币计数、任务计数），必须走 `ctx.now()/ctx.rng()`。
- `PassTower` 勋章在 `battleFinish` update 之后 emit，若玩家刚好在此时断线，参考实现没有 WAL/事务，会丢事件；Rust 应把事件放入 outbox 与命令同事务提交（design.md §9.1）。
- 幂等：参考实现无 request-id；`settleGame` 重复调用因 current 已清空而基本安全；`layerReward`/`seasonMissonsAward` 靠存档标记幂等；`sweepGame` 重试会**重复扣费**（canSweep 仍在），`battleFinish` 重试会**推进下一层**（R21）。
- 失败回滚：BadRequestError 抛在 update 中间时 mutative 丢弃草稿，不写档；但 gainItem 队列需在异常路径回收（`gameErrorHandler` 已 `resetGainItem`）。

## 6. 已知取舍、坑与风险清单

| ID | 级别 | 问题 | 证据 | 建议 |
|---|---|---|---|---|
| R1 | 高 | 无状态机校验，任意顺序调用可写坏存档/产生幻影对局 | §2.4 | Rust 显式状态守卫（§2.3） |
| R2 | 高 | `layerReward` 无通关校验：给任意 tower + 层号即可领 token（上限 60/24 封顶，6 档/塔，可换 towerId 重复） | tower-settle.ts:156-182、tower-reward.ts:343-382 | 校验 tower 属于本局或 `layers <= outer.towers[tower].best`；限制请求频率 |
| R3 | 高 | `battleFinish` 无战斗凭证：`completeState` 由客户端加密数据自述，密钥种子可从存档/会话推导，可伪造通关 | tower-game.ts:339-417、crypt.ts:27-57 | 服务端记录 battleStart（battleId/stageId/编队/时间窗）并校验；限制单场时长/队伍；battleFinish 幂等 |
| R4 | 中 | `completeState` 只判 `===1` 为失败，0/undefined 也按通关 | tower-game.ts:361-364 | 只接受 2/3，其余拒绝 |
| R5 | 高 | `battleFinish` 重复提交推进下一层（无 battleId 去重） | §2.4 | 幂等键 + 每场一次性 |
| R6 | 中 | 层奖励先标记 `reward.push` 再按上限计算，达上限时标记已领但实发 0 | tower-reward.ts:361-373 | 先算可发量，为 0 不标记（或与官服对齐后再定） |
| R7 | 高 | `sweepGame` 的 `itemId` 可省略=免费扫荡；扣费直写 inventory，无 canConsume/items:use 事件 | tower-settle.ts:274-291 | 强制 itemId 或按配置扣费；走统一 consume 管道与事件 |
| R8 | 低 | 扫荡用 `towers[id].levels.length`（普通层数）而非 hardLevels | tower-reward.ts:598-600 | 现数据两者相同；实现时按模式取层数 |
| R9 | 高 | 赛季只认当期：canSweep 只在“当期赛季塔 + 全通”写入；`season.id` 不换期，往期塔永不解锁；period/recordNoReset 未用 | tower-settle.ts:71-76、tower-reward.ts:311-333 | 按赛季表初始化/迁移；往期塔按 best 允许扫荡；实现赛季重置策略 |
| R10 | 中 | 当期赛季由真实时间命中 seasonInfos（服务器时钟）；跨期行为未验证 | tower-reward.ts:203-212 | 时间统一走 `ctx.now()`；内容包固定赛季快照 |
| R11 | 中 | 招募轮次：`count===1` 保持 RECRUIT、否则 STANDBY；`chooseSubGodCard` 不重置 count → 第 4 层起只触发一轮；`charRecruitTimes=2` 未显式读取 | tower-game.ts:438-443,505 | 用 `charRecruitTimes` 显式计数；chooseSubGodCard 归零/重新计轮 |
| R12 | 中 | 副神卡阶段硬编码 `layerCount>=3 && coord===2`，未读 `detailConst.subcardStageSort=4`；非 6 层塔/未来塔行为错 | tower-game.ts:372-392 | 用 `subcardStageSort-1` 判定，并校验层数 |
| R13 | 低 | trap 解析依赖 extraBattleInfo 键格式 `DETAILED,<id>,<alias>,legion_gain_reward_trap`，只在第三层返回 | tower-game.ts:375-391 | 容错解析 + 记录原始键；非关键路径可降级 |
| R14 | 中 | `drop` 恒 `[]`、`isNewRecord` 恒 false；`offer/show/reward` 未返回；battleStart 不返回 `DefaultStartBattleResponse` 字段 | tower.ts:118-143、routes.ts:170-185 | 与客户端实际消费字段对齐；至少确认 tower 战斗 UI 不依赖 offer/show |
| R15 | 中 | `outer.tactical/strategy` 从不写（仅 ensure 默认空/NONE），官服存档有 8 个 buff | tower-reward.ts:228-235、官服 1.json | initGame 时同步写 outer（或客户端只读 current 时忽略） |
| R16 | 低 | `current.reward={high,low}` 是官服没有的幻影键，createGame/settle 每次都写 | tower-game.ts:153-156、tower-settle.ts:138 | 可省略；若保留需确认客户端容忍 |
| R17 | 低 | `detailConst`/表消费不全：`sweepStartTime`、`sweepOpen*`、`unlockLevelId`、`assistCharLimit`、`recordNoResetStartTime`、`period`、`replicatedTowers`、`curseCards`、`levels.dropInfo` 均未使用 | 全局 | 按产品需求补齐或明确不做 |
| R18 | 中 | 缺表静默降级（无启动失败）：createGame result:1、卡池/战术 400、无赛季/任务/扫荡 | §4 | Rust 内容包加载期 fail-fast 校验 |
| R19 | 中 | 契约生成器 TypeMapping 对 /tower/* 错误（撞名 HandBookAddon/Act12D6/None），12 条 ServiceCode implemented:false | crates/dtnext-contract/src/generated.rs:1012-1023,1398-1405 | 手工映射 `ClimbTower*`；生成器按 path+module 修正 |
| R20 | 低 | 客户端真实路径 `/tower/seasonMissonsAward`（拼写错误）；`/seasonMissionsAward` 为死别名 | routes.ts:263-277 | 两条都注册；以 misspelled 为准 |
| R21 | 中 | 无 request-id/幂等：battleStart 重试 try+1；sweep 重试重复扣费；battleFinish 重试推进下一层 | §5.5 | 命令 id + 去重表；battle 凭证；WAL §8.6 |
| R22 | 低 | 奖励 cap 用“上限-当前库存”，库存已超上限时不能领；与官服行为未知 | tower-reward.ts:356-357 | 保持；`rec.reward` 标记与实发解耦（R6） |
| R23 | 未验证 | 客户端是否接受 sweep 失败 `{result:1}`（缺 reward 等字段）；battleStart 是否要求 result/battleId；`stageId` 是否等于 `layer[].id`（表 level key）而非 `levels[].levelId`（Obt/... 路径）；`items` 缺 `charGet`；settle 奖励从 delta 推导是否正确；跨版本（CS 2.7.71 vs 数据 2.7.61）契约差异 | 静态 | 上线前用真实客户端逐端点抓包核对 |

### 6.1 参考实现未实现/私服自造清单

- 未实现：`drop` 掉落明细、`isNewRecord`、`offer/show/reward`（battleFinish）、battleStart 的 `battleId/...`、`assist`、`instIds`、`curseCards` 效果、`dropInfo` 掉落、扫荡开放时间/层数、赛季周期/记录重置、往期塔扫荡、`unlockLevelId` 解锁门槛、`assistCharLimit`。
- 私服自造：`/tower/seasonMissionsAward` 别名；`current.reward` 键；`layerReward` 的 `layers` 兼容关卡 id（CS 只发层号 int）；异常时 200 `result:1` 的统一投影。

### 6.2 未验证清单（必须真机核对）

1. 客户端 `stageId` 与 `layer[].id` 的对齐关系（表 `levels` 键 vs `levels[].levelId` 值），决定 coord/try 是否真的更新；
2. `battleFinish.completeState` 在 FAIL/PASS/COMPLETE/放弃/中断下的实际取值（CS 枚举 FAIL=1/PASS=2/COMPLETE=3）；
3. tower 战斗 UI 是否消费 `drop/isNewRecord/offer/show/reward`；battleStart 是否消费 `DefaultStartBattleResponse` 字段；
4. `sweepGame` 失败分支缺字段时客户端表现；
5. `settleGame` 奖励是否完全由 delta 推导（含 mod_update_token 上限封顶后的展示）；
6. `layerReward` 返回 `items` 是否被客户端读取（还是只认 delta）；
7. 训练塔困难模式入口是否被客户端隐藏（当前 createGame 会 result:1）；
8. 赛季切换/跨天/时钟偏移对 `currentTowerSeason` 的影响。

## 7. 对 Rust 实现的建议（摘要）

- **状态**：在 tower 模块定义 `TowerSave { current: TowerCurrent, outer: TowerOuter, season: TowerSeason }`，沿用仓库 JSON 分区状态（`dtnext-rules/src/checkin.rs` 风格：显式 state.get(&["tower"]) / 修改后写回），或 typed state + serde；`current.reward` 可不落。
- **规则纯函数**：`create_game/init_god_card/init_game/init_card/battle_start/battle_finish/recruit/choose_sub_god_card/settle/layer_reward/season_award/sweep`，全部 `fn(&mut TowerSave, table: &TowerTableIndex, ctx: &Ctx, req) -> Result<Resp, TowerError>`；不碰 IO/时间，时间走 `ctx.now_ms()`，随机走 `ctx.rng()`（design.md §9.2）。
- **内容包**：启动期从 `climb_tower_table` FBO 建 `TowerTableIndex`（towers/levels/reward rows/season/mission/卡池），mmap 零拷贝 + 校验（§4 清单）；缺失即拒绝启动，把 R18 变成显式错误。
- **协议**：handlers 放在 server 层，按 12 个 ServiceCode 注册；修正 `generated.rs` 的 tower TypeMapping（R19）；请求 struct 用 `#[serde(rename)]` 对齐 wire（`isHard` 用 0/1 兼容层、`ts` 返回秒、`reward.low/high.from/to`）。
- **WAL/幂等**：tower 域 12 端点都是写存档命令；`settle/sweep/layerReward/seasonAward/battleFinish` 标 DURABLE（design.md §8.2），payload 按 §5.4；加命令 id + 去重（R21）；battleFinish 保存 battle 凭证（R3/R5）。
- **守卫**：按 §2.3 实现状态机；对 `layerReward/sweep` 加反作弊校验（R2/R7）；奖励统一走 `grant_rewards(RewardBundle{id,count,item_type})` 与库存管道，不直写 inventory。
- **确定性**：招募候选用 ctx.rng + 固定排序（instId 数值序）；候选/seed 入 WAL；赛季判定用 ctx.now；事件 outbox 与命令同事务（design.md §9.1）。
- **测试约束**：仓库禁止自动化测试（用户要求）；用 `examples/` 探针（如 `tmp_tower_probe.rs`）与手工/真机冒烟验证替代，重点覆盖 §6.2 未验证项。

## 8. 本仓实现现状（第一百零六切片，2026-11）

§1–§7 是调研期（参考实现视角）的记录；本节登记本仓已经落地的语义与仍然不确定的点，避免后续把「参考实现没做」误当成「本仓没做」。

### 8.1 奖励周期（对应 R9/R17）

- `season.period` = 「本月 16 日 04:00（UTC+8）起、共 4 个周期」的窗口：`PERIOD_CYCLE_LEN=4`、`PERIOD_REFRESH_DAY=16`、`PERIOD_REFRESH_HOUR=4`、`LOCAL_TZ_OFFSET=8h`，日期换算用 Hinnant `civil_from_days`/`days_from_civil`（`crates/dtnext-rules/src/tower.rs` 的 `period_start/period_end/cycles_since`）。
- `cur = cycles_since(anchor) % 4`，0 基（`anchor` 是赛季内第一个 16 日 04:00 边界）；`termTs = period_end(start)`；`items` 是稀疏的本奖励周期已入库数，缺键为 0。
- `ensure_period` 在读档时补齐：`termTs`/`cur`/`items`/`len` 任一不符即重写 `items`；同一派驻周期内 `cur` 每月严格 +1，`termTs` 变化且 `cur` 不再增大（含跳过整期后 4→2/3）即判为跨派驻周期，清 `outer.towers[*].reward[]`（层领奖记录按周期作废，`best/hardBest` 保留）。挂载点：`createGame/settleGame/layerReward/seasonMissonsAward/sweepGame` + `syncData`/WAL 重放的 `refresh_period`。
- 冻结 1760000000 实测：season_9 第 2 周期，`termTs=1760558399`、`items 60/24`、`cur=2/len=4`。

### 8.2 报酬 tally 与 battleFinish（对应 R14）

- 层报酬来自 `levels[layerId].DropInfo.DisplayDropInfo`（`ItemId`/`MinCount`/`MaxCount`，另可回退 `Key` 作 ItemId）；官方数据 `MinCount==MaxCount`，实现取 `min>0?min:max`。
- 通关后逐层累加进隐藏 `dnExt.tower.currentReward{low,high}`（`mod_update_token_1`→low、`_2`→high，按 `DetailConst` 限额封顶），响应回 `drop[{itemId,before,after,max}]`——`before/after` 是本次任务累计值，不是库存；`reward{low,high}.{from,to}` 为同一份累计区间；`isNewRecord=(coord+1)>best/hardBest`；`trap` 已解析，`offer/show` 仍恒空。
- `tower_n_07` 六层累计 20/10（L1 只有 token1，drop 仅 1 条但 reward 仍两段）。

### 8.3 settle / sweep 入库（对应 R7/R6/R22）

- `settleGame`：`RewardInfoList` 首通奖按层另发（幂等标记 `outer.towers[*].reward[]`），隐藏 tally 按本期 `items` 剩余额度截断后入库并从 `dnExt` 清除——两条路径不共用额度；周期清理记录不占本期额度。
- `sweepGame`：需当前派驻周期区域、普通/应急各自的无助战纪录达到 `SweepOpenOrdinaryLayer` / `SweepOpenDifficultLayer`，开放时间取 `SweepStartTime`，固定消耗请求所列的 2 张 `EXTERMINATION_AGENT` 实例并校验余量与期限。只扫到对应模式已清层数，逐层累加 `DisplayDropInfo` 后按奖励周期额度入库；周期清理记录奖与任务报酬 tally 分开发放。
- 额度耗尽后 sweep 仍成功但实发 0（`from==to`），与参考实现「区间由库存算」外观一致。
- 派驻周期任务随 `seasonInfos` 当前周期 id 轮换；对 `replicatedTowers`，绑定该区域的 `TowerSettlePass` 任务按历史 best 自动完成，周期清理记录领取继续使用该塔 `best/hardBest` 和清空后的 `reward[]`。

### 8.4 仍不确定 / 有意保留

- **周期假设**：4 期一循环、16 日 04:00 换期及周期清理记录在派驻周期刷新时重置，与 PRTS 页面 r434086（2026-10-04）及内容包字段对齐；极端离线跨过多个派驻周期的记录边界仍未通过客户端样本确认。
- `unlockLevelId` 和 `unlockModuleNumRequirement` 仍由客户端终端解锁流程控制，本服务端没有独立的 `/tower` 解锁端点校验。
- `curseCards` 记录关卡相关的失控导能元件及 trap id。战斗效果由客户端作战模拟执行，服务端只保存 battleFinish 上报的 trap 展示数据，不重演战斗效果。
- 旧档尚无 `dnExt.tower.noAssistRecords` 时，以官服 `canSweep/canSweepHard` 解锁位回退历史纪录；新纪录按普通/应急模式分别保存。
- `battleStart` 已返回 `DefaultStartBattleResponse` 字段并把 battleId 写入 pending 凭证/WAL；`battleFinish.offer/show` 仍恒空，客户端是否消费仍待真机抓包确认。
- 验证口径：真实存档 + 冻结 1760000000 + 125 项断言（详细清单见 `docs/perf/2026-11-04-m2-building-sync.md` 第一百零六切片）。

---

附：本文件依据的参考实现文件清单：`app/game/modules/tower/{routes,tower,tower-game,tower-reward,tower-settle,tower.schema,public}.ts`、`app/game/kernel/{playerdata,player-status,battle-model}.ts`、`kernel/http/common.ts`、`app/game/kernel/inventory*.ts`、`app/core/utils/{crypt,delta,random,time}.ts`、`app/game/app.ts`、`app/game/excel/types-playerdata.ts`、`data/excel/climb_tower_table.json`；客户端 `reference/com.hypergryph.arknights_2.7.71.cs`；仓库 `docs/data/{01-tables,02b-save-shape,03-protocol}.md`、`docs/design.md`、`crates/dtnext-{contract,data,rules}`。
