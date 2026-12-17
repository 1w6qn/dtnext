# 商店写端点客户端契约调研（18 个 buy/decompose/useVoucherSkin）

> 面向 DoctorateNext（Rust 高性能明日方舟私服）契约切片：把服务码覆盖从 shop 16/34 推到 34/34。
> 基线：客户端反编译树 `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/`（Cpp2Il，2.7.71）+ 实机官方 2.7.81 抓包记录 + DoctorateNext 契约工具链（`contracts/`、`tools/contract-gen/`）。
> 证据分级：【读码】直接读反编译类/字段/调用点；【文档】仓库注释或抓包记录；【统计】全树 grep 计数；【推断】由命名/常量/字段组合推出；【未验证】未跑客户端或方法体被抹无法静态确认。

## 0. 结论先行

1. **18/18 端点都能在客户端找到确切的请求类与响应类**，全部可以按客户端契约生成（`type_source: "client"`），**没有一条需要 `type_source: "internal"`**。【读码】
2. **响应 envelope 全部是 `delta`**（18 个响应类全部继承 `PlayerDeltaResponse`）；其中 `buySkinGood` / `useVoucherSkin` 的响应类**无自有字段**，是纯 delta 响应。【读码】
3. 请求体只有几种形状：8 个商店是 `{goodId:string, count:int}`；`buyCashGood {goodId}`；`buyFurniGood {goodId, buyCount:int, costType}`；`buyFurniGroup {groupId, goods:[{id,count}], costType}`；`buySkinGood {goodId, isSpecial, enterTs:long}`；`buyGPGood {goodId, enterTs:long}`；`buyGPGoodWithTicket {goodId, ticketId}`；`decompose* {charInstIdList:string[]}`；`useVoucherSkin {goodId, skinId, itemId, instId:int}`。【读码】
4. **`type-map.json` 现有 6 处错误/缺口**（`buyREPGood` 完全缺；`buyFurniGood`/`buyFurniGroup` 字段被抽成空；`buySkinGood` response=null 且 envelope=plain；`buyGachaSkinGood`/`useVoucherSkin` 两者皆 null）。原因分别是路径大小写、类名去词、客户端拼写错误与**类名语义错位**（见 §4）。contract-gen 对非 internal 端点 fail-closed，**不修这 6 处就无法登记这 18 条端点**。【读码】
5. **客户端对 `items` 元素是强类型 struct 解析**：`RewardItemModel.type` 必须是合法 `ItemType` 字符串、`count` 必须是数值；缺字段或 null 会抛 `InvalidCastException: Null object cannot be converted to a value type.`（真机日志）。成功响应要么给合法 items，要么省略整个 `items`，**不能给 `items:[null]` 或缺 count/type 的元素**。【读码+文档】
6. **`result` 不是本组端点的客户端契约字段**：客户端响应类里没有 `result`；实机 `buySkinGood` 成功响应甚至没有 `result`（只有 delta），带 `result` 时客户端按未知字段忽略。【文档】
7. **HTTP 200 是唯一被实机验证的成功状态**；失败语义客户端侧静态不可确认（方法体被抹），参考实现的 `200 + {result:1}` 是服务端自定义，不能指望客户端读 `result`。【读码+文档+未验证】
8. wire 上**没有 `ts` 字段**；`enterTs` 是客户端本地 unix 秒（时钟），服务端不得当业务时钟，也不应当作"已进入商店"的权威依据。【读码】
9. **版本漂移是真实风险**：反编译类 `isSpecial:bool`，2.7.81 实机发送 `"isSpecial":0`；Rust 解码必须 bool / 0|1 双兼容，响应侧不要回显该字段。【文档】
10. 参考实现缺 `buyGachaSkinGood`、`buyGPGood` 两条服务码路由，另有 2 条客户端服务码表里没有的别名（`buyREPGoodWithTicket`、`buyGoodWithTicket`）——Rust 侧应只保留 ServiceCode 的 348 条路径。【读码】

## 1. 范围与证据基线

### 1.1 客户端类（【读码】，路径均在 `Assembly-CSharp/Torappu/`）

- 请求/响应 36 个类：`Buy*Request.cs` / `Buy*Response.cs`（含 `BuySkinGoodRepsonse.cs` 拼写错误、`BuyGpGoodWithTicket*` 小写 p、`BuildingBuyFurnitureGood*`、`BuyFurnGroup*`、`BuyBlindbox*`、`VoucherSkinUse*`、`Decompose*PotentialItem*`）。
- 公共模型：`RewardItemModel.cs`、`ItemType.cs`、`GachaResult.cs`、`PlayerDeltaResponse.cs`、`PlayerDataDelta.cs`、`BuildingRequest.cs`。
- 服务码：`Assembly-CSharp/Torappu.Network/ServiceCode.cs`（18 条路径与行号见 §2 脚注）。
- 调用点：`Torappu.UI.Shop/ShopBuyItemHandler.cs`、`ShopGetServiceCenter.cs`、`ShopQCConvertState.cs`、`ShopDetailGPState.cs`、`ShopDetailBlindboxState.cs`；`Torappu.UI.VoucherSkin/*`。

