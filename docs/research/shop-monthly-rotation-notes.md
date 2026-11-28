# 商店月度轮转语义与 LS.curShopId 月份映射（切片 152 调研）

> 由 `tmp/s152/shop-notes.md` 归档进 docs（task-80 / opd-research）；对拍现场与修正见 [official-save-alignment.md](official-save-alignment.md)。


> 背景：切片 152 用官服真实存档（tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json，2026-11-11T17:52:58Z 抓取）作 seed，
> 首次 /account/syncData 对拍出现 shop 47 条差异（全部来自 shop.HS.info 被清空）。本文件只做调研取证，不改代码/契约/docs。
> 证据等级：[实测]=官方抓包/真实存档内容；[统计]=存档或数据文件统计；[读码]=参考实现/本仓代码；[推断]=由前两者推导。

## 一、结论先行

**A. LS.curShopId 映射**
1. 编号公式确认：`N = (year-2019)*12 + month - 4`（等价 `(年-2019)*12 + (月-5) + 1`，month 为 1-based，北京时间）。
   2026-11 → **91**，2026-10 → **90**。三条独立锚点见 `二.1，其中最关键的是**官方 getLowGoodList 抓包**（2026-11-08 抓）：
   groups=`lggShdShopnumber91_Group_1..3`、shopEndTime=1796068799（=2026-12-01 03:59:59 UTC+8）。[实测]
2. 谁递增：**服务端在 /shop/getLowGoodList 请求时按服务器当前时间计算 N 并随响应下发**（返回当期 groups/goodId、
   shopEndTime=下月 1 日 04:00−1 秒、groupsInfo，并通过 playerDataDelta 更新 `LS.curShopId/curGroupId/info`）；
   客户端只负责持久化，syncData/登录**不会**推进它。[推断，依据见 `二.2]
3. 递增时刻：每月 **1 日 04:00（UTC+8）之后第一次列表请求**。04:00 边界有两条实证：上述 shopEndTime=…03:59:59；
   以及官服存档在本地 2026-11-12 01:52 时 SOCIAL.curShopId=SOCIAL20261111（若 00:00 边界应为 20261112），
   status.lastRefreshTs=2026-11-11 05:00:37 UTC+8。[实测]
4. **N=90 在 2026-11 应解读为「2026-10 周期的商店」**，即该账号自 11-01 04:00 后没请求过资质凭证区列表，官服存档里的编号
   **落后一个周期**——不是公式差一。另一账号 11-08 的 getLowGoodList 抓包已经返回 91，两者不矛盾（列表请求才推进）。
5. 因此：**绝不能用「curShopId 与当前日期差」判定跨月/清档**（s152 误清 HS.info 的根因）；curShopId 只能当「info 所属周期」的线索。

**B. 月度重置到底改什么**
1. 资质凭证区 LS：**清空 info 为 []** 并更新 curShopId/curGroupId（LS 商品 goodId 是月编号 `LS_lggShdShopnumber<N>_<slot>`，
   旧月条目不可复用）。不保留 count=0 结构项——官方档 LS.info 就是 []。[实测/读码]
2. 高级凭证区 HS：**不能整块清**。官方档 HS.info 31 条 = 30 条 count=0 的常驻皮肤结构项（HS_31001..31030，item.type=CHAR_SKIN，
   goodEndTime=-1）+ HS_2086 count=1（历史购买，跨周期保留）；HS.progressInfo 也保留（AAA17 order4 / AAA39 order3 / AAA55 order5 / OLD1-4）。
   月度只刷新「寻访凭证/十连、加急许可、模组数据块」等（PRTS 原文，本仓 shop_buy.rs:433-446 已引用），
   干员合同 HS_1xxx 随常驻标准池轮换（约 2 周一个新 id），皮肤常驻。**整块 HS.info=[]/progressInfo={} 会洗掉常驻购买记录**。[实测]
3. 通用凭证区 CLASSIC：**不能整块清 info**。官方档 CLASSIC.info 30 条 = KS_6001..KS_6030 常驻皮肤（CHAR_SKIN，price 400，
   goodEndTime=-1），progressInfo 保留 OLD1-4；月度只刷「中坚寻访凭证/十连」这类 progress 商品。官方 2026-11 抓包 CLASSIC 共 37 件
   = KS_1xxx/2xxx 干员 + KS_5xxx + KS_6xxx 30 皮肤。[实测]
