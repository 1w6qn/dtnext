# crisis / crisisV2 语义规范（参考实现 → DoctorateNext M2 切片）

> 参考实现：D:/develop/DoctorateTs（OpenBachelor 系，TypeScript）。客户端契约：reference/client-src/Assembly-CSharp（2.7.71 反编译）。
> 证据分级：【读码】本机读取源码/反编译；【统计】本机脚本统计；【推断】由代码推得未运行；【未确认】未取证。
> 本文件只描述参考实现现状与 DN 落地建议，不含代码改动。行号默认指 app/game/modules/crisis/。

## 0. 结论先行

1. 18 个端点全部 POST、全部 delta envelope；参考实现全部实现了（与 shop 不同，无 404 缺口）。V1 挂在 /crisis/*，V2 挂在 /crisisV2/*，后者由重写中间件转成 /crisis/v2/*（app/game/routes.ts:124、:178）。【读码】
2. 战斗数据：crisis V1/V2 battleFinish 都不读取、不解密 AES 战斗数据（V1 body 为 z.object({})、handler 直接忽略；V2 只声明 battleLog?:string 且不消费）。因此与 tower 不同构，M2 不需要 AES 解密即可对齐参考实现行为。【读码】
3. V1 是旧赛季协议的轻量投影：battleStart 只按所选符文累加风险点存进程内 Map；battleFinish 只更新 permanent.point/topPoint（历史最高），没有胜败、没有 completeState、没有任何奖励发放；进程重启上下文丢失。【读码】
4. V2 也是"仅状态机"：battleStart 校验地图属于当前赛季并存 Map；battleFinish 按 runeSlots 纯规则计分（6 维）、写 highest、把挑战/指标集/奖励节点标为 READY(1)、发勋章事件；不校验战斗合法性、不消费客户端战斗数据。【读码】
5. 18 个端点里唯一会真正发物品的是 V2 confirmMissions（CHALLENGE/RUNEPACK/TREASURE 的 1→2 迁移后按静态地图 JSON 发奖，统一物品管道入账）；V1 三个 challengeReward* 只写领取时间戳，items 恒空。【读码】
6. 商店 V1 buyGoods / V2 buyGood 没有价格、库存、货币、商品定义表：只按 goodId+count 累加 shop.info 购买记录，items 恒空（注释明确是简化行为）。不可照抄为"可购买"语义。【读码】
7. 内容数据分两层：内容包 FBO 里只有 crisis_table 的 13 条 SeasonInfo 与 crisis_v2_table 的 SeasonInfoDataMap/ScoreLevelToAppraiseDataMap/BattleCommentRuneData；地图节点/符文计分/挑战/奖励/商店商品定义只存在于参考仓库 data/crisis、data/crisisV2 的 JSON（DN 当前没有）。要让 18 端点返回真实内容，必须先导入这批 JSON。【统计】
8. V2 getInfo 直接把选中的静态 JSON 原样返回（ts/info/playerDataDelta），不写玩家存档；V1 getInfo 会改缓存对象并回写 lst/nst/training.nst 四个标量，且把每个赛季 temporary 覆盖为"次日临时数据"（就地改共享缓存是缺陷，Rust 不要照抄）。【读码】
9. V2 getSnapshot 恒返回 detail:{}、simple:{}，没有数据来源；这是客户端对比功能的空实现，M2 可原样 stub。【读码】
10. 无战斗内核不影响 18 个端点对齐：参考实现本身就不消费战斗数据。V1 只要保留 battleStart 的 rune 列表（落档或 WAL），V2 只要保留 mapId+runeSlots，即可完整复现响应与状态迁移。【推断】
11. 最大风险：V1 评分/段位完全信任客户端 rune 选择（battleStart 后立刻 battleFinish 即可刷 point/topPoint/勋章进度）；V2 同理可自选最高分 runeSlots 刷 scoreRecord/newRecordTs/节点 READY。参考实现无战斗凭证、无 completeState、无战斗合法性校验，不能当安全基线。【读码】
12. 落地前置条件：contracts 追加 18 条（delta + response_layout）、rules/crisis 模块、shard 18 个 OP（当前最大 OP=163，见 persist.rs:1045 之后的 shop 段）、net 18 个 handler、外置 data/crisis 与 data/crisisV2 JSON 目录（对标 data/shop 的加载方式）。【读码】

## 1. 端点清单与客户端契约

| # | service（无前导 /） | 参考路由 | CS 2.7.71 请求类/字段 | 参考响应非 delta 字段 | 备注 |
|---|---|---|---|---|---|
| 1 | crisis/getInfo（+旧别名 getCrisisInfo） | routes.ts:117（别名 :110） | V1 类已被 2.7.61 移除；内部 schema z.object({}) | ts, data | 返回静态文件；delta 非空 |
| 2 | crisis/battleStart | routes.ts:130 | 无 CS 类；内部 {stageId:string, rune:string[]} | result, battleId, sign, signStr | V1 wire 未确认 |
| 3 | crisis/battleFinish | routes.ts:151 | 无 CS 类；内部 z.object({}) | result, score, updateInfo.point{before,after} | 不读 body |
| 4 | crisis/getGoodList | routes.ts:174 | CrisisCommonGetShopDataRequest（空） | goodList, shop | 响应与 CS CrisisCommonGetShopDataResponse 不合约（R14） |
| 5 | crisis/buyGoods | routes.ts:196 | CrisisBuyShopRequest{goodId,count,perm} | items（恒空） | 参考实现只读 goodId/count |
| 6 | crisis/challengeRewardTask | routes.ts:214 | 内部 {seasonId,taskId} | items（恒空） | 无 CS 类可对照 |
| 7 | crisis/challengeRewardPoint | routes.ts:232 | 内部 {seasonId,pointId} | items（恒空） | ServiceCode 常量名 CHALLENGE_REWARD_LEVEL |
| 8 | crisis/challengeRewardAll | routes.ts:249 | 内部 {seasonId} | items（恒空） | |
| 9 | crisis/getAllItems | routes.ts:265 | 内部 z.object({}) | shop, box | |
| 10 | crisis/unlockMapRank | routes.ts:285 | 内部 {mapId} | 无（纯 delta） | |
| 11 | crisis/unlockRune | routes.ts:300 | 内部 {seasonId,runeId} | 无（纯 delta） | |
| 12 | crisisV2/getInfo | routes.ts:315（/crisis/v2/getInfo） | CrisisV2GetInfoRequest（空） | ts, info | info=CrisisV2CacheServerData |
| 13 | crisisV2/battleStart | routes.ts:329 | CrisisV2BattleStartRequest{mapId, runeSlots[], squad?, assistFriend?} | result, battleId | 参考只读 mapId/runeSlots，assistFriend 仅取非空 |
| 14 | crisisV2/battleFinish | routes.ts:348 | CrisisV2BattleFinishRequest : CommonFinishBattleRequest{data,battleData{isCheat,completeTime,stats}} + battleLog | result,mapId,runeSlots,runeIds,isNewRecord,scoreRecord,scoreCurrent,runeCount,commentNew,commentOld,ts | 参考只声明 battleLog 且不消费 |
| 15 | crisisV2/getSnapshot | routes.ts:374 | CrisisV2GetSnapshotRequest（空） | detail, simple | 恒空对象 |
| 16 | crisisV2/getGoodList | routes.ts:392 | 内部 z.object({}) | goodList, shop | CS 有 CrisisV2SeasonShopInfo/ProgressGoodItem，但参考不用 |
| 17 | crisisV2/confirmMissions | routes.ts:412 | CrisisV2GetMissionRewardsRequest{mapId, missions[{id,type}]} | rewards（ItemBundle[]） | 唯一真实发奖端点 |
| 18 | crisisV2/buyGood | routes.ts:429 | 内部 {goodId,count} | items（恒空） | 只记录 |

客户端 ServiceCode 常量（reference/client-src/.../Torappu.Network/ServiceCode.cs，全部无前导斜杠）：V1 :572-602（CRISIS_BATTLE_START :572、BATTLE_FINISH :575、GET_INFO :578、GET_SHOP_INFO :581、BUY_GOODS :584、CHALLENGE_REWARD_TSK :587、CHALLENGE_REWARD_LEVEL :590、CHALLENGE_REWARD_ALL :593、UNLOCK_MAP_REWARD_ALL :596、UNLOCK_RUNE :599、GET_ALL_ITEMS :602）；V2 :605-623（GET_INFO :605、GET_SNAPSHOT :608、GET_SHOP_INFO :611、GET_MISSION_REWARDS :614、BATTLE_START :617、BATTLE_FINISH :620、BUY_GOODS :623）。【读码】

## 2. 通用契约层事实

- 挂载与重写：app/game/routes.ts:124 挂 /crisis；:178 挂 /crisisV2 并用 crisisV2Rewrite 把前缀去掉后前补 /v2；:180 挂 /recalRune。因此客户端 /crisisV2/getInfo 在参考实现里等价 /crisis/v2/getInfo。【读码】
- 校验：全部 validateBody(schema)，默认 422。缺参/类型错 → HTTP 422 {result:-1,message:'<issue> field "<path>"'}；成功则 zod strip 未知字段；无 handler 内 missingRequiredFields 分支（与 shop 不同）。【读码】
- 成功体：delta 由 ...player.delta 展开（{playerDataDelta:{modified,deleted}}），V1 的 getInfo/getGoodList/getAllItems 与 V2 getInfo/getGoodList/getSnapshot 手工填空 delta。【读码】
- 业务失败通道：battleStart/battleFinish 的状态错误用 BadRequestError（HTTP 400 {status:1,msg,code:"BAD_REQUEST"}）；其余端点没有 ShopError 类业务失败，未找到的数据一律静默成功/空。【读码】
- 固定战斗 ID：BATTLE_ID = "abcdefgh-1234-5678-a1b2c3d4e5f6"（routes.ts:97），V1/V2 battleStart 共用；V1 另返回 sign:"abcde"、signStr:"abcdefg"（假签名，routes.ts:134-143）。【读码】
- V2 mission type 线上形态：CS 枚举 CrisisV2MissionType{RUNEPACK,CHALLENGE,TREASURE}；参考 schema 接受 0|1|2 或枚举名（crisis.schema.ts:129-141），normalizeV2MissionType 两种都归一（crisis-v2-missions.ts:43-48）。【读码】
- 空 body 端点的请求模式：z.object({}) 接受 {}、忽略未知字段；DN 契约应使用 optional-object 且 fields:[]。【推断】

## 3. V1 逐端点语义

V1 静态数据：loadCrisisV1Season() 从 data/crisis/<season>.json 读整份 {ts,data,playerDataDelta}，按 config.activities.crisisV1 选赛季，缺省 cc1（crisis-data-source.ts:12-52、:103-113）。data 含 seasonInfo、trainingInfo、runeInfoList、stageRune；playerDataDelta.modified.crisis 含 current/lst/nst/map/shop/season/training/box 的种子值。【读码】

### 3.1 getInfo / getCrisisInfo（crisis-v1.ts:98-144）

请求：任意（schema 空）。语义：
- now = 当前秒；nextDay = now + 86400。
- 读静态文件对象 rune；直接改 rune.ts = now；rune.playerDataDelta.modified.crisis.lst = now、.nst = nextDay、.training.nst = nextDay。
- 对 modified.crisis.season 的每个赛季，把 temporary 覆盖为 buildSeasonTemporary(nextDay)：{schedule:"rg1", nst:nextDay, point:-1, challenge:{taskList:{dailyTask_1:{fts:-1,rts:-1}}, topPoint:-1, pointList:{"0".."8":-1}}}（:34-55）。
- player.update 只写 draft.crisis.lst = now、nst = nextDay、training.nst = nextDay。
- 返回整个静态对象 {ts,data,playerDataDelta}。
- 加载失败时返回最小体 {ts:now, data:{}, playerDataDelta:{modified:{crisis:{lst,nst,training:{nst},season:{}}},deleted:{}}}，不 500。
- 缺陷：就地修改模块级缓存对象，多玩家/多次请求共享同一份数据；后续请求会看到上一次的 mutation。Rust 必须每次 clone/构造新响应。

### 3.2 battleStart（crisis-v1.ts:153-186）

请求：{stageId:string, rune:string[]}（crisis.schema.ts:41-44；assistFriend 未被 schema 声明，运行时被 strip，代码仍用 as 断言读取——实际永远 undefined）。语义：
- 读静态 data.stageRune[stageId]；对 rune 列表逐个取 stageRune[runeId].points（number 才计），totalRisks = 求和；未知 stageId/runeId 静默贡献 0，不报错。
- crisisBattleStore.setV1(uid,{chosenCrisis:selectedCrisisV1(), stageId, chosenRisks:runeList||[], totalRisks, usedAssist:body.assistFriend!=null})。
- 不写玩家存档，不校验 stageId 是否属于当前赛季/是否已解锁。
- 响应：{battleId:BATTLE_ID, playerDataDelta:{modified:{},deleted:{}}, result:0, sign:"abcde", signStr:"abcdefg"}。
- 缺陷：Map 在进程内（crisis-session.ts:1-10、:57-121），重启丢失；stage/rune 无归属与解锁校验。

### 3.3 battleFinish（crisis-v1.ts:214-279）

请求：空（crisis.schema.ts V1 battleFinish = z.object({})）。语义：
- ctx = crisisBattleStore.getV1(uid)；totalRisks = ctx?.totalRisks ?? 0。
- 从静态 seasonInfo[0].seasonId 取赛季 id。
- 若 seasonId 存在且 totalRisks > 0：update 内 ensureCrisisV1Season；pointBefore = perm.point ?? -1；若 totalRisks > pointBefore 则 perm.point = totalRisks，且若 > challenge.topPoint 则 topPoint = totalRisks；pointAfter = perm.point。
- 若上下文缺失且 seasonId 存在：pointAfter = 存档既有 permanent.point（不写档）。
- 否则 pointAfter = totalRisks（不写档）。
- 响应：{result:0, score:totalRisks, updateInfo:{point:{before,after}}, ...delta}。
- 事件：emit CrisisStageScoreSome [{seasonId,stageId,score}]、CrisisStageScoreBeforeTime（载荷同形加目标/截止位）、CrisisUseAssist [{seasonId,used}]（crisis-v1.ts:260-279）。【读码】
- 缺陷：只看 totalRisks>0 就写最高分，与是否胜利无关；无 completeState、无战斗数据、battleStart 后可直接 finish；上下文丢失即静默不落分。

### 3.4 getGoodList（routes.ts:174-187）

请求：空。响应：{goodList: player._playerdata.crisis.shop.info, shop: player._playerdata.crisis.shop, playerDataDelta:{modified:{},deleted:{}}}。goodList 是数组、shop 含 coin/info/progressInfo。CS CrisisCommonGetShopDataResponse 期望 permanent/season/progressGoodList，二者不合约（R17）。【读码】

### 3.5 buyGoods（routes.ts:196-205 + crisis-shop.ts:17-26）

请求：{goodId:匹配 /^(rs_[0-9]+_shop_[0-9]+|cs_[0-9]+_shop_[0-9]+|good_(rs|cs)_[A-Za-z0-9_]+)$/, count:正整数}（schema:23-24、:53-57）。语义：recordPurchase(draft.crisis.shop.info, goodId, count)（购买记录累加），不扣任何货币、不发货、不校验库存/商品存在。响应 {items:[],...delta}。缺陷：免费购买（R7）。

### 3.6 challengeRewardTask（crisis-v1-claims.ts:21-56）

请求 {seasonId,taskId}。语义：取 season.permanent.challenge.taskList[taskId]；仅当 fts>=0 且 rts===-1 时 rts=now()（幂等）；claimed 后 emit CrisisTaskSome [{seasonId,taskId,count:1}]；若该赛季 taskList 非空且所有 rts>=0，再 emit CrisisTempClearSome [{seasonId,count:1}]。不检查任务是否存在（不存在 no-op），不发物品。响应 {items:[],...delta}。

### 3.7 challengeRewardPoint（crisis-v1-claims.ts:67-82）

请求 {seasonId,pointId}。语义：pointList[String(pointId)] 若 ===-1 置 now()；无奖励、无事件。响应 {items:[],...delta}。

### 3.8 challengeRewardAll（crisis-v1-claims.ts:89-105）

请求 {seasonId}。语义：遍历 pointList 所有 -1 值置 now()；不逐条筛选"可领取"，也不发奖。响应 {items:[],...delta}。

### 3.9 getAllItems（routes.ts:265-277）

请求空。响应 {shop: crisis.shop, box: crisis.box, playerDataDelta:{modified:{},deleted:{}}}。

### 3.10 unlockMapRank（crisis-v1-claims.ts:112-125）

请求 {mapId 匹配 /^rune_[0-9]{2}-[0-9]{2}$/}。语义：若 draft.crisis.map[mapId] 不存在则建 {rank:0,confirmed:0}；然后 confirmed=1。rank 永远不写。缺陷：直接下标 draft.crisis.map，若该分区/字段缺失会异常（500）；不校验地图是否属于赛季。

### 3.11 unlockRune（crisis-v1-claims.ts:136-160）

请求 {seasonId,runeId}。语义：ensure 赛季；若 perm.rune[runeId] !== 3 记 firstUnlock 并置 3；首次 emit CrisisUnlockPermRuneSome [{seasonId,runeId,count:1}]。不校验符文存在/解锁条件/赛季。响应纯 delta。

## 4. V2 逐端点语义

V2 静态数据：loadCrisisV2Season() 从 data/crisisV2/<season>.json 读 {info,ts,playerDataDelta}，info 含 seasonId、mapStageDataMap、mapDetailDataMap、seasonConst、achievementDataMap；缺省 cc1（crisis-data-source.ts:12-52、:110-113）。【读码】

### 4.1 getInfo（crisis-v2.ts:72-88）

请求空。语义：直接返回整份静态对象（ts/info/playerDataDelta，delta 来自文件，通常空）；不写玩家存档、不更新 lst/nst。失败回 {info:{},ts:now()-10,playerDataDelta:{modified:{},deleted:{}}}。信息量极大：cc1 的 info 含 5 张地图与 mapDetailDataMap 全量节点/符文/挑战/奖励。

### 4.2 battleStart（crisis-v2.ts:97-118）

请求 {mapId, runeSlots:string[], assistFriend?:json}（crisis.schema.ts:100-104；squad 被 strip）。语义：
- 读静态 V2；seasonId = info.seasonId。
- 若无 seasonId 或 !crisisV2MapType(info,mapId)（只认 PERMANENT/TEMPORARY）→ BadRequestError("危机合约V2地图不属于当前赛季") = HTTP 400。
- setV2(uid,{mapId,seasonId,runeSlots:runeSlots||[],usedAssist:assistFriend!=null})；不写玩家存档、不校验 runeSlots 是否属于该图、不校验地图是否重复开战。
- 响应 {result:0,battleId:BATTLE_ID,playerDataDelta:{modified:{},deleted:{}}}。

### 4.3 battleFinish（crisis-v2.ts:145-287）

请求：CS 是 CommonFinishBattleRequest + battleLog；参考 schema 只收 {battleLog?:string}（crisis.schema.ts:107-109），handler 不读 body。语义：
- ctx = getV2(uid)；读静态 V2；seasonId；mapId = ctx?.mapId ?? ""；stageType = crisisV2MapType(info,mapId)。
- 若 !ctx || !seasonId || ctx.seasonId!==seasonId || !stageType → BadRequestError("危机合约V2战斗上下文与当前赛季不匹配") = 400。不校验客户端战斗数据/胜负。
- {scoreCurrent, runeIds, satisfiedPacks} = computeV2BattleScore(info, mapId, ctx.runeSlots)（见 4.3.1）。
- nodeKeys = evaluateV2NodeCompletion(mapDetail, scoreCurrent, ctx.runeSlots)（见 4.3.2）。
- update 内：ensureCrisisV2Season；PERMANENT → perm.state=1，逐维 cur>single[i] 则 single[i]=cur 且 isNewRecord=true，scoreRecord=[...single]；TEMPORARY → temporary[mapId] 缺失则建 {state:0,scoreTotal:[0×6],rune:{},challenge:{}}，state=1，同样更新 map.scoreTotal 与 isNewRecord，scoreRecord=[...map.scoreTotal]。
- 写 rec.challenge[key] = READY(1) for nodeKeys；PERMANENT 另写 perm.runePack[pack]=READY(1) for satisfiedPacks；PERMANENT 再遍历 mapDetail.rewardNodeDataMap：needIds=requestBagIdList、need=requestBagCnt（缺省 len），命中的 satisfiedPacks 数 carried>=need 且当前 state<1 时写 perm.reward[rid]={state:1,progress:carried}。
- isNewRecord 时 draft.crisisV2.newRecordTs = now()。
- update 之后 emit（try/catch，失败只 log）：CrisisV2DimScoreSome [{seasonId,mapId,score:max(dimMax,recordMax)}]、CrisisV2DimScoreTotal [{seasonId,mapId,score:dimSum}]、ctx.usedAssist 时 CrisisV2UseAssist [{seasonId,used:1}]、CrisisV2NodeSome [{seasonId,nodeIds:collectCompletedV2NodeIds(...)}]（crisis-v2.ts:253-284）。
- 响应：{result:0,mapId,runeSlots,runeIds,isNewRecord,scoreRecord,scoreCurrent,runeCount:[0,0],commentNew:[],commentOld:[],ts:now(),...delta}（routes.ts:353-366）。

#### 4.3.1 计分 computeV2BattleScore（crisis-v2-score.ts:19-118）

伪代码：
- scoreCurrent=[0×6]，runeIds=[]，satisfiedPacks=[]；mapDetail = info.mapDetailDataMap[mapId]，缺失直接返回全 0。
- 遍历 mapDetail.nodeDataMap 中键以 "node_" 开头的节点：slotPackId 为空跳过；mutualExclusionGroup 缺省用 slot 名；score = runeDataMap[runeId].score（runeId 为 falsy 则 0）；nodes[slotPackId][group][slot]=score。
- slotsSet = set(runeSlots)。对每个 slotPackId：对每个互斥组取该组最高分 scoreMax；若 runeSlots 含任一 scoreMax 的 slot 则组满足；所有组满足 → scoreCurrent[bagDataMap[slotPackId].dimension] += bagDataMap[slotPackId].rewardScore，satisfiedPacks.push(slotPackId)。
- 遍历 runeSlots：nodeDataMap[slot] 存在且 runeId !== undefined → runeIds.push(runeId)（null 也会 push，已知缺陷），scoreCurrent[runeDataMap[runeId].dimension] += runeDataMap[runeId].score。
- 返回三元组。
数据侧维度：dimension 0..5 共 6 维；bagDataMap 的 slotPackType 实测只有 HIGHEST_TOTAL_SCORE（cc1 样例），rewardScore 10-150 量级。

#### 4.3.2 挑战节点求值 evaluateV2NodeCompletion（crisis-v2-score.ts:138-164）

- 遍历 mapDetail.challengeNodeDataMap：missionParamList[0] 按 ";" 拆清单，params[1] parseInt 得 need；need 非有限数跳过。
- missionType==="PassWithDimScore"：清单任一行 dimension 的 scoreCurrent >= need → done。
- missionType==="PassWithRunes"：runeSlots 中命中清单节点数 >= need → done。
- 其他 missionType 忽略（全量统计还有 PassWithScoreMore 2、PassWithSpecSlot 1、PassWithSpecSlotAndScoreMore 1，共 4 个节点永远无法完成，R10）。

### 4.4 getSnapshot（routes.ts:374-385）

请求空。响应 {detail:{}, simple:{}, playerDataDelta:{modified:{},deleted:{}}}。无数据来源；CS 的 SimpleSnapshot/DetailSnapshot 结构（scoreCurrent/comment/rune/squad/assistSkinId/leftHp 等）需要服务端记录，参考实现没做。M2 可原样 stub（R13）。

### 4.5 getGoodList（routes.ts:392-405）

请求空。响应 {goodList: crisisV2.shop.info, shop: crisisV2.shop, playerDataDelta:{modified:{},deleted:{}}}。与 CS CrisisV2SeasonShopInfo 的服务端下发结构不同；商品定义缺失（R7）。

### 4.6 confirmMissions（crisis-v2-missions.ts:82-144）

请求 {mapId?, missions?:[{id?, type?:0|1|2|"RUNEPACK"|"CHALLENGE"|"TREASURE"}]}（全 optional；mapId/missions 缺失或空数组直接返回 [] 且不 update）。
语义（update 内，fail-closed）：
- 读静态 V2；seasonId=info.seasonId；isPermanentMap = mapId===resolveV2PermanentMapId(info)；mapDetail=info.mapDetailDataMap[mapId]；seasonId 或 mapDetail 缺失直接返回 []。
- basicRec = isPermanent ? season.permanent : season.temporary[mapId]；轮换图无记录则 return（不新建）。
- 逐 mission：id 空跳过；type 归一失败跳过；CHALLENGE → basicRec.challenge[id] 必须 === READY(1)，置 CLAIMED(2)，把 mapDetail.challengeNodeDataMap[id].rewardList[*].reward（ItemBundle）收集；RUNEPACK 且 isPermanentMap → perm.runePack[id] 必须 ===1，置 2，收集 mapDetail.bagDataMap[id].slotPackRewards；TREASURE 且 isPermanentMap → perm.reward[id].state 必须 ===1，置 2，收集 mapDetail.rewardNodeDataMap[id].reward；其余/未达成/已领取/未知 id 均静默跳过不改状态。
- update 之后对 rewards 逐条 player.gainItem.add(...) + handle() 入账；返回 rewards。
- 响应 {rewards:ItemBundle[],...delta}。幂等：重复请求返回空 rewards。
- 奖励值：ItemBundle {id,count,type}；奖励 itemType 实测 CHAR_SKIN 19、FURN 18、ITEM_PACK 19、CHAR 1；指标集奖励全为 CRISIS_SHOP_COIN_V2（31 条）。【统计】

### 4.7 buyGood（routes.ts:429-436 + crisis-shop.ts:34-43）

请求 {goodId 匹配同一正则, count 正整数}。语义：recordPurchase(draft.crisisV2.shop.info, goodId, count)；不扣货币、不发货。响应 {items:[],...delta}。与 V1 同缺陷。

## 5. 内容包数据表

### 5.1 crisis_table（FBS：reference/OpenArknightsFBS-main/FBS/crisis_table.fbs，3168B）

- 根类 clz_Torappu_CrisisClientData；字段：SeasonInfo（容器）、Meta（string）、UnlockCoinLv3、HardPointPerm、HardPointTemp、VoiceGrade（int/int16）、CrisisRuneCoinUnlockItemTitle、CrisisRuneCoinUnlockItemDesc（string）。
- 容器 SeasonInfo[]：CrisisClientData_SeasonInfo{seasonId:string, startTs:long, endTs:long, name:string, crisisRuneCoinUnlockItem:ItemBundle, permBgm:string, medalGroupId:string, bgmHardPoint:int, permBgmHard:int}。
- ItemBundle{id,count,type:ItemType}；ItemType 中相关枚举：CRS_SHOP_COIN=31、CRS_RUNE_COIN=32、CRS_SHOP_COIN_V2=76（枚举共 95 项）。
- DN 当前包：crisis_table 13 条 SeasonInfo，index 只有 SeasonInfo（count=13）；读取方式 Package::record("crisis_table","SeasonInfo",seasonId)，遍历用 Package::keys + record；根标量用 Package::root_record("crisis_table","clz_Torappu_CrisisClientData")。【统计+读码】

### 5.2 crisis_v2_table（FBS 7884B）

- 根类 clz_Torappu_CrisisV2SharedData；字段：SeasonInfoDataMap（dict string->CrisisV2SeasonInfo）、ScoreLevelToAppraiseDataMap（dict int->CrisisV2AppraiseWrap）、ConstData:CrisisV2ConstData、BattleCommentRuneData（dict string->[RuneData]）、RecalRuneData:RecalRuneSharedData。
- CrisisV2SeasonInfo{seasonId,name,startTs,endTs,medalGroupId,medalId,themeColor1-3,seasonBgm,seasonBgmChallenge,crisisV2SeasonCode}；CrisisV2AppraiseWrap{appraiseType}，AppraiseType RANK_D=0..SSS=6；ConstData{sysStartTime,blackScoreThreshold,redScoreThreshold,detailBkgRedThreshold,voiceGrade,seasonButtonUnlockInfo,shopCoinId,hardBgmSwitchScore,stageId,hideTodoWhenStageFinish}。
- RecalRuneData：RecalRuneSeasonData{seasonId,sortId,startTs,seasonCode,juniorReward,seniorReward,seniorRewardHint,mainMedalId,picId,stages[]}；RecalRuneStageData{stageId,levelId,juniorMedalId,seniorMedalId,juniorMedalScore,seniorMedalScore,runes,sourceName,sourceType,useName,levelName,levelCode,levelDesc,fixedRuneSeriesName,logoId,mainPicId,loadingPicId}；RecalRuneRuneData{runeId,score,sortId,essential,exclusiveGroupId,runeIcon,packedRune}。
- DN 当前包：crisis_v2_table 103800B；index 3 个：SeasonInfoDataMap count=5、ScoreLevelToAppraiseDataMap count=6、BattleCommentRuneData count=5。ConstData 在根上（可 root_record + Record::table("ConstData") 读，schema 有 CrisisV2ConstData 类）；RecalRuneData 的类不在 DN pkg schema（仅 8 个 crisis 类）且无 index，M2 读不到（R11 数据风险）。【统计+读码】

### 5.3 地图/关卡/奖励/商店数据不在 FBO

参考仓库 data/crisis/（14 个 JSON：cc0..cc12 + ccbeta）与 data/crisisV2/（19 个 JSON：cc1..cc4 + legacy-act38d1/cc0..cc12/ccbeta）是地图细节与奖励的**唯一来源**；官方 excel 只有赛季元数据。全量统计【统计】：
- V2 地图：PERMANENT 19 张、TEMPORARY 76 张；mapDetail 容器的键与总量：commentDataMap 396、challengeNodeDataMap 277、groupDescDataMap 835、roadRelationDataMap 2848、bagRoadDataMap 8、nodeViewData 552、bagViewData 95、bagDataMap 306、exclusionDataMap 381、dimensionItemList 552、rewardNodeDataMap 57、dailyRuneUnlcokDataMap 112、nodeDataMap 3205、runeDataMap 2619。
- missionType 分布：PassWithDimScore 127、PassWithRunes 146、PassWithScoreMore 2、PassWithSpecSlot 1、PassWithSpecSlotAndScoreMore 1。
- 奖励 itemType：CHAR_SKIN 19、FURN 18、ITEM_PACK 19、CHAR 1；指标集奖励类型全为 CRS_SHOP_COIN_V2。
- cc1 样例：seasonId=crisis_v2_season_1_1；5 张地图（crisis_v2_01-01 为 PERMANENT，其余 TEMPORARY）；node_2={runeId:"enemy_atk_1",slotPackId:"pack_1",nodeType:"NORMAL"}；runeDataMap.enemy_atk_1={score:20,dimension:0}；bagDataMap.pack_1={slotPackType:"HIGHEST_TOTAL_SCORE",dimension:0,rewardScore:10,slotPackRewards:[{id:"CRISIS_SHOP_COIN_V2",count:150,type:"CRS_SHOP_COIN_V2"}]}；challengeNodeDataMap.keypoint_1={missionType:"PassWithDimScore",missionParamList:["0;1;2;3;4;5","300"],rewardList:[...]}。
- V1 每季只有 1 关（stageRune 键如 level_rune_03-01，25-46 个 rune），seasonInfo 1 条；cc1 的 permanent 模板已含 28 个 rune=3、point 9999（官方样本，不是默认值）。
- 派发用的官方静态 delta 种子：V1 playerDataDelta.modified.crisis 含 current/lst/nst/map/shop/season/training/box；V2 文件 playerDataDelta.modified 为空（参考实现也没做 V2 delta 初始化）。

### 5.4 枚举与常量

- 节点/背包状态：CS PlayerCrisisV2Season_NodeState = INACTIVE|ACTIVED|CLAIMED（types-playerdata.ts:82-86）；服务端代码用整数常量 INACTIVE=0、READY=1、CLAIMED=2（crisis-data.ts:161-165）。写档与线上实际用整数（参考实现如此，客户端类型是字符串枚举——线上序列化形态【未确认】）。
- 6 维得分数组固定长度 6；battleFinish 响应 runeCount 恒 [0,0]、commentNew/Old 恒 []。
- 商店币种：CRS_SHOP_COIN=31 / CRS_RUNE_COIN=32 / CRS_SHOP_COIN_V2=76（crisis_table.fbs ItemType）。
- 商品 goodId 形态：rs_<n>_shop_<n>、cs_<n>_shop_<n>、good_(rs|cs)_<...>（crisis.schema.ts:23-24）。

### 5.5 数据落地建议（M2 二选一，推荐 A）

- A（改动最小，先例现成）：新增外置目录 data/crisis/ 与 data/crisisV2/，把参考仓库 14+19 个 JSON 中当前客户端版本需要的赛季（cc1..cc4）复制进 DN；启动期一次性加载为只读表，按 seasonId 选择（config.activities.crisisV1/crisisV2，缺省 cc1）。先例：data/shop 的 CSV/JSON 外置加载（rules/shop.rs:22、:99；shard lib.rs:133-135；config.rs:50-52 的 shop_path）。需要在内容清单/日志中记录文件 blake3 与赛季选择，避免静默换内容。
- B（更"内容包"）：扩展 dtnext-data 支持 JSON 表（当前 Table.decode 只认 fbo|aes-json，lib.rs:38），把 crisis 地图 JSON 打成 pkg 内表并建 index；改动 tools/data-package 与契约数据，成本高于 A，M2 不建议。
- 无论 A/B，都必须标注"这些 JSON 是社区从官服客户端/服务端观测复原的静态数据，随 resVersion 变化"，并与 pkg content_hash 一起做版本日志。

## 6. 玩家存档 crisis / crisisV2 分区形状

来源：reference/app/game/excel/types-playerdata.ts（生成自 CS）与静态样本/参考实现 ensure 函数。

### 6.1 crisis（PlayerCrisis，types-playerdata.ts:2977-2986）

- current、lst、nst、training{nst,currentStage[],stage{...}}、map{[mapId]:{rank:int,confirmed:int}}、box:ServerPayload[]。
- season{[seasonId]:PlayerCrisisSeason{coin:int,tCoin:int,permanent:ServerPayload,temporary:ServerPayload,sInfo:ServerPayload}}。
- permanent（参考实现 asCrisisV1Permanent 形状）：{rune{[runeId]:int(3=解锁)}, point:int(-1 未打), challenge{taskList{[taskId]:{fts:int,rts:int}}, topPoint:int, pointList{[pointId]:int(时间戳/-1)}}}。
- temporary：参考实现每赛季覆盖为 {schedule:"rg1",nst,point:-1,challenge:{taskList:{dailyTask_1:{fts:-1,rts:-1}},topPoint:-1,pointList:{"0".."8":-1}}}，不持久化为其它值。
- sInfo{assistCnt:int,maxPnt:int}；shop{coin:int,info:[{id,count}],progressInfo{...}}（PlayerCrisisShop :2952）。
- 初始化建议：ensureCrisisV1 按 types + 参考 ensure（crisis-v1.ts:67-88）补齐 coin=0、tCoin=0、permanent{rune:{},point:-1,challenge{taskList:{},topPoint:-1,pointList:{}}}、temporary{}、sInfo{assistCnt:0,maxPnt:0}；顶层补 lst/nst/training/map/shop/box/current。缺字段按 0/{} 兜底。

### 6.2 crisisV2（PlayerCrisisV2，types-playerdata.ts:2988-3019）

- 顶层：currentSeason、seasons{[seasonId]:PlayerCrisisV2Season}、shop:PlayerCrisisShop、newRecordTs:int、nextRefreshTs:int、current、nst。
- PlayerCrisisV2Season{coin,tCoin,permanent:PermanentMapInfo,temporary{[mapId]:BasicMapInfo},social}。
- PermanentMapInfo{state:int, scoreTotal:int[6], rune{[k]:int}, challenge{[k]:int}, scoreSingle:int[6], comment:string[], exRunes{[k]:int}, runePack{[k]:int}, reward{[k]:{state:int,progress:int}}}（:2993）。
- BasicMapInfo{state:int, scoreTotal:int[6], rune{[k]:int}, challenge{[k]:int}}（:3005）——轮换图没有 runePack/reward/scoreSingle。
- 参考实现 ensureCrisisV2Season（crisis-data.ts:390-413）：permanent 补 state:0、scoreTotal[6]、scoreSingle[6]、rune、exRunes、runePack、challenge、comment、reward；temporary{}。
- 状态机：0/1/2 如上；battleFinish 只写 1（READY），confirmMissions 1→2；不可从 2 回退。

### 6.3 与参考实现的差异要点

- 参考实现 V1 的 temporary 不落档（getInfo 只改响应）；Rust 若把 temporary 落档会造成与后续 getInfo 覆盖冲突，建议只投影不持久化，或持久化后每次 getInfo 重算。
- 参考实现 battleStart 上下文存进程内 Map；DN 是 share-nothing 分片 + WAL，建议在玩家分区加 pendingBattle 类似字段（先例：tower 的 PENDING_BATTLE，tower.rs:52、:769、:834-842，客户端忽略未知键），并 WAL 记录开始；finish 校验并清除；重启后 pending 仍在（fail-closed 或允许结算）。
- 参考实现 V1 getInfo 就地改缓存对象；Rust 每次从只读表构造响应，绝不改共享数据。

## 7. battleStart / battleFinish 数据格式与 AES 结论

### 7.1 事实

- 客户端战斗数据通用加密：AES-128-CBC + PKCS7，hex(data) 末 16 字节为 IV，key = md5("pM6Umv*^hVQuB6t&" + loginTime)（reference/app/core/utils/crypt.ts:12、:27；loginTime 取存档 pushFlags.status）。
- tower 消费该数据：rules/tower.rs:48-49 固定前缀、:905-907 login_time_of、:910-925 hex→AES 解密→JSON；battleFinish 对坏载荷按失败投影（tower.rs:782-795）。
- crisis V1：battleFinish schema 为空对象（crisis.schema.ts:41-44 只有 battleStart 的 stageId/rune）；handler 忽略 body；不调用 decryptBattleData；V1 也没有 completeState/胜负字段。
- crisis V2：CS 类 CrisisV2BattleFinishRequest 继承 CommonFinishBattleRequest{data:string, battleData{isCheat:string, completeTime:long, stats:dict}} 并加 battleLog:string；参考 schema 只声明 battleLog?:string（zod 会 strip data/battleData），handler 完全不读 body，不调用 decryptBattleData。
- 只有重构符文 recal-rune 模块调用 decryptBattleData（reference/app/game/modules/crisis-recalrune.ts 中 :145 附近，未在本次 18 端点内）。

### 7.2 结论

- crisis V1/V2 与 tower **不同构**：参考实现不解密、不校验、不消费战斗数据。M2 对齐参考实现不需要 AES 解密；Rust 不应为了"看起来安全"去解析一个参考实现都不解析的字段（会引入新的失败面）。
- 若未来要加战斗合法性校验，需自行定义契约：至少校验 battleStart 之后才可 finish（pending 存在/匹配）、runeSlots 属于该地图、可选 completeState 门控；这些都没有官方/参考证据，属于产品决策【未确认】。

## 8. 无战斗内核时的实现分层与验收探针

前提：参考实现本身无战斗内核；因此"无战斗内核"不是阻塞项，阻塞项是**地图/奖励数据**（见 5.3/5.5）。分三档：

- A 档（只依赖存档+静态表，可先落地）：getInfo（V1/V2，需 JSON）、getGoodList、getAllItems、getSnapshot（空对象）、unlockMapRank、unlockRune、challengeRewardTask/Point/All、buyGoods、buyGood。
- B 档（依赖 battleStart 上下文 + rune 列表）：V1 battleStart/battleFinish、V2 battleStart/battleFinish（计分/状态迁移/节点 READY）、confirmMissions（依赖 B 已写 READY）。
- C 档（参考实现也没有，M2 不做）：评分/段位校验、快照真实数据、商店真实扣费与库存、勋章完整语义、客户端战斗数据校验。

最小运行时可验证点（真实 HTTP 探针，禁止自动化测试）：
1. POST /crisis/getInfo → 200；ts>0；data.seasonInfo[0].seasonId 非空；playerDataDelta.modified.crisis.lst/nst 存在；连续两次请求 ts 单调且不污染 season permanent。
2. POST /crisis/battleStart {stageId,rune:[...]} → 200；result=0；battleId=固定值；sign/signStr 存在。
3. POST /crisis/battleFinish（空 body）→ 200；score 等于所选 rune points 之和；updateInfo.point.before/after 正确；存档 crisis.season[seasonId].permanent.point 仅在更高时更新。
4. POST /crisis/unlockRune {seasonId,runeId} → 200；随后 getInfo/存档 permanent.rune[runeId]=3；重复请求幂等且不重复发勋章（事件层可不断言）。
5. POST /crisis/unlockMapRank {mapId} → 200；存档 crisis.map[mapId].confirmed=1、rank 不变；重复幂等。
6. challengeRewardTask/Point/All → 200；items=[]；对应 rts/pointList 从 -1 变为时间戳；重复请求不再改动。
7. POST /crisisV2/getInfo → 200；info.seasonId 非空；info.mapDetailDataMap 含至少 1 张地图；ts 与实现一致。
8. POST /crisisV2/battleStart {mapId,runeSlots:[...]} → 200；非法 mapId → 400（BAD_REQUEST）；随后 battleFinish。
9. POST /crisisV2/battleFinish → 200；12 个字段齐全（runeCount=[0,0]、commentNew/Old=[]）；scoreCurrent 与手算一致；同 runeSlots 二次提交 isNewRecord=false。
10. POST /crisisV2/confirmMissions：先 finish 使某 challenge=1，再 confirm → 200 rewards 非空且存档 challenge=2；再次 confirm → rewards=[]；未达成 id → rewards=[] 且状态不变。
11. POST /crisis/getGoodList、/crisisV2/getGoodList、/crisis/getAllItems → 200；goodList/shop/box 类型正确；无存档时返回空数组/对象而不是 500。
12. POST /crisisV2/getSnapshot → 200；detail/simple 均为 {}。
13. POST /crisis/buyGoods、/crisisV2/buyGood → 200；items=[]；shop.info 中 goodId 的 count 累加。

## 9. 参考实现缺陷与不可照抄项

| # | 缺陷 | 证据 | 影响 |
|---|---|---|---|
| R1 | V1 battleFinish 不校验战斗结果/凭证，battleStart 后可直接 finish；分数只由开始时所选 rune 决定 | crisis-v1.ts:214-247 | 刷 point/topPoint/勋章 |
| R2 | V1 battleStart 不校验 stage 归属/赛季/unlock；未知 stage/rune 静默算 0 | crisis-v1.ts:159-175 | 任意组合可开局 |
| R3 | V1 三个领奖端点只写时间戳，items 恒 []，不发任何奖励 | crisis-v1-claims.ts:21-105 | 若客户端依赖 items 会显示异常 |
| R4 | task 领取只校验 fts>=0；未校验任务是否属于该赛季/任务表 | crisis-v1-claims.ts:27-35 | 可领任意已置 fts 的键 |
| R5 | unlockMapRank 直接下标 draft.crisis.map，分区/键缺失会抛异常 | crisis-v1-claims.ts:116-123 | 新档可能 500 |
| R6 | unlockRune 无条件置 3，不校验符文存在/解锁条件 | crisis-v1-claims.ts:142-149 | 可解锁任意符文 |
| R7 | 商店两端点只记录购买，不扣币、不校验库存/商品；items 恒 [] | crisis-shop.ts:1-43 | 语义空洞，不可当购买 |
| R8 | V2 battleFinish 不校验战斗数据/胜负，runeSlots 自选即可刷分 | crisis-v2.ts:145-161 | scoreRecord/newRecordTs/节点 READY 可刷 |
| R9 | runeIds 把 runeId=null 的 START/END 节点也 push（只判 undefined） | crisis-v2-score.ts:101-114 | 响应含 null id |
| R10 | 只识别 PassWithDimScore/PassWithRunes，其余 4 个节点永不可完成 | crisis-v2-score.ts:155-162 + 统计 | 相关奖励不可得 |
| R11 | V1 getInfo 就地修改模块级缓存对象 | crisis-v1.ts:98-122 | 跨玩家/跨请求数据污染 |
| R12 | 战斗上下文在进程内 Map，重启丢失；V1 丢失后静默不落分 | crisis-session.ts:1-10、crisis-v1.ts:218-226 | 分片重启丢状态 |
| R13 | V2 getSnapshot 恒空 | routes.ts:374-385 | 客户端对比功能空 |
| R14 | V1 getGoodList/CS 响应结构不合约（goodList/shop vs permanent/season/progressGoodList） | routes.ts:174-187 vs CS CrisisCommonGetShopDataResponse | 客户端可能解析失败 |
| R15 | 固定 battleId/sign/signStr，无任何校验意义 | routes.ts:97、:134-143 | 不能当凭证 |
| R16 | V2 轮换图不写 runePack/reward（CS BasicMapInfo 无这些字段），confirmMissions 对轮换图这两类 fail-closed | crisis-v2-missions.ts:118-131 | 轮换图只有 CHALLENGE 奖励 |
| R17 | V2 getInfo 原样返回静态 playerDataDelta（空），不写 lst/nst/currentSeason；客户端首登可能缺字段 | crisis-v2.ts:72-88 | 需要 Rust 侧 ensure |
| R18 | 商品/任务/奖励的静态数据随赛季 JSON 变化，不存在内容包版本校验 | 5.3 | 与 resVersion 漂移 |

## 10. DoctorateNext 落地步骤（建议）

1. 契约：contracts/endpoints.json 追加 18 条，字段形态参考 tower（endpoints.json:8653-8733）：method POST、envelope delta、priority 1、status 200、state implemented、source client-observed、type_source internal、service 无前导斜杠、path 带前导斜杠、body.mode optional-object、body.fields 按 §1、handler kebab-case、auth true、response_layout（delta 必有 playerDataDelta；额外字段 json/i64/bool/string）。随后用 `cargo xtask contract` 重新生成 crates/dtnext-contract/src/generated.rs（当前 tower 响应 helper 例：generated.rs:7253 tower_battle_finish_body）。
2. 规则层：crates/dtnext-rules/src/game_modes/crisis.rs（V1+V2 可同文件，或拆 crisis.rs/crisis_v2.rs）；lib.rs 增加 pub mod 与 pub use（现有 53 模块，lib.rs:6-57、tower 导出 :81-86）。只依赖 (Package, 只读 crisis JSON 表, PlayerState, now)；时间/UD 由调用方传；玩家状态用 state.get(&["crisis"]) / set_value 整分区读改写（tower 先例 tower.rs:488-495）。
3. 数据层：新增 CrisisSeasonTables 只读加载器（外置 data/crisis、data/crisisV2，启动期一次加载，按 config.activities.crisisV1/V2 选季）；先例 shop 的 SHOP_DIR 外置加载（shop.rs:22、:99）与 config.shop_path（config.rs:50-52）、shard 持有注入（shard lib.rs:133-135）。V1 从 pkg 读 crisis_table SeasonInfo 校验赛季；V2 从 pkg 读 crisis_v2_table SeasonInfoDataMap/ConstData（root_record+table）。地图 JSON 缺失时行为：getInfo 返回最小体（同参考），battleStart 400，其余空响应。
4. 分片层：ShardRequest 增 18 变体（参照 TowerBattleStart/TowerBattleFinish，lib.rs:1355-1368）；Worker 方法；WAL op 从 164 起分配（当前最大 OP=163，persist.rs 的 OP_SHOP_USE_VOUCHER_SKIN；tower 在 138-144 区间）；pendingBattle 存玩家分区（tower 先例 tower.rs:52/:769/:834-847）并在 persist.rs replay 的 match 中加臂（先例 tower 在 lib.rs:10683-10726）。
5. 网络层：dtnext-net/src/server.rs 的 match handler 增加 18 臂，解析 dtnext_contract::request::XxxRequest、取 auth uid、转发 ShardRequest（先例 server.rs:3883-3916）；响应由 generated.rs 的 crisis_*_body 或 shard 手拼（先例 tower_plain_body lib.rs:14544-14557）。
6. 内容导入：从参考仓库挑当前客户端版本可用赛季（V1 cc1..cc12/ccbeta 中选活动配置；V2 cc1..cc4），复制到 DN data/ 下；记录 blake3、赛季 id、来源路径。不要直接把参考实现整份 data 目录塞进仓库而不加版本说明。
7. 经济安全：V1/V2 shop 在缺少商品定义前保持"只记录 + items 空"（与参考一致并在文档标注），或直接 result:1 fail-closed；不要顺手实现"扣 crisis 币发物品"（无价格表证据）【未确认】。
8. 验证与提交：按 §8 的 13 条 HTTP 探针用真实存档手工验证（禁止自动化测试/测试脚本）；提交前确认 contracts 生成物与 endpoints.json 同步（`cargo xtask contract --check`）。

## 11. 未确认清单

1. V1 endpoints 在 2.7.71 客户端的确切 wire：CS 中 V1 crisis 请求/响应类已移除（老协议 2.7.61），参考实现用内部 schema 自定；客户端实际发送的 battleStart/battleFinish body 形态未抓包确认。
2. V2 battleFinish 客户端是否发送 data（AES 战斗数据）与 battleData；参考实现 zod strip 且不读，Rust 是否必须消费未验证。
3. 客户端对 V2 battleFinish 响应 runeCount/commentNew/commentOld 的期待（参考恒 [0,0]/[]）是否够用。
4. 服务器下的 crisis 商品定义从哪里来（官方 ShopClientTable? 活动表? 参考实现没有）；buyGoods 真实扣费语义未知。
5. V1 challengeReward* 的 items 是否应为空：官服是否真的不在响应发奖、由客户端本地结算，未验证。
6. NodeState 线上序列化：客户端类型是字符串枚举 INACTIVE/ACTIVED/CLAIMED，参考写整数 0/1/2 且据称可用——需真机确认读写形态。
7. V1 getInfo 返回的 data.stageRune 是否被客户端用于战斗加载；若客户端用本地 excel 而非服务端 stageRune，则 stageRune 只影响分数。
8. V1 temporary 的 dailyTask_1/pointList 0..8 是否与当前客户端一致（历史赛季已裁表）。
9. V2 地图 JSON 与当前内容包 resVersion 的匹配关系（参考实现 19 个文件、cc1..cc4 为现行赛季；DN 应选哪几个未定）。
10. crisisV2_table 的 RecalRuneData 是否需要（recalRune 端点不在本切片；DN pkg schema 缺类、无 index）。
11. 勋章事件（CrisisTaskSome/CrisisV2NodeSome 等）在 DN 的 medal 系统是否有对应模板与订阅；参考实现是 emit 到任务/勋章管线，DN 若不做可先丢弃但需记录 TODO。
12. V2 battleFinish 计分中 dimension 索引越界/非法数据的行为（scoreCurrent[b] 未做防御，undefined dimension 会产生 NaN/异常键）。
13. getSnapshot 的客户端用途与空对象是否导致 UI 报错（参考实现交付即空，风险低但未真机验证）。
14. 参考实现 docs/ 的 11_crisis 文档把 V1 说成完整官服实现，与代码不符，不可作为契约依据。

## 12. 本仓实现现状（第一百一十切片，2026-11）

> 本节记录 DN 侧已落地的危机相关勋章回算；§11 的各项「未确认」仍然有效，凡未真机验证的按【推断】标注。

1. **勋章模板覆盖**（`crates/dtnext-rules/src/progression/medal_progress.rs`）：危机合约族 5 个模板、共 81 枚已可回算——
   `CrisisV2NodeSome` 25 / `CrisisTaskSome` 24 / `CrisisV2DimScoreTotal` 15 / `CrisisUnlockPermRuneSome` 12 / `CrisisV2DimScoreSome` 5（§11 第 11 条的一半答案：DN 确实有对应模板，本轮补上）。
2. **读的存档字段**（全部由已实现的 crisis/crisisV2 端点写出，不读外置活动配置）：
   `crisisV2.seasons.<season>.permanent.{state,scoreSingle,scoreTotal,rune,exRunes,runePack,challenge,reward}`、`.temporary.<mapId>.{scoreTotal,rune,challenge}`；
   `crisis.season.<season>.permanent.{rune,challenge.taskList}`。节点达成一律按 `state ≥ 1`（`ACTIVED` 待领也算），与 `collectCompletedV2NodeIds` 一致。
3. **主测试地 mapId 的推导**：不读 `data/crisisV2`（DN 无该目录约定），改为扫勋章表 `CrisisV2NodeSome` 节点清单——`pack_` / `reward_` 前缀节点只出现在主测试地；
   实测得到 1_1→`crisis_v2_01-01`、2_1→02-01、3_1→03-01、4_1→04-01、5_1→05-01。若将来赛季结构变化（主测试地也带 `pack_` 以外前缀），此推导需重新核对。
4. **分数口径**：`CrisisV2DimScoreTotal` 用主测试地 `permanent.scoreSingle` 六维之和比门槛（300/600/620，目标恒 1），`CrisisV2DimScoreSome` 用 `max(scoreSingle)` ≥ 100；
   轮换图节点/分数走 `temporary.<mapId>`。【推断】「单局六维之和」取自 `crisis-v2-score.ts computeV2BattleScore` 与官服存档对拍（81 枚 0 差异），未在真机逐局复核。
5. **V1 词条口径**：`CrisisUnlockPermRuneSome` 数「清单内 `permanent.rune.<id>` 等级 ≥ 1 的条数」而非等级 = 3；官服存档已达成样本 6/5/4/6/4 全 ≥ 4、未达成样本 0，11 枚全部吻合。
6. **未做**：`CrisisUseAssist` / `CrisisTempClearSome` / `CrisisStageScoreBeforeTime`（存档无直接计数或需战斗明细，待定）；V2 `CrisisV2UseAssist` 同理。
   勋章引擎仍不推送「进度达成」的 medalFinish（见 `docs/audit/mission.md` 遗留 3）。