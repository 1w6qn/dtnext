# crisisV2 商店与 battleFinish 数据源判定

> 任务：task-94（lead，2026-11-12）。只读调研；本文件是唯一交付，未改产品代码、契约或其它文档，未 git。
> 基线：D:/develop/DoctorateNext HEAD（含切片 158/160 后的 crisisV2 实现）。
> 证据分级：**A** = 本机内容包 / 官方客户端 2.7.71 反编译 / 官服存档直接读取；**B** = 参考实现源码或社区数据夹具；**C** = 由 A/B 推导、尚未运行或抓包验证。

## 0. 结论速览

| 议题 | 裁决 | 依据摘要 | 级别 |
|---|---|---|---|
| crisisV2 商店商品目录/价格/限购 | **内容包无源；不能直接数据化**。若要做，只能引入参考仓库的 B 级数据夹具，或维持空壳/只记录。 | 内容包 63 表无 shop_table，schema 无任何 CrisisV2 商店商品类，全包二进制无 good_cs_/progressGoodList；官服档只有购买计数台账，没有 item/price/availCount。 | A/B |
| getGoodList 三块列表 | **可直接做**，但数据必须另找 B 级夹具；字段形状已由通用客户端响应类 + 参考实现确认。 | `CrisisCommonGetShopDataResponse` 的 permanent/season/progressGoodList；参考 shop.json 有完整条目。 | A/B |
| buyGood 扣费/发奖/限购 | **需补落盘**：补 shop.coin/info/progressInfo 变更、items 发放、请求 `perm` 字段、商品/价格/限购数据。当前只累加购买计数。 | 官服档 shop 台账；客户端 `CrisisBuyShopRequest` 有 goodId/count/perm；`CrisisBuyShopResponse` 有 items。 | A |
| battleFinish 通关判定 | **已做，可直接用**：以 `data`（AES 战报）的 completeState>=3 为唯一判据，缺/坏 data 400 且不消费 pending；不是旧审计所说的忽略战报。 | `crates/dtnext-rules/src/game_modes/crisis.rs:963-1007`；客户端 `CommonFinishBattleRequest.data`。 | A |
| battleLog 作为通关/剩余生命/击杀数据源 | **可解析，但只能作旁证**：base64+zip 的 Journal 能出 WIN/LOSE、remainingLifePoint、killed/missedEnemiesCnt、stageId；没有 completeState/星级，不能替代 data。 | 客户端 `BattleLogger.cs`；LocalArknights rlv2.java 的实测解析实现。 | A/B |
| battleLog 作为 runeCount/commentNew 数据源 | **不能作为权威数据源**：Journal 有 runeList/击杀/生命，但没有赛季解锁数、没有 comment 条件所需的部署/职业/事件统计；runeCount 需赛季存档 + 语义确认，comment 需静态 `commentDataMap` + 战斗统计（更可能来自 `battleData.stats`）。当前代码 commentNew/Old 恒空。 | 客户端类 + `data/crisisV2/cc1.json` 的 commentDataMap + 当前实现。 | A/C |
| 官服档字段形状 vs 本仓 | **有明确缺口**：写错 `currentSeason`（wire 是 `current`）；`shop.info/progressInfo` 未返回；`newRecordTs/nst` 初值 0 vs 官服 -1；契约缺 `data/battleData/perm`。 | 官服档 syncData.json / 1.json + contracts/endpoints.json。 | A |

## 1. 方法与重要前提

1. 本报告以 **HEAD 代码**为准。任务卡所引的旧判据来自 `docs/audit/battle.md:90`（「忽略 battleLog、不校验通关；runeCount=[0,0]」），该行已被当前实现推翻；`docs/research/crisis-spec.md:10-12` 的「V2 battleFinish 不消费战斗数据」同样只适用于参考实现，不适用于本仓 HEAD。
2. 任务卡说的「本仓目前忽略 battleLog、runeCount=[0,0]」只对了一半：`battleLog` 确实只记长度，但真正计分的是 `data`；`runeCount` 已不是 `[0,0]`，而是按本局选中的 rune id 数返回 `[n,n]`（见 §3.3）。
3. 本报告不把参考实现当权威。参考实现与官方客户端/官服档冲突时，以后两者优先；缺失时明确标 B/C。