### 1.2 实机抓包（【文档】，`D:/develop/DoctorateTs/docs/archive/android/`）

`express-game-route-acceptance-2026-10-11-round29.md:11-16`（buyLowGood）、`round30.md:11-12`（重复购买）、`round42.md:11-16`（buyClassicGood）、`round45.md:11-18`（buySkinGood 空 delta）、`round47.md:28-45`（buySkinGood 真实 delta + buyFurniGood）。客户端为官方 2.7.81（`docs/交接文档-模拟器Express路由验收-2026-10-11.md:43`）。

### 1.3 契约工具链（【读码】）

- `D:/develop/DoctorateNext/contracts/type-map.json`：348 mappings；`stats` 显示 request_classes=747 / response_classes=686 / paths=348。
- `contracts/type-overrides.json`：仅 8 条 building 人工修正，**无 shop**。
- `contracts/endpoints.json`：223 端点；shop 16 条**全是读端点**，写端点 0；`type_source` 分布 {internal:162, undefined:61}。
- `tools/contract-gen/src/main.rs`：`type_source` 缺省即 client（:840-844）；status 仅 200/202（:845-851）；`validate_types` fail-closed（:1184-1230）。

### 1.4 缺口

- 未跑客户端、未抓官方服务端响应，因此**响应字段的可省略性/大小写只以反编译字段名与实机回包为据**。
- Cpp2Il 抹掉方法体：类→端点的绑定主要靠"响应类型 + 刷新字面量 + 常量名"三者交叉；其中 `buySocialGood` 有一处 Cpp2Il 泛型恢复偏差（§4.7）。
- `Networker.serializeSetting` getter 方法体被抹（`Torappu.Common/Torappu.Network/Networker.cs:1627`），Newtonsoft 的 NullValueHandling/MissingMemberHandling 未能静态确认。

## 2. 18 端点总表

wire 路径统一按 `/shop/*` 表示（ServiceCode 里 16 条 raw 值无前导斜杠，2 条带斜杠，见脚注）。`items` 类型均为 `List<RewardItemModel>`。

| # | POST 路径 | 请求类（wire 字段） | 响应类（自有字段） | envelope | type_source |
|---|---|---|---|---|---|
| 1 | `/shop/buyLowGood` | `BuyLowGoodRequest {goodId:string, count:int}` | `BuyLowGoodResponse {items}` | delta | client |
| 2 | `/shop/buyHighGood` | `BuyHighGoodRequest {goodId, count}` | `BuyHighGoodResponse {items}` | delta | client |
| 3 | `/shop/buyClassicGood` | `BuyClassicGoodRequest {goodId, count}` | `BuyClassicGoodResponse {items}` | delta | client |
| 4 | `/shop/buyExtraGood` | `BuyExtraGoodRequest {goodId, count}` | `BuyExtraGoodResponse {items}` | delta | client |
| 5 | `/shop/buyLMTGSGood` | `BuyLMTGSGoodRequest {goodId, count}` | `BuyLMTGSGoodResponse {items}` | delta | client |
| 6 | `/shop/buyEPGSGood` | `BuyEPGSGoodRequest {goodId, count}` | `BuyEPGSGoodResponse {items}` | delta | client |
| 7 | `/shop/buyREPGood` | `BuyREPGoodRequest {goodId, count}` | `BuyREPGoodResponse {items}` | delta | client |
| 8 | `/shop/buySocialGood` | `BuySocialGoodRequest {goodId, count}` | `BuySocialGoodResponse {items}` | delta | client |
| 9 | `/shop/buyCashGood` | `BuyCashGoodRequest {goodId}` | `BuyCashGoodResponse {items}` | delta | client |
| 10 | `/shop/buyFurniGood` | `BuildingBuyFurnitureGoodRequest : BuildingRequest {goodId, buyCount:int, costType:enum str}` | `BuildingBuyFurnitureGoodResponse {items}` | delta | client |
| 11 | `/shop/buyFurniGroup` | `BuyFurnGroupRequest {groupId, goods:[{id,count:int}], costType:enum str}` | `BuyFurnGroupResponse {items}` | delta | client |
| 12 | `/shop/buySkinGood` | `BuySkinGoodRequest {goodId, isSpecial, enterTs:long}` | `BuySkinGoodRepsonse {}`（客户端拼写错误，无自有字段） | delta | client |
| 13 | `/shop/buyGachaSkinGood` | `BuyBlindboxRequest {goodId}` | `BuyBlindboxResponse {skinId:string, items}` | delta | client |
| 14 | `/shop/buyGPGood` | `BuyGPGoodRequest {goodId, enterTs:long}` | `BuyGPGoodResponse {items}` | delta | client |
| 15 | `/shop/buyGPGoodWithTicket` | `BuyGpGoodWithTicketRequest {goodId, ticketId}` | `BuyGpGoodWithTicketResponse {items}` | delta | client |
| 16 | `/shop/decomposePotentialItem` | `DecomposePotentialItemRequest {charInstIdList:string[]}` | `DecomposePotentialItemResponse {items}` | delta | client |
| 17 | `/shop/decomposeClassicPotentialItem` | `DecomposeClassicPotentialItemRequest {charInstIdList:string[]}` | `DecomposeClassicPotentialItemResponse {items}` | delta | client |
| 18 | `/shop/useVoucherSkin` | `VoucherSkinUseRequest {goodId, skinId, itemId, instId:int}` | `VoucherSkinUseResponse {}`（无自有字段） | delta | client |

