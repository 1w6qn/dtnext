# rlv2 S1 开局链参考语义取证（createGame → finishEvent 进层）

> 任务：task-116（切片172 / rlv2 S1 开局链参考语义取证）
> 唯一写文件：本文件。证据口径：DoctorateTs（`D:/develop/DoctorateTs`，下称 TS）全量实现 + 官方抓包校准注释为准；内容包为 `D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`；存档样本取 `D:/develop/ref/` 下真实档与 opendoctoratepy 参考实现。
> 行号均为取证时文件行号；引用形如 `文件:行号`。置信度：强=代码+官方注释/抓包互证；中=仅 TS 实现或仅内容包推断；弱=推断/样本冲突。
> 覆盖路由：/rlv2/createGame、/rlv2/chooseInitialRelic、/rlv2/chooseInitialRecruitSet、/rlv2/finishEvent、/rlv2/giveUpGame（另附 chooseInitialExploreTool 作为 S1 边角）。

> 实施状态（第一百七十四切片）：4 条开局链路由已补审，`giveUpGame` 无对局分支按官方 wire 改为恒 `result:"ok"`（官方僵尸态样本 `rlv2_giveUpGame_response90.json` 474B / `_res_1647.json` 212B；CS `RoguelikeTopicGiveUpGameResponse` 无自有字段）；对局中放弃的 17KB 结算页（`state=PENDING`+`GAME_SETTLE`+`record.brief`，样本 `_response262.json`）留 `gameSettle` 切片。zone1 的三个早期风险已由两路取证关闭：键是 `"1"` 不是 1000+、列数/节点数按主题如 §11、GLADE 起点以抓包样本为准。详见 `docs/audit/rlv2.md` 与 `docs/research/rlv2-reference.md §11`。

> 实施状态（第一百七十二切片）：S1 链的前 4 步已按本文件落地，probe 54 断言与官服抓包逐值对拍（选分队 `r_0=rogue_2_band_22`、`dice=rogue_2_dice_5`、`maxLevel 11`；选组 tank/caster/sniper）；`finishEvent` + zone1 生成留第一百七十三切片，F 节的三个风险（zone 键 1000+/层号、zone_1 多 202 节点、GLADE 起点）仍需一次真机 createGame→finishEvent 抓包定死。

> **实施状态（第一百七十五切片）**：§中 finishEvent 相关结论已落地——`map.zones` 键 `"1"`（不是 1000+）、节点 `index=x*100+y`、rogue_3 `PENDING+PREDICT`、rogue_1/2 `WAIT_MOVE`；实现见 `crates/dtnext-rules-rlv2/src/rlv2_map.rs` 与 `rlv2.rs:550`，审计见 `docs/audit/rlv2.md`。尚未实现的官方节：`record`、rogue_3 `module.totem.predictTotemId`/`vision`、`innerMission`、`population.cost`。
## 摘要

1. `createGame` 是**纯服务器状态初始化**：先校验 `theme` 与 `(mode, modeGrade)` 是否能命中内容包 `details[theme].init` 行，再整体覆盖 `current` 八节，并立即生成 3 条初始 pending 事件（RELIC / RECRUIT_SET / RECRUIT，index 为 `e_0..e_2`），响应为全量 current + 裁剪后的 outer（`record`，rogue_6 另带 `monthTeam`）。
2. 初始数值**唯一来源**是 init 行的 `initialHp/initialGold/initialPopulation/initialSquadCapacity/initialShield`（缺省 0），随后叠加两种修正：outer 科技树 `buff.unlocked` 的 outbuff、以及难度行 `modebuff`/difficulty 文本解析（不重复解析"初始目标生命上限"）。rogue_1 NORMAL grade0 新账号即 hp4/gold6/pop6/cap6/shield0、exp0/level1/maxLevel10、ending `ro_ending_1`。
3. `chooseInitialRelic` 只消费 `GAME_INIT_RELIC`：按 `select` 取 items 键，写 `inventory.relic[r_N]` 并把分队 id 记入内部 `_bandId`；非法 select 静默 no-op（幂等、无错误码）。
4. `chooseInitialRecruitSet` 消费 `GAME_INIT_RECRUIT_SET`：先删该 pending，再发 3 张招募券（`inventory.recruit[t_N]`，`from:"initial"`），最后把券 index 写入 `GAME_INIT_RECRUIT.content.initRecruit.tickets`；tickets 非空或 pending 不在时静默 no-op。
5. `finishEvent` 初始分支按 pending[0] 类型消费 GIFT/RECRUIT，遇到 SUPPORT/RECRUIT_SET 直接 `state="INIT"` 返回；全部初始事件消费完后 `cursor.zone` 从 0 置为 entry zone（默认 1）、position 置 null、trace push 首条、生成 zone1 地图、定位起点，最后 `state="WAIT_MOVE"`。响应节按结算后 state 动态选择（非 WAIT_MOVE=CORE，否则 CORE_MAP_MODULE）。
6. zone1 生成是"前两列随机 + 末两列固定"的 4 列小地图（x=0..3）：列 x=2 固定 200/201、x=3 固定 300 商店且 `zone_end`；节点 index 是字符串 `${x*100+y}`，next 为坐标数组，最多 2 条出边。**但官方抓包 `map.zones` 键是 `1000+`（zone_1→1000），而 TS 生成器写的是层号键 "1"**，且抓包 zone_1 比固定模板多一个 202 节点——这是 S1 最大未决风险。
7. `giveUpGame` 不结清：清 pending、跑 `buildSettlement`、写 `current.record={brief,record}`、push `GAME_SETTLE` pending、`state="PENDING"`；**不写 outer**。真正写 outer（record/bank/bp/buff/collect）只在后续 `gameSettle`。响应 `SEC.GIVEUP`（player+record），并把响应副本里的 record 裁成 `{brief}`。
8. 未找到任何 `createGame`/`finishEvent` 响应夹具（全仓 grep `GAME_INIT_RELIC` 命中 0），B/C 的逐字节期望值由内容包 + TS 初始化代码合成，置信度中高，需一次真实抓包验收。

