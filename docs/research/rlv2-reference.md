# rlv2 参考实现语义（opendoctoratepy rlv2.py）

> 调研日期：2026-11-13。范围：D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py（3419 行）+ app.py:464-527 的 rlv2 wiring。
> 证据优先级：内容包 roguelike_topic_table > 官方客户端协议/样本存档 > 本参考实现 > 推断。文中「参考」= opendoctoratepy；「TS」= D:/develop/DoctorateTs/app/game/modules/roguelike（从反编译 CS 协议类与官服抓包整理的第二参考，用于补参考实现的桩与响应节规则）。
> 本文只写事实/建议，不改产品代码与契约。

> 实施状态（第一百七十二切片）：本文件的调研已部分落地——`/rlv2/createGame`、`chooseInitialRelic`、`chooseInitialRecruitSet`、`giveUpGame` 已实现（rules `rlv2.rs` + WAL op 214-217），`finishEvent` 与地图生成留第一百七十三切片；口径见 `docs/research/rlv2-slice1-behavior.md` 与 README 第一百七十二切片。

> **实施状态（第一百七十五切片）**：`/rlv2/finishEvent` 已实现（`crates/dtnext-rules-rlv2/src/rlv2_map.rs` 六主题 zone1 生成 + `rlv2.rs` `finish_event` 状态机 + WAL op218）。实现口径与本文 §11 的取证一致：zone 键 `"1"`/`index=1`、节点 `index=x*100+y`、字段白名单、rogue_3 非起点 `type=256+visibility`、rogue_3 进层停在 `PENDING + PREDICT`。**注意**：抓包与参考实现在 zone1 列数上冲突（官方 rogue_1 6 列 13 节点 vs TS 4 列），实现按抓包；`record`/`module`/`innerMission`/`population.cost` 未写（WEAK），详见 `docs/audit/rlv2.md` 细节 5。
## 0. 摘要

