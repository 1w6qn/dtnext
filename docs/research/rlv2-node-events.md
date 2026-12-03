# rlv2 地图交互族端点调研（task-156）

> 只读调研。语料：真实客户端抓包 `D:/develop/DoctorateTs/reference/tmp`（S1 会话，2.7.71 客户端）+ 客户端反编译源码/`dump.cs` + 内容包导出 `D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`。
> 本仓：`docs/research/rlv2-endpoint-map.md`（task-138 产物）与 `contracts/endpoints.json`（327 条）。
> 结论口径：**A=抓包前后状态可逐字段复算；B=客户端类/字段+数据模型明确，但无完整样本链；C=仅类名/ServiceCode/内容包推断；D=纯假设。** 抓包文件号规则：新命名 `rlv2_<route>_response{N}.json` 与 `request{N+1}.json` 配对（响应号=请求号−1），旧命名 `_res_N` / `_req_{N+1}`；响应号递增即时间序。

## 0. 摘要

- 覆盖 14 条路由：sacrificeChoice、expeditionChoice、confirmExpeditonReturn、nodeMission/{confirm,giveUp,closeTip}、readEndingChange、rerollNode、upgradeNode、confirmZoneReward、specialZone/leave、useTotem、getTicketAssistList、recruitAssistChar。
- **本仓 14 条全部未实现**：`contracts/endpoints.json` 327 条中一条都没有（`service` 精确匹配 0/14），`crates/dtnext-shard/src/lib.rs` 无对应 handler；与 `rlv2-endpoint-map.md` 的 16/49 统计一致（本族 12 条在未实现清单里，assist 2 条列在 P0-1 招募族）。
- 有完整响应样本的只有 4 类：**nodeMission（closeTip+confirm 1 组）**、**readEndingChange（4 组）**、**expedition（2 组完整链路）**、**useTotem（7 组）**、**assist（14+6 组）**。sacrificeChoice / nodeMission.giveUp / rerollNode / upgradeNode / confirmZoneReward / specialZone/leave 样本数为 0，形状只能由客户端类 + 内容包推导（B/C 级）。
- 最重要的两条语义已被抓包坐实（A 级）：
  1. **readEndingChange = 确认已读结局变更**：请求空体，响应仅把 `player.chgEnding` 由 true 清成 false，不改 `toEnding`/`state`/`pending`。4/4 样本的前一响应（selectChoice 3、finishBattleReward 1）都刚刚把 `toEnding` 换成新结局并置 `chgEnding=true`。
  2. **nodeMission 三段式**：`closeTip` 只把 `nodeMission.tip=false→true`；`confirm` 把 `nodeMission.state=COMPLETED(1)→ALL_FINISHED(2)` 并 push 任务奖励 SCENE（`scene_ro2_taskreward3_enter`，再经通用 selectChoice 链消费）；不消费 pending、不改 state（仍 WAIT_MOVE）。`giveUp` 0 样本，按 UI 语义推断为放弃任务。
- 队列阻断优先级：**assist 族（P1，开局招募链）> nodeMission（P2，任务奖励）> expedition（P2，探员派遣链）> useTotem/confirmZoneReward/specialZone（P3，主题节点出现即阻断）> readEndingChange（P3，幂等清理）> sacrificeChoice/rerollNode/upgradeNode（P4，节点/主题专属）。**
- 调研限制：IL2CPP 反编译树的网络方法体多为 `Cpp2IlInjected` 异常占位，**无法从客户端恢复"按钮点击→调用哪个端点"**；UI 触发时机均由 UI 类名/字段读取/状态机条件推断，已在各节标注。

## 1. 路由总表