**响应共同形状**：`{ items: RewardItemModel[], playerDataDelta: {modified, deleted}, pushMessage: [] }`，两者都可省略但建议都下发；`result` 不属于契约（§6）。全部类**无 `[JsonProperty]`**，wire 名 = C# 字段名。【读码】

**脚注（ServiceCode.cs 行号与 raw 值）**：buyLowGood:491 / buyHighGood:485 / buyClassicGood:494 / buyExtraGood:488 / buyLMTGSGood:521 / buyEPGSGood:524 / **buyREPGood:527（值为 `shop/buyRepGood`，小写 Rep）** / buySocialGood:515 / buyCashGood:512 / buyFurniGood:440 / **buyFurniGroup:509（值 `/shop/buyFurniGroup`，带斜杠）** / buySkinGood:503 / buyGachaSkinGood:506 / buyGPGood:497 / **buyGPGoodWithTicket:500（值 `/shop/buyGPGoodWithTicket`，带斜杠）** / decomposePotentialItem:479 / decomposeClassicPotentialItem:482 / useVoucherSkin:533。

## 3. 逐端点 wire 契约

### 3.1 八个同构商店端点（#1-8）

- 请求：`goodId: string` + `count: int`（`BuyLowGoodRequest.cs:6`，字段 @L10/@L14；其余 7 个行号相同）。无 `[JsonProperty]`、无基类。
- 响应：`XResponse : PlayerDeltaResponse`，仅 `items: List<RewardItemModel>` @L11（`XResponse.cs:7`，19 行）。8 个响应的 envelope 全 delta。
- 实机：`buyLowGood` req `{"goodId":"LS_lggShdShopnumber19_2","count":1}` → res `{"result":0,"items":[{"id":"7001","count":1,"type":"TKT_RECRUIT"}],"playerDataDelta":{...}}`（round29）；`buyClassicGood` req `{"goodId":"KS_1008","count":1}` → res `items:[{id:"char_248_mgllan",count:1,type:"CHAR",instId:116}]`（round42，注意 `instId` 是客户端类没有的额外字段，被忽略）。
- 调用点证据：`ShopBuyItemHandler.cs` 内嵌回调类型 + 刷新字面量，如 `BuyClassicGoodResponse` @:102 对 `"shop/buyClassicGood"` @:111；`BuyLowGoodResponse` @:192 对 `"shop/buyLowGood"` @:201；`BuyREPGoodResponse` @:162 对 `"shop/buyRepGood"` @:171（`buyRepGood` 小写与 ServiceCode 值一致）。【读码】

### 3.2 buyCashGood（#9）

- `BuyCashGoodRequest.cs:6`：`goodId: string` @L10（18 行，无 count）；响应 `BuyCashGoodResponse.cs:7` + `items` @L11，delta。
- 调用点：`ShopBuyItemHandler.cs` 有 `_BuyItemWithCash(goodId, shopType)` @:925（方法体被抹），无直接类引用；命名与常量 `SHOP_BUY_CASH_GOOD` 对齐。【读码+推断】

### 3.3 buyFurniGood（#10，可疑映射已核实）

- 请求类：**`BuildingBuyFurnitureGoodRequest : BuildingRequest`**（`BuildingBuyFurnitureGoodRequest.cs:8`）；`BuildingRequest`（`BuildingRequest.cs:6`）是 abstract 空类，**不贡献任何字段**。自有字段：`goodId: string` @L21、`buyCount: int` @L25、`costType: CostType` @L30，且 @L29 有 `[JsonConverter(typeof(StringEnumConverter))]` ⇒ **wire 为字符串** `"COIN_FURN"` | `"DIAMOND"`（嵌套 enum @L11-17）。注意字段名是 `buyCount`，不是 `count`。
- 响应类 `BuildingBuyFurnitureGoodResponse : PlayerDeltaResponse`（:7）+ `items` @L11。
- 最强证据：`ShopBuyItemHandler.cs` 的 lambda 回调参数是 `BuildingBuyFurnitureGoodResponse` @:222，紧随的刷新字面量是 **`"shop/buyFurniGood"` @:231**；实机 `{"goodId":"bauhaus_4","buyCount":1,"costType":"DIAMOND"}` → 200/items（round47:34-45）。【读码+文档】
- type-map 现状 `fields: []` 是抽取 bug（其 base=BuildingRequest 被当成了字段容器）。