- 路由实际 64 条（任务描述 45 条为估算）；其中 24 条有业务实现，40 条是空桩（38 条 return {},202 + 2 条 return {}）。
- 客户端契约只有 37 条 rlv2 ServiceCode（generated.rs:1258-1294，全部 implemented:false，且 TypeMapping 无 request/response schema，见 generated.rs:1644-1680）：参考实现里 13 条有实现、24 条是桩；另有 2 条 /roguelike/* 旧版路由不在参考实现里。反向：参考实现比客户端 ServiceCode 多 27 条路由（多为新主题机制与内部路由）。
- 存档模型：进行中局全量写在 data/user/rlv2.json（独立于 user.json）；每个成功响应都是 playerDataDelta 增量包 modified.rlv2.current；进/退局写 user.json 的 rlv2.current，同步数据另带 rlv2.outer（六主题累计数据）。
- 三处结构性偏差：①每个响应都回全量 current（官方按发生变化的节回增量，TS response.ts:22-46 有抓包统计，多发会破坏客户端合并）；②地图只保留当前层（finishEvent/leaveShop 直接覆盖 map.zones，真实存档保留 1000..1006 多层）；③ro6 zone 键为 1..5，官方/样本为 1000+（data/user/rlv2.json 的 map.zones 键为 1000..1006，TS response.ts:108-132 印证 cursor/trace 也需 +999）。
- 40 条桩覆盖银行、节点任务、战令、骰子、远征、献祭、镀金、图腾、预言、炼金、废品、助战、暂存票等主题机制；其中 24 条属于客户端 37 条 ServiceCode（见 §7），落地不可跳过。
- 参考实现的 createGame 初始数值（hp/shield/capacity 10000、gold 450、population 6）与真实样本（hp 8/10、shield 2、capacity 13、gold 45、population 59/59）不一致，只能当占位值；真实公式需另取证（见 §6 B6）。
- 建议按 §9 的 5 个切片落地；每片都能独立验收，不依赖后续切片。

## 1. 挂载与数据流

- wiring：app.py:464-527 共 64 条 add_url_rule，全部 rlv2.* handler；无鉴权、无并发保护（Flask 单进程 + 明文文件）。
- 请求解析：handlers 一律 request.get_json() 后裸下标取值，缺字段直接 KeyError→HTTP 500；没有 4xx 校验层。
- 落盘：写操作在 return 前调用 run_after_response(write_json, rlv2, RLV2_JSON_PATH)（constants.py:19），即响应发出后再写 data/user/rlv2.json；写失败不影响响应。
- 双存档：data/user/user.json 的 user.rlv2 只有 current + outer（真实样本 keys=current,outer）；进行中局主体只在 rlv2.json。giveUpGame 只把 user.json current 置 None（rlv2.py:30-54），不删 rlv2.json；gameSettle 连 user.json 都不写（rlv2.py:1536-1750）。
- 响应包络：全部路由 = { playerDataDelta: { modified: { rlv2: { current: ... } }, deleted: {} } }。额外顶层字段仅：giveUpGame.result=ok、recruitChar.chars、copper/redraw.copper+divineEventId、gridZone/moveAndBattleStart.battleId、gameSettle.game/outer。
- 时间来源：virtualtime.time()（虚拟时钟；结算 brief.startTs/endTs 用它）；seed 用 os.urandom + server_data.rlv2；无请求级时间校验。

## 2. 状态模型（data/user/rlv2.json）

### 2.1 current 顶层树与写入方

| 节 | 关键字段 | 写入路由 |
| --- | --- | --- |
| player | state(INIT/PENDING/WAIT_MOVE)、property{exp,level,maxLevel,hp{current,max},gold,shield,capacity,population{cost,max},conPerfectBattle}、cursor{zone,position}、trace[]、pending[]、status{bankPut}、toEnding、chgEnding | createGame、chooseInitial*、selectChoice、moveTo、moveAndBattleStart、battleFinish、finishBattleReward、leaveShop、finishEvent、gridZone*、giveUpGame |
| record | brief（battleFinish 写，gameSettle 读） | rlv2BattleFinish、gameSettle |
| map | zones{zoneKey:{id,index,nodes{nodeId:{index,pos{x,y},next[],type,stage?,zone_end?,refresh?,visibility?,fts?}},variation[]}} | finishEvent、leaveShop、moveTo、moveAndBattleStart、battleFinish、gridZone* |
| troop | chars{instId:char}、expedition[]、expeditionReturn、hasExpeditionReturn | createGame、recruitChar |
| inventory | relic{index:{index,id,count,ts}}、recruit{index:ticket}、trap、consumable{}、exploreTool{}（真实样本另有 stashRecruit/stashRecruitLimit） | createGame、chooseInitialRelic、recruitChar、finishEvent、buyGoods、chooseBattleReward |
| game | mode、theme、predefined、outer{legacy[],support}、start、modeGrade、equivalentGrade | createGame；gameSettle 读 |
| buff | tmpHP、capsule、squadBuff[] | createGame；getBuffs 读 |
| module | 主题机制树：san/dice/totem/vision/chaos/fragment/disaster/nodeUpgrade/copper/wrath/sky/gridZone/scrap/weather | createGame 初始化；主题路由写 |

节点类型（参考实现只在 moveTo 显式处理部分）：type=32 → 不期而遇 SCENE；type=8|4096 → 商店 SHOP（rogue_1 为 8，其余 4096）；type=16/512/131072/262144/524288 等在 moveTo 中直接 pass；map 生成时 1=普通战斗、2=精英、4=领袖、512=许愿、zone_end 节点单独标记。type 数值的官方枚举名未在 rlv2.py 出现（见 §10）。

### 2.2 createGame 初始形状（rlv2.py:57-292）

- 请求：theme（rogue_1..6）、mode、modeGrade；MONTH_TEAM/CHALLENGE 归一为 NORMAL（:62-63）。
- 分队：band_length=[None,11,23,14,23,21,22]，按主题生成 band_1..N 作为 initRelic 候选；toEnding 固定 ro{N}_ending_1（:68-76）。
- player.property 占位：exp=0、level=10、maxLevel=10、hp{10000,10000}、gold=450、shield=10000、capacity=10000、population{0,6}、conPerfectBattle=0。
- pending 三条（step [1,3]/[2,3]/[3,3]）：GAME_INIT_RELIC（initRelic.step/items）、GAME_INIT_RECRUIT_SET（option=[recruit_group_1]）、GAME_INIT_RECRUIT（tickets[]/showChar[]/team）。
- module 按主题初始化：rogue_2 san{sanity:100}+dice{id:count:1}；rogue_3 totem+vision{3,isMax:false}+chaos{value,level,curMaxValue:4,chaosList,predict,deltaChaos,lastBattleGain}；rogue_4 fragment{totalWeight,limitWeight:3,overWeight:4,fragments,troopWeights,troopCarry,sellCount,currInspiration}+disaster{curDisasterId,disperseStep}+nodeUpgrade{REST/BATTLE_SHOP/ALCHEMY 的 tempUpgrade/upgradeList}；rogue_5 copper=null+wrath{wraths,newWrath:-1}+sky{zones:{}}；rogue_6 gridZone{needConfirmStepZero:false,stepRemain:0,zones:{}}+scrap{activeVehicle{instId:null,isWalk:1},inventory:{},limit:9}+weather{}；其余主题全 null。
- seed：_random_seed.startGame(theme,modeGrade) 生成 os.urandom(9).hex(),theme,modeGrade 写 server_data.rlv2.rlv2_seed（:254-256、3169-3183）。
- config.rlv2Config.allChars=true 时会跳过招募流程，直接把玩家全部干员塞进 troop.chars（instId=1..N，:260-279）；否则走 initRecruit 3 步。
- 真实初值反证：参考 data/user/rlv2.json 样本的 property 为 hp{8,10}、shield 2、capacity 13、gold 45、population{59,59}、level 9、exp 93，与占位值不同；真实初值应由主题+难度+分队+config/rlv2Config.json.bonus（hp+2/gold+10/capacity+1/tmpHP+1）推导，本仓需另行取证（内容包 roguelike_topic_table 的 difficulty/band 数据 + 抓包）。

### 2.3 外围 user.rlv2.outer

- outer 六主题（rogue_1..6）；真实样本每主题 keys：bank、bp、buff、challenge、collect、mission、monthTeam、record。
- record keys：bandCnt、endingCnt、last、modeCnt、stageCnt；account.py:858-865 在 SyncData 里给每主题 record.stageCnt 注入 stages 表全 1。
- 参考实现的 gameSettle 返回 outer 占位（mission before/after 空数组、missionBp/relicBp/... 的 from/to 固定 16801、spOperatorInfo 空），且不写回 user.json/rlv2.json；真实 outer 回写需另实现。

### 2.4 弃局/结算清理

- giveUpGame：user.json rlv2.current=None；响应 current 八节（player/record/map/troop/inventory/game/buff/module）=null；不清 server seed、不写 outer、不删 rlv2.json。
- gameSettle：只在内存拼 game（brief/record/score）与 outer；响应 current 八节 null；不写任何文件；root seed 仅在 boss 战 buildGameSettle 内由 _random_seed.settle() 清（:3219、3193-3204）。
- 结论：参考实现把「结算」当纯响应，状态清理靠客户端弃局/下次 createGame 覆盖；这与官方同步语义不符（官方结算后 syncData 的 rlv2.current 应为 null、outer.record 更新）。

## 3. 逐路由事实表（64 条）

### 3.1 有业务实现的 24 条

| 路由 | handler:行 | 请求字段（参考实际读取） | 响应包络 | 状态变更（输入→校验→变更→输出） |
| --- | --- | --- | --- | --- |
| /rlv2/giveUpGame | 30 | 无 | delta：current 八节置 null；顶层 result=ok | user.json rlv2.current=None；不删 rlv2.json、不动 seed/outer |
| /rlv2/createGame | 57 | theme, mode, modeGrade（必填；predefinedId/activityId 客户端可传但参考忽略） | delta：current 全量 | 新建 current 全量并落盘 rlv2.json；MONTH_TEAM/CHALLENGE 归一为 NORMAL；生成 root seed；按主题初始化 module；插 3 条初始化 pending |
| /rlv2/chooseInitialRelic | 295 | select（int 索引） | delta：current 全量 | 弹 pending[0]；选中分队 id 写入 inventory.relic.r_0 |
| /rlv2/selectChoice | 324 | choice（str） | delta：current 局部（player.property/pending、map 节点、inventory/module 变化） | 弹 pending[0]；战斗类 choice 插 BATTLE pending；事件类扣/加 player.property/module/inventory 并生成下一 SCENE；choice_leave 回 WAIT_MOVE |
| /rlv2/chooseInitialRecruitSet | 605 | 无（参考不读 select） | delta：current 全量 | 弹 pending[0]；非 allChars 时发 3 张招募票写入 initRecruit.tickets |
| /rlv2/activeRecruitTicket | 635 | id（str） | delta：current 全量 | 插 RECRUIT pending；ticket.state=1、list=玩家全量干员 |
| /rlv2/recruitChar | 657 | ticketIndex（str）, optionId（str→int 索引） | delta：current 全量 + 顶层 chars:[char] | 弹 pending[0]；list[optionId] 写 troop.chars 与 ticket.result、state=2、list=[] |
| /rlv2/closeRecruitTicket | 688 | id（str） | delta：current 全量 | 弹 pending[0]；ticket.state=2、list=[]、result=None |
| /rlv2/finishEvent | 713 | 无 | delta：current 全量 | 清 pending、state=WAIT_MOVE、zone=1；生成 zone1 地图（ro6 额外生成 gridZone/出生点/入口足迹） |
| /rlv2/moveAndBattleStart | 791 | stageId（str）, to（{x,y} 或 null） | delta：current.player | state=PENDING；to 非空时设 cursor 并追加 trace；插 BATTLE pending（theme 箱/骰子 buff） |
| /rlv2/battleFinish | 916 | data（加密战报 str；battleData/battleLog 参考未读） | delta：current 全量 | 解密战报取 completeState；boss+win 生成 GAME_SETTLE pending；普通 win 生成 BATTLE_REWARD pending；非 win 清 pending 回 WAIT_MOVE |
| /rlv2/finishBattleReward | 1016 | 无 | delta：current 全量 | 清 pending；state=WAIT_MOVE；cursor=(0,0)；trace.pop |
| /rlv2/moveTo | 1039 | to{x,y} | delta：current 全量 | state=PENDING；cursor=to；按节点 type 插 SCENE(32)/SHOP(8|4096) pending，其他无事件 |
| /rlv2/leaveShop | 1198 | 无 | delta：current 全量 | 清 pending；x>1→zone+1 并重建当前层 map；x==1→回 (0,0)、trace.pop |
| /rlv2/buyGoods | 1227 | select（数组，取 [0] int） | delta：current 全量 | 按 goods[select].itemId 后缀分类：招募票/藏品/主动道具/探索工具写入 inventory |
| /rlv2/shopAction | 1277 | buy（数组，取 [0]）；无 buy 即离开商店 | 转发 leaveShop 或 buyGoods | 无独立状态变更 |
| /rlv2/chooseBattleReward | 1285 | index（int） | delta：current 全量 | index==0 时新增招募票并激活（插 RECRUIT pending） |
| /rlv2/copper/confirmDraw | 1310 | 无 | delta：current.player | 弹 DRAW_COPPER pending；state=WAIT_MOVE |
| /rlv2/copper/redraw | 1334 | 无 | 顶层 copper[] + divineEventId；delta：module.copper.bag | bag 全部 isDrawn=false；server 计数器派生种子重抽 3 张；divineEventId 硬编码 rogue_5_levelEVE_2 |
| /rlv2/gameSettle | 1536 | 无（body 忽略） | 顶层 game{score...} + outer{...}；delta：current 八节 null | 从 pending[0].content.result 取 brief/record；按 trace 统计战斗；算分与战令；不写任何文件 |
| /rlv2/gridZone/emptyStep | 1782 | 无 | delta：current 全量 | module.gridZone.stepRemain=0、needConfirmStepZero=true |
| /rlv2/gridZone/moveAndBattleStart | 1802 | route（str[] 必填；stageId/squad 参考未读） | 顶层 battleId 假 UUID；delta：current 全量 | gridZoneMoveData 结算移动/步数/足迹；插 BATTLE pending |
| /rlv2/gridZone/moveTo | 1856 | route（str[] 必填） | delta：current 全量 | gridZoneMoveData 结算移动；state=WAIT_MOVE |
| /rlv2/gridZone/readStepZero | 1891 | 无 | delta：current 全量 | 按层生成追猎战斗节点并移到该点；插 BATTLE pending |

### 3.2 空桩 40 条

桩形态：除两条 return {} 外均为 print(json_body) 后 return {},202；参考实现不读 body、不校验、不改状态。请求字段列取自 TS rlv2.schema.ts（按反编译 CS 协议类整理），可直接作为契约草案。

| 路由 | handler:行 | 桩形态 | 请求字段（TS schema，参考未消费） |
| --- | --- | --- | --- |
| /rlv2/battlePass/getReward | 1385 | {} | theme?, rewards?[] |
| /rlv2/setTroopCarry | 1379 | {} | troopCarry[] |
| /rlv2/bankPut | 1391 | 202 | 无字段 |
| /rlv2/bankWithdraw | 1396 | 202 | count? |
| /rlv2/nodeMission/confirm | 1401 | 202 | 无字段 |
| /rlv2/nodeMission/giveUp | 1406 | 202 | 无字段 |
| /rlv2/nodeMission/closeTip | 1411 | 202 | 无字段 |
| /rlv2/readEndingChange | 1416 | 202 | 无字段 |
| /rlv2/rerollNode | 1421 | 202 | nodeIndex |
| /rlv2/upgradeNode | 1426 | 202 | nodeType |
| /rlv2/getTicketAssistList | 1431 | 202 | ticketIndex, profession |
| /rlv2/recruitAssistChar | 1436 | 202 | ticketIndex, profession, assistUid, assistCharId |
| /rlv2/diceChoice | 1441 | 202 | choice? |
| /rlv2/sacrificeChoice | 1446 | 202 | choice?, leave? |
| /rlv2/copper/gild | 1451 | 202 | choice?, leave? |
| /rlv2/expeditionChoice | 1456 | 202 | choice?, leave? |
| /rlv2/game/confirmExpeditonReturn | 1461 | 202 | 无字段 |
| /rlv2/shopBattleStart | 1466 | 202 | 无字段 |
| /rlv2/refreshShop | 1471 | 202 | 无字段 |
| /rlv2/setPinned | 1476 | 202 | id |
| /rlv2/confirmZoneReward | 1481 | 202 | itemType? |
| /rlv2/confirmTraderReturn | 1486 | 202 | 无字段 |
| /rlv2/useStashedTicket | 1491 | 202 | id |
| /rlv2/stashRecruitTicket | 1496 | 202 | index |
| /rlv2/specialZone/leave | 1501 | 202 | 无字段 |
| /rlv2/chooseInitialExploreTool | 1506 | 202 | select |
| /rlv2/alchemy | 1511 | 202 | leave?, index[] |
| /rlv2/alchemyReward | 1516 | 202 | index? |
| /rlv2/battlePass/buyReward | 1521 | 202 | theme, reward, cost |
| /rlv2/confirmPredict | 1526 | 202 | 无字段 |
| /rlv2/copper/change | 1531 | 202 | index? |
| /rlv2/loseFragment | 1752 | 202 | fragmentIndex |
| /rlv2/normal/refreshMission | 1757 | 202 | theme?, index? |
| /rlv2/normal/unlockBuff | 1762 | 202 | theme, buff |
| /rlv2/setSeed | 1767 | 202 | theme?, activityId?, seed |
| /rlv2/useInspiration | 1772 | 202 | fragmentIndex |
| /rlv2/useTotem | 1777 | 202 | totemIndex[], nodeIndex[] |
| /rlv2/scrap/changeVehicle | 1974 | 202 | scrapId?, scrapInstId?, toWalk? |
| /rlv2/scrap/identify | 1980 | 202 | count? |
| /rlv2/scrap/loseScrap | 1986 | 202 | instId |

## 4. 规则语义（按子系统）

### 4.1 开局链（createGame → 3 条 pending）

- createGame 返回全量 current；客户端依次调 chooseInitialRelic（选分队，写 inventory.relic.r_0）、chooseInitialRecruitSet（发 3 张招募票，写 pending[0].content.initRecruit.tickets）、再对每张票 activeRecruitTicket→recruitChar 选 1 名干员，最后 finishEvent 进入 zone 1。
- 每次 chooseInitial*/recruitChar 都无条件 pop pending[0]，不校验 pending[0].type 是否匹配（乱序调用会错位）。
- finishEvent：state=WAIT_MOVE、cursor.zone=1、pending=[]，并用 getMap_new 生成 zone1 地图；ro6 额外生成 gridZone 与出生点、把入口节点写入 trace。

