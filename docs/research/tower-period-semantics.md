# 保全派驻 tower season.period 语义与官服存档差异（切片 152 调研）

> 由 `tmp/s152/tower-notes.md` 归档进 docs（task-81 / obs-ss-research）；对拍现场与修正见 [official-save-alignment.md](official-save-alignment.md)。


任务：task-81（只调研，不改产品代码/docs）。结论基于以下证据源，逐条标注 [读码]/[统计]/[实测]/[推断]。

## 0. 结论速览（对应 A/B/C）

### A. tower.season.period 官方结构

- `period = { termTs, items, cur, len }`（客户端类 `TowerSeason.TowerSeasonPeriod`，字段名与 JSON 同名：[读码]）。
- **termTs**：当前奖励周期的结束时刻（含），= 下一个「16 日 04:00(+08)」边界 - 1 秒。官服 2026-11-12 档 termTs=1794772799（2026-11-16 03:59:59 +08）：[统计]。
- **cur**：**当前奖励周期在派驻周期内的 0 基下标（0..len-1）**，不是 1 基期号、也不是「已开放期数」。赛季进行中它等于「已开放奖励周期数 - 1」；赛季首个周期 cur=0，最后一个周期 cur=len-1。官服档（2026-11-12，已开放 3 个周期）cur=2；[统计] + 客户端 UI [读码]。
- **len**：本派驻周期的奖励周期个数，官方档恒为 4（每 4 个奖励周期 = 1 个派驻周期，PRTS）：[统计]/权威。
- **items**：`itemId -> 本奖励周期内已入库累计数量`（`mod_update_token_1` 数据增补条上限 60、`mod_update_token_2` 数据增补仪上限 24）。**稀疏映射，缺键 = 0**；官方新档/未打过的档是 `{}`。写入者是服务端，只在**任务酬劳入库**时累加（`/tower/settleGame`，以及 2024/12/05 起的代理指挥 `/tower/sweepGame` 立即结算报酬）；客户端只读、不写。周期刷新（每月 16 日 04:00）时清空。区域「周期清理记录」（`/tower/layerReward`）奖励**不计入**该额度（PRTS 原文）。官方档缺键只表示本周期该物品已入库 0，**不是「只在领取时才写」的时间戳字段**：[读码]+[统计]+PRTS 权威。

切片152 的 4 条 tower 差异就是上面三处本仓旧实现（多写 squad、预置 items=额度、cur 1 基）造成的：[统计]+[实测]。

### B. tower.outer.squad

- 官方定义：`TowerOuter.squad` 是 `PlayerSquadItem[]`，**无默认初始化（null）**；客户端在 `ClimbTowerSquadGroupViewModel` 里以 `playerTower.outer.squad == null` 表示「没有上次编队记忆」：[读码]。
- 官服真实档（从未进塔/未确认编队）**省略该字段**（slice152 official；DoctoratePy season1 档同样省略）；部分第三方/旧版本存档给 `null`。从未观察到官方对空编队写 `[]`：[统计]。
- 写入端点是 **`/tower/initCard`**（客户端 `ServiceCode.CLIMB_TOWER_INIT_SQUAD = "/tower/initCard"`，请求 `ClimbTowerInitSquadRequest{assist, slots}`，2024/12/05 官方「进入编队时…加载上次使用的阵容」即此字段）：[读码]。真实活跃档（本切片真实档 1.json）outer.squad 是 12 个 `{charInstId,skillIndex,currentEquip}` 的数组，证明只有实际确认过编队才写：[统计]。
- 结论：首同步/补全 **不应预建 `outer.squad=[]`**；只在 `/tower/initCard` 成功时写。

### C. 本仓位置与建议改法

见第 3、4 节。核心三点：
1. `ensure_tower_value` 不预建 `outer.squad`（现工作区未提交 WIP 已删除，正确）。
2. `ensure_period` 不预置 items 额度；items 语义 = 已入库数，结算/扫荡用 `room = limit - used` 截断后 `used += take`（WIP 已翻转，正确）。
3. cur 公式需以「赛季首期起点」为锚：`anchor = season_start 若正好是 16 日 04:00 边界，否则 start 之后第一个边界`；`cur = anchor 到当前周期起点之间经过的边界数`（0 基），再 clamp 到 `0..len-1`。现有 WIP 仍用 `cycles_since(season_start)`，对 mid-cycle 开赛的 season_1/season_7 会多 1（详见第 4 节表）。

## 1. 官服对拍现场（切片152）

