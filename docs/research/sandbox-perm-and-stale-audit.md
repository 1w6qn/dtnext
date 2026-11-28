# 生息演算剩余勋章可行性 + 过期审计复核

> 对应共享任务：task-86（只读调研）。
> 基线：`D:/develop/DoctorateNext` HEAD `ccd78c7`（slice152 已提交，工作区干净；2026-11-12）。
> 范围：`medal_table.json` 中 Sbv2 / Sbv3 / ActivitySandbox 三族；以及 battle.md DEV-2/DEV-3、building.md DEV-8、economy.md B2 的复核。
> 纪律：未改任何源码、契约、其它 docs，未 git 提交；本文件为唯一交付。
> 证据分级：【读码】= 直接读当前源码/客户端反编译/内容表；【统计】= 对内容表或存档做可复现统计；【抓包】= 官方真实存档/抓包实测；【参考】= 参考实现，仅作线索；【推断】= 无直接字段时的推导。

## 0. 结论速览

### 0.1 数量与现状

`docs/research/medal-batch3-feasibility.md` 的 B 档沙盒族为 **23 模板 / 26 枚**：

- Sbv2「沙洲遗闻」：11 模板 / 12 枚；
- Sbv3「重启锚点」：10 模板 / 11 枚（`Sbv3DungeonKillEnemyType` 有 2 枚；该文档第 35 行把 Sbv3 写成 10 枚是笔误）；
- 沙中之火：2 模板 / 3 枚。

**当前代码已实现 16 模板 / 17 枚**（Sbv2 9 模板/10 枚 + Sbv3 7 模板/7 枚），**剩余 7 模板 / 9 枚**。`docs/research/medal-batch3-feasibility.md:35` 的「本仓完全没有 sandboxPerm 解析」已经部分过期：当前已有**只读解析器**（`crates/dtnext-rules/src/progression/medal_progress.rs:1450-1461`），但**没有契约/net/shard 的 sandboxPerm 写路由**，也没有进度写档件；真实官服档的该分区为空。

剩余 7 模板的三分类：

| 分类 | 模板 / 枚 | 具体 |
|---|---|---|
| 可做（静态桥接，S） | 2 / 2 | `Sbv3BattleTaskCount`、`Sbv3ElectricScore` |
| 需事件计数 | 3 / 4 | `Sbv2BattleFinishWithChar`、`Sbv2PassRiftCount`、`Sbv3DungeonKillEnemyType`（2 枚） |
| 无数据源（不做） | 2 / 3 | `ActivitySandboxCreateItem`（2 枚）、`ActivitySandboxAchieveEnding` |

> 注：`Sbv3BattleTaskCount` / `Sbv3ElectricScore` 的「可做」仅指**导入的 V3 存档 + 成就桥接**；自建进度仍需要事件计数，见 §2.4/§2.5。仓库没有 sbv 玩法路由，所有「事件」路径的触发点目前都不存在。

### 0.2 最小落地路径总表

| 路径 | 覆盖 | 改动面 | 成本档 | 可验证性 |
|---|---|---|---|---|
| S：只读静态/成就桥接 | V3 2 模板 / 2 枚 | 只改 `medal_progress.rs` 的 `evaluate_progress` 读取分支；无新路由、无新契约、无 WAL | 约 40-80 行 | 只能用客户端默认档/伪造 V3 存档验证；无真实 V3 抓包，置信中 |
| M：事件计数器 + 既有路由挂点 | Sbv2 2 + Sbv3 3 模板 / 6 枚（含 2 枚 V3 桥接的「自建进度」兜底） | `counter_key` / `param` 目标解析 / `bump_counter` / 事件结算；若 sbv 路由存在，加触发钩子 | +150-300 行，依赖 sbv 路由 | 需合成请求 + WAL 重放对拍；没有路由时不能跑真事件 |
| L：新建 sandboxPerm 存档/端点全链路 | 23 模板 / 26 枚 + 后续玩法 | contract/net/shard/rules 全链路、V2/V3 写档、WAL/重放、客户端协议校验 | feasibility 文档估 rules+shard ≥300 行；按 23 个业务 handler 实际更高 | 需要路由级探针；不建议只为勋章做 |