### 3.4 buyFurniGroup（#11，可疑映射已核实）

- 请求类 **`BuyFurnGroupRequest`**（`BuyFurnGroupRequest.cs:9`，无基类）；嵌套类 `FurnItemInfo` @L21 = `{id: string @L25, count: int @L29}`；顶层 `groupId: string` @L40、`goods: List<FurnItemInfo>` @L44、`costType: CostType` @L49（@L48 StringEnumConverter，enum COIN_FURN/DIAMOND @L12-18）。wire 例：`{"groupId":"...","goods":[{"id":"...","count":1}],"costType":"COIN_FURN"}`。
- 响应 `BuyFurnGroupResponse : PlayerDeltaResponse`（:7）+ items @L11。
- 调用点：`ShopBuyItemHandler.cs:829` `private static void _BuyFurnGroup(BuyFurnGroupRequest request, Action callBack)`；刷新字面量在 `ShopGetServiceCenter.cs` 的购买后 switch 中（`"shop/getFurniGoodList"` @:317-319）。【读码】
- 命名坑：路径 `buyFurniGroup` vs 类名 `BuyFurnGroup`（少个 i）；type-map 因此字段抽取为空。

### 3.5 buySkinGood（#12，可疑映射已核实）

- 请求 `BuySkinGoodRequest.cs:6`：`goodId: string` @L10、`isSpecial: bool` @L14、`enterTs: long` @L18。
- 响应类名是 **`BuySkinGoodRepsonse`（客户端拼写错误，"Repsonse"）**：`BuySkinGoodRepsonse.cs:6`，`: PlayerDeltaResponse`，**无自有字段**（全文件 14 行）⇒ 成功响应只需要 delta。type-map 的 `response: null` / `envelope: "plain"` 都是错的（envelope 应为 delta）。
- 实机：round45 req `{"goodId":"SS_char_4219_yukari@p3r#1","isSpecial":0,"enterTs":1791750286}` → 200、body 仅 `{"playerDataDelta":{"modified":{},"deleted":{}}}`（无 `result`、无 `items`，客户端接受）；round47 正向成功给真实 delta（shop/status/skin，源石 1982→1964），注释明确"成功响应本来没有 result 字段"。【文档】
- 调用点：`ShopBuyItemHandler.cs` `_BuySkinViaDiamond(goodId, price, spDynIllustState, callback)` @:836、`_BuySkinViaCash(goodId, callback)` @:843（方法体被抹，无类名引用）；UI `SkinShop*State` 走这两条路径。【读码+推断】

### 3.6 buyGachaSkinGood（#13，可疑映射已核实）

- 客户端**把"盲盒"语义放在类名里**：请求 **`BuyBlindboxRequest`**（`BuyBlindboxRequest.cs:6`，`goodId: string @L10`），响应 **`BuyBlindboxResponse : PlayerDeltaResponse`**（`BuyBlindboxResponse.cs:7`，`skinId: string @L11`、`items @L15`）。路径却叫 `buyGachaSkinGood`。
- 证据链（三重）：① `ServiceCode.cs:506` 常量名 `SHOP_BUY_BLINDBOX_GOOD` 值 `shop/buyGachaSkinGood`；② `ShopGetServiceCenter.cs:295` 购买后刷新 switch 的字面量 `"shop/buyGachaSkinGood"`；③ UI `ShopDetailBlindboxState.cs:532` `_BuyBlindboxItem(BlindboxDetailViewModel viewModel)` + 参考实现玩家数据 `app/game/excel/types-playerdata.ts:2280` `PlayerBlindboxData.gachaGood`。【读码】
- 结论：响应除 delta 外要给 `skinId` 和 `items`（盲盒开出内容），否则 UI 无皮肤展示依据。

### 3.7 buyGPGood（#14）

- `BuyGPGoodRequest.cs:6`：`goodId: string @L10`、`enterTs: long @L14`；响应 `BuyGPGoodResponse.cs:7` + items @L11，delta。
- 无直接调用点类名（方法体被抹）；刷新字面量 `"shop/buyGPGood"` 在 `ShopGetServiceCenter.cs` 购买后 switch 中。参考实现缺该路由（§8）。【读码+推断】

### 3.8 buyGPGoodWithTicket（#15）

