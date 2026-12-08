# 活动纪念章（空 Template 集齐章）官方发放机制调研

- 日期：2026-11-10
- 范围：内容包 `medal_table` 中 80 枚 `template` 为空的活动/成长/关卡纪念章，官方如何发放；不写产品代码。
- 证据分级：【读码】直接读源码/数据字段；【统计】脚本对内容包或存档做全量统计；【文档】仓库内既有文档；【推断】由多条证据推出；【未验证】无法从现有材料确认。
- 关键数据源：`D:/develop/DoctorateTs/data/excel/medal_table.json`、`D:/develop/DoctorateTs/data/excel/activity_table.json`、真实官服存档 `D:/develop/DoctorateTs/data/user/databases/1.json`、客户端 `D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/`、参考实现 `D:/develop/DoctorateTs/app/game/modules/medal/medal.ts`。

## 0. 结论先行

1. **已证实（数据 1:1）**：这 80 枚不是"活动纪念章"这一模糊集合，而是内容包中**所有 `PreMedalIdList` 非空**的勋章，且全部 `template` 为空；反向也成立——`template` 非空但 `PreMedalIdList` 非空的勋章 0 枚。表数据唯一编码即：`template=null` + 前置章列表 = "集齐前置章自动获得"的集齐章。
2. **已证实（官服存档行为）**：存档中 17 枚已达成，其 `fts` 与"前置章中最大 `fts`"**逐秒相等（17/17，delta=0s）**。说明官方是在最后一张前置章达成的同一事件、同一时间戳写 `fts`，不是登录时统一补发。
3. **已证实（套组覆盖）**：按 medalId 前缀/前置关系划分的 77 个成套组中，16 个组"组内全部成员达成"→ 对应集齐章 16/16 达成；61 个组未全达成 → 集齐章 0/61 达成；两个方向都无反常例（唯一的单点反常例见第 4 条）。
4. **强推断（不做登录回溯补发）**：`medal_stage_complete_02` 是唯一"前置全部达成、但集齐章未达成"的勋章：前置最后达成于 2024-05-01，该章 2025-04-07 才进表，官服存档至今 `fts=-1`。⇒ 官方只在"前置章达成事件"时结算；对"表更新晚于达成"的章不回溯补发。
5. **已证实（客户端）**：客户端勋章请求只有 `/medal/rewardMedal`（领奖励组）、`/medal/setCustomData`、`/medal/setCardShowMedal` 三类，**没有任何"申报集齐/领取集齐章"的请求**；`preMedalIdList` 只用于 UI 展示"前置勋章"。⇒ 发章完全是服务端权威副作用，不需要也不应该新增端点。
6. **阻塞端点清单：空**。这 80 枚的发放不依赖任何活动族端点。
7. **对私服的启示**：触发点 = 任意勋章首次达成事件（战斗结算、招募/制造计数、活动 sync、登录回算等）；写 `medal.medals[id].fts=事件时刻` 即可，`val=[]`、`rts=-1`、不发奖、不推 `medalFinish`。当前仓库已实现判定（第一百二十一 切片门控「本轮首次点亮」；第一百二十三切片补 `dnExt.medal.pendingFinished`，让战斗/干员密录直写 fts 的事件也能在同一轮/重放后触发集齐章），`stage_complete_02` 在纯真实档首同步不再补建（见 §5.3）。

## 1. 数据层：80 枚到底是什么

### 1.1 1:1 编码（【统计】全表）

对 `medal_table.json` 的 `medalList`（1679 枚）做全量统计：

| 指标 | 数量 |
|---|---|
| 勋章总数 | 1679 |
| `template` 为空 | 80 |
| `preMedalIdList` 非空 | 80 |
| 两者交集 | **80** |
| `template` 非空但 `preMedalIdList` 非空 | 0 |

80 枚空模板章按 `medalType` 分布：

| 类型 | 数量 |
|---|---|
| `activityMedal`（活动/危机合约纪念章） | 69 |
| `rogueMedal`（肉鸽 + 沙盒） | 8 |
| `stageMedal`（主线通关纪念） | 2 |
| `growthMedal`（养成纪念） | 1 |

