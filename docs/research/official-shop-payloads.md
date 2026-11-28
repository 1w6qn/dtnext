# 官方商店与助战报告载荷研究

> 任务：task-98（lead m04249）｜证据来源：2026-11-12 官服真实抓包 + 内容包实测｜
> 只读研究，不改产品代码。

## 0. 结论摘要

1. **七个商店列表端点的形状已全部拿到**：`/shop/getHighGoodList`、`/shop/getClassicGoodList`、`/shop/getLowGoodList`、`/shop/getEPGSGoodList`、`/shop/getRepGoodList`、`/shop/getSocialGoodList`、`/shop/getGPGoodList`。七者都是 `PlayerDeltaResponse` 族，抓包中 `playerDataDelta` 均为空；商品主体字段见 §3。
2. **内容包不能单独数据化任何商店列表**：`shop_client_table` 14 个容器只有展示/目录/信用解锁/GP 目录/页签，没有商品价格、items、折扣、每日轮换；`item_table.ShopRelateInfoList` 只有 55 个物品的 96 条上架锚点 `StartTs`，且只覆盖 LS/ES/EPGS/REP 类型，不含高凭/通用凭证（shop type 0/5）。
3. **本仓 `data/shop/*.json` 是旧抓包夹具**，与本次抓包存在数量、goodId 批次、窗口和价格差异；High/Classic 夹具窗口在 2023 年，当前代码按真实窗口 fail-closed 后几乎为空；Low 夹具是 `lggShdShopnumber19` 旧批次，抓包已是 `number91`；Social 夹具是 `SOCIAL20211106`，抓包是 `SOCIAL20261112`；GP 夹具 oneTime 少 1 条、levelGP 的 level 值不同。
4. **`assistReport` 的 4 个 bucket 是本地 04:00（UTC+8）日界连续的 4 天**：抓包最新 `1794427200=2026-11-12 04:00 +08`，依次 `-86400`。本仓当前实现用 `now+[0,-86400,-172800,-345600]`（0/-1/-2/-4 天，且不是 04:00 边界）且全空，和官服形状不一致。
5. **400 参数校验证据**：`crisis/getInfo` 缺 `keys`、`templateShop/getGoodList` 缺 `shopId`、`gacha/getPoolDetail` 空 `poolId` 均返回 HTTP 400 + `code:222`；`crisisV2/getGoodList` / `getInfo` 返回 400 + `code:5525` + `info:"crisisV2 system not available"`，属于系统不可用，不是缺参。
6. **推荐切片**：优先做「抓包夹具刷新 + 形状修正」（High/Classic/Low/EPGS/REP/GP/Social），其次做「assistReport 时间桶修正」，最后再做「Social 每日轮换算法」和「newFlag 数据源」。纯内容包路线不具备可行性。

## 1. 证据与方法

- 抓包目录：`D:/develop/DoctorateNext/tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/`。
- `meta.json`：`accountId=8c3d577f-774f-4116-9d21-75e2281b122c`，`uid=230847132`，`at=2026-11-12T03:33:07.871Z`（本地 `2026-11-12 11:33:07 +08`），客户端 `2.7.91`，资源 `26-11-06`。
- 响应文件：[highGoodList.json](D:/develop/DoctorateNext/tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/highGoodList.json)、`classicGoodList.json`、`lowGoodList.json`、`epgsGoodList.json`、`repGoodList.json`、`socialGoodList.json`、`gpGoodList.json`、`assistReport.json`、`recentVisitors.json`、`infoShareNum.json`。
- 内容包：`D:/develop/DoctorateNext/data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793/`（`schema.json` + `tables/*.fbo` + `index/*.idx`）。本文的容器计数来自 `manifest.json` 索引；`ShopRelateInfoList` 和 GP 目录覆盖来自直接解析 FBO。
- 本仓夹具：`D:/develop/DoctorateNext/data/shop/*.json`；本仓逻辑：`D:/develop/DoctorateNext/crates/dtnext-rules/src/economy/shop.rs`、`credit_shop.rs`。
- 证据分级：**【A】** 官服抓包/官服存档/内容包直接解析；**【B】** 客户端 2.7.71 反编译类或参考实现；**【C】** 推断或未验证。

## 2. 共同响应骨架

七个商店响应都继承客户端 `PlayerDeltaResponse`（B：`Torappu/GetHighGoodListResponse.cs` 等）；抓包顶层都带 `playerDataDelta`，本次七份均为 `{"modified":{},"deleted":{}}`【A】。

| 端点 | 顶层专有键 | 抓包 playerDataDelta | newFlag |
|---|---|---|---|
| getHighGoodList | `goodList`, `progressGoodList`, `newFlag` | 空 | `["ES"]` |
| getClassicGoodList | `goodList`, `progressGoodList`, `newFlag` | 空 | `["ES"]` |
| getLowGoodList | `groups`, `goodList`, `groupsInfo`, `shopEndTime`, `newFlag`, `type` | 空 | `["ES"]` |
| getEPGSGoodList | `goodList` | 空 | 无该键 |
| getRepGoodList | `goodList`, `newFlag` | 空 | `["ES"]` |
| getSocialGoodList | `goodList`, `charPurchase`, `costSocialPoint`, `creditGroup` | 空 | 无该键 |
| getGPGoodList | `weeklyGroup`, `monthlyGroup`, `monthlySub`, `levelGP`, `oneTimeGP`, `chooseGroup`, `conditionChooseGroup`, `condtionTriggerGroup` | 空 | 无该键 |