4. 采购凭证区 ES：只有 ES_xShdShopMonth*（模组数据块）按月初刷新（本仓已实现）；Perm/Temp/批次无固定周期。[读码/推断]
5. info 条目由谁写：LS/ES/SOCIAL/REP/EPGS/FURNI/CASH 的 info **只记录已购买项**（官方 LS.info=[]、ES 2 条、SOCIAL 3 条）；
   HS/CLASSIC 的 count=0 条目是**客户端初始玩家数据里的常驻商品结构项**（level-1 官方新号模板 defaultSyncData.json 就带 HS 29 条、
   CLASSIC 29 条 count=0），不是购买才写；购买时把对应条目 count 累加/置 1。商品表更新后客户端会补新结构项
   （官方档比 10 月模板多出 HS_31030 / KS_6030），旧条目不清。[实测/统计]

## 二、A 的证据链

### 1. 编号公式的三个锚点
| 锚点 | 数据 | 结论 |
| --- | --- | --- |
| 官方 getLowGoodList 抓包（2026-11-08 落盘） | ref/LocalArknights/LocalArknights_rootlocation/data/shop/LowGoodList.json：groups=[lggShdShopnumber91_Group_1, _Group_2, _Group_3]，shopEndTime=1796068799（2026-12-01 03:59:59+08），37 件 LS_lggShdShopnumber91_1..37，groupsInfo 阈值 0/1490/11990，type=1 | 2026-11 当期 = **91**，公式 -4 [实测] |
| 参考实现数据（2026-10 版） | ref/opendoctoratepy-ex-public/data/shop/shop.json 的 low 分组 = lggShdShopnumber90_Group_1..3；同文件 GP monthlyGroup gM_95.startDateTime=1790798400（=2026-10-01 04:00+08） | 90 = 2026-10 [统计] |
| 本仓旧夹具 | D:/develop/DoctorateTs/data/shop/LowGoodList.json 固定 lggShdShopnumber19_*；同项目 docs 记为约 2020-11 数据 | 19 = 2020-11，公式 -4 一致 [读码/文档] |
| 反例排除 | 官服 2026-11-11 存档 LS.curShopId=lggShdShopnumber90 | 90 = 2026-10，属**落后存档**而非公式差一（若公式 -5 则 11 月应为 90，与 11-08 抓包 91 冲突）[实测] |

交叉验证（HS 进度商品编号）：抓包 HS_3091 的 progressGoodId=AAA90、goodStartTime=1793476800=2026-11-01 04:00+08；
按参考实现 progressGood_id = 12*(year-2019) - 5 + month = **90** ✓，与 LS 的 91 各用各的公式，互不矛盾。[读码/实测]

### 2. 谁/何时递增
- 官方抓包（11-08）返回 91 且带动态 shopEndTime，说明当期值与结束时间由**服务端按请求时刻**生成；
  同时在 11-08 抓的 GoodPurchaseState.json 里另一账号仍是 LS_lggShdShopnumber90_* 的购买计数 → 不同账号按各自「最后请求时间」停在旧周期。[实测]
- 官服 11-11 存档 status.lastOnlineTs=抓取时刻、status.lastRefreshTs=2026-11-11 05:00:37+08（登录即刷新日数据），
  但 LS 仍 90 → 登录/syncData 不推进 LS 编号。[实测]
- 参考实现同构：DoctoratePy server/shop.py:216-320（注释 ShopNumber = 12n + (m-5) + 1，:244 公式，:296-301 发现编号不同则写 curShopId/curGroupId、清 info 并返回 delta）；
  DoctorateTs app/game/modules/shop/logic/low-high.ts:57-90（同公式；它另做了「从商品表反推 id」的兜底，是对旧静态表的适配，不是官方语义）。[读码]

### 3. 对本仓的含义
- s152 首同步的正确行为：**syncData 按存档原样返回，不做月度轮转**（当前 refresh_monthly_shop 首见无月键只记基线，
  已经做到；run.log 最新一跑 shop 已 0 diff）。[实测]
- 列表端点应承担官方语义：/shop/getLowGoodList 时按当前时间生成当期 N、更新 curShopId/curGroupId/info（与 s152 目标不冲突，因为首同步只走 syncData）。
  当前 crates/dtnext-rules/src/economy/shop.rs:211-220 的 Low 分支直接 clone 静态表并写 shopEndTime=0, groupsInfo=[], type=0，
  与官方响应形状不符，也没有当期化。[读码]

## 三、B 的证据细节

