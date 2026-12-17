# rlv2 /readEndingChange 语义审计（2026-11-16）

## 结论

`/rlv2/readEndingChange` 已接通。官方 2025-01-20 请求/响应配对显示：空请求体，
响应只含 `playerDataDelta.modified.rlv2.current.player`；玩家字段中只有
`chgEnding=true → false` 与 `state → WAIT_MOVE` 两处语义变化，pending、cursor、
trace、property、toEnding、zoneReward 均原样保留。判定 **WEAK**：行为只有一份
可读样本，但没有发现反向分支或客户端二次确认逻辑。

## Wire 与证据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/readEndingChange` | `Torappu.Network/ServiceCode.cs` |
| 请求 | `RoguelikeReadEndingChangeRequest`，空对象 `{}` | 客户端类；`reference/tmp/request_rlv2/readEndingChange/2025-01-20T09-51-25-508Z.json` |
| 响应 | `RoguelikeReadEndingChangeResponse : PlayerDeltaResponse` | 客户端类；配对响应 `reference/tmp/rlv2/readEndingChange/2025-01-20T09-51-25-506Z.json` |
| 状态变化 | `chgEnding=false`、`state=WAIT_MOVE` | 配对响应 `current.player` |
| 不变字段 | pending/cursor/trace/property/status/toEnding/zoneReward | 同上 |
| 参考实现 | `event.ts#readEndingChange` 同口径 | `D:/develop/DoctorateTs/app/game/modules/roguelike/event.ts:1313` |

## 实现落点

- 规则：`crates/dtnext-rules-rlv2/src/rlv2.rs:read_ending_change`。
- shard：`Rlv2ReadEndingChange`，WAL `op=257`，worker 与 replay
  （`crates/dtnext-shard/src/lib.rs`；常量在 `crates/dtnext-shard/src/persist.rs`）。
- net：`Handler::Rlv2ReadEndingChange`。
- 契约：`contracts/endpoints.json`、`contracts/type-overrides.json` 固定
  `RoguelikeReadEndingChangeRequest/Response + delta`；生成响应仅
  `playerDataDelta`。

## 语义

- 无对局：400，不写档、不写 WAL。
- 对局中：只清 `player.chgEnding` 并把 `player.state` 置 `WAIT_MOVE`；不清 pending，
  不追加事件序号，不改地图/记录/背包。
- 幂等：已经 `chgEnding=false` 且 `WAIT_MOVE` 时返回 false，不写 WAL。

## 剩余 WEAK

1. 只有一份官方配对样本；未观测 `chgEnding` 原本缺失或非布尔时的容错口径。本实现
   把非 `false` 值都收敛为 `false`。
2. 未观测该端点与 GAME_SETTLE/结局解锁的完整前后链；本实现按样本只写 player。
