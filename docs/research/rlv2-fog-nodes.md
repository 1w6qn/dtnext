# rlv2 rogue_3 迷雾节点语义取证报告（visibility/type/stage/vision）

> **实施状态（第一百八十三切片，2026-11-13）**：本文 §5 的 7 步修法已落地（`crates/dtnext-rules-rlv2/src/rlv2_map.rs` 的 Grid shadow/`generate_zone_with_truth`，`rlv2.rs` 的 `recompute_fog`/`reveal_entry_layer`/`refresh_cursor_fog`/`spend_route_key`、moveTo/moveAndBattleStart 用 shadow、`finishBattleReward` 预写邻接战斗 stage、VISION 奖励与难度惩罚、eventSeq 兜底）。验证 `tmp/s184/probe.mjs` 71/0；遗留：`vision_limitation_up`、`zone_s_*` 特区、请求 stageId 不信任、旧档无 truth 只能 400。

> task-133 / 只读调研 / 2026-11-13
> 结论对象：`/rlv2/moveTo`、`/rlv2/moveAndBattleStart` 在 rogue_3（萨米）迷雾地图上的行为，以及 `module.vision` 的推进。
> 证据分级：**[抓包]** 官方客户端与官服交互的响应原文（`D:/develop/DoctorateTs/reference/tmp/rlv2_*.json`）；**[内容包]** `D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`；**[dump]** 2.7.71 反编译 C#（`D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp`）；**[参考]** `D:/develop/DoctorateTs/app/game/modules/roguelike`（参考实现，部分注释自标待验证）；**[本仓]** 当前 Rust 代码；**[推断]** 由上述证据归纳，未直接证实。
> 唯一新增文件：本报告。未改产品代码、契约、其它文档，未 git 操作。

## 0 结论速览