`newFlag` 是客户端商店页签的新内容标记（B：`Torappu.UI.Shop/QCShopControllerObj.cs:81-92` 用 `newFlagList.Contains(item)` 控制角标）。本次高凭/通用/低凭/采购凭证四个端点都下发同一个 `["ES"]`，说明它更像全商店共用的标签状态，而不是端点私有字段。本仓当前对 High/Classic/Low/EPGS/REP 一律写 `[]`，会丢掉角标；数据源尚未找到【C】。

## 3. 逐端点载荷

### 3.1 `/shop/getHighGoodList`（高凭证商店，HS）

【A】顶层：`goodList[54]`、`progressGoodList{143 键}`、`newFlag:["ES"]`、空 delta。

`goodList` 每条 13 个字段（54/54 齐全，允许 null 的字段单独标注）：

| 字段 | 类型 | 本次观测 |
|---|---|---|
| `goodId` | string | `HS_1197` … `HS_14197` |
| `displayName` | string/null | 4 条 null |
| `priority` | int | 1..3 |
| `number` | int | 1..100（分期/档位编号） |
| `goodType` | string | `NORMAL:47`、`PROGRESS:7` |
| `item` | ItemBundle/null | 7 条 null（与 PROGRESS 对应） |
| `progressGoodId` | string/null | 47 条 null |
| `price` | int | 0..180（本次所有 good 的 0 价只出现在 PROGRESS 条目） |
| `originPrice` | int | 通常等于 price |
| `discount` | number | 本次 54 条全为 0 |
| `availCount` | int | `-1:6`、`0:7`、`1:35`、`4:5`、`30:1` |
| `goodStartTime` | long | 最小 1709784000（2024-03-07 12:00+08），最大 1794427200（2026-11-12 04:00+08） |
| `goodEndTime` | long | `-1:34`（无期限），有限 20 条 |

示例：`HS_1197`（薇薇安娜）`price=180`、`availCount=1`、窗口 `1793822400..1795031999`（11-05 04:00 至 11-19 03:59:59+08）；`HS_14197`（手性屈光体）`price=15`、`availCount=-1`【A】。

`progressGoodList` 是 `map<string, QCProgressGoodItem[]>`，示例 `OLD1` 是柏喙及信物的 6 档：`{order, price, displayName, item}`；它不是商品在售列表，是进度兑换档位【A/B】。

### 3.2 `/shop/getClassicGoodList`（通用凭证商店，KS）

【A】顶层：`goodList[38]`、`progressGoodList{49 键}`、`newFlag:["ES"]`、空 delta。

`goodList` 字段与 High 完全相同（13 个）。差异：`goodType NORMAL:33 / PROGRESS:5`；`availCount 0:5 / 1:33`；`goodStartTime` 同样 1709784000..1794427200；`goodEndTime -1:34`、有限 4 条（1 条 30 天 + 3 条 14 天）【A】。

### 3.3 `/shop/getLowGoodList`（低凭证商店，LS）

【A】顶层：`groups[3]`、`goodList[37]`、`shopEndTime=1796068799`、`newFlag:["ES"]`、`groupsInfo[3]`、`type=1`、空 delta。

- `groups = ["lggShdShopnumber91_Group_1","..._Group_2","..._Group_3"]`。
- `groupsInfo = [{groupId:"..._Group_1",lggThreshold:0},{..._Group_2,1490},{..._Group_3,11990}]`。
- `shopEndTime=1796068799` = `2026-12-01 03:59:59 +08`，即本期商店结束时间。
- `type=1`（客户端 `LowGoodListType` 的服务端枚举值；本仓当前写 0）【B】。

`goodList` 每条 10 个字段：`goodId`、`groupId`、`displayName`、`originPrice`、`price`、`discount`、`slotId`、`availCount`、`item`、`disableMax`。示例 `LS_lggShdShopnumber91_1`（寻访凭证）`originPrice=price=240`、`slotId=1`、`availCount=2`、`disableMax=false`。

`availCount` 分布：`-1:5`、`1:2`、`2:2`、`5:1`、`6:1`、`10:12`、`15:13`、`20:1`；没有单独 `goodStartTime/goodEndTime`，窗口由 `shopEndTime` + 分组门槛表达【A】。

### 3.4 `/shop/getEPGSGoodList`（EPGS 商店）

【A】顶层：`goodList[54]`、空 delta；**没有 `newFlag`**（客户端类声明有 `newFlag`，2.7.91 抓包省略）。

每条 7 个字段：`goodId`、`goodType`、`item`、`price`、`sortId`、`startTime`、`availCount`。本次 54/54：`goodType=NORMAL`；`availCount` 全为 `-1`；`price 15..90`；`sortId 1..54`；`startTime` 最小 1588316400（2020-05-01 15:00+08），最大 1777590000（2026-05-01 07:00+08），**无 endTime**。

抓包 `goodId` 形如 `good_EPGS_1..700`（不是内容包物品 id）；`item.id` 是 30011..31114 的物品 id。