### 0.3 建议

1. **先做 S（V3 两枚桥接）**：成本最低、不影响任何现有行为；但只能服务导入档，且 V3 没有真实官服抓包，必须标明「未验证」。
2. **事件计数暂不作为独立切片**：剩余 4 枚（Sbv2 2 + Sbv3 2）没有静态字段；没有 sbv 路由时无法产生事件。等 sbv 玩法/路由切片启动时，把计数器与触发点一起做（M），不要为 4 枚勋章先造 L 级路由。
3. **沙中之火 3 枚维持不做**：旧 `SANDBOX` 分区在客户端/内容表/真实档中均无可写数据源；官方抓包中的 60/60、100/100、1/1 是活动结束后的冻结值，不能反推运行时状态。
4. **审计文档需要改判**：BUG-1、B2 已修；DEV-2、DEV-3（核心）、DEV-8 仍存在。详见 §5。

## 1. 证据源与当前实现

### 1.1 证据源

| 编号 | 证据 | 路径 |
|---|---|---|
| E1 | 官方客户端 V2 存档类 | `D:/develop/DoctorateTs/reference/arknights-2.7.71-csharp/Assembly-CSharp/Torappu/PlayerSandboxV2.cs` |
| E2 | 官方客户端 V3 存档类 | 同目录 `PlayerSandboxV3*.cs`（`PlayerSandboxV3.cs`、`PlayerSandboxV3Basement.cs`、`PlayerSandboxV3CurrentSave.cs`、`PlayerSandboxV3TaskSave.cs`、`PlayerSandboxV3Collect.cs` 等） |
| E3 | 官方真实抓包（V2 有真进度） | `D:/develop/DoctorateTs/reference/tmp/account/syncData/1002.json` 的 `user.sandboxPerm.template.SANDBOX_V2.sandbox_1` |
| E4 | 真实官服档（无沙盒分区） | `D:/develop/DoctorateTs/data/user/databases/1.json` |
| E5 | 参考实现存档（结构参考，数值不可信） | `D:/develop/ref/LocalArknights/user.json`；V3 默认档 `LocalArknights_rootlocation/data/defaultSyncData_1.json` |
| E6 | 内容表 | `D:/develop/DoctorateTs/data/excel/medal_table.json`（medalList 1679 条）、`sandbox_perm_table.json`、`sandbox_table.json`、`activity_table.json` |
| E7 | 参考实现勋章 handler（仅线索） | `D:/develop/DoctorateTs/app/game/modules/medal/handlers/sandbox.ts`（23 个 handler） |
| E8 | 本仓现有语义调研 | `docs/research/sandbox-v2v3-medal-semantics.md`（290 行，含逐模板字段与行号） |
| E9 | 本仓当前实现 | `crates/dtnext-rules/src/progression/medal_progress.rs` |

### 1.2 当前代码边界

- 只读读取器：`medal_progress.rs:1450-1461` 的 `sandbox_v2_topic` / `sandbox_v3_topic`；注释明确「本仓未实现 sbv 玩法路由，该分区只可能来自导入档」。
- 已实现分支：`medal_progress.rs:1690-2089`，共 16 个模板（详见 §2.1）。
- 未实现：`medal_progress.rs:1472-2089` 的 `match template` 中没有剩余 7 模板的分支；`contracts/endpoints.json`、`crates/dtnext-net/src/server.rs`、`crates/dtnext-shard/src/lib.rs` 对 `sandboxPerm` 的写入/路由命中为 0。
- 结论：**读档能力已有，写档/事件能力没有**；因此静态回算只对导入档有效，事件驱动必须先有玩法路由。

### 1.3 已实现 16 模板（字段口径）

