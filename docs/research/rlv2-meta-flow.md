# rlv2（集成战略）剩余未实现端点盘点：A 两条完整 spec + B 十一条形状/语义/切片

- 生成日期：2026-11-15
- 工作区：D:/develop/DoctorateNext（本清单为只读调查，未改任何产品代码）
- 调查对象：A 两条「有官方抓包但未实现」端点；B 十一条「有客户端 ServiceCode/客户端路由常量但无抓包」端点；C 已派发的 13 条只作边界说明，不重复盘点。
- 主要证据：客户端 2.7.71 反编译树 D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp、抓包 D:/develop/DoctorateTs/reference/tmp、内容包 D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json、参考实现 D:/develop/DoctorateTs/app/game/modules/roguelike/、D:/develop/ref/。
- 证据等级：A＝抓包实测或客户端源码逐行可核对；B＝参考实现或既有文档结论，与抓包不冲突；C＝按客户端类/命名/枚举推断，未实测。每条都标了等级，不把推断写成事实。

## 0. 结论先行

1. **A1 /rlv2/battlePass/getReward 适合做成一个独立小切片**：不需要 current 对局，只读外层 `outer.<theme>.bp` 与 `details.<theme>.milestones`，写 `bp.reward` 并回 `items`；无 pending、无状态机。按参考实现，未知主题/无 bp 应返回空 items，不报 500。
2. **A2 /rlv2/useTotem 是中等切片，不能只按「消耗两块板」实现**：请求固定是 2 个图腾实例（1 布局 + 1 本因），响应顶层 `nodeIndex` 是本次实际命中的节点；布局决定选点规则，本因决定挂什么效果；还要处理协语、世相板对、坍缩值、used/affix 消耗。可先做「校验 + 选点 + 挂效果 + 消耗 + 回 nodeIndex」，节点效果由客户端按 mark 表现，不需要在服务端跑战斗数值。
3. **B 十一条里，对 e2e 主线最有价值的是 `confirmZoneReward` 与 `specialZone/leave`**；但本仓 Rust 当前没有 `zoneReward` / 特殊区运行时状态（crates 下 grep 只命中契约生成物），完整语义要同时补状态生产者，不只是加 handler。若只为解除客户端卡 pending，可先做「清 pending + 回 WAIT_MOVE」的最小实现并在代码里标 TODO。
4. **低风险快赢**：`setPinned`（写 `rlv2.pinned`，校验主题存在）、`nodeMission/giveUp`（nodeMission.state=3，回 WAIT_MOVE）、`chooseInitialExploreTool`（消费 GAME_INIT_EXPLORE_TOOL pending，发一件调查装备）。
5. **当前 e2e 的 EXPEDITION 卡点仍应由 194 切片解除**（`/rlv2/expeditionChoice` + `/rlv2/game/confirmExpeditonReturn`）。本清单不建议重复做 EXPEDITION；194 之后下一批按 §3 的优先级取。
6. 基线差异：派发说明写「当前 17 条已实现」；本次读取主工作区 `contracts/endpoints.json` 时 /rlv2 已有 **19 条 state=implemented**（17 条 + 2.7.91 的 `/rlv2/buyGoods`、`/rlv2/leaveShop`，应是其它切片已加入）。A/B 的 13 条仍全部不在契约，计数不受影响。

## 1. A 类：有官方抓包、当前未实现（完整 spec）

### 1.1 /rlv2/battlePass/getReward（战令/月度小队里程碑领奖）

#### 1.1.1 路由与客户端类【A】

| 项 | 值 |
| --- | --- |
| path / method | `/rlv2/battlePass/getReward`，POST |
| 客户端路由常量 | `Torappu.UI.RoguelikeTopic/RoguelikeTopicService.cs:27 BATTLEPASS_GET_REWARD` |
| 请求类 | `Torappu.UI.RoguelikeTopic/RoguelikeTopicBpGetRewardRequest`：`public string theme;`、`public List<string> rewards;` |
| 响应类 | `Torappu.UI.RoguelikeTopic/RoguelikeTopicBpGetRewardResponse : PlayerDeltaResponse`：额外 `public List<ItemGet> items;` |
| ServiceCode | 不在 `ServiceCode.cs` 的 348 常量表里；只在主题服务类与抓包出现（m08644 已指出） |
| 契约状态 | `contracts/endpoints.json` 无此 path；`generated.rs` 也无对应 ServiceCode/TypeMapping |

#### 1.1.2 抓包样本【A】

目录：`D:/develop/DoctorateTs/reference/tmp/`

- 请求：`rlv2_battlePass_getReward_request267.json`（73 B）
  `{"theme":"rogue_2","rewards":["bp_level_165"]}`
- 单奖响应：`rlv2_battlePass_getReward_response266.json`（8897 B）
  `items=[{"type":"MATERIAL","id":"31054","count":3}]`；`playerDataDelta.modified.inventory.31054=22`（绝对值，不是 +3）；`modified.rlv2.outer.rogue_2.bp={point:59248, reward:{bp_level_1..bp_level_165 全量字典，每个 1}}`。
- 另一份多奖响应：`rlv2_battlePass_getReward.json`（9411 B，未配套请求文件）
  `items=[30155×1, 4001×50000, 2004×20, 31024×3, 3302×10]`；`bp.point=58848`；`bp.reward` 只到 `bp_level_164`。
- 抓包口径：2 份响应、1 份请求；第一份是单奖，第二份证明一次请求可返回多个 items。没有「拒绝/未达成」样本。

#### 1.1.3 请求字段与响应形状

请求：

