# rlv2 /setPinned 语义审计（2026-11-16）

## 结论

`/rlv2/setPinned` 已接通。客户端契约为 `RoguelikePinTopicRequest { id:string }`，
响应继承 `PlayerDeltaResponse`；状态落在顶层 `rlv2.pinned`，单值、跨主题全局，
不依赖当前对局。判定 **WEAK**：官方 syncData 只能证明 `pinned` 的存档层级和字符串
形态，没有该端点自身的 request/response 抓包；显式 `id:null` 取消置顶来自客户端
取消入口、空值模板与参考实现交叉验证。

## Wire 与证据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/setPinned` | `Torappu.Network/ServiceCode.cs` |
| 请求 | `{"id":"rogue_5"}`；`{"id":null}` 取消置顶 | `Torappu/RoguelikePinTopicRequest.cs` + 客户端取消入口 |
| 响应 | `RoguelikePinTopicResponse : PlayerDeltaResponse` | 客户端类；仅 `playerDataDelta`，无 `result` |
| 状态层级 | `rlv2.pinned` | `PlayerRoguelikeV2.cs`；官服 syncData 样本（`pinned:"rogue_3"/"rogue_2"`） |
| 多主题 | 单值替换，任一时刻最多一个置顶主题 | 字段类型 `string`；入口 VM 按单主题判断 |
| 无对局 | 可设置/取消，不读写 `current` | `pinned` 与 `current/outer` 同级 |

## 实现落点

- 规则：`crates/dtnext-rules-rlv2/src/rlv2.rs` `set_pinned`。
- 契约：新增 `string-or-null` body 字段能力，生成 `Option<String>` 请求字段；缺失 id
  为 400，显式 null 为合法取消。
- shard：`Rlv2SetPinned`，WAL `op=258`，worker/replay 统一调用规则函数。
- net：`Handler::Rlv2SetPinned`。
- 响应：普通 `playerDataDelta`，仅 `rlv2.pinned` 变化。

## 语义

- 非空 id：必须命中内容包 `Details.<theme>`，否则 400，不写状态/WAL。
- `null` 或空串：写 JSON null；保留 `pinned` 字段而不是删除。
- 相同值重复设置或已 null 再取消：`changed=false`，空 delta、不写 WAL。
- 不修改 `current`（当前对局主题优先于 pinned）和 `outer`。

## 剩余 WEAK

1. 现有官方资料没有 `setPinned` 的端点级 req/res 抓包；响应是否还带空的
   `current/outer` 占位节待验证。本实现只让状态引擎输出真实变化路径。
2. 官方是否拒绝未开放主题没有证据；本实现只校验内容包登记，不校验活动时间。
