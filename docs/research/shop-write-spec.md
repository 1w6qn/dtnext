# 商店写端点行为规范（参考实现 → DoctorateNext 输入）

> 调研对象：D:/develop/DoctorateTs（OpenBachelor 系参考实现，下称"参考实现"）的 /shop/* 写端点，共 18 个。
> 客户端契约：reference/client-src/Assembly-CSharp（2.7.71 反编译）与 data/shop/*.json 静态表。
> 证据分级：【读码】= 本机读取源码/反编译；【统计】= 本机脚本统计文件；【推断】= 由代码推得但未运行；【未验证】= 未取证。
> 本文件只描述参考实现现状，不写 Rust 实现。

## 0. 结论先行

1. 18 个端点里参考实现只实现了 16 个：buyGPGood、buyGachaSkinGood 没有路由也没有逻辑（app/game 全仓 grep 无匹配）；客户端却有对应 ServiceCode（ServiceCode.cs:497、:506），当前请求会落到 Express 默认 404（HTML，非 JSON）。【读码】
2. "缺参"不是 200 {result:1}，而是 HTTP 422 {result:-1, message}：所有 shop 路由都经 validateBody(schema)（默认 422），zod 失败先于 handler；handler 里的 missingRequiredFields 分支对必填 schema 端点基本不可达（死代码/双保险）。唯一例外：buyGPGoodWithTicket 的 schema 是 optional+refine，只给一个字段时返回 200 {result:1,items:[]}。【读码】
3. 成功响应统一 {result:0, items, playerDataDelta}；业务失败（ShopError）为 HTTP 200 + {result:1, items:[] ...}；数量非法（0/负数/小数）是 HTTP 400 + {status:1,msg,code:"BAD_REQUEST"}，与 result 信封完全不同。【读码】
4. 未知 goodId 在大多数商店里是"静默成功"：200 {result:0, items:[]}，无扣费无发放；皮肤商店则抛 ShopError（result:1）。【读码】
5. 参考实现的写入顺序普遍是"先写购买记录/推进档位 → 再扣货币 → 再发货"（如 low-high.ts:127-141），没有事务回滚；异常路径可能残留已写记录/已扣费。分解与组购买更明显（见 §3.13、§4）。【读码】
6. 三个高危经济缺陷不应移植：buyCashGood 无支付校验直接发钻石（misc.ts:244-282）；buyGoodWithTicket 把任意已持有物品/未知物品当票券核销（misc.ts:478-482 + inventory.ts:277-288）；useVoucherSkin 在当前数据下不扣任何兑换券（isRedeem=0，misc.ts:678-682）。【读码+统计】
7. 静态表：data/shop 13 个 JSON 与参考实现 data/shop SHA1 完全一致（本机逐文件比对）【统计】；但参考实现的 High/Classic/LMTGS/Social 购买会在静态表外叠加卡池动态商品，DoctorateNext 没有卡池表时只能买静态 id。
8. Social（信用商店）最特殊：参考实现不使用 SocialGoodList.json 的 goodList 售卖，而是每天用 credit-shop-rows.json + 日期种子重新生成 10 个商品（social.ts:92-171、:243-290），goodId 前缀每天变化；若 Rust 只提供静态商品，必须让 list 与 purchase 共用同一份数据集，不要照抄参考实现的"动态重算"。
9. 客户端路径与参考路由存在大小写差异（shop/buyRepGood vs /shop/buyREPGood）；Express 默认路由大小写不敏感（app/ops/admin/admin-permissions.ts:24 注释亦确认），所以可用；Rust 路由建议直接按 ServiceCode 字面量注册，并同时兼容有无前导斜杠两种形态。【读码+推断】
10. 对 Rust 最有价值的输入是：货币映射表、价格×count 规则、写档字段、校验顺序、动态表依赖；最有价值的警告是：任何"先写后扣"、静默成功、任意票券核销都不能照搬。

## 1. 端点与客户端路径对照

客户端 ServiceCode.cs（reference/client-src/.../Torappu.Network/ServiceCode.cs）中的 shop 写端点：

| 端点 | 客户端常量（行号） | 参考实现路由 | 参考逻辑 | 实现 |
|---|---|---|---|---|
| decomposePotentialItem | :479 shop/decomposePotentialItem | routes.ts:134 | character/troop.ts:75-109 | 是 |
| decomposeClassicPotentialItem | :482 | routes.ts:154 | troop.ts:111-144 | 是 |
| buyLowGood | :491 | routes.ts:399 | logic/low-high.ts:110-143 | 是 |
| buyHighGood | :485 | routes.ts:428 | low-high.ts:152-223 | 是 |
| buyExtraGood | :488 | routes.ts:457 | low-high.ts:232-266 | 是 |
| buyClassicGood | :494 | routes.ts:598 | logic/fes.ts:126-207 | 是 |
| buyLMTGSGood | :521 | routes.ts:627 | fes.ts:216-258 | 是 |
| buyEPGSGood | :524 | routes.ts:517 | fes.ts:45-77 | 是 |
| buyREPGood | :527 shop/buyRepGood（小写 p） | routes.ts:546 /buyREPGood | fes.ts:86-117 | 是 |
| buySocialGood | :515 | routes.ts:355 | logic/social.ts:299-356 | 是 |
| buyCashGood | :512 | routes.ts:488 | logic/misc.ts:244-282 | 是 |
| buyFurniGood | :440 | routes.ts:670 | misc.ts:292-336 | 是 |
| buyFurniGroup | :509（带前导斜杠） | routes.ts:652 | misc.ts:347-381 | 是 |
| buySkinGood | :503 | routes.ts:694 | misc.ts:178-233 | 是 |
| buyGachaSkinGood | :506 shop/buyGachaSkinGood | 无 | 无 | 否 |
| buyGPGood | :497 shop/buyGPGood | 无 | 无 | 否 |
| buyGPGoodWithTicket | :500（带前导斜杠） | routes.ts:840 | misc.ts:601-623 | 是 |
| useVoucherSkin | :533 | routes.ts:792 | misc.ts:664-700 | 是 |

补充：参考实现另加了客户端 ServiceCode 中不存在的 /shop/buyGoodWithTicket（routes.ts:725）和 /shop/buyREPGoodWithTicket（routes.ts:569），前者被 GP 票券端点复用、也被支付发货复用（modules/pay/pay-store.ts:75-89），后者是静态表 REP 的别名。【读码】

## 2. 契约层通用事实

### 2.1 请求校验与四条响应通道

- 路由挂载：{ prefix: "/shop", module: "./modules/shop/routes" }（app/game/routes.ts:117），写端点全部 router.post。【读码】
- validateBody(schema, status=422)（app/core/http/validate-body.ts:30-56）：body 为空→{}；zod 失败→HTTP 422 + {result:-1, message:"<首条 issue> field "<path>""}；成功→req.body = parsed.data（未知字段被 strip）。shop 路由全部用默认 422。【读码】
- gameErrorHandler（app/game/app.ts:178-206）：GameError 子类按自带 status 返回 {status:1,msg,code}（BadRequestError=400，core/http/errors.ts:28-33）；其他异常 500。ShopError（modules/shop/errors.ts:8-13）不是 GameError，由每个 handler 单独 catch 成 200 {result:1}。【读码】
- 成功体 ...player.delta 即 {playerDataDelta:{modified,deleted}}（kernel/http/common.ts:29-32、kernel/player-data-manager.ts:247-267）；delta 读取会清空变更并触发保存事件。【读码】

### 2.2 货币/价格映射（misc.ts:64-85 _held）

| 币种 itemId | 存档位置 | 用途 |
|---|---|---|
| 4004 | status.hggShard | 高级凭证（HS） |
| 4005 | status.lggShard | 资质凭证（LS） |
| classic_normal_ticket | status.classicShard | 通用凭证/蓝票（CLASSIC） |
| 4002 | status.androidDiamond | 源石（皮肤、钻石家具） |
| socialPoint | status.socialPoint | 信用（SOCIAL） |
| 4006 / 3401 / EPGS_COIN / REP_COIN / LMTGS_COIN_* | inventory[itemId] | 采购凭证/家具币/各活动币 |
| classic_normal_ticket 例外 | _held 特判，因为 itemType=CLASSIC_SHD 映射 status | misc.ts:77-79 |

余额校验 _assertAffordable（misc.ts:95-101）：先校验后扣费，不足抛 ShopError；限购 _assertAvail（misc.ts:125-134）按 shop.<store>.info 已购数 + 本次 count 比较，availCount<=0/-1 视为不限购。数量 _assertBuyCount（misc.ts:50-54）要求正整数，否则 BadRequestError=400。

### 2.3 写档与发货通道

- 记录写入：shop.<store>.info=[{id,count}]，类型键 LS/HS/ES/EPGS/REP/CLASSIC/LMTGS/SKIN/FURNI/CASH/SOCIAL/GP（misc.ts:144-158 _shopDraft 逐字段补全）。HS/CLASSIC 另有 progressInfo；SOCIAL 另有 curShopId/costSocialPoint/charPurchase；GP 另有分档 GP[sub].info。【读码】
- 发货：player.gainItem.add(...).handle() 走 items:get；use() 走 items:use（kernel/inventory-pipeline.ts:55-128）。消耗接口拒绝负数量并整批先校验余额，不足抛 BadRequestError=400（kernel/inventory.ts:126-158）。【读码】
- 干员：_issueCharItem（low-high.ts:360-374）对 type==="CHAR" 走 char:get 事件，返回带 instId 的条目；其余走 items:get。这是"获得干员"弹窗的来源。【读码】
- 任务事件：只有 LS/HS/ES/CLASSIC/SOCIAL 购买 emit BuyShopItem；EPGS/REP/LMTGS/SKIN/CASH/FURNI 没有 emit（参考实现已知缺口）。【读码】

### 2.4 动态商品来源（DoctorateNext 没有这些表）

| 商店 | 动态来源 | 依赖表 | 参考实现 |
|---|---|---|---|
| HS | 当期标准池 6★180/5★45；FESCLASSIC 甄选券 | GachaTable/GachaDetailTable | low-high.ts:386-421、fes.ts:368-426 |
| CLASSIC | 当期经典池 UP；中坚甄选券（KS 1800/450） | 同上 | low-high.ts:424+、fes.ts:368-389 |
| LMTGS | 当期限定池 UP 6★300/5★75 + 历史限定 6★ | 同上 | fes.ts:293-355 |
| SOCIAL | credit-shop-rows.json 7 行随机 + 当日日期种子折扣 | ShopClientTable/ItemTable | social.ts:243-290 |
| SKIN | 静态表已含 159 个 SS_*；参考实现还按 isBuySkin 补动态商品 | SkinTable | misc.ts:183-206 |
| FURNI | 静态 294 件 + 15 组 | 无 | §3.12 |
| 其它 | 纯静态 | 无 | — |

DoctorateNext 现状：data/shop 13 文件与参考一致，但 data/ 只有 depot/pkg/shop，没有 excel/；卡池/干员/物品表需来自内容包 pkg。【统计】

## 3. 逐端点规范

以下行号若无特别说明均指参考实现 app/game/modules/shop/；"缺参"一律指必填字段缺失时的实际响应（422 + result:-1），不再重复。

### 3.1 decomposePotentialItem（routes.ts:134-146，逻辑 character/troop.ts:75-109）

- 请求：{charInstIdList: string[]}（zod shop.schema.ts:10-12；CS DecomposePotentialItemRequest.charInstIdList）。charInstIdList 缺失/非数组→422；[]→200 {items:[], playerDataDelta}。
- 校验顺序：无 ShopError、无 400；遍历 id 后逐项静默跳过——troop.chars[charInstId] 不存在跳过；同 potentialItemId 去重；inventory[potentialItemId]<=0 跳过；GachaTable.potentialMaterialConverter.items[rarity] 缺失跳过。
- 价格/扣费：不扣货币；消耗的是该潜能道具的全部库存 count=inventory[potentialItemId]，每类道具只扣一次（seen 去重）。
- 发货/写档：发放 item.count * count 的转换物；先 gainItem.use() 扣潜能道具，再 gainItem.handle() 发货（troop.ts:100-107）。
- 响应：{items, playerDataDelta}，无 result 字段（models.ts:158-160）。
- 失败副作用：两个管道之间无事务；若发货失败，潜能道具可能已扣。未知干员/无库存全静默，成功但无收益。
- 静态可达性：依赖 CharacterTable.charData().potentialItemId 与 GachaTable.*MaterialConverter（内容包数据，DN data/ 无）；rarity 由 rarityToIndex 把 "TIER_N" 转 0-5（core/utils/rarity.ts:15-19）。缺这些表会 500 或空转。【读码+推断】

### 3.2 decomposeClassicPotentialItem（routes.ts:154-166，troop.ts:111-144）

与 3.1 同构，差异仅：charData().classicPotentialItemId + GachaTable.classicPotentialMaterialConverter.items[rarity]；响应同 {items, playerDataDelta}。静态可达性同上。

### 3.3 buyLowGood（routes.ts:399-420，low-high.ts:110-143）

- 请求 {goodId,count}（schema:28-31；CS BuyLowGoodRequest）。
- 校验顺序：_assertBuyCount（非法→400）→ 静态 lowGoodList.goodList 查 goodId（未命中→return []）→ _assertAffordable("4005", price*count) → _assertAvail("LS",goodId,count,availCount)。
- 扣费/价格：资质凭证 4005（status.lggShard），price*count；价格取 good.price。
- 写档/发货：shop.LS.info 累加 count（新 id push）→ 扣 4005 → 发 good.item.id 数量 item.count*count → emit BuyShopItem {type:"LS",socialPoint:0}。
- 响应：成功 {result:0,items:[item],...delta}；ShopError→{result:1,items:[],...delta}；未知商品→{result:0,items:[],...delta}。
- 失败副作用：预检通过后先写 info 后扣币；若扣币异常（并发/数据错位）记录残留。
- 静态可达性：可买（28 个静态 id；availCount 全 -1=不限购；无时间窗过滤，过期商品也能买）。

### 3.4 buyHighGood（routes.ts:428-449，low-high.ts:152-223）

- 请求 {goodId,count}。校验顺序：_assertBuyCount → 查找 静态 highGoodList ∪ buildHighCharGoods() ∪ buildFesPickGoods("HS")（静态优先）→ 未命中 return [] → 非进度：余额 4004=price*count、限购 HS；进度（progressGoodId）：order=shop.HS.progressInfo[pgid]?.order??1，只校验 progressGood[order-1].price（不乘 count）。
- 扣费/发货：非进度扣 4004 price*count，发 item.count*count，写 HS.info。进度：price=progressGood[order-1].price、item=progressGood[order-1].item；order<length 则 order+1，否则该档 count+1；实际扣 price*count，但只推进一档、只发 1 件（low-high.ts:204-217）——count>1 会多扣钱少发货。
- 响应：同 3.3，items 为 _issueCharItem 结果（CHAR 带 instId）；emit BuyShopItem{type:"HS"}。
- 失败副作用：进度分支"先 update 推进档位/写 progressInfo，再扣币"；count>1 时预检只查一档价，扣款可能不足→400 且档位已推进。
- 静态可达性：静态 19 条可买（3 条含 progressGoodId，53 个 progress 分组）；动态干员/甄选券不可用（无卡池表）。

### 3.5 buyExtraGood（routes.ts:457-478，low-high.ts:232-266）

- 请求 {goodId,count}。顺序：数量→静态 extraGoodList→未命中[]→_assertAffordable("4006", price*count)→_assertAvail("ES",...)。
- 扣 4006（inventory 采购凭证）×count；写 ES.info；发 item.count*count；emit BuyShopItem{type:"ES"}。
- 响应同 3.3；静态可达性：17 条静态可买；未知静默。

### 3.6 buyEPGSGood（routes.ts:517-538，fes.ts:45-77）

- 请求 {goodId,count}。顺序：数量→静态 EPGSGoodList→未命中[]→_assertAffordable("EPGS_COIN", price*count)→_assertAvail("EPGS",...)。
- 扣 EPGS_COIN（inventory）×count；写 EPGS.info；发 item.count*count（set type）；无 BuyShopItem emit。
- 响应同 3.3；静态可达性：48 条静态可买（全部 availCount=-1）。

### 3.7 buyREPGood（routes.ts:546-567，fes.ts:86-117）

- 请求 {goodId,count}；注意客户端路径是 shop/buyRepGood（ServiceCode.cs:527），靠 Express 大小写不敏感命中 /buyREPGood。
- 顺序：数量→静态 REPGoodList→未命中[]→_assertAffordable("REP_COIN", price*count)→_assertAvail("REP",...)。
- 扣 REP_COIN（inventory）×count；写 REP.info；发 item.count*count；无 emit。
- 响应同 3.3；静态可达性：20 条静态可买（availCount 460/12/345/4 等）。

### 3.8 buyClassicGood（routes.ts:598-619，fes.ts:126-207）

- 请求 {goodId,count}；查找 静态 classicGoodList ∪ buildClassicCharGoods() ∪ buildFesPickGoods("KS")。
- 校验：数量→查找→非进度 _assertAffordable("classic_normal_ticket", price*count)（蓝票/status.classicShard，2026-10-12 修复原误扣 4004）+ _assertAvail("CLASSIC")；进度只校验单档价。
- 扣费/写档：同 HS 的进度模式（fes.ts:143-206）：非进度写 CLASSIC.info；进度写 CLASSIC.progressInfo，先补默认 {order:1,count:0} 再推进；扣 price*count；emit BuyShopItem{type:"CLASSIC"}。
- 响应同 3.3；静态可达性：静态仅 3 条（8 个 progress 分组），其中 1 条进度商品；动态干员/甄选券不可用。

### 3.9 buyLMTGSGood（routes.ts:627-643，fes.ts:216-258）

- 请求 {goodId,count}；handler 没有 missingRequiredFields（缺参仍由 zod→422）。
- 顺序：数量→静态 LMTGSGoodList.goodList ∪ buildLMTGSGoodList()→未命中[]→_assertAffordable(good.price.id, good.price.count*count)→_assertAvail("LMTGS",...)。
- 价格是对象 {id:LMTGS_COIN_<poolId>,count,type}（静态 5 条全为 LMTGS_COIN_2301；300/75）；扣 price.count*count；写 LMTGS.info；发 good.item（CHAR 走 char:get）。
- 无 BuyShopItem emit；无时间窗过滤（静态 2021 年商品仍可买）。
- 响应同 3.3；静态可达性：5 条静态可买；动态当期限定商品需卡池表。

### 3.10 buySocialGood（routes.ts:355-377，social.ts:299-356）

- 请求 {goodId,count}；查找 buildSocialGoodList().goodList（动态，不是静态 JSON 的 goodList）。
- 顺序：数量→查找→未命中[]→_assertAffordable("socialPoint", (good.price??0)*count)→_assertAvail("SOCIAL",goodId,count,good.availCount)。
- 写档/扣费：在同一个 update 里扣 status.socialPoint、写 SOCIAL.curShopId=todaySocialShopId()、累加 SOCIAL.costSocialPoint += price、CHAR 时累加 SOCIAL.charPurchase[id]+=count、SOCIAL.info 记录；随后 _issueCharItem 发货；emit BuyShopItem{type:"SOCIAL",socialPoint:price}。
- 响应同 3.3。
- 动态生成：每日 10 个；若当前有未满 6 信物的信用干员，则 1 个干员合同（价格按 _creditContractPrice 档位）+ 9 个物资；否则 10 个物资。物资从 credit-shop-rows.json 7 行中按 SOCIAL<YYYYMMDD> 种子抽取，价格 Math.round(originPrice*(1-discount))，折扣 0.5/0.75/0.95/0.99，availCount=1；goodId=<prefix>_T2_goods_<i>_<i>（social.ts:92-171,243-290）。
- 静态可达性：静态 SocialGoodList.json 的 10 个 goodId 不可买（不在 build 结果里，且前缀是 20211106）；DN 若走静态方案需自己保证 list/purchase 同一数据集。

### 3.11 buyCashGood（routes.ts:488-509，misc.ts:244-282）

- 请求 {goodId}（无 count）；无数量校验。
- 查找：静态 cashGoodList 精确匹配，或 g.goodId.startsWith(goodId+"_")（兼容基础 id CS_1 与版本化 CS_1_r1）；未命中 return []。记账键 = good.goodId 去掉 _r\d+$ 的 canonical id。
- 扣费：无任何支付/货币校验；首购判断：记录不存在→新增并返回 doubleCount>0?1:0，存在→count+1 返回 0。发放钻石 4002：首购且 doubleCount>0→diamondNum*2+plusNum，否则 diamondNum+plusNum。
- 响应：{result:0,items:[{id:"4002",type:"DIAMOND",count}],...delta}；未知商品静默成功。
- 副作用/风险：公网可达即可无限刷钻石；支付发货路径也走这里（pay-store.ts:79-82），必须由 Rust 侧订单状态机单独守卫。
- 静态可达性：6 条静态可买（CS_1_r1…CS_6_r1，含 1 条 99999 钻石测试商品）。

### 3.12 buyFurniGood（routes.ts:670-686，misc.ts:292-336）

- 请求 {goodId,buyCount,costType}（三者 zod 必填；CS BuildingBuyFurnitureGoodRequest 含 costType 枚举字符串，BuildingBuyFurnitureGoodRequest.cs:21-30）。
- 顺序：查静态 furniGoodList.goods→未命中[]→_assertBuyCount(buyCount)→币种判定→_assertAffordable(3401|4002, pay*buyCount)→_assertAvail("FURNI",goodId,buyCount,good.count)。
- 币种：isCoin = costType==="COIN_FURN" || !(good.priceDia>0)（misc.ts:309）；isCoin 扣 3401（家具币）×buyCount，否则扣 4002（status.androidDiamond）×buyCount。当前数据 294 件里 217 件 priceDia>0，所以 costType 传 DIAMOND 时真的会走源石分支。【统计】
- 写档/发货：写 FURNI.info 累加 buyCount；发 {id:good.furniId,type:"FURN",count:buyCount}（注意不是 good.item）。无 emit。
- 响应同 3.3；静态可达性：294 件静态可买；重复购买受 good.count（-1 或 1）限购。

### 3.13 buyFurniGroup（routes.ts:652-668，misc.ts:347-381）

- 请求 {groupId?, goods?:[{id,count}]}（zod 全 optional，shop.schema.ts:82-85）；{}→200 {result:0,items:[],...delta}；goods 类型错→422。
- 校验/结算：忽略 groupId 与 costType（只用 priceCoin，不扣钻石）；逐件：未知 id 跳过；_assertBuyCount(count)；若 _held("3401") < priceCoin*count → 静默跳过；_assertAvail；扣 3401；写 FURNI.info；把 FURN 条目 push 到内存列表。
- 发货：循环全部结束后统一 gainItem.add + handle()（misc.ts:378-379）。
- 响应：{result:0,items:[...],...delta}；ShopError 时 {result:1,items:[]}。
- 失败副作用：最危险——每件已先扣币并写 FURNI.info，但物品延迟到最后统一发放；若中途某件 _assertBuyCount/限购抛错，handler 返回 result:1，此前扣的币和记录已提交、物品却因管道 reset 不发放（app.ts:184-188）。余额不足则是静默跳过（部分购买）。单价 0/负数也不会被 _assertAffordable 拦截（其 count<=0 直接 return）。
- 静态可达性：294 件静态可买。

### 3.14 buySkinGood（routes.ts:694-713，misc.ts:178-233）

- 请求 {goodId, isSpecial?, enterTs?}。注意 CS 类型：isSpecial: bool、enterTs: long（BuySkinGoodRequest.cs:10-18），而 zod 是 z.number().optional()（shop.schema.ts:88-92）——真实客户端若发送 "isSpecial":false/true，zod 会判类型错误→422；服务端也完全不读这两个字段。【读码+推断，需抓包确认】
- 查找：静态 skinGoodList → 若无则按 SS_<skinId> 反解动态商品（misc.ts:189-206）；两者都没有→ShopError；动态皮肤要求 isBuySkin；皮肤表不存在→ShopError；已拥有（skin.characterSkins[skinId]）→ShopError。
- 价格/扣费：静态表价，动态默认 18；_assertAffordable("4002", price)（不乘数量，固定 1 件）。
- 写档/发货：SKIN.info 记录 goodId（+1）→ 扣 4002 → 发 {id:skinId,type:"CHAR_SKIN",count:1}；无 emit。
- 响应：成功 {playerDataDelta}（无 result/items，models.ts:286-289，CS 类名拼写 BuySkinGoodRepsonse）；ShopError→{result:1,...delta}。
- 静态可达性：159 个静态 SS_* id（全部 18 源石）可买；但需要 SkinTable.charSkins 存在（_skinExists），DN 无 data/excel 时依赖内容包。

### 3.15 buyGachaSkinGood（客户端 shop/buyGachaSkinGood，参考实现缺失）

- CS：BuyBlindboxRequest { goodId }（BuyBlindboxRequest.cs:10）→ BuyBlindboxResponse : PlayerDeltaResponse { string skinId; List<RewardItemModel> items }（BuyBlindboxResponse.cs:11-15）；ServiceCode SHOP_BUY_BLINDBOX_GOOD（:506）。
- 参考实现：无路由/无逻辑，Express 返回 404 HTML；data/shop 也没有盲盒/寻访皮肤售卖表。
- 语义（推测，未验证）：消耗某凭证/代币后随机（或指定）获得 skinId 对应皮肤，响应带 skinId + items；具体货币、保底、重复转换均未知。
- 建议：Rust 第一版不实现（或返回 JSON 业务失败），等真机抓包与表结构取证后再定；不要把 404 HTML 暴露给客户端。

### 3.16 buyGPGood（客户端 shop/buyGPGood，参考实现缺失）

- CS：BuyGPGoodRequest { string goodId; long enterTs }（BuyGPGoodRequest.cs:10-14）→ BuyGPGoodResponse { items }（:11）；ServiceCode :497（无前导斜杠）。
- 参考实现：无路由/无逻辑 → 404。GP 礼包在参考实现里只通过 /shop/buyGPGoodWithTicket（票券）或支付发货 pay-store.deliverOrder → buyGoodWithTicket 触达。
- 语义（推测，未验证）：可能是"用 GP 货币/免费资格直接买礼包"或支付后客户端补偿调用；enterTs 推测为防重放时间戳（服务端未实现）。
- 建议：同 3.15，先取证；若客户端 UI 会调用，至少返回可解析 JSON（result:1）而非 404 HTML。

### 3.17 buyGPGoodWithTicket（routes.ts:840-866，misc.ts:601-623）

- 请求 {goodId,ticketId}；schema 为 optional+refine（shop.schema.ts:123-128），handler 兼容历史拼写 goodsId→goodId。缺参分档：{}→422（refine 失败）；只给 goodId 或只给 ticketId→200 {result:1,items:[]}（handler missingRequiredFields）。
- 顺序：findGPGood(goodId)（遍历 weekly/monthly packages + monthlySub/level/oneTime/choose，不依赖前缀，misc.ts:526-548）→ gpTicketPrice(ticketId)（要求 itemType=GIFTPACKAGE_TKT，从 item.usage 正则 /￥\s*(\d+)/ 取价格档，取不到→ShopError）→ 价格档必须等于礼包 price→ assertGPAvailable→ 核销 1 张券（gainItem.use，未持有/类型不匹配→400）→ 复用 buyGoodWithTicket({ticketId,goodId}) 发货并写 GP[sub].info。
- 响应：成功 {result:0,items,[...],...delta}；ShopError→{result:1,items:[],...delta}。
- 失败副作用：所有校验在扣券前；但扣券后若 buyGoodWithTicket 内部发货失败（如 char:get 异常），券与记录/部分物品可能已提交（无回滚）。
- 静态可达性：GPGoodList 有 4 条 oneTimeGP、4 个 weekly/monthly 礼包；monthlySub/levelGP/chooseGroup 为空。需要 ItemTable.items（票券）+ GPGoodList，来自内容包。

### 3.18 useVoucherSkin（routes.ts:792-810，misc.ts:664-700）

- 请求：参考 schema 只收 {goodId}（shop.schema.ts:107-109）；CS VoucherSkinUseRequest 实际有 goodId/skinId/itemId/instId 四个字段（VoucherSkinUseRequest.cs:10-22），多出的字段被 zod strip，不影响。
- 逻辑：静态 skinGoodList 查 goodId→找不到直接 return（静默成功）；皮肤表不存在→return；isRedeem && currencyUnit && currencyUnit!=="DIAMOND" 才消耗 1 个 currencyUnit；写 SKIN.info（+1）；发 CHAR_SKIN。
- 当前数据：159 条皮肤 isRedeem=0、currencyUnit 全 DIAMOND（【统计】），因此兑换完全不扣券，等于免费领皮肤；也没有已拥有检查（可重复兑换，只加 SKIN.info 记录）。
- 响应：成功 {playerDataDelta}（无 result）；函数从不抛 ShopError，只有库存层异常才可能 400。
- 静态可达性：159 条静态 SS_ 可"免费"兑换；DN 若保留此端点必须补 isRedeem/凭证校验与已拥有判断。

## 4. 参考实现缺陷清单（不要移植）

| # | 缺陷 | 证据 | 影响 |
|---|---|---|---|
| R1 | buyCashGood 无支付校验直接发钻石，且首充翻倍可被首购记录放大 | misc.ts:244-282 | 无限刷钻石 |
| R2 | buyGoodWithTicket 不校验票券类型/价格，任意已持有物品都能当券；未知 itemId 因 ItemTable 缺失被 items:use 跳过 → 免费发货 | misc.ts:478-482 + inventory.ts:277-288、:208-248 | 免费礼包 |
| R3 | useVoucherSkin 当前数据 isRedeem=0 → 不扣任何凭证，且无已拥有检查 | misc.ts:664-700 + 数据统计 | 免费/重复皮肤 |
| R4 | 皮肤购买 schema 的 isSpecial 是 number，客户端是 bool → 真实请求可能恒 422 | shop.schema.ts:88-92 vs BuySkinGoodRequest.cs:14 | 端点不可用（未验证） |
| R5 | HS/CLASSIC 进度商品 count>1 只预检一档价、却扣 price*count、只推进一档发 1 件 | low-high.ts:174-217、fes.ts:150-202 | 多扣钱少发货 |
| R6 | 多处"先写购买记录/推进档位 → 再扣币/发货"，无事务 | low-high.ts:127-141、fes.ts:163-206、misc.ts:220-233 | 失败残留记录/已扣费 |
| R7 | buyFurniGroup 逐件扣币写档、物品延迟到循环末尾发放；中途异常则已扣未发；余额不足静默跳过 | misc.ts:347-381 | 部分购买/吞币 |
| R8 | EPGS/REP/LMTGS/SKIN/CASH/FURNI 不发 BuyShopItem 任务事件 | 各 buy 函数 | 任务不推进 |
| R9 | 静态商品不校验 start/end 时间（Low/LMTGS 等过期商品仍可买） | low-high.ts:117-125、fes.ts:225-235 | 售卖过期内容 |
| R10 | 未知 goodId 多数"静默成功"（result:0/items:[]），客户端无法区分失败 | §3.3-3.13 | 状态机歧义 |
| R11 | buyGPGood/buyGachaSkinGood 缺实现 → 404 HTML | §3.15-3.16 | 客户端解析失败 |
| R12 | buyGoodWithTicket 直接路由无票券类型校验（客户端不调用，但公网可达） | routes.ts:725-748 | 若暴露即经济漏洞 |
| R13 | 参考实现对动态商品按进程内缓存（_autoHighGoods 等），跨日/重启后 list 与 purchase 可能不一致 | low-high.ts:386-420、fes.ts:293-355 | 购买列表漂移 |
| R14 | 数量非法返回 400 信封 {status:1,msg,code}，与其他业务失败的 {result:1} 不同 | errors.ts:28-33 + app.ts:189-197 | 客户端错误处理分叉（未验证其展示） |
| R15 | quantity*price 用 JS number，无溢出/上限检查 | 各 buy 函数 | 极大 count 可能绕过/失真 |

## 5. 对 Rust 高性能服务端的启示

1. 契约以 CS 类为准，不以参考 models.ts 为准：如 BuySkinGoodRepsonse（拼写）、BuyBlindboxResponse.skinId、BuyFurniGroup 的 costType 枚举。Serde 结构建议允许未知字段（默认忽略），对 isSpecial 做 bool/number 双兼容，避免 R4 类 422。【推断】
2. 缺参语义要显式定策略：参考实现 422 {result:-1} + handler 不可达分支是历史包袱；Rust 应统一"契约校验失败→明确 JSON 错误"，并保证所有写端点都能被客户端解析。R2 的未知票券问题在 Rust 里应直接 fail-closed。
3. 价格与扣费全部服务端权威：静态表价×count，count 限 1..=N（按商品/商店上限），u64 checked；禁止客户端传价格/数量参与定价。High/Classic 进度商品的"档位价 vs count"要在协议层定义清楚（参考实现是 bug）。
4. 事务边界：一次购买 = 一个玩家分片事务：校验（存在/限购/余额/已拥有）→ 生成扣费与发放事件 → 提交后计算 delta。不要"先写记录后扣钱"；组购买要么全成要么全败（参考实现 R7 是反例）。
5. 动态商品与静态商品分离：DoctorateNext 第一版可只发静态表商品，但必须让 list 与 purchase 共用同一份"当日商品快照"（含 content hash/日期种子），不要照抄参考实现的按请求重算+进程缓存（R13）。Social 若要实现官服体验，需移植 credit-shop-rows + 种子折扣算法（social.ts:181-290），并保证同日稳定/次日轮换。
6. 内容包依赖显式化：decompose 需要 CharacterTable.potentialItemId + GachaTable.*MaterialConverter；Social 需要 ItemTable；皮肤需要 SkinTable；GP 需要 ItemTable.usage 价格档。Rust 内容包应把这些表纳入 manifest/hash，缺失时启动期 fail-closed，而不是运行期 500。
7. 购买记录是状态机的一部分：shop.<store>.info 同时承担"已购数量/限购/客户端购买状态"三种语义；Rust 建议抽象成 PurchaseLedger{store,good_id,count,progress}，由 delta/journal 派生，便于回放与审计（契合"日志即事实"）。
8. 事件语义：BuyShopItem{type,socialPoint} 影响任务/成就；Rust 应把它作为购买事务的派生事件统一发（覆盖参考实现漏掉的 EPGS/REP/LMTGS/SKIN/CASH/FURNI），否则任务系统会隐性缺失。
9. 支付与商店解耦：buyCashGood 与 GP_* 发货必须只接受已支付订单（订单状态机在 pay 模块），客户端不可直接调用；buyGPGood/buyGachaSkinGood 在取证前返回业务失败并记日志。
10. 性能面：写端点 QPS 远低于读，瓶颈在存档事务与物品发放链路；参考实现的 delta 计算是全树 diff（Immer），Rust 应按"事件日志→受影响路径 delta"生成，避免全量 diff。

## 6. 未验证 / 风险

1. isSpecial bool 是否真会被客户端序列化进 body（若默认值被省略则端点正常）——需真机抓包；这决定 R4 是否成立。【未验证】
2. shop/buyRepGood 与 /buyREPGood 的大小写差异依赖 Express 默认大小写不敏感；Rust 路由需按客户端字面量注册并抓包确认 URL 拼接（部分常量无前导斜杠）。【推断/未验证】
3. buyGPGood/buyGachaSkinGood 的真实语义、货币、UI 调用时机完全未知；BuyGPGoodRequest.enterTs 用途未知。【未验证】
4. 客户端对 422/400 两种错误信封的展示行为未知（可能导致报错弹窗或静默）。【未验证】
5. 参考实现的 data/shop 与 DN 一致，但 DN data/ 无 excel/；内容包是否已包含 CharacterTable/GachaTable/ItemTable/SkinTable/ShopClientTable 及其表名映射未在本任务取证。【未验证】
6. decompose 的转换比例（potentialMaterialConverter）与 GachaTable 版本相关；DN 若用新版本客户端需核对表版本。
7. buyFurniGood 的 costType 与 217 件 priceDia>0 商品的客户端展示是否一致（参考实现的 isCoin 规则可能与其列表端点不一致）。【推断】
8. 参考实现是否真的在 2.7.71 客户端上端到端跑通上述端点（其文档声称有回归用例，但多数是单元/路由层）——购买记录/发货路径未做真实客户端验证。【未验证】
9. buyFurniGroup 的 goods[].count 缺失时参考实现用 ?? 1，但 zod 必填使该分支对合法 JSON 不可达；客户端是否可能省略 count 未验证。
10. 日期/时区：Social 的 todaySocialShopId() 用进程本地时间（social.ts:32-36）；Rust 需明确时区（官方为 UTC+8 04:00 刷新），否则跨日边界 list/purchase 不一致。

## 7. 附录：静态表统计（data/shop，与参考实现逐字节同源）

| 文件 | 商品数 | 备注 |
|---|---|---|
| LowGoodList.json | 28 | 3 个 group，availCount 全 -1 |
| HighGoodList.json | 19 | 53 个 progress 分组；3 条进度商品 |
| ClassicGoodList.json | 3 | 8 个 progress 分组；1 条进度商品 |
| ExtraGoodList.json | 17 | availCount 6/-1/4 |
| EPGSGoodList.json | 48 | availCount 全 -1 |
| RepGoodList.json | 20 | availCount 460/12/345/4 |
| LMTGSGoodList.json | 5 | 全 LMTGS_COIN_2301（300/75） |
| SocialGoodList.json | 10 | 参考实现不用于售卖（仅 charPurchase/costSocialPoint 基座） |
| CashGoodList.json | 6 | CS_1_r1..CS_6_r1；首充 doubleCount |
| FurniGoodList.json | 294 / 15 组 | 217 件 priceDia>0；count -1/1 |
| SkinGoodList.json | 159 | 全 18 源石、currencyUnit=DIAMOND、isRedeem=0 |
| GPGoodList.json | oneTimeGP 4；weekly/monthly 各 4 包 | monthlySub/levelGP/chooseGroup 空 |
| credit-shop-rows.json | 7 行 × 4 条目 | Social 候选取样池 |

> 说明：以上为 2026-11-07 本机读取 DN data/shop 的结果；文件名/SHA1 与参考实现 data/shop 相同（13/13）。【统计】