## §A 五路由的请求 / 响应 / 错误语义

### A.1 通用响应骨架（所有 rlv2 业务路由）

```jsonc
// response.ts:86-171 rlv2Response()
{
  "result": "ok",            // 可选 extra，仅 giveUpGame 等显式传
  "pushMessage": [ ... ],    // 仅非空才带
  "playerDataDelta": {
    "modified": {
      "...base.modified": "...",
      "rlv2": { "current": { /* 8 节，按 section 过滤 */ }, "outer": { /* 仅 outerKeys 指定 */ } }
    },
    "deleted": "base.deleted"
  }
}
```

- section 表（`response.ts:33-46`）：`ALL=undefined（全 8 节）`、`CORE=[player,inventory,record,buff]`、`CORE_MAP_MODULE=[player,map,module,record,buff]`、`RECRUIT_SET=[player,inventory,record]`、`GIVEUP=[player,record]`；另有 TICKET/RECRUIT_CHAR/PLAYER/RECRUIT 等。
- current 八节固定为 `player,map,inventory,troop,buff,module,record,game`（`logic.ts:840-857 writeCurrentView`）；`player` 是状态机对象，JSON 序列化走 `status.toJSON()` 默认 `includeInternal=false`，**不带 runProgress/runResult/buffSnapshot/innerMission**（`status.ts:443+`）。
- outer 只在 `outerKeys` 非空时输出，且取 `outer[当前主题]` 的指定键（`response.ts:134-148`）。
- 黑流树海（isBlackstream）且 `cursor.zone>0` 时，输出里 cursor.zone/trace[].zone **加 999**（`response.ts:108-132`）；标准主题不偏移。
- pending 元素的 JSON 形状固定为 `{index:"e_N", type:"GAME_INIT_*", content:{...}}`（`events.ts:668-674`；index getter `events.ts:353-382`）。

### A.2 逐路由表

| 路由 | 请求体（schema 行号） | 成功响应 | 错误语义 |
|---|---|---|---|
| `POST /rlv2/createGame` | `{theme:string, mode:string, modeGrade:number, predefinedId?:string\|null, activityId?:string\|null}`（rlv2.schema.ts:29-38） | 200；SEC.ALL；outerKeys=`["record","monthTeam"]`；pushMessages（仅 rogue_6 有 `rlv2ScrapLimit`） | 422 `{result:-1,message}`（validate-body.ts:30-57）；400 `{status:1,msg,code:"RLV2_THEME_UNKNOWN"\|"RLV2_MODE_GRADE_UNKNOWN"}`（game-init.ts:168-185；errors.ts:16-33；app.ts:178-206） |
| `POST /rlv2/chooseInitialRelic` | `{select:string}`（rlv2.schema.ts:41） | 200；SEC.CORE；无 extra | 仅 422（select 缺失/非字符串）。**无 pending/非法 select 时静默 no-op**（game-init.ts:519-536），无业务错误码 |
| `POST /rlv2/chooseInitialRecruitSet` | `{select:string}`（rlv2.schema.ts:46） | 200；SEC.RECRUIT_SET（player/inventory/record，不含 buff/troop） | 422；无对局 400 `{status:1,code:"RLV2_NO_ACTIVE_GAME"}`（game-init.ts:557-561 → logic.ts:1173-1179）；tickets 已非空/无 initRecruit → 静默 no-op |
| `POST /rlv2/finishEvent` | `{}`（rlv2.schema.ts:81；body 被忽略，routes:316-334） | 200；`state==="WAIT_MOVE"` → SEC.CORE_MAP_MODULE，否则 SEC.CORE；pushMessage 非空才带 | 无对局 → **HTTP 200** `{result:1, ...全量 current}`（rlv2MissingParam，routes:178-180/192-194）；无其它业务错误 |
| `POST /rlv2/giveUpGame` | `{}`（rlv2.schema.ts:26） | 200；SEC.GIVEUP（player+record）；extra `{result:"ok"}`；响应副本 record 裁成 `{brief}`（routes:198-220） | 无对局 → 200 `{result:1}`（同上，**不是 400**） |

补充：
- `chooseInitialExploreTool`（`{select:string}`，schema:51）仅在有 `GAME_INIT_EXPLORE_TOOL` pending 时有效（深入调查主题），路径同 RELIC：取 items、发道具、removePending、`state="WAIT_MOVE"`（game-init.ts:638-649）。S1 标准主题无此 pending。
- `gameSettle` 不属于 S1，但 giveUp 之后客户端必调它收尾（routes:230-243，outerKeys=`["record","bank","buff","bp","collect","mission","activity"]`）。
- 校验失败示例：`validateBody` 返回 **HTTP 422**，体为 `{"result":-1,"message":"<zod 首条 message><路径>"}`，不进入 handler；`GameError` 统一转 `{"status":1,"msg":...,"code":...}`，HTTP 状态默认 400。

## §B createGame 后的 current 初始树（逐节）

以下为 fresh 账号（`outer[theme].record` 空、support=false、legacy=[]、科技树未解锁）、rogue_1 NORMAL grade0 的响应 `current`。证据：`game-init.ts:155-320`、`status.ts:271-428`、`inventory.ts:185-199/999-1008`、`troop.ts:110-138`、`buff.ts:150-172`、`module.ts:118-169/292-344`。