### 3.5 `/shop/getRepGoodList`（采购凭证商店，REP）

【A】顶层：`goodList[24]`、`newFlag:["ES"]`、空 delta。

字段与 EPGS 相同（7 个）。本次 `goodType=NORMAL`；`availCount`：4:1、8:1、12:2、16:3、20:13、645:1、860:3；`price 15..85`；`sortId 1..103`；`startTime` 1597132800（2020-08-11 16:00+08）..1787342400（2026-08-22 04:00+08）；无 endTime【A】。

### 3.6 `/shop/getSocialGoodList`（信用商店，SOCIAL）

【A】顶层：`goodList[10]`、`charPurchase`、`costSocialPoint=11106`、`creditGroup="creditGroup2"`、空 delta；抓包**没有** `curShopId`。

`goodList` 每条 9 个字段：`goodId`、`displayName`、`originPrice`、`price`、`discount`、`slotId`、`availCount`、`item`。本次 `availCount` 全为 1，`price 25..300`，`originPrice 80..300`。

`goodId` 前缀是当天商店 id：`SOCIAL20261112_char_260_durnar`、`SOCIAL20261112_T1_goods_7_2`、`SOCIAL20261112_T1_gold_2_4`、`SOCIAL20261112_T1_speed_2_5`。`charPurchase={char_198_blackd:6,char_187_ccheal:6,char_260_durnar:4}`【A】。

注意：同一个物品可以在同一天出现多次（本次 30011 两个 slot、30031 两个 slot），折扣不同。

### 3.7 `/shop/getGPGoodList`（GP 礼包商店）

【A】顶层 8 个键：`weeklyGroup`、`monthlyGroup`、`monthlySub[1]`、`levelGP[2]`、`oneTimeGP[30]`、`chooseGroup[]`、`conditionChooseGroup[]`、`condtionTriggerGroup[]`（官方拼写如此），空 delta。

- `weeklyGroup={groupId:"gW_324",startDateTime:1746388800,endDateTime:4083940799,packages:{}}`：窗口 2025-05-05 04:00 至 2099-06-01 03:59:59+08，当前无周包。
- `monthlyGroup={groupId:"gM_96",startDateTime:1793476800,endDateTime:1796068799,packages:{5 个}}`：2026-11-01 04:00 至 2026-12-01 03:59:59+08；包 id 为 `GP_gM_96_M_1`、`M_2`、`M_4`、`M_5`、`M_6`（没有 M_3，可能已售罄）。
- `monthlySub[1]`：`goodId`、`displayName`、`cardId`、`priority`、`currencyUnit`、`price`、`items`、`dailyBonus`、`imgId`、`backId`、`tab`。
- `levelGP[2]`：`goodId`、`giftPackageId`、`playerLevel`、`displayName`、`priority`、`currencyUnit`、`currencyAvailableList`、`price`、`originPrice`、`availCount`、`discount`、`items`、`specialItemInfos`、`tab`。
- `oneTimeGP[30]`：字段比 levelGP 多 `startDateTime/endDateTime`（`-1` 表示无期限）、`gpTicketIdList`（28 条有）、`imgDisplayDataList`（2 条有）。本次 `startDateTime` 有 `-1` 和 1794124800（2026-11-08 16:00+08），`endDateTime` 有 `-1` 和 1809125999（2027-05-01 06:59:59+08）【A】。

`monthlyGroup.packages` 的值是 `PeriodicityGPItem`，本次字段：`goodId/groupId/giftPackageId/displayName/priority/availCount/currencyUnit/currencyAvailableList/price/originPrice/discount/items/specialItemInfos/gpTicketIdList/tab`。

`delta.modified.shop.GP.monthly={curGroupId:"gM_96",info:[]}`；`weekly` 未写。其余 choose/condition 组在本次抓包全为空（与历史抓包及本仓 s161 结论一致，不是缺陷）【A/B】。

### 3.8 辅助端点

- `/building/getRecentVisitors`【A】：`{"visitors":[]}`（19 字节文件，`meta` 中 probe 15B 为响应体长度路径差异；以 JSON 为准）。
- `/building/getInfoShareVisitorsNum`【A】：`{"num":1}`。
- `/building/getAssistReport`【A】：见 §7。

## 4. 窗口字段与时间语义

1. **High / Classic**：唯一窗口字段是 `goodStartTime/goodEndTime`，不是 `startTime/endTime`。`goodEndTime=-1` 表示无期限；有限窗口本次只观测到 14 天和 30 天两种。窗口端点落在本地 04:00 或 03:59:59（UTC+8）【A】。
2. **Low**：无逐商品窗口，只有 `shopEndTime`（本期结束）+ `groupsInfo.lggThreshold`（按累计消费解锁分组）+ `groups`。`shopEndTime=1796068799` 是 2026-12-01 03:59:59+08【A】。
3. **EPGS / REP**：只有 `startTime`，没有 `endTime`；`startTime` 是商品首次上架锚点，不是当期窗口。EPGS 的 `availCount` 全 `-1`；REP 的 `availCount` 是剩余库存/可购次数【A】。
4. **Social**：`goodId` 的日期前缀 = 当天商店 id；服务端每天 04:00（UTC+8）刷新。`charPurchase/costSocialPoint` 是玩家状态，不是商品窗口【A/B】。
5. **GP**：`weeklyGroup/monthlyGroup` 用 `startDateTime/endDateTime`；`oneTimeGP/levelGP` 用 `startDateTime/endDateTime`（-1 无期限）；`monthlySub` 无自己的窗口，挂在 `monthlyGroup` 下【A/B】。
6. **抓包时点与过期**：High/Classic 本次所有条目均满足 `start<=抓取时刻` 且 (`end==-1` 或 `end>=抓取时刻`)；没有未来条目，也没有已过期条目。Low 也没有过期（`shopEndTime` 在抓取时点之后）【A】。

