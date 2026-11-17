# rlv2 zoneReward / specialZone / sky / gridZone 运行时状态与端点语义（只读调研）

- 生成日期：2026-11-15
- 工作区：D:/develop/DoctorateNext；本文只读调查，未改任何产品代码、未 git 提交。
- 范围：`/rlv2/confirmZoneReward`、`/rlv2/specialZone/leave` 两条端点，以及它们依赖的 zoneReward、sky（RL05 岁兽残境）、gridZone（RL06 黑潭/网格区）运行时状态。
- 证据等级：**【抓包】** 官方 2.7.71 真实客户端请求/响应；**【客户端】** 2.7.71 反编译树或 2.7.81 dump 逐行可核对；**【读码】** 本仓 Rust 或参考实现源码；**【内容包】** 2.7.71 内容包；**【推断】** 由上述证据推导但无直接样本；**【未验证】** 无任何可核对证据。
- 抓包目录：`D:/develop/DoctorateTs/reference/tmp/`。客户端树：`D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/`；2.7.81 dump：`D:/develop/DoctorateTs/reference/com.hypergryph.arknights_2.7.81.cs`；另有 pc_x64 dump：`D:/develop/DoctorateTs/reference/Arknights_timer/game_data/reference/pc_x64/dump.cs`。

## 0. 结论速览

1. **两条端点的 wire 都很薄，真正的成本在运行时状态与 delta 删除能力。** `confirmZoneReward` 请求只有一个 `itemType`，响应只有 `playerDataDelta`；`specialZone/leave` 是空请求体。但本仓 `crates/dtnext-state/src/lib.rs:234-317` 的 delta 生成器固定输出 `"deleted":{}`（:315），而官方 `confirmZoneReward` 用 `deleted.rlv2.current.player.zoneReward=["RELIC"]` 清展示键——只写空对象 `zoneReward:{}` 不会让客户端移除旧键，对话框会反复出现。【抓包】【读码】
2. **zoneReward 是「物品已入包之后的展示通知」通用机制，不是发奖入口。** 抓包里非空 zoneReward 的两条样本，物品都已在同一响应的 `inventory` 中；`confirmZoneReward` 不清背包、不发 `items`、不写 `outer`。【抓包】
3. **本仓目前没有任何 zoneReward 生产者，也没有 sky/gridZone 的地图生成、进入、移动、离开逻辑。** `current.player` 初始化缺 `zoneReward/traderReturn`（`crates/dtnext-rules/src/rlv2.rs:210-220`）；`selectChoice` 对 `CHOICE_TELEPORT` 直接 400（`rlv2.rs:5473-5477`）；`module.sky`/`module.gridZone` 只有空骨架（`rlv2.rs:3193-3215`）。【读码】
4. **specialZone/leave 没有官方抓包，官方客户端只暴露了 leave 一条路由常量**（`ServiceCode.cs:959`），没有 specialZone/enter 或 specialZone/moveTo；参考实现中的这两个路由是自造的。服务端要处理的只是「离开时把状态复位」。【客户端】【推断】
5. **sky/gridZone 的官方线格式已可从 dump 确认**；参考实现的 `activeZone/returnZone/returnNode/portal` 是服务端扩展键（客户端按 Newtonsoft 忽略未知字段），不是官方字段。官方客户端靠 `current.map.zones[cursor.zone].type == "SP"` + `module.sky.zones[cursor.zone]` 判定是否自定义区（`RL05DungeonSpZonePlugin.cs:39-119`）。【客户端】【推断】
6. **切片建议：T1 = confirmZoneReward + delta 删除能力（唯一无争议部分）；T2 = zoneReward 生产（官方抽取池未知，WEAK）；T3 = specialZone/leave 最小复位；T4 = sky 最小闭环；T5 = gridZone portal。** 详细拆分与优先级见 §7。T1 本身不会解除 e2e 主线卡点（没有生产者时客户端根本不会弹 zoneReward 对话框），必须和 T2 或特殊区一起才有端到端可见效果。
7. **2026-11-16 进展：T1 已落地。** `/rlv2/confirmZoneReward` 已接契约/rules/shard WAL/net，
   状态层新增官方 `deleted` 投影；T2 的自然 producer 与 T3-T5 仍待后续切片。

## 1. 端点总览与当前基线

`contracts/endpoints.json` 中 `/rlv2/*` 当前 19 条，全部 `state=implemented`（17 条原有 + 2.7.91 的 `/rlv2/buyGoods`、`/rlv2/leaveShop`）。本文两条端点**都不在** `contracts/endpoints.json`；`generated.rs` 的 ServiceCode 表中有路径但 `implemented:false`，TypeMapping 为 `EnvelopeKind::Plain` 且无请求/响应类（`crates/dtnext-contract/src/generated.rs:1331`、:1354、:1717）。【读码】

| path | 方法 | 请求类 | 响应类 | 抓包 | 本仓契约 | 运行时状态 |
| --- | --- | --- | --- | --- | --- | --- |
| `/rlv2/confirmZoneReward` | POST | `RoguelikeZoneRewardRequest{itemType}` | `RoguelikeZoneRewardResponse : PlayerDeltaResponse` | 2 请求 / 2 响应 | 已实现（delta + deleted 投影） | 消费已实现；自然生产者仍缺 |
| `/rlv2/specialZone/leave` | POST | `RoguelikeSpecialZoneLeaveRequest{}` | `RoguelikeSpecialZoneLeaveResponse : PlayerDeltaResponse` | 0 | 无（ServiceCode implemented:false） | 缺 sky/gridZone 全部逻辑 |
| `/rlv2/moveTo` | POST | `RoguelikeMoveToRequest{to:{x,y}}` | delta | 有（普通层） | 已实现 | 无特殊区分支 |
| `/rlv2/moveAndBattleStart` | POST | 普通战斗请求 | `DefaultStartBattleResponse` | 有 | 已实现 | 无特殊区分支 |
| `/rlv2/gridZone/*`（6 条） | POST | `RoguelikeStep*Request` | delta / battle | 0 | 无 | 缺 gridZone 全部逻辑 |