- 对拍 seed：`tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`（官服 2026-11-11 抓取；meta.at=2026-11-11T17:52:58Z，uid 230847132）；frozen_time=1794419578（2026-11-12 01:52:58 +08）；包 `data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`；shards=2。
- 官服 tower 关键值：season.id=tower_season_12；finishTs=1797364799（2026-12-16 03:59:59 +08）；period={termTs:1794772799, items:{}, cur:2, len:4}；outer 无 squad；current 空局；missions 8 条全 0/false；passWithGodCard {}；slots {}。
- 对拍报告 `tmp/s152/diff-report.json`：60 个分区中 tower 4 条差异（另有 medal/pushFlags/status 非本任务）：
  - `tower.outer.squad`：ours `array []` vs official `undefined`（缺字段）。
  - `tower.season.period.items.mod_update_token_1`：ours 60 vs official 缺。
  - `tower.season.period.items.mod_update_token_2`：ours 24 vs official 缺。
  - `tower.season.period.cur`：ours 3 vs official 2。
- 旧实现产物 `tmp/off/caseB/syncData.response.json` 与 `tmp/s152/caseB` 同形：`squad:[], items:{token1:60,token2:24}, cur:3`，即上述 4 条的来源：[实测]。

## 2. 证据

### 2.1 客户端（2.7.71 反编译 C#，[读码]）

- `reference/client-src/Assembly-CSharp/Torappu/TowerSeason.cs`：
  - `TowerSeasonPeriod.termTs:long`、`items:Dictionary<string,int>`（默认空字典）、`periodCurr:int`（`[JsonProperty("cur")]`）、`periodCount:int`（`[JsonProperty("len")]`）。
  - `TowerSeason.period` 默认 `new TowerSeasonPeriod{items={}}`；`slots` 的 JSON 名是 `slots`。
- `Torappu/TowerOuter.cs`：`squad: PlayerSquadItem[]` 无初始化（默认 null）；其余 training/towers/hasTowerPass/pickedGodCard/tactical/strategy。
- `Torappu.UI.ClimbTower/ClimbTowerEntryFloatSeasonProgressView.cs:66`：`bool isComplete = position <= closure.m_periodCurr;`；`:141-144` 把 viewModel.periodCurr/periodCount 记为 m_periodCurr/m_periodSum → 进度点按下标 0 基渲染，`cur` 是 0 基。[读码]
- 同文件 `ClimbTowerEntryMissionGroupView.cs:69/125-129` 同样 `position <= m_periodCurr`。
- `Torappu.UI.Stage/ZoneHomeClimbTowerToDoModel.cs`：
  - FeeModel{currentNum,totalNum,progress}（:14-41）；`_TryLoadOfferModel` 用 period.items[lowerItemId]/[higherItemId] 得 currentNum，totalNum=detailConst limit（:208-266）。
  - `ZoneHomeClimbTowerToDoItem.cs:164-186` 把 `feeProgressFormat` 用 currentNum/totalNum 渲染，progress 给 Slider → items 值是「当前已获得数」而非剩余额度。[读码]
- `Torappu.UI.ClimbTower/ClimbTowerItemRewardModel.cs:61-84`：lowerItemTotal/higherItemTotal=detailConst limit，items=season.period.items，倒计时=termTs。
- `Torappu.UI.ClimbTower/ClimbTowerSquadGroupViewModel.cs:331`：`(num == 0 && playerTower.outer.squad == null) || ...` → 客户端显式处理 squad==null 的「无记忆编队」状态。[读码]
- `Torappu.UI.ClimbTower/ClimbTowerInitSquadRequest.cs:18-24`：`List<AssistData> assist; List<RequestSquadSlot> slots;`（initCard 请求）；`ClimbTowerInitSquadResponse : PlayerDeltaResponse`（空 delta）。`ServiceCode.cs:980`：`CLIMB_TOWER_INIT_SQUAD = "/tower/initCard"`。[读码]

### 2.2 官方/第三方存档统计（[统计]）

有效官方样例（期号与 termTs、cur 自洽）：

| 存档 | season | termTs | cur | len | items | outer.squad |
| --- | --- | --- | --- | --- | --- | --- |
| slice152 官服 syncData（2026-11-12） | tower_season_12 | 1794772799（2026-11-16 03:59:59） | 2 | 4 | {} | 缺字段 |
| LocalArknights .../data/a.json、b.json、defaultSyncData.json | tower_season_12 | 1792094399（2026-10-16 03:59:59） | 1 | 4 | {} | null |
| DoctoratePy/syncData.json | tower_season_1 | 1676491199（2023-02-16 03:59:59） | 1 | 4 | {} | 缺字段 |
| DoctorateTs 真实档 data/user/databases/1.json | tower_season_7 | 1739649599（2025-02-16 03:59:59） | 1 | 4 | {token1:60, token2:24} | 12 项数组 |