这 80 枚的其它字段特征（【统计】）：
- `medalRewardGroup` **全部为空** → 它们本身不带奖励，领奖接口对它们无事可做；
- `advancedMedal`、`originMedal` 全为 null，`isHidden` 全为 false；
- 69 枚有 `expireTimes`（活动有效期窗口，INIT/PERM 类型），但这只影响 UI 是否展示，不影响发放判定；
- `getMethod` 字段对它们全部为 null（没有"获取方式"文案），进一步说明它们是"自动结算"型。

条目形状（真实存档 `1.json` 的 `medal.medals`，按 medalId 索引）：`{id, val, fts, rts}`。17 枚已达成条目的键集合就是 `id,val,fts,rts`，其中 `val=[]`、`rts=-1`、`fts>0`（【统计】）。即：集齐章达成只需要写 `fts`，不需要进度数组，也不需要可领奖标记。

### 1.2 套组结构（【统计】）

按 `medalId` 前缀（`medal_activity_<名>_NN`、`medal_rogue_N_NN`、`medal_sandbox_N_NN`）与前置关系分组：

- 69 个 `medal_activity_*` 前缀组、6 个 `medal_rogue_N` 组、2 个 `medal_sandbox_N` 组，共 **77 个成套组**；每组恰好 1 枚空模板章，且该章的 `preMedalIdList` 就是组内其他成员（逐组校验，0 例外）。
- 另有 3 枚自成一体、不走同名前缀组：`medal_stage_complete_01`（前置 5 枚 `medal_stage_normal_02/03/05/07/10`）、`medal_stage_complete_02`（前置 6 枚 `medal_stage_normal_12/14/16/18/20/22`）、`medal_growth_talents_01`（前置 6 枚成长章）。
- 典型前置规模：活动纪念章 8~12 枚（如 `medal_activity_12side_01` 前置 `_02.._12` 共 11 枚）；肉鸽/沙盒 11~12 枚；危机合约 `recalrune` 组 4 枚（`_025/_035/_045/_055`）。
- 特例：`medal_activity_12d0_10` 是套组最后一格（编号不是 _01），前置 `_01.._09`；判定逻辑与其它套组一致。
- 校验：普通成员（非空模板章）都不是"集齐类"，不会被本机制重复点亮。

### 1.3 内容包有没有"活动 → 集齐章"的直接映射表

【统计】【读码】结论：**有活动/勋章的分组展示映射，但没有独立的发放映射表；发放判定只看 `preMedalIdList`。**

- `activity_table.json` 的 `basicInfo` 共 327 条：87 条有 `medalGroupId`，49 条有 `ungroupedMedalIds`。例：`act53side` → `medalGroupActivity53side`；`act1arkhub` 的 `medalGroupId` 为 null、`ungroupedMedalIds` 为 `["medal_activity_1arkhub_01","medal_activity_1arkhub_02"]`。
- 两个 `recalrune` 前缀组（`medal_activity_1recalrune_01`、`medal_activity_2recalrune_01`）在 `basicInfo` 中根本没有对应活动记录，说明活动表映射并不覆盖全部 80 枚。
- 在 63 张 excel 里这 80 个 id 只出现在 `medal_table`；`roguelike_topic_table` 有 `showMedalId=medal_rogue_1_01` 一类**展示**引用，`retro_table` 无勋章引用，`gamedata_const` 无相关常量。
- 反证：如果发放依赖活动表，则无法解释 12 个"活动早已结束、活动配置可能已变"的 12side/19side/... 套组仍按同一规则（前置全达成）发章；也不必解释 `recalrune` 无活动记录却正常发放。

⇒ 活动表映射只服务 UI（勋章墙分组、活动页跳转），**不能**作为发放入口。

### 1.4 跨版本稳定性（【统计】）

| 内容包 | 勋章总数 | 空模板 | `stage_complete_02` |
|---|---|---|---|
| 旧包 `D:/develop/ref/OpenBachelorS/res_2461/excel/medal_table.json` | 1240 | 57 | 不存在 |
| 当前包 `D:/develop/DoctorateTs/data/excel/` | 1679 | 80 | 存在 |

旧包 `medal_activity_12side_01` 同样是 `template=null`、`preMedalIdList` 11 枚、`_02.._12`。⇒ 集齐章机制跨版本稳定，只是随内容包版本增加枚数；这也为"表更新晚于前置达成 → 不补发"提供了另一种解释（旧版本玩家没有该章，新版本也不追溯）。

## 2. 真实官服存档：17 枚已达成章的行为分析

### 2.1 全量对照（【统计】`1.json`）

