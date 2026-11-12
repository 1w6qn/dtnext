# 勋章模板覆盖路线图（内容包 79.0.0 / 2026-11）

> 目的：给「勋章回算引擎还差哪些模板」一份可执行的盘点。数据来自内容包 `data/pkg/7b477ef3…` 的 `medal_table.MedalList`（1679 枚 / 175 个 `Template`）与真实官服存档 `D:/develop/DoctorateTs/data/user/databases/1.json`（`medal.medals` 已达成 1190 枚）。

## 1. 总体覆盖

| 项 | 数量 |
| --- | --- |
| 勋章总数 | 1679 |
| 不同 `Template` | 174 |
| 引擎已支持模板（`medal_progress.rs` match 分支） | **101**（第一百五十一 切片把 `CharmUnlock` / `GainCarAccessories` 移出「支持」：官服口径是活动期内新获取事件、本仓无事件源；此前 101 = 第一百四十七切片 +7 个 Sbv3 / 第一百四十五切片 +9 个 Sbv2）；另有「集齐章」独立通路 |
| 已支持模板覆盖的勋章 | **1530（91.1%）**（含集齐章 80；第一百五十一 切片 −3 枚：家具集齐口径修正不影响覆盖，`CharmUnlock` 1 枚 + `GainCarAccessories` 2 枚退出回算） |
| 未支持：有 `Template` 的勋章 | **149（73 个模板）**（精确 join 口径；旧 166/117 为早期估算，见 `activity-medal-implementation.md` §2.2） |
| `Template` 为空 = 集齐章 | **80（已支持，第一百二十一 切片）**：`PreMedalIdList` 非空，前置章全部达成时由「最后一张前置章点亮事件」结算 |