1. **迷雾节点的 wire 形状**：`type=256`（`RoguelikeEventType.UNKNOWN`）+ `visibility`；战斗类隐藏节点 `visibility=2`（`HIDE_BATTLE`），非战斗类 `visibility=1`（`HIDE_INVISIBLE`）；**没有 stage、没有 fts**。`visibility` 是客户端渲染枚举，不是服务端真实类型 [抓包][dump]。
2. **隐藏真实类型必须由服务端保存**：`/rlv2/moveTo` 请求只有 `to`，官方却能在落点写出真实 `type=4096`（BATTLE_SHOP）；`/rlv2/moveAndBattleStart` 请求虽有 `stageId`，但目标节点若仍 masked，服务端也必须知道它是战斗节点才能放行。当前生成器把真实 type 覆盖成 256 后没有旁路保存，这是根因之一 [抓包][本仓]。
3. **官方揭示发生在响应里，不是客户端本地计算**：每次 `moveTo` / `moveAndBattleStart` / 战斗奖励 / 场景结算的响应都可能带回被改写的目标列和后续列（真实 type + `visibility=0`）；客户端只按响应更新地图 [抓包][dump]。
4. **抵达战斗目标时，目标列 + 下一列被点亮**：`moveAndBattleStart` 到 x1 会把 x2 列点亮，到 x2 会把 x3 列点亮；目标列所有节点同列揭示，target 写 fts，兄弟节点不写 fts；target 若为战斗节点写 stage [抓包]。
5. **moveTo 只揭示目标列，不点亮下一列**：`moveTo` 到 x2 后 x3 仍 masked；随后 `selectChoice` 结算场景时才把 x3 点亮。`moveTo` 对 vis=2 战斗节点返回 400 是**合理的**，响应契约也无法返回 battleId，真正要修的是 `moveAndBattleStart` [抓包][本仓]。
6. **战斗奖励结束时预分配下一场 stage**：`finishBattleReward` 会给「当前 cursor 的 next 邻接中的战斗节点」写 stage（1687 只写 x1,1；1701 写 x1,2 与 x2,1），客户端随后用 `focusNode.stageId` 组装开战请求。当前 Rust 的 `finish_battle_reward` 完全没做这件事 [抓包][本仓]。
7. **visibility 可以被重新隐藏**：1701 响应里 x3 两节点短暂变成 `type=4096, visibility=0`，1703 响应又变回 `type=256, visibility=1`。说明官方每次按当前 vision/cursor 重算未访问列，而不是单调揭示；实现不能假设「点亮后永不回退」 [抓包]。
8. **vision 是可见列半径的核心**：抓包支持以下模型（[推断，强]，见 `3）：
   - 进层（cursor.position=null）：可见列 = 入口列起 `max(1, vision-1)` 列（vision2→1 列，vision3→2 列）；
   - moveTo：只揭示目标列；
   - moveAndBattleStart：目标列 + 紧邻下一列（最多 2 列）；
   - finishBattleReward / 选到 vision 的 chooseBattleReward / selectChoice：按 cursor 起 `vision` 列重算，并叠加已访问列；
   - 已访问列（含 `fts>0` 的列）始终可见；BATTLE_BOSS 节点始终可见。
9. **vision 初值 3 来自开局分队 immediate_reward**：`rogue_3_band_1/2/3/4/9/10/11/12` 的 buff 含 `immediate_reward {id:"rogue_3_vision",count:3}`；抓包 createGame 时 vision=0，chooseInitialRelic 后=3。难度 >=12 进第 1/3/5 层再 -1（抓包 modeGrade7→3、modeGrade15→2）[抓包][内容包][参考]。
10. **纵向通路（key 边）扣的就是 vision 本身**：内容包 `gameConst.keyItemId = unlockRouteItemId = "rogue_3_vision"`，`items.rogue_3_vision.type="VISION"`。抓包 1703 走 key 边后 vision 3→2，导致 x3 回退为 masked。当前 Rust 在 `move_to` 里把 keyItemId 当 `inventory.consumable` 查，rogue_3 会误判「钥匙不足」；`move_and_battle_start` 则完全不校验/扣 key 边 [抓包][内容包][本仓]。

## 1 数据模型与客户端消费

### 1.1 节点字段

`Torappu/PlayerRoguelikeNode.cs:8-60`：

~~~csharp
public RoguelikeNodePosition pos;       // x,y
public List<RoguelikeNodeLine> next;    // 出边，可带 key
public RoguelikeEventType type;         // 256 = UNKNOWN
public int nodeDisplaySubType;          // wire: style
public long fts;                        // first visit timestamp（秒）
public PlayerNodeDetailContent realContent;
public List<string> attach;
public RoguelikeShop shop;
public List<...SceneContent> scenes;
public string stage;
public PlayerNodeForesightType visibility;   // :56
~~~

`Torappu/PlayerNodeForesightType.cs:6-15`：

~~~csharp
public enum PlayerNodeForesightType { NORMAL, HIDE_INVISIBLE, HIDE_BATTLE, PRESAGE }
// NORMAL=0, HIDE_INVISIBLE=1, HIDE_BATTLE=2, PRESAGE=3
~~~

- `visibility` 参与节点渲染/焦点详情：HIDE_INVISIBLE 与 HIDE_BATTLE 的隐藏面板只在 `isNextStep` 时显示（`RL03DungeonNodePlugin.cs:197-203`），PRESAGE 显示详情（`RL03FocusForesightPlugin.cs:362-401`）[dump]。
- 客户端不根据 `visibility` 自己算揭示；它只消费服务端下发的 type/visibility/stage/fts [dump][抓包]（响应里同列兄弟节点会一起改，客户端没有对应的本地 reveal 逻辑）。

### 1.2 节点“真实类型”的丢失点

当前 `crates/dtnext-rules-rlv2/src/rlv2_map.rs` 的 `grid_rogue3` 先在内存里生成真实 type（`:534-553`），随后在 `:555-569` 对 x>0：

~~~rust
grid.set_type(x, y, UNKNOWN);          // 256
grid.set_visibility(x, y, hidden_kind); // 战斗 2 / 非战斗 1
~~~

第 >=2 层的 `grid_rogue3_zone` 同样处理（`:1093-1109`）。`Grid`（`:177-192`）只有一份 `types/stages`，覆盖后没有 shadow；`into_zone`（`:328-375`）直接序列化公开字段。于是服务端自己也不知道 masked 节点的真实 type/stage，这是 `moveAndBattleStart` 只能靠「已有 stage」放行的直接原因。

## 2 抓包证据（按时间顺序）

抓包目录：`D:/develop/DoctorateTs/reference/tmp`。响应 id 为奇数、对应请求 id 通常为 id+1；下文 **res/req** 均指该目录文件名中的编号。

### 2.1 进层：只揭示入口列（及低难度多一列）

| 文件 | 难度 | vision | cursor | 可见列（z1） | 说明 |
|---|---|---|---|---|---|
| `rlv2_finishEvent_res_1061` | modeGrade7（req_1044） | 3 | null | x0、x1 | x1 三节点真实 type（2/1/128），无 stage |
| `rlv2_finishEvent_res_1671` | modeGrade15（req_1650） | 2 | null | 仅 x0 | x0,0/x0,1 stage=ro3_n_1_3/ro3_n_1_4 |
| `rlv2_finishEvent_res_1237/2155/2255/2427` | 15 | 2 | null | 仅 x0 | 同上形状 |
| `rlv2_leaveShop_res_1123/1739` | — | 3/2 | null（z2） | x0,x1 / 仅 x0 | 层间同样规则 |
| `rlv2_selectChoice_res_1809/2385` | — | 2 | null（z3） | x0 + x4（boss） | x4 是 BATTLE_BOSS，始终可见；x2/x3 仍 masked |

- `rlv2_finishEvent_res_1671` 的 x1/x2/x3 全部 `type=256`：x1,0 `vis=1`，x1,1/x1,2 `vis=2`；x2 同样；x3 两节点 `vis=1`（BATTLE_SHOP 非战斗）[抓包]。
- 进层可见列数与 vision 的关系：vision3→2 列，vision2→1 列；vision1 的特区入口（`selectChoice_res_2337`，zone88）只可见 x0，也符合 `max(1,vision-1)` [抓包][推断]。

### 2.2 第一次战斗后：vision 上升与地图重算

run 1649（modeGrade15，进层 vision2）：

~~~text
1671 finishEvent         vision2  z1 仅 x0 可见
1673 confirmPredict      状态 PENDING→WAIT_MOVE
1675 moveAndBattleStart  to(0,0)  map 不变（x1.. 仍 masked）
1677 battleFinish        vision2
1679/1681 chooseBattleReward
       请求选 index=1,sub=0 → item rogue_3_vision x1
       响应 vision3，地图变为 x0、x1、x2 全 vis0 真实 type；x3 仍 masked
1683..1685 继续领完其余奖励
1687 finishBattleReward  x1,1 被写入 stage=ro3_n_1_1（下一场可达战斗节点）
1689 moveAndBattleStart  to(1,1) → target x1,1 type1 vis0 stage ro3_n_1_1 fts=1714613237
~~~

关键点：

- `rogue_3_vision` 是战斗奖励中的普通 item；选择后 `module.vision.value` 2→3，并在同一响应里把可见列扩到 x0..x2（`1681`）[抓包]。
- `1681` 的 x2 全部真实 type 但**没有 stage**；只有 x1,1 在 `1687` 拿到 stage。说明 stage 不是「揭示即分配」，而是 `finishBattleReward` 对 cursor 的 next 邻接战斗节点分配 [抓包][推断]。
- `1689` 的 target x1,1 是**已揭示**节点；这不是难点。第二场战斗之所以在私服卡住，是因为第一场战斗后没有做 `finishBattleReward` 的揭示/stage 预分配，客户端拿着 masked/无 stage 的节点去 `moveAndBattleStart`，服务端 `type&7==0 && stage.is_none()` 直接 400。

### 2.3 第三场战斗：key 边扣 vision，visibility 回退

同一 run 继续：

~~~text
1701 finishBattleReward  cursor(1,1)  x3,0/301 变为 type=4096 vis0（x1,x2,x3 全可见）
1703 moveAndBattleStart  to(1,2)（x1,1→x1,2 是 key=true 纵向边）
       vision 3→2；x3,0/301 又变回 type=256 vis1
       target x1,2 type2 vis0 stage=ro3_e_1_2 fts=1714613348
       x2,1 type1 stage=ro3_n_1_2（上一轮已分配），fts 缺失
~~~

- 1701 的 x3 可见不是「已探索」：x3 两节点没有 fts，1703 立即回退为 masked。说明服务端每次按当前 vision/cursor 重算未访问列的可见性，**不是单调揭示** [抓包]。
- 1701→1703 的唯一 action 是 `moveAndBattleStart` 走 key 边；vision 恰减 1。内容包把 key 物品定义成 `rogue_3_vision`，参考实现 `battle-nav.ts:491-513` 扣 key 时发出 `{id: rogue_3_vision, count:-1}`，由 `inventory.ts:703` 落到 `module.vision.addValue`。因此这是 vision 消耗，不是普通 consumable [抓包][内容包][参考]。

### 2.4 moveTo / selectChoice：目标列 vs 下一列

同一 run：

~~~text
1719 moveTo_req_1720  to(2,2)（场景节点）
       res 1719：x2 目标列可见；x3 仍 masked
1723 selectChoice_res_1723：cursor 仍(2,2)，x3 变为 type4096 vis0
1725 moveTo_res_1725  to(3,1)
       target x3,1 type4096 vis0 fts=1714613468；sibling x3,0 type4096 vis0 无 fts
       request 1726 = {"to":{"x":3,"y":1}}
~~~

- `moveTo` 只揭示目标列；场景结算 `selectChoice` 才揭示下一列 [抓包]。
- `moveTo` 能落到 masked 的非战斗节点（x3,1 原本 `vis=1`，真实 type=BATTLE_SHOP=4096）；服务端必须从 shadow 取真实 type 才能生成 BATTLE_SHOP 事件，不能只用 256 去 `build_scene_content` [抓包][本仓]。
- `moveTo` 抓包 51 对（`docs/research/rlv2-move-scene.md:12`）没有一对落点是战斗节点；客户端把战斗节点交给 `moveAndBattleStart`。所以 `move_to` 里 `hidden_battle` 返回 400「请使用 /rlv2/moveAndBattleStart」与官方客户端行为一致，**不应改成直接开战**（moveTo 响应没有 battleId 字段，返回结构也不允许）。

### 2.5 首战新层：目标列 + 下一列

run 1043（modeGrade7，进层 vision3）：

~~~text
1061 finishEvent          x0,x1 可见，x1 三节点无 stage，x2/x3 masked
1065 moveAndBattleStart   to(0,0)：x0 目标列；x1 已可见；x2 仍 masked
1079 moveAndBattleStart   to(1,0)：target x1,0 type2 vis0 stage=ro3_e_1_3
                          x2 三节点全部真实 type（无 stage），x3 仍 masked
1095 moveAndBattleStart   to(2,0)：target x2,0；x3 两节点 type4096 vis0
1109 moveTo               to(3,0)：target fts=1689739553，sibling 无 fts
~~~

- `1079` 目标 x1：下一列 x2 全亮，x3 仍 masked；`1095` 目标 x2：下一列 x3 全亮。与「目标列 + 下一列」一致 [抓包][推断]。
- `1079/1095` 的 x3 是 BATTLE_SHOP=`4096`，非战斗；所以点亮 x3 不需要 stage。

### 2.6 请求 stageId 与响应 stage 一致（但权威性未证）

| 请求 | 请求 stageId | 响应 target stage |
|---|---|---|
| `rlv2_moveAndBattleStart_req_1676` (to 0,0) | ro3_n_1_3 | `res_1675` x0,0 = ro3_n_1_3 |
| `req_1690` (to 1,1) | ro3_n_1_1 | `res_1689` x1,1 = ro3_n_1_1 |
| `req_1704` (to 1,2) | ro3_e_1_2 | `res_1703` x1,2 = ro3_e_1_2 |
| `req_1080` (to 1,0) | ro3_e_1_3 | `res_1079` x1,0 = ro3_e_1_3 |
| `req_1096` (to 2,0) | ro3_n_1_2 | `res_1095` x2,0 = ro3_n_1_2 |

- 官方客户端确实用 `focusNode.stageId` 组装请求（`RoguelikeSquadState.cs:393` 取 stageId；`RoguelikeSquadState.cs:74-86` 组装 `to/stageId/squad`）。
- 但这些抓包里 target 的 stage **在请求前已由 `finishBattleReward` 写好**，因此「服务端是否信任请求 stageId」仍未验证。当前 Rust 注释（`rlv2.rs:704`）也说「官方参考实现不消费 stageId，本实现同样忽略（WEAK）」。
- 实现建议：**服务端以 shadow/自身 stage 为准**，请求 stageId 只做可选校验；不要把它当权威，否则客户端可换关卡。

## 3 揭示规则（[推断，强] 的统一模型）

以下模型可逐条覆盖 `2 的所有非异常样本；标注 WEAK 的部分见 `7。

### 3.1 可见列集合

设当前层入口列为 `entry_x`（本仓生成器恒 0；rogue_6 例外），当前 cursor 为 `cx`，vision 值为 `v`（缺省 3），已访问列 = 列内任一节点 `fts>0` 的列。

~~~text
进层（cursor.position=null）:
  visible = [entry_x, entry_x + max(1, v-1) - 1]

moveTo(to):
  visible ∪= [to.x]                       // 只目标列

moveAndBattleStart(to):
  visible ∪= [to.x, to.x+1]               // 目标列 + 下一列

finishBattleReward / 选到 VISION 的 chooseBattleReward / selectChoice:
  visible = visited_columns ∪ [cx, cx + v - 1]

任意时刻:
  BATTLE_BOSS 节点所在列可见（抓包中 zone3 的 x4、zone5 的 x5 在进层即真实 type=4 + stage）
~~~

对应抓包：

- 进层 vision3/p1 x0,x1；vision2 仅 x0（`2.1）。
- 1681 vision3、cursor x0：`[0, 0+3-1]=[0,2]`，x2 亮、x3 masked（`2.2）。
- 1701 vision3、cursor x1：`[1,3]`，x3 亮，x0 因已访问保留（`2.3）。
- 1717 vision2、cursor x1：`[1,2]`，x3 masked；1719 moveTo x2 只亮 x2，x3 仍 masked；1723 selectChoice 后 `[2,2+2-1]=[2,3]`，x3 亮（`2.4）。
- 1079 vision3、target x1：moveAndBattleStart 只加 `[1,2]`，x3 不亮；1095 target x2 加 `[2,3]`，x3 亮（`2.5）。