### 1. 各分区的官方档现状（tmp/off 官服存档，2026-11-11）
| 分区 | 关键内容 | 判定 |
| --- | --- | --- |
| LS | curShopId=lggShdShopnumber90、curGroupId=..._Group_1、info=[]、lggCostTotal=0 | 清空型；编号落后不影响 info 为空 |
| HS | curShopId=空；info 31 条 = HS_31001..31030（全 count=0，皮肤）+ HS_2086（count=1）；progressInfo 7 key（AAA17 order4、AAA39 order3、AAA55 order5、OLD1-4 count0/order1） | 常驻结构项 + 历史购买**保留** |
| CLASSIC | info 30 条 KS_6001..KS_6030 全 count=0；progressInfo OLD1-4 | 常驻结构项保留 |
| ES | curShopId=xShdShopnumber2、info 2 条已购（count 56/1）、lastClick=1724069905(2024-08-19) | 只记已购，长期不轮换 |
| SOCIAL | curShopId=SOCIAL20261111、info 3 条当日已购 | 每日轮换（已按 04:00 实现） |

### 2. 常驻结构项来自初始玩家数据（关键证据）
- ref/LocalArknights/LocalArknights_rootlocation/data/defaultSyncData.json：**level=1、lastRefreshTs=0 的新号模板**，
  shop.HS.info=29 条 count=0（HS_31001..31029）、shop.CLASSIC.info=29 条 count=0（KS_6001..KS_6029）、
  shop.LS/ES/SOCIAL 的 info 都是 []、curShopId=空。→ count=0 条目不是购买记录，也不是月度重置产物。[实测]
- 官方 11-11 档比该模板多 HS_31030 / KS_6030（2026-11 商品表 30 件皮肤，见下）→ 结构项随商品表版本补齐。[统计/推断]
- 官方 2026-11 抓包商品类目（LocalArknights data/shop/HighGoodList.json 53 件、ClassicGoodList.json 37 件）：
  - HS：30 件 HS_31xxx 皮肤（CHAR_SKIN、goodEndTime=-1）+ 4 件 CHAR（HS_1xxx/2xxx，随标准池约 2 周轮换，如 HS_1196 start 2026-10-22 04:00）
    + 19 件 progress/材料类（含 HS_3091→AAA90、HS_19044→CCC90、HS_30001..4→OLD1..4）；[实测]
  - CLASSIC：30 件 KS_6xxx 皮肤（400 通用凭证）+ 干员（KS_1xxx/2xxx）+ KS_5xxx。[实测]

### 3. 月度刷新对象的官方口径（PRTS，已被本仓 shop_buy.rs:433-446 引用）
- 高级凭证区：「寻访凭证/十连寻访凭证、中坚寻访凭证/十连中坚寻访凭证、加急许可和模组数据块的刷新时间：每月 1 日 4:00」；
  干员/信物随常驻标准寻访池更换；皮肤常驻。
- 通用凭证区：「中坚寻访凭证/十连中坚寻访凭证每月 1 日 4:00 清除购买记录」。
- 资质凭证区：「每月 1 日 4:00 清空购买记录并重置库存」（全部商品按月换批次）。
→ 结论：官方「月度重置」是**按商品粒度换库存/进度**，不是整块数组清空；常驻商品的购买记录（皮肤）永久保留。

### 4. info 条目写入者
- 购买写入：LS/ES/SOCIAL/REP/EPGS/FURNI 等只有购买过的 good 才有 info 条目（官服档可直接验证）。[实测]
- 结构项：HS/CLASSIC 的常驻商品 count=0 条目由客户端初始玩家数据携带（新号模板证据），商品表更新时由客户端补项。[实测/推断]
- progressInfo：购买档位推进写入；旧月份 key（AAA17/AAA39/AAA55/OLD*）跨月保留不清。[实测]

## 四、对本仓「3 处待定修法」的建议

1. **触发点：轮转从 syncData 移到列表端点，syncData 保持只读。**
   保留「首见无月键只记基线、不清档」；把 refresh_monthly_shop 从 crates/dtnext-shard/src/lib.rs:4619（syncData）与 WAL 重放
   lib.rs:11463 的路径上移出，改在 /shop/getLowGoodList（及 HS/CLASSIC/ES 列表）处理前执行，并在响应 delta 里带出
   shop.LS（curShopId/curGroupId/info）。理由：官服 11-11 存档证明登录不推进编号，11-08 抓包证明列表请求会换成当期 91。