```json
{"theme":"<主题 id，如 rogue_2>","rewards":["bp_level_165","..."]}
```

- `theme` 必填；客户端不校验主题是否存在，服务端要兜底。
- `rewards` 是里程碑 id 数组；元素来自 `details.<theme>.milestones[].id`，不是等级数字。

响应（A 级抓包）：

```json
{
  "items": [{"type":"MATERIAL","id":"31054","count":3}],
  "playerDataDelta": {
    "modified": {
      "inventory": {"31054": 22},
      "rlv2": {"outer": {"rogue_2": {"bp": {"point": 59248, "reward": {"bp_level_1":1, "...":1}}}}}
    }
  }
}
```

- `items` 是**本次实际领取**的物品，不是全部可领取项；每个元素形如 `{type,id,count}`。
- `playerDataDelta.modified.inventory.<itemId>` 是领取后的**绝对值**（抓包 31054 从 19 → 22，delta 直接给 22）。
- `playerDataDelta.modified.rlv2.outer.<theme>.bp` 是外层进度：`point` 是已累计的战令点数，`reward` 是「已领取里程碑 → 1」的字典。抓包显示 `reward` 是**全量字典**（165 个键），不是只给本次新增的键；实现时若走仓库的 delta 生成器，应确认它序列化的是取代整个 bp 对象，而不是只写单个键。
- `bp.point` 在本端点**不变**（59248 与请求前相同，第二个样本 58848 也是既有进度）；本端点不扣点数、不加点数。

#### 1.1.4 可判定语义（按参考实现 + 抓包交叉）【A/B】

参考实现：`D:/develop/DoctorateTs/app/game/modules/roguelike/battle-nav.ts:893-923 battlePassGetReward`。

逐条：

1. 取 `milestones = details[theme]?.milestones ?? []`；若 `outer[theme]?.bp` 不存在，直接返回 `{items: []}`（不报 500）。【B，2026-10-09 修复注释】
2. 对请求里的每个 `rewards[i]`：
   - 找不到同 id 的 milestone → 跳过；
   - `bp.reward[rewardId]` 已存在 → 跳过（已领取，幂等）；
   - `milestone.tokenNum` 不是有限数字 → 跳过（配置异常防御）；
   - `(bp.point ?? 0) < milestone.tokenNum` → 跳过（未达成）；
   - 通过则 `bp.reward[rewardId] = 1`。
3. 若 `milestone.itemCount > 0`，把 `{type: milestone.itemType, id: milestone.itemID, count: milestone.itemCount}` 追加到本次 items。
4. 最后逐项 `gainItem`（往玩家库存加物品），响应把本次 items 回给客户端。
5. **没有整体失败**：一个奖励不合法只跳过该条，其余仍可领取；不因未知主题/未知里程碑抛业务错误。
6. 重复请求同一条奖励：第一次写 `bp.reward`，第二次因已存在而跳过，items 为空；不会重复发物品。

#### 1.1.5 数据来源表

`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`：

- `details.<theme>.milestones[]`：每项字段 `id`（`bp_level_N`）、`level`、`tokenNum`、`nextTokenNum`、`itemID`、`itemType`、`itemCount`、`isGoodPrize`、`isGrandPrize`、`isReturnDisplay`、`returnSortId`。
- 实测 `details.rogue_2.milestones` 的 `bp_level_165` = `{level:165, tokenNum:59000, nextTokenNum:59400, itemID:"31054", itemType:"MATERIAL", itemCount:3}`；`bp_level_1` = `{tokenNum:200, itemID:"4001", itemType:"GOLD", itemCount:20000}`。
- `grandPrizes` 不是本端点的数据源；它由 `/rlv2/battlePass/buyReward` 使用（本清单不展开）。
- 玩家状态：`rlv2.outer.<theme>.bp = {point:int, reward:dict<string,int>}`；`outer` 的 9 个固定节为 `bank,bp,buff,collect,mission,challenge,monthTeam,record,activity`。

#### 1.1.6 校验与副作用

- 校验：主题存在；`bp` 存在；reward id 在 milestones 中；未领过；`tokenNum` 合法；`point >= tokenNum`。
- 副作用：`bp.reward[id]=1`；库存增加 `itemCount`（`itemCount<=0` 不发物品但仍算领取）；响应 items 只含本次新领。
- 不修改：`bp.point`、`current`、`outer` 其他节、任务/关卡状态。
- 幂等性：已领的 reward 再请求 → 跳过；响应 items 空、delta 空（或仅全量 bp 原样）。
- 拒绝语义：参考实现没有业务错误；未知 theme/缺 bp 返回空 items。是否应返回 400 属未验证项（官方可能静默）。

#### 1.1.7 未验证 / 风险

- 【未验证】未知 theme 或缺 bp 时，官方是空 items 还是 400/业务码；抓包只有成功样本，TS 的空 items 是参考实现口径。
- 【未验证】一次请求多个 rewards 时，`bp.reward` 的 delta 是全量字典还是只新增键；抓包单奖样本是全量字典，但无法区分「服务端只写一个键、delta 序列化整个对象」与「服务端逐个写全量」。
- 【未验证】`tokenNum` 与 `point` 的关系是否为「point 是累计 token 数」；抓包是 59248/58848 与 milestone tokenNum 59000 的对比，符合累计量口径。
- 【风险】如果仓库 delta 生成器按字段级 diff 输出 `bp.reward.<id>=1`，客户端可能只看到新增键；建议按现有 `outer.bp` 全对象 delta 口径实现，并用探针对拍全量字典。

#### 1.1.8 建议切片