- 类名是 **`BuyGpGoodWithTicketRequest/Response`（小写 p）**：请求 `BuyGpGoodWithTicketRequest.cs:6` `{goodId: string @L10, ticketId: string @L14}`；响应 `BuyGpGoodWithTicketResponse.cs:7` + items @L11，delta。
- 直接调用点最强：`ShopDetailGPState.cs:343` `_HandleBuyGoodWithTicketResponse(BuyGpGoodWithTicketResponse response)`，:349 读 `response.items`，:358 `SendUpdateServiceAfterBuying("/shop/buyGPGoodWithTicket")`（带斜杠的路径字面量）。【读码】
- ServiceCode 值也带前导斜杠（`/shop/buyGPGoodWithTicket`），是本组少数带斜杠的路径之一。

### 3.9 decomposePotentialItem / decomposeClassicPotentialItem（#16-17）

- 请求 `DecomposePotentialItemRequest.cs:7`：`charInstIdList: List<string>` @L11（**元素是字符串形式的角色实例 ID**）；classic 版同构（`DecomposeClassicPotentialItemRequest.cs:7`，字段 @L11）。
- 响应 `DecomposePotentialItemResponse.cs:7` + items @L11，delta；classic 版同构。
- 直接调用点：`ShopQCConvertState.cs:130` `new DecomposePotentialItemRequest().charInstIdList = list;`，:131 `UISender.ResultHandler<DecomposePotentialItemResponse>`；:156-157 classic 版。【读码】
- 注意：参考 `docs/api.md:810` 写成 `{"charInstIds":[123]}`（字段名与元素类型均错，§8）。

### 3.10 useVoucherSkin（#18，可疑映射已核实）

- 请求 **`VoucherSkinUseRequest.cs:6`**：`goodId: string @L10`、`skinId: string @L14`、`itemId: string @L18`、`instId: int @L22`。
- 响应 **`VoucherSkinUseResponse.cs:6`**：`: PlayerDeltaResponse`，**无自有字段** ⇒ 纯 delta。
- 证据链：路径 `shop/useVoucherSkin`（ServiceCode:533）↔ 类名 `VoucherSkinUse*`（词序倒装）；同族 `VoucherSkinGetGoodListRequest/Response`（对应 `shop/getVoucherSkinGoodList`）证明 `VoucherSkin*` 前缀即该业务族；UI `VoucherSkinHomeState.cs:225` `_EventOnSkinClicked(string skinId)`、`VoucherSkinPage.cs:27` `itemId`、`VoucherSkinItemViewModel.cs:20` `skinId` 佐证四个字段的来源。【读码+推断】
- 参考实现只声明 `{goodId}`（`shop.schema.ts:106-109`），zod 会把 `skinId/itemId/instId` **静默 strip**（§8 R5）。

## 4. 可疑映射核实（type-map 的 6 个问题点）

> 结论：**6 处全部是映射抽取问题，不是"客户端没有契约"**；应写入 `contracts/type-overrides.json`（带 evidence），再让 `cargo xtask contract type-map --reference <目录>` 读取。

| # | 端点 | type-map 现状 | 客户端真实契约 | 根因 |
|---|---|---|---|---|
| 4.1 | `/shop/buyREPGood` | **无 mapping** | `BuyREPGoodRequest/Response`（`BuyREPGoodRequest.cs:6` / `BuyREPGoodResponse.cs:7`，字段 goodId@L10/count@L14、items@L11） | 路径 raw 值是小写 `shop/buyRepGood`（ServiceCode:527），大小写启发式失配 |
| 4.2 | `/shop/buyFurniGood` | `BuildingBuyFurnitureGoodRequest` fields=[]，confidence=prefix-suffix | 3 字段 goodId/buyCount/costType（§3.3） | 抽取器把 abstract 基类 `BuildingRequest` 当字段来源，漏掉自有字段 |
| 4.3 | `/shop/buyFurniGroup` | `BuyFurnGroupRequest` fields=[]，confidence=prefix-domain-stripped | 3 顶层字段 + 嵌套 `FurnItemInfo`（§3.4） | 路径 FurniGroup vs 类名 FurnGroup（少 i）且嵌套类干扰抽取 |
| 4.4 | `/shop/buySkinGood` | response=null，envelope=**plain** | `BuySkinGoodRepsonse`（拼写错误）: PlayerDeltaResponse，无自有字段 ⇒ **delta** | 响应类名拼错（Repsonse），精确后缀匹配失败；envelope 随之默认 plain |
| 4.5 | `/shop/buyGachaSkinGood` | request/response 皆 null，envelope=plain | `BuyBlindboxRequest/Response`（skinId+items）⇒ **delta** | 类名语义与路径完全不同（盲盒 vs 皮肤抽卡），启发式不可能命中 |
| 4.6 | `/shop/useVoucherSkin` | request/response 皆 null，envelope=plain | `VoucherSkinUseRequest/Response`（4 字段 / 无字段）⇒ **delta** | 词序倒装（useVoucherSkin vs VoucherSkinUse） |

补充两个必须标注的不确定点：