补充：官方 2.7.71 `ServiceCode.cs:857` 的 `ROGUELIKE_MOVE_TO = "rlv2/moveTo"`（无前导斜杠）、`:914 ROGUELIKE_BATTLE_START = "/rlv2/moveAndBattleStart"`；特殊区没有单独的 movement 路由常量。【客户端】

## 2. /rlv2/confirmZoneReward 完整 spec

### 2.1 路由与客户端类

| 项 | 值 |
| --- | --- |
| path / method | `POST /rlv2/confirmZoneReward` |
| 2.7.81 dump 请求类 | `D:/develop/DoctorateTs/reference/com.hypergryph.arknights_2.7.81.cs:30169-30183` `RoguelikeZoneRewardRequest { public string itemType; }` |
| 2.7.81 dump 响应类 | 同段 `RoguelikeZoneRewardResponse : PlayerDeltaResponse`（无额外字段） |
| 2.7.71 源码类 | `Torappu/RoguelikeZoneRewardRequest.cs`、`Torappu/RoguelikeZoneRewardResponse.cs`（字段同上） |
| ServiceCode | `ServiceCode.cs` 有 `ROGUELIKE_ZONE_REWARD="/rlv2/confirmZoneReward"`；`generated.rs:1331` 映射 implemented:false |
| 契约状态 | `contracts/endpoints.json` 无条目；`generated.rs:1717` TypeMapping 为 Plain、无类型 |

### 2.2 官方抓包样本

请求（2 条，body 完全相同）：

- `D:/develop/DoctorateTs/reference/tmp/request_rlv2/confirmZoneReward/2025-01-20T09-32-36-974Z.json`
- `D:/develop/DoctorateTs/reference/tmp/request_rlv2/confirmZoneReward/2025-01-20T09-43-00-740Z.json`

请求体：`{"itemType":"RELIC"}`（content-length 20，路由 `/game/rlv2/confirmZoneReward`）。

响应（与请求时间戳配对）：

- `D:/develop/DoctorateTs/reference/tmp/rlv2/confirmZoneReward/2025-01-20T09-32-36-972Z.json`
- `D:/develop/DoctorateTs/reference/tmp/rlv2/confirmZoneReward/2025-01-20T09-43-00-738Z.json`

两条响应形状一致，只有 `playerDataDelta`；`modified` 只有 `rlv2.current.player`（state=WAIT_MOVE、property、cursor、trace、pending=[]、status、toEnding、chgEnding、zoneReward:{} 全量），`deleted.rlv2.current.player.zoneReward=["RELIC"]`。没有 `items`、没有 `inventory`、没有 `pushMessage`，也不写 `outer`。【抓包】

### 2.3 请求字段与响应形状

请求：

```json
{"itemType":"RELIC"}
```

- `itemType` 是 `zoneReward` 字典的 key，不是物品 id，也不是枚举数字；抓包只见到 `"RELIC"`。
- 客户端按对话框配置的 `showItemType` 发对应 key，见 §2.4；一次 zoneReward 可含多个 key，客户端会逐个弹对话框。

响应（官方样本，字段按原文整理）：

```json
{
  "playerDataDelta": {
    "modified": {
      "rlv2": {
        "current": {
          "player": {
            "state": "WAIT_MOVE",
            "property": { "...": "全量" },
            "cursor": { "...": "全量" },
            "trace": ["..."],
            "pending": [],
            "status": { "bankPut": 0 },
            "toEnding": null,
            "chgEnding": false,
            "zoneReward": {}
          }
        }
      }
    },
    "deleted": {
      "rlv2": { "current": { "player": { "zoneReward": ["RELIC"] } } }
    }
  }
}
```

- **delta 粒度**：`modified` 给的是整个 `current.player`（不是单字段补丁），客户端合并；`deleted` 是「路径对到对象、叶子数组列出要删的键」。
- 官方不清 `current` 的其它节，也不改 `map/inventory/module`。【抓包】

### 2.4 zoneReward 字段形状与 itemType 三种对话框

客户端 `PlayerStatus`（2.7.81 dump `:37712-37730`）字段包括：
`state/property/cursor/pending/trace/status/toEnding/chgEnding/innerMission/nodeMission/zoneReward/traderReturn`；
其中 `zoneReward: Dictionary<string, List<ZoneRewardItem>>`，`ZoneRewardItem { string id; int count; string instId; }`（dump `:37702-37711`）。【客户端】

客户端注册了三种区域奖励对话框（均为 `IRoguelikeZoneRewardDialogConfig` 实现）：

| 配置类（`Torappu.UI.Roguelike/`） | showItemType | weight | dialogType | dialog path |
| --- | --- | --- | --- | --- |
| `RoguelikeZoneRewardRelicDialogConfig.cs:25-59` | `RELIC` | 100 | 遗物确认 | `ResourceUrls.GetRoguelikeRelicConfirmDialog` |
| `RoguelikeZoneRewardRecruitTicketDialogConfig.cs:25-54` | `RECRUIT_TICKET` | 50 | `GAIN_RECRUIT_TICKET` | `GetRoguelikeGainStashedTicketDialog` |
| `RoguelikeZoneRewardUpgradeTicketDialogConfig.cs:25-54` | `UPGRADE_TICKET` | 60 | `GAIN_UPGRADE_TICKET` | 同上 |