独立 P1 小切片：新增 contract 路由 + 请求/响应布局 + 规则函数 + handler；无 current 依赖、无 pending、无 WAL 新操作。适合先于 A2 做，作为「外层进度类」端点的样板。

---

### 1.2 /rlv2/useTotem（萨米「密文板」宣告）

#### 1.2.1 路由与客户端类【A】

| 项 | 值 |
| --- | --- |
| path / method | `/rlv2/useTotem`，POST |
| 客户端路由常量 | `Torappu.UI.Roguelike.RL03/RL03Service.cs:9 USE_TOTEM` |
| 请求类 | `Torappu.UI.Roguelike.RL03/RL03UseTotemRequest`：`public List<string> totemIndex;`、`public List<string> nodeIndex;` |
| 响应类 | `RL03UseTotemResponse : PlayerDeltaResponse`：额外 `public List<string> nodeIndex;` |
| ServiceCode | 不在 `ServiceCode.cs` 的 348 常量表；只在 RL03Service 与抓包出现 |
| 契约状态 | `contracts/endpoints.json` 无此 path；`generated.rs` 无对应 ServiceCode/TypeMapping |

#### 1.2.2 抓包样本（7 组请求/响应）【A】

目录：`D:/develop/DoctorateTs/reference/tmp/`，请求 `rlv2_useTotem_req_<n>.json`，响应 `rlv2_useTotem_res_<n>.json`。

| 响应 | 请求 | totemIndex（布局 + 本因） | 请求 nodeIndex | 响应 nodeIndex | 说明 |
| --- | --- | --- | --- | --- | --- |
| res_1815 | req_1816 | t_2 = A_L1（布局，manual） + t_7 = G_E2（本因） | `["2"]` | `["2"]` | 手动选点，原样回显 |
| res_1889 | req_1890 | t_1 = B_L4（布局，auto） + t_3 = B_E5（本因） | `null` | `["100","101"]` | 自动选「右侧 1 列内节点」 |
| res_1953 | req_1954 | t_2 = A_L1（布局，manual） + t_4 = G_E2（本因） | `["402"]` | `["402"]` | 手动选点回显 |
| res_1991 | req_1992 | t_5 = R_L5（布局，auto） + t_11 = R_E3（本因） | `null` | `["300","302","203"]` | 随机 3 处战斗节点 |
| res_2011 | req_2012 | t_8 = boss2_a（布局） + t_9 = boss2_b（本因） | `["101"]` | `["101"]` | 世相板对 |
| res_2019 | req_2020 | t_6 = B_L2（布局，manual） + t_13 = B_E7（本因） | `["102"]` | `["102"]` | 手动选点；B_E7 无效果物品 |
| res_2391 | req_2392 | t_4 = R_L6（布局，auto） + t_3 = R_E6（本因） | `null` | `["201","202","400","102","200","0","301"]` | 自动选「所有战斗节点」 |

请求全部是 **2 个 totemIndex**；7 份里 `nodeIndex` 为 null 或单元素数组，没有多选手动样本。响应全部有顶层 `nodeIndex`，其中 2011 还带 `pushMessage`。

#### 1.2.3 状态模型

玩家当前状态（抓包与客户端类）：

- `current.module.totem.totemPiece[]`：每项 `{id, index, used, ts, affix?}`。
  - `id` = 板 id（如 `rogue_3_totem_A_L1`），来自内容包；
  - `index` = 实例 id（`t_1`、`t_2`…），**请求 `totemIndex` 用的是这个**；
  - `used` = 是否已消耗；
  - `ts` = 获得时间；
  - `affix` = 修辞（subBuff）id，可空；如抓包 `t_10` 带 `affix:"rogue_3_totem_enchant_4"`。
- `current.module.totem.predictTotemId`（可选）：部分响应出现，客户端用于预测下一块板；本端点可不主动改。
- `current.module.chaos`：`{level,value,curMaxValue,chaosList,deltaChaos?,lastBattleGain,predict?}`。
- `current.module.vision`：`{value,isMax}`，useTotem 不改它（响应里出现是 current 整体 delta 的一部分）。

#### 1.2.4 请求语义

```json
{"totemIndex":["t_2","t_7"],"nodeIndex":["2"]}
```

- `totemIndex`：长度必须为 2（抓包 7/7），元素是**实例 index**，不是板 id；两个必须分别是「布局（pos=0）」与「本因（pos=EFFECT）」，顺序按参考实现可互换，抓包样本恰好都是布局在前。
- `nodeIndex`：
  - 布局 `isManual=true`：客户端把玩家选中的节点实例 id 传上来；服务端校验/过滤后原样返回并挂效果。
  - 布局 `isManual=false`：客户端传 `null`（或空数组）；服务端按布局规则自动选点，返回实际命中节点。
  - 抓包中 `null` 只出现在 auto 布局，手动布局都传了 1 个节点；没有多选手动样本。

#### 1.2.5 布局/本因数据（内容包）

文件：`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`，路径 `modules.rogue_3.totemBuff`。