## 2. crisisV2 商店

### 2.1 内容包：没有任何商品目录（A）

- 内容包路径：`D:/develop/DoctorateNext/data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。
- `manifest.json` 列 63 表：有 `shop_client_table`（普通商店）、`crisis_table`、`crisis_v2_table`，**没有 shop_table**，也没有 crisis 商店表。
- `schema.json`（864,635B）中危机相关类只有 8 个：`clz_Torappu_CrisisClientData`、`CrisisClientData_SeasonInfo`、`CrisisV2AppraiseWrap`、`CrisisV2ConstData`、`CrisisV2SeasonInfo`、`CrisisV2SharedData`、`dict_int_CrisisV2AppraiseWrap`、`dict_string_CrisisV2SeasonInfo`。
- 没有 `CrisisV2SeasonShopInfo`、`CrisisV2LongTermShopInfo`、`CrisisV2SeasonProgressGoodItem` 或任何商品类。`CrisisV2SharedData` 只有 SeasonInfoDataMap / ScoreLevelToAppraiseDataMap / ConstData / BattleCommentRuneData / RecalRuneData；`CrisisV2ConstData` 只有 `shopCoinId`（货币 id），没有商品 id、价格、库存或限购。
- 全包逐文件二进制扫描：`good_cs_` 0 个文件、`CrisisV2SeasonShopInfo` 0、`CrisisV2LongTermShopInfo` 0、`CrisisV2SeasonProgressGoodItem` 0、`progressGoodList` 0、`crisisV2` 0；`ShopCoinId` 仅在 schema.json 出现 1 次。
- 仓库自带的 `data/crisisV2/cc1..cc4.json` 也只有 `info`（seasonId/mapStageDataMap/mapDetailDataMap/seasonConst/achievementDataMap）、`ts`、`playerDataDelta`；其中出现的 `good_cs_` 只是地图奖励节点的 `goodId`，不是商店目录。

**结论**：crisisV2 商店的商品/价格/限购无法从内容包数据化；最多能拿到商店货币 id（`CRS_SHOP_COIN_V2`，当前 `crisis.rs:1239` 已硬编码）。

### 2.2 官服存档：只是购买计数台账，不是商品目录（A）

读取两份官服档：

| 档案 | 路径 | crisisV2 顶层 | shop |
|---|---|---|---|
| 离线档 | `D:/develop/DoctorateNext/tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`（971,634B） | `current=''`、`seasons={}`、`newRecordTs=-1`、`nst=-1` | `coin=1000`；`info` 23 条全 count=0；`progressInfo` 4 个角色 {count:0,order:1} |
| 种子档 | `D:/develop/DoctorateTs/data/user/databases/1.json`（真实档基础） | `current=''`、`seasons` 含 crisis_v2_season_1_1 / 2_1、`newRecordTs=-1`、`nst=-1` | `coin=666`；`info` 49 条、32 条 count>0；`progressInfo` 4 个角色 |

- 离线档 `info` 的精确 id：`good_cs_0_0_skin1..skin9`（9 条）+ `good_cs_0_0_material1..material14`（14 条），合计 23；全部 count=0。**没有** item、price、availCount、startTs/endTs 字段。
- 种子档 `info` 是跨赛季台账：包含 `good_cs_1_1_skin*`、`good_cs_0_0_*`、`cs_01_shop_*`、`cs_02_shop_*`、`good_cs_2_1_skin*/furniture*`；count 表示已购买次数，不是剩余库存。
- 种子档 `shop.progressInfo` 的键与参考实现完全一致：`char_erato_progress`、`char_tuye_progress`、`char_folivo_progress`、`char_bibeak_progress`，值 `{count, order}`。
- 种子档 `seasons` 给出完整赛季记录形状：`permanent{state,scoreTotal,scoreSingle,comment,rune,exRunes,runePack,challenge,reward}`、`temporary{mapId...}`、`social`；`permanent.rune` 有 8 个 FINISH 条目、`exRunes` 6 条、`comment` 3 条。

**结论**：官服档能证明「哪些商品被买过、赛季进度如何」，但不能提供「卖什么、多少钱、限购多少」；它是购买状态，不是商品定义。

### 2.3 客户端协议与字段形状（A/B）

- `Torappu.Network/ServiceCode.cs:611`：`CRISIS_V2_GET_SHOP_INFO = crisisV2/getGoodList`；`:623`：`CRISIS_V2_BUY_GOODS = crisisV2/buyGood`。
- 客户端 C# 侧**没有** `CrisisV2GetGoodListResponse.cs` / `CrisisV2BuyGoodResponse.cs`（文件不存在）；V2 商店页面 `Torappu.UI.CrisisV2/CrisisV2ShopState.cs` 的网络方法 `_SendGetInfo` 被 Cpp2IL 恢复为空壳，实际请求大概率在 Lua/hotfix 侧。
- 可用的通用响应类 `Torappu/CrisisCommonGetShopDataResponse.cs:7-19`：`: PlayerDeltaResponse`，字段 `List<CrisisLongTermShopItemData> permanent`、`List<CrisisSeasonShopItemData> season`、`Dictionary<string,List<CrisisProgressShopItemViewModel>> progressGoodList`。契约 `permanent/season/progressGoodList` 与它一致（B）。
- 通用请求类 `Torappu/CrisisBuyShopRequest.cs:6-15`：`string goodId`、`int count`、`int perm`；当前契约只声明 `good_id/count`，**缺 `perm`**。`perm` 的精确语义（0/1 区分常驻/赛季商店？）未见客户端调用点，标 C。
- 响应类 `Torappu/CrisisBuyShopResponse.cs:7-11`：`: PlayerDeltaResponse`，`List<RewardItemModel> items`；契约的 `items/playerDataDelta` 形状正确，但当前规则层 `items` 恒空。
- 商品条目类（均位于 `Torappu/`）：
  - `CrisisV2LongTermShopInfo.cs:6-50`：goodId、seasonId、ItemBundle item、progressGoodId、title、long itemSupplyTime、CrisisV2GoodType goodType、slotId1、slotId2、price、availCount。
  - `CrisisV2SeasonShopInfo.cs:6-50`：goodId、displayName、slotId、startTs、endTs、goodType、rarity、item、progressGoodId、price、availCount。
  - `CrisisV2SeasonProgressGoodItem.cs:6-22`：goodId、order、price、item；LongTerm 版另有 displayName。
  - `CrisisV2GoodType.cs:8-16`：StringEnumConverter，NONE/NORMAL/PROGRESS（线上必须字符串）。
- 官方 wire 上 `getGoodList` 的响应形状因此可确定为三块列表 + playerDataDelta；但**商品内容从哪来**客户端没有内置，必须服务端下发。

### 2.4 参考实现：有完整商品数据，但只是 B 级夹具

- `D:/develop/ref/opendoctoratepy-ex-public/server/crisis.py:241-245` 的 `crisisV2_getGoodList()` 直接返回 `data/shop/shop.json` 的 `crisisV2` 对象；`buyGood` 在 `:404-405` 直接返回 `{},202`（纯 stub）。
- `D:/develop/ref/opendoctoratepy-ex-public/data/shop/shop.json`（1,091,566B）的 `crisisV2` 结构：`permanent` 47 条、`season` 22 条、`progressGoodList` 4 个角色各 6 档、`playerDataDelta`。
  - permanent 样例 `good_cs_4_1_skin1`：seasonId=`crisis_v2_season_4_1`、item=`char_366_acdrop@summer#21`、goodType=NORMAL、slotId1=410、slotId2=2、price=2000、availCount=1、itemSupplyTime=1756324800。
  - season 样例 `cs_04_shop_1`：slotId=1、startTs=1755158400、endTs=1756324799、goodType=NORMAL、rarity=unusual、item=`30155`×1、price=200、availCount=2。
  - 默认 0_0 商品样例：`good_cs_0_0_skin1` 到 `skin9` 各 price=980/availCount=1，item 是时装；`material1..14` 为 price=750 或 200、availCount=4 的材料；另有 4 个 PROGRESS 条目（`good_cs_0_0_erato/tuye/folivo/bibeak`，price=0、availCount=0、progressGoodId 指向 char_*_progress）。
  - `char_bibeak_progress` 6 档：order 1..6，price 980/60/80/100/120/130，item 为 `char_252_bibeak` 及信物。