注册点：`RoguelikeDungeonDialogController.cs:187-211` 把三类 DialogMgr 按 `EnumInfoCache` 的枚举名字符串注册；`RoguelikeZoneRewardDialogPlugin.cs:123-165` 的 `OnCheckNeedShowDialog` 判定 `player.state == WAIT_MOVE`、`zoneReward` 非空且 `ContainsKey(key)`，再按 weight 排序。由此可确认 wire 的 itemType 至少可为 `RELIC / RECRUIT_TICKET / UPGRADE_TICKET` 三种字符串，一次字典可含多类。【客户端】

### 2.5 语义

- `zoneReward` 是「奖励已经发到玩家背包，客户端还要弹一个获得展示」的**通知队列**；`confirmZoneReward` 只负责消费某个 key、把展示标记清掉，并把 state 回 `WAIT_MOVE`。【抓包】
- 官方样本里 `zoneReward` 中的物品在产生时已进入 `current.inventory`（例如 `inventory.relic.r_22`/`r_39` 已有同 id 同 ts），`confirm` 响应没有 `items` 也不重复加物品。【抓包】
- 重复 confirm 同一 key 的行为没有样本（2 条样本属于两次不同对局阶段，各确认一次 `RELIC`）；【未验证】。合理实现是幂等：key 不存在时仍回 `WAIT_MOVE`、不回 400，并在 NOTES 标 WEAK。
- `itemType` 是否只允许三种值也【未验证】；客户端只注册三种，服务端生成时也只应写这三种。

### 2.6 zoneReward 的生产者（关键缺口）

抓包中 `zoneReward` 非空只有 2 处（扫描 `reference/tmp` 全部 JSON）：

1. `reference/tmp/rlv2/alchemy/2025-01-20T09-32-30-459Z.json`（请求 `request_rlv2/alchemy/2025-01-20T09-32-30-462Z.json`，`{"fragmentIndex":null,"leave":1}`）：`cursor={zone:1002,position:null}`、`zoneReward={"RELIC":[{"id":"rogue_4_relic_curse_2","count":1}]}`，同响应 `inventory.relic.r_22` 已含该遗物。这与「层末离开 → 区域奖励」最吻合，但无法排除 alchemy 自身奖励；【推断】。
2. `reference/tmp/rlv2/selectChoice/2025-01-20T09-42-54-634Z.json`（请求 `request_rlv2/selectChoice/2025-01-20T09-42-54-636Z.json`，`{"choice":"choice_ro4_nportal4_3"}`）：`cursor={zone:1004,position:null}`、`zoneReward={"RELIC":[{"id":"rogue_4_relic_encounter_1","count":1}]}`，同响应 `inventory.relic.r_39` 已含该遗物；`items=[]`，`pushMessage=[rlv2DisasterChange]`。

第 2 条已可定性：`choice_ro4_nportal4_3` 在内容包中是 `{title:"进入其中",description:"进入诡谲断章",type:"TELEPORT",nextSceneId:null}`；参考实现 `hidden-zone.ts:84-100` 进入隐藏层时从 `sarkaz-rules.ts:297-306 ROGUE4_ENCOUNTER_RELICS`（`rogue_4_relic_encounter_1..8`「魂灵之谜」）随机发一件未持有。**⇒ zoneReward 生产者不止层末，还包括隐藏层入口等「发完奖要展示」的路径。**【内容包】【读码】【抓包】

参考实现的层末生产逻辑：

- `D:/develop/dts-perf-base-r2/app/game/modules/roguelike/event.ts:389-400`：`checkZoneEnd` 在非最终层且 `zoneReward` 为空时，从 `mgr._pool.getRelic("pool_relic_all", hasRelic)` 抽 1 件，写 `{z0:{id,count:1,instId:""}}`。
- `event.ts:1115-1119`：`choice_leave` 分支 `takePending()` → `checkZoneEnd()` → state=WAIT_MOVE。
- 注意参考实现用 **`z0` 作为 key**，与官方抓包的 itemType key 不符（`z0` 是参考实现自己的占位），说明它不是官方语义的可靠来源。【读码】

### 2.7 官方区域奖励抽取规则（WEAK）

- 内容包 `details.<theme>.gameConst`（rogue_4 共 93 键）没有任何 zoneReward 配置；`zones` 表也只有展示字段，没有奖励池字段。官方抽取规则在服务端逻辑中，不在表里。【内容包】
- 参考实现 `pool.ts:62-199` 用 `details[theme].items` 中 `type==="RELIC"` 动态构造 `pool_relic_all`；`pool.ts:207-219 getRelic`；`pool.ts:235-249 themeRelicFallback` 注释明确写「官方未公开这些池的成员与权重……均匀取样」。`data/rlv2/pools.json` 只有 rogue_5/rogue_6 的显式池，rogue_4 没有成员。【读码】
- 因此：**官方给几件、从哪个池抽、是否会给 `RECRUIT_TICKET/UPGRADE_TICKET`，目前全部没有证据**；抓包只证明 RELIC 的两次。若本仓要实现生产，只能按参考实现均匀抽一件 RELIC 并标 WEAK，或者不生产。

### 2.8 本仓实现差距（confirmZoneReward）