- `totemBuffDatas`：43 条 = 21 布局（`pos=0`）+ 22 本因（`pos="EFFECT"`）。
- 每条字段：`totemId,color,pos,rhythm,normalDesc,synergyDesc,archiveDesc,combineGroupName,bgIconId,isManual,linkedNodeTypeData{effectiveNodeTypes,blurNodeTypes},distanceMin,distanceMax,vertPassable,expandLength,onlyForVert,portalLinkedNodeTypeData`。
- 颜色：`RED/GREEN/BLUE/ALL`，以及 `0`（世相）。世相板对：`combineGroupName="boss"` 且必须 `rogue_3_totem_boss2_a` + `rogue_3_totem_boss2_b`。
- `subBuffs`：4 条修辞（延续/自足/循环/广阔），实例上的 `affix` 指向这里。
- `moduleConsts`：如 `maxChaosLevel/maxChaosSlot/chaosPredictDescription`。
- 效果物品：`details.rogue_3.items` 里的 `node_effect_<后缀>_a` / `_b` / `_c`。本因 id `rogue_3_totem_<X>` → `node_effect_<X>_a`（基础）、`_b`（协语强化）；例外：`G_E6` 与 `B_E7` 没有效果物品，`boss2_b` 用 `node_effect_boss`。

#### 1.2.6 可判定语义（参考实现 + 抓包）

参考实现：`D:/develop/DoctorateTs/app/game/modules/roguelike/modules/totem.ts:145-321 RoguelikeTotemManager.use`。

1. **主题门控**：只有持有 `totem` 模块的主题（rogue_3）可用；否则参考实现抛 400「当前主题不支持图腾结社」。【B】
2. **实例校验**：两个 index 必须都找到 totemPiece、不是同一个、都未 used；否则失败（不消耗、不改状态）。【B】
3. **角色判定**：按板数据的 `pos` 识别布局/本因，各一；顺序无关。【B】
4. **世相板对**：任一板 `combineGroupName="boss"` 时，必须恰好 `boss2_a` + `boss2_b`，否则失败。【B】
5. **选点**：
   - 参考实现先按当前区域构造可达距离；`distanceMax<=0` 视为只对本节点（distance=0）；否则要求 distance 在 `[distanceMin,distanceMax]`；
   - `linkedNodeTypeData.effectiveNodeTypes` 为空表示不限制类型；否则节点类型名必须命中；节点类型名到数值的映射见 `ROGUE3_NODE`（BATTLE_NORMAL=1/ELITE=2/BOSS=4/REST=16/INCIDENT=32/ENTERTAINMENT=128/UNKNOWN=256/WISH=512/SACRIFICE=1024/EXPEDITION=2048/SHOP=4096/PORTAL=8192/STORY=32768/STORY_HIDDEN=65536）。【B】
   - 手动布局：过滤请求 nodeIndex，只保留合法节点并去重；过滤后为空 → 失败（NO_TARGET）。【B】
   - 自动布局：参考实现当前会用空请求 list 过滤后失败，但抓到自动布局返回 100/101、300/302/203、7 个战斗节点 ⇒ **官方 auto 布局是服务端选点，不是要求客户端传 null 后失败**；Rust 实现必须补 auto 选点。【A 反证 B】
6. **效果挂载**：
   - 对每个命中节点，按本因解析 effectId，并给节点 `attach` 数组追加 `node_effect_...`（去重）；抓包：1815 节点 2 挂 `node_effect_G_E2_a`；1889 节点 100/101 挂 `node_effect_B_E5_a`；1953 节点 402 挂 `node_effect_G_E2_a`；1991 节点 300/302/203 挂 `node_effect_R_E3_a`。【A】
   - 协语：同色或含 `ALL` → 用 `_b` 档；抓包 2391（R_L6 + R_E6 同 RED）在节点上同时挂 `node_effect_R_E6_a` 与 `node_effect_R_E6_b`。B_E7 无效果物品，2019 节点不挂 attach，与「无效果」一致。【A】
   - 世相：抓包 2011 节点 101 挂 `node_effect_boss`，且节点 `type` 变成 **32768（STORY，命运所指）**；参考实现写的是 `STORY_HIDDEN=65536`，二者冲突，需真机/更多抓包确认。【A 抓包 vs B 参考实现冲突】
   - 修辞「广阔」：参考实现在选中节点之外再随机一处合法节点并挂效果，并把它加入响应 nodeIndex；抓包无该修辞样本。【B/未验证】
7. **消耗**：
   - 两个请求实例的 `used=true`（抓包 7/7）；其他实例不动。
   - 参考实现还清空两块实例的 `affix`；修辞「延续」首次宣告不消耗（抓包无样本）。【B/未验证】
8. **坍缩值**：参考实现 `chaos.reduceChaos(1)`，协语 + 修辞「循环」再 -1；抓包各次 `chaos.value` 在两次 useTotem 之间被其它事件推高，无法单端点归因，故只能标「参考实现口径」。【B/未验证】
9. **计数/事件**：参考实现 `runProgress.totemsUsed++`，协语发 `Rlv2TotemResonance`（对应勋章），每次成功宣告发月度委托 `UseTotem` 计数；本仓是否已有这些计数器需实现时核对。【B】
10. **状态**：抓包响应 `current.player.state` 仍为 `WAIT_MOVE`，没有新建 pending；本端点不消费 PREDICT/SACRIFICE 等其它 pending。【A】

#### 1.2.7 响应形状

```json
{
  "nodeIndex": ["2"],
  "playerDataDelta": {"modified": {"rlv2": {"current": {"module": {"chaos": {}, "totem": {}, "vision": {}}, "map": {}, "record": {}}}}},
  "pushMessage": {"..."}
}
```

- 顶层 `nodeIndex`：本次实际命中节点 id 列表；手动布局回显过滤后的请求，自动布局返回服务端选点。
- `playerDataDelta`：抓包 `modified.rlv2.current` 至少含 `module`（chaos/totem/vision）+ `map` + `record`，部分含 `player`/`buff`。这是 current 整体 delta 的表现，不要据此推断 useTotem 改了 vision。
- `pushMessage` 在 res_2011 出现；响应类继承 `PlayerDeltaResponse`，布局里应允许可选 pushMessage。

