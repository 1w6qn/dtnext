# rlv2 战斗闭环只读取证（moveAndBattleStart / battleFinish / chooseBattleReward / finishBattleReward）

## 2026-12-12 战斗经验和战损

水月与萨卡兹按关卡 ID 取基础经验，[水月与深蓝之树](https://prts.wiki/w/水月与深蓝之树)和[无终奇语 r457243](https://prts.wiki/w/无终奇语?oldid=457243)的「作战指挥经验值及源石锭数量」为依据。内容包的 `PlayerLevelTable.Exp` 只用于升级。水月四个认知塑造节点分别乘 1.1，最后向下取整。官服 `battleFinish_response116/128/142` 的基础经验为 10、10、12，获得 14、14、17。萨卡兹将历史重构与本场灵感相加，再与藏品倍率相乘。缺少萨卡兹官服样本，`ro4_e_t_5` 和 `ro4_e_t_8` 暂沿用普通版本，表中未列经验的终局关按 0 处理。

萨米 `battleFinish_res_1957/1995/2029` 的连续完美值为 13、0、1。1995 的 `earn` 中护盾减 5、生命减 1、伤害为 1。仅损失护盾仍符合[完美作战条件](https://prts.wiki/w/集成战略?oldid=448680)。`property.conPerfectBattle` 只计连续次数，`record.cntPerfectBattle` 取本局累计值。

> **当前对照（2026-12-09）**：以下切片所称 `moveTo`、商店与 `gameSettle` 未接是历史状态；当前端点已在[契约](../../contracts/endpoints/roguelike.json)登记，战斗奖励与主题覆盖分开验。[复核索引](../roadmap.md#文档未接项复核)。

> 任务：task-124（只读调研）。唯一写文件：本文件；临时脚本/摘录在 tmp/rlv2combat。
> 取证日期：2026-11-13。范围：官方真实客户端抓包、客户端 Il2Cpp dump、DoctorateTs 参考实现、内容包 roguelike_topic_table、本仓现有 Rust。
> 证据分级：**读码**=本仓/参考实现源码；**抓包**=D:/develop/DoctorateTs/reference/tmp 下原始请求/响应；**内容包**=data/excel/roguelike_topic_table.json；**推断**=由前三者外推、未逐值验证。
> 本文只写事实与实现建议，不改产品代码、契约或其它 docs。

> **实施状态（第一百七十七切片）**：本文件 §2.1/§2.2 已实现——`moveAndBattleStart`（`to` 权威、目标节点补 `stage`+`fts`、前插 `BATTLE`、事件创建计数器落 `dnExt["rlv2","eventSeq"]`）与 `battleFinish`（AES 战报判定、`completeState>=2` 为胜、`BATTLE_REWARD`/`GAME_SETTLE` 分支、`PlayerLevelTable` 升级与三星经验），WAL op=220/221，探针 `tmp/s179/probe.mjs` 90 断言全绿。
> 已实现但判 WEAK：`rewards[]` 只有空骨架（§2.4 的奖励组生成仍未做）、`earn.damage/hp/shield` 恒 0、`GAME_SETTLE.brief/record` 空、`diceRoll`/`boxInfo` 骨架、胜利后 `map` 展开（§2.5）未做；`stageId`/`squad` 不消费。
> 尚未实现：`chooseBattleReward`/`finishBattleReward`（§2.3-§2.5 即二者 spec）、`moveTo`/SCENE/BATTLE_SHOP（见 `docs/research/rlv2-move-scene.md`）、`gameSettle`。
>
> **实施状态（第一百八十五切片阶段2，2026-11-13）**：§2.2 的结算分支已接网——`battleFinish` 失败/终战压 `GAME_SETTLE`（`detailStr` 由 `build_detail_str` 生成、`popReport=success==1`），`giveUpGame` 对局中放弃同样压结算事件，端点 `/rlv2/gameSettle` 消费（WAL op=230，探针 `tmp/s186/probe.mjs` 108/0）。
>
> **实施状态（第一百七十八切片，2026-11-13）**：§2.3/§2.4 已实现——`chooseBattleReward`（按组/子项消费、`done` 幂等、内容包 `Items.Type` 发奖分发表、招募券前插 RECRUIT）与 `finishBattleReward`（清 BATTLE_REWARD → WAIT_MOVE）。判 WEAK：奖励**生成**（§4 的金币/概率/show 算法）仍未回填，`rewards` 仍为空骨架；`finishBattleReward` 不写 `map`、不处理层终点 2/51 转 PENDING 分支。地图第 2..7 层生成已由第一百八十切片完成（`rlv2_map.rs`，未接线 `moveTo`）。仍未实现：`moveTo`/SCENE/BATTLE_SHOP、`gameSettle`。
> 取证修正：§2.1 的 pending index 经第一百七十七切片用 479 份抓包按 seq 串实——它是**事件创建计数**（`e_0..e_55`）而非消费数，实现必须把它当服务端私有状态持久化，不能按 `pending.len()` 重算。

## §0 结论速览

1. 四个路由的成功响应都只回 playerDataDelta；moveAndBattleStart 额外回顶层 battleId，battleFinish/choose/finish 的官方样本顶层没有 result/rewards（抓包 56/56、186/186、51/51）。
2. 响应 delta 的过滤口径：move 只回 rlv2；battleFinish 回 rlv2+mission，current 以 player/record/buff 为底，部分样本带 module/inventory/map；choose 回 player/record，按奖励类型带 inventory/module/buff/map；finish 48/51 回 player/record/buff/map，个别带 inventory/module。
3. moveAndBattleStart 的 to 是权威输入：服务端按 to 移动、取目标 map 节点的 stage 作为实际 stageId，并在响应里给该节点补 fts=开战时刻；请求里的 stageId 与 squad 在参考实现中完全未消费（读码，抓包只证明客户端确实发了它们）。
4. battleFinish 的 data 是权威战报（AES 加密、需 loginTime），completeState=2/3 为胜利，1 为失败；请求里的 battleData.stats 明文恒空，battleLog 只是 base64+ZIP 的 Journal，metadata 只有 gameResult/击杀等，不能替代 completeState（抓包+读码）。
5. 胜利后 battleFinish 的响应把 BATTLE_REWARD pending 放进 current.player.pending；exp/population 在 battleFinish 内即时入账，choose 阶段不再发经验；battleFinish 不写 map（抓包 res1067）。
6. chooseBattleReward 的 index 选奖励组、sub 选组内子项；每组恰好 choose 一次（29 场完整链 110 组=110 次）；只把该组 done 置 1，并按 items 实时发奖；招募券例外：只入券库存，另生成 RECRUIT pending（抓包+参考读码）。
7. finishBattleReward 请求恒 {}，语义是「清 BATTLE_REWARD、展开/更新 map 节点，然后走 zone 结束逻辑」：49/51 回 WAIT_MOVE/pending=[]，2/51 立刻进入下一个 PENDING（DICE/PREDICT）；不重复发经验，抓包样本未见重写已有 fts。
8. 内容包**没有战斗奖励表**：stages 无奖励列表，detail 只有 playerLevelTable/gameConst/items/relics/recruitTickets 等；奖励组数量、金币公式、藏品/招募券概率、show 值都不在内容包，只能按参考实现+抓包常量反推（内容包取证）。
9. 失败/最终战走 GAME_SETTLE pending：失败样本 success:0，最终战 success:1 且带完整 result.brief/record；battleFinish 响应仍是 delta，无顶层结算字段。
10. 本仓只实现了 rlv2 开局链（createGame/chooseInitialRelic/chooseInitialRecruitSet/giveUpGame/finishEvent/confirmPredict）；四路由在 rules、shard、contract、endpoints 中均缺席，契约里 battleFinish 的 type-map 还误套了 CrisisV2 类型。
11. 可复用普通战斗的 AES 解密（tower.rs decrypt_battle_data）与 battleId 校验思路；不可直接复用 battle.rs 的 battle_finish（依赖 pendingBattle/stage_table/掉落）。
12. 风险等级：wire/状态机/解密=强证据；奖励组生成=弱证据（TS 单源）；show/失败边界/部分主题=未验证。建议分 2 切片落地（见 §7）。

## §1 时序与状态机

### 1.1 客户端状态枚举

抓包/读码：dump.cs:143064 PlayerRoguelikePlayerState：NONE=0、INIT=1、PENDING=2、WAIT_MOVE=3。响应及存档里的 player.state 是字符串（StringEnumConverter）。

| 状态 | 含义 | 进入方式 |
| --- | --- | --- |
| INIT | 开局初始事件阶段 | createGame 后，初始 pending 未消费完 |
| PENDING | 有一个需要客户端处理的 pending | moveAndBattleStart、battleFinish、choose 产生 RECRUIT 等 |
| WAIT_MOVE | 可继续移动 | finishEvent、finishBattleReward 清空 pending 后 |

### 1.2 完整时序（以 ro2_n_1_3 首战为例）

```text
WAIT_MOVE
  --POST moveAndBattleStart {to:(0,0), stageId, squad}-->
PENDING (pending[0]=BATTLE, battleId 顶层返回, map 目标节点写 fts/stage)
  --POST battleFinish {battleLog, data, battleData}-->
PENDING (pending[0]=BATTLE_REWARD; property.exp/level/population 已更新)
  --POST chooseBattleReward {index:0,sub:0}-->  (每组一次，可能插 RECRUIT pending)
  --POST chooseBattleReward {index:1,sub:0}-->
  --POST finishBattleReward {}-->
WAIT_MOVE (pending=[]，map 展开/补 stage)
```

- 抓包链 A：req115 move→res114；req117 battleFinish→res116；req119/res118、req121/res120；req125 finish→res124。
- 失败分支：battleFinish 直接生成 GAME_SETTLE(success:0)，无 BATTLE_REWARD；没有 choose/finish。
- 最终战：battleFinish 生成 GAME_SETTLE(success:1)，结算数据在 pending.content.result（brief+record），响应仍是 delta。

### 1.3 逐路由状态迁移表

| 路由 | 前置 state/pending | 成功后 state/pending | 关键副作用 |
| --- | --- | --- | --- |
| moveAndBattleStart | WAIT_MOVE | PENDING, pending 前插 BATTLE | cursor=to、trace 追加、目标节点 fts、battleId |
| battleFinish（胜） | PENDING，pending[0]=BATTLE | PENDING, pending[0]=BATTLE_REWARD | exp/level/population/maxHp、record、module、mission |
| battleFinish（败/终战） | PENDING，BATTLE | PENDING, pending[0]=GAME_SETTLE | 写 result.brief/record，无战斗奖励 |
| chooseBattleReward | PENDING，pending[0]=BATTLE_REWARD | 不变（PENDING），仅该组 done=1 | 发该 sub 的 items；招募券→RECRUIT pending |
| finishBattleReward | PENDING，pending[0]=BATTLE_REWARD（通常全部 done） | 49/51 WAIT_MOVE, pending=[]；2/51 清 BATTLE_REWARD 后立即 PENDING（DICE/PREDICT） | map 展开/更新，不重写 fts |

边界（抓包未覆盖，需实现时防御）：
- 非 WAIT_MOVE 调 move、非 PENDING/BATTLE 调 battleFinish、无 BATTLE_REWARD 调 choose/finish：官方样本没有；参考实现多为静默 no-op/异常。建议本仓按「非法状态→原样 202 空 delta」处理，避免破坏状态（推断）。
- choose 的组未全部 done 时 finish：抓包中 finish 只出现在全部 choose 完成后；参考 reward.ts:37-43 不校验 done 数，直接 takePending。建议实现时也按「finish 无条件清当前 pending」保持宽容（推断）。

### 1.4 地图时序

- moveAndBattleStart 响应：目标节点补 stage（真实 stageId）与 fts=开战时刻。样本 res1065 node0：{"index":"0","pos":{"x":0,"y":0},"next":[{"x":1,"y":0}],"type":1,"visibility":0,"stage":"ro3_n_1_2","fts":1689739198}。
- battleFinish 响应：不带 map（res1067）。
- finishBattleReward 响应：带 map；已有节点 fts 保持 1689739198 不变，后续节点展开/补 stage（res1077：node100 补 "ro3_e_1_3"；node200 type256→1、node201 type256→32）。
- 参考实现把 node.fts=now 放在 battleFinish（logic.ts:468-491），与官服抓包相反；实现应以抓包为准（move 写 fts）。

## §2 逐路由 wire 规格

### 2.1 POST /rlv2/moveAndBattleStart

请求（抓包 request115，573B；客户端类 dump.cs:131517 RoguelikeStartBattleRequest）：

```json
{
  "to": { "x": 0, "y": 0 },
  "stageId": "ro2_n_1_3",
  "squad": {
    "squadId": null,
    "name": null,
    "slots": [
      { "charInstId": 1, "skillIndex": 0, "currentEquip": null },
      { "charInstId": 3, "skillIndex": 0, "currentEquip": null },
      { "charInstId": 2, "skillIndex": 0, "currentEquip": null }
    ]
  }
}
```

- 字段：to（RoguelikeNodePosition {x:int,y:int}）、stageId（string）、squad（CommonStartBattleRequest.SquadModel；slots 3-7 人，部分 slot 带 currentTmpl/tmpl）。
- 56 个请求的 stageId 覆盖 ro2_n_1_3/ro2_n_1_4/ro2_e_1_3/ro2_n_3_1/.../ro2_b_8；to 绝大多数是节点 pos。

响应（抓包 response114，69,374B；top keys 恒 battleId+playerDataDelta）：

```json
{
  "battleId": "1b803980-20bd-11ee-ae17-1ff0ce3519a2",
  "playerDataDelta": {
    "modified": {
      "rlv2": {
        "current": {
          "player": {
            "state": "PENDING",
            "property": { "exp": 0, "level": 1, "maxLevel": 11, "hp": {"current":7,"max":7}, "gold": 21, "shield": 0, "capacity": 7, "population": {"cost":6,"max":6}, "conPerfectBattle": 0 },
            "cursor": { "zone": 1, "position": { "x": 0, "y": 0 } },
            "trace": [ { "zone": 1, "position": { "x": 0, "y": 0 } } ],
            "pending": [ {"index":"e_6","type":"BATTLE","content":{"battle":{"state":1,"chestCnt":0,"goldTrapCnt":0,"diceRoll":[2],"boxInfo":{"trap_066_rarebox":1},"tmpChar":[],"sanity":70,"unKeepBuff":[]}}} ]
          },
          "map": { "zones": { "1": { "id": "...", "index": 1, "nodes": { "0": { "index":"0","pos":{"x":0,"y":0},"next":[{"x":1,"y":0},{"x":1,"y":1}],"type":1,"stage":"ro2_n_1_3","fts":1689170707 } } } } },
          "record": { "brief": null },
          "buff": { "tmpHP": 0, "capsule": null, "squadBuff": [] }
        }
      }
    },
    "deleted": {}
  }
}
```

- 响应 delta 裁剪不固定：current keys 统计 buff,map,player,record 49、player,record 1、buff,inventory,map,player,record 1、buff,map,module,player,record 3、player 2。实现建议回 CORE_MAP（player/record/buff/map）。
- battleId 是顶层字段，同时应写入内部战斗快照供 battleFinish 校验；参考实现未校验 battleId（读码），官服是否校验未知（未验证）。
- 服务端权威性：to 决定节点与 stage；请求 stageId 若与节点 stage 不一致，官方行为未知；参考实现直接忽略请求 stageId。建议本仓以节点 stage 为准、忽略 stageId/squad，仅在无节点/无 stage 时报错（推断）。
- pending BATTLE 的 content.battle 最小集：state/chestCnt/goldTrapCnt/diceRoll/boxInfo/tmpChar/sanity/unKeepBuff；其中 state 在开战样本为 1。
- 该响应在开战瞬间写 fts；fts 是 Unix 秒，样本 1689170707（与 loginTime 1689170585 同会话）。

### 2.2 POST /rlv2/battleFinish

请求（56 个，keys 固定 battleLog+data+battleData；客户端类 dump.cs:131531）：

```json
{
  "battleLog": "<base64 ZIP，992-1528B>",
  "data": "<hex，8256-20544B>",
  "battleData": { "stats": {}, "isCheat": "<base64>", "completeTime": 128 },
  "rlv2Data": { "battleSnapshot": "..." }
}
```

- battleData 明文 stats 恒空（56/56）；isCheat/completeTime 存在但不参与判定（参考/官服均未用）。
- rlv2Data 可选，抓包中常为空/省略；RoguelikeOutput 只有 battleSnapshot。
- data 解密：AES-128-CBC/Pkcs7，key=md5("pM6Umv*^hVQuB6t&"+loginTime)，hex 末 16 字节是 IV；loginTime 取 player.pushFlags.status（tower.rs:1322 decrypt_battle_data，可直接复用）。
- 解密后 report 顶层 keys：battleId, interrupt, giveUp, percent, completeState, killCnt, validKillCnt, battleData, platform；battleData.stats 的键：killedEnemiesCnt/unnatrualRecoveredCost/charStats/enemyStats/skillTrigStats/charAdvancedStats/enemyAdvancedStats/runeAdvancedStats/rlBuffAdvancedStats/extraBattleInfo。
- 已解密 26/56：25 个 completeState=3，req143=2；killCnt 15-111。其余 30 个缺对应会话 loginTime（见 §6）。

响应（抓包 response116，6014B；top keys 仅 playerDataDelta）：

```json
{
  "playerDataDelta": {
    "modified": {
      "rlv2": {
        "current": {
          "player": {
            "state": "PENDING",
            "property": { "exp": 4, "level": 2, "maxLevel": 11, "hp": {"current":7,"max":7}, "gold": 21, "shield": 0, "capacity": 7, "population": {"cost":6,"max":10}, "conPerfectBattle": 1 },
            "pending": [
              { "index": "e_7", "type": "BATTLE_REWARD", "content": { "battleReward": {
                "earn": { "damage":0, "hp":0, "shield":0, "exp":14, "populationMax":4, "squadCapacity":0, "maxHpUp":0 },
                "rewards": [
                  { "index": 0, "items": [ {"sub":0,"id":"rogue_2_gold","count":2} ], "done": 0 },
                  { "index": 1, "items": [ {"sub":0,"id":"rogue_2_recruit_ticket_support","count":1} ], "done": 0 }
                ],
                "show": "1"
              } } }
            ]
          },
          "record": { "brief": null },
          "module": { "san": {"sanity":70}, "dice": {"id":"rogue_2_dice_5","count":3} }
        }
      },
      "mission": { "...": "任务进度 delta，与普通战斗共用" }
    },
    "deleted": {}
  }
}
```

- 胜负：completeState>=2 为胜利（2=通关非完美，3=三星）；1=失败。抓包中 completeState=2 的 res142 仍有 3 组 BATTLE_REWARD，earn 含 damage:3/hp:-3/maxHpUp:1，conPerfectBattle 不增加；3 时 conPerfectBattle+1。
- 等级/经验（三条链实测）：earn.exp 加到 property.exp；达到 playerLevelTable[下一级].exp 则升级并扣阈值（level1 需 10，earn14→level2 exp4；level2 需 24，earn14→仍 level2 exp18；ro3 level1 需 10，earn13→level2 exp3）。升级时 population.max += 新级 populationUp（+4），maxHp 可用 earn.maxHpUp，squadCapacity 用 earn.squadCapacityUp；earn 是实际变更摘要（populationMax=4/0）。
- 失败：res2045/2123/2231/2401（对应 req2046/2124/2232/2402）pending 直接 GAME_SETTLE(success:0)，无 BATTLE_REWARD/map/inventory；req2232 是 ro3_ev_8，remainingLifePoint=2 却 success0，原因未明。
- 最终战：res702 pending e_109 GAME_SETTLE(success:1)，content={success:1,result:{brief:{level:10,over:true,success:1,ending:"ro2_ending_1",theme:"rogue_2",mode:"CHALLENGE",predefined:"rogue_2_challenge_07",band:"rogue_2_band_14",startTs:1689171873,endTs:1689175681,endZoneId:"zone_7",endProperty:{"hp":14,"gold":57,"populationCost":66,"populationMax":72,"san":100},innerMission:true,innerMissionProcess:[33,15],modeGrade:0},record:{...}},detailStr:...,popReport:...}；record 含 cntZone/cntBattleNormal/cntBattleElite/cntBattleBoss/cntArrivedNode/cntRecruitChar/cntKillEnemy/cntPerfectBattle 等统计及 relicList/capsuleList/zones/nodeMission。
- battleLog 结论：base64+ZIP，member 只有 default_entry，journal.metadata 固定 10 键（standardPlayTime/gameResult/saveTime/remainingCost/remainingLifePoint/killedEnemiesCnt/missedEnemiesCnt/levelId/stageId/validKilledEnemiesCnt）；gameResult 直方图 52×1、3×2、1×0；=2 的 3 个样本均失败。metadata 无 completeState/星级，不能作为判定权威；只能做审计/反作弊辅助。

### 2.3 POST /rlv2/chooseBattleReward

请求（186 个，body 只有 index/sub；dump.cs:131208 RoguelikeSelectRewardRequest）：

```json
{ "index": 0, "sub": 0 }
```

- index 直方图 {0:51,1:51,2:43,3:25,4:14,5:2}；sub {0:170,1:15,2:1}；早期 body 32B、后期 22B。
- 33 个 BATTLE_REWARD 响应共 110 组：1/2/3 项组分别 87/22/1；items 134 个，sub 0/1/2=110/23/1；item count 1/2/3/4/5/6=97/20/9/6/1/1。
- 29 场可完整配对：110 组对 110 次 choose，每组恰好一次；items 数 134 不等于 choose 数 ⇒ index 选组、sub 选组内子项，同组只发被选 sub 的那一项。

响应（抓包 response118/120，仅 playerDataDelta；示例为 index0 后）：

```json
{
  "playerDataDelta": {
    "modified": {
      "rlv2": {
        "current": {
          "player": {
            "state": "PENDING",
            "property": { "gold": 23, "...": "..." },
            "pending": [
              { "index": "e_7", "type": "BATTLE_REWARD", "content": { "battleReward": {
                "earn": { "damage":0, "hp":0, "shield":0, "exp":14, "populationMax":4, "squadCapacity":0, "maxHpUp":0 },
                "rewards": [
                  { "index":0, "items":[{"sub":0,"id":"rogue_2_gold","count":2}], "done":1 },
                  { "index":1, "items":[{"sub":0,"id":"rogue_2_recruit_ticket_support","count":1}], "done":0 }
                ],
                "show": "1"
              } } }
            ]
          }
        }
      }
    },
    "deleted": {}
  }
}
```

- 奖励组字段：顶层 earn/rewards/show 29/29，state 26/29（恒 0）；组字段 done,index,items 101 组，另有 9 组带 exDrop（值 1，均在金币/金锭组；exDropSrc 抓包从未出现）；item 字段 sub/id/count 134 个，另 1 例 _actual_id（客户端内部字段）。
- show 值 1/2/3/4/5/6/7/10/11/12/13/14；同一场固定，但和组数无对应（5 组 show=1、2 组 show=1、3 组 show=2/3）；参考实现硬编码 "2"；语义未验证，只可原样回填。
- 招募券：抓包 res120（index1）inventory 有变化且新增 pending e_8 RECRUIT{recruit:{ticket:"t_4"}}；参考 reward.ts:11-35 招募券走 rlv2:recruit:gain 只入券库存，不自动发 RECRUIT（与抓包不同）。实现应以抓包为准：券入库存 + 生成 RECRUIT pending。
- choose 只把目标组 done 置 1；不改 reward index；可重复调用已 done 组应为 no-op（推断，样本无）。

### 2.4 POST /rlv2/finishBattleReward

请求（51 个，body 恒 {}，2B；schema 空对象）：

```json
{}
```

响应（response124，7,602B；仅 playerDataDelta）：

```json
{
  "playerDataDelta": {
    "modified": {
      "rlv2": {
        "current": {
          "player": { "state": "WAIT_MOVE", "pending": [] },
          "record": { "brief": null },
          "buff": { "tmpHP": 0, "capsule": null, "squadBuff": [] },
          "map": { "zones": { "1": { "nodes": {
            "0": { "index":"0","pos":{"x":0,"y":0},"next":[{"x":1,"y":0},{"x":1,"y":1}],"type":1,"stage":"ro2_n_1_3","fts":1689170707 },
            "100": { "index":"100","pos":{"x":1,"y":0},"next":[{"x":2,"y":0}],"type":1,"stage":"ro2_n_1_4" },
            "101": { "index":"101","pos":{"x":1,"y":1},"next":[{"x":2,"y":0}],"type":32 }
          } } } } }
        }
      }
    },
    "deleted": {}
  }
}
```

- 语义：清当前 pending（样本中 finish 时 BATTLE_REWARD 已全部 done；choose 期间插入的 RECRUIT 通常已由 recruitChar 消费）、state=WAIT_MOVE、展开/更新 map；不重复发经验、不重写已有节点 fts。
- 49/51 样本 state=WAIT_MOVE、pending=[]；另 2 例（response492 为 DICE、res_1911 为 PREDICT，均在 zone4 结束触发）清 BATTLE_REWARD 后立即进入 PENDING。delta 节：48 例 player/record/buff/map，1 例另带 inventory，2 例另带 module。响应体积 1879-223206B，大响应主要是 map 展开。

## §3 pending 事件形状

### 3.1 类型全集

客户端 dump.cs:143124 PlayerRoguelikePlayerEventType（JSON 是字符串枚举）：
NONE=-1、GAME_INIT_MODE_RELIC=0、GAME_INIT_TEAM=1、GAME_INIT_RELIC=2、GAME_INIT_GIFT=3、GAME_INIT_SUPPORT=4、GAME_INIT_SUPPORT_MULTI=5、GAME_INIT_RECRUIT_SET=6、GAME_INIT_RECRUIT=7、GAME_INIT_EXPLORE_TOOL=8、GAME_INIT_END=9、RECRUIT=10、BATTLE=11、BATTLE_REWARD=12、SCENE=13、SHOP=14、GAME_SETTLE=15、DICE=16、SACRIFICE=17、EXPEDITION=18、BATTLE_SHOP=19、PREDICT=20、ALCHEMY=21、ALCHEMY_REWARD=22、CHANGE_COPPER=23、DRAW_COPPER=24、USE_STASHED_TICKET=25、GILD_COPPER=26。

抓包实际出现 14 类（787 个响应、803 次 pending）：RECRUIT 98、GAME_INIT_RECRUIT 95、BATTLE_SHOP 72、BATTLE_REWARD 293、GAME_SETTLE 6、DICE 19、GAME_INIT_RECRUIT_SET 26、GAME_INIT_SUPPORT 9、GAME_INIT_MODE_RELIC 2、GAME_INIT_RELIC 12、SCENE 95、PREDICT 15、BATTLE 59、EXPEDITION 2。

### 3.2 战斗闭环相关形状

```jsonc
// BATTLE（move 响应；最小 state，正常还含 chestCnt/goldTrapCnt/diceRoll/boxInfo/tmpChar/sanity/unKeepBuff）
{"index":"e_32","type":"BATTLE","content":{"battle":{"state":0}}}

// BATTLE_REWARD（battleFinish/choose 响应；抓包 res116 完整样本）
{"index":"e_7","type":"BATTLE_REWARD","content":{"battleReward":{
  "earn":{"damage":0,"hp":0,"shield":0,"exp":14,"populationMax":4,"squadCapacity":0,"maxHpUp":0},
  "rewards":[{"index":0,"items":[{"sub":0,"id":"rogue_2_gold","count":2}],"done":0}],
  "show":"1"
}}}

// RECRUIT（choose 选择招募券后插入）
{"index":"e_8","type":"RECRUIT","content":{"recruit":{"ticket":"t_4"}}}

// GAME_SETTLE（失败/最终战；content 可只保留最小键）
{"index":"e_109","type":"GAME_SETTLE","content":{"success":1,"result":{"brief":{},"record":{}},"detailStr":{},"popReport":{}}}
```

### 3.3 其它 pending 的最小 content 字段

- SCENE：{"scene":{"id":string,"choices":[...],"choiceAdditional"?}}；抓包字段 choices 承载选项。
- BATTLE_SHOP：{"battleShop":{"bank":{"open","canPut","canWithdraw","withdraw","cost"},"id","goods":[{"index","itemId","count","priceId","priceCount","origCost","displayPriceChg","_retainDiscount"}],"canBattle","hasBoss","refreshCnt","showRefresh","withdrawMethod","refreshMethod","_done"}}。
- DICE：{"dice":{"result":{"diceRoll","diceEventId","diceRuleGroupId"},"rerollCount","_isSancheck","_done","_history"}}。
- PREDICT：{"predict":{}}。
- EXPEDITION：{"expedition":{"_originEventIndex","_choiceId"}}。
- GAME_INIT_RELIC：{"initRelic":{"step":[2,5],"items":{"0":{"id","count"}}}}。
- GAME_INIT_RECRUIT：{"initRecruit":{"step","tickets","showChar","team"}}。
- GAME_INIT_RECRUIT_SET：{"initRecruitSet":{"step","option":[...]}}。
- GAME_INIT_MODE_RELIC：{"initModeRelic":{"step","items":[...]}}。
- GAME_INIT_SUPPORT：{"initSupport":{"step","scene"}}。
- 通用：index 是 "e_<n>" 字符串，同响应里新事件排在前（例 [RECRUIT e_8, BATTLE_REWARD e_7]）；pending 数组顺序即客户端处理顺序。

## §4 内容包与奖励口径

### 4.1 内容包事实

文件：D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json（11,395,549B）。details.rogue_2 顶层键：updates/enrolls/milestones/milestoneUpdates/grandPrizes/monthMission/monthSquad/challenges/difficulties/bankRewards/archiveComp/archiveUnlockCond/detailConst/init/stages/zones/variation/traps/recruitTickets/upgradeTickets/customTickets/stashableTickets/relics/relicParams/recruitGrps/choices/choiceScenes/nodeTypeData/subTypeData/variationData/fusionData/charBuffData/squadBuffData/taskData/gameConst/shopDialogData/capsuleDict/endings/failEndings/battleSummeryDescriptions/battleLoadingTips/items/bandRef/endingDetailList/endingRelicDetailList/treasures/difficultyUpgradeRelicGroups/styles/styleConfig/exploreTools/rollNodeData/relicTipsData/legacyItems/activity。

- 没有战斗奖励表：reward 相关只有 bankRewards（银行解锁，非战斗）、detailConst.playerLevelTable（升级）、nodeTypeData（名称/描述）、gameConst、items、battleSummeryDescriptions/battleLoadingTips；stages 条目无奖励列表。
- stages 条目示例 ro2_n_1_1：id/linkedStageId/levelId/levelReplaceIds/code/name/loadingPicId/description/eliteDesc/isBoss/isElite/difficulty/capsulePool/capsuleProb/vutresProb/boxProb[0.15,0.15]/specialNodeId/redCapsulePool/redCapsuleProb；只提供关卡与箱子概率，不给奖励。
- 规模：rogue_2 stages 97/items 366/relics 294；rogue_3 stages 99/items 486/relics 380。
- playerLevelTable（rogue_2）：1{exp0,popUp0,squad0,battleChar0,maxHp0}，2{10,4,0,0,0}，3{24,4,0,0,1}，4{36,5,0,0,0}，5{40,6,0,0,0}，6{55,6,1,0,1}，7{65,6,0,0,0}，8{70,7,0,0,0}，9{75,8,1,0,1}，10{80,8,1,0,1}，11{80,15,2,0,5}。按「下一级 exp」解释与抓包链一致。
- gameConst 关键：goldItemId rogue_2_gold、hpItemId rogue_2_hp、populationItemId rogue_2_population、squadCapacityItemId rogue_2_squad_capacity、expItemId rogue_2_exp、maxHpItemId rogue_2_hpmax、shieldItemId rogue_2_shield、keyItemId rogue_2_key、bankCostId rogue_2_key、bossIds 14 个、mimicEnemyIds 4 个、goldChestTrapId trap_051_vultres、normBoxTrapId trap_065_normbox、rareBoxTrapId trap_066_rarebox、badBoxTrapId trap_068_badbox、chestKeyCnt 1、itemDropTagDict {"1":"无主的财富"}、unlockRouteItemId rogue_2_key/count1、gpScoreRatio 200；无战斗金币/掉落概率字段。
- recruitTickets 20+ 条（pioneer/warrior/tank/sniper/caster/support/medic/special 及 _sp/_vip），字段 profession/rarity/professionList/rarityList/extraEliteNum/extraFreeRarity/extraCharIds；items 只是元数据（rogue_2_gold {type:GOLD,rarity:0}、rogue_2_recruit_ticket_caster {type:RECRUIT_TICKET,rarity:"NORMAL"}）；relics/relicParams 无掉落权重/奖励组。

### 4.2 奖励组生成（参考实现单源，弱证据）

参考 D:/develop/DoctorateTs/app/game/modules/roguelike/battle.ts:664-1230：
- index0 金币：基础 5-14，按击杀 min(14+floor(killed/10)*5,30)，可能再乘 buff；宝箱组 index 由 gameConst.itemDropTagDict 反查；主题专属碎片/藏品/招募券/通宝/废品/图腾等。
- 组结构 {index,items:[{sub,id,count}],done:0}；最后 :1220-1229 生成 BATTLE_REWARD {earn,rewards,show:"2",state:0,isPerfect}。
- 参考的 show 硬编码 "2"；抓包值 1/2/3/.../14，说明至少 show 不是内容包或固定值，来源未知。
- 参考 reward.ts:11-35 的 choose 语义与抓包基本一致，但招募券处理不同（参考不插 RECRUIT）；finish（:37-43）清 pending/state=WAIT_MOVE，不重复发经验。

### 4.3 可数据驱动 vs 不可实现

可直接从内容包/抓包确定的：
- 节点 stage 从 map 节点 stage 取（不是请求 stageId）；stage 存在性与 levelId 来自 details[theme].stages。
- 升级阈值/populationUp/maxHpUp 用 playerLevelTable；物品 id 合法性可用 items/relics/recruitTickets 校验。
- 结算 record 的统计项来自本局累计（需要 move/battle/choose 过程中维护）。

不可从内容包完整实现的（需按参考实现/抓包常量推断，标 WEAK）：
- 奖励组数量、每组 item 数量与 id、金币公式、宝箱组映射、藏品/招募券出现概率、show 值。
- 失败/终战触发条件（completeState 与最终战判定）：抓包可见 completeState 与 pending 类型，但「何时进入 GAME_SETTLE 而非 BATTLE_REWARD」只能按参考/样本推断（boss 胜利或失败）。
- 因此若严格只允许内容包驱动，则本闭环「不可完整实现」；本仓实现必须接受参考实现常量并明确标注 WEAK（与既有 rlv2 开局链一致的取证策略）。

## §5 与现有代码的接入点

### 5.1 rules 层

- crates/dtnext-rules-rlv2/src/rlv2.rs：create_game:85、choose_initial_relic:288、choose_initial_recruit_set:415、give_up_game:520、finish_event:550、confirm_predict:622、pending_event:1517、current_theme:1526；无 move/battle/choose/finish 逻辑。
- crates/dtnext-rules-rlv2/src/rlv2_map.rs：generate_zone:95（仅 zone==1）；grid_rogue2:389、grid_rogue3:441；节点字段 index/pos/next/type/stage?/visibility?/zone_end?，不写 fts。四路由需要补「按 to 移动/取节点 stage/写 fts」与「finish 后展开节点」。
- crates/dtnext-rules/src/combat/battle.rs：battle_start:1188、battle_start_checked:1202、battle_start_replay:1352、report_fields:1421、battle_finish:1463、battle_finish_replay:1819。battle_finish 依赖 ext_get ["battle",PENDING_BATTLE]、stage_table/dungeon、ap/演习/掉落，不能直接用于 rlv2；:1487 的解密调用与 :1490 的 battleId 校验可借鉴。
- crates/dtnext-rules/src/game_modes/tower.rs：login_time_of:1317、decrypt_battle_data:1322（pub(crate)；需要时可提 pub 或复制）。复用它可避免重复实现 AES key/IV 逻辑。
- 状态存储：rlv2 current 在 player 对象内（与开局链一致）；战斗快照可放 dnExt（[rlv2,battle] 等），随 WAL/快照持久；battleId/开战 ts 必须与 WAL 重放一致，不能在重放时重新取 now。

### 5.2 shard/net/contract

- crates/dtnext-shard/src/lib.rs：现有 rlv2 请求变体 Rlv2CreateGame:1979、ChooseInitialRelic:1990、ChooseInitialRecruitSet:1997、GiveUpGame:2004、FinishEvent:2010、ConfirmPredict:2016；dispatch :4519/:4540/:4549/:4558/:4562/:4566；worker :11825/:11872/:11894/:11921/:11948/:11969；WAL op persist.rs:1222-1232 =214..219；replay :12433/:12475/:12497/:12519/:12529/:12542。四路由需新增变体、dispatch、worker、WAL op（建议 220-223）与 replay。
- crates/dtnext-contract/src/generated.rs：ServiceCode ROGUELIKE_BATTLE_FINISH:1279、SELECT_REWARD:1280、FINISH_REWARD:1290、BATTLE_START:1294 均 implemented:false；TypeMapping :1665 的 battleFinish 误套 CrisisV2BattleFinishRequest/Response（suffix 匹配），move/choose/finish 为 None/Plain；无四路由 response body builder（现有 rlv2_create_game_body:9148、rlv2_finish_event_body:9156）。
- contracts/endpoints.json 只有 6 条 rlv2（createGame/giveUpGame/confirmPredict/chooseInitialRelic/chooseInitialRecruitSet/finishEvent），四路由完全缺席。实现时要补 endpoints/type-map/overrides + generated body + shard WAL，且 4 条 ServiceCode 的 implemented 状态需要与契约生成器同步。
- 客户端 dump：RoguelikeStartBattleRequest:131517、RoguelikeFinishBattleRequest:131531（CommonFinishBattleRequest,IFinishBattleWithLog）、CommonFinishBattleRequest:128090、BattleDataInRequest:128023、RoguelikeFinishBattleResponse:131547、RoguelikeSelectRewardRequest:131208、RoguelikeSelectRewardResponse:131221、RoguelikeOutput:495267、IFinishBattleWithLog:128103。

### 5.3 复用矩阵

| 能力 | 可复用 | 说明 |
| --- | --- | --- |
| data 解密 | 是 | tower.rs decrypt_battle_data 逻辑；注意 loginTime 来源 |
| 战报解析 | 部分 | battle.rs report_fields 可借鉴字段名，但 rlv2 无 pendingBattle/stage_table |
| 状态机 | 否 | rlv2 的 PENDING/WAIT_MOVE/pending 与普通战斗不同 |
| 奖励发放 | 部分 | grant.rs/grant_rewards 可发 item/角色；rlv2 的 BATTLE_REWARD 要先写 pending 再由 choose 发 |
| 契约/响应 | 否 | 需新增四路由 schema/body builder |
| WAL | 模式相同 | 但必须记录 to/stage/fts/battleId/data 摘要，保证幂等 |

## §6 未验证项与风险

1. **剩余 30/56 战报未解密**：缺对应会话 loginTime；需从各会话首个 SyncData 的 pushFlags.status 取，不能跨会话复用。影响：completeState 分布、失败阈值、星级公式的样本覆盖不足。
2. **show 语义未知**：抓包值 1-14、与组数无对应；参考硬编码 "2"。实现只能原样回填/固定值，客户端行为未验证。
3. **失败边界不一致**：req2232（ro3_ev_8）remainingLifePoint=2 却 GAME_SETTLE success0；gameResult=0 与 completeState 的对应关系未建立；建议实现用 data.completeState 判定，battleLog 仅审计。
4. **奖励生成是单源**：只有 DoctorateTs 参考实现，没有内容包表或官服逐组对拍；金币公式、宝箱组、券概率均可能偏差。需要一次真实捕获的「同一局战报→奖励组」逐值对拍后才能升为强证据。
5. **move 的 stageId/squad 校验未知**：参考忽略；若官服会校验 squad 合法性/角色存活，本仓忽略可能导致非法请求通过。建议先忽略并记录 WEAK。
6. **battleId 校验未知**：官服可能校验 battleId 与开战快照；抓包无法证明。实现建议最少校验存在性与同局。
7. **fts 时间源**：官方 fts 是秒级；WAL 重放必须使用记录的 ts，不能用 now；时区/日界无关。
8. **map 展开规则**：finish 后新节点 stage/type/visibility 的生成规则未完全取证（抓包只看到结果）；现有 rlv2_map 只支持 zone1，后续层需要新增。
9. **契约元数据错误**：battleFinish 的 type-map 误套 CrisisV2，move/choose/finish 无 schema；若直接生成会产出错误契约，必须在实现切片先修 type-map/overrides。
10. **未跑端到端 probe**：本文只读取证，没有改代码/起服务；实现后需用真实抓包回放或构造种子验证。

## §7 建议切片拆分（≤2 片）

### 切片 A：move + battleFinish 主链（状态/地图/解密/pending）

范围：
- rules rlv2.rs/rlv2_map.rs：moveAndBattleStart（按 to 移动、取节点 stage、写 fts、插 BATTLE pending、返回 battleId）；battleFinish（解密 data、completeState 判定、exp/level/population、失败 GAME_SETTLE、胜利 BATTLE_REWARD 骨架）。
- tower.rs 解密复用；battleId 快照存 dnExt。
- shard 新增两请求变体 + 两个 WAL op + replay；contract/endpoints/type-map/body builder 同步。
- 验收：抓包链 A/B/C 的 move 响应逐字段对拍（battleId 可新生成）；battleFinish 用已解密样本构造 data，验证 completeState=3/2/1 三条分支、pending 类型、exp/level/population；kill -9 WAL 重放幂等；真实档首同步零差异。
- 风险：奖励组可先返回空/最小骨架，但必须保留 BATTLE_REWARD 结构，否则切片 B 无法接。

### 切片 B：choose + finish + 奖励发放（含契约收尾）

范围：
- chooseBattleReward：index/sub 校验、done 置位、items 发放（grant_rewards/inventory）、招募券→RECRUIT pending；finishBattleReward：清 pending/state=WAIT_MOVE/map 展开。
- 奖励组生成按参考实现常量落地（金币/宝箱/券/藏品），显式标注 WEAK；内容包只用于 id 校验/升级表。
- 契约收尾：4 条 ServiceCode implemented 状态、type-map、endpoints、body builder、WAL op（choose/finish 各一）。
- 验收：抓包链 110 组 choose 的 index/sub/done 语义回放；show 原样回填；29 场完整链 choose 次数=组数；finish 后 state/pending/map 对拍；kill -9；PERF。
- 依赖：切片 A 的 BATTLE_REWARD 骨架与 battleId/快照。

建议顺序：先 A 后 B；A 完成后可独立验收，B 只依赖 A 的 pending 结构。两片都只改 rules/shard/contract 的必要文件，文档与探针分别落 tmp/rlv2combat 与 docs/audit/rlv2.md（由实现切片负责）。

---

### 附：证据文件索引

- 抓包：D:/develop/DoctorateTs/reference/tmp/rlv2_moveAndBattleStart*、rlv2_battleFinish*、rlv2_chooseBattleReward*、rlv2_finishBattleReward*（req/res 与 _req_/_res_ 两套命名）。
- 客户端：D:/develop/DoctorateTs/reference/Arknights_timer/Ark_data/Il2CppDumper_current/dump.cs。
- 参考实现：D:/develop/DoctorateTs/app/game/modules/roguelike/{rlv2.routes.ts,battle-nav.ts,logic.ts,battle.ts,reward.ts,response.ts,rlv2.schema.ts}。
- 内容包：D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json。
- 本仓：crates/dtnext-rules/src/{rlv2.rs,rlv2_map.rs,battle.rs,tower.rs}、crates/dtnext-shard/src/{lib.rs,persist.rs}、crates/dtnext-contract/src/generated.rs、contracts/endpoints.json。