1. **player 无 zoneReward 字段**：`crates/dtnext-rules/src/rlv2.rs:210-220` 的 `create_game` 初始化只有 `state/property/cursor/trace/pending/status/toEnding/chgEnding/hpShowState`；官方 `PlayerStatus` 有 `zoneReward/traderReturn` 两个 dict 字段。若新增，必须「只在非空时写」，避免改变现有真实档 syncData 字节。
2. **无生产者**：层推进在 `rlv2.rs:5553-5668`（`CHOICE_LEAVE` 且 `cursor_x >= last_column`），只做 `cursor.zone+1` / 生成下一层 / 可能插 PREDICT/DICE，没有任何区域奖励发放或 zoneReward 写入。`select_choice` 的奖励发放走 `grant_reward_item`（`rlv2.rs:4722`）、遗物入包 `add_inventory_relic`（`:3509`）、响应 items 走 `grant_choice_item`（`:5233`），可复用。
3. **delta 无删除能力**：`crates/dtnext-state/src/lib.rs:234-317` 只收集 dirty 路径当前值，`:315` 固定输出 `"deleted":{}`，没有「强制删除路径」API。客户端 `Torappu/PlayerDataDelta.cs:858-891` 的 `Apply` 先 `JsonConvertUtil.DeleteFromJson(deleted, prevRawData)` 再合并 modified；`JsonConvertUtil.cs:121-203`（末层 `target.Remove(propertyName)` 在 :188）证明 deleted 形状。**这是本切片的真正实现成本，且属跨 crate 改动（dtnext-state）。**
4. **handler/契约/WAL 全缺**：无 net handler、无 shard 请求变体、无 WAL op、无响应 builder；`generated.rs:1331` 只有 ServiceCode 占位。

## 3. /rlv2/specialZone/leave 完整 spec

### 3.1 路由与客户端类

| 项 | 值 |
| --- | --- |
| path / method | `POST /rlv2/specialZone/leave` |
| 路由常量 | `Torappu.Network/ServiceCode.cs:959 ROGUELIKE_SPECIAL_ZONE_LEAVE="/rlv2/specialZone/leave"` |
| 请求类 | 2.7.81 dump `:30537-30550` `RoguelikeSpecialZoneLeaveRequest`（空体）；2.7.71 `Torappu/RoguelikeSpecialZoneLeaveRequest.cs`（空体） |
| 响应类 | `RoguelikeSpecialZoneLeaveResponse : PlayerDeltaResponse`（无额外字段） |
| 契约状态 | `contracts/endpoints.json` 无；`generated.rs:1354` implemented:false |
| 官方抓包 | **0 条**（`reference/tmp` 按 `specialZone` 检索无命中） |

### 3.2 客户端调用链

- 玩家在特殊区菜单点「返回常规区域」：`Torappu.UI.Roguelike.RL05/RL05MenuSpZoneStepObject.cs:444-470` 的 `OnBackToNormZoneClick` 弹 `RoguelikeCommonJudgeDialog`（`StringRes.ROGUE_5_SP_ZONE_STEP_LEAVE_DESC`），确认后调 `bindMenuBar.bindController.RequestLeaveCustomZone()`。
- `Torappu.UI.Roguelike/RoguelikeDungeonController.cs:2614-2619` 定义 `RequestLeaveCustomZone()`（IL 未完全恢复）；2.7.81 dump `:1004141` 同名方法、`:1004168` 回调 `<RequestLeaveCustomZone>b__124_0(RoguelikeSpecialZoneLeaveResponse response)`。
- 离开后的 UI 动画/提示：`RL05SpZoneLeaveNotify.cs:1-51`（`RoguelikeCustomNotifyType.RL05_ZONE_LEAVE`，播放 `ON_ROGUELIKE_SKYPOPUP`）；`RL05LeaveSpZoneModule.cs:21-78` 监听 `EventPool` 事件 16（UI 事件，不是服务端 pushMessage）做离开处理。【客户端】
- **没有 specialZone/enter 或 specialZone/moveTo 客户端路由常量**；参考实现 `D:/develop/dts-perf-base-r2/app/game/modules/roguelike/rlv2.routes.ts:550-561` 中 `/specialZone/enter`、`/specialZone/moveTo` 两条是自造路由，不能写入官方契约。【读码】

### 3.3 官方语义（无抓包，按参考实现推断）

参考实现 `D:/develop/dts-perf-base-r2/app/game/modules/roguelike/battle-nav.ts:876-891 specialZoneLeave(mgr)`：

```ts
mgr._status._pending.takePending();
if (sky?.activeZone != null && isJiyuan(theme)) {
  sky.leave(true);          // 清烛火（zone.ap=0）、activeZone=null、returnZone/returnNode 复位
  state = "WAIT_MOVE";
  return;
}
if (gridZone?.portal?.active) {
  gridZone.leavePortal();   // 删 portal zone、cursor 回 returnZone/returnNode、stepRemain=returnStepRemain、needConfirmStepZero=true
  return;
}
await checkZoneEnd();       // 普通区：当作一次「层末离开」，可能推进层/发区域奖励
state = "WAIT_MOVE";
```

对应状态机：`sky.ts:811-820 leave(clearAp)`、`grid_zone.ts:1131-1149 leavePortal()`。这三条分支均为【推断】——没有官方抓包，也没有官方 Lua/ODPY 实现（`D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py:1481-1504` 的 `confirmZoneReward/specialZoneLeave` 都是 print+202 空桩；LocalArknights 仅路由清单）。

### 3.4 wire 与 delta 粒度

- 请求体：`{}`（空对象或 0 字节；客户端空体类）。
- 响应：仅 `playerDataDelta`；无 result、无 items。【推断：响应基类】
- delta 预期：`modified.rlv2.current.player`（state 回 `WAIT_MOVE`、cursor 回返回点、pending 清空）+ `modified.rlv2.current.module.sky`（若离开岁兽残境）或 `gridZone`（若离开黑潭）+ 可能的 `map/record` 脏分区；`deleted` 是否需要清 `zoneReward` 取决于离开时是否有未确认奖励，没有样本。【未验证】
- 客户端不依赖响应字段（`RoguelikeSpecialZoneLeaveResponse` 空），全部靠 delta 后的 `current` 重绘，所以 delta 必须把「离开后的完整状态」带给客户端。

