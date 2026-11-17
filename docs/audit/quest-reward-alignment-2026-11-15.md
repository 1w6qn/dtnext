# 主线记录与特殊剧情奖励对齐（2026-11-15）

本轮仅修正已有 `/quest/getMainlineRecordRewards` 与 `/quest/getCowLevelReward` 的资格、领取粒度、幂等标记及规则结果，不新增端点。保留 `quest.rs` 中此前已完成的剧情首通与主线指针改动。HTTP、WAL 与共享响应集成由主线程验证；本文区分真规则调用证据与尚需外层验证的范围。

## 1. 内容表与客户端证据

当前内容包：`data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。

### 主线记录按绑定关卡领取

- `ZoneTable.ZoneRecordGroupedData` 当前有 4 组、75 个展示奖励条目、73 个不同的 `BindStageId`。全部绑定关卡存在且其 `StageData.ZoneId` 与记录分组一致。
- C# `Torappu.UI.Stage/ZoneRecordViewModel.cs` 的 `LoadData` 对每一条 `RecordRewardInfo.bindStageId` 独立调用 `_CheckRewardAvailable` 与 `_CheckRewardGained`；`CheckAvailableReward` 收集可领且未领的绑定关卡，并去重。
- `_CheckRewardGained(stageId)` 明确检查 `PlayerMainlineRecord.record.ContainsKey(stageId)`，不是按展示节点 `recordId` 检查。
- `D:/develop/ref/LocalArknights/responseFromHy.json` 与 `D:/develop/ref/OpenBachelorS/data/tmpl.json` 的参考存档均含 73 个逐关领取键，例如 `easy_10-01`、`main_10-01`、`tough_10-01`，没有以 `main_10_note_1` 代替这三个键。参考存档用于结构印证，不将其完整状态视为当前官服抓包。
- 官方枚举 `PlayerStageState`：`UNLOCKED=0`、`PLAYED=1`、`PASS=2`、`COMPLETE=3`。失败或演习可以留下 `PLAYED`，不能视为通关。

真实表节点 `main_10_note_1`：

| 绑定关卡 | 该档奖励 |
| --- | --- |
| `easy_10-01` | `2003×3`、`3301×5` |
| `main_10-01` | `3301×5`、`30062×3` |
| `tough_10-01` | `32001×1`、`31014×2` |

特殊重复展示记录：`main_11_note_5` 三条展示项的 `BindStageId` 都是 `main_11-17`，但 EASY、TOUGH 的 `RecordReward` 为空，只有 NORMAL 项实际带 6 件奖励。因此不能在遇到第一个空展示项时就写已领标记，也不能因请求重复而重复发放。

### 附加任务是独立门槛

`ZoneTable.ZoneMetaData.ZoneRecordMissionData` 当前实际读取到 3 条：

| 绑定关卡 | 任务 ID |
| --- | --- |
| `tough_12-06` | `main12_1` |
| `tough_12-11` | `main12_2` |
| `tough_12-18` | `main12_3` |

表文案要求磨难环境三星通关且保护确认身份的暗探。C# `_CheckRewardAvailable(stageId, haveMission)` 在存在附加任务时读取 `PlayerMainlineRecord.additionalMission[stageId]`；`PlayerZoneRecordMissionData` 包含 `state` 以及 `process {target,value}`。

上述两份参考存档和 LocalArknights 的 `user.json`、`t_userdata.json` 中，这三条已完成任务均为 `state=1`、`process.target=1`、`process.value=1`。本次采用保守完成判据：关卡至少 PASS，且对应任务 `state==1`、`target>0`、`value>=target`。缺任务、未完成状态、非正目标、未满进度均拒发。客户端恢复出的 C# 方法体不完整，不能据此臆造其他完成态或把普通通关当作额外任务达成；本轮也不新增附加任务战斗事件。

### 牛关解锁时间与领奖时间独立

- C# `Torappu/PlayerSpecialStage.cs` 将 `unlockTs` 序列化为 `fts`，将 `rewardTs` 序列化为 `rts`。
- 现有存档可预先含 `fts=-1/rts=-1` 的牛关条目，因此“对象存在”不是“已领奖”的证据。
- LocalArknights 的 `user.json` 与 `t_userdata.json` 有真实形状的分离时间，例如 `spst_08-01` 的 `fts=1637386717`、`rts=1637386763`，以及形状不同的 `val`（布尔列表、嵌套进度列表）。不能在领奖时重建并覆盖这些字段。
- 当前表 `spst_08-01` 除 `main_08-14` 普通通关前置外，还有 `PassStageWithEnemyAlive` 额外条件；`spst_17-01` 另有 `ReadStorySome` 和 `KeyItemId`。领奖接口不能自行把普通前置通关升级成完整解锁证据。

## 2. 修前复现

临时独立 Cargo 调用探针直接加载真实内容包、调用现有公开规则，没有搭建替代求值器。修前观察：

```text
only easy cleared, duplicate request: [], marks={}
all only played state1: 发出 main_10_note_1 三个难度的全部奖励
additional mission absent: 仍发出 main_12_note_2 全节点奖励
cow no unlock: [4002×1]
cow unlocked, unclaimed (fts=100,rts=-1): []
```

另已复现：存档存在正确的 `record["easy_10-01"]=1`、但没有错误节点键时，原规则仍会重复发放整节点奖励。

## 3. 最小修正

### 主线记录

1. 请求 ID 去重，每个实际 `BindStageId` 独立处理；空、未知或不在记录奖励表里的关卡不写领取标记。
2. 要求 `dungeon.stages[stageId].state >= 2`；有附加任务定义的关卡再检查上述完整任务状态。
3. 只收集请求关卡自身对应的全部非空 `RecordReward`；同一关卡的多个展示项合并后一次发放。奖励列表必须完整解析且数量为正，坏条目不允许部分领取后写标记。
4. 只有实际入账后才写 `mainline.record[stageId]=1`。任何已有逐关领取键均视为已领，与客户端 `ContainsKey` 口径一致。
5. 返回共享 `grant::GrantOutcome {items,reward_items}`，通过 `grant_rewards_with_chars` 取得同一次真实发货的完整 `ItemGet`。`items` 保留原聚合结果，`reward_items` 保留逐次 `charGet`；不为构造响应再次发干员。

### 历史错误节点键

旧代码只有在给整个节点发奖时才写 `record[recordId]`。因此本次遇到旧节点键时，保留它并阻止该节点任意绑定关卡再次领取，不删除旧标记、不按新规则补发，也不擅自生成逐关历史领取键。

这会保守保留旧节点状态，客户端仍可能缺少正确的逐关展示标记。由于没有当时的内容包版本与发货事实，无法可靠判断或迁移每个历史档位；本轮不以再次发奖来“修复”展示。确需历史迁移时应基于可核验的发货记录单独处理。

### 牛关

只接受既有 `cowLevel[stageId]` 对象的 `fts>0`、`rts<=0`。缺解锁对象、非正 `fts` 或已存在正 `rts` 均不发奖。

奖励仍来自 `S_extraInfo[0].Rewards`，物品定义缺失或数量非法则整批不领。实际入账后只将原对象的 `rts` 更新为当前时间，保留 `fts`、`val`、`id`、`type` 及未知字段。不创建解锁事实、不伪造 `val`，也不添加 C# 未声明的 `unlockTs/rewardTs` JSON 键。

## 4. 修后真规则验证

临时探针的以下断言全部通过：

| 场景 | 结果 |
| --- | --- |
| 仅 easy 通关；请求重复 easy | 只发 easy 的两件奖励一次；仅写 easy 领取键 |
| 全部关卡仅 PLAYED=1 | 不发奖、不写标记 |
| 部分可领，随后 main 达 PASS=2 | 先只领 easy，之后只领 main；不提前发 tough |
| 已领 easy，再请求 easy/main/main | 只发 main；重复请求为空 |
| 历史 `main_10_note_1` 标记 | 三档均不再发，旧标记保留 |
| `main_11-17` 三展示绑定和重复请求 | 正确发出唯一非空奖励列表一次，共 6 件 |
| 附加任务缺失、state=0、非正目标、进度未满 | 全部拒发且不写该关领取键 |
| 附加任务 state=1 且正目标满值 | 只发该绑定关卡奖励 |
| 牛关缺对象、fts=-1/0、rts>0 | 不发奖 |
| 牛关 fts=100、rts=-1/0 | 可领一次；rts 更新，原 fts/val/未知字段保留 |
| 仅普通前置通关、特殊解锁 fts 仍为 -1 | 不发牛关奖励 |
| `main_10-10` 新海蒂 CHAR 奖励 | 一次真实入队，`charGet.isNew=true`；非 CHAR 为 null |
| 已拥有海蒂再领该奖励 | `charGet.isNew=false` 且带真实潜能结果；重复领取为空 |
| 完整玩家种子上的独立用例 | 60 分区完整种子上的 15 组规则调用及重复请求均符合预期 |

`cargo check -p dtnext-rules --offline` 与相关源码 `git diff --check` 通过。临时 Rust 源码、独立 Cargo 清单及锁文件按约定移除，不增加持久化测试。

## 5. HTTP 与响应契约交接

保留在忽略目录中的纯数据夹具：

- `tmp/quest-reward-http-20261115/seed.json`：从现有完整玩家 JSON 复制后构造，60 个分区、133 名干员，未触碰原状态目录或 WAL。
- `seed-owned-heidi.json`：由上述种子经实际 `grant_char` 生成，专供重复干员响应验证。
- `cases.json`：15 个独立用例，含请求路径、请求体、应发奖励、应新增领取键和重复请求为空的预期。每个用例使用独立 UID 与指定种子的全新副本；奖励入账比较应使用该副本的前后差值。

关键可直接复用的状态：

```json
{"mainline":{"record":{"easy_10-06":1,"main_10_note_4":1},"additionalMission":{"tough_12-06":{"state":1,"process":{"target":1,"value":0}},"tough_12-11":{"state":1,"process":{"target":1,"value":1}}}}}
```

`seed.json` 内 `easy_10-01=3/main_10-01=1` 用于部分可领；`easy_10-06/main_10-06=3` 用于已领 easy 后只领 main；`easy/main/tough_13-01=1` 用于 PLAYED 拒发；`main_10-10=3` 且未拥有海蒂用于 CHAR；`spst_08-01` 为已解锁未领奖且含嵌套 `val` 与未知字段。

响应核验：

- C# `SpecialStoryStageRewardResponse`：顶层 `rewards: List<ItemBundle>` 与 `playerDataDelta`；当前牛关外层布局符合，不需要 `charGet`。
- C# `ZoneRecordRewardRequest.stageId` 是 `string[]`；`ZoneRecordRewardResponse.items` 为 `List<ItemGet>`，元素另有 `charGet`。原外层字段 `items/playerDataDelta` 正确，原仅序列化 `GrantedItem{id,count,type}` 的桥接会丢失 CHAR 结果。现在规则返回完整 `reward_items`，分片须使用该字段；共享桥接与类型元数据由主线程集成，本轮不在 `quest.rs` 仿造响应对象。

## 6. WAL 升级边界

旧 op94/95 只记录请求输入，升级后按新规则重新求值可能得到不同于旧错误实现的结果。本轮不声称能自动恢复旧错误日志的发货事实，也不执行自动退款或补发。

若需要旧日志严格保真，最小方案仍需版本隔离：新请求使用独立 op 或语义版本字段，旧 op 继续进入冻结的旧结算逻辑；仅给新请求加版本字段、但仍让旧输入调用新规则，并不能还原历史发货。主线程的 HTTP/强杀恢复验证应明确针对本轮新生成日志。