| # | 路由（wire） | ServiceCode 定义处 | 请求类 | 响应类 | 样本 req/res | pending 类型 | 内容包数据来源 | 证据 | 优先级 |
|---|---|---|---|---|---|---|---|---|---|
| 1 | `/rlv2/sacrificeChoice` | ServiceCode.cs:926 ROGUELIKE_SACRIFICE_CHOICE | `RoguelikeSacrificeRequest{choice,leave}` | PlayerDeltaResponse | 0/0 | SACRIFICE(17) | details.choices(type=SACRIFICE/SACRIFICE_TOTEM)、choiceScenes | C | P4 |
| 2 | `/rlv2/expeditionChoice` | ServiceCode.cs:923 ROGUELIKE_EXPEDITION_CHOICE | `RoguelikeExpeditionRequest{choice,leave}` | PlayerDeltaResponse | 2/2 | EXPEDITION(18) | details.choices(EXPEDITION)、choiceScenes、gameConst.expedition* | A− | P2 |
| 3 | `/rlv2/game/confirmExpeditonReturn` | ServiceCode.cs:935（注意拼写 Exped**ito**n） | 无类（空体 `{}`） | PlayerDeltaResponse | 2/2 | —（无 pending） | troop.expeditionReturn / gameConst.expeditionReturn* | A− | P2 |
| 4 | `/rlv2/nodeMission/confirm` | ServiceCode.cs:878 | `RoguelikeConfirmNodeMissionRequest`（空） | PlayerDeltaResponse | 1/1 | SCENE(13)（新 push） | details.taskData、choiceScenes | A | P2 |
| 5 | `/rlv2/nodeMission/giveUp` | ServiceCode.cs:881 | `RoguelikeGiveUpNodeMissionRequest`（空） | PlayerDeltaResponse | 0/0 | — | details.taskData | C | P4 |
| 6 | `/rlv2/nodeMission/closeTip` | ServiceCode.cs:884 ROGUELIKE_READ_MISSION_TIP | `RoguelikeReadMissionTipRequest`（空） | PlayerDeltaResponse | 1/1 | —（无 pending） | 无 | A | P3 |
| 7 | `/rlv2/readEndingChange` | ServiceCode.cs:896 ROGUELIKE_ENDING_CHANGE_READ | `RoguelikeReadEndingChangeRequest`（空） | PlayerDeltaResponse | 4/4 | —（无 pending） | details.endings（仅用于 toEnding 文案/图标） | A | P3 |
| 8 | `/rlv2/rerollNode` | ServiceCode.cs:899 ROGUELIKE_ROLL_NODE | `RoguelikeRollNodeRequest{nodeIndex}` | PlayerDeltaResponse | 0/0 | —（改 map 节点） | details.rollNodeData（仅 rogue_4/5/6） | C | P4 |
| 9 | `/rlv2/upgradeNode` | ServiceCode.cs:902 ROGUELIKE_UPGRADE_NODE | `RoguelikeUpgradeNodeRequest{nodeType}` | PlayerDeltaResponse | 0/0 | —（改 module.nodeUpgrade/map） | modules.<theme>.nodeUpgrade（仅 rogue_4） | C | P4 |
| 10 | `/rlv2/confirmZoneReward` | ServiceCode.cs:947 ROGUELIKE_ZONE_REWARD | `RoguelikeZoneRewardRequest{itemType}` | PlayerDeltaResponse | 0/0 | — | player.status.zoneReward/traderReturn；gameConst.traderReturn* | C | P3 |
| 11 | `/rlv2/specialZone/leave` | ServiceCode.cs:959 ROGUELIKE_SPECIAL_ZONE_LEAVE | `RoguelikeSpecialZoneLeaveRequest`（空） | PlayerDeltaResponse | 0/0 | —（离开 custom zone） | modules.rogue_5.sky、gameConst.haveCustomZone | C | P3 |
| 12 | `/rlv2/useTotem` | RL03Service.cs:9 RL03_USE_TOTEM | `RL03UseTotemRequest{totemIndex[],nodeIndex[]?}` | `RL03UseTotemResponse`：PlayerDeltaResponse + 顶层 `nodeIndex:List<string>` | 7/7 | —（消耗 totemPiece） | modules.rogue_3.totemBuff / vision / chaos | A− | P4 |
| 13 | `/rlv2/getTicketAssistList` | ServiceCode.cs:869 ROGUELIKE_GET_TICKET_ASSIST_LIST | `RoguelikeGetTicketAssistListRequest{ticketIndex,profession}` | PlayerDeltaResponse | 14/14 | GAME_INIT_RECRUIT(7)/RECRUIT(10)；不改 pending | details.recruitTickets；助战名单来自社交数据 | A | P1 |
| 14 | `/rlv2/recruitAssistChar` | ServiceCode.cs:872 ROGUELIKE_RECRUIT_ASSIST_CHAR | `RoguelikeRecruitAssistCharRequest{ticketIndex,profession,assistUid,assistCharId}` | PlayerDeltaResponse | 6/6 | 同上 | 同上 | A | P1 |

## 2. nodeMission（重点，A 级）

### 2.1 状态载体：`player.nodeMission`（不在 pending 里）

客户端模型 `Torappu/PlayerRoguelikeV2.cs:171-205`（`PlayerStatus.nodeMission`，:267）：

```csharp
public class NodeMission {
  public string id;                 // 内容包 details.<theme>.taskData 的 taskId
  public NodeMissionState state;    // NOT_COMPLETED=0, COMPLETED=1, ALL_FINISHED=2
  public bool tip;                  // 是否已读过完成提示
  public int[] progress;            // [当前进度, 目标]（抓包实测 [4,4]）
}
```

