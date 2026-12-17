# rlv2 /confirmZoneReward 语义审计（2026-11-16）

## 结论

`/rlv2/confirmZoneReward` 已从 `implemented:false` 接通。官方配对样本证明它是
「物品已入包后的展示通知」消费接口，不负责发奖：请求只带 `itemType`，响应只写
`current.player`，通过 `deleted.rlv2.current.player.zoneReward=[itemType]` 清掉展示键，
并把 `state` 回到 `WAIT_MOVE`。判定 **WEAK**：wire 与单 key 消费有官方抓包，
但重复确认、多 key 连续确认及自然 producer 的完整链路仍缺直接样本。

## Wire 与证据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/confirmZoneReward` | `Torappu.Network/ServiceCode.cs:947` |
| 请求 | `RoguelikeZoneRewardRequest { itemType:string }` | `Torappu/RoguelikeZoneRewardRequest.cs`；`reference/tmp/request_rlv2/confirmZoneReward/2025-01-20T09-32-36-974Z.json` |
| 响应 | `RoguelikeZoneRewardResponse : PlayerDeltaResponse` | `Torappu/RoguelikeZoneRewardResponse.cs`；配对响应 `reference/tmp/rlv2/confirmZoneReward/2025-01-20T09-32-36-972Z.json` |
| 官方 delta | `modified.rlv2.current.player` 全量 + `deleted...zoneReward:["RELIC"]` | 上述配对响应 |
| 物品影响 | 不发 `items`、不改 inventory/outer | 配对响应；物品在生产者响应中已入包 |
| 客户端 key | `RELIC` / `RECRUIT_TICKET` / `UPGRADE_TICKET` 三类对话框 | `RoguelikeZoneReward*DialogConfig.cs`、`RoguelikeZoneRewardDialogPlugin.cs` |

## 实现落点

- 状态层：`crates/dtnext-state/src/lib.rs` 新增 `remove_value_with_delta`；下一次 delta
  会把删除路径投影为官方 `deleted` 形状，完整 `current.player` 由 forced delta 下发。
- 规则：`crates/dtnext-rules-rlv2/src/rlv2.rs:confirm_zone_reward`。只删除指定
  `zoneReward[itemType]`、把 `state` 置 `WAIT_MOVE`，保留其它奖励 key、pending、
  cursor、trace、inventory 与 outer。
- shard：`Rlv2ConfirmZoneReward`，WAL `op=260`，worker 与 replay 均已接入。
- net：`Handler::Rlv2ConfirmZoneReward`。
- 契约：`contracts/endpoints.json` 增加 required `itemType:string`；
  `contracts/type-overrides.json` 固定
  `RoguelikeZoneRewardRequest/RoguelikeZoneRewardResponse + delta`。

## 边界

- 无对局或空 `itemType`：400，不写档、不写 WAL。
- key 存在：删除该 key；若 state 非 `WAIT_MOVE` 同时复位。响应下发完整 player 与 deleted 路径。
- key 不存在且 state 已为 `WAIT_MOVE`：幂等 no-op，不写 WAL。
- key 不存在但 state 非 `WAIT_MOVE`：只复位 state；此分支无官方样本。

## 验证

- `cargo test -p dtnext-state --test delta_deleted`：1/1。
- `cargo test -p dtnext-rules --test rlv2_zone_reward`：3/3。
- `cargo test -p dtnext-contract --test rlv2_zone_reward_contract`：2/2。
- `cargo check -p dtnext-shard -p dtnext-net --all-targets`：通过。

## 剩余 WEAK

1. 本仓尚无 `zoneReward` 的自然 producer；层末/隐藏层奖励池与触发规则仍缺权威数据。
2. 重复确认同一 key 的官方响应未抓包；本实现按幂等 no-op 处理。
3. 一次存在多个 key 时客户端逐个确认的顺序由客户端权重决定；服务端逐 key 删除已实现，
   但无多 key 连续官方样本。
4. 删除投影目前用于本路由；其它历史端点若有同类删除需求仍需逐端点补 forced/修改节口径。