> 实施状态（第一百四十三切片）：成长静态族 3 模板 15 枚落地（`CharSkillCount` 7 / `CharEvolvePhase` 2 / `GainSixStarGroupPoint` 6），支持模板 77→80、覆盖 1471→**1486（88.5%）**、未支持 208→**193 枚 / 94 模板**；真实档 `mainSkillLvl>=7` 恰 134 与官服 `val=[[134,200]]` 吻合。
>
> 实施状态（第一百四十四切片）：集成战略静态族 5 模板 28 枚落地（`Rlv2PassNode` 4 / `Rlv2EndingCollect` 6 / `Rlv2CollectRelic` 6 / `Rlv2GetTeamReward` 6 / `Rlv2BpLevel` 6），支持模板 80→85、覆盖 1486→**1514（90.2%）**、未支持 193→**165 枚 / 89 模板**；只读 `rlv2.outer` 现存分区，零事件、零新增落盘。硬 oracle：rogue_1..4 的 `bp.reward` 键数 155/170/155/140 与按 `bp.point` 换算的等级逐枚相等。
>
> 实施状态（第一百四十五切片）：生息演算 Sbv2 静态族 9 模板 10 枚落地（`Sbv2UpgradeBase` / `Sbv2FinishQuest` / `Sbv2UnlockCook` / `Sbv2PlaceBuilding` / `Sbv2PassRiftLevel` / `Sbv2CatchAnimal` / `Sbv2UnlockTech` / `Sbv2SurviveDays` / `Sbv2KillBoss`），支持模板 85→94、覆盖 1514→**1524（90.8%）**、未支持 165→**155 枚 / 89→80 模板**；字段 oracle 来自参考存档 `D:/develop/ref/LocalArknights/user.json`（真实档 `sandboxPerm` 为空），`Sbv2BattleFinishWithChar` / `Sbv2PassRiftCount` 按无数据源跳过。
>
> 实施状态（第一百四十七切片）：生息演算 **Sbv3** 静态族 6 模板 6 枚落地（`Sbv3BaseUpgrade` / `Sbv3QuestFinish` / `Sbv3GainCookbook` / `Sbv3ClearDebris` / `Sbv3PassDungeon` / `Sbv3TechUnlock`），支持模板 94→100、覆盖 1524→**1530（91.1%）**、未支持 155→**149 枚 / 74 模板**；字段 oracle = 参考存档 `SANDBOX_V3.sandbox_2`（`base.level=12`、`debris` 43、`cookbook` 21、`tech.unlock` 57、`difficulty_0..5` 全 2 星、`quest.complete` 只有 questLine id）。`Sbv3BattleTaskCount` / `Sbv3ElectricScore` / `Sbv3DungeonKillEnemyType` 只有当前局字段，暂不做。
>
> 实施状态（第一百四十八切片）：沙盒勋章语义按官方存档修正（Sbv2 四处 + Sbv3 两处）+ 补 `Sbv3DeployBuilding`（+1 模板 1 枚），支持模板 100→**101**、覆盖 1530→**1531（91.2%）**、未支持 149→**148 枚 / 73 模板**；修正依据为 QA9 + 官方真实抓包 `1002.json` + 内容表（详见 `docs/audit/mission.md` 细节 25）。剩余 Sbv3 4 枚（3 模板）只能事件驱动。
> 实施状态（第一百五十六切片）：生息演算 **Sbv3 成就桥接** 2 模板 2 枚落地（`Sbv3BattleTaskCount` / `Sbv3ElectricScore`），支持模板 99→**101**、覆盖 1528→**1530（91.1%）**、未支持 151→**149 枚 / 73 模板**。只读 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`：`complete.achievement` 含成就 → 取内容表成就阈值（`achieve_3_26`=50 个关卡内任务 / `achieve_2_3`=4000 能源产能）作下界，否则取 `pending.achievement[id][0]`；无条目/0 进度不建档。桥接只服务导入档，自建进度仍需任务领奖事件（本仓无 sbv 路由）；同名成就在 V2 含义不同，不可跨版本解释（详见 `docs/audit/mission.md` 细节 27）。,> 实施状态（第一百五十一 切片）：官服真实存档对拍（971,634B / 1204 枚）发现 5 枚确定性误达成，修正三条口径——`BuildingGotFurnitureThemeCount` 改「集齐主题数」（官服 13 主题中集齐 4 个 == `[[4,5]]`/`[[4,10]]`）、`CharmUnlock` / `GainCarAccessories` 退出回算（官服持满清单却 `[[1,48]]`/`[[0,20]]`，口径是活动期内新获取事件）、`Sbv3BaseUpgrade` 去掉 `summary.baseLv` 回退（官服 `sandbox_2=null`/`summary.baseLv=1` 而 val `[[0,5]]`）。未支持 148 → **151 枚 / 75 模板**，支持模板 101 → 99。
> 实施状态（第一百三十四切片）：§3.1「需事件族」P1 的 10 个模板 18 枚已落地（4 个单场 Flag + 6 个累计模板，参数位与活动窗口门控见 `medal_progress.rs::activity_flag_done` / `activity_cumulative_gate`），活动 / 矢量突破族从 109 枚降到 91 枚；其中 3 枚（`ActivityCutTree` / `ActivityConfinementTotal` / `Act25SideSimpleEventAtLeast`）的活动关卡已从现内容包移除，只能静态核对。
>
> 实施状态（第一百三十二切片）：§3.1 可回算族里的 4 个活动模板（`ActivityUnlockSiracusaArea` / `ActivityLikeOperaComment` / `ActivityTechTreeActive` / `ActivityTreasureGain`）与相邻 `CharmUnlock` 已落地，真实档 5 枚零差异；`ActivityFinishCharCardTask` / `GainCarAccessories` 仍待口径裁决，`ActVecBreakV2PassStageBeforeTime` 缺首通时间戳。剩余未支持 113 模板 / 250 枚中，46 模板 / 81 枚无数据源（卡在未实现玩法路由），39 / 89 属 rlv2/sbv 待独立切片。

已达成样本数（真实存档）是「能否对拍」的强信号：某族有已达成样本，就有 oracle 可校准；全 0 则只能靠参考实现/官服 Lua 与字段语义推断。

## 2. 未支持模板按数据来源分组

| 分组 | 枚数 | 官服档已达成 | 主要模板（枚数） | 数据来源与可行性 |
| --- | --- | --- | --- | --- |
| 活动/沙盒/联机（`Act*` / `Activity*`） | 79 | 28 | `ActMultiV3StageStar` 6、`ActivityAutoChessPassGame` 5、`ActMultiV3GainTitle` 4 … | 第一百三十四切片已实现「需事件」P1 的 10 模板 18 枚（战报 `enemyStats`/`extraBattleInfo`/`totalHeal` + `dnExt` 累计键）；活动分区计数器：本仓 activity 端点只覆盖有限族，缺局内事件与活动计数器；需先建计数器再谈回算。第一百三十八切片实现 `ActVecBreakV2PassStageWithBuff` 1 枚（开战 `activatedBuff` 快照 + 首通 subset 判定）；`ActivityHoldTaichi` 经调研无法用现有战报实现（charStats 无地块/坐标，晦明之印是关卡 tile）。**第一百五十一 切片**按官服存档把 `CharmUnlock`（1 枚）与 `GainCarAccessories`（2 枚）退回未支持：官服口径是活动期内新获取事件，只读存档无法区分获得时间 |
| 肉鸽/沙盒（`Rlv2*` / `Sbv2*` / `Sbv3*`） | 44 | 25 | `Rlv2EndingWithModeGrade` 10、`Rlv2PassZone` 6、`Rlv2Recruit` 6 … | 第一百四十四切片实现 **5 个静态模板 28 枚**（只读 `rlv2.outer`：`stageCnt` 合计 / `endingCnt` NORMAL+MONTH_TEAM 并集 / `collect.relic` state==2 / `monthTeam.reward` 键数 / `bp.point` 经 milestones 阈值换算等级）；**第一百四十五切片实现 9 个 Sbv2 静态模板 10 枚**（只读 `sandboxPerm.template.SANDBOX_V2`，字段 oracle 来自参考存档 `LocalArknights/user.json`，跳过 `Sbv2BattleFinishWithChar` 无按干员战斗计数与 `Sbv2PassRiftCount` 无探索次数）。**第一百四十七/一百四十八切片实现 7 个 Sbv3 静态模板 7 枚**（`base.level` / questLine / `cookbook` / `debris` / `difficulty` / `tech.unlock` / `base.building` 装饰建筑；同轮按官方真实抓包修正 Sbv2 四处口径）。剩余 44 枚含 Sbv3 4 枚 3 模板（只有当前局字段），其余仍需 rlv2 局内路由先写分区 |
| `Template` 为空（集齐章） | 0 | 17 | — | **已完成（第一百二十一 切片）**：这 80 枚与内容包 `PreMedalIdList` 非空集合 1:1 重合（不是活动映射）；官方在前置章全部达成事件时结算（fts 与最后前置章 fts 逐秒相等，17/17），登录不回溯（`stage_complete_02` 至今 fts=-1） |
| 单场战斗统计（`PassStageWith*` / `PassStoryStageSome`） | 6 | 2 | `PassStageWithReedResidue` 3、`PassStageWithDeadInLess` 2、`PassStageWithoutBossShield` 1 | 第一百一十九切片已实现 **39/45 枚（14 模板）**；剩余 3 模板 6 枚跳过——参考实现是占位、无战报统计键 wire 证据（DeadInLess 真实档已达成 2 枚保持原状） |
| 危机合约 V1 残余（`Crisis*`） | 17 | 7 | `CrisisTempClearSome` 12 | 第一百二十切片实现 `CrisisStageScoreBeforeTime` 12（`permanent.point>=18` 且同步时刻 ≤ deadline）；**第一百三十七切片实现 `CrisisUseAssist` 12 + `CrisisV2UseAssist` 5**（危机 battleStart raw body 读 `assistFriend` → dnExt 计数器，V2 仅 3 星计数）；`CrisisTempClearSome` 12 经专轮调研判定无数据源（`docs/audit/mission.md` 细节 20），跳过。 |
| 复刻轮换 `RecalRuneStageScoreSome` | 0 | 0 | — | **已完成（第一百二十切片）**：读 `recalRune.seasons.<s>.stage.<st>.record`，参数 `[seasonId, stageId, threshold]`；官服档 0 样本，靠自造种子 + 正反例验证 |
| 角色/杂项 | 6 | 2 | `TotalCheckinCount` 3、`SimpleTokenCountMoreInManyStages` 1、`FullPotentialOverflow` 1、`PermUpgrade` 1 | `TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5 已在第一百一十七切片实现（见 `docs/audit/mission.md` 细节 8）；`TotalCheckinCount` 可回算（签到累计天数） |
| 其它 | 1 | 1 | `CampaignsDiamondLimit` 1 | 可按源石消费/活动钻石上限回算，样本已达成 |