### 3.5 本仓实现差距

- 无 handler/契约/WAL；无 `module.sky.activeZone`、`gridZone.portal` 的运行时状态（见 §4/§5），也无可离开的特殊区。
- `selectChoice` 对 `CHOICE_TELEPORT` 直接 400（`rlv2.rs:5473-5477`），隐藏层/岁兽残境/黑潭入口全不可达 ⇒ 当前即使实现 leave，也没有任何对局能走到「在特殊区里」的状态。
- 若只做最小端点：读当前 `module.sky`/`gridZone`，无特殊区时返回 400 `BAD_REQUEST`「当前不在特殊区域」或幂等 WAIT_MOVE（须选一并标 UNVERIFIED）；真正可用必须和 §4/§5 的进入逻辑一起做。

## 4. sky（RL05 岁兽残境）运行时状态

### 4.1 官方线格式（客户端强证据）

2.7.81 dump：

- `:38131-38186 Module.Sky { Dictionary<int, SkyZoneInfo> zones; }`
- `SkyZoneInfo { int id; int ap; Dictionary<int, SkyZoneNodeInfo> nodes; SkyZoneExPadInfo mapExPad; }`
- `SkyZoneNodeInfo { SkyZoneNodeState state; RoguelikeSkyZoneNodeType type; string sceneSubType; List<...> battleProgress; bool shopIsEmpty; List<string> shopGoodIds; bool shopRefreshShow; int shopRefreshCnt; int shopRefreshCost }`
- `SkyZoneNodeState LOCK=0 / UNLOCK=1 / FINISH=2 / CLOSE=3`

【客户端】；参考实现 `sky.ts:1-27` 的注释确认「官方线格式只有 zones」，另把 `activeZone/returnZone/returnNode/secretOnceUsed/curNode/allRewardDone/enterCount/skyBattleWins` 作为服务端扩展键（客户端忽略未知字段）。【读码】【推断】

### 4.2 客户端如何识别特殊区

`Torappu.UI.Roguelike.RL05/RL05DungeonSpZonePlugin.cs:39-119`：

- 取 `current.map.zones[cursor.zone]`（`PlayerRoguelikeV2Zone`），要求 `zoneType == PlayerRoguelikeZoneType.SP`；
- 取 `current.module.sky.zones[cursor.zone]`，把 `skyZoneInfo.nodes` 与地图节点 id 对齐，构造 `RL05SpecialZoneNodePlugin` 渲染。

`PlayerRoguelikeV2Zone`（dump `:143081-143094 / 38741-38760`）：`{string id; Dictionary<int,PlayerRoguelikeNode> nodes; List<string> variation; [JsonProperty("type")] PlayerRoguelikeZoneType zoneType;}`；枚举 `NORMAL=0 / SP=1`（`[JsonConverter(StringEnumConverter)]`，wire 是字符串 `"NORMAL"/"SP"`）。【客户端】

⇒ 实现 sky 进入时必须同时写 `module.sky.zones[<key>]` 和 `current.map.zones[<key>].type="SP"`，否则官方客户端会按普通区渲染。本仓 `crates/dtnext-rules/src/rlv2_map.rs:945` 与 `:1880` 生成区域时 `type` 硬编码 `0`（NORMAL）。【读码】

### 4.3 内容包

`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json` 的 `modules.rogue_5.sky`：`nodeData`（12 类）、`subTypeData`（19 条）、`moduleConsts`（`skyApItemId=rogue_5_sky_ap`、`skyMaxColumns=7` 等）。`details.rogue_5` 的 `zones`/`choices` 提供区域与入口选项。【内容包】

### 4.4 参考实现状态机

- 进入：`logic.ts:1309-1315 specialZoneEnter({zone,battleBonus})` → `sky.enter(zone, zone===2?"jinxi":"feishi", battleBonus)`；由「误入奇境」选项结算调用（官方表是选项效果，具体 option id 未在本次核对）。`sky.ts:488-509 enter`：generate、takeStoredAp、activeZone=zoneKey、returnZone=cursor.zone、returnNode=x*100+y、enterCount++。
- 移动：`logic.ts:1322-1337 specialZoneMoveTo({nodeIndex})` → `sky.moveTo`，落到 SHOP 点位时发 BATTLE_SHOP 事件；该函数只被参考实现自造的 `/specialZone/moveTo` 路由调用。**官方客户端走哪条路由没有证据**：`ServiceCode.cs` 只有 `rlv2/moveTo` 常量，因此最可能是复用普通 `/rlv2/moveTo`（`{to:{x,y}}`），由服务端按 `cursor.zone` 是 SP 区分支；【推断】【未验证】。
- 离开：`sky.ts:811-820 leave(clearAp)`：completeCurrentNode、curNode=null、clearAp 时 zone.ap=0、activeZone=null、returnZone=0、returnNode=null。
- 节点击败：`sky.ts:797-805 finishNode`：state = repeatable ? UNLOCK : CLOSE；`SKY_NODE_STATE` 常量 `:94-100`。

### 4.5 本仓差距

- `crates/dtnext-rules/src/rlv2.rs:3193-3208`：仅当内容包 module 有 `Sky` 表时初始化 `module.sky = {zones:{},activeZone:null,returnZone:0,returnNode:null,secretOnceUsed:[],curNode:null,allRewardDone:[],enterCount:0,skyBattleWins:0}`；没有任何生成/进入/移动/离开。
- `selectChoice` 的 TELEPORT 直接 400；普通 `select_choice` 的「误入奇境」选项（sky 入口）目前也不会进入 sky。
- 缺少：sky 地图生成（按 nodeData/列数）、SP 区 map 节点+zoneType、进入选项结算、移动分支、节点事件（SHOP/BATTLE/REST 等）、离开复位。