### 4.2 地图与移动

- getMap_new（:2496-2770，非 ro6）：按 zone 派生种子；节点类型权重基础 {1:60,2:15,32:200,wish:20,16:20}，zone>1 时按主题加成（4/128/256/1024/.../524288 等）；列数 zone*2；zone1 固化 200/201/300 三节点；生成后做纵横连边与可达性补边，next 排序。rogue_1 商店 type=8，其余 4096；wish 为 512（rogue_1 为 64）。
- getMap_ro6（:2170-2440）：zone1 用 3 个硬编码模板（data/rlv2_data.py:1271 ro6_zone1_templates）；zone2-5 按 zone_size_settings 随机坐标+BFS 生成连通图，再按 data/rlv2_data.py:2941 ro6_type_dist 分配类型与 FINAL/BATTLE_BOSS；节点结构比普通主题多 realContent/shop/scenes/attach/style/refresh 等。
- moveTo：只处理 32=不期而遇（随机抽 event_choices[theme].enter，生成 SCENE pending）与 8/4096=商店（生成 SHOP pending，goods 见 4.5）；其余类型直接 pass。
- moveAndBattleStart：to 非空时直接把 cursor 设到目标（不校验邻接/是否可达），追加 trace，插 BATTLE pending；不校验 stageId 属于该节点、不校验 squad、不消费理智、不登记 pendingBattle。
- leaveShop：x>1 视为本层结束 → cursor.zone+1 并重建整张 map；x==1 → 回 (0,0) 并 trace.pop。层推进/回退靠坐标约定，不依赖 zone_end 节点。