- **4.7 `buySocialGood` 的 Cpp2Il 偏差**：`ShopBuyItemHandler.cs:132` 的回调参数类型是 `BuyHighGoodResponse`，但紧接着 :141 的刷新字面量是 `"shop/buySocialGood"`。两种解释：泛型恢复错位（更可能）或确实复用了同一响应类型。建议以 `BuySocialGoodResponse`（存在且 : PlayerDeltaResponse，仅 items）为准，抓包复核。【推断+未验证】
- **4.8 `buyGachaSkinGood` 的响应字段**：`skinId` 在客户端类里存在（@L11），但参考实现无该路由、无实机回包样本；下发时建议同时给 `skinId` 与真实 `items`，并保留 delta。【推断+未验证】

## 5. 客户端解析硬约束

1. **`items` 元素是 struct**（`RewardItemModel`，`RewardItemModel.cs:8`）：字段 `type: ItemType @L13`（@L12 `[JsonConverter(typeof(StringEnumConverter))]` ⇒ wire 字符串）、`id: string @L17`、`charGet: GachaResult @L21`、`count: int @L25`。`type`/`count` 是值类型，**缺字段或 null 会抛 `InvalidCastException: Null object cannot be converted to a value type.`**（真机 Unity 日志，`app/game/modules/activities/act24side/act24side-actions.ts:137-145`、:262-264）。`charGet` 是引用类型可省略（实机 items 就没有它）。`ItemType` 是 95 值字符串枚举（`ItemType.cs`：NONE/CHAR/CARD_EXP/MATERIAL/GOLD/TKT_RECRUIT/DIAMOND/FURN/CHAR_SKIN/.../GIFTPACKAGE_TKT/VOUCHER_SKIN_V2 等），值必须精确匹配大写常量。【读码+文档】
2. **delta 信封**：`PlayerDeltaResponse`（`PlayerDeltaResponse.cs:8`）有 `playerDataDelta @L13`（`[JsonProperty("playerDataDelta")]` @L12）与 `pushMessage: List<PlayerPushMessage> @L18`（@L17 属性名，初始化为 `new List` ⇒ 官方总给 `[]`）。`PlayerDataDelta`（`PlayerDataDelta.cs`）常量 `DELTA_FIELD "playerDataDelta"` @:805、`MODIFY_FIELD "modified"` @:808、`DELETED_FIELD "deleted"` @:811；字段 `modified: JObject @L816`、`deleted: JObject @L821`（属性名 @L815/@L820）。空 delta 的真实形态：`{"modified":{},"deleted":{}}`（round45）。【读码+文档】
3. **`enterTs` 只是客户端时钟**：`buySkinGood`/`buyGPGood` 请求里的 `enterTs: long` 是 unix 秒（round45 值 1791750286），不能当业务时间；服务端判断活动窗口应使用服务器时间与配置。wire 上**没有 `ts` 字段**；`ShopGetServiceCenter.RespWrapper{serviceCode,ts,response}`（:16-35）的 `ts` 由客户端 `DateTimeUtil.timeStampNow` 生成（:875），仅用于列表缓存去重/脏刷新，不来自服务端。【读码】
4. **未知字段容忍**：实机响应携带客户端类没有的 `result`/`instId` 均正常（Newtonsoft 默认 `MissingMemberHandling.Ignore`），但这不能反推服务端可以乱发值类型字段（`type`/`count` 仍会炸）。【读码+文档】
5. **可空性**：C# 值类型（`int`/`long`/`bool`）不可空 ⇒ 服务端只要下发该字段就必须给合法值；引用类型（`string`/`List<>`/`GachaResult`）可省略或 null。请求侧解码建议宽容（缺 `count` 视为 0/拒绝），响应侧应精确。【推断】

## 6. HTTP、错误与业务语义

- 5 条实机样本全部 **HTTP 200**（round29/30/42/45/47）；契约层 `contract-gen` 也只允许 200/202（`main.rs:845-851`）。【文档+读码】
- **`result` 不是客户端契约字段**：18 个响应类均无它；`buySkinGood` 成功样本无 `result`；带上时被忽略。参考实现的 `{result:0/1}` 只是其服务端自定义（`shop-read-spec.md:172`），Rust 侧不要把它当作客户端会消费的字段，也不要依赖它表达错误。【读码+文档】
- **失败语义**：客户端方法体被抹，非 2xx 的具体分支【未验证】。可读到的错误设施：`Networker.cs:1835 IsServerBusinessError(long responseCode)`、`:1842 IsServerAuthTimeout(long)`、`:2042 _HandleResponseError<ResType>(long responseCode, string responseText, RequestResult<ResType>)`；`ResponseError`（`ResponseError.cs:6-30`，struct）含 `{statusCode:int, error:string, message:string, code:long, level:int, errorStatus:ResponseStatus}`；`ResponseStatus`（`ResponseStatus.cs:6-28`）**10 值**：OK / ERROR_IGNORE / ERROR_RETRY / ERROR_SYNC_DATA / ERROR_RELOGIN / ERROR_TIMEOUT / ERROR_CLIENT / CANCEL / ERROR_SECURE_SYS / ERROR_UNKNOW。
- **禁止静默空成功**：参考实现的 `logic/misc.ts:178-184` 在找不到商品时直接 `return`（发空 delta），round45/46 实机表现为"购买成功但 UI/存档无变化"；Rust 侧必须落 `result` 之外的显式业务错误（参考 04 文档与 `endpoints.json` 的错误层约定），并保持 delta 与状态一致。【读码+文档】