同一 `PlayerStatus` 还有 `toEnding`(:255)、`chgEnding`(:259)、`innerMission:List<InnerMission{tmpl,id,progress[]}>`(:263/149-168)、`zoneReward`/`traderReturn`(:271/275）。

### 2.2 抓包链路（同一局 rogue_2、zone4 cursor(3,0)）

| 响应文件 | 触发请求 | state | pending | nodeMission |
|---|---|---|---|---|
| `rlv2_finishBattleReward_response550.json` | —（层末奖励结束） | WAIT_MOVE | [] | `{"id":"rogue_2_task_001","state":1,"progress":[4,4],"buff":6,"tip":false}` |
| `rlv2_nodeMission_closeTip_response552.json` | `request553`，body `{}` | WAIT_MOVE | [] | 仅 `tip=true`，`state` 仍 1 |
| `rlv2_nodeMission_confirm_response554.json` | `request555`，body `{}` | **PENDING** | 新增 `e_70 SCENE` | `state=2`，`tip=true` |
| `rlv2_selectChoice_response556.json` | — | PENDING | 链式 `e_71 SCENE` | 不变 |

confirm 的 SCENE content（原样，注意 `choices` 是 map、`choiceAdditional` 键集与之对应）：

```json
{"index":"e_70","type":"SCENE","content":{"scene":{"id":"scene_ro2_taskreward3_enter",
  "choices":{"choice_ro2_taskreward3_1":1,"choice_ro2_taskreward3_4":1,"choice_ro2_taskreward3_5":1},
  "choiceAdditional":{ /* 三个键，各 {"rewards":[]} */ },"independent":true}}}
```

随后 selectChoice 返回 `scene_ro2_taskreward3_1`（`choices={choice_ro2_taskreward3_12, choice_leave}`），即任务奖励入口场景链，后续走通用 SCENE/selectChoice 逻辑，不需要 nodeMission 自己发奖。

### 2.3 语义与实现口径

- **closeTip**：请求空体；把 `nodeMission.tip` 置 true（若 nodeMission 为空/已 true 则无变化），返回空 delta。幂等、无 pending 消费。UI 侧 `RoguelikeFinishMissionDialogPlugin.cs:130,302-308` 弹窗条件=`nodeMission!=null && state==WAIT_MOVE && id 非空 && tip==false && state==COMPLETED`，即"任务已完成但还没提示过"时弹窗；`tip=true` 后不再弹。
- **confirm**：请求空体；要求 `nodeMission.state==COMPLETED(1)`（推断；样本即此态）→ 置 `state=ALL_FINISHED(2)`，按内容包 `taskData[id].rewardSceneId` push 一个 `SCENE` pending（`index="e_<seq>"`，`independent:true`），state 置 PENDING。**不写 troop/inventory，不在本端点发奖**。
- **giveUp**：0 样本。UI 侧 `RoguelikeMenuTaskWindow.cs:282-296` 的"确认"按钮回调 `bindController.RequestGiveUpNodeMission(cachedTaskId)`（`RoguelikeDungeonController.cs:2261`，方法体 IL 丢失）。推断：置 `nodeMission` 为 null 或 `state=ALL_FINISHED` 并断开当前任务（不 push SCENE）。证据 C，实现前需要真机一份放弃样本。
- `progress` 的写入方未定位：抓包只看到已满 `[4,4]`；`innerMission` 与 `nodeMission` 的推进关系无样本（推测战斗结算时按 `innerMission[i].progress` 回写，未验证）。

### 2.4 内容包来源

- `details.<theme>.taskData`：**仅 rogue_2 有**（19 条，`rogue_2_task_001..019`）。行字段：`taskId`/`taskName`/`taskDesc`/`rewardSceneId`/`taskRarity`。样例 `rogue_2_task_001` taskName=「穿越峡谷」、taskDesc=「通过接下来四场战斗，并且可同时部署人数<@ro2.lose>-2</>」、rewardSceneId=`scene_ro2_taskreward3_enter`、taskRarity=`SUPER_RARE`。
- `details.<theme>.choiceScenes`：奖励场景链（`scene_ro2_taskreward3_enter` 的 choices 指到 `scene_ro2_taskreward3_1` 等）。
- `details.headImage` 之外无 task 相关第二来源；主题级 `modules.rogue_2` 无任务模块（module 只有 `sanCheck`/`dice`）。

## 3. readEndingChange（重点，A 级）

### 3.1 请求/响应形状

- 请求类 `RoguelikeReadEndingChangeRequest` 无字段；响应 `RoguelikeReadEndingChangeResponse : PlayerDeltaResponse` 无额外字段。4/4 请求 body 均为 `{}`（`rlv2_readEndingChange_request261`、`_req_1952`、`_req_2120`、`_req_2334`）。
- ServiceCode：`ROGUELIKE_ENDING_CHANGE_READ="/rlv2/readEndingChange"`（ServiceCode.cs:896）。另有推送类 `RoguelikeCheckOnlyEndingChangeNotifyPushMsg`（dump.cs:17827，字段未提取）。
- 响应只带 `curSections`（`[player]` 或 `[player,record]`）与 `playerDataDelta`，`state` 始终 `WAIT_MOVE`，`pending` 始终 `[]`。

### 3.2 逐样本状态对比（决定性证据）

把每个 readEndingChange 响应与其**前一个响应**（按响应号）对比 `player.toEnding` / `player.chgEnding`：

| readEndingChange 响应 | 前一响应 | 前态 toEnding | 前态 chgEnding | 本响应 toEnding | 本响应 chgEnding | 其它变化 |
|---|---|---|---|---|---|---|
| `response260` | `rlv2_selectChoice_response258` | ro2_ending_2 | **true** | ro2_ending_2 | **false** | 无 |
| `_res_1951` | `rlv2_selectChoice_res_1949` | ro3_ending_3 | **true** | ro3_ending_3 | **false** | 无 |
| `_res_2119` | `rlv2_selectChoice_res_2117` | ro_ending_2 | **true** | ro_ending_2 | **false** | 无 |
| `_res_2333` | `rlv2_finishBattleReward_res_2331` | ro3_ending_4 | **true** | ro3_ending_4 | **false** | 无 |

结论：**该端点 = 「玩家已看到结局变更提示」的回执，服务端清 `chgEnding` 标志。** 不换结局、不结算、不发奖、不消费 pending。触发时机=上一个操作（selectChoice 3 例、层末 finishBattleReward 1 例）把 `toEnding` 换成新结局并置 `chgEnding=true`，客户端弹「结局变更」提示，关闭时调用本端点。

### 3.3 实现口径

- 读 `player.nodeMission` 无关；只清 `player.chgEnding=false`（若已 false 则无变化），返回仅含 player 的 delta（或空 delta）。
- 幂等、可不写 WAL（重放后重复清理无副作用）；若要写 WAL，新 op 需在 230 之后（当前已用 214-229，见 `persist.rs:1222-1252`；下一可用 230）。
- 内容包 `details.<theme>.endings`（每主题 4-5 条：`id/familyId/name/desc/bgId/icons[{level,iconId}]/priority/changeEndingDesc/bossIconId`）只用于客户端展示，服务端本端点不需要读。
- 优先级 P3：不实现时客户端可能卡在「结局变更」弹窗（它不会自行清 chgEnding），但仅在本局已产生结局变更后出现。

## 4. expedition（A−，rogue_3，两组完整链路）

### 4.1 流程（两阶段）

阶段一（派遣）：

1. `selectChoice` 响应产生 `EXPEDITION` pending + 入口 SCENE：`selectChoice_res_1799` state=PENDING、cursor zone2(2,1)、pending=`[EXPEDITION e_33, SCENE e_32]`；`EXPEDITION.content={"expedition":{"_originEventIndex":"e_32","_choiceId":"choice_ro3_scout_1"}}`；SCENE e_32=`scene_ro3_scout_enter`，choices=`{choice_ro3_scout_1/2/3}`。
2. 客户端调 `expeditionChoice`，body `{"choice":"7","leave":0}`（第二组 `{"choice":"6","leave":0}`）→ 响应 `curSections=[inventory,troop,player,record]`，state 仍 PENDING，pending 变为 `[SCENE e_32 scene_ro3_scout_3 choices{choice_leave}]`；`troop.expedition=["7"]`（第二组 `["6"]`）。
   - **`choice` = 干员 instId**（字符串），被写入 `troop.expedition`；`leave` 是 bool，两组均 0，**leave=true 的行为无样本（推断=取消派遣/不派干员）**。
   - EXPEDITION pending 被移除，替换成"等待归来"的 SCENE，玩家选 `choice_leave` 后回 WAIT_MOVE，继续移动/事件/战斗。

阶段二（归来）：

3. 若干事件后，某个响应（`selectChoice_res_2385`）出现 `troop.expeditionReturn={"char":[{"instId":"6","isUpgrade":false,"isCure":false}],"rewards":[{"id":"rogue_3_vision","count":1,"instId":"6"},{"id":"rogue_3_gold","count":4,"instId":"6"}]}`、`troop.hasExpeditionReturn=true`（`troop.expedition` 仍 `["6"]`）。
4. 客户端调 `confirmExpeditonReturn`（body `{}`）→ `res_1813`：state=WAIT_MOVE、cursor zone3 position null、pending=[]；相对前态精确 diff：
   - `player.property.gold +2`；`module.vision.value 2→3`；
   - `troop.chars.7`：`evolvePhase 1→2`、`upgradePhase 0→1`、`upgradeLimited true→false`、`skills[2].unlock 0→1`、`specializeLevel 3`；
   - `troop.expedition ["7"]→[]`、`troop.expeditionReturn→null`、`hasExpeditionReturn true→false`；
   - `map.zones.3.nodes.{100,101,102,103}`：`type 256→(1/1024/32/1)`、`visibility 2/1→0`（揭示下一层节点）。

### 4.2 客户端类与数据模型

- `RoguelikeExpeditionRequest{choice:string, leave:bool}`、`RoguelikeExpeditionResponse : PlayerDeltaResponse`。
- `confirmExpeditonReturn` **没有请求/响应类**：dump.cs 只有 URL 常量（`:935`），请求形状来自抓包（空体），响应是普通 delta。**注意拼写是 `confirmExpeditonReturn`（Expediton，缺 i）**，与客户端常量逐字符一致。
- `PlayerRoguelikeV2.cs`：`Troop{chars, expedition:List<string>, expeditionDetails:Dictionary<string,ExpedType>, expeditionReturn, hasExpeditionReturn}`（:421-468）；`ExpeditionReturn{charList[JsonProperty("char")], rewards:Reward[]}`；`Char{instId,isUpgrade,isCure,isCandle}`（:354-380）；`ExpedType{EXPED,TRAVEL,CANDLE,ENDING_RELIC}`；`module.vision:Vision{value,isMax}`。

### 4.3 内容包来源

- `details.<theme>.gameConst` 的 expedition 系列键：`expeditionLeaveToastFormat`、`expeditionReturnDesc*`、`expeditionSelectDescFormat`、`expeditionReturnRewardBlackList`、`expedEndingRelic`、`expedEndingRelicDesc`、`charSelectExpeditionConflictToast` 等（rogue_2/3 都有该族键）。
- `details.<theme>.choices`：type=`EXPEDITION`（例 rogue_2 `choice_ro2_expedition_1/2`；rogue_3 的 scout 场景）；`details.<theme>.choiceScenes`：`scene_ro3_scout_enter`/`_3` 等。
- 归来奖励（`troop.expeditionReturn.rewards`）由服务端生成，内容包里只有黑名单/描述文案；生成规则未取证（可能与 `expeditionDetails` 的 ExpedType、关卡推进深度相关）。

### 4.4 实现口径

- `expeditionChoice`：校验 pending 含 EXPEDITION、`choice` 是 troop 内可用干员 instId，写 `troop.expedition`，把 EXPEDITION pending 替换为结果 SCENE（内容包 choiceScenes），state 保持 PENDING；WAL 记录 choice/leave。
- `confirmExpeditonReturn`：要求 `hasExpeditionReturn==true`；按归来结果结算（经验/进阶/技能/视野/金币/揭示地图节点），清 `expeditionReturn`/`expedition`/`hasExpeditionReturn`，写 WAL。**结算细节（经验值、进阶概率、奖励生成）只能照抓包样本反推，是 P2 里最重的一块**。

## 5. sacrificeChoice（0 样本，C 级）

- 客户端类：`RoguelikeSacrificeRequest{choice:string, leave:bool}`、`RoguelikeSacrificeResponse : PlayerDeltaResponse`；ServiceCode.cs:926 `ROGUELIKE_SACRIFICE_CHOICE="/rlv2/sacrificeChoice"`。
- pending 模型（`Torappu/PlayerRoguelikePendingEvent.cs`）：type=`SACRIFICE(17)`，content=`SacrificeContent{type:RoguelikeSacrificeType(RELIC/TOTEM/COPPER/SCRAP), priceId, cost, _choiceId}`（字段名来自类型定义；**注意 EXPEDITION(18) 的 `ExpeditionContent` 同构有 type/priceId/cost/_choiceId，但抓包样本只出现 `_originEventIndex`/`_choiceId`**，两端字段集可能有差异）。
- 内容包：`details.choices` 中 `type=SACRIFICE` 或 `SACRIFICE_TOTEM`（rogue_2/3/4/5/6 都有；例 rogue_3 `choice_ro3_sacrifice2_1`「奉上密文板」=SACRIFICE_TOTEM、`choice_ro3_sacrifice1_1`=SACRIFICE）；`displayData.effectHintType` 同值；`details.choiceScenes` 有 `scene_ro{2..6}_sacrifice*`。
- 推断语义：选择 SACRIFICE 类 choice → 服务端插 SACRIFICE pending → 客户端弹「献出」窗口 → 本端点 `{choice=被献出的物品/干员 instId/编号, leave=放弃}` → 服务端按 content.type 从对应池扣（RELIC/TOTEM/COPPER/SCRAP），给奖励 delta 并移除 pending。
- 样本 0：形状 B、行为 C。优先级 P4（抓包 787 响应里 SACRIFICE pending 计数为 0，实际对局中该节点未出现；一旦出现会卡住）。

## 6. rerollNode / upgradeNode（0 样本，C 级，RL04+）

### 6.1 rerollNode

- `RoguelikeRollNodeRequest{nodeIndex:string}`、响应 PlayerDeltaResponse（dump.cs:132568/132580）；ServiceCode.cs:899 `ROGUELIKE_ROLL_NODE="/rlv2/rerollNode"`。
- 数据：`PlayerRoguelikeNode.refresh:PlayerNodeRollInfo{count:int,cost:int}`（每节点重抽次数/花费，`PlayerNodeRollInfo.cs`）；节点字段全集见 §10.1。
- 内容包：`details.<theme>.rollNodeData`，**仅 rogue_4/5/6 非空**（rogue_4 有 20 个 zone，含 `zone_portal_*`）。结构 `{zoneId:{zoneId, groups:{nodeTypeName:{nodeType}}}}` = 每层允许重抽成哪些节点组。
- 语义推断：花 `refresh.cost`（资源按主题，可能 gold/构想）重抽指定节点 → 生成新节点 type/content/visibility，`refresh.count±1`。优先级 P4。

### 6.2 upgradeNode

- `RoguelikeUpgradeNodeRequest{nodeType:RoguelikeEventType}`、响应 PlayerDeltaResponse（dump.cs:132547/132559）；ServiceCode.cs:902。
- 数据：`module.nodeUpgrade:NodeUpgrade{nodeTypeInfoMap:Dictionary<string,NodeUpgradeInfo{tempUpgrade, upgradeList:List<string>}>}`（`PlayerRoguelikeV2.cs:1080-1109,1565`）。
- 内容包：`modules.<theme>.nodeUpgrade`，**仅 rogue_4**：`nodeUpgradeDataMap{REST:{nodeType, sortId, permItemList:[{upgradeId,nodeType,nodeLevel,costItemId,costItemCount,desc,nodeName}]}}`。
- 语义推断：对地图节点种类做永久升级（消耗 costItem），写 module.nodeUpgrade 的 tempUpgrade/upgradeList。优先级 P4。

## 7. confirmZoneReward / specialZone-leave（0 样本，C 级）

### 7.1 confirmZoneReward

- `RoguelikeZoneRewardRequest{itemType:string}` → PlayerDeltaResponse；ServiceCode.cs:947。
- 数据：`PlayerStatus.zoneReward` / `traderReturn` 均 `Dictionary<string,List<ZoneRewardItem{id,count,instId}>>`（`PlayerRoguelikeV2.cs:207-227,271,275`）。UI（`RoguelikeZoneRewardDialogPlugin.cs:134-139,328-355`）在 `state==WAIT_MOVE` 且字典非空时弹窗，按 `key` `ContainsKey/TryGetValue`。
- 三种 UI 配置的 `showItemType` 是 `RoguelikeGameItemType.RELIC` / `RECRUIT_TICKET` / `UPGRADE_TICKET`（`RoguelikeZoneRewardRelicDialogConfig.cs` 等），因此 `itemType` 极可能是该枚举字符串（"选哪种奖励"）；字典 key 的具体取值未取证（可能是 itemType 或 zone id）。
- 语义推断：玩家从「地区奖励」中挑选一种物品类型领取 → 清对该类 ZoneRewardItem、发 item 到 inventory/troop，返回 delta。优先级 P3（trader/zone reward 出现即阻断）。

### 7.2 specialZone/leave

- `RoguelikeSpecialZoneLeaveRequest`（无字段）→ PlayerDeltaResponse（dump.cs:132589/132598）；ServiceCode.cs:959。
- 客户端唯一出现点：`RoguelikeDungeonController` 的 `<RequestLeaveCustomZone>b__124_0` 回调 ⇒ 语义=离开自定义区域（custom zone）。
- 数据：`module.sky:Sky{zones:Dictionary<int,SkyZoneInfo{nodes,mapExPad>>}}`（`PlayerRoguelikeV2.cs:1577` 等，RL05 主题）；内容包 `modules.rogue_5.sky.nodeData`（ORIGIN/BATTLE/BATTLE_HARD/TRIAL_GATE/INCIDENT…，`TRIAL_GATE` 文案「可不消耗烛火离开节点」）、`gameConst.haveCustomZone`。
- 语义推断：从 sky custom zone 退回主地图（cursor 回到 zone 入口/上一层），清 sky 状态。优先级 P3（RL05 专属）。

## 8. useTotem（A−，7 组样本，rogue_3）

### 8.1 形状

- 请求 `RL03UseTotemRequest{totemIndex:List<string>, nodeIndex:List<string>|null}`；响应 `RL03UseTotemResponse : PlayerDeltaResponse` + **顶层 `nodeIndex:List<string>`**（dump.cs:1049920/1049933）。ServiceCode：`Torappu.UI.Roguelike.RL03/RL03Service.cs:9 USE_TOTEM="/rlv2/useTotem"`。
- `totemIndex` **恒为 2 项**（一块普通密文板 + 一块组合/协同板），`nodeIndex` 可为 null。

### 8.2 实测样本（7/7）

| 请求 | 响应顶层 nodeIndex | 状态变化 |
|---|---|---|
| `{"totemIndex":["t_2","t_7"],"nodeIndex":["2"]}` | `["2"]` | `totemPiece t_7.used=true` |
| `{"totemIndex":["t_1","t_3"],"nodeIndex":null}` | `["100","101"]` | t_1/t_3 used=true |
| `{"totemIndex":["t_2","t_4"],"nodeIndex":["402"]}` | `["402"]` | used=true |
| `{"totemIndex":["t_5","t_11"],"nodeIndex":null}` | `["300","302","203"]` | used=true |
| `{"totemIndex":["t_8","t_9"],"nodeIndex":["101"]}` | `["101"]` | used=true + pushMessage + `buff{tmpHP,capsule,squadBuff}` |
| `{"totemIndex":["t_6","t_13"],"nodeIndex":["102"]}` | `["102"]` | used=true |
| `{"totemIndex":["t_4","t_3"],"nodeIndex":null}`（另一局） | `["201","202","400","102","200","0","301"]` | used=true |

- 共同效果：两块 totemPiece 都 `used=true`；`map` 相关节点 `type`/`visibility` 变化（揭示、改类型，如 256→实际类型、visibility→0）；部分样本改 `player`/`buff`。响应回传**实际受影响的节点 id 列表**（请求 nodeIndex 只是期望/起点）。
- 语义：使用两块密文板（彼此有协同关系）作用于地图（揭示/改造节点，范围由板的 `distanceMin/Max`、`linkedNodeTypeData` 决定）。节点 `"0"` 出现在结果里，说明存在特殊/全局节点 id。

### 8.3 数据与内容包

- `module.totem:Totem{totemPiece:List<InventoryTotem{id, [JsonProperty("index")] instId, used:bool, affix:string, ts:long}>, predictTotemId:string}`（`PlayerRoguelikeV2.cs:832-878,1545`）；`module.vision:Vision{value,isMax}`；`module.chaos:Chaos{value,level,curMaxValue,chaosList,predict,deltaChaos{preLevel,afterLevel,dValue,dChaos},lastBattleGain}`。
- 内容包 `modules.rogue_3.totemBuff.totemBuffDatas{totemId:{color,pos,rhythm,normalDesc,synergyDesc,archiveDesc,combineGroupName,bgIconId,isManual,linkedNodeTypeData{effectiveNodeTypes,blurNodeTypes},distanceMin,distanceMax,vertPassable,expandLength,onlyForVert,portalLinkedNodeTypeData}}`；`modules.rogue_3.vision.visionDatas`；`modules.rogue_3.chaos.chaosDatas{id:{level,nextChaosId,prevChaosId,name,functionDesc,desc,sortId}}`。
- 优先级 P4（主题专属、可选；不实现时使用密文板会报错，但可绕过）。

## 9. assist 族（A 级，rogue_2 开局招募链）

### 9.1 getTicketAssistList（14 组样本）

- `RoguelikeGetTicketAssistListRequest{ticketIndex, profession}`（dump.cs:132255）→ PlayerDeltaResponse。
- 实测 `{"ticketIndex":"t_1","profession":"TANK"}` 等；响应 delta 把 `inventory.recruit[ticket]` 填充为：

```json
{"index":"t_1","id":"...","state":1,
 "list":[{"instId":"...","charId":"...","type":"NORMAL"|"THIRD_LOW", ...}],
 "result":null,"ts":...,"from":"initial","mustExtra":0,"needAssist":true,
 "assistList":{"TANK":[{"orig":{"uid","nickName","nickNumber","level","avatar","lastOnlineTime",
   "assistCharList":[{"charId","skinId","skills","mainSkillLvl","skillIndex","evolvePhase",
     "favorPoint","potentialRank","level","crisisRecord","currentEquip","equip"}]}}]}}
```

- `player.state` 不变（INIT），pending 仍 `[RECRUIT e_3, GAME_INIT_RECRUIT e_2]`。助战名单来自**社交数据（好友/随机玩家）**，非内容包；本仓 `dtnext_rules::social` 需提供该数据结构（见 endpoint-map P0-1）。

### 9.2 recruitAssistChar（6 组样本）

- `RoguelikeRecruitAssistCharRequest{ticketIndex, profession, assistUid, assistCharId}`（:132277）。
- 实测 `{"ticketIndex":"t_1","profession":"TANK","assistUid":"849817856","assistCharId":"char_4039_horn"}` → 响应 `ticket.state=2`、`result={instId, type:"ASSIST", charId, level, evolvePhase, …}`、`list=[]`、`assistList={}`；开局招募流程把它计入队伍（`response102` 的 pending 只剩 `GAME_INIT_RECRUIT`）。其余样本为 t_3/t_5 + Sniper + `wisdel`。
- 内容包：`details.<theme>.recruitTickets{ticketId:{id,profession,rarity,professionList,rarityList,extraEliteNum,extraFreeRarity,extraCharIds}}` 决定 profession/候选池；助战干员数据来自社交。
- 优先级 **P1**：这是开局招募链的第二半（先 getTicketAssistList 再 recruitAssistChar），不实现则玩家点「助战」按钮 404；与 endpoint-map P0-1 的招募族（getRecruitList/recruitChar/confirmRecruitTicket 等）同批。

## 10. 共用数据模型

### 10.1 地图节点（`PlayerRoguelikeNode.cs`）

- 字段：`pos{x,y}`、`next:List<RoguelikeNodeLine>`、`type:RoguelikeEventType`（位掩码）、`style`（wire 名，C# 名 `nodeDisplaySubType`）、`fts`、`realContent{scene, battleShop{boss,goods}, wish, battle, hasShopBoss}`、`attach:List<string>`、`shop`、`scenes:List<SceneContent>`、`stage`、`visibility:PlayerNodeForesightType{NORMAL,HIDE_INVISIBLE,HIDE_BATTLE,PRESAGE}`、`refresh{count,cost}`。
- `RoguelikeEventType` 位：BATTLE_NORMAL=1、BATTLE_ELITE=2、BATTLE_BOSS=4、SHOP=8、REST=16、INCIDENT=32、TREASURE=64、ENTERTAINMENT=128、**UNKNOWN=256**、WISH=512、**SACRIFICE=1024**、**EXPEDITION=2048**、BATTLE_SHOP=4096、PORTAL=8192、**MISSION=16384**、STORY=32768、STORY_HIDDEN=65536、ALCHEMY=131072、DUEL=262144、STASHED_RECRUIT=524288、**SPECIAL_ZONE=1048576**、SCRAP_SHOP=2097152、DOOR=4194304、FINAL=8388608、EVACUATE=16777216、EMPLOY=33554432、LIGHT=67108864、BATTLE_SAVAGE=134217728、EMPTY=268435456。注意 `type` 可以是**组合位**（expedition 样本出现 256→(1/1024/32/1) 的多步变化）。
- zone：`PlayerRoguelikeV2Zone{id, nodes:Dictionary<int,PlayerRoguelikeNode>, variation:List<string>, [JsonProperty("type")] zoneType}`；dungeon：`PlayerRoguelikeV2Dungeon{zones:Dictionary<int,PlayerRoguelikeV2Zone>, verticalCostDelta}`。

### 10.2 pending 类型（`PlayerRoguelikePlayerEventType.cs`）

`NONE=-1, GAME_INIT_MODE_RELIC=0, GAME_INIT_TEAM=1, GAME_INIT_RELIC=2, GAME_INIT_GIFT=3, GAME_INIT_SUPPORT=4, GAME_INIT_SUPPORT_MULTI=5, GAME_INIT_RECRUIT_SET=6, GAME_INIT_RECRUIT=7, GAME_INIT_EXPLORE_TOOL=8, GAME_INIT_END=9, RECRUIT=10, BATTLE=11, BATTLE_REWARD=12, SCENE=13, SHOP=14, GAME_SETTLE=15, DICE=16, SACRIFICE=17, EXPEDITION=18, BATTLE_SHOP=19, PREDICT=20, ALCHEMY=21, ALCHEMY_REWARD=22, CHANGE_COPPER=23, DRAW_COPPER=24, USE_STASHED_TICKET=25, GILD_COPPER=26`。

### 10.3 全量 pending 分布（787 个 rlv2 响应实测）

`BATTLE_REWARD=293, RECRUIT=98, GAME_INIT_RECRUIT=95, SCENE=95, BATTLE_SHOP=72, BATTLE=59, GAME_INIT_RECRUIT_SET=26, DICE=19, PREDICT=15, GAME_INIT_RELIC=12, GAME_INIT_SUPPORT=9, GAME_SETTLE=6, GAME_INIT_MODE_RELIC=2, EXPEDITION=2`；**SACRIFICE / ALCHEMY / ALCHEMY_REWARD / CHANGE_COPPER / DRAW_COPPER / USE_STASHED_TICKET / GILD_COPPER 均为 0** → §5-7 的 6 条 0 样本路由与"对应节点本局没出现"一致，不代表不常用。

## 11. 实现优先级与串行顺序

| 级别 | 路由 | 理由 |
|---|---|---|
| **P1** | getTicketAssistList、recruitAssistChar | 开局招募链；玩家点助战按钮必 404，阻断新局（与 endpoint-map P0-1 同批） |
| **P2** | nodeMission/confirm+closeTip、expeditionChoice、confirmExpeditonReturn | 有完整样本可对拍（A 级）；nodeMission 是 rogue_2 主线任务，expedition 是 rogue_3 主线派遣 |
| **P3** | readEndingChange、nodeMission/giveUp、confirmZoneReward、specialZone/leave | readEndingChange 幂等好做（先做它成本最低）；其余主题专属但出现即卡 |
| **P4** | sacrificeChoice、rerollNode、upgradeNode、useTotem | 节点/主题专属、抓包无样本，先做形状后补行为 |

建议串行：**assist 2 条 → readEndingChange → nodeMission（closeTip/confirm，giveUp 待样本）→ expedition 2 条 → confirmZoneReward → specialZone/leave → useTotem → sacrificeChoice → rerollNode/upgradeNode**。理由：assist 与 nodeMission 有 A 级样本可立即对拍；readEndingChange 单字段、零风险；expedition 归来结算最重，单独切片；其它等样本或主题解锁。

## 12. 未验证项与调研限制

1. **IL2CPP 调用点不可恢复**：`reference/client-src/Assembly-CSharp` 与 `reference/arknights-2.7.71-csharp` 两棵树里网络方法体多为 `Cpp2IlInjected` 异常占位，无法确认「UI 按钮→端点」的精确映射；本文所有触发时机都是 UI 类字段读取/类名推断。
2. **nodeMission.giveUp 0 样本**：置 `nodeMission=null` 还是 `state=ALL_FINISHED` 未定；`progress` 的推进方也未定位（innerMission 关系未证实）。
3. **readEndingChange 是否附带 push 消息**：客户端存在 `RoguelikeCheckOnlyEndingChangeNotifyPushMsg`（dump.cs:17827），但 4 份抓包响应未见 pushMessage，字段/触发条件未取证。
4. **expedition**：`leave=true` 未观测；归来奖励生成规则（经验、进阶成功率、EXPED 类型分支）只能由 2 组样本反推；`ExpeditionContent` 的 `type/priceId/cost` 字段与实测样本 `_originEventIndex` 的差异未解释。
5. **confirmZoneReward**：`itemType` 的精确取值（RoguelikeGameItemType 枚举字符串？）与 `zoneReward` 字典 key 未取证；`traderReturn` 与 `zoneReward` 的消费顺序未定。
6. **useTotem**：7 组样本只覆盖 rogue_3、totem 组合固定 2 块；协同判定（combineGroupName/pos/rhythm）与节点改造算法（distance、expandLength、portal）未复算；`nodeIndex` 返回值生成规则未反推。
7. **sacrificeChoice / rerollNode / upgradeNode**：0 样本，行为全部是推断；RELIC/TOTEM/COPPER/SCRAP 四种献出类型在抓包中均未出现。
8. **pending 与 UI 的对应**：pending 类型到弹窗的顺序/互斥（例如 closeTip 是否必须在 confirm 之前）只有 1 组样本，顺序假设未证伪。