### 3.2 揭示后的字段变化

目标列整体：

- `type` 从 256 改回真实类型；
- `visibility=0`；
- target 节点写 `fts=now`（仅 target，兄弟不写；见 1689/1725/1109）；
- target 是战斗节点时写 `stage`；非战斗目标不写 stage（1725 target BATTLE_SHOP）；
- 被揭示列里「下一场可达」的战斗节点可能提前写 stage（1687/1701），其余战斗节点仍无 stage（1689 x2 的 type1 无 stage）。

回退时：

- 未访问、未被当前 vision 覆盖的列，节点被重写回 `type=256 + visibility=1/2`，并清空 stage（1703 x3）；已访问列和已写 fts 的 target 不回退 [抓包]。
- 因此实现应把「可见性重算」与「已访问列/已点亮 stage」分开，不能简单只往 0 改。

### 3.3 stage 分配时机

- 战斗奖励结束（`finishBattleReward`）时，对 **当前 cursor 的 next 邻接中、真实类型为战斗的节点** 写 stage：
  - 1687：cursor(0,0) next 含 x1,1 → 写 stage=ro3_n_1_1；x1,0 是 BATTLE_SHOP 不写；x1,2 不在 next 中不写。
  - 1701：cursor(1,1) next 含 x2,1（BATTLE_NORMAL）与 x1,2（BATTLE_ELITE，key 边）→ 两者都写；x1,0 非战斗不写。
