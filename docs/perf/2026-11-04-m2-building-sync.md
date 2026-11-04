# M2 /building/sync：第一 + 第二 + 第三切片实测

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

- 心情/信赖/线索结算（推进 lastUpdateTime、发放产物、写入 delta）。
- 房间交互端点（放置/收取/升级等 63 个 building 域端点，见 docs/data/03-protocol.md:58）。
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