存档 `medal.medals` 共 1190 条记录。80 枚空模板章中的 17 枚 `fts>0`，其余 63 枚缺失条目（等价于未达成）。17 枚的 `fts` 与前置章最大 `fts`：

| 勋章 | 类型 | 前置数 | fts | 最大前置 fts | 差值 |
|---|---|---|---|---|---|
| `medal_activity_12side_01` | activity | 11 | 1659616765 | 1659616765 | 0 |
| `medal_activity_19side_01` | activity | 9 | 1689737906 | 1689737906 | 0 |
| `medal_activity_25side_01` | activity | 9 | 1717295522 | 1717295522 | 0 |
| `medal_activity_26side_01` | activity | 9 | 1719643951 | 1719643951 | 0 |
| `medal_activity_27side_01` | activity | 9 | 1724569315 | 1724569315 | 0 |
| `medal_activity_28side_01` | activity | 9 | 1726982248 | 1726982248 | 0 |
| `medal_activity_30side_01` | activity | 9 | 1734836973 | 1734836973 | 0 |
| `medal_activity_31side_01` | activity | 9 | 1708045893 | 1708045893 | 0 |
| `medal_activity_33side_01` | activity | 9 | 1714483801 | 1714483801 | 0 |
| `medal_activity_34side_01` | activity | 9 | 1718502988 | 1718502988 | 0 |
| `medal_activity_35side_01` | activity | 9 | 1723714173 | 1723714173 | 0 |
| `medal_activity_38side_01` | activity | 9 | 1731804630 | 1731804630 | 0 |
| `medal_rogue_1_01` | rogue | 10 | 1654241174 | 1654241174 | 0 |
| `medal_rogue_2_01` | rogue | 11 | 1687917489 | 1687917489 | 0 |
| `medal_rogue_3_01` | rogue | 11 | 1694870762 | 1694870762 | 0 |
| `medal_rogue_4_01` | rogue | 11 | 1725721010 | 1725721010 | 0 |
| `medal_stage_complete_01` | stage | 5 | 1658562031 | 1658562031 | 0 |

全部 17 枚的 `val=[]`、`rts=-1`（【统计】）。没有一例是"前置全达成但 fts 时间晚于最后前置"或"fts 早于最后前置"——**统一为同一秒**。

### 2.2 套组覆盖对照（【统计】）

- 77 个成套组：16 个组内全部成员达成 → 16 枚集齐章全部达成；61 个组未全达成 → 0 枚集齐章达成。
  - 活动组 12/69 全达成（12side、19side、25~28side、30side、31side、33~35side、38side），其余 57 个活动组未全达成；
  - 肉鸽/沙盒 8 组中 4 组全达成（rogue_1~4），rogue_5/6 与 sandbox_1/2 未全达成。
- 3 枚自成一体章：`stage_complete_01` 已达成；`stage_complete_02` 反常（见 2.3）；`growth_talents_01` 前置未全达成、未达成。
- 两个方向的反常例统计：前置全达成但集齐章未达成 = **1 例**（stage_complete_02）；前置未全达成却集齐章达成 = **0 例**。

### 2.3 唯一反常例 `medal_stage_complete_02`（【统计】+【推断】）

| 项 | 值 |
|---|---|
| 进表时间 `displayTime` | 1743998400 = 2025-04-07 04:00 UTC（12:00 UTC+8） |
| 前置 | `medal_stage_normal_12/14/16/18/20/22`，6 枚 |
| 前置最后达成 | 1714569971 = 2024-05-01 13:26:11 UTC |
| 官服存档 `fts` | **-1（未达成）** |

推论：该章进入内容包时，玩家 6 枚前置章早已全部达成，但官方**没有**在登录/同步时补算；此后玩家仍在活跃（存档包含 2026 年活动数据），仍未获得。⇒ 结算只在"前置章达成的那个事件"触发，登录回算不补发。

### 2.4 fts 语义的两种等价解释（【推断】）

官方写 `fts` 只有两种可能：
1. 在该次"前置章达成"事件里取服务器当前时间 `now`；
2. 直接复制最后一张前置章的 `fts`。

由于两者发生在同一请求/同一时刻，结果逐秒相同，**从存档无法区分，且实现等价**。私服任选其一即可与官服行为一致（推荐 1，见 §5.2）。

## 3. 客户端：没有发放入口，只有展示与领奖

### 3.1 数据模型与 UI 展示（【读码】客户端）