- 这样客户端在点击前就能拿到 `focusNode.stageId`；与「服务端先分配、客户端回填请求」的抓包一致 [抓包][推断，强]。
- WAL 重放注意：当前 `finish_battle_reward` 重放调用无 `now`（`crates/dtnext-shard/src/lib.rs:13153-13161`），若此处用 `pick_battle_stage(now,...)` 会产生非确定性。推荐 **在地图生成时就把每枚隐藏战斗节点的 stage 选好并存入 shadow**，`finishBattleReward` 只做「把 shadow stage 拷到 public node」，无 RNG、无 now。

### 3.4 vision 初值/增减/上限

内容包 `modules.rogue_3.vision`：

| value | sightNum | level | canForesee | dividedDis | 说明 |
|---|---|---|---|---|---|
| 1 | 1 | 2 | false | 2 | 设备破损 |
| 2 | 2 | 2 | false | 2 | 设备破损 |
| 3 | 3 | 3 | false | 3 | 正常运作 |
| 4 | 4 | 4 | false | 4 | 运行良好 |
| 5 | 5 | 4 | false | 4 | 运行良好 |
| 6 | 6 | 5 | true | 21 | 专业改装，全图 |

`moduleConsts.maxVision=6`。

- 初值 3：分队收藏品 `rogue_3_band_1/2/3/4/9/10/11/12` 的 `immediate_reward {id:"rogue_3_vision",count:3}`；抓包 createGame vision=0、chooseInitialRelic 后 vision=3 [抓包][内容包]。
- 难度扣减：modeGrade>=12 进 zone_1/3/5 时 -1（参考 `sami.ts:895-913` / `node-attach.ts:255-259`；抓包 modeGrade7→3、modeGrade15→2 证明 zone1 也扣）[抓包][参考]。
- 增长：战斗奖励/场景奖励里的 `rogue_3_vision` 直接加 vision（`inventory.ts:703`）；上限 6，达到置 `isMax=true` [参考][抓包：1681 vision2→3]。
- 消耗：纵向 key 边 -1（`2.3`）；树篱之途（未知节点/特殊区）参考注释另 -1，未取证；科学主义分队重设未取证。
- `dividedDis` 与 `sightNum` 在 value1-4 数值相同，无法从抓包区分；value5 的 sightNum=5、dividedDis=4 可区分但无抓包。本报告采用 `sightNum`（即 vision 值本身）作为列半径；实现可先按 `sightNum`，把 `dividedDis` 作为待校正项 [未验证]。