```jsonc
{
  "player": {
    "state": "INIT",
    "property": {
      "exp": 0, "level": 1, "maxLevel": 10,
      "hp": { "current": 4, "max": 4 },
      "gold": 6, "shield": 0, "capacity": 6,
      "population": { "cost": 0, "max": 6 },
      "conPerfectBattle": 0, "hpShowState": "NORMAL"
    },
    "cursor": { "zone": 0, "position": null },
    "trace": [],
    "pending": [
      { "index": "e_0", "type": "GAME_INIT_RELIC",     "content": { "initRelic":   { "step": [1,3], "items": { "0": {"id":"rogue_1_band_1","count":1}, "1": {"id":"rogue_1_band_2","count":1}, "...": {}, "9": {"id":"rogue_1_band_10","count":1} } } } },
      { "index": "e_1", "type": "GAME_INIT_RECRUIT_SET","content": { "initRecruitSet": { "step": [2,3], "option": ["recruit_group_1","recruit_group_2","recruit_group_3","recruit_group_random"] } } },
      { "index": "e_2", "type": "GAME_INIT_RECRUIT",   "content": { "initRecruit": { "step": [3,3], "tickets": [], "showChar": [], "team": null } } }
    ],
    "status": { "bankPut": 0 },
    "toEnding": "ro_ending_1",
    "chgEnding": false
  },
  "map": { "zones": {} },
  "inventory": {
    "relic": {}, "recruit": {}, "trap": null, "consumable": {}, "exploreTool": {},
    "stashRecruit": [], "stashRecruitLimit": 3
  },
  "troop": { "chars": {}, "expedition": [], "expeditionDetails": {}, "expeditionReturn": null, "hasExpeditionReturn": false },
  "buff": { "tmpHP": 0, "capsule": null, "squadBuff": [] },
  "module": {},
  "record": { "brief": null },
  "game": {
    "mode": "NORMAL", "predefined": null, "theme": "rogue_1",
    "outer": { "support": false, "legacy": [] },
    "start": 1763000000, "modeGrade": 0, "equivalentGrade": 0
  }
}
```

