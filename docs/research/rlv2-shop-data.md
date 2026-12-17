# rlv2 BATTLE_SHOP 商品/价格数据表取证

> 任务：task-142（rlv2 BATTLE_SHOP 商品/价格数据表，商店切片前置）。
> 结论截至 2026-11-13；只读取证，未改产品代码/契约。
> 证据分级：A=抓包/内容包直接可复现；B=参考实现或反编译类；C=推断/未验证。
> 数据文件：`tmp/rlv2/shop-goods.json`（本报告所有表格的机器可读版本）。
> **实施状态（第一百八十七切片，2026-11-13）**：§3.3/§3.4 的价格与折扣口径已落地（`priceCount=ceil(origCost×ratio)`、半价店按主题、r2 每件 rd、`_retainDiscount` 与实付分离、r4 `recycleGoods` 与 `bank.withdrawLimit=20`），122 份快照离线复算 r3/r4 零违例、探针 `tmp/s188/probe.mjs` 224/0。残余 WEAK：r4 goods 数量（抓包 9/10 且含 FRAGMENT）、recycle 售价无包内来源、r1/r5/r6 无抓包。
> **实施状态（2026-11-16）**：`/rlv2/shopAction`、`buyGoods`、`leaveShop`、
> `refreshShop` 已接通；购买/售罄/回收/离店层推进/r2 DICE 延迟换货已有回归测试。
> 最新边界见 `docs/audit/rlv2-shop-action-2026-11-16.md`。

## 现行规则与估算范围

以下为国服内容包 `690cf020` 的实现口径。后文快照保留原始观测值，样本分布不能直接代表所有成长等级。