## 5. gridZone（RL06 黑潭/网格区）运行时状态

### 5.1 官方线格式（客户端强证据）

2.7.81 dump `:38187-38250`：

- `Module.GridMapData { Dictionary<string,GridMapZoneData> zones; int stepRemain; bool needConfirmStepZero; }`
- `GridMapZoneData { Dictionary<string,GridMapZoneNodeData> nodes; }`
- `GridMapZoneNodeStatus NOT_REACHED=0 / RECURSIVE=1 / FINISHED=2`
- 节点 data `{content:{savage{stageId}, shop{goods[]}}, state}`
- `GridZoneCurrMoveTypeInfo { string instId; bool isWalk; }`、`GridZoneScrapInfo { activeVehicle; inventory; limit; }`

官方客户端 `RL06DungeonGridZonePlugin` / `RL06DataUtil` 用这些字段渲染网格区；参考实现的 `portal` 对象（`grid_zone.ts:125-139`）是服务端扩展，不在官方 wire 里（客户端忽略未知字段）。【客户端】【读码】【推断】

### 5.2 参考实现语义

- 进入：`event.ts:1009-1039` 的 rogue_6 `choice_roX_portal...` 选项：`suffix=1/2/3` 消耗 1 件 MOVE 型加工品 → `enterPortalZone`；`_4` 直接进入；`_5/_6` 不进入只完成节点。
- `grid-nav.ts:590-609 enterPortalZone(mgr, family)`：记录 `returnZone/returnNode`、`completeCurrentNode()`、`takePending()`、`generatePortal`、state=PENDING；portal zone 从 3000 起、`stepRemain=template.action??2`、`needConfirmStepZero=true`。
- 离开：`grid_zone.ts:1131-1149 leavePortal()`：删 `map.zones[portal.zoneKey]` 与内部 `zones[zone_<key>]`、cursor 回 returnZone/returnNode、portal=null、stepRemain=returnStepRemain、needConfirmStepZero=true、WAIT_MOVE。
- 移动/战斗：官方有专门路由族 `/rlv2/gridZone/emptyStep`、`/moveTo`、`/moveAndBattleStart`、`/readStepZero`（`RL06Service.cs:9-27`），请求类 `RoguelikeStepMoveToRequest` 等（2.7.81 dump `:1017420-1017441`）；参考实现对应 `grid-nav.ts`。【客户端】【读码】

### 5.3 本仓差距

- `rlv2.rs:3210-3215` 仅初始化 `module.gridZone={zones:{},stepRemain:20,needConfirmStepZero:false}`（无 portal 扩展、无生成）。
- 6 条 `/rlv2/gridZone/*` 均不在契约；`selectChoice` 的 portal 选项、`/rlv2/moveTo` 的网格区分支都不存在。
- 缺少：grid 地图生成、stepRemain/needConfirmStepZero 初始值、portal 进入/离开、6 条移动/战斗/读步端点、scrap 载具与加工品消耗。

## 6. 六问答案

### 6.1 客户端类字段

- `confirmZoneReward`：`RoguelikeZoneRewardRequest{itemType:string}` → `RoguelikeZoneRewardResponse : PlayerDeltaResponse`（无额外字段）；`PlayerStatus.zoneReward: Dictionary<string,List<ZoneRewardItem{id,count,instId}>>`；itemType 三种 `RELIC/RECRUIT_TICKET/UPGRADE_TICKET`。
- `specialZone/leave`：空体请求 → `RoguelikeSpecialZoneLeaveResponse : PlayerDeltaResponse`（空）。
- sky/gridZone 字段见 §4.1/§5.1；SP 判定靠 `current.map.zones[cursor.zone].type="SP"` + `module.sky.zones`。

### 6.2 参考实现里状态在哪产生、形状如何

- zoneReward：`event.ts:389-400 checkZoneEnd`（层末，非最终层）与 `hidden-zone.ts:84-100 enterHiddenZone`（隐藏层入口）产生；形状 `{<itemType或z0>:[{id,count,instId}]}`，物品先入包；`status.ts:88/306/345/474-476` 负责持久化/恢复/输出。
- sky：`sky.ts` 的 `RoguelikeSkyManager`，`enter/leave/moveTo/finishNode`；官方 zones + 服务端扩展键。
- gridZone：`grid_zone.ts` 的 `RoguelikeGridZoneManager`，`portal` 扩展 + `enterPortalZone/leavePortal`；移动在 `grid-nav.ts`。

### 6.3 本仓 Rust 当前有什么、缺哪些生产者

- 有：`current` 八节骨架、`module.sky/gridZone` 空初始化（`rlv2.rs:3193-3215`）、普通层生成与层推进（`rlv2_map.rs` / `rlv2.rs:5553-5668`）、物品入包/发放工具（`add_inventory_relic`、`grant_reward_item`）。
- 缺：zoneReward 字段与任何写入、delta deleted、特殊区入口（TELEPORT/portal/误入奇境）、sky/gridZone 地图生成、SP zoneType、特殊区移动分支、离开端点、6 条 gridZone 端点、portal 扩展状态。

### 6.4 端点 wire 与 delta 粒度

- `confirmZoneReward`：请求 `{"itemType":"RELIC"}`；响应只有 `playerDataDelta`，`modified.rlv2.current.player` 全量 + `deleted.rlv2.current.player.zoneReward=["RELIC"]`；无 items/inventory/pushMessage。【抓包】
- `specialZone/leave`：请求 `{}`；响应仅 `playerDataDelta`（推断）；delta 预计为 `modified.rlv2.current.player + module.sky/gridZone + 可能 map/record`，`deleted` 是否存在未验证。