### 3.5 为什么 `move_to` 不该直接开战

- 抓包 51 对 moveTo 无战斗落点；客户端专门用 `/rlv2/moveAndBattleStart` 启动战斗 [抓包][dump：`RoguelikeSquadState.cs:55` 的 serviceCode 分支]。
- `RoguelikeMoveToRequest` 只有 `to`，响应是普通 delta，没有 battleId；即使服务端在 moveTo 内部替玩家开战，客户端也拿不到 battleId，无法进入战斗。
- 因此当前 `move_to` 对 `node_type & 0b111 != 0 || visibility==2` 回 400「请使用 /rlv2/moveAndBattleStart」是正确方向；本切片不要把它改成「允许 vis2」。真正卡点是 `moveAndBattleStart` 对 masked 目标无 stage 时 400（`rlv2.rs:781-785`）。

## 4 当前实现差距（[本仓]）

### 4.1 地图生成

- `crates/dtnext-rules-rlv2/src/rlv2_map.rs:509-573` `grid_rogue3`、`:1064-1113` `grid_rogue3_zone` 都先算真实 type 再覆盖成 256，**没有 shadow**；`stages` 也被清空（`:1109`）。
- 第 1 层无条件把 x>0 全 masked（`:555-569`），没有按 vision 揭示入口列之外的合法可见列。当前可工作的部分只因为 x0 恰好是可见入口。
- 第 >=2 层同样只保留 x0 可见（`:1095-1110`）；参考抓包 zone2 vision3 应可见 x0,x1，zone3 还应额外可见 boss 列 x4。
- 生成器入口 `generate_zone`（`:114-162`）只接收 `seed`，不接收 vision；调用点 `rlv2.rs:586`（第 1 层）与 `:3773-3774`（层推进）也没有传 vision。

### 4.2 vision 资源完全未实现

- `module_state` 只写入初值 `{"value":0,"isMax":false}`（`rlv2.rs:2571-2573`），没有同步内容包 `maxVision`。
- `choose_initial_relic` 只把 `immediate_reward` 交给 `apply_resource_gain`（`rlv2.rs:351-392`），而那函数只识别 `_hpmax/_hp/_population/_squad_capacity/_gold/_exp/_shield`（`:2314-2353`），`_vision` 被忽略；所以 rogue_3 开局 vision 实际恒为 0。
- 战斗/场景奖励的 `VISION` 类型在 `grant_reward_item` 里走 `consumable_add`（`rlv2.rs:3099-3102`），没有加到 `module.vision`。
- 难度扣减/进入 zone 的 -1 没有实现。
- `move_to` 的 key 边扣费查 `inventory.consumable[item_id]`（`rlv2.rs:1008-1033`）；rogue_3 的 keyItemId 是 `rogue_3_vision`，不在 consumable，按当前代码会判「钥匙不足」。`move_and_battle_start` 根本没有校验/扣 key 边。

### 4.3 moveTo

- `:956-962` 用公开 `type` 判断战斗/隐藏；对 vis=1 的 masked 非战斗目标能通过，但 `:1044-1058` 仍用**旧 node_type=256** 构建事件，于是会把 BATTLE_SHOP 当 SCENE；这正是 1725 类型落点的错误。
- `:1082-1091` 只写 target `fts` 与 target `visibility=0`，不改 type、不揭示同列/下一列。
- 邻接校验只检查 `next`（`:964-1006`），对旧存档/异常目标足够，但无法处理 shadow 类型。

### 4.4 moveAndBattleStart

- `:766-785` 只读公开 `type/stage`；`type=256` 且无 stage 直接 400「目标节点不是战斗节点」→ 第二场战斗被拒。
- 即使目标有 stage，`:789-792` 用 `pick_battle_stage` 但 `node_type=256` 时无法确定关卡池/类型；应优先使用 shadow stage。
- 没有 next/key 边校验与扣费；没有揭示。
- `server.rs:5482-5500` 解析 `RoguelikeStartBattleRequest` 后只把 `to` 传入 shard，`stage_id` 被丢弃（`generated.rs:5773-5792` 定义了字段，但 `ShardRequest::Rlv2MoveAndBattleStart` 没有 stage_id）。若要用请求 stageId 做兜底，需要同步改 shard 消息/分发。

### 4.5 奖励结算