### 4.3 战斗开始与结算

- BATTLE pending 形状：{type:BATTLE, content:{battle:{state:1,chestCnt:100,goldTrapCnt:100,diceRoll[],boxInfo,tmpChar[],sanity:0,unKeepBuff[]},done:false,popReport:false}}；buffs 由 inventory.trap、exploreTool、buff.squadBuff、全部藏品（relicBuffs）与 data/rlv2_data.py:1 rogue_buffs 按 modeGrade 叠加；rogue_2 额外生成 100 个骰子面与 misc_insert_token_card buff；boxInfo 按主题随机陷阱 id（100 个）。
- battleFinish：decrypt_battle_data(request.data) 取 completeState；completeState∈(2,3) 为胜（PlayerBattleRank PASS/COMPLETE）。
- 结局判定：end_stage 映射（:920-930）只覆盖 ro5（ro5_ending_1..4→ro5_b_4..7）与 ro6（ro6_ending_1..3→ro6_b_4/5/6 等）；节点 stage 命中映射且 win → 生成 GAME_SETTLE pending（index 接上一事件 e_N+1，否则 e_144；brief 写入 record.brief）。
- 普通战斗 win → pending 置为单条 BATTLE_REWARD（仅 1 张 theme_recruit_ticket_all）；非 win → 清 pending 回 WAIT_MOVE（can_lose 恒 False，失败不扣血不结算）。
- finishBattleReward：清 pending、回 WAIT_MOVE、坐标归零、trace.pop；chooseBattleReward 只处理 index==0（发票并 activate），其他 index 空操作。
- 缺口：没有首通/掉落/经验/金币/藏品奖励；战报只取 completeState，不校验战报属于本局；不写任何 pendingBattle 凭证。

### 4.4 招募

- 票结构：inventory.recruit[t_i]={index,id:theme_recruit_ticket_all,state:0/1/2,list[],result,ts,from:initial/shop/battle,mustExtra:0,needAssist:true}；state 0=未激活、1=已激活可选、2=已招募/关闭。
- activeRecruitTicket：插 RECRUIT pending，list 直接填玩家全部干员（getChars）。
- getChars（:2022-2082）：读玩家 troop.chars；对 evolvePhase==2 的干员克隆一份降级版（evolvePhase=1、level-10、第三技能 unlock=0、specializeLevel=0、currentEquip=None），阿米娅额外按 tmpl 展开异格；每个实例补 instId/type=NORMAL/upgradeLimited/upgradePhase/isUpgrade/isCure/population/charBuff/troopInstId。
- recruitChar：list[optionId] 写 troop.chars（instId 用 getNextCharId 递增）、ticket.state=2/result=char/list=[]；响应额外带顶层 chars:[char]。
- closeRecruitTicket：state=2、list=[]、result=None。