## 5. 内容包对照：能数据化到什么程度

### 5.1 `shop_client_table` 的 14 个容器

`clz_Torappu_ShopClientData` 在 `schema.json` 中恰有 14 个字段；`manifest.json` 只给其中 8 个建了索引。按根表解析的向量长度与索引计数如下【A】：

| 容器 | 索引/长度 | 内容与用途 | 能否生成商店列表 |
|---|---|---|---|
| `RecommendList` | 1195 | `ShopRecommendItem`，tag 推荐（键为 `tag_1..tag_1004` 等） | 否（无价格/商品项） |
| `CreditUnlockGroup` | 2 | `creditGroup1/2`，信用商店干员合同档位 `CharDict` | 只能生成信用商店干员合同部分 |
| `ShopKeeperData` | 单对象 | 商店老板欢迎/点击台词 | 否 |
| `Carousels` | 723 | 商店轮播图数据 | 否 |
| `ChooseShopRelations` | 9 | GP 自选关系 | 只做 GP 目录关系 |
| `ChooseOptionToGoodDict` | 27 | 自选选项→goodId | 只做 GP 自选映射 |
| `ShopUnlockDict` | 索引 1 键（`GP_Once_4`）；根向量实测 880 | GP 解锁条件 | 只做 GP 目录校验 |
| `ExtraQCShopRule` | 3 | Extra/QC 规则字符串 | 否 |
| `RepQCShopRule` | 2 | REP/QC 规则字符串 | 否 |
| `ShopGPDataDict` | 880 | GP goodId→`ShopClientGPData{GoodId,GiftPackageId,DisplayName,CondTrigPackageType}` | 只能校验 GP goodId 目录，**无价格/items/窗口** |
| `TabDisplayData` | 183 | GP 页签展示（`TabId/TabName/TabType/.../TabStartTime/TabEndTime`） | 只能做页签过滤/展示 |
| `ShopMonthlySubGoodId` | 单字符串 | 值 `GP_mCard_1`（月卡 goodId 根字段） | 只能补月卡 id |
| `LimitedShopSchedule` | 27 | LMTGS 限定商店档期 | 只服务 LMTGS，不服务本文七端点 |
| `OverlaySchedule` | 0 | LMTGS overlay 档期 | 否 |

关键点：**GP 目录覆盖很好**。抓包 GP 的 38 个 goodId（monthlyGroup 5 + monthlySub 1 + levelGP 2 + oneTimeGP 30）中 37 个能在 `ShopGPDataDict` 找到；唯一缺失的是月卡 `GP_mCard_1`，它由根字段 `ShopMonthlySubGoodId` 提供【A】。但目录记录只有 `GoodId/GiftPackageId/DisplayName/CondTrigPackageType`，没有 `price/items/startDateTime/endDateTime/currencyUnit`，所以价格和礼包内容必须来自抓包/夹具。

### 5.2 `item_table.ShopRelateInfoList`

【A】直接解析 `item_table.fbo` + `item_table.Items.idx`：总共 1593 个物品中，**55 个物品**带非空 `ShopRelateInfoList`，共 **96 条**关系记录，只有 **5 个不同的 `StartTs`**：

| StartTs | UTC+8 | 条目数 |
|---|---|---|
| 1749096000 | 2025-06-05 12:00 | 88 |
| 1758268800 | 2025-09-19 16:00 | 1 |
| 1777590000 | 2026-05-01 07:00 | 4 |
| 1780257600 | 2026-06-01 04:00 | 2 |
| 1787342400 | 2026-08-22 04:00 | 1 |

按 `ShopType` 枚举（`enum__Torappu_ItemDropShopType`：0 HGGSHD、1 LGGSHD、2 XSHD、3 EPGS、4 REP、5 CLASSIC）统计：type 1=21 个物品、type 2=1、type 3=54、type 4=20；**没有 type 0/5（高凭/通用凭证）**。

因此 `ShopRelateInfoList` 只是「这些物品在某个商店的首次上架锚点」，不是商品列表：没有 goodId、price、sortId、availCount、折扣、窗口结束。EPGS 的 54 个 `item.id` 与内容包 type 3 的 54 个物品 id 完全吻合，说明 EPGS 的物品种类可由内容包校验；但价格/排序/库存仍只能来自抓包【A/C】。

### 5.3 逐端点可数据化裁决