#### 1.2.8 校验失败语义

- 参考实现 `use()` 返回 `{ok:false,reason}`，**不抛错、不消耗、不改状态**；路由层是否把 `ok:false` 变成 400 需看 TS 路由包装（本调查未找到 RL03 路由包装，标未验证）。
- 对本仓建议：结构错误（totemIndex 长度≠2、实例不存在/已用、角色不匹配、boss 板对不匹配）→ 400 + 中文 msg；无合法目标节点 → 400 或空操作，需按客户端行为二选一，先按「400」fail-closed 并在 NOTES 标未验证。
- 客户端本地已过滤不可用板/节点，服务端只做兜底；不要因为客户端重复点击导致重复消耗（used 校验即可幂等拒绝）。

#### 1.2.9 数据表/引用清单

- 内容包：`modules.rogue_3.totemBuff.totemBuffDatas`、`.subBuffs`、`.moduleConsts`；`details.rogue_3.items`（node_effect_*）；`details.rogue_3.nodeTypeData/subTypeData`（节点类型名与数值）；`modules.rogue_3.chaos`（坍缩值上限/等级）。
- 客户端：`Torappu/PlayerRoguelikeV2.cs:849 affix`、`:867 List<InventoryTotem> totemPiece`；`RL03TotemBuffView.cs:400-459 _OnConfirmBtnClick/_SendUseTotemRequest`；`RL03TotemBuffViewModel.cs:344 GetCurTotemIndexList`、`:372 GetCurSelectNodeList`（只回 MANUAL_SELECT 且 isManualSelected 的 node.instId）。
- 参考实现：`modules/totem.ts:145-321`；`sami.ts:43-101 ROGUE3_NODE`；`sami.ts:88 ROGUE3_NODE_NAME`。
- 抓包：`rlv2_useTotem_req_1816/1890/1954/1992/2012/2020/2392.json` 与对应 res。

#### 1.2.10 建议切片

中等 P1/P2 切片，可按两阶段：
- 阶段 1（最小可玩）：theme/totem 模块门控 + 2 实例校验 + 布局/本因角色 + 世相板对 + 手动/自动选点 + attach 效果 + used/affix 消耗 + nodeIndex 响应；不做 chaos/计数/勋章。
- 阶段 2：chaos -1、协语计数、runProgress.totemsUsed、勋章/月度委托事件、修辞四类效果（尤其「广阔」额外节点）。
依赖：需要 `current.module.totem` 状态与内容包读取；若 Rust 当前 rlv2 current 尚未保留 module.totem，需先补状态字段。

## 2. B 类：有 ServiceCode/客户端路由、无抓包（11 条）

说明：以下 11 条在 `contracts/endpoints.json` 均不存在；在 `crates/dtnext-contract/src/generated.rs` 中能看到 ServiceCode 但 `implemented:false`（除特别说明外），响应类型在客户端均为 `PlayerDeltaResponse` 子类（即服务端回 `playerDataDelta`，通常无顶层业务字段）。全部 **无抓包样本**，语义等级以 B/C 为主，禁止把参考实现当官方事实。

### 2.1 /rlv2/chooseInitialExploreTool

- 请求类：`RoguelikeSelectInitialExploreToolRequest { string select; }`；响应：`RoguelikeSelectInitialExploreToolResponse : PlayerDeltaResponse`。
- 请求字段：`select` 为**选项下标字符串**（"0"…），不是物品 id；客户端按 `event.content.initExploreTool.items[select]` 取项。
- 参考实现：`D:/develop/DoctorateTs/app/game/modules/roguelike/game-init.ts:639-649`；事件生产 `events.ts:95-108 challengeExploreToolItems`（仅 `mode=CHALLENGE` 且 `details.<theme>.exploreTools` 非空时追加 GAME_INIT_EXPLORE_TOOL）。
- 语义：找 pending `GAME_INIT_EXPLORE_TOOL`；无事件/无该项 → 直接返回（不报错）；有则移除该 pending、发物品、state=WAIT_MOVE。
- 数据表：`details.<theme>.exploreTools`（键为物品 id，值含 `trapId/trapDesc`）；当前只有 rogue_3 有 6 条。
- 风险：`select` 的下标顺序由服务端生成 items 的顺序决定，若服务端表遍历顺序与客户端不一致，会选错；参考实现用对象键顺序，Rust 需固定排序（建议按表 JSON 键序 + 下标映射）。
- 建议：P1 快赢；实现成本低，但要与 createGame 的 pending 生产者一起改。

### 2.2 /rlv2/confirmZoneReward

- 请求类：`RoguelikeZoneRewardRequest { string itemType; }`；响应 delta。
- 请求字段：`itemType` 客户端可空；TS 参考实现**完全不看**该字段，只消费当前 `status.zoneReward` 并发放全部。
- 参考实现：`battle-nav.ts:850-861`。
- 语义：若 `current.status.zoneReward` 非空 → 逐个发物品、清空；state=WAIT_MOVE；无 zoneReward 也回 WAIT_MOVE。
- 数据表：没有一张「区域奖励表」；奖励由层末逻辑从 `details.<theme>.relics` 的 `pool_relic_all` 取一件（TS `event.ts:389-400`），存进 `current.status.zoneReward`（键 z0，`{id,count,instId}`）。区域元数据在 `details.<theme>.zones`。
- 现状风险：Rust crates 中 grep `zoneReward|zone_reward` 只命中 `generated.rs` 契约条目，**没有运行时状态与生产者**。所以「加一个 handler」只能让客户端不 404；要真正发奖，必须补 current.status.zoneReward 字段和层末填充逻辑（类似 TS event.ts）。
- 建议：P0 主线切片；最小实现可先「清 pending + WAIT_MOVE」，完整实现需带状态生产者，否则客户端可能显示空奖励但至少不卡死。