| 模板 | 枚 | 当前读取字段 | 代码行 |
|---|---|---|---|
| Sbv2UpgradeBase | _02 | `base.baseLv` | :1690-1704 |
| Sbv2FinishQuest | _03 | `quest.complete` 精确含参数 | :1705-1721 |
| Sbv2UnlockCook | _05 | `cook.book` 键数 | :1722-1737 |
| Sbv2PlaceBuilding | _06 | `main.stage.node[*].building[].key` | :1738-1763 |
| Sbv2PassRiftLevel | _07 | `riftInfo.difficultyLvMax[random_dungeon_*] >= 参数难度` | :1764-1793 |
| Sbv2CatchAnimal | _09 | `node.animal[].enemy[]` + `build.animal` | :1794-1852 |
| Sbv2UnlockTech | _10 | `tech.unlock` 长度 | :1853-1868 |
| Sbv2SurviveDays | _11 | `max(challenge.best.day, isChallenge ? main.game.day : 0)` | :1869-1904 |
| Sbv2KillBoss | _12/_125 | `base.bossKill` 长度 | :1905-1920 |
| Sbv3BaseUpgrade | _03 | `base.level`（已去掉 summary 回退） | :1921-1941 |
| Sbv3QuestFinish | _04 | `quest.complete` / `quest.pending` 的 questLine 映射 | :1942-1979 |
| Sbv3GainCookbook | _06 | `inventory.cookbook` 长度 | :1980-1995 |
| Sbv3ClearDebris | _08 | `base.debris` 长度 | :1996-2011 |
| Sbv3DeployBuilding | _10 | `base.building` 中 `<主题>_building_base_decoration` 前缀键 | :2012-2042 |
| Sbv3PassDungeon | _09 | `dungeon.difficulty.difficulty_<n>.state>=2` 且 n>=难度下限 | :2043-2074 |
| Sbv3TechUnlock | _11 | `tech.unlock` 长度 | :2075-2089 |

说明（不影响本任务结论，但影响「已实现」的置信度）：

- `Sbv3DeployBuilding` 用 itemId 前缀而非内容表 `baseTrapData[].trapType==5`，因为本仓数据层暂读不到嵌套字典；换包命名变化会误判（`docs/research/medal-template-roadmap.md:82`）。
- `Sbv3PassDungeon` 用「难度 PASSED 个数」近似「建设次数」，官方是否允许同难度重复建设未验证（`docs/research/sandbox-v2v3-medal-semantics.md:276`）。
- `Sbv3QuestFinish` 用任务 id 去末段数字近似 questLine，而非读内容表 `questData[].questLine`（`medal_progress.rs:1946-1958`）。
- `Sbv2CatchAnimal` 的两处合计只是「当前兽栏 + 库存」下界，不是累计捕捉数（`medal_progress.rs:1799`）。

## 2. 剩余 7 模板逐项

### 2.1 Sbv2BattleFinishWithChar（1 枚，需事件）

- 勋章：`medal_sandbox_1_04`，参数 `["sandbox_1","char_4023_rfalcn","10"]`；getMethod「携带干员红隼战斗 10 次」。
- **静态字段：无。** V2 `troop.squad` 只保存当前局编队（客户端 `PlayerSandboxV2.cs` 的 Troop 类；现有调研 §2.1）；`RiftInfo`、`archive`、`challenge`、`collect` 都没有按干员累计战斗次数。全仓当前也没有 V2 战斗结算路由。
- 参考实现 `sandbox.ts:68-79` 是占位：把「注册至今的天数」写进进度，明确注释「未接入玩法真实状态」，不能作为语义依据。
- 官方抓包 `1002.json` 的该章 `val=[[0,10]]`、`fts=-1`（未达成），不能提供运行时 oracle。
- 事件方案：V2 `battleFinish` 成功后，取本局 `troop.squad[].charInstId`，经 `troop.chars` 映射到 `char_4023_rfalcn`；命中则对计数器 +1。计数器建议 `dnExt.medal.counters["Sbv2BattleFinishWithChar|sandbox_1|char_4023_rfalcn"]`，目标从参数第 3 位读（不是第 1 位）。
- 最小路径：**L**（先有 V2 battleFinish 路由）；路由存在后计数器本身约 M。验证必须覆盖：编队含/不含红隼、演习/失败不计、重复 finish 幂等、SIGKILL 重放一致。