- 覆盖度实测：离线档 23 个 shop.info id **全部**能在参考目录中找到（23/23）；种子档 49 个中命中 26 个，缺 23 个，缺的是旧赛季 `cs_01_shop_*`（7 个）与 `cs_02_shop_*`（16 个）的临时商店条目。结论：夹具覆盖默认 0_0 常驻商店完整，但不是所有历史赛季的完整目录。
- 其它参考实现：`OpenBachelorS/src/openbachelors/bp/bp_crisisV2.py:54-64` 的 getGoodList 恒回空 permanent/season/progressGoodList；`DoctoratePy/server/crisis.py` 只有 V1 93 行，无 V2。即只有 opendoctoratepy 有可用的 V2 商品夹具。

### 2.5 商店裁决

1. **纯内容包数据化：无源，不可做**（A）。
2. **用参考夹具做：工程可做，但只能标 B 级、非官方权威**。建议单独落 `data/crisisV2/shop.json`（或等价 JSON），不要写进内容包，不要伪装成官方数据；并在文档/代码注释标注来源与版本。
3. 若做完整购买，至少需要：
   - 状态：`shop.coin` 扣减、`shop.info[{id,count}]` 幂等累加、`shop.progressInfo{char_progress:{count,order}}` 推进；
   - 请求：补 `perm`（int）；
   - 响应：`items` 发奖（`RewardItemModel`/ItemBundle 同现有 grant 管线），并保证 `playerDataDelta` 与 `items` 同源；
   - 校验：商品存在、count>0、coin 足够、availCount/限购、progress 顺序、赛季/时间窗口。