### 2.3 /rlv2/copper/gild

- 请求类：`RoguelikeGildRequest { string choice; bool leave; }`；响应 delta。
- 参考实现：`logic.ts:632-642 copperGild` → `modules/copper.ts:1016-1035 gild`。
- 语义：`leave!=0` → 清 pending、state=WAIT_MOVE；否则 `choice` 是铜钱袋键，`cm.gild(choice)`：该铜钱 layer+1、isDrawn=1，并生成 `GILD_COPPER` pending 事件 `{type,cost,priceId}`；成功与否都回 WAIT_MOVE。
- 数据表：`modules.<theme>.copper.copperData`、`copperGildTypeData`、`changeCopperMap`、`moduleConsts`；仅持有 copper 模块的主题（rogue_5/6）。
- 风险：`gild` 不带 gildIndex，只加层不给品相变体；官方可能通过后续 pending 选择品相，本端点只做「升级一次」，参考实现口径需真机核对。
- 建议：P2 主题专属；rogue_5/6 铜钱系统整体可后置。

### 2.4 /rlv2/nodeMission/giveUp

- 请求类：`RoguelikeGiveUpNodeMissionRequest`（空体）；响应 delta。
- 参考实现：`logic.ts:539-543`。
- 语义：若 `current.status.nodeMission` 存在 → `state=3`（放弃）；全局 state=WAIT_MOVE；无 nodeMission 也回 WAIT_MOVE。
- 数据表：`details.<theme>.taskData`（任务定义）；nodeMission 运行时在 current.status。
- 风险：`state` 枚举值需与客户端一致（3=放弃，参考实现口径）；本仓是否已有 nodeMission 状态/任务生产者需先 grep。
- 建议：P1 快赢，但依赖 nodeMission 生产者；若当前 Rust 未实现 nodeMission 整体，可延后。

### 2.5 /rlv2/rerollNode

- 请求类：`RoguelikeRollNodeRequest { string nodeIndex; }`；响应 delta。
- 参考实现：`grid-nav.ts:26-183 rerollNode`（较长，含主题分支）。
- 语义：按 `current.cursor.zone` 找节点；无节点 → 返回；有 `refresh` 才处理：`usedCount >= maxCount` 拒绝；消耗 `details.<theme>.gameConst.refreshNodeItemId`（如 rogue_4 的「一缕构想」）；`refresh.usedCount++`；按 `details.<theme>.rollNodeData[zoneId]` 重抽节点类型/关卡；部分节点类型（险路恶敌/去伪存真等）不可刷新，不扣费。
- 数据表：`details.<theme>.rollNodeData`（按 zoneId 分组）、`gameConst.refreshNodeItemId`；主题差异大，rogue_4 有官方基础次数 1 的明确依据，其它主题次数/消耗无官方记载。
- 风险：参考实现代码含大量 ROGUE4/ROGUE6 特判；不要按「所有主题统一 refresh.count」实现。
- 建议：P2；先只做 rogue_4（有数据依据），其它主题等抓包/主题专切片。

### 2.6 /rlv2/sacrificeChoice

- 请求类：`RoguelikeSacrificeRequest { string choice; bool leave; }`；响应 delta。
- 参考实现：`modules/sacrifice.ts:58-137`；入口 `logic.ts:591-597`。
- 语义：`leave!=0` → 移除 SACRIFICE/SCENE 中的 sacrifice pending，WAIT_MOVE；否则 `choice` 是「被选中那一件的键」：
  - 零件（scrap）：命中 `module.scrap.inventory` 的实例键 → 删除该零件（若是 activeVehicle 则下车），按 `module.scrap.scrapItemToType` 同稀有度随机回一件；
  - 藏品：`choice` 为 `r_N`，删除该藏品，从 `pool_relic_all` 随机未拥有藏品，池空回金币；
  - 成功时发 `gift_on_sacrifice` 藏品 buff 物品；最后 checkZoneEnd、WAIT_MOVE。
- 数据表：`details.<theme>.items`（`canSacrifice`、`value` 8/12 才可献祭）、`modules.<theme>.scrap.scrapItemToType`、buff 黑板 `gift_on_sacrifice`、`details.<theme>.relics`。
- 抓包：0；参考文档（D:/develop/ref/openbachelors-roguelike/docs/ROGUELIKE_NOTES_full.md:463）有 `{"choice":"r_9","leave":0}` 的格式记载，但该仓库对 sacrificeChoice 也只是空壳转发（`bp_rlv2.py:11851-11862` 调 manager 的 hasattr 方法），不能当语义证据。
- 建议：P2；零件/藏品双分支 + pending 生命周期较复杂，适合主题专切片。

### 2.7 /rlv2/setPinned

- 请求类：`RoguelikePinTopicRequest { string id; }`；响应 delta。
- 参考实现：`game-init.ts:37-48`；另有 `D:/develop/ref/OpenBachelorS/src/openbachelors/bp/bp_rlv2.py:1623-1633` 直接写 `rlv2.pinned`（不校验）。
- 语义：`id` 必须是 `details` 中登记的主题 id；写顶层 `rlv2.pinned=id`；无 current 依赖。
- 数据表：`details.<theme>` 只用于主题存在性校验；`rlv2.pinned` 是玩家顶层字段（基线存档示例 rogue_4）。
- 风险：不校验会接受任意字符串（参考实现注释明确说原实现有该缺陷）；建议按 TS 做主题校验。
- 建议：P1 快赢；实现成本最低，可作为「外层字段写」样板。