### 2.2 Sbv2PassRiftCount（1 枚，需事件）

- 勋章：`medal_sandbox_1_08`，参数 `["sandbox_1","3"]`；getMethod「完成 3 次陌域探索」。
- **静态字段：无。** `riftInfo` 全字段只有 `isUnlocked / difficultyLvMax / teamLv / fixFinish / reservation / gameInfo / settleInfo / reserveTimes`（现有调研 §4.2）；`fixFinish` 是「已通关的固定陌域集合」（真实档 5 个固定陌域，官方 1002 也是 5 个），不是次数；`difficultyLvMax` 是各图最高难度，不是次数；`archive.save` 只有 2 个存档槽。
- 关键反例：官方 `1002.json` 的该章 `val=[[3,3]]`、`fts=1719666630`（已达成），但抓包中没有任何「第 3 次」计数；这说明官服历史上确实有服务端事件计数器，**而不是**能从现存档静态还原的字段。参考实现 `sandbox.ts:162-175` 把 `difficultyLvMax` 的值求和，会把「一次高难度通关」算成多次，语义错误。
- 事件方案：陌域结算（random + fixed 均计）时 +1；目标 3。计数器 `Sbv2PassRiftCount|sandbox_1`。
- 最小路径：**L**（先有 rift settle 路由）；计数器 M。验证：固定/百变各一次、重复结算不重复计数、重放一致。不能用成就 `achieve_3_15/3_16` 代替：前者阈值 5、后者阈值 1，且完成后从 pending 移除。

### 2.3 Sbv3DungeonKillEnemyType（2 枚，需事件）

- 勋章：`medal_sandbox_2_12` 参数 `["sandbox_2","0","BOSS","3"]`；`medal_sandbox_2_125` 参数 `["sandbox_2","3","BOSS","3"]`。getMethod 分别是「难度 0 以上待开发区累计击败 3 个领袖」和「难度 3 以上」。
- **静态字段：只有当前局。** 客户端 `PlayerSandboxV3CurrentSave` 有 `enemyDeathCountByLevel: Dict<int,int>` 与 `enemyDeathCountByTag: Dict<string,int>`，但位于 `current.save`，只覆盖当前局；`current.game.difficultyId` 也是当前局。关卡退出/新局后没有终身累计字段。V3 真实档/抓包不存在（官方 16 份抓包 `SANDBOX_V3` 全空或缺失；唯一 V3 样本是客户端默认档）。
- 事件方案：V3 待开发区 battleFinish 结算时，读战报/保存的 `enemyDeathCountByLevel[BOSS=2]` 差额（或战报 enemyStats 中 BOSS 击杀数），并用 `current.game.difficultyId` 映射 `exploreStageDifficultyData.difficultyLevel` 过滤 `>= 0` / `>= 3`；分别累计两个计数器，或一个计数器 + 两个阈值门槛（建议后者，避免重复计算）。必须处理同一战报重复提交、未通关、演习。
- 最小路径：**L**（V3 battleFinish 路由）；计数器 M。验证：难度 0 的 BOSS 只点亮 _12、难度 3 的 BOSS 同时满足 _12/_125、难度 2 不计 _125、重复 finish 不重复计数。

### 2.4 Sbv3BattleTaskCount（1 枚，可做 S 桥接 / 自建需事件）