### 6.5 最小可落地实现 vs 完整实现

| 端点 | 最小可落地 | 完整实现 | 主要差距 |
| --- | --- | --- | --- |
| confirmZoneReward | 契约+handler+rules：读 `player.zoneReward`，有该 key 则删 key、state=WAIT_MOVE；delta 支持 forced deleted | 正确生产（层末/隐藏层/多种 itemType）+ 官方抽取池与数量 | delta deleted 跨 crate、生产者、官方规则 |
| specialZone/leave | 空体端点，读 `module.sky.activeZone`/`gridZone.portal`，复位并回 WAIT_MOVE | sky/gridZone 完整进出与移动 | 无入口/无地图生成，端点无状态可操作 |
| sky | 单区域生成 + SP map zone + 进入/离开 + 节点基础事件 | 12 类节点、双区（是非/今昔）、AP、战斗/商店/宝箱、奖励 | 移动路由未验证、内容包节点数据完整映射 |
| gridZone | portal 单区进入/离开 + stepRemain | 6 条移动/战斗/读步 + scrap/载具 + 模板 | portal 官方表示未知、Step 请求族完整语义 |

### 6.6 建议切片与风险

见 §7、§8。

## 7. 切片建议（下一批）

按「独立可做、验证成本、对 e2e 的边际价值」排序：

### T1（P0，可独立小步）：confirmZoneReward + delta 强制删除

- 改动面：`dtnext-state` 增加 forced-deleted 路径能力（或响应层拼装），`dtnext-rules` 新增规则函数（读/删 zoneReward、state=WAIT_MOVE），`dtnext-shard` handler + WAL，`contracts/endpoints.json` 加条目并重生成 `generated.rs`。
- 验证：种子用户构造 `current.player.zoneReward={"RELIC":[...]}`（物品已在 `inventory.relic`），POST 后断言响应 `deleted.rlv2.current.player.zoneReward=["RELIC"]`、`modified.current.player.state=WAIT_MOVE`、inventory 不变；重复 confirm 幂等；坏 body 400；后续 syncData 不含 zoneReward key；SIGKILL 重启一致。
- 风险：跨 crate 改 delta 生成器会影响所有端点，必须保证 `deleted` 在无删除时仍精确输出 `{}`，逐字节对拍现有响应；WAL 重放要复现同一删除路径。

### T2（P0/P1，依赖 T1）：zoneReward 生产

- 先做通用写入辅助 `push_zone_reward(current,item_type,items)` + 在「层推进且当前层没有 zoneReward」时调用；候选规则只能按参考实现均匀抽 1 件 RELIC（WEAK）。
- 风险：会改变真实档 syncData 与官服不一致（官服真实档当前没有未知 zoneReward 残留），且抽取池/数量没有官方证据；建议**默认不生产**，或仅在明确要求「完整还原客户端展示流程」时小范围开启，并把规则集中在一个函数里便于以后替换。
- 另一种更有证据的生产者是隐藏层入口（rogue_4 TELEPORT），但那需要先实现 TELEPORT/隐藏层，属于更大的独立切片。

### T3（P0/P1，依赖 T1/T4/T5）：specialZone/leave 最小复位

- 空体端点 + 契约 + handler；按 `module.sky.activeZone` / `gridZone.portal` 分支复位并回 WAIT_MOVE；无特殊区时 400 或幂等 WAIT_MOVE（二选一，标 UNVERIFIED）。
- 在 T4/T5 之前只能靠种子状态验证；实现成本低，可先落端点与复位函数。

### T4（P1，2-3 天）：sky 最小闭环

- 读 `modules.<theme>.sky` 生成单区域；在「误入奇境」选项结算分支进入（`module.sky.zones[key]` + `map.zones[key].type="SP"` + cursor.zone=key）；复用 `/rlv2/moveTo` 的 SP 分支做移动；`specialZone/leave` 离开；先支持 BATTLE/SHOP 两类节点，其余节点类型后续补。
- 验证：用真实客户端或抓包回放确认 `RL05DungeonSpZonePlugin` 能渲染（SP 类型 + nodes 对齐）、移动/离开 delta、SIGKILL 重放。

### T5（P2，2-3 天）：gridZone portal 最小闭环

- 生成 portal zone（3000+）、处理 rogue_6 portal 选项、`/rlv2/moveTo` 的 grid 分支、`specialZone/leave` 的 portal 分支；然后补 6 条 `gridZone/*` 端点（emptyStep/moveTo/moveAndBattleStart/readStepZero 优先）。
- 官方 portal 在 wire 中的表示【未验证】，需要真机或更多抓包；参考实现用扩展键只能作为内部状态。

### 明确不建议现在做

- 不要按参考实现把 `/rlv2/specialZone/enter`、`/rlv2/specialZone/moveTo` 加进契约：官方客户端没有这两个路由常量，加了也没有客户端会调用。
- 不要把 `z0` 写成官方 itemType key；抓包已证明官方用 `RELIC`。

## 8. 风险与 WEAK 清单

