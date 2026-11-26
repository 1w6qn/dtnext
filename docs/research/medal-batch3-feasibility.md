# 勋章第三批可落地可行性（208 枚 / 97 模板）

> 任务：round132 / task-67（lead m02742）。只读调研，未改产品代码、未 git 提交。
> 代码基线：HEAD 72f2f3b（slices 137–139 已提交）。内容包：`data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793`。
> 真实档：`D:/develop/DoctorateTs/data/user/databases/1.json`（52 个顶层分区，导入官服档）。
> 2026-11-26 已实现 `Act1ArcadeCollectAllBadge`。下文保留当时对桩端点的调查，现行依据见[设计约束](../design.md#9-规则层)。

> **实施状态（第一百四十五切片）**：§「下一批候选排序」第 ③ 项沙盒族的 Sbv2 子集已落地——9 模板 10 枚（`Sbv2UpgradeBase` / `Sbv2FinishQuest` / `Sbv2UnlockCook` / `Sbv2PlaceBuilding` / `Sbv2PassRiftLevel` / `Sbv2CatchAnimal` / `Sbv2UnlockTech` / `Sbv2SurviveDays` / `Sbv2KillBoss`），只读 `sandboxPerm.template.SANDBOX_V2`；引擎支持模板 85→94、覆盖 1514→**1524（90.8%）**、未支持 165→**155 枚 / 80 模板**。字段 oracle 来自 `D:/develop/ref/LocalArknights/user.json`（真实档该分区为空）。`Sbv2BattleFinishWithChar`（无按干员战斗计数）与 `Sbv2PassRiftCount`（riftInfo 无探索次数）按无数据源跳过。

> **实施状态（第一百四十四切片）**：§「下一批候选排序」第 ② 项的静态子集已落地——集成战略静态族 5 模板 28 枚（`Rlv2PassNode` 4 / `Rlv2EndingCollect` 6 / `Rlv2CollectRelic` 6 / `Rlv2GetTeamReward` 6 / `Rlv2BpLevel` 6），只读 `rlv2.outer` 现存分区、零事件；引擎支持模板 80→85、覆盖 1486→**1514（90.2%）**、未支持 193→**165 枚 / 89 模板**。硬 oracle：rogue_1..4 的 `bp.reward` 键数 155/170/155/140 与按 `bp.point` 经 `roguelike_topic_table.Milestones[].tokenNum` 换算的等级逐枚相等。该族余下 61 枚（`Rlv2PassZone`/`Rlv2Recruit`/`Rlv2EndingWithModeGrade` 等）仍需 rlv2 局内路由先把分区写出来。

> **实施状态（第一百四十三切片）**：本文档 §「下一批候选排序」第 ① 项已落地——成长静态族 3 模板 15 枚（`CharSkillCount` 7 / `CharEvolvePhase` 2 / `GainSixStarGroupPoint` 6），引擎支持模板 77→80、覆盖 1453→1486（88.5%）、未支持 208→193 枚 / 94 模板；真实档 `mainSkillLvl>=7` 恰 134 与官服 `medal_growth_skill_06` 的 `val=[[134,200]]` 精确吻合。剩余候选保持本文档排序（rlv2 静态族 28 枚、沙盒族需补 `sandboxPerm`、活动路由族不做）。

## 1. 摘要

### 1.1 口径与数字

- 内容包 `medal_table.medalList`：**1679 枚**勋章；**174 个非空 Template** + **80 枚空 Template**（集齐章，已支持）。
- 「引擎已支持」判据：模板名以字符串常量出现在 `crates/dtnext-rules/src/medal_progress.rs`（slice138 时点，模板常量 + match 分支）。
- 据此复算：**已支持 77 模板；未支持 97 模板 / 208 枚 / 真实档已达成 90 枚**（达成 = `medal.medals[id].fts > 0`）。
- 逐模板数据见 `tmp/mb3/medals.tsv`（RAW：id/template/params/preLen/rewardLen）、`tmp/mb3/unsupported.json`（n/ach/paramVariants/samples）、`tmp/mb3/meta.json`（getMethod）。

### 1.2 可实现性分档（本报告结论）

| 档 | 定义 | 模板 | 枚数 | 真实档已达成 |
|---|---|---|---|---|
| A 可直接做 | 数据已在存档（或内容包），纯静态回算，不需要新路由/新落盘 | 8 | 43 | 25 |
| B 需补落盘件 | 有官服存档结构/参考实现，但本仓未解析或未写入；真实档对应分区为空 | 23 | 26 | 12 |
| C 需先实现路由 | 依赖未实现的活动/玩法路由或事件累计，存档分区为空或无写入方 | 58 | 113 | 45 |
| D 不做 | 无数据源 / 参考实现占位 / 已否证 | 8 | 26 | 8 |

### 1.3 结论 TOP5

1. **成长静态族（A，3 模板 / 15 枚）**：`CharSkillCount`（7 枚）+ `CharEvolvePhase`（2 枚）+ `GainSixStarGroupPoint`（6 枚，真实档无 `dungeon.sixStar` 分区，只能构造断言）。成本 S；真实档 `CharSkillCount` 回算值 **134 与官服 val [[134,200]] 完全一致**，可直接对拍。**推荐为下一批首选切片**。
2. **集成战略静态族（A，5 模板 / 28 枚）**：`Rlv2BpLevel`、`Rlv2CollectRelic`、`Rlv2EndingCollect`、`Rlv2GetTeamReward`、`Rlv2PassNode`。20 枚真实档已达成（会冻结），8 枚属 rogue_5/6（存档无数据 ⇒ 不建条目），**真实档零差异可强断言**；成本 M，为后续 rlv2 玩法切片铺路。
3. **沙盒族（B，23 模板 / 26 枚）**：Sbv2 11 模板 / 12 枚 + Sbv3 10 模板 / 10 枚 + 沙中之火 2 模板 / 3 枚。9+3 枚已达成；但本仓完全没有 sandboxPerm 解析/写档，真实档 `sandboxPerm.template.SANDBOX_V2` 为空 ⇒ **只能随 sbv 玩法切片一起做**。
4. **活动路由族（C，58 模板 / 113 枚）**：`/activity` 契约只实现了 13 条（arcade/football/vecBreakV2/签到），其余活动模块（autoChess、multiV3、enemyDuel、arkhub、42d0、55side、38d1…）无路由、活动存档键几乎全空 ⇒ 本批不可落地（已达成者冻结，不阻塞）。
5. **不做族（D，8 模板 / 26 枚）**：`CrisisTempClearSome` 12（docs/audit/mission.md 细节 20 已结论不做）、`Rlv2UnlockBand` 3（band 占位数据会误点亮）、`Act1FootballScores` 2、`Act1ArcadeCollectAllBadge` 2、三个特殊通关条件模板 6、`ActivityHoldTaichi` 1。

### 1.4 对 lead 关注点的直接回答

- **桩端点 `/activity/arcade/*`、`/activity/football/*`**：相关未支持模板分别只有 `Act1ArcadeCollectAllBadge`（2 枚 / 1 已达成）与 `Act1FootballScores`（2 枚 / 0 已达成）。两者都缺落盘件或 wire 证据（详见 §4），**升级桩本身点不亮勋章**。
- **`/activity/getChainLogIn*`、`/activity/getOpenServerCheckInReward`**：已实现（rules `open_server.rs`，WAL op122–124），且对应 `TotalCheckinCount` 等签到类模板**已支持**；未支持 97 模板中没有签到/登录依赖 ⇒ **新增收益 0**。
- **`/activity/vecBreakV2/*`**：6 条路由已实现，6 个 vecBreak 勋章模板（含 slice138 的 `ActVecBreakV2PassStageWithBuff`）均已支持 ⇒ **新增收益 0**。
- **只读存档分区（siracusaMap / deepSea / car / charm / tshop / backflow / event）**：这些分区对应的勋章模板均已支持；剩余未支持活动模板依赖的活动键为空或无对应字段 ⇒ **可直接挖掘的枚数 0**（详见 §5）。唯一例外是 `dungeon.sixStar`（`GainSixStarGroupPoint` 6 枚，A 类，结构已由内容包表与参考实现证实，真实档无该分区故只能构造断言）。

### 1.5 设计前提（为什么新增静态回算对真实档安全）

- `refresh_medals` 对 `fts > 0` 的勋章直接 `continue`（`crates/dtnext-rules/src/medal_progress.rs:2106-2109`），**已达成勋章 val 冻结**（官服真实值如 66/30 不会被回算覆盖）。
- 存档无条目且回算 `progress < target` 时跳过、不建条目（`medal_progress.rs:2148-2152`），因此 `rogue_5/6` 的空数据不会凭空造出进度条目。
- 等价地：静态回算分支只可能「点亮真实档本应点亮但缺条目」的章，已达成章零差异。

## 2. 逐模板清单（97 模板 / 208 枚）

> 判定见 §1.2；「A 可直接做」的 8 模板在 §3 展开候选与断言；B/C 仅为工作量与依赖判断，不代表建议本批实施。

### 2.1 集成战略 Rlv2（18 模板 / 66 枚 / 已达成 44）

| 模板 | 枚数/已达成 | 条件摘要（getMethod） | 数据来源 | 判定 | 预估改动面 |
|---|---|---|---|---|---|
| Rlv2EndingWithModeGrade | 10/6 | 在集成战略：沉沦者的黑流树海主题中通过保密等级·4 | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2BpLevel | 6/4 | 在集成战略：沉沦者的黑流树海主题的源流堆栈中解锁至65级 | rlv2.outer.<theme>.bp.point + roguelike_topic_table.details.<theme>.milestones[].tokenNum/level | A 可直接做 | medal_progress.rs:1353 邻接增 Ctx rlv2 快照 + 分支 ~180 行 |
| Rlv2CollectRelic | 6/4 | 在集成战略：沉沦者的黑流树海主题中的拟造物质编目已持有100个收藏品 | rlv2.outer.<theme>.collect.relic（state==2 计数） | A 可直接做 | medal_progress.rs:1353 邻接增 Ctx rlv2 快照 + 分支 ~180 行 |
| Rlv2EndingCollect | 6/4 | 在集成战略：沉沦者的黑流树海主题中达成2种结局（常规行动或实践者列表下） | rlv2.outer.<theme>.record.endingCnt（常规/实践者列表去重） | A 可直接做 | medal_progress.rs:1353 邻接增 Ctx rlv2 快照 + 分支 ~180 行 |
| Rlv2GetTeamReward | 6/4 | 在集成战略：沉沦者的黑流树海主题中以不同实践者列表获得3次委托报酬 | rlv2.outer.<theme>.monthTeam.reward（键数） | A 可直接做 | medal_progress.rs:1353 邻接增 Ctx rlv2 快照 + 分支 ~180 行 |
| Rlv2PassZone | 6/4 | 在集成战略：沉沦者的黑流树海主题中通过血色空脉区域20次（常规行动或实践者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2Recruit | 6/4 | 在集成战略：沉沦者的黑流树海主题中招募或应急雇佣干员40次（常规行动或实践者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2FinishBattleWithSpecChar | 4/4 | 在集成战略：萨卡兹的无终奇语主题中携带干员锡人战斗胜利10次（常规行动或讲述者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2PassNode | 4/4 | 在集成战略：萨卡兹的无终奇语主题中通过200个节点（常规行动或讲述者列表下） | rlv2.outer.<theme>.record.stageCnt（合计） | A 可直接做 | medal_progress.rs:1353 邻接增 Ctx rlv2 快照 + 分支 ~180 行 |
| Rlv2UnlockBand | 3/3 | 在集成战略：探索者的银凇止境主题中解锁4个分队 | rlv2.outer.<theme>.collect.band（state=1 但 rogue_5/6 占位数据可疑） | D 不做 | 不实现（0 行） |
| Rlv2PassNodeStrict | 2/0 | 在集成战略：沉沦者的黑流树海主题中探索200个非林间空地节点（常规行动或实践者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2CompleteNodeMission | 1/1 | 在集成战略：水月与深蓝之树主题中完成30次地区委托 | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2CopperDraw | 1/0 | 在集成战略：岁的界园志异主题中完成60次投钱 | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2GainCapsule | 1/1 | 在集成战略：傀影与猩红孤钻主题中累积获得50次剧目（常规行动或月度小队下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2KillWeather | 1/0 | 在集成战略：沉沦者的黑流树海主题中消除10个实托邦（常规行动或实践者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2MoveByScrap | 1/0 | 在集成战略：沉沦者的黑流树海主题中装载加工品进行60次移动（常规行动或实践者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2SpecialZoneEnter | 1/0 | 在集成战略：岁的界园志异主题中进入10次岁兽残识（常规行动或游览者列表下） | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Rlv2TotemResonance | 1/1 | 在集成战略：探索者的银凇止境主题中宣告密文板时触发30次协语 | rlv2.outer.<theme>（字段不足）+ rlv2 路由事件（本仓未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |

### 2.2 生息演算 Sbv2/Sbv3（21 模板 / 23 枚 / 已达成 9）

| 模板 | 枚数/已达成 | 条件摘要（getMethod） | 数据来源 | 判定 | 预估改动面 |
|---|---|---|---|---|---|
| Sbv2KillBoss | 2/2 | 在生息演算：沙洲遗闻中，使3个无主地区块生命值归零（陌域区块不计入） | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3DungeonKillEnemyType | 2/0 | 在生息演算：重启锚点中，在难度0以上的待开发区里累计击败3个领袖敌人 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2BattleFinishWithChar | 1/0 | 在生息演算：沙洲遗闻中，携带干员红隼战斗10次 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2CatchAnimal | 1/1 | 在生息演算：沙洲遗闻中，捕捉一只“钳钳生风” | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2FinishQuest | 1/1 | 在生息演算：沙洲遗闻中，完成全部主线剧情 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2PassRiftCount | 1/1 | 在生息演算：沙洲遗闻中，完成3次陌域探索 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2PassRiftLevel | 1/0 | 在生息演算：沙洲遗闻中，完成一次难度等级3的百变陌域探索 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2PlaceBuilding | 1/1 | 在生息演算：沙洲遗闻中，摆放作战中心 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2SurviveDays | 1/0 | 在生息演算：沙洲遗闻中，在单局“险途”测试演算中生存6日 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2UnlockCook | 1/1 | 在生息演算：沙洲遗闻中，解锁20个食品调和配方 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2UnlockTech | 1/1 | 在生息演算：沙洲遗闻中，点亮54个技术脉络节点 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv2UpgradeBase | 1/1 | 在生息演算：沙洲遗闻中，将驻扎地等级提升至2级 | sandboxPerm.template.SANDBOX_V2（本仓未解析；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3BaseUpgrade | 1/0 | 在生息演算：重启锚点中，将罗德岛新基地等级提升至5级 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3BattleTaskCount | 1/0 | 在生息演算：重启锚点中，累计完成20个任务 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3ClearDebris | 1/0 | 在生息演算：重启锚点中，在新基地中累计清理43个地块 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3DeployBuilding | 1/0 | 在生息演算：重启锚点中，部署3个不同的装饰类建筑 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3ElectricScore | 1/0 | 在生息演算：重启锚点中，能源产能达到3000 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3GainCookbook | 1/0 | 在生息演算：重启锚点中，解锁10个食谱 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3PassDungeon | 1/0 | 在生息演算：重启锚点中，累计建设3次待开发区 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3QuestFinish | 1/0 | 在生息演算：重启锚点中，完成全部主线剧情 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| Sbv3TechUnlock | 1/0 | 在生息演算：重启锚点中，点亮30个统筹系统节点 | sandboxPerm.template.SANDBOX_3（本仓未解析；真实档无） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |

### 2.3 活动前缀 Act*（25 模板 / 48 枚 / 已达成 15）

| 模板 | 枚数/已达成 | 条件摘要（getMethod） | 数据来源 | 判定 | 预估改动面 |
|---|---|---|---|---|---|
| ActMultiV3StageStar | 6/0 | 促融共竞#2活动期间，以3枚嘉奖印章完成3次[常规项目·初级赛] | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3GainTitle | 4/0 | 促融共竞#2活动期间，累计获得20个称号 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiplayVerify2PassStageWithScore | 3/3 | 促融共竞活动期间，在常规项目初级赛中，任一比赛表现评级达到3枚嘉奖印章 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act1ArcadeCollectAllBadge | 2/1 | 视相博物馆：演化活动期间，解锁秘籍打印卡中的全部名人堂珐琅 | activity.ARCADE[act].badge（无写入方；真实档 ARCADE={}） | D 不做 | 不实现（0 行） |
| Act1FootballScores | 2/0 | 阵地足球锦标活动期间，累计5关的净胜球数达到3（不包含教学关） | 活动得分（契约无字段；参考实现占位盲 +1） | D 不做 | 不实现（0 行） |
| Act1HalfidleUpgradeChar | 2/0 | 次生预案活动期间，使战备中的8名干员达到2级精英职称 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act25SideFinInvestigation | 2/2 | 完成[专项调查]中任意两个区域的调查，并领取奖励 | siracusaMap（仅 area 解锁位，无调查记录字段） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act29SideSyncthesizeMelody | 2/2 | 在[循心觅迹]中累计解锁10种不同的情绪映相 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act35SideFinishCarving | 2/2 | 完成通关[宝石铭刻]课程2次 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act38SideCompletePuzzle | 2/2 | 完成[烟花筹委会]委托2次 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act42D0FinishChallenge | 2/0 | 纷争演绎活动期间，完成创伤干预内3个作战 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act42D0UnlockArea | 2/2 | 纷争演绎活动期间，解锁拟构战场中的S区：战场核心 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act42sideUnlockGunCnt | 2/0 | 完成[制铳师之夜]中任意2名角色的全部订单并领取奖励 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act55sideNewspaperScore | 2/0 | 战时新闻委员会中的《求真报》销量达到4000 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3CommitAlbum | 2/0 | 促融共竞#2活动期间，提交2套照片 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3TotalStar | 2/0 | 促融共竞#2活动期间，[常规项目]累计获得50枚嘉奖印章 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act29SideInvestigateDailyNPC | 1/0 | 崔林特尔梅之金活动期间，在[循心觅迹]中累计完成10个例行查访 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act42D0UseAssistPassStage | 1/0 | 纷争演绎活动期间，使用助战完成任意关卡不小于5次 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act46sidePassMonopolyStage | 1/0 | 在[喀兰贸易技术研发部]中，累计通关8次可重建区域 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| Act55sideCompleteAllNewspaper | 1/0 | 完成战时新闻委员会中所有报纸的组版发布 | activity 对应活动键（空）+ 活动路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiplayVerify2StageTotalScore | 1/1 | 促融共竞活动期间，常规项目总嘉奖印章达到21枚 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3CompleteSimpleEvent | 1/0 | 促融共竞#2活动期间，在障碍漂航中通关时漂流艇上有2个物资浮板 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3DefenceWave | 1/0 | 促融共竞#1活动期间，在堡垒守御中，累计抵御20个波次 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3FootballGoal | 1/0 | 促融共竞#1活动期间，在阵地足球中，进球总数量达到20个 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActMultiV3StageDefenceDamage | 1/0 | 促融共竞#2活动期间，在堡垒守御中与2个不同的试炼丰碑发生过战斗 | activity.MULTIPLAY_VERIFY2（空）+ 多玩法路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |

### 2.4 活动前缀 Activity*（22 模板 / 34 枚 / 已达成 11）

| 模板 | 枚数/已达成 | 条件摘要（getMethod） | 数据来源 | 判定 | 预估改动面 |
|---|---|---|---|---|---|
| ActivityAutoChessPassGame | 5/2 | 卫戍协议:盟约下半期活动期间，通关1次[险境模拟] | activity.AUTOCHESS_VERIFY1（空）+ 自走棋路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityEnemyDuelRank | 3/0 | 争锋频道：绿藤城活动期间，在任意模式中获得1次前三名 | 争锋频道活动数据（activity 无对应键）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityMilestonePoint | 3/2 | 在[相谈室·御影]中，获取87500个“宝物袋” | 相谈室·御影活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAutoChessBandBadgeCount | 2/0 | 卫戍协议:盟约活动期间，累计1个策略在任意模拟下通关3次（不包含入门协议） | activity.AUTOCHESS_VERIFY1（空）+ 自走棋路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAutoChessPassWithBandAccumulative | 2/0 | 卫戍协议:盟约下半期活动期间，以5种不同的策略通关过任意模拟（不包含入门协议） | activity.AUTOCHESS_VERIFY1（空）+ 自走棋路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityReachPrestigeLevel | 2/0 | 长夜临光活动期间，三大阵营中的任意阵营的声望到达[尊敬] | 长夜临光活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivitySandboxCreateItem | 2/2 | 生息演算：沙中之火活动期间，累计制作60个食品 | sandboxPerm.template.SANDBOX（沙中之火；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |
| ActivityAct38d1DimScoreSome | 1/0 | 在尖灭测试作战中，圣所判定的六项分数历史最高分均达到100分 | activity 38d1 活动数据（空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAct38d1DimScoreTotal | 1/0 | 在尖灭测试作战中，圣所判定的最高评分总分达到600分 | activity 38d1 活动数据（空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAct38d1UnlockNodeSome | 1/0 | 在尖灭测试作战中，激活全部三个测试地块 | activity 38d1 活动数据（空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAct38d1UseAssist | 1/0 | 在尖灭测试作战中，使用助战并通关任意测试不小于5次 | activity 38d1 活动数据（空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityArkhubAlterCollect | 1/0 | 收录10种不同的奇象生物数据，并且至少收录1只亚种版本奇象生物数据 | arkhub 活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityArkhubCreatureCollect | 1/0 | 收录10种不同的奇象生物数据 | arkhub 活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityArkhubPixelCollect | 1/0 | 从任意途径收集到4幅画像 | arkhub 活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAutoChessCharChessUpgrade | 1/0 | 卫戍协议活动期间，累计晋级50次干员 | activity.AUTOCHESS_VERIFY1（空）+ 自走棋路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityAutoChessPassWithBondAccumulative | 1/0 | 卫戍协议:盟约下半期活动期间，累计使用过8种不同的盟约通关过任意模拟 | activity.AUTOCHESS_VERIFY1（空）+ 自走棋路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityCasimirReadNews | 1/1 | 阅读玛莉娅·临光活动中的15条新闻 | activity 对应活动键（空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityCharmRecycleReward | 1/1 | 多索雷斯假日活动期间，在回收柜台中获得5次埃内斯托的礼物 | charm 分区（仅有 charms/squad，无回收记录）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityCostAgenda | 1/0 | 长夜临光活动期间，在[博士的办公桌]中累计消耗20次议程提案完成每日事务 | 长夜临光活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivityHoldTaichi | 1/1 | 活动期间，累计在晦明之印部署150次我方单位 | 无坐标/地块数据（历史调研已判不可实现） | D 不做 | 不实现（0 行） |
| ActivityMilestoneReward | 1/1 | 多索雷斯假日活动期间，收集[荣誉陈列区]中全部的照片 | 多索雷斯活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| ActivitySandboxAchieveEnding | 1/1 | 生息演算：沙中之火活动期间，累计达成1次胜利结局 | sandboxPerm.template.SANDBOX（沙中之火；真实档为空） | B 需补落盘件 | 需先补 sandboxPerm 解析/写档（rules+shard ≥300 行） |

### 2.5 其它（11 模板 / 37 枚 / 已达成 11）

| 模板 | 枚数/已达成 | 条件摘要（getMethod） | 数据来源 | 判定 | 预估改动面 |
|---|---|---|---|---|---|
| CrisisTempClearSome | 12/0 | 在起源行动中，完成全部轮替挑战任务（包括每日合约挑战与每日危机等级达到8）并领取奖励，累计1… | 危机合约每日轮替任务完成天数（无落盘，结论不做） | D 不做 | 不实现（0 行） |
| CharSkillCount | 7/5 | 拥有1名技能等级Rank7的干员 | troop.chars[].mainSkillLvl（真实档 317 干员） | A 可直接做 | medal_progress.rs:1460 邻接 ~20 行（evaluate_progress 分支） |
| GainSixStarGroupPoint | 6/0 | 在第十五章的沙盘推演中累计获得7分 | dungeon.sixStar.groups[].point + StageTable.sixStarMilestoneInfo（真实档无该分区；内容包待核） | A 可直接做 | medal_progress.rs:1353 邻接 ~40 行 + sixstar 表映射 |
| PassStageWithReedResidue | 3/0 | 以3星评价通关FC-6，且通关时没有燃烧的芦苇丛 | battleFinish 统计字段（参考实现仍为注册天数占位，无 wire 证据） | D 不做 | 不实现（0 行） |
| CharEvolvePhase | 2/0 | 在集成战略：沉沦者的黑流树海主题中将机械师养成至精英阶段2 | troop.chars[].charId + evolvePhase（数据参数 charId） | A 可直接做 | medal_progress.rs:1460 邻接 ~20 行（evaluate_progress 分支） |
| PassStageWithDeadInLess | 2/2 | 以3星评价完成WD-8，且在【国度】中被【坍缩恐惧】击中的次数不多于4次 | battleFinish 统计字段（参考实现仍为注册天数占位，无 wire 证据） | D 不做 | 不实现（0 行） |
| ArkodcVarSeqAtLeast | 1/0 | 在[安洁莉娜的旅行小记]中，解锁“黄昏突进号”的全部可探索区域 | act53side ODC 活动数据（activity 空）+ 路由（未实现） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| FullPotentialOverflow | 1/1 | “已触发特殊节点需求，关于记录修复的额外反馈正录入同步序列，解码程序运行中——” | 溢出潜能券事件（无落盘、无路由） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| PassStageWithoutBossShield | 1/1 | 以3星评价完成WR-EX-8，且通关时没有击破过[自在]的屏障[破桎而出] | battleFinish 统计字段（参考实现仍为注册天数占位，无 wire 证据） | D 不做 | 不实现（0 行） |
| PermUpgrade | 1/1 | 在集成战略：萨卡兹的无终奇语主题中完成10次印象固化 | rlv2 rogue_4 事件（本仓无 rlv2 路由） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |
| UseAlchemy | 1/1 | 在集成战略：萨卡兹的无终奇语主题中完成60次解读 | rlv2 rogue_4 事件（本仓无 rlv2 路由） | C 需先实现路由 | 需先实现活动模块/路由（契约+net+shard+rules 全链路，≥500 行/活动；本批不做） |

## 3. 下一批切片候选（按收益/成本排序）

> 排序 = 可验证收益 / 改动成本；每项给出可写成 probe 断言的验证点。A 类共 8 模板 / 43 枚中，本批建议只做候选 1、2；候选 3–5 为有条件/不推荐。

### 3.1 候选 1（首选）：成长静态族 3 模板 / 15 枚

| 模板 | 枚数/已达成 | 参数 | 数据来源 | 回算口径 |
|---|---|---|---|---|
| CharSkillCount | 7/5 | `[人数, 技能等级]` | `troop.chars[].mainSkillLvl` | count(mainSkillLvl >= param[1])，target = param[0] |
| CharEvolvePhase | 2/0 | `[charId, 精英化阶段]` | `troop.chars[].charId` + `evolvePhase` | 存在该 charId 且 evolvePhase >= param[1] ⇒ 1，target 1 |
| GainSixStarGroupPoint | 6/0 | `[main_15/16/17, 积分]` | `dungeon.sixStar.groups[<章节>].point`（参考 dungeon.ts:5-9/116-146；映射见 `StageTable.sixStarMilestoneInfo`，键恰为 main_15/16/17） | progress = 组 point，target = param[1] |

- **收益**：3 个模板从「未支持」转「支持」；真实档 5 枚已达成（`medal_growth_skill_01..05`，冻结零风险），`medal_growth_skill_06` 现有 val `[[134,200]]` 可直接对拍；`CharSkillCount` 的获得路径已存在——`upgradeSkill` 会写 `troop.chars[].mainSkillLvl`（`crates/dtnext-rules/src/char_ops.rs:265,290`），下一次 syncData 即回算推进。`CharEvolvePhase` 的获得路径同样已存在（`evolveChar` / `evolveCharUseItem` 写 `evolvePhase`）。
- **成本 S**：`crates/dtnext-rules/src/medal_progress.rs:1353` 的 `evaluate_progress` 新增 3 个分支，约 45–70 行；`GainSixStarGroupPoint` 需新增一个惰性 `dungeon.sixStar` 快照（或逐条读取，量极小）。**不改 net / shard / 契约，无新落盘件**。注意 `CharEvolvePhase` 的 `param[0]` 是干员 id 而不是目标数量——参考实现曾按 `parseInt(param[0])` 取目标导致 NaN 永不可得（`D:/develop/DoctorateTs/app/game/modules/medal/handlers/growth.ts:401-426` 的修复注释）。
- **probe 断言点**（真实档 + 构造副本）：
  1. 真实档 `syncData` 一次：`medal.medals` 全 1679 枚逐条 `{val,fts,rts}` 与基线**零差异**；`medal_growth_skill_06` 保持 `[[134,200]]`、`fts=-1`（134 为回算对拍值）；`medal_growth_skill_07` 不新建条目（134 < 300）。
  2. 构造副本 A：把全部 317 名干员 `mainSkillLvl` 改为 7 ⇒ sync 后 `medal_growth_skill_06` 变 `[[317,200]]` 且 `fts=frozen`；`medal_growth_skill_07` 新建 `[[317,300]]` 且点亮；已达成 5 枚 fts 不变。
  3. 构造副本 B：`troop.chars` 含 `char_4195_radian`（evolvePhase=2）⇒ `medal_rogue_5_12` 点亮；改为 1 ⇒ 不点亮；`char_4230_mcnist` 同理（`medal_rogue_6_12`）。
  4. 构造副本 C：`dungeon.sixStar.groups.main_15.point=7` ⇒ `medal_stage_sixstarpoint_01` 点亮；`main_15.point=6` ⇒ 不点亮；缺 `dungeon.sixStar` ⇒ 不建条目。
  5. 两次连续 sync 幂等；`kill -9` 后重启再次 sync 不翻倍、无差异（纯回算无 WAL）。
  6. PERF：真实档 syncData 10 次平均耗时相对基线增量 < 2ms（真实档 317 干员 + 3 分支）。

### 3.2 候选 2：集成战略静态族 5 模板 / 28 枚

| 模板 | 枚数/已达成 | 参数 | 数据来源（真实档） | 回算口径 |
|---|---|---|---|---|
| Rlv2BpLevel | 6/4 | `[主题, 等级]` | `rlv2.outer.<主题>.bp.point` + `roguelike_topic_table.details.<主题>.milestones[].{level,tokenNum}` | level = max(threshold <= point)，target=param[1] |
| Rlv2CollectRelic | 6/4 | `[主题, 数量]` | `rlv2.outer.<主题>.collect.relic` | count(state == 2) |
| Rlv2EndingCollect | 6/4 | `[主题, 种数]` | `rlv2.outer.<主题>.record.endingCnt` | 常规行动 + 实践者列表两模式下去重结局数 |
| Rlv2GetTeamReward | 6/4 | `[主题, 次数]` | `rlv2.outer.<主题>.monthTeam.reward` | 键数 |
| Rlv2PassNode | 4/4 | `[主题, 节点数]` | `rlv2.outer.<主题>.record.stageCnt` | 各关卡通关次数合计 |

- **真实档对拍**（本次实测，可作为公式 sanity）：BpLevel 回算 155/170/155/140（point 55000/61000/55000/49000），均已 ≥65；CollectRelic 回算 229/235/300/340（≥100）；EndingCollect 正常模式去重 4/3/3/5（再加实践者列表）；GetTeamReward 8/8/8/7（≥3）；PassNode 累计 2713/1886/2962/1878（≥200）。存档 val 分别为冻结值 65/100/2/3 与 211/226/201/215——**回算值 ≥ 冻结值**，冻结保护下真实档零差异。
- **rogue_5/6 空数据安全**：bp.point=0 ⇒ level 0；relic state==2 数量 0/1；endingCnt 缺失；monthTeam=null；stageCnt 缺失。全部 < target ⇒ 按 `medal_progress.rs:2148-2152` 不建条目。
- **成本 M**：`medal_progress.rs:1353` 增 `Ctx` 的 `rlv2: Option<HashMap<String, Value>>` 惰性快照 + 5 个分支 + `roguelike_topic_table` 读取，约 150–200 行；不改 net/shard/契约。参考实现（`D:/develop/DoctorateTs/app/game/modules/medal/handlers/roguelike.ts`）用自家肉鸽路由事件累计，本仓无 rlv2 路由，只能走存档静态回算 ⇒ **口径为推断项**（见 §6）。
- **probe 断言点**：
  1. 真实档零差异（20 枚已达成冻结 + 8 枚 rogue_5/6 不建条目）。
  2. 构造副本 D：删除 `medal_rogue_1_10`（BpLevel）⇒ sync 后按 155≥65 点亮 `val=[[155,65]]`；删除 `medal_rogue_1_07` ⇒ 点亮 `[[229,100]]`；删除 `medal_rogue_4_09` ⇒ 按常规+实践者去重 ≥2 点亮；删除 `medal_rogue_1_09` ⇒ 8≥3 点亮；删除 `medal_rogue_1_02` ⇒ 2713≥200 点亮。
  3. 构造副本 E：把 rogue_1 的 bp.point/relic/endingCnt/monthTeam.reward/stageCnt 全清空 ⇒ 5 枚均不新建条目（数据不足按跳过）。
  4. 二次 sync 幂等；`kill -9` 不产生额外差异（纯回算）。

### 3.3 候选 3：活动桩端点相关 2 模板 / 4 枚（暂缓，缺落盘件/证据）

- `Act1ArcadeCollectAllBadge`（2/1）：参考实现读 `activity.ARCADE[act].badge` 与内容表 `typeActArcadeData[act].badgeDataDict` 的键目录（`handlers/activity.ts:589`），但参考实现**全仓没有 badge 写入方**、真实档 `activity.ARCADE={}`、客户端反编译无徽章产出规则证据。要落地必须先补「徽章获得」落盘，属于新数据契约，**不建议在无 wire 证据下猜写**。
- `Act1FootballScores`（2/0）：`FootballBattleFinishRequest` 只有 `activityId/data/battleData{isCheat,completeTime}`，无净胜球字段；参考实现 `handlers/activity.ts:617` 是占位（盲 `+1`），且 `activities/football/routes.ts:29-71` 注释已写明官方无足球存档分区、`ACT_FOOTBALL` 枚举未经证实 ⇒ **不可落地**。
- **成本**：升级桩端点（`crates/dtnext-shard/src/lib.rs:9152/9268/9170/9274`）+ 新增存档字段 + 生成模型，≥200 行且证据不足；收益仅 4 枚（2 枚已达成）。

### 3.4 候选 4：沙盒族 B 类 23 模板 / 26 枚（随 sbv 玩法切片）

- 状态（第一百四十五切片）：Sbv2 子集已完成 9 模板 10 枚（`Sbv2BattleFinishWithChar` / `Sbv2PassRiftCount` 因无数据源跳过）；剩余 Sbv3 10/10（真实档无、参考存档 `LocalArknights/user.json` 有 `SANDBOX_V3.sandbox_2` 样本）与沙中之火 3 枚（无存档数据源）。
- 成本 M–L：本仓没有 sandboxPerm 的结构解析与写入方，真实档 `sandboxPerm.template.SANDBOX_V2` 为空；参考实现 `handlers/sandbox.ts` 有 23 个处理函数可作字段线索，但**无法实档对拍**。建议与生息演算玩法切片一起做，独立成批性价比低。
- 断言点（届时）：真实档零差异（9+3 已达成冻结、空分区不建条目）；构造 `sandboxPerm.template.SANDBOX_V2` 数据逐模板点亮；二次 sync 幂等。

### 3.5 候选 5（不推荐本批）：活动路由族 C 类 58 模板 / 113 枚

- 每族都要求先实现活动模块（契约 + net + shard + rules 全链路）：autoChess（11 枚）、multiV3/multiplay（19 枚）、42d0/55side/38d1/46side/29side/35side/38side/25side 等（约 60 枚）、enemyDuel/arkhub/milestone/prestige 等（约 20 枚）。
- 单活动成本 ≥500 行；且真实档对应 activity 键为空，无法回归对拍。已达成 45 枚会一直冻结，不构成阻塞。**建议按活动逐个排队，本批不做。**

## 4. 活动桩端点专项（lead 指定）

| 端点 | 契约 | 本仓实现 | 相关未支持模板 | 结论 |
|---|---|---|---|---|
| `/activity/arcade/battleStart`、`battleFinish` | `generated.rs:686-687`（implemented；TypeMapping `:1437-1438` 无字段映射） | `crates/dtnext-shard/src/lib.rs:9152`（minimal，不落档/不 WAL）、`:9268`（只回 delta） | Act1ArcadeCollectAllBadge 2/1 | 不可落地：需先定义徽章存档字段与产出规则，无 wire 证据 |
| `/activity/football/battleStart`、`battleFinish` | `generated.rs:688-689`（implemented） | `lib.rs:9170`（StageTable 命中走 mini_battle_start，WAL op199）、`:9274`（固定响应 enemyScore=0/selfScore=99，不写档） | Act1FootballScores 2/0 | 不可落地：请求无得分字段、无存档分区、参考实现占位 |
| `/activity/getChainLogInReward`、`getChainLogInFinalRewards`、`getOpenServerCheckInReward` | `generated.rs:690-692`（implemented） | rules `open_server.rs`（chainLogin/checkIn 写档 + WAL op122–124），**非桩** | 无（TotalCheckinCount 等签到模板已支持） | 新增收益 0 |
| `/activity/vecBreakV2/*` 6 条 | `generated.rs:693-698`（implemented） | 已实现（slice134/135/138 已消费） | 无（6 个 vecBreak 模板均已支持） | 新增收益 0 |

- 结论：**「把桩端点补真」本身不能点亮任何勋章**；arcade/football 的 4 枚都卡在「存档字段/请求字段/产出规则」缺失，属证据不足，不建议先写后证。

## 5. 只读存档分区专项（lead 指定）

| 分区 | 真实档现状 | 已被消费的勋章模板 | 还能挖出的未支持模板 |
|---|---|---|---|
| `siracusaMap` | select=null；card（taskRing 等）；opera（release/like）；area（9 个 area→1） | ActivityFinishCharCardTask、ActivityLikeOperaComment、ActivityUnlockSiracusaArea | 0（Act25SideFinInvestigation 依赖专项调查记录，area 只有解锁位 ⇒ 无字段） |
| `deepSea` | places/nodes/choices/events/treasures/stories/techTrees/logs | ActivityTechTreeActive、ActivityTreasureGain | 0 |
| `car` | battleCar/exhibitionCar/accessories | GainCarAccessories | 0 |
| `charm` | charms/squad | CharmUnlock | 0（ActivityCharmRecycleReward 需要回收记录，无字段） |
| `tshop` | 82 个 shop_* 活动商店 | ActivityCoinCost | 0 |
| `backflow` | open=false，current=null | 无 | 0 |
| `event` | building 时间戳一个键 | 无 | 0 |
| `sandboxPerm` | template.SANDBOX_V2 为空，isClose=false | 无 | B 类 23 模板 / 26 枚（需先落盘） |
| `openServer` | checkIn（历史 14 条）/chainLogin（nowIndex=6）/fullOpen | 签到/连登类模板（已支持） | 0 |
| `mainline` | record/cache/version/additionalMission/charVoiceRecord/explore | 主线类模板（已支持） | `dungeon.sixStar` 不在 mainline，是 `GainSixStarGroupPoint` 6 枚的数据源（候选 1） |

- 结论：**只读分区本身已无「未支持模板可白捡」的余量**；唯一未被消费且有明确结构的是 `dungeon.sixStar`（候选 1 的 6 枚）。

## 6. 风险与待证

1. **Rlv2 静态公式是推断口径**：参考实现的 5 个模板都靠肉鸽路由事件累计，存档字段与事件语义并非一一对应（PassNode 用 `stageCnt` 合计近似「通过节点数」；CollectRelic 以 `state==2` 为持有；EndingCollect 的模式白名单；GetTeamReward 以 reward 键为已领报酬）。已达成章冻结可保证真实档零差异，但对**新档/半程档可能提前点亮**。若采纳候选 2，必须在代码注释与本切片 NOTES 标明推断项，并优先用官服档对拍（本档 4 个主题全部已达成，只能证明 ≥ 下界）。
2. **`Rlv2UnlockBand` 不能按 band.state 计数**：`rogue_5/6` 未发布主题的 `collect.band` 也有 46/22 条 `state=1`（真实档），按 state 计数会凭空点亮 3 枚；本报告将其列为 D 类，若未来做必须先换数据源/语义。
3. **`GainSixStarGroupPoint` 双前提**：真实档没有 `dungeon.sixStar`（无法实档对拍）；且本仓目前**没有 six-star 计点写入方**（参考实现 `dungeon.ts:116-146` 从通关事件按 milestone 步长累加），因此该模板即使实现回算，也只能服务「官服导入档」，本服新建档玩家不会获得进度（除非同时实现计点）。里程碑步长实测 2,4,…,24，章节组键与勋章 param[0] 完全一致（`StageTable.sixStarMilestoneInfo`：main_15/16/17 各 12 档）。
4. **桩端点证据不足**：arcade 徽章字段、football 得分字段都没有 wire/官方存档证据；不得以「口径自造」的方式补落盘。
5. **Sbv 族无法实档回归**：真实档 sandboxPerm 为空，B 类 26 枚只能构造断言；且需先解析 sandboxPerm 结构并落盘，成本高于本批候选 1/2。
6. **活动族成本被低估的风险**：58 个 C 类模板分布在 20+ 活动模块；每个活动需要契约/网络/shard/rules/生成模型全链路，且多数活动无真实档可回归。
7. **特殊通关条件 3 模板**：`PassStageWithReedResidue`、`PassStageWithDeadInLess`、`PassStageWithoutBossShield` 的参考实现仍是「注册后天数」占位（`handlers/stage.ts` 中对应函数），无 wire 证据；其中后两枚真实档已达成（2/1）仅冻结。
8. **统计样本单一**：所有「已达成」数字来自 `D:/develop/DoctorateTs/data/user/databases/1.json` 单份官服档；其他档的完成分布可能不同（模板级结论不变）。
9. **支持判定方法学**：以模板名字符串常量是否出现在 `medal_progress.rs` 判定；已逐模板核对 match 分支，未发现参数化动态分派。若未来引入宏/映射表，需更新判据。

## 7. 复核方法

1. 复算输入：内容包 `medal_table.medalList`（字段 `medalId`/`template`/`UnlockParam`/`getMethod`）+ 真实档 `medal.medals`（`fts`/`val`）。**字段名注意大写 `UnlockParam`**；写成 `unlockParam` 会得到全空参数（本次第一次 dump 即踩此坑）。
2. 本次产物（均在 `tmp/mb3/`）：
   - `medals.tsv`：全量 1679 行（RAW：id/template/params/preLen/rewardLen），可 `grep` 任意模板的参数；
   - `unsupported.json`：97 模板的 n/ach/paramVariants/samples；
   - `meta.json`：97 模板的 getMethod 列表；
   - `dump_out.txt`：dump 原始输出。
   临时 dump example `crates/dtnext-data/examples/tmp_medal_dump_mb3.rs` 已在交付前删除（任务要求）；重建时按上述字段路径即可。
3. 支持判定：`grep -n '"<模板名>"' crates/dtnext-rules/src/medal_progress.rs`，命中即视为已支持（再核对是否在 `evaluate`/`evaluate_progress` 分支内）。
4. 档位复核：按本报告 §1.2 分档逐条读数据来源；A 类公式均可用真实档/构造副本复算（见 §3 断言点）。
5. 活动/沙盒/桩端点依赖复核：`crates/dtnext-contract/src/generated.rs`（契约 implemented 位）+ `crates/dtnext-shard/src/lib.rs`（桩实现）+ `D:/develop/DoctorateTs/app/game/modules/activities/`（参考实现路由/存档模型）。