4. 当前 `v2_buy_good` 只做 `record_purchase`（`crisis.rs:1219-1237`），没有扣费、发奖、限购；`getGoodList` 恒空（`:1213-1216`）。这是明确的未实现缺口，不是「官方无数据」就能解释的。

## 3. crisisV2 battleFinish

### 3.1 客户端请求与响应（A）

- `Torappu/CrisisV2BattleFinishRequest.cs:6-17`：`: CommonFinishBattleRequest, IFinishBattleWithLog { string battleLog; }`。
- `Torappu/CommonFinishBattleRequest.cs:141-147`：`string data`（AES 加密战报）、`BattleDataInRequest battleData`；`BattleDataInRequest`（`:33-37`）有 `Dictionary<string,string> stats` 和 `completeTime`。
- `Torappu/CrisisV2BattleFinishResponse.cs:7-44`：mapId、scoreRecord、scoreCurrent、isNewRecord、commentNew、commentOld、runeCount、ts、runeIds。
- 现有契约 `contracts/endpoints.json:10913-10926` 的 battleFinish body 只声明 `battle_log`，**没有 `data` 和 `battleData`**；这是契约缺口，虽然 `crates/dtnext-net/src/server.rs:3990-4005` 已从原始 body 只读提取 `data` 并透传给 shard。

### 3.2 battleLog 的真实结构（A/B）

- `Torappu.UI/AutoBattleConvertUtil.cs:20-96`：`BattleLog{campaignOnlyVersion, timestamp, BattleLogger.Journal journal, BattleLogMeta battleMeta}`。
- `Torappu.Battle/BattleLogger.cs:181-240`：`Journal.Metadata{standardPlayTime, GameResult gameResult, saveTime, remainingCost, remainingLifePoint, killedEnemiesCnt, missedEnemiesCnt, levelId, stageId, validKilledEnemiesCnt}`；`Journal` 还有 `List<CharInfo> squad`、`List<LogItem> logs`、`randomSeed`、`List<string> runeList`。
- `Torappu.Battle/BattleController.cs:57-65`：`GameResult{NOT_YET=0, WIN=1, LOSE=2}`。
- 格式：`battleLog` 是 Base64 编码的 ZIP（PK 头）；解压后第一 entry 是 JSON，`journal.metadata` 可读。参考实现 `LocalArknights/src/main/java/com/hypergryph/arknights/game/rlv2.java:2360-2381` 的 `parseBattleLog` 就是这么做的：Base64→ZIP 校验 `0x50 0x4b`→读 entry→`root.journal.metadata`；`:2195-2205` 用它判 `gameResult==1`、取 `killedEnemiesCnt`、`missedEnemiesCnt`、`remainingLifePoint`、`stageId`。