- `D:/develop/DoctorateTs/reference/client-src/Assembly-CSharp/Torappu/MedalPerData.cs:27`：`public string[] preMedalIdList;` —— 客户端把前置列表作为勋章静态数据下发。
- 展示逻辑：`Torappu.UI.Medal/MedalCommonViewModel.cs:998-1015`（`CheckIfShowPreMedalListDuringNotGet` 未获得时是否展示前置列表）、`MedalListNoGetItemDetailView.cs:245-285`（`_preObj.SetActive` + `adapter.viewModelList = preMedalIdList`）、`MedalListAlreadyGetItemDetailView.cs:300-322`。
- 即客户端把 `preMedalIdList` 当作**"需要先获得哪些勋章"**的说明性渲染数据，不参与判定。

### 3.2 请求清单（【读码】grep 全客户端 `*Medal*Request`）

全客户端只有 3 个勋章请求类：

| 请求类 | 文件:行 | 字段 | ServiceCode |
|---|---|---|---|
| `GetRewardMedalRequest` | `Torappu/GetRewardMedalRequest.cs:6,10,14` | `medalId`、`group` | `Torappu.Network/ServiceCode.cs:392` `/medal/rewardMedal` |
| `MedalSetCustomDataRequest` | `Torappu/MedalSetCustomDataRequest.cs:7` | 自定义展示数据 | `ServiceCode.cs:395` `/medal/setCustomData` |
| `SetCardShowMedalRequest` | `Torappu/SetCardShowMedalRequest.cs:8` | 名片展示勋章 | 名片相关 |

没有任何"集齐章申报/领取"请求；`preMedalIdList` 也不会随请求上传。⇒ 发章只能由服务端在勋章状态变化时自己写。

### 3.3 推送与客户端刷新（【读码】）

- `Torappu.UI/MedalPushMsgPayload.cs:11`：`public List<string> idList;`。
- `Torappu.UI/MedalToastTrigger.cs:76`：`HandleMessage(List<MedalPushMsgPayload> msgList)` 消费 pushMessage 弹获得提示。
- 但推送与否由服务端决定；集齐章无奖励组，官方口径不推（见 §4.2）。

### 3.4 解析成本（【推断】）

对客户端而言，集齐章只需要响应 delta 里的 `medal.medals[id].fts`：
- 无需新增响应字段/端点，复用通用 `playerDataDelta.modified`；
- `val` 不需要（客户端对无进度勋章用空数组），`rts` 保持 -1；
- 客户端下一次打开勋章墙时从增量状态渲染即可，无额外解析成本。

## 4. 参考实现与官方脚本的交叉验证

### 4.1 TS 参考实现（【读码】`D:/develop/DoctorateTs/app/game/modules/medal/medal.ts`）

`:157-222` 的 `onMedalComplete` 在任一章达成后调用 `_settleCollectionMedals()`（`:161-163` 注释即"集齐章结算：无 template 的章靠 preMedalIdList 集齐解锁——任一章达成后重算"）：

- `:183-222`：遍历 `medalList`，跳过 `m.template` 或 `preMedalIdList` 为空的章（`:187`）；
- 跳过已有进度或 `fts>0` 的章；
- `allDone = pre.every(fts>0 或 val[0][0]>=val[0][1])`；
- 满足则写 `fts = now`（同时写 `this.medals` 与 `_playerdata.medal.medals` 两份）、markDirty、`pushMessage("medalFinish",{idList:[id]})`，有 `medalRewardGroup` 时顺带领奖；
- 关键：只在 `medal:complete` 事件后重算，**不在登录 init 里跑**（与 §2.3 的"不回溯"一致）。

该实现是当前仓库 `medal_progress.rs` 的直接参考对象；它的"事件驱动、非登录播种"口径与官服存档行为吻合。

### 4.2 官方 Lua 脚本与推送口径（【读码】+【文档】）