- `choose_battle_reward`（`:3141-3231`）授予奖励后不刷新地图；`VISION` 奖励不会改 vision/揭示。
- `finish_battle_reward`（`:3238-3265`）只清 BATTLE_REWARD、置 WAIT_MOVE；没有对 cursor.next 的战斗节点预分配 stage，也没有揭示。
- `select_choice`（`:3596+`）注释自认「迷雾揭示/邻接补 stage/费用扣除…不做」（`:3595`）；所以 1719 moveTo 到场景后，x3 要等 selectChoice 点亮，本仓不会发生。
- WAL：`moveAndBattleStart` 记录 `to+battleId`（`shard lib.rs:12333-12338`），`moveTo` 记录 `to`（`:12450-12451`），`finishBattleReward` 无 payload/now（`:13153-13161`）；若新增 stage/vision 写入，必须保证重放确定性（shadow 预分配可避免；若用 now 的 RNG，需要把 now 落进 payload）。

## 5 建议修法（按可交付切片拆分）

> 目标不是一次做完整 vision 系统，而是先让 rogue_3 第二场战斗不再 400，再补 vision 语义。

### 5.1 第一步：保存 shadow 真实类型/关卡

- 扩展 `Grid`：新增 `real_types: Vec<Vec<i64>>`、`real_stages: Vec<Vec<Option<String>>>`（或一个 `truth` 结构）；`new` 时初始化。
- `grid_rogue3` / `grid_rogue3_zone`：
  - 生成真实 type 时写入 `real_types`；对每个战斗节点按现有 `pick_battle_stage` 或新的确定性函数预选 stage，写入 `real_stages`；
  - 再执行现有的「public type=UNKNOWN + visibility」覆盖。
- 新增 `generate_zone_with_truth(pkg, theme, zone, seed) -> (Value /* public zone */, Value /* truth: {"<index>":{"type":..,"stage":..}} */)`；`generate_zone` 保留为只返回 public 的包装（兼容现有两处调用），或把两处调用改成新函数。
- 调用点把 truth 写入 `dnExt`：
  ~~~rust
  crate::ext::ext_set(state, &["rlv2", "truth", &zone_key], truth)?;
  ~~~
  `dnExt` 不会出现在 `user_bytes`/delta（`crates/dtnext-rules/src/ext.rs:1-11`；`dtnext-state/src/lib.rs:51-53`），但会落 redb/WAL 重放，适合当作服务端旁路。
- 旧存档没有 truth：对已存在 public stage 的节点直接用；无 stage 的 masked 目标按「请求 stageId 前缀/关卡池」兜底（需把 stage_id 传入 shard），仍无法判断则 400；不要凭空猜类型。

### 5.2 第二步：地图生成时按 vision 做初始揭示

- 把 vision 从 `rlv2.rs` 传入生成器：`generate_zone_with_truth(..., vision)`。
- 初始揭示（仅 rogue_3）：
  - 入口列 `entry_x`（第 1 层 0；后续层 0）；
  - 可见列数 `max(1, vision-1)`，即 vision2→1 列、vision3→2 列；
  - 把这些列的 public type 改回真实 type、visibility=0；其余列保持 UNKNOWN + hidden kind（战斗 2/非战斗 1）；
  - BATTLE_BOSS 节点所在列强制可见（public type=4、stage 写出、visibility=0）。
- vision<=1 的边界：`max(1, ...)` 保证至少入口列；zone88 抓包符合。
- 入口列的 stage：第 1 层 x0 两个战斗节点已有 stage；若新增可见列里有战斗节点，是否写 stage？抓包 1061 x1 可见但**无 stage**，所以初始揭示只写 type/visibility，不写 stage；stage 由后续 finishBattleReward 分配。

### 5.3 第三步：moveTo 用 shadow 类型并揭示目标列

- 目标判定改为：
  1. 从 public 节点取 `visibility`；从 `dnExt rlv2.truth.<zone>.<index>` 取 `real_type/real_stage`；
  2. 若 `real_type & 0b111 != 0`（战斗）或 `visibility==2`，保持 400 让客户端走 moveAndBattleStart；
  3. 否则把 public `type` 设为 `real_type`（例如 4096），再用它构建 BATTLE_SHOP/SCENE 事件（`:1044-1058` 必须在解析 shadow 之后）；
- 落点写 target `fts=now`、`visibility=0`；同列其他节点 type 改真实、visibility=0、不写 fts；不点亮下一列（与 1719 一致）。
- key 边扣费：
  - `UnlockRouteItemId` 若是 `*_vision`：从 `module.vision.value` 扣 `UnlockRouteItemCount`（不足 400「钥匙不足」），并 clamp >=0、重算 isMax；
  - 其它主题仍走 `inventory.consumable`；
  - 扣完 vision 后按新 vision 重算未访问列可见性（会 re-hide 1703 的 x3），已访问列保持。
- 新增共享 helper（建议放 `rlv2.rs`）：
  ~~~rust
  fn reveal_columns(state: &mut PlayerState, current: &mut Value, zone_key: &str,
                    cursor_x: i64, vision: i64, mode: RevealMode)
  fn reveal_after_move(...) // target only
  fn refresh_fog(...)       // visited ∪ [cursor, cursor+vision-1], re-hide outside
  fn reveal_battle_target(...) // target + next col
  ~~~
  helper 用 public map + shadow；重算时先遍历整层、把非 visited/非可见列恢复 `type=256 + hidden_kind`，再逐列点亮，避免只做单向 0 写入。

### 5.4 第四步：moveAndBattleStart 接受 masked 战斗目标