1. **官方区域奖励抽取规则未知**：没有 zoneReward 产生时服务端的池/权重/数量证据；参考实现明确说池未公开、均匀取样。【WEAK】
2. **层末生产未直接证实**：非空 zoneReward 的两条样本中，一条是隐藏层入口（已定性），另一条（alchemy leave=1）可能包含 alchemy 自身奖励，无法只凭抓包认定「层末必给」。【WEAK】
3. **itemType 的 RECRUIT_TICKET/UPGRADE_TICKET 触发条件未知**：客户端有对话框配置，但没有抓包样本证明何时使用。【WEAK】
4. **specialZone/leave 无抓包**：请求/响应形状、delta 分区、重复调用行为、无特殊区时的错误语义全部未验证；参考实现三兄弟分支是唯一语义来源。【推断/未验证】
5. **sky 移动路由未验证**：官方客户端只有 `rlv2/moveTo` 常量，推测特殊区复用该端点；需要真机确认请求体与服务器分流依据。【推断】
6. **gridZone portal 的官方表示未知**：客户端 wire 只有 `zones/stepRemain/needConfirmStepZero`；参考实现的 `portal` 是服务端扩展，官方客户端如何表示「在黑潭中」没有证据。【WEAK】
7. **SP 区 type 字段必须正确**：官方客户端用 `map.zones[cursor.zone].type=="SP"` 选择自定义区插件；本仓 `rlv2_map.rs:945/1880` 硬编码 `type=0`，实现 sky/grid 时必须改生成器或进入后覆写，否则客户端按普通区渲染。【客户端】【读码】
8. **delta deleted 跨 crate 风险**：`dtnext-state` 是所有响应共用的 delta 生成器；改动必须保持无删除时输出完全不变，否则会破坏现有逐字节对拍与缓存。【读码】
9. **真实档字节一致性**：在 `createGame` 初始化或登录时给人造 `zoneReward/traderReturn` 空对象会改变 syncData；应只在非空时写、且不主动初始化。【读码】【推断】
10. **WAL 重放**：confirm/leave 都是状态变更；若不在 WAL 中记录，kill -9 后重放会与 live 不一致；若记录，需要保证 deleted 路径可重算。【读码】【推断】
11. **参考实现不是官服**：TS 的 `z0` key、`specialZone/enter|moveTo` 自造路由、`activeZone/portal` 扩展键都说明它只可作语义参考；不要直接移植形状。【读码】

## 9. 检索与证据文件清单

- 客户端类：`D:/develop/DoctorateTs/reference/com.hypergryph.arknights_2.7.81.cs`（:30169-30183、:30537-30550、:37702-37730、:38131-38250、:38741-38760、:143062-143094、:1004141/1004168）；`reference/client-src/Assembly-CSharp/Torappu.UI.Roguelike/*ZoneReward*DialogConfig.cs`、`RoguelikeDungeonDialogController.cs:187-211`、`RoguelikeZoneRewardDialogPlugin.cs:123-165`；`ServiceCode.cs:857/914/959`；`RL05DungeonSpZonePlugin.cs:39-119`；`RL05MenuSpZoneStepObject.cs:444-470`；`RL05LeaveSpZoneModule.cs:21-78`；`RL06Service.cs:9-27`。
- 抓包：`reference/tmp/request_rlv2/confirmZoneReward/*.json`、`reference/tmp/rlv2/confirmZoneReward/*.json`、`reference/tmp/rlv2/alchemy/2025-01-20T09-32-30-459Z.json`、`reference/tmp/rlv2/selectChoice/2025-01-20T09-42-54-634Z.json`。
- 参考实现：`D:/develop/dts-perf-base-r2/app/game/modules/roguelike/{event.ts,battle-nav.ts,status.ts,pool.ts,sky.ts,grid_zone.ts,grid-nav.ts,logic.ts,hidden-zone.ts,sarkaz-rules.ts}`；`D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py:1481-1504`；`D:/develop/ref/OpenBachelorS/.../bp_rlv2.py`。
- 内容包：`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json` 的 `details.rogue_4.choices.choice_ro4_nportal4_3`、`modules.rogue_5.sky`、`modules.rogue_6.gridZone`。
- 本仓：`crates/dtnext-rules/src/rlv2.rs:210-220/3193-3215/5473-5477/5553-5668/3509/4722/5233`；`crates/dtnext-rules/src/rlv2_map.rs:945/1880`；`crates/dtnext-state/src/lib.rs:234-317`；`crates/dtnext-contract/src/generated.rs:1331/1354/1717`；`contracts/endpoints.json`（/rlv2 19 条）。

### 本次检索命令（可复现）

- 抓包扫描：在 `D:/develop/DoctorateTs/reference/tmp` 下遍历 JSON，匹配 `"zoneReward"` 非空对象；`confirmZoneReward` 走 `request_rlv2/confirmZoneReward` 与 `rlv2/confirmZoneReward` 目录。
- 本仓状态：`grep -rn "zoneReward\|specialZone\|gridZone\|activeZone" crates --include=*.rs`（命中仅契约生成物、rlv2.rs 初始化、rlv2_map.rs 注释）。
- 客户端类：在 `reference/client-src/Assembly-CSharp` 中 `grep -rn "RoguelikeZoneReward\|RoguelikeSpecialZoneLeave\|ROGUELIKE_SPECIAL_ZONE_LEAVE" `。
- 参考实现：在 `D:/develop/dts-perf-base-r2/app/game/modules/roguelike` 中 `grep -rn "zoneReward\|specialZoneLeave\|checkZoneEnd\|enterPortalZone\|sky.leave" `。

## 10. 未解问题（需要真机/更多抓包）

1. `specialZone/leave` 的精确 delta（尤其是否带 `deleted`）与重复调用行为。
2. 官方区域奖励的池、数量、itemType 选择规则；是否与层难度/主题/隐藏层有关。
3. sky 区内的移动是否复用 `/rlv2/moveTo`、请求 `to` 坐标如何映射到 sky 节点 id。
4. gridZone portal 在官方 wire 中的表示，以及官方客户端如何从 `GridMapData` 判定当前在黑潭。
5. `confirmZoneReward` 在同一 key 已消费后再次调用是否 400/幂等。
6. 真实官服档中 `current.player` 为空字典字段（zoneReward/traderReturn）是否被省略（影响本仓初始化与 syncData 字节）。