- `D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua`（约 180 行）只实现 `JoinGameDays` 一类计数，注释自认"40+ 模板只搬了 1 个"，且**无奖励组不推 medalFinish**；它是本项目的自有移植，不是官方语义来源。
- 仓库既有审计 [勋章审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#L415) 记录：`Medal.PushCompleted` 注释写明 `medalFinish` 只写在 `rewardMedal` 里、`rewardMedal` 只被 `onMedalComplete` 在勋章**有 `medalRewardGroup`** 时调用 ⇒ **无奖励组的章完成时不推**；金本 syncData 的 `pushMessage` 只有 `serverNotice`。
- 内容包 1679 枚中 `MedalRewardGroup` 非空仅 2 枚（`medal_player_recruitcount_03/_05`），这 80 枚全为空 ⇒ 本机制无推送。

### 4.3 其它参考实现（【统计】grep）

`preMedal` 在 DoctoratePy / OpenBachelorS / LocalArknights 源码中 0 命中（只命中数据 json）；OpenBachelorS `player_data.py:367-374` 仅全量种子勋章 `fts=1700000000`，DoctoratePy `social.py:804-813` 仅展示。⇒ 没有额外语义证据，不能作为官方行为佐证。

## 5. 对私服的实现规范

### 5.1 触发点与算法（建议 spec）

在**任意勋章首次达成的事件处理末尾**（战斗结算、招募/制造/公招计数、活动 sync、syncData 回算等）执行：

1. 仅对 `template` 为空且 `preMedalIdList` 非空的勋章（当前 80 枚）判定；
2. `pre_done(id, p) = fts(p) > 0 || (val(p)[0][0] >= val(p)[0][1] > 0)`（与仓库 `medal_progress::entry_done:1276-1296` 一致）；
3. 若前置全部 done 且自身 `fts <= 0`：写 `medal.medals[id] = {id, val: [], fts: 事件 ts, rts: -1}`，进 `playerDataDelta.modified`；
4. 不写 `rts`、不发奖励（80 枚 `medalRewardGroup` 全空）、不推 `medalFinish`（无奖励组）；
5. 已达成的不重复写；同一事件里多枚新增可批量进 delta。

### 5.2 与官服"逐秒一致"的取舍

官方 `fts == 最后一张前置章 fts`。若私服在"前置章达成事件"里写 `now`，天然得到同秒值；若为了绝对一致，也可以复制 max 前置 `fts`（两实现等价，见 §2.4）。**关键不是取哪个值，而是不要在"前置章早已达成、只是表里刚出现"的章上补发。**

### 5.3 本仓库现状与差异（【读码】+【文档】）

当前仓库已实现集齐章判定，但与官服有 1 枚差异：

- `crates/dtnext-rules/src/progression/medal_progress.rs:13` 文档即"无 Template 的集齐章按 PreMedalIdList 结算"；判定在 `refresh_medals:1337-1463`，第二轮空模板结算在 `:1448-1462`（前置全 done → `ensure_medal_entry` + 写 `fts` + 记 updated/finished）；`note_finished:1328-1336` 只对 `has_reward_group` 建推送列表（`MedalDef.has_reward_group:1305`），80 枚全无奖励组 → 不推。
- `crates/dtnext-shard/src/lib.rs:4568-4602`：每次 `/account/syncData` 调 `refresh_medals`（`:4589`），首次点亮且带奖励组的章随响应 push（`:4590-4593`）；`:11368-11379` 战斗重放路径只回填、不推（注释说明避免重复弹窗）。
- 问题：第二轮是**每轮刷新都跑**，因此纯真实存档首次登录就会补建 `medal_stage_complete_02`。[当期实测](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md#L5353) 实测记录："种子 A（纯真实存档）| 16 处变化 = 既有 15 处补发 + 集齐章 `medal_stage_complete_02` 补建；补建条目全部已达成；二次/三次同步无 medal 增量"。
- 结论：本仓库比官服多 1 枚（在 `stage_complete_02` 前置已全达成的账号上）。如果目标是"与官服存档逐枚一致"，需要把第二轮收紧为**仅当本轮第一轮有前置章新达成时才结算**（类似 TS 参考实现的 `onMedalComplete` 事件驱动口径）；若目标是"补偿内容更新导致的缺失"，则保留现状但需在产品层接受与官服差异。
- 推送时机差异已在 `docs/audit/mission.md:146` 记录（官服在完成事件瞬间推、本仓在下次 syncData 回算补推），与该章判定无关，但同属"事件驱动 vs 回算驱动"的口径差异。

### 5.4 阻塞端点清单（只记录，不新增）

**空。** 理由：
- 客户端无发章请求（§3.2），服务端写 `fts` 即可；
- 发放不依赖活动族端点：判定只看 `preMedalIdList`，前置章的达成分别由关卡结算/肉鸽/活动模板各自的事件点亮；这些前置章的达成逻辑若尚未实现，属于对应活动族的实现工作，不是这 80 枚集齐章"发放入口"的阻塞；
- 领取奖励走既有 `/medal/rewardMedal`，但这 80 枚无奖励组，实际不会被领取。

## 6. 未验证 / 风险

1. 【未验证】官方是在"任意勋章完成事件"做全局重扫，还是只检查同套组/同活动：两种实现行为等价，只是性能差异；无法从存档区分。
2. 【未验证】官方 `fts` 取 `now` 还是复制最后前置 `fts`：逐秒一致，实现等价（§2.4）。
3. 【未验证】官方是否在事件响应内推 `medalFinish`：既有审计与 Lua 脚本表明只对带奖励组的章推（本 80 枚不推），但缺少真机抓包直接证据。
4. 【推断】"不回溯补发"目前只有 `stage_complete_02` 一例支持；不排除未来版本迁移/特殊活动有补发逻辑，但当前机制下按事件驱动实现是最安全的。
5. 【未验证】未来内容包若给这 80 枚中的某些章加上 `medalRewardGroup`，需要同步实现 `rts`/领奖语义（当前 0 枚，无需处理）。
6. 【未验证】真机客户端在"登录回包 delta 不含某集齐章但前置已全达成"时不会本地点亮（读码显示客户端无该逻辑，但未真机复现）。
7. 【推断】`expireTimes` 对已达成章无影响（存档中 17 枚已达成章的过期窗口各异仍保留 `fts`），但过期窗口与展示过滤的真机行为未验证。

## 7. 证据索引

| 证据 | 路径 | 用途 |
|---|---|---|
| 内容包勋章表 | `D:/develop/DoctorateTs/data/excel/medal_table.json` | 1679 枚、80 空模板、前置/类型/奖励组全量统计 |
| 内容包活动表 | `D:/develop/DoctorateTs/data/excel/activity_table.json` | `medalGroupId`/`ungroupedMedalIds` 映射与覆盖缺口 |
| 真实官服存档 | `D:/develop/DoctorateTs/data/user/databases/1.json` | 17 枚达成、fts==maxPre、stage_complete_02 未达成 |
| 旧内容包 | `D:/develop/ref/OpenBachelorS/res_2461/excel/medal_table.json` | 1240/57、无 stage_complete_02，机制跨版本稳定 |
| 客户端勋章数据模型 | `reference/client-src/Assembly-CSharp/Torappu/MedalPerData.cs:27` | `preMedalIdList` 字段 |
| 客户端前置展示 | `.../Torappu.UI.Medal/MedalCommonViewModel.cs:998-1015` 等 | 前置列表只用于 UI 渲染 |
| 客户端请求清单 | `.../Torappu/GetRewardMedalRequest.cs:6,10,14`、`MedalSetCustomDataRequest.cs:7`、`SetCardShowMedalRequest.cs:8` | 无发章请求 |
| 客户端 ServiceCode | `.../Torappu.Network/ServiceCode.cs:392,395` | `/medal/rewardMedal`、`/medal/setCustomData` |
| 客户端推送消费 | `.../Torappu.UI/MedalPushMsgPayload.cs:11`、`MedalToastTrigger.cs:76` | 推送形状与 toast |
| TS 参考实现 | `D:/develop/DoctorateTs/app/game/modules/medal/medal.ts:157-222` | 事件驱动的集齐章结算 |
| 官方 Lua（自有移植） | `D:/develop/dts-perf-base-r2/lua/server/rules/medal.lua` | 只 JoinGameDays、非官方语义 |
| 推送口径审计 | [勋章审计](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/route-audit-2026-11.md#L415) | medalFinish 只对有奖励组的章 |
| 本仓判定实现 | `crates/dtnext-rules/src/progression/medal_progress.rs:1276-1296,1305,1328-1336,1337-1463` | 集齐章判定与推送口径 |
| 本仓接线 | `crates/dtnext-shard/src/lib.rs:4568-4602,11368-11379` | syncData 回算/重放 |
| 回算实测 | [当期实测](https://github.com/1w6qn/dtnext/blob/ae8456a464d3056a534d90040aeadfb56d886c75/docs/archive/2026-11-04-m2-building-sync.md#L5353) | 种子 A 补建 stage_complete_02 |
| 推送时机差异 | `docs/audit/mission.md:146` | 官服事件瞬间 vs 本仓回算 |