逐节说明：
- **player**：`status.create()`（status.ts:364-428）按 `(modeGrade??0)==game.modeGrade && predefinedId==game.predefined && modeId==game.mode` 在 `details[theme].init` 里选行；找不到时 initConfig getter 抛 `RLV2_UNKNOWN_THEME`（但 createGame 已先自查，见 §A）。state 置 `"INIT"`；cursor 重置 zone0/position null；trace=[]；pending 由随后 `rlv2:create` 事件链填充；`status={bankPut:0}`；`chgEnding=false`；`toEnding` 固定 `ro_ending_1`（isPhantom(theme)，phantom-rules.ts:93）。**property.level/exp 不被 create() 重置**（保持 init() 的 1/0 或上一局残留值）。
- **map**：`{zones:{}}` 空对象（进层时才生成第一张图）。
- **inventory**：`stashRecruitLimit` 由 `stashBaseLimit(theme)=isJiyuan(rogue_5)?ROGUE5_STASH_LIMIT_BASE:3` 再按 `gameConst.recruitStashMinNum/MaxNum` 夹取；rogue_1 两个常量为 0 → 3（inventory.ts:211-219）。
- **troop**：`hasExpeditionReturn` 只在 createGame 显式写 false（game-init.ts:251-257）；troop.create 本身不写该字段（troop.ts:110-115）。
- **buff**：`{tmpHP:0,capsule:null,squadBuff:[]}`，随后 `buff.applyBuffs([difficultyBuffs(theme,modeGrade)])`（game-init.ts:315-319）。注意 `buff.create()` 还会先应用 `outer[theme].buff.unlocked` 的 outbuff（buff.ts:150-172）：官服注释给了实例——科技树解锁 `outbuff_22` 后初始 capacity=7（init 6 + 可携带+1），见 `app/game/excel/buff-key-registry.ts:523-537`。
- **module**：按主题 moduleTypes 建管理器后 toJSON。rogue_1 `moduleTypes=[]` → `{}`。其余主题键：rogue_2 `{san:{sanity:100},dice:{id:<内容包首个骰子>,count:1}}`；rogue_3 `{totem:{totemPiece:[],predictTotemId:"rogue_3_totem_B_E2"},vision:{value:0,isMax:false},chaos:{value:0,level:0,curMaxValue:4,chaosList:[],predict:"",deltaChaos:{dValue:0,preLevel:0,afterLevel:0,dChaos:[]},lastBattleGain:0}}`；rogue_4 `{fragment:{...},disaster:{curDisasterId:null,disperseStep:0},nodeUpgrade:{nodeTypeInfoMap:{}}}`（fragment/disaster/node_upgrade 的 toJSON 直接读 player.current.module，缺省即空容器，modules/*.ts）；rogue_5 `{copper:{bag:{},redrawCost:2,redrawFreeze:3,redrawFreezeCnt:0,forcedRerollUses:{},exchangeTransformed:[],drawTimes:0,lowOnlyDraws:0},wrath:{wraths:[],newWrath:-1},sky:{zones:{},activeZone:null,...}}`（candle 模块 toJSON 返回 `{}`，键被 module.ts 跳过）；rogue_6 `{gridZone:{...},weather:{currentMain,currentSub,eye,effectArea:{},weatherStep},scrap:{activeVehicle,inventory:{},limit}}`。
- **record**：服务端 current 为 `{brief:null}`；其中 `brief` 是该局结算摘要占位。
- **game**：`mode`（CHALLENGE 且预定义行为空时被强制改 NORMAL，game-init.ts:206-210）、`predefined:args.predefinedId??null`、`theme`、`outer:{support:hasReachedZone3(...), legacy:[...]}`、`start:now()`、`modeGrade`、`equivalentGrade:modeGrade`；`activityId` 非空才写 `activity`。
- **outer（响应裁剪部分）**：`outerKeys=["record","monthTeam"]`。fresh 账号 ensureOuterTheme 只建 `record={last:0,stageCnt:{},bandCnt:{},bandGrade:{},legacy:[]}`（game-init.ts:408-413），`monthTeam` 未初始化 → 响应 outer 只有 `{theme:{record:...}}`。outer 其余键（bank/bp/buff/mission/collect）在 createGame 时也会被 ensureOuterTheme 初始化，但**不在本路由下发**。
- **pending 生成顺序**（events.ts:261-347）：`supportEnabled=game.outer.support`、`giftEnabled=legacy buffs 含 init_gift`、`exploreToolItems=challengeExploreToolItems(theme,mode)`；`totalStep=(support?4:3)+(gift?1:0)+(exploreTool?1:0)`。依次 RELIC → GIFT → SUPPORT → RECRUIT_SET → RECRUIT → EXPLORE_TOOL。fresh rogue_1：无 gift/support/exploreTool → totalStep=3 → 正好 §B 的 3 条。step 值形如 `[1,3]`、`[2,3]`、`[3,3]`（客户端进度条用，服务端第二项=totalStep）。
- **分队过滤**：GAME_INIT_RELIC 的 items 由 `outer[theme].collect.band` 决定：band 键为 undefined（从未记录）→ 全给；否则只给 `state===1` 的分队。rogue_1 初始 10 个分队（`rogue_1_band_1..10`，见 §C init 行）。

## §C 初始数值的精确公式与期望值

### C.1 公式

```
initRow = details[theme].init.find(r =>
            (r.modeGrade ?? 0) === args.modeGrade &&
            r.predefinedId === (args.predefinedId ?? null) &&
            r.modeId === args.mode)           // status.ts:364-428 / logic.ts:247-262
property.hp.current = property.hp.max = initRow.initialHp ?? 0
property.gold                       = initRow.initialGold ?? 0
property.capacity                   = initRow.initialSquadCapacity ?? 0
property.population.max             = initRow.initialPopulation ?? 0
property.population.cost            = 0
property.shield                     = initRow.initialShield ?? 0
property.conPerfectBattle           = 0
property.maxLevel                   = 10
property.level / property.exp       = 不重置（沿用 1 / 0）
```

随后叠加：
1. **科技树 outbuff**（outer.buff.unlocked → `RoguelikeConsts[theme].outbuff`，buff.ts:150-172）—— 可改 capacity/hp 等；未解锁账号无影响。
2. **模式 buff**（`RoguelikeConsts[theme].modebuff[modeGrade]`，buff.ts:166-172）；rogue_1 全难度 `MODEBUFF={}`（roguelike_consts_gen.ts:205-207）。
3. **难度文本**（`details[theme].difficulties`，`modeDifficulty==mode`、`grade 1..modeGrade`，拼 ruleDesc+addDesc 后 `parseDifficultyText`，buff.ts:185-208+）：**不解析**"初始目标生命上限-N"（init 行已预扣，避免双扣）；解析"可同时部署人数-N"→deploy_limit_add、"招募N星希望消耗+N"→recruit_hop_cost、"进入下一区域损失N%源石锭"→zone_gold_loss_percent、"零件箱初始容量-N"→scrap_limit_add、"初始灯火-N"→light_add；敌人属性类不处理（客户端战斗内应用）。**grade0 无难度修正**（rogue_1 NORMAL grade0 的 ruleDesc 仅为"古堡的威胁不容小觑"，无数值）→ 等级 0 时无属性追加。

### C.2 rogue_1 NORMAL grade0 期望值（新账号）

`property = { exp:0, level:1, maxLevel:10, hp:{current:4,max:4}, gold:6, shield:0, capacity:6, population:{cost:0,max:6}, conPerfectBattle:0, hpShowState:"NORMAL" }`

内容包依据（`roguelike_topic_table.json` → `details.rogue_1.init`，共 37 行）：NORMAL grade0..15 全部 `initialHp=4, initialPopulation=6, initialGold=6, initialSquadCapacity=6, initialShield=0, initialMaxHp=0, initialKey=0, initialBandRelic=[rogue_1_band_1..10], initialRecruitGroup=[recruit_group_1,recruit_group_2,recruit_group_3,recruit_group_random]`。
同主题其它行（S1 不展开）：EASY grade0 `hp4/pop6/gold8/cap6`；MONTH_TEAM `month_team_1..8` `hp8/pop0/gold16/cap6/band5/无 group`；CHALLENGE 12 行（如 `challenge_01 hp8 pop0 gold8 cap4 band5`、`challenge_02 hp1 pop6 gold8 band1`、`challenge_03 hp4 pop6 gold32`、`challenge_04/05 hp4 pop8 gold8 cap8 band7`、`challenge_11 hp8 pop18 gold16 cap8`、`challenge_12 hp16 pop12 gold32 cap6`）。
rogue_1 `gameConst` 相关：`initSceneName=林间小径`、`hpItemId=rogue_1_hp`、`goldItemId=rogue_1_gold`、`populationItemId=rogue_1_population`、`squadCapacityItemId=rogue_1_squad_capacity`、`expItemId=rogue_1_exp`、`recruitStashMinNum=0/recruitStashMaxNum=0`、`bankMaxGold=999`、`portalZones=[portal_zone_1..4]`。

## §D chooseInitialRelic / chooseInitialRecruitSet 的状态变更与校验

### D.1 chooseInitialRelic（game-init.ts:519-555；relic.ts:96-144）

顺序：
1. `findPending("GAME_INIT_RELIC")`；无 → **直接 return，不报错**。
2. `relic = content.initRelic.items[args.select]`；无 → return（非法 select 幂等）。
3. 记 `_bandId = relic.id`；`grantedId = pickBandGrant(theme, relic.id)`：岁影回音（rogue_5）`rogue_5_band_23` 会随机成 `^bandId_\d+$` 变体（:548-555）；其余主题 grantedId=relic.id。
4. `inventory._relic.gain([{id:grantedId,count:relic.count}])`：先 `buff.apply` 该藏品 buffs（relic.ts:96-108）；**分队藏品不推 rlv2GotRandRelic**（:129-136，分队不是随机藏品）；写入线格式 `inventory.relic["r_"+n]={index:"r_N",id,count,ts:now()}`（:138-144）。
5. `removePending(GAME_INIT_RELIC)`。
6. 响应 SEC.CORE（player/inventory/record/buff）——注意 player 里 pending 已少 1 条，inventory.relic 多 1 条，buff 可能因藏品 immediate_reward 变化。

校验特点：只校验 pending 与 select 键存在；**不校验 select 是否已被选过、不校验 pending 顺序**；重复调用因 pending 已删而安全 no-op。

### D.2 chooseInitialRecruitSet（game-init.ts:557-636；recruit.ts:926-939）

顺序：
1. `theme = activeTheme()`：current.game 为空 → `GameError 400 "当前没有进行中的集成战略对局" / RLV2_NO_ACTIVE_GAME`（logic.ts:1173-1179）。
2. `findPending("GAME_INIT_RECRUIT")`；无 → return。
3. 若 `content.initRecruit` 为空或 `tickets.length>0` → return（**幂等**：重复请求不会重复发券）。
4. `removePending("GAME_INIT_RECRUIT_SET")`（注意移除的是 RECRUIT_SET，RECRUIT 保留到 finishEvent 消费）。
5. 按 select 生成 3 张券：
   - `recruit_group_random` → `[theme_recruit_ticket_5star, theme_recruit_ticket_quad_melee, theme_recruit_ticket_quad_ranged]`，三张都在内容包才采用，否则回退随机；
   - MONTH_TEAM 的 `recruit_group_m\d+` → 随机 2 张；
   - 其它 group → `data/rlv2/recruit-groups.json` 职业映射生成 `theme_..._recruit_ticket_<profession>` 补足 3；
   - 都不命中 → 随机 3 张。
6. 每张 emit `rlv2:recruit:gain [ticketId,"initial",0]` → 线格式 `inventory.recruit["t_"+n]={index:"t_N",id,state:0,list:[],result:null,from:"initial",mustExtra:0,needAssist:true,ts:now()}`。
7. 收集 inventory.recruit 中 `from==="initial"` 的 index，emit `rlv2:choose_init_recruit_set` → 写 `GAME_INIT_RECRUIT.content.initRecruit.tickets=[index...]`（events.ts:161-164）。
8. 响应 SEC.RECRUIT_SET（player/inventory/record）。

校验特点：非法 select 不报错（走随机回退）；无对局才 400；发券不校验招募票池上限/重复。

## §E finishEvent 状态机（初始 → 进层）

证据：`event.ts:78-171`（主流程）、`event.ts:189-243`（进层辅助）、`events.ts:146-352`（pending 语义）、`map.ts:140+`（rlv2:zone:new 监听）。路由层：`rlv2.routes.ts:316-334`。

### E.1 初始分支（`current.player.cursor.zone === 0`）

循环消费 pending 直到可进层：
1. `top = pending[0]`。
2. `top.type === "GAME_INIT_GIFT"` → emit `rlv2:get:items`（content.initGift.items）+ takePending，继续循环。
3. `top.type === "GAME_INIT_RECRUIT"` → takePending，并过滤掉 pending 里残留的 RECRUIT 事件（防止重复招募），继续。
4. `top.type` 为其它 `GAME_INIT_*`（SUPPORT、RECRUIT_SET）→ `state="INIT"` 并 **return**（这两个必须有专用接口：SUPPORT 走 `selectChoice`，RECRUIT_SET 走 `chooseInitialRecruitSet`）。
5. `top.type === "RECRUIT"` → takePending，继续。
6. 消费后若 pending 仍有 `GAME_INIT_*` → `state="INIT"` return。
7. 清理残留招募票：只保留 `state==2 && result` 的票（即已招募成功的），其余删除。
8. 进层：
   - `setZone(rogue2EntryZone(mgr))`：默认 1；MONTH_TEAM 按 `monthSquad[].zoneId`（如 zone_3 → 3）。**黑流树海会另算入口**（S1 不展开）。
   - `setPosition(null)`；
   - `grantChallengeRelics()`（CHALLENGE 预定义开局藏品，普通局无操作）；
   - emit `rlv2:zone:new [cursor.zone]` → **触发生成当前层地图**（map.ts:140-1041）；
   - `emitSpecialOperatorZone()`（特殊干员/zone 效果）；
   - `startPos = locateStartNode()`：标准主题在 `map.zones[zoneKey(cursor.zone)].nodes` 中找 `type === ROGUE6_NODE.GLADE (268435456)` 的节点；找到则 `setPosition(startPos)`（见 §F 风险：TS 生成器不产 GLADE，标准主题大概率为 null）。
   - rogue_6（gridZone）：起点节点 `state=2`、`needConfirmStepZero=false`，push `rlv2NodeChange`（同列其它节点列表）。
   - `pushTrace({zone: cursor.zone, position: cursor.position})`（trace 首条，之后每次移动/进层追加）。
9. `state="WAIT_MOVE"`。
10. 退出后路由按新 state 选择响应节：此时 WAIT_MOVE → **CORE_MAP_MODULE**（player, map, module, record, buff）。pushMessage 若事件链产生（如 get:items 回执）随响应带出。

**要点**：初始 finishEvent 一次调用最多消费到"可进层"为止；只要 pending[0] 是 GAME_INIT_SUPPORT/RECRUIT_SET 就停在 INIT，不自动跳步。地图生成在进层那一刻，所以 createGame 响应里 `map.zones` 是空对象，finishEvent(initial) 响应里才有 zone1。

### E.2 非初始分支（`cursor.zone > 0`）

- `pending[0].type` 为 `BATTLE` / `RECRUIT` / `BATTLE_REWARD` → return（这些由战斗/招募路由自行消费）。
- 否则 takePending；pending 空时 `gridZone.completeCurrentNode()`（rogue_6 专用）。
- `checkZoneEnd()`：当前节点 `zone_end` 且状态满足 → 进层/结算（S2+ 范围，S1 不展开）。
- 非黑流树海：`setPosition(null)`（层间移动清位置）。
- 结算中（settling）→ `state="END"`；否则 `state = pending.length ? "PENDING" : "WAIT_MOVE"`。

### E.3 无对局行为

路由先查 `current.game`；无 → `rlv2MissingParam`：HTTP 200、`{result:1}` + SEC.ALL 全量 current（此时 current 是空局/占位结构）。**不要按 400 处理**。

## §F zone1 地图：wire 形状与生成算法

### F.1 wire 形状（官方抓包为准）

```jsonc
// current.map
{
  "zones": {
    "1000": {                          // 键=区域索引（zone_1 → 1000）；TS 生成器却写 "1"，见 F.4
      "id": "zone_1",
      "index": 1000,
      "nodes": {
        "0":   { "index":"0",   "pos":{"x":0,"y":0}, "next":[{"x":1,"y":0}], "type":1, "stage":"ro1_n_1_1", "visibility":0, "fts":1666488781 },
        "100": { "index":"100", "pos":{"x":1,"y":0}, "next":[{"x":2,"y":0}], "type":32, "visibility":0 },
        "101": { "index":"101", "pos":{"x":1,"y":1}, "next":[{"x":2,"y":0}], "type":32, "visibility":0, "fts":... },
        "200": { "index":"200", "pos":{"x":2,"y":0}, "next":[{"x":3,"y":0}], "type":32, "visibility":0 },
        "201": { "index":"201", "pos":{"x":2,"y":1}, "next":[{"x":3,"y":0}], "type":32, "visibility":0 },
        "202": { "index":"202", "pos":{"x":2,"y":1}, "next":[...], "type":32, "visibility":0 },   // 抓包存在，模板没有
        "300": { "index":"300", "pos":{"x":3,"y":0}, "next":[], "type":8, "visibility":0, "zone_end":true }
      },
      "variation": [],
      "type": 0
    }
  }
}
```

- 节点固定字段：`index`（字符串，`${x*100+y}`）、`pos{x,y}`、`next[{x,y}]`、`type`（位标志）、`visibility`（0 未探明；客户端已探索节点会带 `fts`）。战斗节点另有 `stage`；层尾节点 `zone_end:true`；模板里可有 `type:0`。
- unsigned 位标志常见值：`1`=普通战斗、`2`=精英战斗、`32`=不期而遇（INCIDENT）、`8`/rogue_1 商店（`shopType=theme!=="rogue_1"?4096:8`）、wish 节点（`wishType=theme!=="rogue_1"?512:64`）、`4/16/128/256` 等主题专属；`268435456 (0x10000000)`=GLADE 起点标记（rogue_6 专用）。
- zone 体：`id:"zone_N"`、`index`（TS 写层号；官方抓包 1000 起）、`nodes`（对象，键=index 字符串）、`variation`（主题变体列表）、`type`（0）。
- 真实样本：`D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/rlv2_zones.json` 为官方抓包——rogue_6 键 `1000..1006`；**rogue_1 键 `1000..1003`，id `zone_1..zone_4`，index 1000..**；rogue_1 zone_1 节点 `{0,100,101,200,201,202,300}`（4 列），zone_2 `{0,1,100,101,200,201,202,300,301}`，zone_3 起列数继续增长。`rlv2_zone_template.json`=`{id:zone_1,index:1000,nodes:{0,100,101,200,201,300},variation:[],type:0}`（6 节点模板）。
- 旧存档（`D:/develop/ref/DoctoratePy/data/user/rlv2.json`，2022 rogue_1）：`map.zones` 仅键 `"1"`，zone_1 有 33 节点、x=0..7 共 8 列 → 旧实现（opendoctoratepy）用层号键且旧版第Ⅰ层不是固定 4 列。

### F.2 TS 生成算法（map.ts:140-1041）

1. 触发：`rlv2:zone:new`（event.ts:132）→ `generate([cursor.zone])`；`create()` 只置 `zones={}`（map.ts:86-88）。
2. 常量：`maxX = isZone1 ? 3 : zone*2`（:632）；`yMax=[0,2,3,4,4,4,4,4,4]`（:571）；每列节点 y 数由 `ySize = mapIndex(yMax[zone], "y_size", zone, x)+1` 决定（:775）。
3. 随机列（仅 `x < 2` 且非 zone1 固定布局时；zone1 有 `if (isZone1 && !layout && x >= 2) continue`，:769）：按权重抽 `type`——基础 `{1:60, 2:15, 32:20, wishType:20}`，zone>1 追加 REST 与主题专属权重（:496-519）；x>0 时把 shop 权重 10 一次性加入（:785-788）；战斗节点从 `normalList/eliteList` 抽 `stage`（:808-814）。
4. 节点对象：`{index:`${x*100+y}`, pos:{x,y}, next:[], type, visibility:0, refresh:{usedCount:0,count:99,cost:1}}`（:799-806）；战斗节点加 stage。
5. zone1 固定节点（:837-872；`layout` 为空时的 `isZone1` 分支）：
   - `"200"`：pos{2,0}、next[{3,0}]、type=INCIDENT(32)；
   - `"201"`：pos{2,1}、next[{3,0}]、type=32；
   - `"300"`：pos{3,0}、next[]、type=shopType（rogue_1=8）、`zone_end:true`。
   随后 `nodesByX[2]=[0,1]`、`nodesByX[3]=[0]`。
6. 连边（:874-910）：对每个节点向 x+1 列候选 y-1/y/y+1 建边，`k=min(2,candidates)`，用 `seedShuffle(..., "map","shuffle",zone,x,y)` 洗牌后取前 k（:888-894）；同列纵向 `y→y+1` 以 30% 概率加边，其中 50% 边带 `key:true`（:897-909）。
7. 可达性补边（:912-978）：只统计横向出/入度；x=0 无出边→连最近 x+1 节点；末列无入边→补前一列最近邻；中间列缺入/缺出分别补最近邻。
8. 收尾：next 按 (x,y) 排序（:1021-1028）；`zones[id]={id:`zone_${id}`,index:id,nodes,variation: isPhantom(theme)?visionIds:samiZoneVariationList(...)}`（:1030-1040）；toJSON `{zones}`（:1050-1054）。
9. 种子：地图随机用 `seedShuffle`（按 "map"/"shuffle"/zone/x/y 派生），种子源自 `createGame` 的 `gameSeed()`（game-init.ts:265）→ 同一 `_gameSeed` 可复现整局地图。

### F.3 zone1 期望形态（rogue_1，参考实现互证）

`D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py:2496-2770 getMap_new`：列数 `range(0, zone*2)`；zone1 固定 `z1_node` 类型不期而遇（ro5 为商店）、末列商店（ro5 为特殊）；200/201 next `[{x:3,y:0}]`、300 next [] 且 zone_end；边算法与 TS 相同（横向最多 2 条、纵向 30%、key 50%、连通性补边、next 排序）。→ zone1 = **4 列（x=0、1 随机；x=2 固定 200/201；x=3 固定 300）**，节点总数 6~7（模板 6）。

### F.4 未决风险（S1 实现前必须抓包复核）

- **map.zones 键**：TS `map.ts:1030-1040` 写 `index:id`（层号），但 `locateStartNode`（event.ts:209-233）标准主题却按 `toZoneKey(cursor.zone)`（`zone-key.ts:20-42`，`ZONE_INDEX_BASE=1000`，注释"官方层1→1000"）查 `zones["1000"]`；`battle.ts:401`、`grid_zone.ts:504` 注释也写"官服 map.zones 键=区域索引 1000+"。官方抓包与参考实现（rlv2_zones.json / opendoctoratepy）证实 **1000+ 区域索引**。⇒ 我们实现 S1 应按官方抓包用 `1000+` 键，但需一次真实 createGame→finishEvent 抓包把 zone1 的 zones 键与 cursor.zone 偏移定死（并检查 response.ts:108-132 的 +999 是否只对黑流树海生效）。
- **zone_1 节点数**：官方抓包 rogue_1 zone_1 有 202（x=2,y=1），而模板/TS 固定形状只有 200/201（x=2,y=0/1）。202 是随机补列还是版本差异未证实；若我们按 TS 固定 6 节点，可能与官方客户端 UI 布局仍有差异（客户端大概率按 nodes 渲染，不强制模板）。
- **起点标记**：标准主题节点集合里无 GLADE（268435456），TS `locateStartNode` 对标准主题返回 undefined ⇒ 进层后 `cursor.position=null`。官方是否也如此、还是标准主题另用 0 节点/最左列作起点，需抓包看 finishEvent 响应的 cursor.position。
- **y 上限**：`yMax=[0,2,...]` 与 `ySize=...+1` 的精确含义（2 是最大 y 还是最大列数）在 zone1 随机列上未实测；按抓包列高（x0 1 个、x1 2 个、x2 2~3 个）复核。

## §G giveUpGame 语义

证据：`rlv2.routes.ts:198-220`、`game-init.ts:131-153`、`settle.ts:185-358`、`settle.ts:578+`。

1. **无对局**：路由先 `rlv2NoActiveRun` 判定 → HTTP 200 `{result:1}` + SEC.ALL 全量 current（**不是 400**；`giveUpGame()` 内部的 activeTheme 400 只是竞态兜底）。
2. **有对局**：
   - `clearPending()`（丢弃当前未消费事件）；
   - `markRunResult("giveup")`；
   - `buildSettlement(true,0,"")`：算 `brief`（level/over/success/ending/theme/mode/predefined/band/startTs/endTs/endZoneId/endProperty...）、`record`（cntZone/cntBattle*/cntArrivedNode/cntRecruitChar/cntKillEnemy/cntShopBuy/cntPerfectBattle/troopChars/cntArrivedNodeType/relicList/capsuleList/activeToolList/exploreToolList/zones[{index,zoneId,variation}]/legacyList/scrapCounter/copperCounter...）、`buffBankPut`；函数内**不写 outer**；
   - update 写 `current.record={brief,record}`（其余 player/map/inventory/troop/buff/module 保持原状）；
   - push `GAME_SETTLE` pending：`content={success:0, result:{brief,record,buffBankPut}, detailStr, popReport:false}`；
   - `state="PENDING"`。