- [水月](https://prts.wiki/w/水月与深蓝之树)使用商店骰组 5，1–4 点抽两个货位，5 点及以上整架换货。第一层未投出高点时只抽先锋、术师、医疗券。7 点及以上开放完整券池和特殊藏品，优先抽稀有及以上藏品并随机优惠。因缺少官服分布，暂取两个优先货位，最多两件贵重藏品享受已解锁的最优认知塑造折扣，未解锁时暂用八折。其他换货位的成长折扣概率按 141 条样本中的 14 条估算，同类折扣不叠加。
- 水月投资第三、五档分别在不同货位加价 50%、100%。低点刷新排除旧货架商品，沿用被替换货位的投资加价，候选不足两件时只换可用数量。仅铁锤生效时只显示实付价。
- 水月、萨米和界园的普通行商按藏品最终稀有度取原价。萨米「惊讶」协同标记 `node_effect_G_E2_a` 按内容包半价一次，其他节点标记本身不决定折扣。与第六层或商店异变重合时暂按一次半价处理。萨米铁锤按内容包匹配币种和稀有度，持坎诺特印记时按每件成功购买的商品或每次交换发放希望。
- 傀影在店内取得铁锤后，从未售商品的原价重新计算货位、藏品和剧目折扣。
- 萨米、萨卡兹、界园常规行动在第二个难度成长节点生效时额外出售两件商品，独立于银行货位。基础数量仍按店型样本估算。萨米刷新由「表达规则」开放。
- [萨米](https://prts.wiki/w/探索者的银凇止境)和萨卡兹按历史最高余额解锁银行档位。萨米在同一节点第 n 次取款扣 n 余额，最多 12 次。调查模式不开放银行或商店战，不受图鉴和刷新成长限制，每店基础七件，首层也提供设备维护装置，可刷新一次。常规行动中，初霜湖泽只抽先锋、术师、医疗券，其余区域提供设备维护装置，深埋迷境独立计算。
- [黑流树海](https://prts.wiki/w/沉沦者的黑流树海)主层从第四层切换至「活木」。商店战中坎诺特到达终点时最多扣除 99 源石锭。战后清除原格的商店与缓存，失败时丢弃零价货架，胜利后其他普通店停止营业，秘境行商仍可交易。停业的普通店也不能出售零件。商人逃脱、投降、失败和中断均清除免费货架。尚未取得保险柜拾取与货位的战报映射，确认击倒时暂开放首件未售商品，胜利且无商人战果时仍沿用整架拾取。金酒之杯按内容包 `rogue_6_relic_legacy_60` 的最高储备余额 250 解锁，与 PRTS 银行累计投资表存在差异。
- [萨卡兹](https://prts.wiki/w/萨卡兹肉鸽)印象加深的刷新效果缺少概率表。「贵重」暂取两次稀有度抽取中的较高值，「打折」暂在非半价店随机选一件半价。安全的角落「寻找帮手」按额外选项处理，尚未确认是否占普通选项名额。
- [界园](https://prts.wiki/w/岁的界园志异)的诡意行商和易与分别由《绸缎篇》和《纺锤篇》开放刷新，每店三次，依次消耗 1、2、3 张票券。难度 12 起每次多消耗一张，易与是否同样加价尚未实测。
- 界园战术分队按内容包映射优先抽对应的双职业协议券，第 5 至 8 组缺少协议券时改抽对应单职业券。分队池触发概率暂按 50% 处理。易与出售票券的概率也暂按 50% 处理。洪陆楼从八种典训磁盘中抽一个未持有、权重非零的商品。诡意代币缺少概率表，暂对每个随机藏品位补抽一次取高档，再在可降价商品中随机选一件按内容包折扣计价。与午商梭或商贾分队同时生效时取最低价。
- [镇陵哨](https://prts.wiki/w/镇陵哨)和[醒时塔](https://prts.wiki/w/醒时塔)仅在各自首次符合条件的货架出现。购买镇陵哨后离店时进入岁兽残识。[午商梭](https://prts.wiki/w/午商梭)买空货架后提供一次独立免费刷新，未学习普通刷新时也允许触发，依据为内容包独立解锁效果，此边界未经客户端验证。战后拾取不重开商店。

## 0. 结论摘要

1. **内容包没有商店商品/价格表**（A）。126 个 excel JSON 中 `origCost/priceCount/_retainDiscount/refreshCnt/zone_1_shop/zone_6_shop/default_shop` 命中均为 0；`roguelike_topic_table.json` 只有候选池（items/relics/recruitTickets/traps 等）与 `gameConst` 的 `goldItemId`、`shopRefreshCostId`，没有每件商品的售价。
2. **商品/价格必须来自抓包或硬编码规则**（A）。本次整理 122 个 BATTLE_SHOP 快照/944 个购买条目（另 332 个 r4 回收条目）；主表见第 3、4 节。
3. **官方 wire 是 `/rlv2/shopAction`，不是 `/rlv2/buyGoods`/`/rlv2/leaveShop`**（A）。原始抓包 `request_rlv2/shopAction` 的 URL 为 `/game/rlv2/shopAction`，请求体 `{"buy":[index],"recycle":[f_index],"leave":0|1}`；37 条中 27 条 buy、3 条只 recycle、7 条 leave:1。
4. **两套抓包主题不同，不能混算**（A）：扁平化 `rlv2_buyGoods*`/`rlv2_leaveShop*`/`rlv2_refreshShop*` 是 rogue_2/rogue_3 的后处理文件，请求体 `{"select":[index],"leave":0}`；原始 `rlv2/shopAction*` 是 rogue_4，请求体 buy/recycle/leave。任务文字里的 62/14/17 与实际文件数不一致，见 §2。
5. **价格规则**（A）：
   - r2：`priceCount = ceil(origCost * _retainDiscount)`，`displayPriceChg = (_retainDiscount != 1)`；`_retainDiscount∈{0.4,1,1.5}`（0 仅全零清空快照）。
   - r3：普通店（`zone_1_shop`）全价；折扣店（`default_shop`/`zone_6_shop`）`priceCount=ceil(origCost/2)`、`displayPriceChg=true`；**`_retainDiscount` 恒为 1**（不是 0.5）。
   - r4：`zone_1_shop`/`default_shop` 全价；`zone_6_shop` 半价（ceil）；`_retainDiscount` 恒为 1。
   - 基价由 type+rarity 决定（见 §4.1），例外：`_double_` 招募券 5、`rogue_3_relic_boss_4a` 1、r4 `recruit_ticket_temp_6` 8、r4 FRAGMENT NORMAL 2/4/6、r4 碎片无统一规则。
6. **刷新/买卖**（A）：r2 `refreshShop({})` 扣 1 个 `module.dice.count`、不花 gold、`refreshCnt` 1→0、生成 DICE pending，**goods 不变**；等 `diceChoice LEAVE` 才换货（DICE 延迟换货）。r3/r4 是 direct 刷新：gold 不变、`refreshCnt` 1→0、goods 立即换新、无 DICE/module。
7. **当前实现与抓包有明确偏差**（A 对 B）：`crates/dtnext-rules-rlv2/src/rlv2.rs:1491-1600` 已有 `build_shop_content`，但折扣店只认 `default_shop`、半价用整数 `cost/2`、`_retainDiscount` 写 0.5；抓包要求 r3 的 `default_shop/zone_6_shop`、r4 的 `zone_6_shop` 半价且 ceil、`_retainDiscount=1`。同时缺 `recycleGoods`、r4 `bank.withdrawLimit`，且 `/rlv2/shopAction`/`/rlv2/refreshShop` 交互端点尚未实现（`generated.rs:1329/1334` 均 `implemented:false`，`contracts/endpoints.json` 无条目）。
8. **建议切片**：S=修正 `build_shop_content` + 数据表校验（无新端点）；M=补 `/rlv2/shopAction`、`/rlv2/refreshShop` 与 r2 DICE 延迟刷新；L=动态折扣/变体店/r4 recycleGoods/bank/精确 RNG。§8 给出成本。

## 1. 取证范围与文件

### 1.1 原始权威抓包（rogue_4）

| 目录 | 内容 | 数量 | 说明 |
|---|---|---:|---|
| `reference/tmp/request_rlv2/shopAction/` | 请求（method/url/headers/body） | 37 | URL=`/game/rlv2/shopAction`；body=`{buy:[...],recycle:[...],leave:0|1}` |
| `reference/tmp/rlv2/shopAction/` | 响应（完整 PlayerDeltaResponse） | 37 | 其中 30 条含 BATTLE_SHOP，7 条 leave 后无商店 |
| `reference/tmp/request_rlv2/refreshShop/` | 刷新请求 | 7 | body=`{}`，URL=`/game/rlv2/refreshShop` |
| `reference/tmp/rlv2/refreshShop/` | 刷新响应 | 7 | 均含 BATTLE_SHOP |
| `reference/tmp/rlv2/moveTo/` | 移动响应 | 39 | 其中 7 条含 BATTLE_SHOP |

合计 44 个 rogue_4 BATTLE_SHOP 快照；417 个商品条目；332 个 `recycleGoods` 条目。

### 1.2 扁平化分析抓包（rogue_2/rogue_3）

| 文件族 | 请求 | 响应 | base | 说明 |
|---|---:|---:|---:|---|
| `rlv2_buyGoods*` | 36 | 36 | 1（含 2 个相同值） | 请求体 `{"select":["index"],"leave":0}`；分析标签，不是官方路由 |
| `rlv2_leaveShop*` | 10 | 10 | 1 | 请求体 `{}`；响应移除 BATTLE_SHOP |
| `rlv2_refreshShop*` | 8 | 8 | 1（含 2 个相同值） | 请求体 `{}` |
| `rlv2_moveTo*` | — | 10 个含商店 | — | 另用于 moveTo 快照 |
| 其他来源 | — | 22 个含商店 | — | bank 5、diceChoice 2、recruitChar 12、shopBattleStart 1 |

去重口径：**78 个快照出现 / 76 个包含 BATTLE_SHOP 的响应文件 / 62 个内容不同的快照**（base 文件各含 2 个相同值；另有连续响应重复同一商店状态）。商品条目 527；r2 28、r3 50 个快照。任务文字“62 份 buyGoods/14 refreshShop/17 leaveShop”与实际不符：实际是 36/10/8 请求文件（另 3 个 base 文件），报告以文件实测为准。

> 解析注意：扁平化请求文件常是 Python repr 的 `b'{"select":["1"],"leave":0}'`（外层可能再套 JSON 字符串）。解析顺序：先 `JSON.parse`，若是字符串再解析；若以 `b'` 开头，去掉首两字符和尾部引号；多 JSON 值文件按括号深度+字符串状态切分。原始抓包响应文件是单值 JSON，可直接 parse。

## 2. 商品表结构

BATTLE_SHOP 对象字段（两套抓包一致，A）：

```text
bank{open,canPut,canWithdraw,withdraw,cost[,withdrawLimit]}  id  goods[]  canBattle  hasBoss
refreshCnt  showRefresh  withdrawMethod  refreshMethod  _done  [recycleGoods[]]
```

购买条目 `goods[i]`：

```text
index:string  itemId:string  count:int  priceId:string  priceCount:int
origCost:int  displayPriceChg:bool  _retainDiscount:number
```

回收条目 `recycleGoods[i]`（仅原始 r4 抓包出现）：

```text
index:"f_*"  itemId  priceId  priceCount  origCost  displayPriceChg  count
```

### 2.1 数量与分布（A）

| 维度 | rogue_2（扁平） | rogue_3（扁平） | rogue_4（原始） |
|---|---:|---:|---:|
| 快照数 | 28 | 50 | 44 |
| 商品条目 | 156 | 371 | 417 |
| 唯一 itemId | 31 | 66 | 91（+24 个回收 item） |
| count=0 / count=1 | 53 / 103 | 62 / 309 | 52 / 365 |
| goods 长度 | 5（12 次）/6（16 次） | 6（7）/7（29）/9（14） | 9（23）/10（21） |
| 回收条目 | 0 | 0 | 332（24 个唯一 item） |
| shop id | zone1 zone_1_shop 18；zone2 default_shop 5；zone3 default_shop 5 | zone1 zone_1_shop 36；zone3 default_shop 5；zone4 zone_6_shop 9 | zone1 zone_1_shop 23；zone2 default_shop 12；zone5 zone_6_shop 9 |

说明：
- count 只有 0/1，无 >1 样本；购买后 count 1→0，价格字段保留。
- r2 的 `default_shop` 占 10 个快照，但**不是系统性半价**；r2 的折扣由每个条目的 `_retainDiscount` 决定。
- r3 的 9 件商品只出现在半价店（default_shop/zone_6_shop），zone_1_shop 为 6/7 件。
- r4 的 10 件商品只出现在 default_shop/zone_6_shop，zone_1_shop 为 9 件。
- `rlv2_buyGoods.json` 的两个相同快照（r2 zone3 default_shop，gold=2，6 件全部 count0/price0/origCost>0/rd0/displayPriceChg=true）是**全零清空状态**，不能作为定价样本。

### 2.2 商品类型/稀有度（唯一 item 数，A）

| 主题 | 类型/稀有度 | 数量 |
|---|---|---:|
| rogue_2 | RECRUIT_TICKET/NORMAL | 5 |
| rogue_2 | RELIC/NORMAL / RARE / SUPER_RARE | 13 / 8 / 2 |
| rogue_2 | ACTIVE_TOOL/NORMAL | 3 |
| rogue_3 | RECRUIT_TICKET/NORMAL | 8 |
| rogue_3 | RELIC/NORMAL / RARE / SUPER_RARE | 26 / 12 / 10 |
| rogue_3 | ACTIVE_TOOL/NORMAL | 5 |
| rogue_3 | VISION/RARE | 1 |
| rogue_3 | TOTEM/NORMAL / RARE | 2 / 2 |
| rogue_4 | RECRUIT_TICKET/NORMAL | 10 |
| rogue_4 | RELIC/NORMAL / RARE / SUPER_RARE | 26 / 15 / 28 |
| rogue_4 | ACTIVE_TOOL/NORMAL | 4 |
| rogue_4 | FRAGMENT/NORMAL / RARE | 5 / 3 |

> rogue_4 的准确唯一 item 计数、每个 item 的 `origCosts/priceCounts`、shopIds、出现的快照，全部在 `tmp/rlv2/shop-goods.json` 的 `items` 表（188 行）；不要用本表估算替代。

## 3. 价格规则

### 3.1 基价（origCost）

由抓包 `origCost` 反推；内容包没有价格字段（A）：

| 主题 | 类型/稀有度 | origCost | 例外 |
|---|---|---:|---|
| rogue_2 | RECRUIT_TICKET/NORMAL | 4 | itemId 含 `_double_` 的券 =5 |
| rogue_2 | RELIC/NORMAL / RARE / SUPER_RARE | 8 / 12 / 16 | — |
| rogue_2 | ACTIVE_TOOL/NORMAL | 8 | — |
| rogue_3 | RECRUIT_TICKET/NORMAL | 4 | `_double_` =5 |
| rogue_3 | RELIC/NORMAL / RARE / SUPER_RARE | 8 / 12 / 16 | `rogue_3_relic_boss_4a`=1 |
| rogue_3 | ACTIVE_TOOL/NORMAL | 8 | — |
| rogue_3 | TOTEM/NORMAL / RARE | 8 / 12 | — |
| rogue_3 | VISION/RARE | 12 | — |
| rogue_4 | RECRUIT_TICKET/NORMAL | 4 | `rogue_4_recruit_ticket_temp_6`=8 |
| rogue_4 | RELIC/NORMAL / RARE / SUPER_RARE | 8 / 12 / 16 | — |
| rogue_4 | ACTIVE_TOOL/NORMAL | 8 | — |
| rogue_4 | FRAGMENT/RARE | 6 | — |
| rogue_4 | FRAGMENT/NORMAL | 2 / 4 / 6 | 不能按 type/rarity 统一；见 `items` 每项 |

观测频次（A）：r2 ticket4:33/5:5、relic N8:55、active8:18、relic R12:37、relic SR16:8；r3 ticket4:61/5:3、relic N8:120、active8:39、relic R12:61、relic SR1:23/16:36、vision12:14、totem N8:8、totem R12:6；r4 见 JSON 的 `baseCostByTypeRarity`。

### 3.2 rogue_2 公式

```text
priceCount = ceil(origCost * _retainDiscount)
displayPriceChg = (_retainDiscount != 1)
_retainDiscount 观测值：0.4, 1, 1.5
```

- 例：4*0.4=1.6→2；8*0.4=3.2→4；16*0.4=6.4→7；8*1.5=12。
- 校验：141 个 count>0/price>0 条目，3 个违例全部来自 `rlv2_shopBattleStart.json#0`（特殊状态，见 §3.5）；其余 0 违例（A）。
- 0.4/1.5 是否随机、由哪个事件触发：**未证实**（C）。内容包的 `shop_discount` buff 只有 `up=-0.5`（折扣 50%），无法解释 0.4/1.5。
- `_retainDiscount=0` 只出现在全零清空快照/特殊状态，不能作为普通定价样本。

### 3.3 rogue_3 公式

```text
zone_1_shop:        priceCount=origCost,          displayPriceChg=false
default_shop/zone_6_shop: priceCount=ceil(origCost/2), displayPriceChg=true
所有正常条目:        _retainDiscount = 1
```

- 371 个条目 0 违例（A）；例 4→2、5→3、8→4、12→6、16→8、boss_4a 1→1。
- 半价店与 shop id 100% 相关，但**触发原因未证实**（C）；内容包 `rogue_3.variationData.variation_shop` 的描述“获得一笔资金，诡意行商有概率出售低价的商品”是候选线索。

### 3.4 rogue_4 公式

```text
zone_1_shop / default_shop: priceCount=origCost, displayPriceChg=false
zone_6_shop:               priceCount=ceil(origCost/2), displayPriceChg=true
所有正常条目:               _retainDiscount = 1
```

- 417 个条目 0 违例（A）；r4 的 default_shop 不是半价店，这一点与 r3 不同。
- r4 `bank` 还多一个 `withdrawLimit:20` 字段（A），当前实现没有输出。

### 3.5 商店战冻结态：`rlv2_shopBattleStart.json#0`

- rogue_2 zone3 default_shop；pending 同时有 BATTLE+BATTLE_SHOP；3 件 `count=1` 但 `priceCount=0、_retainDiscount=0、displayPriceChg=false`（relic grace_1/fight_129/grace_64），另外 3 件 count0/price0。
- 已与关卡描述闭环：`ro2_ev_4/ro2_ev_5` 明示“胜利后可洗劫坎诺特的商店”，因此这是**商店战冻结/战后零价拾取态**，不是普通商品价格异常（B）。`shopBattleStart` 会把所有 goods 的 `priceCount/_retainDiscount/displayPriceChg` 清零并关闭银行，同时保留 count 供战后购买。
- 战未结算时服务端必须禁止 shopAction/refresh/bank，否则 `priceCount=0` 会被购买逻辑视为免费；当前仓已按 BATTLE/BATTLE_REWARD pending 门禁。

## 4. 刷新、购买、离开

### 4.1 rogue_2：DICE 延迟换货（A）

时间线 run1：

| 步骤 | 文件/响应 | gold | refreshCnt | module.dice.count | goods | pending |
|---|---|---:|---:|---:|---|---|
| 进店 | `rlv2_moveTo_response160.json` | 23 | 1 | 未变（上次 `response142`=3） | 6 件 | BATTLE_SHOP |
| 买 index1 | `rlv2_buyGoods_response162.json` | 15 | 1 | — | index1 count0 | BATTLE_SHOP |
| 刷新 | `rlv2_refreshShop_response166.json` | 15 | 0 | **2** | **与 162 完全一致** | 新增 DICE |
| diceChoice LEAVE | `rlv2_diceChoice_response168.json` | 15 | 0 | 无 module delta | **全新 6 件** | 仅 BATTLE_SHOP |

结论：刷新**不花 gold**，扣 1 个 `module.dice.count`；DICE pending 的 result 是 `diceRoll6/Eve10/group5`、rerollCount=0、isSancheck=false；换货发生在 DICE LEAVE，而不是 refreshShop 响应。run2 同型：`response324` count=1 → `response358` 刷新后 count=0、gold 31 不变、goods 不变 → `response360` LEAVE 后换货。base `rlv2_refreshShop.json` 也显示 count=2 + DICE + default_shop（与响应值重复）。

### 4.2 rogue_3：direct 刷新（A）

6 个唯一刷新响应：均 `refreshMethod=direct`、`withdrawMethod=fee_add`、无 DICE/module；gold 前后一致；`refreshCnt 1→0`；goods 立即换新。例：

| 刷新前 | 刷新后 | gold | shop |
|---|---|---:|---|
| `rlv2_buyGoods_res_1731.json` | `rlv2_refreshShop_res_1733.json` | 7→7 | zone_1_shop |
| `res_1819` | `res_1821` | 13→13 | default_shop |
| `res_1979` | `res_1981` | 16→16 | zone_6_shop |
| `res_2199` | `res_2201` | 21→21 | zone_1_shop |
| `res_2297` | `res_2299` | 11→11 | zone_1_shop |
| `res_2489` | `res_2491` | 18→18 | zone_1_shop |

r3 刷新是否消耗其他资源：抓包未观测到扣 gold；`bank.cost=1` 与 `withdrawMethod=fee_add` 不能证明是刷新费（C）。

### 4.3 rogue_4：direct 刷新 + shopAction（A）

7 个刷新响应全部满足：gold 不变、`refreshCnt 1→0`、goods 立即变化、pending 只有 BATTLE_SHOP、无 module/DICE。例：

| 刷新前 | 刷新后 | gold | shop |
|---|---|---:|---|
| `rlv2/shopAction/...08-29-05-002Z` | `rlv2/refreshShop/...08-29-14-352Z` | 19→19 | zone_1_shop |
| `...08-48-30-892Z` | `...08-48-33-594Z` | 17→17 | zone_1_shop |
| `...09-10-14-356Z` | `...09-10-21-150Z` | 24→24 | zone_1_shop |
| `...09-22-51-809Z` | `...09-22-56-126Z` | 9→9 | zone_1_shop |
| `...09-36-11-382Z` | `...09-36-15-009Z` | 1→1 | zone_1_shop |
| `...09-52-01-272Z` | `...09-52-09-048Z` | 16→16 | zone_6_shop |

**shopAction 请求语义**：37 条 = 27 条 buy（单 index）、3 条只 recycle（`f_10`/`f_6`）、7 条 leave:1。请求体是 `{buy:[],recycle:[],leave:0|1}`；`recycle` 的 `f_*` 来自 `recycleGoods` 的 index。7 条 leave:1 响应都进入 `WAIT_MOVE`，pending 为空，**不生成 DICE**（与 r2 的 leaveShop 不同）。

`recycleGoods`：r4 44 个快照合计 332 条、24 个唯一 item；字段见 §2；r2/r3 扁平抓包中**没有** `recycleGoods` 字段，不能确认是主题差异还是抓包缺失（C）。

### 4.4 扁平 `leaveShop` 的 pending 差异（A）

10 个 leaveShop 响应中：2 个生成 DICE（response180/364，state=PENDING），6 个生成 PREDICT（res_1123/1739/1987/2211/2305/2499，r3 区域预测），2 个为空（response416/res_1827，WAIT_MOVE）。因此“leave shop 后是否进入 DICE/PREDICT”取决于主题/区域状态，不能统一成固定 pending。

## 5. 内容包调查（A）

- 扫描 `D:/develop/DoctorateTs/data/excel` 共 126 个 JSON；以下字段全包命中 0：`zone_1_shop`、`zone_6_shop`、`default_shop`、`origCost`、`priceCount`、`_retainDiscount`、`refreshCnt`。
- `roguelike_topic_table.json` 的 `gameConst`（r1-r6）：

| theme | goldItemId | shopRefreshCostId | bankCostId | refreshNodeItemId |
|---|---|---|---|---|
| rogue_1 | rogue_1_gold | null | null | null |
| rogue_2 | rogue_2_gold | null | rogue_2_key | null |
| rogue_3 | rogue_3_gold | null | "" | null |
| rogue_4 | rogue_4_gold | null | "" | rogue_4_fragment_I_1 |
| rogue_5 | rogue_5_gold | rogue_5_divinationkit | "" | "" |
| rogue_6 | rogue_6_gold | rogue_6_gold | null | "" |

> 上表来自 `contentPack.gameConst` 的实测值（A）。r4 的 `refreshNodeItemId=rogue_4_fragment_I_1` 是“刷新节点”相关字段，不能当商店刷新货币的证明。

- 候选池（items 字典，非商品列表）：r2 366（RELIC 256、ACTIVE_TOOL 6、RECRUIT_TICKET 38、CUSTOM_TICKET 1、UPGRADE_TICKET 10、BAND 22、FEATURE 7、DICE_TYPE 13 等）；r3 486（RELIC 305、ACTIVE_TOOL 6、RECRUIT_TICKET 38、TOTEM 43、VISION 2、EXPLORE_TOOL 6、BAND 13、FEATURE 19 等）；r4 561。items 字段只有 id/name/description/usage/obtainApproach/iconId/type/subType/rarity/sortId/canSacrifice 等，**无 price/cost**。
- `shop_discount` buff：`rogue_1_relic_r35`、`rogue_2_relic_grace_49`，blackboard `{id:"gold",up:-0.5}`；`shop_discount_item` 只出现在 rogue_6 的 `legacy_111/cargo_10/employ_discount`（type/rarity/ratio 0.5）。**这些都不能解释 r2 的 0.4/1.5 或 r3/r4 的按店半价**。
- `rogue_3.variationData.variation_shop` 描述与低价店相关；r2 的 8 个 variation 无 shop。是否由 variation 触发 r3 半价店：未证实（C）。

## 6. 参考实现（B/C，均有冲突）

| 实现 | 位置 | 价格/刷新做法 | 与抓包冲突 |
|---|---|---|---|
| OpenBachelorS | `D:/develop/ref/OpenBachelorS/src/openbachelors/bp/bp_rlv2.py:384-440` | 只生成候选 goods；priceCount=0/origCost=0 | 无真实价 |
| openbachelors-roguelike | 同文件 `:526-586`、`:588-627` | RECRUIT_TICKET=4、RELIC=8、其他=2；读 `shop_discount_item` | key 只在 r6；无 r2/r3/r4 规则 |
| openbachelors-roguelike refresh | 同文件 `:1819-1839` | refreshCost=4*(refreshCnt+1) gold，最多 4 次，直接换货 | r2 是 dice+延迟换货；r3/r4 是 direct 且未见扣 gold |
| opendoctoratepy | `D:/develop/ref/opendoctoratepy-ex-public/server/rlv2.py:1051-1112` | 一张 recruit_ticket_all + relic/trap 池；priceCount0/origCost0 | 无真实价；leaveShop :1198、buyGoods :1227、refreshShop :1471 |
| LocalArknights | `D:/develop/ref/LocalArknights/src/main/java/com/hypergryph/arknights/game/rlv2.java:1874-1925` | 随机价 relic6-12/ticket4-6/tool6-10；:1934 五件；:2933-2965 扣款；:4856-4893 读 `shopRefreshCostId` | 随机价与抓包不符；r2/r3/r4 的 shopRefreshCostId 为 null |
| DoctoratePy | `D:/develop/ref/DoctoratePy/server` | 无 rlv2 商店实现 | — |

> 参考实现只能当“候选池/流程”线索，**不能当价格 oracle**；本次价格规则全部来自抓包（A），并用内容包 type/rarity 做交叉解释（A/B）。

## 7. 当前仓库实现对照

### RL06 行商零件价格

诡意行商和秘境行商的零件按 [PRTS 引擎配件目录](https://prts.wiki/w/沉沦者的黑流树海/引擎配件目录) 的逐件购价生成，ID 和类型以国服 2.7.91 内容包为准。折扣从购价计算，结账与货架共用报价。已开货架在读档时校正，重访使用同一报价，未售出的禁售零件从货架移除。`SellPrice` 提供零件的初始估价，回收按实例当前估价计算。

PC 2.7.91 离店后在原格再次点击行商，会发送仅含当前格的 `/rlv2/gridZone/moveTo`。原地重进消耗 1 点行动力，并打开之前的货架，沿用库存和剩余刷新次数。依据 [PRTS 黑流树海 r450683](https://prts.wiki/index.php?oldid=450683) 的探索规则和同格请求实测。

### RL06 应急助力

依据：PRTS [黑流树海 r450683](../kb/index.md#玩法与活动)（2026-11-16）的「应急助力」「应急雇佣」；2.7.91 内容包的 `CHARACTER`、`PredefinedChars`、`rogue_6_outbuff_60` 与藏品效果；2.7.71/2.7.81 的 `ShopContent`、`RL06EmployShopConfirmBtnView`、`RoguelikeCharState`，以及 2.7.91 的网格开战编队结构。

- `EMPLOY` 落点生成 `BATTLE_SHOP.content.battleShop`。每次进店抽取最多 8 名干员：2–3 名免费专属干员（先特派、后预备），其余基础价 4 锭。网格只公开商品 ID；结账按货架实例下标。不能回收零件、使用银行或发起商店战。
- `hasBuyLimit=true`；`buyLimit` 初始为 3，每次成交递减。付费刷新最多 4 次，依次 4/8/12/16 锭，不受「脊髓」或两类行商的难度加价影响；「团结阵线分队」刷新免费。「舌」按内容配置生成折扣栏位，「同行者」半价。重访换名单但保留节点的剩余雇佣、刷新次数。
- 干员以已进阶的 `MERCENARY` 直接入队，不消耗希望，不发招募券，也不计入行商购买委托。在队期间不能重复招募或派去「先行一步」。完成战斗时仅开战编队中的佣兵离队，下发删除 delta 与 `rlv2MercenaryLeave`。战斗编队快照、已离队实例 ID 下界和节点存档均只写入 `dnExt`，实时和 WAL 复用同一规则。
- 缺少官服应急助力实包：折扣叠加与取整、佣兵的具体养成模板及重访计数尚未对拍。「似曾相识棋盒」的进层赠员不属于节点交易，本次未实现。

### 7.1 已有部分

- `crates/dtnext-rules-rlv2/src/rlv2.rs:1491-1600` `build_shop_content`：moveTo 落点生成 BATTLE_SHOP。
  - `:1506-1516`：节点 attach 非空 → `default_shop`，否则 `zone_<zone>_shop`；`half = id == "default_shop"`。
  - `:1523-1540` 基价：ticket4、relic8、tool8、relic8、relic12、r3 relic16、vision12、totem8、boss1、奖励额外 relic8；与抓包基价大部分一致（A 对 B）。
  - `:1547-1556` 半价：`price=cost/2`（整数除），`_retainDiscount=0.5`。
  - `:1569-1599`：bank/canBattle/showRefresh/refreshCnt/method。
- `crates/dtnext-contract/src/generated.rs:1329` `ROGUELIKE_SHOP_REFRESH implemented:false`；`:1334` `ROGUELIKE_SHOP_ACTION implemented:false`；`:1715` `/rlv2/refreshShop` TypeMapping 为 plain 空字段。
- `contracts/endpoints.json` 无 `/rlv2/shopAction`、`/rlv2/buyGoods`、`/rlv2/leaveShop`、`/rlv2/refreshShop` 条目；crates 中无对应 handler。

### 7.2 与抓包的明确偏差

1. **折扣店识别**：当前只把 `default_shop` 当半价店；抓包要求 r3 `default_shop + zone_6_shop`、r4 `zone_6_shop`；r2 `default_shop` 不系统性半价，不能统一按 shop id 半价（A）。
2. **半价计算**：当前 floor `cost/2`；抓包是 `ceil(origCost/2)`（5→3、12→6、16→8；r3/r4 均验证）。整数 floor 会少收 1 金（A）。
3. **`_retainDiscount`**：当前半价写 0.5；抓包无论全价/半价都写 1（半价靠 `displayPriceChg=true` 表达）（A）。
4. **`recycleGoods`**：当前完全不输出；r4 抓包每个商店都有（332 条），`shopAction.recycle` 的 `f_*` 依赖它（A）。
5. **r4 bank `withdrawLimit`**：当前不输出；r4 抓包有 20（A）。
6. **`canPut`**：当前 `canPut=open`；扁平 r2/r3 抓包有 open=true 但 `canPut=false` 的快照（A），是否应独立字段需按主题/银行状态复核（C）。
7. **`refreshCnt/showRefresh`**：当前由 `bank_reward_5` 推导；抓包 rc 与 shop id/主题相关（r3 7 个 zone1 rc0 showRefresh=false；r4 全部 showRefresh=true），不能只由奖励键推导（C）。
8. **goods 数量**：当前 r2 常见 5-6、r3 6-7；抓包 r3 还有 9 件半价店、r4 9/10 件；需按 shop id/主题表驱动（A）。
9. **交互端点**：当前只有 moveTo 展示，没有 buy/recycle/leave/refresh 的请求处理；契约也未声明（A）。

## 8. S/M/L 切片建议

### S（数据修正，0.5-1 天，约 150-250 行）

- 以 `tmp/rlv2/shop-goods.json` 的 `priceRules/items` 为准，修 `build_shop_content`：
  - 折扣店按主题+shop id 表：r2 无固定半价；r3 default_shop/zone_6_shop；r4 zone_6_shop；
  - 半价 ceil、`_retainDiscount=1`、`displayPriceChg=true`；
  - 补 `recycleGoods`（至少 r4）与 `bank.withdrawLimit`；
  - goods 长度/数量按主题+shop id 表。
- 不加端点、不改契约；用 moveTo 探针对拍本 JSON 的 goods 形状。
- 风险：r2 的 0.4/1.5 无来源，S 阶段可保留现有随机或固定为 1（需对齐业务）。

### M（交互闭环，1-2 天，约 500-900 行）

- 补 `/rlv2/shopAction`（buy/recycle/leave）与 `/rlv2/refreshShop` 的契约、handler、WAL、delta/推送。
- 库存（count 1→0/售罄）、gold 扣减、refreshCnt、leave 状态、bank/recycleGoods 基本校验。
- r2 DICE 延迟换货：refreshShop 扣 1 `module.dice.count`、生成 DICE pending；`diceChoice LEAVE` 时才重 roll goods（M 的关键语义）。
- 端到端探针覆盖 buy/leave/recycle/refresh、错误码、WAL 重放。

### L（完全对齐，3-5 天，1000+ 行）

- r2 动态折扣 0.4/1.5 的来源与 RNG；r3/r4 半价店触发（variation/zone）。
- `recycleGoods` 全主题、售价规则、与 `shopAction.recycle` 的库存/金币联动。
- bank 存/取、`withdrawLimit`、canPut/canWithdraw 随状态变化；leave 的 pending 差异；与 DICE/PREDICT 状态机联动。
- 需要更多抓包（尤其 r2 的 0.4/1.5 触发、r3/r4 半价店进入条件、r2/r3 recycleGoods）。

## 9. 未证实/风险

1. 原始抓包只有 rogue_4；r2/r3 来自扁平化文件，请求体 `select` 不是官方 wire；不能证明 2.7.71 客户端所有主题的请求形状。
2. 任务文字 62/14/17 与文件实际数不符；本报告按实际文件统计（§1）。
3. r2 的 0.4/1.5 折扣、r3/r4 半价店触发均未证实；只证明相关性。
4. r4 的 FRAGMENT NORMAL 基价 2/4/6 不稳定；不能只用 type/rarity 表生成。
5. `recycleGoods` 只在 r4 出现；r2/r3 是主题没有还是抓包缺失未知。
6. 商店战的 0 元商品已解释为战后零价拾取态；仍缺连续战后结算与购买抓包，无法确认商店战是否跳过普通 BATTLE_REWARD。
7. r2 DICE 刷新“扣 1”的前值来自更早的 `response142`/`response324` 快照，不是同一条响应 delta；刷新是否还有其它代价未证实。
8. 无 count>1 购买样本；售罄后的价格保留、刷新后的 count 重置细节未覆盖。
9. 本报告所有行号基于当前工作树（切片120 之后）；后续改动可能漂移。
10. 抓包时间 2025-01-20，不能保证与当前官服 2.7.71 之后版本一致。

## 10. 机器可读文件结构

`tmp/rlv2/shop-goods.json`（约 609 KB，纯 LF）包含：

- `meta/captureSources/captureStats`：口径与统计；
- `snapshots[122]`：每个 BATTLE_SHOP 快照（sourceSet/sourceFile/operation/theme/zone/shopId/bank/gold/goods/recycleGoods 等）；
- `items[188]`：按 theme+itemId 聚合的购买商品（origCosts/priceCounts/retainDiscounts/counts/shopIds/baseCost）；
- `recycleItems[24]`：r4 回收商品聚合；
- `priceRules`：r2/r3/r4 公式、校验结果、基价表、例外；
- `refreshEvidence`：r2/r3/r4 刷新/延迟换货时间线；
- `contentPack`：内容包字段命中、gameConst、候选池、discount buff、variation；
- `referenceImplementations`、`currentImplementation`、`recommendations`、`caveats`；
- `anomalies`、`leaveResponses`：特殊快照与 leave 响应。

> 用法：实现/探针直接按 `snapshots[].goods` 构造期望；不要从本报告表格手抄价格，统一读 JSON。