### 4.5 商店/银行

- moveTo 商店节点时 getGoods（:1051-1112）硬编码商品：1 张 theme_recruit_ticket_all + archiveComp.relic.relic 全部藏品 + difficultyUpgradeRelicGroups 全部藏品 + archiveComp.trap.trap 全部陷阱；价格 priceId=theme_gold、priceCount=0、origCost=0。
- buyGoods：按 itemId 子串分类写货：_recruit_ticket_ → 新票并激活；_relic_ → inventory.relic.r_N；_active_tool_ → inventory.trap；_explore_tool_ → inventory.exploreTool.e_N。不扣钱（价格 0）、不校验 select 越界。
- shopAction：buy 为空→leaveShop，否则 buyGoods(buy[0])；recycle/leave 字段参考未实现。
- bankPut/bankWithdraw 是 202 桩；player.status.bankPut 由 createGame 置 0，结算 brief 里 buffBankPut 直接读它（恒 0）。

### 4.6 铜币（rogue_5）

- finishEvent 进 ro5 时 _rlv2.ro5_drawCopper()：从 roguelike_topic_table.details.rogue_5.items 里筛 type==COPPER，随机 7 个生成 bag c_0..c_6{id,isDrawn,layer:-1,countDown:-1,ts}，再随机抽 3 个标记已抽；生成 DRAW_COPPER pending（divineEventId 固定 rogue_5_levelEVE_2）。
- copperConfirmDraw：弹 pending、WAIT_MOVE。
- copperRedraw：bag 全部 isDrawn=false；用 server_data.rlv2.copper_redraw_count 派生种子，random.sample(0..6,3) 标已抽；返回顶层 copper[]+divineEventId，写 module.copper.bag。
- copper/gild、copper/change 是 202 桩。

### 4.7 rogue_6 gridZone/scrap（已实现的 4 条）

- module.gridZone={needConfirmStepZero,stepRemain,zones{zoneId:{nodes{nodeId:{content{savage,shop},show,state}}}}}；finishEvent 进入新层时用 ro6_gridZoneHandle 生成全节点骨架并把 zone data 写入 module.gridZone.zones[zoneId]。
- gridZoneMoveData（:3070-3157）：步行时 route 为不含起点的途经节点序列，逐格校验 next 相邻，步数=节点数；载具时 route=[起点,终点]，耗步取 roguelike_topic_table.modules.rogue_6.scrap.moveScrapData[scrapId].step，扣 useCnt，归零后卸下车；到达后 node.fts=now、visibility=0，gridZone.stepRemain 扣减，归零置 needConfirmStepZero。
- gridZone/moveTo 走同一套，state=WAIT_MOVE；gridZone/moveAndBattleStart 额外插 BATTLE pending 与顶层 battleId；gridZone/emptyStep 直接置 stepRemain=0；gridZone/readStepZero 按层从固定 stage 列表随机抽追猎关，在 (10,层号) 生成 type=4 节点并移到该点开战。
- scrap/changeVehicle、scrap/identify、scrap/loseScrap 是 202 桩；scrap.inventory 只在载具移动时被扣减。

### 4.8 结算（gameSettle）

- 输入：pending[0].content.result（GAME_SETTLE 事件里的 brief/record，battleFinish 时已生成）；body 忽略。
- record 补 countBattle（按 trace 去重：stage 前缀 roN_n_/e_/b_ 判普通/精英/领袖，ro6_b_5 不计领袖；否则按节点 type 1/2/4 判定）。
- 分数 detail 7 行：[通过层数, zone_scores[层数]]、[步数, 步数]、[普通战斗×10]、[精英×20]、[领袖×30]、[物品数×5]、[招募数×2]；zone_scores=[0,40,80,150,270,400,550,650]；scoreFactor 从 details[theme].difficulties 按 mode+modeGrade 查；score=sum*round(factor*100)//100；buff 固定 1.1；bp.cnt=score*1.1；bp.from 硬编码 15717、to=from+cnt；accumulation=[12623,12623+score]；gp=0。
- 响应：顶层 game{brief,record,score{detail,scoreFactor,score,buff,bp,gp,gpChange,accumulation}} + outer{mission{...},missionBp/relicBp/.../scrapBp,gp,spOperatorInfo}；playerDataDelta 八节 null。
- 不落盘、不回写 outer/record、不清 seed、不写 user.json（见 2.4）。

## 5. 数据依赖

### 5.1 内容包 roguelike_topic_table（参考用 data/excel/roguelike_topic_table.json）

| 路径（参考小写键） | 用途 | 证据 |
| --- | --- | --- |
| details.<theme>.stages | 关卡池：键与 isElite/isBoss；shop/战斗节点随机抽 stage；stage id 前缀 roN_n_/e_/b_ 分类 | rlv2.py:2102-2147、2566-2571、3362-3376 |
| details.<theme>.choices | 事件选项→nextSceneId（choice 表） | rlv2.py:427、487 |
| details.<theme>.items | 道具表：type==COPPER 用于 ro5 铜币；事件 get 按子串匹配道具 id | rlv2.py:3046-3047、527-580 |
| details.<theme>.relics | 藏品 buffs（战斗 buff 叠加、商店商品池） | rlv2.py:2804-2809、2990-3017 |
| details.<theme>.squadBuffData | 分队 buffs | rlv2.py:2812-2813 |
| details.<theme>.archiveComp.relic.relic | 商店商品：全部藏品 id | rlv2.py:1067 |
| details.<theme>.archiveComp.trap.trap | 商店商品：全部陷阱 id | rlv2.py:1098 |
| details.<theme>.difficultyUpgradeRelicGroups | 商店商品：难度藏品组 relicId | rlv2.py:1081-1097 |
| details.<theme>.difficulties | 结算 scoreFactor（modeDifficulty/grade/scoreFactor） | rlv2.py:1581-1588 |
| details.<theme>.milestones | 源流等级换算（本仓勋章已用） | medal_progress.rs:404-428 |
| modules.rogue_6.scrap.moveScrapData.<scrapId>.step | ro6 载具移动耗步 | rlv2.py:3117-3119 |