**能拿到的**：WIN/LOSE、剩余生命、击杀/漏怪、关卡 id、出战干员（squad）、操作日志（logs）、本局 runeList。
**拿不到的**：completeState/星级（data 才有）、comment 条件所需的部署数/职业构成/事件使用等统计（`metadata` 没有；更可能在 `battleData.stats`）、赛季解锁进度。

### 3.3 本仓 HEAD 的真实实现（A，纠正旧判据）

代码位置：`crates/dtnext-rules/src/game_modes/crisis.rs`。

- `:941-942`：`CRISIS_V2_COMPLETE_RANK = 3`（只有 3 星/完整通关才计分）。
- `:944-961` `v2_report_rank`：把 `data` 按 AES-128-CBC 解密（key=md5(`pM6Umv*^hVQuB6t&` + 登录时间戳)，hex 末 32 位为 IV），取 `completeState`；优先用 battleStart 快照的 loginTime，回退当前 pushFlags.status。
- `:963-1007` `v2_battle_finish`：缺 `data` → 400「危机合约V2战斗数据缺失」；解密失败 → 400「危机合约V2战斗数据解密失败」且不消费 pending；`battleLog` 只写长度日志（`:999-1005`）；`completeState >= 3` 才 `v2_settle(cleared=true)`，否则消费上下文但不写分。
- `:1023-1204` `v2_settle`：`scored = compute_v2_score(detail, rune_slots)`；`:1071-1078` `rune_count = scored.rune_ids` 中非空数量，响应 `[n,n]`；写 scoreSingle/scoreTotal、challenge、runePack、reward、newRecordTs。
- `crates/dtnext-shard/src/lib.rs:7859-7914`：组装 10 个业务字段 + delta；commentNew/Old 传 `b[]`（`:7909-7910`），ts=now。
- WAL：`:7885-7892` 落 `{mapId,runeSlots,cleared}`；重放 `:12042-12046` 按 cleared 结算，不重新解密。

**纠正**：
- 旧审计说「忽略 battleLog、不校验通关」——battleLog 仍不参与计分，但「不校验通关」已过时，HEAD 用 `data` 校验 completeState。
- 旧审计说「runeCount=[0,0]」——HEAD 返回 `[n,n]`（n=本局 rune_ids 非空数），不是 0；但该语义是否官方正确仍待验证（见 §3.4）。
- 旧审计说 commentNew/Old=[]——仍然正确；当前没有评论结算逻辑。

### 3.4 runeCount / commentNew 的语义与数据源（A/C）

- `runeCount` 是 `List<int>` 两元；客户端结算界面 `Torappu.UI.CrisisV2/CrisisV2BattleFinishView.cs:138-193` 的 Cpp2IL 代码严重错乱（把字段赋成 TypeHandle），不能作为可靠语义来源；`CrisisV2SettleViewModel.cs:404-410` 只是把 `runeCountCurrent > runeCountOld` 当作 `isNewComplete`（仅 PERMANENT），历史页 `CrisisV2AchievementHistoryState.cs:257-280` 则用 `selectSeason.runeCount` 同时填 old/current。
- 参考实现口径也不一致：`OpenBachelorS/.../bp_crisisV2.py:245-256` 返回 `runeCount=[0,len(rune_lst)]`（rune_lst=本局从 mapId/node 解析出的 rune 列表），opendoctoratepy 返回 `[0,0]`，本仓返回 `[n,n]`。**没有官服真机抓包可裁决**；不要把任何一个参考实现当权威。
- 保守解释：`runeCount` 至少是「与 rune 使用/解锁相关的两元整数」，正确值应由 `battleStart` 的 runeSlots + 赛季 `permanent.rune/exRunes` 或 `temporary.map.rune` 状态计算；`battleLog.journal.runeList` 只能给出本局使用的 rune id，无法给出 old/current 两个口径，因此**不能作为 runeCount 的权威数据源**。
- `commentNew/Old`：静态 `data/crisisV2/cc1.json` 的 `mapDetailDataMap[map].commentDataMap` 有 22 条评论条件，类型包括 KillWithSpecSlot、PassWithEventLess、PassWithDimensionScoreMore、PassWithDeployLess/More、PassWithSpecProf、PassWithAttrExistMore、PassWithAttrAllLess；其中一部分只看本局 6 维得分/选中的 rune（可由 `compute_v2_score` 得到），另一部分需要部署数、职业构成、事件使用等战斗统计，`journal.metadata` 没有。`battleData.stats`（Dictionary<string,string>）更可能是这些统计的载体，但客户端/参考实现都没有给出 key 映射；**当前没有可靠数据源，需补契约字段 + 逐条件映射 + 抓包验证**。
- 赛季 `permanent.comment` 是已达成评论的持久列表；实现 commentNew/Old 还要比较「赛前评论集合」和「本局新达成集合」，并处理去重/顺序。