- 勋章：`medal_sandbox_2_05`，参数 `["sandbox_2","20"]`；getMethod「累计完成 20 个任务」。
- 静态字段：`current.save.taskSave.finished`（`PlayerSandboxV3TaskSave`）只有当前局；没有终身的 task 计数。桥接字段：V3 的 `collect.pending.achievement["achieve_3_26"] = [cur, 50]` 或 `collect.complete.achievement` 含 `achieve_3_26`（客户端 `PlayerSandboxV3Collect.cs`；V3 内容表 `achievementData.achieve_3_26.desc` 是「累计完成 50 个关卡内任务」）。**注意成就 id 按模板版本解释**：V2 抓包 `1002.json` 的 V2 `collect` 里也有 `achieve_3_26=[0,7]`，但 V2 内容表中该 id 是「庆典常客：参加 7 次环廊源石虫庆典比赛」，不是任务计数，不能跨版本当 V3 的 oracle；V3 没有真实抓包。
- 判定：complete 含 `achieve_3_26` → 进度至少达到 V3 内容表阈值 50（>=20）；pending → 取 `cur`；否则 0。目标 20 从参数第 2 位读。实现时应读 pending 的目标值（`pending[1]`）而不是把 50 写死。**S 方案只读**，不改存档、不加路由。
- 注意：V3 桥接的成就阈值是 50，勋章阈值是 20；只能作「已达成/未达成 + 下界」，不能当完整进度条。若自建 V3 进度，需在任务领奖事件 +1（M/L）。
- 最小路径：**S**（约 30-50 行，`evaluate_progress` 一个分支）；置信中（字段强，无真实 V3 对拍）。

### 2.5 Sbv3ElectricScore（1 枚，可做 S 桥接 / 自建需事件）

- 勋章：`medal_sandbox_2_07`，参数 `["sandbox_2","3000"]`；getMethod「能源产能达到 3000」。
- **静态字段：无「基地能源产能」。** `current.game.power` / `current.save.powerValue` 是单局能量；`gameConst.electricPowerMax` 是上限常量，不是当前产能；客户端的 `electricTransferData` 聚合公式未被剥离/证实（现有调研 §4.7、§7.4）。桥接：`collect.complete.achievement` 含 `achieve_2_3`（V3 内容表：能源产能达到 4000）→ 进度至少 4000（>=3000）；`pending["achieve_2_3"]=[cur,4000]` → cur；否则 0。目标 3000 从参数第 2 位读。**注意 V2 同名 `achieve_2_3` 是「农家乐：驻扎地部署 8 个种植箱集群」，不是能源**；V3 桥接只能按 V3 内容表解释。
- 与 2.4 一样，桥接只服务导入档；V3 无真实样本，默认档的 `achieve_2_3` 是 complete，不能代表真实进度。
- 最小路径：**S**（约 30-50 行）；若要给自建存档算真实产能，必须先拿到 `electricTransferData` 的官方聚合公式或事件结算结果，属 **L/不明确**，不要臆造。
- 置信：字段存在强；「成就 4000 对应勋章 3000」是阈值包含关系（中）；无真实 V3 对拍（弱）。

### 2.6 ActivitySandboxCreateItem（2 枚，无数据源）

- 勋章：`medal_activity_1sandbox_02` 参数 `["act1sandbox","60","FOOD"]`；`medal_activity_1sandbox_03` 参数 `["act1sandbox","100","BUILDING"]`。
- 数据源核查：
  - 官方客户端全仓无 `PlayerActivitySandbox` / `SandboxAct` / `act1sandbox` 存档类；只有 `PlayerSandboxPerm` 的 `SANDBOX_V2/V3`。
  - 官方抓包 `1002.json` 与真实档 `1.json` 的 `user.activity.SANDBOX` 均为 `{}`；参考存档 `LocalArknights/user.json` 的 `activity.SANDBOX` 为 `null`。
  - 内容表 `sandbox_table.json` 仍有 `sandboxActTables.act1sandbox`（mapConst/foodProduce/buildProduce 等活动配置），但**没有玩家进度字段**；`activity_table.basicInfo.act1sandbox` 只有时间窗与 `ungroupedMedalIds`（`startTime=1674979200`、`endTime=1677959999`）。
  - 官方 `1002.json` 的这两枚已是 `[[60,60]]`/`[[100,100]]` 的冻结值（fts 2023-02），但抓包没有旧 `SANDBOX` 分区；不能反推。
- 参考实现 `sandbox.ts:282-303` 读当前 V2 的 `main.report.settle.detail.make` 并求和 `tactical + food`，且忽略参数第 3 位 FOOD/BUILDING；这是「用现行 V2 字段硬套旧活动」，不能区分两类制作，也不是旧活动数据源。**不要照抄。**
- 结论：**无数据源，维持不做**（0 行）。

