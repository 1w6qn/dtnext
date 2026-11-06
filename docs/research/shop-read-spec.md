# 商店（shop）只读端点与内容契约调研

> 面向 DoctorateNext（Rust 高性能明日方舟私服）的契约设计输入。基线：参考实现 `D:/develop/DoctorateTs/app/game/modules/shop/`（TypeScript）与客户端反编译树 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/`（Cpp2Il，2.7.71）。
> 证据分级：【读码】直接读源码/反编译类字段；【文档】代码注释或数据文件；【推断】由字段组合推出；【未验证】未运行客户端、未抓包。

## 0. 结论先行

1. 16 个只读/状态端点（13 列表 + getGoodPurchaseState + getCashGoodPurchaseResult + checkForbidden）与 2 个购买预告端点全部为 `POST /shop/*`，与客户端 `ServiceCode.cs` 常量逐一核对一致（含 `CHECK_FORBIDDEN = "/shop/checkForbidden"` 带前导斜杠）。【读码】
2. 列表类请求体几乎全是空对象 `{}`；仅 `getSkinGoodList` 携带 `{charIdList: string[]}`、`getGoodPurchaseState` 携带 `{goodIdMap: ShopPurchaseState}`（7 个固定桶）。【读码】
3. 列表响应统一形态 = `{<列表字段...>, ...player.delta}`；字段集合以 CS 反序列化类为准，参考实现多处缺字段（详见 R2–R7），客户端可能得到 null 列表。
4. CS 契约里 `getGoodPurchaseState` 的 `result` 是**扁平** `Dictionary<string,int>`（goodId→1/-1），不是按商店嵌套；storeId 由请求 `goodIdMap` 的桶名决定，而不是由 goodId 前缀决定。
5. `checkForbidden` 的真实响应类是 `PlayerCheckForbiddenResult {gacha: string[], shop: string[]}`，参考实现返回 `{forbidden, reason}` 字段名完全对不上，属高风险契约错误。
6. 商品静态售卖数据**不在** `shop_client_table` 里，而在 `data/shop/*.json`（内容包外置的 13 份表）；`shop_client_table` 只有 14 个展示/解锁/礼包元数据容器。
7. 真实存档 `data/user/databases/1.json` 的 `shop` 有 10 个键：`LS/HS/ES/CASH/GP/FURNI/SOCIAL/EPGS/REP/CLASSIC`；限购状态在 `info[{id,count}]`，`HS/CLASSIC` 另有 `progressInfo` 阶梯进度，`SOCIAL` 另有 `charPurchase/costSocialPoint`。
8. 价格/限购/活动窗口/等级门槛全部可由「静态表 + 当期池/日期 + 存档已购」纯函数推导；参考实现把规则散落在 5 个 logic 文件里，Rust 侧应抽成统一 policy 层。
9. 参考实现中 `data/shop/*.json` 含明显本地夹具值（如 `count=999999999`、礼包名「全角色」），只能信形状、不能信数值；真实定价/限购需以官方内容包或抓包为准。
10. 未跑客户端、未抓包：所有响应字段名来自 C# 反编译类字段（Cpp2Il 已把属性体剥离）与参考实现读码，序列化大小写（camelCase 与否）尚未实测确认。

## 1. 范围与证据基线

### 1.1 已读参考实现（`D:/develop/DoctorateTs/app/game/modules/shop/`）

- `routes.ts`（809 行）：19 个只读端点 + 购买端点注册、`validateBody`、`ShopError` 映射。
- `models.ts`（309 行）：请求/响应 TS 类型。
- `shop.schema.ts`（120 行）：zod 校验（决定字段是否被 strip）。
- `shop-lists.ts`（219 行）：列表视图拼装、`buildGoodPurchaseState`。
- `logic.ts`（499 行）：`ShopManager` 薄委派、构造期加载与事件注册。
- `logic/low-high.ts`（578 行）、`logic/fes.ts`（447 行）、`logic/misc.ts`（616 行）、`logic/social.ts`（372 行）：各商店规则。
- `public.ts`（47 行）：接口卡片（含四条主商店的记账/刷新口径）。`errors.ts`、`trigger.ts`：ShopError 与事件注册。

### 1.2 已读客户端类（`reference/arknights-2.7.71-csharp/Assembly-CSharp/`）

- 请求：`Torappu/Get*GoodListRequest.cs`、`GetGoodPurchaseStateRequest.cs`、`ShopPurchaseState.cs`、`VoucherSkinGetGoodListRequest.cs`、`PlayerSyncParam.cs`、`Buy*Request.cs`（`BuyFurnGroupRequest`、`BuyGpGoodWithTicketRequest` 等）。
- 响应：`Torappu/Get*GoodListResponse.cs`、`GetGoodPurchaseStateResponse.cs`、`GetSocialGoodListResponse.cs`、`BuildingGetFurnitureGoodListResponse.cs`、`VoucherSkinGetGoodListResponse.cs`、`PlayerCheckForbiddenResult.cs`。
- 商品模型：`QCObject.cs`、`ExtraQCObject.cs`、`LMTGSGood.cs`、`EPGSGood.cs`、`REPGood.cs`、`CashShopObject.cs`、`SocialShopData.cs`、`LowGoodGroupUnlock.cs`。
- 路由常量：`Torappu.Network/ServiceCode.cs`；服务发送点：`Torappu.UI.Shop/ShopGetServiceCenter.cs`。

### 1.3 已读数据/存档

- `data/shop/*.json`：LowGoodList、HighGoodList、ClassicGoodList、EPGSGoodList、ExtraGoodList、LMTGSGoodList、RepGoodList、SkinGoodList、CashGoodList、SocialGoodList、GPGoodList、FurniGoodList、AllProductList、templateShop、credit-shop-rows。
- `data/excel/shop_client_table.json`（14 容器）。
- `data/user/databases/1.json`（扁平 playerdata，取 `shop` 键）。

### 1.4 缺口

- 未运行客户端/服务端，未抓官方包；响应字段的 JSON 大小写、缺字段时客户端行为（null 容忍度）均未实测。
- Cpp2Il 反编译树丢失了方法体与 Lua hotfix，`goodIdMap` 各桶如何被填充、`result` 的 1/-1 消费点只能靠参考实现注释佐证。

## 2. 端点总表

| # | 端点（POST） | wire 请求（必填） | 响应基类 + 关键字段 | 参考实现字段完整度 |
|---|---|---|---|---|
| 1 | `/shop/getLowGoodList` | `{}` | `GetLowGoodListResponse`: goodList[N], groups[], groupsInfo[], shopEndTime, newFlag[], type | 缺 groupsInfo/shopEndTime/type/newFlag |
| 2 | `/shop/getHighGoodList` | `{}` | `GetHighGoodListResponse`: goodList[N], progressGoodList{}, newFlag[] | 缺 newFlag（推断） |
| 3 | `/shop/getClassicGoodList` | `{}` | 同 High | 缺 newFlag |
| 4 | `/shop/getExtraGoodList` | `{}` | `GetExtraGoodListResponse`: goodList[N], lastClick, newFlag[] | 缺 lastClick/newFlag |
| 5 | `/shop/getLMTGSGoodList` | `{}` | `GetLMTGSGoodListResponse`: goodList[N], newFlag[] | 完整（newFlag 置 []） |
| 6 | `/shop/getEPGSGoodList` | `{}` | `GetEPGSGoodListResponse`: goodList[N], newFlag[] | 缺 newFlag |
| 7 | `/shop/getREPGoodList` | `{}` | `GetREPGoodListResponse`: goodList[N], newFlag[] | 完整（数据内有 newFlag） |
| 8 | `/shop/getSkinGoodList` | `{charIdList?: string[]}` | `GetSkinGoodListResponse`: goodList[N], gachaGoodList[N] | 缺 gachaGoodList；忽略 charIdList |
| 9 | `/shop/getCashGoodList` | `{}` | `GetCashGoodListResponse`: goodList[N] | 完整 |
| 10 | `/shop/getGPGoodList` | `{}` | `GetGPGoodListResponse`: 8 个容器字段 | 缺 condtionTriggerGroup/conditionChooseGroup |
| 11 | `/shop/getFurniGoodList` | `{}` | `BuildingGetFurnitureGoodListResponse`: goods[N], groups[N] | 缺 Group.imageList |
| 12 | `/shop/getSocialGoodList` | `{}` | `GetSocialGoodListResponse`: goodList, charPurchase, costSocialPoint, creditGroup | 完整 |
| 13 | `/shop/getGoodPurchaseState` | `{goodIdMap: ShopPurchaseState}` | `GetGoodPurchaseStateResponse`: result{goodId:int} | 契约正确（1/-1） |
| 14 | `/shop/getCashGoodPurchaseResult` | `{}`（无 CS 请求类） | 响应类未定位 | 占位实现 {result:{info}} |
| 15 | `/shop/getVoucherSkinGoodList` | `{}` | `VoucherSkinGetGoodListResponse`: goodList[N] | 过滤 isRedeem + 表内存在 |
| 16 | `/shop/checkForbidden` | `PlayerSyncParam {}` | `PlayerCheckForbiddenResult`: gacha[], shop[] | **形状错误** {forbidden,reason} |
| 17 | `/shop/buyFurniGroup`（预告） | `{groupId, goods:[{id,count}], costType}` | 购买响应 | schema 丢 costType |
| 18 | `/shop/buyGPGoodWithTicket`（预告） | `{goodId, ticketId}` | 购买响应 | 完整（routes.ts:840） |
| 19 | `/shop/buyGoodWithTicket`（对照） | `{goodId, ticketId}` | 购买响应 | 自有凭证、无价格档校验 |

## 3. 逐端点 wire 契约

### 3.1 getLowGoodList（低级商店 / 资质凭证区 LS）

- 请求：`POST /shop/getLowGoodList`，body `{}`；路由 `validateBody(emptyRequestSchema)`。【读码】
- 响应（CS `GetLowGoodListResponse : PlayerDeltaResponse`）：`goodList: QCObject[]`、`groups: string[]`、`groupsInfo: LowGoodGroupUnlock[]`（`{groupId:string, lggThreshold:int}`）、`shopEndTime: long`、`newFlag: string[]`、`type: int`，外加 `player.delta`。【读码】
- 参考实现：`getLowGoodListView(player)` 在 `LS.curShopId !== todayLowShopId()` 时先 `monthlyRefresh()`（写操作），随后直接返回内容包 `excel.ShopTable.lowGoodList`（形状 `{groups, goodList}`）+ delta。【读码】
- 空/失败：无 LS 存档也要能返回（视图按静态表）；数据缺失时 `curShopId` 回退日期公式，不 500。【读码】
- 缺口：`groupsInfo/shopEndTime/type/newFlag` 参考实现未下发（R2）。

### 3.2 getHighGoodList（高级凭证区 HS）

- 请求 `{}`。响应：`goodList: QCObject[]`、`progressGoodList: {[progressGoodId]: QCProgressGoodItem[]}`、`newFlag: string[]`。【读码】
- 参考实现 `buildHighGoodList()` = 自动干员商品（当期标准池 `HS_<poolId>_<seq>`，5★180/4★45 张高级凭证）+ 中坚甄选券（`HS_FESPICK*`）+ 静态 `HighGoodList.json`（按 goodId 去重，未过期或顺移窗口）。【读码】
- 空/失败：无当期池 → 仅静态；未知商品购买返回 `[]` 不 500。

### 3.3 getClassicGoodList（通用凭证区 KS）

- 请求 `{}`；响应字段同 High。参考实现 = 自动干员商品（`KS_<poolId>_<seq>`，5★2000/4★500 蓝票）+ 中坚甄选券 + 静态 `ClassicGoodList.json`。【读码】
- 中坚干员池取 `/^(CLASSIC|FESCLASSIC)$/` 的当前池；甄选券池取 `gachaRuleType === "FESCLASSIC"`。【读码】

### 3.4 getExtraGoodList（采购凭证区 ES）

- 请求 `{}`。响应：`goodList: ExtraQCObject[]`、`lastClick: long`、`newFlag: string[]`。【读码】
- 参考实现：`ES.curShopId !== todayExtraShopId()` 时先 `refreshExtraShop()`，返回静态表并把过期 `goodEndTime` 顺移（`_keepStaticGoodsOpen`）。【读码】
- 缺口：响应未带 `lastClick`（存档 `ES.lastClick` 存在）与 `newFlag`（R3）。

### 3.5 getLMTGSGoodList（限定寻访数据契约商店）

- 请求 `{}`。响应：`goodList: LMTGSGood[]`（`{goodId,startTime,endTime,availCount,item,price:ItemBundle,sortId}`）、`newFlag: string[]`。【读码】
- 参考实现 = 自动（当期 LIMITED 池：UP 6★300、新 5★75、历史限定 6★最多 4 个各 300，`goodId=<poolId>_<seq>`，price.id=`<pool.lMTGSID>`）+ 静态表中以当前 poolId 开头的商品（按 goodId 去重），`newFlag:[]`。【读码】
- 空/失败：无 LIMITED 池 → 自动为空，仅静态按空过滤；未知商品不 500。

### 3.6 getEPGSGoodList（联合行动 EPGS）

- 请求 `{}`；响应 `goodList: EPGSGood[]`（`{goodId,startTime,endTime,availCount,item,price:int,sortId}`）、`newFlag:[]`。【读码】
- 参考实现静态直投 `EPGSGoodList.json`（48 条，货币 `EPGS_COIN`）。【读码】

### 3.7 getREPGoodList（情报凭证区 REP）

- 请求 `{}`；响应 `goodList: REPGood[]`、`newFlag:[]`。参考实现把每条 `availCount` 抬到 `max(静态, 已购)`，避免客户端 `RemainCount = availCount - 已购` 为负；货币 `REP_COIN`。【读码】

### 3.8 getSkinGoodList（皮肤商店）

- 请求：`{charIdList: string[]}`（CS `GetSkinGoodListRequest.charIdList`，可为空数组；`ShopGetServiceCenter.cs:794-796` 构造后发送）。参考实现 schema 为 `emptyRequestSchema`，zod 默认 strip 未知键，因此 `charIdList` 被忽略、不报错。【读码】
- 响应：`goodList: ShopSkinItemViewModel[]`、`gachaGoodList: ShopBlindboxItemViewModel[]`，外加 delta。【读码】
- 参考实现：`config.shop.skinSellAll=true` 时按 `SkinTable.charSkins` 动态补全所有 `isBuySkin` 为 `SS_<skinId>` 商品（价默认 18 源石），静态同名优先，并按 `charSkins` 存在性过滤、重排 `slotId`；否则直投 `SkinGoodList.json`（159 条）。【读码】
- 缺口：未下发 `gachaGoodList`；未按 `charIdList` 过滤（客户端传空数组时可能无所谓，非空时是否过滤未验证）（R5）。

### 3.9 getCashGoodList（现金商店）

- 请求 `{}`；响应 `goodList: CashShopObject[]`（`{goodId,slotId,price,doubleCount,diamondNum,plusNum,desc}`）。【读码】
- 参考实现静态直投 `CashGoodList.json`（6 条 `CS_<n>_r<版本>`）；购买 `buyCashGood` 接受基础 id 与版本化 id，但记账用去版本号的规范 id。【读码】

### 3.10 getGPGoodList（礼包商店）

- 请求 `{}`；响应 8 字段：`weeklyGroup`、`monthlyGroup`（`PeriodicityGroup{groupId,startDateTime,endDateTime,packages}`）、`monthlySub`、`levelGP`、`oneTimeGP`、`chooseGroup`、`condtionTriggerGroup`、`conditionChooseGroup`（后两者数据缺失时为空数组）。【读码】
- 参考实现直投 `GPGoodList.json`，但该数据只有前 6 个键（且 `monthlySub/levelGP/chooseGroup` 为空数组），后两个字段未补。（R4）
- 商品 `goodId` 约定 `GP_<goodType>_<seq>`，`goodType ∈ {gW,gM,Once,NpOne,Lv,Ms}`，分别对应周/月/一次性/自选/等级/月卡分档。【文档】

### 3.11 getFurniGoodList（家具商店）

- 请求 `{}`；响应 `goods: Good[]`、`groups: Group[]`（Group 含 `goodList/eventGoodList/imageList`）。【读码】
- 参考实现直投 `FurniGoodList.json`：`goods` 294 条、`groups` 15 条；无 `imageList`（R6）。CS 的 `Good` 有 `begin/end`，数据只有 `end`（begin 缺省 0）。

### 3.12 getSocialGoodList（信用商店）

- 请求 `{}`；响应 `goodList: SocialShopData[]`、`charPurchase: {charId:int}`、`costSocialPoint: int`、`creditGroup: string`、delta。【读码】
- 参考实现：跨天先 `refreshSocialShop()`（清 SOCIAL.info，更新 `curShopId`），再 `buildSocialGoodList()`：干员合同占第 1 栏（`<prefix>_T1_<charId>`，价按 unlockNum 档 100–300，availCount=`6-已购`），其余 9/10 个常规商品按当天日期种子抽取，`goodId=<prefix>_T2_goods_<i>_<i>`，每个 `availCount=1`，折扣 0.5/0.75，低概率 0.95/0.99。【读码】
- `costSocialPoint`/`creditGroup` 缺一不可：客户端干员解锁弹窗依赖（models 注释）。【文档】

### 3.13 getGoodPurchaseState（批量购买状态）

- 请求：`{goodIdMap: ShopPurchaseState}`；`ShopPurchaseState` 是 7 个 `List<string>` 字段，`[JsonProperty]` 分别为 `LS/HS/ES/CASH/GP/SOCIAL/CLASSIC`；空桶序列化为 `[]`（客户端总会带齐 7 键）。【读码】
- 响应：`{result: {[goodId]: int}, ...delta}`；`int` 为 1（可购买）/ -1（已购买或已限购，参考实现注释）。【读码+推断】
- 判定见 §8。空/失败：`goodIdMap` 缺省或某桶非数组 → 跳过，`result` 为空对象；不会 500。

### 3.14 getCashGoodPurchaseResult（现金购买结果）

- 请求 `{}`（CS 只有 `ServiceCode.SHOP_GET_CASH_PURCHASE_RESULT = "shop/getCashGoodPurchaseResult"`，未找到请求类/响应类；客户端可能在支付回调后查询）。【读码】
- 参考实现占位：返回 `{result: {info: [{id, count}]}, ...delta}`（读 CASH.info）。【读码】
- 真实响应模型未定位（R10/未验证）：不能确认客户端期待 `result` 还是 `receiveCashGoodResult`（`ShopCashGoodPurchaseResponse` 有 `receiveCashGoodResult: Good[]`，但那是 buyCashGood 的响应类）。

### 3.15 getVoucherSkinGoodList（凭证皮肤列表）

- 请求 `{}`（`VoucherSkinGetGoodListRequest` 无字段）；响应 `goodList: ShopSkinItemViewModel[]`。【读码】
- 参考实现：`SkinGoodList.json` 中 `isRedeem === true` 且皮肤表存在的条目；当前数据无 `isRedeem` 商品 → 实际返回空列表（占位语义）。（R11）

### 3.16 checkForbidden（禁止状态）

- 请求：同步参数 `PlayerSyncParam`（空类）；响应：`PlayerCheckForbiddenResult : PlayerSyncResult {gacha: string[], shop: string[]}`，由 `UISyncDataUtil.CheckForbiddenSyncItem` 填入 `PlayerSyncStatusViewModel.forbiddenResult`（`moduleMask=CHECK_FORBIDDEN`，高频同步）。【读码】
- 参考实现：`{forbidden:false, reason:""}`（`logic/misc.ts:709-714`），字段与 CS 完全不符 → 客户端反序列化后 `gacha/shop` 为 null（R1）。
- 用途见 §9。空/失败：正常账号应返回两个空数组，不抛异常。

### 3.17 购买类请求形状预告

- `buyFurniGroup`（`POST /shop/buyFurniGroup`，routes.ts:652）：CS `BuyFurnGroupRequest {groupId: string, goods: [{id: string, count: int}], costType: "COIN_FURN"|"DIAMOND"}`（`StringEnumConverter`，JSON 为字符串枚举）。参考实现 schema 只声明 `{groupId?, goods?}`，`costType` 被 strip，结算固定走家具币分支。【读码】
- `buyGPGoodWithTicket`（routes.ts:840）：`{goodId: string, ticketId: string}` 均必填；CS `BuyGpGoodWithTicketRequest {goodId, ticketId}`。服务端须校验 `ticketId` 是 `GIFTPACKAGE_TKT` 且券 `usage` 文案中的 `￥N` 与礼包 `price` 相等，再校验限购、核销、发货。【读码】
- 对照 `buyGoodWithTicket`（routes.ts:725）：同为 `{goodId,ticketId}`，但券是自有 `VOUCHER_*`，无价格档校验，路由传 `consumeTicket:true`。【读码】
- 购买响应统一：缺参/业务失败 `200 {result:1, items:[], ...delta}`；成功 `{result:0, items:[...], ...delta}`；未知异常 500。`buySkinGood/useVoucherSkin` 成功只回 delta。【读码】

## 4. shop_client_table 容器全字段

文件：`data/excel/shop_client_table.json`（客户端 `ShopClientData` 常量表）。14 个容器（编号为读取顺序）：【读码/文档】

1. `recommendList`：array[1195]。元素 `{tagId, displayType(如 "block_1"), tagName, itemTag, orderNum, startDatetime, endDatetime, groupList[{recommendGroup:int[], dataList[{imgId, slotIndex, cmd, param1, param2, skinId, islocked}]}], tagWord{id, text}, templateType, templateParam{normalGiftParam, normalSkinParam, normalFurnParam, returnSkinParam}}`。推荐页/轮播标签配置。
2. `creditUnlockGroup`：obj{2}（`creditGroup1/creditGroup2`）。每组 `{id, index, startDateTime, charDict:[{sortId, unlockNum, charId}]}`，`unlockNum` 是累计信用消费门槛。
3. `shopKeeperData`：obj{2}，`welcomeWords:[{id,text}]`、`clickWords:[{id,text}]`，商店看板娘文案。
4. `carousels`：array[723]。元素 `{items:[{spriteId, startTime, endTime, cmd, param1, skinId, furniId}]}`，首页轮播（cmd 如 `SKINSHOP`）。
5. `chooseShopRelations`：array[9]。`{goodId, optionList: string[]}`，自选礼包 option → 子商品关系。
6. `chooseOptionToGoodDict`：obj{27}，optionId→goodId（键可能首字母小写，如 `gP_NpOne_1_...`）。
7. `shopUnlockDict`：obj{880}，goodId→null，锁定/解锁白名单。
8. `extraQCShopRule`：array[3] 富文本字符串，采购凭证商店规则说明（含 `<color>` 标签）。
9. `repQCShopRule`：array[2] 富文本字符串，情报凭证区规则说明。
10. `shopGPDataDict`：obj{880}，goodId→`{goodId, giftPackageId, displayName, condTrigPackageType:int}`，礼包展示元数据。
11. `tabDisplayData`：obj{183}，键为 tabId（大小写混用 `Tab_/tab_`）→`{tabId, tabName, tabType, recomDisplayNum, tabPicId, tabPicOnColor, tabPicOffColor, sortId, tabStartTime, tabEndTime, markerPicId}`；`tabType` 如 `MONTH_CARD`。
12. `shopMonthlySubGoodId`：string，当前值 `"GP_mCard_1"`（月卡礼包 goodId）。
13. `limitedShopSchedule`：array[27]，`{gachaPoolId, lMTGSId, iconColor, iconBackColor, storeTextColor, startTime, endTime}`，限定商店档期与配色；`lMTGSId` 形如 `LMTGS_COIN_903`。
14. `overlaySchedule`：array[0]（当前内容包为空，未展开；推断为商店页覆盖层档期）。

要点：`shop_client_table` **不含**任何实际可售商品的价格/限购；它只承载展示、解锁、自选关系、礼包元数据、轮播与档期。商品数据见 §5。

## 5. 静态售卖数据（`data/shop/*.json`）

这些文件在参考实现中由 `excel.ShopTable.*` 直接读出，属于「内容包外置表」，不是 `shop_client_table`。Rust 侧应把它们纳入内容包版本化（见 task-12 内容包设计）。【读码】

| 文件 | 顶层字段 | 规模/样本 |
|---|---|---|
| LowGoodList.json | `{groups: string[], goodList: QCObject[]}` | 3 组 / 28 商品；样本 `LS_lggShdShopnumber19_1`，价 240 资质凭证，item `7003` |
| HighGoodList.json | `{goodList, progressGoodList}` | 19 / 53 进度键；样本 `HS_1111` 6★，价 180；progress 每档 `{order,price,displayName,item}` |
| ClassicGoodList.json | `{goodList, progressGoodList, newFlag}` | 3 / 8 进度键；样本 `KS_1008` 5★，价 2000 蓝票；progress 4 档 100/180/400/700 |
| EPGSGoodList.json | `{goodList}` | 48；`EPGSGood{goodId,startTime,endTime,availCount,item,price,sortId}` |
| ExtraGoodList.json | `{goodList}` | 17；`ExtraQCObject`，样本 `ES_xShdShopnumber2_1` |
| LMTGSGoodList.json | `{goodList}` | 5；`LMTGSGood`，样本 `LIMITED_23_0_1_1` |
| RepGoodList.json | `{goodList, newFlag}` | 20 |
| SkinGoodList.json | `{goodList}` | 159；`{charId,skinName,discount,skinId,goodId,originPrice,endDateTime,desc1,desc2,startDateTime,price,slotId,currencyUnit}` |
| CashGoodList.json | `{goodList}` | 6；`CS_<n>_r<rev>` |
| SocialGoodList.json | `{goodList, charPurchase, costSocialPoint, creditGroup}` | 10；基座干员购买记录 + 累计消费 + 阵营 |
| GPGoodList.json | `{weeklyGroup, monthlyGroup, monthlySub, levelGP, oneTimeGP, chooseGroup}` | 周/月各 4 包；`oneTimeGP` 4 条；另 3 容器为 0 条 |
| FurniGoodList.json | `{goods, groups}` | 294 / 15；`goods` 有 `priceCoin/priceDia/discount/end/count` |
| AllProductList.json | `{productList}` | 386；充值商品 `{store_id,app_id,channel_id,world_id,product_id,price,platform,...}`，与商店端点的现金商品不是同一套 |
| templateShop.json | 35+ 活动模板键 | 活动商店模板（本轮未展开） |
| credit-shop-rows.json | `{rows: CreditShopRowEntry[][]}` | 7 行候选池，每行 `{id,count,originPrice,allow95?,allow99?}` |

注意：本仓数据是**本地夹具**，含明显改动（`GP_Once_1` 发全角色、部分 `count: 999999999`、礼包名「全角色（动画有点长…）」）。形状可参考，数值不可当官服。【文档/推断】

## 6. 真实存档 `shop` 实测形状

`data/user/databases/1.json` 是**扁平 playerdata**（顶层直接是玩家字段，没有 `user` 包裹）；`shop` 有 10 键：【读码】

| 键 | 实测形状 | 说明 |
|---|---|---|
| `LS` | `{curShopId:"lggShdShopnumber69", curGroupId:"lggShdShopnumber69_Group_2", info:[{id:"LS_lggShdShopnumber69_3",count:6},...]}` | 低级商店，`info` 记录已购 |
| `HS` | `{curShopId:"", info:[...], progressInfo:{AAA32:{count:1,order:5},...}}` | 高级商店，`progressInfo` 为阶梯进度（19 个 key） |
| `ES` | `{curShopId:"xShdShopnumber2", info:[...], lastClick:1737533025}` | 额外商店，`lastClick` 供响应 |
| `CASH` | `{info:[]}` | 现金购买记录（规范 id） |
| `GP` | `{oneTime:{info:[]}, level:{info:[{id:"GP_freeL_5",count:1},...]}, weekly:{curGroupId:"gW_309",info:[]}, monthly:{curGroupId:"gM_74",info:[]}, choose:{info:[]}}` | 礼包限购分档；`level.info` 26 条 |
| `FURNI` | `{info:[{id:"s1_01_1",count:1},...], groupInfo:{cafe_2020:2,...}}` | 家具已购 + 套组购买次数 |
| `SOCIAL` | `{curShopId:"SOCIAL20250124", info:[...], charPurchase:{char_198_blackd:6,...}, costSocialPoint}` | 信用商店；`charPurchase` 为干员信物计数 |
| `EPGS` | `{info:[{id:"good_EPGS_28",count:3},...]}` | 联合行动 |
| `REP` | `{info:[{id:"good_REP_1",count:600},...]}` | 情报凭证 |
| `CLASSIC` | `{info:[...], progressInfo:{AAA3:{count,order},...}}` | 通用凭证；进度键 5 个 |

共性：非 GP 商店的限购钥匙一律在 `shop.<key>.info: [{id: goodId, count: 已购次数}]`；`count` 可超过静态 `availCount`（老存档），列表需按 §7.2 抬升。SKIN/LMTGS 键在购买前不存在，写入前必须兜底创建。【读码/推断】

## 7. 响应字段推导规则

### 7.1 sortId / 排序

- Low：静态 `slotId`；分组由 `groups` 提供。【读码】
- High/Classic：自动干员商品在前（`number = seq`），其次甄选券，最后静态商品；客户端主要按 `priority`/`number` 排。【读码】
- LMTGS/EPGS/REP：`sortId` = 表内顺序（自动限定商品 `sortId = seq`）。【读码】
- Skin：`slotId = i+1` 按过滤后顺序重排。【读码】
- Social：按折扣从高到低排序（同折扣保持生成序）。【读码】

### 7.2 remain / 已购（限购显示）

- 公式：`remain = availCount - bought`（客户端 `RemainCount`）；`availCount <= 0`（含 -1）表示不限购，客户端渲染为无限。【文档】
- `bought` 来自 `shop.<key>.info[id].count`（GP 分档：`shop.GP.<sub>.info`）。【读码】
- REP 特殊：返回前把 `availCount` 抬到 `max(静态, bought)`，避免老存档负数；购买仍按静态 `availCount` 拦截。【读码】
- Social：常规商品 `availCount=1`（每日 1 次），干员合同 `availCount=6-bought`。【读码】

### 7.3 price / currency（币种映射）

| 商店 | 服务端扣费物品 | `_held` 来源 |
|---|---|---|
| LS | `4005` 资质凭证 | `status.lggShard` |
| HS | `4004` 高级凭证 | `status.hggShard` |
| ES | `4006` 采购凭证 | `inventory` |
| CLASSIC | `classic_normal_ticket`（蓝票 CLASSIC_SHD） | `status.classicShard` |
| EPGS | `EPGS_COIN` | `inventory` |
| REP | `REP_COIN` | `inventory` |
| LMTGS | `good.price.id`（`LMTGS_COIN_<poolId>` 按池） | `inventory` |
| FURNI | `3401` 家具币（有源石价且 costType 非家具币时 `4002`） | `inventory`/status |
| SKIN | `4002` 源石 | `status.androidDiamond` |
| CASH | 直接发钻石（不接支付） | — |
| SOCIAL | `socialPoint` 信用 | `status.socialPoint` |

### 7.4 折扣

- 静态表 `discount` 直接透传（Low/High/Classic/Extra/Skin/Social 基座）。【读码】
- 参考实现**不按折扣重算服务端价格**（价格取表价），客户端展示折扣；Rust 侧应把「应付价」定义为表价（progress 商品按档位价），折扣只影响展示。【推断】
- Social 是唯一服务端动态折扣：0.5/0.75 常规，0.95/0.99 仅 `allow95/allow99` 候选且最多 1 个。【读码】

### 7.5 限购

- 静态 `availCount <= 0` = 不限；`> 0` = 总限购次数。【读码】
- 校验：`bought + count > availCount` → `ShopError`（路由回 `result:1`，无副作用）。【读码】
- 特殊：`HS.progressInfo`（阶梯）与 `CLASSIC.progressInfo` 不走 availCount 而是 order 推进；`GP` 按分档 info 计数；`SOCIAL` 每日重置。【读码】

### 7.6 活动窗口

- High/Classic/LMTGS/EPGS/REP/Extra 的 `goodStartTime/goodEndTime`（Extra 为 `goodEndTime`）透传。【读码】
- 参考实现注释：客户端限时窗口按 `goodStartTime + 14 天` 计算；只改 `goodEndTime` 仍显示负数，因此过期静态商品把 `start=now-60, end=now+90d` 一起顺移（`_keepStaticGoodsOpen`）。【文档】
- 自动商品窗口 = 当期卡池 `openTime/endTime`；池已结束但商品仍要展示时 `end=now+90d`。【读码】
- Social：按「天」轮换（`SOCIAL<YYYYMMDD>` 前缀 + 确定性种子），无 start/end 字段。【读码】

### 7.7 等级 / 解锁门槛

- Low：`groupsInfo[{groupId, lggThreshold}]` 表示分组解锁门槛；参考实现未下发（R2）。【读码】
- Social 干员：`creditUnlockGroup.<group>.charDict[{sortId, unlockNum, charId}]`，`unlockNum` 为累计信用消费门槛，决定干员合同价格档（100→300）与解锁顺序。【读码】
- GP：`levelGP` 为等级礼包；`shopUnlockDict` 控制商品可见/解锁；`tabDisplayData` 控制页签开放时间。【读码/推断】

### 7.8 社交阵营（creditGroup / costSocialPoint）

- `creditGroup`：`charPurchase` 中出现任一 `creditGroup2` 干员 → `"creditGroup2"`，否则 `"creditGroup1"`。【读码】
- `costSocialPoint`：优先玩家存档 `SOCIAL.costSocialPoint`；否则按已购信物在该干员 `charDict` 中命中档位的 `unlockNum` 取最大值。【读码】
- `charPurchase` = 静态基座 `SocialGoodList.json.charPurchase` 与玩家存档 `SOCIAL.charPurchase` 合并，玩家优先。【读码】

### 7.9 商品来源汇总

- 纯静态：Cash、EPGS、REP、Furni、GP、Social 基座、Skin（非 skinSellAll）。
- 静态 + 自动：High、Classic、LMTGS、Extra（窗口顺移）、Skin（skinSellAll 动态补全）。
- 纯动态：Social 当日商品、High/Classic 干员商品、LMTGS 限定商品、中坚甄选券。
- 自动生成必须**确定性**（同一天/同一池多次请求一致），客户端按列表返回的 goodId 回传购买。【文档】

## 8. getGoodPurchaseState 的 storeId 判定

- CS 请求类型 `ShopPurchaseState` 固定 7 个字段（`[JsonProperty]`）：`LS`、`HS`、`ES`、`CASH`、`GP`、`SOCIAL`、`CLASSIC`；每个值是 `List<string>`（goodId 列表）。没有 `SKIN/EPGS/REP/LMTGS/FURNI` 桶。【读码】
- **storeId = goodIdMap 的桶名**，不是从 goodId 前缀解析。参考实现 `buildGoodPurchaseState(player, body)` 遍历 `Object.entries(body.goodIdMap)`，对每个 `[shopType, goodIds]`：`purchased = collectPurchased(shop[shopType])`，`result[goodId] = purchased.has(goodId) ? -1 : 1`。【读码】
- `collectPurchased` 兼容 `{info:[{id,count}]}` 与 `{subType:{info:[...]}}`（GP 嵌套分档），只收集 `id` 字符串，忽略 count。【读码】
- 客户端填充：`ShopRecommendStateBean.LoadGoodsForPurchaseState()`（方法体被 Cpp2Il 剥离）构造 `ShopPurchaseState`，`GetGoodListFromPurchaseState(purchaseState, target)` 按 `ShopRouteTarget` 返回对应桶（反编译仅看到 `giftShop` 分支，其余在 Lua hotfix）。【读码/未完全】
- 空/失败：桶缺失、值为非数组、某商店存档缺失 → 该桶跳过 → 对应 goodId 不返回；`result` 可为空对象，不报错。【读码】
- 语义：1 = 未购买、可继续购买；-1 = 已购买/已达限购（客户端据此置灰）。只覆盖「按 goodId 记 info」的 7 类商店；SKIN 等不走此接口。【推断】
- 安全：参考实现完全信任客户端传入的桶名，恶意客户端可把任意 key 与 goodId 配对探测购买状态；Rust 侧建议按 goodId 前缀/静态表重新定位 store，或对未知桶忽略并审计。【推断】

## 9. checkForbidden 的用途

- 路径常量：`ServiceCode.CHECK_FORBIDDEN = "/shop/checkForbidden"`（唯一带前导 `/` 的商店端点，其余为 `shop/...`）；参与玩家状态**同步**（`PlayerSyncModuleMask.CHECK_FORBIDDEN`，`TrySyncFrequency.HIGH`）。【读码】
- 请求：`PlayerSyncParam`（空类，JSON `{}`）；响应：`PlayerCheckForbiddenResult : PlayerSyncResult`，仅 `gacha: List<string>`、`shop: List<string>` 两个字段，填入 `PlayerSyncStatusViewModel.forbiddenResult`。【读码】
- 用途：服务端下发「禁止抽卡」「禁止商店消费」的名单/标记（风控、封禁、活动限制、未成年人限制等）；正常账号返回两个空数组，客户端不显示限制提示。玩家侧同步结果会被 `HoldResponseModel` 保留到下一次同步。【读码/推断】
- 参考实现返回 `{forbidden:false, reason:""}`：字段名不匹配，客户端拿到 `gacha/shop = null`；若 Lua 侧直接 `#list`/遍历会抛错，若做了 null 判断则等价于「未禁止」。这是 19 个端点中最可能直接影响登录/同步的契约错误（R1）。【读码+推断】

## 10. 对 Rust 高性能设计的启示

1. **契约以 CS 类为准，不用参考实现补齐**：用 19 个 Request/Response 类字段生成 serde 结构；响应必须包含类中所有字段（缺字段在 Unity Json.NET 中为 null，客户端不一定做 null 保护）。对 `checkForbidden`、`getLowGoodList`、`getExtraGoodList`、`getGPGoodList`、`getSkinGoodList` 尤其要先修正。
2. **数据分层**：`静态商品表`（内容包，版本化、mmap 零拷贝）→ `动态叠加器`（当期卡池/日期/存档）→ `响应视图`。视图生成必须是纯函数 `(content_version, clock, player_shop_state) -> View`，同一输入可重放。
3. **统一 policy 层**：把「限购、窗口（含 14 天规则）、币种、价格档、折扣、进度阶梯、每日/每月刷新」抽成策略表，按 store 类型注册；避免参考实现 5 个文件里重复的 `_assertAffordable/_assertAvail` 逻辑。
4. **状态模型**：`ShopState { stores: Map<StoreKey, StoreState> }`；`StoreState { cur_shop_id, info: Map<GoodId, Count>, progress: Map<ProgressId, {order,count}>, char_purchase, cost_social_point, last_click }`。GP 单独嵌套分档；`info` 用紧凑 HashMap 或 sorted vec（goodId 短、数量大时用 `BTreeMap`/索引）。
5. **无副作用读端点**：参考实现的列表端点在跨日/跨月时会写存档（刷新）。Rust 侧建议把「刷新」做成请求前置的幂等事务（或后台定时），列表端点纯读；否则并发请求会重复写、且读请求失败会污染状态。
6. **购买事务**：固定顺序 `count 校验 → 商品定位 → 余额 → 限购/进度 → 写 info → 扣费 → 发货`；任何一步失败零副作用；券类先校验再核销；对客户端可重复提交做幂等（goodId+count+请求 id）。
7. **性能**：列表生成 O(商品数)；按 `(content_version, date/pool_id, state_rev)` 缓存视图；Skin(159)/Furni(294)/GP(880)/shop_client_table(1195+723 条) 都是静态大表，启动期构建索引（goodId→指针、poolId→商品范围），请求期只做增量叠加。
8. **可观测性**：每次响应记录 store、goodId 数、动态商品数、存档 rev；对「客户端回传的 goodId 不在视图内」「availCount 负数」「未知 store 桶」打点。
9. **不要引入的**：参考实现的 `data/shop/*.json` 夹具数值、`buyCashGood` 直接发钻石的支付替身、`checkForbidden` 占位语义、`getCashGoodPurchaseResult` 占位 202 语义；这些只能作为形状参考。

## 11. 风险表

| 编号 | 风险 | 等级 | 依据 | 建议 |
|---|---|---|---|---|
| R1 | `checkForbidden` 响应形状错误（`{forbidden,reason}` vs `{gacha[],shop[]}`） | 高 | 【读码】misc.ts:709-714 vs PlayerCheckForbiddenResult.cs | 改为两空数组；确认同步包裹格式 |
| R2 | `getLowGoodList` 缺 `groupsInfo/shopEndTime/type/newFlag` | 高 | 【读码】GetLowGoodListResponse.cs vs routes/shop-lists | 响应补齐；`groupsInfo` 需从分组数据推导 |
| R3 | `getExtraGoodList` 缺 `lastClick/newFlag` | 中 | 【读码】GetExtraGoodListResponse.cs；存档有 ES.lastClick | 响应回填存档 lastClick；newFlag 置 [] |
| R4 | `getGPGoodList` 缺 `condtionTriggerGroup/conditionChooseGroup` | 中 | 【读码】GetGPGoodListResponse.cs；数据无这两个键 | 响应补空数组，避免 null |
| R5 | `getSkinGoodList` 缺 `gachaGoodList`；忽略请求 `charIdList` | 中高 | 【读码】GetSkinGoodListResponse.cs / ShopGetServiceCenter.cs:794-796 | 返回 gachaGoodList（可空数组）；按 charIdList 过滤或确认客户端不依赖 |
| R6 | `getFurniGoodList` 缺 `Group.imageList`（CS 类有） | 低中 | 【读码】BuildingGetFurnitureGoodListResponse.cs；数据无 imageList | 返回空数组占位 |
| R7 | High/Classic/EPGS/REP/LMTGS 缺 `newFlag`（部分数据有） | 低中 | 【读码】各 Response.cs | 统一返回 `[]` |
| R8 | `data/shop/*.json` 为本地夹具（999999999、全角色礼包），数值不可信 | 高（经济） | 【文档】实际文件内容 | Rust 内容包改用官方内容包；夹具仅作形状测试 |
| R9 | `buyFurniGroup` 的 `costType` 被 zod strip，结算固定走家具币 | 中 | 【读码】shop.schema.ts vs BuyFurnGroupRequest.cs | Rust 契约显式接收 `costType`（字符串枚举）并参与分支 |
| R10 | `getCashGoodPurchaseResult` 响应模型未定位（CS 无对应类） | 未验证 | 【未验证】仅 ServiceCode 常量 | 抓包确认后再定契约；先按占位返回 |
| R11 | `getVoucherSkinGoodList` 占位：数据无 `isRedeem` 商品 → 空列表 | 中 | 【读码】misc.ts:648-655 + SkinGoodList 数据 | 若客户端皮肤兑换页需要，补 isRedeem 数据 |
| R12 | 读端点内含写刷新（跨日/跨月/跨池），并发下重复写 | 中 | 【读码】shop-lists.ts / low-high / social | 刷新幂等 + 后台定时；读端点尽量纯读 |
| R13 | `getGoodPurchaseState` 完全信任客户端 store 桶 | 中（安全） | 【读码】shop-lists.ts buildGoodPurchaseState | 按 goodId 前缀/静态表重定位 store；未知桶忽略并审计 |
| R14 | 时间边界：Social 按本地时区「今天」，官方 04:00 重置；LS/HS 月刷新但 dailyRefresh 不清 LS | 中 | 【读码】social.ts:32-36、fes.ts:20-36 | 统一注入 04:00 时区/重置策略，不依赖进程本地时区 |
| R15 | 版本耦合：CS 2.7.71 vs 参考实现 2.7.81，字段可能随版本增删 | 中 | 【文档】两基线版本号 | 契约生成按客户端版本号分代；内容包带版本 |
| R16 | 自动商品/甄选券/GIFTPACKAGE 券在现网数据下分支走不到（数据空/无票） | 未验证 | 【读码】GPGoodList 空容器、reference tests | 用真实内容包+抓包补齐后再实现 |

## 12. 未验证清单

- 未运行客户端/服务端，未抓官方包：所有响应形状来自 C# 反编译字段与参考实现读码，JSON 键大小写（Newtonsoft 默认字段名；服务端若用 camelCase 可能不兼容）未实测。
- `getGoodPurchaseState` 的 1/-1 语义仅参考实现注释佐证；客户端 Lua hotfix（`DelegateBridge`）不可见，无法确认 0 是否另有含义。
- `checkForbidden` 是否被 skill/同步框架额外包裹（如 `{playerSyncResult:{...}}`）未验证；仅知 `PlayerCheckForbiddenResult : PlayerSyncResult`。
- `getCashGoodPurchaseResult` 的请求/响应类未定位；参考实现为占位。
- `GetSkinGoodListRequest.charIdList` 的过滤语义与 `gachaGoodList` 的消费点未验证。
- `shop.schema.ts` 对未知字段的 strip 行为依赖 zod 默认；Rust 侧若用 `deny_unknown_fields` 会与参考实现行为不同（客户端可能发送额外字段）。
- 存档 `1.json` 是本地测试存档（LS 仍为 `lggShdShopnumber69`，约 2025-01 数据），当前内容包 V079 的商店档期/池号与存档不一致时的刷新行为未复现。
- `data/user/databases/1.json` 的 `shop` 中未出现 `SKIN/LMTGS` 键；实际线上玩家购买后形状未验证。

---

_调研基线：DoctorateTs 参考实现 `app/game/modules/shop/`（TypeScript）与 `reference/arknights-2.7.71-csharp`（Cpp2Il 反编译）；数据来自 `data/shop/*.json`、`data/excel/shop_client_table.json`、`data/user/databases/1.json`。_