另有模板/异常档（不采用）：LocalArknights user.json/t_userdata/defaultSyncData_1 的 season11 termTs=1700000000（假）cur0 items{60,24} squad[]；OpenBachelorS/data/tmpl.json season7 同形；yostar/YoStarNewUserData.json season10 finish=termTs=1792148399（与赛季区间不符）cur3 items{} squad:null；opendoctoratepy-ex-public/data/user/user.json season5 cur3 termTs=2026-04-16 items{} squad:null。模板值互相矛盾（cur0+满额度、cur3+空额度），只说明第三方模板不可作语义证据。

关键交叉证据（items 方向）：真实档 1.json 中 `inventory.mod_update_token_1=389`、`mod_update_token_2=182`（累计库存），而 `season.period.items={60,24}` 恰为 detailConst 上限；若 items 是「剩余额度」，活跃玩家仍剩满额 60/24 不成立；若是「已获得累计（封顶）」，则 60/24 为打满。官方新档各项 {} 即 0 已得。要求：[统计]+[推断]。

### 2.3 权威规则（PRTS 保全派驻，[权威]+[读码]）

来源：https://prts.wiki/w/保全派驻 （2026-04 版本正文；本切片抓取）

- 奖励周期：每 1 个月，每月 16 日 04:00 刷新；一个奖励周期内可入库 60 数据增补条 + 24 数据增补仪，「达到上限时将无法获得超出的报酬」。
- 任务中每清理一个阶段获得增补条/仪，暂存在**当次任务酬劳统计**（`current.reward`），任务结束（settleGame）时全部入库。
- 每个区域的「周期清理记录」奖励（layerReward）可获得增补条/仪/模组数据块，但「不计入当前周期奖励报酬计数」。
- 派驻周期：每 4 个奖励周期合并为一个派驻周期；周期清理记录在派驻周期刷新时重置。
- 2022/12/15 16:00 起改为 1 个月奖励周期 + 4 周期派驻周期；2024/12/05 起全权委托代理指挥跳过作战并结算报酬（对应 sweepGame）。

### 2.4 内容包（[读码]/[统计]）

`D:/develop/DoctorateTs/data/excel/climb_tower_table.json`（与 data/pkg 同源；包对象表名 climb_tower_table）：

- detailConst：`lowerItemId=mod_update_token_1`、`lowerItemLimit=60`、`higherItemId=mod_update_token_2`、`higherItemLimit=24`、`sweepCostCount=2`、`squadMemStartTime=1733364000`。
- 12 个 seasonInfos 的 StartTs：仅 season1=1671076800（2022-12-15 12:00 +08）与 season7=1733364000（2024-12-05 10:00 +08）不是 16 日 04:00；其余 10 个（含 season12=1786824000，2026-08-16 04:00）全部对齐边界。
- EndTs：season1 1681588799（2023-04-16 03:59:59）、season6 1733363999（2024-12-05 09:59:59，被赛季切换截断）、season7 1744747199（2025-04-16 03:59:59）、season12 1797364799（2026-12-16 03:59:59）。

### 2.5 参考实现（[读码]，仅作旁证）

- D:/develop/ref/DoctoratePy/server/tower.py:122-123：`period.items.setdefault("mod_update_token_1",0)`；:144-185 掉落时用 `current.reward + items` 与 limit 比较；:507-523 settle 时 `items[token] += current.reward[token]`，并回显 reward.from/to。⇒ items = **已入库累计数**，佐证 A 的方向。
- 同一文件没有维护 period.cur/termTs（模板静态），不能作 cur 证据。
- D:/develop/DoctorateTs/app/game/modules/tower/tower-reward.ts:343-381：以 inventory 持有量当作额度上限、layerReward 也消耗额度——PRTS 明确周期清理记录不计入额度，且官方 period.items 与 inventory 无关，因此该参考实现此处**不采用**；其 tower-reward.ts:244-245 只建 `{termTs:0,items:{},cur:0,len:0}` 骨架。

## 3. 同步入口与切片 152 的历史实现