### 2.8 /rlv2/specialZone/leave

- 请求类：`RoguelikeSpecialZoneLeaveRequest`（空体）；响应 delta。
- 参考实现：`battle-nav.ts:876-891`。
- 语义：先清 pending；然后：
  - rogue_5「岁兽残识」SKY：若 `module.sky.activeZone != null` 且主题是界园 → `sky.leave(true)`（清烛火、回界园原位置），WAIT_MOVE；
  - 若 `module.gridZone.portal.active` → `leavePortal()` 并返回；
  - 否则 `checkZoneEnd()`，state=WAIT_MOVE。
- 数据表：`modules.<theme>.sky`（rogue_5）、`modules.<theme>.gridZone`（rogue_6/网格区）、`details.<theme>.zones`（区域结束判定）。
- 现状风险：Rust crates 中无 specialZone/sky/gridZone 运行时状态（grep 只命中契约/rlv2_map 的静态数据），完整实现需先有特殊区/网格区模块；若只为 e2e 解卡，先做「清 pending + WAIT_MOVE」。
- 建议：P0 主线切片（与 confirmZoneReward 同批）；但要注意它可能掩盖“特殊区未真正进入”的状态缺口，需要和 e2e 路径确认。

### 2.9 /rlv2/stashRecruitTicket

- 请求类：`RoguelikeStashTicketRequest { string index; }`；响应 delta。
- 参考实现：`recruit-flow.ts:92-108`。
- 语义：`index` 是招募票实例 id；票不存在/state=2 已招募/state=3 已关闭/from=initial 初始票 → 拒绝；留存上限（官方 `recruitStashMaxNum`，rogue_5/6=15；TS 用 `inventory.stashRecruitLimit`，缺省 3）满则拒绝；按 `details.<theme>.stashableTickets[ticket.id].stashedTicketId` 映射（缺省 `<ticket.id>_candle`），把 stashed id 追加到 `inventory.stashRecruit`，原票 state=3/list=[]，移除该票 RECRUIT pending。
- 数据表：`details.<theme>.stashableTickets`（仅 rogue_5=43 条、rogue_6=47 条非空；rogue_1-4 为空）、`gameConst.recruitStashMaxNum`（rogue_5/6=15）、`recruitTickets/upgradeTickets`。
- 风险：rogue_1-4 没有存票表 → 该端点对它们应拒绝或空操作；TS 的 fallback 3 与内容包 15 不一致，需以官方字段为准。
- 建议：P2，与 useStashedTicket 成对做；只对 rogue_5/6 有意义。

### 2.10 /rlv2/useStashedTicket

- 请求类：`RoguelikeStashedTicketUseRequest { string id; }`；响应 delta。
- 参考实现：`recruit-flow.ts:110-167`。
- 语义：`id` 可以是旧票实例键或 stashed 变体 id；按 `stashableTickets[ticket.id].stashedTicketId` 解析出 `storedId`；在 `inventory.stashRecruit` 中找到并消费一张；从 `recruitTickets/upgradeTickets` 校验 storedId 可生成；发新票、激活并创建 RECRUIT pending；参考实现用 per-manager FIFO 队列避免并发重复消费。
- 数据表：同 2.9；只 rogue_5/6 非空。
- 风险：并发/重复请求的幂等是主要坑；参考实现专门加了队列。Rust 侧如果单玩家串行（协议 seqnum）可简化，但仍要校验 stash 记录。
- 建议：与 stashRecruitTicket 同一 P2 切片。

### 2.11 /rlv2/upgradeNode

- 请求类：`RoguelikeUpgradeNodeRequest { RoguelikeEventType nodeType; }`；响应 delta。
- wire 注意：`RoguelikeEventType` 上有 `[JsonConverter(typeof(StringEnumConverter))]`，wire 是枚举名（如 `"REST"`、`"BATTLE_SHOP"`、`"ALCHEMY"`），不是数字；客户端请求类没有 JsonProperty 覆盖。
- 参考实现：`modules/node_upgrade.ts:115-177`；入口 `grid-nav.ts:185-188`。
- 语义：只对 rogue_4 `modules.rogue_4.nodeUpgrade.nodeUpgradeDataMap` 有意义；按 `outer[theme].collect.nodeUpgrade[nodeType].unlockList` 与 `currUpgradeIndex` 状态机：
  - `currUpgradeIndex<5`：取 `permItemList[nodeLevel=curr+1]`，push upgradeId 到 unlockList，消耗 `costItemId/costItemCount`，执行即时效果，发 `PermUpgrade` 勋章事件；
  - `==5`：执行一次 `tempItemList` 加深，push temp upgradeId，消耗，计数；`>=6` 无操作。
- 数据表：`modules.<theme>.nodeUpgrade.nodeUpgradeDataMap.<nodeType>.permItemList/tempItemList`（字段 `upgradeId,nodeLevel,costItemId,costItemCount,desc`）；当前只有 rogue_4 有该模块。
- 风险：即时效果依赖具体 upgradeId（发构想/藏品/消除年代等），不能只写 unlockList；参考实现有一张硬编码效果表，Rust 需按表实现或先只做状态/消耗。
- 建议：P2；rogue_4 主题专属，优先级低于主线收尾。

## 3. 已派发 13 条边界（C 类，本清单不重复）