| 端点 | 内容包可提供的 | 裁决 |
|---|---|---|
| High | 无（无 type 0；`RecommendList` 不是商品） | **不可数据化**，必须抓包/夹具 |
| Classic | 无（无 type 5） | **不可数据化**，必须抓包/夹具 |
| Low | 无 LS 商品、无 `lggThreshold`/`shopEndTime` 数据 | **不可数据化**，必须抓包/夹具 |
| EPGS | 54 个物品 id + 首次上架 StartTs；无价格/排序/库存 | **只能校验物品种类**，列表仍需抓包 |
| REP | 20 个物品 id + 首次上架 StartTs；无价格/库存 | **只能校验物品种类**，列表仍需抓包 |
| Social | `CreditUnlockGroup` 可生成干员合同；常规物资池不在内容包 | **只能生成合同部分**，商品池需夹具/算法 |
| GP | `ShopGPDataDict` 880 个 goodId + TabDisplay + 月卡 id；无价格/items | **只能校验目录/页签**，价格和礼包内容需抓包/夹具 |

## 6. 与本仓 `data/shop/*.json` 的逐端点对比

本仓夹具加载自 `crates/dtnext-rules/src/economy/shop.rs:110-190`（12 份静态售卖表），`list_body` 在 `:209-311`。夹具是旧抓包快照，不是内容包生成物。

| 端点 | 抓包本次 | 本仓夹具 | goodId 交集 | 关键差异 |
|---|---|---|---|---|
| High | 54 | 19 | 0 | 夹具窗口在 2023-07/08（如 `HS_1111` 1689796800..1691006399），当前 `retain_open_goods` 全部过滤 → **空列表**；抓包 54 条且有 20 条有限窗口 |
| Classic | 38 | 3 | 0 | 夹具 `KS_1008/KS_2008` 等窗口 2023-07，全部过滤 → **空列表** |
| Low | 37（`number91`） | 28（`number19`） | 0（批次号不同） | 夹具缺 `groupsInfo/shopEndTime/type`，代码固定补 `[]/0/0`；抓包是 `3 组/1796068799/1`；item 有 29 个重合但价格/库存不同 |
| EPGS | 54 | 48 | 48 | 抓包比夹具多 6 个 goodId；48 个 shared 全部 `sortId` 不同（抓包按新活动重排）；价格相同 |
| REP | 24 | 20 | 20 | 抓包比夹具多 4 个；20 个 shared 的 `availCount` 全部不同（如 `good_REP_1` 860 vs 460） |
| Social | 10 | 10 | 0 | 夹具前缀 `SOCIAL20211106`，抓包 `SOCIAL20261112`；item 仅 1 个重合；`costSocialPoint` 113520 vs 11106；`charPurchase.durnar` 6 vs 4 |
| GP | 30 oneTime | 29 oneTime | 26/29 | 夹具缺 4 个新 oneTime（409/410/411/523），多 3 个旧（250/503/1）；levelGP 2 条但 goodId 完全不同（夹具 `GP_freeL_5/GP_L_5`，抓包 `GP_freeL_60/GP_L_50`）；monthly 5 包完全一致；weekly 同 `gW_324` 且空 |

补充：夹具 `HighGoodList.json` 的 `progressGoodList` 有 53 键，抓包 143 键；`ClassicGoodList.json` 8 键，抓包 49 键；夹具 `SocialGoodList.json` 顶层没有 `playerDataDelta`，抓包有；夹具 `GPGoodList.json` 顶层没有 `playerDataDelta`，抓包有。

### 6.1 本仓当前行为与抓包的形状缺口

- **High/Classic**（`shop.rs:229-249`）：以真实窗口过滤，夹具窗口已过期，所以当前线上返回空 `goodList`；`newFlag` 被写成 `[]`，抓包是 `["ES"]`。
- **Low**（`shop.rs:219-228`）：`groupsInfo=[]`、`shopEndTime=0`、`type=0`、`newFlag=[]`，与抓包 `3 组/1796068799/1/["ES"]` 不符；夹具本身是 `number19` 旧批次。
- **EPGS/REP**（`shop.rs:272-284`）：复制夹具、补 `newFlag=[]`；EPGS 抓包没有 `newFlag` 键（客户端类有），REP 抓包是 `["ES"]`；EPGS 少 6 条，REP 少 4 条且库存旧。
- **Social**（`shop.rs:192-207` + `credit_shop.rs:433-485`）：有 `credit-shop-rows.json` 时按日期种子动态生成（`normal_goods` 用 `T2_goods` 命名、随机折扣、`curShopId` 额外字段）；抓包是 `T1_goods/T1_gold/T1_speed`，商品池和折扣分布不同。无 rows 时回退到旧 `SocialGoodList.json`。
- **GP**（`shop.rs:313-437`）：夹具 + `ShopGPDataDict` 目录 + 组/商品时间窗/等级过滤；目录校验覆盖 37/38 抓包 id，但价格/items 来自夹具，oneTime 缺新包、levelGP 与抓包 level 不同。

## 7. `/building/getAssistReport` 与 04:00 日界

### 7.1 抓包形状

【A】`assistReport.json` 顶层：`reports[4]` + `playerDataDelta{modified:{},deleted:{}}`。4 个 `report` 的 `ts`：