### 5.2 外置/自定义数据

- data/rlv2/event_choices.json（473,305 字节，人工维护的事件脚本，docs/DEVELOP.md:72 有格式说明）：不期而遇事件池 enter、事件选项 choices、lose/get/m_lose/m_get/i_get/i_lose、战斗关卡 nextSceneId；参考实现的主要玩法数据源。
- server/data/rlv2_data.py（88,377 字节）：rogue_buffs（各主题难度 buff 表，:1）、test_data（:777，未启用）、ro6_zone1_templates（:1271，3 个 zone1 模板）、ro6_type_dist（:2941，各层节点类型占比）、ro6_template_spawn（:3007-3008，模板出生点）。
- config/rlv2Config.json（525 字节）：allChars、bonus、zoneSettings 等全局配置。
- data/user/rlv2Settings.json（47,609 字节）：stageZone 映射（stage→层号）；data/user/rlv2UserSettings.json（56 字节）：initialChars。
- data/user/rlv2.json（200,746 字节参考样本）：真实 current 形状与 ro6 zone 键（1000..1006）证据；data/user/user.json：user.rlv2.current/outer 形状。

### 5.3 本仓对应能力（落地时复用，勿重造）

- 内容包读取：crates/dtnext-data/src/lib.rs:179 Package::record(table,field,key)/:195 record_list；表清单含 roguelike_topic_table（tools/data-package/src/tables.rs）；字段名按内容包 PascalCase（Details/Milestones/TokenNum/Level，medal_progress.rs:404-428 已有用例）。
- 战斗结算内核：crates/dtnext-rules/src/combat/battle.rs:205/:279 complete_state 解析、:1427-1439 战报字段提取；各类 battleFinish 在 crates/dtnext-shard/src/lib.rs:3681/3706/3720/3770/3774/3778/4064/4269 等已有分发范式，rlv2 可按同构接入（战报 data 解密与 CommonFinishBattleRequest 见 docs/audit/battle.md:230-234）。
- 勋章回算已读 rlv2.outer：crates/dtnext-rules/src/progression/medal_progress.rs:223-232 rlv2_theme、:404-428 rlv2_bp_level；rlv2 落地后这些勋章可自然点亮。
- 契约现状：37 条 rlv2 ServiceCode 均 implemented:false（generated.rs:1258-1294），TypeMapping 只有路径+Plain envelope、无 request/response schema（generated.rs:1644-1680）；落地需按 TS schema 或抓包补契约。

## 6. 缺陷/风险清单（按严重度）

B1 全量 current 响应（严重）：所有成功路由都把整个 rlv2 写进 current；TS response.ts:22-46/72-86 记录官服按路由只回变化节，多发 game/troop 会导致客户端状态合并崩溃。修法：按 TS 的 SEC 表过滤（CORE/CORE_MAP/CORE_MODULE/RECRUIT_CHAR 等）。
B2 gameSettle 不落盘（严重）：rlv2.py:1536-1750 无 write_json，不清 user.json rlv2.current，不写 outer.record；bp.from=15717、accumulation=[12623,...]、buff=1.1 为硬编码（:1591-1612）。结算后客户端继续旧局，源流等级/累计分错误。
B3 ro6 zone 键不一致（严重）：getMap_ro6 用 str(zone) 1..5 作 map.zones 键（:2281-2288），cursor.zone/trace.zone 也是 1..5；官方样本 map.zones=1000..1006（data/user/rlv2.json），TS response.ts:108-132 明确 cursor/trace 输出需 +999。客户端 ro6 地图会找不到 zone。
B4 只保留当前层地图（严重）：finishEvent:727 与 leaveShop:1206 都直接覆盖 map.zones 为当前层，历史层丢失；gameSettle 的 record.zones（:1550-1556）因此只有当前层，通过层数/回溯错误。真实存档保留全部层。
B5 selectChoice 物品发放未实现（高）：add_item 是 TODO 返回 {}（:3020-3022）；get 分支只 random.choice 不写库存（:523-580）；theme 分支拼写 rouge_1（:526/:556，实际 theme=rogue_1）→ rogue_1 命中失败时 item_list 空 random.choice 抛 IndexError→500。
B6 createGame 初始数值占位（高）：hp/shield/capacity 10000、gold 450、population max 6 与真实样本不符（见 2.2）；真实公式需主题/难度/分队+rlv2Config.bonus 推导。
B7 战斗无合法性校验（高，安全/经济面）：moveAndBattleStart 不校验邻接/stageId/squad，battleFinish 只信客户端战报的 completeState，且无 pendingBattle 凭证；可任意关卡开战、伪造胜利刷票/结算。修法：沿用本仓 battle pendingBattle 模式（battleId+settled 校验）。
B8 战斗奖励只有 1 张招募票（高）：非 boss 胜利只发 theme_recruit_ticket_all，无金币/藏品/经验/掉落（:970-998）；与官方战斗奖励差距大。
B9 40 桩（高）：见 §3.2；其中 bankPut/bankWithdraw/nodeMission 3 条/助战/刷新商店/暂存票/gild/dice/expedition/sacrifice 等 24 条属于客户端 37 条 ServiceCode，必须实现才能完整跑主题机制。
B10 错误处理缺失（中）：缺字段/非法 choice 直接 500；无业务错误码；客户端会卡死重试。建议补 4xx/业务 result。
B11 giveUpGame 响应与官方不符（中）：八节 null，而 TS GIVEUP 节为 player+record（response.ts:45）；且不删 rlv2.json、不清 server seed。
B12 招募池=玩家全量干员（中）：非官方券池；allChars 配置会跳过招募直接满编（:260-279）；精二降级克隆规则为自造（:2038-2064）。
B13 铜币重抽自造（中）：redraw 用 server 计数器派生种子、random.sample 固定 3 个，与 bag 未抽数量/官方规则无关；divineEventId 硬编码。
B14 商店自造（中）：商品全表 0 价（:1051-1112）、不扣款、无刷新/折扣/银行；refreshShop/shopBattleStart 是桩。
B15 结算分数硬编码（中）：zone_scores、buff 1.1、bp.from/accumulation 常量（:1565-1612），需官方公式/抓包复核。
B16 战斗失败不结算（中）：非 win 直接清 pending 回 WAIT_MOVE（:964-969），不扣血不判负；can_lose 恒 False；失败语义缺失。