3. **响应**：SEC.GIVEUP（player+record）+ `{result:"ok"}`；响应构造时把副本 `current.record` 裁成 `{brief}`（`record` 完整内容不下发，避免大包）——注意只裁响应副本，服务端存档仍是 `{brief,record}`。
4. **outer 是否写**：否。outer 的 record/bank/bp/buff/collect/endBook 等只在后续 `gameSettle` 的 commitGameSettle 里写（`settle.ts:578+`），之后 current 各节置 null。⇒ giveUp 之后、gameSettle 之前，服务端仍保留完整 current（客户端放弃结算页需要）。
5. 与 finishEvent 的关系：giveUp 后 `player.state="PENDING"`、pending[0] 是 GAME_SETTLE；再调 finishEvent 会走到非初始分支（不消费 GAME_SETTLE，由 gameSettle 收尾）——S1 建议按官方顺序实现：giveUpGame → 客户端展示 → gameSettle。

## §H 未验证项 / 风险 / 建议补证清单

| # | 项 | 现状 | 置信度 | 建议 |
|---|---|---|---|---|
| 1 | map.zones 键（1000+ vs 层号） | TS 自相矛盾；官方抓包=1000+ | 官方强 / TS 弱 | 抓一次 createGame→finishEvent 响应定死；实现按 1000+ |
| 2 | 标准主题起点/cursor.position | TS 生成器无 GLADE → 大概率为 null；官方未知 | 弱 | 同上抓包看 cursor.position 与起点节点 |
| 3 | zone_1 202 节点 | 官方抓包有、模板/TS 无 | 中 | 抓包复核；客户端按 nodes 渲染，可不强行复制 |
| 4 | createGame 初值逐字节 | init 行+TS 初始化合成，无响应夹具 | 中高 | 用真实账号抓 createGame 响应做 golden |
| 5 | property.exp/level 跨局残留 | create() 不重置；官方 createGame 响应无证据 | 中 | 抓跨局 createGame；若官方恒 1/0 则 create 时应显式重置 |
| 6 | 初始 capacity 科技树加成 | 官方注释实例 7 = init6+outbuff_22 | 中 | 按 outer.buff.unlocked 决定；抓已解锁账号 |
| 7 | CHALLENGE 预定义 / 深入调查 exploreTool | 仅知 pending 生成分支与 holdings 应用 | 中 | S1 可先只做标准主题 |
| 8 | createGame 重复调用 | TS 直接覆盖 current；官方是否拒绝未知 | 弱 | 抓包/文档；建议我们拒绝已有 active run（400）或按官方 |
| 9 | pending index 连续性（e_N） | TS 用 _index 自增，跨请求持久化在 current.player.pending | 中 | 抓连续两次响应验证 index 不变 |
| 10 | chooseInitialRelic 非法 select | TS 静默 no-op；官方错误码未知 | 中 | 抓非法请求（结果:1 还是 200 空） |
| 11 | finishEvent 初始响应 pushMessage | TS 事件链可能产生 get:items 回执 | 中 | 抓 createGame→连续 finishEvent 的完整 delta |
| 12 | rogue_6 特殊开局（scrapLimit pushMessage/GRID_ZONE 起点 state=2） | 仅代码注释 | 中 | 非 S1 范围，后续切片 |

