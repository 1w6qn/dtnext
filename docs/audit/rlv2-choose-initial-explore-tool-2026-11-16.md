# rlv2 /chooseInitialExploreTool 语义审计（2026-11-16）

## 结论

`/rlv2/chooseInitialExploreTool` 已接通，并同时补齐了 CHALLENGE 开局的
`GAME_INIT_EXPLORE_TOOL` 生产者。请求为 `{"select":"<字典键>"}`，响应为普通 delta。
选择后只消费 pending 并把工具写入 `current.inventory.exploreTool`，不生成事件、
不推进 eventSeq、不写 module。判定 **WEAK**：没有该端点的官服 req/res 抓包，
核心行为来自客户端协议类型、内容包与 DoctorateTs 参考实现；现有官方样本只能旁证
`inventory.exploreTool` 的层级。

## Wire 与权威依据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/chooseInitialExploreTool` | `ServiceCode.cs` |
| 请求 | `RoguelikeSelectInitialExploreToolRequest { select:string }` | 客户端类；同族初始选择抓包 `select` 也是字符串 |
| 响应 | `RoguelikeSelectInitialExploreToolResponse : PlayerDeltaResponse` | 客户端类 |
| pending | `GAME_INIT_EXPLORE_TOOL.content.initExploreTool {step,items}` | `PlayerRoguelikePendingEvent.cs` |
| 选项来源 | `Details.<theme>.ExploreTools` 的字典顺序 | 内容包；当前仅 rogue_3 6 条 |
| 写入 | `current.inventory.exploreTool[e_N]={index,id,count,ts}` | 客户端存档层级 + 参考实现 inventory.ts |

## 实现落点

- `create_game` 仅在 `mode=CHALLENGE` 且内容包 `ExploreTools` 非空时增加一步，
  在 GAME_INIT_RECRUIT 后追加 GAME_INIT_EXPLORE_TOOL；选项键按内容包顺序生成
  `"0".."N-1"`。
- `choose_initial_explore_tool` 从 pending 快照读取选项；不重读内容包，避免 WAL
  重放顺序漂移。
- 成功：移除该 pending，state=WAIT_MOVE，写 `inventory.exploreTool` 的下一个
  `e_N` 槽位（保留 pending 中的 count）。
- 无 pending / 非法 select / 重复调用：200 空 delta，不写 WAL。
- shard：WAL `op=259`，payload `{select}`；replay 用 `record.ts` 重建 `ts`。

## 验证

- `cargo test -p dtnext-rules --test rlv2_explore_tool`：CHALLENGE 生产者、
  消费者、非法/重复选择通过。
- `cargo test -p dtnext-contract --test rlv2_explore_tool_contract`：请求字段与
  handler 绑定通过。
- `cargo check -p dtnext-shard -p dtnext-net --all-targets`：通过。

## 剩余 WEAK

1. 现有抓包没有该端点本身；参考实现会在选择成功后无条件设 WAIT_MOVE，本实现沿用，
   默认它是开局链最后一步。
2. `inventory.exploreTool` 的非空条目没有直接官服抓包；字段形状由客户端存档模型与
   参考实现交叉验证。
3. 内容包顺序依赖不可变包；若热更重排 ExploreTools，旧 pending 仍以快照为准，
   不会被重新编号。