客户端 2.7.71 `BuildingAssistReportResponse` 只声明 `List<BuildingDailyReport> reports`，`BuildingDailyReport` 字段为 `ts/manufacture/trading/favor`（B：`Torappu/BuildingAssistReportResponse.cs`、`BuildingDailyReport.cs`）；2.7.91 抓包额外带 `playerDataDelta`，说明 delta 由响应包装层统一注入，不是该业务类字段。

| ts | UTC+8 | 与前一项差 |
|---|---|---|
| 1794427200 | 2026-11-12 04:00:00 | — |
| 1794340800 | 2026-11-11 04:00:00 | -86400 |
| 1794254400 | 2026-11-10 04:00:00 | -86400 |
| 1794168000 | 2026-11-09 04:00:00 | -86400 |

每个 `report` 的字段与本次值（4 天完全相同）：

- `manufacture: Dictionary<string, BuildingManuFactureItemReport>`：`"2002":{count:20,time:95999}`、`"3003":{count:18,time:77760}`。
- `trading: Dictionary<string, BuildingTradingReport>`：`"4001":{count:6000,order:6}`。
- `favor: List<BuildingFavorReport>`：`[{charInstId:1,favorChange:[25570,25570]},{charInstId:35,favorChange:[25570,25570]},{charInstId:14,favorChange:[25570,25570]}]`。

`charInstId` 1/35/14 的 `favorPoint` 在`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json` 中恰好都是 25570，说明 `favorChange` 的第二值是当前信赖值（或至少与之同源）；`favorChange[0]` 与 `[1]` 本次相等，具体累计口径未验证【A/C】。

### 7.2 语义结论

- 4 个 bucket 的边界是**本地（UTC+8）04:00 日界**；不是 `now`，也不是 UTC 00:00。依据：4 个 ts 全部落在 04:00:00，且彼此严格 86400 秒【A】。
- 抓包发生在 11:33，最新 bucket 是「今天 04:00」而不是「昨天 04:00」，说明 bucket 包含当天已结算的数据（至少官方这样返回）。
- 本次 4 个 bucket 内容完全相同，说明这几天的制造/贸易/信赖统计没有变化，或官方对每个 bucket 返回的是同一个「当前快照」；仅凭一份抓包无法区分「按天累计」还是「快照重复」。不能用它证明 `manufacture.count` 只统计当天【C】。
- 官服存档 `syncData.building.assist=[1,35,14,-1,-1]` 只是助战干员/槽位标记，不包含报告；`building.rooms` 的制造/贸易当前状态也不足以反推出 `count/time/order`。即 **报告没有可直接读的存档数据源**，是服务端维护的统计【A/C】。

### 7.3 本仓现状

本仓 `crates/dtnext-shard/src/lib.rs:19440-19451`：

```rust
// 模块 #2：/building/getAssistReport（最近 4 天的空报告）。
for offset in [0i64, -86_400, -172_800, -345_600] {
    reports.push(json!({
        "ts": now + offset,
        "manufacture": {}, "trading": {}, "favor": [],
    }));
}
```

问题：① 偏移是 0/-1/-2/-4 天，少了 -3 天、多了 -4 天；② `ts=now+offset` 不是 04:00 边界；③ 内容全空（官方抓包有数据）。若本切片只修时间桶，至少应改成 `next_daily_boundary` 语义的 04:00 边界 + `[0,-86400,-172800,-259200]`；数据可从 `manufacture/trading/favor` 的真实统计接入，或保持空但形状正确。

参考实现 `D:/develop/DoctorateTs/app/game/modules/building/logic/misc.ts:423-433` 也用了 0/-1/-2/-4 天且全空，是 B 级参考，不应作为官方语义依据【B】。

## 8. 400 参数校验证据

以下均来自 `meta.json.probes` 的真实 HTTP 响应【A】：

| 端点 | HTTP | 响应体（关键字段） | 解释 |
|---|---|---|---|
| `/crisis/getInfo` | 400 | `{"statusCode":400,"error":"Bad Request","message":"\"keys\" is required","validation":{"source":"payload","keys":["keys"]},"code":222}` | 缺 `keys` 数组；官方校验器拒绝 |
| `/templateShop/getGoodList` | 400 | `{"statusCode":400,"error":"Bad Request","message":"\"shopId\" is required","validation":{"source":"payload","keys":["shopId"]},"code":222}` | 缺 `shopId` |
| `/gacha/getPoolDetail` | 400 | `{"statusCode":400,"error":"Bad Request","message":"\"poolId\" is not allowed to be empty","validation":{"source":"payload","keys":["poolId"]},"code":222}` | `poolId` 为空字符串/缺省 |
| `/crisisV2/getGoodList` | 400 | `{"statusCode":400,"error":"Bad Request","message":"server error","code":5525,"msg":"unknown server error","info":"{\"info\":\"crisisV2 system not available\"}"}` | 系统不可用，不是参数校验 |
| `/crisisV2/getInfo` | 400 | 同上 | 系统不可用，不是参数校验 |

客户端 2.7.71 请求类：`CrisisV1GetInfoRequest` 有 `keys` 字段（B：`Torappu/CrisisV1GetInfoRequest.cs`）；`TemplateGetGoodListRequest` 有 `shopId`；`GetPoolDetailRequest` 有 `poolId`。本仓契约当前：