建议 S1 实现顺序（服务端）：① createGame（init 行 + 3 pending + game/outer 初始化）→ ② chooseInitialRelic → ③ chooseInitialRecruitSet → ④ finishEvent 初始分支 + zone1 地图生成（先按官方 1000+ 键）→ ⑤ giveUpGame（record.brief + GAME_SETTLE pending，不写 outer）。每一步以本文件的期望 JSON 做 golden，再补真实抓包回归。

## 附录：证据索引（文件:行号）

- 路由：`D:/develop/DoctorateTs/app/game/modules/roguelike/rlv2.routes.ts:178-334`（missingParam 178-180、192-194；giveUp 198-220；createGame 222-228；gameSettle 230-243；chooseInitialRelic 245-253；chooseInitialRecruitSet 255-264；chooseInitialExploreTool 266-274；finishEvent 316-334）
- 响应/节表：`.../response.ts:22-46, 86-171`
- schema：`.../rlv2.schema.ts:26-51, 81`
- 开局/放弃/进层：`.../game-init.ts:131-320, 328-443, 519-555, 557-636, 638-649`；`.../event.ts:78-171, 189-243`
- 状态机/初值：`.../status.ts:264-269, 271-308, 364-428, 443+`；`.../logic.ts:247-262, 820-857, 1173-1179`
- pending/事件：`.../events.ts:146-352, 353-382, 384-525, 593-600, 668-674`
- 库存/部队/模块/buff：`inventory.ts:185-219, 999-1008`；`troop.ts:110-138`；`module.ts:118-169, 292-344`；`buff.ts:150-208+`；`modules/*.ts`（各 toJSON）
- 地图：`.../map.ts:54, 86-88, 140-1041`（常量 490-501/571-588；zone1 固定 837-872；连边 874-910；补边 912-978；收尾 1021-1040）；`.../zone-key.ts:20-42`；`.../battle.ts:401`；`.../grid_zone.ts:504`
- 结算：`.../settle.ts:185-358, 578+`
- 错误/校验：`D:/develop/DoctorateTs/app/core/http/validate-body.ts:30-57`；`app/core/http/errors.ts:16-33`；`app/game/app.ts:178-206`
- 内容包：`D:/develop/DoctorateTs/data/excel/roguelike_topic_table.json`（details.rogue_1.init 37 行、gameConst、modules.*.moduleTypes）；`app/game/excel/roguelike_consts_gen.ts:205-207`（rogue_1 MODEBUFF={}）；`app/game/excel/buff-key-registry.ts:523-537`（capacity=7 注释）
- 抓包/参考存档：`D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/rlv2_zones.json`（官方 zones，1000+ 键）、`.../data/rlv2_zone_template.json`、`D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py:2496-2770`（getMap_new）、`.../data/user/rlv2.json` 与 `.../data/rlv2/rlv2.json`（rogue_6 存档）、`D:/develop/ref/DoctoratePy/data/user/rlv2.json`（旧 rogue_1 存档，层号键）
- 参考实现开局：`D:/develop/ref/opendoctoratepy-ex-public`（Flask 版）与 `DoctoratePy` 的 rlv2 模块（createGame/chooseInitial* 语义，未逐行复核处已标注置信度中）