当前账号同步由 [collect_account_push](../../crates/dtnext-shard/src/sync.rs) 调用 [SyncCache::refresh_tower_push](../../crates/dtnext-rules/src/sync_refresh.rs)。只有未开局且上次周期刷新没有写入时，才可复用检查结果。内容包、`tower` 或 `dnExt.tower` 变化，时间早于检查时刻，或到达月度、赛季、扫荡及历史记录切换边界时，都要重新检查。WAL 恢复直接应用已提交的分区，不执行周期刷新。

以下行号和 WIP 均指切片 152 调研时的代码。

### 3.1 HEAD 9c422a8 的旧行为（= 切片152 4 条差异根因）

- `tower.rs:464-497 ensure_period`：`cur = cycles_since(season_start, now) % PERIOD_CYCLE_LEN + 1`（:469-471）→ 1 基、且用 raw season_start；period 变化时把 items 预置成 `{lower:60, higher:24}`（:480-483）。
- `tower.rs:816 ensure_tower_value`：`outer.entry("squad").or_insert_with(|| json!([]))` → 首同步补空数组。
- `tower.rs:1066 init_card`：成功确认编队时写 `outer.squad`（这个位置本身是对的）。
- 结算 `settle_tally` / 扫荡 `sweep_tally` / 掉落累计 `accumulate_level_drops` 当时把 items 当「剩余额度」做减法（HEAD 对应位置见 git show HEAD 版本）。

### 3.2 切片 152 调研时的 WIP

- `ensure_period:467-498`：cur 改为 0 基 `cycles_since(season_start) % 4`（:471-473），items 刷新时清空为 `{}`（:484），termTs/cur/len 写入（:481-486），cycle_wrapped 判定 `cur <= prev_cur`（:478）。
- `ensure_tower_value:800-835`：已删除 squad 预建；period 缺省骨架 :833 `{termTs:0,items:{},cur:0,len:0}`。
- `accumulate_level_drops:562-605`：按「已入库数」计算 room（:568-575），tally 用 `min(room)` 截断（:583-592）。
- `settle_tally:609-645`：`take = min(tally, limit - used)`，写 `used + take`（:620-625）；`sweep_tally:652-693` 同口径（:671-676）。
- `init_card:1073` 仍写 `outer.squad`（保留，正确）。

### 3.3 对 WIP 的实测（[实测]）

release exe（2026-11-11 19:40 构建，晚于 tower.rs 19:37）下运行已有 `tmp/s152/verify-tower.mjs`：

```
SUMMARY pass=20 fail=0
PASS A 首同步 tower 分区与官服逐字节一致
PASS A period={termTs,items:{},cur:2,len:4}
PASS A outer 不写空 squad
PASS B 跨期清空 items（不预置额度） / cur 推进到 2 / termTs 对齐 / 幂等
PASS C/D 扫荡按累计已入库封顶、满额零发放
```

⇒ 切片152 的 4 条 tower 差异在当前 WIP + 该构建下已消失。注意该验证脚本未覆盖 mid-cycle 赛季（season_1/7）的 cur。

## 4. cur 公式：现有 WIP 的历史赛季缺口与建议

官方 4 个有效样本对两种公式的对照（计算 [推断]，样本值 [统计]）：

| 样本 | season_start | now（档内 term 所在周期） | 官方 cur | `cycles_since(season_start)`（WIP） | anchor 公式 |
| --- | --- | --- | --- | --- | --- |
| 官服 2026-11-12 | 2026-08-16 04:00（对齐） | 2026-10-16~11-16 周期 | 2 | 2 | 2 |
| a.json（2026-10-16 前） | 同上 | 2026-09-16~10-16 周期 | 1 | 1 | 1 |
| DoctoratePy（season1） | 2022-12-15 12:00（mid） | 2023-01-16~02-16 周期 | 1 | **2** | 1 |
| 真实档（season7） | 2024-12-05 10:00（mid） | 2025-01-16~02-16 周期 | 1 | **2** | 1 |

公式定义：

```text
anchor = period_start(season_start) == season_start
    ? season_start
    : period_start(period_start(season_start) + 32*86400)   // = season_start 之后第一个 16 日 04:00
cur = cycles_since(anchor, now)                              // 0 基：anchor 之后、当前周期起点（含）之前的边界数
cur = clamp(cur, 0, PERIOD_CYCLE_LEN - 1)                    // len=4；正常赛季不会越界
```

`cycles_since`（现有实现 :429-437）本身可直接复用，只需把入参从 season_start 换成 anchor；`period_start(:403-420)`、`period_end(:423-426)` 不用改。

