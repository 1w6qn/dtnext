# M2 /building/sync：第一切片实测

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

- 只维护"下一次该在什么时候 sync"的字段，不结算生产/心情/信赖/线索（后续切片）：
  - 过去/缺失的 `completeWorkTime` 前移到未来：MANUFACTURE 按剩余时间保持不变
    （`ts + (cwt - lastUpdateTime)`，`remainSolutionCnt<=0` 置 -1）；TRADING 按
    `ts + ceil((maxPoint-processPoint)/speed)`；MEETING/HIRE 置下一个 04:00/16:00（UTC+8）。
  - `event.building = min(下一个 04:00/16:00, 最小未来 completeWorkTime)`。
- **不推进 lastUpdateTime**：保留存档时间基准，等生产结算接入后才能算对 elapsed；在接入前等价于
  "生产暂停但界面倒计时正常"，避免旧实现踩过的"过去 completeWorkTime 导致高频无限 sync"。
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

## 尚未做（M2 后续切片）

- 生产/心情/信赖/线索结算（推进 lastUpdateTime、发放产物、写入 delta）。
- 房间交互端点（放置/收取/升级等 63 个 building 域端点，见 docs/data/03-protocol.md:58）。
- 缓存 key 目前是 (ts, version)；事件驱动的失效（如生产完成）要等结算接入。