以下 13 条已有任务在做，本清单只列名字，避免重复：

- 191 商店族（6）：`/rlv2/refreshShop`、`/rlv2/shopAction`、`/rlv2/shopBattleStart`、`/rlv2/bankPut`、`/rlv2/bankWithdraw`、`/rlv2/confirmTraderReturn`。
- 193 地图交互（5）：`/rlv2/readEndingChange`、`/rlv2/nodeMission/closeTip`、`/rlv2/nodeMission/confirm`、`/rlv2/getTicketAssistList`、`/rlv2/recruitAssistChar`。
- 194 远征（2）：`/rlv2/expeditionChoice`、`/rlv2/game/confirmExpeditonReturn`。

另外：`/rlv2/buyGoods`、`/rlv2/leaveShop` 已在当前契约中（2.7.91 商店拆分入口），也不在本清单的 11 条里。

## 4. 与 e2e 主线的关系及下一批 2-3 个切片建议

### 4.1 e2e 现状

- 当前 e2e 卡在 pending `EXPEDITION`；194 的 `expeditionChoice` + `confirmExpeditonReturn` 落地后应解除，不需要把 194 再做一遍。
- 194 之后，普通主题主线继续走层末/特殊区时，客户端可能调用 `confirmZoneReward`、`specialZone/leave`；二者当前 404，因此是下一批最直接的阻塞点。但本仓 Rust 还没有这两个端点所需的运行时状态（见 2.2/2.8），必须把「状态生产」纳入切片，否则只能做空壳。
- `chooseInitialExploreTool` 只在 `mode=CHALLENGE`（深入调查）开局出现，不影响普通 e2e；适合作为独立小切片，不要把它排到主线收尾之前。
- `setPinned`、`nodeMission/giveUp` 是低风险独立项，适合搭车做，不阻塞 e2e。

### 4.2 建议下一批三个切片（优先级从高到低）

**切片 A（P0，主线收尾，建议与 194 之后立刻做）：confirmZoneReward + specialZone/leave**

- 范围：两个端点 + 最小状态字段；先实现「清 pending / 回 WAIT_MOVE / 发已有 zoneReward」，再做层末奖励生产者和特殊区真实离开。
- 理由：194 解除 EXPEDITION 后，层末与特殊区是客户端最容易继续卡住的两个 pending 出口；两者都是「收尾型」端点，失败会直接卡 UI。
- 风险：Rust 无 zoneReward/sky/gridZone 运行时状态；完整语义需要新增状态，工作量比「加两个 handler」大，切片描述里要写清楚阶段。

**切片 B（P1，快赢，可并行）：chooseInitialExploreTool + setPinned + nodeMission/giveUp**

- 范围：三个独立小端点；都有客户端类、参考实现和内容包依据；除 chooseInitialExploreTool 依赖 createGame 的 GAME_INIT_EXPLORE_TOOL pending 外，其余互不依赖。
- 理由：改动小、可分别探针验证；setPinned 可以顺手补官方主题校验，nodeMission/giveUp 只改状态，chooseInitialExploreTool 只消费一个 pending。
- 风险：nodeMission 状态生产者是否已存在需先核；chooseInitialExploreTool 的 index 顺序要与服务端 items 生成顺序绑定。

**切片 C（P1/P2，功能补齐）：stashRecruitTicket + useStashedTicket**

- 范围：成对实现，仅 rogue_5/6 有内容包数据（stashableTickets 43/47 条，recruitStashMaxNum=15）。
- 理由：两条端点必须一起做才闭合（存票不取回没有意义）；参考实现完整，客户端类简单；不影响普通主题 e2e，适合主线之外的并行功能切片。
- 风险：需要 inventory.stashRecruit、招募票状态机、RECRUIT pending；并发/重复请求的幂等要专门测。

### 4.3 剩余 P2（不进下一批，排主题专切片）

- `copper/gild`（rogue_5/6 铜钱系统的一部分，需 copper 模块与 GILD_COPPER pending）
- `sacrificeChoice`（scrap/relic 双分支 + gift_on_sacrifice + pending 生命周期）
- `rerollNode`（主题差异大，建议先只做 rogue_4）
- `upgradeNode`（仅 rogue_4，需 nodeUpgrade 状态机 + 即时效果表）
- A2 `useTotem` 若按两阶段做，也可放在这一批之后（但它有 7 组抓包，证据最强，实际可提前到 A 类切片之后）。

## 5. 证据与局限

- 抓包是 2.7.x 时期的历史样本，不是 2.7.71 真机新抓；A1 的请求/响应样本来自同一份 tmp 目录，无法确认客户端版本与服务器版本。A2 的 7 组样本时间戳集中在 1714613xxx-1714619xxx（2024-05），主题是 rogue_3，能确认机制形状，但不能确认当前线上数值。
- B 类全部无抓包：请求/响应类来自 2.7.71 反编译树，语义来自 TS 参考实现或客户端 UI 推断，等级 B/C；实现前应先用真机或工具抓一条样本确认 wire（尤其 `nodeType` 枚举字符串、`select` 下标、`itemType` 是否可空）。
- 内容包版本：本清单读的是 D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json；字段名按官方 PascalCase（TS 侧是 camelCase 生成类型），Rust 读表时注意大小写与 `itemID/itemId` 差异。
- 本清单只盘点端点，不包含以下既有问题：rlv2 pending 状态机、WAL 语义、delta 生成器对 current/outer 的差分策略、客户端 pushMessage 白名单。实现切片时需另做代码审计。
- 本清单未改任何产品代码、未 git add/commit；仅写本文件。