建议改法（伪代码，最小 diff）：

```rust
let season_start = current_season(package, now).map(|info| info.start);
let cur = season_start
    .map(|start_ts| {
        let first = period_start(start_ts);
        let anchor = if first == start_ts { start_ts } else { period_start(first + 32 * 86_400) };
        cycles_since(anchor, now).clamp(0, PERIOD_CYCLE_LEN - 1)
    })
    .unwrap_or(0);
```

items/结算建议（WIP 已基本符合，确认即可）：

- 周期刷新只在 `prev_term != end` 时写 `{termTs: end, items: {}, cur, len}`；同周期重复 sync 不重写任何字段（幂等）。
- items 读取 `used = max(0, items[id] or 0)`；`room = max(0, limit - used)`；settle/sweep 的 `take = min(pending, room)`；写回 `used + take`，**永不做减法、永不预置 limit**。
- `/tower/layerReward` 不写 items（现行 `layer_reward` 已如此）；不要把周期清理记录计入额度。
- `outer.squad`：删除 ensure 预建；导入档为 `null`/缺字段时保持原样，不要归一成 `[]`；只在 `init_card` 成功时写。
- 若赛季数据 len 将来不是 4：`len` 仍写 `PERIOD_CYCLE_LEN`（内容包没有 len 字段，PRTS 固定 4 个周期）；cur 用 clamp 而不是 `%`，避免越界回绕产生错误的 cur=0。

## 5. 未验证项与风险

1. **items 中间值**：只观测到「缺键(0)」与「打满(60/24)」两种官方样本，未观测到 1..59/1..23 的稀疏中间值；「缺键=0、逐次累加、上限截断」由客户端读法 + DoctoratePy 参考 + PRTS 推断。[推断]
2. **mid-cycle 赛季开头窗口**：season1（2022-12-15 12:00–12-16 04:00）、season7（2024-12-05 10:00–12-16 04:00）期间官方 period.cur/termTs 取值无样本；anchor 公式给 cur=0、termTs=下一个 16 日 04:00-1，属推断。[推断]
3. **termTs 在赛季结束后的行为**：赛季结束后官方是否冻结 termTs/cur，无样本；现有 refresh 会按 now 计算并写当前月周期（包括赛季外），与官服可能不同。[推断/未验证]
4. **items 的写入时点**：PRTS 明确 settle 入库；代理指挥 sweepGame「立即结算相应报酬」也计入。官方 settle/sweep 响应是否回传 period 未验证（syncData 才读得到）。
5. **squad 的 null vs 缺字段**：官方不同版本/抓包可能是省略或显式 null；切片152 官服为省略，故本仓以「不预建、保持导入形状」为原则；若未来对拍目标给 null，不要主动改成 []。[统计]
6. **cur 是否可能由服务端不依赖 season_start 维护**：所有有效样本都可被 anchor 公式解释（含 mid-cycle 两季），但无法排除官方内部按「开赛时的全局周期索引」维护；现有证据下 anchor 公式是唯一自洽且能同时解释 season1/7 的做法。[推断]
7. 本调研未运行 `cargo build`/对拍（只读）；WIP 为他人未提交改动，提交前需按项目质量门（workspace build 0 warning、contract check）复核。

## 6. 复现

- 对拍：`node tmp/s152/probe.mjs`（frozen_time=1794419578，shards=2，seed=官服 syncData）产出 `tmp/s152/run.log` 与 `diff-report.json`。
- WIP 行为：`node tmp/s152/verify-tower.mjs`（已有脚本，A 首同步逐字节、B 跨期、C/D 扫荡封顶）。
- 内容包：`D:/develop/DoctorateTs/data/excel/climb_tower_table.json`（seasonInfos/detailConst）。
- 客户端：`D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/`（Torappu/TowerSeason.cs、Torappu/TowerOuter.cs、Torappu.UI.ClimbTower/*、Torappu.UI.Stage/ZoneHomeClimbTowerToDoModel.cs）。
- 存档：官服 `tmp/off/8c3d577f-774f-4116-9d21-75e2281b122c/syncData.json`；真实档 `D:/develop/DoctorateTs/data/user/databases/1.json`；旁证 `D:/develop/ref/DoctoratePy/syncData.json`、`D:/develop/ref/LocalArknights/LocalArknights_rootlocation/data/{a,b,defaultSyncData}.json`。
- 权威：https://prts.wiki/w/保全派驻 。
