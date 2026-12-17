# rlv2 /rerollNode 语义审计（2026-11-16）

> **当前对照（2026-12-09）**：旧报告所述次数、费用与强制商店不再全缺；当前[萨卡兹刷新规则](../../crates/dtnext-rules-rlv2/src/rlv2/sarkaz/refresh.rs)已处理。完整权重及其它强制类型仍须分开核对。

## 结论

`/rlv2/rerollNode` 已接通契约、规则、WAL、shard 与 net。当前只开放内容证据最完整的
`rogue_4`「变化」节点：校验当前地图节点、刷新次数和构想成本后，按
`rollNodeData.<zone>.groups` 重选不同类型，扣一个未使用构想，`usedCount+1`，并为
战斗节点重选同层关卡。判定 **WEAK**：wire/存档节点字段与内容包数据可核对，但没有任何
官方 rerollNode 请求/响应抓包，权重类 buff、其它主题与精确 delta 粒度仍未证实。

## Wire 与证据

| 项 | 结论 | 依据 |
| --- | --- | --- |
| 路由 | `POST /rlv2/rerollNode` | `ServiceCode.ROGUELIKE_ROLL_NODE` |
| 请求 | `RoguelikeRollNodeRequest { nodeIndex:string }` | 2.7.71 客户端类；契约 body required |
| 响应 | `RoguelikeRollNodeResponse : PlayerDeltaResponse` | 客户端类；只有 `playerDataDelta` |
| 节点刷新字段 | `refresh={usedCount,count,cost}` | 官方 `account/syncData/2024-12-15T01-35-30-615Z.json` 的 rogue_4 地图节点 |
| 刷新类型池 | `Details.<theme>.rollNodeData.<zoneId>.groups[].nodeType` | 内容包 `roguelike_topic_table` |
| 消耗 | `GameConst.refreshNodeItemId`（rogue_4=`rogue_4_fragment_I_1`） | 内容包；构想槽在 `module.fragment.fragments` |
| 战斗 stage | `Stages[].Key` 按 `ro4_n_<zone>_` / `ro4_e_<zone>_` 前缀 | 内容包；与地图生成器同口径 |

## 规则

成功必须同时满足：

1. 有进行中的 rogue_4 对局，`state=WAIT_MOVE` 且 pending 为空；
2. cursor zone 能在 `current.map.zones` 中定位，目标节点存在于该 zone；
3. 节点有 `refresh`，类型不是险路恶敌/去伪存真；
4. `usedCount < count`（生成器占位 `count>=90` 按官方基础 1 处理）；
5. 至少有一个未使用构想可支付 `cost`（也兼容 inventory.consumable 数值形态）；
6. 刷新组中存在与旧类型不同的可生成类型，战斗类型能找到 stage。

成功写入：

- 节点 `type` 改为刷新组内确定性抽取的新类型；
- 战斗节点更新 `stage`，非战斗节点移除旧 `stage`；
- `refresh.usedCount += 1`，保留原 `count/cost`；
- 消耗的构想槽 `used=true`；若走 consumable 回退则扣减数量；
- 不改 player.state/pending/cursor/trace，不生成 pending。

任一校验失败返回 `Ok(false)`：不扣构想、不换型、不写 WAL。

## 实现落点

- 规则：`crates/dtnext-rules-rlv2/src/rlv2.rs:reroll_node` 与三个内容包辅助函数。
- shard：`Rlv2RerollNode`，WAL `op=261`，worker 与 replay。
- net：`Handler::Rlv2RerollNode`。
- 契约：`RoguelikeRollNodeRequest/Response + delta`，生成物仅 `playerDataDelta`。

## 验证

- `cargo test -p dtnext-rules --test rlv2_reroll`：3/3。
- `cargo test -p dtnext-contract --test rlv2_reroll_contract`：2/2。
- `cargo check -p dtnext-shard -p dtnext-net --all-targets`：通过。

## 剩余 WEAK

1. 无官方 rerollNode 请求/响应抓包，精确 delta 字段集合未知。
2. `add_node_refresh_count`、`set_node_refresh_cost`、权重 buff、强制类型通宝尚未接入。
3. 仅开放 rogue_4 标准 zone；rogue_5 通宝与 rogue_6 隐藏层榜单规则未猜测。
4. 当前地图生成器尚未自然写入 `refresh`，需要导入档/后续生成器切片才能完整触发。
5. 构想消耗优先标记同 id 的未使用 fragment；官方具体选择哪一枚构想未被抓包裁决。