- `CrisisV1GetInfoRequest` 是空结构（`crates/dtnext-contract/src/generated.rs:4117-4129`），空 body 会被接受，和官方「缺 keys 400」不一致；
- `TemplateGetGoodListRequest` 要求 `shopId`（`:6589-6604`），`GetPoolDetailRequest` 要求 `poolId`（`:4568-4585`），请求校验方向正确；但本仓错误体是 `{"status":1,"msg":"...","code":"BAD_REQUEST"}`（`generated.rs:1804/1825`），与官方 `statusCode/error/message/code/validation` 形状不同【B】。
- `crisisV2` 两个请求本仓也是空结构（`generated.rs:4241-4265`）；官方 400 的原因是系统不可用，不能据此反推请求字段。

## 9. 可做性裁决与建议切片

### 9.1 裁决

| 方案 | 可行性 | 说明 |
|---|---|---|
| 纯内容包生成七端点 | **不可行** | 内容包只有目录/展示/锚点，没有价格、items、折扣、库存、轮换 |
| 抓包夹具快照 | **可行** | 本次抓包能完整复现七个端点在当时时点的形状；需接受「快照冻结」，并按需更新 |
| 抓包 + 周期刷新 | **可行** | 需要外部抓包管线；商品窗口/GP 组/Social 日池会随时间变化，需要版本化 fixture 与窗口重算 |
| 官方算法还原 | **部分可行** | Social 日池、Low 批次、High/Classic 轮换、GP 组生成缺少完整规则；仅凭单次抓包无法推导 |

### 9.2 推荐顺序

1. **S1 抓包夹具刷新（最高收益）**：把本次七个 JSON 作为版本化 fixture 导入 `data/shop/`，保留 `playerDataDelta`、`newFlag`、`groupsInfo/shopEndTime/type`、GP 的 monthly/weekly/delta；先让形状对齐，不追算法。
2. **S2 Low 形状修正**：`groupsInfo`、`shopEndTime`、`type`、`newFlag` 不再写死为空/0；批次 `number91` 与抓包 goodId 对齐。
3. **S3 High/Classic 窗口与 newFlag**：使用抓包中的 54/38 条与真实 `goodStartTime/goodEndTime`；不要恢复 D3 的假窗口常驻；`newFlag` 至少回放 `["ES"]` 或在数据源明确后动态生成。
4. **S4 EPGS/REP 补条目**：EPGS 54、REP 24；REP 更新 `availCount`；EPGS 重新按 1..54 排 `sortId`；`newFlag` 按抓包（EPGS 无键、REP `["ES"]`）。
5. **S5 GP 刷新**：oneTime 30 条、levelGP 按抓包 level 50/60、monthly 5 包、`delta.modified.shop.GP.monthly`；继续用 `ShopGPDataDict` 做目录校验（37/38 覆盖，月卡用根字段）。
6. **S6 Social**：当前 `credit_shop.rs` 的随机生成器与官方日池不一致；建议先以抓包为「当日 fixture」回放（或导入官方日池规则），再逐步替换 `normal_goods`；`curShopId` 是否下发需确认（抓包没有该顶层键）。
7. **S7 assistReport**：修正 4 天偏移为 0/-1/-2/-3 天 + 04:00 日界；数据可先保持空（形状正确），后续再接制造/贸易/信赖统计；不要沿用参考实现的 -4 天。
8. **S8 400 形状**：若要完全对齐官服，`crisis/getInfo` 需要补 `keys` 校验；统一错误体是否为 `statusCode/error/message/code/validation` 需要 lead 决定（可能影响客户端错误处理），不建议本切片顺手改。

### 9.3 风险

- 抓包是 `2.7.91`，本仓客户端/契约参考多为 `2.7.71`；EPGS 的 `goodType`、`endTime` 字段在 2.7.71 类里与抓包不完全一致，落地时以抓包 JSON 为准并标版本【B/C】。
- goodId 带月份/日期/批次后缀（`LS_lggShdShopnumber91_*`、`SOCIAL20261112_*`、`GP_gM_96_*`），是服务端生成的；静态 fixture 会很快过期，需要时间窗/版本策略。
- High/Classic 的 `newFlag` 与「哪些商品是新的」可能依赖玩家上次查看时间，单次抓包无法证明；不要把它当成固定 `["ES"]` 硬编码【C】。
- Social 的同物品多 slot、折扣分布、`charPurchase/costSocialPoint` 与玩家状态耦合，抓包回放只能复现该账号该日。
- assistReport 的 4 个 bucket 在该抓包里内容相同，不能据此确定「按天累计」；需要多日抓包或官方文档才能定统计口径【C】。

### 9.4 审计 DEV/MISSING 改判建议（对应 `docs/audit/economy.md` / `building.md` / `battle.md`）

本次抓包足以推翻一批「无官方载荷/字段未知」的审计前提，但**不等于**能实现官方轮换算法。建议按以下口径改判，避免从 DEV 直接跳 OK：