2. **重置范围：LS 全清；HS/CLASSIC 改为定向重置，严禁整块清空。**
   - LS：info=[]，并按当期生成 curShopId/curGroupId/groups（数据见修法 3）。lggCostTotal 不定，建议保留。
   - HS：不要 HS.info=[] / HS.progressInfo={}。只处理当月刷新商品：当月 progressGoodList 的 AAA/BBB/CCC key（当月 id 归零 order=1/count=0；
     旧 key 保留）、模组数据块 good 的 info count 归零；皮肤（HS_31xxx）与干员合同（HS_1xxx，随池轮换）不动。
   - CLASSIC：只清当月中坚寻访凭证的 progress key；info（KS_6xxx 皮肤购买记录）不动。
   - ES：保持现状（只清 ES_xShdShopMonth*）。
   依据：官服档 HS.info 31 条/CLASSIC.info 30 条 + level-1 模板结构项 + 皮肤 goodEndTime=-1。

3. **LS 列表当期化（数据 + 响应形状）。**
   响应字段对齐官方抓包：groups=[lggShdShopnumber<N>_Group_{1,2,3}]、goodId=LS_lggShdShopnumber<N>_<slot>、
   shopEndTime=下月 1 日 04:00−1、groupsInfo=[{groupId,lggThreshold:0/1490/11990}]、type=1、newFlag=[]、playerDataDelta；
   N=(year-2019)*12+month-4（04:00 边界）。**数据面**：本仓 data/shop/LowGoodList.json 仍是 lggShdShopnumber19 旧表（28 件），
   需换当期表：官方 2026-11 抓包为 91 版 37 件（LocalArknights 数据文件可直接对照），2026-10 参考 90 版 28 件（opd-py shop.json）。
   若暂缺当期数据，建议至少：groups/curShopId 用当期 N、goodList 去掉旧 id 前缀、shopEndTime 按公式算，避免客户端按旧 id 判过期。

## 五、未验证 / 风险

1. 官方 getLowGoodList 响应的 playerDataDelta 实际内容未直接观测（LocalArknights 抓包 delta 为空，可能是未跨月账号或抓包时被裁剪）；
   「列表请求写档」是 [推断]，建议实机抓一次跨月首开商店的响应确认。
2. 各分区月刷新是否同一 04:00 边界：HS/CLASSIC 商品 goodStartTime 均为 04:00 整（HS_1196 start 2026-10-22 04:00+08），与 LS shopEndTime 03:59:59 一致，
   但 SOCIAL/LS 之外的精确边界未逐一实测。
3. lggCostTotal 语义（是否月清/是否影响采购凭证区解锁）未验证；官服与参考存档均为 0。
4. HS 干员合同随标准池的轮换周期（约 14 天）与 HS_1xxx 编号规则未完全核对（HS_1195→HS_1196 相邻池，suffix 非月份公式）。
5. 官方 CLASSIC 的 KS_5xxx 类目用途未核实（本次只统计到存在）。
6. LocalArknights 的 shop 数据文件（LowGoodList/HighGoodList/ClassicGoodList/GoodPurchaseState，同为 2026-11-08 09:31:16 落盘）推断为官方抓包/官方表，
   但仓库未声明来源；结论依赖其真实性（其中 groups 91 + 动态 shopEndTime 很难由本地生成，可信度高）。
7. s152 旧夹具（DoctorateTs data/user/databases/1.json）LS.info 混有 number19 与 number69 条目，属本地测试服务写入污染，不能作为「官方跨月保留旧条目」的证据。

## 六、证据文件清单
- 官服存档：D:/develop/DoctorateNext/tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json（shop 分区）
- 对拍：D:/develop/DoctorateNext/tmp/s152/diff-report.json（47 条 shop 差异）、tmp/s152/run.log（最新一跑 shop 0 diff）、tmp/s152/probe.mjs
- 官方抓包/官方表：D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/shop/{LowGoodList,HighGoodList,ClassicGoodList,GoodPurchaseState}.json
- 新号模板：D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/defaultSyncData.json（+ defaultSyncData_old.json）
- 参考实现：D:/develop/ref/opendoctoratepy-ex-public/data/shop/shop.json、data/user/user.json；
  D:/develop/ref/DoctoratePy/server/shop.py:216-320（low）、:411-627（high）；D:/develop/DoctorateTs/app/game/modules/shop/logic/low-high.ts:15-90
- 本仓：crates/dtnext-rules/src/economy/shop_buy.rs:431-498（refresh_monthly_shop）、crates/dtnext-rules/src/economy/shop.rs:201-220（Low 列表形状）、
  crates/dtnext-shard/src/lib.rs:4619、11463（轮转调用点）、docs/design.md:1683-1687