## 3. 建议实现顺序（按「可对拍 + 不阻塞 + 枚数」）

1. ~~切片 W~~ **已完成（第一百一十七切片）**：`TotalSimpleTokenCount` 27 + `PassStageKilledTotal` 5 —— 目标位「首次写入冻结」规则 + 排除关清单 + WAL 记账。
2. ~~单场战斗统计 45 枚~~ **已完成（第一百一十九切片）**：39 枚 / 14 模板落地（真实档 26 枚零差异）；剩 3 模板 6 枚无 wire 证据，见 §2 行。
3. ~~危机 V1 分数/清图~~ **部分完成（第一百二十切片）**：`CrisisStageScoreBeforeTime` 12 枚已实现；`CrisisTempClearSome` 12 枚无源跳过（见 §2 行）。`*UseAssist` 12+5 枚需等战斗事件计数器。
4. ~~`RecalRuneStageScoreSome` 16 枚~~ **已完成（第一百二十切片）**。
5. **部分完成（第一百二十切片）**：`TotalCheckinCount` 3、`CampaignsDiamondLimit` 1 已实现；`FullPotentialOverflow` 1、`PermUpgrade` 1 无数据源，跳过。
6. **活动族（原 120 枚）/ rlv2-sbv 89 枚**：需事件族 18 枚已完成（第一百三十四切片），剩余等局内事件计数器与 rlv2 端点；~~空模板 80 枚~~ **已完成（第一百二十一 切片）**。
7. ~~`SimpleTokenCountMoreInManyStages` 1 枚~~ **已完成（第一百二十三切片）**：`extraBattleInfo` 键名含统计名求和 ≥ 阈值、`val=[]`。
8. **第一百二十三切片（medal 事件驱动/回算误点亮修正）**：`PassStageSome` 活动章改事件驱动（`activity_table.BasicInfo` 窗口内通关才累加）、`CharPotential` 满潜判据改 `potentialRank>=param[1]`、`JoinGameDays` 改 1-based UTC+8 日历日差、集齐章补 `pendingFinished` 事件通道；真实档首同步误点亮从 15 枚压到 0（`JoinGameDays` 时间驱动单列，dual-clock 验证）。`CrisisUseAssist`/`CrisisV2UseAssist` 17 枚仍阻塞（危机战斗走 `crisis.rs` 自有结算内核 + 外部 `data/crisis*` 赛季映射）。