### 3.5 battleFinish 裁决

1. **计分/通关：已做，不建议再改判据**。`data` 是唯一权威，`battleLog` 不应替代它；battleLog 只可作为反作弊/日志旁证（且需要新增 zip 解析依赖或自带解压实现）。
2. **battleLog 接入为可选增强，不是本切片的必需项**：接入后能补 WIN/LOSE、剩余生命、击杀/漏怪、关卡 id 的日志/校验；不能补 completeState、comment、runeCount。
3. **runeCount：需补语义验证**，不要直接把 `[n,n]` 当官方正确；若要修，先定口径（本局使用数/赛季解锁数/old-new），再用官服抓包或客户端 UI 反编译验证。
4. **commentNew/Old：当前无可靠数据源**；要实现必须先补 `battleData.stats`（契约+net 透传）并逐条映射 `commentDataMap` 条件，属于独立切片。

## 4. 官服档 vs 本仓字段表

| 字段 | 官服档 | 本仓 HEAD | 判定 |
|---|---|---|---|
| crisisV2 顶层 | current/seasons/shop/newRecordTs/nst | 同 + 额外 currentSeason | 多写未知键；客户端只认 current |
| current | 字符串，离线档与种子档均 `''` | `ensure_crisis_v2_root` 初始 `''`，但 `v2_get_info` 写 `currentSeason=seasonId`（`crisis.rs:895`） | **写错键名**，高置信；在季时客户端读不到 current |
| shop | `{coin,info,progressInfo}` | `ensure_crisis_v2_root` 初始 `{coin:0,info:[],progressInfo:{}}`（`:620`） | 形状对，初始值/内容缺 |
| shop.coin | 1000（离线）/666（种子） | 0 | 初值不同；可从奖励入账，但没有购买扣减 |
| shop.info | 23 条全 0（离线）/49 条（种子），只有 id/count | 初始 []；`record_purchase` 只累加 | 缺商品目录与初始台账 |
| shop.progressInfo | 4 个 char_*_progress {count,order} | 初始 {} | 缺初始进度；购买推进未实现 |
| newRecordTs/nst | -1/-1 | 0/0（`:621-622`） | 初值不同；客户端可能以 <=0 判无记录，风险低但应统一 |
| seasons | 离线空；种子含 1_1/2_1 完整记录 | `ensure_v2_season` 近似补齐 permanent/temporary/social | 字段形状大体对；state 用 0/1 数字（官服也是 1） |
| battleFinish 请求 | data + battleData{isCheat,completeTime,stats} + battleLog | 契约只声明 battleLog；net 从原始 body 读 data，不读 battleData | 契约缺口；实现已用 data |
| buyGood 请求 | goodId/count/perm | good_id/count | 缺 perm |
| battleFinish 响应 | 9 个业务字段（mapId..runeIds） | 契约 10 业务字段（多 result）+ delta；helper 组装 | result 是兼容字段，可保留；其余 9 个已对齐 |

## 5. 建议切片与优先级

### 5.1 商店（按代价从低到高）

