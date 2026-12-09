# rlv2/gameSettle 结算取证（只读调研）

> **当前对照（2026-12-09）**：旧「尚未接网」已过时。`/rlv2/gameSettle` 已接，并有[放弃→结算→重启读回的实测](https://github.com/1w6qn/dtnext/issues/14#issuecomment-7524527997)。以下切片保留原始条件，不代表所有终局和客户端画面均已验收。

> 范围：<code>POST /rlv2/gameSettle</code> 的 wire、状态机、pending <code>GAME_SETTLE</code> 形状、<code>brief/record/score</code> 字段来源、<code>detailStr</code>、结算奖励与现有 Rust 接入点。
> 证据分级：**[抓包]** 官方 2.7.71 真实客户端响应；**[读码]** 本仓或参考实现源码；**[内容包]** 2.7.71 内容包字段；**[推断]** 由上述证据推导；**[WEAK]** 只有单一来源或样本不足。
> 抓包目录：<code>D:/develop/DoctorateTs/reference/tmp/</code>。本文只读取证，不涉及代码改动。
>
> **实施状态（第一百八十五切片阶段2，2026-11-13）**：已接网——`/rlv2/gameSettle` planned→implemented（契约 327 endpoints / 322 covered，WAL op=230），`giveUpGame`/`battleFinish` 失败与终战均写 `GAME_SETTLE` pending；探针 `tmp/s186/probe.mjs` 108/0（含 kill -9 重放逐字节一致）。残余 WEAK：CHALLENGE 形状单样本、detailStr 未采集字段为空。
>
> **实施状态（第一百八十五切片阶段1）**：规则核心已落地 `crates/dtnext-rules/src/rlv2_settle.rs`（576 行，`game_settle` + `build_detail_str`），6 份官方抓包逐字段对拍 48/0、detailStr `zlib.inflate` 68/0；**尚未接网**（`/rlv2/gameSettle` 契约仍 planned，battleFinish/giveUpGame 写 `GAME_SETTLE` pending 与 WAL/forced delta 属阶段2）。本文 §2 的 `brief/record/score` 来源与 §5 的 `detailStr` 结构已按本文口径实现；HARD scoreFactor、`buff` 常量来源、buff.score 上限与 `zones.steps` 仍为 WEAK（见 `docs/audit/rlv2.md` 细节 15 / R31）。

## 0. 结论速览

1. **gameSettle 是结算收尾路由，不是结算生成点。** 官方响应只有 <code>{game, outer, playerDataDelta}</code>；<code>game.brief</code>、<code>game.record</code> 与 battleFinish/giveUp 压入的 <code>GAME_SETTLE</code> pending 的 <code>result.brief/result.record</code> **逐字段完全相等**（6/6 对样本已脚本核对）。实现必须复用 pending，不能二次生成。[抓包]
2. **pending 形状固定为 4 键**：<code>content={success,result:{brief,record,?buffBankPut},detailStr,popReport}</code>。2.7.71 六份抓包**都没有 buffBankPut**；参考实现有，本仓实现应按参考补并标 WEAK。[抓包][参考实现]
3. **<code>brief</code> 15~16 字段、<code>record</code> 24~26 字段**，字段名与值已从 6 份结算响应逐项整理；score 公式可由样本逐位复算（§5.3）。[抓包]
4. **结算响应不发任何 items/奖励**。6 份响应无 <code>ItemBundle</code>、<code>outer.items</code> 不出现、参考实现 <code>buildSettleResponse</code> 也不输出 items；BP/源流/结局/图鉴只通过 outer 账务与 pending 体现。[抓包][参考实现]
5. **本仓完全没有 /rlv2/gameSettle**：无契约条目、无 net Handler、无 shard 请求变体、无 WAL op、无 response builder；<code>giveUpGame</code> 仍只做八节清空，<code>battle_finish</code> 的 GAME_SETTLE 是空骨架。落地需要跨契约/net/shard/rules 四层，建议拆成 §10 的 A~D。[读码]

## 1. 时序与状态机

### 1.1 正常胜利（非终战）
<code>battleFinish</code>：<code>current.player.state=PENDING</code>，BATTLE pending 被替换成 <code>BATTLE_REWARD</code>（含 earn/rewards/show/state）；**不产生 GAME_SETTLE**。随后 <code>chooseBattleReward</code> → <code>finishBattleReward</code> 回到 <code>WAIT_MOVE</code>。[读码]

### 1.2 失败或终战
<code>battleFinish</code> 判定 <code>final_battle = node.zone_end || node.type &amp; 4</code>（见 <code>crates/dtnext-rules/src/rlv2.rs:1634</code>）；条件为「失败」或「终战」时：

- <code>current.player.state=PENDING</code>；
- BATTLE pending 原位替换为 <code>GAME_SETTLE</code>（见 §4）；
- <code>current.record={brief}</code>（**只写 brief**；完整 record 只放在 pending.result）；
- 响应顶层没有 <code>result</code>，只有 <code>playerDataDelta</code>。

对应样本：终战 <code>rlv2_battleFinish_response702.json</code>（success=1, detailStr 960B, popReport=true）；失败 <code>res_2045/res_2123/res_2231/res_2401</code>（success=0, popReport=false）。[抓包]

### 1.3 对局中 giveUp
官方有两种完全不同的响应：

| 场景 | 样本 | 响应 |
| --- | --- | --- |
| 对局中放弃 | <code>rlv2_giveUpGame_response262.json</code> 17,636B | <code>{result:"ok", playerDataDelta}</code>；<code>current</code> 只含 <code>player,record</code>；<code>player.state=PENDING</code>；pending 一条 GAME_SETTLE success=0；<code>current.record={brief}</code>（无完整 record） |
| 僵尸态/无局 | <code>response90.json</code> 474B / <code>res_1647.json</code> 212B / <code>res_2059.json</code> | <code>{result:"ok", playerDataDelta}</code>；<code>current</code> 八节全 null；无 pending |

对局中 giveUp **不写 outer、不清当前对局**，等客户端调用 <code>gameSettle</code> 收尾。[抓包] 参考实现同口径（<code>game-init.ts:131-153</code>）：先 buildSettlement，再压 pending，state=PENDING，保留 current。[参考实现]

### 1.4 gameSettle 收尾
<code>POST /rlv2/gameSettle</code>，请求体 <code>{}</code>（抓包 request265/707/2048/2126/2234/2404 均为 2~5B 空对象）。成功时：

- 读取 pending 中的 GAME_SETTLE（**不重新生成**）；
- 写入 outer 账务（§8.3）；
- <code>current</code> 八节置 null；
- 响应顶层 <code>game</code> + <code>outer</code>，并带 <code>playerDataDelta</code>（current 八 null，outer 主题对象只带实际写脏的 5 节）；
- 结算后客户端紧接 <code>createGame</code> 开下一局。

链路样本：<code>response262 → request265 → response264</code>；<code>response702 → request707 → response706</code>；<code>res_2045 → 2047</code>；<code>res_2123 → 2125</code>；<code>res_2231 → 2233</code>；<code>res_2401 → 2403</code>。[抓包]

### 1.5 幂等/异常（无官方样本，建议）
- 无 <code>current.game</code> / 无 GAME_SETTLE pending：建议 400 <code>当前没有进行中的集成战略对局</code>，不写 WAL；参考实现无局时返回空结算对象（WEAK）。[推断]
- 重复 gameSettle：首次已清 current，第二次按上一条处理；不要二次加 outer 分。官方无抓包，标 WEAK。[推断]

## 2. 抓包清单

游戏结算响应（6 份，全部同构）：

| 响应 | 大小 | 对应前置 | 主题/模式 | success |
| --- | ---: | --- | --- | ---: |
| <code>rlv2_gameSettle_response264.json</code> | 109,865B | giveUp <code>response262</code> | rogue_2 NORMAL | 0 |
| <code>rlv2_gameSettle_response706.json</code> | 113,997B | 终战 <code>response702</code> | rogue_2 CHALLENGE | 1 |
| <code>rlv2_gameSettle_res_2047.json</code> | 39,436B | 失败 <code>res_2045</code> | rogue_3 NORMAL | 0 |
| <code>rlv2_gameSettle_res_2125.json</code> | 24,970B | 失败 <code>res_2123</code> | rogue_1 HARD | 0 |
| <code>rlv2_gameSettle_res_2233.json</code> | 37,266B | 失败 <code>res_2231</code> | rogue_3 NORMAL | 0 |
| <code>rlv2_gameSettle_res_2403.json</code> | 37,622B | 失败 <code>res_2401</code> | rogue_3 NORMAL | 0 |

另有 <code>rlv2_gameSettle.json</code> 107,208B，内容与 response706 同形（不是额外样本）。

前置 GAME_SETTLE pending 样本 6 份：<code>rlv2_battleFinish_response702.json</code> / <code>_res_2045.json</code> / <code>_res_2123.json</code> / <code>_res_2231.json</code> / <code>_res_2401.json</code> / <code>rlv2_giveUpGame_response262.json</code>。[抓包]

## 3. 路由 wire 规格

### 3.1 请求
    {}

- 客户端类 <code>RoguelikeTopicGameSettleRequest</code>：无基类、无字段（<code>Torappu.UI-界面类型契约-3.md:14743-14753</code>）。
- 无 query/path 参数；<code>uid/secret</code> 走统一鉴权头。
- 契约：<code>contracts/endpoints.json</code> **没有该路由**；现有 <code>/rlv2/*</code> 只有 11 条（createGame/giveUpGame/confirmPredict/chooseInitialRelic/chooseInitialRecruitSet/finishEvent/chooseBattleReward/finishBattleReward/moveAndBattleStart/moveTo/battleFinish），gameSettle 属「客户端实际调用但契约未登记」。[读码]

### 3.2 响应顶层
    {
      "game": {
        "brief":  { "...": "§5.1" },
        "record": { "...": "§5.2" },
        "score":  { "...": "§5.3" }
      },
      "outer": {
        "mission": {"before": [], "after": []},
        "missionBp": {"cnt": 0, "from": 59248, "to": 59248},
        "relicBp":   {"cnt": 0, "from": 59248, "to": 59248},
        "totemBp":   {"cnt": 0, "from": 59248, "to": 59248},
        "relicUnlock": [],
        "totemUnlock": [],
        "gp": 0
      },
      "playerDataDelta": {
        "modified": {
          "rlv2": {
            "current": {"player": null, "record": null, "map": null, "troop": null,
                        "inventory": null, "game": null, "buff": null, "module": null},
            "outer": {"<theme>": {"bank": {}, "buff": {}, "bp": {}, "collect": {}, "record": {}}}
          }
        },
        "deleted": {}
      }
    }

要点：

- 顶层 **只有** <code>game, outer, playerDataDelta</code> 三键；没有 <code>result/items/pushMessage</code>。[抓包 6/6]
- <code>game</code> 恒为 <code>brief,record,score</code>；仅 response706（CHALLENGE 终战）额外有 <code>challenge</code>。[抓包]
- <code>outer</code> 顶层恒为 **7 键**：<code>mission, missionBp, relicBp, totemBp, relicUnlock, totemUnlock, gp</code>。6 份样本 <code>mission.before/after=[]</code>、<code>relicUnlock/totemUnlock=[]</code>、三个 Bp 的 <code>cnt=0</code> 且 <code>from=to</code>、<code>gp=0</code>。[抓包 6/6]
- <code>playerDataDelta.modified.rlv2.current</code> 的 **八节全部为 null**；<code>outer</code> 是当前主题对象，6 份都只含 <code>bank,buff,bp,collect,record</code> 五节（mission/activity/monthTeam/challenge 未变，delta 省略）。不要把整个 outer 主题对象下发。[抓包]
- 早期两份（264/706）current 键序是 <code>player,record,map,...</code>，后四份是 <code>player,map,...,record</code>；键序无意义。[抓包]

### 3.3 HTTP 状态与 delta 机制
- 成功 HTTP 200（不是 202），envelope=delta；失败 400 走统一 <code>{"status":1,"msg":...,"code":"BAD_REQUEST"}</code>。
- 本仓 delta 是「脏路径当前值」：<code>crates/dtnext-state/src/lib.rs:234-317</code> 只收集 dirty 路径；整分区 set 才发 whole。gameSettle 清 current 时可整段赋八 null（与官方一致）；outer 必须逐节写，避免把 mission/activity 等未变节一并下发。
- 官方 outer 主题固定带 5 节，即使其中某节值未变；实现需用 <code>take_delta_json_with_forced</code>（<code>dtnext-state/src/lib.rs:248</code>）强制 <code>rlv2.outer.&lt;theme&gt;.{bank,buff,bp,collect,record}</code>。现有 shard 的 <code>take_delta_part()</code>（<code>crates/dtnext-shard/src/lib.rs:21727</code>）没有 forced 参数，要加一个变体。[读码]

### 3.4 契约补齐建议
新增一条：

    {
      "service": "rlv2/gameSettle",
      "path": "/rlv2/gameSettle",
      "method": "POST",
      "request": "RoguelikeTopicGameSettleRequest",
      "response": "RoguelikeTopicGameSettleResponse",
      "envelope": "delta",
      "priority": 1,
      "status": 200,
      "state": "planned",
      "source": "client-observed",
      "body": {"mode": "optional-object", "fields": []},
      "response_layout": {
        "fields": [
          {"name": "game", "kind": "json"},
          {"name": "outer", "kind": "json"},
          {"name": "playerDataDelta", "kind": "delta"}
        ]
      }
    }

<code>contract-gen --check</code> 当前是 310 endpoints / 348 service codes / 309 covered / 348 type mappings；新增后这些计数会变，需重新生成。响应 builder 建议 <code>rlv2_game_settle_body(game: &amp;[u8], outer: &amp;[u8], delta: &amp;[u8])</code>，参照 <code>crates/dtnext-contract/src/generated.rs:9271</code> 的 <code>rlv2_create_game_body</code>（多 JSON 字段 + Delta）。[读码]

## 4. pending GAME_SETTLE 形状

### 4.1 通用结构
    {
      "index": "e_44",
      "type": "GAME_SETTLE",
      "content": {
        "success": 0,
        "result": {
          "brief":  { "...": "§5.1" },
          "record": { "...": "§5.2" }
        },
        "detailStr": "eJyt... (base64+zlib)",
        "popReport": false
      }
    }

- <code>content</code> 键集合 6/6 都是 <code>success,result,detailStr,popReport</code>；<code>result</code> 键集合都是 <code>brief,record</code>。
- **buffBankPut**：6 份抓包全都没有；参考实现 <code>settle.ts:356-358</code> 返回 <code>buffBankPut = outer[theme].bank.current ?? 0</code>，并把它放进 <code>result</code>（<code>settle.ts:901</code>；<code>game-init.ts:138-147</code> 同）。任务要求也按含 <code>buffBankPut</code> 记录。建议实现按参考补，值取 <code>outer[theme].bank.current</code>；接受与 2.7.71 抓包的键差异，NOTES 标 WEAK。[抓包][参考实现]
- <code>detailStr</code> 长度随主题/局内轨迹变化：giveUp 784B、终战 960B、失败 1340~4356B；以 <code>eJ</code> 开头（zlib）。[抓包]
- <code>popReport</code>：唯一 true 是终战 success=1 的 response702；giveUp/失败全 false。参考实现恒 false，抓包说明官方在终战成功时置 true；建议 <code>popReport = success == 1</code>。[抓包][WEAK]

### 4.2 与 battleFinish 响应的一致性

- battleFinish 的响应里 <code>current.player.state=PENDING</code>，pending 该条已替换成 GAME_SETTLE；
- <code>current.record={brief}</code>（只有 brief，不含 record）；
- 前置样本的 <code>pending.result.brief/record</code> 与下一份 gameSettle 的 <code>game.brief/game.record</code> 6/6 完全相等；
- 因此 **gameSettle 必须直接读 pending，而不是从 current 重建**；重建会破坏一致性，也会在 WAL 重放后与客户端已展示的结算页不一致。[抓包][推断]

### 4.3 giveUp 的响应裁剪

官方 <code>response262</code> 的 <code>current</code> 只有 <code>player,record</code> 两节；<code>record</code> 只有 <code>{brief}</code>。参考实现把完整 record 写进 current.record，再在路由层裁剪响应副本（<code>rlv2.routes.ts:207-216</code>）。本仓 delta 没有「响应后裁剪」层，建议：

- <code>current.record</code> 只存 <code>{brief}</code>；
- 完整 record 只存 <code>player.pending[].content.result.record</code>；
- 这样 delta 自然只带 brief，无需额外裁剪。[推断]

## 5. game.brief / game.record / game.score

### 5.1 brief（15~16 字段）

| 字段 | 类型 | 实测/来源 | 证据 |
| --- | --- | --- | --- |
| <code>level</code> | int | 2/3/8/10；对局内等级 | [抓包] |
| <code>over</code> | bool | true (702)、false (giveUp 264) | [抓包] |
| <code>success</code> | 0/1 | 终战 1、失败/放弃 0 | [抓包] |
| <code>ending</code> | string | <code>ro2_ending_1</code>（终战）、<code>""</code>（放弃/失败） | [抓包] |
| <code>theme</code> | string | rogue_1/rogue_2/rogue_3 | [抓包] |
| <code>mode</code> | string | NORMAL/HARD/CHALLENGE | [抓包] |
| <code>predefined</code> | string | rogue_2_challenge_07 等；普通局为 <code>""</code> | [抓包] |
| <code>band</code> | string | rogue_2_band_14 等；由初始分队/难度决定 | [抓包] |
| <code>startTs</code> | int | 1689171873 | [抓包] |
| <code>endTs</code> | int | 1689175681；当前时间 | [抓包] |
| <code>endZoneId</code> | string | zone_7/zone_5/zone_3；最后到达层 | [抓包] |
| <code>endProperty</code> | object | 主题相关，见下 | [抓包] |
| <code>innerMission</code> | bool | 终战 true、失败 false | [抓包] |
| <code>innerMissionProcess</code> | [int] / null | <code>[33,15]</code> 或 null | [抓包] |
| <code>innerMissionProcessAddition</code> | [int] / null | 失败样本为 null；终战 702 **无此键** | [抓包][WEAK] |
| <code>modeGrade</code> | int | 0/15 | [抓包] |

<code>endProperty</code> 主题差异：

- rogue_2：<code>{hp, gold, populationCost, populationMax, san}</code>；
- rogue_3：<code>{hp, gold, populationCost, populationMax, vision, chaos:[id]}</code>；
- rogue_1：<code>{hp, gold, populationCost, populationMax}</code>（样本 2125 无 san/vision/chaos）。

参考实现 <code>buildSettlement</code>（<code>settle.ts:239-267</code>）还输出 <code>seed</code>，抓包 6/6 都**没有 seed**；实现不要加，或放了也只影响客户端未知字段。[抓包][读码]

### 5.2 record（24~26 字段）

| 字段 | 含义/来源 | 可验证性 |
| --- | --- | --- |
| <code>cntZone</code> | <code>map.zones</code> 条目数（包含特殊层，如 zone9/zone88） | [抓包] 6/6 可复算 |
| <code>cntBattleNormal</code> / <code>cntBattleElite</code> / <code>cntBattleBoss</code> | 普通/精英/领袖节点战斗计数（节点 type 1/2/4） | [抓包] 与 score.detail 行 2/3/4 相等 |
| <code>cntArrivedNode</code> | <code>trace.len</code>（走过的节点数） | [抓包] 与 score.detail 行 1 相等 |
| <code>cntRecruitChar</code> | 已招募干员数 = <code>troop.chars</code> 长度 | [抓包] 6/6 |
| <code>cntUpgradeChar</code> | 干员进阶次数 | [读码] 参考实现；需新计数 |
| <code>cntKillEnemy</code> | 击杀数 | [读码] 需从战报累计 |
| <code>cntShopBuy</code> | 商店购买次数 | [读码] 需新计数 |
| <code>cntPerfectBattle</code> | 无伤战斗次数 | [读码] 需从战报 leastHP 判定 |
| <code>cntProtectBox</code> | 护箱次数 | [读码] 需新计数 |
| <code>cntRecruitFree</code> / <code>cntRecruitAssist</code> / <code>cntRecruitNpc</code> / <code>cntRecruitProfession</code> | 免费/助战/NPC/职业招募次数 | [读码] 需新计数 |
| <code>troopChars</code> | 队伍干员 id 列表 | [抓包] = troop.chars |
| <code>cntArrivedNodeType</code> | 按节点类型计数的数组 | [读码] 参考实现；样本形状待核 WEAK |
| <code>relicList</code> | 持有藏品 id 列表 = inventory.relic | [抓包] |
| <code>capsuleList</code> | 持有的职业组/胶囊 id（参考实现用 capsule 列表） | [读码][WEAK] |
| <code>activeToolList</code> | 已激活工具 id | [读码][WEAK] |
| <code>exploreToolList</code> | rogue_3 专有探索工具 | [抓包] 仅 rogue_3 出现 |
| <code>zones</code> | <code>[{index, zoneId, variation:[]}]</code>，来自 map.zones | [抓包] |
| <code>nodeMission</code> | 节点任务进度 | [读码][WEAK] |
| <code>squadBuff</code> / <code>charBuff</code> | 队伍/干员 buff id 列表 | [读码][WEAK] |
| <code>totemList</code> | rogue_3 图腾列表 | [抓包] 仅 rogue_3 出现 |

关键结论：**record 大量字段需要新的局内计数器**。当前 <code>rlv2.rs</code> 只持久化了 map/trace/troop/inventory，没有击杀/购物/无伤/招募分类/护箱计数。阶段 A 可先实现能从现有状态派生和用已有战报字段派生的子集（cntZone/cntArrivedNode/cntBattle*/cntRecruitChar/troopChars/relicList/zones），其余标 WEAK 并预留字段；完整实现需要在 move/battle/event/shop 各写路径累加计数器（建议存 <code>dnExt.rlv2.record.*</code>，随 WAL/快照持久）。[推断]

### 5.3 score

结构：

    {
      "detail": [[2,80],[12,12],[5,50],[1,20],[0,0],[9,45],[8,16]],
      "scoreFactor": 1.5,
      "score": 334,
      "buff": 1.2000000000000002,
      "bp": {"cnt": 400, "from": 58848, "to": 59248},
      "gp": 0,
      "gpChange": [112, 112],
      "accumulation": [22400, 22400]
    }

detail 固定 7 行，每行两列：

| 行 | 第 0 列 | 第 1 列 | 实测 |
| ---: | --- | --- | --- |
| 0 | 通过层数档位 | 该档分值 | 档位=zones 数 - (success==1 ? 0 : 1)；分档表见下 |
| 1 | 到达节点数 | 同值 | = trace.len |
| 2 | 普通战斗数 | ×10 | = cntBattleNormal |
| 3 | 精英战斗数 | ×20 | = cntBattleElite |
| 4 | 领袖战斗数 | ×30 | = cntBattleBoss |
| 5 | 物品数 | ×5 | 不等同 relicList 长度（见下） |
| 6 | 招募数 | ×2 | 不等同 cntRecruitChar（见下） |

- **raw = 各行第 2 列之和；score = floor(raw × scoreFactor)**。6/6 复算通过：264 raw=223 → 334；2047 raw=774 → 1161；2125 raw=26 → 31；2233 raw=98 → 147；2403 raw=244 → 366；706 raw=1080×0=0。[抓包]
- 层数分档表（实测所有样本可容纳）：<code>[0,30,80,150,270,400,550,650]</code>，按第 0 行档位取第 1 列。样本覆盖 0→0、1→30、2→80、3→150、5→400、6→550；rogue_6 第 1 档为 40（参考实现其他分支）。[抓包][读码 WEAK]
- 第 5 行与第 6 行是**独立的进度计数**，不能用当前字段简单代替：706 行 5=33 而 relicList=35；2125 行 5=2 而 relicList=3；招募数 706=21 vs cntRecruitChar=16。参考实现用 <code>progress.items/recruits</code> 计数（含已消耗/已移除项）。需要新增计数或在每局维护 progress 统计。[抓包][读码]
- <code>scoreFactor</code> 来自内容包：<code>roguelike_topic_table.details.&lt;theme&gt;.difficulties</code> 中 <code>ModeDifficulty</code> + <code>Grade</code> 命中行的 <code>ScoreFactor</code>。本仓 <code>rlv2.rs:1965-1983</code> 已解析同表 <code>equivalent_grade</code>，可复用。[读码]
- <code>buff</code> 6/6 都是 1.2000000000000002。参考实现 <code>blackstreamEfficiency</code>（非 rogue_6 为 1）与样本冲突，推测 2.7.71 全主题 1.2，或来自活动/科技加成。标 WEAK；实现先用常量 1.2，后续按内容包/outer 修正。[抓包][参考实现][WEAK]
- <code>bp.cnt = floor(score × buff)</code>：334→400、1161→1393、31→37、147→176、366→439；706 score=0→0。注意 ctx 不是简单四舍五入，floor 复算全部命中。[抓包]
- <code>bp.from/to</code> 是 <code>outer[theme].bp.point</code> 的结算前/后值，受 <code>milestones[].TokenNum</code> 最大值钳制（上限样本 from=to=55000，但 cnt 仍非 0，说明**上限时 cnt 表示本次应得 BP，point 不再增长**）。[抓包]
- <code>gp</code> = outer <code>buff.pointOwned</code> 结算后-前；样本 0（科技树已满）。<code>gpChange=[前,后]</code>；<code>accumulation=[outer.buff.score 前,后]</code>（2125 1915→1946，其余已在上限 20000/22400）。[抓包]
- 客户端注解 <code>GameSettleScore</code> 没有 <code>gpChange</code>，但抓包有；以抓包为准，标版本缺口。[抓包]

## 6. detailStr

### 6.1 编码

- base64 后 zlib 压缩（Python <code>zlib.decompress(base64.b64decode(s))</code> 成功），字符串以 <code>eJ</code> 开头。
- 长度：giveUp 784B、终战 960B、失败 1340~4356B。
- 参考实现 <code>logic.ts:918-961</code> <code>buildDetailStr</code>：<code>zlib.deflateSync(JSON.stringify(obj)).toString("base64")</code>。本仓 <code>dtnext-rules</code> 有 base64 无 flate2，<code>dtnext-shard</code> 有 flate2 无 base64；阶段 A 需在 rules 生成 detailStr，则给 rules 加 <code>flate2</code>（workspace 依赖已存在）。[读码]

### 6.2 两种主题分支

**A. rogue_1 / rogue_3（失败样本）——通用探索分支**

    顶层: brief, troopChars, initial, zones

    initial: mode, band, relics, support, recruitSet, upgrades,
             recruits:[{charId, type, cost}]
    zones: [{index, zoneId, variation, pass, steps:[...]}]
    steps[]: {position, type, pass, battle:{stage,state,squadChars,prefect,damage,
              costHP,pTrap,killChest,enemySpStateCount,enemyStateWithdrawCount,
              trapSaveCount,endBookDetail,exp,leastHP,...}, got}

**B. rogue_2（终战/放弃样本）——主题专有分支**

    顶层: brief, troopChars, san, virtue, mutation, dice, special

    san: {end, zone}
    virtue: [...]
    mutation: {id, chars}
    dice: [{id, result}]
    special: {teleport} 或 {knight}

参考实现只实现通用 4 键分支（brief/troopChars/initial/zones），**不覆盖 rogue_2 的 san/virtue/mutation/dice/special**；抓包证明官方按主题分支。实现应先做通用分支（rogue_1/3），rogue_2 分支标 WEAK/后续；未知主题可退回通用形状。[抓包][读码]

### 6.3 与结算页的关系

detailStr 是「结算页详情」的压缩数据，客户端解码后展示走图轨迹/分队/结局；不参与奖励计算。gameSettle 必须原样返回 pending 里的 detailStr，不要在收尾时重算（重算需完整保留走图 steps，成本高且易不一致）。[推断]

## 7. 客户端类与版本缺口

路径：<code>D:/develop/DoctorateTs/docs/cs-annotations/types/Torappu.UI-界面类型契约-3.md</code>、<code>Torappu.UI.RoguelikeTopic-主题外层.md</code>。

| 类 | 注解位置 | 注解字段 | 抓包差异 |
| --- | --- | --- | --- |
| <code>RoguelikeTopicGameSettleRequest</code> | 契约-3:14743-14753 | 无基类、无字段 | 与抓包一致（空体） |
| <code>RoguelikeTopicGameSettleResponse</code> | 契约-3:14743-14753 / 主题外层:5178-5196 | <code>PlayerDeltaResponse</code> + <code>game:GameSettleGameInfo</code> + <code>outer:GameSettleOuterInfo</code> | 一致 |
| <code>GameSettleGameInfo</code> | 契约-3:13343-13425 | <code>brief, score, monthTeam, challenge</code>（4） | 抓包有 <code>record</code>，无 <code>monthTeam</code>；注解版本较旧 |
| <code>GameSettleBrief</code> | 同上 | <code>success, ending, theme, mode, band, level</code>（6） | 抓包 15~16 字段，缺 over/predefined/startTs/endTs/endZoneId/endProperty/innerMission/innerMissionProcess/modeGrade |
| <code>GameSettleRecord</code> | 同上 | 7 个 cnt* | 抓包 24~26 字段 |
| <code>GameSettleScore</code> | 同上 | <code>detail, scoreFactor, score, buff, bp, gp, accumulation</code>（7） | 抓包多 <code>gpChange</code> |
| <code>GameSettleOuterInfo</code> | 同上 | 14 字段：mission/missionBp/relicBp/totemBp/fragmentBp/copperBp/relicUnlock/totemUnlock/fragmentUnlock/copperUnlock/scrapUnlock/gp/spOperatorInfo/items | 抓包只有 7 键（无 fragment/copper/scrap/spOperatorInfo/items） |
| <code>GameSettleChallenge</code> | 同上 | <code>items, before, complete, tasks, score, isHighScore</code> | 仅 706 有，形状 <code>{items:[],mission:{before:true,complete:false,process:null}}</code>，与注解不一致 |
| <code>RoguelikeTopicGiveUpGameResponse</code> | 契约-3:14760-14763 | <code>PlayerDeltaResponse</code> 无字段 | 抓包多 <code>result:"ok"</code> |

结论：**csharp 注解落后于 2.7.71 抓包**，实现与文档以抓包字段为准；客户端容错未知字段，但缺字段可能崩，因此新增字段宁可多不可少（尤其 brief/record）。[抓包][推断]

## 8. outer 账务与奖励

### 8.1 响应里的 outer 是「主题全量 7 键」

无论实际变化多少，官方固定返回 <code>mission, missionBp, relicBp, totemBp, relicUnlock, totemUnlock, gp</code> 7 键；本账号/样本均为空结构。客户端 <code>GameSettleOuterInfo</code> 的 14 字段中，fragment/copper/scrap 三组在 2.7.71 可能已废弃或仅特定主题出现，不作为必需。[抓包][WEAK]

### 8.2 结算不发 items

6 份响应全量 JSON 无 <code>"items"</code>、无 <code>ItemBundle</code>、无 <code>pushMessage</code>；参考实现 <code>buildSettleResponse</code> 也不输出 items。客户端 <code>GameSettleOuterInfo.items</code> 字段在样本中未使用。结论：**本路由只做分数/BP/图鉴/任务账务，不发物品**；需要发奖的 BP 奖励/活动奖励在其领取路由，不能塞进 gameSettle。

### 8.3 结算时要写的 outer 字段（参考实现 + 样本反推）

| outer 节 | 写入 | 证据 |
| --- | --- | --- |
| <code>buff.score</code> | <code>min(prev + score, maxToken)</code>；2125 1915→1946 | [抓包] 2125 accumulation |
| <code>buff.pointOwned</code> | <code>+= score</code>，再受科技树总点数上限钳制；样本已满不变 | [参考实现][抓包 gp=0] |
| <code>bp.point</code> | <code>min(maxToken, prev + floor(score*buff) + mission TokenNum)</code>；264 58848→59248、2047 已 55000 上限 | [抓包] |
| <code>record.last</code> | 结算时间 now | [参考实现] |
| <code>record.modeGrade</code> | <code>modeGrade[mode][band] += 1</code>（按主题/模式/难度） | [参考实现] |
| <code>record.history</code> | 追加本次摘要，最多 100 条 | [参考实现] |
| <code>record.legacy</code> | rogue_5/6 遗产 | [参考实现][WEAK] |
| <code>collect.*</code> | modeGrade 图鉴、endBook、band 收集 | [参考实现][WEAK] |
| <code>mission.list</code> | 任务进度（官方无非空样本） | [参考实现][WEAK] |
| <code>bank.current</code> | rogue_5/6 转化；其余主题不变 | [参考实现][WEAK] |

内容包上限：<code>milestones[].TokenNum</code> 的最大值（rogue_2=22400、rogue_3=20000 或 55000）；<code>buff</code> 上限取 <code>buff</code> 对应里程碑（样本上限 22400/20000）。具体按主题查表，不能硬编码。[读码]

### 8.4 任务/活动奖励

outer.mission/activity 无官方非空样本，参考实现按任务表结算并通过 pushMessage 发奖；本路由响应本身不发 items。建议阶段 D 只写结构、不硬编码奖励；标 WEAK，待抓到非空样本再补。[推断][WEAK]

## 9. 与现有 Rust 实现的差距和接入点

### 9.1 路由与契约层

| 层 | 现状 | 需要新增/修改 |
| --- | --- | --- |
| 契约 <code>contracts/endpoints.json</code> | 无 <code>rlv2/gameSettle</code>（现有 11 条 rlv2 路由） | 新增条目（§3.4），重新 contract-gen |
| 响应类映射 <code>contracts/type-map.json</code> | 无 <code>RoguelikeTopicGameSettleResponse</code> | 新增或标 json |
| net <code>crates/dtnext-net/src/server.rs</code> | 只有 <code>Rlv2GiveUpGame:5440-5453</code>、<code>Rlv2BattleFinish:5518-5534</code> | 新增 <code>Handler::Rlv2GameSettle</code>（空请求 + delta 响应） |
| contract builder <code>crates/dtnext-contract/src/generated.rs</code> | 有 <code>rlv2_battle_finish_body:9236</code>、<code>rlv2_create_game_body:9271</code>、<code>rlv2_give_up_game_body:9293</code>；无 gameSettle | 新增 <code>rlv2_game_settle_body(game,outer,delta)</code> |
| shard 分发 <code>crates/dtnext-shard/src/lib.rs</code> | 无变体/处理/响应 | 新增 <code>Rlv2GameSettle</code> 请求变体与 <code>rlv2_game_settle</code> 处理函数 |
| WAL <code>crates/dtnext-shard/src/persist.rs</code> | ops 214~224 已用（createGame…moveTo），下一个 225 | 新增 OP_RLV2_GAME_SETTLE=225 与重放分支 |

### 9.2 rules 层

- <code>crates/dtnext-rules/src/rlv2.rs:523-540</code> <code>give_up_game</code>：当前只做 <code>has_run</code> 判定 + current 八节置 null，返回 <code>GiveUpOutcome::Cleared/NoRun</code>。需改成两条路径：
  - 有局：build settlement（success=0）→ <code>current.record={brief}</code> → pending 压 GAME_SETTLE → <code>current.player.state=PENDING</code>；**不清 current**；
  - 无局/僵尸态：保持现在清八节 + 返回 ok（匹配 response90/res1647/res2059）。
- <code>rlv2.rs:1547-1573</code> <code>battle_finish_with_data</code>：解密战报取 <code>completeState/killCnt/interrupt/giveUp</code>；需扩展取 <code>stats.extraBattleInfo</code> 用于 detailStr/brief/record 的击杀、无伤、宝箱等。
- <code>rlv2.rs:1580-1677</code> <code>battle_finish</code>：<code>final_battle = zone_end || node_type &amp; 4</code>（:1634）；胜利非终战走 BATTLE_REWARD，否则 GAME_SETTLE 骨架（:1655-1666）目前是 <code>{success,result:{brief:{},record:{}},detailStr:{},popReport:{}}</code>，需替换为真实摘要；<code>_now</code> 参数当前未用，应写入 <code>endTs/record.last</code>。
- <code>rlv2.rs:291-411</code> <code>choose_initial_relic</code>：分队存在 <code>inventory.relic[].id</code>，没有独立 <code>band</code> 字段；brief.band 需要从分队推导或新增 <code>dnExt.rlv2.band</code>（建议在 createGame/choose_initial_relic 时写）。
- <code>rlv2.rs:2020-2112</code> <code>ensure_outer_theme</code>：已建立 <code>bank/bp/buff/mission/record/collect</code> 结构，可在其上做 §8.3 写入；字段默认值需与样本对齐。
- 需要新增 <code>game_settle(state, package, now) -&gt; Result&lt;GameSettleOutcome, RuleError&gt;</code>：
  - 校验 <code>current.game</code> 存在、pending 尾部有 GAME_SETTLE；
  - 从 pending 取 <code>result.brief/result.record/detailStr/popReport/buffBankPut</code>；
  - 计算 score（detail 7 行、raw、factor、buff、bp/gp/accumulation）；
  - 写 outer（§8.3）；
  - 清 current 八节；
  - 返回 <code>{game_json, outer_json, delta}</code>。

### 9.3 现有 GAME_SETTLE 骨架与真实形状差异

| 项 | 现有 | 官方 |
| --- | --- | --- |
| <code>result.brief</code> | <code>{}</code> | 15~16 字段 |
| <code>result.record</code> | <code>{}</code> | 24~26 字段 |
| <code>result.buffBankPut</code> | 无 | 参考实现有；抓包无（WEAK） |
| <code>detailStr</code> | <code>{}</code>（空对象） | base64+zlib 字符串 |
| <code>popReport</code> | <code>{}</code> | bool，终战 true |
| <code>success</code> | 0 | 终战 1、失败/放弃 0 |
| <code>current.record</code> | 不写 | <code>{brief}</code> |
| state | PENDING | PENDING |

### 9.4 delta 与 WAL

- 现有 shard <code>give_up_game:12253-12278</code> 直接调 rules 后整体下发；<code>battle_finish:12336-12368</code> 同样。gameSettle 处理函数需先 <code>log_record</code> 再 apply（与现有 rlv2 路由同模式），重放调同一个 <code>game_settle(state,package,record.ts)</code> 保证幂等。
- WAL payload 只需空对象或 uid/ts；结算结果完全由 pending+outer 决定，重放安全。重放分支放在 <code>crates/dtnext-shard/src/lib.rs:13049-13084</code> 一带（battleFinish 之后）。
- delta：current 八 null 可整段 set；outer 需 5 节强制下发（<code>dtnext-state/src/lib.rs:248</code> 的 forced 机制），shard 现有 <code>take_delta_part:21727</code> 需增加 forced 参数版本。

### 9.5 依赖

- detailStr：rules 需新增 <code>flate2</code>（workspace 已有；shard 已依赖）。base64 已有。
- 随机：结算本身无随机；BP 由分数确定。
- 内容包：<code>roguelike_topic_table.details.&lt;theme&gt;.difficulties</code> 的 ScoreFactor、milestones 的 TokenNum；<code>rlv2.rs:1965-1983</code> 已有同表解析可复用。

## 10. 建议切片拆分

### 阶段 A（可独立验证）：battleFinish 的 GAME_SETTLE 摘要 + 局内计数

1. 在 rules 增加 record 计数器（<code>dnExt.rlv2.record.*</code>），在 move/battle/event/shop/recruit 路径累加可从事件得到的字段；
2. <code>battle_finish</code> 生成真实 brief（endTs/endProperty/ending/band 等）和 record（能派生的字段），detailStr 先实现通用 rogue_1/3 分支；
3. <code>current.record={brief}</code>；pending GAME_SETTLE 替换空骨架；
4. 探针覆盖：失败链 success=0、终战 success=1、popReport、detailStr 可解压、brief/record 关键字段、WAL kill -9 幂等。

### 阶段 B：giveUpGame 改成结算态

1. 有局：build settlement(success=0) + pending GAME_SETTLE + state=PENDING，保留 current；
2. 无局：保持现状；
3. 探针：真实档零差异（首同步）、对局中 giveUp 响应 delta 仅 player/record、pending 形状、随后 gameSettle 可消费、WAL 重放。

### 阶段 C：新增 /rlv2/gameSettle 全链路（契约→net→shard→WAL）

1. 契约/net/handler/response builder/shard 变体/WAL op=225/重放；
2. rules <code>game_settle</code>：校验 pending、算 score、写 outer、清 current、返回 game/outer；
3. 响应外层 7 键、game 3 键（challenge 仅终战可选）；
4. 探针：6 条链路的形状断言（可用构造种子模拟 264/706/2047 关键字段）、重复请求、无局 400、kill -9 重放、PERF。

### 阶段 D：outer 深账务与主题分支

1. record.modeGrade/history/legacy、collect、mission/activity（WEAK，仅结构）；
2. rogue_2 的 detailStr 主题分支（san/virtue/mutation/dice/special）；
3. 内容包多主题验证（rogue_1/2/3/6）；BP/buff 上限按 milestones。

### 建议顺序

C 的前置是 A；B 与 A 共用 build settlement。最小可交付：A+B（客户端能走完失败/放弃流程），然后 C（结算页），最后 D。若人力有限，可把 A 与 B 合并为一个切片，C 单独一个，D 作为增强。

## 11. 风险与未验证项

| 编号 | 风险/未知 | 影响 | 建议 |
| --- | --- | --- | --- |
| R1 | 6 份抓包都没有 <code>buffBankPut</code>，参考实现有 | pending/result 多一个键；客户端未知字段通常忽略，但不同版本可能严格 | 按参考补，值=bank.current，NOTES 标 WEAK；若要严格对齐抓包可先不加，二选一需 lead 定 |
| R2 | <code>popReport=true</code> 只有终战 1 例 | 条件不确定（终战成功？首次通关？） | 先用 success==1，标 WEAK |
| R3 | brief 字段集比客户端注解多 9~10 个；<code>innerMissionProcessAddition</code> 在终战无键 | 缺字段可能被客户端当默认值，多字段无影响 | 以抓包为准输出全字段；addition 可 null 或缺省，建议 null 更安全 |
| R4 | record 的 20+ 字段中有 10+ 需新计数器（kills/shop/perfect/recruit 分类/upgrade/protectBox 等） | 阶段 A 无法完全对齐官方；结算页数字会偏小/为 0 | 阶段 A 先实现可派生字段，其余保留 0 并标 WEAK；阶段 D 补计数 |
| R5 | score.detail 第 5/6 行（物品/招募）计数口径不明，不能用 relicList/troop.chars 代替 | 分数偏差，BP/源流全偏 | 需新增 progress 计数（items 含消耗、recruits 含移除）；样本反推规则 |
| R6 | <code>buff=1.2</code> 来源不明，参考实现非 rogue_6 为 1 | BP 全偏 | 先常量化 1.2，标 WEAK，后续按活动/内容包修 |
| R7 | 层数分档表只覆盖样本；rogue_6 第 1 档 40 | 新主题分数错 | 按主题查表/常量表，未覆盖主题回退 30 |
| R8 | <code>scoreFactor</code> 取表规则（ModeDifficulty+Grade）需与当前主题难度对应 | 分数错 | 复用 rlv2.rs:1965-1983 的解析，补命中测试 |
| R9 | outer 写账务字段口径（bp/buff/collect/history/legacy）多数只有参考实现，无官方样本 | 结算后客户端展示/下次开局可能差异 | 阶段 C 只做最小账务（bp/buff/record.last），其余阶段 D 并标 WEAK |
| R10 | 无官方 gameSettle 失败/重复请求样本 | 幂等/错误码靠推断 | 按本仓信封返回 400；探针覆盖 |
| R11 | detailStr 主题分支：参考只实现通用分支，rogue_2 抓包形状不同 | rogue_2 结算详情可能空/错 | 阶段 A 做通用分支，rogue_2 标 WEAK 后补 |
| R12 | 客户端注解版本落后抓包 | 依注解写字段会缺字段 | 以抓包为准，文档与代码注释记录版本缺口 |
| R13 | 契约新增会改变 contract-gen 计数（310→311 等） | CI/检查失败 | 同步重新生成并更新统计 |
| R14 | 现有 give_up_game 语义是「清空」，直接改成结算态会影响已有调用方/探针 | 回归 | 阶段 B 单独切片，跑全量 rlv2 探针 |

## 12. 证据索引

- 抓包（目录 <code>D:/develop/DoctorateTs/reference/tmp/</code>）：
  - <code>rlv2_gameSettle_response264.json</code>（giveUp 链）、<code>rlv2_gameSettle_response706.json</code>（终战链）、<code>rlv2_gameSettle_res_2047.json</code>、<code>res_2125.json</code>、<code>res_2233.json</code>、<code>res_2403.json</code>；
  - 前置：<code>rlv2_giveUpGame_response262.json</code>、<code>rlv2_battleFinish_response702.json</code>、<code>rlv2_battleFinish_res_2045.json</code>、<code>res_2123.json</code>、<code>res_2231.json</code>、<code>res_2401.json</code>；
  - 空/僵尸：<code>rlv2_giveUpGame_response90.json</code>、<code>res_1647.json</code>、<code>res_2059.json</code>；
  - <code>rlv2_gameSettle.json</code>（与 706 同形）。
- 参考实现（<code>D:/develop/DoctorateTs/app/game/modules/roguelike/</code>）：
  - <code>settle.ts:185-359</code> buildSettlement；<code>367-406</code> exploreBreakdown；<code>409-416</code> exploreScoreFactor；<code>422-424</code> exploreScore；<code>578-910</code> commitGameSettle；<code>917-972</code> buildSettleResponse；
  - <code>game-init.ts:131-153</code> giveUp；
  - <code>logic.ts:918-961</code> buildDetailStr、<code>779-857</code> persistCurrent；
  - <code>rlv2.routes.ts:198-219</code> giveUp 裁剪、<code>230-243</code> gameSettle。
- 客户端类：<code>D:/develop/DoctorateTs/docs/cs-annotations/types/Torappu.UI-界面类型契约-3.md:13343-13425,14743-14763</code>；<code>Torappu.UI.RoguelikeTopic-主题外层.md:5178-5196</code>。
- 本仓代码：<code>crates/dtnext-rules/src/rlv2.rs:523-540</code>（giveUp）、<code>1547-1573</code>（battle_finish_with_data）、<code>1580-1677</code>（battle_finish/GAME_SETTLE 骨架）、<code>2020-2112</code>（ensure_outer_theme）、<code>1965-1983</code>（ScoreFactor/grade 解析）；
  <code>crates/dtnext-net/src/server.rs:5440-5453,5518-5534</code>；<code>crates/dtnext-shard/src/lib.rs:12253-12278,12336-12368,13049-13084,21727</code>；<code>crates/dtnext-shard/src/persist.rs:1220-1242</code>；<code>crates/dtnext-state/src/lib.rs:234-317,248</code>；<code>crates/dtnext-contract/src/generated.rs:9236,9271,9293</code>。
- 内容包：<code>data/pkg/&lt;hash&gt;/</code> 的 <code>roguelike_topic_table</code>（details.*.difficulties 的 ScoreFactor、milestones 的 TokenNum）；无结算奖励表。
- 本文写作时脚本核对：6 对 pending↔gameSettle 的 brief/record 逐字段相等；score raw/score/bp.cnt 逐样本复算；detailStr 解压结构。

## 13. 结论（给实现者）

1. gameSettle 的实现核心不是「算结算」，而是「**取 pending 的 GAME_SETTLE 摘要 + 算 score/写 outer + 清 current**」。先把 battleFinish/giveUp 的 pending 生成做对，gameSettle 才能对齐。
2. 当前 `rlv2` 的 GAME_SETTLE 是空骨架，`give_up_game` 只清空，`battle_finish` 不写 current.record；三处需一起改，否则链路不通。
3. 分数公式已完全复算（detail 7 行、raw×factor、floor、buff 1.2、bp.cnt floor(score×buff)）；剩下的不确定在**两个计数行**（物品/招募）和**brief/record 的完整字段来源**，需要新增局内计数器。
4. detailStr 必须保留 pending 原值；自己生成需 zlib+base64 和完整走图轨迹，成本高。阶段 A 先做通用分支，rogue_2 分支后补。
5. 结算不发 items；outer 账务按参考实现最小集（buff.score/pointOwned、bp.point、record.last）落地，其余 collect/mission/history/legacy 标 WEAK 分阶段。
6. 落地跨契约/net/shard/rules 四层且需新 WAL op，建议按 §10 拆 A（摘要+计数）→ B（giveUp 结算态）→ C（gameSettle 全链）→ D（深账务/主题分支）；A+B 可让失败/放弃流程闭环，C 才能显示结算页。
