# 勋章模板覆盖路线图（内容包 79.0.0 / 2026-11）

> 目的：给「勋章回算引擎还差哪些模板」一份可执行的盘点。数据来自内容包 `data/pkg/7b477ef3…` 的 `medal_table.MedalList`（1679 枚 / 175 个 `Template`）与真实官服存档 `D:/develop/DoctorateTs/data/user/databases/1.json`（`medal.medals` 已达成 1190 枚）。

## 1. 总体覆盖

| 项 | 数量 |
| --- | --- |
| 勋章总数 | 1679 |
| 不同 `Template` | 175 |
| 引擎已支持模板（`medal_progress.rs` match 分支） | 37（第一百一十七切片 +2） |
| 已支持模板覆盖的勋章 | **1281（76.3%）** |
| 未支持：有 `Template` 的勋章 | 318（136 个模板） |
| 未支持：`Template` 为空的勋章 | **80**（`medal_activity_*_01` 一类活动纪念章） |

已达成样本数（真实存档）是「能否对拍」的强信号：某族有已达成样本，就有 oracle 可校准；全 0 则只能靠参考实现/官服 Lua 与字段语义推断。

## 2. 未支持模板按数据来源分组

| 分组 | 枚数 | 官服档已达成 | 主要模板（枚数） | 数据来源与可行性 |
| --- | --- | --- | --- | --- |
| 活动/沙盒/联机（`Act*` / `Activity*`） | 120 | 40 | `ActMultiV3StageStar` 6、`GainSixStarGroupPoint` 6、`ActivityAutoChessPassGame` 5、`ActMultiV3GainTitle` 4 … | 活动分区计数器：本仓 activity 端点只覆盖有限族，缺局内事件与活动计数器；需先建计数器再谈回算 |
| 肉鸽/沙盒（`Rlv2*` / `Sbv2*` / `Sbv3*`） | 89 | 53 | `Rlv2EndingWithModeGrade` 10、`Rlv2EndingCollect` 6、`Rlv2PassZone` 6、`Rlv2Recruit` 6 … | **阻塞**：rlv2（37 端）/roguelike 端点未实现，存档里没有本仓写入的分区；先用官服档对拍收益低（本仓玩家不会有进度） |
| `Template` 为空（活动纪念章） | 80 | 17 | `medal_activity_12side_01` 等 | 无模板 ⇒ 官方是「活动达成即发」：由活动结算/领奖事件点亮，`val=[]` 只有 `fts`；需要活动→勋章映射规则（目前未找到表内字段） |
| 单场战斗统计（`PassStageWith*` / `PassStoryStageSome`） | 45 | 26 | `PassStageWithBossRush` 6、`PassStageWithTrapSurvived` 5、`PassStageWithCutTree` 4、`PassStageWithActiveLess` 4 … | **可做**：与第一百一十一（89 枚）同源，扩展 `BattleMedalStats`（boss 护盾/trap 存活/部署数/词条/塔/达标差分等） |
| 危机合约 V1 残余（`Crisis*`） | 41 | 7 | `CrisisStageScoreBeforeTime` 12、`CrisisTempClearSome` 12、`CrisisUseAssist` 12、`CrisisV2UseAssist` 5 | **可做一部分**：分数类可从 `crisis` 分区回算（season/level/score/deadline 参数齐全）；`*UseAssist` 需战斗助战标记（属事件计数器） |
| 复刻轮换 `RecalRuneStageScoreSome` | 16 | 0 | 同族 16 枚 | **可做**：`recalRune` 端点已实现，参数 `season|level|score`，参照 `CrisisStageScoreSome` 语义；官服档 0 样本 ⇒ 需自造种子验证 |
| 角色/杂项 | 6 | 2 | `TotalCheckinCount` 3、`SimpleTokenCountMoreInManyStages` 1、`FullPotentialOverflow` 1、`PermUpgrade` 1 | `TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5 已在第一百一十七切片实现（见 `docs/audit/mission.md` 细节 8）；`TotalCheckinCount` 可回算（签到累计天数） |
| 其它 | 1 | 1 | `CampaignsDiamondLimit` 1 | 可按源石消费/活动钻石上限回算，样本已达成 |

## 3. 建议实现顺序（按「可对拍 + 不阻塞 + 枚数」）

1. ~~切片 W~~ **已完成（第一百一十七切片）**：`TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5 —— 目标位「首次写入冻结」规则 + 排除关清单 + WAL 记账。
2. **下一优先：单场战斗统计 45 枚**。`BattleMedalStats` 已有 `enemyStats` / `extraBattleInfo` / `completeState` / `stageId` 的解析与 89 枚的实现范式，扩字段成本低；26 枚有官服样本可对拍。
3. **危机 V1 分数/清图 24 枚**（`CrisisStageScoreBeforeTime` 12 + `CrisisTempClearSome` 12）：`crisis` 分区已有，`CrisisStageScoreSome` 已建范式；`*UseAssist` 12+5 枚需等战斗事件计数器。
4. **`RecalRuneStageScoreSome` 16 枚**：`recalRune` 端点已实现，语义可参照危机分数组；官服无样本，全靠自造种子。
5. `TotalCheckinCount` 3 + `CampaignsDiamondLimit` 1 + `FullPotentialOverflow` 1 等杂项，可顺手做。
6. **活动 120 枚 / 空模板 80 枚 / rlv2-sbv 89 枚**：等待活动计数器、rlv2 端点或活动→勋章映射证据，暂不计入「可回算」范畴。

## 4. 复核命令（可重跑）

内容包模板分布用临时 example 读取（用完删除）：

- `pkg.keys("medal_table", "MedalList")` → 逐键 `pkg.record(...).str("Template")` 计数（1679 枚 / 175 模板）。
- 官服档已达成：`medals.map { id => entry.fts > 0 }` 与模板表 join。

## 5. 已知不确定性

- 引擎 match 分支里的模板名以内容包字符串为准；`CharSkillCount`/`CharEvolvePhase` 等同时出现在支持列表与「char/misc」中，以代码分支实际语义为准。
- `<none>` 80 枚没有模板字段，但官服档有 17 枚已达成 ⇒ 官方存在发放入口，只是不在 `medal_table` 的模板机制里；不要用「空模板 = 永不达成」处理。
- 未支持模板的 `unlockParam` 聚类未逐条分析，目标值推导必须先做（切片 W 只覆盖累计型两族）。