- **S1（低，建议先做）**：把参考 `data/shop/shop.json` 的 `crisisV2` 子集导入本仓 `data/crisisV2/shop.json`（B 级来源），实现 `getGoodList` 返回三块列表；只读，不涉及发奖。可先覆盖默认 0_0 常驻商店（23/23 覆盖率已验证）。
- **S2（中）**：实现 `buyGood` 的请求 `perm`、coin 扣减、`shop.info` 幂等累加、`progressInfo` 推进、`items` 发放；需要 item grant 管线与 `playerDataDelta` 同源。
- **S3（高）**：补齐旧赛季 `cs_01/cs_02` 等缺失商品（当前参考夹具没有），否则只支持默认/近季商店。
- **不做**：把商品数据塞进内容包或冒充官方数据；内容包无此数据（A）。

### 5.2 battleFinish

- **S1（低）**：修 `currentSeason` → `current`（`crisis.rs:895`），统一 `newRecordTs/nst` 初值 -1；这是与官服档字段对齐的最便宜改动。
- **S2（低）**：契约补 `data`/`battleData` 字段（至少 data），避免未来 net 严格解析后丢失战报；当前实现已从原始 body 读取，可先只补契约。
- **S3（中，可选）**：battleLog 解析为旁证（zip+base64），不参与计分；如果要做，建议只在 tracing/审计使用，不改响应。
- **S4（高，独立）**：`runeCount` 口径修正 + `commentNew/Old` 实现；需要官服抓包/客户端 UI 验证，且 comment 需要 `battleData.stats` 映射，不建议和商店切片混做。

## 6. 未验证 / 未决清单

1. 官方 `getGoodList` 的真实响应样本（抓包）未取得；当前形状来自通用客户端类 + 参考实现（A/B）。
2. `CrisisBuyShopRequest.perm` 的精确语义（0/1 还是其它）未验证；参考实现忽略该字段（C）。
3. 官方 `runeCount` 两元语义未验证：本仓 `[n,n]`、OpenBachelorS `[0,n]`、opendoctoratepy `[0,0]` 三者不一致（C）。
4. `commentNew/Old` 的条件映射与 `battleData.stats` key 未验证；当前没有实现（C）。
5. `battleLog` 的 ZIP/JSON 结构来自客户端类 + LocalArknights 的 rlv2 解析实践；crisisV2 的真实 battleLog 样本未取得（B/C）。
6. 内容包是否有其它隐藏的 live-ops/热更商店数据未验证；63 表与全包二进制扫描均未发现（A 的否定证据，但不排除运行期热更）。
7. `current` 在官方何时被写为非空（赛季 active）没有官服档样本；只能确认字段名与客户端 wire 映射（A/C）。

## 7. 关键文件索引

- 内容包：`D:/develop/DoctorateNext/data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793/manifest.json`、`schema.json`、`crisis_v2_table`。
- 本仓实现：`crates/dtnext-rules/src/game_modes/crisis.rs`（`:612-624` 根节点、`:881-899` getInfo、`:941-1007` battleFinish、`:1023-1204` settle、`:1213-1237` 商店）；`crates/dtnext-shard/src/lib.rs:7776-7970`；`crates/dtnext-net/src/server.rs:3984-4017`。
- 契约：`contracts/endpoints.json:10902-10926`（battleFinish）、`:11033-11071`（getGoodList）、`:11122-11171`（buyGood）。
- 客户端：`D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/` 下的 `CrisisCommonGetShopDataResponse.cs`、`CrisisBuyShopRequest.cs`、`CrisisBuyShopResponse.cs`、`CrisisV2*ShopInfo.cs`、`CrisisV2BattleFinish*.cs`、`CommonFinishBattleRequest.cs`；`Torappu.Battle/BattleLogger.cs`。
- 官服档：`D:/develop/DoctorateNext/tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`、`D:/develop/DoctorateTs/data/user/databases/1.json`。
- 参考实现：`D:/develop/ref/opendoctoratepy-ex-public/server/crisis.py`、`D:/develop/ref/opendoctoratepy-ex-public/data/shop/shop.json`、`D:/develop/ref/OpenBachelorS/src/openbachelors/bp/bp_crisisV2.py`、`D:/develop/ref/LocalArknights/src/main/java/com/hypergryph/arknights/game/rlv2.java`。