9. ~~活动需事件族 10 模板 18 枚~~ **已完成（第一百三十四切片）**：4 个单场 Flag + 6 个累计（`ActivityKilledTotal`/`ActivityBattleHeal`/`ActivityCutTree`/`ActivityConfinementTotal`/`Act25SideSimpleEventAtLeast`/`ActVecBreakV2SimpleEventAtLeast`），活动/矢量突破族 109 → 91 枚；未支持 250 → **232 枚 / 103 模板**。

10. ~~活动/沙盒 P2 三模板 6 枚~~ **已完成（第一百三十五切片）**：`ActivityFinishCharCardTask`（ring.state==3 计数）、`GainCarAccessories`（清单与 `car.accessories` 求交）、`ActVecBreakV2PassStageBeforeTime`（清单关数 + 截止时间门控）；活动族 91 → 83 枚，未支持 232 → **226 枚 / 100 模板**。剩余 P2：`ActivityHoldTaichi`、`ActVecBreakV2PassStageWithBuff`（调研中）。**后续修正**：第一百五十一 切片按官服存档把 `GainCarAccessories` 退回不回算（拥有量 ≠ 活动期内获取数）。
11. ~~危机合约 `*UseAssist` 17 枚~~ **已完成（第一百三十七切片）**：危机 battleStart 从 raw body 读 `assistFriend`（契约未声明该继承字段），V1 pending 即可计数、V2 仅 3 星计数，dnExt 计数器按 `模板|赛季` 分桶；真实档 17 枚零差异。`CrisisTempClearSome` 12 枚同轮专调判定「无数据源、不做」。
12. ~~`ActVecBreakV2PassStageWithBuff` 1 枚~~ **已完成（第一百三十八切片）**：`offense_start` 快照 `activatedBuff ∩ BattleBuffDict` 写 dnExt，首次 3 星落逐关快照，勋章引擎逐关判 subset；`ActivityHoldTaichi` 判定「不可用现有战报实现」（无坐标/地块），保持跳过。

13. ~~成长静态族 3 模板 15 枚~~ **已完成（第一百四十三切片）**：`CharSkillCount` 7（数技能等级 ≥7 的干员）、`CharEvolvePhase` 2（按 charId 判精英 2）、`GainSixStarGroupPoint` 6（读 `dungeon.sixStar.groups.<group>.point`）；纯回算、零事件，真实档 134 人锚点对拍。下一批见 `docs/research/medal-batch3-feasibility.md`：rlv2 静态族 28 枚（需先实现 rlv2 端点）、沙盒族需补 `sandboxPerm`。