- 目标解析：
  - public `type`、`stage`；shadow `real_type/real_stage`；
  - 战斗判定改为 `(node_type & 0b111 != 0) || real_type & 0b111 != 0 || visibility==2`；
  - 非战斗且无 shadow stage → 仍 400「目标节点不是战斗节点」；
  - stage 选择优先级：public stage > shadow stage > 请求 stageId（可选校验）> 按 shadow real_type 从关卡池选（最后兜底）。
- 写回：target `type=real_type`、`stage`、`fts=now`、`visibility=0`；同列其他节点 type/visibility=0；再点亮下一列（`to.x+1`）的 type/visibility（不写 fts/stage，除已分配者）。
- 邻接/扣费：建议补上与 moveTo 相同的 `next` 校验与 key 边 vision 扣费；1703 证明官方会扣。若暂不做，至少不要因目标无 stage 拒绝。
- 在 `pending` 生成 BATTLE 事件前完成上述写回，确保响应 delta 里 map 是已揭示的。
- `server.rs:5482-5500` 若采用请求 stageId 兜底，需要把 `stage_id` 加入 `ShardRequest::Rlv2MoveAndBattleStart` 及 shard 分发/规则签名；否则保持「服务端权威，请求 stageId 仅日志」也可先落地。

### 5.5 第五步：战斗奖励/场景结算后刷新

- `finish_battle_reward`：
  1. 清 BATTLE_REWARD、state=WAIT_MOVE（现有）；
  2. 读 cursor/vision/shadow；
  3. 对 cursor 的 next 邻接中的战斗节点：若 public 无 stage，则把 shadow stage 拷入（1687/1701 行为）；非战斗不写；
  4. 调 `refresh_fog`（visited ∪ [cursor, cursor+vision-1]）——这一步覆盖 1701 的 x3 可见；若 vision 已因 key 边降到 2，1703 会重算为只到 x2；
  5. 写回 `current.player/map`（只写有变化的分区）。
- `choose_battle_reward`：
  - 授予 `VISION` 类型奖励时，把 `module.vision.value` +count、clamp maxVision、isMax；随后 `refresh_fog`（1681 行为）；
  - 其它奖励不强制刷新（但保留 finish 时的刷新即可）。
- `select_choice`：
  - 结算后调 `refresh_fog`（1723 的 x3 点亮）；如果选到 vision 奖励也先加 vision 再刷新。
- `confirm_predict`：不需要额外揭示；进层时已由 finishEvent/zone 推进生成。
- 注意 `choose_battle_reward` 的 `grant_reward_item` 目前把 `VISION` 落 consumable（`:3099-3102`），必须改到 module.vision，否则地图刷新读到旧值。

### 5.6 第六步：vision 初值与难度

- `module_state`（`:2536+`）写 vision 时读 `modules.<theme>.vision.moduleConsts.maxVision`，填 `isMax:false`；缺表仍不写。
- `choose_initial_relic` 的 `immediate_reward` 分支（`:387-392`）：
  - 若 `id` 以 `_vision` 结尾，改走 `module.vision.value += amount`，clamp maxVision；
  - 其它仍走 `apply_resource_gain`。