## 7. 对高性能 Rust 实现的启示

1. **购买是串行链上的低频写操作**：18 条全部走单玩家 seqnum 串行（04 结论），单次 body <1KB、响应通常几 KB；Rust 端无需为购买做并发优化，重点是把"校验→扣费→发奖→生成 delta"做成**一个事务快照**，一次序列化同时产出 `items` 与 `playerDataDelta`，避免两处不一致。【推断】
2. **列表缓存必须按购买失效**：实机显示购买成功后客户端会主动重拉相关列表（`ShopGetServiceCenter.SendUpdateServiceAfterBuying` 的字面量 switch，:288-332；round29/42/47 均紧跟 `get*GoodList` 200）。服务端列表视图（如 `getLowGoodList`）可缓存，但 key 必须含 `uid+商店+当期池/日期`，购买事件要精确失效对应商店；否则 UI 会显示旧限购。【读码+推断】
3. **delta 的真实性是硬要求**：客户端不读 `result`，只认 `playerDataDelta`；空 delta 会导致"客户端认为成功但什么都没变"。宁可失败（非 200 或错误信封）也不要空成功。【读码+文档】
4. **枚举用字符串**：`ItemType`/`CostType` 都是 `StringEnumConverter` ⇒ Rust serde 用精确大写常量（`"TKT_RECRUIT"`、`"COIN_FURN"`），不要序列化成数字；解析请求时对 `costType` 接受字符串（大小写严格）。【读码】
5. **序列化成本**：这些响应小，可沿用全局 gzip 阈值（<1KB 不压，04 已定）；`pushMessage: []`、`deleted: {}` 这类空容器建议预序列化为静态字节片段；`ts` 不存在，无需生成。【推断】
6. **契约生成适配**：`contract-gen` 的 `body.fields` 只接受简单标量/字符串列表（`allowed_field_types`，:1096-1108），**`costType`（enum）、`goods`（对象数组）、`instId` 之外的复杂类型不能声明为 `client:true` 字段**——登记时对这类字段设 `client:false` + `ty:"str"`/`"json"`，或只在 handler 层做形状校验。`response_layout` 可把 `items` 声明为 `kind:"json", client:false`，`playerDataDelta` 声明为 `kind:"delta", client:true`（会被校验为含 `PlayerDataDelta`）。【读码】

## 8. 与参考实现 / 旧文档的差异（必须随契约修正）

| # | 位置 | 旧内容 | 真实契约 | 影响 |
|---|---|---|---|---|
| D1 | `D:/develop/DoctorateTs/docs/api.md:810` | decompose 请求 `{"charInstIds":[123]}` | `{"charInstIdList":["<charInstId string>"]}` | 字段名与元素类型都错，照抄会解析失败 |
| D2 | `api.md:871-915` | 只列 12/18 | 缺 `buyFurniGroup`/`buyGachaSkinGood`/`buyGPGood`/`buyGPGoodWithTicket`/`useVoucherSkin` | 文档覆盖缺口 |
| D3 | `app/game/modules/shop/shop.schema.ts:82-85` | `buyFurniGroup {groupId?, goods?}` | 还有 `costType`（必需语义） | zod strip costType ⇒ 家具组结算走错货币（`shop-read-spec.md` R9） |
| D4 | `shop.schema.ts:106-109` | `useVoucherSkin {goodId}` | `{goodId, skinId, itemId, instId}` | zod strip 3 字段，兑换只能靠 goodId 猜 |
| D5 | `shop.schema.ts:87-92` | `isSpecial: z.number().optional()` | 2.7.71 类 `bool`；2.7.81 实机发 `0` | 建议 `bool \| 0/1` 双兼容 |
| D6 | `shop.schema.ts:123-128` | `goodId?/ticketId?` 可选 + `goodsId` 别名 | 客户端必发 `goodId`/`ticketId` | 可选会让缺参请求绕过校验 |
| D7 | `routes.ts`（34 POST） | 缺 `buyGachaSkinGood`、`buyGPGood`；多 `buyREPGoodWithTicket:569`、`buyGoodWithTicket:725` | ServiceCode 只有 18 条写路径 | 两条未实现；两条别名不是客户端路径，Rust 不应保留 |
| D8 | `logic/misc.ts:178-184` | `if (!good) return;` | 必须显式失败 | round45/46 "空成功"问题根因 |