| 审计行 | 现判定 | 本次证据 | 建议 |
|---|---|---|---|
| `docs/audit/economy.md:80` `/shop/getHighGoodList` | DEV（无官方时段轮换） | 54 条完整官方响应、真实 `goodStartTime/goodEndTime`、20 条有限窗口、`newFlag=["ES"]` | 先刷新夹具并修形状，改 **DEV→WEAK**；缺周期生成规则，不能 OK |
| `docs/audit/economy.md:74` `/shop/getClassicGoodList` | DEV（静态 3+8，无轮换） | 38 条官方响应、49 个 progress 键、真实窗口/newFlag | 同上，**DEV→WEAK** |
| `docs/audit/economy.md:75` `/shop/getEPGSGoodList` | DEV（静态 48，不校验活动开关） | 54 条官方响应、`availCount` 全 -1、无 endTime、内容包 54 个物品 id 完全匹配 | 补 54 条并保持永久库存语义，改 **DEV→WEAK**（活动开关仍无数据） |
| `docs/audit/economy.md:82` `/shop/getLowGoodList` | DEV（静态 28，无月度重置投影） | 37 条 `number91`、3 组 `groupsInfo`（0/1490/11990）、`shopEndTime=1796068799`、`type=1`、`newFlag=["ES"]` | 先修形状/批次；轮换仍无算法，**DEV→WEAK** |
| `docs/audit/economy.md:83` `/shop/getRepGoodList` | DEV（静态 20，availCount 抬升不解决刷新） | 24 条、库存 `4..860`、`newFlag=["ES"]` | 补 24 条 + 刷新库存，**DEV→WEAK**；批次周期仍无源 |
| `docs/audit/economy.md:85` `/shop/getSocialGoodList` | OK（日轮换已实现） | 官方当日 10 件与夹具 10 件仅 1 个 item 重合；官方命名 `T1_*`，本仓生成 `T2_goods_*`；官方无 `curShopId` 顶层键；`costSocialPoint=11106` vs 夹具 113520 | **OK→WEAK**（形状基本对，商品池/命名/折扣算法未证实） |
| `docs/audit/economy.md:78` `/shop/getGPGoodList` | OK（官方载荷 + 目录） | 抓包 30 oneTime / monthly 5 包；夹具 29 oneTime、levelGP 值不同；37/38 goodId 由 `ShopGPDataDict` 覆盖 | 判定可保持 **OK**，但需按本次抓包刷新 oneTime/levelGP；月卡 `GP_mCard_1` 由根字段补 |
| `docs/audit/building.md:78` `/building/getAssistReport` | DEV（恒 4 条空报告） | 官方 4 个 bucket 的 ts 为 04:00 日界、偏移 0/-1/-2/-3；字段结构已明；内容无存档源 | 时间桶/形状可修 ⇒ 可降 **WEAK**；真实统计仍无源，不能 OK |
| `docs/audit/battle.md:76` `/crisis/getGoodList` | WEAK（恒空商店） | 本次只抓到 V1 `/crisis/getInfo` 400（要求 `keys`）；未抓 V1 `getGoodList`，且内容包仍无商品目录 | 维持 WEAK 口径；不能因本次抓包改判 |
| `docs/audit/battle.md:92` `/crisisV2/getGoodList` | MISSING（恒空商店） | 本次返回 400 系统不可用，不是成功载荷；内容包仍无危机商品目录 | **维持 MISSING**；400 反而证明「系统不可用」而非「我们有数据可补」 |

另外：`docs/audit/economy.md:92` `/templateShop/getGoodList` 现判 OK，与本次 400（缺 `shopId`）不冲突；`docs/audit/battle.md:77` `/crisis/buyGoods` MISSING 的「无商品目录」根因不因本次抓包改变。

### 9.5 对任务里「12/19/28/3/8/48/20 条」的对应

本报告实测：**12** = `shop.rs` 加载的 12 份静态售卖表；**19/28/3/48/20** = High/Low/Classic/EPGS/Rep 夹具条数；**8** 与 `ClassicGoodList.json` 的 `progressGoodList` 8 键吻合（若审计原意指别的表，请以本报告 §6 实测数字为准）。这些数字都不等于官方抓包条数（54/37/38/54/24）。


## 10. 附：关键文件/行号索引

- 本仓商店读逻辑：`crates/dtnext-rules/src/economy/shop.rs:209-311`（`list_body`）、`:229-249`（High/Classic retain）、`:219-228`（Low 默认值）、`:272-284`（EPGS/REP）、`:313-437`（GP）、`:591-597`（窗口过滤）。
- 信用商店：`crates/dtnext-rules/src/economy/credit_shop.rs:433-485`（`social_good_list`）、`:342-431`（随机物资/折扣）、`:152-155`（`SOCIAL<YYYYMMDD>`）。
- 助战报告：`crates/dtnext-shard/src/lib.rs:19440-19451`（4 个空报告）；契约布局：`contracts/endpoints.json` 的 `building/getAssistReport`（`reports` + `playerDataDelta`）。
- 内容包：`data/pkg/7b477.../schema.json`（`clz_Torappu_ShopClientData` 14 字段、`clz_Torappu_ItemData.ShopRelateInfoList`）、`manifest.json`（索引计数）、`tables/shop_client_table.fbo`、`tables/item_table.fbo`。
- 抓包元数据：`tmp/off2/8c3d577f-774f-4116-9d21-75e2281b122c/meta.json`（probes 的 5 条 400 证据 + 10 条成功响应字节数）。