### 2.7 ActivitySandboxAchieveEnding（1 枚，无数据源）

- 勋章：`medal_activity_1sandbox_04`，参数 `["act1sandbox","1","VICTORY"]`。
- 与 2.6 同源：无旧存档类、`activity.SANDBOX={}`、无 `sandboxPerm.template.SANDBOX` 分区、内容表只有活动配置；参考实现 `sandbox.ts:312-320` 也是占位（注册天数）。官方 `1002.json` 的 `[[1,1]]` 是冻结值。
- 结论：**无数据源，维持不做**。

## 3. 为什么「事件」不能只加一个计数器

本仓已有事件累计基建，但它目前只服务少量模板，直接套到 sandbox 会踩三个点：

1. **目标位不是统一的 param[0]**：`settle_event_counter_medals` 在缺少已存在目标时用 `param_num(&def.params, 0, 0)`（`medal_progress.rs:1046-1049`）。Sbv2 的 theme 在 param[0]、目标在 param[1] 或 param[2]；Sbv3 的 `Sbv3DungeonKillEnemyType` 目标在 param[3]。必须按模板分别取目标。
2. **counter_key 没有 sandbox 分支**：`medal_progress.rs:644-730` 的 `counter_key` 只覆盖 Recruit/Building/Activity 等；需要新增：
   - `Sbv2BattleFinishWithChar|sandbox_1|char_4023_rfalcn`
   - `Sbv2PassRiftCount|sandbox_1`
   - `Sbv3DungeonKillEnemyType|sandbox_2|BOSS`（或按难度分桶）
   并把事件计数与「存档基线」相加（`counter_progress:1087-1104`）。
3. **没有触发点**：仓库没有 sandboxPerm 的 contract/net/shard 路由；即便加了计数器，V2 battleFinish、V2 rift settle、V3 battleFinish、V3 task claim 都不会发生。事件路径的真实成本在「路由/写档」，不在计数器本身。

事件实现建议（等 sbv 路由切片时一起做）：

- 计数器落 `dnExt.medal.counters`（服务端专用分区，永不下发；WAL 重放按记录时间戳/事件确定性重算）。
- 每个事件必须在「成功结算且非重复」的分支里 +delta；失败/演习/重复 finish 不计数。
- 对 `Sbv3DungeonKillEnemyType`，用战报的 BOSS 击杀差额而非「结算一次 +1」；否则一次战斗杀多个 BOSS 会少计。
- WAL 只记录事件参数/差额，重放用同一前置状态重算；参考现有 `log_battle_medals` / `settle_event_counter_medals` 的幂等模式。

## 4. 官方抓包与参考存档的可用性

### 4.1 官方 `1002.json`（唯一有 V2 真实进度的抓包）

- `user.sandboxPerm.template` 只有 `SANDBOX_V2`，没有 `SANDBOX_V3` / `SANDBOX`。
- `SANDBOX_V2.sandbox_1` 顶层键：`status, base, main, rift, riftInfo, quest, mission, troop, cook, build, bag, tech, bank, buff, archive, supply, shop, month, collect, challenge, racing`。
- 关键值：`base.baseLv=6`、`base.bossKill` 7 项、`main.game.day=172`、`main.report.settle.detail.make={tactical:160,food:0}`、`riftInfo.difficultyLvMax={hunt_dungeon_1:1}`、`riftInfo.fixFinish` 5 项、`challenge.best=null`。
- 勋章：`medal_sandbox_1_08` 已达成 `[[3,3]]`，`medal_sandbox_1_04` 为 `[[0,10]]`；`medal_activity_1sandbox_02/03/04` 分别为 `[[60,60]]`/`[[100,100]]`/`[[1,1]]`，但都是旧活动冻结值。
- 结论：`1002` 是 V2 静态口径的强 oracle；**不能**给 V2 event 计数器提供运行时次数，也**不能**给 V3 提供任何真实进度。

### 4.2 真实档与参考档