## 9. 风险与未验证清单

| ID | 风险/未验证点 | 等级 | 处置 |
|---|---|---|---|
| R1 | 非 2xx 时客户端分支不可读（方法体被抹） | 中 | 沿用 04 文档的全局 HTTP 契约；抓包验证 4xx/5xx 行为 |
| R2 | `buyGachaSkinGood`/`buyGPGood` 无实机回包样本 | 中 | 首个实现后用真机跑一次；`BuyBlindboxResponse.skinId` 字段以实机为准 |
| R3 | `buySkinGood` 的 `isSpecial` 版本差异（bool vs 0/1） | 中 | 请求解码双兼容；响应不回显 |
| R4 | `buySocialGood` 回调类型 Cpp2Il 偏差（:132/:141） | 低 | 以 `BuySocialGoodResponse` 为准，抓包复核 |
| R5 | 参考实现 `useVoucherSkin` 只读 `goodId`，新契约要读 4 字段 | 高 | 新 Rust 契约按 4 字段定义，勿照抄 schema |
| R6 | `buyFurniGroup` 的 `costType` 决定货币，旧实现丢失 | 高 | 契约显式接 `costType`，缺省拒绝 |
| R7 | `items` 的 `type` 字符串若拼错，客户端反序列化失败 | 高 | 类型用枚举映射表，落库前校验 |
| R8 | `buyFurniGood` 字段名是 `buyCount` 而非 `count` | 中 | 契约/生成器按 `buyCount`，别统一成 count |
| R9 | `buyFurniGroup` 路径与类名命名不一致（Furni/Furn） | 低 | 用 alias 表登记映射，别靠启发式 |
| R10 | `buyREPGood` 的 raw 路径小写 `Rep` | 低 | 契约 path 用规范化 `/shop/buyREPGood`，raw 值保留在 service-codes.json |

## 10. 建议的契约登记（供下一片实现直接采用）

1. **type-overrides.json 追加 6 条**（每条带上述 evidence，格式与现有 building 条目一致）：`/shop/buyREPGood`、`/shop/buyFurniGood`、`/shop/buyFurniGroup`、`/shop/buySkinGood`（response `BuySkinGoodRepsonse`，envelope delta）、`/shop/buyGachaSkinGood`（`BuyBlindboxRequest/Response`）、`/shop/useVoucherSkin`（`VoucherSkinUseRequest/Response`）。
2. **endpoints.json 追加 18 条**：`method:"POST"`、`status:200`、`priority`: 商店 P1（与 shop 读端点一致）、`type_source:"client"`（或不填，缺省即 client）、`envelope:"delta"`、`source:"client-observed"`（有抓包的 6 条）或 `"client-decompiled"`（其余）。
3. **body.fields 只声明简单标量**（`FieldTy` 仅 string|string-or-number|i64|i64-list|string-list|json|bool，`main.rs:330-341`）：`goodId`/`ticketId`/`skinId`/`itemId`/`groupId` → `"string"`（client:true 可校验）；`count`/`buyCount`/`instId`/`enterTs` → `"i64"`（client:true 可校验）；`charInstIdList` → `"string-list"`（client:true 可校验）；`costType`（`CostType` 枚举，`allowed_field_types` 不认）→ `"string", client:false`；`goods`（`List<FurnItemInfo>`，不认）→ `"json", client:false`；`isSpecial`（2.7.71 bool / 2.7.81 实机 0，不认 bool 客户端类型）→ `"json", client:false` 双兼容。
4. **响应布局**：`items` → `kind:"json", client:false`（`RespKind` 只有 i64|bool|json|delta，`main.rs:246-259`，没有 str）；`playerDataDelta` → `kind:"delta", client:true`（会校验客户端字段含 `PlayerDataDelta`）；`buyGachaSkinGood` 的 `skinId` 若声明布局只能用 `kind:"json", client:true`（字段存在性校验通过，生成端为 `&[u8]`）。
5. **不得**为这 18 条写 `type_source:"internal"`：客户端类存在且字段完整；internal 只适用于客户端没有契约的端点和服务端自有扩展字段。

## 脚注

- 本调研为**只读**：未修改客户端反编译树、`DoctorateTs` 参考实现或 `DoctorateNext` 代码/数据；未跑客户端、未抓官方回包。
- 端点总表的 " | " 分隔内为 C# 字段（wire 名 = 字段名）；所有请求类均无基类字段，所有响应类均继承 `PlayerDeltaResponse`。
- 版本基线：反编译 2.7.71 / 实机 2.7.81；两版之间 `isSpecial` 的类型漂移已单列（R3）。
- 交叉引用：`docs/research/shop-read-spec.md`（16 只读端点 + R9 costType）、`docs/research/04-client-protocol.md`（全局协议约束）、`docs/data/03-protocol.md`（348 服务码）。
