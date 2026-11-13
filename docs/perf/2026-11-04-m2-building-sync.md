# M2 building 模块：sync + 生产累计 + 制造结算 + 被动结算 + 干员派驻 + 批量换班 + 换配方 + 建造房间实测

> **测试策略（2026-11-05 起）：本项目不写自动化测试；本文历史章节里的测试文件路径、通过计数与 smoke 记录
> 均为当时的历史材料，已随测试全量移除，只作归档参考。**

日期：2026-11-04（M1 三门槛达成后的第一个 M2 端点）
关联：docs/design.md:508（building/sync 命中缓存 ≤300µs）、docs/data/03-protocol.md:82

## 契约与语义

- `POST /building/sync`，请求 `BuildingSyncRequest = Record<string, never>`（空对象），
  响应 `BuildingSyncResponse = PlayerDeltaResponse + { ts }`（`playerDataDelta.modified.building` 为完整 building）。
- 参考实现 DoctorateTs `app/game/modules/building/routes.ts:148-167`：每次响应都把**完整 building**
  放进 `modified.building`，并强制带 `event.building`（客户端据此渲染房间倒计时 completeWorkTime 并调度下一次 sync；
  只给增量会导致客户端无限重试）。
- 本项目实现：按需物化玩家 → 写 WAL（OP_BUILDING_SYNC=3，重放幂等）→ tick 时间线 → 用强制 delta
  API 拼 `{"ts":N,"playerDataDelta":{"modified":{"building":<完整分区>,"event":{"building":T}},"deleted":{}}}`
  → 按 (ts, version) 缓存 identity/gzip。

## 时间线 tick（crates/dtnext-shard/src/building.rs）

- 第一切片只维护"下一次该在什么时候 sync"的字段；第二切片加入制造站生产累计（见下节）：
  - MANUFACTURE：有配方时先累计生产、再按实际进度重算倒计时；无配方数据时退回
    "剩余时间保持不变"（`ts + (cwt - lastUpdateTime)`，`remainSolutionCnt<=0` 置 -1）。
  - TRADING 按 `ts + ceil((maxPoint-processPoint)/speed)`；MEETING/HIRE 置下一个 04:00/16:00（UTC+8）。
  - `event.building = min(下一个 04:00/16:00, 最小未来 completeWorkTime)`。
- 同一 ts 重复请求是幂等的（tick 无变化 → 状态字节不变 → 缓存命中）。

## 单次响应

| 指标 | 值 |
| --- | --- |
| identity 响应 | 190,949 B（真实存档 building 分区 190,842 B） |
| gzip 响应 | 27,869 B（14.6%） |
| `modified.building` | 完整分区：chars=312、rooms 12 类、8 个 completeWorkTime |
| `event.building` | 1,760,000,600（= min(下一个重置边界, 最近未来事件)） |
| 首次请求（含物化 + tick + gzip） | 54-55 ms（debug 构建，smoke 实测） |
| 缓存命中 | identity 0-1 ms；重复 gzip 请求字节级一致 |

## 500 活跃玩家混合负载（release）

- 脚本：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-multi.ps1 -Mix config/bench-m2-mixed.json`
  （release 服务端 dev 模式、4 分片、真实 1.32MB 种子、500 uid 轮转、64 连接、预热 5s 计时 10s）。
- 混合比例：syncData 50% / **buildingSync 30%** / syncStatus 20%，全部带 `Accept-Encoding: gzip`。
- 结果：

| 端点 | rps | p50 | p90 | p99 | max |
| --- | ---: | ---: | ---: | ---: | ---: |
| 总混合 | 46,435 | - | - | - | - |
| syncData | 23,219 | 1.41 ms | 2.22 ms | **3.46 ms** | 19.25 ms |
| buildingSync | 13,931 | 1.15 ms | 1.86 ms | **3.01 ms** | 18.21 ms |
| syncStatus | 9,285 | 1.05 ms | 1.79 ms | 2.99 ms | 18.43 ms |

- 失败 0；warmup 5s 内 199,371 请求（约 39.9k rps）已把 500 个玩家的 building 分区全部物化并缓存。
- 门槛：syncData p99 ≤ 20 ms、buildingSync p99 ≤ 20 ms（scripts/bench-multi.ps1 双门槛）。

## 第二切片：制造站生产累计（crates/dtnext-rules/src/manufacture.rs）

- 语义对齐 DoctorateTs `building/logic/manufacture.ts` 的 `_accrueManufacture`：
  - 有效速度 = `1 + room.buff.speed`（不是 capacity）；`processPoint += elapsed × 速度`；
  - `produced = min(floor(processPoint / costPoint), remainSolutionCnt)`，`processPoint -= produced × costPoint`，
    `remainSolutionCnt -= produced`，`outputSolutionCnt += produced`，`lastUpdateTime = ts`；
  - 只累计**不结算**：产物留在 `outputSolutionCnt`，客户端调结算端点时才入包（后续切片）。
- 配方来自内容包 `building_data.ManufactFormulas`（14 条，字段 FormulaId/ItemId/Count/CostPoint/Costs）；
  `load_manufact_formulas` 在分片启动时载入，缺包/缺表时返回空表并退回旧行为。真实配方 "4"（赤金）：
  costPoint=4320、count=1、buff.speed=0.78 → 有效 1.78 点/秒。
- 真实存档 slot_25 在 TS=1,760,000,000：elapsed=22,271,074s → processPoint≈39.65M →
  `produced=min(9177, 73)=73` → remain=0、outputSolutionCnt=99、completeWorkTime=-1、
  余料 processPoint=39,329,990.42（**参考实现同样只扣被钳制的 73 份成本**，余料很大是正确行为）。
- 增量推进实测（同一玩家连续 sync）：+100s 时不产出、倒计时 733s；再 +3600s 后产 2 份
  （remain 71、output 28、余料 784.7、倒计时 1987s）。
- 测试：`crates/dtnext-shard/tests/building_accrual.rs` 4 个（计划耗尽、增量倒计时、无配方旧行为、同 ts 幂等）；
  全仓 `cargo test --workspace` = **74 passed / 0 failed**。

## 第二切片后的单次响应与负载

| 指标 | 值 |
| --- | --- |
| identity 响应 | 190,938 B（比第一切片少 11B：制造站数字变短） |
| gzip 响应 | 27,871 B（14.6%） |
| 缓存命中 | identity 0-1 ms；重复 gzip 请求字节级一致 |
| 500 玩家混合负载 | 总 49,547 rps；buildingSync 14,865 rps / p99 3.11 ms；syncData p99 3.55 ms；失败 0 |

- 每次新 ts 的 building/sync 都会推进制造站并刷新 `lastUpdateTime`，因此 (ts, version) 缓存按设计失效、
  需要重新编码完整 building（190KB）；p99 与第一切片相当（3.11ms vs 3.01ms），未出现回归。

## 尚未做（M2 后续切片）

- 其余房间交互端点（buildRoom/upgradeRoom/completeUpgradeRoom/degradeRoom/batchChangeWorkChar/batchRestChar/
  accelerateOrder/deliveryOrder/settleSale/changeManufactureSolution/clue 系列等，总共 64 个 building POST 端点，见
  docs/data/03-protocol.md:58）；`/building/assignChar` 已在第五切片实现。
- 线索（clue）结算；发电站 buff 技能解析（labor.buffSpeed 重算）；宿舍心情互换与换班后 changeScale 重算。
- 缓存 key 目前是 (ts, version)；事件驱动的失效（如生产完成）要等结算接入。
- 生产累计依赖房间自维护的 lastUpdateTime（存档里的 saveTime/tailTime 是相对值，不可用）；信任客户端回写的 time 字段。

## 第三切片：制造站结算（/building/settleManufacture）

- 契约：`POST /building/settleManufacture`，请求 `SettleManufactureRequest = { roomSlotIdList?: string[], supplement?: number }`，
  响应 `SettleManufactureResponse = PlayerDeltaResponse + { supplement: number }`（无 ts；supplement = 请求列表长度）。
- 参考实现 DoctorateTs `building/logic/manufacture.ts:95-233`（settleManufacture + _settleManufactureInternal）。
- 实现（`crates/dtnext-rules/src/manufacture.rs::settle_manufacture`）：
  - 先 `accrue_manufacture` 把到 ts 的产出累计进来；收获数 = accrue 后的 `outputSolutionCnt`（含存档里未结算的旧产出）；
  - 按配方 `itemId × count × 份数` 入包；costs 里 GOLD 扣 `status.gold`、其余扣 `inventory`；
  - 余额不足 → `affordable = min(floor(have/per))` 部分结算：回退超出部分的产出、`remain += 未结算份数`、只扣结算部分成本；
    完全不足 → 回退全部产出、`remain += 份数`、本轮不扣成本；
  - 收尾：`remain > 0` → 保留配方继续生产（清 output/processPoint、lastUpdateTime=ts）；
    计划耗尽且免费配方（costs 全 <=0）且 supplement > 0 → `remain = min(99, max(0, 收获数))` 继续生产；
    否则停止（state=0、formulaId=""、cwt=-1、remain/output/processPoint 归零）。
  - 请求解析：空 body / null / `{}` → `roomSlotIdList=[]`、supplement=0；非法 JSON 或字段类型不对 → 400
    `{"status":1,"msg":"请求体格式错误","code":"BAD_REQUEST"}`；未知 slotId 跳过但仍计入 supplement。
  - 响应固定 identity（小响应不 gzip，即使带 Accept-Encoding: gzip）；delta 只带真正变化的路径。
  - WAL：OP_SETTLE_MANUFACTURE=4，payload `{"roomSlotIdList","supplement"}`，重放 = 同一份规则代码（先 accrue 再结算）。
- 真实存档验证（TS=1,760,000,000）：slot_25（配方 4 赤金、免材料）先 sync 后 `outputSolutionCnt=26+73=99`：
  - `supplement:0` → 响应 delta 含 state=0/formulaId=""/outputSolutionCnt=0/processPoint=0，inventory.3003 2140→**2239**；
  - `supplement:1` → remainSolutionCnt=**99**、outputSolutionCnt=0、processPoint=0，state 保持 1、formulaId 仍 "4"。
- 测试：`crates/dtnext-rules/tests/settle.rs` 7 个（合成）、`crates/dtnext-shard/tests/settle_flow.rs` 4 个（真实存档 +
  WAL 重放恢复）、`crates/dtnext-net/tests/settle_http.rs` 4 个（HTTP 契约）；全仓 `cargo test --workspace` = **89 passed / 0 failed**。
- 冒烟：`scripts/smoke-building.ps1` 两跑 SMOKE-BUILDING OK（startup 407-427 ms）：gzip identity 190,938B → wire 27,871B
  （67-74 ms）、缓存字节一致、chars=312；settle 段 stop/refill/契约（identity 无 ts、`{}`→0、非法 JSON 400、
  `["slot_25","bogus_slot"]`→2）/401 全部通过。
- 未做性能专项：settle 是低频交互端点（客户端点"收获"），当前复用 building 分区编码路径（delta 只写脏路径），
  smoke 下响应 < 1KB、无 gzip；后续若压测需要可在 bench 混入 settle 权重。


## 第四切片：被动结算（充能 / 心情 AP / 信赖）

语义对齐 DoctorateTs `app/game/modules/building/logic/accrue.ts`（`_advanceBuilding` 的被动项管线）：

- **充能**（`_recoverLabor`，:213-232）：`rate = LaborRecoverTime / (1 + max(0, labor.buffSpeed))`，
  `gain = floor(elapsed / rate)`，`value = min(value + gain, maxValue)`；只有真的恢复（gain>0）才写
  `lastUpdateTime`（封顶时也消费掉这段时间，避免下次重复计算）；
- **心情 AP**（`_accrueCharAp`，:931-952）：遍历 `building.chars`，`ap += elapsed × changeScale`，
  clamp 到 **[0, 8,640,000]**；`lastApAddTime` 无论有没有增量都推进到 ts（参考实现同语义，便于后续换房间时算增量）；
- **信赖 favor**（`_accrueFavor`，:1013-1044）：目标 = `building.roomSlots[].charInstIds` + `building.assist`
  （去重、>0，真实存档 48 人），`perSec = max(BasicFavorPerDay/24, 1) / 3600`，写
  `troop.chars[instId].favorPoint` 与 `troop.charGroup[charId].favorPoint`（**不封顶**，参考 `_addFavor`）；
- 常数从内容包 `building_data` 根记录（`clz_Torappu_BuildingData`）读取：真实值 `LaborRecoverTime=360`、
  `BasicFavorPerDay=720`；缺包/缺表退回内置默认（同值）。新增 `dtnext-data::Package::root_record` 读 FBO 根记录。
- 执行顺序 labor → AP → favor，放在房间倒计时刷新之前（对齐 `_advanceBuilding`）。
  刻意偏离参考实现：不重算 `labor.buffSpeed`（需要发电站干员 buff 技能解析，留后续切片）；
  `lastApAddTime`/`lastFavorAddTime` 写整数秒（参考写浮点毫秒秒），换取确定性回放。
- 被动项直接走普通脏路径（building / troop / event），building/sync 的强制 delta 自动带上，无需新增 forced 路径。

真实存档（`D:\develop\DoctorateTs\data\user\databases\1.json`，TS=1,760,000,000）验证：

- labor 已满（value=maxValue=225，buffSpeed=0.6）：理论 elapsed 恢复 61,864 点被钳到 0，但 `lastUpdateTime` 推进到 ts；
- building.chars 共 312 人：changeScale=0 → 276 人（宿舍，ap 均为 8,640,000，clamp 后不变）；405 → 12 人（宿舍，
  同样已满）；负值 → 24 人（工作站，ap=1,713,960，按 elapsed×负速度归零）；首 sync 后 ap_advanced=312、ap_recovered=0；
- 信赖目标 48 人（48 个 roomSlots 各 1 人 + assist 5，去重后 48，全部有 building.chars 条目；41 人有 charGroup）；
  首 sync 只写基准（无 troop delta），第二次 +3600s 后 `favorPoint`/`charGroup` 各 +30
  （25570 → 25600）。
- 测试：`dtnext-rules/src/accrue.rs` 11 个单测（默认常数、真实包常数、按速率恢复、buffSpeed 加速、封顶、无增量不动状态、
  AP 累加/clamp/上限、未来基线跳过、信赖写 troop 两处、自定义每日量）；
  `crates/dtnext-shard/tests/passive_accrual.rs` 4 个（首 sync 只写基线、二次 sync favor/charGroup +30 且 AP clamp、
  router 响应带被动 delta、两玩家独立）；全仓 `cargo test --workspace` = **104 passed / 0 failed**。

## 第四切片后的单次响应与负载

| 指标 | 值 |
| --- | --- |
| identity 响应 | 193,017 B（第三切片 190,938 B；被动结算把 labor/AP/信赖基线写进 building+event，+2,079 B） |
| gzip 响应 | 27,915 B（14.5%） |
| 缓存命中 | identity 0-1 ms；重复 gzip 请求字节级一致 |
| 500 玩家混合负载（冻结时钟 = 缓存命中口径） | 总 **59,558 rps**；syncData 29,782 rps / p99 **2.88 ms**；buildingSync 17,867 rps / p99 **2.51 ms**；失败 0 |
| 500 玩家 1Hz building/sync（实时时钟） | p50 3.28 ms / p99 **7.40 ms**（单请求延迟，CPU 约 1.75 核） |
| 500 玩家 1Hz building+status + 1% syncData（1000 req/s，实时） | 4 分片 p99 38.2 ms；8 分片 p99 **21.5 ms**；syncData p99 22-28 ms |
| smoke-building | startup 338-354 ms；identity 193,017 B → wire 27,915 B（57-60 ms）；settle/passive 断言全过 |

- 冻结时钟负载不触发第四切片逻辑：`frozen_time=1700000000` 早于存档时间戳（1737728926），elapsed 为负，
  被动结算全部提前返回；因此该口径仍是"缓存命中"测量，不能反映每秒推进的成本。
- 实时时钟口径用 `scripts/bench-multi.ps1 -RealTime -Rate 1000 -Mix config/bench-m2-realtime.json`：不写 frozen_time，
  1000 req/s 限速（500 玩家每玩家每秒 1 次 building/sync + 1 次 syncStatus + 偶发 syncData）。该口径只输出 INFO，不套门槛。

## 实时时钟下的成本拆解（临时 instrumentation 实测）

| 阶段 | 耗时 | 说明 |
| --- | ---: | --- |
| building 分区首次解析 | 2.8-4.1 ms | 190,842 B → 槽树（每玩家一次性；LRU 淘汰后重进会再付） |
| troop 分区首次解析 | 3.0 ms | 196,986 B（信赖写入 `troop.chars`）；真实存档 312 干员 |
| 被动结算（稳态） | 1.5-2 ms | AP 循环 312 人 0.8-1.3 ms + 信赖 48 人 0.4-0.7 ms + 充能 <20 µs |
| 房间倒计时刷新 | 0.25-0.34 ms | 48 个 roomSlots（MANUFACTURE accrue + TRADING/MEETING/HIRE cwt） |
| delta 编码（含强制完整 building） | 0.8-1.4 ms | 响应 193-197 KB identity（building 全量 + troop 脏路径 + event） |
| gzip | 0.3-0.5 ms | 197 KB → 约 30.4 KB |
| **每玩家每秒合计** | **约 3.5 ms** | 每 tick 都要重编码 190 KB building（倒计时/基线/event 每秒都变） |

- 结论：实时口径的容量单位是"玩家 × 每秒 tick 数"，单分片线程约 285 玩家 @1Hz（3.5 ms/人/秒），
  与分片数线性扩展；500 玩家 1Hz 只需约 2 个分片线程。冻结口径的 59.5k rps 是缓存命中吞吐，两者不要混用。
- 后续优化方向：跳过无变化 baseline 的写入（276 个 changeScale=0 干员的 lastApAddTime）、
  按分区缓存编码结果、事件驱动失效替代每秒全量重编码（生产完成时才需要完整 building）。

## 第五切片：干员派驻（/building/assignChar）

第一个房间交互端点（客户端点击派驻触发，不是轮询），因此不进入吞吐门槛口径，只记录单次成本与响应形状。

- 契约：`POST /building/assignChar`，请求 `{ roomSlotId: string, charInstIdList: number[] }`；
  响应 `{"playerDataDelta":{...}}`（**无 ts**、固定 identity、不 gzip）。delta 只带变化路径，
  例如 `modified.building.roomSlots.slot_15.charInstIds = [11,22,-1]`（111 B）；幂等重派返回
  `{"playerDataDelta":{"modified":{},"deleted":{}}}`（48 B）。
- 参考实现 DoctorateTs `building/logic/chars.ts:660-745`：清目标干员的旧房间 → 写目标列表 → TRAINING 同步
  trainer/trainee（state=3、targetSkill=-1、speed=1）；容量取 `building_data.Rooms[roomId].Phases[level-1].MaxStationedNum`
  （真实值 MANUFACTURE L3=3、DORMITORY L5=5、CONTROL L5=5）。
- 业务拒绝（未知槽 / 超编 / 训练锁）返回 200 + 空 delta 且不写状态；malformed body 400。WAL 先写
  OP_ASSIGN_CHAR=5（payload `{roomSlotId,charInstIdList}`）再改状态，崩溃后重放同一逻辑。
- 单次实测（release、真实存档、frozen_time=1,760,000,000、同机回环）：

| 指标 | 值 |
| --- | --- |
| 响应体（真实变更） | 111 B identity（路径级 delta，无 gzip） |
| 响应体（同值重派） | 48 B identity（空 modified） |
| 客户端总耗时 p50 / p99 | 6.81 ms / 14.56 ms（`Invoke-WebRequest`，同脚本 GET server_time 基线 5.46 ms） |
| 净服务端成本（总耗时 − HTTP 客户端基线） | 约 1.5 ms/次（含 48 槽扫描、状态改动、WAL 追加+flush、delta 编码） |
| 200 次连续派驻（交替两个 3 元组，耗时含 PowerShell 客户端开销） | 单连接 141 req/s（客户端限制，不是服务端上限） |

- 成本构成解读：assign 要扫描 48 个 roomSlots 把目标干员从旧槽清掉（跳过目标槽保证幂等），
  并对 TRAINING 房写 trainer/trainee；这部分是 O(房间数) 的槽树遍历，与 building/sync 的 O(312 干员 AP) 不同量级。
  单次约 1.5 ms 主要来自 WAL 追加 flush 与 building 分区编码（若该玩家 building 分区尚未被 sync 解析过，
  首派约有 3-4 ms 的一次性解析成本，与 building/sync 相同）。
- 未做：宿舍心情互换（`_applyDormMoodExchange`）、换班后 `changeScale` 重算（依赖 buff 系统）、
  `building.chars[].roomSlotId`（参考实现也不维护，保持兼容）。
## 第六切片：批量换班（/building/batchChangeWorkChar）

第二个房间交互端点。与 assignChar 同一族（客户端点击触发，不进入吞吐门槛口径），但它是**唯一一个"官方给我们不同的请求形状"的端点**：
官方客户端每次点击"换班"按钮发出的是**空体**，而不是带房间/干员列表的请求，因此语义必须由服务端推断。

- 契约：`POST /building/batchChangeWorkChar`，请求可为空（`{}` / 空 body，即全局自动换班）、
  或 `{ roomSlotId|slotId, charInstIdList|charInstIds|list }`（指定房间/指定排班）。
  响应 **202 Accepted**（参考实现 `routes.ts:276-281` 用 202，不是 200）+ `{"playerDataDelta":{...}}`（无 ts、不 gzip）。
- 语义（参考 `building/logic/chars.ts:848` 与 `_pickHighestApPreset` `144-...`）：
  - 全局自动：遍历所有 roomSlots，对有 `building.rooms[roomType][slot].presetQueue` 的房间，选"平均心情比例"最高的预设组；
    心情比例 = 组内 `clamp(ap/8,640,000,0,1)` 的平均值（参考实现比较平均值而非总和，否则人多组恒胜）；
  - 组排除规则：含 TRAINING 训练位干员（trainer/trainee）的组、含涣散（ap<=0，缺记录者不算涣散）干员的组；平手取队列靠前的组；
  - 显式请求：只清/写指定房间；每个目标房间先把目标干员从其它房间清成 -1，再整体写入（顺序语义：后处理房间可能再清之前写入的干员）；
  - 换班后参考实现调 `_recomputeCharScales` 并按变更数 pushMessage——本切片都不做（buff 系统、push 队列未实现）。
- 真实存档确定性结果（新 uid，`test_data` 的 `1.json`）：12 个房间有 presetQueue，空体自动换班后

| 房间 | 换班前 | 换班后 | 说明 |
| --- | --- | --- | --- |
| slot_15 MANUFACTURE | [141,11,22] 心情 1,713,960 | **[284,140,289]** | 第二组满心情 → 平均比例更高 |
| slot_23 HIRE | [240] 心情 4,592,840 | **[79]** 满心情 | 单人间换人 |
| slot_36 MEETING | [213,160] | **[213,160]** | 第二组含 TRAINING 的 253 → 训练锁排除，保持原组 |
| slot_34 CONTROL | [170,307,190,128,278] | **[170,190,128,278,307]** | 顺序按队列重排（成员相同，仅位置变化 → changedCount 计入） |
| slot_13 TRAINING | [129,253] | **[129,253]** | 训练室无 presetQueue，不动 |

- 行为验证：`dtnext-rules` 内置 7 个单测（显式清人 + 逐位计数、平均心情比例选组、训练/涣散组排除、空体顺序轮换、未知槽、幂等、无队列跳过）；
  `crates/dtnext-shard/tests/batch_change_work_char.rs` 5 个（真实存档空体结果、跨房间移动、幂等空 delta、未知槽、崩溃后 WAL 重放两次换班）；
  `crates/dtnext-net/tests/batch_change_http.rs` 4 个（202 + delta、显式 delta、6 种畸形 body 400、401）。
- 单次实测（release 未单独构建，此处为 **debug** 二进制、真实存档、frozen_time=1,760,000,000、同机回环，
  `System.Net.Http.HttpClient` 单连接，frank 新 uid）：

| 请求 | p50 | p99 | 响应体 |
| --- | ---: | ---: | --- |
| GET /general/v1/server_time（HTTP 客户端基线） | 1.40 ms | — | — |
| 显式换班（交替把 11 派进/派出 dorm slot_3，100 次） | **1.15 ms** | 5.29 ms | 111 B 路径 delta |
| 空体全局换班（30 次，状态已稳定） | **4.32 ms** | 5.04 ms | 48 B 空 delta |

- 解读：显式请求只碰两个房间，成本与 assignChar 相同量级；空体要遍历 48 个 roomSlots 并对 12 个有队列的房间
  逐组比较心情（读 building 分区槽树、O(房间数+队列组)），debug 下 p50 约 4.3 ms，release 会显著更低且不在吞吐门槛口径内。
  状态稳定时换班是幂等的（第二次空体返回空 delta，与 smoke 的断言一致）。
- WAL 记 `OP_BATCH_CHANGE_WORK_CHAR=6`（payload 为请求原样，重放时重新选组，因此选组必须确定性——
  这也是本实现房间按键名排序的原因）。
- 未做：`pushMessage("buildingBatchChangeWorkChar")`、`_recomputeCharScales`、`usePresetQueue`/队列编辑端点。

## 第七切片：更换制造方案（/building/changeManufactureSolution）

第三个房间交互端点：把制造站从当前配方切到目标配方，切换前先把旧配方已产出结算掉。

- 契约：`POST /building/changeManufactureSolution`，请求 `BuildingChangeManufactRequest`
  `{ roomSlotId: string, targetFormulaId: string, solutionCount: number }`（strict-object，三字段必填）；
  响应 **HTTP 200** + `{"change":false,"playerDataDelta":{...}}`（参考实现 `routes.ts:395-403` 用
  `res.send({change, ...player.delta})`，抓包里 `change` 恒 false）、无 ts、identity 不 gzip。
  客户端类名省略了 Solution（`BuildingChangeManufactRequest`），启发式类型映射匹配不到 → 类型映射的手工覆盖通道
  `contracts/type-overrides.json` 补这一条（confidence=manual-override）。
- 语义（参考 `building/logic/manufacture.ts:242-276 changeManufactureSolution`）：
  1. 未知 roomSlotId → no-op（200 + 空 delta）；
  2. 目标配方不在 `building_data.ManufactFormulas`（参考实现是"未解锁"）→ no-op：**不结算、不切换**；
  3. 否则 `accrue_manufacture` 到 now → 用 settle 内部逻辑把 `outputSolutionCnt` 结算入包（扣材料/金币）；
  4. 切到目标配方从头累计：`state=1`、`formulaId=target`、`lastUpdateTime=now`、`completeWorkTime=-1`、
     `remainSolutionCnt=min(99, max(0, solutionCount))`、`outputSolutionCnt=0`、`processPoint=0`。
- 真实存档 slot_25（旧配方 4 号 → 3003 赤金，4320 点/份；目标 1 号 → 2001，2700 点/份）在 TS=1,760,000,000：

| 项 | 切换前 | 切换后 |
| --- | --- | --- |
| formulaId | "4" | **"1"** |
| remainSolutionCnt / outputSolutionCnt | 73 / 26（+ accrue 后 99 待结算） | **40 / 0** |
| processPoint / completeWorkTime | 2838.7 / 1737729759 | **0.0 / -1** |
| lastUpdateTime | 1737728926 | **1,760,000,000** |
| inventory.3003 | 2140 | **2239**（+99 份已结算） |
| 响应体（identity） | — | 269 B（首次，含 inventory 改动）；后续切换 152 B |

- 行为验证：`crates/dtnext-rules/tests/change_solution.rs` 6 个（先结算再重置、未知房间、未知配方、solutionCount 钳制 [0,99]、
  停机房间切换、付费配方材料不足只结算可承担部分）；`crates/dtnext-shard/tests/change_solution.rs` 4 个（真实存档切配方 + 99 份入包、
  同配方也先结算再重置、no-op 空 delta、drop 模拟 kill -9 后 WAL 重放）；`crates/dtnext-net/tests/change_solution_http.rs` 4 个
  （200 + change/delta、no-op 空 delta、6 种畸形 body 400、401）；`dtnext-contract` +2（手工覆盖标记、端点接线/必填字段）。
- 单次实测（**debug** 二进制、真实存档、frozen_time=1,760,000,000、同机回环，`System.Net.Http.HttpClient` 单连接，
  frank 新 uid，交替在 1 号/4 号配方之间切换 100 次——状态稳定后每次只改 formulaId/remain 两个字段）：

| 请求 | p50 | p99 | 响应体 |
| --- | ---: | ---: | --- |
| GET /general/v1/server_time（HTTP 客户端基线） | 0.97-1.24 ms | — | — |
| POST /building/changeManufactureSolution（交替切换 100 次） | **0.61-0.66 ms** | 11.7-12.7 ms（单次 GC/调度抖动） | 63 B（空 delta）/ 152 B（路径 delta） |

- 解读：稳态切换只写 `building.rooms.MANUFACTURE.<slot>` 的 2 个路径，成本低于 assignChar（不需要扫全部 roomSlots）；
  首次切换还要结算 99 份（写 inventory + building），响应 269 B。该端点由客户端点击触发，不进入吞吐门槛口径。
- WAL 记 `OP_CHANGE_MANUFACTURE_SOLUTION=7`（payload `{roomSlotId,targetFormulaId,solutionCount}`，ts=请求 now，
  重放=重放同一 accrue+结算+切换；未知房间/配方在重放时同样 no-op）。
- 偏离参考：不校验配方解锁状态（参考实现读玩家解锁数据，本项目暂用配方表存在性代替）。

## 第八切片：建造房间（/building/buildRoom）

第四个房间交互端点，也是第一个"会扣资源"的房间端点：按内容包相位做解锁/成本/电力三重校验，通过后扣材料与劳动力并启动建造计时。

- 契约：POST /building/buildRoom，请求 BuildingBuildRoomRequest { roomSlotId: string, roomId: string }（strict-object，两字段必填）；
  响应 HTTP 200 + {"playerDataDelta":{...}}（参考实现 routes.ts:206-211 用 res.send(player.delta)）、无 ts、identity 不 gzip。
- 校验顺序（参考 building/logic/construction.ts:138-174，任一失败 = 200 + 空 delta 且不写状态）：
  1. 槽位存在；2. 房间类型在内容包 building_data.Rooms 里；3. 解锁条件（Phase.UnlockCondId → RoomUnlockConds[condId].Number[*]，
  Type 是 RoomType 位标志：FUNCTIONAL 统计非电梯/走廊且 level≥Level 的功能房间数，否则该类型最大等级≥Level）；
  4. 成本（BuildCost.Items：GOLD 比 status.gold、其余比 inventory；Labor 比 building.status.labor.value）；
  5. 电力（余额 − 原房间耗电 + 新房间耗电 ≥ 0；余额 = 全部已建房间相位电量求和，POWER 正其余负）。
- 通过后：扣材料/金币/劳动力（labor 钳到 0）、slot.state=1（建造中）、roomId、level=1、维护 building.maxLevelReached、
  slot.completeConstructTime = now + max(1, Time)（内容包 Time 全 0 ⇒ now+1），building.rooms[roomId][slotId] 缺失时补 {state:1}。
- 内容包 L1 相位实测：POWER +60 电、MANUFACTURE/DORMITORY/MEETING/HIRE/TRADING/WORKSHOP −10、CONTROL/ELEVATOR/CORRIDOR/PRIVATE/RECYCLE 0；
  建造成本 3131×1 + labor 10（TRAINING 3131×2）。
- 受限于真实存档的满配状态（48/48 槽、电力余额恰为 0、inventory.3131=0）：默认玩家任何建造都会被成本校验拒绝；
  补材料后"同槽位重建同类型房间"电力不变可以成功。TS=1,760,000,000 时 slot_25 重建 MANUFACTURE：

| 项 | 重建前 | 重建后 |
| --- | --- | --- |
| roomSlots.slot_25.state / level | 2 / 3 | **1 / 1** |
| completeConstructTime | 1737729759 | **1,760,000,001** |
| inventory.3131 / building.status.labor.value | 5 / 225 | **4 / 215** |
| building.maxLevelReached.MANUFACTURE | 缺失 | **1** |
| 响应体（identity） | — | 116-118 B（路径 delta） |

- 行为验证：crates/dtnext-rules/src/construction.rs 内置 8 个单测（位标志、真实内容包相位、空槽建造扣成本+计时+maxLevelReached+delta、
  未知槽/未知房间、材料不足、电力不足、解锁不满足、同槽位重建保持电力）；crates/dtnext-shard/tests/build_room.rs 5 个
  （无材料空 delta、补材料后重建 + syncData 一致、电力不足空 delta、未知槽、drop 模拟 kill -9 后 WAL 重放不重复扣费）；
  crates/dtnext-net/tests/build_room_http.rs 4 个（200 路径 delta/无 gzip、无材料空 delta、4 种畸形 body 400、401）。
- 单次实测（**debug** 二进制、frozen_time=1,760,000,000、同机回环，System.Net.Http.HttpClient 单连接、新 uid）：

| 请求 | p50 | p99 | 响应体 |
| --- | ---: | ---: | --- |
| GET /general/v1/server_time（HTTP 客户端基线） | 1.08-1.24 ms | — | — |
| POST /building/buildRoom（真实存档，成本拒绝路径，200 次） | **1.00 ms** | 1.39 ms | 48 B（空 delta） |
| POST /building/buildRoom（碳材料 500 的种子，重建成功路径，20 次） | **1.31 ms** | 2.03 ms | 116-118 B（路径 delta） |

- 解读：拒绝路径只读 building 分区槽树（48 槽 + 成本/电力求和）不写状态；成功路径多一次 WAL 追加 + 4 个字段写入与 delta 编码，
  增量约 0.3 ms。该端点由客户端点击触发，不进入吞吐门槛口径。
- WAL 记 OP_BUILD_ROOM=8（payload {roomSlotId,roomId}，ts=请求 now，重放 = 按同一状态重新过校验并扣成本——成本不会重复扣）。
- 偏离参考：HasRoom 任务事件只记日志（无任务系统）、旧房间类型在 rooms[oldRoomId] 下的条目不清除（参考也不清除）、
  building.chars[].roomSlotId 不维护（同参考）、不校验 MaxCount。实现备注：新房间对象逐字段写——PlayerState::set_value 传 Object
  会按不透明 Raw 落盘，之后子树读不进来。

## 第九切片：房间生命周期（/building/upgradeRoom + completeUpgradeRoom + degradeRoom）

第五到第八切片把"派驻/换班/换配方/建造"接上了；本切片补完房间等级的三条边：升级、建造完成、降级。

### 契约

| 端点 | 请求 | 响应 | 状态码 |
| --- | --- | --- | --- |
| `POST /building/upgradeRoom` | `BuildingUpgradeRoomRequest { roomSlotId: string, targetLevel: int }`（strict-object，两字段必填） | `{"playerDataDelta":{...}}`（路径 delta、无 ts、identity） | 200 |
| `POST /building/completeUpgradeRoom` | 服务端**不读请求体**（客户端类 `BuildingUpgradeCompleteRoomRequest` 有字段，参考实现用 `z.object({})`） | 同上 + 强制 `event.building` | **202** |
| `POST /building/degradeRoom` | `BuildingDegradeRoomRequest { roomSlotId: string, targetLevel?: int }` | 同上（客户端类型有 `payback`，参考实现不返回） | 200 |

`/building/completeUpgradeRoom` 的客户端类名是 `BuildingUpgradeCompleteRoom*`（路径词序 completa/upgrade 与类名相反），
启发式类型映射不命中，因此 `contracts/type-overrides.json` 增加了第 2 条手工覆盖（confidence=manual-override）。

### 语义（对齐 DoctorateTs building/logic/construction.ts:327-353 / :362-372 / :382-399）

- upgradeRoom：未知槽位 → 无房间 →（target 钳到 `[1, phases.length]` 后）已达当前等级 → 相位缺失 → 解锁条件不满足
  → 成本不足 → 电力不足；任一失败 = 200 + 空 delta、不写状态。通过后扣材料/金币/劳动力、`level=target`、`state=1`、
  维护 `building.maxLevelReached[roomId]`；**不写 completeConstructTime**（参考实现也不写，所以下一次 complete 会立即完成）。
- completeUpgradeRoom：遍历所有 roomSlots，`state==1 && completeConstructTime<=now` → `state=2`；随后无条件把
  `event.building` 刷到下一个本地 04:00/16:00 边界（`dtnext-rules::reset::next_daily_boundary`，本轮从
  `dtnext-shard/src/building.rs` 抽出来做单一来源，building tick 行为不变）。
- degradeRoom：无房间/level<=1 → `AtMinLevel`；`canLevelDown` 为假 → `NotDegradable`（FlatBuffers 省略默认值 ⇒
  CONTROL/WORKSHOP/MEETING/HIRE/TRAINING/ELEVATOR/CORRIDOR 不可降级）；仅当降级**增加**耗电时校验电力余额；通过后
  `level-=1`、`state=2`，不返还材料。
- 解锁条件的实现修正：`RoomUnlockConds[condId].Number[*]` 的 `Type` 是 `RoomType` 位标志且实测会出现多类组合
  （CONTROL#2 = 11902 = 除中枢/电梯/走廊/私室/回收间之外的全体），原来的"类型精确等于某 flag"判定会误判；改为
  `count(满足 (room_type_flag(roomId) & Type) != 0 && level >= Level) >= Count`。`FUNCTIONAL=3710` 天然排除上述房间，不再特判。

### 真实存档验证（D:\develop\DoctorateTs\data\user\databases\1.json，TS=1,760,000,000）

满配布局：48/48 槽、电力余额恰为 0、MANUFACTURE 成本 3133×5、labor 120。

| 操作 | 结果 |
| --- | --- |
| upgradeRoom slot_25 → 3（已满级） | 200 + 空 modified（`AlreadyMaxLevel`），状态不变 |
| upgradeRoom slot_99 → 2 | 200 + 空 modified（未知槽位） |
| completeUpgradeRoom `{}` | 202，`modified.event.building = 1,760,040,000`（本地 16:53:20 → 次日 04:00） |
| degradeRoom slot_34（CONTROL） | 200 + 空 modified（`NotDegradable`） |
| degradeRoom DORMITORY slot_28 5→4 | 200，`level=4`（耗电 −65→−45，省电所以通过），不返回 payback |
| degradeRoom POWER slot_26 3→2 | 200 + 空 modified（供电 −270→−130，余额会变负） |
| upgradeRoom slot_25 2→3（种子：宿舍降到 1 级腾电 + 3133×5 + labor 120） | 200，`level=3/state=1`、inventory.3133 5→0、labor 225→105、maxLevelReached.MANUFACTURE=3 |

### 测试

- `crates/dtnext-rules/src/construction.rs` `mod lifecycle_tests`：10 个（真实内容包 maxLevel/canLevelDown、升级扣成本 + state=1 +
  不改倒计时、target 钳制、无空间/无房间、解锁与材料拒绝、电力拒绝、到点完成 + event 刷新、同 ts 幂等、降级减级 +
  保护房间、电力不足拒绝降级）。
- `crates/dtnext-shard/tests/room_lifecycle.rs`：5 个（真实存档 + 内容包；升级扣费与 delta 路径、满级空 delta、
  complete 只推进到点槽位、CONTROL 拒绝 / DORMITORY 成功 / POWER 电力拒绝、drop 模拟 kill -9 后 WAL 重放升级+完成+降级）。
- `crates/dtnext-net/tests/room_lifecycle_http.rs`：5 个（200 + 路径 delta 无 gzip、complete 202 + event、degrade 无 payback、
  7 种畸形 body 400（complete 空体仍 202）、三端点 401）。
- `dtnext-contract` 28 个契约测试（含 completeUpgradeRoom 手工覆盖标记、三端点接线与必填字段/空体语义）。

### 单次实测（debug 二进制、frozen_time=1,760,000,000、单连接 HttpClient、fd 单分片）

种子：`"tmp/save-lifecycle.json"` = 真实存档 + slot_25 降到 2 级 + 一间宿舍降到 1 级（腾出 55 电）+ inventory.3133=5000 + labor 500,000。
每个循环：upgrade 2→3（成功）→ upgrade 2/3（满级拒绝）→ complete（202）→ degrade 3→2（成功）。

| 请求 | n | p50 | p90 | p99 | 响应体 |
| --- | ---: | ---: | ---: | ---: | --- |
| GET /general/v1/server_time（HTTP 基线） | — | 1.28 ms | — | — | — |
| POST /building/upgradeRoom（2→3 成功） | 30 | **1.44 ms** | 2.39 ms | 48.26 ms* | 168-204 B（路径 delta） |
| POST /building/upgradeRoom（满级拒绝） | 30 | 1.11 ms | 1.48 ms | 1.59 ms | 48 B（空 delta） |
| POST /building/completeUpgradeRoom（202） | 30 | 1.20 ms | 1.65 ms | 1.79 ms | 空/event delta |
| POST /building/degradeRoom（3→2 成功） | 30 | 1.05 ms | 1.51 ms | 1.82 ms | 路径 delta |

\* 首个升级样本 48ms：该玩家第一次被物化（building 分区 190KB 惰性解析 + WAL 打开），后续样本稳定在 1-2ms。
拒绝路径只读 building 槽树（48 槽 + 成本/电力求和）不写状态；成功路径多一次 WAL 追加 + 4 个字段写入 + delta 编码。
三条端点都由客户端点击触发，不进入吞吐门槛口径。

### WAL 与偏离

- WAL：`OP_UPGRADE_ROOM=9`（payload `{roomSlotId,targetLevel}`）、`OP_COMPLETE_UPGRADE_ROOM=10`（payload 空、ts=请求 now）、
  `OP_DEGRADE_ROOM=11`（payload `{roomSlotId}`）；重放按同一状态重过校验（成本不会重复扣，降级不会扣两次）。
- 偏离参考：不实现 `IAlertResponse` 的 alert 列表、degradeRoom 不返回 payback、upgrade 不写 completeConstructTime（同参考）；
  房间遍历按键名排序（回放确定性）。

## 第十切片：批量休息（/building/batchRestChar）

第九切片补完了房间等级，本切片回到"人"：官方客户端的休息按钮（把心情耗尽的干员从岗位撤下、自动塞进宿舍）。

### 契约

| 端点 | 请求 | 响应 | 状态码 |
| --- | --- | --- | --- |
| `POST /building/batchRestChar` | `BuildingBatchChangeRestCharRequest` **无任何字段**（官方空体）；本项目兼容 `charInstIdList|charInstIds|list`（i64-list，optional-object） | `{"playerDataDelta":{...}}`（路径 delta、无 ts、identity） | **200** |

注意与 `/building/batchChangeWorkChar` 的区别：那条是 **202 Accepted**，这条是 **200**（参考实现 `res.send(player.delta)`）。
路径 `batchRestChar` 与客户端类名 `BuildingBatchChangeRestChar*` 中间差一个 Change，启发式类型映射不命中，
`contracts/type-overrides.json` 增加第 3 条手工覆盖（confidence=manual-override，evidence 记录词形差异）。

### 语义（对齐 DoctorateTs building/logic/chars.ts:914-944 / :956-1002）

1. **显式清岗**：列表里 >0 的 instId 从**所有**房间的 `charInstIds` 位置换成 -1（同一干员占多个位置会多次计数）；
   有变化才写回整个数组，未知 id 忽略。空列表 / 缺字段 = 只做第 2 步。
2. **自动补宿舍**（`_fillDormEmptySlots`）：候选 = `building.chars` 里**不在任何房间**且 `ap<=0`（缺省按 0）的干员，按 instId 升序；
   宿舍按 **(床位数降序, 槽位名升序)** 依次填：空床（<=0）直接入住——**即使宿舍锁定**；占床且宿舍未锁
   （`building.presetQueues[slotId].locked != true`）且床主心情满（>= 8,640,000）→ 让位替换。
3. 参考实现末尾的 `_recomputeCharScales`（心情档位重算）与 `pushMessage('buildingBatchRestChar')` 未实现：前者依赖 buff 系统，
   后者本项目还没有 push 队列；都记在 `room.rs` 的偏离里。

### 真实存档验证（D:\develop\DoctorateTs\data\user\databases\1.json，TS=1,760,000,000）

| 观察 | 值 |
| --- | --- |
| `building.chars` | 312 个，只有 43 个被房间占用 |
| 未占用且 `ap<=0` 的干员 | **0 个**（未上阵干员基本满心情 8,640,000） |
| 宿舍槽位 | slot_28 [27,79,263,46,53]、slot_20 [205,279,289,135,19]、slot_9 [-1,32,121,-1,-1]、slot_3 全空 |
| `presetQueues` | 存档里不存在（旧存档惰性初始化）⇒ 全部宿舍视为未锁 |

| 操作 | 结果 |
| --- | --- |
| `{"charInstIdList":[11]}` | 200，`slot_15 [141,11,22] → [141,-1,22]`，syncData 一致 |
| `{}`（真实存档） | 200，逐字节 `{"playerDataDelta":{"modified":{},"deleted":{}}}`（没有可补的干员，也没有可让位的空床） |
| `{}`（种子：某空闲干员 ap=0 + slot_20 锁 + 0 号床空出） | 200，slot_20 → `[<候选>,279,289,135,19]`（锁宿舍只填空床，不赶人） |
| `{}`（种子：某空闲干员 ap=0，不锁） | 200，slot_20 0 号床的满心情干员被换成候选（让位语义） |

### 测试

- `crates/dtnext-rules/src/room.rs` `mod rest_tests`：7 个（显式清岗 + 自动补床、锁宿舍只填空床、空体只补床、
  重复请求幂等、床位数多的宿舍优先、无候选 no-op、未知 id 忽略）。
- `crates/dtnext-shard/tests/batch_rest_char.rs`：5 个（真实存档 + 内容包；显式清岗 delta + syncData、真实存档空体空 delta、
  锁宿舍只填空床、未锁宿舍满心情让位、drop 模拟 kill -9 后 WAL 重放）。
- `crates/dtnext-net/tests/batch_rest_http.rs`：4 个（200 + 路径 delta 无 gzip、空体 200 空 delta、5 种畸形 body 400、401）。
- `dtnext-contract` 30 个契约测试（含 batchRestChar 手工覆盖标记、optional-object 空体/别名/元素类型拒绝）。

### 单次实测

smoke `rest` 段（debug、frozen_time=1,760,000,000、单连接）：首个请求 54-117 ms（两次独立运行；该 uid 第一次物化，
building+chars 惰性解析），随后的 syncData 2-27 ms；identity 响应 111 B（路径 delta）、空体 no-op 响应 48 B。
批量休息是点击触发端点，不进吞吐门槛口径。

### WAL 与偏离

- WAL：`OP_BATCH_REST_CHAR=12`（payload `{charInstIdList}`），重放 = 在同一状态上重跑同一函数（幂等：清岗再清为 no-op，
  补床时占位与心情已变，最多再补剩余空床）。
- 偏离：不实现 `_recomputeCharScales`、不发 pushMessage；宿舍排序用 (长度降序, 槽位名升序) 而非参考的 JS 对象插入序（回放确定性）。

## 第十一切片：使用推荐预设队列（/building/useOnePresetQueue）

第十切片把「人」从岗位上撤下来，本切片把「人」按预设队列换上去——官方排班界面的"使用预设"按钮。

### 契约

| 端点 | 请求 | 响应 | 状态码 |
| --- | --- | --- | --- |
| `POST /building/useOnePresetQueue` | CS `BuildingUsePresetQueueRequest { slotId: string, index: int }`（参考实现忽略 index）；本项目 optional-object + `slot_id`（别名 `slotId|roomSlotId`） | `{"playerDataDelta":{...}}`（路径 delta、无 ts、identity） | **202** |

客户端服务码 `BUILDING_USE_PRESET_QUEUE` 的路径是 `/building/useOnePresetQueue`，CS 类名却是
`BuildingUsePresetQueue*`（少了 One）⇒ `contracts/type-overrides.json` 第 4 条手工覆盖（confidence=manual-override）。

### 语义（对齐 DoctorateTs building/logic/misc.ts:178 + logic/chars.ts:800）

- 在该房间 `presetQueue` 里挑**平均心情比例**最高的一组：排除含训练位干员（TRAINING 的 trainer/trainee）的组、
  排除含涣散干员（`ap <= 0`）的组、平手取先出现组（与第六切片 `/building/batchChangeWorkChar` 共用同一个 picker）；
- 把这组干员从**其它**房间的 `charInstIds` 置 -1，然后整体写入目标房间（同值写入不产生脏路径）；
- slotId 缺失 / 未知槽位 / 房间没有 `presetQueue` / 队列为空 → 202 + 空 delta；
- 参考实现末尾的 `_recomputeCharScales` 未实现（buff 系统依赖，见模块文档）。

### 真实存档验证（TS=1,760,000,000）

| 操作 | 结果 |
| --- | --- |
| `{"slotId":"slot_34"}` | 202，slot_34 CONTROL `[170,307,190,128,278]` → `[170,190,128,278,307]`（唯一预设组） |
| `{"slotId":"slot_36"}` | 202 + 空 modified：两组 `[[213,160],[197,253]]` 中第二组含 TRAINING trainee 253 被排除，剩下那组与当前相同 |
| `{}`（无 slotId） | 202 + 空 modified |
| `{"slotId":"slot_99"}` | 202 + 空 modified（未知槽位） |
| drop 模拟 kill -9 后重建 | syncData 仍是 `[170,190,128,278,307]`（WAL op=13 重放且幂等） |

### 测试

- `crates/dtnext-rules/src/room.rs` `mod preset_tests`：4 个（挑平均心情比例最高组、训练位/涣散组排除、
  未知槽位与空队列 no-op、同组再应用幂等）。
- `crates/dtnext-shard/tests/use_preset_queue.rs`：4 个（真实存档 + 内容包；slot_34 重排 + delta、slot_36 训练位排除后空 delta、
  未知槽位/无队列空 delta、drop 模拟 kill -9 后 WAL 重放）。
- `crates/dtnext-net/tests/use_preset_queue_http.rs`：4 个（202 + 路径 delta 无 gzip、空 body 空 delta、4 种畸形 body 400、401）。
- `dtnext-contract` 32 个契约测试（含 useOnePresetQueue 手工覆盖标记、空体/别名解析）。

### 单次实测（debug 二进制、frozen_time=1,760,000,000、单连接 HttpClient、单分片）

| 请求 | n | p50 | p90 | p99 | 备注 |
| --- | ---: | ---: | ---: | ---: | --- |
| GET /general/v1/server_time（基线） | — | 0.94 ms | — | — | — |
| 首次 useOnePresetQueue（玩家首次物化） | 1 | 43.8 ms | — | — | building/roomSlots/chars 惰性解析 + WAL 打开；响应 122 B |
| useOnePresetQueue 同组再应用（no-op delta） | 30 | **1.06 ms** | 1.54 ms | 1.65 ms | 挑组 + 48 槽清位扫描 + 同值写入不标脏 |
| useOnePresetQueue 无 presetQueue 的槽位 | 30 | 0.70 ms | 1.04 ms | 2.93 ms | 提前返回 |

### WAL 与偏离

- WAL：`OP_USE_ONE_PRESET_QUEUE=13`（payload `{slotId}`），重放 = 在同一状态上重挑并应用（幂等：同组再应用无脏路径）。
- 偏离：不实现 `_recomputeCharScales`；index 字段被忽略（参考实现同样忽略，自动挑组）。

## 第十二切片：预设队列增删改

### 契约

| 项 | 值 |
| --- | --- |
| 路径 | `POST /building/addPresetQueue`、`/building/deletePresetQueue`、`/building/editPresetQueue` |
| 客户端类 | `BuildingAddPresetQueueRequest{slotId}`、`BuildingDeletePresetQueueRequest{slotId,index}`、`BuildingEditPresetQueueRequest{slotId,index,queue:List<int>}`（三条都是 **exact** 类型映射，无需手工覆盖） |
| 请求体 | optional-object：`slot_id`（别名 `slotId|roomSlotId`）、`index`、`queue`（别名 `queue|charInstIdList`） |
| 响应 | **200** + `{"playerDataDelta":{...}}`（identity、无 ts；参考实现 routes.ts:553/561/569 用 `res.send`） |
| WAL | `OP_ADD_PRESET_QUEUE=14`（`{slotId,charInstIdList?}`）、`OP_DELETE_PRESET_QUEUE=15`（`{slotId,index?}`）、`OP_EDIT_PRESET_QUEUE=16`（`{slotId,index?,queue}`），重放幂等 |

### 语义（对齐 DoctorateTs `building/logic/misc.ts:79/:103/:123`）

- 槽位不存在、`roomSlots[slot].roomId` 为空、`rooms[roomType][slotId]` 对象缺失 ⇒ no-op（参考 `_roomPresetQueue` 返回 null，不会顺手创建房间对象）。
- add：把当前排班（`roomSlots[slot].charInstIds`）整组追加；请求体带 `charInstIdList` 时用它。
- delete / edit：默认 `index = 0`，越界 no-op；edit 缺 `queue` 直接返回。
- 同值写入不标脏（`changed=false`），重复 edit 同一组得到空 delta。
- 官方线格式 `room.presetQueue` 只有干员组数组，**没有名称/锁定**；参考实现的 `building.presetQueues[slot].name/locked`（换名 / 锁定预设队列）是私服扩展，本切片不实现；`_recomputeCharScales` 同样未实现。

### 真实存档验证（`D:\develop\DoctorateTs\data\user\databases\1.json`，TS=1,760,000,000）

| 操作 | 结果 |
| --- | --- |
| 初始 | slot_34 CONTROL `presetQueue=[[170,190,128,278,307]]`、排班 `[170,307,190,128,278]` |
| add `{"slotId":"slot_34","charInstIdList":[11,22,-1,-1,-1]}` | 200 + delta（presetQueue 两组）→ 第二组 `[11,22,-1,-1,-1]` |
| edit `{"slotId":"slot_34","index":1,"queue":[5,6,-1,-1,-1]}` | 200 + delta → 第二组变 `[5,6,-1,-1,-1]` |
| delete `{"roomSlotId":"slot_34","index":1}`（别名） | 200 + delta → 回到一组 `[[170,190,128,278,307]]` |
| add 空体 `{}` / edit 缺 queue / 越界 delete(index=9) | 200 + 空 modified（no-op） |
| add `[]` / `{"slotId":5}`、delete `{"index":"x"}`、edit `{"queue":"x"}` | 400 `BAD_REQUEST` |
| drop 模拟 kill -9 后重建 | syncData 一致（WAL op=14/15/16 重放且幂等） |

### 测试

- `crates/dtnext-rules/src/room.rs` `mod preset_crud_tests`：7 个（add 追加当前排班、add 显式列表给缺失队列建组、未建造/未知槽 no-op 且不标脏、delete 默认/指定下标、越界 delete、edit 覆盖/缺 queue/越界、同值 edit 不标脏）。
- `crates/dtnext-shard/tests/preset_queue_crud.rs`：5 个（真实存档 + 内容包；add 追加当前排班 + syncData、delete/edit 下标语义与越界空 delta、同值 edit 空 delta、drop 模拟 kill -9 后 WAL 重放、两玩家互不影响）。
- `crates/dtnext-net/tests/preset_queue_crud_http.rs`：4 个（200 + delta 无 gzip 且无 ts、空体/别名/缺 queue/同值空 delta、6 种畸形 body 400、三端点 401）。
- `dtnext-contract` 33 个契约测试（新增预设队列 CRUD 端点接线与解析断言）。

### 单次实测（debug 二进制、frozen_time=1,760,000,000、单连接 HttpClient、单分片、uid judy）

| 请求 | n | p50 | p90 | p99 | 备注 |
| --- | ---: | ---: | ---: | ---: | --- |
| GET /general/v1/server_time（基线） | — | 0.97 ms | — | — | — |
| 首次 editPresetQueue（玩家首次物化） | 1 | 44.1 ms | — | — | 惰性分区解析 + WAL 打开 |
| editPresetQueue（真改状态，A/B 两组交替） | 25 | **0.62 ms** | 0.92 ms | 1.05 ms | 只写 building 分区一条路径 |
| addPresetQueue + deletePresetQueue 一对 | 25 | **1.25 ms** | 1.54 ms | 1.99 ms | 两次 WAL flush + 两次 delta |
| deletePresetQueue 越界 no-op | 25 | 0.57 ms | 0.77 ms | 0.99 ms | 提前返回 |

## B 切片：心情档位引擎（changeScale 重算）

### 契约与语义

- 端点无变化；这是规则引擎切片：`assignChar` / `batchChangeWorkChar` / `batchRestChar` /
  `useOnePresetQueue` 在改完排班后调用 `recompute_char_scales(state, package)`，
  把 `building.chars[instId].changeScale`（心情 raw AP/秒）重算到正确值。
- 数据源：`building_data.Chars[charId].BuffChar[].BuffData[]{BuffId, Cond{Level, Phase}}`
  + `building_data.Buffs[buffId]{RoomType(位标志), Description}`，无硬编码干员表。
- 公式（点/小时 → raw AP/秒，×100）：
  - 宿舍：`1.5 + 0.1×level + comfort×0.0004 + 中枢宿舍加成`（L5/comfort 5000 → 400；中枢 +0.05 点/时 → 405）
  - 输出房：`-65 + 头数减免(制造/贸易 2 人 +5、3 人 +10) + 房间级减免 - 技能消耗`
  - 其它（中枢/训练/走道…）：0
  - 涣散（`ap <= 0`）：技能失效

### oracle：真实存档逐值复现

| 项目 | 值 |
| --- | --- |
| `building.chars` 条目 | 312 |
| 在岗干员 | 43 |
| 重算后 **changed** | **0** |
| 宿舍 `changeScale` | 405 × 12（L5、comfort 5000、中枢 +0.05） |
| 制造 3 人房 | -55（其中 char_446_aroma 技能消耗 +0.25 → -80） |
| 贸易 3 人房 | -55；slot_14 -30（`trade_ord_spd&cost` 消耗 -0.25） |
| 发电 | -65；slot_7 -13（技能减免） |
| 中枢 / 训练 | 0 |

与参考实现的偏离：参考 `_workBaseScale` 用 -55 再叠加头数减免（3 人 → -45），
官方存档实际是 -55，只有「基础 -65 + 减免 +10」能同时解释 -55/-80/-30/-13，故按实测口径实现。

### 成本（release，真实存档，`cargo run --release -p dtnext-rules --example mood_bench`）

| 阶段 | 优化前 | 优化后 |
| --- | --- | --- |
| 首次（含 building/roomSlots/troop 分区解析） | 6.020 ms | 6.020 ms（加宿舍作用域后 6.904 ms） |
| 稳态 | 2.889 ms/op | **0.149 ms/op**（加宿舍作用域后 0.156 ms/op） |

优化前每轮克隆 `building.chars` / `troop.chars` 整棵子树，且每名在岗干员解析两次技能行；
改为状态层新增的 `get_str` / `object_keys` 路径级读取 + 每人在岗只解析一次后，
稳态下降约 19×。首次成本与玩家物化（190KB building 分区解析）合并支付，不额外叠加。

### 测试

- `crates/dtnext-rules/tests/mood.rs` 6 个：oracle 逐值（changed=0）、无内容包不覆盖、
  在岗/未进驻档位、宿舍等级/氛围/中枢加成、涣散失效、真实描述文本解析器。
- `crates/dtnext-shard/tests/mood_scale.rs` 3 个：派驻宿舍后 delta 带 `changeScale=405`、
  休息后离岗干员归 0、崩溃（drop）后 WAL 重放仍一致。
- 全仓 **275 passed / 0 failed / 54 suites**（含宿舍作用域切片）。

### 未实现

宿舍技能作用域细分（all/self/single/shared）、控制中枢心情恢复与「其他设施恢复」、
加工站配方级心情修正（apCost）、宿舍「患难之交」(`dorm_exchangeAp`) 心情互换。

## B 第二切片：宿舍技能作用域与线格式投影

### 语义（参考实现 `dorm-special.ts` + `logic/chars.ts#_recomputeCharScales`）

宿舍恢复 = 结构基础 + 中枢宿舍全局 + 四种作用域技能，单位统一为点/小时（1 点/时 = 100 raw AP/秒）：

| 作用域 | buffId 前缀 | 受益者 | 叠加 |
| --- | --- | --- | --- |
| all | 其余 `dorm_*`（`dorm_rec_all*`、`dorm_powToRecAll`、`dorm_hireToRecAll`…） | 宿舍全员 | 同种（去 `[xxx]` 后缀）取最高后求和 |
| self | `dorm_rec_oneself*`、`dorm_rec_single&oneself` 第二值 | 仅施放者 | 同种取最高 |
| single | `dorm_rec_single*`（含 `_power`）、`&oneself` 第一值 | 除施放者外心情最低且未满的一名 | 不同组求和 |
| shared | `dorm_rec_all&single*` | 总量均分给心情未满成员 | 同种取最高后均分 |

- 宿舍是休息语境：涣散（ap ≤ 0）干员的宿舍技能仍生效（其他房间失效）。
- 资源点行（`<$cc.bd_…>` 且描述无「恢复」，如 `dorm_bd_num`）不是恢复技能，跳过。
- 计数型技能（`dorm_rec_all&profession` 每名行医、`&tired` 低心情额外档）只取描述首个 vup 值，
  计数/条件部分未建模（记录在模块文档偏离清单）。

### 线格式投影（`rooms.DORMITORY[slotId].buff.apCost`）

官方由服务端下发；真实存档 4 个宿舍均为 `{all: 5, single: {target: null, value: 0}, self: {}, exclude: {}}`：

- `all` = 房间级技能修正 + 中枢宿舍全局（**不含**结构基础 1.5+0.1×级+氛围）→ 该存档 = 中枢 +0.05 × 100 = 5；
- `single.target` = 单体恢复目标 instId（无则 JSON null）、`single.value` = 单体恢复量；
- `self`/`exclude`/`point` 本实现不投影。

本实现重算时按上述形状回写，实测：真实存档 4 个宿舍被逐值复现（`all=5`、`single={null,0}`）；
把投影改成脏值（999/123）后重算会回到官方值。

### 验证与成本

- `crates/dtnext-rules/tests/mood.rs` 9 个：在原有 6 个基础上新增宿舍作用域分发
  （amiya all/0.15、hibisc single/0.55、kroos self/0.7、beagle single&oneself 0.2+0.4、coldst shared/0.8，
  含单体目标选择与均分）、buffId 分类与双数值拆分、真实存档投影回写对拍。
- 成本（release、真实存档）：稳态 0.149 → **0.156 ms/op**（+5%），首次 6.02 → 6.90 ms
  （多解析 dorm 成员的 `building.chars.ap` 与投影字段，仍在玩家物化一次性成本内）。

## B 第三切片：控制中枢心情投影

### 契约与语义

端点无变化，仍属规则引擎：`recompute_char_scales` 在宿舍投影之后追加一次中枢投影，
把 `rooms.CONTROL[slotId].buff` 写成官方形状（官方存档由服务端下发）。数据源全部来自内容包：

- `building_data.Buffs[control_mp_*]` 的 `Description`：`control_mp_cost` 基础 +0.05；`&faction` 系列按
  「每个 <派系> 干员」计数；`control_mp_expand_double`（其他设施 +0.1、魔王进驻再 +0.1）；
  `control_mp_lonely`（部分设施 +0.1）；`control_dorm_rec`（宿舍全员恢复 +0.05，同种取最高）。
- 派系标签解析：`<$cc.g.sp>` → 异格（`IsSpChar`）、`<$cc.g.X>` → `GroupId`、`<$cc.tag.X>` → `TeamId`、
  `<$cc.nation.X>` → `NationId`，干员数据取 `character_table.Characters`。
- 同组（去 `[xxx]` 后缀）取最高档后：**`global.apCost` = 各持有者最大值**，
  **逐干员 `apCost.<instId>` = 各持有者之和**；其他设施 `apCost` 取「其他设施/部分设施」两路较高者。

### 官方存档对拍（`1.json` 的 `building.rooms.CONTROL.slot_34.buff`）

| 字段 | 官方值 | 推导 |
| --- | --- | --- |
| `global.apCost` | 25 | 3 名 `control_mp_cost&faction[900]` 持有者（kroos2/hbisc2/lava2）× 中枢 5 名异格 × 0.05 = 0.25 点/时 → 25（取持有者最大） |
| `apCost.128/170/190/278/307` | 75 | 同一来源按持有者叠加 3 × 0.25 = 0.75 → 75 |
| `manufacture/trading/meeting/hire/power.apCost` | 10 | wisdel `control_mp_expand_double` +0.1（中枢无魔王 → 不加成） |
| `dormitory.recover` | 5 | reed2 `control_dorm_rec` +0.05 |

`changeScale` 不含这部分（官方存档中枢 5 名成员仍是 0），因此 oracle 的 `changed = 0` 不受影响。

### 成本（release、真实存档、`mood_bench`）

| 切片 | 首次 | 稳态 |
| --- | --- | --- |
| 第一切片（changeScale） | 6.02 ms | 0.149 ms/op |
| 第二切片（宿舍作用域 + 投影） | 6.90 ms | 0.156 ms/op |
| 第三切片（中枢投影） | **7.44 ms** | **0.176 ms/op** |

中枢投影每轮多写 12 个字段（`global` 1 + 逐干员 5 + 设施 5 + 宿舍 1），每个都先读后比再写，
故稳态 +13%；仍在每玩家每秒约 1 次的 building/sync 预算内（房间 tick 之外的成本）。

### 测试

- `crates/dtnext-rules/tests/mood.rs` 11 个：在原有 9 个基础上新增
  `control_projection_matches_official_save`（真实存档 25/75/10/5 逐值）、
  `control_projection_counts_factions_and_mowang_bonus`（合成中枢：1 名 lgd 持有者 × 2 名 lgd → `global=10`、
  逐干员 `apCost=10`；wisdel → `manufacture.apCost=10`）。夹具曾用 char_102_texas 当龙门近卫局（实际属
  企鹅物流，`GroupId=penguin`），实测 `character_table` 里 `GroupId=lgd` 的是 char_010_chen /
  char_1044_hsgma2 / char_136_hsguma / char_308_swire，已换成星熊。
- 全仓 **277 passed / 0 failed / 54 suites**（提交前实测）；SMOKE-BUILDING OK（identity 193,017B → wire 27,915B，
  既有断言全部不变，中枢投影不改变 `changeScale` 与 `building/sync` 响应体大小）。

### 未实现

中枢生产系数（`manufacture.speed/sSpeed`、`training.speed` 仍写 0）、
`control_mp_*` 的资源点家族（人间烟火 `&bd1..3`、`&bd_up`）、加工站配方级 apCost 通道、
宿舍「患难之交」(`dorm_exchangeAp`) 心情互换、宿舍计数型技能额外档位。

## B 第四切片：控制中枢生产系数投影

### 语义

第三切片已把中枢的心情恢复投影到 `rooms.CONTROL[slotId].buff`；本切片补同一条线格式里的**生产系数**
（官方由服务端算好下发，客户端据此显示各设施加成）：

| 字段 | 目标 | 来源 buffId 前缀 |
| --- | --- | --- |
| `manufacture.speed` | 制造站生产力 | `control_prod_` / `control_token_prod_` / `control_bd_spd` |
| `trading.speed` | 贸易站订单效率 | `control_tra_` / `control_token_tra_` |
| `meeting.speedUp` | 会客室线索搜集 | `control_meeting` / `control_upMeeting` |
| `training.speed` | 训练室专精速度 | `control_train_spd` |
单位是**小数比例**（与房间 `buff.speed` 同口径：真实存档制造 0.78、贸易 0.78、人力 0.45、训练 0.65），
即「所有制造站生产力 +2%」→ `0.02`。叠加口径：同种效果（buffId 去 `[xxx]` 后缀）取最高，跨技能求和。

条件技能（描述解析，不依赖客户端代码）：

| 条件形态 | 计数范围 | 例 |
| --- | --- | --- |
| `当与<派系>干员进驻控制中枢一起工作时` | 中枢内其他成员（持有者自身同派系不算） | hsgma2 `control_token_prod_spd3`（与龙门近卫局同驻 +3%） |
| `每个进驻在<房间>的<派系>干员` | 该房间内的派系人数 | gnosis `control_tra_limit&spd`（谢拉格） |
| `每个存在 N 名<派系>干员的贸易站` | 达标的贸易站槽位数 | svash2 `control_tra_limit&spd3`（3 名谢拉格 +10%） |
| `基建内每有 N 名<派系>干员` | 全部在岗派系人数，可带「最多 +X%」上限 | varkis `control_meeting&mp_cost`（米诺斯） |
| 无条件「所有…」 | 直接取数值 | kalts `control_prod_spd`（制造 +2%） |

派系判定沿用第三切片的 `<$cc.g.sp>`（异格）/`<$cc.g.X>`（GroupId）/`<$cc.tag.X>`（TeamId）/`<$cc.nation.X>`
（NationId）→ `character_table.Characters`。资源点（热情值）倍率、阈值类条件（若/小于/指定干员入驻）与
`hire.spUp{base,up}`、`sSpeed`/`roomSpeed` 子字段仍未建模。
### 对拍与合成用例

- 真实存档：中枢 5 名成员（170/307/190/128/278）没有任何 `control_prod/tra/meeting/train` 技能，
  官方 buff 里四个字段都是 0；重算把「先改脏成 0.5」的四个字段写回 0，`changeScale` 与响应体积不变
  （identity 193,017B / wire 27,915B）。
- 合成用例（真实 charId + 真实内容包，`crates/dtnext-rules/tests/mood.rs`）：
  - kalts（制造 +2%，cond 1/2）/ amiya（贸易 +7%）/ lmlee（会客 +25%，cond 1/2）/ ascln（训练 +5%；其贸易 +7%
    与 amiya 同组取最高不叠加）→ `manufacture 0.02 / trading 0.07 / meeting.speedUp 0.25 / training.speed 0.05`；
  - hsgma2（`control_token_prod_spd3`：与龙门近卫局同驻中枢时制造 +3%）单独 → 0，与陈（`GroupId=lgd`）
    同驻 → `0.03`。这条用例抓到一个实现 bug：token 判定最初把持有者自身算进派系人数（hsgma2 自己就是 lgd），
    已改为排除自己；
  - svash2（`control_tra_limit&spd3`：每个存在 3 名谢拉格干员的贸易站 +10%）+ 2 名谢拉格 → 0，
    + 3 名（`char_172_svrash`/`char_198_blackd`/`char_199_yak`）→ `trading 0.10`。

### 成本（release、真实存档、`mood_bench`）

| 切片 | 首次 | 稳态 |
| --- | --- | --- |
| 第一切片（changeScale） | 6.02 ms | 0.149 ms/op |
| 第二切片（宿舍作用域） | 6.90 ms | 0.156 ms/op |
| 第三切片（中枢心情投影） | 7.44 ms | 0.176 ms/op |
| 第四切片（首版：重复读 `troop.chars`） | 12.03 ms | 0.396 ms/op |
| 第四切片（复用已读 charId 建在岗分布） | **5.55 ms** | **0.155 ms/op** |

条件技能需要「谁在哪个房间」的上下文：首版在换班热路径上又读了一遍 48 个槽位的 `charInstIds` 与
43 名在岗干员的 `troop.chars[].charId`，稳态翻倍到 0.396 ms；改为在上面的在岗干员事实循环里顺带存
`charId`、再用槽位成员表拼在岗分布后回到 0.155 ms。

### 测试

- `crates/dtnext-rules/tests/mood.rs` 14 个（新增 3 个：无条件技能四目标、token 条件「单独不算」、
  房间派系人数门槛；真实存档 oracle 增加「先改脏再回写 0」断言）。
- 全仓 **280 passed / 0 failed / 54 suites**；SMOKE / SMOKE-MULTI / SMOKE-RECOVERY /
  SMOKE-BUILDING 全绿（identity 193,017B、wire 27,915B 与切片前逐字节一致）。

## B 第五切片：宿舍「患难之交」与独占恢复

### 语义

| 项 | 内容 | 本端实现 |
| --- | --- | --- |
| `dorm_exchangeAp`（患难之交） | 「进驻宿舍时，如果自身为满心情，则与当前宿舍前一位进驻的干员互换心情」 | `assignChar` 换班后、重算档位前，从列表第 2 位起逐个检查；持有者满心情（`ap >= 8640000`，缺失按满）且前一位非空位时互换 `ap` |
| `dorm_recExcludeOther`（独占恢复） | 「自身心情每小时恢复 +2，同时无法获得其他来源提供的心情恢复效果」 | 该干员宿舍档位只取自身技能点数 → `200`，不叠加结构基础/氛围/中枢/其他宿舍技能 |

两条技能在当前内容包里**都只有 `char_300_phenxi`（菲亚梅塔）持有**，而真实存档里她没有进驻任何宿舍
（rank 未招募：`troop.chars` / `building.chars` 都没有她的条目），所以 oracle 结果不变（312 条目 `changed = 0`）。

### 与参考实现的偏离

参考实现 `_applyDormMoodExchange`（`logic/chars.ts:756`）的互换逻辑与本实现一致；但
`_recomputeCharScales` 对 `dorm_recExcludeOther` 走 `classifyDormBuff` 的默认分支（当作 `all`），
于是 +2 会加到全宿舍、且持有者自己仍叠加结构基础（L5 宿舍 → 605）。这与技能描述「自身恢复、无法获得其他来源」
矛盾，本实现改按描述语义：`split_dorm_buffs` 把该前缀拆成独立的 `exclude_self`，该干员的宿舍档位只取自身点数。

### 验证

- 规则层 3 个新测试（`crates/dtnext-rules/tests/mood.rs`）：互换发生（满心情者拿 1000、前一位拿满）、
  持有者非满心情时不互换、位置 0 无前一位时不互换；同时断言宿舍档位（菲亚梅塔 200、同宿舍常规成员 400）。
- 分片层 1 个新测试（`crates/dtnext-shard/tests/mood_scale.rs`）：真实存档注入菲亚梅塔条目 + 把宿舍在住干员
  心情改成 1000，`assignChar` 后 delta 直接带 `building.chars.<inst>.ap` 互换两条路径；drop 模拟 kill -9 后
  WAL 重放，`syncData` 仍是互换后的值（32 号 8,640,000、菲亚梅塔 1000）。
- 全仓 `cargo test --workspace`：**284 passed / 0 failed / 54 suites**（17 rules mood + 4 shard mood_scale）；
  SMOKE-BUILDING 等冒烟回归全部通过，identity 193,017B / wire 27,915B 不变。

## B 第六切片：加工站 buff 投影（`rooms.WORKSHOP[slotId].buff`）

### 语义（参考实现 `workshop-buff.ts`）

加工站的房间 buff 由进驻干员的 WORKSHOP 技能投影而来。技能行带 `Targets`（`F_BUILDING` / `F_EVOLVE` /
`F_SKILL` / `F_ASC`），投影时换算成 `W_*` 键；一条技能有多个目标时，各结构的 `type` 取第一个目标。

| 字段 | 来源子句 | 写入 |
| --- | --- | --- |
| `rate[W_*]` | 「副产品的产出概率 +X%」（子句内不含「每」） | 中性 1 乘 `1 + X/100` |
| `goldFree[W_*]` | 「减免龙门币消耗」 | 置 1（其余键保持中性 0） |
| `costForce {type,cost}` | 「心情消耗恒定为 X」 | 固定值 |
| `costDevide {type,limit,denominator}` | 「心情消耗为 N 以上的配方全部除以 X」 | 分档除数 |
| `cost {type,limit,reduction}` | 「心情消耗为 N 的配方全部 ±X」（无「以上」） | 分档减量 |
| `costRe {type,from,change}` | 「心情消耗为 N 以上的配方全部 ±X」 | 分档增量（±） |
| `recovery {type,pace,recover}` | 「每 N 次加工没有产出副产品」 | 恢复规则占位 |

中性结构与真实官方存档逐字段一致：`rate` 5 键全 1、`cost/costRe/costForce/costDevide/recovery` 空对象、
`frate []`、`goldFree {W_EVOLVE: 0}`、`fFix {asRarity: {}}`、`activeBonus {}`、
`apRate {all: {"2880000": 1}}`、`costFormula: null`——**参考实现的中性结构与官方存档不同**
（那里是 `goldFree {}`、`apRate {}`、`costFormula {formulaIds:[],reduction:0}`），本实现按官方线格式写。

未投影：`frate`、`fFix`、`activeBonus`、`costFormula`，以及条件/资源点/计数型家族
（`formula_dorm`、`formula_drop`、`&ext`、`formula_frost`、`formula_rub`、`formula_cost5`、`formula_cost&dorm`）。
加工站配方级心情结算（`apCost` 通道）与 `recovery` 的实际生效仍未做（加工站端点尚未实现）。

### 真实存档对拍

真实存档 `rooms.WORKSHOP` 只有 slot_32（L3、`charInstIds: [-1]`、生产状态 `state: 2`），官方 buff 就是中性结构。
全量重算（`apply_workshop_projection`）后 **changed = 0**：写回值与官方值逐字段相同，再跑一次仍 0。

### 合成用例（真实内容包，真实 charId）

| 干员 | 技能 | 投影结果 |
| --- | --- | --- |
| char_003_kalts | `workshop_proc_probability[040]` 任意材料 +70% | `rate` 四个 `W_*` = 1.7，`all` 保持 1 |
| char_311_mudrok | `workshop_formula_cost4[000]` 恒定 2（F_EVOLVE） | `costForce {W_EVOLVE, 2}` |
| char_248_mgllan | `workshop_formula_cost[000]` 4 以上 -2（四类目标） | `costRe {W_BUILDING, 4, -2}` |
| char_421_crow | `workshop_formula_cost3[000]` 技巧概要 2 -1 | `cost {W_SKILL, 2, 1}` |
| char_4067_lolxh | `workshop_formula_lolxh[000]` 4 以上除以 4 | `costDevide {W_BUILDING, 4, 4}` |
| char_293_thorns | `workshop_formula_recovery[000]` 每 2 次无产出恢复 | `recovery {W_BUILDING, 2, 0}` |
| char_423_blemsh | `workshop_formula_free[000]` 减免龙门币（F_EVOLVE） | `goldFree {W_EVOLVE: 1}` |
| char_2014_nian | `workshop_formula_cost[010]`「相应配方全部 +2」 | 不投影（保持中性） |

### 验证

- `crates/dtnext-rules/tests/workshop.rs` 4 个：中性结构对拍（真实存档 changed=0、再跑仍 0）、
  派驻 kalts 后 rate 倍率、六类技能家族各自字段、未支持家族保持中性形状。
- `crates/dtnext-shard/tests/workshop_buff.rs` 1 个：初始 `syncData` 中性 → `assignChar [224]` 的 delta 带
  `building.rooms.WORKSHOP.slot_32.buff.rate` 四键 1.7、`all` 仍 1 → 撤下恢复 1 → 再派驻后 drop（崩溃语义）
  重建，WAL 重放后 `syncData` 仍是 1.7（投影由规则重算得到，不依赖快照推演）。
- 全仓 `cargo test --workspace`：**289 passed / 0 failed / 56 suites**；SMOKE-BUILDING 等冒烟全通过。
- 成本（`mood_bench`，release、真实存档）：首次 6.17 ms（首次解析 building/roomSlots/troop 分区）、
  稳态 **0.177 ms/次**（第五切片 0.156 ms → 加工站投影 +13%；每间加工站取进驻干员、解析其 WORKSHOP
  技能并逐字段比较，真实存档只有一间加工站，开销约 20 µs）。

## B 第七切片：宿舍条件/计数型技能

### 语义（building_data 描述解析）

官方宿舍技能里有一批「按基建状态动态变化」的加成，不能当固定值读。本切片把它们结构化为
`DormConditionKind`，值单位仍是点/小时（1 点/时 = 100 raw AP/秒，心情 1 点 = 360000 AP）：

| buffId 族 | 描述形态 | 计数/条件 | 实测（真实内容包） |
| --- | --- | --- | --- |
| `dorm_rec_all&profession` | 基建内每名<职业关键词>干员 +X（最多生效 N 名） | 子职业 id 计数（「行医」→ `wandermedic`） | 纯烬艾雅法拉持有：0.06/名、上限 4 |
| `dorm_rec_all&group` | 基建内每名<$cc.g.X>干员 +X（最多 N 名） | `character_table.GroupId` 计数（「岁」→ `sui`） | 余持有：0.06/名、上限 4 |
| `dorm_rec_all&tired` | 全员 +X；心情低于 N 点的成员再 +Y | 逐成员心情阈值（N×360000 AP） | 刺玫 0.15 + 18 点以下 0.1；撷英调香师 20 点以下 0.1 |
| `dorm_rec_all&unfull` | 全员 +X；每名心情未满成员 +Y | 宿舍内未满人数 | 波卜 0.2 + 0.01/人 |
| `dorm_rec_all&lv` | 全员 +X；当前宿舍每级 +Y | 宿舍等级 | 响石 0.15 + 0.02×级 |
| `dorm_powToRecAll` | 全员 +X；每间发电站 +Y | 已建 POWER 槽位数 | 流明 0.1（E2 变 0.15）+ 0.05/间 |

同种效果（buffId 去掉 `[xxx]` 后缀后的组名）按**折算后的总值取最高**：例如响石同时持有 `&lv[000]`（固定 0.15）
与 `&lv[100]`（0.15 + 0.02×级），L5 取 0.25 而不是 0.15+0.25；固定式与条件式同组时同理。
逐成员条件（`&tired`）只对满足心情阈值的成员生效，`buff.apCost.all` 线格式只投影与成员无关的部分。

### 合成验证（真实内容包，条件型需要 E2）

| 场景 | 期望档位 | 说明 |
| --- | --- | --- |
| agoat2（行医）单人宿舍 | 206 | 基础 L5 2.0 + 计数 1 名 0.06 |
| 同上 + 制造站 4 名行医 | 224 | 计数上限 4 名 → 0.24 |
| 余 + 年（2 名「岁」） | 212 | 阵营计数 0.12 |
| 响石 L5 | 225 | `&lv[000]` 0.15 与 `&lv[100]` 0.25 同组取最高 |
| 波卜 + 1 名心情未满 | 221 | 0.2 + 0.01×1 |
| 撷英调香师，满心情 / 6,120,000 AP | 215 / 225 | 常规 +0.15；低于 20 点再加 0.1 |
| 流明 + 3 间发电站（E2） | 230 | [010] 0.15 与 [000] 0.10 同组取最高后 +0.15 |

真实存档宿舍成员（greyy/amgoat/spot/nights/highmo/logos/…）没有这类技能，oracle 仍 **changed = 0**。

### 验证与成本

- `crates/dtnext-rules/tests/mood.rs` 新增 5 个测试（职业计数与上限、阵营术语计数、等级+发电站、
  心情未满人数、心情阈值逐成员）。
- `crates/dtnext-shard/tests/dorm_conditional.rs` 1 个：真实存档把 248（纯烬艾雅法拉）派进空宿舍 slot_3，
  真实基础（L5 氛围 5000 + 中枢 0.05 = 405）+ 计数 0.06 → delta 直接带 `changeScale = 411`；
  drop 模拟 kill -9 后 WAL 重放仍是 411（规则重算，不靠快照）。
- 全仓 `cargo test --workspace`：**295 passed / 0 failed / 57 suites**；SMOKE-BUILDING 等冒烟全通过。
- 成本（`mood_bench`）：首次 6.11 ms、稳态 **0.201 ms/次**（第六切片 0.177 → +14%；主要成本是构建
  「基建内在岗干员」列表与房间计数，只在存在条件式技能的宿舍槽位上才解析干员职业/阵营，
  真实存档没有这类技能时该开销只有列表构建）。

## B 第八切片：房间心情消耗修正投影（buff.apCost.self）

### 契约与语义

官方把「该房间干员的心情消耗修正」算好后下发在 `rooms.<type>.<slot>.buff.apCost` 里。本切片实现其中的
`self` 子表：键 = 干员实例 id，值 = 「点/小时 × 100」的**消耗减少量**（正数 = 消耗变少）。

| 房间 | 官方形状（真实存档） | 本切片 |
| --- | --- | --- |
| MANUFACTURE | `{"self":{"295":-25},"all":0}` | 写 `self`，`all` 暂留 |
| TRADING | `{"all":0,"single":{},"self":{"28":25,"29":25,"50":25}}` | 写 `self` |
| HIRE / POWER / MEETING | `{"self":{...}}` | 写 `self` |
| TRAINING | `apCost: 0`（数字） | 不处理 |
| DORMITORY | `{"all":5,"single":{...},"self":{},"exclude":{}}` | 宿舍投影已处理 |

换算直接从技能描述取：`manu_formula_spd&cost` 的「心情每小时消耗 +0.25」→ `-25`；
`trade_ord_spd&cost` 的「-0.25」→ `+25`；`power_rec_spd&cost` 的「-0.52」→ `+52`。
同一干员多个消耗类技能的组名（去 `[xxx]` 后缀）取最高档后折算；涣散（ap <= 0）时技能失效、条目归零。

### 真实存档对拍（oracle）

| 房间槽位 | 官方值 | 重算后 |
| --- | --- | --- |
| MANUFACTURE slot_25 | `{"295": -25}` | 相同（aroma 配方 +0.25/h） |
| MANUFACTURE slot_5 / slot_15 | `{}` | 相同 |
| TRADING slot_14 | `{"28": 25, "29": 25, "50": 25}` | 相同（三人都是「消耗 -0.25」） |
| TRADING slot_24 / slot_6 | `{}` | 相同 |
| POWER slot_7 | `{"41": 52}` | 相同（therex「消耗 -0.52」） |
| POWER slot_16 / slot_26、HIRE slot_23、MEETING slot_36 | `{}` | 相同 |

重算 **0 写入**（`apply_room_ap_cost_projection` 返回 0），即官方存档逐值复现。

### 行为验证

- 换班迁移：把 295（aroma）从 slot_25 移到 slot_15 → 新房间写 `-25`、旧房间的同名条目写 `0`。
  写 0 而不是删除，是因为 delta 只表达「路径改写」（`deleted` 未实现），0 与官方「条目缺失」语义等价。
- 涣散：把 295 的 `ap` 设为 0 → 技能失效，slot_15 的条目归零。
- 分片层（`crates/dtnext-shard/tests/room_ap_cost.rs` 2 个）：`assignChar` 的 delta 直接带
  `building.rooms.MANUFACTURE.slot_15.buff.apCost.self.295 = -25` 与 slot_25 的 `0`；
  `syncData` 一致；drop 模拟 kill -9 后 WAL 重放仍是 `-25`。

### 成本

`mood_bench`（release、真实存档）：首次 7.33 ms、稳态 **0.239 ms/次**（第七切片 0.201 → +19%）。
首版独立重解析在岗干员会到 0.270 ms，改成复用 `recompute_char_scales` 已解析的 `active`（每人在岗技能只解析
一次）后回到 0.239 ms；真实存档 13 个输出房槽位、每槽位既有 `self` 表通常为空或 1 项，稳态无写入。

### 尚未实现

- `apCost.all`（房间级「所有干员消耗 -X」）仍留空；`single`/`exclude` 属宿舍（已由宿舍投影处理）。
- 公式限定的消耗修正（如「贵金属配方 +0.25」）目前按房间类型一律计入，不检查当前生产配方是否匹配。
- 房间生产系数 `buff.speed`（制造/贸易/发电/人力/训练）未投影：官方值里包含无法从数据分离的基础项
  （实测 hire/training/power 比技能和恰高 0.05、制造/贸易高 0.03），口径未确认前不写，避免下发错误值。

## M2 第十三切片：基建设置（changeBGM / setBuildingAssist）

### 契约与语义

| 端点 | 请求（客户端类） | 响应 | 状态 |
| --- | --- | --- | --- |
| `/building/changeBGM` | `BuildingChangeBGMRequest{musicId:string}`（exact 映射） | `BuildingChangeBGMResponse : PlayerDeltaResponse` | 200 + delta（无 ts、identity、不 gzip） |
| `/building/setBuildingAssist` | `BuildingSetAssistRequest{type:int,charInstId:int}`（手工覆盖第 5 条） | `BuildingSetAssistResponse : PlayerDeltaResponse` | 200 + delta |

- changeBGM：权威表 = 内容包 `building_data.MusicData.MusicDatas`（实测全部已解锁/未解锁曲目都在表里）。
  命中才写 `building.music.selected` 与 `building.music.inUse=true`；未知 id 与**内容包缺失**都回 400
  `BGM_UNKNOWN`（fail-closed）。同值重复 → 空 delta。
- setBuildingAssist：`charInstId != -1` 必须在 `troop.chars` 里（-1 = 清空位，放行）；同一干员已在其它位时
  先置 -1 再写目标位；未知实例回 400 `CHAR_INST_NOT_FOUND`；`type` 越界 no-op + warn（参考实现会撑稀疏数组）。
- 两条都是 200 + `{"playerDataDelta":{...}}`；WAL 记 `OP_CHANGE_BGM=17` / `OP_SET_BUILDING_ASSIST=18`。
- 业务错误码进 `contracts/errors.json`（body 逐字节稳定、不带具体 id），由 `dtnext_contract::errors` 生成，
  分片层 `business_error()` 直出，HTTP 层不再拼错误 body。

### 真实存档验证

| 操作 | 结果 |
| --- | --- |
| `{\"musicId\":\"bgm_bg_default\"}` | 200，`modified.building.music.selected = \"bgm_bg_default\"`（原 `bgm_building_default`），`inUse` 保持 true |
| 同值再设 | 200，`playerDataDelta.modified == {}` |
| `{\"musicId\":\"bgm_nope\"}` | 400，48B `{\"status\":1,\"msg\":\"未知背景音乐\",\"code\":\"BGM_UNKNOWN\"}` |
| `{\"type\":0,\"charInstId\":47}` | 200，`modified.building.assist = [47,302,-1,294,259]`（原 `[309,302,47,294,259]`，47 原在 2 号位被清空） |
| 同值再设 | 200，空 delta |
| `charInstId = 987654321` | 400，56B `{\"status\":1,\"msg\":\"未知干员实例\",\"code\":\"CHAR_INST_NOT_FOUND\"}` |
| `type = 9` | 200，空 delta（越界 no-op） |
| drop 模拟 kill -9 | WAL 重放后 `music.selected` 与 `assist` 保持 |

### 单次延迟

debug 二进制、真实存档、`frozen_time=1760000000`、单连接 HttpClient、单分片、uid judy：

| 请求 | 延迟 |
| --- | --- |
| GET `/general/v1/server_time` 基线 | 1.13 ms |
| changeBGM 首次（玩家首次物化） | 53.07 ms（响应 98B） |
| setBuildingAssist 首次应用 | 14.13 ms（响应 89B） |
| changeBGM 同值（空 delta） | p50 **0.609 ms** / p90 0.796 / p99 0.929（n=30） |
| setBuildingAssist 同值（空 delta） | p50 **0.682 ms** / p90 0.897 / p99 0.970（n=30） |

稳态成本主要是 WAL flush + 一次权威表扫描（MusicDatas 36 条）/ troop.chars 键扫描（312 条，只取键名不克隆子树）；
这两个端点是操作触发型（非轮询），不进入吞吐门槛口径。

### 尚未实现 / 偏离

- BGM 的 `music.state`（每首曲目的 progress/unlock）不写：参考实现只改 selected/inUse，解锁状态由活动/商店驱动。
- setBuildingAssist 不触发 SetBuildingAssist 任务事件（本项目无任务系统）。
- 业务拒绝的 body 不带具体 id（参考实现消息里带 id），换取字节稳定、可进契约表。

## B 第九切片：房间生产系数投影（buff.speed / laborSpeed）

### 动机与取证

`rooms.<room>.<slot>.buff.speed`（POWER 是 `buff.laborSpeed`）是**客户端显示效率**的来源，此前本端从不写它：
种子存档里是官方当时的快照，一旦换班，客户端会继续显示旧效率。

口径用官方存档反推（真实存档 1.json 的 7 个产出房间实例 + 内容包 `building_data` 的技能描述百分比）：

| 房间 | 官方 `speed` | 在岗技能和 | 差额 = 基础系数 |
| --- | --- | --- | --- |
| MANUFACTURE slot_15 | 0.78 | 0.75 | +0.03 |
| TRADING slot_14 | 0.93 | 0.90 | +0.03 |
| POWER slot_26 / slot_16 / slot_7 | 0.25 / 0.20 / 0.15 | 0.20 / 0.15 / 0.10 | +0.05 |
| HIRE slot_23 | 0.45 | 0.40 | +0.05 |
| TRAINING slot_13 | 0.65 | 0.60 | +0.05 |

「在岗技能和」= 每个干员 `*_spd` 族技能百分比取同组（去 `[xxx]` 后缀）最高后求和；
族前缀：`manu_prod_spd` / `trade_ord_spd` / `power_rec_spd` / `hire_spd` / `train_spd`。

### fail-safe（整间跳过，保留官方值）

- **计数型/条件型技能**：描述含「每…间/条/名/个/级/点」的百分比（malist「每 16 个工程机器人 +5%」、
  archet「每间宿舍每级 +2%」、生产线计数等）无法只靠静态描述还原，整间跳过；
  实测 slot_25（0.78 vs 技能和 0.05）、slot_24（0.78 vs 0.37）、slot_6（0.48 vs 0.25）都属于这一类。
- **特殊分流房间**：`buff.sSpeed != 0` 或 `buff.flag.ignoreGlobalSpeed != 0`（如 MANUFACTURE slot_5，
  官方 speed 0.78 且 sSpeed 0.75）。
- **会客室线索速度**：MEETING 的 `speed` 语义与生产不同（官方 slot_36 = 0，按技能求和会得 0.5），跳过。

### 真实存档与行为验证

| 场景 | 结果 |
| --- | --- |
| 真实存档重算 | **written = 0**，`take_delta_json()` 为 `None` ⇒ 简单房间逐位等于官方值 |
| identity 冒烟 | SMOKE-BUILDING `identity 193,017 B → wire 27,915 B` 与切片前逐字节一致 |
| 193（gdglow）涣散 `ap=0` | POWER slot_26 `laborSpeed` 0.25 → **0.05** |
| slot_16 换人 179 → 41 | 0.20 → **0.15** |
| 空发电站（slot_7 `[]`） | 保留 0.15（不写基础值） |
| 换班热路径 | `recompute_char_scales` 末尾同一趟算完；分片层 assignChar 的 delta 带 `rooms.POWER.slot_16.buff.laborSpeed` |
| drop 模拟 kill -9 | WAL 重放后系数由规则重算得到（0.15） |

### 成本

`cargo run --release -p dtnext-rules --example mood_bench`（真实存档）：

| 版本 | 首次 | 稳态 |
| --- | --- | --- |
| 切片前（apCost 投影后） | 7.33 ms | 0.239 ms/op |
| 首版独立重解析 troop/技能表 | 10.18 ms | 0.445 ms/op |
| 复用 `recompute_char_scales` 的 slots/active | **7.6–7.8 ms** | **0.276–0.299 ms/op** |

### 测试

- `crates/dtnext-rules/tests/room_speed.rs` 6 个：oracle 0 写入、计数型/特殊分流/会客室保留官方值、
  涣散落回基础、换人重写、空房间跳过、`recompute_char_scales` 会把它算回去。
- `crates/dtnext-shard/tests/room_speed_projection.rs` 1 个：assignChar 换人 delta 路径 + WAL 重放。
- 全仓 **349 passed / 0 failed / 65 suites**。

### 偏离 / 未实现

- 基础系数是**反推值**而非数据表字段（内容包没有该常量）；若日后发现官方改口径，只需改 `room_speed.rs` 常量。
- 计数型技能（每 N 个/每间/每条…）与 sSpeed 特殊分流未建模，这些房间永远保留官方值（换班后会短暂陈旧）。
- 中枢 `hire.spUp{base,up}` / `sSpeed` / `roomSpeed` 判定不做：客户端反编译树全树搜索 spUp/roomSpeed/speedUp 零命中。

## B 第十切片：加工站合成（`/building/workshopSynthesis`）

### 契约

| 项 | 值 |
| --- | --- |
| 路径 / 方法 | `POST /building/workshopSynthesis`（服务码 `BUILDING_WORKSHOP_SYNTHESIS`） |
| 请求（客户端类） | `BuildingWorkshopSynthesisRequest { formulaId: string, times: int }` |
| 响应（客户端类） | `BuildingWorkshopSynthesisResponse`（`results` + `playerDataDelta`） |
| HTTP / 编码 | 200、identity（不 gzip）、无 `ts` |
| WAL | `OP_WORKSHOP_SYNTHESIS(19)`，payload `{formulaId, times}` |

### 语义（`crates/dtnext-rules/src/workshop_synth.rs`）

- 只有**确定性**部分：配方解锁、成本修正（心情 + 龙门币）、材料/手续费/心情扣减、主产物增加。
- 可合成次数 `affordable = min(times, 材料上限, 手续费上限, 心情上限)`；`0` → no-op（`results: null` + 空 delta）。
- 主产物 `inventory[itemId] += count × affordable`；`results = {type: 3, id: itemId, count: affordable}`
  （`count` 是**次数**，不是件数——与参考实现一致）。
- 无进驻干员或涣散（`ap <= 0`）时成本技能不生效、也不扣心情，仍按基础成本结算。
- 未做：副产物概率、`ws_bonus` 蓄力、`workshop_formula_recovery` 心情恢复计数、`workshop_formula_drop`、任务事件。

### 成本修正实测（内容包 68 条配方 + 真实存档技能）

| 加工站干员 | 技能 | 基线 formula 12（`ApCost 2 880 000`、`GoldCost` 1 000） |
| --- | --- | --- |
| 无干员 | — | 2 880 000 / 1 000 |
| `char_311_mudrok` | `workshop_formula_cost4[000]` 恒定为 2 | **720 000** / 1 000 |
| `char_248_mgllan` | `workshop_formula_cost[000]` 4 以上 −2 | **2 160 000** / 1 000 |
| `char_4067_lolxh` | `workshop_formula_lolxh[000]` ÷4 | **720 000** / 1 000 |
| `char_423_blemsh` | `workshop_formula_free[000]` 减免龙门币（`W_EVOLVE`） | 2 880 000 / **0** |
| `char_421_crow` | `workshop_formula_cost3[000]`（`W_SKILL`） | 2 880 000 / 1 000（不命中 `W_EVOLVE`） |

### 真实存档验证（`/building/workshopSynthesis`，TS 冻结）

| 场景 | 结果 |
| --- | --- |
| formula 1 ×3（3112 碳 1948，gold 5 729 506） | 3112 → **1942**、3131 → **3**、gold → **5 727 106**、干员心情 −1 点 |
| 紧接 formula 1 ×1 | 3112 → **1940**、3131 → **4**、gold → **5 726 306** |
| formula 12（缺 30084） | `results: null` + 空 `modified` |
| formula 68（需 `main_17-10` 未通关） | `results: null` + 空 `modified` |
| 材料只够 2 次时 ×9 | `count = 2`（钳制到材料上限） |
| 空 body / 缺 `formulaId` / 缺 `times` / `times` 非数字 / 非 JSON | 400 `BAD_REQUEST` |

### 测试

- `crates/dtnext-rules/tests/workshop_synth.rs` 6 个（68 条配方与解锁、7 个干员成本修正、扣减、钳制、no-op、无干员）。
- `crates/dtnext-shard/tests/workshop_synthesis.rs` 4 个（results + delta、不可承担、无干员、kill -9 后 WAL 重放）。
- `crates/dtnext-net/tests/workshop_synthesis_http.rs` 4 个（200 identity、钳制、6 种畸形 400、401）。
- 契约测试 51（`workshop_synthesis_endpoint_is_wired`、legacy wire bytes 含 `workshop_synthesis_body`）。
- `scripts/smoke-building.ps1` 第 17 段（leo uid）：formula1 ×3 / ×1、formula 12/68 no-op、6 种畸形 400、401；
  **SMOKE-BUILDING OK**（startup 430–1087 ms，合成 ×3 16–28 ms）。
- 全仓 **364 passed / 0 failed / 68 suites**。

### 单次响应（debug、`frozen_time = 1 760 000 000`、单连接 HttpClient）

| 请求 | p50 | p90 | p99 | 响应体 |
| --- | --- | --- | --- | --- |
| `GET /general/v1/server_time`（基线） | 1.507 ms | — | — | 40 B |
| 首次合成（玩家首次物化） | 69.024 ms | — | — | 151 B |
| formula 1 ×1（成功，n=30） | 1.393 ms | 1.922 ms | 2.629 ms | 151 B |
| formula 12（材料不足，n=30） | 1.354 ms | 1.579 ms | 1.959 ms | 63 B |
| 畸形 body（400，n=30） | 0.636 ms | 0.885 ms | 5.693 ms | 48 B |

### 偏离 / 未实现

- 参考实现里 `formulaId` 缺失会回退到 `rooms.MANUFACTURE[slot].formulaId`（它自己的 bug）——本端不复制。
- 副产物概率、`ws_bonus` 蓄力、心情恢复计数见下一节（B 第十切片已补）；`workshop_formula_drop` 与资源点倍率仍未做。
- `nian` 的「相应配方全部 +2」类技能不投影成本（保持基础值），与参考实现的未覆盖范围一致。

## B 第十切片：加工站合成副产物（概率 / 蓄力 / 恢复计数）

### 语义（对齐 `manufacture.ts#workshopSynthesis` 与 `workshop-prob.ts#extraOutcomeMultiplier`）

| 机制 | 规则 |
| --- | --- |
| 副产物概率 | `outcomeRate = min(1, ExtraOutcomeRate × mult)`；`mult` 只取描述含「副产品的产出概率」的技能，
| | 目标 `F_*` 需匹配配方 `BuffType`(W_*)，锚点子句（到 `，,；;。`）第一个 `<@cc.vup/vdown>` 百分比 `/100`，
| | `宿舍内每有` 时按宿舍在岗低心情人数（`ap < 4 点 = 1 440 000`）放大，同组去 `[xxx]` 取最高后连乘，中性 1 |
| 命中抽奖 | 按 `ExtraOutcomeGroup` 的 `Weight`（内容包省略 = 1）加权抽一件，产出 `ItemCount` |
| `ws_bonus` 蓄力 | `WorkshopBonus`：charId → `ws_bonus{tier}_{threshold}`（真实内容包只有 `char_4019_ncdeer`）；
| | 每次合成 `cur+1`，满 `total` 时 `bonusActive = 1`；`bonusActive == 1` 时下一次必出副产物、
| | 首个蓄力位重置为 `[0,total]`、其余 `cur+1`、`bonusActive` 归 0 |
| 恢复计数 | `workshop_formula_recovery`（每 N 次没有副产物 → 恢复自身一次配方心情）：
| | `total = statistic.noAddition + 本次无副产物次数`；`triggers = total / N`；`statistic.noAddition = total % N`；
| | `ap = min(8 640 000, ap + apCostPer × triggers)` |
| 随机可重放 | WAL 仍只记 `{formulaId, times}`；种子 = FNV-1a(uid, 记录 seq, ts, formulaId, times)，splitmix64 出浮点；
| | 实时与重放同种子、同前置状态 ⇒ 结果逐字一致（无持久化分片用进程内计数器补 seq） |
| 涣散/空站 | `ap <= 0` 或没有进驻干员：概率锁定 0、不扣心情，但蓄力计数照常推进（与参考 `canBonus` 一致） |

### 合成用例（真实内容包 + 真实存档种子，`FixedRng` 控制随机序列）

| 场景 | 断言 |
| --- | --- |
| formula 1 ×2，roll `0.0`（必中） | 副产物池只有 3112：`3112 = 100 − 4 + 2`、`3131 = 2` |
| formula 1 ×3，roll `0.99`（不中） | `3112 10 → 4`、`3131 = 3`、gold −2 400、干员心情 −3 点（既有断言保持） |
| ncdeer 预置 `ws_bonus1_40 = [39,40]`、`bonusActive = 0` | 第一单：蓄力写回 `[40,40]`、`bonusActive = 1`（本次不出副产物）；
| | 第二单：charged ⇒ 即使 roll 0.99 也必出 3112，蓄力回 `[0,40]`、`bonusActive = 0` |
| thorns（每 2 次无副产品恢复一次心情）两次 roll 0.99 | `ap = 8 640 000 − 720 000 + 360 000`、`noAddition = 0`；
| | 预置 `noAddition = 1` 后再两次 → `noAddition = 1`、再回补 360 000 |
| 真实存档（加工站空槽） | 概率锁定 0、无蓄力、无恢复：`identity` 仍 **193 017 B** → `wire` **27 915 B**（与切片前逐字节一致） |

### 测试

- `crates/dtnext-rules/tests/workshop_synth.rs` **9** 个（原 6 个改为 `FixedRng` 关闭概率；新增必中、蓄力满格必出、恢复计数）。
- `crates/dtnext-shard/tests/workshop_synthesis.rs` **5** 个（新增 `guaranteed_bonus_outcome_survives_crash_and_wal_replay`：
  预置 `bonusActive = 1` 的种子合成两单后 drop 模拟 kill -9，重建后背包/心情/蓄力/`statistic` 与崩溃前逐字段相等）。
- 全仓 **368 passed / 0 failed / 68 suites**；`cargo build --workspace --all-targets` 0 warning。
- 冒烟：`SMOKE OK` / `SMOKE-MULTI OK` / `SMOKE-RECOVERY OK`（recovered 424 ms）/ `SMOKE-BUILDING OK`
  （startup 464 ms、identity 193 017 B → wire 27 915 B、第 17 段合成 1948→1942、0→3、gold −2 400 不变）。

### 偏离 / 未实现

- 参考实现的 `workshop_formula_drop`（指定 `T{档}` 品质副产物）、资源点（人间烟火）相关概率倍率与阈值条件未做。
- 同一玩家同一秒重复同样的合成请求可能得到相同随机结果（种子不含请求计数器）；只在无持久化分片下用进程内计数器补 seq。
- 任务事件（`HasRoom` 等）不实现。

## B 第十一切片：加工站指定副产物（`workshop_formula_drop`）

语义来自参考实现 `workshop-prob.ts#workshopForcedDrop` 与 `manufacture.ts`：技能描述
「产出 T{d} 品质的副产品时，副产品必定为 X」在**命中副产物之后**生效（不额外消耗随机数）：
若抽中的池物品 `rarity == d`，就替换成 X；`Targets`（`F_*`）必须包含配方类型，否则技能跳过。

真实内容包（`building_data.Buffs`）4 条，条件均为 level 1 / phase 2：

| buff | 持有者 | 替换物 | itemId | 稀有度 |
| --- | --- | --- | --- | --- |
| `workshop_formula_drop[020]` | `char_4040_rockr` | 聚酸酯组 | 30033 | 2 |
| `workshop_formula_drop[030]` | `char_489_serum` | 异铁组 | 30043 | 2 |
| `workshop_formula_drop[040]` | `char_4117_ray` | 固源岩组 | 30013 | 2 |
| `workshop_formula_drop[050]` | `char_4169_caledo` | 酮凝集组 | 30053 | 2 |

`item_table.Items` 共 1,593 条（`clz_Torappu_ItemData`：ItemId/Name/Rarity/…），分包时建 id ↔ name
双向索引。formula 12（`W_EVOLVE`，成本 30084/30094/30104 ×1、手续费 400、心情 2,880,000）的副产物池
21 件全部 rarity 3（30014…31114），因此每次命中都会被替换；formula 35/36 的池是 rarity 1/2，技能不生效
（这也是选 formula 12 做分片测试的原因）。rockr 另有 `workshop_proc_probability[031]` +65%，
实际命中率 = 0.1 × 1.65 = 16.5%。

验证：

- rules `crates/dtnext-rules/tests/workshop_synth.rs` 13 passed——物品目录（1,593 条、名称/稀有度索引）、
  真实描述解析（rockr 聚酸酯组、serum 异铁组、targets 不匹配返回 None）、替换三态（档位相符 → 30033、
  档位不符 → 原物品、名称缺失 → 原物品）与一次真实合成（固定 roll 0.0 命中 + 权重抽中 T3 → 产物 30033）。
- shard `crates/dtnext-shard/tests/workshop_synthesis.rs` 6 passed——种子（60,000,000 心情、T3 成本各 200）
  连续 20 次合成后：替换物 30033 > 0、池中 T3 物品保持基线（被替换不入库）、主产物 30135 = 20、
  成本材料各扣 20；drop 后重建分片（WAL 重放）背包/金币/心情/蓄力与崩溃前逐字段相等。
- 冒烟：真实存档加工站空槽 ⇒ 概率锁定 0，`SMOKE-BUILDING OK`（identity 仍 193,017B → wire 27,915B）。

偏离与未实现：资源点（人间烟火）倍率、`workshop_formula_drop` 的阈值/条件变体（`&ext`/`formula_frost`/
`formula_rub`）、任务事件。

## B 第十二切片：合成概率条件项（宿舍阈值 / 资源点 / 具名干员）

参考实现 `workshop-prob.ts#extraOutcomeMultiplier` 的未建模部分：宿舍低心情人数阈值、资源点消费加成、
具名干员进驻条件。本切片按真实内容包描述实现可求值子集，其余（攻击型/计数型、`&bd` 倍率）继续记偏离。

### 语义

| 技能族 | 持有者（真实包） | 条件 | 折算 |
| --- | --- | --- | --- |
| `workshop_formula_dorm[000/001/002]` | `char_271_spikes`（4/20 点档）、`char_4072_ironmn`（12 点档） | 「宿舍内每有 1 名心情 N 以下的干员」+5% | `1 + 0.05 × 宿舍内 ap < N×360000 的人数`，N 从描述解析，缺省 4 |
| `workshop_formula_frost[000]` | `char_458_rfrost` | 基础 50%；每 1 点情报储备（`bd_ash`）+5%；乌萨斯特饮（`bd_tachanka`）≥4 瓶 +15% | `1.5 + floor(pool/1)×0.05 + (pool≥4 ? 0.15 : 0)` |
| `workshop_proc_probability&ext[001]` | `char_4162_cathy` | 基础 50%；白铁进驻在宿舍 +10% | `1.5 + (宿舍名字含白铁 ? 0.10 : 0)` |

资源点池来自官方存档形态 `building.rooms.<type>.<slot>.buff.point`（全基建求和）；真实存档只有
`MANUFACTURE.slot_25.buff.point = {"bd_malist": 64}`。具名条件用新 `CharNameIndex`（`character_table.Characters`
的 Name→charId；同名取先出现）把描述里的名字换成 charId 再与宿舍在岗干员比对。所有条件项与固定百分比
一样按 `buff_group_key` 同组取最高后连乘。

### 验证（`crates/dtnext-rules/tests/workshop_synth.rs`，17 passed）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| spikes phase1，3 名 3 点心情宿舍干员 | 阈值 4/20 都命中 → 1.10 | 1.10 |
| spikes phase1，3 名 6 点心情（仅阈值 20 命中） | 1.15（证明阈值来自描述） | 1.15 |
| spikes phase1，全员满心情 | 不贡献 → 1.0 | 1.0 |
| rfrost，3 点情报储备 + 4 瓶乌萨斯特饮 | 1.5 + 0.15 + 0.15 | 1.80 |
| cathy，白铁在宿舍 / 不在 | 1.60 / 1.50 | 1.60 / 1.50 |
| 真实存档上下文 | 12 名宿舍在岗、`bd_malist` 64 点、`bd_ash` 0 | 通过 |

### 接线与回归

- `plan_workshop_synthesis` 新增 `names: &CharNameIndex` 参数；分片 `ShardWorker` 缓存 `char_names`，
  实时与 WAL 重放两条路径都透传（种子仍只由 `(uid, seq, ts, formulaId, times)` 决定，条件项确定性）。
- `crates/dtnext-data` 新增 `Package::keys(table, field)`（容器键清单）供名称索引构建。
- 真实存档加工站空槽 ⇒ 概率仍锁定 0，冒烟 identity 保持 193,017B → wire 27,915B。
- 全仓 **377 passed / 0 failed / 68 suites**；`cargo build --workspace --all-targets` 0 warning。

### 未实现（偏离清单）

- 资源点**生产端**（约 50 条技能产出 `buff.point`）；目前只消费官方存档里的存量，不自行累积。
- `workshop_formula_cost2` 等「攻击型/每」条件、`&rd`/`&bd` 倍率族；`workshop_formula_rub` 的
  「原始心情消耗为 N」过滤已建模（成本说明），资源点倍率未建模。
- 任务事件。

## B 第十三切片：资源点生产端（在岗技能 → 池 → 转化）

上一片的资源点池只读官方存档存量（`rooms.*.buff.point`），相当于把「产出」当成外部输入。本切片把生产端补上：
池由**当前在岗干员的技能实时产出**汇总，再套转化规则。参考实现 `resource-points.ts#resourcePointProduce` 与
`logic/chars.ts:332-393` 的口径是「全基建一个池」（产出方与消费方常不在同一房间），本模块只负责池，
房间投影留后续切片。

### 语义

| 家族 | 真实技能（内容包） | 折算 |
| --- | --- | --- |
| 宿舍人数 | `dorm_bd_num[000]`、`control_dorm_bd[000]`「该宿舍内每有 N 名干员 → +M」 | `M × 宿舍在岗人数 / N`（整除） |
| 自身心情档位 | `control_costToBD[000]`「当自身心情大于/处于 12 时」；`control_mp_cost&bd1/bd2` | `ap > N×360000` / `ap ≤ N×360000` 才产出 |
| 宿舍等级 | `dorm_rec_bd_dungeon[000]`「当前宿舍每级提供 N 层 `bd_dungeon`」 | `N × 有干员宿舍等级和`（真实存档 3×5 = 15） |
| 工程机器人 | `manu_constrLv[000]`「除活动室外每间设施每级 +1，上限 64」 | `min(64, 除通道/电梯外设施等级和)`（真实存档 73 → 64） |
| 无条件 | `control_mp_cost&bd2[010]`「`bd_felyne` +8」 | 标签后数值（带 `%` 的是加成，跳过） |
| 转化 | `manu_bd_to_bd[000]`「每 5 点 `bd_b1` 转化为 1 点 `bd_C`」 | `gained = have / N`，链式最多 4 轮至稳定 |

不产出（记录偏离）：消费子句（`每 N 点/瓶/个 X … +Y%`）、派系/子职业计数（`每有 N 名<$cc.g.X>`）、
每个招募位、依赖子资源（小节/梦境/记忆碎片）的产出。

### 真实存档 oracle

`crates/dtnext-rules/tests/resource_points.rs#real_save_pool_is_exactly_the_engineering_robots`：

| 量 | 值 |
| --- | --- |
| 在岗干员 | 43 |
| 宿舍在岗人数 / 有干员宿舍等级和 | 12 / 15 |
| 除通道/电梯外设施等级和 | 73 |
| 产出池 | **恰好** `{bd_malist: 64}`（`min(64, 73)`；其余 42 人无产出） |
| 官方存档 `MANUFACTURE.slot_25.buff.point` | `{"bd_malist": 64}` ✅ |

没有内容包时 `workshop_prob_context` 回退到读 `rooms.*.buff.point` 存量，行为与上一片逐字节一致
（真实存档空加工站 ⇒ 概率锁定 0，冒烟 identity 仍 193,017 B）。

### 测试与回归

- rules 新增 7 个测试：真实存档池精确相等、宿舍人数乘算（12 人 / 每 2 名→6）、心情档位互斥（大于 12 只命中「大于」、
  等于 12 命中「以下」、未达标不产出）、工程机器人上限与宿舍等级乘算、消费/派系/招募位子句不产出、转化链
  （12 点 `bd_b1` → 2 点 `bd_b1` + 2 点 `bd_C`，再转 `bd_D`）、空技能表。
- `workshop_prob_context` 签名新增 `package: Option<&Package>`；`plan_workshop_synthesis` 传 `Some(package)`，
  真实存档 `point("bd_malist") == 64` 断言不变（from 产出而非存量）。
- 全仓 **384 passed / 0 failed / 69 suites**；`cargo build --workspace --all-targets` 0 warning；
  四冒烟全绿（SMOKE / SMOKE-MULTI / SMOKE-RECOVERY / SMOKE-BUILDING，identity 193,017 B → wire 27,915 B 不变）。

### 成本

资源点汇总只在加工站概率条件里调用（`can_bonus` 为真时），真实存档加工站空槽不触发，mood 稳态成本不变；
一次全量扫描 = 48 个 roomSlots + 43 名在岗干员的 buff 行（与 mood 重算共享同一份技能解析口径，未额外缓存）。

## B 第十四切片：资源点房间投影（`buff.point`）

上一片只算出「全基建池」，但官方线格式要求把产出落在**持有者所在房间**的 `rooms.<type>.<slot>.buff.point`。
本切片补房间投影，并把它挂到换班类端点的重算尾部（与心情档位、房间 apCost、生产系数同一次扫描）。

### 语义与写盘口径

| 规则 | 行为 |
| --- | --- |
| 数据来源 | `recompute_char_scales` 已扫好的 (槽位, 房间类型, 等级, 在岗实例) + 已解析的激活技能，不重复扫描 |
| 聚合 | 同一房间多名干员的产出一律累加（真实存档 slot_25 只有 malist 产 `bd_malist` 64） |
| 只写已有 buff 的房间 | 48 个槽位里 30 个没有 `buff` 对象，不凭空创建 |
| ≤0 标签不创建 | 官方 `point: {}` 保持空对象（与 `{tag: 0}` 区分） |
| 旧标签归零 | 状态层没有键删除，沿 apCost 投影的「0 ≈ 缺失」约定 |
| 转化 | 房间投影写**原始产出**（转化在全局池里做）；真实存档 `bd_malist` 不参与转化，两者一致 |

### 验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档直接投影 | 0 写入，slot_25 仍 `{bd_malist:64}`、slot_15 仍 `{}` | 通过 |
| inst 198（malist）移出 slot_25 | 1 处写入：slot_25 `bd_malist` → 0 | 通过 |
| 再放回 | 1 处写入：恢复 64 | 通过 |
| 无内容包 / 无 buff 对象的房间 | 0 写入，不创建 `point` | 通过 |
| 分片 assignChar（198 → slot_15） | delta：slot_25.buff.point.bd_malist=0、slot_15=64；syncData 一致 | 通过 |
| 同上的 WAL 崩溃重放 | 重建后 slot_15 仍 64（重放走 `recompute_char_scales`） | 通过 |

### 验证与成本

- rules `tests/resource_points.rs` 新增 3 个（共 10）；新 `crates/dtnext-shard/tests/resource_point.rs` 2 个。
- 全仓 **389 passed / 0 failed / 70 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿。
- `mood_bench`（release、真实存档）：首次 6.711 ms、稳态 **0.323 ms/次**（上一片 0.276–0.299 → +8~17%）。
  增量来自每槽一次 `buff` 存在性判断 + `point` 键读取 + 每个当前标签的值比较（48 槽、真实存档只有 1 个非空标签）；
  产出计算复用已解析的 `active`，没有再调 `active_buffs`。

## B 第十五切片：资源点消费端（房间生产系数）

上一片把资源点投影进房间 `buff.point`，但房间 `buff.speed` 仍是官方存档透传。本切片把池变成**消费输入**：`每 N 点
`<$cc.bd_x>` +M%` 与 `每间宿舍每级 +2%` 这一类技能参与 `buff.speed` / `buff.laborSpeed` 的计算，并把制造站的两族
生产力技能（通用 `manu_prod_spd*` + 配方类型 `manu_formula_spd*`）都计入。

### 语义

| 口径 | 规则 |
| --- | --- |
| 资源点乘算 | 描述 `每 N 点/个/瓶 <$cc.bd_x> +M%` → `floor(points/N) × M%`，无上限；池为全基建汇总 |
| 宿舍等级乘算 | `每间宿舍每级 +M%` → `M% × 全宿舍等级和`（含空宿舍） |
| 技能族 | MANUFACTURE: `manu_prod_spd*` + `manu_formula_spd*`；TRADING: `trade_ord_spd*`；POWER: `power_rec_spd*`；
  HIRE: `hire_spd*`；TRAINING: `train_spd*` |
| 同组取最高 | 仍按 `buff_group_key` 去 `[xxx]` 后缀，组内取最高后跨组求和，最后加基础系数（0.03/0.05） |
| 整间透传 | `buff.sSpeed != 0` 或 `flag.ignoreGlobalSpeed != 0` 的房间（真实存档 slot_5）；计数型不支持（slot_6） |
| 会客室 | 官方 `speed` 口径不同（真实存档 0），不投影 |

### 真实存档对拍（官方 `buff.speed`/`laborSpeed` vs 本实现）

| 房间 | 组成 | 官方 | 实现 |
| --- | --- | --- | --- |
| MANUFACTURE slot_15 | 3×0.25 + 基础 | 0.78 | 0.78 |
| MANUFACTURE slot_25 | 0.30 + 0.25 + `floor(64/16)×0.05` + 基础 | 0.78 | 0.78 |
| TRADING slot_14 | 3×0.30 + 基础 | 0.93 | 0.93 |
| TRADING slot_24 | 0.35 + 0.02×20（4 间 L5）+ 基础 | 0.78 | 0.78 |
| POWER slot_16/26/7 | 0.15+0.05 / 0.20+0.05 / 0.10+0.05 | 0.20/0.25/0.15 | 同 |
| HIRE slot_23 | 0.40 + 0.05 | 0.45 | 0.45 |
| TRAINING slot_13 | 0.60 + 0.05 | 0.65 | 0.65 |

投影写入 **0 处**（9 间逐值一致），SMOKE-BUILDING identity 仍 193,017 B → wire 27,915 B。

### 行为验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 9 间 | 0 写入、无 delta | 通过 |
| 撤下 malist（198） | slot_25 speed 0.78→0.58（−4×5%），`point.bd_malist` 同时归零 | 通过 |
| 空宿舍 slot_3 L5→L1 | 宿舍等级和 20→16 → TRADING slot_24 0.78→0.70 | 通过 |
| 分片 assignChar + WAL 重放 | delta 带 speed 0.58 / point 0，重建后仍 0.58 | 通过 |

### 验证与成本

- rules `tests/room_speed.rs` 6→**8**（新增池折算、宿舍等级折算）；shard `tests/resource_point.rs` 2→**3**。
- 全仓 **392 passed / 0 failed / 70 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿。
- `mood_bench`（release、真实存档）：首次 9.3 ms、稳态 **0.477 ms/次**；同机改动前基线 0.405 → **+18%**
  （资源池汇总 ~24 µs、speed 写入 ~25 µs，其余为噪声与既有重算）。

### 未覆盖

- `sSpeed` 特殊分流（weedy 类「使同房间他人生产力归零」）与 `flag.ignoreGlobalSpeed` 的细化语义。

## B 第十六切片：赤金生产线（贸易站订单效率）

上一片的倒数第二条「未覆盖」：贸易站 `trade_ord_spd&gold` / `trade_ord_line_*` 整间透传。本切片补齐这一族，让
TRADING 的 `buff.speed` 也从技能算出（真实存档 slot_6 官方 0.48）。

### 语义

| 口径 | 规则 |
| --- | --- |
| 赤金产线基数 | 制造站中 `building.rooms.MANUFACTURE.<slot>.formulaId` 对应配方 `ManufactFormulas.<id>.BuffType == "M_GOLD"` 的房间数（真实存档 3） |
| 产线提供者 | `trade_ord_line_durin`：「基建内每 1 名杜林族干员（最多 4 名）为当前贸易站提供 1 条赤金生产线」→ `min(durin, cap) × per` |
| 族判定 | 族名含「杜林族」的干员名单从 `gamedata_const.TermDescriptionDict` 的 `cc.tag.durin` 描述解析（跳首行、按 `、，,` 切分）；不按 GroupId/Tag/Nation 判 |
| 计数型取值 | `每有 K 条赤金生产线 +M%` → `floor(L/K) × M%`；带基础值的技能（如图耶「+5%，每有 4 条额外 +15%」）= 基础 + 档位加成 |
| 不反馈 | 绮良 `trade_ord_line_gold`「每有 4 条则为当前贸易站额外提供 2 条」不参与计数（否则 L=6，与官方 0.48 矛盾） |
| 技能族 | TRADING 族扩为 `trade_ord_spd*` + `trade_ord_line*`（提供者自身的固定 +5% 也计入） |
| 同组取最高 | 仍按 `buff_group_key` 去 `[xxx]` 后缀取最高后跨组求和，最后加基础 0.03 |

### 真实存档对拍（TRADING slot_6 = [196 冰酿, 123 图耶, 264 绮良]）

| 来源 | 计算 | 贡献 |
| --- | --- | --- |
| 赤金产线 | 3 间 M_GOLD 制造站 + 至简（杜林族，inst 198）1 条 = 4 | — |
| 冰酿 `trade_ord_spd&gold` | 4 → `floor(4/1)×5%` | 0.20 |
| 图耶 `trade_ord_spd&gold` | 基础 5% + `floor(4/4)×15%` | 0.20 |
| 绮良 `trade_ord_line_gold` | 固定 5%（其「额外 2 条」不反馈） | 0.05 |
| 基础系数 | — | 0.03 |
| 合计 | — | **0.48（官方 0.48）** |

投影写入 **0 处**（全 9 间房间仍逐值一致），SMOKE-BUILDING identity 仍 193,017 B → wire 27,915 B。

### 行为验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 | 0 写入、无 delta | 通过 |
| slot_25 `formulaId` 4 → 1（赤金制造站 3→2，产线 4→3） | slot_6 0.48 → **0.28** | 通过 |
| 撤下至简（slot_25 换 `[249,295,-1]`，杜林族 0） | slot_6 0.48 → **0.28** | 通过 |
| 分片 assignChar 撤下机器人持有者 | delta 同时带 `TRADING.slot_6.buff.speed = 0.28` 与 `MANUFACTURE.slot_25` 的 0.58/point 0；WAL 重放后仍 0.28 | 通过 |

### 验证与成本

- rules `tests/room_speed.rs` 8→**10**（新增产线数、杜林族提供者各 1）；shard `tests/resource_point.rs` 仍 3（扩展 slot_6 断言）。
- 全仓 **394 passed / 0 failed / 70 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿
  （SMOKE OK、SMOKE-MULTI OK、SMOKE-RECOVERY OK recovered 390 ms、SMOKE-BUILDING OK startup 441 ms / 390 ms）。
- `mood_bench`（release、真实存档）：首次 6.36–7.24 ms、稳态 **0.335–0.388 ms/op**；同机波动覆盖了新增的术语表/名单读取
  （真实存档只有 1 名杜林族在岗，逐人读 `character_table.Characters.Name` 的 43 次调用可忽略），无主测回归。

### 未覆盖

- `sSpeed` 特殊分流与 `flag.ignoreGlobalSpeed`（由第十七切片补齐）。
- 发电站计数族、会客室口径（官方 0，不投影）。

## B 第十七切片：设施数量类技能与 sSpeed / 归零标记

`room_speed` 之前对 `manu_prod_spd&power` 这类「每个发电站 +X%」族整间跳过（真实存档 slot_5 保留官方值）。
本切片补齐设施数量族，并把官方单独存放的 `buff.sSpeed` / `buff.flag.ignoreGlobalSpeed` 一起维护。

### 语义

| 口径 | 规则 |
| --- | --- |
| 设施数量族 | `manu_prod_spd&power`（每发电站）、`&manu`（每名站内干员）、`&trade`（每贸易站）→ `floor(设施数/步长) × M%` |
| 设施数 | 发电站/贸易站取 `roomSlots` 里该类型的房间数（全等级、含空房）；`&manu` 取当前房间在岗人数 |
| 步长 | 只从「每 / 每有 / 每个」紧邻处取数（`<@cc.vup>N</>` 或裸数字），缺省 1；避免把句末百分比当步长 |
| sSpeed | 设施数量族贡献之和（不含基础系数、不含普通技能），真实存档 slot_5 = 0.75 |
| 房间 speed | `基础 + 普通生产力 + 设施数量类生产力`（slot_5：0.03 + 0 + 0.75 = 0.78） |
| 归零技能 | 描述含「其他干员提供的生产力全部归零（不包含根据设施数量提供加成的生产力）」：非持有者的普通生产力清零，设施数量类保留 |
| 归零标记 | 有归零技能 → `flag.ignoreGlobalSpeed = 1`；技能撤离 → 写 0（状态层无键删除，沿用「0 ≈ 缺失」） |
| fail-safe | 判断不出设施口径的族（训练室每级、技能名/干员计数、仓库容量等）仍整间跳过 |

### 真实存档对拍（MANUFACTURE slot_5 = [94 weedy, 97 zumama, 217 pasngr]）

| 来源 | 计算 | 贡献 |
| --- | --- | --- |
| weedy `manu_prod_spd&power[020]` | 3 间发电站 × 15% | 0.45 |
| zumama `&power[000]` | 3 × 5% | 0.15 |
| pasngr `&power[000]` | 3 × 5% | 0.15 |
| sSpeed | 三者之和 | **0.75（官方 0.75）** |
| speed | 0.03 基础 + 0.75 | **0.78（官方 0.78）** |
| flag | 三人都有归零技能 | **1（官方 1）** |

投影写入 **0 处**（10 间房间逐值一致），SMOKE-BUILDING identity 仍 193,017 B → wire 27,915 B。

### 行为验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 | 0 写入、无 delta（含 slot_5 的 speed/sSpeed/flag） | 通过 |
| slot_5 换成 [141,11,22]（三名普通 +25%） | speed 仍 0.78；sSpeed 0.75→**0**、flag 1→**0**，WAL 重放后保持 | 通过 |
| slot_5 = [94,141,11]（weedy + 两名 +25%） | 普通部分被归零 → speed **0.48**、sSpeed **0.45**、flag 1 | 通过 |
| slot_7 改成 CORRIDOR（发电站 3→2） | weedy 0.30 + 0.10 + 0.10 → speed **0.53**、sSpeed **0.50** | 通过 |
| 分片 assignChar delta | `buff.sSpeed` / `buff.flag.ignoreGlobalSpeed` 路径直接进 delta，syncData 一致 | 通过 |

### 验证与成本

- rules `tests/room_speed.rs` 10→**13**（新增 sSpeed/flag 迁移、归零语义、发电站计数）；shard `tests/room_speed_projection.rs` 1→**3**。
- 全仓 **399 passed / 0 failed / 70 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿
  （SMOKE OK、SMOKE-MULTI OK、SMOKE-RECOVERY OK recovered 382 ms、SMOKE-BUILDING OK startup 432 ms）。
- `mood_bench`（release、真实存档）：首次 8.85–9.00 ms、稳态 **0.460–0.463 ms/op**（上一片 0.335–0.388）；
  增量来自设施计数匹配与 3 个制造站各 2 次额外字段比较（sSpeed/flag），仍在历史噪声带 0.276–0.477 内。

### 未覆盖

- `manu_prod_spd_train&lv`（训练室每级、上限 30%）、`manu_skill_spd1`（按技能类别人数）、`manu_prod_spd_variable*`
  （仓库容量/他人生产力折算）、`manu_prod_spd_bd` 之外的资源点上限、`manu_token_prod_spd`（作业平台进驻发电站）等族。
- `sSpeed` 是否也应收录资源点/宿舍等级类计数目前没有官方样本（真实存档里只有设施数量族写入 sSpeed）；
  本端按「设施数量族」口径实现并在模块文档记录该推断。

## B 第十八切片：宿舍门槛成本与 cost2 两段回归

`workshop_formula_cost&dorm` 此前与参考实现一致——`collect_cost_rules` 里凡描述含「宿舍内每有」的成本规则整条 `continue`，
所以 ironmn 的「宿舍内每有 10 名心情 12 以下的干员时，心情消耗为 4 的配方心情消耗全部 -1」不会生效。
`workshop_formula_cost2` 的两段（概率 + 「8 以上 -4」）本来就能被通用解析器拆开，但没有测试同时锁住两段。

### 语义

| 口径 | 规则 |
| --- | --- |
| 门槛解析 | `dorm_cost_condition(desc)`：「宿舍内每有」后第一个 tag 数字 = 步长 M，「名心情」后第一个 = 门槛 N（点数 ×360000 = raw AP） |
| 生效条件 | `ctx.dorm_low_mood(N) >= M` 才让该成本规则参与求值，否则跳过（替代原先的无条件跳过） |
| 上下文 API | `effective_ap_cost_with(buffs, formula, ctx)`；`effective_ap_cost` 用默认上下文委托，两参调用不变 |
| 复用 | `plan_workshop_synthesis` 先构造一次 `prob_ctx`，成本与概率共用（去掉重复构造） |

### 行为验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| blemsh E2 + formula 12 | 8 点 -4 → 1,440,000，概率 ×1.4 | 通过 |
| ju E2 + formula 12 | 8 点 -2 → 2,160,000，概率 ×1.8 | 通过 |
| ironmn + formula 15，宿舍 9 名 10 点心情 | 未达 10 名门槛 → 1,440,000 | 通过 |
| ironmn + formula 15，宿舍 10 名 10 点心情 | -1 点 → 1,080,000 | 通过 |
| ironmn + formula 15，宿舍 10 名 14 点心情 | 14 点 > 12 点门槛不计 → 1,440,000 | 通过 |

注：formula 5/11 是 `W_BUILDING`，会被 `F_EVOLVE` 目标过滤，4 点精英材料要用 formula 15/16/17/18。

### 验证与成本

- rules `tests/workshop_synth.rs` 17→**19**（新增 `cost2_combines_probability_and_threshold_cost`、
  `dorm_conditioned_cost_needs_ten_low_mood_chars`）。
- 全仓 **401 passed / 0 failed / 70 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿
  （SMOKE OK、SMOKE-MULTI OK、SMOKE-RECOVERY OK recovered 821 ms、SMOKE-BUILDING OK startup 890 ms / identity 193,017 B → wire 27,915 B）。
- `mood_bench`（release、真实存档）：同会话多次稳态落在 **0.335–0.971 ms/op**（首测受机器负载影响偏高）；
  把本切片两个源文件 stash 掉的同机基线 **0.478**、恢复后复测 **0.335**。本切片只动加工站合成路径，
  `recompute_char_scales` 没有代码变化，差异属于测量噪声（历史噪声带 0.276–0.477）。

### 未覆盖

- 仍未实现：任务事件、资源点生产端（约 50 条技能）、`&bd` 倍率族。

## B 第十九切片：宿舍恢复的资源点倍率

`dorm_rec_all&bd`（cello）此前只吃到「该宿舍内所有干员的心情每小时恢复 +0.2」，
「每有 5 点无声共鸣…额外 +0.01（同种效果取最高）」这一项没人解析。

### 语义

| 口径 | 规则 |
| --- | --- |
| 解析 | `dorm_resource_point_rate`：描述须含「额外」且不含 `%`，资源点取首个 `<$cc.bd_x>`，步长取该标签之前最近的「每」子句里的数字（开头 +0.2 是基础值，不能当步长），加成取「额外」之后第一个数值 |
| 计算 | `floor(池/步长) × Y`；池为**全基建**资源池（本端口径），同宿舍取最高 |
| 落点 | 并入该宿舍的房间级加成 `all_bonus` → 进 changeScale，也进投影 `buff.apCost.all`（×100） |

### 行为验证

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 baseline | 0 写入，orchid（inst 32）档位 405 | 通过 |
| cello（inst 256）站进 `slot_9`（宿舍 12→13 人） | 13 点无声共鸣 → `floor(13/5)=2` 档 × 0.01 + 0.2 基础 = +0.22 点/时 → 405→**427** | 通过 |
| 撤下 cello | 回到 405 | 通过 |

### 验证与成本

- 新增 `crates/dtnext-rules/tests/dorm_resource_recovery.rs`（1 测试，含真实存档 0 写入断言）。
- 全仓 **402 passed / 0 failed / 71 suites**；`cargo build --workspace --all-targets` 0 warning；四冒烟全绿
  （SMOKE OK、SMOKE-MULTI OK、SMOKE-RECOVERY OK recovered 695 ms、SMOKE-BUILDING OK startup 1760 ms / identity 193,017 B → wire 27,915 B）。
- `mood_bench`（release、真实存档）：本切片稳态 **0.748 / 0.971 ms/op**；同机把 `mood.rs` stash 掉的基线 **1.154 ms/op**
  （测量时整机 CPU ~91%），差异属机器负载而不是本切片——本切片只在宿舍循环里多一遍在岗技能的 `额外` 子句匹配。

### 未覆盖

- 资源池按房间局部口径（参考实现）与本端全局口径的差异记录在模块文档。
- 尚未实现：`dorm_hireToRecAll` 的招募位计数、`&tag` 逐目标阵营加成、资源点（热情值）倍率与阈值类条件。
## B 第二十切片：中枢派系资源点产出（`control_mp_bd*`）

### 问题

`control_mp_bd[000]`（灰烬，彩虹小队）、`[010]`（战车，乌萨斯学生自治团）、`control_mp_bd2[000]`
（火龙S黑角，怪物猎人小队）的产出句是「控制中枢内每有 N 名<派系>干员，则 <资源> +M」，其中
「N 名<$cc.」会命中 `resource_point_produce` 里那条给未实现派系计数兜底的 `continue` 守卫，
整条被跳过——中枢再怎么配也产不出情报储备/乌萨斯特饮/木天蓼。

### 实现

| 位置 | 改动 |
| --- | --- |
| `ResourcePointCtx` | 新增 `control_factions: HashMap<String, i64>`（术语 → 控制中枢内命中人数） |
| `control_faction_term` | 取「中枢内每有」之后第一个 `<$cc.g.X>`/`<$cc.tag.X>` → `cc.g.X`/`cc.tag.X` |
| `control_factions` | 只对**控制中枢在岗**成员解析：先看技能描述是否含该句式（无则直接空，真实存档常态不解析），再按 `TermDescriptionDict` 名单做名字匹配计数 |
| `step_after_phrase` | 「每有 N 名」的步长兼容纯数字（官方中枢技能写 `每有1名`，不带 vup 标签） |
| `resource_point_produce` | 在 `名<$cc.` 守卫之前加分支：`gain = M × floor(人数 / N)` |
| 入口 | `resource_pool_from_active` / `write_from_active` 增加 `package: Option<&Package>`（需要的正是术语表与角色名） |

### 行为验证（真实存档 + 真实内容包）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 baseline | 池恰好 `{bd_malist: 64}`，无 `bd_ash` | 通过 |
| 灰烬（inst 134，P2）+ 战车（inst 132，P1）进 `slot_34` | 两名彩虹小队 → `bd_ash = 2`，投影 `CONTROL.slot_34.buff.point.bd_ash = 2`（changed 1） | 通过 |
| 只留战车 | 战车 P1 的 `control_mp_bd[010]` 未激活 → `bd_ash` 缺失 | 通过 |
| 火龙S黑角（inst 225，L1P0 即生效）进 `slot_34` | 1 名怪物猎人小队 × 2 → `bd_felyne = 2` | 通过 |
| 步长用例：3 名、每有 2 名、+2 | `floor(3/2) × 2 = 2` | 通过 |

### 验证与成本

- `crates/dtnext-rules/tests/resource_points.rs` 10 → **13**（新增步长/派系计数单测、彩虹小队与怪物猎人两条真实存档用例）。
- 全仓 **405 passed / 0 failed / 71 suites**；`cargo build --workspace --all-targets` 0 warning。
- 成本：术语名单只在控制中枢成员的技能描述真的含「中枢内每有」时才解析，真实存档（中枢 5 人、无该句式）零额外读取；
  有该句式时多一次 5 人的角色名读取 + 每术语一次名单比对。`mood_bench`（release、真实存档）本切片稳态
  **0.372 ms/op**（首测 7.205 ms 为分区物化），落在历史噪声带 0.276–0.477 内。

### 未覆盖

- 中枢派系技能里的阈值类条件（若/小于/指定干员入驻）与 `&tag` 逐目标阵营口径仍未建模。

## 第三十五切片：无人机购买（`/building/buyLabor`）

### 问题

理智/源石兑换无人机（`building.status.labor`）此前只有被动恢复，没有购买端点；客户端「无人机补充」走
`/building/buyLabor`，未实现时补货按钮无效。参考实现 `building/logic/trading.ts#buyLabor` 是唯一权威口径。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/labor.rs` | 新增 `buy_labor`：`buyCount = buyCount ?? costAp × ratio`；中枢 ≥ 解锁等级走理智、否则源石 1 石 = 10 架；封顶 maxValue |
| `load_constants` | 读 `building_data` 根记录 `clz_Torappu_BuildingData` 的 `ApToLaborRatio`/`ApToLaborUnlockLevel`（缺省 2/4，缺内容包用缺省） |
| `control_level` | 遍历 `building.roomSlots` 取 CONTROL 的最高 level |
| `contracts/endpoints.json` | 新增 client-observed delta 端点（`buyCount` 标 `source: compat`），生成 `buy_labor_body` 与 `Handler::BuyLabor` |
| `crates/dtnext-shard` | `OP_BUY_LABOR = 20`；WAL 先记 `{buyCount, costAp}` 再执行，重放按同一状态重算 |
| `crates/dtnext-net/src/server.rs` | `Handler::BuyLabor` → `ShardRequest::BuyLabor` |

### 行为验证（真实存档 + 真实内容包）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| labor 100/225、ap 853、中枢 5 级，`{"costAp":10}` | 扣 10 理智、+20 架 → 843 / 120 | 通过 |
| labor 220/225，`buyCount = 20` | 只到账 5 架（封顶 225），仍扣 10 理智 | 通过 |
| ap 5、`buyCount = 20` | `applied=false`（NotEnoughResource）、零写入 | 通过 |
| `buyCount = 0` | 拒绝（InvalidCount），防负数绕过余额守卫 | 通过 |
| 中枢降到 3 级、`buyCount = 2` | `androidDiamond` 4→2、劳动值 +20 | 通过 |
| 删除 `building.status.labor` | 拒绝（NoLabor），零写入 | 通过 |
| HTTP：`{"costAp":10}`（真实存档满仓） | 200 identity 无 ts，delta 仅 `status.ap=843`，19ms | 通过 |

### 验证与成本

- `crates/dtnext-rules/tests/labor.rs`（6）、`crates/dtnext-shard/tests/buy_labor.rs`（3，含崩溃重放）、
  `crates/dtnext-net/tests/buy_labor_http.rs`（4）；`smoke-building.ps1` 第十八段。
- 全仓 **418 passed / 0 failed / 74 suites**；`cargo build --workspace --all-targets` 0 warning。
- 成本：一次购买 = 一次 `roomSlots` 遍历（48 槽）+ 三个字段读写，HTTP 端到端 19ms（含进程内分片往返与 gzip 解码路径）。
  `mood_bench`（release、真实存档）0.491 / 0.495 ms/op，落在历史噪声带 `0.276–0.477` 上沿；本切片不触碰心情引擎
  热路径（新模块只在 `/building/buyLabor` 上调用），差异按整机负载解释。

## 第三十六切片：宿舍指派 / 清空（`/building/setPrivateDormOwner`、`/building/cleanRoomSlot`）

### 问题

客户端「宿舍」页的换宿与清床分别走 `/building/setPrivateDormOwner` 与 `/building/cleanRoomSlot`；此前未实现，
私有宿舍（`building.rooms.PRIVATE`）的主人改动无法落库。参考实现 `building/logic/dorm.ts` 是权威口径。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/housing.rs` | 新增 `set_private_dorm_owner`（房间 owners + 新/旧主人 privateRooms 三向同步）与 `clean_room_slot`（charInstIds 全置 -1 后重算 changeScale） |
| `contracts/type-overrides.json` | 第 6 条手工覆盖：服务码路径 `cleanRoomSlot` 保留 Slot 而 CS 类名 `BuildingCleanRoomRequest/Response` 没有，word-boundary 后缀匹配不命中 |
| `contracts/endpoints.json` | 两条 client-observed delta 端点；`charInstId` 为主拼写、`charInsId` 标 `source: client` 兼容，生成 `set_private_dorm_owner_body` / `clean_room_slot_body` 与两个 Handler |
| `crates/dtnext-shard` | `OP_SET_PRIVATE_DORM_OWNER = 21` / `OP_CLEAN_ROOM_SLOT = 22`；WAL 先记 payload 再执行，重放幂等 |
| `crates/dtnext-net/src/server.rs` | 两个 Handler → `ShardRequest::SetPrivateDormOwner` / `CleanRoomSlot`，两者都 200（reject 只 warn 回空 delta） |

### 行为验证（真实存档 + 真实内容包）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| slot_47 主人 1 → 81 | owners=[81]、char1 privateRooms=[]、slot_41 owners=[]、char81 privateRooms=["slot_47"] | 通过 |
| 同上重复提交 / slot_999 / 缺 charInstId | 200 空 delta、`to_bytes()` 不变 | 通过 |
| slot_44（owners=[-1]）指派 81 | owners=[81]，不触碰无关干员 | 通过 |
| slot_28 清空（5 人） | charInstIds 全 -1，char27 changeScale 405 → 0 | 通过 |
| HTTP：`{"slotId":"slot_47","charInsId":81}` | 200 identity 无 ts，delta 三向同步，syncData 持久化，32ms | 通过 |
| HTTP：compat `{"slotId":"slot_44","charInstId":81}` | slot_44 owners=[81]，35ms | 通过 |
| HTTP：5 种 set 畸形 / 4 种 clean 畸形 / 两路径无 secret | 400 BAD_REQUEST / 401 | 通过 |

### 验证与成本

- `crates/dtnext-rules/tests/housing.rs`（8）、`crates/dtnext-shard/tests/housing.rs`（5，含崩溃重放）、
  `crates/dtnext-net/tests/housing_http.rs`（6）；`smoke-building.ps1` 第十九段。
- 全仓 **437 passed / 0 failed / 75 suites**；`cargo build --workspace --all-targets` 0 warning。
- 成本：一次指派 = 至多 48 槽扫描 + 2 个干员对象读写；HTTP 端到端 32ms / 35ms（含进程内分片往返）。
  `mood_bench`（release、真实存档）两次 0.524 / 0.339 ms/op——首测与阶段内其他负载重叠，复测落在历史噪声带
  `0.276–0.477` 内；本切片不在心情热路径上。
> **测试策略（2026-11-05 起）：本项目不写自动化测试，历史章节里的测试文件与通过计数均已移除。**

## 第三十七切片：贸易站订单链路（`settleSale` / `deliveryOrder` / `deliveryBatchOrder` / `accelerateOrder`）

### 问题

贸易站的订单队列此前只有 `refreshed_cwt` 的时间估算：没有订单推进、没有结算入口，玩家点「收取」时客户端会打到
未实现的端点。参考实现 `building/logic/trading.ts` 是权威口径（733 行，含特殊订单与暖机分布，本切片只做主线贵金属/源石线）。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/trading.rs`（新） | `accrue_trading`（`elapsed × (1 + buff.speed)` 推进 `processPoint`、越阈值生成订单到站级上限）、`generate_order`（站级分布 + splitmix64 确定性抽签）、`settle_sale` / `delivery_order` / `delivery_batch` / `accelerate_order`、`load_trading_constants`（goldRate 500 / reduceTimeUnit 180 / orderLimit 6-8-10 均来自内容包，缺省值兜底） |
| `crates/dtnext-shard/src/building.rs` | `tick(...)` 增加 `trading: &TradingConstants` 参数并调用 `accrue_trading`；`refreshed_cwt` 的 TRADING 分支 `processPoint` 改按 `as_f64` 读（旧代码 `as_i64` 对浮点永远 None，退化成 600s 兜底） |
| `crates/dtnext-shard/src/persist.rs` | `OP_SETTLE_SALE = 23` / `OP_DELIVERY_ORDER = 24` / `OP_DELIVERY_BATCH_ORDER = 25` / `OP_ACCELERATE_ORDER = 26`；重放先按记录 ts 推进时间线再调规则层 |
| `crates/dtnext-shard/src/lib.rs` | `ShardWorker.trading` 常量字段；`ShardStore::materialize` / `apply_record` / `building_sync` 全链路透传；4 个 worker 入口 + 4 个 response 方法 |
| `contracts/endpoints.json` | 4 条 client-observed delta 端点（settleSale/accelerateOrder 202，delivery* 200；deliveryBatchOrder 响应补 `delivered`，accelerateOrder 响应带 `result`） |
| `contracts/type-overrides.json` | 第 7/8 条手工覆盖：`/building/deliveryOrder` ↔ `BuildingTradingDeliveryRequest`、`/building/accelerateOrder` ↔ `BuildingTradingLaborAccelRequest`（路径词序与类名不一致） |
| `tools/type-map-gen/src/main.rs` | `parse_field` 修泛型字段解析：按最后一个空白切类型/名字，`public Dictionary<string, List<ItemBundle>> delivered;` 不再被丢字段（否则 deliveryBatchOrder 的 `delivered` layout 无法校验） |
| `crates/dtnext-net/src/server.rs` | 4 个 Handler → 4 个 `ShardRequest`，parse 失败 400，`shard_reply(out, endpoint.status)` 保持 200/202 |

### 行为验证（真实存档 + 真实内容包）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| 真实存档 24h 推进（`BASE_LAST_UPDATE = 1737728926`） | 3 间房推进、生成 4 张单、队列各到上限 10、`next.speed = 1 + buff.speed` | 通过 |
| 贵金属订单形状 | `3003×count → 4001×count×500`，`maxPoint` 按条数 8640/12600/16560 | 通过 |
| 同秒二次推进 / 不同 uid | 幂等 / 确定性抽签逐字节一致 | 通过 |
| `settleSale` 清空 slot_24（9 单） | `stock=[]`、金币增加、其它房不动 | 通过 |
| `deliveryOrder` 缺省 orderId / 未知 orderId | 结算队首 / 空增量 | 通过 |
| `deliveryBatchOrder` slot_24+slot_14 | `delivered` 两键各 9 个 bundle、两房清空 | 通过 |
| `accelerateOrder` cost 3 / 缺省 cost | labor 225→222 并结算；缺省 = ceil(12600/180)=70 | 通过 |
| 无人机不足 / 未知订单 | 零写入、空 delta | 通过 |
| `/building/sync` 在冻结时钟下 | 三间 9/9/8 单 → 10/10/10，slot_24 `next.order` 28233 | 通过 |
| WAL 崩溃重放（settleSale + deliveryBatchOrder 后直接 Drop） | 重启后 syncData 金币与订单队列逐值一致 | 通过 |
| HTTP：4 端点 | 202/200 identity 无 ts、`delivered` 结构、`result:0`、畸形 400 BAD_REQUEST、无 secret 401 | 通过 |

### 验证与成本

- 手工验证（真实存档 + 真实内容包 + 真实 HTTP 服务）：时间线推进、订单形状、结算/交付/加速、WAL 崩溃重放。
- `cargo build --workspace --all-targets` 0 warning。
- 成本：一次 `accrue_trading` = 3 间贸易站扫描 + 至多 4 张订单生成；订单常量在分片启动时读一次内容包。
  HTTP 端到端 settleSale 25-40ms（含进程内分片往返）；本切片不在心情热路径上，`mood_bench` 见提交前实测。

## 第三十八切片：会客室 / 线索（11 端点）

会客室的线索盒子此前没有任何端点：客户端打开会客室会连续打 `getClueBox` / `getDailyClue` / `getMeetingroomReward`
等 11 个 POST，全部落在未实现分支。参考实现 `app/game/modules/building/logic/meeting.ts`（641 行）给出权威口径
（线索形状、上板保留库存、接收计次信用、过期清理）。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/clue.rs`（新） | `load_clue_constants`（`clue_data` 根类 `clz_Torappu_MeetingClueData`：inventoryLimit 10 / outputBasicBonus 20 / transferBonus 20 / recycleBonus 5 / expiredDays 10 / receiveBonus 15-10-5，缺包逐项回退）；`get_daily_clue` / `send_clue` / `send_clue_auto` / `receive_clue_to_stock` / `put_clue_to_the_board(_auto)` / `take_clue_from_board` / `delete_own_clue` / `delete_receive_clue` / `get_clue_box` / `get_meetingroom_reward`；`commit_room` 只写变化的 MEETING 字段（叶子级 delta）、`refresh_clue_flag` 维护 `pushFlags.hasClues`、`roll` 用 splitmix64 做确定性线索抽签 |
| `crates/dtnext-shard/src/lib.rs` | `ShardWorker.clue: ClueConstants`；`materialize` / `apply_record` 全链路透传常量；单入口 `ShardRequest::Clue{uid,now,op,reply}`，worker 先物化 + 写 WAL 再响应；`replay_clue` 按 op 调同一规则函数 |
| `crates/dtnext-shard/src/persist.rs` | `OP_CLUE = 27`（11 端点共用，payload 记 op 与参数，ts = 请求 now） |
| `crates/dtnext-net/src/server.rs` | 11 个 Handler → `ShardRequest::Clue`，parse 失败 400，`shard_reply(out, endpoint.status)` 保持 200/202 |
| `tools/contract-gen/src/main.rs` | 响应字段新增可选 `wire`：`box` 是 Rust 关键字，参数名 `clue_box`、JSON 键 `box` |
| `contracts/endpoints.json` | 11 条 delta 端点；`getClueBox` / `getMeetingroomReward` 自定义响应布局；4 条客户端类型缺失的端点标 `type_source:"internal"`；`sendClue` 的客户端类名是 AutoSendClue 系，字段全标 `compat` |

### 行为验证（真实存档 + 真实内容包 + 真实 HTTP）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `getClueBox`（own 8 / receive 23） | 200、box 31 张、缺 ts 的旧线索补 `now + 10d`，delta 是叶子级长键 | 通过 |
| `getDailyClue` | 202、own 9、`dailyReward = 1#2738#1700000000`（PENGUIN）、socialPoint 58→78、hasClues 1 | 通过 |
| 同日二次 `getDailyClue` | 202、空 delta（已领） | 通过 |
| `putClueToTheBoard` | 202、`board = {BLACKSTEEL: id}`、线索仍在 ownStock 且 `inUse = 1` | 通过 |
| `putClueToTheBoardAuto` | 202、4 个阵营一次上板 | 通过 |
| `takeClueFromBoard` / 未知 type | 200、board 清空 / 200 空 delta | 通过 |
| `sendClue` / `sendClueAuto` | own→receiveStock、uid 改接收方 999、ts 重置、socialPoint +20 | 通过 |
| `receiveClueToStock` | receive→own、当日第 1 张 +15、clueReceiveCount 1 | 通过 |
| `deleteOwnClue` / `deleteReceiveClue` | 202、+5 信用 / 只删 receiveStock | 通过 |
| `getMeetingroomReward` | 200、`rewards[{SOCIAL_PT, count:40}]`、socialPoint 138→178、socialReward 清零；二次空 rewards | 通过 |
| 冻结时钟推后 20 天 `getClueBox` | 23 张接收线索中 2 张过期被清、box 29、ownStock 补 ts | 通过 |
| 畸形 body / 无 secret | 400 BAD_REQUEST / 401 | 通过 |
| 重启 WAL 重放 | daily 线索与 send 线索逐值恢复、box 31 | 通过 |

### 验证与成本

- 手工验证（真实存档 + 真实内容包 + 真实 HTTP 服务）：11 端点全量语义 + 过期清理 + 崩溃重放。
- `cargo build --workspace --all-targets` 0 warning；生成器 `42 endpoints, 348 service codes, 40 covered`。
- 成本：单次请求 1.2-3.2ms（warm，冻结时钟，进程内分片往返；首请求 121ms 属内容包加载）。
  规则层每次只扫描 MEETING 一个槽位并做叶子级写入，不需要重编码 190KB building。
- 线索 id 的随机段用 `(uid, now, 库存)` 的 splitmix64 推导，重放不依赖 RNG 状态。

## 第三十九切片：基建编辑与干员互动（11 端点）

基建的「编辑面」此前几乎全空：信赖点击（gainIntimacy/gainAllIntimacy）、专人宿舍（confirmPrivateDormIntimacy）、
助战报告、缩略图、自定义方案等级、贸易站换策略/换方案/删订单、家具分解共 11 个 POST 都属于未实现分支。
参考实现集中在 `app/game/modules/building/logic/*.ts`（intimacy / diy / trading / furniture）。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/intimacy.rs`（新） | `intimacy_gain`（`max(round(BasicFavorPerDay/60),1)`，官方 12）、`add_favor`（chars 与 charGroup 同步写、不封顶）、`gain_intimacy` / `gain_all_intimacy`（在岗槽位 + `building.assist` 去重）/ `gain_assist_intimacy` / `confirm_private_dorm_intimacy`（抬到 `favor_table.MaxFavor`）；`load_max_favor` 缺包回退 25570 |
| `crates/dtnext-rules/src/furniture.rs`（新） | `load_furniture_index`：遍历 `building_data.CustomData.Furnitures` 的 Key/Value 建 `FurnitureIndex`（2918 条）；`decompose_furniture` 先校验后扣（count -= times）再 `inventory_add`（`ProcessedProductId ?? "30012"` × `ProcessedProductCount ?? 2` × times） |
| `crates/dtnext-rules/src/diy.rs`（新） | `upgrade_diy_level`：只把 `event.building` 写到 `next_daily_boundary(now)`（下个 04:00/16:00），无扣费 |
| `crates/dtnext-rules/src/trading.rs`（追加） | `change_strategy` / `change_sale_solution`（`O_DIAMOND` 需站级 ≥ `TradingStrategyUnlockLevel`=3，不足时忽略策略仍写 `stockLimit`）/ `delete_order`；`TradingConstants` 增 `strategy_unlock_level` |
| `crates/dtnext-shard/src/lib.rs` | `ShardWorker.furniture: Arc<FurnitureIndex>` 与 `max_favor: i64`；11 个 `ShardRequest` 变体；`materialize` / `apply_record` 透传 `FurnitureIndex`；9 个写端点各自 WAL 重放分支（confirm 的 `maxFavor` 记进 payload；gainAllIntimacy 按 `BasicFavorPerDay` 重算） |
| `crates/dtnext-shard/src/persist.rs` | `OP_GAIN_INTIMACY=28` … `OP_WORKSHOP_DECOMPOSITION=36`（getAssistReport / getThumbnailUrl 只读不写 WAL） |
| `crates/dtnext-net/src/server.rs` | 11 个 Handler，parse 失败 400，`shard_reply(out, endpoint.status)` 保持 200/202 |
| `contracts/endpoints.json` | 42 → 53 端点；`changeSaleSolution` 用客户端 `BuildingChangeShopRequest` 并做字段改名（`roomSlotId→slot_id`、`targetFormulaId→strategy`、`solutionCount→stock_limit`）；6 条缺类型的端点标 `type_source:"internal"` |

### 行为验证（真实存档 + 真实内容包 + 真实 HTTP）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `getThumbnailUrl` / `getAssistReport` | 200 `{url:[]}` / 200 四条报告（ts 向前 0/-1/-2/-4 天） | 通过 |
| `gainIntimacy` `{charInstId:4}` | 202、`troop.chars.4.favorPoint` 13778→13790、`charGroup.char_503_rang` 同步 | 通过 |
| `gainAllIntimacy` | 202、`{normal:43, assist:5, privateRelated:0}`（可越过 MaxFavor，与参考实现一致） | 通过 |
| `gainAssistIntimacy` | 202、5 名助战各 +12 | 通过 |
| `confirmPrivateDormIntimacy` `{charInstId:16}` | 200、favor 6457→25570 | 通过 |
| `upgradeDiyLevel` | 202、`event.building=1700035200`（下个 04:00 边界） | 通过 |
| `changeStrategy` / `changeSaleSolution` | 200 / 202、delta `strategy`、`stockLimit=8` | 通过 |
| `deleteOrder` `{orderId:28207}` | 202、stock 9→8，该 instId 消失 | 通过 |
| `workshopDecomposition` `{furniId:furni_warehouse_storageshelf_01, times:2}` | 202、家具 7→5、inventory.3401 26→36 | 通过 |
| 4 种畸形 body / 3 端点无 secret | 400 BAD_REQUEST / 401 | 通过 |
| 重启 WAL 重放（op 28-36） | favor4 13790、favor16 25570、slot_24 `{strategy:O_GOLD, stockLimit:8, stock 8 单}`、家具 5、3401=36 逐字恢复 | 通过 |

### 语义变更：贸易站 `stockLimit` 的所有权

首轮重放验证时 `stockLimit` 保持不住（重启后回到 10、策略看似丢失）：根因是 `accrue_trading` 每个 tick 用站级
`order_limit(level)` 重写 `stockLimit`。改为 `stored_limit.min(order_limit(level)).max(1)` 后删除该写入块——
库存上限由 `changeSaleSolution` 的 `solutionCount` 决定，站级配置只做上限保护；改后 `/building/sync` 与重启重放
都保持 8。

### 验证与成本

- 手工验证（真实存档 + 真实内容包 + 真实 HTTP）：11 端点语义、畸形/鉴权、WAL 崩溃重放（含上述修复）。
- `cargo build --workspace --all-targets` 0 warning；生成器 `53 endpoints, 348 service codes, 51 covered`。
- 成本：首请求（新 uid 物化 + 重放）18-39ms，稳态 2-3ms。`FurnitureIndex` 只在分片启动时构建一次（2918 条），
  家具分解是一次 map 查找 + 两次写入，不触碰 190KB building 的整段重编码。
- 已知限制：真实存档三间贸易站都是 Lv3，`O_DIAMOND` 的站级门控（`< TradingStrategyUnlockLevel` 时忽略策略）
  无法在真实存档上触发，仅由规则层逻辑覆盖。

## 第四十切片：自定义方案 / 预设队列 / 家具锁定 / 无人机加速（5 端点）

第四十切片补齐「无需好友系统」的最后一批 building 端点：DIY 方案读写、预设队列改名/锁定、制造站无人机加速。
参考实现集中在 `D:/develop/DoctorateTs/app/game/modules/building/logic/misc.ts`（changePresetName / editLockQueue /
saveDiyPresetSolution）、`manufacture.ts:287`（changeDiySolution）与 `trading.ts:446`（accelerateSolution）。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/preset.rs`（新） | `change_preset_name`（写 `building.presetQueues[slot].name`）、`edit_lock_queue`（CS `lockPos` → `rooms.DORMITORY[slot].lockQueue`；旧形态 → `presetQueues[slot].locked`；未知槽位 fail-closed）；`preset_queues` / `slot_entry` 整体读改写（子路径写入会命中 Raw 非对象） |
| `crates/dtnext-rules/src/diy.rs`（追加） | `change_diy_solution`（slot_36 → MEETING 只写方案；其余按 roomId 写 `diySolution` + `solution_comfort` 重算 `comfort`）、`save_diy_preset_solution`（key 规则、未知家具 fail-closed、坐标只留 x/y） |
| `crates/dtnext-rules/src/manufacture.rs` | 拆出 `accrue_manufacture_with(&formula)`；新增 `accelerate_solution` / `accelerate_solution_with`：cost×180×(1+speed) 推进度、按 CostPoint 折算产出、缺省立即完成 1 个方案（无人机 `ceil(costPoint/per)`） |
| `crates/dtnext-shard/src/lib.rs` | 5 个 `ShardRequest` 变体与 dispatch；5 个 worker 方法（先 `player_mut` 物化 → WAL → 规则层）；`apply_record` 5 个重放分支；accelerate 先取 `formulaId` 再 `manufact_formulas.get(...).cloned()` 避免整表借用冲突 |
| `crates/dtnext-shard/src/persist.rs` | `OP_CHANGE_PRESET_NAME=37` … `OP_ACCELERATE_SOLUTION=41` |
| `crates/dtnext-net/src/server.rs` | 5 个 Handler（EditLockQueue 把缺省 `Value::Null` 转 `Option`），parse 失败 400，`shard_reply(out, endpoint.status)` |
| `tools/contract-gen/src/main.rs` + `crates/dtnext-contract/src/body.rs` | 新字段类型 `json` / `bool`（`serde_json::Value` / `bool`，accessor `json`/`required_json`/`bool`/`required_bool`；`bool` 接受 true/false 与 0/1，不支持 value 校验） |
| `contracts/endpoints.json` | 53 → **58** 端点；5 条 `type_source:"internal"`；服务码覆盖 51 → **56**（building 46 → 51），`RESPONSE_COUNT` 49 → 54 |

### 行为验证（真实存档 + 真实内容包 + 真实 HTTP）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `changePresetName` `{slotId:slot_25,name:测试一号}` | 202、`presetQueues.slot_25.name=测试一号` | 通过 |
| `editLockQueue` `{lockPos:{slot_28:[0,1,3]}}` | 202、`rooms.DORMITORY.slot_28.lockQueue=[0,1,3]` | 通过 |
| `editLockQueue` `{slotId:slot_28,locked:true}` / `{slotId:slot_99,locked:true}` | 202、`presetQueues.slot_28.locked=true` / 空 delta | 通过 |
| `saveDiyPresetSolution` `{name:我的宿舍,solution:{wallPaper,floor,carpet[{coordinate:{x,y,dir}}]}}` | 202、`diyPresetSolutions["我的宿舍"]`（`coordinate` 只留 x/y） | 通过 |
| `saveDiyPresetSolution` 未知家具 | 202、空 delta 且不落键 | 通过 |
| `changeDiySolution` slot_28 / slot_36 | 200、comfort 5000→**570**（240+240+90）/ 只写 diySolution 不写 comfort | 通过 |
| `accelerateSolution` slot_25 cost=3 | 202、labor 225→**222**、processPoint 2838.7→**3799.9** | 通过 |
| `accelerateSolution` slot_25 无 cost | 202、14 架无人机、labor→**208**、remain 73→72、output 26→27、completeWorkTime=now | 通过 |
| `accelerateSolution` cost=9999 / 未知房间 | 202、空 delta（不扣不写） | 通过 |
| 5 种畸形 body / 无 secret | 400 BAD_REQUEST / 401 | 通过 |
| kill -9 后同 WAL 重启（snapshot_interval_ms=0） | presetQueues、lockQueue、diyPresetSolutions、comfort 570、labor 208、remain 72、output 27、processPoint 0 逐值恢复 | 通过 |

### 验证与成本

- 手工验证（真实存档 + 真实内容包 + 真实 HTTP）：5 端点语义、comfort 与临时探针对拍、加速两条路径、恶意输入、WAL 崩溃重放。
- `cargo build --workspace --all-targets` 0 warning；生成器 `contract-gen: up to date (58 endpoints, 348 service codes, 56 covered)`。
- 成本：单次请求 1-3ms（冻结时钟、进程内分片往返）；方案/锁定/加速都只写叶子路径，不重编码 190KB building。
- 已知取舍：`changeDiySolution` 的 comfort 只按 `FurnitureIndex` 求和（不校验家具是否拥有——参考实现同样不校验）；
  `saveDiyPresetSolution` 未知家具选择静默 no-op（不落键），而非参考实现的 400 FURNITURE_UNKNOWN——可恢复的客户端输入不当作致命错误。

## 第四十一切片：干员特殊化（2 端点）

补齐 building 里不依赖好友系统的最后两个服务码：`upgradeSpecialization` / `completeUpgradeSpecialization`。
参考实现：`D:/develop/DoctorateTs/app/game/modules/building/logic/construction.ts`（起训与领取）与
`building/mastery.ts`（`getSpecCond` / `wisdomRule` / `accumulateWisdom`）。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/specialization.rs`（新） | `spec_cond` 读 `SpecializeLevelUpData[L-1]`（LvlUpTime / LevelUpCost / UnlockCond.Phase）；`upgrade_specialization` 依次门控技能解锁→专精等级→精英化→技能等级→档位配置→phase→房间→他人训练→房间等级→材料，再走武道或写起训状态；`complete_upgrade_specialization` 先 accrue 再要求 `trainee.state==2` 结算并复位；写入只走标量叶子，技能数组整体读改写 |
| `crates/dtnext-rules/src/accrue.rs` | 新增 `accrue_training`（只推进 `state==1` 的 TRAINING：`processPoint += elapsed×speed`，到顶 `state=2` 且把进度钉在 `maxPoint`） |
| `crates/dtnext-rules/src/lib.rs` | 导出 `accrue_training` 与 specialization 的公开类型 |
| `crates/dtnext-shard/src/persist.rs` | `OP_UPGRADE_SPECIALIZATION=42`、`OP_COMPLETE_UPGRADE_SPECIALIZATION=43` |
| `crates/dtnext-shard/src/lib.rs` | 2 个 `ShardRequest` 变体与 worker（先 `player_mut` → WAL → 规则层）、重放分支；`ShardOptions.specialization_time_zero` 逐层传递 |
| `crates/dtnext-shard/src/building.rs` | sync tick 在被动/贸易之后跑 `accrue_training` 并计入 changed |
| `crates/dtnext-net/src/server.rs` | 2 个 Handler（parse 失败 400，规则拒绝仍 202 空 delta） |
| `crates/dtnext-core/src/config.rs` + `crates/dtnext-bin/src/main.rs` | 配置项 `specialization_time_zero`（默认 false，仅本地即时完成验证） |
| `contracts/endpoints.json` | 58 → **60** 端点；服务码覆盖 56 → **58**（building 51 → 53）；`RESPONSE_COUNT` 54 → 56 |

### 行为验证（真实存档 + 真实内容包 + 真实 HTTP）

真实存档事实：char 253 = `char_4087_ines`（精二、mainSkillLvl 7、skills[2]=`skchr_ines_3` 专 0），训练室 `slot_13`
（Lv3，`charInstIds=[129,253]`，教官 129=`char_362_saga`）。为了让 1 级档位材料足额，种子把 inventory 全量置 9999。

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `completeUpgradeSpecialization`（无训练） | 202 空 delta，日志 `reject=Some(NoSkill)` | 通过 |
| `upgradeSpecialization {charInstId:253,skillIndex:2}` ×3（instant=true） | 202、专 1/2/3、`state=0/cwt=-1`、`3303` 9999→9991→9979→9964、第二次 `30064` 9995 | 通过 |
| 第四次 / 未知 charInstId / `{charInstId:"x"}` | 202 空 delta（MaxLevel）/ 202 空 delta（NoChar）/ 400 BAD_REQUEST | 通过 |
| 按时长起训（instant=false） | `state=1,completeUpgradeTime=1700028800`、`trainee{state:1,targetSkill:2,processPoint:0,speed:1,maxPoint:28800}`、`trainer.state=1`、`3303` 9991 | 通过 |
| 训练中调 complete | 202 空 delta（`trainee.state!=2`） | 通过 |
| kill -9 → 同 WAL 重启（snapshot_interval_ms=0） | 重放 1 条记录（`pending_records=1`），时钟 +28801s 后 `/building/sync` → `trainee.state=2, processPoint=28800` | 通过 |
| 随后 complete | 202、`specializeLevel=1,state=0,cwt=-1`、trainee/trainer 复位 `state=3/targetSkill=-1`、材料不二次扣 | 通过 |
| 武道（构造种子：教官 `char_4121_zuole` 精二 + 近卫 `char_010_chen` inst160，`reduceTimeBd.cnt=3`） | 202、`instant=true`、专 1、`buff.reduceTimeBd={cnt:0,activated:false,reset:true}`；随后同一技能可继续起训专二 | 通过 |
| 武道累计（同种子 `cnt=2`，按时长起训 → 崩溃重启 → sync → complete） | 202、专 1、`buff.reduceTimeBd={cnt:3,activated:true,fulltime:true}`（按完成档位 +1 并封顶） | 通过 |
| 畸形 body / 无 secret | 400 BAD_REQUEST / 401 | 通过 |

武道在真实存档上无法触发：全表只有 `char_4121_zuole` 持有 `train_spd_bd&reduceTime`（targets=`WARRIOR`），
而真实存档的训练教官是 `char_362_saga`（只有 `train_spd&profession[010]/[110]`）；因此武道用「种子替换教官
+ 近卫训练对象」的方式验证。首轮构造种子漏了把教官 `evolvePhase` 置 2，buff 未解锁导致按时长起训（`instant=false`），
修正后通过——说明门控与技能解锁条件是真实生效的。

### 验证与成本

- 手工验证（真实存档 + 真实内容包 + 真实 HTTP）：instant / 按时长两条路径、门控拒绝、材料扣减、训练进度到顶、
  WAL 崩溃重放与领取、武道立即完成、畸形与鉴权。
- `cargo build --workspace --all-targets` 0 warning；生成器 `contract-gen: up to date (60 endpoints, 348 service codes, 58 covered)`。
- 成本：单次请求 1-3ms（冻结时钟、进程内分片往返）；只写 `troop.chars` 单角色技能数组与 TRAINING 房间的少量
  标量叶子，不触碰 190KB building 整段重编码。
- 已知取舍：训练时长不做任何加速（协助位 +5%、`train_spd_reduceTime` 满 5 小时 −50%、`train_spd&profession`
  职业加成均未实现），按官方 `LvlUpTime` 计时；客户端只读服务端下发的 `maxPoint/completeUpgradeTime`，表现一致
  但训练偏慢。武道累计按 `mastery.ts::accumulateWisdom` 的「完成档位加点」（+1/+2/+3，上限 3），
  累计时同步 `fulltime=true`、`activated=cnt>=3`（与参考实现一致）。

## 第四十二切片：社交好友（9 端点）

好友系统是 building 留言板/访客/线索好友等 11 个剩余服务码的前置。参考实现：DoctorateTs
`D:/develop/DoctorateTs/app/game/modules/social/`（friend-service / friend-repo / player-data-manager）与
客户端 `PlayerDataDelta` 红点字段 `pushFlags.hasFriendRequest`。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-social/`（新 crate） | `SocialState{players[uid]:PlayerSocial{friends, requests, request_log}}`：`send_request`（自己→已是好友→已有申请→冷却 14400s 顺序校验）、`process_request`（双向登记 + 清收件箱，返回 friendNum）、`delete_friend`（双向 + 清星标）、`set_alias`、`set_star`（仅好友/去重/上限 5）、`friend_ids`/`stars`；拒绝枚举 `SocialReject` 自带中文文案 |
| `crates/dtnext-rules/src/social_profile.rs`（新） | `social_profile(state, uid)` 只读状态拼 FriendDataWithNameCard（nickName/nickNumber/level/avatar/assistCharList/teamV2/board/infoShare/nameCardStyle/medalBoard…），uid 用查询方指定账号覆盖，缺失字段给默认值，引用了不存在干员实例的助战槽跳过 |
| `crates/dtnext-net/src/social.rs`（新） | `SocialStore{path, Mutex<SocialState>}`：`open`（缺文件→默认，损坏→InvalidData 拒绝启动）、`read`、`update`（先改内存再 `<path>.tmp` + rename 整体落盘） |
| `crates/dtnext-net/src/server.rs` | 9 个 Handler + 辅助 `social_profiles`（逐 uid 发 `ShardRequest::SocialProfile`，失败 503）/`json_array`/`json_serialize`/`social_bad_request`（400 + 文案）/`social_delta_reply`；sendFriendRequest 写 store 后给目标发 `SetPushFlag{hasFriendRequest:1}`，processFriendRequest 收件箱清空时给自己发 `SetPushFlag{...,0}` |
| `crates/dtnext-net/src/state.rs` + `crates/dtnext-bin/src/main.rs` + `crates/dtnext-core/src/config.rs` | `ServerState.social: SocialStore`；配置项 `social_path`（默认 `data/social.json`） |
| `crates/dtnext-shard/src/persist.rs` / `lib.rs` | `OP_SET_PUSH_FLAG=44`（payload `{key,value}`）；`ShardRequest::SocialProfile`（只读）与 `SetPushFlag`（先 player_mut 再 WAL 再写）；`ShardWorker::profile_baseline` 缓存非驻留名片模板 |
| `contracts/endpoints.json` | 60 → **69** 端点；服务码覆盖 58 → **67**；`RESPONSE_COUNT` 56 → 65 |

### 行为验证（真实存档 + 真实内容包 + 真实 HTTP，4 个 uid：1001/1002/1003/1004）

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `sendFriendRequest` 1001→1002 | 200、delta `pushFlags.hasFriendRequest=1`（1002 红点） | 通过 |
| `getFriendRequestList` 1002 `{idList:[1001]}` | 200、`requestList[0].uid=1001`、nickName `1w6qn`、assistCharList 3 条、`resultIdList=[1001]` | 通过 |
| 重复申请 1001→1002 | 400、msg「好友请求已发送，请勿重复发送」 | 通过 |
| `processFriendRequest` 1002 接受 1001 | 200、`friendNum=1`、delta `pushFlags.hasFriendRequest=0`（红点清） | 通过 |
| 接受后收件箱 | `social.json` 里 `1002.requests` 为空、`friends` 1 条 | 通过 |
| `getFriendList` 1001 `{idList:[1002]}` | 200、friends[0].uid=1002、`friendAlias=[""]`、`resultIdList=[1002]` | 通过 |
| `setFriendAlias` 1001→1002「小号」后再读 | 200；`friendAlias[0]="小号"` | 通过 |
| `setStarFriendList` `[1002,1001,1002,nope]` | 200、`result=0`、`newIdList=["1002"]`（去重/剔除非好友/剔除自己） | 通过 |
| `searchPlayer` `[1002,1003]` | 200（envelope plain）、`friendStatusList=[2,0]`、`resultIdList=[1002,1003]` | 通过 |
| 1003→1001 申请后 `searchPlayer` 1001 | `friendStatusList=[1]`（已发送） | 通过 |
| 1001→1003 申请、1003 拒绝（action=0）、1001 再申请 | 200 `friendNum=0`；再次申请 400「申请过于频繁」（14400s 冷却，requestLog 与申请行解耦） | 通过 |
| 自己申请自己 | 400「不能向自己发送好友请求」 | 通过 |
| `{friendId:123}` / 非 JSON | 400 BAD_REQUEST「请求体格式错误」 | 通过 |
| 无 secret | 401 | 通过 |
| `deleteFriend` 1001→1002 | 200；双方 `friendAlias` 清空、`searchPlayer` 状态回 0、星标一起清 | 通过 |
| `getFriendAndRequestSendList` 1003 `{idList:[1001]}` | 200、friends[0].uid=1001、`resultIdList=[1001]`（复用好友列表形状） | 通过 |
| `social.json` 内容 | `players[uid]{friends,requests,requestLog}` 键名与参考实现一致；`request_log` 保留被拒绝/被处理的申请（冷却基准） | 通过 |
| 1004→1002 申请后 kill -9 → 同 WAL 重启（snapshot_interval_ms=0） | 重启后 `processFriendRequest` 1002 接受 1004：`friendNum=1` 且 delta 红点 `1→0`（WAL 重放 OP_SET_PUSH_FLAG 生效） | 通过 |
| 好友图跨重启 | `getFriendList` 双向仍返回备注/好友行（SocialStore 独立落盘，不依赖玩家快照） | 通过 |

### 验证与成本

- 手工验证：18 组检查（申请/接受/拒绝/删除/备注/星标/搜索/冷却/自申请/畸形/鉴权/持久化/崩溃重放）全部通过，脚本 `tmp/slice42-verify.ps1`（临时物，已删）。
- `cargo build --workspace --all-targets` 0 warning；生成器 `contract-gen: up to date (69 endpoints, 348 service codes, 67 covered)`。
- 性能（release 未测，debug 实测，冻结时钟、进程内分片往返）：
  - 首次社交请求（含一次性种子基线构建）约 89ms；之后 `getFriendList` 稳态 **p50 0.53ms / p95 0.84ms / mean 0.57ms**；
  - 首次写入（`sendFriendRequest`，含目标玩家物化）约 36ms；已驻留玩家的 `processFriendRequest` 约 2.2ms；
  - 优化点：初版 `social_profile` 对每个非驻留 uid 都 `PlayerSeed::load()` 重新解析 1.3MB 存档并重算名片，实测
    **65ms/次**（好友列表 10 个陌生 id 会到 650ms）。改为按分片缓存一次模板（`ShardWorker::profile_baseline`，
    只替换 uid 字段）后降到 0.53ms/次——名片内容本来就只来自只读种子，模板化不改变语义。
- 已知取舍：非驻留账号名片回退种子基线（不物化陌生 uid，避免好友列表/搜索把陌生账号全部拉进分片内存）；
  重启后尚未登录的玩家名片暂时是种子基线（不含 WAL 增量），玩家下次登录即恢复实时状态。
  好友上限/在线状态/访客等跨分片能力需按 design §3.5 的副本索引与命令消息改造，本切片先做单进程 SocialStore。

## 第四十三切片：留言板（5 端点）

会客室（MEETING）首槽的留言板/情报分享。参考实现：DoctorateTs `app/game/modules/building/routes.ts`（confirmMessageBoardReward /
getMessageBoardContent / getOthersMessageBoardContent / sendEmoji / startInfoShare）与 `logic/misc.ts` 同名函数、`logic/meeting.ts`
的 `_accrueCharAp` / `_infoShareReward`；常数来自内容包 `clue_data.MessageLeaveBoardConstData` 与 `building_data.Credit*`。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/meeting_board.rs`（新） | `MeetingBoardConstants`（visitor_bonus=30 / visitor_bonus_limit=300 / credit_*，来自内容包，缺省夹在常量里）、`BoardContent`、`empty_board`、`default_message_leave`、`get_message_board_content`（懒初始化 + lastShowTs 推进，整字段读改写）、`others_message_board_content`（只读）、`confirm_message_board_reward`、`start_info_share`（accrue_char_ap + infoShare 读改写） |
| `crates/dtnext-rules/src/accrue.rs` | `accrue_char_ap` 改 `pub`（startInfoShare 复用；lastApAddTime 必推进） |
| `crates/dtnext-shard/src/lib.rs` | 复用 `OP_CLUE=27`：`ClueOp` 加 `BoardContent`/`ConfirmBoardReward`/`StartInfoShare`（op 名 messageBoardContent/confirmBoardReward/startInfoShare），`clue_response` 三臂 + `replay_clue` 三臂；新增只读 `ShardRequest::MessageBoardSnapshot{uid,reply}` 与 `ShardWorker::board_baseline`（非驻留玩家回退种子模板，按分片缓存） |
| `crates/dtnext-net/src/server.rs` | 5 个 Handler：3 个转发 `ClueOp`；getOthers 走目标分片快照拼四字段（delta 恒空）；sendEmoji 本地 202 纯透传 |
| `contracts/endpoints.json` | 69 → **74** 端点；服务码覆盖 67 → **72**（building 53 → 58）；`RESPONSE_COUNT` 65 → 70 |

### 行为验证（构造种子 + 真实内容包 + 真实 HTTP，冻结时钟 1700000000）

种子来自真实存档 `D:/develop/DoctorateTs/data/user/databases/1.json`，只改 MEETING.slot_36：
`messageLeave={inUse:true,lastVisitTs:1700000000,lastShowTs:0,lastUpdateSpTs:1700000000,sp:{lastWeek:120,lastWeekSum:0,thisWeek:150,thisWeekSum:60}}`、
`infoShare={ts:0,reward:1}`、`socialReward={daily:0,search:40}`、`status.socialPoint=58`。

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `getMessageBoardContent` `{}` | 200、`weeklyVisit=150/lastWeekVisit=0/lastWeekSpReward=120`、`lastShowTs=1700000000`、delta 写 `messageLeave.lastShowTs` | 通过 |
| 重复调用（冻结时钟） | 200 同值、`playerDataDelta.modified={}`（无二次写入） | 通过 |
| `confirmMessageBoardReward` `{}` | 200、`reward=[{SOCIAL_PT,count:120}]`、`status.socialPoint 58→178`、`sp.lastWeek=0/lastWeekSum=120` | 通过 |
| 再 confirm | 200、`reward=[]`、空 delta | 通过 |
| `startInfoShare` `{}` | 202、delta 写 `infoShare{ts:1700000000,reward:1}`（socialReward.search=40>0） | 通过 |
| `getOthersMessageBoardContent` `{uid:"1002"}` | 200、`weeklyVisit=150`、`lastShowTs=0`（非驻留走种子基线）、delta 空 | 通过 |
| `getOthersMessageBoardContent` `{}` / `{friendId:"1"}` | 200 空板、`lastShowTs=1700000000` | 通过 |
| `sendEmoji` `{friendId:"1002",emoji:"1"}` | 202、空 delta | 通过 |
| `sendEmoji` `{}` / `{friendId:1,emoji:2}` | 400 BAD_REQUEST「请求体格式错误」 | 通过 |
| 非 JSON body（board/getOthers） | 400 BAD_REQUEST | 通过 |
| 无 secret | 401 | 通过 |
| kill -9 后同 WAL 重启（snapshot_interval_ms=0，6 条记录） | `lastWeekVisit=120/lastWeekSpReward=0`、`lastShowTs` 已推进、重复调用空 delta、confirm `[]`、start 空 delta | 通过 |

### 验证与成本

- 手工验证：上表 12 组（含双端点畸形/鉴权与崩溃重放），脚本为临时物（`tmp/slice43-*`，已删）。
- `cargo build --workspace --all-targets` 0 warning；生成器 `contract-gen: up to date (74 endpoints, 348 service codes, 72 covered)`。
- 性能（debug、冻结时钟、进程内分片）：首次 board 调用约 12ms（含玩家物化 + 内容包常数加载），之后 2-4ms；
  getOthers 非驻留首次含模板基线构建（与好友名片同一次缓存），之后单次 <1ms；本切片不在秒级热路径上。
- 已知取舍：访客明细（`thisWeekVisitors/lastWeekVisitors/todayVisit`）恒空/0——参考实现维护好友访客时间线，
  本项目尚未记录访问事件，等 43b 的 `visitBuilding` 落地后再补；任务事件（`StartInfoShare`）不 emit（无任务系统）；
  `sendEmoji` 不落任何表情记录（参考实现亦不落，纯透传）。

## 第四十四切片：会客室社交读取 / 访客（5 端点，building 64/64）

本切片补齐 building 域最后 5 个 POST 服务码（含 visitBuilding 的 2 个别名码），building 域覆盖率达到 **64/64**。
参考实现：DoctorateTs `app/game/modules/building/logic/meeting.ts`（getClueFriendList / getInfoShareReward）、
`logic/misc.ts`（getInfoShareVisitorsNum / getRecentVisitors / visitBuilding）、`logic/accrue.ts`
（_accumulateSearchCredit / _meetingCreditPerVisit / _infoShareReward）；访客口径统一为「好友列表」。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/meeting_board.rs` | 新增 `meeting_credit_per_visit`（building_data.MeetingData.Phases[level-1].FriendSlotInc，缺省 CreditGuaranteed）、`get_info_share_reward`（accrue_char_ap + infoShare{ts,reward} + socialReward.search 按访客数累积封顶 creditInitiativeLimit）、`visit_building`（+visitorBonus、visitCreditDay/Count/Ids 每日 10 次与同好友 1 次限次）；三者的 package 参数都是 `Option<&Package>`（无内容包回退官方缺省，重放安全） |
| `crates/dtnext-shard/src/lib.rs` | `ClueOp::InfoShareReward{friend_count}`（payload `{"op":"infoShareReward","friendCount":N}`，复用 OP_CLUE=27；响应只回 delta 内层片段）；新增 `ShardRequest::VisitBuilding` + `OP_VISIT_BUILDING=45`（payload `{friendId}`，先 player_mut 再 WAL 再执行）；`clue_response` 增加 package 参数；`replay_clue` 与 OP_VISIT_BUILDING 重放走同一 rules 函数（now=记录 ts） |
| `crates/dtnext-net/src/server.rs` | 5 个 Handler + 好友名片助手（`social_friend_ids`/`social_friend_profiles`/三个条目构造函数）：4 个读端点用 `social_profiles` 拼 uid/nickName/nickNumber/level/secretary/secretarySkinId/registerTs，getInfoShareReward 先算 list 再发 Clue op 并用 `social_delta_reply` 拼 list+delta；visitBuilding 先做「真实好友」fail-closed 校验（自访/陌生 uid/空 → 202 空 delta） |
| `contracts/endpoints.json` | 74 → **79** 端点；服务码覆盖 72 → **78**（building 58 → **64**，100%）；`RESPONSE_COUNT` 70 → 75 |

### 行为验证（真实存档 + 真实内容包 + dev 多 uid，冻结时钟 1700000000）

种子 = 真实存档（只把 MEETING.slot_36.infoShare.ts 归 0）；uid 1001 通过 `sendFriendRequest`/`processFriendRequest` 与
1002/1003/1004 建好友。

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `getInfoShareVisitorsNum` | 200、`num=2` | 通过 |
| `getClueFriendList` | 200、`result[0/1]={uid:1002/1003, nickName:"1w6qn", nickNumber:"5561", level:112}` | 通过 |
| `getRecentVisitors` | 200、visitors 2 条，含 secretary `char_1012_skadi2`、secretarySkinId `char_1012_skadi2#2`、ts=1588414598 | 通过 |
| `getInfoShareReward`（2 好友） | 200、list 2 条（alias null、avatar `{type:"ASSISTANT",id:"char_1012_skadi2#1"}`）、delta `socialReward.search 40→100`（40+2×35 封顶）、`infoShare{ts:1700000000,reward:1}` | 通过 |
| 再调 getInfoShareReward | 200 同 list、空 delta（search 已封顶、infoShare 未变） | 通过 |
| `visitBuilding` 1002 → 1003 | 202、socialPoint 58→88→118、visitCreditDay=19675、count 1→2、ids 累积 | 通过 |
| 同日重复访问 1002 / 陌生 9999 / 自访 1001 | 202 空 delta（不写状态） | 通过 |
| `visitBuilding` `{}` | 400 BAD_REQUEST | 通过 |
| 4 个读端点畸形 body | 400 BAD_REQUEST | 通过 |
| 无 secret | 401 | 通过 |
| kill -9 后同 WAL 重启（9 条记录、无重放告警） | 重复访问 1002/1003 仍空 delta（count/ids 已重放）；再访问新好友 1004 → socialPoint **148**、count 3、ids 3 条（证明重放起点正确） | 通过 |
| frozen_time +86400 再重启 | visitCreditDay 19676、count 重置 1、访问 1002 → socialPoint 178；同日再访空 delta | 通过 |

### 验证与成本

- `cargo build --workspace --all-targets` 0 warning；`cargo run -q -p contract-gen -- --report`：
  `covered service codes: 78 / 348`，`building 64 64 100%`。
- 性能（debug、冻结时钟、单分片）：`getInfoShareVisitorsNum` <1ms；`getClueFriendList`/`getRecentVisitors` 首访约
  3-5ms（含非驻留好友名片模板一次性构建，之后 p50 <1ms）；`getInfoShareReward` 约 2-4ms（含玩家物化与 AP 结算）；
  `visitBuilding` 稳态 <1ms。均不在秒级热路径。
- 已知取舍：任务事件（VisitBuilding/StartInfoShare）不 emit（无任务系统）；访客 = 好友列表，无真实访问时间线，
  留言板访客明细（thisWeekVisitors/lastWeekVisitors/todayVisit）维持空/0；跨日判定用 WAL 记录 ts，重放与实时一致。

## 第四十五切片：building/sync 每 tick 深拷贝消除（性能）

实时时钟口径下 building/sync 的 CPU 成本此前约 **3.5ms/玩家/秒**，其中最大的一块不是业务计算，而是每 tick 对
大分区做整对象深拷贝。本切片把 tick 路径上的读写全部改成「键集合 + 标量叶子」，行为不变。

### 剖面（release、真实存档、临时 `eprintln!` instrumentation，验完已移除）

| 阶段 | 优化前 | 优化后 | 说明 |
| --- | ---: | ---: | --- |
| 被动结算（312 干员 AP） | 2.0-4.5 ms | **0.5-1.6 ms** | `accrue_char_ap` 原先 `player.get(["building","chars"])` 克隆 76,769B / 312 人云对象（1.2-1.8ms），AP 循环本身只 0.2-0.5ms |
| 被动结算（48 人信赖） | 0.5-1.5 ms | 含在上面 | `accrue_favor` 原先逐人克隆 `building.chars`/`troop.chars`/`charGroup` 对象 |
| 房间倒计时 | 0.2-1.0 ms | **0.02-0.115 ms** | `tick` 原先克隆 `building.rooms`（32,412B） |
| tick 合计 | 2.9-5.6 ms | **约 1.5 ms** | 典型值 |

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/accrue.rs` | `accrue_char_ap`：`player.object_keys(["building","chars"])` 取 instId，再逐标量 `get_f64/get_str/set_value`（`lastApAddTime`/`changeScale`/`ap`），不再克隆整个 chars。`accrue_favor` 同样改为「先取 target 列表 → 取 `building.chars`/`troop.chars`/`troop.charGroup` 的键集合做存在性判断 → 逐标量读改写」，不再按人克隆对象 |
| `crates/dtnext-shard/src/building.rs` | `tick` 用 `object_keys` 逐层遍历 `rooms → roomType → slotId`，房间字段按标量叶子读；`tick_manufacture` 去掉 `room: &Map<String,Value>` 参数改为内部标量读；`refreshed_cwt` 改为 `(player, rtype, slot_id, ts)` |

### 踩坑：整体写回的 `Value::Object` 会塌成原始字节叶子

新代码改成读 live state 后，TRADING 的 `completeWorkTime` 与旧实现不一致（1800000001 vs 1800000600）：
`accrue_trading` 用 `state.set_value(&tr_path(slot_id,"next"), Value::Object(next))` 整体写回，`PlayerState`
把非整数 JSON 落成 `Val::Raw` 字节叶子，之后 `get_i64([... "next","maxPoint"])` 读不进去 → 走 600s 兜底。
旧实现因为克隆了 `building.rooms`（Raw 重新解析成对象）才“碰巧”正确。修法：TRADING 分支整体克隆 `next` 这个
小子对象再读 `maxPoint/processPoint/speed`；MANUFACTURE 的 `buff.speed` 同样整体读 `buff` 小子对象。

### 等价性验证（禁测试政策：新旧二进制对拍，不写自动化测试）

- 取旧实现编译产物 `tmp/perf-old.exe`（`git stash` → release build → 复制 → `stash pop`），新实现 `tmp/perf-new.exe`。
- 冻结时刻对拍：frozen_time ∈ {1700000000, 1800000000, 1900000000}，各起一次服务端、同 uid 连续 2 次
  `POST /building/sync`。三组响应体长度 192,499 / 193,639 / 193,645 B 完全相同，两次调用字节一致（缓存命中路径）；
  新旧 JSON 逐字段深比较 **全部 IDENTICAL**（含 TRADING 倒计时、event.building）。
- 两次 tick 的 WAL 重放对拍：旧二进制在 T1=1700000000 打一 tick 并 kill（只留 WAL），复制日志后分别用旧/新二进制
  在 T2=1700003600 重放再打第二 tick；两份响应 **逐字段一致**，`event.building` 从 T1 的 1700000833 推进到
  1700004433（证明第二 tick 确实作用于重放后的状态），服务端日志无重放告警。

### 负载（release、本机回环、同一轮对照）

| 口径 | 旧实现 | 新实现 |
| --- | ---: | ---: |
| 冻结时钟 500 玩家混合（cache-hit 门槛） | 44,822 rps；syncData p99 3.60ms / buildingSync p99 3.19ms | **46,573 rps**；syncData p99 3.61ms / buildingSync p99 3.32ms（门槛仍是 p99 ≤20ms，通过） |
| 实时 1000 req/s 混合（4 分片，`-Mix config/bench-m2-realtime.json -RealTime -Rate 1000`） | buildingSync p50 4.59ms / p99 33.44ms；syncStatus p99 22.59ms；syncData p99 21.47ms | buildingSync p50 **3.06ms** / p99 **22.30ms**（−33%）；syncStatus p99 **12.30ms**；syncData p99 **19.98ms** |
| 失败数 | 0 | 0 |

- 冻结口径新旧差异在噪声内（缓存命中路径本切片未触碰），实时口径单请求延迟降约三分之一；按 tick 1.5ms + 编码/压缩
  计算，单分片线程的实时容量从约 285 玩家 @1Hz 提升到约 **400-450 玩家 @1Hz**（估算值）。
- 仍未做：`event.building` 每秒都变导致 (ts, version) 缓存每秒失效，接下来是「按分区缓存编码结果 + 结算/生产完成时
  主动失效」，否则光靠压 tick 成本收益递减。

## 第四十六切片：社交剩余 4 端点（social 13/13）

本切片补齐 social 域最后 4 个 POST 服务码（`getSortListInfo` / `receiveSocialPoint` / `setAssistCharList` /
`setCardShowMedal`），social 覆盖率 **13/13**。参考实现：DoctorateTs `app/game/modules/social/social-manager.ts`
（:125 / :234 / :253 / :391）与 `social-actions.ts`。

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/social_ops.rs` | 新增：`set_assist_char_list`（校验 troop.chars 存在后整段写 social.assistCharList）、`set_card_show_medal`（类型校验 → medal_table 模板组查找 → AdvancedMedal 展开 → medal.medals 过滤 → 写 social.medalBoard 整对象）、`receive_social_point`（canReceive=0 → 0；否则 assist+comfort 计入 status.socialPoint 并清零） |
| `crates/dtnext-shard/src/lib.rs` | `ShardRequest::SetAssistCharList` / `SetCardShowMedal` / `ReceiveSocialPoint` + dispatch + PlayerWorker 响应（take_delta_part + 契约 body）；apply_record 重放 46/47/48；写路径先 player_mut 再 WAL |
| `crates/dtnext-net/src/server.rs` | 4 个 Handler：getSortListInfo 按 type 0/1/2 拼 result（social_profiles + profile_pick 裁剪）并附 starFriendList；三个写端点 send_to_shard；新增 `profile_pick` 助手 |
| `contracts/endpoints.json` | 79 → **83** 端点；服务码覆盖 78 → **82**（social 9 → **13/13**）；RESPONSE_COUNT 75 → 79 |

### 踩坑

- contract-gen 对 `type` 字段名生成 Rust 关键字参数，契约里一律用 `board_type` / `service_type` 并以
  `"wire":["type"]` 映射线名，生成物才不触发 `r#type` 特判。
- `medal_table.MedalTypeData` 是 `vec<dict__string__clz_Torappu_MedalTypeData>`：`package.record("medal_table","MedalTypeData",key)`
  取到的是内层 value 类而不是 dict 类，模板组枚举必须走 `root_record("medal_table","clz_Torappu_MedalData")` 的
  `list("MedalTypeData")` 逐项 `table()`；单枚勋章查 `record("medal_table","MedalList",id)` 可用。
- 名片里的 `medalBoard` 是投影格式（`template:{groupId,medalList}`），与存档里的 `template:"<group>"` 不同，
  验证时必须按投影形状断言。

### 行为验证（真实存档 + 真实内容包 + dev 多 uid，冻结时钟 1700000000）

种子 = 真实存档（只把 `social.yesterdayReward.canReceive` 改 1，assist/comfort 保持 50/200，socialPoint 58）；
uid 1001 与 1002/1003 建好友、1004 向 1001 发申请、1001 星标 1002。

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `receiveSocialPoint` | 200、socialPoint 58→**308**、yesterdayReward 三项清零、reward `[]` | 通过 |
| 再调 receiveSocialPoint | 200 空增量（modified 无键） | 通过 |
| `setAssistCharList` [81,138] | 200、delta `social.assistCharList` 2 条 | 通过 |
| 未知 charInstId 987654321 / 非数组 | 400「未知干员实例: 987654321」/ 400 | 通过 |
| `setCardShowMedal` TEMPLATE medalGroupRogue02 | 200、medalBoard `{type:"TEMPLATE",custom:null,template:"medalGroupRogue02"}`、templateMedalList 13 枚（含 `medal_rogue_2_115`） | 通过 |
| CUSTOM "1" / EMPTY | 200、medalBoard 逐字段（custom "1"、template ""、list []） | 通过 |
| 未知 type BOGUS / 未知模板组 medalGroupBogus / 缺字段 | 400 文案对应 | 通过 |
| `getSortListInfo` type1 sortKeyList ["nickName","level"] | 200、result 2 条（键集 level/nickName/uid）、starFriendList ["1002"] | 通过 |
| type2 | 200、result 1 条 uid 1004 完整名片 | 通过 |
| type0 param nickName 1w6qn / nickNumber 5561 | 200、result 4 条只含 uid+level | 通过 |
| type9 | 200、result [] | 通过 |
| 每位玩家独立 social 分区 | 1002 setAssist [81] 后自己的名片 1 条、1001 名片仍 2 条 | 通过 |
| kill -9 后同 WAL 重启 | `/account/syncData` 复演 socialPoint 308、yesterdayReward 清零、assist [81,138,79]、medalBoard 13 枚；receiveSocialPoint 仍空增量；好友图/星标/申请跨重启保持；1002 物化后助战 1 条（懒重放） | 通过 |

### 验证与成本

- `cargo build --workspace --all-targets` 0 warning；`contract-gen --check` 一致（83 endpoints / 82 covered）。
- 单次延迟（debug、冻结时钟、单分片、单连接 HttpClient、25 次）：`getSortListInfo` type1 p50 2.79ms / p95 3.61ms、
  type0 p50 4.68ms / p95 5.17ms（4 个候选名片）；`getFriendList` p50 2.45ms；`receiveSocialPoint`（空）p50 0.52ms、
  `setAssistCharList` p50 0.63ms、`setCardShowMedal` TEMPLATE p50 1.31ms / EMPTY p50 0.54ms。均不在秒级热路径。
- 已知取舍：type 0 搜索候选限于已登记账号（SocialStore 里出现过的 uid），不是全服账号库；重放是懒物化——
  非驻留账号只读名片走种子基线，目标账号被写请求物化后才体现其 WAL 写入（与 42-45 切片一致）。

## 第四十七切片：user 域基础端点（8 个）

### 实现

| 端点 | 规则层 | 语义要点 |
| --- | --- | --- |
| `changeSecretary` | `user_profile::change_secretary` | 实例不存在 → 静默 no-op；存在写 `status.secretary`/`secretarySkinId` |
| `changeAvatar` | `user_profile::change_avatar` | 内容包 `display_meta_table.PlayerAvatarData.AvatarList` 校验 id，未知 400；整体写 `status.avatar` |
| `changeResume` | `user_profile::change_resume` | 直接写 `status.resume`，回 `result:0` |
| `bindNickName` | `user_profile::bind_nick_name` / `evaluate_nick_name` | 0 通过、1 空或 >16、2 特殊字符、3 敏感词；仅 0 写入 |
| `useRenameCard` | `user_profile::use_rename_card` | 先 `check_use_item` 扣 1 张改名卡，再写昵称 |
| `buyAp` | `user_profile::buy_ap` | 每日额度（缺省 10，日界按 `lastRefreshTs` 惰性重置）、扣至纯源石（`ApBuyCost`）、发 `OneDiamondAp` AP；额度 0 回 `result:1` |
| `exchangeDiamondShard` | `user_profile::exchange_diamond_shard` | `count<=0` 400；余额不足回 `{result:1,errMsg}`；成功扣源石 + `count×DiamondToShdRate` 碎片 |
| `useItems` | `user_profile::parse_use_item_commands` / `use_items` | 整批 `check_use_item` 预检后逐项 `use_item`；回礼包产物 `items` |

配套改动：`crates/dtnext-rules/src/item.rs` 拆出 `check_use_item`/`item_meta`/`grant_ap`；`grant_ap` 先按
`lastApAddTime` 做自然恢复（封顶 `maxAp`）再叠加物品量，**物品 AP 不再封顶**（参考实现语义）——真实存档
`ap=853 > maxAp=178` 时旧逻辑 `min(cur+qty,max)` 会 0 发放，`/user/useItem` 与 `buyAp` 都走新路径。
WAL 新增 `OP_CHANGE_SECRETARY=49` … `OP_USE_ITEMS=56`；net 侧 8 个 handler 直连分片，`useItems` 在 reactor
侧先按同口径挡非数组/非整数 `cnt`（net 不依赖 rules）。契约 83 → **91** 端点（服务码覆盖 82 → **90**，
user 1 → 9/23，`RESPONSE_COUNT` 79 → 87）。

### 行为验证（真实存档 + 内容包 + 单 uid，冻结时钟 1700000000）

种子 = 真实存档复制，只把 `status.lastRefreshTs` 改为 1700000000（保证日界确定）。

| 用例 | 期望 | 结果 |
| --- | --- | --- |
| `changeSecretary` inst 1 | 200、delta 写 `status.secretary=char_002_amiya` + `secretarySkinId=char_002_amiya#1` | 通过 |
| `changeSecretary` inst 999999 | 200、空增量、状态不变 | 通过 |
| `changeAvatar` id `avatar_bogus_99` | 400「未知头像: avatar_bogus_99」 | 通过 |
| `changeAvatar` `avatar_special_35` | 200、`status.avatar={type,id}`；type 不校验（ICON2 也照写，随后还原） | 通过 |
| `changeResume` | 200、`result:0`、delta 写 `status.resume` | 通过 |
| `bindNickName` `admin` / 中文「slice47名字」 / 17 字符 | 200、result 3 / 0 / 1；仅 0 写入 | 通过 |
| `useRenameCard` renamingCard inst 89 | 200、`result:0`、昵称变成请求值、`consumable.renamingCard[89].count` 1→0 | 通过 |
| 再次 `useRenameCard` inst 89 | 400「物品不足：ID信息更新卡」 | 通过 |
| `buyAp` ×2 | ap 853→988→**1123**（超过 maxAp 178）、androidDiamond 4→3→2、`buyApRemainTimes` 10→9→8、`lastRefreshTs=now` | 通过 |
| 钻石 0 时 `buyAp` | 400「至纯源石不足」且 remain 不变 | 通过 |
| `buyApRemainTimes=0` 种子 | 200 `{result:1}`，ap/钻石/remain 全不变 | 通过 |
| `exchangeDiamondShard` count 5（钻石 2） | 200 `{result:1,errMsg}`、状态不变 | 通过 |
| `exchangeDiamondShard` count 2 | 200、钻石 2→0、`diamondShard` 1570→**1930** | 通过 |
| `exchangeDiamondShard` count 0 | 400「非法参数」 | 通过 |
| `useItems` 非数组 / `cnt=0` | 400 | 通过 |
| `useItems` `[{3003,2},{3303,1}]` | 200、`items` 存在、inventory `3003` 2140→2138、`3303` 154→153 | 通过 |
| `useItems` `[]` | 200、`items:[]` | 通过 |
| 缺 secret / 畸形 body | 401 / 400 | 通过 |
| kill -9 → 同 WAL 重启（`pending_records=31`） | ap 1123、钻石 0、碎片 1930、remain 8、昵称「改名成功」、头像、改名卡计数逐值复演；重放只报原始请求本应失败的 4 条告警（未知头像/物品不足/非法参数/至纯源石不足） | 通过 |
| 重放后实时写 | changeResume 生效、buyAp 仍 400、exchange 仍 insufficient、useItems 3003 −1 | 通过 |

### 验证与成本

- `cargo build --workspace --all-targets` 0 warning；`contract-gen --check` 一致（91 endpoints / 90 covered）。
- 单次延迟（**release**、冻结时钟、单分片、单连接、`curl.exe` 40 次、perf 种子 diamond 1000 / remain 1000 / 60 张改名卡）：

| 端点 | p50 |
| --- | --- |
| `changeSecretary`（写） | 0.61ms |
| `changeAvatar`（写） | 0.59ms |
| `changeResume`（写） | 0.58ms |
| `bindNickName`（写） | 0.77ms |
| `useRenameCard`（成功路径） | 0.56ms |
| `buyAp`（成功路径） | 0.68ms |
| `exchangeDiamondShard`（成功路径） | 0.61ms |
| `useItems`（空数组） | 0.61ms |

p95 17-25ms 全为连接建立/客户端噪声（`curl` 一次一连接），与既有端点同量级；用 PowerShell
`Invoke-WebRequest` 测得 ~6.5ms 是客户端开销，不可用于服务端结论。8 个端点都是 O(1) 标量写 +
一次 delta 编码，不在秒级热路径（building/sync）上。
- 已知取舍：① 每日刷新只实现 buyAp 额度这一项，`dailyRefresh` 的其它内容（信用/任务等）未做；
  ② 头像只校验 `AvatarList` 的 id、不校验 type；③ `useRenameCard` 不校验昵称内容（参考实现亦如此）；
  ④ SDK 会话类端点（auth/login/register/sms/phone/idcard/agreement）本地私服不需要，保持未实现；
  ⑤ 重放是懒物化（非驻留账号只读走种子基线），与 42-46 切片一致。

---

## 第四十八切片：building/sync 单遍装配 + 信赖查找收敛

动机：M2 验收的「按分区缓存编码结果 + 事件驱动缓存失效」第一项。第四十五切片已把每秒 tick 的深拷贝消除
（tick 2.9-5.6ms → 约 1.5ms），本轮继续压实时口径的剩余固定成本（delta 装配与逐人查找）。

### 1. 剖析（基线，instrumented release、实时时钟、1Hz、14 次）

| 阶段 | 成本 | 备注 |
| --- | --- | --- |
| tick.被动 | 0.79-1.21ms | 充能 + AP（312 人，0.30-0.55ms）+ 信赖（48 人，收集 0.10-0.23ms + 循环 0.13-0.28ms）|
| tick.贸易 | 0.14-0.27ms | 订单按时间模型逐笔生成 |
| tick.训练 | 0.005-0.016ms | 训练室进度 |
| tick.房间倒计时 | 0.02-0.05ms | 只遍历键 + 标量叶子 |
| tick 合计 | 0.99-1.56ms | 稳态；含冷启动首秒 5-6ms |
| delta 装配 | 0.63-1.18ms | forced 全量 building（197KB）经 DeltaNode → JSON String → delta_part → body 多次拷贝 |
| body | 0.006-0.045ms | `response::building_sync_body` |
| gzip | 0（本轮 curl 未带 Accept-Encoding）；需要压缩时 0.3-0.5ms | identity 193-198KB → gzip 约 28KB |

### 2. 实现

- 信赖（`crates/dtnext-rules/src/accrue.rs`）：原实现每秒为 `building.chars`（312）、`troop.chars`（约 317）、
  `troop.charGroup`（约 300）各建一个 `HashSet<String>` 做存在性判断（约 930 次分配 + 哈希）；改为新增的
  `PlayerState::contains`（底层 `slots::Obj::contains_at` 只沿键查找、不克隆值）逐人判断。
- building/sync 单遍装配（`crates/dtnext-shard/src/lib.rs::building_sync_fast`）：
  - `PlayerState::append_partition_json(key, out)` 把完整分区 JSON 直接追加进响应缓冲（未改分区直拷原始/共享字节）；
  - 新增 `dirty_paths(key)` / `partition_is_whole(key)`（只读元数据）与
    `append_other_dirty_entries(exclude, out)`（把除 building/event 外的脏路径经 DeltaNode 只写条目，见 `DeltaNode::encode_entries`）；
  - 响应一次拼成：`{"ts":ts,"playerDataDelta":{"modified":{"building":<分区>,"event":{"building":<ts>}`,
    再按需追加其它脏分区条目，最后 `},"deleted":{}}}`；
  - 回退条件：其它脏分区被整体替换（whole）、event 分区有 `building` 之外的脏路径、或 building 分区缺失 → 退回通用
    `take_delta_json_with_forced` 路径（行为与旧实现一致）。

### 3. 效果（同一 instrumented release、实时 1Hz、14 次）

| 指标 | 优化前 | 优化后 |
| --- | --- | --- |
| delta 装配 | 0.63-1.18ms | **0.28-0.56ms**（快路径 14/14 命中）|
| 信赖收集 | 0.10-0.23ms | **0.011-0.075ms** |
| 信赖循环 | 0.13-0.28ms | **0.062-0.115ms** |
| tick 合计（暖）| 0.99-1.56ms | 0.35-0.58ms（同机噪声下 0.47-1.9ms）|
| 每玩家每秒合计 | 约 2-2.5ms（含 gzip）| **约 1.2-1.6ms**（含 gzip）|

### 4. 等价性（禁测试政策下用新旧二进制对拍）

- `git stash push` 掉本轮改动 → `cargo build --release` → 复制基线二进制；`git stash pop` 后构建优化版。
- 两个二进制各起一个服务（同真实存档种子、冻结 1700000000、snapshot_interval_ms=0），依次发 9 步相同请求：
  `/building/sync`、`/user/changeSecretary`、`/building/sync`、`/user/useItems`、`/building/sync`、
  `/account/syncData`、`/building/sync`、`/user/changeAvatar`、`/building/sync`。
- 9 个响应按 JSON 深度（键序无关）比较 **全部相等**，0 差异；含 1,321,300B 的 syncData 全量响应与 192,385B 的
  building/sync 响应。注意单遍装配的 modified 键序是 building,event 再其它脏分区，通用路径相反——语义等价，
  因此对拍用 JSON 深度比较而不是逐字节比较。

### 5. 负载

- 实时口径 `scripts/bench-multi.ps1 -Mix config/bench-m2-realtime.json -RealTime -Rate 1000`（500 玩家、64 连接、4 分片）：

| 指标 | 第四十五切片后 | 本轮 |
| --- | --- | --- |
| buildingSync p50 | 3.06ms | **1.66ms** |
| buildingSync p99 | 22.30ms | **17.49ms** |
| syncStatus p99 | 12.30ms | 12.90ms |
| syncData p99 | 19.98ms | 20.05ms |
| 总 rps | 999 | 999（failed 0）|

- 冻结口径 `scripts/bench-multi.ps1 -Mix config/bench-m2-mixed.json`（500 玩家、缓存命中门禁）：

| 指标 | 第四十五切片后 | 本轮 |
| --- | --- | --- |
| 总吞吐 | 46,573 rps | **49,843 rps** |
| buildingSync p99 | 3.32ms | **2.96ms** |
| syncData p99 | — | **3.26ms** |
| 失败 | 0 | 0（门禁 20ms 通过）|

### 6. 取舍与后续

- 每秒 197KB 的完整 building 编码仍是固有大头（客户端需要完整分区渲染各房间倒计时，参考实现同样每秒下发）；
  下一步：事件驱动失效（只有结算/生产完成/换班等才标脏）+ 按分区缓存编码结果。
- 快路径与通用路径必须保持同一输出：新增脏分区（未来端点）只要遵守「whole 或路径脏」语义即可自动走对分支；
  若某端点把 event 分区写脏了 building 之外的路径，会自然退回通用路径（正确性优先）。
- 本轮改动不带契约变更（端点/服务码/RESPONSE_COUNT 不变），只优化响应装配与规则层读路径。

### 7. 教训

- 快速路径的条件必须对照真实稳态脏分区集合：首版只允许 `{building,event}` 脏，实测**每次都不命中**（`fast=false`）——
  原因是被动结算里的信赖每秒都会写 `troop.chars`/`troop.charGroup`；最终设计把 building/event 特化、其它分区的
  小路径用 DeltaNode 追加，才在稳态全命中。
- `slots.rs` 里有两个 `impl` 都定义了 `pub(crate) fn encode`（`Obj` 与 `DeltaNode`），按文本锚点插入 `encode_entries`
  时落进了 `Obj`（`entries` 是 `Entry` 结构体而非 `(String, DeltaNode)` 元组）→ 编译期 tuple destructure 报错；
  替换锚点要带上 DeltaNode 独有的上下文。
- Windows 上 `dtnext.exe` 正在运行会让 `cargo build --release` 报 `failed to remove file ... (os error 5)`：先
  `tasklist`/`taskkill` 再构建；`job_kill` 后台作业后也要确认进程真的退出。
- 仪器化用 `std::env::var_os("DTNEXT_PROF")` 门控 `eprintln!`；探针结束后必须清掉（本轮已全部移除，`cargo build --workspace --all-targets` 0 warning）。
- `curl.exe` 默认不带 `Accept-Encoding`，测不到 gzip 路径（`gzip_len=0`）；要测压缩需显式加头。

## 第四十九切片：任务域 6 个端点（mission 6/6）

### 1. 范围与契约

6 个 `POST /mission/*` 全部按客户端抓包语义实现：`confirmMission`、`confirmMissionList`、`autoConfirmMissions`、
`confirmMissionGroup`、`confirmMultiGroupMissionList`（响应 `{items, playerDataDelta}`）与 `exchangeMissionRewards`
（响应只有 `playerDataDelta`）。契约 91 → **97** 端点，客户端服务码覆盖 90 → **96**（mission 6/6），
`RESPONSE_COUNT` 87 → **93**；`contract-gen --check` 与生成物一致。

### 2. 实现

- 规则层新增 `crates/dtnext-rules/src/grant.rs`：`RewardBundle` + `grant_rewards`，按 `ItemType` 分派到 status 货币字段、
  `grant_ap`（AP 不封顶语义）、`building.furniture[].count`/`solution.furnitureTs`、`skin.characterSkins/skinTs`、
  `consumable[id][""].count` 与 `inventory`，结果按 `type|id` 合并成响应 `items`；CHAR 需角色域，fail-closed 跳过并 warn。
- 规则层新增 `crates/dtnext-rules/src/mission.rs`：从内容包 `mission_table` 读 `Missions`/`MissionGroups`/
  `PeriodicalRewards`/`WeeklyRewards`/`DailyMissionPeriodInfo`（`DailyMissionPeriodInfo` 的索引键损坏，走 root record 的
  vector），结算顺序 = 存档存在性 → `progress` 全满 → `confirmed` 未置位 → 写 `state=3`/`confirmed=1` → 发奖/周期兑换。
- 分片：6 个 `ShardRequest` + `ShardWorker` 方法（先物化、写 WAL、再执行）+ `PlayerWorker::*_response`；
  WAL `OP_CONFIRM_MISSION=57` / `OP_CONFIRM_MISSION_LIST=58` / `OP_AUTO_CONFIRM_MISSIONS=59` /
  `OP_CONFIRM_MISSION_GROUP=60` / `OP_CONFIRM_MULTI_GROUP_MISSION_LIST=61` / `OP_EXCHANGE_MISSION_REWARDS=62`，
  重放走同一批 rules 函数并用记录 `ts` 重算「当前奖励组」（日界/周界确定性）。
- 网络层：6 个 `Handler` 分支；`confirmMissionList`/`confirmMultiGroupMissionList` 的数组字段可选，`objective parse`
  失败回 400（含 `{}` 缺必填字段、字段类型错误），无 secret 401。

### 3. 行为验证（真实存档 + 内容包 + 冻结 1799971200，`reward_daily_g_70` 周期内工作日；种子 `dailyPoint=3`、
`guide_g_1`/`guide_g_3` 未领）

| 请求 | 结果 |
| --- | --- |
| `exchangeMissionRewards {reward_daily_682}` | 200；gold 5,729,506→5,730,006（+500）、dailyPoint 3→2、682=1 |
| 重复 / `{nope}` | 200；空增量 `{"modified":{},"deleted":{}}` |
| `confirmMission {daily_5801}` | 200；items CARD_EXP 2001×3；自动兑换 683（cost 2）→ dailyPoint 1、683=1 |
| 重复 / `{unknown_x}` | 200；items `[]`、空增量 |
| `confirmMissionList {guide_1,guide_2}` | 200；items CARD_EXP 2001×10（合并）、两条 `confirmed=1` |
| `autoConfirmMissions {GUIDE}` | 200；39 类奖励（CARD_EXP 39、GOLD 76,000、MATERIAL…）；再调空增量 |
| `autoConfirmMissions {WEEKLY}` | 200；28 条 weekly `confirmed=1`、weeklyPoint 19→**64**、无 `items`（401-413 已全领） |
| `confirmMissionGroup {guide_g_1}` | 200；`status.gachaTicket` 0→1、`missionGroups.guide_g_1`=1 |
| `confirmMissionGroup {guide_g_2}`（已领） | 200；空增量 |
| `confirmMultiGroupMissionList {guide_g_1,guide_g_3}` | 200；只发 g_3 → gachaTicket 1→2 |
| 畸形体（`{}`、`{"missionId":123}`、`{"missionIds":"x"}` 等 5 种） | 400 `BAD_REQUEST` |
| 无 secret | 401 |

- 崩溃重放：22 次写请求后 `kill -9`，同一 WAL（`snapshot_interval_ms=0`，仅 WAL）重启，`/account/syncData` 与重启前
  **逐字节一致**（1,321,053B）：gold 5,806,006、dailyPoint 1、weeklyPoint 64、confirmed GUIDE 70 / WEEKLY 28、
  inventory 2001 2075；重启后重复 `confirmMission`/`confirmMissionGroup` 仍空增量（`confirmed` 幂等）。

### 4. 延迟（release、curl 25 次、冻结时钟、单分片、含 curl 进程开销 ~1ms）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `confirmMission`（重复 = 空增量） | 1.89ms | 17.16ms |
| `confirmMissionList` | 2.02ms | 16.25ms |
| `autoConfirmMissions`（遍历 72 条 GUIDE） | 1.80ms | 20.05ms |
| `confirmMissionGroup` | 1.94ms | 18.62ms |
| `confirmMultiGroupMissionList` | 2.01ms | 15.96ms |
| `exchangeMissionRewards`（未领判定 fast path） | 1.06ms | 1.35ms |

p95 的 15-20ms 与此前切片一致，是 PowerShell/curl 每次新建连接与进程的噪声，不是服务端耗时；`exchangeMissionRewards`
不遍历存档键集，接近基线，可作对照。

### 5. 取舍与后续

- CHAR 类型奖励（真实存档里有 3 个任务/1 个任务组）需要角色域（charBuild 未实现），当前 fail-closed 跳过并 warn；
  待角色域切片后接回。
- 任务进度仍由存档直接读取，尚无事件驱动推进（`StartInfoShare`/`VisitBuilding` 等仍不 emit 任务事件）。
- `MissionGroup.PreMissionGroup` 领取时不校验（与参考实现一致，仅在任务面校验）；任务表外的 `OPENSERVER` 桶 no-op。
- 本轮不改 building/sync 热路径，实时/冻结负载门槛不受影响。

## 第五十切片：charBuild 基础养成与换装/潜能（11 端点）

### 1. 范围与契约

charBuild 24 个服务码里先做 10 个纯状态写入端点（`setDefaultSkill`、`upgradeSkill`、`changeCharSkin`、`changeCharTemplate`、
`changeSkinSpState`、`boostPotential`、`setCharVoiceLan`、`batchSetCharVoiceLan`、`lockChar`、`sellChar`），外加 char 域唯一端点
`/char/changeMarkStar`；升级/精英化/模组/专精训练/装备/故事解锁（余 14 个服务码）留后续切片。契约 97 → **108** 端点，客户端
服务码覆盖 96 → **107**（charBuild **10/24**、char **1/1**），`RESPONSE_COUNT` 93 → **104**；`contract-gen --check` 与生成物一致。

### 2. 实现

| 层 | 改动 |
| --- | --- |
| 规则层 | 新增 `crates/dtnext-rules/src/char_ops.rs`（约 18KB）：`CharOutcome{changed,result,char_inst_id}`、
| | `CharCostItem{id,ty,count}`，内容包读取（`character_table.Characters` 的 `AllSkillLvlup`/`Skills`/`PotentialItemId`/
| | `ClassicPotentialItemId`/`ActivityPotentialItemId`/`MaxPotentialLevel`、`skin_table.CharSkins`、`char_patch_table.Infos[].TmplIds`） |
| | 与状态写入（`troop.chars[inst]` 标量叶子读写、`skin.characterSkins`/`skin.skinSp`/`status.globalVoiceLan`/`npcAudio`） |
| 分片层 | 11 个 `ShardRequest` + `ShardWorker` 方法（先物化、写 WAL、再执行）+ `PlayerWorker::*_response`；WAL
| | `OP_SET_DEFAULT_SKILL=63` / `OP_UPGRADE_SKILL=64` / `OP_CHANGE_CHAR_SKIN=65` / `OP_CHANGE_CHAR_TEMPLATE=66` /
| | `OP_CHANGE_SKIN_SP_STATE=67` / `OP_BOOST_POTENTIAL=68` / `OP_SET_CHAR_VOICE_LAN=69` / `OP_BATCH_SET_CHAR_VOICE_LAN=70` /
| | `OP_CHANGE_MARK_STAR=71`；`lockChar`/`sellChar` 无写入不记 WAL；重放调用同一批 rules 函数 |
| 网络层 | 11 个 `Handler` 分支（`serde` 解析失败回 400，`changeMarkStar` 还要求 `set` 是对象），无 secret 401 |

- 语义要点：`upgradeSkill` 从当前档到目标档逐档累计 `AllSkillLvlup[target-2].LvlUpCost` 并预检材料（GOLD 走 `status.gold`，
  其余走 inventory），材料不足/超上限/降级一律空增量；`changeCharSkin` 默认皮 `<charId>#1` 免持有、精英皮 `<charId>#2` 需
  `evolvePhase>=2`、其余必须在 `skin.characterSkins`，且皮肤 `CharId` 必须等于该干员；`changeCharTemplate` 模板须在
  `Infos[charId].TmplIds`，首次切换按基础形态复制 `{skinId,defaultSkillIndex,skills,currentEquip,equip}` 到 `tmpl[templateId]`；
  `boostPotential` 道具白名单 = `PotentialItemId`/`ClassicPotentialItemId`/`ActivityPotentialItemId`（非空）+
  `VOUCHER_FULL_POTENTIAL`，目标档 `targetRank.clamp(current+1, MaxPotentialLevel)`，扣 1 件后写入；`batchSetCharVoiceLan`
  同时写 `status.globalVoiceLan` 与全部 `npcAudio.*.npcShowAudioInfoFlag`；`changeMarkStar` 按 charId 匹配实例写 `starMark`。

### 3. 行为验证（真实存档 + 内容包 + 冻结 1700000000、单分片、`snapshot_interval_ms=0`；种子把 inventory 全部改成 9999、
新增 `p_char_113_cqbw=3`、删掉 `troop.chars[1].tmpl[char_1037_amiya3]`）

| 请求 | 结果 |
| --- | --- |
| `setDefaultSkill`（inst 5，下标 1） | 200；`troop.chars.5.defaultSkillIndex` 0→1 |
| 越界 99 / 未知实例 9999 | 200；空增量 |
| `upgradeSkill`（inst 5，target 5） | 200；`mainSkillLvl` 4→5，扣 3302×3 + 30012×5 |
| 降级 target 4 / 超上限 target 8 | 200；空增量 |
| `changeCharSkin` owned（`char_002_amiya@epoque#4`） | 200；写 `skin`，再设 `@winter#1` 成功 |
| 未持有（`char_002_amiya@test#1`）/ 跨干员（`char_123_fang` 皮肤）/ 未知皮肤 | 200；空增量 |
| 精英皮 `~#2`（evolvePhase 2）/ `char_123_fang~#2`（未精二） | 前者写入，后者空增量 |
| `changeCharTemplate`（inst 1，`char_1037_amiya3`） | 200；创建 `tmpl.char_1037_amiya3`（skinId 非空）、`currentTmpl` 写入 |
| `changeCharTemplate` 空串（切回基础形态） | 200；`currentTmpl=null` |
| 未知模板 `char_9999_x` | 200；空增量 |
| `changeSkinSpState`（`@winter#1` true） | 200；`skin.skinSp["char_002_amiya@winter#1"]=true` |
| 未知皮肤 | 200；空增量 |
| `boostPotential`（inst 13，道具 `p_char_113_cqbw`，target 1） | 200；`potentialRank` 0→1，道具 3→2 |
| `boostPotential` target 5（clamp 到 MaxPotentialLevel） | 200；`potentialRank` 直接到 **5**，道具 →1 |
| 错误道具 / 满潜再 boost | 200；空增量 |
| `setCharVoiceLan`（inst 5 → EN，含未知实例） | 200；写 `troop.chars.5.voiceLan=EN`，未知实例跳过 |
| `batchSetCharVoiceLan`（EN） | 200；全体 `voiceLan`、`status.globalVoiceLan=EN`、5 个 `npcAudio` 标志 |
| `changeMarkStar`（`set` / 兼容键 `chrIdDict`） | 200；inst 5 `starMark` 3→4 |
| `lockChar` / `sellChar` | 200；空增量（客户端已无 locked 字段、官方已下架出售） |
| 畸形体（6 种：缺字段/类型错/`{}` 等） | 400 `BAD_REQUEST` |
| 无 secret | 401 |

- 崩溃重放：34 项断言全过后 `kill -9`，同一 WAL 重启（`pending_records=27`）→ `/account/syncData` 复演 inst 5
  `defaultSkillIndex=1`/`mainSkillLvl=5`/`voiceLan=EN`/`starMark=4`、inst 1 `skin=@epoque#4` + `currentTmpl=null` + `tmpl` 条目、
  `skin.skinSp@{@winter#1:true}`、`status.globalVoiceLan=EN`、inst 13 `potentialRank=5` + 潜能道具 1、5 个 npcAudio 标志；
  重放后首个 `lockChar` 返回 `{"modified":{},"deleted":{}}`（没有旧脏路径泄漏，验证 `take_delta_part` 清理时序正确）。

### 4. 延迟

本切片全是状态写入，不触碰 building/sync 与被动结算热路径，**未单独做 release 延迟测量**；按第四十七切片同量级的
`/user/*` 状态写入面（release、curl 40 次、`p50 0.56-0.77ms`）估算，单次仍是 1ms 以内。debug 二进制下 34 项断言的整套
端到端验证（含 curl 进程启动与 JSON 解析）总耗时约 20s，单个请求 20-100ms 且几乎全在 PowerShell 侧。

### 5. 取舍与后续

- `lockChar` 不落任何字段（2.7 客户端不读 `locked`，参考实现写入的字段已无消费方）；`sellChar` 官方已下架，只校验实例存在。
- `boostPotential` 允许一次跳到 `MaxPotentialLevel`（与参考实现 `clamp(current+1, max)` 一致），未强制逐级。
- 异格模板切回基础形态时写 `currentTmpl=null`：状态层没有删键 API，客户端把 null 当无模板处理（与缺键等价）。
- `changeCharSkin` 遇未知皮肤/跨干员皮肤回空增量而非 400（参考实现抛 400，但客户端正常流程不会触发），保持 202/200 空
  增量的服务端风格。
- 余下 14 个 charBuild 服务码（`upgradeChar`/`evolveChar`/`upgradeEquipment`/`setEquipment`/`unlockEquipment`/
  `addonStage/*`/`addonStory/unlock`/`getSpCharMissionReward`/`upgradeCharLevelMaxUseItem`/`upgradeSpecializedSkillUseItem`）
  留后续；专精训练两端口径归 building 域（第四十一切片已实现）。

## 第五十一切片：charBuild 养成进阶（升级 / 精英化 / 直升券，5 端点）

### 1. 范围与契约

5 个 charBuild 服务码：`/charBuild/upgradeChar`、`evolveChar`、`evolveCharUseItem`、
`upgradeCharLevelMaxUseItem`、`upgradeSpecializedSkillUseItem`。全部 `type_source=internal`、200、envelope=delta、
auth=true；响应只有 `playerDataDelta`。契约 108 → **113** 端点（服务码覆盖 107 → **112/348**、charBuild **15/24**、
`RESPONSE_COUNT` 104 → 109）。

### 2. 实现

| 层 | 改动 |
| --- | --- |
| 数据层 | `crates/dtnext-data/src/record.rs` 新增 `int_lists(name)`（schema `vec:list_int`）：官方 FBO 把内层 `List<int>`
| | 展开成「只含一个向量字段的子表」，外层向量元素 uoffset → 子表，子表首个 i32 是 soffset（vtable 在子表之后故为负），
| | `vtable = table - soffset`，slot 4 给出向量字段相对偏移；实测 `MaxLevel` 6 行、`CharacterExpMap` 3×90、
| | `CharacterUpgradeCostMap` 3×89、`EvolveGoldCost` 6×2。首版按标准嵌套向量读导致内存分配爆掉（0xC0000409），以此修法解决 |
| 规则层 | 新增 `crates/dtnext-rules/src/char_growth.rs`：`GrowthOutcome{changed,char_inst_id}`、`upgrade_char`、`evolve_char`、
| | `evolve_char_use_item`、`upgrade_char_level_max_use_item`、`upgrade_specialized_skill_use_item`；私有 `const_maps`/
| | `phase_max_level`/`rarity_index`/`evolve_gold`/`exp_item_gain`/`item_type_name`/`voucher_matches`/`official_skills`/
| | `reconcile_skills`/`char_equips`/`reconcile_equips`/`prepare_voucher`；`crates/dtnext-rules/src/char_ops.rs` 的
| | `char_key`/`char_object`/`char_id_of`/`char_i64`/`set_char_value`/`costs_affordable`/`pay_costs` 提升为 `pub(crate)` 复用 |
| 分片层 | 5 个 `ShardRequest` + `ShardWorker` 方法（物化 → 写 WAL → 执行 → 响应）+ `PlayerWorker::*_response`；WAL
| | `OP_UPGRADE_CHAR=72` / `OP_EVOLVE_CHAR=73` / `OP_EVOLVE_CHAR_USE_ITEM=74` / `OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM=75` /
| | `OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM=76`（payload `{charInstId,expMats}` / `{charInstId,destEvolvePhase}` / `{charInstId,itemId}` /
| | `{charInstId,itemId}` / `{charInstId,skillIndex,itemId}`）；重放调用同一批 rules 函数，拒绝一律空增量 |
| 网络层 | 5 个 `Handler` 分支在 `Handler::LockChar` 前；模块级 `parse_exp_mats` 把 json 解析成 `Vec<(String,i64)>`（非数组 → 400、
| | 过滤 count≤0、按 id 聚合）；专精券缺 `skillIndex` → 400 |

- 语义（对照 `D:/develop/DoctorateTs/app/game/modules/character/char.ts`）：`upgradeChar` 先按 `ExpItems[].GainExp` 折算总经验并预检
  经验卡库存与金币，再一次性扣；满级也消耗经验卡并清 exp；升级循环 `while exp >= CharacterExpMap[phase][level-1]`，扣
  `CharacterUpgradeCostMap[phase][level-1]` 金币，到 `Phases[phase].MaxLevel` clamp。`evolveChar` 要求 dest>current 且 
  `Phases[dest]` 存在、当前阶段满级、`EvolveCost` + `EvolveGoldCost[rarity][dest-1]` 足额；成功后 phase=dest、level=1、
  exp=0，dest≥2 写 `skin=<charId>#2`。三种券统一 `prepare_voucher`：实例存在、券 `ItemType` 家族前缀匹配、尾位数字-1
  等于 `Rarity` 枚举值、库存≥1；`evolveCharUseItem` 另要求 phase<2，`upgradeSpecializedSkillUseItem` 要求技能 `unlock==1` 且 spec<3。
  升级/精英化后执行 reconcile：技能按 `Skills[].phase` 校正 unlock、补齐缺失、按官方顺序重排并校正 `defaultSkillIndex`；
  模组补 `{hide,locked,level}`（hide 按 `ShowEvolvePhase`）、精二且无条件解锁 → `locked=0`、currentEquip 指向首个已解锁；
  阿米娅整条跳过模组校正。

### 3. 行为验证（真实存档 + 内容包 + 冻结 1700000000、单分片、`snapshot_interval_ms=0`；种子：inst 5 = 4★ `char_185_frncat`，
inst 13 = 6★ `char_113_cqbw`，经验卡/材料/三种直升券各 200，gold 5,000,000）

| 请求 | 结果 |
| --- | --- |
| `upgradeChar` inst 5 × 100 张 2003 | 200；level 1→**45**（满级），exp=0，卡 200→100，gold 5,000,000→**4,980,387**（−19,613） |
| 满级再喂 1 张 | 200；level 45、exp 0，卡 →99，gold 不变（满级也消耗卡） |
| `evolveChar` inst 5 dest 1 | 200；phase 0→1、level/exp 重置 1/0、技能 2 解锁、材料 3221 197 / 30052 199 / 30062 199、gold −**15,000** |
| 未满级 dest 2 / dest 0 / dest 3 | 200；空增量 |
| `evolveCharUseItem` 4★ 券 | 200；phase → **2**、level 1、skin `char_185_frncat#2`、券 199、`equip` 两个模组槽写入 |
| 错稀有度券（5★/6★）/ 已精二 | 200；空增量 |
| `upgradeCharLevelMaxUseItem` inst 13 6★ 券 | 200；level → **90**、exp 0、券 199 |
| 错稀有度（4★ 券） | 200；空增量 |
| `upgradeSpecializedSkillUseItem` inst 13 skillIndex 2 | 200；`specializeLevel=3`、`state=0`、`completeUpgradeTime=-1`、券 199 |
| 重复专精券 / 越界下标 9 | 200；空增量 |
| 未知实例 9999 / 非经验卡 9999×5 | 200；空增量 |
| 缺 `charInstId` / `expMats` 为字符串 / 专精券缺 `skillIndex` | 400 `BAD_REQUEST` |
| 无 secret | 401 |

- 崩溃重放：kill -9 后同一 WAL 重启（`pending_records=26`、无 `replay ... failed` 告警）→ `/account/syncData` 与重启前
  逐字段一致：gold **4,965,387**、inst 5 精二 level 1 + `char_185_frncat#2` 皮 + 技能 spec [0,0]、inst 13 level 90 +
  skillIndex 2 `specializeLevel=3`、卡 99、三张券各 199、精英化材料 197/199/199。
- 验证方法说明：本轮改用 Node（`run_code` + `fetch`）做断言，因为 PowerShell 5.1 的 `ConvertFrom-Json` 解析 1.3MB
  `/account/syncData` 会抛 `System.ArgumentException`；完整状态在响应 `json.user` 而非 `playerDataDelta.modified`（后者恒空）。
- 环境坑（已排除）：曾出现「重放后状态不一致」，根因是验证期间同时存在两个 dtnext 实例（同一配置、同一 WAL 目录），
  第二个实例把同一批请求又写了一遍 WAL；清理成单实例后重跑，重放逐字段一致。这也说明 WAL 里 seq 连续但请求重复时，
  重放会忠实重放重复请求（幂等性由各规则函数自身的校验保证：卡不足/T1 被拒、满级再喂只扣卡）。

### 4. 延迟

纯状态写入，不触碰 building/sync 与被动结算热路径，**未单独做 release 延迟测量**；按第四十七/五十切片同量级的状态写入面
（release、curl 40 次、p50 0.56-0.77ms）估算单次仍在 1ms 以内。debug 二进制 + Node 断言（39 项、含 26 次 HTTP 与 8 次
全量 syncData）总耗时约 15s，其中全量 syncData（1.3MB）占大头。

### 5. 取舍与后续

- 模组 ItemCost 是 `vec:dict__int__list_clz_Torappu_ItemBundle` 嵌套容器，当前 reader 读不了 → 只做槽位 reconcile，模组 3 端点
  （`setEquipment`/`unlockEquipment`/`upgradeEquipment`）留后续；`getSpCharMissionReward` 的 `char_meta_table.SpCharMissions` 同为
  嵌套 list<dict>，也留后续。
- 经验卡按 id 聚合、先整批校验再扣，部分失败不会留下半成品状态（与参考实现逐项 `_useItems` 略有差异，但对外可观测结果一致）。
- `upgradeChar` 满级也消耗经验卡（与参考实现一致），不做「满级拒收」的额外保护。
- 精英化/直升券后的皮肤固定写 `<charId>#2`（参考实现同）；未实现 `replay of dynIllust` 等展示层字段。
- 余下 charBuild 9 个服务码：模组 3 + 装备 `setEquipment`/`unlockEquipment`/`upgradeEquipment`、addon 3（故事/战斗）、
  `getSpCharMissionReward`，以及 charBuild 路径下的 `upgradeSpecialization`/`completeUpgradeSpecialization`（语义已由
  `/building/*` 端点实现，charBuild 路径未注册）。


## 第五十二切片：模组槽位（setEquipment / unlockEquipment / upgradeEquipment，3 端点）

### 1. 范围与契约

3 个 charBuild 服务码：`/charBuild/setEquipment`、`unlockEquipment`、`upgradeEquipment`。全部 `type_source=internal`、
200、envelope=delta、auth=true。`setEquipment` 响应只有 `playerDataDelta`，另两个带 `result`（0 成功 / 1 缺参）。
契约 113 → **116** 端点（服务码覆盖 112 → **115/348**、charBuild **18/24**、`RESPONSE_COUNT` 109 → 112）。

### 2. 实现

| 层 | 改动 |
| --- | --- |
| 数据层 | **无需扩展 reader**：`uniequip_table.EquipDict` 的 `ItemCost`（`vec:dict__int__list_clz_Torappu_ItemBundle`）与
| | `UnlockFavors`（`vec:dict__int__int`）被 schema 解析成 `Kind::VecTable`——外层向量元素是 class=dict 的条目子表，
| | 字段 `Key`/`Value`；因此 `record.list("ItemCost")` 后逐条 `.i64("Key")` + `.list("Value")`，ItemBundle 再
| | `.str("Id")/.i64("Count")/.i64("Type")` 即可。实测 EquipDict 924 条、MissionList 978 条 |
| 规则层 | 新增 `crates/dtnext-rules/src/equip.rs`：`EquipOutcome{changed,result,char_inst_id}`、`set_equipment`、`unlock_equipment`、
| | `upgrade_equipment`；私有 `EquipDef{char_id,unlock_phase,unlock_level,missions,favors,costs,max_level}`、`load_equip`、
| | `owned_by`、`condition_ok`、`missions_completed`、`Target{node,template_id}`、`resolve_target`、`write_target`、
| | `equip_entry`、`put_equip_entry`、`merge_level_costs`；复用 `char_ops` 的 `CharCostItem`/`costs_affordable`/`pay_costs` |
| 分片层 | 3 个 `ShardRequest` + `ShardWorker` 方法（物化 → 写 WAL → 执行 → 响应）+ `PlayerWorker::*_response`；WAL
| | `OP_SET_EQUIPMENT=77` / `OP_UNLOCK_EQUIPMENT=78` / `OP_UPGRADE_EQUIPMENT=79`（payload `{charInstId,equipId[,templateId]}`、
| | 升级另带 `targetLevel`）；重放统一走新增模块级 `replay_equipment(record,state,package,unlock,upgrade)` |
| 网络层 | 3 个 `Handler` 分支在 `Handler::LockChar` 前；parse 失败 → 400，全部 `send_to_shard` + `shard_reply` |

- 语义（对照 `D:/develop/DoctorateTs/app/game/modules/character/char.ts:864-953` 与 `routes.ts:326/339/353`）：
  `setEquipment` 校验 `equip.CharId` 属于该干员/模板，`templateId` 非空时按基础形态复制
  `{skinId,defaultSkillIndex,skills,currentEquip,equip}` 建模板补丁；条目缺省 `{hide:1,locked:1,level:1}`，`locked!=0` 拒绝；
  成功后只写 `currentEquip`。`unlockEquipment` 条件 = `unlockEvolvePhase` 阶段、`unlockLevel` 等级、`unlockFavors["1"]` 信赖，
  `missionList` 非空时还要求 `equipment.missions[id].value>=target`（`target<=0` 视为未完成）；扣 `itemCost[1]` 后置
  `hide=0,locked=0`。`upgradeEquipment` 要求已解锁、`targetLevel` 大于当前且 `<=maxLevel`（`itemCost` 最大键）、
  `unlockFavors[targetLevel]` 信赖达标，材料为 `itemCost[old+1..=target]` 逐档累加，成功后写 `entry.level`。
  规则拒绝一律 200 + 空增量（`result=0`）。

### 3. 行为验证（真实存档 + 内容包 + 冻结 1700000000、单分片、snapshot=0）

种子：inst 5 `char_185_frncat` 精二 level 60 信赖 5000、`equip` 001 已解锁 / 002 锁定、`currentEquip=uniequip_001_frncat`；
inst 7 `char_190_clour` 精二 level 60 信赖 20000；inventory `mod_unlock_token=3`、`mod_update_token_1=15`、
`mod_update_token_2=5`、`31053=4`、`30063=5`、`30073=6`；`equipment.missions` 中 frncat 两条已完成、clour 两条 `{value:0,target:3}`。

| # | 请求 | 结果 |
| --- | --- | --- |
| T1 | setEquipment inst5 `uniequip_002_frncat`（锁定） | 空增量，`currentEquip` 不变 |
| T2 | setEquipment inst5 `uniequip_001_frncat` → 再切成 002 | 两次都回精确 delta `troop.chars.5.currentEquip` |
| T3 | upgradeEquipment inst5 `uniequip_002_frncat` target 2（锁定） | 空增量 |
| T4 | unlockEquipment inst5 `uniequip_002_frncat` | `result=0`、entry `hide=0/locked=0`、token 3→2、31053 4→0、gold −20,000 |
| T5 | 重复解锁 002 | 空增量，材料不动 |
| T6 | upgradeEquipment 002 target 2 | `result=0`、level=2、token 2→1、mod_update_token_1 15→0、30063 5→0、gold 累计 −45,000 |
| T7 | upgradeEquipment 002 target 3 | 空增量（信赖 5000 < `unlockFavors[3]`=10070），level 仍 2 |
| T8 | target 1（≤当前）/ target 9（>max 3） | 空增量 |
| T9 | setEquipment inst5 002 | `currentEquip=uniequip_002_frncat` |
| T10 | unlockEquipment inst7 `uniequip_002_clour`（条件满足、任务未完成） | 空增量，entry 仍 locked，token 不动 |
| T11 | unlockEquipment inst7 `uniequip_001_clour`（免费、已解锁） | 空增量 |
| T12 | unlockEquipment inst7 `uniequip_002_frncat`（跨干员） | 空增量 |
| T13 | setEquipment 未知 equipId | 空增量 |
| T14 | 缺 charInstId / 缺 equipId / 缺 targetLevel / targetLevel 非数字 | 400 |
| T15 | 无 secret | 401 |

崩溃重放：kill -9 后同 WAL 重启（`pending_records=28`、stderr 空、无 replay 告警），`/account/syncData` 与重启前逐字段一致
（gold 5,684,506、`mod_unlock_token=1`、inst5 `currentEquip=uniequip_002_frncat`、002 `{hide:0,locked:0,level:2}`、
inst7 002 仍 `{hide:1,locked:1,level:1}`）。

### 4. 延迟

纯状态写入（无热路径），与第四十七/五十切片同量级，本切片未单独测 release。

### 5. 取舍与后续

- 模组任务模板播种（参考实现 `equipmentMission` 在任务缺失时按模板建 target）未实现：`equipment.missions` 缺失即视为未完成。
- 模板补丁沿用第五十切片的整体读改写 tmpl 路径，切回基础形态不删键（写 null/省略由状态层决定）。
- 余下 charBuild 6 个服务码：addon 3（`addonStory/unlock`、`addonStage/battleStart`、`addonStage/battleFinish`）、
  `getSpCharMissionReward`，以及 charBuild 路径下的 `upgradeSpecialization`/`completeUpgradeSpecialization`（语义已由
  `/building/*` 端点实现、charBuild 路径未注册）。

---

## 第五十三切片：主页 / 界面配置 / 在线心跳（10 端点）

### 1. 范围与实现

| 端点 | 语义 | 实现位置 |
| --- | --- | --- |
| `/homeTheme/change` | `display_meta_table.HomeBackgroundData.ThemeList[].Id` 白名单 → `homeTheme.selected` | `crates/dtnext-rules/src/home.rs` |
| `/background/setBackground` | `HomeBgDataList[].BgId` 白名单（wire 兼容 `bgId`/`bgID`）→ `background.selected` | 同上 |
| `/setting/perf/setLowPower` | 0/1（契约 `check{min,max}`）→ `setting.perf.lowPower` | 同上 |
| `/npcAudio/changeLan` | 未知干员 → 200 `{result:1}`；语种白名单；写 `npcAudio[id].npcShowAudioInfoFlag` | 同上 |
| `/charRotation/setCurrent` | 预设存在时同步 current/background/homeTheme/secretarySkinId/secretary | `crates/dtnext-rules/src/char_rotation.rs` |
| `/charRotation/createPreset` | 最大数值 id +1，写默认预设，回 `instId`（JSON 字符串） | 同上 |
| `/charRotation/deletePreset` | 删键（缺键不报错） | 同上 |
| `/charRotation/updatePreset` | 未知预设 400；字段覆盖 + 全局选中项同步（兼容旧名） | 同上 |
| `/online/v1/ping` | 固定 `{alertTime:600,interval:120,message:"OK",result:0,timeLeft:-1}` | `crates/dtnext-net/src/server.rs`（plain，无 delta） |
| `/online/v1/loginout` | 固定 `{result:0}` | 同上 |

WAL：`OP_SET_HOME_THEME=80`、`OP_SET_BACKGROUND=81`、`OP_SET_LOW_POWER=82`、`OP_NPC_AUDIO_CHANGE_LAN=83`、
`OP_CHAR_ROTATION_SET_CURRENT=84`、`OP_CHAR_ROTATION_CREATE_PRESET=85`、`OP_CHAR_ROTATION_DELETE_PRESET=86`、
`OP_CHAR_ROTATION_UPDATE_PRESET=87`（payload 里显式带 `data`，重放与请求逐字一致）。
契约 116 → **126** 端点（`RESPONSE_COUNT` 112 → 120，服务码覆盖 115 → 125）。
charRotation 预设的增删改走「整分区读改写」：状态层没有 remove API，且整对象写回会让分区落成 Raw 叶子，
子路径写会失败；预设对象很小（真实存档 2 条），整分区 delta 可接受。

### 2. 行为验证（真实存档 + 内容包 + 冻结 1700000000、单分片、snapshot=0）

种子取真实存档原样（`charRotation={current:"1",preset:{"1":rogue 配置,"3":默认}}`、`homeTheme.selected=tm_rogue_4`、
`background.selected=bg_rogue_2`、`setting.perf.lowPower=1`、`npcAudio.char_511_asnipe.npcShowAudioInfoFlag=CN_MANDARIN`）。

| # | 请求 | 结果 |
| --- | --- | --- |
| T1 | 基线 `/account/syncData` | 上述四个字段逐值一致 |
| T2-T3 | setHomeTheme `tm_mainline_1` → 同值重复 | 首次 delta `homeTheme.selected`，重复空增量 |
| T4 | setHomeTheme `tm_bogus` | 400 |
| T5 | setBackground `bg_rhodes_day`、兼容 `bgID` 别名 | 各回 `background.selected` |
| T6 | setBackground `bg_bogus` | 400 |
| T7-T8 | setLowPower 0 / 2 / -1 | 0 写值；2 与 -1 均 400（契约值域） |
| T9-T11 | npcAudio `char_511_asnipe` EN / 未知干员 / 语种 XX | `result:0` + 写 flag；未知干员 `result:1` 空增量；XX 400 |
| T12 | createPreset ×2 | 依次回 `"4"`、`"5"`，预设默认字段逐值，current 不变 |
| T14 | setCurrent `"3"` | current=3、background.selected=bg_rhodes_day、homeTheme.selected=tm_rhodes_day、secretarySkinId=char_002_amiya#1、secretary=char_002_amiya |
| T15 | setCurrent `"99"` | 200 空增量 |
| T16 | updatePreset 4 `{name,background}` | 预设字段 + `background.selected` 同步 |
| T17 | updatePreset `"99"` | 400「未知界面配置预设：99」 |
| T18 | updatePreset 4 `{profileInst:"253"}` | 预设 `profileInst=253`（字符串被解析）、`status.secretary=char_4087_ines` |
| T19 | updatePreset 4 `{profile,homeTheme}` | `status.secretarySkinId` 与 `homeTheme.selected` 同步 |
| T20-T21 | deletePreset 5 / 重复删 / 删后 setCurrent | 首次删键；后两次空增量 |
| T22-T23 | ping / loginout | body 逐字节 `{"alertTime":600,...}` / `{"result":0}` |
| T24 | 6 种畸形 body（类型错/缺字段/缺 data） | 400 |
| T25 | 无 secret | 401 |

崩溃重放：kill -9 后同 WAL 重启（`pending_records=28`、stderr 空），`/account/syncData` 与重启前逐字段一致
（homeTheme `tm_rogue_4`、background `bg_rhodes_night`、lowPower 0、npcFlag EN、current `"3"`、预设 1/3/4、
秘书 `char_4087_ines`）；仅 4 条原始请求本应失败的 replay 告警（未知主题/背景/语种/预设，WAL 先于校验写入）。

### 3. 延迟

纯状态写入，自带路径很浅；debug 二进制 + Node fetch 15 次 p50（含客户端开销）：

| 端点 | p50 |
| --- | --- |
| /homeTheme/change | 1.21ms |
| /background/setBackground | 0.75ms |
| /setting/perf/setLowPower | 0.79ms |
| /npcAudio/changeLan | 0.70ms |
| /charRotation/setCurrent | 0.78ms |
| /charRotation/updatePreset | 0.75ms |
| /charRotation/deletePreset（缺键空操作） | 0.70ms |
| /charRotation/createPreset | 0.83ms |
| /online/v1/ping | 0.39ms |
| /online/v1/loginout | 0.40ms |

### 4. 取舍与后续

- 不触发设置类任务事件（参考实现的 setBackground 会推进任务进度；本项目暂无任务进度事件）。
- `npcAudio` 缺条目时只补 `npcShowAudioInfoFlag`，不回填旧实现的 `voiceLan`（2.7 客户端已无该字段）。
- `updatePreset` 的 `flag` 字段只做解析、不影响语义（参考实现未使用）。
- 预设整分区写回：若未来预设数量变多，可改为按 key 投影 delta（当前 2-4 条，体积可忽略）。

## 第五十四切片：邮件 5 端点（独立邮件库 + 领取两阶段）

### 1. 范围与实现

| 端点 | 语义 | 说明 |
| --- | --- | --- |
| `/mail/getMetaInfoList` | 邮箱元信息列表 | plain envelope（客户端 `GetMetaInfoListResponse` 无 PlayerDeltaResponse 基类），响应体 net 手拼 `{"result":[...]}` |
| `/mail/listMailBox` | 按 `mailIdList/sysMailIdList/surveyMailIdList` 取邮件 | 三列表命中任意一个即返回，字段形状对齐 `Torappu.ListMailBoxResponse.MailItem` |
| `/mail/receiveMail` | 领取单封（`mailId` + `type`） | `type` 同时接受枚举名（FROM_SYSTEM）与序号（1） |
| `/mail/receiveAllMail` | 一键领取 | 跳过已领取与过期邮件 |
| `/mail/removeAllReceivedMail` | 一键删除已读 | 未领取但仍有附件的邮件保留（否则附件永久丢失） |

新增 crate `crates/dtnext-mail`（`MailState{user[uid]: Vec<MailItem>}` + `MailClaim`/`revert_claim`）与 reactor 侧
`crates/dtnext-net/src/mail.rs::MailStore`（Mutex + 原子 tmp+rename，配置 `mail_path`，缺省 `data/mails.json`）。
配置 `mail_seed_file`：JSON `{"mails":[MailTemplate,...]}`（或裸数组），账号**首次访问**邮箱时写入种子邮件
（`createAt=now`、`receiveAt=-1`、`expireAt` 取绝对 `expireAt` 或 `now+expireDays*86400`），已存在账号不重复发。

领取两阶段：reactor 先在邮件库标记 `receiveAt/state`，再把附件打包成 `MailGrantItems` 投递到玩家所属分片；
分片用既有 `rules::grant_rewards` 入账并通过 `take_delta_part` 拼完整响应（`receiveMail` 带 `result:0`，
`receiveAllMail` 不带 result），WAL 记录 `OP_GRANT_MAIL_ITEMS=88`（payload `{items:[{type,id,count}]}`）保证重放确定性。
分片返回错误或不可达时 reactor 调 `revert_claim` 复位标记，避免「标记已领、奖励未入账」。
后续（第一百六十九切片）：上述 `MailStore` 已删除，邮件库迁入玩家所属分片 `state.redb` 的 aux 行 `mail:<uid>`（`Store::aux_set_durable` durable 写；旧 `data/mails.json` 仅作一次性导入来源），5 个 handler 改为分片命令，详见文末第一百六十九章节。
契约 126 → **131** 端点（`RESPONSE_COUNT` 120 → 125，服务码覆盖 125 → 130，mail 5/5）。

### 2. 行为验证（真实存档 + 内容包 + 冻结 1700000000、单分片、snapshot=0）

种子为 4 封模板邮件：A 带 GOLD 1000 + MATERIAL 3003×5、B 带 DIAMOND 3（未领取附件）、C 已过期（`expireAt=1699999999`，带 GOLD 50）、D 无附件。

| # | 请求 | 结果 |
| --- | --- | --- |
| T1 | getMetaInfoList | 4 封；字段 `mailId/createTime/state/hasItem/type` 逐值；过期邮件 hasItem=1 |
| T2 | listMailBox `sysMailIdList=[...]` | 4 封；`uid/type/receiveAt=-1/state=0/subject/items/style.route=NORMAL` 逐值 |
| T3 | receiveMail A（type=`FROM_SYSTEM`） | `result:0`；items GOLD 1000 + MATERIAL 3003×5；delta 精确到 `status.gold` 与 `inventory["3003"]` |
| T4 | 重复领取 A | 200 空增量、items 空 |
| T5 | receiveMail B（type=`1` 数字） | 数字 type 可领；DIAMOND 3 入账 `status.androidDiamond` |
| T6 | receiveAllMail `[C,D]` → 重复 | 过期邮件跳过、D 无附件；两次均空增量、items 空 |
| T7 | removeAllReceivedMail `[A,B,C,D]` | 仅 C 保留（未领取且有附件）；getMetaInfoList 同步收缩到 1 封 |
| T8 | /account/syncData | gold +1000、inventory 3003 +5、androidDiamond +3 |
| T9 | 缺 mailId / 列表类型错 / from 非数字 / 无 secret | 400 / 400 / 400 / 401 |
| T11 | 邮件库落盘 | 仅 C，`receiveAt=-1/state=0/expireAt=1699999999` |

崩溃重放：kill -9 后同 WAL 重启（`pending_records=7`），`/account/syncData` 与重启前逐值一致
（gold 5,730,506 / androidDiamond 7 / inventory 3003 = 2145），邮件库仍只剩过期邮件 C，过期邮件再次领取仍为空
——**重放不会重复发奖**。

### 3. 延迟

debug 二进制 + Node fetch 20 次 p50（含客户端开销）：`getMetaInfoList` **1.33ms**、`listMailBox` **1.29ms**。
读取路径是「Mutex 内取元信息/过滤列表 → serde_json 序列化」，无状态层参与；领取路径多一次分片往返
（与既有写端点同量级）。

### 4. 取舍与后续

- 邮件库与玩家存档不同源，没有跨库事务：极端崩溃窗口（标记已落盘、发放未落盘）仍可能丢一封邮件的附件；
  参考实现用 `recentClaims` 回滚同一窗口，本项目只覆盖「分片明确返回错误/不可达」的情况。
- 种子邮件是运营 `sendMail` 的静态替身：不支持按条件/时间发放活动邮件（需要运营接口时再加 admin 命令）。
- `mailCollection/getList`（收藏品归档）未实现：依赖归档配置表，留待后续。

## 第五十五切片：building/sync tick 常数因子（类型化浮点 + 批量遍历）

### 1. 剖析（optimization 前，instrumented release、真实时钟 1Hz）

| 阶段 | 耗时 | 说明 |
| --- | --- | --- |
| tick 合计 | 0.6-1.2ms | labor 8µs + AP 240-300µs + 信赖收集 40µs + 信赖循环 95µs + 贸易/房间倒计时/训练 |
| building 整分区编码 | 218-430µs | `append_partition_json` 直接追加原始分区 JSON |
| tail（其它脏分区 delta） | 70-200µs | 稳态只有 troop 小路径，约 4KB |
| gzip | 370-620µs | 仅客户端带 `Accept-Encoding`；`Compression::fast()` 已是 level 1 |

结论：tick 仍是最大项（AP+信赖约 0.35ms），编码与 gzip 其次。本轮只做低风险的常数因子（不改响应语义），
编码子树缓存留到后续切片。

### 2. 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-state/src/slots.rs` | `Val` 新增 `Float(f64)`；`from_json` 的 Number 分支「`as_i64` 且规范化 → Int，否则 `is_f64()` → Float，其余 Raw」；`write_f64` 用 `serde_json::to_writer`（与旧路径逐字节一致）；新增 `as_f64/from_f64/f64_at/leaf_f64/set_leaf_f64/leaf_str/entries_mut`；`encoded_eq` 加 Int/Int、Raw/Raw、Float/Float 零分配快路径 |
| `crates/dtnext-state/src/lib.rs` | `get_f64` 直接 `f64_at`（不再构造 `Value` + 解析）；新增 `set_f64`、`set_leaf`（`set_value` 的实体）、`advance_char_ap(ts,max_ap)`、`favor_stamp(inst,ts)`、`add_favor_point(inst,gain)`；`mark_dirty` 收 `&[&str]`，整分区脏时零分配 |
| `crates/dtnext-rules/src/accrue.rs` | `accrue_char_ap` 一行委托 `advance_char_ap`；`accrue_favor` 循环改用 `favor_stamp`/`add_favor_point`；f64 写入改 `set_f64` |
| `crates/dtnext-shard/src/building.rs` | `tick` 开头 `mark_partition_whole("building")`（原在结尾），约 800 次逐标量写入不再记脏路径 |

### 3. 效果（同一 instrumented release）

- AP 阶段 **240-300µs → 71-90µs（约 3.5×）**（100-170µs 为噪声尖峰）；tick 里最大的一块减少约 0.17ms；
- 信赖循环仍约 95µs（每目标约 2µs）、building 编码 218-430µs、tail 70-200µs、gzip 370-620µs 未变——下一刀应落在编码缓存。

### 4. 等价性（禁测试政策下用旧/新二进制对拍）

- `git stash push -- crates/dtnext-state crates/dtnext-rules crates/dtnext-shard` 构建基线 `tmp/base55.exe`，
  `git stash pop` 后构建优化版 `tmp/new55.exe`；
- Node 脚本（同真实存档种子、`snapshot_interval_ms=0`、各 tag 独立 log/social/mail）对 3 个冻结时刻
  **1700000000 / 1700000007 / 1700003600** 各跑 8 个响应：building/sync ×3、account/syncData、charBuild/setDefaultSkill、
  user/changeSecretary、kill -9 后同一 WAL 重启的 syncData 与 building/sync；
- 结果 **24/24 逐字节一致**（building/sync 192,499B、syncData 1,321,432B、重放 1,321,413B）。
  首轮 T0 出现差异（`event.building` 与 syncData 长度不同），根因是更早失败轮次残留的 WAL 目录被启动重放；
  每轮先删 `<tag>-log` 与 social/mail 文件后全绿。

### 5. 负载

| 场景 | 前 | 后 |
| --- | --- | --- |
| 实时 500 玩家 1Hz（`-RealTime -Rate 1000`）buildingSync p50 | 1.66ms | **1.35ms** |
| 同上 p99 | 17.49ms | **15.02ms** |
| 同上 syncData p99 | 20.05ms | 19.65ms |
| 冻结混合（`config/bench-m2-mixed.json`） | 49,843 rps | **52,765 rps** |
| 冻结 buildingSync p99 / syncData p99 | 2.96 / 3.26ms | **2.69 / 3.05ms** |

失败请求均为 0，冻结门槛（p99 ≤20ms）通过。

### 6. 取舍与教训

- 只优化了常数因子，响应字节与语义未变；`Val::Float` 让「整数 JSON 保持 Int、浮点保持 Float」，因此
  `set_f64` 写 `0.0` 与旧路径写入的 `0.0` 编码一致（`encoded_eq` 的同值不写也保持一致——Float/Float 用 `to_bits` 比较）。
- `mark_partition_whole` 提到 `tick` 开头：tick 本来就会重建整个 building 分区，提前标脏省掉约 800 次脏路径分配；
  代价是 tick 期间任何局部写入都被整分区覆盖（对本函数语义无损）。
- 剖析时 `eprintln!` 会污染外层计时（sync tick 出现 10ms 级虚高），只看内层阶段值。
- PowerShell `Start-Process -PassThru` 在同一脚本二次启动服务时返回 null；改用 Node `child_process.spawn` + SIGKILL
  后对拍稳定（杀进程后等 400-600ms 再起同端口）。

## 第五十六切片：gzip 后端换 zlib-rs

### 1. 动机

第四十八/五十五切片把 tick 与 delta 装配压到约 0.6-0.9ms 后，gzip 成了客户端带 `Accept-Encoding` 时的第二大项
（190KB body 约 300-400µs，1.3MB syncData 约 2.3ms）。`flate2` 默认后端是纯 Rust 的 miniz_oxide；
zlib-rs 是另一个纯 Rust 后端（无 C 依赖、无需 cmake），在 level 1 上吞吐约为其两倍。

### 2. 实现

| 位置 | 改动 |
| --- | --- |
| `Cargo.toml`（workspace） | `flate2 = { version = "1", features = ["zlib-rs"] }`（`Cargo.lock` 随之更新） |
| `crates/dtnext-shard/src/lib.rs::gzip_compress` | 输出缓冲容量 `input/8 + 32` → `input/6 + 64`（实测压缩比约 1:6.4，原容量会触发一次扩容拷贝） |

压缩级别保持 `Compression::fast()`（level 1）。所有走 gzip 的响应（building/sync、syncData、以及按需压缩的写端点）
共享该 helper，因此一处改动全链路生效；分片内的 `(ts, version)` 响应缓存同时缓存 identity 与 gzip 两份字节的行为不变。

### 3. 效果

隔离探针（190,949B building/sync body，release，100 次）：

| 后端 / 级别 | 耗时 | 输出 |
| --- | --- | --- |
| miniz_oxide L1（旧） | 314.7µs | 27,891B |
| zlib-rs L1（新） | **166.3µs** | 29,496B（+5.7%） |
| zlib-rs L2 | 278.2µs | 24,587B |
| zlib-rs L3 | 406.9µs | 22,908B |

服务内 gzip 阶段（instrumented release、17 次采样，含一次 1.3MB syncData）：

| 后端 | min | p50 |
| --- | --- | --- |
| miniz_oxide（旧） | 298.6µs | 408.6µs |
| zlib-rs（新） | **202.0µs** | **260.4µs** |

服务内增益小于隔离探针，因为阶段里还含 `Vec` 分配与缓存对象拷贝；即便如此仍有约 1.5×。

### 4. 兼容性验证（真实存档 + 内容包 + 冻结 1700000000，raw HTTP）

用 Node `http` 发请求（关闭 fetch 的自动解压），对 identity / gzip 两种请求做逐字节对比：

| 端点 | identity | gzip | 解压后与 identity |
| --- | --- | --- | --- |
| `/building/sync` | 192,499B | 29,652B | **逐字节一致** |
| `/account/syncData` | 1,321,432B | 231,925B | **逐字节一致** |

同时校验 `Content-Encoding: gzip`（identity 请求无该头）、body 是合法 JSON；本机 p50
buildingSync identity 0.41ms vs gzip 0.24ms、syncData 2.36ms vs 0.71ms（localhost 上 1.3MB 的传输/拷贝成本占主导）。

### 5. 负载

bench 客户端的 mix 配置本身带 `Accept-Encoding: gzip`，因此这轮压测直接覆盖新后端。

| 场景 | 前 | 后 |
| --- | --- | --- |
| 实时 500 玩家 1Hz buildingSync p50 | 1.35ms | **1.217ms** |
| 同上 p99 | 15.02ms | **14.94ms** |
| 冻结混合（`config/bench-m2-mixed.json`） | 52,765 rps | **56,641 rps** |
| 冻结 buildingSync p99 / syncData p99 | 2.69 / 3.05ms | **2.65 / 3.03ms** |

失败均为 0，冻结门槛（p99 ≤20ms）通过。

### 6. 取舍与教训

- **CPU 优先**：zlib-rs L1 比 miniz_oxide L1 快近一倍但字节多 5.7%（29.7KB vs 28.1KB，1Hz 下多约 4.9KB/s）。
  若带宽更贵可切 L2：字节 24.6KB（比旧 L1 还小 12%），耗时 278µs 仍略优于旧后端。
- 压缩后端只影响编码字节，不改变响应语义；客户端用标准 zlib inflate 解码，无兼容风险。
- 踩坑：Node 的 `fetch`（undici）默认发 `Accept-Encoding: gzip` **并自动解压**，同时保留 `content-encoding` 头，
  用它做「identity vs gzip」对比会误判；验证脚本必须用 `node:http` 原始响应体，并显式发 `Accept-Encoding: identity`。

## 第五十七切片：任务域 9 端点（quest 9/13）

### 1. 范围与选型

quest 域 13 个服务码里能自洽实现的 9 个：`squadFormation`、`changeSquadName`、`getAssistList`、
`unlockStageFog`（参考实现即 no-op）、`unlockHideStage`、`finishStoryStage`、`getCowLevelReward`、
`getMainlineRecordRewards`、`getMainlineCache`。不做 `battleStart`/`battleFinish`（本项目无战斗内核），
`saveBattleReplay`/`getBattleReplay` 依赖 `accountManager.getBattleInfo` 的账号侧战斗登记（没有 battleStart 时
必然 `REPLAY_BATTLE_UNKNOWN`），同样不做。

### 2. 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/quest.rs`（新） | 编队覆盖/改名、关卡存在性（`StageTable.Stages` fail-closed）、隐藏关解锁、剧情首通、牛关奖励、主线节点奖励、主线缓存 |
| `crates/dtnext-shard/src/lib.rs` | 7 个可重放 `ShardRequest`（+ dispatch + `ShardWorker`/`PlayerWorker` 响应）+ 只读 `QuestCharProfessions` |
| `crates/dtnext-shard/src/persist.rs` | `OP_SQUAD_FORMATION=89` … `OP_GET_MAINLINE_RECORD_REWARDS=95` |
| `crates/dtnext-net/src/server.rs` | 9 个 handler；getAssistList 拼候选名片 + 职业过滤；unlockStageFog 直接回强制空增量 |
| `contracts/endpoints.json` + `generated.rs` | 131 → **140** 端点、`RESPONSE_COUNT` 124 → **133**、服务码覆盖 130 → **139/348** |

奖励沿用既有 `grant_rewards` 管道（DIAMOND → `status.androidDiamond`、CARD_EXP/MATERIAL → `inventory`、
FURN/CHAR_SKIN/consumable/AP 各自分支）；响应 `items/rewards` 由 `granted_items_json` 序列化。

### 3. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000 + dev 多 uid，56 项断言全绿）

| 端点 | 断言要点 |
| --- | --- |
| `squadFormation` | 未知实例 400「未知干员实例: N」；槽位归一化 `skillIndex` 缺省 0、`currentEquip` 缺省 null；未知编队 400；`slots` 非数组 400 |
| `changeSquadName` | 写 `troop.squads.1.name`；未知编队 400；空名 400（契约 `non_empty/len_max:32`） |
| `getAssistList` | SUPPORT 2 条（好友 1002/1003 各取首个匹配）、CASTER 1 条、未知职业 0 条；条目含 `assistSlotIndex/powerScore=200/aliasName/isFriend/canRequestFriend` |
| `unlockStageFog` | 200 且空增量（不写存档） |
| `unlockHideStage` | 新条目 `{unlock:1}`；重复空增量；未知关卡 400「未知关卡: x」 |
| `finishStoryStage` | `main_15-02` result 0 + 钻石入账 + `state=3`；重复 result 0 且 rewards 空；未知关卡 result 1 不写档 |
| `getCowLevelReward` | `spst_16-01` rewards 非空 + `cowLevel[id].rewardTs=1700000000`；重复幂等空奖励 |
| `getMainlineRecordRewards` | `hard_10-01` → `mainline.record.main_10_note_6=1` + items 非空；重复空奖励 |
| `getMainlineCache` | 两条缓存（`2003` CARD_EXP×3、`30011` 无 type 走 ItemTable 回退）×2；`mainline.cache` 置 `[]`；重复空奖励 |
| 畸形/鉴权 | 8 个端点缺必填字段全部 400；无 secret 401 |

### 4. 崩溃重放

kill -9 后保留同一 WAL 重启：`recovered shard state pending_records=28`，`/account/syncData`
**1,319,308B 与重启前逐字节一致**（编队名/槽位、隐藏关、剧情关 state/stageId、牛关 rewardTs、
`mainline.record`、cache 清空、`inventory.30011` 增量全部复演）；重放只对 5 条原始请求本应失败的记录
（未知实例/未知编队/slots 非数组/未知关卡）打印 warn 后跳过——这是既有「先写 WAL 再校验」设计的预期行为。
重启后重复调用 7 个写端点全部空增量。

### 5. 延迟（release + Node fetch，25 次，p50/p95）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `squadFormation` | 0.94ms | 1.55ms |
| `changeSquadName` | 0.76ms | 0.97ms |
| `getAssistList` | 3.96ms | 4.71ms |
| `unlockStageFog` | 0.39ms | 0.58ms |
| `unlockHideStage` | 0.63ms | 0.92ms |
| `finishStoryStage` | 0.63ms | 0.85ms |
| `getCowLevelReward` | 0.64ms | 0.98ms |
| `getMainlineRecordRewards` | 0.82ms | 1.06ms |
| `getMainlineCache` | 0.57ms | 0.76ms |

`getAssistList` 显著偏慢：每个候选账号一次名片查询（最多 20，本验证 3 个），外加一次职业查询；名片来源是
种子基线模板（非驻留账号不物化玩家）。真实好友数多时按候选上限 20 截断。

### 6. 取舍与教训

- **新关卡必须逐叶子写**：`PlayerState::set_value(Value::Object)` 在状态层会落成 Raw 字节叶子（只有整数字段有
  类型化槽），第二次首通写 `dungeon.stages[id].state` 时读路径报 `state path [...] hits a non-object`（INTERNAL_ERROR）。
  改为先 `set_i64` 建出对象骨架、`stageId` 与各计数字段逐叶子写后修复；这也解释了为什么任务/邮件等切片一律
  「整字段读改写」而不是先写容器再写子路径。
- 剧情首通的解锁链 `scanUnlockChain` 未实现：`unlockStages` 恒空（客户端只用于提示动画，不影响通关状态）。
- `getAssistList` 未复刻参考实现的洗牌与 `starFriendAssistList/allowAskTs`；职业过滤按 charId 去重、最多 6 条。
- `unlockStageFog` 与参考实现一致保持 no-op（客户端在本地维护迷雾），不写 WAL。
- 契约坑：`string-or-number` 字段不能标 `required`（生成器报 `required string-or-number field is not supported`），
  改成 `required:false` + handler 手工校验缺失回 400。

## 第五十八切片：保险库 / 勋章 / 名片 / 签到 / 团队收集（10 端点）

范围：`/reslock/{lockInventory,unlockInventory,lockConsumable,unlockConsumable}`、`/medal/{rewardMedal,setCustomData}`、
`/businessCard/{editNameCard,getOtherPlayerNameCard}`、`/user/{checkIn,receiveTeamCollectionReward}`；契约 140 → 150 端点，
服务码覆盖 139 → 149（reslock 4/4、medal 2/2、businessCard 2/2、user 11/23）。

### 1. 实现要点

| 端点 | 规则层 | 许可/校验 | 写入 |
| --- | --- | --- | --- |
| lockInventory / unlockInventory | `reslock.rs` | `CanReslock` 仅锁入时校验 | `inventory` ↔ `reslock.inventory` |
| lockConsumable / unlockConsumable | `reslock.rs` | 同上 + 实例存在 | `consumable[item][inst].count` ↔ `reslock.consumable` |
| rewardMedal | `medal.rs` | 拥有/未领/完成/奖励组 | `medal.medals[id].rts=now` + 发奖 |
| setCustomData | `medal.rs` | index 1..999、布局归一化 | `medal.custom.{currentIndex,customs[index]}` |
| editNameCard | `business_card.rs` | 皮肤/组件白名单 | `nameCardStyle.{componentOrder,skin.selected,misc}` |
| getOtherPlayerNameCard | 社交名片缓存 | uid 非空 | 无 |
| checkIn | `checkin.rs` | 签到组窗口 + 惰性日/月刷新 | `status.gold` 等 + `checkIn.*` |
| receiveTeamCollectionReward | `checkin.rs` | 势力信赖合计 ≥ 门槛 | `collectionReward.team[id]=1` + 发奖 |

WAL：`OP_RESLOCK=96`（payload `{op,itemId,instId?,count}`）、`OP_MEDAL_REWARD=97`、`OP_MEDAL_SET_CUSTOM=98`、
`OP_EDIT_NAME_CARD=99`、`OP_CHECK_IN=100`、`OP_TEAM_COLLECTION_REWARD=101`；`net` 层不依赖 `dtnext-rules`，
`ReslockKind` 由 `dtnext-shard` re-export。

### 2. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，57 项全绿）

| 场景 | 结果 |
| --- | --- |
| lock/unlock inventory（`p_char_1014_nearl2`） | `inventory` 1 ↔ 0、`reslock.inventory` 0 ↔ 1；余额不足 400「物品不足」 |
| 锁入不可存物品 / 未知物品 | 400「该物品不可存入保险库」「物品不存在」 |
| lock/unlock consumable（`randomMaterial_1#14`） | count 5 ↔ 3、`reslock.consumable` 0 ↔ 2；超量 400、未知实例 400 |
| rewardMedal（`medal_player_recruitcount_03`） | 发 `voucher_recruitR5_pick2`（type 28 → `consumable[""].count`）、`rts=1700000000`；重复/未完成/未知勋章/未知组空增量 |
| setCustomData | 缺省 index 1 写入、字符串布局解析、index 3 归一化、`index 0` 400 |
| editNameCard | 皮肤 `nc_sandbox_1 → nc_rhodes_default`、组件 `["module_sign"]`、misc 写入；未知皮肤/组件 400；flag 0 与 null 形状空增量 |
| getOtherPlayerNameCard（uid 1002） | 返回 `uid=1002` 与完整 `nameCardStyle`；空 uid 400 |
| checkIn | 首档 `4001`（GOLD）×2000、`canCheckIn 0`、历史 1、`checkInRefreshDay=19676`；重复空增量 |
| receiveTeamCollectionReward | 发 `furni_team001_odaA4_boardGameTable_01` + 标记；重复/未知空增量 |
| 畸形体 / 无 secret | 400 / 401 |

崩溃重放：kill -9 后同 WAL 重启 `pending_records=47`，14 项重放断言全绿（重复调用仍空增量）；仅 4 条原始请求
本应失败的 replay 告警。次日惰性重置：把 `frozen_time` 推到 1700086400 复用同一 WAL 重启，首次请求领第 2 档
（`2001` CARD_EXP ×10、index 1、历史 2、`checkInRefreshDay` 19676 → 19677）10 项全绿。

团队收集门槛边界用临时规则层探针：单一 action4 干员（`char_502_nblade`）信赖 399 → 空增量且不落标记；400 → 发家具并标记。

### 3. 端点延迟（release + Node fetch，30 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/reslock/lockInventory`（与 unlock 交替） | 0.72ms | 1.25ms |
| `/reslock/lockConsumable`（与 unlock 交替） | 0.60ms | 0.77ms |
| `/medal/rewardMedal` | 0.50ms | 0.86ms |
| `/medal/setCustomData` | 0.54ms | 1.04ms |
| `/businessCard/editNameCard` | 0.46ms | 0.70ms |
| `/businessCard/getOtherPlayerNameCard` | 0.37ms | 0.52ms |
| `/user/checkIn` | 0.53ms | 1.15ms |
| `/user/receiveTeamCollectionReward` | 0.47ms | 0.75ms |

### 4. 取舍与教训

- **无事件总线 → 惰性刷新**：签到日/月重置改为请求时按 `checkInRefreshDay` 触发（官方日界 UTC+8 04:00），
  存档多一个客户端会忽略的字段；代价是玩家不登录时不提前翻页，下次登录首个请求补齐。
- **consumable 计数必须写标量叶子**：`reslock.consumable` 用整分区读改写，但 consumable 本体只改
  `consumable[item][inst].count`，避免整桶 `Value::Object` 落成 Raw 叶子导致后续按实例路径读取失败。
- **勋章奖励类型 28（VOUCHER_PICK）落 consumable 而非 inventory**：验证时先按 inventory 断言失败，
  实际入账在 `consumable[id][""].count`；这类「类型决定落桶」的断言要先查 `item_type` 映射。
- **editNameCard 的 content 形状**：客户端传 `{skinId|component|misc}` 三选一（非对应模式给 null），
  规则层形状不符返回「不写」而不是 4xx；只有未知 id 才 400。
- 契约坑沿用：`net` crate 不依赖 `dtnext-rules`，新增枚举要由 `dtnext-shard` re-export。

## 第五十九切片：剧情回顾 + 剧情推进（6 端点）

范围：`/storyreview/markStoryAcceKnown`、`readStory`、`unlockStoryByCoin`、`rewardGroup`、`trailReward` 与
`/story/finishStory`（storyreview 5/5、story 1/1，服务码覆盖 149 → 155/348）。新增规则模块
`crates/dtnext-rules/src/story_review.rs`、WAL `OP_STORY_REVIEW_MARK_ACCE_KNOWN=102` … `OP_FINISH_STORY=107`。

### 1. 实现

| 层 | 内容 |
| --- | --- |
| 规则层 | `group_key_of` / `read_story` / `unlock_story_by_coin` / `reward_group` / `trail_reward` / `mark_story_acce_known` / `finish_story` |
| 内容包读取 | `story_review_table.StoryReviews[groupId].Rewards`、`story_table.Stories[storyId]`、`story_review_meta_table` 根类 `clz_Torappu_StoryReviewMetaTable` 的 `MiniActTrialData.MiniActTrialDataMap`（17 个单条目 dict，遍历 `Key/Value` 再读 `RewardList`） |
| shard | 6 个 `ShardRequest` 变体 + `ShardWorker` 方法（先写 WAL 再结算）+ `PlayerWorker` 响应 + 6 个 `apply_record` 重放分支 |
| net | 6 个 handler；`readStory` 回 `readCount`、`unlockStoryByCoin` 回 `unlockTs`、`rewardGroup/trailReward/finishStory` 回 `items` |

### 2. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，59 项全绿）

种子：真实存档副本，`inventory.STORY_REVIEW_COIN=3`、`storyreview.tags.knownStoryAcceleration=0`；
`act13mini.rts=-1` + 6 条 `InfoUnlockDatas` 均未解锁；`act16mini.trailRewards` 缺失（未领）。

| 场景 | 结果 |
| --- | --- |
| markStoryAcceKnown | `tags.knownStoryAcceleration 0 → 1`，重复空增量 |
| readStory（`1stact_level_a001_01_beg`） | readCount 1 → 2、组内 `rc` 同步；未知 story 回 readCount 0 + 空增量 |
| unlockStoryByCoin（`act13mini_level_act13mini_st01`） | `unlockTs=1700000000`、碎片 3 → 2、组内推入 `{uts,rc:0}`；重复不扣费、未知组空增量 |
| rewardGroup（`act13mini`，rts=-1） | 发 GOLD×5000 + CARD_EXP×5 + MATERIAL×2、`rts=1700000000`；重复空增量、未知组空 |
| trailReward（`act16mini`，2 个 id） | 发 CHAR_SKIN×1 + FURN×1、登记 `trailReward_act16mini_1/2`；重复空增量、未知组空 |
| finishStory（未读剧情） | `status.flags[storyId]=1`、items 空；重复空增量；未知剧情 400 |
| 畸形体 / 无 secret | 10 种 400 / 401 |

崩溃重放：kill -9 后同 WAL 重启 `pending_records=22`，17 项重放断言全绿（碎片 2、rc 2、act13mini rts+story、
act16mini trailRewards、flags=1、gold +5000 / CARD_EXP +5 / MATERIAL +2、家具 count 1），重复调用仍空增量；
仅 1 条原始请求本应失败（未知剧情）的 replay 告警。

### 3. 端点延迟（release + Node fetch，40 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/storyreview/markStoryAcceKnown` | 1.15ms | 2.79ms |
| `/storyreview/readStory` | 1.41ms | 1.78ms |
| `/storyreview/unlockStoryByCoin` | 1.00ms | 1.35ms |
| `/storyreview/rewardGroup` | 0.95ms | 1.18ms |
| `/storyreview/trailReward` | 0.95ms | 1.31ms |
| `/story/finishStory` | 0.63ms | 0.93ms |

### 4. 取舍与教训

- **`rts` 真值判断 bug**：参考实现用 `if (group.rts)` 判已领，JS 里 `-1` 是真值，会让默认 `rts=-1` 的组永远领不到；
  本实现按「正数时间戳 = 已领取」实现，官方存档里已领组恰好都是正数，语义自洽。
- **Raw 叶子**：`storyreview` 分区与 `status.flags` 都是对象，状态层会把 `Value::Object` 落成 Raw 叶子，因此必须
  「整对象读 → 改 Map → 整路径写回」；按子路径 `set_i64(["status","flags",id])` 会报 `hits a non-object`。
- **生成物函数名带端点前缀**：本切片的响应体函数是 `storyreview_read_story_body` / `story_finish_story_body` 等，
  不是裸 `read_story_body`（含 quest 的 `quest_*` 同理），按函数短名直写会 E0425。
- **奖励类型缺口**：`grant_rewards` 对 `CHAR` 仍 warn 跳过、`PLAYER_AVATAR` 落 inventory，试玩奖励里混有这两类时
  响应 items 会少一项 / avatar 进度写进 inventory（与本项目其它发奖路径一致，等 charBuild 与 avatar 域接上再统一）。

## 第六十切片：charBuild 收尾 4 端点（异格任务 / 密录 / 专精别名）

范围：`/charBuild/getSpCharMissionReward`、`/charBuild/addonStory/unlock`、`/charBuild/upgradeSpecialization`、
`/charBuild/completeUpgradeSpecialization`。后两个与 `/building/*` 同语义，只是服务码不同，net 直接复用既有
`ShardRequest::UpgradeSpecialization` / `CompleteUpgradeSpecialization`，没有新增 WAL。

### 1. 实现

| 层 | 改动 |
| --- | --- |
| 规则层 | 新文件 `crates/dtnext-rules/src/sp_char.rs`：`get_sp_char_mission_reward`（任务定位 / 已领 / `EVOLVE_PHASE` 条件 / 写 `troop.charMission` / 发奖）、`addon_story_unlock`（密录归属 + 持有 + `AWAKE` + `FAVOR` → 写 `troop.addon` 与 `medal.medals`，回勋章 id） |
| 内容包读取 | `char_meta_table` 根类 `clz_Torappu_CharMetaTable` 的 `SpCharMissions`（两层 `vec<{Key,Value}>`）、`handbook_info_table.HandbookDict` → `HandbookAvgList` → `UnlockParam`（`clz_Torappu_HandbookUnlockParam`，字符串字段）、`favor_table.FavorFrames`（201 帧）、`medal_table.MedalList` |
| shard | `OP_SP_CHAR_MISSION_REWARD=108`、`OP_ADDON_STORY_UNLOCK=109`；各 1 个 `ShardRequest` 变体 + `ShardWorker` 方法（先写 WAL 再结算）+ `PlayerWorker` 响应 + `apply_record` 重放分支 |
| net | 4 个 handler；异格任务 / 密录各直连微服务，专精别名复用既有请求 |

### 2. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，37 项全绿）

种子：真实存档副本，仅把 `char_1011_lava2` 的 `evolvePhase` 置 2、`char_211_adnach` 的 `favorPoint` 置 0
（覆盖 `EVOLVE_PHASE` 通过 / `FAVOR` 失败两侧边界）。

| 场景 | 结果 |
| --- | --- |
| `char_121_lava/mission_1` | items CARD_EXP×60 + GOLD×25000，gold 5,729,506 → 5,754,506、inventory 2002 2096，`troop.charMission` 写 2 |
| `char_1011_lava2/mission_1`（精英化条件） | items MATERIAL×4 + CARD_EXP×80 + GOLD×80000，gold → 5,834,506、2003 → 192、30093 → 30 |
| `char_1027_greyy2/mission_0` | `EVOLVE_PHASE`（精2 Lv1）通过，标记写 2、gold → 5,864,506 |
| 重复 / 已领 / 未知任务 / 精英化不足 | 400（`任务奖励已领取` / `异格干员任务不存在` / `未满足异格干员任务条件`） |
| `char_122_beagle/story_beagle_set_1` | `rewards:null`、`pushMessage:[{path:"medalFinish",payload:{idList:["medal_story_beagle_1"]}}]`、addon story `{fts,rts}=1700000000`、勋章 `rts=-1` |
| 重复解锁 | 200、delta 为空（写全同值）、仍回同一勋章（与参考实现一致） |
| 未知密录 / 未持有干员 / 精英化不足 / 信赖不足 | 400（四种文案） |
| charBuild 专精别名 | 即时专一（`skills[2].specializeLevel=1`、`state=0`）、无训练时完成 200 空增量、已满级空增量 |
| 畸形体 / 无 secret | 400 / 401 |

崩溃重放：kill -9 后同 WAL 重启（`pending_records=17`），18 项重放断言全绿——三处 `troop.charMission` 标记、
`troop.addon.char_122_beagle.story`、`medal.medals.medal_story_beagle_1`、`troop.chars.253.skills[2].specializeLevel=1`、
gold 5,864,506、inventory `2002/2003/30093`；重复调用仍空增量。7 条 replay 告警全部是原始请求本应失败的记录
（重复领 / 未知任务 / 条件不足 / 未知密录 / 未持有 / 信赖不足 / 精英化不足）——WAL 先于规则校验写入属既有设计。

### 3. 端点延迟（release + Node fetch，40 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/charBuild/getSpCharMissionReward` | 0.64ms | 1.33ms |
| `/charBuild/addonStory/unlock` | 0.97ms | 1.47ms |
| `/charBuild/upgradeSpecialization` | 0.69ms | 0.94ms |
| `/charBuild/completeUpgradeSpecialization` | 0.62ms | 0.86ms |

### 4. 取舍与教训

- **全局 map 的键**：`troop.charMission` 与 `troop.addon` 都是 troop 下的全局对象、按 charId 键，不是干员实例里的字段；
  重放断言按 `troop.chars[instId].charMission` 读会全空（本次验证踩过一次，脚本改正后 18/18）。
- **`Param` 是字符串数组**：`clz_Torappu_SpCharMissionData.Param` 为 `vec<string>`，要按 `List::str(i)` 逐项解析；
  `HandbookUnlockParam` 的 `UnlockParam1/2/3` 同样是字符串。
- **密录勋章可能不存在**：`medal_table` 里部分密录没有对应 `CharStoryUnlock` 勋章，此时只写 addon、响应 `pushMessage` 为空数组。
- **`CHAR` 奖励缺口**：异格任务奖励里若有 `CHAR` 类型仍按既有策略跳过（未实现干员入队），与本项目其它发奖路径一致。

## 第六十一切片：公开招募 7 端点 + 干员获取核心（gacha 7/12）

### 1. 实现

| 层 | 内容 |
| --- | --- |
| 规则层 | 新 `crates/dtnext-rules/src/char_grant.rs`（`grant_char`：新干员骨架 + 技能/模组归一化 + `curCharInstId` 自增 + 凭证；重复干员 dex 计数 / 潜能道具 / `potentialRank+1` / 按稀有度发凭证）；新 `crates/dtnext-rules/src/recruit.rs`（`RecruitData` + `OnceLock`、splitmix64 `Rng`、`refresh_tags`、`rarity_range`、`generate_valid_tags`、7 个端点函数，后三者带「重放记录值」参数）；`char_growth.rs` 的 `official_skills/reconcile_skills/char_equips/reconcile_equips` 与 `EquipInfo` 改 `pub(crate)` |
| 契约 | 160 → **167** 端点（7 条 `type_source:"internal"`、POST/200/delta）；`RESPONSE_COUNT` 153 → 160；`contract-gen --check` 一致 |
| shard | WAL `OP_RECRUIT_SYNC=110` … `OP_RECRUIT_REFRESH_TAGS=116`（7 个）；7 个 `ShardRequest` 变体 + dispatch + `ShardWorker` 方法（先跑规则拿随机结果，再写 WAL，最后拼 delta）+ `PlayerWorker` 响应 + `apply_record` 7 个重放分支 |
| net | 7 个 handler（`Handler::SyncNormalGacha/FinishNormalGacha/NormalGacha/BoostNormalGacha/CancelNormalGacha/BuyRecruitSlot/RefreshTags`） |

`finishNormalGacha` 的响应形状在 shard 内用 `granted_items_json` 拼
`{"result":0,"charGet":{"charInstId":…,"charId":…,"isNew":…,"itemGet":[…],"potent":{…}},"playerDataDelta":…}`。

### 2. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000）

| 用例 | 结果 |
| --- | --- |
| `syncNormalGacha` | 4 个到期槽 `state 2→3`，空 delta |
| `cancelNormalGacha` | 槽位清空并重新给 5 个标签 |
| `buyRecruitSlot` | 第 5 槽建立；`slotId=99` / `-1` → 400「未知招募位」 |
| `normalGacha` | 写 `state=2`、`selectTags`、`startTs/realFinishTs`、5 个 tags；招聘许可 112→111 |
| `boostNormalGacha` | `state=3`、`realFinishTs=now`；加急许可 639→638；重复调用不再扣 |
| `finishNormalGacha` | 两次均出重复干员：`result:0` + `charGet`，dex 计数与实例号写入、`curCharInstId` 不变、`potent.now == potentialRank` |
| finish 未开始 / 未完成 | 400（两种文案） |
| `refreshTags` | HIRE `slot_23` 人脉 `refreshCount` 2→1→0，第 3 次空 delta（不再扣） |
| 畸形体 / 无 secret | 400 / 401 |

新干员路径（第二套种子：删掉 111 个 2-4 星干员的 `dexNav` 条目，让 540 分钟保底池只剩未拥有干员）：
`isNew:true`、实例号 318、`curCharInstId` 318→319、高级凭证 161→162、新干员字段全部为默认值（1 级 / 0 信赖 / 0 潜 /
`skin="{charId}#1"` / `CN_MANDARIN`）、技能与模组已按阶段归一化，共 12 项断言全绿。

崩溃重放：主场景 kill -9 后同 WAL 重启（`pending_records=19`）11 项断言全绿；新干员场景（`pending_records=5`）5 项全绿。
随机结果都在 WAL payload 里，重放不会重新抽卡，也不会多发凭证/潜能道具。

### 3. 端点延迟（release + Node fetch，30 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/gacha/syncNormalGacha` | 0.69ms | 1.90ms |
| `/gacha/cancelNormalGacha` | 0.59ms | 1.05ms |
| `/gacha/buyRecruitSlot` | 0.60ms | 0.75ms |
| `/gacha/refreshTags` | 0.58ms | 0.89ms |
| `/gacha/normalGacha` | 0.58ms | 0.86ms |
| `/gacha/boostNormalGacha` | 0.59ms | 1.09ms |
| `/gacha/finishNormalGacha` | 0.40ms | 0.71ms |

首次调用都含一次 `RecruitData` 构建（解析 `RecruitDetail` 与 character_table），之后走 `OnceLock` 缓存。

### 4. 取舍与教训

- **本地化名与英文名**：`GachaTable.RecruitDetail` 里是客户端本地化名（中文），只有机器人/联动干员写英文名。
  最初只按 `Appellation` 匹配，可招募池只剩 7 人、稀有度池几乎为空，表现为 `refreshTags`/`cancel` 的标签偶发空数组、
  以及抽卡几乎没有候选；改成同时匹配 `Name` 与 `Appellation` 后 166 人、`by_rarity=[11,5,16,42,56,36]`。
- **首次新干员 dex 计数**：参考实现先写 `count=0` 再自增，落库是 1；实现里直接写 1，否则首次新干员的收藏计数会少 1。
- **槽位写粒度**：槽位必须逐字段写（`state`、`startTs` 等），整槽写对象会落成 Raw 叶子，之后按子路径读会报
  `state path [...] hits a non-object`（与前面切片的状态层约束一致）。
- **`RecruitDetail` 的换行**：段内换行是字面反斜杠 + `n` 两个字符，不是真换行；解析前要还原，段间分隔是 `----` 行。
- **`CHAR` 奖励缺口**：`grant.rs` 仍跳过 `CHAR` 类型奖励，招募路径走的是新的 `grant_char`；后续若让任务/邮件发干员，
  应把 `grant.rs` 的 `CHAR` 分支接到 `grant_char` 上。

## 第六十二切片：回溯域 3 端点（retro 3/3）

### 1. 实现

| 层 | 内容 |
| --- | --- |
| 规则层 | 新 `crates/dtnext-rules/src/retro.rs`：`unlock_retro_block`（`RetroUnlockCost` 读取 + 块/余额校验 + 扣结晶置 open）、`retro_trail_reward`（`RetroTrailList` 查奖励、`StageList` 星级求和校验、`retro.trail` 幂等、`grant_reward` 发放）、`retro_pass_reward`（占位空列表） |
| 契约 | 167 → **170** 端点（3 条 `type_source:"internal"`）；`RESPONSE_COUNT` 160 → 163；`contract-gen --check` 一致 |
| shard | WAL `OP_RETRO_UNLOCK_BLOCK=117`、`OP_RETRO_TRAIL_REWARD=118`；2 个 `ShardRequest` 变体 + dispatch + worker（先跑规则写 WAL，再拼响应）+ 重放分支 |
| net | 3 个 handler（`Handler::RetroUnlockBlock/RetroTrailReward/RetroPassReward`），通行证奖励直接回空 `items` |

### 2. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，24 项全绿）

种子把 3 个不在存档里的回溯块（`permanent_sidestory_25/26/27_*`）置 `{locked:1,open:0}`，`retro.coin=2`。

| 用例 | 结果 |
| --- | --- |
| 解锁 25 | 200，`result:0`，`retro.coin` 2→1，块 `open=1/locked=0` |
| 解锁 26 | 200，`result:0`，`coin` 1→0 |
| 解锁 27（余额不足） | 200，`result:1`，空增量 |
| 重复解锁 25 / 未知块 | 200，`result:1`，空增量 |
| 轨迹奖励 `trailReward_sidestory_14_4`（家具） | `items=[{id:furni_dropS026_envy_01,count:1,type:FURN}]`，`building.furniture.count` 1→2 |
| 重复领取 | 200，`items:[]`，空增量 |
| 轨迹奖励 `trailReward_sidestory_2_7`（皮肤） | `items=[{id:char_212_ansel@summer#1,type:CHAR_SKIN}]`，`skin.skinTs=1700000000` |
| 星级不足（`sidestory_11_4`，需 48 星、实际 45） | `items:[]`，空增量，不写标记 |
| 未知奖励 id | `items:[]`，空增量 |
| 通行证奖励 | 200，`items:[]`，空增量 |
| 畸形体 / 无 secret | 400 / 401 |

崩溃重放：kill -9 后同 WAL 重启（`pending_records=12`），11 项断言全绿——`coin=0`、块 25/26 已开、块 27 仍锁、
两条 trail 标记为 1、家具计数 2、皮肤 `skinTs=1700000000`；重复解锁/领取仍 `result:1`/空增量。

### 3. 端点延迟（release + Node fetch，40 次；热进程）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/retro/unlockRetroBlock` | 1.00ms | 3.94ms |
| `/retro/getRetroTrailReward` | 0.70ms | 0.97ms |
| `/retro/getRetroPassReward` | 0.38ms | 0.91ms |

冷进程首个解锁请求会触发玩家物化，实测偶发 ~120ms（与既有首请求成本同性质，不计入稳态）。

### 4. 取舍与教训

- **星级门槛的口径**：参考实现用 `dungeon.stages[stageId].state` 求和并「单关封顶 3、异常值按 0」，本实现一致；
  用 `StageList`（21-36 关）而不是全部关卡，避免把同插曲之外的进度算进来。
- **通行证奖励没有数据源**：参考仓库的 `retroData.rewards` 是手工数据，官方 `activity_table` 的 `schema.json` 里没有该字段；
  照实返回空 `items` 比伪造奖励更安全（客户端对空列表的展示是「暂无可领」）。
- **CHAR 奖励的坑**：轨迹奖励里有 30 个干员奖励，`grant.rs` 目前跳过 `CHAR`；本实现遇到时直接回空且**不写已领标记**，
  等 `grant.rs` 接入 `grant_char` 后再放开（否则会永久吞掉玩家奖励）。
- **每周结晶补充**：`retro.supplement` 的周重置与登录补发在参考实现由 `refresh:weekly` 事件驱动；本项目没有事件系统，
  该逻辑应挂到签到/状态刷新链路，未在本切片实现（已记入已知缺口）。

## 第六十三切片：CHAR 奖励接入发放管道

### 1. 动机

`crates/dtnext-rules/src/grant.rs` 是任务 / 邮件 / 兑换 / 剧情 / 勋章 / 回溯共用的「发奖励」管道，
它对 `CHAR` 类型一直 fail-closed：记一条 warn、返回 false、调用方因此不写已领标记。副作用有两层：

- 回溯轨迹里 30 个干员奖励（`RetroTrailList` 的 `RewardItem.Type=CHAR`）永远领不到；
- 任务 / 邮件里若有干员奖励同样发不出去（本内容包只有一个任务带 CHAR 奖励：`act4mainssPermanent_5` → `char_4226_veen`）。

### 2. 实现

| 改动 | 内容 |
| --- | --- |
| `grant_reward` / `grant_rewards` | 增加 `package: Option<&Package>` 参数；`CHAR` 分支调用 `char_grant::grant_char(state, package, now, id, "NORMAL")`，数量按 `count.clamp(1, 8)` 循环；缺包时仍 warn + 返回 false |
| 调用点 | 规则层 17 处（checkin ×3、mission ×3、medal、sp_char、story_review ×2、quest ×4、retro、char_grant），按各函数的 `package` / `pkg` / `Option<&Package>` 逐处透传 |
| `char_grant::push_grant` | 增加 `&Package` 参数（新干员凭证 / 潜能道具 / 资质凭证的发放要读 `item_table`），10 处调用同步透传 |
| shard 重放 | `OP_GRANT_MAIL_ITEMS` 传 `package.map(|value| &**value)`；`mail_grant_items_response` 传 `self.package.as_deref()` |

### 3. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，4 场景 35 项断言全绿）

| 场景 | 断言要点 |
| --- | --- |
| ① 回溯轨迹领重复干员（`permanent_sidestory_1_...` / `trailReward_sidestory_1_1`，`char_220_grani` 已满潜） | `items=[{id:char_220_grani,count:1,type:CHAR}]`；`dexNav.character.count` 1→2；`inventory.p_char_220_grani` +1；`status.hggShard` +5（Rarity 4）；`potentialRank` 保持 5；`retro.trail` 标记写入；重复领取空 `items` |
| ② 同一奖励走新干员路径（种子删 `dexNav.character.char_220_grani` + `troop.chars["96"]`） | 建档 `{charInstId:318,count:1}`；`troop.chars[318]` 为 1 级 / 精 0 / 潜 0 / `skin=char_220_grani#1` / 仅首技能 `unlock=1`；`troop.curCharInstId` 318→319；`status.hggShard` +1 |
| ③ 任务 CHAR（`act4mainssPermanent_5`） | `confirmMission` 回 `items=[CHAR char_4226_veen]`；`dexNav` 建档 + `troop.chars[318]` 入队；任务 `state=3/confirmed=1` |
| ④ 邮件 CHAR 附件 | 种子模板 `items:[{type:CHAR,id:char_4226_veen,count:1}]`；`receiveMail` 回 CHAR 条目并入队；重复领取空 `items` |

崩溃重放：场景① kill 后同 WAL 重启 `pending_records=5`，`dexNav.count` 仍 2（不是 3）、潜能道具 1、`hggShard=166`、
`potentialRank=5`、已领标记保留，重复领取空 `items`；场景③ `pending_records=4`，`dex` 计数 1、凭证 162、
`confirmed=1`，重复确认空 `items`。

### 4. 取舍

- **签名而非全局状态**：把包作为显式参数穿进整条发放管道，虽然改了 17 处调用点，但避免了「发放时读取某个全局内容包」的隐式依赖，
  重放路径也能安全拿到同一份包。
- **数量上限**：`CHAR` 奖励的 `Count` 正常是 1，用 `clamp(1, 8)` 防御畸形数据把「重复干员结算」循环放大。
- **缺包 fail-closed**：回 false 让调用方保持「不写已领标记」的语义，宁可当场失败可重试，也不吞奖励。

## 第六十四切片：剿灭作战 campaignV2 3 端点

### 1. 范围

| 端点 | 语义 | 响应要点 |
| --- | --- | --- |
| `/campaignV2/getBreakReward` | 按 `BreakLadders` 逐档结算剿灭档位奖励 | `feeAdd` + `items`（合并后）+ delta |
| `/campaignV2/getExMissionReward` | 领取剿灭委托奖励（4 条 `exterminateActivity_1..4`） | `feeAdd` + delta |
| `/campaignV2/battleSweep` | 代理指挥扫荡：扣 1 张代理卡 + 理智，发合成玉 | `result` / `currentFeeBefore` / `currentFeeAfter` / `diamondMaterialRewards` + delta |

选择理由：官方 `campaign_table` 齐备（Campaigns 37 / CampaignMissions 4 / CampaignGroups 21 / CampaignRegions 37 / CampaignZones 16 /
StageIndexInZoneMap 23 / CampaignRotateStageOpenTimes 34），参考实现 `app/game/modules/campaignV2/{routes,campaign-sweep,accrue}.ts`
全部走 `excel.StageTable` + `excel.CampaignTable`，没有参考仓库手工维护的数据文件——与 crisis、gacha 剩余 5 个、depot 不同。
`battleStart` / `battleFinish` 依赖战斗内核，本切片不做，`maxKills` 只能来自存档/运营。

### 2. 实现

| 模块 | 内容 |
| --- | --- |
| `crates/dtnext-rules/src/campaign.rs`（新建） | `break_reward` / `ex_mission_reward` / `battle_sweep`；`campaignsV2` 整对象读改写；周界 `(days+3).div_euclid(7)`（`days=(ts+14400).div_euclid(86400)`，即 UTC+8 周一 04:00）；`ensure_week` 补 `campaignTotalFee`（缺省 1800）/`campaignCurrentFee`/`lastRefreshTs` 并按周清零；`budget_read` 跨周只读视 0 |
| WAL | `OP_CAMPAIGN_BREAK_REWARD=119`（payload `{stageId,indexList}`）、`OP_CAMPAIGN_EX_MISSION_REWARD=120`（`{missionId}`）、`OP_CAMPAIGN_BATTLE_SWEEP=121`（`{stageId,itemId,instId}`） |
| 契约 | 170 → **173** 端点（全部 internal/200/delta）；生成 `Handler::{BattleSweep,GetBreakReward,GetExMissionReward}`、`CampaignSweepRequest{stage_id,item_id,inst_id}`、`CampaignConfirmBreakRewardRequest{stage_id,index_list}`、`CampaignGetCommonMissionRewardRequest{id}`；服务码覆盖 169 → **172/348** |
| shard / net | 3 个 `ShardRequest` 变体 + dispatch + `ShardWorker` 方法（player_mut → 规则 → WAL → `take_delta_part` → 响应）+ 3 个重放分支；net 3 个 handler 在 `Handler::LockChar` 前 |

关键细节：`campaignsV2.instances[stageId].rewardStatus` 是数组，状态层把数组落成 Raw 叶子，因此该分区必须整体读出、改完整体写回；
`BreakLadders` 的 `RewardItem` 是 `clz_Torappu_ItemBundle`，`Type` 是枚举（用 `pkg.enum_name("enum__Torappu_ItemType", rec.i64("Type"))`）。

### 3. 行为验证（真实存档 + 内容包 `7b477ef3…` + 冻结 1700000000，39 项断言全绿）

种子：真实存档副本，`campaignCurrentFee=0`、`lastRefreshTs=1700000000`、camp_01/camp_02 `rewardStatus` 全 0、`missions` 全 0、
`status.ap=22`、`lastApAddTime=1700000000`、代理卡 `consumable.EXTERMINATION_AGENT[597].count=5`。

| 场景 | 断言要点 |
| --- | --- |
| camp_01 一键领 8 档（`indexList=[]`） | `feeAdd=0`（额度已满 1800）；`items` 合并 5 条：`4005`×24、`4004`×24、`2002`×28、`2003`×45、`4001`×118000；gold 5,729,506→5,847,506；`rewardStatus` 全 1；重复调用空增量 |
| camp_02 指定 `[0,3]` | `feeAdd=100`（两档×50）；`diamondShard` 1,570→1,670；`items` 4 条；状态 `[1,0,0,1,0,0,0,0]` |
| `getExMissionReward` | `mission_1` → `feeAdd=25`、`missions={1:2,2:1,3:1,4:1}`（领取前按最大 `maxKills` 惰性刷新）；`mission_4` → `feeAdd=25`、`mission4=2`；重复/未知 mission → `feeAdd=0` 空增量 |
| `battleSweep` camp_01（instId 597） | `result:0`、`currentFeeBefore=150` / `currentFeeAfter=550`、`diamondMaterialRewards=[{id:"4003",count:400,type:"DIAMOND_SHD"}]`、ap 22→2、卡 5→4、`diamondShard` 2,120 |
| 反例 | 再次 sweep（理智不足）→ `result:1`、before/after 不变；缺 `stageId` → 400；缺 `itemId` / 错 item（3003）/ 未知 stage / 不存在的 instId → `result:1`；畸形 JSON → 400；无 secret → 401 |

### 4. 崩溃重放与周重置

- kill -9 后同 WAL 重启：`pending_records=18`，`/account/syncData` 与崩溃前 deep-equal；重复领取 / 重复委托 / 重复扫荡仍空增量或 `result:1`（不重复发奖）。
- 周重置：`frozen_time=1700604800`（+604800）同 WAL 重启 → `getBreakReward` camp_02 一键 → `feeAdd=300`（6 档×50），
  delta `campaignsV2={campaignCurrentFee:300,lastRefreshTs:1700604800}`；`missions` 不重置（重置只作用于每周合成玉额度）。

### 5. 延迟（release，node fetch 40 次，含客户端开销）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/campaignV2/getBreakReward` | 0.85ms | 1.45ms |
| `/campaignV2/getExMissionReward` | 0.72ms | 1.06ms |
| `/campaignV2/battleSweep`（成功路径） | 0.91ms | 1.61ms |

首个成功请求 28ms（含玩家物化与内容包首次读取），之后走缓存。

### 6. 取舍与教训

- **`campaignsV2` 整对象读改写**：`rewardStatus` 是数组，状态层会落成 Raw 字节叶子，任何子路径写入都会报 `hits a non-object`；
  整体读→改→写回是这套状态层下唯一稳定的做法（与 retro / storyreview / diy 的教训一致）。
- **惰性刷新代替事件**：没有 battleFinish，`missions` 的 0→1 推进改成领取时按当前最大 `maxKills` 刷新；
  等战斗内核接入后应改为 battleFinish 里调用 `refreshCampaignMissions`。
- **先校验后消耗**：`battleSweep` 的所有前提（关卡、实例、代理卡、理智、额度）都在写档前完成，失败路径不扣卡不扣理智，
  避免「失败但已扣资源」需要补偿的语义。
- **额度封顶拆两处**：`getBreakReward` 的 `feeAdd` 与 `battleSweep` 的合成玉数都按 `min(收益, 本周剩余额度)` 计，
  但档位/委托的领取标记仍照常写，避免额度满时把奖励卡成「永远领不了」。

## 第六十五切片：开服签到 3 端点 + 邀请 4 端点 + 邮件收藏列表

### 1. 范围

| 端点 | 来源 | 语义 |
| --- | --- | --- |
| `/activity/getChainLogInReward` | `open_server_table` + 存档 `openServer.chainLogin` | 连签第 N 天奖励（`history[N]==1` 才可领，领后置 0），回单条 `ActivityItemModel` |
| `/activity/getChainLogInFinalRewards` | 同上（第 7 档） | 连签终奖，回数组；要求 `history[6]==1`（客户端下标 6） |
| `/activity/getOpenServerCheckInReward` | `open_server_table` + 存档 `openServer.checkIn` | 累计签到第 N 档，回单条对象；14 档全领完把 `isAvailable` 置 false |
| `/invite/switchInviteAccept` | 存档 `invite[type][id]` | 写 `closeAccept = (operate==0)`，回 `result:0` |
| `/invite/processInvite` | 同上 | 按 `(fromUid,fromIdx)` 从 `inviteList` 删条，幂等 |
| `/invite/refreshInviteList` | 无状态 | 客户端响应类型只有增量 → 空增量 |
| `/invite/sendInvite` | 无状态 | `result:0` + 空增量 |
| `/mailCollection/getList` | `display_meta_table.MailArchiveData` | `{collections:[92 个收藏 id],extra:[]}`，plain envelope |

### 2. 实现

- 规则层新增 `crates/dtnext-rules/src/open_server.rs`：`active_schedule_id` 按 `StartTs<=now<=EndTs` 选时段，
  `package.record(OPEN_SERVER_TABLE, "DataMap", id)` 取该时段数据，`list(container).table(i).table("Item")`
  读 `ItemId/Count/ItemType`；`ensure_daily` 负责结构兜底 + 惰性日推进（`openServerRefreshDay` 日键，`(now+14400)/86400`）；
  领取顺序为「清 history 槽 → `grant_rewards` → 整体写回 `openServer`」，不可领取路径也写回（保存推进结果）。
- 规则层新增 `crates/dtnext-rules/src/invite.rs`：`invite` 分区整体读改写（含数组，状态层会落 Raw 叶子）。
- shard：新增 `ShardRequest::{ActivityChainLogInReward, ActivityChainLogInFinalRewards, ActivityOpenServerCheckInReward,
  InviteSwitchAccept, InviteProcess, MailCollectionSnapshot}`，前 5 个写 WAL 后取 `take_delta_part` 拼信封，
  `MailCollectionSnapshot` 只读内容包（嵌套 `MailArchiveData.MailArchiveInfoDict[].Key`）并直接回
  `{"collections":[...],"extra":[]}`；net 端 3 个邀请只读端点直接 `json_ok`。
- WAL：`OP_CHAIN_LOGIN_REWARD=122`、`OP_CHAIN_LOGIN_FINAL_REWARDS=123`、`OP_OPEN_SERVER_CHECKIN_REWARD=124`、
  `OP_INVITE_SWITCH_ACCEPT=125`、`OP_INVITE_PROCESS=126`，重放走同一套规则函数（`openServer` 惰性推进依赖
  `record.ts` 与存档里的日键，重放不会重复推进——日键已在首次执行的 WAL 记录里落盘）。

### 3. 行为验证（真实存档 + 官方内容包 `7b477ef3…` + 冻结 1700000000）

| 场景 | 结果 |
| --- | --- |
| 首访（history 为空） | `openServer.chainLogin.history=[1]`、`checkIn.history=[1]`、`openServerRefreshDay=19676`、`isAvailable=true` |
| `getChainLogInReward{index:0}` | `reward={id:"4003",count:600,type:"DIAMOND_SHD"}`、`diamondShard` 1,570→2,170、`history[0]=0` |
| 重复领取 / 越界 index=99 | `reward:null`、空增量 |
| `getOpenServerCheckInReward{index:0}` | `reward={id:"4001",count:5000,type:"GOLD"}`、gold 5,729,506→5,734,506 |
| `getChainLogInFinalRewards`（无第 7 档） | `rewards:[]` 空增量 |
| B 轮（`history=[1×7]`） | 终奖 `rewards=[{id:"char_173_slchan",count:1,type:"CHAR"}]`、`history[6]=0`；累计签到第 2 档 `2002`×15（inventory 2036→2051） |
| C 轮（`frozen_time=1800000000` 在活动窗口外） | 两个领取端点均 `reward:null`，history 保持空、无 `openServerRefreshDay`（不推进） |
| 邀请 | `switchInviteAccept operate:1/0` 写 `closeAccept` false/true；`processInvite` 删 `(1002,0)` 后列表剩 1 条，重复调用空增量；`refreshInviteList`/`sendInvite` 空增量 / `result:0` |
| 邮件收藏 | `collections` 92 条（`mail_ap_2019_*`/`mail_500w_*` 等）、`extra:[]`、无 `playerDataDelta` |
| 负例 | 畸形 index/body 4 种 → 400；无 secret → 401 |

### 4. 崩溃重放

kill -9 后同 WAL 重启：`pending_records=12`、stderr 空；`/account/syncData` 的 `openServer`/`invite`/gold/diamondShard
与崩溃前逐字段一致，重复领取/重复 `processInvite` 仍空增量。

### 5. 延迟（release，node fetch 40 次，含客户端开销）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/mailCollection/getList` | 0.71ms | 1.24ms |
| `/activity/getChainLogInReward` | 0.59ms | 0.86ms |
| `/activity/getChainLogInFinalRewards` | 0.56ms | 0.81ms |
| `/activity/getOpenServerCheckInReward` | 0.52ms | 0.86ms |
| `/invite/switchInviteAccept` | 0.51ms | 0.75ms |
| `/invite/processInvite` | 0.49ms | 0.72ms |
| `/invite/refreshInviteList` | 0.31ms | 0.83ms |
| `/invite/sendInvite` | 0.23ms | 0.38ms |

### 6. 取舍与教训

- **惰性刷新代替事件总线**：参考实现靠 `refresh:daily`，本项目没有全局事件；用存档里的日键 + 请求时推进，
  重启后自洽（WAL 重放也不会二次推进，因为推进结果已随首次记录落盘）。
- **响应形状以客户端为准**：`GetChainLogInRewardResponse.reward` 是单条 `ActivityItemModel`，参考实现回数组属自身偏差；
  本实现按客户端契约回单条对象/数组（终奖），避免客户端反序列化失败。
- **history 槽位为对象内字段**：`history_slot`/`clear_history_slot` 必须先取 `chainLogin`/`checkIn` 对象再取
  `history` 数组——早期按「key 直接是数组」写会在测试里静默返回 `null`（连签永远领不到），由首轮验证暴露。
- **嵌套 dict 不能用 `package.keys`**：`display_meta_table` 的 `MailArchiveInfoDict` 未登记为顶层容器，
  必须走 `root_record → table("MailArchiveData") → list("MailArchiveInfoDict")` 逐条读 `Key`。

## 第六十六切片：陷阱队 / 演出剧情 / 遥测 stub / 矢量突破赛季记录（6 端点）

范围：`/templateTrap/setTrapSquad`、`/performanceStory/startStory`、`/survey/startSurvey`、`/admin/cheat`、
`/admin/getVersion`、`/vecBreakV2/getSeasonRecord`（templateTrap 1/1、performanceStory 1/1、survey 1/1、admin 2/2、vecBreakV2 1/1）。

### 1. 实现

| 层 | 改动 |
| --- | --- |
| rules | 新 `template_trap.rs`（整分区读改写 `templateTrap.domains[id].squad`，缺参/未知领域回 `applied=false` + `changed=false`）、
| | `performance_story.rs`（`display_meta_table.StoryVariantData` 变体键 + `StoryId` 白名单，整分区写 `performanceStory.unlock`）、
| | `vec_break.rs`（`activity_table.Activity.TypeActVecBreakV2Data` 逐条 Key 匹配 → 当前赛季；32 关 state；最佳核心突破层；`VEC_BREAK_V2` 的 buff/showTs/squads） |
| contract | 6 条（4 个 delta、2 个 plain），`RESPONSE_COUNT` 175；`contract-gen` = 187 endpoints / 186 covered |
| shard | `OP_TEMPLATE_TRAP_SET_SQUAD=127`、`OP_PERFORMANCE_STORY_START=128`；2 个写变体 + 1 个只读 `VecBreakSeasonRecord`；重放分支复用同一规则函数 |
| net | 6 个 handler（陷阱队成功体手拼 `trapDomainId/trapSquad/playerDataDelta`、失败体 `result:1`；stub 直接 `json_ok`） |

### 2. 行为验证（真实存档 + 内容包 7b477ef3… + 冻结 1700000000，32 项全绿）

| 场景 | 结果 |
| --- | --- |
| `setTrapSquad{act32side,[trap_ads]}` | 回显 `trapDomainId/trapSquad`；delta `templateTrap.domains.act32side.squad=["trap_ads"]` |
| 同值再写 | 200 空增量（且不写 WAL） |
| 未知领域 `act99side` / 缺 `trapSquad` / 空体 `{}` | `result:1` + 空增量 |
| `startStory` 变体键 / `StoryId` | 分别写 `performanceStory.unlock[...variation01]=1`、`...level_main_15-15_end=1`，重复空增量 |
| 未知 storyId | 400「未知演出剧情：nope」 |
| survey/admin stub | `{}` / `{status:0,result:0}`（逐字节） |
| `getSeasonRecord` | `seasons.act3break`；stageInfo 32 关（offense 12 + hard 4 + defense 16），种子通关的 `act3break_07/_h02/_sp03` state=3、未玩关 0；`bestRecord.stageId=act3break_07`、`buff=["act3break_02"]`、`showTs=1700000123`、`squad=[]`、`assistChar={}`；两次调用完全一致 |
| 负例 | 畸形 body → 400；无 secret → 401 |

### 3. 崩溃重放

kill -9 后同 WAL 重启：`pending_records=4`（1 条 syncData 就绪探针 + 陷阱队 1 + 演出剧情 2，同值写入不记账）、stderr 空；
`/account/syncData` 的 `templateTrap.domains.act32side.squad` 与 `performanceStory.unlock` 两个键逐值复演，
重复写仍空增量，赛季记录不变。

### 4. 延迟（release，node fetch 40 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/templateTrap/setTrapSquad` | 0.68ms | 1.57ms |
| `/performanceStory/startStory` | 0.66ms | 0.93ms |
| `/survey/startSurvey` | 0.22ms | 0.37ms |
| `/admin/cheat` | 0.22ms | 0.40ms |
| `/admin/getVersion` | 0.22ms | 0.78ms |
| `/vecBreakV2/getSeasonRecord` | 1.80ms | 2.74ms |

### 5. 取舍与教训

- **嵌套 dict 只能顺序遍历**：`activity_table` 的 manifest 索引只覆盖顶层字段，`TypeActVecBreakV2Data` 必须
  `root_record → table("Activity") → list(...)` 逐条匹配 Key；赛季记录每次请求遍历 3 个赛季 × 32 关，未做缓存
  （若后续被高频轮询，可按内容包 hash 缓存 `SeasonConfig`）。
- **同值写入要区分 applied/changed**：首版对「与存档一致」也回 `applied=true` 并写 WAL，重启 `pending_records` 多出 1 条；
  改为 `applied`（业务成功）/`changed`（需落盘）双标志后，同值请求既不产生 delta 也不记账。
- **stub 端点不要臆造存档字段**：survey/admin 参考实现就是遥测/管理端别名，只回固定体；赛季记录只读，不懒初始化
  `activity.VEC_BREAK_V2`（真实存档缺该键时按 `[]/now/[]` 兜底）。

## 第六十七切片：仓库/凭证 8 端点（depot 8/8）

### 1. 实现面

| 层 | 内容 |
| --- | --- |
| rules | `depot.rs`（VoucherTable/voucher.json、material_pool、voucher_info/detail_json/char_info_json/material_info_json、voucher_gacha、plan/apply char/material voucher、use_option_voucher、full_potential_target/use_full_potential；splitmix64 `VoucherRng` + FNV-1a `voucher_seed`）；`item.rs` 的 `deduct`/`grant` 提升 `pub(crate)`；`char_ops.rs` 按 itemType 放行逐干员满潜道具 |
| data | `data/depot/voucher.json`（155,760B / 28 条 CHAR_VOUCHER）；配置 `voucher_path`（缺省即该路径） |
| contract | 8 条（3 个只读 + 5 个写），`RESPONSE_COUNT` 175 → 183；`contract-gen` = 195 endpoints / 194 covered |
| shard | WAL `OP_DEPOT_VOUCHER_GACHA=129`、`OP_DEPOT_USE_CHAR_VOUCHER=130`、`OP_DEPOT_USE_MATERIAL_VOUCHER=131`、`OP_DEPOT_USE_FULL_POTENTIAL=132`、`OP_DEPOT_USE_OPTION_VOUCHER=133`；随机结果写 payload；`ShardOptions.voucher_path` 启动读入 |
| net | 8 个 handler（getVoucherDetail/charInfo/materialInfo 由分片手拼 JSON + 增量；其余走生成 body） |

### 2. 行为验证（真实存档 + 内容包 7b477ef3… + 冻结 1700000000，55 项全绿）

| 场景 | 结果 |
| --- | --- |
| 材料凭证详情 | voucherType=MATERIAL_VOUCHER、pickNum=1、itemList 21 项（30013…31113） |
| 干员凭证详情 | voucherType=CHAR_VOUCHER、itemList 4 项（char_108_silent/107_liskam/174_slbell/144_red） |
| 未登记凭证 | getVoucherDetail 回空体 + 增量；getCharGachaVoucherDetail 回 `info:null`；getMaterialVoucherDetail pool 空 |
| 材料凭证 info | pool 21 项、picId=凭证 id、首项 sortId=1；charInfo 对材料凭证回 MATERIAL_VOUCHER 池（参考实现同口径） |
| voucherGacha | 消耗 1（2→1），items `[{id:char_144_red,count:1,type:CHAR}]`；越池 charId 空 items 且不扣 |
| useCharGachaVoucher | 消耗最后一张后回空增量；无库存再调仍空 |
| useMaterialVoucher | count=2 扣 2 发 2；count=99/0 回空 itemGet 且不扣 |
| useOptionVoucher | 3211 合法回显 `[{id:3211,count:1}]` 并扣 1（2→1）；越池 30013 / 超池 count=2 / voucherCount=0 / choices 非数组 四类拒绝均不扣 |
| useFullPotentialItem | 5★ char_4119_wanqin（inst 266）potentialRank 0 → **4**（= MaxPotentialLevel−1），inventory `voucher_full_wanqin` 1→0；重复调用空增量 |
| 负例 | 缺 itemId / 畸形 JSON / 空体 useOptionVoucher → 400；无 secret / 错 secret → 401 |

### 3. 崩溃重放

kill -9 后同 WAL 重启：`pending_records=25`、stderr 空；`/account/syncData` 与重启前逐字段一致
（凭证余额 advanced_material_issue_voucher=3 / voucher_item_4pick1=0 / voucher_chip=1、满潜库存 0、干员潜能 4、
干员数 317、inventory 键 401）——随机抽中结果由 WAL payload 复演，不重抽。

### 4. 延迟（release，node fetch 20 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| `/depot/getVoucherDetail` | 1.22ms | 2.79ms（预热后 60 次；首次 19.8ms 为冷启动） |
| `/depot/getCharGachaVoucherDetail` | 0.58ms | 1.50ms |
| `/depot/getMaterialVoucherDetail` | 0.97ms | 1.89ms |
| `/depot/voucherGacha` | 0.40ms | 0.76ms |
| `/depot/useCharGachaVoucher` | 0.39ms | 0.62ms |
| `/depot/useMaterialVoucher` | 1.18ms | 2.11ms |
| `/depot/useFullPotentialItem` | 0.50ms | 0.79ms |
| `/depot/useOptionVoucher` | 1.20ms | 1.66ms |

### 5. 取舍与教训

- **客户端内容包不含干员凭证池**：VOUCHER_PICK/CGACHA/MGACHA 自身的 `VoucherRelateList` 为空，池只在官服导出的
  `voucher.json` 里。按「可选辅助数据文件」接入（仿 social/mail 的 path 模式），缺文件只关干员池、不阻塞其余 6 个凭证端点，
  避免为 155KB 单文件引入大体积服务端转储。
- **材料池挂在被换物品上**：`VoucherRelateList` 的条目只有 `VoucherId`/`VoucherItemType`，池物品 id 是遍历到的 key；
  按「值反查」建池是唯一读法（与参考实现一致）。
- **满潜道具需放行 itemType**：`boost_potential` 原白名单只认 PotentialItemId 三兄弟 + 一张通用凭证，
  `voucher_full_*` 会全被拒；补「itemType==VOUCHER_FULL_POTENTIAL 也放行」后才通。
- **拒绝路径的 WAL 记录**：useOptionVoucher 在规则校验前就 `log_record`，拒绝时留下无副作用记录（重放为 no-op）。
  优先保证「先记账后改状态」的崩溃安全，代价是 rejection 也占一条 seq；后续若在意可在预判通过后再记账。


## 第六十八切片：保全派驻 / 爬塔 12 端点（tower 12/12）

### 1. 实现面

| 层 | 内容 |
| --- | --- |
| rules | 新建 `tower.rs`（约 1800 行）：TOWER_TABLE 12 个容器访问（Towers/Levels/MainCards/SubCards/TacticalBuffs/SeasonInfos/MissionData/MissionGroup/DetailConst/RewardInfoList*）、8 状态守卫、create/initGodCard/initGame/initCard/battleStart/battleFinish(+replay)/recruit/chooseSubGodCard/settle/layerReward/seasonMissionAward/sweep、7 种赛季任务模板推进、RFC1321 MD5 + AES-128-CBC 解密、splitmix64 Rng + FNV-1a tower_seed；奖励统一 `item::grant`、扣费 `item::deduct` |
| contract | 12 条（全部 implemented，source client-observed、type_source internal）；`RESPONSE_COUNT` 183 → **185**；`contract-gen` = 207 endpoints / 206 covered / 348 service codes；手工按 ClimbTower* 映射（生成器对 /tower/* 的 TypeMapping 会撞名 HandBookAddon/Act12D6/None） |
| shard | WAL `OP_TOWER_CREATE_GAME=134` … `OP_TOWER_SWEEP_GAME=145`（battleFinish 只记 {completeState,trap,seed}，重放走 `battle_finish_replay` 不再解密；recruit 记 seed，重放同候选）；`current.pendingBattle` 作为战斗凭证不落 WAL（由 battleStart 重建） |
| net | 12 个 handler 插在 BattleSweep 前；initCard 的 slots 以 serde_json::Value 过 shard 边界（net 不依赖 dtnext-rules） |

### 2. 行为验证（真实存档 + 内容包 7b477ef3… + 冻结 1740000000 = 当期 tower_season_7，85 项全绿）

| 场景 | 结果 |
| --- | --- |
| createGame | tower_n_05 建 6 层（lt_05_01..06）、state=INIT_GOD_CARD、start=now；局中重复回 400；未知塔 200 `{result:1}` |
| initGodCard / initGame / initCard | 未知神卡/未知战术/未知 instId 均 400；正常写 godCard.id、current+outer 的 tactical/strategy、outer.squad 20 人 + cards 1..20 |
| battleStart | stageId 不在 layer → 400；正常写 coord、layer[0].try=1、pendingBattle |
| battleFinish | 自造 AES 载荷（md5 前缀 + loginTime）解密；completeState 3/2 通关、1 失败（不推进但消费 pending，再次 finish 无 start → 400）；坏 hex 200 空增量；trap 解析出 `{id:trap_test,alias:trap_alias}` |
| 6 层状态机 | 1→RECRUIT（2 轮招募）、2→SUB_GOD_CARD_RECRUIT（选副神卡）、3-5→RECRUIT、6→END；recruit !giveUp 把 char_002_amiya 卡塞进 cards（20→21） |
| settleGame | best=6、reward[1..6]、canSweep（当期赛季塔）、hasTowerPass=1、passWithGodCard.card_01 追加 tower_n_05、season.slots.tower_n_05 追加 {godCardId:card_01,squad:20}、current 清空；库存 +20/+10 |
| layerReward | tower_n_06 layers[1,2] → reward [1,2]、items 2 项、库存 +5/+1；重复空 items；layers[3,4] 超过 best → 空 items |
| seasonMissonsAward | tower_season7_5 达标 → items + hasRecv=true；重复空；未知任务空 |
| sweepGame | tower_n_17 → reward[1..6]、best=6、reward.low {from:33,to:53}、high {from:16,to:24}（扣 2 件 mod_update_token_1 并封顶 60/24）；未知塔 `{result:1}`；困难模式无 canSweepHard → `{result:1}` |
| 边界 | 部分结算（1 层）best 保持 2、reward[1]；0 层结算清空 current；layerReward 无 tower 空 items；畸形 400 / 401 |

### 3. 崩溃重放

kill -9 后同 WAL 重启：`pending_records=51`、stderr 空；`tower` / `tower.season` / `inventory` / `pushFlags`
与重启前逐字段一致（库存 53/24、season.slots.tower_n_05 两条、current 已清空）——结算/层奖/扫荡的发放在重放时重演同一组 grant。

### 4. 延迟（release，3 轮完整对局采样）

| 端点 | n | p50 | p95 |
| --- | --- | --- | --- |
| `/tower/createGame` | 3 | 0.86ms | 2.65ms |
| `/tower/initGodCard` | 3 | 0.65ms | 1.59ms |
| `/tower/initGame` | 3 | 0.73ms | 1.16ms |
| `/tower/initCard`（20 人） | 3 | 3.43ms | 7.17ms |
| `/tower/battleStart` | 18 | 1.80ms | 2.58ms |
| `/tower/battleFinish` | 18 | 3.93ms | 5.26ms |
| `/tower/recruit` | 24 | 4.99ms | 5.85ms |
| `/tower/chooseSubGodCard` | 3 | 1.85ms | 2.14ms |
| `/tower/settleGame` | 3 | 3.97ms | 4.40ms |
| `/tower/layerReward` | 3 | 0.76ms | 0.79ms |
| `/tower/seasonMissonsAward` | 3 | 0.65ms | 1.10ms |
| `/tower/sweepGame` | 3 | 0.64ms | 0.76ms |

### 5. 取舍与教训

- **奖励只算不发是静默 bug**：settle/layerReward/sweep 最初只返回 `Vec<GrantedItem>`，shard 只把它编码进响应，
  库存永远不变——延迟到运行时对比 syncData 才发现（层奖标记已写、inventory 不动）。改为三者都在规则层 `item::grant` 入账后，
  增量里才会出现 inventory。验收必须同时断言「响应 items」与「syncData 库存」。
- **无状态机校验的参考实现不能照抄**：本实现给 8 个状态加严格守卫（非法顺序 400），但 settleGame 故意不设守卫——
  客户端放弃/异常退出后需要能结算清空，否则整局死锁在存档里（参考实现语义）。
- **战斗结论只能信任客户端**：completeState 来自客户端 AES 载荷，key 由存档 pushFlags.status 推导，服务端没有战斗凭证；
  已有 pendingBattle 消费 + 同层 stageId 匹配，但没有 battleId 去重（重复提交会把下一层 pass=1 的风险在参考实现里存在；
  本实现多一道「pendingBattle 必须等于当前层」的守卫，仍不防重放旧载荷）。后续若接战斗内核再补凭证。
- **赛季不换代（R9）**：season.id 只在为空时按当期设置，之后即使跨赛季也不换；当期赛季与存档 season.id 不一致时
  passWithGodCard/slots/canSweep 都不写（与参考实现一致）。真机跨赛季需要主动迁移策略，暂记为已知缺口。
- **内容包 TypeMapping 全错**：/tower/* 的生成映射撞名（HandBookAddon/Act12D6/None），契约必须手写 ClimbTower* 请求/响应类；
  否则 handler 根本进不到 rules 层。
- **CRLF + cmd 重定向**：Rust 源是 CRLF；PowerShell 直管道会丢 cargo 输出，构建脚本统一 `cmd /c "cargo … > tmp\x.txt 2>&1"`。

## 第六十九切片：商店只读 16 端点（shop 16/34）

### 1. 实现

| 层 | 内容 |
| --- | --- |
| rules | 新建 `crates/dtnext-rules/src/shop.rs`（约 530 行）：`ShopTables::from_dir` 加载 `data/shop/*.json` 12 份静态表（392,061 B，从参考仓库复制，形状可信/数值不可信）；`ShopListKind` 13 类列表投影 + `purchase_state` / `cash_purchase_result` / `check_forbidden` |
| 外部数据 | `data/shop/{Low,High,Classic,Extra,LMTGS,EPGS,Rep,Skin,Cash,GP,Furni,Social}GoodList.json` + `credit-shop-rows.json`（后者未被服务端读取，保留仓库形状） |
| shard | `ShardOptions.shop_dir`（缺省 None）；`ShardRouter::spawn` 一次性加载并在各分片间 `Arc` 共享；4 个请求变体 `ShopList` / `ShopPurchaseState` / `ShopCashPurchaseResult` / `ShopCheckForbidden` 走 `depot_merged_body` 合并空增量 |
| net | 16 个 handler 插在 `Handler::GetVoucherDetail` 前；列表端点解析 `Get*GoodListRequest`，skin 传 `charIdList`，purchaseState 传 `goodIdMap` |
| 配置 | `shop_path`（缺省 `data/shop`；目录缺失 → 列表退化空 + warn） |
| 契约 | 16 条全部 `type_source: internal`（客户端类型映射对 /shop/* 不可用）；契约 207→**223** 端点、服务码覆盖 222/348；`RESPONSE_COUNT` 185 不变（无 `*_body`，手拼响应） |

### 2. 行为验证（真实存档 + 内容包 7b477ef3… + 冻结 1760000000，78 项全绿）

| 场景 | 结果 |
| --- | --- |
| 13 个列表 | 全部 200：Low 28 / High 19 / Classic 3 / Extra 17 / LMTGS 5 / EPGS 48 / REP 20 / Skin 159 / Cash 6 / GP 6 组 / Furni 294 件+15 组 / Social 10 / VoucherSkin 0 |
| Low | groups/goodList 数组、groupsInfo=[]、shopEndTime=0、newFlag=[]、type=0 |
| High / Classic | progressGoodList 对象、newFlag=[]；静态窗口 19/19、3/3 顺移到 now-60/now+90d |
| Extra | lastClick=1737533025（存档 ES.lastClick）；17/17 条窗口顺移 |
| REP | `good_REP_1` availCount 460→600（已购 600）、`good_REP_19` 保持 12、`good_REP_101` 保持 345（已购 212 < 静态） |
| Skin | 槽位 1..159 连续、全部带 skinId、gachaGoodList=[]；注入伪 `char_fake#1` 的 fixture 被丢弃且槽位重排 1..160 |
| Social | charPurchase 3 键（char_198_blackd=6 等）、costSocialPoint=113520（存档覆盖静态）、creditGroup=creditGroup2（静态保留） |
| GP / Furni | condtionTriggerGroup/conditionChooseGroup=[]、6 组商品保留；294 件商品 + 15 组 imageList 数组 |
| purchaseState | `{LS:[已购,伪造],REP:[good_REP_1],GP:[GP_L_5]}` → 3 个 -1 + 伪造 id 1；未知桶/非法形状忽略回 `{result:{}}` |
| checkForbidden / cashResult | `{gacha:[],shop:[]}`；`{result:{info:[]}}` |
| 增量 | 16 端点 `playerDataDelta` 均为 `{"modified":{},"deleted":{}}` |
| 负例 | 16 端点畸形体 400、无 secret 401；skin 的 charIdList 非数组 400 |
| 只读性 | 16 端点前后 WAL 66→66 字节（无写入） |

### 3. 崩溃重放

kill -9 后同 WAL 重启：`pending_records=6`、stderr 空；`shop` 分区 34,587 字节与重启前逐字节一致
（读端点不写 WAL，重放只重建 seed 的 checkpoint 记录）。

### 4. 延迟（release，40 次/端点）

| 端点 | p50 | p95 | 响应字节 |
| --- | --- | --- | --- |
| /shop/getLowGoodList | 1.11ms | 2.75ms | 6,320 |
| /shop/getHighGoodList | 1.91ms | 3.16ms | 32,144 |
| /shop/getClassicGoodList | 1.02ms | 2.35ms | 5,642 |
| /shop/getExtraGoodList | 0.94ms | 1.24ms | 4,674 |
| /shop/getLMTGSGoodList | 0.70ms | 1.01ms | 1,281 |
| /shop/getEPGSGoodList | 1.08ms | 1.49ms | 7,642 |
| /shop/getRepGoodList | 1.87ms | 2.88ms | 3,221 |
| /shop/getSkinGoodList | 2.58ms | 3.60ms | 41,275 |
| /shop/getCashGoodList | 0.80ms | 1.02ms | 670 |
| /shop/getGPGoodList | 1.34ms | 1.57ms | 17,500 |
| /shop/getFurniGoodList | 3.15ms | 4.29ms | 88,644 |
| /shop/getSocialGoodList | 1.25ms | 1.97ms | 2,020 |
| /shop/getVoucherSkinGoodList | 2.13ms | 4.62ms | 62 |
| /shop/getGoodPurchaseState | 1.03ms | 3.00ms | 60 |
| /shop/getCashGoodPurchaseResult | 0.46ms | 0.79ms | 69 |
| /shop/checkForbidden | 0.39ms | 0.71ms | 69 |

Furni/Skin 的耗时大头是 `serde_json::Value` 深拷贝 + 编码（88KB/41KB 响应），与内容包无关；16 端点均无缓存，
静态表已在启动期解析完，单次只是 clone + 局部修补。

### 5. 取舍与教训

- **静态商品不在内容包里**：`shop_client_table` 只描述展示/解锁/礼包，在售商品在参考仓库的 `data/shop/*.json`；
  先确认这一点再动手，否则会去内容包里找一个不存在的表。
- **只补 `goodEndTime` 不够**：客户端「限时贩卖」剩余时间按 `goodStartTime + 14 天` 反推，
  只顺移 end 仍显示负剩余并禁买——参考实现 `_keepStaticGoodsOpen` 同时改写 start/end，实测三个列表全过期。
- **REP 剩余数会变负**：客户端 `RemainCount = availCount - 已购`，静态 availCount 是数据版本当时的快照，
  必须抬到 max(静态, 已购)，否则已购玩家看到负数、购买按钮异常。
- **参考实现的字段名不可全信**：`checkForbidden` 的真实 CS 响应是 `PlayerCheckForbiddenResult{gacha:[],shop:[]}`，
  参考实现回 `{forbidden,reason}`——按客户端契约写，不按参考实现抄。
- **service-code 大小写**：客户端路径是 `/shop/getRepGoodList`（小写 ep），参考实现写 `getREPGoodList`；契约清单以客户端为准。
- **读端点保持无副作用**：参考实现会在读列表时做跨日/跨月刷新并写存档，本实现把刷新留给写端点/后台任务，
  读请求只投影；代价是需要写端点切片补刷新语义（已记录为已知缺口）。

## 第七十切片：商店写端点 18 个（shop 34/34）

### 1. 实现

| 层 | 内容 |
| --- | --- |
| rules | 新建 `crates/dtnext-rules/src/shop_buy.rs`（约 1,050 行）：`BuyOutcome{accepted,items}`；`buy_store_good`（8 个同构商店）、`buy_cash_good`、`buy_furni_good`、`buy_furni_group`、`buy_skin_good`、`buy_gacha_skin_good`、`buy_gp_good`、`buy_gp_good_with_ticket`、`decompose_potential_item`、`use_voucher_skin`；`buy_progress_tier` 走 `progressGoodList` |
| shard | `ShardOptions.shop_free_cash: bool`；10 个 `ShardRequest` 变体（8 商店共用 `ShopBuyGood{kind}`）；worker 18 个方法；`apply_record` 18 个重放臂（cash/gp 重放固定 `free_cash=true`） |
| WAL | `OP_SHOP_BUY_LOW_GOOD=146` … `OP_SHOP_USE_VOUCHER_SKIN=163`（18 个），只记业务成功；payload 记 `goodId/count/groupId/goods/ticketId/charInstIdList/...` |
| 配置 | `shop_free_cash_purchase`（缺省 false）；`shop_path`（沿用第六十九切片） |
| 契约 | 18 条全部 `type_source: client`（客户端类可映射）；`type-overrides.json` 新增 5 条手工覆盖（buyFurniGood/buyFurniGroup/buySkinGood/buyGachaSkinGood/useVoucherSkin 的类名与 envelope）；契约 223→**241** 端点、服务码覆盖 240/348 |

### 2. 行为验证（真实存档 + 内容包 7b477ef3… + 冻结 1760000000，57 项全绿）

| 场景 | 结果 |
| --- | --- |
| 8 商店成功 | Low lggShard -240、High hggShard 降（重复干员会补 +10 hgg，故只断言方向 + delta 等于随后 sync 值）、Classic classicShard 降、Extra 4006 -600、EPGS `EPGS_COIN` 按价、Rep `REP_COIN` 按价、Social `socialPoint` -40 且 `costSocialPoint` +40 |
| 限购 | `HS_2111`（availCount=1）第一次成功、第二次 `result:1` + 空 items、不写档 |
| 进度商品 | `HS_3051`（progressGoodId=AAA50）连买两次：`progressInfo.AAA50.order` 1→2→3，不越档 |
| LMTGS | 余额 50 < price 300 → `result:1`，货币不变 |
| Cash | free-cash 下首次购买发 2 钻石（diamondNum=1 × doubleCount）、不扣款 |
| GP | `GP_gW_149_W_1` 首买成功并记 `shop.GP.weekly.info`、第二次按 availCount=1 拒绝；`buyGPGoodWithTicket` 票券价格档不匹配 → 业务拒绝 |
| Furni | 单件 `s1_01_1` buyCount=2 → 3401 精确 -500；整组 `wooden_2019` 16 件 → 3401 精确 -5,050；空 goods → `result:1` |
| Skin | `SS_char_102_texas@winter#1` 写入 `skin.characterSkins`、钻石 -18；重复购买纯空增量 |
| 盲盒/凭证皮肤 | buyGachaSkinGood 200 + `skinId:null`；useVoucherSkin 无 isRedeem → 纯空增量 |
| 潜能分解 | `charInstIdList:["150"]`（char_263_skadi）：p_skadi 3→0、hggShard 上涨且 delta 等于随后 sync 值；classic 版本 class_p 2→0、classicShard 上涨；再分解空 items 空增量 |
| 协议负例 | 畸形体 400、无 secret 401、count=0 400、负数 count 400、缺 goodId 400、未知商品 `result:1` |
| WAL 重放 | kill -9 后同 WAL 重启 `pending_records=41`（16 次成功写 + 25 次 syncData 记录）、stderr 0 字节；`shop/skin/inventory/status/troop` 五分区与崩溃前逐字节一致 |

### 3. release 延迟（node fetch，每端点 20 次）

| 端点 | p50 | p95 |
| --- | --- | --- |
| /shop/buyLowGood | 1.01ms | 2.26ms |
| /shop/buyHighGood | 0.62ms | 0.82ms |
| /shop/buyClassicGood | 0.54ms | 0.66ms |
| /shop/buyExtraGood | 0.53ms | 0.76ms |
| /shop/buyLMTGSGood | 0.49ms | 0.60ms |
| /shop/buyEPGSGood | 0.52ms | 0.77ms |
| /shop/buyRepGood | 0.50ms | 0.63ms |
| /shop/buySocialGood | 0.44ms | 0.98ms |
| /shop/buyCashGood | 0.48ms | 0.76ms |
| /shop/buyFurniGood | 0.90ms | 1.04ms |
| /shop/buyFurniGroup | 6.98ms | 7.29ms |
| /shop/buySkinGood | 0.44ms | 0.54ms |
| /shop/buyGachaSkinGood | 0.48ms | 0.81ms |
| /shop/buyGPGood | 0.47ms | 0.58ms |
| /shop/buyGPGoodWithTicket | 0.53ms | 0.67ms |
| /shop/decomposePotentialItem | 0.48ms | 0.55ms |
| /shop/decomposeClassicPotentialItem | 0.44ms | 0.73ms |
| /shop/useVoucherSkin | 0.39ms | 0.46ms |

buyFurniGroup 慢在 16 件家具的 JSON 组装与 `grant_rewards` 逐件写 building 分区；其余端点只做一次读改写信箱 + 一次 WAL append。

### 4. 取舍与教训

- **整节点写回会让深层路径读不到（本轮最大的坑）**：`PlayerState::set_value` 写一个对象时把该节点存成 Raw，之后任何
  更深路径（`get(["shop","SOCIAL","costSocialPoint"])`、`get(["shop","GP","weekly","info"])`）都静默返回 None。
  表现：① `buySocialGood` 先写整个 SOCIAL 节点，再按子路径写 costSocialPoint 直接 500 `hits a non-object`；
  ② GP 已购计数读不到，第二个 `GP_gW_149_W_1` 绕过 availCount=1 限购；③ 进度商品写单档后下一档 order 读成默认 1，
  永远卡在第一档。修法统一为「只写叶子 / 需要整体时读整节点改完再整节点写回，且之后读同一层级」：
  `record_purchase` 只写 `shop.<store>.info`、`record_gp_purchase` 只写 `shop.GP.<sub>.info`、`apply_social_extras` 写三个叶子、
  `buy_progress_tier` 整对象读改写 `progressInfo`。
- **CASH 商品不是「扣钻石」**：真实 CS 里 buyCashGood 是充值发货（首买 x2），buyGPGood 是现金礼包；私服没有支付回调，
  所以统一挂在 `shop_free_cash_purchase` 开关后（缺省关，打开后「免费发货、不扣任何货币」）。把「free」理解成「扣钻石」会写错。
- **重复干员会污染货币断言**：买 CHAR 商品时重复干员走潜能信物转换，会额外加 hggShard/classicShard（实测 +10 hgg），
  所以 HS/Classic 只能断言方向 + delta 与随后 sync 值一致，不能断言 `新值 = 旧值 - price`。
- **service-code 大小写**：客户端是 `/shop/buyRepGood`（小写 ep），写成 `buyREPGood` 会 404（非 JSON）——调试时先看是否路由命中。
- **协议验收要按端点形状**：decompose 的响应没有 `result` 字段（layout 只有 items+delta），空分解是「200 + 空 items + 空增量」，
  不能拿 `result:1` 当空操作判据。


## 第七十一切片：危机合约 V1/V2 18 端点（crisis 11/11、crisisV2 7/7）

### 1. 静态表与规则层
- `dtnext-rules/src/crisis.rs`（约 1,200 行）：`CrisisTables` 启动期从 `data/crisis/<season>.json`、`data/crisisV2/<season>.json` 各取一份；
  V1 11 端点 + V2 7 端点；只读端点（getGoodList/getAllItems/getSnapshot）不写 WAL。
- V1：`battleStart` 按 `stageRune[stageId][rune].points` 累加风险点把凭证写 `crisis.pendingBattle`；`battleFinish` 只落 `permanent.point`/`challenge.topPoint`
  历史最高（凭证缺失按存档既有分回包）；领奖类只写时间戳，`buyGoods` 只记 `shop.info` 购买计数；`unlockMapRank`/`unlockRune` 写 confirmed/符文 3。
- V2：`battleFinish` 按 `runeSlots` 纯规则计分（bag 互斥组最高分 + rewardScore；逐槽 `runeDataMap[rune].score`），写 scoreSingle 逐维 max、
  runePack/challenge/reward 置 READY(1)；`confirmMissions` 1→2 发奖，`CRS_SHOP_COIN_V2` 直接写 `crisisV2.shop.coin`（参考实现会丢币）。

### 2. 运行时验证（真实存档种子 + 真实内容包 + 冻结 1760000000）
| 组 | 结果 |
| --- | --- |
| V1 全链路 | getInfo 的 ts/season/delta、sync 的 lst/nst/training.nst/current、5 符文 → totalRisks 8 → before 0 / after 8、无凭证回 8、
| | buyGoods `rs_1_shop_9` 30→32、challengeRewardTask/Point("20")/All、unlockMapRank confirmed=1、unlockRune `char_atk_1`=3 全通过 |
| V2 全链路 | getInfo ts/season、4 槽 node_2..5 → scoreCurrent[0]=110、runeIds 4 个、isNewRecord、runePack.pack_1=1、challenge/reward 空 |
| | 全槽 54 节点 → 单维最高 290（dim1/dim2）、runePack 9 个指标集 READY、reward_1/2/3 READY；confirmMissions 发 150 币 + 皮肤、状态全 2 |
| | 重复领取空 rewards；轮换图 crisis_v2_01-02 写 temporary、confirm RUNEPACK 跳过；getSnapshot 空；buyGood 记 info |
| 协议负例 | 畸形体 400、count=0 400、缺 goodId 400、无 secret 401 |
| WAL 重放 | kill -9 后同 WAL 重启 `pending_records=33`、stderr 0 字节；crisis/crisisV2 两分区与崩溃前 sha256 相同（25,812 B） |

### 3. release 延迟（node fetch，每端点 40 次）
| 端点 | p50 | p95 | 端点 | p50 | p95 |
| --- | --- | --- | --- | --- | --- |
| /crisis/getInfo | 1.79ms | 4.11ms | /crisisV2/getInfo | 5.59ms | 9.02ms |
| /crisis/getGoodList | 0.65ms | 0.94ms | /crisisV2/battleStart | 0.58ms | 0.92ms |
| /crisis/getAllItems | 1.34ms | 2.28ms | /crisisV2/battleFinish | 0.29ms | 0.54ms |
| /crisis/battleStart | 1.64ms | 3.27ms | /crisisV2/getSnapshot | 0.38ms | 1.67ms |
| /crisis/battleFinish | 1.46ms | 2.84ms | /crisisV2/getGoodList | 0.50ms | 0.86ms |
| /crisis/challengeRewardTask | 1.91ms | 2.88ms | /crisisV2/buyGood | 0.69ms | 0.98ms |
| /crisis/challengeRewardPoint | 2.23ms | 3.05ms | /crisisV2/confirmMissions | 0.71ms | 1.00ms |
| /crisis/challengeRewardAll | 1.29ms | 2.50ms |  |  |  |
| /crisis/buyGoods | 2.50ms | 3.76ms |  |  |  |
| /crisis/unlockMapRank | 1.60ms | 2.41ms |  |  |  |
| /crisis/unlockRune | 1.56ms | 1.83ms |  |  |  |

`crisisV2/getInfo` 慢在把 800KB+ 静态 info 序列化后整段塞进响应（每请求一次）；其余端点 p95 < 4ms。

### 4. 取舍与教训
- **契约 layout `kind:"json"` 的值必须是完整 JSON 片段**：`dtnext_contract::encode::Part::Json(raw)` 原样写字节，
  `CRISIS_BATTLE_ID.as_bytes()` / `b"abcde"` 会生成 `"battleId":abcde` 这类非法 JSON（客户端直接解析失败）。
  字符串字段要 `serde_json::to_vec(&str)`；这轮 V1/V2 两个 battleStart 都踩到，探针第一处断言即崩。
- **`ensure_v1_season` 返回的是 season 而不是 permanent**：V1 的 rune/challenge/task 挂在 `season.permanent` 下，
  误用 `ensure_obj_child(season_value,"rune"/"challenge")` 会写到 `season.rune`/`season.challenge`（sync 里能看到两份，
  客户端读 permanent 的那份永远不变）。修法：先 `ensure_obj_child(season,"permanent")` 再取子键；本轮修了 4 处调用。
- **门槛与数据要对拍**：cc1 的 keypoint 是「任一维 ≥ 300/400/540」，但该图 54 个槽位全选时单维最高 290（dim1/dim2），
  所以挑战节点本来就不可达；探针若按「全槽必达成」写断言会误判为服务端 bug（实际是数据约束，参考实现同样不可达）。
- **奖励币不走 grant_rewards**：`CRS_SHOP_COIN_V2` 是 V2 商店币（`crisisV2.shop.coin`），不是 inventory 道具；
  参考实现对该类型 no-op，会把 keypoint 的 300/500 币静默吞掉，DN 显式入账并在 rewards 里合成条目。
- **领奖幂等靠状态迁移**：battleFinish 只把节点置 READY(1)，confirmMissions 才 1→2；重复领取必须回空 rewards 且 delta 为空，
  用「全槽作战两次 + 重复 confirm」验证（第二次 changed=false、无 WAL 写入）。

## 第七十二切片：高级寻访 5 端点（gacha 12/12）

### 1. 静态表与规则层
- `dtnext-rules/src/gacha.rs`（1,317 行）：`GachaTables::load` 读内容包 `gacha_table`（GachaPoolClient 457 / NewbeeGachaPoolClient 3 /
  FreeGacha 27）与外置 `data/gacha/gacha_detail_table.json`（453 池，5,061,903 B），按 character_table 过滤不存在的 charId；
  缺详情池回退首个完整详情并清空 up/limited/weight 列表。五个端点：advancedGacha / tenAdvancedGacha / getPoolDetail（只读，不写 WAL）/
  choosePoolUp / getFreeChar；WAL OP 182-185 记录 charIds，重放跳过 RNG。
- 消耗按 GachaType 区分券种（Diamond 600/6000、BOOT 380/3800、TKT_GACHA(_10)、CLASSIC_TKT_GACHA(_10)、LIMITED_FREE_GACHA、
  UseItem/CombineTenTicket 的 itemId/itemList），先全量校验余额再扣费；六星概率 = 详情 2%（BOOT 0.35）+ `nonHit` 补偿；
  一次性五星保底 maxCnt；自选 UP 覆盖静态 perCharList；新手池第 21 抽强制六星；SINGLE 150/300 抽强塞；LIMITED 免费次数按自然日刷新、
  300 抽 getFreeChar 发 LMTGS_COIN。

### 2. 运行时验证（真实存档种子 + 真实内容包 + 冻结 1762000000）
| 组 | 结果 |
| --- | --- |
| 正常抽取 | 单抽/十连各券种 200；diamondShard 100000→99400→…→96620 逐笔对上；classicTenGachaTicket 1→0 后二次 400；TKT_GACHA 20→10、TKT_GACHA_10 5→4 |
| 新手池 | BOOT 第 21 抽强制六星（charId ∈ BOOT rank5 6 人）、cnt=21/openFlag=0/价 380，再抽 400 |
| SINGLE | 第 150 抽强塞 up6 首位；抽到 UP 后 singleEnsureCnt 归 0、singleEnsureUse=false |
| LIMITED | 免费单抽 leastFree→0 / freeDay=20393 / poolCnt=1 且不扣玉；玉抽 poolCnt=2；getFreeChar（poolCnt=300）result 0 + LMTGS_COIN_7601 + recruitedFreeChar=true，重复与普通池 result 1 |
| 自选/详情 | choosePoolUp 写 upChar {"5":["char_2027_wang"]}；getPoolDetail 同稀有度 charIdList 被覆盖、count=1、percent=0.35；nonHit=100 必六星抽到自选 |
| 回退/负例 | 缺详情池 DOUBLE_77_0_3 回退 200；未知池/坏 JSON/空 itemList 400；五端点无 secret 401；choose 未知干员/未知池 result 1 且不写 upChar |
| WAL 重放 | kill -9 后 `pending_records=16`；连续两轮同 WAL 重启，gacha 分区逐字节一致（sha `0854832a…`，15,761 B，chars 321 / pools 164 / limit 23） |

### 3. release 延迟（node fetch，每端点 40 次）
| 端点 | p50 | p95 |
| --- | --- | --- |
| /gacha/advancedGacha | 0.82ms | 3.80ms |
| /gacha/tenAdvancedGacha | 1.22ms | 2.06ms |
| /gacha/getPoolDetail | 0.54ms | 0.78ms |
| /gacha/choosePoolUp | 0.59ms | 0.90ms |
| /gacha/getFreeChar | 0.58ms | 2.41ms |

`advancedGacha` 的 max 37.36ms 是首次抽取（索引/账本惰性初始化）单次毛刺，其余样本 p95 < 4ms。

### 4. 取舍与教训
- **整对象 `set_value` 落成 Raw 叶子后不能写子路径**：`write_pity` 首次抽卡时用 `set_value(["gacha","normal",pool], json!({...}))`
  建保底账本，后续 `set_i64([...,"cnt"])` 报 `state path ["BOOT_0_1_1", "cnt"] hits a non-object`（500）。改成逐字段 `set_i64`/
  `set_value`，让 `set_at` 自动补建中间对象；离线复现脚本 `tmp_gacha_repro.rs` 验证后删除。
- **响应增量在 `playerDataDelta.modified` 下**：探针一开始在 delta 顶层找字段，误判「没有写入」。
- **`chooseChar` 的字典键是 rarityRank**：六星写 `"5"`；写成 `"6"` 时客户端与服务端都取不到自选 UP，抽卡会静默走静态 UP 列表。
- **失败请求不回滚已推进的账本**：新手池配额在扣费前 +1，若随后扣费失败，下一次请求会报「抽取次数已用完」；与参考实现同口径。
- **静态表版本要对拍**：详情表来自与内容包同期的参考仓库；缺 11 个池详情但全部走通用回退，不阻塞抽卡。

## 第七十三切片：重构符文 3 端点（recalRune 3/3）

### 1. 静态表与规则层
- 数据源：内容包 `crisis_v2_table`.`clz_Torappu_CrisisV2SharedData`.`RecalRuneData`（无外置 JSON）。
  `ConstData` 给 junior/senior 奖章门槛（实测各 3），`Seasons` 给 2 季 × 4 关（`level_recalrune_01-01..04` / `02-01..04`），
  每关 `JuniorMedalScore=8` / `SeniorMedalScore=15` 与 `Runes[{RuneId,Score}]`（FlatBuffers 省略默认 0 的项，例如 `base`）。
  奖励是 ItemBundle：junior `furni_recalrunes_blade_01`（FURN，enum 15）、senior `bg_recalrune_1`（HOME_BACKGROUND，enum 52）。
- `dtnext-rules/src/recal_rune.rs`：`RecalRuneTables::load(&Package)` 一次加载；`battle_start` 校验赛季/关卡后写
  `recalRune.pendingBattle={seasonId,stageId,runes,ts}`；`battle_finish` 读上下文 → 逐符文 `Score` 求和 → 可选解密
  tower 战斗包（`completeState==3`、`battleData.stats.leftHp`；失败/缺 data 按通关）→ `apply_finish`：删 pending、
  `stage[stageId]={state,record,runes}`（通关不可逆、record 单调不减、同分不算新纪录）。
- `gain_season_reward(rewardType 0/1)`：奖章数 = record ≥ 该档关卡奖章分的关数，`< ConstData 门槛` → 400
  `重构符文赛季奖励未达成：已获 N / 需 M 枚奖章`；已领 → 空 items 且不写 WAL；领取写 `reward.{junior|senior}=1` 后 `grant_rewards`。
- `grant.rs` 新增 `HOME_BACKGROUND` 臂：整条 `{unlock: now}` 写 `background.bgs[id]`（对齐参考 `background:get`）。
- WAL：`OP_RECAL_RUNE_BATTLE_START=186`、`OP_RECAL_RUNE_BATTLE_FINISH=187`、`OP_RECAL_RUNE_SEASON_REWARD=188`；
  finish 只记结论（state/score/runes/hp），重放不解密；gain 记 `{seasonId,senior,items}`，重放直接补发。

### 2. 运行时验证（真实存档种子，冻结 1760000000，端口 8767）
| 组 | 结果 |
| --- | --- |
| 战斗上下文 | battleStart 未知赛季/关卡 400；合法请求回 `result:0` + 非空 battleId，delta 带 recalRune；无上下文再 finish 400 |
| 计分 | 01-01 四符文 14 分、01-02 六符文 15 分、01-03 六符文 16 分、01-04 五符文 15 分；重复同分 `newRecord:false`、record 不降 |
| 落盘形状 | `recalRune.seasons.recalRune_season_1.stage[stageId]={state:1,record,runes}`；未通关路径仍建条目 |
| junior 奖励 | 3 关达标（门槛 8）→ items `[{furni_recalrunes_blade_01,1,FURN}]`，delta 含 recalRune + building，`furniture[id].count=1`；重复领取空 items 且 delta 空 |
| senior 奖励 | 仅 2 关达标时 400（message 含「已获 2 / 需 3」）；补 01-04 后 3 关达标 → `bg_recalrune_1`，`background.bgs.bg_recalrune_1.unlock=1760000000`；重复空 |
| 负例 | gain 未知赛季 / rewardType=2 / 坏 JSON 400、无 secret 401；battleFinish `{data:"zz"}` 解密失败按通关（score 0、record 保持 15） |
| WAL 重放 | kill -9 后同 WAL 重启 `pending_records=23`、stderr 空；recalRune / background / 目标家具三处 sha 一致（`167749dd…`，1,766 B）；重放后 junior/senior 再领空、无上下文 finish 仍 400（8 项幂等断言） |

### 3. release 延迟（node fetch，每端点 40 次）
| 端点 | p50 | p95 |
| --- | --- | --- |
| /recalRune/battleStart | 1.07ms | 4.19ms |
| /recalRune/battleFinish（含一次 battleStart） | 0.82ms | 1.09ms |
| /recalRune/gainSeasonReward（已领路径） | 0.61ms | 0.78ms |

`battleStart` 的 max 26.39ms 是首个请求的惰性初始化毛刺；`battleFinish` 采样里 battleStart 已预热，故 p95 仅 1.09ms。

### 4. 教训
- **契约 `kind:"json"` 的值必须是完整 JSON 片段**：字符串型字段要 `serde_json::to_vec` 自带引号，否则响应是非法 JSON
  （本切片的 `battleId` 直接复用 `CRISIS_BATTLE_ID` 的 `as_bytes()` 时踩到，与第七十一切片同一坑）。
- **`GrantedItem` 没有实现 `Serialize`**：WAL payload 里不能直接 `json!({"items": &outcome.items})`，要用 `item.to_json()` 逐条转。
- **WAL 文件大小不是写入证据**：本切片首轮探针跑完后 `wal-0.log` 一度显示 0 字节（Windows 目录元数据未刷新），
  以重启日志里的 `pending_records=N` 为准；重放比对用分区 sha，而不是 WAL 文件大小。
- **重放函数不要依赖静态表**：battleStart 的 live 路径要校验赛季/关卡，但重放不应因内容包缺失而丢记录，
  故拆出 `battle_start_replay` / `battle_finish_replay` / `gain_season_reward_replay`（表-free，按 payload 结论落档）。
- **参考实现的 pending 用玩家存档承载**：`recalRune.pendingBattle` 是 DN 扩展键（客户端不消费），
  这样崩溃重放可以完全复演上下文；`battle_finish` 必须先删 pending 再落 record，重复 finish 才会 400。

## 第七十四切片：模板商店 2 端点（templateShop 2/2）

### 1. 静态表与规则层
- 数据源：外置 `data/shop/templateShop.json`（34 家活动商店、526,313 B、从参考仓库复制——形状可信/数值不可信），
  沿用配置项 `shop_path`（缺省 `data/shop`）。
- 形状：顶层 `{shopId: shop}`；`shopGroup`/`shopGood` 是字典（数组形态按 key 字段或下标归一）；
  `progressGoods = {progressGoodId: [{order, price, item}]}`（PROGRESS 商品的 item 为 null、price 为 0，价格物品全在档位里）。
  实测 `shop_act22sre`：3 group / 23 goods / 1 个 PROGRESS（`char_puzzle_progress` 5 档 200/240/280/320/360），
  购全店总额 `maxPrice=2141`（NORMAL 741 + PROGRESS 1400）、`startTime=1703232000`。
- `dtnext-rules/src/template_shop.rs`（622 行）：`TemplateShopTables::from_dir/from_value/shop_count`；
  `get_good_list`（归一商店 + allPriceDict + 补币）、`buy_good`（限购/档位/余额校验 → 扣币 → 记购买 → grant_rewards）、
  `get_good_list_replay` / `buy_good_replay`（表-free，只按 payload 落档）。
- 活动币镜像：`shop_act1arkhub`→`activity.ARK_HUB.act1arkhub.coin`、`shop_act53side`→`activity.TYPE_ACT53SIDE.act53side.actCoin`，
  只在活动分区存在时读写，有效币取 max；真实存档两家都没有该分区，故只按 tshop.coin 记账（补币不会凭空造活动分区）。
- WAL：`OP_TEMPLATE_SHOP_GET=189`（只记补币）、`OP_TEMPLATE_SHOP_BUY=190`（`shopId/goodId/count/price/progress/items`）。
- 契约：269 端点 / 348 服务码 / **268 covered** / 348 类型映射；生成 `TemplateGetGoodListRequest`、
  `TemplateBuyGoodRequest`、`template_shop_get_good_list_body(data,nextSyncTime,delta)`、`template_shop_buy_good_body(itemList,delta)`。

### 2. 运行时验证（真实存档种子 + 真实内容包 + 冻结 1760000000，端口 8769）
种子处理：真实存档的 `tshop.shop_act22sre` 已有历史购买（act22sre_2 已购 2/3、act22sre_4 已售罄），
故验收种子删除该店分区与 `status.gachaTicket`/`inventory.p_char_4017_puzzle` 余额，让限购与档位从零开始。

| 组 | 结果 |
| --- | --- |
| 列表 | 首调 data.shopId/allPriceDict[{startTime:1703232000,maxPrice:2141}]/nextSyncTime=-1，delta 抬币 0→2141；二调空增量 |
| NORMAL | act22sre_2×2 → itemList `[{7003,2,TKT_GACHA}]`、coin 2141→1841、info count 2、gachaTicket +2；再×2 超限购 result:1 空增量 |
| PROGRESS 跨档 | ×1 → 200（order 2/count 0）；×2 → 240+280=520（order 4）；×3 档位不足整单拒绝；×1 → 320（order 5/count 0）；×1 → 360（count 1）；×1 耗尽 result:1 空增量 |
| 余额 | 5 档买完 coin 441 = 2141−1400；puzzle 库存 +5 |
| 拒绝面 | 未知商品/未知店/count 0/-5/超 availCount 均 200 + `result:1` + 空 itemList；未知店列表 data=`{"allPriceDict":[]}` |
| 枢纽店 | shop_act1arkhub 补币 1780（`maxPrice`）、不创建 `activity.ARK_HUB` |
| 协议负例 | 坏 JSON 400、缺 goodId 400、两请求无 secret 401 |
| WAL 重放 | kill -9 后同 WAL 重启 `pending_records=19`、stderr 0 字节；tshop/inventory/status/activity/furniture/background 六分区 sha 一致（`58fb40789e40ae35`，183,979 B），重放后幂等 4 项全绿（档位耗尽/超限购仍拒绝、坏 JSON 400、401） |

### 3. release 延迟（node fetch，每端点 40 次）
| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /templateShop/getGoodList（补币后稳态） | 2.12ms | 2.98ms | 3.56ms |
| /templateShop/buyGood（成功购买 ×40） | 2.02ms | 3.02ms | 5.26ms |

两个端点都在同一规则函数里做全表线性查找（每店 20+ 商品），2ms 级可接受；后续若热起来可给 `shopGood` 建 id→group 索引。

### 4. 教训
- **验收种子要先剔除真实存档的历史进度**：真实账号早在 `shop_act22sre` 买过东西（限购/售罄），直接用原档会让「首次购买」
  断言失败；本切片第一轮探针 13 项失败全部源于此，剔除后 63 项全绿。
- **PROGRESS 档位的 off-by-one**：5 档商店第 1..5 次购买都是合法档位（第 5 次买最后一档），第 6 次才因 tiers[5] 缺失拒绝；
  `progressInfo.order` 在档位买完前都等于「下次档位」，买完后不再增长、`count` 才累计。
- **`TKT_GACHA` 的入账字段是 `status.gachaTicket`**（`item.rs::status_field`），不是 `tkt`；断言写错会误判为「没发放」。
- **`PlayerState` 的 get/get_i64/contains 都是 `&mut self`**：规则层里所有「先读后写」的 helper 必须拿 `&mut PlayerState`，
  否则 borrow checker 直接报 E0596（本切片 `tshop_root`/`effective_coin` 均如此）。
- **delta 里被改的分区是整块替换**：`modified.tshop` 会带出整家商店（甚至整个 tshop 字典），断言只能取具体叶子，
  不要比较整块 JSON，否则日志巨大且易受历史状态影响。

## 第七十五切片：支付订单 6 端点（pay 6/6）

### 1. 验证环境
- 真实存档拷贝为种子 `tmp/pay-seed.json`（1,319,790 B；删除 `shop.CASH.info` 让首充从零开始），
  冻结时钟 1760000000，单分片，端口 8771（admin 8772）。
- 配置 `tmp/pay-config.toml`：`shop_path = data/shop`（商品表 + 发货商品表）、
  `pay_orders_path = tmp/pay-orders.json`、snapshot 0、社交/邮件指向 tmp。
- 探针 `tmp/pay-probe.mjs`（63 项）、`tmp/pay-replay-check.mjs`（12 项）、`tmp/pay-latency.mjs`（3 端点 ×40）。

### 2. 运行时验证（63 项断言全绿）
| 组 | 结果 |
| --- | --- |
| 下单校验 | 未知商品位 999 → result 1 + orderId/extension 空串 + alertMinor 0；store 49 配 goodId CS_2（与 product_id 不符）→ result 1 |
| 下单成功 | CS_1 → result 0；orderId 32 位（前 14 位 = 冻结时间的 UTC 时间串）；extension 解析出 amount 600 / productName 6元开采源石 / appStoreProductId CS_1 / outOrderId 与订单一致 / ts 1760000000 / platform 1 / appCode 16 hex / sign 32 hex / uid 13 位数字；delta 空 |
| 未确认列表 | 初始空；下单两张后 2 条且含两单号；确认一张后剩 1 条 |
| 确认（现金包） | CS_1 → result 0、goodId CS_1、items `[{4002,2,DIAMOND}]`、checkInItems 空、delta `status.androidDiamond=6`；重复确认 result 1（goodId 保留、items 空） |
| 首充与二次购买 | 第二单 CS_2 首充 +13 钻 → androidDiamond 19；`shop.CASH.info` 有 CS_1/CS_2 各 count 1 |
| 确认（组合包） | GP_Once_1 → result 0、222 条 CHAR 发放项；GP_gW_10_W_1 与 GP_mCard_1 → result 1（商品/发放配置缺失）且订单保留在未确认列表 |
| 协议负例 | 未知订单 result 1 + goodId 空；坏 JSON/缺 storeId/缺 goodId/缺 orderId → 400；无 secret → 401；Appstore 三端点 → 200 result 0 |
| 订单文件 | 5 条（3 delivered / 2 created），uid 均为数字 1，deliveredAt 均为冻结时间 |

### 3. WAL 重放
kill -9（Stop-Process -Force）后同 WAL 重启：`pending_records=8`、stderr 0 字节。
重放把 `OP_PAY_CONFIRM=191` 的三条确认重新执行（现金包按状态重算首充、GP 礼包重发），
`status + shop.CASH + troop.chars` 的 sha 与崩溃前一致（`0e85fc3f…`，230,411 B），
订单文件仍 5 条（3 delivered / 2 created），12 项幂等检查全绿（重复确认 result 1、未确认列表不变、余额不变）。

### 4. release 延迟（node fetch，每端点 40 次，冻结时钟，单分片）
| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /pay/createOrder（成功，含商品表线性查找与订单文件读写） | 1.61ms | 3.97ms | 28.36ms（首次冷启动） |
| /pay/confirmOrder（成功，含发货 + WAL + 订单文件写入） | 1.61ms | 3.37ms | 4.90ms |
| /pay/getUnconfirmedOrderIdList（订单文件扫描） | 0.90ms | 2.11ms | 3.51ms |

40 次 create 的订单号全部唯一；每次请求都整文件读-改-写订单 JSON（40 条时 ~15KB），2ms 级可接受。

### 5. 教训
- **订单号跨进程必须唯一**：冻结时钟下「14 位时间 + 进程内计数器」在重启后会与历史订单撞号；首轮延迟采样
  （重启后 40 次 create）就撞上历史 GP_mCard_1 订单，confirm 按 orderId 命中的是旧单 → result 1。
  修法：`create_order` 在生成候选号后按已有订单去重（循环递增计数器），无需引入墙钟随机源。
- **礼包可能是全已拥有干员**：GP_Once_1 的 222 个 CHAR 在真实存档里全部已拥有，发货没有任何状态变化；
  必须靠订单状态、`shop.GP.oneTime.info` 与重放分区 sha 验证，不能只断言角色入账。
- **WAL 与订单文件的顺序决定崩溃语义**：本切片是「规则改状态 → log_record → 写订单文件」；重放不查订单状态、
  不查商品表，无条件重放一次发货并标记 delivered，才能覆盖「订单已落盘但玩家状态未快照」的窗口。
- **商品表 ≠ 可发货表**：`AllProductList.json` 有 386 个商品位，实际能否发货由 `CashGoodList.json` /
  `GPGoodList.json` 决定（本仓 GP 表是夹具，仅 30/386 可解析）；其余商品能下单、confirm 按缺失拒绝且订单保留。
- **Appstore 三端点不用接支付渠道**：参考实现就是固定体 `{result:0,playerDataDelta}`，照抄即可。

## 第七十六切片：SDK 会话端点 13 个（user 23/23、captcha 1/1）

### 1. 验证环境
- 真实存档拷贝为种子 `tmp/sdk-seed.json`（1,319,667 B），冻结时钟 1760000000，单分片，端口 8773（admin 8774）。
- 配置 `tmp/sdk-config.toml`：`auth_mode = "single"`、`server_uid = "1"`、`dev_secret = "1"`、snapshot 0、
  社交/邮件/订单文件指向 tmp、内容包 hash `7b477ef3…`。
- 探针 `tmp/sdk-probe.mjs`（48 项）、`tmp/sdk-latency.mjs`（13 端点 ×40）、`tmp/sdk-capture.mjs`（syncData 指纹）。

### 2. 运行时验证（48 项断言全绿）
| 组 | 结果 |
| --- | --- |
| /user/login | 非空 token → result 0 + uid 1 + secret 1 + serviceLicenseVersion 0 + majorVersion 446；`{}` 与畸形 JSON → result 3 |
| /user/auth | 返回 uid/isMinor/isAuthenticate/isGuest/needAuthenticate/isLatestUserAgreement 六字段；空 token 仍回固定账号 |
| 固定成功体 | `/user/authenticateUserIdentity`、`/user/checkIdCard`、`/user/updateAgreement` → `{result:0,message:"OK",isMinor:false}`；`/captcha/v1/register` → `{status:0,msg:"OK"}`；`/user/sendSmsCode` → `{result:0,msg:"OK"}` |
| 短信登录 | 账号非空 → result 0 + uid/token/flags；`{}` → result 1 |
| 注册 | `password:"123"` 与 `"abcdefgh"` → result 5 + 中文 errMsg；`"abc12345"` → result 0 + uid/token + `isAuthenticate:false`/`needAuthenticate:true` |
| 改密 | `abc12345` → result 0 + token 1；`short` → result 1 + `PASSWORD_FORMAT_INVALID` |
| 换绑 | `changePhoneCheck` → result 0；`newPhone:"13900000000"` → result 0 + token；`"abc12"` → result 8 + `PHONE_FORMAT_INVALID` |
| 游客登录 | result 3 |
| 回归/负例 | `/account/login` 仍 result 0 uid/secret；`/account/syncData` 200 且 user.status 在；SDK 端点不带 secret 也 200；`GET /user/login` → 404 HTML；未知路径 → 404；探针期间 log 目录未新增 WAL/快照文件 |

### 3. WAL 重放
SDK 端点不写 WAL，因此重放测试只验证「重启后既有状态与端点行为不变」：探针的 syncData 回归调用留下 2 条 WAL，
kill -9（Stop-Process -Force）后同 WAL 重启 → `pending_records=2`、stderr 0 字节，syncData 响应 sha
`d6212fff752605d95a5370889725ddac882b1435d458ad7e90ac01ced8fdafb9`（1,319,882 B）前后一致，48 项复验全绿。

### 4. release 延迟（node fetch，每端点 40 次，冻结时钟）
| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /captcha/v1/register | 0.53ms | 2.06ms | 32.56ms（首次冷启动） |
| /user/auth | 0.44ms | 0.68ms | 0.96ms |
| /user/authenticateUserIdentity | 0.38ms | 0.54ms | 0.82ms |
| /user/changePassword | 0.41ms | 0.57ms | 0.80ms |
| /user/changePhone | 0.39ms | 1.02ms | 1.65ms |
| /user/changePhoneCheck | 0.36ms | 0.59ms | 0.65ms |
| /user/checkIdCard | 0.39ms | 0.89ms | 1.54ms |
| /user/login | 0.30ms | 0.43ms | 0.46ms |
| /user/loginBySmsCode | 0.30ms | 0.60ms | 1.31ms |
| /user/register | 0.23ms | 0.31ms | 0.33ms |
| /user/sendSmsCode | 0.28ms | 0.87ms | 1.22ms |
| /user/updateAgreement | 0.25ms | 0.37ms | 0.42ms |
| /user/v1/guestLogin | 0.28ms | 1.27ms | 3.24ms |

这些端点没有分片往返，全部是 reactor 内拼 JSON，p50 都在亚毫秒级；唯一明显毛刺是第一个请求的 32.56ms
（进程冷启动 / 首次连接建链），与端点本身无关。

### 5. 教训
- **请求体形状不可信**：SDK 会带 uid/token/networkVersion/设备字段等任意组合，契约统一用 `lenient` 只取需要的字段，
  畸形 JSON 也按缺省值继续——登录链早期不能让一个坏 body 变成 400 卡死后续请求。
- **byte string 不能放非 ASCII**：注册失败的 errMsg 含中文，`br#"…"#` 会报 `non-ASCII character in raw byte string`，
  要改用 `r#"…"#.as_bytes().to_vec()`。
- **result 码与传输层错误分离**：SDK 端点一律 HTTP 200 + result 码（3/5/1/8/0），401 只属于需要 secret 的端点；
  这些路径在契约里必须 `auth: false`，否则客户端登录前调用会直接 401。
- **没有账号体系就不要假装有**：注册/改密/换绑只做格式校验 + 固定形状返回，不落库、不轮换 secret；
  文档里明确写出「宽松空操作」，避免后续读者以为账号闭环已实现。
- **探针里的 WAL 快照要避开会写 WAL 的回归调用**：syncData 本身会记一条 WAL，于是快照必须在回归调用之后取，
  否则会把既有行为误判成 SDK 端点产生写入。

## 第七十七切片：训练场 2 端点（trainingGround 2/2，首个战斗内核族端点）

### 1. 验证环境
- 真实存档种子 `tmp/tg-seed.json`（1,319,429 B）：把 `trainingGround.stages` 清空（真实存档七关全通，不清空看不到首通），
  其余照抄；冻结时钟 1760000000，单分片，端口 8777（admin 8778）。
- 配置 `tmp/tg-config.toml`：single uid/secret=1、snapshot 0、`log_dir=tmp/tg-log`、shop_path data/shop、
  pay_orders_path tmp/tg-orders.json、内容包 hash `7b477ef3…`。
- 启动日志确认 `trainingGround static tables loaded stages=7 reward="4003"`。
- 探针 `tmp/tg-probe.mjs`（33 项）、`tmp/tg-replay-check.mjs`（8 项）、`tmp/tg-latency.mjs`（2 端点 ×40）。

### 2. 运行时验证（33 项断言全绿）
| 组 | 结果 |
| --- | --- |
| 基线 | 种子 `trainingGround.stages={}`、`status.diamondShard=1570` |
| battleStart 负例 | `{}` → result 1 + battleId 空串；未知关卡 `ch_999` → result 1 + 空串；畸形 JSON → 400；无 secret → 401 |
| battleStart 成功 | `ch_1` → result 0、battleId 为 UUID v4 形状、`apFailReturn/isApProtect=0`、两个 bool false；delta 带 `trainingGround.pendingBattle{stageId,battleId,ts=1760000000}` |
| battleFinish 无上下文 | 缺 isCheat / 坏 base64 `"!!!"` / 错 battleId → 全部 200 + `firstRewards:[]`，且凭证保留 |
| battleFinish 首通 | 正确 isCheat（battleData.isCheat 形状）→ `firstRewards=[{id:"4003",count:200,type:"DIAMOND_SHD"}]`、delta `status.diamondShard=1770`、`stages.ch_1={stageId,state:3,rts:1760000000}`、凭证被消费 |
| 幂等 | 同 isCheat 再结算 → `firstRewards:[]` + 空 delta，diamondShard 不变 |
| 连续开战 | ch_2 的 battleId 与 ch_1 不同；ch_2/ch_3 首通各 +200（2170）；ch_3 同时带扁平 isCheat 与 battleData 也能结算 |
| 战报字段 | ch_4 带 `data:"unused-report"` 照样结算（context-only 不解密战报） |
| 路由/负例 | `GET /trainingGround/battleStart` → 404；未知路径 → 404 |

### 3. WAL 重放
32 次请求后 kill -9（Stop-Process -Force）→ 同 WAL 重启：`pending_records=16`、stderr 0 字节。
重放后训练场 + 合成玉快照 sha 与崩溃前一致（4 关 state=3、diamondShard=2170、pendingBattle 不存在），
8 项幂等检查全绿（含重放后重结算不回退、还能继续开战 ch_5）。

### 4. release 延迟（node fetch，每端点 40 次，冻结时钟）
| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /trainingGround/battleStart（校验关卡 + 写凭证 + 拼骨架） | 0.92ms | 2.00ms | 2.63ms |
| /trainingGround/battleFinish（解密 isCheat + 比对凭证 + 首通写状态/发奖） | 0.77ms | 0.96ms | 1.14ms |

### 5. 教训
- **关卡表不在 StageTable**：训练场关卡藏在 `story_review_meta_table.TrainingCampData.StageData`（dict 的 Key/Value 项），
  按 `stage_table` 找会得到空表，端点会退化成「所有关卡被拒」。
- **归属只能来自 battleStart 的凭证**：训练场结算请求与战报都没有 stageId，isCheat 只能解出 battleId；
  测试伪造 isCheat 只能覆盖负例，正例必须先 start 再 finish。
- **首通奖励要清空存档才看得见**：真实存档七关全通，不清空 `trainingGround.stages` 时 firstRewards 永远为空。
- **byte string 之外还有「参考实现的形状分支」**：isCheat 有 `battleData.isCheat` 与扁平 `isCheat` 两种历史形状，
  net 层要同时收（顶层优先，缺了再退回 battleData）；结算只解 battleId，不解战报（context-only 族）。
- **战斗号不加密级随机也可以**：UUID v4 形状 + splitmix64 混洗（now/uid/进程内序号）足够避免多场战斗撞号；
  冻结时钟下重启后可能重复，但凭证已被消费，旧 finish 仍按无凭证回空，不影响结算。

## 第七十八切片：campaignV2 战斗 2 端点（campaignV2 5/5）

### 1. 静态表与规则层

- 关卡配置全部来自内容包 `stage_table.Stages`（3658 关）：ApCost / ApFailReturn / ExpGain / GoldGain /
  PassFavor / CompleteFavor / PracticeTicketCost，首通奖励取 `StageDropInfo.DisplayDetailRewards` 里
  DropType∈{1,8} 的条目（本仓 camp_01 没有掉落，main_00-01 有 7001 TKT_RECRUIT 与 4002 DIAMOND）。
- 无外置 JSON、无新配置项；经验曲线取 `gamedata_const.PlayerExpMap`、升级后理智上限取 `PlayerApMap`。
- 规则层新建 `crates/dtnext-rules/src/battle.rs`：`resolve_stage` / `battle_start` / `battle_start_replay` /
  `battle_finish` / `battle_finish_replay`，战绩、首通、favor、剿灭额度都在 finish 内一次性算完。
- 凭证落 `dungeon.pendingBattle`（单槽），WAL 重放不查静态表、不解密战报。

### 2. 运行时验证（真实存档种子 + 冻结 1760000000）

| 分组 | 结果 |
| --- | --- |
| 基线 | ap 45 / 练习券 1 / gold 5,729,506 / exp 14,864 / lv 112 / 源石 4 / 合成玉 1,570 |
| 开战 | main_00-01 ap 45→39、startTimes=1、凭证 battleId/settled=0、apFailReturn=6、isApProtect=0 |
| 失败结算 | cs1 + kills2 → ap 回 45、state=0→1、`dexNav.enemy.stage["main_00-01"]=["enemy_1","enemy_2"]`、settled=1 |
| 重复结算 | 同 battleId 再提交 → result 1、delta 空 |
| 三星首通 | cs3 + kills5 → expScale/goldScale 1.2、rewards `[{4001,72,GOLD}]`、firstRewards 7001/4002 各 1、gold 5,729,578、exp 14,936、招募券 +1、源石 5、state=3、completeTimes=1、favor 25,570→25,576 |
| 错凭证 | 伪造 battleId → result 0 空壳、delta 空、凭证仍未结算；随后正解 cs2 → gold/exp 各 +60、state 仍 3、completeTimes=2、favor 25,582 |
| 演习 | main_01-01 演习 → 练习券 1→0、ap 不变、practiceTimes=1；结算 cs2 只把 state 0→1；券耗尽再开战 result 1 |
| 剿灭 | camp_01 ap 33→13、cs3 + kills400 → 合成玉 +400（1,570→1,970）、campaignCurrentFee=400、maxKills=400、state=3；ap 13 再开战被拒 |
| 负例 | 缺 data / 未知关卡 → result 1 空壳；`data:"zz"` → 400；畸形 JSON → 400；无 secret → 401 |
| 收尾 | ap 13、练习券 0、gold 5,729,638、exp 14,996、lv 112、源石 5、招募券 113、合成玉 1,970、favor 25,602 |

115 项断言全绿（tmp/battle-probe.mjs，未入库）。

### 3. WAL 重放

28 次写操作后 kill -9（Stop-Process -Force）→ 同 WAL 重启：`pending_records=28`、stderr 0 字节。
status/dungeon/campaignsV2/dexNav/troop 五分区 sha `96a661fdcb855472a2afe9fc5ae71081d8d27e1fca03155acaf28e9d8ade0bda`
（586,113 B）崩溃前后逐字节一致；9 项幂等检查全绿（同 battleId 再结算 result 1 且余额不变、新 battleId 与历史不同）。

首轮重放曾丢 `dexNav.enemy.stage["main_00-01"]`：finish 的 WAL payload 只记了结算主键，没记失败结算的副产物。
补 `enemies`/`writeDex` 两个字段后一致。

### 4. release 延迟（node fetch，每端点 40 次，冻结时钟）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /campaignV2/battleStart（校验关卡 + 扣 AP/券 + 写凭证） | 15.93ms | 22.06ms | 22.10ms |
| /campaignV2/battleFinish（AES 解密 + 结算写 dungeon + 发奖） | 13.64ms | 27.20ms | 33.61ms |

两个端点都明显高于常规端点（1–2ms），原因见教训 ①。

### 5. 教训

- **`dungeon` 是最大的热分区**：真实存档 1919 个关卡条目，battleStart/Finish 每次都整块读改写该分区
  （586KB 的五分区快照里 dungeon 占大头），延迟因此到 13–16ms p50。后续若要把战斗端点压到 1–2ms，
  需要给 PlayerState 加「分区内子键定位写」而不是整分区读改写。
- **WAL payload 必须携带所有派生状态**：dexNav 的敌人列表是失败结算的副产物，只记主结算字段时重放会丢，
  重启后 sha 立刻不一致。凡是 finish 里写到的分区都要能从 payload 复原。
- **解密 key 用 battleStart 的 loginTime 快照**：不是当前 `pushFlags.status`。重启后 `pendingBattle.loginTime`
  是唯一正确来源，否则战报解不开（400）。
- **倍率/首通/favor 依赖 state_before**：重放结构必须带 `stateAfter`/`completeTimesDelta`/`firstClear`，
  否则重放时再按当前 state 重算会得到不同的首次通关判定。
- **剿灭关不要依赖 StageType**：此数据版本里 camp_01 的 StageType 为 null，只能用 stage_id/zone_id 前缀判定；
  同理首通奖励缺省要回落到 ApCost，缺失字段一律按 0 处理并写进文档。

## 第七十九切片：任务战斗 4 端点（quest 13/13）

### 1. 实现

- `/quest/battleStart`、`/quest/battleFinish` 复用标准战斗内核 `dtnext-rules/src/battle.rs`
  （`battle_start`/`battle_finish` 及其 replay 版本），只换响应骨架（`quest_battle_start_body` /
  `quest_battle_finish_body`）与 WAL op：`OP_QUEST_BATTLE_START=196`、`OP_QUEST_BATTLE_FINISH=197`
  （apply_record 里与 campaignV2 的 194/195 共用同一段重放分支）。
- 回放：`/quest/saveBattleReplay` 用 battleId 反查 stageId（先 `pendingBattle`，再 `dungeon.lastBattle`），
  写 `dungeon.battleReplays[stageId]`，WAL `OP_QUEST_SAVE_REPLAY=198`（payload `{stageId,battleReplay}`）；
  `/quest/getBattleReplay` 只读，缺失回空串。
- `dungeon.lastBattle` 在 `apply_start` 里与 `pendingBattle` 一起写（不随结算删除），避免"结算后客户端才存回放"
  时反查不到关卡。

### 2. 运行时验证（真实存档种子 + 冻结 1760000000）

| 分组 | 结果 |
| --- | --- |
| 基线 | ap 45 / 练习券 1 / exp 0 / gold 5,729,506 / main_02-01 与 main_02-02 已清空 / 无 pendingBattle |
| 开战 2-1 | ap 45→36、apFailReturn=9、isApProtect=0、startTimes=1、凭证 battleId 36 位 UUID 形状 |
| 三星首通 2-1 | cs3 → expScale/goldScale 1.2、exp +108、gold +108、favor 两名干员各 +9、firstRewards `4002×1`、state=3、completeTimes=1 |
| 重复结算 | 同 data 再提交 → result 1、余额不变 |
| 回放 | 初始 getBattleReplay 空串；saveBattleReplay 后 sync 见 `dungeon.battleReplays["main_02-01"]="REPLAY-PAYLOAD-abc"`，getBattleReplay 逐字回读；未知 battleId → 400；未知 stageId → 空串 |
| 演习 2-2 | practiceTicket 1→0、ap 不变、practiceTimes=1；结算 cs3 只把 state 0→1，exp/gold 不变 |
| 失败返理智 | main_02-03（noCostCnt=0）ap 36→24、cs1 → apFailReturn=12、ap 回 36、startTimes 8→9 |
| 负例 | 缺 data → result 1；`data:"zz"` → 400；畸形 JSON → 400；无 secret → 401；缺 battleId 的 save → 400 |

62 项断言全绿（tmp/quest-probe.mjs，未入库）。

### 3. WAL 重放

20 次写操作后 kill -9（Stop-Process -Force）→ 同 WAL 重启：`pending_records=20`、stderr 0 字节。
status/dungeon/dexNav/troop 四分区 canonical JSON 的 sha `74a3046d8e6185cd…`（583,562 B）崩溃前后逐字节一致；
16 项幂等检查全绿（ap 36 / exp 108 / gold 5,729,614 / 2-1 state 3+completeTimes 1+startTimes 1 /
2-2 state 1+practiceTimes 1 / 2-3 startTimes 9 / 练习券 0 / 回放仍在 / 已结算凭证再 finish 回 result 1）。

### 4. release 延迟（node fetch，每端点 40 次，冻结时钟）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /quest/battleStart（校验 + 扣 AP/券 + 写凭证与 lastBattle） | 15.10ms | 20.74ms | 47.96ms |
| /quest/battleFinish（AES 解密 + 结算写 dungeon + 发奖） | 12.88ms | 16.53ms | 29.35ms |
| /quest/getBattleReplay（只读 dungeon 子键） | 8.15ms | 10.19ms | 11.15ms |
| /quest/saveBattleReplay（反查 + 写回放） | 9.49ms | 12.44ms | 28.29ms |

读写路径都受 dungeon 大分区整块读改写影响（1919 关 + 1922 条战斗记录）。

### 5. 教训

- **结算后凭证不能立刻删**：参考实现靠账号库 battleInfo 长期存在，本仓把 BattleInfo 放在玩家存档的
  `pendingBattle` 里，若 finish 时删掉，客户端随后的 saveBattleReplay 就 400。补 `dungeon.lastBattle` 后
  既能覆盖"补存上一场回放"的次序，也不影响下一场开战覆盖。
- **反查函数返回 stageId 不是 battleId**：首版 `replay_stage_for_battle` 把匹配到的 battleId 直接
  `map(str::to_string)` 返回，回放被写到 battleId 键下，getBattleReplay 恒空；测试要用"保存后回读"闭环，
  只看 delta 会误判通过（delta 里确实有 battleReplays，只是键错了）。
- **loginTime 必须取自凭证**：syncData 会把 `pushFlags.status` 抬到冻结当前时间，用种子里的旧值加密战报一律
  400「战斗数据解密失败」；探针应在每次开战后 sync 一次，从 `pendingBattle.loginTime` 取 key 材料。
- **失败返理智要挑 noCostCnt==0 的关卡**：真实存档里 main_01-01/02/03 的 noCostCnt 都是 1（首通免理智），
  apCharged=0 时返还恒 0，会让"返理智"断言假绿；改用 noCostCnt=0 的 main_02-03 才能观察到 12 点返还。
- **回放存储也是游客数据**：参考实现写账号库、本仓写玩家分区，两者都要在 WAL 重放里能复原（本切片 payload 直接
  带 stageId+battleReplay，不重新解密战报）。

## 第八十切片：活动小游戏战斗 4 端点 + 符文战斗 2 端点（activity 7/13、rune 2/2）

### 环境与规模

- 真实存档种子（清空 main_00-01 / main_01-01 与 dungeon.pendingBattle、lastBattle，status.ap=45）、真实内容包
  `7b477ef3…`、冻结时钟 1760000000、单分片、端口 8779/8780，release 构建。
- 新增 6 个端点：arcade battleStart/battleFinish、football battleStart/battleFinish、rune battleStart/battleFinish；
  规则层只新增 `minimal_battle_start` 与 `mini_battle_start`（后者返回 `wrote` 决定是否记 WAL），其余全部复用
  第七十八切片的 `battle_start`/`battle_finish`。WAL 新增 op=199（football start）、200（rune start）、201（rune finish）；
  arcade 两个端点与 football finish 都不写档，因此不记 WAL。
- 契约 296 → 302 端点、服务码覆盖 295 → 301/348、type mappings 348；`scripts/contract.ps1 -Check` 一致；
  `cargo build --workspace --all-targets` exit 0、0 warning。

### 验证结果（108 项断言 + 18 项重放后幂等）

| 分组 | 观察值 |
| --- | --- |
| arcade 开战 | result 0、battleId UUID v4 形状、apFailReturn 0、isApProtect 0、inApProtectPeriod false、两次开战号不同；不写 pendingBattle |
| arcade 结算 | 响应只有 `playerDataDelta` 键、modified/deleted 为空对象；AP/exp/gold 不变 |
| football 开战 | stageId=act1football_01 命中 → result 0、apCharged 0、pendingBattle{stageId,battleId,isPractice:false,apCharged:0,loginTime}、AP 45 不变 |
| football 结算 | 固定响应：result 0 / apFailReturn 0 / expScale 0 / goldScale 0 / rewards [] / firstRewards [] / enemyScore 0 / selfScore 99 / isNewRecord true / milestone 0 / suggestFriend false；modified/deleted 为空；重复提交仍 result 0、pendingBattle 不 settled |
| football 未知关卡 | result 0 + 新 battleId，不覆盖已有 pendingBattle |
| rune 未知关卡 | result 0 + UUID、AP 不变、pendingBattle 不变 |
| rune main_00-01 | 开战 result 0、AP 45→39（apCharged 6）、pendingBattle.stageId=main_00-01；三星结算 result 0、expScale/goldScale 1.2、rewards 4001×72、首通奖励非空、delta dungeon.stages state 3 / status.exp 14936 / gold 5729578；sync 后 exp+72、gold+72、completeTimes 1 |
| rune 重复/空数据 | 重复同一战报 result 1；缺 data result 1；坏 data `zz` → 400 |
| rune main_01-01 二星 | result 0、expScale 1.0、state 2 |
| 负例 | 三族 bad JSON → 400、无 secret → 401 |

- kill -9（Stop-Process -Force）后同 WAL 重启：`pending_records=18`、stderr 0 字节；
  status/dungeon/dexNav/troop 四分区 sha `c1be1a3f…`（583,607 B）前后逐字节一致；
  重放后 18 项幂等检查全绿（关卡 state/completeTimes、pendingBattle settled、空数据 result 1、坏 data 400、
  football 固定响应、arcade 增量、AP/exp/gold 不变）。

### release 延迟（node fetch × 40，ms）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /activity/arcade/battleStart | 1.13 | 2.54 | 27.51（首次冷启动） |
| /activity/arcade/battleFinish | 0.44 | 0.69 | 0.70 |
| /activity/football/battleStart | 20.55 | 31.10 | 33.66 |
| /activity/football/battleFinish | 0.52 | 1.00 | 1.13 |
| /rune/battleStart（未知关卡，最小兜底） | 0.89 | 2.29 | 3.03 |
| /rune/battleFinish（空壳） | 0.53 | 1.04 | 1.27 |

football battleStart 与 campaignV2/quest 同源：标准内核落 `dungeon.pendingBattle` 会整块读改写 dungeon 分区
（真实存档 1919+ 关卡），是大头；纯只读/空壳路径都在 1ms 量级。

### 教训

1. "复用战斗内核"不等于"全部走结算"：同一 activity 家族里 arcade 与 football 的结算都是无状态固定响应，
   照抄 campaignV2 的 `battle_finish` 会把关卡 state/completeTimes 写脏。
2. 最小开战响应必须带 `wrote=false`，否则 WAL 会记一条没有凭证的 start，重放时找不到 BattleInfo。
3. football battleStart 即使 ApCost=0 也会创建 `state:0` 的关卡项（标准内核 defaultStageState），
   断言"没建关卡项"会误判成 bug（本次探针首轮即如此）。
4. delta 里的数值是修改键的**绝对值**（status.exp=14936 而不是 +72），做断言要去 sync 里读相对变化。
5. `MiniBattleStart` 的 move 语义：move 出 `outcome` 后 `wrote`（Copy 字段）仍可读，但别整体 move 后再借。
## 第八十一切片：矢量突破 6 端点（activity 13/13）

本切片补齐活动家族：`/activity/vecBreakV2/{changeBuffList,setDefend,defendBattleStart,defendBattleFinish,battleStart,battleFinish}`。wire 路径必须挂 `/activity/vecBreakV2/*`（`service-codes.json` 里 6 条 code 的 path 就是它；`/vecBreakV2/getSeasonRecord` 是第六十六切片的独立只读投影，不是同一族，混前缀会被 contract-gen 拒绝）。

### 静态表与规则层

- 静态数据全在内容包 `activity_table`.`clz_Torappu_ActivityTable`.`Activity`.`TypeActVecBreakV2Data`：3 个赛季（act1break 1747296000 / act2break 1771920000 / act3break 1790668800），当前赛季 = `BasicInfo.StartTime` 最大者；每季 `OffenseStageDict` 12 关、`HardStageDict` 4 关、`DefenseBasicDict` 16 关。
- 里程碑来自 `StageRewardDict`：首通 `CompleteRewardCnt`、非首通 `NormalRewardCnt`（缺失按 0）、可选限时窗口（只有 sp01..sp06 有，冻结时钟 1760000000 全在窗口外，所以首通只拿 Complete 分）。
- 防守：`defendBattleStart` 复用 `battle::mini_battle_start`（`usePracticeTicket` 恒 false），成功后写赛季节点`pendingDefend{stageId,squad,ts}`；`defendBattleFinish` 从标记取上下文（标记缺失回 result 0 空响应 = 幂等），首通 = `defendStages` 无该关条目（不能看 `recvNormal`，`setDefend` 预置条目会让它恒存在），首通时把真实编队覆盖预置槽位、把该关追加进 `activatedBuff`，里程碑 `point += gain`。
- 进攻：`battleStart` 走标准内核（响应多 `msBefore/msAfter/finTs`），`battleFinish` 先跑标准结算（AES 解密、AP/经验/金币/首通/信赖），再按 `pendingOffense` 标记或**未结算**的 `dungeon.pendingBattle` 判首通（`state < 2`），非首通取 Normal 分，`milestone.point += gain`、`bestShowTs=now`；结算被拒时回退到当前点数。
- WAL：`OP_VEC_BREAK_CHANGE_BUFF=207`、`SET_DEFEND=206`、`DEFEND_START=202`、`OFFENSE_START=203`、`DEFEND_FINISH=204`、`OFFENSE_FINISH=205`；重放不查静态表（202/203 = `standard_battle_start_replay` + 标记重放，204 = `defend_finish_replay`，205 = 标准 finish 重放 + `offense_milestone_replay`）。

### 运行时验证（真实存档 + 内容包 7b477ef3…，冻结 1760000000，端口 8781）

| 项目 | 结果 |
| --- | --- |
| 探针断言（tmp/vb2-probe.mjs） | **71 passed / 0 failed** |
| WAL 崩溃重放 | kill -9 后同 WAL 重启 `pending_records=2`、stderr 0 字节；activity/dungeon/status/troop sha `0f5d9fc3…`（517,098 B）前后一致 |
| 重放后幂等 | 13/13（activatedBuff、defendStages、milestone 215、stage 02 state/completeTimes、重复结算 result 1、同值 changeBuff 空增量、无上下文 defendFinish 归零） |
| 契约 | `scripts/contract.ps1 -Check` = 308 endpoints / 348 service codes / **307 covered** / 348 type mappings |
| 构建 | `cargo build --workspace --all-targets` exit 0、0 warning |

关键数值：防守 sp01 首通 `msBefore 0 → msAfter 20`（`activatedBuff` 追加、`milestone.point 0→20`、`defendSquad` 用真实编队），sp02 非首通不加分；进攻 act3break_01 三星首通 `20 → 95`（Complete 75），重复结算 result 1 不加分，同关二战（state 已 3）非首通 `95 → 120`（Normal 25）。

### release 延迟（node fetch ×40，p50/p95/max，ms）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /activity/vecBreakV2/changeBuffList | 1.64 | 2.66 | 42.31 |
| /activity/vecBreakV2/setDefend | 1.01 | 2.23 | 6.96 |
| /activity/vecBreakV2/defendBattleStart | 14.09 | 35.27 | 35.47 |
| /activity/vecBreakV2/defendBattleFinish | 1.40 | 2.22 | 2.49 |
| /activity/vecBreakV2/battleStart | 13.46 | 17.95 | 18.02 |
| /activity/vecBreakV2/battleFinish | 11.98 | 27.99 | 38.17 |

两个 `*BattleStart` 与 `battleFinish` 都和 campaignV2/quest 同源：标准内核要整块读改写 `dungeon` 分区（1919+ 关卡），是大头；纯写入端点（changeBuffList/setDefend）和标记型结算（defendBattleFinish）都在 1-2ms 量级。

### 教训

1. 赛季 id 和关卡 id 分属两张字典，关卡不能反推赛季；必须「当前赛季 + 关卡表」双校验，否则 `act1break` + `act3break_01` 这类   跨赛季组合会被放过，里程碑写到错的赛季节点上。
2. 防守首通判定不能看 `recvNormal`：`setDefend` 会预置 `defendStages[id]` 条目，靠条目存在与否判首通才是对的。
3. 里程碑在结算被拒/重复提交时必须回退到当前点数（不是 +gain），否则客户端重试会翻倍。
4. 标记（`pendingDefend`/`pendingOffense`）与 `dungeon.pendingBattle` 是两套上下文：进攻结算先跑标准内核（它会消耗/标记 `pendingBattle`），   再读里程碑上下文；重放顺序反过来会双写或漏写。
5. 契约前缀要照 service-code manifest 抄：内部命名习惯（`/vecBreakV2/*`）和线上 wire 路径（`/activity/vecBreakV2/*`）不是一回事。

---

## 第八十二切片：悖论模拟 2 端点（charBuild 24/24）

### 静态表与规则层

- 干员密录的 `mem_` 关卡不在 `stage_table.Stages`，而在 `handbook_info_table.HandbookStageData`
  （vec<{Key,Value}>，Key=charId，316 条；`RewardItem` 实测每关 4003×200 合成玉）。
- `battle.rs` 新增 `paradox_meta(package, stage_id)`（线性扫描该容器）与 `write_paradox_addon`
  （写 `troop.addon.<charId>.stage.<stageId>`）；`resolve_stage` 在 StageTable 未命中时回退构造最小关卡
  （apCost/exp/gold/favor/practiceTicketCost 全 0），这条回退是开战与结算能跑通的前提。
- `StandardBattleFinishOutcome` 增 `addon: Option<ParadoxAddon>`，`FinishReplay` 增同名引用字段，
  这样 WAL 重放能复原进度条目；`battle_finish` 的写入条件是「胜利 completeState 2/3 且关卡属于 handbook 表」，
  失败（completeState 1）不写 addon。
- WAL：`OP_CHAR_BUILD_ADDON_START=208`、`OP_CHAR_BUILD_ADDON_FINISH=209`，分别并入标准 start/finish 重放臂。

### 运行时验证（真实存档种子、冻结 1760000000、端口 8783）

| 场景 | 结果 |
| --- | --- |
| mem_rope_1 三星首通 | diamondShard 1570→1770；addon {fts/rts=NOW, startTimes 1, completeTimes 1, state 3, startTime 2} |
| 错 battleId 结算 | result 0 空壳、凭证仍保留、addon 不写 |
| 重复结算同 battleId | result 1 |
| mem_myrtle_1 既有进度 | fts=-1 保留、rts=NOW、startTimes 2→3、completeTimes 1、state 3 |
| mem_yuki_1 失败 | 不写 addon、ap 不变 |
| 未知关卡开战 | result 0 + battleId（36 字符），不落档 |
| 坏 hex / 缺 data / 无 secret | 400 / result 1 / 401 |

- 探针 45 项断言全绿。
- kill -9 后同 WAL 重启：`pending_records=17`、stderr 0 字节；status/dungeon/troop.addon 三处 canonical sha
  `d7e1693467427994…`（318,091 B）逐字节一致；重放后 4 项幂等检查全绿（重复结算仍 result 1、状态不变）。
- release 延迟（node fetch ×40，每次循环附一次 syncData 取 loginTime）：

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /charBuild/addonStage/battleStart | 22.67ms | 44.61ms | 51.59ms |
| /charBuild/addonStage/battleFinish | 19.53ms | 28.82ms | 31.08ms |

开战/结算同样要整块读改写 `dungeon` 分区（1900+ 关卡），量级与 campaignV2/quest 一致。

### 教训

1. `mem_` 关卡必须走 handbook 回退；`resolve_stage` 返回 `None` 时开战与结算都会静默空转（result 0 但什么都不写），
   排查时先看有没有落到最小关卡分支。
2. `startTimes` 只在结算 +1，开战不计次（参考实现如此，客户端按它解锁密录成就）。
3. `fts` 是「首次通关时间」，既有条目必须保留（实测 myrtle 存档里是 -1）；写成 now 会把老玩家的首次通关时间改掉。
4. 奖励在结算阶段发，重复结算由 `settled` 分支挡在前面；顺序反了会重复发 200 合成玉。
5. 给 `FinishReplay` 加字段会让所有既有构造点编译失败——本切片额外修了 vecBreak 进攻结算里的一处 `addon: None`。

---

## 战斗端点 delta 粒度：dungeon 263KB → 0.7KB（性能优化切片）

### 问题

第七十八/七十九/八十一/八十二切片的战斗类端点（campaignV2/quest/rune/football/vecBreak 进攻/悖论模拟）
每次请求都返回 264KB 的 `playerDataDelta`，p50 20–25ms。根因不是战斗逻辑，而是规则层访问 `dungeon` 分区的方式：

1. `partition(state)` = `state.get(&["dungeon"])`，把 263,408 B 的整个分区 `to_value()` 成 `serde_json::Value`（≈1.6ms）；
2. 改完再 `store(state, root)` = `set_value(&["dungeon"], value)`，整分区编码（≈1.2ms）且被标成 `whole`；
3. delta 投影时 `whole` 分区整块下发 → 每个战斗响应 264KB（编码 + gzip + 传输）。

### 改法

**状态层（crates/dtnext-state/src/slots.rs）**：`Val::from_json` 以前把 `serde_json::Value::Object` 一律转成 `Val::Raw`
（原始字节），于是 `set_value(&["dungeon","pendingBattle"], json!({...}))` 写进去的对象无法再按子路径修改，
报 `state path ["pendingBattle","settled"] hits a non-object`。改为 `Value::Object(map) => Val::Obj(Obj::from_json_map(map))`，
对象写成槽树（键序与 `serde_json` 的 Map 一致，编码字节不变）——顺带修掉「写对象后再写它子路径」这类隐患。

**规则层（crates/dtnext-rules/src/battle.rs）**：删除 `partition()` / `store()` / `stage_entry()` 三个整分区助手，改成：

- `read_stage_entry(state, stage_id)`：只读 `dungeon.stages.<id>` 一条，缺失时按默认值补齐；
- `write_stage_entry(state, stage_id, &entry)`：只写这一条（delta 投影为 `dungeon.stages.<id>` 子树）；
- `write_pending_battle(state, &pending)`：单独写 `dungeon.pendingBattle`；`lastBattle` 同样单独写；
- `battle_finish` 的 settled 标记改 `set_value(&["dungeon","pendingBattle","settled"], 1)`；
- 回放（`saveBattleReplay`/`getBattleReplay`）改 `dungeon.battleReplays.<stageId>` 路径级读写；
- `replay_stage_for_battle` 用 `get_str(&["dungeon","pendingBattle","battleId"])` 逐键查，不再拉整个分区。

### 结果（真实存档 1.json、冻结 1760000000、release、端口 8785）

| 指标 | 优化前 | 优化后 |
| --- | --- | --- |
| /quest/battleStart 响应字节 | 263,999 B | **736 B** |
| /quest/battleFinish 响应字节 | 264,215 B | **632 B** |
| /quest/battleStart p50 / p95 | 24.66 / — ms | **1.45 / 3.22 ms**（冷启动首轮 9.29ms） |
| /quest/battleFinish p50 / p95 | 20.62 / — ms | **3.25 / 4.41 ms**（冷启动首轮 11.91ms） |
| syncData（全量，不变） | 1,319,750 B / ~50ms | 1,319,750 B / ~34ms |

### 验证

- 干净种子首同步：`dungeon` / `building` / `status` 与 seed 逐字节一致（`from_json` 改动没有改变同步字节）。
- 战斗语义：`main_00-01` 三星通关 exp +72 / gold +72 / 出战干员 favorPoint 增长；重复结算 result 1 且不再发奖；
  失败关卡 state 0→1、返还理智；演习券 −1 且不扣 AP；`saveBattleReplay` → `getBattleReplay` 逐字回读；
  `pendingBattle.settled` 落库、`dungeon.stages.<id>` 的 startTimes/completeTimes/state 正确。
- kill -9 后同 WAL 重启：`pending_records=28`、stderr 0 字节，status/dungeon/troop canonical sha
  `f1c0a546…`（514,784 B）逐字节一致；重放后重复结算仍 result 1、回放仍在。
- 其他族冒烟（`from_json` 改动面）：`/building/sync`（197KB building 分区整块 delta 正常）、`/building/buyLabor`、
  `/templateShop/getGoodList`、`/crisis/getInfo`、`/activity/arcade/battleStart` 全部 200，`syncData` 仍 1.32MB。

### 教训

1. 先砍 payload 再砍 CPU：264KB 的 delta 编码与传输占了 20ms 里的大部分，单纯换算法优化读写只值 2–3ms。
2. 「写对象」必须落成槽树：`Val::from_json` 把对象存 Raw 时，任何「先整体写凭证、再改凭证子字段」的写法都会炸，
   而且只有在特定端点顺序下才暴露（战斗结算先写凭证、再写 settled）。
3. 整分区替换的调用点要一次清干净：只要还剩一处 `set_value(&["dungeon"], ...)`，whole 标记就会让 delta 回到 264KB。
4. 战斗凭证（pendingBattle）与关卡条目是两类写入，分开写更安全：结算先后顺序不再影响 delta 形状。
5. 现在仍在整块下发的大分区只剩 `building`（197KB，客户端每秒要全量倒计时）与 `syncData`，
   它们是「按分区缓存编码结果」的下一个候选。

---

## 持久化迁移：snapshot.bin + cold.log → redb 状态库（M3 第一刀）

### 问题

旧持久化每次快照把每个玩家的整个状态（实测 1,319,161 B / 52 个顶层分区）序列化成一块 blob 写进 `snapshot.bin`；
LRU 淘汰则把整个玩家写进 `cold.log`。对 1.32MB 的玩家状态来说，一次普通写入（改 `status.ap` 这种 53KB 分区）也要重写 1.32MB，
快照耗时 13ms 且磁盘写放大明显；两个独立文件（snapshot/cold）也让"基线序号"有两个来源。

### 选型基准（Windows 本机、每事务 1 行）

| 引擎 | 2KB 写 | 64KB 写 | 1.3MB 写 | 读 1.3MB | 库文件 | 备注 |
| --- | --- | --- | --- | --- | --- | --- |
| redb 4.5（Durability::None） | 17.8µs | 512µs | 4.7ms | **0.75ms** | 539MB（260MB 数据） | 纯 Rust、单文件、无 C 工具链；大值 ~2x 空间放大 |
| sqlite 0.37（WAL+synchronous=OFF） | 55.8µs | 479µs | 12.4ms | 10ms | 310MB | 需要 C 工具链；大值读慢 |

结论：选 **redb**，并且按"顶层分区分行 + 只写脏分区"来用，避免 1.3MB 大值写。

### 改法

- 新 crate `crates/dtnext-store`：`parts`（`uid + 0x1f + 分区名` → 分区紧凑 JSON 字节）、`player_meta`（uid → 8B LE base_seq）、
  `shard_meta`（`snapshot_seq`）、`aux`。WAL 与重放语义完全不变，只替换"快照载体"。
- `dtnext-state` 增加持久化脏位（`persist_dirty`，与 delta 脏位分离）与 `take_persist_partitions` / `take_full_partitions` /
  `storage_bytes` / `from_parts`；`dtnext-shard` 的 `ShardStore` 去掉 snapshot/cold，换 `db: PlayerDb` + `dirty: HashSet<String>` + `full_save`。

### 结果

| 指标 | 旧（snapshot.bin） | 新（state.redb） |
| --- | --- | --- |
| 首写 | 1 玩家 / 1,319,846 B blob | 52 分区行 / 1,319,161 B / **13ms** |
| 增量写（只改 status） | 整玩家 blob 1.32MB | **1 分区 / 53,577 B / 6-13ms** |
| 淘汰 | 写 cold.log 整玩家 | 脏分区 fsync 进库（Immediate） |
| 库/文件大小 | snapshot.bin 1.32MB + cold.log | state.redb 2.1MB（1.32MB 状态，写放大到 4.2MB 后重开压回 2.1MB） |
| syncData p50/p95/max | 12.84 / 42.87 / 64.08 ms | 12.45 / 25.06 / 51.23 ms（快照间隔 0 时） |
| buyLabor p50/p95/max | 2.09 / 6.95 / 8.22 ms | 2.43 / 4.28 / 11.20 ms（快照间隔 0 时） |

### 验证（真实存档种子、冻结 1760000000、端口 8787、快照间隔 1500ms）

- 干净种子首同步 ap=853 / labor=225 / chars=317 / stages=1922；buyLabor → ap 843；changeSecretary → char_500_noirc。
- 首个周期快照 `seq=2 players=1 partitions=52 bytes=1319161 elapsed_ms=13`，紧接第二次 `seq=4 players=1 partitions=1 bytes=53577 elapsed_ms=7`。
- kill -9 后 dump：`tables=["aux","parts","player_meta","shard_meta"]`、`part_rows=52`、`player_meta base_seq=4`、`shard_meta snapshot_seq=4`。
- 从库重启：ap/secretary/chars/stages 全对；再买 → 立刻 kill -9（未到快照）→ 重启 ap=833（WAL 重放生效）；
  等一次增量快照后 kill -9 → 重启仍 833，dump base_seq=9 / snapshot_seq=9（快照边界推进正确）。
- 旧格式迁移：旧二进制生成 snapshot.bin + cold.log → 新二进制启动 `imported legacy snapshot/cold into state store ... players=1`，
  旧文件删除、状态一致（ap=843）。

### 教训

1. **redb 的 `Durability::None` 不会自己落盘**：文档写明"unless followed by a commit with Durability::Immediate"。
   全用 None 时机器上没有持久根，重启后连建表都丢（表现为"库文件 1-2MB 但 tables=[]"）。快照收尾必须一次 Immediate 提交。
2. 落盘顺序 = 先 `flush_durable` 再删旧 WAL；反过来会同时丢掉未 fsync 的提交与被删的 WAL（静默丢档，且日志全绿）。
3. 快照边界要读库里的 `snapshot_seq`：迁移后旧 snapshot.bin 不存在，base 若只看旧恢复结果是 0，新 WAL 从 0 编号，
   重启时 `seq < base_seq` 的新记录被当"已覆盖"丢弃，且偶发（取决于是否刚好先触发过一次快照）。
4. 种子玩家首写必须全量镜像：只写脏分区会让下次 `load_player` 只拿到 1 个分区，其余 51 个分区静默消失。
5. 空闲分片永不快照：`maybe_snapshot` 原来只在收到请求后调用；分片循环要 `recv_timeout(interval/2)` 轮询，否则静默分片延迟落库。
6. 验证时先杀干净旧进程：用 `dtnext-legacy.exe` 起的进程名不是 `dtnext`，残留进程占着端口和 log_dir 句柄会让每一轮结果都是假象。

## playerData 清理：服务端扩展字段收进 dnExt 隐藏分区（M3 第二刀）

### 1. 问题

M2 的各个切片为了跨请求保存上下文，往客户端 user 对象里加了 18 个不在官方契约里的键：战斗/危机/重构符文/训练场/塔的
`pendingBattle`、`dungeon.lastBattle`/`battleReplays`、矢量突破的 `pendingDefend`/`pendingOffense`、`openServerRefreshDay`、
抽卡保底 `nonHit`/`freeDay`、基建 `presetQueues`/`maxLevelReached`、会客室 `visitCredit*`。客户端会忽略未知键，
但这些键会跟着 1.32MB 的 user 全量响应一起下发（白占字节），也有和官方字段撞名的风险。

### 2. 改法

- state 层新增隐藏分区 `dnExt`：`mark_dirty`/`mark_partition_whole` 对它只置持久化脏位、不置 delta 脏位；
  `user_bytes()` 与 `take_delta_json_with_forced()` 都跳过它。因此它随 redb 落库、随 WAL 重放，但永不进响应。
- 规则层新增 `crates/dtnext-rules/src/ext.rs`（`ext_get`/`ext_set`/`ext_remove`/`ext_get_i64`/`ext_set_i64`/`ext_object_keys`），
  所有相关模块（battle/crisis/recal_rune/training_ground/tower/vec_break/open_server/gacha/preset/construction/workshop_synth/room/meeting_board）
  改读写 `dnExt`。
- `ext::migrate` 在 `ShardStore::materialize` 里调用：按固定映射把旧键搬进 `dnExt` 再 `remove_value`（先写新键、后删旧键，幂等）。

### 3. 验证（真实存档种子 + 注入 18 个旧扩展键、冻结 1760000000、端口 8791、快照间隔 1500ms）

| 断言组 | 结果 |
| --- | --- |
| 迁移清理（9 项） | 启动日志 `migrated legacy extension keys into dnExt keys=18`；首个 syncData 深度扫描 12 个旧键名（含 `pendingBattle`/`lastBattle`/`battleReplays`/`visitCredit*`/`presetQueues` 等）**零命中**、无顶层 `dnExt`；`gacha.normal.legacy_pool` 只剩 `cnt`、`gacha.limit.legacy_limit` 只剩 `leastFree` |
| 回放（5 项） | 迁移后 `getBattleReplay("main_00-01")` 立即返回注入的 `legacy-replay-bytes`；`saveBattleReplay` 覆盖后再读为 `new-replay`；playerData 仍无 `battleReplays` |
| crisis（3 项） | 迁移的 v1 凭证不参与 battleStart（新开战 200）→ finish 200；sync 无 `pendingBattle` |
| vecBreak（2 项） | 迁移的 `pendingDefend` 被 `defendBattleFinish` 消费（200）；赛季节点无标记键 |
| recalRune（3 项） | battleStart 200（`recalRune_season_1`/`level_recalrune_01-01`）→ finish 200；sync 无 `pendingBattle` |
| trainingGround / preset（5 项） | battleStart 200；`changePresetName` 200；sync 无 `pendingBattle`/`presetQueues`；**任何响应都不含 `dnExt`** |
| 崩溃重启（6 项） | kill -9 后同目录重启（WAL + redb）：sync 仍无旧键/无 `dnExt`；`getBattleReplay` 仍返回 `new-replay`（`dnExt` 从 redb 回读成功）；`changePresetName` 仍 200 |
| 库内落盘（2 项） | 停服后 `state.redb` 字节包含 `dnExt` 与 `new-replay`；首快照变成 `partitions=54 bytes=1320562`（52 + dnExt + 新分区） |

### 4. 延迟（release，回环 HTTP，40 次）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| syncData（1,320,305 B） | 8.63ms | 15.28ms | 60.09ms |
| getBattleReplay | 0.79ms | 3.47ms | 4.46ms |
| changePresetName | 1.04ms | 2.07ms | 2.15ms |
| getMeetingroomReward | 1.61ms | 2.65ms | 2.88ms |

syncData 比 M3 第一刀的 12.45–12.84ms 更快，因为 `user_bytes` 现在少拼一个分区（`dnExt`）且脏分区更少；
迁移只在物化时跑一次（本切片 18 键，单次 <1ms，日志可见）。

### 5. 教训

1. `dnExt` 必须同时从 `user_bytes` 与 delta 两条投影路径跳过；只改一条会在某个端点泄漏（delta 路径独立于全量路径）。
2. redb 是追加写页：被覆盖的旧值字节仍留在库文件里（搜 `legacy-replay-bytes` 还能在旧页找到）。"旧字段已消失"只能靠
   客户端投影与逻辑行为证明，不能靠 grep 库文件；库内验证只适合证明"新值写进去了"。
3. 迁移必须「先写新键、后删旧键」且幂等；顺序反过来中途崩溃会丢上下文，非幂等会每次启动产生 delta。
4. 验证种子必须**注入旧格式键**：真实存档本来没有这些键，直接拿真实存档跑会全绿但什么都没验证。
5. 重启验证要覆盖「读 `dnExt`」路径（`getBattleReplay`）：只验证「不再泄漏」不足以证明隐藏分区真的落了库。
6. 静态表类规则（crisis/recalRune）需要配置 `package`：漏掉时端点报「未知重构符文赛季」，但这种报错看起来像数据问题，
   实际是 `package` 没配导致静态表为空——tmp 配置要照抄正式配置的 `package` 行。

## playerData 清理收官：4 个嵌套 building 扩展字段迁入 dnExt（M3 第三刀）

### 1. 问题

上一刀把顶层/整子树的 18 个扩展键收进 `dnExt` 后，还剩 4 个嵌在 building 房间/干员对象里的字段：
`chars[].lastFavorAddTime`（信赖结算基准）、`rooms.MEETING[].clueReceiveCount`（会客室当日接收计次）、
`rooms.HIRE[].refreshStock`（旧存档刷新次数兼容值）、`rooms.TRAINING[].trainee.maxPoint`（训练时长上限）。
它们在每秒 accrue / 换班热路径上，且藏在对象内部，是"看起来已经清干净、实际还在下发"的典型漏点。

### 2. 改法

| 字段 | 新位置 | 读写点 |
| --- | --- | --- |
| `building.chars[].lastFavorAddTime` | `dnExt.building.favor.<charInstId>` | `accrue_favor` 读旧基准 + 写新基准（`favor_stamp` 快路径删除） |
| `rooms.MEETING[].clueReceiveCount` | `dnExt.clue.receiveCount.<slotId>` | `receive_clue_to_stock`；`ROOM_FIELDS` 9→8 |
| `rooms.HIRE[].refreshStock` | `dnExt.building.hireRefresh.<slotId>` | `refresh_tags` 只在 `refreshCount` 缺失时兜底读；写点只写 `refreshCount` |
| `rooms.TRAINING[].trainee.maxPoint` | `dnExt.building.trainingMaxPoint.<slotId>` | 起训写 ext（trainee 字段 6→5）；`accrue_training` 与 complete 门控读 ext |

迁移仍由 `ext::migrate` 完成：按房间/干员键遍历，逐条 `move_value`（先写 ext、后删旧键），幂等。

### 3. 验证（真实存档种子 + 注入 7 个旧键、冻结 1760000000、端口 8795、快照间隔 1500ms）

| 断言组 | 结果 |
| --- | --- |
| 迁移（8 项） | `keys=7`；首个 syncData 深度扫描 `lastFavorAddTime`/`clueReceiveCount`/`refreshStock` 零命中、无 `dnExt`；MEETING/HIRE/TRAINING 对应字段消失 |
| 信赖（3 项） | 注入 4 个 `lastFavorAddTime=NOW-7200` → `/building/sync` 后 `troop.chars.*.favorPoint` **25570 → 25630（+60/2h）**；sync 无该字段 |
| 线索（4 项） | `receiveClueToStock` 202，receiveStock 23→22；计次写 `dnExt`，playerData 无 `clueReceiveCount` |
| 招募（3 项） | 删掉 `refreshCount`、留 `refreshStock=2` → `refreshTags` 200 且 `refreshCount=1`（证明 ext 兜底生效）；无 `refreshStock` 下发 |
| 训练（3 项） | 注入 `trainee.state=1,maxPoint=3600,lastUpdateTime=NOW-10000` → 一次 tick 后 `state=2` 且 `processPoint=3600`（钉在迁移的 maxPoint，而非 elapsed×speed=16500）；`completeUpgradeSpecialization` 202 成功消费 |
| 重启（7 项） | kill -9 后同目录重启：building 分区与 troop.chars **逐字节一致**（基线 359,991B 的 JSON 子集）、refreshCount/trainee 状态保留、`state.redb` 含 `trainingMaxPoint`、**无第二次迁移日志**（幂等） |
| 泄漏（2 项） | 全程任何响应不含 `dnExt`；旧 3 个字段名零命中 |

### 4. 延迟（release，回环 HTTP，40 次，重启后）

| 端点 | p50 | p95 | max | 响应字节 |
| --- | --- | --- | --- | --- |
| syncData | 8.47ms | 16.54ms | 58.84ms | 1,321,020 B |
| building/sync | 1.99ms | 4.00ms | 7.60ms | 192,077 B |

与迁移前同量级（上一刀 syncData 8.63ms）；信赖基准写入从 building 分区挪到 `dnExt` 后，这些写不再弄脏 building 分区。

### 5. 教训

1. 嵌套字段迁移要同时改「写点、读点、迁移点」三处；漏读点会静默退回默认值（maxPoint 读不到 0 → 训练永不完成，且不报错）。
2. `favor_stamp` 这类 state 层私有快路径在字段搬进 `dnExt` 后不再适用：改为 rules 层 `ext_get/ext_set`（仍然免整分区克隆），
   building/sync 延迟无回归，且顺带消除"每 tick 弄脏 building 分区"的副作用。
3. 验证「迁移后行为」比验证「字段消失」更有价值：maxPoint 的判据是「进度钉在 3600 且转 state=2」，只看字段没了会把读点漏掉的 bug 放过去。
4. 兼容字段只在主字段缺失时才读：`refreshCount` 存在且为 0 时 `or_else` 不会触发，验证兜底分支必须先删掉主字段。
5. complete 类端点会消费训练状态，重启对比的基线要取「操作完成之后」的快照，而不是按操作前的假设断言。
6. 迁移计数 `keys=7` 要覆盖 4 类字段各一条；只看到 >0 就认为迁移成功，会漏掉某一类（例如 MEETING 没有旧键时悄然跳过）。



## 第八十三切片：任务进度引擎（mission 语义对齐）

### 1. 动机与范围

第四十九切片的任务端点只做「按存档 progress 领奖」：进度不会自己推进、每日/每周不重置、领取后不推进同链下一任务。
本切片按 `D:/develop/ref/LocalArknights` 的 `MissionHelper` 语义重写 `crates/dtnext-rules/src/mission.rs`，并接三条链路：
战斗胜利（`battle_finish` / `battle_finish_replay`）、同步刷新（shard `syncData` / `OP_SYNC_DATA` 重放）、领取与兑换端点。

### 2. 验证（真实存档种子 + 内容包 + 冻结 1760000000、端口 8797、快照关闭跑纯 WAL）

| 断言组 | 结果 |
| --- | --- |
| 重置/归一（13） | 注入旧 `dnExt.mission.dailyDay/weeklyWeek` → 首次同步 DAILY/WEEKLY progress 变单条且 value=0、state 2/1（daily_5802 因前置未领仍 1）、点数 0、档位领取标记 0、组标记 0；DN 扩展分区不下发 |
| 战斗推进（14） | main_02-03 三星 100 杀：ap 100→88、state 0→3、completeTimes 1；daily_5801/5806/5808 进度 1/1、1/1、100/100 |
| 领取/幂等（22） | confirmMission → state 3、dailyPoint 1、组标记仍 0、同链 daily_5802 解锁且保留 target=2；重复领取空 items 空 delta；confirmMissionList 领 2 条；autoConfirm 空；main_2 领 4001×1000 |
| 兑换（11） | reward_daily_682（cost 1）→ 4001×500、点数 3→2；683（cost 2）→ 2001×3、点数归 0；重复兑换回显 items 但不再发货 |
| 任务组（9） | guide_g_1 → 组标记 1；multiGroup 领 guide_g_3；重复/未知组空 delta |
| 负例（5） | 未满进度空 items、缺参/坏 JSON 400、无 secret 401、未知任务 200 空 |

### 3. WAL 重放（`snapshot_interval_ms=0`，无快照，纯 WAL 重建）

kill -9 后同目录重启：`recovered shard state ... pending_records=27`、stderr 0；mission/dungeon/status/troop/inventory 五分区
canonical sha 前后一致（`68d45e2ce1088c8b`、`9320df0e0984aa8e`、`758dbae128be16f8`、`0442a3243e74fa0a`、`937576fa82f1ad14`），
重放后 12 项幂等断言全绿（重复领取/兑换/组领取都不再改状态）。

### 4. 延迟（release，回环 HTTP，40 次）

| 端点 | p50 | p95 | max | 响应字节 |
| --- | --- | --- | --- | --- |
| syncData（含任务刷新） | 7.00ms | 11.10ms | 36.04ms | 1,312,537 B |
| autoConfirmMissions | 0.82ms | 2.58ms | 3.58ms | 59 B |
| exchangeMissionRewards | 0.72ms | 2.43ms | 3.62ms | 98 B |
| confirmMission | 0.59ms | 0.91ms | 0.99ms | 59 B |
| confirmMissionGroup | 0.55ms | 0.96ms | 1.02ms | 48 B |

任务刷新只扫存档里的任务桶（O(存档任务数)），不扫 1208 条全表；事件推进按模板扫表（`add_progress` 三次 ×1208 元数据），
在战斗结算里可忽略（battleFinish 本身仍是 dungeon 读改写的大头）。

### 5. 教训

1. 参考实现的「下一任务」是数据里没有的 `NextMissionIds`，只能按「同前缀后缀 +1」推导；推进时必须只处理 state=1 的任务，
   否则会把同一天已经在进行中的任务进度清零。
2. 任务组标记的语义是「组奖励已领」而不是「组内任务已完成」：若在领取单条任务时就置 1，`confirmMissionGroup` 永远拿不到奖励；
   正确做法是组领取置 1、日/周重置清零，单条领取不动它。
3. 历史存档里未完成任务把同一条 `{target,value}` 复制了 29 份（与桶内任务数相同），引擎必须在 refresh 时归一，
   否则 `add_progress` 会重复计入、客户端进度条也画错。
4. 官方存档没有 `lastDailyReset/lastWeeklyReset` 字段，重置时间戳必须落在 `dnExt`（服务端分区、不下发），
   否则会污染 playerData 且客户端可能回写覆盖。
5. 领取 DAILY/WEEKLY 不发直接道具，只发点数，奖励走「当期奖励组 + 点数」兑换——断言 items 非空会误判为失败；
   要看 dailyPoint 与 `missionRewards.rewards[type][rewardId]` 标记。
6. `exchangeMissionRewards` 契约原本只有 delta，已领取时回显 items 无处可放；本切片给响应布局加了 `items`（json），
   生成器与 shard 响应同步改，避免「客户端重试 → 服务端静默空」的循环。

## 第八十四切片：任务自动兑换修正 + 勋章进度引擎（medal 语义对齐）

### 1. 动机与问题

语义审计（`docs/audit/`，判据：内容包 > prts.wiki > 参考实现）发现两处「参考实现简化」带来的偏差：

1. **DAILY/WEEKLY 自动兑换按存档键遍历**，而真实存档的档位键属于旧奖励组（`reward_daily_682..691`）。
   当前时间（1760000000，周四）命中 `DailyMissionPeriodInfo` period[9] 的工作日组 `reward_daily_g_66`，
   10 档成本合计 22 点。旧实现过滤后找不到任何「当前组」键 → 当前周期奖励永远不可领。
2. **勋章只有领取、没有进度**：内容包 `medal_table.MedalList` 1679 枚、存档 1190 枚，增长类勋章（入职天数/干员数/等级/信赖…）
   全部停在历史值，永不点亮。

### 2. 改动

- `mission.rs`：`period_rewards_for_group`（当前组全档位、SortIndex 升序）+ `confirm_one` 表驱动逐层兑换（已领跳过、点数不足 break）；
  `weekly_reward_group` 重叠窗口取 BeginTime 最大；`daily_reward_group` 星期按本地时区（+8h）；`PeriodRewardDef.id` 保留档位键。
- 新建 `medal_progress.rs`：11 类模板族回算 + 无模板集齐章按 `PreMedalIdList` 点亮；进度只增不减、按目标位夹取；
  一轮共享存档快照（干员列表 / 已完成任务集合 / 信赖百分比缓存）。
- `dtnext-shard`：`syncData` 与 `OP_SYNC_DATA` 重放在 mission 刷新后调 `refresh_medals`（失败只 warn）。

### 3. 验证（真实存档种子 + 内容包 7b477ef3… + 冻结 1760000000，端口 8801）

| 项 | 结果 |
| --- | --- |
| 断言 | 29 项全 PASS |
| confirm daily_5801 | items 4001×500；`rewards.DAILY.reward_daily_636=1`（非旧键 682）；dailyPoint 0；gold +500 |
| confirm daily_5803（2 点） | 跳过已领 636，领 637（2001×3）；dailyPoint 0 |
| 重复领取 | 200 + 空 items、gold 不变 |
| 勋章变化 | 1190 枚中 11 枚：joingame_06 新达成 fts=NOW；charnum_01/02 夹到 30/60；activity 族进度原样；已达成进度不下降 |
| 纯 WAL 重放 | kill -9 后 `pending_records=10`、stderr 0；medal/mission/status sha `f3b26402500015cb`（142,559B）逐字节一致 |
| 重放后幂等 | 10 项全 PASS（gold、两个档位标记、任务 state、勋章 fts/夹取、二次同步无变化、重复领取空） |

### 4. 延迟（release，回环 HTTP，40 次）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| syncData（含 1190 勋章回算，优化后） | 10.07ms | 13.78ms | 40.01ms |
| syncData（共享快照缺失的第一版） | 93.88ms | 111.74ms | 117.30ms |
| confirmMission | 0.58ms | 1.50ms | 2.48ms |

第一版每枚勋章都重扫 `troop.chars`（317 条）与 552 条任务（`MissionCompleteSome` 查 claimed 集合），
1190 枚 × O(干员/任务) 把 syncData 从 7ms 拉到 94ms；改成一轮一份快照后回到 10ms。

### 5. 教训

1. **自动兑换必须按内容包当前组遍历**，不能按存档已有键——旧组的键会让新周期永久无法领奖，而且不报错。
2. 重叠时间窗（周常 WeeklyRewards）要取 BeginTime 最大的一组，按字典序取最小会命中历史组。
3. 可回算的进度必须**只增不减**：我们只覆盖部分模板，回算值低于存档时若直接覆盖，客户端会看到历史进度倒扣。
4. 目标位（val[0][1]）优先沿用存档值，并按存档目标夹取进度（真实存档有 66/30 这类超目标历史值）。
5. 勋章回算是热路径（每次 syncData）：先取一份存档快照再循环，别在每枚勋章里读 troop.chars / 扫任务桶。
6. `MissionCompleteSome` 的 UnlockParam[1] 才是目标数量，UnlockParam[0] 的分号列表只是可选任务集合。

## 第八十五切片：解锁链 / 回放标记 / 重建符文战报校验

### 1. 改动

- `StandardBattleStage.unlock_conditions`：解析内容包 `StageData.UnlockCondition`（`{StageId, CompleteState}` 列表），
  `battle_start` 开战前校验 `dungeon.stages[dep].state >= CompleteState`，不满足回 `result:1`（不扣理智、不写凭证）。
- `write_replay`：保存回放同时写官方字段 `dungeon.stages[id].hasBattleReplay=1`（WAL 重放同路径）。
- `recal_rune::battle_finish`：必须有可解密战报，缺 data / 解密失败 400 且不消费上下文；通关只看 `completeState==3`。

### 2. 验证（真实存档 + 内容包 + 冻结 1760000000，端口 8803）

| 项 | 结果 |
| --- | --- |
| 断言 | 17 项全 PASS |
| 解锁门 | `main_02-01`（依赖 `tr_11`）、`camp_01`（依赖 `main_01-05`）、`act3break_h01`（依赖 `act3break_12`）按依赖关当前 state 动态得到 0/1 |
| 回放 | 保存后 `hasBattleReplay=1`，`getBattleReplay` 原样取回 `replay-test-payload` |
| 重建符文 | 空 data 400、坏 hex 400、合法战报 state=1/score=5、上下文消费后 sync 无残留 |
| 纯 WAL 重放 | kill -9 后 `pending_records=13`、stderr 0；dungeon/recalRune/status/mission sha `ca203d1c53f8e8c1`（296,194B）一致 |

### 3. 延迟（release，40 次）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| quest/battleStart（含解锁校验） | 0.72ms | 1.28ms | 27.01ms |
| syncData（勋章 + 任务刷新） | 10.59ms | 16.36ms | 30.73ms |

### 4. 教训

1. `UnlockCondition` 是**列表**不是单对象，且读法是 `record.list(...)` + `list.table(i)`；按 `table(name)` 读会一直 None。
2. 官方主线关多数没有解锁条件（顺序由 zone/客户端表达），只按条件列表拦截不会误伤正常推图。
3. 参考实现把「战报解密失败」当通关（简化），这是可刷分的口子；服务端必须要求合法战报。
4. `hasBattleReplay` 是客户端显示回放入口，只存 dnExt 回放体不够。

## 第八十六切片：经济三处 P0 语义修复

### 1. 改动

| 问题 | 修复 |
| --- | --- |
| `templateShop/getGoodList` 把商店币补到购全店总额并写档（免费货币） | 改回只读：返回配置 + `allPriceDict`，`changed=false`、不写档、不发增量 |
| 首充按 `diamondNum×2+plusNum` 发（CS_1 少 1、CS_6 超发） | 首次购买发内容包 `doubleCount`，非首充 `diamondNum+plusNum` |
| 资质凭证区限购永不重置 | 新增 `refresh_monthly_shop`：UTC+8 每月 1 日 04:00 清空 `shop.LS.info`，月份存 `dnExt.shop.lsResetMonth`；syncData 活/重放与买入口都调用 |

### 2. 验证（真实存档 + 冻结 1760000000，端口 8805）

| 项 | 结果 |
| --- | --- |
| 断言 | 26 项全 PASS |
| 模板商店 | `getGoodList` 不写 `tshop`、`coin` 保持 100、`allPriceDict.maxPrice=2141`、`nextSyncTime=-1` |
| 首充 | CS_1 首购 4→7（+3=`doubleCount`）、再购 +1（`diamondNum`）→8 |
| 月重置 | 开局 `shop.LS.info` 清空；买 1+2 次后 count=3、`lggShard 1733→1709`；重复 sync 不再清空 |
| 纯 WAL | `snapshot_interval_ms=0`，kill -9 后 `pending_records=3`、stderr 0；重启 `androidDiamond=7 / lggShard=1725 / LS.info count=1 / coin=100` |

### 3. 延迟（release）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| syncData（含月重置检查） | 15.59ms | 22.54ms | 46.29ms |
| templateShop/getGoodList | 0.96ms | 1.84ms | 2.81ms |
| shop/buyLowGood | 0.51ms | 0.67ms | 0.70ms |
| pay/confirmOrder | 0.90ms | 1.05ms | 1.09ms |

### 4. 教训

1. 参考实现里带「私服便利」注释的补币/白送逻辑要当 bug 处理，官方读端点不写档。
2. 首充倍率必须读 `doubleCount`（官方 6 元档是 3 颗不是 2 颗），记账键要剥 `_r<版本>` 否则换版本重复首充。
3. 周期重置的「月份」要按本地 04:00 边界算并落 dnExt，否则重放会二次清空或永远不重置。
4. 重置入口要同时覆盖 syncData 与写端点，且两处调同一个幂等函数，WAL 重放才能逐值一致。

## 第八十七切片：寻访井参数（gacha/getFreeChar 读 LimitParam）

### 1. 动机与判据

`docs/audit/economy.md` P0 第 4 条：`claim_free_char` 把「井」（限定池免费六星）门槛硬编码 300、目标取 UP 列表第一个。
后果：内容包里 `hasFreeChar=false` 的老限定池也会发限定六星（多送），且目标干员可能不是当期限定。
判据 = 内容包卡池自带 `LimitParam`（官方客户端字段），PRTS 限定池公告（300 抽领取当期限定）作为交叉验证。

### 2. 动态 JSON 解码（hg__internal__JObject）

卡池客户端的 `LimitParam`/`LinkageParam`/`DynMeta` 在 schema 里只有 `Base64: string`；值不是文本 JSON，而是自定义二进制：
u32 总长 + 若干 `(tag, key\0, value)`，tag `0x08`=bool(1B)、`0x12`=int64(8B LE)、`0x02`=string(u32 长度含 NUL)、
`0x03`=map、`0x04`=list。解码实测：

| 池 | LimitParam | 含义 |
| --- | --- | --- |
| LIMITED_14..47 | `hasFreeChar=false, freeCount=0` | 无井 |
| LIMITED_50_0_1 | `hasFreeChar=true, freeCount=300, limitedCharId=char_1035_wisdel` | 300 抽领当期六星 |
| LIMITED_53_0_1 | 同上，`char_4058_pepe` | |
| LIMITED_58_0_1 | 同上，`char_2026_yu` | |

`LinkageParam`：老联动池 `guaranteeTarget6Count=120`；LIMITED_74/77 另有 `loopTarget6Count=120 + guaranteeTarget6Char`。
`DynMeta`：CLASSIC 池 `main6RarityCharId/sub6RarityCharId/rare5CharList`；ATTAIN 池 `attainRare6Num/attainRare6CharList`；
FESCLASSIC/SPECIAL/RETURN 池 `rarityPickCharDict`（tag 0x03 map）。

### 3. 实现

- `gacha.rs`：`base64_decode` / `decode_dynamic_json` / `dynamic_map` / `map_i64` / `map_bool` / `map_str`；
  `PoolInfo` 扩 10 个字段（`has_free_char/free_count/limited_char_id/linkage_rule_id/guarantee_target_6_count/loop_target_6_count/
  guarantee_target_6_char/main_6_rarity_char_id/sub_6_rarity_char_id/attain_rare_6_num`），`load` 时对 GachaPoolClient 逐池解码填充。
- `claim_free_char`：仅 `LIMITED` + `hasFreeChar` + `freeCount>0` 才发井；门槛 `freeCount`；目标优先 `limitedCharId`（`char_exists` 校验），
  缺省回退 `up_list(SIX_STAR).first()`；`recruitedFreeChar` 幂等、`LMTGS_COIN_*` 额外奖励保持原样。

### 4. 验证（真实存档 + 冻结 1760000000，端口 8807）

| 分组 | 断言 |
| --- | --- |
| 种子 | pepe / yu 均未拥有；47 池 `poolCnt=300` 但无井 |
| 老池 47 | `getFreeChar` → result 1（不因堆到 300 就送） |
| 新池 53 | result 0 → pepe 入队；items 含 1×4004 高级凭证 + LMTGS_COIN_5301；`recruitedFreeChar=true`；重复领 result 1 |
| 边界 58 | 299 → result 1；`advancedGacha{poolId,useTkt:0}` 单抽 → `poolCnt=300`；领井 result 0 → char_2026_yu 入队 |
| 负例 | 未知池 400、`{"poolId":123}` 400、无 secret 401 |

共 21 项全 PASS。纯 WAL（`snapshot_interval_ms=0`）kill -9 后同日志重启：`pending_records=8`、stderr 0，
`gacha`/`char`/`inventory` 分区 sha `e1930b8bae6459d7`/`d22386c15064d3e5`/`9baa4b19cafb6d27` 前后一致，
两个新干员各 1 实例（重放不重复发奖），11 项幂等断言全绿。

### 5. 延迟（release，node fetch ×40，回环 HTTP）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /account/syncData | 10.44ms | 13.39ms | 56.08ms |
| /gacha/getFreeChar | 0.49ms | 2.47ms | 5.45ms |
| /gacha/advancedGacha | 0.56ms | 1.06ms | 1.40ms |

### 6. 教训

1. 内容包里 `hg__internal__JObject` 是自定义二进制 JSON，不是文本；不认识和文本 JSON 一起 parse 会静默拿到空 map。
2. 新干员入队的响应 items 里没有干员 id（只发 1×4004 高级凭证 + 额外票券），断言入队要看 `syncData.troop.chars`。
3. `/gacha/advancedGacha` 的请求字段是 `{poolId, useTkt, itemId?}`（`useTkt=0` 为合成玉单抽 600），不是 `gachaType`。
4. 领井边界是 `poolCnt >= freeCount`（249→250/299→300 都算），种子要恰好压在门槛下一档才能测出边界。
5. 领井会消费 `recruitedFreeChar`，同一个种子不能重跑两组断言；每轮验证前必须 `-Clean` 重启换回种子。

## 第八十八切片：房间基础效率读内容包 BasicSpeedBuff

### 1. 动机与判据

`docs/audit/building.md` DEV-1：`room_speed.rs` 把房间基础效率硬编码为 MANUFACTURE/TRADING `+0.03`、
POWER/HIRE/TRAINING `+0.05`。官方的系数在内容包 `building_data` 的房间 bean 上：
`ManufactData/BasicSpeedBuff=0.01`、`TradingData=0.01`、`PowerData/HireData/TrainingData/MeetingData=0.05`。

### 2. 语义：哪些房间按人数乘

把基础系数临时置 0 后跑真实存档（技能和 = 投影结果），再与官方下发值对比：

| 房间 | 在岗 | 技能和（base=0 实测） | 官方 buff | 差值 | 结论 |
| --- | --- | --- | --- | --- | --- |
| TRADING slot_14 | 3 | 0.90 | 0.93 | 0.03 | 3 × 0.01（按人数） |
| TRADING slot_24 | 3 | 0.75 | 0.78 | 0.03 | 3 × 0.01 |
| MANUFACTURE slot_25 | 3 | 0.75 | 0.78 | 0.03 | 3 × 0.01 |
| POWER slot_26 | 1 | 0.20 | 0.25 | 0.05 | 一次 0.05 |
| HIRE slot_23 | 1 | 0.40 | 0.45 | 0.05 | 一次 0.05 |
| TRAINING slot_13 | 2 | 0.60 | 0.65 | 0.05 | **一次** 0.05（不是 2 × 0.05） |

所以「基础效率 = BasicSpeedBuff × 在岗人数」只对制造/贸易成立；POWER/HIRE/TRAINING 是每间房有在岗时加一次。
审计原文把训练室也按人数乘，会多算 0.05（2 人时 0.70 > 官方 0.65）。参考实现（LocalArknights `powerLaborSpeed`）
也是 `0.05 + Σ技能` 一次。

### 3. 实现

- `ROOM_SPEEDS` 从四元组改为五元组 `(房间, buff 字段, 技能族前缀, 缺省基础, 按人数乘)`：制造/贸易 `0.01, true`，
  POWER/HIRE/TRAINING `0.05, false`。
- 新增 `room_bean(room)` 与 `basic_speed_buff(package, room)`：从 `building_data` 根记录取 `ManufactData`/`TradingData`/...，
  读 `BasicSpeedBuff`；缺表/缺字段回退缺省值。
- 计算：`base = if 按人数乘 { basic * members.len() } else { basic }`，`speed = round4(base + 技能和)`；
  原有设施数量类 `sSpeed` 与归零语义不变。

### 4. 验证（真实存档 + 冻结 1760000000，端口 8811）

| 分组 | 断言 |
| --- | --- |
| 既有排班 | 11 个产出房间（制造 3 / 贸易 3 / 发电 3 / 招聘 1 / 训练 1）重算后 speed 不变（0.78/0.93/0.48/0.25/0.20/0.15/0.45/0.65） |
| 制造 1 人 | `assignChar slot_25 [1]` → `buff.speed = 0.01`（旧实现 0.03） |
| 制造 2 人 | `[1,10]` → `0.02` |
| 贸易 1 人 | `slot_24 [1]` → `0.01` |
| 其余房间 | 发电 1 人 `laborSpeed=0.05`、招聘 1 人 `0.05`、训练 2 人 `0.05`（不是 0.10） |
| 复原 | 3 人排班回 0.78 |
| 负例 | 畸形体 400、无 secret 401 |

19 项全 PASS。`snapshot_interval_ms=0` 纯 WAL kill -9 后同日志重启 `pending_records=13`、stderr 0，
排班与速度逐值保留 + 重放后公式仍生效（1 人 0.01 / 3 人 0.78），9 项断言全绿。

### 5. 延迟（release，node fetch ×40）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /building/sync | 1.56ms | 2.76ms | 29.87ms |
| /building/assignChar | 0.87ms | 1.42ms | 1.77ms |

### 6. 教训

1. 审计结论也要对拍：官方公式在不同房间类型上不同（制造/贸易按人数，其余一次），不能一句「乘在岗人数」通吃。
2. 判断「基础系数是否按人数」的干净做法是把系数置 0 跑投影得到技能和，再和官方值作差，差 0.03 还是 0.05 一目了然。
3. 真实存档是回归基线：改公式后既有 11 个房间必须零变化，否则说明技能侧求值也偏了。
4. `/building/sync` 的 delta 是房间对象粒度（整块 buff 下发），断言「速度没变」要比较值而不是「路径不存在」。
5. `assignChar` 换人立即重算速度（0.87ms），不需要等 tick；WAL 只需记录排班载荷，重放走同一投影函数即可逐值一致。

## 第八十九切片：建造上限与制造站容量投影

### 1. 动机

`docs/audit/building.md` DEV-2/DEV-4：`buildRoom` 不校验房型数量上限，`buildRoom`/`upgradeRoom` 不维护
制造站官方字段 `room.capacity`，制造业加速单位 180 秒写死。三者都是「语义对但没接线」的典型。

### 2. 数据来源（内容包实测）

| 字段 | 位置 | 值 |
| --- | --- | --- |
| 房型上限 | `building_data.Rooms[roomId].MaxCount` | CONTROL 1 / POWER 3 / MANUFACTURE 5 / TRADING 5 / DORMITORY 4 / PRIVATE 8 / 其余 1；ELEVATOR/CORRIDOR -1 |
| 制造站容量 | `building_data.ManufactData.Phases[level-1].OutputCapacity` | 24 / 36 / 54 |
| 加速单位 | `building_data.ManufactReduceTimeUnit` | 180 秒/架 |
| 会客室速率 | `MeetingData.Phases[].GatheringSpeed/FriendSlotInc` | 100 / 10,20,35（下一批） |

### 3. 实现要点

- `build_room`：在「未知房型」之后、「解锁条件」之前校验上限；`count_room_id(slots, room_id, Some(当前槽位))`
  排除目标槽位，允许同一槽位原地换建同类型。MaxCount <= 0（电梯/走廊）视为不限。
- `write_manufacture_capacity`：仅对 MANUFACTURE 写 `building.rooms.MANUFACTURE.<slot>.capacity`；
  容器不存在时跳过（不为老存档凭空创建房间容器）。建造写 1 级容量，完成升级写新等级容量，降级写目标等级容量。
- `manufact_reduce_time_unit(package)`：读根记录 `ManufactReduceTimeUnit`，缺失/非正回退 180；
  `accelerate_solution*` 增加参数，分片活路径与 `apply_record` 重放都从同一内容包取值。

### 4. 验证（真实存档 + 冻结 1760000000，端口 8815，快照 0）

| 分组 | 断言 |
| --- | --- |
| 上限拒绝 | 第 2 个控制中枢、第 5 个宿舍、第 6 个制造站均 200 + 空 delta，不扣金币/劳动力，槽位不变 |
| 建造成功 | 第 5 个制造站：`roomId=MANUFACTURE`、`level=1`、`state=1`、delta 内 `capacity=24`；劳动力 225→215、3131 建材 10→9 |
| 容量投影 | 完成建造后 slot_2 容量 24；升级 L2 完成后 36；降级回 24；再升 L3 完成后 54；既有 L3 房间容量 54 不变 |
| 升级中 | 升级 pending 时容量保持 24，完成才刷新（客户端只认完成态） |
| 加速单位 | cost=1 消耗 1 架无人机，`processPoint` +320.4（180×1.78），remain 不变（未满一方案） |
| 负例 | 缺 roomId 400、未知房型空 delta、缺 slotId 400、无 secret 401 |

47 项全 PASS。`snapshot_interval_ms=0` kill -9 后同 WAL 重启 `pending_records=22`、stderr 0，
`building` 分区 sha `9ca45945d7c22b97` 逐字节一致，11 项重放断言全绿。

### 5. 延迟（release，node fetch ×40）

| 端点 | p50 | p95 | max | 响应字节 |
| --- | --- | --- | --- | --- |
| /building/sync | 1.54ms | 3.13ms | 30.24ms | 192,171 |
| /building/buildRoom（上限拒绝） | 0.70ms | 1.39ms | 1.93ms | 48 |
| /building/completeUpgradeRoom | 0.67ms | 1.04ms | 1.14ms | 79 |
| /building/accelerateSolution | 0.54ms | 0.89ms | 0.95ms | 224 |

### 6. 教训

1. 上限校验要用「其他槽位的同类型数」，否则原地换建同类型会被误判成第 N+1 间而拒绝。
2. 容量投影要区分「升级中」与「已完成」：客户端在升级中仍按旧容量显示，完成时才接受新值；
   因此升级路径只在 `completeUpgradeRoom` 写，而不是 `upgradeRoom`。
3. 数据驱动常量要连 WAL 重放一起改：只改活路径会让重放算出不同进度，杀进程后就对不上。
4. 测试种子要检查电力账：真实存档电力余额恰好为 0，直接塞两个制造站会让后续升级全部 PowerShortage；
   腾电力（降级宿舍）比放宽校验更接近官服约束。
5. 建造材料（3131）与劳动力是官方成本，验证必须同时断言「扣了」与「扣多少」，否则空 delta 的拒绝路径会被误判成功。

## 第九十切片：制造/加工配方解锁条件

### 1. 动机

`docs/audit/building.md` DEV-3：`changeManufactureSolution` 用「配方表里存在」代替解锁校验，
内容包的 `RequireRooms`/`RequireStages` 被解析器直接丢弃；加工站虽然早有同类判定，但逻辑私有在
`workshop_synth` 里，两个配方族各写一套迟早会走偏。参考实现 `building/unlocks.ts#isFormulaUnlocked` 给出真实语义：
房间类型的**曾达最高等级** ≥ RoomLevel 且当前该类型房间数 ≥ RoomCount；关卡通关星数 ≥ Rank；降级不回退曾达等级。

### 2. 数据来源（内容包实测）

| 配方族 | 条数 | RequireRooms | RequireStages | 等级分档 |
| --- | --- | --- | --- | --- |
| `ManufactFormulas` | 14 | 每条 1 项，RoomId=4（MANUFACTURE 位标志），RoomCount=1 | 0 | 1 / 2 / 3 |
| `WorkshopFormulas` | 68 | 每条 1 项，RoomId=1024（WORKSHOP 位标志），RoomCount=1 | 0 | 1 / 2 / 3 |

`Weight`（制造 2/3/5）只用于客户端默认配方的加权抽取，服务端不消费；`RequireStages` 在当前内容包里为空集，
但仍按 schema 实现（关卡 `dungeon.stages.<id>.state` ≥ Rank），换包即可生效。

### 3. 实现要点

- 新模块 `crates/dtnext-rules/src/formula_unlock.rs`：`RoomRequirement`/`StageRequirement` 数据结构、
  `room_unlock_snapshot`（一次遍历 roomSlots 聚合 counts/max_levels，并并入 `dnExt.building.maxLevelReached`）、
  `requirements_satisfied`/`requirements_satisfied_with`、两个 `parse_*` 解析函数。
- `ManufactFormula` 增加 `require_rooms`/`require_stages`；`change_manufacture_solution` 在
  「配方存在」之后、「accrue + settle」之前判解锁，失败直接返回（`accepted=false`、空 delta、不结算不切换）。
- `workshop_synth::formula_unlocked` 改调共享实现，删除本地 `room_snapshot`；对外的
  `UnlockRoom`/`UnlockStage` 变成共享类型的别名，签名不变。

### 4. 验证（真实存档 + 冻结 1760000000，端口 8819，快照 0）

| 分组 | 断言 |
| --- | --- |
| 拒绝（L1） | 全体 L1 时切到需 L3 的配方：200 + 空 delta、`formulaId` 仍为 4、`outputSolutionCnt=1` 不结算、`3263` 不入账 |
| 接受并结算 | 切到需 L1 的配方：delta 非空、`formulaId="1"`、已产出结算为 `3003` 2140→2141、remain 3 / process 0 |
| 曾达等级阶梯 | 升 L2 完成后仍拒绝 L3 配方；升 L3 完成后接受；**降回 L1 后仍接受**（dnExt 曾达 3） |
| 加工站 | L1 时 L3 配方 `results:null` + 空 delta；L1 配方成功：`3131` +1、`3112` 1948→1946、龙门币 -800 |
| 负例 | 缺 roomSlotId 400、未知槽位/未知配方空 delta、无 secret 401 |

44 项全 PASS。`snapshot_interval_ms=0` kill -9 后同 WAL 重启 `pending_records=148`、stderr 0，
building/inventory/status sha `f9f5ed6f2fc00b3d` 逐字节一致；重放后 L1 下 L3 配方继续接受，
证明曾达等级（dnExt）也随 WAL 重放。

### 5. 延迟（release，node fetch ×40）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /building/changeManufactureSolution（成功） | 1.30ms | 3.46ms | 35.81ms |
| /building/changeManufactureSolution（解锁拒绝） | 0.91ms | 1.18ms | 2.26ms |
| /building/workshopSynthesis | 1.07ms | 1.42ms | 1.44ms |

### 6. 教训

1. 「曾达等级」必须用服务端扩展字段承载：只读当前等级会让「升到 L3 再降级」的老玩家突然失去高级配方，
   而客户端仍按已解锁显示，两边永久打架。该字段放 dnExt，随 redb/WAL 持久化但永不下发。
2. 解锁校验要放在结算之前：参考实现先判后动，否则一次被拒的换配方请求会把已产出结算掉，
   等于用非法请求白拿一轮产物。
3. 两族配方共用一份判定：加工站原本已实现，直接抽公共模块既能复用又能在审计时一眼对照，避免两套语义漂移。
4. 测试种子必须降满级房间才能覆盖拒绝路径：真实存档三台制造站都是 L3，直接跑只会全绿通过，
   拒绝分支永远测不到。
5. 验证「曾达等级」要设计「升满再降回」的序列 + 重启重放两步：只看升到 L3 后的接受无法区分是读当前等级还是读历史等级。


## 第九十一切片：会客室线索搜集速度与定时产出

### 1. 动机

`docs/audit/building.md` DEV-7：会客室线索固定每日 1 条，等级/干员/宿舍氛围/后勤技能都不参与；
`getDailyClue` 写入的 `room.dailyReward` 也永不清空。真实存档 `dailyReward=null` 且有 8 张自有线索，
是「官方每日边界会重置」的直接证据。

### 2. 口径与数据

| 项 | 来源 | 值 |
| --- | --- | --- |
| 单份耗时 | `CLUE_BASE_SECONDS`（PRTS/参考实现） | 72000 秒（20 小时） |
| 进度刻度 | `building_data.MeetingData.Phases[0].GatheringSpeed` | 100 |
| 等级基础效率 | `MEETING_PHASE_EFFICIENCY`（PRTS） | 107% / 109% / 111%（Lv1/2/3） |
| 宿舍氛围 | PRTS | 总氛围 ≥2000/≥3000/≥4000 → +5/10/15% |
| 在岗干员 | PRTS | 4/5/6★ +2/4/5%；精一/精二 +8/16%；非涣散 +5% |
| 后勤技能 | 内容包 buff 描述 | 线索搜集速度提升 X%，同族取最高、按干员加算 |
| 库存上限/产出信用 | `clue_data` | 10 张 / `OutputBasicBonus=20`；回收 `RecycleBonus=5` |

真实存档会客室 `slot_36`：Lv3、在岗 213（6★ 精一）/160（6★ 精二）、宿舍总氛围 20000，
两人各带 25% 会客室技能 → 效率 1.11+0.15+0.18+0.26+0.50 = **2.20**，速度 **220**，阈值 **7,200,000** 点。

### 3. 实现

- `clue.rs` 新增 `meeting_speed` / `accrue_meeting` / `MeetingSpeed` / `MeetingAccrual`；
  基建 tick 调用 `accrue_meeting`（在 `accrue_training` 之后），活路径与 WAL 重放同源。
- 满库滞留：`while process >= threshold` 时若库存已满则 `process = threshold` 并停止，腾位后下一 tick 立即入库。
- 每日边界：`dnExt.clue.day` 记录 UTC+8 本地日序号，跨日把 `dailyReward` 置 null；`getDailyClue` 先落边界再判已领/空房/满库。
- 确定性产出：`make_clue` 的阵营/编号/序列均由 `(uid, now, salt=库存数)` 派生，重放逐字一致。
- 勋章：`medal_progress::char_rarity` 改读整数枚举 `Rarity`（TIER_1=0…TIER_6=5），与 `UnlockParam` 阈值同为 0 基。

### 4. 验证（真实存档种子 + 冻结 1760000000 + 端口 8821 + snapshot 0）

| 段 | 断言 | 结果 |
| --- | --- | --- |
| A 首次 tick | 陈旧 speed 0 → 220；满库进度 6,408,000+3600×220 → 夹到 7,200,000；不产第 11 份；赃 dailyReward 清空；信用 58 不变 | 15/15 |
| B 重启后操作 | 删 1 张（回收 +5）→ tick 立即产出、进度归零、+20 信用、`hasClues=1`；满库领取被拒；腾位后领取成功 +20、`dailyReward` 变对象；重复领取空增量 | 23/23 |
| C 再重启 | 纯 WAL 重建后 speed/进度/库存/信用/每日线索逐值一致；空闲 tick 不产出；重复领取仍空增量；dnExt 不下发 | 11/11 |

- kill -9 三次同日志重启（`snapshot_interval_ms=0`）：`pending_records` 3 → 15，stderr 0，恢复后状态逐值一致。
- `cargo build --workspace --all-targets` 0 warning；`scripts/contract.ps1 -Check` = 310 端点 / 309 覆盖。

### 5. 延迟（release，node fetch ×40）

| 端点 | p50 | p95 | max | 响应 |
| --- | --- | --- | --- | --- |
| /account/syncData | 16.66ms | 24.10ms | 24.26ms | 1,312,931B |
| /building/sync | 2.72ms | 5.21ms | 6.56ms | 191,838B |
| /building/getDailyClue | 0.96ms | 1.73ms | 2.29ms | 48B |

### 6. 教训

1. 「每日重置」要有独立边界标记：只靠存档字段无法判断今天是否已领，旧实现把 `dailyReward` 当永久标记，
   玩家第一次领完后再也拿不到每日线索；真实存档的 `null` 就是反证。
2. `building_ticked_ts` 按秒去重会让同一秒内的第二次 `/building/sync` 不 tick：验证「腾位后立即入库」必须重启进程
   （新 Worker 的 tick 时间戳归零），或用不同秒的时钟；官服按真实时间推进不受影响。
3. 产出必须可复现：线索 id/阵营用 `(uid, now, 库存数)` 派生而不是随机数，否则 WAL 重放会生成不同线索、delta 对不上。
4. 进度单位先对齐再实现：阈值 = 72000 × 100（GatheringSpeed），速度 = 100 × 效率（2.20 → 220）；
   若把效率当小数直接乘，会差 100 倍。
5. 先看内容包再信审计：`MeetingData.Phases` 的 `GatheringSpeed` 全是 100，等级效率 107/109/111% 不在内容包里，
   来自 PRTS/参考实现；把两者混为一谈会算不出真实速率。

## 第九十二切片：关卡解锁条件与解锁链（battle 语义对齐）

### 1. 动机与口径辨别

- 审计 `docs/audit/battle.md` DEV-1：`battleStart` 的 `StageData.UnlockCondition` 校验用枚举原值当 state 下限，
  `battleFinish` 的 `unlockStages` 恒空。
- 内容包：`UnlockCondition[] = {StageId, CompleteState(enum enum__Torappu_PlayerBattleRank)}`，
  枚举 FAIL=1 / PASS=2 / COMPLETE=3；存档 `dungeon.stages[].state` 同尺度（1 失败过 / 2 二星 / 3 三星）。
- PRTS 佐证（https://prts.wiki/w/1-2 ）：1-2 的解锁条件写作「2星通关 1-1」，数据里对应 PASS(2) ⇒ 下限 = 枚举值。
- **参考实现是错的**：`kernel/util/stage-unlock.ts#requiredStateOf` 把 PASS→1、COMPLETE→2，
  依据是「官服满配存档 1662/1662 条零违约」；但满配存档的前置关卡 state 全是 3，任何 ≤3 的映射都零违约，
  该验证没有区分度。本仓改为枚举值本身（FAIL/ERR_ZERO 不参与判定）。

### 2. 实现

- `battle.rs`：`UNLOCK_RANK_ENUM` + `required_state`（枚举名 → state 下限，未知枚举名才退数字）；
  `resolve_stage` 解析 `UnlockCondition` 时换算，`battle_start` 的既有拒绝分支直接复用（result 1 + 空 battleId、不扣理智）。
- `UnlockIndex { ids, conditions, dependents }`：首次使用约 18ms 建一次（3658 关、2144 个前置键），
  按内容包指针缓存（单进程单内容包；换包自动重建）。
- `scan_unlock_chain(state, package, anchor_stage, anchor_state)`：只取依赖锚点关卡的候选，
  逐条件判「存档 state ≥ 下限 OR 锚点档位 ≥ 下限」，全过才写默认条目并收集 id；
  `noCostCnt` 按 `#f#`/`hard_`/`tr_` 标记置 0、其余 1。
- `StandardBattleFinishOutcome.unlock_stages`；`battle_finish` 胜利（completeState 2/3）在关卡条目写回后调用，
  `battle_finish_replay` 同位置复算（WAL 确定性）。`/quest/finishStoryStage` 锚点 state=3。
- shard 把 `unlockStages` 接进 campaignV2 / quest / charBuild addon / rune / vecBreak 进攻五条标准结算响应。

### 3. 验证（真实存档种子 + 冻结 1760000000 + 端口 8825 + snapshot 0）

| 段 | 断言 | 结果 |
| --- | --- | --- |
| A 干净种子 | 未解锁关开战被拒（result 1/空 battleId/不扣理智/不写 startTimes）；PASS=2 口径（`main_01-02` 在 `main_01-01.state=1` 时被拒）；三星 `main_01-01` → `unlockStages=["main_01-02"]`、默认条目、关卡数只 +1；campaignV2 二星 `main_02-03` → `unlockStages=["tr_12"]`；重复结算 result 1、坏 data 400、401 | 44/44 |
| B kill -9 后同 WAL 重启 | `pending_records=8`、stderr 0；`dungeon` sha `3885a090cc47a5c9` 逐字节一致（含两条新解锁关卡）；关卡数/两关条目/main_01-01 状态/理智逐值保持 | 6/6 |

- `cargo build --workspace --all-targets` 0 warning；`scripts/contract.ps1 -Check` = 310 端点 / 309 覆盖（契约未变）。

### 4. 延迟（release，node fetch ×40，`main_01-01` 二星反复开局结算，索引已建）

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /quest/battleStart | 0.82ms | 1.87ms | 28.39ms（首次连接） |
| /quest/battleFinish | 4.11ms | 6.08ms | 6.27ms |

### 5. 教训

1. 「官方满配存档零违约」不是映射正确性的证据：所有前置都满级时，任何不超过满级的阈值都零违约；
   要拿**未满级但已解锁**的样例或 PRTS 文案反查。本次靠 PRTS「2星通关」把 PASS 钉死在 2。
2. 参考实现的「同条件双计」（存档命中 + 锚点命中相加，再与条件数相等比较）是隐藏 bug：
   只要条件引用的前置在存档里已达标，`passCondition` 就会超过条件数而永不解锁；本仓改 OR。
3. 解锁链不能从「全部无条件关卡」播种：内容包里 203 个活动玩法关卡没有 `UnlockCondition`，
   一次性灌进存档会让未开放内容变成可开战；官方是在活动开放时播种（本仓无播种点，故只从锚点出发）。
4. 索引要缓存但别放静态表参数：`OnceLock` 按内容包指针缓存最省接线；首建 18ms 只发生一次，
   之后每次结算只判锚点的依赖项（本例 1~2 个候选）。
5. WAL 重放必须复算同一扫描：新增条目的写路径与 live 完全同源，重放后 `dungeon` 分区 sha 逐字节一致；
   若把 unlockStages 只写进响应而不落库，delta 与重放会分叉。
6. `StageData.StageType` 在本内容包里全为 null（含 main_*），依赖它的 `mainStageProgress` 推进分支在本仓数据上
   恒不触发；实现前先探针确认字段可用性，避免写死分支。

## 第九十三切片：勋章模板扩展（PassStageSome / CampaignsComplete / CharStoryUnlock / UnlockStoryGroup）

### 动机

`medal_progress.rs` 自第八十四切片起只有 9 个「计数型」模板（等级、登录天数、干员数、潜能、技能专精、信赖、任务、集齐章），
而内容包勋章表 1679 枚、模板约 150 种，最大的四族完全没有推进逻辑。本轮补齐这四族，并顺手修掉两处进度语义错误。

### 方法与语义（先对拍、后写码）

把 `medal_data.MedalList` 整表导出成 JSON，再用 Node 与真实存档 1190 枚勋章（694 枚 `fts>0`）逐枚对拍，用存档当 oracle：

| 模板 | 枚数 | 参数 | 进度来源 | 对拍 |
| --- | --- | --- | --- | --- |
| `PassStageSome` | 205 | `[要求 state, 分号列表/id, 目标数]` | `dungeon.stages[id].state >= state` 计数 | 112/143 一致 |
| `CampaignsComplete` | 37 | `[剿灭图 id]` | `campaignsV2.instances[id].maxKills >= 400` | 37/37 一致 |
| `CharStoryUnlock` | 396 | `[干员 id, 密录组 id]` | `troop.addon.<char>.story.<story>.fts > 0` | 310/310 一致 |
| `UnlockStoryGroup` | 21 | `[剧情组 id]` | `storyreview.groups[g].stories` 条数 | 17/17 一致 |

三个容易踩的点：① `main_00-01#f#` 这类带 `#f#` 的字符串是 stage_table 里**真实存在的独立关卡 id**，不能当后缀剥掉；
② 官方 `val` 允许超过目标位（存档里有 `[[66,30]]`），旧实现的 `.min(target)` 会把它压成 `30/30`；
③ 已达成（`fts>0`）的勋章 `val` 是冻结的，任何回算都不该覆盖它。因此主循环改成「`fts>0` 先跳过」+「进度只增不减且不夹」，
`Flag` 模板只写 `fts`（`val` 保持官方形态 `[]`）。

### 验证

真实存档 + 冻结 1760000000、`snapshot_interval_ms=0`、release 二进制：

| 断言组 | 结果 |
| --- | --- |
| 种子 A（纯真实存档）：变化 15 处、新达成 12 枚、推进 3 枚；已达成勋章零改动、进度不下降、二次同步无 medal 增量 | PASS |
| 种子 B（回退 5 枚勋章）：`camp_permanent_01`/`story_kroos_1` 只点 `fts` 且 `val` 保持 `[]`；`activity_7mini_01` `[[6,6]]`；`stage_normal_12` `[[1,1]]`；`hidden_13mini_01` 组内 0/6 不误判 | PASS |
| WAL：kill -9 后同日志重启 `pending_records=3`、stderr 0 字节，`medal` 分区 canonical sha `298e5567111153d5…`（110,124B）逐字节一致，重放后二次同步无 medal 增量 | PASS |

延迟（release、回环 HTTP、40 次）：`/account/syncData` p50 24.25 / p95 32.70 / max 35.57ms（响应 1,312,151B）；
第八十一切片同口径是 16.66/24.10ms，多出的约 8ms 就是勋章回算（四个新模板 + 惰性索引）的固定成本，已记入取舍。

### 教训

- **真实存档是最好的语义 oracle**：内容包只给参数和模板名，语义（比如「`CampaignsComplete` 官方 `val` 是空的」）只能靠对拍反推。
- **对拍要先看「无法回算」的那部分**：11 枚活动章官方有 `fts` 但存档没有活动关卡记录，20 枚 `PassStageSome` 因此对不上——这不是语义错，是数据缺失。
- **进度语义有两处官方约定容易写错**：可以超过目标位、达成后冻结；两者都会让「回算」变成「改动历史」。
- **`storyreview.groups[g].stories` 只存已解锁条目**，所以目标数只能沿用存档 `val[0][1]`，用列表长度当目标会永远 0/0 达成。
- **冷热路径取舍**：勋章回算在 `syncData` 上，四个模板各建一个惰性索引（关卡 1922 条、干员密录 317 人、剧情组 21 个），摊到单次约 8ms；
  相比「每次战斗/任务事件都去推」的实现，回算更简单、也不会漏事件，代价是可观测的固定延迟。

## 第九十四切片：勋章 PassTower 模板（保全派驻通关 / 应急 / 隐藏章）

### 动机与数据

第九十三切片后勋章引擎覆盖 13 个模板，但 59 枚 `PassTower`（保全派驻）仍然不动。这次先看内容包：
`climb_tower_table.towers[towerId]` 有 `MedalId` / `HardModeMedalId` / `HiddenMedalId` 三个字段，等于官方把「哪座塔对应哪枚章」写死在表里，
`UnlockParam = [塔 id, 类别, 困难标记]` 只是冗余索引（类别 1 = 隐藏章）。所以完全按数据驱动实现，不猜参数。

### 语义

| 勋章 | 参数 | 进度来源 |
| --- | --- | --- |
| 普通通关章 `medal_tower_complete_*` | `[tower, 0, 0]` | `tower.outer.towers[id].best >= Levels 长度` |
| 应急通关章 `medal_hardtower_complete_*` | `[tower, 0, 1]` | `hardBest >= HardLevels 长度` |
| 隐藏章 `medal_hidden_tower_*` | `[tower, 1, 0]` | 「整局没有失败」标记 `dnExt.tower.noMistake.<towerId>` |

真实存档 15 座塔对拍：`best=6`（层数 6）的 8 座全部有普通通关章，`best<6` 的三座都没有；隐藏章与普通章独立
（塔 05/08/11/13/14/16 有隐藏章，15/17 没有），说明隐藏条件是另一维度的「零失误」，不是「通关」的别名。

隐藏条件在官方存档里没有持久位（`tower.outer.towers` 只有 best/reward/unlockHard/hardBest），所以本仓在塔结算路径维护：
`createGame` 清零 `dnExt.tower.runFailures`，`battleFinish` 失败 +1，通关最后一层且计数为 0 时写 `dnExt.tower.noMistake.<towerId>=1`；
勋章引擎只读该标记（`dnExt` 永不下发客户端，但随 WAL/redb 持久化，重放可确定性复演）。

### 验证

真实存档种子（`tower_n_06`/`tower_n_07` 进度与三枚勋章清零）、冻结 1760000000、`snapshot_interval_ms=0`、release、端口 8841：

| 场景 | 结果 |
| --- | --- |
| 干净通关 `tower_n_06` 全 6 层（含两次招募/层、副神卡、结算） | `best=6`；通关章与隐藏章 `fts>0`、`val=[[1,1]]` |
| `tower_n_07` 先失败一层再通关 | `best=6`；通关章发放，隐藏章 `fts=-1`、`val=[[0,1]]` |
| kill -9 后同 WAL 重启 | `pending_records=57`、stderr 0 字节；两塔进度与四枚勋章状态逐值一致，第二次同步无 `medal` 增量 |

延迟（release、回环 HTTP、40 次）：`/account/syncData` p50 24.37 / p95 34.98 / max 37.02ms（第九十三切片同口径 24.25/32.70，
`PassTower` 回算只多几次层数表查表，落在噪声内）。

### 教训

- **先翻内容包再写代码**：塔记录里已经有 `HiddenMedalId`，省掉「隐藏章到底是什么条件」的猜谜；勋章参数只是索引。
- **官方存档的缺位就是设计输入**：隐藏条件没有持久位 → 必须由服务端自己记，且要挑不下发客户端的分区（`dnExt`），否则会污染 `syncData`。
- **「零失误」要在对局内计数，而不是通关后回看**：`best` 只说明通关过，失败次数只有结算路径当时才知道；计数必须在 `battleFinish` 落，重放同路径复算。
- **验证要造两类对局**：只有干净通关会漏掉「误发隐藏章」的 bug，先失败一层再通关的对照局才是真正的断言。
- **顺手修正的语义错误不要留到下一片**：`settleGame` 原来应急通关也抬高普通 `best`，与官服「普通/应急分开记」不符，本片一起改掉。

## 第九十五切片：勋章模板二期（限时获得 / 危机合约评价）+ 勋章表全量回算

### 动机与语义（先对拍再写码）

把内容包勋章表导出成 JSON，和真实存档 1190 枚勋章逐枚比对，先确定三个大族的语义再落代码：

| 模板 | 枚数 | 参数 | 进度来源 | 对拍 |
| --- | --- | --- | --- | --- |
| `GotCharsBeforeTime` | 57 | `[干员 id, 截止时间]` | `troop.chars[].gainTime <= 截止时间` | 57/57 |
| `GotItemBeforeTime` | 51 | `[数量, 物品 id, 截止时间]` | `skin.skinTs` / `background.bgs[].unlock` / `avatar.avatar_icon[].ts` | 21/21（有时间的 40 枚里 21 枚已达成；家具 4 枚无时间戳） |
| `CrisisStageScoreSome` | 36 | `[赛季, 关卡(轮换是列表), 类型, 门槛]` | 常驻 `crisis.season.<s>.permanent.point`，轮换 `temporary.point` | 常驻 24/24；轮换 12 枚里 8 枚历史分数已被清空 |

三个容易误判的点：① `GotCharsBeforeTime` 比的是**获得时间**，不是「有没有」——所以同一干员的多个实例要取最早 `gainTime`；
② `GotItemBeforeTime` 的物品 id 混了五类（时装 `char_xx@skin`、背景 `bg_*`、头像 `avatar_*`、家具 `furni_*`、其它道具），
只有前三类在存档里有获得时间；③ 危机「轮换地点」的评价分数在存档里只有当前一份，历史轮换分被清空，不能拿常驻分数顶替。

### 引擎改造

原来只遍历 `medal.medals` 里已有的条目，于是「官方还没写过条目」的勋章永远无法补发。这次改成遍历内容包全部 1679 枚，
但只在**达成**时补建条目（`{id,val:[],fts,rts:-1}`），半程进度不凭空创建——否则真实存档首次同步会多出几十个 0 进度条目。
同时把勋章表解析结果按内容包指针缓存（`MEDAL_DEFS`），避免每次 syncData 逐枚解析 1679 条记录。

### 验证

| 场景 | 结果 |
| --- | --- |
| 种子 A（纯真实存档） | 16 处变化 = 既有 15 处补发 + 集齐章 `medal_stage_complete_02` 补建；补建条目全部已达成；二次/三次同步无 medal 增量 |
| 种子 B（构造触发条件） | 限定干员章、时装章、常驻 S 评价章、轮换 S 评价章全部发放且 `[[1,1]]`；未拥有干员的章、SS 评价章（门槛 16）保持未达成 |
| WAL | kill -9 后同日志重启 `pending_records=49`、stderr 0；`medal` canonical sha `2713515cb19d3dbf…`（1193 枚）逐字节一致，重放后无 medal 增量 |

延迟（release、回环 HTTP、40 次）：`/account/syncData` p50 13.97 / p95 18.87 / max 22.55ms（响应 1,312,499B）。
第九十四切片同口径是 24.37/34.98ms —— 迭代范围变大但解析被缓存后反而更快。

### 教训

- **「只遍历存档已有条目」是个隐性天花板**：官方没写过的条目就永远轮不到，补发能力被存档形状限制；改成全表遍历 + 达成才建条目。
- **对拍时要区分「语义错」与「数据缺」**：轮换危机章 8 枚对不上，是因为历史分数被清空，不是规则错——不要为它编规则。
- **物品获得时间要按品类找字段**：时装在 `skinTs`、背景在 `bgs[].unlock`、头像在 `avatar_icon[].ts`，混在一起会漏掉一半。
- **全表遍历必须配缓存**：1679 条记录逐次解析就是 10ms 级开销；按内容包指针缓存后回算比上一片还快。
- **补建条目只在达成时做**：半程进度凭空创建会污染真实存档（首次同步一次冒出几十个 0 进度勋章）。

## 第九十六切片：任务进度事件总线（经济/基建类日常任务）

### 动机

任务引擎（第八十三切片）只有两个推进来源：`/account/syncData` 的刷新与战斗胜利。日常任务里 24 组
「购买商品 / 公开招募 / 制造产出 / 交付订单 / 加工站合成」模板因此永远停在 0 进度 —— 真实存档里 `daily_5816..5825`
（状态 3 = 参考实现已领）正是这些任务，说明参考实现会按事件推进。

### 实现

| 模板 | 分支口径（参考实现 `mission/templates/`） | 接线点 |
| --- | --- | --- |
| `BuyShopItem` | 0 = LS/HS/ES 计 1；1 = SOCIAL 计 1；3 = SOCIAL 按社交点累计 | `shop_buy::buy_store_good`（普通档位 + PROGRESS 档位） |
| `NormalGacha` / `BoostNormalGacha` | 0 = 公开招募开始 +1 | `recruit::normal_gacha` |
| `ManufactureItem` | 1 = 任意产出按数量；0/2 = 指定物品/物品集合按数量 | shard `settle_manufacture` live + replay |
| `DeliveryOrder` | 0/1 = 交付单数累加 | shard `delivery_order` / `delivery_batch` live + replay |
| `WorkshopSynthesis` | 0 = 指定产物按数量 | `workshop_synth::workshop_synthesis` |

规则层新增 `add_progress_where`（模板 + 谓词过滤，其它条件与 `add_progress` 一致：只推进进行中、已解锁、未满的任务）与
`add_progress_branch`；规则函数是 live 与 WAL 重放共用的，所以进度增量随同一条 WAL 记录确定性复演，无需额外录制。

### 验证（真实存档 + 冻结 1760000000，`snapshot_interval_ms=0` 纯 WAL）

| 段 | 断言 |
| --- | --- |
| 初始 | DAILY 重置后 5816/5817/5821/5822 进行中；5818/5823 因前置未领而锁定 |
| 商店 | `buySocialGood` 碳素 → 5816 = 1/1、社交点 58→8 |
| 招募 | `normalGacha` → 5817 = 1/1、招聘许可 112→111；领 5817 后 5818 解锁，再抽 → 5818 = 1/3 |
| 交付 | `deliveryOrder` → 5822 = 1/1；领 5822 后 5823 解锁；累计 5 单 → 5823 = 5/5 封顶 |
| 制造 | `settleManufacture(["slot_25"])` → 5821 = 1/1 |
| WAL | kill -9 后同日志重启 `pending_records=23`、stderr 0；6 条进度 + 社交点/招聘许可逐值一致，重放后交付不再增长 |

延迟（release，回环 HTTP）：normalGacha p50 2.70 / p95 3.84ms，deliveryOrder 2.76 / 3.57ms，
settleManufacture（无产出早退）0.46 / 0.70ms，syncData 22.46 / 56.50ms。

### 教训

1. **事件型任务必须挂在 live/replay 共用的规则函数上**，否则 WAL 重放会丢掉进度；基建两族不在规则层入口时，要同时改 live 与 replay 两处。
2. **任务链是「领取后解锁」而不是同时开放**：`daily_5818`/`daily_5823` 初始 state=1，直接给它们加进度是无效的（`add_progress` 只推进 state=2）。
3. **信用商店买「招聘许可」会同时加 `status.recruitLicense`**：先买后招募时许可净变化为 0，断言要按净变化写，否则会误判扣费失败。
4. **`deliveryBatchOrder` 拿不到逐单数量**（响应按房间聚合成 map），只能按成功房间数近似累计，已在文档标记。
5. 任务进度是事件累加，不追溯历史动作；真实存档的日常任务状态只能作为语义 oracle（参考实现已推进），不能作为回算来源。
## 第九十七切片：任务进度事件总线（干员养成 / 社交 / 信赖）

第九十六切片只接了经建类五族模板；日常任务里 `UpgradeChar` / `EvolveChar` / `UpgradeSkill` /
`ReceiveSocialPoint` / `GainIntimacy` 仍永远停在 0。本切片把这五族也挂到事件总线上，
接线全部落在 live 与 WAL 重放共用的规则函数，因此重放无需额外录制。

### 语义与接线

| 模板 | 分支口径 | 接线点 |
| --- | --- | --- |
| `UpgradeChar` | 0 = 任意升级 +1；1 = 升级后 `evolvePhase>=Param[2]` 且 `level>=Param[3]` +1 | `char_growth::upgrade_char`（写回等级后复判） |
| `EvolveChar` | 1 = 目标 `evolvePhase>=Param[2]` +1 | `char_growth::evolve_char` |
| `UpgradeSkill` | 0 = 每次 +1；1 = 按目标等级累加 | `char_ops::upgrade_skill` |
| `ReceiveSocialPoint` | 0 = 按点数累加；1 = 每次领取 +1 | `social_ops::receive_social_point`（新增 package 参数） |
| `GainIntimacy` | 0 = 按信赖点数累加 | `battle.rs` 胜利结算 + WAL 重放的出战干员信赖循环 |

### 验证（真实存档 + 冻结 1760000000，`snapshot_interval_ms=0` 纯 WAL，端口 8865）

| 段 | 断言 |
| --- | --- |
| 初始 | DAILY 重置后 5814/5815/5819 进行中（目标 1/1/5），guide_2/guide_28 进行中 |
| 升级 | 1 级干员 + 经验卡 → 5814 = 1/1、干员 level 2 |
| 精英化 | 满级 3★ 精英化 → `guide_28` = 1/1、phase 1 |
| 技能 | 技能 1→2 → `guide_2` = 1/1 |
| 社交 | receiveSocialPoint（2+3）→ 社交点 58→63、5815 = 1/1 |
| 信赖 | `main_00-01` 单人三星 → 5819 = 5/5、关卡 state 3、信赖上升 |
| WAL | kill -9 后同日志重启 `pending_records=13`、stderr 0，五条进度 + 等级/阶段 + 社交点 + 理智逐值一致 |

延迟（release，回环 HTTP ×40）：syncData p50 15.05 / p95 19.82ms、upgradeChar 2.56 / 4.64ms、
upgradeSkill 0.56 / 1.06ms、evolveChar 0.53 / 0.73ms、receiveSocialPoint 0.54 / 0.79ms。

### 教训

1. **`UpgradeChar` 分支 1 必须读升级后的状态**：事件若在写回等级前触发，`level>=Param[3]` 永远差一级。
2. **`GainIntimacy` 的进度单位是信赖点数，不是人数**：按 `favor_gain × 出战人数` 累加才对得上「获得 5 点信赖」的任务。
3. **升阶/升技规则函数的 `package` 是 `Option<&Package>`**：函数内 `let-else` 之后是 `&Package`，事件入口直接收 `&Package` 即可，
   但 `receive_social_point` 原本没有包参数，需改签名并在 shard 的 live/replay 两处同步传包。
4. **事件入口只推进 state=2 的任务**：测试种子要把目标任务置 state=2 且给单条 `progress`（真实存档里日常任务有 29 条重复 progress，会先被归一）。
5. **真实存档只当语义 oracle**：参考实现里这些日常任务已完成，但进度值不可回算，验证必须现造事件。
## 第九十八切片：任务模板二期（CharIntimacy 状态回算 + 八个状态事件模板）

第九十六/九十七切片把十族事件模板接上后，任务表里还有一批「状态类」模板从不推进：`CharIntimacy`（信赖人数）、
`BoostPotential`（潜能等级）、`SquadFormation` / `ChangeSquadName` / `EditBusinessCard` / `SetAssistCharList` /
`SetBuildingAssist` / `SendClue` / `VisitBuilding` / `RecoverCharBaseAp`。本切片补齐：一个状态回算 + 九个事件入口。

### 语义

| 模板 | 口径 | 来源 |
| --- | --- | --- |
| `CharIntimacy` | `Param=[占位,目标人数,信赖百分比阈值]`，统计百分比 ≥ 阈值的干员数与目标人数比较 | 状态回算（`evaluate_value`） |
| `BoostPotential` | 分支 0/1，目标潜力等级 ≥ `Param[2]` | `char_ops::boost_potential` |
| `SquadFormation` / `ChangeSquadName` | 每次成功 +1 | `quest::{squad_formation,change_squad_name}` |
| `EditBusinessCard` | 名片内容真的变化时 +1 | `business_card::edit_name_card` |
| `SetAssistCharList` | 分支 1，每次 +1 | `social_ops::set_assist_char_list` |
| `SetBuildingAssist` | 每次 +1 | `settings::set_building_assist` |
| `SendClue` | 每次手动赠送 +1（`sendClueAuto` 不计） | `clue::send_clue` |
| `VisitBuilding` | 入口无条件 +1（不看访客信用是否达上限） | `meeting_board::visit_building` |
| `RecoverCharBaseAp` | 按恢复的心情点数累加 | `building::tick` 的 `accrue_passive` |

信赖百分比换算：`favor_table` 的 `FavorFrames` 给出各档 `FavorPoint` 与 `Percent`，向下取最近档得到 0-200；
`MaxFavor` 缺省 25570 直接对应 200%。这样真实存档里 317 名干员的百分比可以在首同步一次算出来。

### 验证（真实存档 + 冻结 1760000000，`snapshot_interval_ms=0` 纯 WAL，端口 8869）

| 段 | 断言 |
| --- | --- |
| 回算 | 首同步 `guide_12`（CharIntimacy）直接 1/1；`dnExt` 不下发 |
| 编队/改名 | `squadFormation` → guide_3 = 1/1；`changeSquadName` → guide_15 = 1/1、编队名改为 TestSquad |
| 名片/助战 | `editNameCard`（flag 4）→ guide_10 = 1/1；`setAssistCharList` → guide_11 = 1/1 |
| 潜能 | `boostPotential` char13 1→2 → guide_30 = 1/1、potentialRank 2 |
| 线索/副手 | `sendClue` → guide_42 = 1/1；`setBuildingAssist` → guide_22 = 1/1 |
| 访问/心情 | `visitBuilding`（真实好友）→ daily_4829 = 1/1；`building/sync` 恢复 char1 心情 → daily_4826 = 1/1 |
| WAL | kill -9 后同日志重启 `pending_records=19`、stderr 0，八条 GUIDE + 两条 DAILY + 潜能/编队/助战/副手/线索/心情逐值一致 |
| 负例 | 坏 JSON 400、无 secret 401 |

延迟（release，回环 HTTP ×40，p50 / p95 ms）：syncData 14.01 / 15.40、squadFormation 1.61 / 3.46、
changeSquadName 1.53 / 2.39、setAssistCharList 1.45 / 2.25、visitBuilding 1.47 / 1.83、sendClue 0.77 / 1.25、
boostPotential 0.54 / 0.80、setBuildingAssist 0.51 / 0.85、editNameCard 0.53 / 0.79、building/sync 0.45 / 1.58。

### 教训

1. **状态类模板优先回算、事件类才用总线**：`CharIntimacy` 的数据在存档里是可推导的（信赖百分比），回算能在首同步就把真实存档的已完成状态补上；
   事件累加只适合「发生过一次」的语义（编队、改名、访问）。
2. **`sendClueAuto` 不能计入 `SendClue`**：参考实现只统计玩家手动赠送；把自动发送拆成 `send_clue_inner` 才能让两者共用写入逻辑但只对一种触发任务。
3. **`visitBuilding` 的任务计数在入口、信用计数在中后段**：真实好友每日信用有上限，若把任务计数挂在「计入信用」分支，访客信用打满后这条日常就永远做不完。
4. **潜能/编队这类任务没有历史回算的可能**：真实存档里已经完成，我们只能把任务置 state=2 后现造动作验证；种子要清 `dnExt` 和战斗凭证避免脏状态。
5. **社交好友来自 `social_path` 文件而不是玩家存档**：`visitBuilding` 的 net 层会用 `SocialStore::has_friend` 做 fail-closed 校验，
   测试必须预置 `{"players":{"1":{"friends":[{"uid":"2",...}]}}}`，否则请求直接 202 空 delta、规则层根本收不到事件。

## 第九十九切片：战斗任务模板族（mission stage templates）

### 动机

任务事件总线此前只覆盖经济、基建、干员、社交、状态类模板；战斗侧只有 `on_stage_cleared` 的「单关 ID 比较」，
于是 `CompleteStage`（113 条，含分支 2/3/4）、`StageWithAssistChar`（25）、`StageWithReplay`（1）、
`TakeOverReplay`（1）、`CompleteCampaign`（1）、`CostAp`（4）、`StageWithEnemyKill`（49）对应的
SUB/GUIDE/DAILY/SPECIAL_OPERATOR_WEEKLY 任务全部停在 0。参考实现把这些模板挂在战斗结算事件上，
需要把「演习 / 助战 / 代理 / 接管 / 剿灭 / 击杀 / 实扣理智」从 net 一路带进内核并落进凭证。

### 语义（参考 mission/templates/stage.ts + 内容包参数）

| 模板 | 分支/参数 | 推进条件 |
| --- | --- | --- |
| CompleteStage | 0：Param[1] 关卡列表（^ 分隔）、Param[2] 目标 | completeState≥2 且命中列表，每场 +1 |
| CompleteStage | 2：Param[1] 状态阈值、Param[2] 目标 | completeState≥阈值，每场 +1 |
| CompleteStage | 3：Param[1] 目标 | isPractice 且 completeState≥2，每场 +1 |
| CompleteStage | 4：Param[1] 目标 | stageId 含 `#f#` 且 completeState≥3，每场 +1 |
| StageWithAssistChar | Param[2] 目标 | completeState≥2 且 assistFriend 非空 |
| StageWithReplay / TakeOverReplay | Param[1] 目标 | isReplay / 战报 `autoReplayCancelled` |
| CompleteCampaign | Param[1] 目标 | 剿灭关（`camp_`）且 completeState≥2 |
| CostAp | Param[1] 目标 | 开战时按实际扣减的理智累加 |
| StageWithEnemyKill | [0,目标] / [0,关卡列表,目标] | 通关后按单场击杀数取 max(value,kills) |

### 实现

- `mission.rs`：`BattleMissionCtx`（stageId/completeState/kills/isPractice/isReplay/assistFriend/autoReplayCancelled/campaign/completeTimes）
  + `on_battle_finish`（遍历 Missions，只推进 state==2、已解锁、有 progress 的；击杀类走 max）+ `on_cost_ap`；
  `evaluate_value` 的 `CompleteStage` 拆成分支 0 回算（按 completeTimes 累加）、分支 2-4 保持原值；删除旧的 `on_battle_win`。
- `battle.rs`：`BattleStartOptions`（usePracticeTicket/assistFriend/isReplay）替换裸 bool；`battle_start`/`mini_battle_start`/
  `battle_start_replay` 改签名；凭证 `dnExt.battle.pendingBattle` 增 `assistFriend` 与 `isReplay`；`battle_finish` 从凭证与战报
  `battleData.stats` 组装 ctx，complete_state≥2 时派发；**演习分支在早退前也派发**（参考实现的 CompleteStage/
  CompleteStageAnyType 事件不受 isPractice 门控）。
- `shard`：Quest/CampaignV2 开战变体增 `assist_friend`/`is_replay`；WAL payload 同步；重放构造 `FinishReplay` 时读回。
- `net`：`assistFriend`（对象里的 charInstId 或字符串）与 `isReplay` 从请求提取后透传。

### 验证

| 阶段 | 断言 | 结果 |
| --- | --- | --- |
| A 段（35 项） | wk_melee_1 二星 → sub_41/daily_4801/daily_4806 + CostAp 10；main_00-01 三星 → guide_4 + CostAp 16；演习 → guide_8；代理 → guide_16；接管 → guide_19；camp_01 二星 → guide_21；助战 → daily_4813；main_00-01#f# → guide_40；负例 400/401 | 全绿 |
| B 段（21 项） | kill -9 后同日志重启：`pending_records=26`、stderr 0，11 条任务进度 + ap/practiceTicket/gold/exp + 4 个关卡条目逐值一致、二次同步幂等 | 全绿 |

延迟（release，回环 HTTP ×40，p50/p95/max ms）：syncData 17.50 / 22.45 / 66.96（1,312,416B）、
quest/battleStart 2.84 / 5.22 / 5.37、quest/battleFinish 3.05 / 4.68 / 7.26。

### 教训

1. **演习不是「什么都不发生」**：奖励与关卡状态确实跳过，但任务事件（尤其 CompleteStage 分支 3）必须在演习分支派发；
   最初的实现把 `on_battle_finish` 放在演习早退之后，guide_8 永远 0/1。
2. **上下文要三层透传**：assistFriend/isReplay 从 net 请求进 shard 变体、进 WAL payload、进 FinishReplay，
   漏任何一层都会让 live 与重放结果分叉（与第八切片 WAL 教训同源）。
3. **WAL payload 是重放的唯一事实源**：新增的战斗字段必须同时进 start payload 与 finish payload，
   否则重放后的任务进度与 live 不一致，且 sha 对拍只会在重启时才暴露。
4. **`#f#` 是独立关卡 id**：既不是后缀也不是变体别名，ContentPackage 的 StageTable 里单独一条；
   `StageWithEnemyKill` 也用两种参数形状，不能按单一形状解析。
5. **验证种子要逐条按住 progress.target**：日常任务在首同步会重置并重算 target，种子里的 target 必须与内容包一致，
   否则断言会在「值对但 target 不同」处误报。

## 第一百切片：剩余任务模板族（任务事件总线收口）

### 动机

审计后 mission_table 仍有 9 个模板从不推进（DiyComfort 14、HasEquipment 14、BattleWithEnemyKill 10、
UpgradeSpecialization 5、UpgradePlayer 2、AccelerateOrder / StartInfoShare / WorkshopExBonus /
CompleteBreakReward 各 1）。切片九十六~九十九接的是「经济/基建/干员成长/战斗」主线模板，本切片把剩下的
状态类与冷门事件补齐，并顺手修掉一处事件从未派发的问题。

### 语义与实现

| 模板 | 类型 | 语义 |
| --- | --- | --- |
| HasEquipment | 回算 | 精二（evolvePhase>=2）干员身上「稀有度命中 且 装备等级命中」的件数；内容包 Rarity 是 0 基枚举，任务参数 1 基 |
| UpgradePlayer | 回算 | status.level |
| DiyComfort 分支 0 | 事件 | 单次布置舒适度 >= Param[2] 时 +1（target=Param[1]） |
| DiyComfort 分支 1 | 事件 | 累加舒适度（target=Param[1]） |
| UpgradeSpecialization 分支 0 | 事件 | 每次结算 +1 |
| UpgradeSpecialization 分支 1 | 事件 | 结算后等级 >= Param[1] 时 +1 |
| AccelerateOrder / StartInfoShare / WorkshopExBonus / CompleteBreakReward | 事件 | 各 +1 |
| BattleWithEnemyKill | 事件 | Param[1] 关卡列表命中 → 单场击杀取 max（Param[2] 为上限） |

接线点全部是 live/replay 共用的规则函数（因此 WAL 重放天然复演）：`change_diy_solution`、`complete_upgrade_specialization`、
`accelerate_order`、`start_info_share`、`workshop_synthesis`、`break_reward`、`battle_finish` 的击杀上下文。

### 修掉的 bug

加工站的实时路径（shard `workshop_synthesis`）与 `replay_workshop_synthesis` 都直接调
`plan_workshop_synthesis` + `apply_workshop_synthesis`，绕过了 rules 的 `workshop_synthesis` 包装函数，
而切片九十六把 WorkshopSynthesis 事件挂在了包装函数里 —— 所以该事件在实时与重放下都从未派发。
本切片在 shard 两处（实时 + 重放）显式派发 WorkshopSynthesis 与 WorkshopExBonus，并用 WAL 重启验证：
重启前 guide_31/guide_45 的进度在 `pending_records=64` 重放后逐值复现（若重放不派发会归零）。

### 验证（真实存档种子、冻结 1760000000、端口 8891、snapshot_interval_ms=0 纯 WAL）

| 段 | 项数 | 内容 |
| --- | --- | --- |
| A | 20 | 首同步回算（HasEquipment 链头、UpgradePlayer 2 条）、DiyComfort 6 次布置（阈值 5 条 + 累计 7 条 + 链 155/163/171）、情报分享、加速订单、专精 3 次结算、加工站 3132 产物 + 30012 副产物、剿灭击杀链 50/51/52、camp_02、突破奖励 |
| B | 6 | kill -9 后同 WAL 重启：pending_records=64、stderr 0，全部任务进度/回算值逐值保持，再触发事件不越过目标 |
| C | 3 | 换种子做二次专精结算：guide_72 从 1→2（分支 1 的等级门槛）、guide_57/sub_135 各 +1 |

延迟（release，node fetch ×40，ms）：

| 端点 | p50 | p95 | max |
| --- | --- | --- | --- |
| /account/syncData | 11.06 | 12.59 | 17.21 |
| /building/changeDiySolution | 2.27 | 4.21 | 9.12 |
| /building/startInfoShare | 1.97 | 2.65 | 2.76 |
| /building/accelerateOrder | 0.70 | 1.05 | 2.09 |
| /building/workshopSynthesis | 0.88 | 2.10 | 2.23 |
| /building/completeUpgradeSpecialization | 0.55 | 0.89 | 3.64 |

### 教训

1. **事件挂在 rules 包装函数上时，要检查所有执行路径**：shard 为了「先算计划 → 写 WAL → 执行」自己调 plan/apply，
   包装函数在实时路径根本不会被调用；事件必须在 shard 两条路径各自派发一次。
2. **任务链的 pre 是 state==3（已领取）而不是 state==2（进行中）**：验证链式任务（sub_50→51→52、sub_155→163→171）
   必须「打完→confirmMission→同步」推进，不能把所有目标任务一次性置 2，否则除链头外都 locked。
3. **加工站心情消耗是 raw AP（1 点 = 360000）**：配方 ApCost=360000 表示每次 1 点心情；派驻干员心情低于该值时
   计划被钳成 0 次（`results:null`），测试必须给足 building.chars[].ap，否则看不到任何事件。
4. **DIY 舒适度以服务端家具表求和为准**：真实存档房间 comfort=5000，但按存档方案求和只有 4060，阈值 5000 的
   DiyComfort 永远不达成；验证时把方案里的 other/carpet 复制一份抬高舒适度比改阈值更可靠。
5. **专精结算需要材料与 E2**：`upgradeSpecialization` 会校验 `LevelUpCost` 与 `UnlockCond.Phase`，材料不足
   （CannotAfford）或精英阶段不够（NeedElite）都拿不到事件；连续两次结算还要换一名待领取干员（TrainerBusy/NoTrainee）。

## 第一百零一切片：勋章事件计数器（招募 / 制造 / 加工族 / 家具主题 / 活动代币）

勋章表里还有 34 枚「事件累计」类勋章从不推进，官方 playerData 没有对应累计字段，因此本切片在服务端专用分区自建计数器，
并把这批模板接进勋章回算引擎。

### 语义（内容包 + 真实存档对拍）

| 模板 | 枚数 | 进度口径 |
| --- | --- | --- |
| `RecruitCount` | 12 | 公开招募领取次数（目标 30/100/300/…/6000） |
| `BuildingManufactureProductTimes` | 5 | 制造站结算产出的方案份数累加（1/25/100/500/1000） |
| `BuildingRecycleProductCount` | 4 | 回收站产出材料次数（本仓未实现回收站生产） |
| `BuildingGotFurnitureThemeCount` | 5 | 已拥有家具去重 `ThemeId` 数（1/5/10/15/30） |
| `BuildingWorkshopSynthesisGroupByID` | 4 | 加工站 F_EVOLVE 族配方合成次数（1/5/10/20） |
| `ActivityCoinCost` | 45 | 指定活动商店代币消耗量（多为 1800/2400/4000） |

真实存档证据：`medal_player_recruitcount_09 = [[4752,3000]]`（累计 4752 次招募）、`medal_build_manunum_04 = [[517,500]]`、
`medal_activity_22side_03 = [[3903,2400]]`；`medal_build_recycle_*` 四枚在存档中完全不存在（回收站未实现，进度自然不会动）。

### 实现

- `dnExt.medal.counters.<key>`：事件计数器（随 redb/WAL 持久化，永不下发客户端）。
- `dnExt.medal.baseline.<key>`：**冻结基线**，首次见到该键时用「同族勋章 val[0][0] 的最大值」写入，之后只读。
- 钩子（全部在 live/replay 共用的规则函数里，保证重放确定性）：`settle_manufacture`、`apply_workshop_synthesis`（新增 `formula_type` 字段）、
  `finish_normal_gacha`、`template_shop::buy_good` 与 `buy_good_replay`。
- 家具主题：`furniture::FurnitureInfo` 增加 `theme_id`，按存档 `building.furniture` 键去重主题（索引按 package 指针缓存）。

### 验证（真实存档种子 + 冻结 1760000000 + 端口 8901，snapshot_interval_ms=0 纯 WAL）

| 阶段 | 断言 | 关键结果 |
| --- | --- | --- |
| A（25） | 同步回算 + 四类事件 | 招募章基线 4752 且冻结；家具主题 74/1 达成；制造 99 份 → `manunum_01` 99/1、`manunum_02` 99/25 补建；F_EVOLVE 合成 → `workevolve_01` 1/1；买 150 币 → `activity_22side_03` 150/2400、tshop 币 500→350 |
| B（9） | kill -9 后同 WAL 重启 | `pending_records=9`、stderr 0，各值逐值保持，二次同步幂等（不翻倍） |
| C（5） | 换种子（招募章清零） | 计数器从 0 起：领取一次 → 1/30、fts 仍 -1 |
| D（3） | 再 kill -9 重放 | 仍 1/30（不翻倍）、无 dnExt 泄漏 |

延迟（release，回环 HTTP，p50/p95 ms）：syncData 17.16/22.45（1,263,022B）、settleManufacture 0.56/3.01、
workshopSynthesis 2.06/3.12、templateShop/buyGood 0.87/2.07。

### 教训

1. **基线必须冻结进服务端状态**：回算引擎把「基线+计数」写回勋章 val，重启后若再从 val 推导基线，计数会被重复加一次（实测活动代币 150→300）。
2. **已达成勋章不能当计数器样本**：官方达成后冻结 val，招募章 val 停在 4752 而实际招募数远大于此，故基线只在首次冻结、之后只加不推。
3. **家具主题要读 `ThemeId` 而不是主题表**：2918 件家具里 2529 件有主题、共 141 个；真实存档 1424 件去重 74 个主题。
4. **配方类型是两套枚举**：制造侧只有 F_EXP/F_ASC/F_DIAMOND/F_GOLD，加工侧才有 F_EVOLVE，不能混用同一族前缀；`FormulaType` 之前从未被读入结构。
5. **反例数据先查**：`medal_build_recycle_*` 在官服存档里一枚都不存在，说明回收站生产端官方也未落地，本仓同样暂缓（只保留计数器与回算）。

## 第一百零二切片：任务模板 GainTeamChar（势力全员收集）

### 语义与数据

- 参考实现：`GainTeamChar` 分支 0（`Param[0]` 恒 "0" 占位），目标在 `Param[1]`；势力成员由 `mainPower` 的
  nationId/groupId/teamId 命中 `handbook_team_table` 得出，一个干员可属多个势力；获得干员时对全员已收集的势力各 +1。
- 内容包：47 个势力（45 个非空）、1403 名干员中 441 名有归属；任务只有 2 条（`guide_43` param `["0","1"]`、`guide_48` param `["0","3"]`）。
- 真实存档即 oracle：`guide_43` value 1、`guide_48` value 3，而两者 `progress.target` 都是 1 —— 官方该模板 target 不随门槛变化。

### 实现要点

- `mission.rs`：按 package 指针缓存的势力成员索引（`MainPower` 子表 + `SubPower` 列表 + 直接字段），`owned_char_ids` /
  `completed_power_count` / `newly_completed_powers`；回算 `evaluate_value` 与事件 `pub fn on_gain_team_char`。
- `char_grant::grant_char`：`is_new` 为真时派发事件（全仓唯一发干员出口，WAL 重放天然不重复）。
- 写节点：`set_team_char_node`（保留官方 `target:1`，value 夹到 `Param[1]`）；`refresh_mission` 对该模板改用 cap=Param[1]。

### 验证

| 段 | 内容 | 结果 |
| --- | --- | --- |
| A（17） | 裁剪 7 个已完成势力各一人 → completed=0；首同步 0/1；领 aosta → guide_43 1/1、guide_48 1/1(target 1)；重复领取不涨；再领 cgbird → guide_48 2/1、guide_43 封顶；负例 400/401 | 全绿 |
| B（7） | kill -9 后同 WAL 重启 `pending_records=6`、stderr 0；312 干员、进度值、重复领取幂等 | 全绿 |
| oracle（3） | 未裁剪真实存档重置两条任务 → 回算 1/1 与 3/1，与官服存档一致；二次同步幂等 | 全绿 |

延迟（release ×40，p50/p95 ms）：syncData 24.66/32.23（裁剪种子）、40.11/45.59（未裁剪 1.31MB 全量）、
getMetaInfoList 2.51/4.58、listMailBox 2.61/3.13、receiveMail 4.70/5.49。

### 教训

1. **`progress.target` 不一定是真实门槛**：`GainTeamChar` 官方写 `target:1` 而 value 到 3，通用 `set_node` 的
   `value.min(target)` 会把进度永久夹在 1 —— 回算「看起来对」但事件永远推不动，必须先读真实存档确认 shape。
2. **种子裁剪要成对删 dexNav**：只删 `troop.chars` 里的实例会让 `dexNav.character[id].charInstId` 仍指向旧实例，
   发干员走「重复干员」分支（写出 `{potentialRank:1}` 空对象、is_new=false），事件不触发。
3. **事件挂在唯一出口最省心**：`grant_char` 是全仓发干员的唯一路径，挂这里既覆盖邮件/抽卡/招募/兑换，又让 WAL 重放
   因为「干员已存在」自动幂等；若挂在各个调用点，重放时必然重复计数。
4. **回算与事件必须同口径**：回算按「当前已全员收集势力数」、事件按「本次新达成势力数」，两者都以同一成员表为准；
   否则同步一次就会把事件推进的 value 又改回另一个值。
5. **邮件库要先用 `getMetaInfoList` 拿 id**：`listMailBox` 的三个 id 列表都为空时返回空数组（客户端也是先取 meta 再拉详情），
   探针直接空 body 会误判「没有邮件」。

## 第一百零三切片：信用商店每日轮换（信用交易所）

### 动机与语义

- 审计 economy D1：`/shop/getSocialGoodList` 之前直接 clone `data/shop/SocialGoodList.json`，10 件商品的 goodId 前缀是
  `SOCIAL20211106_`（2021-11-06 生成）——当日买完不补、跨日不换，与官方「信用交易所每日 4:00 刷新」不符。
- 官方/参考语义：每日 10 件 = 1 件干员合同（换满 6 信物后为 10 件物资）+ 9 件随机物资；每件当日限购 1 次；
  折扣 -50%/-75% 为主，仅允许特价的物资可出 -95%/-99%；合同价格随**累计信用消费**升档。
- 数据：内容包 `shop_client_table` 只有干员解锁组（`CreditUnlockGroup` 两组，`creditGroup1` 12 条 / `creditGroup2` 6 条，
  字段 `SortId/UnlockNum/CharId`）与展示元数据；商品池在 `data/shop/credit-shop-rows.json`（7 行 × 3..4 个物资）。

### 实现

- 新增 `crates/dtnext-rules/src/credit_shop.rs`：`CreditRows::from_dir`（候选池）、日期种子 `Rng`（字符串哈希 + 线性同余）、
  `social_prefix`/`day_index`（本地时区 04:00 边界）、`refresh_daily`（清 `shop.SOCIAL.info` + 写 `curShopId` + `dnExt.shop.socialDay`）、
  `current_contract`（组序第一个未满 6 信物干员，价格取 `contract_price(累计消费)`）、`normal_goods`（抽选/折扣/排序）、
  `social_good_list`（合同 + 物资 + `charPurchase`/`costSocialPoint`/`creditGroup`）。
- `ShopTables` 增加 `rows` 字段并让 `list_body(Social)` 走动态生成（候选池缺失时退回静态基座）；
  `buySocialGood` 先 `refresh_daily` 再按当天商品校验；干员合同总限购改由 `charPurchase` 判定（`avail = -1` 跳过 info 计数）。
- `syncData` 与 `OP_SYNC_DATA` 重放各加一次 `credit_shop_refresh_daily`。

### 验证（真实存档种子、冻结 1760000000、纯 WAL）

| 阶段 | 断言 | 关键结果 |
| --- | --- | --- |
| A（day 1，端口 8905） | 42 | curShopId=`SOCIAL20251009`、info 清空；10 件 = 1 合同（char_198_blackd/100 信用/剩余 6）+ 9 物资；两次列表逐字节一致；
| | | 折扣与价格自洽且降序；买 1 次 → charPurchase=1、累计消费 100、当日记录 1；再买价格升到 120；普通商品买 2 次第二次 result 1；
| | | 未知商品 result 1、count 0 → 400、无 secret 401；买满 6 个后合同换成 char_187_ccheal（价格按累计消费档位）。 |
| B（kill -9 重启同日） | 9 | `pending_records=11`、stderr 0；余额/信物/累计消费/当日记录逐值保持；同日商品逐 id 与重启前相同；合同剩余 5；当日已买再买 result 1。 |
| C（次日配置重启） | 13 | curShopId=`SOCIAL20251010`、info 清空；信物 6/1 与累计消费保留；10 件 goodId 全部换新且与前一天零重复；跨日再买成功并累加。 |

### 延迟（release，回环 HTTP）

| 端点 | p50 | p95 | max | 响应 |
| --- | --- | --- | --- | --- |
| /account/syncData | 33.76 ms | 45.30 ms | 87.59 ms | 1,311,972 B |
| /shop/getSocialGoodList | 1.05 ms | 2.26 ms | 4.54 ms | 2,196 B |
| /shop/buySocialGood | 1.19 ms | 6.58 ms | 6.72 ms | 322 B |

### 教训

1. **价格依据是累计消费，不是已购个数**：参考实现用「已购信物档位」推导 `unlockNum` 再查 PRTS 价格表，
   会在一买完就把价格顶到下一档（100→140）；官方口径是累计信用消费（0/200/500… → 100/120/140…），
   本仓以存档 `costSocialPoint` 为准，只在缺字段时退回推导——否则种子存档会被推导值污染（实测被推到 4000 → 价格 200）。
2. **限购口径要分清「总量」与「当日」**：合同的总量是 6 个信物（`charPurchase`），`info` 只记当日购买用于展示；
   若用 `info + count > availCount(6-已购)` 校验，同一日第二次购买就会自行把剩余量算小而误拒（实测 count 4 被拒）。
3. **同日确定性必须来自日期种子**：用 `SOCIAL<YYYYMMDD>` 做字符串哈希 + LCG，两次请求/重启后逐字节一致；
   跨日种子变化自然轮换，且不需要存商品快照。用进程内计数器或随机数会导致重启后商品变化、客户端缓存错乱。
4. **读端点不写档，重置挂写入口**：与 LS 月度重置同口径，日序号写 `dnExt.shop.socialDay`，`syncData`/购买入口各跑一次；
   WAL 重放按记录时间戳重算，一致且幂等；列表本身不依赖是否已重置（goodId 带日期前缀，旧记录天然不命中）。
5. **内容包缺商品池时把池放外置文件**：`shop_client_table` 只有解锁组/展示元数据，价格与限购由服务端下发；
   本仓沿用 `data/shop/*.json` 外置表，候选池文件缺失时静默退回静态基座，避免商店整块 500。

## 第一百零四切片：限定商店当期卡池生成（economy D2）

### 动机与数据

- 审计 economy D2：`/shop/getLMTGSGoodList` 下发 2021 年静态夹具 5 件（`LIMITED_23_0_1_*`，代币 `LMTGS_COIN_2301`），
  内容包 `shop_client_table.LimitedShopSchedule`（27 条）未使用 → 当期限定池的寻访数据契约无处可花。
- 内容包只给「池 → 契约」映射（`GachaPoolClient.{GachaRuleType,OpenTime,EndTime,LMTGSID}`），商品清单必须按卡池详情生成：
  `data/gacha/gacha_detail_table.json` 的 `details.<poolId>.upCharInfo.perCharList[{rarityRank,charIdList}]`（rarityRank 0 基，5=六星、4=五星）。
- 27 个 LIMITED 池的窗口彼此不重叠；冻结 1762500000 落在 `LIMITED_67_0_1`（1761951600..1763150399，契约 `LMTGS_COIN_6701`），
  冻结 1760000000 无活跃池。

### 实现

| 文件 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/limited_shop.rs`（新建） | 当期池选择 / UP 清单 / 历史限定六星（全部 LIMITED 池按 open_time 升序去重，最多 4 个）/ 商品生成 / 静态表当期前缀合并 / `find_good` |
| `crates/dtnext-rules/src/gacha.rs` | `GachaTables::limited_pools`（按 open_time 升序）、`current_limited_pool`（窗口内优先，空档回退最近已开放） |
| `crates/dtnext-rules/src/shop.rs` | `list_body` 增 `gacha` 参数，LMTGS 分支走动态清单 |
| `crates/dtnext-rules/src/shop_buy.rs` | `buy_store_good` 增 `gacha` 参数，LMTGS 商品查找走同一份动态清单 |
| `crates/dtnext-shard/src/lib.rs` | 列表/购买/购买重放三处传 `GachaTables` |

### 验证

| 组 | 断言数 | 结果 | 关键值 |
| --- | --- | --- | --- |
| A（当期池 LIMITED_67） | 25 | 全 PASS | 7 件 `LIMITED_67_0_1_1..7`；UP 六星 `char_1045_svash2`/`char_1046_sbell2` 300、UP 五星 `char_4211_snhunt` 75、历史 `char_113_cqbw`/`char_400_weedy`/`char_391_rosmon`/`char_311_mudrok` 300；代币 `LMTGS_COIN_6701`；契约 1000→700→400→100；旧池静态商品被过滤 |
| B（WAL 重放） | 4 | 全 PASS | `pending_records=8`、stderr 0；契约 100、`info` count 3、列表稳定 |
| C（空档回退 LIMITED_64） | 9 | 全 PASS | 7 件 `LIMITED_64_0_1_*`、代币 `LMTGS_COIN_6401`、UP `char_1044_hsgma2`/`char_4202_haruka`、UP 五星 `char_4203_kichi` 75 |

延迟（release，回环 HTTP，40 次，p50/p95/max ms）：getLMTGSGoodList **0.83 / 1.88 / 2.19**（1,767B）、buyLMTGSGood **0.87 / 3.05 / 4.88**（1,039B）。

### 教训

1. **代币余额位置**：`LMTGS_COIN` 属 consumable 型，余额在 `consumable.<coin>.<inst>.count`，塞 `inventory.<coin>` 会「有余额但买不了」（charge 读不到、业务拒绝）。
2. **列表与购买必须同源**：购买若仍查静态表，自动生成的商品永远 `result 1`；两处都走 `limited_list(静态表, gacha, now)`。
3. **静态表要按当期池前缀过滤**：否则旧池商品带旧代币下发，客户端展示但买不了。
4. **窗口空档要有兜底**：卡池数据版本落后/空窗期不能让商店变空（与参考实现一致取「最近已开放」一期），但这是兜底不是官服语义，文档中注明。
5. **WAL 重放要能重建当期池**：购买重放同样经过 `buy_store_good`，重放时传入 `gacha` 静态表即可，无需在 payload 里固化商品清单（池窗口由 `record.ts` 决定）。


## 第一百零五切片：签到月卡订阅奖励 + 改名卡昵称校验（session DEV #4/#5）

### 动机与数据

- 审计 session TOP10 #4：`/user/checkIn` 的 `subscriptionRewards` 恒空（月卡玩家每天少 200 合成玉 + 1 瓶理智顶液）。
  内容包 `checkin_table.MonthlySubItem["mCard_1"]` 的值类型是 `dict<string, list<MonthlyDailyBonusGroup>>`；
  容器类 `clz_Torappu_MonthlyDailyBonusGroup`，字段 `{GroupId,StartTime,EndTime,Items,ImgId,BackId}`（**没有 `Value`**）。
  `mCard_1` 两档：`mCard_1_1`（start 631137600 / end 1651348799，4003×200 + `ap_supply_lt_60`×1）、
  `mCard_1_2`（start 1651348800 / end 4081262400，4003×200 + `ap_supply_lt_80`×1）。
- 审计 session TOP10 #5：`/user/useRenameCard` 先扣卡再绑名、忽略昵称结果码、`result` 恒 0 → 昵称非法也会扣卡并回成功。
- 冻结 1762500000 落在活跃月卡窗口（种子把 `status.monthlySubscriptionStartTime/EndTime` 设为 1762000000/1763000000）；
  真实存档 `consumable.renamingCard` 的实例 `89` 有 1 张卡，无需注入物品。

### 实现

| 文件 | 改动 |
| --- | --- |
| `crates/dtnext-data/src/record.rs` | `List::from_vector(buf, vec_pos, class, schema)`：索引 offset 指向值向量的**长度字段位置**，按 class schema 解元素 |
| `crates/dtnext-data/src/lib.rs` | `Package::record_list(table, field, key)`：containers meta 取 class + indexes.find offset + `List::from_vector` |
| `crates/dtnext-rules/src/checkin.rs` | `subscription_rewards` 改用 `record_list`，遍历档位取 `StartTime<=now<=EndTime`（都不覆盖回退最后一档），`list("Items")` 转 `RewardBundle` |
| `crates/dtnext-rules/src/user_profile.rs` | `use_rename_card`：物品类型白名单（`RENAMING_CARD`/`_2`）→ `evaluate_nick_name`，非 0 直接回 `result` 不写状态；通过后 `use_item` 扣 1 张 + 写 `status.nickName` |
| `crates/dtnext-rules/src/item.rs` | `item_meta` 提升为 `pub(crate)` 供改名卡类型校验复用 |
| `crates/dtnext-shard/src/lib.rs` | 仅注释同步（昵称被拒时 result 非 0 且不消耗改名卡） |

### 验证

| 组 | 断言数 | 结果 | 关键值 |
| --- | --- | --- | --- |
| A（活跃月卡签到） | 9 | 全 PASS | `subscriptionRewards` 2 条（4003×200 + `ap_supply_lt_80`×1，命中 `mCard_1_2` 档）、delta `status.diamondShard`=1570→1770、`consumable.ap_supply_lt_80[""].count=1`、`checkIn.canCheckIn=0`、同日二次两数组空 |
| B（改名卡） | 10 | 全 PASS | 特殊字符→2、超长(17)→1、敏感词 `admin`→3，三者均 delta 无 `nickName` 且卡仍 1；非改名卡物品→400；合法 `result 0` + 卡 0；无卡→400 |
| C（WAL 重放） | 6 | 全 PASS | kill -9 重启 stderr 0；昵称保持、卡仍 0、合成玉与 `ap_supply_lt_80` 未翻倍 |
| D（对照组） | 3 | 全 PASS | 月卡窗口过期（2020 年档）→ `subscriptionRewards` 空、`signInRewards` 仍非空 |

延迟（release，回环 HTTP，40 次，p50/p95）：checkIn **0.54 / 2.61**（92B，同日重复路径）、useRenameCard(非法昵称) **0.46 / 0.61**（59B）。

### 教训

1. **主键索引 offset 指向的是值向量起点，不是记录/字段**：`dict<string, list<T>>` 的 offset 落在向量长度字段位置，
   拿它当 `package.record()` 的 soffset 解会得到垃圾记录（`has("Value")/has("Items")` 全 false），必须新开 `List::from_vector` 路径；
   参考实现 `entry.list("Value")` 是基于错误的 excel 装载假设，不能照抄。
2. **多档数据要按时间窗选档，不能硬编码下标**：`mCard_1` 的「当前档」是 `StartTime<=now<=EndTime` 命中的那一档；
   参考实现固定 `[1]` 在当前数据下碰巧对，换数据版本（新档追加）就会错。
3. **校验失败必须先于任何状态写入**：「先扣卡再校验昵称」这类顺序错误，即使 `result` 回对了，卡也已经扣了；
   改名卡与 `bindNickName` 必须同源判定（同一 `evaluate_nick_name`），且被拒时 delta 必须为空。
4. **物品 id≠类型名**：存档里的改名卡 item id 是 `renamingCard`，类型是 `RENAMING_CARD`；类型白名单要查 `item_table.Items[].ItemType`，
   不能拿请求里的字符串当类型判断。
## 第一百零六切片：保全派驻报酬周期 / 报酬 tally / 扫荡入库（battle DEV #7/#8）

### 动机与数据

- 审计 battle DEV #7：`/tower/battleFinish` 的 `drop` 恒 `[]`、`isNewRecord` 恒 false、`reward` 不回；DEV #8：`/tower/sweepGame`
  只回持有数区间、不把扫荡报酬写库存。参考实现同样未实现（tower-spec R9/R14/R17），语义只能按内容包 + 客户端契约重建。
- `climb_tower_table.DetailConst`（真实 schema 名）：`LowerItemId=mod_update_token_1`、`HigherItemId=mod_update_token_2`、
  `LowerItemLimit=60`、`HigherItemLimit=24`、`SweepCostCount=2`、`SquadMemStartTime`、`CharRecruitTimes=2`；
  赛季 `season_9` 窗口 1755288000..1765828799，周期 = 本月 16 日 04:00（+8）起共 4 期。
- 层报酬在 `climb_tower_table.levels[layerId].DropInfo.DisplayDropInfo`（dict entry：`ItemId`/`Type`/`MinCount`/`MaxCount`，
  `itemId` 可由 `Key` 回退）；`tower_n_07` 六层累计 `mod_update_token_1`=20、`mod_update_token_2`=10，且每层 `MinCount==MaxCount`。
- 冻结 1760000000 落在 season_9 第 2 期：`period_start=1757966400`、`termTs=1760558399`、`cur=2/len=4`、`items 60/24`。

### 实现

| 文件 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/tower.rs` | 周期：`PERIOD_CYCLE_LEN=4`/`PERIOD_REFRESH_DAY=16`/`PERIOD_REFRESH_HOUR=4`/`LOCAL_TZ_OFFSET=8h`、`period_start/period_end/cycles_since`（Hinnant 日期换算）、`ensure_period`（补齐 termTs/items/cur/len，`cur` 4→1 回绕时清 `outer.towers[*].reward`） |
| 同上 | 报酬：`LevelDrop`/`level_drops` 读 `DropInfo.DisplayDropInfo`、`accumulate_level_drops` 累加 `current.reward` 并产出 `TallyDrop{itemId,before,after,max}`、`current_tally` |
| 同上 | 发放：`settle_tally`（内部 `grant`，按本期 `items` 剩余额度截断）、`sweep_tally`（**纯计算**，调用方与周期清理记录一起 `grant`）、`claim_layer_rewards` 去掉 60/24 库存封顶 |
| 同上 | 接线：`create_game/settle_game/layer_reward/season_mission_award/sweep_game` 先 `ensure_period`；新增 `pub fn refresh_period`；`apply_battle_result` 填 `drop/is_new_record/reward` |
| `crates/dtnext-rules/src/lib.rs` | 导出 `refresh_period as tower_refresh_period`、`TallyDrop` |
| `contracts/endpoints.json` | `tower/battleFinish` 响应布局补 `reward`/`offer`/`show`（重新生成契约，签名变 `tower_battle_finish_body(drop,is_new_record,trap,reward,offer,show,delta)`） |
| `crates/dtnext-shard/src/lib.rs` | `tower_battle_finish` 组装 `drop`/`reward` JSON，WAL payload 的 `trap` 改存 `[[id,alias],...]`（原先存对象、重放解析恒空）；`syncData` 与 WAL 重放挂 `tower_refresh_period` |

### 验证

| 组 | 断言数 | 结果 | 关键值 |
| --- | --- | --- | --- |
| A（新档全流程 + WAL 重放） | 111 | 全 PASS | 周期 `termTs=1760558399/items 60/24/cur 2`；六层 drop 累计 `2/0→5/1→8/3→12/5→16/7→20/10`、`isNewRecord` 全 true；settle 库存 389/182→429/202、`period.items` 40/14、`reward[1..6]`、`best=6`、`canSweep`、`hasTowerPass=1`；三次 sweep +20/+10、+20/+4、+0/+0；kill -9 重启 stderr 0、库存/周期/记录保持 |
| B（额度截断） | 8 | 全 PASS | 种子 `items 5/3 + current.reward 20/10` → settle 只发 5/3、items 0/0、tally 清零；二次 settle 无变化 |
| C（周期刷新） | 6 | 全 PASS | 旧 `termTs 1700000000/cur 4` → 重置为 `1760558399/cur 2` 且 `reward[]` 清空（`cur` 不再增大即跨派驻周期，含 4→2 跳期；`best` 保留）；frozen 1755291600（首期）→ `cur=1/termTs 1757966399`、`reward[]` 清空、`best=4` 保留 |

延迟（release，回环 HTTP，40 次，p50/p95）：syncData **22.69 / 25.85**（含周期刷新）、sweepGame **0.54 / 1.14**。  
质量门：`cargo build --workspace --all-targets` 0 warning；`contract.ps1 -Check` 310 endpoints / 348 service codes / 309 covered / 348 type mappings。

### 教训

1. **周期终点用「起点 + 32 天回算」而不是月末算**：`period_end(start)=period_start(start+32d)-1` 自动处理大小月/闰年，
   比手写「下月 16 日 04:00 减 1 秒」少一堆边界分支；`termTs` 存的是秒级时间戳，比较必须用「同一天界」而不是字符串。
2. **tally 的 before/after 是层内累计值，不是库存**：`drop` 三元组描述的是「本局把报酬攒到多少」，
   库存只在 settle/sweep 入库时变；把两者混用会让客户端进度条跳变（客户端按 `drop` 画本局进度）。
3. **发放函数只能有一个 grant 出口**：`sweep_tally` 原先内部 `grant` 又被 `sweep_game` 二次 `grant`，
   表现为「settle 后首次 sweep 库存 +40/+20 但周期只扣 20/10」；修法是把 `sweep_tally` 改成纯计算、与周期清理记录一起由调用方发放。
4. **周期清理记录不占本期额度**：`outer.towers[*].reward[]`（层首通奖幂等标记）与 `items 60/24` 是两套账，
   层首通奖不该被当期 tally 额度封顶，否则「先扫荡后领层奖」会静默少发。
5. **相似函数不能用整段字符串替换**：`settle_tally`/`sweep_tally` 块文本 95% 相同，replace 命中了错误目标（删了 settle 的 grant、sweep 没改）；
   改用函数边界锚点（注释行 + 下一个 `fn`）切片重写才可靠。

## 第一百零七切片：battleStart 开局条件 / 理智保护期 / 战力提示（battle DEF #1/#MISSING-2）

**动机**：审计 battle DEF #1 指出 `/quest/battleStart` 只校验 `unlockCondition` 解锁链，内容包 `stage_table.StageStartConds` 与 `ApProtectZoneInfo` 整块未用；
MISSING-2 指出 `/quest/unlockStageFog` 空操作。前者影响 8-16/14-19 的开局门槛与主线开放期理智，后者需要先确认客户端是否存在可落档字段。

**数据（内容包 `data/pkg/7b477e…` 实测）**：

| 表 | 条数 | 关键字段 |
| --- | --- | --- |
| stage_table.Stages | 3658 | ZoneId、DangerLevel、ApCost、ApFailReturn、PracticeTicketCost、UnlockCondition |
| stage_table.StageStartConds | 4 | RequireChars[{CharId, EvolvePhase}]、ExcludeAssists、IsNotPass |
| stage_table.ApProtectZoneInfo | 6 | TimeRanges[{StartTs, EndTs}]（main_10~main_14、act2mainss_zone1） |
| stage_table.StageFogInfo | 24 | 迷雾展示数据（非玩家状态） |

StageStartConds 4 条（`main_08-16`/`main_14-19`/`easy_14-19`/`tough_14-19`）值完全一致：`requireChars=[{char_002_amiya, EvolvePhase=2}]`、
`excludeAssists=["char_002_amiya"]`、`isNotPass=true`。ApProtectZoneInfo 窗口全部早于冻结 1760000000，保护期验证改用 frozen=1715000000（`main_14` 窗口内）。

**语义与实现**：

| 语义块 | 参考实现（DoctorateTs battle.ts） | 本仓实现（`crates/dtnext-rules/src/battle.rs`） |
| --- | --- | --- |
| 开局条件 | 388-419 只读 requireChars，比 `evolvePhase>=need`，忽略 isNotPass/excludeAssists | `stage_start_cond` + `squad_char_stats`；`IsNotPass` 只在 `dungeon.stages[stage].state<2` 时校验（数据全 true，阿米娅精英化不可逆，已通关必然仍满足） |
| 理智保护期 | 498-571 zone 覆盖 now → `inApProtectPeriod`，`apCharged=0`、`isApProtect=1` | `ap_protect_period` 读 TimeRanges；`ap_protected = noCostFirst || inApProtectPeriod || apCost==0 || usePracticeTicket`；响应回 `isApProtect`/`inApProtectPeriod` |
| 战力提示 | 598-624 按 DangerLevel「精英1/精英2 LV.n」比 evolvePhase/level，只置提示不拒绝 | `StandardBattleStage.danger_level` + `danger_level_number`/`power_score_not_enough`，回 `notifyPowerScoreNotEnoughIfFailed` |
| 失败返还 | 1100-1116 `max(0, min(apFailReturn, charged))` | 保护期 `apCharged=0` ⇒ 实退 0，与参考一致（逻辑未改） |
| unlockStageFog | no-op（quest/routes.ts:231-236） | no-op；CS `UnlockStageFogResponse` 仅继承 `PlayerDeltaResponse` 无字段、`PlayerDungeon` 无迷雾字段，判定由 MISSING 改 OK |

被拒开局条件直接 `return Ok(rejected)`：不扣理智、不写 `pending` 凭证（探针 A7 验证「拒绝后换合格编队仍可开战且只扣一次」）；
WAL payload 已含 `apCharged`，保护期 `apCharged=0` 重放结果一致，无需新增字段。`excludeAssists` 由「编队槽位只引用本玩家 troop.chars、助战走 `assistFriend` 独立字段」天然满足。

**验证（真实存档种子 + 冻结时钟，66 项断言全绿）**：

| 组 | 内容 |
| --- | --- |
| A | 开局条件：`main_08-16` 未通关无阿米娅/E1 → result 1 且 ap 不变；E2 → result 0 扣 21；`main_14-19` E1→1、E2→0 扣 24；已通关 state=3 + E1 → result 0（短路）扣 21；拒绝后重试只扣一次；kill -9 重启 ap/startTimes 保持、stderr 0 |
| B | 无开局条件关卡 `main_01-07` → result 0、notify false、扣 6 |
| C | 保护期 frozen=1715000000：`main_14-01` 不扣理智、isApProtect=1、inApProtectPeriod=true、apFailReturn=21、kill -9 保持；窗口外 1760000000 同关正常扣 21 |
| D | 战力提示：低配 `nblade(30,E0)` → notify true 且 result 0；`Amiya(E2 L60)` → false |

注：四组合计 66 项断言（含请求形状、响应字段与 delta 校验），PERF 段不计入。

**延迟（release，回环 HTTP，40 次）**：battleStart p50 0.50ms / p95 1.04–1.22ms。

**教训**：

1. **条件表可能「数据有、参考实现没读」**：StageStartConds 在参考实现里只用了 requireChars，`isNotPass`/`excludeAssists` 被忽略；按内容包字段名 + 语义推断补全，
   比对照参考实现的简化实现更接近官服（本例两个字段对已通关存档零差异，风险低）。
2. **协议边界要用 CS 证据判定，而不是「实现空就是缺失」**：`unlockStageFog` 的响应类没有任何字段、存档类没有迷雾字段，空 delta 就是正确行为；
   伪造 `dungeon.*Fog*` 反而污染存档并可能与客户端本地状态冲突。
3. **校验放在副作用之前**：开局条件被拒必须在扣理智、写 `pending` 凭证之前返回，否则「先拒后重试」会重复扣费；探针 A7 专门守这条。
4. **不可逆前置条件可以安全短路**：`isNotPass` 只在未通关时校验——阿米娅精英化不可逆，已通关玩家必然仍满足条件，短路不改变任何可观察行为。
5. **文档计数要随手校正**：battle 面从 35/28/4/1/8 变 37/27/4/1/7，`summary.md` 表格、合计与 `audit/README.md` 行必须同步，否则两处口径再次分叉（本是上一轮遗留问题）。

## 第一百零八切片：mission / medal 路由语义（confirmMultiGroup 双字段、活动任务兜底、勋章推送）

**动机**：mission 6 条 + medal 2 条此前属「未覆盖路由」。逐条核对参考实现后发现三条硬缺口：批量领取端点只读 `missionGroupIds`（官服客户端传 `missionIds`）、
`confirmMission` 对不在 `mission_table` 的活动/特勤干员任务直接空返回、勋章领取缺 `medalFinish` 推送（客户端不刷新勋章界面）。

**数据（内容包 `data/pkg/7b477e…` 实测，字段名均为 PascalCase）**：

| 表 | 条数 | 关键字段 |
| --- | --- | --- |
| activity_table.MissionData | 3701 | Id/Type/Template/Rewards/MissionGroup/PeriodicalPoint（`55sideActivity_*`、`1arkhubActivity_*`，均不在 mission_table） |
| special_operator_table.NodeUnlockMissionData | 60 | dict<string, MissionData>，键即任务 id（`t_evolve_1`），条目无 Rewards |
| medal_table.MedalList | 1679 | MedalRewardGroup[{GroupId,SlotId,ItemList}]、PreMedalIdList、Template、UnlockParam |

活动任务样例：`55sideActivity_1/2` → `act55side_token_record` x50、`_3` 额外 `furni_tsarPalace_fireplace_01`、`_4` → token x60 + `furni_tsarPalace_coffeeTable_01`；
`1arkhubActivity_1` → `act1arkhub_token_seal` x50。勋章里带奖励组的极少，`medal_player_recruitcount_03` 的 `default` 组发 `voucher_recruitR5_pick2` x1（t28 VOUCHER_PICK）。

**语义与实现**：

| 语义块 | 参考实现（DoctorateTs） | 本仓实现 |
| --- | --- | --- |
| 批量领取 | `mission-batch.ts:46-58`：先逐条 confirmMission(missionIds)（单条 try/catch），再逐组 confirmMissionGroup；items 只含任务奖励 | `confirm_multi_group_missions` 同序；请求体拆 `mission_ids`+`mission_group_ids`，net/shard/WAL 全链路带上 |
| 活动任务兜底 | `logic.ts:714-758`：ActivityTable.missionData.find → 发 rewards + state=3 + arkhubSyncMissionCoin | `confirm_data_only_mission`：发 Rewards + state=3，含 `act1arkhub_token_seal` 时同步 `activity.ARK_HUB.act1arkhub.coin` 与 `tshop.shop_act1arkhub.coin` |
| 特勤干员任务 | `logic.ts:566-579`：只置 state=3+confirmed，不发奖 | 只置 `mission.missions.SPECIAL_OPERATOR.<id>.state=3` |
| 勋章推送 | `medal.ts:147`：发奖后 pushMessage("medalFinish",{idList:[medalId]}) | `reward_medal` 返回 `MedalRewardOutcome{items,finished}`，shard 在 finished 时写响应 `pushMessage` |
| 判重 | 参考实现用持久化 confirmed（官方结构无此字段） | 继续用 `state=3`（真实存档 1190 枚勋章/数千任务全用 state/rts 表达，行为等价） |

**验证（真实存档种子 + 冻结 1760000000，68 项断言全绿）**：

| 组 | 内容 |
| --- | --- |
| A | 活动任务领 50 token 且 state=3、重复空；`confirmMultiGroupMissionList` 传 missionIds 真领、传 missionGroupIds 组奖励只进 delta、混合请求 items 只含任务奖励；坏 id 不中断好 id；特勤任务 state=3 无奖励；枢纽任务两处 coin 各 +50；勋章 items + medalFinish + rts=now、重复领无推送；setCustomData 写 currentIndex/customs；kill -9 纯 WAL 重放后数值不翻倍、stderr 0 |
| B | 未知任务/未知组/空批量/未知勋章/非数组请求体/坏 secret 的协议边界 |

注：两组合计 68 项断言，PERF 段不计入。

**延迟（release，回环 HTTP，40 次）**：confirmMission p50 0.52 / p95 0.75ms；setCustomData p50 0.40 / p95 0.49ms。

**教训**：

1. **「未覆盖」的路由优先查协议形状，不是先查数值**：这族的真 BUG 是请求字段名（`missionIds` vs `missionGroupIds`），业务逻辑本身早就对；
   参考实现里那句抓包注释（R-1786877191677-0085）比任何数值比对都值钱。
2. **内容包字段名要按 schema 的 PascalCase 读**：`missionData`/`nodeUnlockMissionData` 全 missing，实际是 `MissionData`/`NodeUnlockMissionData`（`clz_Torappu_*` 根类字段）。
3. **兜底发放也必须幂等**：活动任务用 `state=3` 判重，服务端重复确认返回空 items；否则客户端重试会刷活动币。
4. **推送通道与 delta 并列**：`pushMessage` 是响应顶层数组、不是 playerDataDelta 内的键；只有「领取生效」才推，重复领取推空数组。
5. **验证预期要按协议实际形状写**：本轮踩过三处——无推送是 `[]` 而非 undefined、TKT_GACHA 入 `status.gachaTicket` 而非 inventory、
   VOUCHER_PICK 属 consumable（`consumable.<id>[""].count`）；先按物品类型枚举（1 CHAR/3 MATERIAL/9 TKT_GACHA/15 FURN/27 ACTIVITY_ITEM/28 VOUCHER_PICK）核对存放位置再断言。
## 第一百零九切片：任务播种与周期刷新语义（SPECIAL_OPERATOR / 特勤周任务 / DAILY 换组 / WEEKLY 全量 + `status.lastRefreshTs`）

**动机**：切片108 遗留「任务不做登录播种」。参考实现里 `MissionManager.init` 与 `status.refreshTime` 的播种/刷新是登录必做项；旧实现 `reset_periodic`
用自造 dnExt 键 `mission.dailyDay/weeklyWeek` 判跨天/跨周、`reset_bucket` 只重置**已有**条目 → 新号（任务桶为空）不播种、跨天换组后旧组条目残留、
`SPECIAL_OPERATOR` 与 `SPECIAL_OPERATOR_WEEKLY` 桶永远不存在，客户端任务列表为空或停留在旧组。

**数据（内容包 `data/pkg/7b477e…` 实测）**：

| 表 | 条数 | 关键字段/结构 |
| --- | --- | --- |
| mission_table.DailyMissionPeriodInfo | 12 期 | `{StartTime, EndTime, PeriodList[{Period[星期], MissionGroupId, RewardGroupId}]}`；冻结 1760000000 落在 1754337600..1769284799 → `daily_g_66`/`reward_daily_g_66`（周末 `daily_g_67`） |
| mission_table.Missions | 1208 | 按 Type：MAIN 94 / DAILY 696 / WEEKLY 32 / GUIDE 72 / SUB 274 / RETRO 34 / SPECIAL_OPERATOR_WEEKLY 6 |
| mission_table.MissionGroups | — | `daily_g_66` 29 条（`daily_6601..6629`，13 条链）、`weekly_g_7` 32 条（13 条链：701→706、707、708→712、713、714、715、716→717、718→719、720→722、723→724、725→728、729→731、732） |
| mission_table.SoCharMissionGroupInfo | 2 组 | `soWeekTask_g_1` 1752566400..1783886399 → `soWeekTask_1/2/3`（目标 500/1000/1，全链头）；`soWeekTask_g_2` 1783886400.. 换 `*_rogue6` |
| special_operator_table.NodeUnlockMissionData | 60 | dict，键即任务 id（`mcnist_t_evolve_1`），Type=10 SPECIAL_OPERATOR，条目无 Rewards |
| special_operator_table.ConstData | — | `WeeklyTaskBoardUnlock = "main_03-08"`（任务板解锁 gate） |

**语义与实现**：

| 语义块 | 参考实现（DoctorateTs） | 本仓实现 |
| --- | --- | --- |
| 周期锚 | `user/status.ts refreshTime`：`checkNew(status.lastRefreshTs, ts, day/week)`（04:00 边界）→ emit refresh，末尾 `lastRefreshTs=ts` | `reset_periodic` 读 `status.lastRefreshTs` 判 `day_due/week_due`，完成后写回 now（删掉 dnExt 日/周键） |
| 日常刷新 | `logic.ts dailyRefresh`：删当前组外条目、按 `dailyMissionPeriodInfo` 当期组整桶重建（链头 `state=2`、链中 1） | `reseed_daily` → `daily_period_groups`（任务组 + 奖励组一次取，星期几按 UTC+8）→ `reseed_group_bucket` 整桶重建 |
| 周常刷新 | `logic.ts weeklyRefresh`：播种 `Missions` 中**全部** `type=WEEKLY`（不按组过滤），清 `weeklyPoint` 与 `rewards.WEEKLY` | `reseed_weekly` 扫描 1208 键取 `ty==WEEKLY` → 整桶重建；`reset_rewards_flags` 清点数与标记 |
| 特勤周任务 | `seedSpecialOperatorWeeklyMissions`：`SoCharMissionGroupInfo` 当期组，板未解锁置 `{}`；重置整建、否则只补缺失 | `special_operator_board_unlocked` + `active_special_operator_weekly_ids` + `seed_special_operator_weekly(reset)` |
| 特勤任务 | `seedSpecialOperatorMissions`：`NodeUnlockMissionData` 全部键，仅缺则补 `{state:1, progress:[]}` | `seed_special_operator`（幂等、不覆盖） |
| 目标值 | `_seedInitialProgress` 由模板 init 推 target | `seed_target`：`CompleteStageAnyType` 取 `Param[1]`（`Param[2]` 是星数）、`NormalGacha`/`StageWithAssistChar` 取 `Param[2]`、未知模板兜底最大正整数 |

**验证（真实存档种子 + 冻结 1760000000，58 项断言全绿）**：

| 组 | 内容 |
| --- | --- |
| A | 首同步（清空任务桶 + `lastRefreshTs=0`）→ DAILY 29 / WEEKLY 32 / SPECIAL_OPERATOR 60 / SO_WEEKLY 3 条；链头 `state=2`、目标多重集精确匹配（DAILY 29 个、WEEKLY 32 个）、`lastRefreshTs=now`、点数与里程碑标记清零、只生成 4 个周期桶 + SUB |
| B | `main_03-08` 未通关 → SO_WEEKLY 空桶，DAILY/SO 不受影响 |
| C | 同日二次同步（`lastRefreshTs=now`）不重建；SO_WEEKLY 只补缺失、已有条目进度 300 保留 |
| D | 跨天重启（同目录 +1 天，纯 WAL 重放）→ DAILY 归零换组重建、WEEKLY 逐字节不变、`lastRefreshTs` 推进 |
| E | 跨周（+7 天）→ WEEKLY 32 条归零重建、`weeklyPoint` 与里程碑标记清零、SO_WEEKLY 重建、DAILY 同步换组 |
| F | `confirmMission` 链头后 `state=3`，下一任务解锁 `state=2` |
| G | 再 kill -9 重启 → DAILY 内容不变、不重复播种、四次运行 stderr 均 0 字节 |

注：七组合计 58 项断言，PERF 段不计入。

**延迟（release，回环 HTTP，40 次）**：syncData p50 21.27 / p95 32.00ms。

**教训**：

1. **周期刷新的锚是存档字段，不是自造键**：旧实现把「上次重置日/周」记在 dnExt —— 客户端看不见、与买理智额度等按 `status.lastRefreshTs` 判日界的逻辑还会打架。
   官方把锚放在 `status.lastRefreshTs` 并每请求推进，照它做不仅省一个键，还顺手让日界判定同源。
2. **「周常没有周期组」**：DAILY 有 `DailyMissionPeriodInfo` 的组轮换表，WEEKLY 没有——`WeeklyRewards` 只是里程碑档位；所以周常刷新要播种 `Missions` 里**全部** `type=WEEKLY`，不能按组过滤。
3. **目标值不能取参数里的最大数字**：`CompleteStageAnyType` 的 `Param` 是 `["0","1","2"]`（模式、次数、**星数**），早先按「最大正整数」推目标会把 `daily_6601` 写成 2 星而不是 1 次；
   真实存档里 `daily_5801..5804` 的 target 恰好等于 `Param[1]`，是这次最硬的对照。
4. **链头判定 = `PreMissionIds` 空**，播种时链头必须 `state=2`，否则客户端看不到任何可做任务；链中 `state=1` 等确认后再推进。
5. **先校准再写死断言**：先前探针记录「WEEKLY 链头 19 条」，本轮实测 13 条（701→706、707、708→712、713、714、715、716→717、718→719、720→722、723→724、725→728、729→731、732），
   差异来自把「全部 Missions 里 PreMissionIds 空的 WEEKLY」与「weekly_g_7 里的链头」混记；断言写死前先用内容包探针输出真值。
## 第一百一十切片：勋章模板回算扩展（危机合约族 5 个模板 81 枚）

**动机**：mission 面清完后，`medal_progress.rs` 仍只覆盖 23 个 `template`（内容包 1679 枚勋章共 175 个标签）。
未覆盖里最大的一族是危机合约（`CrisisV2NodeSome` 25 / `CrisisTaskSome` 24 / `CrisisV2DimScoreTotal` 15 / `CrisisUnlockPermRuneSome` 12 / `CrisisV2DimScoreSome` 5 = 81 枚），进度此前恒 0。

**数据（勋章表 `MedalList.UnlockParam` 实测）**：

| 模板 | 枚数 | `unlockParam` 形状 | 判定依据（存档字段） |
| --- | --- | --- | --- |
| `CrisisV2NodeSome` | 25 | `[season, "<mapId>^<nodeKey>;…", target]` | `permanent.{challenge,runePack,reward.<id>.state}` / `temporary.<mapId>.challenge`，`state ≥ 1` |
| `CrisisV2DimScoreTotal` | 15 | `[season, "level_<mapId>", "0;1;2;3;4;5", 300/600/620]` | `sum(permanent.scoreSingle)`，目标恒 1 |
| `CrisisV2DimScoreSome` | 5 | `[season, mapId, "0;1;2;3;4;5", 100]` | `max(permanent.scoreSingle)`，目标恒 1 |
| `CrisisTaskSome` | 24 | `[season, "normalTask_1;…", 1 或 8]` | `permanent.challenge.taskList.<id>.fts > 0` |
| `CrisisUnlockPermRuneSome` | 12 | `[season, "char_hp_3;enemy_hp_3;…", 4]` | 清单内 `permanent.rune.<id>` 等级 ≥ 1 的条数 |

**语义与实现**：

| 语义块 | 参考实现（DoctorateTs） | 本仓实现 |
| --- | --- | --- |
| 节点达成 | `crisis-v2.ts collectCompletedV2NodeIds`：挑战/指标集/奖励节点 state ≥ 1 即完成 | `load_crisis_v2` 收集 `permanent_challenge/rune_pack/reward_done` 与 `temporary.<map>.challenge` |
| 主测试地识别 | 参考读外置 `data/crisisV2` 目录按季取 map | `crisis_v2_permanent_maps`：扫勋章表 `CrisisV2NodeSome` 节点，`pack_*`/`reward_*` 前缀保留在主测试地（1_1→`crisis_v2_01-01` … 5_1→05-01） |
| 分数 | `crisis-v2-score.ts computeV2BattleScore` 六维求和与 `scoreSingle` 历史最高 | `json_dims` + `sum/max`；主测试地 `permanent.scoreSingle`、轮换图 `temporary.<map>.scoreTotal` |
| V1 任务/词条 | `crisis-v1-claims.ts`：任务 `fts`、词条首次解锁 +1 | `load_crisis_v1`：`tasks_done`(fts>0) / `rune_levels`(≥1 计数) |

**验证（真实官服存档种子 + 冻结 1760000000，39 项断言全绿）**：

| 组 | 内容 |
| --- | --- |
| A | 官服存档原样：81 枚 done 与存档全对拍——0 差异 / 0 缺失 / 0 虚构 / 0 回退；已达成 `val` 逐字节不变；二次 syncData 稳定；stderr 0 |
| B | 合成档（`medal.medals` 清空 + 两赛季危机状态）：present 12 / absent 10 全部符合（610≥600 通过、620 未达、4/7 条词条通过、`pack` 2/8 部分不算）；超额进度 3/1、7/1 保留；fts=now；kill -9 重启后逐字节稳定、两次 stderr 0 |
| C | 删 `crisis` 与 `crisisV2` 分区后同步：81 枚一枚都不建条目 |
| D | 延迟：release 回环 HTTP 40 次，syncData p50 23.31 / p95 26.48ms |

注：A-C 合计 39 项断言，PERF 段不计入。

**延迟（release，回环 HTTP，40 次）**：syncData p50 23.31 / p95 26.48ms（切片109 为 21.27 / 32.00，无回退）。

**教训**：

1. **先拿存档当 oracle，再写回算**：`CrisisUnlockPermRuneSome` 的直觉口径是「词条升到 3 级」，官服存档 11 枚已达成样本按 ≥ 1 数出来是 6/5/4/6/4、按 = 3 数是 0-2 —— 一次对拍就否掉了直觉；
   81 枚全对拍 0 差异才是可提交的证据。
2. **不要为勋章去读外置数据目录**：参考实现读 `data/crisisV2` 的 map 配置，我们改成从勋章表自身的节点清单反推主测试地（`pack_*`/`reward_*` 前缀是判别式），
   少一份活动配置依赖、也不会因为赛季配置缺失而把 25 枚勋章全判成未达成。
3. **「单局分数」与「累加分数」要分清**：`scoreSingle` 是各维历史最高（单局），`scoreTotal` 是总分维度列表；`DimScoreTotal` 要「单局六维求和」，用 `scoreTotal` 会随次数膨胀、门槛失效。
4. **只有达成项才建条目**：勋章引擎既有规则（`progress >= target` 才落 `medal.medals`）必须保住 —— 否则真实存档会在下次同步冒出半程进度，客户端勋章界面会出现「凭空进度」。
5. **超额进度保留**：参考实现用 max 口径（节点 3 个/目标 1 记 3/1、任务 7/8 记 7/1），我们沿用「只增不减」，与存档里已有的 `[[progress,target]]` 逐字节一致。

## 第一百一十一切片：勋章单场战斗统计族 7 个模板 89 枚（结算时记账）

**动机**：第一百一十切片把「能从存档回算」的模板清到 28 个。内容包 1679 枚勋章共 175 个 `template` 标签，剩余未覆盖里数量最多的整族是**单场战斗统计**：
`PassStageKilled` 14 / `PassStageKilledLess` 4 / `PassStageWithSimpleCountMore` 17 / `PassStageWithSimpleCountLess` 15 /
`PassStageWithSimpleTokenCountMore` 16 / `PassStageWithSimpleTokenCountLess` 21 / `PassStageWithSimpleTokenCountMax` 2（89 枚，官服存档已达成 51），进度此前恒 0。
它们的条件只出现在解密后的战报 `battleData.stats` 里，存档回算不出来，只能在战斗结算时记账。

**数据（勋章表 + 关卡表实测）**：

| 模板 | 枚数 | `unlockParam` 形状 | 判定依据（本场战报） |
| --- | --- | --- | --- |
| `PassStageKilled` | 14 | `[gate, stage, "enemy_…;…", need]` | `enemyStats` 中 enemyId 命中求和 ≥ need |
| `PassStageKilledLess` | 4 | `[gate, stage, "enemy_…;…", limit]` | 同上 ≤ limit（如 19side 限 0） |
| `PassStageWithSimpleCountMore` | 17 | `[gate, stage, enemyId, counterType, need]` | `(enemyId, counterType)` 求和 ≥ need |
| `PassStageWithSimpleCountLess` | 15 | `[gate, stage, enemyId, counterType, limit]` | 同上 ≤ limit |
| `PassStageWithSimpleTokenCountMore` | 16 | `[gate, stage, token, need]` | `extraBattleInfo[token]` ≥ need |
| `PassStageWithSimpleTokenCountLess` | 21 | `[gate, stage, token, limit]` | 同上 ≤ limit |
| `PassStageWithSimpleTokenCountMax` | 2 | `[gate, stage, token, need]` | 同上 ≥ need（token 无上限语义） |

**语义与实现**：

| 语义块 | 参考实现（DoctorateTs） | 本仓实现 |
| --- | --- | --- |
| 载荷 | `battle.ts:1457-1478 stageStatPayload`：`battleData.stats.enemyStats` + `extraBattleInfo` | `battle.rs battle_stats_payload` 取同一路径，缺省 `[]`/`{}` |
| 达成型 vs 累计型 | `init ` 目标 1、通关后 `val[0][0]+=1`（`PassStageKilled`）；`…Less` 族写成累计场次 | 官服存档 89 枚已达成 `val=[]` ⇒ 单场达成型，只写 `fts` |
| `enemyStats` 求和 | `stage-stats.ts enemyStatValue` 按分号 id 列表 + counterType 过滤求和 | `enemy_stat_value`：`Key.enemyId/Key.counterType` 过滤求和 |
| token 统计 | `tokenStatValue`：`extraBattleInfo` 对象 map，非数值计 1 | `token_stat_value` 同口径 |
| 记账时机 | 每个 medal handler 在 battle finish 事件里写 `medal.medals` | `record_battle_stats` 在胜利分支写 `{id,val:[],fts:now,rts:-1}`（演习/失败不记） |
| WAL | 自身持久化 | op **210 `OP_MEDAL_BATTLE_ACHIEVE`**（payload `{medalIds}`），5 个结算 route 各记一条 + 1 个重放臂 |

**验证（真实存档种子 + 冻结 1760000000，435 项断言全绿）**：

| 组 | 内容 |
| --- | --- |
| A | `PassStageKilled`：1 次击杀点亮、`val=[]`、`fts>0`；0 击杀不点亮、delta 无该章；同 `battleId` 二次结算 result 1 且 `fts` 不变；stderr 0 |
| B | 门槛不足（`completeState=2` < gate 3）不点亮；换关不点亮 |
| C-H | 六族阈值两侧边界：CountMore 3 达成/2 不达成、CountLess 4/5、TokenLess 4/5、TokenMore 4/3、TokenMax 4/3、KilledLess 0/1；counterType 写错不达成 |
| I | 已达成章（种子 `fts=1234`）再满足条件 → `fts` 仍 1234、delta 不含该章 |
| J | 3 枚章达成后 kill -9（`snapshot_interval_ms=0`）→ 同 config 重启 → 三枚 `fts` 逐值不变（只可能来自 op 210 重放），两次 stderr 0 |
| L | 官服真实存档不删章、跑一场无关战斗 → 51 枚已达成数与条目总数不变、每个已存在章 JSON 逐字节不变（不漏造/不改写） |

注：A-L 合计 435 项断言，PERF 段不计入。

**延迟（release，回环 HTTP，40 次）**：battleStart p50 2.03 / p95 2.47ms；battleFinish p50 3.97 / p95 6.29ms。

**教训**：

1. **达成型还是累计型，看官服存档 `val` 的形状**：这 7 族已达成样本一律 `val=[]`（无进度条），而 `TotalSimpleTokenCount` 一类是 `[[80,80]]` 这种有进度的形态。
   先看形状再定「单场阈值」还是「累计计数」，比读参考实现可靠——参考实现自己就把 `…Less` 读成了累计场次。
2. **「至多 N」不是「打 N 场」**：`PassStageKilledLess` 的 param 末位是 0/limit，语义是「本场击杀数不超过 N」（0 = 一个都不许杀）；写成累计场次会让 19side 那枚永远点不亮。
3. **两路统计来源不同，别混用**：`enemyStats` 是数组（`Key.enemyId` + `Key.counterType` 二元键），`extraBattleInfo` 是对象 map（非数值 token 只能按出现 1 次计）；
   一个模板只用其中一路，混用会把 token 名当 enemyId 查成 0。
4. **新增记账优先单列 WAL op**：5 个战斗结算 route 若都扩 finish payload，要改 5 个 handler + 2 个重放解析器；单列 op 210 只需 5 行 + 1 个重放臂，
   且顺序上「先记 finish 再记 medal」，崩溃最多丢勋章、不丢战斗奖励。
5. **探针别放在自己会 `rmSync` 的目录**：把 `probe.mjs` 放在 `tmp/s111/` 而脚本 `main()` 开头清空 `tmp/s111`，第一次运行就把自己删了（ENOENT）；用例目录要单独一层（`tmp/s111/cases`）。


## 第一百一十二 / 一百一十三切片：社交 wire 修正（并行）与 buyAp 数据驱动（并行）

**动机**：用户要求「多开加速」，本轮把两个互不重叠的审计项拆给两个 teammate 并行实现、第三个 teammate 独立 QA：
① session #30/#31 的社交 wire 错误（响应字段集与客户端类不符、`friendAlias` 与 `friends` 不同序）；
② session #4 的 `/user/buyAp` 硬编码（内容包 `BuyApTimeNoLimitFlag`/`ApBuyThreshold` 未消费）与 #47 mailCollection 的「字段名」疑点复核。

**数据与判据**：

| 项 | 权威依据 | 结论 |
| --- | --- | --- |
| getFriendAndRequestSendList 响应 | 客户端 `GetFriendAndRequestSendListResponse.cs`（不继承 PlayerDeltaResponse）+ `FriendSimpleInfo.cs`（仅 uid/friendAlias）+ 未改动的 `contracts/type-map.json` | 原实现多塞 friends/friendAlias/resultIdList + 完整名片 + delta，是硬错 |
| getFriendList 的 alias | `CommonInviteDialog.cs:837/850` 按 friends 同下标取 alias | 必须按请求 `idList` 顺序逐项取，非好友位空串 |
| buyAp 次数/上限 | `gamedata_const` 的 `BuyApTimeNoLimitFlag=true`/`ApBuyThreshold=999`/`OneDiamondAp=135`（PascalCase，slot 68/70/90/134）+ PRTS 理智页 | 不限次数；`ap+135 > 999` 不可购买 |
| mailCollection wire | 客户端 `MailCollectionGetListResponse` 的 `[JsonProperty]`（collections/extra） | 原判「字段名错」是假阳性，per-player 解锁才是不确定项 |

**实现**：

| 切片 | 文件 | 改动 |
| --- | --- | --- |
| S | `crates/dtnext-net/src/server.rs` | 该路由 plain envelope + `friend_simple_json` 两键；`requestSendIdList` 由新增 `sent_request_targets` 计算；`getFriendList` alias 按 idList 对齐 |
| S | `crates/dtnext-social/src/lib.rs` | `sent_request_targets`：非好友 && 目标收件箱仍有我，ts 升序去重 |
| S | `contracts/endpoints.json` + `generated.rs` | 请求体清空、envelope plain、type_source client、布局两字段 |
| S | `tools/contract-gen/src/main.rs` | delta 规则改为「delta envelope 恰 1；plain/init 至多 1」；布局校验比 wire 名 |
| C | `crates/dtnext-rules/src/user_profile.rs` | `buy_ap` 先判阈值溢出再判额度；flag=true 跳过每日额度；新增 `flag()` |

**验证**：S 独立探针 39 项 + QA 复核 69 项；C 探针 70 项 + QA 复核全绿（真实档 853→988、二买 result:1、SIGKILL 后仍 result:1、864+135=999 恰好允许、diamond=0 双 400）。契约 310/348/309/348 不变，build 0 warning。

**延迟（release，回环 HTTP，40 次）**：getFriendList p50 0.80 / p95 1.39ms；getFriendAndRequestSendList p50 0.54 / p95 0.92ms；buyAp p50 0.58 / p95 1.22ms。

**教训**：

1. **手拼 JSON 的字段集错误要靠客户端类兜底**：`type-map.json` 早就写对了 envelope 与字段，实现却绕过去手拼；把「布局声明」和「生成器校验」连起来，才能让这类错误在 CI 阶段失败而不是靠审计发现。
2. **生成器的校验规则比校验强度更值得推敲**：放宽「非 delta envelope 的 delta 个数」看似放水，实际是承认现网 4 个 plain 端点本就声明 playerDataDelta；但 delta envelope 仍严格恰 1，且布局比对从 Rust 参数名换成 wire 名才是真契约。
3. **冷却记录不是待办事项**：申请冷却表 `request_log` 里仍有记录，不代表对方收件箱还有申请；`requestSendIdList` 必须与收件箱交叉判定并排除已是好友。
4. **数据驱动的开关要成对消费**：`BuyApTimeNoLimitFlag`（次数）与 `ApBuyThreshold`（上限）必须一起读；只改其一会出现「不限次但能买到 1080 理智」或「卡在 999 但每天只能买 10 次」。
5. **并行切片要按文件隔离**：S 碰 net/social/contracts/contract-gen，C 只碰一个 rules 文件，QA 只写 tmp/qa；写作用域不重叠才能三条流水线同时跑而无需加锁。
## 第一百一十四 / 一百一十五 / 一百一十六切片：lastOnlineTs、社交限额、勋章推送（并行）

**动机**：用户要求「多开加速」，本轮把三个互不重叠的审计遗留拆给三条流水线（Lead 做 lastOnlineTs、teammate A 做社交限额、teammate B 做勋章推送），第四个 teammate 独立 QA；Lead 负责裁决证据、跑质量门与写文档。

**数据与判据**：

| 项 | 权威依据 | 结论 |
| --- | --- | --- |
| `status.lastOnlineTs` | 官服 Lua `server/rules/user/status.lua` 的 `refreshTime` 同事务写 `lastRefreshTs` + `lastOnlineTs`；真实档两字段相等 `1786248546` | 每次刷新一起推进，不是独立时钟 |
| ACTIVITY 任务桶 | 真实存档 `mission.missions`：`DAILY 29 / WEEKLY 32 / GUIDE 72 / MAIN 82 / SUB 262 / ACTIVITY 0` | 活动任务由活动路由按需写入，**不需要播种**（审计遗留 1 是误判） |
| 好友/申请上限 | `gamedata_const` `BaseMaxFriendNum=115` / `FriendAddUidLimit=100` / `RequestSameFriendCd=14400` | 接受时校验双方 115；每日按不同目标 100（04:00 日界） |
| 助战槽位 | `FriendAssistRarityLimit=[4,-1,-1]`（长度 3）+ 官服档 `assistCharList` 恰 3 项且槽 0=TIER_5、槽 1/2=TIER_6 | 可设置槽位 = **3**，不是 `MaxSquadAssistDisplayNum=9`（那是界面展示数） |
| `medalFinish` 推送 | 官服 Lua `server/rules/medal.lua` 的 `Medal.PushCompleted`：只写在 `rewardMedal`、只对有 `medalRewardGroup` 的章调用；金本 syncData 的 `pushMessage` 只有 `serverNotice` | 只有带奖励组的章才推（内容包 1679 枚仅 2 枚），不是「全部首次点亮」 |

**实现**：

| 切片 | 文件 | 改动 |
| --- | --- | --- |
| 114 | `crates/dtnext-rules/src/mission.rs` | `LAST_ONLINE_PATH`；`reset_periodic` 在 `last != now` 时与 `lastRefreshTs` 同事务写 `lastOnlineTs` |
| 115 | `crates/dtnext-social/src/lib.rs` | `BASE_MAX_FRIENDS=115` / `FRIEND_ADD_UID_LIMIT=100` / `daily_start`；`send_request` 每日不同目标计数、`process_request` 接受时双方校验、`set_star` 上限参数化 |
| 115 | `crates/dtnext-rules/src/social_ops.rs` | 助战槽位数=稀有度数组长度、逐槽稀有度运行期读包（缺包回退 `[4,-1,-1]`）、重复/归属校验 |
| 115 | `crates/dtnext-net/src/server.rs` | `ProcessFriendRequest` Err→400；`SetStarFriendList` 传 `MAX_STAR_FRIENDS` |
| 116 | `crates/dtnext-rules/src/medal_progress.rs` | `MedalDef.has_reward_group`、`note_finished`：只有带奖励组的章首次写 `fts` 时进推送列表 |
| 116 | `crates/dtnext-shard/src/lib.rs` | syncData 响应在 `user` 后追加 `pushMessage:{medalFinish:{idList}}`，带推送响应不写 body cache，WAL 重放不重推 |

**验证**（release 构建，真实/合成种子 + 冻结 1760000000）：114 探针 18 项；115 实现者 40 项 + QA2 独立 148 项；116 实现者 16 项 + QA2 独立 45 项；合计 227 项断言全绿（QA2 另跑 `probe_tv` 100 项 / `probe_u` 45 项 / `probe_cooldown` 8 项）。`cargo build --workspace --all-targets` 0 warning、契约 `-Check` 310/348/309/348 不变。

**延迟（release，回环 HTTP，40 次）**：syncData p50 21.9–25.3 / p95 25.4–30.4ms（114 探针）；setStarFriendList p50 1.4–1.9 / p95 1.7–2.3ms。

**教训**：

1. **审计遗留不是需求，官服 Lua 才是**：116 初版按「所有首次点亮的勋章都推」实现，`medal.lua` 的 `PushCompleted` 注释（只推有奖励组的 `rewardPending`）当场推翻；先读官服 Lua 原文再动手，省一轮返工。
2. **并行要按文件隔离**：三条流分别只碰 `mission.rs`、`social/lib.rs + social_ops.rs + server.rs`、`medal_progress.rs + shard/lib.rs`，QA 只写 `tmp/qa2`；没有任何共享文件需要串行。
3. **QA 必须能独立重跑**：QA2 自己写了 100/45/8 项探针（不只复跑实现者的），才测出「115 边界第 116 个被拒但申请保留」「助战槽 0 六星 400 而槽 1/2 放行」这类实现者没覆盖的分支。
4. **时间盒要一句话收紧**：QA2 跑了 50 分钟后明确「只出报告、不扩测、未覆盖就标未覆盖」，才拿到 185 行结论文档；否则会一直扩测。
5. **已有口径优先复用**：每日限额用 `request_log` 的 ts + 已有 04:00 日界函数，不新增「每日表」——少一个字段就少一条 WAL 重放分支。
6. **长度≠数量**：`FriendAssistRarityLimit` 长度 3 才是可设置槽位，`MaxSquadAssistDisplayNum=9` 是 UI 展示提供者数；相邻常量必须用官方存档形状逐个交叉验证。
7. **过滤打在写状态处**：`has_reward_group` 判断放进「首次写 `fts`」而不是「组装响应时」，否则 `finished_ids` 语义会变成「全部新达成」而漏掉过滤意图。
8. **推送响应不能进缓存**：带 `pushMessage` 的 syncData 响应一旦写 body cache，后续请求会拿到过期提示；缓存键/写入条件要显式带上「本响应是否有推送」。
## 第一百一十七 / 一百一十八切片：累计型勋章、技能精英化前置（并行 + QA3）

**动机**：用户要求「多开加速」。本轮三条流：teammate A 做累计型勋章（切片 117）、teammate B 做解锁/条件链写侧审查（切片 118，修 `/charBuild/upgradeSkill`）、Lead 做勋章模板全量盘点（路线图）与活动任务调研收口，第四个 teammate 独立 QA3。

**数据与判据**：

| 项 | 权威依据 | 结论 |
| --- | --- | --- |
| `TotalSimpleTokenCount` / `PassStageKilledTotal` 语义 | `medal_table.MedalPerData.GetMethod` 官方文案 + 客户端 `data_buff_templates.json` 的 `LogExtraBattleInfo._key` | 累计触发战场统计 / 累计击杀；param[3] 是**排除**关清单 |
| 累计型目标位 | 真实官服档 `val[0][1]` vs 当前包 param（37side_10=100/75、40side_10=15/10、38side_07=200/150） | 目标位**首次写入时冻结**，已达成条目不得回写 |
| 技能档位门槛 | `character_table.AllSkillLvlup.UnlockCond`（5/6/7 级各 506 条 PHASE_1；2/3/4 无；无 PHASE_2） | E0 封顶 4 级；参考实现「7 级需精二」注释与数据不符 |
| 勋章模板总盘 | `medal_table.MedalList` 1679 枚 / 175 模板 | 支持 37 模板覆盖 1281 枚（76.3%）；剩余 136 模板 318 枚 + 空模板 80 枚 |

**实现**：

| 切片 | 文件 | 改动 |
| --- | --- | --- |
| 117 | `crates/dtnext-rules/src/medal_progress.rs` | `counter_key` 两个累计键、`CUMULATIVE_BATTLE_TEMPLATES`、`saved_target`/`saved_progress`/`cumulative_battle_delta`/`stage_spec_activity`、`BattleMedalOutcome`、`record_battle_stats` 累计记账、`apply_battle_counters`/`apply_battle_medal_vals` |
| 117 | `crates/dtnext-rules/src/battle.rs` | `StandardBattleFinishOutcome` 增 `medal_counters`/`medal_vals` |
| 117 | `crates/dtnext-shard/src/lib.rs` | WAL op 210 payload 扩为 `{medalIds,counters,vals}`；5 处 battleFinish 传新字段；重放顺序 counters→vals→fts |
| 118 | `crates/dtnext-rules/src/char_ops.rs` | `upgrade_skill` 扣材料前校验目标档位的 `PHASE` 前置 |

**验证**：117 实现者 46 项 + QA3 独立复核；118 实现者 49 项（11 个冷启动实例 / 11 份种子）+ QA3 复核。`cargo build --workspace --all-targets` 0 warning、release 构建通过、contract `-Check` 310/348/309/348 不变。

**教训**：

1. **「目标值推导不明」要对着官服存档逐值看，而不是猜规则**：`val[0][1]` 与当前包 param 的 7 处差异（100/75、15/10、200/150…）直接揭示了「首次写入冻结」这条规则；沿用旧 val 才不会把老玩家已达成章的目标改掉。
2. **WAL 扩字段要先把旧 payload 当合法输入**：op 210 从 `{medalIds}` 扩到三字段，重放侧对缺字段一律按空处理，旧 WAL 才能无损重放。
3. **累计量键要去重**：同活动同统计键会被多枚勋章共用，`seen` 集合保证一场战斗只 bump 一次，否则同一场会按勋章枚数翻倍。
4. **条件链不只看读侧**：`upgradeSkill` 这类「按干员状态设闸」的写路由此前从未对拍，精英化前置缺失让 E0 一路升到 7 级；把「读侧解锁 + 写侧前置」一起纳入矩阵才发现。
5. **数据与参考实现冲突时以数据为准**：参考实现注释写「7 级需精二」，内容包 5/6/7 级只要求 PHASE_1，按数据实现。
## 第一百一十九 / 一百二十 / 一百二十一 切片：勋章模板覆盖三连（并行 + QA4）

**动机**：勋章路线图（`docs/research/medal-template-roadmap.md`）给出「可对拍 + 不阻塞」的实现顺序；本轮按顺序并行推进三块，并让 teammate 独立 QA。

**数据与判据**：

| 族 | 判据 | 数据源 | 枚数 |
| --- | --- | --- | --- |
| 单场战斗统计 14 模板 | `completeState>=gate` + 关清单命中；`extraBattleInfo` 复合键按参数子串聚合；`enemyStats` 行匹配；`LessDeploy` 严格 `<` | 战报 `BattleData` + 参考实现 `stage.ts` handler | 39（6 跳过） |
| `CrisisStageScoreBeforeTime` | `crisis.permanent.point>=18` 且同步时刻 ≤ deadline（不用 pointList 领奖时间） | `crisis` 分区 + 参考 `crisis.ts:242-261` | 12 |
| `RecalRuneStageScoreSome` | `recalRune...record>=threshold`，参数 `[seasonId,stageId,threshold]` | `recalRune` 分区 | 16 |
| `TotalCheckinCount` | `max(showCount, 冻结基线+签到计数)` | `checkIn` 分区 + 事件计数 | 3 |
| `CampaignsDiamondLimit` | 分区存在 + 参战记录 + `campaignTotalFee>=1800` | `campaignsV2` 分区 | 1 |
| 集齐章 80 枚 | 空 `Template` 且 `PreMedalIdList` 非空；任一前置章**本轮首次点亮**时结算 | 内容包 `PreMedalIdList` + 官服档 fts 对拍 | 80 |

**验证**：119 探针 49 项（真实档 26 枚零差异 + 12 模板正反例 + SIGKILL）；120 探针 30 项（真实档 32 枚零差异 + 危机/复刻/战役三态 + 签到双计防护）；121 探针 26 项（真实档 80 枚逐键一致 + relight 同轮点亮 + 缺前置不点亮）。门禁：build 0 warning、release 通过、contract 310/348/309/348 不变。

**延迟**：battleFinish（release，含 WAL 落盘）p50 2.88ms / p95 4.43ms（n=24）；syncData p50 31.50ms / p95 35.28ms（n=40，勋章回算随模板数增长）。

**教训**：

1. **WAL 重放顺序是语义**：op 210 原来先写 val 再补 fts，`entry_done` 判真后 fts 永远补不回——「有进度没点亮」。重放顺序必须是 counters → medals（补 fts）→ vals，且这个缺陷跨三个切片共用同一段重放代码。
2. **真实档的写档形状不能统一**：同是「达成型」，多数模板写 `val=[[1,1]]`，LessDeploy 与 DetailDiffCountMore 写 `val=[]`，必须逐族对拍，不能按自己的直觉归一。
3. **回算式 ≠ 事件驱动**：真实档回算会补亮 16 枚官服没有的章（PassStageSome 14 等），以及集齐章 `stage_complete_02`；凡是官服「事件触发」的路径，回算都要加「本轮是否发生该事件」的门控，否则导入存档就多出勋章。
4. **同文件并行要靠门控串行**：三个切片都要改 `medal_progress.rs`，采用「一个改、另一个只读准备/写探针」的错峰；让第二个 teammate 先产出精确补丁计划，等第一个提交后落码，反而比同时硬改省时间。
5. **探针必须自清 case 目录**：复用 case 目录会带着旧 WAL 重放，第二次复跑假失败（46/46 → 36/46），QA 复跑时踩到过一次。
## 第一百二十二 / 一百二十三 / 一百二十四 切片：mission 引擎口径 / 勋章事件驱动 / 解锁条件链（四并行 + QA5）

**动机**：用户要求「四并行以 D:/develop/ref 参考实现为语义参考，先把已实现路由打磨到与官服一致，重点 mission/medal/解锁条件链，不新增端点」。本轮开 4 个 teammate：mission-align（task-1）、medal-align（task-2）、unlock-chain（task-3）、qa-oracle（task-4 基线 + task-5 终验），Lead 负责裁决/评审/文档/提交。

**关键判据（内容包 > 官服存档 > 参考实现）**：

| 面 | 修前 → 修后 | 证据 |
| --- | --- | --- |
| mission 目标位 | 「Param 最大正整数」→ 按模板参数位表，真实档 477 节点 **0 差异** | 内容包 1208 条 param + 真实档 progress |
| mission 回算/事件 | 计数口径 + 不夹 target（真实档 value>target：guide_66=22795/500） | 真实档已领取节点 |
| mission 周期 | 档位表不换期 → **整表替换当期组**（DAILY 10 / WEEKLY 13 id） | 真实档 rewards.DAILY/WEEKLY 恰为当期组 |
| 特勤干员播种 | 无条件 +63 → 按「拥有 SO 干员」门控（真实档 0 桶） | NodeUnlockMissionData.Value.MissionGroup=charId |
| medal 回算误点亮 | 真实档首同步 15 枚差异 → PassStageSome 13 + CharPotential 1 零差异（JoinGameDays 时间驱动单列） | 真实档 fts/val/rts 逐枚对拍 |
| medal PassStageSome | 回算 → 活动窗口内事件驱动 | activity_table.BasicInfo 窗口 + 真实档部分进度 |
| JoinGameDays | elapsed/86400 → **1-based UTC+8 日历日差** | 官服 joingame_01..05 的 fts 5/5 |
| 集齐章事件 | 直写 fts 事件丢失 → `dnExt.medal.pendingFinished` + refresh 并入 | QA4 M1 复现（battleFinish 前置章） |
| finishStoryStage | 任意关可置 state=3 白拿 4002 → IsStoryOnly + DisplayDetailRewards | 208 剧情关数据 + CS 请求类型 |
| 关卡开放窗口 | 未上线活动关可打 → StageValidInfo 只拦「整段未来」 | 2701 关窗口实测（act55side_09=2026-11） |
| completeState=4 | 落档 state=4 + 可反复首通 → 收敛 0..3 | CS PlayerBattleRank/PlayerStageState 枚举 |
| 解锁链 noCostCnt | 标记启发式写 1 → 恒 0 | 真实档 276 个未打条目 271 个为 0 |
| storyreview 解锁 | 任意剧情 1 碎片 → 只允许 USE_ITEM + 数据成本 | InfoUnlockDatas.UnLockType 实测分布 |

**验证（全部 fresh 复跑）**：mission 87 断言、medal 54 断言、unlock 47 断言全绿；qa5 反向探针（基线 14 FAIL → 修复后 0 FAIL）+ 双时钟 oracle + M1 三臂（live / SIGKILL-WAL / 二次 sync）+ 跨切片旧探针回归。门禁：`cargo build --workspace --all-targets` 0 warning、release 通过、`scripts/contract.ps1 -Check` = **310 endpoints / 348 service codes / 309 covered / 348 type mappings**（不新增端点/不改契约）。

**延迟**（release，本机，与基线二进制同机对比）：syncData p50 基线 21.3–23.2ms → 当前 20.3–25.7ms（噪声内）；battleFinish p50 2.92–3.16ms → 3.66ms（+0.5ms，解锁 sweep + SUB 同步，组头索引已缓存）；勋章回算在 syncData 内，模板数 55→56 未见可测回退。

**教训**：

1. **「回算=官方」必须逐族证伪**：勋章 PassStageSome 的官服 val 是「活动期快照」（13d5_06=3/8 而 8 关全 state=3），登录回算必然越界；而 JoinGameDays 恰好相反（官方确实在登录推进，真实档冻结是导入快照）。同名「回算差异」结论可以相反，必须逐族用 fts/val 形状判定。
2. **时间驱动族要有双时钟**：同一份存档在 1760000000（2025-10）与 1744900000（2025-04≈导入时点）下的正确结果不同；只跑一个时钟会把「正常推进」误判成「误点亮」。
3. **事件丢失与事件越界是一对**：medal 121 的「不回溯补发」门控把事件束紧后，必须同时给直写 fts 的路径落 pending，否则最后一张前置章由战斗点亮时集齐章永久不结算（QA4 M1）。
4. **测试数据不是权威，代码注释才是线索**：progress 29 项重复、JoinGameDays 1729/1825、noCostCnt=1 都曾像「官服形状」，实际是参考实现/导入运行的 artifact；DoctorateTs 自己的修复注释（logic.ts:1144-1149）反证了这一点。
5. **共享内核要配跨切片回归**：unlock 改了 battleStart/battleFinish 的枚举与窗口语义，仅跑本条流探针不够，必须回归训练场/剿灭/活动/悖论模拟等复用标准内核的旧探针（qa5 执行）。

## 第一百二十五 / 一百二十六 / 一百二十七 切片：economy 剩余项 / crisisV2 战报计分 / 模组任务引擎（三并行 + QA6）

**背景**：继续按审计优先级推进已实现路由对齐（不新增端点）。audit P0 列表经核对部分已被更早切片修复（templateShop 只读、首充 doubleCount、LS 月度重置、saveBattleReplay、recalRune），本轮先回归再修剩余，并补 audit MISSING 的模组任务引擎。

| 流 | 修前 → 修后 | 证据 |
| --- | --- | --- |
| economy 异常礼包 | CS_6 双入口可发 99999 源石 → 两入口 fail-closed（加载期剔除 + 购买/发货前复核） | 夹具 CS_6 99999、官方最高档 130；qa6 实测 pay 路径默认配置可超发 |
| economy pay fake | `pay_confirm_order` 硬编码 fake=true → 受 `shop_free_cash` 配置门控（默认 real 拒未支付） | qa6 默认配置 `/pay/confirmOrder` 实测超发 |
| economy 首充 | ×2 近似（已修）→ 口径裁决 `doubleCount` = 首充总量、不叠加 plusNum | PRTS 源石交易所充值表（￥6=3、￥30=12、￥648=260）；audit 初稿被否 |
| economy templateShop | 无窗口/解锁校验 → 内容包活动窗口 + `preGroup` 解锁 | `activity_table.BasicInfo.TemplateShopId` 115 条、外置表 preGroup 13 组 |
| economy 凭证区 | HS/CLASSIC 永不轮转、Extra 过期窗口顺移常驻 → 月键惰性轮转 + 原始窗口校验 | PRTS 凭证交易所「每月 1 日 4:00」；Extra 17 条里 16 条 goodEndTime=-1 |
| battle crisisV2 | 忽略战报、非通关也计分、runeCount [0,0] → AES `data` 验 `completeState>=3` 才计分、坏/缺 400 且 pending 保留、runeCount 实填、WAL `cleared` 兼容 | CS `CommonFinishBattleRequest.data` vs `BattleLogger.Journal`；qa6 垃圾 battleLog 计分实证 |
| battle crisisV1 | 只写时间戳（无奖励数据源）→ 保留 + 证据记录 | 外置 data/crisis 无 reward、内容包 crisis_table 无 challenge 奖励、参考实现同样只写时间戳 |
| equip mission | `equipment.missions` 无写入点、新模组永不解锁 → 30/32 模板、962/978 条任务可推进 + op211 WAL | 内容包 uniequip MissionList 978/32；真实档 329 已解锁模组而 equipment={}；CS battleData.stats 字段 |

**验证（fresh 复跑）**：实现者探针 economy **55**、battle **43**、equip **37** 断言全绿；QA6 反向探针 **52 断言 / 0 FAIL**；跨切片回归 qa5-reverse **102/0**、medal-align 54/0、slice-mission 87/0、slice-unlock 47/47、medal4/5/6 全绿；跨轮次硬回归 medal/mission 分区 sha 与 QA5 一致。门禁：build --workspace --all-targets **0 warning**、release、contract **310/348/309/348 不变**、`git diff --check` 干净、静态审阅 19/0。

**延迟**：getGoodList（真实档、dev 种子）p50 0.76 / p95 1.17ms；syncData 本轮无代码回退——机器负载下绝对阈值曾触发一次 slice-mission 延迟断言，立即单跑 31.22ms 通过，并以基线二进制交替对照（同种子 20 次 p50 baseline 41.49/42.06 vs HEAD 37.60/43.90）证明为环境负载。battleFinish 新增模组任务统计解析与 op211 写入，均在既有毫秒级结算预算内（无独立阈值）。

**教训**：

1. **先核实审计时效**：audit/summary 写于更早时点，P0 六项中 4 项已被后续切片修复；不核对 HEAD 就排期会重复劳动。修正做法：先把「已修项回归断言」与「待修项硬证据」分开，再动手。
2. **「请求里有字段」≠「字段可用」**：crisisV2 的 `battleLog` 虽在契约里，但它是 Journal（无星级）；计分权威是继承字段 `data`（契约未声明）——从原始 body 只读提取，避免改契约形状。
3. **配置门控要覆盖所有入口**：pay 的 fake 模式与 shop 的 free_cash 是两条独立路径，只修 `/shop/buyCashGood` 会留下默认配置超发入口；安全默认（real）应成为缺省。
4. **MISSING 的补齐要 fail-closed**：模组任务引擎对缺失统计/未拥有/已解锁模组一律不写条目，首同步 `equipment` 保持 `{}`；宁可少推进也不凭空造进度。

## 第一百二十八 / 一百二十九 / 一百三十切片（storyreview 播种、charBuild 审计、medalFinish 信封调研）

### 动机

- `storyreview` 是审计里最后一块「有路由、无写入点」的解锁链族：`readStory` 对未入档条目只回空，`UnlockStoryGroup`（21 枚勋章）没有进度源。
- `charBuild` 24 条路由长期落在「审计未覆盖」清单里，是条件链（持有/精英化/训练状态/模板解锁）最集中的一族。
- `medalFinish` 事件时机在前两轮都因「完成事件端点契约没有 `pushMessage`」搁置，本轮要确认信封是否真的缺。

### 数据与证据

| 事实 | 值 | 来源 |
|---|---|---|
| 真实档 storyreview 规模 | 58 组 / 906 条 | `D:/develop/DoctorateTs/data/user/databases/1.json` |
| `story_table.storyId` ∩ `StoryReviews.InfoUnlockDatas[].StoryId` | 0 | 内容包实测（2.7.71） |
| `USE_ITEM` 剧情条数 | 132（只能碎片解锁） | `StoryReviews` 全表扫描 |
| 悖论模拟关卡 | 316 关，全部恰一条 `AWAKE` 条件 + `StageGetTime` | `handbook_info_table.HandbookStageData` |
| `char_patch_table.UnlockConds` | 仅阿米娅 2 条（`main_08-16` / `main_14-20` PASS） | 同上 |
| 客户端 push 基类 | `PlayerDeltaResponse` / `PlayerInitResponse` 字段 `pushMessage` | 2.7.71 C# 反编译 |

### 实现

| 切片 | 改动 | 关键点 |
|---|---|---|
| 128 | `story_review.rs`（+130/-?）、`shard/lib.rs`（+21） | `package_story_group` 按内容包反查组；`read_story` 事件驱动补建 `{id,uts,rc:1}`；`USE_ITEM` 拒绝播种；`unlock_story_by_coin` 组缺失补建；WAL op103 先写、重放用 `record.ts` |
| 129 | `battle.rs`（+94）、`char_growth.rs`（+9）、`char_ops.rs`（+41）、`specialization.rs`（+21/-4） | addonStage 悖论门控（持有/AWAKE/开放时间/入口互斥）；逐阶精英化；专精训练状态机；模板 `UnlockConds`；满级券不扣 |
| 130 | 无代码，新增 `docs/research/medal-finish-push-spec.md` | 12 个 battleFinish 与 gacha/checkin/charBuild 响应类均支持 `pushMessage`；生成器零改动；官方口径无抓包 ⇒ 只固化 Phase1 清单 |

### 验证

| 探针 | 断言 | 覆盖 |
|---|---|---|
| `tmp/slice-storyreview/probe.mjs` | 22 | 真实档 58 组 906 条逐字节不变；播种幂等 / 未知 id / `USE_ITEM` 门控 / 已存在条目 rc+1；碎片补组后勋章 0/6→1/6；`STAGE_CLEAR` 反例；SIGKILL 重放不双写 |
| `tmp/slice-charbuild/probe.mjs` | 34 | 真实档 `troop.chars`/`building.rooms` 不变；跳阶拒绝；模板解锁正反例；专精正反例；持有/AWAKE/直开门控；SIGKILL 重放 |
| `tmp/qa5/probe_rev.mjs` | ≥20（独立） | 两条线的反向用例（QA5） |

延迟：`readStory` 未命中时遍历 491 组 / 2061 条，单次 <1ms（阅读事件路径，不在热循环）；`battleStart` / `evolveChar` / `completeUpgradeSpecialization` 未新增数据加载开销（复用既有 `Package` 缓存）。质量门：`cargo build --workspace --all-targets` 0 warning、release 构建通过、`contract.ps1 -Check` = 310 endpoints / 348 service codes / 309 covered / 348 type mappings。

### 教训

1. **「路由不写档」不等于「官方不写档」**：storyreview 的写入时机只能从真实档 `uts` 形状倒推（成对同秒=通关时按关写），本实现退一步用 `readStory` 事件代理；宁可少补，也不能在登录期回算补出没看过的剧情。
2. **条件链要按「写侧入口」逐个审**：addonStage/evolve/specialize/changeCharTemplate 这类入口一旦漏校验，损失是材料与首通奖励（白嫖），比读侧判定错误更直接；本轮 5 个 BUG 全部属于此类。
3. **WAL 重放必须存事件时间而不是重算**：storyreview 的 `uts` 若在重放时取 `now`，重启后档内形状就会漂移；重放一律用 `record.ts`。
4. **「先拒后扣」是防白嫖的统一顺序**：满级券、跳阶、空训练位三处都改成「判定不通过直接返回、不触库存/不写状态」，避免失败路径留下半扣。
5. **信封可行性 ≠ 语义正确性**：medalFinish 的 `pushMessage` 三个响应基类都支持、生成器也零成本，但官方到底在哪些事件推、推哪些勋章没有一手证据（Lua 与 Express 口径冲突），所以只调研不落代码——工具能力齐备不代表可以猜口径。

## 第一百三十一切片（medalFinish 完成事件即时推送：Phase 1 公开招募）

### 动机

- 「首次达成推 medalFinish」的通道在第一百一十六切片就有，但只在下次 `syncData` 回算时补推；`docs/research/medal-finish-push-spec.md` 已证明信封可行、成本低，因此按 spec §11 先把招募族改成完成事件同响应推送。

### 数据与证据

| 事实 | 值 | 来源 |
|---|---|---|
| 1679 枚勋章中「累计型 + 非空 MedalRewardGroup」 | 仅 2 枚（`medal_player_recruitcount_03/_05`） | 内容包 `medal_table.MedalList` 全表扫描 |
| `pushMessage` 基类 | `PlayerDeltaResponse` / `PlayerInitResponse` | 2.7.71 C# 反编译；客户端 `MedalToastTrigger.cs:76` 对任意 id 生效 |
| 契约改动量 | 1 个 `compat` 字段（生成器无需改） | 现有 `/medal/rewardMedal`、`/charBuild/addonStory/unlock` 先例 |

### 实现

| 文件 | 改动 |
|---|---|
| `crates/dtnext-rules/src/medal_progress.rs` | 新增 `settle_event_counter_medals(state,pkg,now,template)`：冻结基线 + 计数器 → 只结算 `fts<=0` 且达标的章（写 `val=[[progress,target]]`、`fts=now`），新达成 id 落 `pendingFinished`，返回带奖励组 id |
| `crates/dtnext-rules/src/recruit.rs` | `FinishOutcome` 增 `finished_medals`；`finish_normal_gacha` 在 `record_recruit` 后结算 |
| `crates/dtnext-shard/src/lib.rs` | `recruit_finish` 组装 `medalFinish` push 并传入响应（重放路径不变、不推） |
| `contracts/endpoints.json` + `generated.rs` | `/gacha/finishNormalGacha` 响应加 `pushMessage`（`finish_normal_gacha_body` 多一个 `&[u8]` 参数） |

### 验证

`tmp/slice-medal-push/probe.mjs` **23 断言全绿**：A 基线 299 的 `_03` 一次招募 → `val=[[300,300]]`、`fts=冻结时间`、`rts=-1`，同响应 push 恰一条、delta 含勋章修改；第二次招募/syncData 均不重复推、两次同步勋章区逐字节一致；SIGKILL 重启保持且 stderr 空。B `_05`（基线 999）同理；C 全达成无 push；D 未同步直接 finish 也能事件内冻结基线；E 无奖励组章点亮只写状态不推；F 真实档招募不改变任何勋章。

开销：事件路径只多一次 `medal_defs` 缓存查表 + 10 枚 `RecruitCount` 候选遍历（缓存命中后为纯内存比较），未单独压测 `finishNormalGacha`；`syncData` 路径不变。质量门：`cargo build --workspace --all-targets` 0 warning、release 通过、`contract.ps1 -Check` = 310 endpoints / 348 service codes / 309 covered / 348 type mappings。

### 教训

1. **推送要落在「能确定性判断达标」的事件上**：招募完成是服务端唯一能自己算清楚的奖励组章事件，所以先做它；其余 battleFinish 端点没有达成数据，硬推只能造假。
2. **事件侧点亮必须落 `pendingFinished`**：集齐章的输入是「前置章本轮首次点亮」，事件路径写了 `fts` 却不落标记，集齐章就永久不结算（QA4 M1 的同一个坑）。
3. **重放口径优先于响应**：WAL payload 零改动、重放确定性重算 + `fts>0` 跳过，既保证状态一致又天然不重复推送；新增字段反而会带来旧 WAL 兼容负担。
4. **契约加推送字段的成本已经很低**：生成器支持 `compat` json 字段后，加 `pushMessage` 只是 1 个字段 + 1 个 `&[u8]` 参数，计数不变，不需要新机制。
## 第一百三十二切片（活动/沙盒可回算勋章 5 模板）

### 动机

- 剩余 118 个未支持勋章模板里，`activity-medal-implementation.md` 判定出 6 个活动模板 + 2 个相邻模板可以只读存档回算；本轮先落真实档可零差异对拍的 5 个（5 枚）。

### 数据判据

| 模板 | 存档源 | 参数形态 | 真实档 |
|---|---|---|---|
| `ActivityUnlockSiracusaArea` | `siracusaMap.area` 值 > 0 计数 | `[9 个 area; 9]` | 9/9 |
| `ActivityLikeOperaComment` | `siracusaMap.opera.like` 键数 | `[10]` | 10/10 |
| `ActivityTechTreeActive` | `deepSea.techTrees` 求交 | `[tech_1..5; 5]` | 5/5 |
| `ActivityTreasureGain` | `deepSea.treasures` 求交（参数 `_rep` 归一） | `[36 个 *_rep; 36]` | 36/36 |
| `CharmUnlock` | `charm.charms` 求交 | `[48 个标志物; 48]` | 48/48 |

### 实现

- 全部落在 `crates/dtnext-rules/src/medal_progress.rs` 的 `evaluate_progress` match 分支（约 120 行），复用既有「目标位沿用存档 / 只增不减 / 达成才建条目 / `fts>0` 冻结」框架；无事件、无 WAL、无契约改动。

### 验证

`tmp/slice-medal-area/probe.mjs` **55 断言全绿**：A 真实档 5 枚 `{val,fts,rts}` 逐字节不变、勋章键集不增不减、二次同步稳定、stderr 空；B 半程档只增不减（5/9、3/10、3/5、30/36、40/48）且不提前点亮、二次同步稳定；C 条目缺失但分区已满 → 5 枚全部按达成补建 `val=[[目标,目标]]`/`fts=1760000000`，kill -9 重启后不变、stderr 空。质量门：`cargo build --workspace --all-targets` 0 warning、release 通过、`contract.ps1 -Check` 310/348/309/348。

延迟（release，用例 C 同进程 40 次）：`syncData` p50 28.54ms / p95 32.72ms（比第一百一十六切片的 22.7ms 略高，量级相同，属机器负载波动；本轮新增分支只读一个分区对象，未做额外全表扫描）。

### 教训

1. **参数命名与存档键可能不对称**：`ActivityTreasureGain` 参数全带 `_rep`、存档键是基名（且另存 6 个 `_rep` 变体），不归一就会把已达成的真实档算成 0。
2. **「真实档零差异」对已达成勋章是弱检查**：`fts>0` 直接跳过回算，真实档 5 枚全达成，只测 A 会漏掉计算逻辑本身错（首轮 treasure 分支就是靠合成的「半程档/补建档」才暴露）。
3. **合成档要按真实存档的形状造**：第一次把 treasures 造成 `_rep` 键，等于把「错误假设」写进测试，失败信息指向实现而非测试；先 dump 真实键形状再写种子。
4. **半程与补建要分开测**：半程条目走「更新已有 val」，缺失条目走「达成才建」，两条路径的边界（`current.is_none() && progress < target`）必须各有一组断言。

## 第一百三十四切片（活动/矢量突破勋章 10 模板：事件族 P1）

### 动机

- `docs/research/activity-medal-implementation.md` 把剩余 118 个未支持模板分成「可回算 / 需事件 / 无数据源」，其中「需事件」P1 的 10 个模板（18 枚）不需要新路由，统计源本来就在 `battleData.stats` 里；本轮把这批一次落完，引擎支持模板 61 → 71、覆盖 1429 → 1447 枚。

### 数据判据

| 模板 | 枚 | 参数形态 | 数据源 | 判定方式 |
|---|---|---|---|---|
| `ActivityPassStageWithSimpleTokenCountMore` | 2 | `[活动,门槛,关卡,统计键,目标]` | `extraBattleInfo` | 单场 Flag，`val=[[1,1]]` |
| `ActVecBreakV2LevelSimpleEventAtLeast` | 4 | `[活动,门槛,关卡,统计键,至少数]` | `extraBattleInfo` | 单场 Flag |
| `ActVecBreakV2PassStageWithEnemyKilled` | 1 | `[关卡,敌人,计数类型,目标]` | `enemyStats` | 单场 Flag（`FALLDOWN`） |
| `ActVecBreakV2PassStageWithSkillUsed` | 1 | `[关卡,统计键,目标]` | `extraBattleInfo` | 单场 Flag |
| `ActivityKilledTotal` | 3 | `[活动,敌人清单,目标]` | `enemyStats` | 累计，只数 `HP_ZERO` |
| `ActivityBattleHeal` | 1 | `[活动,目标]` | `stats.totalHeal` | 累计 |
| `ActivityCutTree` / `ActivityConfinementTotal` / `Act25SideSimpleEventAtLeast` | 3 | `[活动,统计键,目标]` | `extraBattleInfo` | 累计（关卡已下架，静态核对） |
| `ActVecBreakV2SimpleEventAtLeast` | 3 | `[活动,未解析参数位,统计键,目标]` | `extraBattleInfo` | 累计 |

### 实现

- `crates/dtnext-rules/src/medal_progress.rs`：`activity_flag_done`（4 个 Flag 模板在 `battle_template_done` 头部先行分流，因为它们的 `param[0]` 是活动 id 而不是门槛）、`stage_belongs_to_activity`（前缀 → `stage_table.ZoneId` → `activity_table.ZoneToActivity`）、`activity_cumulative_gate`（活动归属 + 活动窗口 + `completeState>=2`）；`cumulative_target` / `counter_key` / `cumulative_battle_delta` / `evaluate_progress` 各加 6 条分支。
- `crates/dtnext-rules/src/battle.rs`：`battle_stats_payload` 由二元组改三元组，带出 `stats.totalHeal`；`BattleMedalStats` 增 `total_heal` 字段。
- WAL 与契约零改动：op210 payload 仍是 `{medalIds,counters,vals}`，重放时 `cumulative_battle_delta` 用 `record.ts` 重新门控，确定性成立。

### 验证

`tmp/s134/probe.mjs` **63 断言全绿**（Node 24 自起服务 + 每用例独立 `log_dir`）：

| 组 | 冻结时间 | 覆盖 |
|---|---|---|
| A | 1756500000（act35side 复发窗口） | 两枚 `ActivityPassStageWithSimpleTokenCountMore` 分别点亮、不同关不点亮、重复通关幂等 |
| B | 1791500000（act3break） | 单场 Flag `[[1,1]]`、`ActVecBreakV2SimpleEventAtLeast` 累计 `[[5,5]]`、kill -9 重放不变 |
| C | 1748000000（act1break） | `FALLDOWN=3` 敌人计数、`sktok_trbox_1=3` 技能/宝箱统计各自点亮 |
| D | 1768000000（act48side） | 非活动关同数据不计数；20 杀不建半程条目、50 杀补 `[[50,50]]`；治疗 500000 补 `[[500000,500000]]` |
| E | 1770000000（窗口外） | 同场战斗 applied 但两枚均不创建 |
| F | 1760000000（真实档） | 旧活动半程条目（`12d0_01` 25/50、`15d0_02` 58/100 等）逐字节不变 |

各 case stderr 均 0 字节；延迟（release，同进程 20 次）`syncData` p50 20.13ms / p95 25.30ms。

### 教训

1. **活动参数位与既有族不兼容**：`ActivityPassStageWithSimpleTokenCountMore` 等 4 个模板的 `param[0]` 是活动 id，直接套用「gate/stage」通用解析会把 `act35sre` 当数字解析、静默判否；必须按模板在函数头分流，并在注释里写清两种布局。
2. **stage 开放窗口 ≠ 活动窗口**：`act35side_*` 是复发关，`StageValidInfo` 只覆盖 1756065600..1756929599，而活动窗口更宽；探针的冻结时钟要落在**两者交集**，否则 battleStart 直接 result 1。
3. **活动归属要留两级回退**：新式关卡 id 前缀能反推活动，旧式（如 `act1break_02`）只能靠 `stage_table.ZoneId` 查 `ZoneToActivity`；只写前缀会漏掉一半。
4. **`seed_save` 必须是裸 user 对象**：`PlayerState::from_save_json` 走 `split_top_object`，写成 `{user:{...}}` 会得到顶层分区 `user`、`status.ap` 缺失，所有 battleStart 都 result 1（本轮排查花了最久）。
5. **累计族半程不建条目是统一口径**：`counter` 有值但未达标时只在 `dnExt` 记账，不往 `medal.medals` 写半程条目；否则真实档会凭空多出条目，这也是 D 组反例（20 杀）存在的意义。

## 第一百三十五切片（活动/沙盒勋章 P2 三模板：角色卡片 / 自走车装备 / 核心突破限时）

### 动机

- 活动勋章盘点（`activity-medal-implementation.md`）里 P2 剩下三个「只读存档、但口径要裁决」的模板（6 枚）。它们的共同点是：官服 val 是**事件时点冻结值**，而存档里只有最终快照。

### 数据判据

| 模板 | 枚 | 参数形态 | 存档源 | 官服 val | 回算值得 |
|---|---|---|---|---|---|
| `ActivityFinishCharCardTask` | 2 | `[7]` / `[10]` | `siracusaMap.card.*.taskRing[].state` | `[[7,7]]` / `[[10,10]]` | 「全部 ring.state==3」的角色数 = 10 |
| `GainCarAccessories` | 2 | `[34 件装备清单, 20/30]` | `car.accessories` | `[[20,20]]` / `[[30,30]]` | 清单求交 = 34 |
| `ActVecBreakV2PassStageBeforeTime` | 2 | `[活动, 3, 12 关清单, deadline]` | `dungeon.stages[id].state` | 无条目（未达成） | 清单内 3★ 关数，目标 = 清单长度 |

### 实现

- `crates/dtnext-rules/src/medal_progress.rs::evaluate_progress` 三个分支（约 100 行）：`GainCarAccessories` 复用 `split_stat_list` + 对象键求交；`ActivityFinishCharCardTask` 逐卡判断 `taskRing` 全 `state==3`（空 ring 跳过）；`ActVecBreakV2PassStageBeforeTime` 用 `param[3]` 作截止时间、`now > deadline` 直接 `return None`。
- 无事件、无 WAL、无契约改动；`fts>0` 冻结让真实档两族零差异。

### 验证

`tmp/s135/probe.mjs` **50 断言全绿**（Node 24 自起服务，只用 syncData，不需要 AES 战报）：

| 组 | 覆盖 |
|---|---|
| A | 真实档 6 枚 val/fts 逐字节不变、勋章总数不变、二次同步稳定 |
| B | 自走车 18 件半程不建条目 → 21 件 `[[21,20]]` → 34 件两枚一次点亮 |
| C | 角色卡片 7 人 `[[7,7]]`、10 人 `[[10,10]]`、缺 `card` 分区不 panic |
| D | 核心突破 5/12 不建、12/12 截止前 `[[12,12]]`、截止后不建 |
| E | kill -9 重启后两枚 val 保持、两次启动 stderr 空 |
| G | 已有半程条目按新进度更新，未达标不补 `fts` |
| H | 截止边界：`now==deadline` 生效、`now==deadline+1` 不生效 |

延迟（release，同进程 20 次）`syncData` p50 39.18ms / p95 66.11ms（比上一轮 20ms 高，属机器负载波动；新增分支只做对象键与关卡 state 读取，没有全表扫描）。

### 教训

1. **官服 val 是事件时点快照，不是当前总量**：`[[7,7]]`/`[[20,20]]` 这类值在静态存档里永远对不上当前计数（10/34）。只能两种选择：复刻冻结语义（需要事件）或接受「达成正确、数值偏大」——选后者并写进文档，比硬凑一个假事件便宜。
2. **计数口径要用两条证据交叉**：`ActivityFinishCharCardTask` 用 `task.state==2` 得 7（看似吻合第一枚 `[[7,7]]`），但第二枚 `[[10,10]]` 无法解释；换 `ring.state==3` 后 10 与 GetMethod 文案同时吻合。单看一枚勋章会被巧合骗。
3. **目标位可能不在参数里**：`ActVecBreakV2PassStageBeforeTime` 参数只有 `[活动, 门槛, 关卡清单, deadline]`，目标就是清单长度；按「param 尾部即目标」的惯例写会拿 deadline 当目标。
4. **过期条件要返回 None 而不是 0**：返回 `(0, target)` 会把已有 val 改小（违反「只增不减」的下游假设）；返回 None 才是「本轮不处理」。
5. **探针不必总是打战斗**：这三族全是 syncData 回算，一个只用 HTTP syncData 的探针就能覆盖全部边界，比带 AES 战报的探针快一个量级。
## 第一百三十六切片（vector-break changeBuffList 校验对象：关卡 id → 战备 rune id）

### 动机

- 参与活动勋章 P2 调研时发现一处真错：crates/dtnext-rules/src/vec_break.rs 的 change_buff 用 stage_table 校验 buffList 的每个元素，而客户端 activatedBuff 的元素是战备 rune id（VecBreakV2SquadBuffItemModel 按 activity_table.TypeActVecBreakV2Data[赛季].BattleBuffDict 反查展示），changeBuffList 就是写这份列表的端点。按旧校验，客户端发来的每个合法 rune 都会被 400，端点真实不可用。

### 数据判据

| 赛季 | BattleBuffDict rune 数 | id 形态 | 参照 |
|---|---|---|---|
| act1break / act2break / act3break | 各 16 | actNbreak_rune01..16 | 勋章 act3break_055 的 unlockParam 用 act3break_rune01..08，同一套 id |

### 实现

- crates/dtnext-rules/src/vec_break.rs：新增常量 BATTLE_BUFF_FIELD = "BattleBuffDict" 与 fn season_buff_ids(package, activity_id) 返回 Vec<String>（season_detail → BattleBuffDict 键集合）；change_buff 改为按本赛季 rune 集合逐项 trim 后匹配，未知项 RuleError::bad_request；仍整表覆盖 write_activated_buff。
- 未改：WAL op207 载荷、契约 {activityId, buffList}、响应信封；defend_finish 首通把 stage_id push 进 activatedBuff 的旧建模保留（审计记 WEAK）。

### 验证

- tmp/s136/probe.mjs 22 断言全绿（Node 24 自起服务，frozen_time=1791000000 落在 act3break 窗口内，seed 删 activity 分区）：

| 组 | 覆盖 |
|---|---|
| A | 合法 rune01/02 落档、第二次整表覆盖清旧值、空列表清空、stderr 空 |
| B | 未知 rune、关卡 id（旧行为会接受）、未知活动、部分非法整体拒绝，均 400 且不改档 |
| C | 旧赛季 rune 合法；跨赛季 rune 拒绝 |
| D | kill -9 重启（snapshot=0 纯 WAL 重放）后两赛季 activatedBuff 保持、stderr 空 |
| E | snapshot_interval_ms=200 快照模式重启后保持 |
| F | PERF 40 次 |

延迟（release，同进程 40 次）changeBuffList p50 0.38ms / p95 0.77ms。

### 教训

1. 字段语义要看客户端拿它去查什么表：activatedBuff 名字像关卡与 buff 混用，唯一能定性的是客户端用它去 BattleBuffDict 反查；服务端自造的按 stage_table 校验不但错，还把端点变成必 400。
2. 参考实现同错也要按数据修：DoctorateTs 的 vecBreak 同样只做存在性校验，若以参考实现能跑为准就会放过这个真错。
3. 校验可以改，契约与 WAL 不要动：只换校验集合，请求形状、op207 载荷、重放路径全不变。
4. 错误文案要带具体 id：未知战备补给: act3break_01 让关卡 id 被拒这件事在日志里自解释。
5. 改错一侧不要做兼容分支：同时接受关卡 id 会把错误语义固化进存档，以后更难清。
## 第一百三十九切片（/gacha/buyRecruitSlot 招募位解锁条件）

### 动机

- economy 审计 D6 记「招募位不受办公室等级约束、`slotId<=existing` 可无限扩建」。查内容包 `gamedata_const.normalRecruitLockedString` 直接找到硬证据（4 条文案 = 4 个招募位）。

### 数据判据

| 槽位 | 解锁文案（内容包） | 服务端条件 |
|---|---|---|
| 0 / 1 | 通关0-2后解锁 | `dungeon.stages["main_00-02"].state >= 2` |
| 2 | 人力办公室2级后解锁 | `building.roomSlots[*]` 中 `roomId=="HIRE"` 的 `level >= 2` |
| 3 | 人力办公室3级后解锁 | 同上 `level >= 3` |
| >=4 | — | 400「招募位已达上限」 |

### 实现

- `crates/dtnext-rules/src/recruit.rs`：`MAX_RECRUIT_SLOTS=4`、`RECRUIT_UNLOCK_STAGE="main_00-02"`、`RECRUIT_SLOT_HIRE_LEVEL=[2,3]`；`hire_room_level` 扫 `building.roomSlots` 取 HIRE 最高等级；`check_recruit_slot_unlock` 在 live 路径（`tags.is_none()`）执行，重放路径（`tags` 带记录值）跳过。
- 未改：WAL op112 载荷 `{slotId,tags}`、契约、响应信封。

### 验证

- `tmp/s139/probe.mjs` **78 断言全绿**：真实档四槽全可买；0-2 未通关拒前两槽且不建槽；无办公室拒后两槽；办公室 2 级放开槽 2、3 级放开槽 3；乱序（跳过前两槽直接买槽 2）与越界槽 4 拒；缺 `slotId`/负数 400；kill -9 WAL 重放与 200ms 快照模式均保持；stderr 空。
- 延迟（release，40 次）buyRecruitSlot p50 0.72ms / p95 4.07ms。

### 教训

1. 解锁条件的权威证据常藏在 `gamedata_const` 的「文案表」里：`normalRecruitLockedString` 是客户端提示语，但它按槽位一一列出条件，等价于一张解锁表。
2. 「不扣费」不是缺陷：审计把「不查等级、不扣费」并列为问题，实际官方扩展招募位本就免费；核实一处后要拆开原判定，不要整条照修。
3. 重放路径不要重复做「时变校验」：建筑等级/关卡状态在重放时刻可能已变，校验要么基于记录值，要么直接跳过。
4. 有连续校验就够，不要额外发明编号规则：客户端只会按顺序点亮槽位，服务端保留 `slotId<=existing` 即可。

## 第一百三十七 / 一百三十八切片：危机助战勋章与矢量突破战备快照

### 动机

[]()medal 面「需战斗事件」的最后一组：危机族 `CrisisUseAssist` 12 枚 + `CrisisV2UseAssist` 5 枚，以及活动族 `ActVecBreakV2PassStageWithBuff` 1 枚。前者的数据源是每条危机战斗请求里的 `assistFriend`，后者的数据源是开战瞬间的 `activatedBuff` —— 都不是战报字段，必须在**请求侧**取。

### 数据判据

| 族 | 参数形状（内容包 medal_table） | 计数口径 |
| --- | --- | --- |
| `CrisisUseAssist` | `[rune_season_<n>_1, "5"]` | 该赛季危机战斗携带助战且结算成功一次 +1 |
| `CrisisV2UseAssist` | `[crisis_v2_season_<n>_1, "5"]` | 同上，且 V2 需 3 星（`completeState>=3`） |
| `ActVecBreakV2PassStageWithBuff` | `[门槛, 12 关清单, 目标数, 允许 rune 清单]` | 12 关各自**首通那场**的 rune 集合 ⊆ 允许清单 |

### 实现

| 位置 | 改动 |
| --- | --- |
| `crates/dtnext-net/src/server.rs` | 新增 `fn battle_assist_used(body: &[u8]) -> bool`：raw JSON 只读 `assistFriend`（Null/缺失/空串 → false）；两处 crisis battleStart 收 body |
| `ShardRequest::CrisisBattleStart/CrisisV2BattleStart` | 各加 `used_assist: bool` |
| `crates/dtnext-rules/src/crisis.rs` | `v1_battle_start`/`v2_battle_start` 把 `usedAssist` 写进 pending；V1 finish 有 pending 即计数、V2 settle 仅 cleared 计数 |
| `crates/dtnext-rules/src/medal_progress.rs` | `counter_key` 两个新模板按 `模板|赛季` 分桶；`pub fn record_crisis_assist`；`evaluate_progress` 目标取 `param[1]` |
| `crates/dtnext-rules/src/vec_break.rs` | `fn buff_snapshot`（`activatedBuff ∩ season_buff_ids` 白名单，滤掉 `defend_finish` 注入的 stageId 脏元素）、`fn record_medal_clear`（每关只写第一条）、`record_medal_clear` 入 `dnExt.vecBreak.medalClear.<stageId>` |
| `medal_progress.rs` | 新分支 `ActVecBreakV2PassStageWithBuff`：逐关 `stored_medal_clear ⊆ allowed` 才计数 |
| `crates/dtnext-shard/src/lib.rs` | crisis start 透传 `usedAssist` 并进 WAL；vecBreak start/finish payload 带 `buffSnapshot` / `firstClear` / `medalClearSnapshot`，重放读回 |

### 验证

| 组 | 断言 | 覆盖 |
| --- | --- | --- |
| 137 | 171 | 真实档 17 枚逐枚 `{val,fts,rts}` 零差异（4 枚未达成保持 null）；4 次不亮 / 5 次点亮 / 6 次冻结；未用助战不亮；V2 失败战不计数；kill -9 重放不翻倍；两次 sync 稳定 |
| 138 | 54 | 真实档首同步零变更；12 关全首通 `[[12,12]]`；重复通关不计数；带非法 rune 的第 12 关不点亮且重打不可补救；半程不建条目；坏/缺快照不 panic；dnExt 不泄漏；存档脏元素保留（证明过滤在快照侧） |

延迟：`syncData` 均值 16.9 ms（137 档）／23–28 ms（138 档）；`battleStart` +1 字段无感；12 关连续首通 57 ms。

### 教训

1. **未在契约里声明的继承字段，用 raw body 只读取值**：`assistFriend` 在客户端基类里，契约没写；沿用 V2 battleFinish 先例取一个 bool，比扩契约稳（扩契约会把「客户端可能不发」变成硬失败）。
2. **「当前值 ≠ 当时的输入」时就要快照**：`activatedBuff` 只保留最新一份，若在 finish 时才读，玩家中途换 buff 就会污染历史首通。
3. **快照要和白名单求交**：存档里 `activatedBuff` 混着 `defend_finish` 写进去的 stageId，直接当 rune 计数会造出假元素。
4. **同一模板族的口径可能不同**：V1 没有战报、只能「有 pending 即计数」，V2 有战报星级、必须 3 星；两者写在同一段代码里会互相带错。
5. **两侧探针都要自清 case 目录**：137 的 171 条断言里有 12 条读真实档，若 case 目录复用上一轮生成的 `state.redb`，真实档断言会被污染成假通过。

## 第一百四十 / 一百四十一 / 一百四十三 切片（2026-11，抽卡井 / 商店窗口 / 成长勋章）

### 动机与数据

| 切片 | 原判定 | 权威证据 |
| --- | --- | --- |
| 140 联动 120 井 | economy D5 MISSING；D4 记「井参数硬编码」 | 内容包 9 个 LINKAGE 池（老式 `guaranteeTarget6Count=120` 6 个 + 新式 `loopTarget6Count=120` 3 个）、8 个 ATTAIN 池 `attainRare6Num=1`；官服档 `must6Count = 120 - gacha.normal[pool].cnt` 逐池吻合；客户端 `RecruitGachaRule3601` / `RecruitGachaRuleLinkAgeLoop` / `RecruitGachaAttainRare6` |
| 141 商店窗口 | economy D3 DEV | 第六十九切片把过期窗口整体顺移到 now±N 天；内容包 63 张表无 `shop_table`，High/Classic/Extra 无官方清单与周期 |
| 143 成长勋章 | 未支持模板 | `medal_table.MedalList` 的 `CharSkillCount` 7 / `CharEvolvePhase` 2 / `GainSixStarGroupPoint` 6；真实档 `mainSkillLvl>=7` 恰 134 与官服 `val=[[134,200]]` 吻合 |

### 实现

| 文件 | 改动 |
| --- | --- |
| `crates/dtnext-rules/src/gacha.rs` | `LinkageWell` + `linkage_well`/`linkage_read`/`linkage_force_target`/`finish_linkage`/`advance_attain_count`；`pull_one` 按 `ordinal=pity.cnt+1` 强制目标 6★ 并推进 `gacha.linkage`/`gacha.attain`；`ensure_pool_rule_detail` 兜底详情文案 |
| `crates/dtnext-rules/src/shop.rs` / `shop_buy.rs` | 新增 `good_window_open`（三态 + `now==end` 开放）与 `retain_open_goods`，列表改为过滤；两条直购路径共用；删 `shift_expired_windows` / `extra_good_window_open` |
| `crates/dtnext-rules/src/medal_progress.rs` | `evaluate_progress` 三个分支：数技能等级 / 按 charId 判精英 2 / 读 `dungeon.sixStar.groups.<group>.point` |

### 验证

| 组 | 断言 | 覆盖 |
| --- | --- | --- |
| 140 | 116 | 真实档 gacha 全量零差异；119 不强制 / 120 强制 `char_456_ash`；循环井 `count` 重置；ATTAIN 上限；`getFreeChar` 299 拒 / 300 发 / 重复拒；kill -9 不翻倍 |
| 141 | 66 | 过期不下发；窗口内与静态表逐项一致；两次列表逐字节一致；过期直购拒绝；合法购买扣费发货；`now==end` 边界；kill -9 持久 |
| 143 | 54 | 真实档 1190 枚零差异；删条目重建 `[[134,1..100]]`；全员 7 级点亮 06/07；进化 E1/E2 分界；`sixStar` point 7/15 分界；kill -9 稳定 |

延迟（n=40）：getPoolDetail p50 0.52 / p95 0.60 ms；advancedGacha p50 0.56 / p95 0.71 ms；`getHighGoodList` p50 0.67-0.76 / p95 0.90-0.95 ms；`getExtraGoodList` p50 0.41-0.47 / p95 0.56-0.62 ms；`syncData` p50 22 / p95 36 ms。

### 教训

1. **审计结论也会过期**：D4 早在 42802c2 就数据化了，文档没跟着改，接着按「硬编码」去修会白改一遍。修前先 `grep` 代码确认真实现状。
2. **「整体顺移窗口」是用假数据掩盖缺数据**：它让过期商品永远在售，还抹平了真实上架窗口；正确做法是 fail-closed（数据缺失就不下发），并把数据缺口写进文档。
3. **井是按「第 N 抽」而不是「再抽 N 次」**：官服 `must6Count = 120 - cnt` 是展示用的剩余数，判定必须用 `ordinal`，否则中途导入存档会偏一抽。
4. **回放路径必须和 live 走同一段账本推进**：`pull_one` 的 recorded 分支跳过随机但保留 `write_pity`/`advance_attain_count`/`finish_linkage`，才能保证 kill -9 重放不翻倍也不丢井。
5. **真实档「零差异」对 `fts>0` 的章是弱检查**：143 的 5 枚已达成章直接跳过回算，真正暴露计算问题的是「删条目重建」和「全员 7 级」两个合成用例。
## 第一百四十四切片（集成战略静态族勋章 5 模板 28 枚）

- 动机：勋章盘点 A 档 TOP5 第 2 项。这 5 个模板的数据源 `rlv2.outer` 由本仓尚未实现的 rlv2 玩法端点写入，但引擎侧只需读现存分区做纯回算——先落地不会造假进度，导入官服档与将来端点写入后自动生效。
- 数据：28 枚参数均为 `[主题, 目标]`；等级换算唯一非直读项，按内容表 `roguelike_topic_table.Details.<theme>.Milestones[].{Level,TokenNum}` 取 tokenNum ≤ `bp.point` 的最高 Level。硬 oracle 来自官服档：rogue_1..4 的 `bp.reward` 键数 155/170/155/140 与 `bp.point` 55000/61000/55000/49000 的换算等级逐枚相等。
- 实现：`medal_progress.rs` 新增 `Rlv2Theme` 快照 + `load_rlv2`（一次读 `rlv2.outer` 全部主题）+ `rlv2_bp_level` + `evaluate_progress` 五分支；复用「半程不建条目 / 进度只增不减 / fts>0 冻结」，无事件、无 WAL、无契约改动。
- 验证：`tmp/s144/probe.mjs` **99 断言全绿**（A 真实档勋章分区逐字节不变 + 20 枚冻结 + rogue_5/6 不建 + 二次稳定；B 零进度整分区不变；C/D 五模板半程/恰好达标逐项分界；E 既有条目半程只更新 val、到目标点亮；F SIGKILL 保持；无奖励组不推）；syncData p50 18.06-21.47ms / p95 20.85-26.44ms（三次 fresh 复跑）。
- 教训：
  1. **只读分区可以先落地**：数据源由未实现端点写入时，只要计算是纯函数、缺失分区时进度为 0 且半程不建条目，就不会制造假进度；这比等整条玩法链路便宜得多。
  2. **优先找与勋章无关的硬 oracle**：本切片的 `bp.reward` 键数本身就是等级，直接校验了「point 是累计点数、等级=阈值最高 Level」，比官服 `val` 的冻结值（211/226/...）更有判别力。
  3. **冻结语义会掩盖阈值错误**：20 枚已达成章 `fts>0` 直接跳过回算，真实档必然零差异；必须用合成存档打 199/200、64/65 这种恰好分界，才能证明阈值换算写对了。
  4. **模式口径写在 GetMethod 文案里**：「常规行动或实践者列表/月度小队下」直接排除了 EASY/CHALLENGE/HARD；不要因为存档里 EASY 结局更多就扩大计数范围。
  5. **探针必须自清 `log_dir`**：分片状态（WAL/快照）按 uid 存在 `log_dir` 下，跨轮复用同一 tag 目录会让第二轮直接加载上一轮已物化状态，掩盖「首次同步」行为。

## 第一百四十五切片（生息演算 Sbv2 静态勋章 9 模板 10 枚）

- 动机：勋章盘点 B 档沙盒族里「只读导入档分区即可回算」的部分。真实档 `sandboxPerm.template.SANDBOX_V2` 为空（Sbv2 12 枚里 9 枚是已达成冻结值），但参考存档 `D:/develop/ref/LocalArknights/user.json` 带完整 Sbv2 分区，可当字段 oracle。
- 数据：`base.baseLv` / `quest.complete`（精确含 `mainline3c`）/ `cook.book` / `main.stage.node[*].building[].key` / `riftInfo.difficultyLvMax`（键是陌域地图 id、值是最高通关难度）/ `build.animal`（参数 id 是 `sandbox_1_animal_*`）/ `tech.unlock` / `main.game.day` + `status.isChallenge` / `base.bossKill`。
- 实现：`medal_progress.rs` 两个读取器 `sandbox_v2_topic` / `sandbox_v2_topics` + `evaluate_progress` 九分支；`Sbv2PassRiftCount` 与 `Sbv2BattleFinishWithChar` 按无数据源跳过；无事件、无 WAL、无契约改动。
- 验证：临时 Rust example 探针 **61 断言全绿**（真实档 26 枚沙盒章零差异、全场变更仅 `medal_player_joingame_06`；九模板半程/达标正反例；`build.animal` 不夹目标；无分区不 panic；二次同步稳定；半程条目只改 val）；release 构建 syncData first 28.86ms / steady 14.08ms（debug 构建 first 284ms / steady 183ms）。
- 教训：
  1. **真实档分区为空不等于没有 oracle**：参考实现仓里的 `LocalArknights/user.json`、`OpenBachelorS/data/sandbox_tmpl.json` 都是带真实字段结构的存档样本，虽然勋章 `val` 不可用，但读取口径可以逐字段校准——比只靠参考实现猜测可靠得多。
  2. **参数命名空间是语义证据**：`Sbv2CatchAnimal` 的参数是 `sandbox_1_animal_*`，节点上待捕的却是 `enemy_*`，这一条就推翻了参考实现「扫节点 enemy 计数」的口径；看参数值长什么样，比看参考实现代码更快定位正确数据源。
  3. **字段形状要先打印再写代码**：`difficultyLvMax` 的键不是 `difficulty_3` 而是 `hunt_dungeon_1`/`random_dungeon_1`，值才是难度等级；不先 dump 结构就按参考实现的 `contains_key` 写，会得到一个永不点亮的章。
  4. **无数据源的枚数要敢跳过**：`Sbv2PassRiftCount` 找不到探索次数，强行用键数或值求和都会误点亮；按「不做 + 记录原因」处理，比留一个假实现干净。
  5. **Rust example 探针足够做引擎级验证**：直接 `Package::open` + `PlayerState::from_save_str` + `refresh_medals`，不用起服务/端口，编译一次后反复合成存档；缺点是首次 `cargo run` 要 280ms 级。

## 第一百四十六切片（危机 V1 兑奖 · V1/V2 商店取证：维持 MISSING，附带修 BUG-1）

- 范围：只读取证 + 固化基线，探针 `tmp/s146/probe.mjs` 119 断言（D 内容包 25 / A 真实档 20 / B V1 兑奖与商店 40 / C V2 confirmMissions 34）。
- 结果：V1 三兑奖 `items` 恒空、V1/V2 `getGoodList` 恒空，两处均无权威奖励/商品目录（63 张表无危机商品表、整包 323 文件扫 `good_rs_`/`good_cs_` 零命中）⇒ 维持 MISSING；V2 `confirmMissions` 有发奖，但币 bundle 被重复计入（见第一百四十九切片）。
- 性能：syncData p50 24.4ms / p95 28.4ms（debug 构建，探针服务端）。
- 教训：
  1. **MISSING 的定案证据要扫整包，不要只扫疑似表**：`good_rs_`/`good_cs_` 在 323 个文件里 0 命中，比逐表猜测更能定案；「这张表里没有」与「整个数据包里都没有」是两种强度的结论。
  2. **无授权抓包里的完整目录不能当权威数据源**：结构再完整也只是别人的抓包，采用它就等于把「推测」写成「官方口径」，将来无法回溯。
  3. **取证切片也要写探针**：把「现在的行为」固化成断言，否则半年后重查要从零开始；基线探针同时是后续修复的回归网。
  4. **顺手发现的缺陷不要吞下去**：BUG-1（响应 600 / 实到 300）在取证时只做记录不做修改是对的（保持取证切片零产品改动），但必须立刻转成修复切片，否则取证报告就成了「已知坏点清单」。

## 第一百四十七切片（生息演算 Sbv3 静态勋章 6 模板 6 枚）

- 范围：`crates/dtnext-rules/src/medal_progress.rs`（`sandbox_v3_topic` + `evaluate_progress` 六分支），探针为临时 Rust example（跑完已删）。
- 数据：真实档 `sandboxPerm.template.SANDBOX_V3` 为空；字段 oracle 用参考存档 `SANDBOX_V3.sandbox_2`（`base.level=12`、`debris` 43、`cookbook` 21、`tech.unlock` 57、`difficulty_0..5` 全 2 星、`quest.complete` 只有 questLine id）。
- 性能：release syncData first 35.9ms / steady 15.9ms；54 断言（与第一百四十八切片合并）。
- 教训：
  1. **同一数据域的第二半（Sbv3）不要照抄第一半（Sbv2）的字段名**：`base.baseLv` 变 `base.level`、`cook.book` 变 `inventory.cookbook`，先 dump 结构再写分支。
  2. **questLine id 与任务 id 是两个命名空间**：`quest.complete` 存 `mainline4`，勋章参数却是 `mainline4_7`，不做映射就永远不亮（下一轮被 QA9 抓到）。
  3. **数据层缺嵌套字典读取器是硬边界**：`baseTrapData[].trapType` 读不到时，先用「命名约定 + 注释标注」落地，别为了一个字段改数据层 ABI。
  4. **没有终身字段的模板要敢写「不做」**：`current.save` 只覆盖当前局，强行回算会造出假进度；记录跳过原因比塞一个假实现干净。

## 第一百四十八切片（沙盒勋章语义按官方存档修正）

- 范围：只改 `medal_progress.rs`（+138/−62）：Sbv2 四处修正 + Sbv3 questLine + 新增 `Sbv3DeployBuilding`；探针 54 断言（真实档 + 官方真实抓包 `1002.json` + 参考档删条目重算 + 12 组合成正反例）。
- 性能：release syncData first 35.9ms / steady 15.9ms；单次回算无热点。
- 教训：
  1. **`fts>0` 冻结会完整掩盖错误回算**：真实档沙盒分区为空、10 枚已达成全部直接跳过，旧口径「零差异」跑绿毫无意义；必须用「带真进度的官方抓包」或「删条目重算」才能暴露。
  2. **同一档案字段可以同时是「证据」和「陷阱」**：`build.animal` 满仓让旧实现看起来能跑，但官方真实档该项全 0、进度在兽栏 `node.animal` —— 参考存档是结构 oracle，不是语义 oracle。
  3. **同名不同域要显式区分**：`hunt_dungeon_1`（狩猎陌域）与 `random_dungeon_1`（百变陌域）在同一个 `difficultyLvMax` 字典里，混算就会误点亮。
  4. **前置数据缺失要 fail-closed**：`Sbv3DeployBuilding` 参数 kind 不是 `DECORATION` 直接返回 None、不建条目，比「猜一个计数」安全。
  5. **审计文档与代码必须同轮同步**：`mission.md` 的旧口径描述会诱导下一轮照着错的口径修，修正切片就该顺手改文档（本轮细节 23 补修正说明、细节 24/25 重写）。

## 第一百四十九切片（危机 V2 confirmMissions 重复发币修复）

- 范围：`crates/dtnext-rules/src/crisis.rs`（+7/−2）；探针 `tmp/s149/probe.mjs` 106 断言。
- 性能：syncData p50 31.8ms / p95 33.2ms（探针服务端，真实档 seed）。
- 教训：
  1. **「记档」与「发放」必须二选一**：`shop.coin` 已经记了币，再把同一 bundle 交给通用发放管线就是双写；通用管线的默认分支对未知类型 `inventory_add`，错误会静默变成库存里的假物品。
  2. **响应合并逻辑会放大错误**：合成条目与发放结果按 id+type 合并，把「写两次」放大成「客户端看到 600」，比单看状态更早暴露——先看响应数字，再对状态。
  3. **`ensure_*` 补缺省键会让「无操作」产生 delta**：写回前先问「这次真的改了什么」，没有迁移就不写，真实档空调用才能逐字节零差异。
  4. **重放复用同一函数是最好的修复红利**：不改 WAL 格式、不改 shard 接线，kill -9 重放的 `shop.coin` 自动不翻倍；改重放臂才是需要额外验证的高危路径。
  5. **取证切片发现的问题必须当轮闭环**：146 只记录不修（保持取证零产品改动），149 立刻修复并回归，避免「已知坏点清单」长期挂着。

## 第一百五十切片（商店凭证区月度轮转：LS/HS/CLASSIC/ES + 真实档首同步不再误清购买历史）

- 范围：只改 `crates/dtnext-rules/src/shop_buy.rs`（+96/−9）；探针 `tmp/s150/probe.mjs` 241 断言；shard/WAL/契约/内容包零改动。
- 性能：抢购购买路径 `buyGood` p50 1.4-2.8ms / p95 2.5-4.7ms（本机并发构建下）；真实档首同步（同月）`shop` 分区逐字节不变，不产生额外 delta。
- 动机：economy 审计 B1 是「玩家首月买满后永久不可再买」的可见经济缺陷；同时旧 `refresh_monthly_shop` 无月键时无条件清 `shop.LS.info`，导入真实档首同步会丢 14 条购买历史。
- 难点与裁决：内容包与 `shop_client_table`/`item_table` 都没有限购周期字段（只有开售排期），所以周期只能来自官方公告（PRTS）+ 全局规则，商品族靠 goodId 前缀（`ES_xShdShopMonth*`）识别；**无数据的批次（ES 信物、REP）宁可不重置，也不发明周期**。
- 教训：
  1. **「读端点不写档」的设计原则会漏掉时间驱动的存档维护**：`shop.rs` 开头写着轮转留给写端点，但写端点也没有，于是全仓无轮转；时间驱动的分区维护必须有明确 owner（本轮选写端点 + 惰性）。
  2. **首见存档的迁移必须区分「不知道」和「知道已过期」**：无月键时用 `curShopId` 反推月份，同月只记基线、无法解析也保守不清——否则导入档首同步就丢历史（旧实现正是这么丢的）。
  3. **清除必须按数据形状限定范围**：ES 只删 `ES_xShdShopMonth*` 条目而不是整个 `shop.ES.info`（Perm/Temp/批次商品的不定期轮换没有周期，全清会把不该清的信物记录也清掉）。
  4. **审计结论要区分「数据源缺失」与「实现偷懒」**：EPGS 的「永不重置」旧判 BUG，实际官方是无限库存（`avail=-1`），前提就不成立；B1 里只有 LS/HS/CLASSIC/ES 四处是真缺实现。
  5. **时钟回拨要显式 no-op**：月键晚于当前月时不清档、等时间追平，否则测试/回放里一次时钟抖动就能清空玩家购买记录。

## 性能优化轮（building/sync 结算与编码快路径，2026-11，响应逐字节等价）

- 范围：`crates/dtnext-rules/src/trading.rs`、`crates/dtnext-state/src/{lib.rs,slots.rs}`（+264/−69）；不上新端点、不改契约、不新增依赖。
- 动机：`/building/sync` 每玩家每秒下发完整 building（identity 192,103B → gzip 29,502B），服务端成本约 956µs/请求（tick 310 + encode 357 + gzip 289，含临时 PROF 打点）；gzip 已是 `flate2 + zlib-rs` 的 `Compression::fast()`，能省的只有「每秒都跑的结算与编码」。
- 剖面（`DTNEXT_PROF` 门控的 eprintln 打点，跑完全部剥除）：tick 里 `accrue_trading` 131µs（3 间贸易站，每间整对象 `state.get` 克隆 + `next`/`stock` 重建 15-25µs）、`accrue_passive` 148µs（labor 1-7 / chap 33 / favor 91-144）、`accrue_training`/`meeting` 各十几 µs；encode 357µs；gzip 289µs。handler 层 `pre_us`（鉴权/header/body）12µs、shard 线程内 1021µs，服务端 HTTP 框架开销约 7µs，其余是客户端/loopback 时间 ⇒ 优化指标不能用 HTTP p50，要用「服务端 CPU/请求」与 bench rps。
- 改动（保留，全部输出等价）：
  1. `accrue_trading` 标量快路径：`state.get_i64/get_f64` 读 `state`/`level`/`buff.speed`/`stockLimit`/`next.maxPoint`/`processPoint`/`lastUpdateTime`，`array_len` 只扫原始字节数库存长度；`progressed < maxPoint` 或库存已满时只写 `next.processPoint` + `lastUpdateTime`（缺 `order` 键补 -1），要生成订单才回落 `accrue_trading_slot_objects`（旧整对象逻辑）；`next.speed` 与旧实现同口径按需写回。
  2. `PlayerState::array_len`（`dtnext-state/src/lib.rs`）：沿路径只扫原始字节数数组元素，不构造 `serde_json::Value`。
  3. `write_i64` 两位一组 LUT（`DIGIT_PAIRS[200]`）：同一文本、少一半除法，热路径是时间戳这类 10 位整数。
  4. 对象编码缓存 `,"key":` 前缀（`Entry.head`）：首条去掉前导逗号，其余直接整段 extend，省一次 `push(b',')` + 一次 `extend(key_json)` 的拆分。
  5. `encoded_eq` 补 `Int`/`Float` 等值快路径：整值浮点与整数相遇时按数值判等，避免走「两边各编码一遍」的慢分支。
- 主动撤掉的两项（写进教训，别重复踩）：
  1. **值归一**（整值浮点存成 `Val::Int`）：会让所有 `get_i64` 从 `None` 变 `Some`，等于改业务语义。QA10 用它在真实档复现会客室 `MEETING.slot_36.speed` 220→160（`ap`/`level`/`comfort` 都走 `get_i64`，默认值兜底被真实值替换后整条计算路径变了）。
  2. **整值浮点写整数文本**：省约 10% 编码时间，但真实档一轮 1344 处 wire 字面量漂移（`220.0`→`220`），JSON 语义等价却让「响应逐字节等价」这条最硬的回归门失效——收益远小于验证强度。
- 验证（干净 HEAD ADDE475F vs 定稿 3F451F35）：
  - frozen 响应**逐字节等价 4/4 PASS**：buildingSync body 192,103B（gzip wire 29,502B）、syncData body 1,318,456B（gzip wire 231,084B）两侧完全相同；`MEETING.slot_36` 等结构化字段逐字段一致。
  - realtime `-Rate 1000` 交错 B/A/A/B（10s 预热丢弃 + 30s 测量，分母=完成请求）：**服务端 CPU/请求 723.6µs → 604.2µs（−16.5%）**，两对方向一致（−6.6% / −25.5%）；同轮 syncData p99 21,879µs → 17,263µs（−21%）；rps 999-1000、failed 全 0。
  - probe-single 真实时钟（20 样本，1.05s 间隔）p50：buildingSync gzip 13.44→11.87ms（−11.7%）、identity 7.10→5.86ms（−17.5%）；syncData gzip 47.86→39.35ms（−17.8%）、identity 19.94→18.97ms（−4.8%）；p95 在噪声内。
  - 质量门：`cargo build --workspace --all-targets` 0 warning、release 构建成功、`contract.ps1 -Check` 310 endpoints/348 service codes/309 covered/348 type mappings、`git diff --check` 干净。
- 教训：
  1. **frozen 口径测不出在线优化**：`building_sync_response` 有 `(ts,version)` 级 BodyCache，frozen 时钟下每个请求都命中缓存、直接返回字节，tick/编码根本不在关键路径（frozen 表观 ±8% 是噪声）。测收益必须先确认优化点在不在被测路径上。
  2. **「输出等价」是可以自己验证的硬指标**：任何编码/结算优化，先用「干净 HEAD vs 优化版响应逐字节相同」当门；不满足就不是等价变换，要么撤掉、要么单独裁决。
  3. **别用 JSON 语义等价换字节变化**：`220.0` 与 `220` 在 JSON 层等价，但 wire 字面量一变，逐字节回归门就废了；省 10% 编码时间不值。
  4. **改状态值类型比改编码危险得多**：`Val::Float`→`Val::Int` 的编码结果一样，但 `as_i64` 的 `None`/`Some` 会改业务分支；这类「看起来只是存储形式」的改动必须按语义改动评审。
  5. **剖析打点要门控且最终剥除**：`DTNEXT_PROF` 环境变量门控 + 最终 `git checkout` 剥除，既不影响生产路径，也避免脏代码混进提交。

## 第一百五十三切片（战斗掉落体系：DisplayDetailRewards 结算 + WAL 按结果重放）

- 范围：`crates/dtnext-rules/src/battle.rs`（+172 行）、`crates/dtnext-shard/src/lib.rs`（5 条 finish 响应与 WAL payload）；探针 `tmp/s153/probe.mjs` 109 断言。
- 性能：掉落解析只在 `resolve_stage`（开战路径）做一次，battleFinish 只做「已解析条目 × 掷点」，不在 syncData / building tick 关键路径；真实档 `/account/syncData` 与官服档对比仍为 4 条纯时间差异，无新增热点。
- 教训：
  1. **先摸清「哪张表真的有数据」再写实现**：内容包四个首通/通关奖励表整包全空，照着字段名实现会得到永远为空的掉落；真正有 13098 条的是展示表 `DisplayDetailRewards`。
  2. **概率只能是 WEAK 时，把「结果」写进 WAL**：活路径掷点 + 载荷记录 + 重放按载荷发放，崩溃重放才不会出现「同一场战斗两次结果不同」；这比试图让重放复现同一随机序列稳。
  3. **枚举只是频度词，不是数值**：`OccurPercent` 只有 ALWAYS/ALMOST/USUAL/…，具体百分比是参考实现社区反推；文档必须标明证据等级，避免下一轮把 75/40/15 当官服事实。
  4. **缺失字段就停在那里**：数据没有 Count ⇒ 每命中 1 件；没有家具掉落条目（dt7）⇒ 只按 `Type=FURN` 命中。补数量/稀有度加成需要新证据，不在本切片发明。
  5. **五个 finish 入口要一起改**：campaign/quest/addon/rune/vecBreak 各有独立响应组装与 WAL 分支，只改主线会留下一半端点仍然恒空。

## 第一百五十四切片（buildRoom 上限/产能投影复核：0 代码改动）

- 范围：无源码改动；探针 `tmp/s154/probe.mjs` 60 断言。
- 性能：不适用（未改代码）。
- 教训：
  1. **审计文档里的旧正文会生成重复任务**：同一文件上文已有「已修」，下文还留着「未修」细节，任务派发读到的是后者；修完的审计条目要改写旧正文为指针，而不是只在上文加一句。
  2. **「行为差异」与「重复实现」要分清**：复核结论是「已实现且与参考实现一致」，唯一候选变更（upgradeRoom 请求即写 capacity）会偏离参考语义，不能为了有 diff 而改。

## 第一百五十五切片（加工站资源点生产端与 `&bd` 倍率族）

- 范围：`crates/dtnext-rules/src/resource_points.rs`（+295/−27）、`workshop_synth.rs`（+19/−7）；探针 `tmp/s155/probe.mjs` 90 断言。
- 性能：`syncData` p50 23ms / p95 26ms（真实档 seed，探针服务端）；`assignChar` p95 ≤10ms；单次 `workshopSynthesis` p95 3ms —— 生产端是「每 tick 每房间一次」的既有路径，新增两族计数只多几次路径读，不在热点上。
- 教训：
  1. **资源点解析最大的风险是「把消费当产出」**：6 条技能原先把「消耗/阈值」句式误判成产出，方向相反且数值不小；重写句式识别后要逐条回归，而不是只测新增的两族。
  2. **`&bd` 没有 WORKSHOP 实例就不实现**：内容包 778 条 buff、19 条含 `&bd`，WORKSHOP 109 条内 0 实例；「参考实现里有这个分支」不等于「当前数据会走到」。
  3. **共享解析函数要保住原有语义**：加工站概率副产物原本是加法累计，抽公共函数时若改成百分比乘算会悄悄改数值；本轮保持加法并让静态探针给出精确倍率序列当锚点。
  4. **任务事件先确认已接线再补证据**：分片层实时/重放两处早就派发 `workshopSynthesis`，重复加一条会让事件翻倍；先 grep 触发点，再决定改不改。

## 第一百五十六切片（Sbv3 成就桥接勋章 2 模板 2 枚）

- 范围：`crates/dtnext-rules/src/medal_progress.rs`（+67 行）；探针 `tmp/s156/probe.mjs` 21 断言。
- 性能：勋章只在 syncData 刷新；两枚各读一次 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`，与既有 101 个模板分支同量级；真实档首同步勋章分区零差异，无额外写档。
- 教训：
  1. **「无字段」要区分「没有终身字段」和「没有可桥接字段」**：只有当前局字段时，成就的 `pending/complete` 往往就是历史进度的下界，值得单独调研一轮。
  2. **成就 id 必须按模板版本解释**：同名 `achieve_3_26` / `achieve_2_3` 在 V2 与 V3 含义完全不同，拿 V2 抓包当 V3 oracle 会直接算错。
  3. **下界桥接要写清边界**：成就阈值（50/4000）高于勋章阈值（20/3000），桥接只能证明「已完成」，不能给完整进度条；自建进度仍需事件，文档不要含糊。
  4. **0 进度不建档**：与既有「半程不凭空建档」一致，避免首同步给真实档补出无意义条目（本轮真实档唯一新增仍是时间驱动的 `medal_player_joingame_07`）。
## 第一百五十七切片（syncData 会话语义：三个时间戳只在登录时推进）

- 范围：`crates/dtnext-rules/src/mission.rs`（`reset_periodic` 锚推进条件 + `SESSION_GAP_SECONDS`/`PUSH_FLAGS_STATUS_PATH`）、`crates/dtnext-shard/src/lib.rs`（删 live 每请求 `set_push_flags_status`、删 `OP_SYNC_DATA` 重放无条件置位）、`crates/dtnext-state/src/lib.rs`（删未用 setter）；无契约改动、无 WAL 载荷改动。
- 性能：每次 syncData 少写 1-3 个标量叶子（`status.lastRefreshTs`/`lastOnlineTs`/`pushFlags.status`）⇒ 状态版本不再每请求 +1，`sync_data_response` 的 BodyCache 键 `(ts,version)` 语义不变但脏路径更少；官服对拍首同步 dirty 分区 3→1。对 `syncData` 延迟无可测影响（三个 `set_i64` 合计 < 5µs）。
- 教训：
  1. **先做时间序列观察，再决定改什么**：用户只说「观察每次同步的变化」时，正确产物是「每次变哪几个叶子、间隔分布、字节数」的表格（476 样本/8 分钟），而不是直接读代码猜；观察工具留在 tmp 里复跑，结论才可复核。
  2. **参考实现 ≠ 官服**：参考实现每次请求写 `lastOnlineTs/lastRefreshTs`，本仓照抄多年；只有真的抓官服同一账号 36 次连续响应，才发现官服同一会话内零变化。权威证据要按「官服抓包 > 客户端契约 > 参考实现」排。
  3. **「响应每次都变」是可感知契约的破坏**：它让客户端/中间层无法按响应哈希去重或缓存，也会让重放/回归测试永远无法用逐字节比较。修完后真实档连续 5 次用户对象与除顶层 `ts` 外响应体逐字节相同（`delta` 恒空），才第一次能用字节等价做回归门。
  4. **启发式阈值必须写进代码注释并配边界探针**：60s 新会话是推断（证据区间 10s~15h），注释里写清三份证据与「崩溃 60s 内重连少写一次」的代价，探针覆盖 59/60/61s 三态，后续换证据才能只改常量。
  5. **删 API 前先 grep 全仓与文档**：`set_push_flags_status` 只有两处调用、删掉后 state 层少一个误导性注释；同时旧文档（`docs/audit/mission.md` 细节 7、design 第一百一十四切片）仍写「同事务推进」，必须在新切片显式改判，否则下一轮会照着旧口径回退。

#### 第一百六十七切片：`/building/getAssistReport` 自身基建 4 天副手报告日聚合

- 范围：`crates/dtnext-rules/src/manufacture.rs`（`SettleOutcome.assist` + 结算生产秒）、`crates/dtnext-rules/src/lib.rs`（导出 `ext_object_keys` 1 行）、`crates/dtnext-shard/src/lib.rs`（`assist_report_*` helper 约 300 行、4 个贸易端点 live+replay 成对、building tick 前后信赖快照、读端替换）；无契约改动、无 WAL 载荷改动。
- 性能：新增写只在「结算/交付/tick」路径，每事件 3-6 次 `ext_set`（`dnExt` 小对象）；读端 `getAssistReport` 一次 4 桶拼装、无分区读写。探针实测报告端点 p50 亚毫秒级，未观察到对 `syncData`/`buildingSync` 的影响（`syncData` 仍 ~20-30ms 量级）。
- 教训：
  1. **先做官服受控实验，再写实现**：同一账号结算 11 份制造 + 交付 1 单后响应逐字节不变，才确定「日内冻结、04:00 结算」；若按直觉写「实时累加」，形状对但语义全错，且探针很容易自证（自己写自己断言）。
  2. **聚合口径要能被单个数字证伪**：`time=77760=18×4320` 是精确的乘法关系，直接锁定「方案数×CostPoint÷速度」；`time=95999` 只是量级吻合，不能当证据。
  3. **浮点叶子的读法与写路径必须同源**：`favorPoint` 由 `leaf_f64` 写入，读用 `get_i64` 在日内 +gain 后直接失败并静默返回 0——报告「变 0」比「变错」更难发现，快照一律用 `get_f64`。
  4. **读端可写但必须幂等**：翻桶需要在读端推进 `cur`（否则整天无请求就永不结算），这里让它只写 `dnExt`（不进 delta/WAL），重放重算同值即安全。
  5. **「不伪造历史」要写进实现与探针**：官服档导入没有 `dnExt` 历史时返回 4 个空桶，比补 4 天假数据更接近官服；探针显式断言空桶，避免后续为了「看起来有数据」再加回填。

#### 第一百六十九切片：邮件库迁入分片状态库 aux 行

- 范围：`crates/dtnext-store/src/lib.rs`（`aux_set_durable`）、`crates/dtnext-shard/src/lib.rs`（aux 行/5 个分片命令/旧档导入 +448）、`crates/dtnext-mail/src/lib.rs`（种子加载 +168）、`crates/dtnext-net`（删 `mail.rs` 与 `MailStore`，5 个 handler 改发分片命令）、`crates/dtnext-bin/src/main.rs`、`crates/dtnext-core/src/config.rs`（`mail_path` 语义）；契约/端点不变（310/348/309/348）。
- 性能：邮件端点从「reactor 内存 Mutex + 文件写」变成「分片 aux 读/写」；aux 写走 `Durability::Immediate`（每次领取/删除一次 fsync），邮件不在 syncData 热路径上，探针未观察到尾部问题。
- 教训：
  1. **`Durability::None` 不是文件写的替代**：redb 的 None 提交在下一次 Immediate 提交前不落盘，玩家分区行有 WAL 重放兜底、aux 行没有 ⇒ kill -9 后整行丢失并触发重新播种、重复发奖；探针必须覆盖「领取后立刻 SIGKILL 重启」。
  2. **持久层没有兜底时，写入 API 自己必须显式 durable**：与其要求每个调用点记得传 durability，不如给 aux 单独一个 `aux_set_durable`，让「忘了」在 API 层不可表达。
  3. **迁移要带一次性标记与来源保留**：旧 `data/mails.json` 只在 `mail:imported` 缺失时导入一次，之后 `mail_path` 只读不写，避免重启覆盖新数据。
  4. **读端重建复用纯状态机**：`dtnext-mail` 只保留 `MailItem` 形状与状态转移，持久化细节留在分片，37 断言探针因此不需要起 reactor。
  5. **多分片取舍要写明**：mailId 计数器落在各分片自己的 aux，单账号内唯一、跨账号可重号；若将来要全局唯一需换集中序列，会引入跨分片依赖，与 share-nothing 冲突。

#### 第一百七十切片：非内容包配置与状态迁入 redb（配置库 / pay aux / social）

- 范围：`crates/dtnext-store`（`config` 表 + `config_get/config_set/config_keys/config_import_dir/config_import_file`）、`crates/dtnext-rules/src/blob_source.rs` 与 shop/credit_shop/template_shop/pay/crisis/gacha/mail 加载入口、`crates/dtnext-shard/src/lib.rs`（`ShardOptions.config`、`load_blobs` 闭包、pay 订单 aux +155/−40）、`crates/dtnext-net/src/social.rs`（redb 重写）、`crates/dtnext-bin/src/main.rs`、`crates/dtnext-core/src/config.rs`、`.gitignore`；契约/端点不变（310/348/309/348）。
- 性能：配置只在启动导入一次（34-35 行），分片加载从磁盘文件改从 redb 读同样字节数，启动耗时无可测差异；pay 订单仍整表一行 JSON（读写 O(n)），从「全局文件 + OnceLock」变为「分片 aux + durable」，确认订单多一次 fsync（订单低频）；social 每次更新一次 durable 提交。探针未见 `syncData`/战斗热路径变化。
- 教训：
  1. **「数据表」要先按用户口径划边界**：`data/shop|crisis|gacha` 看着像数据，其实是配置/夹具；用户一句「除了数据表」把它们全部划进迁移范围。分层前把 `data/pkg` 与 `data/` 的边界写清楚，否则会按自己的直觉少迁一半。
  2. **配置库没有副本，必须 Immediate**：分区行有 WAL 重放兜底，配置与 aux 行没有；`Durability::None` 在 kill -9 后丢行，等于每次重启重新导入（甚至覆盖），只能靠 `config_set`/`aux_set_durable` 的 Immediate。
  3. **一次性导入必须「缺行才写」而不是「启动覆盖」**：否则运维改库无效、旧文件删掉后再导入失败；导入标记与数据行分开、标记优先。
  4. **先抽象 BlobSource 再迁移**：`DirSource`/`MemorySource` 让同一套 `from_source` 既跑旧目录探针又从库启动，业务断言一行不用改（17 组等价用例锁定）。
  5. **探针必须隔离配置库路径**：不设 `config_path` 时默认 `data/config.redb`，一个探针的种子/导入会污染后面的探针（s169 的「无 seed 邮箱应为空」假失败即此），每 case 一个库并先删仓库运行文件。
#### 第一百七十一切片：用户系统 wire 打磨（`/user/login` 独立 HGSDK 响应）

- 范围：`contracts/endpoints.json`（11 条路由请求体）、`contracts/type-map.json`（对应 mappings + `/user/checkIn` 响应）、`crates/dtnext-contract/src/generated.rs`（重新生成）、`crates/dtnext-net/src/server.rs`（`user_sdk_login_body`/`user_guest_login_body`、短信/注册/改密改绑回执）、`crates/dtnext-net/src/state.rs`（Single 模式 `login_body` 接受空 token）、`crates/dtnext-rules/src/item.rs`（AP_SUPPLY 不进 items）；契约计数不变（310/348/309/348）。
- 性能：本切片全在登录/资料回执路径，不属于 `syncData`/战斗热路径；登录响应多几个字段、少一次旧形状分支，无可测差异。
- 教训：
  1. **同一个动作在 SDK 层和游戏层是两个类**：`/user/login` 是 `HGSDK.LoginResponse`、`/account/login` 是 `Torappu.LoginResponse`，复用 `login_body` 看似省事，实际把客户端必读的 `token` 全丢了；先按客户端类名分组再决定能不能共用 builder。
  2. **契约字段内部名要避开 Rust 关键字，wire 名不能改**：`sendSmsCode` 的 `type` 生成 `pub type` 编不过，用 serde/contract 的 wire 名映射成 `sms_type`，不要为了编译改 wire。
  3. **protobuf 式的「宽松桩」判 WEAK 要区分「缺字段」和「无信息可校验」**：`changePhoneCheck` 请求只有 token，单账号恒已登录，就不该继续按「任意验证码通过」记缺陷；反之 `checkIdCard` 忽略 idCardNum 是真缺陷。
  4. **游客登录在单账号私服里是「映射到固定账号」而不是失败**：客户端按 `result` 走 `_OnGuestLoginFailed`，回 3 等于入口不可用；参考实现的 result3 是未实现桩，不能作为对齐目标。
  5. **契约缩放要整文件重写前先验证 round-trip**：`JSON.stringify(JSON.parse(s),null,2)+"\n"` 与原文逐字节相等，才敢用脚本批量改 11 条路由，否则 diff 里全是格式噪音。

## 第一百七十二切片（集成战略 rlv2 首批 4 路由）

- 目标：把 `/rlv2/*` 从「契约里 37 条全 planned」推进到「开局链可用」，切片边界卡在**能独立验收**：建局状态、选分队、选招募组、放弃，四步都不依赖地图生成。
- 验证：`tmp/s174/probe.mjs` 54 断言（真实档 rogue_2 NORMAL 15：八节顺序与属性初值、pending 链 [1,4]..[4,4]、候选 band 13 个、选分队 `r_0=band_22`/`dice=rogue_2_dice_5`/maxLevel 11、选组 tank/caster/sniper 三券；错误主题/难度 400 不改档；重复与非法 select 静默幂等；kill -9 WAL 重放三状态一致；放弃八节 null 且二次放弃幂等（切片174 起无对局/重复放弃均回 `"ok"`）；rogue_6 推 `rlv2ScrapLimit`；两次 syncData 的 rlv2 逐字节不变，重启差异只落在无 rlv2 调用也变的 status/mission/medal/shop/tower——用空跑基线证伪）。
- 教训：
  1. **数据表没有「Bands」时不要照抄参考实现的常量**：开局候选的唯一来源是 `Init.InitialBandRelic`，参考实现的 `band_length` 早已过时；`BandRef` 是升级组不是候选表，用它过滤才能把 22 个解锁 band 收敛到抓包的 13 个。
  2. **中文 Desc 也是数据**：招募组没有职业字段，只能从「重装、术师、狙击招募券各一张」这类文案反解；先按内容包 `RecruitTickets` 的键校验，再回退随机，避免数据版本差时直接 500。
  3. **契约的 `implemented` 是编译期开关**：handler 没有 net match 臂编不过，所以未实现的 `finishEvent` 必须留在 `planned`；反过来 createGame/giveUpGame 不在客户端 ServiceCode 清单里，必须显式 `"surface":"generic"`，否则 contract-gen 直接报错。
  4. **重放用 `record.ts` 作 now**：pending 里的随机选择以 `seed(now, theme, select)` 派生，实时与重放必须同参，否则 kill -9 后选出的三张券会变；这是「WAL 重放顺序是语义」之后的第二条——**重放的时间参数也是语义**。
  5. **「重启后与种子不同」不等于回归**：syncData 自身会刷新 status/mission/medal/shop/tower，探针必须跑一个「不做任何本切片调用」的空跑基线，把同样的差异键集当作允许集，否则每次都会被环境噪声判红。

## 第一百七十三切片（syncData 刷新门控：版本号 + 游戏日 + TTL）

- 目标：syncData 的稳态成本几乎全是「回算型刷新」——`refresh_missions` 1ms + `refresh_medals` 12ms（1679 枚勋章逐条按存档算），状态没变时纯幂等。客户端 15~30s 同步一次，等于把同样的 12ms 反复付；WAL 重放又对每条 syncData 记录各付一次，崩溃恢复时间随同步次数线性增长（真实档 400 条记录 = 3.4s）。
- 做法：新增 `crates/dtnext-rules/src/sync_refresh.rs`，把「刷新后版本号 / 时刻 / 04:00 游戏日」写进 `dnExt.sync.refreshGate`；下次同步版本号吻合（门控写入自身 +1）、同日、≤60s 直接返回。live `sync_data` 与 `apply_record` 的 `OP_SYNC_DATA` 臂共用 `refresh_sync()`。
- 数据（真实官服档、release、单连接、N=150；脚本 `tmp/perf172/bench.mjs`）：

  | 指标 | 前 | 后 |
  | --- | --- | --- |
  | syncData 1.31MB | p50 14.89ms / p95 16.85 / mean 15.41 | p50 1.84ms / p95 10.76 / mean 2.91 |
  | syncData gzip 231KB | p50 13.01 / p95 14.28 / mean 13.26 | p50 0.53 / p95 1.06 / mean 0.61 |
  | 冷启动到首个 syncData | 157ms | 162ms |
  | kill -9 重放启动（400 条 WAL） | 3,404ms（首同步 3,340ms） | 306ms（首同步 244ms） |
  | rules 层单次刷新 | 12.99~13.20ms | 命中 0.001ms；写入后 12.4~13.2ms |

- 验证：`tmp/s175/probe.mjs` 19 断言（40 次重复同步逐字节不变；`settleManufacture` 写入后门控失效、响应变化且再稳定；kill -9 重放后首响应与死前逐字节相同；`frozen_time + 1d` 跨 04:00 只变 status/mission/shop 且再稳定；无 ERROR）；回归 `tmp/s174/probe.mjs` 54/0、`tmp/qa16/probe_rev.mjs` 32/0。
- 教训：
  1. **回算型刷新要用「写入版本号」失效，不能靠时间戳猜**：时间戳只能覆盖时间窗类勋章，版本号覆盖所有状态写入（`mark_dirty` 无条件 +1）；再叠 04:00 的 day 桶处理跨日重置。
  2. **门控记录自身也是一次写入**：它会把版本 +1，所以必须存「刷新后版本」并让判定用 `stored.v + 1`，否则每次都被自己失效；写失败/值未变时最多多重算一次，方向是安全的。
  3. **WAL 重放必须与 live 走同一门控**：重放不需要下发 push、也不该重复做幂等回算；共用门控后恢复时间从 3.4s 降到 0.3s，且「首条记录完整回算 + 其余空转」本身就是重放语义的正确形状。
  4. **frozen_time 基准会掩盖 TTL**：固定时钟下所有请求都命中门控（0.001ms），真实节奏是「每 ≥60s 重算一次 + 每次写入立刻重算」，报告必须把这个边界写清楚，否则读者会以为稳态永远 0.5ms。
  5. **无压缩大响应的 p50 混着客户端接收成本**：1.31MB identity 的 1.84ms 与同请求 gzip 231KB 的 0.53ms 之差，主要是探针侧收包/拼接；只比较 gzip 行才能看到服务端真实成本，别把探针开销算成优化收益。
  6. **探针崩溃要收尸再构建**：bench 中断留下 `dtnext.exe` 占着 `target/release/dtnext.exe`，下一次 release 构建报 `拒绝访问 (os error 5)`；先 `Get-Process dtnext | Stop-Process -Force` 再构建。

## 第一百七十四切片（rlv2 4 路由审计 + 契约元数据缺口修复）

- 目标：第一百七十二切片新建的 4 条 `/rlv2/*` 从未逐条审计（summary 第五节「未覆盖 4 条」）；审计用官方抓包对拍时发现 `giveUpGame` 的无对局分支回 `result:1`，与官方 wire 恒字符串 `"ok"` 不符。顺带清掉 `misc.md` 挂着的契约元数据缺口（reslock/templateTrap/performanceStory 的 type-map 条目与 endpoints 的 envelope 不一致）。
- 取证：官方真实客户端抓包 `rlv2_giveUpGame_response90.json`（474B）、`rlv2_giveUpGame_res_1647.json`（212B）都是 `{result:"ok", modified.rlv2.current:{8 节 null}}`；`rlv2_giveUpGame_response262.json`（17,636B）是**对局中**放弃的结算页（`state=PENDING` + `GAME_SETTLE` pending + `record.brief`），本片不实现。2.7.71 CS 类 `RoguelikeTopicGiveUpGameResponse` 只有基类 `PlayerDeltaResponse`，没有自有字段 ⇒ `result` 属客户端不读的兼容字段。
- 改动：`crates/dtnext-shard/src/lib.rs` 的 `GiveUpOutcome::NoRun` 由 `Value::from(1)` 改字符串 `"ok"`（不写 WAL、不改档）；`contracts/endpoints.json` 的 `/rlv2/giveUpGame` 把 `result.source` 由 `client` 改 `compat`；`contracts/type-overrides.json` 由 14 → 30 条（reslock lockInventory/lockConsumable、templateTrap/setTrapSquad 三条补 Request+Response+delta，performanceStory 只补 request；另按 QA17 回归把切片171 的 12 条 `/user/*` 字段持久化）；给 `tools/type-map-gen` 的 OverrideDef 加 `request_fields`/`response_fields` 支持显式字段；重生成 type-map（185→192 both、155→147 unmatched、30 overrides）与 generated.rs。
- 审计：新增 `docs/audit/rlv2.md`，4 条判定 **3 OK / 1 WEAK / 0 DEV / 0 BUG / 0 MISSING**；审计计数 308 → 312 行 = 199/99/1/0/13。
- 验证：`tmp/s176/probe.mjs` 51 断言（无对局放弃回 `"ok"` 且不写 WAL/不改档；对局中放弃八节 null；重复幂等；未知主题/难度/模式 400 且不写档；开局链全量形状；rogue_6 推送与模块；kill -9 两轮重放）；回归 s174 54/0、s175 19/0；`type-map.ps1 -Check` / `contract.ps1 -Check` up to date；build all-targets 与 release 0 warning。
- 教训：
  1. **官方 wire 的兼容字段不是客户端字段**：`giveUpGame` 的 `result:"ok"` 在 CS 里根本没有对应属性，是服务端统一信封的产物。审计时要从「客户端类有没有这个字段」判断能不能省，而不是从「我们有没有对局」推断该回什么值。
  2. **审计计数本身要对账**：`roster.md` 写 310 条、summary 写 307/308 行、实际 implemented 314 条——本轮用脚本把各审计文档的路径行抓出来与 `endpoints.json` 求差，才发现除了 4 条 rlv2 还有 `/char/changeMarkStar` 与 retro 3 条从未审计。口径文档不做机械对账就会长期漂移。
  3. **「没有客户端类」时 null 才是对齐**：`/performanceStory/startStory` 的响应在 2.7.71 CS 树里只有 abstract `ExaminResponse`，type-map 保持 `response:null`；猜一个「最像」的类会让生成物和运行时两套口径。
  4. **生成器的启发式要有手工覆盖出口**：reslock/templateTrap 的类名不符合前缀/后缀启发式（`ItemRepoReslock*` vs 路由 `/reslock/*`），正确做法是 `type-overrides.json` + evidence，而不是把启发式规则改松——改松会误伤其它路由。
  5. **探针断言要看清 delta 的层级**：rlv2 响应是 `playerDataDelta.modified.rlv2.current.{player,inventory,module}`，第一版探针把 `modified.rlv2` 当成 current 直接取 `inventory` 导致 9 条假红；分区级 delta 的路径深度每个模块都不同，断言前先打印一次结构。
  6. **审计的未覆盖率要机械对账**：本轮把各审计文档的路径行与 `endpoints.json` 的 handler 求差，才发现「未覆盖 4 条」只记了 rlv2，另 4 条（`/char/changeMarkStar` + retro 3）从未审；补审一次就抓出 `grant_reward` 缺 `UNI_COLLECTION`/`PLAYER_AVATAR` 的真缺陷（16 件家具/头像未到账且 inventory 被写脏）。**覆盖率指标不能靠记忆维护。**
  7. **奖励管线的「类型转换转发」要成对实现**：`UNI_COLLECTION` 不是背包物品，是内容包 `item_table.UniCollectionInfo.UniqueItem` 的一层转发（同 `AP_SUPPLY → AP_GAMEPLAY`）；落在通用 `inventory_add` 兜底里不会报错，只会静默写脏 + 奖励丢失。新增 ItemType 时必须对齐参考实现 handler 表，并让响应 items 与落点一致（`grant_rewards` 展开、单发 `grant_reward` 只负责状态）。
  8. **生成物的手工修正必须落在生成器的输入里**：切片171 手工改了 `type-map.json` 的 12 条 `/user/*` 字段，但没写进 `type-overrides.json`；本轮全量重生成把它们冲掉，而 `type-map -Check` 仍是绿的（它只校验文件与当前生成器自洽，不校验与上一提交语义连续）。修法是给 OverrideDef 加显式字段能力并把 12 条持久化，重生成后回归 diff 只剩 confidence。**凡是「手工改生成物」的动作，都要问一句：下次重生成还在不在。**

## 第一百七十五切片（rlv2 finishEvent + 六主题 zone1 地图）

- 目标：`/rlv2/finishEvent` 此前是 only-planned；没有它客户端选完初始分队/招募组后无法进入第一层。本切片实现进层状态机 + zone1 地图生成。
- 取证：12 份官方 `rlv2_finishEvent*.json`（`tmp/rlv2/zone1-captures.md`，另对 254 份含地图响应做键/节点/边统计）+ 参考实现算法通读（`tmp/rlv2/zone1-algorithm.md`）。抓包与参考实现冲突处一律取抓包（官方 rogue_1 6 列 vs TS 4 列，等）。
- 改动：新增 `crates/dtnext-rules/src/rlv2_map.rs`（800 行）六主题生成器；`rlv2.rs:550` `finish_event`；shard `OP_RLV2_FINISH_EVENT=218`（live/重放）+ worker + net handler；契约 planned→implemented 并重生成（312 covered）。
- 验证：`tmp/s177/probe.mjs` 158 断言全绿（六主题 wire 形状、列高/类型/边界、字段 allowlist、next 排序与可达、竖边双向 key、kill -9 前后 zone 逐字节一致、WAL 重放、真实档 syncData 零差异）；finishEvent p50 0.4ms / p95 ~1ms。
- 教训：
  1. **参考实现不是官方规范**：TS `map.ts` 的 zone1 布局（4 列/固定 200,201）与官方抓包（rogue_1 6 列 13 节点、rogue_2 中间列 3 节点、rogue_3 双起点双终点）直接冲突。凡有原始响应，参考实现只能当常量表线索（类型权重/边规则）；**先统计抓包再写生成器**，否则会精确复刻一个错误形状。
  2. **节点字段要有 allowlist**：官方节点只有 `index/pos/next/type + stage/visibility/zone_end`，没有 `refresh/hidden`。多写字段不会让客户端报错，但会让逐字节对拍永远失败；把 allowlist 写成探针硬断言，比事后 review 有效。
  3. **生成器必须同时是重放器**：地图是随机的，但 WAL 重放只带 `ts`。做法是让随机完全由 `(now, theme, modeGrade)` 键控派生，生成函数保持纯函数——重放时 `record.ts` 即 `now`，于是不需要把整张图或 run seed 塞进 payload，也不会在崩溃后换一张地图。**只要输入都在 WAL 里，随机就必须是它们的纯函数。**
  4. **状态机按主题分叉要写进注释与审计**：rogue_3 进层后停在 `PENDING + PREDICT` 而不是 `WAIT_MOVE`；抓包里 12 份样本只有 rogue_3 这样。分叉实现时把「为什么」写在函数文档与 `docs/audit/rlv2.md`，后续切片才不会把 PREDICT 当残留 pending 清掉。
  5. **WEAK 要写清缺口而不是等下一片**：官方响应还有 `record`/`module`/`innerMission`/`population.cost`，本切片不写；在审计文档里逐条列「未写字段 + 依赖哪个切片」，比笼统标 WEAK 有用——它直接是下一片的任务清单。

## 第一百七十六切片：rlv2 confirmPredict —— 状态判据与会话上下文节

- 切片耗时：单路由，代码 ~120 行（rules 25 + shard 35 + net 20 + 契约/生成 40），探针 43 断言，端到端约 1.5 小时（含一次 release 构建 71s）。
- 教训：
  1. **「对象不存在」不等于「没有状态」**：真实档 `user.rlv2.current.player` 永远存在，默认 `state:"NONE"`。第一版按「player 缺失即无对局」判断，无局请求返回正确 400 但文案错（「当前没有待确认的预测」）；探针 A5 一跑就红。凡状态机判断，先找「空态」的显式值（`NONE`/`0`/`""`），再找对象是否存在。
  2. **delta 的上下文节要单独裁决**：官方把内容未变的 `record`/`map` 也放进 `modified`，属于「重新下发上下文」而不是「写状态」。这类节不写不会让客户端出错（客户端本来就持有），但会让逐字节对拍失败——按 WEAK 记录并在审计里写清，比硬造一次 no-op 写入更诚实。
  3. **空 payload 的 WAL 记录仍然要幂等**：op219 不带任何字段（状态迁移可由当前档重算），重放时必须保证「再调一次 confirmPredict 得 400、不回滚到 PENDING」；探针用「确认后 kill -9 → 重启 → 状态 WAIT_MOVE + 二次 400」两段断言锁住。
  4. **generic surface 的契约写法**：`service-codes.json` 里没有的 code（createGame/giveUpGame/confirmPredict 这类 topic 级路由）不能硬塞 service code，否则 `contract.ps1 -Check` 的 covered 会虚高；正确写法是 `surface:"generic"` + `response_layout` 只声明 `playerDataDelta`，covered 保持 312。

## 第一百七十七切片：rlv2 moveAndBattleStart / battleFinish —— 创建计数器与加密战报

- 切片耗时：两路由 + 战斗经验的等级表落地，代码 ~880 行（rules 620 + shard 180 + net 40 + 契约/生成 40），探针 90 断言；端到端约 4 小时（含两次 release 构建与一次抓包链重排）。
- 实测：`moveAndBattleStart` p50 0.7ms / p95 0.9ms、`battleFinish` p50 0.9ms / p95 1.2ms（debug 构建、frozen_time、单分片、合成档；battleFinish 含 AES 解密与等级表遍历）。
- 教训：
  1. **wire 里没有的计数器必须自己持久化**：`pending[].index` 形如 `e_7`，看起来像「第 7 个待办」，但把 479 份抓包按 seq 串起来才知道它是**事件创建计数**（`createGame` 造 `e_0..e_2`，每次发招募券再加，`finishEvent` 造 `PREDICT e_6`，开战 `BATTLE e_7`，结算 `BATTLE_REWARD e_8`…一路到 `GAME_SETTLE e_55`）。它既不等于消费数也不等于 `pending` 长度，wire 里也没有字段能表达。实现落 `dnExt["rlv2","eventSeq"]` 并让 `create_game` 记录初始条数；否则崩溃重放把新事件重新编号成 `e_0`，与客户端缓存冲突。
  2. **同一套加密格式只允许一个实现**：`battleFinish` 的 `data` 是 AES-128-CBC/Pkcs7（key=`md5("pM6Umv*^hVQuB6t&"+pushFlags.status)`、hex 末 16B IV），`battleLog` 只是 base64+ZIP 的 Journal。直接复用 `tower.rs` 的 `login_time_of`/`decrypt_battle_data`：格式细节（密钥前缀、IV 位置、hex 拼接顺序）很容易在第二份实现里写歪，而写歪的表现只是「战报无效」400，没人会立刻发现。
  3. **宁可空骨架也不假造奖励**：胜利后的 `BATTLE_REWARD.rewards` 分组/金币/概率只有参考实现单源，抓包与内容包都无法证伪。留 `rewards:[]` 是「未实现」，客户端至少能显示继续；硬编一套看起来合理的奖励会污染经济、拉高回滚成本。**「未实现」是诚实的 WEAK，「看起来对」是危险的 DEV。**
  4. **探针的测量本身有副作用**：① `syncData` 会刷新 `pushFlags` 并写 WAL，WAL 字节断言之间夹一次 sync 就假失败；② 无局 `battleFinish` 先解密再判状态，要测状态错误文案必须用正确 `loginTime` 加密的合法战报；③ 真实 zone1 没有 boss 节点，终战分支只能用最小合成档。写断言前先问「这个调用还改了什么」。
  5. **并行会话共享工作区时，提交要靠 hunk 过滤**：本轮工作区同时存在另一条并行线的管理后台改动（新增 `crates/dtnext-manage/`、`ControlRequest` 等），`shard/lib.rs` 被两边同时修改。做法是从 `git diff` 的 16 个 hunk 里只取本切片的 5 个（use/变体/dispatch/worker/重放）生成 patch 后 `git apply --cached`，暂存后 grep 确认无 `ControlRequest`/`gui-design` 字样再提交。**「不要提交别人的改动」必须用机械过滤保证，不能靠人眼。**

## 第一百七十八切片：rlv2 chooseBattleReward / finishBattleReward —— 背包在 current 下

- 切片耗时：两路由 + 发奖分发表，代码 ~610 行（rules 490 + shard 115 + net 34 + 契约/生成 130），探针 36 断言；端到端约 2.5 小时（含一次因分层写错导致的探针排查）。
- 实测：`chooseBattleReward` p50 0.34ms / p95 0.49ms、`finishBattleReward` p50 0.21ms / p95 0.28ms（debug 构建、frozen_time、单分片、合成档）。
- 教训：
  1. **先看真实存档的节层级，再写写回路径**：`rlv2.current` 有八节，`inventory/module/buff` 与 `player` 平级。第一版按「背包在玩家身上」写，种子档的钥匙读不到，探针在 I1 才炸；如果只在真实档跑「选金币」这一组，永远发现不了——**发奖测试必须覆盖每个背包/模块类分支**。
  2. **`done` 是幂等键，不是展示字段**：官方没有撤销领取，重放时靠 `done=1` 跳过；先写 `done` 再发奖的顺序不能反（反过来崩溃会重复发奖）。
  3. **不要为非法 `sub` 发明兜底**：第一版在 `sub` 不匹配时取 `items.first()` 并发奖，QA19 用参考实现 `reward.ts:21-22` 证明官方是精确匹配 no-op——兜底会把「客户端传错 sub」变成「随机发一件奖励」，属于可见错误。非法输入应静默无副作用。
  4. **同文件多切片提交继续用 hunk 过滤**：本片 `server.rs` 只取 `@@ -5462` 一个 hunk、`shard/lib.rs` 只取 5 个（use/变体/dispatch/worker/重放），其余属于并行会话的管理后台改动；`git apply --cached` 后先 `git diff --cached --stat` 核对文件清单再提交。
  5. **探针卡死先查残留进程，末尾要显式退出**：上一次超时被中断的探针会留下 `dtnext.exe` 占住端口/可执行文件，后续构建报 `failed to remove dtnext.exe`、探针 waitReady 命中旧服。出手前 `Get-Process dtnext | Stop-Process -Force`，再跑。另外探针末尾必须 `process.exit(0)`：最后保留的 dtnext 子进程会吊住 node 事件循环，`| Select-Object -Last N` 永远等不到 EOF，表现是「探针卡死」，实际日志里早就 `RESULT pass=36 fail=0`。

## 第一百八十切片：rlv2 地图 2..7 层 —— zone1 冻结与层间种子

- 切片耗时：单文件 `rlv2_map.rs` 801→1810 行，探针 21212 断言；端到端约 1.5 小时（主要是 zone1 逐字节基线）。
- 实测：zone2..7 生成单次 < 1ms（纯函数、键控 RNG）；`verify.mjs` 全量 21k 断言约 40s。
- 教训：
  1. **扩展生成器先冻结旧输出**：zone1 是已对拍过的 canonical 形状，先把 HEAD 的 24 条 zone1 输出存为基线，再要求新代码逐字节相同；否则「看起来没动」的网格常量调整会悄悄改掉已验收行为。
  2. **层间种子要重新派生，不要复用 zone1 种子**：`fnv1a(seed,"map|zone|{theme}|{zone}")` 保证同 seed 同层可复算、层间不相关；直接拿原 seed 分派会让不同层出现相同随机序列。
  3. **无抓包的层必须在文档里标「投影」**：rogue_1/4/5/6 的 ≥2 层只有参考实现，列高分布与模板选取无人能证伪；写成「官方形状」会误导后续审计。

## 第一百八十一切片：rlv2 moveTo —— 层入口、key 边与「只产事件」

- 切片耗时：`rlv2.rs` +697 行（move_to + SCENE/BATTLE_SHOP helper）、persist op=224、shard/net/契约接线；端到端约 2 小时（含 QA19 M1 修复与并行会话 hunk 过滤）。
- 实测：moveTo p50 1.86ms / p95 2.14ms（n=6，release，含 WAL）；SCENE 生成纯函数、无 I/O。
- 教训：
  1. **层入口的 `position=null` 要单独建模**：第一版把 null 当「当前位置未知」直接跳过邻接校验，探针立刻抓到可以跳到中段；正确语义是「入口列 = 该层最小 x 列」。
  2. **key 边扣费要放在写档之前**：钥匙不足必须 400 且不改档不写 WAL；先写 cursor 再扣费会留下「已移动但没付钥匙」的半状态。
  3. **同文件并行切片的 hunk 过滤要看默认上下文**：`-U0` 看到的 hunk 数与 `git diff`（默认 3 行上下文）不同（相邻改动会被合并），按 `-U0` 的序号取 hunk 会取错/越界（本次 server.rs 只剩 5 个 hunk，取 index 5 生成空 patch → `patch with only garbage`）。以 `git diff` 的实际 hunk 列表为准。
  4. **QA 的对抗结论要立刻回灌文档**：M1（sub 回退首项）修完后，审计表与 perf 教训同步改写；否则文档会继续把错误行为写成设计。
  6. **hunk 过滤按内容锚定，不要按序号**：切片181 首次提交按 `-U0` 的序号取 hunk，默认上下文下相邻改动已合并，结果漏掉 WAL 重放臂、误纳入并行会话的管理后台块（干净 HEAD 构建 26 errors）。正确做法是每个 hunk 打印「首行新增内容」核对语义，提交后在 `git worktree add --detach` 的干净树里 build/release 验证一次。
  7. **QA 的隔离实验是定位「提交完整性」的最快路径**：QA 在 HEAD 快照上只补一个 hunk 就复现 91→94，直接证明缺陷来自提交拆分而不是实现语义。
  5. **层推进不要塞进 moveTo**：官方在 zone_end 的 pending 结算后才追加新层，moveTo 只负责「走到节点 + 产事件」；提前推进会让客户端在未结算事件时丢状态。

## 第一百八十二切片：rlv2 selectChoice —— 层末判据、no-op WAL 与「拟合要写清」

- 切片耗时：`rlv2.rs` +652 行（`select_choice` + SCENE 结算 helper）、persist op=225、shard/net/契约接线；端到端约 2.5 小时（含 QA20 两项修复与提交拆分）。
- 实测：selectChoice p50 1.92ms / p95 3.46ms（n=5，release，含 WAL）；链式 SCENE 与进层均为纯函数 + 一次 map 合并。
- 教训：
  1. **层末判据要用「最大 x 列」而不是标志位**：上一轮按 `zone_end:true` 建模，抓包 n=243 直接打脸（停在最大 x 列的 WISH 节点离开即进层）；n=159/343 在 x<max 都是 WAIT_MOVE。标志位是生成器给的装饰，几何位置才是结算依据。
  2. **no-op 不要写 WAL**：官方对未知奖励组/已领组/sub 不匹配都返回成功，第一版无条件记 op222，WAL 66→151B 且重放要再判一次；改成返回 `changed: bool` 只有 true 才记，重放语义不变（QA20 M3）。
  3. **事件数组的删除要按 index 精确删**：`gain_recruit_ticket` 会前插 RECRUIT 事件，发奖后再按「第一个 SCENE」删会删错；先记下旧 event index，发完奖按 index 删。
  4. **层推进的 map 合并要一次性写全 zones**：官方响应每次都回完整 zones 快照（含新层 UNKNOWN 占位），只写新层会让客户端在 `position=null` 时找不到入口。
  5. **抓包能同时证伪参考实现与上一轮结论**：WISH 奖励落点、INIT 支援 scene 路径、层末判据三处都是「上一轮推断 + 本轮抓包修正」；拟合项必须在审计表里逐条写偏差，不能只写「已实现」。

## 第一百八十三切片：rlv2 迷雾 shadow 与 vision —— 公开面/真值分离、揭示可回退

- 切片耗时：`rlv2.rs` +551/−95、`rlv2_map.rs` +142/−21；端到端约 3 小时（含抓包核对 11 份、探针 71 断言、5 个回归）。
- 实测：s184 探针单轮 71 断言约 40s；真实档 syncData 零差异；迷雾重算（recompute_fog）在 moveTo/finishBattleReward 上为 O(节点数)，p50 未单独采样（远小于 WAL 落盘）。
- 教训：
  1. **公开面与真值必须是两套数据**：wire 上 `type=256+visibility` 只是渲染提示，真实 type/stage 存私有 shadow；把真值写进 wire 等于免费开图，把 masked 当普通节点又会让客户端点不动。
  2. **揭示要可回退**：官方 1701→1703 会把未访问、不在 vision 窗口的列重新隐藏；实现成 `recompute_fog` 纯函数（visited ∪ [cx,cx+vision) ∪ BOSS 列）每次重算，比「在旧值上叠加」少一整类 bug。
  3. **预分配代替重放随机**：finishBattleReward 需要给邻接战斗节点写 stage，但 WAL 重放没有 now/RNG；生成层时把隐藏战斗节点 stage 预分配到 shadow，结算只做拷贝，重放逐字节确定。
  4. **vision 是账本不是显示值**：rogue_3 的 key 边扣的就是 `module.vision`，照搬「扣 consumable」会误报钥匙不足；初值来自分队 immediate_reward，难度再 -1。
  5. **旧档降级要 fail-closed**：无 shadow 的中途档，masked 战斗目标宁可 400「缺少关卡信息」也不猜；猜错会开出错误关卡，比报错难查。
  6. **探针的选点假设会随语义变化失效**：s179 的 pickBattleNode 原来按 type 直接挑战斗节点，迷雾后新层入口只允许第一列，必须更新为「入口列 + 已揭示列」；回归失败要先分辨「产品回归」还是「探针假设过期」。

## 第一百八十四切片：rlv2 招募链 —— 枚举序号 vs 位掩码、字符串 key vs 数字 instId

1. **同名不同编码**：券的 `ProfessionList` 是 `ProfessionID` 序号（0..），角色表 `Profession` 是 `ProfessionCategory` 位掩码（`1<<id`）；直接相等比较会让票池串职业（坦克票拿到 42 个狙击、术师票 0 候选），必须按位掩码匹配。
2. **同一编号两种类型**：`troop.chars` key 是字符串、`instId` 是数字；响应 `chars[0].instId` 是选项号字符串。把三者当同一个值会让客户端选中项与队伍实例错位。
3. **候选形状按抓包，不按参考实现精简**：官方 `chars[0]` 与候选逐字段相等（保留 skills/equip/currentEquip）；E2 首次招募降 E1 满级。
4. **确定性随机的边界要写清**：没有 run seed 时用 `seed(now,theme,"recruit-active|id")` 保证重放一致，但随机分布不可与官服逐次对拍——探针只能断言「同输入同输出 + 候选合法」。
5. **幂等与 no-op 是两件事**：重复 active 返回空 delta 且不写 WAL；非法 optionId 返回 200 空 chars 且不改档——两者都不能顺手发奖/扣希望。
6. **WAL 只记 changed=true**：active/recruit/close 三个 op 只在状态真变化时落日志，重放用 `record.ts` 作 now 复算候选；漏掉这个判断会让 kill -9 后重放多发候选/多扣希望。

## 第一百八十五切片：rlv2 gameSettle 规则核心 —— 先对拍抓包，再接网

1. **结算先做纯函数**：gameSettle 同时改 current/outer 并生成 17KB detailStr，先写成不接网的 `game_settle(state,pkg,now)`，用 6 份抓包 pre/expected 逐字段对拍（48 断言），阶段2 接线只关心 WAL/契约/forced delta。
2. **浮点常量按抓包字面量**：官方 `buff=1.2000000000000002`（`1.0+0.2` 在 f64 恰好等于 1.2，拼不出）；factor 从 f32 读入必须按最短十进制串解析，否则 score/bp 整体偏移。
3. **计分口径要区分「记录值」与「回退值」**：detail 行5/行6 用 `dnExt.rlv2.record` 的独立计数器，缺失时才回退 `inventory.relic/exploreTool/recruit`；用 `record.relicList`/`cntRecruitChar` 代替会与抓包不等价（2125 items=2 而 relicList=3；706 recruits=21 而 cntRecruitChar=16）。
4. **压缩格式服从依赖现状**：rules 无 flate2，用 zlib stored block 客户端同样能 inflate；为「体积」加依赖不如先保证可解析。
5. **二次调用要 fail-closed**：成功后再调 `game_settle` 返回 400（current 已清），避免重复记账 bp/buff。
## 第一百八十六切片：rlv2 diceChoice —— 头部事件协议与可重放随机

1. **pending 是队列，不是集合**：客户端只在 `pending[0]` 是 DICE 时发请求；服务端严格校验头部并只消费头部，否则后面的 SCENE/RECRUIT 会被提前结算。
2. **结算副作用会改变自身输入**：LEAVE 的 reward 可能前插 RECRUIT，必须「先发奖 → 重读 pending → 按事件 index 移除 DICE」；按位置 0 删会删掉刚插入的 RECRUIT（探针 case D 专门覆盖）。
3. **重投是「同组档位」**：官方 19/19 符合「`DicePointMax` 升序取第一个 `roll<=max`」；骰面数读 `Dice.DiceFaceCount`（12 面 25 次重投出现 >6 证伪硬编码 6 面，8 面 15 次全 ≤8）。
4. **随机端点的 WAL 正确性靠显式输入**：种子 `seed(now,theme,"dice-reroll|index|history_len|group")`，实时与重放共用 `record.ts`，kill -9 后 current 逐字段一致且不重复写 op229。
5. **占位生成器决定了探针形状**：`dice_event_content` 仍随机且 `rerollCount=0`，探针只能注入合成 DICE 种子；真实 E2E 要等 M 阶段生成器落地，这个依赖必须写进 NOTES 而不是假装覆盖。
## 第一百八十五切片阶段2：rlv2 gameSettle 接网 —— 结算是事件，端点只消费

1. **结算写成 pending 事件，端点只消费**：giveUpGame / battleFinish（失败、终战）三条入口共用同一段生成代码；端点只把 pending 头部 GAME_SETTLE 变成 delta，WAL op230 payload 为空，重放确定性来自已落盘的 brief/record 与 outer 记账。
2. **`covered` 按客户端 ServiceCode.cs 算**：gameSettle 与 createGame/giveUpGame 同属 topic 级常量（客户端没有），端点数 +1 而 covered 不变（322）——不要为凑覆盖伪造 service-code 行。
3. **forced delta 要显式给兼容节**：官方响应顶层只有 playerDataDelta，但客户端结算页要 game/outer 两个兼容节；实现用 `take_delta_part_with_forced` 同时下发，current 八节置 null 走 deleted/默认。
4. **二次调用必须 fail-closed**：结算成功后 current 已清，再调回 400「当前没有待结算的集成战略对局」且不写 WAL、不改档（探针 C25-C30）。
5. **kill -9 覆盖要盯 save 而不是响应**：4 处重放断言全部比对落盘 save 的 current/outer 字节，响应字节相同但档不同说明重放路径没走同一函数。

## 第一百八十七切片：rlv2 BATTLE_SHOP 价格口径 —— floor 会把 1 金币藏品算成免费

1. **价格是 ceil 不是 floor**：`priceCount=ceil(origCost×ratio)`；r3 半价店 boss 藏品成本 1，floor 半价直接 0——371 条 r3 快照无一例外是 ceil（1→1、4→2）。
2. **折扣与「保留折扣」是两个字段**：r3/r4 半价店 `_retainDiscount` 恒 1、折扣由 `displayPriceChg=true` 表达；r2 把每件 rd 写进 `_retainDiscount`、`displayPriceChg` 只在 rd≠1 时为真。混用会让显示价与实际扣费不一致。
3. **同一主题的不同店不同规则**：r4 只有 `zone_6_shop` 半价、`default_shop` 全价；把「主题半价」当全局开关会在 default 店多扣一半。
4. **只在有抓包的主题上输出新字段**：r4 的 recycleGoods/withdrawLimit 在 r1/r5/r6 没有样本，宁可沿用旧口径也不输出空数组（客户端按字段存在与否渲染回收页）。
5. **离线快照复算先于探针**：122 份快照离线复算（r2 141/r3 371/r4 417 条）先定位 3 条 0 元特殊快照，再写在线探针，避免把「特殊快照」当实现 bug 反复改。

## 第一百八十八切片：rlv2 商店消费端点 —— 校验与扣费必须整体前置

1. **多件扣费要么全成要么全不成**：`buyGoods` 的 select 是一次可买多件，实现先逐件校验（存在/未售罄/未买过）再统一扣 gold、统一发货；任何一步失败都在改档之前 400 返回。先扣后校验会让「买了 3 件、第 3 件失败」变成玩家白扣钱。
2. **离开商店是层推进的第二个入口**：`leaveShop` 清 `BATTLE_SHOP` 后要按「本层最大 x 列」判层末（r3 先 PREDICT、r2 先 DICE），与 selectChoice 的 LEAVE 共用判据；写成「清 pending 回 WAIT_MOVE」会让玩家在层末原地打转。
3. **WAL 记结果不记随机**：`op231`/`op232` payload 只记 select/leave 与已生成结果，重放重跑同一函数；商店内容本身由 `build_shop_content` 的 seed 派生，重放时用记录里的 `now`。
4. **契约覆盖按客户端 ServiceCode.cs 算**：buyGoods/leaveShop 在 2.7.91 有 ServiceCode，端点数 327→329、covered 322→322 的差（本次两条都计入 covered，端点数与 covered 同步 +2）。
5. **fail-closed 也要写进审计**：官方对重复购买是静默 no-op，本仓 400——不是 bug，但要作为 WEAK 显式记录，否则下一轮会被当成「与官服不一致」重做。

## 第一百八十九切片：rlv2 战斗奖励 —— isPerfect 是 damage==0

1. **判据要用抓包反证**：`completeState==3` 看起来像「三星=完美」，但 23 份 r4 raw 里 completeState=2 + damage=0 的场次官方 isPerfect=1、duel 三星 miss=12 也是 1；判据改成「本场目标生命未损失」。
2. **奖励生成必须是纯函数**：组数/类别/金币/关卡 exp 全由 `seed(now, theme, "battle_reward")` 派生，WAL 只记 `leftHp` 这类原始输入；否则 kill -9 后重放会生成不同奖励组。
3. **战报字段要先解密再取**：`battleData.leftHp` 来自 AES 战报，复用 tower 的 `decrypt_battle_data` + `login_time_of`；不要从 `battleLog` 猜。
4. **没采集的字段不要假装算出来**：`earn.shield` 用 `min(damage, shield_before)` 近似并标 WEAK；编一个「看起来对」的公式比留 WEAK 更危险。
5. **旧 WAL 迁移要显式**：payload 新增 `leftHp` 后，旧记录重放按满血处理（damage=0），会少算伤害——写进 NOTES 并在审计标 WEAK。

## 第一百九十切片：rlv2 骰子生成 —— 内容包里的 null 是 0 不是「跳过」

1. **SanMax=0 在内容包里是 null**：灯火 `SanRanges` 第一档 `SanMax:null`，按「null 跳过」处理会让低 san 落进第二档——第一轮 5 条断言就是这么红的，正确口径是 null 当 0。
2. **档位是升序首个 `roll<=max`**：不是「最接近」，也不是「随机选一档」；组内 `DicePointMax` 升序扫，第一个满足即命中。
3. **组来源由场景决定**：灯火/CHALLENGE/秘匣/WISH/REROLL 五条来源各有查表路径，硬编码「g1」会在特定节点出现不可能的组合。
4. **重投次数是 run 级私有账本**：`rerollCount` 放 `dnExt.rlv2.run`，不进 `player`（客户端不该看到），也不每场重置。
5. **面数不是恒定 6**：`Dice.DiceFaceCount` 有 8/12 面，实测 roll 能到 6 以上；回退 6 只用于内容包缺字段的主题。