- `D:/develop/DoctorateTs/data/user/databases/1.json`：无 `sandboxPerm` 分区；V2 9 枚已有冻结达成值、3 枚未达成，因此**不能**用真实档验证静态回算（已有成就会被 `fts>0` 冻结）。
- `D:/develop/ref/LocalArknights/user.json`：有 V2/V3 的拉满伪档（`baseLv=8`、`riftInfo.difficultyLvMax` 双 7、V3 `base.level=12`、`debris=43`、`tech.unlock=57` 等），可用于构造断言，但**数值不可信**，不能作为官方语义依据。
- V3 默认档 `defaultSyncData_1.json`：唯一 V3 结构样本，`quest.complete` 只有 questLine id（`mainline1..4`），`current=null`，不能证明真实玩家进度。

### 4.3 官方旧活动（沙中之火）

- `sandbox_table.json` 仍有 `sandboxActTables.act1sandbox` 的活动内容表（`mapConstTable`/`baseConstTable`/`foodProduceDatas`/`buildProduceDatas`/`developmentDatas` 等），但没有任何玩家状态表；这是「活动配置」，不是「玩家进度源」。
- 客户端 2.7.71 已无沙盒 V1 存档类；`activity.SANDBOX` 在真实档/抓包中为空。旧活动结束后，服务端不下发旧的运行时字段，所以新私服从导入档也拿不到。
- 结论：3 枚只能是历史冻结值，**无最小落地路径**（除非未来找到旧版客户端/官服运行时抓包，成本另计）。

## 5. 过期审计项复核

复核方法同 BUG-1：先读审计原文，再在当前 HEAD 搜代码，最后给「已修 / 仍存在 / 部分」；行号均为当前 HEAD `ccd78c7`。

| 审计项 | 结论 | 当前证据 |
|---|---|---|
| battle.md BUG-1（saveBattleReplay 置 hasBattleReplay） | **已修** | `crates/dtnext-rules/src/combat/battle.rs:1837-1846` live 路径、`:1857-1863` WAL 重放路径都调用同一 `:1865-1875 write_replay`；`write_replay` 在关卡条目存在时写 `dungeon.stages[stageId].hasBattleReplay=1`（`:1872-1874`）；审计 `docs/audit/battle.md:142-144` 也标记已修 |
| battle.md DEV-2（掉落体系缺失） | **仍存在** | `battle.rs:32-34` 模块注释自述「未实现概率掉落 → rewards/additionalRewards/unusualRewards/furnitureRewards 恒空」；`battle.rs:99-100` 只列首通 DropType 1/8；`crates/dtnext-shard/src/lib.rs:8636-8662`（campaignV2）把四个奖励数组传 `b"[]"`（`:8656-8659`），同类标准 battleFinish 组包（`:8824-8827`、`:8990-8993`、`:9387-9391`、`:9793-9796`）相同；无 `dropReward`/家具掉落实现 |
| battle.md DEV-3（2 星首通无奖励） | **部分（核心未修）** | `battle.rs:1525` 仍为 `first_clear = state_before != COMPLETE_STATE && victory_state == COMPLETE_STATE`，2 星（state=2）首次通关不置 first_clear；`battle.rs:1536-1539` 的 `completeTimes` 已覆盖 `complete_state==2 || 3`，即审计建议中的「计数覆盖 2/3」已实现，但首通奖励条件未改。内容包无「星数→首通」字段，官服 2 星是否算首通仍未证实（审计原文 :157-159） |
| building.md DEV-8（changeDiySolution 不校验家具拥有/限制） | **仍存在** | `crates/dtnext-rules/src/base/diy.rs:49-115 change_diy_solution` 只检查 solution 是对象/房间槽存在，直接写 `diySolution` 并按家具 Excel 重算 comfort；没有玩家家具库、数量 `Quantity`、`IsOnly`、`EnableRoomType` 校验。`crates/dtnext-rules/src/base/furniture.rs:45-60` 的 `FurnitureInfo` 只有 comfort/product/theme/byproduct，`:163-210 load_furniture_index` 也未读这些限制字段；`crates/dtnext-shard/src/lib.rs:5246-5266` 先写 WAL 再调 rules，`:19577-19602` 无额外校验。附：`save_diy_preset_solution`（`diy.rs:135-175`）只校验家具 id 存在于家具表，不是拥有/数量校验，且不是本审计端点 |
| economy.md B2（templateShop/getGoodList 补币写档） | **已修** | `crates/dtnext-rules/src/economy/template_shop.rs:82-125 get_good_list` 只读：注释 `:84-86` 明确「不发也不补足」；return `changed:false`（`:119-124`）；`write_coin` 只在购买路径（`:472`、`:507`、`:540`）使用。审计 `docs/audit/economy.md:248-253` 记录 commit `56a6612` 已去掉补币，回归真实档 tshop 逐字节不变；本次未重跑探针，仅代码级复核 |