- `create_game` / `finish_event` 进 zone 时：rogue_3 且 modeGrade>=12 且 zone in {1,3,5}，vision -=1（clamp 0），同步 isMax；参考 `sami.ts:895-913`、`node-attach.ts:255-259`。
- `move_to` key 边扣 vision 同 `5.3；`move_and_battle_start` 同理。

### 5.7 第七步（可选）：请求 stageId 兜底

- 如果担心旧存档/shadow 缺失，可把 `stage_id` 从 `server.rs` 传进 shard，规则层仅当 public/shadow 都没有 stage、且请求 stage 前缀匹配 `real_type` 对应池（ro3_n_/ro3_e_/ro3_b_）时才采用；否则 400。不要无条件信任请求。
- 该改动会触及 `dtnext-shard/src/lib.rs` 的 `ShardRequest` 定义（当前任务明确不建议改 shard 以外文件时需 Lead 另行批准）。

## 6 验证清单（建议给实现切片）

以下用 `tmp/slice-rogue3-fog/probe.mjs`（或 Lead 指定目录）验证；每个 case 独立端口/目录，SIGKILL 停服，断言 exitCode===null 且 signalCode==='SIGKILL'：

1. **进层初始**：真实档种子开 rogue_3（modeGrade7），finishEvent 后：
   - `module.vision.value=3`；z1 x0、x1 可见（真实 type、vis0），x2/x3 仍 type=256；x0 两节点有 stage，x1 战斗节点无 stage。
   - modeGrade15：vision=2，仅 x0 可见。
2. **首战 → finishBattleReward**：开 x0 战斗、battleFinish、choose/finish 奖励后：
   - cursor.next 中战斗节点（如 x1,1）有 stage；
   - 该列可见；x3 仍 masked（vision2/3 按公式）；
   - 下一次 moveAndBattleStart 到 x1,1 **不再 400**，target type=1、stage 非空、fts=now、vis0。
3. **masked 目标旧存档**：手工把目标节点的 type 改 256、删 stage，调用 moveAndBattleStart：
   - shadow 存在时应成功并补 type/stage；shadow 缺失时应 400（明确错误），不能 500。
4. **moveTo 非战斗 masked**：构造 x3,1（BATTLE_SHOP）masked，moveTo 到该点：
   - 响应 target type=4096、vis0、fts=now；sibling x3,0 无 fts；pending 是 BATTLE_SHOP 而非 SCENE。
5. **key 边扣 vision/re-hide**：vision3 时从 x1,1 走 key 到 x1,2：
   - vision 变 2；x3 列回退 type=256/vis1；已访问列仍 vis0；不出现 panic。
6. **vision 上限/增长**：chooseBattleReward 选 rogue_3_vision，vision+1；value 6 后再选仍 6、isMax=true；地图刷新到全图（canForesee 时）。
7. **幂等/重放**：重复 moveTo 同点 400；SIGKILL 后重启，map/vision/stage 与重启前逐字节一致（或至少语义一致），stderr 无 panic/warn（WAL 重放 skip 可接受）。
8. **其它主题不回归**：rogue_1/2/4/5/6 的 map 不出现 shadow 字段、不新增 visibility；probe 原有用例全绿。

## 7 未验证 / 风险

| 项 | 证据状态 | 影响/建议 |
|---|---|---|
| vision4/5 的精确可见列 | 无抓包；`sightNum` vs `dividedDis` 无法区分 | 先按 `sightNum`（vision 值）；若后续拿到高 vision 抓包再校正 |
| canForesee=true（vision6） | 只有内容包字段，无抓包 | 按「全图 type 真实、vis0」实现；不要清 stage/fts |
| 1701 全图 x3 短暂可见的准确触发条件 | 抓包异常样本；与 finishBattleReward/vision3 一致，但无第二个同条件样本 | 按 `3.1 finishBattleReward 刷新实现；若复现不了只影响显示，不影响开战 |
| visibility re-hide 是否必须 | 1701→1703 强证据，但仅一组 | 建议按 `3.1 重算；若实现成本高，可先只做单向揭示，但 1703 的 x3 会提前可见（客户端能否容忍未验证） |
| 请求 stageId 是否被官服校验 | 请求/响应恒等，但 target 在请求前已有 stage | 服务端以 shadow 为准；请求只做可选校验 |
| 旧存档无 shadow | 兼容问题 | 有 public stage 用 public；无则 400 或请求 stageId 兜底，禁止猜 |
| 进层 boss 列为何可见 | zone3/5 抓包一致；zone1 商店列不可见 | 按 BATTLE_BOSS 节点可见实现 |
| zone88 等特殊区 | vision1 且入口 x0；后续揭示样本少（2337/2343/2349/2353） | 本切片可只处理普通 zone；特区保持现有行为并标 WEAK |
| key 边 vision 扣减的 400 文案/result 码 | 参考实现 400；无官服错误抓包 | 按本仓风格 400 + 中文 msg |
| WAL 重放 stage 分配 | 当前 finishBattleReward 重放无 now | shadow 预分配最稳；否则要改 WAL payload |
| 客户端对「多揭示列」的容忍 | 无官方逐字节对比 | Δ 只多不少；建议 probe 以「target 可开战」为主断言 |

## 附录 A：关键抓包文件

- 进层：`rlv2_finishEvent_res_1061`（grade7 vision3）、`rlv2_finishEvent_res_1671`（grade15 vision2）、`rlv2_createGame_req_1044/1650`、`rlv2_chooseInitialRelic_res_1045/1651`。
- 首战/奖励：`rlv2_moveAndBattleStart_res_1675`、`rlv2_battleFinish_res_1677`、`rlv2_chooseBattleReward_res_1681`、`rlv2_finishBattleReward_res_1687`。
- 次战/回退：`rlv2_moveAndBattleStart_res_1689`、`rlv2_finishBattleReward_res_1701`、`rlv2_moveAndBattleStart_res_1703`。
- moveTo/场景：`rlv2_moveTo_res_1719`、`rlv2_selectChoice_res_1723`、`rlv2_moveTo_res_1725`、`rlv2_moveTo_req_1726`。
- 另一组：`rlv2_moveAndBattleStart_res_1079`、`rlv2_moveAndBattleStart_res_1095`、`rlv2_moveTo_res_1109`。
- 请求 stageId 对照：`rlv2_moveAndBattleStart_req_1676/1690/1704/1080/1096`。

## 附录 B：内容包/客户端证据位置

- `roguelike_topic_table.json`：`modules.rogue_3.vision.visionDatas`、`modules.rogue_3.vision.moduleConsts.maxVision=6`；`details.rogue_3.gameConst.keyItemId=unlockRouteItemId="rogue_3_vision"`、`unlockRouteItemCount=1`；`details.rogue_3.items.rogue_3_vision.type="VISION"`。
- 分队 immediate_reward：`details.rogue_3.relics.rogue_3_band_1/2/3/4/9/10/11/12` 的 buff 中 `immediate_reward {id:"rogue_3_vision", count:3}`；`rogue_3_band_13` 为 zone_2..6 `zone_into_reward:2`。
- 客户端：`Assembly-CSharp/Torappu/PlayerRoguelikeNode.cs:8-60`、`Torappu/PlayerNodeForesightType.cs:6-15`、`Torappu.UI.Roguelike.RL03/RL03DungeonNodePlugin.cs:197-203`、`RL03FocusForesightPlugin.cs:362-401`、`Torappu.UI.Roguelike/RoguelikeSquadState.cs:74-86,393`。
- 参考实现：`app/game/modules/roguelike/modules/sami.ts:618-666,895-913`、`modules/chaos.ts:344-353`、`modules/node-attach.ts:255-259`、`battle-nav.ts:491-513,691-693`、`inventory.ts:703`、`modules/grid_zone.ts:1258-1344`（另一主题的揭示算法，仅语义参考）。