## 7. 与客户端 37 条 ServiceCode 的覆盖差

- 客户端 ServiceCode 共 39 条 ROGUELIKE_*：37 条 /rlv2/* + 2 条旧版 /roguelike/*（chooseInitialScene、upgradeChar，见 generated.rs:1295-1296）。37 条 rlv2 路径在参考实现中全部存在，但 13 条有实现、24 条是桩。
- 参考实现比客户端契约多 27 条路由：createGame、giveUpGame、buyGoods、leaveShop、copper/confirmDraw、copper/redraw、setTroopCarry、battlePass/getReward、battlePass/buyReward、confirmPredict、copper/change、gameSettle、loseFragment、normal/refreshMission、normal/unlockBuff、setSeed、useInspiration、useTotem、alchemy、alchemyReward、gridZone/emptyStep、gridZone/moveAndBattleStart、gridZone/moveTo、gridZone/readStepZero、scrap/changeVehicle、scrap/identify、scrap/loseScrap。
- 差集含义：这 27 条多为「进局/结算/主题机制」路由，客户端通过内部 ServiceCode 或其它前缀调用；实现时以客户端抓包实际路径为准（契约需补一条条 implemented 与 schema）。

## 8. 本仓缺口（rlv2 从零开始的部分）

- 无 rlv2 分区模型/读写（grep crates 只有 medal_progress 读取 rlv2 的引用、data-package 白名单；无 rules/rlv2 模块）；需要新增 rules 层 rlv2 状态机 + shard 路由 + WAL 重放 + net 路由注册。
- 无事件脚本数据：event_choices.json 需从参考仓库移植/自行提取（473KB，人工维护，格式见 docs/DEVELOP.md:72）；需确认可作为仓库数据资产落地（版权/来源标注）。
- 无 ro6 硬编码数据：rlv2_data.py 的模板/类型分布/难度 buff 需等价迁移（88KB），或从客户端资产提取。
- 无 rlv2 战斗凭证/结算链路：需复用 battle 内核的 pendingBattle/战报解密；rlv2 battleFinish 需与 start 成对，且结算奖励走 grant 引擎。

## 9. 建议切片（5 片，均可独立验收）

### 切片 1：状态分区+开局链（最小可跑）
范围：createGame/chooseInitialRelic/chooseInitialRecruitSet/finishEvent/giveUpGame；rlv2.current 分区落盘与 delta 响应；theme/mode/modeGrade 校验；root seed。
验收：① createGame(theme=rogue_1,mode=NORMAL,modeGrade=0) 返回 current 全量且重登后可从 rlv2.current 恢复；② 3 条 pending 依次消费后 finishEvent 生成 zone1 map（节点数>0、cursor.zone=1）；③ giveUpGame 后 syncData 里 rlv2.current=null；④ 真实档首次 sync 的 rlv2 分区零差异；⑤ SIGKILL 后重放一致。

### 切片 2：招募链
范围：activeRecruitTicket/recruitChar/closeRecruitTicket + 干员线格式转换（getChars 的精二降级克隆/阿米娅模板）；allChars 配置关闭。
验收：① 券 state 0→1→2；② 招募 1 名干员后 troop.chars 新增且实例字段齐全；③ 响应顶层 chars 与 ticket.result 一致；④ 重登继续招募不重复/不丢失。

### 切片 3：地图/事件/战斗闭环（rogue_1..5）
范围：moveTo、selectChoice（含事件脚本子集）、moveAndBattleStart、battleFinish、finishBattleReward、chooseBattleReward、getMap_new；BATTLE/SCENE/SHOP pending 事件；战报 completeState 与 pendingBattle 校验；普通/精英/领袖战斗与结局映射（先 ro5/ro6，低主题后续补）。
验收：① zone1 普通战斗胜利→领票→继续移动；② 战斗失败分支行为明确（按官方：扣血/失败结算，或先实现占位并文档标注）；③ 结局关卡胜利生成 GAME_SETTLE pending；④ 伪造 battleId/重放 finish 被拒。

### 切片 4：商店/铜币/结算+outer 回写
范围：moveTo 商店节点、shopAction/buyGoods/leaveShop（先按内容包构造商品并扣款/校验）、copperConfirmDraw/copperRedraw、gameSettle（分数公式+outer.record/bp 回写+user.json 清理+seed 清理）。
验收：① 商店买 1 件藏品扣 theme_gold 且 inventory 正确；② ro5 进层抽 7 铜币、confirmDraw 后 clearing；③ 结算后 user.json rlv2.current=null、outer.<theme>.record 更新、score detail 每行可独立复算；④ SIGKILL 重放结算幂等（重复 gameSettle 拒绝）。

### 切片 5：ro6 gridZone/scrap + 客户端 24 条桩补齐
范围：gridZone/emptyStep/moveTo/moveAndBattleStart/readStepZero（参考已实现，需按本仓状态机重写）、scrap 3 条、map.zones 键 1000+ 映射；再补 bankPut/bankWithdraw/nodeMission×3/refreshShop/getTicketAssistList/recruitAssistChar/stash 票/gild/dice/expedition/sacrifice/upgradeNode/rerollNode 等客户端 ServiceCode 内桩。
验收：① ro6 进层后 map.zones 键=1000+、cursor/trace 同步映射；② 步行/载具移动耗步与 stepRemain 正确；③ stepZero 追猎节点生成并可开战；④ 客户端 37 条 ServiceCode 全部返回非 202 业务响应（可空操作但需正确 envelope）。

## 10. 未验证/待抓包

- 节点 type 数值的官方枚举名与完整语义（参考实现只处理 32/8/4096，其余 pass）；TS models.ts/theme-model.ts 有候选映射，需以抓包/客户端枚举确认。
- createGame 真实初值公式（hp/gold/capacity/population 与主题、难度、分队关系）；本仓需用内容包 difficulty/band 数据+抓包复算。
- 官服各路由响应节过滤集合：TS response.ts:22-46 有 2026-08 抓包统计，可直接采用，但仍建议本仓抓包抽验。
- 40 条桩的官方语义（银行存取、节点任务、战令领奖/直购、骰子/献祭/镀金/远征、炼金、废品、助战、暂存票、刷新商店、zone reward、setSeed、useTotem、normal/unlockBuff 等）：TS 有实现但不保证与官服一致，需逐条抓包核对后再写契约。
- 低主题（rogue_1..4）的 boss/ending 映射缺失（end_stage 只有 ro5/ro6）；低主题结算行为需确认是走 boss 节点还是别的条件。
- gameSettle 的 scoreFactor/bp 换算、buff=1.1 是否为战令加成、accumulation 基数来源（12623/15717 明显是账号累计值样本）。
- event_choices.json 的数据来源与更新方式（参考仓库人工维护；是否有官方客户端可提取的等价事件数据）。

## 11. zone1 / finishEvent 取证结论（2026-11-13 两路调研，切片174 归档）

> 来源：两路并行只读取证，明细表在 `tmp/rlv2/zone1-captures.md`（657 行，抓包挖掘）与 `tmp/rlv2/zone1-algorithm.md`（478 行，TS 算法通读）；本节只留实现 finishEvent 必须的事实与结论，tmp 目录不入库。

**A. 官方抓包对地图键的结论（覆盖第三方数据）**

- `map.zones` 的键就是字符串 `"1"`（zone 体 `{id:"zone_1",index:1,nodes,variation}`），254 份含地图的官方响应里键只出现 1..7/9/88，**没有 1000+**；`cursor.zone` 与 `trace.zone` 同样是 1、无 +999。
- `docs` 早期引用的 LocalArknights `data/rlv2_zones.json`（1000 起、节点带 type）来源不明，与原始官方响应冲突时**以官方响应为准**。
- 节点 index 是字符串 `"x*100+y"`（如 `"101"`）；zone 体只有 `{id,index,nodes,variation}` 四个字段（zone 上没有 type）。
- 纵向边（同列相邻）必双向且带 `key:true`；跨列边只进下一列，但 **dy 不限**（TS 的 ±1 假设被官方样本推翻，例如斜跨列的 key 边）。

**B. zone1 逐主题形状（有抓包的主题）**

- `rogue_1`：6 列 13 节点，variation 固定 `variation_1`，另有固定补的 200/201/300 三节点（层尾 type=8）。
- `rogue_2`：5 列 7 或 9 节点；9 节点局固定 variation 组合（`variation_5`+`variation_3`）、含多个 WISH 节点与 1 条跨列 key 斜边。
- `rogue_3`：4 列 9/10 节点；x0 有两个起点、x3 有两个 zone_end；含 UNKNOWN(256) 节点与 `visibility` 迷雾字段。
- `rogue_4`：sarkaz 固定列布局（zone1 无 zone_end）；`rogue_5`：硬编码 F1 节点表；`rogue_6`：GRID_ZONE 生成（zone 键 1000）。**4/5/6 无抓包** ⇒ 实现优先级最低、判定标未验证。

**C. finishEvent 状态机（分主题）**

- `rogue_1/2`：`player.state=WAIT_MOVE`、`pending=[]`；`cursor={zone:1,position:null}`、`trace=[]`（首条 trace 在 moveAndBattleStart 才写）。
- `rogue_3`：`player.state=PENDING`、`pending=[{index:"e_6",type:"PREDICT",content:{predict:{}}}]`（e_7 同类），同时写 `module.totem.predictTotemId`/`vision`，并在 delta 的 `deleted.rlv2.current.module.chaos` 里删 `predict`；`confirmPredict({})` 后才 WAIT_MOVE。
- 提前 finishEvent（`state=INIT` 且队首 pending 是 `GAME_INIT_MODE_RELIC`）：只消费该事件、发 2 枚藏品、state 仍 INIT、不生成地图、不报错；pending 的 index 不重排。
- 响应节只含变化节（如 `[player,record,map,buff]` 或 `[player,record,inventory,map]`），不是固定全集。

**D. 确定性缺口（实现时必须处理）**

- TS 只有「种子模式/自定义种子」局是键控随机；普通局 `_gameSeed` 只在内存、`seedRandom` 回落系统 `random()`，重启后不可复现；`rogue_6` 全用 `random()`。
- Rust 侧必须把 run seed 持久化到 `dnExt`（或等效服务端字段），或把生成出的 zone 节点整体放进 WAL 操作载荷，否则 kill -9 重放会得到另一张地图。

**E. 抓包仍无法确定**

- 节点类型权重与逐主题追加权重（TS 硬编码，无可对拍样本集）；边规则的全部例外（trail/glade 起点、重复边、cycle）；variation 生成公式（9 节点局为何固定那对 variation）；vision 数值公式；rogue_4/5/6 的完整 zone 形状。

## 附录：参考索引

- wiring：D:/develop/ref/opendoctoratepy-ex-public/server/app.py:464-527
- 参考实现：server/rlv2.py（区间见 §3 表）；单文件存档路径 constants.py:19-22；外置数据 paths constants.py:29-32、46。
- 参考数据：data/rlv2/event_choices.json、data/user/rlv2.json、data/user/rlv2Settings.json、data/user/rlv2UserSettings.json、config/rlv2Config.json、server/data/rlv2_data.py。
- 官服协议/抓包整理（第二参考）：D:/develop/DoctorateTs/app/game/modules/roguelike/rlv2.schema.ts:25-363（请求字段）、rlv2.routes.ts:198-923（路由+handler）、response.ts:22-46/72-171（响应节过滤）、:108-132（ro6 zone 映射）；模块文件清单见该目录（battle/map/event/shop/settle 等 70+ 文件）。
- 本仓：crates/dtnext-data/src/lib.rs:179/195；crates/dtnext-rules/src/progression/medal_progress.rs:223-232/404-428；crates/dtnext-rules/src/combat/battle.rs:205/279/1427-1439；crates/dtnext-shard/src/lib.rs:3681-4269；crates/dtnext-contract/src/generated.rs:1258-1294/1644-1680。
- 相关文档：docs/audit/battle.md:230-234（战报 data 解密）；docs/design.md:1666（rlv2.outer 勋章依赖说明）；docs/DEVELOP.md:72（event_choices 格式）。