### 5.1 审计文档状态建议

- `docs/audit/battle.md:11-14` 的 TOP 结论仍把 DEV-2/DEV-3 当作当前缺口，这是正确的；但 `:244` 已记录 BUG-1 修完，后续不要再把它列为待修。
- `docs/audit/economy.md:150-155` 是 B2 原缺陷，`:248-253` 已标注修复；两处同时存在容易误读，建议在 §150 标题加「已修，见 248」。
- `docs/audit/building.md:155-159` 的 DEV-8 仍准确，本轮无修复。

## 6. 风险、未验证与建议

1. **V3 没有真实官服进度档**：16 份抓包 `SANDBOX_V3` 全空/缺失，唯一 V3 样本是客户端默认档；S 桥接的两枚（BattleTaskCount/ElectricScore）都没有真实对拍，最高置信「中」。
2. **成就桥接不是勋章同源进度，且成就 id 跨版本不通用**：V3 `achieve_3_26` 阈值 50 vs 勋章 20、V3 `achieve_2_3` 阈值 4000 vs 勋章 3000；只能做「是否达成 + 下界」，不能把成就进度直接当勋章进度条。V2 同名 `achieve_3_26`/`achieve_2_3` 分别是「庆典比赛 7 次」/「部署 8 个种植箱集群」，不能跨版本复用。且成就完成后会从 pending 移除。
3. **事件计数器依赖 sbv 路由**：仓库当前无 sandboxPerm 写路由；先做事件计数器会得到「永远不增长」的死代码。建议与 sbv 玩法切片绑定，不单独开工。
4. **`Sbv2PassRiftCount` 的官方 3/3 是强反例**：它证明官服曾有服务端计数，但不证明该计数可从存档字段恢复；不要用 `fixFinish` 数量或 `difficultyLvMax` 求和硬凑（会误判）。
5. **沙中之火旧活动数据不可恢复**：客户端无 V1 类、抓包 `activity.SANDBOX={}`、参考档只有活动配置表；官方旧章的 60/100/1 是冻结值。除找到旧版客户端/服务端运行时抓包外，没有 S/M/L 路径。
6. **文档落后**：`medal-batch3-feasibility.md:35` 仍说「完全没有解析」，实际已有只读解析；`medal-template-roadmap.md:11/21/23/25/26` 记录的实施数与当前 16 模板一致，但 feasibility 文档的 B 档状态需要改成「只读已做、写档未做、剩余 7/9」。
7. **本轮未改任何代码**：以上 S/M/L 是方案估算，不是已实现；若做 S，需在实现切片补探针（用默认 V3 档 + 构造 `collect.pending/complete` 断言），并保持真实档零差异与 `fts` 冻结。

## 7. 附：关键结论一句话

- **当前能做的只有 S 级的 V3 两枚桥接**（BattleTaskCount/ElectricScore），且只对导入档有效；
- **Sbv2BattleFinishWithChar、Sbv2PassRiftCount、Sbv3DungeonKillEnemyType 必须等 sbv 玩法路由 + 事件计数**，没有静态字段；
- **沙中之火 3 枚无数据源，维持不做**；
- 审计：**BUG-1、B2 已修；DEV-2、DEV-8 仍存在；DEV-3 核心（2 星首通）仍存在，completeTimes 覆盖 2 星已修**。
