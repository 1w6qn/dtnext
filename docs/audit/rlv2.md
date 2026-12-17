# 集成战略 rlv2（27 条路由）语义审计

> 2026-12-13 复核使用内容包 `690cf020` 与 PRTS《集成战略》r448680。萨米入口可见列与可用关卡分开处理，参见[迷雾抓包](../research/rlv2-fog-nodes.md)。[传送门样本](../research/rlv2-move-scene.md)确认选项 2、7 分别对应环境 1、2，选项 8–11 对应环境 3–6 为顺序推定。界园通宝参照 [PRTS 藏钱木盒](https://prts.wiki/w/通宝) 的内容拓展Ⅱ说明，普通节点刷新和随机收藏品权重未经官服样本验证。本轮未执行实机回归。

> **当前对照（2026-12-09）**：以下切片统计有历史口径。`gameSettle` 已接且有隔离结算记录，界园 TAKE_OUT 已有状态与改券入口，傀影已有基础金币奖励；四类未接 Push 与现存证据见[复核索引](../roadmap.md#文档未接项复核)。

> 范围：集成战略已实现路由的行为审计。2026-11-23 新增助战列表、助战招募、存票与取票四条招募券操作，见细节 18。机制按 PRTS Wiki《集成战略》r448680（2026-11-08）校核；助战招募抓包 response102 含 `chars` 与 `playerDataDelta`，优先于反编译类的 delta-only 形状；本次未执行真实客户端回归。
> 方法（五源对照）：契约 `contracts/endpoints.json` + 2.7.71 客户端反编译类（wire 权威）+ 内容包 `roguelike_topic_table` 实测（数据权威）+ 官方真实客户端抓包 `D:/develop/DoctorateTs/reference/tmp/rlv2_*.json`（行为权威）+ 参考实现 `D:/develop/DoctorateTs/app/game/modules/roguelike/`（只作线索）；实现侧读 `crates/dtnext-rules/src/rlv2.rs`、`crates/dtnext-shard/src/lib.rs`、`crates/dtnext-net/src/server.rs`；行为证据来自切片172 探针 `tmp/s174/probe.mjs` 54 断言与本切片 `tmp/s176/probe.mjs`、切片176 `tmp/s178/probe.mjs` 43 断言、切片177 `tmp/s179/probe.mjs` 90 断言、切片178 `tmp/s181/probe.mjs` 37 断言、切片181 `tmp/s182/probe.mjs` 94 断言、切片182 `tmp/s183/probe.mjs` 66 断言、切片183 `tmp/s184/probe.mjs` 71 断言、切片186 `tmp/s187/probe.mjs` 109 断言。
> 判据优先级：**内容包数据 ≈ 官方抓包 > 客户端 wire > 参考实现**。参考实现的错误注释与「官服抓包校准」记录可作为抓包结论的旁证，但不算独立证据。
> 档位：OK=语义与权威依据一致；WEAK=方向对但缺分支/字段/边界；DEV=偏离权威依据；BUG=会造成可见错误结果；MISSING=整块语义缺失。
> 说明：历史切片事实保留原证据口径；本次增补当前招募券 assist/stash 流程与待复核边界。
> 2026-11-16 增补：商店主闭环已接通 `/rlv2/shopAction`、`/rlv2/buyGoods`、
> `/rlv2/leaveShop`、`/rlv2/refreshShop`；详细证据与剩余 WEAK 见
> `docs/audit/rlv2-shop-action-2026-11-16.md`。
> 银行与交易者返回 `/rlv2/bankPut`、`/rlv2/bankWithdraw`、
> `/rlv2/confirmTraderReturn` 也已接通，证据见
> `docs/audit/rlv2-bank-trader-2026-11-16.md`。
> 商店打劫 `/rlv2/shopBattleStart` 已接通：BATTLE(state=0) 前插、商店冻结为
> 战后零价拾取态，并补战后回到 PENDING 商店；证据见
> `docs/audit/rlv2-shop-battle-start-2026-11-16.md`。
> `/rlv2/readEndingChange` 也已接通：清 `player.chgEnding` 并回 `WAIT_MOVE`；
> 证据见 `docs/audit/rlv2-read-ending-change-2026-11-16.md`。
> `/rlv2/setPinned` 已接通：写顶层 `rlv2.pinned`，`null` 表示取消置顶；
> 证据见 `docs/audit/rlv2-set-pinned-2026-11-16.md`。
> `/rlv2/chooseInitialExploreTool` 已接通：CHALLENGE 开局生成工具选项，
> 选择后写 `inventory.exploreTool`；证据见
> `docs/audit/rlv2-choose-initial-explore-tool-2026-11-16.md`。
> `/rlv2/confirmZoneReward` 已接通：消费 `player.zoneReward[itemType]`，用官方
> `deleted` 投影清展示键并回 `WAIT_MOVE`；证据见
> `docs/audit/rlv2-confirm-zone-reward-2026-11-16.md`。
> `/rlv2/rerollNode` 已接通 rogue_4 节点变化：按 `rollNodeData` 换型、扣构想并重选
> 战斗 stage；证据见 `docs/audit/rlv2-reroll-node-2026-11-16.md`。

## 结论先行

| 审计面 | 覆盖路由 | OK | WEAK | DEV | BUG | MISSING |
| --- | --- | --- | --- | --- | --- | --- |
| rlv2（原开局/战斗/招募/结算链 17 条 + 2026-11-16 新增 6 条 + 2026-11-23 招募券 4 条） | 27 | 3 | 24 | 0 | 0 | 0 |

一句话：**27 条路由均无已知 DEV/BUG/MISSING；24 条 WEAK 均有明确边界**。新增招募券四操作因助战资料投影缺少逐字段客户端回归、存票端点无配对抓包而判 WEAK；其它既有边界见下列细节。

TOP 遗留（按优先级）：

1. **giveUpGame 对局中放弃缺结算（WEAK，最高优先）**：官方 `rlv2_giveUpGame_response262.json`（17,636B）= `modified.rlv2.current{player,record}`，`player.state=PENDING`、`pending=[{index:"e_44",type:"GAME_SETTLE",content:{success:0,result:{brief:{...},record,buffBankPut},detailStr,popReport:false}}]`、`current.record={brief}`；我们 `rlv2.rs:520` 只把 `current` 八节置 null。修法在 `gameSettle` 切片：先实现结算摘要（`buildSettlement`）与 `GAME_SETTLE` pending，再把 giveUpGame 改为「写玩家镜像 `_` 结算态 + 八节保留 + 清 pending」。当前不修是因为 `finishEvent`/`gameSettle` 都未实现，提前生成结算页会让客户端进入无法收尾的 PENDING 态。
2. **createGame 的种子模式只落 `game.activity`（WEAK 级差异，但无客户端可达路径）**：官方 `activityId` 用于从 `outer[theme].activity.SEED_MODE[activityId].seed` 取本局预设参数（`rng.ts`）；本仓没有 `/rlv2/setSeed` 路由也没有种子活动数据，拿到 `activityId` 只写进 `game.activity`。等 setSeed 切片一起做，当前不单独判缺陷。
3. **开局随机（分队变体、随机招募组）用 `now+theme+select` 派生种子**：官方用每局 run seed。因为本仓尚无 run seed（setSeed/createGame 未生成），随机只能按请求时刻派生；选择结果本身合法（都是包内合法项），只在「同一请求重放是否同结果」这类审计口径上有差异（WAL 重放用记录里的 `now`，因此重放一致）。随 setSeed 切片替换。
4. **confirmPredict 的 delta 少 `record`/`map` 两节（WEAK）**：官方响应把内容未变的 `record`/`map` 也放回 `modified`；本实现只写 `player`。客户端已持有这两节，行为等价；若要逐字节对拍需照官方重发上下文节，成本极低但收益也低，暂记 WEAK。
5. **battleFinish 的战斗奖励只有空骨架（WEAK，下一片最高优先）**：胜利后官方压入的 `BATTLE_REWARD.rewards` 是「按关卡生成的若干奖励组」，本实现固定 `rewards:[]`、`earn.damage/hp/shield=0`、`show:"1"`，且胜利后不写 `map` 展开。奖励生成只有参考实现单源（`battle.ts:664-1230`），内容包与抓包都无法证实；需在 `chooseBattleReward`/`finishBattleReward` 切片里用抓包反推分组与金币公式，第一百七十八切片已补「消费 + 发奖」（`chooseBattleReward`），但奖励组生成规则仍未回填，空骨架 WEAK 保留。
6. **商店消费闭环已接通（WEAK）**：`moveTo`/`selectChoice`/迷雾/招募/`diceChoice` 已就位，`gameSettle` 已接网；`BATTLE_SHOP` 的 `shopAction`/`buyGoods`/`leaveShop`/`refreshShop` 已由 2026-11-16 切片接通，购买扣费/售罄、回收、离店层末推进、r2 DICE 延迟换货与 direct 刷新均已实现；`shopBattleStart`、银行与 traderReturn 也已接网，商店战会把 pending 切为 `[BATTLE, BATTLE_SHOP]` 并冻结为战后零价拾取态。剩余 WEAK 为 ACTIVE_TOOL/EXPLORE_TOOL/FRAGMENT 精确背包形状、r5/r6 刷新成本、商品类型分布、商店战完整战后连续样本、r3/r5/r6 商店战关卡分层与驮兽离队的实际回包。

7. **finishBattleReward 的层终点分支（WEAK）**：官方 51 份 finish 有 2 份清 BATTLE_REWARD 后立刻转 PENDING（DICE/PREDICT，位于层终点），本实现一律 WAIT_MOVE；需层推进切片按节点 `zone_end` 生成后续事件。

8. **招募链三条（WEAK）**：`activeRecruitTicket` 的候选池随机分布与官服不可逐次对拍（确定性 seed 只保证重放一致）、希望成本曲线为参考实现拟合（内容包无希望表）、`closeRecruitTicket` 的语义与唯一官方样本矛盾（按参考实现口径）；见细节 14 与 R28-R30。

9. **diceChoice 的 REROLL 只重选事件（WEAK）**：不重新生成 mutation/reward/virtue，组特异效果（group9 BAD 追加金币、group5 商店联动、VIRTUE 落库）未实现；生成器仍是占位，探针只能用合成 DICE（见细节 16、R32-R35）。

## 逐路由判定

| # | 路由 | wire（客户端类 / 契约） | 我们的实现 | 判定 | 事实与证据 |
|---|---|---|---|---|---|
| 1 | /rlv2/createGame | `RoguelikeTopicCreateGameRequest`{theme,mode,modeGrade,predefinedId,activityId}（`Assembly-CSharp` dump）；契约 body `{theme:string, mode:string, mode_grade:i64, predefined_id?, activity_id?}`、envelope delta + `pushMessage`（compat） | `rlv2.rs:85-286`；net `server.rs:5331`；shard worker `lib.rs:11805`（WAL op=214，重放 `lib.rs:12376`） | **OK** | 官方抓包 `rlv2_createGame_response92.json`（99,558B，rogue_2/grade15）：`modified` 只有 `rlv2{current,outer}`，`current` 八节顺序 `player,map,troop,inventory,game,buff,record,module`；我们探针 44 项断言与之逐值一致（hp4/gold6/pop6/cap6、`toEnding=ro2_ending_1`、pending 4 条 `step[1,4]..[4,4]`、候选 band 13 个、招募组 4 项、`game{mode,predefined,theme,outer:{support},start,modeGrade,equivalentGrade}`、`map.zones={}`、`module.san=100/dice.count=1`、`outer.record.last=now`）。错误主题/难度 400 且不写档；CHALLENGE 无专属 init 行时归一 NORMAL（`rlv2.rs:97-110`，与 `game-init.ts:203-215` 一致）；`property.level/exp` 跨局保留（`rlv2.rs:118-119`）。细节见「细节 2」。 |
| 2 | /rlv2/chooseInitialRelic | `RoguelikeSelectInitialRelicRequest`{select:string}；契约 envelope delta | `rlv2.rs:288-408`；shard `lib.rs:11852`（op=215，重放 `lib.rs:12418`） | **OK** | 官方 `rlv2_chooseInitialRelic_response94.json`（4,103B）：节 `[player,record,buff,module,inventory]`；`inventory.relic.r_0={index:"r_0",id:"rogue_2_band_22",count:1,ts}`；`module.dice` `{id:"",count:3}`→`{id:"rogue_2_dice_5",count:3}`；`property.maxLevel` 10→11。我们按 pending 里 `GAME_INIT_RELIC` 的 `items[select]` 取 id（`rlv2.rs:305-327`），落 `r_N` 槽（`next_slot_index`），只应用有直接落点的三类 Buff：`set_dice`/`level_limitation_up`/`immediate_reward`（`rlv2.rs:348-393`）；探针断言 r_0=band_22、dice=rogue_2_dice_5、maxLevel=11、pending 消费、重复与非法 select 静默（与参考实现同口径）。未落地的 Buff（`recruit_cost`/`upgrade_cost`/`battle_extra_reward`）属未实现的对局内 buff 注册表，不影响本路由判定，见「细节 3」。 |
| 3 | /rlv2/chooseInitialRecruitSet | `RoguelikeSelectInitialRecruitSetRequest`{select:string}；契约 envelope delta | `rlv2.rs:415-512`；shard `lib.rs:11874`（op=216，重放 `lib.rs:12440`） | **OK** | 官方 `rlv2_chooseInitialRecruitSet_response96.json`（4,527B）：节 `[player,record,inventory]`；`pending` 只剩 `GAME_INIT_RECRUIT` 且 `tickets:["t_1","t_2","t_3"]`；`inventory.recruit.t_1={index,id:"rogue_2_recruit_ticket_tank",state:0,list:[],result:null,ts,from:"initial",mustExtra:0,needAssist:true}`。我们：无局 400（与参考 `RLV2_NO_ACTIVE_GAME` 同口径）、`GAME_INIT_RECRUIT` 缺失或 `tickets` 非空时幂等返回（`rlv2.rs:438-453`）、按 `RecruitGrps.Desc` 中文职业名映射发券（`RecruitGrps` 只有 `Name/Desc/IconId`，没有职业字段——见 `rlv2.rs:1126-1137`）、随机组发 `5star/quad_melee/quad_ranged`、`MONTH_TEAM` 随机 2 张、都不命中随机 3 张职业券（`rlv2.rs:1146-1209`），最后把券 index 写回 `GAME_INIT_RECRUIT.initRecruit.tickets`。探针断言 t_1..t_3 为 tank/caster/sniper、券字段形状逐键一致、重复调用幂等。 |
| 4 | /rlv2/giveUpGame | 客户端 `RoguelikeTopicGiveUpGameResponse` 只有基类 `PlayerDeltaResponse`、无自有字段（⇒ 官方 `result:"ok"` 是客户端忽略的兼容字段）；契约 body 空、envelope delta + `result`（json/compat） | `rlv2.rs:520-537`；shard `lib.rs:11901`（op=217，重放 `lib.rs:12462`） | **WEAK** | 官方两种形状：① 僵尸态（current 八节已 null）`response90.json` 474B / `res_1647.json` 212B = `{result:"ok", modified.rlv2.current: 8 节 null}`；我们与之一致（探针断言八节 null、二次调用 200/"ok"、重启仍清空）。② **对局中** `response262.json` 17,636B = `modified.current{player,record}` + `state=PENDING` + `GAME_SETTLE` pending + `record.brief`；我们未实现（直接清空）。⇒ WEAK，修法见 TOP 1。另：官方僵尸态再放弃仍下发 8 节 null，我们无变化时 delta 为空——客户端无消费点，不单独扣分。 |
| 5 | /rlv2/finishEvent | 客户端 `RoguelikeFinishEventRequest` 空体（`RoguelikeFinishEventResponse` 只有基类 `PlayerDeltaResponse`）；契约 body `{}`、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs:550` `finish_event`（state 机 + seed 派生）；地图 `rlv2_map.rs` `generate_zone`（800 行）；shard `lib.rs:11938`（op=218，重放 `lib.rs:12503`）；net `server.rs:5401` | **WEAK** | zone1 的 `map.zones` 键 `"1"`/`zone.index=1`/节点 `index=x*100+y`/节点字段白名单（index,pos,next,type + 可选 stage/visibility/zone_end）/`next` 排序/终点 `next:[]`/`zone_end` 均按抓包；rogue_2 5 列 7/9 节点、rogue_3 4 列 9/10 节点且非起点列 `type=256+visibility(1/2)`、rogue_1 6 列 13 节点均与 §6.9 canonical 图同构；状态机 rogue_1/2 → `WAIT_MOVE`+`pending=[]`+`cursor{zone:1,position:null}`+`trace=[]`，rogue_3 → `PENDING`+`PREDICT e_6`（与 `res_1061`/`res_1671` 一致）。WEAK = ① 官方响应还含 `record`（`{brief:null}`），我们只写 player+map；② rogue_3 官方改写 `module.totem.predictTotemId`/`vision.value` 并 `deleted.module.chaos.predict`，我们未写；③ rogue_4/5/6 无官方抓包，形状照参考实现投影（rogue_6 仅 single-exit 模板）；④ 重复 finishEvent 官方无抓包，我们回 400。 |
| 6 | /rlv2/confirmPredict | 客户端 `RoguelikeConfirmPredictRequest` 空体（`RoguelikeConfirmPredictResponse` 只有基类 `PlayerDeltaResponse`）；`service-codes.json` 无该 code ⇒ 契约 `surface:"generic"`、body optional-object 空字段、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs` `confirm_predict`（无局/无 PREDICT 双 400）；shard `lib.rs:11969` worker（op=219）+ 重放臂；net `server.rs:5415` 前 | **WEAK** | 官方 15 份 `rlv2_confirmPredict_response*.json`：请求恒空体、响应只有 `playerDataDelta`；`PENDING + pending=[{index:"e_6",type:"PREDICT"}]` → `WAIT_MOVE + pending=[]`，`property`/`cursor`/`trace`/`status`/`toEnding`/`chgEnding` 逐值不变，`deleted={}`。WEAK = 官方 delta 还有内容未变的 `record`/`map`，本实现只写 `player`；另：无对局判据是 `player.state=="NONE"`（真实档 player 永不缺失）。 |

| 7 | /rlv2/moveAndBattleStart | `RoguelikeStartBattleRequest`{to:{x,y},stageId,squad}（dump.cs:131517）；契约 body `{to:json(required), stage_id?, squad?}`、response_layout 顶层 `battleId`（compat）+ delta | `rlv2.rs` `move_and_battle_start`；shard `lib.rs` worker（op=220）+ 重放；net `server.rs` handler | **WEAK** | 56 份官方响应：顶层 `{battleId, playerDataDelta}`，delta 只含 `modified.rlv2.current{player,map}`；`cursor.position=to`、`trace` 追加、`state=PENDING`、`pending` 前插 `BATTLE{state:1,chestCnt:0,goldTrapCnt:0,diceRoll,sanity,boxInfo,tmpChar,unKeepBuff}`；「to 权威」= 目标节点没有 `stage` 时补 `stage`+`fts`（res1065 样本 `{"index":"0",...,"stage":"ro3_n_1_2","fts":...}`）。WEAK：`diceRoll` 写 `[1]`（官方样本 `[2]`，骰子模块未实现）、`boxInfo`/`tmpChar` 空骨架、`stageId`/`squad` 不消费（客户端本地选择）、关卡池选择规则为推断（R12）；常规坐标战斗仍按 `to` 启动；新增 `to:null` 只接 type=32 不期而遇的 state=0 BATTLE pending，允许缺失 stage 时使用主题内 stageId 并写回节点。完整 type=32 闭环仅有 rogue_4 bat5 抓包，stageId 取值边界仍需更多主题样本验证。 |
| 8 | /rlv2/battleFinish | `RoguelikeFinishBattleRequest`{battleLog,data,battleData,rlv2Data}；`data`=AES-128-CBC 战报（key=md5(常量+`pushFlags.status`)、hex 末 16B IV）；契约 body `data` required、response_layout 只有 delta | `rlv2.rs` `battle_finish_with_data`/`battle_finish`/`apply_battle_exp`；shard op=221+重放；net handler | **WEAK** | 56 份官方响应：成功只有 `playerDataDelta`；`completeState>=2` 胜、1 败；胜且非终战 → `pending` 该 BATTLE 换成 `BATTLE_REWARD{earn:{damage,hp,shield,exp,populationMax,squadCapacity,maxHpUp},rewards,show,state:0}` 并即时写 `property.exp/level`（res116：exp+14、populationMax 4、level 1→2）；失败/终战 → `GAME_SETTLE{success}`。WEAK：`rewards:[]` 空骨架（R13）、`earn.damage/hp/shield` 恒 0、`GAME_SETTLE.brief/record` 空、`show:"1"`、不写 `map`（官方在 `finishBattleReward` 才展开）。 |
| 9 | /rlv2/chooseBattleReward | `RoguelikeSelectRewardRequest`{index:int,sub:int}（dump.cs:131992）、`RoguelikeSelectRewardResponse : PlayerDeltaResponse`（dump.cs:132005）；契约 body `{index:i64 required, sub:i64 required}`、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs` `choose_battle_reward`（组/子项选择 + `Items.Type` 分发表发奖）；shard `lib.rs` worker（op=222）+ 重放；net `server.rs` handler | **WEAK** | 76 份官方 choose 响应：delta 只含 `modified.rlv2.current{player,record,inventory}`（选券时 `inventory` 才有变化）；组形状 `{index,items:[{sub,id,count}],done,exDrop?}`，多选组样本 `{"index":6,...,"done":0}`。本实现：未知组/已领组静默 no-op（与参考实现同口径）、`done` 先置 1、子项必须按 `sub` 精确匹配（不匹配则静默 no-op，与参考实现 `reward.ts:21-22` 一致；QA19 M1 修）、按内容包 `Items` 的 `Type` 分发（RELIC 走 `r_N` 槽、LOCKED_TREASURE 扣钥匙、招募券写 `t_N` 并前插 RECRUIT pending）、EXP 走等级表循环。WEAK = ① 奖励**生成**仍是空骨架（第一百七十七切片）——本片只消费不生成；② `LOCKED_TREASURE` 只实现带 `_actual_id` 的钥匙路径（骰子路径未实现）；③ `show` 语义未实现（官方 1..14 同场固定）。 |
| 12 | /rlv2/selectChoice | `RoguelikeSelectChoiceRequest`{choice:string}（dump.cs/CS 2.7.71）、`RoguelikeSelectChoiceResponse : PlayerDeltaResponse`{items:List<RoguelikeItemBundle{id,count}>}；契约 body `{choice:string}` required、response_layout `items(json)` + `playerDataDelta`、envelope delta | `rlv2.rs`「场景选项结算（切片 182）」段 `select_choice`；net `server.rs:5515`；shard worker `lib.rs:12458`（WAL op=225，重放 `lib.rs:13180`） | **WEAK** | 89 组官方抓包：15 份 PENDING+新 SCENE、16 份 WAIT_MOVE+map 全量、13 份 PENDING+非 SCENE（DICE/DICE+SCENE/RECRUIT+SCENE/BATTLE）；层推进确由 selectChoice 触发（response242：zone2 结算后 `cursor={zone:3,position:null}`、map zones 1/2/3、pending DICE）。本实现 `tmp/s183/probe.mjs` 66/0：LEAVE 按「本层最大 x 列」进层、WISH 奖励移入 DICE、EXPEDITION/BATTLE/链式 SCENE/INIT 支援、items `{id,count}`、kill -9 重放全等。WEAK：DICE 结算与骰值不追官方随机、链式场景 choices 按 family 拟合、独立场景和 MISSION 进度未实现。传送与特殊区覆盖见 R23。 |
| 11 | /rlv2/moveTo | `RoguelikeMoveToRequest`{to:{x,y}}（2.7.71 客户端端点常量；契约 body `{to:json}` required、envelope delta、`type_source:internal`） | `rlv2.rs:879` `move_to`；net `server.rs:5501`；shard worker `lib.rs:12416`（WAL op=224，重放 `lib.rs:13123`） | **WEAK** | 51 份官方 moveTo 抓包：请求恒 `{to:{x,y}}`；响应只 `playerDataDelta.modified.rlv2.current{player,map}`（key 边再带 `inventory`）；`cursor=to`、`trace` 追加、`state=PENDING`、目标节点补 `fts`、`pending` 前插 SCENE/BATTLE_SHOP。本实现 `tmp/s182/probe.mjs` 94/0：真实档零差异、非法目标 400 不改档、SCENE `choices` 家族子集与 `choiceAdditional.rewards`、BATTLE_SHOP 形状、key 边扣钥匙 5→4、kill -9 重放一致。WEAK：choices 子集/预 roll 是抓包拟合、`selectChoice` 未实现 ⇒ 层推进不接线、SHOP(8) 与 BATTLE_SHOP(4096) 同形属投影、rogue_1/4/5/6 无抓包按同规则投影。 |
| 10 | /rlv2/finishBattleReward | `RoguelikeFinishRewardRequest` 空体（dump.cs:209341 附近）、`RoguelikeFinishRewardResponse : PlayerDeltaResponse`；契约 body 空、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs` `finish_battle_reward`（删 BATTLE_REWARD → WAIT_MOVE）；shard worker（op=223）+ 重放；net handler | **WEAK** | 官方 51 份 finish：49 份回 `state=WAIT_MOVE + pending=[]` 并展开/更新 `map`（已存在节点 `fts` 不变，后续节点补 `stage`/`type`），另 2 份在层终点清奖励后立刻转 `PENDING`（DICE/PREDICT）。本实现只做「清 BATTLE_REWARD + WAIT_MOVE」，不写 `map`（map 展开是后续切片），也不处理层终点分支。 |
| 13 | /rlv2/activeRecruitTicket | `RoguelikeActivateTicketRequest`{id}（service code `ROGUELIKE_ACTIVATE_TICKET`）；契约 body `{id:string required}`、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs:3586` `active_recruit_ticket`；shard worker `lib.rs:12551`（WAL op=226，重放 `lib.rs:13336`）；net `server.rs:5535` | **WEAK** | 官方抓包 res1049/res1051：票 `state:0→1`、`result:null`、`list` 为候选数组（instId=选项号字符串）、`GAME_INIT_RECRUIT` 保留、`pending` 前插 `RECRUIT{ticket:id}`。候选来自主账号 `troop.chars`，按券的 `ProfessionList`（ProfessionID 序号，须 `1<<id` 与 `character_table.Characters[].Profession` 的 ProfessionCategory 位掩码匹配）与 `RarityList` 过滤；FREE 用 `seed(now,theme,"recruit-active|id")` 确定性挑，THIRD_LOW 取稀有度稳定排序第 3 个。探针 `tmp/s185/probe.mjs` 106/0。WEAK：随机分布不可逐次对拍、希望曲线硬编码、候选池只验 rogue_3。 |
| 14 | /rlv2/recruitChar | `RoguelikeRecruitCharRequest`{ticketIndex,optionId}、`RoguelikeRecruitCharResponse : PlayerDeltaResponse`{chars}；契约 body 两字段 required、response_layout `chars(json)` + `playerDataDelta` | `rlv2.rs:3736` `recruit_char`；shard worker `lib.rs:12576`（op=227，重放 `lib.rs:13358`）；net `server.rs:5552` | **WEAK** | 官方抓包：响应顶层 `chars=[候选原样]`（instId 保留选项号字符串）、`ticket state=2/list=[]/result=chars[0]`、该票 `RECRUIT` pending 消费、`troop.chars` 以 1 基顺序号新增（instId 为数字，剥离 isUpgrade/isCure/population/troopInstId）、希望 `player.property.population.cost += 候选 population`。WEAK：希望曲线硬编码（内容包无希望表）、幂等与希望不足 400 无官方样本。 |
| 15 | /rlv2/closeRecruitTicket | `RoguelikeCloseTicketRequest`{id}；契约 body `{id:string required}`、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs:3875` `close_recruit_ticket`；shard worker `lib.rs:12612`（op=228，重放 `lib.rs:13381`）；net `server.rs:5570` | **WEAK** | 官方只有一对 close 样本（t_4 显示 state2/result null），与参考实现「state→3、list=[]、result 保留、不删 RECRUIT pending」矛盾；本实现按参考实现口径（state0/1/2 都可置 3、pending 不删），标 WEAK（见 R30）。 |
| 16 | /rlv2/diceChoice | `RoguelikeDiceChoiceRequest`{choice:string}（`StringEnumConverter`，REROLL/LEAVE）；契约 body `{choice:string required}`、envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs:3916` `dice_choice`（`apply_dice_mutation` :4106、`dice_face_count` :4156、`dice_reroll_result` :4189）；shard worker `lib.rs:12381`（op=229，重放 `lib.rs:13172`）；net `server.rs:5534` | **WEAK** | 官方抓包 REROLL 18/19、LEAVE 1/19（wire 恒 `{choice}`）：LEAVE 消费头部 DICE（按事件 index 移除）、应用 mutation→`troop.chars[instId].charBuff`、逐件发 reward（RELIC/DICE_POINT/前插 RECRUIT），剩余 pending 空→`WAIT_MOVE` 否则 `PENDING`；REROLL 扣 `module.dice.count`、旧 result 进 `_history`、按 `DicePointMax` 档位重投、`rerollCount-1`、保持 `PENDING`；面数读 `Dice.DiceFaceCount`（12/8 面实测生效）。WEAK：REROLL 不重生成效果、组特异效果未实现、RNG 非官方（细节 16、R32-R35）。探针 `tmp/s187/probe.mjs` 109/0。 |

| 17 | /rlv2/gameSettle | 客户端 `RoguelikeTopicGameSettleRequest` 空体、`RoguelikeTopicGameSettleResponse` 只有基类 `PlayerDeltaResponse`；`service-codes.json` 无该常量（与 createGame/giveUpGame 同属 topic 级）⇒ 契约 `surface:"generic"`、`body` 空对象、response_layout `game`/`outer` 兼容节 + `playerDataDelta` | `rlv2_settle.rs:82` `game_settle`（消费 pending 头部 `GAME_SETTLE`，无 pending 400「当前没有待结算的集成战略对局」）；`rlv2.rs:537` `give_up_game`、`:1768` `battle_finish` 写结算事件；shard `lib.rs:12423` worker + `:13257` 重放（op230）；net `server.rs:5551` handler | WEAK | 6 份官方抓包（2047/2125/2233/2403/706/264）阶段1 逐字段 48/0、detailStr 68/0；阶段2 探针 `tmp/s186/probe.mjs` 108/0（giveUp/失败/终战三分支、二次 settle 400 零副作用、kill -9 重放逐字节一致、真实档零差异）。WEAK：CHALLENGE 形状只有 res706 单份、`detailStr` 未采集字段为结构性空值、`outer` 三点数恒同源、`record.items` 回退口径 |

| 22 | /rlv2/confirmZoneReward | `RoguelikeZoneRewardRequest{itemType:string}`；`RoguelikeZoneRewardResponse : PlayerDeltaResponse`；契约 envelope delta、response_layout 只有 `playerDataDelta` | `rlv2.rs:confirm_zone_reward`；状态删除投影 `dtnext-state`；shard `Rlv2ConfirmZoneReward`（op260）；net `Handler::Rlv2ConfirmZoneReward` | **WEAK** | 官方两份配对样本：`itemType=RELIC`，响应 `modified.rlv2.current.player` 全量 + `deleted.rlv2.current.player.zoneReward=["RELIC"]`；state→`WAIT_MOVE`，不改 inventory/outer。实现删除指定 key 并保留其它 key/pending/cursor/trace；重复确认幂等。WEAK：自然 producer、重复/多 key 连续样本未取证。 |
| 23 | /rlv2/rerollNode | `RoguelikeRollNodeRequest{nodeIndex:string}`；`RoguelikeRollNodeResponse : PlayerDeltaResponse`；契约 envelope delta | `rlv2.rs:reroll_node`；shard `Rlv2RerollNode`（op261）；net `Handler::Rlv2RerollNode` | **WEAK** | 官方 syncData 确认 rogue_4 节点 `refresh={usedCount,count,cost}`；内容包 `rollNodeData.<zone>.groups` 提供候选类型、`GameConst.refreshNodeItemId` 提供构想消耗。实现仅对 rogue_4 WAIT_MOVE/pending 空状态启用，换型、扣一枚未使用构想、usedCount+1、战斗关卡按 Stages 前缀重选。WEAK：零抓包、权重/buff/通宝强制类型与其它主题未实现。 |
| 24 | /rlv2/getTicketAssistList | `RoguelikeGetTicketAssistListRequest{ticketIndex,profession}`；响应只有 `PlayerDeltaResponse` | `rlv2/recruit.rs:get_ticket_assist_list`；shard op=284、`replay/rlv2.rs` 冻结资料重放；net `rlv2_routes.rs:ticket_assist_profiles` 读好友资料并按内容包职业筛选 | **WEAK** | 14 组请求/11 组响应；仅 `player.state=INIT`、`needAssist=true`、state=1 且票允许该职业时写 `assistList[profession]`，每项为 `{orig,recruit}`，`needAssist` 保持原值。WAL payload 包含完整候选快照，不在重放时重新读取好友资料。WEAK：`powerScore` 暂用既有社交路由占位值，真实客户端回归未做。 |
| 25 | /rlv2/recruitAssistChar | `RoguelikeRecruitAssistCharRequest{ticketIndex,profession,assistUid,assistCharId}`；抓包响应含 `chars` 与 `playerDataDelta` | `rlv2/recruit.rs:recruit_assist_char`；shard op=285 + 确定性重放；net 只转发请求 | **WEAK** | 消费已缓存的 `{orig,recruit}` 候选，校验初始招募阶段、票资格、职业、uid、charId；信赖置内容包上限并校验希望后累加 `population.cost`，票置 state=2、移除该票 RECRUIT、写 troop 并计入 `assistRecruits`。response102 的 `chars[0]` 与票 result 一致，troop 实例使用局内序号。WEAK：尚未执行真实客户端回归。 |
| 26 | /rlv2/stashRecruitTicket | `RoguelikeStashTicketRequest{index}`；响应 delta | `rlv2/recruit.rs:stash_recruit_ticket`；shard op=286 + 重放；内容包 `StashableTickets`/`GameConst.recruitStashMaxNum` | **WEAK** | 只允许内容包可存的非初始、未完成票；达到主题上限或映射缺失时空 delta；成功后添加存票 id、关闭原票并移除其 RECRUIT。此端点没有配对抓包。 |
| 27 | /rlv2/useStashedTicket | `RoguelikeStashedTicketUseRequest{id}`；响应 delta | `rlv2/recruit.rs:use_stashed_ticket`；shard op=287 + `record.ts` 重放；随后复用 `active_recruit_ticket` 生成候选 | **WEAK** | 接受原票 index 或存票 id；消费一张存票，创建并激活新票。候选由主账号干员池与记录时间确定性复算。此端点没有配对抓包，主题数据与重复取票语义未做真实客户端回归。 |

## 细节

### 1) giveUpGame 对局中结算（WEAK）

- 官方样本：`D:/develop/DoctorateTs/reference/tmp/rlv2_giveUpGame_response262.json`（17,636B）。
  - 顶层 `{result:"ok", playerDataDelta:{modified:{rlv2:{current:{player,record}}},deleted:{}}}`；
  - `current.player.state="PENDING"`、`current.player.pending=[{index:"e_44",type:"GAME_SETTLE",content:{success:0,result:{brief:{level:4,over:true,success:0,ending:"",theme:"rogue_2",mode:"NORMAL",predefined:null,...},record,buffBankPut},detailStr:"...",popReport:false}}]`；
  - `current.record={brief}`（其余节不动，等 `gameSettle` 再清）。
- 我们：`rlv2.rs:520-537` 无论有无进展一律写 `current` 八节 null；`GiveUpOutcome::NoRun` 与 `Cleared` 只影响是否写 WAL。
- 缺口根因：`buildSettlement`（等级/结算藏品/结局/进度摘要）与 `GAME_SETTLE` pending 属于 `finishEvent`/`gameSettle` 切片；现在提前发 PENDING 会让客户端停在无法收尾的结算页。
- 最小修法（下一片）：新增 `settle_run(state, reason) -> Value(brief)`，giveUpGame 改为 `record.brief + GAME_SETTLE pending + state=PENDING`；`/rlv2/gameSettle` 落地后再把八节置 null。**在本切片内修复成本高（依赖地图/进度/结算数据），故保留 WEAK。**

### 2) createGame 与官方的差异清单（均不构成 DEV）

- **难度校验更严（fail-closed）**：官方先校验 `modeGrade` 是否登记在该主题任意 `init` 行（`game-init.ts:175-185`，只看等级不看模式），再在 `status.create` 里按 `(mode,modeGrade,predefinedId)` 找行；我们直接按三元组找行（`rlv2.rs:571` `find_init_row`），找不到就 400。对客户端可达请求等价；对「模式与等级不匹配」的脏请求我们更安全，不写坏 `game`。
- **`game.outer.legacy` 只在非空时写**：官方抓包该账号 `legacy=[]`，抓包里 `outer` 只有 `support`；我们与抓包一致（`rlv2.rs:230-235`），不为「形状完整」伪造空 `legacy`。
- **`outer[theme]` 只补基础节**：`ensure_outer_theme`（`rlv2.rs:706`）建 `collect/bank/bp/buff/mission/record`，不预建 `monthTeam/challenge/activity`（官方存档里这三个节是「玩到才出现」，见真实档 rogue_1..6 的键集差异）。
- **`pushMessage` 只有 rogue_6 的 `rlv2ScrapLimit`**（`rlv2.rs:279-281`）：官方 2026-08-11 黑流树海抓包结论（记录在参考实现注释）与 `game-init.ts:195-199`；我们自己的抓包语料是 rogue_2（无 pushMessage），所以「官方 createGame 对 rogue_6 必带该推送」证据等级=参考实现旁证，标**未验证（R1）**。
- **抓包中的难度灯火扣除推送**：官方 response92 带 `pushMessage=[{path:"rlv2SanRangeChg",payload:{sanAfter:70,sanBefore:100}}]`（难度修正把灯火 100→70）；本仓未实现难度修正/灯火上限表，切片172 明确不做（探针断言「无 pushMessage」与抓包不同），属**已知未实现**，在灯火/难度修正切片一起补。

### 3) chooseInitialRelic 只落三类 Buff（不判 WEAK 的理由）

- `band_22` 的 Buffs 里 `set_dice`/`level_limitation_up` 直接写 `current.module.dice` 与 `property.maxLevel`；`immediate_reward` 写 `property`（hp/gold/shield/capacity/population）。
- `recruit_cost`/`upgrade_cost`/`battle_extra_reward` 的目标是「本局 buff 注册表」，本仓尚未实现招募/商店/战斗奖励路由，落不了地也无法观测；官方抓包 response94 里也没有对应字段（这些效果体现在后续 `recruitChar`/`refreshShop` 的价格与奖励上）。
- `pick_band_grant`（`rlv2.rs:966`）处理 `rogue_5_band_23` 的 `^bandId_\d+$` 变体：内容包里有变体才替换，否则原样授予。

### 4) chooseInitialRecruitSet 的确定性（已知差异的量化）

- 随机分支用 `seed(now, theme, select)`（FNV 风格，`rlv2.rs:1053`）→ `pick_n`（`rlv2.rs:1069`，Fisher-Yates）。官方按 run seed 随机；本仓无 run seed 所以按请求时刻派生。
- WAL 重放用记录里的 `record.ts` 作为 `now`（`lib.rs:12440`），因此「崩溃后重放」与「死前响应」一致（探针 kill -9 用例覆盖）。
- `RecruitGrps.Desc` 是唯一职业线索（`Name/Desc/IconId` 三字段），按中文职业名出现顺序取券，`各两张` 识别 rogue_1 challenge 的 c4/c5；都不命中时随机 3 张职业券兜底。这是数据形态决定的实现口径，不是参考实现照抄。

### 5) finishEvent：zone1 生成与状态机（WEAK 的具体边界）

- 证据：12 份官方 `rlv2_finishEvent*.json`（`tmp/rlv2/zone1-captures.md` §6.9/§6.10 给出五张 canonical 图）；参考实现 `map.ts#generate` 与逐主题 adapter 的算法通读（`tmp/rlv2/zone1-algorithm.md`）。**两者在 zone1 列数与层末节点上冲突，本实现以抓包为准**：官方 rogue_1 是 6 列（参考实现是 4 列硬编码）、rogue_2 中间列可出现 3 节点、rogue_3 起点固定 2 个战斗节点、层末 `BATTLE_SHOP` 2 个。
- 生成器（`rlv2_map.rs`）：六主题各自固定列高 + 类型权重 + 边规则；跨列边按 |dy| 取最近 1..2 条并保证下一列每个节点有入边；rogue_3 从 x=1 起同列相邻节点双向 `key:true` 竖边、rogue_2 按 0.3 概率加竖边、rogue_1 不加；`next` 按 (x,y) 排序、终点 `next:[]`。stage 池按内容包 `Stages` 的 Key 向量前缀过滤（保持包内顺序，禁止排序）。
- 随机：`splitmix64 + FNV-1a(seed,key)` 键控 RNG，seed = `(now, theme, modeGrade)` 派生（`rlv2.rs` `finish_event`），**不读系统熵/时钟**；WAL 重放用 `record.ts` 作 now，因此「创建→崩溃→重放 finishEvent」的 zone 与不崩溃逐字节相同（探针 kill -9 用例断言）。
- 反序列化：契约 body 空体、`state=planned→implemented`、加 `handler:"rlv2-finish-event"`、response_layout 只有 `playerDataDelta`（官方响应顶层无 result/pushMessage）；重生成 generated.rs 后往返回 200。
- 未写但官方有（⇒ WEAK）：`record` 节（`{brief:null}`）、rogue_3 的 `module.totem.predictTotemId`/`deleted.module.chaos.predict`（`module.vision` 已由第一百八十三切片实现）、`innerMission`（ZONE_ENTER 等，抓包因账号进度不同而出现）、`property.population.cost`（与招募/分队联动）。这些都属于后续「预测/迷雾/节点任务」切片，不是本路由的形状错误。
- 防御分支：pending 队首为 `GAME_INIT_MODE_RELIC` 时只弹该条（官方 CHALLENGE 提前调用语义）；正常局本仓 createGame 不生成该事件 ⇒ 该分支当前 wire 不可达（记入 D1 缺口）。
- 已知未验证：重复调用 finishEvent 的官方行为（本仓 400）；rogue_4/5/6 zone1 形状（无抓包，按参考实现投影）；rogue_6 仅 floor-1-single-exit 模板。

### 6) confirmPredict：无对局判据是 state 而不是对象存在（WEAK）

- 官方证据：15 份 `rlv2_confirmPredict_response*.json`（1,7xx-3,2xx B，`reference/tmp/`）；请求 `RoguelikeConfirmPredictRequest` 是空体。响应顶层只有 `playerDataDelta`，`modified.rlv2.current` 含 `player`/`record`/`map` 三节，`deleted={}`；其中只有 `player` 真正变化：`state: PENDING → WAIT_MOVE`、`pending: [PREDICT] → []`，`property`/`cursor`/`trace`/`status`/`toEnding`/`chgEnding` 逐值不变。
- 语义：rogue_3 进层后由 `finishEvent` 压入 `PREDICT e_6`（细节 5），客户端先让玩家做一次预测，确认即调用本路由把预测事件消费掉；消费后状态回到 `WAIT_MOVE`，可以开始走图。`PREDICT` 的 `content.predict` 在抓包里是 `{}`，本仓 `finishEvent` 也写 `{}`。
- 实现：`rlv2.rs` `confirm_predict`——① `current.player` 缺失或 `state` 为空/`"NONE"` → 400「当前没有进行中的集成战略对局」；② `pending` 中没有 `type=="PREDICT"` → 400「当前没有待确认的预测」；③ 移除该事件、`state=WAIT_MOVE`、只写回 `current.player`。WAL op=219 payload 为空（可由当前档重算），重放调用同一函数。
- **坑（探针抓到）**：真实档 `user.rlv2.current.player` 永远存在（默认 `state:"NONE"`、`cursor{zone:0,position:null}`），第一版沿用「player 缺失即无局」，导致无局请求回「当前没有待确认的预测」——错误文案不影响客户端，但语义错；判据必须落在 `state` 上。
- WEAK 边界：官方把内容不变的 `record`/`map` 也放进 `modified`（重新下发），本实现只写 `player`。客户端已持有这两节，行为等价，但不逐字节一致；若要完全对拍需照官方重发上下文节。
- 验证：`tmp/s178/probe.mjs` 43/0（含 rogue_3 全链、二次确认 400、finishEvent 后/确认后两处 kill -9 重放、rogue_2 无 PREDICT 400、p50 0.26ms）。
### 7) moveAndBattleStart：to 权威 + 事件创建计数器（WEAK）

- 官方请求 `RoguelikeStartBattleRequest`（dump.cs:131517）`{to,stageId,squad}`；**`to` 是唯一权威**：服务端按坐标取当前层节点，客户端本地选的关卡/编队不参与决策（也不校验）。
- 节点没有 `stage` 时按内容包 `Stages` Key 前缀过滤：`ro{N}_{n|e|b}_{zone}_`（`node.type&4` 取 b、`type&2` 取 e、否则 n），保持包内顺序（禁止排序），键控 RNG seed=`seed(now,theme,"battle-stage|zone|x|y")`；随后写 `node.stage` 与 `node.fts=now`，其余节点不动。
- `pending` 前插 `BATTLE`，`content.battle` 只写 `{state:1,chestCnt:0,goldTrapCnt:0,diceRoll:[1],boxInfo:{},tmpChar:[],sanity,unKeepBuff:[]}`；`sanity` 读 `module.san.sanity`（缺省 100）。官方样本 `diceRoll` 是 `[2]`（初始 1 枚 + 分队加成），本仓骰子模块未实现，故写 `[1]`。
- `battleId` 是会话标识（UUID 形串，两段 FNV hex + `11ee-ae17`），持久化进 `dnExt["rlv2","battle"]` 供 `battleFinish` 校验，不下发到 wire。
- **事件计数器**：`index:"e_N"` 是事件**创建**计数（抓包链 `e_0..e_55`），落 `dnExt["rlv2","eventSeq"]`；`createGame` 记初始 pending 条数，`next_event_index` 取旧值并 +1。本仓无 `activeRecruitTicket`/`recruitChar` 路由 ⇒ 同一开局链的 PREDICT 索引比官方少 3（官方 `e_6`、本仓 `e_4`），探针按 createGame 响应 pending 条数推导期望值。
- 错误路径（全部 400 且不改档、不写 WAL）：无局「当前没有进行中的集成战略对局」、非 `WAIT_MOVE`「当前不处于可移动状态」、`pending` 非空、`cursor.zone` 为 0、缺 `to`/坐标非法、目标节点不存在「目标节点不存在」、非战斗节点「目标节点不是战斗节点」、关卡池为空「该节点没有可用的战斗关卡」。

### 8) battleFinish：AES 战报是唯一判定源（WEAK）

- 解密复用 `crates/dtnext-rules/src/game_modes/tower.rs:1317` `login_time_of` 与 `:1322` `decrypt_battle_data`（AES-128-CBC/Pkcs7，key=`md5("pM6Umv*^hVQuB6t&"+loginTime)`，data hex 末 16B 为 IV）；report 顶层取 `completeState/killCnt/interrupt/giveUp`。`battleLog` 是 base64+ZIP Journal，**不参与判定**。
- 胜（`completeState>=2`）且非终战：`apply_battle_exp` 即时入账——`earn.exp` = `PlayerLevelTable[level+1].Exp`（缺省 10）加上三星 +3；升级循环（`level<maxLevel && exp>=row.Exp`）逐级扣阈值，累加 `property.population.max`/`capacity`/`hp.max+hp.current`；三星 `conPerfectBattle+1`。`earn.populationMax/squadCapacity/maxHpUp` 是本次升级的总增量。
- **终战判定 `zone_end || node.type&4`**：zone1 唯一的 `BATTLE_SHOP` 终点带 `zone_end`，boss 节点靠类型位；终战无论胜负都压 `GAME_SETTLE{success:victory?1:0,result:{brief:{},record:{}},detailStr:{},popReport:{}}`。
- 合法性：必须 `state=="PENDING"` 且 `pending` 里有 `BATTLE` 且 `dnExt["rlv2","battle"]` 存在；否则 400「当前没有进行中的集成战略战斗」。战报解密失败/字段缺失 → 400「战斗数据无效」。注意实现先解密再判状态，所以无局请求也需要合法加密数据才能测到状态错误文案（探针坑）。
- WAL op221 payload 只存 `completeState/killCnt/interrupt/giveUp`（不存整份战报），重放确定性复算；fts 幂等——重放不会二次加经验。
### 9) chooseBattleReward：奖励在 current 的兄弟节里（WEAK）

- **背包不在 player 里**：官方存档 `rlv2.current` 八节 `{player,record,map,inventory,game,troop,buff,module}`，`inventory`/`module`/`buff` 与 `player` 平级。第一版发奖函数把 `inventory` 写进 `player`，探针「钥匙 5→4」立即失败——种子档的钥匙在 `current.inventory`，实现读不到，于是所有背包奖励都落进玩家自己新造的假背包。修法：`grant_reward_item` 以 `current` 为上下文（读 `current.inventory`、写 `current.module.dice`/`current.buff.capsule`），`player` 单独传。
- **发奖顺序**：先把该组 `done` 置 1，再发 items，最后整节写回 `current`。重放幂等靠 `done`：官方没有「撤销领取」的请求，同一组只有一次有效。
- **分发表**（内容包 `Items.Type`，rogue_2 共 366 条）：GOLD/HP/HPMAX/POPULATION/EXP/SQUAD_CAPACITY/SHIELD/RELIC/RECRUIT_TICKET/UPGRADE_TICKET/LOCKED_TREASURE/DICE_POINT/CAPSULE/BP_POINT 走专用分支；KEY_POINT/ACTIVE_TOOL/CUSTOM_TICKET/FRAGMENT/TOTEM/TOTEM_EFFECT/SCRAP/COPPER/COPPER_BUFF/COPPER_DRAW_NUM/DIVINATION_KIT/EXPLORE_TOOL/VISION/MAX_WEIGHT 落 `inventory.consumable[id]`；NONE/BAND/GROW_POINT/RL_BP/RL_GP 空操作；其余兜底 consumable。
- **EXP 无三星加成**：三星 +3 已在 `battleFinish` 的 `apply_battle_exp` 结算；奖励里的 EXP 只按 `PlayerLevelTable` 逐级扣阈值。
- **LOCKED_TREASURE**：只有奖励带 `_actual_id`（客户端已开出的藏品）才走「扣 `ChestKeyItemId` × `ChestKeyCnt` → 发藏品」；没有 `_actual_id` 时秘匣留在 consumable 等后续开启（骰子路径未实现）。
- **招募券**随战后领奖响应下发。服务端复用激活规则冻结候选，将 `inventory.recruit.t_N` 置为 `state=1`，并在同一响应加入指向这张券的 `RECRUIT` 待办。官服 Rogue2、Rogue4 的领取响应遵循这个顺序，PC 客户端直接从响应后的玩家状态读取候选。旧档中已经显示招募待办的未激活奖励券按原发券时间恢复。
- **`sub` 必须精确匹配**（QA19 M1，修于 9ec41bb）：第一版在 `sub` 找不到时回退 `items.first()` 并发奖，QA19 用参考实现 `reward.ts:21-22` 证明官方是精确匹配、不匹配即 no-op；兜底会把「客户端传错 sub」变成「随机发一件奖励」，属于可见错误。修后 `tmp/qa19/probe_rev.mjs` 73/0。

### 10) finishBattleReward：只清奖励，不展开地图（WEAK）

- 官方 49/51 份是「清 BATTLE_REWARD → WAIT_MOVE」，本实现与之一致；剩 2 份（`response492`→DICE、`res_1911`→PREDICT）是层终点：清奖励后立刻进入下一个 PENDING 事件。层推进/地图展开不在本片，WEAK。
- 官方 finish 还会展开/更新 `map`（已存在节点 `fts` 不变，后续节点补 `stage`/`type`）；本片不写 map，等 moveTo/层推进切片。
- 无 BATTLE_REWARD 时本实现回 400「当前没有待领取的战斗奖励」（官方无该错误样本，fail-closed）。


### 11) moveTo：非战斗节点与 key 边（WEAK）

- **入口列**：`cursor.position=null`（层入口）时目标 x 必须等于该层最小 x 列；其余情况目标必须在当前节点 `next` 内（key 竖边双向键），同点/非邻接 400 且不改档不写 WAL。
- **key 边扣费**：边带 `key:true` 时按 `GameConst.UnlockRouteItemId × UnlockRouteItemCount`（缺省 `{theme}_key`/1）扣 `inventory.consumable`，钥匙不足 400；扣费成功时 delta 多写 `inventory` 一节（官方同样带）。
- **SCENE**：`scene_<stem>_enter` + `choices{choice_<stem>_N:1/0}`（家族子集 2~4）+ `choiceAdditional{choice_x:{rewards:[]}}`（生成时预 roll）；`ro2` 的 `task`（MISSION）奖励池不在 `Items` 表 ⇒ 不 roll。
- **BATTLE_SHOP**：`bank/goods[{id,itemId,count,priceId,priceCount,origCost}]/canBattle/hasBoss/refreshCnt/showRefresh/withdrawMethod/refreshMethod/_done`；内容包无商品来源，按参考实现 + 抓包投影（WEAK）；`SHOP(8)` 与 `BATTLE_SHOP(4096)` 同形属投影。
- **战斗节点必须走 `moveAndBattleStart`**：本路由对含战斗类型位的节点回 400「目标节点不是非战斗节点」，避免绕过战斗。
- **层推进不接线**：层推进实际由 `selectChoice` 的 LEAVE 触发（第一百八十二切片取证：判据是「当前节点位于本层最大 x 列」，不是 `zone_end` 标志——n=243 停留节点是 WISH）；本切片只产事件，层终点会停在 PENDING，等 selectChoice 结算（R18）。

### 12) selectChoice：层推进判据是「本层最大 x 列」而不是 zone_end（WEAK）

- **判据修正**：官方 89 组抓包里，LEAVE 后进层的样本（n=243/425）都停在「本层最大 x 列」的节点（n=243 是 WISH type=512，不是 zone_end）；停在 x<max 的样本（n=159/343）都是 WAIT_MOVE。本实现按 `当前节点 x == 本层最大 x` 进层，`generate_zone(zone+1)` 合并 map，`cursor={zone+1,position:null}`。
- **事件生成**：普通 NEXT/TRADE + `FuncIconId=battle` → `BATTLE{state:0}`；WISH 的 `choiceAdditional[choice].rewards` 不下发 items，而是塞进随后 DICE 的 `dice.result.reward`；EXPEDITION 生成 `[EXPEDITION{_originEventIndex,_choiceId}, 原 SCENE 事件复用 index]`；链式 SCENE 按 `NextSceneId` 生成新 SCENE。
- **开局支援**：`GAME_INIT_SUPPORT` 的 scene 在 `content.initSupport.scene`（不是 `content.scene`）；结算后只移除 SUPPORT 事件、`player.state` 保持 `INIT`。
- **items**：官方 `RoguelikeItemBundle` 只有 `{id,count}`（无 type），11/44 份非空；本实现按内容包 `displayData.itemID` 优先、`FuncIconId` 映射兜底，金额从描述串 `<@theme.get>N</>` 解析。
- **WAL**：payload 只存 `{choice}`，重放用 `record.ts` 复算；发奖后按 event index 精确移除旧事件（防 `gain_recruit_ticket` 前插 RECRUIT 打乱下标）。
- **WEAK**：DICE 结算（`/rlv2/diceChoice`）不在本片，DICE 事件只保证形状、骰值由 `(now,theme,seq)` 派生不追官方随机；链式场景 choices 子集按 family 拟合（内容包无 scene→choices 显式映射）；独立场景（independent=true）、TELEPORT/特区（zone_s_*）、MISSION 奖励与任务/红点进度未实现。

### 13) 迷雾 shadow 与 vision：公开面/真值分离、揭示可回退（第一百八十三切片）

- **两套地图**：rogue_3 的隐藏节点在 wire 上是 `type=256(UNKNOWN)`+`visibility`（2=战斗位/1=普通位），无 `stage/fts`；真实 `type/stage` 存服务端私有 `dnExt.rlv2.truth.<zone>`（永不下发）。客户端靠 `visibility=2` 知道「这里是战斗位」，开打走 `moveAndBattleStart`（`moveTo` 对 vis=2 一律 400）。
- **揭示规则**（抓包 1671/1675/1679/1681/1687/1689/1701/1703/1719/1723/1725）：进层揭示 `[entry_x, entry_x+max(1,vision-1))`；`moveTo` 只加目标列；`moveAndBattleStart` 加目标列+紧邻下一列；`finishBattleReward`/`chooseBattleReward`/`selectChoice` 按 `visited(fts>0) ∪ [cursor_x, cursor_x+vision) ∪ BOSS 列` 重算。
- **可回退**：未访问且不在当前窗口的列重新隐藏为 256+visibility 并清 stage（1701→1703 证据）；实现是 `recompute_fog` 纯函数每次响应重算，不是叠加。
- **vision 账本**：初值=分队 `immediate_reward` 的 `rogue_3_vision`（本包 3），上限 `ModuleConsts.MaxVision=6`；难度 `modeGrade>=12` 进 zone1/3/5 各 -1；key 边扣 `module.vision`（`UnlockRouteItemId=rogue_3_vision` × `UnlockRouteItemCount`），其它主题仍扣 `inventory.consumable`。
- **第二场战斗**：`finishBattleReward` 把 `cursor` 邻接战斗节点的 shadow stage 拷到公开地图（官方 1687/1701 证据），因此第二场可直接 `moveAndBattleStart`；stage 在生成层时预分配，重放无 RNG。
- **旧档/降级**：无 `dnExt.rlv2.truth` 的中途档，masked 战斗目标返回 400「迷雾节点缺少关卡信息，请先进入该层」（不猜、不写 WAL、不改档）；masked 非战斗目标 `moveTo` 可走但无法还原真实类型（WEAK）。
- **WEAK**：`vision_limitation_up`（分队/藏品提升视野上限）未实现；`zone_s_*` 特区地图维持现状；请求里的 `stageId` 不被信任（以 shadow 为准）；旧档无 truth 的恢复路径只能 400。

### 14) 招募链三端点：候选池、职业位掩码与希望成本（第一百八十四切片）

- **三端点**：`activeRecruitTicket`（票 state0→1、生成候选 list、前插 `RECRUIT{ticket:id}`，`GAME_INIT_RECRUIT` 长期保留不消费）、`recruitChar`（消费该票 pending、写 `ticket state=2/list=[]/result`、把候选人写入 `troop.chars` 并扣希望）、`closeRecruitTicket`（state→3、list=[]、result 保留）。
- **职业位掩码坑（探针抓到）**：券的 `ProfessionList` 是 `ProfessionID` 枚举序号（WARRIOR=0/SNIPER=1/TANK=2/MEDIC=3/SUPPORT=4/CASTER=5…），而 `character_table.Characters[].Profession` 是 `ProfessionCategory` 位掩码（`1<<ProfessionID`，术师=32）。第一版直接相等比较导致坦克票拿到 42 个狙击、术师票 0 个候选；改为 `profession_mask()` 按位匹配后坦克/术师/狙击票分别 32/43/42 个候选（`rlv2.rs:3455`）。
- **候选形状以抓包为准**（res1049/res1051）：保留 `skills/equip/currentEquip`（不照参考实现精简 `skills:[]`）；E2 干员首次招募降为 E1 满级（`level=gamedata_const.MaxLevel[rarity][1]`、`exp=0`）。
- **局内技能**：国服 PC 2.7.91 从常规干员技能字段及已选升变的 `tmpl` 读取技能。降阶后按内容包条件更新技能解锁，选择已解锁的默认技能、清零专精并卸下超过当前阶段或等级的模组。进阶恢复常驻养成。既有对局的干员与已生成候选在存档加载时修复并写入 WAL。[PRTS 招募规则](https://prts.wiki/w/集成战略?oldid=448680)
- **希望成本**按一至六星排列。傀影、水月、萨米招募使用 `[0,0,0,2,3,6]`，进阶使用 `[0,0,0,1,2,3]`。萨卡兹起招募使用 `[0,0,0,0,2,6]`，进阶使用 `[0,0,0,1,1,3]`。实际扣费以应用券和分队效果后的候选希望为准。
- **troop 编号**：`troop.chars` 的 key 是 `"1"/"2"/"3"` 字符串、`instId` 是数字 1/2/3（抓包），而 response `chars[0].instId` 保留选项号字符串——两者不能混用。
- **WAL**：op=226/227/228 只在 changed=true 记录；active 重放用 `record.ts` 作 now 复算候选；recruit payload `{ticketIndex,optionId}`、close payload `{id}`，全部重放幂等。
- **验证**：`tmp/s185/probe.mjs` **106 断言 / 0 FAIL**（真实档零差异、三票全链、重复 active no-op、非法 option 200 空 chars 不改档、close 三态、kill -9 重放、无局三端点 400 且不写 WAL、PERF sync p50 12ms）。
- **当前补齐**：开票冻结候选级 `recruit_cost_once` 与限次直升预留，成功招募才消费对应一次性费用并递增限次，关闭/存票释放预留；助战候选也缓存希望修正。六主题 `ExtraCharIds` 去重并排除已在队干员，临时票按主题配置生成。初始券组合读取藏品 `initial_recruit_reward`；battle/ shop 券应用内容包 `change_reward`，战斗奖励池加入组合与折扣券；界园 `zone_into_reward_stash_recruit` 在开局及后续进层时按留存上限入账。实现位于 `recruit.rs`、`recruit_effects.rs`、`battle_reward.rs`、`choice.rs` 与 `exploration.rs`，私有预留状态随规则写入 `dnExt`，同一路径参与 WAL 重放。
- **剩余 WEAK**：希望曲线及候选随机分布没有官服数值/权重表，候选池实测仍只覆盖 rogue_3 部分职业票；THIRD_LOW 只有单样本，UpgradeTickets、mustExtra/needAssist 与其他主题尚未逐项对拍。close 语义仍与唯一抓包矛盾。通宝 TAKE_OUT 的状态未接入，`copper_buff_S_4_*` 不会改写界园战斗掉券。`recruit_extra_prob`、助战临时招募的概率公式及战斗券分布未实现；无局错误与幂等响应缺少官方样本（R28-R30）。

### 15) gameSettle 规则核心（第一百八十五切片阶段1，未接网）

- **文件**：`crates/dtnext-rules/src/rlv2_settle.rs`（576 行）新增 `pub fn game_settle(state,pkg,now)->GameSettleOutcome` 与 `pub fn build_detail_str(theme,brief,record)`；`rules/lib.rs` 加 `pub mod rlv2_settle;`。**不接网**：契约/net/shard/WAL 由阶段2 做。
- **对拍**：6 份官方抓包（2047/2125/2233/2403/706/264）逐字段 **48 PASS / 0 FAIL**——`game`、`outer` 五节、`delta_sections`、outer 落盘、`current` 八节 null、二次调用 400、detailStr base64 形状全一致；detailStr 经 Node `zlib.inflate` 6/6 且结构断言 **68 PASS / 0 FAIL**。
- **score 公式**：detail 7 行（层数档位 `clamp(cntZone-(success==1?0:1),0..7)` 查 `[0,30,80,150,270,400,550,650]`、`cntArrivedNode`、`cntBattleNormal/Elite/Boss`、items、recruits），`raw=Σ第二列`、`score=floor(raw×factor)`；factor 读内容包 `Details.<theme>.Difficulties` 的 `ScoreFactor`（HARD 回退 `(NORMAL,4)`，单样本 WEAK）；`buff=1.2000000000000002` 用字面量；`bp.cnt=floor(score×buff)`、`bp.to=min(TokenNum,from+cnt)`；accumulation 上限 rogue_2=22400/rogue_3=20000。
- **detailStr**：base64(zlib(JSON))；rules 无 flate2，用 **zlib stored block**（客户端可 inflate，体积偏大 WEAK）；`zones[].steps` 留空（current 无逐节点数据）。
- **阶段2 待接线**：battleFinish 失败/终战与 giveUpGame 写 `GAME_SETTLE` pending（brief/record/detailStr/popReport）、新端点 `/rlv2/gameSettle` + WAL + forced delta、二次调用错误码映射；契约仍 planned。

### 16) diceChoice：LEAVE 消费头部事件、REROLL 档位重投（第一百八十六切片）

- **wire**：请求 `{"choice":"LEAVE"|"REROLL"}`（`RoguelikeDiceChoiceRequest`，`StringEnumConverter`）；响应类只有基类 `PlayerDeltaResponse`，官方抓包顶层 `result` 客户端不声明——只回 `playerDataDelta`。
- **LEAVE**：`pending[0]` 必须是 DICE；`result.mutation` 的 `chars` 是 `troop.chars` 的 **instId 字符串键**，把 `mutation.id` 追加进 `charBuff`（每名干员最多一种排异，已带 buff/不存在则跳过）；`result.reward` 逐件走 `grant_reward_item`（RELIC 入 `inventory.relic`、`DICE_POINT` 改 `module.dice.count`、可能前插 RECRUIT）；**按事件 index 移除 DICE**（发奖后重新读 pending，按位置删会删错），剩余 pending 非空→`PENDING`、空→`WAIT_MOVE`。
- **REROLL**：需 `rerollCount>0` 且 `module.dice.count>0`；扣 count、旧 result 进 `_history`、`rerollCount-1`、保持 `PENDING`；同 index 同组按 `DicePointMax` 升序取第一个 `roll<=max` 的事件（抓包 19/19 符合）；面数 `module.dice.id → Dice.DiceFaceCount`（12 面 25 次出现 >6、8 面 15 次全 1..8、未知回退 6）。
- **确定性**：种子 `seed(now, theme, "dice-reroll|index|history_len|group")`，实时与 WAL 重放共用 `record.ts`，kill -9 前后逐字段一致且不重复写 op229。
- **WEAK**：REROLL 不重新生成 mutation/reward/virtue（旧 result 只进 history，官方唯一 REROLL 样本无 mutation，无法验证）；group9 BAD 追加下一 BATTLE_REWARD gold、group5 商店联动、VIRTUE 落库未实现；生成器仍是占位（`dice_event_content` 全事件随机），探针用合成种子，M 阶段落地后换真实 E2E。

### 22) confirmZoneReward：展示通知消费与 delta.deleted（2026-11-16）

- 官方配对响应只写 `current.player`，且 `zoneReward` 在 modified 中为 `{}`、在 deleted 中列出 `["RELIC"]`；只写空对象不能保证客户端移除旧展示键。
- 状态层新增通用 `remove_value_with_delta`，按完整路径聚合同父节点删除键；响应仍由 forced delta 下发完整 `current.player`。
- 规则只删除 `player.zoneReward[itemType]` 并把 state 置 `WAIT_MOVE`；不发奖、不清 pending、不改 cursor/trace/inventory/outer。
- WEAK：当前仓库还没有 zoneReward 的自然 producer；隐藏层/层末奖励池与多 key 连续确认仍待后续切片。

### 17) gameSettle 接线：结算是 pending 事件，端点只消费（第一百八十五切片阶段2）

- **wire**：请求空体（`RoguelikeTopicGameSettleRequest` 无字段）；响应类只有基类 `PlayerDeltaResponse`，官方抓包顶层只有 `playerDataDelta`；契约 `surface:"generic"`（客户端 `ServiceCode.cs` 没有该常量，与 `createGame`/`giveUpGame` 同属 topic 级，不计 covered）。
- **事件来源**：`giveUpGame` 对局中放弃写 `current.record={brief}` 并压 `GAME_SETTLE{success:0,result:{brief,record},detailStr,popReport:false}`；`battleFinish` 失败（success 0）与终战（胜 success 1 / 败 0）同样压结算事件，`popReport=success==1`，`detailStr` 由 `build_detail_str` 生成（base64+zlib stored）；胜利非终战仍走 `BATTLE_REWARD`。
- **端点**：`pending[0]` 必须是 `GAME_SETTLE`，否则 400「当前没有待结算的集成战略对局」；消费后 `current` 八节置 null、`outer` 五节按 `game_settle` 结果重发（forced delta 三个顶层节 `game`/`outer`/`playerDataDelta`），`current.record` 清空、`dnExt.rlv2.truth` 清掉。
- **重放**：WAL `op230` payload 为空，重放确定性来自已落盘的 `current.record.brief` 与 `outer` 记账（`run` 计数在 battleFinish/giveUp 时已累加，settle 不再累加）。
- **WEAK**：CHALLENGE 的 `game.challenge` 形状只有 res706 单份；`detailStr` 里 V1 未采集字段写结构性空值；`outer` 三个计数字段恒同源；`record.items` 回退口径（见 NOTES §3）。

## 未验证 / 待证

- **R1**：rogue_6 createGame 必带 `rlv2ScrapLimit` 推送——证据来自参考实现注释中的官服抓包结论，本仓抓包语料只有 rogue_2。
- **R2**：难度修正对灯火/上限的影响（`rlv2SanRangeChg`、`sanBefore=100 → sanAfter=70`）未实现；本切片不涉及，需在灯火模块切片补。
- **R3**：`chooseInitialRelic` 无对局时官方行为未抓包；我们回 400（fail-closed），参考实现是无 pending 静默 no-op。客户端无该调用路径。
- **R4**：`chooseInitialRecruitSet` 对 `recruit_group_random` 固定发 `5star/quad_melee/quad_ranged` 的依据是参考实现注释 + 内容包三张券都存在；未抓到官方随机组样本。
- **R5**：开局随机（band 变体/随机券）在官方是 run seed 派生，本仓是请求时刻派生；setSeed 落地后需替换并回归。
- **R6**：in-run giveUpGame 的 `brief` 字段全集（`level/over/success/ending/theme/mode/predefined/...`）只从一份抓包读出，字段语义（`over`/`success`）待 gameSettle 抓包补全。
- **R7**：finishEvent 的官方重复调用语义未抓包（已进层再调用）；本仓回 400「已进入地图」。
- **R8**：rogue_4/5/6 zone1 的官方形状未抓包：rogue_4 照参考实现 2/2/2/1 且无 zone_end，rogue_5 硬编码 F1（含 PORTAL 终点），rogue_6 仅实现 single-exit 模板（11 节点、"1000" 键）；均标「推断」。
- **R9**：rogue_3 迷雾初始揭示列数取决于 `module.vision`（抓包 res_1061 揭示 2 列、res_1671 只揭示 1 列）；第一百八十三切片已实现「进层揭示 max(1,vision-1) 列」，但 `vision_limitation_up`（提升上限的分队/藏品）未实现。
- **R10**：官方 finishEvent 的 `record`/`module`/`innerMission` 节未实现（见细节 5），WEAK 的主要来源。
- **R11**：confirmPredict 的官方抓到都是 rogue_3；其他主题若也有 PREDICT（例如后续层/事件）本实现同样消费，但未验证；另外 PREDICT 的 `content.predict` 非空形状（真实预测选项）未抓包。
- **R12**：moveAndBattleStart 的关卡池选择规则是推断——「按节点坐标键控 RNG + 前缀/类型位过滤」没有任何官方样本能证明与官服同分布（抓包只能看到服务端最终下发的 `stage`）；官方是否校验客户端传来的 `stageId` 也未取证（本实现按 `to` 权威，不读 `stageId`）。
- **R13**：战斗奖励组生成（`rewards[]` 的分组/数量、金币公式、藏品与招募券概率、`show` 的 1..14 语义）只有参考实现单源（`battle.ts:664-1230`），抓包与内容包都无法证实；本切片只发空骨架。
- **R14**：`earn.damage/hp/shield` 与战报内伤害/击杀统计的映射未取证（本实现恒 0）；`killCnt` 已从战报读出并计入 `completeState` 路径之外，但未写入任何响应字段。

- **R15**：奖励组生成规则仍只有参考实现单源（`battle.ts:664-1230`）：金币公式与 `killCnt` 相关性仅 0.383、`show` 的 1..14 语义、`exDrop` 由解密战报 `extraBattleInfo` 的 `SIMPLE,<trapId>,<trapId>` 推断——均无法用 51 组官方样本证伪；本仓 `chooseBattleReward` 只消费不生成。
- **R16**：`chooseBattleReward` 的 `rewards[].index` 官服样本为 0..8（金币在样本中均为 index 0）。当前战斗胜利可生成招募券组，券按 state0→active→recruit 写入候选、希望与 troop。rogue_5/6 的战斗奖励已包含金币及若干主题奖励，rogue_1–4 的基础金币组仍待接入。各主题的完整奖励类别、组数与顺序，以及已领组的处理仍待对齐。

- **R17**：moveTo 的 SCENE `choices` 子集/权重与 `choiceAdditional.rewards` 预 roll 是从 51 份抓包拟合（wish 7→2、bossb1 4→3），内容包只有全量 `Choices`/`ChoiceScenes`，没有筛选规则可证。
- **R18**：已关闭（第一百八十二切片）：`selectChoice` 按当前节点是否处于本层最大 x 列推进；moveTo 本身只产事件。官方触发点由 89 组抓包确认，非 `zone_end` 标志。
- **R19**：迷雾 masked 节点已由第一百八十三切片的 shadow（`dnExt.rlv2.truth`）还原，`moveAndBattleStart` 接受 `visibility=2` 的战斗目标并按 shadow 选 stage，key 边改扣 `module.vision`；旧档无 truth 时仍 400（见细节 13、R25-R27）。
- **R20**：历史风险已部分缓解：新增 rogue_4 `scene_ro4_bat5_enter` type=32 抓包闭环；rogue_1/5/6 仍无对应 moveTo 对拍。BATTLE_SHOP 商品/价格仍无完整内容包来源。

- **R21**：链式场景 choices 子集没有完整内容包映射。本实现使用 `NextSceneId`、事件家族和场景编号收窄候选；已闭合的 bat5 续幕与抓包相符，其它主题/分支仍需抓包核实。独立场景（independent=true）来源未取证。
- **R22**：DICE 事件的 `diceEventId/diceRoll` 官方随机值未追（本实现由 `(now,theme,seq)` 派生）；`sancheck` 的 `rerollCount=1` 只有形状证据。
- **R23**：当前支持 rogue_2 的 `choice_ro2_teleport_3`，以及 rogue_3 深埋迷境、rogue_4 隐藏区、rogue_5 岁兽残境和 rogue_6 黑潭的基础流程。rogue_3 两种 `zone_s` 布局已抓包，其它可解析目标用对应楼层图回退。未覆盖的 TELEPORT/JUMP/JUMP_PROB 选项在扣费前拒绝，其余布局与规则的取证边界见[特殊区与区域奖励](../research/rlv2-zone-reward.md)。
- **R24**：MISSION/红点（nodeMission/innerMission）随 selectChoice 的进度变化未实现；多项基础奖励从内容包描述解析，随机/主题专属效果仍有未覆盖分支。

- **R25**：`vision_limitation_up`（提升视野上限的分队/藏品效果）未实现，当前上限只认 `ModuleConsts.MaxVision=6`；`vision` 超过 6 的官方样本未取证。
- **R26**：`zone_s_*` 特区地图的 shadow/揭示规则未取证，本实现维持「无 truth」路径（masked 战斗 400）。
- **R27**：客户端是否强依赖 `moveAndBattleStart` 请求里的 `stageId` 未验证（本实现以 shadow 为准、忽略请求值）；旧档无 truth 时的降级体验未在真机验证。
- **R28**：招募候选池的随机分布/排序与官服不可逐次对拍（FREE 用确定性 seed，只保证同 `now+theme+票号` 可重放）；希望成本曲线为参考实现拟合，无官方数值样本。
- **R29**：候选池只对 rogue_3 的坦克/术师/狙击票实测（32/43/42）；UpgradeTickets、mustExtra/needAssist、其他主题未验证；THIRD_LOW 只有 1 个官方样本。
- **R30**：`closeRecruitTicket` 的语义与唯一官方样本（t_4 state2/result null）矛盾，本实现按参考实现口径（state0/1/2 都可置 3、不删 RECRUIT pending）。
- **R31**：gameSettle 规则核心的 HARD scoreFactor 回退、buff 常量来源、buff.score 上限、detailStr 压缩方式与 `zones.steps` 均为 WEAK；端点接线与 battleFinish/giveUpGame 写 pending 已由阶段2 落地（见细节 17），残余 WEAK 是 CHALLENGE 单样本与 detailStr 未采集字段。
- **R32**：diceChoice 的 REROLL 不重新生成 mutation/reward/virtue——官方唯一 REROLL 样本旧 result 无 mutation，无法验证重投后的效果生成，留给 M 阶段。
- **R33**：mutation id 池（rogue_2_mutation_1..18）的分布与目标干员选择由生成侧决定；LEAVE 只应用 pending 里已写好的 mutation（每名干员最多一种排异的「已带 buff 跳过」无重复样本）。
- **R34**：diceChoice 错误码无官方抓包（沿用仓库 400 BAD_REQUEST）；`pending[0]` 必须是 DICE 是客户端行为推断（DICE 不在头部回 400，官方是否允许非头部未验证）。
- **R35**：骰子生成器仍是占位（`dice_event_content` 全事件随机、固定 6 面、不选组），探针只能用合成 DICE 种子；M 阶段按 `docs/research/rlv2-dice-choice.md` 落地后换真实对局 E2E。


## 附：本切片顺带修正（契约/元数据，非路由语义）

1. `/rlv2/giveUpGame` 的 `result` 由 `source:"client"` 改 `"compat"`（客户端类无该字段，官方 wire 恒 `"ok"`）；无对局时也回 `"ok"`（原回 `1`），与官方 474B/212B 样本一致。
2. `contracts/type-overrides.json` 补手工映射，修掉 `misc.md` 记录的契约元数据缺口：
   - `/reslock/lockInventory` → `ItemRepoReslockInventoryRequest/Response`（delta）；
   - `/reslock/lockConsumable` → `ItemRepoReslockConsumableRequest/Response`（delta）；
   - `/templateTrap/setTrapSquad` → `SetTemplateTrapRequest/SetTemplateTrapResponse`（delta），并显式列出 `trapDomainId/trapSquad` 字段（类在 `Torappu.UI.TemplateTrap/` 子目录，生成器只解析根协议类，类名对了但字段为空）；
   - `/performanceStory/startStory` → request `PerformanceStoryRequest`（响应类在 2.7.71 CS 树不存在，保持 null）。
3. QA17 发现重生成回归（MF-2）：切片171 手工对齐的 12 条 `/user/*` 映射没有持久化到 overrides，全量重生成后被冲掉（4 条变 null、6 条 `fields=[]`、`checkIn`/`login` 字段错乱）。修法不是回退文件（回退会让 `type-map -Check` 失败），而是给 [类型映射生成器](../../tools/contract-gen/src/type_map.rs) 的 `OverrideDef` 增加 `request_fields`/`response_fields`，把这 12 条字段按 HEAD 逐项持久化（confidence 记为 manual-override），重生成后与 HEAD 语义 diff 只剩 confidence 与 4 条本切片目标。
   重新生成后 type-map：348 paths / 192 request+response / 6 request_only / 147 unmatched / 30 overrides。

## 验证与边界

- `tmp/s176/probe.mjs`：giveUpGame 无对局 `{result:"ok"}` 且不写档不写 WAL、有对局八节 null、二次幂等、kill -9 重放一致；`createGame→chooseInitialRelic→chooseInitialRecruitSet→giveUpGame` 全链路回归（含错误主题/难度 400 不写档、真实档 syncData 稳定）。
- `tmp/s187/probe.mjs`：diceChoice LEAVE/REROLL（真实档零差异、mutation/reward、档位重投、8/12 面、400 边界、kill -9 重放）。
- 回归：`tmp/s174/probe.mjs` 54/0（A45 断言已随 giveUpGame 新 wire 更新，QA17 复核确认）、`tmp/s175/probe.mjs` 19/0；`build --workspace --all-targets` 0 warning、`contract.ps1 -Check` 315 endpoints / 348 codes / 311 covered / 348 mappings、`type-map.ps1 -Check` up to date。
- 边界：本审计已覆盖到第一百八十六切片（diceChoice）；`/rlv2/gameSettle` 与 BATTLE_SHOP 消费端点仍未实现，取证见 `docs/research/rlv2-shop-data.md`（336 行）、`docs/research/rlv2-game-settle.md`、`docs/research/rlv2-dice-choice.md`（353 行）。

## 附二：第一百七十五切片（finishEvent）落地状态

- 代码：`crates/dtnext-rules/src/rlv2_map.rs`（新增 800 行，六主题 zone1 生成）+ `rlv2.rs:550` `finish_event`；`crates/dtnext-shard/src/persist.rs:1230` `OP_RLV2_FINISH_EVENT=218`、`crates/dtnext-shard/src/lib.rs:11938` worker / `:12503` 重放、`crates/dtnext-net/src/server.rs:5401` handler。
- 契约：`contracts/endpoints.json` `/rlv2/finishEvent` `planned → implemented`、`handler:"rlv2-finish-event"`、response_layout 只有 `playerDataDelta`；重生成 `generated.rs` 后 `contract.ps1 -Check` = 315 endpoints / 348 codes / **312 covered** / 348 mappings。
- 探针：`tmp/s177/probe.mjs` **158 断言 / 0 FAIL**（六主题 wire 形状、列高/类型/边界、WAL op218 重放、kill -9 前后 zone 逐字节一致、真实档 syncData 零差异、finishEvent p50 0.4ms）；回归 `tmp/s176` 51/0、`tmp/s174` 54/0。
- 已知偏差与后续切片：`record`/`module`/`innerMission`/`population.cost` 未写（细节 5、R10）；rogue_3 预测与迷雾推进：`confirmPredict` 已由第一百七十六切片实现（见附三），`module.vision`/shadow 已由第一百八十三切片实现（见附八）；`createGame` 未生成 `GAME_INIT_MODE_RELIC`（CHALLENGE 首项缺口，D1）；`gameSettle`/`moveTo`/战斗闭环仍为 planned。

## 附三：第一百七十六切片（confirmPredict）落地状态

- 代码：`crates/dtnext-rules/src/rlv2.rs` `confirm_predict`（无局/无 PREDICT 双 400、只写 `current.player`）+ `crates/dtnext-shard/src/persist.rs:1232` `OP_RLV2_CONFIRM_PREDICT=219`、`crates/dtnext-shard/src/lib.rs:11969` worker / 重放、`crates/dtnext-net/src/server.rs:5415` handler。
- 契约：`contracts/endpoints.json` 新增 `/rlv2/confirmPredict`（`surface:"generic"`、body optional-object 空字段、response_layout 只有 `playerDataDelta`）；重生成 `generated.rs` 后 `contract.ps1 -Check` = 316 endpoints / 348 codes / **312 covered** / 348 mappings。
- 探针：`tmp/s178/probe.mjs` **43 断言 / 0 FAIL**（无局 400 不写 WAL、rogue_3 全链 delta 只含 `current.player`、其余节逐字节不变、二次 400、两处 kill -9 重放、rogue_2 无 PREDICT 400、p50 0.26ms/p95 0.33ms）；回归 `tmp/s177` 158/0、`tmp/s176` 51/0、`tmp/s174` 54/0。
- 后续：`/rlv2/moveTo`、`/rlv2/moveAndBattleStart`、`/rlv2/battleFinish`、`/rlv2/chooseBattleReward`、`/rlv2/finishBattleReward`、`/rlv2/gameSettle` 仍为 planned；战斗闭环调研见 `docs/research/rlv2-combat-loop.md`（进行中）。

## 附四：第一百七十七切片（moveAndBattleStart / battleFinish）落地状态

- 代码：`crates/dtnext-rules/src/rlv2.rs` 新增 `move_and_battle_start`、`battle_finish_with_data`、`battle_finish`、`apply_battle_exp` 与 `next_event_index`/`set_event_seq`（`dnExt["rlv2","eventSeq"]`；`create_game`/`finish_event` 同步改）；`crates/dtnext-shard/src/persist.rs` 新增 `OP_RLV2_MOVE_AND_BATTLE_START=220`/`OP_RLV2_BATTLE_FINISH=221`，`crates/dtnext-shard/src/lib.rs` worker 与重放臂；`crates/dtnext-net/src/server.rs` 新增 `Handler::Rlv2MoveAndBattleStart`/`Handler::Rlv2BattleFinish`。
- 契约：`contracts/endpoints.json` 两条 `planned→implemented`（`/rlv2/moveAndBattleStart` response_layout = 顶层 `battleId` + `playerDataDelta`；`/rlv2/battleFinish` 只有 `playerDataDelta`，body `data` required）；重生成后 `contract.ps1 -Check` = 318 endpoints / 348 codes / **314 covered** / 348 mappings。
- 探针：`tmp/s179/probe.mjs` **90 断言 / 0 FAIL**（真实档零差异、三星/二星/败三分支、错误路径、op220/op221 两处 kill -9 重放、p50 0.7/0.9ms）；回归 `tmp/s177` 158/0（C4 已按事件创建计数修正）、`tmp/s178` 43/0、`tmp/s176` 51/0、`tmp/s174` 54/0；build all-targets/release 0 warning。
- 后续：`chooseBattleReward`/`finishBattleReward`（奖励组生成 + `map` 展开 + `show` 语义）、`moveTo`/SCENE/BATTLE_SHOP（证据见 `docs/research/rlv2-move-scene.md`）、`gameSettle`（`GAME_SETTLE` 收尾与结算页）。

## 附五：第一百七十八切片（chooseBattleReward / finishBattleReward）落地状态

- 代码：`crates/dtnext-rules/src/rlv2.rs` 新增 `choose_battle_reward`、`finish_battle_reward` 与发奖分发表（`roguelike_item_type`/`grant_reward_item`/`gain_recruit_ticket`/`add_inventory_relic`/`consumable_add`；全部以 `rlv2.current` 为上下文，背包/骰子/胶囊写兄弟节）；`crates/dtnext-shard/src/persist.rs` 新增 `OP_RLV2_CHOOSE_BATTLE_REWARD=222`/`OP_RLV2_FINISH_BATTLE_REWARD=223`，`crates/dtnext-shard/src/lib.rs` worker 与重放臂；`crates/dtnext-net/src/server.rs` 新增两个 handler。
- 契约：`contracts/endpoints.json` 新增 `/rlv2/chooseBattleReward`（body `index/sub` required）与 `/rlv2/finishBattleReward`（空 body），`planned→implemented`；重生成后 `contract.ps1 -Check` = 320 endpoints / 348 codes / **316 covered** / 348 mappings。
- 探针：`tmp/s181/probe.mjs` **36 断言 / 0 FAIL**（9 组奖励逐组、券/钥匙/骰子/HP 夹取、二次 finish 400、op222 kill -9 重放、两次 sync 逐字节相同、p50 0.34ms/p95 0.49ms）；回归 s179 90/0、s178 43/0、s177 158/0、s176 51/0、s174 54/0。
- 后续：奖励**生成**（分组/金币/概率/`show`）待回调；`moveTo` 与层推进（含 finishBattleReward 的层终点分支）证据见 `docs/research/rlv2-move-scene.md`（367 行）；`gameSettle` 仍 planned。

## 附六：第一百八十一切片（moveTo）落地状态

- 契约：320→321 endpoints、covered 316→317、type mappings 348 不变；`/rlv2/moveTo` 为 `source:"client-observed"`、`type_source:"internal"`（body `to:json` required、response_layout 只有 `playerDataDelta`、envelope delta）。
- 接线：WAL op=224（`persist.rs`），shard 变体/dispatch/worker/重放（重放用 `record.ts` 复算），net `Handler::Rlv2MoveTo`。
- 验证：`tmp/s182/probe.mjs` 94/0（真实档零差异、非法目标不改档不写 WAL、SCENE/BATTLE_SHOP 形状、key 扣钥匙、kill -9 重放、p50 1.86ms/p95 2.14ms）；回归 `tmp/qa19/probe_rev.mjs` 73/0、`tmp/s181/probe.mjs` 37/0、`tmp/s179/probe.mjs` 90/0。
- 同片修复 QA19 M1（9ec41bb）：`chooseBattleReward` 的 `sub` 精确匹配；细节 9 与逐路由表 9 已同步。
- QA20 复核发现两处提交缺陷并修正（`d3e848f`）：切片181 首提交漏了 WAL op224 重放臂（kill -9 后 moveTo 丢失，隔离实验 s182 91/3，补臂后 94/0），且误纳入并行会话的管理后台 `handle_control` 块（干净 HEAD 构建 26 errors）；修正后干净 worktree 下 `cargo build --workspace --all-targets` 与 release 均 EXIT 0。教训：hunk 过滤必须按内容锚定而不是按序号。
- QA20 待修（已排切片182）：`chooseBattleReward` 的 no-op（未知组/已 done/sub 不匹配）仍写 op222 空 WAL 记录（重放无副作用，但不符合「no-op 不写 WAL」）；修法为 rules 返回 changed 标志、worker 仅在 true 时 `log_record`。
- 遗留 WEAK：见细节 11/12/13 与 R17-R27（selectChoice 链式拟合、SHOP 投影、无抓包主题、vision_limitation_up、zone_s 特区、旧档无 truth）。

## 附七：第一百八十二切片（selectChoice）落地状态

- 契约：321→322 endpoints、covered 317→318、type mappings 348 不变；`/rlv2/selectChoice` 为 `source:"client-observed"`、`type_source:"internal"`。
- 接线：WAL op=225（`persist.rs`），shard 变体/dispatch/worker/重放，net `Handler::Rlv2SelectChoice`。
- 同片修复 QA20：S1（`to` 规范化为 `{x,y}` 后写 cursor/trace，多余字段不落盘）、M3（`choose_battle_reward` 返回 changed，worker 只在 true 时写 op222，no-op 不再写空 WAL）。
- 2026-11-23 补齐 type=32 不期而遇路径：内容包生成 SCENE/续幕，按可解析的 `<lose>/<get>` 结算费用与多项道具；`funcIconId=battle` 且无 NextScene 时排队 BATTLE。`moveAndBattleStart(to:null)` 复用 op=220，验证 cursor 对应 type=32、BATTLE state=0、stage 属当前主题，并将 stage 写回地图；battleFinish/战斗奖励/finishBattleReward 复用现有流程。WAL 重放用同一规则。
- 抓包证据：2025-01-20 `scene_ro4_bat5_enter`（type=32）→ `choice_ro4_bat5_1` → `scene_ro4_bat5_1`（`choice_ro4_bat5_3`）→ `to:null,stageId=ro4_t_5` → 奖励 → 原 cursor `WAIT_MOVE`。`ro4_duel_2/3` 属 type=262144「狭路相逢」，不作为不期而遇依据；内容包标记 2.7.91，客户端版本未确认一致。
- WEAK：本次 type=32 战斗闭环验证覆盖 rogue_4 的 bat5 样本。规则用内容包映射和事件家族收窄候选，续幕编号筛选及未知特殊效果仍需其它主题抓包确认。MISSION 进度未实现。
- 2026-11-23 rogue_3 特区抓包：`choice_ro3_portal0301a_2` → `zone_s_3_1a_1`（key 9），`choice_ro3_portal0202a_7` → `zone_s_2_2a_2`（key 88）；按内容包 `gameConst.portalZones` 及 `key=8+index` 定位。Vision 扣费、特殊区图生成/雾区真值、首步移动及末列 leave 回来源 cursor 复用 op=225/224；WAL 同规则重放。取证范围限于这两个入口与布局，现行的跨主题覆盖见 R23。
- 验证：`tmp/s183/probe.mjs` 66/0（9 个 case：链式/进层/EXPEDITION/BATTLE/WISH/INIT 支援/规范化；SIGKILL 重放 player/map/inventory 全等；p50 1.92ms/p95 3.46ms）；回归 `tmp/s182` 94/0、`tmp/s181` 37/0、`tmp/s179` 90/0、`tmp/qa19/probe_rev.mjs` 73/0；干净 worktree build all-targets/release EXIT 0。
- 遗留 WEAK：见细节 12 与 R21-R24。

## 附八：第一百八十三切片（迷雾/vision）落地状态

- 改动：`crates/dtnext-rules/src/rlv2_map.rs`（Grid 增 `real_types/real_stages` shadow、`mask_node`、`generate_zone_with_truth`、隐藏战斗节点 stage 预分配）与 `crates/dtnext-rules/src/rlv2.rs`（truth 读取、`recompute_fog`、`reveal_entry_layer`、`refresh_cursor_fog`、`check_reachable`、`spend_route_key`、moveTo/moveAndBattleStart 用 shadow、finishBattleReward 预写、VISION 奖励、eventSeq 兜底）。
- 契约/端点不变：322 endpoints / 318 covered；WAL 无新 op。
- 验证：`tmp/s184/probe.mjs` 71/0（真实档零差异、连续两场战斗、masked 不泄露、vision 3→2、re-hide、grade15 vision=2、旧档 400 禁猜、导入档 e_16、kill -9 重放逐字节一致）；回归 s183 66、s182 94、s181 37、s179 90、s180 verify 21212；干净 worktree（HEAD+本切片）build all-targets/release EXIT 0。
- 遗留 WEAK：见细节 13 与 R25-R27。

## 附九：第一百八十六切片（diceChoice）落地状态

- 代码：`crates/dtnext-rules/src/rlv2.rs` `dice_choice`（LEAVE/REROLL、`apply_dice_mutation`、`dice_face_count`、`dice_reroll_result`）；`crates/dtnext-shard/src/persist.rs` `OP_RLV2_DICE_CHOICE=229`、`crates/dtnext-shard/src/lib.rs` worker `:12381` / 重放 `:13172`；`crates/dtnext-net/src/server.rs` `Handler::Rlv2DiceChoice`。
- 当前 `/rlv2/diceChoice` 响应包含 `playerDataDelta` 和可选 `pushMessage`。按本仓规则，RL02 的 `choice_ro2_bossa1_2` 掷出 `rogue_2_diceEve_23` 时，LEAVE 领取 `rogue_2_relic_grace_83`，若目标结局改变则随响应发送 `rlv2ChangeEnding`。REROLL 不发放奖励。该分支未核对官服抓包。
- 探针：`tmp/s187/probe.mjs` **109 断言 / 0 FAIL**（真实档零差异、LEAVE 无效果/幂等、mutation、reward、REROLL 档位与二次 400、8/12 面、400 边界不改档、kill -9 重放、PERF diceChoice p95 1-2ms）；回归 s179 90/0、s181 37/0、s182 94/0、s183 66/0、s184 71/0、s185 106/0。
- 后续：M 阶段骰子生成（`docs/research/rlv2-dice-generation.md`）、BATTLE_SHOP 消费端点、`gameSettle` 接线（已由第一百八十五切片阶段2 落地，见附十）。
## 附十：第一百八十五切片阶段2（gameSettle 接线）与第一百八十七切片（商店价格口径）落地状态

### 阶段2：`/rlv2/gameSettle` 接网

- 代码：`crates/dtnext-rules/src/rlv2.rs` `give_up_game`（:537，对局中放弃写 `record.brief` + `GAME_SETTLE` pending）与 `battle_finish`（:1768，失败/终战写 `GAME_SETTLE`+`detailStr`、:1750-1754 局内计数）、`crates/dtnext-rules/src/rlv2_settle.rs`（`build_detail_str` :439、`run_counter_add` :1011）；`crates/dtnext-shard/src/persist.rs` `OP_RLV2_GAME_SETTLE=230`；`lib.rs` 变体/dispatch/worker :12423/重放 :13257/`take_delta_part_with_forced` :21809；`crates/dtnext-net/src/server.rs` handler :5551。
- 契约：`contracts/endpoints.json` 新增 `/rlv2/gameSettle`（`surface:"generic"`、body 空对象、response_layout `game`/`outer`/`playerDataDelta`）；重生成后 `contract.ps1 -Check` = **327 endpoints / 348 codes / 322 covered / 348 mappings**（gameSettle 不在客户端 `ServiceCode.cs`，不计 covered，与 createGame/giveUpGame 同）。
- 探针：`tmp/s186/probe.mjs` **108 断言 / 0 FAIL**（无局 400、giveUp 写 GAME_SETTLE、端点全响应形状与 forced delta、无 pending 400、battleFinish 失败/终战两阶段 crafted seed、真实档零差异、kill -9 重放 save/current 逐字节一致 4 处）；Lead 独立复跑 108/0。
- 遗留 WEAK：见细节 17 与 R31。

### 第一百八十七切片：BATTLE_SHOP 价格/折扣/回收

- 代码：`crates/dtnext-rules/src/rlv2.rs` `build_shop_content`（`item_pool` 增 `fragment`(ty==33)、`half` 按主题、`priceCount=ceil(origCost×ratio)`、`_retainDiscount` 分离、`r2_price_ratio` 拟合 0.4/1/1.5、r4 `recycleGoods` 与 `bank.withdrawLimit=20`）。
- 数据：122 份商店快照离线复算——r2 141 条 3 违例（全部 0 元特殊快照）、r3 371 条 0 违例、r4 417 条 0 违例；r4 recycle 332 条/24 唯一 item 形状 0 违例。
- 探针：`tmp/s188/probe.mjs` **224 断言 / 0 FAIL**（真实档 syncData 两次逐字节一致、r2/r3/r4 各店 goods 逐件核对、r3 半价店 boss 藏品 1→1 证明 ceil、r4 recycle/withdrawLimit 全核对）；Lead 在 settle+shop 合并树上复跑 224/0、回归 s182 94/0。
- 遗留 WEAK：r4 goods 仍 5 件（抓包 9/10 且含 FRAGMENT，属后续切片）、recycle 售价 1/2 无包内来源、r2 rd 触发规则未知、r1/r5/r6 无抓包沿用旧口径、baseCost 例外（`_double_` 券 5 等）未做。

### 18) 招募券助战与存取（2026-11-23）

- **助战列表**：按 PRTS 通用规则仅在初始招募阶段开放；`getTicketAssistList` 由网络层从好友与已登记社交账号读取助战资料，按内容包职业和 `MaxSquadAssistDisplayNum` 筛选。规则层还要求票 `needAssist=true`、state=1 且 `ProfessionList` 包含该职业，写入 `assistList[profession]` 的 `{orig,recruit}` 快照并保留 `needAssist` 原值。WAL op=284 冻结完整筛选结果，重放不查询社交数据。
- **助战招募**：`recruitAssistChar` 只从票内已冻结名单中取 `recruit` 投影，校验初始招募阶段、票资格、职业、UID、干员与希望后，按内容包信赖上限置满信赖并消费对应希望；随后移除 RECRUIT、追加 troop 干员并累加 `dnExt.rlv2.run.assistRecruits`。WAL op=285 记录四个请求字段；response102 抓包的 `chars` 与 `playerDataDelta` 均已实现，`troopInstId` 保持候选值，troop 内 `instId` 使用局内序号。
- **存票闭环**：op=286 按 `StashableTickets` 与 `GameConst.recruitStashMaxNum` 存入变体 id，关闭原票并移除对应 pending；op=287 接受原票索引或存票 id，消费一张并创建/激活新票，候选用 `record.ts` 重放。规则位于 `crates/dtnext-rules/src/rlv2/recruit.rs`，协议分发在 `crates/dtnext-net/src/server/game_modes/rlv2.rs`，分片写入与恢复在 `crates/dtnext-shard/src/rlv2.rs` / `src/replay/rlv2.rs`。
- **剩余 WEAK**：`powerScore` 暂沿用现有社交助战路由的占位值；stash/use 没有配对抓包；真实客户端流程未回归。本轮通过 rules/shard/net 编译与 `contract.ps1 -Check`，不以编译结果替代行为验证。PRTS 证据采用集成战略通用规则页 r448680（2026-11-08），具体主题仍以内容包为准。


## RL06 黑流树海局内推送

以客户端 2.7.71 的 `UIPushMsgPath`、RL06 提示处理器及现有内容包 2.7.91 为依据，机制参考 [PRTS r450683](https://prts.wiki/w/沉沦者的黑流树海?oldid=450683)。以下是服务端触发点，未对照同版本官服完整抓包：

- `rlv2VehicleRandMove { }`：内容表 `IsRandomMove` 载具成功抵达后随网格移动响应发送；走路、普通载具、未完成移动不发送。实际落点依旧由 delta 表达。
- `rlv2GotNodeBuoy { id }`：新布置的特殊气泡随进层或剧情揭示响应发送，`id` 是气泡资源 ID，不是地图索引。剧情原地揭示同时发送 `rlv2NodeChange { nodeList }`；已有相同附件不重发。
- 零件损毁／切回步行、再生／随机获得、超载提示等随触发它们的跨层、招募、场景或缓存领取响应发送。容量本身走 delta，不发 RL04 的负荷提示。网格空步、零步确认和派遣仅在有推送时带可选 `pushMessage`。先行一步的零件奖励继续在归队面板展示，超载仍有独立提示。
- 本机 PC 元数据（SHA-256 前缀 `b441c2bcee7b8fd3`）中，`RoguelikeBattleEventSimpleTrigger` 有 `_TriggerShadvrFirstDieToast`，`RoguelikeBattleEventSimplePushMsg` 含 `eventId` 和 `unitId`。据此，黑流树海在原剧情判定首次记录探险者死亡时发送 `rlv2BattleEventSimple`，两字段来自计数为正、符合 `ShadvrFirstDieTrapIds` 和 `ShadvrDieEventId` 的 SIMPLE 战报。再次死亡、挖掘、放弃和中断均不触发。此为按客户端符号与内容表推定的时机，尚无官服回包或实机验证。


## PC 2.7.91 集成战略 PushMessage 补充

| 成功请求内发生的状态变化 | 响应推送 |
| --- | --- |
| 萨卡兹新增思绪片段；背包上限实际增加 | `rlv2GotRandFragment {fragmentList:[{id,instId,weight,value}]}`；`rlv2LevelUpMaxWeight {count}` |
| 干员获得或失去增益；队伍获得增益；临时雇佣干员入队 | `rlv2GotCharBuff {charList,buffId}`、`rlv2LoseCharBuff {charList}`、`rlv2GotSquadBuff {idList}`、`rlv2MercenaryJoin {charIdList}` |
| 干员因旅行、秉烛或导引等专用派遣离开队伍；当前商店实际换货 | `rlv2Travel {charList,type}`；`rlv2ShopRefresh {}`，水月骰子刷新须等骰子结算成功换货。黑流树海通过商店回收或丢弃入口出售 `rogue_6_scrap_G_18`，仅在同一商店刷新次数减少且货品变化时提示 |
| 界园离开岁兽残识；增加怒意或转为同组平息形态；代理人随机替换通宝 | `rlv2LeaveSkyZone {}`、`rlv2GotWrath {id}`、`rlv2PacifyWrath {cost,gain}`、`rlv2GotRandCopper {id}` |
| 界园投钱结果产生额外弹出、兑换或同一吉凶等级 | `rlv2DrawCopperExtra`、`rlv2DrawCopperExchange`、`rlv2DrawCopperAllLuckyLevel`，均为 `{count}` |
| 黑流树海收藏品实际为某干员新增标记（即刻或招募时）；结算后新增可进入的挑战 | `rlv2RelicAssignCharBuff {relicId,instIds}`；`rlv2UnlockChallenge {topicId,unlockChallengesList}` |

- 黑流树海网格移动、移动开战、空步和行动力归零确认也比较操作前后的干员标记。黑潭耗尽行动力自动离开时，实际解除决斗禁用标记的干员与手动离开时一样收到 `rlv2LoseCharBuff` 提示。
- 黑流树海和萨卡兹的 `chooseInitialRelic` 随响应返回所选分队即时奖励产生的消息，包括入箱零件的 `rlv2GotRandScrap`。无效选择或已消费的选择不重复发奖和提示。此处依据仓内发奖规则，未实机验证。
- 片段、上限、干员增益移除的字段采用实况或客户端 DTO；其他新增触发点来自现有结算规则和对应 DTO，尚未在 PC 客户端逐项实机验证。
- 推送和触发它的状态 delta 同响应返回，失败、无变化、WAL 重放不补发，也不写入存档。挑战已解锁到已完成不等于再次解锁。
- PC 2.7.91 的 `UIPushMsgPath` 含 39 个集成战略常量，服务端有 38 个发送路径。界园雕伥结算伤害、残识藏品任务完成、资源实际倍增分别触发 `rlv2BattleEventSimpleEvilTemple`、`rlv2FinishRelicMission`、`rlv2ItemRandMultiply`。`rlv2TraderReturn` 在本机元数据中仅见常量，驮兽离队按 [RL04 的玩家状态与确认流程](rlv2-bank-trader-2026-11-16.md#交易者返回)处理。
- 同局新入队干员以空增益集为比较基准。黑流树海招募、晋升或即时分配时，按当次藏品专属消息中的干员实例及对应标记排除重复的通用增益提示，保留同批其他增益。该时机按仓内新增增益口径处理，未核实官服展示。

2026 年 11 月的集成战略招募记录见[第 184 切片](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md#rlv2-recruit)和[当期审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#rlv2-recruit)。