14. ~~rlv2 静态族 5 模板 28 枚~~ **已完成（第一百四十四切片）**：`Rlv2PassNode`/`Rlv2EndingCollect`/`Rlv2CollectRelic`/`Rlv2GetTeamReward`/`Rlv2BpLevel`；只读 `rlv2.outer` 现存分区、零事件，`bp.point` 按内容表 milestones tokenNum 阈值换算等级（官服 `bp.reward` 键数 155/170/155/140 逐枚校验）；真实档 20 枚已达成冻结、rogue_5/6 八枚不建。剩余 rlv2 族 61 枚需先实现局内路由。

15. ~~生息演算 Sbv2 静态族 9 模板 10 枚~~ **已完成（第一百四十五切片）**：`Sbv2UpgradeBase`（`base.baseLv`）/ `Sbv2FinishQuest`（`quest.complete` 精确匹配）/ `Sbv2UnlockCook`（`cook.book`）/ `Sbv2PlaceBuilding`（`node.building`）/ `Sbv2PassRiftLevel`（`difficultyLvMax` 值 >= 参数难度）/ `Sbv2CatchAnimal`（`build.animal` 已捕获库存）/ `Sbv2UnlockTech`（`tech.unlock`）/ `Sbv2SurviveDays`（`main.game.day` + `status.isChallenge`）/ `Sbv2KillBoss`（`base.bossKill`）；字段 oracle 来自参考存档 `D:/develop/ref/LocalArknights/user.json` 与 `OpenBachelorS/data/sandbox_tmpl.json`。`Sbv2BattleFinishWithChar` / `Sbv2PassRiftCount` 判定无数据源跳过。下一批 = Sbv3 10 枚（`sandboxPerm.template.SANDBOX_3`，参考存档有 `sandbox_2` 样本）。

16. ~~生息演算 Sbv3 静态族 7 模板 7 枚~~ **已完成（第一百四十七/一百四十八切片）**：`Sbv3BaseUpgrade`（`base.level`，缺失回退 `summary.baseLv`）/ `Sbv3QuestFinish`（`quest.complete` 存 questLine id，任务 id 去末段映射，兼容 `pending`）/ `Sbv3GainCookbook`（`inventory.cookbook`）/ `Sbv3ClearDebris`（`base.debris`）/ `Sbv3PassDungeon`（`dungeon.difficulty.difficulty_<n>` 且 state>=2）/ `Sbv3TechUnlock`（`tech.unlock`）/ `Sbv3DeployBuilding`（`base.building` 装饰建筑，itemId 前缀约定）；跳过 `Sbv3BattleTaskCount`/`Sbv3ElectricScore`/`Sbv3DungeonKillEnemyType` 共 4 枚（只有当前局字段，需事件驱动）。同轮按 QA9 + 官方真实抓包修正 Sbv2 四处口径，见 `docs/audit/mission.md` 细节 25。

## 4. 复核命令（可重跑）

内容包模板分布用临时 example 读取（用完删除）：

- `pkg.keys("medal_table", "MedalList")` → 逐键 `pkg.record(...).str("Template")` 计数（1679 枚 / 175 模板）。
- 官服档已达成：`medals.map { id => entry.fts > 0 }` 与模板表 join。

## 5. 已知不确定性

- 引擎 match 分支里的模板名以内容包字符串为准；`CharSkillCount`/`CharEvolvePhase` 等同时出现在支持列表与「char/misc」中，以代码分支实际语义为准。
- ~~`<none>` 80 枚没有模板字段但官服档有 17 枚已达成~~ → 第一百二十一 切片已解：它们是「集齐章」，由 `PreMedalIdList` + 前置达成事件驱动（证据见 `docs/research/activity-medal-spec.md`）。
- `Sbv3DeployBuilding` 按 itemId 前缀 `<主题>_building_base_decoration` 判定（内容表 `baseTrapData.trapType==5` 是权威口径，但本仓数据层读不到嵌套字典）；换内容包命名若变化需重核。
- 未支持模板的 `unlockParam` 聚类未逐条分析，目标值推导必须先做（切片 W 只覆盖累计型两族）。